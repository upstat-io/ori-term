//! Images of the characters that programs load: dots spread over the cell, and outlines
//! placed in it. Both are cut off at its edge.

use ori_font::canvas::{self, Canvas, Command, Extend, Fill, Point, Stroke, Style, Transform, Vector};
use ori_font::{Content, Raster};
use ori_vt::loaded::{self, Cap, Color, Dots, Fit, Inks, Join, Kind, Layer, Loaded, Paint, Paths, Place, Rule, Shape, Spread, Step};

/// Draws it over so many pixels. One in the colour of the text alone is a mask, whatever `ink`
/// is.
pub fn draw(loaded: &Loaded, (width, height): (u32, u32), ink: [u8; 3]) -> Raster {
    match &loaded.shape {
        Shape::Dots(dots) => spread(dots, (width, height)),
        Shape::Paths(paths) => outline(paths, (width, height), ink),
    }
}

/// Whether the colour of the text is part of the image, and not only laid over it.
pub fn is_inked(loaded: &Loaded) -> bool {
    matches!(&loaded.shape, Shape::Paths(paths) if paths.inks == Inks::Both)
}

/// Each pixel has as much ink as the dots under it cover, so that those at the edges fill the
/// cell to its edge and join those of the next one.
fn spread(dots: &Dots, (width, height): (u32, u32)) -> Raster {
    let (columns, rows) = (u32::from(dots.width), dots.rows.len() as u32);
    // The dots that a pixel lies on, and how much of each: in parts of which a pixel has as
    // many as there are dots, and a dot as many as there are pixels.
    let shares = |at: u32, dots: u32, pixels: u32| {
        let (start, end) = (at * dots, (at + 1) * dots);
        (start / pixels..end.div_ceil(pixels)).map(move |dot| (dot, ((dot + 1) * pixels).min(end) - (dot * pixels).max(start)))
    };
    let mut data = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            let mut ink = 0;
            for (row, high) in shares(y, rows, height) {
                let row = dots.rows[row as usize];
                ink += shares(x, columns, width).filter(|(column, _)| row & 0x8000 >> column != 0).map(|(_, wide)| wide * high).sum::<u32>();
            }
            let all = columns * rows;
            data.push(((ink * 255 + all / 2) / all) as u8);
        }
    }
    Raster { content: Content::Mask, left: 0, top: 0, width, height, data }
}

/// As SVG writes a matrix. In double precision, as a view box may lie a million of its own
/// sizes away from zero.
#[derive(Debug, Clone, Copy)]
struct Matrix([f64; 6]);

impl Matrix {
    fn at(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let Self([a, b, c, d, e, f]) = self;
        [a * x + c * y + e, b * x + d * y + f]
    }

    fn then(self, next: Self) -> Self {
        let Self([a, b, c, d, e, f]) = self;
        let ([e, f], Self([na, nb, nc, nd, ..])) = (next.at([e, f]), next);
        Self([na * a + nc * b, nb * a + nd * b, na * c + nc * d, nb * c + nd * d, e, f])
    }

    fn inverted(self) -> Self {
        let Self([a, b, c, d, e, f]) = self;
        let by = 1.0 / (a * d - b * c);
        Self([d * by, -b * by, -c * by, a * by, (c * f - d * e) * by, (b * e - a * f) * by])
    }

    /// The most that it stretches a length.
    fn stretch(self) -> f64 {
        let Self([a, b, c, d, ..]) = self;
        ((a + d) / 2.0).hypot((b - c) / 2.0) + ((a - d) / 2.0).hypot((b + c) / 2.0)
    }

    fn small(self) -> Transform {
        let [a, b, c, d, e, f] = self.0.map(|v| v as f32);
        Transform::new(a, b, c, d, e, f)
    }
}

/// A scale after a move.
fn scaled(from: [f64; 2], by: f64) -> Matrix {
    Matrix([by, 0.0, 0.0, by, -from[0] * by, -from[1] * by])
}

