local FLAG = "logs.on"

-- The file of each pane that is logged, and the bytes that are in it.
local logs = {}

local function flag(pane, text, color)
    -- It may be gone.
    pcall(ori.pane.flag, { name = FLAG, text = text, color = color, pane = pane })
end

-- One that ends by itself says so on the tab until the next one begins.
local function stop(pane, why)
    if not logs[pane] then return end
    logs[pane] = nil
    flag(pane, why, "danger")
end

local function add(pane, text)
    local log = logs[pane]
    local ok, problem = pcall(ori.files.append, { path = log.path, text = text })
    if not ok then
        ori.log(problem)
        return stop(pane, "rec error")
    end
    log.size = log.size + #text
    if log.size >= log.most then stop(pane, "rec size limit") end
end

local function printed(e)
    if not logs[e.pane] then return end
    local text = table.concat(e.lines, "\n") .. (#e.lines > 0 and "\n" or "")
    -- Whoever reads it later must not take it for all there was.
    if e.skipped > 0 then text = "[" .. e.skipped .. " lines skipped because output arrived too fast]\n" .. text end
    if text ~= "" then add(e.pane, text) end
end

-- Two of one pane may begin in the same second.
local last, count
local function name(pane)
    local new = os.date("%Y-%m-%d %H.%M.%S") .. " " .. pane
    last, count = new, new == last and count + 1 or 1
    return new .. (count > 1 and " " .. count or "") .. ".txt"
end

local listening = false
local function start(pane)
    -- Whoever logs nothing pays nothing for output.
    if not listening then
        listening = true
        ori.on("pane.printed", printed)
        ori.on("pane.closed", function(e) stop(e.pane) end)
    end
    logs[pane] = {
        path = ori.settings.get({ id = "logs.folder" }) .. "/" .. name(pane),
        size = 0,
        most = ori.settings.get({ id = "logs.megabytes" }) * 1000000,
    }
    flag(pane, "rec", "accent")
    add(pane, os.date("Pane output recorded starting %Y-%m-%d %H:%M:%S\n"))
end

ori.command({ id = "logs.toggle", run = function()
    for _, window in ipairs(ori.app.state()) do
        for _, tab in ipairs(window.focused and window.tabs or {}) do
            for _, pane in ipairs(tab.active and tab.panes or {}) do
                if pane.focused then
                    if logs[pane.id] then stop(pane.id) else start(pane.id) end
                    return
                end
            end
        end
    end
end })
