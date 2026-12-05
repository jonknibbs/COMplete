//! The whole machine: CPU + bus + frame timing + LCD rendering.

use crate::bios::Bios;
use crate::bus::{Bank, BankSource, GameComBus, InputState};
use crate::cart::Cart;
use crate::cheats::Cheat;
use crate::cpu::{Cpu, Irq, StepInfo};
use crate::enhance::{StepAction, StepCtx};
use crate::graphics_trace::GraphicsTrace;
use crate::patches::MAX_HELD_FRAMES;
use crate::presentation::FrameOwner;
use crate::regs;

/// 11.0592 MHz crystal / 2.
pub const CPU_HZ: u64 = 5_529_600;

/// Where the BIOS signs extended RAM (AA AA AA AA) once it has initialised it.
pub const BATTERY_SIGNATURE_ADDR: u16 = 0xF3FC;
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
pub use crate::lcd::{PENS, lcd_palette};

pub const SCREEN_WIDTH: usize = 200;
pub const SCREEN_HEIGHT: usize = 160;
// This inactivity countdown is specific to the verified BIOS pair.
/// The id and cart slot an enhancement was built for.
type EnhancementKey = (&'static str, Option<usize>);

/// Section tag prefix for an enhancement finishing a render after its patch
/// was switched off: `retiring:<slot or ->:<id>`.
const RETIRING_PREFIX: &str = "retiring:";

fn retiring_tag((id, slot): EnhancementKey) -> String {
    match slot {
        Some(slot) => format!("{RETIRING_PREFIX}{slot}:{id}"),
        None => format!("{RETIRING_PREFIX}-:{id}"),
    }
}

/// The key a `retiring:` section was saved for, if `tag` is one and names a
/// known id.
fn parse_retiring_tag(tag: &str, ids: &[&'static str]) -> Option<EnhancementKey> {
    let (slot, id) = tag.strip_prefix(RETIRING_PREFIX)?.split_once(':')?;
    let slot = match slot {
        "-" => None,
        slot => Some(slot.parse().ok()?),
    };
    let id = ids.iter().copied().find(|&known| known == id)?;
    Some((id, slot))
}

const BIOS_AUTO_POWER_OFF_COUNTER: usize = 0x012F;
const BIOS_AUTO_POWER_OFF_RESET: u8 = 0x5A;
const BIOS_AUTO_POWER_OFF_COUNTER_READ: u32 = 0x0B234;

/// Machine cycle at which vblank `n` (1-based) begins.
///
/// Computed in `u128`: `n * CPU_HZ * 1e6` passes `u64::MAX` at frame
/// 3,336,000 (about 15.5 hours of emulated time).
pub const fn vblank_cycle(n: u64) -> u64 {
    (n as u128 * CPU_HZ as u128 * 1_000_000 / REFRESH_UHZ as u128) as u64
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

/// The emulated hardware: everything a save state records.
pub(crate) struct Machine {
    pub(crate) cpu: Cpu,
    pub(crate) bus: GameComBus,
    /// Machine-clock cycles (5.5296 MHz) since power-on. They drive vblank,
    /// timers, the clock timer and sound. Without overclocking they equal CPU
    /// cycles.
    pub(crate) cycles: u64,
    /// Number of vblanks so far.
    pub(crate) frame: u64,
    /// Pen indices (0-4) of the last completed frame, row-major 200x160.
    pub(crate) framebuffer: Box<[u8; SCREEN_WIDTH * SCREEN_HEIGHT]>,
    /// Whether the BIOS has handed control to a cartridge since reset. Display
    /// only: it decides which frames BIOS colour may touch.
    pub(crate) launch: LaunchState,
    /// Producer of [`Self::framebuffer`].
    pub(crate) frame_owner: FrameOwner,
}

/// A [`Machine`] plus everything the host layers on it: debugger settings,
/// cheats, display holds, CPU speed, DMA timing, auto power-off, colour packs
/// and enhancements. None of these is part of a save state.
pub struct System {
    pub(crate) machine: Machine,
    pub(crate) breakpoints: Vec<u16>,
    /// Stop on opcodes whose semantics are unknown.
    pub(crate) break_on_unknown: bool,
    /// Host-only cheats; not included in save states.
    cheats: Vec<Cheat>,
    /// Rebuilt by [`Self::insert_cart`] and [`Self::eject_cart`].
    display_holds: Vec<HoldPoint>,
    pub(crate) display_hold: Option<ActiveHold>,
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
    /// Cartridge-owned frames presented since the launch (saturating).
    pub(crate) frames_since_launch: u32,
    /// The last BIOS-owned frame, for the launch carry-over.
    last_bios_frame: Box<[u8; SCREEN_WIDTH * SCREEN_HEIGHT]>,
    /// Host-only colouriser (a colour pack) applied to cartridge frames;
    /// not machine state.
    colouriser: Option<Box<dyn crate::presentation::Colouriser>>,
    /// Colours of the five LCD pens in presented frames ([`PENS`] unless
    /// changed with [`Self::set_lcd_pens`]); not machine state.
    lcd_pens: crate::presentation::LcdPens,
    /// Builds the enhancements; [`Registry::NONE`](crate::enhance::Registry::NONE) unless
    /// given to [`Self::with_registry`].
    registry: crate::enhance::Registry,
    /// Always-on enhancements, then those the inserted carts' patches request,
    /// built by `registry`. Rebuilt by [`Self::insert_cart`] and [`Self::eject_cart`].
    enhancements: Vec<Box<dyn crate::enhance::Enhancement>>,
    /// `(id, slot)` each entry of `enhancements` was built for.
    enhancement_keys: Vec<EnhancementKey>,
    /// Enhancements no longer wanted that are finishing a render (see
    /// [`crate::enhance::Enhancement::detach`]); their step hooks still run.
    retiring: Vec<(EnhancementKey, Box<dyn crate::enhance::Enhancement>)>,
    /// Whether any enhancement (or a retiring one) uses the CPU-step hooks,
    /// and which of `enhancements` do.
    cpu_hooks: bool,
    cpu_hook_indices: Vec<usize>,
    /// Host-only CPU profiler, while profiling is on; not machine state.
    profiler: Option<Box<crate::profiler::Profiler>>,
}

/// Progress of the BIOS cartridge launch, used only for presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchState {
    /// Restored from a state that predates launch tracking.
    Unknown,
    Bios,
    Launched,
}

/// The public face of the machine: read access to its parts, and narrow
/// mutation for what frontends legitimately change (input, memory edits,
/// debugger settings). [`System::cpu_mut`], [`System::bus_mut`] and
/// [`System::parts_mut`] are the escape hatch for tests that set up arbitrary
/// state; they exist only in tests and with the `test-support` feature, which
/// other crates enable as a dev-dependency.
impl System {
    /// The CPU (registers, PC, flags).
    pub fn cpu(&self) -> &Cpu {
        &self.machine.cpu
    }

    /// The bus: memory, peripherals, inserted carts and input.
    pub fn bus(&self) -> &GameComBus {
        &self.machine.bus
    }

    /// Pen indices (0-4) of the last completed frame, row-major 200x160.
    pub fn framebuffer(&self) -> &[u8; SCREEN_WIDTH * SCREEN_HEIGHT] {
        &self.machine.framebuffer
    }

    /// Machine-clock cycles (5.5296 MHz) since power-on.
    pub fn cycles(&self) -> u64 {
        self.machine.cycles
    }

    /// Number of vblanks so far.
    pub fn frame(&self) -> u64 {
        self.machine.frame
    }

    /// The pad and stylus state the game will read.
    pub fn input_mut(&mut self) -> &mut InputState {
        &mut self.machine.bus.input
    }

    /// The last completed frame together with the input the game will read,
    /// for host helpers that press keys by what is on screen (see
    /// `gc_host::typing`).
    pub fn frame_and_input_mut(
        &mut self,
    ) -> (&[u8; SCREEN_WIDTH * SCREEN_HEIGHT], &mut InputState) {
        (&self.machine.framebuffer, &mut self.machine.bus.input)
    }

    /// Side-effect-free read of the CPU's view of `addr` (register file
    /// included).
    pub fn peek(&self, addr: u16) -> u8 {
        self.machine.cpu.peek_byte(&self.machine.bus, addr)
    }

    /// Writes `value` at `addr` as the CPU would, keeping the CPU's copy of
    /// the register file and its SYS/SP/PS0 latches in step with memory.
    pub fn poke(&mut self, addr: u16, value: u8) {
        self.machine
            .cpu
            .write_byte(&mut self.machine.bus, addr, value);
    }

    /// PCs at which [`Self::run_frame`] stops.
    pub fn breakpoints(&self) -> &[u16] {
        &self.breakpoints
    }

    pub fn set_breakpoints(&mut self, breakpoints: Vec<u16>) {
        self.breakpoints = breakpoints;
    }

    pub fn breakpoints_mut(&mut self) -> &mut Vec<u16> {
        &mut self.breakpoints
    }

    /// Whether [`Self::run_frame`] stops on opcodes whose semantics are unknown.
    pub fn set_break_on_unknown(&mut self, enabled: bool) {
        self.break_on_unknown = enabled;
    }

    /// Inclusive address ranges whose writes are reported (see
    /// [`Self::take_watch_hit`]).
    pub fn set_write_watches(&mut self, ranges: Vec<(u16, u16)>) {
        self.machine.bus.probes.set_watches(ranges);
    }

    pub fn add_write_watch(&mut self, range: (u16, u16)) {
        self.machine.bus.probes.add_watch(range);
    }

    /// The sound chip's host-side output: captured and speaker samples.
    pub fn audio_mut(&mut self) -> &mut crate::audio::Audio {
        &mut self.machine.bus.audio
    }

    pub fn write_watches(&self) -> &[(u16, u16)] {
        self.machine.bus.probes.watches()
    }

    /// The first watched write not yet taken, left in place.
    pub fn watch_hit(&self) -> Option<crate::bus::WatchHit> {
        self.machine.bus.probes.watch_hit()
    }

    /// The first watched write since the last call, if any.
    pub fn take_watch_hit(&mut self) -> Option<crate::bus::WatchHit> {
        self.machine.bus.probes.take_watch_hit()
    }

    /// Starts (empty) or stops a log of every write to the watched ranges
    /// (see [`Self::set_write_watches`]), for instruction-level tools.
    pub fn set_write_log(&mut self, enabled: bool) {
        self.machine.bus.probes.set_write_log(enabled);
    }

    /// Watched writes logged since the last call, oldest first.
    pub fn take_write_log(&mut self) -> Vec<crate::bus::WatchHit> {
        self.machine.bus.probes.take_write_log()
    }

    /// Starts (empty) or stops a log of the kernel ROM offset of every CPU
    /// read (fetches included) through the bank windows, for BIOS tools.
    pub fn set_kernel_read_log(&mut self, enabled: bool) {
        self.machine.bus.probes.set_kernel_read_log(enabled);
    }

    /// Kernel ROM offsets read since the last call, oldest first.
    pub fn take_kernel_reads(&mut self) -> Vec<u32> {
        self.machine.bus.probes.take_kernel_reads()
    }

    /// Runs `f` with `banks` mapped in the bank windows, such as banks a
    /// tool recorded earlier, then puts the live mapping back.
    pub fn with_banks<R>(
        &mut self,
        banks: [crate::bus::Bank; 4],
        f: impl FnOnce(&System) -> R,
    ) -> R {
        let saved = std::mem::replace(&mut self.machine.bus.banks, banks);
        let result = f(self);
        self.machine.bus.banks = saved;
        result
    }

    /// The link-port UART, for a host peer (modem, Web Link PC, scripted
    /// bytes) to exchange bytes with the console.
    pub fn link_mut(&mut self) -> &mut crate::uart::Uart {
        &mut self.machine.bus.uart
    }

    /// Low-level mutable access to the CPU, for tests. Changes
    /// made here bypass the system's invariants.
    #[cfg(any(test, feature = "test-support"))]
    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.machine.cpu
    }

    /// Low-level mutable access to the bus, for tests. Changes
    /// made here bypass the system's invariants.
    #[cfg(any(test, feature = "test-support"))]
    pub fn bus_mut(&mut self) -> &mut GameComBus {
        &mut self.machine.bus
    }

    /// Both halves at once, for CPU-view writes such as
    /// `cpu.write_word(bus, ..)`. Bypasses the system's invariants.
    #[cfg(any(test, feature = "test-support"))]
    pub fn parts_mut(&mut self) -> (&mut Cpu, &mut GameComBus) {
        (&mut self.machine.cpu, &mut self.machine.bus)
    }

    /// Test support: moves the frame counter without running the machine.
    #[doc(hidden)]
    pub fn test_set_frame(&mut self, frame: u64) {
        self.machine.frame = frame;
    }

    /// Test support: moves the cycle counter without running the machine.
    #[doc(hidden)]
    pub fn test_set_cycles(&mut self, cycles: u64) {
        self.machine.cycles = cycles;
    }

    /// Test support: edits the presented frame directly.
    #[doc(hidden)]
    pub fn test_framebuffer_mut(&mut self) -> &mut [u8; SCREEN_WIDTH * SCREEN_HEIGHT] {
        &mut self.machine.framebuffer
    }
}

impl System {
    /// A powered-on console with no enhancements (homebrew, accuracy tests).
    pub fn new(bios: Bios) -> Self {
        Self::with_registry(bios, crate::enhance::Registry::NONE)
    }

    /// A powered-on console whose carts' patches can request the
    /// enhancements `registry` builds (frontends pass `gc_enhance::REGISTRY`).
    pub fn with_registry(bios: Bios, registry: crate::enhance::Registry) -> Self {
        let auto_power_off_disable_supported =
            crate::presentation::bios_colour_supported(bios.info());
        let mut s = System {
            machine: Machine {
                cpu: Cpu::new(),
                bus: GameComBus::new(bios),
                cycles: 0,
                frame: 0,
                framebuffer: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
                launch: LaunchState::Bios,
                frame_owner: FrameOwner::Bios,
            },
            breakpoints: Vec::new(),
            break_on_unknown: false,
            cheats: Vec::new(),
            display_holds: Vec::new(),
            display_hold: None,
            overclock: OVERCLOCK_STOCK,
            overclock_setting: OVERCLOCK_STOCK,
            overclock_remainder: 0,
            dma_timing: false,
            auto_power_off_disabled: false,
            auto_power_off_disable_supported,
            frames_since_launch: 0,
            last_bios_frame: Box::new([4; SCREEN_WIDTH * SCREEN_HEIGHT]),
            colouriser: None,
            lcd_pens: PENS,
            registry,
            enhancements: Vec::new(),
            enhancement_keys: Vec::new(),
            retiring: Vec::new(),
            cpu_hooks: false,
            cpu_hook_indices: Vec::new(),
            profiler: None,
        };
        s.power_on();
        s.refresh_enhancements();
        s
    }

    /// Effective CPU speed in percent of the stock 5.5296 MHz clock.
    pub fn overclock(&self) -> u32 {
        self.overclock
    }

    /// Temporary CPU speed required by an active enhancement (such as Sonic
    /// Jam high refresh) or an inserted cart's patch (such as the Frogger
    /// vblank gate), overriding the configured speed.
    pub fn patch_overclock(&self) -> Option<u32> {
        self.enhancements
            .iter()
            .find_map(|e| e.overclock())
            .or_else(|| {
                self.machine
                    .bus
                    .carts
                    .iter()
                    .flatten()
                    .flat_map(|cart| cart.patches.iter())
                    .find_map(|patch| patch.overclock)
            })
            .map(|percent| percent.clamp(OVERCLOCK_MIN, OVERCLOCK_MAX))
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
        let pc = self.machine.cpu.pc;
        if !(0x2000..0xa000).contains(&pc) {
            return;
        }
        let window = usize::from((pc - 0x2000) >> 13);
        let BankSource::Cart(slot) = self.machine.bus.banks[window].source else {
            return;
        };
        let Some(cart) = self.machine.bus.carts.get(slot).and_then(Option::as_ref) else {
            return;
        };
        for cheat in &self.cheats {
            if cheat.cart_crc == cart.original_crc && cheat.cart_size == cart.file_size {
                match cheat.address {
                    0x0080..=0x03ff => self.machine.bus.ram[cheat.address as usize] = cheat.value,
                    0xe000..=0xffff => {
                        self.machine.bus.ext_ram[(cheat.address - 0xe000) as usize] = cheat.value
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
    /// Keep extended RAM (0xE000-0xFFFF) through power-on, as the console's
    /// batteries keep it while it is switched off. The BIOS then finds its
    /// signature (AA AA AA AA at 0xF3FC) and warm-boots, keeping the high-score
    /// table, phone book and calendar; without it every power-on is a cold
    /// boot that clears them. Off by default so headless runs are repeatable.
    /// The setting survives resets and save-state loads.
    pub fn set_battery_ram(&mut self, enabled: bool) {
        self.machine.bus.battery_ram = enabled;
    }

    pub fn battery_ram(&self) -> bool {
        self.machine.bus.battery_ram
    }

    /// Extended RAM carries the BIOS signature, so the next power-on with
    /// battery RAM is a warm boot: the BIOS asks "DATA FOUND.. PRESS A TO KEEP
    /// / PRESS B TO CLEAR" before its intro.
    pub fn battery_ram_signed(&self) -> bool {
        let at = (BATTERY_SIGNATURE_ADDR - 0xE000) as usize;
        self.machine.bus.ext_ram[at..at + 4] == [0xAA; 4]
    }

    /// Extended RAM (0xE000-0xFFFF), the part battery RAM keeps.
    pub fn ext_ram(&self) -> &[u8; crate::bus::EXT_RAM_SIZE] {
        &self.machine.bus.ext_ram
    }

    /// Replaces extended RAM, such as with battery RAM saved by the host.
    pub fn load_ext_ram(&mut self, ram: &[u8; crate::bus::EXT_RAM_SIZE]) {
        self.machine.bus.ext_ram.copy_from_slice(ram);
    }

    pub fn set_dma_timing(&mut self, enabled: bool) {
        self.dma_timing = enabled;
        self.update_dma_cost();
        if !enabled {
            self.machine.bus.dma_busy = 0;
        }
    }

    fn update_dma_cost(&mut self) {
        self.machine.bus.dma_cycles_per_kilopixel = if self.dma_timing {
            DMA_CYCLES_PER_KILOPIXEL * OVERCLOCK_STOCK / self.overclock
        } else {
            0
        };
    }

    /// Whether interrupt requests latch as on hardware (see [`Self::set_irq_latch`]).
    pub fn irq_latch(&self) -> bool {
        self.machine.cpu.irq_latch
    }

    /// Latches maskable interrupt requests in IR0/IR1 until the CPU can
    /// accept them, as the SM8521 does, instead of dropping requests that
    /// arrive while interrupts are masked (MAME).
    pub fn set_irq_latch(&mut self, enabled: bool) {
        self.machine.cpu.irq_latch = enabled;
        self.machine.bus.irq_latch = enabled;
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
        let same_image = self.machine.bus.carts[slot]
            .as_ref()
            .is_some_and(|current| {
                current.file_size == cart.file_size
                    && current.file_crc == cart.file_crc
                    && current.original_crc == cart.original_crc
            });
        self.machine.bus.carts[slot] = Some(cart);
        if !same_image {
            self.clear_provenance();
        }
        self.refresh_display_holds(same_image);
        self.refresh_enhancements();
    }

    pub fn eject_cart(&mut self, slot: usize) -> Option<Cart> {
        let cart = self.machine.bus.carts[slot].take();
        self.clear_provenance();
        self.refresh_display_holds(false);
        self.refresh_enhancements();
        cart
    }

    /// Enhancement ids the inserted carts' patches request, with their slot,
    /// in slot order.
    pub fn requested_enhancements(&self) -> impl Iterator<Item = (&'static str, usize)> + '_ {
        self.machine
            .bus
            .carts
            .iter()
            .enumerate()
            .filter_map(|(slot, cart)| Some((slot, cart.as_ref()?)))
            .flat_map(|(slot, cart)| {
                cart.patches
                    .iter()
                    .filter_map(move |patch| Some((patch.enhancement?, slot)))
            })
    }

    /// Ids of the enhancements currently built and active.
    pub fn active_enhancements(&self) -> Vec<&'static str> {
        self.enhancements.iter().map(|e| e.id()).collect()
    }

    /// Rebuilds the enhancement list after the carts or their patches
    /// change. An enhancement still wanted for the same id and slot keeps its
    /// state; new ones start fresh.
    fn refresh_enhancements(&mut self) {
        let mut wanted: Vec<(&'static str, Option<usize>)> = self
            .registry
            .always_on
            .iter()
            .map(|&id| (id, None))
            .collect();
        for (id, slot) in self.requested_enhancements() {
            if !wanted.iter().any(|&(w, _)| w == id) {
                wanted.push((id, Some(slot)));
            }
        }
        let ids: Vec<&'static str> = wanted.iter().map(|&(id, _)| id).collect();
        let mut old: Vec<_> = std::mem::take(&mut self.enhancement_keys)
            .into_iter()
            .zip(std::mem::take(&mut self.enhancements))
            .collect();
        for (id, slot) in wanted {
            let request = crate::enhance::Request {
                id,
                slot,
                requested: &ids,
            };
            let Some(fresh) = (self.registry.create)(&request) else {
                continue;
            };
            let kept = old
                .iter()
                .position(|(key, _)| *key == (id, slot))
                .map(|i| old.swap_remove(i).1);
            // Switched back on mid-render: the finishing instance owns the
            // bus's undo log, so it carries on instead of a fresh one. Matched
            // by id: an id is built at most once.
            let resumed = || {
                let i = self.retiring.iter().position(|((key, _), _)| *key == id)?;
                let mut resumed = self.retiring.swap_remove(i).1;
                resumed.reattach();
                Some(resumed)
            };
            let kept = kept.or_else(resumed);
            self.enhancements.push(kept.unwrap_or(fresh));
            self.enhancement_keys.push((id, slot));
        }
        // One dropped mid-render finishes that render first, so that what it
        // changed in game RAM is put back.
        for (key, mut dropped) in old {
            if dropped.busy() {
                dropped.detach();
                self.retiring.push((key, dropped));
            }
        }
        // A render nobody finishes leaves nothing to undo or shift.
        if !self.resumes_draw_only() {
            self.machine.bus.discard_undo();
            self.machine.bus.shift_next_blit(None);
        }
        self.cpu_hook_indices = (0..self.enhancements.len())
            .filter(|&i| self.enhancements[i].uses_cpu_hooks())
            .collect();
        self.update_cpu_hooks();
        self.update_overclock();
    }

    fn update_cpu_hooks(&mut self) {
        self.cpu_hooks = !self.cpu_hook_indices.is_empty() || !self.retiring.is_empty();
    }

    /// Drops retiring enhancements whose render has ended.
    fn drop_finished_retiring(&mut self) {
        let before = self.retiring.len();
        self.retiring.retain(|(_, e)| e.busy());
        if self.retiring.len() != before {
            self.update_cpu_hooks();
        }
    }

    /// After a load: a section from an enhancement that is not active here
    /// (its patch is off) may hold a render in progress, either because the
    /// enhancement was finishing one when the state was saved (a `retiring:`
    /// section) or because its patch was on then. Build that enhancement
    /// just to finish the render, so the game RAM it changed is put back as
    /// in the run that saved the state.
    fn retire_inactive_sections(
        &mut self,
        sections: &[crate::enhance::StateSection],
        frame: u64,
        cycles: u64,
    ) {
        let mut claimed: Vec<&str> = self
            .enhancements
            .iter()
            .filter_map(|e| e.save_state().map(|(tag, _)| tag))
            .collect();
        let mut candidates: Vec<(EnhancementKey, Option<&crate::enhance::StateSection>)> =
            Vec::new();
        for section in sections {
            if let Some(key) = parse_retiring_tag(&section.tag, self.registry.ids)
                && !self.enhancement_keys.iter().any(|&(id, _)| id == key.0)
            {
                candidates.push((key, Some(section)));
            }
        }
        // Later ids first: one that shares an earlier id's tag supersedes it
        // (Sonic Jam high refresh writes the section physics would).
        for &id in self.registry.ids.iter().rev() {
            if !self.enhancement_keys.iter().any(|&(key, _)| key == id) {
                candidates.push(((id, None), None));
            }
        }
        for ((id, slot), retiring_section) in candidates {
            if self.retiring.iter().any(|((key, _), _)| *key == id) {
                continue;
            }
            let request = crate::enhance::Request {
                id,
                slot,
                requested: &[id],
            };
            let Some(mut built) = (self.registry.create)(&request) else {
                continue;
            };
            let Some((tag, _)) = built.save_state() else {
                continue;
            };
            let renamed;
            let own: &[crate::enhance::StateSection] = match retiring_section {
                Some(section) => {
                    renamed = [crate::enhance::StateSection {
                        tag: tag.to_owned(),
                        ..section.clone()
                    }];
                    &renamed
                }
                None => {
                    if claimed.contains(&tag) || !sections.iter().any(|s| s.tag == tag) {
                        continue;
                    }
                    claimed.push(tag);
                    sections
                }
            };
            if built.check_state(own, frame, cycles).is_err() {
                continue;
            }
            built.load_state(own, frame, cycles);
            if built.busy() {
                built.detach();
                self.retiring.push(((id, slot), built));
            }
        }
        self.update_cpu_hooks();
    }

    /// The sections an active enhancement loads from: a `retiring:` section
    /// saved for the same id (whatever its slot) replaces the one under its own tag,
    /// so the render that instance was finishing carries on (as when the
    /// patch is switched back on mid-render).
    pub(crate) fn sections_for_active(
        &self,
        sections: &[crate::enhance::StateSection],
    ) -> Vec<crate::enhance::StateSection> {
        let mut out = sections.to_vec();
        for (key, enhancement) in self.enhancement_keys.iter().zip(&self.enhancements) {
            let Some((tag, _)) = enhancement.save_state() else {
                continue;
            };
            let Some(i) = out
                .iter()
                .position(|s| {
                    parse_retiring_tag(&s.tag, self.registry.ids).is_some_and(|(id, _)| id == key.0)
                })
            else {
                continue;
            };
            let mut section = out.remove(i);
            out.retain(|s| s.tag != tag);
            section.tag = tag.to_owned();
            out.push(section);
        }
        out
    }

    /// Sections to save: each active enhancement's, then each finishing
    /// one's under a `retiring:` tag (it may share its tag with an active
    /// one, as Sonic Jam's physics and high refresh do).
    pub(crate) fn enhancement_sections(&self) -> Vec<(String, Vec<u8>)> {
        let active = self
            .enhancements
            .iter()
            .filter_map(|e| e.save_state())
            .map(|(tag, data)| (tag.to_owned(), data));
        let retiring = self.retiring.iter().filter_map(|(key, e)| {
            e.save_state().map(|(_, data)| (retiring_tag(*key), data))
        });
        active.chain(retiring).collect()
    }

    pub(crate) fn enhancements(&self) -> &[Box<dyn crate::enhance::Enhancement>] {
        &self.enhancements
    }

    /// Restores enhancement state from a loaded save state (already checked)
    /// and drops any render in progress on the bus.
    pub(crate) fn load_enhancement_states(
        &mut self,
        sections: &[crate::enhance::StateSection],
        frame: u64,
        cycles: u64,
    ) {
        self.retiring.clear();
        for enhancement in &mut self.enhancements {
            enhancement.load_state(sections, frame, cycles);
        }
        self.machine.bus.discard_undo();
        self.machine.bus.shift_next_blit(None);
        self.retire_inactive_sections(sections, frame, cycles);
    }

    /// Whether an active or retiring enhancement resumed a draw-only call
    /// from the loaded state.
    pub(crate) fn resumes_draw_only(&self) -> bool {
        self.enhancements
            .iter()
            .chain(self.retiring.iter().map(|(_, e)| e))
            .any(|e| e.resumes_draw_only())
    }

    /// Power-on or reset: enhancements drop their run state and any render
    /// they had in progress on the bus.
    fn reset_enhancements(&mut self) {
        self.retiring.clear();
        self.update_cpu_hooks();
        for enhancement in &mut self.enhancements {
            enhancement.reset();
        }
        self.machine.bus.discard_undo();
        self.machine.bus.shift_next_blit(None);
    }

    fn refresh_display_holds(&mut self, preserve_active: bool) {
        let display_holds = self
            .machine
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
        self.machine.bus.power_on();
        self.machine.cpu = Cpu::new();
        self.machine.cpu.irq_latch = self.machine.bus.irq_latch;
        self.machine.cpu.reset(&mut self.machine.bus);
        self.machine.cycles = 0;
        self.machine.frame = 0;
        self.overclock_remainder = 0;
        self.reset_enhancements();
        self.machine.framebuffer.fill(4);
        self.display_hold = None;
        self.machine.launch = LaunchState::Bios;
        self.machine.frame_owner = FrameOwner::Bios;
        self.clear_graphics_trace(false);
        self.clear_provenance();
        self.profiler_lost_stack();
    }

    /// Warm reset (RAM contents survive), as MAME's soft reset.
    pub fn reset(&mut self) {
        self.machine.bus.machine_reset();
        // Otherwise, with the transmitter enabled, the CPU reset's URTT write
        // would send a stray 0xFF down the link and leave URTS at 0x40.
        self.machine.bus.uart_reset();
        self.machine.cpu.reset(&mut self.machine.bus);
        self.display_hold = None;
        self.reset_enhancements();
        // The presented frame keeps its owner until the BIOS draws.
        self.machine.launch = LaunchState::Bios;
        self.clear_graphics_trace(true);
        self.profiler_lost_stack();
    }

    /// Enable or disable host-only DMA and VRAM-write diagnostics.
    pub fn set_graphics_tracing(&mut self, enabled: bool) {
        if enabled {
            if self.machine.bus.graphics_trace().is_none() {
                let partial = self.machine.cycles != vblank_cycle(self.machine.frame);
                let trace = GraphicsTrace::new(self.machine.frame + 1, partial);
                self.machine.bus.probes.set_graphics_trace(Some(trace));
            }
        } else {
            self.machine.bus.probes.set_graphics_trace(None);
        }
    }

    /// Enable or disable host-only colour provenance tracking. Pixels drawn
    /// before tracking starts have unknown origin until they are redrawn.
    pub fn set_colour_tracking(&mut self, enabled: bool) {
        if !enabled {
            self.machine.bus.probes.set_provenance(None);
        } else if self.machine.bus.provenance().is_none() {
            self.machine.bus.probes.set_provenance(Some(Box::default()));
        }
    }

    pub fn colour_tracking(&self) -> bool {
        self.machine.bus.provenance().is_some()
    }

    /// Records every ROM blit for [`Self::take_source_blits`] while colour
    /// tracking is on. Turning tracking off and on again stops the log.
    pub fn set_source_blit_log(&mut self, enabled: bool) {
        if let Some(prov) = self.machine.bus.probes.provenance_mut() {
            match (enabled, prov.blits.is_some()) {
                (true, false) => prov.blits = Some(Vec::new()),
                (false, true) => prov.blits = None,
                _ => {}
            }
        }
    }

    /// ROM blits logged since the last call, oldest first (at most
    /// [`crate::provenance::MAX_LOGGED_BLITS`]).
    pub fn take_source_blits(&mut self) -> Vec<crate::provenance::SourceBlit> {
        self.machine
            .bus
            .probes
            .provenance_mut()
            .and_then(|p| p.blits.as_mut())
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Provenance tags of the presented frame, while tracking.
    pub fn screen_tags(&self) -> Option<&[u32]> {
        self.machine.bus.provenance().map(|p| p.screen())
    }

    /// Installs or removes the colouriser (a colour pack). Installing one
    /// starts tracking; removing it leaves tracking as it was.
    pub fn set_colouriser(&mut self, colouriser: Option<Box<dyn crate::presentation::Colouriser>>) {
        if colouriser.is_some() {
            self.set_colour_tracking(true);
        }
        self.colouriser = colouriser;
    }

    /// Sets the colours plain (uncoloured) frames are presented in, darkest
    /// pen first. Enhancements and colour packs still colour what they claim.
    pub fn set_lcd_pens(&mut self, pens: crate::presentation::LcdPens) {
        self.lcd_pens = pens;
    }

    /// The colours plain frames are presented in.
    pub fn lcd_pens(&self) -> &crate::presentation::LcdPens {
        &self.lcd_pens
    }

    /// The installed colouriser (`gc_host::colour_pack::installed` gives it
    /// back as a pack).
    pub fn colouriser(&self) -> Option<&dyn crate::presentation::Colouriser> {
        self.colouriser.as_deref()
    }

    pub(crate) fn clear_provenance(&mut self) {
        if let Some(prov) = self.machine.bus.probes.provenance_mut() {
            prov.clear();
        }
    }

    /// Writer tag for CPU writes made by the instruction at `pc`.
    fn writer_tag_at(&self, pc: u16) -> u32 {
        use crate::provenance::{TAG_UNKNOWN, TagSource, writer_tag};
        match pc {
            0x1000..=0x1FFF => writer_tag(TagSource::Internal, usize::from(pc - 0x1000)),
            0x2000..=0x9FFF => {
                let bank = self.machine.bus.banks[usize::from((pc - 0x2000) >> 13)];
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
        if let Some(trace) = self.machine.bus.probes.graphics_trace_mut() {
            trace.reset(self.machine.frame + 1, partial);
        }
    }

    /// Starts (with empty counts) or stops the CPU profiler.
    pub fn set_profiling(&mut self, enabled: bool) {
        if !enabled {
            self.profiler = None;
        } else if self.profiler.is_none() {
            self.profiler = Some(Box::default());
        }
    }

    pub fn profiler(&self) -> Option<&crate::profiler::Profiler> {
        self.profiler.as_deref()
    }

    pub fn profiler_mut(&mut self) -> Option<&mut crate::profiler::Profiler> {
        self.profiler.as_deref_mut()
    }

    /// The machine jumped (reset or state load): the profiler's call stack is stale.
    pub(crate) fn profiler_lost_stack(&mut self) {
        if let Some(profiler) = &mut self.profiler {
            profiler.reset_stack();
        }
    }

    /// Decodes the instruction at `pc` as it is mapped under `banks`, such
    /// as banks a profiler recorded.
    pub fn decode_with_banks(
        &mut self,
        pc: u16,
        banks: [crate::bus::Bank; 4],
    ) -> crate::cpu::Instr {
        if self.machine.bus.banks == banks {
            return self.machine.cpu.decode_at(&self.machine.bus, pc);
        }
        self.with_banks(banks, |s| s.machine.cpu.decode_at(&s.machine.bus, pc))
    }

    /// Executes one CPU step, servicing DMA, timers and peripheral IRQs.
    pub fn step(&mut self) -> StepInfo {
        if self.profiler.is_some() {
            return self.step_profiled();
        }
        self.step_plain()
    }

    /// One step with its cycles charged to the profiler.
    fn step_profiled(&mut self) -> StepInfo {
        use crate::profiler::{Loc, Step};
        let banks = self.machine.bus.banks;
        let ram = &self.machine.bus.ram;
        let sp_low = u16::from(ram[regs::SPL as usize]);
        let sp_before = if self.machine.cpu.sp16() {
            sp_low | u16::from(ram[regs::SPH as usize]) << 8
        } else {
            sp_low
        };
        let (cycles, frame) = (self.machine.cycles, self.machine.frame);
        let info = self.step_plain();
        let cpu = &self.machine.cpu;
        let mut step = Step {
            cycles: self.machine.cycles - cycles,
            halted: info.halted,
            irq: None,
            at: None,
            sp: cpu.sp,
            call: None,
            r7: cpu.r(7),
        };
        // Interrupt entry pushes PC and PS1, then the handler's first
        // instruction runs in the same step.
        if info.halted {
            if let Some(vector) = info.took_interrupt {
                let handler = Loc::of(&self.machine.bus.banks, cpu.pc);
                step.irq = Some((vector, handler, sp_before.wrapping_sub(3)));
            }
        } else {
            let pc = cpu.last_pc;
            let loc = Loc::of(&banks, pc);
            step.at = Some((loc, pc, banks));
            if let Some(vector) = info.took_interrupt {
                step.irq = Some((vector, loc, sp_before.wrapping_sub(3)));
            }
            let flow = self.decode_with_banks(pc, banks).flow();
            if matches!(
                flow,
                crate::cpu::Flow::Call(_) | crate::cpu::Flow::CallIndirect
            ) {
                step.call = Some(Loc::of(&self.machine.bus.banks, self.machine.cpu.pc));
            }
        }
        let new_frame = self.machine.frame != frame;
        if let Some(profiler) = &mut self.profiler {
            profiler.record(&step);
            if new_frame {
                profiler.end_frame();
            }
        }
        info
    }

    fn step_plain(&mut self) -> StepInfo {
        if !self.cheats.is_empty() {
            self.apply_cheats();
        }
        self.prevent_bios_auto_power_off();
        if !self.machine.bus.probes.active() {
            return self.step_inner::<false>();
        }
        if self.machine.bus.provenance().is_some() {
            let writer = self.writer_tag_at(self.machine.cpu.pc);
            if let Some(prov) = self.machine.bus.probes.provenance_mut() {
                prov.writer = writer;
            }
        }
        if self.machine.bus.graphics_trace().is_some() {
            self.step_inner::<true>()
        } else {
            self.step_inner::<false>()
        }
    }

    fn prevent_bios_auto_power_off(&mut self) {
        if !self.auto_power_off_disabled
            || !self.auto_power_off_disable_supported
            || !(0x2000..=0x9FFF).contains(&self.machine.cpu.pc)
        {
            return;
        }

        let window = usize::from((self.machine.cpu.pc - 0x2000) >> 13);
        let bank = self.machine.bus.banks[window];
        if bank.source == BankSource::Kernel
            && bank.offset + u32::from(self.machine.cpu.pc & 0x1FFF)
                == BIOS_AUTO_POWER_OFF_COUNTER_READ
        {
            // Refresh before the shared BIOS routine reads and decrements the
            // counter, including during cartridge gameplay.
            self.machine.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = BIOS_AUTO_POWER_OFF_RESET;
        }
    }

    fn step_inner<const TRACE: bool>(&mut self) -> StepInfo {
        if TRACE {
            let trace = self
                .machine
                .bus
                .probes
                .graphics_trace_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = true;
            trace.dmc_written = false;
        }
        let launch_from = (self.machine.launch != LaunchState::Launched)
            .then_some((self.machine.cpu.pc, self.machine.cpu.sp));
        self.machine.bus.probes.undo_paused = self.machine.cpu.irq_depth != 0;
        let info = if self.cpu_hooks {
            self.step_with_hooks()
        } else {
            self.machine.cpu.step(&mut self.machine.bus)
        };
        if let Some((pc, sp)) = launch_from {
            self.track_cart_launch(pc, sp, &info);
        }
        if TRACE {
            let trace = self
                .machine
                .bus
                .probes
                .graphics_trace_mut()
                .expect("graphics trace enabled");
            trace.in_cpu_step = false;
            if trace.dmc_written && !info.halted {
                trace.start_pc = Some(self.machine.cpu.last_pc);
            }
        }
        if info.halted {
            // A transfer is pending when DMC bit 7 is set.
            if self.cpu_hooks && self.machine.bus.ram[regs::DMC as usize] & 0x80 != 0 {
                let mut ctx = StepCtx::new(
                    &mut self.machine.cpu,
                    &mut self.machine.bus,
                    self.machine.cycles,
                    self.machine.frame,
                );
                for &index in &self.cpu_hook_indices {
                    self.enhancements[index].before_dma(&mut ctx);
                }
                for (_, retiring) in &mut self.retiring {
                    retiring.before_dma(&mut ctx);
                }
            }
            self.machine.bus.handle_dma();
        }
        let mut cycles = self.machine_cycles(&info);
        // Interrupt handlers run at full speed: on hardware the transfer runs
        // while the BIOS blit routine waits, and slowing handlers lets
        // Batman's PCM handler starve its re-entrant game tick.
        if info.halted || self.machine.cpu.irq_depth == 0 {
            cycles += self.machine.bus.dma_contention(cycles, info.halted);
        }
        self.machine.bus.tick_timers(cycles);
        self.machine.bus.audio.tick(cycles, &self.machine.bus.ram);
        self.machine.cycles += cycles as u64;
        self.flush_irqs();
        if !self.display_holds.is_empty() {
            self.track_display_hold();
        }
        if self.machine.cycles >= vblank_cycle(self.machine.frame + 1) {
            self.vblank();
        }
        info
    }

    /// One CPU step with the enhancements' step hooks around it.
    #[inline(always)]
    fn step_with_hooks(&mut self) -> StepInfo {
        let (cycles, frame) = (self.machine.cycles, self.machine.frame);
        let mut ctx = StepCtx::new(&mut self.machine.cpu, &mut self.machine.bus, cycles, frame);
        let mut action = (StepAction::Run, 0);
        for &index in &self.cpu_hook_indices {
            let wanted = self.enhancements[index].before_step(&mut ctx);
            if action.0 == StepAction::Run {
                action = (wanted, index);
            }
        }
        // Detached: they only watch for their render's return.
        for (_, retiring) in &mut self.retiring {
            let wanted = retiring.before_step(&mut ctx);
            debug_assert_eq!(wanted, StepAction::Run, "a detached enhancement only watches");
        }
        let info = match action {
            (StepAction::Run, _) => self.machine.cpu.step(&mut self.machine.bus),
            (StepAction::Wait, _) => self.machine.cpu.step_waiting(&mut self.machine.bus),
            (StepAction::Replace(opcode), index) => {
                let enhancement = &mut self.enhancements[index];
                self.machine
                    .cpu
                    .step_with_opcode(&mut self.machine.bus, opcode, |cpu, bus| {
                        enhancement.execute(&mut StepCtx::new(cpu, bus, cycles, frame));
                    })
            }
        };
        let mut ctx = StepCtx::new(&mut self.machine.cpu, &mut self.machine.bus, cycles, frame);
        for &index in &self.cpu_hook_indices {
            self.enhancements[index].after_step(&mut ctx, &info);
        }
        if !self.retiring.is_empty() {
            for (_, retiring) in &mut self.retiring {
                retiring.after_step(&mut ctx, &info);
            }
            self.drop_finished_retiring();
        }
        info
    }

    /// The BIOS probes the cartridge entry with calls (the stack grows) and
    /// launches it with a jump: the first kernel-to-cartridge transfer that
    /// leaves the stack pointer unchanged.
    fn track_cart_launch(&mut self, pc: u16, sp: u16, info: &StepInfo) {
        if !info.halted
            && self.machine.cpu.sp == sp
            && !self.in_cart_window(pc)
            && self.in_cart_window(self.machine.cpu.pc)
        {
            self.machine.launch = LaunchState::Launched;
            self.frames_since_launch = 0;
        }
    }

    fn in_cart_window(&self, pc: u16) -> bool {
        (0x2000..0xA000).contains(&pc)
            && matches!(
                self.machine.bus.banks[usize::from((pc - 0x2000) >> 13)].source,
                BankSource::Cart(_)
            )
    }

    /// Records who drew the frame just rendered. The main menu means the
    /// BIOS is back in charge, whatever happened before.
    fn track_frame_owner(&mut self) {
        if self.machine.launch != LaunchState::Bios
            && crate::presentation::bios_menu_visible(&self.machine.framebuffer)
        {
            self.machine.launch = LaunchState::Bios;
        }
        self.machine.frame_owner = match self.machine.launch {
            LaunchState::Unknown => FrameOwner::Unknown,
            LaunchState::Bios => FrameOwner::Bios,
            LaunchState::Launched => FrameOwner::Cartridge,
        };
        match self.machine.frame_owner {
            FrameOwner::Bios => self
                .last_bios_frame
                .copy_from_slice(&self.machine.framebuffer[..]),
            FrameOwner::Cartridge => {
                self.frames_since_launch = self.frames_since_launch.saturating_add(1);
            }
            FrameOwner::Unknown => {}
        }
    }

    fn track_display_hold(&mut self) {
        if let Some(hold) = self.display_hold
            && self.machine.cpu.sp > hold.sp
        {
            self.display_hold = None;
        }
        if self.display_hold.is_some() || self.machine.cpu.halted {
            return;
        }
        let pc = self.machine.cpu.pc;
        let banks = &self.machine.bus.banks;
        if self
            .display_holds
            .iter()
            .any(|p| p.entry == pc && banks[p.window] == p.bank)
        {
            self.display_hold = Some(ActiveHold {
                sp: self.machine.cpu.sp,
                since_frame: self.machine.frame,
            });
        }
    }

    fn flush_irqs(&mut self) {
        let mut pending = std::mem::take(&mut self.machine.bus.irq_requests);
        while pending != 0 {
            let line = pending.trailing_zeros() as u8;
            pending &= pending - 1;
            let irq = match line {
                1 => Irq::Dma,
                2 => Irq::Tim0,
                4 => Irq::Uart,
                5 => Irq::Lcdc,
                6 => Irq::Tim1,
                7 => Irq::Ck,
                _ => continue,
            };
            self.machine.cpu.set_irq(&mut self.machine.bus, irq, true);
        }
    }

    fn vblank(&mut self) {
        self.machine.frame += 1;
        let held = self
            .display_hold
            .is_some_and(|hold| self.machine.frame - hold.since_frame <= MAX_HELD_FRAMES);
        if !held {
            self.render();
            self.track_frame_owner();
        }
        if let Some(trace) = self.machine.bus.probes.graphics_trace_mut() {
            trace.finish_frame(self.machine.frame);
        }
        self.machine
            .cpu
            .set_irq(&mut self.machine.bus, Irq::Lcdc, true);
    }

    /// Runs until `target` cycles have elapsed or a debug stop condition occurs.
    pub fn run_until(&mut self, target: u64) -> StopReason {
        let check_bp = !self.breakpoints.is_empty();
        while self.machine.cycles < target {
            let info = self.step();
            if let Some(hit) = self.machine.bus.probes.take_watch_hit() {
                return StopReason::WriteWatch {
                    pc: self.machine.cpu.last_pc,
                    addr: hit.addr,
                    value: hit.value,
                };
            }
            if self.break_on_unknown
                && let Some(op) = info.unknown_opcode
            {
                return StopReason::UnknownOpcode {
                    pc: self.machine.cpu.last_pc,
                    op,
                };
            }
            if check_bp
                && !self.machine.cpu.halted
                && self.breakpoints.contains(&self.machine.cpu.pc)
            {
                return StopReason::Breakpoint(self.machine.cpu.pc);
            }
        }
        StopReason::Done
    }

    /// Runs until the next vblank (one emulated frame).
    pub fn run_frame(&mut self) -> StopReason {
        let target = vblank_cycle(self.machine.frame + 1);
        self.run_until(target)
    }

    /// Renders VRAM into [`Self::framebuffer`] the way MAME's scanline timer does.
    ///
    /// The LCD scans columns: VRAM row `x` (40 bytes) holds the 160 vertical
    /// pixels of screen column `x`, two bits each, MSB first.
    pub fn render(&mut self) {
        crate::lcd::render(&mut self.machine.bus, &mut self.machine.framebuffer);
    }

    /// The last frame as packed RGBA8.
    pub fn framebuffer_rgba(&self) -> Vec<u8> {
        self.framebuffer_rgba_with_bios_colour(false)
    }

    /// The last frame as RGBA8. Enhancements recolour it (BIOS colour only
    /// when `bios_colour` is set), then any colour pack colours cartridge
    /// frames that no enhancement claimed.
    pub fn framebuffer_rgba_with_bios_colour(&self, bios_colour: bool) -> Vec<u8> {
        let mut rgba =
            crate::presentation::lcd_rgba_with(&self.machine.framebuffer[..], &self.lcd_pens);
        if !self.enhancements.is_empty() {
            let ctx = crate::enhance::PresentCtx {
                framebuffer: &self.machine.framebuffer,
                bios: self.machine.bus.bios.info(),
                owner: self.machine.frame_owner,
                bios_colour,
                last_bios_frame: &self.last_bios_frame,
                frames_since_launch: self.frames_since_launch,
            };
            let claimed = self.enhancements.iter().any(|e| e.present(&ctx, &mut rgba));
            for enhancement in &self.enhancements {
                enhancement.finish(&ctx, &mut rgba);
            }
            if claimed {
                return rgba;
            }
        }
        self.apply_colouriser(&mut rgba);
        rgba
    }

    /// Colours cartridge frames with the colouriser; BIOS frames keep their
    /// own treatment (frames an enhancement coloured are skipped by the caller).
    fn apply_colouriser(&self, rgba: &mut [u8]) {
        let (Some(colouriser), Some(tags)) = (&self.colouriser, self.screen_tags()) else {
            return;
        };
        if self.machine.frame_owner == FrameOwner::Bios {
            return;
        }
        colouriser.colour(
            rgba,
            &self.machine.framebuffer[..],
            tags,
            &self.machine.bus.carts,
        );
    }

    /// Whether this system uses one of the BIOS pairs supported by BIOS colour.
    pub fn bios_colour_supported(&self) -> bool {
        crate::presentation::bios_colour_supported(self.machine.bus.bios.info())
    }

    /// Which code drew the presented frame.
    pub fn frame_owner(&self) -> FrameOwner {
        self.machine.frame_owner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    #[test]
    fn retiring_tags_round_trip() {
        let ids = ["batman-and-robin/high-refresh", "a:b"];
        for key in [(ids[0], Some(1)), (ids[0], None), (ids[1], Some(0))] {
            assert_eq!(parse_retiring_tag(&retiring_tag(key), &ids), Some(key));
        }
        for tag in [
            "batman-and-robin",
            "retiring:batman-and-robin/high-refresh",
            "retiring:x:batman-and-robin/high-refresh",
            "retiring:-:unknown",
        ] {
            assert_eq!(parse_retiring_tag(tag, &ids), None, "{tag}");
        }
    }

    /// Stands in for a speed-changing enhancement (the high-refresh patch's
    /// id) so the core's overclock plumbing is tested without `gc-enhance`.
    struct StubOverclock;

    impl crate::enhance::Enhancement for StubOverclock {
        fn id(&self) -> &'static str {
            "sonic-jam/high-refresh"
        }
        fn overclock(&self) -> Option<u32> {
            Some(800)
        }
    }

    /// Stand-ins for built-in patches (the table is in `gc-enhance`): the
    /// same targets and effects, so the core's handling of them is tested.
    fn test_patch(
        id: &'static str,
        crc: u32,
        size: usize,
        enhancement: Option<&'static str>,
        display_holds: &'static [crate::patches::DisplayHold],
    ) -> &'static crate::patches::Patch {
        Box::leak(Box::new(crate::patches::Patch {
            id,
            game: "Test",
            name: id,
            description: "",
            cart_crc: crc,
            cart_size: size,
            default_enabled: false,
            experimental: false,
            rom_edits: &[],
            display_holds,
            enhancement,
            runtime: enhancement.is_some_and(|e| e.starts_with("sonic")),
            overclock: None,
        }))
    }

    fn patch(id: &str) -> &'static crate::patches::Patch {
        const SONIC: (u32, usize) = (0x8B4A_63F9, 0x20_0000);
        const LIGHTS_OUT: (u32, usize) = (0x496E_FA62, 0x8000);
        match id {
            "sonic-jam/high-refresh-movement" => test_patch(
                "sonic-jam/high-refresh-movement",
                SONIC.0,
                SONIC.1,
                Some("sonic-jam/high-refresh"),
                &[],
            ),
            "sonic-jam/physics" => test_patch(
                "sonic-jam/physics",
                SONIC.0,
                SONIC.1,
                Some("sonic-jam/physics"),
                &[],
            ),
            "lights-out/colour" => test_patch(
                "lights-out/colour",
                LIGHTS_OUT.0,
                LIGHTS_OUT.1,
                Some("lights-out/colour"),
                &[],
            ),
            "lights-out/no-flicker" => test_patch(
                "lights-out/no-flicker",
                LIGHTS_OUT.0,
                LIGHTS_OUT.1,
                None,
                &[crate::patches::DisplayHold {
                    mmu: 0x40,
                    entry: 0x55D0,
                }],
            ),
            _ => unreachable!("{id}"),
        }
    }

    const STUB_REGISTRY: crate::enhance::Registry = crate::enhance::Registry {
        create: |request| {
            (request.id == "sonic-jam/high-refresh")
                .then(|| Box::new(StubOverclock) as Box<dyn crate::enhance::Enhancement>)
        },
        always_on: &[],
        ids: &["sonic-jam/high-refresh"],
    };

    fn sonic_speed_cart() -> Cart {
        let patch = patch("sonic-jam/high-refresh-movement");
        let mut cart = Cart::from_bytes(&vec![0; patch.cart_size]).unwrap();
        cart.original_crc = patch.cart_crc;
        cart
    }

    #[test]
    fn high_refresh_overclock_restores_configured_speed_and_dma_cost() {
        let patch = patch("sonic-jam/high-refresh-movement");
        let original = sonic_speed_cart();
        for slot in 0..2 {
            for speed in [OVERCLOCK_STOCK, 250, 800] {
                let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
                let mut system = System::with_registry(bios, STUB_REGISTRY);
                system.set_dma_timing(true);
                system.set_overclock(speed);
                system.overclock_remainder = 1;
                system.insert_cart(slot, original.clone().with_patches(&[patch]).unwrap());
                assert_eq!(system.overclock(), 800);
                assert_eq!(system.patch_overclock(), Some(800));
                assert_eq!(
                    system.machine.bus.dma_cycles_per_kilopixel,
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
                    system.machine.bus.dma_cycles_per_kilopixel,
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
    fn warm_reset_leaves_the_uart_idle_and_sends_nothing() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::new(bios);
        system.poke(regs::URTC, crate::uart::URTC_TX_ENABLE | 0x0C);
        system.reset();
        assert!(system.bus().uart().sent().is_empty());
        assert_eq!(system.bus().reg(regs::URTS), 0x42);
        assert_eq!(system.bus().reg(regs::URTC), 0);
    }

    #[test]
    fn vblank_cycle_does_not_overflow_on_long_runs() {
        assert_eq!(vblank_cycle(1), checked_vblank(1));
        for n in [3_335_999, 3_336_000, 100_000_000] {
            assert_eq!(vblank_cycle(n), checked_vblank(n));
            assert!(vblank_cycle(n + 1) > vblank_cycle(n));
        }
    }

    fn checked_vblank(n: u64) -> u64 {
        u64::try_from(u128::from(n) * u128::from(CPU_HZ) * 1_000_000 / u128::from(REFRESH_UHZ))
            .unwrap()
    }

    #[test]
    fn high_refresh_overclock_keeps_machine_and_halted_time_unscaled() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, STUB_REGISTRY);
        let physics = patch("sonic-jam/physics");
        let patch = patch("sonic-jam/high-refresh-movement");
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
            assert!(system.machine.cycles >= vblank_cycle(system.machine.frame));
            assert!(system.machine.cycles - vblank_cycle(system.machine.frame) < 16);
        }
        system.eject_cart(1);
        assert_eq!(system.overclock(), OVERCLOCK_STOCK);
    }

    #[test]
    fn auto_power_off_override_only_targets_the_verified_kernel_counter_read() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, STUB_REGISTRY);
        // Exercise address scoping without requiring local BIOS ROM files.
        system.auto_power_off_disable_supported = true;
        system.set_auto_power_off_disabled(true);

        for launch in [
            LaunchState::Bios,
            LaunchState::Launched,
            LaunchState::Unknown,
        ] {
            system.machine.launch = launch;
            for window in 0..4 {
                system.machine.cpu.pc = 0x3234 + window as u16 * 0x2000;
                system.machine.bus.banks[window] = Bank {
                    source: BankSource::Kernel,
                    offset: 0xA000,
                };
                system.machine.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = 1;
                system.prevent_bios_auto_power_off();
                assert_eq!(
                    system.machine.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER],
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
            system.machine.cpu.pc = pc;
            system.machine.bus.banks[0] = Bank { source, offset };
            system.set_auto_power_off_disabled(enabled);
            system.auto_power_off_disable_supported = supported;
            system.machine.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER] = 1;
            system.prevent_bios_auto_power_off();
            assert_eq!(system.machine.bus.ram[BIOS_AUTO_POWER_OFF_COUNTER], 1);
        }
    }

    fn cheat_test_system() -> (System, Cheat) {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, STUB_REGISTRY);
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
        system.machine.cpu.pc = 0x2000;
        system.machine.bus.banks[0] = Bank {
            source: BankSource::Cart(1),
            offset: 0,
        };
        (system, cheat)
    }

    #[test]
    fn lights_out_presentation_patch_is_scoped_to_inserted_carts() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, STUB_REGISTRY);
        let patch = patch("lights-out/colour");

        let requested = |s: &System| s.requested_enhancements().collect::<Vec<_>>();
        assert!(requested(&system).is_empty());
        for slot in 0..2 {
            let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
            cart.original_crc = patch.cart_crc;
            cart.patches.push(patch);
            system.insert_cart(slot, cart);
            assert_eq!(requested(&system), [("lights-out/colour", slot)]);
            assert!(system.eject_cart(slot).is_some());
            assert!(requested(&system).is_empty());
        }
    }

    #[test]
    fn presentation_patch_toggle_preserves_an_active_unchanged_display_hold() {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        let mut system = System::with_registry(bios, STUB_REGISTRY);
        let no_flicker = patch("lights-out/no-flicker");
        let colour = patch("lights-out/colour");

        let mut cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
        cart.original_crc = no_flicker.cart_crc;
        cart.patches.push(no_flicker);
        system.insert_cart(0, cart.clone());
        system.display_hold = Some(ActiveHold {
            sp: 0x100,
            since_frame: 10,
        });

        cart.patches.push(colour);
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
        assert_eq!(system.machine.bus.ext_ram[0x123], 42);
        system.machine.bus.ext_ram[0x123] = 3;
        system.load_state(&state).unwrap();
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 42);

        system.machine.cpu.pc = 0x1000;
        system.machine.bus.ext_ram[0x123] = 3;
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 3);
        system.machine.cpu.pc = 0x2000;
        system.machine.bus.banks[0].source = BankSource::Kernel;
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 3);
        system.machine.bus.banks[0].source = BankSource::Cart(0);
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 3);
        system.machine.bus.banks[0].source = BankSource::Cart(1);
        system.set_cheats(Vec::new()).unwrap();
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 3);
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
        assert_eq!(system.machine.bus.ext_ram[0x123], 42);
    }

    #[test]
    fn cheats_match_original_cart_identity_and_can_target_on_chip_ram() {
        let (mut system, mut cheat) = cheat_test_system();
        cheat.address = 0x80;
        system.set_cheats(vec![cheat]).unwrap();
        system.machine.bus.carts[1].as_mut().unwrap().file_crc ^= 1;
        system.step();
        assert_eq!(system.machine.bus.ram[0x80], 42);

        system.machine.bus.ram[0x80] = 3;
        system.insert_cart(1, Cart::from_bytes(&[1; 0x8000]).unwrap());
        system.machine.cpu.pc = 0x2000;
        system.step();
        assert_eq!(system.machine.bus.ram[0x80], 3);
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
            system.machine.cpu.pc = 0x2000;
            system.machine.bus.banks[0].source = BankSource::Cart(1);
            system.step();
            assert_eq!(system.machine.bus.ext_ram[0x123], 42);
            system.machine.bus.ext_ram[0x123] = 3;
        }
        system.eject_cart(1);
        system.machine.cpu.pc = 0x2000;
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 3);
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