/// From the view box to pixels.
fn placed(paths: &Paths, (width, height): (u32, u32)) -> Matrix {
    let [x, y, wide, high] = paths.view.map(f64::from);
    let (width, height) = (f64::from(width), f64::from(height));
    let (across, down) = (width / wide, height / high);
    let (across, down) = match paths.fit {
        Fit::Stretch => (across, down),
        Fit::Contain => (across.min(down), across.min(down)),
        Fit::Cover => (across.max(down), across.max(down)),
    };
    let room = |place, room: f64| match place {
        Place::Start => 0.0,
        Place::Center => room / 2.0,
        Place::End => room,
    };
    let [left, top] = [room(paths.align[0], width - wide * across), room(paths.align[1], height - high * down)];
    Matrix([across, 0.0, 0.0, down, left - x * across, top - y * down])
}

fn outline(paths: &Paths, size: (u32, u32), ink: [u8; 3]) -> Raster {
    let ink = if paths.inks == Inks::Text { [255; 3] } else { ink };
    let place = placed(paths, size);
    let mut canvas = Canvas::new(size.0, size.1);
    let mut clipped = 0;
    for layer in paths.layers() {
        let whole = Matrix(layer.matrix.map(f64::from)).then(place);
        let (path, transform, scale) = commands(&layer, whole);
        let (style, paint) = match layer.kind {
            Kind::Clip { layers, rule } => {
                canvas.clip(&path, fill(rule), transform);
                clipped = layers;
                continue;
            }
            Kind::Fill { rule, paint } => (Style::Fill(fill(rule)), paint),
            Kind::Stroke { width, cap, join, paint } => (Style::Stroke(stroke((f64::from(width) * scale) as f32, cap, join)), paint),
        };
        let (paint, inner) = colors(&paint, whole, ink);
        canvas.paint(&path, style, transform, &paint, inner);
        clipped = usize::saturating_sub(clipped, 1);
        if clipped == 0 {
            canvas.unclip();
        }
    }
    if paths.inks == Inks::Text { canvas.mask() } else { canvas.picture() }
}

/// The path at about the size of the pixels, from its first point on, with what leads to its
/// place and how much larger it is. Curves are made of lines that are fine enough at such a
/// size, and lines are as thick as they should be under any matrix.
fn commands(layer: &Layer, whole: Matrix) -> (Vec<Command>, Transform, f64) {
    let first = layer.steps.iter().find_map(|s| if let Step::Move(p) = s { Some(p.map(f64::from)) } else { None }).unwrap_or_default();
    let scale = whole.stretch();
    let to = scaled(first, scale);
    let at = |p: [f32; 2]| {
        let [x, y] = to.at(p.map(f64::from));
        Vector::new(x as f32, y as f32)
    };
    let path = layer.steps.iter().map(|step| match *step {
        Step::Move(p) => Command::MoveTo(at(p)),
        Step::Line(p) => Command::LineTo(at(p)),
        Step::Quad(a, p) => Command::QuadTo(at(a), at(p)),
        Step::Cubic(a, b, p) => Command::CurveTo(at(a), at(b), at(p)),
        Step::Close => Command::Close,
    });
    (path.collect(), to.inverted().then(whole).small(), scale)
}

fn fill(rule: Rule) -> Fill {
    match rule {
        Rule::NonZero => Fill::NonZero,
        Rule::EvenOdd => Fill::EvenOdd,
    }
}

fn stroke(width: f32, cap: Cap, join: Join) -> Stroke<'static> {
    let mut stroke = Stroke::new(width);
    stroke.cap(match cap {
        Cap::Butt => canvas::Cap::Butt,
        Cap::Square => canvas::Cap::Square,
        Cap::Round => canvas::Cap::Round,
    });
    match join {
        Join::Bevel => stroke.join(canvas::Join::Bevel),
        Join::Miter(limit) => stroke.join(canvas::Join::Miter).miter_limit(limit),
        Join::Round => stroke.join(canvas::Join::Round),
    };
    stroke
}

