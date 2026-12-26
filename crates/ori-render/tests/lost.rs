//! A GPU that fails takes nothing with it.

mod alone;
mod apart;

use alone::Alone;
use apart::apart;
use ori_render::folds::Folds;
use ori_render::gpu::{Gpu, Renderer};
use ori_render::quad::Rect;
use ori_render::screen::{Screen, View};
use ori_render::software;
use ori_render::text::{Text, TextOptions};
use ori_render::wgpu;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

fn gpu() -> (Rc<Alone>, Arc<AtomicUsize>) {
    let told = Arc::new(AtomicUsize::new(0));
    let tell = told.clone();
    let failed = move || {
        tell.fetch_add(1, Ordering::SeqCst);
    };
    (alone::gpu(failed), told)
}

#[test]
fn an_error_is_told_once_and_ends_nothing() {
    if alone::is_missing() {
        return;
    }
    let (gpu, told) = gpu();
    assert_eq!(gpu.failure(), None);
    let side = gpu.texture_limit() + 1;
    let wrong = wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: side, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    let first = gpu.device.create_texture(&wrong);
    let _ = gpu.device.create_texture(&wrong);
    assert!(gpu.failure().is_some());
    assert_eq!(told.load(Ordering::SeqCst), 1);
    // Drawing on what never came to be is harmless too.
    Renderer::new(&gpu, FORMAT).draw(&gpu, &first, &mut Text::new(TextOptions::default(), 2048), &[], [0; 4], 0.0);
}

#[test]
fn another_device_draws_everything_after_the_first_is_lost() {
    if alone::is_missing() {
        return;
    }
    let mut text = Text::new(TextOptions::default(), 2048);
    let cells = text.cells(16.0, 1.0);
    let mut terminal = Terminal::new(Size { rows: 1, columns: 8 }, 0);
    let mut screen = Screen::default();
    let size = (cells.width as u32 * 8, cells.height as u32);
    let mut shoot = |bytes: &[u8], gpu: &Gpu, renderer: &mut Renderer| {
        terminal.advance(bytes);
        screen.copy(&terminal, &View { first: 0, part: 0.0, rows: 1, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
        screen.build(&mut text, &cells);
        let mut quads = Vec::new();
        screen.draw((0, 0), Rect { x: 0, y: 0, width: size.0 as i32, height: size.1 as i32 }, 255, &mut quads);
        let shot = renderer.capture(gpu, size, &mut text, &quads, [0; 4], 0.0);
        (shot, software::capture(size, &text, &quads))
    };
    let (first, told) = gpu();
    let mut renderer = Renderer::new(&first, FORMAT);
    assert!(shoot(b"abcd", &first, &mut renderer).0.is_ok());
    first.device.destroy();
    let (shot, _) = shoot(b"e", &first, &mut renderer);
    assert!(shot.is_err(), "a lost device gives no picture");
    assert!(first.failure().is_some());
    assert_eq!(told.load(Ordering::SeqCst), 1);
    // As long as it is there, it would be given again.
    drop((renderer, first));

    let (second, _) = gpu();
    let (shot, wanted) = shoot(b"f", &second, &mut Renderer::new(&second, FORMAT));
    let apart = apart(&shot.unwrap(), &wanted);
    assert!(apart <= 1 || !second.subpixel, "letters drawn before are missing: {apart}");
}
