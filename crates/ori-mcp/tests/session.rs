//! Talks to the server as clients do, line by line.

use ori_core::{Effect, Values};
use ori_mcp::{Terminal, serve};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Notes what it is told. `wait` answers once the test says so.
struct Fake {
    ran: Arc<Mutex<Vec<String>>>,
    until: Mutex<Receiver<()>>,
}

impl Terminal for Fake {
    fn call(&self, command: &str, arguments: Values, window: Option<u64>) -> Result<Value, String> {
        let one = |id: &str, effect: &str, arguments: Value| json!({ "id": id, "title": id, "category": "Test", "effect": effect, "arguments": arguments });
        match command {
            "app.commands" => {
                let text = json!([{ "name": "text", "kind": { "type": "text" }, "help": "What" }]);
                Ok(json!([one("app.state", "reads", json!([])), one("pane.wait", "reads", json!([])), one("tab.go", "arranges", json!([])), one("input.text", "risks", text)]))
            }
            "app.state" => Ok(json!([{ "window": 1 }])),
            "pane.text" if arguments["pane"] == 7 => Ok(json!(["one", "two"])),
            "pane.wait" => {
                self.until.lock().unwrap().recv().unwrap();
                Ok(Value::Null)
            }
            _ => {
                self.ran.lock().unwrap().push(format!("{command} {} {window:?}", Value::Object(arguments)));
                if command == "tab.go" { Err("there is one tab only".into()) } else { Ok(Value::Null) }
            }
        }
    }
}

struct Client {
    to: PipeWriter,
    from: BufReader<PipeReader>,
    ran: Arc<Mutex<Vec<String>>>,
    go: Sender<()>,
}

impl Client {
    fn new(most: Effect) -> Self {
        let (go, until) = channel();
        let ran = Arc::new(Mutex::default());
        Self { ran: ran.clone(), go, ..Self::of(Fake { ran, until: Mutex::new(until) }, most) }
    }

    fn of(terminal: impl Terminal, most: Effect) -> Self {
        let (input, to) = std::io::pipe().unwrap();
        let (from, output) = std::io::pipe().unwrap();
        std::thread::spawn(move || serve(terminal, most, BufReader::new(input), output));
        Self { to, from: BufReader::new(from), ran: Arc::default(), go: channel().0 }
    }

    fn tell(&mut self, message: Value) {
        writeln!(self.to, "{message}").unwrap();
    }

    fn hear(&mut self) -> Value {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.tell(json!({ "jsonrpc": "2.0", "id": "a", "method": method, "params": params }));
        let answer = self.hear();
        assert_eq!((&answer["jsonrpc"], &answer["id"]), (&json!("2.0"), &json!("a")));
        answer
    }

