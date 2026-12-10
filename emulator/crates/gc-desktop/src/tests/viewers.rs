//! Memory viewer, graphics viewer and colourizer windows.

use super::*;
use crate::memory_viewer::MemoryTab;

#[test]
fn memory_region_reads_are_side_effect_free() {
    let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
    system.bus_mut().ram_mut()[0x30] = 0xA5;
    system.bus_mut().vram_mut()[0] = 0x5A;
    system.bus_mut().ext_ram_mut()[0] = 0xC3;
    system.add_write_watch((0xA000, 0xA000));
    let cycles = system.cycles();
    let frame = system.frame();
    let framebuffer = system.framebuffer().to_vec();

    assert_eq!(MemoryRegion::Cpu.read(&system, 0x30), Some(0xA5));
    assert_eq!(MemoryRegion::Ram.read(&system, 0x30), Some(0xA5));
    assert_eq!(MemoryRegion::Vram.read(&system, 0), Some(0x5A));
    assert_eq!(MemoryRegion::ExtendedRam.read(&system, 0), Some(0xC3));
    assert_eq!(MemoryRegion::InternalBios.read(&system, 0), Some(0));
    assert_eq!(system.cycles(), cycles);
    assert_eq!(system.frame(), frame);
    assert_eq!(system.framebuffer().as_slice(), framebuffer);
    assert_eq!(system.watch_hit(), None);
}

#[test]
fn cpu_memory_view_tracks_active_mmu_bank_mapping() {
    let mut system = System::with_registry(zero_bios(), gc_enhance::REGISTRY);
    system.bus_mut().bios_mut().kernel[0] = 0x19;
    assert_eq!(MemoryRegion::Cpu.read(&system, 0x2000), Some(0x19));

    let mut cart = Cart::from_bytes(&vec![0; 0x8000]).unwrap();
    cart.rom[0] = 0xA7;
    system.insert_cart(0, cart);
    system.bus_mut().banks_mut()[0] = gc_core::bus::Bank {
        source: BankSource::Cart(0),
        offset: 0,
    };
    assert_eq!(MemoryRegion::Cpu.read(&system, 0x2000), Some(0xA7));
}

#[test]
fn named_memory_watches_persist_per_game_and_install_on_the_bus() {
    let dir = test_directory("memory-watches");
    let path = dir.join("controls.txt");
    let mut app = test_app(path.clone());
    app.debugger.memory.watches.push(NamedMemoryWatch {
        address: 0xA123,
        name: "sprite byte".to_owned(),
    });
    let (memory, host) = app.memory_and_host();
    memory.save_watches(&host).unwrap();

    let mut restored = test_app(path);
    let (memory, mut host) = restored.memory_and_host();
    memory.load_watches(&mut host);
    assert_eq!(
        restored.debugger.memory.watches,
        [NamedMemoryWatch {
            address: 0xA123,
            name: "sprite byte".to_owned(),
        }]
    );
    assert_eq!(
        restored.session.system.as_ref().unwrap().write_watches(),
        [(0xA123, 0xA123)]
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn memory_watches_follow_the_game_after_the_viewer_closes() {
    let dir = test_directory("memory-watches-follow");
    let mut app = test_app(dir.join("controls.txt"));
    app.debugger.memory.watches.push(NamedMemoryWatch {
        address: 0xA123,
        name: "no cart".to_owned(),
    });
    let (memory, mut host) = app.memory_and_host();
    memory.save_watches(&host).unwrap();
    memory.watches.clear();
    memory.load_watches(&mut host);
    memory.close();
    assert_eq!(app.session.system.as_ref().unwrap().write_watches(), [(0xA123, 0xA123)]);

    // Another game goes in while the viewer is closed: its watches (none)
    // replace the first's, so the first's cannot stop it.
    let cart = gc_core::Cart::from_bytes(&[1; 0x8000]).unwrap();
    app.session.system.as_mut().unwrap().insert_cart(0, cart);
    let (memory, mut host) = app.memory_and_host();
    memory.follow_game(&mut host);
    assert!(app.session.system.as_ref().unwrap().write_watches().is_empty());
    assert!(app.debugger.memory.watches.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn memory_native_viewport_opens_refreshes_closes_and_reopens() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let mut app = test_app(test_directory("memory-viewport").join("settings"));
    let close = Rc::new(Cell::new(false));
    let send_keys = Rc::new(Cell::new(false));
    let child_outputs = Rc::new(RefCell::new(Vec::new()));

    egui::Context::set_immediate_viewport_renderer({
        let close = Rc::clone(&close);
        let send_keys = Rc::clone(&send_keys);
        let child_outputs = Rc::clone(&child_outputs);
        move |ctx, mut viewport| {
            assert_eq!(viewport.ids.this, memory_viewport_id());
            assert_eq!(viewport.ids.parent, egui::ViewportId::ROOT);
            assert_eq!(viewport.builder.title.as_deref(), Some("Memory Visualizer"));
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(840.0, 560.0),
                )),
                ..Default::default()
            };
            let mut info = egui::ViewportInfo {
                parent: Some(viewport.ids.parent),
                ..Default::default()
            };
            if close.replace(false) {
                info.events.push(egui::ViewportEvent::Close);
            }
            if send_keys.replace(false) {
                input.events.push(key_event(egui::Key::F5, true));
                input.events.push(key_event(egui::Key::Z, true));
            }
            input.viewports.insert(viewport.ids.this, info);
            let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
            child_outputs.borrow_mut().push(output);
        }
    });

    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_menu_item(&ctx, &mut app, &output, "Tools", "Memory…");
    assert!(app.debugger.memory.open);
    assert!(visible_text_position(&output, "ADDRESS").is_none());
    assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "ADDRESS").is_some());

    app.session.system.as_mut().unwrap().bus_mut().ram_mut()[0x30] = 0xA5;
    app.debugger.memory.start = 0x30;
    send_keys.set(true);
    let frame = app.session.system.as_ref().unwrap().frame();
    let cycles = app.session.system.as_ref().unwrap().cycles();
    ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.session.running);
    assert_eq!(buttons(&app), 0);
    assert_eq!(app.session.system.as_ref().unwrap().frame(), frame);
    assert_eq!(app.session.system.as_ref().unwrap().cycles(), cycles);
    assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "0030").is_some());
    assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "A5").is_some());

    close.set(true);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.debugger.memory.open);
    let calls_after_close = child_outputs.borrow().len();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(child_outputs.borrow().len(), calls_after_close);

    click_menu_item(&ctx, &mut app, &output, "Tools", "Memory…");
    assert!(app.debugger.memory.open);
    assert!(child_outputs.borrow().len() > calls_after_close);
    assert_eq!(app.debugger.memory.start, 0x30);
}

