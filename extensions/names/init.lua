-- The project of the directory of each tab, so that git is asked once for each move.
local known = {}
local home

local function base(path) return path:match("([^/\\]+)[/\\]*$") or path end

local function find(id)
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do
            if tab.id == id then return tab end
        end
    end
end

local function has(list, wanted)
    for _, one in ipairs(list) do
        if one == wanted then return true end
    end
    return false
end

local name

-- The name of the repository's top folder, or of the folder itself. Unknown until git
-- answered, which then comes back to the tab.
local function project(tab, directory)
    local last = known[tab]
    if last and last.directory == directory then return last.project end
    local now = { directory = directory }
    known[tab] = now
    ori.run({ "git", "-C", directory, "rev-parse", "--show-toplevel", seconds = 5 }, function(result)
        local top = result and result.code == 0 and result.output:match("^[^\r\n]+")
        now.project = directory == home and "~" or base(top or directory)
        if known[tab] == now then name(tab) end
    end)
end

function name(id)
    local tab = find(id)
    if not tab then return end
    local pane
    for _, one in ipairs(tab.panes) do pane = one.focused and one or pane end
    if not pane then return end
    local parts = {}
    if not has(ori.settings.get({ id = "names.own" }), pane.running) then
        for _, what in ipairs(ori.settings.get({ id = "names.show" })) do
            local part = nil
            if what == "program" then
                part = pane.running
            elseif pane.directory then
                part = project(id, pane.directory)
                -- The old name stands until the new one is whole.
                if not part then return end
            end
            parts[#parts + 1] = part
        end
    end
    local text = table.concat(parts, ori.settings.get({ id = "names.between" }))
    if text == (tab.name or "") then return end
    ori.tab.rename({ tab = id, name = text, auto = true })
end

local function name_all()
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do name(tab.id) end
    end
end

for _, event in ipairs({ "tab.opened", "pane.selected", "pane.moved", "pane.program_changed" }) do
    ori.on(event, function(e) name(e.tab) end)
end
-- One that went to another window is told as closed too, and keeps its id.
ori.on("tab.closed", function(e)
    if not find(e.tab) then known[e.tab] = nil end
end)
ori.on("tab.renamed", function(e)
    if not e.name then name(e.tab) end
end)
ori.on("settings.changed", function(e)
    for _, id in ipairs(e.settings) do
        if id:match("^names%.") then return name_all() end
    end
end)

-- git knows the home directory on every system.
ori.run({ "git", "-c", "names.home=~", "config", "--type=path", "names.home", seconds = 5 }, function(result)
    home = result and result.output:match("^[^\r\n]+")
    name_all()
end)
