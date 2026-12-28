//! How the title of a tab is put together from what is known of it.
//!
//! A person writes a [`Format`] with the letters of Konsole, `%d : %n` for one, so that whoever
//! comes from there can type theirs unchanged. It is read once and then filled from what is
//! [`Known`]. What programs say is only put in: it is never read as a format, and nothing runs.
//!
//! # What stands if a part is empty
//!
//! A format is a row of parts with text between them. A pair of brackets or of double quotes
//! with a part inside is a group. It is a row of its own, and one part of the row around it.
//!
//! 1. A part stands if there is something to show for it, a group if anything in it stands.
//! 2. Between two parts that stand and have none standing between them, one text stands: the
//!    last one there, which is the one that leads to the second part. With `%d : %n - %w` and no
//!    program that is `folder - title`.
//! 3. The text before the first part of a row and that after the last one stand if anything in
//!    the row does, whichever part it is.
//! 4. The brackets of a group come and go with it, so none is left without its partner.
//! 5. A bracket that has no partner in the format, or has no part inside, is text like any other.
//! 6. A format without parts always stands. One in which nothing stands gives no title.
//!
//! White space at both ends is taken off at last.

use std::borrow::Cow;
use std::net::Ipv4Addr;

/// The most characters that are read of a format.
pub const MAX_FORMAT: usize = 256;
/// The most characters that one thing known takes in a title.
pub const MAX_PART: usize = 200;
/// The most characters of a title.
pub const MAX_TITLE: usize = 400;

/// Stands where something was cut off.
const CUT: char = '…';

/// `<` and `>` count only as a pair, so `%d > %n` has an arrow in it and no bracket.
const BRACKETS: [(char, char); 5] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('"', '"')];

/// Whether the program in front is on this machine or on another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Local,
    Remote,
}

/// What a letter stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Program,
    Folder,
    Path,
    Title,
    Number,
    User,
    UserAt,
    Machine,
    MachineAndPort,
    Command,
    Prompt,
    Profile,
    /// A percent sign, which is text.
    Percent,
}

/// A letter of a format, for whoever lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letter {
    /// What stands after the `%`.
    pub sign: char,
    pub part: Part,
    /// A name for it that stays, by which texts for people are found.
    pub id: &'static str,
    /// What it could look like in a title.
    pub example: &'static str,
    /// The forms it is worth offering for. It is read in both, since one format can serve both.
    pub forms: &'static [Form],
}

const LOCAL: &[Form] = &[Form::Local];
const REMOTE: &[Form] = &[Form::Remote];
const BOTH: &[Form] = &[Form::Local, Form::Remote];

/// All letters there are, in the order in which they are best offered.
pub const LETTERS: [Letter; 13] = [
    Letter { sign: 'n', part: Part::Program, id: "program", example: "vim", forms: LOCAL },
    Letter { sign: 'd', part: Part::Folder, id: "folder", example: "notes", forms: BOTH },
    Letter { sign: 'D', part: Part::Path, id: "path", example: "~/work/notes", forms: BOTH },
    Letter { sign: 'w', part: Part::Title, id: "title", example: "notes.txt - VIM", forms: BOTH },
    Letter { sign: '#', part: Part::Number, id: "number", example: "3", forms: BOTH },
    Letter { sign: 'u', part: Part::User, id: "user", example: "ann", forms: BOTH },
    Letter { sign: 'U', part: Part::UserAt, id: "user_at", example: "ann@", forms: REMOTE },
    Letter { sign: 'h', part: Part::Machine, id: "machine", example: "server", forms: BOTH },
    Letter { sign: 'H', part: Part::MachineAndPort, id: "machine_and_port", example: "server.example.org:2222", forms: REMOTE },
    Letter { sign: 'c', part: Part::Command, id: "command", example: "tail -f log", forms: REMOTE },
    Letter { sign: 'B', part: Part::Prompt, id: "prompt", example: "$", forms: LOCAL },
    Letter { sign: 'p', part: Part::Profile, id: "profile", example: "Work", forms: BOTH },
    Letter { sign: '%', part: Part::Percent, id: "percent", example: "%", forms: BOTH },
];

/// One thing that has to be found out for a title: a field of [`Known`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    Program,
    /// The folder, and the home folder with it.
    Directory,
    Title,
    Number,
    User,
    Machine,
    Port,
    Command,
    Superuser,
    Profile,
}

