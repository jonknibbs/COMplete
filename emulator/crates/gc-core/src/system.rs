//! The whole machine: CPU + bus + frame timing + LCD rendering.

use crate::bios::Bios;
use crate::cart::Cart;
use crate::cheats::Cheat;
use crate::cpu::{Cpu, Irq, StepInfo};
use crate::graphics::GraphicsTrace;
use crate::memory::{Bank, BankSource, GameComBus};
use crate::patches::{MAX_HELD_FRAMES, RuntimeEffect};
use crate::presentation::FrameOwner;
use crate::regs;

/// 11.0592 MHz crystal / 2.
pub const CPU_HZ: u64 = 5_529_600;
/// Refresh rate in micro-hertz (59.732155 Hz, as in MAME).
pub const REFRESH_UHZ: u64 = 59_732_155;
/// Stock CPU speed, as an overclock percentage.
pub const OVERCLOCK_STOCK: u32 = 100;
/// Lowest and highest supported CPU overclock percentages (1x to 8x).
pub const OVERCLOCK_MIN: u32 = 100;
pub const OVERCLOCK_MAX: u32 = 800;
/// Estimated DMA transfer time in machine cycles per 1000 pixels, used when
/// DMA timing is enabled (1.0 cycle per pixel). The time is charged as bus
/// contention after the transfer, not as a delayed completion interrupt. An
/// estimate fitted with latched interrupts: Batman and Robin's gameplay scenes
/// with enemies then update about every third vblank (2.8-3.2 vblanks per
/// update), as in a hardware recording of a scrolling scene; see
/// `docs/batman-and-robin-design.md`.
pub const DMA_CYCLES_PER_KILOPIXEL: u32 = 1000;
pub const SCREEN_WIDTH: usize = 200;
pub const SCREEN_HEIGHT: usize = 160;
// This inactivity countdown is specific to the verified BIOS pair.
const BIOS_AUTO_POWER_OFF_COUNTER: usize = 0x012F;
const BIOS_AUTO_POWER_OFF_RESET: u8 = 0x5A;
const BIOS_AUTO_POWER_OFF_COUNTER_READ: u32 = 0x0B234;

/// MAME palette pens: 0 = black .. 4 = white (RGB).
pub const PENS: [[u8; 3]; 5] = [
    [0x00, 0x00, 0x00],
    [0x0F, 0x4F, 0x2F],
    [0x6F, 0x8F, 0x4F],
    [0x8F, 0xCF, 0x8F],
    [0xDF, 0xFF, 0x8F],
];

/// LCD pen indices for the four packed pixel values.
pub fn lcd_palette(lcdc: u8) -> [u8; 4] {
    match lcdc & 0x30 {
        0x00 => [4, 3, 2, 0],
        0x10 | 0x20 => [4, 3, 1, 0],
        _ => [4, 2, 1, 0],
    }
}

/// CPU cycle at which vblank `n` (1-based) fires.
pub(crate) fn vblank_cycle(n: u64) -> u64 {
    n * CPU_HZ * 1_000_000 / REFRESH_UHZ
}

/// Why [`System::run_until`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The requested cycle / frame boundary was reached.
    Done,
    Breakpoint(u16),
    WriteWatch {
        pc: u16,
        addr: u16,
        value: u8,
    },
    UnknownOpcode {
        pc: u16,
        op: u8,
    },
}

/// A patch [`crate::patches::DisplayHold`] resolved to a bank window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HoldPoint {
    window: usize,
    bank: Bank,
    entry: u16,
}

/// Largest per-tick enemy step (px) that is smoothed; bigger jumps are
/// spawns, respawns or mismatched objects and are drawn where they are.
const MAX_ENEMY_STEP: i32 = 16;

/// Sonic's death arc (`23:7EBD`) under the high-refresh patch. The game
/// steps it once per loop: rising, `$E4 -= 6; $E9 -= $E4` until `$E9` <= 0x14;
/// falling from 0, `$E4 += 0x0A; $E9 += $E4` until `$E9` >= 0xBA, drawing and
/// flipping after each step. Whole steps here happen at the native pace and
/// produce the same values; renders in between draw `$E9` part of the way to
/// the next step.
#[derive(Debug, Clone, Copy, Default)]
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
#[derive(Debug, Clone)]
struct SonicDispatch {
    entry_sp: u16,
    start_frame: u64,
    start_cycle: u64,
    /// Extra render: RAM writes are undone on return.
    draw_only: bool,
    /// World positions of the objects that blitted, in drawing order.
    objects: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, Default)]
struct SonicEnemyMotion {
    /// World positions drawn by the last native dispatcher run, in order.
    drawn: Vec<(u16, u16)>,
    /// Machine cycle at which that run started.
    tick_cycle: Option<u64>,
    /// Cycles between the last two native runs.
    period: Option<u64>,
}

/// A display hold in progress: the routine was entered with this stack pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveHold {
    sp: u16,
    since_frame: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SonicPhysicsHook {
    Ground,
    SpinDash,
    BoostSpinDashLaunch,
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

pub struct System {
    pub cpu: Cpu,
    pub bus: GameComBus,
    /// Machine-clock cycles (5.5296 MHz) since power-on. They drive vblank,
    /// timers, the clock timer and sound. Without overclocking they equal CPU
    /// cycles.
    pub cycles: u64,
    /// Number of vblanks so far.
    pub frame: u64,
    /// Pen indices (0-4) of the last completed frame, row-major 200x160.
    pub framebuffer: Box<[u8; SCREEN_WIDTH * SCREEN_HEIGHT]>,
    pub breakpoints: Vec<u16>,
    /// Stop on opcodes whose semantics are unknown.
    pub break_on_unknown: bool,
    /// Host-only cheats; not included in save states.
    cheats: Vec<Cheat>,
    /// Rebuilt by [`Self::insert_cart`] and [`Self::eject_cart`].
    display_holds: Vec<HoldPoint>,
    pub(crate) display_hold: Option<ActiveHold>,
    runtime_effect: Option<RuntimeEffect>,
    runtime_cart_slot: Option<usize>,
    pub(crate) sonic_physics: crate::sonic_physics::State,
    pub(crate) sonic_timing: crate::sonic_physics::Timing,
    /// High-refresh run of the object dispatcher in progress (see
    /// [`Self::begin_sonic_dispatch`]). Host-only, not machine state.
    sonic_dispatch: Option<SonicDispatch>,
    /// Enemy world positions drawn on the last native tick.
    sonic_enemy_motion: SonicEnemyMotion,
    /// Substepped death arc in progress; host-only, not machine state.
    sonic_death: SonicDeath,
    pub(crate) last_paced_frame: Option<u64>,
    /// CPU speed in percent of stock; a host setting, not machine state.
    overclock: u32,
    overclock_setting: u32,
    /// CPU cycles x 100 not yet converted into a whole machine cycle.
    pub(crate) overclock_remainder: u32,
    /// Whether DMA transfers take time; a host setting, not machine state.
    dma_timing: bool,
    /// Prevents the known BIOS's inactivity shutdown; not machine state.
    auto_power_off_disabled: bool,
    auto_power_off_disable_supported: bool,
    /// Whether the BIOS has handed control to a cartridge since reset. Display
    /// only: it decides which frames BIOS colour may touch.
    pub(crate) launch: LaunchState,
    /// Producer of [`Self::framebuffer`].
    pub(crate) frame_owner: FrameOwner,
    /// Cartridge-owned frames presented since the launch (saturating).
    pub(crate) frames_since_launch: u32,
    /// The last BIOS-owned frame, for the launch carry-over.
    last_bios_frame: Box<[u8; SCREEN_WIDTH * SCREEN_HEIGHT]>,
    /// Host-only colour pack applied to cartridge frames; not machine state.
    colour_pack: Option<crate::colour_pack::ColourPack>,
    /// Enhancements requested by the inserted carts' patches, built by the
    /// installed factory. Rebuilt by [`Self::insert_cart`] and [`Self::eject_cart`].
    enhancements: Vec<Box<dyn crate::enhance::Enhancement>>,
}

/// Progress of the BIOS cartridge launch, used only for presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchState {
    /// Restored from a state that predates launch tracking.
    Unknown,
    Bios,
    Launched,
}

