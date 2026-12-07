//! The output stage between the emulated framebuffer and the screen texture:
//! picture adjustment (brightness, contrast, gamma) and smoothing filters.
//! It only changes what the window shows; screenshots, recordings and
//! thumbnails read the framebuffer and stay exact.

use eframe::egui::{self, Color32, ColorImage, TextureOptions};
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// The largest whole-number prescale "Sharp bilinear" uses (a 1600x1280
/// texture), enough for a 4K display.
pub(crate) const MAX_PRESCALE: usize = 8;

/// Video > Filter: how console pixels are scaled up to the window.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ScreenFilter {
    /// Nearest neighbour: square pixels, uneven at fractional scales.
    #[default]
    Pixels,
    /// Whole-number nearest prescale, then bilinear for the remainder:
    /// square pixels with soft seams only where a fractional step falls.
    SharpBilinear,
    /// Plain bilinear: soft, like a scaled LCD photo.
    Soft,
    /// Scale2x edge smoothing (twice at 3x or more), then bilinear: rounds
    /// diagonal edges of sprites and text.
    SmoothEdges,
}

impl ScreenFilter {
    pub(crate) const ALL: [Self; 4] = [
        Self::Pixels,
        Self::SharpBilinear,
        Self::Soft,
        Self::SmoothEdges,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Pixels => "pixels",
            Self::SharpBilinear => "sharp-bilinear",
            Self::Soft => "soft",
            Self::SmoothEdges => "smooth-edges",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|filter| filter.id() == id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::SharpBilinear => "Sharp bilinear",
            Self::Soft => "Soft",
            Self::SmoothEdges => "Smooth edges",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Pixels => "Square pixels; at in-between sizes some rows are a pixel thicker",
            Self::SharpBilinear => {
                "Square pixels of even size at any scale, with soft seams where needed"
            }
            Self::Soft => "Blend neighbouring pixels: smooth, but blurry",
            Self::SmoothEdges => "Round off the steps in diagonal edges (Scale2x), then blend",
        }
    }
}

/// Video > Picture: brightness, contrast and gamma, applied after the
/// palette or colour pack. Stored as whole numbers so settings files round
/// trip exactly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PictureAdjust {
    /// Added to every channel, in percent of full scale (-50 to 50).
    pub brightness: i8,
    /// Spread around mid grey, in percent (50 to 150).
    pub contrast: u8,
    /// Midtone gamma in hundredths (50 to 200); above 100 lightens midtones.
    pub gamma: u8,
}

impl Default for PictureAdjust {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

impl PictureAdjust {
    pub(crate) const NEUTRAL: Self = Self {
        brightness: 0,
        contrast: 100,
        gamma: 100,
    };
    pub(crate) const BRIGHTNESS: std::ops::RangeInclusive<i8> = -50..=50;
    pub(crate) const CONTRAST: std::ops::RangeInclusive<u8> = 50..=150;
    pub(crate) const GAMMA: std::ops::RangeInclusive<u8> = 50..=200;

    pub(crate) fn is_neutral(self) -> bool {
        self == Self::NEUTRAL
    }

    /// The channel lookup table: gamma, then contrast around mid grey, then
    /// brightness, clamped to 0-255.
    pub(crate) fn table(self) -> [u8; 256] {
        let gamma = f32::from(self.gamma) / 100.0;
        let contrast = f32::from(self.contrast) / 100.0;
        let brightness = f32::from(self.brightness) / 100.0;
        std::array::from_fn(|value| {
            let linear = value as f32 / 255.0;
            let adjusted = (linear.powf(1.0 / gamma) - 0.5) * contrast + 0.5 + brightness;
            (adjusted.clamp(0.0, 1.0) * 255.0).round() as u8
        })
    }
}

/// Video > LCD effects > Ghosting: how slowly the shown pixels follow the
/// game, like the real panel's slow liquid crystal.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Ghosting {
    #[default]
    Off,
    /// Half the real panel's response times.
    Subtle,
    /// Time constants fitted to real-hardware footage (see
    /// `docs/hardware-reference-videos.md`, "LCD response and ghosting").
    Hardware,
}

