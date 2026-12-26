//! What shows through the ground of the panes: a picture, and the desktop behind the window,
//! blurred if that is wanted.

use crate::app::{App, Signal};
use crate::choice::words;
use crate::graphics::{Canvas, Graphics};
use crate::room::quad_rect;
use crate::system;
use crate::window::{Scene, Window};
use ori_mux::WindowId;
use ori_render::image::{Lie, Picture, lay};
use ori_render::quad::{Fill, Quad, Rect};
use ori_vt::graphics::Frame;
use ori_vt::picture;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

words! {
    /// How a picture fills a window of another shape.
    pub enum Fit {
        Cover = "cover",
        Contain = "contain",
        Stretch = "stretch",
        Centre = "centre",
        Tile = "tile",
    }
}

impl Fit {
    fn lie(self, own: (u32, u32), room: (u32, u32)) -> Lie {
        let ratios = [room.0 as f64 / own.0 as f64, room.1 as f64 / own.1 as f64];
        let by = |ratio: f64| {
            let side = |own: u32| ((own as f64 * ratio).round() as u32).max(1);
            (side(own.0), side(own.1))
        };
        let size = match self {
            Self::Cover => by(ratios[0].max(ratios[1])),
            Self::Contain => by(ratios[0].min(ratios[1])),
            Self::Stretch => room,
            Self::Centre | Self::Tile => own,
        };
        let middle = |room: u32, size: u32| (room as i64 - size as i64) / 2;
        let repeats = self == Self::Tile;
        Lie { size, at: if repeats { (0, 0) } else { (middle(room.0, size.0), middle(room.1, size.1)) }, repeats }
    }
}

/// The picture that the settings name.
#[derive(Debug, Clone, PartialEq)]
pub struct Paper {
    pub file: PathBuf,
    pub fit: Fit,
    /// How much the ground covers of it, of 255.
    pub dim: u8,
}

/// All that its pixels depend on.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    file: PathBuf,
    fit: Fit,
    size: (u32, u32),
    ground: [u8; 3],
}

/// The picture behind the panes of a window, which is made for the size of that. While
/// another is made the last one stays.
#[derive(Default)]
pub struct Behind {
    paper: Option<Paper>,
    /// The last that was asked for, whatever came of it.
    order: Option<Order>,
    working: bool,
    failed: bool,
    made: Option<(Frame, (u32, u32))>,
    /// Keeps the renderer from forgetting it.
    held: Vec<((i32, i32), Arc<Picture>)>,
}

impl Behind {
    pub fn new(paper: Option<Paper>) -> Self {
        Self { paper, ..Self::default() }
    }

    /// What is to be made now. One at a time: those that a window being resized would have
    /// need of are out of date before they are there.
    fn wants(&mut self, size: (u32, u32), ground: [u8; 3]) -> Option<Order> {
        let paper = self.paper.as_ref().filter(|_| !self.working && !self.failed && size.0 > 0 && size.1 > 0)?;
        let order = Order { file: paper.file.clone(), fit: paper.fit, size, ground };
        if self.order.as_ref() == Some(&order) {
            return None;
        }
        (self.order, self.working) = (Some(order.clone()), true);
        Some(order)
    }
}

/// Reads the file and has it lie in the window.
fn make(order: &Order) -> Result<Frame, String> {
    let why = |what: &dyn std::fmt::Display| format!("{}: {what}", order.file.display());
    let file = read(&order.file, picture::MOST_FILE).map_err(|e| why(&e))?;
    let pixels = picture::read(&file).map_err(|_| why(&"file is damaged or not a PNG, JPEG, GIF, or BMP"))?;
    let own = (pixels.width, pixels.height);
    Ok(Frame::new(lay(&pixels.data, own, order.fit.lie(own, order.size), order.size, order.ground)))
}

/// Reads a file that the settings name, up to so many bytes.
pub fn read(path: &Path, most: usize) -> std::io::Result<Vec<u8>> {
    // Others may never end, or wait for somebody to write.
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a file, such as a folder"));
    }
    let mut file = Vec::new();
    std::fs::File::open(path)?.take(most as u64 + 1).read_to_end(&mut file)?;
    if file.len() > most { Err(std::io::Error::other("file is too large")) } else { Ok(file) }
}

