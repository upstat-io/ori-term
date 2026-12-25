//! Offers a terminal's commands to language models, over the Model Context
//! Protocol: one JSON message a line, in and out.
//!
//! It knows no command by name. The terminal says which there are, what they take
//! and what they may do, and only those are offered that the person allowed.
//!
//! Clients of both kinds are served: those that say with every request which
//! version they speak, and older ones that begin with `initialize`.

#![forbid(unsafe_code)]

mod tools;

use ori_core::{Effect, Values};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, Result, Write};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use tools::{Command, WINDOW, content};

/// The version whose requests say it themselves.
const MODERN: &str = "2026-07-28";
/// Those that begin with `initialize`, the newest first. What is used here is the
/// same in all of them.
const OLDER: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

const STATE: &str = "ori-term://state";
const PANE: &str = "ori-term://pane/";

fn versions() -> Vec<&'static str> {
    [&[MODERN], &OLDER[..]].concat()
}

/// For how long a client may keep the list of tools, in milliseconds. Plugins can
/// change it.
const FRESH: u64 = 60_000;

const GUIDE: &str = "This server controls a running terminal. Use `app_state` to list windows, tabs, and panes; their IDs stay the same. Use `pane_text` to read text and `window_picture` to check how a window looks. Use `input_text` to type text and `input_key` for single keys, such as Enter. Input takes a moment to take effect, so wait with `pane_wait` instead of checking repeatedly.";

/// The way to the terminal. Each call may come from a thread of its own.
pub trait Terminal: Send + Sync + 'static {
    fn call(&self, command: &str, arguments: Values, window: Option<u64>) -> std::result::Result<Value, String>;
}

/// Why a request was refused: a code of the protocol, and words.
struct Refusal(i32, String, Value);

const NO_REQUEST: i32 = -32600;
const NO_METHOD: i32 = -32601;
const BAD_VALUES: i32 = -32602;
const FAILED: i32 = -32603;
const NO_JSON: i32 = -32700;
const NO_VERSION: i32 = -32022;

impl Refusal {
    fn new(code: i32, why: impl Into<String>) -> Self {
        Self(code, why.into(), Value::Null)
    }
}

struct Server<T, W> {
    terminal: T,
    most: Effect,
    output: Mutex<W>,
    /// Requests that are under way. One that was called off is not answered.
    running: Mutex<HashSet<String>>,
}

type Job = Box<dyn FnOnce() + Send>;

