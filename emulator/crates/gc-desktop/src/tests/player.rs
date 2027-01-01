//! The player-first layout: Developer mode off shows only the
//! menu bar, the screen and the status bar.

use super::*;

const MENUS: [&str; 7] = [
    "File",
    "Emulation",
    "Video",
    "Audio",
    "Input",
    "Tools",
    "Help",
];

fn player_app(name: &str) -> (PathBuf, DesktopApp) {
    let directory = test_directory(name);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    (directory, app)
}

#[test]
fn player_layout_shows_only_menus_screen_and_status_bar() {
    let (_directory, mut app) = player_app("player-layout");
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    for menu in MENUS {
        assert!(
            visible_text_position(&output, menu).is_some(),
            "{menu:?} menu should show"
        );
    }
    for hidden in [
        "Debugger",
        "Registers",
        "Slot 1",
        "Run",
        "Step",
        "Launch cart",
        "Tiger Game.com",
    ] {
        assert!(
            visible_text_position(&output, hidden).is_none(),
            "{hidden:?} belongs to Developer mode"
        );
    }
    assert!(app.display.screen_rect.is_some(), "the game screen shows");

    // The inspection tools are not offered, and Step is not in Emulation.
    let _ = output;
    let output = open_menu_at_size(
        &ctx,
        &mut app,
        "Tools",
        "Developer mode",
        Vec2::new(1100.0, 720.0),
    );
    for hidden in ["Memory…", "Graphics…", "CPU Profiler…"] {
        assert!(
            visible_text_position(&output, hidden).is_none(),
            "{hidden:?}"
        );
    }
    let output = open_menu_at_size(
        &ctx,
        &mut app,
        "Emulation",
        "Reset",
        Vec2::new(1100.0, 720.0),
    );
    assert!(visible_text_position(&output, "Step one frame").is_none());
    assert!(visible_text_position(&output, "Launch cartridge").is_some());
}

#[test]
fn developer_mode_restores_the_tools_and_is_saved() {
    let (directory, mut app) = player_app("developer-mode");
    let ctx = egui::Context::default();
    let size = Vec2::new(1100.0, 720.0);
    let output = open_menu_at_size(&ctx, &mut app, "Tools", "Developer mode", size);
    click_text(&ctx, &mut app, &output, "Developer mode");
    assert!(app.settings.developer_mode);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.developer_mode);

    let output = settle(&ctx, &mut app);
    for shown in ["Debugger", "Slot 1", "Step", "Boot into game"] {
        assert!(
            visible_text_position(&output, shown).is_some(),
            "{shown:?} should return in Developer mode"
        );
    }
    let output = open_menu_at_size(&ctx, &mut app, "Tools", "Memory…", size);
    click_text(&ctx, &mut app, &output, "Memory…");
    assert!(app.debugger.memory.open);
    let output = open_menu_at_size(&ctx, &mut app, "Tools", "CPU Profiler…", size);
    click_text(&ctx, &mut app, &output, "CPU Profiler…");
    // Last: the test harness embeds its window over the menu bar.
    let output = open_menu_at_size(&ctx, &mut app, "Tools", "Graphics…", size);
    click_text(&ctx, &mut app, &output, "Graphics…");
    settle(&ctx, &mut app);
    let system = app.session.system.as_ref().unwrap();
    assert!(
        system.bus().graphics_trace().is_some(),
        "Graphics traces while open"
    );
    assert!(app.debugger.cpu.open);
    // A breakpoint, a write-watch and profiling (which otherwise starts with
    // the next emulated frame) armed in Developer mode.
    let system = app.session.system.as_mut().unwrap();
    system.set_profiling(true);
    system.breakpoints_mut().push(0x1234);
    system.set_write_watches(vec![(0x0100, 0x0101)]);

    // Turning it off hides the panels and closes the inspection windows.
    // (The harness embeds the Graphics window over the menu bar, so this
    // sends the menu's request directly.)
    app.apply_toolbar_request(&ctx, ToolbarRequest::SetDeveloperMode(false));
    assert!(!app.settings.developer_mode);
    assert!(
        !DesktopSettings::load(&directory.join(settings::FILE_NAME))
            .unwrap()
            .developer_mode
    );
    assert!(!app.debugger.memory.open);
    let output = settle(&ctx, &mut app);
    assert!(visible_text_position(&output, "Debugger").is_none());
    let system = app.session.system.as_ref().unwrap();
    assert!(
        system.bus().graphics_trace().is_none(),
        "Graphics tracing stops"
    );
    assert!(system.profiler().is_none(), "profiling stops");
    assert!(
        system.breakpoints().is_empty(),
        "breakpoints are cleared so they cannot stop a player's game"
    );
    assert!(
        system.write_watches().is_empty(),
        "write-watches are cleared"
    );
    let _ = fs::remove_dir_all(directory);
}

