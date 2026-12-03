-- LLM-first OS: Hyprland configuration (owned by the OS, Hyprland 0.57+ Lua format).
-- User additions: ~/.config/hypr/user.lua   Display: ~/.config/os/display.lua (written by onboarding/the agent)
-- Visual language: Nothing + Teenage Engineering — black, hairline gray borders, no shadows, no blur.
-- Colours, radius, gaps and cursor come from the os-theme files below.

local home = os.getenv("HOME") or ""

local function load_if_exists(path)
    local f = io.open(path, "r")
    if f then
        f:close()
        dofile(path)
    end
end

-- Theme: /etc/os/theme/theme.toml (defaults) + ~/.config/os/theme.toml (overrides via os-theme set).
-- Flat TOML subset (key = "string" | key = int); `os-theme apply` runs `hyprctl reload` after changes.
local theme = {}
local function read_theme(path)
    local f = io.open(path, "r")
    if not f then
        return
    end
    for line in f:lines() do
        local k, v = line:match("^%s*([%w_]+)%s*=%s*(.-)%s*$")
        if k then
            theme[k:lower()] = (v:gsub('^"(.*)"$', "%1"))
        end
    end
    f:close()
end
read_theme("/etc/os/theme/theme.toml")
read_theme(home .. "/.config/os/theme.toml")
local function T(k, default)
    return theme[k] or default
end
local function N(k, default)
    return tonumber(theme[k]) or default
end
local function col(k, default)
    return "rgba(" .. (T(k, default):gsub("#", "")) .. "ff)"
end
local function file_exists(path)
    local f = io.open(path, "r")
    if f then
        f:close()
        return true
    end
    return false
end

hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
load_if_exists(home .. "/.config/os/display.lua")

-- OS shell: os-backdrop's light field (background layer), the desktop (bottom layer) and the dock and bar
-- (top layer). os-shell-start starts the backdrop, then the shell, and restarts either if it exits.
-- The field and the desktop must not fade in: a restarted one would flash over the other.
hl.layer_rule({ name = "os-backdrop", match = { namespace = "^os-backdrop$" }, no_anim = true })
hl.layer_rule({ name = "os-desktop", match = { namespace = "^os-desktop$" }, no_anim = true })
-- The bar's surface grows while a dropdown is open and shrinks after it; the shell animates the dropdown
-- itself, so the compositor must not also animate (stretch) the surface's size changes.
hl.layer_rule({ name = "os-bar", match = { namespace = "^os-bar$" }, no_anim = true })
hl.on("hyprland.start", function()
    hl.exec_cmd("/usr/local/bin/os-shell-start")
    -- Idle: lock after idle_lock, screen off after idle_screen_off (~/.config/hypr/hypridle.conf, from os-theme).
    hl.exec_cmd("hypridle")
end)

