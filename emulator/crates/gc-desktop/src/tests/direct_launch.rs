//! Boot into game and the "Boot straight into the game" startup setting.

use super::session::skip_rom_test;
use super::*;
use gc_core::presentation::FrameOwner;

#[test]
fn boot_into_game_needs_a_slot_1_cartridge() {
    let mut app = test_app(test_directory("boot-into-game-empty").join("controls.txt"));
    app.boot_into_game();
    assert!(!app.session.fast_launching());
    assert!(!app.session.running);
    assert!(
        app.session.status.contains("slot 1"),
        "{}",
        app.session.status
    );
}

/// An app on the real BIOS with Sonic Jam in slot 1, or `None` (the test is
/// then skipped) without them.
fn sonic_jam_app(name: &str) -> Option<DesktopApp> {
    let Some(dir) = gc_core::bios::default_rom_dir() else {
        skip_rom_test("no ROM folder");
        return None;
    };
    let cart_path = dir.join("Sonic Jam (1998) (71-734).tgc");
    let (Ok(bios), Ok(rom)) = (Bios::find_in_dir(&dir), fs::read(&cart_path)) else {
        skip_rom_test(&format!("BIOS or {} missing", cart_path.display()));
        return None;
    };
    let mut app = DesktopApp::with_settings(
        Some(System::with_registry(bios, gc_enhance::REGISTRY)),
        "Test machine".to_owned(),
        Ok(test_directory(name).join("controls.txt")),
    );
    app.session.running = false;
    app.session
        .system
        .as_mut()
        .unwrap()
        .insert_cart(0, Cart::from_bytes(&rom).unwrap());
    Some(app)
}

/// Fast-forwards until Boot into game is over, and returns the frame.
fn finish_fast_launch(app: &mut DesktopApp) -> u64 {
    for _ in 0..1000 {
        if !app.session.fast_launching() {
            break;
        }
        app.run_fast_launch(Duration::from_millis(25));
    }
    assert!(!app.session.fast_launching(), "{}", app.session.status);
    app.session.system.as_ref().unwrap().frame()
}

/// With the real BIOS, Boot into game reaches the cartridge's own code
/// without any paced frames, and without the BIOS intro: long before the
/// menu tap would have been due.
#[test]
fn boot_into_game_launches_directly_into_the_cartridge() {
    let Some(mut app) = sonic_jam_app("boot-into-game") else {
        return;
    };
    app.boot_into_game();
    assert!(app.session.fast_launching() && app.session.running);
    assert!(app.session.system.as_ref().unwrap().boot_shortcut_armed());
    let frame = finish_fast_launch(&mut app);
    assert_eq!(app.session.status, "Booted into the cartridge");
    let system = app.session.system.as_ref().unwrap();
    assert_eq!(system.frame_owner(), FrameOwner::Cartridge);
    assert!(!system.boot_shortcut_armed(), "dropped at the hand-over");
    assert!(
        frame < AUTO_LAUNCH_FRAME,
        "stopped at frame {frame}: the BIOS intro was not skipped"
    );
    assert!(
        frame > 240,
        "stopped at frame {frame}, before the BIOS cartridge animation ends"
    );
    assert!(
        app.session.carts.auto_launch.is_none(),
        "no tap once in the game"
    );
    assert!(!app.session.cartridge_tap.active());
    eprintln!("boot into game reached frame {frame}");
}

/// The startup setting does at every power-on what Boot into game does once.
#[test]
fn boot_straight_into_the_game_setting_applies_to_every_power_on() {
    let Some(mut app) = sonic_jam_app("boot-straight-setting") else {
        return;
    };
    app.settings.cart_start = CartStart::Direct;
    app.boot();
    app.session.running = true;
    assert!(app.session.fast_launching());
    let frame = finish_fast_launch(&mut app);
    assert!(frame < AUTO_LAUNCH_FRAME, "stopped at frame {frame}");
    assert_eq!(
        app.session.system.as_ref().unwrap().frame_owner(),
        FrameOwner::Cartridge
    );
}

