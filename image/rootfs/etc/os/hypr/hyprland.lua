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
    -- ---- Session services (system baseline) ----
    -- The user manager and D-Bus activation get the session's variables first, so the portals
    -- (hyprland + gtk, /etc/xdg/xdg-desktop-portal), the polkit agent and gnome-keyring see this display.
    -- SSH_AUTH_SOCK comes from os-session (gcr-ssh-agent).
    hl.exec_cmd("dbus-update-activation-environment --systemd WAYLAND_DISPLAY XDG_CURRENT_DESKTOP HYPRLAND_INSTANCE_SIGNATURE DISPLAY SSH_AUTH_SOCK"
        .. " && systemctl --user start hyprpolkitagent.service")
    -- Idle: dim, lock, screen off, suspend on battery (~/.config/hypr/hypridle.conf, from os-theme).
    hl.exec_cmd("hypridle")
    -- Night light: os-theme writes hyprsunset.conf only while it is on (its schedule is in the file).
    if file_exists(home .. "/.config/hypr/hyprsunset.conf") then
        hl.exec_cmd("hyprsunset")
    end
    -- ---- end session services ----
    -- ---- Capture and clipboard ----
    -- Clipboard history for the launcher (os-ctl clip store; Settings, Data turns it off).
    hl.exec_cmd("/usr/local/bin/os-ctl clip watch")
    -- ---- end capture and clipboard ----
end)

