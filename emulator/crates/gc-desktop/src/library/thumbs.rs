//! Library pictures: thumbnails taken automatically from each cartridge's
//! title screen on a worker thread, and box art the user supplies, both kept
//! as PNG files in `library/` beside the settings.

use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use gc_core::presentation::FrameOwner;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, System};

use crate::session::{AutoLaunch, AutoLaunchEvent, CartridgeTap};

/// The folder beside the settings that holds the pictures.
pub(crate) const DIR_NAME: &str = "library";

/// How long after the cartridge first draws its screens are watched, and
/// how often. The title is taken to be the screen shown longest in that
/// time (a title waits for Start; logos and notices move on), so it can be
/// picked out from logos, copyright notices and fades.
pub(crate) const WATCH_FRAMES: u64 = 1800;
const SAMPLE_EVERY: u64 = 10;
/// The last frame by which the cartridge must have drawn.
const GIVE_UP_FRAME: u64 = 3600;

/// An RGBA picture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Where a cartridge's pictures live under `dir` (the `library` folder).
pub(crate) fn thumbnail_path(dir: &Path, crc: u32) -> PathBuf {
    dir.join("thumbnails").join(format!("{crc:08X}.png"))
}

pub(crate) fn cover_path(dir: &Path, crc: u32) -> PathBuf {
    dir.join("covers").join(format!("{crc:08X}.png"))
}

/// Marks a cartridge whose thumbnail could not be taken (holding why), so
/// later runs do not boot it again.
pub(crate) fn failed_path(dir: &Path, crc: u32) -> PathBuf {
    dir.join("thumbnails").join(format!("{crc:08X}.failed.txt"))
}

/// The largest picture read, on either side.
pub(crate) const MAX_PICTURE_SIDE: u32 = 4096;

/// Boots `cart` on its own machine, launches it as the desktop's Boot into
/// game does, and returns its title screen: of the screens sampled over
/// [`WATCH_FRAMES`] after the cartridge first draws, the one shown longest
/// (the latest on a tie), leaving out blank ones. `None` if the cartridge
/// never draws anything.
/// While `paused` is set, it waits between frames.
pub(crate) fn capture_title(bios: &Bios, cart: Cart, paused: &AtomicBool) -> Option<Picture> {
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    system.insert_cart(0, cart);
    system.power_on();
    let mut tap = CartridgeTap::default();
    let mut auto = Some(AutoLaunch::direct(&mut system));
    let mut drawn_at = None;
    // Each distinct screen: how often it was seen, the last time, the pixels.
    let mut seen: HashMap<u64, (u32, u64, Vec<u8>)> = HashMap::new();
    loop {
        while paused.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let frame = system.frame();
        match drawn_at {
            None if frame >= GIVE_UP_FRAME => return None,
            Some(at) if frame >= at + WATCH_FRAMES => break,
            _ => {}
        }
        tap.apply(system.input_mut());
        if let Some(auto) = &mut auto {
            auto.apply(frame, system.input_mut());
        }
        system.run_frame();
        if system.frame() == frame {
            continue;
        }
        tap.frame_completed(system.input_mut());
        if let Some(event) = auto
            .as_mut()
            .and_then(|auto| auto.frame_completed(&system, &mut tap))
        {
            match event {
                AutoLaunchEvent::Launched
                | AutoLaunchEvent::GaveUp
                | AutoLaunchEvent::LeftToBios => auto = None,
                AutoLaunchEvent::Attempt(_) => {}
            }
        }
        if drawn_at.is_none() && system.frame_owner() == FrameOwner::Cartridge {
            drawn_at = Some(system.frame());
        }
        if drawn_at.is_some() && system.frame().is_multiple_of(SAMPLE_EVERY) {
            let rgba = system.framebuffer_rgba();
            if !is_blank(&rgba) {
                let key = hash(&rgba);
                let entry = seen.entry(key).or_insert((0, 0, Vec::new()));
                entry.0 += 1;
                entry.1 = system.frame();
                if entry.2.is_empty() {
                    entry.2 = rgba;
                }
            }
        }
    }
    seen.into_values()
        .max_by_key(|(count, last, _)| (*count, *last))
        .map(|(_, _, rgba)| Picture {
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            rgba,
        })
}

