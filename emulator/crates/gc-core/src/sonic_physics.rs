use crate::memory::RAM_SIZE;

const E1: usize = 0xE1;
const E3: usize = 0xE3;
const E4: usize = 0xE4;
const E5: usize = 0xE5;
const EA: usize = 0xEA;
const EC: usize = 0xEC;
const EE: usize = 0xEE;
const SPEED_SHOES: usize = 0x02B6;

const SCALE: i32 = 256;
const GROUND_ACCELERATION: i32 = 150;
const AIR_ACCELERATION: i32 = 300;
const FRICTION: i32 = 150;
const DECELERATION: i32 = 1600;
const MAX_SPEED: i32 = 15 * SCALE;
/// Peaks at 74 px, a little above the original jump's 72.
const JUMP_SPEED: i32 = 19 * SCALE;
const JUMP_RELEASE_SPEED: i32 = 10 * SCALE;
const GRAVITY: i32 = 700;
const WATER_GRAVITY: i32 = 350;
/// `$E4` holds the vertical delta per loop biased by `1E`; the game keeps it
/// within `00..=64`, so the delta ranges from -30 to +70 px/loop.
const VERTICAL_BIAS: i32 = 0x1E;
const VERTICAL_MAX: i32 = 0x64;
pub(crate) const MAX_RISE_SPEED: i32 = VERTICAL_BIAS * SCALE;
pub(crate) const MAX_FALL_SPEED: i32 = (VERTICAL_MAX - VERTICAL_BIAS) * SCALE;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub horizontal_velocity: i32,
    pub horizontal_position_fraction: i32,
    pub horizontal_initialized: bool,
    pub horizontal_last_emitted: u8,
    pub vertical_velocity: i32,
    pub vertical_position_fraction: i32,
    pub vertical_initialized: bool,
    pub vertical_last_emitted: u8,
}

/// Whether the current airborne arc is ours. The game writes `$E4` itself for
/// springs, damage knockback and landing; once it does, it owns the arc again.
pub(crate) fn owns_vertical(state: &State, ram: &[u8; RAM_SIZE]) -> bool {
    state.vertical_initialized && ram[E4] == state.vertical_last_emitted
}

pub(crate) fn release_vertical(state: &mut State) {
    state.vertical_initialized = false;
    state.vertical_velocity = 0;
    state.vertical_position_fraction = 0;
    state.vertical_last_emitted = 0;
}

/// Ground movement for the game's friction (`29:6850`) and acceleration
/// (`29:6871`) calls. The game picks between them from the direction of the
/// combined run speed and slope slide (`$E1` + `$E3`), so the held direction
/// and the fixed-point speed decide what actually happens here.
pub(crate) fn update_ground(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    if ram[EC] & 0x08 != 0 {
        return;
    }

    sync_horizontal(state, ram);
    release_vertical(state);

    let input = input_direction(ram[EA]);
    let velocity = state.horizontal_velocity;
    if input == 0 {
        state.horizontal_velocity = approach_zero(velocity, FRICTION);
    } else if velocity != 0 && velocity.signum() != input {
        state.horizontal_velocity = approach_zero(velocity, DECELERATION);
    } else {
        let acceleration = if ram[SPEED_SHOES] & 0x40 != 0 {
            GROUND_ACCELERATION * 2
        } else {
            GROUND_ACCELERATION
        };
        state.horizontal_velocity = accelerate(velocity, input, acceleration);
    }

    emit_horizontal(state, ram);
}

/// The slope slide (`$E5`, added to `$E3` at `29:6968`) would push Sonic
/// back down a slope while he runs up it, or slip him while standing still.
/// It is only kept when it helps the held direction.
pub(crate) fn slope_slide_hinders(ram: &[u8; RAM_SIZE]) -> bool {
    if ram[E5] & 0xFC == 0 {
        return false;
    }
    let slide = if ram[E5] & 0x80 != 0 { -1 } else { 1 };
    input_direction(ram[EA]) != slide
}

/// Drops the slide built up so far, keeping the update counter in bits 0–1.
pub(crate) fn cancel_slope_slide(ram: &mut [u8; RAM_SIZE]) {
    ram[E5] &= 0x03;
}

