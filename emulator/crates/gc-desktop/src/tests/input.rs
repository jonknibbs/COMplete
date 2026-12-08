//! Stylus, touch grid, the controls window and debugger keys.

use super::*;

#[test]
fn stylus_is_released_when_main_window_loses_focus() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("stylus-focus").join("settings"));
    app.display.screen_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        Vec2::new(200.0, 160.0),
    ));
    let pos = egui::pos2(50.0, 50.0);
    let input = egui::RawInput {
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.update_stylus(ctx));
    assert!(
        app.session
            .system
            .as_ref()
            .unwrap()
            .bus()
            .input()
            .stylus
            .is_some()
    );

    let input = egui::RawInput {
        focused: false,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.update_stylus(ctx));
    assert_eq!(
        app.session.system.as_ref().unwrap().bus().input().stylus,
        None
    );
}

#[test]
fn touch_grid_uses_transparent_dark_gray() {
    let ctx = egui::Context::default();
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        crate::stylus::paint_touch_grid(
            &painter,
            egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 160.0)),
            Some((0, 0)),
            Some((1, 1)),
        );
    });

    let mut fills = Vec::new();
    let mut lines = 0;
    for shape in output.shapes {
        match shape.shape {
            egui::Shape::Rect(rect) => fills.push(rect.fill),
            egui::Shape::LineSegment { stroke, .. } => {
                assert_eq!(
                    stroke.color,
                    egui::Color32::from_rgba_unmultiplied(48, 48, 48, 150)
                );
                lines += 1;
            }
            _ => {}
        }
    }
    assert_eq!(
        fills,
        [
            egui::Color32::from_rgba_unmultiplied(48, 48, 48, 36),
            egui::Color32::from_rgba_unmultiplied(48, 48, 48, 96),
        ]
    );
    assert_eq!(lines, GRID_COLUMNS + GRID_ROWS + 2);
}

#[test]
fn touch_grid_shortcut_persists_without_changing_emulation() {
    let directory = test_directory("touch-grid");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let framebuffer = app.session.system.as_ref().unwrap().framebuffer().to_vec();
    let ctx = egui::Context::default();

    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, true)]);
    assert!(app.settings.show_touch_grid);
    assert_eq!(
        app.session.system.as_ref().unwrap().framebuffer().as_ref(),
        framebuffer.as_slice()
    );
    assert!(
        DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .show_touch_grid
    );

    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, false)]);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F3, true)]);
    assert!(!app.settings.show_touch_grid);
    assert!(
        !DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .show_touch_grid
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn touch_grid_can_be_toggled_from_view_menu() {
    let directory = test_directory("touch-grid-menu");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let ctx = egui::Context::default();

    let output = ui_frame(&ctx, &mut app, vec![]);
    let _ = click_text(&ctx, &mut app, &output, "Video");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Show touch grid (F3)").is_some());
    click_text(&ctx, &mut app, &output, "Show touch grid (F3)");

    assert!(app.settings.show_touch_grid);
    assert!(
        DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .show_touch_grid
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn controls_window_scrolls_on_a_small_display() {
    let directory = test_directory("small-window");
    let mut app = test_app(directory.join("controls.txt"));
    app.input.controls.open = true;
    let ctx = egui::Context::default();
    let size = Vec2::new(800.0, 400.0);
    let mut output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    if visible_text_position(&output, "Close").is_none() {
        let pos = visible_text_position(&output, crate::input::CONTROLS_HELP)
            .expect("controls instructions should be visible");
        let _ = ui_frame_at_size(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)], size);
        for _ in 0..5 {
            output = ui_frame_at_size(
                &ctx,
                &mut app,
                vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -600.0),
                    modifiers: egui::Modifiers::NONE,
                }],
                size,
            );
        }
    }
    assert!(
        visible_text_position(&output, "Close").is_some(),
        "the close button should be reachable in a small window"
    );
}

