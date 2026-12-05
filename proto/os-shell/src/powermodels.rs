//! Local models on battery. A model Ollama runs on a discrete GPU keeps that GPU awake (5-10 W idle,
//! far more while it answers), so on battery:
//! - background and automation turns do not route to the local provider when the machine has a
//!   discrete GPU (fallback.rs asks `local_blocked`): they take the next model in the chain, or wait;
//!   the user's own turns are never rerouted;
//! - a model resident in VRAM that has done nothing for IDLE is unloaded (keep_alive 0, even a pinned
//!   one), and a pinned one is pinned again when the machine is plugged in.
//! A model on an integrated GPU or the CPU costs memory, not power, while idle: it stays.
//!
//! "Done nothing": Ollama moves a model's expiry on every request, so an expiry that has not moved for
//! IDLE (and no turn of the shell on a local model) means idle.
use crate::fallback::Task;
use os_ui::powermode::Mode;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A VRAM-resident model idle this long on battery is unloaded.
pub(crate) const IDLE: Duration = Duration::from_secs(120);
/// How often the loaded models are looked at while on battery (only then).
const LOOK_EVERY: Duration = Duration::from_secs(60);
const OLLAMA: &str = "http://127.0.0.1:11434";

/// A turn of the shell runs on a local model right now (main.rs sets it each tick).
static LOCAL_BUSY: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_busy(on: bool) {
    LOCAL_BUSY.store(on, Ordering::Relaxed);
}

/// A discrete GPU is there: a card that did not boot the display, driven by nvidia, nouveau, amdgpu or
/// radeon. sysfs attributes only: reading them never wakes the device.
pub(crate) fn has_dgpu(drm: &Path) -> bool {
    std::fs::read_dir(drm).into_iter().flatten().flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return false;
        }
        let dev = e.path().join("device");
        let boot = std::fs::read_to_string(dev.join("boot_vga")).map_or(false, |v| v.trim() == "1");
        let driver = std::fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string())).unwrap_or_default();
        !boot && matches!(driver.as_str(), "nvidia" | "nouveau" | "amdgpu" | "radeon")
    })
}

fn dgpu() -> bool {
    static DGPU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DGPU.get_or_init(|| has_dgpu(Path::new("/sys/class/drm")))
}

/// Whether a turn of `task` must not run on the local provider now.
pub(crate) fn local_blocked(task: Task, mode: Mode, dgpu: bool) -> bool {
    mode.on_battery() && dgpu && matches!(task, Task::Background | Task::Automation)
}

/// For fallback.rs: the local provider is out for this turn.
pub(crate) fn local_blocked_now(task: Task) -> bool {
    local_blocked(task, crate::power::mode(), dgpu())
}

/// A model in memory as `/api/ps` reports it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Loaded {
    pub name: String,
    pub vram: u64,
    pub expires: String,
}

impl Loaded {
    /// keep_alive -1: Ollama sets the expiry centuries ahead.
    pub fn pinned(&self) -> bool {
        self.expires.get(..4).and_then(|y| y.parse::<u32>().ok()).is_some_and(|y| y >= 2100)
    }
}

