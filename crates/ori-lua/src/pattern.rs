//! Regular expressions for plugins, the same as in the settings. They are run on what any
//! program prints, so their time grows with the text and no faster, and their memory, which
//! is not the plugin's own, has a limit here.

use omnilua::{Function, Lua, Value};
use regex::RegexBuilder;
use std::cell::Cell;
use std::rc::Rc;

/// Of one that is ready to be used, in bytes. The search may take as much again.
const LARGEST: usize = 1 << 20;
/// That a plugin has at one time.
const MOST: usize = 64;
/// More of a text is not looked at.
const LONGEST: usize = 64 << 10;

/// Counts one for as long as it is there.
struct Counted(Rc<Cell<usize>>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

/// A function that gives the parts of the first place that fits: the whole first, and
/// false for a part that is not in it.
pub fn matcher(lua: &Lua, pattern: &str, count: &Rc<Cell<usize>>) -> Result<Function, String> {
    if count.get() >= MOST {
        return Err(format!("The plugin cannot watch for more than {MOST} text patterns. Remove unused patterns or combine them."));
    }
    let regex = RegexBuilder::new(pattern).size_limit(LARGEST).dfa_size_limit(LARGEST).build().map_err(|e| e.to_string())?;
    count.set(count.get() + 1);
    let counted = Counted(count.clone());
    let find = move |lua: &Lua, text: String| -> omnilua::Result<Value> {
        let _ = &counted;
        let Some(found) = regex.captures(&text[..text.floor_char_boundary(LONGEST)]) else { return Ok(Value::Nil) };
        let parts = lua.create_table()?;
        for (at, part) in found.iter().enumerate() {
            let part = part.map_or(Ok(Value::Boolean(false)), |p| lua.create_string(p.as_str()).map(Value::String))?;
            parts.set(at as i64, part)?;
        }
        Ok(Value::Table(parts))
    };
    lua.create_function(find).map_err(|e| e.to_string())
}