local cursor_size = tostring(N("cursor_size", 24))
hl.env("XCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("XCURSOR_SIZE", cursor_size)
hl.env("HYPRCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("HYPRCURSOR_SIZE", cursor_size)
hl.env("MOZ_ENABLE_WAYLAND", "1")
-- libadwaita reads prefer-dark from the settings portal (gtk, from gsettings). Qt: qt6ct when installed, else follow GTK.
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

-- Keybindings. A bind's `description` ("group.id") puts it on the shell's shortcuts sheet (Super+/,
-- Super+K), which reads the live binds: groups apps, window, workspace, media, capture, system; the
-- label is the shell's i18n key bind_<group>_<id> (an unknown id shows as words).
local mod = "SUPER"
hl.bind(mod .. " + Return", hl.dsp.exec_cmd("os-term"), { description = "apps.terminal" })
hl.bind(mod .. " + B", hl.dsp.exec_cmd("firefox"), { description = "apps.browser" })
hl.bind(mod .. " + Q", hl.dsp.window.close(), { description = "window.close" })
hl.bind(mod .. " + F", hl.dsp.window.fullscreen({ mode = "fullscreen", action = "toggle" }), { description = "window.fullscreen" })
hl.bind(mod .. " + SHIFT + F", hl.dsp.window.float({ action = "toggle" }), { description = "window.float" })
-- App launcher: the shell's own, grown out of the Island (pressing it again closes it); the agent's input is SUPER + A.
hl.bind(mod .. " + Space", hl.dsp.exec_cmd("/usr/local/bin/os-ctl launcher"), { description = "apps.launcher" })
-- Ask about this: the selected text, or a screen region picked now, goes to the agent's input.
hl.bind(mod .. " + A", hl.dsp.exec_cmd("/usr/local/bin/os-ctl ask"), { description = "capture.ask" })
hl.bind(mod .. " + comma", hl.dsp.exec_cmd("/usr/local/bin/os-ctl settings"), { description = "apps.settings" })
hl.bind(mod .. " + L", hl.dsp.exec_cmd("/usr/local/bin/os-lock"), { description = "system.lock" })
for _, dir in ipairs({ "left", "right", "up", "down" }) do
    hl.bind(mod .. " + " .. dir, hl.dsp.focus({ direction = dir }), { description = "window.focus" })
end
-- Workspaces 1-9 by numeric id (intent workspaces 1 Work, 2 Focus, 3 Fun are ids with a default name).
for i = 1, 9 do
    hl.bind(mod .. " + " .. i, hl.dsp.focus({ workspace = i }), { description = "workspace.go" })
    hl.bind(mod .. " + SHIFT + " .. i, hl.dsp.window.move({ workspace = i }), { description = "workspace.send" })
end
hl.bind(mod .. " + mouse:272", hl.dsp.window.drag(), { mouse = true, description = "window.drag" })
hl.bind(mod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true, description = "window.drag_resize" })

-- ---- Desktop essentials: window keys, the window switcher, hardware keys, power, shortcuts ----
local function osctl(args)
    return hl.dsp.exec_cmd("/usr/local/bin/os-ctl " .. args)
end
-- Windows open floating: keyboard moves nudge a floating window by STEP px and move a tiled one to the
-- neighbouring slot; resizes grow or shrink the active window by STEP px (the key repeats).
local STEP = 40
for _, d in ipairs({ { "left", -1, 0 }, { "right", 1, 0 }, { "up", 0, -1 }, { "down", 0, 1 } }) do
    local key, dx, dy = d[1], d[2] * STEP, d[3] * STEP
    hl.bind(mod .. " + SHIFT + " .. key, function()
        local w = hl.get_active_window()
        if w and w.floating then
            hl.dispatch(hl.dsp.window.move({ x = dx, y = dy, relative = true }))
        else
            hl.dispatch(hl.dsp.window.move({ direction = key }))
        end
    end, { repeating = true, description = "window.move" })
    hl.bind(mod .. " + CTRL + " .. key, hl.dsp.window.resize({ x = dx, y = dy, relative = true }), { repeating = true, description = "window.resize" })
end
-- Minimize: the window goes to the shelf over the dock (os-ctl restore brings it back).
hl.bind(mod .. " + M", osctl("minimize"), { description = "window.minimize" })
-- The window switcher (the shell's Island strip): the first Alt+Tab / Super+Tab enters the os-switch
-- submap, where Tab / Shift+Tab move the highlight, releasing the modifier focuses the window and Esc
-- leaves it as it was.
local function switch(dir)
    return function()
        hl.dispatch(hl.dsp.submap("os-switch"))
        hl.dispatch(osctl("switch " .. dir))
    end
end
local function switch_end(how)
    return function()
        hl.dispatch(osctl("switch " .. how))
        hl.dispatch(hl.dsp.submap("reset"))
    end
end
for _, m in ipairs({ "ALT", mod }) do
    hl.bind(m .. " + Tab", switch("next"), { description = "window.switch" })
    hl.bind(m .. " + SHIFT + Tab", switch("prev"))
end
hl.define_submap("os-switch", function()
    for _, m in ipairs({ "ALT", mod }) do
        hl.bind(m .. " + Tab", osctl("switch next"), { repeating = true })
        hl.bind(m .. " + SHIFT + Tab", osctl("switch prev"), { repeating = true })
    end
    for _, key in ipairs({ "ALT_L", "ALT_R", "SUPER_L", "SUPER_R" }) do
        hl.bind(key, switch_end("commit"), { release = true, ignore_mods = true })
    end
    hl.bind("Escape", switch_end("cancel"), { ignore_mods = true })
end)
-- Hardware keys: os-ctl changes the value and the shell's OSD shows it; they also work while locked.
local hw = {
    { "XF86AudioRaiseVolume", "volume up", "media.volume_up", true },
    { "XF86AudioLowerVolume", "volume down", "media.volume_down", true },
    { "XF86AudioMute", "volume mute", "media.mute", false },
    { "XF86AudioMicMute", "mic mute", "media.mic", false },
    { "XF86MonBrightnessUp", "brightness up", "media.brightness_up", true },
    { "XF86MonBrightnessDown", "brightness down", "media.brightness_down", true },
    { "XF86AudioPlay", "media play", "media.play", false },
    { "XF86AudioPause", "media play", "media.play", false },
    { "XF86AudioNext", "media next", "media.next", false },
    { "XF86AudioPrev", "media prev", "media.prev", false },
}
for _, k in ipairs(hw) do
    hl.bind(k[1], osctl(k[2]), { locked = true, repeating = k[4], description = k[3] })
end
-- Power menu (the top bar's power dropdown) and the shortcuts sheet.
hl.bind(mod .. " + Escape", osctl("power"), { description = "system.power" })
hl.bind(mod .. " + slash", osctl("keys"), { description = "apps.keys" })
hl.bind(mod .. " + K", osctl("keys"), { description = "apps.keys" })
-- ---- end desktop essentials ----

-- ---- Capture and clipboard: screenshots, screen recording, clipboard history, emoji ----
-- Screenshots go to ~/Pictures/Screenshots and the clipboard; the shell's toast offers the next step.
hl.bind("Print", osctl("shot region"), { description = "capture.shot_region" })
hl.bind("SHIFT + Print", osctl("shot full"), { description = "capture.shot_full" })
hl.bind(mod .. " + Print", osctl("shot window"), { description = "capture.shot_window" })
hl.bind(mod .. " + SHIFT + R", osctl("rec"), { description = "capture.record" })
hl.bind(mod .. " + CTRL + V", osctl("launcher clipboard"), { description = "capture.clipboard" })
hl.bind(mod .. " + period", osctl("launcher emoji"), { description = "capture.emoji" })
-- ---- end capture and clipboard ----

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
