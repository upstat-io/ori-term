//! The parts of the app, each with what it adds. This is the one file that names them all:
//! `App` is handed the list and knows none of them by it.

use crate::app::App;
use crate::commands::{self, Part};
use crate::timers::Timer;
use crate::{closing, control, dropdown, dropping, events, files, finding, flags, floats, fonts, highlights, hosts, installed, layouts, marks, menu, modes, notices, offering, opening, overlay, panecare, picking, plugins, restore, scrolledit, selecting, sending, settings, several, tabcolor, tabgroup, themes, titles, tmux, views, workspace};
use crate::{clipboard, transfer, updates};

/// Signs stand in the status bar in this order.
pub static PARTS: &[Part] = &[
    Part { commands: commands::commands, ..Part::NONE },
    Part {
        timers: &[
            Timer { due: |app| app.windows.iter().filter_map(|w| w.deadline).min(), act: App::redraw_in_time },
            Timer { due: |app| app.windows.iter().filter_map(|w| w.title.due()).min(), act: App::title_in_time },
        ],
        ..Part::NONE
    },
    Part { commands: workspace::commands, ..Part::NONE },
    Part { commands: tabcolor::commands, ..Part::NONE },
    Part { commands: titles::acts::commands, ..Part::NONE },
    Part { commands: tabgroup::acts::commands, ..Part::NONE },
    Part {
        commands: control::commands,
        timers: &[Timer { due: |app| app.outside.until, act: App::end_sign }],
        sign: Some(|app, _| app.outside.sign()),
        ..Part::NONE
    },
    Part { events: events::declared, timers: &[Timer { due: |app| app.told.due(), act: App::look_for_waiting }], ..Part::NONE },
    Part { commands: plugins::commands, ..Part::NONE },
    Part { commands: views::commands, ..Part::NONE },
    Part { commands: overlay::commands, events: overlay::events, ..Part::NONE },
    Part { commands: settings::commands, settings: settings::declared, ..Part::NONE },
    Part { commands: themes::commands, ..Part::NONE },
    Part { commands: fonts::commands, ..Part::NONE },
    Part { commands: closing::commands, timers: &[Timer { due: |app| app.shut.due(), act: App::end_closed }], ..Part::NONE },
    Part { commands: sending::commands, ..Part::NONE },
    Part { commands: several::commands, sign: Some(App::several_sign), ..Part::NONE },
    Part { commands: clipboard::asking::commands, sign: Some(App::clipboard_sign), ..Part::NONE },
    Part {
        commands: transfer::asking::commands,
        timers: &[Timer { due: |app| app.came.as_ref().map(|c| c.until), act: App::end_came }],
        sign: Some(App::files_sign),
        ..Part::NONE
    },
    Part {
        commands: modes::commands,
        events: modes::events,
        timers: &[
            Timer { due: |app| app.keying.mode().and_then(|m| m.until), act: App::end_mode_in_time },
            Timer { due: |app| app.privacy.look, act: App::look_at_privacy },
        ],
        ..Part::NONE
    },
    Part { commands: files::commands, ..Part::NONE },
    Part { commands: || finding::commands().into(), ..Part::NONE },
    Part { commands: || opening::commands().into(), ..Part::NONE },
    Part { commands: || marks::commands().into(), ..Part::NONE },
    Part { commands: selecting::commands, timers: &[Timer { due: |app| app.pointing.due(), act: App::pull }], ..Part::NONE },
    Part { commands: || picking::commands().into(), ..Part::NONE },
    Part { commands: || notices::commands().into(), ..Part::NONE },
    Part { commands: || offering::asking::commands().into(), sign: Some(App::offer_sign), ..Part::NONE },
    Part { commands: restore::commands, timers: &[Timer { due: |app| app.keeper.due(), act: App::keep_in_time }], ..Part::NONE },
    Part { commands: || highlights::commands().into(), ..Part::NONE },
    Part { commands: || flags::commands().into(), ..Part::NONE },
    Part { commands: floats::commands, ..Part::NONE },
    Part { commands: || layouts::commands().into(), ..Part::NONE },
    Part { commands: || panecare::commands().into(), ..Part::NONE },
    Part { commands: menu::commands, ..Part::NONE },
    Part { commands: || scrolledit::commands().into(), ..Part::NONE },
    Part { commands: || dropdown::commands().into(), ..Part::NONE },
    Part { commands: dropping::commands, timers: &[Timer { due: |app| app.dropping.follow.map(|f| f.1), act: App::follow_file }], ..Part::NONE },
    Part { events: hosts::events, timers: &[Timer { due: |app| app.hosts.due(), act: App::join_in_time }], ..Part::NONE },
    Part {
        commands: || tmux::commands().into(),
        events: tmux::events,
        timers: &[Timer { due: |app| app.tmux.due(), act: App::look_for_tmux }],
        ..Part::NONE
    },
    Part { commands: installed::commands, ..Part::NONE },
    Part { commands: || updates::asking::commands().into(), sign: Some(App::update_sign), ..Part::NONE },
    Part { timers: &[Timer { due: |app| app.watched.next(), act: App::look_at_programs }], ..Part::NONE },
];