impl Part {
    fn facts(self) -> &'static [Fact] {
        match self {
            Self::Program => &[Fact::Program],
            Self::Folder | Self::Path => &[Fact::Directory],
            Self::Title => &[Fact::Title],
            Self::Number => &[Fact::Number],
            Self::User | Self::UserAt => &[Fact::User],
            Self::Machine => &[Fact::Machine],
            Self::MachineAndPort => &[Fact::Machine, Fact::Port],
            Self::Command => &[Fact::Command],
            Self::Prompt => &[Fact::Superuser],
            Self::Profile => &[Fact::Profile],
            Self::Percent => &[],
        }
    }
}

/// What is known of a tab. What is not known, or is not used by the format, is left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Known<'a> {
    /// The name of the program in front.
    pub program: Option<&'a str>,
    /// The whole path of the current folder.
    pub directory: Option<&'a str>,
    /// The home folder on the machine that the folder is on, shown as `~`.
    pub home: Option<&'a str>,
    /// The title that the program gave itself.
    pub title: Option<&'a str>,
    /// The tab's place in the bar, as the keys count.
    pub number: Option<usize>,
    /// On another machine only if it was given or reported.
    pub user: Option<&'a str>,
    /// The whole name of the machine the person works on, this one or another.
    pub machine: Option<&'a str>,
    /// The port of another machine.
    pub port: Option<u16>,
    /// What was asked to run on another machine.
    pub command: Option<&'a str>,
    /// Whether the program in front may do everything.
    pub superuser: Option<bool>,
    pub profile: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    Text(String),
    Part(Part),
    /// Always holds a part.
    Group { open: char, items: Vec<Item>, close: char },
}

/// How a title is put together, as a person wrote it. An empty one stands for none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Format {
    /// Never two texts side by side.
    items: Vec<Item>,
    /// A bit for each [`Fact`].
    needs: u16,
    /// What stands after a `%` and means nothing, once each.
    unknown: Vec<char>,
    /// As it was typed, as far as it was read.
    text: String,
}

impl Format {
    /// Reads a format. Every text is one: a letter that is unknown stands as it was typed.
    pub fn read(text: &str) -> Self {
        let (mut needs, mut unknown) = (0, Vec::new());
        // The row that is being read, after those around it, each with the bracket it began with.
        let mut open: Vec<(char, Vec<Item>)> = Vec::new();
        let mut row = Vec::new();
        let text: String = text.chars().filter_map(shown).take(MAX_FORMAT).collect();
        let mut signs = text.chars();
        while let Some(sign) = signs.next() {
            if sign == '%' {
                let Some(letter) = signs.next() else {
                    add(&mut row, Item::Text("%".into()));
                    break;
                };
                match LETTERS.iter().find(|l| l.sign == letter).map(|l| l.part) {
                    Some(Part::Percent) => add(&mut row, Item::Text("%".into())),
                    Some(part) => {
                        part.facts().iter().for_each(|f| needs |= 1 << *f as u16);
                        row.push(Item::Part(part));
                    }
                    None => {
                        add(&mut row, Item::Text(format!("%{letter}")));
                        // In `100% sure` the sign is meant as it stands.
                        if is_seen(letter) && !unknown.contains(&letter) {
                            unknown.push(letter);
                        }
                    }
                }
                continue;
            }
            let begins = BRACKETS.iter().find(|(_, close)| *close == sign).and_then(|(begin, _)| open.iter().rposition(|(o, _)| o == begin));
            if let Some(at) = begins {
                // Those that began later and did not end are no brackets.
                while open.len() > at + 1 {
                    row = unpaired(&mut open, row);
                }
                let Some((begin, around)) = open.pop() else { continue };
                let items = std::mem::replace(&mut row, around);
                if items.iter().all(|i| matches!(i, Item::Text(_))) {
                    add(&mut row, Item::Text(begin.into()));
                    items.into_iter().for_each(|i| add(&mut row, i));
                    add(&mut row, Item::Text(sign.into()));
                } else {
                    row.push(Item::Group { open: begin, items, close: sign });
                }
            } else if BRACKETS.iter().any(|(begin, _)| *begin == sign) {
                open.push((sign, std::mem::take(&mut row)));
            } else {
                add(&mut row, Item::Text(sign.into()));
            }
        }
        while !open.is_empty() {
            row = unpaired(&mut open, row);
        }
        Self { items: row, needs, unknown, text }
    }

    /// What was typed, to be kept and to be typed on.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The letters that mean nothing, in the order in which they were typed, so that whoever types
    /// one can be told. They stand in the title with their `%`.
    pub fn unknown(&self) -> &[char] {
        &self.unknown
    }

    /// Whether nothing was written, so that tabs are called as without a format.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether the title hangs on this. What it does not hang on need not be found out, and need
    /// not be asked about when it changes.
    pub fn needs(&self, fact: Fact) -> bool {
        self.needs & 1 << fact as u16 != 0
    }

