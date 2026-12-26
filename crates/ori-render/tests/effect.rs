//! Effects that people write, on the real GPU.

mod alone;

use alone::Alone;
use ori_render::capture::Shot;
use ori_render::effect::{Effects, Given, Maker, Moves, Stage, Through};
use ori_render::gpu::Renderer;
use ori_render::quad::{Quad, Rect};
use ori_render::text::{Text, TextOptions};
use ori_render::wgpu;
use std::rc::Rc;

struct Bench {
    renderer: Renderer,
    text: Text,
    stage: Option<Stage>,
    gpu: Rc<Alone>,
}

const SIZE: (u32, u32) = (40, 30);
const AREA: Rect = Rect { x: 5, y: 10, width: 30, height: 15 };
const RED: [u8; 4] = [200, 40, 20, 255];
const BLUE: [u8; 4] = [10, 20, 220, 255];

impl Bench {
    fn new() -> Self {
        let gpu = alone::gpu(|| {});
        let renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8Unorm);
        let text = Text::new(TextOptions::default(), gpu.texture_limit());
        Self { renderer, text, stage: None, gpu }
    }

    fn effects(&self, sources: &[&str]) -> Effects {
        let maker = Maker::new(&self.gpu, &self.renderer);
        let list = sources.iter().map(|s| maker.effect(s).unwrap()).collect();
        maker.finish(list)
    }

    /// Red all over with a blue row on top of the panes, and a blue spot over the effects.
    fn shoot(&mut self, effects: &Effects, given: &Given) -> Shot {
        let solid = |x, y, width, height, color| Quad::solid(Rect { x, y, width, height }, color);
        let quads = [solid(0, 0, 40, 30, RED), solid(5, 10, 30, 1, BLUE), solid(20, 20, 2, 2, BLUE)];
        let through = Through { effects, stage: &mut self.stage, area: AREA, under: 2, given };
        self.renderer.capture_through(&self.gpu, SIZE, &mut self.text, &quads, through).unwrap()
    }
}

fn given() -> Given {
    Given { size: [30.0, 15.0, 1.0], solid: 1.0, ..Given::default() }
}

const TURNED: &str = "void mainImage(out vec4 c, in vec2 at) {\n vec4 p = texture(iChannel0, at / iResolution.xy);\n c = vec4(p.g, p.r, p.b, 0.0);\n}";

#[test]
fn an_effect_changes_what_is_in_the_panes_and_nothing_else() {
    if alone::is_missing() {
        return;
    }
    let mut bench = Bench::new();
    let effects = bench.effects(&[TURNED]);
    let shot = bench.shoot(&effects, &given());
    let turned = |[r, g, b, a]: [u8; 4]| [g, r, b, a];
    for (x, y) in (0..SIZE.0 as i32).flat_map(|x| (0..SIZE.1 as i32).map(move |y| (x, y))) {
        let inside = (5..35).contains(&x) && (10..25).contains(&y);
        let wanted = match (x, y) {
            (20..22, 20..22) => BLUE,
            _ if inside && y == 10 => turned(BLUE),
            _ if inside => turned(RED),
            _ => RED,
        };
        assert_eq!(shot.at(x as u32, y as u32), wanted, "{x} {y}");
    }
    assert_eq!(effects.moves(), Moves::Never);
}

#[test]
fn each_effect_gets_what_the_one_before_made() {
    if alone::is_missing() {
        return;
    }
    let mut bench = Bench::new();
    let half = "void mainImage(out vec4 c, in vec2 at) { c = texture2D(iChannel0, at / iResolution.xy) * 0.5; }";
    let effects = bench.effects(&[TURNED, half, TURNED]);
    let shot = bench.shoot(&effects, &given());
    assert_eq!(shot.at(6, 15), [100, 20, 10, 255]);
    let none = bench.effects(&[]);
    assert_eq!(bench.shoot(&none, &given()).at(6, 15), RED);
}

#[test]
fn an_effect_is_told_what_it_asks_for() {
    if alone::is_missing() {
        return;
    }
    let mut bench = Bench::new();
    let source = "void mainImage(out vec4 c, in vec2 at) {
        if (at.x < 1.0) { c = vec4(iCurrentCursor.x / 255.0, iTimeCursorChange, iPalette[255].b, 1.0); }
        else { c = vec4(iBackgroundColor, 0.4) + vec4(at.y < 1.0 ? 1.0 : 0.0) * iTime; }
    }";
    let effects = bench.effects(&[source]);
    let mut given = Given { cursor: [51.0, 0.0, 0.0, 0.0], cursor_changed: 0.2, time: 1.0, background: [0.0, 0.0, 1.0, 0.0], solid: 0.0, ..given() };
    given.palette[255] = [0.0, 0.0, 0.4, 0.0];
    let shot = bench.shoot(&effects, &given);
    assert_eq!(shot.at(5, 15), [51, 51, 102, 255]);
    assert_eq!(shot.at(9, 15), [0, 0, 255, 102], "it may let the desktop through");
    assert_eq!(shot.at(9, 10), [255, 255, 255, 255], "rows count from the top");
    assert_eq!(effects.moves(), Moves::After);
}

#[test]
fn what_is_wrong_is_told_with_its_line_and_harms_nothing() {
    if alone::is_missing() {
        return;
    }
    let bench = Bench::new();
    let maker = Maker::new(&bench.gpu, &bench.renderer);
    let wrong = |source: &str| maker.effect(source).err().unwrap();
    assert!(wrong("#version 430\n\nvoid mainImage(out vec4 c, in vec2 at) {\n c = nothing(at);\n}").starts_with("shader error on line 4: "));
    assert_eq!(wrong("hello"), "missing `mainImage`");
    assert!(!wrong("void mainImage(out vec4 c").is_empty());
    assert!(maker.effect(TURNED).is_ok() && bench.gpu.failure().is_none());
}

/// Those that people share, in the folder that `SHARED` names.
#[test]
#[ignore = "they are not ours, and so not here"]
fn effects_that_people_share_work() {
    if alone::is_missing() {
        return;
    }
    let bench = Bench::new();
    let maker = Maker::new(&bench.gpu, &bench.renderer);
    let mut paths = vec![std::path::PathBuf::from(std::env::var("SHARED").unwrap())];
    let (mut good, mut bad) = (0, Vec::new());
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|e| e == "glsl") {
            match maker.effect(&std::fs::read_to_string(&path).unwrap()) {
                Ok(_) => good += 1,
                Err(why) => bad.push(format!("{}: {why}", path.display())),
            }
        }
    }
    println!("{good} work\n{}", bad.join("\n"));
    assert!(good > 0 && bench.gpu.failure().is_none());
}
