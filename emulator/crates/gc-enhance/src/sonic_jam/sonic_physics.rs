use gc_core::memory::RAM_SIZE;

const E1: usize = 0xE1;
const E3: usize = 0xE3;
const E4: usize = 0xE4;
const E5: usize = 0xE5;
const EA: usize = 0xEA;
const EC: usize = 0xEC;
const EE: usize = 0xEE;
const SPEED_SHOES: usize = 0x02B6;

pub(crate) const SCALE: i32 = 256;
const GROUND_ACCELERATION: i32 = 150;
const AIR_ACCELERATION: i32 = 300;
const FRICTION: i32 = 150;
const DECELERATION: i32 = 1600;
const MAX_SPEED: i32 = 15 * SCALE;
const SPIN_DASH_SPEED: i32 = 30 * SCALE;
const ROLL_FRICTION: i32 = FRICTION / 2;
const ROLL_DECELERATION: i32 = DECELERATION / 4;
/// Peaks at about 78 px, a little above the original jump's 72.
const JUMP_SPEED: i32 = 19 * SCALE + SCALE / 2;
const JUMP_RELEASE_SPEED: i32 = 10 * SCALE;
const GRAVITY: i32 = 700;
/// Gravity while `$EE` bit 5 is set. The game adds 7 there instead of 8
/// (`29:69DA` `dec $E4` before `69DC` `add $E4, #8`), so keep that ratio.
const WATER_GRAVITY: i32 = GRAVITY * 7 / 8;
/// `$E4` holds the vertical delta per loop biased by `1E`; the game keeps it
/// within `00..=64`, so the delta ranges from -30 to +70 px/loop.
const VERTICAL_BIAS: i32 = 0x1E;
const VERTICAL_MAX: i32 = 0x64;
pub(crate) const MAX_RISE_SPEED: i32 = VERTICAL_BIAS * SCALE;
pub(crate) const MAX_FALL_SPEED: i32 = (VERTICAL_MAX - VERTICAL_BIAS) * SCALE;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct State {
    pub horizontal_velocity: i32,
    pub horizontal_velocity_remainder: i32,
    pub horizontal_position_fraction: i32,
    pub horizontal_initialized: bool,
    pub horizontal_last_emitted: u8,
    pub vertical_velocity: i32,
    pub vertical_velocity_remainder: i32,
    pub vertical_position_fraction: i32,
    pub vertical_initialized: bool,
    pub vertical_last_emitted: u8,
}

pub(crate) const NATIVE_STEP_FRAMES: u64 = 5;
pub(crate) const TIMESTEP_DENOMINATOR: u64 =
    gc_core::system::CPU_HZ * 1_000_000 * NATIVE_STEP_FRAMES;
pub(crate) const MAX_TIMESTEP: i32 = 2 * SCALE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timing {
    pub last_update_cycles: Option<u64>,
    pub timestep: i32,
    pub timestep_remainder: u64,
    pub last_animation_frame: Option<u64>,
    pub native_tick: bool,
    pub horizontal_fraction: i32,
    pub vertical_fraction: i32,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            last_update_cycles: None,
            timestep: SCALE / NATIVE_STEP_FRAMES as i32,
            timestep_remainder: 0,
            last_animation_frame: None,
            native_tick: true,
            horizontal_fraction: 0,
            vertical_fraction: 0,
        }
    }
}

impl Timing {
    pub fn begin_step(&mut self, cycles: u64) {
        if let Some(last) = self.last_update_cycles {
            let total = u128::from(cycles.saturating_sub(last))
                * u128::from(gc_core::system::REFRESH_UHZ)
                * SCALE as u128
                + u128::from(self.timestep_remainder);
            self.timestep =
                (total / u128::from(TIMESTEP_DENOMINATOR)).min(MAX_TIMESTEP as u128) as i32;
            self.timestep_remainder = (total % u128::from(TIMESTEP_DENOMINATOR)) as u64;
        }
        self.last_update_cycles = Some(cycles);
    }

    pub fn animation_due(&self, frame: u64) -> bool {
        self.last_animation_frame
            .is_none_or(|last| frame.saturating_sub(last) >= NATIVE_STEP_FRAMES)
    }

