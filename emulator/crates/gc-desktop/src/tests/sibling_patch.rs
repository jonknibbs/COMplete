//! Patch files beside a cartridge: Apply, Ask first and Ignore, and the
//! status-bar badge naming the applied patch.

use super::*;
use crate::sibling_patch::SiblingPatchMode;
use egui_phosphor::regular as icon;

/// Writes a cartridge and an IPS patch beside it that changes one byte.
/// Returns the cartridge path and its CRC32 as on disk.
fn cart_with_patch(directory: &Path) -> (PathBuf, u32) {
    named_cart_with_patch(directory, "game")
}

fn named_cart_with_patch(directory: &Path, stem: &str) -> (PathBuf, u32) {
    let (cart, crc) = write_cart(directory, &format!("{stem}.tgc"), b"PATCHME  ", 0x11);
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x01, 0x99]);
    ips.extend_from_slice(b"EOF");
    fs::write(directory.join(format!("{stem}.ips")), ips).unwrap();
    (cart, crc)
}

/// Saves Ask first as the setting for the next [`launch`].
fn save_ask_setting(directory: &Path) {
    let settings = DesktopSettings {
        sibling_patches: SiblingPatchMode::Ask,
        ..DesktopSettings::default()
    };
    settings.save(&directory.join(settings::FILE_NAME)).unwrap();
}

/// The CRC32 of the image in slot 1, as inserted.
fn inserted_crc(app: &DesktopApp) -> u32 {
    app.session.carts.files[0].as_ref().unwrap().0
}

