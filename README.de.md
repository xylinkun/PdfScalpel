# PdfScalpel

[English](README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [Français](README.fr.md) | **Deutsch** | [Русский](README.ru.md)

Ein **PDF-Editor auf Strukturebene**, geschrieben in Rust: Änderungen, die ohne Anfassen der Inhaltsströme möglich sind, dekodieren diese nie; wenn ein Inhaltsstrom geändert werden muss, gibt es eine vollständige Vorschau und Prüfung statt blinden Umschreibens. Als Kommandozeilenwerkzeug und native Desktop-GUI für Windows, Linux und macOS.

„Scalpel“ ist wörtlich gemeint: **Es bearbeitet die PDF-Objekte und Inhaltsströme selbst, kein virtuelles Druck-Re-Layout.** Präzision birgt Risiken – deshalb ist jede Schreiboperation abgesichert (siehe [Sicherheits-Leitplanken](#sicherheits-leitplanken)).

> Hintergrund: Rust-Neuimplementierung der in strnghrs' [PdfToy-Notizen](https://www.cnblogs.com/stronghorse/articles/14572080.html) beschriebenen Funktionen. PdfToy war nie Open Source; dieses Projekt reverse-engineert keine Binärdateien. Funktionsvergleich: [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) (Dokumentation derzeit auf Chinesisch).

## Schnellstart

**Windows, Doppelklick:** `PdfScalpel-<Version>-win64.zip` von [Releases](https://github.com/xylinkun/PdfScalpel/releases) herunterladen, entpacken und `PdfScalpel-GUI.exe` starten. Auch das Ziehen einer PDF auf die exe funktioniert (führt automatisch eine Wasserzeichenerkennung aus).

Oder über [Scoop](https://scoop.sh) (extras-Bucket):

```powershell
scoop bucket add extras
scoop install extras/pdfscalpel
```

**Kommandozeile:**

```bash
PdfScalpel                      # ohne Argumente = GUI öffnen
PdfScalpel info book.pdf        # Seiten, Größenverteilung, Verschlüsselung, Metadaten
PdfScalpel wm detect book.pdf   # Wasserzeichen-Kandidaten mit Rolle und Gründen
PdfScalpel wm remove book.pdf --id 1 -o clean.pdf
PdfScalpel --lang de info book.pdf   # beliebiger Befehl in anderer Sprache
```

**Aus Quellcode bauen:**

```bash
cargo build --release          # enthält standardmäßig die GUI
cargo build --release --no-default-features   # nur CLI
```

Für die GUI unter Linux werden `pkg-config` und X11/GL-Entwicklungspakete benötigt (siehe [docs/build.md](docs/build.md)).

**Optional: pdfium-Bibliothek.** Nur diese Funktionen brauchen sie: PDF → Bild, Rendering-Prüfung, Seitenvorschau und **PDF-Reader** in der GUI sowie Bildvorschauen für Wasserzeichen-Kandidaten. Suchreihenfolge: `PDFIUM_LIBRARY_PATH` → `libs/` neben der Anwendung → `./libs` → Systemverzeichnisse. Das Repository enthält `libs/pdfium.dll` für Windows. Alles andere funktioniert ohne sie; Vorschaubereiche zeigen einen klaren Hinweis.

## Befehle

| Gruppe | Befehle | Zweck |
| --- | --- | --- |
| Prüfen | `info` / `check` / `check --render` / `fonts` | Basisinfos, Strukturprüfung, Rendering-Prüfung, Schriftenliste |
| Seitengeometrie | `unify` / `crop` / `rotate` | Seitengröße vereinheitlichen (verlustfrei), Rand in mm zuschneiden, drehen |
| Seitenaufbau | `extract` / `split` / `merge` | Seiten extrahieren, aufteilen, mehrere Dateien zusammenführen |
| Bilder | `images2pdf` / `images export` / `pdf2img` | Bilder → PDF, eingebettete Bilder verlustfrei exportieren, PDF → PNG |
| Eigenschaften | `meta export` / `meta import` / `decrypt` | Eigenschaften als TSV im Rundlauf, mit Passwort entschlüsseln |
| Lesezeichen | `bookmarks export` / `bookmarks import` | Lesezeichen als TSV exportieren und zurück schreiben |
| Wasserzeichen | `watermark` / `pagenum` / `wm detect` / `wm remove` | Textwasserzeichen, Seitenzahlen, erkennen, entfernen |
| Inhaltsstream | `stream dump` / `stream replace` | Zeichenbefehle anzeigen, per Regex ersetzen |
| GUI | `gui` / `PdfScalpel-GUI` | Natives egui-Fenster, Datei-Drop unterstützt |

Stapelbefehle akzeptieren mehrere Dateien oder einen Ordner. Optionen und Beispiele: [docs/commands.md](docs/commands.md).

## Sicherheits-Leitplanken

1. **Normale Bearbeitungen dürfen explizit überschreiben, destruktive nie.** Ohne `-o` wird eine neue Datei mit Suffix neben dem Original angelegt. `wm remove`, `stream replace`, `bookmarks import`, `images2pdf` sowie TSV-/Text-Export auf eine PDF verweigern denselben Pfad immer; `--force` umgeht das nicht.
2. **Löschungen werden zuerst eingestuft, dann entscheiden Sie.** Ohne Auswahl listet `wm remove` nur Kandidaten. „Verdächtige Logos/Kopfzeilen“ sind standardmäßig geschützt, Anmerkungs-Wasserzeichen bleiben erhalten, außer mit `--remove-annots`.
3. **Seiten, die leer würden, werden übersprungen** und im Bericht genannt.
4. **`--dry-run` überall verfügbar.** Regex-Ersetzung bietet zusätzlich `--expect N`, erneutes Einlesen der Ausgabe und optional `--render-check`.
5. Inhaltsströme werden **byteweise** verglichen, ohne verlustbehafteten UTF-8-Rundlauf.

## Oberfläche

Neun Tabs: **Prüfen**, **Seiten**, **Bilder → PDF**, **Eigenschaften / Entschlüsseln**, **Wasserzeichen entfernen**, **Wasserzeichen · Seitenzahlen**, **Inhaltsstream**, **Lesezeichen**, **PDF-Reader**.

- **PDF-Reader** (standardmäßig geöffnet): Einzel-/Doppel-/Buchansicht, Zoom 25–300 %, Strg+Mausrad, Rendern und Caching bei Bedarf; benötigt pdfium.
- **Seiten** (integrierte PdfPageStudio-Werkbank): Bearbeitungsplan je Datei, Rückgängig/Wiederholen/Zurücksetzen, Vorschaubild-Cache; 3×3-Schnellauswahl (Erste, Letzte, Enden, Erste 2, Letzte 2, Ungerade, Gerade, Alle, Invertieren) und eigene Bereiche (`1-3,5,8-`, `-1`, `-2--1`); echtes PDF-Vorschaubild-Raster (Klick / Strg / Umschalt, Ziehen zum Sortieren, Strg+Mausrad für Größe 96–240 pt); Auswahl löschen (mindestens 1 Seite bleibt), nur Auswahl behalten, Auswahl als neue PDF extrahieren, an Anfang/Ende verschieben, Verlauf; Standardziel `<Name>_edited.pdf`, Bestätigung vor Überschreiben, atomarer Ersatz und Seitenzahlprüfung danach. „Seitengeometrie / Zusammenführen…“ liegt im Dialog oben im Tab.
- **Wasserzeichen entfernen**: Kandidatentabelle (Nr., Rolle, Typ, Inhalt/Vorschau, Seite/Gesamt, Punktzahl, Gründe), nichts vorausgewählt; Dropdown-Filter in den Spaltenköpfen (Rolle, Typ, Inhalt) und „Text enthält“ (Groß-/Kleinschreibung egal); Seitenvorschau mit blauen (nicht markiert) und roten (ausgewählt) Rahmen; echte Vorschaubilder für Bildkandidaten.
- **Inhaltsstream**: Formular mit Seitenbereich, erwarteter Trefferzahl, Regex, Ersetzung, Zielpfad; erst „Treffer in Vorschau anzeigen“, dann „Ersetzung ausführen“; überschreibt die Eingabe nie.
- **Lesezeichen**: direkte Bearbeitung von Ebene, Titel, Seite und Einklappzustand; gleichrangig/untergeordnet hinzufügen, verschieben, prüfen und als neue PDF speichern.

Die Oberfläche nutzt ein helles Desktop-Werkzeug-Design: neutrale hellgraue Flächen `#F3F3F3`, weiße abgerundete Karten, ein einziger zurückhaltender Akzentblauton `#0067C0`, klare Hover-/Druck-/Fokuszustände. Systemschriften werden je Sprache gewählt (Segoe UI für Latein/Kyrillisch, Microsoft YaHei / JhengHei für Chinesisch, Yu Gothic / Meiryo für Japanisch, Noto CJK / PingFang sonst); fehlt eine CJK-Schrift, warnt das Protokoll.

## Sprachen

Oberfläche, CLI-Hilfe, Meldungen und Protokolle sind in **English (Standard), 简体中文, 繁體中文, 日本語, Français, Deutsch, Русский** verfügbar.

- Jederzeit über das Sprachmenü oben rechts in der GUI umschaltbar; die Auswahl wird gespeichert.
- Oder temporär: `PdfScalpel --lang zh-CN …`, `PdfScalpel-GUI.exe --lang ja` oder die Umgebungsvariable `PDFSCALPEL_LANG=ru`.
- `--help` und normale CLI-Ausgaben folgen derselben Einstellung.
- Datendateiformate (Eigenschaften-TSV, Lesezeichen-TSV und deren Kopfzeilen) werden **nicht lokalisiert** und bleiben aus Kompatibilitätsgründen im ursprünglichen chinesischen Format.

## Lizenz

Mit Ausnahme separat genannter Drittkomponenten steht dieses Projekt unter **GNU General Public License v3.0 only (GPL-3.0-only)**; siehe [LICENSE](LICENSE). Copyright (C) 2026 Kun Lin.

Das mitgelieferte `libs/pdfium.dll` ist die Drittkomponente PDFium (BSD-3-Clause); Quelle und Lizenz siehe [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Dokumentation

| Datei | Inhalt |
| --- | --- |
| [docs/commands.md](docs/commands.md) | Alle Befehle mit Optionen und Beispielen |
| [docs/design.md](docs/design.md) | Architektur, Module, verlustfreies Skalieren, Wasserzeichenerkennung |
| [docs/verification.md](docs/verification.md) | Messdaten und Reproduktionsbefehle |
| [docs/parity-with-pdftoy.md](docs/parity-with-pdftoy.md) | Funktionsvergleich mit PdfToy |
| [docs/build.md](docs/build.md) | Build auf drei Plattformen, Abhängigkeiten und Versionen |
| [docs/porting-windows.md](docs/porting-windows.md) | Windows-Besonderheiten und Cross-Compile-Prüfung |

*(Die ausführlichen Dokumente unter `docs/` sind derzeit auf Chinesisch.)*