impl Ghosting {
    pub(crate) const ALL: [Self; 3] = [Self::Off, Self::Subtle, Self::Hardware];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Subtle => "subtle",
            Self::Hardware => "hardware",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|ghosting| ghosting.id() == id)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => "No ghosting",
            Self::Subtle => "Subtle ghosting",
            Self::Hardware => "Ghosting like the real LCD",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Off => "Every frame is shown exactly",
            Self::Subtle => "Moving things leave a faint trail",
            Self::Hardware => {
                "Pixels lighten in about 70 ms and darken in about 200 ms, as measured \
                 on a real Game.com"
            }
        }
    }

    /// Time constants in seconds for a pixel getting lighter and darker.
    /// Hardware values come from fitting a per-pixel exponential response to
    /// the boot logo -> white -> menu change in `boot_up.mp4`.
    fn time_constants(self) -> Option<(f32, f32)> {
        match self {
            Self::Off => None,
            Self::Subtle => Some((0.035, 0.100)),
            Self::Hardware => Some((0.070, 0.200)),
        }
    }
}

/// How much a grid line moves a pixel toward the unlit panel colour.
const GRID_STRENGTH: f32 = 0.2;
/// The smallest whole scale with room for a grid line between pixels.
pub(crate) const GRID_MIN_SCALE: usize = 3;

/// Everything that decides how a frame is shown.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Look {
    pub filter: ScreenFilter,
    pub adjust: PictureAdjust,
    pub ghosting: Ghosting,
}

impl Look {
    #[cfg(test)]
    pub(crate) fn new(filter: ScreenFilter, adjust: PictureAdjust) -> Self {
        Self {
            filter,
            adjust,
            ..Self::default()
        }
    }
}

/// Turns framebuffers into screen images, keeping the lookup table, the
/// ghosting state and the last input between frames.
#[derive(Default)]
pub(crate) struct Presenter {
    table: Option<(PictureAdjust, [u8; 256])>,
    pixels: Vec<Color32>,
    ghost: Ghost,
    /// What the last image was made from, so an unchanged screen is not
    /// rebuilt and uploaded again on every repaint.
    last: Option<(Vec<u8>, Look, usize)>,
    /// When the last image was made, in seconds, for ghosting.
    last_time: Option<f64>,
}

impl Presenter {
    /// Like [`Self::present`], but `None` when the framebuffer and settings
    /// are the same as for the last image and nothing is still fading.
    /// `now` is the time in seconds; ghosting advances by the time since the
    /// last call.
    pub(crate) fn update(
        &mut self,
        rgba: &[u8],
        look: Look,
        scale: usize,
        now: f64,
    ) -> Option<(ColorImage, TextureOptions)> {
        let scale = scale.clamp(1, MAX_PRESCALE);
        let fading = look.ghosting != Ghosting::Off && !self.ghost.settled;
        if let Some((last, last_look, last_scale)) = &mut self.last {
            if !fading && (*last_look, *last_scale) == (look, scale) && last.as_slice() == rgba {
                self.last_time = Some(now);
                return None;
            }
            last.clear();
            last.extend_from_slice(rgba);
            (*last_look, *last_scale) = (look, scale);
        } else {
            self.last = Some((rgba.to_vec(), look, scale));
        }
        let elapsed = self
            .last_time
            .map_or(f32::INFINITY, |then| (now - then).max(0.0) as f32);
        self.last_time = Some(now);
        Some(self.render(rgba, look, scale, elapsed))
    }

