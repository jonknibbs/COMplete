# Screenshots for the main README

Every image here was made with only the open BIOS and the demo cart in
[`emulator/demo/`](../../demo/README.md), never with Tiger BIOS dumps or
commercial cartridges. Keep it that way when you replace one.

| File | How it was made |
|---|---|
| `demo-gameplay.gif` | `gc-cli run --record`, frames 744 to 1484 of the contact-sheet script in the main README (with `--frames 1484 --dump-from 744 --press 1394:down:40`), encoded with ffmpeg at 30 fps and 2× nearest-neighbour scaling |
| `contact-sheet.png` | The `gc-cli run --sheet` command in the main README |
| `device-frame.png`, `light-theme.png`, `game-library.png`, `developer-mode.png` | The desktop app's window, captured shortly after start-up with the settings for each shot set in `desktop.txt` (`device_frame`, `lcd_grid`, `lcd_ghosting=hardware`; `theme=light` and `palette=Paper`; no cartridge, for the library; `developer_mode`) |
| `screen-looks.png` | The same 250×180 crop from five window captures (default, `palette=Greyscale`, `palette=Paper`, `lcd_grid`, `screen_filter=smooth-edges`) |

Run the desktop app as a portable copy (a `portable.txt` beside the exe) so the
captures do not use or change your own settings, and put the demo files on a
short path so the status bar does not show a personal folder.
