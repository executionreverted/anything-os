//! Games: tiles that run (os-genui program.rs) drawn on a Cells grid, played with the keyboard once
//! the user clicks the tile (or opens it). Their rules are a few lines of Luau (os-logic); the first
//! state is written here, so the board shows before the first key.
use super::{col, el, Cx};
use serde_json::{json, Value};

/// Board size for the tile's size: one-row tiles are too small to play on.
fn board(cx: &Cx, wide: (u32, u32), square: (u32, u32)) -> (u32, u32) {
    if cx.wide() {
        wide
    } else {
        square
    }
}

/// One muted line under the board.
fn line(text: &str) -> Value {
    el("Text", json!({ "key": "status", "text": text, "size": "sm", "tone": "muted" }))
}

const SNAKE: &str = r#"
local D = { up = { 0, -1 }, down = { 0, 1 }, left = { -1, 0 }, right = { 1, 0 } }
local OPP = { up = "down", down = "up", left = "right", right = "left" }
local ALIAS = { w = "up", s = "down", a = "left", d = "right" }

local function free(s)
  for _ = 1, 400 do
    local x, y = math.random(0, s.w - 1), math.random(0, s.h - 1)
    local hit = false
    for _, p in ipairs(s.snake) do
      if p[1] == x and p[2] == y then hit = true break end
    end
    if not hit then return { x, y } end
  end
  return { 0, 0 }
end

local function reset(s)
  local y = s.h // 2
  s.snake = { { 4, y }, { 3, y }, { 2, y } }
  s.dir, s.next, s.score, s.over, s.paused = "right", "right", 0, false, false
  s.food = free(s)
  return s
end

function key(s, k)
  k = ALIAS[k] or k
  if k == "space" or k == "enter" then
    if s.over then return reset(s) end
    s.paused = not s.paused
  elseif D[k] and not s.over then
    if k ~= OPP[s.dir] then s.next = k end
    s.paused = false
  end
  return s
end

function tick(s, dt)
  if s.over or s.paused then return nil end
  s.dir = s.next
  local d, head = D[s.dir], s.snake[1]
  local x, y = head[1] + d[1], head[2] + d[2]
  if x < 0 or y < 0 or x >= s.w or y >= s.h then
    s.over = true
  else
    for i = 1, #s.snake - 1 do
      if s.snake[i][1] == x and s.snake[i][2] == y then s.over = true end
    end
  end
  if s.over then
    s.best = math.max(s.best or 0, s.score)
    return s
  end
  table.insert(s.snake, 1, { x, y })
  if x == s.food[1] and y == s.food[2] then
    s.score += 1
    s.food = free(s)
  else
    table.remove(s.snake)
  end
  return s
end
"#;

