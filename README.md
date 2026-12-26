# Behind the Ridge

A live Windows wallpaper in one `.exe`: a clock that stands behind the mountains, the weather, and an
equalizer that shows as a soft glow behind the skyline. Written in Rust; draws with Direct2D, no browser engine.

![Four of the wallpapers](docs/wallpapers.jpg)

## Download

Get the `.exe` from the [latest release](https://github.com/MTEIJ/behind-the-ridge/releases/latest): `x64` for most PCs, `arm64` for
Windows on ARM. It is not signed, so Windows may show a SmartScreen warning the first time.

## Use

Run the `.exe`. The first run also turns on **Start with Windows** for your account
(`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`). Keep the file in a permanent place; if you move it,
run it once more.

![The settings window](docs/settings.png)

Click the tray icon for the settings window (right-click for Quit). Opening the `.exe` again also opens it.
Changes are saved and shown right away. It speaks 48 languages and follows the language of Windows; corrections to
`ui/languages.txt` are welcome. It can change the wallpaper every hour, every day or after a time of your choice. It also looks for updates, and can install them by itself if you switch that on. When the `.exe` is replaced by a new build, the running program starts it.

Everything it keeps is in `%APPDATA%\BehindTheRidge`: `settings.json`, `settings.backup.json` (used when the first is
damaged), `weather.json` (last known weather) and `log.txt`.

To remove it: turn off Start with Windows, Quit, delete the `.exe` and that folder. Your normal wallpaper is
never changed.

## What it costs

Nothing is drawn unless something changes. Covered monitors are skipped, and with every monitor covered, Windows
locked or the screen off, it also stops listening to the sound. Battery saver switches the glow off.
Animations run at 60 frames a second, the glow at 30.

## Build

    cargo build --release

To release: raise `version` in `Cargo.toml` and push to `main`. GitHub Actions builds both files and publishes them.

Options for development: `--window` or `--window=1080x1920` (ordinary window), `--demo` (sample weather and sound).

## Source

- `main.rs` main loop, tray icon
- `desktop.rs` placing the window under the icons, detecting covered monitors
- `lang.rs` interface languages, from `ui/languages.txt`
- `update.rs` looks for a newer release on GitHub and installs it
- `scenes.rs` the built-in wallpapers: position and colours of the clock and the glow
- `render.rs` drawing
- `audio.rs` system sound to 32 bands; nothing is recorded or stored
- `data.rs` weather (Open-Meteo gets the city name)
- `settings.rs` settings window (Slint, layout in `ui/`), a separate process while it is open
- `config.rs` settings, autostart, log
- `assets/` the photos (see `scenes/CREDITS.md`), each with a mask of what is in front of the clock; fonts under the SIL Open Font License

## Licence

The program is free to use, change and share for anything **non-commercial**, under the
[PolyForm Noncommercial License 1.0.0](LICENSE.md). Selling it or using it to make money is not allowed.

The photos and fonts keep their own licences, and most of them are made by others: see [the photo credits](assets/scenes/CREDITS.md), and
the font licences in `assets/fonts`.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev)
