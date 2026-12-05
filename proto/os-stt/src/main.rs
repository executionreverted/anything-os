//! os-stt: whisper.cpp on the CPU. One recording in, its text out; or `--serve` to keep the model
//! loaded across dictations (a 200-600 MB model is not read again for every sentence). See lib.rs.
use os_stt::args::{self, Cmd};
use os_stt::{model, settings, wav, wire};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Beam search as whisper-cli does by default (5 beams): clearly better text than greedy decoding
/// for a few tenths of a second more on short dictations.
const BEAM: i32 = 5;
/// A request line longer than this is not ours.
const MAX_LINE: u64 = 8 * 1024;

struct Engine {
    model: PathBuf,
    ctx: WhisperContext,
    /// False for an English-only model: it cannot do another language, nor detect one.
    multilingual: bool,
}

impl Engine {
    fn load(model: &Path) -> Result<Engine, String> {
        // The header first: a file that is not a whisper model never reaches the loader.
        let info = model::inspect(model).map_err(|e| format!("{}: {e}", model.display()))?;
        let mut params = WhisperContextParameters::default();
        params.use_gpu(false);
        let ctx = WhisperContext::new_with_params(model, params).map_err(|e| format!("loading {}: {e}", model.display()))?;
        Ok(Engine { model: model.to_path_buf(), ctx, multilingual: info.multilingual })
    }

    fn transcribe(&self, lang: &str, samples: &[f32]) -> Result<String, String> {
        let lang = match (lang, self.multilingual) {
            ("auto", false) => "en",
            (l, false) if l != "en" => return Err(format!("this model is English-only and cannot transcribe {l}; pick a multilingual model in Settings")),
            (l, _) => l,
        };
        let mut state = self.ctx.create_state().map_err(|e| format!("state: {e}"))?;
        let mut p = FullParams::new(SamplingStrategy::BeamSearch { beam_size: BEAM, patience: -1.0 });
        p.set_n_threads(os_stt::threads() as i32);
        p.set_language(Some(lang));
        p.set_translate(false);
        p.set_no_context(true);
        p.set_no_timestamps(true);
        p.set_suppress_nst(true);
        p.set_print_special(false);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_timestamps(false);
        state.full(p, samples).map_err(|e| format!("whisper: {e}"))?;
        let mut text = String::new();
        for seg in state.as_iter() {
            text.push_str(&seg.to_str_lossy().map_err(|e| format!("segment: {e}"))?);
        }
        Ok(text.trim().to_string())
    }
}

fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    wav::decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The binary is built for x86-64-v3 (GGML_NATIVE=OFF): say so instead of dying on an illegal
/// instruction on an older CPU.
fn cpu_ok() -> Result<(), String> {
    #[cfg(target_arch = "x86_64")]
    {
        let missing: Vec<&str> = [("avx2", is_x86_feature_detected!("avx2")), ("fma", is_x86_feature_detected!("fma")), ("f16c", is_x86_feature_detected!("f16c")), ("bmi2", is_x86_feature_detected!("bmi2"))]
            .into_iter()
            .filter(|(_, have)| !have)
            .map(|(name, _)| name)
            .collect();
        if !missing.is_empty() {
            return Err(format!("this CPU lacks {} (os-stt needs x86-64-v3)", missing.join(", ")));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match args::parse(&argv) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("os-stt: {e}\n{}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    if cmd == Cmd::Help {
        println!("{}", args::USAGE);
        return ExitCode::SUCCESS;
    }
    if let Err(e) = cpu_ok() {
        eprintln!("os-stt: {e}");
        return ExitCode::from(3);
    }
    // whisper.cpp and ggml talk a lot on stderr; OS_STT_LOG=1 keeps it.
    if std::env::var_os("OS_STT_LOG").is_none() {
        whisper_rs::install_logging_hooks();
    }
    match cmd {
        Cmd::Once { model, lang, wav } => {
            let r = read_wav(&wav).and_then(|s| Engine::load(&model)?.transcribe(&lang, &s));
            match r {
                Ok(text) => {
                    println!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("os-stt: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Cmd::Check { model } => match Engine::load(&model) {
            Ok(e) => {
                println!("ok	{}", if e.multilingual { "multilingual" } else { "english-only" });
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("os-stt: {e}");
                ExitCode::FAILURE
            }
        },
        Cmd::Serve { model, idle } => serve(model, Duration::from_secs(idle.max(10))),
        Cmd::Help => ExitCode::SUCCESS,
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn serve(preload: Option<PathBuf>, idle: Duration) -> ExitCode {
    let sock = wire::socket();
    if let Some(dir) = sock.parent() {
        if std::fs::create_dir_all(dir).is_ok() {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    if UnixStream::connect(&sock).is_ok() {
        // Another server answers already.
        return ExitCode::SUCCESS;
    }
    let _ = std::fs::remove_file(&sock);
    let listener = match UnixListener::bind(&sock) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("os-stt: {}: {e}", sock.display());
            return ExitCode::FAILURE;
        }
    };
    let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));

    // Exit once idle for `idle` (not while working), giving the model's memory back.
    let busy = Arc::new(AtomicBool::new(true));
    let last = Arc::new(AtomicU64::new(now_secs()));
    {
        let (busy, last, sock) = (busy.clone(), last.clone(), sock.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            if !busy.load(Ordering::SeqCst) && now_secs().saturating_sub(last.load(Ordering::SeqCst)) >= idle.as_secs() {
                let _ = std::fs::remove_file(&sock);
                std::process::exit(0);
            }
        });
    }

    // The socket is open before the model loads: a request that comes meanwhile waits in the backlog.
    let mut engine = preload.and_then(|m| Engine::load(&m).map_err(|e| eprintln!("os-stt: {e}")).ok());
    busy.store(false, Ordering::SeqCst);
    last.store(now_secs(), Ordering::SeqCst);

    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        busy.store(true, Ordering::SeqCst);
        handle(conn, &mut engine);
        last.store(now_secs(), Ordering::SeqCst);
        busy.store(false, Ordering::SeqCst);
    }
    ExitCode::SUCCESS
}

fn handle(conn: UnixStream, engine: &mut Option<Engine>) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(mut writer) = conn.try_clone() else { return };
    let mut line = String::new();
    if BufReader::new(conn.take(MAX_LINE)).read_line(&mut line).is_err() || line.is_empty() {
        // A probe (`running`) or a client that gave up.
        return;
    }
    let result = match wire::Request::parse(&line) {
        None => Err("bad request".to_string()),
        Some(req) => run(engine, &req),
    };
    let _ = writer.write_all(wire::reply_line(&result).as_bytes());
}

fn run(engine: &mut Option<Engine>, req: &wire::Request) -> Result<String, String> {
    // The language and the model come from the settings as they are now; what the request names is
    // the fallback (the UI language, the model the shell found).
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let chosen = settings::load(&home);
    let lang = chosen.language(&req.lang);
    let model = chosen.model_path(&home).unwrap_or_else(|| req.model.clone());
    if engine.as_ref().map(|e| e.model.as_path()) != Some(model.as_path()) {
        // Another model: drop the old one first (two large models need not fit at once).
        *engine = None;
        *engine = Some(Engine::load(&model)?);
    }
    let samples = read_wav(&req.wav)?;
    engine.as_ref().expect("loaded above").transcribe(lang, &samples)
}