#[test]
fn controls_window_remaps_swaps_saves_and_restores_defaults() {
    let directory = test_directory("controls");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let ctx = egui::Context::default();

    let _ = ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(
        &ctx,
        &mut app,
        vec![
            key_event(egui::Key::Z, true),
            key_event(egui::Key::ArrowUp, true),
        ],
    );
    assert_eq!(buttons(&app), button::A | button::UP);

    let _ = click_menu_item(&ctx, &mut app, &output, "Input", "Controls…");
    assert!(app.input.controls.open);
    assert_eq!(buttons(&app), 0);
    let output = ui_frame(
        &ctx,
        &mut app,
        vec![
            key_event(egui::Key::Z, false),
            key_event(egui::Key::ArrowUp, false),
        ],
    );
    let output = click_text(&ctx, &mut app, &output, "Z");
    assert_eq!(app.input.controls.rebinding, Some(Control::A));
    assert_eq!(
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        Duration::ZERO,
        "the capture prompt should repaint even when emulation is paused"
    );
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Press a key...").is_some());
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert_eq!(app.input.controls.rebinding, Some(Control::A));
    assert!(!app.session.running);
    assert!(app.input.controls.notice.contains("reserved"));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
    assert_eq!(app.input.controls.rebinding, None);
    assert_eq!(app.input.controls.bindings.key(Control::A), egui::Key::X);
    assert_eq!(app.input.controls.bindings.key(Control::B), egui::Key::Z);
    assert_eq!(
        KeyBindings::load(&path).unwrap(),
        *app.input.controls.bindings
    );
    assert_eq!(
        *test_app(path.clone()).input.controls.bindings,
        *app.input.controls.bindings
    );
    assert_eq!(buttons(&app), 0);

    let _ = click_text(&ctx, &mut app, &output, "Z");
    assert_eq!(app.input.controls.rebinding, Some(Control::B));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    assert_eq!(app.input.controls.rebinding, None);
    assert_eq!(app.input.controls.bindings.key(Control::B), egui::Key::Z);
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, false)]);
    let _ = click_text(&ctx, &mut app, &output, "Close");
    assert!(!app.input.controls.open);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
    assert_eq!(buttons(&app), 0, "a held remapping key must not leak");
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, false)]);
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::X, true)]);
    assert_eq!(buttons(&app), button::A);
    let output = click_menu_item(&ctx, &mut app, &output, "Input", "Controls…");
    let output = click_text(&ctx, &mut app, &output, "Restore defaults");
    assert_eq!(*app.input.controls.bindings, KeyBindings::default());
    assert_eq!(KeyBindings::load(&path).unwrap(), KeyBindings::default());
    let _ = click_text(&ctx, &mut app, &output, "Close");
    assert!(!app.input.controls.open);

    fs::remove_file(path).unwrap();
    fs::remove_file(directory.join(crate::gamepad::FILE_NAME)).unwrap();
    fs::remove_dir(directory).unwrap();
}

#[test]
fn debugger_shortcuts_still_work_and_do_not_repeat() {
    let directory = test_directory("shortcuts");
    let mut app = test_app(directory.join("controls.txt"));
    let system = app.session.system.take();
    let ctx = egui::Context::default();
    let _ = ui_frame(&ctx, &mut app, vec![]);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert!(app.session.running);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert!(app.session.running, "holding F5 must not toggle repeatedly");
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert!(!app.session.running);

    app.session.system = system;
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    let cycles = app.session.system.as_ref().unwrap().cycles();
    assert!(cycles > 0, "F10 must execute one instruction");
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    assert_eq!(app.session.system.as_ref().unwrap().cycles(), cycles);
    app.session.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
    assert_eq!(
        app.session.system.as_ref().unwrap().cpu().pc,
        gc_core::cpu::RESET_PC
    );
}

#[test]
fn debugger_text_focus_blocks_game_and_debugger_keys() {
    let directory = test_directory("focus");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    app.session.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
    let _ = ui_frame(&ctx, &mut app, vec![]);
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("breakpoint_input")));
    let _ = ui_frame(&ctx, &mut app, vec![]);
    assert!(ctx.wants_keyboard_input());

    let _ = ui_frame(
        &ctx,
        &mut app,
        vec![
            key_event(egui::Key::Z, true),
            egui::Event::Text("z".to_owned()),
            key_event(egui::Key::F5, true),
            key_event(egui::Key::F10, true),
            key_event(egui::Key::F2, true),
        ],
    );
    assert_eq!(app.debugger.breakpoint_input, "z");
    assert_eq!(buttons(&app), 0);
    assert!(!app.session.running);
    assert_eq!(app.session.system.as_ref().unwrap().cpu().pc, 0x4321);
    assert_eq!(app.session.system.as_ref().unwrap().cycles(), 0);

    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Enter, true)]);
    assert!(!ctx.wants_keyboard_input());
    assert_eq!(
        buttons(&app),
        0,
        "Enter must not reach the game on focus loss"
    );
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

/// Runs frames until the layout settles (the side panels size themselves
/// over the first frames), returning the last output.
fn settled_frame(ctx: &egui::Context, app: &mut DesktopApp) -> egui::FullOutput {
    let mut output = ui_frame(ctx, app, vec![]);
    for _ in 0..3 {
        output = ui_frame(ctx, app, vec![]);
    }
    output
}

fn stylus(app: &DesktopApp) -> Option<(u8, u8)> {
    app.session.system.as_ref().unwrap().bus().input().stylus
}