#[test]
fn memory_view_uses_embedded_fallback_when_native_viewports_are_unavailable() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("memory-embedded").join("settings"));
    app.debugger.memory.open = true;

    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(app.debugger.memory.open);
    assert!(visible_text_position(&output, "Memory Visualizer").is_some());
    assert!(visible_text_position(&output, "ADDRESS").is_some());
}

#[test]
fn graphics_native_viewport_controls_trace_lifecycle_without_changing_machine_state() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let mut app = test_app(test_directory("graphics-viewport").join("settings"));
    let before = app.session.system.as_ref().unwrap().save_state();
    let close = Rc::new(Cell::new(false));
    let send_keys = Rc::new(Cell::new(false));
    let child_outputs = Rc::new(RefCell::new(Vec::new()));
    egui::Context::set_immediate_viewport_renderer({
        let close = Rc::clone(&close);
        let send_keys = Rc::clone(&send_keys);
        let child_outputs = Rc::clone(&child_outputs);
        move |ctx, mut viewport| {
            assert_eq!(
                viewport.ids.this,
                egui::ViewportId::from_hash_of("graphics_viewer")
            );
            assert_eq!(viewport.builder.title.as_deref(), Some("Graphics Viewer"));
            let mut input = egui::RawInput {
                viewport_id: viewport.ids.this,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1080.0, 760.0),
                )),
                ..Default::default()
            };
            let mut info = egui::ViewportInfo {
                parent: Some(viewport.ids.parent),
                ..Default::default()
            };
            if close.replace(false) {
                info.events.push(egui::ViewportEvent::Close);
            }
            if send_keys.replace(false) {
                input.events.push(key_event(egui::Key::F5, true));
                input.events.push(key_event(egui::Key::Z, true));
            }
            input.viewports.insert(viewport.ids.this, info);
            let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
            child_outputs.borrow_mut().push(output);
        }
    });

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics…");
    assert!(
        app.session.system
            .as_ref()
            .unwrap()
            .bus()
            .graphics_trace()
            .is_some()
    );
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);
    assert!(visible_text_position(child_outputs.borrow().last().unwrap(), "VRAM pages").is_some());
    send_keys.set(true);
    ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.session.running);
    assert_eq!(buttons(&app), 0);
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);

    close.set(true);
    ui_frame(&ctx, &mut app, vec![]);
    assert!(
        app.session.system
            .as_ref()
            .unwrap()
            .bus()
            .graphics_trace()
            .is_none()
    );
    let calls_after_close = child_outputs.borrow().len();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(child_outputs.borrow().len(), calls_after_close);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics…");
    assert!(
        app.session.system
            .as_ref()
            .unwrap()
            .bus()
            .graphics_trace()
            .is_some()
    );
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);
}

