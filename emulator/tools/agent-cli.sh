#!/usr/bin/env bash
# Runs gc-cli from a private copy of the release binary, for subagents and any
# other long-running caller.
#
#   tools/agent-cli.sh <gc-cli args...>
#
# Windows will not let cargo replace target/release/gc-cli(.exe) while it runs, so
# a `run` or `smoke` started straight from that path makes concurrent builds
# (quickcheck, the main session) fail or skip. Running a copy keeps the release
# binary free. The copy has the same bytes, so fixture caches (keyed on the
# exe's CRC) are shared.
#
# Builds first if sources are newer than the binary. If that build fails because
# another gc-cli holds the exe, the existing binary is used with a warning.
# Arguments are passed unchanged and resolve against the caller's directory.
set -u
root="$(cd "$(dirname "$0")/.." && pwd)" || exit 1
# Windows builds name the binary gc-cli.exe; Linux and macOS, gc-cli.
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) exe=.exe ;; *) exe= ;; esac
bin="$root/target/release/gc-cli$exe"
snaps="$root/target/agent-bin"
# Finds the ROM and colour pack folders; gc-cli reports a wrong GC_ROM_DIR.
. "$root/tools/paths.sh"

stale() {
  [ ! -f "$bin" ] ||
    [ -n "$(find "$root/crates" "$root/Cargo.toml" -newer "$bin" \( -name '*.rs' -o -name '*.toml' \) -print -quit 2>/dev/null)" ]
}

if stale; then
  if ! out=$(cd "$root" && cargo build --release -q -p gc-cli 2>&1); then
    if [ -f "$bin" ] && printf '%s\n' "$out" | grep -q 'failed to remove file.*gc-cli'; then
      echo "agent-cli: gc-cli busy, using the existing (older) build" >&2
    else
      printf '%s\n' "$out" | grep -E '^(error|  -->)' | head -20 >&2
      echo "agent-cli: build failed" >&2
      exit 1
    fi
  fi
fi

mkdir -p "$snaps"
# Remove copies left by killed runs (copies still running cannot be deleted).
find "$snaps" -name 'gc-cli-*' -mmin +60 -delete 2>/dev/null
snap="$snaps/gc-cli-$$-$RANDOM$exe"
cp "$bin" "$snap" || exit 1
trap 'rm -f "$snap"' EXIT
"$snap" "$@"
