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

mod hooks;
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
        if let Some(hook) = self.step.hook {
            self.run_hook(ctx, hook);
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
