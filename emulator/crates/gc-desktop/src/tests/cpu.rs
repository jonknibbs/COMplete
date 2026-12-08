//! Tools > CPU Profiler.

use super::*;

#[test]
fn cpu_profiler_runs_only_while_its_window_is_open() {
    let mut app = test_app(test_directory("cpu-profiler").join("controls.txt"));
    let ctx = egui::Context::default();
    app.run_one_frame();
    assert!(app.session.system.as_ref().unwrap().profiler().is_none());

    app.debugger.cpu.open = true;
    for _ in 0..30 {
        app.run_one_frame();
    }
    let profiler = app
        .session.system
        .as_ref()
        .unwrap()
        .profiler()
        .expect("profiling while open");
    assert!(profiler.total_cycles() > 0);
    assert!(!app.debugger.cpu.rows.is_empty());
    let (running, _, halted) = app.debugger.cpu.shares.unwrap();
    assert!((running + halted - 100.0).abs() < 1e-6);
    ui_frame(&ctx, &mut app, Vec::new());

    app.debugger.cpu.open = false;
    app.run_one_frame();
    assert!(app.session.system.as_ref().unwrap().profiler().is_none());
    assert!(app.debugger.cpu.rows.is_empty());
}