impl System {
    pub fn new(bios: Bios) -> Self {
        let auto_power_off_disable_supported =
            crate::presentation::bios_color_supported(bios.info());
        let mut s = System {
            cpu: Cpu::new(),
            bus: GameComBus::new(bios),
            cycles: 0,
            frame: 0,
            framebuffer: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
            breakpoints: Vec::new(),
            break_on_unknown: false,
            cheats: Vec::new(),
            display_holds: Vec::new(),
            display_hold: None,
            runtime_effect: None,
            runtime_cart_slot: None,
            sonic_physics: crate::sonic_physics::State::default(),
            sonic_timing: crate::sonic_physics::Timing::default(),
            sonic_dispatch: None,
            sonic_enemy_motion: SonicEnemyMotion::default(),
            sonic_death: SonicDeath::default(),
            last_paced_frame: None,
            overclock: OVERCLOCK_STOCK,
            overclock_setting: OVERCLOCK_STOCK,
            overclock_remainder: 0,
            dma_timing: false,
            auto_power_off_disabled: false,
            auto_power_off_disable_supported,
            launch: LaunchState::Bios,
            frame_owner: FrameOwner::Bios,
            frames_since_launch: 0,
            last_bios_frame: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
            colour_pack: None,
            enhancements: Vec::new(),
        };
        s.power_on();
        s
    }

    /// Effective CPU speed in percent of the stock 5.5296 MHz clock.
    pub fn overclock(&self) -> u32 {
        self.overclock
    }