local cursor_size = tostring(N("cursor_size", 24))
hl.env("XCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("XCURSOR_SIZE", cursor_size)
hl.env("HYPRCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("HYPRCURSOR_SIZE", cursor_size)
hl.env("MOZ_ENABLE_WAYLAND", "1")
-- libadwaita: dark without a settings portal. Qt: qt6ct when installed, else follow GTK.
hl.env("ADW_DEBUG_COLOR_SCHEME", "prefer-dark")
if file_exists("/usr/lib/qt6/plugins/platformthemes/libqt6ct.so") then
    hl.env("QT_QPA_PLATFORMTHEME", "qt6ct")
else
    hl.env("QT_QPA_PLATFORMTHEME", "gtk3")
end

hl.config({
    general = {
        gaps_in = N("gaps_in", 8),
        gaps_out = N("gaps_out", 20),
        border_size = N("border", 1),
        col = {
            active_border = col("edge_lit", "#333333"),
            inactive_border = col("edge", "#1a1a1a"),
        },
        resize_on_border = true,
        allow_tearing = false,
        layout = "dwindle",
    },
    decoration = {
        rounding = N("radius", 16),
        rounding_power = 2,
        active_opacity = 1.0,
        inactive_opacity = 1.0,
        shadow = {
            enabled = false,
        },
        blur = {
            enabled = false,
        },
    },
    animations = {
        enabled = true,
    },
})

-- Motion: the os-ui presets (proto/os-ui/src/motion.rs), as springs with mass 1. `os-<preset>` must equal
-- the preset (a motion.rs test checks it). Springs advance on the real frame time and ignore `speed`
-- (hyprutils reads speed only for beziers), so a window opening and a tile opening share one curve.
-- Opening grows (OPEN), closing lands without bounce (CLOSE), moves reflow (LAYOUT), large travel glides
-- (GLIDE), opacity follows the hand (SNAP); geometry always moves with the fade, never a bare fade.
hl.curve("soft", { type = "bezier", points = { { 0.2, 0.9 }, { 0.2, 1.0 } } })
hl.curve("os-snap", { type = "spring", mass = 1, stiffness = 1366.0, damping = 73.92 })
hl.curve("os-pop", { type = "spring", mass = 1, stiffness = 584.0, damping = 34.80 })
hl.curve("os-close", { type = "spring", mass = 1, stiffness = 438.6, damping = 41.89 })
hl.curve("os-open", { type = "spring", mass = 1, stiffness = 259.6, damping = 26.10 })
hl.curve("os-layout", { type = "spring", mass = 1, stiffness = 304.6, damping = 32.11 })
hl.curve("os-glide", { type = "spring", mass = 1, stiffness = 195.0, damping = 27.93 })
hl.animation({ leaf = "global", enabled = true, speed = 4, bezier = "soft" })
hl.animation({ leaf = "windowsIn", enabled = true, speed = 4, spring = "os-open", style = "popin 92%" })
hl.animation({ leaf = "windowsOut", enabled = true, speed = 4, spring = "os-close", style = "popin 94%" })
hl.animation({ leaf = "windowsMove", enabled = true, speed = 4, spring = "os-layout" })
hl.animation({ leaf = "border", enabled = true, speed = 4, spring = "os-snap" })
hl.animation({ leaf = "fade", enabled = true, speed = 4, spring = "os-snap" })
hl.animation({ leaf = "fadeDim", enabled = true, speed = 4, spring = "os-glide" })
hl.animation({ leaf = "layersIn", enabled = true, speed = 4, spring = "os-pop", style = "popin 96%" })
hl.animation({ leaf = "layersOut", enabled = true, speed = 4, spring = "os-close", style = "popin 96%" })
hl.animation({ leaf = "workspaces", enabled = true, speed = 4, spring = "os-glide", style = "slidefade 10%" })
hl.animation({ leaf = "specialWorkspace", enabled = true, speed = 4, spring = "os-glide", style = "slidefadevert 12%" })

hl.config({ dwindle = { preserve_split = true } })

-- The debug log grows ~2 MB/min into /run/user (the tmpfs that holds the sockets) and records window titles.
hl.config({ debug = { disable_logs = true } })

hl.config({
    misc = {
        force_default_wallpaper = 0,
        background_color = col("bg", "#000000"),
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        focus_on_activate = true,
    },
})

hl.config({
    input = {
        kb_layout = "tr",
        follow_mouse = 1,
        touchpad = {
            natural_scroll = true,
        },
    },
})
-- Keyboard and mouse as set in Settings (written by os-settings, overrides the defaults above).
load_if_exists(home .. "/.config/os/input.lua")

-- Windows open floating by default (above the bento tiles on the desktop).
hl.window_rule({
    name = "os-float-all",
    match = { class = ".*" },
    float = true,
    size = "1280 820",
    center = true,
})

hl.window_rule({
    name = "os-no-maximize",
    match = { class = ".*" },
    suppress_event = "maximize",
})

-- Keybindings
local mod = "SUPER"
hl.bind(mod .. " + Return", hl.dsp.exec_cmd("os-term"))
hl.bind(mod .. " + B", hl.dsp.exec_cmd("firefox"))
hl.bind(mod .. " + Q", hl.dsp.window.close())
hl.bind(mod .. " + F", hl.dsp.window.float({ action = "toggle" }))
-- App launcher: the shell's own, grown out of the Island (pressing it again closes it); the agent's input is SUPER + A.
hl.bind(mod .. " + Space", hl.dsp.exec_cmd("/usr/local/bin/os-ctl launcher"))
hl.bind(mod .. " + A", hl.dsp.exec_cmd("/usr/local/bin/os-ctl prompt"))
hl.bind(mod .. " + comma", hl.dsp.exec_cmd("/usr/local/bin/os-ctl settings"))
hl.bind(mod .. " + L", hl.dsp.exec_cmd("/usr/local/bin/os-lock"))
hl.bind(mod .. " + left", hl.dsp.focus({ direction = "left" }))
hl.bind(mod .. " + right", hl.dsp.focus({ direction = "right" }))
hl.bind(mod .. " + up", hl.dsp.focus({ direction = "up" }))
hl.bind(mod .. " + down", hl.dsp.focus({ direction = "down" }))
-- Workspaces 1-9 by numeric id (intent workspaces 1 Work, 2 Focus, 3 Fun are ids with a default name).
for i = 1, 9 do
    hl.bind(mod .. " + " .. i, hl.dsp.focus({ workspace = i }))
    hl.bind(mod .. " + SHIFT + " .. i, hl.dsp.window.move({ workspace = i }))
end
hl.bind(mod .. " + mouse:272", hl.dsp.window.drag(), { mouse = true })
hl.bind(mod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true })

-- Intent workspaces (/etc/os/workspaces): names, per-workspace layouts, tiling hooks, os-ws supervisor.
-- Loaded with pcall so an error there never costs the binds above or user.lua. It reads its data file
-- (~/.local/state/os/workspaces/layout.txt) as plain data; nothing under ~ is executed here.
-- Always address workspaces by id: focus({ workspace = "name:x" }) creates a second workspace.
local function safe_load(path)
    local f = io.open(path, "r")
    if not f then
        return
    end
    f:close()
    local ok, err = pcall(dofile, path)
    if not ok then
        print("os: failed to load " .. path .. ": " .. tostring(err))
    end
end
safe_load("/etc/os/workspaces/os-slots.lua")

load_if_exists(home .. "/.config/hypr/user.lua")
