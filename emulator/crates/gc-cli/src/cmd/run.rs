//! `run`: headless frames with screenshots, sheets, audio and colour tooling.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use gc_host::colour_pack::{self, ColourPack, Origin};
use gc_core::crc32::crc32;
use gc_host::sprite_frames::FrameLog;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{StopReason, System};
use gc_host::png;

use crate::args::{
    AnyResult, LinkSend, Press, StateArgs, Tap, TypeText, parse_hex, parse_link_send, parse_point,
    parse_press, parse_rect, parse_tap, parse_type,
};
use crate::harness::{
    ModemHost, ScriptedTyping,
    apply_input, apply_link, finish_state, is_png, start_system_with_carts, write_ppm,
};

#[derive(clap::Args)]
pub struct RunArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    /// Cartridge for slot 2, e.g. to load a state saved with two carts.
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Number of frames to run, counted from the start (power-on or --load-state).
    #[arg(long, default_value_t = 60)]
    pub frames: u64,
    /// Write the final frame as an image: PNG if FILE ends in `.png`, else binary PPM.
    #[arg(long, value_name = "FILE")]
    pub screenshot: Option<PathBuf>,
    /// Write a PNG contact sheet of frames sampled every --every frames
    /// (plus the final frame), tiled row-major at native resolution.
    #[arg(long, value_name = "FILE")]
    pub sheet: Option<PathBuf>,
    /// Sampling interval for --sheet. Defaults to --frames / 16.
    #[arg(long, value_name = "N", requires = "sheet")]
    pub every: Option<u64>,
    /// Columns in the --sheet grid.
    #[arg(long, default_value_t = 4, requires = "sheet")]
    pub cols: usize,
    /// Apply verified colours to recognised scenes in a known BIOS.
    #[arg(long, alias = "bios-color")]
    pub bios_colour: bool,
    /// Colour cartridge frames with this colour pack (.gcpack).
    #[arg(long, value_name = "FILE")]
    pub colour_pack: Option<PathBuf>,
    /// Write the final frame's colour provenance as a false-colour PNG
    /// (unknown origin grey) and print its most common origins.
    #[arg(long, value_name = "FILE")]
    pub tags: Option<PathBuf>,
    /// Append every blit from ROM or extended RAM to FILE as tab-separated
    /// lines (frame, source, file offset, first pixel, width, height,
    /// transparent, destination x/y, reversed x/y), for colour-pack tools.
    #[arg(long, value_name = "FILE")]
    pub blit_log: Option<PathBuf>,
    /// Print where the final frame's pixel X,Y was drawn from (repeatable),
    /// with its offset in the 16 KiB bank's 256x256 artwork sheet.
    #[arg(long, value_name = "X,Y", value_parser = parse_point)]
    pub origin_at: Vec<(usize, usize)>,
    /// Print the sprite frames (cels) linked as one animation with the cel
    /// drawn at the final frame's pixel X,Y (repeatable): the frames a
    /// colour-pack group would hold.
    #[arg(long, value_name = "X,Y", value_parser = parse_point)]
    pub sprite_frames: Vec<(usize, usize)>,
    /// Append every frame's raw pen indices (200x160 bytes, 0-4, row-major) to FILE,
    /// for frame-accurate timing analysis.
    #[arg(long, value_name = "FILE")]
    pub dump_frames: Option<PathBuf>,
    /// First frame (counted like --frames) written by --dump-frames and --record.
    #[arg(long, value_name = "FRAME", default_value_t = 0)]
    pub dump_from: u64,
    /// Append every displayed frame after --dump-from as raw 200x160 RGBA
    /// (128,000 bytes per frame, with BIOS colour and colour packs applied),
    /// for encoding gameplay video, e.g. with ffmpeg `-f rawvideo -pix_fmt rgba`.
    #[arg(long, value_name = "FILE")]
    pub record: Option<PathBuf>,
    /// Record emulated audio as a 48 kHz mono PCM WAV (experimental SG2 noise).
    #[arg(long, value_name = "FILE")]
    pub audio: Option<PathBuf>,
    /// Make --audio record what the desktop app plays (the speaker model and
    /// AC coupling) instead of the raw mixer PCM.
    #[arg(long, requires = "audio")]
    pub audio_speaker: bool,
    /// With --audio-speaker, leave sample starts unsmoothed (they pop, as on
    /// hardware).
    #[arg(long, requires = "audio_speaker")]
    pub hard_sample_starts: bool,
    /// With --audio-speaker, the host output stage: accurate (default),
    /// speaker or clean, as in the desktop Audio menu.
    #[arg(long, requires = "audio_speaker", value_parser = parse_audio_output, default_value = "accurate")]
    pub audio_output: gc_host::audio_output::OutputProfile,
    /// Stop when this PC is reached (hex, repeatable).
    #[arg(long = "break", value_parser = parse_hex)]
    pub breakpoints: Vec<u32>,
    /// Scripted input `FRAME:BUTTON[:FRAMES[:EVERY:COUNT]]` (repeatable), e.g.
    /// `1200:a:5`; with EVERY:COUNT the press repeats COUNT times, EVERY
    /// frames apart (`0:d:4:20:100` taps D every 20 frames, 100 times).
    /// Buttons: up down left right menu pause sound a b c d power.
    /// FRAME counts from the start, like --frames.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus tap `FRAME:X:Y[:FRAMES]` in 200x160 screen pixels.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    /// Type `FRAME:TEXT` on the cart's on-screen keyboard (repeatable),
    /// opening it if needed; `\n` is Enter, `\b` Backspace, `\t` Tab.
    #[arg(long = "type", value_parser = parse_type)]
    pub type_text: Vec<TypeText>,
    /// Print the CRC-32 of the final frame's pens in rectangle `X,Y,W,H`
    /// (repeatable): the value a keyboard profile probe matches.
    #[arg(long, value_name = "X,Y,W,H", value_parser = parse_rect)]
    pub probe: Vec<(u8, u8, u8, u8)>,
    /// Bytes the link-port host sends to the console at a frame, `FRAME:HEX`
    /// (repeatable), e.g. `120:01FE`. Bytes the console sends are printed.
    #[arg(long = "link-send", value_parser = parse_link_send)]
    pub link_send: Vec<LinkSend>,
    /// Plug a Hayes modem into the link port, with the mock online service
    /// answering every number (for the Game.com Internet cartridge). Its
    /// commands and result codes are printed.
    #[arg(long)]
    pub modem: bool,
    #[command(flatten)]
    pub state: StateArgs,
}

