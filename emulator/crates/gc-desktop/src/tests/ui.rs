//! Main window layout: toolbar, menus and the FPS monitor.

use super::*;

#[test]
fn toolbar_controls_do_not_overlap_the_fps_monitor() {
    let directory = test_directory("toolbar");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
    let find_rect = |text| {
        output
            .shapes
            .iter()
            .find_map(|shape| text_rect(&shape.shape, text))
            .unwrap_or_else(|| panic!("could not find UI text {text:?}"))
    };
    let states = find_rect("States (slot 1)");
    let fps = find_rect(&fps_text);
    assert!(
        !states.expand(2.0).intersects(fps),
        "toolbar overlaps FPS monitor: {states:?} and {fps:?}"
    );
    assert!(
        fps.right() <= 1100.0,
        "FPS monitor is outside the window: {fps:?}"
    );
}

#[test]
fn toolbar_wraps_without_hiding_controls_on_a_small_display() {
    let directory = test_directory("small-toolbar");
    let mut app = test_app(directory.join("controls.txt"));
    app.set_overclock(OVERCLOCK_MAX);
    app.audio.error = Some("Test audio failure".to_owned());
    let ctx = egui::Context::default();
    let output = ui_frame_at_size(&ctx, &mut app, vec![], Vec2::new(800.0, 400.0));
    let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
    let fps_rect = output
        .shapes
        .iter()
        .find_map(|shape| text_rect(&shape.shape, &fps_text))
        .unwrap();
    assert!(fps_rect.right() <= 800.0);
    for text in [
        "View",
        "System (!, 8×)",
        "Tools",
        "Cartridge",
        "States (slot 1)",
        "Run (F5)",
        "Step (F10)",
        "Reset (F2)",
        "Launch cart",
        "Boot into game",
        &fps_text,
    ] {
        assert!(
            visible_text_position(&output, text).is_some(),
            "{text:?} should remain visible"
        );
        if text != fps_text {
            let rect = output
                .shapes
                .iter()
                .find_map(|shape| text_rect(&shape.shape, text))
                .unwrap();
            assert!(rect.right() <= 800.0, "{text:?} is outside the window");
            assert!(
                !rect.expand(2.0).intersects(fps_rect),
                "{text:?} overlaps FPS"
            );
        }
    }
}

#[test]
fn system_menu_groups_settings_and_keeps_status_indicators_visible() {
    let directory = test_directory("system-menu");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    app.set_overclock(150);
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "System (1.5×)").is_some());
    app.audio.error = Some("Test audio failure".to_owned());
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "System (!, 1.5×)").is_some());
    for text in [
        "BIOS",
        "Controls...",
        "Audio (!)",
        "Speed (1.5×)",
        "Load BIOS…",
        "GC_ROM_DIR",
    ] {
        assert!(
            visible_text_position(&output, text).is_none(),
            "{text:?} should be grouped in the System menu"
        );
    }

    click_text(&ctx, &mut app, &output, "System (!, 1.5×)");
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["BIOS", "Controls...", "Audio (!)", "Speed (1.5×)"] {
        assert!(
            visible_text_position(&output, text).is_some(),
            "{text:?} should be visible in the System menu"
        );
    }
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    assert!(visible_text_position(&output, "Load BIOS…").is_some());
    assert!(visible_text_position(&output, "GC_ROM_DIR").is_some());

    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Audio (!)", size);
    assert!(visible_text_position(&output, "Test audio failure").is_some());
    assert!(visible_text_position(&output, "Restart audio device").is_some());
    click_text(&ctx, &mut app, &output, "Mute");
    assert!(app.audio.muted);

    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed (1.5×)", size);
    assert!(visible_text_position(&output, "CPU speed").is_some());
    click_text(&ctx, &mut app, &output, "Real-hardware DMA timing");
    assert!(!app.system.as_ref().unwrap().dma_timing());
    assert!(
        !DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .dma_timing
    );

    let output = ui_frame(&ctx, &mut app, vec![]);
    let reset_rect = output
        .shapes
        .iter()
        .find_map(|shape| text_rect(&shape.shape, "Reset to stock speed (1×)"))
        .unwrap();
    let slider_y = visible_text_position(&output, "CPU speed").unwrap().y;
    let slider_width = ctx.style().spacing.slider_width;
    let start = egui::pos2(reset_rect.left() + slider_width / 6.0, slider_y);
    let end = egui::pos2(reset_rect.left() + slider_width * 0.75, slider_y);
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    ui_frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    ui_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(end)]);
    ui_frame(&ctx, &mut app, vec![pointer(end, false)]);
    assert!(app.settings.overclock > 150);
    assert_eq!(
        app.system.as_ref().unwrap().overclock(),
        app.settings.overclock
    );
    assert_eq!(
        DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .overclock,
        app.settings.overclock
    );
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        visible_text_position(
            &output,
            &format!("System (!, {})", overclock_label(app.settings.overclock))
        )
        .is_some()
    );
    assert!(
        visible_text_position(&output, "Real-hardware DMA timing").is_some(),
        "changing the speed indicator must not close the submenu"
    );
    click_text(&ctx, &mut app, &output, "Reset to stock speed (1×)");
    assert_eq!(app.system.as_ref().unwrap().overclock(), OVERCLOCK_STOCK);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "System (!)").is_some());
    app.audio.error = None;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "System").is_some());

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn toolbar_quick_actions_still_control_emulation() {
    let mut app = test_app(test_directory("toolbar-actions").join("controls.txt"));
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Run (F5)");
    assert!(app.running);

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Pause (F5)");
    assert!(!app.running);
    let cycles = app.system.as_ref().unwrap().cycles();
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Step (F10)");
    assert!(app.system.as_ref().unwrap().cycles() > cycles);

    app.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Reset (F2)");
    assert_eq!(
        app.system.as_ref().unwrap().cpu().pc,
        gc_core::cpu::RESET_PC
    );
}

