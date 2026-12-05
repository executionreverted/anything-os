//! Games: tiles that run (os-genui program.rs) drawn on a Cells grid, played with the keyboard once
//! the user clicks the tile (or opens it), or with their own keys. Their rules are a few lines of Luau
//! (os-logic); the first state is written here, so the board shows before the first key.
//!
//! Every game has the same controls in the same places (`controls`): play/pause, then a new game, then
//! the game's own keys; its counts are icon-and-number chips; a game that is over says so in one muted
//! word. A game the user leaves (`blur`, play.rs) pauses, unless it plays by itself (life).
use super::{col, el, row, Cx};
use serde_json::{json, Value};

/// The games' shared controls, the same keys in the same places in every game: play/pause first, then
/// a new game (a new board), then what the game adds. Each key hands its keyboard key to the logic
/// (`{"key": k}`, ops.rs), so a click and a key press do the same thing.
fn controls(cx: &Cx, extra: &[(&str, &'static str, &'static str, &str)]) -> Value {
    let mut keys = vec![
        json!({ "icon": "{{= state.running ? 'pause' : 'play'}}", "label": cx.t("Play", "Oynat"), "do": { "key": "space" } }),
        json!({ "icon": "rotate-ccw", "label": cx.t("New", "Yeni"), "do": { "key": "r" } }),
    ];
    for (icon, en, tr, key) in extra {
        keys.push(json!({ "icon": icon, "label": cx.t(en, tr), "do": { "key": key } }));
    }
    let columns = keys.len();
    el("Keypad", json!({ "key": "controls", "columns": columns, "keys": keys }))
}

/// A count as an icon and a number.
fn chip(key: &str, icon: &str, value: &str) -> Value {
    el("Badge", json!({ "key": key, "icon": icon, "text": value }))
}

/// The board over its status row: counts on the left, the keys on the right. A one-row tile keeps the
/// board and its first two counts beside it (the keyboard plays it).
fn layout(cx: &Cx, board: Value, mut chips: Vec<Value>, keys: Value) -> Value {
    if cx.rows() == 1 {
        chips.truncate(2);
        let counts = json!({ "type": "Stack", "props": { "direction": "vertical", "gap": 8 }, "children": chips });
        return row(vec![(9, board), (3, counts)]);
    }
    let counts = json!({ "type": "Stack", "props": { "direction": "horizontal", "gap": 8 }, "children": chips });
    // The keys take what they need (about two columns each, at most seven); the counts the rest.
    let n = keys["props"]["keys"].as_array().map_or(2, Vec::len) as u32;
    let right = if cx.wide() { (n + 1).min(5) } else { (n * 2 - 1).min(7) };
    let left = 12 - right;
    col(vec![board, row(vec![(left, counts), (right, keys)])])
}

const SNAKE: &str = r#"
local D = { up = { 0, -1 }, down = { 0, 1 }, left = { -1, 0 }, right = { 1, 0 } }
local OPP = { up = "down", down = "up", left = "right", right = "left" }
local ALIAS = { w = "up", s = "down", a = "left", d = "right" }

local function on_snake(s, x, y)
  for _, p in ipairs(s.snake) do
    if p[1] == x and p[2] == y then return true end
  end
  return false
end

-- A free cell for the food: a few random tries, then the first free one; nil when the board is full.
local function free(s)
  for _ = 1, 40 do
    local x, y = math.random(0, s.w - 1), math.random(0, s.h - 1)
    if not on_snake(s, x, y) then return { x, y } end
  end
  for y = 0, s.h - 1 do
    for x = 0, s.w - 1 do
      if not on_snake(s, x, y) then return { x, y } end
    end
  end
  return nil
end

local function reset(s)
  local y = s.h // 2
  s.snake = { { 4, y }, { 3, y }, { 2, y } }
  s.dir, s.queue, s.score, s.over, s.running = "right", {}, 0, false, false
  s.food = free(s)
  return s
end

local function over(s)
  s.over, s.running = true, false
  s.best = math.max(s.best or 0, s.score)
end

