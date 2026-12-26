# Forschung & Methodik: farbtreue RGB→CMYK-Konvertierung

Stand: Dezember 2026 · Bezug: Farbkonvertierer 0.2 (Rust)

*Englische Fassung: [research.md](research.md).*

## 1. Warum es keine „eine“ RGB→CMYK-Formel gibt

RGB ist ein additives, geräteabhängiges Lichtmodell mit drei Kanälen. CMYK ist ein
subtraktives Vierfarben-Druckmodell: Papier, Farbstoffe, Schichtdicke, Rasterung,
Trocknung und Messbedingungen bestimmen, welche Farbe eine bestimmte Tintenkombination
tatsächlich erzeugt. Die Abbildung ist daher

* **unterbestimmt** (3 Eingabewerte → 4 Ausgabewerte, unendlich viele CMYK-Kombinationen
  können bei idealen Farbstoffen denselben Farbeindruck erzeugen),
* **geräteabhängig** (ein CMYK-Wert hat auf gestrichenem und ungestrichenem Papier
  unterschiedliche Farbe),
* **gamut-begrenzt** (viele leuchtende RGB-Farben sind im Druck nicht darstellbar).

Naive Formeln wie `C = 1 − R, M = 1 − G, Y = 1 − B` oder einfache UCR/GCR-Abzüge sind
deshalb keine farbtreuen Konvertierungen. Im reproduzierbaren Benchmark des Projekts
(2.197 sRGB-Stützfarben, Ausgabe PSO Coated v3/FOGRA51, Softproof über die
A2B-Tabellen des Profils) erreichen sie mittlere Farbabstände von **12–14 ΔE00**;
profilbasierte Verfahren liegen je nach Gamut-Strategie bei **4,6–5,7 ΔE00**.

## 2. Aktueller Stand: Was ist „state of the art“?

### 2.1 ICC-profilbasierte Farbtransformation (Industriestandard)

Die ICC-Spezifikation (ICC.1:2022) beschreibt Profile mit einem geräteunabhängigen
Profilverbindungsraum (PCS, D50-basiert) und mehrdimensionalen LUTs:

* **A2B-Tabellen**: Gerätefarbe (CMYK) → PCS (CIELAB/XYZ) – die „Vorwärtsmessung“ des
  Druckprozesses.
* **B2A-Tabellen**: PCS → Gerätefarbe (CMYK) – die eigentliche Separation.
* **Rendering Intents**: perzeptuell, relativ farbmetrisch, Sättigung, absolut
  farbmetrisch. Jeder Intent kann eigene LUT-Tags (`A2B0/1/2`, `B2A0/1/2`) nutzen.
* **Schwarzpunktkompensation (BPC)**: bildet den Quellschwarzpunkt auf den
  Geräteschwarzpunkt ab, damit Schattenzeichnung erhalten bleibt und der Roundtrip
  schließt.

Für den Druck ist die Verwendung eines **charakterisierten Ausgabeprofils** der
Goldstandard. Das Projekt bündelt daher aktuelle ECI-Profile (ISO 12647-2:2013):

| Profil | Druckbedingung | Charakterisierung | Typische Verwendung |
|---|---|---|---|
| PSO Coated v3 | Premium gestrichenes Papier, Offset | FOGRA51 | Akzidenz-Offset, Standardfall |
| PSO Uncoated v3 | Naturpapier, Offset | FOGRA52 | ungestrichene Papiere |
| eciCMYK v2 | medienneutraler CMYK-Austauschraum | FOGRA53/FOGRA59 | Archivierung, Austausch |

Das ECI-Infoblatt zu PSO Coated v3 dokumentiert die Profilparameter: Schwarzstart
10 %, TAC 300 %, maximales Schwarz 96 %. Diese Werte sind Teil des Profils und werden
von der ICC-Engine automatisch angewandt; die TAC-Obergrenze kann in der Software
zusätzlich verschärft werden.

**Umsetzung:** `moxcms` (pure Rust, ICC-Unterstützung für RGB↔CMYK, 8/16/f32) liefert
die B2A/A2B-Transformationen; die Farbmathematik (OKLab/OKLCh, Gamut-Mapping,
Orientierung, Slider) liegt in eigenem Rust-Code.

### 2.2 Gamut-Mapping: OKLCh Local-MINDE (CSS Color 4)

Harte Kanalbegrenzung („Clipping“) ist einfach, verschiebt aber Farbton und Helligkeit
und erzeugt an Gamutgrenzen sichtbare Kanten. Der aktuelle W3C-Standard **CSS Color 4**
definiert ein perzeptuelles Gamut-Mapping in **OKLCh** (OKLab, Björn Ottosson 2020):

1. Liegt die Farbe im Zielgamut, bleibt sie unverändert.
2. Sonst wird die Chroma bei konstantem `L` und `H` binär reduziert, bis die
   Rückabbildung in den Zielraum innerhalb der **JND von ΔEOK ≤ 0,02** liegt.
3. Die Suche verwendet ε = 0,0001; das Ergebnis ist die geclippte Farbe an der
   größten noch akzeptablen Chroma.

