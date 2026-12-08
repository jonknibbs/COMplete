//! BIOS loading, cartridge slots, auto-launch and save-state slots.

use super::*;
use gc_core::presentation::FrameOwner;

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

    // A changed file falls back to the prompt, which lists it as recent.
    let (_, changed_crc) = write_cart(&roms, "game one.tgc", b"GAME ONE ", 0x22);
    let mut app = launch(&directory, None);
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

#[test]
fn ejecting_slot_2_is_remembered_across_launches() {
    let directory = test_directory("eject-slot-2");
    let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
    let (beta, _) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
    let settings_file = directory.join(settings::FILE_NAME);
    let mut app = launch(&directory, None);
    app.choose_startup_cart(&alpha);
    app.insert_cart_file(1, &beta).unwrap();

    app.eject_cart(1);
    assert_eq!(slot_crc(&app, 1), None);
    let saved = DesktopSettings::load(&settings_file).unwrap();
    assert_eq!(saved.cart2, None);
    assert_eq!(saved.cart, Some(RememberedCart::new(&alpha, alpha_crc)));

    let app = launch(&directory, None);
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert_eq!(slot_crc(&app, 0), Some(alpha_crc));
    assert_eq!(slot_crc(&app, 1), None);
}

#[test]
fn startup_remembers_both_cartridge_slots() {
    let directory = test_directory("startup-both-slots");
    let (alpha, alpha_crc) = write_cart(&directory, "alpha.tgc", b"ALPHA    ", 0x11);
    let (beta, beta_crc) = write_cart(&directory, "beta.tgc", b"BETA     ", 0x22);
    let (other, other_crc) = write_cart(&directory, "other.tgc", b"OTHER    ", 0x33);
    let settings_file = directory.join(settings::FILE_NAME);
    let mut app = launch(&directory, None);
    app.choose_startup_cart(&alpha);
    app.insert_cart_file(1, &beta).unwrap();
    let saved = DesktopSettings::load(&settings_file).unwrap();
    assert_eq!(saved.cart, Some(RememberedCart::new(&alpha, alpha_crc)));
    assert_eq!(saved.cart2, Some(RememberedCart::new(&beta, beta_crc)));
    assert_eq!(saved.recent[0].crc, beta_crc);

    let mut app = launch(&directory, None);
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), Some(alpha_crc));
    assert_eq!(slot_crc(&app, 1), Some(beta_crc));
    assert_eq!(app.session.carts.files[1], Some((beta_crc, absolute(&beta))));
    app.session.running = false;
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "alpha.tgc").is_some());
    assert!(visible_text_position(&output, "beta.tgc").is_some());

    let app = launch(&directory, Some(other.clone()));
    assert_eq!(slot_crc(&app, 0), Some(other_crc));
    assert_eq!(slot_crc(&app, 1), Some(beta_crc));
    assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

    let mut disabled = saved.clone();
    disabled.auto_load = false;
    disabled.save(&settings_file).unwrap();
    let mut app = launch(&directory, None);
    assert!(app.library.open, "offered on the home screen");
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(slot_crc(&app, 1), None);
    app.close_library();
    assert_eq!(DesktopSettings::load(&settings_file).unwrap(), disabled);
    let app = launch(&directory, Some(other));
    assert_eq!(slot_crc(&app, 0), Some(other_crc));
    assert_eq!(slot_crc(&app, 1), None);

    // A slot 2 cartridge can be remembered without a slot 1 cartridge.
    let mut second_only = saved.clone();
    second_only.cart = None;
    second_only.save(&settings_file).unwrap();
    let mut app = launch(&directory, None);
    assert!(app.session.carts.prompt.is_none(), "{}", app.session.status);
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(slot_crc(&app, 1), Some(beta_crc));
    app.settings.auto_launch = true;
    app.boot();
    assert!(
        app.session.carts.auto_launch.is_none(),
        "auto-launch still requires slot 1"
    );

    saved.save(&settings_file).unwrap();
    write_cart(&directory, "beta.tgc", b"BETA     ", 0x44);
    let mut app = launch(&directory, None);
    assert!(prompt_message(&app).unwrap().contains("has changed"));
    assert!(!app.session.running);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(slot_crc(&app, 1), None);
    app.resolve_cart_prompt(PromptChoice::Cancel);
    assert!(app.session.running);
    assert_eq!(DesktopSettings::load(&settings_file).unwrap(), saved);

    fs::write(&beta, [0u8; 10]).unwrap();
    let app = launch(&directory, None);
    assert!(
        prompt_message(&app)
            .unwrap()
            .contains("not a valid cartridge")
    );
    fs::remove_file(&beta).unwrap();
    let mut app = launch(&directory, None);
    assert!(prompt_message(&app).unwrap().contains("was not found"));
    app.resolve_cart_prompt(PromptChoice::WithoutCart);
    let forgotten = DesktopSettings::load(&settings_file).unwrap();
    assert_eq!(forgotten.cart, None);
    assert_eq!(forgotten.cart2, None);
    assert_eq!(forgotten.recent, saved.recent);
    assert!(app.session.running);
    assert_eq!(slot_crc(&app, 0), None);
    assert_eq!(slot_crc(&app, 1), None);

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn remembered_bios_paths_are_saved_and_reloaded() {
    let directory = test_directory("bios");
    fs::create_dir_all(&directory).unwrap();
    let internal = directory.join("internal.bin");
    let external = directory.join("external.bin");
    fs::write(&internal, [0u8; INTERNAL_SIZE]).unwrap();
    fs::write(&external, [0u8; KERNEL_SIZE]).unwrap();
    let mut app = launch(&directory, None);
    app.install_bios(
        zero_bios(),
        Some((internal.clone(), external.clone())),
        "BIOS loaded",
    );
    let mut app =
        DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    assert_eq!(app.settings.bios, Some((internal, external)));
    if gc_core::bios::default_rom_dir().is_none() {
        app.load_startup_bios();
        assert!(app.session.system.is_some(), "{}", app.session.status);
        assert!(
            app.session.carts.prompt.is_some(),
            "the startup prompt follows the BIOS"
        );
    }
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn auto_launch_taps_after_the_menu_and_retries_until_cartridge_code_runs() {
    let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    let mut tap = CartridgeTap::default();
    let mut input = InputState::default();
    let mut auto = AutoLaunch::new();

    system.test_set_frame(AUTO_LAUNCH_FRAME - 1);
    assert_eq!(auto.frame_completed(&system, &mut tap), None);
    assert!(!tap.active());
    system.test_set_frame(AUTO_LAUNCH_FRAME);
    assert_eq!(
        auto.frame_completed(&system, &mut tap),
        Some(AutoLaunchEvent::Attempt(1))
    );
    assert!(tap.active());
    for _ in 0..CARTRIDGE_TAP_FRAMES {
        system.test_set_frame(system.frame() + 1);
        assert_eq!(auto.frame_completed(&system, &mut tap), None);
        tap.frame_completed(&mut input);
    }
    // Still in the BIOS: wait, then tap again.
    assert_eq!(auto.frame_completed(&system, &mut tap), None);
    system.test_set_frame(
        AUTO_LAUNCH_FRAME + u64::from(CARTRIDGE_TAP_FRAMES) + AUTO_LAUNCH_RETRY_FRAMES,
    );
    assert_eq!(
        auto.frame_completed(&system, &mut tap),
        Some(AutoLaunchEvent::Attempt(2))
    );

    system.cpu_mut().pc = 0x4020;
    system.bus_mut().banks_mut()[1] = gc_core::bus::Bank {
        source: BankSource::Cart(0),
        offset: 0,
    };
    assert_eq!(
        auto.frame_completed(&system, &mut tap),
        Some(AutoLaunchEvent::Launched)
    );

    let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
    let mut tap = CartridgeTap::default();
    let mut auto = AutoLaunch::new();
    for attempt in 1..=AUTO_LAUNCH_ATTEMPTS {
        system.test_set_frame(auto.next_attempt_frame);
        assert_eq!(
            auto.frame_completed(&system, &mut tap),
            Some(AutoLaunchEvent::Attempt(attempt))
        );
        tap.cancel(&mut input);
    }
    system.test_set_frame(auto.next_attempt_frame);
    assert_eq!(
        auto.frame_completed(&system, &mut tap),
        Some(AutoLaunchEvent::GaveUp)
    );
}

#[test]
fn auto_launch_setting_arms_on_slot_1_boot_and_reset_cancels_it() {
    let directory = test_directory("auto-launch");
    let (game, _) = write_cart(&directory, "game.tgc", b"GAME     ", 0x11);
    let mut app = test_app(directory.join("controls.txt"));
    app.insert_cart_file(0, &game).unwrap();
    assert!(app.session.carts.auto_launch.is_none());

    app.settings.auto_launch = true;
    app.insert_cart_file(0, &game).unwrap();
    assert!(app.session.carts.auto_launch.is_some());
    assert!(
        app.session.status.contains("launched from the BIOS menu"),
        "{}",
        app.session.status
    );
    app.session.running = false;
    let ctx = egui::Context::default();
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
    assert!(app.session.carts.auto_launch.is_none());

    app.eject_cart(0);
    assert!(
        app.session.carts.auto_launch.is_none(),
        "an empty slot 1 cannot be launched"
    );
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn command_line_accepts_one_cartridge() {
    let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
    assert_eq!(args(&[]), Ok(None));
    assert_eq!(args(&["game.tgc"]), Ok(Some(PathBuf::from("game.tgc"))));
    assert_eq!(
        args(&["--cart", "game.tgc"]),
        Ok(Some(PathBuf::from("game.tgc")))
    );
    assert_eq!(args(&["--help"]), Err(USAGE.to_owned()));
    assert!(args(&["--cart"]).unwrap_err().contains("needs a file"));
    assert!(args(&["--fast"]).unwrap_err().contains("unknown option"));
    assert!(args(&["a.tgc", "b.tgc"]).unwrap_err().contains("only one"));
}

#[test]
fn bios_submenu_loads_from_environment_or_reports_the_error() {
    let directory = test_directory("bios-menu");
    let mut app = test_app(directory.join("controls.txt"));
    let expected = match load_bios_from_env() {
        Ok(_) => "BIOS loaded; machine reset".to_owned(),
        Err(error) => error,
    };
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "File");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    click_text(&ctx, &mut app, &output, "GC_ROM_DIR");
    assert_eq!(app.session.status, expected);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Load BIOS…").is_none());
    if directory.exists() {
        fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn quick_save_and_load_use_per_game_slots() {
    let directory = test_directory("states");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let _ = ui_frame(&ctx, &mut app, vec![]);

    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
    assert!(toast(&app).contains("empty"), "{}", toast(&app));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

    for _ in 0..3 {
        app.session.system.as_mut().unwrap().run_frame();
    }
    let saved = app.session.system.as_ref().unwrap().save_state();
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F6, true)]);
    let slot1 = directory.join("states").join("no-cart").join("slot1.gcs");
    assert!(slot1.is_file(), "{}", app.session.status);
    assert_eq!(fs::read(&slot1).unwrap(), saved);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F6, false)]);

    app.session.states.slot = 2;
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
    assert!(toast(&app).contains("slot 2 is empty"), "{}", toast(&app));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

    app.session.states.slot = 1;
    for _ in 0..2 {
        app.session.system.as_mut().unwrap().run_frame();
    }
    app.session.system.as_mut().unwrap().breakpoints_mut().push(0x1234);
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
    let system = app.session.system.as_ref().unwrap();
    assert_eq!(system.frame(), 3, "{}", app.session.status);
    assert_eq!(system.save_state(), saved);
    assert_eq!(system.breakpoints(), [0x1234]);
    assert!(toast(&app).contains("Loaded slot 1"), "{}", toast(&app));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, false)]);

    // A state for another cartridge lives in its own folder and is
    // rejected if loaded into a different machine.
    let rom = vec![0u8; 0x8000];
    let cart = Cart::from_bytes(&rom).unwrap();
    let cart_crc = cart.file_crc;
    app.session.system.as_mut().unwrap().insert_cart(0, cart);
    assert!(game_state_key(app.session.system.as_ref().unwrap()).ends_with(&format!("-{cart_crc:08X}")));
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F9, true)]);
    assert!(toast(&app).contains("empty"), "{}", toast(&app));
    app.load_state_from(&slot1, "slot 1");
    assert!(toast(&app).contains("Could not load"), "{}", toast(&app));
    assert_eq!(app.session.system.as_ref().unwrap().frame(), 3);

    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn state_preview_saves_exact_screen_and_timestamp_and_refreshes_slots() {
    let directory = test_directory("state-preview");
    let mut app = test_app(directory.join("controls.txt"));
    app.session.system.as_mut().unwrap().test_framebuffer_mut()[0] = 3;
    let expected = ColorImage::from_rgba_unmultiplied(
        [SCREEN_WIDTH, SCREEN_HEIGHT],
        &app.session.system
            .as_ref()
            .unwrap()
            .framebuffer_rgba_with_bios_colour(app.settings.bios_colour),
    );
    let before = chrono::Local::now().timestamp();
    app.quick_save();
    let path = app.slot_path().unwrap();
    let preview = state_preview::read(&path).unwrap().unwrap();
    assert_eq!(preview.image.as_ref().unwrap(), &expected);
    let date =
        chrono::DateTime::parse_from_str(&preview.saved_at, "%Y-%m-%d %H:%M:%S %:z").unwrap();
    assert!(date.timestamp() >= before);
    assert!(date.timestamp() <= chrono::Local::now().timestamp());

    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let open_slots = |ctx: &egui::Context, app: &mut DesktopApp| {
        let output = ui_frame(ctx, app, vec![]);
        click_text(ctx, app, &output, "File");
        let output = ui_frame(ctx, app, vec![]);
        hover_submenu_at_size(ctx, app, &output, "State slot", size);
        ui_frame(ctx, app, vec![])
    };
    let output = open_slots(&ctx, &mut app);
    assert!(visible_text_position(&output, &format!("Saved: {}", preview.saved_at)).is_some());
    let texture = app.session.states.preview_texture.as_ref().unwrap().id();
    assert!(
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect)
                if rect.brush.as_ref().is_some_and(|brush| brush.fill_texture_id == texture)
                    && shape.clip_rect.contains_rect(rect.rect))
        }),
        "saved screenshot should be drawn in the menu"
    );
    let slot2 = output
        .shapes
        .iter()
        .filter_map(|shape| text_rect(&shape.shape, "Slot 2").map(|rect| rect.center()))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    let _ = click_at(&ctx, &mut app, slot2);
    let mut output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.states.slot, 2);
    if app.session.states.preview.is_none() {
        output = open_slots(&ctx, &mut app);
    }
    assert!(visible_text_position(&output, "Empty slot for this game").is_some());
    assert!(app.session.states.preview_texture.is_none());

    app.session.states.slot = 1;
    app.session.system.as_mut().unwrap().test_framebuffer_mut()[0] = 0;
    app.quick_save();
    assert!(app.session.states.preview.is_none());
    let updated = state_preview::read(&path).unwrap().unwrap();
    assert_ne!(updated.image, preview.image);
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn state_preview_handles_legacy_replaced_and_corrupt_sidecars() {
    let directory = test_directory("legacy-state-preview");
    let mut app = test_app(directory.join("controls.txt"));
    assert!(
        state_preview::read(&app.slot_path().unwrap())
            .unwrap()
            .is_none()
    );
    app.quick_save();
    let path = app.slot_path().unwrap();
    let screenshot = path.with_extension("gcs.png");

    app.session.system.as_mut().unwrap().run_frame();
    savestate::write_file(&path, &app.session.system.as_ref().unwrap().save_state()).unwrap();
    assert!(state_preview::read(&path).unwrap().unwrap().image.is_none());
    fs::remove_file(&screenshot).unwrap();
    let legacy = state_preview::read(&path).unwrap().unwrap();
    assert!(legacy.image.is_none());
    assert!(!legacy.saved_at.is_empty());
    app.quick_load();
    assert!(toast(&app).contains("Loaded slot 1"), "{}", toast(&app));

    fs::write(&screenshot, b"not a PNG").unwrap();
    assert!(
        state_preview::read(&path)
            .unwrap_err()
            .contains("Could not read")
    );
    app.toasts.clear();
    app.quick_load();
    assert!(toast(&app).contains("Loaded slot 1"), "{}", toast(&app));

    fs::remove_file(&screenshot).unwrap();
    fs::create_dir(&screenshot).unwrap();
    app.quick_save();
    assert!(
        toast(&app).contains("Saved slot 1, but could not save screenshot"),
        "{}",
        toast(&app)
    );
    assert_eq!(
        savestate::read_file(&path).unwrap(),
        app.session.system.as_ref().unwrap().save_state()
    );
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn state_slots_report_unavailable_config_directory() {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut app = DesktopApp::with_settings(
        Some(System::with_registry(bios, gc_enhance::REGISTRY)),
        String::new(),
        Err("no config".to_owned()),
    );
    app.quick_save();
    assert!(toast(&app).contains("Save state as"), "{}", toast(&app));
}

#[test]
fn save_failure_is_visible_and_keeps_session_binding() {
    let directory = test_directory("error");
    fs::create_dir(&directory).unwrap();
    let blocked = directory.join("not-a-directory");
    fs::write(&blocked, "not a directory").unwrap();
    let mut app = test_app(blocked.join("controls.txt"));
    assert!(app.input.controls.bindings.error.is_some());
    app.input.controls.open = true;
    app.input.controls.rebinding = Some(Control::A);
    let ctx = egui::Context::default();
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Q, true)]);
    assert_eq!(app.input.controls.bindings.key(Control::A), egui::Key::Q);
    assert!(
        app.input.controls
            .bindings
            .error
            .as_deref()
            .unwrap()
            .contains("changes last only for this session")
    );
    fs::remove_file(blocked).unwrap();
    fs::remove_dir(directory).unwrap();
}

