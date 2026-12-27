-- Builds `ori`, the one table a plugin sees, and returns how to call into it.
-- `ori.tab.new{...}` runs the command `tab.new`: the names are not listed here,
-- so whatever is in the registry can be called, other plugins' commands too.
local raw = ...
local error, ipairs, pairs, pcall, setmetatable, type = error, ipairs, pairs, pcall, setmetatable, type
local insert, remove = table.insert, table.remove

local handlers, commands, timers, programs = {}, {}, {}, {}
local ori = { state = raw.state }

-- Raises at the line of the plugin that made the call.
local function must(ok, value)
    if ok then return value end
    error(value, 3)
end

local function expect(value, wanted, what)
    if type(value) ~= wanted then error(what .. " must be a " .. wanted .. ", not a " .. type(value), 3) end
end

local function path(name)
    return setmetatable({}, {
        __index = function(_, key) return path(name .. "." .. key) end,
        __call = function(_, arguments)
            if arguments ~= nil then expect(arguments, "table", "the arguments of " .. name) end
            -- Asking the app for our own command would be to wait for ourselves.
            if commands[name] then return commands[name](arguments or {}) end
            local value = must(raw.call(name, arguments or {}))
            return value
        end,
    })
end

-- Runs `run` with what the event tells. Returns a function that ends it.
function ori.on(event, run)
    expect(event, "string", "the event")
    expect(run, "function", "the handler")
    if not handlers[event] then
        must(raw.declare({ listen = event }))
        handlers[event] = {}
    end
    insert(handlers[event], run)
    return function()
        for i, other in ipairs(handlers[event]) do
            if other == run then return remove(handlers[event], i) end
        end
    end
end

-- Kinds may be given by name alone.
local function kind(given)
    if type(given) == "string" then given = { type = given } end
    if type(given) ~= "table" then return given end
    local out = {}
    for key, value in pairs(given) do out[key] = value end
    if out.type == "integer" or out.type == "number" then
        out.min, out.max = out.min or -2 ^ 53 // 1 | 0, out.max or 2 ^ 53 // 1 | 0
    end
    if out.of ~= nil then out.of = kind(out.of) end
    if out.fields ~= nil then
        local fields = {}
        for i, field in ipairs(out.fields) do
            fields[i] = { name = field.name, kind = kind(field.kind), default = field.default, help = field.help or "" }
        end
        out.fields = fields
    end
    return out
end

local function fields(given)
    return kind({ type = "record", fields = given or {} }).fields
end

function ori.command(spec)
    expect(spec, "table", "the command")
    expect(spec.run, "function", "run")
    must(raw.declare({ command = {
        id = spec.id, title = spec.title or spec.id, category = spec.category or "Plugins", arguments = fields(spec.arguments),
    } }))
    commands[spec.id] = spec.run
end

function ori.setting(spec)
    expect(spec, "table", "the setting")
    must(raw.declare({ setting = {
        id = spec.id, title = spec.title or spec.id, help = spec.help or "", page = spec.page or "Plugins",
        scope = spec.scope or "global", kind = kind(spec.kind), default = spec.default,
        unit = spec.unit, options = spec.options, also = spec.also, secret = spec.secret,
    } }))
end

function ori.event(spec)
    expect(spec, "table", "the event")
    must(raw.declare({ event = { id = spec.id, help = spec.help or "", payload = fields(spec.payload) } }))
end

local function timer(seconds, run, again, rests)
    expect(seconds, "number", "the time")
    expect(run, "function", "what to run")
    local id = raw.timer(seconds, again, rests or false)
    timers[id] = { run = run, again = again }
    return function()
        timers[id] = nil
        raw.cancel(id)
    end
end

-- Both take seconds, and return a function that cancels.
function ori.after(seconds, run) return (timer(seconds, run, false)) end
function ori.every(seconds, run) return (timer(seconds, run, true)) end
-- At once, and then whenever the clock shows a multiple of `seconds`, but only while a
-- window can be seen. For what shows something.
function ori.while_seen(seconds, run) return (timer(seconds, run, true, true)) end