/// A tap on the screen and back off it, checking it touched.
fn tap_touches(ctx: &egui::Context, app: &mut DesktopApp, pos: egui::Pos2) -> bool {
    ui_frame(ctx, app, press(pos, true));
    let touched = stylus(app).is_some();
    ui_frame(ctx, app, press(pos, false));
    assert_eq!(stylus(app), None, "releasing lifts the stylus");
    touched
}

#[test]
fn choosing_a_menu_item_over_the_screen_does_not_touch_it() {
    let directory = test_directory("menu-over-screen");
    let mut app = test_app(directory.join("controls.txt"));
    app.session.running = false;
    let ctx = egui::Context::default();
    let output = settled_frame(&ctx, &mut app);
    let screen = app.display.screen_rect.expect("the screen is shown");
    assert!(
        tap_touches(&ctx, &mut app, screen.center()),
        "a plain tap touches"
    );

    // Open View and press an item that lies over the screen.
    click_text(&ctx, &mut app, &output, "Video");
    // The menu is drawn from the frame after the click.
    let output = ui_frame(&ctx, &mut app, vec![]);
    let item = visible_text_position(&output, "Colour packs").expect("View menu is open");
    assert!(
        screen.contains(item),
        "the item {item:?} is over the screen {screen:?}"
    );
    ui_frame(&ctx, &mut app, press(item, true));
    assert_eq!(stylus(&app), None, "pressing a menu item is not a tap");
    ui_frame(&ctx, &mut app, press(item, false));
    assert_eq!(stylus(&app), None, "releasing on a menu item is not a tap");
}

#[test]
fn a_click_that_closes_a_menu_does_not_touch_the_screen() {
    let directory = test_directory("menu-dismiss");
    let mut app = test_app(directory.join("controls.txt"));
    app.session.running = false;
    let ctx = egui::Context::default();
    let output = settled_frame(&ctx, &mut app);
    let screen = app.display.screen_rect.expect("the screen is shown");
    // Somewhere on the screen away from the View menu.
    let spot = egui::pos2(screen.right() - 20.0, screen.bottom() - 20.0);

    click_text(&ctx, &mut app, &output, "Video");
    ui_frame(&ctx, &mut app, vec![]);
    assert!(
        !tap_touches(&ctx, &mut app, spot),
        "the dismissing click is not a tap"
    );
    // The closed menu's layer counts as visible for one more frame.
    ui_frame(&ctx, &mut app, vec![]);
    assert!(tap_touches(&ctx, &mut app, spot), "the next tap touches");
}

#[test]
fn a_press_that_starts_off_the_screen_does_not_touch_it_when_dragged_on() {
    let directory = test_directory("drag-onto-screen");
    let mut app = test_app(directory.join("controls.txt"));
    app.session.running = false;
    let ctx = egui::Context::default();
    settled_frame(&ctx, &mut app);
    let screen = app.display.screen_rect.expect("the screen is shown");
    let outside = egui::pos2(screen.left() + 10.0, screen.bottom() + 5.0);
    ui_frame(&ctx, &mut app, press(outside, true));
    ui_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(screen.center())],
    );
    assert_eq!(stylus(&app), None);
    ui_frame(&ctx, &mut app, press(screen.center(), false));
}

#[test]
fn the_stylus_follows_the_picture_inside_the_device_frame() {
    let directory = test_directory("frame-stylus");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.settings.device_frame = true;
    let ctx = egui::Context::default();
    settled_frame(&ctx, &mut app);
    let screen = app.display.screen_rect.unwrap();
    let body = crate::screen_frame::body_rect(screen);
    assert!(body.width() > screen.width() * 1.5, "the frame is drawn");
    let cell = |x: u32, y: u32| {
        let mut input = InputState::default();
        input.set_stylus_pixel(x, y);
        input.stylus
    };
    // Just inside the picture's corners: the corner cells.
    let inset = Vec2::splat(screen.width() / SCREEN_WIDTH as f32 * 0.5);
    ui_frame(&ctx, &mut app, press(screen.min + inset, true));
    assert_eq!(stylus(&app), cell(0, 0));
    ui_frame(&ctx, &mut app, press(screen.min + inset, false));
    ui_frame(&ctx, &mut app, press(screen.max - inset, true));
    assert_eq!(
        stylus(&app),
        cell(SCREEN_WIDTH as u32 - 1, SCREEN_HEIGHT as u32 - 1)
    );
    ui_frame(&ctx, &mut app, press(screen.max - inset, false));
    // The frame itself is not the touch screen.
    let on_frame = egui::pos2((body.min.x + screen.min.x) / 2.0, screen.center().y);
    assert!(!tap_touches(&ctx, &mut app, on_frame));
    let _ = fs::remove_dir_all(directory);
}