    pub fn horizontal_delta(&mut self, velocity: i32) -> i32 {
        integrate(velocity, self.timestep, &mut self.horizontal_fraction)
    }

    pub fn vertical_delta(&mut self, velocity: i32) -> i32 {
        integrate(velocity, self.timestep, &mut self.vertical_fraction)
    }
}

fn integrate(velocity: i32, timestep: i32, fraction: &mut i32) -> i32 {
    let total = *fraction + velocity * timestep / SCALE;
    let delta = total.div_euclid(SCALE);
    *fraction = total.rem_euclid(SCALE);
    delta
}

fn scaled_step(value: i32, timestep: i32, remainder: &mut i32) -> i32 {
    let total = value * timestep + *remainder;
    let result = total.div_euclid(SCALE);
    *remainder = total.rem_euclid(SCALE);
    result
}

/// Whether the current airborne arc is ours. The game writes `$E4` itself for
/// springs, damage knockback and landing; once it does, it owns the arc again.
pub(crate) fn owns_vertical(state: &State, ram: &[u8; RAM_SIZE]) -> bool {
    state.vertical_initialized && ram[E4] == state.vertical_last_emitted
}

pub(crate) fn release_vertical(state: &mut State) {
    state.vertical_initialized = false;
    state.vertical_velocity = 0;
    state.vertical_velocity_remainder = 0;
    state.vertical_position_fraction = 0;
    state.vertical_last_emitted = 0;
}

/// Ground movement for the game's friction (`29:6850`) and acceleration
/// (`29:6871`) calls. The game picks between them from the direction of the
/// combined run speed and slope slide (`$E1` + `$E3`), so the held direction
/// and the fixed-point speed decide what actually happens here.
#[cfg(test)]
pub(crate) fn update_ground(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    update_ground_scaled(state, ram, SCALE);
}

pub(crate) fn update_ground_scaled(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    if update_ground_velocity(state, ram, timestep) {
        emit_horizontal(state, ram, timestep);
    }
}

pub(crate) fn update_ground_substep(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    if update_ground_velocity(state, ram, timestep) {
        emit_horizontal_velocity(state, ram);
    }
}

pub(crate) fn start_spin_dash(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    sync_horizontal(state, ram);
    release_vertical(state);
    let direction = if ram[EC] & 0x04 != 0 { -1 } else { 1 };
    state.horizontal_velocity =
        (state.horizontal_velocity * direction).max(SPIN_DASH_SPEED) * direction;
    state.horizontal_velocity_remainder = 0;
    state.horizontal_position_fraction = 0;
    emit_horizontal_velocity(state, ram);
}

pub(crate) fn update_roll_scaled(
    state: &mut State,
    ram: &mut [u8; RAM_SIZE],
    timestep: i32,
    substep: bool,
) {
    sync_horizontal(state, ram);
    release_vertical(state);
    let direction = input_direction(ram[EA]);
    let braking = direction != 0 && direction != state.horizontal_velocity.signum();
    let friction = scaled_step(
        if braking {
            ROLL_DECELERATION
        } else {
            ROLL_FRICTION
        },
        timestep,
        &mut state.horizontal_velocity_remainder,
    );
    state.horizontal_velocity = approach_zero(state.horizontal_velocity, friction);
    if substep {
        emit_horizontal_velocity(state, ram);
    } else {
        emit_horizontal(state, ram, timestep);
    }
}

