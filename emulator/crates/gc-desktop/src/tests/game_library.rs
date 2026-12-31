//! The game library home screen.

use super::*;
use crate::library::LibraryAction;

/// A session whose library folder holds three cartridges, at startup.
fn library_session(name: &str) -> (PathBuf, PathBuf) {
    let directory = test_directory(name);
    let roms = directory.join("roms");
    write_cart(&roms, "Alpha Quest.tgc", b"ALPHAQST ", 1);
    write_cart(&roms, "Beta Racer.tgc", b"BETARACE ", 2);
    write_cart(&roms, "Gamma Golf.tgc", b"GAMMAGLF ", 3);
    fs::write(roms.join("notes.txt"), "not a cart").unwrap();
    let settings = DesktopSettings {
        library_folder: Some(roms.clone()),
        auto_load: false,
        ..Default::default()
    };
    settings.save(&directory.join(settings::FILE_NAME)).unwrap();
    (directory, roms)
}

fn player_launch(directory: &Path) -> DesktopApp {
    let mut app = launch(directory, None);
    app.settings.developer_mode = false;
    app
}

/// Clicks `pos` twice in one frame: a double-click.
fn double_click(ctx: &egui::Context, app: &mut DesktopApp, pos: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    ui_frame(
        ctx,
        app,
        vec![
            egui::Event::PointerMoved(pos),
            button(true),
            button(false),
            button(true),
            button(false),
        ],
    );
}

fn ctrl_l(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::L,
        physical_key: Some(egui::Key::L),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }
}

