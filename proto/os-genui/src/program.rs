//! A tile's program: what it does over time and from the keyboard, without the agent.
//!
//!   "every": {"ms": 150, "do": [{"set": {"t": "=state.t + 1"}}], "while": "=!state.over"}
//!   "keys":  {"left": {"set": {"dir": "left"}}, "space": [{"toggle": "paused"}], "r": true}
//!   "logic": "function tick(s, dt) ... return s end  function key(s, k) ... return s end"
//!
//! `every` ticks at most at 15 per second (`ms` >= 67), only while the tile is on screen and focused or
//! open; its `do` may only change the state (set, toggle, append, remove, clear), and `while` (an
//! expression) pauses it. With `logic` that defines tick, each tick calls `tick(state, dt)` after `do`.
//! `keys` routes the named keys to the focused or open tile (never a key with Ctrl, Alt or Super, and
//! never Escape): a key's operations run like a Button's (bridges included), `true` or a name in a list
//! sends it to logic's `key(state, k)` only. Key names: up down left right space enter backspace tab,
//! a-z, 0-9.
//!
//! This module has no GPUI dependency: os-mcp includes it (`#[path]`) to check a tile when it is rendered.
use super::expr::{self, Expr};
use super::ops::{self, Op};
use serde_json::Value;

/// The fastest tick: 15 per second.
pub const TICK_MIN_MS: u64 = 67;
pub const TICK_MAX_MS: u64 = 60_000;
/// Keys one tile may bind.
pub const KEYS_MAX: usize = 24;
/// Named keys (letters and digits are named by themselves).
pub const NAMED: &[&str] = &["up", "down", "left", "right", "space", "enter", "backspace", "tab"];

#[derive(Clone, Debug, PartialEq)]
pub struct Every {
    pub ms: u64,
    pub ops: Vec<Op>,
    pub when: Option<Expr>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub every: Option<Every>,
    /// Bound keys: their operations (empty: logic's `key` only).
    pub keys: Vec<(String, Vec<Op>)>,
    pub logic: Option<String>,
}

impl Program {
    pub fn is_empty(&self) -> bool {
        self.every.is_none() && self.keys.is_empty() && self.logic.is_none()
    }

    pub fn binds(&self, key: &str) -> bool {
        self.keys.iter().any(|(k, _)| k == key)
    }

    /// May the tick run now (its `while` holds for this state)? A broken `while` stops it.
    pub fn ticking(&self, state: &Value, data: &Value, clock: ops::Clock) -> bool {
        match &self.every {
            None => false,
            Some(Every { when: None, .. }) => true,
            Some(Every { when: Some(e), .. }) => expr::eval(e, &expr::Env::new(state, data, clock.now, clock.today)).is_ok_and(|v| expr::truthy(&v)),
        }
    }
}

/// A key name as a tile binds it, from the keyboard's (gpui's) name. None for keys a tile never gets.
pub fn key_name(key: &str) -> Option<String> {
    let k = key.to_ascii_lowercase();
    let single = k.len() == 1 && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    (NAMED.contains(&k.as_str()) || single).then_some(k)
}

/// The tile a key goes to: the first of the running tiles (the focus view's first, then the focused
/// one) that binds it. A key pressed with Ctrl, Alt or Super (`modified`) never goes to a tile, nor does
/// a key no tile may bind. Returns the tile and the key's name.
pub fn route<'a>(running: &[(&'a str, &Program)], key: &str, modified: bool) -> Option<(&'a str, String)> {
    if modified {
        return None;
    }
    let name = key_name(key)?;
    running.iter().find(|(_, p)| p.binds(&name)).map(|(id, _)| (*id, name))
}

/// Whether the operation only changes the tile's state (what a tick may do).
fn state_only(op: &Op) -> bool {
    matches!(op, Op::Set(_) | Op::Toggle(_) | Op::Append(..) | Op::Remove(..) | Op::Clear(_))
}

/// Reads a view's `every`, `keys` and `logic`. The logic source is only taken here; os-logic checks it.
pub fn parse(view: &Value) -> Result<Program, String> {
    let mut p = Program::default();
    if let Some(e) = view.get("every").filter(|v| !v.is_null()) {
        let Some(m) = e.as_object() else { return Err("every: {\"ms\": 150, \"do\": [...], \"while\"?: \"=expr\"}".into()) };
        if let Some(extra) = m.keys().find(|k| !["ms", "do", "while"].contains(&k.as_str())) {
            return Err(format!("every does not take \"{extra}\" (ms, do, while)"));
        }
        let ms = m.get("ms").and_then(Value::as_f64).ok_or("every.ms: milliseconds between ticks (67 or more: at most 15 per second)")?;
        let ms = (ms.max(0.0) as u64).clamp(TICK_MIN_MS, TICK_MAX_MS);
        let ops = match m.get("do") {
            None | Some(Value::Null) => Vec::new(),
            Some(d) => ops::parse(d).map_err(|e| format!("every.{e}"))?,
        };
        if !ops.iter().all(state_only) {
            return Err("every.do changes the state only (set, toggle, append, remove, clear); bridges (notify, copy, run, ...) belong to a key".into());
        }
        let when = match m.get("while") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(expr::parse(s).map_err(|e| format!("every.while: {e}"))?),
            Some(other) => return Err(format!("every.while: an expression (\"=!state.over\"), got {other}")),
        };
        p.every = Some(Every { ms, ops, when });
    }
    if let Some(k) = view.get("keys").filter(|v| !v.is_null()) {
        let pairs: Vec<(String, Value)> = match k {
            Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Value::Array(a) => a.iter().map(|k| (k.as_str().unwrap_or_default().to_string(), Value::Bool(true))).collect(),
            _ => return Err("keys: {\"left\": ops, \"space\": true, ...} or [\"left\", \"right\"] (to logic)".into()),
        };
        if pairs.len() > KEYS_MAX {
            return Err(format!("keys: at most {KEYS_MAX}"));
        }
        for (name, v) in pairs {
            let Some(k) = key_name(&name).filter(|k| *k == name) else {
                return Err(format!("keys: \"{name}\" is not a key a tile may bind ({}, a-z, 0-9; never Escape or a modifier)", NAMED.join(" ")));
            };
            let ops = match v {
                Value::Bool(true) => Vec::new(),
                other => ops::parse(&other).map_err(|e| format!("keys.{k}.{e}"))?,
            };
            p.keys.push((k, ops));
        }
    }
    match view.get("logic") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if !s.trim().is_empty() => p.logic = Some(s.clone()),
        Some(_) => return Err("logic: Luau source text defining tick(state, dt) and/or key(state, k)".into()),
    }
    if p.keys.iter().any(|(_, ops)| ops.is_empty()) && p.logic.is_none() {
        return Err("keys: a key with true (or in a list) goes to logic's key(state, k), but the tile has no logic".into());
    }
    Ok(p)
}

