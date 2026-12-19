//! The update check's question and offer windows, and the welcome guide's
//! tickbox. Nothing here starts a check: tests never use the network.

use super::*;

use crate::version::Version;

fn newer_version() -> Version {
    let current = Version::current();
    Version {
        major: current.major + 1,
        ..current
    }
}

#[test]
fn asks_once_whether_to_check_but_not_over_the_welcome_guide() {
    let directory = test_directory("update-question");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.updates.check = None;
    let ctx = egui::Context::default();

    app.open_welcome();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Check for updates?").is_none());

    // Skipping the guide leaves the question for later.
    click_text(&ctx, &mut app, &output, "Skip");
    assert_eq!(app.settings.updates.check, None);
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Check for updates?").is_some());
    click_text(&ctx, &mut app, &output, "Don't check");
    assert_eq!(app.settings.updates.check, Some(false));
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Check for updates?").is_none());
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn the_welcome_guide_answers_with_its_last_step_tickbox() {
    let directory = test_directory("update-welcome");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.updates.check = None;
    app.open_welcome();
    assert!(app.welcome.check_for_updates, "ticked for a new player");
    app.welcome.step = crate::welcome::Step::Controls;
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    assert!(visible_text_position(&output, "Check for updates once a day").is_some());
    click_text(&ctx, &mut app, &output, "Start playing");
    assert_eq!(app.settings.updates.check, Some(true));

    // Opened again from Help, it shows the answer given, and can change it.
    app.open_welcome();
    app.welcome.step = crate::welcome::Step::Controls;
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Check for updates once a day");
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Start playing");
    assert_eq!(app.settings.updates.check, Some(false));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_newer_version_is_offered_until_skipped_or_put_off() {
    let directory = test_directory("update-offer");
    let mut app = test_app(directory.join("controls.txt"));
    let ctx = egui::Context::default();
    let newer = newer_version();

    app.update_check.set_offer(newer);
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    let text = format!(
        "{} {newer} is available. You have {}.",
        about::APP_NAME,
        about::VERSION
    );
    assert!(visible_text_position(&output, &text).is_some(), "{text:?}");
    click_text(&ctx, &mut app, &output, "Later");
    assert_eq!(app.update_check.offer(), None);
    assert_eq!(app.settings.updates.skipped, None);

    app.update_check.set_offer(newer);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Skip this version");
    assert_eq!(app.update_check.offer(), None);
    assert_eq!(app.settings.updates.skipped, Some(newer));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn leaving_the_welcome_guide_another_way_leaves_the_question_open() {
    let directory = test_directory("update-welcome-other");
    let mut app = test_app(directory.join("controls.txt"));
    app.settings.updates.check = None;
    app.open_welcome();
    app.welcome.step = crate::welcome::Step::Controls;
    let ctx = egui::Context::default();
    ui_frame(&ctx, &mut app, vec![]);
    let output = ui_frame(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, &output, "Change controls…");
    assert!(!app.welcome.open);
    assert_eq!(
        app.settings.updates.check, None,
        "the tickbox was not the answer"
    );
    let _ = fs::remove_dir_all(directory);
}