#[test]
fn startup_without_a_cartridge_shows_the_library_instead_of_the_prompt() {
    let (directory, _) = library_session("library-startup");
    let mut app = player_launch(&directory);
    assert!(app.library.open, "the home screen is the start");
    assert!(app.session.carts.prompt.is_none());
    assert!(!app.session.running);
    assert_eq!(app.library.entries.len(), 3, "only the .tgc files");

    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    for title in ["Alpha Quest", "Beta Racer", "Gamma Golf"] {
        assert!(visible_text_position(&output, title).is_some(), "{title}");
    }
    assert!(app.display.screen_rect.is_none(), "no game screen, so no stylus");

    click_text(&ctx, &mut app, &output, "Start without a cartridge");
    assert!(!app.library.open);
    assert!(app.session.running, "the BIOS starts without a cartridge");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn restoring_the_paths_defaults_rescans_the_open_library() {
    let (directory, roms) = library_session("library-restore-paths");
    let mut app = player_launch(&directory);
    assert_eq!(app.library.folder.as_deref(), Some(roms.as_path()));
    let ctx = egui::Context::default();
    let mut requests = Vec::new();
    app.restore_page_defaults(crate::preferences::Page::Paths, &mut requests);
    for request in requests {
        app.apply_toolbar_request(&ctx, request);
    }
    assert_eq!(app.library.folder, app.settings.games_folder());
    assert_ne!(app.library.folder.as_deref(), Some(roms.as_path()));
    assert!(app.library.entries.is_empty(), "the old folder's carts are gone");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn an_empty_library_folder_keeps_the_cartridge_prompt() {
    let directory = test_directory("library-empty");
    let app = launch(&directory, None);
    assert!(!app.library.open);
    assert!(app.session.carts.prompt.is_some());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn double_click_boots_into_the_game_and_records_when_it_was_played() {
    let (directory, roms) = library_session("library-launch");
    let mut app = player_launch(&directory);
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let title = visible_text_position(&output, "Beta Racer").unwrap();
    double_click(&ctx, &mut app, title);
    assert!(!app.library.open, "the home screen gives way to the game");
    let path = app.session.carts.files[0].as_ref().map(|(_, path)| path.clone());
    assert_eq!(path, Some(absolute(&roms.join("Beta Racer.tgc"))));
    assert!(
        app.session.carts.fast_launch || app.session.carts.auto_launch.is_some(),
        "boots into it"
    );
    assert!(app.session.running);

    let crc = app.session.carts.files[0].as_ref().unwrap().0;
    let log = crate::library::PlayLog::load(&directory.join(crate::library::FILE_NAME)).unwrap();
    assert!(log.stats(crc).last_played.is_some(), "saved as just played");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn grid_tiles_line_up_in_rows() {
    let (directory, _) = library_session("library-grid-rows");
    let mut app = player_launch(&directory);
    assert!(app.library.grid);
    let ctx = egui::Context::default();
    let titles = |output: &egui::FullOutput| {
        ["Alpha Quest", "Beta Racer", "Gamma Golf"]
            .map(|title| visible_text_position(output, title).expect(title))
    };

    // Wide: one row, every tile at the same height (they used to step down).
    ui_frame(&ctx, &mut app, vec![]);
    let [alpha, beta, gamma] = titles(&ui_frame(&ctx, &mut app, vec![]));
    // Titles' text bounds differ by under a pixel; the old stagger was 10.
    let level = |a: egui::Pos2, b: egui::Pos2| (a.y - b.y).abs() < 1.0;
    assert!(alpha.x < beta.x && beta.x < gamma.x, "side by side");
    assert!(
        level(alpha, beta) && level(beta, gamma),
        "{alpha:?} {beta:?} {gamma:?}"
    );

    // Narrow: two per row, the third wrapping under the first (the long
    // folder path once widened the panel past the window, so it did not).
    let size = Vec2::new(480.0, 720.0);
    ui_frame_at_size(&ctx, &mut app, vec![], size);
    let [alpha, beta, gamma] = titles(&ui_frame_at_size(&ctx, &mut app, vec![], size));
    assert!(level(alpha, beta), "{alpha:?} {beta:?}");
    assert!(
        gamma.y > alpha.y,
        "wrapped to a new row: {alpha:?} {beta:?} {gamma:?}"
    );
    assert!(gamma.x < beta.x, "in the first column");
    let _ = fs::remove_dir_all(directory);
}

/// Two files holding the same cartridge share a CRC; each still gets its own
/// tile, without egui's widget ID clash warning, and is selected alone.
#[test]
fn copies_of_a_cartridge_are_separate_tiles() {
    fn warns(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text().contains("use of widget ID"),
            egui::Shape::Vec(shapes) => shapes.iter().any(warns),
            _ => false,
        }
    }
    let (directory, roms) = library_session("library-copies");
    fs::copy(roms.join("Alpha Quest.tgc"), roms.join("Another Alpha.tgc")).unwrap();
    let mut app = player_launch(&directory);
    let ctx = egui::Context::default();
    // Off by default in release builds.
    ctx.options_mut(|options| options.warn_on_id_clash = true);
    for grid in [true, false] {
        app.library.grid = grid;
        ui_frame(&ctx, &mut app, vec![]);
        let output = ui_frame(&ctx, &mut app, vec![]);
        assert!(!output.shapes.iter().any(|shape| warns(&shape.shape)), "grid {grid}");
        for name in ["Alpha Quest", "Another Alpha"] {
            // Long enough apart not to be a double-click.
            for _ in 0..30 {
                ui_frame(&ctx, &mut app, vec![]);
            }
            click_text(&ctx, &mut app, &output, name);
            assert_eq!(app.library.selected, Some(roms.join(format!("{name}.tgc"))));
        }
    }
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn ctrl_l_pauses_for_the_library_and_resumes_on_return() {
    let (directory, roms) = library_session("library-toggle");
    let mut app = player_launch(&directory);
    app.launch_from_library(&roms.join("Alpha Quest.tgc"));
    app.session.carts.fast_launch = false;
    assert!(app.session.running && !app.library.open);
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![ctrl_l(true)]);
    ui_frame(&ctx, &mut app, vec![ctrl_l(false)]);
    assert!(app.library.open);
    assert!(!app.session.running, "the game waits behind the home screen");
    let output = ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, true)]);
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F5, false)]);
    assert!(!app.session.running, "F5 does not run it behind the home screen");
    assert!(visible_text_position(&output, "Back to game").is_some());

    ui_frame(&ctx, &mut app, vec![ctrl_l(true)]);
    assert!(!app.library.open);
    assert!(app.session.running, "resumes");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn favourites_filter_and_are_saved() {
    let (directory, _) = library_session("library-favourites");
    let mut app = player_launch(&directory);
    let ctx = egui::Context::default();
    // List view: each row starts with its star.
    app.library.grid = false;
    let output = ui_frame(&ctx, &mut app, vec![]);
    let gamma = visible_text_position(&output, "Gamma Golf").unwrap();
    let stars = visible_text_positions(&output, egui_phosphor::regular::STAR);
    let star = stars
        .into_iter()
        .min_by(|a, b| (a.y - gamma.y).abs().total_cmp(&(b.y - gamma.y).abs()))
        .unwrap();
    click_at(&ctx, &mut app, star);
    let crc = app
        .library
        .entries
        .iter()
        .find(|entry| entry.name == "Gamma Golf")
        .unwrap()
        .crc;
    assert!(app.library.log.stats(crc).favourite);
    let log = crate::library::PlayLog::load(&directory.join(crate::library::FILE_NAME)).unwrap();
    assert!(log.stats(crc).favourite, "saved");

    app.library.filter.favourites = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Gamma Golf").is_some());
    assert!(visible_text_position(&output, "Alpha Quest").is_none());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn play_time_counts_emulated_frames_with_the_cartridge_in() {
    let (directory, roms) = library_session("library-play-time");
    let mut app = player_launch(&directory);
    app.launch_from_library(&roms.join("Gamma Golf.tgc"));
    app.session.carts.fast_launch = false;
    let crc = app.session.carts.files[0].as_ref().unwrap().0;
    let ctx = egui::Context::default();
    app.session.pacing.restart(Instant::now() - Duration::from_secs(1));
    ui_frame(&ctx, &mut app, vec![]);
    let frames = app.library.log.stats(crc).frames;
    assert!(frames > 0, "frames run are counted");

    // Paused frames are not.
    app.session.running = false;
    app.session.pacing.restart(Instant::now() - Duration::from_secs(1));
    ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.library.log.stats(crc).frames, frames);

    // Saved about once a minute of play.
    app.library.record_play(3600);
    let log = crate::library::PlayLog::load(&directory.join(crate::library::FILE_NAME)).unwrap();
    assert_eq!(log.stats(crc).frames, frames + 3600);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_cartridge_opened_some_other_way_closes_the_home_screen() {
    let (directory, _) = library_session("library-other-insert");
    let mut app = player_launch(&directory);
    assert!(app.library.open && app.library.startup);
    let elsewhere = directory.join("elsewhere");
    let (cart, _) = write_cart(&elsewhere, "Delta.tgc", b"DELTA    ", 4);
    let ctx = egui::Context::default();
    let _ = drop_file(&ctx, &mut app, cart);
    assert!(!app.library.open, "the game is not left running behind it");
    assert!(!app.library.startup);
    assert!(app.session.running);

    // Nor does anything run behind the home screen once open.
    ui_frame(&ctx, &mut app, vec![ctrl_l(true)]);
    ui_frame(&ctx, &mut app, vec![ctrl_l(false)]);
    assert!(app.library.open);
    app.session.running = true; // e.g. Emulation > Launch cartridge
    ui_frame(&ctx, &mut app, vec![]);
    assert!(!app.session.running);
    // Keys for the console and shortcuts do not reach it.
    ui_frame(&ctx, &mut app, vec![key_event(egui::Key::F2, true)]);
    assert!(app.library.open);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_patched_cartridge_keeps_its_play_time_under_its_file() {
    let (directory, roms) = library_session("library-patched");
    // An IPS patch beside the cartridge changes one byte when it loads.
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0x00, 0x40, 0x00, 0x00, 0x01, 0x99]);
    ips.extend_from_slice(b"EOF");
    fs::write(roms.join("Alpha Quest.ips"), ips).unwrap();
    let mut app = player_launch(&directory);
    let file_crc = app
        .library
        .entries
        .iter()
        .find(|entry| entry.name == "Alpha Quest")
        .unwrap()
        .crc;
    app.launch_from_library(&roms.join("Alpha Quest.tgc"));
    assert_ne!(
        app.session.carts.files[0].as_ref().unwrap().0,
        file_crc,
        "the patch applied"
    );
    assert!(app.library.log.stats(file_crc).last_played.is_some());
    app.library.record_play(10);
    assert_eq!(app.library.log.stats(file_crc).frames, 10);
    let _ = fs::remove_dir_all(directory);
}

