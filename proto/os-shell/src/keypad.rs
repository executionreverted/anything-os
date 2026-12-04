//! The launcher's keypad: twelve pinned apps on a 4 × 3 pad, each printed with the keyboard letter
//! that starts it (Q W E R / A S D F / Z X C V). With the launcher open and its input empty, that
//! letter launches the pin; an empty pad lets the letter type.
//!
//! Pins are desktop ids, one per line in `launcher-pins` next to the session file (an empty line is an
//! empty pad). Until the user pins anything the pad shows the recent apps.

/// The pads' letters, row by row.
pub(crate) const KEYS: [char; 12] = ['Q', 'W', 'E', 'R', 'A', 'S', 'D', 'F', 'Z', 'X', 'C', 'V'];
pub(crate) const COLS: usize = 4;
pub(crate) const PADS: usize = KEYS.len();

/// The pad a key name starts ("e" → 2). Letters only; anything else is None.
pub(crate) fn pad_of(key: &str) -> Option<usize> {
    let mut chars = key.chars();
    let c = chars.next()?.to_ascii_uppercase();
    if chars.next().is_some() {
        return None;
    }
    KEYS.iter().position(|k| *k == c)
}

/// The letter printed on a pad.
pub(crate) fn letter(pad: usize) -> char {
    KEYS[pad % PADS]
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pins {
    pads: [Option<String>; PADS],
    /// Whether the user ever pinned (false: the pads follow the recent apps).
    pub saved: bool,
}

impl Pins {
    /// The pins file's text.
    pub fn parse(text: &str) -> Self {
        let mut p = Pins { saved: true, ..Pins::default() };
        for (i, line) in text.lines().take(PADS).enumerate() {
            let id = line.trim();
            p.pads[i] = (!id.is_empty()).then(|| id.to_string());
        }
        p
    }

    /// The text the file keeps.
    pub fn text(&self) -> String {
        self.pads.iter().map(|p| p.as_deref().unwrap_or("")).collect::<Vec<_>>().join("\n")
    }

    /// Pads filled with the first ids of `recent` (an unpinned pad).
    pub fn from_recent(recent: &[String]) -> Self {
        let mut p = Pins::default();
        for (i, id) in recent.iter().take(PADS).enumerate() {
            p.pads[i] = Some(id.clone());
        }
        p
    }

    pub fn get(&self, pad: usize) -> Option<&str> {
        self.pads.get(pad)?.as_deref()
    }

    pub fn pad_of_id(&self, id: &str) -> Option<usize> {
        self.pads.iter().position(|p| p.as_deref() == Some(id))
    }

    /// Pins an app on the first empty pad (where it already is, if pinned). None: the pad is full.
    pub fn pin(&mut self, id: &str) -> Option<usize> {
        if let Some(i) = self.pad_of_id(id) {
            return Some(i);
        }
        let i = self.pads.iter().position(Option::is_none)?;
        self.pads[i] = Some(id.to_string());
        self.saved = true;
        Some(i)
    }

    /// Puts an app on one pad (a drop): an app pinned elsewhere moves there, and what the pad held
    /// takes its old place.
    pub fn put(&mut self, pad: usize, id: &str) {
        if pad >= PADS {
            return;
        }
        let old = self.pads[pad].take();
        if let Some(from) = self.pad_of_id(id) {
            self.pads[from] = old;
        }
        self.pads[pad] = Some(id.to_string());
        self.saved = true;
    }

    pub fn unpin(&mut self, pad: usize) {
        if let Some(p) = self.pads.get_mut(pad) {
            *p = None;
            self.saved = true;
        }
    }

    /// Forgets pins whose app is gone (`known` says which ids exist).
    pub fn retain(&mut self, known: impl Fn(&str) -> bool) {
        for p in self.pads.iter_mut() {
            if p.as_deref().map_or(false, |id| !known(id)) {
                *p = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_map_to_pads_row_by_row() {
        assert_eq!(pad_of("q"), Some(0));
        assert_eq!(pad_of("r"), Some(3));
        assert_eq!(pad_of("a"), Some(4));
        assert_eq!(pad_of("F"), Some(7));
        assert_eq!(pad_of("z"), Some(8));
        assert_eq!(pad_of("v"), Some(11));
        assert_eq!(pad_of("t"), None);
        assert_eq!(pad_of("space"), None);
        assert_eq!(pad_of("1"), None);
        assert_eq!(pad_of(""), None);
        for i in 0..PADS {
            assert_eq!(pad_of(&letter(i).to_string()), Some(i));
        }
        assert_eq!(letter(2), 'E');
    }

    #[test]
    fn pins_round_trip_and_edit() {
        let mut p = Pins::parse("firefox.desktop\n\nos-term.desktop\n");
        assert_eq!(p.get(0), Some("firefox.desktop"));
        assert_eq!(p.get(1), None);
        assert_eq!(p.get(2), Some("os-term.desktop"));
        // Pinning fills the first empty pad; pinning again finds it.
        assert_eq!(p.pin("files.desktop"), Some(1));
        assert_eq!(p.pin("firefox.desktop"), Some(0));
        // A drop moves a pinned app and swaps what the pad held.
        p.put(2, "firefox.desktop");
        assert_eq!((p.get(0), p.get(2)), (Some("os-term.desktop"), Some("firefox.desktop")));
        p.put(5, "mpv.desktop");
        assert_eq!(p.get(5), Some("mpv.desktop"));
        p.unpin(5);
        assert_eq!(p.get(5), None);
        let again = Pins::parse(&p.text());
        assert_eq!(again.pads, p.pads);
        p.retain(|id| id != "files.desktop");
        assert_eq!(p.get(1), None);
    }

    #[test]
    fn a_full_pad_takes_no_more_pins() {
        let mut p = Pins::default();
        for i in 0..PADS {
            assert_eq!(p.pin(&format!("a{i}")), Some(i));
        }
        assert_eq!(p.pin("one-more"), None);
        let r = Pins::from_recent(&["x".into(), "y".into()]);
        assert_eq!((r.get(0), r.get(1), r.get(2), r.saved), (Some("x"), Some("y"), None, false));
    }
}