/// On a BIOS whose code is not known nothing is armed in the machine: the
/// tap on its menu does the launch, as before.
#[test]
fn an_unknown_bios_is_left_to_the_menu_tap() {
    let directory = test_directory("direct-unknown-bios");
    let (game, _) = write_cart(&directory, "game.tgc", b"GAME     ", 0x11);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.cart_start = CartStart::Direct;
    app.insert_cart_file(0, &game).unwrap();
    assert!(app.session.carts.fast_launch && app.session.carts.auto_launch.is_some());
    assert!(!app.session.system.as_ref().unwrap().boot_shortcut_armed());
    assert!(
        app.session.status.contains("booting into it"),
        "{}",
        app.session.status
    );

    app.eject_cart(0);
    assert!(
        !app.session.carts.fast_launch && app.session.carts.auto_launch.is_none(),
        "an empty slot 1 cannot be launched"
    );
    fs::remove_dir_all(&directory).unwrap();
}

/// The open BIOS in `demo/`, with the studio's demo cart in slot 1.
fn open_bios_app(name: &str) -> DesktopApp {
    let bios = Bios::from_bytes(
        include_bytes!("../../../../demo/open-internal.bin"),
        include_bytes!("../../../../demo/open-kernel.bin"),
    )
    .unwrap();
    let mut app = DesktopApp::with_settings(
        Some(System::with_registry(bios, gc_enhance::REGISTRY)),
        "Test machine".to_owned(),
        Ok(test_directory(name).join("controls.txt")),
    );
    app.session.running = false;
    let cart = Cart::from_bytes(include_bytes!("../../../../demo/carts/demo.tgc")).unwrap();
    app.session.system.as_mut().unwrap().insert_cart(0, cart);
    app
}

/// The open BIOS's settings block in battery RAM (`FFF0`-`FFF7`).
fn open_bios_settings(app: &DesktopApp) -> [u8; 8] {
    app.session.system.as_ref().unwrap().ext_ram()[0x1FF0..0x1FF8]
        .try_into()
        .unwrap()
}

/// The open BIOS is asked, through its own settings, to start the cartridge
/// without its intro and menu; once it has, the settings are the player's
/// own again (here: its defaults, the menu and the intro).
#[test]
fn boot_into_game_on_the_open_bios_uses_its_settings_for_the_boot_only() {
    let mut app = open_bios_app("boot-into-game-open-bios");
    app.boot_into_game();
    assert!(app.session.fast_launching() && app.session.running);
    assert_eq!(open_bios_settings(&app), *b"OB\x01\0\0\0\x01\0");
    let frame = finish_fast_launch(&mut app);
    assert_eq!(app.session.status, "Booted into the cartridge");
    assert!(frame < 400, "stopped at frame {frame}: no direct launch");
    assert_eq!(open_bios_settings(&app), *b"OB\0\0\0\0\0\0");
    assert!(app.session.carts.auto_launch.is_none());
    assert!(!app.session.cartridge_tap.active(), "no tap");
}

/// A power-cycle before the hand-over saves battery RAM without the two
/// settings, and with the startup setting Boot into game arms only once.
#[test]
fn an_unfinished_open_bios_launch_leaves_the_settings_as_they_were() {
    let mut app = open_bios_app("open-bios-unfinished");
    app.settings.cart_start = CartStart::Direct;
    app.boot_into_game();
    assert_eq!(open_bios_settings(&app), *b"OB\x01\0\0\0\x01\0");
    app.session.carts.cancel_launch(app.session.system.as_mut());
    assert_eq!(open_bios_settings(&app), *b"OB\0\0\0\0\0\0");
    assert!(!app.session.fast_launching());
}

/// A BIOS sent straight to its launch is never tapped; if it has not handed
/// over in time (its chooser is up, or no cart can run), it is left alone.
#[test]
fn a_direct_launch_that_ends_on_a_bios_screen_is_left_to_the_player() {
    // A kernel that only carries the open BIOS's name: it never launches.
    let mut kernel = vec![0; KERNEL_SIZE];
    kernel[0x4000..0x4009].copy_from_slice(b"COMplete\0");
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &kernel).unwrap();
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    let mut tap = CartridgeTap::default();
    let mut auto = AutoLaunch::direct(&mut system);
    system.test_set_frame(DIRECT_LAUNCH_FRAMES - 1);
    assert_eq!(auto.frame_completed(&system, &mut tap), None);
    system.test_set_frame(AUTO_LAUNCH_FRAME);
    assert_eq!(
        auto.frame_completed(&system, &mut tap),
        Some(AutoLaunchEvent::LeftToBios)
    );
    assert!(!tap.active() && auto.attempts == 0, "no tap");
}
