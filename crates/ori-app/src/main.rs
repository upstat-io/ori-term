//! The program: windows, and `ori-term do` and `ori-term mcp` for driving one that runs. What
//! it can be started with stands in `arguments.rs`.

// Windows would open a console window beside ours.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod access;
mod app;
mod arguments;
mod asking;
mod backdrop;
mod effects;
mod bindings;
mod buttons;
mod choice;
mod choosing;
mod chrome;
mod clipboard;
mod commands;
mod console;
mod control;
mod drag;
mod drivers;
mod dragout;
mod dropping;
mod dropdown;
mod events;
mod features;
mod files;
mod find;
mod finding;
#[cfg(any(target_os = "macos", test))]
mod firstask;
#[cfg(any(target_os = "macos", test))]
mod oldapp;
mod flags;
mod doing;
mod floats;
mod fair;
mod graphics;
mod handing;
mod handover;
mod hearing;
mod highlights;
mod hosts;
mod install;
mod installed;
mod keys;
mod layouts;
mod links;
mod manifest;
mod mcp;
mod marks;
mod menu;
mod modes;
mod notices;
mod offering;
mod opening;
mod outgoing;
mod outside;
mod owner;
mod overlay;
mod pace;
mod painting;
mod pane;
mod panecare;
mod parting;
mod parts;
mod percent;
mod picker;
mod picking;
mod picture;
mod placing;
mod plugins;
mod pointer;
mod printed;
mod quoting;
mod restore;
mod room;
mod screen;
mod scrollbar;
mod scrolledit;
mod select;
mod secret;
mod selecting;
mod sending;
mod several;
mod settings;
mod shells;
mod sight;
mod sounding;
mod steps;
#[cfg(all(test, target_os = "linux"))]
mod surface;
mod system;
mod tabcolor;
mod tabgroup;
mod theme;
mod timers;
mod titles;
mod tmux;
mod transfer;

mod typing;
mod updates;
mod closing;
mod fonts;
mod given;
mod gliding;
// Only Wayland carries what goes out of a program yet.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod giving;
mod themes;
mod views;
mod watching;
mod window;
mod wishes;
mod workspace;

use anyhow::Result;
use app::{App, Options};
use arguments::Asked;
use dropdown::Start;
use handover::Handed;
use ori_pty::Spec;
use settings::{NewStart, Store};
use std::io::Write;
use winit::event_loop::EventLoop;
use winit::platform::run_on_demand::EventLoopExtRunOnDemand;

/// Prints an answer. Who stops reading before its end, as `head` does, has had enough.
fn say(text: &str) -> Result<()> {
    let _ = std::io::stdout().write_all(text.as_bytes());
    Ok(())
}

/// Ends as programs do that were started in a way they don't know.
fn wrong(why: &str) -> ! {
    eprintln!("ori-term: {why}\nRun `ori-term --help` to see all options.");
    std::process::exit(2)
}

fn main() -> Result<()> {
    system::start();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [word, socket] = arguments.as_slice() && word == owner::WORD {
        return owner::run(socket);
    }
    #[cfg(target_os = "linux")]
    if let [word, asked @ ..] = arguments.as_slice() && word == fonts::own::apart::WORD {
        return fonts::own::apart::serve(asked);
    }
    if arguments == [hosts::WORD] {
        return hosts::serve(&settings::usual_path());
    }
    if let Some(socket) = std::env::var_os(hosts::ask::ASKS) {
        return hosts::ask::answer(&socket, &arguments.join(" "));
    }
    let start = match arguments::read(&arguments) {
        Asked::Window(start) => *start,
        Asked::Do(words) => return control::client(&words),
        Asked::Mcp(words) => return mcp::run(&words),
        Asked::Help => return say(&arguments::help()),
        Asked::Version => return say(concat!("ori-term ", env!("CARGO_PKG_VERSION"), "\n")),
        Asked::Wrong(why) => wrong(&why),
    };
    // Started from a shell, it opens where that shell is.
    let mut directory = std::env::current_dir().ok();
    if let Some(folder) = start.directory {
        let folder = directory.unwrap_or_default().join(folder);
        if !folder.is_dir() {
            wrong(&format!("The folder {} does not exist. Check the spelling or create it first.", folder.display()));
        }
        directory = Some(folder);
    }
    let dropdown = start.dropdown.then_some(if start.hidden { Start::Waiting } else { Start::Shown });
    let settings = start.settings.unwrap_or_else(settings::usual_path);
    if let Some(start) = dropdown && dropdown::ask(&settings, start)? {
        return Ok(());
    }
    let registry = commands::declared(parts::PARTS);
    let store = Store::open(settings.clone(), &registry);
    // Nobody who tries other settings for a while is asked about the whole computer.
    #[cfg(target_os = "macos")]
    if settings == settings::usual_path() {
        firstask::begin(&settings, &store.state());
    }
    let mut spec = Spec { command: start.command, directory, ..Spec::default() };
    let mut typed = None;
    let alone = start.new_window || start.control || start.workspace.is_some() || dropdown.is_some();
    // Before anything is changed in the variables, all of which go along.
    if !alone && store.now.new_start == NewStart::Tab {
        match handover::acts::ask(&settings, &spec) {
            Handed::Opened => return Ok(()),
            Handed::Ended(code) => std::process::exit(code as i32),
            Handed::Left => {
                eprintln!("ori-term: {}", handover::acts::LEFT);
                std::process::exit(1);
            }
            Handed::Not => {}
            Handed::Unsure => typed = Some(std::mem::take(&mut spec.command)).filter(|words| !words.is_empty()),
        }
    }
    if let Some(files) = drivers::choice() {
        // SAFETY: nothing else runs yet that could read the environment.
        unsafe { std::env::set_var(drivers::SELECT, files) };
        // The choice is ours alone: programs in the terminal see every driver.
        spec.environment.insert(drivers::SELECT.into(), None);
    }
    // That of a terminal this one was started in, which is not meant.
    spec.environment.insert(control::VARIABLE.into(), None);
    let options = Options { settings, spec, workspace: start.workspace, dropdown, typed };
    // It is never let go. What is in the app, and threads that may outlast it, speak over its
    // connection to the desktop without keeping that, and would else use what is gone.
    let event_loop: &'static mut EventLoop<_> = Box::leak(Box::new(system::beginning(EventLoop::with_user_event(), options.dropdown.is_some()).build()?));
    let mut app = App::new(options, registry, store, event_loop.create_proxy(), parts::PARTS);
    if start.control {
        app.let_in()?;
    }
    event_loop.run_app_on_demand(&mut app)?;
    let (loads, result) = (app.graphics.is_none(), app.failure.take().map_or(Ok(()), Err));
    let code = if result.is_err() { 1 } else { app.code() as i32 };
    drop(app);
    if loads {
        if let Err(error) = &result {
            eprintln!("Error: {error:?}");
        }
        // Without a word to the libraries in the process: a graphics driver that a thread of
        // ours is still loading would clean up under it, and crash.
        system::leave(code);
    }
    result?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}
