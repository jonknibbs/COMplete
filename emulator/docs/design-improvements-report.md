# Design improvements report

## Executive summary

The application has a solid foundation: a dependency-free core is reused by
both frontends, hardware responsibilities are divided into domain modules, and
the desktop already extracts controls, settings, audio, graphics diagnostics,
and state previews. The best improvements are incremental rather than a
rewrite:

1. Reduce the desktop app's central module/state concentration.
2. Make optional ROM-backed validation visibly distinct from ordinary passing
   tests.
3. Keep the system coordination layer, CLI, and project status documentation
   easier to evolve independently.
4. Validate the information architecture of the feature-rich desktop UI with a
   hands-on usability pass before making visual redesigns.

This is a source and documentation review, not a security audit or a rendered
UI usability test.

## Prioritized recommendations

### 1. Split desktop responsibilities by feature boundary

**Priority: High · Effort: Medium**

[`gc-desktop/src/main.rs`](../crates/gc-desktop/src/main.rs) is roughly 5,900
lines. It owns the `DesktopApp`
state, application lifecycle, startup/cartridge/state workflows, and many
large UI surfaces, including debugger and memory inspection. The state object
also contains numerous feature-specific fields. This makes changes to one
workflow harder to isolate and increases the risk that a UI change alters
unrelated app behavior.

**Recommended approach**

- Preserve the existing `DesktopApp` as a thin shell for lifecycle and
  cross-feature coordination.
- Extract the memory visualizer's state and rendering/interaction methods into
  a feature module, following the existing `graphics_viewer.rs` pattern.
- Then extract other cohesive, independently testable workflows where it
  reduces coupling; do not split the file at arbitrary line boundaries.
- Pass the smallest useful state/context to each feature view rather than
  giving every view ownership of the entire application.
- Keep user-visible behavior stable and add/retain focused behavior tests at
  each extraction step.

The existing [`controls.rs`](../crates/gc-desktop/src/controls.rs),
[`settings.rs`](../crates/gc-desktop/src/settings.rs),
[`graphics_viewer.rs`](../crates/gc-desktop/src/graphics_viewer.rs),
[`memory_heatmap.rs`](../crates/gc-desktop/src/memory_heatmap.rs), and
[`state_preview.rs`](../crates/gc-desktop/src/state_preview.rs) demonstrate
that this direction fits the current codebase.

### 2. Make ROM-dependent test coverage explicit

**Priority: High · Effort: Small to medium**

