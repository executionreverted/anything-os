-- Intent workspaces (owned by the OS; root-owned). Loaded by /etc/os/hypr/hyprland.lua with pcall.
-- Reads ~/.local/state/os/workspaces/layout.txt (written by `os-ws sync`) as DATA: string patterns only,
-- nothing from it is executed. Names workspaces 1-9, registers one Lua layout per tiled workspace,
-- tiles/floats windows in-process when they open or move, and starts the os-ws supervisor.
-- See docs/workspaces.md section 5. Verified on Hyprland 0.57 (image/remote-ws-probe-api.sh):
-- window.open receives an HL.Window userdata (address, class, pid, floating, workspace.id), hl.dispatch
-- works inside the hook, ctx.area/ctx.targets/t.window.class/t:place work in recalculate.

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
                    OS_WS[tonumber(id)] = { name = name, mode = mode, default_slot = def, columns = c, apps = {} }
                end
            end
            local wid, class, slot = line:match("^app (%d) ([%w%._%-]+) (%S+)$")
            if wid and OS_WS[tonumber(wid)] and #class <= 64 and valid_slot(slot) then
                OS_WS[tonumber(wid)].apps[class] = slot
            end
        end
    end
    f:close()
end

local function slot_for(spec, w)
    local s = w and w.class and spec.apps[w.class]
    if not s or s == "tiles" then
        s = spec.default_slot
    end
    return s
end

local function make_slots(spec)
    return {
        recalculate = function(ctx)
            local a = ctx.area
            local boxes, x = {}, a.x
            for _, col in ipairs(spec.columns) do
                local w = a.w * col[2]
                boxes[col[1]] = { x = x, y = a.y, w = w, h = a.h }
                x = x + w
            end
            local groups, order = {}, {}
            for _, t in ipairs(ctx.targets) do
                local s = slot_for(spec, t.window)
                if not boxes[s] or s == "tiles" then
                    s = spec.default_slot
                end
                if not groups[s] then
                    groups[s] = {}
                    order[#order + 1] = s
                end
                table.insert(groups[s], t)
            end
            for _, s in ipairs(order) do
                local box, list = boxes[s], groups[s]
                if box then
                    local h = box.h / #list
                    for i, t in ipairs(list) do
                        t:place({ x = box.x, y = box.y + (i - 1) * h, w = box.w, h = h })
                    end
                end
            end
        end,
        layout_msg = function(ctx, msg)
            return true
        end,
    }
end

local ok_load, err_load = pcall(load_data)
if not ok_load then
    print("os-slots: layout.txt ignored: " .. tostring(err_load))
end

for id, spec in pairs(OS_WS) do
    local rule = { workspace = tostring(id), default_name = spec.name, persistent = true }
    if spec.mode == "tiled" then
        local ok = pcall(hl.layout.register, "os-slots-" .. id, make_slots(spec))
        if ok then
            rule.layout = "lua:os-slots-" .. id
        end
    elseif spec.mode == "monocle" then
        rule.layout = "monocle"
    end
    pcall(hl.workspace_rule, rule)
end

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

-- In-process tiling: windows on a tiled/monocle intent workspace tile; elsewhere they keep the
-- os-float-all behaviour. Special workspaces (id < 1) are left alone. 0.57 exposes no modal flag on
-- HL.Window, so dialogs on a tiled intent workspace tile too (open question in the doc).
local function retile(w)
    if not w or not w.workspace then
        return
    end
    local addr = tostring(w.address)
    if not addr:match("^0x%x+$") then
        return
    end
    local wsid = w.workspace.id
    if type(wsid) ~= "number" or wsid < 1 then
        return
    end
    local spec = OS_WS[wsid]
    local want_tiled = spec ~= nil and spec.mode ~= "floating"
    local sel = "address:" .. addr
    if want_tiled and w.floating then
        hl.dispatch(hl.dsp.window.float({ action = "unset", window = sel }))
    elseif not want_tiled and not w.floating then
        hl.dispatch(hl.dsp.window.float({ action = "set", window = sel }))
    end
end

pcall(hl.on, "window.open", function(w)
    local ok, moved = pcall(take_expected_browser, w)
    if not (ok and moved) then
        pcall(retile, w)
    end
end)
pcall(hl.on, "window.move_to_workspace", function(w)
    pcall(retile, w)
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
