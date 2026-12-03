# Design: Fluid

**A black instrument in a room with light.** This spec merges five studies (visual, backdrop, motion, sound, agent) and one review round into one design. It was written as a read-only study, and no repo files were changed. Section 0 records the decisions, the red ledger and what the review changed. Sections 1 to 9 are the normative spec. Section 10 is the implementation plan, with strict file ownership. Section 11 lists the open questions and the review points that were rejected.

Facts marked *(review)* come from the review round and were not re-checked while writing this spec. The owning package re-checks them on day 1.

---

## 0. Decisions

### 0.1 Red ledger (normative)

Red `#ff2a1a` has **exactly three meanings**. Every `style::red()` call in the code carries a comment naming one of them: `// red: NEEDS-YOU`, `// red: KEY-DATUM` or `// red: DESTRUCTIVE`.

| # | Meaning | Allowed uses |
|---|---|---|
| R1 | **NEEDS YOU** | permission, alert, error, offline, the notification corner dot |
| R2 | **THE KEY DATUM** | at most one per tile or slide, set by `tone: accent/warn/bad`, a Gauge past `warn`, a highlighted chart point, or Timeline "now" |
| R3 | **DESTRUCTIVE** | a danger menu row or a delete key, shown only while it is hovered or armed |

**Red is removed from:**

| Element | Replacement |
|---|---|
| Changed or fresh matrix dots | Flash at `0xffffff` for 450 ms over the `f2f2f2` rest ink. On Lean, invert the dot to `dot_off` for one 120 ms step instead. |
| The orb's thinking playhead | `f2f2f2` |
| Dock caret (desktop.rs:1446 *(review)*) | Solid `f2f2f2`, no blink |
| Tile hover border (desktop.rs:1310) | `edge_lit` |
| "Fresh" header dot (desktop.rs:644) | removed |
| "Referenced" marker (desktop.rs:576, :735) | a 2 px `f2f2f2` bar |
| Pager dot (desktop.rs:504) | `f2f2f2` |
| Beat dot (desktop.rs:1040) | `f2f2f2` |
| Caption label during permission (desktop.rs:998) | `f2f2f2`, with an "ALLOW?" prompt |

Red never appears in the light field.

**Test:** an idle desktop with tiles, captured for 2 minutes, contains no red pixel (W0 does the audit, W24 runs this gate).

### 0.2 Decision log

**D1. Backdrop renderer.**
- Decision: a separate `os-backdrop` binary (sctk 0.21.1 + wgpu 30 + WGSL, two passes).
- Why: GPUI has no custom-shader path on Linux, because `paint_surface` is macOS/iOS-only. A separate process also gives crash isolation and its own pacing, and the desktop stays redraw-on-demand.

**D2. What the field looks like.**
- Decision: **strictly achromatic.** It has luminance pools (neutral `#b4b4b4`), one low-frequency laminar term, and the dot grille.
- There are no caustics, no warm/cool split and no red.
- The only tint is ice (hue 212°, saturation ≤ 10%), on P4 and on the G2 surfaces, **only while the agent is active** (listening, thinking or tool). That makes ice a signal: "the agent is present".
- Review: an ice/warm split across the screen is the start of an aurora.

**D3. Compositor blur.**
- Decision: only the dock gets blur, on Full, through the namespace `os-dock-glass`. `os-desktop` is never blurred.
- Blur stays enabled in Hyprland with no condition. There is no Lua tier probe and no `hyprctl reload`.
- Review: the tier probe needs a reload in the middle of a session.

**D4. Glass alphas.**
- Decision: G1 = **0.72** on both tiers, P1 idle α = **0.09**. G2 = **0.74** + blur (brightness 0.6) on Full, 0.92 on Lean.
- Review: the field must actually show through G1, and G2 at 0.62 turns into grey mud over white pages.

**D5. Spring maths.**
- Decision: `gpui::SpringConfig` wrappers in `os-ui/src/motion.rs`. OPEN is k 260 / c 26, *intended* to match Hyprland's `spring`.
- W2 measures whether Hyprland's `speed = 4` scales spring time before anyone relies on a match. The draft's word "exactly" is dropped.

**D6. Tier detection.**
- Decision: `os_ui::look::tier()` decides. os-backdrop's adapter probe writes `$XDG_RUNTIME_DIR/os/gfx-tier`, and that file is authoritative. `renderD*` is only a first-boot guess.
- Hyprland no longer reads the tier (D3).

**D7. Presentation surface.**
- Decision: `os-present`, on Layer::Overlay with Exclusive keyboard. **It opens only on a user action** (D18).
- The plate is **SOLID `#0b0b0c`**, and its only glass cue is the G3 double edge.
- Review: text over a moving field reads like a hologram, and the PDF would differ from the live stage.

**D8. Slide/deck model.**
- Decision: the agent study's deck model, plus `light`, `key`, an `outline` phase, `arc`, a `move` per slide, and a `signature` (§8.5).

**D9. Agent-controlled sound.**
- Decision: there is no sound tool. The agent's only sonic levers are `salience` and `notify.level`.

**D10. Agent-controlled light.**
- Decision: `set_light {preset, intensity, ttl_s ≤ 600}`, at most one call per 30 s. The light resets to `rest` on the next user prompt, or when a window covers more than 50% of the output.
- The presets are a minor mood lever. Light is not the creative lever.

**D11. Reply effect on the field.**
- Decision: one ring from the orb centre, carried by the grille dots.

**D12. Film grain.**
- Decision: no grain.
- A ±0.5 LSB 4×4 ordered dither before 8-bit quantisation is allowed. It is quantisation dither, not grain, and it stops banding in the 7-level base gradient.

**D13. Grille.**
- Decision: 24 px pitch in logical px. Dot diameter `1.5 + 1.0·√L`, alpha `0.035 + 0.10·L`.

**D14. Lean transitions.**
- Decision: every full-screen transition on Lean is **stepped**. This covers slide changes, the presentation entrance and the desktop recede.
- The only full-screen 30 Hz spring on Lean is tile→detail, capped at 300 ms, because it is then the only surface animating.

**D15. Dot-matrix glyphs.**
- Decision: A–Z, Ç Ğ İ Ö Ş Ü, `! ? → × ~`.
- A missing glyph falls back to the Inter 600 hero with a `DOTS FALLBACK` lint, never to tofu.

**D16. Hero component.**
- Decision: `Display` replaces Hero. Segments become `Progress{style:"segments"}`.

**D17. File ownership.**
- Decision: W0 is a seam refactor. It inserts every hook, inbox arm and `animating()` stub as a no-op.

**D18. Agent agency over the screen.**
- Decision: the agent may **offer** but not **take over**.
  - `play_deck` puts a PRESENT chip in the tray.
  - A desktop-wide edit shows KEEP / REVERT.
  - `clipboard_write` and `open` are visible or gated.
- Review: Exclusive focus mid-typing locks the user out.

**D19. Creative quality.**
- Decision: quality comes from **generative material and planning, not only from limits.**
  - Material: the Pattern, Glyph and Shape components, local image import, an outline phase with a narrative arc and named moves, variety lints, and worked example decks.
  - Measurement: the W25 eval measures quality.

**D20. Reactivity.**
- Decision: reactivity **answers actions** (press, submit, tool call, reply, data). It does not answer hovering or free pointer motion.
- Removed: magnetic keys, body parallax, field parallax (the `ptr` IPC message), the per-key field `tap`, the per-key orb BREATH kick and the periodic 9 s glint.

**D21. Effects budget.**
- Decision: **at most two light effects per surface** (§5.1).
- G1 = fill + 1 px edge + gradient top bevel. There is no sheen and no inset shadow. The lifted shadow appears only while dragging.
- The orbit hairlines are removed.

**D22. Sound default.**
- Decision: the default mode is **quiet**. *Machined* (unpitched clicks, FM blips) is the main voice. *Glass* bells are the exception: reply, permission, notify and birth.

### 0.3 Rules carried over (not negotiable)

- One accent, red, used only as the ledger in §0.1 allows. Red is never a glow, a gradient or a background.
- No hue anywhere except the ice tint, and ice only while the agent is active.
- Anti-slop: no aurora, colourful glow, chrome text, lens flares, bubble buttons, emoji or text-heavy chat UI. Also no orbit or atom ornaments.
- **GEOMETRY SPRINGS, CONTENT STEPS, INPUT IS INSTANT.**

---

## 1. Thesis

The machine is a black Teenage Engineering object with a Nothing dot-matrix face. Now it stands in a room with light: a dim, monochrome light field behind everything. The field is **light, not liquid**. It is almost still. It changes when the agent's state changes, and otherwise it holds.

**The "fluid" in the brief lives in the morphs.** Four things make the OS feel like one piece of material that flows:
- the **Island**: dock ↔ input ↔ caption tab ↔ tray ↔ menus, as one cast body
- **tile → detail**
- **deck tile → stage**
- **menus growing from the pointer**

All four run on both tiers. The Island is the most important piece (W14 has priority).

Modules are smoked acrylic slabs: a translucent fill, a 1 px edge and a lit top bevel. Y2K lives in the object (thickness, the double-edged lens, capsule segment rows, hatching on things under construction), never in effects.

The agent is a lamp in the room:
- When it listens, its lamp turns faintly ice.
- When it thinks, the room dims and its lamp brightens.
- When it works on a tile, its light travels to that tile.
- When it answers, one ring passes through the floor grille.

Where each influence shows:
- **iOS:** springs and the morph.
- **Nothing:** dot matrix, the Glyph strip, the one red and silence by default.
- **Teenage Engineering:** keycaps, numbered mono labels, instant press and machined clicks.

---

## 2. System architecture

### 2.1 Surface stack (z-order)

| z | Surface | Process | Layer-shell | Notes |
|---|---|---|---|---|
| 0 | `os-backdrop` (NEW) | os-backdrop binary (sctk + wgpu) | Background, 4 anchors, `exclusive_zone -1`, KeyboardInteractivity::None, empty input region | Talks only to os-shell (NDJSON IPC) and to Hyprland socket2 |
| 1 | `os-desktop` | os-shell (GPUI) | **Bottom** (was Background), `WindowBackgroundAppearance::Transparent`, transparent root | Redraw on demand |
| 2 | app windows | os-term, os-files, os-settings, firefox | normal | |
| 3 | `os-dock-glass` (Full) / `os-dock` (Lean) | os-shell | Top, Transparent, anchor BOTTOM only, width `min(screen_w, 960)` | The namespace is chosen at shell start from `look().tier`, because a GPUI namespace cannot change after the window is created |
| 4 | `os-present` (NEW, user-opened) | os-shell | Overlay, 4 anchors, Exclusive, Transparent | Releases Exclusive after 120 s without input |

- **Why os-desktop moves to Bottom:** inside one layer, stacking follows creation order, so a restarted backdrop would cover the desktop. Using different layers fixes the order.
- GPUI passes `set_opaque_region(None)` for non-Opaque windows (verified in gpui-pre-linux wayland/window.rs ~L2490–2545).

