//! Offscreen shots of the app for review, no display needed (GPUI's headless app on wgpu):
//!   OS_MODELS_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes one PNG per tab plus the install card and a confirm. The readings are made up so the shot
//! is the same on every machine.
use super::*;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn text_system() -> Arc<dyn PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

fn installed(name: &str, params: &str, quant: &str, gb: f64) -> ollama::Installed {
    ollama::Installed { name: name.into(), size: (gb * 1e9) as u64, params: params.into(), quant: quant.into(), family: String::new(), modified: "2026-11-28T10:12:44.18+03:00".into() }
}

/// An RFC 3339 time `secs` from now (UTC).
fn in_seconds(secs: i64) -> String {
    let t = now_unix() + secs;
    let (days, rem) = (t.div_euclid(86400), t.rem_euclid(86400));
    // Civil from days (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn stage(m: &mut Models) {
    m.engine = engine::Status {
        binary: Some("/usr/bin/ollama".into()),
        scope: Some(engine::Scope::System),
        active: true,
        enabled: true,
        env: vec![("OLLAMA_MODELS".into(), "/var/lib/ollama".into()), ("OLLAMA_HOST".into(), "127.0.0.1:11434".into())],
    };
    m.version = Some("0.13.1".into());
    m.gpu = gpu::Gpu { vendor: gpu::Vendor::Nvidia, name: "NVIDIA GeForce RTX 4070".into(), vram_total: Some(12282 << 20), vram_used: Some(5100 << 20), integrated: false, driver: true };
    m.ram = (32 << 30, 19 << 30);
    m.installed = vec![
        installed("gemma3:4b", "4.3B", "Q4_K_M", 3.3),
        installed("hf.co/unsloth/Qwen3-8B-GGUF:Q4_K_M", "8.2B", "Q4_K_M", 5.0),
        installed("llama3.2:3b", "3.2B", "Q4_K_M", 2.0),
        installed("nomic-embed-text:latest", "137M", "F16", 0.27),
        installed("os-llama3.2-3b:latest", "3.2B", "Q4_K_M", 2.0),
        installed("qwen2.5-coder:14b", "14.8B", "Q4_K_M", 9.0),
    ];
    m.loaded = vec![
        ollama::Loaded { name: "llama3.2:3b".into(), size: 3_528_068_096, vram: 3_528_068_096, expires: "2318-01-01T00:00:00Z".into(), context: Some(8192) },
        ollama::Loaded { name: "qwen2.5-coder:14b".into(), size: 11_200_000_000, vram: 7_400_000_000, expires: in_seconds(252), context: Some(16384) },
    ];
    m.agent = agentcfg::AgentUse { fallback: Some("llama3.2:3b".into()), main: None };
    m.found = library::builtin("");
    m.from_web = true;
    m.picked = Some("qwen3".into());
    m.tags = library::builtin_tags("qwen3");
    let mut progress = ollama::Progress::default();
    progress.apply(ollama::PullEvent::Layer { digest: "sha256:a".into(), completed: 3_100_000_000, total: 5_200_000_000 }, 0.0);
    progress.speed = 48_000_000.0;
    m.queue = downloads::Queue::default();
    for (model, size) in [("qwen3:8b", 5_200_000_000), ("gemma3:12b", 8_100_000_000), ("deepseek-r1:14b", 9_000_000_000)] {
        m.queue.add(model, size);
    }
    m.queue.started("qwen3:8b");
    m.queue.set_progress("qwen3:8b", progress.clone());
    let mut half = ollama::Progress::default();
    half.layers.push(("saved".into(), 2_400_000_000, 9_000_000_000));
    m.queue.pause("deepseek-r1:14b");
    m.queue.set_progress("deepseek-r1:14b", half);
    m.jobs = vec![Pull { model: "qwen3:8b".into(), progress: Arc::new(Mutex::new(progress)), cancel: Arc::new(AtomicBool::new(false)) }];
    m.selected = Some("llama3.2:3b".into());
    m.shown = Some((
        "llama3.2:3b".into(),
        ollama::Shown {
            params: vec![("stop".into(), "\"<|eot_id|>\"".into())],
            context_max: Some(131072),
            param_count: Some(3.21),
            capabilities: vec!["completion".into(), "tools".into()],
            license: "LLAMA 3.2 COMMUNITY LICENSE AGREEMENT\nLlama 3.2 Version Release Date: September 25, 2024".into(),
            modelfile: "# Modelfile generated by \"ollama show\"\nFROM /var/lib/ollama/blobs/sha256-dde5aa3fc5ff\nTEMPLATE \"\"\"<|start_header_id|>system<|end_header_id|>\n{{ .System }}<|eot_id|>\"\"\"\nPARAMETER stop \"<|eot_id|>\"\nLICENSE \"\"\"LLAMA 3.2 COMMUNITY LICENSE AGREEMENT\"\"\"".into(),
            family: "llama".into(),
            format: "gguf".into(),
            quant: "Q4_K_M".into(),
            param_size: "3.2B".into(),
            architecture: "llama".into(),
            modified: "2026-11-28T10:12:44Z".into(),
            ..Default::default()
        },
    ));
    m.packages = vec!["ollama".into(), "ollama-cuda".into()];
    m.compute = vec![servercfg::Compute { library: "CUDA".into(), name: "NVIDIA GeForce RTX 4070".into(), total: "12.0 GiB".into(), available: "11.1 GiB".into() }];
    m.chat_model = Some("llama3.2:3b".into());
    m.messages = vec![
        ("user".into(), "Give me three names for a tiny mechanical keyboard.".into()),
        ("assistant".into(), "Pocket Clack, Ten Key Tide and Pebble. Pocket Clack says what it is; Pebble is the one you would put on the case.".into()),
        ("user".into(), "Shorter, one word each.".into()),
    ];
    m.run = Some(ChatRun { model: "llama3.2:3b".into(), out: Arc::new(Mutex::new(playground::Stream { text: "Clack. Tide. Pebble.".into(), ..Default::default() })), cancel: Arc::new(AtomicBool::new(false)) });
    m.last_tps = Some(84.6);
    m.requests = vec![
        engine::Request { time: "14:31:02".into(), status: 200, took: "1.92s".into(), client: "127.0.0.1".into(), method: "POST".into(), path: "/v1/chat/completions".into() },
        engine::Request { time: "14:31:40".into(), status: 200, took: "38ms".into(), client: "127.0.0.1".into(), method: "GET".into(), path: "/api/tags".into() },
        engine::Request { time: "14:32:15".into(), status: 404, took: "310µs".into(), client: "127.0.0.1".into(), method: "POST".into(), path: "/api/show".into() },
        engine::Request { time: "14:33:09".into(), status: 200, took: "4.48s".into(), client: "127.0.0.1".into(), method: "POST".into(), path: "/api/chat".into() },
    ];
    m.llama.installed = true;
    m.llama.on = true;
    m.llama.found = vec!["/home/cnr/Models/Qwen3-8B-Q4_K_M.gguf".into(), "/home/cnr/Models/gemma-3-4b-it-Q6_K.gguf".into()];
    m.llama.serving = Some(8080);
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, setup: impl Fn(&mut Models, &mut Context<Models>) + 'static) -> anyhow::Result<()> {
    shoot_at(cx, out, name, 800.0, setup)
}

