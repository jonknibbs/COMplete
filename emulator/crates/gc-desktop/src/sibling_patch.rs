//! Patch files beside a cartridge (`<cart>.bps` or `<cart>.ips`).
//!
//! Preferences > General decides whether they are applied, asked about or
//! ignored. While a patched cartridge is inserted the status bar names the
//! patch file, so a patch downloaded alongside a cartridge never changes the
//! game unseen.

use std::path::{Path, PathBuf};

use eframe::egui;
use gc_core::Cart;
use gc_core::crc32::crc32;

use crate::cart_start::CartStart;

/// What to do with a patch file found beside a cartridge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SiblingPatchMode {
    #[default]
    Apply,
    Ask,
    Ignore,
}

impl SiblingPatchMode {
    pub(crate) const ALL: [Self; 3] = [Self::Apply, Self::Ask, Self::Ignore];

    /// The value stored in `desktop.txt`.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Apply => "apply",
            Self::Ask => "ask",
            Self::Ignore => "ignore",
        }
    }

    /// Parses a stored value; case does not matter.
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.id().eq_ignore_ascii_case(id))
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Apply => "Apply",
            Self::Ask => "Ask first",
            Self::Ignore => "Ignore",
        }
    }

    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Apply => "Apply the patch file and name it in the status bar",
            Self::Ask => "Show the patch file's name and CRC32 and ask before applying it",
            Self::Ignore => "Always run the cartridge as it is on disk",
        }
    }
}

/// The patch file applied to a slot's cartridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedPatch {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

/// A patch file waiting for the player to allow or refuse it.
pub(crate) struct PatchQuestion {
    pub(crate) slot: usize,
    /// The cartridge as on disk, to patch if the player allows it.
    cart: Cart,
    pub(crate) patch: PathBuf,
    /// The patch as read when the question was asked: these bytes, whose
    /// CRC32 the player sees, are the ones applied, whatever the file holds
    /// by the time they answer.
    bytes: Vec<u8>,
    pub(crate) name: String,
    pub(crate) crc: u32,
}

/// Which slots run patched, the open questions, and this session's answers.
#[derive(Default)]
pub(crate) struct SiblingPatches {
    applied: [Option<AppliedPatch>; 2],
    /// At most one per slot, asked in slot order.
    questions: Vec<PatchQuestion>,
    /// Answers given this session, by patch file and its CRC32.
    answers: Vec<(PathBuf, u32, bool)>,
}

impl SiblingPatches {
    /// Applies the patch file beside `path`, if there is one and `mode`
    /// (with this session's answers) allows it, and records the result for
    /// `slot`. The file on disk is not changed. Returns the cartridge to
    /// insert and a note for the status line. Under [`SiblingPatchMode::Ask`]
    /// an unanswered patch leaves the cartridge unpatched and opens a
    /// question; see [`Self::answer`].
    pub(crate) fn apply(
        &mut self,
        mode: SiblingPatchMode,
        slot: usize,
        cart: Cart,
        path: &Path,
    ) -> (Cart, Option<String>) {
        self.clear(slot);
        if mode == SiblingPatchMode::Ignore {
            return (cart, None);
        }
        let Some(file) = gc_host::softpatch::sibling(path) else {
            return (cart, None);
        };
        let name = file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let bytes = match gc_core::file::read_capped(&file, gc_host::softpatch::MAX_PATCH_FILE) {
            Ok(bytes) => bytes,
            Err(error) => return (cart, Some(format!("patch file {name} not applied: {error}"))),
        };
        if mode == SiblingPatchMode::Ask {
            let crc = crc32(&bytes);
            match self.answer_for(&file, crc) {
                Some(true) => {}
                Some(false) => return (cart, Some(format!("patch file {name} not applied"))),
                None => {
                    self.questions.push(PatchQuestion {
                        slot,
                        cart: cart.clone(),
                        patch: file,
                        bytes,
                        name: name.clone(),
                        crc,
                    });
                    self.questions.sort_by_key(|q| q.slot);
                    return (cart, Some(format!("patch file {name} found; asking first")));
                }
            }
        }
        self.patch(slot, cart, file, &bytes, name)
    }

    /// Applies `bytes`, read from `file`, to `cart`, recording it for
    /// `slot`; on failure keeps the cartridge unpatched and says why.
    fn patch(
        &mut self,
        slot: usize,
        cart: Cart,
        file: PathBuf,
        bytes: &[u8],
        name: String,
    ) -> (Cart, Option<String>) {
        let patched = gc_host::softpatch::apply(bytes, cart.file_bytes())
            .map_err(|e| e.to_string())
            .and_then(|data| Cart::from_bytes(&data).map_err(|e| e.to_string()));
        match patched {
            Ok(patched) => {
                let note = format!("applied patch file {name} (CRC32 {:08X})", patched.file_crc);
                self.applied[slot] = Some(AppliedPatch { name, path: file });
                (patched, Some(note))
            }
            Err(error) => (cart, Some(format!("patch file {name} not applied: {error}"))),
        }
    }