### 2.2 Tiers: one decision used everywhere

`proto/os-ui/src/look.rs`:

```rust
pub enum Tier { Full, Lean }
pub enum Backdrop { Gpu, Cpu, Still, Absent }
pub struct Look { pub tier: Tier, pub reduce_motion: bool, pub backdrop: Backdrop }
pub fn look() -> Look            // cached; invalidate() on settings.json mtime change or a backdrop "hello"
```

Resolution order:
1. Env `OS_LOOK=full|lean`.
2. `~/.config/os/settings.json` `"look": "auto"|"full"|"lean"`.
3. `$XDG_RUNTIME_DIR/os/gfx-tier`: `gpu` → Full, `cpu`/`still` → Lean. An adapter counts as a GPU only when `get_info().device_type != DeviceType::Cpu`.
4. Fallback: any `/dev/dri/renderD12[8-9]|13[0-5]` → Full, otherwise Lean.

Reduce motion:
- `reduce_motion` comes from settings.json `"reduce_motion": true` or `OS_MOTION=off`.
- When it is set, the shell applies `cx.set_reduce_motion(true)` (verified, app.rs:1442).

`main.rs::idle_fps()` is deleted. Idle fps is now `Full => 30, Lean => 12`, and `OS_IDLE_FPS` is still honoured.

**The same tier drives:**
- backdrop pacing (§3.6)
- the G2 alpha and the dock namespace (§4)
- desktop pacing (§6.4)
- the pointer-split bevel (§5)
- the presentation transitions (§8.5)

Every feature in this spec states its Full and its Lean behaviour.

---

## 3. The light field (`os-backdrop`)

### 3.1 Crate `proto/os-backdrop`

Dependencies, verified by `cargo check` in WSL (rustc 1.100.1):

```toml
smithay-client-toolkit = { version = "0.21.1", default-features = false, features = ["calloop"] }
wayland-client = "0.31"
wgpu = { version = "30", default-features = false, features = ["std","vulkan","gles","wgsl"] }
raw-window-handle = "0.6"
pollster = "0.4"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

**Surface:**
- `LayerShell::create_layer_surface(qh, surface, Layer::Background, Some("os-backdrop"), None)` with all 4 anchors, `set_exclusive_zone(-1)`, `set_keyboard_interactivity(None)` and an empty input region.
- If `zwlr_layer_shell_v1` is absent, the backdrop **exits with code 3**.

**Present mode:**
- Use `PresentMode::Mailbox` when the surface capabilities include it, else `Immediate`, else `AutoNoVsync`. **Never use Fifo.**
- Mesa's Wayland WSI blocks inside Fifo while frame callbacks stop arriving.
- Pacing comes from the app's own `wl_surface.frame` callback, as in sctk's `examples/wgpu.rs`.

**Threads:**
- The IPC accept/read loop runs on its own thread and feeds a `calloop::channel`.
- `hypr_events.rs` (socket2) runs on its own thread too.
- The render thread never blocks the IPC.

**Probe:**
- Prefer a non-CPU adapter (tier `gpu`). With only llvmpipe, the tier is `cpu`. If wgpu fails, the tier is `still`.
- Before writing `gfx-tier` and `backdrop.sock`, call `create_dir_all($XDG_RUNTIME_DIR/os)`.

**Scale** (all field px values are **logical**):
- **Lean:** render the composite at logical size with `buffer_scale 1`, and let Hyprland upscale. The field texture is logical/6.
- **Full:** render at physical size through `wp_fractional_scale_v1` plus a `wp_viewporter` destination (both in sctk).

**Still tier:**
- A `wl_shm` XRGB8888 buffer, computed once on the CPU at screen/6 and upscaled, with grille dots drawn on top.
- It is recomputed only on a state change.

**Environment:** `os-shell-start` launches os-backdrop with `LP_NUM_THREADS=2`, which limits only this process's llvmpipe pool. W24 may lower it to 1.

### 3.2 Uniforms

The uniform block is 80 bytes and holds:
- `res`, `time`, `flow`
- `pools[4]` (each: centre, half-size, alpha)
- `ice` (0..1, P4 only)
- `ripple_origin`, `ripple_phase`, `ripple_amp`
- `ring_t`
- `floor_y`
- `dim`

There is no colour index.

### 3.3 Field pass (logical/6 into an `Rgba16Float` texture)

- **R = L** = the sum of 4 anisotropic Gaussians `a·exp(-(dx²/sx² + dy²/sy²))`, multiplied by `(1 + 0.12·(fbm2(uv·1.1 + warp) − 0.5))`.
  - fbm2 has 2 octaves, warp ≤ 0.6, and it advances at `time·flow`.
  - There are no filaments.
- **G = P4 share of L**, used only for the ice tint.
- **B = ripple** = `0.04·max(0, cos(2π(d/180 − 0.8·t)))·exp(−d/600)·ripple_amp`, plus the reply ring `exp(−(d − ring_t·1.6·H)²·k)·(1 − ring_t)`.

### 3.4 Composite pass

- **Base:** a vertical gradient from `#0b0c0e` to `#040405`.
- **Pools:** `+ L × #b4b4b4`, and on the P4 share `+ G·L·ice × (#949ea8 − #b4b4b4)`. Peak composite luminance is ≤ 0.25.
- **Grille:** pitch 24, dot diameter `1.5 + 1.0·√L` with a 0.75 px smoothstep edge, white alpha `0.035 + 0.10·L + B`.
- **`floor_y`:** when it is set, only that row of the grille shows.
- **`dim`** multiplies everything above the base.
- **Last:** a 4×4 Bayer ordered dither of ±0.5 LSB before the 8-bit store.

**Pools** (in fractions of the output, logical px):

| Pool | Idle α | Centre | Box | Drift | Periods |
|---|---|---|---|---|---|
| P1 KEY | **0.09** | (0.22w, 0.18h) | 0.55w × 0.45h | (0.04w, 0.03h) | 83 s / 61 s |
| P2 FILL | 0.045 | (0.80w, 0.84h) | 0.50w × 0.40h | (0.03w, 0.04h) | 71 s / 53 s |
| P3 ROAM | 0.035 | (0.55w, 0.45h) | 0.35w × 0.30h | (0.08w, 0.06h) | 47 s / 59 s |
| P4 AGENT | 0.05 | (0.5w, h − 60) | 420 × 180 | driven by agent state | |

- Drift applies **on Full only**. On Lean the pools sit at their centres; see §3.6.
- There is no pointer parallax.
- Springs inside the backdrop:
  - DRIFT (k 12, c 7) for positions and sizes
  - FIELD (k 36, c 12) for alphas, `dim`, `flow` and `ice`

### 3.5 State map

| State | Pools | Grille | Other |
|---|---|---|---|
| idle | as in the table; `ice` 0 | static | **No periodic glint.** One glint (P4 0.05→0.07 for 600 ms, in sync with the orb glint) when the field returns to idle, then at most once per 60 s, and only while the shell is in front |
| listening | P4 α 0.09; `ice` → 1 | static | no per-key reaction |
| thinking | P1–P3 to 70%; P4 α 0.11, width 720 | **3 ripple rings, then steady** (P4 bright, no new rings) until a tool call | Full: `flow` ×2 |
| tool | P4 travels to `focus` (ghost tile centre) over about 1.5 s | one ring per tool call (≤ 1/s) | |
| reply | pools go home; `ice` → 0 | one reply ring, 1.4 s | |
| alert | all pools to 60%; `flow` 0 | off | no red in the field |
| offline | `dim` 0.4 | frozen | |
| stage | pools to 30%; P1 placed by the slide's `light` | floor line only | |
| covered | | | 0 fps (§3.6) |

### 3.6 Frame pacing

The backdrop draws only when **both** hold:
- the `wl_surface.frame` callback has fired
- `now − last ≥ 1/fps`

| Tier | Idle | State change / ring | Thinking/tool | Covered | Battery |
|---|---|---|---|---|---|
| gpu (Full) | 30 fps drift | 60 fps for ≤ 2 s | 30 | **10** | 20 |
| cpu (Lean), **default** | **0: the field is still** | re-render the field once; grille ripple/ring stepped at **4 fps** for the ring's lifetime only | 4 fps during rings, 0 when steady | 0 (one final frame) | same |
| cpu (Lean), optional stop-motion | 2 fps (time in 0.5 s steps) | same | same | 0 | 0 |
| still | 0 | 1 re-render | 0 | 0 | 0 |

- **On Lean, stepping happens only on discrete grille dots.** Soft gradients never step, because stepped gradients read as stutter.
- W24 enables Lean stop-motion (`OS_BACKDROP_LEAN_IDLE_FPS=2`) only if the measured budget holds.

**Cover detection lives in os-backdrop** (`hypr_events.rs`, with no round-trip to the shell):
- It listens on socket2 for `openwindow`, `closewindow`, `workspace`, `activewindow` and `fullscreen`.
- On each event it queries `hyprctl activeworkspace -j` for `.windows`, `.hasfullscreen` and `.monitor`. Socket2's `fullscreen>>1` does not name an output.
- **Lean:** `windows > 0` on this output's active workspace → render one final frame, then 0 fps.
- **Full:** windows → 10 fps; `hasfullscreen` → 0.
- Reason: every window floats at 1280×820 (rule `os-float-all`), so the draft's "> 95% covered" rule would almost never fire.
- A `cover` IPC message from the shell remains only for the session lock.

**Budget method:**
- Measure CPU time from `/proc/<pid>/stat` utime+stime over 60 s, never wall time. llvmpipe spreads one frame over all of its threads, so 9.3 ms of wall time can be about 37 ms of CPU.
- Hyprland's recomposite for each backdrop frame is measured separately (`remote-hypr-perf.sh`).
- The Lean caps are re-derived from both figures in W24.

### 3.7 IPC

- Transport: `$XDG_RUNTIME_DIR/os/backdrop.sock`, unix SOCK_STREAM, NDJSON, several clients allowed.
- For each message kind the latest one wins, coalesced per frame.
- `os-backdrop ctl '<json>'` is available for scripts.

```jsonc
// client -> backdrop
{"t":"state","mode":"idle|listening|thinking|tool|reply|alert|offline|stage"}
{"t":"focus","x":0.31,"y":0.22}          // P4 target (ghost tile), or null
{"t":"ring","x":0.5,"y":0.95}            // reply ring origin (orb centre)
{"t":"light","preset":"rest|key_left|top|right|low|center|stage","intensity":0.3-1.0,"ttl_s":0-600}
{"t":"stage","on":true,"floor_y":0.86}
{"t":"lock","locked":true}
{"t":"ping","id":7}                      // the backdrop answers {"t":"pong","id":7}; used in acceptance tests
// backdrop -> client
{"t":"hello","tier":"gpu|cpu|still","adapter":"…","fps":30}
```

The `ptr` and `tap` messages from the draft were removed (D20).

**os-shell client** (`proto/os-shell/src/backdrop_client.rs`):
- A writer thread with an mpsc channel and reconnect backoff from 250 ms to 5 s.
- When the backdrop is absent, the client drops messages silently.

