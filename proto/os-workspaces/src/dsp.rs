//! Dispatch strings (docs/workspaces.md section 5.4). The daemon never puts free text into a Lua
//! expression: every builder here accepts only workspace ids 1-9, window addresses, short tokens and the
//! absolute path of the os-ws binary, and refuses anything else.

pub fn ws_id_ok(id: i64) -> bool {
    (1..=9).contains(&id)
}

/// `^[A-Za-z0-9_.:-]{1,64}$` (app ids, workspace names).
pub fn token_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

/// `^0x[0-9a-f]{1,16}$`.
pub fn addr_ok(s: &str) -> bool {
    let Some(h) = s.strip_prefix("0x") else { return false };
    !h.is_empty() && h.len() <= 16 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Absolute path made of `[A-Za-z0-9_./-]`, no `..`.
pub fn exe_ok(s: &str) -> bool {
    s.starts_with('/')
        && s.len() <= 200
        && !s.contains("..")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b))
}

/// `hl.dsp.exec_cmd("<exe> spawn <ws> <app>", { workspace = "<id> silent"[, no_initial_focus = true] })`.
pub fn exec_spawn(exe: &str, ws_name: &str, app: &str, ws_id: i64, no_focus: bool) -> Result<String, String> {
    if !exe_ok(exe) || !token_ok(ws_name) || !token_ok(app) || !ws_id_ok(ws_id) {
        return Err("dispatch refused: invalid token".into());
    }
    let nf = if no_focus { ", no_initial_focus = true" } else { "" };
    Ok(format!("hl.dsp.exec_cmd(\"{exe} spawn {ws_name} {app}\", {{ workspace = \"{ws_id} silent\"{nf} }})"))
}

/// `hl.dsp.window.close({ window = "address:<addr>" })`.
pub fn close(addr: &str) -> Result<String, String> {
    if !addr_ok(addr) {
        return Err("dispatch refused: invalid address".into());
    }
    Ok(format!("hl.dsp.window.close({{ window = \"address:{addr}\" }})"))
}

/// `hl.dsp.window.move({ window = "address:<addr>", workspace = N, follow = false })`.
pub fn move_to(addr: &str, ws_id: i64) -> Result<String, String> {
    if !addr_ok(addr) || !ws_id_ok(ws_id) {
        return Err("dispatch refused: invalid address or workspace".into());
    }
    Ok(format!("hl.dsp.window.move({{ window = \"address:{addr}\", workspace = {ws_id}, follow = false }})"))
}

/// A spare workspace id a renumbering passes windows through (above the intent workspaces' 1-9).
pub fn spare_id_ok(id: i64) -> bool {
    (10..=99).contains(&id)
}

/// `move_to` for a renumbering: the target may also be a spare id (`spare_id_ok`).
pub fn move_via(addr: &str, ws_id: i64) -> Result<String, String> {
    if !addr_ok(addr) || !(ws_id_ok(ws_id) || spare_id_ok(ws_id)) {
        return Err("dispatch refused: invalid address or workspace".into());
    }
    Ok(format!("hl.dsp.window.move({{ window = \"address:{addr}\", workspace = {ws_id}, follow = false }})"))
}

/// `hl.dsp.focus({ workspace = N })`.
pub fn focus(ws_id: i64) -> Result<String, String> {
    if !ws_id_ok(ws_id) {
        return Err("dispatch refused: invalid workspace".into());
    }
    Ok(format!("hl.dsp.focus({{ workspace = {ws_id} }})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVIL: &[&str] = &[
        "a\"b",
        "a\\b",
        "a]]b",
        "x\")..hl.exec_cmd(\"touch /tmp/pwn\")--",
        "a\nb",
        "a--b c",
        "a b",
        "",
        "ü",
        "a)..b",
    ];

    #[test]
    fn refuses_evil_names_and_apps() {
        for e in EVIL {
            assert!(exec_spawn("/usr/local/bin/os-ws", e, "os-term", 1, false).is_err(), "ws {e:?}");
            assert!(exec_spawn("/usr/local/bin/os-ws", "work", e, 1, false).is_err(), "app {e:?}");
        }
        assert!(exec_spawn("/usr/local/bin/os-ws\" x", "work", "os-term", 1, false).is_err());
        assert!(exec_spawn("/tmp/../x", "work", "os-term", 1, false).is_err());
        assert!(exec_spawn("/usr/local/bin/os-ws", "work", "os-term", 0, false).is_err());
        assert!(exec_spawn("/usr/local/bin/os-ws", "work", "os-term", 10, false).is_err());
        for a in ["0x", "0xZZ", "0x12345678901234567", "12ab", "0x12\")", "0x1 2"] {
            assert!(close(a).is_err(), "addr {a:?}");
        }
    }

    #[test]
    fn produces_exactly_one_dispatch() {
        let s = exec_spawn("/usr/local/bin/os-ws", "work", "os-term", 1, true).unwrap();
        assert_eq!(s.matches("hl.dsp.").count(), 1);
        assert_eq!(
            s,
            "hl.dsp.exec_cmd(\"/usr/local/bin/os-ws spawn work os-term\", { workspace = \"1 silent\", no_initial_focus = true })"
        );
        let c = close("0x55d0c8a1b2c0").unwrap();
        assert_eq!(c.matches("hl.dsp.").count(), 1);
        assert_eq!(s.matches('"').count(), 4);
    }

    #[test]
    fn a_renumbering_moves_through_spare_ids_only() {
        assert!(move_to("0x1a", 91).is_err(), "the plain move stays 1-9");
        assert_eq!(move_via("0x1a", 91).unwrap(), "hl.dsp.window.move({ window = \"address:0x1a\", workspace = 91, follow = false })");
        assert!(move_via("0x1a", 4).is_ok());
        for bad in [0, 100, -1] {
            assert!(move_via("0x1a", bad).is_err(), "{bad}");
        }
        assert!(move_via("0x1\")", 91).is_err());
        assert_eq!(focus(4).unwrap(), "hl.dsp.focus({ workspace = 4 })");
        assert!(focus(91).is_err());
    }
}
