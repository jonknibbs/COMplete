//! File > Preferences (PLAN item 34).

use super::*;
use crate::preferences::Page;

fn ctrl_comma(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Comma,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }
}

#[test]
fn the_preferences_window_opens_from_the_file_menu_and_ctrl_comma() {
    let directory = test_directory("preferences-open");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = open_menu_at_size(&ctx, &mut app, "File", "Preferences…", size);
    click_text(&ctx, &mut app, &output, "Preferences…");
    assert!(app.preferences.open);

    app.preferences.open = false;
    ui_frame(&ctx, &mut app, vec![ctrl_comma(true), ctrl_comma(false)]);
    assert!(app.preferences.open);

    // On the home screen too.
    app.preferences.open = false;
    app.open_library(false);
    ui_frame(&ctx, &mut app, vec![ctrl_comma(true), ctrl_comma(false)]);
    assert!(app.preferences.open);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn every_page_shows_and_a_change_applies_and_is_saved_at_once() {
    let directory = test_directory("preferences-pages");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.open_preferences(None);
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    for page in Page::ALL {
        let output = ui_frame(&ctx, &mut app, vec![]);
        let label = format!("{}  {}", page.icon(), page.label());
        click_text(&ctx, &mut app, &output, &label);
        assert_eq!(app.preferences.page, page);
    }

    app.preferences.page = Page::General;
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let before = app.settings.pause_in_background;
    click_text(&ctx, &mut app, &output, "Pause in background");
    assert_eq!(app.settings.pause_in_background, !before);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert_eq!(saved.pause_in_background, !before, "saved as soon as it changes");

    // The theme applies to the app at once, too.
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Light");
    assert_eq!(app.settings.theme, crate::theme::ThemeChoice::Light);
    assert!(!ctx.style().visuals.dark_mode);
    let _ = fs::remove_dir_all(directory);
}
