//! The OS event inbox and the slash commands. Every line written to the inbox file (by os-ctl,
//! os-mcp or scripts) runs: a slash command, or else a message for the agent. Slash commands come only
//! from here and from menus; the composer sends everything as a message.
use crate::backdrop_client::Msg;
use crate::fx::Fx;
use crate::launcher::Mode;
use crate::{i18n, session_file, sfx, Shell};
use std::path::PathBuf;
use std::sync::OnceLock;

/// OS event inbox: every line written here becomes a message (or a slash command) for the shell.
fn inbox_file() -> &'static PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| session_file().with_file_name("inbox"))
}

/// Wakes the state loop when a line lands in the inbox (inotify; the shell's own emptying wakes it once
/// more, to an empty file). False when no watch could be set.
pub(crate) fn watch() -> bool {
    os_ui::fswatch::spawn(vec![inbox_file().clone()], crate::wake::poke).is_ok()
}

impl Shell {
    /// Reads and empties the inbox under its lock, so a line appended meanwhile is never lost (writers
    /// append under the same lock). Called on every tick, and a write to the inbox wakes the loop at once
    /// (`watch`): hardware keys and the window switcher go through here, so an empty inbox costs one
    /// stat. Returns true when it ran anything.
    /// Lines starting with `[OS`, `/ws` or `/forget` are ordinary text here: OS prompts never come
    /// through the inbox (docs/workspaces.md 7.1).
    pub(crate) fn poll_inbox(&mut self) -> bool {
        use std::io::Read;
        if std::fs::metadata(inbox_file()).map_or(true, |m| m.len() == 0) {
            return false;
        }
        let Ok(mut file) = std::fs::OpenOptions::new().read(true).write(true).open(inbox_file()) else { return false };
        if file.lock().is_err() {
            return false;
        }
        let mut text = String::new();
        let _ = file.read_to_string(&mut text);
        let _ = file.set_len(0);
        let _ = file.unlock();
        let mut ran = false;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            // Every Alt press and release comes through here (`/dock alt`): not worth a log line each.
            if !line.starts_with("/dock alt ") {
                log::info!("[inbox] {line}");
            }
            self.command_or_prompt(line.to_string());
            ran = true;
        }
        ran
    }

    /// Handles slash commands; anything else is queued as a user message.
    pub(crate) fn command_or_prompt(&mut self, text: String) {
        // First-run setup's tour waits for some of these (the compositor's binds send them).
        if let Some(seen) = crate::onboard::seen_command(&text) {
            self.onboard_seen(seen);
        }
        match text.as_str() {
            // "/onboarding": first-run setup again (Settings > About, os-ctl onboarding).
            "/onboarding" => self.restart_onboarding(),
            "/new" | "/clear" => {
                // A turn that runs is cancelled; the new session's output is never mixed with it.
                self.abandon_turn();
                self.messages.clear();
                let _ = std::fs::remove_file(session_file());
                self.show_caption(i18n::t("new_session"), i18n::t("new_session_text"), false, 4.0);
                self.new_session();
            }
            "/connect" => {
                self.agent = None;
                self.pending.clear();
                self.permission = None;
                self.asks_waiting.clear();
                self.turn_broke();
                self.reset_approvals();
                self.connect();
            }
            // Forget the approvals given with S / A for this agent session (os-settings sends it).
            "/approvals-reset" => {
                self.reset_approvals();
                self.show_caption(i18n::t("approvals_reset"), "", false, 2.0);
            }
            // "/effort": the agent's thinking effort, one step round (Shift+Tab, the orb menu).
            "/effort" => self.cycle_effort(),
            "/heartbeat" => self.beat(true),
            "/newday" => {
                self.new_day = true;
                self.beat(true);
            }
            "/settings" => {
                self.settings_open = !self.settings_open;
                self.settings_filter.clear();
            }
            "/prompt" => self.open_input(),
            // "/escape": Esc while the shell holds Hyprland's os-esc submap (escape.rs): the innermost
            // open thing closes, whichever window has the keyboard.
            "/escape" => self.escape_pending = true,
            // "/eyerest skip": os-ctl eyerest skip ends the break at once (eyerest.rs).
            "/eyerest skip" => self.eyerest.request_skip(),
            // "/osd <what> [value] [muted]": a hardware key changed something (os-ctl volume, mic,
            // brightness, media): the OSD shows it on the Island.
            _ if text.starts_with("/osd ") => self.osd(&text["/osd ".len()..]),
            // "/switch next|prev|commit|cancel|release": the window switcher (Alt+Tab).
            _ if text.starts_with("/switch ") => self.switch(text["/switch ".len()..].trim()),
            // "/drag start|end": a window drag (Super+drag); dropped on a workspace tab it moves there.
            // "/dock alt down|up": Alt went down or up anywhere (binds.lua's key event): while it is
            // held over the closed dock, its resize handles show (dockscale.rs).
            "/dock alt down" => self.dock_alt(true),
            "/dock alt up" => self.dock_alt(false),
            "/drag start" => self.bar_drag = Some(true),
            "/drag end" => self.bar_drag = Some(false),
            // "/keys": opens or closes the keyboard shortcuts (Super+/, Super+K).
            "/keys" => self.toggle_keysheet(),
            // "/tiles": opens or closes the tile catalog (Super+T, catalog.rs).
            "/tiles" => self.toggle_catalog(),
            // "/sessions": opens or closes the recent conversations (Super+Shift+A, sessions.rs).
            "/sessions" => self.toggle_sessions(),
            // "/timeline": opens or closes the Tape (Super+H, tape_ui.rs).
            "/timeline" => self.toggle_timeline(),
            // "/artifacts": opens or closes the artifacts panel (the orb's key, artifacts.rs);
            // "/artifacts-reload": os-mcp changed the scrolls; "/scroll <id>": opens one (artifact_show).
            "/artifacts" => self.toggle_artifacts(),
            "/artifacts-reload" => self.reload_artifacts(),
            _ if text.starts_with("/scroll ") => self.show_scroll(text["/scroll ".len()..].trim()),
            _ if text.starts_with("/timeline ") => self.open_timeline(text["/timeline ".len()..].trim()),
            // "/scrub back|forward|restore|cancel": the desktop time scrubber (Super+Alt+` held, scrub.rs).
            _ if text.starts_with("/scrub ") => self.scrub_command(text["/scrub ".len()..].trim()),
            // "/gravity": turns the Gravity rail on or off (Super+G, rail.rs).
            "/gravity" => self.toggle_gravity(),
            // "/overview": opens or closes the workspace overview (Super+`, overview.rs).
            "/overview" => self.overview.request(),
            // "/overview list | go N | key K | close": the workspace list (Alt+W and its os-wslist submap).
            _ if text.starts_with("/overview ") => self.overview_command(text["/overview ".len()..].trim()),
            // "/power": opens or closes the top bar's power menu (Super+Escape).
            "/power" => self.open_bar_module(crate::topbar::Module::Power),
            // "/launcher [clipboard|emoji]": opens the launcher in a mode or closes it (the catalog key,
            // Super+Space, Super+Ctrl+V and Super+. via os-ctl).
            "/launcher" => self.toggle_launcher(Mode::Apps),
            _ if text.starts_with("/launcher ") => match Mode::parse(text["/launcher ".len()..].trim()) {
                Some(mode) => self.toggle_launcher(mode),
                None => log::warn!("[inbox] unknown launcher mode: {text}"),
            },
            // "/captured <path>": os-ctl saved a screenshot or a recording (the toast shows it).
            _ if text.starts_with("/captured ") => self.captured(&text["/captured ".len()..]),
            // "/rec": os-ctl started or stopped a screen recording (the top bar shows it).
            "/rec" => self.recording_changed(),
            // "/capture <shot|rec|ask> <region|window|full>": the picker, or a take at once (grab.rs).
            _ if text.starts_with("/capture ") => self.capture_command(&text["/capture ".len()..]),
            // "/capture-error <reason>": a capture failed (os-ctl); the caption says why.
            _ if text.starts_with("/capture-error ") => self.capture_error(&text["/capture-error ".len()..]),
            // "/open <tile-id>": opens a tile in the detail view (for scripts and the agent).
            _ if text.starts_with("/open ") => {
                let id = text["/open ".len()..].trim().to_string();
                if !self.open_tile(&id) {
                    log::info!("[open] {id}: nothing more to show, not expanded");
                }
            }
            // "/close": closes the focus view and any open menu (for scripts and the agent).
            "/close" => {
                self.close_tile();
                self.desk.menu = None;
            }
            // "/refer <tile-id>": attaches a tile to the next message (same as right click > refer in chat).
            _ if text.starts_with("/refer ") => {
                let id = text["/refer ".len()..].trim().to_string();
                if self.canvas.views.contains_key(&id) {
                    self.refer(&id);
                }
            }
            // "/attach <absolute path>": attaches a file or folder to the next message and opens the input
            // (other apps use it, e.g. the Files context menu).
            _ if text.starts_with("/attach ") => {
                let path = PathBuf::from(text["/attach ".len()..].trim());
                if path.is_absolute() {
                    self.attach(path);
                } else {
                    log::warn!("[inbox] /attach needs an absolute path: {}", path.display());
                }
            }
            // "/menu <tile-id>" or "/menu desktop": opens a context menu (scripts, tests, accessibility).
            _ if text.starts_with("/menu ") => {
                let target = text["/menu ".len()..].trim().to_string();
                if target == "desktop" {
                    self.desktop_menu(400.0, 300.0);
                } else if let Some((x, y)) = self.desk.tile_center(&target) {
                    self.tile_menu(&target, x, y);
                }
            }
            "/edit" => self.toggle_edit(),
            // "/notify <text>": a notification for the user (os-mcp notify).
            _ if text.starts_with("/notify ") => self.agent_notice(&text["/notify ".len()..]),
            // "/notify-dnd on|off|toggle", "/notify-clear", "/notify-digest": the notification center
            // (os-settings, scripts); the digest sends what was held to the agent.
            _ if text.starts_with("/notify-dnd") => self.dnd_command(&text["/notify-dnd".len()..]),
            "/notify-clear" => self.notes_clear(),
            // "/focus <minutes> [intent]|stop|+<minutes>" or "/focus {json}" (os-mcp focus_start / focus_stop):
            // a focus session (focus.rs).
            "/focus" => self.focus_command(""),
            _ if text.starts_with("/focus ") => self.focus_command(&text["/focus ".len()..]),
            "/notify-digest" => self.notes_digest(),
            // "/retry": the last prompt again after the provider refused it; "/agent-models": the bar's
            // model list (the offline chips, offline.rs).
            "/retry" => self.retry(),
            "/agent-models" => self.open_model_list(),
            // "/bell": opens or closes the notification center; "/ledger": the agent dropdown's TODAY tab.
            "/bell" => self.open_bar_module(crate::topbar::Module::Bell),
            // "/queue": opens or closes the Queue above the dock (queue.rs).
            "/queue" => self.toggle_queue(),
            // "/calendar", "/media": the clock's calendar and the media player's dropdown.
            "/calendar" => self.open_bar_module(crate::topbar::Module::Calendar),
            "/media" => self.open_bar_module(crate::topbar::Module::Media),
            "/ledger" => self.bar_agent = Some(crate::topbar::AgentView::Ledger),
            // "/choices <json>": choice chips offered by the agent (os-mcp offer_choices) in the Island.
            _ if text.starts_with("/choices ") => self.offer_choices(text["/choices ".len()..].trim()),
            // "/suggest <json>": one suggestion of the agent's for the Queue's DECIDE lane (os-mcp suggest).
            _ if text.starts_with("/suggest ") => match serde_json::from_str::<serde_json::Value>(text["/suggest ".len()..].trim()) {
                Ok(v) => {
                    if let Some(s) = crate::queue::Suggestion::parse(&v) {
                        self.island.queue.suggest(s);
                        // A decision waits in the Queue: the dock takes the attention cue (cue.rs).
                        self.cue(crate::cue::Target::slot(crate::island::Slot::Dock), crate::cue::Cue::Attention);
                    }
                }
                Err(e) => log::warn!("[inbox] /suggest: {e}"),
            },
            // "/update-offer <json>": a ready OS release for the Queue's DECIDE lane, "Update now" or "Later"
            // (os-update auto-check, os-update queue.rs); "/update-clear": it was installed or staged.
            _ if text.starts_with("/update-offer ") => match serde_json::from_str::<serde_json::Value>(text["/update-offer ".len()..].trim()) {
                Ok(v) => match crate::queue::UpdateOffer::parse(&v) {
                    Some(o) => self.island.queue.update = Some(o),
                    None => log::warn!("[inbox] /update-offer: no valid version"),
                },
                Err(e) => log::warn!("[inbox] /update-offer: {e}"),
            },
            "/update-clear" => self.island.queue.update = None,
            // "/whisper <text>" or "/whisper <json with text, prompt>": a one-line suggestion in the Island
            // (Tab sends it to the agent, Esc dismisses, it hides by itself after 20 s).
            _ if text.starts_with("/whisper ") => self.whisper(&text["/whisper ".len()..]),
            // "/activity <json>": start, update, end or expand a Live Activity in the Island (os-ctl
            // activity, os-mcp activity, the automations' activity action; activity.rs).
            _ if text.starts_with("/activity ") => self.activity_command(text["/activity ".len()..].trim()),
            // "/light <json>": {preset, intensity, ttl_s} for the light field (os-mcp set_light).
            _ if text.starts_with("/light ") => match serde_json::from_str(text["/light ".len()..].trim()) {
                Ok(args) => self.backdrop.send(Msg::Light(args)),
                Err(e) => log::warn!("[inbox] /light: {e}"),
            },
            // "/present <id> [n]": opens a deck on the stage, optionally at slide n (1-based).
            _ if text.starts_with("/present ") => {
                let mut args = text["/present ".len()..].split_whitespace();
                if let Some(id) = args.next() {
                    let slide = args.next().and_then(|n| n.parse::<usize>().ok()).map(|n| n.saturating_sub(1));
                    self.present.open(id, slide);
                }
            }
            "/present-next" => {
                self.present.next();
                self.fx(Fx::Slide, None);
            }
            "/present-prev" => {
                self.present.prev();
                self.fx(Fx::Slide, None);
            }
            "/present-stop" => self.present.stop(),
            // "/sound preview" | "/sound <cue>": auditions through the shell at the current level (os-ctl sound).
            _ if text.starts_with("/sound ") => sfx::command(text["/sound ".len()..].trim()),
            // "/reminders-reload": os-mcp changed the reminder list.
            "/reminders-reload" => self.reminders_reload(),
            // "/away idle <secs>|resume|lock|unlock|show [min]": hypridle's ambient listener and os-lock (os-ctl
            // away): the ambient face, the away card and the lock-screen state (away.rs, ambient.rs).
            _ if text.starts_with("/away ") => self.away_command(&text["/away ".len()..]),
            // "/rules-event idle|resume" (hypridle via os-ctl rules), "/rule-run <id>" (Settings' RUN NOW).
            _ if text.starts_with("/rules-event ") || text.starts_with("/rule-run ") => self.rules_command(&text),
            // "/tile-import <path>" (os-ctl tile import, a .tile opened from Files) asks first once
            // "/tile-planned" wakes the shell for the plan; the Island's IMPORT chip confirms and CANCEL
            // drops it; "/tile-done <json>" reports an export or import (portable.rs).
            _ if text.starts_with("/tile-import ") || text.starts_with("/tile-import-confirm ") || text.starts_with("/tile-done ") => self.tile_command(&text),
            "/tile-planned" | "/tile-import-cancel" => self.tile_command(&text),
            _ => self.user_prompt(text),
        }
    }
}
