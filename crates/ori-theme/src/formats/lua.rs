//! Lua, in which WezTerm is configured. A file may build its colours from a table of
//! names, so it is run: in a sandbox with nothing in it but the language, for a few
//! milliseconds at most.

use super::{Budget, DEPTH, Node};
use omnilua::{Lua, SandboxConfig, Table, Value};

const INSTRUCTIONS: u64 = 1_000_000;
const MEMORY: usize = 32 << 20;

/// Stands for `wezterm`, whatever a file asks of it, and for every other module.
/// Settings that need the real one come out empty.
const PRELUDE: &str = r##"
local appearance = ...
local any = {}
setmetatable(any, {
  -- No numbered fields, or loops over it would not end.
  __index = function(_, key) if type(key) ~= "number" then return any end end,
  __newindex = function() end,
  __call = function() return any end,
  __concat = function() return "" end,
  __tostring = function() return "" end,
  __len = function() return 0 end,
})
local wezterm = setmetatable({
  target_triple = "", home_dir = "", config_dir = "", config_file = "", hostname = function() return "" end,
  config_builder = function() return setmetatable({}, { __index = { set_strict_mode = function() end } }) end,
  gui = setmetatable({ get_appearance = function() return appearance end }, { __index = any }),
}, { __index = any })
function require(name) return name == "wezterm" and wezterm or any end
os, io, package, print = any, any, any, function() end
"##;

pub fn read(text: &str) -> Result<Node, String> {
    if !text.contains("return") || !text.contains('{') {
        return Ok(Node::Nothing);
    }
    let dark = run(text, "Dark")?;
    // Many files choose by the system's appearance.
    if text.contains("get_appearance") {
        let light = run(text, "Light")?;
        if light != dark {
            return Ok(Node::Map(vec![("dark".into(), dark), ("light".into(), light)]));
        }
    }
    Ok(dark)
}

fn run(text: &str, appearance: &str) -> Result<Node, String> {
    let words = |e: omnilua::Error| e.to_string().lines().next().unwrap_or_default().to_string();
    let config = SandboxConfig { instruction_limit: Some(INSTRUCTIONS), memory_limit_bytes: Some(MEMORY), ..SandboxConfig::strict() };
    let (lua, _sandbox) = Lua::sandboxed(config).map_err(words)?;
    let appearance = lua.create_string(appearance).map_err(words)?;
    lua.load(PRELUDE).set_name("=prelude").into_function().and_then(|f| f.call::<_, ()>(appearance)).map_err(words)?;
    let result: Value = lua.load(text).set_name("=theme").eval().map_err(words)?;
    match &result {
        Value::Table(table) => from_table(table, 0, &mut Budget::default()),
        _ => Ok(Node::Nothing),
    }
}

fn from_table(table: &Table, depth: usize, budget: &mut Budget) -> Result<Node, String> {
    // A table may contain itself.
    if depth > DEPTH / 4 {
        return Ok(Node::Nothing);
    }
    let mut entries = Vec::new();
    for pair in table.raw_pairs_iter().map_err(|e| e.to_string())? {
        budget.spend(1)?;
        let (key, value) = pair.map_err(|e| e.to_string())?;
        let name = match key {
            // Lists count from 0 everywhere else, but `indexed` holds colours by number.
            Value::Integer(i) => i.to_string(),
            Value::String(s) => text(&s)?,
            _ => continue,
        };
        let value = match value {
            Value::Table(inner) => from_table(&inner, depth + 1, budget)?,
            Value::String(s) => Node::Text(text(&s)?),
            Value::Integer(i) => Node::Text(i.to_string()),
            Value::Number(n) => Node::Text(n.to_string()),
            Value::Boolean(b) => Node::Text(b.to_string()),
            _ => continue,
        };
        entries.push((name, value));
    }
    let count = entries.len();
    let place = |name: &str| name.parse::<usize>().ok().filter(|i| (1..=count).contains(i));
    if count > 0 && entries.iter().all(|(name, _)| place(name).is_some()) {
        entries.sort_by_key(|(name, _)| place(name));
        return Ok(Node::List(entries.into_iter().map(|(_, value)| value).collect()));
    }
    Ok(Node::Map(entries))
}

fn text(string: &omnilua::LuaString) -> Result<String, String> {
    let bytes = string.as_bytes().map_err(|e| e.to_string())?;
    // One long text in many tables would add up.
    Ok(String::from_utf8_lossy(&bytes[..bytes.len().min(300)]).into_owned())
}