fn settle(ctx: &egui::Context, app: &mut DesktopApp) -> egui::FullOutput {
    let mut output = ui_frame(ctx, app, vec![]);
    for _ in 0..2 {
        output = ui_frame(ctx, app, vec![]);
    }
    output
}

#[test]
fn ctrl_o_is_the_open_cartridge_shortcut() {
    let ctx = egui::Context::default();
    let read = |modifiers: egui::Modifiers, enabled: bool| {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::O,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut open = false;
        let _ = ctx.run(input, |ctx| {
            open = ctx.input(|input| Shortcuts::read(input, 0, enabled, false).open_cart);
        });
        open
    };
    assert!(read(egui::Modifiers::COMMAND, true));
    assert!(
        !read(egui::Modifiers::NONE, true),
        "plain O may be a console key"
    );
    assert!(
        !read(egui::Modifiers::COMMAND, false),
        "shortcuts can be disabled"
    );
}

#[test]
fn f10_steps_only_in_developer_mode() {
    let (_directory, mut app) = player_app("f10-player");
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let cycles = app.session.system.as_ref().unwrap().cycles();
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    assert_eq!(
        app.session.system.as_ref().unwrap().cycles(),
        cycles,
        "F10 does nothing"
    );
    app.settings.developer_mode = true;
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, false)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    assert!(app.session.system.as_ref().unwrap().cycles() > cycles, "F10 steps");
}

/// A frame at `time` seconds in which the main window has focus or not,
/// and optionally a tool window does.
fn focus_frame(
    ctx: &egui::Context,
    app: &mut DesktopApp,
    time: f64,
    focused: bool,
    tool_focused: bool,
) -> egui::FullOutput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(1100.0, 720.0),
        )),
        time: Some(time),
        focused,
        events: vec![egui::Event::WindowFocused(focused)],
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::from_hash_of("tool"))
        .or_default()
        .focused = Some(tool_focused);
    ctx.run(input, |ctx| app.update_ui(ctx))
}

fn shows(output: &egui::FullOutput, text: &str) -> bool {
    visible_text_position(output, text).is_some()
}