Dieses „Local-MINDE“-Verfahren erhält Farbton und Helligkeit deutlich besser als
Clipping. Der Preis ist eine etwas stärkere Chromareduktion bei weit außerhalb des
Gamuts liegenden Farben.

**Anpassung für ICC-Druckprofile:** Ein Ausgabeprofil ist kein exakter mathematischer
Gamut. Die In-Gamut-Prüfung wird deshalb über den Profil-Roundtrip
`PCS → B2A → A2B → PCS` mit BPC gemessen. In tiefen Schatten ist der Roundtrip-Fehler
profilbedingt größer; die Schwelle wird daher auf
`max(0,02, Fehler des Neutralpunkts + 0,004)` angehoben. Der Neutralpunkt ist damit
immer zulässig, und die Abbildung bleibt über den gesamten Helligkeitsbereich stetig.
Ohne diese Anpassung kann Local-MINDE in dunklen, gesättigten Bereichen sprunghaft
auf einen neutralen Schwarzaufbau zurückfallen.

**Benchmark-Ergebnis (sRGB-Würfel, 13³ = 2.197 Punkte, PSO Coated v3):**

| Verfahren | ΔE00 Ø | ΔE00 P95 | ΔEOK Ø | mittl. Hue-Fehler | TAC Ø |
|---|---:|---:|---:|---:|---:|
| ICC relativ + BPC + Hard-Clipping | 4,61 | 15,25 | 0,0493 | 2,0° | 141 % |
| ICC perzeptuell (Profil-Intent) | 5,65 | 15,95 | 0,0583 | 3,2° | 140 % |
| **ICC relativ + BPC + OKLCh Local-MINDE** | 5,02 | 17,05 | 0,0480 | **0,8°** | **129 %** |
| GCR-optimiert + Local-MINDE | 5,27 | 17,05 | 0,0506 | 1,0° | 129 % |

Local-MINDE hat einen um 50 % geringeren mittleren Farbtonfehler als Clipping, spart
Tinte und ist deshalb die Standardeinstellung. Clipping bleibt als Option verfügbar,
wenn der minimale ΔE2000 im Vordergrund steht.

### 2.3 Tetraedrische 3D-LUT (Luxen 2026)

Die aktuelle Arbeit *„Implementation Note 2: Approximating a Smooth Three-Dimensional
Function on a Coarse Lattice“* (Dennis Luxen, arXiv:2610.00203, September 2026)
beschreibt die effiziente Approximation einer glatten 3D-Funktion – ausdrücklich am
Beispiel RGB→CMYK:

* Gitter mit `n` Zellen pro Achse (`17³` Knoten = 38 KiB bei 16-Bit-Werten),
* **tetraedrische Interpolation** (6 Tetraeder pro Würfel, 4 Stützwerte),
* 16-Bit-Stützstellen, exakte Wiedergabe von Weiß und Schwarz,
* für 8-Bit-Eingaben ein rein ganzzahliger Pfad ohne Division und ohne Fließkomma.

**Umsetzung im Projekt:**

* `CmykLut`: 16-Bit-Stützstellen, 65³-Gitter (274.625 Knoten, 2,1 MiB) für die
  Vorschau; 8-Bit-Lookup mit 12-Bit-Gewichten, 32-Bit-Zwischenwerten und exakter
  Endpunktabbildung (0 und 255 landen auf Eckknoten); `sample_f32` für 16-Bit-Pfade.
* `FloatLut3`: 33³-LUT für den OKLab-Zielwert der Vorschau (glatte Funktion).
* Die Vorschau transformiert alle CMYK-Pixel gebündelt über den A2B-Pfad; Exporte
  rechnen exakt pro Pixel (keine LUT-Näherung).

**Gemessene Genauigkeit** gegen die exakte Pipeline (2.000 Zufallsfarben, Standard-
Pipeline ICC relativ + OKLCh Local-MINDE, 4 Kanäle):

| Gitter | Knoten | Aufbau | Größe | mittlerer Tintenfehler | max. Fehler |
|---:|---:|---:|---:|---:|---:|
| 17³ | 4.913 | ~1,2 ms | 38 KiB | 0,25 Prozentpunkte | 15,0 pp |
| 33³ | 35.937 | ~5,2 ms | 280 KiB | 0,16 pp | 6,3 pp |
| 65³ | 274.625 | ~36 ms | 2.145 KiB | **0,15 pp** | 4,5 pp |

Der Mittelwert ist sehr klein; die Maximalfehler treten an steilen Gamutgrenzen auf
(z. B. leuchtendes Gelb, wo Local-MINDE die Chroma stark reduziert). Deshalb nutzt die
Vorschau 65³ und der Export die exakte Pixelpipeline.

### 2.4 Farbmetrische GCR-Optimierung (eigene Hybrid-Methode)

Klassisches GCR/UCR ersetzt einen Teil des Grauanteils durch Schwarz, arbeitet aber
auf idealisierten CMY-Werten und ist für reale Druckfarben nicht farbtreu. Die
GCR-Optimierung des Projekts verwendet das ICC-Profil als **Vorwärtsmodell**:

