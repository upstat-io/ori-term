local FLAG = "attention.waits"

-- Those that wait, the longest first, each with what it asked by.
local waiting = {}

local function position(pane)
    for i, one in ipairs(waiting) do
        if one.pane == pane then return i end
    end
end

local function looked_at(id)
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.focused and window.tabs or {}) do
            for _, pane in ipairs(tab.active and tab.panes or {}) do
                if pane.id == id then return pane.focused end
            end
        end
    end
    return false
end

local function forget(pane)
    local at = position(pane)
    if not at then return end
    table.remove(waiting, at)
    -- It may be gone.
    pcall(ori.pane.flag, { name = FLAG, pane = pane })
end

local function ask(pane, by)
    local wanted = false
    for _, one in ipairs(ori.settings.get({ id = "attention.on" })) do wanted = wanted or one == by end
    -- Looked up now and not at the last change of focus, or a flag could come to stay on a
    -- pane that was gone to meanwhile.
    if not wanted or position(pane) or looked_at(pane) then return end
    waiting[#waiting + 1] = { pane = pane, by = by }
    ori.pane.flag({ name = FLAG, text = "waiting", color = "danger", pane = pane })
end

ori.on("pane.variable_changed", function(e)
    if e.name ~= "status" then return end
    if e.value == "waiting" then return ask(e.pane, "status") end
    local at = position(e.pane)
    if at and waiting[at].by == "status" then forget(e.pane) end
end)
ori.on("pane.notified", function(e) ask(e.pane, "notification") end)
ori.on("pane.rang", function(e) ask(e.pane, "bell") end)
ori.on("pane.asked", function(e)
    if e.hidden then ask(e.pane, "password") end
end)
ori.on("pane.focused", function(e) forget(e.pane) end)

ori.command({ id = "attention.next", run = function()
    while waiting[1] do
        local pane = waiting[1].pane
        forget(pane)
        -- One that was closed is passed over.
        if pcall(ori.pane.show, { pane = pane }) then return end
    end
end })