pub fn run(roms: &Option<PathBuf>, args: RunArgs) -> AnyResult<()> {
    let RunArgs {
        cart,
        cart2,
        frames,
        screenshot,
        sheet,
        every,
        cols,
        bios_colour,
        colour_pack,
        tags,
        blit_log,
        origin_at,
        sprite_frames,
        dump_frames,
        dump_from,
        record,
        audio,
        audio_speaker,
        hard_sample_starts,
        audio_output,
        breakpoints,
        press,
        tap,
        type_text,
        probe,
        link_send,
        modem,
        state,
    } = args;
    let mut modem = modem.then(ModemHost::default);
    const MAX_SHEET_TILES: usize = 64;
    let every = every.unwrap_or(frames / 16).max(1);
    let mut sheet_tiles: Vec<(u64, Vec<u8>)> = Vec::new();
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let mut blit_log = blit_log
        .as_ref()
        .map(|path| {
            File::create(path)
                .map(BufWriter::new)
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    if let Some(log) = &mut blit_log {
        sys.set_graphics_tracing(true);
        writeln!(
            log,
            "frame	source	offset	pixel	width	height	transparent	dest_x	dest_y	reverse_x	reverse_y"
        )?;
    }
    if tags.is_some() || !origin_at.is_empty() || !sprite_frames.is_empty() {
        sys.set_colour_tracking(true);
    }
    let mut frame_log = (!sprite_frames.is_empty()).then(|| {
        sys.set_source_blit_log(true);
        FrameLog::default()
    });
    if let Some(path) = &colour_pack {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let pack = ColourPack::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if !sys
            .bus()
            .carts()
            .iter()
            .flatten()
            .any(|c| pack.matches_cart(c))
        {
            eprintln!(
                "colour pack {} is for cartridge CRC32 {:08X}; no inserted cartridge matches",
                path.display(),
                pack.cart_crc
            );
        }
        gc_host::colour_pack::install(&mut sys, Some(pack));
    }
    if bios_colour && !sys.bios_colour_supported() {
        eprintln!(
            "BIOS colour unavailable for internal/external BIOS CRC32 {:08X}/{:08X}; using the LCD palette",
            sys.bus().bios().info().internal_crc,
            sys.bus().bios().info().kernel_crc
        );
    }
    let mut frame_dump = dump_frames
        .as_ref()
        .map(|path| File::create(path).map(BufWriter::new))
        .transpose()?;
    let mut video = record
        .as_ref()
        .map(|path| File::create(path).map(BufWriter::new))
        .transpose()?;
    let mut recording = audio
        .as_ref()
        .map(|path| {
            hound::WavWriter::create(
                path,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: gc_core::audio::SAMPLE_RATE,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )
        })
        .transpose()?;
    sys.audio_mut().set_capture(recording.is_some());
    sys.audio_mut().set_smooth_sample_starts(!hard_sample_starts);
    let mut output_stage = gc_host::audio_output::OutputStage::new(audio_output);
    sys.set_breakpoints(breakpoints.iter().map(|&b| b as u16).collect());
    let mut typing = ScriptedTyping::new(&sys, type_text)?;
    let mut reason = StopReason::Done;
    while sys.frame() - start < frames {
        apply_input(&mut sys, start, &press, &tap);
        typing.apply(&mut sys, start);
        apply_link(&mut sys, start, &link_send);
        reason = sys.run_frame();
        if let Some(modem) = &mut modem {
            modem.frame_completed(&mut sys);
        }
        if let Some(log) = &mut frame_log {
            let probe = gc_host::colour_pack::origin_probe(&sys);
            for blit in sys.take_source_blits() {
                log.record(&blit, &probe, sys.bus().carts());
            }
        }
        if let Some(log) = &mut blit_log {
            write_blits(&sys, sys.frame() - start, log)?;
        }
        if let Some(writer) = &mut frame_dump
            && sys.frame() - start > dump_from
        {
            writer.write_all(&sys.framebuffer()[..])?;
        }
        if let Some(writer) = &mut video
            && sys.frame() - start > dump_from
        {
            writer.write_all(&sys.framebuffer_rgba_with_bios_colour(bios_colour))?;
        }
        let n = sys.frame() - start;
        if sheet.is_some() && n % every == 0 && sheet_tiles.len() < MAX_SHEET_TILES {
            sheet_tiles.push((n, sys.framebuffer_rgba_with_bios_colour(bios_colour)));
        }
        if let Some(writer) = &mut recording {
            let dropped = sys.audio_mut().take_dropped_samples();
            if dropped != 0 {
                return Err(format!("Audio capture overrun: dropped {dropped} samples").into());
            }
            if audio_speaker {
                for sample in sys.audio_mut().drain_speaker_samples() {
                    writer.write_sample(output_stage.process_i16(sample))?;
                }
            } else {
                for sample in sys.audio_mut().drain_samples() {
                    writer.write_sample(sample)?;
                }
            }
        }
        if reason != StopReason::Done {
            break;
        }
    }
    println!("stopped: {reason:?}");
    if let Some(writer) = recording {
        writer.finalize()?;
        println!("wrote audio {}", audio.as_ref().unwrap().display());
    }
    println!(
        "frames {}  cycles {}  pc {:04X}",
        sys.frame(),
        sys.cycles(),
        sys.cpu().pc
    );
    println!("framebuffer crc32 {:08X}", crc32(&sys.framebuffer()[..]));
    for (x, y, w, h) in probe {
        let crc = gc_host::typing::region_crc(&sys.framebuffer()[..], x, y, w, h).unwrap_or(0);
        println!("probe {x},{y},{w},{h} crc32 {crc:08X}");
    }
    if let Some(modem) = &modem {
        println!("{}", modem.summary());
        println!(
            "modem: console sent {} bytes: {}",
            modem.sent().len(),
            gc_core::hex::spaced(modem.sent())
        );
    } else {
        let sent = sys.bus().uart().sent();
        if !sent.is_empty() || !link_send.is_empty() {
            println!("link: console sent {} bytes: {}", sent.len(), gc_core::hex::spaced(sent));
        }
    }
    if let Some(mut writer) = video {
        writer.flush()?;
        println!("wrote video {}", record.as_ref().unwrap().display());
    }
    if let Some(mut writer) = frame_dump {
        writer.flush()?;
        println!("wrote frames {}", dump_frames.as_ref().unwrap().display());
    }
    if let Some(path) = screenshot {
        if is_png(&path) {
            let rgba = sys.framebuffer_rgba_with_bios_colour(bios_colour);
            std::fs::write(&path, png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &rgba))?;
        } else {
            write_ppm(&path, &sys, bios_colour)?;
        }
        println!("wrote {}", path.display());
    }
    if let Some(path) = tags {
        write_tags(&sys, &path)?;
    }
    print_origins(&sys, &origin_at);
    if let Some(log) = &frame_log {
        print_sprite_frames(&sys, log, &sprite_frames);
    }
    if let Some(path) = sheet {
        let n = sys.frame() - start;
        if sheet_tiles.last().is_none_or(|(f, _)| *f != n) {
            if sheet_tiles.len() == MAX_SHEET_TILES {
                sheet_tiles.pop();
            }
            sheet_tiles.push((n, sys.framebuffer_rgba_with_bios_colour(bios_colour)));
        }
        let tiles: Vec<&[u8]> = sheet_tiles.iter().map(|(_, t)| &t[..]).collect();
        let (w, h, rgba) =
            png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, cols, &tiles, [255, 0, 255]);
        std::fs::write(&path, png::encode_rgba(w, h, &rgba))?;
        let list: Vec<String> = sheet_tiles.iter().map(|(f, _)| f.to_string()).collect();
        println!(
            "wrote {} ({w}x{h}, {} cols) frames {}",
            path.display(),
            cols.clamp(1, tiles.len()),
            list.join(",")
        );
    }
    finish_state(&sys, &state)?;
    Ok(())
}

