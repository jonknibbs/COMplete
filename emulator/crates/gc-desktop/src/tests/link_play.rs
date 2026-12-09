//! Tools > Link play.

use super::*;

#[test]
fn link_play_opens_from_tools_and_takes_over_the_link_cable() {
    let ctx = egui::Context::default();
    let directory = test_directory("link-play");
    let mut app = test_app(directory.join("settings"));
    app.modem.open = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Link play…");
    assert!(app.link_play.open);
    assert!(!app.modem.open, "one device on the cable at a time");
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["Host", "Join", "Port", "Address"] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    click_menu_item(&ctx, &mut app, &output, "Tools", "Modem…");
    assert!(app.modem.open && !app.link_play.open);
    let _ = std::fs::remove_dir_all(directory);
}