The ROM-backed test helper in
[`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs) returns
normally when it cannot find the ROM directory or known BIOS images. That is
convenient for developers without local assets, but the test framework counts
those cases as passing tests. A green run therefore does not, by itself, prove
the BIOS boot and cartridge paths were exercised.

**Recommended approach**

- Keep ordinary tests runnable without proprietary ROM images.
- Add an explicit mode or feature for runs that require the known local images;
  in that mode, missing images should fail clearly.
- Report the number of skipped asset-dependent cases in the test output, or
  move them into an explicitly opt-in test target.
- Add or expand deterministic tests using small generated fixtures for
  behaviors that do not require copyrighted images.
- In CI, run the always-available test suite on every change and run the
  asset-backed suite only in a controlled environment that has permission to
  use those assets.

This avoids making ROM images part of the repository while improving the
meaning of a passing test result.

### 3. Keep hardware execution separate from host and presentation policy

**Priority: Medium · Effort: Medium**

[`System`](../crates/gc-core/src/system.rs) is the useful coordination
boundary for stepping the machine, but it
also carries host-controlled options and presentation/game-specific behavior:
overclock and DMA settings, graphics tracing, cheats, BIOS auto-power-off
handling, display ownership, and patch display holds. These are documented as
host-only or presentation concerns in several places, yet they coexist with
CPU/bus scheduling in the same type.

**Recommended approach**

- Do not change the execution model merely to create more types.
- As features grow, group host preferences and presentation diagnostics behind
  narrow configuration/diagnostic APIs, keeping machine timing and save-state
  semantics explicit.
- Keep transformations that only affect display output outside the raw
  framebuffer/emulation path where practical.
- Add tests that prove host display settings do not mutate emulated state and
  that disabling diagnostics preserves execution results.

The core's lack of external dependencies and shared use by both frontends are
important strengths; preserve those properties.

### 4. Divide CLI implementation into command-focused modules

**Priority: Medium · Effort: Small to medium**

[`gc-cli/src/main.rs`](../crates/gc-cli/src/main.rs) combines command
definitions, argument parsers, machine
startup, run/dump/trace flows, audio profiling, and output formatting. This is
smaller than the desktop module but has the same change-isolation risk as the
number of commands continues to grow.

**Recommended approach**

- Keep the Clap command model and `main` dispatch at the entry point.
- Move command execution into focused modules (for example `run`, `trace`,
  `dump`, and `audio_profile`) and consolidate shared machine startup/input
  setup where the current behavior is genuinely common.
- Keep CLI-specific parsing and output formatting at the frontend boundary;
  do not move them into `gc-core`.
- Preserve argument compatibility with existing README examples and add
  command-level tests around parsing and error paths.

### 5. Maintain one current project-status source of truth

**Priority: Medium · Effort: Small**

The `HANDOFF.md` snapshot (since removed) was stale in concrete ways: it says
save states are version 5 and reports 20 core unit tests, while the current
save-state code in [`savestate.rs`](../crates/gc-core/src/savestate.rs)
declares version 6 and the current workspace run includes substantially more
tests. [`README.md`](../README.md) and [`PLAN.md`](../PLAN.md) also repeat some
status information, creating a
continuing synchronization burden.

**Recommended approach**

- Mark handoff notes as dated snapshots or replace them with links to the
  canonical current status.
- Keep `PLAN.md` focused on remaining work instead of duplicating completed
  feature descriptions.
- Treat the code and tests as authoritative for versions and coverage counts;
  update README/handoff claims when behavior changes.
- Add a short index in `docs/` pointing readers to hardware, compatibility,
  user workflow, and cartridge research documents.

### 6. Validate the desktop's information architecture with real users

**Priority: Medium · Effort: Small**

The desktop includes both straightforward play controls and advanced tools
(register/disassembly debugging, memory search/editing, DMA diagnostics,
patches, cheats, and state inspection). The [`README.md`](../README.md)'s feature surface confirms
the app serves both casual play and emulator research. Source review alone
cannot establish whether this is visually clear or overwhelming.

**Recommended approach**

- Run a short usability pass for two tasks: “load BIOS/cartridge and play” and
  “inspect a memory/graphics issue.”
- Check whether first-run setup, cartridge launch, pause/step, and state save
  are discoverable without reading the full README.
- Consider progressive disclosure for specialist debugger panels if users
  struggle to find the basic play path; keep advanced tools available without
  making the default view more crowded.
- Capture a screenshot or brief design note as the evidence for any visual
  redesign, rather than inferring layout defects from source structure.

This is a validation opportunity, not a finding that the current visual
interface is defective.

## Suggested order of work

1. Clarify the handoff/status documentation and ROM-test reporting.
2. Extract the memory visualizer and its state from `DesktopApp`, preserving
   existing behavior with focused tests.
3. Split CLI command execution along actual domain boundaries as changes are
   made there.
4. Revisit `System` boundaries only when a concrete feature or test becomes
   simpler through separation.
5. Use usability evidence to decide whether the desktop needs a visual or
   navigation redesign.

## Strengths to preserve

- `gc-core` has no third-party dependencies and is shared by both frontends.
- Hardware and support areas already have recognizable modules.
- ROM assets are kept outside the workspace's tracked source inputs.
- Save states are versioned and validate machine identity.
- The documentation records known compatibility gaps and hardware-measured
  assumptions instead of claiming complete hardware accuracy.
- The test suite combines focused unit tests, frontend behavior tests, and
  optional real-ROM integration coverage.

## Evidence and validation

The recommendations are based on the current source layout, especially
[`gc-desktop/src/main.rs`](../crates/gc-desktop/src/main.rs),
[`gc-cli/src/main.rs`](../crates/gc-cli/src/main.rs),
[`gc-core/src/system.rs`](../crates/gc-core/src/system.rs), and
[`gc-core/tests/rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs), plus the
workspace documentation. The command
`cargo test --workspace --all-targets` passed with 207 tests passed and 1
ignored (the ignored audio-device test). No visual review of a running desktop
window was performed.
