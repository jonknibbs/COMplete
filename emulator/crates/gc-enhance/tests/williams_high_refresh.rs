//! ROM tests of the Williams Arcade Classics high-refresh enhancement
//! (Defender, Joust, Sinistar): states saved mid-render replay.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;
use gc_core::{Cart, StopReason, System, button};

mod high_refresh_common;
use high_refresh_common::*;

/// States saved in each phase of an extra render (drawing, inside the flip,
/// and with `after`, drawing after the flip) replay identically, and
/// switching the patch off mid-render finishes the render as the patch does.
fn assert_williams_mid_render_states_replay(
    stock: &System,
    cart: &Cart,
    patch: &str,
    buttons: u16,
    after: bool,
) {
    let (mut system, patched, fresh) = williams_patched(stock, cart, patch, buttons);
    let playing = system.save_state();
    assert_mid_draw_only_state_replays(&mut system, &fresh);
    for (phase_after, label) in [(false, "inside the flip"), (true, "after the flip")] {
        if phase_after && !after {
            continue;
        }
        let mut system = fresh();
        system.load_state(&playing).unwrap();
        step_into_extra_flip(&mut system, phase_after);
        assert_state_replays(&mut system, &fresh, label);
    }
    let mut system = fresh();
    system.load_state(&playing).unwrap();
    assert_patch_off_mid_render_finishes_it(&mut system, &fresh, &patched, cart);
}

#[test]
fn williams_defender_high_refresh_state_saved_mid_render_replays() {
    // williams-select + williams-defender-play.
    let Some((stock, cart)) = williams_route(
        3440,
        &[],
        &[(2350, button::LEFT), (2600, button::LEFT), (2900, button::A), (3250, button::A)],
    ) else {
        return;
    };
    // The render clears the back page after its flip: all three phases.
    let patch = "williams-arcade-classics/defender-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, true);
}

#[test]
fn williams_joust_high_refresh_state_saved_mid_render_replays() {
    // williams-select + williams-joust-play.
    let Some((stock, cart)) = williams_route(2940, &[(2350, 25, 50)], &[(2700, button::A)]) else {
        return;
    };
    // The block draws the HUD after its flip: all three phases.
    let patch = "williams-arcade-classics/joust-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, true);
}

fn sinistar_route() -> Option<(System, Cart)> {
    // williams-select + williams-sinistar-play.
    williams_route(3190, &[(2350, 170, 50)], &[(2700, button::A), (2990, button::A)])
}

#[test]
fn williams_sinistar_high_refresh_state_saved_mid_render_replays() {
    let Some((stock, cart)) = sinistar_route() else {
        return;
    };
    // The flip is the render's last call, so there is no post-flip phase.
    let patch = "williams-arcade-classics/sinistar-high-refresh";
    assert_williams_mid_render_states_replay(&stock, &cart, patch, button::RIGHT, false);
}

/// Sinistar's own render does not flip (an extra render straight after it is
/// shown instead): a state saved as that flip is skipped replays, and
/// switching the patch off there leaves a game that still flips pages.
#[test]
fn williams_sinistar_hidden_native_flip_state_replays() {
    let Some((stock, cart)) = sinistar_route() else {
        return;
    };
    let patch = "williams-arcade-classics/sinistar-high-refresh";
    let (mut system, _, fresh) = williams_patched(&stock, &cart, patch, button::RIGHT);
    // 84:6E0F `call $4950` in a native render (no undo log).
    let at_native_flip = |system: &System| {
        system.cpu().pc == 0x6E0F && !system.bus().undo_recording()
    };
    let mut found = false;
    for _ in 0..4_000_000 {
        system.step();
        if at_native_flip(&system) {
            found = true;
            break;
        }
    }
    assert!(found, "no native render reached its flip");
    let page = system.bus().ram()[0x94] & 1;
    let state = system.save_state();
    system.step();
    assert_ne!(system.cpu().pc, FLIP_SERVICE, "the native flip was not skipped");
    assert_eq!(system.bus().ram()[0x94] & 1, page, "the page flipped");
    let mut restored = fresh();
    restored.load_state(&state).unwrap();
    restored.step();
    assert_eq!(restored.cpu().pc, system.cpu().pc, "the restored run did not skip it");
    let mut system = fresh();
    system.load_state(&state).unwrap();
    assert_state_replays(&mut system, &fresh, "at the hidden flip");
    // Patch off right there: the game carries on flipping on its own.
    let mut off = fresh();
    off.load_state(&state).unwrap();
    off.insert_cart(0, cart.clone());
    assert!(off.patch_overclock().is_none(), "the patch is still on");
    let mut flips = 0;
    let mut page = off.bus().ram()[0x94] & 1;
    for _ in 0..120 {
        assert_eq!(off.run_frame(), StopReason::Done);
        let now = off.bus().ram()[0x94] & 1;
        flips += usize::from(now != page);
        page = now;
    }
    // Stock flips about 20 times a second.
    assert!(flips >= 30, "only {flips} flips in 120 vblanks with the patch off");
}