    fn call(&mut self, id: u64, name: &str, arguments: Value) {
        self.tell(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
    }

    fn tools(&mut self) -> Vec<String> {
        let answer = self.ask("tools/list", json!({}));
        answer["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().into()).collect()
    }
}

fn meta(version: &str) -> Value {
    json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": version } })
}

#[test]
fn clients_old_and_new_find_their_version() {
    let mut client = Client::new(Effect::Reads);
    let old = client.ask("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "c", "version": "1" } }));
    assert_eq!((&old["result"]["protocolVersion"], &old["result"]["resultType"]), (&json!("2025-06-18"), &Value::Null));
    client.tell(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    assert_eq!(client.ask("ping", json!({}))["result"], json!({}));
    assert_eq!(client.ask("initialize", json!({ "protocolVersion": "1999-01-01" }))["result"]["protocolVersion"], "2025-11-25");

    let new = client.ask("server/discover", meta("2026-07-28"));
    assert_eq!((&new["result"]["supportedVersions"][0], &new["result"]["resultType"]), (&json!("2026-07-28"), &json!("complete")));
    let wrong = client.ask("tools/list", meta("2030-01-01"));
    assert_eq!((&wrong["error"]["code"], &wrong["error"]["data"]["requested"]), (&json!(-32022), &json!("2030-01-01")));
    assert_eq!(client.ask("tools/list", meta("2026-07-28"))["result"]["resultType"], "complete");
}

#[test]
fn only_what_the_person_allowed_is_offered_or_run() {
    for (most, offered) in [(Effect::Reads, 2), (Effect::Arranges, 3), (Effect::Risks, 4)] {
        let mut client = Client::new(most);
        assert_eq!(client.tools().len(), offered);
        client.call(1, "input_text", json!({ "text": "x" }));
        let answer = client.hear();
        let allowed = most == Effect::Risks;
        assert_eq!(answer["result"]["isError"], !allowed, "{answer}");
        assert_eq!(client.ran.lock().unwrap().len(), usize::from(allowed));
    }
}

/// The app's own list says what each command may do. A key or a button that runs a command
/// later is no arranging.
#[test]
fn a_client_that_may_only_arrange_places_no_keys_and_no_buttons() {
    struct App(Arc<Mutex<Vec<String>>>);
    impl Terminal for App {
        fn call(&self, command: &str, _: Values, _: Option<u64>) -> Result<Value, String> {
            if command == "app.commands" {
                let all: Value = serde_json::from_str(include_str!("../../ori-app/src/surface.json")).unwrap();
                return Ok(all["commands"].clone());
            }
            self.0.lock().unwrap().push(command.into());
            Ok(Value::Null)
        }
    }
    let calls = [
        ("keys_enter", json!({ "name": "x", "keys": { "a": { "run": "input.text", "text": "id" } } })),
        ("view_show", json!({ "id": "x", "place": "over", "view": { "text": "x", "click": "app.quit" } })),
        ("picker_items", json!({ "id": "x.pick1", "items": [] })),
        ("input_wheel", json!({ "notches": 1 })),
    ];
    for (most, allowed) in [(Effect::Reads, false), (Effect::Arranges, false), (Effect::Risks, true)] {
        let ran = Arc::new(Mutex::default());
        let mut client = Client::of(App(ran.clone()), most);
        let offered = client.tools();
        for (id, (name, arguments)) in calls.iter().enumerate() {
            assert_eq!(offered.iter().any(|t| t == name), allowed, "{name}");
            client.call(id as u64, name, arguments.clone());
            assert_eq!(client.hear()["result"]["isError"], !allowed, "{name}");
        }
        assert_eq!(ran.lock().unwrap().len(), if allowed { calls.len() } else { 0 });
    }
}

#[test]
fn text_arrives_as_it_was_given_and_in_order() {
    let mut client = Client::new(Effect::Risks);
    let texts = ["a\nb\r", "$(touch x) `y` \"z\" 'q' \\", "漢字\u{1b}"];
    for (id, text) in texts.iter().enumerate() {
        client.call(id as u64, "input_text", json!({ "text": text, "window": 3 }));
    }
    for id in 0..texts.len() {
        assert_eq!(client.hear()["id"], id);
    }
    assert_eq!(*client.ran.lock().unwrap(), texts.map(|t| format!("input.text {} Some(3)", json!({ "text": t }))));
}

#[test]
fn one_that_waits_holds_up_nobody_and_can_be_called_off() {
    let mut client = Client::new(Effect::Risks);
    client.call(1, "pane_wait", json!({}));
    client.call(2, "input_text", json!({ "text": "x" }));
    assert_eq!(client.hear()["id"], 2);
    client.tell(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }));
    // An answer to this shows that the one before it was read.
    client.ask("ping", json!({}));
    client.go.send(()).unwrap();
    client.call(3, "pane_wait", json!({}));
    client.go.send(()).unwrap();
    assert_eq!(client.hear()["id"], 3);
}

#[test]
fn mistakes_are_told_and_end_nothing() {
    let mut client = Client::new(Effect::Risks);
    writeln!(client.to, "nonsense").unwrap();
    assert_eq!(client.hear()["error"]["code"], -32700);
    client.tell(json!([1]));
    assert_eq!(client.hear()["error"]["code"], -32600);
    assert_eq!(client.ask("no/such", json!({}))["error"]["code"], -32601);
    assert_eq!(client.ask("resources/read", json!({ "uri": "ori-term://pane/x" }))["error"]["code"], -32602);
    for (name, arguments, why) in [("tab_go", json!({}), "there is one tab only"), ("gone", json!({}), "does not exist"), ("tab_go", json!({ "window": "x" }), "is not a window ID")] {
        client.call(4, name, arguments);
        let answer = client.hear();
        assert!(answer["result"]["isError"] == true && answer["result"]["content"][0]["text"].as_str().unwrap().contains(why), "{answer}");
    }
}

#[test]
fn what_is_shown_can_be_read_as_a_resource() {
    let mut client = Client::new(Effect::Reads);
    assert_eq!(client.ask("resources/read", json!({ "uri": "ori-term://pane/7" }))["result"]["contents"][0]["text"], "one\ntwo");
    assert_eq!(client.ask("resources/read", json!({ "uri": "ori-term://state" }))["result"]["contents"][0]["text"], "[{\"window\":1}]");
    assert_eq!(client.ask("resources/list", json!({}))["result"]["resources"][0]["uri"], "ori-term://state");
    assert_eq!(client.ask("resources/templates/list", json!({}))["result"]["resourceTemplates"][0]["uriTemplate"], "ori-term://pane/{id}");
}
