use std::path::{Path, PathBuf};

use gc_core::bios::BiosError;
use gc_core::crc32::crc32;
use gc_core::{Bios, StopReason, System};

fn rom_dir() -> PathBuf {
    std::env::var_os("GC_ROM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)
                .expect("gc-core must remain in the emulator/crates workspace")
                .join("Roms")
        })
}

#[test]
fn known_bios_reaches_the_main_menu() {
    let dir = rom_dir();
    if !dir.is_dir() {
        eprintln!(
            "skipping ROM integration test; ROM directory not found: {}",
            dir.display()
        );
        return;
    }

    let bios = match Bios::find_in_dir(&dir) {
        Ok(bios) => bios,
        Err(BiosError::NotFound { .. }) => {
            eprintln!(
                "skipping ROM integration test; BIOS images are not present in {}",
                dir.display()
            );
            return;
        }
        Err(error) => panic!("failed to load BIOS from {}: {error}", dir.display()),
    };
    let info = bios.info();
    assert!(
        info.internal_known(),
        "unexpected internal BIOS CRC32: {:08X}",
        info.internal_crc
    );
    assert!(
        info.kernel_known(),
        "unexpected external BIOS CRC32: {:08X}",
        info.kernel_crc
    );

    let mut system = System::new(bios);
    for _ in 0..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // Save mid-boot, then check that a restored copy reaches the same menu.
    let state = system.save_state();
    for _ in 0..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame, 1200);
    assert_eq!(crc32(&system.framebuffer[..]), 0xEB1F_2E82);

    let mut restored = System::new(Bios::find_in_dir(&dir).unwrap());
    restored.load_state(&state).unwrap();
    for _ in 0..600 {
        assert_eq!(restored.run_frame(), StopReason::Done);
    }
    assert_eq!(restored.frame, 1200);
    assert_eq!(crc32(&restored.framebuffer[..]), 0xEB1F_2E82);
    assert!(restored.save_state() == system.save_state());
}
