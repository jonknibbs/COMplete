#!/usr/bin/env bash
# Packages the desktop app for Windows (PLAN item 35) as a portable zip:
#   target/package/Game.comPLETE-<version>-windows-x64.zip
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
name="Game.comPLETE-$version"
out=target/package
stage="$out/$name"

echo "building gc-desktop $version (dist profile)"
cargo build --profile dist -q -p gc-desktop

rm -rf "$stage"
mkdir -p "$stage/licences"
cp target/dist/gc-desktop.exe "$stage/Game.comPLETE.exe"
cp tools/package/README.txt "$stage/"
cp crates/gc-desktop/assets/licences/* "$stage/licences/"

# Portable: settings stay in a folder beside the exe.
cp tools/package/portable.txt "$stage/"

if [ "$start_check" = 1 ]; then
  # The app shows no dialogs in this mode; the timeout covers a hang.
  timeout 60 "$stage/Game.comPLETE.exe" --exit-after-start || {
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
