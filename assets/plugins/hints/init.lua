local VIEW = "hints.keys"
local cancel
local shown = false

local function hide()
    if cancel then cancel() end
    cancel = nil
    if shown then ori.view.hide({ id = VIEW }) end
    shown = false
end

local function words(text)
    local out = {}
    for word in text:gmatch("%S+") do out[#out + 1] = word end
    return out
end

-- The rest of the keys after those pressed, as they are printed on keyboards.
local function rest(key, pressed)
    local written, printed = words(key.keys), words(key.printed)
    if #written <= #pressed then return end
    for i, one in ipairs(pressed) do
        if written[i] ~= one then return end
    end
    return table.concat(printed, " ", #pressed + 1)
end

local function show(pressed)
    local rows, longest = {}, 0
    for _, key in ipairs(ori.keys.list()) do
        local keys = key.command and rest(key, pressed)
        if keys then
            longest = math.max(longest, #keys)
            rows[#rows + 1] = { keys = keys, title = key.title or key.command }
        end
    end
    if #rows == 0 then return end
    table.sort(rows, function(a, b) return a.keys < b.keys end)
    for i, row in ipairs(rows) do
        rows[i] = { row = { { text = row.keys, color = "accent", length = 10 + 8 * longest }, { text = row.title, color = "text" } }, gap = 12 }
    end
    ori.view.show({ id = VIEW, place = "over", width = 380, view = { column = rows, gap = 6, padding = 12 } })
    shown = true
end

ori.on("keys.begun", function(event)
    hide()
    if event.keys == "" then return end
    local pressed = words(event.keys)
    cancel = ori.after(ori.settings.get({ id = "hints.pause" }), function()
        cancel = nil
        show(pressed)
    end)
end)
