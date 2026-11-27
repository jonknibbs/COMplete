#!/usr/bin/env bash
# Quiet build + scenario check + smoke. Prints nothing when everything passes.
#   tools/quickcheck.sh          run if sources changed since the last run
#   tools/quickcheck.sh --force  always run
#   tools/quickcheck.sh --hook   as --changed, but report failures on stderr with
#                                exit 2 (Claude Code Stop-hook convention)
set -u
cd "$(dirname "$0")/.." || exit 1

mode=normal; force=0
case "${1:-}" in
  --hook) mode=hook ;;
  --force) force=1 ;;
esac

stamp=target/.quickcheck-stamp
if [ "$force" = 0 ] && [ -f "$stamp" ] &&
   [ -z "$(find crates tests Cargo.toml -newer "$stamp" \( -name '*.rs' -o -name '*.toml' -o -name '*.tsv' \) -print -quit 2>/dev/null)" ]; then
  exit 0
fi
mkdir -p target && touch "$stamp"   # stamp first so edits made during the run trigger the next one

report=""
build=$(cargo build --release -q -p gc-cli 2>&1)
if [ $? -ne 0 ]; then
  report="BUILD FAILED:
$(printf '%s\n' "$build" | grep -E '^(error|  -->)' | head -20)"
else
  check=$(./target/release/gc-cli.exe check 2>&1)
  fails=$(printf '%s\n' "$check" | grep -E '^(FAIL|ERR )')
  [ -n "$fails" ] && report="CHECK FAILURES (PNGs in target/check/):
$fails"
  smoke=$(./target/release/gc-cli.exe smoke 2>&1)
  if ! printf '%s\n' "$smoke" | grep -q ', 0 changed vs baseline'; then
    report="${report:+$report
}SMOKE CHANGES (inspect with: gc-cli smoke --sheet x.png):
$(printf '%s\n' "$smoke" | head -25)"
  fi
fi

[ -z "$report" ] && exit 0
if [ "$mode" = hook ]; then
  printf 'quickcheck: %s\n' "$report" >&2
  exit 2
fi
printf '%s\n' "$report"
exit 1
