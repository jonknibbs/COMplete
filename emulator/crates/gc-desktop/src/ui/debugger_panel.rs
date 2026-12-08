//! The debugger panel's parts: CPU state, the breakpoint list and the disassembly.

use super::*;

/// Frame and cycle counts, the CPU's control registers and r0-rF.
pub(super) fn cpu_state(ui: &mut egui::Ui, system: &System) {
    ui.label(format!(
        "Frame: {}   Cycles: {}",
        system.frame(),
        system.cycles()
    ));
    ui.monospace(format!(
        "PC {:04X}   SP {:04X}\nPS0 {:02X}   PS1 {:02X}   SYS {:02X}",
        system.cpu().pc,
        system.cpu().sp,
        system.cpu().ps0,
        system.cpu().ps1,
        system.cpu().sys
    ));
    ui.separator();
    ui.label("Registers");
    egui::Grid::new("registers").num_columns(4).show(ui, |ui| {
        for row in 0..8 {
            for col in 0..2 {
                let reg = row + col * 8;
                ui.monospace(format!("r{reg:X}"));
                ui.monospace(format!("{:02X}", system.cpu().r(reg as u8)));
            }
            ui.end_row();
        }
    });
}

/// The breakpoint entry and the breakpoints set. Returns whether Add was
/// pressed and a breakpoint to remove, if any.
pub(super) fn breakpoint_list(
    ui: &mut egui::Ui,
    system: &System,
    input: &mut String,
) -> (bool, Option<u16>) {
    let mut add = false;
    let mut remove = None;
    ui.horizontal(|ui| {
        ui.label("Breakpoint");
        ui.add(egui::TextEdit::singleline(input).id(egui::Id::new("breakpoint_input")));
        if ui
            .button("Add")
            .on_hover_text("Pause when the CPU reaches this address (hex)")
            .clicked()
        {
            add = true;
        }
    });
    for &address in system.breakpoints() {
        ui.horizontal(|ui| {
            ui.monospace(format!("{address:04X}"));
            if ui.small_button("Remove").clicked() {
                remove = Some(address);
            }
        });
    }
    (add, remove)
}

/// The twelve instructions from PC, the current one highlighted.
pub(super) fn disassembly(ui: &mut egui::Ui, system: &System) {
    ui.label("Disassembly");
    let mut address = system.cpu().pc;
    for _ in 0..12 {
        let instr = decode(address, |at| system.peek(at));
        let text = format!("{:04X}: {}", address, format_instr(&instr));
        if address == system.cpu().pc {
            ui.monospace(
                egui::RichText::new(text)
                    .strong()
                    .color(crate::theme::tokens(ui).accent),
            );
        } else {
            ui.monospace(text);
        }
        address = instr.next_addr();
    }
}
