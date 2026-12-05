//! The top bar's optional modules and whether each is shown (settings.json `bar_<module>`), shared by
//! the shell's bar (os-shell bar/) and Settings › Appearance › Top bar (os-settings), so what one
//! writes is what the other reads.
//!
//! Modules that hide by themselves while they have nothing to say (no adapter, one layout, nothing in
//! use, no release waiting) are on by default; the ones that would always be there are opt-in.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarModule {
    /// Bluetooth: hidden without an adapter.
    Bluetooth,
    /// The keyboard layout: only with more than one configured.
    Layout,
    /// Microphone, camera and screen share in use.
    Privacy,
    /// A ready OS release (the Queue's update ticket).
    Updates,
    /// CPU and memory as a live readout.
    Meter,
    /// The clipboard history.
    Clipboard,
    /// Screenshots and recordings (os-snap).
    Capture,
}

impl BarModule {
    pub const ALL: [BarModule; 7] =
        [BarModule::Bluetooth, BarModule::Layout, BarModule::Privacy, BarModule::Updates, BarModule::Meter, BarModule::Clipboard, BarModule::Capture];

    /// The settings.json key.
    pub fn key(self) -> &'static str {
        match self {
            BarModule::Bluetooth => "bar_bluetooth",
            BarModule::Layout => "bar_layout",
            BarModule::Privacy => "bar_privacy",
            BarModule::Updates => "bar_updates",
            BarModule::Meter => "bar_meter",
            BarModule::Clipboard => "bar_clipboard",
            BarModule::Capture => "bar_capture",
        }
    }

    /// Shown when settings.json does not say.
    pub fn default_on(self) -> bool {
        matches!(self, BarModule::Bluetooth | BarModule::Layout | BarModule::Privacy | BarModule::Updates)
    }

    pub fn from_key(key: &str) -> Option<BarModule> {
        BarModule::ALL.into_iter().find(|m| m.key() == key)
    }
}

/// Which optional modules the bar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarPrefs([bool; 7]);

impl Default for BarPrefs {
    fn default() -> Self {
        BarPrefs(BarModule::ALL.map(BarModule::default_on))
    }
}

impl BarPrefs {
    /// From a settings.json document; a missing or non-bool value is the module's default.
    pub fn from_value(v: &Value) -> BarPrefs {
        BarPrefs(BarModule::ALL.map(|m| v[m.key()].as_bool().unwrap_or(m.default_on())))
    }

    pub fn on(&self, m: BarModule) -> bool {
        self.0[m as usize]
    }

    pub fn set(&mut self, m: BarModule, on: bool) {
        self.0[m as usize] = on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_hide_the_always_there_modules() {
        let p = BarPrefs::from_value(&json!({}));
        assert_eq!(p, BarPrefs::default());
        for m in [BarModule::Bluetooth, BarModule::Layout, BarModule::Privacy, BarModule::Updates] {
            assert!(p.on(m), "{m:?} hides by itself, so it is on");
        }
        for m in [BarModule::Meter, BarModule::Clipboard, BarModule::Capture] {
            assert!(!p.on(m), "{m:?} is opt-in");
        }
    }

    #[test]
    fn round_trip() {
        for m in BarModule::ALL {
            for on in [true, false] {
                let mut p = BarPrefs::default();
                p.set(m, on);
                let doc = Value::Object(BarModule::ALL.iter().map(|x| (x.key().to_string(), json!(p.on(*x)))).collect());
                assert_eq!(BarPrefs::from_value(&doc), p);
                assert_eq!(BarModule::from_key(m.key()), Some(m));
            }
        }
        assert_eq!(BarPrefs::from_value(&json!({"bar_meter": "yes"})).on(BarModule::Meter), false, "a non-bool is the default");
        assert_eq!(BarModule::from_key("bar_clock"), None);
    }
}
