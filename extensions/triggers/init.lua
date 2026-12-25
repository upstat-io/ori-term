-- A flood that fits must not start programs without end.
local MOST_WAITING = 100
local FLAG = "triggers.found"

local triggers = {}
local marks = {}
-- The questions that were looked at, by pane. Once answered, each is a line as well.
local asked = {}

local function unmark(pane)
    if not marks[pane] then return end
    marks[pane] = nil
    -- It may be gone.
    pcall(ori.pane.flag, { name = FLAG, pane = pane })
end

local function looked_at(pane)
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.focused and window.tabs or {}) do
            for _, one in ipairs(tab.active and tab.panes or {}) do
                if one.id == pane then return one.focused end
            end
        end
    end
    return false
end

local function mark(at, name, count)
    local old = marks[at.pane]
    count = old and old.name == name and old.count + count or count
    marks[at.pane] = { name = name, count = count }
    ori.pane.flag({ name = FLAG, text = count > 1 and count .. " " .. name or name, color = "danger", pane = at.pane })
end

-- One at a time for each trigger, in the order of the lines. The parts of a line are words
-- of their own and never pass a shell, since anybody may have written them.
local function start(trigger)
    local parts = table.remove(trigger.waiting, 1)
    trigger.busy = parts ~= nil
    if not parts then return end
    local spec = {}
    for i, word in ipairs(trigger.program) do
        spec[i] = word:gsub("{(%d)}", function(n) return parts[tonumber(n)] or "" end)
    end
    -- The person may not have granted it.
    local ok, refused = pcall(ori.run, spec, function(result, problem)
        if problem or result.code ~= 0 then ori.log(trigger.pattern, problem or result.error) end
        start(trigger)
    end)
    if not ok then
        trigger.busy, trigger.waiting = false, {}
        ori.log(trigger.pattern, refused)
    end
end

local function wait(trigger, line, found)
    if #trigger.waiting >= MOST_WAITING then return ori.log(trigger.pattern, "passed over:", line) end
    found[0] = line
    trigger.waiting[#trigger.waiting + 1] = found
    if not trigger.busy then start(trigger) end
end

-- Only what the settings say is typed, nothing of the line, and never where a password is
-- asked for or may be: any program can print a question, and behind ssh nobody knows.
local function answer(trigger, e)
    local ok, refused = pcall(function()
        ori.edit.paste({ text = trigger.answer, pane = e.pane })
        ori.input.key({ keys = "enter", pane = e.pane })
    end)
    if not ok then ori.log(trigger.pattern, refused) end
end

local function look(e, lines)
    for _, trigger in ipairs(triggers) do
        local count, last = 0, nil
        for _, line in ipairs(lines) do
            local found = trigger.find(line)
            if found then
                count, last = count + 1, line
                if #trigger.program > 0 then wait(trigger, line, found) end
                if trigger.command ~= "" then ori[trigger.command]({}) end
                if trigger.answer ~= "" and e.hidden == false then answer(trigger, e) end
            end
        end
        if count > 0 and trigger.notify then
            -- By its name the next one takes the place of this, so a flood is one on show.
            ori.app.notify({ title = trigger.name, body = last, name = "triggers " .. trigger.pattern, pane = e.pane })
        end
        if count > 0 and trigger.mark and not looked_at(e.pane) then
            mark(e, trigger.name ~= "" and trigger.name or last, count)
        end
    end
end

local function printed(e)
    local question = asked[e.pane]
    if question and #e.lines > 0 then
        asked[e.pane] = nil
        for i, line in ipairs(e.lines) do
            if line:sub(1, #question) == question then table.remove(e.lines, i) break end
        end
    end
    look(e, e.lines)
end

local function questioned(e)
    asked[e.pane] = e.text
    look(e, { e.text })
end

local listening = false
local function read()
    triggers = {}
    for _, trigger in ipairs(ori.settings.get({ id = "triggers.list" })) do
        local ok, find = pcall(ori.regex, trigger.pattern)
        if ok then
            trigger.find, trigger.waiting = find, {}
            triggers[#triggers + 1] = trigger
        else
            ori.log(trigger.pattern, find)
        end
    end
    -- Whoever has no triggers pays nothing for output.
    if #triggers > 0 and not listening then
        listening = true
        ori.on("pane.printed", printed)
        ori.on("pane.asked", questioned)
        ori.on("pane.focused", function(e) unmark(e.pane) end)
        ori.on("pane.closed", function(e)
            asked[e.pane] = nil
            unmark(e.pane)
        end)
    end
end

read()
ori.on("settings.changed", function(e)
    for _, id in ipairs(e.settings) do
        if id == "triggers.list" then return read() end
    end
end)
