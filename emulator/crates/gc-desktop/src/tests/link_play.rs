//! Tools > Link play.

use super::*;

#[test]
fn link_play_opens_from_tools_and_takes_over_the_link_cable() {
    let ctx = egui::Context::default();
    let directory = test_directory("link-play");
    let mut app = test_app(directory.join("settings"));
    app.modem.open = true;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_menu_item(&ctx, &mut app, &output, "Tools", "Link play…");
    assert!(app.link_play.open);
    assert!(!app.modem.open, "one device on the cable at a time");
    let output = ui_frame(&ctx, &mut app, vec![]);
    for text in ["Host", "Join", "Port", "Address"] {
        assert!(visible_text_position(&output, text).is_some(), "{text:?}");
    }
    click_menu_item(&ctx, &mut app, &output, "Tools", "Modem…");
    assert!(app.modem.open && !app.link_play.open);
    let _ = std::fs::remove_dir_all(directory);
}

/// The textures drawn: the console screens (and none of egui's font atlas).
fn screen_textures(output: &egui::FullOutput) -> std::collections::HashSet<egui::TextureId> {
    fn collect(shape: &egui::Shape, ids: &mut std::collections::HashSet<egui::TextureId>) {
        match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                ids.insert(mesh.texture_id);
            }
            egui::Shape::Rect(rect) if rect.fill_texture_id() != egui::TextureId::default() => {
                ids.insert(rect.fill_texture_id());
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, ids)),
            _ => {}
        }
    }
    let mut ids = std::collections::HashSet::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, &mut ids);
    }
    ids
}

#[test]
fn play_here_with_four_consoles_draws_four_screens() {
    let ctx = egui::Context::default();
    let directory = test_directory("link-play-four");
    let mut app = test_app(directory.join("settings"));
    let output = ui_frame(&ctx, &mut app, vec![]);
    let alone = screen_textures(&output).len();
    assert_eq!(alone, 1, "the first console's screen");
    click_menu_item(&ctx, &mut app, &output, "Tools", "Link play…");
    app.link_play.local_consoles = 4;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Play here");
    let _ = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.link_play.local_mut().map(|l| l.consoles()), Some(4));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert_eq!(screen_textures(&output).len(), alone + 3, "three more screens");
    assert!(visible_text_position(&output, "Four consoles linked on this computer").is_some());
    let _ = std::fs::remove_dir_all(directory);
}