/// The paint of a layer, and what leads to it from the pixels.
fn colors(paint: &Paint, whole: Matrix, ink: [u8; 3]) -> (canvas::Paint, Transform) {
    let straight = |color: Color| match color {
        Color::Text(alpha) => {
            let [r, g, b] = ink.map(|v| f32::from(v) / 255.0);
            [r, g, b, alpha]
        }
        Color::Fixed(rgba) => rgba.map(|v| f32::from(v) / 255.0),
    };
    let gradient: &loaded::Gradient = match paint {
        Paint::Plain(color) => return (canvas::Paint::Solid(straight(*color)), Transform::IDENTITY),
        Paint::Gradient(gradient) => gradient,
    };
    let [(from, from_radius), (to, to_radius)] = gradient.ends;
    if gradient.ends[0] == gradient.ends[1] {
        let last = gradient.stops.last().map_or([0.0; 4], |s| straight(s.1));
        return (canvas::Paint::Solid(last), Transform::IDENTITY);
    }
    // As large as is good to count with, whatever its own numbers are, and from its first end.
    let own = |v: f32| f64::from(v);
    let reach = (own(to[0]) - own(from[0])).hypot(own(to[1]) - own(from[1])).max(own(from_radius)).max(own(to_radius));
    let near = scaled(from.map(f64::from), 100.0 / reach);
    let point = |p: [f32; 2]| {
        let [x, y] = near.at(p.map(f64::from));
        Point::new(x as f32, y as f32)
    };
    let radius = |r: f32| (own(r) * 100.0 / reach) as f32;
    let shape = if gradient.straight {
        canvas::Shape::Linear { from: point(from), to: point(to) }
    } else {
        canvas::Shape::Radial { from: point(from), from_radius: radius(from_radius), to: point(to), to_radius: radius(to_radius) }
    };
    let extend = match gradient.spread {
        Spread::Pad => Extend::Pad,
        Spread::Reflect => Extend::Reflect,
        Spread::Repeat => Extend::Repeat,
    };
    let stops = gradient.stops.iter().map(|(offset, color)| (*offset, straight(*color))).collect();
    let inner = Matrix(gradient.matrix.map(f64::from)).then(whole).inverted().then(near);
    (canvas::Paint::Gradient { shape, extend, stops }, inner.small())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad::{Quad, Rect};
    use crate::text::{Text, TextOptions};
    use ori_vt::loaded::{Store, protocol};
    use std::sync::Arc;

    fn load(keys: &str, outline: &str) -> Arc<Loaded> {
        let mut store = None;
        let answer = protocol::hear(&mut store, format!("25a1;r;cp=100000;fmt=vg;{keys};{outline}").as_bytes()).unwrap();
        assert!(answer.ends_with("status=0"), "{answer} {outline}");
        store.unwrap().at('\u{100000}').unwrap().clone()
    }

    fn font(params: &[u16], pattern: &str) -> Arc<Loaded> {
        let mut store = None;
        let params: Vec<_> = params.iter().map(|p| Some(*p)).collect();
        Store::soft(&mut store, &params, format!(" @{pattern}").as_bytes());
        let store = store.unwrap();
        store.in_set(store.set_named(b" ", b'@', false).unwrap(), b'!').unwrap().clone()
    }

    fn at(raster: &Raster, x: u32, y: u32) -> &[u8] {
        let size = raster.data.len() / (raster.width * raster.height) as usize;
        let at = (y * raster.width + x) as usize * size;
        &raster.data[at..at + size]
    }

    /// The columns and rows with ink, of a mask.
    fn inked(raster: &Raster) -> [u32; 4] {
        let all = || (0..raster.height).flat_map(|y| (0..raster.width).map(move |x| (x, y))).filter(|(x, y)| at(raster, *x, *y)[0] > 0);
        [all().map(|p| p.0).min().unwrap(), all().map(|p| p.1).min().unwrap(), all().map(|p| p.0).max().unwrap() + 1, all().map(|p| p.1).max().unwrap() + 1]
    }

    const INK: [u8; 3] = [10, 20, 30];

    #[test]
    fn dots_fill_the_cell_to_its_edges() {
        let full = font(&[1, 1, 0, 10, 0, 2, 12], &["~~~~~~~~~~"; 2].join("/"));
        let left = font(&[1, 1, 0, 10, 0, 2, 12], &["~~~~~"; 2].join("/"));
        for size in [(10, 12), (20, 24), (9, 17), (13, 31), (3, 5), (1, 1)] {
            let raster = draw(&full, size, INK);
            assert!(raster.content == Content::Mask && raster.data.len() == (size.0 * size.1) as usize && raster.data.iter().all(|c| *c == 255), "{size:?}");
            let raster = draw(&left, size, INK);
            for x in 0..size.0 {
                let wanted = match (2 * x + 1).cmp(&size.0) {
                    std::cmp::Ordering::Less => 255,
                    std::cmp::Ordering::Equal => 128,
                    std::cmp::Ordering::Greater => 0,
                };
                assert_eq!(at(&raster, x, size.1 - 1), [wanted], "{size:?} {x}");
            }
        }
    }

    #[test]
    fn an_outline_is_placed_as_it_says() {
        let square = "fill=nonzero,fg:M0 0h10v10h-10z";
        for (keys, wanted) in [
            ("vb=0,0,10,10", [0, 5, 10, 15]),
            ("vb=0,0,10,10;align=start,start", [0, 0, 10, 10]),
            ("vb=0,0,10,10;align=center,end", [0, 10, 10, 20]),
            ("vb=0,0,10,10;fit=cover", [0, 0, 10, 20]),
            ("vb=0,0,10,10;fit=stretch", [0, 0, 10, 20]),
            ("vb=0,0,20,20;align=start,start", [0, 0, 5, 5]),
            ("vb=0,0,20,20;fit=cover;align=start,start", [0, 0, 10, 10]),
            ("vb=-10,-10,20,20;fit=stretch", [5, 10, 10, 20]),
        ] {
            assert_eq!(inked(&draw(&load(keys, square), (10, 20), INK)), wanted, "{keys}");
        }
    }

    #[test]
    fn the_numbers_of_a_view_box_change_nothing() {
        // The same drawing in a box of 1, of 4000, and far away from zero.
        let ring = |x: f64, size: f64| {
            let (r, w) = (size * 0.4, size * 0.1);
            let path = format!("M{} {}a{r} {r} 0 0 1 0 {}a{r} {r} 0 0 1 0 -{}z", x + size / 2.0, x + size * 0.1, 2.0 * r, 2.0 * r);
            draw(&load(&format!("vb={x},{x},{size},{size}"), &format!("stroke={w}/miter,#ff0000:{path}|fill=evenodd,fg@.5:{path}")), (40, 40), INK)
        };
        let first = ring(0.0, 64.0);
        assert!(first.data.iter().any(|v| *v > 0));
        for other in [ring(0.0, 1.0), ring(0.0, 4096.0), ring(8192.0, 64.0)] {
            let most = first.data.iter().zip(&other.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(most <= 6, "{most}");
        }
    }

    #[test]
    fn colours_are_its_own_or_those_of_the_text() {
        let raster = |outline: &str| draw(&load("vb=0,0,10,10", outline), (10, 10), INK);
        let mask = raster("fill=nonzero,fg@.5:M0 0h10v10h-10z|fill=nonzero,fg@.5:M0 0h5v10h-5z");
        assert_eq!((mask.content, at(&mask, 1, 5), at(&mask, 8, 5)), (Content::Mask, &[191][..], &[128][..]));
        let both = raster("fill=nonzero,#ff000080:M0 0h10v10h-10z|fill=nonzero,fg:M0 0h5v10h-5z");
        assert_eq!((both.content, at(&both, 1, 5), at(&both, 8, 5)), (Content::Color, &[10, 20, 30, 255][..], &[255, 0, 0, 128][..]));
        assert!(is_inked(&load("vb=0,0,1,1", "fill=nonzero,#ff0000:M0 0|fill=nonzero,fg:M0 0")));
        assert!(!is_inked(&load("vb=0,0,1,1", "fill=nonzero,#ff0000:M0 0")) && !is_inked(&load("vb=0,0,1,1", "fill=nonzero,fg:M0 0")));
    }

    #[test]
    fn a_clip_holds_the_layers_it_counts() {
        let layer = "fill=nonzero,fg:M0 0h10v10h-10z";
        let raster = |outline: &str| draw(&load("vb=0,0,10,10", outline), (10, 10), INK);
        assert_eq!(inked(&raster(&format!("clip=1,nonzero:M2 3h4v5h-4z|{layer}"))), [2, 3, 6, 8]);
        assert_eq!(inked(&raster(&format!("clip=1,nonzero:M2 3h4v5h-4z|{layer}|{layer}"))), [0, 0, 10, 10]);
        assert_eq!(inked(&raster(&format!("clip=2,nonzero,m 1 0 0 1 1 0:M2 3h4v5h-4z|{layer}|{layer}"))), [3, 3, 7, 8]);
        assert!(raster(&format!("clip=1,nonzero:M2 3|{layer}")).data.iter().all(|c| *c == 0), "one without an area hides all");
    }

    #[test]
    fn gradients_run_as_svg_has_them() {
        let row = |outline: &str| {
            let raster = draw(&load("vb=0,0,10,10", &format!("fill=nonzero,{outline}:M0 0h10v10h-10z")), (10, 10), INK);
            [0, 2, 5, 9].map(|x| <[u8; 4]>::try_from(at(&raster, x, 5)).unwrap())
        };
        let red = |shares: [u8; 4]| shares.map(|r| [r, 0, 255 - r, 255]);
        let near = |got: [[u8; 4]; 4], wanted: [[u8; 4]; 4], what: &str| {
            assert!(got.iter().flatten().zip(wanted.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 1), "{what}: {got:?}");
        };
        let stops = "/ 0 #0000ff / 1 #ff0000)";
        near(row(&format!("lin(0 0 10 0 {stops}")), red([13, 64, 140, 242]), "along a line");
        near(row(&format!("lin(0 0 5 0 {stops}")), red([26, 128, 255, 255]), "pad");
        near(row(&format!("lin(0 0 5 0 repeat {stops}")), red([26, 128, 26, 230]), "repeat");
        near(row(&format!("lin(0 0 5 0 reflect {stops}")), red([26, 128, 230, 26]), "reflect");
        near(row(&format!("lin(0 0 .0025 0 m 4000 0 0 1 0 0 {stops}")), red([13, 64, 140, 242]), "through a matrix");
        near(row(&format!("lin(3 3 3 3 {stops}")), red([255; 4]), "without an extent");
        near(row(&format!("rad(0 5.5 0 0 5.5 10 {stops}")), red([13, 64, 140, 242]), "from a point");
        // Colours that are not multiplied by their alpha keep their half of each.
        let raster = draw(&load("vb=0,0,1,1", "fill=nonzero,lin(0 0 1 0 / 0 #ff000000 / 1 #0000ffff):M0 0h1v1h-1z"), (1, 1), INK);
        assert_eq!(raster.data, [128, 0, 128, 128]);
    }

    #[test]
    fn whatever_is_taken_can_be_drawn() {
        let mut number = 0x2545_f491_4f6c_dd1du64;
        let mut below = |most: u64| {
            number ^= number << 13;
            number ^= number >> 7;
            number ^= number << 17;
            number % most
        };
        let mut drawn = 0;
        for _ in 0..3000 {
            let mut some = |n: usize, most: u64| (0..n).map(|_| format!("{}", below(most * 20) as f64 / 10.0 - most as f64 / 2.0)).collect::<Vec<_>>().join(" ");
            let path = format!("M{}L{}C{}Q{}T{}A{} 0 1 {}S{}z", some(2, 20), some(2, 20), some(6, 20), some(4, 20), some(2, 20), some(3, 20), some(2, 20), some(4, 20));
            let (matrix, ends) = (some(6, 4), some(4, 20));
            let what = match below(5) {
                0 => "fill=evenodd,fg".to_owned(),
                1 => format!("stroke={}/miter1000/butt,#12345680,m {matrix}", 1 + below(9)),
                2 => format!("stroke=.001/bevel/square,fg,m {matrix}"),
                3 => format!("clip=1,nonzero,m {matrix}:{path}|fill=nonzero,lin({ends} reflect m {matrix} / 0 fg / .5 #ff0000 / .5 fg / 1 #000000)"),
                _ => format!("fill=nonzero,rad({} {} repeat / 0 fg@.1 / 1 #ffffff)", &ends.replace('-', ""), "1 2"),
            };
            let mut store = None;
            let answer = protocol::hear(&mut store, format!("25a1;r;cp=100000;fmt=vg;vb=0,0,24,24;{what}:{path}").as_bytes()).unwrap();
            if !answer.ends_with("status=0") {
                assert!(answer.ends_with("outline_too_large") || answer.ends_with("malformed_payload"), "{answer}");
                continue;
            }
            drawn += 1;
            let loaded = store.as_ref().unwrap().at('\u{100000}').unwrap();
            for size in [(1, 1), (9, 17), (32, 32)] {
                let raster = draw(loaded, size, INK);
                assert_eq!(raster.data.len(), (size.0 * size.1) as usize * if raster.content == Content::Mask { 1 } else { 4 });
            }
        }
        assert!(drawn > 500, "{drawn}");
    }

    fn show(text: &mut Text, loaded: &Loaded, side: i32, ink: [u8; 3]) -> Vec<Quad> {
        let mut out = Vec::new();
        let area = Rect { x: 3, y: 0, width: side, height: side };
        let size = (area.width as u32, area.height as u32);
        text.loaded((loaded.id, is_inked(loaded).then_some(ink)), area, ([ink[0], ink[1], ink[2], 255], [0; 4]), || draw(loaded, size, ink), &mut out);
        out
    }

    #[test]
    fn an_image_is_made_once_for_each_size_and_only_the_mixed_for_each_colour() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let square = ":M0 0h1v1h-1z";
        let (plain, mixed) = (format!("fill=nonzero,fg{square}"), format!("fill=nonzero,#ff0000{square}|fill=nonzero,fg{square}"));
        for (outline, by_colour) in [(plain, false), (mixed, true)] {
            let (one, same) = (load("vb=0,0,1,1", &outline), load("vb=0,0,1,1", &outline));
            let place = |q: &[Quad]| (q[0].u, q[0].v, q[0].fill);
            let first = show(&mut text, &one, 16, INK);
            assert_eq!((first.len(), first[0].x, first[0].width), (1, 3, 16));
            assert_eq!(place(&show(&mut text, &one, 16, INK)), place(&first));
            assert_eq!(place(&show(&mut text, &one, 16, [9; 3])) != place(&first), by_colour);
            assert_ne!(place(&show(&mut text, &one, 17, INK)), place(&first));
            assert_ne!(place(&show(&mut text, &same, 16, INK)), place(&first), "another one that was loaded");
        }
    }

    #[test]
    fn a_full_atlas_is_emptied_and_the_frame_made_again() {
        let mut text = Text::new(TextOptions::default(), 256);
        let many: Vec<_> = (0..40).map(|_| load("vb=0,0,1,1", "fill=nonzero,fg:M0 0h1v1h-1z")).collect();
        let old = text.generation();
        many.iter().for_each(|l| drop(show(&mut text, l, 60, INK)));
        assert!(text.make_room() && text.generation() > old);
        assert_eq!(show(&mut text, &many[0], 60, INK).len(), 1);
        assert!(!text.make_room());
    }
}
