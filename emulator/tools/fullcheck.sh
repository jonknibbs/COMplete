#!/usr/bin/env bash
# Pre-commit check: everything quickcheck does, plus the unit and ROM tests and
# clippy with warnings as errors. Prints one line per stage and the failures;
# exits non-zero if anything failed. About 2-3 minutes; most of it is the ROM
# tests and smoke.
#   tools/fullcheck.sh
# ROM tests skip themselves when ../Roms is absent.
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
      tests) grep -E '^(test .* FAILED|---- |thread .* panicked|error)' "$out" | head -40 ;;
      *)     grep -E '^(error|warning|[[:space:]]*-->)' "$out" | head -40 ;;
    esac
  fi
}

stage quickcheck bash tools/quickcheck.sh --force
stage tests  cargo test --workspace --release -q
stage clippy cargo clippy --workspace --all-targets -q -- -D warnings

exit $failed
