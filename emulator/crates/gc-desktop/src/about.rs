//! Help > About: version, build commit, the app icon and the licences of the
//! bundled fonts and icons.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::sync::Arc;

use crate::theme::space;

pub(crate) const APP_NAME: &str = "COMplete";
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The git commit this binary was built from, or "unknown".
pub(crate) const BUILD_HASH: &str = env!("GC_BUILD_HASH");

/// The icon at 256×256, drawn by `tools/make_app_icon.py`.
const ICON_PNG: &[u8] = include_bytes!("../assets/icon/icon-256.png");

/// A bundled asset and its licence text.
pub(crate) struct Notice {
    pub name: &'static str,
    pub licence: &'static str,
    pub text: &'static str,
}

pub(crate) const NOTICES: [Notice; 4] = [
    Notice {
        name: "Inter (interface font)",
        licence: "SIL Open Font License 1.1",
        text: include_str!("../assets/licences/Inter-OFL.txt"),
    },
    Notice {
        name: "JetBrains Mono (debugger font)",
        licence: "SIL Open Font License 1.1",
        text: include_str!("../assets/licences/JetBrainsMono-OFL.txt"),
    },
    Notice {
        name: "Phosphor Icons",
        licence: "MIT",
        text: include_str!("../assets/licences/Phosphor-MIT.txt"),
    },
    Notice {
        name: "Open BIOS start-up voice (Flite, CMU ARCTIC)",
        licence: "MIT-style",
        text: include_str!("../../../demo/THIRD-PARTY-NOTICES"),
    },
];

/// Decodes the bundled icon to RGBA. Returns width, height and pixels.
pub(crate) fn icon_rgba() -> (u32, u32, Vec<u8>) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("bundled icon is a valid PNG");
    let mut pixels = vec![
        0;
        reader
            .output_buffer_size()
            .expect("bundled icon fits in memory")
    ];
    let info = reader
        .next_frame(&mut pixels)
        .expect("bundled icon decodes");
    pixels.truncate(info.buffer_size());
    assert_eq!(
        info.color_type,
        png::ColorType::Rgba,
        "bundled icon is RGBA"
    );
    (info.width, info.height, pixels)
}

/// The window and taskbar icon.
pub(crate) fn window_icon() -> Arc<egui::IconData> {
    let (width, height, rgba) = icon_rgba();
    Arc::new(egui::IconData {
        rgba,
        width,
        height,
    })
}

#[derive(Default)]
pub(crate) struct AboutWindow {
    pub open: bool,
    icon: Option<TextureHandle>,
}

impl AboutWindow {
    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let icon = self.icon.get_or_insert_with(|| {
            let (width, height, rgba) = icon_rgba();
            let image =
                ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba);
            ctx.load_texture("about-icon", image, TextureOptions::NEAREST)
        });
        let mut open = self.open;
        egui::Window::new(format!("About {APP_NAME}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((icon.id(), egui::vec2(64.0, 64.0))));
                    ui.add_space(space::M);
                    ui.vertical(|ui| {
                        ui.heading(APP_NAME);
                        ui.label(format!("Version {VERSION}"));
                        ui.horizontal(|ui| {
                            ui.weak("Build");
                            ui.monospace(BUILD_HASH);
                            if ui
                                .small_button(egui_phosphor::regular::COPY)
                                .on_hover_text("Copy the version and build")
                                .clicked()
                            {
                                ui.ctx()
                                    .copy_text(format!("{APP_NAME} {VERSION} ({BUILD_HASH})"));
                            }
                        });
                    });
                });
                ui.add_space(space::M);
                ui.label("An emulator and enhancement workbench for a 1997 handheld console.");
                ui.weak(
                    "An independent project, not affiliated with or endorsed by the console's \
                     maker. The BIOS included is COMplete's own; the console's BIOS and cartridge \
                     images are not.",
                );
                ui.add_space(space::M);
                ui.separator();
                ui.strong("Licences");
                ui.label(format!(
                    "{APP_NAME} is released under the MIT licence. Bundled third-party assets:"
                ));
                for notice in &NOTICES {
                    egui::CollapsingHeader::new(format!("{} — {}", notice.name, notice.licence))
                        .id_salt(notice.name)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(180.0)
                                .show(ui, |ui| ui.small(notice.text));
                        });
                }
                ui.weak(
                    "Rust libraries (egui, eframe, rustls and others) are used under their \
                     own open-source licences (MIT, Apache-2.0, ISC and others).",
                );
            });
        self.open = open;
    }
}