    /// Whether ghosting is still moving pixels toward the current frame, so
    /// the screen needs repainting even when the game is paused.
    pub(crate) fn settling(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|(_, look, _)| look.ghosting != Ghosting::Off)
            && !self.ghost.settled
    }

    /// Forgets the last input and any ghosting, so the next
    /// [`Self::update`] builds an image of the frame as it is.
    pub(crate) fn invalidate(&mut self) {
        self.last = None;
        self.last_time = None;
    }

    /// The image to upload for `rgba` (a 200x160 RGBA framebuffer) and how
    /// to sample it, with any ghosting settled. `scale` is the whole number
    /// of device pixels each console pixel covers on screen (at least 1);
    /// filters that prescale use it to pick their size.
    #[cfg(test)]
    pub(crate) fn present(
        &mut self,
        rgba: &[u8],
        look: Look,
        scale: usize,
    ) -> (ColorImage, TextureOptions) {
        self.render(rgba, look, scale, f32::INFINITY)
    }

    fn render(
        &mut self,
        rgba: &[u8],
        look: Look,
        scale: usize,
        elapsed: f32,
    ) -> (ColorImage, TextureOptions) {
        debug_assert_eq!(rgba.len(), SCREEN_WIDTH * SCREEN_HEIGHT * 4);
        let scale = scale.clamp(1, MAX_PRESCALE);
        self.adjust(rgba, look.adjust);
        match look.ghosting.time_constants() {
            Some(constants) => self.ghost.step(&mut self.pixels, elapsed, constants),
            None => self.ghost.clear(),
        }
        let (factor, pixels) = match look.filter {
            ScreenFilter::SharpBilinear => (scale, self.prescaled(scale)),
            ScreenFilter::Pixels | ScreenFilter::Soft => (1, std::mem::take(&mut self.pixels)),
            // Below 2x a doubled image would only be shrunk and blurred again.
            ScreenFilter::SmoothEdges if scale < 2 => (1, std::mem::take(&mut self.pixels)),
            ScreenFilter::SmoothEdges => {
                let mut once = Vec::new();
                scale2x(&self.pixels, SCREEN_WIDTH, SCREEN_HEIGHT, &mut once);
                if scale >= 3 {
                    let mut twice = Vec::new();
                    scale2x(&once, SCREEN_WIDTH * 2, SCREEN_HEIGHT * 2, &mut twice);
                    (4, twice)
                } else {
                    (2, once)
                }
            }
        };
        let size = [SCREEN_WIDTH * factor, SCREEN_HEIGHT * factor];
        let options = match look.filter {
            ScreenFilter::Pixels => TextureOptions::NEAREST,
            _ => TextureOptions::LINEAR,
        };
        (ColorImage { size, pixels }, options)
    }

    fn prescaled(&self, factor: usize) -> Vec<Color32> {
        let mut out = Vec::new();
        nearest(&self.pixels, SCREEN_WIDTH, SCREEN_HEIGHT, factor, &mut out);
        out
    }

    /// Fills `self.pixels` with `rgba` through the adjustment table.
    fn adjust(&mut self, rgba: &[u8], adjust: PictureAdjust) {
        self.pixels.clear();
        if adjust.is_neutral() {
            self.pixels.extend(
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| Color32::from_rgb(p[0], p[1], p[2])),
            );
            return;
        }
        let table = match &self.table {
            Some((cached, table)) if *cached == adjust => table,
            _ => &self.table.insert((adjust, adjust.table())).1,
        };
        self.pixels.extend(rgba.as_chunks::<4>().0.iter().map(|p| {
            Color32::from_rgb(
                table[usize::from(p[0])],
                table[usize::from(p[1])],
                table[usize::from(p[2])],
            )
        }));
    }
}

/// The LCD's slow response: each shown pixel moves exponentially toward the
/// game's pixel, faster when getting lighter than when getting darker.
#[derive(Default)]
struct Ghost {
    shown: Vec<[f32; 3]>,
    /// Every shown pixel has reached the game's.
    settled: bool,
}

impl Ghost {
    fn clear(&mut self) {
        self.shown.clear();
        self.settled = true;
    }

