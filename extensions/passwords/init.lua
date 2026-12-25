-- What asks in each pane at the moment, as far as what is typed there is known not to show.
local asks = {}

local function forget(e) asks[e.pane] = nil end
ori.on("pane.asked", function(e) asks[e.pane] = e.hidden == true and e.text or nil end)
-- A line that ended or a command: the question is over. Which program runs is told after
-- what it asks, so that ends nothing.
for _, event in ipairs({ "pane.printed", "pane.command_started", "pane.command_finished", "pane.closed" }) do
    ori.on(event, forget)
end

local function current()
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.focused and window.tabs or {}) do
            for _, pane in ipairs(tab.active and tab.panes or {}) do
                if pane.focused then return pane end
            end
        end
    end
end

local function running_in(id)
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.tabs) do
            for _, pane in ipairs(tab.panes) do
                if pane.id == id then return pane.running end
            end
        end
    end
end

-- Whether the question is still the last thing on the pane. A store may take its time, and
-- what is typed after the question went would show.
local function still(pane, question)
    if asks[pane] ~= question then return false end
    local ok, rows = pcall(ori.pane.text, { pane = pane })
    if not ok then return false end
    local last = ""
    for _, row in ipairs(rows) do
        if row:find("%S") then last = row end
    end
    last, question = last:gsub("%s+$", ""), question:gsub("%s+$", "")
    -- A long question goes over several rows.
    return last ~= "" and question:sub(-#last) == last
end

-- In the status bar, as the desktop tells nobody of a pane that they look at.
local cancel = function() end
local function hush()
    cancel()
    pcall(ori.view.hide, { id = "passwords.said" })
end
local function say(text)
    hush()
    ori.view.show({ id = "passwords.said", place = "status_start", view = { text = text, color = "danger" } })
    cancel = ori.after(8, hush)
end

-- Nothing of what the store says is told or logged: it could be the password.
local function fill(name, store, pane, question, asker)
    store.seconds = 120
    ori.run(store, function(result, problem)
        if problem then return say("Password manager stopped or crashed for \"" .. name .. "\"") end
        if result.code ~= 0 then return say("Password manager failed for \"" .. name .. "\" (exit code " .. tostring(result.code) .. ")") end
        -- `pass` has notes below the password.
        local secret = result.output:match("^[^\r\n]*")
        if secret == "" then return say("Password manager returned nothing for \"" .. name .. "\"") end
        if not still(pane, question) then return say("Password not typed: the prompt disappeared") end
        -- The person agreed to the program that they were shown.
        if running_in(pane) ~= asker then return say("Password not typed: another program is asking now") end
        -- The program may have ended this moment: the app looks once more as it types.
        if not pcall(ori.edit.paste, { text = secret, pane = pane, hidden = true }) then say("Password not typed: the program would show it") end
    end)
end

ori.command({ id = "passwords.fill", run = function()
    local pane = current()
    if not pane then return end
    local question = asks[pane.id]
    if not question then return say("Password not typed: no password prompt detected") end
    hush()
    local all, items = ori.settings.get({ id = "passwords.list" }), {}
    for name in pairs(all) do items[#items + 1] = { title = name } end
    table.sort(items, function(a, b) return a.title < b.title end)
    ori.pick({
        hint = #items == 0 and "No passwords are set up yet. Add them in settings." or (pane.running or "A program") .. " is asking: " .. question,
        items = items,
        done = function(name)
            if name and all[name] and #all[name] > 0 then fill(name, all[name], pane.id, question, pane.running) end
        end,
    })
end })
