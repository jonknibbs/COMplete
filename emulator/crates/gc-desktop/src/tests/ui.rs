//! Main window layout: toolbar, menus and the status bar's FPS monitor.

use super::*;

/// Every text shape drawn, with its text and bounds.
fn text_shapes(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                out.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, &mut out);
    }
    out
}

#[test]
fn fps_monitor_sits_at_the_right_of_the_status_bar() {
    let directory = test_directory("status-fps");
    let mut app = test_app(directory.join("controls.txt"));
    app.session.status = format!("Loaded {}", "a very long cartridge path/".repeat(20));
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
    let shapes = text_shapes(&output);
    let fps = shapes
        .iter()
        .find(|(text, _)| *text == fps_text)
        .map(|(_, rect)| *rect)
        .expect("FPS monitor is drawn");
    let toolbar = shapes
        .iter()
        .find(|(text, _)| text == "Video")
        .map(|(_, rect)| *rect)
        .unwrap();
    assert!(
        fps.top() > size.y - 60.0,
        "FPS monitor should be in the bottom status bar: {fps:?}"
    );
    assert!(fps.top() > toolbar.bottom());
    assert!(
        fps.right() <= size.x,
        "FPS monitor is outside the window: {fps:?}"
    );
    let status = shapes
        .iter()
        .find(|(text, _)| text.starts_with("Loaded a very long"))
        .map(|(_, rect)| *rect)
        .expect("status message is drawn");
    assert!(
        status.right() < fps.left(),
        "a long status is truncated before the FPS monitor: {status:?} and {fps:?}"
    );
    // The status bar ends where the debugger panel starts; the FPS monitor is
    // flush with that edge.
    let debugger = shapes
        .iter()
        .find(|(text, _)| text == "Debugger")
        .map(|(_, rect)| *rect)
        .unwrap();
    assert!(
        (debugger.left() - fps.right()).abs() < 24.0,
        "FPS monitor should be right-aligned in the status bar: {fps:?}, debugger at {debugger:?}"
    );
}

#[test]
fn toolbar_wraps_without_hiding_controls_on_a_small_display() {
    toolbar_fits_a_small_display(None);
}

#[test]
fn toolbar_fits_a_small_display_in_the_app_fonts() {
    toolbar_fits_a_small_display(Some(crate::theme::ThemeChoice::Light));
}

