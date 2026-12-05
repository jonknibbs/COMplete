//! Tools > CPU Profiler.

use super::*;

#[test]
fn cpu_profiler_runs_only_while_its_window_is_open() {
    let mut app = test_app(test_directory("cpu-profiler").join("controls.txt"));
    let ctx = egui::Context::default();
    app.run_one_frame();
    assert!(app.system.as_ref().unwrap().profiler().is_none());

    app.cpu.open = true;
    for _ in 0..30 {
        app.run_one_frame();
    }
    let profiler = app
        .system
        .as_ref()
        .unwrap()
        .profiler()
        .expect("profiling while open");
    assert!(profiler.total_cycles() > 0);
    assert!(!app.cpu.rows.is_empty());
    let (running, _, halted) = app.cpu.shares.unwrap();
    assert!((running + halted - 100.0).abs() < 1e-6);
    ui_frame(&ctx, &mut app, Vec::new());

    app.cpu.open = false;
    app.run_one_frame();
    assert!(app.system.as_ref().unwrap().profiler().is_none());
    assert!(app.cpu.rows.is_empty());
}
