-- Intent workspaces (owned by the OS; root-owned). Loaded by /etc/os/hypr/hyprland.lua with pcall.
-- Reads ~/.local/state/os/workspaces/layout.txt (written by `os-ws sync`) as DATA: string patterns only,
-- nothing from it is executed. Names workspaces 1-9, gives each its Hyprland layout (dwindle or monocle;
-- the tiles stay under the windows), floats windows on floating workspaces and
-- starts the os-ws supervisor. See docs/workspaces.md section 5. Verified on Hyprland 0.57
-- (image/remote-ws-probe-api.sh): window.open receives an HL.Window userdata (address, class, pid,
-- floating, workspace.id) and hl.dispatch works inside the hook.

local HOME = os.getenv("HOME") or ""
-- OS_WS_LAYOUT_OVERRIDE / OS_WS_STATE_OVERRIDE: set only by tests that load a copy via `hyprctl eval`.
local STATE = OS_WS_STATE_OVERRIDE or (HOME .. "/.local/state/os/workspaces")
local DATA = OS_WS_LAYOUT_OVERRIDE or (STATE .. "/layout.txt")
local SUPERVISOR = "/usr/local/bin/os-ws daemon --supervise"
OS_WS = {}

local function valid_slot(s)
    return type(s) == "string" and #s <= 16 and s:match("^[a-z][a-z0-9%-]*$") ~= nil
end

local function parse_columns(s)
    local cols, sum = {}, 0
    for slot, frac in s:gmatch("([^:,]+):([%d%.]+)") do
        local f = tonumber(frac)
        if not valid_slot(slot) or not f or f < 0.1 or f > 1 or #cols >= 4 then
            return nil
        end
        cols[#cols + 1] = { slot, f }
        sum = sum + f
    end
    if #cols == 0 or sum < 0.99 or sum > 1.01 then
        return nil
    end
    return cols
end

local function load_data()
    local f = io.open(DATA, "r")
    if not f then
        return
    end
    local n = 0
    for line in f:lines() do
        n = n + 1
        if n > 200 then
            break
        end
        if #line <= 256 then
            local id, name, mode, def, cols = line:match("^ws (%d) (%S+) (%a+) (%S+) (%S+)$")
            if id and #name <= 24 and name:match("^[a-z][a-z0-9%-]*$") and valid_slot(def)
                and (mode == "tiled" or mode == "monocle" or mode == "floating") then
                local c = parse_columns(cols)
                if c and tonumber(id) >= 1 then
                    OS_WS[tonumber(id)] = { name = name, mode = mode }
                end
            end
        end
    end
    f:close()
end

-- Layout per mode: tiled = dwindle, monocle = monocle, floating = dwindle with every window floated by
-- the hooks below. The tiles are the desktop layer under the windows: no column is kept free for them.
local applied = {}

local function apply_rule(id, spec)
    local layout = spec.mode == "monocle" and "monocle" or "dwindle"
    if applied[id] ~= layout then
        applied[id] = layout
        pcall(hl.workspace_rule, { workspace = tostring(id), default_name = spec.name, persistent = true, layout = layout })
    end
end

local function apply_rules()
    for id, spec in pairs(OS_WS) do
        apply_rule(id, spec)
    end
end

local ok_load, err_load = pcall(load_data)
if not ok_load then
    print("os-slots: layout.txt ignored: " .. tostring(err_load))
end
apply_rules()

-- A browser window that os-ws asked for (expect-browser: "ws=<id> until=<epoch s>") goes to that
-- workspace even when the running Firefox process opened it (no pid match for the exec rule).
local function take_expected_browser(w)
    if not w.class or not w.class:match("^firefox") then
        return false
    end
    local f = io.open(STATE .. "/expect-browser", "r")
    if not f then
        return false
    end
    local line = f:read("*l") or ""
    f:close()
    local id, til = line:match("^ws=(%d) until=(%d+)$")
    os.remove(STATE .. "/expect-browser")
    id, til = tonumber(id), tonumber(til)
    if not id or not til or os.time() > til or not OS_WS[id] then
        return false
    end
    if w.workspace and w.workspace.id ~= id then
        hl.dispatch(hl.dsp.window.move({ workspace = id, window = "address:" .. tostring(w.address) }))
        return true
    end
    return false
end

-- Floating intent workspaces: windows float there and tile again when they leave. A window rule floats
-- the ones that open there (before they are shown); the hooks float windows moved onto such a
-- workspace and tile, when they leave it, only the windows floated this way (a window the user floated
-- stays floating). Special workspaces (id < 1) are left alone.
for id, spec in pairs(OS_WS) do
    if spec.mode == "floating" then
        pcall(hl.window_rule, { name = "os-ws-float-" .. id, match = { workspace = tostring(id) }, float = true, center = true })
    end
end

local floated = {}

local function address_of(w)
    local addr = w and tostring(w.address) or ""
    return addr:match("^0x%x+$") and addr or nil
end

local function place(w, opened)
    local addr = address_of(w)
    if not addr or not w.workspace then
        return
    end
    local wsid = w.workspace.id
    if type(wsid) ~= "number" or wsid < 1 then
        return
    end
    local spec = OS_WS[wsid]
    local sel = "address:" .. addr
    if spec and spec.mode == "floating" then
        if not w.floating then
            hl.dispatch(hl.dsp.window.float({ action = "set", window = sel }))
            hl.dispatch(hl.dsp.window.center({ window = sel }))
        end
        floated[addr] = true
    elseif floated[addr] and not opened then
        floated[addr] = nil
        if w.floating then
            hl.dispatch(hl.dsp.window.float({ action = "unset", window = sel }))
        end
    end
end

pcall(hl.on, "window.open", function(w)
    local addr = address_of(w)
    if addr then
        floated[addr] = nil -- Hyprland reuses addresses
    end
    local ok, moved = pcall(take_expected_browser, w)
    if not (ok and moved) then
        pcall(place, w, true)
    end
end)
pcall(hl.on, "window.move_to_workspace", function(w)
    pcall(place, w, false)
end)
pcall(hl.on, "window.close", function(w)
    local addr = address_of(w)
    if addr then
        floated[addr] = nil
    end
end)

-- Start the workspace supervisor once per compositor start (it exits with this Hyprland instance).
-- Only when the binary is installed, so a missing os-ws never shows an exec error.
pcall(hl.on, "hyprland.start", function()
    local f = io.open("/usr/local/bin/os-ws", "r")
    if f then
        f:close()
        hl.exec_cmd(SUPERVISOR)
    end
end)