    /// The title, or nothing if there is nothing to show. The rule is at the top of this module.
    pub fn fill(&self, known: &Known) -> Option<String> {
        let mut out = String::new();
        if let [Item::Text(text)] = &self.items[..] {
            out.push_str(text);
        } else {
            write(&self.items, known, &mut out);
        }
        let mut title: Vec<char> = out.trim().chars().collect();
        cut(&mut title, MAX_TITLE);
        title.iter().any(|c| is_seen(*c)).then(|| title.into_iter().collect())
    }
}

/// The formats of one tab or of the settings, one for each form. Either can be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Formats {
    pub local: Format,
    pub remote: Format,
}

impl Formats {
    pub fn is_empty(&self) -> bool {
        self.local.is_empty() && self.remote.is_empty()
    }

    pub fn of(&self, form: Form) -> &Format {
        match form {
            Form::Local => &self.local,
            Form::Remote => &self.remote,
        }
    }

    /// The format that a tab with these is called by, where `usual` are those of the settings.
    /// Each form goes by itself, the tab's own first. Without one for other machines the one for
    /// this machine is used there too.
    pub fn chosen<'a>(&'a self, usual: &'a Self, form: Form) -> Option<&'a Format> {
        let forms = if form == Form::Remote { BOTH } else { LOCAL };
        forms.iter().rev().flat_map(|form| [self.of(*form), usual.of(*form)]).find(|f| !f.is_empty())
    }
}

/// Puts something at the end of a row, a text into the one that is there.
fn add(row: &mut Vec<Item>, item: Item) {
    match (row.last_mut(), item) {
        (Some(Item::Text(before)), Item::Text(text)) => before.push_str(&text),
        (_, item) => row.push(item),
    }
}

/// Makes the last bracket that began a text, with the row after it in the row around it.
fn unpaired(open: &mut Vec<(char, Vec<Item>)>, row: Vec<Item>) -> Vec<Item> {
    let Some((begin, mut around)) = open.pop() else { return row };
    add(&mut around, Item::Text(begin.into()));
    row.into_iter().for_each(|i| add(&mut around, i));
    around
}

/// Writes a row that has parts, and says whether anything in it stands. If not, nothing is written.
fn write(items: &[Item], known: &Known, out: &mut String) -> bool {
    let mut stands = false;
    let mut before = "";
    for (n, item) in items.iter().enumerate() {
        if let Item::Text(text) = item {
            // Whatever is dropped, the beginning is not.
            if stands || n == 0 {
                before = text;
            }
            continue;
        }
        let start = out.len();
        out.push_str(before);
        let is_there = match item {
            Item::Text(_) => false,
            Item::Part(part) => {
                let value = value(*part, known);
                out.push_str(&value);
                !value.is_empty()
            }
            Item::Group { open, items, close } => {
                out.push(*open);
                let any = write(items, known, out);
                out.push(*close);
                any
            }
        };
        if is_there {
            (stands, before) = (true, "");
        } else {
            out.truncate(start);
        }
    }
    if let Some(Item::Text(text)) = items.last().filter(|_| stands) {
        out.push_str(text);
    }
    stands
}

/// What stands for a part, or nothing.
fn value(part: Part, known: &Known) -> String {
    let text = |text: Option<&str>| text.map(clean).unwrap_or_default();
    match part {
        Part::Program => text(known.program),
        Part::Folder => known.directory.map(|d| clean(last(&under_home(d, known.home), separates(d)))).unwrap_or_default(),
        Part::Path => known.directory.map(|d| clean_end(&under_home(d, known.home))).unwrap_or_default(),
        Part::Title => text(known.title),
        Part::Number => known.number.map(|n| n.to_string()).unwrap_or_default(),
        Part::User => text(known.user),
        Part::UserAt => Some(text(known.user)).filter(|u| !u.is_empty()).map(|u| u + "@").unwrap_or_default(),
        Part::Machine => clean(known.machine.map(short).unwrap_or_default()),
        Part::MachineAndPort => {
            let machine = text(known.machine);
            match known.port.filter(|p| *p != 22 && !machine.is_empty()) {
                // The port would read as the end of the address.
                Some(port) if machine.contains(':') => format!("[{machine}]:{port}"),
                Some(port) => format!("{machine}:{port}"),
                None => machine,
            }
        }
        Part::Command => text(known.command),
        Part::Prompt => known.superuser.map(|s| if s { "#" } else { "$" }).unwrap_or_default().into(),
        Part::Profile => text(known.profile),
        Part::Percent => "%".into(),
    }
}

