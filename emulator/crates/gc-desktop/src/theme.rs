//! The desktop app's look: colour tokens, fonts, spacing and corner radii from
//! `docs/ux-design.md`, applied as egui styles for the dark and light themes.
//!
//! Widgets should take colours from `ui.visuals()` (for example
//! `warn_fg_color`, `error_fg_color`, `selection.bg_fill`) or from
//! [`Tokens::of`], never from egui's named colour constants, so that both
//! themes stay legible.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, Style, TextStyle, Theme, ThemePreference, Visuals,
};
use std::sync::Arc;

/// The theme the user picked: View > Theme.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ThemeChoice {
    /// Follow the operating system's light or dark setting.
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeChoice {
    pub(crate) const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    /// The value stored in `desktop.txt`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// Parses a stored value; case does not matter.
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.id().eq_ignore_ascii_case(id))
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::System => "Follow system",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    fn preference(self) -> ThemePreference {
        match self {
            Self::System => ThemePreference::System,
            Self::Dark => ThemePreference::Dark,
            Self::Light => ThemePreference::Light,
        }
    }
}

/// The colour tokens of one theme (`docs/ux-design.md`, "Colour").
#[derive(Clone, Copy, Debug)]
#[allow(
    dead_code,
    reason = "on_accent and lcd are for the UX items 29-33 (PLAN.md)"
)]
pub(crate) struct Tokens {
    /// Deepest background: text fields, the screen surround, scroll wells.
    pub bg: Color32,
    /// Side and top panels.
    pub panel: Color32,
    /// Floating windows, menus and popups.
    pub surface: Color32,
    /// Resting buttons and other widgets.
    pub raised: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    /// Hairlines between areas and around windows.
    pub border: Color32,
    pub text: Color32,
    /// Secondary text: hints, disabled labels, units.
    pub text_weak: Color32,
    /// The "power LED": focus, selection, the primary action.
    pub accent: Color32,
    /// Text drawn on an `accent` fill.
    pub on_accent: Color32,
    /// The Game.com LCD's grey-green, for screen-related highlights.
    pub lcd: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub link: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub(crate) const DARK: Tokens = Tokens {
    bg: hex(0x1E1F1C),
    panel: hex(0x262824),
    surface: hex(0x2C2E29),
    raised: hex(0x383A34),
    hover: hex(0x43463E),
    pressed: hex(0x4E5148),
    border: hex(0x3E413A),
    text: hex(0xE6E4DA),
    text_weak: hex(0xA9A79C),
    accent: hex(0xE8A33D),
    on_accent: hex(0x1E1F1C),
    lcd: hex(0x9BAA86),
    ok: hex(0x9BC27A),
    warn: hex(0xE3CF6E),
    error: hex(0xF38B7C),
    link: hex(0xE8B866),
};

pub(crate) const LIGHT: Tokens = Tokens {
    bg: hex(0xE2E0D6),
    panel: hex(0xECEBE4),
    surface: hex(0xF7F6F1),
    raised: hex(0xDDDBD1),
    hover: hex(0xD1CFC4),
    pressed: hex(0xC5C3B7),
    border: hex(0xC9C7BC),
    text: hex(0x23241F),
    text_weak: hex(0x5C5D55),
    accent: hex(0x8A5206),
    on_accent: hex(0xFFFFFF),
    lcd: hex(0x4C5B3C),
    ok: hex(0x3A5E21),
    warn: hex(0x654E00),
    error: hex(0x9C2A21),
    link: hex(0x7A4A0C),
};

impl Tokens {
    pub(crate) fn of(theme: Theme) -> &'static Self {
        match theme {
            Theme::Dark => &DARK,
            Theme::Light => &LIGHT,
        }
    }
}

/// The spacing scale, in points: every margin and gap is one of these.
pub(crate) mod space {
    pub const XS: f32 = 2.0;
    pub const S: f32 = 4.0;
    pub const M: f32 = 8.0;
    pub const L: f32 = 12.0;
    pub const XL: f32 = 16.0;
    #[allow(dead_code, reason = "page margins for the UX items 29-34 (PLAN.md)")]
    pub const XXL: f32 = 24.0;
}

/// Corner radii, in points.
pub(crate) mod radius {
    /// Buttons, fields, checkboxes.
    pub const WIDGET: u8 = 4;
    /// Menus and popups.
    pub const MENU: u8 = 6;
    /// Windows and dialogs.
    pub const WINDOW: u8 = 8;
}

/// Font family names for the bundled fonts beyond egui's two built-in ones.
pub(crate) const HEADING_FAMILY: &str = "heading";

/// Installs the bundled fonts and the dark and light styles, and follows
/// `choice`. Call once at startup and again when the choice changes (the
/// fonts are installed only on the first call).
pub(crate) fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    install_fonts(ctx);
    for theme in [Theme::Dark, Theme::Light] {
        ctx.set_style_of(theme, style(theme));
    }
    ctx.set_theme(choice.preference());
}

/// Sets the theme preference only, for a change made in the menu.
pub(crate) fn set_choice(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_theme(choice.preference());
}

fn install_fonts(ctx: &egui::Context) {
    let installed = egui::Id::new("gc-desktop-fonts-installed");
    if ctx.data(|data| data.get_temp::<bool>(installed).unwrap_or(false)) {
        return;
    }
    ctx.set_fonts(fonts());
    ctx.data_mut(|data| data.insert_temp(installed, true));
}

