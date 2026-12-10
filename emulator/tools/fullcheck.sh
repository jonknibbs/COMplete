#!/usr/bin/env bash
# Pre-commit check: everything quickcheck does, plus the unit and ROM tests and
# clippy with warnings as errors. Prints one line per stage and the failures;
# exits non-zero if anything failed. It also fails a source file over 1,000
# lines (not counting its tests). About 1-2 minutes; most of it is smoke,
# the ROM tests and clippy. Tests run under cargo-nextest when installed.
#   tools/fullcheck.sh
# ROM tests skip themselves when ../Roms is absent; when it is present a
# skipped ROM test fails (GC_REQUIRE_ROMS), so a missing dump is noticed.
# `check --fixtures` runs only when a crate it uses or a fixture changed
# since its last pass (a cold run takes minutes).
set -u
cd "$(dirname "$0")/.." || exit 1
mkdir -p target
out=target/.fullcheck-out
failed=0

stage() {
  local name=$1; shift
  if "$@" > "$out" 2>&1; then
    echo "ok    $name"
  else
    echo "FAIL  $name"
    failed=1
    case $name in
      quickcheck) head -40 "$out" ;;   # already a compact report
      sizes) head -40 "$out" ;;
      fixtures) grep -E '^(FAIL|ERR|[Ee]rror)' "$out" | head -40 ;;
      tests) grep -E '^(test .* FAILED|---- |thread .* panicked|error)|^ *(FAIL|SIGSEGV|SIGABRT|TIMEOUT) \[' "$out" | head -40 ;;
      *)     grep -E '^(error|warning|[[:space:]]*-->)' "$out" | head -40 ;;
    esac
    return 1
  fi
}

# The colour packs are another repository (tests/scenarios/README.md); without
# it the *-colour scenarios and the shipped-pack test skip themselves.
if [ -n "${GC_COLOUR_PACKS:-}" ]; then packs_dir="$GC_COLOUR_PACKS"
elif [ -d ../../COMplete-colour-packs/packs ]; then packs_dir=../../COMplete-colour-packs/packs
else packs_dir="../../Game.com colour packs/packs"; fi
if [ ! -d "$packs_dir" ]; then
  echo "note  no colour packs folder: the *-colour scenarios and shipped-pack test are skipped"
fi
# With no ROM folder configured only the open-BIOS demo scenario runs, smoke
# is skipped and the ROM tests skip themselves.
if [ -z "${GC_ROM_DIR:-}" ] && [ ! -d ../Roms ]; then
  echo "note  no ROM folder (../Roms or GC_ROM_DIR): only the open-BIOS scenarios run; smoke and ROM tests skip"
  have_roms=0
else
  # A ROM test that skips now fails; GC_REQUIRE_ROMS=0 turns that off.
  export GC_REQUIRE_ROMS="${GC_REQUIRE_ROMS:-1}"
  have_roms=1
fi
# CLAUDE.md keeps source files under ~1,000 lines. Lines from the first
# `#[cfg(test)]` module on, and test files and folders, do not count (a
# `#[cfg(test)]` on a single function does not end the count).
oversized_files() {
  find crates fuzz -name '*.rs' -not -path '*/tests/*' -not -name tests.rs \
    -not -path '*/target/*' -print0 |
    xargs -0 awk 'FNR == 1 { if (n > 1000) print f ": " n " lines"; n = 0; t = 0; prev = ""; f = FILENAME }
      prev ~ /^#\[cfg\(test\)\]/ && /^(pub(\([a-z]+\))? )?mod / { t = 1; n-- }
      !t { n++ }
      { prev = $0 }
      END { if (n > 1000) print f ": " n " lines" }' |
    grep . && { echo "split these files (over 1,000 lines before their tests)"; return 1; }
  return 0
}
stage sizes oversized_files
quickcheck_ok=0
stage quickcheck bash tools/quickcheck.sh --force && quickcheck_ok=1
# nextest runs every test from every binary in one shared pool, so the stage
# takes about as long as the slowest test instead of the sum of all binaries.
# The workspace has no doctests (nextest does not run them); add a
# `cargo test --doc` stage if any appear.
if cargo nextest --version > /dev/null 2>&1; then
  stage tests cargo nextest run --workspace --release --cargo-quiet --no-fail-fast \
    --status-level fail --final-status-level fail
else
  echo "note  cargo-nextest not installed; using cargo test (slower: cargo install --locked cargo-nextest)"
  stage tests cargo test --workspace --release -q
fi
# Fixtures no scenario uses are checked only here. The fixture cache is keyed
# on the gc-cli build, so this rebuilds every fixture: skip it when nothing it
# depends on changed since it last passed.
fixtures_stamp=target/.fixtures-stamp
# It needs the gc-cli that quickcheck just built, so it runs only after that passed.
if [ "$have_roms" = 1 ] && [ "$quickcheck_ok" = 1 ] && { [ ! -f "$fixtures_stamp" ] ||
  [ -n "$(find crates tests/fixtures -newer "$fixtures_stamp" \( -name '*.rs' -o -name '*.toml' \) -not -path 'crates/gc-desktop/*' -print -quit)" ]; }; then
  touch target/.fixtures-start
  if stage fixtures ./target/release/gc-cli check --fixtures; then
    mv -f target/.fixtures-start "$fixtures_stamp"
  fi
fi
stage clippy cargo clippy --workspace --all-targets -q -- -D warnings
# The fuzz crate is its own workspace; lint it so it keeps compiling.
stage fuzz cargo clippy --manifest-path fuzz/Cargo.toml -q -- -D warnings

exit $failed