fn hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Whether almost every pixel is the same colour (a blank or fading screen).
fn is_blank(rgba: &[u8]) -> bool {
    let mut counts: HashMap<[u8; 4], usize> = HashMap::new();
    for pixel in rgba.as_chunks::<4>().0 {
        *counts
            .entry([pixel[0], pixel[1], pixel[2], pixel[3]])
            .or_default() += 1;
    }
    let most = counts.values().copied().max().unwrap_or(0);
    let pixels = rgba.len() / 4;
    pixels - most < pixels / 50
}

/// Reads a PNG of any colour type as RGBA.
pub(crate) fn read_png(path: &Path) -> Result<Picture, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("{} is not a PNG image: {error}", path.display()))?;
    let (width, height) = reader.info().size();
    if width == 0 || height == 0 || width > MAX_PICTURE_SIDE || height > MAX_PICTURE_SIDE {
        return Err(format!(
            "{} is {width}x{height}; pictures up to {MAX_PICTURE_SIDE}x{MAX_PICTURE_SIDE} can be used",
            path.display()
        ));
    }
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("The image is too large")?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let (width, height) = (info.width as usize, info.height as usize);
    let pixels = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 0xFF])
            .collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 0xFF]).collect(),
        png::ColorType::Indexed => return Err("Unexpected indexed PNG output".to_owned()),
    };
    Ok(Picture {
        width,
        height,
        rgba,
    })
}

pub(crate) fn write_png(path: &Path, picture: &Picture) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, picture.width as u32, picture.height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&picture.rgba))
        .map_err(|error| format!("Could not encode {}: {error}", path.display()))?;
    crate::settings::write_atomic(path, &bytes)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))
}

/// Box art larger than this on either side is shrunk to fit when saved.
pub(crate) const MAX_COVER_SIDE: usize = 640;

/// `picture` shrunk (averaging the pixels each new one covers) to fit in
/// `max` x `max`, keeping its shape; unchanged if it already fits.
pub(crate) fn fit_within(picture: Picture, max: usize) -> Picture {
    let scale = (max as f64 / picture.width as f64).min(max as f64 / picture.height as f64);
    if scale >= 1.0 {
        return picture;
    }
    let width = ((picture.width as f64 * scale).round() as usize).max(1);
    let height = ((picture.height as f64 * scale).round() as usize).max(1);
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let (y0, y1) = (
            y * picture.height / height,
            ((y + 1) * picture.height / height).max(y * picture.height / height + 1),
        );
        for x in 0..width {
            let (x0, x1) = (
                x * picture.width / width,
                ((x + 1) * picture.width / width).max(x * picture.width / width + 1),
            );
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = (sy * picture.width + sx) * 4;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(picture.rgba[at + channel]);
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u64;
            rgba.extend(sum.iter().map(|total| (total / count) as u8));
        }
    }
    Picture {
        width,
        height,
        rgba,
    }
}

struct Job {
    crc: u32,
    cart: PathBuf,
    /// The `library` folder.
    dir: PathBuf,
}

/// Takes one thumbnail, writing it or the reason it failed under `dir`.
fn take_thumbnail(bios: &Bios, job: &Job, paused: &AtomicBool) -> Result<(), String> {
    let result = Cart::load(&job.cart)
        .map_err(|error| error.to_string())
        .and_then(|cart| {
            // A cartridge that trips up the emulator must not end the thread.
            crate::crash::expecting_panics(|| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    capture_title(bios, cart, paused)
                }))
            })
            .map_err(|_| "the emulator stopped on this cartridge".to_owned())?
            .ok_or_else(|| "the cartridge did not draw a title screen".to_owned())
        })
        .and_then(|picture| write_png(&thumbnail_path(&job.dir, job.crc), &picture));
    if let Err(error) = &result {
        let _ = crate::settings::write_atomic(&failed_path(&job.dir, job.crc), error.as_bytes());
    }
    result
}

