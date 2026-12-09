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

/// How a game screen is placed and painted: the main screen's settings,
/// shared by the second console's screen in local link play.
pub(crate) struct ScreenStyle {
    pub(crate) scaling: ScreenScaling,
    pub(crate) device_frame: bool,
    /// The pixel grid's colour, when the grid is shown.
    pub(crate) grid: Option<egui::Color32>,
    pub(crate) pixels_per_point: f32,
}

impl ScreenStyle {
    /// Where a screen goes in `area`, and whether the device frame fits
    /// around it (where it does not, the screen is shown without it).
    pub(crate) fn place(&self, area: egui::Rect) -> (egui::Rect, bool) {
        let framed = self
            .device_frame
            .then(|| crate::screen_frame::framed_screen_rect(area, self.scaling, self.pixels_per_point))
            .flatten();
        let rect = framed
            .unwrap_or_else(|| screen_rect_in(area, self.scaling, self.pixels_per_point));
        (rect, framed.is_some())
    }

    /// Paints the device frame (if `framed`), the picture and the pixel
    /// grid; returns the rect the screen took.
    pub(crate) fn paint(
        &self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        framed: bool,
        texture: egui::TextureId,
    ) -> egui::Rect {
        if framed {
            crate::screen_frame::paint_device_frame(ui.painter(), rect);
        }
        let response = ui.allocate_rect(rect, egui::Sense::hover());
        egui::Image::new((texture, rect.size())).paint_at(ui, rect);
        if let Some(unlit) = self.grid {
            crate::presentation::paint_pixel_grid(ui.painter(), rect, self.pixels_per_point, unlit);
        }
        response.rect
    }
}
