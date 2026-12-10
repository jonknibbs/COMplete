use super::*;
use gc_core::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
use gc_core::cpu::Bus;
use gc_core::{Cart, regs};

fn test_directory(name: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "gamecom-colourizer-{name}-{}-{unique}",
        std::process::id()
    ))
}

/// A machine showing cartridge artwork `0x1B` (pixels 0, 1, 2, 3 top to
/// bottom) in screen column 0, with colour tracking on.
fn drawn_system() -> System {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    system.bus_mut().carts_mut()[0].as_mut().unwrap().rom[0x40000] = 0x1B;
    system.set_colour_tracking(true);
    system.set_source_blit_log(true);
    for (reg, value) in [
        (regs::P3, 0x40),
        (regs::DMBR, 0x10),
        (regs::DMDX, 3),
        (regs::DMPL, 0xE4),
        (regs::DMC, 0x83),
        (regs::LCDC, 0x80),
    ] {
        system.bus_mut().write(reg, value);
    }
    system.bus_mut().handle_dma();
    system.render();
    system
}

#[test]
fn painting_saving_and_reloading_follow_the_cartridge_and_settings() {
    let directory = test_directory("round-trip");
    let settings_path = directory.join("desktop.txt");
    let mut settings = DesktopSettings::default();
    let mut system = drawn_system();
    let mut colourizer = Colourizer {
        open: true,
        ..Default::default()
    };
    colourizer.sync(&mut system, &settings, Some(&settings_path));
    assert!(colourizer.pack.is_none());
    assert!(gc_host::colour_pack::installed(&system).is_none());

    // The lightest shade (pixel 0, pen 4) is excluded by default.
    colourizer.apply_tool(&mut system, 0, 0, true);
    assert!(colourizer.pack.is_none());
    colourizer.apply_tool(&mut system, 0, 2, true);
    let pack = colourizer.pack.as_ref().unwrap();
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0, 2), Some(1));
    assert_eq!(pack.painted_pixels(), 1);
    assert!(colourizer.dirty);
    colourizer.sync(&mut system, &settings, Some(&settings_path));
    assert_eq!(
        gc_host::colour_pack::installed(&system),
        colourizer.pack.as_ref()
    );

    // Undo and redo restore whole strokes.
    // The first stroke also created the pack, so undo removes it.
    colourizer.undo(&mut system);
    assert!(colourizer.pack.is_none());
    colourizer.redo(&mut system);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 1);

    // An unsaved edit survives as a draft and is recovered on reload.
    colourizer.flush_draft();
    let default = settings.colour_pack_file(
        &settings_path,
        system.bus().carts()[0].as_ref().unwrap().original_crc,
    );
    assert!(draft_path(&default).exists());
    let mut reloaded = Colourizer::default();
    reloaded.sync(&mut system, &settings, Some(&settings_path));
    assert!(reloaded.dirty);
    system.set_colour_tracking(true);
    assert_eq!(reloaded.pack, colourizer.pack);

    // Saving writes the default pack file and removes the draft.
    colourizer.save_to(&default).unwrap();
    assert!(default.exists());
    assert!(!draft_path(&default).exists());
    let mut reloaded = Colourizer::default();
    let mut fresh = drawn_system();
    reloaded.sync(&mut fresh, &settings, Some(&settings_path));
    assert!(!reloaded.dirty);
    assert_eq!(
        gc_host::colour_pack::installed(&fresh),
        colourizer.pack.as_ref()
    );

    // Turning the cartridge's pack off uninstalls it but keeps the file.
    let crc = fresh.bus().carts()[0].as_ref().unwrap().original_crc;
    settings.set_colour_pack_enabled(crc, false);
    reloaded.sync(&mut fresh, &settings, Some(&settings_path));
    assert!(gc_host::colour_pack::installed(&fresh).is_none());
    assert!(reloaded.pack.is_some());
    settings.set_colour_pack_enabled(crc, true);
    settings.colour_packs = false;
    reloaded.sync(&mut fresh, &settings, Some(&settings_path));
    assert!(gc_host::colour_pack::installed(&fresh).is_none());
    settings.colour_packs = true;
    reloaded.sync(&mut fresh, &settings, Some(&settings_path));
    assert!(gc_host::colour_pack::installed(&fresh).is_some());

    // Ejecting forgets the pack; tracking stops when nothing needs it.
    fresh.eject_cart(0);
    reloaded.sync(&mut fresh, &settings, Some(&settings_path));
    assert!(reloaded.pack.is_none());
    assert!(gc_host::colour_pack::installed(&fresh).is_none());
    assert!(!fresh.colour_tracking());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn fill_and_erase_respect_the_shade_filter() {
    let mut system = drawn_system();
    let mut colourizer = Colourizer {
        open: true,
        ..Default::default()
    };
    let settings = DesktopSettings::default();
    colourizer.sync(&mut system, &settings, None);
    colourizer.tool = Tool::Fill;
    colourizer.apply_tool(&mut system, 0, 1, true);
    // Pixels 1-3 of the column are connected non-lightest shades; the
    // rest of the screen is pen 4 (blank VRAM) or another column.
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 3);
    colourizer.tool = Tool::Erase;
    colourizer.brush = 3;
    colourizer.apply_tool(&mut system, 0, 2, true);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 0);
    colourizer.tool = Tool::Pick;
    colourizer.active_ramp = 5;
    colourizer.apply_tool(&mut system, 0, 2, true);
    assert_eq!(colourizer.active_ramp, 5);
}

