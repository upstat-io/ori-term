//! The values of settings as they are written, typed, stepped through and changed by the item.

use ori_core::Kind;
use serde_json::{Map, Value, json};

/// How a value is written where it is typed.
pub fn written(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A typed value. Whether it is allowed, the kind says afterwards.
pub fn read(kind: &Kind, text: &str) -> Result<Value, String> {
    let text = text.trim();
    let value = match kind {
        Kind::Optional { .. } if text.is_empty() => Value::Null,
        Kind::Optional { of } => read(of, text)?,
        Kind::Integer { .. } => json!(text.parse::<i64>().map_err(|_| "Enter a whole number without decimals")?),
        Kind::Number { .. } => {
            // Many write a comma.
            let number: f64 = text.replace(',', ".").parse().map_err(|_| "Enter a number")?;
            if number.fract() == 0.0 && number.abs() < 1e15 { json!(number as i64) } else { json!(number) }
        }
        Kind::Any | Kind::Bool => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
        // Words with commas between them do for a list.
        Kind::List { of } if !text.starts_with('[') => text.split(',').filter(|t| !t.trim().is_empty()).map(|t| read(of, t)).collect::<Result<_, _>>()?,
        Kind::List { .. } | Kind::Map { .. } | Kind::Record { .. } => serde_json::from_str(text).map_err(|e| e.to_string())?,
        Kind::Text | Kind::Color | Kind::Path | Kind::Keys | Kind::Choice { .. } => json!(text),
    };
    let mut checked = value.clone();
    kind.check(&mut checked).map_err(|e| e.to_string())?;
    Ok(value)
}

/// One step up or down, as large as the number and its limits suggest.
pub fn step(kind: &Kind, value: &Value, up: bool) -> Option<Value> {
    match kind {
        Kind::Optional { of } => step(of, value, up),
        Kind::Integer { min, max } => {
            let now = value.as_i64()?;
            let by = 10i64.pow(now.unsigned_abs().checked_ilog10().unwrap_or(0).saturating_sub(1));
            Some(json!(if up { now + by } else { now - by }.clamp(*min, *max)))
        }
        Kind::Number { min, max } => {
            let by = if max - min < 10.0 { 0.1 } else { 1.0 };
            let next = (value.as_f64()? + if up { by } else { -by }).clamp(*min, *max);
            let next = (next * 100.0).round() / 100.0;
            Some(if next.fract() == 0.0 { json!(next as i64) } else { json!(next) })
        }
        Kind::Choice { options } => {
            let now = options.iter().position(|o| value == o)?;
            // The way back ends at the first, so no slip leads from the least to the most.
            let next = if up { (now + 1) % options.len() } else { now.saturating_sub(1) };
            Some(json!(options[next]))
        }
        _ => None,
    }
}

/// The whole number so far along the way from the least to the most.
pub fn along(kind: &Kind, part: f64) -> Option<Value> {
    let Kind::Integer { min, max } = kind else { return None };
    Some(json!(min + ((max - min) as f64 * part.clamp(0.0, 1.0)).round() as i64))
}

/// The items of a list or map as they are shown and typed.
pub fn items(value: &Value) -> Vec<String> {
    match value {
        Value::Array(all) => all.iter().map(written).collect(),
        Value::Object(all) => all.iter().map(|(name, value)| format!("{name} = {}", written(value))).collect(),
        _ => Vec::new(),
    }
}

/// The value with one item typed anew, added at the end or, if it is empty, gone.
pub fn with_item(kind: &Kind, value: &Value, at: usize, text: &str) -> Result<Value, String> {
    match kind {
        Kind::List { of } => {
            let mut all = value.as_array().cloned().unwrap_or_default();
            if text.trim().is_empty() {
                if at < all.len() {
                    all.remove(at);
                }
            } else if at < all.len() {
                all[at] = read(of, text)?;
            } else {
                all.push(read(of, text)?);
            }
            Ok(Value::Array(all))
        }
        Kind::Map { of } => {
            let all = value.as_object().cloned().unwrap_or_default();
            let new = if text.trim().is_empty() {
                None
            } else {
                // The name may be a key with that sign.
                let (name, value) = text.split_once(" = ").or_else(|| text.split_once('=')).ok_or("Use name = value for each entry")?;
                if name.trim().is_empty() {
                    return Err("Add a name before the equals sign".into());
                }
                Some((name.trim().to_string(), read(of, value)?))
            };
            let mut out = Map::new();
            for (i, (name, value)) in all.into_iter().enumerate() {
                if i == at {
                    out.extend(new.clone());
                } else if new.as_ref().is_none_or(|n| n.0 != name) {
                    out.insert(name, value);
                }
            }
            out.extend(new);
            Ok(Value::Object(out))
        }
        _ => Err("it has no items".into()),
    }
}
