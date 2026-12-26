# Research & Methodology: Color-Faithful RGB → CMYK Conversion

Last updated: December 2026 · Applies to: Farbkonvertierer 0.2 (Rust)

*German original: [forschung.md](forschung.md).*

## 1. Why there is no single RGB → CMYK formula

RGB is an additive, device-dependent light model with three channels. CMYK is a
subtractive four-ink print model: paper, inks, ink film thickness, screening,
drying and measurement conditions determine which color a given ink combination
actually produces. The mapping is therefore

* **underdetermined** (3 input values → 4 output values; infinitely many CMYK
  combinations can produce the same color impression with ideal inks),
* **device-dependent** (a CMYK value looks different on coated and uncoated paper),
* **gamut-limited** (many vivid RGB colors cannot be reproduced in print).

Naive formulas such as `C = 1 − R, M = 1 − G, Y = 1 − B` or simple UCR/GCR
subtractions are therefore not color-faithful conversions. In the project's
reproducible benchmark (2,197 sRGB reference colors, output PSO Coated
v3/FOGRA51, soft proof via the profile's A2B tables) they reach mean color
differences of **12–14 ΔE00**; profile-based methods land at **4.6–5.7 ΔE00**
depending on the gamut strategy.

## 2. State of the art

### 2.1 ICC profile-based color transformation (industry standard)

The ICC specification (ICC.1:2022) describes profiles with a device-independent
profile connection space (PCS, D50-based) and multidimensional LUTs:

* **A2B tables**: device color (CMYK) → PCS (CIELAB/XYZ) – the "forward
  measurement" of the print process.
* **B2A tables**: PCS → device color (CMYK) – the actual separation.
* **Rendering intents**: perceptual, relative colorimetric, saturation, absolute
  colorimetric. Each intent can use its own LUT tags (`A2B0/1/2`, `B2A0/1/2`).
* **Black point compensation (BPC)**: maps the source black point to the device
  black point so shadow detail is preserved and the round-trip closes.

For print, using a **characterized output profile** is the gold standard. The
project therefore bundles current ECI profiles (ISO 12647-2:2013):

| Profile | Printing condition | Characterization | Typical use |
|---|---|---|---|
| PSO Coated v3 | Premium coated paper, offset | FOGRA51 | Commercial offset, default |
| PSO Uncoated v3 | Uncoated paper, offset | FOGRA52 | Uncoated stocks |
| eciCMYK v2 | Media-neutral CMYK exchange space | FOGRA53/FOGRA59 | Archiving, exchange |

The ECI data sheet for PSO Coated v3 documents the profile parameters: black
start 10 %, TAC 300 %, maximum black 96 %. These values are part of the profile
and are applied automatically by the ICC engine; the TAC upper limit can be
tightened further in the software.

**Implementation:** `moxcms` (pure Rust, ICC support for RGB↔CMYK, 8/16/f32)
provides the B2A/A2B transforms; the color math (OKLab/OKLCh, gamut mapping,
orientation, sliders) is our own Rust code.

### 2.2 Gamut mapping: OKLCh Local-MINDE (CSS Color 4)

Hard channel clipping is simple but shifts hue and lightness and produces
visible edges at gamut boundaries. The current W3C standard **CSS Color 4**
defines a perceptual gamut mapping in **OKLCh** (OKLab, Björn Ottosson 2020):

1. If the color is inside the target gamut, it stays unchanged.
2. Otherwise chroma is reduced by bisection at constant `L` and `H` until the
   round-trip into the target space is within the **JND of ΔEOK ≤ 0.02**.
3. The search uses ε = 0.0001; the result is the clipped color at the largest
   still acceptable chroma.

This "Local-MINDE" method preserves hue and lightness much better than clipping.
The price is a somewhat stronger chroma reduction for colors far outside the
gamut.

**Adaptation for ICC print profiles:** An output profile is not an exact
mathematical gamut. The in-gamut check is therefore measured through the profile
round-trip `PCS → B2A → A2B → PCS` with BPC. In deep shadows the round-trip error
is larger by design; the threshold is therefore raised to
`max(0.02, neutral point error + 0.004)`. The neutral point is always accepted
and the mapping stays continuous across the entire lightness range. Without this
adaptation Local-MINDE can jump back to a neutral black generation in dark,
saturated areas.

**Benchmark result (sRGB cube, 13³ = 2,197 points, PSO Coated v3):**

| Method | ΔE00 mean | ΔE00 P95 | ΔEOK mean | Mean hue error | TAC mean |
|---|---:|---:|---:|---:|---:|
| ICC relative + BPC + hard clipping | 4.61 | 15.25 | 0.0493 | 2.0° | 141 % |
| ICC perceptual (profile intent) | 5.65 | 15.95 | 0.0583 | 3.2° | 140 % |
| **ICC relative + BPC + OKLCh Local-MINDE** | 5.02 | 17.05 | 0.0480 | **0.8°** | **129 %** |
| GCR-optimized (A2B solver) + Local-MINDE | 5.27 | 17.05 | 0.0506 | 1.0° | 129 % |

Local-MINDE has a 50 % lower mean hue error than clipping, saves ink and is
therefore the default. Clipping remains available as an option when minimum
ΔE2000 is the priority.

### 2.3 Tetrahedral 3D LUT (Luxen 2026)

The recent paper *"Implementation Note 2: Approximating a Smooth
Three-Dimensional Function on a Coarse Lattice"* (Dennis Luxen,
arXiv:2610.00203, September 2026) describes the efficient approximation of a
smooth 3D function – explicitly using RGB→CMYK as its example:

* lattice with `n` cells per axis (`17³` nodes = 38 KiB with 16-bit values),
* **tetrahedral interpolation** (6 tetrahedra per cube, 4 support values),
* 16-bit nodes, exact reproduction of white and black,
* for 8-bit inputs, a purely integer path without division or floating point.

**Implementation in the project:**

* `CmykLut`: 16-bit nodes, 65³ grid (274,625 nodes, 2.1 MiB) for the preview;
  8-bit lookup with 12-bit weights, 32-bit intermediates and exact endpoint
  mapping (0 and 255 land on corner nodes); `sample_f32` for 16-bit paths.
* `FloatLut3`: 33³ LUT for the OKLab target value of the preview (smooth function).
* The preview transforms all CMYK pixels in batches via the A2B path; exports
  compute exact per-pixel values (no LUT approximation).

**Measured accuracy** against the exact pipeline (2,000 random colors, default
pipeline ICC relative + OKLCh Local-MINDE, 4 channels):

| Grid | Nodes | Build | Size | Mean ink error | Max error |
|---:|---:|---:|---:|---:|---:|
| 17³ | 4,913 | ~1.2 ms | 38 KiB | 0.25 percentage points | 15.0 pp |
| 33³ | 35,937 | ~5.2 ms | 280 KiB | 0.16 pp | 6.3 pp |
| 65³ | 274,625 | ~36 ms | 2,145 KiB | **0.15 pp** | 4.5 pp |

The mean value is very small; maximum errors occur at steep gamut boundaries
(e.g. vivid yellow, where Local-MINDE strongly reduces chroma). That is why the
preview uses 65³ and exports use the exact per-pixel pipeline.

### 2.4 Colorimetric GCR optimization (own hybrid method)

Classic GCR/UCR replaces part of the gray component with black, but operates on
idealized CMY values and is not color-faithful for real inks. The project's GCR
optimization uses the ICC profile as a **forward model**:

1. The output profile provides a colorimetric starting solution `CMYK0` (B2A,
   relative).
2. From the target color's lightness a gray component `g = 1 − max(R,G,B)` is
   derived and a target K is determined by the GCR curve:
   `K = strength · smoothstep(start, start+width, g) · g`.
3. For fixed `K`, `C,M,Y` are solved by **Gauss-Newton** (3×3 Jacobian from
   profile A2B evaluations, OKLab error, step limiting, backtracking) so that
   the profile reproduces the target color.
4. If the solve fails (e.g. K too high for a saturated color), a medium K is
   tried; otherwise the colorimetric ICC starting solution is used as fallback.
   The engine is therefore never worse than ICC separation.