### 3.8 Hyprland (`image/rootfs/etc/os/hypr/hyprland.lua`)

```lua
hl.config({ decoration = { blur = {
  enabled = true, size = 7, passes = 3, noise = 0.0, contrast = 1.0, brightness = 0.6,
  vibrancy = 0.0, vibrancy_darkness = 0.0, new_optimizations = true, xray = false,
  popups = true, popups_ignorealpha = 0.3 } } })
hl.layer_rule({ name = "os-dock-glass", match = { namespace = "^os-dock-glass$" }, blur = true, ignore_alpha = 0.3 })
hl.layer_rule({ name = "os-backdrop",   match = { namespace = "^os-backdrop$" },   no_anim = true })
hl.layer_rule({ name = "os-desktop",    match = { namespace = "^os-desktop$" },    no_anim = true })
hl.layer_rule({ name = "os-present",    match = { namespace = "^os-present$" },    no_anim = true })
hl.bind("SUPER + Escape", hl.exec("os-ctl /present-stop"))   -- exact bind syntax per the existing file
```

- Blur costs nothing when no surface matches. On Lean the dock is `os-dock`, so nothing is blurred.
- There is no Lua tier probe and no `hyprctl reload`.
- **W10, day 1:** use `hyprctl layers -j` and `hyprctl getoption decoration:blur:enabled` to check that `hl.layer_rule` exists on a running 0.57 and accepts `blur`, `ignore_alpha` and `no_anim`. If it does not, fall back to the documented string rule form.
- Update the header comment that says "no blur".
- `vibrancy = 0` keeps the image mono.
- Do not use GPUI `WindowBackgroundAppearance::Blurred`; it is a no-op on Hyprland.

### 3.9 Startup (`image/rootfs/usr/local/bin/os-shell-start`)

- Start os-backdrop **only inside the `HYPRLAND_INSTANCE_SIGNATURE` branch**. The cage fallback has no layer-shell.
- Launch it as `( while :; do LP_NUM_THREADS=2 os-backdrop; rc=$?; [ $rc = 3 ] && break; …backoff 1 s, ≤ 5/min, then OS_FORCE_STILL=1… ; done ) &`, before the os-shell loop.
- os-shell connects lazily.

---

## 4. Materials

### 4.1 Tokens (`proto/os-ui/src/style.rs`)

Changes to the existing tokens:
- `muted()` → `0x9a9da3`
- `faint()` → `0x5a5d63` (decorative only)
- `text()` stays `0xf2f2f2`
- `red()` stays `0xff2a1a`

The theme layer (`os-theme`) owns `text`, `muted`, `faint`, `accent`, `font_*` and `radius`. W1 routes the new defaults through it. Glass, field and motion tokens are not theme keys.

```rust
pub struct Glass { pub fill: Rgba, pub fill_hover: Rgba, pub fill_dense: Rgba, pub edge: Rgba, pub edge_lit: Rgba,
                   pub bevel_l: Rgba, pub bevel_r: Rgba, pub tint: Option<Rgba> }
pub fn g1() -> Glass; pub fn g2(tier: Tier, agent_active: bool) -> Glass; pub fn g3() -> Glass;
pub fn ceramic() -> Glass; pub fn solid() -> Rgba /*0x0f0f0fff*/; pub fn plate() -> Rgba /*0x0b0b0cff*/;
pub fn scrim() -> Rgba /*0x0000008c*/;
pub fn dot_off_glass() -> Rgba /*0xffffff0f*/; pub fn dot_off_lens() -> Rgba /*0xffffff0a*/;
pub fn dot_off_ceramic() -> Rgba /*0x0000001a*/; pub fn glyph() -> Rgba /*0xf2f2f2e6*/; pub fn flash() -> Rgba /*0xffffffff*/;
pub const RADIUS: f32 = 16.0; pub const RADIUS_PANEL: f32 = 20.0; pub const RADIUS_BODY: f32 = 24.0;
pub const DISPLAY: f32 = 48.0; pub const HERO: f32 = 88.0;
```

| Material | fill | hover | dense | edge | edge_lit | bevel L→R | shadow |
|---|---|---|---|---|---|---|---|
| **G1** smoked acrylic | `101113b8` (0.72) | `141518c7` | `0f1012f0` | `ffffff12` | `ffffff26` | `ffffff2e` → `ffffff0f` | only while dragging: (3,14) blur 28 α0.55 on Full, a 2 px offset quad on Lean |
| **G2** Full (`os-dock-glass`) | `16171abd` (0.74) + blur | `1b1c20c7` | | `ffffff1a` | `ffffff2e` | `ffffff38` → `ffffff14` | (4,18) blur 40 α0.45 |
| **G2** Lean | `121315eb` (0.92) | `17181beb` | | same | same | same | none |
| G2 ice (agent active only) | overlay `d6e2f00f` | | | | | | |
| **G3** lens | `ffffff08` | `ffffff0d` | | `ffffff1f` + inner ring inset 3 px `ffffff0d` | `ffffff33` | `ffffff40` → `ffffff00` | orb well (0,4) blur 10 α0.6 on Full, none on Lean |
| **PLATE** (stage) | `0b0b0cff` | | | G3 double edge | | none | |
| **CERAMIC** | **`e8e8e6ff`**, ink `0x111111` | | | `ffffffff` | | `ffffffcc` | none |
| **SOLID** | `0f0f0fff` | | | `ffffff12` | `ffffff26` | G1 bevel | none |

**Removed from the draft:** the G1 sheen overlay, the G1 and G2 inset shadows, the G3 double edge everywhere except the stage plate, and grain.

**GPUI mechanics** (verified in gpui-pre 0.3.15):
- **Bevel:** a 1 px absolute div inset by the radius, background `linear_gradient(90., linear_color_stop(l,0.), linear_color_stop(r,1.))`. Gradients have 2 stops only.
- **Hatch:** `pattern_slash(hsla(0,0,1,0.05), 1.0, 6.0)`, used only on the building ghost.

### 4.2 Material decision table

| Content | Material |
|---|---|
| Numbers, status, short labels | G1 |
| More than 4 prose lines, code, tables over 6 rows, lists over 4 items | SOLID, decided by `os_genui::material_for(spec)` (W18) unless `material` overrides it |
| The single most important fact today | CERAMIC. **Opt-in by the agent only, never the clock by default.** At most 1 per 6 tiles. Lint: never on a tile that updates more often than every 10 min. |
| Surfaces the agent speaks through (dock, caption tab, chips, menus, @picker, permission keys) | G2 |
| Things that hold: the orb well, keycap wells | G3 |
| The stage | PLATE |
| Glass over app windows on Lean | G2 (0.92). Never G1. |

### 4.3 Ink on glass

- Unlit dots use `dot_off_glass()`, `dot_off_lens()` or `dot_off_ceramic()`.
- Lit dots are `f2f2f2`. Changed dots flash `flash()` for 450 ms (§0.1).
- TITLE 24 uses `FontWeight::MEDIUM`. No weight below 400 is used on glass.
- Worst case under P1 at 0.09 through G1 at 0.72 is about `#141517`, so muted text stays at about 6.8:1. W13 re-checks this with the `CONTRAST` lint.
- The G2 Full requirement over a white web page is muted text at ≥ 4.5:1 (W10 acceptance).

---

## 5. Light model, shape, ornaments

### 5.1 Effects budget (normative)

**Every surface may carry at most two light effects at rest.** The fill and the 1 px edge do not count. Counted effects are the bevel, the shadow, the tint, the hatch, the Glyph strip and the double edge.

| Surface | Effect 1 | Effect 2 |
|---|---|---|
| G1 tile | top bevel | Glyph strip (event only) or hatch (ghost only) |
| G2 island | top bevel | ice tint (agent active) |
| G3 well | double edge (plate only) or recessed shadow (orb, Full) | |
| CERAMIC | top bevel | |

A transient while an action plays (press, drag, data sweep) may add one more. W13 and W14 acceptance include a screenshot review against this table.

### 5.2 Light model

- One key light, at 11 o'clock. Bevels are brighter on the left.
- Shadows exist only while dragging, the detail panel, and the G2 island on Full. They fall down-right, with `offset_x = 0.2·offset_y`.
- Orb dots: `a += 0.08·(-x).max(0)`.
- Specular is the only chrome.

### 5.3 Hover

Hover is instant and applies to the hovered tile only:
- **Both tiers:** the edge goes to `edge_lit`.
- **Full:** the bevel splits at the pointer x into two 1 px divs, peaking at `ffffff4d`. The desktop is notified when `(hovered_id, u quantized to 1/32)` changes.
- **Lean:** the bevel goes to a uniform `ffffff4d`, notified only when `hovered_id` changes.
- There is no proximity light, no parallax and no magnetic offset.

### 5.4 Shape

**Radii:**

| Element | Radius |
|---|---|
| Modules | 16 |
| Detail panel | 20 |
| Dock body, stage plate | 24 |
| Keys at 44–48 px | 12 |
| Keys at 22 px | 6 |
| Index keycap | 4 |

Every growing shape uses `r = min(target_r, h/2, w/2)`. A bud is a pill and becomes a module as it grows.

**Icons:**
- A 9×9 dot grid via `dotmatrix::dot_icon(rows: [u16; 9], dot, on, off)`.
- Consts: TERMINAL, FILES, SETTINGS, BROWSER, AGENT.
- The notification is a red dot at cell (8, 0), meaning R1.

**Keycaps:**
- Glass key: fill `ffffff0d`, edge `ffffff1a`, bevel `ffffff33`.
- Pressed: fill `ffffff05`, no bevel, +1 px travel (tiles +2 px) on Full, instant on Lean.
- **Ceramic key:** the one primary action per view.

### 5.5 Glyph strip

The strip is the top bevel. It is 1 px tall (2 px while active), in `glyph()`, and has no glow.

| Event | Strip behaviour |
|---|---|
| Data changed | A 48 px segment sweeps across the tile bevel in 300 ms, stepped in 6 frames on Lean |
| Tool running | A 64 px segment ping-pongs on the dock bevel every 1.2 s |
| Progress | The dock bevel fills left→right |
| Alert / permission | A **red** segment pulses 3 steps of 300 ms, then stays static. After 20 s it steps once more, silently. |

### 5.6 Ornaments (kept)

1. The `pattern_slash` hatch, on the building ghost only.
2. Capsule segment rows (6×3 px, gap 3): current `f2f2f2`, past `f2f2f280`, future `ffffff26`.
3. **The tool-progress ring:** one static `f2f2f2` hairline arc at 1.35× the orb radius. It exists only while a tool runs, and the filled arc is the progress.

**Removed:** the counter-rotating orbit hairlines. They read as an atom logo or a sci-fi HUD.

---

## 6. Motion

### 6.1 Core (`proto/os-ui/src/motion.rs`)