    /// Temporary CPU speed required by an enabled patch on an inserted cartridge.
    pub fn patch_overclock(&self) -> Option<u32> {
        self.bus
            .carts
            .iter()
            .flatten()
            .any(|cart| {
                cart.patches
                    .iter()
                    .any(|patch| patch.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh))
            })
            .then_some(800)
    }

    /// Replace enabled cheats, rejecting conflicting writes to the same byte.
    pub fn set_cheats(&mut self, cheats: Vec<Cheat>) -> Result<(), String> {
        for (index, cheat) in cheats.iter().enumerate() {
            if !((0x0080..=0x03ff).contains(&cheat.address) || cheat.address >= 0xe000) {
                return Err(format!("Cheat '{}' targets unsupported RAM", cheat.id));
            }
            if cheats[..index].iter().any(|other| {
                other.cart_crc == cheat.cart_crc
                    && other.cart_size == cheat.cart_size
                    && other.address == cheat.address
            }) {
                return Err(format!(
                    "Cheat '{}' conflicts with another enabled cheat at {:04X}",
                    cheat.id, cheat.address
                ));
            }
        }
        self.cheats = cheats;
        Ok(())
    }

    fn apply_cheats(&mut self) {
        let pc = self.cpu.pc;
        if !(0x2000..0xa000).contains(&pc) {
            return;
        }
        let window = usize::from((pc - 0x2000) >> 13);
        let BankSource::Cart(slot) = self.bus.banks[window].source else {
            return;
        };
        let Some(cart) = self.bus.carts.get(slot).and_then(Option::as_ref) else {
            return;
        };
        for cheat in &self.cheats {
            if cheat.cart_crc == cart.original_crc && cheat.cart_size == cart.file_size {
                match cheat.address {
                    0x0080..=0x03ff => self.bus.ram[cheat.address as usize] = cheat.value,
                    0xe000..=0xffff => {
                        self.bus.ext_ram[(cheat.address - 0xe000) as usize] = cheat.value
                    }
                    _ => unreachable!("validated when cheats are installed"),
                }
            }
        }
    }

    /// Runs the CPU at `percent` of its stock speed, clamped to
    /// [`OVERCLOCK_MIN`]..=[`OVERCLOCK_MAX`]. Vblank, timers, the clock timer
    /// and sound stay on the real machine clock, so only the time the game's
    /// code (and, with [`Self::set_dma_timing`], its DMA transfers) takes
    /// shrinks. The setting survives resets and save-state loads, and can be
    /// changed at any instruction boundary. High-refresh Sonic temporarily
    /// overrides it to 8x; removing that patch restores the requested setting.
    pub fn set_overclock(&mut self, percent: u32) {
        self.overclock_setting = percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX);
        self.update_overclock();
    }

    fn update_overclock(&mut self) {
        let percent = self.patch_overclock().unwrap_or(self.overclock_setting);
        if percent != self.overclock {
            self.overclock = percent;
            self.overclock_remainder = 0;
            self.update_dma_cost();
        }
    }

    /// Whether DMA transfers take time (see [`Self::set_dma_timing`]).
    pub fn dma_timing(&self) -> bool {
        self.dma_timing
    }

    /// Whether BIOS auto power-off is disabled for this machine.
    pub fn auto_power_off_disabled(&self) -> bool {
        self.auto_power_off_disabled
    }

    /// Whether this BIOS is verified for auto-power-off control.
    pub fn auto_power_off_disable_supported(&self) -> bool {
        self.auto_power_off_disable_supported
    }

    /// Disables the known BIOS's inactivity shutdown. This host setting
    /// survives resets and save-state loads.
    pub fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        self.auto_power_off_disabled = disabled;
    }

    /// Gives each DMA transfer an estimated hardware cost
    /// ([`DMA_CYCLES_PER_KILOPIXEL`]) instead of making it free as in MAME.
    /// The transfer still completes and raises its interrupt at once, so the
    /// halted CPU wakes without delay; the cost is then paid as bus
    /// contention, slowing the CPU to half speed until it has been absorbed
    /// (a halted CPU absorbs it without slowing). Keeping the wait out of the
    /// interrupt-masked blit routine means latched timer requests are taken
    /// promptly, as games such as Batman and Robin require. The overclock
    /// shortens the cost in proportion. Disabling it drops any outstanding
    /// cost. The setting survives resets and save-state loads.
    pub fn set_dma_timing(&mut self, enabled: bool) {
        self.dma_timing = enabled;
        self.update_dma_cost();
        if !enabled {
            self.bus.dma_busy = 0;
        }
    }

    fn update_dma_cost(&mut self) {
        self.bus.dma_cycles_per_kilopixel = if self.dma_timing {
            DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / self.overclock
        } else {
            0
        };
    }

    /// Whether interrupt requests latch as on hardware (see [`Self::set_irq_latch`]).
    pub fn irq_latch(&self) -> bool {
        self.cpu.irq_latch
    }

    /// Latches maskable interrupt requests in IR0/IR1 until the CPU can
    /// accept them, as the SM8521 does, instead of dropping requests that
    /// arrive while interrupts are masked (MAME).
    pub fn set_irq_latch(&mut self, enabled: bool) {
        self.cpu.irq_latch = enabled;
        self.bus.irq_latch = enabled;
    }

    /// Converts a step's CPU cycles into machine-clock cycles. Halted slices
    /// already measure machine time and are not scaled.
    fn machine_cycles(&mut self, info: &StepInfo) -> u32 {
        if info.halted || self.overclock == OVERCLOCK_STOCK {
            return info.cycles;
        }
        let scaled = info.cycles * OVERCLOCK_STOCK + self.overclock_remainder;
        self.overclock_remainder = scaled % self.overclock;
        scaled / self.overclock
    }

    /// Inserts a cartridge, replacing any in the slot. Its patches' display
    /// holds take effect immediately; replacing the same ROM while changing
    /// presentation patches preserves an active hold when its points do not
    /// change.
    pub fn insert_cart(&mut self, slot: usize, cart: Cart) {
        let same_image = self.bus.carts[slot].as_ref().is_some_and(|current| {
            current.file_size == cart.file_size
                && current.file_crc == cart.file_crc
                && current.original_crc == cart.original_crc
        });
        self.bus.carts[slot] = Some(cart);
        if !same_image {
            self.clear_provenance();
        }
        self.refresh_display_holds(same_image);
        self.refresh_runtime_effect();
        self.refresh_enhancements();
    }

    pub fn eject_cart(&mut self, slot: usize) -> Option<Cart> {
        let cart = self.bus.carts[slot].take();
        self.clear_provenance();
        self.refresh_display_holds(false);
        self.refresh_runtime_effect();
        self.refresh_enhancements();
        cart
    }

    /// Enhancement ids the inserted carts' patches request, in slot order.
    pub fn requested_enhancements(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.bus
            .carts
            .iter()
            .flatten()
            .flat_map(|cart| cart.patches.iter().filter_map(|patch| patch.enhancement))
    }

    /// Ids of the enhancements currently built and active.
    pub fn active_enhancements(&self) -> Vec<&'static str> {
        self.enhancements.iter().map(|e| e.id()).collect()
    }

    fn refresh_enhancements(&mut self) {
        let mut ids: Vec<&'static str> = self.requested_enhancements().collect();
        let mut seen = Vec::new();
        ids.retain(|id| {
            let new = !seen.contains(id);
            seen.push(*id);
            new
        });
        self.enhancements = ids.into_iter().filter_map(crate::enhance::create).collect();
    }

    fn refresh_runtime_effect(&mut self) {
        let runtime_patch = self
            .bus
            .carts
            .iter()
            .enumerate()
            .filter_map(|(slot, cart)| Some((slot, cart.as_ref()?)))
            .find_map(|(slot, cart)| {
                cart.patches
                    .iter()
                    .find(|patch| patch.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh))
                    .or_else(|| {
                        cart.patches
                            .iter()
                            .find(|patch| patch.runtime_effect.is_some())
                    })
                    .and_then(|patch| patch.runtime_effect.map(|effect| (slot, effect)))
            });
        if self.runtime_effect != runtime_patch.map(|(_, effect)| effect)
            || self.runtime_cart_slot != runtime_patch.map(|(slot, _)| slot)
        {
            self.runtime_effect = runtime_patch.map(|(_, effect)| effect);
            self.runtime_cart_slot = runtime_patch.map(|(slot, _)| slot);
            self.sonic_physics = crate::sonic_physics::State::default();
            self.sonic_timing = crate::sonic_physics::Timing::default();
            self.cancel_sonic_draw_only();
            self.last_paced_frame = None;
        }
        self.update_overclock();
    }

    fn refresh_display_holds(&mut self, preserve_active: bool) {
        let display_holds = self
            .bus
            .carts
            .iter()
            .enumerate()
            .filter_map(|(slot, cart)| Some((slot, cart.as_ref()?)))
            .flat_map(|(slot, cart)| {
                cart.patches
                    .iter()
                    .flat_map(|patch| patch.display_holds)
                    .map(move |hold| HoldPoint {
                        window: (hold.entry as usize - 0x2000) / 0x2000,
                        bank: Bank {
                            source: BankSource::Cart(slot),
                            offset: (hold.mmu as u32) << 13,
                        },
                        entry: hold.entry,
                    })
            })
            .collect();
        if !preserve_active || self.display_holds != display_holds {
            self.display_hold = None;
        }
        self.display_holds = display_holds;
    }

    /// Whether a patch is currently holding the last completed frame on screen.
    pub fn display_hold_active(&self) -> bool {
        self.display_hold.is_some()
    }

    /// Cold boot: clears all RAM, then resets CPU and machine.
    pub fn power_on(&mut self) {
        self.bus.power_on();
        self.cpu = Cpu::new();
        self.cpu.irq_latch = self.bus.irq_latch;
        self.cpu.reset(&mut self.bus);
        self.cycles = 0;
        self.frame = 0;
        self.overclock_remainder = 0;
        self.sonic_physics = crate::sonic_physics::State::default();
        self.sonic_timing = crate::sonic_physics::Timing::default();
        self.cancel_sonic_draw_only();
        self.last_paced_frame = None;
        self.framebuffer.fill(4);
        self.display_hold = None;
        self.launch = LaunchState::Bios;
        self.frame_owner = FrameOwner::Bios;
        self.clear_graphics_trace(false);
        self.clear_provenance();
    }

    /// Warm reset (RAM contents survive), as MAME's soft reset.
    pub fn reset(&mut self) {
        self.bus.machine_reset();
        self.cpu.reset(&mut self.bus);
        self.display_hold = None;
        self.sonic_physics = crate::sonic_physics::State::default();
        self.sonic_timing = crate::sonic_physics::Timing::default();
        self.cancel_sonic_draw_only();
        self.last_paced_frame = None;
        // The presented frame keeps its owner until the BIOS draws.
        self.launch = LaunchState::Bios;
        self.clear_graphics_trace(true);
    }

    /// Enable or disable host-only DMA and VRAM-write diagnostics.
    pub fn set_graphics_tracing(&mut self, enabled: bool) {
        if enabled {
            if self.bus.graphics_trace.is_none() {
                let partial = self.cycles != vblank_cycle(self.frame);
                self.bus.graphics_trace = Some(GraphicsTrace::new(self.frame + 1, partial));
            }
        } else {
            self.bus.graphics_trace = None;
        }
    }

    /// Enable or disable host-only colour provenance tracking. Pixels drawn
    /// before tracking starts have unknown origin until they are redrawn.
    pub fn set_colour_tracking(&mut self, enabled: bool) {
        if !enabled {
            self.bus.provenance = None;
        } else if self.bus.provenance.is_none() {
            self.bus.provenance = Some(Box::default());
        }
    }

    pub fn colour_tracking(&self) -> bool {
        self.bus.provenance.is_some()
    }

    /// Provenance tags of the presented frame, while tracking.
    pub fn screen_tags(&self) -> Option<&[u32]> {
        self.bus.provenance.as_deref().map(|p| p.screen())
    }

    /// Installs or removes the colour pack. Installing one starts tracking;
    /// removing it leaves tracking as it was.
    pub fn set_colour_pack(&mut self, pack: Option<crate::colour_pack::ColourPack>) {
        if pack.is_some() {
            self.set_colour_tracking(true);
        }
        self.colour_pack = pack;
    }

    pub fn colour_pack(&self) -> Option<&crate::colour_pack::ColourPack> {
        self.colour_pack.as_ref()
    }

    pub fn colour_pack_mut(&mut self) -> Option<&mut crate::colour_pack::ColourPack> {
        self.colour_pack.as_mut()
    }

    /// How much of the presented frame the pack colours, while tracking.
    pub fn colour_coverage(&self) -> Option<crate::colour_pack::Coverage> {
        let tags = self.screen_tags()?;
        Some(match &self.colour_pack {
            Some(pack) => pack.coverage(tags, &self.bus.carts),
            None => self.colour_probe().coverage(tags, &self.bus.carts),
        })
    }

    /// The installed pack, or an empty one for the first inserted cartridge,
    /// for resolving tags to file offsets.
    pub fn colour_probe(&self) -> crate::colour_pack::ColourPack {
        use crate::colour_pack::ColourPack;
        match &self.colour_pack {
            Some(pack) => pack.clone(),
            None => self
                .bus
                .carts
                .iter()
                .flatten()
                .next()
                .map(ColourPack::for_cart)
                .unwrap_or_default(),
        }
    }

    pub(crate) fn clear_provenance(&mut self) {
        if let Some(prov) = &mut self.bus.provenance {
            prov.clear();
        }
    }

    /// Writer tag for CPU writes made by the instruction at `pc`.
    fn writer_tag_at(&self, pc: u16) -> u32 {
        use crate::provenance::{TAG_UNKNOWN, TagSource, writer_tag};
        match pc {
            0x1000..=0x1FFF => writer_tag(TagSource::Internal, usize::from(pc - 0x1000)),
            0x2000..=0x9FFF => {
                let bank = self.bus.banks[usize::from((pc - 0x2000) >> 13)];
                let offset = bank.offset as usize + usize::from(pc & 0x1FFF);
                match bank.source {
                    BankSource::Kernel => writer_tag(TagSource::Kernel, offset),
                    BankSource::Cart(slot) => writer_tag(TagSource::Cart(slot), offset),
                }
            }
            _ => TAG_UNKNOWN,
        }
    }

    pub(crate) fn clear_graphics_trace(&mut self, partial: bool) {
        if let Some(trace) = &mut self.bus.graphics_trace {
            trace.reset(self.frame + 1, partial);
        }
    }

    /// Executes one CPU step, servicing DMA, timers and peripheral IRQs.
    pub fn step(&mut self) -> StepInfo {
        if !self.cheats.is_empty() {
            self.apply_cheats();
        }
        self.prevent_bios_auto_power_off();
        if self.bus.provenance.is_some() {
            let writer = self.writer_tag_at(self.cpu.pc);
            if let Some(prov) = &mut self.bus.provenance {
                prov.writer = writer;
            }
        }
        if self.bus.graphics_trace.is_some() {
            self.step_inner::<true>()
        } else {
            self.step_inner::<false>()
        }
    }

    fn prevent_bios_auto_power_off(&mut self) {
        if !self.auto_power_off_disabled
            || !self.auto_power_off_disable_supported
            || !(0x2000..=0x9FFF).contains(&self.cpu.pc)
        {
            return;
        }

        let window = usize::from((self.cpu.pc - 0x2000) >> 13);
        let bank = self.bus.banks[window];
        if bank.source == BankSource::Kernel
            && bank.offset + u32::from(self.cpu.pc & 0x1FFF) == BIOS_AUTO_POWER_OFF_COUNTER_READ
        {
            // Refresh before the shared BIOS routine reads and decrements the
            // counter, including during cartridge gameplay.
            self.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = BIOS_AUTO_POWER_OFF_RESET;
        }
    }

    fn step_inner<const TRACE: bool>(&mut self) -> StepInfo {
        if TRACE {
            let trace = self
                .bus
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = true;
            trace.dmc_written = false;
        }
        let launch_from =
            (self.launch != LaunchState::Launched).then_some((self.cpu.pc, self.cpu.sp));
        let pc = self.cpu.pc;
        if self.sonic_physics.vertical_initialized
            && !crate::sonic_physics::owns_vertical(&self.sonic_physics, &self.bus.ram)
        {
            crate::sonic_physics::release_vertical(&mut self.sonic_physics);
        }
        self.begin_sonic_dispatch(pc);
        self.bus.undo_paused = self.cpu.irq_depth != 0;
        let runtime_hook = self.sonic_physics_hook(pc);
        let physics_timestep = self.sonic_physics_timestep();
        let pace_wait = self.should_wait_for_sonic_flip(pc);
        let info = if pace_wait {
            self.cpu.step_waiting(&mut self.bus)
        } else if let Some(hook) = runtime_hook {
            let physics = &mut self.sonic_physics;
            let timing = &mut self.sonic_timing;
            let death = &mut self.sonic_death;
            let death_period =
                vblank_cycle(crate::sonic_physics::NATIVE_STEP_FRAMES) - vblank_cycle(0);
            let high_refresh = self.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh);
            let cycles = self.cycles;
            let frame = self.frame;
            self.cpu
                .step_with_opcode(&mut self.bus, hook.opcode(), |cpu, bus| {
                    use crate::sonic_physics;
                    match hook {
                        SonicPhysicsHook::Ground => {
                            if high_refresh {
                                sonic_physics::update_ground_substep(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            } else {
                                sonic_physics::update_ground_scaled(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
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
                        SonicPhysicsHook::SpinDash => {
                            // After the ROM copies the launch direction to
                            // facing, preserve its sound setup and launch once.
                            cpu.set_r(5, 0x81);
                            cpu.pc = cpu.pc.wrapping_add(2);
                            sonic_physics::start_spin_dash(physics, &mut bus.ram);
                            timing.horizontal_fraction = 0;
                        }
                        SonicPhysicsHook::Roll => {
                            sonic_physics::update_roll_scaled(
                                physics,
                                &mut bus.ram,
                                physics_timestep,
                                high_refresh,
                            );
                            cpu.pc = 0x6839;
                        }
                        SonicPhysicsHook::CancelSlopeSlide => {
                            sonic_physics::cancel_slope_slide(&mut bus.ram);
                        }
                        SonicPhysicsHook::Jump => {
                            cpu.pc = cpu.pc.wrapping_add(3);
                            // The launch animation spans several substeps;
                            // repeated launch calls must not restart the arc.
                            if !high_refresh || !sonic_physics::owns_vertical(physics, &bus.ram) {
                                sonic_physics::start_jump(physics, &mut bus.ram);
                                if high_refresh {
                                    timing.vertical_fraction = 0;
                                }
                            }
                        }
                        SonicPhysicsHook::AirControl => {
                            cpu.pc = cpu.pc.wrapping_add(3);
                            if high_refresh {
                                sonic_physics::update_air_substep(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            } else {
                                sonic_physics::update_air_scaled(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            }
                        }
                        SonicPhysicsHook::Gravity => {
                            if high_refresh {
                                sonic_physics::update_vertical_substep(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            } else {
                                sonic_physics::update_vertical_scaled(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            }
                        }
                        // `23:6986`: keep path mode (skip to `69BE`) or drop
                        // it (`6990: bclr $EC,#0`).
                        SonicPhysicsHook::LoopSpeedCheck => {
                            cpu.pc = if sonic_physics::loop_speed_reached(&bus.ram) {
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
                                sonic_physics::update_ground_substep(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
                            } else {
                                sonic_physics::update_ground_scaled(
                                    physics,
                                    &mut bus.ram,
                                    physics_timestep,
                                );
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
                            let velocity = sonic_physics::horizontal_velocity(
                                physics,
                                &bus.ram,
                                cpu.r(1) as i8,
                            );
                            cpu.set_r(1, timing.horizontal_delta(velocity) as u8);
                            cpu.pc = cpu.pc.wrapping_add(1);
                        }
                        SonicPhysicsHook::VerticalMotion => {
                            let velocity =
                                sonic_physics::vertical_velocity(physics, &bus.ram, cpu.r(1) as i8);
                            cpu.set_r(1, timing.vertical_delta(velocity) as u8);
                            cpu.pc = cpu.pc.wrapping_add(1);
                        }
                        // `7EDA: mov $E4, #$24` / `7EF3: clr $E9; clr $E4`.
                        SonicPhysicsHook::DeathStart(rising) => {
                            let (speed, position) = if rising {
                                (0x24, bus.ram[0xE9])
                            } else {
                                (0, 0)
                            };
                            bus.ram[0xE4] = speed;
                            bus.ram[0xE9] = position;
                            let after_rise =
                                (!rising && death.active && death.rising && death.exit_pending)
                                    .then(|| {
                                        (
                                            death.progress
                                                + cycles.saturating_sub(death.last_cycle),
                                            death.position,
                                        )
                                    });
                            *death =
                                SonicDeath::start(rising, speed, position, cycles, death_period);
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
                                    bus.ram[0xE4],
                                    bus.ram[0xE9],
                                    cycles,
                                    death_period,
                                );
                            }
                            match death.advance(cycles, death_period) {
                                Ok(position) => {
                                    bus.ram[0xE4] = death.speed;
                                    bus.ram[0xE9] = position;
                                    cpu.pc = if rising { 0x7EE5 } else { 0x7EFF };
                                }
                                Err((speed, position)) => {
                                    bus.ram[0xE4] = speed;
                                    bus.ram[0xE9] = position;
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
                                bus.ram[0xE9] <= 0x14
                            } else {
                                bus.ram[0xE9] >= 0xBA
                            };
                            if done {
                                death.active = rising;
                                cpu.pc = if rising { 0x7EF3 } else { 0x7F0D };
                            } else {
                                cpu.pc = if rising { 0x7EDD } else { 0x7EF7 };
                            }
                        }
                    }
                })
        } else {
            self.cpu.step(&mut self.bus)
        };
        if pc == 0x55BD
            && self.sonic_bank_mapped(pc, 0x20)
            && !pace_wait
            && !info.halted
            && info.took_interrupt.is_none()
            && self.runtime_effect.is_some()
        {
            self.last_paced_frame = Some(self.frame);
        }
        if let Some(dispatch) = &self.sonic_dispatch {
            if self.cpu.irq_depth == 0 && self.cpu.sp > dispatch.entry_sp {
                let dispatch = self.sonic_dispatch.take().expect("dispatch in progress");
                if dispatch.draw_only {
                    self.bus.undo_writes();
                } else {
                    let motion = &mut self.sonic_enemy_motion;
                    motion.drawn = dispatch.objects;
                    motion.period = motion
                        .tick_cycle
                        .map(|last| dispatch.start_cycle.saturating_sub(last));
                    motion.tick_cycle = Some(dispatch.start_cycle);
                }
            } else if self.frame > dispatch.start_frame + 2 {
                // Never returned (scene change or stack reset): keep its effects.
                self.cancel_sonic_draw_only();
            }
        }
        if let Some((pc, sp)) = launch_from {
            self.track_cart_launch(pc, sp, &info);
        }
        if TRACE {
            let trace = self
                .bus
                .graphics_trace
                .as_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = false;
            if trace.dmc_written && !info.halted {
                trace.start_pc = Some(self.cpu.last_pc);
            }
        }
        if info.halted {
            if self.sonic_dispatch.is_some() && self.bus.ram[regs::DMC as usize] & 0x80 != 0 {
                self.track_sonic_enemy_blit();
            }
            self.bus.handle_dma();
        }
        let mut cycles = self.machine_cycles(&info);
        // Interrupt handlers run at full speed: on hardware the transfer runs
        // while the BIOS blit routine waits, and slowing handlers lets
        // Batman's PCM handler starve its re-entrant game tick.
        if info.halted || self.cpu.irq_depth == 0 {
            cycles += self.bus.dma_contention(cycles, info.halted);
        }
        self.bus.tick_timers(cycles);
        self.bus.audio.tick(cycles, &self.bus.ram);
        self.cycles += cycles as u64;
        self.flush_irqs();
        if !self.display_holds.is_empty() {
            self.track_display_hold();
        }
        if self.cycles >= vblank_cycle(self.frame + 1) {
            self.vblank();
        }
        info
    }

    fn sonic_bank_mapped(&self, pc: u16, bank_number: u8) -> bool {
        if !(0x2000..0xA000).contains(&pc) {
            return false;
        }
        let window = usize::from((pc - 0x2000) >> 13);
        self.runtime_cart_slot.is_some_and(|slot| {
            self.bus.banks[window]
                == (Bank {
                    source: BankSource::Cart(slot),
                    offset: u32::from(bank_number) << 13,
                })
        })
    }

    fn should_wait_for_sonic_flip(&self, pc: u16) -> bool {
        let vblanks_per_loop = match self.runtime_effect {
            Some(RuntimeEffect::SonicJamPhysics { vblanks_per_loop }) => vblanks_per_loop,
            // The rest of the death sequence (`23:7EBD`, `$DF` 0D) has its own
            // flip loops outside the substepped movement; at the high-refresh
            // CPU speed they would play several times too fast. The arc
            // itself is substepped (see [`SonicDeath`]) and renders freely.
            Some(RuntimeEffect::SonicJamHighRefresh)
                if self.bus.ram[0xDF] == 0x0D && !self.sonic_death.active =>
            {
                crate::sonic_physics::NATIVE_STEP_FRAMES as u8
            }
            _ => return false,
        };
        if pc != 0x55BD || !self.sonic_bank_mapped(pc, 0x20) {
            return false;
        }
        self.last_paced_frame
            .is_some_and(|last| self.frame.saturating_sub(last) < u64::from(vblanks_per_loop))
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
    fn begin_sonic_dispatch(&mut self, pc: u16) {
        if self.sonic_dispatch.is_none()
            && self.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh)
            && !self.cpu.halted
            && pc == 0x602E
            && self.sonic_bank_mapped(pc, 0x26)
        {
            let draw_only = !self.sonic_timing.native_tick;
            self.sonic_dispatch = Some(SonicDispatch {
                entry_sp: self.cpu.sp,
                start_frame: self.frame,
                start_cycle: self.cycles,
                draw_only,
                objects: Vec::new(),
            });
            if draw_only {
                self.bus.undo_log = Some(Vec::new());
            }
        }
    }

    /// A dispatcher blit is about to run: note whose it is and, on an extra
    /// render, draw it part of the way back to where the last tick drew it.
    fn track_sonic_enemy_blit(&mut self) {
        let ram = &self.bus.ram;
        let position = (
            u16::from_be_bytes([ram[0xF4], ram[0xF5]]),
            u16::from_be_bytes([ram[0xF6], ram[0xF7]]),
        );
        let Some(dispatch) = &mut self.sonic_dispatch else {
            return;
        };
        if dispatch.objects.last() != Some(&position) {
            dispatch.objects.push(position);
        }
        if !dispatch.draw_only {
            return;
        }
        let index = dispatch.objects.len() - 1;
        let motion = &self.sonic_enemy_motion;
        let (Some(&drawn), Some(tick_cycle), Some(period)) =
            (motion.drawn.get(index), motion.tick_cycle, motion.period)
        else {
            return;
        };
        if period == 0 || period > vblank_cycle(10) - vblank_cycle(0) {
            return;
        }
        // Offset from the new position back to the one drawn on the tick.
        let back_x = i32::from(drawn.0.wrapping_sub(position.0) as i16);
        let back_y = i32::from(drawn.1.wrapping_sub(position.1) as i16);
        if back_x.abs() > MAX_ENEMY_STEP || back_y.abs() > MAX_ENEMY_STEP {
            return;
        }
        let remaining =
            1.0 - self.cycles.saturating_sub(tick_cycle).min(period) as f64 / period as f64;
        let shift = |back: i32| (f64::from(back) * remaining).round() as i32;
        // Blit X runs down the screen (world Y), blit Y across it (world X).
        let (shift_x, shift_y) = (shift(back_y), shift(back_x));
        if (shift_x, shift_y) != (0, 0) {
            self.bus.dma_shift = Some((shift_x, shift_y));
        }
    }

    /// Whether a high-refresh extra render is inside the object dispatcher,
    /// whose RAM writes will be undone on return. Diagnostic only.
    pub fn sonic_draw_only_active(&self) -> bool {
        self.sonic_dispatch.as_ref().is_some_and(|d| d.draw_only)
    }

    pub(crate) fn cancel_sonic_draw_only(&mut self) {
        self.sonic_dispatch = None;
        self.sonic_enemy_motion = SonicEnemyMotion::default();
        self.sonic_death = SonicDeath::default();
        self.bus.undo_log = None;
        self.bus.dma_shift = None;
    }

    fn sonic_physics_hook(&self, pc: u16) -> Option<SonicPhysicsHook> {
        if !matches!(
            self.runtime_effect,
            Some(RuntimeEffect::SonicJamPhysics { .. } | RuntimeEffect::SonicJamHighRefresh)
        ) {
            return None;
        }
        let high_refresh = self.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh);
        if high_refresh && !self.sonic_timing.native_tick {
            if pc == 0x4DAA && self.sonic_bank_mapped(pc, 0x20) {
                return Some(SonicPhysicsHook::SkipClock(0x4DB4));
            }
            if pc == 0x679D && self.sonic_bank_mapped(pc, 0x25) {
                return Some(SonicPhysicsHook::SkipClock(0x67A4));
            }
            if pc == 0x6311 && self.sonic_bank_mapped(pc, 0x24) {
                return Some(SonicPhysicsHook::SkipClock(0x6323));
            }
            // ROM friction (`6850`, speed - 1) and the airborne decelerate-to-4
            // (`6860`) are per-loop steps. Where our movement model does not
            // replace them (e.g. the `$DF` 20 landing), run them only on
            // native ticks, or extra renders bleed momentum on landing.
            if matches!(pc, 0x6850 | 0x6860)
                && self.sonic_bank_mapped(pc, 0x29)
                && !self.sonic_ground_mode()
                && !(self.bus.ram[0xEC] & 0x08 != 0
                    && crate::sonic_physics::owns_vertical(&self.sonic_physics, &self.bus.ram))
            {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if self.sonic_bank_mapped(pc, 0x24) && matches!(pc, 0x6506 | 0x6B48 | 0x66C6) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if self.sonic_bank_mapped(pc, 0x23) && matches!(pc, 0x6602 | 0x661C | 0x7FA4) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            if pc == 0x6E93 && self.sonic_bank_mapped(pc, 0x29) {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
            // Original arcs (springs/knockback) keep the ROM's forces, but
            // apply them at native cadence rather than once per render. The
            // jump launch (`$DF` 07) is not one: `23:616B` sets airborne before
            // our `68A0` hook takes the arc, and skipping that path lets the
            // floor snap (`23:7290`) cancel the jump into the ROM's own arc.
            if self.bus.ram[0xEC] & 0x08 != 0
                && self.bus.ram[0xDF] != 0x07
                && !crate::sonic_physics::owns_vertical(&self.sonic_physics, &self.bus.ram)
                && matches!(pc, 0x676A | 0x6980)
                && self.sonic_bank_mapped(pc, 0x29)
            {
                return Some(SonicPhysicsHook::SkipAnimation);
            }
        }
        if self.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh)
            && self.sonic_bank_mapped(pc, 0x23)
        {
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
                        && (self.sonic_ground_mode()
                            || self.sonic_roll_mode()
                            || self.bus.ram[0xEC] & 0x09 == 0x08
                            || crate::sonic_physics::owns_vertical(
                                &self.sonic_physics,
                                &self.bus.ram,
                            )) =>
                {
                    return Some(SonicPhysicsHook::ContinuousHorizontal);
                }
                0x653F if self.bus.ram[0xEC] & 0x09 == 0x08 => {
                    return Some(SonicPhysicsHook::ContinuousVertical);
                }
                0x651A => return Some(SonicPhysicsHook::HorizontalMotion),
                0x6562 => return Some(SonicPhysicsHook::VerticalMotion),
                _ => {}
            }
        }
        // Path type 1 (running loops inside trees) wants the original speed
        // scale (`$E1` > 0x13 of 0x1F); judge it against our top speed.
        if pc == 0x6986 && self.sonic_bank_mapped(pc, 0x23) {
            return Some(SonicPhysicsHook::LoopSpeedCheck);
        }
        if !self.sonic_bank_mapped(pc, 0x29) {
            return None;
        }

        let owns_vertical = crate::sonic_physics::owns_vertical(&self.sonic_physics, &self.bus.ram);
        match pc {
            0x67F4 if self.sonic_roll_mode() => Some(SonicPhysicsHook::SpinDash),
            0x6816 if self.sonic_roll_mode() => Some(SonicPhysicsHook::Roll),
            // Friction (6850) and decelerate-to-4 (6860) also run while
            // airborne; skip them for our own arcs so momentum carries.
            0x6850 | 0x6860
                if self.sonic_ground_mode() || self.bus.ram[0xEC] & 0x08 != 0 && owns_vertical =>
            {
                Some(SonicPhysicsHook::Ground)
            }
            0x6871 if self.sonic_ground_mode() && matches!(self.bus.ram[0xDF], 0x01 | 0x1A) => {
                Some(SonicPhysicsHook::Ground)
            }
            0x6831 if self.sonic_ground_mode() => Some(SonicPhysicsHook::PreserveGroundVelocity),
            // The game's own spin dash release (`$DF` 09, table speed with
            // bit 5 set) under high refresh: launch a little faster.
            0x6831
                if self.runtime_effect == Some(RuntimeEffect::SonicJamHighRefresh)
                    && self.bus.ram[0xDF] == 0x09 =>
            {
                Some(SonicPhysicsHook::BoostSpinDashLaunch)
            }
            // Tree loop path (`$EC` bit 0, `$023C` = 1), reached from `6737`
            // with a direction held; released, the game coasts without friction.
            0x6740
                if self.bus.ram[0xEC] & 0x09 == 0x01
                    && self.bus.ram[0x023C] == 1
                    && self.bus.ram[0xEA] & 0x0C != 0 =>
            {
                Some(SonicPhysicsHook::LoopRun)
            }
            // `add $E3, r0; ret`: replaced by `ret` when the slide hinders.
            0x6968
                if (self.sonic_ground_mode() || self.sonic_roll_mode())
                    && crate::sonic_physics::slope_slide_hinders(&self.bus.ram) =>
            {
                Some(SonicPhysicsHook::CancelSlopeSlide)
            }
            // The launch runs twice in `$DF` 07; keep the second pass ours even
            // if jump was already let go, so a tap still gives a short hop.
            0x68A0
                if self.bus.ram[0xEA] & 0x80 != 0
                    || owns_vertical && self.bus.ram[0xDF] == 0x07 =>
            {
                Some(SonicPhysicsHook::Jump)
            }
            0x69CF
                if owns_vertical
                    && self.bus.ram[0xDF] < 0x21
                    && !matches!(self.bus.ram[0xDF], 0x09 | 0x0B) =>
            {
                Some(SonicPhysicsHook::AirControl)
            }
            0x69DC if owns_vertical && self.bus.ram[0xDF] != 0x24 => {
                Some(SonicPhysicsHook::Gravity)
            }
            _ => None,
        }
    }

    fn sonic_physics_timestep(&self) -> i32 {
        if matches!(
            self.runtime_effect,
            Some(RuntimeEffect::SonicJamHighRefresh)
        ) {
            self.sonic_timing.timestep
        } else {
            crate::sonic_physics::SCALE
        }
    }

    /// Grounded running states. The tree loop path (`$EC` bit 0 with
    /// `$023C` = 1, `29:6737`) is handled by `LoopRun` instead.
    fn sonic_ground_mode(&self) -> bool {
        let ram = &self.bus.ram;
        ram[0xEC] & 0x08 == 0
            && matches!(ram[0xDF], 0x00 | 0x01 | 0x1A)
            && !(ram[0xEC] & 0x01 != 0 && ram[0x023C] == 1)
    }

    fn sonic_roll_mode(&self) -> bool {
        self.bus.ram[0xEC] & 0x09 == 0 && self.bus.ram[0xDF] == 0x0B
    }

    /// The BIOS probes the cartridge entry with calls (the stack grows) and
    /// launches it with a jump: the first kernel-to-cartridge transfer that
    /// leaves the stack pointer unchanged.
    fn track_cart_launch(&mut self, pc: u16, sp: u16, info: &StepInfo) {
        if !info.halted
            && self.cpu.sp == sp
            && !self.in_cart_window(pc)
            && self.in_cart_window(self.cpu.pc)
        {
            self.launch = LaunchState::Launched;
            self.frames_since_launch = 0;
        }
    }

    fn in_cart_window(&self, pc: u16) -> bool {
        (0x2000..0xA000).contains(&pc)
            && matches!(
                self.bus.banks[usize::from((pc - 0x2000) >> 13)].source,
                BankSource::Cart(_)
            )
    }

    /// Records who drew the frame just rendered. The main menu means the
    /// BIOS is back in charge, whatever happened before.
    fn track_frame_owner(&mut self) {
        if self.launch != LaunchState::Bios
            && crate::presentation::bios_menu_visible(&self.framebuffer)
        {
            self.launch = LaunchState::Bios;
        }
        self.frame_owner = match self.launch {
            LaunchState::Unknown => FrameOwner::Unknown,
            LaunchState::Bios => FrameOwner::Bios,
            LaunchState::Launched => FrameOwner::Cartridge,
        };
        match self.frame_owner {
            FrameOwner::Bios => self.last_bios_frame.copy_from_slice(&self.framebuffer[..]),
            FrameOwner::Cartridge => {
                self.frames_since_launch = self.frames_since_launch.saturating_add(1);
            }
            FrameOwner::Unknown => {}
        }
    }

    fn track_display_hold(&mut self) {
        if let Some(hold) = self.display_hold
            && self.cpu.sp > hold.sp
        {
            self.display_hold = None;
        }
        if self.display_hold.is_some() || self.cpu.halted {
            return;
        }
        let pc = self.cpu.pc;
        let banks = &self.bus.banks;
        if self
            .display_holds
            .iter()
            .any(|p| p.entry == pc && banks[p.window] == p.bank)
        {
            self.display_hold = Some(ActiveHold {
                sp: self.cpu.sp,
                since_frame: self.frame,
            });
        }
    }

    fn flush_irqs(&mut self) {
        let mut pending = std::mem::take(&mut self.bus.irq_requests);
        while pending != 0 {
            let line = pending.trailing_zeros() as u8;
            pending &= pending - 1;
            let irq = match line {
                1 => Irq::Dma,
                2 => Irq::Tim0,
                5 => Irq::Lcdc,
                6 => Irq::Tim1,
                7 => Irq::Ck,
                _ => continue,
            };
            self.cpu.set_irq(&mut self.bus, irq, true);
        }
    }

    fn vblank(&mut self) {
        self.frame += 1;
        let held = self
            .display_hold
            .is_some_and(|hold| self.frame - hold.since_frame <= MAX_HELD_FRAMES);
        if !held {
            self.render();
            self.track_frame_owner();
        }
        if let Some(trace) = &mut self.bus.graphics_trace {
            trace.finish_frame(self.frame);
        }
        self.cpu.set_irq(&mut self.bus, Irq::Lcdc, true);
    }

    /// Runs until `target` cycles have elapsed or a debug stop condition occurs.
    pub fn run_until(&mut self, target: u64) -> StopReason {
        let check_bp = !self.breakpoints.is_empty();
        while self.cycles < target {
            let info = self.step();
            if let Some(hit) = self.bus.watch_hit.take() {
                return StopReason::WriteWatch {
                    pc: self.cpu.last_pc,
                    addr: hit.addr,
                    value: hit.value,
                };
            }
            if self.break_on_unknown
                && let Some(op) = info.unknown_opcode
            {
                return StopReason::UnknownOpcode {
                    pc: self.cpu.last_pc,
                    op,
                };
            }
            if check_bp && !self.cpu.halted && self.breakpoints.contains(&self.cpu.pc) {
                return StopReason::Breakpoint(self.cpu.pc);
            }
        }
        StopReason::Done
    }

    /// Runs until the next vblank (one emulated frame).
    pub fn run_frame(&mut self) -> StopReason {
        let target = vblank_cycle(self.frame + 1);
        self.run_until(target)
    }

    /// Renders VRAM into [`Self::framebuffer`] the way MAME's scanline timer does.
    ///
    /// The LCD scans columns: VRAM row `x` (40 bytes) holds the 160 vertical
    /// pixels of screen column `x`, two bits each, MSB first.
    pub fn render(&mut self) {
        let lcdc = self.bus.reg(regs::LCDC);
        if lcdc & 0x80 == 0 {
            self.framebuffer.fill(0);
            if let Some(prov) = &mut self.bus.provenance {
                prov.capture_screen(None);
            }
            return;
        }
        let base = if lcdc & 0x40 != 0 { 0x2000 } else { 0 };
        if let Some(prov) = &mut self.bus.provenance {
            prov.capture_screen(Some(base));
        }
        let pal = lcd_palette(lcdc);
        for x in 0..SCREEN_WIDTH {
            let line = &self.bus.vram[base + 40 * x..base + 40 * x + 40];
            for (i, &p) in line.iter().enumerate() {
                for k in 0..4 {
                    let y = i * 4 + k;
                    self.framebuffer[y * SCREEN_WIDTH + x] = pal[((p >> (6 - 2 * k)) & 3) as usize];
                }
            }
        }
    }

    /// The last frame as packed RGBA8.
    pub fn framebuffer_rgba(&self) -> Vec<u8> {
        self.framebuffer_rgba_with_bios_color(false)
    }

    /// The last frame as RGBA8, applying enabled cartridge effects and
    /// optionally applying BIOS colour to every BIOS-owned frame.
    pub fn framebuffer_rgba_with_bios_color(&self, enabled: bool) -> Vec<u8> {
        let bios = self.bus.bios.info();
        let bios_scene = enabled
            .then(|| {
                crate::presentation::bios_color_scene_for_owner(
                    &self.framebuffer,
                    bios,
                    self.frame_owner,
                )
            })
            .flatten();
        let mut claimed = false;
        let mut rgba = match bios_scene {
            Some(scene) => crate::bios_color::bios_scene_rgba(&self.framebuffer, scene),
            None => {
                let mut rgba = crate::presentation::lcd_rgba(&self.framebuffer);
                let ctx = crate::enhance::PresentCtx {
                    framebuffer: &self.framebuffer,
                    bios,
                    owner: self.frame_owner,
                };
                claimed = self.enhancements.iter().any(|e| e.present(&ctx, &mut rgba));
                rgba
            }
        };
        if enabled
            && self.frame_owner == FrameOwner::Cartridge
            && self.frames_since_launch <= crate::presentation::LAUNCH_CARRY_FRAMES
        {
            crate::presentation::carry_launch_columns(
                &mut rgba,
                &self.framebuffer,
                &self.last_bios_frame,
                bios,
            );
        }
        if !claimed {
            self.apply_colour_pack(&mut rgba);
        }
        rgba
    }

    /// Colours cartridge frames with the pack; BIOS frames keep their own
    /// treatment (frames an enhancement coloured are skipped by the caller).
    fn apply_colour_pack(&self, rgba: &mut [u8]) {
        let (Some(pack), Some(tags)) = (&self.colour_pack, self.screen_tags()) else {
            return;
        };
        if self.frame_owner == FrameOwner::Bios {
            return;
        }
        pack.apply(rgba, &self.framebuffer[..], tags, &self.bus.carts);
    }

    /// Whether this system uses one of the BIOS pairs supported by BIOS colour.
    pub fn bios_color_supported(&self) -> bool {
        crate::presentation::bios_color_supported(self.bus.bios.info())
    }

    /// Which code drew the presented frame.
    pub fn frame_owner(&self) -> FrameOwner {
        self.frame_owner
    }

    /// The BIOS scene currently presented, if any.
    pub fn bios_color_scene(&self) -> Option<crate::presentation::BiosColorScene> {
        crate::presentation::bios_color_scene_for_owner(
            &self.framebuffer,
            self.bus.bios.info(),
            self.frame_owner,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    fn sonic_speed_cart() -> Cart {
        let patch = crate::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
        cart.original_crc = patch.cart_crc;
        cart
    }

    #[test]
    fn high_refresh_overclock_restores_configured_speed_and_dma_cost() {
        let patch = crate::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let original = sonic_speed_cart();
        for slot in 0..2 {
            for speed in [OVERCLOCK_STOCK, 250, 800] {
                let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
                let mut system = System::new(bios);
                system.set_dma_timing(true);
                system.set_overclock(speed);
                system.overclock_remainder = 1;
                system.insert_cart(slot, original.clone().with_patches(&[patch]).unwrap());
                assert_eq!(system.overclock(), 800);
                assert_eq!(system.patch_overclock(), Some(800));
                assert_eq!(
                    system.bus.dma_cycles_per_kilopixel,
                    DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / 800
                );
                if speed != 800 {
                    assert_eq!(system.overclock_remainder, 0);
                }

                let state = system.save_state();
                system.power_on();
                system.reset();
                system.load_state(&state).unwrap();
                assert_eq!(system.overclock(), 800);
                system.insert_cart(slot, original.clone());
                assert_eq!(system.overclock(), speed);
                assert_eq!(system.patch_overclock(), None);
                assert_eq!(
                    system.bus.dma_cycles_per_kilopixel,
                    DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / speed
                );

                system.insert_cart(slot, original.clone().with_patches(&[patch]).unwrap());
                system.set_overclock(150);
                assert_eq!(system.overclock(), 800);
                system.eject_cart(slot);
                assert_eq!(system.overclock(), 150);
            }
        }
    }

    #[test]
    fn high_refresh_overclock_keeps_machine_and_halted_time_unscaled() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        let patch = crate::patches::find("sonic-jam/high-refresh-movement").unwrap();
        let physics = crate::patches::find("sonic-jam/physics").unwrap();
        let original = sonic_speed_cart();
        system.insert_cart(0, original.clone().with_patches(&[physics]).unwrap());
        assert_eq!(system.overclock(), OVERCLOCK_STOCK);
        system.insert_cart(1, original.with_patches(&[patch]).unwrap());
        assert_eq!(system.overclock(), 800);

        let mut info = StepInfo {
            cycles: 800,
            halted: false,
            took_interrupt: None,
            unknown_opcode: None,
        };
        assert_eq!(system.machine_cycles(&info), 100);
        info.halted = true;
        assert_eq!(system.machine_cycles(&info), 800);
        for _ in 0..3 {
            assert_eq!(system.run_frame(), StopReason::Done);
            assert!(system.cycles >= vblank_cycle(system.frame));
            assert!(system.cycles - vblank_cycle(system.frame) < 16);
        }
        system.eject_cart(1);
        assert_eq!(system.overclock(), OVERCLOCK_STOCK);
    }

    #[test]
    fn auto_power_off_override_only_targets_the_verified_kernel_counter_read() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        // Exercise address scoping without requiring local BIOS ROM files.
        system.auto_power_off_disable_supported = true;
        system.set_auto_power_off_disabled(true);

        for launch in [
            LaunchState::Bios,
            LaunchState::Launched,
            LaunchState::Unknown,
        ] {
            system.launch = launch;
            for window in 0..4 {
                system.cpu.pc = 0x3234 + window as u16 * 0x2000;
                system.bus.banks[window] = Bank {
                    source: BankSource::Kernel,
                    offset: 0xA000,
                };
                system.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = 1;
                system.prevent_bios_auto_power_off();
                assert_eq!(
                    system.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER],
                    BIOS_AUTO_POWER_OFF_RESET
                );
            }
        }

        for (pc, source, offset, enabled, supported) in [
            (0x3233, BankSource::Kernel, 0xA000, true, true),
            (0x3235, BankSource::Kernel, 0xA000, true, true),
            (0x3234, BankSource::Kernel, 0x8000, true, true),
            (0x3234, BankSource::Cart(0), 0xA000, true, true),
            (0x1234, BankSource::Kernel, 0xA000, true, true),
            (0xA234, BankSource::Kernel, 0xA000, true, true),
            (0x3234, BankSource::Kernel, 0xA000, false, true),
            (0x3234, BankSource::Kernel, 0xA000, true, false),
        ] {
            system.cpu.pc = pc;
            system.bus.banks[0] = Bank { source, offset };
            system.set_auto_power_off_disabled(enabled);
            system.auto_power_off_disable_supported = supported;
            system.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = 1;
            system.prevent_bios_auto_power_off();
            assert_eq!(system.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER], 1);
        }
    }

    fn cheat_test_system() -> (System, Cheat) {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        let cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        let cheat = Cheat {
            id: "test".into(),
            name: "Test".into(),
            cart_crc: cart.original_crc,
            cart_size: cart.file_size,
            address: 0xe123,
            value: 42,
        };
        system.insert_cart(1, cart);
        system.cpu.pc = 0x2000;
        system.bus.banks[0] = Bank {
            source: BankSource::Cart(1),
            offset: 0,
        };
        (system, cheat)
    }

    #[test]
    fn lights_out_presentation_patch_is_scoped_to_inserted_carts() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        let patch = crate::patches::find("lights-out/colour").unwrap();

        let requested = |s: &System| s.requested_enhancements().collect::<Vec<_>>();
        assert!(requested(&system).is_empty());
        for slot in 0..2 {
            let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
            cart.original_crc = patch.cart_crc;
            cart.patches.push(patch);
            system.insert_cart(slot, cart);
            assert_eq!(requested(&system), ["lights-out/colour"]);
            assert!(system.eject_cart(slot).is_some());
            assert!(requested(&system).is_empty());
        }
    }

    #[test]
    fn presentation_patch_toggle_preserves_an_active_unchanged_display_hold() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        let no_flicker = crate::patches::find("lights-out/no-flicker").unwrap();
        let color = crate::patches::find("lights-out/colour").unwrap();

        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.original_crc = no_flicker.cart_crc;
        cart.patches.push(no_flicker);
        system.insert_cart(0, cart.clone());
        system.display_hold = Some(ActiveHold {
            sp: 0x100,
            since_frame: 10,
        });

        cart.patches.push(color);
        system.insert_cart(0, cart);
        assert_eq!(
            system.display_hold,
            Some(ActiveHold {
                sp: 0x100,
                since_frame: 10,
            })
        );

        let replacement = Cart::from_bytes(&[1; 0x8000]).unwrap();
        system.insert_cart(0, replacement);
        assert_eq!(system.display_hold, None);
    }

    #[test]
    fn cheats_follow_cartridge_execution_and_survive_state_loads() {
        let (mut system, cheat) = cheat_test_system();
        system.set_cheats(vec![cheat.clone()]).unwrap();
        let state = system.save_state();
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 42);
        system.bus.ext_ram[0x123] = 3;
        system.load_state(&state).unwrap();
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 42);

        system.cpu.pc = 0x1000;
        system.bus.ext_ram[0x123] = 3;
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 3);
        system.cpu.pc = 0x2000;
        system.bus.banks[0].source = BankSource::Kernel;
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 3);
        system.bus.banks[0].source = BankSource::Cart(0);
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 3);
        system.bus.banks[0].source = BankSource::Cart(1);
        system.set_cheats(Vec::new()).unwrap();
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 3);
    }

    #[test]
    fn invalid_or_conflicting_cheats_do_not_replace_active_cheats() {
        let (mut system, cheat) = cheat_test_system();
        system.set_cheats(vec![cheat.clone()]).unwrap();
        let mut invalid = cheat.clone();
        invalid.address = 0x20;
        assert!(system.set_cheats(vec![invalid]).is_err());
        assert!(system.set_cheats(vec![cheat.clone(), cheat]).is_err());
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 42);
    }

    #[test]
    fn cheats_match_original_cart_identity_and_can_target_on_chip_ram() {
        let (mut system, mut cheat) = cheat_test_system();
        cheat.address = 0x80;
        system.set_cheats(vec![cheat]).unwrap();
        system.bus.carts[1].as_mut().unwrap().file_crc ^= 1;
        system.step();
        assert_eq!(system.bus.ram[0x80], 42);

        system.bus.ram[0x80] = 3;
        system.insert_cart(1, Cart::from_bytes(&[1; 0x8000]).unwrap());
        system.cpu.pc = 0x2000;
        system.step();
        assert_eq!(system.bus.ram[0x80], 3);
    }

    #[test]
    fn cheats_survive_resets_but_not_cartridge_ejection() {
        let (mut system, cheat) = cheat_test_system();
        system.set_cheats(vec![cheat]).unwrap();
        for cold in [false, true] {
            if cold {
                system.power_on();
            } else {
                system.reset();
            }
            system.cpu.pc = 0x2000;
            system.bus.banks[0].source = BankSource::Cart(1);
            system.step();
            assert_eq!(system.bus.ext_ram[0x123], 42);
            system.bus.ext_ram[0x123] = 3;
        }
        system.eject_cart(1);
        system.cpu.pc = 0x2000;
        system.step();
        assert_eq!(system.bus.ext_ram[0x123], 3);
    }

    #[test]
    fn frame_timing_matches_refresh() {
        assert_eq!(vblank_cycle(1), 92_573);
        // 60 seconds worth of frames should land within one frame of 60 * CPU_HZ.
        let frames = 59_732_155 * 60 / 1_000_000;
        let diff = (vblank_cycle(frames) as i64 - (60 * CPU_HZ) as i64).abs();
        assert!(diff < 92_574);
    }
}
