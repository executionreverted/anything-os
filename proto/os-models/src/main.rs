//! os-models: the local AI manager, an instrument panel for the models on this machine. Ollama is the
//! engine (llama.cpp's llama-server is the advanced option on the server tab):
//!
//! - the machine column: the engine (installed, running, its version; start and stop), the GPU and
//!   memory, what is in memory and the downloads under way;
//! - Library: a curated catalogue (catalog.json) merged with ollama.com's search, and Hugging Face
//!   GGUF repos; capability filters, "fits this machine", each size or quant with a verdict for this
//!   machine and a download key, and any `name:tag` typed pulled as it is. Downloads queue one at a
//!   time, pause and resume, are checked against the free disk space and outlive the window;
//! - Installed: the models on disk, load, keep in memory, unload, settings variants; the details pane
//!   (facts from /api/show, the fit at its context, update, copy, rename, the Modelfile, delete, and
//!   the OS agent: local fallback or the agent's own model);
//! - In memory: Ollama's /api/ps with each model's share on the GPU and when it unloads;
//! - Chat: a playground (system prompt, temperature, top_p, context, seed), streamed; stop keeps text;
//! - Server: the endpoint and its OpenAI-compatible /v1 URL, code snippets, the request log, and
//!   llama-server;
//! - Settings: the service (start, stop, restart, start at boot) and the server's settings (memory,
//!   context, parallel requests, flash attention, the cache, where it listens, origins, the models
//!   folder, partial downloads, the GPU backend) as one systemd drop-in, for the system unit through
//!   the root helper os-ollama-config (pkexec, org.os.ollama, an allow-list: servercfg.rs).
//!
//! Per-model settings are saved as an Ollama Modelfile variant, `os-<name>` (POST /api/create with
//! the parameters and system prompt), not sent as request options: the OS agent talks to the
//! OpenAI-compatible /v1 endpoint, which has no way to pass Ollama's options (num_ctx, num_gpu), so
//! only a model that carries its settings gets them everywhere. The original model stays untouched.
//!
//! Requests go only to the loopback engine, ollama.com and huggingface.co (net.rs); model names are
//! checked before they reach a request (names.rs); programs run as argv, and the install script
//! takes its package as an argument (engine.rs). Readings refresh every 2 s while the window is drawn.
//!
//! Keys: Ctrl+1..6 the tabs, Ctrl+F / search, Ctrl+R refresh, Enter confirm, Esc cancel / close.
mod agentcfg;
mod engine;
mod downloads;
mod fit;
mod gpu;
mod hf;
mod i18n;
mod import;
mod imports;
mod library;
mod llamacpp;
#[cfg(test)]
mod mock;
mod names;
mod net;
mod ollama;
mod playground;
#[path = "../../prefix.rs"]
mod prefix;
mod servercfg;
#[cfg(test)]
mod shot;
mod tilestate;

use gpui::{
    div, prelude::*, px, App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Rgba, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};
use i18n::t;
use os_ui::icons::{icon, tip, tip_keys, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::kit::{self, Key};
use os_ui::{chrome, dotmatrix, style};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAD: f32 = 12.0;
const ROW_H: f32 = 30.0;
const SIDE_W: f32 = 272.0;
/// The installed model's details beside the list.
const DETAILS_W: f32 = 330.0;
/// The playground's options beside the transcript.
const OPTIONS_W: f32 = 250.0;
/// The UI clock: progress and streams redraw at this pace.
const TICK: Duration = Duration::from_millis(250);
/// Readings refresh every this many ticks (2 s); the engine's systemd state every third refresh.
const REFRESH_TICKS: u32 = 8;
const HIDDEN_AFTER: Duration = Duration::from_secs(4);

fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL + 1.0)).text_color(color).child(text.into())
}

fn body(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::sans()).text_size(px(13.0)).line_height(px(19.0)).text_color(color).child(text.into())
}

/// "4.9 GB" (decimal, as Ollama and Hugging Face print sizes).
pub fn size_text(b: u64) -> String {
    let f = b as f64;
    if f >= 1e12 {
        format!("{:.1} TB", f / 1e12)
    } else if f >= 1e9 {
        format!("{:.1} GB", f / 1e9)
    } else if f >= 1e6 {
        format!("{:.0} MB", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.0} KB", f / 1e3)
    } else {
        format!("{b} B")
    }
}

