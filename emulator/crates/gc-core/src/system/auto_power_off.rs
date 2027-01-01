//! The host option that keeps the console from switching itself off when
//! nobody touches it.
//!
//! Two things switch an idle console off:
//! * the BIOS's own countdown, which the option holds with a kernel freeze;
//! * a homebrew game's own idle timer, which ends by jumping to the BIOS
//!   power-off routine. Such games first check that the routine is there (the
//!   COMplete open BIOS has none at that address) and carry on when it isn't,
//!   so the option makes that check fail. Power still switches these games
//!   off: the check passes for a short while after the key is down.
//!
//! The open BIOS has the same countdown, so the option holds that one too.
//!
//! [`System::switched_off`] tells a frontend that the console is off, however
//! that came about.

use super::{Freeze, FreezeAt, System};
use crate::bios::Bios;
use crate::bus::{BankSource, button};
use crate::cpu::flags;
use crate::regs;

/// The countdown and its full value, in the verified BIOS pair and the open
/// BIOS.
pub(super) const COUNTER: u16 = 0x012F;
pub(super) const COUNTER_RESET: u8 = 0x5A;
/// Kernel offset of the verified BIOS's read of the countdown.
pub(super) const COUNTER_READ: u32 = 0x0B234;
/// That read in the open BIOS, at an offset that differs between releases:
/// `mov r0, $012F` and `dec r0`.
const OPEN_COUNTER_READ: &[u8] = &[0x38, 0x80, 0x01, 0x2F, 0x09, 0x00];

/// Vblanks after Power was last down in which a game may still switch the
/// console off. A slow game can act on a short press several frames later.
const POWER_KEY_FRAMES: u8 = 60;

/// Vblanks in a row that look switched off before the console counts as off:
/// the BIOS's own start-up looks the same for a moment.
const OFF_FRAMES: u8 = 30;

/// What the option needs to know about a BIOS it works with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct IdleBios {
    /// Kernel offset of the instruction that reads the countdown.
    counter_read: u32,
    /// Games find the power-off routine in it.
    has_routine: bool,
}

impl IdleBios {
    /// The verified BIOS pair.
    pub(super) const ORIGINAL: Self = Self {
        counter_read: COUNTER_READ,
        has_routine: true,
    };

    pub(super) fn of(bios: &Bios) -> Option<Self> {
        if crate::presentation::bios_colour_supported(bios.info()) {
            return Some(Self::ORIGINAL);
        }
        if !bios.is_open() {
            return None;
        }
        let at = bios
            .kernel
            .windows(OPEN_COUNTER_READ.len())
            .position(|code| code == OPEN_COUNTER_READ)?;
        Some(Self {
            counter_read: at as u32,
            has_routine: false,
        })
    }
}

/// The option and what it needs to know; not machine state.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AutoPowerOff {
    pub(super) disabled: bool,
    /// The BIOS, if the option works with it.
    pub(super) bios: Option<IdleBios>,
    /// Vblanks left of [`POWER_KEY_FRAMES`].
    power_key_frames: u8,
    /// Vblanks in a row that looked switched off, up to [`OFF_FRAMES`].
    off_frames: u8,
}

impl AutoPowerOff {
    pub(super) fn new(bios: Option<IdleBios>) -> Self {
        AutoPowerOff {
            bios,
            ..Self::default()
        }
    }

    /// The BIOS to keep on, while the option is in force.
    fn active(&self) -> Option<IdleBios> {
        self.bios.filter(|_| self.disabled)
    }

    /// Refreshes the inactivity countdown just before the shared BIOS routine
    /// reads and decrements it, including during cartridge gameplay.
    pub(super) fn freeze(&self) -> Option<Freeze> {
        self.active().map(|bios| Freeze {
            at: FreezeAt::Kernel(bios.counter_read),
            address: COUNTER,
            value: COUNTER_RESET,
        })
    }
}

impl System {
    /// Whether BIOS auto power-off is disabled for this machine.
    pub fn auto_power_off_disabled(&self) -> bool {
        self.auto_power_off.disabled
    }

    /// Whether the option works with this BIOS: the verified pair or the open
    /// BIOS.
    pub fn auto_power_off_disable_supported(&self) -> bool {
        self.auto_power_off.bios.is_some()
    }

    /// Keeps the console on when it is left idle, with those BIOSes: neither
    /// the BIOS nor a homebrew game's own idle timer switches it off. This
    /// host setting survives resets and save-state loads.
    pub fn set_auto_power_off_disabled(&mut self, disabled: bool) {
        self.auto_power_off.disabled = disabled;
        self.refresh_freezes();
        self.update_power_off_hidden();
    }

    /// The console is switched off: the BIOS has turned the screen off and
    /// waits for Power.
    pub fn switched_off(&self) -> bool {
        self.auto_power_off.off_frames == OFF_FRAMES
    }

