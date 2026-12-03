//! Sound: everything the audio server exposes — output devices, input devices and the applications
//! that are playing or recording.
//! Read: one `pw-dump` JSON snapshot (PipeWire + WirePlumber). Fallback: `pactl -f json` (PulseAudio
//! or pipewire-pulse). Write: `wpctl` with node ids, or `pactl` with names / stream indexes.
use crate::sys::{run_for, which, CmdErr};
use serde_json::Value;
use std::collections::HashMap;

const SECS: u64 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    PipeWire,
    Pulse,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::PipeWire => "PIPEWIRE · WPCTL",
            Backend::Pulse => "PULSE · PACTL",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Sink (speakers, headphones, HDMI).
    Output,
    /// Source (microphones).
    Input,
    /// An application playing sound.
    Playback,
    /// An application recording.
    Record,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    /// wpctl: node id. pactl: device name or stream index.
    pub id: String,
    pub name: String,
    /// Stream: what is playing (media.name). Device: profile / port description.
    pub detail: String,
    /// Percent as wpctl / pactl show it (cubic scale on PipeWire); may exceed 100.
    pub volume: u32,
    pub muted: bool,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub backend: Backend,
    pub server: String,
    pub nodes: Vec<Node>,
}

impl Audio {
    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(move |n| n.kind == kind)
    }

    pub fn default_of(&self, kind: Kind) -> Option<&Node> {
        self.of(kind).find(|n| n.is_default).or_else(|| self.of(kind).next())
    }

    pub fn node_mut(&mut self, kind: Kind, id: &str) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.kind == kind && n.id == id)
    }
}

/// Why there is no sound: which pieces are present, and the error the tools gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Missing {
    pub checks: Vec<(&'static str, bool)>,
    pub detail: String,
}

pub fn snapshot() -> Result<Audio, Missing> {
    let mut errs = Vec::new();
    let (pw_dump, wpctl, pactl) = (which("pw-dump").is_some(), which("wpctl").is_some(), which("pactl").is_some());
    if pw_dump && wpctl {
        match run_for("pw-dump", &[], SECS) {
            Ok(out) => match parse_pw_dump(&out) {
                Some(a) => return Ok(a),
                None => errs.push("pw-dump: unreadable output".to_string()),
            },
            Err(e) => errs.push(e.text()),
        }
    }
    if pactl {
        match pulse() {
            Ok(a) => return Ok(a),
            Err(e) => errs.push(e.text()),
        }
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_default();
    let socket = runtime.join("pipewire-0").exists() || runtime.join("pulse/native").exists();
    Err(Missing {
        checks: vec![
            ("pipewire", pw_dump),
            ("wireplumber", wpctl),
            ("pipewire-pulse", which("pipewire-pulse").is_some()),
            ("pactl", pactl),
            ("socket", socket),
        ],
        detail: errs.join(" / "),
    })
}

// ----- PipeWire -------------------------------------------------------------------------------

fn truthy(v: &Value) -> bool {
    v.as_bool().unwrap_or(false) || v.as_str() == Some("true")
}

fn first_str<'a>(props: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().filter_map(|k| props[*k].as_str()).find(|s| !s.trim().is_empty()).unwrap_or("")
}

/// Name inside a "default.audio.*" metadata value: {"name": "..."} as an object or as a JSON string.
fn meta_name(v: &Value) -> Option<String> {
    match v {
        Value::Object(_) => v["name"].as_str().map(str::to_string),
        Value::String(s) => serde_json::from_str::<Value>(s).ok().and_then(|j| j["name"].as_str().map(str::to_string)),
        _ => None,
    }
}

