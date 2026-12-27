-- As deep as ssh itself follows files that include each other.
local DEEPEST = 16
-- The most that is read at once, and more than any configuration has.
local LONGEST = 1 << 22

local function folder(path) return path:match("^(.*)[/\\][^/\\]*$") or "" end

-- The pattern of Lua for one of ssh, in which * and ? stand for anything.
local function pattern(glob)
    local escaped = glob:gsub("[%^%$%(%)%%%.%[%]%+%-]", "%%%0"):gsub("%*", ".*"):gsub("%?", ".")
    return "^" .. escaped .. "$"
end

-- The files that a path with * and ? in it means, whole and in order. Folders are listed
-- part by part, and one that is not there means no file, as for ssh.
local function files(path)
    local root = path:match("^~") or path:match("^%a:") or ""
    local found = { root }
    for part in path:sub(#root + 1):gmatch("[^/\\]+") do
        local next, wanted = {}, pattern(part)
        for _, directory in ipairs(found) do
            local ok, entries = pcall(ori.files.list, { directory = directory .. "/" })
            for _, entry in ipairs(ok and entries or {}) do
                -- A name that begins with a dot has to be asked for.
                if entry.name:match(wanted) and (entry.name:sub(1, 1) ~= "." or part:sub(1, 1) == ".") then next[#next + 1] = entry.path end
            end
        end
        found = next
    end
    return found
end

local function words(text)
    local out = {}
    while true do
        local word, rest = text:match('^%s*"([^"]*)"(.*)$')
        if not word then word, rest = text:match("^%s*(%S+)(.*)$") end
        if not word or word:sub(1, 1) == "#" then return out end
        out[#out + 1], text = word, rest
    end
end

-- The hosts of a file and of those it includes, in their order, each once. A name with a
-- wildcard is a rule for others and none to connect to, and ssh reads one that begins with a
-- dash as an option, which can start a program here.
local function read(path, base, hosts, depth)
    local ok, file = pcall(ori.files.read, { path = path, most = LONGEST })
    if not ok then return ori.log(file) end
    local now = {}
    for line in file.text:gmatch("[^\r\n]+") do
        local key, rest = line:match("^%s*(%a+)%s*=?%s*(.-)%s*$")
        key = key and key:lower()
        if key == "host" then
            now = {}
            for _, name in ipairs(words(rest)) do
                if not name:find("[*?!]") and name:sub(1, 1) ~= "-" and not hosts[name] then
                    local host = { name = name }
                    hosts[name], hosts[#hosts + 1], now[#now + 1] = host, host, host
                end
            end
        elseif key == "match" then
            now = {}
        elseif key == "hostname" or key == "user" then
            for _, host in ipairs(now) do host[key] = host[key] or words(rest)[1] end
        elseif key == "include" and depth < DEEPEST then
            for _, one in ipairs(words(rest)) do
                local whole = one:match("^[~/\\]") or one:match("^%a:")
                for _, found in ipairs(files(whole and one or base .. "/" .. one)) do read(found, base, hosts, depth + 1) end
            end
        end
    end
end

local function hidden(name)
    for _, glob in ipairs(ori.settings.get({ id = "hosts.hidden" })) do
        if name:match(pattern(glob)) then return true end
    end
    return false
end

ori.command({ id = "hosts.open", run = function()
    local hosts = {}
    for _, given in ipairs(ori.settings.get({ id = "hosts.files" })) do
        for _, path in ipairs(files(given)) do read(path, folder(path), hosts, 0) end
    end
    local items = {}
    for _, host in ipairs(hosts) do
        if not hidden(host.name) then
            local where = host.hostname or host.name
            items[#items + 1] = { title = host.name, detail = host.user and host.user .. "@" .. where or host.hostname, value = host.name }
        end
    end
    ori.pick({
        hint = #items > 0 and "Search remote hosts" or "No remote hosts are listed in your ssh settings",
        items = items,
        actions = { { keys = "ctrl+s", name = "split", title = "Connect in split pane" } },
        done = function(name, action)
            if not name then return end
            local command = ori.settings.get({ id = "hosts.command" })
            command[#command + 1] = name
            local open = action == "split" and ori.pane.split or ori.tab.new
            open({ command = command })
        end,
    })
end })
