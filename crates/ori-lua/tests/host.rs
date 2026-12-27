//! Plugins against a stand-in for the app.

use ori_core::{Right, Values};
use ori_lua::{Declaration, Host, Limits, Plugin, Spec};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(20);

/// Answers commands from what they were given, and tells what happened.
struct App(Mutex<Sender<String>>);

impl App {
    fn tell(&self, what: String) {
        let _ = self.0.lock().unwrap().send(what);
    }
}

impl Host for App {
    fn call(&self, plugin: &str, command: &str, arguments: Values) -> Result<Value, String> {
        self.tell(format!("{plugin} calls {command} {}", Value::Object(arguments.clone())));
        match command {
            "tab.new" => Ok(json!({ "id": 7, "panes": [1, 2] })),
            _ => Err(format!("`{command}` does not exist")),
        }
    }
    fn declare(&self, _: &str, what: Declaration) -> Result<(), String> {
        self.tell(format!("{what:?}"));
        Ok(())
    }
    fn log(&self, plugin: &str, text: &str) {
        self.tell(format!("{plugin}: {text}"));
    }
    fn program(&self, name: &str) -> std::process::Command {
        let mut command = std::process::Command::new(name);
        command.env("HOST", "asked");
        command
    }
}

struct Stage {
    plugin: Plugin,
    heard: Receiver<String>,
}

impl Stage {
    fn with(init: &str, rights: &[Right], state: Value) -> Result<Self, String> {
        Self::keeping(init, rights, state, None)
    }

    fn keeping(init: &str, rights: &[Right], state: Value, storage: Option<&Path>) -> Result<Self, String> {
        let (sender, heard) = channel();
        let init = init.to_string();
        let modules = move |name: &str| match name {
            "init" => Some(init.clone()),
            "greet" => Some("local m = {} function m.hello(n) return 'hello ' .. n end return m".into()),
            "broken" => Some("return +".into()),
            _ => None,
        };
        let spec = Spec { name: "clock".into(), modules: Box::new(modules), rights: rights.iter().copied().collect(), storage: storage.map(PathBuf::from), state };
        let (ready, loaded) = channel();
        let limits = Limits { instructions: 2_000_000, memory: 16 << 20 };
        let plugin = Plugin::start(spec, limits, Arc::new(App(Mutex::new(sender))), move |r| drop(ready.send(r))).unwrap();
        loaded.recv_timeout(PATIENCE).unwrap().map(|()| Self { plugin, heard })
    }

    fn new(init: &str) -> Self {
        Self::with(init, &[], Value::Null).unwrap()
    }

    /// The next thing the app was told.
    fn next(&self) -> String {
        self.heard.recv_timeout(PATIENCE).unwrap()
    }

    fn run(&self, id: &str, arguments: Value) -> Result<Value, String> {
        let (sender, answer) = channel();
        let Value::Object(arguments) = arguments else { panic!("not a table") };
        self.plugin.command(id, arguments, Box::new(move |r| drop(sender.send(r))));
        answer.recv_timeout(PATIENCE).unwrap()
    }
}

