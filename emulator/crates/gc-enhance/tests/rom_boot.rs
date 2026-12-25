//! ROM integration tests of the BIOS, BIOS colour, the Lights Out patches
//! and Duke Nukem 3D's HUD flicker and sound patches.
//! The high-refresh enhancements have their own files (Batman and Sonic Jam,
//! Williams, Robotron), sharing `high_refresh_common`; the Sonic Jam physics
//! tests are in sonic_jam_physics.rs.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::crc32::crc32;
use gc_core::{StopReason, System};
use roms::*;

/// The BIOS colour scene the presented frame shows, if any.
fn bios_scene(system: &System) -> Option<gc_enhance::bios_colour::BiosColourScene> {
    gc_enhance::bios_colour::bios_colour_scene_for_owner(
        system.framebuffer(),
        system.bus().bios().info(),
        system.frame_owner(),
    )
}

fn rgba_pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let start = (y * gc_core::SCREEN_WIDTH + x) * 4;
    pixels[start..start + 4].try_into().unwrap()
}

#[test]
fn known_bios_reaches_the_main_menu() {
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::with_registry(bios, gc_enhance::REGISTRY);
    for _ in 0..300 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::StartupLogo)
    );
    let logo_state = system.save_state();
    let logo_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&logo_rgba, 50, 60), [94, 174, 210, 255]);
    assert_ne!(logo_rgba, system.framebuffer_rgba());
    assert_eq!(system.save_state(), logo_state);
    for _ in 300..450 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // The white flash between the logo and the menu takes the default theme.
    assert_eq!(
        system.frame_owner(),
        gc_core::presentation::FrameOwner::Bios
    );
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::BiosUi)
    );
    let flash_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&flash_rgba, 100, 80), [0xEE, 0xF0, 0xEA, 255]);
    assert_ne!(flash_rgba, system.framebuffer_rgba());
    for _ in 450..600 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    // Save mid-boot, then check that a restored copy reaches the same menu.
    let state = system.save_state();
    for _ in 600..1200 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame(), 1200);
    assert_eq!(
        bios_scene(&system),
        Some(gc_enhance::bios_colour::BiosColourScene::MainMenu)
    );
    let menu_rgba = system.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&menu_rgba, 90, 35), [99, 168, 160, 255]);
    assert_eq!(rgba_pixel(&menu_rgba, 160, 30), [68, 40, 20, 255]);
    assert_ne!(menu_rgba, system.framebuffer_rgba());
    // Timer-paced menu animation phases and the BIOS time display follow the
    // fitted 5 MHz timer clock.
    assert_eq!(crc32(&system.framebuffer()[..]), 0x5301_BD4E);

    let mut restored = System::with_registry(known_bios().unwrap(), gc_enhance::REGISTRY);
    restored.load_state(&state).unwrap();
    restored.set_graphics_tracing(true);
    for _ in 0..600 {
        assert_eq!(restored.run_frame(), StopReason::Done);
    }
    assert_eq!(restored.frame(), 1200);
    assert_eq!(
        bios_scene(&restored),
        Some(gc_enhance::bios_colour::BiosColourScene::MainMenu)
    );
    assert_eq!(crc32(&restored.framebuffer()[..]), 0x5301_BD4E);
    assert!(restored.save_state() == system.save_state());
    assert!(
        restored
            .bus()
            .graphics_trace()
            .unwrap()
            .completed()
            .is_some()
    );
}