/// Whether a path is one of Windows. Elsewhere a backslash can be a letter in a name.
fn is_of_windows(path: &str) -> bool {
    path.starts_with(r"\\") || path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic()
}

fn separates(path: &str) -> fn(char) -> bool {
    if is_of_windows(path) { |c| c == '/' || c == '\\' } else { |c| c == '/' }
}

/// A path without a separator at its end, with `~` for the home folder.
fn under_home<'a>(path: &'a str, home: Option<&str>) -> Cow<'a, str> {
    let separates = separates(path);
    let trimmed = path.trim_end_matches(separates);
    // The root is nothing but a separator, and a drive needs its own.
    if trimmed.is_empty() || is_of_windows(path) && trimmed.len() == 2 {
        return path.into();
    }
    let home = home.map(|h| h.trim_end_matches(separates)).filter(|h| !h.is_empty());
    let rest = home.and_then(|home| {
        let (begins, rest) = trimmed.split_at_checked(home.len())?;
        let same = if is_of_windows(path) { begins.eq_ignore_ascii_case(home) } else { begins == home };
        // `/home/anna` is not in `/home/ann`.
        (same && (rest.is_empty() || rest.starts_with(separates))).then_some(rest)
    });
    rest.map_or(trimmed.into(), |rest| format!("~{rest}").into())
}

/// The last part of a path, or all of it if it is a root. What separates its parts is told, as
/// `~\work` does not say that it is of Windows.
fn last(path: &str, separates: fn(char) -> bool) -> &str {
    path.rsplit(separates).next().filter(|l| !l.is_empty()).unwrap_or(path)
}

/// The first part of a machine's name. The parts of an address say nothing by themselves.
fn short(machine: &str) -> &str {
    let is_address = machine.contains(':') || machine.parse::<Ipv4Addr>().is_ok();
    machine.split('.').next().filter(|s| !is_address && !s.is_empty()).unwrap_or(machine)
}

/// A character as a title shows it. Line ends and tabs keep words apart. Other control characters
/// go, and so do the marks that turn the direction of the text or are not seen: with them
/// `cod\u{202e}fdp.exe` looks like `codexe.pdf`. What joins emoji and letters stays.
fn shown(c: char) -> Option<char> {
    match c {
        '\t' | '\n' | '\r' | '\u{2028}' | '\u{2029}' => Some(' '),
        '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' => None,
        c => Some(c).filter(|c| !c.is_control()),
    }
}

/// Whether a character that [`shown`] lets through is seen by itself.
fn is_seen(c: char) -> bool {
    !c.is_whitespace() && !joins(c) && !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{2800}' | '\u{e0000}'..='\u{e001f}')
}

/// Whether a character belongs to the one before it.
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{200c}' | '\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
}

/// Cuts a text that is too long before a character that does not belong to the one before it.
fn cut(text: &mut Vec<char>, most: usize) {
    if text.len() > most {
        let end = (1..most).rev().find(|at| !joins(text[*at]) && text[*at - 1] != '\u{200d}');
        // Marks upon marks are no writing, and can be cut anywhere.
        text.truncate(end.unwrap_or(most - 1));
        text.push(CUT);
    }
}

/// What is put into a title of a text that came from elsewhere, or nothing if none of it is seen.
fn clean(text: &str) -> String {
    let mut out: Vec<char> = text.chars().filter_map(shown).skip_while(|c| c.is_whitespace()).take(MAX_PART + 1).collect();
    cut(&mut out, MAX_PART);
    finished(out)
}

/// The same for a path, of which the end tells more.
fn clean_end(text: &str) -> String {
    let mut out: Vec<char> = text.chars().rev().filter_map(shown).skip_while(|c| c.is_whitespace()).take(MAX_PART + 1).collect();
    if out.len() > MAX_PART {
        out.truncate(MAX_PART - 1);
        while out.last().is_some_and(|c| joins(*c)) {
            out.pop();
        }
        out.push(CUT);
    }
    out.reverse();
    finished(out)
}

fn finished(text: Vec<char>) -> String {
    let is_seen = text.iter().any(|c| *c != CUT && is_seen(*c));
    let text: String = text.into_iter().collect();
    if is_seen { text.trim().into() } else { String::new() }
}

/// The options of ssh that take a value, in the same word or in the next one. From the call of
/// `getopt` in `ssh.c` of OpenSSH: `1246ACGKMNTVXYZafgknqstvxy` stand alone, and
/// `B:D:E:F:I:J:L:O:P:Q:R:S:W:b:c:e:i:l:m:o:p:w:` do not. Without the list the value of an option
/// would be taken for the machine.
const WITH_VALUE: &str = "BDEFIJLOPQRSWbceilmopw";

