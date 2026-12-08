//! Sonic Jam movement enhancements (experimental, emulator-only):
//!
//! - `sonic-jam/physics`: fixed-point momentum physics through ROM hooks,
//!   with gameplay paced to at least five vblanks per loop.
//! - `sonic-jam/high-refresh`: the same hooks with machine-time substeps at
//!   8x CPU speed, native-cadence logic, extra draw-only renders (with
//!   enemy motion smoothed between ticks) and a substepped death arc. It
//!   supersedes the physics patch when both are enabled.
//!
//! See `docs/sonic-jam-physics-plan.md` and `docs/sonic-jam-performance-plan.md`.

mod sonic_physics;
mod state;

use gc_core::cpu::StepInfo;
use gc_core::enhance::{Enhancement, StateSection, StepAction, StepCtx};
use gc_core::bus::RAM_SIZE;
use gc_core::regs;
use gc_core::system::vblank_cycle;

use crate::high_refresh::{DrawOnlyCall, TickClock, cart_bank_mapped, offset_back};

/// Enhancement id of the `sonic-jam/physics` patch.
pub const PHYSICS_ID: &str = "sonic-jam/physics";
/// Enhancement id of the `sonic-jam/high-refresh-movement` patch.
pub const HIGH_REFRESH_ID: &str = "sonic-jam/high-refresh";
/// Save-state section shared by both modes.
const STATE_TAG: &str = "sonic-jam";
/// Physics-only mode paces gameplay to at least this many vblanks per loop.
const PHYSICS_VBLANKS_PER_LOOP: u8 = 5;
/// CPU speed (percent) the high-refresh mode runs at. The game loop takes
/// [`sonic_physics::NATIVE_STEP_FRAMES`] (5) vblanks at stock speed, so 600%
/// renders a new picture on almost every refresh: running right through
/// level 1 repeats 3 frames in 400, the same as 800%, while 500% repeats 34.
/// Emulation cost grows with the multiplier (about 9 ms per frame at 600%
/// against 13 ms at 800% on a desktop CPU), so this is kept at the lowest
/// speed that stays smooth.
const HIGH_REFRESH_OVERCLOCK: u32 = 600;
/// Machine cycles per native death-arc step.
const DEATH_PERIOD: u64 = vblank_cycle(sonic_physics::NATIVE_STEP_FRAMES) - vblank_cycle(0);
/// Longest native tick over which enemy motion is smoothed.
const MAX_SMOOTHED_PERIOD: u64 = vblank_cycle(10) - vblank_cycle(0);

/// Largest per-tick enemy step (px) that is smoothed; bigger jumps are
/// spawns, respawns or mismatched objects and are drawn where they are.
const MAX_ENEMY_STEP: i32 = 16;

/// Sonic's death arc (`23:7EBD`) under the high-refresh patch. The game
/// steps it once per loop: rising, `$E4 -= 6; $E9 -= $E4` until `$E9` <= 0x14;
/// falling from 0, `$E4 += 0x0A; $E9 += $E4` until `$E9` >= 0xBA, drawing and
/// flipping after each step. Whole steps here happen at the native pace and
/// produce the same values; renders in between draw `$E9` part of the way to
/// the next step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SonicDeath {
    active: bool,
    rising: bool,
    /// The game's `$E4`/`$E9` after the last whole step.
    speed: u8,
    position: u8,
    /// Machine cycles accumulated towards the next whole step.
    progress: u64,
    last_cycle: u64,
    /// The last whole step ended the phase; draw it, then leave the loop.
    exit_pending: bool,
    /// Where to slide from before the first whole step (the rise's apex
    /// for the fall, which the game restarts from `$E9` = 0).
    display_from: Option<u8>,
}

impl SonicDeath {
    fn start(rising: bool, speed: u8, position: u8, now: u64, period: u64) -> Self {
        // The game takes its first step straight away.
        Self {
            active: true,
            rising,
            speed,
            position,
            progress: period,
            last_cycle: now,
            exit_pending: false,
            display_from: None,
        }
    }

    /// The next whole step, or the wrapped values with which the game's
    /// carry test leaves the loop.
    fn next(&self) -> Result<(u8, u8), (u8, u8)> {
        let (speed, (position, carry)) = if self.rising {
            let speed = self.speed.wrapping_sub(6);
            (speed, self.position.overflowing_sub(speed))
        } else {
            let speed = self.speed.wrapping_add(0x0A);
            (speed, self.position.overflowing_add(speed))
        };
        if carry {
            Err((speed, position))
        } else {
            Ok((speed, position))
        }
    }

    fn phase_done(&self) -> bool {
        if self.rising {
            self.position <= 0x14
        } else {
            self.position >= 0xBA
        }
    }

