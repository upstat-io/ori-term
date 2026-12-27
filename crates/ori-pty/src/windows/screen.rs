//! What the console of another process shows, read by a process that is there for nothing else.
//!
//! Whoever wants to read a console has to belong to it. If it closes at that moment, the system
//! ends all that belong to it, so whoever owns the shells must never be one of them.
//!
//! What is read is put in order with what the console prints by names that it is given for a
//! moment: a new name stands in the output just where it was given. If nothing stands between two
//! of them, the screen that was read in between is that of this very place.

use super::console::{Process, somebody_in};
use super::{Terminal, last};
use anyhow::{Context, Result, bail};
use portable_pty::ChildKiller;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
use std::process::Child;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{
    AttachConsole, CHAR_INFO, CONSOLE_CURSOR_INFO, CONSOLE_SCREEN_BUFFER_INFO, COORD, CTRL_BREAK_EVENT, CTRL_C_EVENT, GetConsoleCursorInfo, GetConsoleScreenBufferInfo, GetConsoleTitleW,
    ReadConsoleOutputW, SMALL_RECT, SetConsoleCtrlHandler, SetConsoleTitleW,
};

/// Stands before all that is told, as whoever runs this may have printed something before. The
/// number is that of the form, since another version of this program may be the one that is asked.
const BEGINS: &[u8] = b"\x01ori-screen 1\n";
/// How much may stand before that.
const BEFORE: usize = 4096;
/// More than any screen comes to.
const MOST: usize = 16 << 20;

/// How often a screen is read while its programs go on printing in between. If they always do,
/// what they print is there without this.
pub const ROUNDS: u32 = 5;

/// A screen as it was at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub rows: u16,
    pub columns: u16,
    /// Where the cursor is, from 0.
    pub row: u16,
    pub column: u16,
    pub visible: bool,
    /// Draws each row at its place.
    pub drawn: Vec<u8>,
}

impl Picture {
    fn tell(&self, to: &mut impl Write) -> std::io::Result<()> {
        let numbers = [self.rows, self.columns, self.row, self.column, self.visible.into()];
        numbers.iter().try_for_each(|n| to.write_all(&n.to_le_bytes()))?;
        tell(&self.drawn, to)
    }

    pub fn hear(from: &mut impl Read) -> std::io::Result<Self> {
        let mut numbers = [0; 5];
        for number in &mut numbers {
            let mut two = [0; 2];
            from.read_exact(&mut two)?;
            *number = u16::from_le_bytes(two);
        }
        let [rows, columns, row, column, visible] = numbers;
        Ok(Self { rows, columns, row, column, visible: visible != 0, drawn: hear(from)? })
    }
}

fn tell(bytes: &[u8], to: &mut impl Write) -> std::io::Result<()> {
    to.write_all(&(bytes.len() as u32).to_le_bytes())?;
    to.write_all(bytes)?;
    to.flush()
}

