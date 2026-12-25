//! How tmux says where the panes of a window are.

use serde_json::Value;

/// Deeper or fuller than any screen can show, so that text made up to do harm does none.
const DEEPEST: usize = 40;
const MOST_PANES: usize = 500;
/// The largest size that tmux allows.
const LARGEST: u64 = 10_000;

/// Panes in rows and columns. Sizes are in cells; tmux keeps one more between neighbours.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Pane { pane: u64, columns: u16, rows: u16 },
    Split { across: bool, parts: Vec<Self> },
}

/// A pane that stands over the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Float {
    pub pane: u64,
    pub column: u16,
    pub row: u16,
    pub columns: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub root: Cell,
    pub floats: Vec<Float>,
    /// The pane that has all of the window for now.
    pub zoomed: Option<u64>,
    /// How many columns of each pane tmux keeps for its scrollbar.
    pub bar: u16,
}

impl Shape {
    /// The columns and rows of each pane. One that has all of the window for now is as large.
    pub fn sizes(&self) -> Vec<(u64, u16, u16)> {
        let mut all = Vec::new();
        self.root.add_sizes(&mut all);
        if let Some(pane) = all.iter_mut().find(|p| Some(p.0) == self.zoomed) {
            (pane.1, pane.2) = self.root.size();
        }
        all.iter_mut().for_each(|p| p.1 = p.1.saturating_sub(self.bar).max(1));
        all.extend(self.floats.iter().map(|f| (f.pane, f.columns, f.rows)));
        all
    }
}

impl Cell {
    fn add_sizes(&self, all: &mut Vec<(u64, u16, u16)>) {
        match self {
            Self::Pane { pane, columns, rows } => all.push((*pane, *columns, *rows)),
            Self::Split { parts, .. } => parts.iter().for_each(|p| p.add_sizes(all)),
        }
    }

    fn size(&self) -> (u16, u16) {
        match self {
            Self::Pane { columns, rows, .. } => (*columns, *rows),
            Self::Split { across, parts } => {
                let sizes = parts.iter().map(Self::size);
                let lines = (parts.len() as u16).saturating_sub(1);
                let (sum, most) = (|a: u16, b: u16| a.saturating_add(b), |a: u16, b: u16| a.max(b));
                let (columns, rows) = if *across { (sum as fn(u16, u16) -> u16, most as fn(u16, u16) -> u16) } else { (most as fn(u16, u16) -> u16, sum as fn(u16, u16) -> u16) };
                let (width, height) = sizes.fold((0, 0), |all, one| (columns(all.0, one.0), rows(all.1, one.1)));
                if *across { (width.saturating_add(lines), height) } else { (width, height.saturating_add(lines)) }
            }
        }
    }
}

/// On which edge of a window the titles of its panes take a row.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Titles {
    #[default]
    None,
    Top,
    Bottom,
}

impl Cell {
    pub fn panes(&self) -> Vec<u64> {
        match self {
            Self::Pane { pane, .. } => vec![*pane],
            Self::Split { parts, .. } => parts.iter().flat_map(Self::panes).collect(),
        }
    }

    /// Takes the row of the titles from the panes at that edge, as the layout counts it to them.
    fn less_titles(&mut self, titles: Titles) {
        match self {
            Self::Pane { rows, .. } => *rows = (*rows - 1).max(1),
            Self::Split { across: true, parts } => parts.iter_mut().for_each(|p| p.less_titles(titles)),
            Self::Split { parts, .. } => {
                let edge = if titles == Titles::Top { parts.first_mut() } else { parts.last_mut() };
                edge.into_iter().for_each(|p| p.less_titles(titles));
            }
        }
    }
}

impl Shape {
    /// `shown` is what can be seen of it. Gives nothing for text that makes no sense.
    pub fn read(whole: &str, shown: &str, titles: Titles) -> Option<Self> {
        let (mut root, floats) = either(whole)?;
        if titles != Titles::None {
            root.less_titles(titles);
        }
        let mut panes = root.panes();
        panes.extend(floats.iter().map(|f| f.pane));
        let all = panes.len();
        let seen = either(shown)?;
        panes.sort_unstable();
        panes.dedup();
        if panes.len() != all || all > MOST_PANES {
            return None;
        }
        let zoomed = match seen {
            (Cell::Pane { pane, .. }, over) if over.is_empty() && all > 1 => Some(pane).filter(|p| panes.contains(p)),
            _ => None,
        };
        Some(Self { root, floats, zoomed, bar: 0 })
    }

    pub fn panes(&self) -> Vec<u64> {
        let mut all = self.root.panes();
        all.extend(self.floats.iter().map(|f| f.pane));
        all
    }
}

