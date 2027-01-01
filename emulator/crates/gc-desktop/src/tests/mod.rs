//! Desktop app tests: shared harness helpers here, tests per feature.

mod battery;
mod bios_source;
mod cart_panel;
mod cpu;
mod direct_launch;
mod fullscreen;
mod game_library;
mod gamepad;
mod input;
mod link_play;
mod modem;
mod options;
mod player;
mod preferences;
mod screen_picture;
mod session;
mod sibling_patch;
mod speed;
mod startup;
mod theme;
mod ui;
mod update_check;
mod viewers;
mod web_link;

use super::*;
use egui::ColorImage;

use gc_core::bios::{BiosError, INTERNAL_SIZE, KERNEL_SIZE};

use gc_core::bus::{BankSource, button};

use memory_viewer::NamedMemoryWatch;

use std::fs;

use std::path::Path;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn test_directory(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "gamecom-desktop-{name}-{}-{unique}",
        std::process::id()
    ))
}

pub(crate) fn test_app(path: PathBuf) -> DesktopApp {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut app = DesktopApp::with_settings(
        Some(System::with_registry(bios, gc_enhance::REGISTRY)),
        "Test machine".to_owned(),
        Ok(path),
    );
    app.session.running = false;
    // Most tests exercise the developer layout (debugger, slots, run controls).
    app.settings.developer_mode = true;
    // Answered, so the question whether to check for updates stays hidden.
    app.settings.updates.check = Some(false);
    app
}

pub(crate) fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

pub(crate) fn ui_frame(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ui_frame_at_size(ctx, app, events, Vec2::new(1100.0, 720.0))
}

pub(crate) fn ui_frame_at_size(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    events: Vec<egui::Event>,
    size: Vec2,
) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| app.update_ui(ctx))
}

/// The newest toast's text, or "" when none is showing.
pub(crate) fn toast(app: &DesktopApp) -> String {
    app.toasts
        .latest()
        .map(|(_, text)| text.to_owned())
        .unwrap_or_default()
}

pub(crate) fn text_rect(shape: &egui::Shape, text: &str) -> Option<egui::Rect> {
    match shape {
        egui::Shape::Text(shape) if shape.galley.text() == text => {
            Some(shape.visual_bounding_rect())
        }
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_rect(shape, text)),
        _ => None,
    }
}

pub(crate) fn visible_text_position(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| {
        let position = text_rect(&shape.shape, text)?.center();
        shape.clip_rect.contains(position).then_some(position)
    })
}

pub(crate) fn click_text(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    output: &egui::FullOutput,
    text: &str,
) -> egui::FullOutput {
    click_text_at_size(ctx, app, output, text, Vec2::new(1100.0, 720.0))
}

pub(crate) fn click_text_at_size(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    output: &egui::FullOutput,
    text: &str,
    size: Vec2,
) -> egui::FullOutput {
    let pos = visible_text_position(output, text)
        .unwrap_or_else(|| panic!("could not find UI text {text:?}"));
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = ui_frame_at_size(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
        size,
    );
    ui_frame_at_size(ctx, app, vec![pointer(false)], size)
}

pub(crate) fn hover_submenu_at_size(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    output: &egui::FullOutput,
    text: &str,
    size: Vec2,
) -> egui::FullOutput {
    let pos = visible_text_position(output, text)
        .unwrap_or_else(|| panic!("could not find submenu {text:?}"));
    let _ = ui_frame_at_size(ctx, app, vec![egui::Event::PointerMoved(pos)], size);
    ui_frame_at_size(ctx, app, vec![], size)
}

/// Opens the top-level `menu` so that `item` shows, clicking it a second
/// time if the first click only closed another open menu.
pub(crate) fn open_menu_at_size(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    menu: &str,
    item: &str,
    size: Vec2,
) -> egui::FullOutput {
    let mut output = ui_frame_at_size(ctx, app, vec![], size);
    for _ in 0..2 {
        if visible_text_position(&output, item).is_some() {
            return output;
        }
        click_text_at_size(ctx, app, &output, menu, size);
        output = ui_frame_at_size(ctx, app, vec![], size);
    }
    assert!(
        visible_text_position(&output, item).is_some(),
        "{item:?} should show in the {menu} menu"
    );
    output
}

pub(crate) fn click_menu_item(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    output: &egui::FullOutput,
    menu: &str,
    item: &str,
) -> egui::FullOutput {
    let _ = click_text(ctx, app, output, menu);
    let output = ui_frame(ctx, app, vec![]);
    click_text(ctx, app, &output, item)
}

pub(crate) fn buttons(app: &DesktopApp) -> u16 {
    app.session.system.as_ref().unwrap().bus().input().buttons
}

pub(crate) fn zero_bios() -> Bios {
    Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap()
}

/// Writes a 32 KiB cartridge with header title `title`; returns its path and CRC32.
pub(crate) fn write_cart(dir: &Path, file: &str, title: &[u8; 9], fill: u8) -> (PathBuf, u32) {
    let mut rom = vec![fill; 0x8000];
    rom[5..14].copy_from_slice(gc_core::cart::HEADER_MAGIC);
    rom[0x11..0x1A].copy_from_slice(title);
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(file);
    fs::write(&path, &rom).unwrap();
    (path, Cart::from_bytes(&rom).unwrap().file_crc)
}

/// A new session whose BIOS becomes available, as at startup.
pub(crate) fn launch(dir: &Path, command_line_cart: Option<PathBuf>) -> DesktopApp {
    let mut app = DesktopApp::with_settings(None, String::new(), Ok(dir.join("controls.txt")));
    assert!(app.session.carts.startup_pending);
    app.session.carts.command_line = command_line_cart;
    app.settings.developer_mode = true;
    app.settings.updates.check = Some(false);
    app.install_bios(zero_bios(), None, "Test BIOS");
    assert!(!app.session.carts.startup_pending);
    app
}

pub(crate) fn slot_crc(app: &DesktopApp, slot: usize) -> Option<u32> {
    app.session.system.as_ref().unwrap().bus().carts()[slot]
        .as_ref()
        .map(|cart| cart.file_crc)
}

pub(crate) fn prompt_message(app: &DesktopApp) -> Option<&str> {
    app.session.carts
        .prompt
        .as_ref()
        .expect("the cartridge prompt should be open")
        .message
        .as_deref()
}

pub(crate) fn visible_text_positions(output: &egui::FullOutput, text: &str) -> Vec<egui::Pos2> {
    let mut positions: Vec<egui::Pos2> = output
        .shapes
        .iter()
        .filter_map(|shape| {
            let position = text_rect(&shape.shape, text)?.center();
            shape.clip_rect.contains(position).then_some(position)
        })
        .collect();
    positions.sort_by(|a, b| a.y.total_cmp(&b.y));
    positions
}

pub(crate) fn click_at(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    pos: egui::Pos2,
) -> egui::FullOutput {
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = ui_frame(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    ui_frame(ctx, app, vec![pointer(false)])
}

pub(crate) fn drop_file(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    path: PathBuf,
) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        dropped_files: vec![egui::DroppedFile {
            path: Some(path),
            ..Default::default()
        }],
        ..Default::default()
    };
    ctx.run(input, |ctx| app.update_ui(ctx))
}