/// "3:05" for seconds left, "1 h 04" for longer.
fn clock_text(secs: u64) -> String {
    if secs >= 3600 {
        format!("{} h {:02}", secs / 3600, secs % 3600 / 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Library,
    Installed,
    Running,
    Chat,
    Server,
    Settings,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Library, Tab::Installed, Tab::Running, Tab::Chat, Tab::Server, Tab::Settings];

    fn icon(self) -> Icon {
        match self {
            Tab::Library => Icon::Search,
            Tab::Installed => Icon::HardDrive,
            Tab::Running => Icon::MemoryStick,
            Tab::Chat => Icon::Ask,
            Tab::Server => Icon::Network,
            Tab::Settings => Icon::Settings,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Tab::Library => "tab_library",
            Tab::Installed => "tab_installed",
            Tab::Running => "tab_running",
            Tab::Chat => "tab_chat",
            Tab::Server => "tab_server",
            Tab::Settings => "tab_settings",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    Ollama,
    Hf,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum NameOp {
    Copy,
    Rename,
}

#[derive(Clone, PartialEq, Debug)]
enum Confirm {
    Delete(String),
    Lan,
    Install(gpu::Package),
    /// Closing the window would stop running downloads.
    Quit,
}

struct Pull {
    model: String,
    progress: Arc<Mutex<ollama::Progress>>,
    cancel: Arc<AtomicBool>,
}

/// The playground's option fields (empty: the model's own).
struct ChatOpts {
    system: Entity<TextInput>,
    temp: Entity<TextInput>,
    top_p: Entity<TextInput>,
    ctx: Entity<TextInput>,
    seed: Entity<TextInput>,
}

impl ChatOpts {
    fn read(&self, cx: &App) -> Result<playground::Options, &'static str> {
        let s = |i: &Entity<TextInput>| i.read(cx).text().to_string();
        playground::Options::parse(&s(&self.system), &s(&self.temp), &s(&self.top_p), &s(&self.ctx), &s(&self.seed))
    }
}

/// A GGUF import: its fields, where it is (written by the worker), and its stop flag.
struct ImportForm {
    path: Entity<TextInput>,
    name: Entity<TextInput>,
    system: Entity<TextInput>,
    step: Arc<Mutex<Option<import::Step>>>,
    cancel: Arc<AtomicBool>,
    running: bool,
}

struct ChatRun {
    model: String,
    out: Arc<Mutex<playground::Stream>>,
    cancel: Arc<AtomicBool>,
}

/// A model's settings being edited: saved as its `os-` variant, or (with a name) made into a custom
/// version of it.
struct Edit {
    model: String,
    /// The custom version's name; none for the settings variant.
    name: Option<Entity<TextInput>>,
    ctx: Entity<TextInput>,
    ngl: Entity<TextInput>,
    temp: Entity<TextInput>,
    top_p: Entity<TextInput>,
    repeat: Entity<TextInput>,
    system: Entity<TextInput>,
    context_max: Option<u64>,
    loaded: bool,
}

struct Llama {
    on: bool,
    installed: bool,
    file: Entity<TextInput>,
    ctx: Entity<TextInput>,
    ngl: Entity<TextInput>,
    port: Entity<TextInput>,
    child: Option<std::process::Child>,
    serving: Option<u16>,
    exited: Option<String>,
    found: Vec<String>,
}

struct Status {
    text: String,
    bad: bool,
    token: u64,
}

/// One reading of the machine and the engine, taken off the UI thread.
struct Snapshot {
    engine: Option<engine::Status>,
    version: Option<String>,
    installed: Option<Vec<ollama::Installed>>,
    loaded: Option<Vec<ollama::Loaded>>,
    gpu: gpu::Gpu,
    ram: (u64, u64),
    requests: Option<Vec<engine::Request>>,
    /// The server settings this app wrote, the ollama packages, and (Settings tab) the devices
    /// Ollama found at its last start.
    settings: Option<Vec<(String, String)>>,
    packages: Option<Vec<String>>,
    compute: Option<Vec<servercfg::Compute>>,
}

/// What a refresh reads besides the engine's API: the systemd state and the settings (a few systemctl
/// calls), nvidia-smi (its VRAM figures exist nowhere else), and the journal for the open tab.
struct Reads {
    engine: bool,
    nvidia: bool,
    requests: Option<engine::Scope>,
    compute: Option<engine::Scope>,
}

fn snapshot(root: &gpu::Root, base: &str, r: Reads) -> Snapshot {
    let engine = r.engine.then(engine::status);
    let base = engine.as_ref().map(|e| ollama::base_from_host(e.var("OLLAMA_HOST"))).unwrap_or_else(|| base.to_string());
    let version = ollama::version(&base).ok();
    let up = version.is_some();
    let scope = engine.as_ref().and_then(|e| e.scope);
    Snapshot {
        installed: up.then(|| ollama::tags(&base).ok()).flatten(),
        loaded: up.then(|| ollama::ps(&base).ok()).flatten(),
        version,
        gpu: gpu::detect(root, if r.engine || r.nvidia { gpu::nvidia_smi() } else { None }),
        ram: gpu::ram(root),
        requests: r.requests.map(|s| engine::requests(s, 30)),
        settings: scope.map(engine::read_settings),
        packages: r.engine.then(|| servercfg::packages(&root.path("var/lib/pacman/local"))),
        compute: r.compute.map(engine::compute),
        engine,
    }
}

struct Models {
    focus: FocusHandle,
    root: gpu::Root,
    tab: Tab,
    // The engine and the machine.
    engine: engine::Status,
    version: Option<String>,
    base: String,
    gpu: gpu::Gpu,
    ram: (u64, u64),
    installed: Vec<ollama::Installed>,
    loaded: Vec<ollama::Loaded>,
    agent: agentcfg::AgentUse,
    // Library.
    source: Source,
    search: Entity<TextInput>,
    found: Vec<library::Model>,
    from_web: bool,
    repos: Vec<hf::Repo>,
    picked: Option<String>,
    tags: Vec<library::Tag>,
    quants: Vec<hf::Quant>,
    searching: bool,
    detail_loading: bool,
    /// Only models with this capability (library::CAPS).
    cap_filter: Option<&'static str>,
    /// Only models whose smallest size fits this machine.
    fits_only: bool,
    // Downloads.
    queue: downloads::Queue,
    /// The running downloads' threads (one at a time, the queue decides).
    jobs: Vec<Pull>,
    /// The download list is kept in its state file (the real window; never the shots).
    persist: bool,
    /// Closing was confirmed with downloads running.
    closing: bool,
    // Installed.
    selected: Option<String>,
    edit: Option<Edit>,
    /// /api/show of the selected model.
    shown: Option<(String, ollama::Shown)>,
    show_modelfile: bool,
    /// The new name being typed for a copy or a rename.
    naming: Option<(NameOp, Entity<TextInput>)>,
    import: Option<ImportForm>,
    /// The models made from a GGUF file (they are re-imported, never pulled).
    imports: imports::Imports,
    /// The model being re-imported from its file.
    reimporting: Option<String>,
    // Chat.
    chat_model: Option<String>,
    chat_input: Entity<TextInput>,
    messages: Vec<(String, String)>,
    run: Option<ChatRun>,
    last_tps: Option<f64>,
    /// Tokens of the last answer.
    last_tokens: Option<u64>,
    chat_opts: ChatOpts,
    // Settings: what the drop-in holds, the form, its typed fields, the packages and devices.
    saved_cfg: servercfg::ServerCfg,
    draft: servercfg::ServerCfg,
    port_input: Entity<TextInput>,
    models_input: Entity<TextInput>,
    /// The shared file picker, while one is open over the window (a GGUF file or a folder for a field).
    picker: Option<Entity<os_picker::Picker>>,
    packages: Vec<String>,
    compute: Vec<servercfg::Compute>,
    /// A settings or service change is under way (polkit may be asking).
    applying: bool,
    // Server.
    origins: Entity<TextInput>,
    requests: Vec<engine::Request>,
    llama: Llama,
    // Shared.
    confirm: Option<Confirm>,
    status: Option<Status>,
    status_token: u64,
    busy: bool,
    ticks: u32,
    last_drawn: Instant,
}

fn single(cx: &mut Context<TextInput>, placeholder: &'static str, text: &str) -> TextInput {
    let mut i = TextInput::new(cx, t(placeholder));
    i.set_single_line(cx);
    if !text.is_empty() {
        i.replace_text(text.to_string(), cx);
    }
    i
}

impl Models {
    fn new(root: gpu::Root, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| single(cx, "ph_search", ""));
        cx.subscribe_in(&search, window, |this, _input, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submit(_) => this.run_search(cx),
            TextInputEvent::Cancel => window.focus(&this.focus, cx),
            _ => {}
        })
        .detach();
        let chat_input = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_chat"));
            i.set_max_rows(4, cx);
            i
        });
        cx.subscribe_in(&chat_input, window, |this, _input, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submit(_) => this.send_chat(cx),
            TextInputEvent::Cancel => window.focus(&this.focus, cx),
            _ => {}
        })
        .detach();
        let chat_opts = ChatOpts {
            system: cx.new(|cx| {
                let mut i = TextInput::new(cx, t("ph_system"));
                i.set_max_rows(6, cx);
                i.set_enter_newline(true, cx);
                i
            }),
            temp: cx.new(|cx| single(cx, "default", "")),
            top_p: cx.new(|cx| single(cx, "default", "")),
            ctx: cx.new(|cx| single(cx, "default", "")),
            seed: cx.new(|cx| single(cx, "ph_seed", "")),
        };
        let origins = cx.new(|cx| single(cx, "ph_origins", ""));
        let port_input = cx.new(|cx| single(cx, "ph_port", ""));
        let models_input = cx.new(|cx| single(cx, "ph_models_dir", ""));
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let found = llamacpp::find_gguf(&home, 6);
        let llama = Llama {
            on: false,
            installed: engine::which("llama-server", &std::env::var("PATH").unwrap_or_default()).is_some(),
            file: cx.new(|cx| single(cx, "ph_llama_file", found.first().map_or("", String::as_str))),
            ctx: cx.new(|cx| single(cx, "ctx", "8192")),
            ngl: cx.new(|cx| single(cx, "ngl", "999")),
            port: cx.new(|cx| single(cx, "port", "8080")),
            child: None,
            serving: None,
            exited: None,
            found,
        };
        Self {
            focus: cx.focus_handle(),
            root,
            tab: Tab::Library,
            engine: engine::Status::default(),
            version: None,
            base: ollama::DEFAULT_URL.into(),
            gpu: gpu::Gpu::cpu_only(),
            ram: (0, 0),
            installed: Vec::new(),
            loaded: Vec::new(),
            agent: agentcfg::AgentUse::default(),
            source: Source::Ollama,
            search,
            found: library::builtin(""),
            from_web: false,
            repos: Vec::new(),
            picked: None,
            tags: Vec::new(),
            quants: Vec::new(),
            searching: false,
            detail_loading: false,
            cap_filter: None,
            fits_only: false,
            queue: downloads::Queue::default(),
            jobs: Vec::new(),
            persist: false,
            closing: false,
            selected: None,
            edit: None,
            shown: None,
            show_modelfile: false,
            naming: None,
            import: None,
            imports: imports::Imports::default(),
            reimporting: None,
            chat_model: None,
            chat_input,
            messages: Vec::new(),
            run: None,
            last_tps: None,
            last_tokens: None,
            chat_opts,
            saved_cfg: servercfg::ServerCfg::from_pairs(&[]),
            draft: servercfg::ServerCfg::from_pairs(&[]),
            port_input,
            models_input,
            picker: None,
            packages: Vec::new(),
            compute: Vec::new(),
            applying: false,
            origins,
            requests: Vec::new(),
            llama,
            confirm: None,
            status: None,
            status_token: 0,
            busy: false,
            ticks: 0,
            last_drawn: Instant::now(),
        }
    }

    /// Runs `job` off the UI thread, then `done` on it.
    fn work<T: Send + 'static>(&mut self, cx: &mut Context<Self>, job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update(cx, |v, cx| {
                done(v, r, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        // The downloads left from last time, paused (only the real window reads and writes the file).
        self.persist = true;
        self.queue = downloads::load(&downloads::state_path());
        self.imports = imports::load(&imports::state_path());
        self.refresh(true, cx);
        self.run_search(cx);
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let alive = this.update(cx, |v, cx| v.tick(cx));
            if alive.is_err() {
                break;
            }
        })
        .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        self.ticks = self.ticks.wrapping_add(1);
        let streaming = !self.jobs.is_empty() || self.run.is_some() || self.import.as_ref().is_some_and(|f| f.running);
        if streaming {
            self.reap_pulls(cx);
            self.reap_chat(cx);
        }
        self.reap_llama();
        let visible = self.last_drawn.elapsed() < HIDDEN_AFTER;
        if self.ticks % REFRESH_TICKS == 0 && visible {
            self.refresh(self.ticks % (REFRESH_TICKS * 3) == 0, cx);
        }
        if streaming || self.ticks % REFRESH_TICKS == 0 {
            cx.notify();
        }
    }

    fn refresh(&mut self, with_engine: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let (root, base) = (self.root.clone(), self.base.clone());
        let reads = Reads {
            engine: with_engine,
            nvidia: self.gpu.vendor == gpu::Vendor::Nvidia,
            requests: (self.tab == Tab::Server).then_some(self.engine.scope).flatten(),
            compute: (self.tab == Tab::Settings && with_engine).then_some(self.engine.scope).flatten(),
        };
        self.work(cx, move || snapshot(&root, &base, reads), |v, s, cx| {
            v.busy = false;
            if let Some(e) = s.engine {
                v.base = ollama::base_from_host(e.var("OLLAMA_HOST"));
                v.engine = e;
                v.agent = agentcfg::agent_use();
            }
            if let Some(p) = s.settings {
                v.settings_read(servercfg::ServerCfg::from_pairs(&p), cx);
            }
            if let Some(p) = s.packages {
                v.packages = p;
            }
            if let Some(c) = s.compute {
                v.compute = c;
            }
            v.version = s.version;
            v.installed = s.installed.unwrap_or_default();
            v.loaded = s.loaded.unwrap_or_default();
            v.gpu = s.gpu;
            v.ram = s.ram;
            if let Some(r) = s.requests {
                v.requests = r;
            }
            // Waiting downloads start once the engine answers.
            if v.api_up() && v.queue.next_to_start().is_some() {
                v.pump(cx);
            }
            if v.chat_model.as_ref().is_some_and(|m| !v.installed.iter().any(|i| &i.name == m)) || v.chat_model.is_none() {
                v.chat_model = v.installed.iter().find(|m| !m.name.contains("embed")).map(|m| m.name.clone());
            }
        });
    }

    fn api_up(&self) -> bool {
        self.version.is_some()
    }

    fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        self.status = Some(Status { text: text.into(), bad, token });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(if bad { 5000 } else { 2600 })).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().is_some_and(|s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn report(&mut self, r: Result<String, String>, cx: &mut Context<Self>) {
        match r {
            Ok(s) => self.set_status(s, false, cx),
            Err(e) => self.set_status(e, true, cx),
        }
        self.refresh(false, cx);
    }

    // -------------------------------------------------------------- engine

    fn toggle_engine(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.engine.scope else {
            self.set_status(t("no_service"), true, cx);
            return;
        };
        let on = !self.engine.active;
        self.work(cx, move || engine::set_running(scope, on), move |v, r, cx| {
            v.report(r.map(|_| t(if on { "started" } else { "stopped_ok" }).to_string()), cx);
            v.refresh(true, cx);
        });
    }

    fn install(&mut self, pkg: gpu::Package, cx: &mut Context<Self>) {
        // The install runs in a floating terminal in front of this window (pacman asks there); the engine
        // row follows by itself (refresh), so nothing is said here unless the terminal did not open.
        if let Err(e) = engine::install(pkg, t("install_term"), t("press_enter")) {
            self.set_status(e, true, cx);
        }
    }

    // -------------------------------------------------------------- library

    fn set_source(&mut self, s: Source, cx: &mut Context<Self>) {
        if self.source == s {
            return;
        }
        self.source = s;
        self.picked = None;
        self.search.update(cx, |i, cx| i.set_placeholder(t(if s == Source::Hf { "ph_search_hf" } else { "ph_search" }), cx));
        self.run_search(cx);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).text().trim().to_string();
        self.searching = true;
        match self.source {
            Source::Ollama => self.work(cx, move || library::search(&q), |v, (found, web), _| {
                v.searching = false;
                v.found = found;
                v.from_web = web;
            }),
            Source::Hf => {
                // Hugging Face needs words to search for: an empty query lists the popular GGUF repos.
                let q = if q.is_empty() { "gguf".to_string() } else { q };
                self.work(cx, move || hf::search(&q), |v, r, cx| {
                    v.searching = false;
                    match r {
                        Ok(r) => v.repos = r,
                        Err(e) => {
                            v.repos.clear();
                            v.set_status(e, true, cx);
                        }
                    }
                })
            }
        }
        cx.notify();
    }

    fn pick(&mut self, name: String, cx: &mut Context<Self>) {
        self.picked = Some(name.clone());
        self.detail_loading = true;
        self.tags.clear();
        self.quants.clear();
        match self.source {
            Source::Ollama => self.work(cx, move || (name.clone(), library::tags(&name)), |v, (name, tags), _| {
                if v.picked.as_ref() == Some(&name) {
                    v.detail_loading = false;
                    v.tags = tags;
                }
            }),
            Source::Hf => self.work(cx, move || (name.clone(), hf::quants(&name)), |v, (name, r), cx| {
                if v.picked.as_ref() == Some(&name) {
                    v.detail_loading = false;
                    match r {
                        Ok(q) => v.quants = q,
                        Err(e) => v.set_status(e, true, cx),
                    }
                }
            }),
        }
        cx.notify();
    }

    /// The room a new model has: free VRAM plus what Ollama's own loaded models hold (it unloads them
    /// for a new one), and the RAM available now.
    fn machine(&self) -> fit::Machine {
        let held: u64 = self.loaded.iter().map(|m| m.vram).sum();
        let vram = self.gpu.vram_free().map(|f| (f + held).min(self.gpu.vram_total.unwrap_or(0))).unwrap_or(0);
        fit::Machine { vram_free: if self.gpu.offloads() { vram } else { 0 }, ram_available: self.ram.1 }
    }

    // -------------------------------------------------------------- downloads

    /// Asks for a download: it joins the queue (or a paused one of the same model goes on).
    /// `size_hint`: the size the library showed (0: unknown), for the disk check before it starts.
    fn pull(&mut self, model: String, size_hint: u64, cx: &mut Context<Self>) {
        if !self.api_up() {
            self.set_status(t("engine_needed"), true, cx);
            return;
        }
        if !names::model_ok(&model) {
            return;
        }
        // An import has nothing to pull from; its update is a re-import.
        if self.imports.is_import(&model) {
            self.set_status(t("import_no_pull"), true, cx);
            return;
        }
        if self.queue.add(&model, size_hint) {
            self.queue_changed(cx);
        }
    }

    /// Whether the model is in the download list (waiting, running, paused or failed).
    fn downloading(&self, model: &str) -> bool {
        self.queue.contains(model)
    }

    fn models_dir(&self) -> std::path::PathBuf {
        std::path::PathBuf::from(engine::models_dir(&self.engine))
    }

    /// "Needs 5.2 GB, 3.1 GB free on /var/lib/ollama".
    fn no_room(&self, remaining: u64, free: u64) -> String {
        format!("{} {}, {} {}", t("needs"), size_text(remaining + downloads::MARGIN), size_text(free), t("free_on_disk"))
    }

    /// Starts the next waiting download when none runs (after a check that it fits on the disk).
    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Some(model) = self.queue.next_to_start() {
            let item = self.queue.get(&model).cloned();
            let remaining = item.as_ref().map_or(0, |i| i.size_hint.saturating_sub(i.progress.completed()));
            if let Some(free) = downloads::free_bytes(&self.models_dir()).filter(|f| remaining > 0 && !downloads::fits(*f, remaining)) {
                let why = self.no_room(remaining, free);
                self.queue.started(&model);
                self.queue.fail(&model, why);
                continue;
            }
            if !self.api_up() {
                return;
            }
            let progress = Arc::new(Mutex::new(ollama::Progress::default()));
            let cancel = Arc::new(AtomicBool::new(false));
            let (p, c, base, m) = (progress.clone(), cancel.clone(), self.base.clone(), model.clone());
            std::thread::spawn(move || {
                let t0 = Instant::now();
                let r = ollama::pull(&base, &m, &c, |ev| {
                    if let Ok(mut g) = p.lock() {
                        g.apply(ev, t0.elapsed().as_secs_f64());
                    }
                });
                // Every way out leaves the progress over: done, or an error (a dropped stream too).
                if let Ok(mut g) = p.lock() {
                    if !g.done && g.error.is_none() {
                        g.error = Some(r.err().unwrap_or_else(|| "the download stopped".into()));
                    }
                }
            });
            self.queue.started(&model);
            self.jobs.push(Pull { model, progress, cancel });
        }
        cx.notify();
    }

    /// The list changed: start what can start and keep the state file in step.
    fn queue_changed(&mut self, cx: &mut Context<Self>) {
        self.pump(cx);
        if self.persist {
            downloads::save(&downloads::state_path(), &self.queue);
        }
        cx.notify();
    }

    fn stop_job(&mut self, model: &str) {
        if let Some(p) = self.jobs.iter().find(|p| p.model == model) {
            p.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn pause_pull(&mut self, model: &str, cx: &mut Context<Self>) {
        if self.queue.pause(model) {
            self.stop_job(model);
        }
        self.queue_changed(cx);
    }

    fn resume_pull(&mut self, model: &str, cx: &mut Context<Self>) {
        if !self.api_up() {
            self.set_status(t("engine_needed"), true, cx);
            return;
        }
        if self.queue.resume(model) {
            self.queue_changed(cx);
        }
    }

    fn remove_pull(&mut self, model: &str, cx: &mut Context<Self>) {
        if self.queue.remove(model) {
            self.stop_job(model);
        }
        self.queue_changed(cx);
    }

    /// Follows the running downloads: progress into the list, the disk check once the size is known,
    /// and finished ones out with a word in the status line.
    fn reap_pulls(&mut self, cx: &mut Context<Self>) {
        let free = (!self.jobs.is_empty()).then(|| downloads::free_bytes(&self.models_dir())).flatten();
        let mut over = Vec::new();
        for p in &self.jobs {
            let g = p.progress.lock().map(|g| g.clone()).unwrap_or_default();
            if g.done || g.error.is_some() {
                over.push((p.model.clone(), g.error.clone(), p.cancel.load(Ordering::Relaxed)));
            }
            self.queue.set_progress(&p.model, g);
        }
        // Ollama has said how big it is: stop it now if the rest does not fit.
        let mut stop = Vec::new();
        for i in self.queue.items.iter_mut().filter(|i| i.state == downloads::State::Running && !i.space_checked && i.progress.total() > 0) {
            i.space_checked = true;
            let remaining = i.progress.total().saturating_sub(i.progress.completed());
            if let Some(f) = free.filter(|f| !downloads::fits(*f, remaining)) {
                stop.push((i.model.clone(), remaining, f));
            }
        }
        for (model, remaining, f) in stop {
            let why = self.no_room(remaining, f);
            self.queue.fail(&model, why.clone());
            self.stop_job(&model);
            self.set_status(format!("{model}: {why}"), true, cx);
        }
        if over.is_empty() {
            return;
        }
        self.jobs.retain(|p| !over.iter().any(|(m, _, _)| m == &p.model));
        for (model, err, stopped) in over {
            match (err, stopped) {
                (Some(_), true) => self.queue.finished(&model, downloads::Outcome::Stopped),
                (Some(e), false) => {
                    let shown = downloads::friendly(&e).map(|k| t(k).to_string()).unwrap_or(e);
                    self.set_status(format!("{model}: {shown}"), true, cx);
                    self.queue.finished(&model, downloads::Outcome::Failed(shown));
                }
                (None, _) => {
                    self.set_status(format!("{} {model}", t("pulled")), false, cx);
                    self.queue.finished(&model, downloads::Outcome::Done);
                }
            }
        }
        self.refresh(false, cx);
        self.queue_changed(cx);
    }

    // -------------------------------------------------------------- installed and loaded

    fn keep(&mut self, model: String, keep: serde_json::Value, done_key: &'static str, cx: &mut Context<Self>) {
        let base = self.base.clone();
        self.set_status(format!("{} {model}", t("loading")), false, cx);
        self.work(cx, move || ollama::keep_alive(&base, &model, keep).map(|_| format!("{} {model}", t(done_key))), |v, r, cx| v.report(r, cx));
    }

    fn delete(&mut self, model: String, cx: &mut Context<Self>) {
        let base = self.base.clone();
        if self.selected.as_ref() == Some(&model) {
            self.selected = None;
        }
        self.work(cx, move || ollama::delete(&base, &model).map(|_| model), |v, r, cx| {
            let r = r.map(|model| {
                if v.imports.remove(&model) {
                    v.imports_changed();
                }
                format!("{} {model}", t("deleted"))
            });
            v.report(r, cx)
        });
    }

    /// Keeps the import records in their file (the real window only).
    fn imports_changed(&mut self) {
        if self.persist {
            imports::save(&imports::state_path(), &self.imports);
        }
    }

    /// Makes an imported model again from the file it came from, under the same name (the engine
    /// replaces it). Never a pull: there is nothing to pull it from.
    fn reimport(&mut self, model: String, cx: &mut Context<Self>) {
        let Some(rec) = self.imports.get(&model).cloned() else { return };
        if self.reimporting.is_some() || !self.api_up() {
            return;
        }
        let path = std::path::PathBuf::from(&rec.file);
        if let Err(k) = import::check_file(&path) {
            self.set_status(format!("{}: {}", t(k), rec.file), true, cx);
            return;
        }
        // The engine lists "name:latest"; the import is made under the name it was given.
        let name = model.strip_suffix(":latest").unwrap_or(&model).to_string();
        self.reimporting = Some(model.clone());
        self.set_status(format!("{} {model}…", t("reimporting")), false, cx);
        let base = self.base.clone();
        self.work(
            cx,
            move || import::run(&base, &path, &name, &rec.system, Arc::new(AtomicBool::new(false)), |_| {}),
            move |v, r, cx| {
                v.reimporting = None;
                if v.shown.as_ref().is_some_and(|(n, _)| n == &model) {
                    v.shown = None;
                }
                if v.selected.as_ref() == Some(&model) {
                    v.select(model.clone(), cx);
                }
                v.report(r.map(|_| format!("{} {model}", t("reimported"))), cx);
            },
        );
    }

    /// Selects an installed model and reads its details.
    fn select(&mut self, model: String, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&model) {
            self.naming = None;
        }
        self.selected = Some(model.clone());
        if self.shown.as_ref().is_some_and(|(n, _)| n == &model) {
            cx.notify();
            return;
        }
        let base = self.base.clone();
        self.work(cx, move || (model.clone(), ollama::show(&base, &model)), |v, (model, r), cx| match r {
            Ok(s) if v.selected.as_ref() == Some(&model) => v.shown = Some((model, s)),
            Ok(_) => {}
            Err(e) => v.set_status(e, true, cx),
        });
        cx.notify();
    }

    /// Opens the name field for a copy or a rename of the selected model.
    /// Opens the shared picker for a path field: a GGUF file, or a folder (`folder`); the choice is
    /// written into the field. It starts where the field points, else where the last pick was.
    fn browse(&mut self, field: Entity<TextInput>, folder: bool, title: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let memory = downloads::state_path().with_file_name("models-picker.json");
        let opts = if folder {
            os_picker::Options::folder().remember(memory, "folder")
        } else {
            os_picker::Options::open().filter(os_picker::Filter::gguf()).remember(memory, "gguf")
        };
        let typed = std::path::PathBuf::from(field.read(cx).text().trim());
        let here = if typed.is_dir() { Some(typed) } else { typed.parent().filter(|d| d.is_absolute() && d.is_dir()).map(|d| d.to_path_buf()) };
        let opts = match here {
            Some(dir) => opts.start(dir),
            None => opts,
        };
        self.picker = Some(os_picker::open(opts.title(t(title)), window, cx, move |this: &mut Self, picked, window, cx| {
            this.picker = None;
            if let Some(p) = picked.and_then(|p| p.into_iter().next()) {
                field.update(cx, |i, cx| i.replace_text(p.to_string_lossy().into_owned(), cx));
            }
            window.focus(&this.focus, cx);
            cx.notify();
        }));
        cx.notify();
    }

    // -------------------------------------------------------------- import

    fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.llama.found.first().cloned().unwrap_or_default();
        let path = cx.new(|cx| single(cx, "ph_gguf", &first));
        let name = cx.new(|cx| single(cx, "ph_imp_name", ""));
        let system = cx.new(|cx| single(cx, "default", ""));
        for input in [&path, &name, &system] {
            cx.subscribe_in(input, window, |this, _i, ev: &TextInputEvent, _w, cx| {
                if let TextInputEvent::Submit(_) = ev {
                    this.start_import(cx)
                }
            })
            .detach();
        }
        window.focus(&path.focus_handle(cx), cx);
        self.import = Some(ImportForm { path, name, system, step: Arc::new(Mutex::new(None)), cancel: Arc::new(AtomicBool::new(false)), running: false });
        cx.notify();
    }

    fn pick_import(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(f) = &self.import {
            f.path.update(cx, |i, cx| i.replace_text(path, cx));
        }
        cx.notify();
    }

    /// Stops a running import, or closes the form.
    fn close_import(&mut self, cx: &mut Context<Self>) {
        match &self.import {
            Some(f) if f.running => f.cancel.store(true, Ordering::Relaxed),
            _ => self.import = None,
        }
        cx.notify();
    }

    fn start_import(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.import else { return };
        if f.running || !self.version.is_some() {
            return;
        }
        let path = std::path::PathBuf::from(f.path.read(cx).text().trim());
        let typed = f.name.read(cx).text().trim().to_ascii_lowercase();
        let name = if typed.is_empty() { import::name_from_file(&path) } else { typed };
        let system = f.system.read(cx).text().to_string();
        let record = (path.to_string_lossy().into_owned(), system.clone());
        let fail = |f: &mut ImportForm, e: String| *f.step.lock().unwrap() = Some(import::Step::Failed(e));
        if let Err(k) = import::check_file(&path) {
            fail(f, t(k).to_string());
            cx.notify();
            return;
        }
        if !names::model_ok(&name) {
            fail(f, t("bad_name").to_string());
            cx.notify();
            return;
        }
        if self.installed.iter().any(|m| m.name == name || m.name == format!("{name}:latest")) {
            fail(f, format!("{} {name}", t("name_taken")));
            cx.notify();
            return;
        }
        f.running = true;
        f.cancel.store(false, Ordering::Relaxed);
        let (step, cancel, base) = (f.step.clone(), f.cancel.clone(), self.base.clone());
        *step.lock().unwrap() = Some(import::Step::Hashing);
        let progress = step.clone();
        self.work(
            cx,
            move || import::run(&base, &path, &name, &system, cancel, move |s| *progress.lock().unwrap() = Some(s)),
            move |v, r, cx| {
                if let Some(f) = &mut v.import {
                    f.running = false;
                    *f.step.lock().unwrap() = Some(match &r {
                        Ok(n) => import::Step::Done(n.clone()),
                        Err(e) if e.contains("cancelled") => import::Step::Failed(t("imp_cancelled").to_string()),
                        Err(e) => import::Step::Failed(e.clone()),
                    });
                }
                if let Ok(n) = r {
                    v.imports.add(&n, &record.0, &record.1);
                    v.imports_changed();
                    v.selected = Some(n);
                    v.refresh(false, cx);
                }
            },
        );
        cx.notify();
    }

    fn start_naming(&mut self, op: NameOp, window: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.selected.clone() else { return };
        let suggestion = match op {
            NameOp::Copy => format!("{}-copy", model.split(':').next().unwrap_or(&model)),
            NameOp::Rename => model.clone(),
        };
        let input = cx.new(|cx| single(cx, "ph_new_name", &suggestion));
        cx.subscribe_in(&input, window, |this, _i, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submit(_) => this.apply_naming(cx),
            TextInputEvent::Cancel => {
                this.naming = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        self.naming = Some((op, input));
        cx.notify();
    }

    fn apply_naming(&mut self, cx: &mut Context<Self>) {
        let (Some(from), Some((op, input))) = (self.selected.clone(), self.naming.as_ref()) else { return };
        let op = *op;
        let to = input.read(cx).text().trim().to_string();
        if let Err(e) = ollama::copy_body(&from, &to) {
            self.set_status(e, true, cx);
            return;
        }
        let base = self.base.clone();
        let from_name = from.clone();
        self.naming = None;
        self.work(
            cx,
            move || {
                let r = match op {
                    NameOp::Copy => ollama::copy(&base, &from, &to),
                    NameOp::Rename => ollama::rename(&base, &from, &to),
                };
                r.map(|_| to)
            },
            move |v, r, cx| match r {
                Ok(to) => {
                    let moved = match op {
                        NameOp::Copy => v.imports.copy(&from_name, &to),
                        NameOp::Rename => v.imports.rename(&from_name, &to),
                    };
                    if moved {
                        v.imports_changed();
                    }
                    v.select(to.clone(), cx);
                    v.report(Ok(format!("{} {to}", t(if op == NameOp::Copy { "copied_as" } else { "renamed_to" }))), cx);
                }
                Err(e) => v.set_status(e, true, cx),
            },
        );
    }

    /// The model joins the agent: as its local fallback, or (`main`) as the conversation's model.
    fn use_with_agent(&mut self, model: String, main: bool, cx: &mut Context<Self>) {
        let url = format!("{}/v1", self.base);
        self.work(
            cx,
            move || agentcfg::use_with_agent(&model, main, &url).map(|changed| (changed && agentcfg::reconnect(), agentcfg::agent_use())),
            move |v, r, cx| match r {
                Ok((reconnected, used)) => {
                    v.agent = used;
                    let done = t(if main { "agent_main_set" } else { "agent_added" });
                    v.set_status(if reconnected { format!("{done}. {}", t("agent_reconnecting")) } else { done.to_string() }, false, cx);
                }
                Err(e) => v.set_status(e, true, cx),
            },
        );
    }

    /// The conversation goes back to the provider list.
    fn clear_agent_main(&mut self, cx: &mut Context<Self>) {
        self.work(cx, || agentcfg::clear_main().map(|changed| (changed && agentcfg::reconnect(), agentcfg::agent_use())), |v, r, cx| match r {
            Ok((_, used)) => {
                v.agent = used;
                v.set_status(t("agent_main_cleared"), false, cx);
            }
            Err(e) => v.set_status(e, true, cx),
        });
    }

    fn open_edit(&mut self, model: String, cx: &mut Context<Self>) {
        self.open_edit_as(model, false, cx);
    }

    /// The custom version sheet: a name, then the same fields as the settings.
    fn open_custom(&mut self, model: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_edit_as(model, true, cx);
        if let Some(n) = self.edit.as_ref().and_then(|e| e.name.clone()) {
            window.focus(&n.focus_handle(cx), cx);
        }
    }

    fn open_edit_as(&mut self, model: String, custom: bool, cx: &mut Context<Self>) {
        let name = custom.then(|| {
            let path = model.rsplit_once(':').map_or(model.as_str(), |(p, _)| p);
            let base = path.rsplit('/').next().unwrap_or(path);
            let suggestion = format!("{}-custom", base.trim_start_matches("os-"));
            cx.new(|cx| single(cx, "ph_new_name", &suggestion))
        });
        let field = |cx: &mut Context<Self>| cx.new(|cx| single(cx, "default", ""));
        let system = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("default"));
            i.set_max_rows(4, cx);
            i.set_enter_newline(true, cx);
            i
        });
        self.edit = Some(Edit { model: model.clone(), name, ctx: field(cx), ngl: field(cx), temp: field(cx), top_p: field(cx), repeat: field(cx), system, context_max: None, loaded: false });
        self.selected = Some(model.clone());
        let base = self.base.clone();
        self.work(cx, move || ollama::show(&base, &model), |v, r, cx| {
            let Some(e) = v.edit.as_mut() else { return };
            match r {
                Ok(shown) => {
                    let s = ollama::Settings::from_shown(&shown);
                    let put = |i: &Entity<TextInput>, val: Option<String>, cx: &mut Context<Self>| i.update(cx, |i, cx| i.replace_text(val.unwrap_or_default(), cx));
                    put(&e.ctx, s.num_ctx.map(|x| x.to_string()), cx);
                    put(&e.ngl, s.num_gpu.map(|x| x.to_string()), cx);
                    put(&e.temp, s.temperature.map(|x| x.to_string()), cx);
                    put(&e.top_p, s.top_p.map(|x| x.to_string()), cx);
                    put(&e.repeat, s.repeat_penalty.map(|x| x.to_string()), cx);
                    put(&e.system, Some(s.system.clone()).filter(|s| !s.is_empty()), cx);
                    e.context_max = shown.context_max;
                    e.loaded = true;
                }
                Err(err) => v.set_status(err, true, cx),
            }
        });
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.edit else { return };
        let Ok(settings) = edit_settings(e, cx) else {
            self.set_status(t("bad_number"), true, cx);
            return;
        };
        if let Err(k) = settings.check() {
            let msg = match k {
                "bad_ctx" => t("bad_ctx"),
                "bad_gpu" => t("bad_gpu"),
                "bad_temp" => t("bad_temp"),
                "bad_top_p" => t("bad_top_p"),
                "bad_repeat" => t("bad_repeat"),
                _ => t("bad_system"),
            };
            self.set_status(msg, true, cx);
            return;
        }
        let (base, from) = (self.base.clone(), e.model.clone());
        if let Some(input) = &e.name {
            let name = input.read(cx).text().trim().to_ascii_lowercase();
            if !names::model_ok(&name) {
                self.set_status(t("bad_name"), true, cx);
                return;
            }
            if self.installed.iter().any(|m| imports::full_name(&m.name) == imports::full_name(&name)) {
                self.set_status(format!("{} {name}", t("name_taken")), true, cx);
                return;
            }
            self.work(cx, move || ollama::create_custom(&base, &name, &from, &settings), |v, r, cx| match r {
                Ok(name) => {
                    v.imports.add_made(&name);
                    v.imports_changed();
                    v.edit = None;
                    v.select(name.clone(), cx);
                    v.report(Ok(format!("{} {name}", t("created_as"))), cx);
                }
                Err(e) => v.set_status(e, true, cx),
            });
            return;
        }
        self.work(cx, move || ollama::create(&base, &from, &settings), |v, r, cx| match r {
            Ok(name) => {
                v.edit = None;
                v.selected = Some(name.clone());
                v.report(Ok(format!("{} {name}", t("saved_as"))), cx);
            }
            Err(e) => v.set_status(e, true, cx),
        });
    }

    // -------------------------------------------------------------- chat

    fn send_chat(&mut self, cx: &mut Context<Self>) {
        let text = self.chat_input.read(cx).text().trim().to_string();
        let Some(model) = self.chat_model.clone() else { return };
        if text.is_empty() || self.run.is_some() {
            return;
        }
        let opts = match self.chat_opts.read(cx) {
            Ok(o) => o,
            Err(k) => {
                self.set_status(t(k), true, cx);
                return;
            }
        };
        self.chat_input.update(cx, |i, cx| i.replace_text(String::new(), cx));
        self.messages.push(("user".into(), text));
        let out = Arc::new(Mutex::new(playground::Stream::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (o, c, base, m, history) = (out.clone(), cancel.clone(), self.base.clone(), model.clone(), self.messages.clone());
        std::thread::spawn(move || {
            let r = ollama::chat(&base, &m, &history, &opts, &c, |chunk| {
                if let Ok(mut g) = o.lock() {
                    g.apply(chunk);
                }
            });
            if let Ok(mut g) = o.lock() {
                g.finish(r);
            }
        });
        self.run = Some(ChatRun { model, out, cancel });
        cx.notify();
    }

    fn reap_chat(&mut self, cx: &mut Context<Self>) {
        let Some(run) = &self.run else { return };
        let s = run.out.lock().map(|g| g.clone()).unwrap_or_else(|_| playground::Stream { done: true, ..Default::default() });
        if !s.done {
            return;
        }
        let model = run.model.clone();
        self.run = None;
        if !s.text.is_empty() {
            self.messages.push(("assistant".into(), s.text));
        }
        if let Some(tps) = s.tps {
            self.last_tps = Some(tps);
            self.last_tokens = s.tokens;
            tilestate::save(&model, tps);
        }
        let err = s.error;
        if let Some(e) = err {
            self.set_status(e, true, cx);
        }
    }

    fn stop_chat(&mut self) {
        if let Some(r) = &self.run {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }

    // -------------------------------------------------------------- server

    // -------------------------------------------------------------- settings

    /// The settings as the form shows them: the choices, and the typed fields read now.
    fn draft_now(&self, cx: &App) -> servercfg::ServerCfg {
        let mut d = self.draft.clone();
        let text = |i: &Entity<TextInput>| i.read(cx).text().trim().to_string();
        d.port = text(&self.port_input).parse().unwrap_or(if text(&self.port_input).is_empty() { 11434 } else { 1 });
        d.origins = text(&self.origins);
        d.models = text(&self.models_input);
        d
    }

    /// Whether the form differs from what is applied.
    fn settings_dirty(&self, cx: &App) -> bool {
        self.draft_now(cx) != self.saved_cfg
    }

    /// The settings read from the drop-in: the form follows them unless it is being edited.
    fn settings_read(&mut self, cfg: servercfg::ServerCfg, cx: &mut Context<Self>) {
        let editing = self.settings_dirty(cx);
        self.saved_cfg = cfg.clone();
        if !editing {
            self.set_form(cfg, cx);
        }
    }

    fn set_form(&mut self, cfg: servercfg::ServerCfg, cx: &mut Context<Self>) {
        let put = |i: &Entity<TextInput>, s: String, cx: &mut Context<Self>| i.update(cx, |i, cx| i.replace_text(s, cx));
        put(&self.port_input, if cfg.port == 11434 || cfg.port == 0 { String::new() } else { cfg.port.to_string() }, cx);
        put(&self.origins, cfg.origins.clone(), cx);
        put(&self.models_input, cfg.models.clone(), cx);
        self.draft = cfg;
        cx.notify();
    }

    /// Writes the form (the root helper for the system service) and restarts Ollama.
    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.engine.scope else {
            self.set_status(t("no_service"), true, cx);
            return;
        };
        let cfg = self.draft_now(cx);
        if let Err(k) = cfg.check() {
            self.set_status(t(k), true, cx);
            return;
        }
        self.applying = true;
        self.work(cx, move || engine::apply_settings(scope, &cfg).map(|_| cfg), |v, r, cx| {
            v.applying = false;
            match r {
                Ok(cfg) => {
                    v.saved_cfg = cfg.clone();
                    v.set_form(cfg, cx);
                    v.set_status(t("applied_restarted"), false, cx);
                }
                Err(e) => v.set_status(e, true, cx),
            }
            v.refresh(true, cx);
        });
        cx.notify();
    }

    /// Starts, stops, restarts, enables or disables the Ollama service.
    fn service(&mut self, verb: engine::Verb, cx: &mut Context<Self>) {
        let Some(scope) = self.engine.scope else {
            self.set_status(t("no_service"), true, cx);
            return;
        };
        self.applying = true;
        self.work(cx, move || engine::service(scope, verb), move |v, r, cx| {
            v.applying = false;
            match r {
                Ok(()) => v.set_status(t(match verb {
                    engine::Verb::Start => "started",
                    engine::Verb::Stop => "stopped_ok",
                    engine::Verb::Restart => "restarted",
                    engine::Verb::Enable => "enabled_boot",
                    engine::Verb::Disable => "disabled_boot",
                }), false, cx),
                Err(e) => v.set_status(e, true, cx),
            }
            v.refresh(true, cx);
        });
        cx.notify();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_status(t("copied"), false, cx);
    }

    fn llama_toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(mut c) = self.llama.child.take() {
            let _ = c.kill();
            let _ = c.wait();
            self.llama.serving = None;
            cx.notify();
            return;
        }
        let num = |i: &Entity<TextInput>, cx: &App| i.read(cx).text().trim().parse::<u32>().ok();
        let flags = llamacpp::Flags {
            model: self.llama.file.read(cx).text().trim().to_string(),
            ctx: num(&self.llama.ctx, cx).unwrap_or(0),
            ngl: num(&self.llama.ngl, cx).unwrap_or(1000),
            port: num(&self.llama.port, cx).unwrap_or(0).min(65535) as u16,
        };
        match llamacpp::argv(&flags, |p| p.is_file()) {
            Ok(argv) => match llamacpp::start(&argv, &engine::cache_dir().join("llama-server.log")) {
                Ok(child) => {
                    self.llama.child = Some(child);
                    self.llama.serving = Some(flags.port);
                    self.llama.exited = None;
                }
                Err(e) => self.set_status(e, true, cx),
            },
            Err(k) => self.set_status(t(k), true, cx),
        }
        cx.notify();
    }

    fn reap_llama(&mut self) {
        if let Some(c) = self.llama.child.as_mut() {
            if let Ok(Some(_)) = c.try_wait() {
                self.llama.child = None;
                self.llama.serving = None;
                self.llama.exited = Some(llamacpp::last_line(&engine::cache_dir().join("llama-server.log")));
            }
        }
    }

    // -------------------------------------------------------------- confirm and keys

    fn ask(&mut self, c: Confirm, cx: &mut Context<Self>) {
        self.confirm = Some(c);
        cx.notify();
    }

    fn confirm_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.confirm.take() {
            Some(Confirm::Delete(m)) => self.delete(m, cx),
            // The form changes; nothing is applied before Apply.
            Some(Confirm::Lan) => self.draft.lan = true,
            Some(Confirm::Install(p)) => self.install(p, cx),
            Some(Confirm::Quit) => {
                self.closing = true;
                window.remove_window();
            }
            None => {}
        }
        cx.notify();
    }

    /// Whether the window may close now; with downloads running it asks first (they stop, and come
    /// back paused next time).
    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.closing || self.queue.running() == 0 {
            return true;
        }
        self.confirm = Some(Confirm::Quit);
        cx.notify();
        false
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(cx) {
            window.remove_window();
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            // The picker has the keyboard (its fields pass typed keys on).
            return;
        }
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control;
        let asking = self.confirm.is_some();
        match ks.key.as_str() {
            "enter" if asking => self.confirm_yes(window, cx),
            "escape" if asking => {
                self.confirm = None;
                cx.notify();
            }
            "escape" if self.edit.is_some() => {
                self.edit = None;
                cx.notify();
            }
            "escape" => self.close(window, cx),
            "f" if ctrl => {
                self.tab = Tab::Library;
                window.focus(&self.search.focus_handle(cx), cx);
            }
            "/" => {
                self.tab = Tab::Library;
                window.focus(&self.search.focus_handle(cx), cx);
            }
            "r" if ctrl => self.refresh(true, cx),
            k if ctrl && k.len() == 1 && ("1"..="6").contains(&k) => {
                self.tab = Tab::ALL[k.parse::<usize>().unwrap_or(1) - 1];
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

// ------------------------------------------------------------------ drawing

/// An icon-only key with its words as the tooltip.
fn key(id: impl Into<gpui::ElementId>, ic: Icon, tip_text: &'static str, ink: Rgba) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip(t(tip_text)))
        .child(icon(ic, 15.0, ink))
}

/// An icon and words, the action colour: the one thing to do here (download, install, save, send).
fn action(id: impl Into<gpui::ElementId>, ic: Icon, text: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(8.0))
        .bg(style::accent())
        .cursor_pointer()
        .child(icon(ic, 14.0, style::accent_ink()))
        .child(label(t(text), style::accent_ink()))
}

/// An icon and words on a plain key.
fn plain(id: impl Into<gpui::ElementId>, ic: Icon, text: impl Into<SharedString>, ink: Rgba) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .rounded(px(8.0))
        .bg(style::key())
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
        .child(icon(ic, 14.0, ink))
        .child(label(text, ink))
}

