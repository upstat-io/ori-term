//! `ori-term mcp`: a client starts it and drives a running terminal through its
//! input and output. It is a process of its own, so a terminal that nobody drives
//! this way has nothing of it.

use crate::control;
use anyhow::{Context, Result, bail};
use ori_api::{Answer, Call, Client};
use ori_core::{Effect, Values};
use ori_mcp::Terminal;
use serde_json::Value;
use std::path::PathBuf;

const USAGE: &str = "usage: ori-term mcp [--to <socket>] [--allow <reading|arranging|everything>]";

/// Looks for the terminal at each call, since it may start after its client, or
/// start again.
struct Running(Option<PathBuf>);

impl Terminal for Running {
    fn call(&self, command: &str, arguments: Values, window: Option<u64>) -> Result<Value, String> {
        let call = Call { command: command.into(), arguments, window };
        let ask = || {
            let path = self.0.clone().map_or_else(control::nearest, Ok)?;
            Client::new(&path).with_context(|| format!("Could not reach the running app at {}", path.display()))?.call(&call).context("Could not send the request to the running app")
        };
        match ask() {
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
            ("--allow", Some("reading")) => most = Effect::Reads,
            ("--allow", Some("arranging")) => most = Effect::Arranges,
            ("--allow", Some("everything")) => most = Effect::Risks,
            _ => bail!(USAGE),
        }
    }
    ori_mcp::serve(Running(path), most, std::io::stdin().lock(), std::io::stdout()).context("talking to the client")
}