fn toolbar_fits_a_small_display(theme_choice: Option<crate::theme::ThemeChoice>) {
    let directory = test_directory("small-toolbar");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings_ctx().set_overclock(OVERCLOCK_MAX);
    app.session.audio.error = Some("Test audio failure".to_owned());
    let ctx = egui::Context::default();
    if let Some(choice) = theme_choice {
        crate::theme::apply(&ctx, choice);
        // Fonts set now take effect from the next frame.
        ui_frame_at_size(&ctx, &mut app, vec![], Vec2::new(800.0, 400.0));
    }
    let output = ui_frame_at_size(&ctx, &mut app, vec![], Vec2::new(800.0, 400.0));
    let fps_text = format!("Emu {:5.1} FPS ({:3.0}%)  UI {:5.1} FPS", 0.0, 0.0, 0.0);
    let fps_rect = output
        .shapes
        .iter()
        .find_map(|shape| text_rect(&shape.shape, &fps_text))
        .unwrap();
    assert!(fps_rect.right() <= 800.0);
    for text in [
        "File",
        "Emulation (8×)",
        "Video",
        "Audio (!)",
        "Input",
        "Tools",
        "Help",
        "Run",
        "Step",
        "Reset",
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

/// Drags the open Speed submenu's CPU speed slider up from 1.5× and checks the
/// new speed reaches the machine and the settings file.
fn drag_cpu_speed_slider(ctx: &egui::Context, app: &mut DesktopApp, settings_file: &Path) {
    let output = ui_frame(ctx, app, vec![]);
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
        ctx,
        app,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    ui_frame(ctx, app, vec![egui::Event::PointerMoved(end)]);
    ui_frame(ctx, app, vec![pointer(end, false)]);
    assert!(app.settings.overclock > 150);
    assert_eq!(
        app.session.system.as_ref().unwrap().overclock(),
        app.settings.overclock
    );
    assert_eq!(
        DesktopSettings::load(settings_file)
            .unwrap()
            .overclock,
        app.settings.overclock
    );
}

#[test]
fn menus_group_settings_and_keep_status_indicators_visible() {
    let directory = test_directory("menu-groups");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    app.settings_ctx().set_overclock(150);
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Emulation (1.5×)").is_some());
    assert!(visible_text_position(&output, "Audio").is_some());
    app.session.audio.error = Some("Test audio failure".to_owned());
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Audio (!)").is_some());
    for text in [
        "BIOS",
        "Controls…",
        "Speed (1.5×)",
        "Load BIOS…",
        "Load from GC_ROM_DIR",
    ] {
        assert!(
            visible_text_position(&output, text).is_none(),
            "{text:?} should be grouped in a menu"
        );
    }

    // File holds the BIOS.
    click_text(&ctx, &mut app, &output, "File");
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    assert!(visible_text_position(&output, "Load BIOS…").is_some());
    assert!(visible_text_position(&output, "Load from GC_ROM_DIR").is_some());

    // Input holds the controls.
    click_menu_item(&ctx, &mut app, &output, "Input", "Controls…");
    assert!(app.input.controls.open);
    app.input.controls.open = false;

    // Audio is its own menu and shows the device error.
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Audio (!)");
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Test audio failure").is_some());
    assert!(visible_text_position(&output, "Restart audio device").is_some());
    click_text(&ctx, &mut app, &output, "Mute");
    assert!(app.session.audio.muted);

    // Emulation holds Speed, labelled with the CPU speed. The first click
    // closes the open Audio menu.
    let mut output = ui_frame(&ctx, &mut app, vec![]);
    for _ in 0..2 {
        if visible_text_position(&output, "Speed (1.5×)").is_none() {
            click_text(&ctx, &mut app, &output, "Emulation (1.5×)");
            output = ui_frame(&ctx, &mut app, vec![]);
        }
    }
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed (1.5×)", size);
    assert!(visible_text_position(&output, "CPU speed").is_some());
    click_text(&ctx, &mut app, &output, "Real-hardware DMA timing");
    assert!(!app.session.system.as_ref().unwrap().dma_timing());
    assert!(
        !DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .dma_timing
    );

    drag_cpu_speed_slider(&ctx, &mut app, &path.with_file_name(settings::FILE_NAME));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        visible_text_position(
            &output,
            &format!("Emulation ({})", overclock_label(app.settings.overclock))
        )
        .is_some()
    );
    assert!(
        visible_text_position(&output, "Real-hardware DMA timing").is_some(),
        "changing the speed indicator must not close the submenu"
    );
    click_text(&ctx, &mut app, &output, "Reset to stock speed (1×)");
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), OVERCLOCK_STOCK);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Emulation").is_some());
    app.session.audio.error = None;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Audio").is_some());
    assert!(visible_text_position(&output, "Audio (!)").is_none());

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn toolbar_quick_actions_still_control_emulation() {
    let mut app = test_app(test_directory("toolbar-actions").join("controls.txt"));
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Run");
    assert!(app.session.running);

    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Pause");
    assert!(!app.session.running);
    let cycles = app.session.system.as_ref().unwrap().cycles();
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Step");
    assert!(app.session.system.as_ref().unwrap().cycles() > cycles);

    app.session.system.as_mut().unwrap().cpu_mut().pc = 0x4321;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Reset");
    assert_eq!(
        app.session.system.as_ref().unwrap().cpu().pc,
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
    click_text_at_size(&ctx, &mut app, &output, "File", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
    assert!(visible_text_position(&output, "No recent cartridges").is_some());
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "BIOS", size);
    assert!(visible_text_position(&output, "Load BIOS…").is_some());
    assert!(visible_text_position(&output, "Load from GC_ROM_DIR").is_some());

    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    click_text_at_size(&ctx, &mut app, &output, "Emulation", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed", size);
    assert!(visible_text_position(&output, "Real-hardware DMA timing").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Real-hardware DMA timing", size);
    assert!(!app.session.system.as_ref().unwrap().dma_timing());

    let output = open_menu_at_size(&ctx, &mut app, "Emulation", "Patches", size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Patches", size);
    assert!(visible_text_position(&output, "No patches for the inserted cartridges").is_some());
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Cheats", size);
    assert!(visible_text_position(&output, "Reload cheats").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Reload cheats", size);
    assert_eq!(toast(&app), "Cheats reloaded; all cheats are disabled");

    let (cart, crc) = write_cart(&directory, "recent.tgc", b"RECENT   ", 0x11);
    app.insert_cart_file(0, &cart).unwrap();
    app.eject_cart(0);
    let output = open_menu_at_size(&ctx, &mut app, "File", "Recent cartridges", size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Recent cartridges", size);
    click_text_at_size(&ctx, &mut app, &output, "recent.tgc", size);
    assert_eq!(slot_crc(&app, 0), Some(crc));

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn tools_menu_requires_a_loaded_bios() {
    let mut app = test_app(test_directory("tools-without-bios").join("controls.txt"));
    app.session.system = None;
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let output = click_menu_item(&ctx, &mut app, &output, "Tools", "Memory…");
    assert!(!app.debugger.memory.open);
    click_text(&ctx, &mut app, &output, "Graphics…");
    app.session.system = Some(System::with_registry(zero_bios(), gc_enhance::REGISTRY));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        app.session.system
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

/// Shapes filled with `colour`, counted through nested shape lists.
fn filled_with(output: &egui::FullOutput, colour: egui::Color32) -> usize {
    fn count(shape: &egui::Shape, colour: egui::Color32) -> usize {
        match shape {
            egui::Shape::Rect(rect) => usize::from(rect.fill == colour),
            egui::Shape::Circle(circle) => usize::from(circle.fill == colour),
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, colour)).sum(),
            _ => 0,
        }
    }
    output
        .shapes
        .iter()
        .map(|shape| count(&shape.shape, colour))
        .sum()
}

#[test]
fn input_indicator_lights_what_the_console_sees() {
    use crate::input_indicator::{Part, lit_parts};
    let input = InputState {
        buttons: button::UP | button::A | button::SOUND,
        stylus: Some((3, 4)),
    };
    assert_eq!(
        lit_parts(input),
        vec![
            Part::Button(button::UP),
            Part::Button(button::A),
            Part::Button(button::SOUND),
            Part::Stylus
        ]
    );
    assert!(lit_parts(InputState::default()).is_empty());

    let directory = test_directory("input-indicator");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let accent = crate::theme::DARK.accent;
    let idle = filled_with(&ui_frame(&ctx, &mut app, vec![]), accent);
    // The default keys for Up, A and Sound.
    let keys = [egui::Key::ArrowUp, egui::Key::Z, egui::Key::M];
    let pressed = ui_frame(
        &ctx,
        &mut app,
        keys.iter().map(|&key| key_event(key, true)).collect(),
    );
    assert_eq!(
        app.session.system.as_ref().unwrap().bus().input().buttons,
        button::UP | button::A | button::SOUND
    );
    assert_eq!(
        filled_with(&pressed, accent) - idle,
        3,
        "each held button is lit in the accent colour"
    );
}
