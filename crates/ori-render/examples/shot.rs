//! Draws what a program wrote: `shot <rows> <columns> <size> <out.png> [linear]`,
//! with the program's output on standard input.

use ori_render::folds::Folds;
use ori_render::gpu::{Gpu, Renderer};
use ori_render::quad::Rect;
use ori_render::screen::{Cursor, CursorLook, Screen, View};
use ori_render::text::{Text, TextOptions};
use ori_render::wgpu;
use std::io::Read;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rows, columns, size, out, rest @ ..] = &args[..] else { return Err("shot <rows> <columns> <size> <out.png> [linear]".into()) };
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let mut terminal = ori_vt::Terminal::new(ori_vt::grid::Size { rows: rows.parse()?, columns: columns.parse()? }, 0);
    terminal.advance(&input);

    let gpu = Gpu::new(&wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()), None, || {})?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
    let mut text = Text::new(TextOptions::default(), gpu.texture_limit());
    let cells = text.cells(size.parse()?, 1.0);
    let (grid, point) = (terminal.grid(), terminal.cursor());
    let cursor = Some(Cursor { line: grid.number(point.row), column: point.column, look: CursorLook::Block });
    let view = View { first: grid.number(0), part: 0.0, rows: grid.size().rows, marks: &[], folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
    let mut screen = Screen::default();
    screen.copy(&terminal, &view);
    screen.build(&mut text, &cells);
    let (width, height) = (grid.size().columns as u32 * cells.width as u32, grid.size().rows as u32 * cells.height as u32);
    let mut quads = Vec::new();
    screen.draw((0, 0), Rect { x: 0, y: 0, width: width as i32, height: height as i32 }, 255, &mut quads);
    let linear = rest.first().map_or(Ok(0.0), |l| l.parse())?;
    let shot = renderer.capture(&gpu, (width, height), &mut text, &quads, [0; 4], linear)?;
    std::fs::write(out, shot.png()?)?;
    println!("{width}x{height}, {} quads", quads.len());
    Ok(())
}
