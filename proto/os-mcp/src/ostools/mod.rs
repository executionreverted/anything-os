//! OS tools (§8.7). Which ones ask the user first is set in /etc/os/opencode.json (the `os_*` permission
//! keys): see_screen, clipboard_read, save_anywhere, window_close, theme_reset, suspend, open_any and
//! shortcut_set ask. The calendar tools (calendar.rs) ask nothing more, like remind and day_note.
pub(crate) mod cmd;
mod calendar;
mod daynotes;
mod files;
mod reminders;
mod screen;
mod shell;
mod shortcuts;
mod system;
mod windows;

use crate::registry::Tool;

pub const GROUPS: &[&[Tool]] = &[shell::TOOLS, reminders::TOOLS, calendar::TOOLS, daynotes::TOOLS, windows::TOOLS, screen::TOOLS, files::TOOLS, system::TOOLS, shortcuts::TOOLS];