/// The game keeps Sonic on a tree loop path only above `$E1` speed 0x13 out
/// of its top speed 0x1F; the same share of our top speed is needed here.
pub(crate) fn loop_speed_reached(ram: &[u8; RAM_SIZE]) -> bool {
    const GAME_THRESHOLD: i32 = 0x13;
    const GAME_MAX: i32 = 0x1F;
    let speed = i32::from(ram[E1] & 0x1F) * SCALE;
    speed * GAME_MAX > GAME_THRESHOLD * MAX_SPEED
}

pub(crate) fn start_jump(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    sync_horizontal(state, ram);
    state.vertical_velocity = -JUMP_SPEED;
    state.vertical_position_fraction = 0;
    state.vertical_initialized = true;
    ram[E4] = encode_vertical(state.vertical_velocity);
    state.vertical_last_emitted = ram[E4];
}

pub(crate) fn update_air(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    sync_horizontal(state, ram);

    let direction = input_direction(ram[EA]);
    if direction != 0 {
        state.horizontal_velocity =
            accelerate(state.horizontal_velocity, direction, AIR_ACCELERATION);
    } else if (-4 * SCALE..0).contains(&state.vertical_velocity) {
        state.horizontal_velocity -= state.horizontal_velocity / 32;
    }
    emit_horizontal(state, ram);
    ram[E3] = 0;
}

pub(crate) fn update_vertical(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    if ram[EA] & 0x80 == 0 && state.vertical_velocity < -JUMP_RELEASE_SPEED {
        state.vertical_velocity = -JUMP_RELEASE_SPEED;
    }

    state.vertical_velocity += if ram[EE] & 0x20 != 0 {
        WATER_GRAVITY
    } else {
        GRAVITY
    };
    state.vertical_velocity = state
        .vertical_velocity
        .clamp(-MAX_RISE_SPEED, MAX_FALL_SPEED);

    let total = state.vertical_position_fraction + state.vertical_velocity;
    let delta = total.div_euclid(SCALE);
    state.vertical_position_fraction = total.rem_euclid(SCALE);
    let encoded = (VERTICAL_BIAS + delta).clamp(0, VERTICAL_MAX);
    if encoded != VERTICAL_BIAS + delta {
        state.vertical_position_fraction = 0;
    }
    ram[E4] = encoded as u8;
    state.vertical_last_emitted = ram[E4];
}

fn approach_zero(velocity: i32, step: i32) -> i32 {
    if velocity > 0 {
        (velocity - step).max(0)
    } else {
        (velocity + step).min(0)
    }
}

/// Speeds above the top speed that came from elsewhere (springs) are kept, but
/// input alone cannot exceed it.
fn accelerate(velocity: i32, direction: i32, acceleration: i32) -> i32 {
    let next = velocity + direction * acceleration;
    if next * direction > MAX_SPEED {
        (velocity * direction).max(MAX_SPEED) * direction
    } else {
        next
    }
}

fn sync_horizontal(state: &mut State, ram: &[u8; RAM_SIZE]) {
    let encoded = ram[E1] & 0x9F;
    if !state.horizontal_initialized || encoded != state.horizontal_last_emitted {
        let speed = i32::from(encoded & 0x1F) * SCALE;
        state.horizontal_velocity = if encoded & 0x80 != 0 { -speed } else { speed };
        state.horizontal_position_fraction = 0;
        state.horizontal_initialized = true;
    }
}

fn emit_horizontal(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    let total = state.horizontal_position_fraction + state.horizontal_velocity;
    let delta = total.div_euclid(SCALE);
    state.horizontal_position_fraction = total.rem_euclid(SCALE);
    let previous = ram[E1];
    let negative = if delta != 0 {
        delta < 0
    } else if state.horizontal_velocity != 0 {
        state.horizontal_velocity < 0
    } else {
        previous & 0x80 != 0
    };
    let flags = previous & 0x60;
    let magnitude = delta.unsigned_abs().min(0x1F) as u8;
    let emitted = flags | (u8::from(negative) << 7) | magnitude;
    ram[E1] = emitted;
    state.horizontal_last_emitted = emitted & 0x9F;
}

