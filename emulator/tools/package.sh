#!/usr/bin/env bash
# Packages the desktop app for the platform it runs on:
#   Windows  target/package/COMplete-<version>-windows-x64.zip       (portable)
#   Linux    target/package/COMplete-<version>-linux-<arch>.tar.gz   (portable; x64 or arm64)
#   macOS    target/package/COMplete-<version>-macos-universal.zip   (COMplete.app)
# It builds the app (the dist profile: release with link-time optimisation and
# without debug info), stages it with README.txt, CHANGELOG.txt and the
# licences (plus portable.txt on Windows and Linux), then starts the staged
# app once with --exit-after-start:
# that checks it runs and reports the cold-start time from its log (Windows)
# or its stderr (Linux and macOS, where the app writes no log file). The
# start check opens the window for a moment; on Linux without a display it
# runs under xvfb-run.
# The macOS build is universal (Apple Silicon and Intel; needs the rustup
# targets aarch64-apple-darwin and x86_64-apple-darwin) and ad-hoc signed.
# .github/workflows/release.yml runs this on each platform for a release.
#   tools/package.sh                 everything
#   tools/package.sh --no-start-check
set -eu
cd "$(dirname "$0")/.." || exit 1

start_check=1
[ "${1:-}" = "--no-start-check" ] && start_check=0

case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) platform=windows ;;
  Darwin) platform=macos ;;
  Linux) platform=linux ;;
  *) echo "error: no packaging for $(uname -s)"; exit 1 ;;
esac

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="COMplete-$version"
out=target/package
stage="$out/$name"

# A packaged app must not carry the build machine's paths: `--cfg gc_dist`
# drops the development fallbacks to this checkout's folders, and the remaps
# turn the source paths in panic messages into relative ones. The encoded form
# (0x1f between flags) keeps paths with spaces whole.
native_path() { if command -v cygpath >/dev/null; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
cargo_home=$(native_path "${CARGO_HOME:-$HOME/.cargo}")
workspace=$(native_path "$PWD")
sep=$(printf '\037')
export CARGO_ENCODED_RUSTFLAGS="--cfg${sep}gc_dist${sep}--remap-path-prefix=${cargo_home}=cargo${sep}--remap-path-prefix=${workspace}=."

# Builds gc-desktop and sets $binary to the binary to package. Functions set
# results in globals rather than print them: `set -e` does not apply inside
# `$(...)`, so a failed build there would go unnoticed.
build_app() {
  echo "building gc-desktop $version for $platform (dist profile)"
  case $platform in
    windows)
      cargo build --profile dist -q -p gc-desktop
      # windows-gnu import libraries name their symbols after the build folder
      # (`_head_C__Users_..._target_dist_build_...`), which the remaps cannot
      # reach. Function names stay, for crash backtraces.
      if command -v strip >/dev/null; then
        strip --wildcard --strip-symbol='*_target_dist_build_*' target/dist/gc-desktop.exe
      else
        echo "note: no strip (binutils) on PATH; build-folder symbols were not removed"
      fi
      binary=target/dist/gc-desktop.exe ;;
    linux)
      cargo build --profile dist -q -p gc-desktop
      binary=target/dist/gc-desktop ;;
    macos)
      for target in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --profile dist -q -p gc-desktop --target "$target"
      done
      mkdir -p target/dist
      lipo -create -output target/dist/gc-desktop-universal \
        target/aarch64-apple-darwin/dist/gc-desktop target/x86_64-apple-darwin/dist/gc-desktop
      binary=target/dist/gc-desktop-universal ;;
  esac
}

# A home-folder path (C:\Users\<name>\, /home/<name>/, /Users/<name>/, or the
# mangled _Users_<name>_ of a symbol) means a build-machine path got through.
# The user name alone could also be an unrelated string, so only path forms count.
check_no_home_paths() {
  local user=${USERNAME:-${USER:-}}
  local home_path="(Users|home)[^[:alnum:]]+${user}[^[:alnum:]]"
  if [ -n "$user" ] && grep -q -a -E "$home_path" "$1"; then
    echo "error: the packaged app contains a path under the home folder of \"$user\""
    grep -a -o -E -m3 ".{0,40}$home_path.{0,40}" "$1" | head -n 3
    exit 1
  fi
}

# Builds COMplete.app around the binary; sets $exe to its executable.
stage_mac_bundle() {
  local app="$stage/COMplete.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$1" "$app/Contents/MacOS/COMplete"
  local iconset=target/package/COMplete.iconset icons=crates/gc-desktop/assets/icon
  rm -rf "$iconset" && mkdir -p "$iconset"
  cp "$icons/icon-16.png" "$iconset/icon_16x16.png"
  cp "$icons/icon-32.png" "$iconset/icon_16x16@2x.png"
  cp "$icons/icon-32.png" "$iconset/icon_32x32.png"
  cp "$icons/icon-64.png" "$iconset/icon_32x32@2x.png"
  cp "$icons/icon-128.png" "$iconset/icon_128x128.png"
  cp "$icons/icon-256.png" "$iconset/icon_128x128@2x.png"
  cp "$icons/icon-256.png" "$iconset/icon_256x256.png"
  iconutil -c icns -o "$app/Contents/Resources/COMplete.icns" "$iconset"
  rm -rf "$iconset"
  cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>COMplete</string>
  <key>CFBundleDisplayName</key><string>COMplete</string>
  <key>CFBundleIdentifier</key><string>io.github.jonknibbs.complete</string>
  <key>CFBundleExecutable</key><string>COMplete</string>
  <key>CFBundleIconFile</key><string>COMplete</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>10.12</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.games</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
  # Apple Silicon runs only signed code; ad-hoc signing needs no identity.
  codesign --force --sign - "$app/Contents/MacOS/COMplete"
  exe="$app/Contents/MacOS/COMplete"
}