#[test]
fn cartridge_tap_is_held_for_completed_frames_and_released() {
    let mut tap = CartridgeTap::default();
    let mut input = InputState::default();
    tap.start();
    for frame in 0..CARTRIDGE_TAP_FRAMES {
        tap.apply(&mut input);
        assert_eq!(input.stylus, Some((1, 2)));
        assert_eq!(
            tap.frame_completed(&mut input),
            frame == CARTRIDGE_TAP_FRAMES - 1
        );
    }
    assert_eq!(input.stylus, None);
    assert!(!tap.frame_completed(&mut input));

    tap.start();
    tap.apply(&mut input);
    tap.cancel(&mut input);
    assert_eq!(input.stylus, None);
    assert!(!tap.frame_completed(&mut input));
}

#[test]
fn cartridge_tap_enters_real_cartridge_code() {
    let dir = gc_core::bios::default_rom_dir().unwrap_or_else(|| PathBuf::from("Roms"));
    if !dir.is_dir() {
        eprintln!(
            "skipping cartridge integration test; {} is absent",
            dir.display()
        );
        return;
    }
    let bios = match Bios::find_in_dir(&dir) {
        Ok(bios) => bios,
        Err(BiosError::NotFound { .. }) => {
            eprintln!("skipping cartridge integration test; BIOS files are absent");
            return;
        }
        Err(error) => panic!("failed to load BIOS from {}: {error}", dir.display()),
    };
    assert!(bios.info().internal_known() && bios.info().kernel_known());

    for (name, crc, offset) in [
        ("Lights Out (1997) (71-735).tgc", 0x496E_FA62, 0x8_0000),
        ("Resident Evil 2 (1998) (71-745).tgc", 0x4F09_457D, 0x4_0000),
        ("Sonic Jam (1998) (71-734).tgc", 0x8B4A_63F9, 0x4_0000),
    ] {
        let path = dir.join(name);
        if !path.exists() {
            eprintln!("skipping missing cartridge: {}", path.display());
            continue;
        }
        let cart = Cart::load(&path).expect("cartridge must load");
        assert_eq!(cart.file_crc, crc, "unexpected ROM: {name}");
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart);
        for _ in 0..1200 {
            assert_eq!(system.run_frame(), StopReason::Done);
        }

        let mut tap = CartridgeTap::default();
        tap.start();
        let mut entered = false;
        while system.frame() < 1320 {
            let frame = system.frame();
            tap.apply(system.input_mut());
            while system.frame() == frame {
                let info = system.step();
                if !info.halted
                    && system.cpu().last_pc == 0x4020
                    && system.bus().banks()[1].source == BankSource::Cart(0)
                    && system.bus().banks()[1].offset == offset
                {
                    entered = true;
                }
            }
            tap.frame_completed(system.input_mut());
        }
        assert!(entered, "BIOS did not enter cartridge code: {name}");
        assert_eq!(system.bus().input().stylus, None);

        if name == "Lights Out (1997) (71-735).tgc" {
            while system.frame() < 2500 {
                if (1900..1960).contains(&system.frame()) {
                    system.bus_mut().input_mut().set_stylus_pixel(100, 103);
                } else {
                    system.input_mut().stylus = None;
                }
                assert_eq!(system.run_frame(), StopReason::Done);
            }
            assert_eq!(
                gc_core::crc32::crc32(&system.framebuffer()[..]),
                0x12F4_7492,
                "Lights Out did not reach its puzzle screen"
            );
        }
    }
}