/// The bundled fonts first, with egui's defaults kept as fallbacks for
/// symbols the bundled fonts lack, and the Phosphor icon font.
pub(crate) fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add(
        "inter-semibold",
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    );
    add(
        "jetbrains-mono",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);

    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let prepend = |family: &mut Vec<String>, name: &str| family.insert(0, name.to_owned());
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        prepend(family, "inter");
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        prepend(family, "jetbrains-mono");
        // `add_to_fonts` adds the icons to the proportional family only.
        family.insert(1, "phosphor".to_owned());
    }
    let mut heading = fallbacks;
    heading.insert(0, "inter-semibold".to_owned());
    fonts
        .families
        .insert(FontFamily::Name(HEADING_FAMILY.into()), heading);
    fonts
}

/// The full style of one theme.
pub(crate) fn style(theme: Theme) -> Style {
    let mut style = Style {
        visuals: visuals(theme),
        ..Style::default()
    };
    let heading = FontFamily::Name(HEADING_FAMILY.into());
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Heading, FontId::new(18.0, heading)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();

    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(space::M, space::S + space::XS);
    spacing.button_padding = egui::vec2(space::M + space::XS, space::S);
    spacing.window_margin = Margin::same(space::L as i8);
    spacing.menu_margin = Margin::same(space::S as i8);
    spacing.indent = space::XL + space::S;
    spacing.interact_size.y = 22.0;
    spacing.icon_spacing = space::S + space::XS;
    style
}

/// The colours, strokes and radii of one theme.
pub(crate) fn visuals(theme: Theme) -> Visuals {
    let t = Tokens::of(theme);
    let mut visuals = match theme {
        Theme::Dark => Visuals::dark(),
        Theme::Light => Visuals::light(),
    };
    visuals.override_text_color = None;
    visuals.hyperlink_color = t.link;
    visuals.faint_bg_color = t.panel.lerp_to_gamma(t.raised, 0.35);
    visuals.extreme_bg_color = t.bg;
    visuals.code_bg_color = t.raised;
    visuals.warn_fg_color = t.warn;
    visuals.error_fg_color = t.error;
    visuals.panel_fill = t.panel;
    visuals.window_fill = t.surface;
    visuals.window_stroke = Stroke::new(1.0_f32, t.border);
    visuals.window_corner_radius = CornerRadius::same(radius::WINDOW);
    visuals.menu_corner_radius = CornerRadius::same(radius::MENU);
    let shadow_alpha = if theme == Theme::Dark { 110 } else { 40 };
    visuals.window_shadow = Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 3],
        blur: 10,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    visuals.selection.bg_fill = t.accent.gamma_multiply(0.45);
    visuals.selection.stroke = Stroke::new(1.0_f32, t.accent);
    visuals.text_cursor.stroke = Stroke::new(2.0_f32, t.accent);

    let radius = CornerRadius::same(radius::WIDGET);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = t.panel;
    // egui draws weak text, and fades disabled widgets, halfway from the text
    // colour to this one. Pick it so that halfway is exactly `text_weak`.
    widgets.noninteractive.weak_bg_fill = fade_target(t.text, t.text_weak);
    widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text);
    widgets.noninteractive.corner_radius = radius;

    widgets.inactive.bg_fill = t.raised;
    widgets.inactive.weak_bg_fill = t.raised;
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text);
    widgets.inactive.corner_radius = radius;

    widgets.hovered.bg_fill = t.hover;
    widgets.hovered.weak_bg_fill = t.hover;
    widgets.hovered.bg_stroke = Stroke::new(1.0_f32, t.accent.gamma_multiply(0.7));
    widgets.hovered.fg_stroke = Stroke::new(1.5_f32, t.text);
    widgets.hovered.corner_radius = radius;

    widgets.active.bg_fill = t.pressed;
    widgets.active.weak_bg_fill = t.pressed;
    widgets.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    widgets.active.fg_stroke = Stroke::new(2.0_f32, t.text);
    widgets.active.corner_radius = radius;

    widgets.open.bg_fill = t.hover;
    widgets.open.weak_bg_fill = t.hover;
    widgets.open.bg_stroke = Stroke::new(1.0_f32, t.border);
    widgets.open.fg_stroke = Stroke::new(1.0_f32, t.text);
    widgets.open.corner_radius = radius;
    visuals
}

/// The colour `target` with `text / 2 + target / 2 == weak` per channel (as
/// egui's `tint_color_towards` computes it for opaque colours).
fn fade_target(text: Color32, weak: Color32) -> Color32 {
    let channel = |text: u8, weak: u8| {
        let target = (i32::from(weak) - i32::from(text / 2)) * 2;
        target.clamp(0, 255) as u8
    };
    Color32::from_rgb(
        channel(text.r(), weak.r()),
        channel(text.g(), weak.g()),
        channel(text.b(), weak.b()),
    )
}

/// View > Theme: radio items for each choice. Returns the new choice when it
/// changed.
pub(crate) fn menu(ui: &mut egui::Ui, current: ThemeChoice) -> Option<ThemeChoice> {
    let mut changed = None;
    for choice in ThemeChoice::ALL {
        if ui.radio(current == choice, choice.label()).clicked() && current != choice {
            changed = Some(choice);
        }
    }
    changed
}

/// The tokens of the theme `ui` is drawn in.
pub(crate) fn tokens(ui: &egui::Ui) -> &'static Tokens {
    Tokens::of(if ui.visuals().dark_mode {
        Theme::Dark
    } else {
        Theme::Light
    })
}
