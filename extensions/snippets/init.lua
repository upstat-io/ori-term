-- {{name}} or {{name=one|two}}. {{.Name}} and {{ name }} are of other programs and stay.
local BLANK = "{{(%a[%w_-]*)(=?)([^{}]*)}}"

-- The blanks of a command in their order, each name once.
local function blanks(text)
    local out = {}
    for name, equals, choices in text:gmatch(BLANK) do
        if not out[name] and (equals == "=" or choices == "") then
            local blank = { name = name, choices = {} }
            for one in choices:gmatch("[^|]+") do blank.choices[#blank.choices + 1] = one end
            out[name], out[#out + 1] = blank, blank
        end
    end
    return out
end

local function filled(text, values)
    return (text:gsub(BLANK, function(name) return values[name] end))
end

-- What was typed comes first, so that Enter takes just that. While nothing is typed the
-- choices stand there, the first of them selected.
local function rows(blank, typed)
    local out = {}
    if typed ~= "" or #blank.choices == 0 then out[1] = { title = typed, value = { text = typed } } end
    for _, one in ipairs(blank.choices) do
        if one ~= typed and one:lower():find(typed:lower(), 1, true) then out[#out + 1] = { title = one, value = { text = one } } end
    end
    return out
end

local function ask(text, all, at, values)
    local blank = all[at]
    -- As a paste, so that a snippet of several lines does not run line by line.
    if not blank then return ori.edit.paste({ text = filled(text, values) }) end
    ori.pick({
        hint = blank.name,
        items = rows(blank, ""),
        filter = false,
        typed = function(typed) return rows(blank, typed) end,
        preview = function(value)
            values[blank.name] = value.text ~= "" and value.text or nil
            return { column = { { text = blank.name, color = "accent" }, filled(text, values) }, gap = 8 }
        end,
        done = function(value)
            if not value then return end
            values[blank.name] = value.text
            ask(text, all, at + 1, values)
        end,
    })
end

ori.command({ id = "snippets.open", run = function()
    local items = {}
    for name, text in pairs(ori.settings.get({ id = "snippets.list" })) do
        items[#items + 1] = { title = name, value = { text = text } }
    end
    table.sort(items, function(a, b) return a.title < b.title end)
    ori.pick({
        hint = #items > 0 and "Search saved commands" or "No commands are saved yet. Add them in settings.",
        items = items,
        preview = function(value) return value.text end,
        done = function(value)
            if value then ask(value.text, blanks(value.text), 1, {}) end
        end,
    })
end })
