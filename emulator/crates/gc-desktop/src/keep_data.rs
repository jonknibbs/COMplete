//! The BIOS's question about saved data at power-on.
//!
//! When battery RAM holds data, both the original and the open BIOS ask
//! whether to keep it (A) or clear it (B). On the console that is rare: Power
//! only puts it to sleep. Here every start is a power-on, so unless the
//! player wants the question, the app answers A in frames it never shows.

use gc_core::System;
use gc_core::bus::button;

/// The question is on the screen, drawn in full, after this many frames.
const ASKED_BY: u64 = 5;
/// It then stays as it is, unlike a start-up picture that moves.
const STILL_FRAMES: u64 = 3;
/// Frames after which to leave the question to the player.
const GIVE_UP: u64 = 60;
/// A is down for the first frames of every so many: the open BIOS first
/// waits for a moment with no key down.
const PRESS_EVERY: u64 = 8;
const PRESS_FRAMES: u64 = 3;

/// On a machine that was just powered on or reset: runs the frames in which
/// the BIOS asks about saved data, and answers "keep". Returns whether it
/// did. It runs nothing with no data, nor with breakpoints or write watches
/// set, which hidden frames would run past.
pub(crate) fn answer(system: &mut System) -> bool {
    if !(system.battery_ram() && system.battery_ram_signed())
        || !system.breakpoints().is_empty()
        || !system.write_watches().is_empty()
    {
        return false;
    }
    let buttons = std::mem::take(&mut system.input_mut().buttons);
    let answered = press_keep(system);
    system.input_mut().buttons = buttons;
    system.audio_mut().clear_samples();
    answered
}

fn press_keep(system: &mut System) -> bool {
    for _ in 0..ASKED_BY {
        system.run_frame();
    }
    let question = *system.framebuffer();
    if question.iter().all(|pen| *pen == question[0]) {
        return false;
    }
    for _ in 0..STILL_FRAMES {
        system.run_frame();
        if *system.framebuffer() != question {
            return false;
        }
    }
    for frame in 0..GIVE_UP - ASKED_BY - STILL_FRAMES {
        let press = frame % PRESS_EVERY < PRESS_FRAMES;
        system.input_mut().buttons = if press { button::A } else { 0 };
        system.run_frame();
        // Nothing else changes the screen while the BIOS waits.
        if *system.framebuffer() != question {
            return true;
        }
    }
    false
}