#[test]
fn colourize_window_opens_for_a_cartridge_and_view_menu_toggles_packs() {
    let ctx = egui::Context::default();
    let directory = test_directory("colourize");
    let mut app = test_app(directory.join("settings"));
    // Without a cartridge or open window nothing is tracked.
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.session.system.as_ref().unwrap().colour_tracking());
    click_menu_item(&ctx, &mut app, &output, "Video", "Colour packs");
    assert!(!app.settings.colour_packs);
    let saved = std::fs::read_to_string(app.settings.path.as_ref().unwrap()).unwrap();
    assert!(saved.contains("colour_packs=false"), "{saved}");

    app.session.system
        .as_mut()
        .unwrap()
        .insert_cart(0, Cart::from_bytes(&[0; 0x8000]).unwrap());
    let before = app.session.system.as_ref().unwrap().save_state();
    // F7 opens the Colourizer as well as the menu item.
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F7, true)]);
    assert!(app.colourizer.is_open());
    let _ = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F7, false)]);
    app.colourizer.close();
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Colourize…");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Colourize this cartridge").is_some());
    assert!(app.session.system.as_ref().unwrap().colour_tracking());
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn graphics_browser_click_opens_memory_and_arrow_keys_do_not_press_game_controls() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("graphics-browser").join("settings"));
    app.session.system.as_mut().unwrap().bus_mut().vram_mut()[801] = 0xA5;
    let before = app.session.system.as_ref().unwrap().save_state();

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics…");
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Graphics browser");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let texture_id = app.debugger.graphics.browser_texture_id().unwrap();
    let image_rect = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect
                        .brush
                        .as_ref()
                        .is_some_and(|brush| brush.fill_texture_id == texture_id) =>
                {
                    Some((rect.rect, shape.clip_rect))
                }
                _ => None,
            })
            .expect("graphics browser image is visible")
    };
    let (image, _) = image_rect(&output);
    let initial_pos = egui::pos2(image.left() + 41.0, image.top() + 11.0);
    let output = ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(initial_pos)]);
    let (image, clip) = image_rect(&output);
    let pos = egui::pos2(image.left() + 41.0, image.top() + 11.0);
    assert!(clip.contains(pos));
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    ui_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    assert_eq!(app.session.system.as_ref().unwrap().bus().input().stylus, None);
    ui_frame(&ctx, &mut app, vec![pointer(false)]);
    assert!(app.debugger.memory.open);
    assert_eq!(app.debugger.memory.region, MemoryRegion::Vram);
    assert_eq!(app.debugger.memory.start, 801);
    assert_eq!(app.debugger.memory.selected_offset, Some(801));
    assert_eq!(app.debugger.memory.edit_value, "A5");
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);

    app.debugger.memory.open = false;
    ui_frame(&ctx, &mut app, vec![]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowRight, true)]);
    assert_eq!(
        app.debugger.graphics.browser_cursor(),
        ("0001", SCREEN_WIDTH)
    );
    assert_eq!(buttons(&app), 0);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::ArrowUp, true)]);
    assert_eq!(
        app.debugger.graphics.browser_cursor(),
        ("0001", SCREEN_WIDTH + 1)
    );
    assert_eq!(buttons(&app), 0);
}

