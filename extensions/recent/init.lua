local MODE = "recent.walk"

-- The tabs by when they were last gone to, the newest first.
ori.state.order = ori.state.order or {}
local order = ori.state.order

local function used(id)
    for i, one in ipairs(order) do
        if one == id then table.remove(order, i) break end
    end
    table.insert(order, 1, id)
end

-- All tabs by their id, with the window each is in, and the tab one is in.
local function gather()
    local tabs, here = {}, nil
    local windows = ori.app.state()
    for _, window in ipairs(windows) do
        for _, tab in ipairs(window.tabs) do
            tab.window = window.id
            tabs[tab.id] = tab
            if tab.active and (window.focused or not here) then here = tab end
        end
    end
    return tabs, here
end

-- The tabs but the one that one is in, in their order. Those that closed are forgotten.
local function others()
    local tabs, here = gather()
    local out = {}
    for i = #order, 1, -1 do
        if not tabs[order[i]] then table.remove(order, i) end
    end
    for _, id in ipairs(order) do
        if id ~= here.id then out[#out + 1] = tabs[id] end
    end
    return out, here
end

-- While the keys are held, the tabs in the order they had before, and which is on show.
-- Those passed on the way are not used.
local walk

ori.on("pane.selected", function(e)
    if not walk then used(e.tab) end
end)
ori.on("keys.mode_changed", function(e)
    if not walk or e.mode == MODE then return end
    walk = nil
    local _, here = gather()
    if here then used(here.id) end
end)

ori.command({ id = "recent.switch", run = function(given)
    if not walk then
        local all, here = others()
        walk = { ids = { here.id }, at = 1 }
        for _, tab in ipairs(all) do
            if tab.window == here.window then table.insert(walk.ids, tab.id) end
        end
        ori.keys.enter({ name = MODE, title = "Switching tabs by recent use", keys = { escape = "keys.leave" }, others = "usual", while_held = true })
    end
    walk.at = (walk.at - 1 + (given.back and -1 or 1)) % #walk.ids + 1
    -- It may have closed meanwhile.
    pcall(ori.tab.show, { tab = walk.ids[walk.at] })
end })

ori.command({ id = "recent.last", run = function()
    local all, here = others()
    for _, tab in ipairs(all) do
        if tab.window == here.window then return ori.tab.show({ tab = tab.id }) end
    end
end })

ori.command({ id = "recent.open", run = function()
    local items = {}
    for _, tab in ipairs((others())) do
        local pane = tab.panes[1]
        for _, one in ipairs(tab.panes) do pane = one.focused and one or pane end
        items[#items + 1] = { title = tab.name or pane.title, detail = pane.directory, value = { tab = tab.id } }
    end
    ori.pick({
        hint = #items > 0 and "Search open tabs by recent use" or "No other tabs are open",
        items = items,
        done = function(value) if value then ori.tab.show(value) end end,
    })
end })

-- It is loaded with the second tab, when the order of the two is plain. Later ones, as
-- after it was turned on, stand in the order of the bar until they are used.
if #order == 0 then
    local tabs, here = gather()
    local all = {}
    for id in pairs(tabs) do all[#all + 1] = id end
    table.sort(all, function(a, b) return a > b end)
    for _, id in ipairs(all) do order[#order + 1] = id end
    if here then used(here.id) end
end
