# RGB to CMYK Color Converter

**Farbkonvertierer** – color-faithful RGB → CMYK conversion in Rust – real ICC profiles, OKLab/OKLCh gamut mapping, colorimetric GCR optimization, tetrahedral 3D LUTs, hue-selective color sliders and a crisp zoom/pan viewer for large images.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024%20edition-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey.svg)](#installation)
[![Release](https://img.shields.io/github/v/release/Mangaclub/RGB-to-CMYK-Color-Converter?label=release)](https://github.com/Mangaclub/RGB-to-CMYK-Color-Converter/releases/latest)

*English is the primary language of the application and documentation. A German overview is available in [README.de.md](README.de.md); the original German research notes live in [docs/forschung.md](docs/forschung.md).*

![Farbkonvertierer GUI](docs/screenshot.png)

## Screenshots

**Softproof with live metrics and color space inspector** – PSO Coated v3 (FOGRA51), OKLCh Local-MINDE, 65³ LUT, 0.76 M preview pixels:

![Farbkonvertierer GUI – Softproof](docs/screenshot.png)

**Hue-selective blue correction in the split view** – left original, right print simulation; the blue band was shifted by +17° toward violet (target hue 245.0°), other bands stay unchanged:

![Blue hue slider in split view](docs/screenshot_blau.png)

**Zoom & pan at 100 %** – one image pixel per screen pixel; the visible region is re-rendered at native source resolution on demand:

![Zoom and pan at 100 %](docs/screenshot_zoom.png)

**Built-in PSO Coated v3 max-fidelity template** – loaded from the template dropdown with profile gamut mapping, 300 % TAC and both saturated green/blue spots active; preview mean ΔE2000 improves from 1.05 to 0.93:

![Built-in max-fidelity template](docs/screenshot_template.png)

**Print & PDF output** – print resolution, bleed, PDF/X standard and trim/media sizes in pixels, mm, cm, inch and points; `Export PDF (PDF/X-4)…` writes the print-ready file:

![Print & PDF output panel](docs/screenshot_pdf.png)

## Highlights

- **ICC-based separation** with PSO Coated v3 (FOGRA51), PSO Uncoated v3 (FOGRA52) and eciCMYK v2 (FOGRA53), plus custom input/output `.icc` profiles.
- **Up-to-date gamut mapping:** OKLCh **Local-MINDE** per CSS Color 4 (ΔEOK JND 0.02, chroma-reducing, hue-preserving) – with profile intent, perceptual and hard clipping for comparison.
- **Colorimetric GCR optimization:** K follows a GCR curve and CMY is solved by Gauss-Newton against the output profile's A2B tables.
- **Selective OKLCh color sliders:** red, orange, yellow, green, cyan, **blue**, violet – hue, saturation and lightness per band, with soft band edges and global controls.
- **Spot color calibration & eyedropper:** pick any color from the image, then adjust its hue, saturation and lightness in OKLCh. Each spot also provides **direct CMYK influence**: weighted C/M/Y/K channel shifts in percentage points for the matched colors, with a live CMYK/TAC readout for the picked color. Optionally include the lighter/darker gradient and neighboring colors via L/C/h tolerances, soft feather and an interactive dark→light ramp (original vs. corrected); multiple spots are supported and apply in both the preview LUT and exact exports.
- **Pinned measurement points:** right-click the image to pin a fixed color sample in the Color Space Inspector (numbered marker on the image, up to 12 pins). Each pin shows source RGB16/sRGB, CMYK, TAC, OKLCh target/print, CIELAB D50, ΔE and its ΔE against the current pointer, updated live while moving sliders.
- **Templates:** save, load and delete named settings templates (input/output profiles, engine/intent/gamut, hue bands, GCR, ink and spot calibrations) in the user config folder; templates are JSON and also loadable by the CLI via `--preset`. A built-in template, **PSO Coated v3 · Max Fidelity (Green & Blue)**, ships with every binary and can be selected in the GUI or passed to the CLI by name.
- **Ink control:** TAC limit (150–350 %), C/M/Y/K shifts, live TAC bar and hard TAC clamp.
- **Real-time fidelity metrics:** ΔE2000, ΔEOK, P95, gamut compression and TAC over the whole preview.
- **Color space inspector:** source RGB (16 bit), CMYK, OKLab/OKLCh (target and print), CIELAB D50, ΔE – exact per pixel under the cursor, plus pinned measurement points.
- **Views:** Softproof, Split (Original | print simulation), Original, C/M/Y/K plates, Gamut warning, TAC heatmap.
- **Zoom & pan for large images:** mouse wheel zoom around the cursor, drag to pan, `Fit` / `1:1` / `+` / `−` buttons, keyboard shortcuts and double-click to fit. A high-resolution detail renderer re-samples the visible source region at screen resolution and reuses the preview LUTs, so zooming into multi-megapixel images stays sharp.
- **Large images:** decoded sources are stored compactly (RGB8 at 3 bytes/px, RGB16 at 6 bytes/px) without the decoder's 512 MiB default limit; previews are downsampled with a parallel area filter and zoom detail is rendered only for the visible region. Exports stream in 2 MP bands, so a 597 MP TIFF (24,120 × 24,735 px) converts with ~2 GB peak RAM instead of tens of GB.
- **Export:** 16-bit and 8-bit CMYK TIFF (uncompressed, with embedded ICC profile; automatically BigTIFF above 4 GiB), **print-ready PDF/X** (PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2002, PDF/X-3:2003, PDF/X-4) with embedded output intent, TrimBox/BleedBox, selectable bleed and print resolution, soft-proof PNG and four grayscale ink plates, all written incrementally with constant extra memory.
- **Print geometry:** pick print resolution (default 300 dpi) and bleed (default 3 mm); the app shows the image size in **pixels, mm, cm, inches and points** for trim and media (image + bleed) dimensions. Bleed is filled by replicating the edge pixels, so the artwork extends beyond the trim box without resampling.
- **Fast preview:** 65³ CMYK LUT (16-bit nodes, 2.1 MiB) with tetrahedral interpolation; exports compute exact per-pixel values. 1100 px preview refreshed in ~85 ms for 0.76 M pixels; detail regions render from the full-resolution source.
- **Headless CLI** for conversion, analysis, benchmarking and presets.
- **Tested:** 55 unit tests (color math, CIEDE2000 reference pairs, tetrahedral interpolation, BPC/gamut mapping, GCR solver, TAC, spot weights/gradient neighbors, per-spot CMYK shifts, template round-trip, classic TIFF/BigTIFF tags, PDF/X identification/boxes/XMP/output intent and bleed edge replication, RGB8 storage/resampling, export order, CLI names, zoom clamping, built-in max-fidelity template, user override and CLI preset resolution) plus one end-to-end CLI test.

## Installation

### Prebuilt binaries

Archives for all supported platforms are attached to the [latest release](https://github.com/Mangaclub/RGB-to-CMYK-Color-Converter/releases/latest). The demo image and ECI profiles are embedded in every binary; each archive contains the executable, `README.md`, `README.de.md` and `LICENSE`.

| Platform | Archive | Binary | Requirements |
|---|---|---|---|
| Windows x64 | `farbkonvertierer-windows-x64.zip` | `farbkonvertierer.exe` | Windows 10+ |
| Linux x64 | `farbkonvertierer-linux-x64.tar.gz` | `farbkonvertierer` | glibc ≥ 2.17, X11 or Wayland, OpenGL/EGL |
| macOS Apple Silicon | `farbkonvertierer-macos-arm64.tar.gz` | `farbkonvertierer` | macOS ≥ 11 |
| macOS Intel | `farbkonvertierer-macos-x64.tar.gz` | `farbkonvertierer` | macOS ≥ 10.13 |

> **Note on the Linux/macOS builds:** The Windows binary is built and tested locally. The Linux and macOS binaries are cross-compiled from Windows (Zig / `cargo-zigbuild`, see [docs/cross-build.md](docs/cross-build.md)) because no Linux or macOS test machine was available — they are provided as a convenience and may need testing on your distribution/OS version. The macOS ARM64 binary is ad-hoc linker-signed; if Gatekeeper blocks a downloaded copy, clear the quarantine flag and run it from a terminal:

```bash
chmod +x farbkonvertierer
xattr -dr com.apple.quarantine farbkonvertierer
./farbkonvertierer
```

On Linux, extract the archive and run `./farbkonvertierer`. The binary links only against glibc (`libc`, `libm`, `libpthread`, `libdl`) and loads X11/Wayland/EGL/OpenGL through `dlopen` at runtime; install your distribution's usual desktop packages (`libx11`, `libxkbcommon`, `libwayland-client`, `libegl`/`libgl`) if they are missing.

**Linux and macOS** can of course also be built natively from source (see below).

### From source

Prerequisites: Rust (stable, edition 2024; tested with 1.99) and Windows, macOS or Linux with a desktop for the GUI. On Linux the usual GUI libraries are required:

```bash
sudo apt-get install -y libgtk-3-dev libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libx11-dev
```

```powershell
git clone https://github.com/Mangaclub/RGB-to-CMYK-Color-Converter.git
cd RGB-to-CMYK-Color-Converter
cargo build --release

# Start the GUI (sample image loads automatically)
.\target\release\farbkonvertierer.exe

# Or install system-wide
cargo install --path .
farbkonvertierer        # GUI
farbkonvertierer --help # CLI
```

## Quick start

All examples work directly with `farbkonvertierer` after `cargo install --path .`; inside the repository use `cargo run --release --` instead:

```powershell
# Start the GUI (sample image loads automatically)
cargo run --release

# All CLI commands
cargo run --release -- --help

# Analyze an image (exact sample, no LUT)
cargo run --release -- analyze assets\sample.png --blue-hue 8 --blue-chroma 15

# Export a 16-bit CMYK TIFF with embedded ICC profile
cargo run --release -- convert assets\sample.png -o out_CMYK_16bit.tif --bits 16 --blue-hue 8 --blue-chroma 15

# Print-ready PDF/X-4 with 300 dpi and 3 mm bleed
cargo run --release -- convert assets\sample.png -o druck_PDFX4.pdf --format pdf --pdf-standard pdfx-4 --dpi 300 --bleed-mm 3

# Soft-proof PNG and ink plates
cargo run --release -- convert assets\sample.png -o softproof.png
cargo run --release -- convert assets\sample.png -o plates --format plates --bits 8

# Method comparison + LUT accuracy
cargo run --release -- benchmark

# Bundled profiles
cargo run --release -- profiles
```

The release binary is located at `target\release\farbkonvertierer.exe` (Windows). Without arguments the GUI starts; `--gui` forces it.

## GUI

The interface is split into three areas:

- **Left – controls:** templates, profiles, engine/intent/gamut, selective color correction, spot color calibration, black generation (GCR), TAC and ink shifts, and **Print & PDF output** (resolution, bleed, PDF/X standard, size in pixels/mm/cm/inch/pt). All sliders are gradient sliders with a numeric field, reset arrow and double-click reset; the gradients show directly where the slider moves the color.
- **Center – preview:** switchable views (Softproof, Split, Original, C, M, Y, K, Gamut, TAC) with a zoom toolbar and the `Pick color` eyedropper above the canvas. The split divider can be dragged; hovering over the image shows a crosshair; right-click pins a measurement point.
- **Right – measurement:** preview metrics (ΔE2000 mean/P95/max, ΔEOK mean, gamut share, TAC max/mean), color space inspector with source/soft-proof swatches, CMYK bars, pinned measurement points and method summary.

**Controls:**

| Action | Effect |
|---|---|
| **Open image** / Ctrl+O / drop a file onto the window | Loads PNG, JPEG, WebP, TIFF, BMP, GIF; EXIF orientation and embedded ICC are honored. |
| **Export ▾** | CMYK TIFF 16/8-bit with ICC, print-ready PDF/X (selected standard, 300 dpi default, 3 mm bleed default), soft-proof PNG, four ink plates. Runs in the background with status in the footer. |
| **Print & PDF output** | Set print resolution, bleed per side and the PDF/X standard (PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2002, PDF/X-3:2003, PDF/X-4). The panel lists trim and media (image + bleed) sizes in pixels, mm, cm, inch and points; `Export PDF (…)` writes the print-ready file. |
| **Drag slider** | Live preview: throttled while dragging (~350 ms), immediate after release. The full preview takes ~85 ms for 0.76 M preview pixels (1100 px edge length). |
| **Double-click control / ↺** | Resets the individual control. |
| **Reset sliders** | Resets hue, GCR, TAC and ink controls to defaults (engine/profile stay). |
| **Mouse wheel over canvas** | Zooms around the cursor (1.25× steps, up to 64× relative to fit). |
| **Drag on canvas** | Pans the zoomed image; the point under the cursor stays fixed while dragging. |
| **Zoom toolbar** | `−` / `+`, current display percentage, `Fit` (0), `1:1` (1, one image pixel per physical screen pixel). Double-click the canvas to fit. |
| **Right-click on canvas** | Pins the fixed color at that pixel in the Color Space Inspector (numbered marker, up to 12 pins; `×` removes one, `Clear all` removes all). |
| **Pick color** / Esc | Eyedropper mode: click a pixel to pick a spot color; `Re-pick anchor` replaces the selected spot's anchor while keeping its adjustments; Esc cancels. |
| **Spot calibration** | Hue/saturation/lightness sliders for the picked color, plus **Direct CMYK influence** with C/M/Y/K shifts (−100…+100 pp) applied to every color matched by the spot (weighted, before global ink shifts and TAC clamp). Enable **Include lighter/darker gradient & neighbors** to set L/C/h tolerances and soft feather, and click the dark→light ramp to move the anchor. |
| **Templates** | Choose a template in the dropdown and press `Load`. Built-in templates are marked `· built-in` and cannot be deleted; saving under the same name creates a user copy that overrides the built-in entry. Name a template and press `Save` to write it as JSON in the user config directory; `Delete` removes user templates after a two-step confirmation. |

### Built-in fidelity template: PSO Coated v3 · Max Fidelity (Green & Blue)

This built-in template targets the smallest color difference to PSO Coated v3 (FOGRA51), with dedicated high-chroma spots for saturated greens and blues. It uses ICC separation (`engine: icc`), relative colorimetric intent, profile gamut mapping, a 300 % TAC limit and no global ink shifts. Two enabled spot calibrations with `include_neighbors = true` apply targeted pre-compensation:

| Spot | Anchor OKLCh | Ranges (L / C / h) | Correction |
|---|---|---|---|
| Saturated greens (fidelity) | L 0.55 · C 0.20 · h 142.5° | ±0.35 / ±0.085 / ±38°, feather 0.35 | chroma −0.02 |
| Saturated blues (fidelity) | L 0.52 · C 0.20 · h 268.0° | ±0.40 / ±0.10 / ±48°, feather 0.35 | hue −0.5°, chroma −0.17, Y −5 pp |

The narrow chroma window keeps normal in-gamut blues and greens (C ≤ 0.10) untouched while pulling highly saturated colors closer to the proof. Measured on a 9³ sRGB grid and on 88,044 sampled pixels of the demo image (ΔE00, soft proof via A2B + BPC):

| Dataset / region | Local-MINDE default | Profile/Clip default | Max Fidelity template |
|---|---:|---:|---:|
| 9³ grid, all | 5.493 | 5.009 | **4.947** |
| 9³ grid, saturated greens (n=197) | 8.528 | 6.890 | **6.888** |
| 9³ grid, saturated blues (n=172) | 6.238 | 6.299 | **6.042** (hue 2.23° → 1.81°) |
| Demo image, all | 1.076 | 1.084 | **1.062** |
| Demo image, saturated greens (n=1,957) | 10.145 | 8.185 | **8.148** |
| Demo image, saturated blues (n=66,017) | 0.884 | 0.949 | **0.921** |

CLI: `farbkonvertierer convert input.tif --preset "PSO Coated v3 · Max Fidelity (Green & Blue)" ...` (the sanitized file name `PSO Coated v3 _ Max Fidelity (Green _ Blue)` is also accepted).

### Print-ready PDF/X export

The **Print & PDF output** panel and the Export menu write a single-page PDF/X with the converted CMYK image and the selected output profile embedded as **PDF/X output intent** (`/DestOutputProfile`, `/N 4`, FOGRA51/52/59 or a custom profile). Supported standards:

| Standard | PDF version | Identification | Notes |
|---|---|---|---|
| PDF/X-1a:2001 | 1.3 | Info `PDF/X-1:2001` + `PDF/X-1a:2001` | CMYK only, legacy RIPs |
| PDF/X-1a:2003 | 1.4 | Info + XMP | CMYK only, widely accepted |
| PDF/X-3:2002 | 1.3 | Info `PDF/X-3:2002` | Color-managed CMYK |
| PDF/X-3:2003 | 1.4 | Info + XMP | Color-managed CMYK |
| PDF/X-4 | 1.6 | XMP `pdfxid:GTS_PDFXVersion` = `PDF/X-4` | Default; modern color management |

- **Bleed:** set per side in mm (default 3 mm). The edge pixels are replicated into the bleed, `MediaBox` covers image + bleed, `BleedBox` equals media and `TrimBox` marks the exact image area. With bleed 0, `BleedBox` is omitted and trim equals media.
- **Print resolution:** default 300 dpi; physical size is `pixels / dpi`. The panel and the CLI report show both trim and media dimensions in pixels, mm, cm, inches and points.
- **Image encoding:** 8-bit `DeviceCMYK` with FlateDecode; the PDF header follows the selected standard (1.3/1.4/1.6), and the whole stream is written band-wise without a full-frame buffer.
- **Document metadata:** title (source file name or `--pdf-title`), creator/producer, creation/modification date, `Trapped /False`, and XMP metadata for PDF 1.4+ standards.
- **CLI:** `convert input.png -o print.pdf --format pdf --pdf-standard pdfx-4 --dpi 300 --bleed-mm 3 --pdf-title "Job 1234"`. `--format auto` also selects PDF by `.pdf` extension. The `--report` JSON includes the `pdf` block with the standard and all page dimensions.

### Zoom & pan for large images

Large images are first shown fitted to the viewport using a 1100 px preview base. As soon as the base preview would be stretched beyond its native resolution, the viewer renders only the visible source region at screen resolution (capped at 1600 px) with an area-averaging resampler and the same cached CMYK/target LUTs. The detail texture is refreshed after the view settles (or throttled while panning) and composited as a crisp overlay over the base texture; the soft-proof, split (original vs. print), original and plate/gamut/TAC views all use the same mechanism. Inspecting large images at 1:1 or higher therefore shows real source detail, not an upscaled thumbnail.

### Shifting blues specifically

In **Selective color correction** the **Blue (264°)** band is selected by default:

- **Hue** (−45°…+45°): positive → violet, negative → cyan. The mask operates in OKLCh with a 40° core + 25° soft feather, so red/green stay practically untouched.
- **Saturation** (−100 %…+100 %) and **Lightness** (−25…+25 L points) only affect the band.
- **Band width / Soft feather** control selectivity; additional bands (green, cyan, violet …) can be combined via the band buttons.

The inspector shows live how OKLCh hue, CMYK and ΔE of the pixel change. The same controls are available as CLI flags for exports (`--blue-hue`, `--blue-chroma`, `--blue-lightness`, `--hue-band green:4,10,-2`, `--band-width`, `--band-feather`).

## Pipeline

```
Source image (RGB16, EXIF-rotated, ICC extracted)
        │
        ▼
Source profile: exact matrix/TRC (sRGB, Display P3, Adobe RGB, ProPhoto, Rec.2020)
                or ICC (→ ProPhoto working space)
        │  XYZ D50/D65 → OKLab/OKLCh
        ▼
Hue-selective sliders (soft band masks, global + per band)
        │
        ▼
Gamut mapping:  OKLCh Local-MINDE  |  profile intent  |  hard clipping
        │
        ▼
Separation:  ICC B2A (relative + BPC)  |  GCR optimization (K curve + Gauss-Newton against A2B)
        │
        ▼
TAC limit + C/M/Y/K shifts
        │
        ├──► exact export: 16/8-bit CMYK TIFF + ICC | PDF/X (PDF/X-1a/3/4) | soft-proof PNG | ink plates
        └──► preview: 65³ CMYK LUT + 33³ target LUT (tetrahedral) → A2B soft proof → sRGB
```

### Why not just `C = 1 − R`?

Because RGB is additive and device-dependent, while CMYK is subtractive, underdetermined and paper-specific. Naive CMY/UCR/GCR formulas reach 12–14 ΔE00 in the benchmark; the ICC pipeline lands at 4.6–5.7 ΔE00 (depending on the gamut strategy), and Local-MINDE additionally reduces the mean hue error to 0.8°. Details, algorithms and sources are in [docs/research.md](docs/research.md) (German: [docs/forschung.md](docs/forschung.md)).

## Method comparison (reproducible)

`farbkonvertierer benchmark` tests 13³ = 2,197 sRGB reference colors against PSO Coated v3 (FOGRA51); soft proof via A2B + BPC:

| Method | ΔE00 mean | ΔE00 P95 | ΔE00 max | ΔEOK mean | > JND | TAC max | TAC mean | Hue mean |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Classic: naive CMY (K = 0) | 12.45 | 25.50 | 36.44 | 0.0997 | 95.2 % | 300 % | 150 % | 17.5° |
| Classic: UCR | 13.80 | 26.20 | 36.44 | 0.1146 | 96.0 % | 220 % | 135 % | 17.7° |
| Classic: GCR idealized | 12.15 | 25.70 | 36.44 | 0.0975 | 95.0 % | 300 % | 149 % | 17.3° |
| ICC relative + BPC + clipping | **4.61** | **15.25** | **20.41** | 0.0493 | 50.0 % | 295 % | 141 % | 2.0° |
| ICC perceptual (profile intent) | 5.65 | 15.95 | 19.87 | 0.0583 | 64.4 % | 296 % | 140 % | 3.2° |
| **ICC relative + BPC + OKLCh Local-MINDE** | 5.02 | 17.05 | 21.73 | **0.0480** | **49.8 %** | 295 % | **129 %** | **0.8°** |
| GCR optimization + Local-MINDE | 5.27 | 17.05 | 21.73 | 0.0506 | 50.2 % | 295 % | **129 %** | 1.0° |

**Interpretation:** clipping has the lowest mean ΔE00 but shifts hues much more. Local-MINDE preserves hue (~0.8° instead of 2.0°), saves ink (129 % instead of 141 %) and is therefore the default. The GCR solver builds a separate black generation at the same TAC; on the sample image it lands at ΔE00 1.55 versus 1.05 for the ICC engine (default GCR 65 %).

### 3D LUT accuracy (preview)

Tetrahedral LUT against the exact pipeline (2,000 random colors, ICC + Local-MINDE):

| Grid | Nodes | Build | Size | Mean ink error | Max error |
|---:|---:|---:|---:|---:|---:|
| 17³ | 4,913 | ~1 ms | 38 KiB | 0.25 pp | 15.0 pp |
| 33³ | 35,937 | ~5 ms | 280 KiB | 0.16 pp | 6.3 pp |
| 65³ | 274,625 | ~36 ms | 2,145 KiB | **0.15 pp** | 4.5 pp |

Maximum errors occur at steep gamut boundaries (e.g. vivid yellow). The preview therefore uses 65³; exports compute exact per-pixel values. Basis: Luxen (2026), arXiv:2610.00203.

## CLI reference

```text
farbkonvertierer [COMMAND]

convert <INPUT> -o <OUTPUT> [--format auto|tiff|pdf|softproof|plates] [--bits 8|16]
        [--dpi 300] [--pdf-standard pdfx-1a-2001|pdfx-1a-2003|pdfx-3-2002|pdfx-3-2003|pdfx-4]
        [--bleed-mm 3] [--pdf-title TITLE]
        [--report report.json] [--samples 65536] [COMMON]
analyze <INPUT> [--samples 65536] [--json] [COMMON]
benchmark [--profile pso-coated-v3] [--json]
profiles
```

**Common options (`COMMON`):**

| Option | Meaning |
|---|---|
| `--profile <ID\|PATH>` | Output profile: `pso-coated-v3`, `pso-uncoated-v3`, `ecicmyk-v2` or `.icc` path |
| `--input-profile <auto\|srgb\|display-p3\|adobe-rgb\|prophoto\|rec2020\|PATH>` | Source profile; `auto` uses embedded ICC, otherwise sRGB |
| `--engine icc\|gcr-optimized` | ICC separation or colorimetric GCR optimization |
| `--intent perceptual\|relative\|saturation\|absolute` | Rendering intent (ICC engine; GCR is always relative) |
| `--gamut oklch\|profile\|clip` | OKLCh Local-MINDE, profile intent or hard clipping |
| `--preset preset.json` | Load settings from JSON (flags override) |
| `--tac 300` | TAC limit in percent (150–350) |
| `--gcr-strength 65 --black-start 10 --black-width 60` | Black generation in percent |
| `--blue-hue 8 --blue-chroma 15 --blue-lightness -3` | Blue tone sliders |
| `--hue-band green:4,10,-2` | Additional band: `KEY:HUE,CHROMA%,LIGHTNESS` (repeatable) |
| `--band-width 40 --band-feather 25` | Band core width and soft feather |
| `--global-hue 0 --global-chroma 0 --global-lightness 0` | Global color adjustment |
| `--ink-shifts 0,-5,0,3` | C/M/Y/K correction in percentage points |

Examples:

```powershell
# GCR-optimized with stronger black generation, 300 % TAC, blue toward violet
farbkonvertierer convert foto.jpg -o foto_gcr.tif --engine gcr-optimized `
  --gcr-strength 80 --black-start 5 --black-width 70 --tac 300 `
  --blue-hue 6 --blue-chroma 10 --ink-shifts 0,-3,0,2 --report report.json

# Custom profile, perceptual intent, soft proof
farbkonvertierer convert foto.jpg -o proof.png --profile my_press.icc --intent perceptual --gamut profile

# JSON analysis for CI/reporting
farbkonvertierer analyze foto.jpg --json --samples 100000 > analysis.json
```

### Preset format

`Settings` is fully serde-serializable (`serde_json`). A preset contains `engine`, `intent`, `gamut`, `output_profile`, `hue` (with a `bands` array in the order Red, Orange, Yellow, Green, Cyan, Blue, Violet), `ink` and `gcr`. The CLI report / `settings.summary()` shows the current values; a preset can be taken from a `--report` JSON (`settings` object).

## Profiles, licenses and acknowledgements

- **PSO Coated v3 (FOGRA51)**, **PSO Uncoated v3 (FOGRA52)** and **eciCMYK v2 (FOGRA53)** are © European Color Initiative (ECI), <https://eci.org>, and were obtained from there. They are bundled unmodified as reference printing conditions; for production printing, load the profile measured for your actual process. See [assets/profiles/README.md](assets/profiles/README.md).
- **moxcms** (pure Rust ICC color management, BSD-3-Clause OR Apache-2.0): <https://github.com/awxkee/moxcms>.
- **eframe/egui** (MIT OR Apache-2.0), **image**, **png**, **rayon**, **rfd**, **clap**, **serde**.
- The code of this project is licensed under the MIT License (see [LICENSE](LICENSE)).

## Project structure

```text
src/
  color.rs       XYZ/CIELAB/OKLab/OKLCh, sRGB/P3/AdobeRGB/ProPhoto/Rec.2020, ΔE2000, ΔEOK, hue masks
  profiles.rs    ECI profiles (bundled), ICC loading/validation, profile detection
  settings.rs    Settings, engines/intents/gamut, hue, ink and GCR sliders, presets
  convert.rs     TransformSet, pipeline, OKLCh Local-MINDE, BPC, Gauss-Newton GCR, classic methods
  templates.rs   Named GUI templates (settings + input selection), JSON persistence
  lut.rs         CmykLut (16-bit, integer 8-bit path) + FloatLut3, tetrahedral interpolation
  preview.rs     Preview renderer: reusable LUTs, batch soft proof, streaming metrics
  metrics.rs     Stats + histogram percentiles
  export.rs      Banded conversion, streaming TIFF/PDF/X/PNG/plates export, exact analysis
  tiff.rs        Streaming TIFF 6.0 / BigTIFF writer for CMYK 8/16-bit with ICC tag
  pdf.rs         Streaming PDF/X writer (PDF/X-1a/3/4, output intent, bleed boxes, XMP)
  image_io.rs    Decoder with compact RGB8/RGB16 storage, EXIF orientation, ICC extraction, area resampling, streaming PNG, demo image
  benchmark.rs   Reproducible method and LUT comparison
  gui.rs         eframe/egui UI incl. gradient sliders, zoom/pan viewer, detail rendering, inspector
  cli.rs         Clap CLI (convert, analyze, benchmark, profiles)
  main.rs        GUI or CLI entry point
assets/
  sample.png     Synthetic test image (aurora, blues, skin tones, spectral/gray wedges)
  profiles/      ECI ICC profiles
  templates/     Built-in template JSON (compiled into the binary)
docs/
  research.md    Research, algorithms, benchmarks, sources (English)
  forschung.md   Original German research notes
  cross-build.md Notes on cross-compiling Linux/macOS binaries from Windows
  screenshot.png, screenshot_blau.png, screenshot_zoom.png, screenshot_template.png, screenshot_pdf.png  GUI screenshots
tests/
  cli_smoke.rs   End-to-end CLI test
tools/make_sample.py  Reproducible demo image generator
```

## Tests and validation

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

- 55 unit tests + 1 CLI integration test (`tests/cli_smoke.rs`), including OKLab reference values, CIEDE2000 per Sharma et al., tetrahedral interpolation (exact for linear functions), exact corner nodes, Local-MINDE residual ≤ JND, blue slider vs. red, spot calibration weights/neighbor matching, per-spot CMYK channel shifts/clamping, template round-trip and preset compatibility, built-in max-fidelity template, user override and CLI preset resolution, TAC limit, GCR fidelity, classic TIFF and BigTIFF tags/ICC embedding, PDF/X headers/identification/XMP/output intent/boxes and bleed edge replication, RGB8 storage/resampling, export order, region resampling and zoom clamping.
- TIFF validation with Pillow/ImageCms: mode `CMYK`, Photometric 5, InkSet 1, BitsPerSample 8/16, embedded ICC profile (PSO Coated/Uncoated/eciCMYK), loaded with `ImageCms.ImageCmsProfile`.
- PDF/X validation with pypdf: all five standards parse strictly; headers 1.3/1.4/1.6, Info/XMP identifications, `FOGRA51` output intent with embedded ICC (`/N 4`), `MediaBox`/`TrimBox`/`BleedBox`, 8-bit `DeviceCMYK` image data and edge-replicated bleed were verified on the demo image.
- CLI and GUI export tested with the sample image (16-bit CMYK TIFF, PDF/X-4 with bleed, soft-proof PNG, four plates; GUI export in a background thread). GUI zoom/pan, 1:1 detail rendering, split divider and zoomed plate views verified interactively.
- Large-image regression test: a Corel-exported 24,120 × 24,735 px RGB8 TIFF (1.79 GB, 596,608,200 px) opens, analyzes and exports; 8-bit CMYK TIFF (2.39 GB) and 16-bit BigTIFF (4.78 GB) both completed in ~70 s with ~2.1 GB peak working set, and preview/detail resampling took 87 ms / 1.8 ms.
- GUI feature checks: right-click pin marker and pinned inspector values, eyedropper color picking, spot hue correction (+23° on a picked dark blue) with lighter/darker neighbor gradient, direct spot CMYK shifts (C +35 pp / M −40 pp, picked-color readout updated from 96/77/15/53 % to 100/37/15/53 %), template save/load via the UI and JSON files, and loading the built-in PSO Coated v3 Max Fidelity template (profiles, spots and slider values verified).

## Contributing

Issues and pull requests are welcome. Before submitting a PR, run locally:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Changes to color math, gamut mapping or GCR should come with a matching benchmark/test proof; methodology is in [docs/research.md](docs/research.md).

## Known limitations

- Standard profiles do not replace individual press calibration; paper/process must match the profile.
- No spectral model, no spot colors, no multi-channel ICC. PDF/X output is a single full-bleed RGB-derived image per page (no vector text/marks); page sizes above the PDF/X-1/3 page limit (approx. 5080 mm) need a smaller resolution or separate imposition.
- The preview uses a 65³ LUT approximation (mean error ~0.15 pp); for color-critical individual colors the inspector and exports are exact. Zoomed detail regions use the same LUTs rendered from the full-resolution source.
- CMYK input images are converted to RGB by the decoder and not managed as a CMYK source space.
- Absolute-intent soft proof does not simulate paper white; the display is evaluated relative to the medium.
- BPC is an approximated affine XYZ compensation, not bit-identical to Little CMS.
- The full-frame preview render (~85–150 ms at 0.76 M pixels; GCR engine somewhat more) runs on the UI thread; interaction stays smooth via throttling, and detail renders for zoomed regions use cached LUTs. Very large batches should go through the CLI or background export.
- A decoded source stays in RAM while it is open (~3 bytes/px for RGB8, ~6 bytes/px for RGB16; a 597 MP RGB8 TIFF needs ~1.8 GB). Loading itself runs on the UI thread and briefly blocks the window on such files; exports stream in bands but still need temporary disk space for the output (CMYK32 is 4 bytes/px, CMYK64 is 8 bytes/px).

## Further documentation

- [docs/research.md](docs/research.md) – research in English: ICC, CSS Color 4 Local-MINDE, tetrahedral LUT (Luxen 2026), colorimetric GCR optimization, BPC findings, zoom/detail architecture, evaluation, sources.
- [docs/forschung.md](docs/forschung.md) – German research notes.
- [docs/cross-build.md](docs/cross-build.md) – how the Linux and macOS binaries are cross-compiled from Windows (Zig / `cargo-zigbuild`, static checks, caveats).
- [README.de.md](README.de.md) – German README overview.
- [assets/profiles/README.md](assets/profiles/README.md) – origin and use of the ECI profiles.
- `farbkonvertierer benchmark --json` – machine-readable method and LUT report.
