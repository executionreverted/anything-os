//! The plate ring's names: the one list for the whole system. os-ui's `style::Plate` follows it; the
//! crates that do not link gpui (os-mcp, os-workspaces, os-wsfiles) include this file by path. Blue (the
//! agent's accent) and orange (the action's) come last, so a hue picked in ring order meets them last.
//! Red is never a plate: it stays the alarm.

/// The plate hues, in ring order.
pub const PLATES: [&str; 8] = ["yellow", "sky", "mint", "pink", "lilac", "stone", "blue", "orange"];

/// Plated tiles one scene (the global desktop or one workspace) may hold.
#[allow(dead_code)]
pub const MAX_PLATES: usize = 2;
