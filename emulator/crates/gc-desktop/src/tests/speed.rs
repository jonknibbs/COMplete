//! Fast-forward, slow motion and frame advance, through the keys and the
//! Emulation menu.

use super::*;
use crate::hotkeys::Hotkey;
use crate::speed::Mode;

fn frame(app: &DesktopApp) -> u64 {
    app.session.system.as_ref().unwrap().frame()
}

fn shows(output: &egui::FullOutput, text: &str) -> bool {
    output
        .shapes
        .iter()
        .any(|shape| text_rect(&shape.shape, text).is_some())
}

/// Whether some text drawn ends with `text` (a badge after its icon).
fn shows_ending(output: &egui::FullOutput, text: &str) -> bool {
    output.shapes.iter().any(|shape| match &shape.shape {
        egui::Shape::Text(drawn) => drawn.galley.text().ends_with(text),
        _ => false,
    })
}

#[test]
fn frame_advance_pauses_and_runs_one_frame_a_press() {
    let mut app = test_app(test_directory("frame-advance").join("controls.txt"));
    let ctx = egui::Context::default();
    let key = Hotkey::FrameAdvance.key();
    let start = frame(&app);

    ui_frame(&ctx, &mut app, vec![key_event(key, true)]);
    assert_eq!(frame(&app), start + 1);
    assert!(!app.session.running);

    // Held: each key repeat is one more frame, and nothing runs between.
    let repeat = egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: true,
        modifiers: egui::Modifiers::NONE,
    };
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(frame(&app), start + 1);
    ui_frame(&ctx, &mut app, vec![repeat]);
    assert_eq!(frame(&app), start + 2);

    // While running, it pauses.
    ui_frame(&ctx, &mut app, vec![key_event(key, false)]);
    app.session.running = true;
    ui_frame(&ctx, &mut app, vec![key_event(key, true)]);
    assert!(!app.session.running);
    let paused_at = frame(&app);
    ui_frame(&ctx, &mut app, vec![key_event(key, false)]);
    assert_eq!(frame(&app), paused_at);
}

#[test]
fn fast_forward_lasts_while_its_key_is_held() {
    let mut app = test_app(test_directory("fast-forward-hold").join("controls.txt"));
    let ctx = egui::Context::default();
    let key = Hotkey::FastForward.key();
    app.session.running = true;

    let output = ui_frame(&ctx, &mut app, vec![key_event(key, true)]);
    assert_eq!(app.session.speed.mode(false), Mode::Fast);
    assert!(app.session.speed.silent(false));
    assert!(shows_ending(&output, "Fast 4×"), "the status bar shows the speed");
    assert_eq!(app.session.pacing.speed(), 4.0);

    ui_frame(&ctx, &mut app, vec![key_event(key, false)]);
    assert_eq!(app.session.speed.mode(false), Mode::Normal);
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.pacing.speed(), 1.0);
}

#[test]
fn slow_motion_and_fast_forward_switch_from_the_key_and_the_menu() {
    let mut app = test_app(test_directory("slow-motion").join("controls.txt"));
    let ctx = egui::Context::default();
    let key = Hotkey::SlowMotion.key();
    app.session.running = true;

    ui_frame(&ctx, &mut app, vec![key_event(key, true)]);
    ui_frame(&ctx, &mut app, vec![key_event(key, false)]);
    assert_eq!(app.session.speed.mode(false), Mode::Slow);
    assert_eq!(app.session.status, "Slow motion on (½×)");
    assert_eq!(app.session.pacing.speed(), 0.5);

    // Ticking Fast-forward in the menu takes over from slow motion.
    let size = Vec2::new(1100.0, 720.0);
    let output = open_menu_at_size(&ctx, &mut app, "Emulation", "Fast-forward (4×)", size);
    assert!(shows(&output, "Slow motion (½×)") && shows(&output, "Advance one frame"));
    click_text(&ctx, &mut app, &output, "Fast-forward (4×)");
    assert_eq!(app.session.speed.mode(false), Mode::Fast);
    assert_eq!(app.session.status, "Fast-forward on (4×)");

    // A link to another machine keeps normal speed.
    assert_eq!(app.session.speed.mode(true), Mode::Normal);
}

#[test]
fn a_controller_fast_forwards_on_rt_and_switches_slow_motion_on_lt() {
    use gilrs::Button;
    let mut app = test_app(test_directory("speed-pad").join("controls.txt"));
    let ctx = egui::Context::default();
    app.session.running = true;
    let pad = |held: Vec<Button>| Some(("Xbox Wireless Controller".to_owned(), held));

    app.input.gamepads.fake = pad(vec![Button::RightTrigger2]);
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.speed.mode(false), Mode::Fast);
    app.input.gamepads.fake = pad(vec![]);
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.speed.mode(false), Mode::Normal);

    // One press switches slow motion on; holding does not switch it back.
    app.input.gamepads.fake = pad(vec![Button::LeftTrigger2]);
    app.input.gamepads.fake_pressed = vec![Button::LeftTrigger2];
    ui_frame(&ctx, &mut app, vec![]);
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.speed.mode(false), Mode::Slow);
    app.input.gamepads.fake_pressed = vec![Button::LeftTrigger2];
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.speed.mode(false), Mode::Normal);

    // A trigger bound to a console control presses that control instead.
    app.input.controls.pad.bind(Control::B, Button::RightTrigger2);
    app.input.controls.pad.bind(Control::C, Button::LeftTrigger2);
    app.input.gamepads.fake = pad(vec![Button::RightTrigger2]);
    app.input.gamepads.fake_pressed = vec![Button::LeftTrigger2];
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.speed.mode(false), Mode::Normal);
    assert_ne!(buttons(&app) & Control::B.mask(), 0);
}

#[test]
fn the_speed_keys_do_nothing_without_a_machine() {
    let directory = test_directory("speed-no-machine");
    let mut app = DesktopApp::with_settings(
        None,
        "No BIOS".to_owned(),
        Ok(directory.join("controls.txt")),
    );
    app.settings.updates.check = Some(false);
    app.settings.welcome_done = true;
    assert!(!app.game_speed_available());
    let ctx = egui::Context::default();
    let events = vec![
        key_event(Hotkey::SlowMotion.key(), true),
        key_event(Hotkey::FrameAdvance.key(), true),
    ];
    ui_frame(&ctx, &mut app, events);
    assert_eq!(app.session.speed.mode(false), Mode::Normal);
    assert_ne!(app.session.status, "Slow motion on (½×)");
}