#[test]
fn boot_into_game_needs_a_slot_1_cartridge() {
    let mut app = test_app(test_directory("boot-into-game-empty").join("controls.txt"));
    app.boot_into_game();
    assert!(!app.fast_launching());
    assert!(!app.session.running);
    assert!(app.session.status.contains("slot 1"), "{}", app.session.status);
}

/// With the real BIOS and Sonic Jam available, Boot into game reaches the
/// cartridge's own code without any paced frames.
#[test]
fn boot_into_game_fast_forwards_into_the_cartridge() {
    let Some(dir) = gc_core::bios::default_rom_dir() else {
        return;
    };
    let cart_path = dir.join("Sonic Jam (1998) (71-734).tgc");
    let (Ok(bios), Ok(rom)) = (Bios::find_in_dir(&dir), fs::read(&cart_path)) else {
        return;
    };
    let mut app = DesktopApp::with_settings(
        Some(System::with_registry(bios, gc_enhance::REGISTRY)),
        "Test machine".to_owned(),
        Ok(test_directory("boot-into-game").join("controls.txt")),
    );
    app.session.running = false;
    app.session.system
        .as_mut()
        .unwrap()
        .insert_cart(0, Cart::from_bytes(&rom).unwrap());
    app.boot_into_game();
    assert!(app.fast_launching() && app.session.running);
    for _ in 0..1000 {
        if !app.fast_launching() {
            break;
        }
        app.run_fast_launch(Duration::from_millis(25));
    }
    assert!(!app.fast_launching(), "{}", app.session.status);
    assert_eq!(app.session.status, "Booted into the cartridge");
    let system = app.session.system.as_ref().unwrap();
    assert_eq!(system.frame_owner(), FrameOwner::Cartridge);
    assert!(
        system.frame() > AUTO_LAUNCH_FRAME + 200,
        "stopped at frame {}, before the BIOS cartridge animation ends",
        system.frame()
    );
    assert!(
        app.session.carts.auto_launch.is_none(),
        "no further taps once in the game"
    );
    eprintln!("boot into game reached frame {}", system.frame());
}

