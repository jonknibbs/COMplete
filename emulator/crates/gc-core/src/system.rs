//! The whole machine: CPU + bus + frame timing + LCD rendering.

use crate::bios::Bios;
use crate::cart::Cart;
use crate::cheats::Cheat;
use crate::cpu::{Cpu, Irq, StepInfo};
use crate::graphics::GraphicsTrace;
use crate::memory::{Bank, BankSource, GameComBus};
use crate::patches::MAX_HELD_FRAMES;
use crate::presentation::FrameOwner;
use crate::regs;

/// 11.0592 MHz crystal / 2.
pub const CPU_HZ: u64 = 5_529_600;
/// Refresh rate in micro-hertz (59.732155 Hz, as in MAME).
pub const REFRESH_UHZ: u64 = 59_732_155;
/// Stock CPU speed, as an overclock percentage.
pub const OVERCLOCK_STOCK: u32 = 100;
/// Lowest and highest supported CPU overclock percentages (1x to 4x).
pub const OVERCLOCK_MIN: u32 = 100;
pub const OVERCLOCK_MAX: u32 = 400;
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

/// A display hold in progress: the routine was entered with this stack pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveHold {
    sp: u16,
    since_frame: u64,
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
    /// CPU speed in percent of stock; a host setting, not machine state.
    overclock: u32,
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
            overclock: OVERCLOCK_STOCK,
            overclock_remainder: 0,
            dma_timing: false,
            auto_power_off_disabled: false,
            auto_power_off_disable_supported,
            launch: LaunchState::Bios,
            frame_owner: FrameOwner::Bios,
            frames_since_launch: 0,
            last_bios_frame: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
        };
        s.power_on();
        s
    }

    /// CPU speed in percent of the stock 5.5296 MHz clock.
    pub fn overclock(&self) -> u32 {
        self.overclock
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
    /// changed at any instruction boundary.
    pub fn set_overclock(&mut self, percent: u32) {
        let percent = percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX);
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
        self.refresh_display_holds(same_image);
    }

    pub fn eject_cart(&mut self, slot: usize) -> Option<Cart> {
        let cart = self.bus.carts[slot].take();
        self.refresh_display_holds(false);
        cart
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
        self.framebuffer.fill(4);
        self.display_hold = None;
        self.launch = LaunchState::Bios;
        self.frame_owner = FrameOwner::Bios;
        self.clear_graphics_trace(false);
    }

    /// Warm reset (RAM contents survive), as MAME's soft reset.
    pub fn reset(&mut self) {
        self.bus.machine_reset();
        self.cpu.reset(&mut self.bus);
        self.display_hold = None;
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
        let launch_from = (self.launch != LaunchState::Launched).then_some((self.cpu.pc, self.cpu.sp));
        let info = self.cpu.step(&mut self.bus);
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
        if self.launch != LaunchState::Bios && crate::presentation::bios_menu_visible(&self.framebuffer)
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
            return;
        }
        let base = if lcdc & 0x40 != 0 { 0x2000 } else { 0 };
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
        let mut rgba = crate::presentation::framebuffer_rgba_with_owner(
            &self.framebuffer,
            bios,
            self.frame_owner,
            enabled,
            self.lights_out_color_enabled(),
        );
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
        rgba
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

    /// The verified Lights Out screen currently presented, if its patch is enabled.
    pub fn lights_out_color_scene(&self) -> Option<crate::presentation::LightsOutScene> {
        self.lights_out_color_enabled()
            .then(|| {
                crate::presentation::lights_out_color_scene(&self.framebuffer, self.bus.bios.info())
            })
            .flatten()
    }

    fn lights_out_color_enabled(&self) -> bool {
        self.bus.carts.iter().flatten().any(|cart| {
            cart.patches.iter().any(|patch| {
                patch.presentation_effect
                    == Some(crate::patches::PresentationEffect::LightsOutColor)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    #[test]
    fn auto_power_off_override_only_targets_the_verified_kernel_counter_read() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        // Exercise address scoping without requiring local BIOS ROM files.
        system.auto_power_off_disable_supported = true;
        system.set_auto_power_off_disabled(true);

        for launch in [LaunchState::Bios, LaunchState::Launched, LaunchState::Unknown] {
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

        assert!(!system.lights_out_color_enabled());
        for slot in 0..2 {
            let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
            cart.original_crc = patch.cart_crc;
            cart.patches.push(patch);
            system.insert_cart(slot, cart);
            assert!(system.lights_out_color_enabled());
            assert!(system.eject_cart(slot).is_some());
            assert!(!system.lights_out_color_enabled());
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