fn either(text: &str) -> Option<(Cell, Vec<Float>)> {
    if !text.starts_with('{') {
        return Some((lines(text)?, Vec::new()));
    }
    let mut floats = Vec::new();
    // It bounds how deep it goes by itself.
    let value: Value = serde_json::from_str(text).ok()?;
    let root = value_of(value.get("L")?, &mut floats, 0)?;
    Some((root?, floats))
}

/// The newer form. Gives none for what stands over the others, which goes to a list of its own.
#[allow(clippy::option_option, reason = "text without sense is not the same as nothing in a row")]
fn value_of(value: &Value, floats: &mut Vec<Float>, deep: usize) -> Option<Option<Cell>> {
    let of = |name: &str, least: u64| value.get(name)?.as_u64().filter(|n| (least..=LARGEST).contains(n)).map(|n| n as u16);
    match value.get("t")?.as_str()? {
        "p" => {
            let pane = crate::notes::id(b'%', value.get("I")?.as_str()?.as_bytes())?;
            let (columns, rows) = (of("w", 1)?, of("h", 1)?);
            if value.get("z").is_none() {
                return Some(Some(Cell::Pane { pane, columns, rows }));
            }
            // One that hangs out to the left is brought in.
            floats.push(Float { pane, column: of("x", 0).unwrap_or(0), row: of("y", 0).unwrap_or(0), columns, rows });
            Some(None)
        }
        kind @ ("h" | "v") if deep < DEEPEST => {
            let mut parts = Vec::new();
            for part in value.get("c")?.as_array()? {
                parts.extend(value_of(part, floats, deep + 1)?);
            }
            Some(joined(kind == "h", parts))
        }
        _ => None,
    }
}

fn joined(across: bool, mut parts: Vec<Cell>) -> Option<Cell> {
    if parts.len() < 2 { parts.pop() } else { Some(Cell::Split { across, parts }) }
}

/// The older form: a checksum, then sizes and places, with rows in braces and columns in brackets.
fn lines(text: &str) -> Option<Cell> {
    let (sum, rest) = text.split_once(',')?;
    if u16::from_str_radix(sum, 16).ok()? != checksum(rest) {
        return None;
    }
    let mut rest = rest.as_bytes();
    let root = cell(&mut rest, 0)?;
    rest.is_empty().then_some(root)
}

pub(crate) fn checksum(text: &str) -> u16 {
    text.bytes().fold(0, |sum: u16, b| sum.rotate_right(1).wrapping_add(u16::from(b)))
}

fn number(rest: &mut &[u8]) -> Option<u64> {
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    let number = crate::notes::number(&rest[..digits])?;
    *rest = &rest[digits..];
    Some(number)
}

fn take(rest: &mut &[u8], wanted: u8) -> Option<()> {
    *rest = rest.strip_prefix(&[wanted])?;
    Some(())
}

