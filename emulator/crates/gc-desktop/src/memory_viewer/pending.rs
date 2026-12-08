//! Edits, breakpoints, watches and searches the window asked for, applied once it has drawn.

use super::*;

impl MemoryViewer {
    /// Applies what the last frame's controls requested.
    pub(super) fn apply_pending(&mut self, ctx: &egui::Context, host: &mut MemoryHost) {
        if let Some((address, value)) = self.pending_edit.take() {
            if host.running {
                self.error = Some("Pause emulation before editing memory.".into());
            } else if let Some(system) = &mut *host.system {
                system.poke(address, value);
                self.error = None;
                ctx.request_repaint();
            }
        }
        if let Some(address) = self.pending_breakpoint.take()
            && let Some(system) = &mut *host.system
            && !system.breakpoints().contains(&address)
        {
            system.breakpoints_mut().push(address);
        }
        if let Some(index) = self.pending_watch_remove.take()
            && index < self.watches.len()
        {
            self.watches.remove(index);
            if let Err(error) = self.save_watches(host) {
                self.error = Some(error);
            }
            if let Some(system) = &mut *host.system {
                system.set_write_watches(
                    self.watches
                        .iter()
                        .map(|watch| (watch.address, watch.address))
                        .collect(),
                );
            }
        }
        if let Some(watch) = self.pending_watch.take()
            && !self
                .watches
                .iter()
                .any(|existing| existing.address == watch.address)
        {
            self.watches.push(watch.clone());
            if let Some(system) = &mut *host.system {
                system.add_write_watch((watch.address, watch.address));
            }
            if let Err(error) = self.save_watches(host) {
                self.error = Some(error);
            }
        }
        if let Some(start_search) = self.pending_search.take()
            && let Some(system) = host.system.as_ref()
        {
            self.search(system, start_search);
        }
    }

    /// Starts a search for the typed value, or narrows the last one.
    fn search(&mut self, system: &System, start_search: bool) {
        let text = self.search_value.trim();
        let text = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        let parsed = u16::from_str_radix(text, 16);
        let max_value = if self.search_word {
            u16::MAX
        } else {
            u8::MAX.into()
        };
        match parsed {
            Ok(target) if target <= max_value => {
                if start_search {
                    self.search_candidates =
                        find_memory_values(system, self.region, target, self.search_word);
                } else {
                    narrow_memory_values(
                        system,
                        self.region,
                        self.search_word,
                        self.search_filter,
                        &mut self.search_candidates,
                    );
                }
                self.error = None;
            }
            Ok(_) => {
                self.error = Some(if self.search_word {
                    "A word search value must be between 0000 and FFFF.".into()
                } else {
                    "A byte search value must be between 00 and FF.".into()
                });
            }
            Err(error) => self.error = Some(format!("Invalid search value: {error}")),
        }
    }
}