fn input_direction(input: u8) -> i32 {
    match input & 0x0C {
        0x04 => -1,
        0x08 => 1,
        _ => 0,
    }
}

fn encode_vertical(velocity: i32) -> u8 {
    (VERTICAL_BIAS + velocity.div_euclid(SCALE)).clamp(0, VERTICAL_MAX) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: u8 = 0x04;
    const RIGHT: u8 = 0x08;

    fn ram() -> Box<[u8; RAM_SIZE]> {
        Box::new([0; RAM_SIZE])
    }

    #[test]
    fn ground_acceleration_and_friction_keep_fractional_velocity() {
        let mut state = State::default();
        let mut ram = ram();
        ram[EA] = RIGHT;

        for _ in 0..10 {
            update_ground(&mut state, &mut ram);
        }

        assert_eq!(state.horizontal_velocity, 1500);
        assert_eq!(ram[E1] & 0x1F, 6);

        ram[EA] = 0;
        for _ in 0..10 {
            update_ground(&mut state, &mut ram);
        }

        assert_eq!(state.horizontal_velocity, 0);
        assert_eq!(ram[E1] & 0x1F, 0);
    }

    #[test]
    fn braking_does_not_reverse_the_player() {
        let mut state = State::default();
        let mut ram = ram();
        ram[E1] = 0x04;
        ram[EA] = LEFT;

        update_ground(&mut state, &mut ram);

        assert_eq!(state.horizontal_velocity, 0);
        assert_eq!(ram[E1] & 0x1F, 0);
        assert_eq!(ram[E1] & 0x80, 0);
    }

    #[test]
    fn ground_acceleration_follows_held_direction_from_rest() {
        let mut state = State::default();
        let mut ram = ram();
        // Stopped after moving left, then Right held: the stale direction bit
        // must not decide which way Sonic accelerates.
        ram[E1] = 0x80;
        ram[EA] = RIGHT;

        for _ in 0..4 {
            update_ground(&mut state, &mut ram);
        }

        assert_eq!(state.horizontal_velocity, 4 * GROUND_ACCELERATION);
        assert_eq!(ram[E1] & 0x80, 0);
        assert_ne!(ram[E1] & 0x1F, 0);
    }

    #[test]
    fn ground_acceleration_applies_on_slopes() {
        let mut state = State::default();
        let mut ram = ram();
        ram[EE] = 0x07;
        ram[EA] = LEFT;

        for _ in 0..4 {
            update_ground(&mut state, &mut ram);
        }

        assert_eq!(state.horizontal_velocity, -4 * GROUND_ACCELERATION);
        assert_eq!(ram[E1] & 0x80, 0x80);
    }

    #[test]
    fn held_direction_keeps_accelerating_when_the_slide_reverses_net_motion() {
        let mut state = State {
            horizontal_velocity: 2 * SCALE,
            horizontal_initialized: true,
            horizontal_last_emitted: 2,
            ..Default::default()
        };
        let mut ram = ram();
        ram[E1] = 2;
        // The slope slide outweighs the run speed, so the game marks Sonic as
        // moving left and calls its friction routine while Right is held.
        ram[EC] = 0x10;
        ram[EA] = RIGHT;

        update_ground(&mut state, &mut ram);

        assert_eq!(state.horizontal_velocity, 2 * SCALE + GROUND_ACCELERATION);
    }

    #[test]
    fn slope_slide_is_kept_only_when_it_helps_the_held_direction() {
        let mut ram = ram();
        ram[E5] = 0x25; // slide right, counter 1
        ram[EA] = LEFT;
        assert!(slope_slide_hinders(&ram));
        ram[EA] = 0;
        assert!(slope_slide_hinders(&ram));
        ram[EA] = RIGHT;
        assert!(!slope_slide_hinders(&ram));

        ram[E5] = 0x90; // slide left
        assert!(slope_slide_hinders(&ram));
        ram[EA] = LEFT;
        assert!(!slope_slide_hinders(&ram));

        ram[E5] = 0x25;
        cancel_slope_slide(&mut ram);
        assert_eq!(ram[E5], 0x01);
        ram[EA] = 0;
        assert!(!slope_slide_hinders(&ram));
    }

    #[test]
    fn input_cannot_exceed_top_speed_but_launch_speed_is_kept() {
        let mut state = State::default();
        let mut ram = ram();
        ram[EA] = RIGHT;
        for _ in 0..100 {
            update_ground(&mut state, &mut ram);
        }
        assert_eq!(state.horizontal_velocity, MAX_SPEED);

        let mut state = State::default();
        ram[E1] = 0x1F;
        update_ground(&mut state, &mut ram);
        assert_eq!(state.horizontal_velocity, 0x1F * SCALE);
    }

    #[test]
    fn jump_release_caps_upward_velocity_and_gravity_changes_it_smoothly() {
        let mut state = State::default();
        let mut ram = ram();
        ram[EA] = 0x80 | RIGHT;

        start_jump(&mut state, &mut ram);
        assert_eq!(i32::from(ram[E4]), VERTICAL_BIAS - JUMP_SPEED / SCALE);

        update_vertical(&mut state, &mut ram);
        assert_eq!(state.vertical_velocity, -JUMP_SPEED + GRAVITY);

        ram[EA] = 0;
        update_vertical(&mut state, &mut ram);
        assert_eq!(state.vertical_velocity, -JUMP_RELEASE_SPEED + GRAVITY);
    }

    #[test]
    fn fall_speed_is_capped_at_the_games_limit() {
        let mut state = State::default();
        let mut ram = ram();
        start_jump(&mut state, &mut ram);

        for _ in 0..200 {
            update_vertical(&mut state, &mut ram);
        }

        assert_eq!(state.vertical_velocity, MAX_FALL_SPEED);
        assert_eq!(ram[E4], 0x64);
        assert!(owns_vertical(&state, &ram));
    }

    #[test]
    fn game_written_vertical_speed_releases_the_arc() {
        let mut state = State::default();
        let mut ram = ram();
        start_jump(&mut state, &mut ram);
        update_vertical(&mut state, &mut ram);
        assert!(owns_vertical(&state, &ram));

        // A spring launch at 29:7810.
        ram[E4] = 0xE2;
        assert!(!owns_vertical(&state, &ram));
    }

    #[test]
    fn air_control_emits_horizontal_speed_without_legacy_adjustment() {
        let mut state = State::default();
        let mut ram = ram();
        ram[E1] = 5;
        ram[EA] = RIGHT;
        ram[EC] = 0x08;
        ram[E3] = 7;

        update_air(&mut state, &mut ram);

        assert_eq!(state.horizontal_velocity, 1580);
        assert_eq!(ram[E3], 0);
        assert_eq!(ram[E1] & 0x1F, 6);
    }

    #[test]
    fn air_control_reads_the_held_direction() {
        let mut state = State::default();
        let mut ram = ram();
        ram[E1] = 5;
        ram[EA] = LEFT;
        // `$EB` is not the held input; the game leaves it at 48 in play.
        ram[0xEB] = 0x48;
        ram[EC] = 0x08;

        update_air(&mut state, &mut ram);

        assert_eq!(state.horizontal_velocity, 5 * SCALE - AIR_ACCELERATION);
    }

    #[test]
    fn air_momentum_is_preserved_when_direction_is_released() {
        let mut state = State {
            horizontal_velocity: 5 * SCALE,
            horizontal_initialized: true,
            horizontal_last_emitted: 5,
            vertical_initialized: true,
            ..Default::default()
        };
        let mut ram = ram();
        ram[E1] = 5;
        ram[EC] = 0x08;

        update_air(&mut state, &mut ram);

        assert_eq!(state.horizontal_velocity, 5 * SCALE);
        assert_eq!(ram[E1] & 0x1F, 5);
    }

    #[test]
    fn loop_speed_is_scaled_to_our_top_speed() {
        let mut ram = ram();
        ram[E1] = 0x80 | 9;
        assert!(!loop_speed_reached(&ram));
        ram[E1] = 0x80 | 10;
        assert!(loop_speed_reached(&ram));
        ram[E1] = (MAX_SPEED / SCALE) as u8;
        assert!(loop_speed_reached(&ram));
    }
}