    /// After a reset or a state load: counts afresh.
    pub(crate) fn forget_switched_off(&mut self) {
        self.auto_power_off.off_frames = 0;
    }

    /// Whether the machine is as a BIOS leaves it while switched off: the
    /// LCD off, and kernel code running that only Power's interrupt, which
    /// the original BIOS enables between polls of the key, could disturb.
    fn looks_switched_off(&self) -> bool {
        let (cpu, bus) = (&self.machine.cpu, &self.machine.bus);
        let in_kernel = (0x2000..0xA000).contains(&cpu.pc)
            && bus.banks[usize::from((cpu.pc - 0x2000) >> 13)].source == BankSource::Kernel;
        in_kernel
            && !cpu.halted
            && cpu.ps1 & flags::I == 0
            && bus.reg(regs::LCDC) & 0x80 == 0
            && bus.reg(regs::IE0) == 0
            && bus.reg(regs::IE1) & !0x04 == 0
    }

    /// At each vblank: notes whether Power is down, and whether the console
    /// is off.
    pub(super) fn track_power(&mut self) {
        let off = self.looks_switched_off();
        let option = &mut self.auto_power_off;
        if self.machine.bus.input.buttons & button::POWER != 0 {
            option.power_key_frames = POWER_KEY_FRAMES;
        } else {
            option.power_key_frames = option.power_key_frames.saturating_sub(1);
        }
        option.off_frames = if off {
            OFF_FRAMES.min(option.off_frames + 1)
        } else {
            0
        };
        self.update_power_off_hidden();
    }

    fn update_power_off_hidden(&mut self) {
        let option = self.auto_power_off;
        self.machine.bus.power_off_hidden = option.active().is_some_and(|bios| bios.has_routine) && option.power_key_frames == 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::{INTERNAL_SIZE, KERNEL_SIZE};
    use crate::bus::Bank;
    use crate::cpu::Bus;

    /// A console whose BIOS has the power-off routine's first bytes, mapped
    /// where games look for it.
    fn console() -> System {
        let mut kernel = vec![0; KERNEL_SIZE];
        kernel[0x46C5..0x46C9].copy_from_slice(&[0x00, 0x00, 0x39, 0x80]);
        let mut system = System::new(Bios::from_bytes(&[0; INTERNAL_SIZE], &kernel).unwrap());
        system.auto_power_off.bios = Some(IdleBios::ORIGINAL);
        system.machine.bus.banks[0] = Bank {
            source: BankSource::Kernel,
            offset: 0x4000,
        };
        system
    }

    /// The check homebrew makes before it jumps to the routine.
    fn game_finds_power_off(system: &mut System) -> bool {
        let bus = &mut system.machine.bus;
        [0x26C5, 0x26C6, 0x26C7, 0x26C8].map(|addr| bus.read(addr)) == [0x00, 0x00, 0x39, 0x80]
    }

    #[test]
    fn an_idle_game_does_not_find_the_power_off_routine() {
        let mut system = console();
        assert!(game_finds_power_off(&mut system));
        system.set_auto_power_off_disabled(true);
        assert!(!game_finds_power_off(&mut system));
        // `mov r0, #0` in place of `clr r0`: the BIOS's own power-off still works.
        assert_eq!(system.machine.bus.read(0x26C5), 0xC0);
        assert_eq!(system.machine.bus.read(0x26C6), 0x00);
        system.set_auto_power_off_disabled(false);
        assert!(game_finds_power_off(&mut system));
    }

    #[test]
    fn the_power_key_still_switches_a_game_off() {
        let mut system = console();
        system.set_auto_power_off_disabled(true);
        system.input_mut().buttons = button::POWER;
        assert!(game_finds_power_off(&mut system), "at once, before a vblank");
        system.track_power();
        assert!(game_finds_power_off(&mut system));
        system.input_mut().buttons = 0;
        for _ in 1..POWER_KEY_FRAMES {
            system.track_power();
            assert!(game_finds_power_off(&mut system));
        }
        system.track_power();
        assert!(!game_finds_power_off(&mut system));
    }

    #[test]
    fn only_the_routine_in_the_verified_bios_is_hidden() {
        let mut system = console();
        system.set_auto_power_off_disabled(true);
        // The same address with another bank mapped there.
        system.machine.bus.banks[0].offset = 0x8000;
        assert_eq!(system.machine.bus.read(0x26C5), 0);
        // An unknown BIOS.
        let mut system = console();
        system.auto_power_off.bios = None;
        system.set_auto_power_off_disabled(true);
        assert!(game_finds_power_off(&mut system));
        // The open BIOS has other code there, which must read as it is.
        system.auto_power_off.bios = Some(IdleBios {
            counter_read: 0,
            has_routine: false,
        });
        system.set_auto_power_off_disabled(true);
        assert!(game_finds_power_off(&mut system));
    }
}
