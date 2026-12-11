-- LLM-first OS: every system keyboard shortcut, in one table (loaded by hyprland.lua).
--
-- The table is the single source: hyprland.lua binds from it, Settings > Keyboard shortcuts and the
-- agent's shortcut tools read it as data (one action per line, keep it that way), and the shell's
-- shortcuts sheet (Super+/, Super+K) reads the live binds Hyprland made from it.
--
-- An action: `id` "group.name" (the bind's description; the label is os-keybinds' bind_<group>_<name>),
-- `keys` its default combinations "MODS + KEY", `run(key)` what it does (a dispatcher or a Lua function),
-- flags `repeating` (the key repeats), `locked` (works on the lock screen), `mouse` (a mouse button).
-- With `each`, the keys are modifiers only and the action is bound over each key of the set: "digits"
-- (1-9), "arrows" (left right up down) or one fixed key such as "mouse:272". `switch` is the window
-- switcher: each combination opens it, with Shift it goes backwards (see below).
--
-- The user's changes are ~/.config/os/keybinds.json (written by Settings and the agent; plain data,
-- nothing in it is executed as Lua): {"binds": {"<id>": ["MODS + KEY", ...] or "none"}, "custom":
-- [{"name": "...", "keys": "MODS + KEY", "command" | "osctl" | "ask": "..."}]}. An entry in "binds"
-- replaces that action's keys (user wins); "custom" adds shortcuts that run a command, an os-ctl verb
-- or ask the agent.

local home = os.getenv("HOME") or ""
local OSCTL = "/usr/bin/os-ctl"

local function exec(cmd)
    return function()
        return hl.dsp.exec_cmd(cmd)
    end
end
local function osctl(args)
    return exec(OSCTL .. " " .. args)
end

-- Windows tile. Keyboard moves nudge a floating window by STEP px
-- and swap a tiled one with its neighbour; Super+minus/equal (the two keys right of 0, by key code so
-- they sit there on every layout) move the split by SIZE px.
local STEP = 40
local SIZE = 100
local DELTA = { left = { -STEP, 0 }, right = { STEP, 0 }, up = { 0, -STEP }, down = { 0, STEP } }
local function move(key)
    local d = DELTA[key]
    return function()
        local w = hl.get_active_window()
        if w and w.floating then
            hl.dispatch(hl.dsp.window.move({ x = d[1], y = d[2], relative = true }))
        else
            hl.dispatch(hl.dsp.window.swap({ direction = key }))
        end
    end
end
local function resize(key)
    local d = DELTA[key]
    return hl.dsp.window.resize({ x = d[1], y = d[2], relative = true })
end
local function size_by(x, y)
    return function()
        return hl.dsp.window.resize({ x = x, y = y, relative = true })
    end
end

-- Super+V: a tiled window floats at the size it has, centred; a floating one tiles again.
local function toggle_float()
    local w = hl.get_active_window()
    if not w then
        return
    end
    if w.floating then
        hl.dispatch(hl.dsp.window.float({ action = "unset" }))
        return
    end
    local size = w.size
    hl.dispatch(hl.dsp.window.float({ action = "set" }))
    if size and size.x > 0 and size.y > 0 then
        hl.dispatch(hl.dsp.window.resize({ x = size.x, y = size.y }))
    end
    hl.dispatch(hl.dsp.window.center())
end

-- Super+O (pop out): pins the active window to every workspace; a tiled one floats first, at
-- its size, centred (Hyprland pins floating windows only). Again: unpinned, it stays floating.
local function pin()
    local w = hl.get_active_window()
    if not w then
        return
    end
    if not w.pinned and not w.floating then
        toggle_float()
    end
    hl.dispatch(hl.dsp.window.pin({ action = "toggle" }))
end

-- Super+S (scratchpad): a drop-down terminal on the special workspace "scratch". The first press
-- starts it; the os-scratch rule in hyprland.lua puts it there, floating under the bar, and the special
-- workspace animation slides it down. Later presses show or hide it over any workspace.
local SCRATCH = "os-scratch"
local function scratch()
    for _, w in ipairs(hl.get_windows()) do
        if w.class == SCRATCH then
            hl.dispatch(hl.dsp.workspace.toggle_special("scratch"))
            return
        end
    end
    hl.dispatch(hl.dsp.exec_cmd("os-term --class " .. SCRATCH))
end

