//! Cartridge panel, patches and cheats.

use super::*;

#[test]
fn cheats_menu_only_shows_matching_definitions_and_toggles_them() {
    let mut app = test_app(test_directory("cheat-menu").join("controls.txt"));
    let cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    let cheat = Cheat {
        id: "test/lives".into(),
        name: "Test lives".into(),
        cart_crc: cart.original_crc,
        cart_size: cart.file_size,
        address: 0xe123,
        bytes: vec![9],
    };
    let mut other = cheat.clone();
    other.id = "other/lives".into();
    other.name = "Other game".into();
    other.cart_crc ^= 1;
    *app.session.cheats = vec![
        DesktopCheat {
            definition: cheat,
            enabled: false,
        },
        DesktopCheat {
            definition: other,
            enabled: false,
        },
    ];
    let system = app.session.system.as_mut().unwrap();
    system.insert_cart(0, cart);
    system.insert_cart(1, Cart::from_bytes(&[1; 0x8000]).unwrap());
    system.cpu_mut().pc = 0x2000;
    system.bus_mut().banks_mut()[0].source = BankSource::Cart(0);

    let ctx = egui::Context::default();
    let size = Vec2::new(800.0, 400.0);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Emulation", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Cheats", size);
    assert!(visible_text_position(&output, "Other game").is_none());
    click_text_at_size(&ctx, &mut app, &output, "Test lives", size);
    assert!(app.session.cheats[0].enabled);
    app.session.system.as_mut().unwrap().step();
    assert_eq!(app.session.system.as_ref().unwrap().bus().ext_ram()[0x123], 9);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Test lives", size);
    assert!(!app.session.cheats[0].enabled);
}