    fn answer_for(&self, file: &Path, crc: u32) -> Option<bool> {
        self.answers
            .iter()
            .find(|(path, c, _)| path == file && *c == crc)
            .map(|&(_, _, allowed)| allowed)
    }

    /// The patch file applied to `slot`'s cartridge.
    pub(crate) fn applied(&self, slot: usize) -> Option<&AppliedPatch> {
        self.applied[slot].as_ref()
    }

    /// The slot was emptied, or is about to be filled again.
    pub(crate) fn clear(&mut self, slot: usize) {
        self.applied[slot] = None;
        self.questions.retain(|q| q.slot != slot);
    }

    /// The question to show now; emulation waits while there is one.
    pub(crate) fn question(&self) -> Option<&PatchQuestion> {
        self.questions.first()
    }

    /// Records the player's answer to the current question for this
    /// session. When the patch is allowed, returns the slot and the patched
    /// cartridge to put in its place, with a note for the status line.
    pub(crate) fn answer(&mut self, allow: bool) -> Option<(usize, Cart, Option<String>)> {
        if self.questions.is_empty() {
            return None;
        }
        let question = self.questions.remove(0);
        self.answers.push((question.patch.clone(), question.crc, allow));
        if !allow {
            return None;
        }
        let (cart, note) = self.patch(
            question.slot,
            question.cart,
            question.patch,
            &question.bytes,
            question.name,
        );
        Some((question.slot, cart, note))
    }

    /// The current question as a modal; returns the answer once given.
    pub(crate) fn show_question(&self, ctx: &egui::Context) -> Option<bool> {
        let question = self.question()?;
        let mut answer = None;
        egui::Modal::new(egui::Id::new("sibling_patch_question")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading("Apply the patch file?");
            ui.label(format!(
                "A patch file sits next to the cartridge in slot {}. It changes the game \
                 in memory; the cartridge file is not changed.",
                question.slot + 1
            ));
            egui::Grid::new("sibling_patch_details").show(ui, |ui| {
                ui.label("File");
                ui.label(egui::RichText::new(&question.name).strong());
                ui.end_row();
                ui.label("CRC32");
                ui.monospace(format!("{:08X}", question.crc));
                ui.end_row();
                ui.label("Folder");
                ui.label(
                    question
                        .patch
                        .parent()
                        .map_or_else(String::new, |p| p.display().to_string()),
                );
                ui.end_row();
            });
            ui.weak("Apply only patches you trust. Preferences > General changes what happens to patch files.");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Apply patch").clicked() {
                    answer = Some(true);
                }
                if ui.button("Run unpatched").clicked() {
                    answer = Some(false);
                }
            });
        });
        answer
    }
}

impl crate::DesktopApp {
    /// Asks about a patch file beside a cartridge (Preferences > General >
    /// Patch files: Ask first). Emulation waits until every question is
    /// answered, so nothing has run when an allowed patch goes in.
    pub(crate) fn show_sibling_patch_question(&mut self, ctx: &egui::Context) {
        if let Some(allow) = self.session.carts.sibling.show_question(ctx) {
            self.answer_sibling_patch(allow);
            ctx.request_repaint();
        }
    }

    /// The player's answer: an allowed patch replaces the slot's cartridge
    /// and powers on again, keeping the launch already under way.
    pub(crate) fn answer_sibling_patch(&mut self, allow: bool) {
        let Some((slot, cart, note)) = self.session.carts.sibling.answer(allow) else {
            // A power-on waited for the answer; a running game did not start over.
            if self.session.system.as_ref().is_some_and(|s| s.frame() == 0) {
                self.keep_saved_data();
            }
            return;
        };
        let (cart, patch_note) = self.with_enabled_patches(cart);
        if let Some(system) = &mut self.session.system {
            if let Some((crc, _)) = &mut self.session.carts.files[slot] {
                *crc = cart.file_crc;
            }
            let start = if self.session.carts.fast_launch {
                CartStart::Direct
            } else if self.session.carts.auto_launch.is_some() {
                CartStart::Select
            } else {
                CartStart::Menu
            };
            // Before the power-on: an armed direct launch does not survive it.
            self.session.carts.end_auto_launch(system);
            system.insert_cart(slot, cart);
            system.power_on();
            self.begin_launch(start);
        }
        for note in note.into_iter().chain(patch_note) {
            self.session.status = format!("{}; {note}", self.session.status);
        }
    }
}
