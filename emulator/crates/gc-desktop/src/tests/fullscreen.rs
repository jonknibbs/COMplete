//! Fullscreen, its hiding bars and cursor, and screen scaling (PLAN item 29).

use super::*;
use crate::fullscreen::Chrome;

const SIZE: Vec2 = Vec2::new(1100.0, 720.0);

fn player_app(name: &str) -> (PathBuf, DesktopApp) {
    let directory = test_directory(name);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    (directory, app)
}

fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

fn press(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn sent_fullscreen(output: &egui::FullOutput) -> Option<bool> {
    output.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .find_map(|command| match command {
            egui::ViewportCommand::Fullscreen(on) => Some(*on),
            _ => None,
        })
}

#[test]
fn scaling_modes_place_the_screen() {
    let area = egui::Rect::from_min_size(egui::pos2(0.0, 20.0), Vec2::new(1000.0, 600.0));
    // 600 / 160 = 3.75 limits it; 1000 / 200 = 5 has room.
    let fit = screen_rect_in(area, ScreenScaling::Fit, 1.0);
    assert_eq!(fit.size(), Vec2::new(750.0, 600.0));
    assert_eq!(fit.min, egui::pos2(125.0, 20.0), "centred");

    let integer = screen_rect_in(area, ScreenScaling::Integer, 1.0);
    assert_eq!(integer.size(), Vec2::new(600.0, 480.0), "3x");
    assert_eq!(integer.min, egui::pos2(200.0, 80.0), "centred both ways");
    // At 200% the area is 2000x1200 device pixels: 7x fits.
    let hidpi = screen_rect_in(area, ScreenScaling::Integer, 2.0);
    assert_eq!(hidpi.size() * 2.0, Vec2::new(1400.0, 1120.0));
    // At 150%, 3.75 * 1.5 = 5.625: 5x.
    let odd = screen_rect_in(area, ScreenScaling::Integer, 1.5);
    assert_eq!(odd.size() * 1.5, Vec2::new(1000.0, 800.0));
    assert_eq!(
        odd.min * 1.5,
        (odd.min * 1.5).round(),
        "starts on a device pixel"
    );

    assert_eq!(screen_rect_in(area, ScreenScaling::Stretch, 1.0), area);

    // Too small for 1:1: native size from the top-left.
    let tiny = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), Vec2::new(100.0, 100.0));
    for scaling in ScreenScaling::ALL {
        let rect = screen_rect_in(tiny, scaling, 1.0);
        assert_eq!(
            rect,
            egui::Rect::from_min_size(tiny.min, Vec2::new(200.0, 160.0))
        );
    }
    // At 150% one device pixel per console pixel would be under 1:1, so
    // Integer uses two.
    let rect = screen_rect_in(tiny, ScreenScaling::Integer, 1.5);
    assert_eq!(rect.size() * 1.5, Vec2::new(400.0, 320.0));
}

