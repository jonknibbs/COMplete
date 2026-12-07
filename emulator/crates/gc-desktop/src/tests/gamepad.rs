//! Game controllers (PLAN item 32).

use super::*;

fn player_app(name: &str) -> (PathBuf, DesktopApp) {
    let directory = test_directory(name);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    (directory, app)
}

fn focused_frame(ctx: &egui::Context, app: &mut DesktopApp) -> egui::FullOutput {
    ui_frame(ctx, app, vec![])
}

fn console_buttons(app: &DesktopApp) -> u16 {
    app.system.as_ref().unwrap().bus().input().buttons
}

#[test]
fn a_controller_presses_console_buttons_with_the_keyboard() {
    let (directory, mut app) = player_app("pad-buttons");
    app.gamepads.fake = Some((
        "Test Pad".to_owned(),
        vec![gilrs::Button::South, gilrs::Button::DPadLeft],
    ));
    let ctx = egui::Context::default();
    let output = focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), button::A | button::LEFT);
    // The status bar names the pad.
    assert!(
        visible_text_position(
            &output,
            &format!("{} Test Pad", egui_phosphor::regular::JOYSTICK)
        )
        .is_some()
    );

    // Held keys and pad buttons add up.
    let key = app.controls.bindings.key(Control::B);
    ui_frame(&ctx, &mut app, vec![key_event(key, true)]);
    assert_eq!(console_buttons(&app), button::A | button::LEFT | button::B);
    ui_frame(&ctx, &mut app, vec![key_event(key, false)]);

    // Not while the window is in the background.
    let unfocused = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        focused: false,
        ..Default::default()
    };
    let _ = ctx.run(unfocused, |ctx| app.update_ui(ctx));
    assert_eq!(console_buttons(&app), 0);
    // Nor while the Controls window is open.
    focused_frame(&ctx, &mut app);
    app.controls.open = true;
    focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), 0);
    // Nor behind the home screen.
    app.controls.open = false;
    focused_frame(&ctx, &mut app);
    assert_ne!(console_buttons(&app), 0);
    app.toggle_library();
    focused_frame(&ctx, &mut app);
    assert!(app.library.open);
    assert_eq!(console_buttons(&app), 0);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn controller_news_does_not_hide_other_messages() {
    assert!(crate::gamepad::is_news("Controller connected: Pad"));
    assert!(!crate::gamepad::is_news(
        "Could not load the last used BIOS"
    ));
}

#[test]
fn the_controls_window_binds_controller_buttons_and_previews_them() {
    use gilrs::Button;
    let (directory, mut app) = player_app("pad-binding");
    app.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    let ctx = egui::Context::default();
    app.set_controls_open(true, &ctx);
    focused_frame(&ctx, &mut app);
    let output = focused_frame(&ctx, &mut app);
    // The pad's own names: Sound is on the Xbox pad's LB by default.
    assert!(visible_text_position(&output, "Controller").is_some());

    // Choose Sound's controller cell, then press the pad's Y (North).
    click_text(&ctx, &mut app, &output, "LB");
    assert_eq!(app.controls.rebinding_pad, Some(Control::Sound));
    app.gamepads.fake_pressed = vec![Button::North];
    focused_frame(&ctx, &mut app);
    assert_eq!(app.controls.rebinding_pad, None);
    assert_eq!(app.controls.pad.button(Control::Sound), Some(Button::North));
    assert_eq!(
        app.controls.pad.button(Control::D),
        Some(Button::LeftTrigger),
        "swapped"
    );
    assert_eq!(app.controls.notice, "Sound is Y; D was moved to LB.");
    let saved =
        crate::gamepad::PadBindings::load(&directory.join(crate::gamepad::FILE_NAME)).unwrap();
    assert_eq!(saved, *app.controls.pad);

    // Holding the pad's Y lights the Sound row, though game input is off.
    app.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![Button::North]));
    focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), 0, "the game gets nothing while open");
    assert_eq!(app.held_controls(&ctx), Control::Sound.mask());

    // Unassign, and Esc cancels a wait.
    app.controls.rebinding_pad = Some(Control::Menu);
    let output = focused_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, &output, "Unassign");
    assert_eq!(app.controls.pad.button(Control::Menu), None);
    app.controls.rebinding_pad = Some(Control::B);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    assert_eq!(app.controls.rebinding_pad, None);
    assert_eq!(app.controls.pad.button(Control::B), Some(Button::East));

    // Closed again, the new binding plays.
    app.set_controls_open(false, &ctx);
    focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), Control::Sound.mask());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn only_presses_after_the_click_and_while_focused_bind() {
    use gilrs::Button;
    let (directory, mut app) = player_app("pad-capture");
    app.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    let ctx = egui::Context::default();
    app.set_controls_open(true, &ctx);
    focused_frame(&ctx, &mut app);
    let output = focused_frame(&ctx, &mut app);
    // A press already queued when the cell is clicked does not bind.
    app.gamepads.fake_pressed = vec![Button::North];
    click_text(&ctx, &mut app, &output, "LB");
    assert_eq!(app.controls.rebinding_pad, Some(Control::Sound));
    assert_eq!(
        app.controls.pad.button(Control::Sound),
        Some(Button::LeftTrigger)
    );

    // Nor does one made in another app.
    app.gamepads.fake_pressed = vec![Button::North];
    let unfocused = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        focused: false,
        ..Default::default()
    };
    let _ = ctx.run(unfocused, |ctx| app.update_ui(ctx));
    assert_eq!(app.controls.rebinding_pad, Some(Control::Sound));

    // Taking a button from a control whose own was empty says so.
    app.controls.rebinding_pad = Some(Control::Power);
    app.gamepads.fake_pressed = vec![Button::South];
    focused_frame(&ctx, &mut app);
    assert_eq!(app.controls.pad.button(Control::Power), Some(Button::South));
    assert_eq!(app.controls.pad.button(Control::A), None);
    assert_eq!(
        app.controls.notice,
        "Power is A; A now has no controller button."
    );
    let _ = fs::remove_dir_all(directory);
}
