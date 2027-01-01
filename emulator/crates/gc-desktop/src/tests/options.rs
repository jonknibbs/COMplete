//! Host options: CPU speed, DMA timing, auto power-off.

use super::*;

#[test]
fn deferred_toolbar_requests_open_the_palette_editor() {
    let mut app = test_app(test_directory("edit-palettes-request").join("controls.txt"));
    let ctx = egui::Context::default();
    assert!(!app.palette_editor.open);
    app.apply_toolbar_request(&ctx, ToolbarRequest::EditPalettes);
    assert!(app.palette_editor.open);
}

#[test]
fn high_refresh_patch_overrides_speed_without_persisting_it() {
    let directory = test_directory("high-refresh-speed");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let patch = gc_enhance::patches::find("sonic-jam/high-refresh-movement").unwrap();
    let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
    cart.original_crc = patch.cart_crc;
    app.session.system.as_mut().unwrap().insert_cart(0, cart);
    app.settings_ctx().set_overclock(250);

    app.set_patch(patch, true);
    assert_eq!(app.settings_ctx().effective_overclock(), 600);
    assert_eq!(app.settings.overclock, 250);
    let saved = DesktopSettings::load(&path.with_file_name(settings::FILE_NAME)).unwrap();
    assert_eq!(saved.overclock, 250);
    assert!(saved.patch_enabled(patch));

    let ctx = egui::Context::default();
    let size = Vec2::new(800.0, 400.0);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    assert!(visible_text_position(&output, "Emulation (6×)").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Emulation (6×)", size);
    let output = ui_frame_at_size(&ctx, &mut app, vec![], size);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Speed (6×)", size);
    assert!(
        visible_text_position(&output, "An enabled patch has set the CPU speed to 6×.").is_some()
    );
    assert!(visible_text_position(&output, "Disable the patch to restore 2.5×.").is_some());

    app.install_bios(zero_bios(), None, "BIOS reloaded");
    assert_eq!(app.settings_ctx().effective_overclock(), 600);
    app.set_patch(patch, false);
    assert_eq!(app.settings_ctx().effective_overclock(), 250);
    app.set_patch(patch, true);
    app.eject_cart(0);
    assert_eq!(app.settings_ctx().effective_overclock(), 250);

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn overclock_setting_applies_and_persists_across_bios_loads() {
    let directory = test_directory("overclock");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    assert_eq!(
        app.session.system.as_ref().unwrap().overclock(),
        OVERCLOCK_STOCK
    );

    app.settings_ctx().set_overclock(250);
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), 250);
    assert_eq!(app.session.status, "CPU speed 2.5×");
    let settings_path = path.with_file_name(settings::FILE_NAME);
    assert_eq!(
        DesktopSettings::load(&settings_path).unwrap().overclock,
        250
    );

    app.install_bios(zero_bios(), None, "BIOS reloaded");
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), 250);
    let reopened = test_app(path.clone());
    assert_eq!(reopened.session.system.as_ref().unwrap().overclock(), 250);

    app.settings_ctx().set_overclock(800);
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), 800);
    assert_eq!(app.session.status, "CPU speed 8×");
    assert_eq!(
        DesktopSettings::load(&settings_path).unwrap().overclock,
        800
    );
    app.install_bios(zero_bios(), None, "BIOS reloaded at 8×");
    assert_eq!(app.session.system.as_ref().unwrap().overclock(), 800);
    let reopened = test_app(path.clone());
    assert_eq!(reopened.session.system.as_ref().unwrap().overclock(), 800);

    app.settings_ctx().set_overclock(9999);
    assert_eq!(app.settings.overclock, OVERCLOCK_MAX);
    app.settings_ctx().set_overclock(OVERCLOCK_STOCK);
    assert_eq!(
        app.session.system.as_ref().unwrap().overclock(),
        OVERCLOCK_STOCK
    );
    assert_eq!(
        DesktopSettings::load(&settings_path).unwrap().overclock,
        OVERCLOCK_STOCK
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sound_style_defaults_to_enhanced_and_persists_across_bios_loads() {
    use crate::sound::{SoundChoice, SoundPreset};
    let directory = test_directory("sound-style");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let machine = |app: &mut DesktopApp| {
        let audio = app.session.system.as_mut().unwrap().audio_mut();
        (
            audio.smooth_sample_starts(),
            audio.smooth_note_edges(),
            audio.mixes_dac_with_tones(),
            audio.overlap_samples(),
            audio.render_options(),
        )
    };
    let enhanced = SoundChoice::ENHANCED;
    let expect = |choice: SoundChoice| {
        (
            choice.smooth_sample_starts,
            choice.smooth_note_edges,
            choice.mix_samples_with_music,
            choice.overlap_samples,
            choice.render,
        )
    };
    assert_eq!(app.settings.sound.preset, SoundPreset::Enhanced);
    assert_eq!(machine(&mut app), expect(enhanced));
    let before = app.session.system.as_ref().unwrap().save_state();

    let mut sound = app.settings.sound;
    sound.choose(SoundPreset::Original);
    app.settings_ctx().set_sound(sound);
    assert_eq!(app.session.status, "Sound: Original");
    assert_eq!(machine(&mut app), expect(SoundChoice::ORIGINAL));
    assert_eq!(app.session.system.as_ref().unwrap().save_state(), before);
    let settings_path = path.with_file_name(settings::FILE_NAME);
    assert_eq!(DesktopSettings::load(&settings_path).unwrap().sound, sound);
    app.install_bios(zero_bios(), None, "BIOS reloaded");
    assert_eq!(machine(&mut app), expect(SoundChoice::ORIGINAL));
    let mut reopened = test_app(path.clone());
    assert_eq!(machine(&mut reopened), expect(SoundChoice::ORIGINAL));

    // Custom starts from Original; its own options then apply and persist.
    sound.choose(SoundPreset::Custom);
    sound.custom.output = gc_host::audio_output::OutputProfile::Speaker;
    sound.custom.render.band_limited = true;
    sound.custom.overlap_samples = true;
    app.settings_ctx().set_sound(sound);
    assert!(machine(&mut app).4.band_limited);
    assert!(machine(&mut app).3, "overlapping samples");
    assert!(!machine(&mut app).0, "from Original");
    assert_eq!(test_app(path).settings.sound, sound);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn dma_timing_defaults_on_and_persists_across_bios_loads() {
    let directory = test_directory("dma-timing");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    assert!(app.session.system.as_ref().unwrap().dma_timing());

    app.settings_ctx().set_dma_timing(false);
    assert!(!app.session.system.as_ref().unwrap().dma_timing());
    assert_eq!(app.session.status, "DMA timing off");
    let settings_path = path.with_file_name(settings::FILE_NAME);
    assert!(!DesktopSettings::load(&settings_path).unwrap().dma_timing);
    app.install_bios(zero_bios(), None, "BIOS reloaded");
    assert!(!app.session.system.as_ref().unwrap().dma_timing());
    let reopened = test_app(path.clone());
    assert!(!reopened.session.system.as_ref().unwrap().dma_timing());

    app.settings_ctx().set_dma_timing(true);
    assert!(app.session.system.as_ref().unwrap().dma_timing());
    assert!(DesktopSettings::load(&settings_path).unwrap().dma_timing);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn auto_power_off_setting_applies_and_persists_across_bios_loads() {
    let directory = test_directory("auto-power-off");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    assert!(
        app.session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );

    app.settings_ctx().set_auto_power_off_disabled(false);
    assert!(
        !app.session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );
    assert_eq!(app.session.status, "BIOS auto power-off enabled");
    let settings_path = path.with_file_name(settings::FILE_NAME);
    assert!(
        !DesktopSettings::load(&settings_path)
            .unwrap()
            .disable_auto_power_off
    );

    app.install_bios(zero_bios(), None, "BIOS reloaded");
    assert!(
        !app.session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );
    let reopened = test_app(path.clone());
    assert!(
        !reopened
            .session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );

    app.settings_ctx().set_auto_power_off_disabled(true);
    assert!(
        app.session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );
    assert!(
        DesktopSettings::load(&settings_path)
            .unwrap()
            .disable_auto_power_off
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn overclock_labels_are_compact() {
    assert_eq!(overclock_label(100), "1×");
    assert_eq!(overclock_label(150), "1.5×");
    assert_eq!(overclock_label(175), "1.75×");
    assert_eq!(overclock_label(400), "4×");
    assert_eq!(overclock_label(800), "8×");
}

#[test]
fn auto_power_off_option_is_on_the_enhancements_page() {
    let directory = test_directory("auto-power-off-menu");
    let path = directory.join("controls.txt");
    let mut app = test_app(path.clone());
    let ctx = egui::Context::default();

    app.open_preferences(Some(crate::preferences::Page::Enhancements));
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Disable BIOS auto power-off").is_some());
    // On by default: one click turns it off, a second turns it back on.
    click_text(&ctx, &mut app, &output, "Disable BIOS auto power-off");
    assert!(!app.settings.disable_auto_power_off);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Disable BIOS auto power-off");

    assert!(app.settings.disable_auto_power_off);
    assert!(
        app.session
            .system
            .as_ref()
            .unwrap()
            .auto_power_off_disabled()
    );
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        visible_text_position(
            &output,
            "This setting requires the open BIOS or the known internal and external BIOS ROMs."
        )
        .is_some()
    );
    assert!(
        DesktopSettings::load(&path.with_file_name(settings::FILE_NAME))
            .unwrap()
            .disable_auto_power_off
    );

    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_save_the_app_makes_by_itself_keeps_the_settings_notice() {
    let directory = test_directory("save-keeping-notice");
    let mut app = test_app(directory.join("controls.txt"));
    let notice = "Kept settings this version does not know (from a newer version?): x.";
    app.settings.error = Some(notice.to_owned());
    app.settings.updates.last_check = Some(1_800_000_000);
    app.settings.save_keeping_notice();
    assert_eq!(app.settings.error.as_deref(), Some(notice));
    let saved = fs::read_to_string(app.settings.path.as_ref().unwrap()).unwrap();
    assert!(saved.contains("update_last_check=1800000000"), "{saved}");
    let _ = fs::remove_dir_all(directory);
}
