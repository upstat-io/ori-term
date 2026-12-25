//! What a shell says of its prompts and commands.

use super::super::{Event, Machine, Progress, ProgressState, Redraws, Terminal};
use super::contexts::Context;
use super::super::words::{Pairs, percent_decoded, plain, unescaped, unquoted};
use crate::cell::Mark;
use crate::mode::Mode;

/// What decides which input programs are told of, and how, and whether the cursor shows.
pub(in crate::terminal) const INPUT: [Mode; 12] = [
    Mode::MouseX10,
    Mode::MouseNormal,
    Mode::MouseButton,
    Mode::MouseAny,
    Mode::MouseUtf8,
    Mode::MouseSgr,
    Mode::MouseUrxvt,
    Mode::MouseSgrPixels,
    Mode::FocusEvents,
    Mode::CursorVisible,
    Mode::Win32Input,
    Mode::AutoRepeat,
];

/// Shells within shells that are told apart. Whoever begins more loses the outermost.
const MOST_SHELLS: usize = 16;
const MAX_NAME: usize = 64;

/// The console of Windows stands between a program and the terminal, and counts rows by
/// itself. A row more than it knows of would put all that follows one too low.
const KNOWS_ROWS: bool = !cfg!(windows);

type Input = ([bool; INPUT.len()], Vec<u8>);

/// What the shell told of itself.
#[derive(Default)]
pub(in crate::terminal) struct Shell {
    /// It marks where the output of commands begins.
    pub tells_commands: bool,
    /// It marks its prompts by itself, so that contexts need not stand for that.
    pub(super) marks_itself: bool,
    /// Those that gave themselves a name, each run by a command of the one before.
    named: Vec<Named>,
    clicks: Clicks,
    told: Option<Told>,
    pub(super) contexts: Vec<Context>,
    pub(super) iterm2: super::iterm2::Told,
}

struct Named {
    name: String,
    /// How it had its input before the command that runs the next one.
    before: Option<Input>,
    /// Rows that it marked as prompts.
    prompts: usize,
}

/// The line that the shell says it runs. Any output could say so, so it is only shown.
pub(in crate::terminal) struct Told {
    line: String,
    /// The command has begun, so the next one has another line.
    began: bool,
}

impl Told {
    fn new(line: &str) -> Self {
        Self { line: plain(line), began: false }
    }
}

impl Shell {
    /// Takes the line of a command from whoever else knows it.
    pub(super) fn runs(&mut self, line: &str, began: bool) {
        self.told = Some(Told { began, ..Told::new(line) });
    }
}

/// What a click in the line that is typed does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clicks {
    /// Left and right within one line, which all shells understand.
    #[default]
    Line,
    /// Left and right go on into the lines above and below.
    Lines,
    /// Up and down as well. If the column is kept, it comes back after a shorter line.
    Rows { keeps: bool },
    /// The shell is told of the click.
    Told,
}

impl Shell {
    /// What is left of it when the terminal is reset. A program must not be able to hide what
    /// it runs in, so that stays.
    pub fn after_reset(self) -> Self {
        Self { contexts: self.contexts, ..Self::default() }
    }
}

/// What follows a mark, in fields of a key and a value.
#[derive(Clone, Copy)]
struct Options<'a>(&'a str);

impl<'a> Options<'a> {
    fn get(self, key: &str) -> Option<&'a str> {
        Pairs::new(self.0, ';').first(key)
    }

    /// By which the shell names itself.
    fn name(self) -> Option<&'a str> {
        self.get("aid").filter(|name| (1..=MAX_NAME).contains(&name.len()))
    }

    fn clicks(self) -> Clicks {
        match (self.get("click_events"), self.get("cl")) {
            (Some("1"), _) => Clicks::Told,
            (_, Some("m")) => Clicks::Lines,
            (_, Some("v")) => Clicks::Rows { keeps: false },
            (_, Some("w")) => Clicks::Rows { keeps: true },
            _ => Clicks::Line,
        }
    }

    /// The first field is the code, unless there is an error, which need not be a number.
    fn exit(self) -> Option<i32> {
        match self.get("err") {
            Some("") => Some(0),
            Some(error) => Some(error.parse().ok().filter(|code| *code != 0).unwrap_or(1)),
            None => self.0.split(';').next().and_then(|code| code.parse().ok()),
        }
    }

    fn line(self) -> Option<Told> {
        let line = self.get("cmdline_url").map(percent_decoded).or_else(|| self.get("cmdline").map(unquoted))?;
        Some(Told::new(&line))
    }
}