#[test]
fn holding_backspace_rewinds_continuously_with_an_overlay() {
    let directory = test_directory("rewind");
    let mut app = test_app(directory.join("controls.txt"));
    for _ in 0..(rewind::SNAPSHOT_INTERVAL * 3 + 10) {
        app.run_one_frame();
    }
    let frame = |app: &DesktopApp| app.session.system.as_ref().unwrap().frame();
    let before = frame(&app);
    assert_eq!(app.session.states.rewind.len(), 4, "one snapshot every interval");

    // Pressing steps back at once, past the too-recent newest snapshot.
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Backspace, true)]);
    let first = frame(&app);
    let interval = rewind::SNAPSHOT_INTERVAL;
    assert!(
        (interval..interval + 20).contains(&(before - first)),
        "{before} -> {first}"
    );
    assert!(app.session.states.rewind_hold.is_some());
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| text_rect(&shape.shape, "REWIND  -2.2 s").is_some()),
        "the overlay should show how far play went back"
    );

    // Still held: nothing more until the next step is due, then one more.
    let _ = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(frame(&app), first);
    app.update_rewind_hold(true, Instant::now() + rewind::HOLD_STEP * 2);
    assert_eq!(frame(&app), first - interval);

    // Releasing ends the hold and the overlay.
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Backspace, false)]);
    assert!(app.session.states.rewind_hold.is_none());
    assert!(
        !output
            .shapes
            .iter()
            .any(|shape| text_rect(&shape.shape, "REWIND  -2.2 s").is_some())
    );

    // Resetting the machine forgets the history.
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
    assert_eq!(app.session.states.rewind.len(), 0);
    app.rewind();
    assert_eq!(toast(&app), "Nothing to rewind to yet");
}