#[test]
fn scaling_is_chosen_from_the_video_menu_and_saved() {
    let (directory, mut app) = player_app("scaling-menu");
    let ctx = egui::Context::default();
    let output = open_menu_at_size(&ctx, &mut app, "Video", "Scaling", SIZE);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Scaling", SIZE);
    click_text(&ctx, &mut app, &output, "Integer");
    assert_eq!(app.settings.scaling, ScreenScaling::Integer);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert_eq!(saved.scaling, ScreenScaling::Integer);

    // The screen eases into its new place over a few frames.
    ui_frame(&ctx, &mut app, vec![]);
    assert!(app.display.screen_move.moving());
    while app.display.screen_move.moving() {
        ui_frame(&ctx, &mut app, vec![]);
    }
    let screen = app.display.screen_rect.unwrap();
    assert_eq!(
        screen.width() % SCREEN_WIDTH as f32,
        0.0,
        "a whole multiple"
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn fullscreen_hides_the_bars_and_cursor_until_the_mouse_moves() {
    let (directory, mut app) = player_app("fullscreen");
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let windowed = app.display.screen_rect.unwrap();
    assert_eq!(app.display.chrome, Chrome::Docked);

    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F11, true)]);
    assert!(app.display.fullscreen.on);
    assert_eq!(sent_fullscreen(&output), Some(true));
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F11, false)]);

    // Just after entering, the bars show over the picture so the way back
    // is clear; the picture fills the display's height.
    let mut output = ui_frame(&ctx, &mut app, vec![]);
    for _ in 0..2 {
        output = ui_frame(&ctx, &mut app, vec![]);
    }
    assert_eq!(app.display.chrome, Chrome::Overlay);
    assert!(visible_text_position(&output, "File").is_some());
    let screen = app.display.screen_rect.unwrap();
    assert_eq!(screen.height(), SIZE.y, "uses the whole display");
    assert!(screen.height() > windowed.height());
    assert_eq!(screen.center().x, SIZE.x / 2.0);

    // The stylus still reaches the screen while the bars show.
    let centre = screen.center();
    ui_frame(&ctx, &mut app, press(centre, true));
    assert!(app.session.system.as_ref().unwrap().bus().input().stylus.is_some());
    ui_frame(&ctx, &mut app, press(centre, false));

    // Mouse still: bars and cursor go; the picture stays put.
    app.display.fullscreen.forget_motion();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.display.chrome, Chrome::Hidden);
    assert!(visible_text_position(&output, "File").is_none());
    assert!(visible_text_position(&output, "Emu").is_none());
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::None);
    assert_eq!(app.display.screen_rect.unwrap(), screen);

    // Moving the mouse over the picture brings back only the cursor, so
    // the screen's top rows can still be tapped.
    let top_row = egui::pos2(centre.x, screen.top() + crate::fullscreen::EDGE + 2.0);
    let output = ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(top_row)]);
    assert_eq!(app.display.chrome, Chrome::Hidden);
    assert_ne!(output.platform_output.cursor_icon, egui::CursorIcon::None);
    ui_frame(&ctx, &mut app, press(top_row, true));
    assert_eq!(
        app.session.system
            .as_ref()
            .unwrap()
            .bus()
            .input()
            .stylus
            .map(|(_, row)| row),
        Some(0),
        "the top touch row is reachable"
    );
    ui_frame(&ctx, &mut app, press(top_row, false));

    // The display's top edge calls the bars up; they stay while the mouse
    // is on them.
    let edge = egui::pos2(centre.x, 1.0);
    ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(edge)]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.display.chrome, Chrome::Overlay);
    let file = visible_text_position(&output, "File").expect("menu bar shows");
    app.display.fullscreen.forget_motion();
    ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(file)]);
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.display.chrome, Chrome::Overlay, "kept while over the bar");

    // Alt+Enter leaves, without pressing the Menu button bound to Enter.
    let output = ui_frame(
        &ctx,
        &mut app,
        vec![key(egui::Key::Enter, true, egui::Modifiers::ALT)],
    );
    assert!(!app.display.fullscreen.on);
    assert_eq!(sent_fullscreen(&output), Some(false));
    assert_eq!(buttons(&app), 0, "Alt+Enter is not the Menu button");
    ui_frame(
        &ctx,
        &mut app,
        vec![key(egui::Key::Enter, false, egui::Modifiers::ALT)],
    );
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.display.chrome, Chrome::Docked);

    // Esc leaves too.
    app.apply_toolbar_request(&ctx, ToolbarRequest::SetFullscreen(true));
    assert!(app.display.fullscreen.on);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    assert!(!app.display.fullscreen.on);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_window_reporting_fullscreen_is_followed() {
    let (directory, mut app) = player_app("fullscreen-reported");
    let ctx = egui::Context::default();
    let frame = |app: &mut DesktopApp, fullscreen: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .fullscreen = Some(fullscreen);
        let _ = ctx.run(input, |ctx| app.update_ui(ctx));
    };
    // eframe restoring a fullscreen window at start.
    frame(&mut app, true);
    assert!(app.display.fullscreen.on);
    // Asking to leave is not undone while the window still says fullscreen.
    app.apply_toolbar_request(&ctx, ToolbarRequest::SetFullscreen(false));
    frame(&mut app, true);
    assert!(!app.display.fullscreen.on);
    // The OS leaving fullscreen by itself.
    frame(&mut app, false);
    app.display.fullscreen.set(&ctx, true);
    frame(&mut app, true);
    frame(&mut app, false);
    assert!(!app.display.fullscreen.on);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn closing_in_fullscreen_leaves_it_first_so_the_window_size_is_kept() {
    let (directory, mut app) = player_app("fullscreen-close");
    let ctx = egui::Context::default();
    let commands = |output: &egui::FullOutput| {
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone()
    };
    app.apply_toolbar_request(&ctx, ToolbarRequest::SetFullscreen(true));
    ui_frame(&ctx, &mut app, vec![]);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE)),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let output = ctx.run(input, |ctx| app.update_ui(ctx));
    let sent = commands(&output);
    assert!(sent.contains(&egui::ViewportCommand::CancelClose));
    assert!(sent.contains(&egui::ViewportCommand::Fullscreen(false)));
    assert!(!sent.contains(&egui::ViewportCommand::Close));
    assert!(!app.display.fullscreen.on);

    // Once the window is windowed again, it closes.
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(commands(&output).contains(&egui::ViewportCommand::Close));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        !commands(&output).contains(&egui::ViewportCommand::Close),
        "once"
    );
    let _ = fs::remove_dir_all(directory);
}