/// Snake on a dot grid: arrows or WASD steer, Space starts, pauses and plays again.
pub(super) fn snake(cx: &Cx) -> Result<Value, String> {
    let (w, h) = board(cx, (30, 12), (20, 12));
    let y = h / 2;
    let status = cx.t(
        "{{= state.over ? 'Game over at ' + state.score + '. Space plays again' : state.paused ? 'Arrows steer, Space starts. Best ' + (state.best || 0) : 'Score ' + state.score}}",
        "{{= state.over ? 'Oyun bitti: ' + state.score + '. Yeniden: Boşluk' : state.paused ? 'Oklarla yönlen, Boşluk başlatır. Rekor ' + (state.best || 0) : 'Skor ' + state.score}}",
    );
    let grid = el("Cells", json!({ "key": "board", "cols": w, "rows": h, "points": "{{state.snake}}", "layers": [{ "points": "{{= [state.food]}}", "tone": "action" }] }));
    Ok(json!({
        "title": "Snake",
        "spec": col(vec![grid, line(status)]),
        "state": { "w": w, "h": h, "snake": [[4, y], [3, y], [2, y]], "food": [w * 2 / 3, y], "dir": "right", "next": "right", "score": 0, "best": 0, "over": false, "paused": true },
        "every": { "ms": 130, "while": "=!state.paused && !state.over" },
        "keys": ["up", "down", "left", "right", "w", "a", "s", "d", "space", "enter"],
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
  s.grid, s.gen, s.alive = n, (s.gen or 0) + 1, alive
  return s
end

function tick(s, dt)
  if not s.running then return nil end
  return step(s)
end

function key(s, k)
  if k == "space" then
    s.running = not s.running
  elseif k == "n" then
    step(s)
  elseif k == "r" then
    local g = blank(s)
    for y = 1, s.h do
      for x = 1, s.w do
        if math.random() < 0.3 then g[y][x] = 1 end
      end
    end
    s.grid, s.gen, s.running = g, 0, true
  elseif k == "c" then
    s.grid, s.gen, s.alive, s.running = blank(s), 0, 0, false
  end
  return s
end
"#;

/// The first generation: gliders, an R-pentomino and a blinker on a torus.
fn life_seed(w: u32, h: u32) -> Vec<Vec<u8>> {
    let mut g = vec![vec![0u8; w as usize]; h as usize];
    let mut put = |x: u32, y: u32| g[(y % h) as usize][(x % w) as usize] = 1;
    for (ox, oy) in [(1, 1), (8, 3), (2, 10)] {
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

/// Conway's Game of Life: Space runs and pauses, N steps, R seeds at random, C clears.
pub(super) fn life(cx: &Cx) -> Result<Value, String> {
    let (w, h) = board(cx, (48, 18), (32, 18));
    let status = cx.t(
        "{{= 'Generation ' + (state.gen || 0) + (state.running ? '' : '. Space runs, N steps, R seeds, C clears')}}",
        "{{= 'Nesil ' + (state.gen || 0) + (state.running ? '' : '. Boşluk çalıştırır, N adım, R rastgele, C temizler')}}",
    );
    let grid = el("Cells", json!({ "key": "world", "cols": w, "rows": h, "cells": "{{state.grid}}" }));
    Ok(json!({
        "title": cx.t("Life", "Hayat"),
        "spec": col(vec![grid, line(status)]),
        "state": { "w": w, "h": h, "grid": life_seed(w, h), "gen": 0, "running": true },
        "every": { "ms": 120, "while": "=state.running" },
        // An ambient simulation: it plays on the desktop by itself (the menu turns it off).
        "autoplay": true,
        "keys": ["space", "n", "r", "c"],
        "acts": {
            "run": { "about": "run or pause", "key": "space" },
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

    /// A kit tile's program as the shell runs it: (state after `n` ticks of its logic).
    fn run(args: &Value, keys: &[&str], ticks: usize) -> Value {
        let logic = os_logic::Logic::load(args["logic"].as_str().unwrap()).unwrap();
        let mut s = args["state"].clone();
        for (i, k) in keys.iter().enumerate() {
            s = logic.key(&s, k, i as u64).unwrap();
        }
        for i in 0..ticks {
            s = logic.tick(&s, 0.13, 100 + i as u64).unwrap();
        }
        s
    }

    fn args(id: &str, size: &str) -> Value {
        let kit = super::super::find(id).unwrap();
        super::super::expand(kit, Some(&json!({})), size).unwrap().args
    }

    #[test]
    fn snake_moves_eats_and_ends_at_the_wall() {
        let a = args("snake", "2x2");
        let s = run(&a, &[], 3);
        assert_eq!(s["snake"], a["state"]["snake"], "paused until a key");
        let s = run(&a, &["right"], 2);
        assert_eq!(s["snake"][0], json!([6, 6]));
        assert_eq!(s["snake"].as_array().unwrap().len(), 3);
        // Food straight ahead is eaten: the snake grows and the score counts.
        let s = run(&a, &["space"], 9);
        assert_eq!((s["score"].clone(), s["snake"].as_array().unwrap().len()), (json!(1), 4));
        // Reversing is ignored; the wall ends the game, Space plays again.
        let s = run(&a, &["left"], 40);
        assert_eq!(s["over"], true);
        assert!(s["best"].as_i64().unwrap() >= 1);
        let logic = os_logic::Logic::load(a["logic"].as_str().unwrap()).unwrap();
        let again = logic.key(&s, "space", 1).unwrap();
        assert_eq!((again["over"].clone(), again["score"].clone()), (json!(false), json!(0)));
    }

    #[test]
    fn life_follows_conways_rules() {
        let a = args("life", "2x2");
        let logic = os_logic::Logic::load(a["logic"].as_str().unwrap()).unwrap();
        // A blinker turns; a block stays.
        let mut s = a["state"].clone();
        let mut g = vec![vec![0; 32]; 18];
        for x in 4..7 {
            g[5][x] = 1;
        }
        for (x, y) in [(20, 10), (21, 10), (20, 11), (21, 11)] {
            g[y][x] = 1;
        }
        s["grid"] = json!(g);
        let n = logic.tick(&s, 0.12, 1).unwrap();
        // Steps, not the wall clock, decide (os-logic): a tick of this board stays well inside the
        // budget on any machine, and under the floor where the clock counts at all.
        let used = logic.steps_used();
        assert!(used < os_logic::TIME_MIN_STEPS, "a life tick took {used} steps");
        let cell = |v: &Value, x: usize, y: usize| v["grid"][y][x].as_i64().unwrap();
        assert_eq!((cell(&n, 5, 4), cell(&n, 5, 5), cell(&n, 5, 6), cell(&n, 4, 5)), (1, 1, 1, 0));
        assert_eq!((cell(&n, 20, 10), cell(&n, 21, 11)), (1, 1));
        assert_eq!((n["gen"].clone(), n["alive"].clone()), (json!(1), json!(7)));
        // Paused, a tick changes nothing; N steps once; C clears.
        let p = logic.key(&n, "space", 1).unwrap();
        assert_eq!(logic.tick(&p, 0.12, 2).unwrap(), p);
        assert_eq!(logic.key(&p, "n", 3).unwrap()["gen"], 2);
        assert_eq!(logic.key(&p, "c", 4).unwrap()["alive"], 0);
        // A whole run of the seeded world stays inside the limits.
        let s = run(&a, &[], 60);
        assert_eq!(s["gen"], 60);
        // An ambient simulation plays on the desktop by itself; snake waits for keys.
        assert_eq!(a["autoplay"], true);
        assert!(args("snake", "2x2").get("autoplay").is_none());
    }
}
