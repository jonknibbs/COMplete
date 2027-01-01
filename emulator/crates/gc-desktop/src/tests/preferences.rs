//! File > Preferences.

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
    assert_eq!(
        saved.pause_in_background, !before,
        "saved as soon as it changes"
    );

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
    "the", "and", "for", "with", "not", "yet", "this", "its", "one", "are", "from", "see", "all",
    "game", "games", "each", "like", "belong", "loaded", "chosen", "com",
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
                (entry.show)(&mut app.settings_ctx(), ui, &mut requests);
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
                    missing.push(format!(
                        "{index} {}/{}: {word}",
                        entry.page.label(),
                        entry.section
                    ));
                }
            }
        }
    }
    missing.dedup();
    assert!(
        missing.is_empty(),
        "not searchable:\n{}",
        missing.join("\n")
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn restore_defaults_puts_a_page_back_and_applies_it_at_once() {
    let directory = test_directory("preferences-restore");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.settings.lcd_grid = true;
    app.settings.scaling = crate::ScreenScaling::Integer;
    app.settings.picture.gamma = 150;
    app.settings.palette = "Greyscale".to_owned();
    app.settings_ctx().apply_palette();
    app.settings.overclock = 200;
    app.open_preferences(Some(Page::Video));
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Restore defaults");

    let defaults = DesktopSettings::default();
    assert!(app.page_is_default(Page::Video));
    assert!(!app.settings.lcd_grid);
    assert_eq!(app.settings.scaling, defaults.scaling);
    assert_eq!(app.settings.picture, defaults.picture);
    assert_eq!(app.settings.palette, defaults.palette);
    assert_eq!(
        *app.session.system.as_ref().unwrap().lcd_pens(),
        defaults.lcd_pens(),
        "the palette applies at once"
    );
    assert_eq!(app.settings.overclock, 200, "other pages are left alone");
    assert!(
        toast(&app).contains("Video settings restored"),
        "{}",
        toast(&app)
    );
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(!saved.lcd_grid && saved.palette == defaults.palette);

    // Nothing left to restore: the button is greyed out, so a click does nothing.
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Restore defaults").is_some());
    app.toasts.clear();
    click_text(&ctx, &mut app, &output, "Restore defaults");
    assert_eq!(toast(&app), "");

    // Search results have no page to restore.
    app.preferences.search = "gamma".to_owned();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Restore defaults").is_none());
    let _ = fs::remove_dir_all(directory);
}

/// Restoring every page leaves only what Preferences does not own: a new
/// setting must be added to a page's restore or to the kept list below.
#[test]
fn restoring_every_page_resets_every_setting_it_owns() {
    let directory = test_directory("preferences-restore-all");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let palette = crate::palettes::Palette {
        name: "Mine".to_owned(),
        pens: [[1, 2, 3]; 5],
    };
    let changed = DesktopSettings {
        open_bios: true,
        bios: Some((directory.join("i.bin"), directory.join("e.bin"))),
        cart: None,
        cart2: None,
        recent: Vec::new(),
        auto_load: false,
        cart_start: CartStart::Direct,
        show_touch_grid: true,
        keyboard_typing: true,
        bios_colour: true,
        disable_auto_power_off: false,
        ask_keep_data: true,
        patches: std::collections::BTreeMap::from([("a/b".to_owned(), true)]),
        overclock: 300,
        dma_timing: false,
        sound: crate::sound::SoundSettings {
            preset: crate::sound::SoundPreset::Original,
            custom: crate::sound::SoundChoice::ORIGINAL,
        },
        muted: true,
        volume: 10,
        colour_packs: false,
        colour_pack_choices: Default::default(),
        palette: "Mine".to_owned(),
        custom_palettes: vec![palette],
        theme: crate::theme::ThemeChoice::Light,
        sibling_patches: crate::sibling_patch::SiblingPatchMode::Ask,
        developer_mode: true,
        scaling: crate::ScreenScaling::Stretch,
        screen_filter: crate::ScreenFilter::Soft,
        picture: crate::PictureAdjust {
            brightness: 10,
            contrast: 120,
            gamma: 90,
        },
        lcd_grid: true,
        lcd_ghosting: crate::Ghosting::Subtle,
        device_frame: true,
        transitions: false,
        display_sync: false,
        frame_blending: true,
        pause_in_background: true,
        game_speed: crate::speed::SpeedSettings {
            fast: crate::speed::FastRate::X8,
            slow: crate::speed::SlowRate::Quarter,
        },
        single_window: false,
        library_folder: Some(directory.join("games")),
        welcome_done: true,
        last_seen_version: crate::version::Version::parse("0.1.0"),
        updates: crate::update_check::UpdateSettings {
            check: Some(true),
            last_check: Some(1),
            skipped: None,
        },
        unknown_lines: vec!["future=1".to_owned()],
    };
    *app.settings = changed.clone();
    app.session.audio.muted = true;
    app.session.audio.volume = 0.1;
    for page in Page::ALL {
        assert!(!app.page_is_default(page), "{page:?} starts changed");
        let mut requests = Vec::new();
        app.restore_page_defaults(page, &mut requests);
        for request in requests {
            app.apply_toolbar_request(&ctx, request);
        }
        assert!(app.page_is_default(page), "{page:?} restored");
    }
    let expected = DesktopSettings {
        bios: changed.bios,
        open_bios: changed.open_bios,
        cart: changed.cart,
        cart2: changed.cart2,
        recent: changed.recent,
        patches: changed.patches,
        colour_pack_choices: changed.colour_pack_choices,
        custom_palettes: changed.custom_palettes,
        welcome_done: changed.welcome_done,
        last_seen_version: changed.last_seen_version,
        updates: changed.updates,
        unknown_lines: changed.unknown_lines,
        ..DesktopSettings::default()
    };
    assert_eq!(*app.settings, expected);
    assert!(!app.session.audio.muted && app.session.audio.volume == 0.5);
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), 100);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn menus_keep_the_most_used_settings_and_link_to_their_page() {
    let directory = test_directory("preferences-menus");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    for (menu, item, page) in [
        ("Video", "More video settings…", Page::Video),
        ("Audio", "More audio settings…", Page::Audio),
        ("Emulation", "Startup and more…", Page::General),
    ] {
        app.preferences.open = false;
        app.preferences.search = "volume".to_owned();
        let output = open_menu_at_size(&ctx, &mut app, menu, item, size);
        click_text(&ctx, &mut app, &output, item);
        assert!(app.preferences.open, "{item}");
        assert_eq!(app.preferences.page, page, "{item}");
        assert!(
            app.preferences.search.is_empty(),
            "the page shows, not a search"
        );
    }
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_bad_settings_line_is_skipped_and_reported_and_the_file_kept() {
    let directory = test_directory("preferences-migrate");
    fs::create_dir_all(&directory).unwrap();
    let file = directory.join(settings::FILE_NAME);
    let original = "version=1\nvolume=30\nscaling=zoom\nfuture_key=yes\ntheme=dark\n";
    fs::write(&file, original).unwrap();
    let mut app = test_app(directory.join("controls.txt"));
    assert_eq!(app.settings.volume, 30, "the good lines still apply");
    assert_eq!(app.settings.theme, crate::theme::ThemeChoice::Dark);
    let error = app.settings.error.clone().unwrap();
    assert!(
        error.contains("line 3") && error.contains(".bad"),
        "{error}"
    );
    let mut bad = file.as_os_str().to_owned();
    bad.push(".bad");
    assert_eq!(fs::read_to_string(&bad).unwrap(), original);

    // A save keeps the unknown key and the notice.
    app.save_settings();
    let saved = fs::read_to_string(&file).unwrap();
    assert!(
        saved.contains("future_key=yes") && saved.contains("volume=30"),
        "{saved}"
    );
    assert_eq!(app.settings.error.as_deref(), Some(error.as_str()));
    let _ = fs::remove_dir_all(directory);
}