#[test]
fn reload_cheats_rejects_bad_files_without_disabling_existing_cheats() {
    let dir = test_directory("cheat-reload");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cheats.txt");
    let mut app = test_app(dir.join("controls.txt"));
    let user = gc_host::cheats::builtin().len();
    fs::write(&path, "test|12345678|8000|E123|09|Test\n").unwrap();
    app.reload_cheats();
    assert_eq!(app.session.cheats.len(), user + 1);
    app.set_cheat(user, true);
    fs::write(&path, "bad definition").unwrap();
    app.reload_cheats();
    assert!(app.session.cheats[user].enabled);
    assert!(app.session.cheats.error.as_ref().unwrap().contains("line 1"));
    fs::write(&path, "test|12345678|8000|E123|05|Test\n").unwrap();
    app.reload_cheats();
    assert!(!app.session.cheats[user].enabled);
    assert_eq!(app.session.cheats[user].definition.bytes, [5]);
    assert!(app.session.cheats.error.is_none());
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn cartridge_panel_tracks_both_slots_and_state_loads() {
    let directory = test_directory("panel");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(visible_text_positions(&output, "Empty").len(), 2);
    assert!(visible_text_position(&output, "BIOS launches this slot").is_some());

    // Launch is disabled while slot 1 is empty.
    let _ = click_text(&ctx, &mut app, &output, "Launch cart");
    assert!(!app.session.cartridge_tap.active());

    let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
    let (beta, beta_crc) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
    app.insert_cart_file(1, &beta).unwrap();
    app.session.running = false;
    let output = ui_frame(&ctx, &mut app, vec![]);
    let beta_crc_text = format!("CRC32 {beta_crc:08X}");
    for text in ["BETA", "beta.tgc", "32 KiB", beta_crc_text.as_str()] {
        assert!(
            visible_text_position(&output, text).is_some(),
            "{text:?} should be shown for slot 2"
        );
    }
    assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
    assert_eq!(
        app.settings.cart, None,
        "slot 2 must not replace slot 1's startup cartridge"
    );
    assert_eq!(
        app.settings.cart2.as_ref().map(|cart| cart.crc),
        Some(beta_crc)
    );
    assert_eq!(app.settings.recent[0].crc, beta_crc);

    app.insert_cart_file(0, &alpha).unwrap();
    app.session.running = false;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "ALPHA").is_some());
    assert!(visible_text_position(&output, "alpha.tgc").is_some());
    assert!(visible_text_positions(&output, "Empty").is_empty());
    assert_eq!(
        app.settings.cart.as_ref().map(|cart| cart.crc),
        Some(alpha_crc)
    );

    // Save with both slots filled, then eject slot 2 with its own button.
    let state = directory.join("both.gcs");
    app.save_state_to(&state, "test state");
    let ejects = visible_text_positions(&output, "Eject");
    assert_eq!(ejects.len(), 2);
    let _ = click_at(&ctx, &mut app, ejects[1]);
    assert_eq!(slot_crc(&app, 0), Some(alpha_crc));
    assert_eq!(slot_crc(&app, 1), None);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
    assert!(visible_text_position(&output, "BETA").is_none());

    // The state's layout no longer matches: it is rejected with a warning.
    app.load_state_from(&state, "test state");
    assert!(toast(&app).contains("Could not load"), "{}", toast(&app));
    let warning = app.session.carts.warning.clone().expect("a layout warning");
    assert!(
        warning.contains(&format!("slot 2 needs CRC32 {beta_crc:08X} but has Empty")),
        "{warning}"
    );
    let _ = ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, &warning).is_some());

    // Reinserting the cartridge makes the state load and clears the warning.
    app.insert_cart_file(1, &beta).unwrap();
    app.session.running = false;
    app.load_state_from(&state, "test state");
    assert!(app.session.status.starts_with("Loaded"), "{}", app.session.status);
    assert_eq!(app.session.carts.warning, None);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "ALPHA").is_some());
    assert!(visible_text_position(&output, "BETA").is_some());

    // Reloading the BIOS keeps both cartridges and their files.
    app.install_bios(zero_bios(), None, "BIOS reloaded");
    app.session.running = false;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "alpha.tgc").is_some());
    assert!(visible_text_position(&output, "beta.tgc").is_some());

    // Ejecting slot 1 keeps the startup cartridge.
    let ejects = visible_text_positions(&output, "Eject");
    let _ = click_at(&ctx, &mut app, ejects[0]);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(slot_crc(&app, 1), Some(beta_crc));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(visible_text_positions(&output, "Empty").len(), 1);
    assert_eq!(
        app.settings.cart.as_ref().map(|cart| cart.crc),
        Some(alpha_crc)
    );

    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn cartridge_patch_submenu_still_applies_and_saves_choices() {
    let directory = test_directory("patch-menu");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let patch = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
    let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    cart.original_crc = patch.cart_crc;
    app.session.system.as_mut().unwrap().insert_cart(0, cart);
    let ctx = egui::Context::default();
    let size = Vec2::new(800.0, 400.0);

    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Emulation", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Patches", size);
    click_text_at_size(&ctx, &mut app, &output, patch.name, size);
    assert!(app.settings.patch_enabled(patch));
    assert!(
        app.session.system.as_ref().unwrap().bus().carts()[0]
            .as_ref()
            .unwrap()
            .has_patch(patch.id)
    );
    assert!(
        DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .patch_enabled(patch)
    );

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sibling_patch_file_is_applied_in_memory_only() {
    let directory = test_directory("soft-patch");
    let mut app = test_app(directory.join("controls.txt"));
    let (cart, crc) = write_cart(&directory, "game.tgc", b"GAME     ", 0x33);
    // IPS: write 0x99 at file offset 0x100.
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0, 1, 0, 0, 1, 0x99]);
    ips.extend_from_slice(b"EOF");
    fs::write(directory.join("game.ips"), &ips).unwrap();
    app.insert_cart_file(0, &cart).unwrap();
    assert!(
        app.session.status.contains("applied patch file game.ips"),
        "{}",
        app.session.status
    );
    let inserted = app.session.system.as_ref().unwrap().bus().carts()[0]
        .clone()
        .unwrap();
    assert_eq!(inserted.file_bytes()[0x100], 0x99);
    assert_ne!(inserted.file_crc, crc);
    // The file on disk and the remembered CRC are the unpatched image.
    assert_eq!(fs::read(&cart).unwrap()[0x100], 0x33);
    assert_eq!(app.settings.cart.as_ref().unwrap().crc, crc);

    // A damaged patch leaves the cartridge unpatched and says why.
    fs::write(directory.join("game.ips"), b"PATCH\x00").unwrap();
    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.status.contains("not applied"), "{}", app.session.status);
    assert_eq!(slot_crc(&app, 0), Some(crc));
}

