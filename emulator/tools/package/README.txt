COMplete
=============

An emulator for Tiger Electronics' Game.com handheld (1997).

Getting started
---------------
1. Start COMplete (see "Your system" below). A welcome guide walks you
   through setting up.
2. Choose the folder your cartridge images (.tgc) are in. The game library
   then shows them; double-click one to play.

COMplete comes with its own open BIOS (the console's built-in software), so
no BIOS files are needed. To use the two BIOS files from your own console
instead, choose File > BIOS > Load BIOS.

Every setting is under File > Preferences. Help > Keyboard shortcuts lists
the keys; game controllers work too. What changed in each version is in
CHANGELOG.txt, and in the app under Help > What's new.

COMplete asks before it checks for updates. If you agree, it asks
github.com once a day for the latest version number, and offers a newer
version with a link to its page; it never downloads or installs anything.
Help > Check for updates checks at any time.

Your system
-----------
Windows  Run COMplete.exe.
macOS    Move COMplete.app to Applications. The app is not notarized by
         Apple, so macOS refuses it the first time: open System Settings >
         Privacy & Security, choose Open Anyway beside the message about
         COMplete, and confirm. (Before macOS 15, right-clicking the app and
         choosing Open also works.) It runs natively on Apple Silicon and
         Intel Macs.
Linux    Run ./COMplete. It needs ALSA (libasound2) and udev (libudev1),
         which most distributions include, and an OpenGL driver. On an X11
         desktop it also needs libxkbcommon-x11 (libxkbcommon-x11-0).
         Sound goes to PipeWire when its ALSA plugin is installed
         (pipewire-alsa), and otherwise to ALSA's default device.
Raspberry Pi
         Use the linux-arm64 download, on a Raspberry Pi 4 or 5 with the
         desktop version of 64-bit Raspberry Pi OS 12 (Bookworm) or later.
         Run ./COMplete as on Linux. If it does not start, install what it
         needs: sudo apt install libasound2 libudev1 libxkbcommon-x11-0
         If the windows for choosing files do not open:
         sudo apt install xdg-desktop-portal-gtk zenity
         If games run slowly, leave Video > Filter on Pixels and CPU
         overclocking off.

Where things are kept
---------------------
On Windows and Linux, settings, save states and battery saves are kept in
the "settings" folder beside the app, so the whole folder can be moved (see
portable.txt). On macOS they are kept in
~/Library/Application Support/COMplete. In that folder, "crashes" holds a
report for each crash, and on Windows "logs" holds the log of the last two
runs. Please include them when you report a problem.

Licences
--------
COMplete is MIT-licensed (licences/COMplete-MIT.txt). The bundled fonts and
icons, the open BIOS's start-up voice, and the MAME-derived code noted in THIRD-PARTY-NOTICES.md, are under the
licences in the "licences" folder.

COMplete is not affiliated with or endorsed by Tiger Electronics or Hasbro.
"Game.com" is their trademark, used only to name the hardware emulated.
