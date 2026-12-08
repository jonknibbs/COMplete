//! Screen layout: the scaling choice and where the screen goes in its space.

use super::*;

/// How the screen fills the space it has (Video > Scaling).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScreenScaling {
    /// As large as fits, keeping the aspect ratio.
    Fit,
    /// The largest whole multiple of 200x160 device pixels that fits, so
    /// every console pixel is the same size.
    Integer,
    /// All the space, ignoring the aspect ratio.
    Stretch,
}

impl ScreenScaling {
    pub(crate) const ALL: [Self; 3] = [Self::Fit, Self::Integer, Self::Stretch];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::Integer => "integer",
            Self::Stretch => "stretch",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scaling| scaling.id().eq_ignore_ascii_case(id))
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Integer => "Integer",
            Self::Stretch => "Stretch",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Fit => "As large as fits, keeping the screen's shape",
            Self::Integer => "Whole multiples only: every pixel the same size, maybe with a border",
            Self::Stretch => "Fill the space, ignoring the screen's shape",
        }
    }
}

/// Whole device pixels per console pixel for a screen drawn in `rect`, at
/// least 1. Allows for the rounding in `rect`'s stored corners, which at
/// fractional display scales can leave an exact 3x a hair under 3.
pub(crate) fn whole_device_scale(rect: egui::Rect, pixels_per_point: f32) -> usize {
    let native = Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    let scale = (rect.size() * pixels_per_point / native).min_elem();
    ((scale + 1e-3).floor() as usize).max(1)
}

/// Where the screen goes in `area`: scaled by `scaling`, never smaller than
/// 1:1, centred (top-left aligned on an axis where it does not fit), and on
/// whole device pixels.
pub(crate) fn screen_rect_in(
    area: egui::Rect,
    scaling: ScreenScaling,
    pixels_per_point: f32,
) -> egui::Rect {
    let native = Vec2::new(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32);
    let ratio = area.size() / native;
    let size = match scaling {
        ScreenScaling::Fit => native * ratio.min_elem().max(1.0),
        ScreenScaling::Integer => {
            // Whole device pixels per console pixel.
            // At least 1:1 in points, as the other modes are.
            let factor = (ratio.min_elem() * pixels_per_point)
                .floor()
                .max(pixels_per_point.ceil());
            native * factor / pixels_per_point
        }
        ScreenScaling::Stretch => area.size().max(native),
    };
    let min = area.min + ((area.size() - size) / 2.0).max(Vec2::ZERO);
    let snap = |value: f32| (value * pixels_per_point).round() / pixels_per_point;
    egui::Rect::from_min_size(egui::pos2(snap(min.x), snap(min.y)), size)
}
