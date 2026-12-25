//! Game controllers.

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
    app.session.system.as_ref().unwrap().bus().input().buttons
}

#[test]
fn a_controller_presses_console_buttons_with_the_keyboard() {
    let (directory, mut app) = player_app("pad-buttons");
    app.input.gamepads.fake = Some((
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
    let key = app.input.controls.bindings.key(Control::B);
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
    app.input.controls.open = true;
    focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), 0);
    // Nor behind the home screen.
    app.input.controls.open = false;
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
    app.input.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    let ctx = egui::Context::default();
    app.set_controls_open(true, &ctx);
    focused_frame(&ctx, &mut app);
    let output = focused_frame(&ctx, &mut app);
    // The pad's own names: Sound is on the Xbox pad's LB by default.
    assert!(visible_text_position(&output, "Controller").is_some());

    // Choose Sound's controller cell, then press the pad's Y (North).
    click_text(&ctx, &mut app, &output, "LB");
    assert_eq!(app.input.controls.rebinding_pad, Some(Control::Sound));
    app.input.gamepads.fake_pressed = vec![Button::North];
    focused_frame(&ctx, &mut app);
    assert_eq!(app.input.controls.rebinding_pad, None);
    assert_eq!(app.input.controls.pad.button(Control::Sound), Some(Button::North));
    assert_eq!(
        app.input.controls.pad.button(Control::D),
        Some(Button::LeftTrigger),
        "swapped"
    );
    assert_eq!(app.input.controls.notice, "Sound is Y; D was moved to LB.");
    let saved =
        crate::gamepad::PadBindings::load(&directory.join(crate::gamepad::FILE_NAME)).unwrap();
    assert_eq!(saved, *app.input.controls.pad);

    // Holding the pad's Y lights the Sound row, though game input is off.
    app.input.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![Button::North]));
    focused_frame(&ctx, &mut app);
    assert_eq!(console_buttons(&app), 0, "the game gets nothing while open");
    assert_eq!(app.held_controls(&ctx), Control::Sound.mask());

    // Unassign, and Esc cancels a wait.
    app.input.controls.rebinding_pad = Some(Control::Menu);
    let output = focused_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, &output, "Unassign");
    assert_eq!(app.input.controls.pad.button(Control::Menu), None);
    app.input.controls.rebinding_pad = Some(Control::B);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    assert_eq!(app.input.controls.rebinding_pad, None);
    assert_eq!(app.input.controls.pad.button(Control::B), Some(Button::East));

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
    app.input.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    let ctx = egui::Context::default();
    app.set_controls_open(true, &ctx);
    focused_frame(&ctx, &mut app);
    let output = focused_frame(&ctx, &mut app);
    // A press already queued when the cell is clicked does not bind.
    app.input.gamepads.fake_pressed = vec![Button::North];
    click_text(&ctx, &mut app, &output, "LB");
    assert_eq!(app.input.controls.rebinding_pad, Some(Control::Sound));
    assert_eq!(
        app.input.controls.pad.button(Control::Sound),
        Some(Button::LeftTrigger)
    );

    // Nor does one made in another app.
    app.input.gamepads.fake_pressed = vec![Button::North];
    let unfocused = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        focused: false,
        ..Default::default()
    };
    let _ = ctx.run(unfocused, |ctx| app.update_ui(ctx));
    assert_eq!(app.input.controls.rebinding_pad, Some(Control::Sound));

    // Taking a button from a control whose own was empty says so.
    app.input.controls.rebinding_pad = Some(Control::Power);
    app.input.gamepads.fake_pressed = vec![Button::South];
    focused_frame(&ctx, &mut app);
    assert_eq!(app.input.controls.pad.button(Control::Power), Some(Button::South));
    assert_eq!(app.input.controls.pad.button(Control::A), None);
    assert_eq!(
        app.input.controls.notice,
        "Power is A; A now has no controller button."
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_right_stick_moves_a_stylus_cursor_and_rb_taps() {
    use gilrs::Button;
    let (directory, mut app) = player_app("pad-stylus");
    app.input.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    let ctx = egui::Context::default();
    settled(&ctx, &mut app);
    let stylus = |app: &DesktopApp| app.session.system.as_ref().unwrap().bus().input().stylus;
    let cell = |x: u32, y: u32| {
        let mut input = gc_core::bus::InputState::default();
        input.set_stylus_pixel(x, y);
        input.stylus
    };

    // Lean right for a few frames: the cursor leaves the centre.
    app.input.gamepads.fake_stick = (1.0, 0.0);
    for _ in 0..10 {
        focused_frame(&ctx, &mut app);
    }
    app.input.gamepads.fake_stick = (0.0, 0.0);
    focused_frame(&ctx, &mut app);
    let (x, y) = app.input.pad_cursor.pixel().unwrap();
    assert!(x > 100 && y == 80, "{x},{y}");
    assert_eq!(stylus(&app), None, "moving does not touch");

    // RB touches at the cursor; letting go lifts it.
    app.input.gamepads.fake = Some((
        "Xbox Wireless Controller".to_owned(),
        vec![Button::RightTrigger],
    ));
    focused_frame(&ctx, &mut app);
    assert_eq!(stylus(&app), cell(x, y));
    app.input.gamepads.fake = Some(("Xbox Wireless Controller".to_owned(), vec![]));
    focused_frame(&ctx, &mut app);
    assert_eq!(stylus(&app), None);

    // A tap button bound to a console control presses that instead.
    app.input.controls.pad.bind(Control::B, Button::RightTrigger);
    app.input.gamepads.fake = Some((
        "Xbox Wireless Controller".to_owned(),
        vec![Button::RightTrigger],
    ));
    focused_frame(&ctx, &mut app);
    assert_eq!(stylus(&app), None);
    assert_eq!(console_buttons(&app), button::B);
    let _ = fs::remove_dir_all(directory);
}

fn settled(ctx: &egui::Context, app: &mut DesktopApp) {
    for _ in 0..4 {
        focused_frame(ctx, app);
    }
}

#[test]
fn the_mouse_wins_over_a_pad_tap_and_focus_loss_lifts_it() {
    use gilrs::Button;
    let (directory, mut app) = player_app("pad-stylus-mouse");
    let pad = |buttons: Vec<Button>| Some(("Xbox Wireless Controller".to_owned(), buttons));
    app.input.gamepads.fake = pad(vec![]);
    let ctx = egui::Context::default();
    settled(&ctx, &mut app);
    let stylus = |app: &DesktopApp| app.session.system.as_ref().unwrap().bus().input().stylus;

    // A tap while the cursor is hidden only shows it.
    app.input.gamepads.fake = pad(vec![Button::RightThumb]);
    focused_frame(&ctx, &mut app);
    assert_eq!(stylus(&app), None, "no unseen tap");
    assert!(!app.input.pad_touching);
    app.input.gamepads.fake = pad(vec![]);
    focused_frame(&ctx, &mut app);
    // Pressing the stick (R3) then touches at the cursor.
    app.input.gamepads.fake = pad(vec![Button::RightThumb]);
    focused_frame(&ctx, &mut app);
    assert!(stylus(&app).is_some());
    assert!(app.input.pad_touching);

    // The mouse on the screen takes over while it is down.
    let rect = app.display.screen_rect.unwrap();
    let corner = rect.min + Vec2::splat(1.0);
    let pointer = |pressed| {
        vec![
            egui::Event::PointerMoved(corner),
            egui::Event::PointerButton {
                pos: corner,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    ui_frame(&ctx, &mut app, pointer(true));
    let mut corner_cell = gc_core::bus::InputState::default();
    corner_cell.set_stylus_pixel(0, 0);
    assert_eq!(stylus(&app), corner_cell.stylus);
    assert!(
        !app.input.pad_touching,
        "the ring does not fill for a mouse touch"
    );
    ui_frame(&ctx, &mut app, pointer(false));
    assert!(app.input.pad_touching, "the held pad tap resumes");

    // Losing focus lifts it.
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        focused: false,
        ..Default::default()
    };
    let _ = ctx.run(input, |ctx| app.update_ui(ctx));
    assert_eq!(stylus(&app), None);
    assert!(!app.input.pad_touching);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_game_can_keep_its_own_controls() {
    use gilrs::Button;
    let directory = test_directory("input-profile");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
    let (beta, _) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
    app.insert_cart_file(0, &alpha).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.input.controls.cart.as_ref().map(|(crc, _)| *crc),
        Some(alpha_crc)
    );
    assert!(!app.input.controls.profile);

    // Alpha gets a profile, then a binding of its own.
    app.set_game_profile(true);
    let dir = input_profile::profile_dir(&directory.join("controls.txt"), alpha_crc);
    assert!(app.input.controls.profile && dir.join("controls.txt").is_file());
    app.input.controls
        .bindings
        .bind(Control::A, egui::Key::Q)
        .unwrap();
    app.save_controls();
    app.input.controls.pad.bind(Control::A, Button::RightTrigger);
    app.save_pad_bindings();

    // Beta has none, so it uses the usual bindings.
    app.insert_cart_file(0, &beta).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.input.controls.profile);
    assert_ne!(app.input.controls.bindings.key(Control::A), egui::Key::Q);
    assert_eq!(app.input.controls.pad.button(Control::A), Some(Button::South));

    // Back to Alpha: its profile comes back from disk.
    app.insert_cart_file(0, &alpha).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert!(app.input.controls.profile);
    assert_eq!(app.input.controls.bindings.key(Control::A), egui::Key::Q);
    assert_eq!(
        app.input.controls.pad.button(Control::A),
        Some(Button::RightTrigger)
    );

    // Turning it off deletes it and goes back to the usual bindings.
    app.set_game_profile(false);
    assert!(!app.input.controls.profile && !dir.exists());
    assert_ne!(app.input.controls.bindings.key(Control::A), egui::Key::Q);

    // A profile deleted outside the app can still be turned off.
    app.set_game_profile(true);
    fs::remove_dir_all(&dir).unwrap();
    app.set_game_profile(false);
    assert!(!app.input.controls.profile, "{}", app.input.controls.notice);

    // Straight from one profiled game to another, and a cart in slot 2.
    let (gamma, gamma_crc) = write_cart(&directory, "gamma.tgc", b"GAMMA    ", 0x33);
    app.set_game_profile(true);
    app.input.controls
        .bindings
        .bind(Control::A, egui::Key::Q)
        .unwrap();
    app.save_controls();
    app.eject_cart(0);
    app.insert_cart_file(1, &gamma).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(
        app.input.controls.cart.as_ref().map(|(crc, _)| *crc),
        Some(gamma_crc)
    );
    app.set_game_profile(true);
    app.input.controls
        .bindings
        .bind(Control::A, egui::Key::W)
        .unwrap();
    app.save_controls();
    app.eject_cart(1);
    app.insert_cart_file(0, &alpha).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.input.controls.bindings.key(Control::A), egui::Key::Q);
    app.eject_cart(0);
    app.insert_cart_file(1, &gamma).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.input.controls.bindings.key(Control::A), egui::Key::W);

    // Ejecting the cartridge goes back to the usual bindings.
    app.eject_cart(1);
    app.insert_cart_file(0, &alpha).unwrap();
    ui_frame(&ctx, &mut app, vec![]);
    assert!(app.input.controls.profile);
    app.eject_cart(0);
    ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.input.controls.profile && app.input.controls.cart.is_none());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn help_lists_the_keyboard_shortcuts() {
    let (directory, mut app) = player_app("hotkeys");
    app.hotkeys.open = true;
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in [
        "Keyboard shortcuts",
        "Ctrl+O",
        "Run or pause",
        "Slow motion on or off",
        "Console controls",
    ] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    let _ = fs::remove_dir_all(directory);
}
