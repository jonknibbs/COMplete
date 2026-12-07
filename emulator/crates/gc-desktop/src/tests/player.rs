//! The player-first layout (PLAN item 29): Developer mode off shows only the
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
        "Run (F5)",
        "Step (F10)",
        "Launch cart",
        "Tiger Game.com",
    ] {
        assert!(
            visible_text_position(&output, hidden).is_none(),
            "{hidden:?} belongs to Developer mode"
        );
    }
    assert!(app.screen_rect.is_some(), "the game screen shows");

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
    for shown in ["Debugger", "Slot 1", "Step (F10)", "Boot into game"] {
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
    let system = app.system.as_ref().unwrap();
    assert!(
        system.bus().graphics_trace().is_some(),
        "Graphics traces while open"
    );
    assert!(app.debugger.cpu.open);
    // A breakpoint, a write-watch and profiling (which otherwise starts with
    // the next emulated frame) armed in Developer mode.
    let system = app.system.as_mut().unwrap();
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
    let system = app.system.as_ref().unwrap();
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
    let cycles = app.system.as_ref().unwrap().cycles();
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    assert_eq!(
        app.system.as_ref().unwrap().cycles(),
        cycles,
        "F10 does nothing"
    );
    app.settings.developer_mode = true;
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, false)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F10, true)]);
    assert!(app.system.as_ref().unwrap().cycles() > cycles, "F10 steps");
}
