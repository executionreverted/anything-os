-- LLM-first OS: Hyprland configuration (owned by the OS, Hyprland 0.57+ Lua format).
-- User additions: ~/.config/hypr/user.lua   Display: ~/.config/os/display.lua (written by onboarding/the agent)
-- Visual language: Nothing + Teenage Engineering — dark glass windows over the light field, hairline gray borders,
-- no shadows at rest (the only glow is the focus bloom, below); blur behind windows on the Full tier only.
-- Colours, radius, gaps and cursor come from the os-theme files below.

local home = os.getenv("HOME") or ""

local function load_if_exists(path)
    local f = io.open(path, "r")
    if f then
        f:close()
        dofile(path)
    end
end

-- Theme: /etc/os/theme/theme.toml (defaults), then the colour theme's palette (~/.config/os/theme/palette.toml,
-- written by os-theme from the theme files in /usr/share/os/themes and ~/.config/os/themes), then
-- ~/.config/os/theme.toml (overrides via os-theme set).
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
read_theme(home .. "/.config/os/theme/palette.toml")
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

-- The look tier, as os_ui::look decides it (proto/os-ui/src/look.rs) minus the env override:
-- settings.json "look", then os-backdrop's gfx-tier (present after a reload), then a GPU render node.
-- Full blurs what is behind the translucent app windows; Lean renders on the CPU and has no blur budget.
local function full_tier()
    local f = io.open(home .. "/.config/os/settings.json", "r")
    if f then
        local look = f:read("a"):match('"look"%s*:%s*"(%a+)"')
        f:close()
        if look == "full" or look == "lean" then
            return look == "full"
        end
    end
    local rt = os.getenv("XDG_RUNTIME_DIR") or ""
    f = io.open(rt .. "/os/gfx-tier", "r")
    if f then
        local tier = (f:read("a") or ""):match("%a+")
        f:close()
        if tier == "gpu" or tier == "cpu" or tier == "still" then
            return tier == "gpu"
        end
    end
    for n = 128, 135 do
        if file_exists("/dev/dri/renderD" .. n) then
            return true
        end
    end
    return false
end

-- Turbo performance mode (os_ui perf.rs): settings.json "performance": "turbo", set only by the user in
-- Settings > Appearance or first-run setup (both reload Hyprland after writing it).
local function turbo()
    local f = io.open(home .. "/.config/os/settings.json", "r")
    if not f then
        return false
    end
    local perf = f:read("a"):match('"performance"%s*:%s*"(%a+)"')
    f:close()
    return perf == "turbo"
end

hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
load_if_exists(home .. "/.config/os/display.lua")

-- OS shell: os-backdrop's light field (background layer), the desktop (bottom layer) and the dock and bar
-- (top layer). os-shell-start starts the backdrop, then the shell, and restarts either if it exits.
-- The field and the desktop must not fade in: a restarted one would flash over the other.
hl.layer_rule({ name = "os-backdrop", match = { namespace = "^os-backdrop$" }, no_anim = true })
hl.layer_rule({ name = "os-desktop", match = { namespace = "^os-desktop$" }, no_anim = true })
-- The bar's surface has a fixed height (dropdowns included, only its input region changes) and the shell
-- animates the dropdowns itself, so the compositor must not animate the surface.
hl.layer_rule({ name = "os-bar", match = { namespace = "^os-bar$" }, no_anim = true })
-- The workspace overview (Overlay layer, only while it is shown) morphs its own panel out of the bar.
hl.layer_rule({ name = "os-overview", match = { namespace = "^os-overview$" }, no_anim = true })
-- The ambient face grows out of the orb and folds back into it by itself (ambient.rs): a compositor pop
-- on top would double the motion and keep a stale snapshot on screen after the fold.
hl.layer_rule({ name = "os-ambient", match = { namespace = "^os-ambient$" }, no_anim = true })
-- The heartbeat screensaver (os-backdrop saver) fades itself in over the desktop: no compositor pop.
hl.layer_rule({ name = "os-saver", match = { namespace = "^os-saver$" }, no_anim = true })
-- The attention cues' overlay (os-shell cue.rs) draws its own short rings and goes: no compositor pop.
hl.layer_rule({ name = "os-fx", match = { namespace = "^os-fx$" }, no_anim = true })
-- Input method (fcitx5): off until the user adds a non-keyboard input method (Chinese, Japanese, Korean) in
-- fcitx5-configtool, so the Turkish/English layouts keep going through Hyprland's own XKB handling. The profile
-- lists every method as "Name=" under [Groups/N/Items/M]; "keyboard-*" entries are plain layouts. Decided once
-- per session start; adding a method takes effect at the next login.
local function fcitx_wanted()
    local f = io.open(home .. "/.config/fcitx5/profile", "r")
    if not f then return false end
    local wanted, in_item = false, false
    for line in f:lines() do
        local sect = line:match("^%[(.-)%]")
        if sect then
            in_item = sect:match("^Groups/%d+/Items/%d+$") ~= nil
        elseif in_item then
            local name = line:match("^Name=(.+)$")
            if name and not name:match("^keyboard%-") then wanted = true end
        end
    end
    f:close()
    return wanted
