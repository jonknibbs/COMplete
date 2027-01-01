//! Battery-backed extended RAM kept between sessions.

use super::*;
use gc_core::system::BATTERY_SIGNATURE_ADDR;

const SIGNATURE: usize = (BATTERY_SIGNATURE_ADDR - 0xE000) as usize;
/// A byte in the BIOS high-score table, which both BIOSes zero on "clear".
const SCORE: usize = 0xFC60 - 0xE000;

fn sign_and_mark(app: &mut DesktopApp, mark: u8) {
    let ram = &mut app.session.system.as_mut().unwrap().bus_mut().ext_ram_mut();
    ram[SIGNATURE..SIGNATURE + 4].fill(0xAA);
    ram[SCORE] = mark;
}

fn ext_ram(app: &DesktopApp) -> &[u8] {
    &app.session.system.as_ref().unwrap().bus().ext_ram()[..]
}

#[test]
fn battery_ram_survives_power_cycles_and_new_sessions() {
    let directory = test_directory("battery");
    let file = directory.join(crate::battery::FILE_NAME);
    let mut app = launch(&directory, None);
    assert!(app.session.system.as_ref().unwrap().battery_ram());
    sign_and_mark(&mut app, 0x5A);

    // Power-cycling keeps the RAM and saves it.
    app.boot();
    assert_eq!(ext_ram(&app)[SCORE], 0x5A);
    assert_eq!(fs::read(&file).unwrap(), ext_ram(&app));

    // Changes are saved on the periodic check.
    app.session.system.as_mut().unwrap().bus_mut().ext_ram_mut()[SCORE] = 0x5B;
    while app.session.system.as_ref().unwrap().frame() < crate::battery::SAVE_EVERY_FRAMES {
        app.run_one_frame();
    }
    assert_eq!(fs::read(&file).unwrap()[SCORE], 0x5B);

    // A new session starts from the file, and so does a BIOS change.
    let mut app = launch(&directory, None);
    assert_eq!(ext_ram(&app)[SCORE], 0x5B);
    app.session.system.as_mut().unwrap().bus_mut().ext_ram_mut()[SCORE] = 0x5C;
    app.install_bios(zero_bios(), None, "Other BIOS");
    assert_eq!(ext_ram(&app)[SCORE], 0x5C);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn battery_file_of_the_wrong_size_is_ignored_with_a_notice() {
    let directory = test_directory("battery-bad");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join(crate::battery::FILE_NAME), [1, 2, 3]).unwrap();
    let app = launch(&directory, None);
    assert!(ext_ram(&app).iter().all(|&b| b == 0));
    assert!(
        app.session.status.contains("3 bytes instead of 8192"),
        "{}",
        app.session.status
    );
    // A huge file is refused without reading it all, and moved aside too.
    let file = directory.join(crate::battery::FILE_NAME);
    fs::File::create(&file).unwrap().set_len(1 << 30).unwrap();
    let app = launch(&directory, None);
    assert!(ext_ram(&app).iter().all(|&b| b == 0));
    assert!(
        app.session.status.contains("more than 8192 bytes instead of 8192"),
        "{}",
        app.session.status
    );
    assert!(!file.exists());
    let _ = fs::remove_dir_all(directory);
}

/// A folder in the file's place makes every save fail.
#[test]
fn a_failed_save_is_shown_until_one_succeeds() {
    let directory = test_directory("battery-blocked");
    let file = directory.join(crate::battery::FILE_NAME);
    let mut app = launch(&directory, None);
    let _ = fs::remove_file(&file);
    fs::create_dir_all(&file).unwrap();
    sign_and_mark(&mut app, 0x5A);
    app.toasts.clear();
    while app.session.system.as_ref().unwrap().frame() < crate::battery::SAVE_EVERY_FRAMES {
        app.run_one_frame();
    }
    let (kind, text) = app.toasts.latest().unwrap();
    assert_eq!(kind, ToastKind::Error);
    assert!(text.contains("Could not save high scores"), "{text}");
    assert!(app.session.battery.save_error.is_some());

    // The same failure again shows no second toast.
    app.toasts.clear();
    let system = app.session.system.as_ref().unwrap();
    assert_eq!(app.session.battery.save(system), None);
    assert!(app.session.battery.save_error.is_some());

    fs::remove_dir(&file).unwrap();
    assert_eq!(app.session.battery.save(system), None);
    assert_eq!(app.session.battery.save_error, None);
    assert_eq!(fs::read(&file).unwrap()[SCORE], 0x5A);
    let _ = fs::remove_dir_all(directory);
}

/// The score in each copy of replaced RAM, oldest first.
fn copied_scores(directory: &Path) -> Vec<u8> {
    let Ok(entries) = fs::read_dir(directory.join(crate::battery::COPIES_DIR)) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths.iter().map(|path| fs::read(path).unwrap()[SCORE]).collect()
}

