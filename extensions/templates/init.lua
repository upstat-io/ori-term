-- What the first pane of each tab is marked with, so that an open template is found again,
-- also by new code and after its tabs were moved.
local VARIABLE = "template"

local function below(base, path)
    if path == "" then return base end
    if path:match("^[~/\\]") or path:match("^%a:") then return path end
    return base .. "/" .. path
end

-- A row cuts a long text at its end, where a path says most.
local LONGEST = 40
local function shortened(path)
    local from = utf8.len(path) and utf8.len(path) > LONGEST and utf8.offset(path, -LONGEST)
    return from and "…" .. path:sub(from) or path
end

local function find(matches)
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do
            for _, pane in ipairs(tab.panes) do
                if matches(tab, pane) then return pane.id end
            end
        end
    end
end

local function open(name, template)
    local starts = {}
    for _, tab in ipairs(template.tabs) do
        local all = {}
        for i, pane in ipairs(#tab.panes > 0 and tab.panes or { { command = {}, directory = "" } }) do
            local spec = { directory = below(template.directory, pane.directory), command = pane.command }
            if i == 1 then
                local id = ori.tab.new(spec)
                all[1] = find(function(t) return t.id == id end)
                if tab.name ~= "" then ori.tab.rename({ tab = id, name = tab.name }) end
            else
                spec.pane, spec.side = all[pane.of] or all[i - 1], pane.side
                all[i] = ori.pane.split(spec)
            end
        end
        starts[#starts + 1] = all[1]
        ori.pane.show({ pane = all[1] })
    end
    -- Last, so that one that failed on the way does not count as open.
    for _, pane in ipairs(starts) do ori.pane.variable({ pane = pane, name = VARIABLE, value = name }) end
    if starts[1] then ori.pane.show({ pane = starts[1] }) end
end

ori.command({ id = "templates.open", run = function(given)
    local list = ori.settings.get({ id = "templates.list" })
    local function go(name)
        if not list[name] then error("Project template \"" .. name .. "\" does not exist. Check the name in your script or shortcut, or add the template in settings.", 0) end
        local there = find(function(_, pane) return pane.variables[VARIABLE] == name end)
        if there then return ori.pane.show({ pane = there }) end
        local ok, problem = pcall(open, name, list[name])
        if ok then return end
        problem = tostring(problem):gsub("^.-%.lua:%d+: ", "")
        -- Here and not on the desktop, which is silent about the pane that is looked at.
        ori.pick({ hint = "Could not open project template \"" .. name .. "\"", items = { { title = (problem:gsub('"([^"]+)"', function(path) return '"' .. shortened(path) .. '"' end)) } }, done = function() end })
        error(problem, 0)
    end
    if given.name ~= "" then return go(given.name) end
    local items = {}
    for name, template in pairs(list) do items[#items + 1] = { title = name, detail = template.directory } end
    table.sort(items, function(a, b) return a.title < b.title end)
    ori.pick({
        hint = #items > 0 and "Search project templates" or "No project templates are set up yet. Add them in settings.",
        items = items,
        done = function(name) if name then go(name) end end,
    })
end })
