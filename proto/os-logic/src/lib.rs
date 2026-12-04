//! Tile logic: a small program a tile carries (`logic`, Luau source) for what its operations cannot say
//! well (a game's rules, a simulation). It defines `tick(state, dt)` and/or `key(state, k)`; each gets
//! the tile's state (state.json as a Lua table) and returns the new state (nil keeps it).
//!
//! The sandbox: only the math, string, table, bit32 and utf8 libraries (no io, os, require, loadstring,
//! getfenv/setfenv, print); the libraries and globals are read-only (Luau sandbox mode); every call has
//! an instruction budget and a time limit (the VM's interrupt), and the VM a memory limit. `math.random`
//! is seeded before every call (the host passes the seed), so a tick can be replayed in a test. Any error
//! (syntax, runtime, a limit) is a `String` for the tile's lint; nothing here panics or aborts the host.
//!
//! The instruction budget (`STEPS_MAX`) is the limit that decides: it is the same on every machine and
//! under any load, so a tile that passes here passes on a slow PC booted from USB. The wall clock is
//! only a backstop for steps that are each expensive (big string or table work): it counts from the call
//! itself (not the state's conversion), only once the call has taken `TIME_MIN_STEPS`, and allows
//! `TIME_MAX`. A light tick that the OS happens to preempt is never stopped for the time it waited.
use mlua::{Function, Lua, LuaOptions, StdLib, Table, Value as Lv, VmState};
use serde_json::{Map, Number, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The longest logic source, in bytes.
pub const SOURCE_MAX: usize = 16 * 1024;
/// Memory the VM may hold.
pub const MEMORY_MAX: usize = 4 * 1024 * 1024;
/// Interrupts (function calls and loop back-edges) one call may take.
pub const STEPS_MAX: u32 = 200_000;
/// Wall time one call may take (a tick runs on the UI thread): a backstop, see the module notes.
pub const TIME_MAX: Duration = Duration::from_millis(25);
/// Steps a call takes before the wall clock counts at all.
pub const TIME_MIN_STEPS: u32 = 20_000;
/// Loading (running the chunk once) may take a little longer.
const LOAD_TIME_MAX: Duration = Duration::from_millis(50);
/// Values a state may hold (tables included), and how deep it may nest.
const VALUES_MAX: usize = 20_000;
const DEPTH_MAX: usize = 16;

/// Keys a tile may bind (os-genui program.rs says the same).
pub const KEYS: &[&str] = &["up", "down", "left", "right", "space", "enter", "backspace", "tab"];

/// A loaded program.
pub struct Logic {
    lua: Lua,
    tick: Option<Function>,
    key: Option<Function>,
    /// The interrupt's budget for the running call: steps left and the deadline.
    steps: Rc<Cell<u32>>,
    deadline: Rc<Cell<Instant>>,
    /// Wall time a call may take (TIME_MAX; a test sets it to nothing).
    time_max: Duration,
}

fn short(e: impl std::fmt::Display) -> String {
    let s = e.to_string();
    // mlua prefixes runtime errors and appends a traceback: the first line says what happened.
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("error").trim_start_matches("runtime error: ").to_string();
    let line = line.replace("[string \"logic\"]", "logic");
    match line.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

impl Logic {
    /// Compiles and runs the source once (defining its functions). It must define tick or key.
    pub fn load(src: &str) -> Result<Logic, String> {
        if src.len() > SOURCE_MAX {
            return Err(format!("logic: longer than {} KB", SOURCE_MAX / 1024));
        }
        let libs = StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::BIT | StdLib::UTF8;
        let lua = Lua::new_with(libs, LuaOptions::default()).map_err(short)?;
        lua.set_memory_limit(MEMORY_MAX).map_err(short)?;
        {
            let g = lua.globals();
            for name in ["loadstring", "load", "require", "getfenv", "setfenv", "print", "collectgarbage", "dofile", "loadfile", "newproxy", "gcinfo"] {
                g.raw_set(name, Lv::Nil).map_err(short)?;
            }
        }
        lua.sandbox(true).map_err(short)?;
        let steps = Rc::new(Cell::new(STEPS_MAX));
        let deadline = Rc::new(Cell::new(Instant::now() + LOAD_TIME_MAX));
        let (s, d) = (steps.clone(), deadline.clone());
        lua.set_interrupt(move |_| {
            let left = s.get();
            if left == 0 {
                return Err(mlua::Error::runtime("logic: too many steps (an endless loop?)"));
            }
            s.set(left - 1);
            // The clock is read every 256 steps: cheap, and still well inside the limit.
            if left % 256 == 0 && STEPS_MAX - left >= TIME_MIN_STEPS && Instant::now() > d.get() {
                return Err(mlua::Error::runtime("logic: took too long"));
            }
            Ok(VmState::Continue)
        });
        lua.load(src).set_name("logic").exec().map_err(short)?;
        let get = |name: &str| -> Result<Option<Function>, String> {
            match lua.globals().get::<Lv>(name).map_err(short)? {
                Lv::Nil => Ok(None),
                Lv::Function(f) => Ok(Some(f)),
                _ => Err(format!("logic: {name} is not a function")),
            }
        };
        let (tick, key) = (get("tick")?, get("key")?);
        if tick.is_none() && key.is_none() {
            return Err("logic: define function tick(state, dt) or function key(state, k)".into());
        }
        Ok(Logic { lua, tick, key, steps, deadline, time_max: TIME_MAX })
    }

    /// Steps the last call took (of STEPS_MAX): what a test checks instead of the wall clock.
    pub fn steps_used(&self) -> u32 {
        STEPS_MAX - self.steps.get()
    }

    pub fn has_tick(&self) -> bool {
        self.tick.is_some()
    }

    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// One tick: the new state (the old one when tick returns nil; unchanged without a tick function).
    pub fn tick(&self, state: &Value, dt: f32, seed: u64) -> Result<Value, String> {
        match &self.tick {
            Some(f) => self.call(f, state, Lv::Number(f64::from(dt)), seed),
            None => Ok(state.clone()),
        }
    }

    /// A key press (`k`: one of [`KEYS`], a letter or a digit).
    pub fn key(&self, state: &Value, k: &str, seed: u64) -> Result<Value, String> {
        match &self.key {
            Some(f) => {
                let k = Lv::String(self.lua.create_string(k).map_err(short)?);
                self.call(f, state, k, seed)
            }
            None => Ok(state.clone()),
        }
    }

    fn call(&self, f: &Function, state: &Value, arg: Lv, seed: u64) -> Result<Value, String> {
        self.steps.set(STEPS_MAX);
        let math: Table = self.lua.globals().get("math").map_err(short)?;
        let reseed: Function = math.get("randomseed").map_err(short)?;
        // Luau seeds with a number; the low 52 bits keep it exact.
        reseed.call::<()>((seed & ((1 << 52) - 1)) as f64).map_err(short)?;
        let mut count = 0;
        let empty = Value::Object(Map::new());
        let table = to_lua(&self.lua, if state.is_object() { state } else { &empty }, 0, &mut count)?;
        // The clock starts with the call: converting a big state is the host's time, not the tile's.
        self.deadline.set(Instant::now() + self.time_max);
        match f.call::<Lv>((table, arg)).map_err(short)? {
            Lv::Nil => Ok(state.clone()),
            v @ Lv::Table(_) => {
                let mut count = 0;
                match from_lua(&v, 0, &mut count)? {
                    Value::Object(m) => Ok(Value::Object(m)),
                    Value::Array(a) if a.is_empty() => Ok(Value::Object(Map::new())),
                    _ => Err("logic: the state must be a table with named fields".into()),
                }
            }
            other => Err(format!("logic: returned a {}, not the state table", other.type_name())),
        }
    }
}

/// A JSON value as a Lua value (arrays are 1-based sequences).
fn to_lua(lua: &Lua, v: &Value, depth: usize, count: &mut usize) -> Result<Lv, String> {
    *count += 1;
    if depth > DEPTH_MAX || *count > VALUES_MAX {
        return Err("logic: the state is too large".into());
    }
    Ok(match v {
        Value::Null => Lv::Nil,
        Value::Bool(b) => Lv::Boolean(*b),
        Value::Number(n) => Lv::Number(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => Lv::String(lua.create_string(s).map_err(short)?),
        Value::Array(a) => {
            let t = lua.create_table_with_capacity(a.len(), 0).map_err(short)?;
            for (i, x) in a.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, x, depth + 1, count)?).map_err(short)?;
            }
            Lv::Table(t)
        }
        Value::Object(m) => {
            let t = lua.create_table_with_capacity(0, m.len()).map_err(short)?;
            for (k, x) in m {
                t.raw_set(k.as_str(), to_lua(lua, x, depth + 1, count)?).map_err(short)?;
            }
            Lv::Table(t)
        }
    })
}

