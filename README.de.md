# RGB to CMYK Color Converter

**Farbkonvertierer** – farbtreue RGB → CMYK-Konvertierung in Rust – mit echten ICC-Profilen, OKLab/OKLCh-Gamut-Mapping, farbmetrischer GCR-Optimierung, tetraedrischer 3D-LUT, hue-selektiven Farb-Sliders (z. B. nur Blautöne verschieben) und Zoom/Pan-Viewer für große Bilder.

[English](README.md) · [Deutsch](README.de.md)

> Die primäre Sprache von Anwendung und Dokumentation ist **Englisch**. Die aktuelle vollständige Dokumentation steht in [README.md](README.md); diese deutsche Fassung ist eine Übersicht.

[![License: MIT](https://img.shields.io/badge/Lizenz-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024%20edition-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey.svg)](#installation)

![Farbkonvertierer GUI](docs/screenshot.png)

## Screenshots

**Softproof mit Live-Kennzahlen und Farbraum-Inspektor** – PSO Coated v3 (FOGRA51), OKLCh Local-MINDE, 65³-LUT, 0,76 Mio. Vorschau-Pixel:

![Farbkonvertierer GUI – Softproof](docs/screenshot.png)

**Hue-selektive Blau-Korrektur in der Split-Ansicht** – links Original, rechts Drucksimulation; das Blau-Band wurde um +17° Richtung Violett verschoben (Ziel-Hue 245,0°), andere Bänder bleiben unverändert:

![Blauton-Slider in der Split-Ansicht](docs/screenshot_blau.png)

**Zoom & Pan bei 100 %** – ein Bildpixel pro Bildschirmpixel; der sichtbare Ausschnitt wird in nativer Quellauflösung neu gerendert:

![Zoom und Pan bei 100 %](docs/screenshot_zoom.png)

**Eingebautes PSO-Coated-v3-Max-Fidelity-Template** – aus dem Template-Dropdown geladen mit Profil-Gamut-Mapping, 300 % TAC und beiden aktiven Spots für gesättigte Grün- und Blautöne; der mittlere ΔE2000 der Vorschau verbessert sich von 1,05 auf 0,93:

![Eingebautes Max-Fidelity-Template](docs/screenshot_template.png)

**Druck- & PDF-Ausgabe** – Druckauflösung, Beschnitt, PDF/X-Standard und End-/Medienformat in Pixel, mm, cm, Zoll und pt; `Export PDF (PDF/X-4)…` schreibt die Druckdatei:

![Druck- & PDF-Ausgabe](docs/screenshot_pdf.png)

## Highlights

- **ICC-basierte Trennung** mit PSO Coated v3 (FOGRA51), PSO Uncoated v3 (FOGRA52) und eciCMYK v2 (FOGRA53) sowie eigenen `.icc`-Profilen (Eingabe und Ausgabe).
- **Aktuelles Gamut-Mapping:** OKLCh **Local-MINDE** nach CSS Color 4 (ΔEOK-JND 0,02, chromareduzierend, farbtontreu) – plus Profil-Intent, perzeptuell und Hard-Clipping im Vergleich.
- **Farbmetrische GCR-Optimierung:** K wird über GCR-Kurve vorgegeben, CMY werden per Gauß-Newton gegen die A2B-Tabellen des Ausgabeprofils gelöst.
- **Selektive Farb-Sliders in OKLCh:** Rot, Orange, Gelb, Grün, Cyan, **Blau**, Violett – je Band Farbton, Sättigung, Helligkeit; weiche Bandgrenzen (Breite + Feather) und globale Regler.
- **Spot-Farbkalibrierung & Pipette:** Eine beliebige Farbe aus dem Bild picken und dann Farbton, Sättigung und Helligkeit in OKLCh anpassen. Jeder Spot bietet zusätzlich **direkten CMYK-Einfluss**: gewichtete C/M/Y/K-Kanal-Shifts in Prozentpunkten für die gematchten Farben, inklusive Live-CMYK/TAC-Anzeige der gepickten Farbe. Optional lassen sich der hellere/dunklere Verlauf und benachbarte Farben über L/C/h-Toleranzen, weichen Auslauf und einen interaktiven Dunkel→Hell-Verlauf (Original vs. Korrektur) einbeziehen; mehrere Spots möglich, wirksam in Vorschau-LUT und exakten Exporten.
- **Fixierte Messpunkte:** Rechtsklick ins Bild heftet eine feste Farbprobe in den Farbraum-Inspektor (nummerierter Marker im Bild, bis zu 12 Fixpunkte). Jeder Fixpunkt zeigt Quell-RGB16/sRGB, CMYK, TAC, OKLCh Ziel/Druck, CIELAB D50, ΔE und ΔE gegenüber dem aktuellen Mauszeiger – live aktualisiert beim Reglerziehen.
- **Templates:** Benannte Einstellungs-Templates (Ein-/Ausgabeprofile, Engine/Intent/Gamut, Hue-Bänder, GCR, Tinte und Spot-Kalibrierungen) im Benutzer-Konfigordner speichern, laden und löschen; Templates sind JSON und lassen sich auch per CLI (`--preset`) laden. Ein eingebautes Template, **PSO Coated v3 · Max Fidelity (Green & Blue)**, ist in jedem Binary enthalten und in der GUI sowie per CLI-Namen wählbar.
- **Tintensteuerung:** TAC-Limit (150–350 %), C/M/Y/K-Shifts, Live-TAC-Balken und harte TAC-Begrenzung.
- **Farbtreue-Messung in Echtzeit:** ΔE2000, ΔEOK, P95, Gamut-Komprimierung, TAC – über die gesamte Vorschau.
- **Farbraum-Inspektor:** Quell-RGB (16 Bit), CMYK, OKLab/OKLCh (Ziel und Druck), CIELAB D50, ΔE – exakt pro Pixel unter dem Mauszeiger, plus fixierte Messpunkte.
- **Ansichten:** Softproof, Split (Original | Drucksimulation), Original, C/M/Y/K-Farbauszüge, Gamut-Warnung, TAC-Heatmap.
- **Zoom & Pan für große Bilder:** Mausrad zoomt um den Cursor, Ziehen schwenkt, `Fit` / `1:1` / `+` / `−`, Tastenkürzel und Doppelklick zum Einpassen; ein hochauflösender Detail-Renderer tastet den sichtbaren Quellbereich in Bildschirmauflösung neu ab und nutzt die gecachten Vorschau-LUTs.
- **Große Bilder:** Dekodierte Quellen werden kompakt gespeichert (RGB8 mit 3 Bytes/Pixel, RGB16 mit 6 Bytes/Pixel) und nicht mehr durch das 512-MiB-Standardlimit des Decoders blockiert; Vorschauen werden mit einem parallelen Flächenfilter verkleinert, Zoom-Details nur für den sichtbaren Bereich gerendert. Exporte laufen in 2-MP-Bändern, sodass ein 597-MP-TIFF (24.120 × 24.735 px) mit ~2 GB Spitzen-RAM statt mit Dutzenden GB konvertiert wird.
- **Export:** 16-Bit- und 8-Bit-CMYK-TIFF (unkomprimiert, mit eingebettetem ICC-Profil; oberhalb 4 GiB automatisch BigTIFF), **druckfertige PDF/X** (PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2002, PDF/X-3:2003, PDF/X-4) mit eingebettetem Output-Intent, TrimBox/BleedBox, wählbarem Überschnitt und wählbarer Druckauflösung, Softproof-PNG und vier Graustufen-Farbauszüge – alle inkrementell mit konstantem Zusatzspeicher geschrieben.
- **Druckgeometrie:** Druckauflösung (Standard 300 dpi) und Überschnitt (Standard 3 mm) einstellen; die App zeigt die Bildgröße in **Pixel, mm, cm, Zoll und Punkten** für Endformat (trim) und Medienformat (Bild + Beschnitt). Der Überschnitt wird durch Wiederholen der Randpixel gefüllt, das Motiv reicht also ohne Neuabtastung über die TrimBox hinaus.
- **Schnelle Vorschau:** 65³-CMYK-LUT (16-Bit-Stützstellen, 2,1 MiB) mit tetraedrischer Interpolation; Exporte rechnen exakt pro Pixel. Vorschau in 1100 px Kantenlänge (~120 ms pro Aktualisierung).
- **Headless-CLI** für Konvertierung, Analyse, Benchmark und Presets.
- **Getestet:** 55 Unit-Tests (Farbmathematik, CIEDE2000-Referenzpaare, Tetraeder-Interpolation, BPC/Gamut-Mapping, GCR-Löser, TAC, Spot-Gewichte/Nachbarverlauf, CMYK-Shifts pro Spot, Template-Roundtrip, klassische TIFF-/BigTIFF-Tags, PDF/X-Identifikation/Boxen/XMP/Output-Intent und Beschnitt-Randwiederholung, RGB8-Speicherung/Resampling, Export-Reihenfolge, CLI-Namen, Zoom-Klemmung, eingebautes Max-Fidelity-Template, Benutzer-Override und CLI-Preset-Auflösung) plus ein End-to-End-CLI-Test.

## Installation

### Fertige Binaries

Im [aktuellen Release](https://github.com/Mangaclub/RGB-to-CMYK-Color-Converter/releases/latest) stehen Archive für alle unterstützten Plattformen bereit. Demo-Bild und ECI-Profile sind in jedes Binary eingebettet; jedes Archiv enthält die ausführbare Datei, `README.md`, `README.de.md` und `LICENSE`.

| Plattform | Archiv | Binary | Voraussetzungen |
|---|---|---|---|
| Windows x64 | `farbkonvertierer-windows-x64.zip` | `farbkonvertierer.exe` | Windows 10+ |
| Linux x64 | `farbkonvertierer-linux-x64.tar.gz` | `farbkonvertierer` | glibc ≥ 2.17, X11 oder Wayland, OpenGL/EGL |
| macOS Apple Silicon | `farbkonvertierer-macos-arm64.tar.gz` | `farbkonvertierer` | macOS ≥ 11 |
| macOS Intel | `farbkonvertierer-macos-x64.tar.gz` | `farbkonvertierer` | macOS ≥ 10.13 |

> **Hinweis zu den Linux-/macOS-Builds:** Das Windows-Binary wird lokal gebaut und getestet. Die Linux- und macOS-Binaries werden von Windows aus cross-kompiliert (Zig / `cargo-zigbuild`, siehe [docs/cross-build.md](docs/cross-build.md)), da keine Linux-/macOS-Testmaschine verfügbar war – sie sind als Komfort-Angebot gedacht und sollten auf der eigenen Distribution/OS-Version getestet werden. Das macOS-ARM64-Binary ist ad-hoc gelinkt-signiert; falls Gatekeeper eine heruntergeladene Kopie blockiert, Quarantäne-Flag entfernen und im Terminal starten:

```bash
chmod +x farbkonvertierer
xattr -dr com.apple.quarantine farbkonvertierer
./farbkonvertierer
```

Unter Linux das Archiv entpacken und `./farbkonvertierer` starten. Das Binary linkt nur gegen glibc (`libc`, `libm`, `libpthread`, `libdl`) und lädt X11/Wayland/EGL/OpenGL zur Laufzeit per `dlopen`; falls nötig, die üblichen Desktop-Pakete der Distribution installieren (`libx11`, `libxkbcommon`, `libwayland-client`, `libegl`/`libgl`).

**Linux und macOS** können natürlich auch nativ aus dem Quellcode gebaut werden (siehe unten).

### Aus dem Quellcode

Voraussetzungen: Rust (stable, Edition 2024; getestet mit 1.99) und Windows, macOS oder Linux mit Desktop für die GUI. Unter Linux werden die üblichen GUI-Bibliotheken benötigt:

```bash
sudo apt-get install -y libgtk-3-dev libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libx11-dev
```

```powershell
git clone https://github.com/Mangaclub/RGB-to-CMYK-Color-Converter.git
cd RGB-to-CMYK-Color-Converter
cargo build --release

# GUI starten (Beispielbild wird automatisch geladen)
.\target\release\farbkonvertierer.exe

# oder systemweit installieren
cargo install --path .
farbkonvertierer        # GUI
farbkonvertierer --help # CLI
```

## Schnellstart

Alle Beispiele funktionieren nach `cargo install --path .` direkt mit `farbkonvertierer`; im Repository alternativ mit `cargo run --release --`:

```powershell
# GUI starten (Beispielbild wird automatisch geladen)
cargo run --release

# Alle CLI-Befehle
cargo run --release -- --help

# Bild analysieren (exakte Stichprobe, ohne LUT)
cargo run --release -- analyze assets\sample.png --blue-hue 8 --blue-chroma 15

# 16-Bit-CMYK-TIFF mit eingebettetem ICC-Profil exportieren
cargo run --release -- convert assets\sample.png -o out_CMYK_16bit.tif --bits 16 --blue-hue 8 --blue-chroma 15

# Druckfertiges PDF/X-4 mit 300 dpi und 3 mm Beschnitt
cargo run --release -- convert assets\sample.png -o druck_PDFX4.pdf --format pdf --pdf-standard pdfx-4 --dpi 300 --bleed-mm 3

# Softproof-PNG und Farbauszüge
cargo run --release -- convert assets\sample.png -o softproof.png
cargo run --release -- convert assets\sample.png -o platten --format plates --bits 8

# Methodenvergleich + LUT-Genauigkeit
cargo run --release -- benchmark

# Gebündelte Profile
cargo run --release -- profiles
```

Das Release-Binary liegt nach `cargo build --release` unter `target\release\farbkonvertierer.exe` (Windows). Ohne Argumente startet die GUI; `--gui` erzwingt sie.

## GUI

Die Oberfläche ist in drei Bereiche geteilt:

- **Links – Steuerung:** Templates, Profile, Engine/Intent/Gamut, selektive Farbkorrektur, Spot-Farbkalibrierung, Schwarzaufbau (GCR), TAC und Tinten-Shifts sowie **Druck- & PDF-Ausgabe** (Auflösung, Beschnitt, PDF/X-Standard, Größe in Pixel/mm/cm/Zoll/pt). Alle Regler sind als Gradient-Slider mit Zahlenfeld, Reset-Pfeil und Doppelklick-Reset umgesetzt; die Farbverläufe zeigen direkt, wohin der Regler die Farbe bewegt.
- **Mitte – Vorschau:** Umschaltbare Ansichten (Softproof, Split, Original, C, M, Y, K, Gamut, TAC) mit Zoom-Leiste und `Pick color`-Pipette über der Canvas. Der Split-Regler lässt sich ziehen; Mausbewegung über dem Bild zeigt ein Fadenkreuz; Rechtsklick fixiert einen Messpunkt.
- **Rechts – Messung:** Kennzahlen der Vorschau (ΔE2000 Ø/P95/Max, ΔEOK Ø, Gamut-Anteil, TAC max/Ø), Farbraum-Inspektor mit Quell-/Softproof-Swatch, CMYK-Balken, fixierte Messpunkte und Methode.

**Bedienung:**

| Aktion | Wirkung |
|---|---|
| **Bild öffnen** / Strg+O / Datei ins Fenster ziehen | Lädt PNG, JPEG, WebP, TIFF, BMP, GIF; EXIF-Orientierung und eingebettetes ICC werden berücksichtigt. |
| **Exportieren ▾** | CMYK-TIFF 16/8 Bit mit ICC, druckfertiges PDF/X (gewählter Standard, Standard 300 dpi, 3 mm Beschnitt), Softproof-PNG, vier Farbauszüge. Läuft im Hintergrund, Status in der Fußleiste. |
| **Druck- & PDF-Ausgabe** | Druckauflösung, Beschnitt pro Seite und PDF/X-Standard (PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2002, PDF/X-3:2003, PDF/X-4) wählen. Das Panel zeigt Endformat und Medienformat (Bild + Beschnitt) in Pixel, mm, cm, Zoll und pt; `Export PDF (…)` schreibt die Druckdatei. |
| **Slider ziehen** | Live-Vorschau: während des Ziehens gedrosselt (~350 ms), nach dem Loslassen sofort. Die Neuberechnung dauert ca. 85 ms für 0,76 Mio. Vorschau-Pixel (1100 px Kantenlänge). |
| **Doppelklick auf Regler / ↺** | Setzt den einzelnen Regler zurück. |
| **Slider zurücksetzen** | Setzt Hue-, GCR-, TAC- und Tintenregler auf Standard (Engine/Profil bleiben). |
| **Mausrad über der Vorschau** | Zoomt um den Cursor (1,25×-Schritte, bis 64× relativ zur Fit-Ansicht). |
| **Ziehen auf der Vorschau** | Schwenkt das gezoomte Bild; der gegriffene Bildpunkt bleibt unter dem Cursor. |
| **Zoom-Leiste** | `−` / `+`, Anzeige in Prozent, `Fit` (0), `1:1` (1, ein Bildpixel pro Bildschirmpixel); Doppelklick auf die Vorschau passt ein. |
| **Rechtsklick auf die Vorschau** | Fixiert die Farbe an diesem Pixel im Farbraum-Inspektor (nummerierter Marker, bis 12 Fixpunkte; `×` entfernt einen, `Clear all` alle). |
| **Pick color** / Esc | Pipettenmodus: Klick auf ein Pixel pickt eine Spot-Farbe; `Re-pick anchor` ersetzt den Anker des gewählten Spots unter Beibehaltung der Anpassungen; Esc bricht ab. |
| **Spot-Kalibrierung** | Farbton-/Sättigungs-/Helligkeitsregler für die gepickte Farbe plus **Direct CMYK influence** mit C/M/Y/K-Shifts (−100…+100 pp), die gewichtet auf alle vom Spot gematchten Farben wirken (vor globalen Tinten-Shifts und TAC-Klemmung). **Include lighter/darker gradient & neighbors** aktiviert L/C/h-Toleranzen und weichen Auslauf, der Dunkel→Hell-Verlauf ist klickbar (Anker verschieben). |
| **Templates** | Template in der Dropdown-Auswahl wählen und `Load` drücken. Eingebaute Templates sind mit `· built-in` markiert und nicht löschbar; Speichern unter gleichem Namen legt eine Benutzerkopie an, die den eingebauten Eintrag überschreibt. Namen eingeben und `Save` schreibt JSON in den Benutzer-Konfigordner; `Delete` löscht Benutzer-Templates nach zweistufiger Bestätigung. |

### Eingebautes Farbtreue-Template: PSO Coated v3 · Max Fidelity (Green & Blue)

Dieses eingebaute Template zielt auf den kleinsten Farbabstand zu PSO Coated v3 (FOGRA51), mit gezielten Hochchroma-Spots für gesättigte Grün- und Blautöne. Es verwendet ICC-Separation (`engine: icc`), relativ farbmetrisch, Profil-Gamut-Mapping, 300 % TAC und keine globalen Tinten-Shifts. Zwei aktive Spot-Kalibrierungen mit `include_neighbors = true` wirken als gezielte Vorkompensation:

| Spot | Anker OKLCh | Bereiche (L / C / h) | Korrektur |
|---|---|---|---|
| Saturated greens (fidelity) | L 0,55 · C 0,20 · h 142,5° | ±0,35 / ±0,085 / ±38°, Feather 0,35 | Chroma −0,02 |
| Saturated blues (fidelity) | L 0,52 · C 0,20 · h 268,0° | ±0,40 / ±0,10 / ±48°, Feather 0,35 | Hue −0,5°, Chroma −0,17, Y −5 pp |

Das enge Chroma-Fenster lässt normale In-Gamut-Blautöne und -Grüntöne (C ≤ 0,10) unberührt und zieht nur hochgesättigte Farben näher an den Proof. Gemessen auf einem 9³-sRGB-Gitter und 88.044 abgetasteten Pixeln des Demo-Bilds (ΔE00, Softproof über A2B + BPC):

| Datensatz / Bereich | Local-MINDE Standard | Profil/Clip Standard | Max-Fidelity-Template |
|---|---:|---:|---:|
| 9³-Gitter, gesamt | 5,493 | 5,009 | **4,947** |
| 9³-Gitter, gesättigte Grüns (n=197) | 8,528 | 6,890 | **6,888** |
| 9³-Gitter, gesättigte Blaus (n=172) | 6,238 | 6,299 | **6,042** (Hue 2,23° → 1,81°) |
| Demo-Bild, gesamt | 1,076 | 1,084 | **1,062** |
| Demo-Bild, gesättigte Grüns (n=1.957) | 10,145 | 8,185 | **8,148** |
| Demo-Bild, gesättigte Blaus (n=66.017) | 0,884 | 0,949 | **0,921** |

CLI: `farbkonvertierer convert input.tif --preset "PSO Coated v3 · Max Fidelity (Green & Blue)" ...` (auch der bereinigte Dateiname `PSO Coated v3 _ Max Fidelity (Green _ Blue)` wird akzeptiert).

### Druckfertiger PDF/X-Export

Das Panel **Druck- & PDF-Ausgabe** und das Export-Menü schreiben ein einseitiges PDF/X mit dem konvertierten CMYK-Bild und dem gewählten Ausgabeprofil als **PDF/X-Output-Intent** (`/DestOutputProfile`, `/N 4`, FOGRA51/52/59 oder eigenes Profil). Unterstützte Standards:

| Standard | PDF-Version | Identifikation | Hinweis |
|---|---|---|---|
| PDF/X-1a:2001 | 1.3 | Info `PDF/X-1:2001` + `PDF/X-1a:2001` | nur CMYK, alte RIPs |
| PDF/X-1a:2003 | 1.4 | Info + XMP | nur CMYK, breit akzeptiert |
| PDF/X-3:2002 | 1.3 | Info `PDF/X-3:2002` | farbmanagedes CMYK |
| PDF/X-3:2003 | 1.4 | Info + XMP | farbmanagedes CMYK |
| PDF/X-4 | 1.6 | XMP `pdfxid:GTS_PDFXVersion` = `PDF/X-4` | Standard; modernes Farbmanagement |

- **Beschnitt:** pro Seite in mm (Standard 3 mm). Die Randpixel werden in den Beschnitt wiederholt, `MediaBox` umfasst Bild + Beschnitt, `BleedBox` entspricht dem Medienformat und `TrimBox` markiert das exakte Bildformat. Bei Beschnitt 0 entfällt `BleedBox`, Trim = Media.
- **Druckauflösung:** Standard 300 dpi; die physische Größe ist `Pixel / dpi`. Panel und CLI-Report zeigen Endformat und Medienformat in Pixel, mm, cm, Zoll und Punkten.
- **Bildkodierung:** 8 Bit `DeviceCMYK` mit FlateDecode; der PDF-Header folgt dem gewählten Standard (1.3/1.4/1.6), und der gesamte Stream wird bandweise ohne Vollbildpuffer geschrieben.
- **Dokument-Metadaten:** Titel (Dateiname oder `--pdf-title`), Creator/Producer, Erstellungs-/Änderungsdatum, `Trapped /False` und XMP-Metadaten für PDF-1.4+-Standards.
- **CLI:** `convert input.png -o print.pdf --format pdf --pdf-standard pdfx-4 --dpi 300 --bleed-mm 3 --pdf-title "Auftrag 1234"`. `--format auto` wählt PDF auch über die Endung `.pdf`. Der `--report`-JSON enthält den `pdf`-Block mit Standard und allen Seitengrößen.

### Zoom & Pan für große Bilder

Große Bilder werden zunächst eingepasst über eine 1100-px-Vorschaubasis angezeigt. Sobald diese über ihre native Auflösung hinaus gestreckt würde, rendert der Viewer nur den sichtbaren Quellbereich in Bildschirmauflösung (maximal 1600 px) mit flächigem Resampling und denselben gecachten CMYK-/Ziel-LUTs. Die Detailtextur wird nach dem Zurruhekommen der Ansicht (bzw. gedrosselt beim Schwenken) aktualisiert und als scharfer Overlay über die Basis gelegt; Softproof, Split (Original vs. Druck), Original sowie Platten-/Gamut-/TAC-Ansichten nutzen denselben Mechanismus. Bei 1:1 oder stärkerem Zoom sieht man daher echte Quelldetails statt einer hochskalierten Vorschau.

### Blautöne gezielt verschieben

Im Abschnitt **Selektive Farbkorrektur** ist standardmäßig das Band **Blau (264°)** ausgewählt:

- **Farbton** (−45°…+45°): positiv → Violett, negativ → Cyan. Die Maske wirkt in OKLCh mit 40° Kern + 25° weichem Auslauf, d. h. Rot/Grün bleiben praktisch unberührt.
- **Sättigung** (−100 %…+100 %) und **Helligkeit** (−25…+25 L-Punkte) wirken nur auf das Band.
- **Bandbreite / Weicher Auslauf** steuern die Selektivität; weitere Bänder (Grün, Cyan, Violett …) lassen sich über die Bandknöpfe kombinieren.

Der Inspektor zeigt live, wie sich OKLCh-Hue, CMYK und ΔE des Pixels ändern. Für den Export stehen dieselben Regler als CLI-Flags bereit (`--blue-hue`, `--blue-chroma`, `--blue-lightness`, `--hue-band green:4,10,-2`, `--band-width`, `--band-feather`).

## Pipeline

```
Quellbild (RGB16, EXIF-rotiert, ICC extrahiert)
        │
        ▼
Quellprofil: exakte Matrix/TRC (sRGB, Display P3, Adobe RGB, ProPhoto, Rec.2020)
             oder ICC (→ ProPhoto-Arbeitsraum)
        │  XYZ D50/D65 → OKLab/OKLCh
        ▼
Hue-selektive Sliders (weiche Bandmasken, global + pro Band)
        │
        ▼
Gamut-Mapping:  OKLCh Local-MINDE  |  Profil-Intent  |  Hard-Clipping
        │
        ▼
Separation:  ICC-B2A (relativ + BPC)  |  GCR-Optimierung (K-Kurve + Gauß-Newton gegen A2B)
        │
        ▼
TAC-Limit + C/M/Y/K-Shifts
        │
        ├──► exakter Export: 16/8-Bit-CMYK-TIFF + ICC | PDF/X (PDF/X-1a/3/4) | Softproof-PNG | Farbauszüge
        └──► Vorschau: 65³-CMYK-LUT + 33³-Ziel-LUT (tetraedrisch) → A2B-Softproof → sRGB
```

### Warum nicht einfach `C = 1 − R`?

Weil RGB additiv und geräteabhängig, CMYK subtraktiv, unterbestimmt und papierspezifisch ist. Naive CMY-/UCR-/GCR-Formeln erreichen im Benchmark 12–14 ΔE00; die ICC-Pipeline liegt bei 4,6–5,7 ΔE00 (je nach Gamut-Strategie) und Local-MINDE reduziert zusätzlich den mittleren Farbtonfehler auf 0,8°. Details, Algorithmen und Quellen stehen in [docs/forschung.md](docs/forschung.md).

## Methodenvergleich (reproduzierbar)

`farbkonvertierer benchmark` testet 13³ = 2.197 sRGB-Stützfarben gegen PSO Coated v3 (FOGRA51); Softproof über A2B + BPC:

| Methode | ΔE00 Ø | ΔE00 P95 | ΔE00 Max | ΔEOK Ø | > JND | TAC max | TAC Ø | Hue Ø |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Classic: naive CMY (K = 0) | 12,45 | 25,50 | 36,44 | 0,0997 | 95,2 % | 300 % | 150 % | 17,5° |
| Classic: UCR | 13,80 | 26,20 | 36,44 | 0,1146 | 96,0 % | 220 % | 135 % | 17,7° |
| Classic: GCR idealized | 12,15 | 25,70 | 36,44 | 0,0975 | 95,0 % | 300 % | 149 % | 17,3° |
| ICC relative + BPC + clipping | **4,61** | **15,25** | **20,41** | 0,0493 | 50,0 % | 295 % | 141 % | 2,0° |
| ICC perceptual (profile intent) | 5,65 | 15,95 | 19,87 | 0,0583 | 64,4 % | 296 % | 140 % | 3,2° |
| **ICC relative + BPC + OKLCh Local-MINDE** | 5,02 | 17,05 | 21,73 | **0,0480** | **49,8 %** | 295 % | **129 %** | **0,8°** |
| GCR-optimized (A2B solver) + Local-MINDE | 5,27 | 17,05 | 21,73 | 0,0506 | 50,2 % | 295 % | **129 %** | 1,0° |

**Interpretation:** Clipping hat den kleinsten mittleren ΔE00, verschiebt aber Farbtöne deutlich stärker. Local-MINDE erhält den Farbton (~0,8° statt 2,0°), spart Tinte (129 % statt 141 %) und ist deshalb Standard. Der GCR-Löser erzeugt bei gleicher TAC einen separaten Schwarzaufbau; auf dem Beispielbild liegt er bei ΔE00 1,55 gegenüber 1,05 der ICC-Engine (Standard-GCR 65 %).

### 3D-LUT-Genauigkeit (Vorschau)

Tetraedrische LUT gegen die exakte Pipeline (2.000 Zufallsfarben, ICC + Local-MINDE):

| Gitter | Knoten | Aufbau | Größe | mittlerer Tintenfehler | max. Fehler |
|---:|---:|---:|---:|---:|---:|
| 17³ | 4.913 | ~1 ms | 38 KiB | 0,25 pp | 15,0 pp |
| 33³ | 35.937 | ~5 ms | 280 KiB | 0,16 pp | 6,3 pp |
| 65³ | 274.625 | ~36 ms | 2.145 KiB | **0,15 pp** | 4,5 pp |

Die Maximalfehler liegen an steilen Gamutgrenzen (z. B. leuchtendes Gelb). Die Vorschau nutzt daher 65³; Exporte rechnen exakt pro Pixel. Grundlage: Luxen (2026), arXiv:2610.00203.

## CLI-Referenz

```text
farbkonvertierer [COMMAND]

convert <INPUT> -o <OUTPUT> [--format auto|tiff|pdf|softproof|plates] [--bits 8|16]
        [--dpi 300] [--pdf-standard pdfx-1a-2001|pdfx-1a-2003|pdfx-3-2002|pdfx-3-2003|pdfx-4]
        [--bleed-mm 3] [--pdf-title TITEL]
        [--report report.json] [--samples 65536] [COMMON]
analyze <INPUT> [--samples 65536] [--json] [COMMON]
benchmark [--profile pso-coated-v3] [--json]
profiles
```

**Gemeinsame Optionen (`COMMON`):**

| Option | Bedeutung |
|---|---|
| `--profile <ID\|PFAD>` | Ausgabeprofil: `pso-coated-v3`, `pso-uncoated-v3`, `ecicmyk-v2` oder `.icc`-Pfad |
| `--input-profile <auto\|srgb\|display-p3\|adobe-rgb\|prophoto\|rec2020\|PFAD>` | Quellprofil; `auto` nutzt eingebettetes ICC, sonst sRGB |
| `--engine icc\|gcr-optimized` | ICC-Trennung oder farbmetrische GCR-Optimierung |
| `--intent perceptual\|relative\|saturation\|absolute` | Rendering-Intent (ICC-Engine; GCR immer relativ) |
| `--gamut oklch\|profile\|clip` | OKLCh Local-MINDE, Profil-Intent oder Hard-Clipping |
| `--preset preset.json` | Einstellungen aus JSON laden (Flags überschreiben) |
| `--tac 300` | TAC-Limit in Prozent (150–350) |
| `--gcr-strength 65 --black-start 10 --black-width 60` | Schwarzaufbau in Prozent |
| `--blue-hue 8 --blue-chroma 15 --blue-lightness -3` | Blauton-Slider |
| `--hue-band green:4,10,-2` | Weiteres Band: `KEY:HUE,CHROMA%,LIGHTNESS` (mehrfach) |
| `--band-width 40 --band-feather 25` | Breite und weicher Auslauf der Bänder |
| `--global-hue 0 --global-chroma 0 --global-lightness 0` | Globale Farbanpassung |
| `--ink-shifts 0,-5,0,3` | C/M/Y/K-Korrektur in Prozentpunkten |

Beispiele:

```powershell
# GCR-optimiert mit stärkerem Schwarzaufbau, 300 % TAC, Blau Richtung Violett
farbkonvertierer convert foto.jpg -o foto_gcr.tif --engine gcr-optimized `
  --gcr-strength 80 --black-start 5 --black-width 70 --tac 300 `
  --blue-hue 6 --blue-chroma 10 --ink-shifts 0,-3,0,2 --report report.json

# Eigenes Profil, perzeptueller Intent, Softproof
farbkonvertierer convert foto.jpg -o proof.png --profile mein_druck.icc --intent perceptual --gamut profile

# JSON-Analyse für CI/Reporting
farbkonvertierer analyze foto.jpg --json --samples 100000 > analyse.json
```

### Preset-Format

`Settings` ist vollständig serde-serialisierbar (`serde_json`). Ein Preset enthält `engine`, `intent`, `gamut`, `output_profile`, `hue` (mit `bands`-Array in der Reihenfolge Rot, Orange, Gelb, Grün, Cyan, Blau, Violett), `ink` und `gcr`. Der GUI-Report bzw. `settings.summary()` zeigt die aktuellen Werte; ein Preset lässt sich aus einem `--report`-JSON übernehmen (`settings`-Objekt).

## Profile, Lizenzen und Danksagung

- **PSO Coated v3 (FOGRA51)**, **PSO Uncoated v3 (FOGRA52)** und **eciCMYK v2 (FOGRA53)** sind © European Color Initiative (ECI), <https://eci.org>, und wurden von dort bezogen. Sie werden hier unverändert als Referenzdruckbedingungen mitgeliefert; für Produktionsdruck sollte das eigene, auf dem konkreten Prozess gemessene Profil geladen werden. Siehe [assets/profiles/README.md](assets/profiles/README.md).
- **moxcms** (pure Rust ICC-Farbmanagement, BSD-3-Clause OR Apache-2.0): <https://github.com/awxkee/moxcms>.
- **eframe/egui** (MIT OR Apache-2.0), **image**, **png**, **rayon**, **rfd**, **clap**, **serde**.
- Der Code dieses Projekts steht unter der MIT-Lizenz (siehe [LICENSE](LICENSE)).

## Projektstruktur

```text
src/
  color.rs       XYZ/CIELAB/OKLab/OKLCh, sRGB/P3/AdobeRGB/ProPhoto/Rec.2020, ΔE2000, ΔEOK, Hue-Masken
  profiles.rs    ECI-Profile (gebündelt), ICC-Laden/Validieren, Profil-Erkennung
  settings.rs    Settings, Engines/Intents/Gamut, Hue-, Ink-, GCR-Regler, Presets
  convert.rs     TransformSet, Pipeline, OKLCh Local-MINDE, BPC, Gauß-Newton-GCR, klassische Verfahren
  templates.rs   Benannte GUI-Templates (Settings + Eingabeprofil), JSON-Persistenz
  lut.rs         CmykLut (16-Bit, integer 8-Bit-Pfad) + FloatLut3, tetraedrische Interpolation
  preview.rs     Vorschau-Renderer: LUTs, Batch-Softproof, Streaming-Kennzahlen
  metrics.rs     Stats + Histogramm-Perzentile
  export.rs      Bandweise Konvertierung, Streaming-TIFF/PDF/X/PNG/Platten-Export, exakte Analyse
  tiff.rs        Streaming-TIFF-6.0-/BigTIFF-Writer für CMYK 8/16 Bit mit ICC-Tag
  pdf.rs         Streaming-PDF/X-Writer (PDF/X-1a/3/4, Output-Intent, Beschnittboxen, XMP)
  image_io.rs    Decoder mit kompakter RGB8-/RGB16-Speicherung, EXIF-Orientierung, ICC-Extraktion, Flächen-Resampling, Streaming-PNG, Demo-Bild
  benchmark.rs   Reproduzierbarer Methoden- und LUT-Vergleich
  gui.rs         eframe/egui-Oberfläche inkl. Gradient-Slider, Zoom/Pan-Viewer, Detail-Rendering, Inspektor
  cli.rs         Clap-CLI (convert, analyze, benchmark, profiles)
  main.rs        GUI- oder CLI-Start
assets/
  sample.png     Synthetisches Testbild (Aurora, Blautöne, Hauttöne, Spektral-/Graukeile)
  profiles/      ECI-ICC-Profile
  templates/     Eingebautes Template-JSON (ins Binary kompiliert)
docs/
  research.md    Recherche, Algorithmen, Benchmarks, Quellen (Englisch)
  forschung.md   Ursprüngliche deutsche Recherche
  screenshot.png, screenshot_blau.png, screenshot_zoom.png, screenshot_template.png, screenshot_pdf.png  GUI-Screenshots
tests/
  cli_smoke.rs   End-to-End-Test der CLI
tools/make_sample.py  Reproduzierbare Erzeugung des Demo-Bilds
```

## Tests und Validierung

```powershell
cargo test
cargo clippy --all-targets
cargo fmt --check
```

- 55 Unit-Tests + 1 CLI-Integrationstest (`tests/cli_smoke.rs`), u. a. OKLab-Referenzwerte, CIEDE2000 nach Sharma et al., Tetraeder-Interpolation (exakt für lineare Funktionen), Eckknoten exakt, Local-MINDE-Restfehler ≤ JND, Blau-Slider vs. Rot, Spot-Gewichte/Nachbarverlauf, CMYK-Kanal-Shifts/Klemmung pro Spot, Template-Roundtrip und Preset-Kompatibilität, eingebautes Max-Fidelity-Template, Benutzer-Override und CLI-Preset-Auflösung, TAC-Grenze, GCR-Farbtreue, klassische TIFF- und BigTIFF-Tags/ICC-Einbettung, PDF/X-Header/Identifikation/XMP/Output-Intent/Boxen und Beschnitt-Randwiederholung, RGB8-Speicherung/Resampling, Export-Reihenfolge, Region-Resampling, Zoom-Klemmung.
- TIFF-Validierung mit Pillow/ImageCms: Modus `CMYK`, Photometric 5, InkSet 1, BitsPerSample 8/16, eingebettetes ICC-Profil (PSO Coated/Uncoated/eciCMYK), laden mit `ImageCms.ImageCmsProfile`.
- PDF/X-Validierung mit pypdf: alle fünf Standards parsen strikt; Header 1.3/1.4/1.6, Info-/XMP-Identifikation, `FOGRA51`-Output-Intent mit eingebettetem ICC (`/N 4`), `MediaBox`/`TrimBox`/`BleedBox`, 8-Bit-`DeviceCMYK`-Bilddaten und Beschnitt-Randwiederholung am Demo-Bild geprüft.
- CLI- und GUI-Export mit dem Beispielbild getestet (16-Bit-CMYK-TIFF, PDF/X-4 mit Beschnitt, Softproof-PNG, vier Platten; GUI-Export im Hintergrund-Thread).
- Großbild-Regressionstest: Ein von Corel exportiertes 24.120 × 24.735-px-RGB8-TIFF (1,79 GB, 596.608.200 Pixel) lässt sich öffnen, analysieren und exportieren; 8-Bit-CMYK-TIFF (2,39 GB) und 16-Bit-BigTIFF (4,78 GB) liefen in ~70 s mit ~2,1 GB Spitzen-Arbeitsspeicher, Vorschau-/Detail-Resampling in 87 ms / 1,8 ms.
- GUI-Funktionstest: Rechtsklick-Fixpunkt mit Marker und Inspektorwerten, Pipetten-Farbwahl, Spot-Farbtonkorrektur (+23° auf ein gepicktes Dunkelblau) mit Hell-/Dunkel-Nachbarverlauf, direkte Spot-CMYK-Shifts (C +35 pp / M −40 pp, Live-Anzeige der gepickten Farbe von 96/77/15/53 % auf 100/37/15/53 %), Template-Speichern/-Laden über die Oberfläche und JSON-Dateien sowie Laden des eingebauten PSO-Coated-v3-Max-Fidelity-Templates (Profile, Spots und Reglerwerte geprüft).

## Mitwirken

Issues und Pull Requests sind willkommen. Vor einem PR bitte lokal ausführen:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Änderungen an Farbmathematik, Gamut-Mapping oder GCR sollten mit einem passenden Benchmark-/Testnachweis kommen; die Methodik steht in [docs/forschung.md](docs/forschung.md).

## Bekannte Grenzen

- Standardprofile ersetzen keine individuelle Druckerkalibrierung; Papier/Prozess müssen zum Profil passen.
- Kein spektrales Modell, keine Sonderfarben, kein Mehrfarben-ICC. Der PDF/X-Export ist eine einzelne vollflächige Bildseite (kein Vektor-Text/Druckmarken); Seitengrößen über dem PDF/X-1/3-Seitenlimit (ca. 5080 mm) brauchen eine kleinere Auflösung oder separate Ausschießscheibe.
- Vorschau ist eine 65³-LUT-Näherung (mittlerer Fehler ~0,15 pp); für farbkritische Einzelfarben sind Inspektor und Export exakt.
- CMYK-Eingabebilder werden vom Decoder nach RGB gewandelt und nicht als CMYK-Quellfarbraum verwaltet.
- Absolute-Intent-Softproof simuliert kein Papierweiß; die Anzeige bewertet relativ zum Medium.
- BPC ist eine genäherte affine XYZ-Kompensation, nicht bitidentisch zu Little CMS.
- Der Vorschau-Renderblock (~120–150 ms bei 0,76 Mio. Pixeln; GCR-Engine etwas mehr) läuft im UI-Thread; die Bedienung bleibt durch Drosselung flüssig, sehr große Bilder sollten über die CLI/den Hintergrund-Export verarbeitet werden.
- Ein dekodiertes Quellbild bleibt geöffnet im RAM (~3 Bytes/Pixel bei RGB8, ~6 Bytes/Pixel bei RGB16; ein 597-MP-RGB8-TIFF braucht ~1,8 GB). Das Laden selbst läuft im UI-Thread und blockiert das Fenster bei solchen Dateien kurz; Exporte schreiben bandweise, benötigen aber temporären Platz für die Ausgabe (CMYK32 = 4 Bytes/Pixel, CMYK64 = 8 Bytes/Pixel).

## Weiterführende Dokumentation

- [docs/research.md](docs/research.md) – ausführliche Recherche (Englisch): ICC, CSS Color 4 Local-MINDE, tetraedrische LUT (Luxen 2026), farbmetrische GCR-Optimierung, BPC-Befund, Zoom-/Detail-Architektur, Bewertung, Quellen.
- [docs/forschung.md](docs/forschung.md) – deutsche Original-Recherche.
- [docs/cross-build.md](docs/cross-build.md) – Cross-Build der Linux-/macOS-Binaries von Windows (Zig / `cargo-zigbuild`, statische Prüfungen, Einschränkungen).
- [README.md](README.md) – vollständige englische Dokumentation (Hauptsprache).
- [assets/profiles/README.md](assets/profiles/README.md) – Herkunft und Nutzung der ECI-Profile.
- `farbkonvertierer benchmark --json` – maschinenlesbarer Methoden- und LUT-Report.
