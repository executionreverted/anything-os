//! Esc closes the innermost open thing first. Everything the shell can have open above the desktop is a
//! layer of one stack, bottom to top (`stack`): the focus view, the conversation panel, the open input,
//! a workspace notice with its review open (wsui.rs: an agent's proposal and its diff), the Island's top segments (Settings, the launcher, the conversations, the artifacts, the Tape, the
//! catalog and its "Add to which workspace?" step, the shortcuts, the Queue, the away card, the model error), the input's @ picker, a context
//! menu and its row being edited, and a top bar dropdown. Esc pops the top one, and only that one.
//!
//! How Esc reaches the shell. The dock and the bar are layer-shell surfaces with on-demand keyboard: they
//! get the keyboard only when clicked, and follow_mouse hands it back to the window under the pointer as
//! soon as the pointer moves there. A panel opened by a shortcut (Super+comma, Super+Space, ...) or left
//! open while the pointer went back to an app never sees the key: Esc went to the app. So while the stack
//! is not empty the shell puts Hyprland in the `os-esc` submap (binds.lua): every shortcut works as
//! usual and Esc runs `os-ctl escape`, which lands here (`/escape`) whoever has the keyboard. The shell
//! leaves the submap when the stack is empty. Not while a permission ask waits, dictation records,
//! first-run setup has the keys or the window switcher runs (its own `os-switch` submap): those keep the
//! key as they had it. The overview (the workspace list) runs in its own `os-wslist` submap while it is
//! open and is held the same way; it, the capture picker and the ambient face are surfaces with
//! exclusive keyboard: they get Esc directly and are not layers here.
use crate::island::Top;
use crate::Shell;
use gpui::Context;

/// One open thing Esc can close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    /// The focus view of a tile (desktop).
    Expanded,
    /// The conversation panel.
    Voice,
    /// The open input.
    Input,
    /// A workspace notice with its review (the diff) open (wsui.rs).
    Notice,
    Away,
    ModelError,
    Queue,
    Settings,
    Launcher,
    Sessions,
    Artifacts,
    Tape,
    Catalog,
    /// The catalog's "Add to which workspace?" step (catalog.rs): Esc steps back to the widgets.
    CatalogChoice,
    Keysheet,
    /// The input's @ / $ picker.
    Picker,
    /// A context menu (desktop, tile, dock, workspace).
    Menu,
    /// A menu row edited in place (the workspace menu's Rename).
    MenuEdit,
    /// A top bar dropdown (its surface is above the dock's).
    BarPanel,
}

/// What is open, as the stack reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Open {
    pub expanded: bool,
    pub voice: bool,
    pub input: bool,
    pub notice: bool,
    pub away: bool,
    pub model_error: bool,
    pub queue: bool,
    pub settings: bool,
    pub launcher: bool,
    pub sessions: bool,
    pub artifacts: bool,
    pub tape: bool,
    pub catalog: bool,
    pub catalog_choice: bool,
    pub keysheet: bool,
    pub picker: bool,
    pub menu: bool,
    pub menu_edit: bool,
    pub bar_panel: bool,
}

/// The open layers, bottom to top: Esc closes the last one.
pub(crate) fn stack(o: &Open) -> Vec<Layer> {
    [
        (o.expanded, Layer::Expanded),
        (o.voice, Layer::Voice),
        (o.input, Layer::Input),
        (o.notice, Layer::Notice),
        (o.away, Layer::Away),
        (o.model_error, Layer::ModelError),
        (o.queue, Layer::Queue),
        (o.settings, Layer::Settings),
        (o.launcher, Layer::Launcher),
        (o.sessions, Layer::Sessions),
        (o.artifacts, Layer::Artifacts),
        (o.tape, Layer::Tape),
        (o.catalog, Layer::Catalog),
        (o.catalog_choice && o.catalog, Layer::CatalogChoice),
        (o.keysheet, Layer::Keysheet),
        (o.picker, Layer::Picker),
        (o.menu, Layer::Menu),
        (o.menu_edit && o.menu, Layer::MenuEdit),
        (o.bar_panel, Layer::BarPanel),
    ]
    .into_iter()
    .filter_map(|(on, l)| on.then_some(l))
    .collect()
}

/// What keeps Esc where it is (none of the stack's business).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Hold {
    /// A permission ask waits: Esc denies it only from the shell's own keyboard, never from an app.
    pub permission: bool,
    pub dictating: bool,
    pub onboarding: bool,
    /// The window switcher runs in its own submap.
    pub switcher: bool,
    /// The workspace list (overview.rs) runs in its own submap, `os-wslist`.
    pub overview: bool,
}

