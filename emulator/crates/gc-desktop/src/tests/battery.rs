//! Battery-backed extended RAM kept between sessions.

use super::*;
use gc_core::system::BATTERY_SIGNATURE_ADDR;

const SIGNATURE: usize = (BATTERY_SIGNATURE_ADDR - 0xE000) as usize;
/// A byte in the BIOS high-score table.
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