-- Alt+W (Windows' Win+Tab): the workspace list (the shell's overview). It enters the os-wslist submap
-- (below) at once, so a digit pressed right after it already switches, before the list has the keyboard.
local function ws_list()
    hl.dispatch(hl.dsp.submap("os-wslist"))
    hl.dispatch(hl.dsp.exec_cmd(OSCTL .. " overview list"))
end

-- Workspaces 1-9 by numeric id (intent workspaces 1 Work, 2 Focus, 3 Fun are ids with a default name).
-- Always address workspaces by id: focus({ workspace = "name:x" }) creates a second workspace.
local ACTIONS = {
    { id = "apps.terminal", keys = { "SUPER + Return" }, run = exec("os-term") },
    { id = "apps.browser", keys = { "SUPER + B", "SUPER + SHIFT + Return" }, run = exec("firefox") },
    { id = "apps.files", keys = { "SUPER + SHIFT + F" }, run = exec("os-files") },
    { id = "window.close", keys = { "SUPER + W", "SUPER + Q" }, run = function() return hl.dsp.window.close() end },
    { id = "window.fullscreen", keys = { "SUPER + F" }, run = function() return hl.dsp.window.fullscreen({ mode = "fullscreen", action = "toggle" }) end },
    { id = "window.maximize", keys = { "SUPER + ALT + F" }, run = function() return hl.dsp.window.fullscreen({ mode = "maximized", action = "toggle" }) end },
    { id = "window.float", keys = { "SUPER + V" }, run = function() return toggle_float end },
    { id = "window.split", keys = { "SUPER + J" }, run = function() return hl.dsp.layout("togglesplit") end },
    { id = "window.pseudo", keys = { "SUPER + P" }, run = function() return hl.dsp.window.pseudo({ action = "toggle" }) end },
    { id = "apps.launcher", keys = { "SUPER + Space" }, run = osctl("launcher") },
    { id = "capture.ask", keys = { "SUPER + A" }, run = osctl("ask") },
    { id = "apps.conversations", keys = { "SUPER + SHIFT + A" }, run = osctl("sessions") },
    { id = "apps.settings", keys = { "SUPER + comma" }, run = osctl("settings") },
    { id = "system.lock", keys = { "SUPER + L" }, run = exec("/usr/bin/os-lock") },
    { id = "window.focus", keys = { "SUPER" }, each = "arrows", run = function(k) return hl.dsp.focus({ direction = k }) end },
    { id = "workspace.go", keys = { "SUPER" }, each = "digits", run = function(k) return hl.dsp.focus({ workspace = tonumber(k) }) end },
    { id = "workspace.send", keys = { "SUPER + SHIFT" }, each = "digits", run = function(k) return hl.dsp.window.move({ workspace = tonumber(k) }) end },
    { id = "workspace.send_silent", keys = { "SUPER + ALT + SHIFT" }, each = "digits", run = function(k) return hl.dsp.window.move({ workspace = tonumber(k), follow = false }) end },
    { id = "workspace.next", keys = { "SUPER + Tab" }, run = function() return hl.dsp.focus({ workspace = "m+1" }) end },
    { id = "workspace.prev", keys = { "SUPER + SHIFT + Tab" }, run = function() return hl.dsp.focus({ workspace = "m-1" }) end },
    { id = "workspace.last", keys = { "SUPER + CTRL + Tab" }, run = function() return hl.dsp.focus({ workspace = "previous" }) end },
    { id = "window.drag", keys = { "SUPER" }, each = "mouse:272", mouse = true, run = function() return hl.dsp.window.drag() end },
    { id = "window.drag_resize", keys = { "SUPER" }, each = "mouse:273", mouse = true, run = function() return hl.dsp.window.resize() end },
    { id = "window.move", keys = { "SUPER + SHIFT" }, each = "arrows", repeating = true, run = move },
    { id = "window.resize", keys = { "SUPER + CTRL" }, each = "arrows", repeating = true, run = resize },
    { id = "window.narrower", keys = { "SUPER + code:20" }, repeating = true, run = size_by(-SIZE, 0) },
    { id = "window.wider", keys = { "SUPER + code:21" }, repeating = true, run = size_by(SIZE, 0) },
    { id = "window.shorter", keys = { "SUPER + SHIFT + code:20" }, repeating = true, run = size_by(0, -SIZE) },
    { id = "window.taller", keys = { "SUPER + SHIFT + code:21" }, repeating = true, run = size_by(0, SIZE) },
    { id = "window.minimize", keys = { "SUPER + M" }, run = osctl("minimize") },
    { id = "window.pin", keys = { "SUPER + O" }, run = function() return pin end },
    { id = "window.to_scratchpad", keys = { "SUPER + ALT + S" }, run = function() return hl.dsp.window.move({ workspace = "special:scratch", follow = false }) end },
    { id = "apps.scratchpad", keys = { "SUPER + S" }, run = function() return scratch end },
    { id = "workspace.overview", keys = { "SUPER + code:49" }, run = osctl("overview") },
    { id = "workspace.list", keys = { "ALT + W" }, run = function() return ws_list end },
    -- The Tape: held, the key repeats and steps its playhead back through the desktop's snapshots.
    { id = "workspace.scrub_back", keys = { "SUPER + ALT + code:49" }, repeating = true, run = osctl("scrub back") },
    { id = "workspace.scrub_forward", keys = { "SUPER + ALT + SHIFT + code:49" }, repeating = true, run = osctl("scrub forward") },
    { id = "apps.timeline", keys = { "SUPER + H" }, run = osctl("timeline") },
    { id = "workspace.gravity", keys = { "SUPER + G" }, run = osctl("gravity") },
    { id = "window.switch", keys = { "ALT + Tab" }, switch = true },
    { id = "media.volume_up", keys = { "XF86AudioRaiseVolume" }, locked = true, repeating = true, run = osctl("volume up") },
    { id = "media.volume_down", keys = { "XF86AudioLowerVolume" }, locked = true, repeating = true, run = osctl("volume down") },
    { id = "media.mute", keys = { "XF86AudioMute" }, locked = true, run = osctl("volume mute") },
    { id = "media.mic", keys = { "XF86AudioMicMute" }, locked = true, run = osctl("mic mute") },
    { id = "media.brightness_up", keys = { "XF86MonBrightnessUp" }, locked = true, repeating = true, run = osctl("brightness up") },
    { id = "media.brightness_down", keys = { "XF86MonBrightnessDown" }, locked = true, repeating = true, run = osctl("brightness down") },
    { id = "media.play", keys = { "XF86AudioPlay", "XF86AudioPause" }, locked = true, run = osctl("media play") },
    { id = "media.next", keys = { "XF86AudioNext" }, locked = true, run = osctl("media next") },
    { id = "media.prev", keys = { "XF86AudioPrev" }, locked = true, run = osctl("media prev") },
    { id = "system.power", keys = { "SUPER + Escape" }, run = osctl("power") },
    { id = "apps.keys", keys = { "SUPER + slash", "SUPER + K" }, run = osctl("keys") },
    { id = "apps.tiles", keys = { "SUPER + T" }, run = osctl("tiles") },
    { id = "capture.shot_region", keys = { "Print" }, run = osctl("shot region") },
    { id = "capture.shot_full", keys = { "SHIFT + Print" }, run = osctl("shot full") },
    { id = "capture.shot_window", keys = { "SUPER + Print" }, run = osctl("shot window") },
    { id = "capture.record", keys = { "SUPER + SHIFT + R" }, run = osctl("rec") },
    { id = "capture.clipboard", keys = { "SUPER + CTRL + V" }, run = osctl("launcher clipboard") },
    { id = "capture.emoji", keys = { "SUPER + period" }, run = osctl("launcher emoji") },
}