Types:
- `Spring { s: gpui::SpringState, target, p: Preset }` with `to / snap / kick / get / step(dt, reduce) -> bool`.
- `RectSpring { x, y, w, h, r }`, whose `step` is a non-short-circuit OR over all five springs.
- `Clock`: dt clamped to 0.1 s. The first step after idle uses 1/60 s.
- `pub trait Animated { fn step(&mut self, dt: f32, reduce: bool) -> bool }`. Desktop, Orb, Menu, Island and Present implement it.

The maths is `gpui::SpringConfig::step` / `is_settled` / `step_ramp` (verified, spring.rs; re-exported at gpui.rs:144).

**Presets** (mass 1):

| Preset | k | c | ζ | Used for |
|---|---|---|---|---|
| SNAP | 1400 | 74.8 | 1.00 | press, light intensity, content opacity |
| PRESS | 900 | 37.2 | 0.62 | release/drop settle |
| SLAB | 900 | 54.0 | 0.90 | menu highlight slab |
| POP | 600 | 35.3 | 0.72 | menus, chips, ghost→tile |
| MORPH | 380 | 32.0 | 0.82 | dock↔input, island segments |
| CLOSE | 420 | 41.0 | 1.00 | anything collapsing |
| OPEN | 260 | 26.0 | 0.81 | tile→detail, deck tile→stage (Full) |
| LAYOUT | 300 | 31.9 | 0.92 | grid reflow, `arrange`, scrim |
| DATA | 500 | 44.7 | 1.00 | number roll, bars |
| SCROLL | 220 | 29.7 | 1.00 | wheel (`step_ramp`) |
| LEAN | 120 | 21.9 | 1.00 | orb attention, cadence |
| BREATH | 900 | 21.0 | 0.35 | **the submit kick only** |

- Epsilons: 0.25 px, 0.002 for 0..1 values, 0.001 rad.
- **Fx bus** (`proto/os-ui/src/fx.rs`):
  - `Shell::fx(Fx, Option<(f32, f32)>)` pushes onto `desk.fx_queue`, and visuals and sounds read the same bus.
  - Sounds attach only to STEP events.
  - The enum is unchanged from the draft except that `Hover` is removed.

### 6.2 Grammar

| Rule | Covers |
|---|---|
| Geometry springs | rects, the Island, detail, menus, plate (Full), slide shared elements (Full) |
| Content steps | print-in (6 × 30 ms), dot flashes, alert pulse, slide content, every Lean full-screen transition |
| Input is instant | hover, press colour, keycaps |

### 6.3 Single piece: the Island (`proto/os-shell/src/island.rs`)

The Island is an ordered stack of touching segments, bottom to top:

`Dock` → `Caption` → `Tray` → one of `{Picker 380, Settings 560, OrbMenu 248, AppMenu 248, Permission}`

Each segment has `RectSpring`, `presence` and `attach` (gap 0 → 8 px when detaching).

**Silhouette: one path, one fill, one stroke.**
- Build **one** `PathBuilder::fill()` path that contains:
  - the rounded-rect outline of the union of all segments
  - the concave fillets at each join, with `r = min(10, |Δw|/2)`, using `arc_to`, or `cubic_bezier_to` with kappa 0.5523
- Paint it with **one** `window.paint_path(path, g2.fill)`.
- Draw the edge as **one** `PathBuilder::stroke(px(1.))` over the same outline.
- There are no per-segment quad borders and no stacked translucent primitives, so the doubled-alpha seam cannot happen.
- The ice tint is the same path, painted a second time in the tint colour (one extra layer, uniform). The bevel is a gradient quad on the top segment only.
- **Lean alternative:** G2 is 0.92 there, so segments may be stacked quads without the seam showing. Use this only if the path spike fails.
- **W14 day-1 spike:** render the path on llvmpipe and on a GPU and check edge antialiasing. gpui-pre-wgpu pipelines use sample_count 1, so paths are not MSAA'd *(review)*.

**Content:**
- Laid out at its final size inside `overflow_hidden`, anchored to the bottom.
- Opacity is a SNAP spring that starts at 60% of the size travel.
- Closing: the opacity goes to 0 in 80 ms, then the size collapses (CLOSE).

**Detaching:**
- The gap opens and the fillets shrink.
- On Full there is a 160 ms neck. **The fillets run on Lean too**; only the neck is dropped.

**Caption tab:**
- It grows from the dock top and reads "01 THINKING" plus a dot-matrix timer.
- It replaces the floating "AGENT os_render_ui" bubble.

`desk.hit` = the union of the segments' current ∪ target rects.

**Dock ↔ input:**
- `dock.w` uses MORPH out and CLOSE in.
- The orb shrinks from 76 to 44.
- The app keys fade with SNAP. On Full they stagger 0/16/32 ms.
- The input text appears at 70% of the width travel. The caret is solid and moves with SLAB.

**Submit (the "swallow"):**
1. The text fades (80 ms).
2. The width closes (CLOSE).
3. The orb plays `pulse_ring()` with a **BREATH kick of +120**, the only BREATH use.
4. The caption tab buds out (POP).

**Desktop:**
- Context menus are mini-islands that grow from the pointer (POP), with one shared highlight slab (SLAB).
  - The danger row's slab has a red left edge (R3), shown only while hovered.
- Tile→detail: one RectSpring (OPEN on Full; 30 Hz on Lean, **capped at 300 ms**). The close target is read **live** from `desk.rects[id]`.
- While a detail view is open, the island collapses and the caption reads `04 · OPEN`.

### 6.4 Frame pacing

- W0 adds a stub `fn animating(&mut self, dt: f32) -> bool` on Desktop, Orb, Menu, Island and Present. `surfaces.rs` ORs the stubs together. W10 owns only the timer and RAF policy, and each package fills in its own `animating`.
- **Full:** `window.request_animation_frame()` while anything moves.
- **Lean:**
  - A `cx.spawn` timer at 33 ms while springs move, used only for **one surface at a time** (dock/island, menu, or tile→detail ≤ 300 ms).
  - Every full-screen multi-element transition is stepped (D14).
  - There are no shadows.
- **Reduce motion:** springs snap and steps remain.

### 6.5 Cost rules

1. The orb is one `canvas()` that paints 150 dots with `paint_quad`.
2. The dock surface is `min(screen_w, 960)` wide.
3. The Island is one path.
4. Hover notifies follow §5.3.
5. Content is laid out at its final size.

### 6.6 Reactivity (actions only)

**Orb (`orb.rs`):**
- **Attention:** `lean_x/lean_y` (LEAN) toward the ghost tile, else the caret. It never follows the free pointer.
  - `tilt = 0.42 + 0.22·lean_y`
  - `phase += 0.35·lean_x`
- **Cadence:** the EMA of keys per second, smoothed by LEAN, drives the spin `0.3 + clamp(cadence/8)`. There is no per-key kick.
- **BREATH:** submit only.
- **Lean:** lean updates on the idle tick.

**Keystroke:** one channel only, the key-click sound when `sound.keys = true`. Otherwise it gives no feedback beyond the glyph appearing.

**Press physics (Full):** down: y+2, w−2 (SNAP). Release: a PRESS kick of −40 px/s.

**Data:**
- Numerals roll per digit (DATA). On Lean they take 2 steps.
- Removing a tile collapses it into its index keycap (CLOSE), then the grid reflows (LAYOUT).

---

## 7. Sound

### 7.1 Principles

- A sound means something or it does not play. There are **no hover sounds and no loops**.
- The **default mode is `quiet`**.
- The voices are:
  - *Machined* (main): dry unpitched noise clicks under 30 ms and short FM blips.
  - *Glass* (exception): bells with partials 1 / 2 / 3.01 / 4.17 and a small room, used only for reply, permission, notify and birth.
- Pitched cues are in D major pentatonic. **The error is the only out-of-key sound.**
- Tile events are panned to the tile's x position.

### 7.2 Engine (new crate `proto/os-sound`)

| File | Contents |
|---|---|
| `synth.rs` | primitives |
| `bank.rs` | `enum Cue`, `render(cue, sr)`, and `TARGETS`, **the single source of the cue count** |
| `player.rs` | the mixer |
| `gate.rs` | rate limiting and policy |
| `bin/os-sound.rs` | `render <dir>` / `play <cue>` |

**Bank:**
- Synthesized at startup at the device's sample rate. There are no asset files.
- Reference recipes: `C:\Users\Cnr\AppData\Local\Temp\claude\2c12a69fc8d474ba\b6dedcd9-2d2e-426e-9804-ef56fa89925d\scratchpad\snd\gen\src\main.rs`. They must be revised to the §7.3 palette.

**Normalisation:**
- Cues ≥ 400 ms: LUFS-M (BS.1770).
- Shorter cues (clicks, ticks, pips): K-weighted peak RMS over a 50 ms window, with targets in dBFS.

**Playback:**
- `cpal = { version = "=0.18.2", default-features = false, features = ["pulseaudio"] }`.
- Host order: Pulse → ALSA → null.
- It runs on a dedicated thread, never the GPUI thread, with `BufferSize::Fixed(256)`.

**Mixer:**
- 8 voices with priorities Attention > Agent > Ui > Micro, stealing with a 3 ms fade.
- Constant-power pan clamped to ±0.4.
- Soft clip above −6 dBFS.
- The stream opens lazily and pauses after 20 s of silence.

**Gate:**
- A token bucket of 8/s with burst 4.
- At most **one** tool cue per turn.
- Micro and Ui cues are suppressed while a window is fullscreen.

**Settings:**
- `~/.config/os/settings.json` `"sound": {"mode": "quiet"|"full"|"off", "level": 0.7, "keys": false}`.
- The defaults are quiet and `keys: false`.

### 7.3 Palette

| Event | Cue | Character | Target | quiet | full |
|---|---|---|---|---|---|
| submit | `submit` | click + one FM blip D5 | −32 LUFS-M equivalent (peak RMS) | yes | yes |
| reply | `reply` | A5 then D6 glass + room | −30 LUFS-M | **only if the turn took > 1.5 s AND the dock is not focused** | if > 1.5 s |
| permission | `permission` | D5 F#5 A5 glass | −28 LUFS-M | yes, **once (no re-chime)** | yes, once |
| error | `error` | B4 → G#4 square, LP 1.8 kHz, out of key | −30 | yes (≤ 1/3 s) | yes |
| notification | `notify` | E5 + B5 glass | −30 | yes (≤ 1/10 s) | yes |
| boot | `birth` | **3 notes, ≤ 1.2 s**, glass | −26 | yes, once per boot | yes |
| first tool call of a turn | `tool` | one muted unpitched tick | −44 dBFS RMS | no | yes |
| tile print | `tile_print` | **one** tick, panned | −40 dBFS RMS | no | yes (≤ 3 per batch) |
| dock ↔ input | `dock_open` / `dock_close` | short machined swish | −36 | no | yes |
| menu open / select | `menu_open` / `menu_select` | click | −40 dBFS RMS | no | yes |
| drag lift / snap / drop | `drag_*` | unpitched clicks | −40 / −48 / −38 dBFS RMS | no | yes (snap ≤ 12/s) |
| attic in / out | `attic_in` / `attic_out` | drawer click | −38 | no | yes |
| key press | `key_a/b/c`, `key_space`, `key_back` | "tk" | −46 dBFS RMS | only if `keys` | only if `keys` |
| volume key | `vol_tick` | tick | −40 | yes | yes |
| slide change | `slide` | page click | −40 dBFS RMS | presentation only | presentation only |

