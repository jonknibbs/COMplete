//! The startup cartridge: the prompt, remembering it and auto-loading it.

use super::*;

#[test]
fn startup_prompt_remembers_and_auto_loads_the_cartridge() {
    let directory = test_directory("startup");
    let roms = directory.join("roms");
    let (game, crc) = write_cart(&roms, "game one.tgc", b"GAME ONE ", 0x11);
    let settings_file = directory.join(settings::FILE_NAME);

    // First launch: nothing is remembered, so the BIOS waits for a choice.
    let mut app = launch(&directory, None);
    assert_eq!(prompt_message(&app), None);
    assert!(!app.session.running);
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["Choose cartridge…", "Start without cartridge", "Cancel"] {
        assert!(
            visible_text_position(&output, text).is_some(),
            "{text:?} should be offered"
        );
    }
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert!(
        !app.session.running,
        "shortcuts must not start the BIOS behind the prompt"
    );

    // Dropping a cartridge answers the prompt and remembers it.
    let _ = drop_file(&ctx, &mut app, game.clone());
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), Some(crc));
    let remembered = RememberedCart::new(&game, crc);
    assert_eq!(app.settings.cart.as_ref(), Some(&remembered));
    assert_eq!(app.settings.recent, std::slice::from_ref(&remembered));
    assert_eq!(
        DesktopSettings::load(&settings_file).unwrap().cart,
        Some(remembered.clone())
    );

    // Ejecting does not forget the startup cartridge.
    app.eject_cart(0);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(app.settings.cart.as_ref(), Some(&remembered));

    // Later launches insert it automatically.
    let app = launch(&directory, None);
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), Some(crc));
    assert!(app.session.status.contains("GAME ONE"), "{}", app.session.status);
    assert_eq!(
        app.session.carts.files[0].as_ref().map(|(_, path)| path.clone()),
        Some(remembered.path.clone())
    );

    // A command-line cartridge skips the auto-load and is not remembered.
    let (other, other_crc) = write_cart(&roms, "other.tgc", b"OTHER    ", 0x33);
    let app = launch(&directory, Some(other.clone()));
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert_eq!(slot_crc(&app, 0), Some(other_crc));
    assert_eq!(app.settings.cart.as_ref(), Some(&remembered));

    changed_cart_is_offered_again(&directory, &roms);

    // A missing file also falls back; "Start without cartridge" forgets it.
    fs::remove_file(&game).unwrap();
    let mut app = launch(&directory, None);
    assert!(
        prompt_message(&app).is_some_and(|message| message.contains("was not found")),
        "{:?}",
        prompt_message(&app)
    );
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let _ = click_text(&ctx, &mut app, &output, "Start without cartridge");
    assert!(app.session.carts.prompt.is_none());
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(app.settings.cart, None);
    let saved = DesktopSettings::load(&settings_file).unwrap();
    assert_eq!(saved.cart, None);
    assert_eq!(saved.recent.len(), 1, "the recent list is kept");

    // Nothing is remembered now, so the next launch asks again, on the game
    // library's home screen (the recent cartridge's folder); starting
    // without a cartridge boots the BIOS without changing the settings.
    let mut app = launch(&directory, None);
    assert!(app.library.open, "the home screen asks");
    assert!(app.session.carts.prompt.is_none());
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let _ = click_text(&ctx, &mut app, &output, "Start without a cartridge");
    assert!(!app.library.open);
    assert!(app.session.running);
    assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

    // With auto-load off, a remembered cartridge is offered but not inserted.
    app.insert_cart_file(0, &other).unwrap();
    app.settings.auto_load = false;
    app.save_settings();
    let app = launch(&directory, None);
    assert!(app.library.open);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(app.settings.recent[0].crc, other_crc);

    fs::remove_dir_all(&directory).unwrap();
}

/// A remembered cartridge whose file has changed brings back the prompt, which
/// lists it as recent; choosing it remembers the new CRC.
fn changed_cart_is_offered_again(directory: &Path, roms: &Path) {
    let (_, changed_crc) = write_cart(roms, "game one.tgc", b"GAME ONE ", 0x22);
    let mut app = launch(directory, None);
    assert!(
        prompt_message(&app).is_some_and(|message| message.contains("has changed")),
        "{:?}",
        prompt_message(&app)
    );
    assert!(!app.session.running);
    assert_eq!(slot_crc(&app, 0), None);
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, prompt_message(&app).unwrap()).is_some());
    let _ = click_text(&ctx, &mut app, &output, "game one.tgc");
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert_eq!(slot_crc(&app, 0), Some(changed_crc));
    assert_eq!(
        app.settings.cart.as_ref().map(|cart| cart.crc),
        Some(changed_crc)
    );
}
