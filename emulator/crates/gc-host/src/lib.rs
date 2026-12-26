//! What a frontend plugs in around the emulated Game.com. None of it is
//! console hardware, so it stays out of `gc-core`, which gives it hooks:
//!
//! - [`link`]: the far end of the link cable: peers (modem and mock online
//!   service, Web Link PC) with [`link::LinkPort`], which unplugs them on a
//!   rewind; two or more consoles joined by a cable or a ring of them
//!   ([`link::cable`], [`link::clock`]);
//!   and link play over a network ([`link::net`], [`link::protocol`])
//! - [`colour_pack`], [`sprite_frames`]: colour packs, applied through the
//!   core's `Colouriser` hook, and the sprite-frame sheets they are edited on
//! - [`cheats`]: cheat definitions, their file format and the built-in list
//! - [`typing`]: typing text on a cartridge's on-screen keyboard
//! - [`softpatch`]: IPS/BPS patch files applied to ROM bytes before loading
//! - [`question_pack`]: new questions for the quiz cartridges, built into a patch
//! - [`patch_defs`]: built-in style patch definitions read from TOML files
//! - [`audio_output`]: filtering and limiting sound for a host device
//! - [`sound_choice`]: the sound options, and the Original and Enhanced sets
//! - [`png`]: a minimal PNG encoder

pub mod audio_output;
pub mod cheats;
pub mod colour_pack;
pub mod link;
pub mod patch_defs;
pub mod png;
pub mod question_pack;
pub mod softpatch;
pub mod sound_choice;
pub mod sprite_frames;
pub mod typing;