fn update_ground_velocity(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) -> bool {
    if ram[EC] & 0x08 != 0 {
        return false;
    }

    sync_horizontal(state, ram);
    release_vertical(state);

    let input = input_direction(ram[EA]);
    let velocity = state.horizontal_velocity;
    if input == 0 {
        let friction = scaled_step(FRICTION, timestep, &mut state.horizontal_velocity_remainder);
        state.horizontal_velocity = approach_zero(velocity, friction);
    } else if velocity != 0 && velocity.signum() != input {
        let deceleration = scaled_step(
            DECELERATION,
            timestep,
            &mut state.horizontal_velocity_remainder,
        );
        state.horizontal_velocity = approach_zero(velocity, deceleration);
    } else {
        let acceleration = if ram[SPEED_SHOES] & 0x40 != 0 {
            GROUND_ACCELERATION * 2
        } else {
            GROUND_ACCELERATION
        };
        let acceleration = scaled_step(
            acceleration,
            timestep,
            &mut state.horizontal_velocity_remainder,
        );
        state.horizontal_velocity = accelerate(velocity, input, acceleration);
    }

    true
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

/// Extra launch speed for the game's own spin dash under high refresh, in
/// percent (its table launches at 20 of the 31 speed units).
const SPIN_DASH_LAUNCH_BOOST: u32 = 120;

/// Extra upward speed for the game's springs under high refresh, in percent of
/// the ROM's launch velocity. Height grows with the square of speed, so 110%
/// gives roughly a fifth more height.
const SPRING_LAUNCH_BOOST: i32 = 110;

/// Scales a spring's `$E4` launch velocity (signed, negative is upward).
pub(crate) fn boost_spring_launch(value: u8) -> u8 {
    let velocity = i32::from(value as i8) * SPRING_LAUNCH_BOOST / 100;
    velocity as i8 as u8
}

/// Raises the speed bits (0-4) of a `$E1` launch value, keeping its flags.
pub(crate) fn boost_spin_dash_launch(value: u8) -> u8 {
    let speed = u32::from(value & 0x1F) * SPIN_DASH_LAUNCH_BOOST / 100;
    (value & 0xE0) | speed.min(0x1F) as u8
}

pub(crate) fn start_jump(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    sync_horizontal(state, ram);
    state.vertical_velocity = -JUMP_SPEED;
    state.vertical_velocity_remainder = 0;
    state.vertical_position_fraction = 0;
    state.vertical_initialized = true;
    ram[E4] = encode_vertical(state.vertical_velocity);
    state.vertical_last_emitted = ram[E4];
}

/// Extra launch speed for Sonic's jump under high refresh, in percent. Peak
/// height grows with the square of speed, so 105% adds about a tenth.
const HIGH_REFRESH_JUMP_BOOST: i32 = 105;

/// `start_jump` with the high-refresh launch speed.
pub(crate) fn start_boosted_jump(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    start_jump(state, ram);
    state.vertical_velocity = -(JUMP_SPEED * HIGH_REFRESH_JUMP_BOOST / 100);
    ram[E4] = encode_vertical(state.vertical_velocity);
    state.vertical_last_emitted = ram[E4];
}

#[cfg(test)]
pub(crate) fn update_air(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    update_air_scaled(state, ram, SCALE);
}

pub(crate) fn update_air_scaled(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    update_air_velocity(state, ram, timestep);
    emit_horizontal(state, ram, timestep);
    ram[E3] = 0;
}

pub(crate) fn update_air_substep(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    update_air_velocity(state, ram, timestep);
    emit_horizontal_velocity(state, ram);
    ram[E3] = 0;
}

fn update_air_velocity(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    sync_horizontal(state, ram);

    let direction = input_direction(ram[EA]);
    if direction != 0 {
        let acceleration = scaled_step(
            AIR_ACCELERATION,
            timestep,
            &mut state.horizontal_velocity_remainder,
        );
        state.horizontal_velocity = accelerate(state.horizontal_velocity, direction, acceleration);
    } else if (-4 * SCALE..0).contains(&state.vertical_velocity) {
        state.horizontal_velocity -= state.horizontal_velocity * timestep / (32 * SCALE);
    }
}

#[cfg(test)]
pub(crate) fn update_vertical(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    update_vertical_scaled(state, ram, SCALE);
}

pub(crate) fn update_vertical_scaled(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    update_vertical_velocity(state, ram, timestep);
    let delta = integrate(
        state.vertical_velocity,
        timestep,
        &mut state.vertical_position_fraction,
    );
    let encoded = (VERTICAL_BIAS + delta).clamp(0, VERTICAL_MAX);
    if encoded != VERTICAL_BIAS + delta {
        state.vertical_position_fraction = 0;
    }
    ram[E4] = encoded as u8;
    state.vertical_last_emitted = ram[E4];
}

pub(crate) fn update_vertical_substep(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    update_vertical_velocity(state, ram, timestep);
    ram[E4] = encode_vertical(state.vertical_velocity);
    state.vertical_last_emitted = ram[E4];
}

fn update_vertical_velocity(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    if ram[EA] & 0x80 == 0 && state.vertical_velocity < -JUMP_RELEASE_SPEED {
        state.vertical_velocity = -JUMP_RELEASE_SPEED;
        state.vertical_velocity_remainder = 0;
    }

    let gravity = if ram[EE] & 0x20 != 0 {
        WATER_GRAVITY
    } else {
        GRAVITY
    };
    state.vertical_velocity +=
        scaled_step(gravity, timestep, &mut state.vertical_velocity_remainder);
    state.vertical_velocity = state
        .vertical_velocity
        .clamp(-MAX_RISE_SPEED, MAX_FALL_SPEED);
}

pub(crate) fn horizontal_velocity(state: &mut State, ram: &[u8; RAM_SIZE], delta: i8) -> i32 {
    sync_horizontal(state, ram);
    let speed = i32::from(ram[E1] & 0x1F);
    let speed = if ram[E1] & 0x80 != 0 { -speed } else { speed };
    state.horizontal_velocity + (i32::from(delta) - speed) * SCALE
}

pub(crate) fn vertical_velocity(state: &State, ram: &[u8; RAM_SIZE], delta: i8) -> i32 {
    if owns_vertical(state, ram) {
        state.vertical_velocity + (i32::from(delta) - (i32::from(ram[E4]) - VERTICAL_BIAS)) * SCALE
    } else {
        i32::from(delta) * SCALE
    }
}

fn emit_horizontal_velocity(state: &mut State, ram: &mut [u8; RAM_SIZE]) {
    let velocity = state.horizontal_velocity;
    let speed = ((velocity.unsigned_abs() + SCALE as u32 / 2) / SCALE as u32).min(0x1F) as u8;
    let emitted = (ram[E1] & 0x60) | (u8::from(velocity < 0) << 7) | speed;
    ram[E1] = emitted;
    state.horizontal_last_emitted = emitted & 0x9F;
}

fn approach_zero(velocity: i32, step: i32) -> i32 {
    if velocity > 0 {
        (velocity - step).max(0)
    } else {
        (velocity + step).min(0)
    }
}

/// Speeds above the top speed from launches are kept, but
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
        state.horizontal_velocity_remainder = 0;
        state.horizontal_position_fraction = 0;
        state.horizontal_initialized = true;
    }
}