fn cell(rest: &mut &[u8], deep: usize) -> Option<Cell> {
    let size = |n: u64| (1..=LARGEST).contains(&n).then_some(n as u16);
    let columns = size(number(rest)?)?;
    take(rest, b'x')?;
    let rows = size(number(rest)?)?;
    take(rest, b',')?;
    number(rest)?;
    take(rest, b',')?;
    number(rest)?;
    let (across, close) = match rest.first()? {
        b',' => {
            take(rest, b',')?;
            return Some(Cell::Pane { pane: number(rest)?, columns, rows });
        }
        b'{' => (true, b'}'),
        b'[' => (false, b']'),
        _ => return None,
    };
    if deep == DEEPEST {
        return None;
    }
    *rest = &rest[1..];
    let mut parts = vec![cell(rest, deep + 1)?];
    while take(rest, b',').is_some() {
        parts.push(cell(rest, deep + 1)?);
    }
    take(rest, close)?;
    joined(across, parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(pane: u64, columns: u16, rows: u16) -> Cell {
        Cell::Pane { pane, columns, rows }
    }

    fn summed(text: &str) -> String {
        format!("{:04x},{text}", checksum(text))
    }

    /// Both as tmux 3.8 wrote them for one window.
    const OLD: &str = "77dd,100x30,0,0{50x30,0,0,0,49x30,51,0[49x15,51,0,1,49x14,51,16,2]}";
    const NEW: &str = r#"{"V":2,"L":{"t":"h","w":100,"h":30,"x":0,"y":0,"c":[{"t":"p","w":50,"h":30,"x":0,"y":0,"l":1,"i":0,"I":"%0"},{"t":"v","w":49,"h":30,"x":51,"y":0,"c":[{"t":"p","w":49,"h":15,"x":51,"y":0,"l":0,"i":1,"I":"%1"},{"t":"p","w":49,"h":14,"x":51,"y":16,"a":true,"i":2,"I":"%2"}]}]}}"#;

    #[test]
    fn both_forms_say_the_same() {
        let column = Cell::Split { across: false, parts: vec![pane(1, 49, 15), pane(2, 49, 14)] };
        let wanted = Shape { root: Cell::Split { across: true, parts: vec![pane(0, 50, 30), column] }, floats: Vec::new(), zoomed: None, bar: 0 };
        assert_eq!(Shape::read(OLD, OLD, Titles::None), Some(wanted.clone()));
        assert_eq!(Shape::read(NEW, NEW, Titles::None), Some(wanted));
    }

    #[test]
    fn a_pane_that_is_shown_alone_is_zoomed() {
        assert_eq!(Shape::read(OLD, "a87f,100x30,0,0,2", Titles::None).unwrap().zoomed, Some(2));
        let one = "a87d,100x30,0,0,0";
        assert_eq!(Shape::read(one, one, Titles::None).unwrap().zoomed, None);
    }

    #[test]
    fn a_pane_over_the_others_is_no_part_of_the_rows() {
        let text = r#"{"V":2,"L":{"t":"v","w":100,"h":30,"x":0,"y":0,"c":[{"t":"p","w":100,"h":30,"x":0,"y":0,"l":0,"i":0,"I":"%0"},{"t":"p","w":38,"h":8,"x":4,"y":2,"a":true,"i":1,"z":0,"I":"%1"}]}}"#;
        let shape = Shape::read(text, text, Titles::None).unwrap();
        assert_eq!((&shape.root, shape.zoomed), (&pane(0, 100, 30), None));
        assert_eq!(shape.floats, [Float { pane: 1, column: 4, row: 2, columns: 38, rows: 8 }]);
    }

    #[test]
    fn titles_take_a_row_from_the_panes_at_their_edge() {
        let two = "77f5,20x6,0,0[20x3,0,0,0,20x2,0,4,1]";
        let rows = |titles| match Shape::read(two, two, titles).unwrap().root {
            Cell::Split { parts, .. } => parts,
            Cell::Pane { .. } => panic!("not a split"),
        };
        assert_eq!(rows(Titles::Top), [pane(0, 20, 2), pane(1, 20, 2)], "as tmux itself gave their sizes");
        assert_eq!(rows(Titles::Bottom), [pane(0, 20, 3), pane(1, 20, 1)]);
    }

    #[test]
    fn a_scrollbar_takes_columns_of_the_terminal_and_not_of_the_cell() {
        let two = "0b3a,41x5,0,0{20x5,0,0,0,20x5,21,0,1}";
        let shape = Shape { bar: 1, ..Shape::read(&summed(&two[5..]), &summed(&two[5..]), Titles::None).unwrap() };
        assert_eq!(shape.sizes(), [(0, 19, 5), (1, 19, 5)]);
        assert_eq!(shape.root.size(), (41, 5));
        let zoomed = Shape { zoomed: Some(1), ..shape.clone() };
        assert_eq!(zoomed.sizes()[1], (1, 40, 5));
        assert_eq!(Shape { bar: u16::MAX, ..shape }.sizes()[0], (0, 1, 5), "a terminal is never without columns");
    }

    #[test]
    fn text_without_sense_is_no_layout() {
        let deep = format!("{}1x1,0,0,1{}", "1x1,0,0{".repeat(100_000), "}".repeat(100_000));
        let many = format!("1x1,0,0{{{}}}", (0..600).map(|i| format!("1x1,0,0,{i}")).collect::<Vec<_>>().join(","));
        let bad = [
            "0x0,0,0,1", "0x24,0,0,1", "80x0,0,0,1", "99999x24,0,0,1", "80x24,0,0", "80x24,0,0,", "80x24,0,0,1}", "80x24,0,0{", "80x24,0,0{}", "80x24,0,0[1x1,0,0,1}",
            "80x24,0,0{1x1,0,0,1,1x1,0,0,1}", "F", "", "-1x5,0,0,1", &deep, &many,
        ];
        for text in bad {
            let text = summed(text);
            assert_eq!(Shape::read(&text, &text, Titles::None), None, "{:.60}", text);
        }
        assert_eq!(Shape::read("0000,80x24,0,0,1", "0000,80x24,0,0,1", Titles::None), None, "the checksum is wrong");
        let nested = format!(r#"{{"L":{}{{"t":"p","w":1,"h":1,"I":"%1"}}{}}}"#, r#"{"t":"h","c":["#.repeat(60), "]}".repeat(60));
        for text in ["{", "{}", r#"{"L":{"t":"p","w":0,"h":4,"I":"%1"}}"#, r#"{"L":{"t":"p","w":4,"h":4,"I":"%1;x"}}"#, r#"{"L":{"t":"q"}}"#, r#"{"L":{"t":"h","c":[]}}"#, &nested] {
            assert_eq!(Shape::read(text, text, Titles::None), None, "{text:.60}");
        }
    }
}
