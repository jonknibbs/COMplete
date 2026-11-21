use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{ColorImage, TextureHandle, TextureOptions, Vec2};
use gc_core::cpu::{decode, format_instr};
use gc_core::memory::{InputState, button};
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{Bios, Cart, StopReason, System};

const CARTRIDGE_TAP_FRAMES: u8 = 60;

#[derive(Default)]
struct CartridgeTap {
    frames_left: u8,
}

impl CartridgeTap {
    fn start(&mut self) {
        self.frames_left = CARTRIDGE_TAP_FRAMES;
    }

    fn apply(&self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.set_stylus_pixel(30, 40);
        }
    }

    fn cancel(&mut self, input: &mut InputState) {
        if self.frames_left > 0 {
            input.stylus = None;
            self.frames_left = 0;
        }
    }

    fn frame_completed(&mut self, input: &mut InputState) -> bool {
        if self.frames_left == 0 {
            return false;
        }
        self.frames_left -= 1;
        if self.frames_left == 0 {
            input.stylus = None;
            return true;
        }
        false
    }
}

struct DesktopApp {
    system: Option<System>,
    screen: Option<TextureHandle>,
    screen_rect: Option<egui::Rect>,
    running: bool,
    next_frame_at: Instant,
    breakpoint_input: String,
    status: String,
    cartridge_tap: CartridgeTap,
}

impl DesktopApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (system, status) = match load_bios_from_env() {
            Ok(bios) => (
                Some(System::new(bios)),
                "BIOS loaded from GC_ROM_DIR".to_owned(),
            ),
            Err(error) => (None, error),
        };
        let running = system.is_some();
        Self {
            system,
            screen: None,
            screen_rect: None,
            running,
            next_frame_at: Instant::now(),
            breakpoint_input: String::new(),
            status,
            cartridge_tap: CartridgeTap::default(),
        }
    }

    fn install_bios(&mut self, bios: Bios) {
        let carts = self
            .system
            .as_ref()
            .map(|system| system.bus.carts.clone())
            .unwrap_or([None, None]);
        let mut system = System::new(bios);
        for (slot, cart) in carts.into_iter().enumerate() {
            if let Some(cart) = cart {
                system.insert_cart(slot, cart);
            }
        }
        self.system = Some(system);
        self.cartridge_tap = CartridgeTap::default();
        self.running = true;
        self.next_frame_at = Instant::now();
        self.status = "BIOS loaded; machine reset".to_owned();
    }

    fn load_bios_dialog(&mut self) {
        let Some(internal) = rfd::FileDialog::new()
            .set_title("Select the 4 KiB internal BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        let Some(kernel) = rfd::FileDialog::new()
            .set_title("Select the 256 KiB external BIOS")
            .add_filter("BIOS ROM", &["bin", "rom"])
            .pick_file()
        else {
            return;
        };
        match Bios::load(&internal, &kernel) {
            Ok(bios) => self.install_bios(bios),
            Err(error) => self.status = format!("Could not load BIOS: {error}"),
        }
    }

    fn load_bios_from_env(&mut self) {
        match load_bios_from_env() {
            Ok(bios) => self.install_bios(bios),
            Err(error) => self.status = error,
        }
    }

    fn load_cart_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Select a Game.com cartridge")
            .add_filter("Game.com cartridge", &["tgc"])
            .pick_file()
        else {
            return;
        };
        match Cart::load(&path) {
            Ok(cart) => {
                if let Some(system) = &mut self.system {
                    system.insert_cart(0, cart);
                    system.power_on();
                    self.cartridge_tap.cancel(&mut system.bus.input);
                    self.running = true;
                    self.next_frame_at = Instant::now();
                    self.status = format!(
                        "Loaded {}; wait for the BIOS menu, then select Launch cart",
                        path.display()
                    );
                } else {
                    self.status = "Load a BIOS before inserting a cartridge".to_owned();
                }
            }
            Err(error) => self.status = format!("Could not load {}: {error}", path.display()),
        }
    }

    fn keyboard_buttons(ctx: &egui::Context) -> u16 {
        ctx.input(|input| {
            let mut buttons = 0;
            for (key, button) in [
                (egui::Key::ArrowUp, button::UP),
                (egui::Key::ArrowDown, button::DOWN),
                (egui::Key::ArrowLeft, button::LEFT),
                (egui::Key::ArrowRight, button::RIGHT),
                (egui::Key::A, button::A),
                (egui::Key::B, button::B),
                (egui::Key::C, button::C),
                (egui::Key::D, button::D),
                (egui::Key::M, button::MENU),
                (egui::Key::P, button::PAUSE),
                (egui::Key::S, button::SOUND),
                (egui::Key::O, button::POWER),
            ] {
                if input.key_down(key) {
                    buttons |= button;
                }
            }
            buttons
        })
    }

    fn update_stylus(&mut self, ctx: &egui::Context) {
        let Some(rect) = self.screen_rect else {
            return;
        };
        let (down, pos) =
            ctx.input(|input| (input.pointer.primary_down(), input.pointer.interact_pos()));
        let stylus = if down {
            pos.filter(|pos| rect.contains(*pos)).map(|pos| {
                let x = ((pos.x - rect.left()) * SCREEN_WIDTH as f32 / rect.width()) as u32;
                let y = ((pos.y - rect.top()) * SCREEN_HEIGHT as f32 / rect.height()) as u32;
                (
                    x.min(SCREEN_WIDTH as u32 - 1),
                    y.min(SCREEN_HEIGHT as u32 - 1),
                )
            })
        } else {
            None
        };
        if let Some((x, y)) = stylus {
            if let Some(system) = &mut self.system {
                system.bus.input.set_stylus_pixel(x, y);
            }
        } else if let Some(system) = &mut self.system {
            system.bus.input.stylus = None;
        }
    }

    fn add_breakpoint(&mut self) {
        let parsed = self
            .breakpoint_input
            .trim()
            .trim_start_matches('$')
            .trim_start_matches("0x")
            .trim_start_matches("0X");
        match u16::from_str_radix(parsed, 16) {
            Ok(address) => {
                if let Some(system) = &mut self.system {
                    if !system.breakpoints.contains(&address) {
                        system.breakpoints.push(address);
                    }
                    self.status = format!("Breakpoint set at {address:04X}");
                    self.breakpoint_input.clear();
                }
            }
            Err(error) => self.status = format!("Invalid breakpoint address: {error}"),
        }
    }
}

