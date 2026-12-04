# The look: Paper Instrument

Two layers decide how this OS looks:

1. **The colour theme** of the OS's own apps and shell: `paper` (default, light), `graphite` (its
   dark variant, never black) or `signal` (graphite with acid poster blocks). Settings > Appearance
   (settings.json `"theme"`). Picking one also writes the matching system colours. "Make it dark"
   means graphite, not hand-picked greys.
2. **The system theme** for everything else (Hyprland borders, gaps and radius, GTK/Qt apps, cursor,
   icons, notifications, lock screen, idle, night light, terminal palette, GRUB, Firefox):
   `/etc/os/theme/theme.toml` plus the user's overrides in `~/.config/os/theme.toml`, changed only
   with the `theme` tool or `os-theme set`. Keys, ranges and examples: `/etc/os/theme/AGENT.md`.

## Rules of the aesthetic

- Surfaces and ink stay neutral (warm paper greys or graphite). Colour has roles only: orange is the
  action, blue is the agent, red is needs-you (the alarm, the theme key `accent`). Never add
  decorative colour. When changing `accent`, set `ansi_1` and `ansi_9` to the same value.
- No gradients, glow or wallpapers. Flat surfaces, 1 px seams, one small radius everywhere. Mono
  uppercase labels (Geist Mono), Geist for reading text. Icons come from the OS's thin line set,
  never emoji or pictures of icons.
- Plates: a tile or workspace may own one hue from the ring yellow, sky, mint, pink, lilac, stone,
  blue, orange; at most 2 plated tiles per scene (the desktop or one workspace). Red is never a plate.
- Inside the apps every colour comes from the theme's tokens (desk, panel, raised, well, seam, ink,
  ink2, ink3 ...). Never hard-code a colour in anything you build.

## Tiers and motion

The tier is Full (a GPU: glass, blur behind windows on Full only) or Lean (software rendering: more
opaque surfaces, no blur). Order: env `OS_LOOK`, settings.json `"look"` (auto, full, lean), what
os-backdrop measured (`$XDG_RUNTIME_DIR/os/gfx-tier`), then a guess from `/dev/dri`. Lean rules for
anything you add: no frames at rest, no idle animation, few live tiles with slow refreshes.
`"reduce_motion": true` (Settings > Appearance) turns motion off everywhere; tile motion is opt-in.

## Undo

Every theme change backs up the previous overrides to `~/attic/<time>-theme/`. `os-theme diff` shows
what differs from the shipped look; `os-theme reset` (or the `theme_reset` tool, which asks) goes back.
