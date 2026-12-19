//! The design language (`docs/ux-design.md`): theme tokens, fonts, the
//! theme setting, the app icon, Help > About and Help > What's new.

use super::*;

use crate::theme::{DARK, LIGHT, ThemeChoice, Tokens};
use egui::{Color32, Theme};

/// WCAG 2 contrast ratio between two opaque colours.
fn contrast(a: Color32, b: Color32) -> f32 {
    let luminance = |colour: Color32| {
        let channel = |value: u8| {
            let c = f32::from(value) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(colour.r()) + 0.7152 * channel(colour.g()) + 0.0722 * channel(colour.b())
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn text_tokens_are_legible_on_every_background() {
    for (name, t) in [("dark", &DARK), ("light", &LIGHT)] {
        let foregrounds = [
            ("text", t.text),
            ("text_weak", t.text_weak),
            ("accent", t.accent),
            ("lcd", t.lcd),
            ("ok", t.ok),
            ("warn", t.warn),
            ("error", t.error),
            ("link", t.link),
        ];
        for (fg_name, fg) in foregrounds {
            for (bg_name, bg) in [("bg", t.bg), ("panel", t.panel), ("surface", t.surface)] {
                let ratio = contrast(fg, bg);
                assert!(
                    ratio >= 4.5,
                    "{name} {fg_name} on {bg_name} has contrast {ratio:.2}, below 4.5"
                );
            }
        }
        assert!(contrast(t.text, t.raised) >= 7.0, "{name} button text");
        assert!(contrast(t.on_accent, t.accent) >= 4.5, "{name} on_accent");
    }
}

#[test]
fn theme_choices_round_trip_through_their_ids() {
    for choice in ThemeChoice::ALL {
        assert_eq!(ThemeChoice::from_id(choice.id()), Some(choice));
    }
    assert_eq!(ThemeChoice::from_id("Dark"), Some(ThemeChoice::Dark));
    assert_eq!(ThemeChoice::from_id("sepia"), None);
    assert_eq!(ThemeChoice::default(), ThemeChoice::System);
}

#[test]
fn applying_the_theme_installs_both_styles_and_the_preference() {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx, ThemeChoice::Light);
    assert_eq!(
        ctx.options(|o| o.theme_preference),
        egui::ThemePreference::Light
    );
    assert_eq!(ctx.theme(), Theme::Light);
    for (theme, tokens) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        let style = ctx.style_of(theme);
        assert_eq!(style.visuals.panel_fill, tokens.panel);
        assert_eq!(style.visuals.window_fill, tokens.surface);
        assert_eq!(style.visuals.warn_fg_color, tokens.warn);
        assert_eq!(style.visuals.error_fg_color, tokens.error);
        assert_eq!(style.visuals.dark_mode, theme == Theme::Dark);
        let weak = style.visuals.weak_text_color();
        let channel_gap = |a: u8, b: u8| a.abs_diff(b);
        assert!(
            channel_gap(weak.r(), tokens.text_weak.r()) <= 1
                && channel_gap(weak.g(), tokens.text_weak.g()) <= 1
                && channel_gap(weak.b(), tokens.text_weak.b()) <= 1,
            "{theme:?} weak text {weak:?} should be text_weak {:?}",
            tokens.text_weak
        );
        let heading = &style.text_styles[&egui::TextStyle::Heading];
        assert_eq!(
            heading.family,
            egui::FontFamily::Name(crate::theme::HEADING_FAMILY.into())
        );
    }
    crate::theme::set_choice(&ctx, ThemeChoice::Dark);
    assert_eq!(ctx.theme(), Theme::Dark);
    // By value: two references to a `const` need not share an address.
    assert_eq!(*Tokens::of(Theme::Dark), DARK);
}

#[test]
fn bundled_fonts_come_first_and_keep_egui_fallbacks() {
    let fonts = crate::theme::fonts();
    let proportional = &fonts.families[&egui::FontFamily::Proportional];
    let monospace = &fonts.families[&egui::FontFamily::Monospace];
    let heading = &fonts.families[&egui::FontFamily::Name(crate::theme::HEADING_FAMILY.into())];
    assert_eq!(proportional[0], "inter");
    assert_eq!(monospace[0], "jetbrains-mono");
    assert_eq!(heading[0], "inter-semibold");
    for family in [proportional, monospace, heading] {
        assert!(
            family.iter().any(|name| name == "emoji-icon-font"),
            "egui's symbol fallback is kept"
        );
        assert!(
            family.iter().any(|name| name == "phosphor"),
            "the icon font is in every family"
        );
    }
}

#[test]
fn theme_menu_choice_is_applied_and_saved() {
    let directory = test_directory("theme-setting");
    fs::create_dir_all(&directory).unwrap();
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx, app.settings.theme);
    app.apply_toolbar_request(&ctx, ToolbarRequest::SetTheme(ThemeChoice::Light));
    assert_eq!(app.settings.theme, ThemeChoice::Light);
    assert_eq!(ctx.theme(), Theme::Light);
    let saved = fs::read_to_string(directory.join(settings::FILE_NAME)).unwrap();
    assert!(saved.contains("theme=light\n"), "{saved}");
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn app_icon_decodes_to_a_square_rgba_image() {
    let (width, height, rgba) = about::icon_rgba();
    assert_eq!((width, height), (256, 256));
    assert_eq!(rgba.len(), 256 * 256 * 4);
    // Transparent corners, opaque body.
    assert_eq!(rgba[3], 0);
    let centre = (128 * 256 + 128) * 4;
    assert_eq!(rgba[centre + 3], 255);
}

#[test]
fn about_window_shows_version_build_and_licences() {
    let directory = test_directory("about");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    app.about.open = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in [
        format!("About {}", about::APP_NAME),
        format!("Version {}", about::VERSION),
        about::BUILD_HASH.to_owned(),
    ] {
        assert!(
            visible_text_position(&output, &text).is_some(),
            "{text:?} should be shown"
        );
    }
    for notice in &about::NOTICES {
        let header = format!("{} — {}", notice.name, notice.licence);
        assert!(
            visible_text_position(&output, &header).is_some(),
            "{header:?} should be listed"
        );
        assert!(notice.text.contains("Permission") || notice.text.contains("permission"));
    }
}

#[test]
fn whats_new_opens_after_an_update_on_this_version() {
    let directory = test_directory("whats-new");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let mut seen = crate::version::Version::parse("0.0.1");
    assert!(app.whats_new.note_startup(&mut seen, false));
    let output = ui_frame(&ctx, &mut app, vec![]);
    // The newest section heads the list: this version's in a release (an
    // empty Unreleased is not shown), or Unreleased (open, and possibly long)
    // in a development build. That this version's section starts open is
    // tested in `whats_new`.
    let title = crate::whats_new::newest_shown_title().expect("a changelog section");
    assert!(
        title == "Unreleased" || title.starts_with(&format!("{} - ", about::VERSION)),
        "{title}"
    );
    for text in [
        "What's new".to_owned(),
        format!(
            "{} has been updated from 0.0.1 to {}.",
            about::APP_NAME,
            about::VERSION
        ),
        title.to_owned(),
    ] {
        assert!(
            visible_text_position(&output, &text).is_some(),
            "{text:?} should be shown"
        );
    }
}
