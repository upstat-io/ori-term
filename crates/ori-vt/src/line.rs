//! What a row may have beside its letters. It needs nothing else of the terminal, so that cells,
//! blocks and the order of text can all build on it.

use std::sync::Arc;

/// What a shell reported about a row through OSC 133.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    Prompt,
    Input,
    Output,
    /// Somebody wants to come back to it.
    Place,
    /// The prompt for a further line of the same command.
    Further,
}

/// What is known of a row, on the screen and in the scrollback alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts {
    /// The line continues on the next row.
    pub wrapped: bool,
    pub mark: Mark,
    /// On a prompt row, the exit status of the command entered there.
    pub exit: Option<i32>,
    /// On the first row of a line with a prompt, how many cells into the line the
    /// person's own text begins.
    pub typed: Option<u16>,
    /// Where the output of a command begins, whether whoever looks wants it put away.
    pub folded: bool,
    pub(crate) tall: Stature,
    /// On the first row of a line, which way that runs.
    pub path: Path,
}

// Every line of the scrollback has them.
const _: () = assert!(size_of::<Facts>() == 20);

/// What makes a row more than a line of ordinary letters. Its line ends with it then, and is
/// not wrapped anew. One thing at a time, so whatever comes later counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Stature {
    #[default]
    Plain,
    /// It may hold a part of a block that is more than one row high.
    Blocks,
    /// All its letters are large.
    Wide,
    Upper,
    Lower,
}

/// How large the letters of a row are. All but ordinary ones take two columns each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LineSize {
    #[default]
    Ordinary,
    /// Twice as wide.
    Wide,
    /// The upper half of letters twice as wide and high, and the lower one.
    Upper,
    Lower,
}

impl LineSize {
    /// How many letters fit into a row of so many cells. The cells after them are kept, but
    /// neither shown nor reached.
    pub fn columns(self, all: usize) -> usize {
        if self == Self::Ordinary { all } else { (all / 2).max(1) }
    }
}

impl Facts {
    /// How large the letters are.
    pub fn size(&self) -> LineSize {
        match self.tall {
            Stature::Plain | Stature::Blocks => LineSize::Ordinary,
            Stature::Wide => LineSize::Wide,
            Stature::Upper => LineSize::Upper,
            Stature::Lower => LineSize::Lower,
        }
    }
}

/// Which way a paragraph runs, and who puts it in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Path {
    /// From right to left.
    pub leftwards: bool,
    /// The program has put its text in order itself.
    pub explicit: bool,
    /// It goes by the first letter that has a direction, and by `leftwards` without one.
    pub guessed: bool,
    /// Frame lines are mirrored where the text runs from right to left.
    pub mirrored: bool,
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Hyperlink {
    /// Cells sharing an id highlight together even when not adjacent.
    pub id: String,
    pub uri: String,
}

/// Where text stands that is smaller than its block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    End,
    Middle,
}

impl Align {
    /// What of the room that is left goes before it.
    pub fn before(self, room: i32) -> i32 {
        match self {
            Self::Start => 0,
            Self::End => room,
            Self::Middle => room / 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub text: Box<str>,
    /// How many times as large as other text, and so how many rows high.
    pub scale: u8,
    /// Its width in cells of that size.
    pub width: u8,
    /// How much of that size the letters have, unless it is all.
    pub part: Option<(u8, u8)>,
    pub down: Align,
    pub across: Align,
}

impl Block {
    pub fn columns(&self) -> usize {
        self.scale as usize * self.width as usize
    }

    pub fn rows(&self) -> usize {
        self.scale as usize
    }
}

/// One cell of a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bit {
    pub block: Arc<Block>,
    pub column: u8,
    pub row: u8,
}

impl Bit {
    /// Whether both can belong to one block, that many columns and rows apart.
    pub(crate) fn joins(&self, other: &Self, columns: isize, rows: isize) -> bool {
        self.column as isize + columns == other.column as isize && self.row as isize + rows == other.row as isize && (Arc::ptr_eq(&self.block, &other.block) || self.block == other.block)
    }

    /// What draws this cell and those after it in its row, so many in all.
    pub fn describe(&self, columns: usize) -> String {
        let Block { text, scale, width, part, down, across } = &*self.block;
        let (n, d) = part.unwrap_or((0, 0));
        format!("\x1b]66;s={scale}:w={width}:n={n}:d={d}:v={}:h={}:x={}:y={}:c={columns}:r=1;{text}\x07", *down as u8, *across as u8, self.column, self.row)
    }
}
