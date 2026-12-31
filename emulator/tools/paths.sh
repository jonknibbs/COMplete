# Finds the ROM and colour pack folders for the check scripts. Source it:
#   . "$root/tools/paths.sh"
#
# Exports GC_ROM_DIR and GC_COLOUR_PACKS as absolute paths, so gc-cli and the
# tests use this checkout's folders. Left to themselves they look beside the
# folder they were compiled in, which is gone once a checkout is moved or
# renamed, and then skip what needs those folders.
#
# Sets have_roms and have_packs (1 or 0), and paths_error: a message when a
# variable names a folder that does not exist, else empty.

emulator_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
have_roms=0
have_packs=0
paths_error=""

# An absolute path, in Windows form where the programs run are Windows ones.
absolute_dir() {
  if command -v cygpath > /dev/null 2>&1; then cygpath -am "$1"; else (cd "$1" && pwd); fi
}

if [ -n "${GC_ROM_DIR:-}" ]; then
  if [ -d "$GC_ROM_DIR" ]; then
    # A relative folder would not be found from a crate's own folder.
    GC_ROM_DIR="$(absolute_dir "$GC_ROM_DIR")"
    export GC_ROM_DIR
    have_roms=1
  else
    paths_error="GC_ROM_DIR names a folder that does not exist: $GC_ROM_DIR
Correct it, or unset it to use this repository's Roms folder."
  fi
elif [ -d "$emulator_dir/../Roms" ]; then
  GC_ROM_DIR="$(absolute_dir "$emulator_dir/../Roms")"
  export GC_ROM_DIR
  have_roms=1
fi

# The colour packs live in their own repository (tests/scenarios/README.md),
# checked out beside this one under its published name or the older local one.
if [ -n "${GC_COLOUR_PACKS:-}" ]; then
  if [ -d "$GC_COLOUR_PACKS" ]; then
    GC_COLOUR_PACKS="$(absolute_dir "$GC_COLOUR_PACKS")"
    export GC_COLOUR_PACKS
    have_packs=1
  else
    paths_error="${paths_error:+$paths_error
}GC_COLOUR_PACKS names a folder that does not exist: $GC_COLOUR_PACKS
Correct it, or unset it to use the colour packs repository beside this one."
  fi
else
  for name in "COMplete-colour-packs" "Game.com colour packs"; do
    if [ -d "$emulator_dir/../../$name/packs" ]; then
      GC_COLOUR_PACKS="$(absolute_dir "$emulator_dir/../../$name/packs")"
      export GC_COLOUR_PACKS
      have_packs=1
      break
    fi
  done
fi
