use super::*;
use gc_core::Cart;
use gc_core::bios::{Bios, INTERNAL_SIZE, KERNEL_SIZE};
use gc_core::cpu::Bus;
use gc_core::graphics_trace::DmaSurface;
use std::fs::File;
use std::io::BufReader;
use std::time::{SystemTime, UNIX_EPOCH};

fn system() -> System {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    System::with_registry(bios, gc_enhance::REGISTRY)
}

#[test]
fn both_vram_pages_decode_in_lcd_order_and_match_the_renderer() {
    let mut system = system();
    system.bus_mut().vram_mut()[0] = 0x1B;
    system.bus_mut().vram_mut()[VRAM_PAGE_SIZE] = 0xE4;
    system.bus_mut().vram_mut()[VRAM_PAGE_SIZE + 7999] = 0x03;
    system.bus_mut().ram_mut()[regs::LCDC as usize] = 0xF0;

    let first = page_image(
        &system.bus().vram()[..],
        0xF0,
        0,
        Some(&PENS),
        None,
        false,
        false,
    );
    let second = page_image(
        &system.bus().vram()[..],
        0xF0,
        1,
        Some(&PENS),
        None,
        false,
        false,
    );
    for y in 0..4 {
        assert_eq!(
            first.pixels[y * SCREEN_WIDTH],
            pixel_colour(y as u8, 0xF0, Some(&PENS))
        );
        assert_eq!(
            second.pixels[y * SCREEN_WIDTH],
            pixel_colour(3 - y as u8, 0xF0, Some(&PENS))
        );
    }
    assert_eq!(
        second.pixels[SCREEN_WIDTH * SCREEN_HEIGHT - 1],
        Color32::BLACK
    );
    system.render();
    for (colour, &pen) in second.pixels.iter().zip(system.framebuffer().iter()) {
        let [r, g, b] = PENS[usize::from(pen)];
        assert_eq!(*colour, Color32::from_rgb(r, g, b));
    }
    let gray = page_image(&system.bus().vram()[..], 0xF0, 1, None, None, false, false);
    assert_eq!(gray.pixels[0], Color32::WHITE);
    assert_eq!(gray.pixels[SCREEN_WIDTH], Color32::from_gray(170));
}

#[test]
fn pixels_follow_the_display_palette() {
    let pens = [[10, 0, 0], [20, 0, 0], [30, 0, 0], [40, 0, 0], [50, 0, 0]];
    // LCDC 0x00 maps values 0..3 to pens 4, 3, 2, 0.
    let colours: Vec<_> = (0..4).map(|v| pixel_colour(v, 0x00, Some(&pens))).collect();
    assert_eq!(
        colours,
        [50, 40, 30, 10].map(|r| Color32::from_rgb(r, 0, 0))
    );
    assert_eq!(pixel_colour(1, 0x00, None), Color32::from_gray(85));
}

#[test]
fn browser_decodes_rom_banks_and_both_packing_orders() {
    let mut system = system();
    system.insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    let rom = &mut system.bus_mut().carts_mut()[0].as_mut().unwrap().rom;
    rom[0x40003] = 0x1B;
    rom[0x40005] = 0xE4;
    let mut browser = Browser::default();
    browser.change_region(MemoryRegion::Cart1);
    browser.bank = 0x10;
    browser.start = "0003".to_owned();
    browser.width = 4;
    browser.height = 2;
    browser.layout = Layout::RowMajor;
    browser.auto_stride = false;
    browser.stride = 2;

    let start = browser.start_offset(&system).unwrap();
    let (image, invalid) = browser_image(&browser, &system, start, None);
    assert_eq!(invalid, 0);
    assert_eq!(
        image.pixels,
        [0, 85, 170, 255, 255, 170, 85, 0].map(Color32::from_gray)
    );
    assert_eq!(browser.pixel(&system, start, 3, 0), Some((0x40003, 3)));
    assert_eq!(browser.pixel(&system, start, 0, 1), Some((0x40005, 3)));

    browser.width = 2;
    browser.height = 4;
    browser.layout = Layout::ColumnMajor;
    let (image, invalid) = browser_image(&browser, &system, start, None);
    assert_eq!(invalid, 0);
    assert_eq!(
        image.pixels,
        [0, 255, 85, 170, 170, 85, 255, 0].map(Color32::from_gray)
    );
    assert_eq!(browser.pixel(&system, start, 1, 3), Some((0x40005, 0)));
    browser.start = "4000".to_owned();
    assert!(browser.start_offset(&system).is_err());
    browser.change_region(MemoryRegion::Cart2);
    assert!(browser.start_offset(&system).is_err());
}

#[test]
fn browser_reports_pixels_outside_physical_memory() {
    let system = system();
    let browser = Browser {
        bank: 1,
        start: "1FFF".to_owned(),
        width: 2,
        height: 4,
        ..Browser::default()
    };
    let start = browser.start_offset(&system).unwrap();
    let (image, invalid) = browser_image(&browser, &system, start, Some(&PENS));
    assert_eq!(invalid, 4);
    assert_eq!(browser.pixel(&system, start, 0, 0), Some((0x3FFF, 0)));
    assert_eq!(browser.pixel(&system, start, 1, 0), None);
    assert_eq!(image.pixels[1], Color32::from_rgb(100, 20, 20));
}

