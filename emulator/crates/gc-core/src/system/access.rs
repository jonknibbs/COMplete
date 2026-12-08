//! Accessors and debugging hooks: CPU and bus views, peek and poke,
//! breakpoints, watches, logs, and the test-only escape hatches.

use super::*;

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