#[test]
fn bios_colour_covers_the_intro_and_every_application() {
    use gc_enhance::bios_colour::BiosColourScene as Scene;
    let Some(bios) = known_bios() else {
        return;
    };
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    while system.frame() < 460 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(
            system.frame_owner(),
            gc_core::presentation::FrameOwner::Bios
        );
        let scene = bios_scene(&system);
        assert!(
            scene.is_some(),
            "intro frame {} is uncoloured",
            system.frame()
        );
        if [60, 150, 200].contains(&system.frame()) {
            assert_eq!(scene, Some(Scene::Intro), "frame {}", system.frame());
            assert_ne!(
                system.framebuffer_rgba_with_bios_colour(true),
                system.framebuffer_rgba()
            );
        }
    }

    for (icon, scene, exit) in [
        ((100, 40), Scene::PhoneBook, Some((15, 152))),
        ((165, 40), Scene::Calendar, None),
        ((30, 120), Scene::Calculator, Some((158, 71))),
        ((100, 120), Scene::HighScore, Some((15, 8))),
        ((165, 120), Scene::Solitaire, None),
    ] {
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        run_bios_tap(&mut system, &[(600, icon.0, icon.1)], 800);
        assert_eq!(bios_scene(&system), Some(scene));
        let rgba = system.framebuffer_rgba_with_bios_colour(true);
        assert_ne!(rgba, system.framebuffer_rgba(), "{scene:?}");
        if let Some((x, y)) = exit {
            run_bios_tap(&mut system, &[(820, x, y)], 900);
            assert_eq!(bios_scene(&system), Some(scene));
            let rgba = system.framebuffer_rgba_with_bios_colour(true);
            assert_eq!(
                rgba_pixel(&rgba, 100, 60),
                [0xEE, 0xF0, 0xEA, 255],
                "{scene:?} Exit dialog takes the default theme"
            );
        }
    }

    let mut solitaire = System::with_registry(bios, gc_enhance::REGISTRY);
    run_bios_tap(
        &mut solitaire,
        &[(600, 165, 120), (720, 25, 50), (800, 25, 50)],
        870,
    );
    assert_eq!(bios_scene(&solitaire), Some(Scene::Solitaire));
    let rgba = solitaire.framebuffer_rgba_with_bios_colour(true);
    assert_eq!(rgba_pixel(&rgba, 2, 150), [0x2E, 0x7D, 0x4A, 255], "felt");
}

#[test]
fn bios_colour_stops_at_cartridge_launch() {
    use gc_core::presentation::FrameOwner;
    use gc_enhance::bios_colour::BiosColourScene as Scene;
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    system.insert_cart(0, cart.clone());
    let mut launch = None;
    let mut loading_state = None;
    while system.frame() < 1000 {
        let f = system.frame();
        if (600..660).contains(&f) {
            system.bus_mut().input_mut().set_stylus_pixel(30, 40);
        } else {
            system.bus_mut().input_mut().stylus = None;
        }
        assert_eq!(system.run_frame(), StopReason::Done);
        let coloured = system.framebuffer_rgba_with_bios_colour(true);
        match (system.frame_owner(), launch) {
            (FrameOwner::Bios, None) => {
                assert!(bios_scene(&system).is_some(), "frame {}", system.frame());
                if system.frame() == 760 {
                    assert_eq!(bios_scene(&system), Some(Scene::BiosUi));
                    assert_ne!(coloured, system.framebuffer_rgba(), "loading animation");
                    loading_state = Some(system.save_state());
                }
            }
            (FrameOwner::Cartridge, None) => {
                assert!(
                    (900..=910).contains(&system.frame()),
                    "launch at {}",
                    system.frame()
                );
                launch = Some(system.frame());
            }
            (FrameOwner::Cartridge, Some(start)) => {
                assert_eq!(bios_scene(&system), None);
                if system.frame() == start + 3 {
                    assert_ne!(coloured, system.framebuffer_rgba(), "launch wipe carry-over");
                }
                if system.frame() > start + 70 {
                    assert_eq!(
                        coloured,
                        system.framebuffer_rgba(),
                        "frame {}",
                        system.frame()
                    );
                }
            }
            (owner, _) => panic!("frame {} owned by {owner:?}", system.frame()),
        }
    }

    let game_state = system.save_state();
    let mut restored = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    restored.insert_cart(0, cart.clone());
    restored.load_state(&loading_state.unwrap()).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Bios);
    assert_eq!(bios_scene(&restored), Some(Scene::BiosUi));
    restored.load_state(&game_state).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Cartridge);
    assert_eq!(
        restored.framebuffer_rgba_with_bios_colour(true),
        restored.framebuffer_rgba()
    );
    assert_eq!(restored.save_state(), game_state);

    // A version 5 state has no launch tracking or enhancement sections:
    // its frames stay uncoloured unless they show the exact menu or logo.
    // Tail since v6: launch/owner (2), then (v13) overclock and remainder
    // (4), (v14) empty undo log and blit shift flags (2), (v15) select lines
    // and latched input (7), (v16) the blit interrupt-loss window (8), then
    // (v12, no sections) a zero count.
    let payload_end = game_state.len() - 4 - 2 - 4 - 2 - 7 - 8 - 1;
    let mut legacy = game_state[..payload_end].to_vec();
    legacy[8..12].copy_from_slice(&5u32.to_le_bytes());
    let payload_len = (payload_end - 16) as u32;
    legacy[12..16].copy_from_slice(&payload_len.to_le_bytes());
    let crc = crc32(&legacy);
    legacy.extend_from_slice(&crc.to_le_bytes());
    restored.load_state(&legacy).unwrap();
    assert_eq!(restored.frame_owner(), FrameOwner::Unknown);
    assert_eq!(
        restored.framebuffer_rgba_with_bios_colour(true),
        restored.framebuffer_rgba()
    );

    // A reset hands the screen back to the BIOS.
    system.reset();
    for _ in 0..30 {
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    assert_eq!(system.frame_owner(), FrameOwner::Bios);
    assert!(bios_scene(&system).is_some());
}

