//! Game.com link play between machines (`docs/link-play-research.md`):
//! [`protocol`], the event protocol two ends of a network link cable speak,
//! and [`adapter`], the logic of an adapter that puts a real console's link
//! port on the network. `no_std` and without dependencies, so the same code
//! runs in the emulator (`gc_host::link::net`) and in adapter firmware.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod adapter;
pub mod protocol;