#[test]
fn a_saved_state_shows_a_toast_that_lets_taps_through() {
    let directory = test_directory("state-toast");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ui_frame(&ctx, &mut app, vec![]);
    }
    app.quick_save();
    let message = toast(&app);
    assert!(message.starts_with("Saved slot 1"), "{message}");
    // A new area is measured on its first frame and drawn from the next.
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let pos = visible_text_position(&output, &message).expect("the toast is drawn");
    assert!(
        !app.session.status.contains("Saved slot"),
        "toasts replace the status line"
    );
    // The toast takes no pointer input...
    assert!(
        ctx.layer_id_at(pos)
            .is_none_or(|layer| layer.order == egui::Order::Background),
        "{:?}",
        ctx.layer_id_at(pos)
    );
    // ...so a tap on the screen's bottom-right corner, under it, still
    // reaches the console.
    let corner = app.display.screen_rect.unwrap().right_bottom() - Vec2::splat(2.0);
    let press = |pressed| {
        vec![
            egui::Event::PointerMoved(corner),
            egui::Event::PointerButton {
                pos: corner,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    ui_frame(&ctx, &mut app, press(true));
    let mut cell = gc_core::bus::InputState::default();
    cell.set_stylus_pixel(199, 159);
    assert_eq!(
        app.session.system.as_ref().unwrap().bus().input().stylus,
        cell.stylus
    );
    ui_frame(&ctx, &mut app, press(false));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn without_a_bios_the_window_says_what_to_do() {
    let directory = test_directory("bios-needed");
    fs::create_dir_all(&directory).unwrap();
    let mut app =
        DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    app.session.bios_problem = Some(session::NO_BIOS.to_owned());
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["BIOS needed", "Choose BIOS files…", "Choose a folder…"] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }

    // A folder without the files: the panel and a toast say which is missing.
    app.load_bios_folder(&directory);
    let problem = app.session.bios_problem.clone().unwrap();
    assert!(
        problem.starts_with("Could not load the BIOS: there is no 4 KiB internal BIOS file in"),
        "{problem}"
    );
    assert!(problem.ends_with("a folder that holds both."), "{problem}");
    assert_eq!(toast(&app), problem);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, &problem).is_some());

    // With both files there, it loads and the panel goes.
    fs::write(directory.join("internal.bin"), [0u8; INTERNAL_SIZE]).unwrap();
    fs::write(directory.join("external.bin"), vec![0u8; KERNEL_SIZE]).unwrap();
    app.load_bios_folder(&directory);
    assert!(app.session.system.is_some());
    assert_eq!(app.session.bios_problem, None);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "BIOS needed").is_none());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn startup_bios_errors_read_as_one_message() {
    let directory = test_directory("bios-startup-errors");
    let (internal, external) = (directory.join("gone.bin"), directory.join("gone2.bin"));
    let Err(error) = Bios::load(&internal, &external) else {
        panic!("the files do not exist");
    };
    let remembered = format!(
        "Could not load the last used BIOS: {}",
        explain::bios(&error, Some((&internal, &external)))
    );
    assert!(
        remembered.starts_with(&format!(
            "Could not load the last used BIOS: {} does not exist",
            internal.display()
        )),
        "{remembered}"
    );
    let env = "Could not load the BIOS: there is no internal BIOS file in X. Choose a folder that holds both."
        .to_owned();
    let message = session::startup_bios_message(Some(env), Some(remembered));
    assert!(!message.contains(".."), "{message}");
    assert!(
        message.contains("both. Could not load the last used BIOS"),
        "{message}"
    );
    assert_eq!(session::startup_bios_message(None, None), session::NO_BIOS);
}