/// The state keys a program's operations write (for the lints).
pub fn written(p: &Program) -> Vec<String> {
    let mut out: Vec<String> = p.every.iter().flat_map(|e| ops::written(&e.ops)).collect();
    for (_, ops) in &p.keys {
        out.extend(ops::written(ops));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CLOCK: ops::Clock = ops::Clock { now: 1000.0, today: 0.0 };

    #[test]
    fn every_keys_and_logic_parse() {
        let p = parse(&json!({
            "every": { "ms": 10, "do": { "set": { "t": "=state.t + 1" } }, "while": "=!state.over" },
            "keys": { "left": { "set": { "dir": "left" } }, "space": true, "r": [{ "clear": "t" }] },
            "logic": "function key(s, k) return s end"
        }))
        .unwrap();
        let every = p.every.as_ref().unwrap();
        assert_eq!(every.ms, TICK_MIN_MS, "never faster than 15 per second");
        assert!(p.binds("left") && p.binds("space") && p.binds("r") && !p.binds("x"));
        assert!(p.ticking(&json!({}), &Value::Null, CLOCK));
        assert!(!p.ticking(&json!({ "over": true }), &Value::Null, CLOCK), "while pauses it");
        let mut st = json!({ "t": 1 });
        ops::apply(&mut st, &every.ops, &Value::Null, CLOCK).unwrap();
        assert_eq!(st["t"], 2);
        assert_eq!(written(&p), ["t", "dir", "t"]);
        assert!(parse(&json!({})).unwrap().is_empty());
        let list = parse(&json!({ "keys": ["up", "down"], "logic": "x" })).unwrap();
        assert_eq!(list.keys.len(), 2);
    }

    #[test]
    fn what_a_tile_may_not_do() {
        for (view, why) in [
            (json!({ "every": { "ms": 100, "do": { "notify": "hi" } } }), "state only"),
            (json!({ "every": { "do": { "toggle": "x" } } }), "every.ms"),
            (json!({ "every": { "ms": 100, "fps": 3 } }), "does not take"),
            (json!({ "every": { "ms": 100, "while": "=foo(" } }), "every.while"),
            (json!({ "keys": { "escape": { "toggle": "x" } } }), "not a key"),
            (json!({ "keys": { "ctrl+s": { "toggle": "x" } } }), "not a key"),
            (json!({ "keys": { "Left": { "toggle": "x" } } }), "not a key"),
            (json!({ "keys": { "left": { "set": { "a b": 1 } } } }), "keys.left"),
            (json!({ "keys": ["left"] }), "no logic"),
            (json!({ "logic": 5 }), "Luau"),
        ] {
            let e = parse(&view).unwrap_err();
            assert!(e.contains(why), "{view}: {e}");
        }
    }

    #[test]
    fn keys_go_to_the_running_tile_that_binds_them() {
        let snake = parse(&json!({ "keys": ["left", "right", "space"], "logic": "x" })).unwrap();
        let counter = parse(&json!({ "keys": { "space": { "toggle": "x" }, "r": { "clear": "x" } } })).unwrap();
        let running = [("snake", &snake), ("counter", &counter)];
        assert_eq!(route(&running, "space", false), Some(("snake", "space".into())), "the open tile first");
        assert_eq!(route(&running, "R", false), Some(("counter", "r".into())));
        assert_eq!(route(&running, "left", true), None, "never with Ctrl, Alt or Super");
        assert_eq!(route(&running, "escape", false), None);
        assert_eq!(route(&running, "up", false), None, "a key nobody binds goes on (it scrolls the desktop)");
        assert_eq!(route(&[], "left", false), None, "no running tile, no key");
    }

    #[test]
    fn keyboard_names() {
        assert_eq!(key_name("left").as_deref(), Some("left"));
        assert_eq!(key_name("W").as_deref(), Some("w"));
        assert_eq!(key_name("7").as_deref(), Some("7"));
        for k in ["escape", "f5", "ctrl", "super", "-", "ü", "pageup"] {
            assert_eq!(key_name(k), None, "{k}");
        }
    }
}
