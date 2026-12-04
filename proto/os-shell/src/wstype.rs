//! A workspace's type (the definition's top-level `type`, os-workspaces defs.rs `WsType`): a tile board
//! like Home, or an app workspace whose apps open on entry over an empty desktop. The shell reads it from
//! defs.json and decides here whether the desktop layer shows tiles at all; the workspace menu
//! (wsmenu.rs), the cartridge card (bar/wstabs.rs) and onboarding name it with the same words and icons.
//! The type changes only the key (`os-ws set NAME type tiles|apps`): the tiles of an app workspace are
//! kept, hidden, and show again when it turns back into a tile board.
use crate::workspaces::WsDef;
use crate::{i18n, Shell};
use os_ui::icons::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WsType {
    /// The desktop is a tile board; windows open on top.
    #[default]
    Tiles,
    /// Its apps open on entry and tile into the layout; the desktop is only the backdrop.
    Apps,
}

pub const ALL: [WsType; 2] = [WsType::Tiles, WsType::Apps];

impl WsType {
    /// The value `os-ws set NAME type` takes.
    pub fn key(self) -> &'static str {
        match self {
            WsType::Tiles => "tiles",
            WsType::Apps => "apps",
        }
    }

    pub fn parse(s: &str) -> Option<WsType> {
        ALL.into_iter().find(|t| t.key() == s)
    }

    /// The type of a defs.json entry without `type` (written before the key): an agent that adds no
    /// tiles plus apps to open is an app workspace (os-workspaces derives it the same way).
    pub fn derive(policy: &str, has_apps: bool) -> WsType {
        if policy == "none" && has_apps {
            WsType::Apps
        } else {
            WsType::Tiles
        }
    }

    /// Its name in menus and rows ("Tiles", "Apps").
    pub fn name(self) -> &'static str {
        i18n::t(match self {
            WsType::Tiles => "wst_tiles",
            WsType::Apps => "wst_apps",
        })
    }

    /// Its short label on the cartridge card (TILES / APPS).
    pub fn tag(self) -> &'static str {
        i18n::t(match self {
            WsType::Tiles => "wst_tag_tiles",
            WsType::Apps => "wst_tag_apps",
        })
    }

    pub fn icon(self) -> Icon {
        match self {
            WsType::Tiles => Icon::Grid,
            WsType::Apps => Icon::AppWindow,
        }
    }

    /// The other type (a toggle).
    pub fn other(self) -> WsType {
        match self {
            WsType::Tiles => WsType::Apps,
            WsType::Apps => WsType::Tiles,
        }
    }
}

/// Whether the desktop layer shows tiles on workspace `def` (None: a plain workspace, the global
/// desktop, shows them). An app workspace shows none: not the agent's, not the global ones, not its own.
pub fn shows_tiles(def: Option<&WsDef>) -> bool {
    def.map_or(true, |d| d.kind == WsType::Tiles)
}

impl Shell {
    /// The active workspace shows tiles on the desktop (false on an app workspace: only the backdrop).
    pub(crate) fn ws_shows_tiles(&self) -> bool {
        shows_tiles(self.ws.current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs() -> Vec<WsDef> {
        crate::workspaces::parse_defs(&serde_json::json!({ "workspaces": [
            { "name": "work", "index": 1, "type": "tiles", "apps": ["os-term"], "tiles": { "policy": "agent" } },
            { "name": "focus", "index": 2, "type": "apps", "apps": ["os-term"], "tiles": { "policy": "none" } },
            // A defs.json from before the key: derived.
            { "name": "old", "index": 3, "apps": ["os-term"], "tiles": { "policy": "none" } },
            { "name": "bare", "index": 4, "tiles": { "policy": "none" } },
            // Written by hand as apps, yet its policy is agent: the type decides.
            { "name": "mixed", "index": 5, "type": "apps", "tiles": { "policy": "agent", "show_global": true } }
        ] }))
    }

    #[test]
    fn the_type_is_read_or_derived() {
        let d = defs();
        let kinds: Vec<WsType> = d.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [WsType::Tiles, WsType::Apps, WsType::Apps, WsType::Tiles, WsType::Apps]);
        assert_eq!(WsType::parse("apps"), Some(WsType::Apps));
        assert_eq!(WsType::parse("board"), None);
        assert_eq!(WsType::Tiles.other(), WsType::Apps);
    }

    #[test]
    fn only_a_tile_board_shows_tiles() {
        let d = defs();
        assert!(shows_tiles(None), "a plain workspace: the global desktop");
        assert!(shows_tiles(Some(&d[0])) && shows_tiles(Some(&d[3])));
        assert!(!shows_tiles(Some(&d[1])) && !shows_tiles(Some(&d[2])));
        assert!(!shows_tiles(Some(&d[4])), "show_global does not bring tiles onto an app workspace");
    }

    #[test]
    fn an_app_workspace_hides_its_tiles_without_dropping_them() {
        let mut d = defs();
        let order: Vec<String> = ["ws-focus-a", "global", "ws-work-b"].iter().map(|s| s.to_string()).collect();
        let owner = |id: &str| crate::workspaces::owner(id, None, &defs()).map(String::from);
        d[1].pinned = vec!["global".into()];
        assert!(crate::workspaces::visible(&order, owner, Some(2), &d).is_empty(), "nothing on the desktop of an app workspace");
        // Back to a tile board: its own tile and its pinned one show again.
        d[1].kind = WsType::Tiles;
        let shown: Vec<&String> = crate::workspaces::visible(&order, owner, Some(2), &d);
        assert_eq!(shown, vec![&order[0], &order[1]]);
    }
}
