//! Sound status for the bar through pactl (PipeWire's pulse server or PulseAudio): the default
//! output's volume and mute, the outputs to switch between and the default microphone's mute.
//! `pactl subscribe` drives re-reads (sink, source and server events only; our own pactl calls
//! show up as client events and are ignored). Volume drags are coalesced: one writer thread sends
//! the latest value.
use super::{follow, run, Hub};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// Percent as pactl shows it (may exceed 100).
    pub volume: u32,
    pub muted: bool,
    pub sinks: Vec<Sink>,
    pub default: String,
    /// None without a microphone.
    pub mic_muted: Option<bool>,
}

/// The null sink pipewire-pulse invents when there is no real output.
const DUMMY: &str = "auto_null";

pub fn start(hub: Hub) {
    let (tx, rx) = mpsc::channel::<()>();
    follow("pactl", &["subscribe"], move |line| {
        let relevant = line.contains(" on sink #") || line.contains(" on source #") || line.contains(" on server");
        !relevant || tx.send(()).is_ok()
    });
    std::thread::spawn(move || loop {
        let read = read();
        hub.update(|s| {
            let mut next = read;
            // While a drag is being written, the slider's value wins over a stale read.
            if let (Some(n), Some(old)) = (next.as_mut(), s.sound.as_ref()) {
                if WRITING.load(Ordering::Acquire) {
                    n.volume = old.volume;
                }
            }
            let changed = s.sound != next;
            s.sound = next;
            changed
        });
        if rx.recv().is_err() {
            return; // pactl is not installed
        }
        std::thread::sleep(Duration::from_millis(120));
        while rx.try_recv().is_ok() {}
    });
}

/// Mean of a pactl JSON volume object's channel percents ("front-left": {"value_percent": "45%"}).
fn percent(volume: &Value) -> u32 {
    let v: Vec<u32> = volume
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').trim().parse().ok())
        .collect();
    if v.is_empty() { 0 } else { v.iter().sum::<u32>() / v.len() as u32 }
}

/// Builds the status from `pactl -f json list sinks`, `list sources` and the default names.
pub fn parse(sinks: &str, default_sink: &str, sources: &str, default_source: &str) -> Option<Sound> {
    let sinks: Vec<Value> = serde_json::from_str::<Value>(sinks).ok()?.as_array()?.iter().filter(|s| s["name"].as_str() != Some(DUMMY)).cloned().collect();
    let default_sink = default_sink.trim();
    let current = sinks.iter().find(|s| s["name"].as_str() == Some(default_sink)).or_else(|| sinks.first())?;
    let mic_muted = serde_json::from_str::<Value>(sources).ok().and_then(|v| {
        let list = v.as_array()?.clone();
        let real = |s: &&Value| s["monitor_source"].as_str().map_or(true, str::is_empty) && !s["name"].as_str().unwrap_or("").ends_with(".monitor");
        let src = list.iter().filter(real).find(|s| s["name"].as_str() == Some(default_source.trim())).or_else(|| list.iter().find(real))?;
        src["mute"].as_bool()
    });
    Some(Sound {
        volume: percent(&current["volume"]),
        muted: current["mute"].as_bool().unwrap_or(false),
        default: current["name"].as_str().unwrap_or("").to_string(),
        sinks: sinks
            .iter()
            .map(|s| {
                let name = s["name"].as_str().unwrap_or("").to_string();
                let label = s["description"].as_str().filter(|d| !d.is_empty()).map(str::to_string).unwrap_or_else(|| name.clone());
                Sink { name, label }
            })
            .collect(),
        mic_muted,
    })
}

fn read() -> Option<Sound> {
    let sinks = run("pactl", &["-f", "json", "list", "sinks"]).ok()?;
    let default_sink = run("pactl", &["get-default-sink"]).unwrap_or_default();
    let sources = run("pactl", &["-f", "json", "list", "sources"]).unwrap_or_default();
    let default_source = run("pactl", &["get-default-source"]).unwrap_or_default();
    parse(&sinks, &default_sink, &sources, &default_source)
}

static PENDING: Mutex<Option<u32>> = Mutex::new(None);
static WRITING: AtomicBool = AtomicBool::new(false);

/// Sets the default output's volume (percent). The bar shows it at once; the writes are coalesced.
pub fn set_volume(hub: &Hub, pct: u32) {
    hub.update(|s| s.sound.as_mut().map_or(false, |n| {
        let changed = n.volume != pct || n.muted;
        n.volume = pct;
        n.muted = false;
        changed
    }));
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    *pending = Some(pct);
    if WRITING.swap(true, Ordering::AcqRel) {
        return;
    }
    drop(pending);
    std::thread::spawn(|| loop {
        let next = {
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            let next = pending.take();
            if next.is_none() {
                WRITING.store(false, Ordering::Release);
            }
            next
        };
        let Some(pct) = next else { return };
        let _ = run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")]);
        let _ = run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]);
    });
}

fn act(hub: &Hub, optimistic: impl FnOnce(&mut Sound), args: Vec<String>) {
    hub.update(|s| s.sound.as_mut().map_or(false, |n| {
        optimistic(n);
        true
    }));
    std::thread::spawn(move || {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let _ = run("pactl", &args);
    });
}

pub fn toggle_mute(hub: &Hub) {
    act(hub, |n| n.muted = !n.muted, vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), "toggle".into()]);
}

pub fn toggle_mic(hub: &Hub) {
    act(hub, |n| n.mic_muted = n.mic_muted.map(|m| !m), vec!["set-source-mute".into(), "@DEFAULT_SOURCE@".into(), "toggle".into()]);
}

pub fn set_default(hub: &Hub, name: String) {
    let shown = name.clone();
    act(hub, move |n| n.default = shown, vec!["set-default-sink".into(), name]);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINKS: &str = r#"[{"name":"auto_null","description":"Dummy Output","mute":false,"volume":{"front-left":{"value_percent":"100%"}}},
        {"name":"alsa_output.hdmi","description":"HDMI","mute":false,"volume":{"front-left":{"value_percent":"40%"},"front-right":{"value_percent":"44%"}}},
        {"name":"alsa_output.analog","description":"Speakers","mute":true,"volume":{"mono":{"value_percent":"70%"}}}]"#;
    const SOURCES: &str = r#"[{"name":"alsa_output.analog.monitor","monitor_source":"","mute":false},
        {"name":"alsa_input.mic","monitor_source":"","mute":true}]"#;

    #[test]
    fn default_output_and_mic() {
        let s = parse(SINKS, "alsa_output.analog\n", SOURCES, "alsa_input.mic\n").unwrap();
        assert_eq!((s.volume, s.muted, s.default.as_str()), (70, true, "alsa_output.analog"));
        assert_eq!(s.sinks.iter().map(|k| k.label.as_str()).collect::<Vec<_>>(), vec!["HDMI", "Speakers"]);
        assert_eq!(s.mic_muted, Some(true));
        let s = parse(SINKS, "gone", "[]", "").unwrap();
        assert_eq!((s.volume, s.default.as_str(), s.mic_muted), (42, "alsa_output.hdmi", None));
    }

    #[test]
    fn only_the_dummy_means_no_sound() {
        assert!(parse(r#"[{"name":"auto_null","volume":{}}]"#, "auto_null", "[]", "").is_none());
    }
}
