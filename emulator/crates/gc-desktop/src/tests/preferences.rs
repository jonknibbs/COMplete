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

#[test]
fn search_finds_settings_on_every_page_and_choosing_a_page_ends_it() {
    let directory = test_directory("preferences-search");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.open_preferences(None);
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);

    // Ctrl+F puts the cursor in the search box; typing searches.
    let ctrl_f = egui::Event::Key {
        key: egui::Key::F,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    ui_frame(&ctx, &mut app, vec![ctrl_f]);
    ui_frame(&ctx, &mut app, vec![egui::Event::Text("Gamma".to_owned())]);
    assert_eq!(app.preferences.search, "Gamma");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Search results").is_some());
    assert!(visible_text_position(&output, "Video  ›  Picture").is_some());
    assert!(visible_text_position(&output, "Brightness").is_some());
    assert!(
        visible_text_position(&output, "Theme").is_none(),
        "other settings are hidden"
    );

    // Words match on any page, in any order and case.
    app.preferences.search = "SOUND volume".to_owned();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Audio  ›  Sound").is_some());
    app.preferences.search = "zzz".to_owned();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "No settings match the search.").is_some());

    let label = format!("{}  {}", Page::Paths.icon(), Page::Paths.label());
    click_text(&ctx, &mut app, &output, &label);
    assert!(app.preferences.search.is_empty());
    assert_eq!(app.preferences.page, Page::Paths);
    let _ = fs::remove_dir_all(directory);
}

/// Words too common to need finding.
const COMMON: [&str; 21] = [
    "the", "and", "for", "with", "not", "yet", "this", "its", "one", "are", "from", "see",
    "all", "game", "games", "each", "like", "belong", "loaded", "chosen", "com",
];

/// Every word a setting shows can be searched for, so labels and search
/// terms cannot drift apart.
#[test]
fn every_word_a_setting_shows_finds_it() {
    let directory = test_directory("preferences-terms");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let mut missing = Vec::new();
    for (index, entry) in crate::preferences::ENTRIES.iter().enumerate() {
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut requests = Vec::new();
                (entry.show)(&mut app, ui, &mut requests);
            });
        });
        for shape in &output.shapes {
            let egui::Shape::Text(text) = &shape.shape else {
                continue;
            };
            let line = text.galley.text();
            // File paths are the user's, not the setting's.
            if line.contains(":\\") || line.contains('/') {
                continue;
            }
            for word in line
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.len() > 2 && word.chars().all(char::is_alphabetic))
                .filter(|word| !COMMON.contains(word))
            {
                if !entry.matches(word) {
                    missing.push(format!("{index} {}/{}: {word}", entry.page.label(), entry.section));
                }
            }
        }
    }
    missing.dedup();
    assert!(missing.is_empty(), "not searchable:\n{}", missing.join("\n"));
    let _ = fs::remove_dir_all(directory);
}