**Removed:** `data_changed` (and every clock sound), `think_start`, the `tool_0..4` arpeggio, the six-tick print plus its ding, and the permission re-chime.

**Acceptance:** a scripted 10-tool turn in default mode produces **at most 3 sounds** (submit, plus optionally reply and permission).

### 7.4 Image and testing

- Packages: `pipewire wireplumber pipewire-pulse pipewire-alsa alsa-ucm-conf sof-firmware rtkit alsa-utils grim slurp wl-clipboard brightnessctl`. Several are already in `build-image.sh` *(review)*, so W6 adds only the difference.
- Run `systemctl --global enable pipewire.socket pipewire-pulse.socket wireplumber.service`.
- The cpal init retries for 10 s.
- The dev VM has no sound card, so audition on the Windows host with `os-sound render /mnt/drop/sounds`.

---

## 8. Agent-first: tools, grammar, creative quality

### 8.1 Renderer extraction (`proto/os-genui`)

- Modules: `render.rs`, `palette.rs`, `chart.rs`, `image.rs`, `pattern.rs`, `deck.rs`.
- `trait GenuiHost { body, set_body, changed_prev, on_prompt, image_path, lint, tier }`.
- `pub trait Measure { fn advance(&self, text: &str, size: f32, weight: u16, mono: bool) -> f32; fn line_height(&self, size: f32) -> f32 }`.
  - The shell and os-proof implement it with `window.text_system().shape_text(..)`.
  - Unit tests use `FixedMeasure` (0.55 em per glyph).
- `pub fn material_for(spec: &Value) -> Material` (owned by W18).
- os-shell and os-proof implement the host.

### 8.2 render_ui

**Root fields:**

```json
{ "material": "glass|solid|ceramic", "motion": {"appear":"print|grow|none","update":"roll|flash|none"},
  "salience": "ambient|normal|notable" }
```

**Catalog: 26 components.**
- **Existing:** Stack, Card, Heading, Text, Badge, Progress (+`style:"bar"|"segments"`), List, KeyValue, Table, Divider, Button, Metric (+`unit`, `trend`, `est`), Markdown (alias).
- **New:** Grid, Chart, Gauge, Display, Image, Quote, Code, Timeline, Steps, Callout, plus three **generative** components:
  - **`Pattern`** `{kind: "halftone|hatch|dotfield|rings", seed, density 0..1, focus:[x,y], reach}`
    - Deterministic, drawn as dots or lines in `canvas()`, grayscale.
    - It is the agent's illustration primitive. `rings` is concentric and static, a composition element rather than an orbit ornament.
  - **`Glyph`** `{bitmap: ["0011100", …], size: 9|16, scale}`
    - A large dot-matrix pictogram that the agent authors.
    - Lint: at most 16×16, at least 8 lit cells.
  - **`Shape`** `{items: [{line|arc|ring|rect, grid coords, weight 1|2}]}`
    - Hairline compositions on the 12-column grid, in `f2f2f2`, or one red item (R2).

**Common props:** `key`, `min`, `span`, `grow`. There are no colour props.

**Red** comes only from R2 sources. The renderer demotes a second red element to `text`.

**Numbers:** `est:true` renders a dot-matrix `~` prefix.

**Image:**
- `img()` + `object_fit(Cover)`. `tone: "mono"` (default) is grayscale with a Bayer 4×4 dither (`dither:false` for plain gray); `tone: "color"` keeps full color — the one deliberate exception to grayscale ink, for photos and cover art.
- `src` may be a `{{binding}}` (a new URL loads in the background; old pictures stay cached).
- Local paths are allowed under `~/Pictures`, `~/Documents` and `~/artifacts/<id>/assets`; player art as `file://` under `~/.cache` or `/tmp` (regular file owned by the user, ≤ 8 MB, must decode as an image, symlinks resolved first).
- https only, ≤ 8 MB, a 15 s timeout, and a cache at `~/.cache/os/img/<sha256>`.

**Button:** `prompt` (asks the agent) or `run` (an argv array the shell runs directly, no shell, never bound; allowlisted programs only — see `os-genui/src/action.rs`: playerctl, wpctl, pactl, brightnessctl, notify-send, xdg-open https, os-ctl, a safe hyprctl subset, our apps). After a run the tile's source refreshes at once; a failure shows a red dot for 3 s (NEEDS-YOU).