-- A regular expression, as in the settings: a function that gives the parts of the first
-- place in a text that fits, from 0 for the whole, or nil.
function ori.regex(pattern)
    expect(pattern, "string", "the pattern")
    return (must(raw.regex(pattern)))
end

-- Runs a program and waits for it: `ori.run{ "git", "status", directory = "/src" }`.
-- With `done`, the plugin goes on, and `done(result, problem)` is called at the end.
function ori.run(spec, done)
    expect(spec, "table", "the program")
    if done ~= nil then
        expect(done, "function", "what follows")
        programs[must(raw.start(spec))] = done
        return
    end
    local value = must(raw.run(spec))
    return value
end

-- Has the person choose while the plugin goes on. `typed(text)` may return other items,
-- `preview(value)` what to show beside the list, and `done(value, action, text)` hears
-- the end, with no value if nothing was chosen. Returns the picker's id.
local picks, picked = {}, 0
function ori.pick(spec)
    expect(spec, "table", "what to choose from")
    if picked == 0 then
        ori.on("picker.changed", function(e)
            local pick = picks[e.id]
            if not pick then return end
            if pick.typed and pick.text ~= e.text then
                pick.text = e.text
                local items = pick.typed(e.text)
                if items then ori.picker.items({ id = e.id, items = items }) end
            end
            if pick.preview and e.value ~= nil then ori.picker.preview({ id = e.id, view = pick.preview(e.value) }) end
        end)
        ori.on("picker.closed", function(e)
            local pick = picks[e.id]
            picks[e.id] = nil
            if pick and pick.done then pick.done(e.value, e.action, e.text) end
        end)
    end
    picked = picked + 1
    local id = raw.name .. ".pick" .. picked
    picks[id] = { typed = spec.typed, preview = spec.preview, done = spec.done, text = "" }
    ori.picker.open({ id = id, items = spec.items or {}, hint = spec.hint, actions = spec.actions, filter = spec.filter, preview = spec.preview ~= nil })
    return id
end

-- The clock on the person's wall. A format that begins with `!` is of UTC, as ever.
local utc, time = os.date, os.time
function os.date(format, at)
    format, at = format or "%c", at or time()
    if format:sub(1, 1) == "!" then return utc(format, at) end
    return utc("!" .. format, at + raw.offset(at))
end

-- What is kept from one start of the app to the next, by name. Any value that is data.
ori.storage = {}
function ori.storage.get(key)
    expect(key, "string", "the name")
    return must(raw.kept())[key]
end
function ori.storage.set(key, value)
    expect(key, "string", "the name")
    must(raw.keep(key, value))
end
function ori.storage.all() return (must(raw.kept())) end

function ori.log(...)
    local words = { ... }
    for i = 1, select("#", ...) do words[i] = tostring(words[i]) end
    raw.log(table.concat(words, " "))
end
print = ori.log

local loaded = {}
function require(name)
    if loaded[name] == nil then
        local chunk = must(raw.module(name))
        local value = chunk(name)
        loaded[name] = value == nil and true or value
    end
    return loaded[name]
end

ori = setmetatable(ori, { __index = function(_, key) return path(key) end })
_G.ori = ori

-- Forgets the handler that runs now: called when it went past its limits.
local forget = function() end

local call = {}
function call.event(id, payload)
    for _, run in ipairs({ table.unpack(handlers[id] or {}) }) do
        forget = function()
            for i, other in ipairs(handlers[id]) do
                if other == run then return remove(handlers[id], i) end
            end
        end
        local ok, problem = pcall(run, payload)
        if not ok then raw.log(id .. ": " .. tostring(problem)) end
    end
end
function call.command(id, arguments)
    forget = function() end
    return commands[id](arguments)
end
function call.timer(id)
    local found = timers[id]
    if not found then return end
    forget = function() timers[id] = nil raw.cancel(id) end
    if not found.again then timers[id] = nil end
    found.run()
end
function call.ran(id, ok, value)
    local done = programs[id]
    programs[id] = nil
    forget = function() end
    if ok then done(value) else done(nil, value) end
end
function call.forget() forget() end
function call.state() return ori.state end
return call