pub(crate) fn parse_ps(v: &Value) -> Vec<Loaded> {
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(Loaded {
                name: m["name"].as_str().or(m["model"].as_str())?.to_string(),
                vram: m["size_vram"].as_u64().unwrap_or(0),
                expires: m["expires_at"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// What the watcher remembers of each model: its expiry and since when it has not moved.
#[derive(Default)]
pub(crate) struct Idle {
    seen: HashMap<String, (String, Instant)>,
}

impl Idle {
    /// The VRAM-resident models idle for IDLE at `now` (the shell not busy on a local model).
    pub fn due(&mut self, models: &[Loaded], busy: bool, now: Instant) -> Vec<Loaded> {
        self.seen.retain(|name, _| models.iter().any(|m| m.name == *name));
        let mut out = Vec::new();
        for m in models.iter().filter(|m| m.vram > 0) {
            let entry = self.seen.entry(m.name.clone()).or_insert_with(|| (m.expires.clone(), now));
            if entry.0 != m.expires || busy {
                *entry = (m.expires.clone(), now);
                continue;
            }
            if now.duration_since(entry.1) >= IDLE {
                out.push(m.clone());
            }
        }
        out
    }
}

fn ps() -> Option<Vec<Loaded>> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
    let body = agent.get(&format!("{OLLAMA}/api/ps")).call().ok()?.into_string().ok()?;
    Some(parse_ps(&serde_json::from_str(&body).ok()?))
}

fn keep_alive(name: &str, keep: Value) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(300)).build();
    let body = json!({ "model": name, "keep_alive": keep, "stream": false }).to_string();
    agent.post(&format!("{OLLAMA}/api/generate")).set("Content-Type", "application/json").send_string(&body).is_ok()
}

/// Starts the watcher (only on a machine with a discrete GPU; it sleeps while plugged in).
pub(crate) fn start() {
    if !dgpu() {
        return;
    }
    let (tx, rx) = mpsc::channel::<Mode>();
    crate::power::start();
    crate::power::subscribe(move |r| {
        let _ = tx.send(r.as_ref().map_or(Mode::Ac, |r| r.mode));
    });
    std::thread::Builder::new()
        .name("power-models".into())
        .spawn(move || {
            let mut mode = Mode::Ac;
            let mut idle = Idle::default();
            // Pinned models unloaded on battery, pinned again on AC.
            let mut repin: Vec<String> = Vec::new();
            loop {
                let next = if mode.on_battery() { rx.recv_timeout(LOOK_EVERY) } else { rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected) };
                match next {
                    Ok(m) => mode = m,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
                if !mode.on_battery() {
                    idle = Idle::default();
                    for name in repin.drain(..) {
                        log::info!("[power] plugged in: pinning {name} again");
                        keep_alive(&name, json!(-1));
                    }
                    continue;
                }
                let Some(models) = ps() else { continue };
                for m in idle.due(&models, LOCAL_BUSY.load(Ordering::Relaxed), Instant::now()) {
                    log::info!("[power] on battery: unloading {} (idle in VRAM)", m.name);
                    if keep_alive(&m.name, json!(0)) && m.pinned() && !repin.contains(&m.name) {
                        repin.push(m.name.clone());
                    }
                }
            }
        })
        .map_err(|e| log::warn!("[power] no local model watcher: {e}"))
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_work_leaves_the_dgpu_alone_on_battery() {
        assert!(local_blocked(Task::Background, Mode::Battery, true));
        assert!(local_blocked(Task::Automation, Mode::Low, true));
        assert!(!local_blocked(Task::Chat, Mode::Battery, true), "the user's turns are never rerouted");
        assert!(!local_blocked(Task::Background, Mode::Ac, true));
        assert!(!local_blocked(Task::Background, Mode::Battery, false), "an integrated GPU or the CPU: stays");
    }

    #[test]
    fn idle_vram_models_are_found_after_two_minutes() {
        let t0 = Instant::now();
        let v = json!({ "models": [
            { "name": "qwen2.5:7b", "size_vram": 5_000_000_000u64, "expires_at": "2318-01-01T00:00:00Z" },
            { "name": "tiny:cpu", "size_vram": 0, "expires_at": "2026-12-05T14:43:31+03:00" }
        ] });
        let models = parse_ps(&v);
        assert!(models[0].pinned() && !models[1].pinned());
        let mut idle = Idle::default();
        assert!(idle.due(&models, false, t0).is_empty());
        assert!(idle.due(&models, false, t0 + Duration::from_secs(60)).is_empty());
        let due = idle.due(&models, false, t0 + IDLE);
        assert_eq!(due.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["qwen2.5:7b"], "the CPU model stays");
        // Used meanwhile: the expiry moved, the clock starts over.
        let mut moved = models.clone();
        moved[0].expires = "2318-01-01T00:02:00Z".into();
        assert!(idle.due(&moved, false, t0 + IDLE + Duration::from_secs(1)).is_empty());
        // The shell's own turn on it keeps it.
        assert!(idle.due(&moved, true, t0 + IDLE * 3).is_empty());
        assert_eq!(idle.due(&moved, false, t0 + IDLE * 4).len(), 1);
    }

    #[test]
    fn a_dgpu_is_a_card_that_did_not_boot_the_display() {
        let root = std::env::temp_dir().join(format!("os-shell-drm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let card = |n: &str, boot: &str, driver: &str| {
            let dev = root.join(n).join("device");
            std::fs::create_dir_all(&dev).unwrap();
            std::fs::write(dev.join("boot_vga"), boot).unwrap();
            let d = root.join("drivers").join(driver);
            std::fs::create_dir_all(&d).unwrap();
            std::os::unix::fs::symlink(&d, dev.join("driver")).unwrap();
        };
        card("card0", "1\n", "i915");
        std::fs::create_dir_all(root.join("card0-eDP-1")).unwrap();
        assert!(!has_dgpu(&root), "an iGPU alone");
        card("card1", "0\n", "nvidia");
        assert!(has_dgpu(&root));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