#[test]
fn apply_patches_the_cartridge_and_names_the_patch_until_ejected() {
    let directory = test_directory("sibling-apply");
    let (cart, crc) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    assert_eq!(app.settings.sibling_patches, SiblingPatchMode::Apply);
    app.insert_cart_file(0, &cart).unwrap();
    assert_ne!(inserted_crc(&app), crc);
    assert!(app.session.status.contains("applied patch file game.ips"), "{}", app.session.status);
    assert_eq!(app.session.carts.sibling.applied(0).unwrap().name, "game.ips");

    let ctx = egui::Context::default();
    app.session.running = false;
    let badge = format!("{} game.ips", icon::BANDAIDS);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, &badge).is_some(), "the badge names it");

    app.eject_cart(0);
    assert!(app.session.carts.sibling.applied(0).is_none());
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, &badge).is_none());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn ignore_runs_the_cartridge_as_it_is_on_disk() {
    let directory = test_directory("sibling-ignore");
    let (cart, crc) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.sibling_patches = SiblingPatchMode::Ignore;
    app.insert_cart_file(0, &cart).unwrap();
    assert_eq!(inserted_crc(&app), crc);
    assert!(app.session.carts.sibling.applied(0).is_none());
    assert!(app.session.carts.sibling.question().is_none());
    assert!(!app.session.status.contains("game.ips"), "{}", app.session.status);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_patch_applied_is_the_one_the_player_saw() {
    let directory = test_directory("sibling-ask-swap");
    let (cart, _) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.carts.sibling.question().is_some());
    // The file changes while the question is open: a different byte value.
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x01, 0x42]);
    ips.extend_from_slice(b"EOF");
    fs::write(directory.join("game.ips"), ips).unwrap();
    app.answer_sibling_patch(true);
    let rom = fs::read(&cart).unwrap();
    let mut seen = rom.clone();
    seen[0x100] = 0x99;
    assert_eq!(inserted_crc(&app), gc_core::Cart::from_bytes(&seen).unwrap().file_crc);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn step_waits_for_the_patch_question_too() {
    let directory = test_directory("sibling-ask-step");
    let (cart, _) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = true;
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.carts.sibling.question().is_some());
    let cycles = app.session.system.as_ref().unwrap().cycles();
    let ctx = egui::Context::default();
    let f10 = |pressed| key_event(egui::Key::F10, pressed);
    ui_frame(&ctx, &mut app, vec![f10(true), f10(false)]);
    assert_eq!(app.session.system.as_ref().unwrap().cycles(), cycles);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn ask_shows_the_patch_and_waits_for_an_answer() {
    let directory = test_directory("sibling-ask");
    let (cart, crc) = cart_with_patch(&directory);
    let patch_crc = gc_core::crc32::crc32(&fs::read(directory.join("game.ips")).unwrap());
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.insert_cart_file(0, &cart).unwrap();
    assert_eq!(inserted_crc(&app), crc, "unpatched until allowed");
    let question = app.session.carts.sibling.question().unwrap();
    assert_eq!((question.name.as_str(), question.crc), ("game.ips", patch_crc));

    // The question shows the file's name and CRC32, and no frame runs.
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Apply the patch file?").is_some());
    assert!(visible_text_position(&output, &format!("{patch_crc:08X}")).is_some());
    std::thread::sleep(std::time::Duration::from_millis(40));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.session.system.as_ref().unwrap().frame(), 0);

    let _ = click_text(&ctx, &mut app, &output, "Apply patch");
    assert!(app.session.carts.sibling.question().is_none());
    assert_ne!(inserted_crc(&app), crc);
    assert_eq!(app.session.carts.sibling.applied(0).unwrap().name, "game.ips");
    assert!(app.session.running);

    // The answer holds for this session: no second question.
    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.carts.sibling.question().is_none());
    assert_ne!(inserted_crc(&app), crc);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn ask_refused_runs_unpatched_and_is_not_asked_again() {
    let directory = test_directory("sibling-refuse");
    let (cart, crc) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.insert_cart_file(0, &cart).unwrap();
    app.answer_sibling_patch(false);
    assert!(app.session.carts.sibling.question().is_none());
    assert!(app.session.carts.sibling.applied(0).is_none());
    assert_eq!(inserted_crc(&app), crc);
    assert!(app.session.running, "emulation carries on unpatched");

    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.carts.sibling.question().is_none());
    assert_eq!(inserted_crc(&app), crc);

    // A changed patch file is a new question.
    fs::write(directory.join("game.ips"), b"PATCH\x00\x01\x00\x00\x01\x55EOF").unwrap();
    app.insert_cart_file(0, &cart).unwrap();
    assert!(app.session.carts.sibling.question().is_some());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn both_slots_are_asked_in_turn_at_startup() {
    let directory = test_directory("sibling-two-slots");
    let (alpha, crc) = named_cart_with_patch(&directory, "alpha");
    let (beta, _) = named_cart_with_patch(&directory, "beta");
    let mut app = launch(&directory, None);
    app.choose_startup_cart(&alpha);
    app.insert_cart_file(1, &beta).unwrap();
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.save_settings();

    let mut app = launch(&directory, None);
    assert_eq!(app.session.carts.sibling.question().unwrap().name, "alpha.ips");
    app.answer_sibling_patch(true);
    assert_eq!(app.session.carts.sibling.question().unwrap().name, "beta.ips");
    app.answer_sibling_patch(false);
    assert!(app.session.carts.sibling.question().is_none());
    assert_ne!(slot_crc(&app, 0), Some(crc), "slot 1 patched");
    assert_eq!(slot_crc(&app, 1), Some(crc), "slot 2 as on disk");
    assert_eq!(app.session.carts.files[0].as_ref().unwrap().0, slot_crc(&app, 0).unwrap());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn allowing_a_patch_keeps_the_launch_and_the_remembered_cartridge() {
    let directory = test_directory("sibling-launch");
    let (cart, crc) = cart_with_patch(&directory);
    save_ask_setting(&directory);

    // From the command line: answering does not make it the startup cart.
    let mut app = launch(&directory, Some(cart.clone()));
    assert!(app.session.carts.sibling.question().is_some());
    app.answer_sibling_patch(true);
    assert_ne!(slot_crc(&app, 0), Some(crc));
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.cart.is_none());
    assert!(app.session.running);

    // Boot into game stays armed through the answer.
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.insert_cart_file(0, &cart).unwrap();
    app.boot_into_game();
    assert!(app.session.carts.fast_launch);
    app.answer_sibling_patch(true);
    assert!(app.session.carts.fast_launch);
    assert_ne!(slot_crc(&app, 0), Some(crc));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn an_allowed_patch_still_boots_straight_into_the_game() {
    let Ok((bios, _)) = crate::bios_source::load_bios_from_env() else {
        return;
    };
    let directory = test_directory("sibling-direct");
    let (cart, _) = cart_with_patch(&directory);
    let mut app = test_app(directory.join("controls.txt"));
    app.install_bios(bios, None, "Original BIOS");
    app.settings.sibling_patches = SiblingPatchMode::Ask;
    app.settings.cart_start = CartStart::Direct;
    app.insert_cart_file(0, &cart).unwrap();
    let armed = |app: &DesktopApp| app.session.system.as_ref().unwrap().boot_shortcut_armed();
    assert!(armed(&app));
    app.answer_sibling_patch(true);
    assert!(armed(&app), "the power-on for the patch drops it");
    assert!(app.session.carts.fast_launch);
    let _ = fs::remove_dir_all(directory);
}

/// Answering the BIOS's question about saved data runs frames: not before the
/// patch question is answered, either way.
#[test]
fn saved_data_waits_for_the_patch_question() {
    for allow in [false, true] {
        let directory = test_directory("sibling-keep");
        let (cart, _) = cart_with_patch(&directory);
        let mut app = test_app(directory.join("controls.txt"));
        app.choose_open_bios();
        app.settings.sibling_patches = SiblingPatchMode::Ask;
        let system = app.session.system.as_mut().unwrap();
        system.set_battery_ram(true);
        for _ in 0..300 {
            system.run_frame();
        }
        assert!(system.battery_ram_signed());
        app.insert_cart_file(0, &cart).unwrap();
        let frame = |app: &DesktopApp| app.session.system.as_ref().unwrap().frame();
        assert_eq!(frame(&app), 0);
        app.answer_sibling_patch(allow);
        assert!((1..60).contains(&frame(&app)), "{allow}: {}", frame(&app));
        let _ = fs::remove_dir_all(directory);
    }
}