/// Where an ssh goes, by its command line alone. Its settings are not read, so a short name for a
/// machine stays as it was typed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Ssh {
    pub user: Option<String>,
    pub machine: Option<String>,
    pub port: Option<u16>,
    /// Can hold secrets, so it is shown only where a person asks for it.
    pub command: Option<String>,
}

/// Says of the command only how long it is.
impl std::fmt::Debug for Ssh {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        let command = self.command.as_ref().map_or(0, String::len);
        write!(out, "{:?}@{:?}:{:?} with {command} bytes of command", self.user, self.machine, self.port)
    }
}

impl Ssh {
    /// Reads the arguments, without the name of the program before them, in the way of `main` in
    /// OpenSSH's `ssh.c`: options can stand before the machine and after it, the first user and
    /// the first port count, and the rest is the command.
    pub fn read<S: AsRef<str>>(arguments: &[S]) -> Self {
        let mut ssh = Self::default();
        let mut words = arguments.iter().map(AsRef::as_ref).peekable();
        loop {
            let mut ended = false;
            while let Some(word) = words.next_if(|w| w.len() > 1 && w.starts_with('-')) {
                if word == "--" {
                    ended = true;
                    break;
                }
                // Several can stand in one word, of which the last may have a value.
                if let Some((at, letter)) = word.char_indices().skip(1).find(|(_, c)| WITH_VALUE.contains(*c)) {
                    let rest = &word[at + letter.len_utf8()..];
                    let value = if rest.is_empty() { words.next().unwrap_or_default() } else { rest };
                    ssh.take(letter, value);
                }
            }
            if ssh.machine.is_some() {
                break;
            }
            let Some(target) = words.next() else { return ssh };
            ssh.go_to(target);
            if ended {
                break;
            }
        }
        // No more than a title could show, however long it is.
        let command: String = words.flat_map(|w| [" ", w]).flat_map(str::chars).skip(1).take(MAX_PART * 2).collect();
        ssh.command = Some(command).filter(|c| !c.is_empty());
        ssh
    }

    fn take(&mut self, letter: char, value: &str) {
        match letter {
            'l' => self.take_user(value),
            'p' => self.port = self.port.or(port(value)),
            'o' => {
                // A line of its settings: `User ann`, `User=ann` and `user = "ann"` are the same.
                let line = value.trim();
                let (key, rest) = line.split_at(line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len()));
                let rest = rest.trim_start();
                let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
                let value = match rest.strip_prefix('"') {
                    Some(quoted) => quoted.split('"').next(),
                    None => rest.split_whitespace().next(),
                };
                match value {
                    Some(user) if key.eq_ignore_ascii_case("user") => self.take_user(user),
                    Some(value) if key.eq_ignore_ascii_case("port") => self.port = self.port.or(port(value)),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn take_user(&mut self, user: &str) {
        if self.user.is_none() && !user.is_empty() {
            self.user = Some(user.into());
        }
    }

    /// Takes `machine`, `user@machine` or `ssh://user@machine:port`.
    fn go_to(&mut self, target: &str) {
        let machine = if let Some(address) = target.strip_prefix("ssh://") {
            let (user, rest) = address.split_once('@').map_or((None, address), |(user, rest)| (Some(user), rest));
            // What follows a colon in an address is a password by custom, and must not be shown.
            if let Some(user) = user.and_then(|u| u.split([';', ':']).next()) {
                self.take_user(&decoded(user));
            }
            let end = if rest.starts_with('[') { rest.find(']').map_or(rest.len(), |at| at + 1) } else { rest.find([':', '/']).unwrap_or(rest.len()) };
            let (machine, rest) = rest.split_at(end);
            if let Some(number) = rest.strip_prefix(':').and_then(|r| r.split('/').next()) {
                self.port = self.port.or(port(number));
            }
            machine
        } else {
            // A user can have an `@` in the name, a machine cannot.
            let (user, machine) = target.rsplit_once('@').unwrap_or(("", target));
            self.take_user(user);
            machine
        };
        // The brackets only keep an address apart from its port.
        let bare = machine.strip_prefix('[').and_then(|m| m.strip_suffix(']')).unwrap_or(machine);
        self.machine = Some(bare.into());
    }
}

fn port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|p| *p != 0)
}

/// A user's name out of an address, where `%40` stands for an `@`.
fn decoded(text: &str) -> String {
    let mut out = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let code = after.get(..2).filter(|c| *first == b'%' && c.iter().all(u8::is_ascii_hexdigit));
        let code = code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok());
        out.push(code.unwrap_or(*first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&out).into_owned()
}
