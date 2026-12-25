//! What the questions of programs have in common. Each answer is a command that names the pane
//! and the request, so that one given too late answers nothing else.

use ori_core::{Kind, Schema, Values};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// One of the answers, as the command is given it.
pub fn says(answer: &str, pane: u64, request: u64) -> Values {
    Values::from_iter([("answer".to_string(), json!(answer)), ("pane".to_string(), json!(pane)), ("request".to_string(), json!(request))])
}

/// What the command is given.
pub fn given(words: &[&str]) -> Schema {
    let words = Kind::Choice { options: words.iter().map(|w| w.to_string()).collect() };
    let number = || Kind::Integer { min: 0, max: i64::MAX }.optional();
    Schema::default()
        .with_default("answer", words.optional(), Value::Null, "Decision for the request. If omitted, the question is shown to the user.")
        .with_default("pane", number(), Value::Null, "ID of the pane whose program is asking. Defaults to the first pane in the window with an open request.")
        .with_default("request", number(), Value::Null, "Number of the request to answer. If a different request is waiting, no answer is sent.")
}

/// The answer, or nothing if the person is to be asked.
pub fn answer<Answer: DeserializeOwned>(given: &Values) -> Option<Answer> {
    given.get("answer").cloned().and_then(|a| serde_json::from_value(a).ok())
}