/// Volume and mute from a node's Props params. Linear channel volumes -> cubic percent (as wpctl).
fn pw_volume(params: &Value) -> (u32, bool) {
    let mut vol = None;
    let mut mute = false;
    for p in params["Props"].as_array().into_iter().flatten() {
        if let Some(m) = p["mute"].as_bool() {
            mute = m;
        }
        if vol.is_none() {
            let ch: Vec<f64> = p["channelVolumes"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            if !ch.is_empty() {
                vol = Some(ch.iter().sum::<f64>() / ch.len() as f64);
            }
        }
    }
    (vol.map(|v| (v.max(0.0).cbrt() * 100.0).round() as u32).unwrap_or(0), mute)
}

pub fn parse_pw_dump(text: &str) -> Option<Audio> {
    let v: Value = serde_json::from_str(text).ok()?;
    let objs = v.as_array()?;
    let mut defaults: HashMap<String, String> = HashMap::new();
    let mut server = String::from("PIPEWIRE");
    for o in objs {
        match o["type"].as_str().unwrap_or("") {
            "PipeWire:Interface:Metadata" if o["props"]["metadata.name"].as_str() == Some("default") => {
                for m in o["metadata"].as_array().into_iter().flatten() {
                    if let (Some(k), Some(name)) = (m["key"].as_str(), meta_name(&m["value"])) {
                        defaults.insert(k.to_string(), name);
                    }
                }
            }
            "PipeWire:Interface:Core" => {
                if let Some(ver) = o["info"]["version"].as_str() {
                    server = format!("PIPEWIRE {ver}");
                }
            }
            _ => {}
        }
    }
    let default_of = |kind: &str| defaults.get(&format!("default.audio.{kind}")).or_else(|| defaults.get(&format!("default.configured.audio.{kind}"))).cloned();
    let (def_sink, def_source) = (default_of("sink"), default_of("source"));

    let mut nodes = Vec::new();
    for o in objs.iter().filter(|o| o["type"].as_str() == Some("PipeWire:Interface:Node")) {
        let props = &o["info"]["props"];
        let class = props["media.class"].as_str().unwrap_or("");
        let kind = if class.starts_with("Audio/Sink") {
            Kind::Output
        } else if class.starts_with("Audio/Source") {
            Kind::Input
        } else if class == "Stream/Output/Audio" {
            Kind::Playback
        } else if class == "Stream/Input/Audio" {
            Kind::Record
        } else {
            continue;
        };
        // Level meters (pavucontrol and friends) are not real recordings.
        if truthy(&props["stream.monitor"]) {
            continue;
        }
        let Some(id) = o["id"].as_u64() else { continue };
        let node_name = props["node.name"].as_str().unwrap_or("");
        let (name, detail) = match kind {
            Kind::Output | Kind::Input => (first_str(props, &["node.description", "node.nick", "node.name"]), first_str(props, &["device.profile.description"])),
            _ => (first_str(props, &["application.name", "node.description", "node.name"]), first_str(props, &["media.name"])),
        };
        let (volume, muted) = pw_volume(&o["info"]["params"]);
        let is_default = match kind {
            Kind::Output => def_sink.as_deref() == Some(node_name),
            Kind::Input => def_source.as_deref() == Some(node_name),
            _ => false,
        };
        nodes.push(Node { kind, id: id.to_string(), name: name.to_string(), detail: detail.to_string(), volume, muted, is_default });
    }
    sort(&mut nodes);
    Some(Audio { backend: Backend::PipeWire, server, nodes })
}

fn sort(nodes: &mut [Node]) {
    nodes.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.id.cmp(&b.id)));
}

// ----- PulseAudio protocol (pactl) ------------------------------------------------------------

fn pulse() -> Result<Audio, CmdErr> {
    let info: Value = serde_json::from_str(&run_for("pactl", &["-f", "json", "info"], SECS)?).map_err(|e| CmdErr::Failed(format!("pactl: {e}")))?;
    let def_sink = info["default_sink_name"].as_str().unwrap_or("").to_string();
    let def_source = info["default_source_name"].as_str().unwrap_or("").to_string();
    let server = format!("{} {}", info["server_name"].as_str().unwrap_or("pulseaudio"), info["server_version"].as_str().unwrap_or("")).trim().to_uppercase();
    let mut nodes = Vec::new();
    for (what, kind, default) in
        [("sinks", Kind::Output, def_sink.as_str()), ("sources", Kind::Input, def_source.as_str()), ("sink-inputs", Kind::Playback, ""), ("source-outputs", Kind::Record, "")]
    {
        let out = run_for("pactl", &["-f", "json", "list", what], SECS)?;
        nodes.extend(parse_pulse_list(&out, kind, default));
    }
    sort(&mut nodes);
    Ok(Audio { backend: Backend::Pulse, server, nodes })
}

