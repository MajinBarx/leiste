<h1 align="center">Leiste</h1>
<p align="center">A liquid glass taskbar for Windows 11.</p>
<p align="center"><b>English</b> · <a href="README.de.md">Deutsch</a></p>
<p align="center"><a href="https://github.com/MajinBarx/leiste/releases/latest">Download</a> · <a href="CHANGELOG.md">What is new</a></p>

![The bar](docs/images/bar-en.png)

Leiste (German for "bar") replaces the taskbar, the Start menu, Alt+Tab and quick settings. It is a single program written in Rust,
with no browser engine, no background service and no account.

## What it does

- **Glass the way you like it:** the looks *Clear glass*, *Glossy* and *Matte*, with sliders for tint, shadow, rim, gloss and refraction.
- **A choice of Start buttons:** the drop, Windows tiles made of glass, dots, or your own picture.
- **A folder on the bar** for apps and files that opens like the Start menu. Switch it on in the settings of the bar.
- **A pill in the middle** for music, timers, appointments and notifications.
- **Screenshots without another program:** Print Screen or Win+Shift+S, drag an area or click a window. It waits in the pill and is on the clipboard. Shift+Print Screen takes the last area again, and T copies the text in it. Arrows, text and pixelating are built in.
- **Jump lists:** right-click an app for its own tasks and what you opened last.
- **Windows in order:** Win+Shift+A puts them side by side, once more puts them back.
- **End programs from search:** type `kill discord`.
- **Screen recording:** Win+Shift+R, choose an area, and stop it in the pill. An MP4 with the sound of the computer lands in your Videos folder.
- **Clipboard** with previews, and a search for apps, files and the web.
- 16 languages, several screens.

![The folder](docs/images/folder-en.png)

## Installing

Download `leiste.exe` from the [latest release](https://github.com/MajinBarx/leiste/releases/latest), double-click it and choose *Install*.
It is one file and needs no administrator rights. *Start without installing* works too. The language follows Windows and can be changed in the settings.

On the command line:

```
leiste.exe --try        beside the Windows taskbar, to have a look
leiste.exe --install    installs without asking
leiste.exe --portable   starts without installing and without asking
leiste.exe --restore    brings the Windows taskbar back if something goes wrong
```

The file is not signed, so Windows may warn about it the first time. `SHA256SUMS.txt` holds its checksum, and
`gh attestation verify leiste.exe --repo MajinBarx/leiste` shows that it was built from this source.

Needs Windows 11 (x64).

## Updates

Leiste asks GitHub for a new version several times a day, verifies the checksum, installs it and restarts for a moment, never during a
game. If the new version does not start, the old one comes back. Both can be switched off in the settings, under *About*.

## Privacy

No telemetry and no account. When Leiste looks for updates, GitHub sees what it sees of every visitor. Weather and calendars use the
network only once you set them up. Settings are kept in `%LOCALAPPDATA%\Leiste`.

## Building it yourself

Install [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools, then run `cargo build --release`.
More in [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/DESIGN.md](docs/DESIGN.md).

## Origin and licence

Leiste is a modified version of [Smooth](https://github.com/fursonek/smooth), forked from version 0.6.0 in December 2026.
Most of the work was done by the authors of Smooth. Leiste is a separate project: please report problems here, not there.

GPL-3.0, see [LICENSE](LICENSE). The parts `motion`, `shapes` and `compose` are under MIT or Apache-2.0.
Not connected with Microsoft.