impl Hold {
    fn any(&self) -> bool {
        self.permission || self.dictating || self.onboarding || self.switcher || self.overview
    }

    /// Another submap is Hyprland's now.
    fn own_submap(&self) -> bool {
        self.switcher || self.overview
    }
}

/// Whether Hyprland should be in the `os-esc` submap.
pub(crate) fn wants_submap(stack: &[Layer], hold: Hold) -> bool {
    !stack.is_empty() && !hold.any()
}

/// The dispatch that enters (or leaves) the submap.
pub(crate) fn submap_dispatch(on: bool) -> &'static str {
    if on {
        "hl.dsp.submap(\"os-esc\")"
    } else {
        "hl.dsp.submap(\"reset\")"
    }
}

impl Shell {
    /// What is open now.
    pub(crate) fn open_layers(&self, cx: &Context<Self>) -> Open {
        let top = self.island.top();
        let bar_panel = self
            .bar
            .as_ref()
            .and_then(|b| b.read(cx).open_module())
            // A workspace's peek grows on hover and goes with the pointer: not something Esc closes.
            .is_some_and(|m| !matches!(m, crate::topbar::Module::Peek(_)));
        Open {
            expanded: self.desk.expanded.as_ref().is_some_and(|e| !e.closing),
            voice: self.island.voice.up(),
            input: self.desk.typing,
            notice: self.notice_review_open(),
            away: top == Some(Top::Away) && self.away.card.is_some(),
            model_error: top == Some(Top::ModelError) && self.model_err.open.is_some(),
            queue: self.island.queue.open,
            settings: self.settings_open,
            launcher: self.island.launcher.open,
            sessions: self.island.sessions.open,
            artifacts: self.artifacts.open,
            tape: self.island.tape.open,
            catalog: self.island.catalog.open,
            catalog_choice: self.island.catalog.choice.is_some(),
            keysheet: self.island.keysheet.open,
            picker: self.desk.typing && !self.picks().is_empty(),
            menu: self.desk.menu.is_some(),
            menu_edit: self.desk.menu.as_ref().is_some_and(|m| m.edit.is_some()),
            bar_panel,
        }
    }

    fn esc_hold(&self) -> Hold {
        Hold {
            permission: self.permission.is_some(),
            dictating: self.dictation.phase != crate::dictation::Phase::Idle,
            onboarding: self.onboard_has_keys(),
            switcher: self.island.switcher.open,
            overview: self.overview.open,
        }
    }

    /// Esc: closes the top layer. False when nothing was open.
    pub(crate) fn escape_top(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(top) = stack(&self.open_layers(cx)).pop() else { return false };
        log::debug!("[escape] {top:?}");
        match top {
            Layer::BarPanel => self.close_bar_panel(cx),
            Layer::MenuEdit => {
                self.menu_edit_key("escape", None, &gpui::Modifiers::default(), cx);
            }
            Layer::Menu => self.desk.menu = None,
            Layer::Picker => self.picker.dismissed = true,
            Layer::Keysheet => self.keysheet_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Catalog | Layer::CatalogChoice => self.catalog_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Tape => self.tape_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Artifacts => self.artifacts_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Sessions => self.sessions_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Launcher => self.launcher_key("escape", None, &gpui::Modifiers::default(), cx),
            Layer::Settings => {
                self.settings_open = false;
                self.settings_filter.clear();
            }
            Layer::Queue => {
                self.queue_key(crate::queue::QKey::Close);
            }
            Layer::ModelError => {
                self.model_error_key("escape");
            }
            Layer::Away => {
                self.away_key("escape");
            }
            Layer::Notice => self.close_notice_review(),
            Layer::Input => self.close_input(),
            Layer::Voice => {
                self.dismiss_voice();
                self.caption = None;
            }
            Layer::Expanded => self.close_tile(),
        }
        true
    }

    /// `/escape` (Esc in the `os-esc` submap, os-ctl escape): the top layer closes. While a permission
    /// ask, dictation or setup holds the key, the shell is not in the submap; a late press does nothing.
    pub(crate) fn escape_command(&mut self, cx: &mut Context<Self>) {
        if self.esc_hold().any() {
            return;
        }
        self.escape_top(cx);
        cx.notify();
    }

