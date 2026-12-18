//! Duke Nukem 3D touch aiming (emulator-only input remap).
//!
//! Duke shoots ahead with A, right with B and left with C. During gameplay
//! (mode byte `$BE` = `03`) the game never reads the touch screen, so this
//! turns a touch into a fire button: the left third of the screen holds C,
//! the middle A and the right third B, for as long as the stylus is down
//! (a held fire button repeats, as on the pad). The game checks fire only at
//! its player update, about every 7 vblanks, so a touch released before a
//! shot started keeps its button held until one does (the shot state `$C8`
//! gets a non-zero animation step) or [`MAX_HOLD`] vblanks pass; once a shot
//! has started, release lets go at once, as holding on would let the game's
//! auto-repeat fire a second shot.
//! In gameplay the touch itself is hidden from the game; elsewhere (menus,
//! pause, dialogs) taps pass through unchanged. See
//! `docs/duke-nukem-3d-design.md`.

use gc_core::enhance::{Enhancement, StateSection, VblankCtx};
use gc_core::{InputMap, button};

use super::{GAMEPLAY, MODE};
use crate::state_io::Reader;

/// Enhancement id of the touch-aiming patch.
pub const ID: &str = "duke-nukem-3d/touch-aim";
const STATE_TAG: &str = "duke-touch-aim";

/// Shot state: the low nibble is the shot's animation step, 0 when none is
/// in progress.
const SHOT: usize = 0xC8;
/// Vblanks a tap holds its button at most when no shot can start (as while
/// the gun reloads): three player updates.
const MAX_HOLD: u8 = 21;

/// Fire buttons, by touch-grid third: left, ahead, right.
const FIRE: [u16; 3] = [button::C, button::A, button::B];

/// The fire button for a touch in grid `column` (0-12): columns 0-3 are the
/// left third of the screen, 4-8 the middle, 9-12 the right.
fn fire_button(column: u8) -> u16 {
    FIRE[match column {
        0..=3 => 0,
        4..=8 => 1,
        _ => 2,
    }]
}

/// A fire button held for a touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    fire: u16,
    /// Vblanks since the touch began.
    age: u8,
    /// No shot has been animating at some vblank since the touch began, so
    /// a shot seen now is a new one.
    armed: bool,
    /// A new shot has started since the touch began: on release the button
    /// goes at once (holding on would let auto-repeat fire again).
    fired: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TouchAim {
    /// The last vblank was in gameplay.
    in_play: bool,
    held: Option<Held>,
}

impl TouchAim {
    fn encode(&self) -> Vec<u8> {
        let Some(held) = self.held else {
            return vec![u8::from(self.in_play), 0, 0, 0, 0];
        };
        // The button as 1-3, its place in `FIRE`.
        let fire = FIRE
            .iter()
            .position(|&b| b == held.fire)
            .map_or(0, |i| i + 1);
        vec![
            u8::from(self.in_play),
            u8::try_from(fire).unwrap_or(0),
            held.age,
            u8::from(held.armed),
            u8::from(held.fired),
        ]
    }

    fn decode(data: &[u8]) -> Option<TouchAim> {
        let mut r = Reader(data);
        let in_play = r.flag()?;
        let (fire, age, armed, fired) = (r.u8()?, r.u8()?, r.flag()?, r.flag()?);
        if !r.0.is_empty() {
            return None;
        }
        let held = match fire {
            0 if age == 0 && !armed && !fired => None,
            1..=3 => Some(Held {
                fire: FIRE[usize::from(fire) - 1],
                age,
                armed,
                fired,
            }),
            _ => return None,
        };
        Some(TouchAim { in_play, held })
    }

    fn own_section(sections: &[StateSection]) -> Option<&StateSection> {
        sections.iter().find(|s| s.tag == STATE_TAG)
    }
}