impl Terminal {
    /// The command line of what ran last or runs, if the shell said it. It may be a lie.
    pub fn told_line(&self) -> Option<&str> {
        self.state.shell.told.as_ref().filter(|told| told.began && !told.line.is_empty()).map(|told| told.line.as_str())
    }

    pub fn clicks(&self) -> Clicks {
        self.state.shell.clicks
    }
}

impl Machine {
    pub(in crate::terminal) fn is_at_prompt(&self) -> bool {
        self.primary().prompt_open && self.before.is_none()
    }

    pub(super) fn set_mark(&mut self, mark: Mark) {
        let screen = self.screen_mut();
        let row = screen.cursor.point.row;
        screen.grid.row_mut(row).mark = mark;
    }

    /// How the shell had its input reported when a command began.
    fn keep_input(&mut self) {
        self.before = Some((INPUT.map(|m| self.modes.get(m)), self.primary().keyboard.clone()));
    }

    /// A program that dies, or whose connection does, leaves its reports on, and the
    /// shell would take them for typing. What the shell itself had is not touched.
    fn restore_input(&mut self) {
        if let Some((modes, keyboard)) = self.before.take() {
            INPUT.iter().zip(modes).for_each(|(mode, on)| self.modes.set(*mode, on));
            self.primary_mut().keyboard = keyboard;
            // No shell has any use for it.
            self.locator.stop();
            // Nor for the sets of others, which make a prompt unreadable. Any output can say this
            // too, and all it gets is ASCII.
            self.eight_bit = false;
            for screen in self.screens_mut() {
                screen.cursor.letters = Default::default();
            }
        }
    }

    /// OSC 133.
    pub(super) fn shell_mark(&mut self, rest: &str) {
        let (what, options) = rest.split_once(';').unwrap_or((rest, ""));
        let options = Options(options);
        self.shell.marks_itself |= matches!(what, "A" | "N" | "P" | "C");
        match what {
            // Prompts for the rest of a command, and those at the right, begin none. The latter
            // share their row with the first.
            "A" | "N" | "P" if options.get("k") == Some("r") => {}
            "A" | "N" | "P" if matches!(options.get("k"), Some("s" | "c")) => self.mark_unless_taken(Mark::Further),
            "A" | "N" | "P" => {
                if what == "N" && options.name().is_some_and(|name| self.shell.named.iter().any(|n| n.name == name)) {
                    self.finish_command(Options(""), options.name());
                }
                if what != "P" {
                    self.fresh_line();
                }
                self.enter_shell(options.name());
                // Who does not say is taken to draw all of it, as elsewhere, but only if
                // it tells of commands: their output would be cut otherwise. Or if it takes
                // clicks by their place, as only an editor can that draws its line itself.
                let redraws = match options.get("redraw") {
                    Some("0") => Redraws::Nothing,
                    Some("last") => Redraws::Last,
                    None if !self.shell.tells_commands && options.clicks() != Clicks::Told => Redraws::Nothing,
                    _ => Redraws::All,
                };
                self.begin_prompt(redraws);
                self.shell.clicks = options.clicks();
            }
            // After `I` the output begins with the next line, which is how it is read without
            // a mark for it.
            "B" | "I" => self.begin_input(),
            "C" => {
                if let Some(line) = options.line() {
                    self.shell.told = Some(line);
                }
                self.begin_output();
            }
            "D" => self.finish_command(options, options.name()),
            "L" => self.fresh_line(),
            "G" => {
                let percent = options.0.split(';').next().and_then(|p| p.parse::<u8>().ok());
                self.events.push(Event::Progress(percent.map(|p| Progress { state: ProgressState::Normal, percent: p.min(100) })));
            }
            _ => {}
        }
    }

    /// OSC 633, by which VS Code has the same and more. The environment that it can tell of is
    /// nobody's business here.
    pub(super) fn editor_mark(&mut self, rest: &str) {
        let (what, more) = rest.split_once(';').unwrap_or((rest, ""));
        match what {
            // The editor adds no line before a prompt.
            "A" => self.shell_mark("P"),
            "B" | "C" => self.shell_mark(what),
            "D" => self.finish_command(Options(more), None),
            "E" => self.shell.told = Some(Told::new(&unescaped(more.split(';').next().unwrap_or("")))),
            "P" => {
                if let Some(place) = more.split(';').next().and_then(|p| p.strip_prefix("Cwd=")) {
                    self.events.push(Event::Directory(unescaped(place)));
                }
            }
            "SetMark" => self.mark_place(),
            _ => {}
        }
    }

    /// Something to come back to, as prompts are. It takes no mark from the shell.
    pub(super) fn mark_place(&mut self) {
        self.mark_unless_taken(Mark::Place);
    }