1. Das Ausgabeprofil liefert eine farbmetrische Startlösung `CMYK0` (B2A, relativ).
2. Aus der Helligkeit der Zielfarbe wird ein Grauanteil `g = 1 − max(R,G,B)` und
   daraus ein Ziel-K nach der GCR-Kurve bestimmt:
   `K = Stärke · smoothstep(Start, Start+Breite, g) · g`.
3. Für festes `K` werden `C,M,Y` per **Gauß-Newton** (3×3-Jacobimatrix aus
   Profil-A2B-Auswertungen, OKLab-Fehler, Schrittbegrenzung, Backtracking) so gelöst,
   dass das Profil die Zielfarbe wiedergibt.
4. Scheitert die Lösung (z. B. zu hohes K für eine gesättigte Farbe), wird ein
   mittleres K versucht; andernfalls wird auf die farbmetrische ICC-Startlösung
   zurückgefallen. Damit ist die Engine nie schlechter als die ICC-Trennung.

Die Engine ist relativ farbmetrisch + BPC + OKLCh Local-MINDE und zeigt, wie sich
GCR-Stärke, Schwarzstart und Schwarzbreite auf Farbtreue und Tintenmenge auswirken.
Benchmark: Der mittlere TAC liegt bei beiden Local-MINDE-Varianten bei 129 %
(gegenüber 141 % bei Clipping), das mittlere ΔE00 bei 5,27 für GCR-Optimierung und
5,02 für die reine ICC-Engine. Auf dem Beispielbild sinkt der mittlere TAC leicht
(188 % → 186 %), der mittlere ΔE00 steigt von 1,05 auf 1,55 (Standard-GCR 65 %).

### 2.5 Wahrnehmungsgerechte Farb-Sliders in OKLCh

Farbtonverschiebungen nur für z. B. Blautöne sind in RGB/HSB nicht sauber trennbar:
HSL-Hue ist nicht perzeptuell gleichmäßig, Bandgrenzen erzeugen Sprünge, und
Sättigungsänderungen verschieben den empfundenen Farbton. Die Sliders arbeiten
deshalb in **OKLCh** mit

* zirkulärer Hue-Distanz,
* festem Kern `Width` und weichem `smoothstep`-Auslauf `Feather` (Standard 40°/25°),
* additiver Überlagerung mehrerer Bänder (Rot, Orange, Gelb, Grün, Cyan, Blau,
  Violett),
* Farbton-, Chroma- und Helligkeitsreglern pro Band sowie global.

Beispiel: Eine Verschiebung des Blau-Bandes um +19° verändert das mittlere OKLCh-Hue
der blauen Pixel um +19°, während Rot/Grün unberührt bleiben (Unit-Test
`blue_hue_slider_only_moves_blue_band`). Die Slider-Wirkung wird vor dem
Gamut-Mapping angewandt; die Farbtreue-Kennzahlen beziehen sich auf die angepasste
Zielfarbe.

### 2.6 Farbtreue-Bewertung und Softproof

* **CIEDE2000** (Sharma/Wu/Dalal 2005, mit Referenz-Testpaaren geprüft) als
  wahrnehmungsnahes Farbabstandsmaß.
* **ΔEOK** (Euklid in OKLab) für Gamut-Mapping und JND-Vergleiche.
* **Softproof**: CMYK → A2B → ProPhoto-Arbeitsraum (D50) → OKLab → sRGB-Display.
* **TAC** (Total Area Coverage) wird pro Pixel überwacht und durch das TAC-Limit
  hart begrenzt (CMY werden proportional reduziert, K bleibt erhalten).
* **Gamut-Warnung** markiert Pixel mit ΔEOK > 0,02 gegen die angepasste Zielfarbe.

#### Schwarzpunktkompensation für das CMYK-Vorwärtsmodell

Ein wichtiger Befund der Entwicklung: `moxcms` wendet für CMYK-Quellen keine
automatische BPC an. Ohne BPC bildet die relative B2A-Tabelle PCS-Schwarz auf den
Medienschwarzpunkt ab, die A2B-Rückabbildung liefert aber nicht wieder PCS-Schwarz
(bei PSO Coated v3 z. B. ein dunkles Grau statt 0). Lokales Gamut-Mapping hielt
dadurch Schatten fälschlich für „außerhalb des Gamuts“ und zog sie auf Neutral.

Die Software misst deshalb den Medienschwarzpunkt `BP` (Farbe des maximalen
Schwarzaufbaus über A2B) und wendet BPC symmetrisch an:

* Vorwärts: `P' = BP + P · (W − BP) / W` vor der B2A-Trennung (nur relativ
  farbmetrisch; nicht bei perzeptuell/Sättigung/absolut).
* Rückwärts: `P' = (P − BP) · W / (W − BP)` nach A2B für Softproof und
  Vorwärtsmodell.

Damit schließt der Roundtrip im Schattenraum, die Grauachse bleibt stabil und
Local-MINDE springt nicht mehr auf reines K.