/// Prints the origin of screen pixels, for writing colour-pack specs.
fn print_origins(sys: &System, points: &[(usize, usize)]) {
    let (Some(tags), false) = (sys.screen_tags(), points.is_empty()) else {
        return;
    };
    let probe = gc_host::colour_pack::probe(sys);
    for &(x, y) in points {
        let i = y * SCREEN_WIDTH + x;
        let what = match probe.origin(tags[i], sys.bus().carts()) {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => {
                let sheet_x = (offset % 64) * 4 + usize::from(pixel);
                let sheet_y = (offset % 0x4000) / 64;
                format!(
                    "{source:?} artwork {offset:06X}.{pixel}: bank {:02X} sheet ({sheet_x}, {sheet_y}), ramp {:?}",
                    offset / 0x4000,
                    probe.tag_ramp(tags[i], sys.bus().carts())
                )
                .to_lowercase()
            }
            Origin::Writer { source, offset } => {
                format!("{source:?} writer {offset:06X}").to_lowercase()
            }
            other => format!("{other:?}").to_lowercase(),
        };
        println!("origin ({x}, {y}) shade {}: {what}", sys.framebuffer()[i]);
    }
}

/// Prints the animation each screen pixel's sprite frame belongs to.
fn print_sprite_frames(sys: &System, log: &FrameLog, points: &[(usize, usize)]) {
    let Some(tags) = sys.screen_tags() else {
        return;
    };
    let probe = gc_host::colour_pack::probe(sys);
    let describe = |cel: &colour_pack::Cel| {
        format!(
            "{:?} {:06X}.{} {}x{}",
            cel.source,
            cel.start / 4,
            cel.start % 4,
            cel.width,
            cel.height
        )
        .to_lowercase()
    };
    println!("{} sprite frames seen", log.cels().len());
    for &(x, y) in points {
        let Some(i) = (x < SCREEN_WIDTH && y < SCREEN_HEIGHT).then_some(y * SCREEN_WIDTH + x) else {
            continue;
        };
        let cel = match probe.origin(tags[i], sys.bus().carts()) {
            Origin::Pixel {
                source,
                offset,
                pixel,
            } => log.cel_at(source, offset, pixel),
            _ => None,
        };
        let Some(cel) = cel else {
            println!("sprite ({x}, {y}): no ROM sprite frame here");
            continue;
        };
        let group = log.group(&cel);
        println!(
            "sprite ({x}, {y}): {} in {} linked frames ({} twins)",
            describe(&cel),
            group.len(),
            log.twins(&cel).len()
        );
        for frame in &group {
            println!("  {}", describe(frame));
        }
    }
}