#[test]
fn patch_files_load_or_report_why_not() {
    let dir = test_directory("patch-files");
    let patches = dir.join("patches");
    fs::create_dir_all(&patches).unwrap();
    assert_eq!(
        crate::cart_panel::load_patch_files(&dir.join("missing")).1,
        None
    );
    let head = "[[patch]]\ngame = \"Lights Out\"\nname = \"T\"\ncart_crc = 0x496EFA62\n\
                cart_size = 0x8000\n";
    fs::write(
        patches.join("a.toml"),
        format!(
            "{head}id = \"desktop-test/hold\"\n[[patch.display_hold]]\nmmu = 0x40\nentry = 0x55D0\n"
        ),
    )
    .unwrap();
    fs::write(patches.join("notes.txt"), "not a definition").unwrap();
    let (set, error) = crate::cart_panel::load_patch_files(&patches);
    assert_eq!(error, None);
    let patch = set.find("desktop-test/hold").unwrap();
    assert!(
        gc_enhance::patches::find("desktop-test/hold").is_none(),
        "the set is not global"
    );
    assert!(!gc_enhance::patches::is_builtin(patch));

    fs::write(
        patches.join("b.toml"),
        format!("{head}id = \"desktop-test/empty\"\n"),
    )
    .unwrap();
    let (set, error) = crate::cart_panel::load_patch_files(&patches);
    let error = error.unwrap();
    assert!(
        set.find("desktop-test/hold").is_none(),
        "a refused load adds nothing"
    );
    assert!(
        error.contains("b.toml") && error.contains("changes nothing"),
        "{error}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_patch_that_cannot_apply_is_left_out_and_not_kept_enabled() {
    let directory = test_directory("patch-refused");
    let mut app = test_app(directory.join("controls.txt"));
    let hold = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
    let file = app
        .session.patch_set
        .register(vec![Patch {
            id: "desktop-test/wrong-bytes",
            game: "Lights Out",
            name: "Wrong bytes",
            description: "",
            cart_crc: hold.cart_crc,
            cart_size: 0x8000,
            default_enabled: false,
            experimental: false,
            rom_edits: &[gc_core::patches::RomEdit {
                offset: 0,
                original: &[0x11, 0x22],
                patched: &[0x33, 0x44],
            }],
            display_holds: &[],
            enhancement: None,
            runtime: false,
            overclock: None,
        }])
        .unwrap()[0];
    let blank = || {
        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.original_crc = hold.cart_crc;
        cart
    };

    // Enabled in the settings (say, by an earlier version of the file): the
    // other patches still apply and the note names the one left out.
    app.settings.set_patch(hold, true);
    app.settings.set_patch(file, true);
    let (cart, note) = app.with_enabled_patches(blank());
    assert!(cart.has_patch(hold.id) && !cart.has_patch(file.id));
    assert!(note.unwrap().contains("desktop-test/wrong-bytes"));

    // Switching it on from the menu fails and leaves it off.
    app.settings.set_patch(file, false);
    app.session.system.as_mut().unwrap().insert_cart(0, blank());
    app.set_patch(file, true);
    assert!(!app.settings.patch_enabled(file));
    assert!(toast(&app).contains("Could not apply"), "{}", toast(&app));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn an_oversized_cheats_file_is_refused() {
    let directory = test_directory("cheats-oversized");
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("cheats.txt");
    fs::File::create(&path)
        .unwrap()
        .set_len(gc_host::cheats::MAX_FILE + 1)
        .unwrap();
    let Err(error) = crate::cart_panel::read_cheats(&path) else {
        panic!("an oversized cheats file was read");
    };
    assert!(error.contains("limit"), "{error}");
    let _ = fs::remove_dir_all(directory);
}