fn segment(id: &'static str, text: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(24.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .cursor_pointer()
        // The kit's latched segment (os-files' key cap, without a seam inside the well's).
        .when(on, |d| d.bg(style::key()))
        .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
        .child(label(t(text), if on { style::text() } else { style::muted() }))
}

/// A well of segments on the desk with a seam (the kit's `well`, at this row's height).
fn segmented() -> gpui::Div {
    div().flex().flex_none().gap(px(2.0)).p(px(2.0)).rounded(px(8.0)).bg(style::bg()).border_1().border_color(style::edge())
}

/// A fill bar; `alert` in the alert red.
fn meter(frac: f32, alert: bool) -> gpui::Div {
    let f = frac.clamp(0.0, 1.0);
    let ink = if alert { style::red() } else { style::text() }; // red: NEEDS-YOU (almost full)
    div().h(px(6.0)).w_full().rounded_full().bg(style::dot_off_tile()).child(div().h_full().w(gpui::relative(f)).rounded_full().bg(ink))
}

/// os-files' raised pane (`kit::pane`), padded like a section.
fn panel() -> gpui::Div {
    kit::pane().p(px(kit::m::SECTION_PAD)).flex().flex_col().gap(px(10.0))
}

fn head(ic: Icon, text: &'static str) -> gpui::Div {
    div().flex().items_center().gap(px(6.0)).child(icon(ic, 14.0, style::muted())).child(label(t(text), style::muted()))
}