#[test]
fn every_state_load_keeps_the_newer_ram_it_replaces() {
    let directory = test_directory("battery-state");
    let file = directory.join(crate::battery::FILE_NAME);
    let mut app = launch(&directory, None);
    sign_and_mark(&mut app, 1);
    app.quick_save();
    app.quick_load();
    assert!(copied_scores(&directory).is_empty(), "the state changed nothing");

    // The newer score was never saved to the file; the copy has it.
    sign_and_mark(&mut app, 2);
    app.quick_load();
    assert_eq!(ext_ram(&app)[SCORE], 1);
    assert_eq!(copied_scores(&directory), [2]);
    assert!(toast(&app).contains(crate::battery::COPIES_DIR), "{}", toast(&app));

    // Loading again at once loses nothing, so it copies nothing.
    app.quick_load();
    assert_eq!(copied_scores(&directory), [2]);

    // A later load in the session copies again, without repeating the note.
    sign_and_mark(&mut app, 3);
    app.quick_load();
    assert_eq!(copied_scores(&directory), [2, 3]);
    assert!(!toast(&app).contains(crate::battery::COPIES_DIR), "{}", toast(&app));
    app.boot();
    assert_eq!(fs::read(&file).unwrap()[SCORE], 1);

    // So does the next session, which keeps the earlier copies.
    let mut app = launch(&directory, None);
    app.quick_save();
    sign_and_mark(&mut app, 4);
    app.quick_load();
    assert_eq!(copied_scores(&directory), [2, 3, 4]);
    let _ = fs::remove_dir_all(directory);
}

/// An app whose slot 1 holds score 1, with a copy for each of `names`
/// (scores 0, 1, 2...).
fn app_with_copies(directory: &Path, names: impl Iterator<Item = String>) -> DesktopApp {
    let copies = directory.join(crate::battery::COPIES_DIR);
    let mut app = launch(directory, None);
    sign_and_mark(&mut app, 1);
    app.quick_save();
    fs::create_dir_all(&copies).unwrap();
    for (score, name) in names.enumerate() {
        let ram = vec![score as u8; gc_core::bus::EXT_RAM_SIZE];
        fs::write(copies.join(name), ram).unwrap();
    }
    app
}

/// A day of retrying from a save state must not push out an earlier day's
/// copy, nor the first of its own day.
#[test]
fn the_first_copy_of_each_day_outlasts_the_others() {
    let directory = test_directory("battery-copies");
    let names = std::iter::once("2020-01-01 120000.000.bin".to_owned())
        .chain((1..100).map(|n| format!("2020-01-02 120000.{n:03}.bin")));
    let mut app = app_with_copies(&directory, names);
    for score in [200, 201] {
        sign_and_mark(&mut app, score);
        app.quick_load();
    }
    let scores = copied_scores(&directory);
    assert_eq!(scores.len(), 100);
    // 2 and 3 went: the oldest that do not begin a day.
    assert_eq!(scores[..3], [0, 1, 4]);
    assert_eq!(scores[98..], [200, 201]);
    let _ = fs::remove_dir_all(directory);
}