/// A Lua value as JSON: a table with keys 1..n is an array, other tables objects (number keys become
/// text); an empty table is an empty array. Functions and the like are refused.
fn from_lua(v: &Lv, depth: usize, count: &mut usize) -> Result<Value, String> {
    *count += 1;
    if depth > DEPTH_MAX || *count > VALUES_MAX {
        return Err("logic: the state is too large or nested too deeply".into());
    }
    Ok(match v {
        Lv::Nil => Value::Null,
        Lv::Boolean(b) => Value::Bool(*b),
        Lv::Integer(i) => Value::from(*i),
        Lv::Number(n) => number(*n)?,
        Lv::String(s) => Value::String(s.to_str().map_err(short)?.to_string()),
        Lv::Table(t) => {
            let mut pairs = Vec::new();
            for pair in t.clone().pairs::<Lv, Lv>() {
                let (k, x) = pair.map_err(short)?;
                pairs.push((k, x));
                if pairs.len() > VALUES_MAX {
                    return Err("logic: the state is too large".into());
                }
            }
            let n = pairs.len();
            let index = |k: &Lv| match k {
                Lv::Integer(i) => Some(*i as f64),
                Lv::Number(x) => Some(*x),
                _ => None,
            };
            let is_seq = n > 0 && {
                let mut seen = vec![false; n];
                pairs.iter().all(|(k, _)| match index(k) {
                    Some(i) if i.fract() == 0.0 && i >= 1.0 && i <= n as f64 => !std::mem::replace(&mut seen[i as usize - 1], true),
                    _ => false,
                })
            };
            if n == 0 {
                Value::Array(Vec::new())
            } else if is_seq {
                let mut out = vec![Value::Null; n];
                for (k, x) in &pairs {
                    out[index(k).unwrap_or(1.0) as usize - 1] = from_lua(x, depth + 1, count)?;
                }
                Value::Array(out)
            } else {
                let mut m = Map::new();
                for (k, x) in &pairs {
                    let key = match k {
                        Lv::String(s) => s.to_str().map_err(short)?.to_string(),
                        other => match index(other) {
                            Some(i) => number(i)?.to_string(),
                            None => return Err(format!("logic: a {} cannot be a state key", other.type_name())),
                        },
                    };
                    let x = from_lua(x, depth + 1, count)?;
                    if !x.is_null() {
                        m.insert(key, x);
                    }
                }
                Value::Object(m)
            }
        }
        other => return Err(format!("logic: a {} cannot be kept in the state", other.type_name())),
    })
}

