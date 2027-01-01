<h1 align="center">Lasur</h1>
<p align="center">A liquid glass taskbar for Windows 11, with a notch, a file window, a player and a browser.</p>
<p align="center"><b>English</b> · <a href="README.de.md">Deutsch</a></p>
<p align="center"><a href="https://github.com/MajinBarx/leiste/releases/latest">Download</a> · <a href="CHANGELOG.md">What is new</a> · <a href="#what-is-still-alpha">What is still alpha</a></p>

![The bar](docs/images/bar-en.png)

Lasur (German for a clear glaze that lets what is below shine through) replaces the taskbar, the Start menu, Alt+Tab and quick settings.
It is a single program written in Rust, without an account. Up to version 0.7.8 it was called Leiste, and the project still has that address.

> [!WARNING]
> Lasur is young. It has been used day to day on one computer only. The bar itself has been through several releases; the newest parts are an
> [early alpha](#what-is-still-alpha). Keep a copy of files that matter to you.

## What it does

### The bar

- **Glass the way you like it:** the looks *Clear glass*, *Glossy* and *Matte*, with sliders for tint, shadow, rim, gloss and refraction. Or all black.
- **A choice of Start buttons:** the drop, Windows tiles made of glass, dots, or your own picture.
- **A folder on the bar** for apps and files that opens like the Start menu. Switch it on in the settings of the bar.
- **Search** for apps, files and the web. Type a sum to calculate it, or `kill discord` to end a program.
- **Jump lists:** right-click an app for its own tasks and what you opened last.
- **Windows in order:** Win+Shift+A puts them side by side, once more puts them back.
- **A task manager** that shows programs instead of processes.
- **Clipboard** with previews.
- 16 languages, several screens.

![The folder](docs/images/folder-en.png)

### The notch

Hangs from the upper edge and opens when pointed at: music, sound, timers, to-do list, clipboard, notifications, calendar and apps. While a
program listens, a button there mutes the microphone. If you do not want a notch, the same pill sits in the bar.

![Music in the notch](docs/images/notch-en.png)

**Discord calls** *(alpha)***:** who is there, who speaks, mute, deafen and leave. Turn the wheel over a face to make that person louder or quieter.
Needs your own free application at Discord; *Settings → Discord* says how.

![A call in the notch](docs/images/call-en.png)

### Screenshots and videos

- **Screenshots:** Print Screen or Win+Shift+S, then drag an area or click a window. It waits in the pill and is on the clipboard. Shift+Print Screen takes the last area again, and T copies the text in it. Arrows, text and pixelating are built in.
- **Screen recording:** Win+Shift+R, choose an area, and stop it in the pill. An MP4 with the sound of the computer lands in your Videos folder.

### Windows of its own *(alpha)*

- **Files:** tabs, previews, groups, columns of your choice, undo, and one name for many files at once.
- **Player** for videos, music and pictures.
- **Browser** (WebView2) with extensions from the Chrome Web Store, tabs that can be dragged into windows of their own and make room for the notch, bookmarks, a private window and a simple ad blocker. Downloads, music and questions such as "may this page use the camera?" are in the notch.

![The file window](docs/images/files-en.png)

## What is still alpha

Everything here passes the automatic tests, but those cannot replace weeks of use on many computers. Most of it is off or out of the way until you use it.

| Part | What to expect |
|---|---|
| **Discord calls** | The newest part. Names, faces, volume and the buttons have been tested against an imitation of Discord, hardly against the real one. Discord officially gives these rights only to approved applications and their testers, so it may refuse. Only one program at a time can control the voice settings, for example Lasur or a Stream Deck plugin. Without an application, Lasur takes Discord using the microphone for a call, so a microphone test looks like one. |
| **Signing in without Explorer** | Replaces the Windows shell for your account. Used on one computer. Programs that dock their own bar at the edge of the screen do not work. Save your work first. Ctrl+Alt+Shift+E brings Explorer back, and so does holding Shift while signing in. |
| **Browser** | New. No sync and no import of passwords. The ad blocker knows a short list only. Do not make it your only browser yet. |
| **Extensions** | Not all of them work. Keyboard shortcuts of extensions, extensions without a small page of their own, and the private window are not supported. |
| **File window** | Copying, moving and deleting go through Windows itself, but the window around it is new. Other programs still open Explorer. |
| **Player** | Plays what Windows can play. No subtitles and no choice of audio track, and GIFs are left out. |
| **The move from Leiste to Lasur** | Settings, shortcut and start with Windows move over at the next start. Tested automatically, but hardly on real computers. |
| **Other screens** | Used every day with two screens at 100 % scaling. Other scalings are only checked in pictures. |
| **Processor temperature** | Only with FanControl and its MCP plugin. |

Something broken? [Tell us here](https://github.com/MajinBarx/leiste/issues). [CONTRIBUTING.md](CONTRIBUTING.md) says what helps.

## Installing

Download `lasur.exe` from the [latest release](https://github.com/MajinBarx/leiste/releases/latest), double-click it and choose *Install*.
It is one file and needs no administrator rights. *Start without installing* works too. The language follows Windows and can be changed in the settings.
`leiste.exe` in the same place is the same program, for the updates of older versions.

On the command line:

```
lasur.exe --try        beside the Windows taskbar, to have a look
lasur.exe --install    installs without asking
lasur.exe --portable   starts without installing and without asking
lasur.exe --restore    brings the Windows taskbar back if something goes wrong
```

The file is not signed, so Windows may warn about it the first time. `SHA256SUMS.txt` holds its checksum, and
`gh attestation verify lasur.exe --repo MajinBarx/leiste` shows that it was built from this source.

Needs Windows 11 (x64).

## Updates

Lasur asks GitHub for a new version several times a day, verifies the checksum, installs it and restarts for a moment, never during a
game. If the new version does not start, the old one comes back. Both can be switched off in the settings, under *About*.

## Privacy

No telemetry and no account. These parts use the network:

- looking for updates, at GitHub, which sees what it sees of every visitor;
- weather (Open-Meteo) and calendars, once you set them up;
- the browser, with the pages you open, and the Chrome Web Store for extensions and their updates;
- Discord calls, once you connect them: signing in and the pictures of people.

Settings are kept in `%LOCALAPPDATA%\Lasur`. The key for Discord is encrypted there and can only be read by your Windows account.

## Building it yourself

Install [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools, then run `cargo build --release`.
More in [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/DESIGN.md](docs/DESIGN.md).

## Origin and licence

Lasur is a modified version of [Smooth](https://github.com/fursonek/smooth), forked from version 0.6.0 in December 2026.
The foundation is the work of the authors of Smooth. Lasur is a separate project: please report problems here, not there.

GPL-3.0, see [LICENSE](LICENSE). The parts `motion`, `shapes` and `compose` are under MIT or Apache-2.0.
Not connected with Microsoft, Google or Discord.