#[test]
fn the_save_states_window_saves_and_loads_any_slot() {
    let directory = test_directory("state-picker");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    let ctx = egui::Context::default();
    app.state_picker.open = true;
    // The window sizes itself over its first frames.
    for _ in 0..3 {
        ui_frame(&ctx, &mut app, vec![]);
    }
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["Save states", "No cartridge", "Slot 1", "Slot 9"] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    assert_eq!(
        visible_text_positions(&output, "Empty").len(),
        18,
        "picture and caption"
    );

    // Save into the first slot from its card.
    app.session.states.slot = 4;
    for _ in 0..3 {
        app.session.system.as_mut().unwrap().run_frame();
    }
    let _ = click_text(&ctx, &mut app, &output, "Save");
    assert_eq!(
        app.session.states.slot, 1,
        "the card's slot becomes the current one"
    );
    assert!(toast(&app).starts_with("Saved slot 1"), "{}", toast(&app));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Just now").is_some());
    assert_eq!(visible_text_positions(&output, "Empty").len(), 16);

    // Load it back after running on.
    let frame = app.session.system.as_ref().unwrap().frame();
    for _ in 0..5 {
        app.session.system.as_mut().unwrap().run_frame();
    }
    let _ = click_text(&ctx, &mut app, &output, "Load");
    assert_eq!(app.session.system.as_ref().unwrap().frame(), frame);
    assert!(toast(&app).starts_with("Loaded slot 1"), "{}", toast(&app));

    // Another game has its own, empty, slots; the window follows it.
    let (cart, _) = write_cart(&directory, "other.tgc", b"OTHER    ", 0x44);
    app.insert_cart_file(0, &cart).unwrap();
    app.session.running = false;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        visible_text_position(&output, "other").is_some(),
        "the heading names it"
    );
    assert_eq!(visible_text_positions(&output, "Empty").len(), 18);

    // Closing the window lets the pictures go.
    app.state_picker.open = false;
    ui_frame(&ctx, &mut app, vec![]);
    assert!(app.state_picker.cards.is_empty());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_welcome_guide_walks_through_bios_games_and_controls() {
    let directory = test_directory("welcome");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.open_welcome();
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "The BIOS").is_some());
    let ready = format!(
        "{}  The BIOS is loaded and ready.",
        egui_phosphor::regular::CHECK_CIRCLE
    );
    assert!(visible_text_position(&output, &ready).is_some());

    // Game keys wait while the guide is open.
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowUp, true)]);
    assert_eq!(app.session.system.as_ref().unwrap().bus().input().buttons, 0);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowUp, false)]);

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Next");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Your games").is_some());
    assert!(visible_text_position(&output, "No folder chosen yet").is_some());
    click_text(&ctx, &mut app, &output, "Next");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Controls").is_some());
    assert!(
        visible_text_position(&output, "Z  X").is_some(),
        "A and B keys"
    );
    click_text(&ctx, &mut app, &output, "Start playing");
    assert!(!app.welcome.open);
    assert!(app.settings.welcome_done);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_cartridge_prompt_waits_until_the_welcome_guide_closes() {
    let directory = test_directory("welcome-prompt");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    app.session.carts.prompt = Some(crate::session::CartPrompt {
        message: Some("Could not load the cartridge".to_owned()),
    });
    app.open_welcome();
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Choose a cartridge").is_none());
    click_text(&ctx, &mut app, &output, "Next");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Your games").is_some());
    click_text(&ctx, &mut app, &output, "Skip");
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Choose a cartridge").is_some());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_games_folder_chosen_in_the_welcome_guide_opens_the_home_screen() {
    let directory = test_directory("welcome-library");
    let mut app = launch(&directory, None);
    app.settings.developer_mode = false;
    assert!(app.session.carts.prompt.as_ref().is_some_and(|p| p.message.is_none()));
    app.open_welcome();
    let roms = directory.join("roms");
    write_cart(&roms, "Alpha Quest.tgc", b"ALPHAQST ", 1);
    app.settings.library_folder = Some(roms);
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Skip");
    assert!(app.session.carts.prompt.is_none());
    assert!(app.library.open && app.library.startup);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_cartridge_prompt_waits_for_the_controls_window_the_guide_opens() {
    let directory = test_directory("welcome-controls");
    let mut app = launch(&directory, None);
    app.settings.developer_mode = false;
    app.open_welcome();
    app.welcome.step = crate::welcome::Step::Controls;
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let label = "Change controls\u{2026}";
    click_text(&ctx, &mut app, &output, label);
    assert!(app.input.controls.open);
    assert!(app.session.carts.prompt.is_some(), "no games folder: the prompt stays");
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Choose a cartridge").is_none());
    app.set_controls_open(false, &ctx);
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Choose a cartridge").is_some());
    let _ = fs::remove_dir_all(directory);
}
