//! Keyboard: one handler for both shell surfaces. Shortcuts first (quit, stats, settings, edit),
//! then the settings filter, the permission ask, menus and @mentions, then the text input.
use crate::fx::Fx;
use crate::Shell;
use gpui::{Context, KeyDownEvent};

impl Shell {
    pub(crate) fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();

        if key == "q" && m.control && m.shift {
            cx.quit();
            return;
        }
        if key == "d" && m.control && m.shift {
            self.show_stats = !self.show_stats;
            cx.notify();
            return;
        }
        if key == "," && m.control {
            self.settings_open = !self.settings_open;
            self.settings_filter.clear();
            cx.notify();
            return;
        }
        if self.settings_open && self.permission.is_none() {
            match key {
                "escape" => {
                    self.settings_open = false;
                    self.settings_filter.clear();
                }
                "backspace" => {
                    self.settings_filter.pop();
                }
                _ => {
                    if !(m.control || m.platform || m.alt) {
                        if let Some(ch) = &ks.key_char {
                            if !ch.chars().all(char::is_control) {
                                self.settings_filter.push_str(ch);
                            }
                        }
                    }
                }
            }
            cx.notify();
            return;
        }
        if key == "e" && m.control {
            self.toggle_edit();
            cx.notify();
            return;
        }
        // While a permission ask is pending the keyboard belongs to it: nothing is typed into the input
        // (the input waits, locked, and continues after the decision). Keys right after the ask appears are
        // swallowed, so an Enter meant for the prompt can't allow a command. With the input open, Esc only
        // closes the input; Esc denies once the input is closed.
        if let Some(ask) = self.permission.as_ref() {
            if ask.since.elapsed() >= crate::PERMISSION_KEY_GUARD {
                match key {
                    "enter" => self.answer_permission(true),
                    "s" => self.allow_for_session(false),
                    "a" => self.allow_for_session(true),
                    "escape" if self.desk.typing => self.close_input(),
                    "escape" => self.answer_permission(false),
                    _ => {}
                }
            }
            cx.notify();
            return;
        }
        if key == "enter" && (m.platform || m.control) {
            if self.desk.typing {
                self.close_input();
            } else {
                self.open_input();
            }
            cx.notify();
            return;
        }
        if self.desk.menu.is_some() && key == "escape" {
            self.desk.menu = None;
            cx.notify();
            return;
        }
        if matches!(key, "tab" | "enter") {
            if let Some((id, _)) = self.mention_matches().into_iter().next() {
                self.pick_mention(&id);
                cx.notify();
                return;
            }
        }
        if key == "backspace" && self.desk.typing && self.input.is_empty() && !self.refs.is_empty() {
            // Two steps, so nothing disappears by accident: arm (red), then remove.
            if self.desk.armed_ref {
                self.refs.pop();
                self.desk.armed_ref = false;
            } else {
                self.desk.armed_ref = true;
            }
            self.fx(Fx::KeyBack, None);
            cx.notify();
            return;
        }
        self.desk.armed_ref = false;
        match key {
            "escape" => {
                if self.desk.expanded.is_some() {
                    self.close_tile();
                } else if self.desk.typing {
                    // Closing keeps the draft and references; reopening continues where it stopped.
                    self.close_input();
                } else if self.desk.edit {
                    self.toggle_edit();
                } else {
                    self.caption = None;
                }
            }
            "enter" if self.desk.typing => self.submit(),
            "backspace" if self.desk.typing => {
                self.input.pop();
                self.fx(Fx::KeyBack, None);
            }
            "up" | "pageup" => self.desk.target_scroll -= 300.0,
            "down" | "pagedown" => self.desk.target_scroll += 300.0,
            _ => {
                if !(m.control || m.platform || m.alt) {
                    if let Some(ch) = &ks.key_char {
                        if !ch.chars().all(char::is_control) {
                            self.open_input();
                            self.input.push_str(ch);
                            self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                        }
                    }
                }
            }
        }
        cx.notify();
    }
}
