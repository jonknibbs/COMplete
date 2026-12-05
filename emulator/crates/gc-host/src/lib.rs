//! What a frontend plugs in around the emulated Game.com. None of it is
//! console hardware, so it stays out of `gc-core`, which gives it hooks:
//!
//! - [`link`]: peers on the link cable (modem and mock online service, Web
//!   Link PC) and [`link::LinkPort`], which unplugs them on a rewind
//! - [`cheats`]: cheat definitions, their file format and the built-in list
//! - [`typing`]: typing text on a cartridge's on-screen keyboard
//! - [`softpatch`]: IPS/BPS patch files applied to ROM bytes before loading
//! - [`audio_output`]: resampling and filtering sound for a host device
//! - [`png`]: a minimal PNG encoder

pub mod audio_output;
pub mod cheats;
pub mod link;
pub mod png;
pub mod softpatch;
pub mod typing;
