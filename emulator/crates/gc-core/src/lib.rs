//! Emulation core for the Tiger Game.com (Sharp SM8521).
//!
//! Accuracy target: instruction-for-instruction parity with MAME's `gamecom`
//! driver, so traces can be compared. Enhancements (overclocking, patches) are
//! layered on top and are always optional.

pub mod audio;
pub mod audio_output;
pub mod bios;
pub mod cart;
pub mod cheats;
pub mod colour_pack;
pub mod compat;
pub mod cpu;
pub mod crc32;
pub mod enhance;
pub mod graphics;
pub mod hex;
pub mod memory;
pub mod modem;
pub mod online_service;
pub mod patches;
pub mod png;
pub mod presentation;
pub mod profiler;
pub mod provenance;
pub mod regs;
pub mod savestate;
pub mod softpatch;
pub mod sprite_frames;
pub mod system;
pub mod typing;
pub mod uart;
pub mod web_link;

pub use bios::Bios;
pub use cart::Cart;
pub use memory::{GameComBus, InputState, button};
pub use savestate::StateError;
pub use system::{SCREEN_HEIGHT, SCREEN_WIDTH, StopReason, System};
