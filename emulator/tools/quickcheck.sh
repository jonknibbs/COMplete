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

# The colour packs live in their own repository (see tests/scenarios/README.md).
# Looked up the way fullcheck.sh and the scenarios do: $GC_COLOUR_PACKS, then
# the published name, then the older local name.
if [ -n "${GC_COLOUR_PACKS:-}" ]; then packs="$GC_COLOUR_PACKS"
elif [ -d ../../COMplete-colour-packs/packs ]; then packs=../../COMplete-colour-packs/packs
else packs="../../Game.com colour packs/packs"; fi

changed() {
  [ "$force" = 1 ] || [ ! -f "$stamp" ] ||
    [ -n "$(find crates tests demo "$packs" Cargo.toml -newer "$stamp" \( -name '*.rs' -o -name '*.toml' -o -name '*.tsv' -o -name '*.gcpack' -o -name '*.tgc' -o -name '*.bin' \) -print -quit 2>/dev/null)" ]
}
changed || exit 0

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
  run "$gc_cli" check $slow; check=$(cat "$out")
  fails=$(printf '%s\n' "$check" | grep -E '^(FAIL|ERR )')
  [ -n "$fails" ] && report="CHECK FAILURES (PNGs in target/check/):
$fails"
  run "$gc_cli" smoke; smoke=$(cat "$out")
  if ! printf '%s\n' "$smoke" | grep -qE ', 0 changed vs baseline|^smoke skipped'; then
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
if [ "$mode" = hook ]; then
  printf 'quickcheck: %s\n' "$report" >&2
  exit 2
fi
printf '%s\n' "$report"
exit 1
