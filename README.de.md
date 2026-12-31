<h1 align="center">Leiste</h1>
<p align="center">Eine Taskleiste für Windows 11 aus flüssigem Glas.</p>
<p align="center"><a href="README.md">English</a> · <b>Deutsch</b></p>
<p align="center"><a href="https://github.com/MajinBarx/leiste/releases/latest">Herunterladen</a> · <a href="CHANGELOG.md">Was ist neu</a></p>

![Die Leiste](docs/images/leiste.png)

Leiste ersetzt Taskleiste, Startmenü, Alt+Tab und Schnelleinstellungen. Ein einzelnes Programm in Rust, ohne Browser-Technik,
ohne Hintergrunddienst und ohne Konto.

## Was Leiste kann

- **Glas nach Geschmack:** die Looks *Klar*, *Glänzend* und *Matt*, dazu Regler für Tönung, Schatten, Rand, Glanz und Lichtbrechung.
- **Start-Knopf zur Wahl:** Tropfen-L, Windows-Kacheln aus Glas, Punkte oder ein eigenes Bild.
- **Ordner in der Leiste** für Apps und Dateien, der sich wie das Startmenü öffnet. Einschalten unter *Einstellungen → Leiste*.
- **Pille in der Mitte** für Musik, Timer, Termine und Benachrichtigungen.
- **Screenshots ohne Zusatzprogramm:** Druck-Taste oder Win+Shift+S, Bereich ziehen oder Fenster anklicken. Das Bild wartet in der Pille und liegt in der Zwischenablage. Umschalt+Druck nimmt den letzten Bereich noch einmal auf, T kopiert den Text darin. Pfeile, Text und Verpixeln sind eingebaut.
- **Sprunglisten:** Rechtsklick auf eine App zeigt ihre eigenen Aufgaben und was du zuletzt geöffnet hast.
- **Fenster anordnen:** Win+Umschalt+A stellt sie nebeneinander, noch einmal stellt sie zurück.
- **Programme per Suche beenden:** `kill discord` oder `discord beenden` eintippen.
- **Bildschirmaufnahme:** Win+Umschalt+R, Bereich wählen, in der Pille beenden. Ein MP4 mit dem Ton des PCs landet in deinem Videos-Ordner.
- **Zwischenablage** mit Vorschau, Suche nach Apps, Dateien und im Web.
- 16 Sprachen, mehrere Bildschirme.

![Der Ordner](docs/images/ordner.png)

## Installieren

`leiste.exe` von der [neuesten Version](https://github.com/MajinBarx/leiste/releases/latest) laden, doppelklicken und *Installieren* wählen. Es ist eine
einzige Datei, sie braucht keine Administratorrechte. *Ohne Installation starten* geht auch.

Für die Kommandozeile:

```
leiste.exe --try        neben der Windows-Taskleiste, zum Ausprobieren
leiste.exe --install    installiert ohne Rückfrage
leiste.exe --portable   startet ohne Installation und ohne Rückfrage
leiste.exe --restore    holt die Windows-Taskleiste zurück, falls etwas schiefgeht
```

Die Datei ist nicht signiert, deshalb kann Windows beim ersten Start warnen. `SHA256SUMS.txt` enthält die Prüfsumme, und
`gh attestation verify leiste.exe --repo MajinBarx/leiste` zeigt, dass die Datei aus diesem Quelltext gebaut wurde.

Benötigt Windows 11 (x64).

## Updates

Leiste fragt GitHub mehrmals am Tag nach einer neuen Version, prüft die Prüfsumme, installiert sie und startet kurz neu, nie
während eines Spiels. Startet die neue Version nicht, kommt die alte zurück. Beides lässt sich unter *Einstellungen → Über* abschalten.

## Datenschutz

Keine Telemetrie und kein Konto. GitHub sieht bei der Suche nach Updates nur, was es bei jedem Besucher sieht. Wetter und
Kalender gehen erst ins Netz, wenn du sie einrichtest. Einstellungen liegen in `%LOCALAPPDATA%\Leiste`.

## Selbst bauen

[Rust](https://rustup.rs) und die Visual Studio C++ Build Tools installieren, dann `cargo build --release`.
Mehr dazu in [CONTRIBUTING.md](CONTRIBUTING.md) und [docs/DESIGN.md](docs/DESIGN.md).

## Herkunft und Lizenz

Leiste ist eine veränderte Fassung von [Smooth](https://github.com/fursonek/smooth), abgezweigt von Version 0.6.0 im Dezember 2026.
Der größte Teil der Arbeit stammt von den Smooth-Autoren. Leiste ist ein eigenes Projekt: Fehler bitte hier melden, nicht dort.

GPL-3.0, siehe [LICENSE](LICENSE). Die Teile `motion`, `shapes` und `compose` stehen unter MIT oder Apache-2.0.
Nicht mit Microsoft verbunden.