local SETS = {
    digits = { "1", "2", "3", "4", "5", "6", "7", "8", "9" },
    arrows = { "left", "right", "up", "down" },
}

-- ---- keybinds.json: a small JSON reader (objects, arrays, strings, numbers, true/false/null) ----
local function decode(text)
    local pos = 1
    local function ws()
        pos = text:find("[^ \t\r\n]", pos) or (#text + 1)
    end
    local value
    local function str()
        local out = {}
        pos = pos + 1
        while true do
            local c = text:sub(pos, pos)
            if c == "" then
                error("unterminated string")
            elseif c == '"' then
                pos = pos + 1
                return table.concat(out)
            elseif c == "\\" then
                local e = text:sub(pos + 1, pos + 1)
                if e == "u" then
                    local cp = tonumber(text:sub(pos + 2, pos + 5), 16) or 63
                    out[#out + 1] = utf8.char(cp)
                    pos = pos + 6
                else
                    out[#out + 1] = ({ b = "\b", f = "\f", n = "\n", r = "\r", t = "\t" })[e] or e
                    pos = pos + 2
                end
            else
                out[#out + 1] = c
                pos = pos + 1
            end
        end
    end
    function value()
        ws()
        local c = text:sub(pos, pos)
        if c == "{" then
            local obj = {}
            pos = pos + 1
            ws()
            if text:sub(pos, pos) == "}" then
                pos = pos + 1
                return obj
            end
            while true do
                ws()
                if text:sub(pos, pos) ~= '"' then
                    error("expected a key at " .. pos)
                end
                local k = str()
                ws()
                if text:sub(pos, pos) ~= ":" then
                    error("expected ':' at " .. pos)
                end
                pos = pos + 1
                obj[k] = value()
                ws()
                local sep = text:sub(pos, pos)
                pos = pos + 1
                if sep == "}" then
                    return obj
                elseif sep ~= "," then
                    error("expected ',' or '}' at " .. (pos - 1))
                end
            end
        elseif c == "[" then
            local arr = {}
            pos = pos + 1
            ws()
            if text:sub(pos, pos) == "]" then
                pos = pos + 1
                return arr
            end
            while true do
                arr[#arr + 1] = value()
                ws()
                local sep = text:sub(pos, pos)
                pos = pos + 1
                if sep == "]" then
                    return arr
                elseif sep ~= "," then
                    error("expected ',' or ']' at " .. (pos - 1))
                end
            end
        elseif c == '"' then
            return str()
        elseif text:sub(pos, pos + 3) == "true" then
            pos = pos + 4
            return true
        elseif text:sub(pos, pos + 4) == "false" then
            pos = pos + 5
            return false
        elseif text:sub(pos, pos + 3) == "null" then
            pos = pos + 4
            return nil
        end
        local num = text:match("^-?%d+%.?%d*[eE]?[-+]?%d*", pos)
        if not num or num == "" then
            error("unexpected '" .. c .. "' at " .. pos)
        end
        pos = pos + #num
        return tonumber(num)
    end
    return value()
end

local function read_user()
    local f = io.open(home .. "/.config/os/keybinds.json", "r")
    if not f then
        return {}
    end
    local text = f:read("a")
    f:close()
    local ok, data = pcall(decode, text)
    if not ok or type(data) ~= "table" then
        print("os: ~/.config/os/keybinds.json is not valid JSON, using the default shortcuts: " .. tostring(data))
        return {}
    end
    return data
end

-- ---- binding ----
local function bind(combo, dispatcher, opts)
    local ok, err = pcall(hl.bind, combo, dispatcher, opts)
    if not ok then
        print("os: shortcut " .. combo .. " was not bound: " .. tostring(err))
    end
end

-- "MODS + KEY" split into its modifiers ("" when none) and its key.
local function split(combo)
    local mods, key = combo:match("^(.*)%s*%+%s*(.-)$")
    if not mods then
        return "", combo
    end
    return (mods:gsub("%s*%+?%s*$", "")), key
end
local function join(mods, key)
    if mods == "" then
        return key
    end
    return mods .. " + " .. key
end
local function shifted(combo)
    local mods, key = split(combo)
    if (" " .. mods:upper() .. " "):find("[ +]SHIFT[ +]") then
        return nil
    end
    return join(mods == "" and "SHIFT" or mods .. " + SHIFT", key)
end

local user = read_user()
local overrides = type(user.binds) == "table" and user.binds or {}

-- The window switcher (the shell's Island strip): the first press of a switch combination enters the
-- os-switch submap, where the same key (Shift: backwards) moves the highlight, releasing the modifier
-- focuses the window and Esc leaves it as it was.
local switch_keys = {}
-- The combinations of the workspace list (Alt+W or the user's own): inside its submap they close it.
local list_keys = {}
local function switch(dir)
    return function()
        hl.dispatch(hl.dsp.submap("os-switch"))
        hl.dispatch(hl.dsp.exec_cmd(OSCTL .. " switch " .. dir))
    end
end
local function switch_end(how)
    return function()
        hl.dispatch(hl.dsp.exec_cmd(OSCTL .. " switch " .. how))
        hl.dispatch(hl.dsp.submap("reset"))
    end
end

-- Binds every action of the table: once for the global map (`collect` notes the switch combinations)
-- and again inside the os-esc submap (below), so every shortcut works there too.
local function bind_actions(collect)
    for _, a in ipairs(ACTIONS) do
        local keys = a.keys
        local o = overrides[a.id]
        if o == "none" then
            keys = {}
        elseif type(o) == "table" then
            keys = o
        elseif type(o) == "string" then
            keys = { o }
        end
        local opts = { description = a.id, repeating = a.repeating or nil, locked = a.locked or nil, mouse = a.mouse or nil }
        for _, combo in ipairs(type(keys) == "table" and keys or {}) do
            if type(combo) ~= "string" or combo == "" then
                if collect then
                    print("os: " .. a.id .. ": ignored a combination that is not text")
                end
            elseif a.switch then
                bind(combo, switch("next"), { description = a.id })
                local back = shifted(combo)
                if back then
                    bind(back, switch("prev"))
                end
                if collect then
                    switch_keys[#switch_keys + 1] = combo
                end
            elseif a.each then
                for _, k in ipairs(SETS[a.each] or { a.each }) do
                    bind(join(combo, k), a.run(k), opts)
                    if a.id == "window.drag" then
                        -- The shell follows a window drag: dropped on a workspace tab in the top bar, the
                        -- window moves to that workspace (os-shell bar/wsdrop.rs). Bound after the drag itself.
                        bind(join(combo, k), hl.dsp.exec_cmd(OSCTL .. " drag start"))
                        bind(join(combo, k), hl.dsp.exec_cmd(OSCTL .. " drag end"), { release = true })
                    end
                end
            else
                bind(combo, a.run(), opts)
                if collect and a.id == "workspace.list" then
                    list_keys[#list_keys + 1] = combo
                end
            end
        end
    end
end
bind_actions(true)

-- Releasing the switch modifier commits. Bind matching cannot be trusted with that release: the
-- modifier went down before the first Tab entered os-switch, and once Alt+Tab fired, Hyprland 0.57
-- dropped the release bind on Alt even when it was transparent (the strip stayed up until Enter). The
-- raw key event comes before any bind is matched, so the release is read there: an xkb keycode and a
-- state (0 up, 1 down). The release binds stay only for a Hyprland without the event.
local MOD_CODES = { ALT = { 64, 108 }, SUPER = { 133, 134 }, CTRL = { 37, 105 } }
local MOD_KEYS = { ALT = { "ALT_L", "ALT_R" }, SUPER = { "SUPER_L", "SUPER_R" }, CTRL = { "Control_L", "Control_R" } }
local function on_switch_release()
    local ok, current = pcall(hl.get_current_submap)
    if ok and current == "os-switch" then
        switch_end("commit")()
    elseif not ok then
        hl.dispatch(hl.dsp.exec_cmd(OSCTL .. " switch release"))
    end
end
local release_codes = {}
local switch_mods = {}
for _, combo in ipairs(switch_keys) do
    local mods = split(combo):upper()
    for mod, codes in pairs(MOD_CODES) do
        if (" " .. mods .. " "):find("[ +]" .. mod .. "[ +]") and not switch_mods[mod] then
            switch_mods[mod] = true
            for _, code in ipairs(codes) do
                release_codes[code] = true
            end
        end
    end
end
-- Alt held over the dock shows its resize handles (os-shell dockscale.rs): Alt's press and release are
-- told to the shell from the same raw event. The event only watches: Alt still reaches the focused app
-- and every bind with it.
local DOCK_ALT = {}
for _, code in ipairs(MOD_CODES.ALT) do
    DOCK_ALT[code] = true
end
local key_event = type(hl.on) == "function" and pcall(hl.on, "input.keyboard.key", function(code, _, state)
    if state == 0 and release_codes[code] then
        on_switch_release()
    end
    if DOCK_ALT[code] and (state == 0 or state == 1) then
        hl.dispatch(hl.dsp.exec_cmd(OSCTL .. " dock alt " .. (state == 1 and "down" or "up")))
    end
end)
if not key_event then
    for mod in pairs(switch_mods) do
        for _, key in ipairs(MOD_KEYS[mod]) do
            bind(key, on_switch_release, { release = true, ignore_mods = true, submap_universal = true, non_consuming = true, transparent = true })
        end
    end
end

hl.define_submap("os-switch", function()
    for _, combo in ipairs(switch_keys) do
        bind(combo, hl.dsp.exec_cmd(OSCTL .. " switch next"), { repeating = true })
        local back = shifted(combo)
        if back then
            bind(back, hl.dsp.exec_cmd(OSCTL .. " switch prev"), { repeating = true })
        end
    end
    -- Enter goes to the highlighted window, Esc leaves things as they were.
    for _, key in ipairs({ "Return", "KP_Enter" }) do
        bind(key, switch_end("commit"), { ignore_mods = true })
    end
    bind("Escape", switch_end("cancel"), { ignore_mods = true })
    -- A press on the strip must reach the shell (it commits the window clicked): without a bind of its
    -- own the catchall below took the button, cancelled and swallowed the click.
    bind("mouse:272", function() end, { ignore_mods = true, non_consuming = true })
    -- Shift (backwards) is pressed and released inside the switch; any other key leaves it as it was.
    -- Without this, a lost modifier release (the host took Alt+Tab, the pointer left the VM) kept every
    -- other shortcut dead until Alt or Esc was pressed again: Super goes back to the normal binds at once.
    for _, key in ipairs({ "Shift_L", "Shift_R" }) do
        bind(key, function() end, { ignore_mods = true })
    end
    bind("catchall", switch_end("cancel"), { ignore_mods = true })
end)

-- The workspace list: a digit goes to that workspace and closes it, the arrows move its highlight, Enter
-- goes to the highlighted window or workspace, Esc (or the list's own combination again) closes it. The
-- modifier may still be held. The shell leaves the submap whenever the list closes (a click, a digit)
-- and while the new-workspace card takes a sentence; other keys reach the list's surface.
local function list_cmd(args)
    return hl.dsp.exec_cmd(OSCTL .. " overview " .. args)
end
local function list_end(args)
    return function()
        hl.dispatch(list_cmd(args))
        hl.dispatch(hl.dsp.submap("reset"))
    end
end
hl.define_submap("os-wslist", function()
    for _, k in ipairs(SETS.digits) do
        bind(k, list_end("go " .. k), { ignore_mods = true })
    end
    for _, k in ipairs(SETS.arrows) do
        bind(k, list_cmd("key " .. k), { ignore_mods = true, repeating = true })
    end
    for _, key in ipairs({ "Return", "KP_Enter" }) do
        bind(key, list_cmd("key enter"), { ignore_mods = true })
    end
    bind("Escape", list_end("close"), { ignore_mods = true })
    for _, combo in ipairs(list_keys) do
        bind(combo, list_end("close"))
    end
    -- A press on the list must reach its surface (a card, a window, the new-workspace card).
    bind("mouse:272", function() end, { ignore_mods = true, non_consuming = true })
end)

-- While Settings records a new combination it enters this submap (and resets it when done), so the
-- combination reaches Settings instead of running the action that has it now.
hl.define_submap("os-record", function()
    bind("CTRL + ALT + SUPER + Escape", hl.dsp.submap("reset"))
end)

-- The user's own shortcuts: a command, an os-ctl verb or a prompt for the agent.
local function quote(s)
    return "'" .. tostring(s):gsub("'", "'\\''") .. "'"
end
local function custom_cmd(c)
    if type(c.command) == "string" then
        return c.command
    elseif type(c.osctl) == "string" then
        local words = {}
        for w in c.osctl:gmatch("%S+") do
            words[#words + 1] = quote(w)
        end
        return OSCTL .. " " .. table.concat(words, " ")
    elseif type(c.ask) == "string" then
        return OSCTL .. " say " .. quote(c.ask)
    end
end
local function bind_custom()
    for _, c in ipairs(type(user.custom) == "table" and user.custom or {}) do
        local cmd = type(c) == "table" and type(c.keys) == "string" and c.keys ~= "" and custom_cmd(c)
        if cmd then
            bind(c.keys, hl.dsp.exec_cmd(cmd), { description = "custom." .. tostring(c.name or c.keys) })
        end
    end
end
bind_custom()

-- While the shell has something open (a panel, a dropdown, the open input...), it enters this submap and
-- resets it when nothing is open (os-shell escape.rs). Every shortcut works as in the global map; Esc
-- closes the innermost open thing whichever window has the keyboard, instead of reaching the app.
hl.define_submap("os-esc", function()
    bind_actions(false)
    bind_custom()
    bind("Escape", hl.dsp.exec_cmd(OSCTL .. " escape"))
end)
