//! A few lines as a pane would show them, in the colours, the size and with the cursor that
//! count now. They stand above the pages that change such things, and never scroll away.

use crate::chrome::Area;
use crate::theme::{Chrome, Theme};
use ori_render::quad::{Rgba, opaque};
use ori_ui::{Border, Length, Ruler, View};
use ori_vt::palette::{Rgb, Slot, legible};

/// The look of a pane, as far as these lines show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub ink: Rgb,
    pub ground: Rgb,
    pub cursor: Rgb,
    pub selected: (Rgb, Rgb),
    pub palette: [Rgb; 16],
    pub size: f64,
    pub line: f64,
    pub shape: String,
    pub contrast: f64,
    pub bold_is_bright: bool,
}

const PAGES: [&str; 2] = ["colors", "text"];
pub const HIGH: f64 = 132.0;
const LINES: usize = 5;
const EDGE: f64 = 2.0;
const PADDING: [f64; 4] = [10.0, 10.0, 10.0, 12.0];
/// The colours beside the lines and below them: how thick, and how far from the lines.
const BESIDE: (f64, f64) = (28.0, 12.0);
const BELOW: (f64, f64) = (8.0, 6.0);

/// Letters of one colour.
struct Part {
    text: &'static str,
    color: Rgb,
    bold: bool,
    under: Option<Rgb>,
}

pub fn is_for(page: &str) -> bool {
    PAGES.contains(&page)
}

impl Sample {
    pub fn new(theme: &Theme, size: f64, line: f64, shape: &str, contrast: f64, bold_is_bright: bool) -> Self {
        let color = |slot, or| theme.color(slot).unwrap_or(or);
        let ground = theme.ground();
        let ink = color(Slot::Foreground, [255 - ground[0]; 3]);
        let back = color(Slot::SelectionBackground, ink);
        Self {
            ink,
            ground,
            cursor: color(Slot::Cursor, ink),
            selected: (color(Slot::SelectionForeground, ink), back),
            palette: std::array::from_fn(|i| color(Slot::Indexed(i as u8), ink)),
            size,
            line,
            shape: shape.into(),
            contrast,
            bold_is_bright,
        }
    }

    /// As a pane would have it on its ground.
    fn on(&self, color: Rgb, ground: Rgb) -> Rgba {
        opaque(if self.contrast > 1.0 { legible(color, ground, self.contrast) } else { color })
    }

    /// A line as its parts, the most telling first, since those that find no room are left out.
    fn lines(&self) -> [Vec<Part>; LINES] {
        let say = |text| Part { text, color: self.ink, bold: false, under: None };
        let hue = |text, i: usize| Part { color: self.palette[i], ..say(text) };
        let bold = |text, i: usize| Part { bold: true, ..hue(text, if self.bold_is_bright { i + 8 } else { i }) };
        let prompt = || [bold("you@here", 2), say(":"), bold("~/orchard", 4), say("$ ")];
        [
            prompt().into_iter().chain([say("ls; make test")]).collect(),
            vec![bold("src/", 4), bold("  build.sh", 2), say("  notes.txt"), hue("  latest", 6), say(" -> v2"), hue("  # remark", 8)],
            vec![bold("error", 1), say(": 1 failed"), say(", "), bold("warning", 3), say(": 2 left"), say(", "), hue("x != 0 => 0xff", 5)],
            vec![say("this is "), Part { color: self.selected.0, under: Some(self.selected.1), ..say("selected text") }, say(" and this is not")],
            prompt().into(),
        ]
    }