The engine always uses relative colorimetric + BPC + OKLCh Local-MINDE and
demonstrates how GCR strength, black start and black width affect fidelity and
ink amount. Benchmark: mean TAC is 129 % for both Local-MINDE variants (versus
141 % with clipping), mean ΔE00 is 5.27 for GCR optimization and 5.02 for the
pure ICC engine. On the sample image mean TAC drops slightly (188 % → 186 %)
while mean ΔE00 rises from 1.05 to 1.55 (default GCR 65 %).

### 2.5 Perceptual color sliders in OKLCh

Hue shifts limited to, say, blues cannot be separated cleanly in RGB/HSB: HSL
hue is not perceptually uniform, band edges cause jumps, and saturation changes
shift perceived hue. The sliders therefore operate in **OKLCh** with

* circular hue distance,
* a fixed core `Width` and a soft `smoothstep` feather `Feather` (default 40°/25°),
* additive combination of multiple bands (red, orange, yellow, green, cyan, blue,
  violet),
* hue, chroma and lightness controls per band plus global controls.

Example: shifting the blue band by +19° changes the mean OKLCh hue of blue
pixels by +19° while red/green remain untouched (unit test
`blue_hue_slider_only_moves_blue_band`). Slider effects are applied before gamut
mapping; fidelity metrics refer to the adjusted target color.

### 2.6 Fidelity evaluation and soft proof

* **CIEDE2000** (Sharma/Wu/Dalal 2005, checked against reference test pairs) as
  a perceptually meaningful color difference.
* **ΔEOK** (Euclidean in OKLab) for gamut mapping and JND comparisons.
* **Soft proof**: CMYK → A2B → ProPhoto working space (D50) → OKLab → sRGB display.
* **TAC** (total area coverage) is monitored per pixel and hard-clamped by the
  TAC limit (CMY reduced proportionally, K preserved).
* **Gamut warning** marks pixels with ΔEOK > 0.02 against the adjusted target color.

#### Black point compensation for the CMYK forward model

An important finding during development: `moxcms` does not apply automatic BPC
for CMYK sources. Without BPC the relative B2A table maps PCS black to the media
black point, but the A2B round-trip does not return PCS black (for PSO Coated v3
e.g. a dark gray instead of 0). Local gamut mapping then wrongly considered
shadows "out of gamut" and pulled them toward neutral.

The software therefore measures the media black point `BP` (color of the maximum
black build via A2B) and applies BPC symmetrically:

* Forward: `P' = BP + P · (W − BP) / W` before B2A separation (relative
  colorimetric only; not for perceptual/saturation/absolute).
* Backward: `P' = (P − BP) · W / (W − BP)` after A2B for soft proof and the
  forward model.

This closes the round-trip in shadows, keeps the gray axis stable and stops
Local-MINDE from jumping to pure K.

### 2.7 Zoom & pan for large images: on-demand detail rendering

Large images cannot be previewed at full resolution on every slider move without
losing interactivity. The viewer therefore combines two levels:

1. **Fit preview:** the source is downsampled once with the parallel area
   filter (`resample_region`) to a preview base with a maximum edge length of
   1100 px (`make_preview_base`). The 65³ CMYK LUT and 33³ target LUT are built
   from the converter once per settings change and cached in `PreviewLuts`; the
   full preview render uses these LUTs and takes roughly 85 ms for 0.76 M pixels
   (ICC engine).
2. **Detail overlay:** the view state is a zoom factor relative to fit plus a
   normalized image center. View center and zoom are clamped so the image always
   covers the canvas on axes that are larger than the viewport; wheel zoom keeps
   the image point under the cursor fixed (`anchored_zoom_center`). When the base
   preview would be stretched beyond its native resolution (and the source has
   more pixels than the preview base), the visible part of the image is rendered
   from the full-resolution source:
   * the visible rectangle is converted to normalized image coordinates and then
     to integer source pixel bounds,
   * the target texture size follows the physical display size of that crop,
     capped at 1600 px on either axis and at the crop size itself,
   * `resample_region` extracts the crop with a parallel area-averaging box
     filter directly from the compact 8-bit or 16-bit source buffer (no
     full-resolution intermediate allocation). Integer partition bounds guarantee complete
     coverage without gaps; at 1:1 scale the mapping is an exact copy,
   * the crop is converted with the **same cached LUTs** (`render_preview_with_luts`);
     proof, original and auxiliary (plate/gamut/TAC) textures are produced for
     the crop,
   * the detail texture is drawn as an overlay at its exact normalized region, so
     it aligns with the base texture during panning and compositing stays correct
     in split view (proof full, original clipped to the left side),
   * rendering is debounced: immediate after the view has been idle for ~80 ms,
     throttled to ~300 ms while dragging. During active interaction the base
     texture remains visible; stale detail textures are geometrically correct and
     are replaced when the new one is ready.