    /// Moves the shown pixels `elapsed` seconds toward `pixels`, then
    /// writes them back into `pixels`. An infinite `elapsed`, or a first
    /// frame, shows `pixels` as they are.
    fn step(&mut self, pixels: &mut [Color32], elapsed: f32, (lighten, darken): (f32, f32)) {
        let target = |pixel: Color32| [pixel.r(), pixel.g(), pixel.b()].map(f32::from);
        if self.shown.len() != pixels.len() || !elapsed.is_finite() {
            self.shown.clear();
            self.shown.extend(pixels.iter().map(|&pixel| target(pixel)));
            self.settled = true;
            return;
        }
        let lighten = 1.0 - (-elapsed / lighten).exp();
        let darken = 1.0 - (-elapsed / darken).exp();
        let luma = |[r, g, b]: [f32; 3]| 0.299 * r + 0.587 * g + 0.114 * b;
        let mut settled = true;
        for (shown, pixel) in self.shown.iter_mut().zip(pixels.iter_mut()) {
            let goal = target(*pixel);
            if *shown == goal {
                continue;
            }
            let rate = if luma(goal) > luma(*shown) {
                lighten
            } else {
                darken
            };
            let mut close = true;
            for (value, goal) in shown.iter_mut().zip(goal) {
                *value += (goal - *value) * rate;
                close &= (goal - *value).abs() < 0.5;
            }
            if close {
                *shown = goal;
            } else {
                settled = false;
                *pixel = Color32::from_rgb(
                    shown[0].round() as u8,
                    shown[1].round() as u8,
                    shown[2].round() as u8,
                );
            }
        }
        self.settled = settled;
    }
}

/// The unlit panel's colour: the lightest of the palette's shades, through
/// the picture adjustment. Colour packs and BIOS colour keep the palette's
/// panel, as the glass does.
pub(crate) fn unlit_colour(pens: &[[u8; 3]], adjust: PictureAdjust) -> Color32 {
    let luma =
        |[r, g, b]: &[u8; 3]| 299 * u32::from(*r) + 587 * u32::from(*g) + 114 * u32::from(*b);
    let [r, g, b] = pens
        .iter()
        .max_by_key(|pen| luma(pen))
        .copied()
        .unwrap_or([255; 3]);
    let table = adjust.table();
    Color32::from_rgb(
        table[usize::from(r)],
        table[usize::from(g)],
        table[usize::from(b)],
    )
}

/// Video > LCD effects > Pixel grid: thin lines between the console's
/// pixels on the screen in `rect`, one device pixel wide and on whole device
/// pixels, where the unlit panel shows through. Drawn over the picture, so
/// it follows the pixel edges at any size and with any filter; nothing below
/// 3 device pixels per console pixel.
pub(crate) fn paint_pixel_grid(
    painter: &egui::Painter,
    rect: egui::Rect,
    pixels_per_point: f32,
    unlit: Color32,
) {
    let device = rect.size() * pixels_per_point;
    if (device.x / SCREEN_WIDTH as f32).min(device.y / SCREEN_HEIGHT as f32) < GRID_MIN_SCALE as f32
    {
        return;
    }
    let colour = Color32::from_rgba_unmultiplied(
        unlit.r(),
        unlit.g(),
        unlit.b(),
        (GRID_STRENGTH * 255.0).round() as u8,
    );
    // The last device pixel before each pixel edge, like the gap after
    // each LCD cell.
    let line = |start: f32, length: f32, count: usize, index: usize| {
        let edge = ((start + length * index as f32 / count as f32) * pixels_per_point).round();
        ((edge - 1.0) / pixels_per_point, edge / pixels_per_point)
    };
    for column in 1..=SCREEN_WIDTH {
        let (left, right) = line(rect.min.x, rect.width(), SCREEN_WIDTH, column);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(left..=right, rect.y_range()),
            0.0,
            colour,
        );
    }
    for row in 1..=SCREEN_HEIGHT {
        let (top, bottom) = line(rect.min.y, rect.height(), SCREEN_HEIGHT, row);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(rect.x_range(), top..=bottom),
            0.0,
            colour,
        );
    }
}