end
local fcitx = fcitx_wanted()

hl.on("hyprland.start", function()
    hl.exec_cmd("/usr/bin/os-shell-start")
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
    hl.exec_cmd("/usr/bin/os-ctl clip watch")
    -- ---- end capture and clipboard ----
    if fcitx then hl.exec_cmd("fcitx5 -d") end
end)

local cursor_size = tostring(N("cursor_size", 24))
hl.env("XCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("XCURSOR_SIZE", cursor_size)
hl.env("HYPRCURSOR_THEME", T("cursor_theme", "Adwaita"))
hl.env("HYPRCURSOR_SIZE", cursor_size)
hl.env("MOZ_ENABLE_WAYLAND", "1")
if fcitx then
    -- Wayland-native GTK and Qt clients talk to fcitx5 through the text-input protocol; XMODIFIERS is for XWayland
    -- clients and QT_IM_MODULE for Qt (fcitx5-qt). GTK_IM_MODULE stays unset: it would force the X11 path in GTK 3/4.
    hl.env("XMODIFIERS", "@im=fcitx")
    hl.env("QT_IM_MODULE", "fcitx")
end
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
        -- The focus bloom (os-shell navigate.rs): the shadow is transparent at rest, so it draws nothing. When
        -- the shell takes the user to a window (the workspace card, the window switcher, the dock, the
        -- overview) it colours the focused window's shadow agent blue for a moment, then transparent again:
        -- a soft glow under the window that fades in and out on fadeShadow. Centred (no offset), a wide
        -- range and a soft falloff, so it has no edge. The inactive colour must be set: unset, it follows
        -- the bloom's colour to every window.
        shadow = {
            enabled = true,
            range = 60,
            render_power = 2,
            sharp = false,
            color = "rgba(2f5bff00)",
            color_inactive = "rgba(2f5bff00)",
        },
        -- App windows paint their own translucent glass (os_ui::style::Level, theme key window_opacity).
        blur = {
            enabled = full_tier(),
            size = 6,
            passes = 2,
            brightness = 0.8,
            noise = 0.0,
            vibrancy = 0.0,
            new_optimizations = true,
            xray = false,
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
-- The calm curve (os_ui::motion::CALM, a test keeps them equal): a soft ease-out for fades.
hl.curve("os-calm", { type = "bezier", points = { { 0.22, 1.0 }, { 0.36, 1.0 } } })
hl.curve("os-snap", { type = "spring", mass = 1, stiffness = 1366.0, damping = 73.92 })
hl.curve("os-pop", { type = "spring", mass = 1, stiffness = 584.0, damping = 34.80 })
hl.curve("os-close", { type = "spring", mass = 1, stiffness = 438.6, damping = 41.89 })
hl.curve("os-open", { type = "spring", mass = 1, stiffness = 259.6, damping = 26.10 })
hl.curve("os-layout", { type = "spring", mass = 1, stiffness = 304.6, damping = 32.11 })
hl.curve("os-glide", { type = "spring", mass = 1, stiffness = 195.0, damping = 27.93 })
hl.animation({ leaf = "global", enabled = true, speed = 4, bezier = "soft" })
-- Windows open and close quietly: a slight pop (96-97%) with the fade.
hl.animation({ leaf = "windowsIn", enabled = true, speed = 4, spring = "os-open", style = "popin 96%" })
hl.animation({ leaf = "windowsOut", enabled = true, speed = 4, spring = "os-close", style = "popin 97%" })
hl.animation({ leaf = "windowsMove", enabled = true, speed = 4, spring = "os-layout" })
hl.animation({ leaf = "border", enabled = true, speed = 4, spring = "os-snap" })
hl.animation({ leaf = "fade", enabled = true, speed = 4, spring = "os-snap" })
hl.animation({ leaf = "fadeDim", enabled = true, speed = 4, spring = "os-glide" })
hl.animation({ leaf = "layersIn", enabled = true, speed = 4, spring = "os-pop", style = "popin 96%" })
hl.animation({ leaf = "layersOut", enabled = true, speed = 4, spring = "os-close", style = "popin 96%" })
hl.animation({ leaf = "specialWorkspace", enabled = true, speed = 4, spring = "os-glide", style = "slidefadevert 12%" })
-- The focus bloom's fade (the shadow's colour change); the shell re-times it for each half of a bloom
-- (navigate.rs: 120 ms in, 700 ms out, none with reduce motion).
hl.animation({ leaf = "fadeShadow", enabled = true, speed = 1.2, bezier = "os-calm" })
-- The scratchpad drops down from the top edge and goes back up (special:scratch, binds.lua Super+S).
hl.animation({ leaf = "specialWorkspaceIn", enabled = true, speed = 4, spring = "os-glide", style = "slidevert" })
hl.animation({ leaf = "specialWorkspaceOut", enabled = true, speed = 4, spring = "os-close", style = "slidevert" })

-- ---- Lean motion (CPU tier) ----
-- Without a GPU every compositor frame is a full software composite (llvmpipe), so the springs above
-- (0.4-0.7 s to settle) crawl at a few frames a second. Lean keeps the same moves on short calm curves
-- (speed is in 100 ms units): windows pop in 160 ms and leave in 120 ms. Blur is already off there
-- (full_tier above); the only shadow is the focus bloom, which the shell times itself.
local lean = not full_tier()
if lean then
    hl.animation({ leaf = "global", enabled = true, speed = 1.4, bezier = "os-calm" })
    hl.animation({ leaf = "windowsIn", enabled = true, speed = 1.6, bezier = "os-calm", style = "popin 97%" })
    hl.animation({ leaf = "windowsOut", enabled = true, speed = 1.2, bezier = "os-calm", style = "popin 98%" })
    hl.animation({ leaf = "windowsMove", enabled = true, speed = 1.6, bezier = "os-calm" })
    hl.animation({ leaf = "border", enabled = true, speed = 1.0, bezier = "os-calm" })
    hl.animation({ leaf = "fade", enabled = true, speed = 1.2, bezier = "os-calm" })
    hl.animation({ leaf = "fadeDim", enabled = true, speed = 2.0, bezier = "os-calm" })
    hl.animation({ leaf = "layersIn", enabled = true, speed = 1.4, bezier = "os-calm", style = "popin 98%" })
    hl.animation({ leaf = "layersOut", enabled = true, speed = 1.0, bezier = "os-calm", style = "popin 98%" })
    hl.animation({ leaf = "specialWorkspace", enabled = true, speed = 1.6, bezier = "os-calm", style = "slidefadevert 8%" })
    hl.animation({ leaf = "specialWorkspaceIn", enabled = true, speed = 1.6, bezier = "os-calm", style = "slidevert" })
    hl.animation({ leaf = "specialWorkspaceOut", enabled = true, speed = 1.2, bezier = "os-calm", style = "slidevert" })
end
-- ---- end Lean motion ----

-- A workspace switch is a calm crossfade with a 1% drift toward the higher number: 200 ms (140 ms on the
-- CPU tier) on the calm curve. This is its only definition; the shell crossfades its tiles, the seam and
-- the tab pill in the same time on the same curve (deskmotion.rs SWITCH_SECS, bar/wstabs.rs).
hl.animation({ leaf = "workspaces", enabled = true, speed = lean and 1.4 or 2.0, bezier = "os-calm", style = "slidefade 1%" })

-- ---- Turbo (old machines) ----
-- No compositor animations, no blur, no shadows and so no focus bloom (Hyprland 0.57 always renders only on
-- change: no vfr key).
-- Applied last among the system's settings so it wins over the tiers above; user.lua still comes after.
if turbo() then
    hl.config({
        animations = { enabled = false },
        decoration = { blur = { enabled = false }, shadow = { enabled = false } },
    })
end
-- ---- end Turbo ----

-- Tiling: dwindle, a new window splits to the right/bottom of the active one, splits keep
-- their direction (Super+J toggles it); Super+P pseudotiles.
hl.config({ dwindle = { preserve_split = true, force_split = 2, precise_mouse_move = true } })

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

-- The keyboard layout: settings.json "keyboard" (first-run setup, Settings > Keyboard), else the system's
-- layout as os-session found it (XKB_DEFAULT_LAYOUT: localectl's X11 layout or the console keymap), else us.
local function kb_layout()
    local f = io.open(home .. "/.config/os/settings.json", "r")
    if f then
        local kb = f:read("a"):match('"keyboard"%s*:%s*"([%l%d,_%-]+)"')
        f:close()
        if kb then
            return kb
        end
    end
    local env = os.getenv("XKB_DEFAULT_LAYOUT") or ""
    if env:match("^[%l%d,_%-]+$") then
        return env
    end
    return "us"
end

hl.config({
    input = {
        kb_layout = kb_layout(),
        follow_mouse = 1,
        touchpad = {
            natural_scroll = true,
        },
    },
})
-- Keyboard and mouse as set in Settings (written by os-settings, overrides the defaults above).
load_if_exists(home .. "/.config/os/input.lua")

-- Windows tile (dwindle; each intent workspace picks its layout in os-slots.lua). Dialogs float on their
-- own: Hyprland floats a toplevel with a parent or a fixed size. These rules float the rest of the
-- transient windows: portal pickers and prompts, polkit and keyring prompts, file dialogs that come
-- without a parent, picture-in-picture and small utility windows.
hl.window_rule({ name = "os-float-modal", match = { modal = true }, float = true, center = true })
-- The band the dock reserves at the bottom of the screen: 112 px at its default size, following
-- settings.json "dock_scale" (0.75 to 1.5 in steps of 0.05) as os-shell's dockscale.rs `zone` sums it
-- (the closed dock's height, orb 76 + 16, scaled to whole pixels, plus 20). Read at a reload; the
-- shell sets the real exclusive zone live, and os_fit_float below reads that.
local function dock_zone()
    local f = io.open(home .. "/.config/os/settings.json", "r")
    local pct = 100
    if f then
        local v = tonumber(f:read("a"):match('"dock_scale"%s*:%s*([%d%.]+)'))
        f:close()
        if v then
            pct = math.max(75, math.min(150, math.floor(v * 100 / 5 + 0.5) * 5))
        end
    end
    local function at(n)
        return math.floor((n * pct + 50) / 100)
    end
    return at(76) + at(16) + 20
end
local DOCK_ZONE = dock_zone()

-- A floating window opens inside the work area: between the top bar (56 px reserved) and the dock's band
-- (DOCK_ZONE, 112 px at its default size), never bigger than it (an app's own default size or a fixed
-- size rule on a small screen), centred in it rather than on the whole monitor (which put tall windows
-- under the bar).
hl.window_rule({
    name = "os-float-fit",
    match = { float = true },
    max_size = { "(monitor_w-48)", "(monitor_h-" .. (56 + DOCK_ZONE + 16) .. ")" },
    move = { "((monitor_w-window_w)*0.5)", "(56+(monitor_h-" .. (56 + DOCK_ZONE) .. "-window_h)*0.5)" },
})

-- The rule above only runs while a window opens. A window that turns floating later (Hyprland floats a
-- toplevel that asks for a fixed size after it maps; Firefox's first window did, at 1024x768 from y -28,
-- over the bar) is fitted here: capped to the work area (the monitor less what the bar and the dock
-- reserve) and centred in it when any edge sticks out. Fullscreen windows are left alone.
local function os_xy(v)
    if type(v) ~= "table" then
        return nil
    end
    return tonumber(v.x or v[1]), tonumber(v.y or v[2])
end
local function os_work_area(m)
    local mx, my = os_xy(m.position)
    local scale = tonumber(m.scale) or 1
    local mw, mh = tonumber(m.width), tonumber(m.height)
    if not (mx and my and mw and mh) or scale <= 0 then
        return nil
    end
    local r = type(m.reserved) == "table" and m.reserved or {}
    local left = tonumber(r.left or r[1]) or 0
    local top = tonumber(r.top or r[2]) or 56
    local right = tonumber(r.right or r[3]) or 0
    local bottom = tonumber(r.bottom or r[4]) or DOCK_ZONE
    return mx + left, my + top, mw / scale - left - right, mh / scale - top - bottom
end
local function os_fit_float(w)
    if not (w and w.floating and w.monitor) or (tonumber(w.fullscreen) or 0) ~= 0 then
        return
    end
    local addr = tostring(w.address or "")
    if not addr:match("^0x%x+$") then
        return
    end
    local ax, ay, aw, ah = os_work_area(w.monitor)
    local x, y = os_xy(w.at)
    local sw, sh = os_xy(w.size)
    if not (ax and x and sw) then
        return
    end
    local sel = "address:" .. addr
    local nw, nh = math.min(sw, math.floor(aw - 48)), math.min(sh, math.floor(ah - 16))
    if nw ~= sw or nh ~= sh then
        hl.dispatch(hl.dsp.window.resize({ x = nw, y = nh, window = sel }))
    end
    if nw ~= sw or nh ~= sh or x < ax or y < ay or x + nw > ax + aw or y + nh > ay + ah then
        local cx = math.floor(ax + (aw - nw) / 2)
        local cy = math.floor(ay + (ah - nh) / 2)
        hl.dispatch(hl.dsp.window.move({ x = cx, y = cy, window = sel }))
    end
end
-- A browser's main window tiles on a tiled workspace like any app (its dialogs and picture-in-picture
-- keep floating: their first titles differ). Floating workspaces float it themselves (os-slots.lua).
local function os_tile_browser(w)
    local class = tostring(w and w.class or ""):lower()
    local first = tostring(w and w.initial_title or "")
    if w and w.floating and (class == "firefox" or class == "chromium" or class == "google-chrome")
        and (first == "Mozilla Firefox" or first == "Chromium" or first == "Google Chrome" or first == "") then
        local spec = w.workspace and OS_WS and OS_WS[w.workspace.id]
        if not (spec and spec.mode == "floating") then
            hl.dispatch(hl.dsp.window.float({ action = "unset", window = "address:" .. tostring(w.address) }))
            return true
        end
    end
    return false
end
-- A window that opens while a floating panel (Settings, a scroll, a note, the snap editor) is up on its
-- workspace would tile behind that panel, out of sight: the terminal or the Files window Settings opens,
-- the editor a note opens. It floats instead, centred, so it opens in front of the panel with the focus
-- a new window takes; os_fit_float keeps it in the work area once it floats. A window that already
-- floats needs nothing (a newer floating window stacks above the older ones and takes the focus), and
-- a browser's main window keeps tiling (os_tile_browser above). A window lifted this way counts as a
-- panel too (a terminal opened from the Files window Settings opened lands in front of both).
local OS_PANELS = { ["os-settings"] = true, ["os-scroll"] = true, ["os-note"] = true, ["os-snap"] = true }
local os_lifted = {}
local function os_over_panel(w)
    if not (w and w.workspace) or w.floating then
        return false
    end
    local addr = tostring(w.address or "")
    local ws = w.workspace.id
    if not addr:match("^0x%x+$") or type(ws) ~= "number" or ws < 1 then
        return false
    end
    for _, o in ipairs(hl.get_windows()) do
        local other = tostring(o.address or "")
        if o.floating and (OS_PANELS[tostring(o.class or "")] or os_lifted[other]) and o.workspace and o.workspace.id == ws
            and other ~= addr then
            local sel = "address:" .. addr
            hl.dispatch(hl.dsp.window.float({ action = "set", window = sel }))
            hl.dispatch(hl.dsp.window.center({ window = sel }))
            os_lifted[addr] = true
            return true
        end
    end
    return false
end
pcall(hl.on, "window.close", function(w)
    os_lifted[tostring(w and w.address or "")] = nil
end)
pcall(hl.on, "window.open", function(w)
    local ok, tiled = pcall(os_tile_browser, w)
    if ok and tiled then
        return
    end
    os_lifted[tostring(w and w.address or "")] = nil -- Hyprland reuses addresses
    pcall(os_over_panel, w)
    pcall(os_fit_float, w)
end)
pcall(hl.on, "window.update_state", function(w)
    pcall(os_fit_float, w)
end)

hl.window_rule({
    name = "os-float-prompts",
    match = { class = "^(xdg-desktop-portal-.*|hyprpolkitagent|hyprland-polkit-agent|polkit-gnome-authentication-agent-1|org\\.kde\\.polkit-kde-authentication-agent-1|gcr-prompter|pinentry-.*)$" },
    float = true,
    center = true,
})
hl.window_rule({
    name = "os-float-file-dialogs",
    match = { title = "^(Open|Open File|Open Files|Open Folder|Select a File|Select Folder|Choose Files?|Save|Save As|Save File|Save Image|File Upload|Enter name of file to save to.*)$" },
    float = true,
    center = true,
})
hl.window_rule({
    name = "os-float-utilities",
    match = { class = "^(org\\.pulseaudio\\.pavucontrol|pavucontrol|blueman-manager|nm-connection-editor|nm-applet|org\\.gnome\\.Calculator|qalculate-gtk)$" },
    float = true,
    center = true,
    size = { 875, 600 },
})
-- Short steps the OS opens in a terminal (a system update from Settings, installing the model engine,
-- GitHub's sign-in, …) float centred in front of the app that opened them, with the focus, instead of
-- squeezing the tiled windows or tiling behind a floating app: os-term --class os-popup.
hl.window_rule({
    name = "os-float-popup",
    match = { class = "^(os-popup)$" },
    float = true,
    center = true,
    size = { 860, 540 },
})
-- An agent's sign-in in a terminal (os-agents: OpenCode's provider picker, or "Try in terminal") opens
-- in front of the app, floating and centred, never tiled under it: os-term --class os-term-signin.
-- os-float-fit caps it to a small monitor; a new window takes the focus.
hl.window_rule({
    name = "os-term-signin",
    match = { class = "^(os-term-signin)$" },
    float = true,
    center = true,
    size = { 900, 560 },
})
-- A scroll (os-scroll: a document the agent wrote for the user to read) floats centred at a reading
-- size over the tiled windows; Esc closes it.
hl.window_rule({
    name = "os-scroll",
    match = { class = "^(os-scroll)$" },
    float = true,
    center = true,
    size = { 720, "(monitor_h*0.8)" },
})
-- A note of the user's vault (os-note: the second brain's reader) floats the same way; Esc closes it.
hl.window_rule({
    name = "os-note",
    match = { class = "^(os-note)$" },
    float = true,
    center = true,
    size = { 720, "(monitor_h*0.8)" },
})
-- Settings floats over the tiled windows like a panel (the desktop tiles stay under every window).
hl.window_rule({
    name = "os-float-settings",
    match = { class = "^(os-settings)$" },
    float = true,
    center = true,
    size = { 1100, 760 },
    -- A small screen (1024x768) keeps it between the bar and the dock.
    max_size = { "(monitor_w*0.94)", "(monitor_h*0.78)" },
})
-- os-snap: the editor and its launcher float centred over the tiled windows; a pinned shot floats on
-- every workspace; the recording control (only without the shell) floats pinned at the top right.
hl.window_rule({
    name = "os-snap",
    match = { class = "^(os-snap)$" },
    float = true,
    center = true,
})
hl.window_rule({
    name = "os-snap-pin",
    match = { class = "^(os-snap-pin)$" },
    float = true,
    pin = true,
})
hl.window_rule({
    name = "os-snap-rec",
    match = { class = "^(os-snap-rec)$" },
    float = true,
    pin = true,
    no_initial_focus = true,
    move = { "(monitor_w-window_w-16)", "64" },
})
hl.window_rule({
    name = "os-pip",
    match = { title = "^(Picture.?in.?[Pp]icture)$" },
    float = true,
    pin = true,
    keep_aspect_ratio = true,
    size = { 600, 338 },
    move = { "(monitor_w-window_w-40)", "(monitor_h*0.04)" },
})

-- The scratchpad (Super+S, binds.lua): os-term started with class os-scratch lives on the special workspace
-- "scratch", floating, 70% of the screen wide, centred under the bar (56 px) like a panel dropping from it.
hl.window_rule({
    name = "os-scratch",
    match = { class = "^os-scratch$" },
    float = true,
    workspace = "special:scratch",
    size = { "(monitor_w*0.7)", "(monitor_h*0.55)" },
    move = { "(monitor_w*0.15)", "64" },
})

-- Dragging a tiled window (Super+drag or the app's own title bar) lifts it out of the layout and drops
-- it where the pointer lets go. Hyprland centres the lifted window on the pointer by default
-- (binds:drag_center_window), which throws a window grabbed by its title bar up by half its height;
-- keep the grab point instead. The threshold keeps a click from lifting (and re-inserting) the window.
hl.config({ binds = { drag_center_window = false, drag_threshold = 8 } })

-- Apps do not maximize themselves over the layout (Super+Alt+F maximizes the active window).
hl.window_rule({
    name = "os-no-maximize",
    match = { class = ".*" },
    suppress_event = "maximize",
})

-- Keybindings: every system shortcut is a row of /etc/os/hypr/binds.lua (the single source, which also
-- applies the user's ~/.config/os/keybinds.json from Settings > Keyboard shortcuts). A bind's
-- `description` ("group.id") puts it on the shell's shortcuts sheet (Super+/, Super+K).
dofile("/etc/os/hypr/binds.lua")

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