/// The key beside a path field that opens the shared picker.
fn browse_key(id: &'static str, words: &'static str) -> gpui::Stateful<gpui::Div> {
    Key::new(id, Icon::FolderOpen, t(words)).el()
}

fn input_box(input: &Entity<TextInput>) -> gpui::Div {
    // os-files' edit field: sunken on the desk with a seam.
    kit::sunken().h(px(30.0)).px(px(10.0)).flex().items_center().child(div().flex_1().min_w_0().child(input.clone()))
}

fn verdict_cell(v: fit::Verdict) -> gpui::Div {
    let (ic, text, ink) = match v {
        fit::Verdict::Gpu => (Icon::Check, t("fit_gpu").to_string(), style::text()),
        fit::Verdict::Partial(s) => (Icon::Gauge, format!("{} {:.0}%", t("fit_partial"), s * 100.0), style::muted()),
        fit::Verdict::Cpu => (Icon::Cpu, t("fit_cpu").to_string(), style::muted()),
        fit::Verdict::TooBig => (Icon::Alert, t("fit_big").to_string(), style::red()), // red: NEEDS-YOU (it will not run)
    };
    div().flex().items_center().gap(px(6.0)).child(icon(ic, 13.0, ink)).child(label(text, ink))
}

impl Models {
    /// os-files' header: the focus dot, the tabs as its keys with words (latched: a key cap with the
    /// lit seam), refresh and the window keys.
    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = kit::cluster().children(Tab::ALL.iter().enumerate().map(|(i, tab)| {
            let on = self.tab == *tab;
            let tab = *tab;
            div()
                .id(("tab", i))
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(kit::m::KEY_R))
                .cursor_pointer()
                .border_1()
                .border_color(if on { gpui::Hsla::from(style::edge_lit()) } else { gpui::transparent_black() })
                .when(on, |d| d.bg(style::key()))
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip_keys(t(tab.key()), ["CTRL 1", "CTRL 2", "CTRL 3", "CTRL 4", "CTRL 5", "CTRL 6"][i]))
                .child(icon(tab.icon(), 15.0, if on { style::text() } else { style::muted() }))
                .child(label(t(tab.key()), if on { style::text() } else { style::muted() }))
                .on_click(cx.listener(move |this, _e, _w, cx| {
                    this.tab = tab;
                    if tab == Tab::Server || tab == Tab::Settings {
                        this.refresh(tab == Tab::Settings, cx);
                    }
                    cx.notify();
                }))
        }));
        kit::title_strip(focused)
            .child(tabs)
            .child(kit::spacer())
            .child(Key::new("m-refresh", Icon::Refresh, t("refresh")).el().on_click(cx.listener(|this, _e, _w, cx| this.refresh(true, cx))))
            .child(kit::window_keys())
    }

    // ---------------------------------------------------------- the machine column

    fn render_side(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.engine;
        let (state, ink) = if !st.installed() {
            (t("not_installed"), style::muted())
        } else if self.api_up() {
            (t("running"), style::text())
        } else if st.scope.is_none() {
            (t("no_service"), style::muted())
        } else {
            (t("stopped"), style::muted())
        };
        let engine_box = panel()
            .child(head(Icon::Cpu, "engine"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().flex().flex_col().gap(px(2.0)).child(body("Ollama", style::text())).child(label(self.version.clone().map(|v| format!("{state}  {v}")).unwrap_or_else(|| state.to_string()), ink)))
                    .when(st.installed() && st.scope.is_some(), |d| {
                        let on = st.active;
                        d.child(key("m-engine", if on { Icon::Stop } else { Icon::Play }, if on { "stop" } else { "start" }, if on { style::muted() } else { style::accent() }).on_click(cx.listener(|this, _e, _w, cx| this.toggle_engine(cx))))
                    }),
            );
        let g = &self.gpu;
        let frac = |a: u64, b: u64| if b == 0 { 0.0 } else { a as f32 / b as f32 };
        let gpu_box = panel()
            .child(head(Icon::Gauge, "gpu"))
            .child(body(if g.vendor == gpu::Vendor::None { t("cpu_only").to_string() } else { g.name.clone() }, style::text()))
            .when(g.integrated && g.vendor != gpu::Vendor::None, |d| d.child(label(t("integrated"), style::faint())))
            .when(g.vendor != gpu::Vendor::None && !g.driver, |d| d.child(label(t("no_driver"), style::faint())))
            .when_some(g.vram_total.filter(|_| !g.integrated), |d, total| {
                let used = g.vram_used.unwrap_or(0);
                d.child(div().flex().justify_between().child(label(t("vram"), style::faint())).child(label(format!("{} / {}", size_text(used), size_text(total)), style::muted())))
                    .child(meter(frac(used, total), frac(used, total) >= 0.95))
            })
            .child({
                let (total, avail) = self.ram;
                let used = total.saturating_sub(avail);
                div().flex().flex_col().gap(px(10.0))
                    .child(div().flex().justify_between().child(label(t("ram"), style::faint())).child(label(format!("{} / {}", size_text(used), size_text(total)), style::muted())))
                    .child(meter(frac(used, total), frac(used, total) >= 0.95))
            });
        let loaded_box = panel().child(head(Icon::MemoryStick, "loaded_short")).child(if self.loaded.is_empty() {
            label(t("nothing_loaded"), style::faint()).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(self.loaded.iter().map(|m| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(div().flex().justify_between().gap(px(8.0)).child(label(m.name.clone(), style::text()).min_w_0().truncate()).child(label(format!("{}  {} {:.0}%", size_text(m.size), t("gpu"), m.gpu_share() * 100.0), style::muted()).flex_none()))
                        .child(meter(m.gpu_share(), false))
                }))
                .into_any_element()
        });
        let free = (!self.queue.items.is_empty()).then(|| downloads::free_bytes(&self.models_dir())).flatten();
        let downloads = (!self.queue.items.is_empty()).then(|| {
            let right = free.map(|f| label(format!("{} {}", size_text(f), t("free_short")), style::faint()));
            panel().child(div().flex().items_center().justify_between().child(head(Icon::Download, "downloads")).children(right)).children(self.queue.items.iter().enumerate().map(|(i, item)| {
                use downloads::State;
                let g = &item.progress;
                let (m1, m2, m3) = (item.model.clone(), item.model.clone(), item.model.clone());
                let (line, ink) = match &item.state {
                    State::Running if g.total() > 0 => {
                        let eta = g.eta().map(|s| format!("  {}", clock_text(s))).unwrap_or_default();
                        (format!("{:.0}%  {} / {}  {}/s{eta}", g.fraction() * 100.0, size_text(g.completed()), size_text(g.total()), size_text(g.speed as u64)), style::muted())
                    }
                    State::Running => (if g.status.is_empty() { t("starting").to_string() } else { g.status.clone() }, style::muted()),
                    State::Queued => (t("queued").to_string(), style::faint()),
                    State::Paused if g.total() > 0 => (format!("{}  {:.0}%  {} / {}", t("paused"), g.fraction() * 100.0, size_text(g.completed()), size_text(g.total())), style::faint()),
                    State::Paused => (t("paused").to_string(), style::faint()),
                    State::Failed(e) => (e.clone(), style::red()), // red: NEEDS-YOU (the download stopped)
                };
                let running = matches!(item.state, State::Running | State::Queued);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(label(item.model.clone(), style::text()).flex_1().min_w_0().truncate())
                            .child(if running {
                                key(("pause-pull", i), Icon::Pause, "pause_pull", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.pause_pull(&m1, cx)))
                            } else {
                                key(("resume-pull", i), Icon::Play, "resume_pull", style::accent()).on_click(cx.listener(move |this, _e, _w, cx| this.resume_pull(&m2, cx)))
                            })
                            .child(key(("remove-pull", i), Icon::Close, "remove_pull", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.remove_pull(&m3, cx)))),
                    )
                    .child(meter(g.fraction(), false))
                    .child(label(line, ink).font_features(style::tabular()).truncate())
            }))
        });
        div().w(px(SIDE_W)).flex_none().flex().flex_col().gap(px(PAD)).child(engine_box).child(gpu_box).children(downloads).child(loaded_box)
    }

    /// Shown where the engine is needed and missing: what to install and the key that opens the
    /// terminal.
    fn render_install(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let rec = gpu::recommend(&self.gpu);
        let note = |p: gpu::Package| match p {
            gpu::Package::Cuda => t("pkg_cuda"),
            gpu::Package::Rocm => t("pkg_rocm"),
            gpu::Package::Vulkan => t("pkg_vulkan"),
            gpu::Package::Cpu => t("pkg_cpu"),
        };
        panel()
            .flex_1()
            .p(px(28.0))
            .gap(px(14.0))
            .child(dotmatrix::dot_icon(dotmatrix::MODELS, 4.0, style::text(), style::dot_off_tile()))
            .child(div().font_family(style::sans()).text_size(px(style::size::LEAD)).text_color(style::text()).child(t("install_title")))
            .child(body(t("install_body"), style::muted()).max_w(px(560.0)))
            .child(div().flex().flex_col().gap(px(6.0)).max_w(px(560.0)).children(gpu::Package::ALL.iter().enumerate().map(|(i, p)| {
                let p = *p;
                let on = p == rec;
                div()
                    .id(("pkg", i))
                    .h(px(ROW_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(6.0))
                    .when(on, |d| d.bg(style::key()))
                    .child(div().w(px(130.0)).flex_none().child(label(p.name(), style::text())))
                    .child(label(note(p), style::muted()).flex_1())
                    .when(on, |d| d.child(label(t("recommended"), style::faint())))
                    .child(action(("install", i), Icon::Download, "install").on_click(cx.listener(move |this, _e, _w, cx| this.ask(Confirm::Install(p), cx))))
            })))
            .into_any_element()
    }

    // ---------------------------------------------------------- library

    fn render_library(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let src = self.source;
        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                segmented()
                    .child(segment("src-ollama", "src_ollama", src == Source::Ollama).on_click(cx.listener(|this, _e, _w, cx| this.set_source(Source::Ollama, cx))))
                    .child(segment("src-hf", "src_hf", src == Source::Hf).on_click(cx.listener(|this, _e, _w, cx| this.set_source(Source::Hf, cx)))),
            )
            .child(input_box(&self.search).flex_1())
            .child(key("m-search", Icon::Search, "ph_search", style::muted()).on_click(cx.listener(|this, _e, _w, cx| this.run_search(cx))));
        let note = if self.searching {
            Some(label(t("searching"), style::faint()))
        } else if src == Source::Ollama && !self.from_web {
            Some(label(t("builtin"), style::faint()))
        } else {
            None
        };
        // Capability filters and "fits this machine" (the Ollama library only: Hugging Face repos carry
        // neither).
        let filters = (src == Source::Ollama).then(|| {
            let this = cx.entity().downgrade();
            let picked = self.cap_filter.and_then(|c| library::CAPS.iter().position(|x| *x == c)).map_or(0, |i| i + 1);
            let segs = std::iter::once("cap_all").chain(library::CAPS.iter().map(|c| cap_key(c))).map(|k| kit::Seg::Text(t(k).into())).collect();
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().w(px(440.0)).flex_none().child(kit::choice("caps", segs, Some(picked), true, move |i, _w, cx| {
                    let _ = this.update(cx, |v, cx| {
                        v.cap_filter = if *i == 0 { None } else { library::CAPS.get(*i - 1).copied() };
                        cx.notify();
                    });
                })))
                .child(div().flex_1())
                .child(label(t("fits_only"), if self.fits_only { style::text() } else { style::muted() }))
                .child(kit::switch("fits-only", self.fits_only).on_click(cx.listener(|this, _e, _w, cx| {
                    this.fits_only = !this.fits_only;
                    cx.notify();
                })))
        });
        // Any `name:tag` (or `namespace/name`) typed in the search field can be pulled as it is.
        let typed = self.search.read(cx).text().trim().to_string();
        let free_pull = (src == Source::Ollama && (typed.contains(':') || typed.contains('/')) && names::model_ok(&typed)).then(|| {
            let have = self.installed.iter().any(|m| m.name == typed);
            let pulling = self.downloading(&typed);
            let n = typed.clone();
            div()
                .h(px(ROW_H + 4.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(6.0))
                .bg(style::bg())
                .child(icon(Icon::Download, 14.0, style::muted()))
                .child(label(format!("{} {typed}", t("pull_typed")), style::text()).flex_1().min_w_0().truncate())
                .child(if have || pulling {
                    icon(if have { Icon::Check } else { Icon::Loader }, 15.0, style::muted()).into_any_element()
                } else {
                    key("pull-typed", Icon::Download, "pull", style::accent()).on_click(cx.listener(move |this, _e, _w, cx| this.pull(n.clone(), 0, cx))).into_any_element()
                })
        });
        let machine = self.machine();
        let fits = |name: &str| library::smallest(name).is_none_or(|b| fit::estimate(b, fit::DEFAULT_CTX, None, None, machine) != fit::Verdict::TooBig);
        let list: Vec<gpui::AnyElement> = match src {
            Source::Ollama => self
                .found
                .iter()
                .filter(|m| library::has_cap(m, self.cap_filter) && (!self.fits_only || fits(&m.name)))
                .enumerate()
                .map(|(i, m)| {
                    let on = self.picked.as_ref() == Some(&m.name);
                    let name = m.name.clone();
                    let mut meta = m.sizes.join(" ");
                    if !m.caps.is_empty() {
                        meta = format!("{meta}  {}", m.caps.iter().map(|c| t(cap_key(c))).collect::<Vec<_>>().join(" "));
                    }
                    div()
                        .id(("model", i))
                        .px(px(10.0))
                        .py(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .when(on, |d| d.bg(style::key()))
                        .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
                        .child(div().flex().justify_between().gap(px(8.0)).child(body(m.name.clone(), style::text())).child(label(m.pulls.clone(), style::faint())))
                        .child(body(m.about.clone(), style::muted()).text_size(px(12.0)).line_height(px(17.0)).max_h(px(34.0)).overflow_hidden())
                        .child(label(meta.trim().to_string(), style::faint()).truncate())
                        .on_click(cx.listener(move |this, _e, _w, cx| this.pick(name.clone(), cx)))
                        .into_any_element()
                })
                .collect(),
            Source::Hf => self
                .repos
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let on = self.picked.as_ref() == Some(&r.id);
                    let id = r.id.clone();
                    div()
                        .id(("repo", i))
                        .h(px(ROW_H + 4.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .when(on, |d| d.bg(style::key()))
                        .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
                        .child(body(r.id.clone(), style::text()).min_w_0().truncate())
                        .child(div().flex().flex_none().items_center().gap(px(4.0)).child(icon(Icon::Download, 12.0, style::faint())).child(label(compact(r.downloads), style::faint())))
                        .on_click(cx.listener(move |this, _e, _w, cx| this.pick(id.clone(), cx)))
                        .into_any_element()
                })
                .collect(),
        };
        let empty = list.is_empty() && !self.searching;
        let left = div()
            .w(gpui::relative(0.44))
            .flex_none()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(note)
            .children(free_pull)
            .child(if empty { label(t("no_results"), style::faint()).into_any_element() } else { div().id("results").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.0)).children(list).into_any_element() });
        panel().flex_1().min_h_0().child(bar).children(filters).child(div().flex_1().min_h_0().flex().gap(px(PAD)).child(left).child(self.render_detail(cx))).into_any_element()
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let base = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap(px(8.0)).pl(px(PAD)).border_l_1().border_color(style::edge());
        let Some(picked) = self.picked.clone() else {
            return base.items_center().justify_center().child(label(t("pick_model"), style::faint())).into_any_element();
        };
        let m = self.machine();
        let installed = |name: &str| self.installed.iter().any(|i| i.name == name || i.name == format!("{name}:latest"));
        // (pull name, label, size, extra, params)
        let rows: Vec<(String, String, u64, String, Option<f64>)> = match self.source {
            Source::Ollama => self
                .tags
                .iter()
                .map(|tag| {
                    let short = tag.name.split_once(':').map_or(tag.name.as_str(), |(_, t)| t).to_string();
                    // The catalogue's count, else the tag's own label ("8b", "8b-instruct-q8_0").
                    let params = fit::params_b(&tag.params).or_else(|| fit::params_b(short.split('-').next().unwrap_or("")));
                    let extra = if tag.quant.is_empty() { tag.context.clone() } else { tag.quant.clone() };
                    (tag.name.clone(), short, tag.size, extra, params)
                })
                .collect(),
            Source::Hf => self
                .quants
                .iter()
                .filter_map(|q| {
                    let name = names::hf_ref(&picked, &q.quant)?;
                    let extra = if q.parts > 1 { format!("{} {}", q.parts, t("parts")) } else { String::new() };
                    // No parameter count on Hugging Face: from the file size and the quant's bits.
                    let params = Some(q.size as f64 * 8.0 / fit::bits_of(&q.quant) / 1e9);
                    Some((name, q.quant.clone(), q.size, extra, params))
                })
                .collect(),
        };
        let model = match self.source {
            Source::Ollama => self.found.iter().find(|f| f.name == picked).cloned().unwrap_or_default(),
            Source::Hf => library::Model::default(),
        };
        let about = model.about.clone();
        // "128K context  Apache 2.0  qwen3  tools thinking": what the catalogue knows.
        let facts: Vec<String> = [
            model.context.map(|c| format!("{} {}", library::context_text(c), t("context"))),
            Some(model.license.clone()).filter(|l| !l.is_empty()),
            Some(model.family.clone()).filter(|f| !f.is_empty()),
            Some(model.caps.iter().map(|c| t(cap_key(c))).collect::<Vec<_>>().join(" ")).filter(|c| !c.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let can_pull = self.api_up();
        let rows: Vec<gpui::AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(i, (name, short, size, extra, params))| {
                let v = (size > 0).then(|| fit::estimate(size, fit::DEFAULT_CTX, None, params, m));
                let have = installed(&name);
                let pulling = self.downloading(&name);
                let n = name.clone();
                div()
                    .id(("tag", i))
                    .h(px(ROW_H + 2.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(6.0))
                    .hover(|s| s.bg(style::key_hover()))
                    .child(label(short, style::text()).flex_1().min_w_0().truncate())
                    .child(label(if size > 0 { size_text(size) } else { String::new() }, style::muted()).w(px(64.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                    .child(label(extra, style::faint()).w(px(64.0)).flex_none().truncate())
                    .child(div().w(px(150.0)).flex_none().children(v.map(verdict_cell)))
                    .child(div().w(px(32.0)).flex_none().flex().justify_end().child(if have {
                        div().size(px(28.0)).flex().items_center().justify_center().child(icon(Icon::Check, 15.0, style::muted())).into_any_element()
                    } else if pulling {
                        div().size(px(28.0)).flex().items_center().justify_center().child(icon(Icon::Loader, 15.0, style::muted())).into_any_element()
                    } else {
                        key(("pull", i), Icon::Download, "pull", if can_pull { style::accent() } else { style::faint() }).on_click(cx.listener(move |this, _e, _w, cx| this.pull(n.clone(), size, cx))).into_any_element()
                    }))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty() && !self.detail_loading;
        base.child(div().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(picked.clone()))
            .when(!about.is_empty(), |d| d.child(body(about, style::muted())))
            .when(!facts.is_empty(), |d| d.child(label(facts.join("  "), style::muted())))
            .child(label(t("fit_note"), style::faint()))
            .when(!can_pull, |d| d.child(label(t("engine_needed"), style::muted())))
            .child(if self.detail_loading {
                label(t("loading"), style::faint()).into_any_element()
            } else if empty {
                label(t(if self.source == Source::Hf { "no_quants" } else { "no_results" }), style::faint()).into_any_element()
            } else {
                div().id("tags").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
            })
            .into_any_element()
    }

    // ---------------------------------------------------------- installed

    fn render_installed(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let total: u64 = self.installed.iter().map(|m| m.size).sum();
        let columns = div()
            .flex()
            .items_center()
            .px(px(8.0))
            .gap(px(10.0))
            .child(label(t("col_name"), style::faint()).flex_1())
            .child(label(t("col_params"), style::faint()).w(px(64.0)).flex_none())
            .child(label(t("col_quant"), style::faint()).w(px(72.0)).flex_none())
            .child(label(t("col_size"), style::faint()).w(px(64.0)).flex_none().flex().justify_end())
            .child(div().w(px(3.0 * 30.0)).flex_none());
        let rows: Vec<gpui::AnyElement> = self
            .installed
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let name = m.name.clone();
                let sel = self.selected.as_ref() == Some(&name);
                let loaded = self.loaded.iter().find(|l| l.name == name);
                let pinned = loaded.is_some_and(|l| l.pinned());
                let agent = self.agent.fallback.as_ref() == Some(&name) || self.agent.main.as_ref() == Some(&name);
                let gid = SharedString::from(format!("row-{i}"));
                let (n1, n2, n3, n6) = (name.clone(), name.clone(), name.clone(), name.clone());
                div()
                    .id(("installed", i))
                    .group(gid.clone())
                    .h(px(ROW_H + 4.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(6.0))
                    .when(sel, |d| d.bg(style::key()))
                    .when(!sel, |d| d.hover(|s| s.bg(style::key_hover())))
                    .on_click(cx.listener(move |this, _e, _w, cx| this.select(n6.clone(), cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(body(m.name.clone(), style::text()).truncate())
                            .when(loaded.is_some(), |d| d.child(icon(Icon::MemoryStick, 12.0, style::muted())))
                            .when(agent, |d| d.child(icon(Icon::Bot, 12.0, style::agent()))),
                    )
                    .child(label(m.params.clone(), style::muted()).w(px(64.0)).flex_none())
                    .child(label(m.quant.clone(), style::muted()).w(px(72.0)).flex_none().truncate())
                    .child(label(size_text(m.size), style::muted()).w(px(64.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                    .child(
                        div()
                            .w(px(3.0 * 30.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .gap(px(2.0))
                            .invisible()
                            .when(sel, |d| d.visible())
                            .group_hover(gid.clone(), |s| s.visible())
                            .child(if loaded.is_some() {
                                key(("unload", i), Icon::Stop, "unload", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n1.clone(), json!(0), "unloaded", cx)))
                            } else {
                                key(("load", i), Icon::Play, "load", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n1.clone(), json!("30m"), "loaded", cx)))
                            })
                            .child(if pinned {
                                key(("unpin", i), Icon::PinOff, "unpin", style::text()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n2.clone(), json!("5m"), "loaded", cx)))
                            } else {
                                key(("pin", i), Icon::Pin, "pin", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n2.clone(), json!(-1), "pinned", cx)))
                            })
                            .child(key(("edit", i), Icon::Sliders, "settings", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.open_edit(n3.clone(), cx)))),
                    )
                    .into_any_element()
            })
            .collect();
        let free = downloads::free_bytes(&self.models_dir());
        let disk = match free {
            Some(f) => format!("{} {}  {} {}", t("on_disk"), size_text(total), size_text(f), t("free_short")),
            None => format!("{} {}", t("on_disk"), size_text(total)),
        };
        let list = panel()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(head(Icon::HardDrive, "tab_installed"))
                    .child(kit::spacer())
                    .child(label(disk, style::muted()))
                    .when(self.import.is_none(), |d| {
                        d.child(Key::new("import-open", Icon::FilePlus, t("import")).el().on_click(cx.listener(|this, _e, window, cx| this.open_import(window, cx))))
                    }),
            )
            .children(self.import.as_ref().map(|f| self.render_import(f, cx)))
            .child(columns)
            .child(if rows.is_empty() {
                div().flex_1().flex().items_center().justify_center().child(label(t("none_installed"), style::faint())).into_any_element()
            } else {
                div().id("installed").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
            });
        let top = div().flex_1().min_h_0().flex().gap(px(PAD)).child(list).children(self.selected.clone().filter(|_| self.edit.is_none()).map(|m| self.render_details(&m, cx)));
        match &self.edit {
            Some(e) => div().flex_1().min_h_0().flex().flex_col().gap(px(PAD)).child(top).child(self.render_edit(e, cx)).into_any_element(),
            None => top.into_any_element(),
        }
    }

    /// The import form: a GGUF file, the model's name, an optional system prompt; then its progress.
    fn render_import(&self, f: &ImportForm, cx: &mut Context<Self>) -> gpui::AnyElement {
        let step = f.step.lock().map(|s| s.clone()).unwrap_or(None);
        let field = |k: &'static str, input: &Entity<TextInput>| kit::row(t(k), div().flex_1().child(input_box(input)));
        let state = match &step {
            None => None,
            Some(import::Step::Hashing) => Some((t("imp_hashing").to_string(), style::muted())),
            Some(import::Step::Sending(n, total)) => Some((format!("{} {}%", t("imp_sending"), if *total == 0 { 0 } else { n * 100 / total }), style::muted())),
            Some(import::Step::Creating) => Some((t("imp_creating").to_string(), style::muted())),
            Some(import::Step::Done(name)) => Some((format!("{} {name}", t("imp_done")), style::text())),
            Some(import::Step::Failed(e)) => Some((e.clone(), style::red())), // red: NEEDS-YOU (it failed)
        };
        let picks = (!f.running && !self.llama.found.is_empty()).then(|| {
            div().flex().flex_wrap().gap(px(4.0)).children(self.llama.found.iter().take(6).enumerate().map(|(i, p)| {
                let path = p.clone();
                let name = std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                kit::text_key(("imp-pick", i), Some(Icon::File), name, false).on_click(cx.listener(move |this, _e, _w, cx| this.pick_import(path.clone(), cx)))
            }))
        });
        // A band between the list's head and its rows, ruled above and below (its fields are the
        // sunken ones; no box around boxes).
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .py(px(10.0))
            .border_t_1()
            .border_b_1()
            .border_color(style::edge())
            .child(head(Icon::FilePlus, "import_gguf"))
            .child(kit::row(t("imp_file"), div().flex_1().flex().items_center().gap(px(kit::m::KEY_GAP)).child(div().flex_1().child(input_box(&f.path))).child(browse_key("imp-browse", "browse_file").on_click({
                let path = f.path.clone();
                cx.listener(move |this, _e, window, cx| this.browse(path.clone(), false, "import_gguf", window, cx))
            }))))
            .children(picks.map(|p| kit::row("", p)))
            .child(field("imp_name", &f.name))
            .child(field("imp_system", &f.system))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(match state {
                        Some((text, ink)) => label(text, ink).flex_1().min_w_0().truncate(),
                        None => label(t("imp_note"), style::faint()).flex_1().min_w_0().truncate(),
                    })
                    .child(kit::text_key("imp-cancel", None, t(if f.running { "cancel" } else { "close" }), false).on_click(cx.listener(|this, _e, _w, cx| this.close_import(cx))))
                    .when(!f.running, |d| d.child(kit::text_key("imp-go", Some(Icon::Check), t("import"), true).on_click(cx.listener(|this, _e, _w, cx| this.start_import(cx))))),
            )
            .into_any_element()
    }

    /// The selected model: what /api/show says, how it fits here, the agent, and what can be done
    /// with it (update, copy, rename, Modelfile, delete).
    fn render_details(&self, name: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let m = self.installed.iter().find(|m| m.name == name);
        let shown = self.shown.as_ref().filter(|(n, _)| n == name).map(|(_, s)| s);
        let fact = |k: &'static str, v: String| {
            div().flex().items_center().gap(px(10.0)).min_h(px(22.0)).child(label(t(k), style::faint()).w(px(96.0)).flex_none()).child(label(v, style::text()).flex_1().min_w_0().truncate())
        };
        let mut facts: Vec<gpui::AnyElement> = Vec::new();
        if let Some(m) = m {
            let params = shown.map(|s| s.param_size.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| m.params.clone());
            facts.push(fact("col_params", params).into_any_element());
            facts.push(fact("col_quant", shown.map(|s| s.quant.clone()).filter(|q| !q.is_empty()).unwrap_or_else(|| m.quant.clone())).into_any_element());
            facts.push(fact("col_size", size_text(m.size)).into_any_element());
            if let Some(s) = shown {
                if let Some(c) = s.context_max {
                    facts.push(fact("col_ctx_max", library::context_text(c)).into_any_element());
                }
                let fam = if s.architecture.is_empty() { s.family.clone() } else { s.architecture.clone() };
                if !fam.is_empty() {
                    facts.push(fact("family", format!("{fam}  {}", s.format)).into_any_element());
                }
                let caps: Vec<&str> = s.capabilities.iter().filter(|c| c.as_str() != "completion").map(|c| t(cap_key(c))).collect();
                if !caps.is_empty() {
                    facts.push(fact("capabilities", caps.join("  ")).into_any_element());
                }
                if !s.license.is_empty() {
                    facts.push(fact("license", ollama::license_title(&s.license)).into_any_element());
                }
            }
            let changed = ollama::date_text(if m.modified.is_empty() { shown.map_or("", |s| s.modified.as_str()) } else { &m.modified });
            if !changed.is_empty() {
                facts.push(fact("modified", changed).into_any_element());
            }
        }
        // How it fits here at the context it runs with (its own num_ctx, else the estimate's 8K).
        let fits = m.zip(shown).map(|(m, s)| {
            let ctx = s.param("num_ctx").and_then(|c| c.parse().ok()).unwrap_or(fit::DEFAULT_CTX);
            let v = fit::estimate(m.size, ctx, s.arch, s.param_count.or_else(|| fit::params_b(&m.params)), self.machine());
            div().flex().items_center().gap(px(10.0)).child(label(format!("{} {}", t("at_ctx"), library::context_text(ctx)), style::faint()).w(px(96.0)).flex_none()).child(verdict_cell(v))
        });
        let n = name.to_string();
        let (n1, n2, n3, n4) = (n.clone(), n.clone(), n.clone(), n.clone());
        let fallback = self.agent.fallback.as_deref() == Some(name);
        let main = self.agent.main.as_deref() == Some(name);
        let agent_line = if main {
            t("agent_main_on")
        } else if fallback {
            t("agent_on")
        } else {
            t("agent_off")
        };
        let agent = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(style::edge())
            .child(head(Icon::Bot, "os_agent"))
            .child(label(agent_line, if main || fallback { style::agent() } else { style::muted() }))
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .when(!fallback, |d| d.child(kit::text_key("agent-fallback", Some(Icon::Bot), t("as_fallback"), false).on_click(cx.listener(move |this, _e, _w, cx| this.use_with_agent(n1.clone(), false, cx)))))
                    .child(if main {
                        kit::text_key("agent-main-off", Some(Icon::Close), t("agent_main_clear"), false).on_click(cx.listener(|this, _e, _w, cx| this.clear_agent_main(cx)))
                    } else {
                        kit::text_key("agent-main", Some(Icon::Bot), t("as_main"), false).on_click(cx.listener(move |this, _e, _w, cx| this.use_with_agent(n2.clone(), true, cx)))
                    }),
            );
        // An import is made again from its file (while the file is there); a pulled model updates.
        let made = self.imports.get(name);
        let imported = made.filter(|r| !r.file.is_empty()).map(|r| std::path::Path::new(&r.file).is_file());
        let pullable = ollama::pullable(name) && made.is_none();
        let can_update = pullable && !self.downloading(name);
        let can_reimport = imported == Some(true) && self.reimporting.is_none();
        let keys = kit::cluster()
            .when(pullable, |d| {
                d.child(Key::new("d-update", Icon::Refresh, t("update")).enabled(can_update).el().when(can_update, |k| k.on_click(cx.listener(move |this, _e, _w, cx| this.pull(n3.clone(), 0, cx)))))
            })
            .when_some(imported, |d, there| {
                let n = n.clone();
                d.child(
                    Key::new("d-reimport", Icon::FilePlus, t(if there { "reimport" } else { "reimport_gone" }))
                        .enabled(can_reimport)
                        .el()
                        .when(can_reimport, |k| k.on_click(cx.listener(move |this, _e, _w, cx| this.reimport(n.clone(), cx)))),
                )
            })
            .child({
                let n = n.clone();
                Key::new("d-custom", Icon::Plus, t("make_custom")).el().on_click(cx.listener(move |this, _e, w, cx| this.open_custom(n.clone(), w, cx)))
            })
            .child(Key::new("d-copy", Icon::Copy, t("copy_as")).on(self.naming.as_ref().is_some_and(|(o, _)| *o == NameOp::Copy)).el().on_click(cx.listener(|this, _e, w, cx| this.start_naming(NameOp::Copy, w, cx))))
            .child(Key::new("d-rename", Icon::Rename, t("rename")).on(self.naming.as_ref().is_some_and(|(o, _)| *o == NameOp::Rename)).el().on_click(cx.listener(|this, _e, w, cx| this.start_naming(NameOp::Rename, w, cx))))
            .child(Key::new("d-modelfile", Icon::FileCode, t("modelfile")).on(self.show_modelfile).el().on_click(cx.listener(|this, _e, _w, cx| {
                this.show_modelfile = !this.show_modelfile;
                cx.notify();
            })))
            .child(div().flex_1())
            .child(Key::new("d-delete", Icon::Trash, t("delete")).danger().el().on_click(cx.listener(move |this, _e, _w, cx| this.ask(Confirm::Delete(n4.clone()), cx))));
        let naming = self.naming.as_ref().map(|(op, input)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(input_box(input).flex_1())
                .child(kit::text_key("d-name-ok", Some(Icon::Check), t(if *op == NameOp::Copy { "copy_as" } else { "rename" }), true).on_click(cx.listener(|this, _e, _w, cx| this.apply_naming(cx))))
        });
        let modelfile = (self.show_modelfile).then(|| {
            let text = shown.map(|s| s.modelfile.clone()).unwrap_or_default();
            let copy = text.clone();
            kit::sunken()
                .relative()
                .p(px(10.0))
                .max_h(px(220.0))
                .child(
                    div()
                        .id("modelfile")
                        .max_h(px(200.0))
                        .overflow_y_scroll()
                        .font_family(style::mono())
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(style::text())
                        .children(text.lines().map(|l| div().child(l.to_string())).collect::<Vec<_>>()),
                )
                .child(div().absolute().top(px(4.0)).right(px(4.0)).child(key("copy-modelfile", Icon::Copy, "copy", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.copy(copy.clone(), cx)))))
        });
        panel()
            .id("details")
            .w(px(DETAILS_W))
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(name.to_string()))
            .children(facts)
            .children(fits)
            .when(shown.is_none(), |d| d.child(label(t("loading"), style::faint())))
            .child(keys)
            .children(naming)
            .children(modelfile)
            .child(agent)
            .into_any_element()
    }

    fn render_edit(&self, e: &Edit, cx: &mut Context<Self>) -> impl IntoElement {
        let custom = e.name.is_some();
        let field = |k: &'static str, input: &Entity<TextInput>, hint: Option<String>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w(px(150.0))
                .child(label(t(k), style::faint()))
                .child(input_box(input))
                .children(hint.map(|h| label(h, style::faint())))
        };
        panel()
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(if custom { Icon::Plus } else { Icon::Sliders }, 14.0, style::muted()))
                    .child(label(format!("{} {}", t(if custom { "custom_title" } else { "set_title" }), e.model), style::muted()))
                    .child(div().flex_1())
                    .child(plain("edit-cancel", Icon::Close, t("cancel"), style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                        this.edit = None;
                        cx.notify();
                    })))
                    .child(action("edit-save", Icon::Check, if custom { "create_custom" } else { "save_variant" }).on_click(cx.listener(|this, _e, _w, cx| this.save_edit(cx)))),
            )
            .children(e.name.as_ref().map(|n| div().flex().flex_col().gap(px(4.0)).w(px(320.0)).child(label(t("custom_name"), style::faint())).child(input_box(n))))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(PAD))
                    .child(field("ctx", &e.ctx, e.context_max.map(|m| format!("{} {m}", t("max_ctx")))))
                    .child(field("ngl", &e.ngl, None))
                    .child(field("temp", &e.temp, None))
                    .child(field("top_p", &e.top_p, None))
                    .child(field("repeat", &e.repeat, None)),
            )
            .child(div().flex().flex_col().gap(px(4.0)).child(label(t("system"), style::faint())).child(kit::sunken().min_h(px(30.0)).px(px(10.0)).py(px(4.0)).child(e.system.clone())))
            .when(!custom, |d| d.child(label(t("set_help").replace("<name>", &names::variant_of(&e.model).trim_start_matches("os-").to_string()), style::faint())))
            .when(custom, |d| {
                // What it amounts to, as a Modelfile.
                let preview = edit_settings(e, cx).map(|s| ollama::modelfile_text(&e.model, &s)).unwrap_or_default();
                d.child(label(t("custom_help"), style::faint())).when(!preview.is_empty(), |d| {
                    d.child(
                        kit::sunken()
                            .p(px(10.0))
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(style::muted())
                            .children(preview.lines().map(|l| div().child(l.to_string())).collect::<Vec<_>>()),
                    )
                })
            })
            .when(!e.loaded, |d| d.child(label(t("loading"), style::faint())))
    }

    // ---------------------------------------------------------- in memory

    fn render_running(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let now = now_unix();
        let columns = div()
            .flex()
            .items_center()
            .px(px(8.0))
            .gap(px(12.0))
            .child(label(t("col_name"), style::faint()).flex_1())
            .child(label(t("col_size"), style::faint()).w(px(72.0)).flex_none().flex().justify_end())
            .child(label(t("col_gpu"), style::faint()).w(px(150.0)).flex_none())
            .child(label(t("col_ctx"), style::faint()).w(px(64.0)).flex_none().flex().justify_end())
            .child(label(t("col_expires"), style::faint()).w(px(72.0)).flex_none().flex().justify_end())
            .child(div().w(px(60.0)).flex_none());
        let rows: Vec<gpui::AnyElement> = self
            .loaded
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let (n1, n2) = (m.name.clone(), m.name.clone());
                let pinned = m.pinned();
                let expires = if pinned { t("kept").to_string() } else { ollama::expires_in(&m.expires, now).map(|s| clock_text(s as u64)).unwrap_or_default() };
                div()
                    .h(px(ROW_H + 8.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(6.0))
                    .child(body(m.name.clone(), style::text()).flex_1().min_w_0().truncate())
                    .child(label(size_text(m.size), style::muted()).w(px(72.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                    .child(div().w(px(150.0)).flex_none().flex().items_center().gap(px(8.0)).child(div().flex_1().child(meter(m.gpu_share(), false))).child(label(format!("{:.0}%", m.gpu_share() * 100.0), style::muted()).w(px(36.0)).flex().justify_end()))
                    .child(label(m.context.map(|c| c.to_string()).unwrap_or_default(), style::muted()).w(px(64.0)).flex_none().flex().justify_end())
                    .child(label(expires, style::muted()).w(px(72.0)).flex_none().flex().justify_end().font_features(style::tabular()))
                    .child(
                        div()
                            .w(px(60.0))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .gap(px(2.0))
                            .child(if pinned {
                                key(("r-unpin", i), Icon::PinOff, "unpin", style::text()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n1.clone(), json!("5m"), "loaded", cx)))
                            } else {
                                key(("r-pin", i), Icon::Pin, "pin", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n1.clone(), json!(-1), "pinned", cx)))
                            })
                            .child(key(("r-unload", i), Icon::Stop, "unload", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.keep(n2.clone(), json!(0), "unloaded", cx)))),
                    )
                    .into_any_element()
            })
            .collect();
        let used: u64 = self.loaded.iter().map(|m| m.vram).sum();
        panel()
            .flex_1()
            .min_h_0()
            .child(div().flex().items_center().justify_between().child(head(Icon::MemoryStick, "tab_running")).child(label(format!("{} {}", t("vram"), size_text(used)), style::muted())))
            .child(columns)
            .child(if rows.is_empty() {
                div().flex_1().flex().items_center().justify_center().child(label(t("nothing_loaded"), style::faint())).into_any_element()
            } else {
                div().id("loaded").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
            })
            .into_any_element()
    }

    // ---------------------------------------------------------- chat

    fn render_chat(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let models: Vec<gpui::AnyElement> = self
            .installed
            .iter()
            .filter(|m| !m.name.contains("embed"))
            .enumerate()
            .map(|(i, m)| {
                let on = self.chat_model.as_ref() == Some(&m.name);
                let name = m.name.clone();
                div()
                    .id(("chat-model", i))
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::text()))
                    .when(!on, |d| d.bg(style::key()).hover(|s| s.bg(style::key_hover())))
                    .child(label(m.name.clone(), if on { style::bg() } else { style::muted() }))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        if this.run.is_none() && this.chat_model.as_ref() != Some(&name) {
                            this.chat_model = Some(name.clone());
                            this.messages.clear();
                            this.last_tps = None;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        if models.is_empty() {
            return panel().flex_1().items_center().justify_center().child(label(t("pick_chat"), style::faint())).into_any_element();
        }
        let streaming = self.run.as_ref().and_then(|r| r.out.lock().ok().map(|g| g.text.clone()));
        let bubble = |role: &str, text: String| {
            let user = role == "user";
            div()
                .flex()
                .when(user, |d| d.justify_end())
                .child(
                    div()
                        .max_w(gpui::relative(0.78))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .when(user, |d| d.bg(style::key()))
                        .child(body(text, style::text()).text_size(px(13.5))),
                )
        };
        let mut lines: Vec<gpui::AnyElement> = self.messages.iter().map(|(r, txt)| bubble(r, txt.clone()).into_any_element()).collect();
        if let Some(s) = streaming {
            lines.push(bubble("assistant", if s.is_empty() { "…".into() } else { s }).into_any_element());
        }
        let tps = self.last_tps.map(|v| format!("{v:.1}")).unwrap_or_else(|| "-".into());
        let readout = div()
            .h(px(28.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(if dotmatrix::supports(&tps) { dotmatrix::dot_text(&tps, 2.5, style::text(), style::dot_off_tile()) } else { label(tps.clone(), style::text()).into_any_element() })
            .child(label(t("tps"), style::faint()))
            .children(self.last_tokens.map(|n| label(format!("{n} {}", t("tokens")), style::faint())));
        let running = self.run.is_some();
        let talk = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    // Every model shows, the picked one too: the chips wrap instead of scrolling out of sight.
                    .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(4.0)).children(models))
                    .child(readout)
                    .child(key("chat-clear", Icon::Plus, "clear", style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                        if this.run.is_none() {
                            this.messages.clear();
                        }
                        cx.notify();
                    }))),
            )
            .child(if lines.is_empty() {
                div().flex_1().flex().items_center().justify_center().child(label(t("chat_empty"), style::faint())).into_any_element()
            } else {
                div().id("transcript").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(10.0)).children(lines).into_any_element()
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(kit::sunken().flex_1().min_h(px(34.0)).px(px(10.0)).py(px(6.0)).child(self.chat_input.clone()))
                    .child(if running {
                        key("chat-stop", Icon::Stop, "stop_chat", style::text()).on_click(cx.listener(|this, _e, _w, cx| {
                            this.stop_chat();
                            cx.notify();
                        }))
                    } else {
                        key("chat-send", Icon::ArrowUp, "send", style::accent()).on_click(cx.listener(|this, _e, _w, cx| this.send_chat(cx)))
                    }),
            );
        // The options of the next request, beside the transcript.
        let o = &self.chat_opts;
        let field = |k: &'static str, input: &Entity<TextInput>| div().flex_1().min_w_0().flex().flex_col().gap(px(4.0)).child(label(t(k), style::faint())).child(input_box(input));
        let options = div()
            .w(px(OPTIONS_W))
            .flex_none()
            .min_h_0()
            .pl(px(PAD))
            .border_l_1()
            .border_color(style::edge())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(div().flex().items_center().justify_between().child(head(Icon::Sliders, "options")).child(key("opts-reset", Icon::Undo, "reset_options", style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                let o = &this.chat_opts;
                for i in [&o.system, &o.temp, &o.top_p, &o.ctx, &o.seed] {
                    i.update(cx, |i, cx| i.replace_text(String::new(), cx));
                }
                cx.notify();
            }))))
            .child(div().flex().flex_col().gap(px(4.0)).child(label(t("system"), style::faint())).child(kit::sunken().min_h(px(64.0)).px(px(10.0)).py(px(6.0)).child(o.system.clone())))
            .child(div().flex().gap(px(8.0)).child(field("temp", &o.temp)).child(field("top_p", &o.top_p)))
            .child(div().flex().gap(px(8.0)).child(field("ctx", &o.ctx)).child(field("seed", &o.seed)))
            .child(label(t("options_note"), style::faint()));
        panel().flex_1().min_h_0().flex_row().child(talk).child(options).into_any_element()
    }

    // ---------------------------------------------------------- server

    fn snippets(&self) -> (String, String) {
        let model = self.selected.clone().or_else(|| self.installed.first().map(|m| m.name.clone())).unwrap_or_else(|| "llama3.2:3b".into());
        let v1 = format!("{}/v1", self.base);
        let curl = format!(
            "curl {v1}/chat/completions \\\n  -H \"Content-Type: application/json\" \\\n  -d '{{\"model\": \"{model}\", \"messages\": [{{\"role\": \"user\", \"content\": \"Hello\"}}]}}'"
        );
        let py = format!(
            "from openai import OpenAI\n\nclient = OpenAI(base_url=\"{v1}\", api_key=\"ollama\")\nr = client.chat.completions.create(\n    model=\"{model}\",\n    messages=[{{\"role\": \"user\", \"content\": \"Hello\"}}],\n)\nprint(r.choices[0].message.content)"
        );
        (curl, py)
    }

    /// Settings: the service, then the server's settings as a form applied in one step (Apply), each
    /// left at Ollama's default unless picked.
    fn render_settings(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st = &self.engine;
        let d = &self.draft;
        let busy = self.applying;
        let this = cx.entity().downgrade();
        // A form change: `f` edits the draft.
        let edit = move |f: Box<dyn Fn(&mut servercfg::ServerCfg, usize)>| {
            let this = this.clone();
            move |i: &usize, _w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |v, cx| {
                    f(&mut v.draft, *i);
                    cx.notify();
                });
            }
        };
        let segs = |keys: &[&'static str]| keys.iter().map(|k| kit::Seg::Text(t(k).into())).collect::<Vec<_>>();
        let pick_of = |opts: &[&str], v: &str| opts.iter().position(|o| *o == v);
        let note = |k: &'static str| label(t(k), style::faint());

        // The service.
        let service = {
            let state = if !st.installed() {
                t("not_installed")
            } else if st.active {
                t("running")
            } else {
                t("stopped")
            };
            let scope = match st.scope {
                Some(engine::Scope::System) => t("scope_system"),
                Some(engine::Scope::User) => t("scope_user"),
                None => t("no_service"),
            };
            let version = self.version.clone().map(|v| format!("Ollama {v}")).unwrap_or_default();
            let has = st.scope.is_some() && !busy;
            let verb_key = |id: &'static str, ic: Icon, k: &'static str, verb: engine::Verb, cx: &mut Context<Self>| {
                Key::new(id, ic, t(k)).enabled(has).el().on_click(cx.listener(move |this, _e, _w, cx| this.service(verb, cx)))
            };
            panel()
                .child(head(Icon::Power, "service"))
                .child(kit::row(t("state"), label(format!("{state} · {scope}{}", if version.is_empty() { String::new() } else { format!(" · {version}") }), style::text()).min_w_0().truncate()))
                .child(kit::row(
                    t("actions"),
                    kit::cluster()
                        .child(if st.active { verb_key("svc-stop", Icon::Stop, "stop", engine::Verb::Stop, cx) } else { verb_key("svc-start", Icon::Play, "start", engine::Verb::Start, cx) })
                        .child(verb_key("svc-restart", Icon::Refresh, "restart", engine::Verb::Restart, cx)),
                ))
                .child(kit::row(
                    t("start_at_boot"),
                    div().flex().items_center().gap(px(8.0)).child(kit::switch("svc-boot", st.enabled).when(has, |s| {
                        s.on_click(cx.listener(|this, _e, _w, cx| {
                            let verb = if this.engine.enabled { engine::Verb::Disable } else { engine::Verb::Enable };
                            this.service(verb, cx)
                        }))
                    })),
                ))
                .when(st.scope == Some(engine::Scope::System), |p| p.child(note("system_note")))
        };

        // The engine: memory and speed.
        const KEEP: [&str; 5] = ["", "0", "30m", "2h", "-1"];
        const CTX: [&str; 7] = ["", "4096", "8192", "16384", "32768", "65536", "131072"];
        const KV: [&str; 4] = ["", "f16", "q8_0", "q4_0"];
        let count = |id: &str, v: Option<u32>, set: fn(&mut servercfg::ServerCfg, Option<u32>), get: fn(&servercfg::ServerCfg) -> Option<u32>, cx: &mut Context<Self>| {
            let this = cx.entity().downgrade();
            let text = v.map_or_else(|| t("default").to_string(), |n| n.to_string());
            kit::stepper(id, text, v.is_some(), v.is_none_or(|n| n < 16), move |step, _w, cx| {
                let _ = this.update(cx, |m, cx| {
                    let now = get(&m.draft);
                    let next = match (now, *step) {
                        (None, s) if s > 0 => Some(1),
                        (Some(1), s) if s < 0 => None,
                        (Some(n), s) => Some((n as i32 + s).clamp(1, 16) as u32),
                        (None, _) => None,
                    };
                    set(&mut m.draft, next);
                    cx.notify();
                });
            })
        };
        let engine_panel = panel()
            .child(head(Icon::Sliders, "engine_opts"))
            .child(kit::row(
                t("keep_alive"),
                kit::choice("keep", segs(&["default_5m", "ka_unload", "ka_30m", "ka_2h", "ka_forever"]), pick_of(&KEEP, &d.keep_alive), !busy, edit(Box::new(|c, i| c.keep_alive = KEEP[i].to_string()))),
            ))
            .child(kit::row(t("context_len"), kit::choice("ctxlen", segs(&["ctx_auto", "4K", "8K", "16K", "32K", "64K", "128K"]), pick_of(&CTX, &d.context_length.map(|n| n.to_string()).unwrap_or_default()), !busy, edit(Box::new(|c, i| c.context_length = CTX[i].parse().ok())))))
            .child(kit::row(t("num_parallel"), count("par", d.num_parallel, |c, v| c.num_parallel = v, |c| c.num_parallel, cx)))
            .child(kit::row(t("max_loaded"), count("maxl", d.max_loaded, |c, v| c.max_loaded = v, |c| c.max_loaded, cx)))
            .child(kit::row(
                t("flash_attention"),
                kit::choice("fa", segs(&["default", "on", "off"]), Some(match d.flash_attention { None => 0, Some(true) => 1, Some(false) => 2 }), !busy, edit(Box::new(|c, i| c.flash_attention = [None, Some(true), Some(false)][i]))),
            ))
            .child(kit::row(t("kv_cache"), kit::choice("kv", segs(&["default", "f16", "q8_0", "q4_0"]), pick_of(&KV, &d.kv_cache), !busy, edit(Box::new(|c, i| c.kv_cache = KV[i].to_string())))))
            .child(note("engine_note"));

        // The network.
        let network = panel()
            .child(head(Icon::Network, "network"))
            .child(kit::row(
                t("bind"),
                kit::choice("listen", segs(&["bind_local", "bind_lan"]), Some(d.lan as usize), !busy, {
                    let this = cx.entity().downgrade();
                    move |i, _w, cx| {
                        let _ = this.update(cx, |v, cx| {
                            if *i == 1 && !v.draft.lan {
                                v.ask(Confirm::Lan, cx);
                            } else {
                                v.draft.lan = *i == 1;
                                cx.notify();
                            }
                        });
                    }
                }),
            ))
            .child(kit::row(t("port"), div().w(px(120.0)).child(input_box(&self.port_input))))
            .child(kit::row(t("origins"), div().flex_1().child(input_box(&self.origins))))
            .when(d.lan, |p| p.child(div().flex().items_center().gap(px(6.0)).child(icon(Icon::Alert, 13.0, style::red())).child(label(t("lan_warn"), style::red())))); // red: NEEDS-YOU (open to the network)

        // Storage.
        let dir = engine::models_dir(st);
        let free = downloads::free_bytes(std::path::Path::new(&dir)).map(size_text).map(|f| format!("{f} {}", t("free_on_disk"))).unwrap_or_default();
        let storage = panel()
            .child(head(Icon::HardDrive, "storage"))
            .child(kit::row(t("models_dir"), label(format!("{dir}{}", if free.is_empty() { String::new() } else { format!(" · {free}") }), style::text()).min_w_0().truncate()))
            .child(kit::row(t("move_to"), div().flex_1().flex().items_center().gap(px(kit::m::KEY_GAP)).child(div().flex_1().child(input_box(&self.models_input))).child(browse_key("dir-browse", "browse_dir").on_click({
                let field = self.models_input.clone();
                cx.listener(move |this, _e, window, cx| this.browse(field.clone(), true, "move_to", window, cx))
            }))))
            .child(kit::row(t("keep_partial"), kit::switch("noprune", d.noprune).when(!busy, |s| {
                s.on_click(cx.listener(|this, _e, _w, cx| {
                    this.draft.noprune = !this.draft.noprune;
                    cx.notify();
                }))
            })))
            .child(note("storage_note"));

        // The GPU backend.
        let installed = if self.packages.is_empty() { t("none").to_string() } else { self.packages.join(", ") };
        let in_use = if self.compute.is_empty() {
            t("unknown").to_string()
        } else {
            self.compute.iter().map(|c| if c.name.is_empty() { c.library.clone() } else { format!("{} ({})", c.name, c.library) }).collect::<Vec<_>>().join(", ")
        };
        let vulkan_missing = d.backend == servercfg::Backend::Vulkan && !self.packages.iter().any(|p| p == "ollama-vulkan");
        let gpu_panel = panel()
            .child(head(Icon::Gauge, "gpu_backend"))
            .child(kit::row(
                t("backend"),
                kit::choice("backend", segs(&["backend_auto", "Vulkan", "backend_cpu"]), Some(d.backend as usize), !busy, edit(Box::new(|c, i| c.backend = [servercfg::Backend::Auto, servercfg::Backend::Vulkan, servercfg::Backend::Cpu][i]))),
            ))
            .child(kit::row(t("packages"), label(installed, style::text()).truncate()))
            .child(kit::row(t("in_use"), label(in_use, style::text()).truncate()))
            .when(vulkan_missing, |p| p.child(div().flex().items_center().gap(px(6.0)).child(icon(Icon::Alert, 13.0, style::red())).child(label(t("vulkan_missing"), style::red())))); // red: NEEDS-YOU (it will not take effect)

        // Apply, revert, defaults.
        let dirty = self.settings_dirty(cx);
        let can = st.scope.is_some() && !busy;
        let bar = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(label(t(if busy { "applying" } else if dirty { "unsaved" } else { "settings_note" }), style::faint()).flex_1().min_w_0().truncate())
            .child(kit::text_key("set-defaults", None, t("defaults"), false).when(can, |k| {
                k.on_click(cx.listener(|this, _e, _w, cx| this.set_form(servercfg::ServerCfg::from_pairs(&[]), cx)))
            }))
            .child(kit::text_key("set-revert", None, t("revert"), false).when(can && dirty, |k| {
                k.on_click(cx.listener(|this, _e, _w, cx| {
                    let s = this.saved_cfg.clone();
                    this.set_form(s, cx)
                }))
            }))
            .child(kit::text_key("set-apply", Some(Icon::Check), t("apply_restart"), can && dirty).when(can && dirty, |k| k.on_click(cx.listener(|this, _e, _w, cx| this.apply_settings(cx)))));

        // The form scrolls; the bar stays at the bottom of the tab, always in reach.
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(PAD))
                    .child(service)
                    .child(div().flex().gap(px(PAD)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(PAD)).child(engine_panel).child(storage)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(PAD)).child(network).child(gpu_panel))),
            )
            .child(bar.flex_none().px(px(PAD)).pb(px(PAD)))
            .into_any_element()
    }

    fn render_server(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st = &self.engine;
        let host = st.var("OLLAMA_HOST");
        let bind = engine::Bind::of(host);
        let v1 = format!("{}/v1", self.base);
        let row = |id: &'static str, k: &'static str, v: String, copy: bool, cx: &mut Context<Self>| {
            let value = v.clone();
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(6.0))
                .border_t_1()
                .border_color(style::edge())
                .child(div().w(px(150.0)).flex_none().child(label(t(k), style::faint())))
                .child(label(v, style::text()).flex_1().min_w_0().truncate())
                .when(copy, |d| d.child(key(id, Icon::Copy, "copy", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.copy(value.clone(), cx)))))
        };
        // Where it listens is set in Settings; here it is only shown (with the network warning).
        let bind_row = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(style::edge())
            .child(div().w(px(150.0)).flex_none().child(label(t("bind"), style::faint())))
            .child(label(t(if bind == engine::Bind::Lan { "bind_lan" } else { "bind_local" }), style::text()))
            .when(bind == engine::Bind::Lan, |d| d.child(icon(Icon::Alert, 13.0, style::red())).child(label(t("lan_warn"), style::red()))) // red: NEEDS-YOU (open to the network)
            .child(kit::spacer())
            .child(plain("to-settings", Icon::Settings, t("tab_settings"), style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                this.tab = Tab::Settings;
                this.refresh(true, cx);
                cx.notify();
            })));
        let origins = st.var("OLLAMA_ORIGINS").map(str::to_string).unwrap_or_else(|| t("none").to_string());
        let endpoint = panel()
            .child(head(Icon::Network, "endpoint"))
            .child(row("copy-api", "api", self.base.clone(), true, cx))
            .child(row("copy-v1", "openai", v1, true, cx))
            .child(bind_row)
            .child(row("copy-origins", "origins", origins, false, cx))
            .child(row("copy-dir", "models_dir", engine::models_dir(st), true, cx));
        let (curl, py) = self.snippets();
        let snippet = |id: &'static str, text: String, cx: &mut Context<Self>| {
            let copy = text.clone();
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .p(px(10.0))
                .rounded(px(style::RADIUS))
                .bg(style::key())
                .child(div().font_family(style::mono()).text_size(px(11.0)).line_height(px(16.0)).text_color(style::text()).children(text.lines().map(|l| div().child(l.to_string())).collect::<Vec<_>>()))
                .child(div().absolute().top(px(4.0)).right(px(4.0)).child(key(id, Icon::Copy, "copy", style::muted()).on_click(cx.listener(move |this, _e, _w, cx| this.copy(copy.clone(), cx)))))
        };
        let snippets = panel().child(head(Icon::Code, "snippets")).child(div().flex().gap(px(PAD)).child(snippet("copy-curl", curl, cx)).child(snippet("copy-py", py, cx)));
        let log = panel().child(head(Icon::Activity, "requests")).child(if self.requests.is_empty() {
            label(t("no_requests"), style::faint()).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .children(self.requests.iter().rev().take(12).map(|r| {
                    let ink = if r.status >= 400 { style::red() } else { style::muted() }; // red: NEEDS-YOU (a failed request)
                    div()
                        .flex()
                        .gap(px(12.0))
                        .py(px(2.0))
                        .child(label(r.time.clone(), style::faint()).w(px(64.0)).flex_none())
                        .child(label(r.status.to_string(), ink).w(px(32.0)).flex_none())
                        .child(label(r.method.clone(), style::muted()).w(px(44.0)).flex_none())
                        .child(label(r.path.clone(), style::text()).flex_1().min_w_0().truncate())
                        .child(label(r.client.clone(), style::faint()).w(px(110.0)).flex_none().truncate())
                        .child(label(r.took.clone(), style::faint()).w(px(80.0)).flex_none().flex().justify_end())
                }))
                .into_any_element()
        });
        let l = &self.llama;
        let llama = panel()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(head(Icon::Terminal, "llama"))
                    .child(label(t(if l.installed { "llama_note" } else { "llama_missing" }), style::faint()).flex_1())
                    .when(l.installed, |d| d.child(kit::switch("llama-on", l.on).on_click(cx.listener(|this, _e, _w, cx| {
                        this.llama.on = !this.llama.on;
                        cx.notify();
                    })))),
            )
            .when(l.installed && l.on, |d| {
                let small = |k: &'static str, input: &Entity<TextInput>| div().flex().flex_col().gap(px(4.0)).w(px(110.0)).child(label(t(k), style::faint())).child(input_box(input));
                let running = l.child.is_some();
                d.child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(PAD))
                        .child(div().flex_1().flex().flex_col().gap(px(4.0)).child(label(t("llama_file"), style::faint())).child(div().flex().items_center().gap(px(kit::m::KEY_GAP)).child(div().flex_1().child(input_box(&l.file))).child(browse_key("llama-browse", "browse_file").on_click({
                            let field = l.file.clone();
                            cx.listener(move |this, _e, window, cx| this.browse(field.clone(), false, "llama_file", window, cx))
                        }))))
                        .child(small("ctx", &l.ctx))
                        .child(small("ngl", &l.ngl))
                        .child(small("port", &l.port))
                        .child(if running {
                            key("llama-stop", Icon::Stop, "llama_stop", style::text()).on_click(cx.listener(|this, _e, _w, cx| this.llama_toggle(cx)))
                        } else {
                            key("llama-start", Icon::Play, "llama_start", style::accent()).on_click(cx.listener(|this, _e, _w, cx| this.llama_toggle(cx)))
                        }),
                )
                .when(!l.found.is_empty() && !running, |d| {
                    d.child(div().flex().flex_wrap().gap(px(4.0)).children(l.found.iter().enumerate().map(|(i, f)| {
                        let path = f.clone();
                        let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        div()
                            .id(("gguf", i))
                            .h(px(24.0))
                            .px(px(8.0))
                            .flex()
                            .items_center()
                            .rounded(px(6.0))
                            .bg(style::key())
                            .cursor_pointer()
                            .hover(|s| s.bg(style::key_hover()))
                            .child(label(name, style::muted()))
                            .on_click(cx.listener(move |this, _e, _w, cx| {
                                let p = path.clone();
                                this.llama.file.update(cx, |i, cx| i.replace_text(p, cx));
                                cx.notify();
                            }))
                    })))
                })
                .child(match (l.serving, &l.exited) {
                    (Some(port), _) => label(format!("{} http://127.0.0.1:{port}/v1", t("llama_running")), style::text()),
                    (None, Some(why)) => label(format!("{}  {why}", t("llama_exited")), style::muted()),
                    _ => label(t("llama_exited"), style::faint()),
                })
            });
        div()
            .id("server")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(PAD))
            .child(endpoint)
            .child(snippets)
            .child(log)
            .child(llama)
            .into_any_element()
    }

    fn render_main(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let needs_engine = matches!(self.tab, Tab::Installed | Tab::Running | Tab::Chat | Tab::Server | Tab::Settings);
        if needs_engine && !self.engine.installed() && self.version.is_none() {
            return self.render_install(cx);
        }
        // The tabs that read the API, while it does not answer (once the service is known): one key
        // to start it, or to restart it when it runs but does not answer.
        if matches!(self.tab, Tab::Installed | Tab::Running | Tab::Chat) && self.engine.scope.is_some() && !self.api_up() {
            let active = self.engine.active;
            let key = kit::text_key("offline-start", Some(if active { Icon::Refresh } else { Icon::Play }), t(if active { "restart" } else { "start" }), true)
                .when(!self.applying, |k| {
                    k.on_click(cx.listener(move |this, _e, _w, cx| {
                        if active {
                            this.service(engine::Verb::Restart, cx)
                        } else {
                            this.toggle_engine(cx)
                        }
                    }))
                });
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(div().w(px(420.0)).child(kit::empty(dotmatrix::MODELS, t(if active { "api_down" } else { "engine_off" }), t(if active { "api_down_hint" } else { "engine_off_hint" }), Some(key.into_any_element()))))
                .into_any_element();
        }
        match self.tab {
            Tab::Library => self.render_library(cx),
            Tab::Installed => self.render_installed(cx),
            Tab::Running => self.render_running(cx),
            Tab::Chat => self.render_chat(cx),
            Tab::Server => self.render_server(cx),
            Tab::Settings => self.render_settings(cx),
        }
    }

    /// The status bar, only when it has something to say (a confirm, a result, the API down).
    fn render_status(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let api_down = self.engine.installed() && !self.api_up();
        if self.confirm.is_none() && self.status.is_none() && !api_down {
            return None;
        }
        let base = kit::status_bar();
        if let Some(c) = &self.confirm {
            let (text, yes_icon, yes, destructive) = match c {
                Confirm::Delete(m) => (format!("{} {m}?", t("delete_ask")), Icon::Trash, t("delete"), true),
                Confirm::Lan => (t("lan_ask").to_string(), Icon::Network, t("open_lan"), true),
                Confirm::Install(p) => (format!("{} {}?", t("install_ask"), p.name()), Icon::Terminal, t("install"), false),
                Confirm::Quit => (t("quit_ask").to_string(), Icon::Pause, t("quit"), false),
            };
            let ink = if destructive { style::red() } else { style::accent() }; // red: DESTRUCTIVE (delete, open to the network)
            return base
                .child(icon(Icon::Alert, 14.0, ink))
                .child(label(text, style::text()).min_w_0().truncate())
                .child(div().flex_1())
                .child(plain("c-yes", yes_icon, yes, ink).on_click(cx.listener(|this, _e, w, cx| this.confirm_yes(w, cx))))
                .child(plain("c-no", Icon::Close, t("cancel"), style::muted()).on_click(cx.listener(|this, _e, _w, cx| {
                    this.confirm = None;
                    cx.notify();
                })))
                .into_any_element()
                .into();
        }
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            div().flex().items_center().gap(px(6.0)).min_w_0().child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink).truncate())
        });
        Some(base.when(api_down, |d| d.child(icon(Icon::Info, 13.0, style::faint())).child(label(t("api_down"), style::faint()))).child(div().flex_1()).children(status).into_any_element())
    }
}