3. **Coordinates and inspector:** pointer-to-pixel mapping always uses the full
   image rectangle transformed by the same zoom/center state, independent of
   which texture is currently displayed. The inspector therefore reports exact
   full-resolution source and CMYK values while zoomed or panned.

**Measured resampling cost** (release build, development machine,
8000 × 6000 RGB16 source, output 1122 × 842): 12 ms for the full image region;
a 5400 × 4050 crop takes 3.9 ms and a 2200 × 1650 crop 1.1 ms. The per-pixel
detail conversion is in the same order as a full preview render (~0.9 M pixels
with cached LUTs).

**Tests:** `resample_region_identity_and_area_average` covers exact 1:1 copies,
area averaging and clamping; `rgb8_source_roundtrips_and_downscales_exactly`
covers compact RGB8 storage, exact scaling to RGB16 and 8-bit area averaging;
`zoom_center_is_clamped_to_image_bounds` and
`anchored_zoom_keeps_pointer_target_fixed` cover the view transform.

### 2.8 Large print images: compact storage, banded streaming and BigTIFF

Print exports are often several hundred megapixels. A Corel-exported RGB8 TIFF
at 24,120 × 24,735 px is 1.79 GB on disk (596,608,200 pixels) and was rejected
by the image crate's default 512 MiB decoder allocation cap. Three changes make
files of that size practical without sacrificing color accuracy:

1. **Compact source storage:** `SourceImage` keeps 8-bit sources as flat RGB8
   (`Vec<u8>`, 3 bytes/px) and 16-bit/float sources as flat RGB16 (`Vec<u16>`,
   6 bytes/px). Decoding goes through `DynamicImage::into_rgb8()` /
   `into_rgb16()`, which is zero-copy for RGB/RGBA bytes of the same depth; the
   old unconditional conversion to RGB16 (and another copied `Vec<[u16; 3]>`)
   is gone. The decoder runs with `ImageReader::no_limits()` instead of the
   512 MiB cap, and EXIF orientation and embedded ICC extraction are unchanged.
   Accessors (`pixel16`, `pixel_f32`, `pixel_u8_at`) present the same values as
   before: 8-bit sample `v` maps to `v * 257` in RGB16 and `v / 255` in float.
2. **Streaming exports in 2 MP bands:** `export.rs` walks the source in
   horizontal bands of at most 2,097,152 pixels (`bands`). Each band is expanded
   to float RGB, converted in parallel to CMYK8 or CMYK16, accumulated into the
   ink statistics and written immediately:
   * `CmykTiffWriter` streams the CMYK TIFF strip (classic TIFF when it fits
     below 4 GiB);
   * `PngStream` wraps `png`'s `StreamWriter`, which accepts raw scanlines with
     constant memory, for soft-proof RGB and the four grayscale plates;
   * only one band (plus its proof/plate scratch buffers) is live at a time;
     the full decoded source remains in RAM for the GUI/detail viewer.
   Above 4 GiB (for example 16-bit CMYK at 596 MP = 4.77 GB), `CmykTiffWriter`
   writes BigTIFF (magic 43, 8-byte offsets, `LONG8` strip offsets/counts)
   automatically; classic TIFF files keep their original tag layout.
3. **Measured on the 597 MP Corel TIFF (Windows release build, 11 GB free RAM):**
   * decode + preview base (1073 × 1100): load 0.9 s, area preview 87 ms,
     1200 × 800 detail crop 1.8 ms;
   * CMYK TIFF 8-bit export (2.39 GB): 60.3 s conversion, 69.6 s total, peak
     working set 1.95 GB;
   * CMYK TIFF 16-bit BigTIFF (4.78 GB): 59.7 s conversion, 69.1 s total, peak
     working set 2.11 GB;
   * both output files were structurally verified (width/height, 4 samples,
     Photometric 5, strip offset + byte count = file size; BigTIFF tags 273/279
     type `LONG8`).