### 2.7 Zoom & Pan für große Bilder: bedarfsgesteuertes Detail-Rendering

Große Bilder lassen sich nicht bei jeder Sliderbewegung in voller Auflösung
rendern, ohne die Interaktivität zu verlieren. Der Viewer kombiniert daher zwei
Ebenen:

1. **Fit-Vorschau:** Das Quellbild wird einmalig mit dem parallelen Flächenfilter
   (`resample_region`) auf eine Vorschaubasis mit maximal 1100 px Kantenlänge
   herunterskaliert (`make_preview_base`). Die 65³-CMYK-LUT und die 33³-Ziel-LUT
   werden pro Einstellungssatz einmal gebaut und in `PreviewLuts` gecacht; der
   Vollbild-Render nutzt diese LUTs und dauert bei 0,76 Mio. Pixeln etwa 85 ms
   (ICC-Engine).
2. **Detail-Overlay:** Der Ansichtszustand besteht aus einem Zoomfaktor relativ zur
   Fit-Ansicht und einem normalisierten Bildmittelpunkt. Zoom und Mittelpunkt werden
   so geklemmt, dass das Bild die Canvas auf Achsen, die größer als der Viewport
   sind, stets ausfüllt; Mausrad-Zoom hält den Bildpunkt unter dem Cursor fest
   (`anchored_zoom_center`). Sobald die Vorschaubasis über ihre native Auflösung
   hinaus gestreckt würde (und die Quelle mehr Pixel als die Vorschaubasis hat),
   wird der sichtbare Bildbereich aus der vollauflösenden Quelle gerendert:
   * das sichtbare Rechteck wird in normalisierte Bildkoordinaten und dann in
     ganzzahlige Quellpixelgrenzen umgerechnet,
   * die Zieltexturgröße folgt der physischen Anzeigegröße des Ausschnitts,
     begrenzt auf 1600 px pro Achse und auf die Ausschnittsgröße selbst,
   * `resample_region` extrahiert den Ausschnitt mit parallelem Box-Flächenfilter
     direkt aus dem kompakten 8- oder 16-Bit-Quellpuffer (keine vollauflösende Zwischenallokation).
     Ganzzahlige Partitionsgrenzen garantieren lückenlose Abdeckung; bei 1:1 ist
     die Abbildung eine exakte Kopie,
   * der Ausschnitt wird mit denselben gecachten LUTs konvertiert
     (`render_preview_with_luts`); Proof-, Original- und Zusatztexturen
     (Platten/Gamut/TAC) entstehen für den Ausschnitt,
   * die Detailtextur wird an ihrer exakten normalisierten Region als Overlay
     gezeichnet und bleibt beim Schwenken deckungsgleich; im Split-View wird sie
     korrekt komponiert (Proof vollständig, Original links geclippt),
   * das Rendern ist entprellt: sofort nach ~80 ms Ruhe, beim Ziehen auf ~300 ms
     gedrosselt. Während der Interaktion bleibt die Basistextur sichtbar; veraltete
     Detailtexturen sind geometrisch korrekt und werden ersetzt, sobald die neue
     fertig ist.
3. **Koordinaten und Inspektor:** Die Zeiger-zu-Pixel-Abbildung nutzt stets das
   volle Bildrechteck, transformiert mit demselben Zoom-/Mittelpunktzustand –
   unabhängig davon, welche Textur gerade angezeigt wird. Der Inspektor liefert
   daher auch beim Zoomen und Schwenken exakte Quell- und CMYK-Werte in
   Vollauflösung.

**Gemessene Resampling-Kosten** (Release-Build, Entwicklungsrechner,
8000 × 6000 RGB16-Quelle, Ausgabe 1122 × 842): 12 ms für die gesamte Bildregion;
ein 5400 × 4050-Ausschnitt braucht 3,9 ms, ein 2200 × 1650-Ausschnitt 1,1 ms. Die
Pixelkonvertierung des Details liegt in derselben Größenordnung wie ein
Vollbild-Render (~0,9 Mio. Pixel mit gecachten LUTs).

**Tests:** `resample_region_identity_and_area_average` prüft exakte 1:1-Kopien,
Flächenmittelung und Klemmung; `rgb8_source_roundtrips_and_downscales_exactly`
prüft die kompakte RGB8-Speicherung, exakte Skalierung nach RGB16 und 8-Bit-
Flächenmittelung; `zoom_center_is_clamped_to_image_bounds` und
`anchored_zoom_keeps_pointer_target_fixed` prüfen die Ansichtstransformation.

### 2.8 Große Druckbilder: kompakte Speicherung, Band-Streaming und BigTIFF

Druckdaten sind häufig mehrere hundert Megapixel groß. Ein von Corel exportiertes
RGB8-TIFF mit 24.120 × 24.735 px ist 1,79 GB groß (596.608.200 Pixel) und wurde
vom 512-MiB-Standardlimit des `image`-Decoders abgewiesen. Drei Änderungen machen
solche Dateien ohne Verlust an Farbgenauigkeit nutzbar:

1. **Kompakte Quellspeicherung:** `SourceImage` hält 8-Bit-Quellen als flaches
   RGB8 (`Vec<u8>`, 3 Bytes/Pixel) und 16-Bit-/Float-Quellen als flaches RGB16
   (`Vec<u16>`, 6 Bytes/Pixel). Das Dekodieren nutzt `DynamicImage::into_rgb8()`
   bzw. `into_rgb16()`, was bei RGB/RGBA gleicher Tiefe ohne Kopie bleibt; die
   frühere bedingungslose RGB16-Konvertierung (samt kopiertem `Vec<[u16; 3]>`)
   entfällt. Der Decoder läuft mit `ImageReader::no_limits()` statt der 512-MiB-
   Grenze; EXIF-Orientierung und ICC-Extraktion bleiben unverändert. Die
   Zugriffsmethoden (`pixel16`, `pixel_f32`, `pixel_u8_at`) liefern dieselben
   Werte wie zuvor: 8-Bit-Wert `v` entspricht `v * 257` in RGB16 und `v / 255`
   in Float.
2. **Export in 2-MP-Bändern:** `export.rs` durchläuft die Quelle in horizontalen
   Bändern von höchstens 2.097.152 Pixeln (`bands`). Jedes Band wird zu Float-RGB
   expandiert, parallel nach CMYK8 oder CMYK16 konvertiert, in die Tintenstatistik
   übernommen und sofort geschrieben:
   * `CmykTiffWriter` streamt den CMYK-TIFF-Streifen (klassisches TIFF, solange
     es unter 4 GiB passt);
   * `PngStream` kapselt den `StreamWriter` der `png`-Crate, der Rohscanlines mit
     konstantem Speicher annimmt – für Softproof-RGB und die vier Graustufenplatten;
   * es ist nur ein Band (plus Proof-/Platten-Puffer) gleichzeitig aktiv; die
     vollständig dekodierte Quelle bleibt für GUI/Detail-Viewer im RAM.
   Oberhalb 4 GiB (z. B. 16-Bit-CMYK bei 596 MP = 4,77 GB) schreibt
   `CmykTiffWriter` automatisch BigTIFF (Magic 43, 8-Byte-Offsets, `LONG8` für
   Strip-Offsets/-Counts); klassische TIFFs behalten ihr bisheriges Tag-Layout.
3. **Messung am 597-MP-Corel-TIFF (Windows-Release, 11 GB freier RAM):**
   * Dekodieren + Vorschaubasis (1073 × 1100): Laden 0,9 s, Flächenvorschau 87 ms,
     1200 × 800-Detailausschnitt 1,8 ms;
   * CMYK-TIFF-Export 8 Bit (2,39 GB): 60,3 s Konvertierung, 69,6 s gesamt,
     Spitzen-Arbeitsspeicher 1,95 GB;
   * CMYK-TIFF 16 Bit als BigTIFF (4,78 GB): 59,7 s Konvertierung, 69,1 s gesamt,
     Spitzen-Arbeitsspeicher 2,11 GB;
   * beide Ausgabedateien wurden strukturell geprüft (Breite/Höhe, 4 Kanäle,
     Photometric 5, Strip-Offset + Byteanzahl = Dateigröße; BigTIFF-Tags 273/279
     mit Typ `LONG8`).

**Tests:** `cmyk_bigtiff_has_long8_offsets_and_streams_pixels` prüft BigTIFF-Header,
`LONG8`-Strip-Tags, ICC-Offset und gestreamte Pixelreihenfolge;
`export_tiff_and_softproof_orders_pixels` deckt gestreamte TIFF-/PNG-/Platten-
Ausgaben am synthetischen Bild ab; die klassischen TIFF-Tests in `tiff.rs`
bestätigen das bisherige IFD-Layout. Zusätzlich wurde der Großbild-Export am
597-MP-Bild sowie ein 6-MP-Multi-Band-PNG-/Platten-Export mit Pillow validiert.

### 2.9 Fixierte Messpunkte, Spot-Kalibrierung und Templates

* **Fixierte Messpunkte:** Ein Rechtsklick auf die Canvas tastet den exakten
  Quellpixel ab (`Image::pixel_f32`), durchläuft die vollständige
  `Converter::report`-Pipeline und speichert das Ergebnis als nummerierten Pin
  (bis 12). Pins werden bei jeder Änderung des Converters neu berechnet
  (Slider, Template laden, Profilwechsel), sodass CMYK-, OKLCh-, CIELAB- und
  ΔE-Werte stets zu den aktuellen Einstellungen passen; der Inspektor zeigt
  zusätzlich den Softproof-ΔE zwischen Pin und Mauszeigerpixel.