/// Average of "value_percent" ("40%") over the channels of a pactl volume object.
fn pulse_volume(v: &Value) -> u32 {
    let ch: Vec<u32> = v.as_object().into_iter().flat_map(|m| m.values()).filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').trim().parse().ok()).collect();
    if ch.is_empty() {
        0
    } else {
        ch.iter().sum::<u32>() / ch.len() as u32
    }
}

pub fn parse_pulse_list(text: &str, kind: Kind, default: &str) -> Vec<Node> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let mut out = Vec::new();
    for o in &items {
        let props = &o["properties"];
        if kind == Kind::Input {
            let monitor_of = o["monitor_of_sink"].as_str().unwrap_or("n/a");
            if props["device.class"].as_str() == Some("monitor") || (monitor_of != "n/a" && !monitor_of.is_empty()) {
                continue;
            }
        }
        if truthy(&props["stream.monitor"]) {
            continue;
        }
        let (id, name, detail) = match kind {
            Kind::Output | Kind::Input => {
                let name = o["name"].as_str().unwrap_or("").to_string();
                let desc = o["description"].as_str().filter(|s| !s.is_empty()).unwrap_or(&name).to_string();
                (name, desc, o["active_port"].as_str().unwrap_or("").to_string())
            }
            _ => {
                let Some(idx) = o["index"].as_u64() else { continue };
                (idx.to_string(), first_str(props, &["application.name", "node.name"]).to_string(), first_str(props, &["media.name"]).to_string())
            }
        };
        let is_default = !default.is_empty() && id == default;
        out.push(Node { kind, id, name, detail, volume: pulse_volume(&o["volume"]), muted: o["mute"].as_bool().unwrap_or(false), is_default });
    }
    out
}

fn pulse_target(kind: Kind) -> &'static str {
    match kind {
        Kind::Output => "sink",
        Kind::Input => "source",
        Kind::Playback => "sink-input",
        Kind::Record => "source-output",
    }
}

// ----- Writes ---------------------------------------------------------------------------------

pub fn set_volume(backend: Backend, kind: Kind, id: &str, pct: u32) -> Result<(), CmdErr> {
    let pct = pct.min(100);
    match backend {
        Backend::PipeWire => run_for("wpctl", &["set-volume", "-l", "1.0", id, &format!("{:.2}", pct as f64 / 100.0)], SECS),
        Backend::Pulse => run_for("pactl", &[&format!("set-{}-volume", pulse_target(kind)), id, &format!("{pct}%")], SECS),
    }
    .map(drop)
}

pub fn set_mute(backend: Backend, kind: Kind, id: &str, mute: bool) -> Result<(), CmdErr> {
    let v = if mute { "1" } else { "0" };
    match backend {
        Backend::PipeWire => run_for("wpctl", &["set-mute", id, v], SECS),
        Backend::Pulse => run_for("pactl", &[&format!("set-{}-mute", pulse_target(kind)), id, v], SECS),
    }
    .map(drop)
}