/// A finite number; whole numbers become integers.
fn number(x: f64) -> Result<Value, String> {
    if !x.is_finite() {
        return Err("logic: a number in the state is not finite (a division by zero?)".into());
    }
    Ok(if x.fract() == 0.0 && x.abs() < 1e15 { Value::from(x as i64) } else { Number::from_f64(x).map_or(Value::Null, Value::Number) })
}

/// What a checked program defines, and the state after its trial calls.
#[derive(Debug)]
pub struct Checked {
    pub state: Value,
    pub tick: bool,
    pub key: bool,
}

/// What os-mcp checks when a tile is rendered: the source loads, and tick (with dt 0.1) and every key
/// in `keys` run once on `state` within the limits.
pub fn check(src: &str, state: &Value, keys: &[&str]) -> Result<Checked, String> {
    let logic = Logic::load(src)?;
    let mut s = if state.is_object() { state.clone() } else { Value::Object(Map::new()) };
    if logic.has_tick() {
        s = logic.tick(&s, 0.1, 1)?;
    }
    if logic.has_key() {
        for k in keys {
            s = logic.key(&s, k, 1).map_err(|e| format!("{e} (key {k})"))?;
        }
    }
    Ok(Checked { state: s, tick: logic.has_tick(), key: logic.has_key() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tick_and_key_return_the_new_state() {
        let l = Logic::load(
            "function tick(s, dt) s.n = (s.n or 0) + 1 return s end
             function key(s, k) if k == 'space' then s.paused = not s.paused end return s end",
        )
        .unwrap();
        let s = l.tick(&json!({ "n": 1, "list": [1, 2, 3], "o": { "a": "x" } }), 0.1, 7).unwrap();
        assert_eq!(s, json!({ "n": 2, "list": [1, 2, 3], "o": { "a": "x" } }));
        assert_eq!(l.key(&s, "space", 7).unwrap()["paused"], true);
        assert_eq!(l.key(&s, "left", 7).unwrap(), s, "an unhandled key keeps the state");
    }

    #[test]
    fn nil_keeps_the_state_and_shapes_round_trip() {
        let l = Logic::load("function tick(s) if s.keep then return nil end s.pts = {{1,2},{3,4}} s.empty = {} s.f = 0.5 return s end").unwrap();
        assert_eq!(l.tick(&json!({ "keep": true }), 0.1, 1).unwrap(), json!({ "keep": true }));
        assert_eq!(l.tick(&json!({}), 0.1, 1).unwrap(), json!({ "pts": [[1, 2], [3, 4]], "empty": [], "f": 0.5 }));
    }

    #[test]
    fn random_is_seeded_per_call() {
        let l = Logic::load("function tick(s) s.r = math.random(1, 1000000) return s end").unwrap();
        let a = l.tick(&json!({}), 0.1, 42).unwrap();
        assert_eq!(a, l.tick(&json!({}), 0.1, 42).unwrap());
        assert_ne!(a, l.tick(&json!({}), 0.1, 43).unwrap());
    }

    #[test]
    fn the_sandbox_has_no_io_and_read_only_globals() {
        for src in [
            "function tick(s) io.open('/etc/passwd') return s end",
            "function tick(s) os.execute('true') return s end",
            "function tick(s) loadstring('return 1')() return s end",
            "function tick(s) require('x') return s end",
            "function tick(s) getfenv(1).x = 1 return s end",
            "function tick(s) math.floor = nil return s end",
            "function tick(s) string.rep = function() end return s end",
        ] {
            let l = Logic::load(src).unwrap();
            assert!(l.tick(&json!({}), 0.1, 1).is_err(), "{src}");
        }
        assert!(Logic::load("x = 1").err().unwrap_or_default().contains("define"));
    }

    #[test]
    fn the_clock_stops_only_a_call_that_works_long() {
        // With no time at all, a light call still runs: the clock counts only past TIME_MIN_STEPS.
        let mut light = Logic::load("function tick(s) local n = 0 for i = 1, 1000 do n = n + i end s.n = n return s end").unwrap();
        light.time_max = Duration::ZERO;
        assert_eq!(light.tick(&json!({}), 0.1, 1).unwrap()["n"], 500500);
        // A call well past the floor but inside the step budget is stopped by the clock...
        let src = "function tick(s) local n = 0 for i = 1, 100000 do n = n + i end s.n = n return s end";
        let mut heavy = Logic::load(src).unwrap();
        heavy.time_max = Duration::ZERO;
        assert!(heavy.tick(&json!({}), 0.1, 1).unwrap_err().contains("took too long"));
        // ...and runs with the real limit.
        assert!(Logic::load(src).unwrap().tick(&json!({}), 0.1, 1).is_ok());
    }

    #[test]
    fn endless_loops_and_memory_hogs_are_stopped() {
        let l = Logic::load("function tick(s) while true do end end").unwrap();
        let e = l.tick(&json!({}), 0.1, 1).unwrap_err();
        assert!(e.contains("too many steps") || e.contains("too long"), "{e}");
        let l = Logic::load("function tick(s) local t = {} for i = 1, 1e9 do t[i] = string.rep('x', 1000) end return s end").unwrap();
        assert!(l.tick(&json!({}), 0.1, 1).is_err());
        // The VM still works after a stopped call.
        let l = Logic::load("function tick(s) if s.loop then while true do end end s.ok = true return s end").unwrap();
        assert!(l.tick(&json!({ "loop": true }), 0.1, 1).is_err());
        assert_eq!(l.tick(&json!({}), 0.1, 1).unwrap()["ok"], true);
        assert!(Logic::load("while true do end").is_err(), "the chunk itself is limited");
        assert!(Logic::load(&"-".repeat(SOURCE_MAX + 1)).is_err());
    }

    #[test]
    fn bad_programs_say_why() {
        assert!(Logic::load("function tick(s").err().unwrap_or_default().contains("logic"));
        let l = Logic::load("function tick(s) return 5 end").unwrap();
        assert!(l.tick(&json!({}), 0.1, 1).unwrap_err().contains("not the state table"));
        let l = Logic::load("function tick(s) s.f = function() end return s end").unwrap();
        assert!(l.tick(&json!({}), 0.1, 1).unwrap_err().contains("function"));
        let l = Logic::load("function tick(s) s.x = 1/0 return s end").unwrap();
        assert!(l.tick(&json!({}), 0.1, 1).unwrap_err().contains("finite"));
        let l = Logic::load("function tick(s) error('boom') end").unwrap();
        assert!(l.tick(&json!({}), 0.1, 1).unwrap_err().contains("boom"));
        assert!(check("function key(s, k) if k == 'up' then error('no') end return s end", &json!({}), &["left", "up"]).unwrap_err().contains("key up"));
    }
}