* **Pipette und Spot-Kalibrierung:** Die Pipette übernimmt den
  OKLCh-Anker `(L, C, h)` aus `TransformSet::source_to_oklab`. Ein
  `SpotAdjust` matcht Farben gegen diesen Anker in OKLCh – entweder eng im
  Einzelfarbmodus (L ±0,025, C ±0,025, h ±4°) oder optional als
  Hell-/Dunkel-Verlauf mit Nachbarzone (frei wählbare L/C/h-Halbbieten und
  weicher Auslauf per `smoothstep`). Das Gewicht wird auf der unveränderten
  Quellfarbe berechnet, die Korrektur (`ΔL`, multiplikative Chroma, `Δh`) nach
  den bestehenden Hue-Bändern angewendet; überlappende Spots addieren sich. Die
  Verlaufvorschau rendert 40 Schattierungen von `L-ΔL` bis `L+ΔL` zweimal
  (Original und Spot-Korrektur); ein Klick auf eine Schattierung setzt den
  Anker dorthin. Alle Änderungen laufen über `Settings::apply_color`, sodass
  65³-Vorschau-LUT, 33³-Ziel-LUT, Detail-Overlays, Inspektor und exakte
  Streaming-Exporte dieselbe Farbmathematik nutzen. Bei nahezu neutralen
  Farben (`C < 0,02`) wird der Farbton nicht bewertet, um zufällige
  Hue-Zuordnungen zu vermeiden.
* **Direktes CMYK pro Spot:** Jeder `SpotAdjust` trägt zusätzlich
  `cmyk: [f32; 4]` Kanal-Shifts in Prozentpunkten (−100…+100) sowie optional
  die gepickte Quell-RGB für eine Live-CMYK-Anzeige.
  `Settings::apply_spot_cmyk` addiert dasselbe weiche Spot-Gewicht direkt
  nach Separation/GCR und vor den globalen Tinten-Shifts und der
  TAC-Klemmung auf die Tintenkanäle; so bleibt das harte TAC-Limit
  garantiert und die Tintenkorrektur verläuft über Nachbarn dennoch weich.
  Die Live-CMYK/TAC-Anzeige der Pipette und die Zahl aktiver Spots (auch
  reiner CMYK-Spots) folgen dem aktuellen `Converter::report`.
* **Templates:** Ein Template ist ein JSON-Wrapper um `Settings` plus
  Eingabeprofil-Auswahl (`Auto`, Schlüssel eines eingebauten RGB-Raums oder
  Pfad eines eigenen ICC-Profils). Die Dateien liegen im Plattform-Konfigordner
  (`%APPDATA%\Farbkonvertierer\templates`,
  `~/Library/Application Support/Farbkonvertierer/templates` bzw.
  `~/.config/farbkonvertierer/templates`; überschreibbar über
  `FARBKONVERTIERER_TEMPLATES_DIR`). Namen werden vor der Verwendung als
  Dateiname bereinigt, das Laden normalisiert alle Felder, und
  `Settings::load_preset` akzeptiert den Wrapper ebenfalls, sodass die CLI
  (`--preset`) GUI-Templates direkt laden kann. Eingebaute Templates werden
  per `include_str!` ins Binary kompiliert (`BUNDLED_TEMPLATES`), über
  `bundled_templates()` gelistet und in der GUI mit den Benutzer-Templates
  gemischt (ein Benutzer-Template gleichen Namens überschreibt den
  eingebauten Eintrag; eingebaute Templates sind nicht löschbar).
  `load_template_entry` lädt beide Quellen, `load_preset_or_bundled` erlaubt
  der CLI zusätzlich einen eingebauten Template-Namen bzw. dessen bereinigten
  Dateinamen.
* **Eingebautes Max-Fidelity-Template (`PSO Coated v3 · Max Fidelity (Green &
  Blue)`):** Basis sind ICC-Separation, relativ farbmetrisch, Profil-Gamut-
  Mapping, 300 % TAC und keine globalen Tinten-Shifts. Zwei aktive
  Hochchroma-Spot-Kalibrierungen mit Nachbarzone wirken als gezielte
  Vorkompensation: Grün mit Anker OKLCh (L 0,55, C 0,20, h 142,5°), Bereiche
  L ±0,35 / C ±0,085 / h ±38°, Feather 0,35, Chroma −0,02; Blau mit Anker
  (0,52, 0,20, 268,0°), L ±0,40 / C ±0,10 / h ±48°, Feather 0,35, Hue −0,5°,
  Chroma −0,17 und Y −5 pp. Die engen Chroma-Bereiche lassen normale
  In-Gamut-Blautöne/-Grüntöne (C ≤ 0,10) unberührt und ziehen nur
  hochgesättigte Farben näher an den Proof. Die Parameter wurden durch eine
  Gitter-/Bildsuche mit ΔE00-Mittelwert und Hue-Fehler-Penalty gefunden und am
  Demo-Bild validiert (Softproof über A2B + BPC): Auf einem 9³-sRGB-Gitter
  sinkt der mittlere ΔE00 von 5,009 (Profil/Clip) bzw. 5,493 (Local-MINDE) auf
  4,947; gesättigte Blaus von 6,299 auf 6,042 ΔE00 (Hue 2,23° → 1,81°) und
  Grüns von 6,890 auf 6,888 ΔE00 (Local-MINDE 8,528). Auf 88.044 abgetasteten
  Demo-Bildpixeln beträgt der mittlere ΔE00 1,062 gegenüber 1,084
  (Profil/Clip) und 1,076 (Local-MINDE); Grüns verbessern sich von 8,185 auf
  8,148 ΔE00 (Local-MINDE 10,145), Blaus von 0,949 auf 0,921 ΔE00
  (Local-MINDE 0,884).