/// The words of a capability ("tools" → cap_tools).
fn cap_key(c: &str) -> &'static str {
    match c {
        "tools" => "cap_tools",
        "vision" => "cap_vision",
        "thinking" => "cap_thinking",
        "embedding" => "cap_embedding",
        "completion" => "cap_completion",
        "insert" => "cap_insert",
        _ => "cap_other",
    }
}

/// The settings typed in the edit sheet (an empty field: the model's own); Err on a bad number.
fn edit_settings(e: &Edit, cx: &App) -> Result<ollama::Settings, ()> {
    fn num<T: std::str::FromStr>(i: &Entity<TextInput>, cx: &App) -> Result<Option<T>, ()> {
        let s = i.read(cx).text().trim().replace(',', ".");
        if s.is_empty() {
            Ok(None)
        } else {
            s.parse().map(Some).map_err(|_| ())
        }
    }
    Ok(ollama::Settings {
        num_ctx: num(&e.ctx, cx)?,
        num_gpu: num(&e.ngl, cx)?,
        temperature: num(&e.temp, cx)?,
        top_p: num(&e.top_p, cx)?,
        repeat_penalty: num(&e.repeat, cx)?,
        system: e.system.read(cx).text().to_string(),
    })
}

/// "8.9M", "120K".
fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.0}K", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

