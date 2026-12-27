---@meta

---Holds all app functions a plugin can use. Every app action is also a function in this table,
---named by its ID, such as `tab.new`.
ori = {}

---Holds values that survive plugin reloads while the app runs. Values are cleared when the app
---closes; use `ori.storage` to keep them across restarts. Accepts data only, not functions.
---@type table<string, any>
ori.state = {}

---Adds a plugin action to the app. It appears in the command palette and can be given a
---shortcut. Calls `run` when used.
---@param spec { id: string, title?: string, category?: string, arguments?: { name: string, kind: string|table, default?: any, help?: string }[], run: fun(arguments: table): any }
function ori.command(spec) end

---Defines a plugin setting and adds it to the settings screen.
---`page` sets where the setting appears, using a page and heading ID such as `colors/scheme`. A
---name that does not match an existing ID creates a new page or heading.
---`unit` sets the unit shown after a number. `options` sets the name and help text for each
---choice value. `also` lists extra words for finding the setting in search.
---`secret` marks a setting that holds a password or similar value. Only the plugin itself,
---other plugins with `processes` permission, and scripts with full access can read it.
---@param spec { id: string, title?: string, help?: string, page?: string, scope?: "global"|"profile", kind: string|table, default: any, unit?: string, options?: { word: string, title: string, help?: string }[], also?: string, secret?: boolean }
function ori.setting(spec) end

---Adds a plugin event that other plugins and scripts can listen for.
---@param spec { id: string, help?: string, payload?: { name: string, kind: string|table, default?: any, help?: string }[] }
function ori.event(spec) end

---Calls `run` once after the given number of seconds. Returns a function that stops the timer
---before it runs.
---@param seconds number
---@param run fun()
---@return fun() cancel
function ori.after(seconds, run) end

---Calls `run` repeatedly, waiting the given number of seconds between calls. Returns a function
---that stops the timer.
---@param seconds number
---@param run fun()
---@return fun() cancel
function ori.every(seconds, run) end

---Calls `run` right away, then whenever the time of day is a multiple of the given number of
---seconds, such as each full minute for 60. For displays such as a clock, it pauses to save
---power while no app window is visible. Returns a function that stops the timer.
---@param seconds number
---@param run fun()
---@return fun() cancel
function ori.while_seen(seconds, run) end

---Turns a regular expression into a function that searches text. Uses the same syntax as
---regular expressions in the app's settings.
---The search function returns a table for the first match, with `0` as the whole match, `1` as
---the first group in parentheses, and so on. An unmatched group is `false`. Returns `nil` when
---nothing matches.
---Create each regular expression once and reuse it; a plugin can hold up to 64 at a time.
---Searches only the first 64 KB of text.
---@param pattern string
---@return fun(text: string): table<integer, string|false>?
function ori.regex(pattern) end

---Runs a program from a list of its name and arguments. Without `done`, pauses the plugin until
---the program ends and returns the result. With `done`, returns right away and calls `done`
---with the result when the program ends.
---Stops the program after `seconds`, 30 by default and at most 3600. Requires the `processes`
---permission.
---@param spec { [integer]: string, directory?: string, input?: string, seconds?: number }
---@param done? fun(result: { code: integer?, output: string, error: string }?, problem: string?)
---@return { code: integer?, output: string, error: string }?
function ori.run(spec, done) end

---Shows a list for choosing an entry without pausing the plugin. Calls `done` when the list
---closes, with no value if nothing was chosen. Returns the list ID.
---`typed` and `preview` are optional functions. `typed` receives the typed text and can return
---new entries for the list. `preview` receives the selected entry's value and returns what is
---shown beside the list.
---@param spec { items?: { title: string, detail?: string, value?: any }[], hint?: string, filter?: boolean, actions?: { keys: string, name: string, title: string }[], typed?: (fun(text: string): table?), preview?: (fun(value: any): any), done?: fun(value: any, action: string?, text: string) }
---@return string id
function ori.pick(spec) end

---Stores values on disk so they remain when the app starts again. Accepts data only, not
---functions, up to 1 MB per plugin.
ori.storage = {}

---Returns the value stored under `key`, or `nil` if there is none.
---@param key string
---@return any
function ori.storage.get(key) end

---Stores `value` under `key`, replacing any previous value.
---@param key string
---@param value any Pass `nil` to remove the stored value
function ori.storage.set(key, value) end

---Returns all values stored by this plugin as a table of keys and values.
---@return table<string, any>
function ori.storage.all() end

---Writes all arguments, of any type, as one line to this plugin's log. `print` does the same.
function ori.log(...) end