**Tests:** `spot_calibration_matches_anchor_and_optional_gradient`,
`spot_fields_are_normalized`, `spot_cmyk_shifts_are_weighted_and_clamped`,
`spot_calibration_changes_picked_color_only` und
`spot_cmyk_shift_changes_ink_of_picked_color_only` prüfen Anker-Matching,
Nachbarverlauf, CMYK-Kanal-Shifts, Klemmung und den Converter-Pfad;
`template_roundtrip_preserves_settings_and_input`,
`plain_preset_json_can_be_loaded_as_template`,
`template_names_are_sanitized`,
`bundled_max_fidelity_template_targets_pso_coated_v3`,
`builtin_template_name_works_as_cli_preset` und
`user_template_overrides_builtin_with_same_name` decken Persistenz, das
eingebaute Template, CLI-Preset-Auflösung und Benutzer-Overrides ab.

### 2.10 Druckfertiger PDF/X-Export, Beschnitt und Druckmaße

* **Standards:** `PdfStandard` umfasst PDF/X-1a:2001 (PDF 1.3), PDF/X-1a:2003
  (PDF 1.4), PDF/X-3:2002 (1.3), PDF/X-3:2003 (1.4) und PDF/X-4 (1.6).
  Header-Version, Info-Einträge `GTS_PDFXVersion`/`GTS_PDFXConformance` (für
  X-1a/X-3), XMP `pdfxid:GTS_PDFXVersion` (PDF 1.4+ und Pflicht für PDF/X-4)
  sowie `Trapped /False` folgen dem gewählten Standard.
* **Farbe:** Die Seite enthält ein 8-Bit-`DeviceCMYK`-Bild-XObject mit
  FlateDecode (zeilenweises Streaming, konstanter Speicher). Die Bytes des
  Ausgabeprofils liegen als ICC-Stream (`/N 4`) im `OutputIntent`
  (`/S /GTS_PDFX`) mit `OutputConditionIdentifier` FOGRA51 (PSO Coated v3),
  FOGRA52 (PSO Uncoated v3), FOGRA59 (eciCMYK v2) oder einem aus dem Namen
  erkannten FOGRA-Code ("Custom" sonst).
* **Seitengeometrie:** `PageInfo` berechnet End- und Medienformat aus
  Pixelgröße und DPI (`Pixel / dpi`, umgerechnet in mm/cm/Zoll/pt). Bei
  Beschnitt > 0 werden `bleed_px = ceil(bleed_mm / 25,4 * dpi)` Pixel pro
  Seite ergänzt (mindestens der gewünschte Beschnitt); die Randpixel werden in den Beschnitt wiederholt, sodass das
  Motiv die gesamte MediaBox bedeckt. `MediaBox` ist das Medienformat,
  `BleedBox` entspricht Media und `TrimBox` markiert das exakte Quellbild; bei
  Beschnitt 0 entfällt `BleedBox`. `PageInfo::compute` lehnt nicht-positive
  Maße, DPI außerhalb 1–10000 und Beschnitt außerhalb 0–50 mm ab und meldet
  Überläufe.
* **PDF-Struktur:** handgeschriebenes Minimal-PDF mit Katalog, Seitenbaum,
  einer Seite, Content-Stream (`q W 0 0 H 0 0 cm /Im0 Do Q`), indirekten
  Stream-Längen, OutputIntent, Info-Dictionary, optionalen XMP-Metadaten,
  Querverweistabelle und deterministischer `/ID`; keine Schriften, keine
  Transparenz, keine aktiven Inhalte – die Restriktionen von PDF/X-1a/3 sind
  erfüllt.
* **Verifikation:** Alle fünf Standards wurden per CLI mit dem Demo-Bild
  erzeugt und mit pypdf strikt geparst: Header 1.3/1.4/1.6, Info-/XMP-
  Identifikation, `FOGRA51`-OutputIntent mit 2.195.228-Byte-`/N 4`-ICC, Boxen,
  8.963.136 dekomprimierte Bildbytes für 1.872 × 1.197 × 4 sowie
  Beschnitt-Randwiederholung an allen vier Seiten bestätigt.

**Tests:** `pdf::tests::standards_map_to_versions_and_identifiers`,
`page_info_reports_common_units_and_bleed`,
`output_condition_detects_fogra_profiles`,
`timestamps_use_pdf_and_xmp_formats`, `text_strings_escape_or_use_utf16` und
`export::tests::pdf_export_writes_pdfx_structure_and_edge_bleed` decken
Standardzuordnung, Einheitenumrechnung, OutputIntent, xref-Offsets,
Stream-Dekompression und Beschnittpixel ab.

## 3. Grenzen und Ausblick