/// Appends the last completed frame's blits from ROM and extended RAM.
fn write_blits(sys: &System, frame: u64, log: &mut impl Write) -> AnyResult<()> {
    use gc_core::graphics_trace::DmaRegion;
    let Some(done) = sys.bus().graphics_trace().and_then(|t| t.completed()) else {
        return Ok(());
    };
    for blit in &done.blits {
        let address = blit.source.address();
        let (source, offset) = match blit.source.region {
            DmaRegion::CartridgeRom(slot) => {
                let Some(offset) = sys.bus().carts()[slot]
                    .as_ref()
                    .and_then(|cart| cart.file_offset(address))
                else {
                    continue;
                };
                ("cart", offset)
            }
            DmaRegion::KernelRom => ("kernel", address),
            DmaRegion::ExtendedRam => ("ext", address),
            DmaRegion::Vram => continue,
        };
        writeln!(
            log,
            "{frame}	{source}	{offset:06X}	{}	{}	{}	{}	{}	{}	{}	{}",
            blit.source_x & 3,
            blit.width,
            blit.height,
            u8::from(blit.transparent_zero),
            blit.destination_x,
            blit.destination_y,
            u8::from(blit.reverse_source_x),
            u8::from(blit.reverse_source_y),
        )?;
    }
    Ok(())
}

