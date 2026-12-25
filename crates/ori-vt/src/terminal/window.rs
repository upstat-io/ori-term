//! What a program asks of the window it is in, and asks about it (XTWINOPS).

pub(super) use super::titles::TITLES;
use super::{Event, Machine};
use crate::grid::Size;
use crate::parser::Params;

/// What a program wants of the window. The owner does it or not: a window that moves or comes
/// to the front by itself is a surprise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Cells(Size),
    /// Width and height of the text in pixels.
    Pixels(u32, u32),
    /// Where its left and upper edges are on the screen, in pixels.
    Place(i32, i32),
    Iconified(bool),
    /// In front of all others, or behind them.
    Raised(bool),
    Maximized { across: bool, down: bool },
    /// The other of the two if it is none.
    FullScreen(Option<bool>),
}

/// What the owner tells of the window, for programs that ask. A part that it does not know is
/// not answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Window {
    pub iconified: bool,
    /// Left and upper edge of the window on the screen, and of the text in it.
    pub places: Option<[(i32, i32); 2]>,
    /// Width and height with the frame, in pixels.
    pub outside: Option<(u32, u32)>,
    pub screen: Option<(u32, u32)>,
}

impl Machine {
    pub(super) fn window_operation(&mut self, p: &Params) {
        let size = self.size();
        let (width, height) = (u32::from(self.cell.0), u32::from(self.cell.1));
        let inside = (size.columns as u32 * width, size.rows as u32 * height);
        let screen = self.window.screen;
        // A number that is missing keeps what is, and 0 is all that there is room for.
        let wanted = |at: usize, now: u32, most: Option<u32>| match p.groups().nth(at).and_then(|g| g[0]) {
            None => now,
            Some(0) => most.unwrap_or(now),
            Some(n) => u32::from(n),
        };
        let in_cells = |at: usize, now: usize, most: Option<u32>| wanted(at, now as u32, most) as usize;
        let columns = screen.map(|s| s.0 / width.max(1));
        let rows = screen.map(|s| s.1 / height.max(1));
        let wish = match (p.get(0, 0), p.get(1, 0)) {
            (by @ (1 | 2), _) => Wish::Iconified(by == 2),
            (3, _) => Wish::Place(p.get(1, 0).into(), p.get(2, 0).into()),
            (4, _) => Wish::Pixels(wanted(2, inside.0, screen.map(|s| s.0)), wanted(1, inside.1, screen.map(|s| s.1))),
            (by @ (5 | 6), _) => Wish::Raised(by == 5),
            (8, _) => Wish::Cells(Size { rows: in_cells(1, size.rows, rows), columns: in_cells(2, size.columns, columns) }),
            (9, how @ 0..=3) => Wish::Maximized { across: how & 1 != 0, down: matches!(how, 1 | 2) },
            (10, how @ 0..=2) => Wish::FullScreen((how < 2).then_some(how == 1)),
            (rows @ 24.., _) => Wish::Cells(Size { rows: rows.into(), ..size }),
            (question, which) => return self.window_question(question, which, p),
        };
        self.events.push(Event::Wish(wish));
    }

    /// The title is never told: a program could set one that the shell takes for a command.
    fn window_question(&mut self, question: u16, which: u16, p: &Params) {
        let size = self.size();
        let (width, height) = (u32::from(self.cell.0), u32::from(self.cell.1));
        let Window { iconified, places, outside, screen } = self.window;
        let inside = (size.columns as u32 * width, size.rows as u32 * height);
        let answer = match question {
            11 => Some(format!("{}", 1 + u8::from(iconified))),
            13 => places.map(|p| p[usize::from(which == 2)]).map(|(x, y)| format!("3;{x};{y}")),
            14 => Some(outside.filter(|_| which == 2).unwrap_or(inside)).map(|(width, height)| format!("4;{height};{width}")),
            15 => screen.map(|(width, height)| format!("5;{height};{width}")),
            16 => Some(format!("6;{height};{width}")),
            18 => Some(format!("8;{};{}", size.rows, size.columns)),
            19 => screen.filter(|_| width > 0 && height > 0).map(|s| format!("9;{};{}", s.1 / height, s.0 / width)),
            22 | 23 if which <= 2 => {
                self.keep_title(question == 22, which, p.get(2, 0).into());
                None
            }
            _ => None,
        };
        if let Some(answer) = answer {
            self.reply(format!("\x1b[{answer}t"));
        }
    }
}
