//! Sonic Jam's physics hooks: which ROM step to replace at a PC, and what
//! to do in its place.

use super::*;

impl SonicJam {
    pub(super) fn sonic_physics_hook(&self, ctx: &StepCtx, pc: u16) -> Option<SonicPhysicsHook> {
        if let Some(hook) = self.high_refresh_skip(ctx, pc) {
            return Some(hook);
        }
        if let Some(hook) = self.high_refresh_hook(ctx, pc) {
            return Some(hook);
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
                if sonic_ground_mode(ctx.game.ram())
                    && matches!(ctx.game.ram()[0xDF], 0x01 | 0x1A) =>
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
                if ctx.game.ram()[0xEA] & 0x80 != 0
                    || owns_vertical && ctx.game.ram()[0xDF] == 0x07 =>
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

    /// Under high refresh, between native ticks: the per-loop ROM steps that
    /// would otherwise run once per render.
    fn high_refresh_skip(&self, ctx: &StepCtx, pc: u16) -> Option<SonicPhysicsHook> {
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
        None
    }

    /// Under high refresh: the loop, substep, death and motion hooks in bank $23.
    fn high_refresh_hook(&self, ctx: &StepCtx, pc: u16) -> Option<SonicPhysicsHook> {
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
                            || sonic_physics::owns_vertical(
                                &self.sonic_physics,
                                ctx.game.ram(),
                            )) =>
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
        None
    }

    /// Carries out `hook`, chosen for this step by `sonic_physics_hook`.
    pub(super) fn run_hook(&mut self, ctx: &mut StepCtx, hook: SonicPhysicsHook) {
        let (cycles, frame) = (ctx.cycles, ctx.frame);
        let cpu = &mut *ctx.cpu;
        let bus = &mut ctx.game;
        let physics = &mut self.sonic_physics;
        let timing = &mut self.sonic_timing;
        let death = &mut self.sonic_death;
        let high_refresh = self.high_refresh;
        let physics_timestep = self.step.timestep;
        match hook {
            SonicPhysicsHook::Ground => {
                update_ground(physics, bus.ram_mut(), physics_timestep, high_refresh);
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
                    sonic_physics::update_vertical_substep(
                        physics,
                        bus.ram_mut(),
                        physics_timestep,
                    );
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
                update_ground(physics, bus.ram_mut(), physics_timestep, high_refresh);
            }
            SonicPhysicsHook::BeginSubstep
            | SonicPhysicsHook::BeginNativeLoop
            | SonicPhysicsHook::AnimationTick
            | SonicPhysicsHook::SkipAnimation
            | SonicPhysicsHook::SkipClock(_)
            | SonicPhysicsHook::ContinuousHorizontal
            | SonicPhysicsHook::ContinuousVertical
            | SonicPhysicsHook::HorizontalMotion
            | SonicPhysicsHook::VerticalMotion => {
                timing_hook(hook, cpu, bus, physics, timing, (cycles, frame))
            }
            SonicPhysicsHook::DeathStart(_)
            | SonicPhysicsHook::DeathStep(_)
            | SonicPhysicsHook::DeathCheck(_) => death_hook(hook, cpu, bus, death, cycles),
        }
    }
}

/// The death fall (bank $23, `7EDA`-`7F0D`) under high refresh: each step at
/// real time, however often the game renders.
fn death_hook(
    hook: SonicPhysicsHook,
    cpu: &mut gc_core::cpu::Cpu,
    bus: &mut gc_core::enhance::GameView<'_>,
    death: &mut SonicDeath,
    cycles: u64,
) {
    match hook {
        // `7EDA: mov $E4, #$24` / `7EF3: clr $E9; clr $E4`.
        SonicPhysicsHook::DeathStart(rising) => {
            let (speed, position) = if rising {
                (0x24, bus.ram()[0xE9])
            } else {
                (0, 0)
            };
            bus.ram_mut()[0xE4] = speed;
            bus.ram_mut()[0xE9] = position;
            let after_rise =
                (!rising && death.active && death.rising && death.exit_pending).then(|| {
                    (
                        death.progress + cycles.saturating_sub(death.last_cycle),
                        death.position,
                    )
                });
            *death = SonicDeath::start(rising, speed, position, cycles, DEATH_PERIOD);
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
                    DEATH_PERIOD,
                );
            }
            match death.advance(cycles, DEATH_PERIOD) {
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
        _ => unreachable!("not a death hook"),
    }
}

/// The ground model for one physics step: in substeps under high refresh,
/// else scaled to the game's own step.
fn update_ground(
    physics: &mut sonic_physics::State,
    ram: &mut [u8; RAM_SIZE],
    timestep: i32,
    high_refresh: bool,
) {
    if high_refresh {
        sonic_physics::update_ground_substep(physics, ram, timestep);
    } else {
        sonic_physics::update_ground_scaled(physics, ram, timestep);
    }
}

/// The hooks that keep the game's loop on time: substeps, the native loop,
/// skipped clock and animation steps, and the per-step motion deltas.
fn timing_hook(
    hook: SonicPhysicsHook,
    cpu: &mut gc_core::cpu::Cpu,
    bus: &mut gc_core::enhance::GameView<'_>,
    physics: &mut sonic_physics::State,
    timing: &mut sonic_physics::Timing,
    (cycles, frame): (u64, u64),
) {
    match hook {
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
            let velocity = sonic_physics::horizontal_velocity(physics, bus.ram(), cpu.r(1) as i8);
            cpu.set_r(1, timing.horizontal_delta(velocity) as u8);
            cpu.pc = cpu.pc.wrapping_add(1);
        }
        SonicPhysicsHook::VerticalMotion => {
            let velocity = sonic_physics::vertical_velocity(physics, bus.ram(), cpu.r(1) as i8);
            cpu.set_r(1, timing.vertical_delta(velocity) as u8);
            cpu.pc = cpu.pc.wrapping_add(1);
        }
        _ => unreachable!("not a timing hook"),
    }
}
