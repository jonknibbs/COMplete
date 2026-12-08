//! Tools > Web Link PC.

use super::*;
use crate::web_link_window::{read_record, to_game_text};
use gc_host::link::web_link::{Command, RECORD_SIZE, REPLY_TIMEOUT_FRAMES};

#[test]
fn web_link_window_opens_from_tools_and_sends_a_message() {
    let ctx = egui::Context::default();
    let directory = test_directory("web-link");
    let mut app = test_app(directory.join("settings"));
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Web Link PC…");
    assert!(app.web_link.open);
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["Not connected", "Connect", "Send message", "Get list"] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    assert!(
        visible_text_position(
            &output,
            "Tiger Web Link is not inserted; nothing will answer."
        )
        .is_some()
    );

    // The message goes out after an automatic hello; with no cart nothing answers.
    app.web_link.message = "Hi".into();
    let _ = click_text(&ctx, &mut app, &output, "Send message");
    app.run_one_frame();
    assert_eq!(app.web_link.pc.current(), Some(&Command::Hello));
    assert_eq!(
        app.session.system
            .as_ref()
            .unwrap()
            .bus()
            .uart()
            .pending_to_console(),
        2
    );
    for _ in 0..REPLY_TIMEOUT_FRAMES {
        app.run_one_frame();
    }
    assert!(!app.web_link.pc.busy());
    let (status, error) = app.web_link.status.clone().unwrap();
    assert!(error && status.starts_with("No reply"), "{status}");
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn web_link_cable_drops_when_the_machine_goes_back_in_time() {
    let directory = test_directory("web-link-unplug");
    let mut app = test_app(directory.join("settings"));
    let state = app.session.system.as_ref().unwrap().save_state();
    app.run_one_frame();
    app.web_link.open = true;
    app.web_link.send(Command::List);
    app.run_one_frame();
    assert!(app.web_link.pc.busy());
    // Going back in time unplugs the cable.
    app.session.system.as_mut().unwrap().load_state(&state).unwrap();
    app.web_link.frame_completed(app.session.system.as_mut().unwrap());
    assert!(!app.web_link.pc.busy());
    assert!(
        app.web_link
            .status
            .as_ref()
            .unwrap()
            .0
            .contains("Link dropped")
    );
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn web_link_text_and_record_files() {
    assert_eq!(to_game_text("Hi é!"), b"Hi ?!");
    let directory = test_directory("web-link-records");
    fs::create_dir_all(&directory).unwrap();
    let good = directory.join("good.bin");
    fs::write(&good, [0x12; RECORD_SIZE]).unwrap();
    assert_eq!(read_record(&good).unwrap().id(), 0x1212);
    let short = directory.join("short.bin");
    fs::write(&short, [0; 10]).unwrap();
    assert!(read_record(&short).unwrap_err().contains("10 bytes"));
    let long = directory.join("long.bin");
    fs::write(&long, vec![0; RECORD_SIZE + 1]).unwrap();
    assert!(read_record(&long).unwrap_err().contains("larger than a record"));
    let _ = std::fs::remove_dir_all(directory);
}
