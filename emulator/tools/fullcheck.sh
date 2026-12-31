#!/usr/bin/env bash
# Pre-commit check: everything quickcheck does, plus the unit and ROM tests and
# clippy with warnings as errors. Prints one line per stage and the failures;
# exits non-zero if anything failed. It also fails a source file over 1,000
# lines (not counting its tests). About 1-2 minutes, or 3 after a change to the
# emulation, which rebuilds the fixtures. Those take that long because the
# longest is one chain on one thread, so they run beside the other stages.
# Tests run under cargo-nextest when installed.
#   tools/fullcheck.sh
# ROM tests skip themselves when ../Roms is absent; when it is present a
# skipped ROM test fails (GC_REQUIRE_ROMS), so a missing dump is noticed.
# `check --fixtures` runs only when a crate it uses or a fixture changed
# since its last pass (a cold run takes minutes).
set -u
cd "$(dirname "$0")/.." || exit 1
mkdir -p target
failed=0
child=""   # the program the current stage runs, so an interrupted run can stop it

stage() {
  local name=$1; shift
  local out=target/.fullcheck-out-$name
  "$@" > "$out" 2>&1 &
  child=$!
  if wait "$child"; then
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

# Exports GC_ROM_DIR and GC_COLOUR_PACKS; sets have_roms and have_packs.
. tools/paths.sh
if [ -n "$paths_error" ]; then
  echo "FAIL  paths (nothing checked)"
  echo "$paths_error"
  exit 1
fi
# Without the colour packs repository (tests/scenarios/README.md) the
# *-colour scenarios and the shipped-pack test skip themselves.
if [ "$have_packs" = 0 ]; then
  echo "note  no colour packs folder: the *-colour scenarios and shipped-pack test are skipped"
fi
# With no ROM folder configured only the open-BIOS demo scenario runs, smoke
# is skipped and the ROM tests skip themselves.
if [ "$have_roms" = 0 ]; then
  echo "note  no ROM folder (../Roms or GC_ROM_DIR): only the open-BIOS scenarios run; smoke and ROM tests skip"
else
  # A ROM test that skips now fails; GC_REQUIRE_ROMS=0 turns that off.
  export GC_REQUIRE_ROMS="${GC_REQUIRE_ROMS:-1}"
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

# --- stages that run beside the others ---------------------------------------
# A `beside` stage prints to a file, which `finish` shows, so lines from two
# stages never mix. Whatever is still running stops with this script.
beside_pids=""
gc_cli_copy=""
interrupted=0
cleanup() {
  [ $interrupted = 1 ] && [ -n "$child" ] && kill "$child" 2>/dev/null
  [ -n "$beside_pids" ] && kill $beside_pids 2>/dev/null
  if [ -n "$gc_cli_copy" ]; then
    # Windows keeps a program's file locked for a moment after it stops.
    rm -f "$gc_cli_copy" 2>/dev/null || { sleep 1; rm -f "$gc_cli_copy" 2>/dev/null; }
  fi
}
trap cleanup EXIT
trap 'interrupted=1; exit 130' INT TERM HUP
beside() { # NAME FUNCTION
  (
    trap - EXIT
    trap 'kill "$child" 2>/dev/null; exit 130' TERM
    "$2"
  ) > "target/.fullcheck-beside-$1" 2>&1 &
  beside_pid=$!
  beside_pids="$beside_pids $beside_pid "
}
finish() { # NAME PID
  wait "$2"; local status=$?
  beside_pids=${beside_pids/ $2 /}
  cat "target/.fullcheck-beside-$1"
  [ $status = 0 ] || failed=1
  return $status
}

# Every fixture, including those no scenario uses, when something they depend
# on changed since they last passed. quickcheck's scenarios use many of them
# too: gc-cli locks each fixture while it builds, so neither run repeats the
# other's work. A private copy of gc-cli leaves the real one free to be rebuilt.
# Half the threads: the longest chain needs only one.
fixtures_stamp=target/.fixtures-stamp
fixtures_pid=""
run_fixtures() {
  stage fixtures "$gc_cli_copy" check --fixtures --jobs "$fixture_jobs"
}
# Fails, starting nothing, when gc-cli cannot be built.
start_fixtures() {
  touch target/.fixtures-start
  cargo build --release -q -p gc-cli > /dev/null 2>&1 || return 1
  local exe=
  case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) exe=.exe ;; esac
  # Copies a killed run left behind (one still running cannot be deleted).
  find target -maxdepth 1 -name '.fullcheck-gc-cli-*' -mmin +60 -delete 2>/dev/null
  gc_cli_copy=target/.fullcheck-gc-cli-$$$exe
  cp "target/release/gc-cli$exe" "$gc_cli_copy" || return 1
  fixture_jobs=$(( ($(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4) + 1) / 2 ))
  beside fixtures run_fixtures
  fixtures_pid=$beside_pid
}
fixtures_due=0
if [ "$have_roms" = 1 ] && { [ ! -f "$fixtures_stamp" ] ||
  [ -n "$(find crates tests/fixtures Cargo.toml Cargo.lock -newer "$fixtures_stamp" \( -name '*.rs' -o -name '*.toml' -o -name Cargo.lock \) -not -path 'crates/gc-desktop/*' -print -quit)" ]; }; then
  fixtures_due=1
  start_fixtures
fi

stage quickcheck bash tools/quickcheck.sh --force
# The build can fail for a moment, as when another run is using gc-cli. Try once
# more now that quickcheck has built it; a due stage never goes missing quietly.
if [ "$fixtures_due" = 1 ] && [ -z "$fixtures_pid" ] && ! start_fixtures; then
  echo "FAIL  fixtures (not run: gc-cli could not be built)"
  failed=1
fi

# clippy builds in target/debug and the fuzz crate in its own folder, so they
# do not wait for the tests' build in target/release.
run_lints() {
  local ok=0
  stage clippy cargo clippy --workspace --all-targets -q -- -D warnings || ok=1
  # The fuzz crate is its own workspace; lint it so it keeps compiling.
  stage fuzz cargo clippy --manifest-path fuzz/Cargo.toml -q -- -D warnings || ok=1
  return $ok
}
beside lints run_lints
lints_pid=$beside_pid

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
finish lints "$lints_pid"
if [ -n "$fixtures_pid" ] && finish fixtures "$fixtures_pid"; then
  mv -f target/.fixtures-start "$fixtures_stamp"
fi

exit $failed