fn shoot_at(cx: &mut HeadlessAppContext, out: &Path, name: &str, h: f32, setup: impl Fn(&mut Models, &mut Context<Models>) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1180.0), px(h)), |window, cx| {
        cx.new(|cx| {
            let mut m = Models::new(gpu::fake::root("shot", &[]), window, cx);
            setup(&mut m, cx);
            m
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_MODELS_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "models-library", |m, _| stage(m)).unwrap();
    shoot(&mut cx, &out, "models-installed", |m, _| {
        stage(m);
        m.tab = Tab::Installed;
    })
    .unwrap();
    shoot(&mut cx, &out, "models-settings", |m, cx| {
        stage(m);
        m.tab = Tab::Installed;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
        let field = |v: &str, cx: &mut Context<Models>| {
            let v = v.to_string();
            cx.new(|cx| single(cx, "default", &v))
        };
        let system = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("default"));
            i.set_max_rows(4, cx);
            i.set_enter_newline(true, cx);
            i.replace_text("You answer in short sentences.".to_string(), cx);
            i
        });
        m.edit = Some(Edit {
            model: "llama3.2:3b".into(),
            name: None,
            ctx: field("16384", cx),
            ngl: field("", cx),
            temp: field("0.4", cx),
            top_p: field("", cx),
            repeat: field("1.1", cx),
            system,
            context_max: Some(131072),
            loaded: true,
        });
    })
    .unwrap();
    shoot(&mut cx, &out, "models-running", |m, _| {
        stage(m);
        m.tab = Tab::Running;
    })
    .unwrap();
    shoot(&mut cx, &out, "models-chat", |m, _| {
        stage(m);
        m.tab = Tab::Chat;
    })
    .unwrap();
    shoot_at(&mut cx, &out, "models-server", 1120.0, |m, _| {
        stage(m);
        m.tab = Tab::Server;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
    })
    .unwrap();
    shoot_at(&mut cx, &out, "models-tab-settings", 1060.0, |m, cx| {
        stage(m);
        m.tab = Tab::Settings;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
        let saved = servercfg::ServerCfg::from_pairs(&[("OLLAMA_KEEP_ALIVE".into(), "30m".into()), ("OLLAMA_FLASH_ATTENTION".into(), "1".into())]);
        m.saved_cfg = saved.clone();
        m.set_form(servercfg::ServerCfg { kv_cache: "q8_0".into(), noprune: true, context_length: Some(16384), num_parallel: Some(2), ..saved }, cx);
    })
    .unwrap();
    shoot(&mut cx, &out, "models-modelfile", |m, _| {
        stage(m);
        m.tab = Tab::Installed;
        m.show_modelfile = true;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
    })
    .unwrap();
    shoot(&mut cx, &out, "models-import", |m, cx| {
        stage(m);
        m.tab = Tab::Installed;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
        let path = cx.new(|cx| single(cx, "ph_gguf", "/home/cnr/Models/Qwen3-8B-Q4_K_M.gguf"));
        let name = cx.new(|cx| single(cx, "ph_imp_name", ""));
        let system = cx.new(|cx| single(cx, "default", "You answer in short sentences."));
        m.import = Some(ImportForm { path, name, system, step: Arc::new(Mutex::new(Some(import::Step::Sending(2_100_000_000, 5_000_000_000)))), cancel: Arc::new(AtomicBool::new(false)), running: true });
    })
    .unwrap();
    shoot(&mut cx, &out, "models-offline", |m, _| {
        stage(m);
        m.tab = Tab::Installed;
        m.version = None;
        m.engine.active = false;
        m.loaded.clear();
        m.queue = downloads::Queue::default();
        m.jobs.clear();
    })
    .unwrap();
    shoot(&mut cx, &out, "models-install", |m, _| {
        m.gpu = gpu::Gpu { vendor: gpu::Vendor::Amd, name: "AMD GPU".into(), vram_total: Some(16 << 30), vram_used: Some(600 << 20), integrated: false, driver: true };
        m.ram = (32 << 30, 24 << 30);
        m.tab = Tab::Installed;
        m.confirm = Some(Confirm::Install(gpu::Package::Rocm));
    })
    .unwrap();
    shoot(&mut cx, &out, "models-lan", |m, _| {
        stage(m);
        m.tab = Tab::Server;
        m.queue = downloads::Queue::default();
        m.jobs.clear();
        m.confirm = Some(Confirm::Lan);
    })
    .unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