fn entry_crc(app: &DesktopApp, name: &str) -> u32 {
    app.library
        .entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap()
        .crc
}

#[test]
fn box_art_can_be_chosen_taken_from_the_screen_and_removed() {
    use crate::library::thumbs;
    let (directory, roms) = library_session("library-box-art");
    let mut app = player_launch(&directory);
    let ctx = egui::Context::default();
    let crc = entry_crc(&app, "Beta Racer");
    let pictures = directory.join(thumbs::DIR_NAME);
    assert_eq!(app.library.picture_dir.as_deref(), Some(pictures.as_path()));

    // A PNG of any size and colour type.
    let art = directory.join("art.png");
    let picture = thumbs::Picture {
        width: 3,
        height: 4,
        rgba: [10, 20, 30, 128].repeat(12),
    };
    thumbs::write_png(&art, &picture).unwrap();
    app.apply_library_action(LibraryAction::SetCover(crc, art));
    assert_eq!(app.library.message, None);
    let cover = thumbs::cover_path(&pictures, crc);
    assert_eq!(thumbs::read_png(&cover).unwrap(), picture);
    let texture = app.library.pictures.texture(&ctx, &pictures, crc);
    assert_eq!(texture.unwrap().size(), [3, 4]);

    // Not a PNG: refused with a message, the cover kept.
    let bad = directory.join("bad.png");
    fs::write(&bad, "nope").unwrap();
    app.apply_library_action(LibraryAction::SetCover(crc, bad));
    assert!(app.library.message.is_some());
    assert!(cover.is_file());

    app.apply_library_action(LibraryAction::RemoveCover(crc));
    assert!(!cover.exists());
    assert!(app.library.pictures.texture(&ctx, &pictures, crc).is_none());

    // While playing, the game screen becomes the box art.
    app.launch_from_library(&roms.join("Beta Racer.tgc"));
    app.apply_library_action(LibraryAction::CoverFromScreen(crc));
    let taken = thumbs::read_png(&cover).unwrap();
    assert_eq!((taken.width, taken.height), (SCREEN_WIDTH, SCREEN_HEIGHT));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_cartridge_without_a_title_screen_is_not_retried_endlessly() {
    let directory = test_directory("library-thumbnail-fails");
    let roms = directory.join("roms");
    write_cart(&roms, "Blank.tgc", b"BLANK    ", 0);
    DesktopSettings {
        library_folder: Some(roms.clone()),
        auto_load: false,
        ..Default::default()
    }
    .save(&directory.join(settings::FILE_NAME))
    .unwrap();
    let mut app = player_launch(&directory);
    app.library.auto_thumbnails = true;
    let crc = entry_crc(&app, "Blank");
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    let _ = output;
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(
        visible_text_position(&output, "Taking thumbnails from title screens… 1 to go").is_some()
    );
    // The test BIOS is all zeros, so the cartridge never draws.
    let started = Instant::now();
    while !app.library.pictures.failed.contains_key(&crc) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the worker answers"
        );
        std::thread::sleep(Duration::from_millis(50));
        ui_frame(&ctx, &mut app, vec![]);
    }
    let worker = app.library.pictures.worker.as_ref().unwrap();
    assert!(worker.pending.is_empty(), "not asked again");

    // Remembered on disk, so the next run does not boot it again.
    let pictures = directory.join(crate::library::thumbs::DIR_NAME);
    assert!(crate::library::thumbs::failed_path(&pictures, crc).is_file());
    drop(app);
    let mut app = player_launch(&directory);
    app.library.auto_thumbnails = true;
    ui_frame(&ctx, &mut app, vec![]);
    ui_frame(&ctx, &mut app, vec![]);
    assert!(app.library.pictures.failed.contains_key(&crc));
    assert!(app.library.pictures.worker.is_none(), "nothing to take");

    // Asking again clears the mark and takes it again, even with box art.
    let art = directory.join("art.png");
    crate::library::thumbs::write_png(
        &art,
        &crate::library::thumbs::Picture {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        },
    )
    .unwrap();
    app.apply_library_action(LibraryAction::SetCover(crc, art));
    app.apply_library_action(LibraryAction::RetakeThumbnail(crc));
    assert!(!crate::library::thumbs::failed_path(&pictures, crc).exists());
    assert!(!app.library.pictures.failed.contains_key(&crc));
    let worker = app.library.pictures.worker.as_ref().unwrap();
    assert!(worker.pending.contains(&crc));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn rescanning_reads_only_changed_files() {
    let (directory, roms) = library_session("library-scan-cache");
    let mut app = player_launch(&directory);
    assert_eq!(app.library.entries.len(), 3);
    // Same size and change time: taken from the cache, not read again.
    let gamma = roms.join("Gamma Golf.tgc");
    let modified = fs::metadata(&gamma).unwrap().modified().unwrap();
    let length = fs::metadata(&gamma).unwrap().len() as usize;
    fs::write(&gamma, vec![0xEE; length]).unwrap();
    let file = fs::File::options().write(true).open(&gamma).unwrap();
    file.set_modified(modified).unwrap();
    drop(file);
    let header = |app: &DesktopApp| {
        app.library
            .entries
            .iter()
            .find(|entry| entry.name == "Gamma Golf")
            .unwrap()
            .header_title
            .clone()
    };
    app.rescan_library();
    assert_eq!(header(&app), "GAMMAGLF", "the cached entry");
    // Changed: read again (now without a header).
    let file = fs::File::options().write(true).open(&gamma).unwrap();
    file.set_modified(modified + Duration::from_secs(5))
        .unwrap();
    drop(file);
    app.rescan_library();
    assert_ne!(header(&app), "GAMMAGLF", "read again");
    let _ = fs::remove_dir_all(directory);
}