#[test]
fn sprite_sheet_paints_the_artwork_the_screen_shows() {
    let mut system = drawn_system();
    // `drawn_system` only set the mirror the DMA read; the sheet shows
    // the file image.
    system.bus_mut().carts_mut()[0].as_mut().unwrap().rom[0] = 0x1B;
    let mut colourizer = Colourizer {
        open: true,
        view: View::Sheet,
        ..Default::default()
    };
    colourizer.sync(&mut system, &DesktopSettings::default(), None);

    // Screen orientation: image (x, y) is sheet (y, x), so byte 0's
    // pixels run down column 0, as on the screen.
    assert_eq!(colourizer.sheet.locate(0, 2), (0, 2));
    colourizer.sheet.rotate = false;
    assert_eq!(colourizer.sheet.locate(2, 0), (0, 2));
    colourizer.sheet.rotate = true;

    // Pixel 0 (value 0, the lightest pen) is filtered out like on screen.
    colourizer.apply_sheet_tool(&mut system, 0, 0, true);
    assert!(colourizer.pack.is_none());
    colourizer.apply_sheet_tool(&mut system, 0, 2, true);
    let pack = colourizer.pack.as_ref().unwrap();
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0, 2), Some(1));
    let tag = system.screen_tags().unwrap()[2 * SCREEN_WIDTH];
    assert_eq!(pack.tag_ramp(tag, system.bus().carts()), Some(1));

    // Fill covers the connected drawn pixels of the sprite only.
    colourizer.tool = Tool::Fill;
    colourizer.active_ramp = 2;
    colourizer.apply_sheet_tool(&mut system, 0, 1, true);
    let pack = colourizer.pack.as_ref().unwrap();
    assert_eq!(pack.painted_pixels(), 3);
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0, 3), Some(2));
    colourizer.undo(&mut system);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 1);
    let (_, drawn, painted) = colourizer.sheet_image(&system);
    assert_eq!((drawn, painted), (3, 1));

    // Picking on the screen opens the sheet at that artwork.
    colourizer.sheet.bank = 1;
    colourizer.tool = Tool::Pick;
    colourizer.apply_tool(&mut system, 0, 3, true);
    assert_eq!(colourizer.sheet.bank, 0);
    assert_eq!(colourizer.sheet.marker, Some((PackSource::Cart, 0, 3)));
}

#[test]
fn sprite_brush_paints_whole_frames_and_groups_colour_by_shade() {
    use gc_host::colour_pack::Cel;
    let mut system = drawn_system();
    // The frame values come from the file image, like the sheet's.
    system.bus_mut().carts_mut()[0].as_mut().unwrap().rom[0] = 0x1B;
    let mut colourizer = Colourizer {
        open: true,
        ..Default::default()
    };
    colourizer.sync(&mut system, &DesktopSettings::default(), None);
    let frame = Cel {
        source: PackSource::Cart,
        start: 0,
        width: 4,
        height: 1,
    };
    assert_eq!(colourizer.frames.log.cels(), &[frame]);
    assert_eq!(colourizer.frame_on_screen(&system, 0, 3), Some(frame));

    // The Sprite brush paints every allowed shade of the frame: all but
    // value 0, the lightest pen.
    colourizer.brush = frames::SPRITE;
    colourizer.apply_tool(&mut system, 0, 3, true);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 3);
    assert_eq!(colourizer.frames.selected, Some(frame));
    colourizer.tool = Tool::Erase;
    colourizer.apply_tool(&mut system, 0, 3, true);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 0);

    // Colouring a shade saves the frames as a group and paints that value.
    let shown = colourizer.shown().unwrap();
    assert_eq!((shown.saved, shown.cels.clone()), (None, vec![frame]));
    colourizer.set_shade(&mut system, &shown, 2, Some(4));
    let pack = colourizer.pack.as_ref().unwrap();
    assert_eq!(pack.groups().len(), 1);
    assert_eq!(pack.groups()[0].shades, [None, None, Some(4), None]);
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0, 2), Some(4));
    assert_eq!(pack.painted_pixels(), 1);
    let shown = colourizer.shown().unwrap();
    assert_eq!(shown.saved, Some(0));
    colourizer.set_shade(&mut system, &shown, 2, None);
    assert_eq!(colourizer.pack.as_ref().unwrap().painted_pixels(), 0);
    colourizer.undo(&mut system);
    let pack = colourizer.pack.as_ref().unwrap();
    assert_eq!(pack.pixel_ramp(PackSource::Cart, 0, 2), Some(4));

    // A saved group's frames are found again without the session log.
    colourizer.frames.forget();
    assert_eq!(colourizer.frame_on_screen(&system, 0, 3), Some(frame));
}