/// Writes the provenance PNG and prints coverage and the commonest origins.
fn write_tags(sys: &System, path: &Path) -> AnyResult<()> {
    let tags = sys.screen_tags().ok_or("colour tracking is off")?;
    std::fs::write(
        path,
        png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &colour_pack::tags_rgba(tags)),
    )?;
    println!("wrote {}", path.display());
    // Coverage needs the installed pack's colours; the origin probe has none.
    let coverage = colour_pack::coverage(sys).ok_or("colour tracking is off")?;
    let probe = gc_host::colour_pack::origin_probe(sys);
    let total = tags.len() as f64 / 100.0;
    println!(
        "colour coverage: {:.1}% coloured, {:.1}% known origin but uncoloured, {:.1}% unknown",
        coverage.coloured as f64 / total,
        coverage.uncoloured as f64 / total,
        coverage.unknown as f64 / total
    );
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for &tag in tags {
        let label = match probe.origin(tag, sys.bus().carts()) {
            Origin::Unknown => "unknown".to_owned(),
            Origin::OtherCart => "other cartridge".to_owned(),
            // Group source pixels by their 64-byte artwork row.
            Origin::Pixel { source, offset, .. } => {
                format!("{source:?} artwork row {:06X}", offset & !63).to_lowercase()
            }
            Origin::Writer { source, offset } => {
                format!("{source:?} writer {offset:06X}").to_lowercase()
            }
        };
        *counts.entry(label).or_default() += 1;
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (label, n) in counts.iter().take(12) {
        println!("  {n:>6}  {label}");
    }
    Ok(())
}

fn parse_audio_output(s: &str) -> Result<gc_host::audio_output::OutputProfile, String> {
    gc_host::audio_output::OutputProfile::parse(s)
        .ok_or_else(|| format!("unknown audio output '{s}' (accurate, speaker or clean)"))
}