/// How much a picture and the ground over it have to cover, one drawn after the other, so
/// that both together cover `all` and the ground `dim` of that.
fn shares(all: u8, dim: u8) -> (u8, u8) {
    let (all, dim) = (all as f64 / 255.0, dim as f64 / 255.0);
    let ground = all * dim;
    let picture = if ground < 1.0 { (all - ground) / (1.0 - ground) } else { 0.0 };
    let whole = |share: f64| (share * 255.0).round() as u8;
    (whole(picture), whole(ground))
}

impl App {
    /// Has the picture of a window made if it is not what it should be.
    pub fn order_paper(&mut self, at: usize) {
        let ground = self.theme.ground();
        let window = &mut self.windows[at];
        let area = window.under_panes();
        let Some(order) = window.behind.wants((area.width.max(0) as u32, area.height.max(0) as u32), ground) else { return };
        let (id, proxy) = (window.id, self.proxy.clone());
        let work = move || {
            let result = make(&order);
            let _ = proxy.send_event(Signal::Paper(id, order, result));
        };
        if let Err(error) = std::thread::Builder::new().name("picture".into()).spawn(work) {
            self.windows[at].behind.failed = true;
            self.fail(format!("Could not show background image: {error}. Check the setting."));
        }
    }

    pub fn paper_came(&mut self, id: WindowId, order: Order, result: Result<Frame, String>) {
        let Some(window) = self.windows.iter_mut().find(|w| w.id == id) else { return };
        window.behind.working = false;
        window.refresh();
        // The settings may name another by now, or none.
        if window.behind.paper.as_ref().is_none_or(|p| p.file != order.file) {
            return;
        }
        match result {
            Ok(frame) => window.behind.made = Some((frame, order.size)),
            Err(why) => {
                window.behind.failed = true;
                self.fail(why);
            }
        }
    }
}

impl Window {
    pub fn wants_through(&self) -> bool {
        !self.solid && self.style.opacity < u8::MAX
    }

    /// Whether the desktop has said that it does not blur, which is wanted here.
    pub fn is_refused_blur(&self) -> bool {
        self.wants_through() && self.style.blur && self.blur.is_none()
    }

    /// How much the plain ground of a pane covers, of 255. Without the GPU, and on desktops
    /// that cannot mix windows, that is all.
    pub fn ground(&self) -> u8 {
        match &self.canvas {
            Some(Canvas::Gpu(surface)) if surface.is_see_through() => self.style.opacity,
            _ => u8::MAX,
        }
    }

    /// Has the desktop and the GPU know whether anything shows through.
    pub fn follow_ground(&mut self) {
        let through = self.wants_through();
        system::let_through(&self.handle, through);
        if !(through && self.style.blur) {
            self.blur = None;
        } else if self.blur.is_none() {
            self.blur = system::blur(&self.handle);
        }
        self.refresh();
    }

    /// Follows the settings. A file that could not be shown is tried again, as it may have
    /// been mended.
    pub fn lay_paper(&mut self, paper: Option<Paper>) {
        if std::mem::take(&mut self.behind.failed) {
            self.behind.order = None;
        }
        if self.behind.paper != paper {
            let same = paper.as_ref().zip(self.behind.paper.as_ref()).is_some_and(|(new, old)| new.file == old.file);
            let old = std::mem::replace(&mut self.behind, Behind::new(paper));
            // The thread that is at work answers in any case.
            self.behind.working = old.working;
            if same {
                (self.behind.order, self.behind.made, self.behind.held) = (old.order, old.made, old.held);
            }
        }
    }

    /// The place that all panes have together.
    pub fn under_panes(&self) -> Rect {
        let panes = || self.layout.panes.iter().map(|p| quad_rect(p.1));
        let (x, y) = (panes().map(|r| r.x).min().unwrap_or(0), panes().map(|r| r.y).min().unwrap_or(0));
        let (right, bottom) = (panes().map(|r| r.x + r.width).max().unwrap_or(0), panes().map(|r| r.y + r.height).max().unwrap_or(0));
        Rect { x, y, width: right - x, height: bottom - y }
    }