**Tests:** `cmyk_bigtiff_has_long8_offsets_and_streams_pixels` validates BigTIFF
header, `LONG8` strip tags, ICC offset and streamed pixel order;
`export_tiff_and_softproof_orders_pixels` covers streamed TIFF/PNG/plates on the
synthetic image; `tiff.rs` classic-TIFF tests confirm the existing IFD layout.
Large-image export was additionally exercised with the 597 MP file and a 6 MP
multi-band PNG/plates export validated with Pillow.

### 2.9 Pinned measurements, spot calibration and templates

* **Pinned measurement points:** right-clicking the canvas samples the exact
  source pixel (`Image::pixel_f32`), runs the full `Converter::report` pipeline
  and stores the result as a numbered pin (up to 12). Pins are re-evaluated
  whenever the converter changes (slider drag, template load, profile change),
  so their CMYK, OKLCh, CIELAB and ΔE values follow the current settings; the
  inspector also shows the soft-proof ΔE between a pin and the hovered pixel.
* **Eyedropper and spot calibration:** the picker captures the source color's
  OKLCh anchor `(L, C, h)` from `TransformSet::source_to_oklab`. A
  `SpotAdjust` matches colors against this anchor in OKLCh with either tight
  single-color tolerances (L ±0.025, C ±0.025, h ±4°) or an optional
  lighter/darker gradient and neighbor zone (user-defined L/C/h half-ranges
  and a soft feather using `smoothstep`). Weight is computed on the unmodified
  source color, while the correction (`ΔL`, multiplicative chroma and `Δh`)
  is applied after the existing hue bands; overlapping spots stack. The
  gradient preview renders 40 shades from `L-ΔL` to `L+ΔL` twice (original and
  spot-corrected) and moving the anchor onto a shade is a click away. All
  changes go through `Settings::apply_color`, so the 65³ preview LUT, the 33³
  target LUT, detail overlays, the inspector and exact streaming exports share
  the same color math. Spot weights are hue-neutral for near-gray colors
  (`C < 0.02`) to avoid arbitrary hue matching.
* **Direct CMYK per spot:** each `SpotAdjust` also carries `cmyk: [f32; 4]`
  channel shifts in percentage points (−100…+100) and optionally the picked
  source RGB for a live CMYK readout. `Settings::apply_spot_cmyk` adds the
  same soft spot weight to each ink channel right after separation/GCR and
  before the global ink shifts and TAC clamp, so the hard TAC limit remains
  guaranteed while per-color ink corrections stay smooth across neighbors.
  Both the picker's live CMYK/TAC display and the number of active spots
  (including CMYK-only spots) follow the current `Converter::report`.
* **Templates:** a template is a JSON wrapper around `Settings` plus an input
  selection (`Auto`, built-in RGB space key, or custom ICC path). Files live in
  the platform config folder (`%APPDATA%\Farbkonvertierer\templates`,
  `~/Library/Application Support/Farbkonvertierer/templates` or
  `~/.config/farbkonvertierer/templates`; overridable with
  `FARBKONVERTIERER_TEMPLATES_DIR`). Names are sanitized before becoming file
  names, loading normalizes all fields, and `Settings::load_preset` also
  accepts the wrapper so CLI `--preset` can consume GUI templates directly.
  Built-in templates are compiled into the binary via `include_str!`
  (`BUNDLED_TEMPLATES`), listed by `bundled_templates()` and merged with user
  templates in the GUI (a user template with the same name overrides the
  built-in entry; built-ins cannot be deleted). `load_template_entry` loads
  either source, and `load_preset_or_bundled` also lets CLI `--preset` accept a
  built-in template name or its sanitized file name.
