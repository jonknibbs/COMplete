//! Lose masked timer requests during blits, as the hardware does.
//!
//! The core's blit interrupt-loss model ([`Enhancement::blit_irq_loss`],
//! `gc_core::System::set_blit_irq_loss`) is off by default because it shifts
//! the timing of most carts by a few frames. A patch for a game whose speed
//! depends on it names this enhancement to turn it on for that game alone:
//! Fighters MegaMix's round timer, paced by a 24 kHz Timer1, otherwise runs
//! about 13% fast. It has no state and no CPU hooks.

use gc_core::enhance::Enhancement;

pub const ID: &str = "blit-irq-loss";

pub struct BlitIrqLoss;

impl Enhancement for BlitIrqLoss {
    fn id(&self) -> &'static str {
        ID
    }

    fn blit_irq_loss(&self) -> bool {
        true
    }
}
