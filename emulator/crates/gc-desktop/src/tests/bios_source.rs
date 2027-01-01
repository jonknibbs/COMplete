//! The open BIOS and the player's own: which one starts, and switching.

use super::*;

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
fn bios_submenu_loads_from_environment_or_reports_the_error() {
    let directory = test_directory("bios-menu");
    let mut app = test_app(directory.join("controls.txt"));
    // Without a BIOS (a clone with no ROMs) the error is a toast, not the status.
    let expected = crate::bios_source::load_bios_from_env().map(|_| ());
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "File");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    click_text(&ctx, &mut app, &output, "Load from GC_ROM_DIR");
    match expected {
        Ok(()) => assert_eq!(app.session.status, "BIOS loaded; machine reset"),
        Err(error) => assert_eq!(toast(&app), error),
    }
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Load BIOS…").is_none());
    if directory.exists() {
        fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn chosen_bios_files_that_do_not_load_leave_the_window_saying_what_to_do() {
    let directory = test_directory("bios-needed");
    fs::create_dir_all(&directory).unwrap();
    let mut app =
        DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    app.settings.bios = Some((directory.join("gone.bin"), directory.join("gone2.bin")));
    app.load_last_bios(None);
    let problem = app.session.bios_problem.clone().unwrap();
    assert!(
        problem.starts_with("Could not load the last used BIOS: "),
        "{problem}"
    );
    assert!(app.session.system.is_none(), "not swapped for the open BIOS");
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in [
        "BIOS needed",
        "Choose BIOS files…",
        "Choose a folder…",
        "Use the open BIOS",
    ] {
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
    let mut app =
        DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    app.settings.bios = Some((internal, external));
    app.load_last_bios(Some(env));
    let message = app.session.bios_problem.unwrap();
    assert!(!message.contains(".."), "{message}");
    assert!(
        message.contains("both. Could not load the last used BIOS"),
        "{message}"
    );
}

#[test]
fn the_open_bios_starts_until_another_is_chosen() {
    let directory = test_directory("open-bios-default");
    fs::create_dir_all(&directory).unwrap();
    let new_app =
        || DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    let info = |app: &DesktopApp| {
        let bios = app.session.system.as_ref().unwrap().bus().bios();
        bios.info()
    };
    let open = crate::bios_source::open_bios().info();

    // A new player, even with a default folder that holds no BIOS.
    for env_error in [None, Some("No BIOS in the folder.".to_owned())] {
        let mut app = new_app();
        app.load_last_bios(env_error);
        assert_eq!(info(&app), open);
        assert_eq!(app.session.bios_problem, None);
        assert!(app.settings.uses_open_bios());
    }

    // The player's own files win, now and at the next start.
    fs::write(directory.join("internal.bin"), [0u8; INTERNAL_SIZE]).unwrap();
    fs::write(directory.join("external.bin"), vec![0u8; KERNEL_SIZE]).unwrap();
    let mut app = new_app();
    app.load_last_bios(None);
    app.load_bios_folder(&directory);
    assert_ne!(info(&app), open);
    let mut app = new_app();
    app.load_last_bios(None);
    assert_ne!(info(&app), open);
    assert!(!app.settings.uses_open_bios());

    // Until the open BIOS is chosen, which the next start keeps to.
    app.choose_open_bios();
    assert_eq!(info(&app), open);
    let mut app = new_app();
    app.load_startup_bios();
    assert_eq!(info(&app), open);
    app.load_bios_folder(&directory);
    assert!(!new_app().settings.uses_open_bios());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_open_bios_can_be_chosen_from_the_menu_and_the_welcome_guide() {
    let directory = test_directory("open-bios-choose");
    fs::create_dir_all(&directory).unwrap();
    let open = crate::bios_source::open_bios().info();
    let ctx = egui::Context::default();
    let info = |app: &DesktopApp| app.session.system.as_ref().unwrap().bus().bios().info();

    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let _ = click_text(&ctx, &mut app, &output, "File");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_menu_item(&ctx, &mut app, &output, "BIOS", "Use the open BIOS");
    drop(output);
    assert_eq!(info(&app), open);

    // The guide: nothing to set up, and a failed choice says why.
    app.open_welcome();
    ui_frame(&ctx, &mut app, vec![]);
    app.load_bios_folder(&directory.join("states"));
    let problem = app.session.bios_problem.clone().unwrap();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, &problem).is_some());
    assert_eq!(info(&app), open, "the BIOS in use stays");

    // Chosen files that are gone: the guide's button gets past them.
    let mut app =
        DesktopApp::with_settings(None, String::new(), Ok(directory.join("controls.txt")));
    app.settings.open_bios = false;
    app.settings.bios = Some((directory.join("gone.bin"), directory.join("gone2.bin")));
    app.load_last_bios(None);
    app.open_welcome();
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let button = *visible_text_positions(&output, "Use the open BIOS")
        .last()
        .unwrap();
    click_at(&ctx, &mut app, button);
    assert_eq!(info(&app), open);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_quick_save_keeps_a_state_made_with_another_bios() {
    let directory = test_directory("states-two-bioses");
    let mut app = test_app(directory.join("controls.txt"));
    app.quick_save();
    let slot = app.session.slot_path().unwrap();
    let first = fs::read(&slot).unwrap();
    app.quick_save();
    let files = || fs::read_dir(slot.parent().unwrap()).unwrap().count();
    assert_eq!(files(), 2, "the same BIOS: replaced");

    app.choose_open_bios();
    app.quick_save();
    assert_eq!(files(), 4, "both states and their pictures");
    let kernel = zero_bios().info().kernel_crc;
    let kept = slot.with_file_name(format!("slot1-bios-{kernel:08X}.gcs"));
    assert_eq!(fs::read(&kept).unwrap(), first);
    assert!(toast(&app).contains("made with another BIOS"), "{}", toast(&app));
    app.quick_load();
    assert!(toast(&app).contains("Loaded"), "{}", toast(&app));

    // Back and forth again: the state kept first is still there.
    app.install_bios(zero_bios(), None, "Test BIOS");
    app.quick_save();
    app.choose_open_bios();
    app.quick_save();
    assert_eq!(files(), 8, "four states and their pictures");
    assert_eq!(fs::read(&kept).unwrap(), first);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_cartridge_opened_on_the_first_run_waits_for_the_welcome_guide() {
    let directory = test_directory("open-bios-guide");
    let (cart, _) = write_cart(&directory, "Game.tgc", b"ALPHAQST ", 1);
    let mut app = launch(&directory, Some(cart));
    assert!(app.session.running);
    app.open_welcome();
    let ctx = egui::Context::default();
    let frame = |app: &DesktopApp| app.session.system.as_ref().unwrap().frame();
    let start = frame(&app);
    let run = |app: &mut DesktopApp| {
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ui_frame(&ctx, app, vec![]);
        }
    };
    run(&mut app);
    assert_eq!(frame(&app), start, "nothing plays behind the guide");
    app.welcome.open = false;
    run(&mut app);
    assert!(frame(&app) > start);
    let _ = fs::remove_dir_all(directory);
}