* **Built-in max-fidelity template (`PSO Coated v3 · Max Fidelity (Green &
  Blue)`):** base settings are ICC separation, relative colorimetric intent,
  profile gamut mapping, 300 % TAC and no global ink shifts. Two enabled
  high-chroma spot calibrations with neighbor zones apply a targeted
  pre-compensation: greens anchored at OKLCh (L 0.55, C 0.20, h 142.5°) with
  L ±0.35 / C ±0.085 / h ±38°, feather 0.35, chroma −0.02; blues anchored at
  (0.52, 0.20, 268.0°) with L ±0.40 / C ±0.10 / h ±48°, feather 0.35,
  hue −0.5°, chroma −0.17 and Y −5 pp. The narrow chroma ranges leave normal
  in-gamut blues/greens (C ≤ 0.10) unchanged while bringing highly saturated
  colors closer to the proof. Parameters were found by a grid/sample search
  minimizing mean ΔE00 with a hue-error penalty and validated on the demo
  image (soft proof via A2B + BPC): on a 9³ sRGB grid mean ΔE00 falls from
  5.009 (profile/clip) and 5.493 (Local-MINDE) to 4.947, saturated blues from
  6.299 to 6.042 ΔE00 (hue error 2.23° → 1.81°) and greens from 6.890 to
  6.888 ΔE00 (Local-MINDE 8.528). On 88,044 sampled demo-image pixels the mean
  ΔE00 is 1.062 versus 1.084 (profile/clip) and 1.076 (Local-MINDE); greens
  improve from 8.185 to 8.148 ΔE00 (Local-MINDE 10.145) and blues from 0.949
  to 0.921 ΔE00 (Local-MINDE 0.884).

**Tests:** `spot_calibration_matches_anchor_and_optional_gradient`,
`spot_fields_are_normalized`, `spot_cmyk_shifts_are_weighted_and_clamped`,
`spot_calibration_changes_picked_color_only` and
`spot_cmyk_shift_changes_ink_of_picked_color_only` cover anchor matching,
neighbor gradients, CMYK channel shifts, clamping and the converter path;
`template_roundtrip_preserves_settings_and_input`,
`plain_preset_json_can_be_loaded_as_template`,
`template_names_are_sanitized`,
`bundled_max_fidelity_template_targets_pso_coated_v3`,
`builtin_template_name_works_as_cli_preset` and
`user_template_overrides_builtin_with_same_name` cover persistence, the
built-in template, CLI preset resolution and user overrides.

### 2.10 Print-ready PDF/X export, bleed and print dimensions

* **Standards:** `PdfStandard` covers PDF/X-1a:2001 (PDF 1.3), PDF/X-1a:2003
  (PDF 1.4), PDF/X-3:2002 (1.3), PDF/X-3:2003 (1.4) and PDF/X-4 (1.6). The
  header version, `GTS_PDFXVersion`/`GTS_PDFXConformance` Info entries (for
  X-1a/X-3), XMP `pdfxid:GTS_PDFXVersion` (PDF 1.4+ and required for PDF/X-4)
  and `Trapped /False` follow the selected standard.
* **Colour:** the page contains one 8-bit `DeviceCMYK` image XObject compressed
  with FlateDecode (row-wise streaming, constant memory). The output profile
  bytes are embedded as an ICC stream (`/N 4`) referenced by an `OutputIntent`
  (`/S /GTS_PDFX`) with `OutputConditionIdentifier` FOGRA51 (PSO Coated v3),
  FOGRA52 (PSO Uncoated v3), FOGRA59 (eciCMYK v2) or a FOGRA code detected in
  a custom profile name ("Custom" otherwise).
* **Page geometry:** `PageInfo` derives trim and media dimensions from the
  pixel size and DPI (`pixels / dpi`, converted to mm/cm/in/pt). With bleed
  > 0, `bleed_px = ceil(bleed_mm / 25.4 * dpi)` pixels are added on every
  side (at least the requested bleed); the edge pixels are replicated into the bleed so the image covers the
  full media box. `MediaBox` is the media size, `BleedBox` equals media and
  `TrimBox` marks the exact source image area; with bleed 0 the `BleedBox` is
  omitted. `PageInfo::compute` rejects non-positive dimensions, DPI outside
  1–10000 and bleed outside 0–50 mm and reports overflow.
* **PDF structure:** a minimal hand-written PDF with catalogue, page tree,
  single page, content stream (`q W 0 0 H 0 0 cm /Im0 Do Q`), indirect stream
  lengths, output intent, Info dictionary, optional XMP metadata, a
  cross-reference table and a deterministic `/ID`; no fonts, no transparency
  and no active content are emitted, so the restrictions of PDF/X-1a/3 are
  met.