/// The download itself is tested in `library::homebrew`; tests never use the
/// network.
#[test]
fn a_finished_homebrew_download_shows_its_games_and_failures() {
    let (directory, roms) = library_session("library-homebrew");
    let mut app = player_launch(&directory);
    let ctx = egui::Context::default();
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Get homebrew games").is_some());

    write_cart(&roms, "Tide Pool.tgc", b"TIDE POOL", 4);
    app.library
        .homebrew
        .finish_with(&["Tide Pool"], &["Could not get Other: offline"]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.library.entries.len(), 4);
    assert_eq!(toast(&app), "Added Tide Pool.");
    assert!(visible_text_position(&output, "Could not get Other: offline").is_some());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn an_updated_homebrew_game_still_starts_and_keeps_its_play_time() {
    let (directory, roms) = library_session("library-homebrew-update");
    let mut app = player_launch(&directory);
    let path = roms.join("Beta Racer.tgc");
    app.launch_from_library(&path);
    let old = app.settings.cart.clone().unwrap();
    app.library.log.stats_mut(old.crc).favourite = true;

    let (_, new_crc) = write_cart(&roms, "Beta Racer.tgc", b"BETARACE ", 9);
    app.library
        .homebrew
        .finish_with_update(path, old.crc, new_crc);
    // The library is closed: the game is on screen.
    ui_frame(&egui::Context::default(), &mut app, vec![]);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    let remembered = saved.cart.unwrap();
    assert_eq!(remembered.crc, new_crc);
    assert!(remembered.load_verified().is_ok());
    assert_eq!(saved.recent[0].crc, new_crc);
    assert!(app.library.log.stats(new_crc).favourite);
    let _ = fs::remove_dir_all(directory);
}