/// Frames whose image changed both from the previous frame and to the next
/// one: the half-drawn board shown while the game redraws in place.
fn transient_frames(crcs: &[u32]) -> usize {
    crcs.windows(3)
        .filter(|w| w[0] != w[1] && w[1] != w[2] && w[0] != w[2])
        .count()
}

#[test]
fn lights_out_no_flicker_hides_half_drawn_boards_only() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
    let patched_cart = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched_cart.file_crc, cart.file_crc, "display-only patch");

    let window = 2600..3000;
    let (plain, plain_crcs) = run_lights_out(gc_enhance::REGISTRY, &bios, cart, 3000, window.clone());
    let (patched, patched_crcs) = run_lights_out(gc_enhance::REGISTRY, &bios, patched_cart, 3000, window);
    assert!(
        transient_frames(&plain_crcs) >= 10,
        "the unpatched redraw should show half-drawn boards"
    );
    assert_eq!(transient_frames(&patched_crcs), 0);

    // Every image shown with the patch is one the unpatched game also shows,
    // and the machine itself is unchanged.
    for crc in &patched_crcs {
        assert!(plain_crcs.contains(crc), "new image {crc:08X}");
    }
    assert_eq!(crc32(&patched.framebuffer()[..]), 0x0E8F_075F);
    assert!(patched.save_state() == plain.save_state());
}

#[test]
fn lights_out_twin_taken_mid_hold_keeps_the_held_frame() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_enhance::patches::find("lights-out/no-flicker").unwrap();
    let cart = cart.with_patches(&[patch]).unwrap();
    let (mut system, _) = run_lights_out(gc_enhance::REGISTRY, &bios, cart, 2600, 0..0);
    // The board redraws in this window (see the test above); stop at a
    // vblank that falls inside a hold.
    while !system.display_hold_active() {
        assert!(system.frame() < 3000, "no hold spans a vblank");
        assert_eq!(system.run_frame(), StopReason::Done);
    }
    let mut twin = system.twin().unwrap();
    assert!(twin.display_hold_active());
    for _ in 0..10 {
        assert_eq!(system.run_frame(), StopReason::Done);
        assert_eq!(twin.run_frame(), StopReason::Done);
        assert_eq!(twin.framebuffer()[..], system.framebuffer()[..]);
        assert!(twin.save_state() == system.save_state());
    }
}