/// Whole-number nearest-neighbour upscale of `src` into `out`.
fn nearest(src: &[Color32], width: usize, height: usize, factor: usize, out: &mut Vec<Color32>) {
    out.clear();
    out.reserve(width * height * factor * factor);
    for row in src.chunks_exact(width).take(height) {
        let start = out.len();
        for &pixel in row {
            out.extend(std::iter::repeat_n(pixel, factor));
        }
        let line = start..out.len();
        for _ in 1..factor {
            out.extend_from_within(line.clone());
        }
    }
}

/// Scale2x (AdvMAME2x): doubles `src`, taking a corner from a neighbour
/// where two neighbours agree, so diagonal steps become smoother lines.
/// Edges repeat the border pixel.
fn scale2x(src: &[Color32], width: usize, height: usize, out: &mut Vec<Color32>) {
    out.clear();
    out.resize(width * height * 4, Color32::BLACK);
    let out_width = width * 2;
    for y in 0..height {
        for x in 0..width {
            let at = |x: usize, y: usize| src[y * width + x];
            let p = at(x, y);
            let up = at(x, y.saturating_sub(1));
            let down = at(x, (y + 1).min(height - 1));
            let left = at(x.saturating_sub(1), y);
            let right = at((x + 1).min(width - 1), y);
            let (mut e0, mut e1, mut e2, mut e3) = (p, p, p, p);
            if up != down && left != right {
                if left == up {
                    e0 = up;
                }
                if up == right {
                    e1 = right;
                }
                if left == down {
                    e2 = left;
                }
                if down == right {
                    e3 = right;
                }
            }
            let top = (y * 2) * out_width + x * 2;
            out[top] = e0;
            out[top + 1] = e1;
            out[top + out_width] = e2;
            out[top + out_width + 1] = e3;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(fill: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT * 4);
        for y in 0..SCREEN_HEIGHT {
            for x in 0..SCREEN_WIDTH {
                let [r, g, b] = fill(x, y);
                rgba.extend([r, g, b, 255]);
            }
        }
        rgba
    }

    #[test]
    fn neutral_table_is_the_identity() {
        let table = PictureAdjust::NEUTRAL.table();
        assert!(table.iter().enumerate().all(|(i, &v)| usize::from(v) == i));
    }

    #[test]
    fn adjustments_move_the_tones_the_right_way() {
        let mid = |adjust: PictureAdjust| adjust.table()[128];
        let brighter = PictureAdjust {
            brightness: 20,
            ..PictureAdjust::NEUTRAL
        };
        let lighter_midtones = PictureAdjust {
            gamma: 150,
            ..PictureAdjust::NEUTRAL
        };
        assert!(mid(brighter) > 128);
        assert!(mid(lighter_midtones) > 128);
        // Gamma keeps black and white where they are.
        assert_eq!(lighter_midtones.table()[0], 0);
        assert_eq!(lighter_midtones.table()[255], 255);

        let contrast = PictureAdjust {
            contrast: 150,
            ..PictureAdjust::NEUTRAL
        }
        .table();
        assert!(contrast[64] < 64 && contrast[192] > 192);
        assert_eq!((contrast[0], contrast[255]), (0, 255), "clamped");

        for adjust in [brighter, lighter_midtones] {
            let table = adjust.table();
            assert!(table.windows(2).all(|w| w[0] <= w[1]), "monotonic");
        }
    }

    #[test]
    fn filters_choose_size_and_sampling() {
        let rgba = frame(|x, y| [x as u8, y as u8, 7]);
        let mut presenter = Presenter::default();
        let neutral = PictureAdjust::NEUTRAL;
        let cases = [
            (ScreenFilter::Pixels, 3, 1, TextureOptions::NEAREST),
            (ScreenFilter::Soft, 3, 1, TextureOptions::LINEAR),
            (ScreenFilter::SharpBilinear, 3, 3, TextureOptions::LINEAR),
            (
                ScreenFilter::SharpBilinear,
                99,
                MAX_PRESCALE,
                TextureOptions::LINEAR,
            ),
            (ScreenFilter::SmoothEdges, 1, 1, TextureOptions::LINEAR),
            (ScreenFilter::SmoothEdges, 2, 2, TextureOptions::LINEAR),
            (ScreenFilter::SmoothEdges, 3, 4, TextureOptions::LINEAR),
        ];
        for (filter, scale, factor, sampling) in cases {
            let (image, options) = presenter.present(&rgba, Look::new(filter, neutral), scale);
            assert_eq!(
                image.size,
                [SCREEN_WIDTH * factor, SCREEN_HEIGHT * factor],
                "{filter:?} at {scale}x"
            );
            assert_eq!(options, sampling, "{filter:?}");
            // The top-left console pixel fills the top-left block.
            assert_eq!(image.pixels[0], Color32::from_rgb(0, 0, 7));
            let last = image.pixels[image.pixels.len() - 1];
            assert_eq!(
                last,
                Color32::from_rgb((SCREEN_WIDTH - 1) as u8, (SCREEN_HEIGHT - 1) as u8, 7),
                "{filter:?}"
            );
        }
    }

    #[test]
    fn update_skips_an_unchanged_screen() {
        let mut rgba = frame(|x, y| [x as u8, y as u8, 0]);
        let mut presenter = Presenter::default();
        let neutral = PictureAdjust::NEUTRAL;
        let filter = ScreenFilter::SharpBilinear;
        assert!(
            presenter
                .update(&rgba, Look::new(filter, neutral), 3, 0.0)
                .is_some()
        );
        assert!(
            presenter
                .update(&rgba, Look::new(filter, neutral), 3, 0.0)
                .is_none()
        );
        // Any change of input, filter, adjustment or scale makes a new image.
        assert!(
            presenter
                .update(&rgba, Look::new(filter, neutral), 4, 0.0)
                .is_some()
        );
        assert!(
            presenter
                .update(&rgba, Look::new(ScreenFilter::Soft, neutral), 4, 0.0)
                .is_some()
        );
        let darker = PictureAdjust {
            brightness: -5,
            ..neutral
        };
        assert!(
            presenter
                .update(&rgba, Look::new(ScreenFilter::Soft, darker), 4, 0.0)
                .is_some()
        );
        rgba[0] ^= 1;
        assert!(
            presenter
                .update(&rgba, Look::new(ScreenFilter::Soft, darker), 4, 0.0)
                .is_some()
        );
        assert!(
            presenter
                .update(&rgba, Look::new(ScreenFilter::Soft, darker), 4, 0.0)
                .is_none()
        );
        presenter.invalidate();
        assert!(
            presenter
                .update(&rgba, Look::new(ScreenFilter::Soft, darker), 4, 0.0)
                .is_some()
        );
    }

    fn ghosting(ghosting: Ghosting) -> Look {
        Look {
            ghosting,
            ..Look::default()
        }
    }

    #[test]
    fn ghosting_follows_the_measured_panel_response() {
        let white = frame(|_, _| [255, 255, 255]);
        let black = frame(|_, _| [0, 0, 0]);
        let look = ghosting(Ghosting::Hardware);
        let mut presenter = Presenter::default();
        let shown = |image: &ColorImage| image.pixels[0].r();
        // The first frame is shown as it is.
        let (image, _) = presenter.update(&white, look, 1, 10.0).unwrap();
        assert_eq!(shown(&image), 255);
        assert!(!presenter.settling());

        // Darkening: about 63% of the way after one 200 ms time constant.
        let (image, _) = presenter.update(&black, look, 1, 10.2).unwrap();
        assert!((90..=97).contains(&shown(&image)), "{}", shown(&image));
        assert!(presenter.settling());
        // Lightening is faster: 70 ms for the same share.
        let mut presenter = Presenter::default();
        presenter.update(&black, look, 1, 0.0);
        let (image, _) = presenter.update(&white, look, 1, 0.07).unwrap();
        assert!((158..=165).contains(&shown(&image)), "{}", shown(&image));

        // An unchanged frame keeps fading in, then settles and stops updating.
        let (image, _) = presenter.update(&white, look, 1, 0.2).unwrap();
        assert!(shown(&image) > 230);
        let (image, _) = presenter.update(&white, look, 1, 2.0).unwrap();
        assert_eq!(shown(&image), 255);
        assert!(!presenter.settling());
        assert!(presenter.update(&white, look, 1, 2.1).is_none());

        // Subtle halves the time constants; Off shows frames at once.
        let mut subtle = Presenter::default();
        subtle.update(&white, ghosting(Ghosting::Subtle), 1, 0.0);
        let (image, _) = subtle
            .update(&black, ghosting(Ghosting::Subtle), 1, 0.1)
            .unwrap();
        assert!((90..=97).contains(&shown(&image)), "{}", shown(&image));
        let (image, _) = subtle
            .update(&black, ghosting(Ghosting::Off), 1, 0.11)
            .unwrap();
        assert_eq!(shown(&image), 0);
        assert!(!subtle.settling());
    }

    #[test]
    fn a_change_after_a_still_screen_still_fades() {
        let white = frame(|_, _| [255, 255, 255]);
        let black = frame(|_, _| [0, 0, 0]);
        let look = ghosting(Ghosting::Hardware);
        let mut presenter = Presenter::default();
        presenter.update(&white, look, 1, 0.0).unwrap();
        assert!(presenter.update(&white, look, 1, 5.0).is_none());
        let (image, _) = presenter.update(&black, look, 1, 5.016).unwrap();
        assert!(image.pixels[0].r() > 200, "{:?}", image.pixels[0]);
        // A long gap mid-fade (window hidden, library open) lands settled.
        let (image, _) = presenter.update(&black, look, 1, 60.0).unwrap();
        assert_eq!(image.pixels[0].r(), 0);
        assert!(!presenter.settling());
    }

    #[test]
    fn the_unlit_colour_is_the_palettes_lightest_shade() {
        let pens = [
            [0, 0, 0],
            [15, 79, 47],
            [223, 255, 143],
            [111, 143, 79],
            [143, 207, 143],
        ];
        assert_eq!(
            unlit_colour(&pens, PictureAdjust::NEUTRAL),
            Color32::from_rgb(223, 255, 143)
        );
        let darker = PictureAdjust {
            brightness: -20,
            ..PictureAdjust::NEUTRAL
        };
        assert!(unlit_colour(&pens, darker).g() < 255);
    }

    #[test]
    fn sharp_bilinear_repeats_each_pixel() {
        let rgba = frame(|x, y| [x as u8, y as u8, 0]);
        let (image, _) = Presenter::default().present(
            &rgba,
            Look::new(ScreenFilter::SharpBilinear, PictureAdjust::NEUTRAL),
            3,
        );
        let width = SCREEN_WIDTH * 3;
        let at = |x: usize, y: usize| image.pixels[y * width + x];
        assert_eq!(at(5, 7), Color32::from_rgb(1, 2, 0));
        assert_eq!(at(3 * 199 + 2, 3 * 159 + 2), Color32::from_rgb(199, 159, 0));
    }

    #[test]
    fn scale2x_rounds_a_diagonal_step() {
        // A 3x3 picture: a white diagonal on black.
        let w = Color32::WHITE;
        let b = Color32::BLACK;
        let mut out = Vec::new();
        scale2x(&[w, b, b, b, w, b, b, b, w], 3, 3, &mut out);
        let at = |x: usize, y: usize| out[y * 6 + x];
        // The black pixels beside the diagonal give it the corners that
        // touch it, so the staircase becomes a thicker, smoother line.
        assert_eq!(at(2, 1), w, "bottom-left of the pixel right of (0,0)");
        assert_eq!(at(1, 2), w, "top-right of the pixel below (0,0)");
        assert_eq!(at(3, 0), b, "the far corner stays black");
        assert_eq!(at(5, 0), b);
        // The diagonal pixels themselves stay whole.
        assert!(
            [at(2, 2), at(3, 2), at(2, 3), at(3, 3)]
                .iter()
                .all(|&p| p == w)
        );
        // Flat areas are unchanged.
        scale2x(&[b; 4], 2, 2, &mut out);
        assert!(out.iter().all(|&p| p == b));
    }

    #[test]
    fn adjustment_applies_to_every_filter() {
        let rgba = frame(|_, _| [128, 128, 128]);
        let adjust = PictureAdjust {
            brightness: 10,
            ..PictureAdjust::NEUTRAL
        };
        let expected = adjust.table()[128];
        let mut presenter = Presenter::default();
        for filter in ScreenFilter::ALL {
            let (image, _) = presenter.present(&rgba, Look::new(filter, adjust), 2);
            assert!(image.pixels.iter().all(|p| p.r() == expected), "{filter:?}");
        }
    }
}

/// Writes `target/screen-filters.png`: title-screen crops of a few carts,
/// each as plain 4x pixels beside Smooth edges at 4x, to judge the filter
/// by eye. Needs the Roms folder.
#[cfg(test)]
mod sheet {
    use super::*;
    use crate::library::thumbs::{Picture, capture_title, write_png};
    use gc_core::{Bios, Cart};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    #[test]
    #[ignore = "needs the Roms folder; writes target/screen-filters.png"]
    fn screen_filter_sheet() {
        let dir = gc_core::bios::default_rom_dir().expect("Roms folder");
        let (internal, external) = Bios::find_paths_in_dir(&dir).unwrap();
        let bios = Bios::load(&internal, &external).unwrap();
        // Crops of 64x48 console pixels, shown at 4x: 256x192 each.
        const CROP: [usize; 2] = [64, 48];
        let carts = [
            ("Sonic Jam (1998) (71-734).tgc", [60, 40]),
            ("Lights Out (1997) (71-735).tgc", [60, 50]),
            ("Batman and Robin (1997) (71-709).tgc", [60, 50]),
        ];
        let (tile_w, tile_h) = (CROP[0] * 4, CROP[1] * 4);
        let (width, height) = (tile_w * 2 + 8, (tile_h + 8) * carts.len());
        let mut sheet = vec![255u8; width * height * 4];
        for (row, (name, [cx, cy])) in carts.into_iter().enumerate() {
            let cart = Cart::load(&dir.join(name)).unwrap();
            let picture = capture_title(&bios, cart, &AtomicBool::new(false)).expect(name);
            let looks = [
                Look::new(ScreenFilter::SharpBilinear, PictureAdjust::NEUTRAL),
                Look::new(ScreenFilter::SmoothEdges, PictureAdjust::NEUTRAL),
            ];
            for (column, look) in looks.into_iter().enumerate() {
                let (image, _) = Presenter::default().present(&picture.rgba, look, 4);
                let image_w = image.size[0];
                for y in 0..tile_h {
                    for x in 0..tile_w {
                        let p = image.pixels[(cy * 4 + y) * image_w + cx * 4 + x];
                        let at = ((row * (tile_h + 8) + y) * width + column * (tile_w + 8) + x) * 4;
                        sheet[at..at + 4].copy_from_slice(&p.to_array());
                    }
                }
            }
        }
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/screen-filters.png");
        write_png(
            &out,
            &Picture {
                width,
                height,
                rgba: sheet,
            },
        )
        .unwrap();
    }
}
