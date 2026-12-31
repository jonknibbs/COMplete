#!/usr/bin/env bash
# Quiet build + scenario check + smoke + workspace compile check (desktop and
# all test code). Prints nothing when everything passes. Before a commit, run
# tools/fullcheck.sh as well (unit tests and clippy).
#   tools/quickcheck.sh          run if sources changed since the last run
#   tools/quickcheck.sh --force  always run, including `slow = true` scenarios
#                                (fullcheck uses this); other runs skip them
#   tools/quickcheck.sh --hook   as --changed, but report failures on stderr with
#                                exit 2 (Claude Code Stop-hook convention)
#
# Only one run at a time: a second run waits for the first (up to $QUICKCHECK_WAIT
# seconds, default 150), then quietly skips. A run that is killed (hook timeout)
# stops its gc-cli child and does not count as checked. If gc-cli is in use by
# something else, the run is skipped and retried next time instead of reported as
# a build failure.
set -u
cd "$(dirname "$0")/.." || exit 1

mode=normal; force=0
case "${1:-}" in
  --hook) mode=hook ;;
  --force) force=1 ;;
esac

mkdir -p target
stamp=target/.quickcheck-stamp
start=target/.quickcheck-start
lock=target/.quickcheck-lock

# Windows builds name the binary gc-cli.exe; Linux and macOS, gc-cli.
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) exe=.exe ;; *) exe= ;; esac
gc_cli=./target/release/gc-cli$exe

# Exports GC_ROM_DIR and GC_COLOUR_PACKS; sets have_roms and paths_error.
. tools/paths.sh

# Prints or, for the hook, returns a failure report. Does not return.
fail() {
  if [ "$mode" = hook ]; then
    printf 'quickcheck: %s\n' "$1" >&2
    exit 2
  fi
  printf '%s\n' "$1"
  exit 1
}

changed() {
  [ "$force" = 1 ] || [ ! -f "$stamp" ] ||
    [ -n "$(find crates tests demo tools/paths.sh ${GC_COLOUR_PACKS:+"$GC_COLOUR_PACKS"} Cargo.toml -newer "$stamp" \( -name '*.rs' -o -name '*.toml' -o -name '*.tsv' -o -name '*.gcpack' -o -name '*.tgc' -o -name '*.bin' -o -name paths.sh \) -print -quit 2>/dev/null)" ]
}
changed || exit 0
# Nothing was checked, so the stamp stays as it is. The hook says so once a
# turn: when this is the retry after its own report (stop_hook_active), it lets
# the turn end, as only the user can correct the environment.
if [ -n "$paths_error" ]; then
  if [ "$mode" = hook ] && [ ! -t 0 ]; then
    IFS= read -r -t 2 hook_input
    printf '%s' "$hook_input" | grep -Eq '"stop_hook_active": *true' && exit 0
  fi
  fail "NOTHING CHECKED: $paths_error"
fi

# --- one run at a time -------------------------------------------------------
child=""
cleanup() {
  [ -n "$child" ] && kill "$child" 2>/dev/null
  [ "$(cat "$lock/pid" 2>/dev/null)" = "$$" ] && rm -rf "$lock"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

waited=0
until mkdir "$lock" 2>/dev/null; do
  owner=$(cat "$lock/pid" 2>/dev/null)
  if [ -n "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then
    # Stale: its owner was killed. Stop the gc-cli/cargo it left running.
    orphan=$(cat "$lock/child" 2>/dev/null)
    [ -n "$orphan" ] && kill "$orphan" 2>/dev/null && sleep 1
    rm -rf "$lock"
    continue
  fi
  if [ "$waited" -ge "${QUICKCHECK_WAIT:-150}" ]; then
    # A forced run (fullcheck) must not pass without checking anything.
    [ "$force" = 1 ] && { echo "SKIPPED: another quickcheck is still running; nothing checked"; exit 3; }
    exit 0                    # still busy; the next run will check
  fi
  sleep 2; waited=$((waited + 2))
done
echo $$ > "$lock/pid"
changed || exit 0             # the run we waited for may have covered it

# Edits made during the run are newer than this and trigger the next run; the
# stamp only takes this time once the run completes.
touch "$start"

# Runs a command in the background so a killed run can stop it; its output is
# left in $out.
out=target/.quickcheck-out
run() {
  "$@" > "$out" 2>&1 &
  child=$!
  echo "$child" > "$lock/child"
  wait "$child"; local status=$?
  child=""
  rm -f "$lock/child"
  return $status
}

report=""
run cargo build --release -q -p gc-cli; status=$?
build=$(cat "$out")
if [ $status -ne 0 ]; then
  if printf '%s\n' "$build" | grep -q 'failed to remove file.*gc-cli'; then
    [ "$force" = 1 ] && { echo "SKIPPED: gc-cli in use; nothing checked"; exit 3; }
    exit 0                    # binary in use (a gc-cli still running); retry next time
  fi
  report="BUILD FAILED:
$(printf '%s\n' "$build" | grep -E '^(error|  -->)' | head -20)"
else
  # Scenarios marked `slow = true` run only in forced runs (fullcheck).
  slow=--skip-slow; [ "$force" = 1 ] && slow=
  run "$gc_cli" check $slow; status=$?; check=$(cat "$out")
  fails=$(printf '%s\n' "$check" | grep -E '^(FAIL|ERR )')
  [ -n "$fails" ] && report="CHECK FAILURES (PNGs in target/check/):
$fails"
  # It stopped without naming a scenario: an error of its own, or a panic.
  if [ $status -ne 0 ] && [ -z "$fails" ]; then
    report="CHECK DID NOT FINISH (exit code $status):
$(printf '%s\n' "$check" | tail -5)"
  fi
  # With a ROM folder here, skipping what needs it is a failure, not a pass.
  if [ "$have_roms" = 1 ] && printf '%s\n' "$check" | grep -q 'no ROM folder'; then
    report="${report:+$report
}CHECK SKIPPED THE ROM SCENARIOS, though GC_ROM_DIR is $GC_ROM_DIR"
  fi
  run "$gc_cli" smoke; smoke=$(cat "$out")
  smoke_ok=', 0 changed vs baseline'
  [ "$have_roms" = 0 ] && smoke_ok="$smoke_ok|^smoke skipped"
  if ! printf '%s\n' "$smoke" | grep -qE "$smoke_ok"; then
    report="${report:+$report
}SMOKE CHANGES (inspect with: gc-cli smoke --sheet x.png):
$(printf '%s\n' "$smoke" | head -25)"
  fi
fi
# The desktop and every crate's test code must still compile. `check` writes no
# executable, so an open desktop window cannot make it fail.
run cargo check -q --workspace --all-targets; status=$?
if [ $status -ne 0 ]; then
  report="${report:+$report
}WORKSPACE CHECK FAILED:
$(grep -E '^(error|[[:space:]]*-->)' "$out" | head -20)"
fi
mv -f "$start" "$stamp"       # keeps the start time

[ -z "$report" ] && exit 0
fail "$report"
