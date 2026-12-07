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
    app.gamepads.fake = Some(("Test Pad".to_owned(), button::A | button::LEFT));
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