    /// Puts Hyprland in the `os-esc` submap while something is open, and back when nothing is (only on a
    /// change; off the UI thread). Only with layer-shell surfaces (the single dev window has the keyboard).
    pub(crate) fn sync_escape(&mut self, cx: &Context<Self>) {
        if self.dock_window.is_none() {
            return;
        }
        let hold = self.esc_hold();
        // The switcher's or the workspace list's submap is Hyprland's now: after it, the state is not
        // known (it resets to the global map), so the next look sends what it wants.
        if hold.own_submap() {
            self.esc_submap = None;
            return;
        }
        let want = wants_submap(&stack(&self.open_layers(cx)), hold);
        if self.esc_submap == Some(want) {
            return;
        }
        self.esc_submap = Some(want);
        let d = submap_dispatch(want);
        std::thread::spawn(move || {
            if crate::hyprws::request(&format!("dispatch {d}")).map(|r| r.trim() == "ok") != Some(true) {
                log::warn!("[escape] {d} failed");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_pops_the_innermost_layer() {
        // The artifacts dropdown over the conversation panel: the dropdown goes first.
        let o = Open { voice: true, artifacts: true, ..Open::default() };
        assert_eq!(stack(&o).last(), Some(&Layer::Artifacts));
        // A bar dropdown over everything the dock shows.
        let o = Open { voice: true, input: true, picker: true, settings: true, bar_panel: true, ..Open::default() };
        assert_eq!(stack(&o), vec![Layer::Voice, Layer::Input, Layer::Settings, Layer::Picker, Layer::BarPanel]);
        // The picker before the input it belongs to, the input before the panel it stands on.
        let o = Open { voice: true, input: true, picker: true, ..Open::default() };
        let mut s = stack(&o);
        assert_eq!(s.pop(), Some(Layer::Picker));
        assert_eq!(s.pop(), Some(Layer::Input));
        assert_eq!(s.pop(), Some(Layer::Voice));
        assert_eq!(s.pop(), None);
        // A row being renamed closes before its menu; an edit without a menu is nothing.
        let o = Open { menu: true, menu_edit: true, settings: true, ..Open::default() };
        assert_eq!(stack(&o), vec![Layer::Settings, Layer::Menu, Layer::MenuEdit]);
        assert!(stack(&Open { menu_edit: true, ..Open::default() }).is_empty());
        // The catalog's choice step closes before the catalog; a step without the catalog is nothing.
        let o = Open { catalog: true, catalog_choice: true, ..Open::default() };
        assert_eq!(stack(&o), vec![Layer::Catalog, Layer::CatalogChoice]);
        assert!(stack(&Open { catalog_choice: true, ..Open::default() }).is_empty());
        // A proposal's review popped up while typing: Esc closes the card first, then the input.
        let o = Open { voice: true, input: true, notice: true, ..Open::default() };
        assert_eq!(stack(&o), vec![Layer::Voice, Layer::Input, Layer::Notice]);
        // The focus view is the bottom of everything.
        let o = Open { expanded: true, queue: true, ..Open::default() };
        assert_eq!(stack(&o), vec![Layer::Expanded, Layer::Queue]);
        assert!(stack(&Open::default()).is_empty());
    }

    #[test]
    fn the_submap_is_on_only_while_something_is_open_and_nothing_holds_the_key() {
        let open = [Layer::Settings];
        assert!(wants_submap(&open, Hold::default()));
        assert!(!wants_submap(&[], Hold::default()));
        for hold in [
            Hold { permission: true, ..Hold::default() },
            Hold { dictating: true, ..Hold::default() },
            Hold { onboarding: true, ..Hold::default() },
            Hold { switcher: true, ..Hold::default() },
            Hold { overview: true, ..Hold::default() },
        ] {
            assert!(!wants_submap(&open, hold), "{hold:?}");
        }
        assert_eq!(submap_dispatch(true), "hl.dsp.submap(\"os-esc\")");
        assert_eq!(submap_dispatch(false), "hl.dsp.submap(\"reset\")");
    }

    #[test]
    fn the_submap_and_the_verb_exist_in_the_config() {
        let binds = include_str!("../../../image/rootfs/etc/os/hypr/binds.lua");
        assert!(binds.contains("hl.define_submap(\"os-esc\""));
        assert!(binds.contains("OSCTL .. \" escape\""));
        let ctl = include_str!("../../../image/rootfs/usr/bin/os-ctl");
        assert!(ctl.contains("escape) send \"/escape\""));
    }
}
