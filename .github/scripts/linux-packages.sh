#!/usr/bin/env bash
# Installs the system libraries the desktop build links on Linux: udev (gamepad
# support through gilrs) and ALSA (audio through cpal).
#
# Some ubuntu-latest images (seen with 26.04 image 20261207) come with only
# Microsoft's apt repository configured, so these packages cannot be found.
# When that happens, add the Ubuntu archive for the runner's release and retry.
set -euo pipefail

packages=(libudev-dev libasound2-dev pkg-config)

sudo apt-get update
if ! apt-cache show libudev-dev > /dev/null 2>&1; then
  codename=$(. /etc/os-release && echo "$VERSION_CODENAME")
  keyring=/usr/share/keyrings/ubuntu-archive-keyring.gpg
  signed=""
  if [ -f "$keyring" ]; then signed=" [signed-by=$keyring]"; fi
  # Ubuntu serves every architecture but x86 from a separate archive.
  case "$(dpkg --print-architecture)" in
    amd64 | i386) archive=http://archive.ubuntu.com/ubuntu security=http://security.ubuntu.com/ubuntu ;;
    *) archive=http://ports.ubuntu.com/ubuntu-ports security=http://ports.ubuntu.com/ubuntu-ports ;;
  esac
  echo "The Ubuntu archive is not in the apt sources; adding it for $codename"
  {
    echo "deb$signed $archive $codename main universe"
    echo "deb$signed $archive $codename-updates main universe"
    echo "deb$signed $security $codename-security main universe"
  } | sudo tee /etc/apt/sources.list.d/ubuntu-archive.list > /dev/null
  sudo apt-get update
fi
sudo apt-get install -y "${packages[@]}"
