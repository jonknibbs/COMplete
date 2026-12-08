#!/usr/bin/env bash
# Packages the desktop app for Windows (PLAN item 35) as a portable zip:
#   target/package/COMplete-<version>-windows-x64.zip
# It builds the app (the dist profile: release without debug info), stages
# it with README.txt, the licences and portable.txt, then starts the staged
# app once with --exit-after-start: that checks it runs and reports the
# cold-start time from its log. The start check opens the window for a moment.
#   tools/package.sh                 everything
#   tools/package.sh --no-start-check
set -eu
cd "$(dirname "$0")/.." || exit 1

start_check=1
[ "${1:-}" = "--no-start-check" ] && start_check=0

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="COMplete-$version"
out=target/package
stage="$out/$name"

# A packaged exe must not carry the build machine's paths: `--cfg gc_dist`
# drops the development fallbacks to this checkout's folders, and the remaps
# turn the source paths in panic messages into relative ones. The encoded form
# (0x1f between flags) keeps paths with spaces whole.
native_path() { if command -v cygpath >/dev/null; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
cargo_home=$(native_path "${CARGO_HOME:-$HOME/.cargo}")
workspace=$(native_path "$PWD")
sep=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--cfg${sep}gc_dist${sep}--remap-path-prefix=${cargo_home}=cargo${sep}--remap-path-prefix=${workspace}=."

echo "building gc-desktop $version (dist profile)"
cargo build --profile dist -q -p gc-desktop
# windows-gnu import libraries name their symbols after the build folder
# (`_head_C__Users_..._target_dist_build_...`), which the remaps cannot reach.
# Function names stay, for crash backtraces.
if command -v strip >/dev/null; then
  strip --wildcard --strip-symbol='*_target_dist_build_*' target/dist/gc-desktop.exe
else
  echo "note: no strip (binutils) on PATH; build-folder symbols were not removed"
fi
# A home-folder path (C:\Users\<name>\, /home/<name>/, or the mangled
# _Users_<name>_ of a symbol) means a build-machine path got through. The
# user name alone could also be an unrelated string, so only path forms count.
user=${USERNAME:-${USER:-}}
home_path="(Users|home)[^[:alnum:]]+${user}[^[:alnum:]]"
if [ -n "$user" ] && grep -q -a -E "$home_path" target/dist/gc-desktop.exe; then
  echo "error: the packaged exe contains a path under the home folder of \"$user\""
  grep -a -o -E -m3 ".{0,40}$home_path.{0,40}" target/dist/gc-desktop.exe | head -n 3
  exit 1
fi

rm -rf "$stage"
mkdir -p "$stage/licences"
cp target/dist/gc-desktop.exe "$stage/COMplete.exe"
cp tools/package/README.txt "$stage/"
cp crates/gc-desktop/assets/licences/* "$stage/licences/"
cp ../LICENSE "$stage/licences/COMplete-MIT.txt"
cp ../THIRD-PARTY-NOTICES.md "$stage/licences/THIRD-PARTY-NOTICES.md"

# Portable: settings stay in a folder beside the exe.
cp tools/package/portable.txt "$stage/"

if [ "$start_check" = 1 ]; then
  # The app shows no dialogs in this mode; the timeout covers a hang.
  timeout 60 "$stage/COMplete.exe" --exit-after-start || {
    echo "the packaged app failed to start; log:"; cat "$stage/settings/logs/gc-desktop.log" 2>/dev/null
    exit 1
  }
  log="$stage/settings/logs/gc-desktop.log"
  if ! grep -m1 "First frame" "$log"; then
    echo "the packaged app did not report its first frame; log:"; cat "$log" 2>/dev/null
    exit 1
  fi
  rm -rf "$stage/settings"
fi

zip="$out/$name-windows-x64.zip"
rm -f "$zip"
python -I - "$out" "$name" <<'PY'
import os, sys, zipfile
out, name = sys.argv[1], sys.argv[2]
root = os.path.join(out, name)
with zipfile.ZipFile(os.path.join(out, name + "-windows-x64.zip"), "w", zipfile.ZIP_DEFLATED) as z:
    for folder, _, files in os.walk(root):
        for file in files:
            path = os.path.join(folder, file)
            z.write(path, os.path.join(name, os.path.relpath(path, root)))
PY
echo "portable zip: $zip"
