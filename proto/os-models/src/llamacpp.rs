//! llama.cpp's `llama-server`, the advanced engine (Models > Server, behind its toggle): one GGUF file
//! served on the loopback address with the context, GPU layers and port chosen here. Only when the
//! program is installed (this app never installs it). The server is this app's child: it stops with
//! the stop key or when the app closes.
use std::path::Path;
use std::process::{Child, Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Flags {
    pub model: String,
    pub ctx: u32,
    /// Layers on the GPU (999: all).
    pub ngl: u32,
    pub port: u16,
}

impl Default for Flags {
    fn default() -> Self {
        Flags { model: String::new(), ctx: 8192, ngl: 999, port: 8080 }
    }
}

/// The argv for `flags`, or why not: an existing .gguf file, sane numbers, a free-for-users port.
pub fn argv(flags: &Flags, exists: impl Fn(&Path) -> bool) -> Result<Vec<String>, &'static str> {
    let p = Path::new(&flags.model);
    if !p.is_absolute() || !flags.model.to_ascii_lowercase().ends_with(".gguf") || flags.model.contains('\n') {
        return Err("llama_bad_file");
    }
    if !exists(p) {
        return Err("llama_no_file");
    }
    if !(256..=1_048_576).contains(&flags.ctx) {
        return Err("bad_ctx");
    }
    if flags.ngl > 999 {
        return Err("bad_gpu");
    }
    if flags.port < 1024 || flags.port == 11434 {
        return Err("llama_bad_port");
    }
    Ok(vec![
        "llama-server".into(),
        "--model".into(),
        flags.model.clone(),
        "--ctx-size".into(),
        flags.ctx.to_string(),
        "--n-gpu-layers".into(),
        flags.ngl.to_string(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        flags.port.to_string(),
    ])
}

/// Starts the server; its output goes to a log file in the cache (shown on failure).
pub fn start(argv: &[String], log: &Path) -> Result<Child, String> {
    if let Some(d) = log.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let out = std::fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).stdout(out).stderr(err).spawn().map_err(|e| format!("llama-server: {e}"))
}

/// The last non-empty line of the server's log (why it stopped).
pub fn last_line(log: &Path) -> String {
    std::fs::read_to_string(log).unwrap_or_default().lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(140).collect()
}

/// GGUF files in the usual places (~/Models, ~/models, ~/Downloads, llama.cpp's cache), newest
/// first, at most `n`.
pub fn find_gguf(home: &Path, n: usize) -> Vec<String> {
    let mut found: Vec<(std::time::SystemTime, String)> = Vec::new();
    for d in ["Models", "models", "Downloads", ".cache/llama.cpp"] {
        let Ok(rd) = std::fs::read_dir(home.join(d)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")) && !p.file_name().is_some_and(|f| f.to_string_lossy().starts_with("mmproj")) {
                let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                found.push((t, p.to_string_lossy().into_owned()));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(n).map(|f| f.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_argv() {
        let f = Flags { model: "/home/u/Models/qwen3-8b-Q4_K_M.gguf".into(), ctx: 16384, ngl: 40, port: 8081 };
        let a = argv(&f, |_| true).unwrap();
        assert_eq!(a.join(" "), "llama-server --model /home/u/Models/qwen3-8b-Q4_K_M.gguf --ctx-size 16384 --n-gpu-layers 40 --host 127.0.0.1 --port 8081");
        assert_eq!(argv(&f, |_| false), Err("llama_no_file"));
        assert_eq!(argv(&Flags { model: "model.gguf".into(), ..f.clone() }, |_| true), Err("llama_bad_file"));
        assert_eq!(argv(&Flags { model: "/etc/passwd".into(), ..f.clone() }, |_| true), Err("llama_bad_file"));
        assert_eq!(argv(&Flags { port: 80, ..f.clone() }, |_| true), Err("llama_bad_port"));
        assert_eq!(argv(&Flags { port: 11434, ..f.clone() }, |_| true), Err("llama_bad_port"));
        assert_eq!(argv(&Flags { ctx: 10, ..f.clone() }, |_| true), Err("bad_ctx"));
        // A file name with spaces is one argument, never split.
        let spaced = argv(&Flags { model: "/home/u/My Models/x --port 1.gguf".into(), ..f }, |_| true).unwrap();
        assert_eq!(spaced[2], "/home/u/My Models/x --port 1.gguf");
    }
}
