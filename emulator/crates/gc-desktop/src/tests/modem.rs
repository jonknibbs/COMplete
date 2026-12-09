//! Tools > Modem.

use super::*;
use crate::modem_window::{screen_text, typed_text};
use gc_host::link::modem::{DIAL_FRAMES, Line};

#[test]
fn modem_window_opens_from_tools_and_takes_over_the_link_cable() {
    let ctx = egui::Context::default();
    let directory = test_directory("modem");
    let mut app = test_app(directory.join("settings"));
    app.web_link.open = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Modem…");
    assert!(app.modem.open);
    assert!(!app.web_link.open, "one device on the cable at a time");
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in [
        "On hook",
        "Hang up",
        "Line log",
        "Game.com Internet is not inserted; nothing will dial.",
    ] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Web Link PC…");
    assert!(app.web_link.open && !app.modem.open);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn modem_call_drops_when_the_machine_goes_back_in_time() {
    let directory = test_directory("modem-unplug");
    let mut app = test_app(directory.join("settings"));
    let state = app.session.system.as_ref().unwrap().save_state();
    app.modem.open = true;
    // Dial as the cart would; the mock service answers.
    let window = &mut app.modem;
    let uart = app.session.system.as_mut().unwrap().link_mut();
    window
        .link
        .modem
        .frame(b"atdt12\r", uart, &mut window.link.service);
    for _ in 0..DIAL_FRAMES {
        app.run_one_frame();
    }
    assert_eq!(
        app.modem.link.modem.line(),
        &Line::Online {
            number: "12".into()
        }
    );
    assert!(app.modem.link.service.connected());
    app.session.system.as_mut().unwrap().load_state(&state).unwrap();
    app.modem.frame_completed(app.session.system.as_mut().unwrap());
    assert_eq!(app.modem.link.modem.line(), &Line::OnHook);
    assert!(!app.modem.link.service.connected());
    assert!(app.modem.notice.as_ref().unwrap().contains("Call dropped"));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn modem_log_text() {
    assert_eq!(typed_text(b"hi\r\x08"), "hi⏎⌫");
    assert_eq!(
        screen_text(b"\x1b[2J\x1b[H\x1b[7m TITLE \x1b[0m\r\n\r\nline two\r\n"),
        " TITLE\nline two"
    );
}

#[test]
fn modem_holds_the_handshake_lines_low_only_while_plugged_in() {
    let directory = test_directory("modem-handshake");
    let mut app = test_app(directory.join("settings"));
    let lines = |app: &DesktopApp| app.session.system.as_ref().unwrap().peek(0x17) & 0x0C;
    app.run_one_frame();
    assert_eq!(lines(&app), 0x0C, "no cable: CTS and DSR float high");
    app.modem.open = true;
    app.run_one_frame();
    assert_eq!(lines(&app), 0x00, "a powered modem asserts both");
    app.modem.close();
    app.run_one_frame();
    assert_eq!(lines(&app), 0x0C, "unplugged again");
    let _ = std::fs::remove_dir_all(directory);
}