* Die Profile sind standardisierte Referenzdruckbedingungen, nicht die individuelle
  kalibrierte Druckmaschine des Anwenders. Für Produktionsdruck sollte das eigene,
  auf dem konkreten Papier/Prozess gemessene ICC-Profil geladen werden.
* Kein spektrales Farbmodell (Kubelka-Munk/Neugebauer) und keine Ink-Cost-Optimierung;
  TAC und Kanal-Shifts sind heuristisch.
* BPC ist eine genäherte affine XYZ-Kompensation, nicht bitidentisch zu Little CMS.
* OKLCh Local-MINDE ist für Bildschirmgamuts entworfen; die hier verwendete
  profilbasierte In-Gamut-Prüfung mit angepasster Schwellenlogik ist eine
  ingenieurmäßige Erweiterung, kein normiertes ICC-Verfahren.
* Die Vorschau nutzt eine 65³-LUT (Näherung); für farbkritische Einzelfarben sind
  Inspektor und Export exakt.
* Der absolute Intent wird in der Softproof-Anzeige nicht als Papierweiß-Simulation
  dargestellt; die Anzeige bewertet die gedruckte Farbe relativ zum Medium.
* Keine Sonderfarben, kein Mehrfarben-ICC (> 4 Kanäle), keine
  CMYK-Eingabefarbraumverwaltung (CMYK-Bilder werden vom Decoder nach RGB
  gewandelt). Der PDF/X-Export ist eine einzelne vollflächige Bildseite pro
  Dokument (kein Vektor-Text, keine Druckmarken); Seitengrößen über dem
  PDF/X-1/3-Seitenlimit (~5080 mm) brauchen eine kleinere Auflösung oder eine
  separate Ausschießscheibe.
* Die dekodierte Quelle bleibt geöffnet im Speicher (~3 Bytes/Pixel RGB8, ~6 Bytes/Pixel
  RGB16); das Laden sehr großer Dateien blockiert die GUI kurz, da synchron dekodiert
  wird. Exporte laufen bandweise und benötigen daher Platz auf der Zielplatte
  (CMYK32 = 4 Bytes/Pixel, CMYK64 = 8 Bytes/Pixel), kommen aber selbst bei 597 MP mit
  ~2 GB Arbeitsspeicher aus. BigTIFF wird automatisch verwendet, sobald ein TIFF
  größer als 4 GiB wird.
* Mögliche nächste Schritte: spektrale Separation, ICC-v4-PRMG, CAM16-UCS als
  Vergleichsraum, neuronale Restfehlerkorrektur für sehr grobe Profile,
  mehrseitige Ausschießscheiben und Druckmarken.

## 4. Quellen

1. **ICC.1:2022** – Image technology colour management – Architecture, profile
   format, and data structure. International Color Consortium.
   <https://www.color.org/specification/ICC.1-2022-05.pdf>
2. **W3C CSS Color Module Level 4** – §13 Gamut Mapping / OKLab / OKLCh.
   <https://www.w3.org/TR/css-color-4/#css-gamut-mapping>
3. **Björn Ottosson (2020)** – A perceptual color space for image processing.
   <https://bottosson.github.io/posts/oklab/>
4. **Dennis Luxen (2026)** – Implementation Note 2: Approximating a Smooth
   Three-Dimensional Function on a Coarse Lattice. arXiv:2610.00203.
   <https://arxiv.org/abs/2610.00203> · DOI: 10.48550/arXiv.2610.00203
5. **Gaurav Sharma, Wencheng Wu, Edul N. Dalal (2005)** – The CIEDE2000
   color-difference formula: Implementation notes, supplementary test data, and
   mathematical observations. Color Research & Application 30(1), 21–30.
   DOI: 10.1002/col.20070
6. **European Color Initiative (ECI)** – ICC-Profile: PSO Coated v3 (FOGRA51),
   PSO Uncoated v3 (FOGRA52), eciCMYK v2 (FOGRA53/FOGRA59).
   <https://eci.org>
7. **ISO 12647-2:2013** – Graphic technology – Process control for the production of
   half-tone colour separations, proof and production prints – Part 2: Offset
   lithographic processes.
8. **moxcms** – Pure-Rust ICC color management library (Version 0.9.3).
   <https://crates.io/crates/moxcms> · <https://github.com/awxkee/moxcms>
9. **Muragul Muratbekova et al. (2025)** – Color Models in Image Processing: A Review
   and Experimental Comparison. arXiv:2510.00584. (Kontext zu perzeptuellen
   Farbmodellen und HS*-Familien.)
10. **Little CMS** – Open Source Color Management Engine (Referenz für
    BPC-Implementierungen). <https://www.littlecms.com/>
11. **ECI-Infoblatt PSO Coated v3** – Profilparameter (Schwarzstart 10 %, TAC 300 %,
    max. Schwarz 96 %), © 2015 European Color Initiative.
12. **ISO 15930** – Graphic technology – Prepress digital data exchange using
    PDF – Teile 1, 4, 6 und 7: PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2003 und
    PDF/X-4.
