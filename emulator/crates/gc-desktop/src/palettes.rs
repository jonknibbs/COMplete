//! View > Palette: the colours of the five LCD shades on plain (uncoloured)
//! frames. A few palettes are built in; the user can add their own, which
//! are kept in the desktop settings.

use eframe::egui;
use gc_core::presentation::LcdPens;
use gc_core::system::PENS;

/// The palette used when none is chosen, or the chosen one no longer exists.
pub(crate) const DEFAULT_NAME: &str = "Game.com LCD";

/// Built-in palettes, darkest pen first.
pub(crate) const BUILT_IN: &[(&str, LcdPens)] = &[
    (DEFAULT_NAME, PENS),
    (
        "Greyscale",
        [
            [0x00, 0x00, 0x00],
            [0x48, 0x48, 0x48],
            [0x88, 0x88, 0x88],
            [0xC0, 0xC0, 0xC0],
            [0xF8, 0xF8, 0xF8],
        ],
    ),
    (
        "Paper",
        [
            [0x22, 0x20, 0x1C],
            [0x58, 0x54, 0x4C],
            [0x8E, 0x89, 0x7E],
            [0xC6, 0xC1, 0xB4],
            [0xF0, 0xEC, 0xE0],
        ],
    ),
    (
        "Pea soup",
        [
            [0x0F, 0x38, 0x0F],
            [0x30, 0x62, 0x30],
            [0x5E, 0x84, 0x24],
            [0x8B, 0xAC, 0x0F],
            [0x9B, 0xBC, 0x0F],
        ],
    ),
    (
        "Backlit blue",
        [
            [0x0A, 0x10, 0x30],
            [0x1E, 0x3C, 0x8C],
            [0x3C, 0x78, 0xC8],
            [0x78, 0xB4, 0xEC],
            [0xD0, 0xEC, 0xFF],
        ],
    ),
    (
        "Amber",
        [
            [0x1A, 0x0A, 0x00],
            [0x5A, 0x2A, 0x00],
            [0xA0, 0x5A, 0x00],
            [0xE0, 0x92, 0x20],
            [0xFF, 0xCC, 0x66],
        ],
    ),
    (
        "Red night",
        [
            [0x00, 0x00, 0x00],
            [0x3C, 0x00, 0x00],
            [0x80, 0x10, 0x10],
            [0xC0, 0x30, 0x20],
            [0xFF, 0x64, 0x48],
        ],
    ),
    (
        "Inverted",
        [
            [0xF0, 0xF0, 0xE8],
            [0xB8, 0xB8, 0xB0],
            [0x78, 0x78, 0x70],
            [0x38, 0x38, 0x34],
            [0x00, 0x00, 0x00],
        ],
    ),
];

const PEN_LABELS: [&str; 5] = [
    "Pen 0 (darkest)",
    "Pen 1",
    "Pen 2",
    "Pen 3",
    "Pen 4 (lightest)",
];

/// A palette the user made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Palette {
    pub name: String,
    pub pens: LcdPens,
}

