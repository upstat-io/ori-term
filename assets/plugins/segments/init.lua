local function wants()
    local out = {}
    for at, name in ipairs(ori.settings.get({ id = "segments.show" })) do out[name] = at end
    return out
end

-- What each window shows, or all of them.
local function show(name, text, window)
    local id = "segments." .. name .. (window or "")
    local at = wants()[name]
    if at and text ~= "" then
        ori.view.show({ id = id, place = "status_end", order = at, view = text, window = window })
    else
        pcall(ori.view.hide, { id = id })
    end
end

-- The directory of the pane that has the keyboard in each window, or would have it.
local function places()
    local out = {}
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do
            for _, pane in ipairs(tab.panes) do
                if tab.active and pane.focused then out[window.id] = pane.directory or "" end
            end
        end
    end
    return out
end

-- One question at a time for each window; what changed meanwhile is asked about after it.
local asking = {}
local function ask(window, directory)
    if not wants().branch or directory == "" then return show("branch", "", window) end
    if asking[window] then asking[window] = "again" return end
    asking[window] = "once"
    ori.run({ "git", "-C", directory, "rev-parse", "--abbrev-ref", "HEAD", seconds = 5 }, function(result)
        local again = asking[window] == "again"
        asking[window] = nil
        if again then return ask(window, places()[window] or "") end
        show("branch", result and result.code == 0 and result.output:gsub("%s+$", "") or "", window)
    end)
end

local function every()
    for window, directory in pairs(places()) do ask(window, directory) end
end

-- Asking where all panes are costs something each time, so only whoever shows the branch pays it.
local function branch()
    if wants().branch then every() end
end

-- A command that ended may have changed it, and so may going somewhere else.
for _, event in ipairs({ "pane.selected", "pane.moved", "pane.command_finished" }) do ori.on(event, branch) end
ori.on("pane.program_changed", function(e) if not e.program then branch() end end)

local function clock()
    show("clock", wants().clock and os.date(ori.settings.get({ id = "segments.clock" })) or "")
end
ori.while_seen(60, clock)
ori.on("settings.changed", function(e)
    for _, id in ipairs(e.settings) do
        if id:match("^segments%.") then
            clock()
            -- One that is no longer wanted has to go from where it stands.
            return every()
        end
    end
end)
branch()
