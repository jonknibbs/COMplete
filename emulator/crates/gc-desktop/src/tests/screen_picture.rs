//! Screen filters and picture adjustment (PLAN item 31).

use super::*;

const SIZE: Vec2 = Vec2::new(1100.0, 720.0);

fn player_app(name: &str) -> (PathBuf, DesktopApp) {
    let directory = test_directory(name);
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.developer_mode = false;
    (directory, app)
}

fn texture_size(app: &DesktopApp) -> [usize; 2] {
    app.display.screen.as_ref().expect("screen texture").size()
}

#[test]
fn the_filter_is_chosen_from_the_video_menu_and_prescales_the_screen() {
    let (directory, mut app) = player_app("filter-menu");
    let ctx = egui::Context::default();
    ui_frame_at_size(&ctx, &mut app, vec![], SIZE);
    assert_eq!(texture_size(&app), [SCREEN_WIDTH, SCREEN_HEIGHT]);

    let output = open_menu_at_size(&ctx, &mut app, "Video", "Filter", SIZE);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Filter", SIZE);
    click_text_at_size(&ctx, &mut app, &output, "Sharp bilinear", SIZE);
    assert_eq!(app.settings.screen_filter, ScreenFilter::SharpBilinear);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert_eq!(saved.screen_filter, ScreenFilter::SharpBilinear);

    // The texture is prescaled by the whole number of pixels the screen
    // covers, so only the fractional rest is blended.
    ui_frame_at_size(&ctx, &mut app, vec![], SIZE);
    let screen = app.display.screen_rect.unwrap();
    let whole = (screen.width() / SCREEN_WIDTH as f32).floor() as usize;
    assert!(whole >= 2, "{screen:?}");
    assert_eq!(
        texture_size(&app),
        [SCREEN_WIDTH * whole, SCREEN_HEIGHT * whole]
    );

    // A smaller window prescales less.
    let small = Vec2::new(500.0, 420.0);
    ui_frame_at_size(&ctx, &mut app, vec![], small);
    let screen = app.display.screen_rect.unwrap();
    let whole = (screen.width() / SCREEN_WIDTH as f32).floor() as usize;
    assert_eq!(
        texture_size(&app),
        [SCREEN_WIDTH * whole, SCREEN_HEIGHT * whole]
    );

    app.settings.screen_filter = ScreenFilter::Pixels;
    ui_frame_at_size(&ctx, &mut app, vec![], SIZE);
    assert_eq!(texture_size(&app), [SCREEN_WIDTH, SCREEN_HEIGHT]);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_picture_menu_resets_the_adjustment_and_saves_it() {
    let (directory, mut app) = player_app("picture-menu");
    app.settings.picture = PictureAdjust {
        brightness: 20,
        contrast: 120,
        gamma: 140,
    };
    let ctx = egui::Context::default();
    let output = open_menu_at_size(&ctx, &mut app, "Video", "Picture", SIZE);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "Picture", SIZE);
    for label in ["Brightness", "Contrast", "Gamma"] {
        assert!(
            visible_text_position(&output, label).is_some(),
            "{label} slider"
        );
    }
    // Gamma is shown as a factor, not in hundredths.
    assert!(visible_text_position(&output, "1.40").is_some());
    click_text_at_size(&ctx, &mut app, &output, "Reset", SIZE);
    assert!(app.settings.picture.is_neutral());
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.picture.is_neutral());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn whole_scale_is_exact_at_fractional_display_scales() {
    // Integer scaling places the screen at an exact multiple of device
    // pixels; the scale read back from the rect must not round down.
    for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for offset in 0..40 {
            for factor in 1..=8usize {
                let size = Vec2::new(
                    (SCREEN_WIDTH * factor) as f32,
                    (SCREEN_HEIGHT * factor) as f32,
                ) / ppp;
                let area = egui::Rect::from_min_size(
                    egui::pos2(offset as f32 * 7.3, offset as f32 * 3.1),
                    size + Vec2::splat(offset as f32 / 3.0),
                );
                let rect = screen_rect_in(area, ScreenScaling::Integer, ppp);
                let expected = ((rect.width() * ppp / SCREEN_WIDTH as f32).round() as usize).max(1);
                assert_eq!(
                    whole_device_scale(rect, ppp),
                    expected,
                    "ppp {ppp}, factor {factor}, offset {offset}"
                );
            }
        }
    }
}

#[test]
fn sharp_bilinear_prescales_by_the_whole_scale_at_150_percent() {
    let (directory, mut app) = player_app("filter-hidpi");
    app.settings.scaling = ScreenScaling::Integer;
    app.settings.screen_filter = ScreenFilter::SharpBilinear;
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.5);
    for size in [SIZE, Vec2::new(700.0, 500.0), Vec2::new(1301.0, 911.0)] {
        ui_frame_at_size(&ctx, &mut app, vec![], size);
        ui_frame_at_size(&ctx, &mut app, vec![], size);
        let screen = app.display.screen_rect.unwrap();
        let device = (screen.width() * 1.5).round() as usize;
        assert_eq!(device % SCREEN_WIDTH, 0, "{size:?}: whole multiple");
        assert_eq!(
            texture_size(&app)[0],
            device,
            "{size:?}: prescaled to the exact screen size"
        );
    }
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn lcd_effects_are_chosen_from_the_video_menu_and_fade_while_paused() {
    let (directory, mut app) = player_app("lcd-effects");
    let ctx = egui::Context::default();
    let output = open_menu_at_size(&ctx, &mut app, "Video", "LCD effects", SIZE);
    let output = hover_submenu_at_size(&ctx, &mut app, &output, "LCD effects", SIZE);
    let output = click_text_at_size(&ctx, &mut app, &output, "Pixel grid", SIZE);
    assert!(app.settings.lcd_grid);
    click_text_at_size(&ctx, &mut app, &output, "Ghosting like the real LCD", SIZE);
    assert_eq!(app.settings.lcd_ghosting, Ghosting::Hardware);
    let saved = DesktopSettings::load(&directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.lcd_grid);
    assert_eq!(saved.lcd_ghosting, Ghosting::Hardware);

    // The grid is drawn over the picture: a line after every column and
    // row, while the texture stays as the filter makes it.
    let shapes = |app: &mut DesktopApp| ui_frame_at_size(&ctx, app, vec![], SIZE).shapes.len();
    let with_grid = shapes(&mut app);
    assert_eq!(texture_size(&app), [SCREEN_WIDTH, SCREEN_HEIGHT]);
    app.settings.lcd_grid = false;
    let without = shapes(&mut app);
    assert_eq!(with_grid - without, SCREEN_WIDTH + SCREEN_HEIGHT);
    app.settings.lcd_grid = true;

    // A change of picture starts a fade; the paused app keeps repainting
    // until it has settled.
    assert!(!app.session.running);
    app.settings.picture.brightness = 40;
    let output = ui_frame_at_size(&ctx, &mut app, vec![], SIZE);
    assert!(app.display.presenter.settling());
    assert_eq!(
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        std::time::Duration::ZERO
    );
    let _ = fs::remove_dir_all(directory);
}