impl Palette {
    /// `RRGGBB,RRGGBB,RRGGBB,RRGGBB,RRGGBB <name>`, as stored in settings.
    pub(crate) fn serialize(&self) -> String {
        let colours: Vec<String> = self
            .pens
            .iter()
            .map(|[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"))
            .collect();
        format!("{} {}", colours.join(","), self.name)
    }

    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        let (colours, name) = value
            .trim()
            .split_once(' ')
            .ok_or("must be '<5 RRGGBB colours, comma-separated> <name>'")?;
        let name = name.trim();
        if name.is_empty() {
            return Err("has an empty palette name".to_owned());
        }
        let mut pens = [[0; 3]; 5];
        let mut count = 0;
        for (index, colour) in colours.split(',').enumerate() {
            let pen = pens.get_mut(index).ok_or("must have exactly 5 colours")?;
            *pen = parse_colour(colour)
                .ok_or_else(|| format!("has an invalid colour '{colour}' (use RRGGBB)"))?;
            count += 1;
        }
        if count != 5 {
            return Err("must have exactly 5 colours".to_owned());
        }
        Ok(Self {
            name: name.to_owned(),
            pens,
        })
    }
}

fn parse_colour(text: &str) -> Option<[u8; 3]> {
    if text.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(text, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}

fn built_in(name: &str) -> Option<LcdPens> {
    BUILT_IN
        .iter()
        .find(|(built_in, _)| *built_in == name)
        .map(|&(_, pens)| pens)
}

/// The colours of the palette called `name`: a custom one, then a built-in
/// one, else the default.
pub(crate) fn resolve(name: &str, custom: &[Palette]) -> LcdPens {
    custom
        .iter()
        .find(|palette| palette.name == name)
        .map(|palette| palette.pens)
        .or_else(|| built_in(name))
        .unwrap_or(PENS)
}

/// Whether a palette name is free: not empty, not built in and not used by
/// another custom palette (`except` is the one being renamed).
fn name_free(name: &str, custom: &[Palette], except: Option<usize>) -> bool {
    let name = name.trim();
    !name.is_empty()
        && built_in(name).is_none()
        && !custom
            .iter()
            .enumerate()
            .any(|(index, palette)| Some(index) != except && palette.name == name)
}

/// A name based on `base` that no palette uses yet.
fn unique_name(base: &str, custom: &[Palette]) -> String {
    if name_free(base, custom, None) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| name_free(name, custom, None))
        .expect("some numbered name is free")
}

/// What the editor changed this frame.
#[derive(Default, PartialEq, Eq, Debug)]
pub(crate) struct EditorChange {
    /// The palette list or the chosen palette changed.
    pub changed: bool,
    /// A colour is being dragged: apply it now but save once it is let go.
    pub live_only: bool,
}

/// View > Palette > Edit palettes...: choose, add, rename, recolour and
/// delete palettes.
#[derive(Default)]
pub(crate) struct PaletteEditor {
    pub(crate) open: bool,
    /// Changed since the settings were last saved.
    pub(crate) unsaved: bool,
    /// The name field of the selected custom palette, while it is edited.
    name_edit: Option<(usize, String)>,
    rect: Option<egui::Rect>,
}

impl PaletteEditor {
    pub(crate) fn blocks_pointer(&self, ctx: &egui::Context) -> bool {
        self.open
            && self.rect.is_some_and(|rect| {
                ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| rect.contains(pos))
                })
            })
    }

    /// Shows the window; `selected` is the chosen palette's name.
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        selected: &mut String,
        custom: &mut Vec<Palette>,
    ) -> EditorChange {
        let mut change = EditorChange::default();
        if !self.open {
            self.rect = None;
            return change;
        }
        let mut open = self.open;
        self.rect = egui::Window::new("Palettes")
            .open(&mut open)
            .default_width(380.0)
            .resizable(false)
            .show(ctx, |ui| self.ui(ui, selected, custom, &mut change))
            .map(|response| response.response.rect);
        if !open {
            self.open = false;
            self.name_edit = None;
            self.rect = None;
        }
        change
    }

    fn ui(
        &mut self,
        ui: &mut egui::Ui,
        selected: &mut String,
        custom: &mut Vec<Palette>,
        change: &mut EditorChange,
    ) {
        ui.label(
            "The colours of the screen's five shades. Colour packs and BIOS colour \
             still colour the screens they cover.",
        );
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_min_width(130.0);
                ui.strong("Built in");
                for (name, pens) in BUILT_IN {
                    if palette_row(ui, name, pens, selected == name) {
                        *selected = (*name).to_owned();
                        change.changed = true;
                    }
                }
                ui.add_space(4.0);
                ui.strong("Yours");
                if custom.is_empty() {
                    ui.weak("None yet");
                }
                for palette in custom.iter() {
                    if palette_row(ui, &palette.name, &palette.pens, *selected == palette.name) {
                        selected.clone_from(&palette.name);
                        change.changed = true;
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| self.details(ui, selected, custom, change));
        });
    }

    /// The chosen palette's name and colours, and the add and delete buttons.
    fn details(
        &mut self,
        ui: &mut egui::Ui,
        selected: &mut String,
        custom: &mut Vec<Palette>,
        change: &mut EditorChange,
    ) {
        let index = custom.iter().position(|palette| palette.name == *selected);
        match index {
            Some(index) => {
                let (edited, text) = self
                    .name_edit
                    .get_or_insert_with(|| (index, custom[index].name.clone()));
                if *edited != index {
                    *edited = index;
                    text.clone_from(&custom[index].name);
                }
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(text);
                });
                let wanted = text.trim();
                if wanted != custom[index].name {
                    if name_free(wanted, custom, Some(index)) {
                        custom[index].name = wanted.to_owned();
                        selected.clone_from(&custom[index].name);
                        change.changed = true;
                    } else {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "That name is empty or already used.",
                        );
                    }
                }
                for (pen, label) in custom[index].pens.iter_mut().zip(PEN_LABELS) {
                    ui.horizontal(|ui| {
                        let response = ui.color_edit_button_srgb(pen);
                        ui.label(label);
                        if response.changed() {
                            change.changed = true;
                            change.live_only = true;
                        }
                    });
                }
            }
            None => {
                self.name_edit = None;
                let pens = resolve(selected, custom);
                ui.label(selected.as_str());
                ui.weak("Built-in palettes can't be changed; copy one to edit it.");
                for (pen, label) in pens.iter().zip(PEN_LABELS) {
                    ui.horizontal(|ui| {
                        swatch(ui, *pen, egui::vec2(36.0, 18.0));
                        ui.label(label);
                    });
                }
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button("Copy as new")
                .on_hover_text("Add a palette of your own, starting from these colours")
                .clicked()
            {
                let base = format!("{selected} copy");
                let palette = Palette {
                    name: unique_name(base.trim(), custom),
                    pens: resolve(selected, custom),
                };
                selected.clone_from(&palette.name);
                custom.push(palette);
                change.changed = true;
            }
            if ui
                .add_enabled(index.is_some(), egui::Button::new("Delete"))
                .on_disabled_hover_text("Built-in palettes can't be deleted")
                .clicked()
                && let Some(index) = index
            {
                custom.remove(index);
                self.name_edit = None;
                *selected = DEFAULT_NAME.to_owned();
                change.changed = true;
            }
        });
    }
}

