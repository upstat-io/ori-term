-- An editor says by this variable that it is there. The person's keys go to it then, and to
-- `pane.go` otherwise, without this plugin having a say in each.
local VARIABLE = "editor"
local SIDES = { left = true, right = true, up = true, down = true }

local function find(id)
    local windows = ori.app.state()
    for _, window in ipairs(windows) do
        for _, tab in ipairs(window.tabs) do
            for _, pane in ipairs(tab.panes) do
                if pane.id == id then return pane, tab.active and pane.focused and (window.focused or #windows == 1) end
            end
        end
    end
end

-- The editor is at its edge. Only the pane with the keyboard may send it elsewhere.
ori.on("pane.sequence", function(e)
    local side = e.kind == "apc" and e.data:match("^navigate;(%l+)$")
    if not side or not SIDES[side] then return end
    local _, has_keys = find(e.pane)
    if has_keys then ori.pane.go({ side = side }) end
end)

-- One that crashed took nothing back, and its shell would keep the keys for good.
ori.on("pane.command_finished", function(e)
    local pane = find(e.pane)
    if pane and pane.variables[VARIABLE] then ori.pane.variable({ pane = e.pane, name = VARIABLE }) end
end)