fn hear(from: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MOST {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The name that the console has before a round, and the one after it.
pub fn names(mark: &str, round: u32) -> [String; 2] {
    [format!("{mark}-{round}a"), format!("{mark}-{round}b")]
}

/// How a name stands in what the console prints.
pub fn printed(name: &str) -> Vec<u8> {
    format!("\x1b]0;{name}\x1b\\").into_bytes()
}

/// What the process that reads is asked for. None if nothing runs in this console any more, or if
/// it is one that draws its screen again itself.
pub fn asked(terminal: &Terminal, mark: &str) -> Option<String> {
    let console = terminal.console.as_ref().filter(|_| !terminal.redraws)?;
    Some(format!("{}:{mark}", somebody_in(console)?))
}

/// Waits for the first word of that process, and gives the name that the console had.
pub fn greeted(from: &mut impl Read) -> Result<String> {
    let mut said = Vec::new();
    while !said.ends_with(BEGINS) {
        let mut one = [0];
        from.read_exact(&mut one)?;
        said.push(one[0]);
        if said.len() > BEFORE {
            bail!("it says something else");
        }
    }
    Ok(String::from_utf8(hear(from)?)?)
}

/// Sees to it that a process is gone after so many milliseconds. A thread waits for its end.
pub fn ends_within(child: &Child, most: u32) -> std::io::Result<()> {
    let mut process = Process::of(child.as_handle().try_clone_to_owned()?);
    std::thread::Builder::new().name("look-end".into()).stack_size(64 << 10).spawn(move || {
        if !matches!(process.ended(most), Ok(Some(_))) {
            let _ = process.kill();
        }
    })?;
    Ok(())
}

/// What is pressed in the console is meant for its programs, and all that belong to it hear of it.
unsafe extern "system" fn is_not_meant(what: u32) -> i32 {
    (what == CTRL_C_EVENT || what == CTRL_BREAK_EVENT).into()
}

/// The part of the process that reads. After each screen it waits for a word to give the second
/// name, and for another that says whether that was the last. If nobody is there to say it, it is.
pub fn read(asked: &str) -> Result<()> {
    let (program, mark) = asked.split_once(':').context("nothing was asked for")?;
    // Before there is a console, which may change what these are.
    let mut to = File::from(std::io::stdout().as_handle().try_clone_to_owned()?);
    let mut from = File::from(std::io::stdin().as_handle().try_clone_to_owned()?);
    // Before, or a key could end this as soon as it belongs to the console, and after, as the
    // system may begin anew with who hears of keys.
    // SAFETY: it is a function, which is there for as long as this process.
    let ignore = || if unsafe { SetConsoleCtrlHandler(Some(is_not_meant), 1) } == 0 { Err(last()) } else { Ok(()) };
    ignore()?;
    // SAFETY: no pointers are passed.
    if unsafe { AttachConsole(program.parse()?) } == 0 {
        return Err(last()).context("the console");
    }
    ignore()?;
    let title = title();
    to.write_all(BEGINS)?;
    tell(title.as_bytes(), &mut to)?;
    let done = rounds(mark, &mut to, &mut from);
    name(&title)?;
    done
}

fn rounds(mark: &str, to: &mut File, from: &mut File) -> Result<()> {
    let mut word = [0];
    for round in 0..ROUNDS {
        let [first, second] = names(mark, round);
        name(&first)?;
        picture()?.tell(to)?;
        from.read_exact(&mut word)?;
        name(&second)?;
        from.read_exact(&mut word)?;
        if word != [0] {
            break;
        }
    }
    Ok(())
}

fn title() -> String {
    let mut title = vec![0_u16; 32 << 10];
    // SAFETY: there is room for as many letters as it is told.
    let length = unsafe { GetConsoleTitleW(title.as_mut_ptr(), title.len() as u32) };
    let title = String::from_utf16_lossy(&title[..(length as usize).min(title.len())]);
    // The console would print others in their place, and the name would not be known again.
    title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn name(title: &str) -> std::io::Result<()> {
    let title = super::wide(title);
    // SAFETY: it ends with a zero.
    if unsafe { SetConsoleTitleW(title.as_ptr()) } == 0 { Err(last()) } else { Ok(()) }
}

fn picture() -> Result<Picture> {
    // The one that shows, which can be another each time.
    let screen: OwnedHandle = File::options().read(true).write(true).open("CONOUT$")?.into();
    let screen: HANDLE = screen.as_raw_handle();
    let (mut info, mut cursor) = (CONSOLE_SCREEN_BUFFER_INFO::default(), CONSOLE_CURSOR_INFO::default());
    // SAFETY: the screen is open, and both are written to where it says.
    if unsafe { GetConsoleScreenBufferInfo(screen, &mut info) == 0 || GetConsoleCursorInfo(screen, &mut cursor) == 0 } {
        return Err(last().into());
    }
    let (columns, rows) = (info.dwSize.X.max(1), info.dwSize.Y.max(1));
    let mut cells = vec![CHAR_INFO::default(); columns as usize * rows as usize];
    let whole = SMALL_RECT { Left: 0, Top: 0, Right: columns - 1, Bottom: rows - 1 };
    let mut was = whole;
    // SAFETY: there is room for as many cells as it is told.
    if unsafe { ReadConsoleOutputW(screen, cells.as_mut_ptr(), info.dwSize, COORD { X: 0, Y: 0 }, &mut was) } == 0 {
        return Err(last().into());
    }
    if (was.Right, was.Bottom) != (whole.Right, whole.Bottom) {
        bail!("the screen changed its size");
    }
    let at = info.dwCursorPosition;
    Ok(Picture { rows: rows as u16, columns: columns as u16, row: at.Y.max(0) as u16, column: at.X.max(0) as u16, visible: cursor.bVisible != 0, drawn: drawn(&cells, columns as usize).into_bytes() })
}

const LEADS: u16 = 0x100;
const TRAILS: u16 = 0x200;
/// The bits of a look, without those that say which half of a letter it is.
const LOOK: u16 = 0xc0ff;
/// The usual colors, for which a person may have others.
const USUAL: u16 = 7;

/// The rows as a terminal draws them. For a letter of more than one unit, as most emoji are, the
/// console gives the sign of an unknown one, by each way there is to read it.
fn drawn(cells: &[CHAR_INFO], columns: usize) -> String {
    // SAFETY: all that a cell can hold is a unit of text.
    let unit = |cell: &CHAR_INFO| unsafe { cell.Char.UnicodeChar };
    let mut out = String::new();
    for (row, line) in cells.chunks(columns).enumerate() {
        let _ = write!(out, "\x1b[{};1H\x1b[m\x1b[K", row + 1);
        let end = line.iter().rposition(|c| !matches!(unit(c), 0 | 0x20) || c.Attributes & LOOK != USUAL).map_or(0, |n| n + 1);
        let mut now = USUAL;
        for (column, cell) in line[..end].iter().enumerate() {
            let look = cell.Attributes & LOOK;
            let trails = cell.Attributes & TRAILS != 0;
            if trails && column > 0 {
                continue;
            }
            if look != now {
                out.push_str(&sgr(look));
                now = look;
            }
            let wide = cell.Attributes & LEADS != 0 && column + 1 < columns;
            let letter = match char::from_u32(unit(cell).into()) {
                Some(c) if c.is_control() || trails => ' ',
                c => c.unwrap_or(char::REPLACEMENT_CHARACTER),
            };
            out.push(letter);
            // The terminal may take it for wider or narrower than the console does.
            if !letter.is_ascii() || wide {
                let next = column + 1 + usize::from(wide);
                if next < columns {
                    let _ = write!(out, "\x1b[{}G", next + 1);
                }
            }
        }
    }
    out
}

fn sgr(look: u16) -> String {
    const BRIGHT: u16 = 8;
    // The console counts blue as the first and red as the third.
    let color = |c: u16| (c & 1) << 2 | c & 2 | (c & 4) >> 2;
    let (letters, ground) = (look & 15, look >> 4 & 15);
    let mut out = "\x1b[0".to_string();
    for (one, usual, begin, bright) in [(letters, USUAL, 30, 90), (ground, 0, 40, 100)] {
        if one != usual {
            let _ = write!(out, ";{}", color(one) + if one & BRIGHT != 0 { bright } else { begin });
        }
    }
    out.push_str(if look & 0x4000 != 0 { ";7" } else { "" });
    out.push_str(if look & 0x8000 != 0 { ";4" } else { "" });
    out + "m"
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Console::CHAR_INFO_0;

    fn cells(text: &[(&str, u16)]) -> Vec<CHAR_INFO> {
        let units = text.iter().flat_map(|(text, look)| text.encode_utf16().map(move |u| (u, *look)));
        units.map(|(u, look)| CHAR_INFO { Char: CHAR_INFO_0 { UnicodeChar: u }, Attributes: look }).collect()
    }

    #[test]
    fn rows_are_drawn_with_their_colors_and_wide_letters_whole() {
        let some = cells(&[("ab ", 7), ("c", 0x1c), ("  ", 7), ("日", 7 | LEADS), ("日", 7 | TRAILS), ("x", 7), ("\u{fffd}", 7 | LEADS), ("\u{fffd}", 7 | TRAILS), (" ", 7), ("\x1b", 7)]);
        assert_eq!(drawn(&some, 6), "\x1b[1;1H\x1b[m\x1b[Kab \x1b[0;91;44mc\x1b[2;1H\x1b[m\x1b[K日\x1b[3Gx\u{fffd}\x1b[6G\x1b[3;1H\x1b[m\x1b[K ");
    }

    #[test]
    fn a_picture_arrives_as_it_was_sent_and_a_broken_one_is_an_error() {
        let sent = Picture { rows: 24, columns: 80, row: 3, column: 5, visible: true, drawn: b"text".into() };
        let mut told = Vec::new();
        sent.tell(&mut told).unwrap();
        assert_eq!(Picture::hear(&mut &*told).unwrap(), sent);
        assert!(Picture::hear(&mut &told[..told.len() - 1]).is_err());
        let end = told.len() - 8;
        told[end..end + 4].fill(0xff);
        assert!(Picture::hear(&mut &*told).is_err(), "longer than any screen");
    }

    #[test]
    fn what_was_printed_before_the_first_word_is_passed_over_and_nothing_else_is_taken_for_it() {
        let mut said = b"running 1 test\n".to_vec();
        said.extend(BEGINS);
        tell(b"a name", &mut said).unwrap();
        assert_eq!(greeted(&mut &*said).unwrap(), "a name");
        assert!(greeted(&mut &b"ready\n"[..]).is_err() && greeted(&mut std::io::repeat(b'x')).is_err());
    }
}