fn swatch(ui: &mut egui::Ui, [r, g, b]: [u8; 3], size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, b));
}

/// One selectable palette: a strip of its colours and its name. Returns
/// whether it was clicked.
fn palette_row(ui: &mut egui::Ui, name: &str, pens: &LcdPens, chosen: bool) -> bool {
    ui.horizontal(|ui| {
        for &pen in pens {
            swatch(ui, pen, egui::vec2(10.0, 14.0));
        }
        ui.selectable_label(chosen, name).clicked()
    })
    .inner
}

/// The View > Palette submenu: the palettes as radio buttons. Returns
/// whether the choice changed and whether the editor should open.
pub(crate) fn menu(ui: &mut egui::Ui, selected: &mut String, custom: &[Palette]) -> (bool, bool) {
    let mut changed = false;
    let names = BUILT_IN
        .iter()
        .map(|(name, pens)| (*name, pens))
        .chain(custom.iter().map(|p| (p.name.as_str(), &p.pens)));
    for (index, (name, pens)) in names.enumerate() {
        if index == BUILT_IN.len() {
            ui.separator();
        }
        let chosen = *selected == name
            || (index == 0
                && !BUILT_IN.iter().any(|(n, _)| n == selected)
                && !custom.iter().any(|p| p.name == *selected));
        let clicked = ui
            .horizontal(|ui| {
                let clicked = ui.radio(chosen, name).clicked();
                for &pen in pens {
                    swatch(ui, pen, egui::vec2(8.0, 12.0));
                }
                clicked
            })
            .inner;
        if clicked && *selected != name {
            *selected = name.to_owned();
            changed = true;
        }
    }
    ui.separator();
    let edit = ui
        .button("Edit palettes…")
        .on_hover_text("Change these palettes or make your own")
        .clicked();
    if edit {
        ui.close_menu();
    }
    (changed, edit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_round_trip_and_reject_bad_lines() {
        let palette = Palette {
            name: "My = green".to_owned(),
            pens: BUILT_IN[3].1,
        };
        assert_eq!(Palette::parse(&palette.serialize()).unwrap(), palette);
        for bad in [
            "000000,111111,222222,333333,444444",
            "000000,111111,222222,333333,444444 ",
            "000000,111111,222222,333333 Four",
            "000000,111111,222222,333333,444444,555555 Six",
            "000000,111111,222222,333333,44444G Bad",
        ] {
            assert!(Palette::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn unknown_names_resolve_to_the_default_and_custom_names_stay_unique() {
        let custom = vec![Palette {
            name: "Mine".to_owned(),
            pens: [[1; 3]; 5],
        }];
        assert_eq!(resolve("Mine", &custom), [[1; 3]; 5]);
        assert_eq!(resolve("Amber", &custom), built_in("Amber").unwrap());
        assert_eq!(resolve("Gone", &custom), PENS);
        assert_eq!(unique_name("Mine", &custom), "Mine 2");
        assert_eq!(unique_name("Amber", &custom), "Amber 2");
        assert!(!name_free(" ", &custom, None));
        assert!(name_free("Mine", &custom, Some(0)));
    }
}