impl Enhancement for TouchAim {
    fn id(&self) -> &'static str {
        ID
    }

    fn at_vblank(&mut self, ctx: &VblankCtx) {
        let (ram, input) = (ctx.ram, ctx.input);
        self.in_play = ram[MODE] == GAMEPLAY;
        if !self.in_play {
            self.held = None;
            return;
        }
        let shooting = ram[SHOT] & 0x0F != 0;
        // What this vblank's shot state says about the touch so far.
        let held = self.held.map(|held| Held {
            fired: held.fired || (held.armed && shooting),
            armed: held.armed || !shooting,
            ..held
        });
        let touched = input.stylus.map(|(column, _)| fire_button(column));
        self.held = match (touched, held) {
            (Some(fire), Some(held)) if fire == held.fire => Some(Held {
                age: held.age.saturating_add(1),
                ..held
            }),
            (Some(fire), _) => Some(Held {
                fire,
                age: 0,
                armed: !shooting,
                fired: false,
            }),
            // Released: hold on until a shot is taken.
            (None, Some(held)) if !held.fired && held.age < MAX_HOLD - 1 => Some(Held {
                age: held.age + 1,
                ..held
            }),
            (None, _) => None,
        };
    }

    fn input_map(&self) -> InputMap {
        InputMap {
            hold: self.held.map_or(0, |held| held.fire),
            hide_stylus: self.in_play,
        }
    }

    fn reset(&mut self) {
        *self = TouchAim::default();
    }

    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((STATE_TAG, self.encode()))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(STATE_TAG)
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        _frame: u64,
        _cycles: u64,
    ) -> Result<(), String> {
        match Self::own_section(sections) {
            Some(section) if Self::decode(&section.data).is_none() => {
                Err(format!("{STATE_TAG}: damaged section"))
            }
            _ => Ok(()),
        }
    }

    fn load_state(&mut self, sections: &[StateSection], _frame: u64, _cycles: u64) {
        *self = Self::own_section(sections)
            .and_then(|s| Self::decode(&s.data))
            .unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::InputState;
    use gc_core::bus::RAM_SIZE;

    fn gameplay() -> Box<[u8; RAM_SIZE]> {
        let mut ram = Box::new([0; RAM_SIZE]);
        ram[MODE] = GAMEPLAY;
        ram[SHOT] = 0x10; // pistol, no shot
        ram
    }

    fn vblank<'a>(ram: &'a [u8; RAM_SIZE], input: &'a InputState) -> VblankCtx<'a> {
        VblankCtx {
            ram,
            input,
            rom: None,
        }
    }

    fn touch(column: u8) -> InputState {
        InputState {
            buttons: 0,
            stylus: Some((column, 4)),
        }
    }

    const RELEASED: InputState = InputState {
        buttons: 0,
        stylus: None,
    };

    #[test]
    fn thirds_of_the_screen_fire_left_ahead_and_right() {
        let ram = gameplay();
        for (column, fire) in [
            (0, button::C),
            (3, button::C),
            (4, button::A),
            (8, button::A),
            (9, button::B),
            (12, button::B),
        ] {
            let mut aim = TouchAim::default();
            aim.at_vblank(&vblank(&ram, &touch(column)));
            assert_eq!(
                aim.input_map(),
                InputMap {
                    hold: fire,
                    hide_stylus: true
                },
                "column {column}"
            );
        }
    }

    #[test]
    fn a_tap_is_held_until_its_shot_starts() {
        let mut ram = gameplay();
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(6)));
        for _ in 0..5 {
            aim.at_vblank(&vblank(&ram, &RELEASED));
            assert_eq!(aim.input_map().hold, button::A);
        }
        ram[SHOT] = 0x12;
        aim.at_vblank(&vblank(&ram, &RELEASED));
        assert_eq!(aim.input_map().hold, 0, "released once the shot started");
    }

    #[test]
    fn a_touch_whose_shot_has_ended_releases_with_the_stylus() {
        let mut ram = gameplay();
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(6)));
        ram[SHOT] = 0x12;
        aim.at_vblank(&vblank(&ram, &touch(6)));
        ram[SHOT] = 0x10;
        aim.at_vblank(&vblank(&ram, &touch(6)));
        aim.at_vblank(&vblank(&ram, &RELEASED));
        assert_eq!(aim.input_map().hold, 0, "no second shot");
    }

    #[test]
    fn a_shot_already_animating_does_not_release_a_tap() {
        let mut ram = gameplay();
        ram[SHOT] = 0x13;
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(11)));
        aim.at_vblank(&vblank(&ram, &RELEASED));
        assert_eq!(
            aim.input_map().hold,
            button::B,
            "the old shot is still going"
        );
        ram[SHOT] = 0x10;
        aim.at_vblank(&vblank(&ram, &RELEASED));
        ram[SHOT] = 0x92;
        aim.at_vblank(&vblank(&ram, &RELEASED));
        assert_eq!(aim.input_map().hold, 0, "the new shot started");
    }

    #[test]
    fn a_tap_that_cannot_fire_is_dropped() {
        let ram = gameplay();
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(6)));
        let mut held = 0;
        while aim.input_map().hold == button::A {
            held += 1;
            assert!(held <= MAX_HOLD, "never released");
            aim.at_vblank(&vblank(&ram, &RELEASED));
        }
        assert_eq!(held, MAX_HOLD, "vblanks held");
    }

    #[test]
    fn a_long_touch_releases_with_the_stylus() {
        let mut ram = gameplay();
        let mut aim = TouchAim::default();
        for _ in 0..40 {
            aim.at_vblank(&vblank(&ram, &touch(1)));
        }
        ram[SHOT] = 0x52;
        aim.at_vblank(&vblank(&ram, &touch(1)));
        assert_eq!(aim.input_map().hold, button::C);
        aim.at_vblank(&vblank(&ram, &RELEASED));
        assert_eq!(aim.input_map().hold, 0);
    }

    #[test]
    fn outside_gameplay_touches_pass_through() {
        let mut ram = gameplay();
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(6)));
        ram[MODE] = 0x07; // pause
        aim.at_vblank(&vblank(&ram, &touch(6)));
        assert_eq!(aim.input_map(), InputMap::default());
    }

    #[test]
    fn state_round_trips() {
        let ram = gameplay();
        let mut aim = TouchAim::default();
        aim.at_vblank(&vblank(&ram, &touch(11)));
        aim.at_vblank(&vblank(&ram, &RELEASED));
        let (_, data) = aim.save_state().unwrap();
        assert_eq!(TouchAim::decode(&data), Some(aim));
        assert_eq!(
            TouchAim::decode(&[0, 0, 1, 0, 0]),
            None,
            "no button but an age"
        );
        assert_eq!(TouchAim::decode(&[0, 4, 0, 0, 0]), None, "no such button");
        assert_eq!(TouchAim::decode(&[0, 1, 0, 2, 0]), None, "not a flag");
        assert_eq!(TouchAim::decode(&[]), None, "empty");
        assert_eq!(TouchAim::decode(&data[..4]), None, "truncated");
        assert_eq!(
            TouchAim::decode(&[data.as_slice(), &[0]].concat()),
            None,
            "too long"
        );
    }
}