fn load_bios_from_env() -> Result<Bios, String> {
    let Some(path) = std::env::var_os("GC_ROM_DIR").map(PathBuf::from) else {
        return Err("Set GC_ROM_DIR or load BIOS files to start".to_owned());
    };
    Bios::find_in_dir(&path)
        .map_err(|error| format!("Could not load BIOS from {}: {error}", path.display()))
}

impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|input| input.key_pressed(egui::Key::F5)) {
            self.running = !self.running;
            if self.running {
                self.next_frame_at = Instant::now();
            }
        }
        let buttons = Self::keyboard_buttons(ctx);
        if let Some(system) = &mut self.system {
            system.bus.input.buttons = buttons;
        }
        self.update_stylus(ctx);

        let mut step_requested = false;
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .button(if self.running {
                        "Pause (F5)"
                    } else {
                        "Run (F5)"
                    })
                    .clicked()
                {
                    self.running = !self.running;
                    if self.running {
                        self.next_frame_at = Instant::now();
                    }
                }
                if ui.button("Step (F10)").clicked()
                    || ctx.input(|input| input.key_pressed(egui::Key::F10))
                {
                    self.running = false;
                    step_requested = true;
                }
                if (ui.button("Reset (F2)").clicked()
                    || ctx.input(|input| input.key_pressed(egui::Key::F2)))
                    && let Some(system) = &mut self.system
                {
                    system.reset();
                    self.cartridge_tap.cancel(&mut system.bus.input);
                    self.status = "Machine reset".to_owned();
                }
                if ui.button("Load BIOS…").clicked() {
                    self.load_bios_dialog();
                }
                if ui.button("GC_ROM_DIR").clicked() {
                    self.load_bios_from_env();
                }
                if ui.button("Load cart…").clicked() {
                    self.load_cart_dialog();
                }
                let cart_loaded = self
                    .system
                    .as_ref()
                    .is_some_and(|system| system.bus.carts[0].is_some());
                if ui
                    .add_enabled(cart_loaded, egui::Button::new("Launch cart"))
                    .on_hover_text("On the BIOS main menu, hold the Cartridge icon for one second")
                    .clicked()
                {
                    self.cartridge_tap.start();
                    self.running = true;
                    self.next_frame_at = Instant::now();
                    self.status = "Selecting Cartridge on the BIOS menu".to_owned();
                }
                if ui.button("Eject cart").clicked()
                    && let Some(system) = &mut self.system
                {
                    let _ = system.eject_cart(0);
                    system.power_on();
                    self.cartridge_tap.cancel(&mut system.bus.input);
                    self.status = "Cartridge ejected".to_owned();
                }
            });
        });

        if step_requested {
            if let Some(system) = &mut self.system {
                system.step();
            }
        } else if self.running
            && Instant::now() >= self.next_frame_at
            && let Some(system) = &mut self.system
        {
            self.cartridge_tap.apply(&mut system.bus.input);
            let previous_frame = system.frame;
            let reason = system.run_frame();
            if system.frame != previous_frame
                && self.cartridge_tap.frame_completed(&mut system.bus.input)
            {
                self.status =
                    "Cartridge selection sent; if still in the BIOS menu, try again".to_owned();
            }
            match reason {
                StopReason::Done => {}
                reason => {
                    self.running = false;
                    self.status = format!("Execution stopped: {reason:?}");
                }
            }
            self.next_frame_at = Instant::now() + Duration::from_secs_f64(1.0 / 59.732155);
        }

        let mut add_breakpoint = false;
        let mut remove_breakpoint = None;
        egui::SidePanel::right("debugger")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Debugger");
                if let Some(system) = &self.system {
                    ui.label(format!(
                        "Frame: {}   Cycles: {}",
                        system.frame, system.cycles
                    ));
                    ui.monospace(format!(
                        "PC {:04X}   SP {:04X}\nPS0 {:02X}   PS1 {:02X}   SYS {:02X}",
                        system.cpu.pc,
                        system.cpu.sp,
                        system.cpu.ps0,
                        system.cpu.ps1,
                        system.cpu.sys
                    ));
                    ui.separator();
                    ui.label("Registers");
                    egui::Grid::new("registers").num_columns(4).show(ui, |ui| {
                        for row in 0..8 {
                            for col in 0..2 {
                                let reg = row + col * 8;
                                ui.monospace(format!("r{reg:X}"));
                                ui.monospace(format!("{:02X}", system.cpu.r(reg as u8)));
                            }
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Breakpoint");
                        ui.text_edit_singleline(&mut self.breakpoint_input);
                        if ui.button("Add").clicked() {
                            add_breakpoint = true;
                        }
                    });
                    for &address in &system.breakpoints {
                        ui.horizontal(|ui| {
                            ui.monospace(format!("{address:04X}"));
                            if ui.small_button("Remove").clicked() {
                                remove_breakpoint = Some(address);
                            }
                        });
                    }
                    ui.separator();
                    ui.label("Disassembly");
                    let mut address = system.cpu.pc;
                    for _ in 0..12 {
                        let instr = decode(address, |at| system.cpu.peek_byte(&system.bus, at));
                        let text = format!("{:04X}: {}", address, format_instr(&instr));
                        if address == system.cpu.pc {
                            ui.monospace(
                                egui::RichText::new(text)
                                    .strong()
                                    .color(egui::Color32::YELLOW),
                            );
                        } else {
                            ui.monospace(text);
                        }
                        address = instr.next_addr();
                    }
                } else {
                    ui.label("Load a BIOS to start emulation.");
                }
                ui.separator();
                ui.label("Keyboard: arrows, A/B/C/D; M menu, P pause, S sound, O power");
                ui.label("Hold the left mouse button on the screen to use the stylus.");
                ui.label("At the BIOS menu, use Launch cart or hold the Cartridge icon.");
            });
        if add_breakpoint {
            self.add_breakpoint();
        }
        if let (Some(address), Some(system)) = (remove_breakpoint, &mut self.system) {
            system
                .breakpoints
                .retain(|&breakpoint| breakpoint != address);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading("Tiger Game.com");
                if let Some(system) = &self.system {
                    let image = ColorImage::from_rgba_unmultiplied(
                        [SCREEN_WIDTH, SCREEN_HEIGHT],
                        &system.framebuffer_rgba(),
                    );
                    let texture = self.screen.get_or_insert_with(|| {
                        ui.ctx().load_texture(
                            "gamecom-screen",
                            image.clone(),
                            TextureOptions::NEAREST,
                        )
                    });
                    texture.set(image, TextureOptions::NEAREST);
                    let available = ui.available_size();
                    let scale = (available.x / SCREEN_WIDTH as f32)
                        .min(available.y / SCREEN_HEIGHT as f32)
                        .max(1.0);
                    let size = Vec2::new(SCREEN_WIDTH as f32 * scale, SCREEN_HEIGHT as f32 * scale);
                    let response = ui.image((texture.id(), size));
                    self.screen_rect = Some(response.rect);
                } else {
                    self.screen_rect = None;
                    ui.label("No BIOS loaded");
                }
            });
        });
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.label(&self.status);
        });
        if self.running {
            ctx.request_repaint_after(self.next_frame_at.saturating_duration_since(Instant::now()));
        }
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Game.com Emulator",
        options,
        Box::new(|cc| Ok(Box::new(DesktopApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::bios::BiosError;
    use gc_core::memory::BankSource;
    use std::path::Path;

    #[test]
    fn cartridge_tap_is_held_for_completed_frames_and_released() {
        let mut tap = CartridgeTap::default();
        let mut input = InputState::default();
        tap.start();
        for frame in 0..CARTRIDGE_TAP_FRAMES {
            tap.apply(&mut input);
            assert_eq!(input.stylus, Some((1, 2)));
            assert_eq!(
                tap.frame_completed(&mut input),
                frame == CARTRIDGE_TAP_FRAMES - 1
            );
        }
        assert_eq!(input.stylus, None);
        assert!(!tap.frame_completed(&mut input));

        tap.start();
        tap.apply(&mut input);
        tap.cancel(&mut input);
        assert_eq!(input.stylus, None);
        assert!(!tap.frame_completed(&mut input));
    }

    #[test]
    fn cartridge_tap_enters_real_cartridge_code() {
        let dir = std::env::var_os("GC_ROM_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(3)
                    .expect("gc-desktop must remain in the emulator/crates workspace")
                    .join("Roms")
            });
        if !dir.is_dir() {
            eprintln!(
                "skipping cartridge integration test; {} is absent",
                dir.display()
            );
            return;
        }
        let bios = match Bios::find_in_dir(&dir) {
            Ok(bios) => bios,
            Err(BiosError::NotFound { .. }) => {
                eprintln!("skipping cartridge integration test; BIOS files are absent");
                return;
            }
            Err(error) => panic!("failed to load BIOS from {}: {error}", dir.display()),
        };
        assert!(bios.info().internal_known() && bios.info().kernel_known());

        for (name, crc, offset) in [
            ("Lights Out (1997) (71-735).tgc", 0x496E_FA62, 0x8_0000),
            ("Resident Evil 2 (1998) (71-745).tgc", 0x4F09_457D, 0x4_0000),
            ("Sonic Jam (1998) (71-734).tgc", 0x8B4A_63F9, 0x4_0000),
        ] {
            let path = dir.join(name);
            if !path.exists() {
                eprintln!("skipping missing cartridge: {}", path.display());
                continue;
            }
            let cart = Cart::load(&path).expect("cartridge must load");
            assert_eq!(cart.file_crc, crc, "unexpected ROM: {name}");
            let mut system = System::new(bios.clone());
            system.insert_cart(0, cart);
            for _ in 0..1200 {
                assert_eq!(system.run_frame(), StopReason::Done);
            }

            let mut tap = CartridgeTap::default();
            tap.start();
            let mut entered = false;
            while system.frame < 1320 {
                let frame = system.frame;
                tap.apply(&mut system.bus.input);
                while system.frame == frame {
                    let info = system.step();
                    if !info.halted
                        && system.cpu.last_pc == 0x4020
                        && system.bus.banks[1].source == BankSource::Cart(0)
                        && system.bus.banks[1].offset == offset
                    {
                        entered = true;
                    }
                }
                tap.frame_completed(&mut system.bus.input);
            }
            assert!(entered, "BIOS did not enter cartridge code: {name}");
            assert_eq!(system.bus.input.stylus, None);

            if name == "Lights Out (1997) (71-735).tgc" {
                while system.frame < 2500 {
                    if (1900..1960).contains(&system.frame) {
                        system.bus.input.set_stylus_pixel(100, 103);
                    } else {
                        system.bus.input.stylus = None;
                    }
                    assert_eq!(system.run_frame(), StopReason::Done);
                }
                assert_eq!(
                    gc_core::crc32::crc32(&system.framebuffer[..]),
                    0x12F4_7492,
                    "Lights Out did not reach its puzzle screen"
                );
            }
        }
    }
}
