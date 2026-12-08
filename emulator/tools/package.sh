#!/usr/bin/env bash
# Packages the desktop app for Windows (PLAN item 35):
#   target/package/Game.comPLETE-<version>-windows-x64.zip  portable zip
#   target/package/Game.comPLETE-<version>-setup.exe        installer, when Inno
#                                                           Setup 6 (ISCC) is installed
# It builds the app (the dist profile: release without debug info), stages
# it with README.txt, the licences and portable.txt (zip only), then starts
# the staged app once with
# --exit-after-start: that checks it runs and reports the cold-start time
# from its log. The start check opens the window for a moment.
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

if [ "$start_check" = 1 ]; then
  # Portable for the check, so it uses a fresh settings folder in the stage.
  cp tools/package/portable.txt "$stage/"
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
  rm -rf "$stage/settings" "$stage/portable.txt"
fi

# The installed app keeps its settings in %APPDATA%, so only the zip is portable.
installer_stage="$out/$name-installer"
rm -rf "$installer_stage"
cp -r "$stage" "$installer_stage"
cp tools/package/portable.txt "$stage/"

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

iscc=$(command -v iscc || command -v ISCC.exe || true)
for candidate in "/c/Program Files (x86)/Inno Setup 6/ISCC.exe" "/c/Program Files/Inno Setup 6/ISCC.exe" \
                 "${LOCALAPPDATA:-}/Programs/Inno Setup 6/ISCC.exe"; do
  [ -z "$iscc" ] && [ -f "$candidate" ] && iscc="$candidate"
done
if [ -z "$iscc" ]; then
  echo "installer skipped: Inno Setup 6 (ISCC.exe) not found"
  exit 0
fi
"$iscc" /Q \
  "/DAppVersion=$version" \
  "/DSourceDir=$(cygpath -w "$PWD/$installer_stage")" \
  "/DIconFile=$(cygpath -w "$PWD/crates/gc-desktop/assets/icon/icon.ico")" \
  "/O$(cygpath -w "$PWD/$out")" \
  "$(cygpath -w "$PWD/tools/package/installer.iss")"
echo "installer: $out/$name-setup.exe"
