//! Keyboard: one handler for both shell surfaces. Shortcuts first (quit, stats, settings, edit),
//! then the settings filter, the permission ask and menus. The text input (os_ui's TextInput) edits
//! itself; the shell steers its picker (Tab here; Enter, Esc, Up, Down and Backspace are input actions
//! the shell sees first) and forwards typing into it while it doesn't have the keyboard (the desktop
//! surface has it, or the dock is still opening).
use crate::fx::Fx;
use crate::Shell;
use gpui::{Context, Focusable, KeyDownEvent, Window};

/// Input actions the shell looks at before the input handles them.
#[derive(Clone, Copy)]
pub(crate) enum InputKey {
    Enter,
    Escape,
    Up,
    Down,
    Backspace,
}

impl Shell {
    pub(crate) fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        let typed = ks.key_char.clone().filter(|c| !(m.control || m.platform || m.alt) && !c.chars().all(char::is_control));

        // The overview inside the single dev window has the keyboard while it is open (overview.rs); its
        // new-workspace text field takes its own keys.
        if self.overview_inline_typing() {
            return;
        }
        if self.grab_inline_key(ev, cx) || self.overview_inline_key(ev) || self.ambient_inline_key() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The tile edit sheet takes its keys first (tileedit.rs); a field it does not take types itself.
        if self.tile_edit.is_some() {
            let taken = self.tile_edit_key(key, m.shift, m.alt, m.control, cx);
            if taken {
                cx.stop_propagation();
            }
            cx.notify();
            return;
        }
        // Esc puts back a widget held out of the catalog (nothing is added).
        if key == "escape" && self.place_cancel() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Esc closes the innermost open thing (escape.rs). A permission ask, dictation, setup and the
        // window switcher keep their own Esc below; a tile's field lets go of the keyboard first.
        let holds = self.permission.is_some()
            || self.dictation.phase != crate::dictation::Phase::Idle
            || self.onboard_has_keys()
            || self.island.switcher.open
            || self.canvas.input_focused(window, cx);
        if key == "escape" && !holds && self.escape_top(cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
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
                    if let Some(ch) = &typed {
                        self.settings_filter.push_str(ch);
                    }
                }
            }
            // The filter has the keys; nothing reaches the input.
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The window switcher's strip is up: Enter goes to the highlighted window, Esc closes it, Tab and
        // the arrows walk (switcher.rs; under Hyprland its submap has these keys first).
        if self.switcher_key(key, m.shift) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Shift+Tab: the agent's effort, one step round (low, medium, high, ...).
        if key == "tab" && m.shift && !self.island.launcher.open && !self.island.catalog.open && !self.island.tape.open && self.permission.is_none() {
            self.cycle_effort();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "e" && m.control {
            self.toggle_edit();
            cx.notify();
            return;
        }
        // Super+Alt+arrows: the selected (else the last pressed) tile moves one cell. Super+arrows,
        // Super+Shift+arrows and Super+Ctrl+arrows belong to the windows (binds.lua).
        if m.platform && m.alt && !m.shift && !m.control {
            let step = match key {
                "left" => Some((-1, 0)),
                "right" => Some((1, 0)),
                "up" => Some((0, -1)),
                "down" => Some((0, 1)),
                _ => None,
            };
            if let Some((dx, dy)) = step {
                self.nudge_tile(dx, dy);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // The open Queue takes its keys: 1 to 4 act, the arrows walk, Esc closes (queue.rs).
        if self.island.queue.open {
            if let Some(k) = crate::queue::key(key).filter(|_| !(m.control || m.alt || m.platform)) {
                self.queue_key(k);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // A workspace notice's open review on top (escape.rs): the arrows, Page Up/Down, Space, Home and
        // End scroll its diff (wsui.rs). The open input keeps its own arrows.
        if !self.desk.typing
            && !(m.control || m.alt || m.platform)
            && crate::escape::stack(&self.open_layers(cx)).last() == Some(&crate::escape::Layer::Notice)
            && self.notice_scroll_key(key)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // While a permission ask is pending the keyboard belongs to it: nothing is typed into the input
        // (the input waits, locked, and continues after the decision).
        if self.permission.is_some() {
            self.permission_key(key);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The model-error modal: Enter retries, Esc is NOT NOW (modelerr.rs).
        if self.model_error_key(key) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Dictating: Enter stops and transcribes, Esc cancels (dictation.rs).
        if self.dictation_key(key, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // First-run setup: a tour key that reached this surface (no compositor bind took it), then the
        // setup panel's own keys while it is the top segment.
        if self.onboard_tour_key(key, m.platform, m.shift) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.onboard_has_keys() {
            self.onboard_key(key, typed.as_deref(), m.control, m.alt, cx);
            cx.stop_propagation();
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
        // The shortcuts sheet takes every key while it is open: typing filters it, Esc closes it.
        if self.island.keysheet.open {
            self.keysheet_key(key, typed.as_deref());
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The tile catalog takes every key while it is open: typing searches, the arrows pick, Enter adds.
        if self.island.catalog.open {
            self.catalog_key(key, typed.as_deref(), m.shift, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The away card: Up/Down, Enter opens a row, S summarises, Esc closes (other keys go on). A focused
        // field (the dock input, a tile's Input) keeps its keys: typing "s" there is typing.
        let field_focused = (self.desk.input_shown && self.input.focus_handle(cx).is_focused(window)) || self.canvas.input_focused(window, cx);
        if !field_focused && self.away_key(key) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The Tape takes every key while it is open: Left/Right move the playhead, typing searches.
        if self.island.tape.open {
            self.tape_key(key, typed.as_deref(), m.shift, m.control);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The artifacts panel takes every key while it is open: typing filters, Enter opens a scroll.
        if self.artifacts_live() {
            self.artifacts_key(key, typed.as_deref());
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The recent conversations take every key while they are open: typing filters, Enter opens one.
        if self.island.sessions.open {
            self.sessions_key(key, typed.as_deref());
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The launcher takes every key while it is open (it closes when the input opens).
        if self.island.launcher.open {
            // Alt+1..4 runs the action chip under the query line.
            match key.parse::<usize>() {
                Ok(n @ 1..=crate::sense::MAX_CHIPS) if m.alt => self.launcher_chip(n - 1, cx),
                // Alt+a pad letter starts that pin; plain letters always type.
                _ if m.alt && self.island.launcher.mode == crate::launcher::Mode::Apps => self.verb_pad_key(key),
                _ => self.launcher_key(key, typed.as_deref(), cx),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A menu row edited in place (the workspace menu's Rename) takes every key.
        if self.menu_edit_key(key, typed.as_deref()) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // An open menu: Up/Down move its slab, Enter runs the item under it, Esc closes it.
        if let Some(menu) = self.desk.menu.as_mut() {
            let taken = match key {
                "escape" => {
                    self.desk.menu = None;
                    true
                }
                "up" => {
                    menu.move_hover(-1);
                    true
                }
                "down" => {
                    menu.move_hover(1);
                    true
                }
                "enter" => {
                    self.run_hovered(cx);
                    true
                }
                _ => false,
            };
            if taken {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // A whisper with the input closed: Tab accepts it, Esc dismisses it.
        if !self.desk.typing && self.whisper_visible() && matches!(key, "tab" | "escape") {
            if key == "tab" {
                self.accept_whisper();
            } else {
                self.dismiss_whisper();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.desk.input_shown && self.input.focus_handle(cx).is_focused(window) {
            // The input has the keyboard and edits itself. Tab belongs to the picker, else it accepts a
            // whisper (it never types a tab).
            if key == "tab" {
                if !self.picks().is_empty() {
                    self.pick(self.picker.sel, true, cx);
                } else if self.whisper_visible() {
                    self.accept_whisper();
                }
                cx.stop_propagation();
            } else if typed.is_some() {
                self.fx(if key == "space" { Fx::KeySpace } else { Fx::Key }, None);
            }
            cx.notify();
            return;
        }
        // A tile's Input field has the keyboard: it edits itself, nothing goes to the composer.
        if self.canvas.input_focused(window, cx) {
            return;
        }
        // Ctrl+Z / Ctrl+Shift+Z: undo and redo on the workspace's tile history (tilehist.rs), while
        // nothing is being typed.
        if key.eq_ignore_ascii_case("z") && m.control && !m.alt && !m.platform && !self.desk.typing {
            let ws = self.ws_key();
            if m.shift {
                self.hist_redo(&ws, None);
            } else {
                self.hist_undo(&ws, None);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // A running tile (open or focused, play.rs) takes the keys it binds while the composer is closed;
        // never one with Ctrl, Alt or Super (the shell's and the compositor's shortcuts).
        if !self.desk.typing && !(m.control || m.alt || m.platform) && self.play_key(key) {
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // E on the focused tile (or the one selected in edit mode) opens its edit sheet; Enter does in
        // edit mode.
        if !self.desk.typing && !(m.control || m.alt || m.platform) && (key == "e" || key == "enter" && self.desk.edit) {
            if let Some(id) = self.play.focused.clone().or_else(|| self.desk.selected.clone()) {
                self.open_tile_edit(&id, None);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // The input doesn't have the keyboard: typing goes into it from here, and so do its editing keys
        // (Ctrl+A, the arrows and Shift+arrows, Home/End, copy, cut, paste, undo; os-ui input.rs).
        if let Some(k) = os_ui::input::edit_key(key, m.control, m.alt, m.shift, m.platform).filter(|_| self.desk.typing) {
            self.with_input(cx, move |input, window, cx| input.apply_key(k, window, cx));
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let picking = !self.picks().is_empty();
        match key {
            "tab" | "enter" if picking => self.pick(self.picker.sel, key == "tab", cx),
            "up" if picking => self.move_pick(-1),
            "down" if picking => self.move_pick(1),
            "escape" if picking => self.picker.dismissed = true,
            "backspace" if self.desk.typing => {
                if !(self.input.read(cx).text().is_empty() && self.backspace_chip()) {
                    self.with_input(cx, |input, window, cx| {
                        let mut text = input.text().to_string();
                        text.pop();
                        input.set_text(text, window, cx);
                    });
                    self.fx(Fx::KeyBack, None);
                }
            }
            "escape" => {
                if self.unfocus_tile() {
                    // The running tile lets go first; the next Escape closes what is open.
                } else if self.desk.expanded.is_some() {
                    self.close_tile();
                } else if self.desk.typing {
                    // Closing keeps the draft and the chips; reopening continues where it stopped.
                    self.close_input();
                } else if self.desk.edit {
                    self.toggle_edit();
                } else {
                    self.dismiss_voice();
                    self.caption = None;
                }
            }
            "enter" if self.desk.typing => {
                let text = self.input.read(cx).text().to_string();
                self.submit(&text, cx);
            }
            // Nothing has the keyboard (no tile, no field): Enter opens the conversation input.
            "enter" if !self.desk.edit && self.play.focused.is_none() => {
                self.open_input();
            }
            "up" | "pageup" => self.desk.target_scroll -= 300.0,
            "down" | "pagedown" => self.desk.target_scroll += 300.0,
            _ => {
                if let Some(ch) = typed {
                    self.open_input();
                    self.fx(if ch == " " { Fx::KeySpace } else { Fx::Key }, None);
                    self.with_input(cx, move |input, window, cx| input.insert_at_caret(&ch, window, cx));
                }
            }
        }
        cx.notify();
    }

    /// An input action, seen before the input handles it: the picker and the permission ask take
    /// Enter / Esc / Up / Down, and Backspace on an empty input removes chips. Returns true when taken.
    pub(crate) fn on_input_action(&mut self, key: InputKey, cx: &mut Context<Self>) -> bool {
        if self.permission.is_some() {
            match key {
                InputKey::Enter => self.permission_key("enter"),
                InputKey::Escape => self.permission_key("escape"),
                _ => {}
            }
            return true;
        }
        if self.model_err.open.is_some() && !self.desk.typing {
            match key {
                InputKey::Enter => return self.model_error_key("enter"),
                InputKey::Escape => return self.model_error_key("escape"),
                _ => {}
            }
        }
        // Dictating: Enter stops and transcribes (never sends), Esc cancels.
        let dictating = match key {
            InputKey::Enter => self.dictation_key("enter", cx),
            InputKey::Escape => self.dictation_key("escape", cx),
            _ => false,
        };
        if dictating {
            return true;
        }
        let picking = !self.picks().is_empty();
        match key {
            InputKey::Enter if picking => self.pick(self.picker.sel, false, cx),
            InputKey::Escape if picking => self.picker.dismissed = true,
            InputKey::Up if picking => self.move_pick(-1),
            InputKey::Down if picking => self.move_pick(1),
            InputKey::Backspace if self.input.read(cx).text().is_empty() => return self.backspace_chip(),
            InputKey::Backspace => {
                self.fx(Fx::KeyBack, None);
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Keys for a pending permission ask. Keys right after the ask appears are swallowed, so an Enter
    /// meant for the prompt can't allow a command. With the input open, Esc only closes the input; Esc
    /// denies once the input is closed.
    fn permission_key(&mut self, key: &str) {
        let Some(ask) = self.permission.as_ref() else { return };
        if ask.since.elapsed() < crate::PERMISSION_KEY_GUARD {
            return;
        }
        match key {
            "enter" => self.answer_permission(true),
            "s" => self.allow_for_session(false),
            "a" => self.allow_for_session(true),
            "escape" if self.desk.typing => self.close_input(),
            "escape" => self.answer_permission(false),
            _ => {}
        }
    }
}