#[test]
fn lights_out_fast_title_patch_matches_documented_image() {
    let Some((bios, cart)) = lights_out() else {
        return;
    };
    let patch = gc_enhance::patches::find("lights-out/fast-title").unwrap();
    let patched = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched.original_crc, 0x496E_FA62);
    assert_eq!(patched.file_crc, 0xA4F0_D774);
    let (plain, _) = run_lights_out(gc_enhance::REGISTRY, &bios, cart, 1900, 0..0);
    let (system, _) = run_lights_out(gc_enhance::REGISTRY, &bios, patched, 1900, 0..0);
    assert_eq!(crc32(&plain.framebuffer()[..]), 0xBF89_E09E);
    assert_eq!(crc32(&system.framebuffer()[..]), 0xD686_8D79);
}

const DUKE: &str = "Duke Nukem 3D (1997) (71-712).tgc";

/// Frames in which the status bar (screen rows 136-159) shows something for
/// a single frame and then goes back: a half-redrawn HUD.
fn hud_blips(crcs: &[u32]) -> usize {
    crcs.windows(3)
        .filter(|w| w[1] != w[0] && w[2] == w[0])
        .count()
}

/// The duke-level1 fixture's route from power-on: Cartridge icon, then A
/// through the menus to the first gameplay frame (frame 4150).
fn boot_duke_to_level1(system: &mut System) {
    while system.frame() < 4150 {
        let f = system.frame();
        let input = system.bus_mut().input_mut();
        input.stylus = None;
        if (1200..1260).contains(&f) {
            input.set_stylus_pixel(30, 40);
        }
        let presses = [1800, 2200, 2600, 3000, 3300, 3600, 3900];
        input.buttons = if presses.iter().any(|&s| (s..s + 5).contains(&f)) {
            gc_core::button::A
        } else {
            0
        };
        assert_eq!(system.run_frame(), StopReason::Done);
    }
}

/// Runs `frames` frames firing every 15 frames, returning the status bar's
/// CRC32 after each frame.
fn run_duke_firing(system: &mut System, frames: u64) -> Vec<u32> {
    let width = gc_core::SCREEN_WIDTH;
    (0..frames)
        .map(|k| {
            system.bus_mut().input_mut().buttons = if k % 15 < 3 { gc_core::button::A } else { 0 };
            assert_eq!(system.run_frame(), StopReason::Done);
            crc32(&system.framebuffer()[136 * width..])
        })
        .collect()
}

#[test]
fn duke_no_flicker_keeps_the_hud_whole() {
    let Some(bios) = known_bios() else {
        return;
    };
    let path = rom_dir().join(DUKE);
    if !path.exists() {
        return skip(&format!("missing {}", path.display()));
    }
    let cart = gc_core::Cart::load(&path).unwrap();
    let patch = gc_enhance::patches::find("duke-nukem-3d/no-flicker").unwrap();
    let patched_cart = cart.with_patches(&[patch]).unwrap();
    assert_eq!(patched_cart.file_crc, cart.file_crc, "display-only patch");

    let mut plain = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    plain.insert_cart(0, cart);
    boot_duke_to_level1(&mut plain);
    let mut patched = System::with_registry(bios, gc_enhance::REGISTRY);
    patched.insert_cart(0, patched_cart);
    patched.load_state(&plain.save_state()).unwrap();

    let plain_hud = run_duke_firing(&mut plain, 120);
    let patched_hud = run_duke_firing(&mut patched, 120);
    assert!(
        hud_blips(&plain_hud) >= 10,
        "the unpatched redraw should show half-written HUD text"
    );
    assert_eq!(hud_blips(&patched_hud), 0);
    // The ammo count still changes as shots are fired.
    assert!(patched_hud.windows(2).filter(|w| w[0] != w[1]).count() >= 3);
    // With DMA timing (the desktop default) updates are slower, but the draw
    // still finishes within the hold's frame limit.
    plain.set_dma_timing(true);
    patched.set_dma_timing(true);
    let plain_hud = run_duke_firing(&mut plain, 120);
    let patched_hud = run_duke_firing(&mut patched, 120);
    assert!(hud_blips(&plain_hud) >= 10);
    assert_eq!(hud_blips(&patched_hud), 0, "with DMA timing");
    // The machine is unchanged: states match at a vblank outside a hold (an
    // active hold is part of the state).
    while patched.display_hold_active() {
        assert_eq!(plain.run_frame(), StopReason::Done);
        assert_eq!(patched.run_frame(), StopReason::Done);
    }
    assert!(patched.save_state() == plain.save_state());
}