/// A thumbnail the worker finished (or could not make).
pub(crate) struct Done {
    pub crc: u32,
    pub result: Result<(), String>,
}

/// Takes thumbnails one cartridge at a time on a background thread.
pub(crate) struct ThumbnailWorker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
    pub(crate) pending: HashSet<u32>,
    /// Set while the home screen is closed, so a game being played has the
    /// processor to itself.
    paused: Arc<AtomicBool>,
}

impl ThumbnailWorker {
    pub(crate) fn start(bios: Bios) -> Self {
        let (jobs, job_rx) = mpsc::channel::<Job>();
        let (done_tx, done) = mpsc::channel();
        let paused = Arc::new(AtomicBool::new(false));
        let thread_paused = Arc::clone(&paused);
        std::thread::Builder::new()
            .name("library-thumbnails".to_owned())
            .spawn(move || {
                for job in job_rx {
                    let result = take_thumbnail(&bios, &job, &thread_paused);
                    if done_tx
                        .send(Done {
                            crc: job.crc,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("the thumbnail thread starts");
        Self {
            jobs,
            done,
            pending: HashSet::new(),
            paused,
        }
    }

    /// Queues a thumbnail of `cart` (CRC `crc`), kept under `dir`. False if
    /// the worker has stopped.
    pub(crate) fn request(&mut self, crc: u32, cart: &Path, dir: &Path) -> bool {
        if self.pending.contains(&crc) {
            return true;
        }
        let job = Job {
            crc,
            cart: cart.to_owned(),
            dir: dir.to_owned(),
        };
        let sent = self.jobs.send(job).is_ok();
        if sent {
            self.pending.insert(crc);
        }
        sent
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// Thumbnails finished since the last call. If the thread has stopped
    /// (a take panicked), every one still waiting fails, so the home screen
    /// does not wait for them forever.
    pub(crate) fn finished(&mut self) -> Vec<Done> {
        let mut done = Vec::new();
        loop {
            match self.done.try_recv() {
                Ok(job) => {
                    self.pending.remove(&job.crc);
                    done.push(job);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    done.extend(self.pending.drain().map(|crc| Done {
                        crc,
                        result: Err("the thumbnail thread stopped".to_owned()),
                    }));
                    break;
                }
            }
        }
        done
    }
}

/// Pictures shown on the home screen, loaded from disk on first use.
#[derive(Default)]
pub(crate) struct Pictures {
    textures: HashMap<u32, Option<egui::TextureHandle>>,
    /// Cartridges whose thumbnail could not be taken, and why.
    pub(crate) failed: HashMap<u32, String>,
    pub(crate) worker: Option<ThumbnailWorker>,
}

impl Pictures {
    /// The cover, else the thumbnail, of `crc` in `dir`, if either exists.
    /// A picture that cannot be read, or a thumbnail that failed before
    /// (marked on disk), goes into `failed` so it is not taken again.
    pub(crate) fn texture(
        &mut self,
        ctx: &egui::Context,
        dir: &Path,
        crc: u32,
    ) -> Option<egui::TextureHandle> {
        if let Some(texture) = self.textures.get(&crc) {
            return texture.clone();
        }
        let mut texture = None;
        for path in [cover_path(dir, crc), thumbnail_path(dir, crc)] {
            if !path.is_file() {
                continue;
            }
            match read_png(&path) {
                Ok(picture) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [picture.width, picture.height],
                        &picture.rgba,
                    );
                    texture = Some(ctx.load_texture(
                        format!("library-{crc:08X}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                    break;
                }
                Err(error) => {
                    self.failed.insert(crc, error);
                }
            }
        }
        if texture.is_none()
            && let Ok(reason) = crate::app_state::read_config_text(&failed_path(dir, crc))
        {
            self.failed.insert(crc, reason);
        }
        self.textures.insert(crc, texture.clone());
        texture
    }

    /// Forgets the loaded picture of `crc`, so the next use reads it again.
    pub(crate) fn reload(&mut self, crc: u32) {
        self.textures.remove(&crc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_screens_are_recognised() {
        let blank = vec![0x9B; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        assert!(is_blank(&blank));
        let mut title = blank.clone();
        for pixel in title.as_chunks_mut::<4>().0.iter_mut().take(2000) {
            pixel[0] = 0;
        }
        assert!(!is_blank(&title));
    }

    #[test]
    fn pngs_round_trip_and_convert_to_rgba() {
        let dir = std::env::temp_dir().join(format!("gc-library-png-{}", std::process::id()));
        let picture = Picture {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 128],
        };
        let path = dir.join("nested").join("a.png");
        write_png(&path, &picture).unwrap();
        assert_eq!(read_png(&path).unwrap(), picture);
        std::fs::write(dir.join("bad.png"), b"not a png").unwrap();
        assert!(read_png(&dir.join("bad.png")).is_err());

        // A header claiming a huge image is refused before decoding.
        let mut huge = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&40_000u32.to_be_bytes());
        ihdr.extend_from_slice(&40_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        huge.extend_from_slice(&13u32.to_be_bytes());
        huge.extend_from_slice(&ihdr);
        huge.extend_from_slice(&gc_core::crc32::crc32(&ihdr).to_be_bytes());
        // The decoder reports the size once it reaches the image data.
        huge.extend_from_slice(&0u32.to_be_bytes());
        huge.extend_from_slice(b"IDAT");
        huge.extend_from_slice(&gc_core::crc32::crc32(b"IDAT").to_be_bytes());
        std::fs::write(dir.join("huge.png"), huge).unwrap();
        let error = read_png(&dir.join("huge.png")).unwrap_err();
        assert!(error.contains("40000x40000"), "{error}");

        let big = Picture {
            width: 1280,
            height: 320,
            rgba: vec![50; 1280 * 320 * 4],
        };
        let fitted = fit_within(big, MAX_COVER_SIDE);
        assert_eq!((fitted.width, fitted.height), (640, 160));
        assert!(fitted.rgba.iter().all(|&value| value == 50));
        assert_eq!(fit_within(picture.clone(), 640), picture);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Writes every cartridge's thumbnail in the ROM folder to one contact
    /// sheet, to check the capture timing:
    /// `cargo test --release -p gc-desktop library_thumbnail_sheet -- --ignored`
    /// (writes `target/library-thumbnails.png`).
    #[test]
    #[ignore = "needs the BIOS and cartridges in Roms/; writes a contact sheet"]
    fn library_thumbnail_sheet() {
        let dir = gc_core::bios::default_rom_dir().expect("Roms folder");
        let (internal, external) = Bios::find_paths_in_dir(&dir).unwrap();
        let bios = Bios::load(&internal, &external).unwrap();
        let mut carts: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tgc"))
            .collect();
        carts.sort();
        let blank = vec![0x40; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        let pictures: Vec<Vec<u8>> = carts
            .iter()
            .map(|path| {
                let picture =
                    capture_title(&bios, Cart::load(path).unwrap(), &AtomicBool::new(false));
                println!(
                    "{} {}",
                    path.display(),
                    if picture.is_some() { "ok" } else { "none" }
                );
                picture.map_or_else(|| blank.clone(), |picture| picture.rgba)
            })
            .collect();
        let tiles: Vec<&[u8]> = pictures.iter().map(Vec::as_slice).collect();
        let (width, height, rgba) =
            gc_host::png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, 6, &tiles, [255, 0, 255]);
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/library-thumbnails.png");
        write_png(
            &out,
            &Picture {
                width,
                height,
                rgba,
            },
        )
        .unwrap();
    }
}