    /// The picture where the panes come, and how much their ground may cover then.
    pub fn picture_under(&mut self, ground: u8, scene: &mut Scene) -> (Vec<Quad>, u8) {
        let area = self.under_panes();
        let (Some(paper), Some((frame, (width, height)))) = (&self.behind.paper, &self.behind.made) else { return (Vec::new(), ground) };
        let (share, dimmed) = shares(ground, paper.dim);
        self.behind.held = scene.text.pictures_mut().sheet(frame, (*width, *height));
        let mut quads = Vec::new();
        for ((x, y), picture) in &self.behind.held {
            let place = Rect { x: 0, y: 0, width: picture.part.width as i32, height: picture.part.height as i32 };
            let quad = Quad::textured(place, (0, 0), Fill::Picture, [255, 255, 255, share], picture.id.to_le_bytes());
            quads.extend(quad.placed(area.x + x, area.y + y, area));
        }
        // It may still be that of a smaller window.
        let [r, g, b] = scene.theme.ground();
        let rest = area.without([Rect { width: *width as i32, height: *height as i32, ..area }]);
        quads.extend(rest.into_iter().map(|bare| Quad::solid(bare, [r, g, b, share])));
        (quads, dimmed)
    }

    pub fn let_through(&mut self, graphics: Option<&Graphics>) {
        let through = self.wants_through();
        if let (Some(Canvas::Gpu(surface)), Some(graphics)) = (&mut self.canvas, graphics) {
            graphics.let_through(surface, through);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape_unless_it_is_stretched() {
        let lie = |fit: Fit| {
            let lie = fit.lie((200, 100), (100, 100));
            (lie.size, lie.at, lie.repeats)
        };
        assert_eq!(lie(Fit::Cover), ((200, 100), (-50, 0), false));
        assert_eq!(lie(Fit::Contain), ((100, 50), (0, 25), false));
        assert_eq!(lie(Fit::Stretch), ((100, 100), (0, 0), false));
        assert_eq!(lie(Fit::Centre), ((200, 100), (-50, 0), false));
        assert_eq!(lie(Fit::Tile), ((200, 100), (0, 0), true));
        assert_eq!(Fit::Contain.lie((10_000, 1), (100, 100)).size, (100, 1));
    }

    #[test]
    fn picture_and_ground_together_cover_what_the_window_does() {
        assert_eq!((shares(255, 0), shares(255, 255), shares(255, 191)), ((255, 0), (0, 255), (255, 191)));
        for (all, dim) in [(255, 100), (128, 0), (128, 255), (200, 191), (0, 80)] {
            let (picture, ground) = shares(all, dim);
            let (p, g) = (picture as f64 / 255.0, ground as f64 / 255.0);
            assert!((g + p * (1.0 - g) - all as f64 / 255.0).abs() < 0.01, "{all} {dim}");
        }
    }

    #[test]
    fn one_picture_is_made_at_a_time_and_none_again() {
        let paper = Paper { file: "a".into(), fit: Fit::Cover, dim: 0 };
        let mut behind = Behind::new(Some(paper));
        assert!(behind.wants((0, 5), [0; 3]).is_none());
        assert_eq!(behind.wants((5, 5), [0; 3]).unwrap().size, (5, 5));
        assert!(behind.wants((6, 5), [0; 3]).is_none(), "one is being made");
        behind.working = false;
        assert!(behind.wants((5, 5), [0; 3]).is_none(), "it is there");
        assert_eq!(behind.wants((6, 5), [0; 3]).unwrap().size, (6, 5));
        (behind.working, behind.failed) = (false, true);
        assert!(behind.wants((7, 5), [0; 3]).is_none(), "it would fail again");
        assert!(Behind::new(None).wants((5, 5), [0; 3]).is_none());
    }

    #[test]
    fn what_is_no_picture_is_told_and_not_waited_for() {
        let order = |file: &str| Order { file: file.into(), fit: Fit::Cover, size: (3, 2), ground: [0; 3] };
        assert!(make(&order("/nowhere/at/all.png")).unwrap_err().starts_with("/nowhere/at/all.png: "));
        let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        assert!(make(&order(&here)).unwrap_err().ends_with("not a file, such as a folder"));
        assert!(make(&order(&format!("{here}/Cargo.toml"))).unwrap_err().contains("not a PNG, JPEG, GIF, or BMP"));
    }
}