/// Raw PCM over `frames` frames of firing every 15 frames.
fn duke_audio(system: &mut System, frames: u64) -> Vec<i32> {
    system.audio_mut().set_capture(true);
    let mut samples = Vec::new();
    for k in 0..frames {
        system.bus_mut().input_mut().buttons = if k % 15 < 3 { gc_core::button::A } else { 0 };
        assert_eq!(system.run_frame(), StopReason::Done);
        samples.extend(system.audio_mut().drain_samples().map(i32::from));
    }
    samples
}

fn rms(samples: impl Iterator<Item = i32>) -> f64 {
    let (sum, n) = samples.fold((0.0, 0u32), |(sum, n), s| (sum + f64::from(s).powi(2), n + 1));
    (sum / f64::from(n.max(1))).sqrt()
}

#[test]
fn duke_music_plays_under_the_opening_voice() {
    let Some(bios) = known_bios() else {
        return;
    };
    let path = rom_dir().join(DUKE);
    if !path.exists() {
        return skip(&format!("missing {}", path.display()));
    }
    let ids = [
        "duke-nukem-3d/voice-priority",
        "duke-nukem-3d/music-under-samples",
    ];
    let patches: Vec<_> = ids.iter().map(|id| gc_enhance::patches::find(id).unwrap()).collect();
    let cart = gc_core::Cart::load(&path).unwrap().with_patches(&patches).unwrap();
    let mut mixed = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    mixed.insert_cart(0, cart.clone());
    assert!(mixed.bus().audio().mixes_dac_with_tones());
    boot_duke_to_level1(&mut mixed);
    // The same patched game without the music-and-samples enhancement: what the
    // console itself would play, which drops the DAC under the tones.
    let mut unmixed = System::new(bios);
    unmixed.insert_cart(0, cart);
    unmixed.load_state(&mixed.save_state()).unwrap();
    assert!(!unmixed.bus().audio().mixes_dac_with_tones());

    // The opening voice line plays for the next ~138 frames, under fire.
    let with_dac = duke_audio(&mut mixed, 130);
    let tones = duke_audio(&mut unmixed, 130);
    assert_eq!(with_dac.len(), tones.len());
    let music = rms(tones.iter().copied());
    let voice = rms(with_dac.iter().zip(&tones).map(|(m, t)| m - t));
    assert!(music > 2000.0, "the music should be playing (RMS {music:.0})");
    assert!(voice > 2000.0, "the voice should be heard over it (RMS {voice:.0})");
}

/// Speaker frames (left and right folded together) over `frames` frames of
/// firing every 15 frames.
fn duke_speaker(system: &mut System, frames: u64) -> Vec<i32> {
    duke_speaker_by(system, frames, |system| assert_eq!(system.run_frame(), StopReason::Done))
}

/// [`duke_speaker`], with `run` running each frame.
fn duke_speaker_by(system: &mut System, frames: u64, run: impl Fn(&mut System)) -> Vec<i32> {
    system.audio_mut().set_capture(true);
    let mut out = Vec::new();
    for k in 0..frames {
        system.bus_mut().input_mut().buttons = if k % 15 < 3 { gc_core::button::A } else { 0 };
        run(system);
        out.extend(system.audio_mut().drain_speaker_frames().map(|[l, r]| l ^ r << 1));
    }
    out
}

