#!/usr/bin/env bash
# Prints the release notes for one version from the repository's CHANGELOG.md:
# the lines under its "## <version> - <date>" heading, up to the next "## ".
# Fails, saying why, when the version has no section or the section is empty,
# so a release cannot go out without its notes. Used by release.yml.
#   tools/changelog-notes.sh            the version in Cargo.toml
#   tools/changelog-notes.sh 0.2.3      that version
set -eu
cd "$(dirname "$0")/.."

version=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)}
changelog=../CHANGELOG.md

# A list item's wrapped lines (indented) are joined onto it, since a release
# body keeps each line break.
notes=$(awk -v version="$version" '
  /^## / {
    if (inside) exit
    inside = ($2 == version && $3 == "-")
    next
  }
  !inside { next }
  /^  +[^ ]/ && item != "" { sub(/^ +/, ""); item = item " " $0; next }
  {
    if (item != "") print item
    item = ""
    if (/^- /) item = $0; else print
  }
  END { if (item != "") print item }
' "$changelog")

# Drop leading and trailing blank lines.
notes=$(printf '%s\n' "$notes" | sed -e '/./,$!d')
if [ -z "$notes" ]; then
  echo "CHANGELOG.md has no notes for $version: add a \"## $version - <date>\" section" >&2
  exit 1
fi
printf '%s\n' "$notes"