#[test]
fn opening_a_blit_preserves_its_alignment_directions_stride_and_bank_wrap() {
    let mut system = system();
    system.insert_cart(1, Cart::from_bytes(&[0; 0x8000]).unwrap());
    let rom = &mut system.bus_mut().carts_mut()[1].as_mut().unwrap().rom;
    rom[0x40000] = 0x1B;
    rom[0x43FFF] = 0x03;
    rom[0x43FC0] = 0xE4;
    rom[0x43FBF] = 0x03;
    let blit = DmaBlit {
        source: DmaSurface {
            region: DmaRegion::CartridgeRom(1),
            base: 0x40000,
            start: 0,
            mask: 0x3FFF,
            stride: 64,
        },
        destination: DmaSurface {
            region: DmaRegion::Vram,
            base: 0,
            start: 0,
            mask: 0x1FFF,
            stride: 40,
        },
        source_x: 1,
        source_y: 0,
        destination_x: 0,
        destination_y: 0,
        width: 4,
        height: 2,
        reverse_source_x: true,
        reverse_source_y: true,
        palette: 0xE4,
        transparent_zero: false,
        start_pc: Some(0x1234),
        pixels: None,
        destination_bounds: [None, None],
    };
    let mut browser = Browser::default();
    browser.open_blit(&blit).unwrap();
    assert_eq!(browser.region, MemoryRegion::Cart2);
    assert_eq!(browser.bank, 0x10);
    let start = browser.start_offset(&system).unwrap();
    assert_eq!(browser.pixel(&system, start, 0, 0), Some((0x40000, 1)));
    assert_eq!(browser.pixel(&system, start, 1, 0), Some((0x40000, 0)));
    assert_eq!(browser.pixel(&system, start, 2, 0), Some((0x43FFF, 3)));
    assert_eq!(browser.pixel(&system, start, 0, 1), Some((0x43FC0, 2)));
    assert_eq!(browser.pixel(&system, start, 2, 1), Some((0x43FBF, 3)));
}

#[test]
fn automatic_stride_accounts_for_unaligned_and_reversed_pixels() {
    let mut browser = Browser {
        layout: Layout::RowMajor,
        width: 4,
        pixel_offset: 3,
        ..Browser::default()
    };
    browser.update_stride();
    assert_eq!(browser.stride, 2);
    browser.reverse_x = true;
    browser.update_stride();
    assert_eq!(browser.stride, 1);
    browser.width = 5;
    browser.update_stride();
    assert_eq!(browser.stride, 2);
}

#[test]
fn write_overlays_distinguish_cpu_and_dma_without_changing_vram() {
    let mut system = system();
    system.bus_mut().bios_mut().internal[0x20..0x27]
        .copy_from_slice(&[0x7A, 0x00, 0x01, 0x39, 0x8A, 0xA0, 0x00]);
    system.bus_mut().vram_mut()[0] = 0x1B;
    system.set_graphics_tracing(true);
    system.step();
    system.step();
    for (reg, value) in [
        (regs::DMDX, 3),
        (regs::DMDY, 0),
        (regs::DMX2, 8),
        (regs::DMVP, 2),
        (regs::DMPL, 0xE4),
        (regs::DMC, 0x81),
    ] {
        system.bus_mut().write(reg, value);
    }
    system.bus_mut().handle_dma();
    let before = system.bus().vram().to_vec();
    let frame = system.bus().graphics_trace().unwrap().current();
    let plain0 = page_image(&before, 0x80, 0, Some(&PENS), None, false, false);
    let cpu0 = page_image(&before, 0x80, 0, Some(&PENS), Some(frame), true, false);
    let dma0 = page_image(&before, 0x80, 0, Some(&PENS), Some(frame), false, true);
    assert_ne!(
        cpu0.pixels[4 * SCREEN_WIDTH],
        plain0.pixels[4 * SCREEN_WIDTH]
    );
    assert_eq!(
        dma0.pixels[4 * SCREEN_WIDTH],
        plain0.pixels[4 * SCREEN_WIDTH]
    );
    assert_eq!(cpu0.pixels[0], plain0.pixels[0]);

    let plain1 = page_image(&before, 0x80, 1, Some(&PENS), None, false, false);
    let dma1 = page_image(&before, 0x80, 1, Some(&PENS), Some(frame), false, true);
    let cpu1 = page_image(&before, 0x80, 1, Some(&PENS), Some(frame), true, false);
    assert_ne!(
        dma1.pixels[8 * SCREEN_WIDTH],
        plain1.pixels[8 * SCREEN_WIDTH]
    );
    assert_eq!(
        cpu1.pixels[8 * SCREEN_WIDTH],
        plain1.pixels[8 * SCREEN_WIDTH]
    );
    assert_eq!(system.bus().vram()[..], before);
}

#[test]
fn png_export_preserves_lcd_colours_dimensions_and_transparency() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "gamecom-graphics-{}-{unique}.png",
        std::process::id()
    ));
    let mut image = ColorImage::new([2, 2], Color32::TRANSPARENT);
    image.pixels[0] = pixel_colour(0, 0x80, Some(&PENS));
    image.pixels[1] = pixel_colour(1, 0x80, Some(&PENS));
    image.pixels[2] = pixel_colour(3, 0x80, Some(&PENS));
    save_png(&path, &image).unwrap();

    let decoder = png::Decoder::new(BufReader::new(File::open(&path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut bytes).unwrap();
    assert_eq!((info.width, info.height), (2, 2));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let expected: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(|colour| colour.to_array())
        .collect();
    assert_eq!(&bytes[..info.buffer_size()], expected);
    std::fs::remove_file(path).unwrap();
    // A file where the folder should be.
    let blocker = std::env::temp_dir().join(format!("gamecom-blocker-{}-{unique}", std::process::id()));
    std::fs::write(&blocker, b"").unwrap();
    assert!(save_png(&blocker.join("image.png"), &image).is_err());
    std::fs::remove_file(blocker).unwrap();
}