# Runs a command, killing it after $1 seconds: for macOS, which has no
# `timeout`. The watchdog's output is closed so a leftover `sleep` cannot keep
# a CI step waiting.
with_timeout() {
  local seconds=$1; shift
  "$@" &
  local pid=$!
  (sleep "$seconds"; kill "$pid" 2>/dev/null) >/dev/null 2>&1 &
  local watchdog=$!
  local status=0
  wait "$pid" || status=$?
  kill "$watchdog" 2>/dev/null || true
  return $status
}

# Starts the staged app once in portable mode and checks it drew a frame.
run_start_check() {
  local exe=$1 dir
  dir=$(dirname "$exe")
  # The macOS bundle is not portable; a marker for this run only keeps the
  # check's settings out of the user's own.
  local temporary_marker=0
  if [ ! -f "$dir/portable.txt" ]; then
    cp tools/package/portable.txt "$dir/" && temporary_marker=1
  fi
  # The app shows no dialogs in this mode; the timeout covers a hang. Under
  # xvfb-run the timeout goes inside, so a hang stops the app, not the wrapper.
  local run
  if [ "$platform" = linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    command -v xvfb-run >/dev/null || { echo "error: no display and no xvfb-run; use --no-start-check"; exit 1; }
    run=(xvfb-run -a timeout 60)
  elif command -v timeout >/dev/null; then
    run=(timeout 60)
  else
    run=(with_timeout 60)
  fi
  # Release builds log to settings/logs only on Windows; elsewhere the log
  # lines go to stderr, which xvfb-run sends on to stdout: keep both.
  local log="$dir/start.log"
  [ "$platform" = windows ] && log="$dir/settings/logs/gc-desktop.log"
  "${run[@]}" "$exe" --exit-after-start >"$dir/start.log" 2>&1 || {
    echo "the packaged app failed to start; log:"; cat "$log" 2>/dev/null
    exit 1
  }
  if ! grep -m1 "First frame" "$log"; then
    echo "the packaged app did not report its first frame; log:"; cat "$log" 2>/dev/null
    exit 1
  fi
  rm -rf "$dir/settings" "$dir/start.log"
  if [ "$temporary_marker" = 1 ]; then rm -f "$dir/portable.txt"; fi
}

build_app
check_no_home_paths "$binary"

rm -rf "$stage"
mkdir -p "$stage/licences"
case $platform in
  windows) exe="$stage/COMplete.exe"; cp "$binary" "$exe" ;;
  linux) exe="$stage/COMplete"; cp "$binary" "$exe" ;;
  macos) stage_mac_bundle "$binary" ;;
esac
cp tools/package/README.txt "$stage/"
cp ../CHANGELOG.md "$stage/CHANGELOG.txt"
cp crates/gc-desktop/assets/licences/* "$stage/licences/"
cp ../LICENSE "$stage/licences/COMplete-MIT.txt"
cp ../THIRD-PARTY-NOTICES.md "$stage/licences/THIRD-PARTY-NOTICES.md"
cp demo/THIRD-PARTY-NOTICES "$stage/licences/COMplete-open-BIOS-notices.txt"

# Portable: settings stay in a folder beside the app. A macOS app bundle
# keeps them in Application Support instead.
if [ "$platform" != macos ]; then cp tools/package/portable.txt "$stage/"; fi

# Not in an `&&` list: that would turn `set -e` off inside the function.
if [ "$start_check" = 1 ]; then run_start_check "$exe"; fi

case $platform in
  windows)
    archive="$out/$name-windows-x64.zip"
    rm -f "$archive"
    python -I - "$out" "$name" "$archive" <<'PY'
import os, sys, zipfile
out, name, archive = sys.argv[1], sys.argv[2], sys.argv[3]
root = os.path.join(out, name)
with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
    for folder, _, files in os.walk(root):
        for file in files:
            path = os.path.join(folder, file)
            z.write(path, os.path.join(name, os.path.relpath(path, root)))
PY
    ;;
  linux)
    case "$(uname -m)" in x86_64) arch=x64 ;; aarch64) arch=arm64 ;; *) arch=$(uname -m) ;; esac
    archive="$out/$name-linux-$arch.tar.gz"
    tar -C "$out" -czf "$archive" "$name" ;;
  macos)
    # Sealing the bundle comes last: any change inside it breaks the seal.
    codesign --force --sign - "$stage/COMplete.app"
    archive="$out/$name-macos-universal.zip"
    rm -f "$archive"
    ditto -c -k --keepParent "$stage" "$archive" ;;
esac
echo "package: $archive"
