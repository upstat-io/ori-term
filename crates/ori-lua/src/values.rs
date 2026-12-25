//! JSON to Lua and back. Everything that crosses is copied.

use omnilua::{Lua, Table, Value};
use serde_json::Value as Json;

/// Deeper tables are refused, and so are those that contain themselves.
const DEPTH: usize = 32;

pub fn to_lua(lua: &Lua, value: &Json) -> omnilua::Result<Value> {
    Ok(match value {
        Json::Null => Value::Nil,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Number(n) => n.as_i64().map_or(Value::Number(n.as_f64().unwrap_or_default()), Value::Integer),
        Json::String(s) => Value::String(lua.create_string(s)?),
        Json::Array(items) => {
            let table = lua.create_table()?;
            for (i, item) in items.iter().enumerate() {
                table.raw_set(i as i64 + 1, to_lua(lua, item)?)?;
            }
            Value::Table(table)
        }
        Json::Object(entries) => {
            let table = lua.create_table()?;
            for (key, entry) in entries {
                table.raw_set(key.as_str(), to_lua(lua, entry)?)?;
            }
            Value::Table(table)
        }
    })
}

/// A table with the keys 1 to n is a list. An empty one is an empty object, for
/// Lua cannot say which was meant; a list where one is expected takes it.
pub fn to_json(value: &Value) -> Result<Json, String> {
    convert(value, 0)
}

fn convert(value: &Value, depth: usize) -> Result<Json, String> {
    if depth > DEPTH {
        return Err(format!("The plugin passed a table nested more than {DEPTH} levels deep or containing itself. Reduce the nesting or remove loops."));
    }
    Ok(match value {
        Value::Nil => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => (*i).into(),
        // Whole numbers stay whole: 10 / 2 is 5.0 in Lua.
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 9e15 => (*n as i64).into(),
        Value::Number(n) => serde_json::Number::from_f64(*n).map(Json::Number).ok_or("The plugin passed a value that is infinite or not a number. Use a finite number.")?,
        Value::String(s) => Json::String(String::from_utf8_lossy(&s.as_bytes().map_err(|e| e.to_string())?).into_owned()),
        Value::Table(table) => return from_table(table, depth),
        _ => return Err("The plugin passed an unsupported value, such as a function. Use only text, numbers, true/false, or tables.".into()),
    })
}

fn from_table(table: &Table, depth: usize) -> Result<Json, String> {
    let count = table.len().map_err(|e| e.to_string())?;
    let (mut list, mut named) = (vec![Json::Null; count.min(1 << 24) as usize], serde_json::Map::new());
    for pair in table.pairs().map_err(|e| e.to_string())? {
        let (key, entry) = pair.map_err(|e| e.to_string())?;
        let entry = convert(&entry, depth + 1)?;
        match key {
            Value::Integer(i) if i >= 1 && i as usize <= list.len() => list[i as usize - 1] = entry,
            Value::Integer(i) => drop(named.insert(i.to_string(), entry)),
            Value::String(s) => drop(named.insert(s.to_str().map_err(|e| e.to_string())?, entry)),
            _ => return Err("The plugin passed a table with a key that is neither text nor a whole number. Use only text or whole numbers as keys.".into()),
        }
    }
    match (list.is_empty(), named.is_empty()) {
        (true, _) => Ok(Json::Object(named)),
        (false, true) => Ok(Json::Array(list)),
        (false, false) => {
            named.extend(list.into_iter().enumerate().map(|(i, v)| ((i + 1).to_string(), v)));
            Ok(Json::Object(named))
        }
    }
}