/// Answers until the input ends. Commands up to `most` are offered.
///
/// Those that only read run side by side, so that one that waits holds up nobody.
/// All others run in the order in which they came.
pub fn serve(terminal: impl Terminal, most: Effect, input: impl BufRead, output: impl Write + Send + 'static) -> Result<()> {
    let server = Arc::new(Server { terminal, most, output: Mutex::new(output), running: Mutex::default() });
    let (queue, jobs) = channel::<Job>();
    thread::Builder::new().name("in-order".into()).spawn(move || jobs.into_iter().for_each(|job| job()))?;
    for line in input.lines() {
        let line = line?;
        if !line.trim().is_empty() {
            server.take(&line, &queue)?;
        }
    }
    Ok(())
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Terminal, W: Write + Send + 'static> Server<T, W> {
    fn say(&self, message: &Value) -> Result<()> {
        let mut output = lock(&self.output);
        writeln!(output, "{message}")?;
        output.flush()
    }

    fn answer(&self, id: &Value, result: std::result::Result<Value, Refusal>) -> Result<()> {
        self.say(&match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(Refusal(code, message, data)) => {
                let mut error = json!({ "code": code, "message": message });
                if !data.is_null() {
                    error["data"] = data;
                }
                json!({ "jsonrpc": "2.0", "id": id, "error": error })
            }
        })
    }

    fn take(self: &Arc<Self>, line: &str, queue: &Sender<Job>) -> Result<()> {
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(error) => return self.answer(&Value::Null, Err(Refusal::new(NO_JSON, format!("this is not JSON: {error}")))),
        };
        let params = &message["params"];
        let (Some(method), id) = (message["method"].as_str(), &message["id"]) else {
            return self.answer(&Value::Null, Err(Refusal::new(NO_REQUEST, "one message is one object with a method")));
        };
        if id.is_null() {
            if method == "notifications/cancelled" {
                lock(&self.running).remove(&params["requestId"].to_string());
            }
            return Ok(());
        }
        let asked = &params["_meta"][VERSION_KEY];
        if !asked.is_null() && asked != MODERN {
            let known = json!({ "supported": versions(), "requested": asked });
            return self.answer(id, Err(Refusal(NO_VERSION, "Unsupported protocol version".into(), known)));
        }
        let modern = !asked.is_null() || method == "server/discover";
        if method == "tools/call" {
            return self.start(id, params, modern, queue);
        }
        self.answer(id, self.about(method, params).map(|result| whole(result, modern)))
    }

    /// Whatever is no command.
    fn about(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let own = json!({ "name": "ori-term", "title": "ori-term", "version": env!("CARGO_PKG_VERSION") });
        let can = json!({ "tools": {}, "resources": {} });
        Ok(match method {
            "server/discover" => json!({
                "supportedVersions": versions(), "capabilities": can, "instructions": GUIDE,
                "_meta": { "io.modelcontextprotocol/serverInfo": own }, "ttlMs": FRESH, "cacheScope": "private",
            }),
            "initialize" => {
                let asked = params["protocolVersion"].as_str();
                let version = OLDER.iter().find(|v| Some(**v) == asked).unwrap_or(&OLDER[0]);
                json!({ "protocolVersion": version, "capabilities": can, "serverInfo": own, "instructions": GUIDE })
            }
            "ping" => json!({}),
            "tools/list" => {
                let commands = self.commands().map_err(|why| Refusal::new(FAILED, why))?;
                let offered = commands.iter().filter(|c| c.effect <= self.most).map(Command::tool);
                json!({ "tools": offered.collect::<Vec<_>>(), "ttlMs": FRESH, "cacheScope": "private" })
            }
            "resources/list" => json!({
                "resources": [{ "uri": STATE, "name": "state", "title": "Windows, tabs, and panes", "mimeType": "application/json" }],
                "ttlMs": FRESH, "cacheScope": "private",
            }),
            "resources/templates/list" => json!({
                "resourceTemplates": [{ "uriTemplate": format!("{PANE}{{id}}"), "name": "pane", "title": "Visible pane text", "mimeType": "text/plain" }],
                "ttlMs": FRESH, "cacheScope": "private",
            }),
            "resources/read" => {
                let uri = params["uri"].as_str().unwrap_or_default();
                let pane = uri.strip_prefix(PANE).and_then(|id| id.parse::<u64>().ok());
                let (command, arguments, kind) = match pane {
                    Some(id) => ("pane.text", json!({ "pane": id }), "text/plain"),
                    None if uri == STATE => ("app.state", json!({}), "application/json"),
                    None => return Err(Refusal(BAD_VALUES, "The requested resource does not exist. Check the available resources and try again.".into(), json!({ "uri": uri }))),
                };
                let Value::Object(arguments) = arguments else { unreachable!("it is written as a table") };
                let given = self.terminal.call(command, arguments, None).map_err(|why| Refusal(BAD_VALUES, why, json!({ "uri": uri })))?;
                let text = content(given).swap_remove(0)["text"].take();
                json!({ "contents": [{ "uri": uri, "mimeType": kind, "text": text }], "ttlMs": 0, "cacheScope": "private" })
            }
            _ => return Err(Refusal::new(NO_METHOD, format!("there is no method {method}"))),
        })
    }

    /// Asked anew each time, since plugins come and go with their commands.
    fn commands(&self) -> std::result::Result<Vec<Command>, String> {
        let all = self.terminal.call("app.commands", Values::new(), None)?;
        serde_json::from_value(all).map_err(|error| format!("This helper and the running app are different versions: {error}. Update both to the same version."))
    }

    fn start(self: &Arc<Self>, id: &Value, params: &Value, modern: bool, queue: &Sender<Job>) -> Result<()> {
        let mut arguments = params["arguments"].as_object().cloned().unwrap_or_default();
        let command = match self.find(params["name"].as_str().unwrap_or_default()) {
            Ok(command) => command,
            // The model reads this, while an error of the protocol may not reach it.
            Err(why) => return self.answer(id, Ok(whole(failed(why), modern))),
        };
        let window = if command.has(WINDOW) { None } else { arguments.remove(WINDOW) };
        let window = match window.map(|w| w.as_u64().ok_or(w)) {
            None => None,
            Some(Ok(window)) => Some(window),
            Some(Err(wrong)) => return self.answer(id, Ok(whole(failed(format!("The `window` argument value {wrong} is not a window ID. Use a window ID instead.")), modern))),
        };
        lock(&self.running).insert(id.to_string());
        let (server, id, reads) = (self.clone(), id.clone(), command.effect == Effect::Reads);
        let job = move || {
            // One that was called off before its turn is not run.
            if !lock(&server.running).contains(&id.to_string()) {
                return;
            }
            let result = match server.terminal.call(&command.id, arguments, window) {
                Ok(value) => json!({ "content": content(value), "isError": false }),
                Err(why) => failed(why),
            };
            if lock(&server.running).remove(&id.to_string()) {
                // A client that has gone reads no answers.
                let _ = server.answer(&id, Ok(whole(result, modern)));
            }
        };
        if reads {
            thread::Builder::new().name("reading".into()).spawn(job)?;
        } else {
            let _ = queue.send(Box::new(job));
        }
        Ok(())
    }

    fn find(&self, name: &str) -> std::result::Result<Command, String> {
        let command = self.commands()?.into_iter().find(|c| c.name() == name).ok_or_else(|| format!("Tool {name:?} does not exist. Check the name and try again."))?;
        if command.effect > self.most {
            return Err(format!("Tool {name} is not permitted. Add `--allow` to this server's settings to allow it."));
        }
        Ok(command)
    }
}

fn failed(why: String) -> Value {
    json!({ "content": [{ "type": "text", "text": why }], "isError": true })
}

/// Newer clients want to be told that nothing more is asked of them.
fn whole(mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
    }
    result
}