/// Makes a device the default output / input.
pub fn set_default(backend: Backend, kind: Kind, id: &str) -> Result<(), CmdErr> {
    match backend {
        Backend::PipeWire => run_for("wpctl", &["set-default", id], SECS),
        Backend::Pulse => run_for("pactl", &[&format!("set-default-{}", pulse_target(kind)), id], SECS),
    }
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PW: &str = r#"[
      {"id": 0, "type": "PipeWire:Interface:Core", "info": {"version": "1.6.12"}},
      {"id": 40, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"},
       "metadata": [
         {"subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": {"name": "alsa_output.hdmi"}},
         {"subject": 0, "key": "default.audio.source", "type": "Spa:String:JSON", "value": "{\"name\":\"alsa_input.mic\"}"}
       ]},
      {"id": 51, "type": "PipeWire:Interface:Node", "info": {
         "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.speakers", "node.description": "Speakers"},
         "params": {"Props": [{"volume": 1.0, "mute": false, "channelVolumes": [0.125, 0.125]}]}}},
      {"id": 52, "type": "PipeWire:Interface:Node", "info": {
         "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.hdmi", "node.description": "HDMI"},
         "params": {"Props": [{"mute": true, "channelVolumes": [1.0, 1.0]}]}}},
      {"id": 60, "type": "PipeWire:Interface:Node", "info": {
         "props": {"media.class": "Audio/Source", "node.name": "alsa_input.mic", "node.nick": "Mic"},
         "params": {"Props": [{"channelVolumes": [0.064]}]}}},
      {"id": 70, "type": "PipeWire:Interface:Node", "info": {
         "props": {"media.class": "Stream/Output/Audio", "application.name": "Firefox", "media.name": "Song"},
         "params": {"Props": [{"channelVolumes": [1.0, 1.0], "mute": false}]}}},
      {"id": 71, "type": "PipeWire:Interface:Node", "info": {
         "props": {"media.class": "Stream/Input/Audio", "application.name": "Meter", "stream.monitor": "true"}}},
      {"id": 80, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Video/Source"}}}
    ]"#;

    #[test]
    fn pw_dump() {
        let a = parse_pw_dump(PW).unwrap();
        assert_eq!(a.server, "PIPEWIRE 1.6.12");
        let outs: Vec<_> = a.of(Kind::Output).collect();
        assert_eq!(outs.len(), 2);
        assert_eq!((outs[0].name.as_str(), outs[0].is_default, outs[0].muted, outs[0].volume), ("HDMI", true, true, 100));
        assert_eq!((outs[1].name.as_str(), outs[1].volume), ("Speakers", 50));
        let mic = a.default_of(Kind::Input).unwrap();
        assert_eq!((mic.name.as_str(), mic.id.as_str(), mic.volume, mic.is_default), ("Mic", "60", 40, true));
        let streams: Vec<_> = a.of(Kind::Playback).collect();
        assert_eq!((streams[0].name.as_str(), streams[0].detail.as_str()), ("Firefox", "Song"));
        assert_eq!(a.of(Kind::Record).count(), 0, "level meters are skipped");
        assert!(parse_pw_dump("not json").is_none());
        assert_eq!(parse_pw_dump("[]").unwrap().nodes.len(), 0);
    }

    #[test]
    fn pulse_lists() {
        let sources = r#"[
          {"index": 1, "name": "sink.monitor", "description": "Monitor of Sink", "mute": false, "monitor_of_sink": "sink",
           "volume": {"mono": {"value_percent": "100%"}}, "properties": {"device.class": "monitor"}},
          {"index": 2, "name": "mic", "description": "Microphone", "mute": true, "monitor_of_sink": "n/a",
           "volume": {"front-left": {"value_percent": "30%"}, "front-right": {"value_percent": "50%"}}, "properties": {}}
        ]"#;
        let n = parse_pulse_list(sources, Kind::Input, "mic");
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].id.as_str(), n[0].name.as_str(), n[0].volume, n[0].muted, n[0].is_default), ("mic", "Microphone", 40, true, true));
        let inputs = r#"[{"index": 7, "sink": 0, "mute": false, "volume": {"mono": {"value_percent": "80%"}},
                          "properties": {"application.name": "mpv", "media.name": "clip.mkv"}}]"#;
        let s = parse_pulse_list(inputs, Kind::Playback, "");
        assert_eq!((s[0].id.as_str(), s[0].name.as_str(), s[0].detail.as_str(), s[0].volume), ("7", "mpv", "clip.mkv", 80));
        assert!(parse_pulse_list("garbage", Kind::Output, "").is_empty());
    }
}