    /// In a box as wide as `room`, in which each line ends with a whole part.
    pub fn view(&self, c: &Chrome, room: f64, ruler: &Ruler) -> View<Area> {
        let cells = ruler.text.cells((self.size * ruler.scale) as f32, 1.0);
        let cell = (cells.width as f64 / ruler.scale, cells.height as f64 / ruler.scale);
        let high = (cell.1 * self.line).max(1.0);
        let mut lines = self.lines();
        let inner = room - 2.0 * EDGE - PADDING[1] - PADDING[3];
        let wide = |line: &[Part]| line.iter().map(|p| p.text.chars().count()).sum::<usize>() as f64 * cell.0;
        // The colours stand beside the lines, or below them if those need the room.
        let beside = lines.iter().all(|l| wide(l) <= inner - BESIDE.0 - BESIDE.1);
        let room = if beside { inner - BESIDE.0 - BESIDE.1 } else { inner };
        for line in &mut lines {
            while line.len() > 1 && (wide(line) > room || line.last().is_some_and(|p| p.text == ", ")) {
                line.pop();
            }
        }
        let below = if beside { 0.0 } else { BELOW.0 + BELOW.1 };
        let fit = ((HIGH - 2.0 * EDGE - PADDING[0] - PADDING[2] - below) / high).floor().clamp(1.0, LINES as f64) as usize;
        let mut views: Vec<Vec<View<Area>>> = lines.iter().map(|l| l.iter().map(|p| self.part(p)).collect()).collect();
        let block = View::empty().fill(opaque(self.cursor));
        views[LINES - 1].push(match self.shape.as_str() {
            "bar" => block.length(Length::Fixed(2.0)),
            "underline" => View::column(vec![View::empty().length(Length::Share(1.0)), block.length(Length::Fixed(2.0))]).length(Length::Fixed(cell.0)),
            _ => block.length(Length::Fixed(cell.0)),
        });
        // The last one has the cursor and always stays.
        views.drain(fit - 1..LINES - 1);
        let text = View::column(views.into_iter().map(|l| View::row(l).length(Length::Fixed(high))).collect()).length(Length::Share(1.0));
        let colour = |c: &Rgb| View::empty().fill(opaque(*c)).length(Length::Share(1.0));
        let whole = if beside {
            let column = |from: usize| View::column(self.palette[from..from + 8].iter().map(colour).collect()).length(Length::Fixed(BESIDE.0 / 2.0));
            View::row(vec![text, View::row(vec![column(0), column(8)]).length(Length::Fixed(BESIDE.0))]).gap(BESIDE.1)
        } else {
            View::column(vec![text, View::row(self.palette.iter().map(colour).collect()).length(Length::Fixed(BELOW.0))]).gap(BELOW.1)
        };
        let edge = Some(Border { width: EDGE, color: c.border });
        whole.padding(PADDING).fill(opaque(self.ground)).borders([edge; 4]).length(Length::Fixed(HIGH))
    }

    fn part(&self, part: &Part) -> View<Area> {
        let view = View::text(part.text, self.size, self.on(part.color, part.under.unwrap_or(self.ground))).celled();
        let view = if part.bold { view.bold() } else { view };
        if let Some(under) = part.under { view.fill(opaque(under)) } else { view }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_ui::Body;
    use ori_render::text::{Text, TextOptions};

    #[test]
    fn a_line_ends_with_a_whole_part_in_any_font_and_window() {
        let theme = Theme::built_in();
        let mut text = Text::new(TextOptions::default(), 2048);
        for (size, line) in [(12.0, 1.0), (15.0, 1.0), (15.0, 1.4), (17.0, 1.0), (22.0, 1.0)] {
            let sample = Sample::new(&theme, size, line, "block", 1.0, false);
            // As wide as they are in windows of 480 and 920, and in the widest screen.
            for room in [258.0, 532.0, 708.0] {
                let view = sample.view(&theme.chrome, room, &Ruler { text: &mut text, scale: 1.0 });
                let mut open = vec![&view];
                while let Some(view) = open.pop() {
                    let (Body::Row(children) | Body::Column(children)) = &view.body else { continue };
                    if children.iter().any(|v| matches!(v.body, Body::Cells(_))) {
                        let wide = ori_ui::width(view, 1.0, &mut text);
                        assert!(wide <= room - 2.0 * EDGE - PADDING[1] - PADDING[3], "{size} px at {room}: {wide}");
                    }
                    open.extend(children);
                }
            }
        }
    }
}