/// Copies dated later than now (the clock was wrong) sort after a new one,
/// and with one copy a day there is only a day's first to remove.
#[test]
fn a_new_copy_is_never_the_one_removed() {
    let directory = test_directory("battery-copies-future");
    let names = (0..100).map(|n| format!("{}-01-01 120000.000.bin", 9000 + n));
    let mut app = app_with_copies(&directory, names);
    sign_and_mark(&mut app, 200);
    app.quick_load();
    let scores = copied_scores(&directory);
    assert_eq!(scores.len(), 100);
    assert_eq!(scores[..2], [200, 1]);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_file_is_not_replaced_until_the_ram_before_a_state_is_kept() {
    let directory = test_directory("battery-state-blocked");
    let file = directory.join(crate::battery::FILE_NAME);
    let copies = directory.join(crate::battery::COPIES_DIR);
    let mut app = launch(&directory, None);
    sign_and_mark(&mut app, 1);
    app.quick_save();
    sign_and_mark(&mut app, 2);
    app.boot();
    // A file in the folder's place.
    fs::write(&copies, b"").unwrap();
    app.quick_load();
    assert_eq!(app.toasts.latest().unwrap().0, ToastKind::Error);
    app.boot();
    assert_eq!(fs::read(&file).unwrap()[SCORE], 2, "still the newer data");

    fs::remove_file(&copies).unwrap();
    app.boot();
    assert_eq!(copied_scores(&directory), [2]);
    assert_eq!(fs::read(&file).unwrap()[SCORE], 1);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn auto_launch_answers_the_keep_data_prompt_only_on_a_warm_boot() {
    let directory = test_directory("battery-keep");
    let mut app = launch(&directory, None);
    let system = app.session.system.as_ref().unwrap();
    assert!(!AutoLaunch::for_boot(system).keep_data, "cold boot");
    sign_and_mark(&mut app, 1);
    let mut auto = AutoLaunch::for_boot(app.session.system.as_ref().unwrap());
    assert!(auto.keep_data);

    let mut input = InputState::default();
    auto.apply(KEEP_DATA_FRAMES.start - 1, &mut input);
    assert_eq!(input.buttons, 0);
    auto.apply(KEEP_DATA_FRAMES.start, &mut input);
    assert_eq!(input.buttons, button::A);
    auto.apply(KEEP_DATA_FRAMES.end, &mut input);
    assert_eq!(input.buttons, 0, "A is released after the prompt");
    let _ = fs::remove_dir_all(directory);
}

/// The battery RAM `bios` sets up, marked so that clearing it shows.
fn saved_data(bios: &Bios) -> crate::battery::ExtRam {
    let mut system = System::new(bios.clone());
    for _ in 0..300 {
        system.run_frame();
    }
    assert!(system.battery_ram_signed(), "the BIOS set its store up");
    let mut ram = Box::new(*system.ext_ram());
    ram[SCORE] = 0x5A;
    ram
}

fn keeps_data_without_asking(app: &mut DesktopApp) {
    use crate::cart_start::CartStart;
    let data = saved_data(app.session.system.as_ref().unwrap().bus().bios());
    let boot = |app: &mut DesktopApp, start| {
        app.session.system.as_mut().unwrap().load_ext_ram(&data);
        app.settings.cart_start = start;
        app.boot();
    };
    for start in CartStart::ALL {
        app.settings.ask_keep_data = false;
        boot(app, start);
        let system = app.session.system.as_ref().unwrap();
        assert!((1..60).contains(&system.frame()), "{start:?}: {}", system.frame());
        assert_eq!(system.ext_ram()[SCORE], 0x5A);
        assert_eq!(system.bus().input().buttons, 0);
        if let Some(auto) = &app.session.carts.auto_launch {
            assert!(!auto.keep_data, "{start:?}: already answered at {}", system.frame());
        }
        // The BIOS carries on to the cartridge, if it was asked to.
        for _ in 0..3000 {
            app.run_one_frame();
        }
        let system = app.session.system.as_ref().unwrap();
        let launched = system.frame_owner() == gc_core::presentation::FrameOwner::Cartridge;
        assert_eq!(launched, start != CartStart::Menu, "{start:?}");
        if start == CartStart::Menu {
            assert_eq!(system.ext_ram()[SCORE], 0x5A, "kept to the menu");
        }
    }
    app.settings.ask_keep_data = true;
    boot(app, CartStart::Menu);
    assert_eq!(app.session.system.as_ref().unwrap().frame(), 0, "left to the player");

    // Hidden frames would run past a breakpoint.
    app.settings.ask_keep_data = false;
    app.session.system.as_mut().unwrap().set_breakpoints(vec![0x1000]);
    boot(app, CartStart::Menu);
    let system = app.session.system.as_mut().unwrap();
    assert_eq!(system.frame(), 0, "left to the player");
    system.set_breakpoints(Vec::new());

    // Signed, but the BIOS sets a damaged store up again without asking.
    let mut damaged = data.clone();
    damaged[0] = 0;
    system.power_on();
    system.load_ext_ram(&damaged);
    assert!(!crate::keep_data::answer(system), "there was no question");

    reset_keeps_data_without_asking(app, &data);
}

/// B clears the data if the question is there to see it.
fn reset_keeps_data_without_asking(app: &mut DesktopApp, data: &crate::battery::ExtRam) {
    let ctx = egui::Context::default();
    for ask in [false, true] {
        app.settings.ask_keep_data = ask;
        app.settings.cart_start = crate::cart_start::CartStart::Menu;
        app.boot();
        for _ in 0..600 {
            app.run_one_frame();
        }
        app.session.system.as_mut().unwrap().load_ext_ram(data);
        let reset = crate::ui::RunRequests { reset: true, ..Default::default() };
        app.apply_run_requests(&ctx, &reset);
        let system = app.session.system.as_mut().unwrap();
        for frame in 0..600 {
            system.input_mut().buttons = if frame < 20 { 0 } else { button::B };
            system.run_frame();
        }
        system.input_mut().buttons = 0;
        assert_eq!(system.ext_ram()[SCORE] == 0x5A, !ask, "asked: {ask}");
    }
}

fn demo_cart() -> Cart {
    Cart::from_bytes(include_bytes!("../../../../demo/carts/demo.tgc")).unwrap()
}

#[test]
fn the_open_bios_keeps_saved_data_without_asking() {
    let directory = test_directory("keep-open");
    let mut app = test_app(directory.join("controls.txt"));
    app.choose_open_bios();
    let system = app.session.system.as_mut().unwrap();
    system.set_battery_ram(true);
    system.insert_cart(0, demo_cart());
    keeps_data_without_asking(&mut app);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_original_bios_keeps_saved_data_without_asking() {
    let Ok((bios, _)) = crate::bios_source::load_bios_from_env() else {
        return;
    };
    let directory = test_directory("keep-original");
    let mut app = test_app(directory.join("controls.txt"));
    app.install_bios(bios, None, "Original BIOS");
    let system = app.session.system.as_mut().unwrap();
    system.set_battery_ram(true);
    system.insert_cart(0, demo_cart());
    keeps_data_without_asking(&mut app);
    let _ = fs::remove_dir_all(directory);
}