**Media source:** `{"media": true, "player": "spotify"}` polls `playerctl metadata` (1 s default; fast sources refresh only while the tile is visible and the desktop isn't covered) and yields `status, playing, title, artist, album, art, position, length, progress, elapsed, total, time, player, state, toggle`.

**Binding filters:** `fixed:N pct take:N tail:N pluck:key last max min sum abs sign day date`. An unknown filter passes the value through and lints a warning.

**Labels:** every uppercasing goes through `os_ui::i18n::upper(s, lang)`. For `tr`, it maps i→İ and ı→I before `to_uppercase()`. Dot-matrix rendering uses it too.

### 8.3 Lint, split by what can measure it

**Structural lint** (`os-mcp/src/spec.rs`, with no GPUI linked):

*Errors:*
- wrong prop type
- missing required prop
- enum out of range
- children on a leaf

*Warnings:*
- density budget by size
- more than 1 red element per tile or slide
- more than 1 ceramic tile per 6
- ceramic on a fast-updating source
- a label over 18 characters
- more than 4 prose lines on glass
- a Metric/Display value over 10 characters
- chart data with fewer than 3 or more than 200 points
- an `http://` image
- a Card at the root
- more than 40 words in a tile
- emoji (stripped)
- more than 4 component types in a 2x1
- the tile title repeated inside the spec
- **`UNSOURCED NUMBER`**: a Metric, Display or Chart value with no `source`, no user-named file and no `est:true`
- **`LANG`**: the stopword ratio over a fixed list of 60 en and 60 tr words shows the other language

**Measured lint** (only from `os-proof`, run as a subprocess with a 5 s timeout by `preview` and `create_deck`): `TRUNCATED`, `AUTO-SHRUNK`, `CONTRAST`, `DOTS FALLBACK`, `IMAGE FAILED`, `FILL`, `BALANCE`.

**Desktop lint:**
- more than 3 tiles of the same component type
- no hero tile
- ceramic count
- how red elements are spread
- density by row

**Deck lint:**
- no two adjacent slides with the same layout
- at least one bold move (`giant-number`, `full-bleed-dither`, `chart-hero`) per 4 slides
- the first and last slides are not lists
- not the same `light` on every slide
- no `number` or `image-full` slide in a deck of more than 8 slides
- fewer than 20% of slides use Display, Chart, a dithered image, Pattern or Glyph
- title > 8 words, statement > 12, list > 5 items
- `signature` is missing or not found in any slide

### 8.4 DESIGN_BRIEF

A constant of about 230 words is prepended to the `render_ui` and `create_deck` descriptions. The full guide comes from `get_design_guide{topic: "tile"|"desktop"|"deck"}`. The `deck` topic returns **3 worked example decks (en and tr) as JSON**.

```
DESIGN BRIEF — this OS is an instrument in a room with light (Teenage Engineering x Nothing x early-2000s future).
1 One idea per tile/slide: one hero, one support line, details last.
2 Numbers are heroes: Metric/Display/Gauge with a short unit, never inside sentences.
3 NEVER invent numbers. Every value comes from a `source`, a file the user named, or is marked est:true.
4 Ink is grayscale. Red at most ONCE per tile/slide, only for the key datum or a warning.
5 Make visuals, not paragraphs: Pattern, Glyph, Shape, Chart, a dithered image. One bold move per view.
6 Materials: glass for numbers, solid is automatic for prose, ceramic only for today's most important fact.
7 Density: 1x1 = 1 number + 1 line; 2x1 <= 3 metrics; 2x2 <= 6 lines or 1 chart + 1 line.
8 Labels: short nouns. No emoji, no exclamation marks, no filler.
9 Give elements stable `key`s. Prefer live `source` over hardcoded values.
10 Write in the language the last tool result names (LANG: ..). Sound and motion are automatic.
11 After building anything non-trivial, call preview and fix every LINT line and the weakest slides it names.
```

**Language is read per call:**
- Every `render_ui` and `create_deck` result ends with `LANG: en|tr`.
- When the settings.json `lang` changes, os-mcp sends `notifications/tools/list_changed`.

### 8.5 Generative presentations

**Storage:**
- `~/artifacts/<id>/deck.json`, `assets/`, `thumbs/NN.png` and `view.json` (with `"kind":"deck"`).
- `history/NNN.json`: a ring of the last 30 versions (§8.7).

**Two-phase creation:**
1. **`create_deck {phase:"outline", title, audience?, length?, lang, arc, signature, slides:[{title, move}]}`**
   - `arc` is one line per slide, labelled hook / tension / evidence / turn / close.
   - `move` comes from `giant-number | full-bleed-dither | split-hatch | timeline | quote-ceramic | chart-hero | pattern | glyph | list`.
   - `signature` names the one bold move the deck is remembered for.
   - This phase renders a 2x2 **outline tile** (numbered titles plus the arc) and calls `offer_choices` [BUILD, SHORTER, MORE DATA, CHANGE ANGLE].
2. **`create_deck {phase:"build", id}`** runs only after the user chooses. It builds the slides, runs preview, and offers [PRESENT, EXPORT PDF, EDIT TONE].

**Slide model:**

```json
{ "id":"s2", "move":"giant-number", "layout":"title|statement|number|split|grid|chart|image-full|quote|list|free",
  "light":"rest|key_left|top|right|low|center", "transition":"morph|cut", "build":false, "notes":"…" }
```

**Layout** (`os-genui/src/deck.rs`, `fn layout(deck, &dyn Measure) -> Vec<SlideRects>`):
- Deterministic on a 1920×1080 logical canvas.
- Margins 120, 12 columns, gutter 24, baseline 8.
- **Type roles:**

| Role | Spec |
|---|---|
| kicker | mono 22, `03 / 12 · SECTION` |
| title | 88, Inter 600 |
| statement | 120 |
| body | 36 |
| caption | mono 18 |
| Display | dot matrix, about 420 px tall |

- **Every slide carries the system identity:** the mono kicker, capsule segments at the bottom centre, and at most one dot-matrix hero.

**Stage (os-present).** It opens only on a user action: the PRESENT chip, a user command, or `/present` from os-ctl. `play_deck` only puts the PRESENT ceramic chip in the tray.

Opening:
1. Switch to an empty workspace (`hyprctl dispatch workspace empty`). The previous workspace is restored on exit.
2. The desktop recedes: tiles go 24 px down at 0.96 scale with scrim 0.55. Full: LAYOUT, staggered 20 ms. **Lean: 2 steps.**
3. The backdrop gets `stage{floor_y}`.
4. The **PLATE** (`0b0b0c`, G3 double edge, 16:9, width `min(vw − 160, 1440)`, radius 24) appears. Full: it springs out of the deck tile's rect (OPEN). **Lean: it steps in, 3 × 40 ms.**
5. The island collapses and the remote strip grows at its rect: `[←] [→]`, a 44 px orb ("ask about this slide") and a notes tab.

Slide transitions:
- **Full:** shared `key` elements spring (MORPH). Content prints in and steps out. P1 travels to the slide's `light`.
- **Lean:** out in 2 steps, in in 3 steps of 40 ms. The light jumps.

Keys:
- → / Space / PgDn / Enter: next. ← / PgUp / Backspace: previous. Home and End. Digits + Enter: jump.
- **G:** overview. **N:** notes. **B:** black. Esc: exit.
- Mouse: the right two thirds of the screen = next, the left third = previous.

Safety:
- os-present **releases Exclusive** after 120 s without input.
- **SUPER+Escape → `os-ctl /present-stop`** always works, because compositor binds take priority.

**Presenter view (W20 spike).** `LayerShellOptions` has no output field.
- Check whether `WindowOptions.display_id` reaches `get_layer_surface` (gpui-pre-linux wayland/window.rs:169).
- If it does not, use a normal xdg window moved with `hyprctl dispatch movewindow mon:<n>`, or drop presenter view.

**Export:** `os-proof deck <id> --pdf <out>`.
- JPEG q88 pages, MediaBox 960×540.
- **An invisible text layer** on each page (text render mode 3 at the layout rects, Helvetica WinAnsi, with the Turkish letters mapped through `/Differences`), so the PDF is searchable.
- Also writes `<title>.notes.md`.
- An existing output file is moved into the attic first.
- pptx export comes later, if ever.

### 8.6 Self-review: `os-proof` and `preview`

`os-proof` is a separate binary.

`proto/os-proof/Cargo.toml`:

```toml
gpui = { package = "gpui-pre", version = "=0.3.15", features = ["test-support"] }
gpui_platform = { package = "gpui-pre-platform", version = "=0.3.15", features = ["wayland", "test-support"] }
gpui_wgpu = { package = "gpui-pre-wgpu", version = "=0.3.15" }
```

- `font-kit` is dropped; it is macOS-only.
- The text system is `gpui_wgpu::CosmicTextSystem::new(..)`, with Inter and the mono font loaded explicitly.
- It runs `HeadlessAppContext::with_platform(..).open_window(..)`, then `Window::render_to_image()` and `current_headless_renderer()`.

**Commands:**
- `os-proof tile <id> [--size 2x2]`
- `os-proof slide <deck> <n>`
- `os-proof spec --size 2x1 < spec.json`
- `os-proof deck <id> --pdf`
- `os-proof desktop`

Each prints a JSON report.

**`preview {target: "deck:<id>" | "tile:<id>" | "desktop"}`** always covers the whole target. It returns **structured text** for each slide or tile:
- element rects on the 12-column grid
- fill ratio
- the largest element's share of the area
- truncation or auto-shrink
- word count
- hero present
- measured lint

It then ranks the **3 weakest** slides or tiles with reasons.

- A PNG (≤ 1280×720) is attached **only when the ACP client advertises image support**.
- **There is no grim fallback.** Without os-proof, preview returns structural lint only.

### 8.7 OS tools (os-mcp)

**Tools:**
- `notify`, `remind` / `list_reminders` / `cancel_reminder`
- `windows`, `window`, `window_close`, `open`, `show`
- `offer_choices`, `set_light`
- `theme` / `theme_reset`
- `see_screen` (merged with `screenshot`; asks), `clipboard_read`, `clipboard_write`
- `save`, `save_anywhere`, `system`
- `get_design_guide`, `preview`
- **Desktop editing:** `arrange`, `desktop_snapshot`, `desktop_revert`, `history`, `revert`, `import_image`
- **Decks:** `create_deck`, `update_slide`, `get_deck`, `play_deck`, `export_deck`

There is no `sound` tool.

**Desktop editing:**
- **`arrange {order:[ids], sizes:{id:"2x1"}, groups:[{label, ids}]}`**
  - Writes `~/artifacts/.layout.json`, which the shell applies with one LAYOUT spring (W12 reads it).
  - Takes an automatic `desktop_snapshot` first.
  - Then shows `offer_choices` [KEEP, REVERT] for 10 s. If nothing is chosen, KEEP applies.
- **`desktop_snapshot` / `desktop_revert {snapshot}`** save and restore the layout plus every view.json, kept in `~/artifacts/.history/`.
- **History:**
  - `history {id}` and `revert {id, version}`. `revert` first pushes the current version into the ring.
  - render_ui and update_slide write to `~/artifacts/<id>/history/` and **no longer use the attic for edits**. The attic is only for removal.
- **Kinds:**
  - view.json carries `kind: tile|deck`.
  - render_ui rejects an id whose kind is deck unless it passes `replace_kind:true`.
  - remove_ui on a deck answers "`<id>` is a deck with N slides" and requires `kind:"deck"`.
  - list_ui prints the kind.
- **`import_image {path|url}`** copies the image into `assets/` and returns its dimensions plus a dithered preview path.

**Permissions** (they only mean something if bash and edit are hardened too):

*Tool asks:*
- `see_screen`, `clipboard_read`, `save_anywhere`, `window_close`, `theme_reset`
- `open` for non-https schemes or for executables outside the core app list

*`image/rootfs/etc/os/opencode.json`* is root-owned, and `OPENCODE_CONFIG` points at it:
- **bash ask:** `grim*`, `slurp*`, `wl-paste*`, `wl-copy*`, `pw-*`, `pa*play*`, `aplay*`, `ffplay*`, `sox*`, `hyprctl dispatch*`, `hyprctl keyword*`, and any command that names `~/.ssh`, `~/.gnupg` or `~/.config/opencode`.
- **edit deny:** `~/.config/opencode/**`, `/etc/os/**`, `~/.config/os/settings.json`, `~/.config/os/grants.json`.
- W23 checks whether the image's OpenCode reads the `permission` object or the `permissions` array.

*Grants are under OS control:*
- The shell answers ACP permission requests from its own `~/.config/os/grants.json`.
- ALWAYS writes there.
- os-settings → AGENT PERMISSIONS lists the grants, with a REVOKE key on each.
- The shell selects the `allow_once` / `allow_always` option kinds explicitly; it used to match `find("allow")`.

*Visible actions:*
- `clipboard_read` redacts secrets (high entropy over 20 characters, `sk-`, `ghp_`, `AKIA`, JWT) as `[REDACTED n chars]`.
- `clipboard_write` shows "COPIED · first 40 chars" in the caption tab for 4 s.
- os-settings shows the line "Screen sharing: sent to <model provider>".

**set_light:**
- `ttl_s` ≤ 600 outside a presentation, at most 1 call per 30 s.
- The light resets to `rest` on the next user prompt, or when a window covers more than 50% of the output.
- The result states the current preset and its expiry.

**Permission moment:**
- The field greys.
- **Red appears in exactly two places:** the orb, and the Glyph strip (a 3-step pulse, then static).
- The caption shows `f2f2f2` "ALLOW?".
- Keys: **ALLOW ONCE = the ceramic key**; ALWAYS and DENY are glass keys.
- One chime. After 20 s the strip steps once more, silently.

**Inbox commands:**
- `/notify`, `/choices`, `/light`, `/present <id> [n]`, `/present-next`, `/present-prev`, `/present-stop`, `/reminders-reload`
- `/sound <cue>` is os-ctl only.
- W0 adds all of these dispatch arms as no-ops.

---

## 9. Hero moments (acceptance storyboards)

### 9.1 Idle desktop

- **The field:** graphite with a cold key pool at the top-left and a dim one at the bottom-right. It is achromatic, and the grille is about 3.5% in the dark and about 13% under the pools.
- **The tiles:** smoked acrylic, each with one specular line that is brighter on the left. There is no ceramic tile unless the agent chose one.
- **Nothing blinks periodically.**
- **Hover tile 05:** the edge snaps to `edge_lit`.
- **21:30:00:** the changed clock dots flash white for 450 ms, the Glyph strip sweeps once, and **there is no sound**.
- **Quietness gate (Full):** a 60 s idle capture has a per-frame mean luminance change below 0.5 levels.
- **Budget:** Full = backdrop 30 fps, desktop 0. Lean = backdrop 0, desktop 0.

### 9.2 Agent thinking ("prepare a summary of my week")

- **Swallow:** the `submit` click plays. The caption tab buds out with "01 THINKING" and "00:01". P4 turns ice.
- **0–600 ms:** the room dims to 70% and P4 rises. **Three** rings cross the grille (stepped at 4 fps on Lean), then the scene holds.
- **render_ui:** the tool-progress ring appears around the orb. The grid springs apart and a hatched ghost appears. P4 glides to the ghost.
- **Tile arrives:** the print head steps in. In full mode one tick plays; in quiet mode, nothing. P4 returns home. The reply ring plays, and the `reply` chime too, only if the turn took more than 1.5 s and the dock is not focused. The ice fades.
- **Sounds in the whole turn:** ≤ 3.

### 9.3 Presentation ("prepare a presentation about Q4 plans")

1. The agent calls `create_deck {phase:"outline"}`. A 2x2 outline tile appears, and the chips offer BUILD / SHORTER / MORE DATA / CHANGE ANGLE.
2. The agent asks for, or reads, the user's Q4 data. Numbers without a source carry `~`.
3. BUILD runs `phase:"build"`, a 6x3 ghost labelled "DECK", and `preview {deck}`. The agent fixes the 3 weakest slides, then the chips offer PRESENT / EXPORT PDF / EDIT TONE.
4. PRESENT (a user click) runs the stage sequence. On Lean every full-screen step is stepped.
5. Slides use the kicker "01 / 12 · SECTION", title 88, at most one dot-matrix hero, capsule segments and at most one red element, all on an opaque plate.
6. Esc: the plate returns to its tile (springing on Full, stepped on Lean), and the room relights.

---

## 10. Implementation plan

### 10.0 Ground rules

- **Strict file ownership.** W0 creates every shared call site as a no-op.
- This work starts after the agents currently editing os-files, os-settings, os-term, image/rootfs (`os-theme`) and os-shell have landed. Packages marked ⚠ touch those areas.
- **Verification:**
  - Dev VM (Hyper-V, no GPU): `grim` screenshots, CPU-time measurement from `/proc/<pid>/stat`, and screen recordings with `wf-recorder` *if it is installed*, otherwise a `grim` burst.
  - Full behaviour is verified on a GPU laptop.

### 10.1 Packages

#### Phase A (serial)

**W0 · Seam refactor and hooks** (L) ⚠ os-shell

Splits:
- `main.rs` → `main.rs` / `surfaces.rs` / `inbox.rs`
- `desktop.rs` → `desktop.rs` / `tile.rs` / `expanded.rs` / `dock.rs` / `topbar.rs`

Creates stubs:
- `island.rs`, `present.rs` (`open/next/prev/stop` no-ops), `backdrop_client.rs` (`send` no-op), `fx.rs` (a working queue), `sfx.rs`

Also:
- Adds `animating()` stubs on Desktop, Orb, Menu, Island and Present, ORed together in `surfaces.rs`.
- Adds **all inbox dispatch arms** (§8.7) calling the stubs.
- Adds all i18n keys (§10.4).
- Adds the skeleton crates `os-genui` and `os-sound` and their path deps.
- Updates `os-ui/src/lib.rs` (look, motion, fx).
- **Red audit:** every `style::red()` call in `os-shell/src` is tagged with its ledger meaning, and the current non-ledger uses listed in §0.1 are changed.

Acceptance:
- Builds.
- A screenshot before and after differs only in the §0.1 red removals.
- `desktop.rs` and `main.rs` are each under 700 lines.
- `grep -c "fx("` ≥ 15.
- `grep -n "red()" proto/os-shell/src` shows a ledger tag on every line.
- `os-ctl /open`, `/edit` and a prompt still work.
- `os-ctl /present x` logs "present: stub".

#### Phase B (parallel after W0)

**W1 · Tokens** (S): `os-ui/src/style.rs`, §4.1 exactly, through os-theme.
- Acceptance: a unit test on the G1/G2/G3/ceramic/plate values; `os-theme get muted` still works.

**W2 · Motion + look** (M): `os-ui/src/motion.rs`, `look.rs`. Covers §6.1 (including `Animated` and `Clock`) and §2.2.
- Acceptance: t95 within ±15%; velocity kept on retarget; 60 Hz vs 30 Hz within 0.5 px at t = 0.3 s; the tier resolution test.
- Also records one Hyprland windowsIn trajectory and compares it with OPEN. The result goes into a comment in motion.rs, and if `speed` scales time, it is a recommendation for W10.

**W3 · GenUI extraction** (L): `os-genui/src/{lib.rs, render.rs, palette.rs}` and `os-shell/src/canvas.rs` (reduced to the host impl). This is a move only, plus the `Measure` trait and a `material_for` stub.
- Acceptance: build; identical demo screenshots; `? Type` still renders.

**W4 · os-backdrop** (L): `proto/os-backdrop/**` (main, tier, render, field.wgsl, params, pacing, hypr_events, ipc, still). Covers §3.1–3.7.
- Acceptance on the VM:
  - `hyprctl layers -j` shows level 0.
  - `gfx-tier` is `cpu`.
  - The field shows; the **red-pixel count is 0** both idle and after `ctl state alert`.
  - The field is **achromatic**: max |R−G|, |G−B| ≤ 2 levels at idle.
  - No visible banding in a screenshot.
  - `ctl state thinking` shows 3 stepped rings, then holds.
  - **CPU time** over 60 s: idle ≈ 0, ≤ 3% while thinking on Lean.
  - Opening os-term on the workspace drops the backdrop to 0 fps.
  - **After a workspace switch and 60 s locked, `ctl ping` answers in under 100 ms.**
  - `OS_FORCE_STILL=1` uses 0% after the first frame.
  - Under the cage branch, the backdrop exits 3 and is not restarted.

**W5 · os-sound** (M): `proto/os-sound/**`. Covers §7.2–7.3.
- Acceptance: `render` writes `TARGETS.len()` WAVs, each within ±0.5 LU (long cues) or ±0.5 dB (short cues) of target, with peaks ≤ −12 dBFS; synthesis takes under 50 ms; `play reply` works against the Dummy sink; the null sink logs; the gate test passes; **a 10-tool turn fixture in quiet mode → ≤ 3 cues**.

**W6 · Image build and packages** (S) ⚠ image: `image/build-image.sh` **and `image/build-shell-linux.sh`**.
- Adds the cargo builds for os-backdrop, os-sound and os-proof, and adds them to the apps install loop (build-image.sh ~L114 *(review)*).
- Adds the package delta from §7.4 and the global user units.
- Acceptance: `pacman -Q …` succeeds; `ldd <bin> | grep 'not found'` is empty for all three binaries; `wpctl status` shows the Dummy sink.

**W7 · os-proof spike** (S): `proto/os-proof/{Cargo.toml, src/main.rs}`, with the §8.6 deps.
- Acceptance: `os-proof spec --size 2x1` writes a PNG on the VM and on a GPU laptop, with fonts matching the shell; the frame time is recorded.

**W8 · Dot matrix** (S): `os-ui/src/dotmatrix.rs`. Covers §8.2 and D15, with distinct glyphs for İ and I.
- Acceptance: a unit test covering every character; an os-proof contact sheet reviewed by the owner (Ğ, Ş, İ).

**W9 · os-mcp seam + structural lint** (M): `os-mcp/src/main.rs` (it becomes a registry) and `spec.rs`, plus stub `deck.rs`, `ostools.rs`, `preview.rs` and `brief.rs`. Covers the 26-component schema and the §8.3 structural lint, `LANG:` in results, and `tools/list_changed`.
- Acceptance: valid `tools/list`; `LINT: ACCENTS 2 (max 1)`; `UNSOURCED NUMBER` fires; a type error rejects the call; the existing tools are unchanged.

#### Phase C (after W1, W2, W3) · **W14 runs first in priority**

**W14 · Island** (L, PRIORITY): `island.rs`, `dock.rs`. Covers §6.3, including the single-path silhouette on both tiers, the caption tab, tray, picker and menus, the swallow, the Glyph strip, the permission keys and the `offer_choices` chips.
- Day-1 spike: path antialiasing on llvmpipe and on a GPU.
- Acceptance:
  - Sampling across a join gives a uniform fill within ±2 levels.
  - A click mid-morph registers.
  - No floating bubble.
  - The §5.1 effects review passes.
  - **A screen recording of dock → input → caption → tray on the VM, reviewed by the owner before any W4 tuning.**

**W10 · Surfaces, tiers, compositor** (M) ⚠ rootfs: `surfaces.rs`, `hyprland.lua`, `os-shell-start`.
- Scope:
  - os-desktop moves to Bottom with a transparent root.
  - The dock is anchored BOTTOM at 960 px, with namespace `os-dock-glass`/`os-dock` by tier; exposes `dock_origin()`.
  - Timer and RAF policy (§6.4).
  - The §3.8 Lua, including the SUPER+Escape bind and the volume binds.
  - The §3.9 startup.
- Day 1: verify `hl.layer_rule` keys on the VM.
- Acceptance:
  - Layer levels are 0, 1 and 2.
  - Dock width is 960.
  - Clicks and typing work.
  - `getoption blur:enabled` = 1 on both, but `hyprctl layers` shows `os-dock` on the VM and `os-dock-glass` on a GPU.
  - **A screenshot of the dock over a white web page on the GPU, with muted text ≥ 4.5:1.**
  - Idle CPU time on the VM ≤ today's baseline + 3 points.

**W11 · Backdrop client** (S): `backdrop_client.rs`. Covers §3.5, §3.7 and the glint-on-return.
- Acceptance: the log sequence `state thinking`, `focus`, `ring`, `state idle`; no periodic glint over 120 s idle; reconnects within 5 s.

**W12 · Grid and detail motion** (M): `desktop.rs`, `expanded.rs`. Covers RectSpring layout, the live close target, scrim 0.55, `desk.recede(on, stepped: bool)`, and **applying `.layout.json`**.
- Acceptance: reorder while the detail view is open → no jump on close; Lean tile→detail ≤ 300 ms; 0 fps at idle; editing `.layout.json` applies with one spring.

**W13 · Tile materials** (M): `tile.rs`, `os-genui/src/palette.rs`. Covers G1, ceramic and solid **drawing** (calling `os_genui::material_for`), the hover rules of §5.3, the Glyph data sweep, the ghost hatch, the dot-off tokens and press physics.
- Acceptance:
  - With `os-backdrop ctl light center intensity 1.0`, a tile over P1 vs over the dark area differs by ≥ 4 levels.
  - Prose renders SOLID.
  - The §5.1 effects review passes.
  - Lean hover costs a single frame.

**W15 · Orb** (M): `orb.rs`. Canvas dots, lit-side bias, the tool-progress ring, springs, attention to caret/ghost, cadence, BREATH on submit only, the G3 well.
- Acceptance: dock frame time −25%; **typing 20 characters causes no orb overshoot** (trace); alert shows a red orb.

**W16 · Menus** (M): `menu.rs`. Mini-islands, the shared slab, the danger row red only while hovered.
- Acceptance: a 0/60/200 ms screenshot sequence; one slab; Lean opens instantly in 2 steps.

**W17 · Sound wiring, settings, grants** (M) ⚠ os-settings, rootfs: `sfx.rs`, `os-ctl` (`sound`), `os-settings/src/{main.rs, sys.rs, i18n.rs}`.
- os-settings sections: UI SOUNDS (QUIET default / FULL / OFF, level, KEY CLICKS, PREVIEW), LOOK, REDUCE MOTION, **AGENT PERMISSIONS** (the grants.json list with REVOKE), and the "screen sharing goes to" line.
- Acceptance: a scripted 10-tool turn in default mode logs ≤ 3 plays; no hover cues; OFF → no plays; REVOKE removes a grant, and the next `see_screen` asks.

#### Phase D (agent; W18–W22 after W3, W7, W9; W23 after W9 and W14)

**W18 · Catalog** (L): `os-genui/src/{render.rs, chart.rs, image.rs, pattern.rs}`, `os-shell/src/datasrc.rs`. Covers all 26 components, `Progress segments`, `material_for`, the filters, the image cache and local paths, and `upper()` use.
- Acceptance: one fixture PNG per component; the red-pixel count is 0 on fixtures without accent props; `{{hourly|pluck:temp|take:24}}` unit test; a `tr` label "bilgi" renders "BİLGİ".

**W19 · Deck engine** (L): `os-genui/src/deck.rs`. Covers the layouts with `&dyn Measure`, `move`, `light`, `key`, red demotion, and the deck lints.
- Acceptance: deterministic under `FixedMeasure`; all 10 layouts within the margins; the variety-lint fixtures fire.

**W20 · Presentation** (L): `present.rs`. Covers §8.5: user-opened only, stepped Lean entrance, 120 s Exclusive release, overview, notes, and the presenter-view spike.
- Acceptance:
  - `os-ctl /present demo-deck` opens the stage.
  - `play_deck` shows only a chip.
  - SUPER+Escape exits while Exclusive is held.
  - After 120 s idle, typing reaches os-term.
  - CPU-ms per presentation entrance on the VM is recorded.

**W21 · Deck tools + history** (M): `os-mcp/src/deck.rs`. Covers `create_deck` (outline → build), `update_slide`, `get_deck`, `play_deck`, `export_deck`, the `kind` checks and the history ring.
- Acceptance: the outline phase writes an outline tile and choices; `render_ui` on a deck id is rejected; `revert` restores the previous version; the attic is untouched by edits.

**W22 · os-proof full + preview + brief** (M): `os-proof/src/{main.rs, pdf.rs}`, `os-mcp/src/{preview.rs, brief.rs}`. Covers measured lint, the structured preview, ranking the 3 weakest, images only with client image support, no grim fallback, the PDF text layer, and `get_design_guide` with 3 example decks (en/tr).
- Acceptance: `pdfinfo` shows N pages at 960×540; `pdftotext` finds the slide titles (including Turkish); `preview {desktop}` returns grid lint.

**W23 · OS tools, inbox, permissions** (L) ⚠ rootfs: `os-mcp/src/ostools.rs`, `inbox.rs` (reminders and the new handlers), `main.rs` (ACP grants), `opencode.json`. Covers §8.7, including `arrange` / snapshot / revert / history routing / import_image, the hardened bash and edit rules, redaction, and the visible clipboard_write.
- Acceptance:
  - **bash `wl-paste` prompts.**
  - Editing `~/.config/opencode/` is denied.
  - `see_screen` ONCE asks again next time.
  - `clipboard_read` of `sk-…` returns REDACTED.
  - `open file:///…` asks.
  - `set_light` twice within 30 s → the second call is rejected.
  - `remind at:"1m"` fires within 60 ± 2 s.

#### Phase E (verification)

**W24 · Performance and look audit** (S): `image/remote-look-perf.sh`.
- Measures **CPU time** for Hyprland, os-shell and os-backdrop across idle / thinking / tool / present on Lean.
- Measures CPU-ms per detail-open and per presentation entrance.
- Runs the 2-minute red audit with tiles, and the Full quietness gate on a GPU laptop.
- Decides whether Lean stop-motion is enabled.
- Gates: Lean idle ≤ baseline + 3 points; thinking ≤ + 10; presenting idle ≤ + 3; GPU ≥ 58 fps for morphs.

**W25 · Agent quality eval** (M): `proto/os-proof/evals/*.json` plus `evals/rubric.json`.
- 12 golden prompts, 6 en and 6 tr: weekly summary, Q4 plan, trip, workout, release notes, tidy desktop.
- Runs headless through OpenCode + os-mcp and renders a contact sheet with os-proof.
- Rubric: lint count, unsourced numbers, layout variety, red usage, Turkish diacritics, signature present, outline phase used.
- Gates: owner review of the contact sheet, and the rubric score must not regress when the brief or catalog changes.

### 10.2 Dependencies

| Package | Depends on |
|---|---|
| W1–W9 | W0 |
| W14 | W1, W2, W3 (it uses its own `dock_origin` stub until W10 lands) |
| W10 | W1, W2 |
| W11 | W4, W10 |
| W12, W15, W16 | W1, W2 |
| W13 | W1, W2, W3 (+ W18 `material_for`; the stub is enough to start) |
| W17 | W5 (+ W6) |
| W18 | W3, W8, W9 |
| W19 | W18 |
| W20 | W11, W12, W14, W19 |
| W21 | W9, W19 |
| W22 | W7, W9, W19 |
| W23 | W9, W14 |
| W24 | all |
| W25 | W21, W22, W23 |

### 10.3 File ownership index

| File | Owner |
|---|---|
| os-shell `main.rs` | W0 → W23 |
| `inbox.rs` | W0 (arms) → W23 |
| `surfaces.rs` | W0 (stubs) → W10 |
| `desktop.rs`, `expanded.rs` | W12 |
| `tile.rs` | W13 |
| `dock.rs`, `island.rs` | W14 |
| `topbar.rs`, shell `fx.rs`, `i18n.rs`, os-shell `Cargo.toml`, os-ui `lib.rs`, os-ui `fx.rs`, `attic.rs` (hooks) | W0 |
| `orb.rs` | W15 |
| `menu.rs` | W16 |
| `canvas.rs` | W3 |
| `datasrc.rs` | W18 |
| `present.rs` | W0 (stub) → W20 |
| `backdrop_client.rs` | W0 (stub) → W11 |
| `sfx.rs` | W0 (stub) → W17 |
| os-ui `style.rs` | W1 |
| os-ui `motion.rs`, `look.rs` | W2 |
| os-ui `dotmatrix.rs` | W8 |
| os-genui `lib.rs` | W3 |
| os-genui `render.rs` | W3 → W18 |
| os-genui `chart.rs`, `image.rs`, `pattern.rs` | W18 |
| os-genui `palette.rs` | W3 → W13 |
| os-genui `deck.rs` | W19 |
| os-backdrop `**` | W4 |
| os-sound `**` | W0 (skeleton) → W5 |
| os-proof `Cargo.toml` | W7 |
| os-proof `main.rs` | W7 → W22 |
| os-proof `pdf.rs` | W22 |
| os-proof `evals/**` | W25 |
| os-mcp `main.rs`, `spec.rs` | W9 |
| os-mcp `deck.rs` | W21 |
| os-mcp `preview.rs`, `brief.rs` | W22 |
| os-mcp `ostools.rs` | W23 |
| os-settings `src/*` | W17 |
| `hyprland.lua`, `os-shell-start` | W10 |
| `os-ctl` | W17 |
| `opencode.json` | W23 |
| `build-image.sh`, `build-shell-linux.sh` | W6 |
| `remote-look-perf.sh` | W24 |

"A → B" means a serial handover; the two packages never run at the same time.

### 10.4 i18n keys (added in W0; os-settings copies are made by W17)

| Key | en | tr |
|---|---|---|
| `thinking` | THINKING | DÜŞÜNÜYOR |
| `open_tile` | OPEN | AÇIK |
| `allow_prompt` | ALLOW? | İZİN? |
| `allow_once` | ALLOW ONCE | BİR KEZ İZİN VER |
| `allow_always` | ALWAYS | HER ZAMAN |
| `deny` | DENY | REDDET |
| `present` | PRESENT | SUNUMU BAŞLAT |
| `export_pdf` | EXPORT PDF | PDF DIŞA AKTAR |
| `edit_tone` | EDIT TONE | TONU DÜZENLE |
| `build` | BUILD | OLUŞTUR |
| `shorter` | SHORTER | DAHA KISA |
| `more_data` | MORE DATA | DAHA FAZLA VERİ |
| `change_angle` | CHANGE ANGLE | AÇIYI DEĞİŞTİR |
| `keep` | KEEP | KORU |
| `revert` | REVERT | GERİ AL |
| `copied` | COPIED | KOPYALANDI |
| `slides_n` | {n} SLIDES | {n} SLAYT |
| `notes` | NOTES | NOTLAR |
| `overview` | OVERVIEW | GENEL BAKIŞ |
| `next_slide` | NEXT | SONRAKİ |
| `prev_slide` | PREV | ÖNCEKİ |
| `ask_slide` | ASK ABOUT THIS SLIDE | SLAYT HAKKINDA SOR |
| `deck` | DECK | SUNUM |
| `outline` | OUTLINE | TASLAK |
| `ui_sounds` | UI SOUNDS | ARAYÜZ SESLERİ |
| `sound_full` | FULL | TAM |
| `sound_quiet` | QUIET | SESSİZ |
| `sound_off` | OFF | KAPALI |
| `sound_keys` | KEY CLICKS | TUŞ SESLERİ |
| `sound_preview` | PREVIEW | DİNLE |
| `look` | LOOK | GÖRÜNÜM |
| `look_auto` | AUTO | OTOMATİK |
| `look_full` | FULL | TAM |
| `look_lean` | LEAN | HAFİF |
| `reduce_motion` | REDUCE MOTION | HAREKETİ AZALT |
| `reminder` | REMINDER | HATIRLATMA |
| `perm_always_list` | AGENT PERMISSIONS | AJAN İZİNLERİ |
| `perm_revoke` | REVOKE | GERİ AL |
| `screen_sharing` | SCREEN SHARING: SENT TO {provider} | EKRAN PAYLAŞIMI: {provider} SUNUCUSUNA GİDER |
| `light_*` | REST, KEY LEFT, TOP, RIGHT, LOW, CENTER, STAGE | DİNLENME, SOL IŞIK, ÜST, SAĞ, ALÇAK, MERKEZ, SAHNE |

---

## 11. Risks, open questions and rejected points

### 11.1 Risks (spikes inside the owning package)

1. **Hyprland 0.57 Lua** (W10, day 1): whether `hl.layer_rule` and its keys exist, `hyprctl dispatch workspace empty`, the bind syntax, and layer order after restarts.
2. **llvmpipe CPU time** for the backdrop and Hyprland's recomposite (W4, W24). The default is state-change-only on Lean.
3. **Path antialiasing** for the Island (W14, day 1). The fallback is opaque stacked quads on Lean.
4. **The OpenCode permission format and image support in ACP** (W23, W22).
5. **Sound taste and latency** (W5, W17): the owner auditions the WAVs.
6. **Translucency on bright panels** (W13, W24): the grille may band. There is a settings override for the grille's base alpha.
7. **gpui `test-support` headless** (W7): pinned to `=0.3.15`.
8. **Presenter view output placement** (W20).

### 11.2 Open questions for the owner

1. **Glass strength.** Is G1 at 0.72 with P1 at 0.09 enough "glass"? Or should tiles be more transparent (0.65) at some cost to text contrast?
2. **Sound default.** Is `quiet` the right out-of-the-box mode, and are key clicks off by default?
3. **Birth sound.** Should the 3-note glass birth sound stay, or should boot be silent?
4. **Light presets.** Do you want per-slide light presets at all, or should the stage light stay fixed?
5. **Presenter view.** Is it worth an xdg-window fallback if layer-shell output selection is unavailable?
6. **pptx export.** Is it needed at all?
7. **`arrange` auto-KEEP.** Should a desktop-wide edit auto-keep after 10 s, or require an explicit KEEP?

### 11.3 Rejected or modified review points

- **"Delete the orbit hairlines, or keep one ring":** accepted as one static ring that exists only while a tool runs. A permanent ring would still read as a HUD.
- **"Lower G1 to 0.70 or use a forced test field":** both were applied in part. G1 is 0.72 (not 0.70) so muted text keeps about 6.8:1, P1 is 0.09, and the W13 acceptance uses the forced field.
- **"Pattern: concentric orbits":** renamed `rings` and kept only as a static composition primitive. It is never animated around the orb.
- **"Make `screenshot` ask, or merge it":** merged into `see_screen`. Two tools for the same pixels would be redundant.
- **"Revocation via OpenCode's store or via shell grants":** the shell-owned `grants.json` was chosen. The OpenCode store format is not under OS control and may change between versions.
- **"Lean stop-motion as Nothing-like":** the draft's claim is rejected (soft gradients must not step). Stop-motion survives only as a W24-gated option.
- **"`ask_slide` as BU SLAYT HAKKINDA SOR":** changed to SLAYT HAKKINDA SOR (18 characters), which fits the label length.
