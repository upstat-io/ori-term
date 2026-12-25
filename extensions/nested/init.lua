local MODE = "nested.keys"

-- What the person decided for a pane, which holds until something else runs there.
local decided = {}
local on = false
-- Our own leaves that were not told back yet. Any other was the person's key.
local leaving = 0

local function current()
    local windows = ori.app.state()
    for _, window in ipairs(windows) do
        if window.focused or #windows == 1 then
            for _, tab in ipairs(window.tabs) do
                for _, pane in ipairs(tab.active and tab.panes or {}) do
                    if pane.focused then return pane, window.mode end
                end
            end
        end
    end
end

local function wants(pane)
    if decided[pane.id] ~= nil then return decided[pane.id] end
    for _, name in ipairs(ori.settings.get({ id = "nested.programs" })) do
        if name == pane.running then return true end
    end
    return false
end

local function update()
    local pane, mode = current()
    local wanted = pane ~= nil and wants(pane)
    if wanted and not on then
        -- One that the person is in comes first; its end is told.
        if mode then return end
        on = true
        ori.keys.enter({
            name = MODE, title = "Sending all shortcuts to " .. (pane.running or pane.program), others = "program",
            keep = ori.settings.get({ id = "nested.keep" }),
            keys = { [ori.settings.get({ id = "nested.leave" })] = "keys.leave" },
        })
    elseif on and not wanted then
        on, leaving = false, leaving + 1
        ori.keys.leave()
    end
end

ori.on("pane.program_changed", function(e)
    decided[e.pane] = nil
    update()
end)
ori.on("pane.selected", update)
ori.on("pane.focused", update)
ori.on("pane.closed", function(e) decided[e.pane] = nil end)
ori.on("keys.mode_changed", function(e)
    if e.mode then return end
    if leaving > 0 then
        leaving = leaving - 1
    elseif on then
        on = false
        local pane = current()
        if pane then decided[pane.id] = false end
    end
    update()
end)

ori.command({ id = "nested.toggle", run = function()
    local pane = current()
    if not pane then return end
    decided[pane.id] = not wants(pane)
    update()
end })
