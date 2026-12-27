//! `ori-term mcp`: a client starts it and drives a running terminal through its
//! input and output. It is a process of its own, so a terminal that nobody drives
//! this way has nothing of it.

use crate::parts::PARTS;
use crate::{commands, control, outside};
use anyhow::{Context, Result, bail};
use ori_api::{Answer, Call, Client};
use ori_core::{Effect, Values};
use ori_mcp::Terminal;
use serde_json::Value;
use std::path::PathBuf;

const USAGE: &str = "usage: ori-term mcp [--to <socket>] [--allow <reading|arranging|everything>]";

/// Looks for the terminal at each call, since it may start after its client, or
/// start again. The app is told what it was started for, as some of what may be read is told only to
/// those who may do everything.
struct Running {
    path: Option<PathBuf>,
    most: Effect,
}

/// Asks the app, which is told what the call is held to.
fn ask(call: &Call, mut say: impl FnMut(&Call) -> Result<Answer>) -> Result<Answer> {
    let answer = say(call)?;
    // An app that was updated and still runs as it was hears the call without the limit, or
    // nothing would work until it is started again. What is a matter of the limit has to wait.
    if call.most.is_none() || !answer.knows_no_limit() {
        return Ok(answer);
    }
    if outside::gives_away(&commands::declared(PARTS), call) {
        bail!("Call was not made: the running app is older than this program and cannot omit possible passwords. Restart the app and try again.");
    }
    let mut answer = say(&Call { most: None, ..call.clone() })?;
    if let ("app.state", Answer::Result(windows)) = (call.command.as_str(), &mut answer) {
        outside::without_settings(windows);
    }
    Ok(answer)
}

impl Terminal for Running {
    fn call(&self, command: &str, arguments: Values, window: Option<u64>) -> Result<Value, String> {
        let call = Call { command: command.into(), arguments, window, most: outside::holding(self.most) };
        let reach = || {
            let path = self.path.clone().map_or_else(control::nearest, Ok)?;
            let mut client = Client::new(&path).with_context(|| format!("Could not reach the running app at {}", path.display()))?;
            ask(&call, |call| client.call(call).context("Could not send the request to the running app"))
        };
        match reach() {
            Ok(Answer::Result(value)) => Ok(value),
            Ok(Answer::Error(why)) => Err(why),
            Err(error) => Err(format!("{error:#}")),
        }
    }
}

pub fn run(arguments: &[String]) -> Result<()> {
    // Whoever only follows a recipe has given no leave to type or to close things.
    let (mut path, mut most) = (None, Effect::Reads);
    let mut arguments = arguments.iter().map(String::as_str);
    while let Some(word) = arguments.next() {
        match (word, arguments.next()) {
            ("--to", Some(socket)) => path = Some(PathBuf::from(socket)),
            ("--allow", Some(word)) => most = outside::allowing(word).context(USAGE)?,
            _ => bail!(USAGE),
        }
    }
    ori_mcp::serve(Running { path, most }, most, std::io::stdin().lock(), std::io::stdout()).context("talking to the client")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_older_app_is_asked_without_the_limit_but_never_for_what_may_be_a_password() {
        let older = |command: &str, arguments: Value, most: Effect| {
            let Value::Object(arguments) = arguments else { panic!("not a table") };
            let call = Call { command: command.into(), arguments, window: None, most: outside::holding(most) };
            let mut heard = Vec::new();
            let answer = ask(&call, |call| {
                heard.push(call.most.as_deref().map(String::from));
                Ok(if call.most.is_some() { Answer::Error("The message could not be read as a call: unknown field `most`, expected one of `command`, `arguments`, `window` at line 1 column 9.".into()) } else { Answer::Result(json!("done")) })
            });
            (heard, answer.map_err(|e| e.to_string()))
        };
        let limit = |word: &str| Some(word.to_string());
        for (effect, word) in [(Effect::Reads, "reading"), (Effect::Arranges, "arranging")] {
            for (command, given) in [("app.state", json!({})), ("settings.get", json!({ "id": "text.size" }))] {
                assert_eq!(older(command, given, effect), (vec![limit(word), None], Ok(Answer::Result(json!("done")))), "{command}");
            }
            for (command, given) in [("keys.list", json!({})), ("settings.file", json!({})), ("settings.get", json!({ "id": "input.keys" })), ("settings.get", json!({ "id": "shell.environment" }))] {
                let (heard, answer) = older(command, given, effect);
                assert_eq!(heard, [limit(word)], "{command} is not asked for a second time");
                assert!(answer.unwrap_err().contains("older than this program"), "{command}");
            }
        }
        // Whoever may do everything has no limit to tell of.
        assert_eq!(older("keys.list", json!({}), Effect::Risks), (vec![None], Ok(Answer::Result(json!("done")))));
    }

    #[test]
    fn what_an_older_app_says_of_its_windows_repeats_no_setting_to_who_may_only_read() {
        let windows = json!([
            { "id": 1, "problem": "line 3: value no-secret", "overlay": { "settings": { "value": "no-secret" } } },
            { "id": 2, "problem": null, "overlay": { "id": "mine.list", "rows": ["one"] } },
        ]);
        let told = |most: Effect| {
            let call = Call { command: "app.state".into(), arguments: Values::new(), window: None, most: outside::holding(most) };
            let unheard = Answer::Error("The message could not be read as a call: unknown field `most`, expected one of `command`, `arguments`, `window` at line 1 column 9.".into());
            ask(&call, |call| Ok(if call.most.is_some() { unheard.clone() } else { Answer::Result(windows.clone()) })).unwrap()
        };
        let less = json!([{ "id": 1, "problem": null, "overlay": { "left_out": true }, "left_out": true }, windows[1]]);
        assert_eq!([Effect::Reads, Effect::Arranges].map(told), [Answer::Result(less.clone()), Answer::Result(less)]);
        assert_eq!(told(Effect::Risks), Answer::Result(windows.clone()));
    }
}