    fn mark_unless_taken(&mut self, mark: Mark) {
        let screen = self.screen_mut();
        let line = screen.grid.row_mut(screen.cursor.point.row);
        if line.mark == Mark::None {
            line.mark = mark;
        }
    }

    /// Goes to the next line unless the cursor is where one begins.
    fn fresh_line(&mut self) {
        if KNOWS_ROWS && self.cursor().point.column != 0 {
            self.carriage_return();
            self.index();
        }
    }

    /// A shell that names itself asks for a command.
    fn enter_shell(&mut self, name: Option<&str>) {
        let Some(name) = name else { return };
        if self.shell.named.iter().any(|n| n.name == name) {
            self.leave_shells(name);
            return;
        }
        let before = self.before.take();
        let named = &mut self.shell.named;
        if named.len() == MOST_SHELLS {
            named.remove(0);
        }
        if let Some(outer) = named.last_mut() {
            outer.before = before;
        }
        named.push(Named { name: name.into(), before: None, prompts: 0 });
    }

    /// Whatever runs within that shell has ended. Gives how many prompts of others came
    /// after its own.
    fn leave_shells(&mut self, name: &str) -> usize {
        let named = &mut self.shell.named;
        let Some(at) = named.iter().position(|n| n.name == name) else { return 0 };
        if at + 1 == named.len() {
            return 0;
        }
        self.before = named[at].before.take();
        named.drain(at + 1..).map(|n| n.prompts).sum()
    }

    pub(super) fn begin_prompt(&mut self, redraws: Redraws) {
        self.end_statuses();
        let screen = self.screen_mut();
        screen.redraws = redraws;
        screen.prompt_open = true;
        // Shells tell of an end before each prompt, and again when they draw it anew. It is
        // not the end of what will be run here.
        let line = screen.grid.row_mut(screen.cursor.point.row);
        let new = std::mem::replace(&mut line.mark, Mark::Prompt) != Mark::Prompt;
        (line.typed, line.exit) = (None, None);
        if let Some(named) = self.shell.named.last_mut() {
            named.prompts += new as usize;
        }
    }

    fn begin_input(&mut self) {
        let screen = self.screen_mut();
        let (row, width) = (screen.cursor.point.row, screen.grid.size().columns);
        // It is kept with the row where the line begins, as that is where marks stay when the
        // width changes.
        let head = (0..row).rev().take_while(|&r| screen.grid.row(r).wrapped).last().unwrap_or(row);
        let typed = (row - head) * width + screen.cursor.point.column;
        let line = screen.grid.row_mut(head);
        // A one-line prompt keeps its mark; input shares the row.
        if matches!(line.mark, Mark::None | Mark::Place) {
            line.mark = Mark::Input;
        }
        line.typed = u16::try_from(typed).ok();
    }

    pub(super) fn begin_output(&mut self) {
        self.shell.tells_commands = true;
        self.shell.told.take_if(|told| told.began);
        self.shell.told.iter_mut().for_each(|told| told.began = true);
        let screen = self.screen();
        // A shell that says so before the line has ended means the next one.
        if screen.grid.row(screen.cursor.point.row).mark != Mark::Prompt {
            self.set_mark(Mark::Output);
        }
        self.keep_input();
        self.events.push(Event::CommandStarted);
    }

    fn finish_command(&mut self, options: Options, name: Option<&str>) {
        let mut within = 0;
        if let Some(name) = name {
            if self.shell.named.iter().any(|n| n.name == name) {
                within = self.leave_shells(name);
            } else if !self.shell.named.is_empty() {
                // One that has just begun tells of an end before its first prompt. That is not
                // the end of the command that runs it.
                return;
            }
        }
        self.end_command(options.exit(), within);
    }

    /// The command ended whose prompt is the last one but so many.
    pub(super) fn end_command(&mut self, exit: Option<i32>, within: usize) {
        self.restore_input();
        self.refuse_drops();
        self.keep_drags();
        let screen = self.screen_mut();
        // Once per prompt: the search can cross all of the scrollback.
        let open = std::mem::take(&mut screen.prompt_open) || within > 0;
        let grid = &mut screen.grid;
        let mut rows = if open { grid.numbers() } else { 0..0 }.rev().filter(|&n| grid.mark(n) == Some(Mark::Prompt));
        // If some were erased since, this is an older one, which has ended already.
        let prompt = rows.nth(within).filter(|&n| within == 0 || grid.exit(n).is_none());
        if let Some(prompt) = prompt {
            grid.set_exit(prompt, exit);
        }
        self.events.push(Event::CommandFinished { exit });
    }
}
