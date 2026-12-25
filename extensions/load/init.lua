local BATTERIES = "/sys/class/power_supply"

local function read(path)
    local ok, part = pcall(ori.files.read, { path = path, most = 4096 })
    return ok and part.text or nil
end

local at = {}
local function show(name, text, color)
    if at[name] and text then
        ori.view.show({ id = "load." .. name, place = "status_end", order = -10 + at[name], view = { text = text, color = color } })
    else
        pcall(ori.view.hide, { id = "load." .. name })
    end
end

-- The share of the time since the last look in which it had work.
local busy, whole
local function processor()
    local text = read("/proc/stat")
    if not text then return end
    local all, idle, count = 0, 0, 0
    for number in text:match("^cpu%s+([%d ]+)"):gmatch("%d+") do
        count = count + 1
        -- The times of guests are in the first two already.
        if count <= 8 then all = all + tonumber(number) end
        -- Waiting for a disk is no work.
        if count == 4 or count == 5 then idle = idle + tonumber(number) end
    end
    local before, earlier = busy, whole
    busy, whole = all - idle, all
    if not before or whole <= earlier then return end
    local share = 100 * (busy - before) / (whole - earlier)
    show("processor", ("cpu %.0f%%"):format(share), share >= 90 and "danger" or nil)
end

local function memory()
    local text = read("/proc/meminfo")
    local total, free = text and text:match("MemTotal:%s+(%d+)"), text and text:match("MemAvailable:%s+(%d+)")
    if not total or not free then return end
    local share = 100 * (1 - free / total)
    show("memory", ("mem %.0f%%"):format(share), share >= 90 and "danger" or nil)
end

-- The batteries of the machine itself. Mice have some too, and say that they do.
local batteries
local function battery()
    if not batteries then
        batteries = {}
        local ok, all = pcall(ori.files.list, { directory = BATTERIES })
        for _, one in ipairs(ok and all or {}) do
            if (read(one.path .. "/type") or ""):match("^Battery") and not (read(one.path .. "/scope") or ""):match("^Device") then
                batteries[#batteries + 1] = one.path
            end
        end
    end
    local sum, count, loads = 0, 0, false
    for _, path in ipairs(batteries) do
        local level = tonumber((read(path .. "/capacity") or ""):match("%d+"))
        if level then sum, count = sum + level, count + 1 end
        loads = loads or (read(path .. "/status") or ""):match("^Charging") ~= nil
    end
    if count == 0 then return show("battery", nil) end
    local level = sum // count
    show("battery", ("bat %d%%%s"):format(level, loads and "+" or ""), not loads and level <= 15 and "danger" or nil)
end

local ends = {}
local function begin()
    for _, stop in ipairs(ends) do stop() end
    ends, at, busy = {}, {}, nil
    for i, name in ipairs(ori.settings.get({ id = "load.show" })) do at[name] = i end
    for _, name in ipairs({ "processor", "memory", "battery" }) do
        if not at[name] then show(name, nil) end
    end
    local seconds = ori.settings.get({ id = "load.seconds" })
    if at.processor or at.memory then
        ends[1] = ori.while_seen(seconds, function()
            if at.processor then processor() end
            if at.memory then memory() end
        end)
    end
    if at.battery then ends[#ends + 1] = ori.while_seen(60, battery) end
end

begin()
ori.on("settings.changed", function(e)
    for _, id in ipairs(e.settings) do
        if id:match("^load%.") then return begin() end
    end
end)