function key(s, k)
  k = ALIAS[k] or k
  if k == "r" then return reset(s) end
  if k == "blur" then
    s.running = false
  elseif k == "space" or k == "enter" then
    if s.over then reset(s) end
    s.running = not s.running
  elseif D[k] then
    if s.over then reset(s) end
    -- Turns wait their tick in a short queue: two quick turns both count, a reverse never does.
    local q = s.queue or {}
    local last = q[#q] or s.dir
    if k ~= last and k ~= OPP[last] and #q < 2 then table.insert(q, k) end
    s.queue, s.running = q, true
  end
  return s
end

function tick(s, dt)
  if s.over or not s.running then return nil end
  local q = s.queue or {}
  if #q > 0 then s.dir = table.remove(q, 1) end
  s.queue = q
  local d, head = D[s.dir], s.snake[1]
  local x, y = head[1] + d[1], head[2] + d[2]
  local eats = s.food ~= nil and x == s.food[1] and y == s.food[2]
  if x < 0 or y < 0 or x >= s.w or y >= s.h then
    over(s)
    return s
  end
  -- The tail moves on unless the snake eats, so the head may take its place.
  for i = 1, #s.snake - (eats and 0 or 1) do
    if s.snake[i][1] == x and s.snake[i][2] == y then
      over(s)
      return s
    end
  end
  table.insert(s.snake, 1, { x, y })
  if eats then
    s.score += 1
    s.best = math.max(s.best or 0, s.score)
    s.food = free(s)
    if s.food == nil then over(s) end
  else
    table.remove(s.snake)
  end
  return s
end
"#;

/// Snake on a dot grid: arrows or WASD steer, Space plays and pauses, R starts again.
pub(super) fn snake(cx: &Cx) -> Result<Value, String> {
    let (w, h) = match (cx.rows(), cx.wide()) {
        (1, _) => (20, 6),
        (_, true) => (30, 12),
        _ => (20, 12),
    };
    let y = h / 2;
    let grid = el("Cells", json!({ "key": "board", "cols": w, "rows": h, "points": "{{state.snake}}", "layers": [{ "points": "{{= state.food ? [state.food] : []}}", "tone": "action" }] }));
    let word = cx.t(
        "{{= state.over ? 'Game over' : state.running ? '' : 'Paused'}}",
        "{{= state.over ? 'Oyun bitti' : state.running ? '' : 'Duraklatıldı'}}",
    );
    let chips = vec![
        chip("score", "dot", "{{= state.score || 0}}"),
        chip("best", "star", "{{= state.best || 0}}"),
        el("Text", json!({ "key": "word", "text": word, "size": "sm", "tone": "muted" })),
    ];
    Ok(json!({
        "title": cx.t("Snake", "Yılan"),
        "spec": layout(cx, grid, chips, controls(cx, &[])),
        "state": { "w": w, "h": h, "snake": [[4, y], [3, y], [2, y]], "food": [w * 2 / 3, y], "dir": "right", "queue": [], "score": 0, "best": 0, "over": false, "running": false },
        "every": { "ms": 130, "while": "=state.running && !state.over" },
        "keys": ["up", "down", "left", "right", "w", "a", "s", "d", "space", "enter", "r"],
        "acts": {
            "run": { "about": "play or pause", "key": "space" },
            "new": { "about": "a new game", "key": "r" }
        },
        "logic": SNAKE.trim(),
    }))
}

const LIFE: &str = r#"
local function blank(s)
  local g = {}
  for y = 1, s.h do
    local r = {}
    for x = 1, s.w do r[x] = 0 end
    g[y] = r
  end
  return g
end

-- Two hashes of the live cells (two moduli: a false match needs both to collide).
local function hash(g, s)
  local a, b, n = 0, 0, 0
  for y = 1, s.h do
    local row = g[y]
    for x = 1, s.w do
      if row[x] == 1 then
        local i = (y - 1) * s.w + x
        a = (a * 31 + i) % 2147483647
        b = (b * 131 + i) % 1000000007
        n += 1
      end
    end
  end
  return a .. ":" .. b .. ":" .. n
end

-- The last generations' hashes, newest first (periods 1 to 3 are caught).
local KEEP = 3

local function settle(s, why)
  s.running, s.settled = false, why
end

local function step(s)
  local g, n, alive = s.grid, blank(s), 0
  local W, H = s.w, s.h
  for y = 1, H do
    local up, row, dn = g[(y - 2) % H + 1], g[y], g[y % H + 1]
    for x = 1, W do
      local l, r = (x - 2) % W + 1, x % W + 1
      local c = up[l] + up[x] + up[r] + row[l] + row[r] + dn[l] + dn[x] + dn[r]
      if c == 3 or (c == 2 and row[x] == 1) then
        n[y][x] = 1
        alive += 1
      end
    end
  end
  local gen = (s.gen or 0) + 1
  s.grid, s.alive = n, alive
  if alive == 0 then
    s.gen = gen
    settle(s, "extinct")
    return s
  end
  -- A board seen p generations ago repeats for ever: the count stops where the repeat began.
  local h, seen = hash(n, s), s.seen or { hash(g, s) }
  for p = 1, #seen do
    if seen[p] == h then
      s.gen = gen - p
      settle(s, "stable")
      return s
    end
  end
  table.insert(seen, 1, h)
  while #seen > KEEP do table.remove(seen) end
  s.seen, s.gen = seen, gen
  return s
end

local function fresh(s, g)
  s.grid, s.gen, s.seen, s.settled = g, 0, { hash(g, s) }, nil
  local alive = 0
  for y = 1, s.h do
    for x = 1, s.w do alive += g[y][x] end
  end
  s.alive = alive
  return s
end

local function seed(s)
  local g = blank(s)
  for y = 1, s.h do
    for x = 1, s.w do
      if math.random() < 0.3 then g[y][x] = 1 end
    end
  end
  fresh(s, g)
  s.running = true
  return s
end

function tick(s, dt)
  if not s.running then return nil end
  return step(s)
end

function key(s, k)
  if k == "space" then
    -- Play on a settled or empty board starts a new one.
    if s.settled or (s.alive or 0) == 0 then return seed(s) end
    s.running = not s.running
  elseif k == "n" or k == "right" then
    if not s.settled then
      s.running = false
      step(s)
    end
  elseif k == "r" then
    seed(s)
  elseif k == "c" then
    fresh(s, blank(s))
    s.running = false
  elseif k == "tap" and s.tap then
    -- A click draws: the cell under it flips, and the board counts as new from here.
    local x, y = (s.tap[1] or -1) + 1, (s.tap[2] or -1) + 1
    if x >= 1 and y >= 1 and x <= s.w and y <= s.h then
      local g = s.grid
      g[y][x] = 1 - g[y][x]
      local gen, running = s.gen, s.running
      fresh(s, g)
      s.gen, s.running = gen, running
    end
    s.tap = nil
  end
  return s
end
"#;

/// The first generation: gliders, an R-pentomino and a blinker on a torus.
fn life_seed(w: u32, h: u32) -> Vec<Vec<u8>> {
    let mut g = vec![vec![0u8; w as usize]; h as usize];
    let mut put = |x: u32, y: u32| g[(y % h) as usize][(x % w) as usize] = 1;
    for (ox, oy) in [(1, 1), (8, 3), (2, h.saturating_sub(8))] {
        for (x, y) in [(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)] {
            put(ox + x, oy + y);
        }
    }
    let (cx, cy) = (w * 2 / 3, h / 2);
    for (x, y) in [(1, 0), (2, 0), (0, 1), (1, 1), (1, 2)] {
        put(cx + x, cy + y);
    }
    for x in 0..3 {
        put(w - 5 + x, 2);
    }
    g
}

/// Conway's Game of Life: Space plays and pauses, N or Right steps, R seeds at random, C clears, a
/// click flips a cell. A board that repeats (still, or a cycle of 2 or 3) or dies out stops by itself.
pub(super) fn life(cx: &Cx) -> Result<Value, String> {
    let (w, h) = match (cx.rows(), cx.wide()) {
        (1, _) => (24, 7),
        (_, true) => (48, 18),
        _ => (32, 18),
    };
    let grid = el("Cells", json!({ "key": "world", "cols": w, "rows": h, "cells": "{{state.grid}}", "tap": "tap", "do": { "key": "tap" } }));
    let word = cx.t(
        "{{= state.settled == 'extinct' ? 'Extinct' : state.settled ? 'Stable' : ''}}",
        "{{= state.settled == 'extinct' ? 'Tükendi' : state.settled ? 'Durağan' : ''}}",
    );
    let chips = vec![
        chip("gen", "clock", "{{= state.gen || 0}}"),
        chip("alive", "layout-grid", "{{= state.alive || 0}}"),
        el("Text", json!({ "key": "word", "text": word, "size": "sm", "tone": "muted" })),
    ];
    let keys = controls(cx, &[("skip-forward", "Step", "Adım", "n"), ("trash", "Clear", "Temizle", "c")]);
    let seed = life_seed(w, h);
    let alive: u32 = seed.iter().flatten().map(|c| u32::from(*c)).sum();
    Ok(json!({
        "title": cx.t("Life", "Hayat"),
        "spec": layout(cx, grid, chips, keys),
        "state": { "w": w, "h": h, "grid": seed, "gen": 0, "alive": alive, "running": true },
        "every": { "ms": 120, "while": "=state.running" },
        // An ambient simulation: it plays on the desktop by itself (the menu turns it off), and stops
        // by itself once the board repeats.
        "autoplay": true,
        "keys": ["space", "n", "right", "r", "c"],
        "acts": {
            "run": { "about": "play or pause", "key": "space" },
            "step": { "about": "one generation", "key": "n" },
            "seed": { "about": "seed at random", "key": "r" },
            "clear": { "about": "clear the board", "key": "c" }
        },
        "logic": LIFE.trim(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(id: &str, size: &str) -> Value {
        let kit = super::super::find(id).unwrap();
        super::super::expand_in(kit, Some(&json!({})), size, false).unwrap().args
    }

    fn logic(a: &Value) -> os_logic::Logic {
        os_logic::Logic::load(a["logic"].as_str().unwrap()).unwrap()
    }

    /// `n` ticks of a tile's logic.
    fn ticks(l: &os_logic::Logic, s: &Value, n: usize) -> Value {
        let mut s = s.clone();
        for i in 0..n {
            s = l.tick(&s, 0.12, 100 + i as u64).unwrap();
        }
        s
    }

    fn keys(l: &os_logic::Logic, s: &Value, ks: &[&str]) -> Value {
        let mut s = s.clone();
        for (i, k) in ks.iter().enumerate() {
            s = l.key(&s, k, 7 + i as u64).unwrap();
        }
        s
    }

    /// A life state on a w x h board with these cells lit.
    fn board(w: usize, h: usize, lit: &[(usize, usize)]) -> Value {
        let mut g = vec![vec![0; w]; h];
        for &(x, y) in lit {
            g[y][x] = 1;
        }
        json!({ "w": w, "h": h, "grid": g, "gen": 0, "alive": lit.len(), "running": true })
    }

    // --- Life -------------------------------------------------------------------------------------

    /// The owner's Life tile as it stood on the machine (gen 8413, still counting): a blinker, a loaf and
    /// a block across the torus' corner. The board is a cycle of 2, so the old logic counted for ever.
    fn owners_board() -> Value {
        let mut lit = vec![(26, 4), (27, 4), (28, 4), (21, 7), (20, 8), (22, 8), (20, 9), (23, 9), (21, 10), (22, 10)];
        lit.extend([(30, 16), (31, 16), (30, 17), (31, 17)]);
        let mut s = board(32, 18, &lit);
        s["gen"] = json!(8413);
        s
    }

    #[test]
    fn life_stuck_at_a_high_generation_was_a_cycle_that_kept_counting() {
        let a = args("life", "2x2");
        let l = logic(&a);
        let s = owners_board();
        // Conway's rules were right: the board is back every second generation (a period-2 oscillator).
        let two = ticks(&l, &s, 2);
        assert_eq!(two["grid"], s["grid"], "a cycle of 2");
        // Now the repeat is caught: it stops and says so, and the count stays where the repeat began.
        assert_eq!((two["running"].clone(), two["settled"].clone(), two["gen"].clone()), (json!(false), json!("stable"), json!(8413)));
        let later = ticks(&l, &two, 100);
        assert_eq!(later, two, "a settled board costs nothing and its count does not climb");
        assert!(!a["every"]["while"].as_str().unwrap().contains("settled") && a["every"]["while"] == "=state.running", "settling stops the ticks");
    }

    #[test]
    fn the_first_board_settles_and_stops() {
        for size in ["2x2", "3x2", "2x1"] {
            let a = args("life", size);
            let l = logic(&a);
            let mut s = a["state"].clone();
            let mut n = 0;
            while s["running"] == true && n < 5000 {
                s = l.tick(&s, 0.12, n).unwrap();
                n += 1;
            }
            assert!(s["settled"].is_string(), "{size}: still running after {n} ticks");
            let gen = s["gen"].as_i64().unwrap();
            assert!(gen > 0 && gen <= n as i64, "{size}: settled at {gen} after {n} ticks");
            assert_eq!(ticks(&l, &s, 20)["gen"], gen, "{size}");
        }
    }

    #[test]
    fn still_lifes_and_cycles_of_two_and_three_are_caught() {
        let l = logic(&args("life", "2x2"));
        // A block is still from the start: it settles at generation 0.
        let block = ticks(&l, &board(32, 18, &[(5, 5), (6, 5), (5, 6), (6, 6)]), 1);
        assert_eq!((block["settled"].clone(), block["gen"].clone(), block["running"].clone()), (json!("stable"), json!(0), json!(false)));
        // A blinker repeats after 2.
        let blinker = ticks(&l, &board(32, 18, &[(4, 5), (5, 5), (6, 5)]), 3);
        assert_eq!((blinker["settled"].clone(), blinker["gen"].clone()), (json!("stable"), json!(0)));
        // A pulsar repeats after 3.
        let mut lit = Vec::new();
        for i in [2, 3, 4, 8, 9, 10] {
            for j in [0, 5, 7, 12] {
                lit.push((i + 9, j + 2));
                lit.push((j + 9, i + 2));
            }
        }
        let pulsar = board(32, 18, &lit);
        let two = ticks(&l, &pulsar, 2);
        assert!(two["settled"].is_null(), "not after 2");
        let three = ticks(&l, &pulsar, 3);
        assert_eq!((three["settled"].clone(), three["gen"].clone(), three["grid"].clone()), (json!("stable"), json!(0), pulsar["grid"].clone()));
        // A glider never repeats exactly on a torus this size within 3: it keeps going.
        let glider = ticks(&l, &board(32, 18, &[(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)]), 30);
        assert_eq!((glider["running"].clone(), glider["gen"].clone()), (json!(true), json!(30)));
    }

    #[test]
    fn a_board_that_dies_out_says_extinct() {
        let l = logic(&args("life", "2x2"));
        let s = ticks(&l, &board(32, 18, &[(3, 3), (9, 9)]), 5);
        assert_eq!((s["settled"].clone(), s["alive"].clone(), s["gen"].clone(), s["running"].clone()), (json!("extinct"), json!(0), json!(1), json!(false)));
        // Play on a dead board seeds a new one.
        let again = keys(&l, &s, &["space"]);
        assert!(again["settled"].is_null() && again["running"] == true && again["gen"] == 0 && again["alive"].as_i64().unwrap() > 0);
    }

    #[test]
    fn life_keys_step_seed_clear_and_draw() {
        let a = args("life", "2x2");
        let l = logic(&a);
        let s = board(32, 18, &[(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)]);
        // Space pauses and plays; N or Right steps once and pauses.
        let p = keys(&l, &s, &["space"]);
        assert_eq!((p["running"].clone(), ticks(&l, &p, 3)["gen"].clone()), (json!(false), json!(0)));
        assert_eq!(keys(&l, &p, &["space"])["running"], true);
        let n = keys(&l, &s, &["n", "right"]);
        assert_eq!((n["gen"].clone(), n["running"].clone()), (json!(2), json!(false)));
        // R seeds at random and runs; C clears and stops.
        let r = keys(&l, &n, &["r"]);
        assert_eq!((r["gen"].clone(), r["running"].clone()), (json!(0), json!(true)));
        assert!(r["alive"].as_i64().unwrap() > 50);
        let c = keys(&l, &r, &["c"]);
        assert_eq!((c["alive"].clone(), c["running"].clone(), c["gen"].clone()), (json!(0), json!(false), json!(0)));
        // A click on a dot flips it (the tap is the cell's [x, y]), and the board counts as new.
        let mut t = c.clone();
        t["tap"] = json!([4, 7]);
        let t = keys(&l, &t, &["tap"]);
        assert_eq!((t["grid"][7][4].clone(), t["alive"].clone(), t.get("tap").cloned()), (json!(1), json!(1), None));
        let mut t2 = t.clone();
        t2["tap"] = json!([4, 7]);
        assert_eq!(keys(&l, &t2, &["tap"])["grid"][7][4], 0, "a second click clears it");
        let mut off = t.clone();
        off["tap"] = json!([99, 0]);
        assert_eq!(keys(&l, &off, &["tap"])["grid"], t["grid"], "a tap off the board does nothing");
        // A settled board: a step changes nothing.
        let settled = ticks(&l, &board(32, 18, &[(5, 5), (6, 5), (5, 6), (6, 6)]), 1);
        assert_eq!(keys(&l, &settled, &["n"]), settled);
        // The board draws: a click writes the cell and hands `tap` to the logic.
        let grid = &a["spec"]["children"][0]["props"];
        assert_eq!((grid["tap"].clone(), grid["do"].clone()), (json!("tap"), json!({ "key": "tap" })));
    }

    #[test]
    fn a_life_tick_stays_well_inside_the_budget() {
        let a = args("life", "3x2");
        let l = logic(&a);
        let s = ticks(&l, &a["state"], 1);
        let used = l.steps_used();
        assert!(used < os_logic::TIME_MIN_STEPS, "a life tick took {used} steps");
        assert_eq!(s["gen"], 1);
        assert_eq!(a["autoplay"], true);
        assert!(args("snake", "2x2").get("autoplay").is_none());
    }

    // --- Snake ------------------------------------------------------------------------------------

    fn snake(body: &[(i64, i64)], dir: &str, food: (i64, i64)) -> Value {
        let a = args("snake", "2x2");
        let mut s = a["state"].clone();
        s["snake"] = json!(body.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>());
        s["dir"] = json!(dir);
        s["food"] = json!([food.0, food.1]);
        s["running"] = json!(true);
        s
    }

    #[test]
    fn snake_waits_moves_grows_and_scores() {
        let a = args("snake", "2x2");
        let l = logic(&a);
        let s = ticks(&l, &a["state"], 3);
        assert_eq!(s["snake"], a["state"]["snake"], "it waits for a key");
        let s = keys(&l, &a["state"], &["right"]);
        let s = ticks(&l, &s, 2);
        assert_eq!((s["snake"][0].clone(), s["snake"].as_array().unwrap().len()), (json!([6, 6]), 3));
        // Food straight ahead is eaten: it grows, the score and the best count.
        let s = ticks(&l, &keys(&l, &a["state"], &["space"]), 9);
        assert_eq!((s["score"].clone(), s["best"].clone(), s["snake"].as_array().unwrap().len()), (json!(1), json!(1), 4));
        assert!(s["food"].is_array() && s["food"] != json!([13, 6]), "new food");
    }

    #[test]
    fn snake_ends_at_a_wall_or_itself_and_starts_again() {
        let l = logic(&args("snake", "2x2"));
        // The wall.
        let s = ticks(&l, &snake(&[(19, 3), (18, 3), (17, 3)], "right", (0, 0)), 1);
        assert_eq!((s["over"].clone(), s["running"].clone()), (json!(true), json!(false)));
        // Itself: a hook turning into its own body.
        let hook = snake(&[(5, 5), (6, 5), (6, 6), (5, 6), (4, 6)], "left", (0, 0));
        let s = ticks(&l, &keys(&l, &hook, &["down"]), 1);
        assert_eq!(s["over"], true);
        // Its tail moves on: following it is fine.
        let ring = snake(&[(5, 5), (6, 5), (6, 6), (5, 6)], "left", (0, 0));
        let s = ticks(&l, &keys(&l, &ring, &["down"]), 1);
        assert_eq!((s["over"].clone(), s["snake"][0].clone()), (json!(false), json!([5, 6])));
        // Over: the best stays, Space or R plays again from the start.
        let mut over = ticks(&l, &snake(&[(19, 3), (18, 3), (17, 3)], "right", (0, 0)), 1);
        over["best"] = json!(7);
        for k in ["space", "r"] {
            let again = keys(&l, &over, &[k]);
            assert_eq!((again["over"].clone(), again["score"].clone(), again["best"].clone()), (json!(false), json!(0), json!(7)), "{k}");
            assert_eq!(again["snake"].as_array().unwrap().len(), 3);
        }
        assert_eq!(ticks(&l, &over, 5), over, "a game that is over does not move");
    }

    #[test]
    fn snake_pauses_turns_in_order_and_never_reverses() {
        let a = args("snake", "2x2");
        let l = logic(&a);
        let s = snake(&[(5, 5), (4, 5), (3, 5)], "right", (0, 0));
        // Space pauses (nothing moves), Space plays on; leaving the tile pauses it.
        let p = keys(&l, &s, &["space"]);
        assert_eq!((p["running"].clone(), ticks(&l, &p, 4)["snake"].clone()), (json!(false), s["snake"].clone()));
        assert_eq!(keys(&l, &p, &["space"])["running"], true);
        assert_eq!(keys(&l, &s, &["blur"])["running"], false);
        // A reverse is ignored; two quick turns both count, one a tick.
        let rev = ticks(&l, &keys(&l, &s, &["left"]), 1);
        assert_eq!(rev["snake"][0], json!([6, 5]));
        let two = keys(&l, &s, &["up", "left"]);
        let t1 = ticks(&l, &two, 1);
        let t2 = ticks(&l, &t1, 1);
        assert_eq!((t1["snake"][0].clone(), t2["snake"][0].clone()), (json!([5, 4]), json!([4, 4])));
    }

    // --- Shared -----------------------------------------------------------------------------------

    #[test]
    fn every_game_has_the_same_keys_in_the_same_places() {
        for id in ["life", "snake"] {
            for size in ["2x2", "3x2", "2x1"] {
                let a = args(id, size);
                let bound: Vec<String> = a["keys"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect();
                // Every bound key and leaving the tile run inside the limits.
                let mut check: Vec<&str> = bound.iter().map(String::as_str).collect();
                check.push("blur");
                os_logic::check(a["logic"].as_str().unwrap(), &a["state"], &check).unwrap();
                let text = a["spec"].to_string();
                if size == "2x1" {
                    assert!(!text.contains("\"Keypad\""), "{id} {size}: a one-row tile keeps the board and its counts");
                    continue;
                }
                let pad = a["spec"]["children"][1]["children"][1]["props"]["keys"].as_array().unwrap().clone();
                assert_eq!(pad[0]["do"]["key"], "space", "{id}: play/pause first");
                assert!(pad[0]["icon"].as_str().unwrap().contains("'pause' : 'play'"));
                assert_eq!((pad[1]["do"]["key"].clone(), pad[1]["icon"].clone()), (json!("r"), json!("rotate-ccw")), "{id}: then a new game");
                for k in &pad {
                    assert!(bound.contains(&k["do"]["key"].as_str().unwrap().to_string()), "{id}: an on-tile key the keyboard has too");
                    assert!(!k["label"].as_str().unwrap().is_empty() && k["icon"].is_string(), "icon first, its word the tooltip");
                }
            }
        }
    }
}