#[test]
fn a_plugin_calls_commands_and_its_mistakes_name_their_line() {
    let s = Stage::new("local tab = ori.tab.new{ title = 'x' }\nprint(tab.id, #tab.panes)\nlocal ok, e = pcall(function()\n  ori.tab.nw()\nend)\nprint(e)\nprint(select(2, pcall(ori.tab.new, 5)))");
    assert_eq!(s.next(), r#"clock calls tab.new {"title":"x"}"#);
    assert_eq!(s.next(), "clock: 7 2");
    assert_eq!(s.next(), "clock calls tab.nw {}");
    assert_eq!(s.next(), "clock: init.lua:4: `tab.nw` does not exist");
    assert!(s.next().contains("the arguments of tab.new must be a table, not a number"));
}

#[test]
fn declared_commands_run_with_arguments_and_values_survive_the_way() {
    let s = Stage::new(
        "ori.command{ id = 'clock.echo', arguments = { { name = 'times', kind = 'integer', default = 2 } }, run = function(a) return a end }
         ori.command{ id = 'clock.fail', run = function() error('no time') end }
         ori.command{ id = 'clock.loop', run = function() local t = {} t.t = t return t end }",
    );
    let declared = s.next();
    assert!(declared.contains(r#"id: "clock.echo""#) && declared.contains(r#"name: "times", kind: Integer"#), "{declared}");
    s.next();
    s.next();
    let value = json!({ "list": [1, 2.5, "drei", [true]], "deep": { "a": { "b": -3 } }, "text": "漢字\u{1f980}" });
    assert_eq!(s.run("clock.echo", value.clone()), Ok(value));
    assert_eq!(s.run("clock.fail", json!({})).unwrap_err(), "init.lua:2: no time");
    assert!(s.run("clock.loop", json!({})).unwrap_err().contains("containing itself"));
}

/// One who writes it must not believe that a password is kept from others when it is not.
#[test]
fn a_setting_that_a_plugin_calls_secret_is_declared_so() {
    let with = |more: &str| format!("ori.setting{{ id = 'clock.token', kind = 'text', default = ''{more} }}");
    for (more, secret) in [(", secret = true", true), (", secret = false", false), ("", false)] {
        let declared = Stage::new(&with(more)).next();
        assert!(declared.contains(&format!("secret: {secret}")), "{more}: {declared}");
    }
    assert!(Stage::with(&with(", secret = 'yes'"), &[], Value::Null).is_err());
}

#[test]
fn events_reach_every_handler_and_one_that_fails_stops_no_other() {
    let s = Stage::new(
        "ori.on('tab.opened', function(e) error('oops') end)
         local stop
         stop = ori.on('tab.opened', function(e) print('second', e.id) stop() end)
         ori.on('tab.opened', function(e) print('third', e.id) end)",
    );
    assert_eq!(s.next(), r#"Listen("tab.opened")"#);
    s.plugin.event("tab.opened", json!({ "id": 1 }));
    s.plugin.event("tab.opened", json!({ "id": 2 }));
    let heard: Vec<String> = (0..5).map(|_| s.next()).collect();
    assert_eq!(heard, ["clock: tab.opened: init.lua:1: oops", "clock: second 1", "clock: third 1", "clock: tab.opened: init.lua:1: oops", "clock: third 2"]);
}

#[test]
fn timers_run_in_order_and_can_be_cancelled() {
    let s = Stage::new(
        "local n = 0
         local stop
         ori.after(0.5, function() print('once') end)
         local never = ori.after(0.04, function() print('never') end)
         never()
         stop = ori.every(0.02, function() n = n + 1 if n == 2 then stop() print('twice') ori.after(1, function() print('end') end) end end)",
    );
    assert_eq!([s.next(), s.next(), s.next()], ["clock: twice", "clock: once", "clock: end"]);
}

#[test]
fn state_outlives_a_reload() {
    let count = "ori.state.runs = (ori.state.runs or 0) + 1 print(ori.state.runs)";
    let first = Stage::new(count);
    let (sender, kept) = channel();
    first.plugin.state(Box::new(move |state| drop(sender.send(state))));
    let state = kept.recv_timeout(PATIENCE).unwrap().unwrap();
    assert_eq!(state, json!({ "runs": 1 }));
    let second = Stage::with(count, &[], state).unwrap();
    assert_eq!(second.next(), "clock: 2");
}

#[test]
fn modules_load_once_and_broken_code_is_reported() {
    let s = Stage::new("print(require('greet').hello('you'), require('greet') == require('greet'))\nprint(select(2, pcall(require, 'gone')))\nprint(select(2, pcall(require, 'broken')))");
    assert_eq!(s.next(), "clock: hello you true");
    assert!(s.next().contains("Lua module \"gone\""));
    let broken = s.next();
    assert!(broken.contains("broken.lua:1:"), "{broken}");
    let failed = Stage::with("x = = 1", &[], Value::Null).err().unwrap();
    assert!(failed.starts_with("init.lua:1:"), "{failed}");
}

#[cfg(unix)]
#[test]
fn programs_run_only_with_the_right_to_and_not_for_ever() {
    let code = "local r = ori.run{ 'cat', input = 'fed' } print(r.code, r.output)
        print(ori.run{ 'sh', '-c', 'echo bad >&2; exit 3' }.code)
        print(select(2, pcall(ori.run, { 'tail', '-f', '/dev/null', seconds = 0.2 })))
        print(select(2, pcall(ori.run, { 'no-such-program' })))";
    let s = Stage::with(code, &[Right::Processes], Value::Null).unwrap();
    assert_eq!([s.next(), s.next()], ["clock: 0 fed", "clock: 3"]);
    assert!(s.next().contains("tail took longer than 0.2 seconds"));
    assert!(s.next().contains("no-such-program: "));
    let refused = Stage::with("ori.run{ 'true' }", &[], Value::Null).err().unwrap();
    assert!(refused.starts_with("init.lua:1:") && refused.contains("description file"), "{refused}");
}

#[test]
fn a_handler_past_its_limits_is_stopped_once_and_the_plugin_lives_on() {
    for attack in ["while true do pcall(function() while true do end end) end", "local s = 'x' while true do s = s .. s end", "local c = coroutine.wrap(function() while true do end end) while true do pcall(c) end", "return string.find(string.rep('a', 30000), string.rep('a*', 12) .. 'b')"] {
        let s = Stage::new(&format!("ori.on('a.b', function() {attack} end) ori.command{{ id = 'clock.ask', run = function() return 42 end }}"));
        s.next();
        s.next();
        s.plugin.event("a.b", Value::Null);
        let told = s.next();
        assert!(told.contains("budget") || told.contains("memory"), "{told}");
        // Forgotten, so the second event costs nothing.
        s.plugin.event("a.b", Value::Null);
        assert_eq!(s.run("clock.ask", json!({})), Ok(json!(42)));
        assert!(s.heard.try_recv().is_err());
    }
    assert!(Stage::with("while true do end", &[], Value::Null).err().unwrap().contains("budget"));
}

#[test]
fn nothing_in_reach_leads_out() {
    let s = Stage::new("for _, n in ipairs{ 'io', 'load', 'loadstring', 'dofile', 'loadfile', 'debug', 'package' } do assert(_G[n] == nil, n) end for _, n in ipairs{ 'execute', 'exit', 'remove', 'rename', 'getenv', 'tmpname' } do assert(os[n] == nil, n) end print(type(os.date('%H:%M')))");
    assert_eq!(s.next(), "clock: string");
}

#[test]
fn stubs_name_every_command_with_its_arguments() {
    use ori_core::{Command, Effect, Event, Kind, Owner, Registry, Schema};
    let mut r = Registry::default();
    let arguments = Schema::default().required("name", Kind::Text, "What to call it").with_default("side", Kind::choice(&["left", "right"]), "left", "");
    r.add_command(&Owner::App, Command { id: "tab.rename".into(), title: "Rename the tab".into(), category: "Tabs".into(), effect: Effect::Arranges, arguments, handler: () }).unwrap();
    r.add_event(&Owner::App, Event::new("tab.opened", "A tab opened", Schema::default().required("id", Kind::Integer { min: 0, max: 9 }, ""))).unwrap();
    let stubs = ori_lua::stubs(&r);
    for line in ["ori.tab = {}", "---@param arguments { name: string, side?: \"left\"|\"right\" }", "function ori.tab.rename(arguments) end", "---@overload fun(event: \"tab.opened\", run: fun(payload: { id: integer })): fun()"] {
        assert!(stubs.lines().any(|l| l == line), "{line}\n{stubs}");
    }
}

#[test]
fn what_is_kept_is_there_at_the_next_start_and_bounded() {
    let folder = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/storage-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("plugins/clock.json");
    let start = |init: &str| Stage::keeping(init, &[], Value::Null, Some(&file)).unwrap();
    let s = start("print(ori.storage.get('n')) ori.storage.set('n', { 1, 'zwei' }) ori.storage.set('gone', 1) ori.storage.set('gone', nil)");
    assert_eq!(s.next(), "clock: nil");
    // The new one reads what the old one wrote, once that has.
    let s = start("local n = ori.storage.get('n') print(n[1], n[2], ori.storage.get('gone')) print(pcall(ori.storage.set, 'big', ('x'):rep(2000000)))");
    assert_eq!(s.next(), "clock: 1 zwei nil");
    assert!(s.next().contains("more than 1048576 bytes"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"n":[1,"zwei"]}"#);
    std::fs::write(&file, "{ broken").unwrap();
    // What cannot be read is told and not written over.
    let s = start("print(pcall(ori.storage.set, 'n', 1))");
    assert!(s.next().contains("clock.json"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken");
    std::fs::remove_dir_all(&folder).unwrap();
    let s = start("print(pcall(ori.storage.set, 'n', 1))");
    assert!(s.next().starts_with("clock: true"));
    assert!(!folder.exists(), "what was taken away is back");
    let s = Stage::new("print(pcall(ori.storage.get, 'n'))");
    assert!(s.next().contains("no folder to store data"));
}

/// Answers a call only when it is told to, so that a plugin sits in the middle of its code.
struct Held(Mutex<Sender<String>>, Mutex<Receiver<()>>);

impl Host for Held {
    fn call(&self, _: &str, _: &str, _: Values) -> Result<Value, String> {
        self.0.lock().unwrap().send("asks".into()).unwrap();
        self.1.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        Ok(Value::Null)
    }
    fn declare(&self, _: &str, _: Declaration) -> Result<(), String> {
        Ok(())
    }
    fn log(&self, _: &str, text: &str) {
        self.0.lock().unwrap().send(text.into()).unwrap();
    }
    fn program(&self, name: &str) -> std::process::Command {
        self.0.lock().unwrap().send(format!("starts {name}")).unwrap();
        std::process::Command::new(name)
    }
}

#[test]
fn a_plugin_that_was_dropped_in_the_middle_starts_no_program_and_keeps_nothing() {
    let folder = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/dropped-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("plugins/clock.json");
    // In a handler, and in code that never got to its end.
    for (before, after) in [("ori.on('a.b', function()", "end)"), ("", "")] {
        let init = format!(
            "{before}
                ori.storage.set('n', 1)
                ori.tab.new()
                print(pcall(ori.run, {{ 'git', '--version' }}))
                print(pcall(ori.run, {{ 'git', '--version' }}, function() end))
                print(pcall(ori.storage.set, 'n', 2))
            {after}"
        );
        let ((sender, heard), (go, wait)) = (channel(), channel());
        let modules = Box::new(move |name: &str| (name == "init").then(|| init.clone()));
        let spec = Spec { name: "clock".into(), modules, rights: [Right::Processes].into(), storage: Some(file.clone()), state: Value::Null };
        let plugin = Plugin::start(spec, Limits::default(), Arc::new(Held(Mutex::new(sender), Mutex::new(wait))), |_| {}).unwrap();
        plugin.event("a.b", Value::Null);
        assert_eq!(heard.recv_timeout(PATIENCE).unwrap(), "asks");
        drop(plugin);
        go.send(()).unwrap();
        for _ in 0..3 {
            let said = heard.recv_timeout(PATIENCE).unwrap();
            assert!(said.starts_with("false") && said.contains("The plugin was stopped"), "{said}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"n":1}"#);
        std::fs::remove_file(&file).unwrap();
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_program_runs_while_the_plugin_goes_on() {
    if cfg!(windows) {
        return;
    }
    let init = "ori.run({ 'sh', '-c', 'read x; echo got $x', input = 'it\\n' }, function(r, e) print(r.output, e) end)
                ori.run({ 'no-such-program' }, function(r, e) print(r, e) end)
                print('first')
                local ok, n = pcall(function() for i = 1, 100 do ori.run({ 'sleep', '30', seconds = 0.01 }, function() end) end end)
                print(n)";
    let s = Stage::with(init, &[Right::Processes], Value::Null).unwrap();
    assert_eq!(s.next(), "clock: first");
    assert!(s.next().contains("more than 16 programs at once"));
    let mut said = [s.next(), s.next()];
    said.sort();
    assert!(said[0].starts_with("clock: got it\n"), "{said:?}");
    assert!(said[1].starts_with("clock: nil no-such-program: "), "{said:?}");
    let s = Stage::new("print(pcall(ori.run, { 'true' }, function() end))");
    assert!(s.next().contains("without the `processes` permission"));
}

#[test]
fn the_host_prepares_each_program() {
    if cfg!(windows) {
        return;
    }
    let init = "print(ori.run({ 'sh', '-c', 'echo $HOST' }).output) ori.run({ 'sh', '-c', 'echo $HOST' }, function(r) print(r.output) end)";
    let s = Stage::with(init, &[Right::Processes], Value::Null).unwrap();
    assert_eq!([s.next(), s.next()], ["clock: asked\n", "clock: asked\n"]);
}

#[test]
fn what_shows_something_rests_while_nobody_sees_it() {
    let s = Stage::new("local n = 0 ori.while_seen(3600, function() n = n + 1 print('drawn', n) end) ori.command{ id = 'clock.n', run = function() return n end }");
    s.next();
    assert_eq!(s.next(), "clock: drawn 1");
    // It is due by now or not for long, but nobody looks.
    s.plugin.seen(false);
    assert_eq!(s.run("clock.n", json!({})), Ok(json!(1)));
    s.plugin.seen(true);
    assert_eq!(s.next(), "clock: drawn 2");
    // What was seen all along changes nothing.
    s.plugin.seen(true);
    assert_eq!(s.run("clock.n", json!({})), Ok(json!(2)));
}

#[test]
fn what_a_program_is_given_is_no_text_for_a_shell() {
    if cfg!(windows) {
        return;
    }
    // As a branch or a host may be called.
    let init = "local name = 'x;id $(id) `id` | id' print(ori.run({ 'printf', '%s', name }).output == name) ori.run({ 'printf', '%s', name }, function(r) print(r.output == name) end)";
    let s = Stage::with(init, &[Right::Processes], Value::Null).unwrap();
    assert_eq!((s.next(), s.next()), ("clock: true".into(), "clock: true".into()));
}

#[test]
fn the_time_is_that_of_the_persons_clock() {
    // On a wall it is a whole number of quarters of an hour from UTC, and !-formats are UTC.
    let s = Stage::new("local function m(f) local h, m = os.date(f, 1750000000):match('(%d+):(%d+)') return h * 60 + m end print(os.date('!%H:%M', 1750000000), (m('%H:%M') - m('!%H:%M')) % 15, type(os.date('*t').hour), os.date('*t', 0).year >= 1969)");
    assert_eq!(s.next(), "clock: 15:06 0 number true");
}

#[test]
fn a_regular_expression_gives_its_parts_and_has_limits() {
    let s = Stage::new(r#"
        local find = ori.regex("^(\\w+): (?:(\\d+)|none)")
        local a, b = find("Größe: 12 of 20"), find("Größe: none")
        print(a[0], a[1], a[2], b[2], find("12"))
        print(pcall(ori.regex, "(a"))
        print(pcall(ori.regex, "(?:\\w{100}){100}"))
        print(pcall(ori.regex, 5))
        -- What would take others years, on hostile text.
        print(ori.regex("^(a+)+$")(("a"):rep(60000) .. "!"))
        print(ori.regex("b")(("a"):rep(70000) .. "b"))
        local all = {}
        print(pcall(function() for i = 1, 100 do all[i] = ori.regex("a") end end))
        print(#all)
        all = nil
        collectgarbage()
        print(ori.regex("a")("a")[0])
    "#);
    assert_eq!(s.next(), "clock: Größe: 12 Größe 12 false nil");
    let bad = s.next();
    assert!(bad.contains("false") && bad.contains("unclosed group"), "{bad}");
    let large = s.next();
    assert!(large.contains("false") && large.contains("size limit"), "{large}");
    assert!(s.next().contains("the pattern must be a string"));
    assert_eq!([s.next(), s.next()], ["clock: nil", "clock: nil"]);
    assert!(s.next().contains("more than 64"));
    let had = s.next();
    assert!(had == "clock: 63" || had == "clock: 64" || had.starts_with("clock: 6"), "{had}");
    assert_eq!(s.next(), "clock: a");
}