#[test]
fn graphics_blit_log_freezes_outlines_and_opens_the_source() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("graphics-blits").join("settings"));
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Graphics…");
    let system = app.session.system.as_mut().unwrap();
    system.bus_mut().vram_mut()[0] = 0x1B;
    for (reg, value) in [
        (gc_core::regs::DMDX, 3),
        (gc_core::regs::DMDY, 0),
        (gc_core::regs::DMX2, 8),
        (gc_core::regs::DMVP, 2),
        (gc_core::regs::DMPL, 0xE4),
        (gc_core::regs::DMC, 0x81),
    ] {
        system.poke(reg, value);
    }
    system.bus_mut().handle_dma();

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "DMA blit log");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_text(&ctx, &mut app, &output, "#0  4×1  VRAM 00000 → VRAM 02002");
    click_text(&ctx, &mut app, &output, "Freeze frame");
    assert_eq!(app.debugger.graphics.frozen_vram_byte(0), Some(0x1B));
    let system = app.session.system.as_mut().unwrap();
    assert_eq!(system.run_frame(), StopReason::Done);
    system.bus_mut().vram_mut()[0] = 0xFF;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Frame 1 (frozen) · 1 DMA transfers").is_some());
    assert_eq!(app.debugger.graphics.frozen_vram_byte(0), Some(0x1B));

    let output = click_text(&ctx, &mut app, &output, "VRAM pages");
    fn yellow_outline(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Rect(rect) => rect.stroke.color == egui::Color32::YELLOW,
            egui::Shape::Vec(shapes) => shapes.iter().any(yellow_outline),
            _ => false,
        }
    }
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| yellow_outline(&shape.shape))
    );

    let output = click_text(&ctx, &mut app, &output, "DMA blit log");
    click_text(&ctx, &mut app, &output, "Open selected source");
    assert_eq!(app.debugger.graphics.browser_cursor(), ("0000", 4));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Row-major").is_some());
    click_text(&ctx, &mut app, &output, "Resume live");
    assert_eq!(app.debugger.graphics.frozen_vram_byte(0), None);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Freeze frame");
    assert!(app.debugger.graphics.frozen_vram_byte(0).is_some());
    app.session.system.as_mut().unwrap().reset();
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.debugger.graphics.frozen_vram_byte(0), None);
}

#[test]
fn heatmap_hover_and_click_open_the_correct_hex_byte() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("memory-heatmap").join("settings"));
    app.debugger.memory.open = true;
    app.debugger.memory.region = MemoryRegion::Ram;
    app.debugger.memory.tab = MemoryTab::HeatMap;
    app.session.system.as_mut().unwrap().bus_mut().ram_mut()[0xC5] = 0x5A;
    let cycles = app.session.system.as_ref().unwrap().cycles();

    let output = ui_frame(&ctx, &mut app, vec![]);
    let texture_id = app.debugger.memory.graph_texture.as_ref().unwrap().id();
    let image = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect
                    .brush
                    .as_ref()
                    .is_some_and(|brush| brush.fill_texture_id == texture_id) =>
            {
                Some((rect.rect, shape.clip_rect))
            }
            _ => None,
        })
        .expect("heat map image is visible");
    let pos = egui::pos2(
        image.0.left() + image.0.width() * 5.5 / 64.0,
        image.0.top() + image.0.height() * 3.5 / 16.0,
    );
    assert!(image.1.contains(pos));
    let output = ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
    assert!(visible_text_position(&output, "00C5  =  5A    ·  click to inspect in Hex").is_some());

    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    ui_frame(&ctx, &mut app, vec![pointer(true)]);
    ui_frame(&ctx, &mut app, vec![pointer(false)]);
    assert_eq!(app.debugger.memory.tab, MemoryTab::Hex);
    assert_eq!(app.debugger.memory.start, 0xC5);
    assert_eq!(app.debugger.memory.selected_offset, Some(0xC5));
    assert_eq!(app.debugger.memory.edit_value, "5A");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Selected 00C5").is_some());
    assert_eq!(app.session.system.as_ref().unwrap().cycles(), cycles);
}

#[test]
fn heatmap_paging_and_value_mode_follow_the_selected_region() {
    let ctx = egui::Context::default();
    let mut app = test_app(test_directory("memory-heatmap-pages").join("settings"));
    app.debugger.memory.open = true;
    app.debugger.memory.region = MemoryRegion::Vram;
    app.debugger.memory.tab = MemoryTab::HeatMap;
    app.session.system.as_mut().unwrap().bus_mut().vram_mut()[0x1000] = 0xA5;

    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_text(&ctx, &mut app, &output, "Next page");
    assert_eq!(app.debugger.memory.start, 0x1000);
    assert_eq!(app.debugger.memory.address, "B000");
    assert_eq!(app.debugger.memory.heatmap.value(0), Some(0xA5));
    let output = click_text(&ctx, &mut app, &output, "Byte values");
    assert!(app.debugger.memory.heatmap_mode == memory_viewer::heatmap::HeatMapMode::Values);
    assert_eq!(
        app.debugger
            .memory
            .heatmap
            .image(memory_viewer::heatmap::HeatMapMode::Values)
            .pixels[0],
        egui::Color32::from_gray(0xA5)
    );
    click_text(&ctx, &mut app, &output, "Previous page");
    assert_eq!(app.debugger.memory.start, 0);
    assert_eq!(app.debugger.memory.address, "A000");
    assert_eq!(app.debugger.memory.heatmap.active_count(), 0);
}