impl Render for Models {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_drawn = Instant::now();
        div()
            .id("os-models")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .child(self.render_header(window.is_window_active(), cx))
            .child(div().flex_1().min_h_0().p(px(PAD)).flex().gap(px(PAD)).child(self.render_side(cx)).child(div().flex_1().min_w_0().min_h_0().flex().flex_col().child(self.render_main(cx))))
            .children(self.render_status(cx))
            .children(self.picker.clone())
    }
}

impl Drop for Models {
    fn drop(&mut self) {
        if let Some(mut c) = self.llama.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // Running downloads stop with the window; the list comes back paused next time.
        for p in &self.jobs {
            p.cancel.store(true, Ordering::Relaxed);
        }
        if self.persist {
            downloads::save(&downloads::state_path(), &self.queue);
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: os-models [--class NAME]\n  The local AI manager (Ollama). --class sets the Wayland app id (default os-models).");
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let app_id = args.iter().position(|a| a == "--class").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "os-models".into());
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1180.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Models".into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| Models::new(gpu::Root::system(), window, cx));
            view.update(cx, |m, cx| m.start(cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            // The compositor's close (the WM's close bind) and the header's close key ask too.
            let v = view.downgrade();
            chrome::on_close(window, cx, move |_w, cx| v.update(cx, |m, cx| m.may_close(cx)).unwrap_or(true));
            view
        })
        .expect("could not open the models window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
