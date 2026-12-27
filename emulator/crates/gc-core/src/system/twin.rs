//! A second console identical to the first, for two-player link play on
//! one computer.

use super::System;
use crate::savestate::StateError;

impl System {
    /// A second console in the same state as this one: the same BIOS,
    /// cartridges (with their patches) and enhancements, the same CPU speed,
    /// DMA timing, interrupt latching, auto power-off, battery RAM, sound and
    /// LCD pens, and the machine state at this instruction. Debugger settings, cheats and the
    /// profiler are not copied, and neither is a colouriser (a colour pack is
    /// a host object; `gc_host::colour_pack::install` adds one).
    pub fn twin(&self) -> Result<System, StateError> {
        let bus = &self.machine.bus;
        let mut twin = System::with_registry(bus.bios().clone(), self.enhancements.registry());
        for (slot, cart) in bus.carts().iter().enumerate() {
            if let Some(cart) = cart {
                twin.insert_cart(slot, cart.clone());
            }
        }
        twin.set_overclock(self.overclock_setting);
        twin.set_dma_timing(self.dma_timing);
        twin.set_irq_latch(self.irq_latch());
        twin.set_blit_irq_loss(self.blit_irq_loss_setting());
        twin.set_auto_power_off_disabled(self.auto_power_off_disabled());
        twin.set_battery_ram(self.battery_ram());
        twin.audio_mut()
            .set_smooth_sample_starts(self.machine.bus.audio.smooth_sample_starts());
        twin.audio_mut()
            .set_smooth_note_edges(self.machine.bus.audio.smooth_note_edges());
        twin.audio_mut()
            .set_mix_dac_with_tones(self.machine.bus.audio.mix_dac_setting());
        twin.audio_mut()
            .set_render_options(self.machine.bus.audio.render_options());
        twin.audio_mut()
            .set_overlap_samples(self.machine.bus.audio.overlap_samples());
        twin.set_lcd_pens(*self.lcd_pens());
        twin.load_state(&self.save_state())?;
        Ok(twin)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Bios, Cart, System};

    #[test]
    fn a_twin_runs_exactly_like_the_original() {
        let bios = Bios::from_bytes(
            &[0; crate::bios::INTERNAL_SIZE],
            &[0; crate::bios::KERNEL_SIZE],
        )
        .unwrap();
        let mut system = System::new(bios);
        system.insert_cart(0, Cart::from_bytes(&vec![0xA6; 0x8000]).unwrap());
        system.set_overclock(150);
        system.set_dma_timing(true);
        system.set_irq_latch(!system.irq_latch());
        system.set_blit_irq_loss(true);
        system.audio_mut().set_smooth_note_edges(true);
        system.audio_mut().set_mix_dac_with_tones(true);
        let render = crate::audio::RenderOptions { band_limited: true, stereo_width: 20, ..Default::default() };
        system.audio_mut().set_render_options(render);
        system.audio_mut().set_overlap_samples(true);
        system.run_until(123_457);
        let mut twin = system.twin().unwrap();
        assert_eq!(twin.overclock(), 150);
        assert!(twin.dma_timing());
        assert_eq!(twin.irq_latch(), system.irq_latch());
        assert!(twin.blit_irq_loss());
        assert!(twin.bus().audio().smooth_note_edges());
        assert!(twin.bus().audio().mix_dac_setting());
        assert_eq!(twin.bus().audio().render_options(), render);
        assert!(twin.bus().audio().overlap_samples());
        assert_eq!(twin.save_state(), system.save_state());
        system.run_until(500_000);
        twin.run_until(500_000);
        assert_eq!(twin.save_state(), system.save_state());
    }
}