#[test]
fn nested_menus_remain_usable_on_a_small_display() {
    let directory = test_directory("small-menus");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let size = Vec2::new(800.0, 400.0);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "System", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    assert!(visible_text_position(&output, "Load BIOS…").is_some());
    assert!(visible_text_position(&output, "GC_ROM_DIR").is_some());
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed", size);
    assert!(visible_text_position(&output, "Real-hardware DMA timing").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Real-hardware DMA timing", size);
    assert!(!app.system.as_ref().unwrap().dma_timing());

    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
    assert!(visible_text_position(&output, "No recent cartridges").is_some());
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Patches", size);
    assert!(visible_text_position(&output, "No patches for the inserted cartridges").is_some());
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Cheats", size);
    assert!(visible_text_position(&output, "Reload cheats").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Reload cheats", size);
    assert_eq!(app.status, "Cheats reloaded; all cheats are disabled");

    let (cart, crc) = write_cart(&directory, "recent.tgc", b"RECENT   ", 0x11);
    app.insert_cart_file(0, &cart).unwrap();
    app.eject_cart(0);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Cartridge", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
    click_text_at_size(&ctx, &mut app, &output, "recent.tgc", size);
    assert_eq!(slot_crc(&app, 0), Some(crc));

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn tools_menu_requires_a_loaded_bios() {
    let mut app = test_app(test_directory("tools-without-bios").join("controls.txt"));
    app.system = None;
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_menu_item(&ctx, &mut app, &output, "Tools", "Memory...");
    assert!(!app.debugger.memory.open);
    click_text(&ctx, &mut app, &output, "Graphics...");
    app.system = Some(System::with_registry(zero_bios(), gc_enhance::REGISTRY));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        app.system
            .as_ref()
            .unwrap()
            .bus()
            .graphics_trace()
            .is_none()
    );
    assert!(visible_text_position(&output, "Graphics Viewer").is_none());
}

#[test]
fn fps_counter_averages_over_window() {
    let start = Instant::now();
    let mut counter = FpsCounter::new(start);
    counter.record(20);
    counter.update(start + Duration::from_millis(250));
    assert_eq!(counter.fps, 0.0, "window not yet complete");
    counter.record(10);
    counter.update(start + Duration::from_millis(500));
    assert!((counter.fps - 60.0).abs() < 1e-9);
    counter.update(start + Duration::from_millis(1000));
    assert_eq!(counter.fps, 0.0, "no frames in the second window");
}

#[test]
fn present_clock_filters_jitter_onto_the_refresh_grid() {
    let start = Instant::now();
    let refresh = 1.0 / 120.0;
    let mut clock = PresentClock::new();
    let mut seed = 12345u32;
    let mut worst: f64 = 0.0;
    for k in 0..600u32 {
        // Deterministic jitter of up to ±2 ms around each refresh.
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let jitter = ((seed >> 16) % 4001) as f64 / 1e6 - 0.002;
        let ideal = k as f64 * refresh;
        let filtered = clock.tick(start + Duration::from_secs_f64(0.01 + ideal + jitter));
        if k >= 300 {
            let offset = filtered.duration_since(start).as_secs_f64() - 0.01 - ideal;
            worst = worst.max(offset.abs());
        }
    }
    let interval = clock.interval().expect("locked onto the refresh grid");
    assert!(
        (interval.as_secs_f64() - refresh).abs() < 1e-4,
        "{interval:?}"
    );
    assert!(
        worst < 0.0008,
        "filtered time strays {worst} s from the grid"
    );
}

#[test]
fn present_clock_unlocks_on_irregular_updates() {
    let start = Instant::now();
    let mut clock = PresentClock::new();
    for k in 0..100u64 {
        clock.tick(start + Duration::from_micros(k * 16_667));
    }
    assert!(clock.interval().is_some());
    let late = start + Duration::from_millis(5000);
    assert_eq!(clock.tick(late), late, "a long gap returns the raw time");
    assert!(clock.interval().is_none());
}
