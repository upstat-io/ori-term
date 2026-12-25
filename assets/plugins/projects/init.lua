local function name(path)
    return path:match("([^/\\]+)[/\\]*$") or path
end

-- Tabs first, then folders, none of them twice.
local function gather()
    local items, known = {}, {}
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do
            for _, pane in ipairs(tab.panes) do
                if pane.directory and (pane.focused or #tab.panes == 1) and not known[pane.directory] then
                    known[pane.directory] = true
                    items[#items + 1] = { title = tab.name or name(pane.directory), detail = "Open tab  " .. pane.directory, value = { tab = tab.id, path = pane.directory } }
                end
            end
        end
    end
    return items, known
end

local function add(items, known, path)
    if known[path] then return end
    known[path] = true
    items[#items + 1] = { title = name(path), detail = path, value = { path = path } }
end

ori.command({ id = "projects.open", run = function()
    local items, known = gather()
    local open = true
    local list
    local function refresh()
        if open then ori.picker.items({ id = list, items = items }) end
    end
    list = ori.pick({
        hint = "Search project folders and open tabs",
        items = items,
        actions = {
            { keys = "ctrl+o", name = "tab", title = "Open in new tab" },
            { keys = "ctrl+s", name = "split", title = "Open in split pane" },
        },
        done = function(value, action)
            open = false
            if not value then return end
            if action == "split" then return ori.pane.split({ directory = value.path }) end
            if value.tab and not action then return ori.tab.show({ tab = value.tab }) end
            ori.tab.new({ directory = value.path })
        end,
    })
    for _, folder in ipairs(ori.settings.get({ id = "projects.folders" })) do
        local ok, found = pcall(ori.files.list, { directory = folder })
        for _, entry in ipairs(ok and found or {}) do
            if entry.directory and entry.name:sub(1, 1) ~= "." then add(items, known, entry.path) end
        end
        if not ok then ori.log(found) end
    end
    refresh()
    ori.run({ "zoxide", "query", "--list", seconds = 5 }, function(result)
        if not result or result.code ~= 0 then return end
        for path in result.output:gmatch("[^\r\n]+") do add(items, known, path) end
        refresh()
    end)
end })