#[test]
fn duke_music_and_sounds_overlap_only_in_the_speaker_signal() {
    let Some(bios) = known_bios() else {
        return;
    };
    let path = rom_dir().join(DUKE);
    if !path.exists() {
        return skip(&format!("missing {}", path.display()));
    }
    let patch = gc_enhance::patches::find("duke-nukem-3d/music-under-samples").unwrap();
    let cart = gc_core::Cart::load(&path).unwrap().with_patches(&[patch]).unwrap();
    let mut ghosts = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
    ghosts.insert_cart(0, cart.clone());
    assert!(ghosts.bus().audio().overlaps_samples());
    boot_duke_to_level1(&mut ghosts);
    let start = ghosts.save_state();
    // The same patched game without the enhancement, mixing the DAC with
    // the music by the host setting instead: only the overlap differs.
    let mut plain = System::new(bios);
    plain.insert_cart(0, cart);
    plain.load_state(&start).unwrap();
    plain.audio_mut().set_mix_dac_with_tones(true);
    assert!(!plain.bus().audio().overlaps_samples());

    // The opening voice line is cut by the first shot; with overlap it
    // finishes in the speaker signal, and nothing else changes.
    assert_eq!(duke_audio(&mut ghosts, 130), duke_audio(&mut plain, 130));
    assert!(ghosts.save_state() == plain.save_state());
    ghosts.load_state(&start).unwrap();
    plain.load_state(&start).unwrap();
    let with = duke_speaker(&mut ghosts, 130);
    let without = duke_speaker(&mut plain, 130);
    assert_eq!(with.len(), without.len());
    let added = rms(with.iter().zip(&without).map(|(a, b)| a - b));
    assert!(added > 500.0, "the cut voice should go on (RMS {added:.0})");
    // The enhanced renderer carries the ghosts too.
    let all = gc_core::audio::RenderOptions {
        band_limited: true,
        interpolate_samples: true,
        smooth_waves: true,
        stereo_width: 100,
    };
    for system in [&mut ghosts, &mut plain] {
        system.load_state(&start).unwrap();
        system.audio_mut().set_render_options(all);
    }
    let with = duke_speaker(&mut ghosts, 130);
    assert_ne!(with, duke_speaker(&mut plain, 130));

    // Sound is mixed in batches within a frame. The cut must land where the
    // game made it: stepping, which mixes after every step, sounds the same.
    ghosts.load_state(&start).unwrap();
    let stepped = duke_speaker_by(&mut ghosts, 130, |system| {
        let frame = system.frame();
        while system.frame() == frame {
            system.step();
        }
    });
    assert!(with == stepped, "a cut-off sample starts at the wrong time");
}

#[test]
fn fighting_game_sound_patches_apply_and_turn_overlap_on() {
    let Some(bios) = known_bios() else {
        return;
    };
    // Fighters MegaMix's music-and-sounds patch also mixes the music in, and
    // combines with its music-resume fix (the same edits).
    for (file, ids, mixes) in [
        (
            "Fighters MegaMix (1998) (71-739).tgc",
            &["fighters-megamix/music-resume", "fighters-megamix/music-under-samples"][..],
            true,
        ),
        (
            "Mortal Kombat Trilogy (1997) (71-711).tgc",
            &["mortal-kombat-trilogy/overlapping-sounds"][..],
            false,
        ),
    ] {
        let path = rom_dir().join(file);
        if !path.exists() {
            skip(&format!("missing {}", path.display()));
            continue;
        }
        let patches: Vec<_> = ids.iter().map(|id| gc_enhance::patches::find(id).unwrap()).collect();
        let cart = gc_core::Cart::load(&path).unwrap().with_patches(&patches).unwrap();
        let mut system = System::with_registry(bios.clone(), gc_enhance::REGISTRY);
        system.insert_cart(0, cart);
        assert!(system.bus().audio().overlaps_samples(), "{file}");
        assert_eq!(system.bus().audio().mixes_dac_with_tones(), mixes, "{file}");
    }
}