fn emit_horizontal(state: &mut State, ram: &mut [u8; RAM_SIZE], timestep: i32) {
    let total = state.horizontal_position_fraction + state.horizontal_velocity * timestep / SCALE;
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
    fn substep_clock_tracks_machine_time_and_bounds_long_gaps() {
        let mut timing = Timing::default();
        timing.begin_step(0);
        let mut total_steps = 0;
        for cycles in [10_000, 90_000, 100_000, 310_000, 550_000] {
            timing.begin_step(cycles);
            total_steps += timing.timestep;
        }
        let expected = 550_000u128 * u128::from(gc_core::system::REFRESH_UHZ) * SCALE as u128
            / u128::from(TIMESTEP_DENOMINATOR);
        assert_eq!(total_steps as u128, expected);
        timing.begin_step(u64::MAX);
        assert_eq!(timing.timestep, MAX_TIMESTEP);
        assert!(timing.timestep_remainder < TIMESTEP_DENOMINATOR);
    }

    #[test]
    fn animation_clock_does_not_follow_cpu_update_count() {
        let mut timing = Timing::default();
        assert!(timing.animation_due(100));
        timing.last_animation_frame = Some(100);
        for _ in 0..100 {
            assert!(!timing.animation_due(100));
        }
        assert!(!timing.animation_due(104));
        assert!(timing.animation_due(105));
    }

    #[test]
    fn high_refresh_keeps_logical_speed_separate_from_displacement() {
        let mut state = State::default();
        let mut timing = Timing {
            timestep: SCALE / 8,
            ..Default::default()
        };
        let mut ram = ram();
        ram[E1] = 8;
        ram[EA] = RIGHT;
        update_ground_substep(&mut state, &mut ram, timing.timestep);
        assert_eq!(ram[E1] & 0x1F, 8);
        let velocity = horizontal_velocity(&mut state, &ram, 8);
        assert_eq!(timing.horizontal_delta(velocity), 1);
        assert!(state.horizontal_velocity > 8 * SCALE);
    }

    #[test]
    fn high_refresh_release_friction_and_reversal_follow_elapsed_steps() {
        for input in [0, LEFT] {
            let mut native = State::default();
            let mut substeps = State::default();
            let mut native_ram = ram();
            let mut substep_ram = ram();
            native_ram[E1] = 15;
            substep_ram[E1] = 15;
            native_ram[EA] = input;
            substep_ram[EA] = input;
            for _ in 0..26 {
                update_ground_substep(&mut native, &mut native_ram, SCALE);
                for _ in 0..8 {
                    update_ground_substep(&mut substeps, &mut substep_ram, SCALE / 8);
                }
                assert!(
                    (native.horizontal_velocity - substeps.horizontal_velocity).abs() <= SCALE,
                    "release/reversal accumulated different velocity"
                );
            }
            if input == 0 {
                assert_eq!(substeps.horizontal_velocity, 0);
            } else {
                assert!(substeps.horizontal_velocity < 0);
            }
        }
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
    fn spin_dash_launch_boost_keeps_flags_and_caps_speed() {
        assert_eq!(boost_spin_dash_launch(0x34), 0x38);
        assert_eq!(boost_spin_dash_launch(0xB4), 0xB8);
        assert_eq!(boost_spin_dash_launch(0x3E), 0x3F);
        assert_eq!(boost_spin_dash_launch(0x20), 0x20);
    }

    #[test]
    fn spin_dash_launches_in_facing_direction_above_running_speed() {
        for (facing, direction) in [(0, 1), (0x04, -1)] {
            let mut state = State::default();
            let mut ram = ram();
            ram[EC] = facing;
            ram[E1] = 0x60 | if direction > 0 { 0x83 } else { 3 };
            start_spin_dash(&mut state, &mut ram);
            assert_eq!(state.horizontal_velocity, direction * SPIN_DASH_SPEED);
            assert_eq!(state.horizontal_velocity.abs(), 2 * MAX_SPEED);
            assert_eq!(ram[E1] & 0x60, 0x60);
            assert_eq!(ram[E1] & 0x1F, 30);
            assert_eq!(ram[E1] & 0x80 != 0, direction < 0);

            update_roll_scaled(&mut state, &mut ram, SCALE, false);
            assert_eq!(
                state.horizontal_velocity,
                direction * (SPIN_DASH_SPEED - ROLL_FRICTION)
            );
            assert!(ram[E1] & 0x1F >= 29);
            ram[EA] = if direction > 0 { RIGHT } else { LEFT };
            update_ground(&mut state, &mut ram);
            assert!(state.horizontal_velocity.abs() > MAX_SPEED);
        }
    }

    #[test]
    fn spin_dash_preserves_a_faster_launch_and_clears_old_fractions() {
        let mut state = State::default();
        let mut ram = ram();
        ram[E1] = 31;
        sync_horizontal(&mut state, &ram);
        state.horizontal_position_fraction = 100;
        state.horizontal_velocity_remainder = 200;
        start_spin_dash(&mut state, &mut ram);
        assert_eq!(state.horizontal_velocity, 31 * SCALE);
        assert_eq!(state.horizontal_position_fraction, 0);
        assert_eq!(state.horizontal_velocity_remainder, 0);
    }

    #[test]
    fn rolling_coasts_and_brakes_without_input_acceleration_or_reversal() {
        for (input, friction) in [
            (0, ROLL_FRICTION),
            (RIGHT, ROLL_FRICTION),
            (LEFT, ROLL_DECELERATION),
        ] {
            let mut state = State::default();
            let mut ram = ram();
            start_spin_dash(&mut state, &mut ram);
            ram[EA] = input;
            update_roll_scaled(&mut state, &mut ram, SCALE, false);
            assert_eq!(state.horizontal_velocity, SPIN_DASH_SPEED - friction);
            for _ in 0..110 {
                update_roll_scaled(&mut state, &mut ram, SCALE, false);
            }
            assert_eq!(state.horizontal_velocity, 0);
        }
    }

    #[test]
    fn spin_dash_substeps_match_native_velocity_and_travel() {
        for (facing, input) in [(0, 0), (0x04, 0), (0, LEFT), (0x04, RIGHT)] {
            let mut native = State::default();
            let mut substeps = State::default();
            let mut native_ram = ram();
            let mut substep_ram = ram();
            native_ram[EC] = facing;
            substep_ram[EC] = facing;
            start_spin_dash(&mut native, &mut native_ram);
            start_spin_dash(&mut substeps, &mut substep_ram);
            native_ram[EA] = input;
            substep_ram[EA] = input;
            let mut timing = Timing {
                timestep: SCALE / 8,
                ..Default::default()
            };
            let mut native_travel = 0;
            let mut substep_travel = 0;
            for _ in 0..4 {
                update_roll_scaled(&mut native, &mut native_ram, SCALE, false);
                let delta = i32::from(native_ram[E1] & 0x1F);
                native_travel += if native_ram[E1] & 0x80 != 0 {
                    -delta
                } else {
                    delta
                };
                for _ in 0..8 {
                    update_roll_scaled(&mut substeps, &mut substep_ram, SCALE / 8, true);
                    substep_travel += timing.horizontal_delta(substeps.horizontal_velocity);
                }
                assert_eq!(native.horizontal_velocity, substeps.horizontal_velocity);
            }
            assert!((native_travel - substep_travel).abs() <= 3);
            if input == 0 {
                assert!(
                    native_travel.abs() >= 115,
                    "spin dash only nudged: {native_travel}"
                );
            }
        }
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
        assert_eq!(i32::from(ram[E4]), VERTICAL_BIAS + (-JUMP_SPEED).div_euclid(SCALE));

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
    fn boosted_jump_launches_faster_and_stays_owned() {
        let mut state = State::default();
        let mut ram = ram();
        start_boosted_jump(&mut state, &mut ram);
        assert_eq!(state.vertical_velocity, -(JUMP_SPEED * 105 / 100));
        assert!(owns_vertical(&state, &ram));
    }

    #[test]
    fn spring_launch_boost_raises_the_upward_speed() {
        assert_eq!(boost_spring_launch(0xE2), 0xDF); // -30 -> -33
        assert_eq!(boost_spring_launch(0xC6), 0xC1); // -58 -> -63
        assert_eq!(boost_spring_launch(0xE8), 0xE6); // -24 -> -26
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
    fn eight_substeps_preserve_velocity_acceleration_and_gravity() {
        let mut native_state = State::default();
        let mut substep_state = State::default();
        let mut native_ram = ram();
        let mut substep_ram = ram();
        native_ram[EA] = RIGHT;
        substep_ram[EA] = RIGHT;

        update_ground(&mut native_state, &mut native_ram);
        for _ in 0..8 {
            update_ground_scaled(&mut substep_state, &mut substep_ram, SCALE / 8);
        }
        assert_eq!(
            substep_state.horizontal_velocity,
            native_state.horizontal_velocity
        );
        assert_eq!(
            substep_state.horizontal_velocity_remainder,
            native_state.horizontal_velocity_remainder
        );
        assert!(
            substep_state
                .horizontal_position_fraction
                .abs_diff(native_state.horizontal_position_fraction)
                < SCALE as u32
        );

        native_ram[EA] |= 0x80;
        substep_ram[EA] |= 0x80;
        start_jump(&mut native_state, &mut native_ram);
        start_jump(&mut substep_state, &mut substep_ram);
        update_vertical(&mut native_state, &mut native_ram);
        for _ in 0..8 {
            update_vertical_scaled(&mut substep_state, &mut substep_ram, SCALE / 8);
        }
        assert_eq!(
            substep_state.vertical_velocity,
            native_state.vertical_velocity
        );
        assert_eq!(
            substep_state.vertical_velocity_remainder,
            native_state.vertical_velocity_remainder
        );
        assert!(
            substep_state
                .vertical_position_fraction
                .abs_diff(native_state.vertical_position_fraction)
                < SCALE as u32
        );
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
