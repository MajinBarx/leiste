<h1 align="center">Lasur</h1>
<p align="center">Eine Taskleiste für Windows 11 aus flüssigem Glas, mit Notch, Dateifenster, Player und Browser.</p>
<p align="center"><a href="README.md">English</a> · <b>Deutsch</b></p>
<p align="center"><a href="https://github.com/MajinBarx/leiste/releases/latest">Herunterladen</a> · <a href="CHANGELOG.md">Was ist neu</a> · <a href="#was-noch-alpha-ist">Was noch Alpha ist</a></p>

![Die Leiste](docs/images/bar-de.png)

Lasur ersetzt Taskleiste, Startmenü, Alt+Tab und Schnelleinstellungen. Es ist ein einzelnes Programm in Rust, ohne Konto.
Bis Version 0.7.8 hieß es Leiste, und das Projekt hat noch diese Adresse.

> [!WARNING]
> Lasur ist jung und war bisher nur auf einem einzigen PC im Alltag im Einsatz. Die Leiste selbst hat schon mehrere Versionen hinter sich, die neuesten
> Teile sind eine [frühe Alpha](#was-noch-alpha-ist). Sichere Dateien, die dir wichtig sind.

## Was Lasur kann

### Die Leiste

- **Glas nach Geschmack:** die Looks *Klar*, *Glänzend* und *Matt*, dazu Regler für Tönung, Schatten, Rand, Glanz und Lichtbrechung. Oder alles in Schwarz.
- **Start-Knopf zur Wahl:** Tropfen-L, Windows-Kacheln aus Glas, Punkte oder ein eigenes Bild.
- **Ordner in der Leiste** für Apps und Dateien, der sich wie das Startmenü öffnet. Einschalten unter *Einstellungen → Leiste*.
- **Suche** nach Apps, Dateien und im Web. Tippe eine Rechnung ein oder `kill discord`, um ein Programm zu beenden.
- **Sprunglisten:** Rechtsklick auf eine App zeigt ihre eigenen Aufgaben und was du zuletzt geöffnet hast.
- **Fenster anordnen:** Win+Umschalt+A stellt sie nebeneinander, noch einmal stellt sie zurück.
- **Ein Task-Manager,** der Programme statt Prozesse zeigt.
- **Zwischenablage** mit Vorschau.
- 16 Sprachen, mehrere Bildschirme.

![Der Ordner](docs/images/folder-de.png)

### Die Notch

Sie hängt am oberen Rand und öffnet sich beim Draufzeigen: Musik, Ton, Timer, Aufgaben, Zwischenablage, Benachrichtigungen, Kalender und Apps.
Solange ein Programm zuhört, schaltet dort ein Knopf das Mikrofon stumm. Ohne Notch sitzt dieselbe Pille in der Leiste.

![Musik in der Notch](docs/images/notch-de.png)

**Discord-Anrufe** *(Alpha)***:** wer da ist, wer spricht, stummschalten, Ton aus und auflegen. Das Mausrad über einem Gesicht macht diese Person lauter oder leiser.
Dafür brauchst du eine eigene, kostenlose Anwendung bei Discord. Unter *Einstellungen → Discord* steht, wie das geht.

![Ein Anruf in der Notch](docs/images/call-de.png)

### Screenshots und Videos

- **Screenshots:** Druck-Taste oder Win+Umschalt+S, dann einen Bereich ziehen oder ein Fenster anklicken. Das Bild wartet in der Pille und liegt in der Zwischenablage. Umschalt+Druck nimmt den letzten Bereich noch einmal auf, T kopiert den Text darin. Pfeile, Text und Verpixeln sind eingebaut.
- **Bildschirmaufnahme:** Win+Umschalt+R, Bereich wählen, in der Pille beenden. Ein MP4 mit dem Ton des PCs landet in deinem Videos-Ordner.

### Eigene Fenster *(Alpha)*

- **Dateien:** Tabs, Vorschau, Gruppen, eigene Spalten, Rückgängig und ein Name für viele Dateien auf einmal.
- **Player** für Videos, Musik und Bilder.
- **Browser** (WebView2) mit Erweiterungen aus dem Chrome Web Store, Tabs, die sich in eigene Fenster ziehen lassen und der Notch Platz machen, Lesezeichen, privatem Fenster und einfachem Werbeblocker. Downloads, Musik und Nachfragen wie „Darf diese Seite die Kamera benutzen?“ stehen in der Notch.

![Das Dateifenster](docs/images/files-de.png)

## Was noch Alpha ist

Alles hier besteht die automatischen Tests. Die ersetzen aber keine Wochen im Alltag auf vielen PCs. Das meiste davon ist aus oder stört nicht, solange du es nicht benutzt.

| Teil | Was dich erwartet |
|---|---|
| **Discord-Anrufe** | Der neueste Teil. Namen, Gesichter, Lautstärke und Knöpfe sind gegen ein nachgebautes Discord getestet, am echten kaum. Discord gibt diese Rechte offiziell nur geprüften Anwendungen und deren Testern, es kann also ablehnen. Nur ein Programm zur Zeit kann die Spracheinstellungen steuern, zum Beispiel Lasur oder ein Stream-Deck-Plugin. Ohne eigene Anwendung hält Lasur es für einen Anruf, wenn Discord das Mikrofon benutzt, ein Mikrofontest sieht also genauso aus. |
| **Anmelden ohne Explorer** | Ersetzt die Windows-Oberfläche für dein Konto. Auf einem einzigen PC benutzt. Programme, die eine eigene Leiste am Bildschirmrand andocken, funktionieren nicht. Speichere vorher deine Arbeit. Strg+Alt+Umschalt+E holt den Explorer zurück, Umschalt beim Anmelden auch. |
| **Browser** | Neu. Keine Synchronisierung und kein Import von Passwörtern. Der Werbeblocker kennt nur eine kurze Liste. Nimm ihn noch nicht als einzigen Browser. |
| **Erweiterungen** | Nicht alle funktionieren. Tastenkürzel von Erweiterungen, Erweiterungen ohne eigene kleine Seite und das private Fenster werden nicht unterstützt. |
| **Dateifenster** | Kopieren, Verschieben und Löschen erledigt Windows selbst, das Fenster darum herum ist aber neu. Andere Programme öffnen weiterhin den Explorer. |
| **Player** | Spielt, was Windows spielen kann. Keine Untertitel, keine Wahl der Tonspur, und GIFs fehlen. |
| **Umzug von Leiste zu Lasur** | Einstellungen, Verknüpfung und Autostart ziehen beim nächsten Start um. Automatisch getestet, auf echten PCs kaum. |
| **Andere Bildschirme** | Täglich benutzt mit zwei Bildschirmen bei 100 % Skalierung. Andere Skalierungen sind nur auf Bildern geprüft. |
| **Prozessor-Temperatur** | Nur mit FanControl und seinem MCP-Plugin. |

Etwas geht nicht? [Melde es hier](https://github.com/MajinBarx/leiste/issues). In [CONTRIBUTING.md](CONTRIBUTING.md) steht, welche Angaben helfen.

## Installieren

`lasur.exe` von der [neuesten Version](https://github.com/MajinBarx/leiste/releases/latest) laden, doppelklicken und *Installieren* wählen. Es ist eine
einzige Datei, sie braucht keine Administratorrechte. *Ohne Installation starten* geht auch.
`leiste.exe` an derselben Stelle ist dasselbe Programm, für die Updates älterer Versionen.

Für die Kommandozeile:

```
lasur.exe --try        neben der Windows-Taskleiste, zum Ausprobieren
lasur.exe --install    installiert ohne Rückfrage
lasur.exe --portable   startet ohne Installation und ohne Rückfrage
lasur.exe --restore    holt die Windows-Taskleiste zurück, falls etwas schiefgeht
```

Die Datei ist nicht signiert, deshalb kann Windows beim ersten Start warnen. `SHA256SUMS.txt` enthält die Prüfsumme, und
`gh attestation verify lasur.exe --repo MajinBarx/leiste` zeigt, dass die Datei aus diesem Quelltext gebaut wurde.

Benötigt Windows 11 (x64).

## Updates

Lasur fragt GitHub mehrmals am Tag nach einer neuen Version, prüft die Prüfsumme, installiert sie und startet kurz neu, nie
während eines Spiels. Startet die neue Version nicht, kommt die alte zurück. Beides lässt sich unter *Einstellungen → Über* abschalten.

## Datenschutz

Keine Telemetrie und kein Konto. Diese Teile gehen ins Netz:

- die Suche nach Updates bei GitHub, das dabei nur sieht, was es bei jedem Besucher sieht;
- Wetter (Open-Meteo) und Kalender, sobald du sie einrichtest;
- der Browser mit den Seiten, die du öffnest, und der Chrome Web Store für Erweiterungen und ihre Updates;
- Discord-Anrufe, sobald du sie verbindest: die Anmeldung und die Bilder der Leute.

Einstellungen liegen in `%LOCALAPPDATA%\Lasur`. Der Schlüssel für Discord liegt dort verschlüsselt, nur dein Windows-Konto kann ihn lesen.

## Selbst bauen

[Rust](https://rustup.rs) und die Visual Studio C++ Build Tools installieren, dann `cargo build --release`.
Mehr dazu in [CONTRIBUTING.md](CONTRIBUTING.md) und [docs/DESIGN.md](docs/DESIGN.md).

## Herkunft und Lizenz

Lasur ist eine veränderte Fassung von [Smooth](https://github.com/fursonek/smooth), abgezweigt von Version 0.6.0 im Dezember 2026.
Das Fundament stammt von den Smooth-Autoren. Lasur ist ein eigenes Projekt: Fehler bitte hier melden, nicht dort.

GPL-3.0, siehe [LICENSE](LICENSE). Die Teile `motion`, `shapes` und `compose` stehen unter MIT oder Apache-2.0.
Nicht mit Microsoft, Google oder Discord verbunden.