#[test]
fn status_bar_shows_the_cart_title_and_state_icons() {
    let directory = test_directory("status-badges");
    let (cart, _) = write_cart(&directory, "Lights Out (USA).tgc", b"LIGHTSOUT", 0);
    let mut app = launch(&directory, Some(cart));
    app.settings.developer_mode = false;
    let ctx = egui::Context::default();
    app.session.running = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    let title = format!(
        "{}  Lights Out (USA)",
        egui_phosphor::regular::GAME_CONTROLLER
    );
    assert!(
        shows(&output, &title),
        "the file name, not the header title"
    );
    let paused = format!("{} Paused", egui_phosphor::regular::PAUSE);
    assert!(!shows(&output, &paused), "no icon while running");

    app.session.running = false;
    app.settings_ctx().set_overclock(200);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(shows(&output, &paused));
    assert!(shows(
        &output,
        &format!("{} {}", egui_phosphor::regular::GAUGE, overclock_label(200))
    ));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn paused_overlay_says_how_to_resume_and_leaves_the_frame_alone() {
    let (directory, mut app) = player_app("paused-overlay");
    let ctx = egui::Context::default();
    app.session.running = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(!shows(&output, "F5 to resume"));
    let frame = app
        .session.system
        .as_ref()
        .unwrap()
        .framebuffer_rgba_with_bios_colour(false);

    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    assert!(!app.session.running);
    let output = if shows(&output, "F5 to resume") {
        output
    } else {
        ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)])
    };
    let hint = visible_text_position(&output, "F5 to resume").expect("overlay shows");
    assert!(app.display.screen_rect.unwrap().contains(hint), "on the screen");
    assert_eq!(
        app.session.system
            .as_ref()
            .unwrap()
            .framebuffer_rgba_with_bios_colour(false),
        frame,
        "the emulated frame is untouched"
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn pause_in_background_pauses_and_resumes_only_its_own_pause() {
    let (directory, mut app) = player_app("pause-in-background");
    let ctx = egui::Context::default();
    app.session.running = true;
    ui_frame(&ctx, &mut app, vec![]);

    // Off by default: losing focus changes nothing.
    focus_frame(&ctx, &mut app, 1.0, false, false);
    focus_frame(&ctx, &mut app, 2.0, false, false);
    assert!(app.session.running);
    focus_frame(&ctx, &mut app, 3.0, true, false);

    let output = open_menu_at_size(
        &ctx,
        &mut app,
        "Emulation",
        "Pause in background",
        Vec2::new(1100.0, 720.0),
    );
    click_text(&ctx, &mut app, &output, "Pause in background");
    assert!(app.settings.pause_in_background);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.pause_in_background);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::Escape, false)]);
    assert!(app.session.running);

    // A tool window of the app (Colourizer, Memory, Graphics) having focus
    // is not the background, nor is focus briefly passing between windows.
    focus_frame(&ctx, &mut app, 10.0, false, true);
    focus_frame(&ctx, &mut app, 11.0, false, true);
    assert!(app.session.running, "a focused tool window keeps the game running");
    focus_frame(&ctx, &mut app, 12.0, false, false);
    focus_frame(&ctx, &mut app, 12.1, true, false);
    assert!(app.session.running, "a moment without focus is ignored");

    focus_frame(&ctx, &mut app, 20.0, false, false);
    assert!(app.session.running, "waits out the grace period");
    let output = focus_frame(&ctx, &mut app, 20.5, false, false);
    assert!(!app.session.running, "pauses when no window of the app is active");
    assert!(shows(&output, "Resumes when the window is active"));
    focus_frame(&ctx, &mut app, 21.0, true, false);
    assert!(app.session.running, "resumes on return");

    // A pause the player chose stays when focus comes back.
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
    assert!(!app.session.running);
    focus_frame(&ctx, &mut app, 30.0, false, false);
    focus_frame(&ctx, &mut app, 31.0, false, false);
    focus_frame(&ctx, &mut app, 32.0, true, false);
    assert!(!app.session.running, "the player's pause is kept");

    // Something else starting emulation while paused in the background
    // (a cartridge dropped on the window) ends the background pause, so a
    // later stop is not undone on return.
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
    focus_frame(&ctx, &mut app, 40.0, false, false);
    focus_frame(&ctx, &mut app, 41.0, false, false);
    assert!(app.session.auto_paused);
    app.session.running = true;
    focus_frame(&ctx, &mut app, 41.1, false, false);
    assert!(!app.session.auto_paused);
    app.session.running = false; // e.g. a breakpoint
    focus_frame(&ctx, &mut app, 42.0, true, false);
    assert!(
        !app.session.running,
        "a stop that was not the background pause stays"
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_switched_off_console_says_which_key_switches_it_on() {
    let directory = test_directory("console-off");
    let mut app = test_app(directory.join("controls.txt"));
    app.choose_open_bios();
    app.session.running = false;
    let run = |app: &mut DesktopApp, frames: u32, buttons: u16| {
        let system = app.session.system.as_mut().unwrap();
        system.input_mut().buttons = buttons;
        for _ in 0..frames {
            system.run_frame();
        }
        system.input_mut().buttons = 0;
    };
    let shown = |app: &mut DesktopApp| {
        let ctx = egui::Context::default();
        app.session.running = true;
        ui_frame(&ctx, app, vec![]);
        let output = ui_frame(&ctx, app, vec![]);
        app.session.running = false;
        visible_text_position(&output, "Press P to switch it on").is_some()
    };
    run(&mut app, 1500, 0);
    assert!(!shown(&mut app));
    run(&mut app, 6, button::POWER);
    run(&mut app, 120, 0);
    assert!(shown(&mut app));
    run(&mut app, 6, button::POWER);
    run(&mut app, 120, 0);
    assert!(!shown(&mut app));
    let _ = fs::remove_dir_all(directory);
}