    /// Advances by machine time. `Ok` gives the `$E9` to draw; `Err` the
    /// game's carry exit, with the values it leaves in `$E4`/`$E9`.
    fn advance(&mut self, now: u64, period: u64) -> Result<u8, (u8, u8)> {
        self.progress += now.saturating_sub(self.last_cycle);
        self.last_cycle = now;
        while self.progress >= period && !self.exit_pending {
            let (speed, position) = self.next()?;
            self.speed = speed;
            self.position = position;
            self.progress -= period;
            self.exit_pending = self.phase_done();
            self.display_from = None;
        }
        if self.exit_pending {
            return Ok(self.position);
        }
        Ok(match self.next() {
            Ok((_, next)) => {
                let from = i64::from(self.display_from.unwrap_or(self.position));
                let to = i64::from(next);
                let progress = self.progress.min(period) as i64;
                (from + (to - from) * progress / period as i64) as u8
            }
            Err(_) => self.position,
        })
    }
}

/// A run of Sonic Jam's object dispatcher under the high-refresh patch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SonicDispatch {
    /// The call; an extra render's is draw-only.
    call: DrawOnlyCall,
    /// World positions of the objects that blitted, in drawing order.
    objects: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SonicEnemyMotion {
    /// World positions drawn by the last native dispatcher run, in order.
    drawn: Vec<(u16, u16)>,
    /// When the native runs started.
    clock: TickClock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SonicPhysicsHook {
    Ground,
    SpinDash,
    BoostSpinDashLaunch,
    /// A spring's `mov $E4, #imm` store, with its original immediate.
    SpringLaunch(u8),
    /// Death sequence (`23:7EBD`): start of the rise (`true`) or fall.
    DeathStart(bool),
    /// Death sequence step and loop check for the rise (`true`) or fall.
    DeathStep(bool),
    DeathCheck(bool),
    Roll,
    PreserveGroundVelocity,
    CancelSlopeSlide,
    Jump,
    AirControl,
    Gravity,
    LoopSpeedCheck,
    LoopRun,
    BeginSubstep,
    BeginNativeLoop,
    AnimationTick,
    SkipAnimation,
    SkipClock(u16),
    ContinuousHorizontal,
    ContinuousVertical,
    HorizontalMotion,
    VerticalMotion,
}

impl SonicPhysicsHook {
    fn opcode(self) -> u8 {
        match self {
            Self::Ground | Self::Gravity | Self::CancelSlopeSlide => 0xF8,
            Self::SkipAnimation => 0xF8,
            Self::AnimationTick => 0x08,
            Self::BoostSpinDashLaunch => 0xBA,
            Self::BeginNativeLoop => 0x86,
            Self::BeginSubstep | Self::HorizontalMotion | Self::VerticalMotion => 0x49,
            Self::PreserveGroundVelocity
            | Self::SpinDash
            | Self::Roll
            | Self::Jump
            | Self::SpringLaunch(_)
            | Self::AirControl
            | Self::LoopSpeedCheck
            | Self::LoopRun
            | Self::ContinuousHorizontal
            | Self::ContinuousVertical
            | Self::DeathStart(_)
            | Self::DeathStep(_)
            | Self::DeathCheck(_)
            | Self::SkipClock(_) => 0xFF,
        }
    }
}

/// The immediate of the spring launch store at `pc` (`mov $E4, #imm`).
fn spring_launch_immediate(pc: u16) -> u8 {
    match pc {
        0x73FB => 0xE8,
        0x7451 => 0xC6,
        0x7461 => 0x9C,
        _ => 0xE2,
    }
}

/// The Sonic Jam enhancement, in physics-only or high-refresh mode.
pub struct SonicJam {
    high_refresh: bool,
    /// Cartridge slot holding the patched Sonic Jam.
    slot: usize,
    sonic_physics: sonic_physics::State,
    sonic_timing: sonic_physics::Timing,
    /// High-refresh run of the object dispatcher in progress (see
    /// [`Self::begin_sonic_dispatch`]).
    sonic_dispatch: Option<SonicDispatch>,
    /// Enemy world positions drawn on the last native tick.
    sonic_enemy_motion: SonicEnemyMotion,
    /// Substepped death arc in progress.
    sonic_death: SonicDeath,
    last_paced_frame: Option<u64>,
    /// Switched off mid dispatcher run: only that run is followed to its end.
    detached: bool,
    /// Decided in `before_step` for the step in progress.
    step: PendingStep,
}

#[derive(Debug, Clone, Copy, Default)]
struct PendingStep {
    pc: u16,
    pace_wait: bool,
    hook: Option<SonicPhysicsHook>,
    timestep: i32,
}

impl SonicJam {
    pub fn new(high_refresh: bool, slot: usize) -> Self {
        Self {
            high_refresh,
            slot,
            sonic_physics: sonic_physics::State::default(),
            sonic_timing: sonic_physics::Timing::default(),
            sonic_dispatch: None,
            sonic_enemy_motion: SonicEnemyMotion::default(),
            sonic_death: SonicDeath::default(),
            last_paced_frame: None,
            detached: false,
            step: PendingStep::default(),
        }
    }

    fn sonic_bank_mapped(&self, ctx: &StepCtx, pc: u16, bank_number: u8) -> bool {
        cart_bank_mapped(&ctx.game, self.slot, pc, bank_number)
    }

    fn should_wait_for_sonic_flip(&self, ctx: &StepCtx, pc: u16) -> bool {
        let vblanks_per_loop = if !self.high_refresh {
            PHYSICS_VBLANKS_PER_LOOP
        } else if ctx.game.ram()[0xDF] == 0x0D && !self.sonic_death.active {
            // The rest of the death sequence (`23:7EBD`, `$DF` 0D) has its own
            // flip loops outside the substepped movement; at the high-refresh
            // CPU speed they would play several times too fast. The arc
            // itself is substepped (see [`SonicDeath`]) and renders freely.
            sonic_physics::NATIVE_STEP_FRAMES as u8
        } else {
            return false;
        };
        if pc != 0x55BD || !self.sonic_bank_mapped(ctx, pc, 0x20) {
            return false;
        }
        self.last_paced_frame
            .is_some_and(|last| ctx.frame.saturating_sub(last) < u64::from(vblanks_per_loop))
    }

    /// The object dispatcher (`26:602E`) both advances enemies and draws
    /// them (per-object handlers `6A70`/`749E` blit). On high-refresh extra
    /// renders it still runs, so enemies stay on screen, but its RAM writes
    /// are undone when it returns: AI, collisions and animation advance only
    /// on native ticks, exactly as if the call had been skipped.
    ///
    /// Enemies still only move in whole steps on native ticks, and the
    /// dispatcher draws each one before moving it: a native tick shows the
    /// old position and extra renders the new one. Native runs record each
    /// drawn object's world position (`$F4`/`$F6` while it blits); extra
    /// renders slide its sprites from there to the new position over the
    /// tick, ending exactly where the next native tick draws it. This is
    /// presentation only: game state is untouched.
    fn begin_sonic_dispatch(&mut self, ctx: &mut StepCtx, pc: u16) {
        if self.sonic_dispatch.is_none()
            && self.high_refresh
            && !ctx.cpu.halted
            && pc == 0x602E
            && self.sonic_bank_mapped(ctx, pc, 0x26)
        {
            let draw_only = !self.sonic_timing.native_tick;
            self.sonic_dispatch = Some(SonicDispatch {
                call: DrawOnlyCall::begin(ctx, draw_only),
                objects: Vec::new(),
            });
        }
    }

    /// A dispatcher blit is about to run: note whose it is and, on an extra
    /// render, draw it part of the way back to where the last tick drew it.
    fn track_sonic_enemy_blit(&mut self, ctx: &mut StepCtx) {
        let ram = ctx.game.ram();
        let position = (
            u16::from_be_bytes([ram[0xF4], ram[0xF5]]),
            u16::from_be_bytes([ram[0xF6], ram[0xF7]]),
        );
        let Some(dispatch) = &mut self.sonic_dispatch else {
            return;
        };
        if dispatch.objects.last() != Some(&position) {
            if dispatch.objects.len() == state::MAX_OBJECTS {
                // Beyond what a state can hold: draw the rest unsmoothed.
                return;
            }
            dispatch.objects.push(position);
        }
        if !dispatch.call.draw_only {
            return;
        }
        let index = dispatch.objects.len() - 1;
        let motion = &self.sonic_enemy_motion;
        let Some(&drawn) = motion.drawn.get(index) else {
            return;
        };
        let Some(fraction) = motion.clock.fraction(ctx.cycles, MAX_SMOOTHED_PERIOD) else {
            return;
        };
        // Offset from the new position back to the one drawn on the tick.
        let back_x = i32::from(drawn.0.wrapping_sub(position.0) as i16);
        let back_y = i32::from(drawn.1.wrapping_sub(position.1) as i16);
        if back_x.abs() > MAX_ENEMY_STEP || back_y.abs() > MAX_ENEMY_STEP {
            return;
        }
        let shift = |back: i32| offset_back(back, fraction);
        // Blit X runs down the screen (world Y), blit Y across it (world X).
        let (shift_x, shift_y) = (shift(back_y), shift(back_x));
        if (shift_x, shift_y) != (0, 0) {
            ctx.game.shift_next_blit(Some((shift_x, shift_y)));
        }
    }

    /// Drops the host-only render state (dispatcher run, enemy smoothing,
    /// death arc). The core clears the bus's undo log and blit shift itself on
    /// power-on, reset and state loads.
    fn cancel_sonic_draw_only(&mut self) {
        self.sonic_dispatch = None;
        self.sonic_enemy_motion = SonicEnemyMotion::default();
        self.sonic_death = SonicDeath::default();
    }

    fn sonic_physics_hook(&self, ctx: &StepCtx, pc: u16) -> Option<SonicPhysicsHook> {
        let high_refresh = self.high_refresh;
        if high_refresh && !self.sonic_timing.native_tick {
            if pc == 0x4DAA && self.sonic_bank_mapped(ctx, pc, 0x20) {
                return Some(SonicPhysicsHook::SkipClock(0x4DB4));
            }
            if pc == 0x679D && self.sonic_bank_mapped(ctx, pc, 0x25) {
                return Some(SonicPhysicsHook::SkipClock(0x67A4));
            }
            if pc == 0x6311 && self.sonic_bank_mapped(ctx, pc, 0x24) {
                return Some(SonicPhysicsHook::SkipClock(0x6323));
            }
            // ROM friction (`6850`, speed - 1) and the airborne decelerate-to-4
            // (`6860`) are per-loop steps. Where our movement model does not
            // replace them (e.g. the `$DF` 20 landing), run them only on
            // native ticks, or extra renders bleed momentum on landing.
            if matches!(pc, 0x6850 | 0x6860)
                && self.sonic_bank_mapped(ctx, pc, 0x29)
                && !sonic_ground_mode(ctx.game.ram())
                && !(ctx.game.ram()[0xEC] & 0x08 != 0
                    && sonic_physics::owns_vertical(&self.sonic_physics, ctx.game.ram()))
            {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if self.sonic_bank_mapped(ctx, pc, 0x24) && matches!(pc, 0x6506 | 0x6B48 | 0x66C6) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if self.sonic_bank_mapped(ctx, pc, 0x23) && matches!(pc, 0x6602 | 0x661C | 0x7FA4) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if pc == 0x6E93 && self.sonic_bank_mapped(ctx, pc, 0x29) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            // Original arcs (springs/knockback) keep the ROM's forces, but
            // apply them at native cadence rather than once per render. The
            // jump launch (`$DF` 07) is not one: `23:616B` sets airborne before
            // our `68A0` hook takes the arc, and skipping that path lets the
            // floor snap (`23:7290`) cancel the jump into the ROM's own arc.
            if ctx.game.ram()[0xEC] & 0x08 != 0
                && ctx.game.ram()[0xDF] != 0x07
                && !sonic_physics::owns_vertical(&self.sonic_physics, ctx.game.ram())
                && matches!(pc, 0x676A | 0x6980)
                && self.sonic_bank_mapped(ctx, pc, 0x29)
            {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
        }
        if self.high_refresh && self.sonic_bank_mapped(ctx, pc, 0x23) {
            match pc {
                0x7EDA => return Some(SonicPhysicsHook::DeathStart(true)),
                0x7EF3 => return Some(SonicPhysicsHook::DeathStart(false)),
                0x7EDD => return Some(SonicPhysicsHook::DeathStep(true)),
                0x7EF7 => return Some(SonicPhysicsHook::DeathStep(false)),
                0x7EEE => return Some(SonicPhysicsHook::DeathCheck(true)),
                0x7F08 => return Some(SonicPhysicsHook::DeathCheck(false)),
                0x6053 => return Some(SonicPhysicsHook::BeginNativeLoop),
                0x60C8 => return Some(SonicPhysicsHook::BeginSubstep),
                0x6028 => {
                    return Some(if self.sonic_timing.native_tick {
                        SonicPhysicsHook::AnimationTick
                    } else {
                        SonicPhysicsHook::SkipAnimation
                    });
                }
                0x64FE
                    if self.sonic_physics.horizontal_initialized
                        && (sonic_ground_mode(ctx.game.ram())
                            || sonic_roll_mode(ctx.game.ram())
                            || ctx.game.ram()[0xEC] & 0x09 == 0x08
                            || sonic_physics::owns_vertical(&self.sonic_physics, ctx.game.ram())) =>
                {
                    return Some(SonicPhysicsHook::ContinuousHorizontal);
                }
                0x653F if ctx.game.ram()[0xEC] & 0x09 == 0x08 => {
                    return Some(SonicPhysicsHook::ContinuousVertical);
                }
                0x651A => return Some(SonicPhysicsHook::HorizontalMotion),
                0x6562 => return Some(SonicPhysicsHook::VerticalMotion),
                _ => {}
            }
        }
        // Path type 1 (running loops inside trees) wants the original speed
        // scale (`$E1` > 0x13 of 0x1F); judge it against our top speed.
        if pc == 0x6986 && self.sonic_bank_mapped(ctx, pc, 0x23) {
            return Some(SonicPhysicsHook::LoopSpeedCheck);
        }
        if !self.sonic_bank_mapped(ctx, pc, 0x29) {
            return None;
        }

        let owns_vertical = sonic_physics::owns_vertical(&self.sonic_physics, ctx.game.ram());
        match pc {
            0x67F4 if sonic_roll_mode(ctx.game.ram()) => Some(SonicPhysicsHook::SpinDash),
            0x6816 if sonic_roll_mode(ctx.game.ram()) => Some(SonicPhysicsHook::Roll),
            // Friction (6850) and decelerate-to-4 (6860) also run while
            // airborne; skip them for our own arcs so momentum carries.
            0x6850 | 0x6860
                if sonic_ground_mode(ctx.game.ram())
                    || ctx.game.ram()[0xEC] & 0x08 != 0 && owns_vertical =>
            {
                Some(SonicPhysicsHook::Ground)
            }
            0x6871
                if sonic_ground_mode(ctx.game.ram()) && matches!(ctx.game.ram()[0xDF], 0x01 | 0x1A) =>
            {
                Some(SonicPhysicsHook::Ground)
            }
            0x6831 if sonic_ground_mode(ctx.game.ram()) => {
                Some(SonicPhysicsHook::PreserveGroundVelocity)
            }
            // The game's own spin dash release (`$DF` 09, table speed with
            // bit 5 set) under high refresh: launch a little faster.
            0x6831 if self.high_refresh && ctx.game.ram()[0xDF] == 0x09 => {
                Some(SonicPhysicsHook::BoostSpinDashLaunch)
            }
            // Tree loop path (`$EC` bit 0, `$023C` = 1), reached from `6737`
            // with a direction held; released, the game coasts without friction.
            0x6740
                if ctx.game.ram()[0xEC] & 0x09 == 0x01
                    && ctx.game.ram()[0x023C] == 1
                    && ctx.game.ram()[0xEA] & 0x0C != 0 =>
            {
                Some(SonicPhysicsHook::LoopRun)
            }
            // `add $E3, r0; ret`: replaced by `ret` when the slide hinders.
            0x6968
                if (sonic_ground_mode(ctx.game.ram()) || sonic_roll_mode(ctx.game.ram()))
                    && sonic_physics::slope_slide_hinders(ctx.game.ram()) =>
            {
                Some(SonicPhysicsHook::CancelSlopeSlide)
            }
            // The launch runs twice in `$DF` 07; keep the second pass ours even
            // if jump was already let go, so a tap still gives a short hop.
            0x68A0
                if ctx.game.ram()[0xEA] & 0x80 != 0 || owns_vertical && ctx.game.ram()[0xDF] == 0x07 =>
            {
                Some(SonicPhysicsHook::Jump)
            }
            0x69CF
                if owns_vertical
                    && ctx.game.ram()[0xDF] < 0x21
                    && !matches!(ctx.game.ram()[0xDF], 0x09 | 0x0B) =>
            {
                Some(SonicPhysicsHook::AirControl)
            }
            // `69DA: dec $E4` is the water branch (`$EE` bit 5) just before
            // `69DC: add $E4, #8`. Hook both: the physics applies water gravity
            // itself, and letting the `dec` run would change `$E4` behind its
            // back, which reads as a game-written speed and drops the jump.
            0x69DA | 0x69DC if owns_vertical && ctx.game.ram()[0xDF] != 0x24 => {
                Some(SonicPhysicsHook::Gravity)
            }
            // Spring launch stores (`29:73FB`, `7451`, `7459`, `7461`, `747C`,
            // `7810`): the same ROM velocity, raised under high refresh.
            0x73FB | 0x7451 | 0x7459 | 0x7461 | 0x747C | 0x7810 if self.high_refresh => {
                Some(SonicPhysicsHook::SpringLaunch(spring_launch_immediate(pc)))
            }
            _ => None,
        }
    }

    fn sonic_physics_timestep(&self) -> i32 {
        if self.high_refresh {
            self.sonic_timing.timestep
        } else {
            sonic_physics::SCALE
        }
    }
}

impl Enhancement for SonicJam {
    fn id(&self) -> &'static str {
        if self.high_refresh {
            HIGH_REFRESH_ID
        } else {
            PHYSICS_ID
        }
    }

    fn uses_cpu_hooks(&self) -> bool {
        true
    }

    fn before_step(&mut self, ctx: &mut StepCtx) -> StepAction {
        let pc = ctx.cpu.pc;
        if self.detached {
            // No physics, pacing or new runs; `after_step` ends the current one.
            self.step = PendingStep {
                pc,
                ..PendingStep::default()
            };
            return StepAction::Run;
        }
        if self.sonic_physics.vertical_initialized
            && !sonic_physics::owns_vertical(&self.sonic_physics, ctx.game.ram())
        {
            sonic_physics::release_vertical(&mut self.sonic_physics);
        }
        self.begin_sonic_dispatch(ctx, pc);
        self.step = PendingStep {
            pc,
            hook: self.sonic_physics_hook(ctx, pc),
            timestep: self.sonic_physics_timestep(),
            pace_wait: self.should_wait_for_sonic_flip(ctx, pc),
        };
        if self.step.pace_wait {
            StepAction::Wait
        } else if let Some(hook) = self.step.hook {
            StepAction::Replace(hook.opcode())
        } else {
            StepAction::Run
        }
    }

    fn execute(&mut self, ctx: &mut StepCtx) {
        let Some(hook) = self.step.hook else {
            return;
        };
        let (cycles, frame) = (ctx.cycles, ctx.frame);
        let cpu = &mut *ctx.cpu;
        let bus = &mut ctx.game;
        let physics = &mut self.sonic_physics;
        let timing = &mut self.sonic_timing;
        let death = &mut self.sonic_death;
        let death_period = DEATH_PERIOD;
        let high_refresh = self.high_refresh;
        let physics_timestep = self.step.timestep;
        match hook {
            SonicPhysicsHook::Ground => {
                if high_refresh {
                    sonic_physics::update_ground_substep(physics, bus.ram_mut(), physics_timestep);
                } else {
                    sonic_physics::update_ground_scaled(physics, bus.ram_mut(), physics_timestep);
                }
            }
            SonicPhysicsHook::PreserveGroundVelocity => {
                cpu.pc = cpu.pc.wrapping_add(8);
            }
            // `29:6831: mov $E1, r2` stores the launch table speed;
            // raise it, then let the store run.
            SonicPhysicsHook::BoostSpinDashLaunch => {
                let r2 = cpu.r(2);
                cpu.set_r(2, sonic_physics::boost_spin_dash_launch(r2));
                cpu.pc = cpu.pc.wrapping_add(1);
            }
            SonicPhysicsHook::SpringLaunch(value) => {
                cpu.pc = cpu.pc.wrapping_add(3);
                bus.ram_mut()[0xE4] = sonic_physics::boost_spring_launch(value);
            }
            SonicPhysicsHook::SpinDash => {
                // After the ROM copies the launch direction to
                // facing, preserve its sound setup and launch once.
                cpu.set_r(5, 0x81);
                cpu.pc = cpu.pc.wrapping_add(2);
                sonic_physics::start_spin_dash(physics, bus.ram_mut());
                timing.horizontal_fraction = 0;
            }
            SonicPhysicsHook::Roll => {
                sonic_physics::update_roll_scaled(
                    physics,
                    bus.ram_mut(),
                    physics_timestep,
                    high_refresh,
                );
                cpu.pc = 0x6839;
            }
            SonicPhysicsHook::CancelSlopeSlide => {
                sonic_physics::cancel_slope_slide(bus.ram_mut());
            }
            SonicPhysicsHook::Jump => {
                cpu.pc = cpu.pc.wrapping_add(3);
                // The launch animation spans several substeps;
                // repeated launch calls must not restart the arc.
                if !high_refresh || !sonic_physics::owns_vertical(physics, bus.ram()) {
                    if high_refresh {
                        sonic_physics::start_boosted_jump(physics, bus.ram_mut());
                        timing.vertical_fraction = 0;
                    } else {
                        sonic_physics::start_jump(physics, bus.ram_mut());
                    }
                }
            }
            SonicPhysicsHook::AirControl => {
                cpu.pc = cpu.pc.wrapping_add(3);
                if high_refresh {
                    sonic_physics::update_air_substep(physics, bus.ram_mut(), physics_timestep);
                } else {
                    sonic_physics::update_air_scaled(physics, bus.ram_mut(), physics_timestep);
                }
            }
            SonicPhysicsHook::Gravity => {
                if high_refresh {
                    sonic_physics::update_vertical_substep(physics, bus.ram_mut(), physics_timestep);
                } else {
                    sonic_physics::update_vertical_scaled(physics, bus.ram_mut(), physics_timestep);
                }
            }
            // `23:6986`: keep path mode (skip to `69BE`) or drop
            // it (`6990: bclr $EC,#0`).
            SonicPhysicsHook::LoopSpeedCheck => {
                cpu.pc = if sonic_physics::loop_speed_reached(bus.ram()) {
                    0x69BE
                } else {
                    0x6990
                };
            }
            // `29:6740`: the loop path's double friction while a
            // direction is held; run our ground model once and
            // carry on at `6839` without touching `$E1` again.
            SonicPhysicsHook::LoopRun => {
                cpu.pc = 0x6839;
                if high_refresh {
                    sonic_physics::update_ground_substep(physics, bus.ram_mut(), physics_timestep);
                } else {
                    sonic_physics::update_ground_scaled(physics, bus.ram_mut(), physics_timestep);
                }
            }
            SonicPhysicsHook::BeginSubstep => {
                timing.begin_step(cycles);
                cpu.pc = cpu.pc.wrapping_add(1);
            }
            SonicPhysicsHook::BeginNativeLoop => {
                cpu.pc = cpu.pc.wrapping_add(1);
                timing.native_tick = timing.animation_due(frame);
                if timing.native_tick {
                    timing.last_animation_frame = Some(frame);
                }
            }
            SonicPhysicsHook::AnimationTick => {
                cpu.pc = cpu.pc.wrapping_add(1);
            }
            SonicPhysicsHook::SkipAnimation => {}
            SonicPhysicsHook::SkipClock(resume) => {
                cpu.pc = resume;
            }
            SonicPhysicsHook::ContinuousHorizontal => {
                cpu.pc = 0x650B;
            }
            SonicPhysicsHook::ContinuousVertical => {
                cpu.pc = 0x6553;
            }
            SonicPhysicsHook::HorizontalMotion => {
                let velocity =
                    sonic_physics::horizontal_velocity(physics, bus.ram(), cpu.r(1) as i8);
                cpu.set_r(1, timing.horizontal_delta(velocity) as u8);
                cpu.pc = cpu.pc.wrapping_add(1);
            }
            SonicPhysicsHook::VerticalMotion => {
                let velocity = sonic_physics::vertical_velocity(physics, bus.ram(), cpu.r(1) as i8);
                cpu.set_r(1, timing.vertical_delta(velocity) as u8);
                cpu.pc = cpu.pc.wrapping_add(1);
            }
            // `7EDA: mov $E4, #$24` / `7EF3: clr $E9; clr $E4`.
            SonicPhysicsHook::DeathStart(rising) => {
                let (speed, position) = if rising {
                    (0x24, bus.ram()[0xE9])
                } else {
                    (0, 0)
                };
                bus.ram_mut()[0xE4] = speed;
                bus.ram_mut()[0xE9] = position;
                let after_rise = (!rising && death.active && death.rising && death.exit_pending)
                    .then(|| {
                        (
                            death.progress + cycles.saturating_sub(death.last_cycle),
                            death.position,
                        )
                    });
                *death = SonicDeath::start(rising, speed, position, cycles, death_period);
                // The game shows the apex for a whole step before
                // the first fall step.
                if let Some((progress, apex)) = after_rise {
                    death.progress = progress;
                    death.display_from = Some(apex);
                }
                cpu.pc = if rising { 0x7EDD } else { 0x7EF7 };
            }
            // `7EDD`/`7EF7`: one step and its carry test.
            SonicPhysicsHook::DeathStep(rising) => {
                if !death.active || death.rising != rising {
                    *death = SonicDeath::start(
                        rising,
                        bus.ram()[0xE4],
                        bus.ram()[0xE9],
                        cycles,
                        death_period,
                    );
                }
                match death.advance(cycles, death_period) {
                    Ok(position) => {
                        bus.ram_mut()[0xE4] = death.speed;
                        bus.ram_mut()[0xE9] = position;
                        cpu.pc = if rising { 0x7EE5 } else { 0x7EFF };
                    }
                    Err((speed, position)) => {
                        bus.ram_mut()[0xE4] = speed;
                        bus.ram_mut()[0xE9] = position;
                        death.active = rising;
                        cpu.pc = if rising { 0x7EF3 } else { 0x7F0D };
                    }
                }
            }
            // `7EEE`/`7F08`: loop while the phase is not over.
            SonicPhysicsHook::DeathCheck(rising) => {
                let done = if death.active && death.rising == rising {
                    death.exit_pending
                } else if rising {
                    bus.ram()[0xE9] <= 0x14
                } else {
                    bus.ram()[0xE9] >= 0xBA
                };
                if done {
                    death.active = rising;
                    cpu.pc = if rising { 0x7EF3 } else { 0x7F0D };
                } else {
                    cpu.pc = if rising { 0x7EDD } else { 0x7EF7 };
                }
            }
        }
    }

    fn after_step(&mut self, ctx: &mut StepCtx, info: &StepInfo) {
        let pc = self.step.pc;
        if pc == 0x55BD
            && self.sonic_bank_mapped(ctx, pc, 0x20)
            && !self.step.pace_wait
            && !info.halted
            && info.took_interrupt.is_none()
        {
            self.last_paced_frame = Some(ctx.frame);
        }
        if let Some(dispatch) = &self.sonic_dispatch {
            if ctx.cpu.irq_depth == 0 && ctx.cpu.sp > dispatch.call.entry_sp {
                let dispatch = self.sonic_dispatch.take().expect("dispatch in progress");
                dispatch.call.finish(&mut ctx.game, true);
                if !dispatch.call.draw_only {
                    let motion = &mut self.sonic_enemy_motion;
                    motion.drawn = dispatch.objects;
                    motion.clock.tick(dispatch.call.start_cycle);
                }
            } else if dispatch.call.abandoned(ctx.frame, 2) {
                // Never returned (scene change or stack reset): keep its effects.
                let call = dispatch.call;
                self.cancel_sonic_draw_only();
                call.finish(&mut ctx.game, false);
                ctx.game.shift_next_blit(None);
            }
        }
    }

    fn before_dma(&mut self, ctx: &mut StepCtx) {
        if self.sonic_dispatch.is_some() && ctx.game.ram()[regs::DMC as usize] & 0x80 != 0 {
            self.track_sonic_enemy_blit(ctx);
        }
    }

    fn overclock(&self) -> Option<u32> {
        self.high_refresh.then_some(HIGH_REFRESH_OVERCLOCK)
    }

    fn reset(&mut self) {
        self.sonic_physics = sonic_physics::State::default();
        self.sonic_timing = sonic_physics::Timing::default();
        self.cancel_sonic_draw_only();
        self.last_paced_frame = None;
    }

    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> {
        Some((
            STATE_TAG,
            state::encode(&state::Saved {
                physics: self.sonic_physics,
                last_paced_frame: self.last_paced_frame,
                timing: self.sonic_timing,
                render: state::Render {
                    dispatch: self.sonic_dispatch.clone(),
                    enemy_motion: self.sonic_enemy_motion.clone(),
                    death: self.sonic_death,
                },
            }),
        ))
    }

    fn state_tag(&self) -> Option<&'static str> {
        Some(STATE_TAG)
    }

    fn check_state(
        &self,
        sections: &[StateSection],
        frame: u64,
        cycles: u64,
    ) -> Result<(), String> {
        state::find(sections, STATE_TAG).map_or(Ok(()), |section| {
            state::decode(section, frame, cycles).map(|_| ())
        })
    }

    fn load_state(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {
        // A section check_state would reject starts fresh, as with none.
        let saved = state::find(sections, STATE_TAG)
            .and_then(|section| state::decode(section, frame, cycles).ok())
            .unwrap_or_default();
        self.sonic_physics = saved.physics;
        self.sonic_timing = saved.timing;
        self.last_paced_frame = saved.last_paced_frame;
        // States before format 14 lack these and resume with none.
        self.sonic_dispatch = saved.render.dispatch;
        self.sonic_enemy_motion = saved.render.enemy_motion;
        self.sonic_death = saved.render.death;
    }

    /// A draw-only dispatcher run must finish so its writes are undone.
    fn busy(&self) -> bool {
        self.resumes_draw_only()
    }

    fn detach(&mut self) {
        self.detached = true;
    }

    fn reattach(&mut self) {
        self.detached = false;
    }

    fn resumes_draw_only(&self) -> bool {
        self.sonic_dispatch
            .as_ref()
            .is_some_and(|dispatch| dispatch.call.draw_only)
    }
}

/// Grounded running states. The tree loop path (`$EC` bit 0 with
/// `$023C` = 1, `29:6737`) is handled by `LoopRun` instead.
fn sonic_ground_mode(ram: &[u8; RAM_SIZE]) -> bool {
    ram[0xEC] & 0x08 == 0
        && matches!(ram[0xDF], 0x00 | 0x01 | 0x1A)
        && !(ram[0xEC] & 0x01 != 0 && ram[0x023C] == 1)
}

fn sonic_roll_mode(ram: &[u8; RAM_SIZE]) -> bool {
    ram[0xEC] & 0x09 == 0 && ram[0xDF] == 0x0B
}
