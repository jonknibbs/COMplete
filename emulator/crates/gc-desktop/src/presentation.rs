//! The output stage between the emulated framebuffer and the screen texture:
//! picture adjustment (brightness, contrast, gamma) and smoothing filters.
//! It only changes what the window shows; screenshots, recordings and
//! thumbnails read the framebuffer and stay exact.

use eframe::egui::{Color32, ColorImage, TextureOptions};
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

/// Turns framebuffers into screen images, keeping the lookup table and the
/// last input between frames.
#[derive(Default)]
pub(crate) struct Presenter {
    table: Option<(PictureAdjust, [u8; 256])>,
    pixels: Vec<Color32>,
    /// What the last image was made from, so an unchanged screen is not
    /// rebuilt and uploaded again on every repaint.
    last: Option<(Vec<u8>, ScreenFilter, PictureAdjust, usize)>,
}

impl Presenter {
    /// Like [`Self::present`], but `None` when the framebuffer and settings
    /// are the same as for the last image this returned.
    pub(crate) fn update(
        &mut self,
        rgba: &[u8],
        filter: ScreenFilter,
        adjust: PictureAdjust,
        scale: usize,
    ) -> Option<(ColorImage, TextureOptions)> {
        let scale = scale.clamp(1, MAX_PRESCALE);
        if let Some((last, last_filter, last_adjust, last_scale)) = &mut self.last {
            if (*last_filter, *last_adjust, *last_scale) == (filter, adjust, scale)
                && last.as_slice() == rgba
            {
                return None;
            }
            last.clear();
            last.extend_from_slice(rgba);
            (*last_filter, *last_adjust, *last_scale) = (filter, adjust, scale);
        } else {
            self.last = Some((rgba.to_vec(), filter, adjust, scale));
        }
        Some(self.present(rgba, filter, adjust, scale))
    }

    /// Forgets the last input, so the next [`Self::update`] builds an image.
    pub(crate) fn invalidate(&mut self) {
        self.last = None;
    }

    /// The image to upload for `rgba` (a 200x160 RGBA framebuffer) and how
    /// to sample it. `scale` is the whole number of device pixels each
    /// console pixel covers on screen (at least 1); filters that prescale
    /// use it to pick their size.
    pub(crate) fn present(
        &mut self,
        rgba: &[u8],
        filter: ScreenFilter,
        adjust: PictureAdjust,
        scale: usize,
    ) -> (ColorImage, TextureOptions) {
        debug_assert_eq!(rgba.len(), SCREEN_WIDTH * SCREEN_HEIGHT * 4);
        self.adjust(rgba, adjust);
        let (width, height, pixels) = match filter {
            ScreenFilter::Pixels | ScreenFilter::Soft => (
                SCREEN_WIDTH,
                SCREEN_HEIGHT,
                std::mem::take(&mut self.pixels),
            ),
            ScreenFilter::SharpBilinear => {
                let factor = scale.clamp(1, MAX_PRESCALE);
                let mut out = Vec::new();
                nearest(&self.pixels, SCREEN_WIDTH, SCREEN_HEIGHT, factor, &mut out);
                (SCREEN_WIDTH * factor, SCREEN_HEIGHT * factor, out)
            }
            // Below 2x a doubled image would only be shrunk and blurred again.
            ScreenFilter::SmoothEdges if scale < 2 => (
                SCREEN_WIDTH,
                SCREEN_HEIGHT,
                std::mem::take(&mut self.pixels),
            ),
            ScreenFilter::SmoothEdges => {
                let mut once = Vec::new();
                scale2x(&self.pixels, SCREEN_WIDTH, SCREEN_HEIGHT, &mut once);
                if scale >= 3 {
                    let mut twice = Vec::new();
                    scale2x(&once, SCREEN_WIDTH * 2, SCREEN_HEIGHT * 2, &mut twice);
                    (SCREEN_WIDTH * 4, SCREEN_HEIGHT * 4, twice)
                } else {
                    (SCREEN_WIDTH * 2, SCREEN_HEIGHT * 2, once)
                }
            }
        };
        let options = match filter {
            ScreenFilter::Pixels => TextureOptions::NEAREST,
            _ => TextureOptions::LINEAR,
        };
        let image = ColorImage {
            size: [width, height],
            pixels,
        };
        (image, options)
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
            let (image, options) = presenter.present(&rgba, filter, neutral, scale);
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
        assert!(presenter.update(&rgba, filter, neutral, 3).is_some());
        assert!(presenter.update(&rgba, filter, neutral, 3).is_none());
        // Any change of input, filter, adjustment or scale makes a new image.
        assert!(presenter.update(&rgba, filter, neutral, 4).is_some());
        assert!(
            presenter
                .update(&rgba, ScreenFilter::Soft, neutral, 4)
                .is_some()
        );
        let darker = PictureAdjust {
            brightness: -5,
            ..neutral
        };
        assert!(
            presenter
                .update(&rgba, ScreenFilter::Soft, darker, 4)
                .is_some()
        );
        rgba[0] ^= 1;
        assert!(
            presenter
                .update(&rgba, ScreenFilter::Soft, darker, 4)
                .is_some()
        );
        assert!(
            presenter
                .update(&rgba, ScreenFilter::Soft, darker, 4)
                .is_none()
        );
        presenter.invalidate();
        assert!(
            presenter
                .update(&rgba, ScreenFilter::Soft, darker, 4)
                .is_some()
        );
    }

    #[test]
    fn sharp_bilinear_repeats_each_pixel() {
        let rgba = frame(|x, y| [x as u8, y as u8, 0]);
        let (image, _) = Presenter::default().present(
            &rgba,
            ScreenFilter::SharpBilinear,
            PictureAdjust::NEUTRAL,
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
            let (image, _) = presenter.present(&rgba, filter, adjust, 2);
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
            for (column, filter) in [ScreenFilter::Pixels, ScreenFilter::SmoothEdges]
                .into_iter()
                .enumerate()
            {
                let (image, _) = Presenter::default().present(
                    &picture.rgba,
                    if filter == ScreenFilter::Pixels {
                        ScreenFilter::SharpBilinear
                    } else {
                        filter
                    },
                    PictureAdjust::NEUTRAL,
                    4,
                );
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