* **Verification:** all five standards were generated with the CLI for the
  demo image and parsed strictly with pypdf: header 1.3/1.4/1.6, Info/XMP
  identifications, `FOGRA51` OutputIntent with 2,195,228-byte `/N 4` ICC,
  boxes, 8,963,136 decompressed image bytes for 1,872 × 1,197 × 4, and edge
  bleed replication at all four sides were confirmed.

**Tests:** `pdf::tests::standards_map_to_versions_and_identifiers`,
`page_info_reports_common_units_and_bleed`,
`output_condition_detects_fogra_profiles`,
`timestamps_use_pdf_and_xmp_formats`, `text_strings_escape_or_use_utf16` and
`export::tests::pdf_export_writes_pdfx_structure_and_edge_bleed` cover the
standard mapping, unit conversions, output intent, xref offsets, stream
decompression and bleed pixels.

## 3. Limitations and outlook

* The profiles are standardized reference printing conditions, not the user's
  individually calibrated press. For production printing, load the ICC profile
  measured for the actual paper/process.
* No spectral color model (Kubelka-Munk/Neugebauer) and no ink-cost optimization;
  TAC and channel shifts are heuristic.
* BPC is an approximated affine XYZ compensation, not bit-identical to Little CMS.
* OKLCh Local-MINDE is designed for display gamuts; the profile-based in-gamut
  check with adaptive threshold logic used here is an engineering extension, not
  a standardized ICC procedure.
* The preview uses a 65³ LUT (approximation); for color-critical individual colors
  the inspector and exports are exact. Zoom detail regions use the same LUTs at
  full source resolution.
* Absolute intent is not rendered as a paper-white simulation in the soft-proof
  display; the display evaluates the printed color relative to the medium.
* No spot colors, no multi-channel ICC (> 4 channels), no CMYK input color space
  management (CMYK images are converted to RGB by the decoder). PDF/X export is a
  single full-bleed image page per document (no vector text or printer marks);
  page dimensions above the PDF/X-1/3 page limit (~5080 mm) require a lower DPI
  or a separate imposition.
* The decoded source stays in memory while open (~3 bytes/px RGB8, ~6 bytes/px
  RGB16); loading a very large file briefly blocks the GUI because decoding runs
  synchronously. Exports stream in bands and therefore need output disk space
  (CMYK32 = 4 bytes/px, CMYK64 = 8 bytes/px) but only ~2 GB working set even for
  597 MP. BigTIFF is used automatically when a TIFF exceeds 4 GiB.
* Possible next steps: spectral separation, ICC v4 PRMG, CAM16-UCS as comparison
  space, neural residual correction for very coarse profiles, multi-page
  imposition and printer marks.

## 4. Sources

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
6. **European Color Initiative (ECI)** – ICC profiles: PSO Coated v3 (FOGRA51),
   PSO Uncoated v3 (FOGRA52), eciCMYK v2 (FOGRA53/FOGRA59).
   <https://eci.org>
7. **ISO 12647-2:2013** – Graphic technology – Process control for the production
   of half-tone colour separations, proof and production prints – Part 2: Offset
   lithographic processes.
8. **moxcms** – Pure-Rust ICC color management library (version 0.9.3).
   <https://crates.io/crates/moxcms> · <https://github.com/awxkee/moxcms>
9. **Muragul Muratbekova et al. (2025)** – Color Models in Image Processing: A
   Review and Experimental Comparison. arXiv:2510.00584. (Context on perceptual
   color models and HS* families.)
10. **Little CMS** – Open Source Color Management Engine (reference for BPC
    implementations). <https://www.littlecms.com/>
11. **ECI data sheet PSO Coated v3** – Profile parameters (black start 10 %,
    TAC 300 %, max black 96 %), © 2015 European Color Initiative.
12. **ISO 15930** – Graphic technology – Prepress digital data exchange using
    PDF – Parts 1, 4, 6 and 7: PDF/X-1a:2001, PDF/X-1a:2003, PDF/X-3:2003 and
    PDF/X-4.
