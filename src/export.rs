//! Full-resolution exports: CMYK TIFF with ICC, PDF/X, soft-proof PNG, plates, analysis.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::oklab_to_srgb8;
use crate::convert::{Converter, PixelReport};
use crate::image_io::{PngStream, SourceImage, SourcePixels};
use crate::metrics::{Stats, StatsAccumulator};
use crate::pdf::{
    OutputIntent, PageInfo, PdfOptions, PdfStandard, PdfTimestamp, PdfWriter, output_condition,
};
use crate::tiff::CmykTiffWriter;

const BAND_PIXELS: usize = 2 * 1024 * 1024;
const TIFF_SOFTWARE: &str = "Farbkonvertierer 0.6.0 (Rust)";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InkSummary {
    pub pixels: u64,
    pub max_tac_pct: f32,
    pub mean_tac_pct: f32,
    pub mean_ink_pct: [f32; 4],
}

#[derive(Default)]
struct InkAccumulator {
    n: u64,
    max_tac: f32,
    sum_tac: f64,
    sum_ink: [f64; 4],
}

impl InkAccumulator {
    fn add(&mut self, p: [f32; 4]) {
        self.n += 1;
        let tac: f32 = p.iter().sum();
        self.max_tac = self.max_tac.max(tac);
        self.sum_tac += tac as f64;
        for i in 0..4 {
            self.sum_ink[i] += p[i] as f64;
        }
    }

    fn add_u8(&mut self, p: [u8; 4]) {
        self.add([
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
            p[3] as f32 / 255.0,
        ]);
    }

    fn merge(&mut self, other: &Self) {
        self.n += other.n;
        self.max_tac = self.max_tac.max(other.max_tac);
        self.sum_tac += other.sum_tac;
        for i in 0..4 {
            self.sum_ink[i] += other.sum_ink[i];
        }
    }

    fn finish(&self) -> InkSummary {
        if self.n == 0 {
            return InkSummary::default();
        }
        let nf = self.n as f64;
        InkSummary {
            pixels: self.n,
            max_tac_pct: self.max_tac * 100.0,
            mean_tac_pct: (self.sum_tac / nf) as f32 * 100.0,
            mean_ink_pct: [
                (self.sum_ink[0] / nf) as f32 * 100.0,
                (self.sum_ink[1] / nf) as f32 * 100.0,
                (self.sum_ink[2] / nf) as f32 * 100.0,
                (self.sum_ink[3] / nf) as f32 * 100.0,
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportInfo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bits: u8,
    pub duration_ms: f32,
    pub ink: InkSummary,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PdfExportInfo {
    pub info: ExportInfo,
    pub page: PageInfo,
    pub standard: PdfStandard,
}

fn bands(total: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..total).step_by(BAND_PIXELS).map(move |start| {
        let len = BAND_PIXELS.min(total - start);
        (start, len)
    })
}

fn read_band_f32(img: &SourceImage, start: usize, len: usize) -> Vec<[f32; 3]> {
    let range = start * 3..(start + len) * 3;
    match &img.pixels {
        SourcePixels::Rgb8(raw) => raw[range]
            .par_chunks_exact(3)
            .map(|p| {
                [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ]
            })
            .collect(),
        SourcePixels::Rgb16(raw) => raw[range]
            .par_chunks_exact(3)
            .map(|p| {
                [
                    p[0] as f32 / 65535.0,
                    p[1] as f32 / 65535.0,
                    p[2] as f32 / 65535.0,
                ]
            })
            .collect(),
    }
}

fn convert_band_cmyk8(converter: &Converter, src: &[[f32; 3]]) -> (Vec<[u8; 4]>, InkAccumulator) {
    let pixels: Vec<[u8; 4]> = src
        .par_iter()
        .map(|p| {
            let core = converter.convert_cmyk(*p);
            core.cmyk.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        })
        .collect();
    let mut acc = InkAccumulator::default();
    for p in &pixels {
        acc.add_u8(*p);
    }
    (pixels, acc)
}

fn convert_band_cmyk16(converter: &Converter, src: &[[f32; 3]]) -> (Vec<[u16; 4]>, InkAccumulator) {
    let pairs: Vec<([u16; 4], [f32; 4])> = src
        .par_iter()
        .map(|p| {
            let core = converter.convert_cmyk(*p);
            let q = core
                .cmyk
                .map(|v| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16);
            (q, core.cmyk)
        })
        .collect();
    let mut acc = InkAccumulator::default();
    let mut pixels = Vec::with_capacity(pairs.len());
    for (q, cmyk) in pairs {
        acc.add(cmyk);
        pixels.push(q);
    }
    (pixels, acc)
}

pub fn convert_full_cmyk8(converter: &Converter, img: &SourceImage) -> (Vec<[u8; 4]>, InkSummary) {
    let mut pixels = Vec::with_capacity(img.len());
    let mut acc = InkAccumulator::default();
    for (start, len) in bands(img.len()) {
        let src = read_band_f32(img, start, len);
        let (band, band_acc) = convert_band_cmyk8(converter, &src);
        pixels.extend_from_slice(&band);
        acc.merge(&band_acc);
    }
    (pixels, acc.finish())
}

pub fn convert_full_cmyk16(
    converter: &Converter,
    img: &SourceImage,
) -> (Vec<[u16; 4]>, InkSummary) {
    let mut pixels = Vec::with_capacity(img.len());
    let mut acc = InkAccumulator::default();
    for (start, len) in bands(img.len()) {
        let src = read_band_f32(img, start, len);
        let (band, band_acc) = convert_band_cmyk16(converter, &src);
        pixels.extend_from_slice(&band);
        acc.merge(&band_acc);
    }
    (pixels, acc.finish())
}

fn stream_tiff_pixels(
    converter: &Converter,
    img: &SourceImage,
    bits: u8,
    writer: &mut CmykTiffWriter,
    acc: &mut InkAccumulator,
) -> Result<()> {
    match bits {
        8 => {
            for (start, len) in bands(img.len()) {
                let src = read_band_f32(img, start, len);
                let (band, band_acc) = convert_band_cmyk8(converter, &src);
                acc.merge(&band_acc);
                writer.write_u8(&band)?;
            }
        }
        16 => {
            for (start, len) in bands(img.len()) {
                let src = read_band_f32(img, start, len);
                let (band, band_acc) = convert_band_cmyk16(converter, &src);
                acc.merge(&band_acc);
                writer.write_u16(&band)?;
            }
        }
        other => bail!("Invalid TIFF bit depth: {other} (allowed: 8 or 16)"),
    }
    Ok(())
}

fn write_tiff_stream(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
    bits: u8,
    dpi: f32,
    description: &str,
) -> Result<InkAccumulator> {
    let icc = converter.transforms.output_bytes.as_slice();
    let mut writer = CmykTiffWriter::create(
        path,
        img.width,
        img.height,
        bits as u16,
        Some(icc),
        description,
        TIFF_SOFTWARE,
        dpi,
    )?;
    let mut acc = InkAccumulator::default();
    stream_tiff_pixels(converter, img, bits, &mut writer, &mut acc)?;
    writer.finish()?;
    Ok(acc)
}

pub fn export_cmyk_tiff(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
    bits: u8,
    dpi: f32,
) -> Result<ExportInfo> {
    let t0 = Instant::now();
    if bits != 8 && bits != 16 {
        bail!("Invalid TIFF bit depth: {bits} (allowed: 8 or 16)");
    }
    let description = format!(
        "Farbkonvertierer | {} | {}",
        converter.transforms.output_name,
        converter.settings.summary()
    );
    let ink = match write_tiff_stream(converter, img, path, bits, dpi, &description) {
        Ok(acc) => acc.finish(),
        Err(e) => {
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
    };
    Ok(ExportInfo {
        path: path.to_path_buf(),
        width: img.width,
        height: img.height,
        bits,
        duration_ms: t0.elapsed().as_secs_f32() * 1000.0,
        ink,
    })
}

fn extend_row(row: &[[u8; 4]], bleed: usize, out: &mut Vec<u8>) {
    out.clear();
    let first = row.first().copied().unwrap_or([0; 4]);
    let last = row.last().copied().unwrap_or([0; 4]);
    for _ in 0..bleed {
        out.extend_from_slice(&first);
    }
    for pixel in row {
        out.extend_from_slice(pixel);
    }
    for _ in 0..bleed {
        out.extend_from_slice(&last);
    }
}

fn write_pdf_stream(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
    options: &PdfOptions,
    page: &PageInfo,
    title: &str,
) -> Result<InkAccumulator> {
    let condition = output_condition(
        &converter.transforms.output_id,
        &converter.transforms.output_name,
    );
    let intent = OutputIntent {
        condition_identifier: &condition.0,
        condition: &condition.1,
        registry_name: Some("http://www.color.org"),
        info: &converter.transforms.output_name,
        profile: converter.transforms.output_bytes.as_slice(),
    };
    let timestamp = PdfTimestamp::now();
    let mut writer = PdfWriter::create(path, page, options.standard, &intent, title, &timestamp)?;
    let width = img.width as usize;
    let height = img.height as usize;
    let bleed = page.bleed_px as usize;
    let mut acc = InkAccumulator::default();
    let mut scratch: Vec<u8> = Vec::with_capacity(page.media_px[0] as usize * 4);
    let mut last_row: Vec<u8> = Vec::new();
    let band_rows = (BAND_PIXELS / width.max(1)).max(1).min(height.max(1));
    for y0 in (0..height).step_by(band_rows) {
        let rows = band_rows.min(height - y0);
        let src = read_band_f32(img, y0 * width, rows * width);
        let (cmyk8, band_acc) = convert_band_cmyk8(converter, &src);
        acc.merge(&band_acc);
        if bleed == 0 {
            let mut flat = Vec::with_capacity(rows * width * 4);
            for pixel in &cmyk8 {
                flat.extend_from_slice(pixel);
            }
            for r in 0..rows {
                let start = r * width * 4;
                writer.write_image_row(&flat[start..start + width * 4])?;
            }
        } else {
            for r in 0..rows {
                let row = &cmyk8[r * width..(r + 1) * width];
                extend_row(row, bleed, &mut scratch);
                if y0 == 0 && r == 0 {
                    for _ in 0..bleed {
                        writer.write_image_row(&scratch)?;
                    }
                }
                writer.write_image_row(&scratch)?;
                if r == rows - 1 {
                    last_row.clear();
                    last_row.extend_from_slice(&scratch);
                }
            }
        }
    }
    if bleed > 0 {
        for _ in 0..bleed {
            writer.write_image_row(&last_row)?;
        }
    }
    writer.finish()?;
    Ok(acc)
}

/// Print-ready PDF/X export with embedded output intent and optional bleed.
pub fn export_pdf(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
    options: &PdfOptions,
) -> Result<PdfExportInfo> {
    let t0 = Instant::now();
    let page = PageInfo::compute(img.width, img.height, options.dpi, options.bleed_mm)?;
    let title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            img.path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Farbkonvertierer")
                .to_string()
        });
    let ink = match write_pdf_stream(converter, img, path, options, &page, &title) {
        Ok(acc) => acc.finish(),
        Err(e) => {
            let _ = std::fs::remove_file(path);
            return Err(e.context("Could not export PDF/X"));
        }
    };
    Ok(PdfExportInfo {
        info: ExportInfo {
            path: path.to_path_buf(),
            width: img.width,
            height: img.height,
            bits: 8,
            duration_ms: t0.elapsed().as_secs_f32() * 1000.0,
            ink,
        },
        page,
        standard: options.standard,
    })
}

fn write_softproof_stream(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
) -> Result<InkAccumulator> {
    let mut png = PngStream::create_rgb(path, img.width, img.height)?;
    let mut acc = InkAccumulator::default();
    for (start, len) in bands(img.len()) {
        let src = read_band_f32(img, start, len);
        let (cmyk8, band_acc) = convert_band_cmyk8(converter, &src);
        acc.merge(&band_acc);
        let mut flat = Vec::with_capacity(len * 4);
        for p in &cmyk8 {
            for v in p {
                flat.push(*v as f32 / 255.0);
            }
        }
        let mut proof = vec![crate::color::Oklab::default(); len];
        converter.transforms.cmyk_batch_to_oklab(&flat, &mut proof);
        let rgb: Vec<[u8; 3]> = proof.par_iter().map(|o| oklab_to_srgb8(*o)).collect();
        let mut rgb_flat = Vec::with_capacity(len * 3);
        for p in rgb {
            rgb_flat.extend_from_slice(&p);
        }
        png.write_all(&rgb_flat)?;
    }
    png.finish()?;
    Ok(acc)
}

/// Full-resolution soft-proof PNG (sRGB, 8 bit).
pub fn export_softproof_png(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
) -> Result<ExportInfo> {
    let t0 = Instant::now();
    let ink = match write_softproof_stream(converter, img, path) {
        Ok(acc) => acc.finish(),
        Err(e) => {
            let _ = std::fs::remove_file(path);
            return Err(e);
        }
    };
    Ok(ExportInfo {
        path: path.to_path_buf(),
        width: img.width,
        height: img.height,
        bits: 8,
        duration_ms: t0.elapsed().as_secs_f32() * 1000.0,
        ink,
    })
}

fn plate_paths(dir: &Path, stem: &str) -> Vec<PathBuf> {
    ["C", "M", "Y", "K"]
        .iter()
        .map(|name| dir.join(format!("{stem}_{name}.png")))
        .collect()
}

fn write_plates_stream(
    converter: &Converter,
    img: &SourceImage,
    paths: &[PathBuf],
) -> Result<InkAccumulator> {
    let mut streams: Vec<PngStream> = paths
        .iter()
        .map(|p| PngStream::create_gray(p, img.width, img.height))
        .collect::<Result<Vec<_>>>()?;
    let mut acc = InkAccumulator::default();
    for (start, len) in bands(img.len()) {
        let src = read_band_f32(img, start, len);
        let (cmyk8, band_acc) = convert_band_cmyk8(converter, &src);
        acc.merge(&band_acc);
        for (ch, stream) in streams.iter_mut().enumerate() {
            let mut plane = Vec::with_capacity(len);
            for p in &cmyk8 {
                plane.push(p[ch]);
            }
            stream.write_all(&plane)?;
        }
    }
    for stream in streams {
        stream.finish()?;
    }
    Ok(acc)
}

/// Four grayscale ink plates in the given folder.
pub fn export_plates(
    converter: &Converter,
    img: &SourceImage,
    dir: &Path,
) -> Result<(Vec<PathBuf>, ExportInfo)> {
    let t0 = Instant::now();
    let stem = img
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image");
    let paths = plate_paths(dir, stem);
    let ink = match write_plates_stream(converter, img, &paths) {
        Ok(acc) => acc.finish(),
        Err(e) => {
            for path in &paths {
                let _ = std::fs::remove_file(path);
            }
            return Err(e);
        }
    };
    let info = ExportInfo {
        path: paths[0].clone(),
        width: img.width,
        height: img.height,
        bits: 8,
        duration_ms: t0.elapsed().as_secs_f32() * 1000.0,
        ink,
    };
    Ok((paths, info))
}

/// Exact sample analysis of the full image (no LUT approximation).
pub fn analyze_source_image(converter: &Converter, img: &SourceImage, max_samples: usize) -> Stats {
    let t0 = Instant::now();
    let n = img.len();
    let step = (n / max_samples.max(1)).max(1);
    let indices: Vec<usize> = (0..n).step_by(step).collect();
    let acc = indices
        .par_iter()
        .fold(StatsAccumulator::default, |mut acc, &i| {
            let rep: PixelReport = converter.report(img.pixel_f32_at(i));
            acc.add(
                rep.delta_e_2000,
                rep.delta_e_ok,
                rep.core.cmyk,
                rep.core.mapped,
            );
            acc
        })
        .reduce(StatsAccumulator::default, |mut a, b| {
            a.merge(&b);
            a
        });
    acc.finish(t0.elapsed().as_secs_f32() * 1000.0)
}

/// Converts a single pixel completely (inspector).
pub fn inspect_pixel(converter: &Converter, img: &SourceImage, x: u32, y: u32) -> PixelReport {
    converter.report(img.pixel_f32(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::TransformSet;
    use crate::profiles::InputProfileSpec;
    use crate::settings::Settings;
    use std::sync::Arc;

    fn synthetic_image() -> SourceImage {
        let mut pixels16 = Vec::new();
        for y in 0..4u32 {
            for x in 0..5u32 {
                pixels16.extend([
                    (x * 65535 / 4) as u16,
                    (y * 65535 / 3) as u16,
                    ((x + y) * 65535 / 7) as u16,
                ]);
            }
        }
        SourceImage::from_rgb16(PathBuf::from("synthetic.png"), 5, 4, pixels16, None, true)
    }

    #[test]
    fn export_tiff_and_softproof_orders_pixels() {
        let ts =
            Arc::new(TransformSet::bundled(InputProfileSpec::srgb(), "pso-coated-v3").unwrap());
        let conv = Converter::new(ts, Settings::default());
        let img = synthetic_image();
        let dir = std::env::temp_dir().join("farbkonvertierer-export-test");
        std::fs::create_dir_all(&dir).unwrap();
        let tif = dir.join("out16.tif");
        let info = export_cmyk_tiff(&conv, &img, &tif, 16, 300.0).unwrap();
        assert_eq!((info.width, info.height, info.bits), (5, 4, 16));
        assert!(info.ink.max_tac_pct <= 300.1);
        let bytes = std::fs::read(&tif).unwrap();
        assert_eq!(&bytes[0..2], b"II");
        // Pixel 0 must match the direct pixel report (order preserved).
        let rep = inspect_pixel(&conv, &img, 0, 0);
        let (pixels, _) = convert_full_cmyk16(&conv, &img);
        for c in 0..4 {
            let expected = (rep.core.cmyk[c] * 65535.0 + 0.5) as u16;
            assert_eq!(pixels[0][c], expected);
        }

        let png = dir.join("proof.png");
        export_softproof_png(&conv, &img, &png).unwrap();
        assert!(png.exists());
        let plates_dir = dir.join("plates");
        std::fs::create_dir_all(&plates_dir).unwrap();
        let (paths, _) = export_plates(&conv, &img, &plates_dir).unwrap();
        assert_eq!(paths.len(), 4);
        for p in paths {
            assert!(p.exists());
            let _ = std::fs::remove_file(p);
        }
        let _ = std::fs::remove_file(&tif);
        let _ = std::fs::remove_file(&png);
    }

    #[test]
    fn pdf_export_writes_pdfx_structure_and_edge_bleed() {
        use flate2::read::ZlibDecoder;
        use std::io::Read;

        let ts =
            Arc::new(TransformSet::bundled(InputProfileSpec::srgb(), "pso-coated-v3").unwrap());
        let conv = Converter::new(ts, Settings::default());
        let img = synthetic_image();
        let dir = std::env::temp_dir().join("farbkonvertierer-pdf-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x4.pdf");
        let options = PdfOptions {
            standard: PdfStandard::PdfX4,
            dpi: 300.0,
            bleed_mm: 3.0,
            title: Some("Grün & Test".to_string()),
        };
        let out = export_pdf(&conv, &img, &path, &options).unwrap();
        assert_eq!(out.standard, PdfStandard::PdfX4);
        assert_eq!(out.info.bits, 8);
        assert_eq!(out.page.trim_px, [5, 4]);
        assert_eq!(out.page.bleed_px, 36);
        assert_eq!(out.page.media_px, [77, 76]);
        assert!(out.info.ink.max_tac_pct <= 300.1);

        let bytes = std::fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.6\n"));
        assert!(text.contains("/MediaBox [0 0 18.48 18.24]"));
        assert!(text.contains("/TrimBox [8.64 8.64 9.84 9.6]"));
        assert!(text.contains("/BleedBox [0 0 18.48 18.24]"));
        assert!(text.contains("/ColorSpace /DeviceCMYK"));
        assert!(text.contains("/BitsPerComponent 8"));
        assert!(text.contains("/OutputConditionIdentifier (FOGRA51)"));
        assert!(text.contains("/DestOutputProfile 7 0 R"));
        assert!(text.contains("/N 4 /Alternate /DeviceCMYK"));
        assert!(text.contains("<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>"));
        assert!(text.contains("<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Grün &amp; Test</rdf:li></rdf:Alt></dc:title>"));
        assert!(!text.contains("/GTS_PDFXVersion ("));

        let startxref = bytes
            .windows(b"startxref\n".len())
            .rposition(|w| w == b"startxref\n")
            .unwrap();
        let xref_offset: usize = String::from_utf8_lossy(&bytes[startxref + 10..])
            .lines()
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(bytes[xref_offset..].starts_with(b"xref\n0 12\n"));
        let mut cursor = xref_offset + b"xref\n0 12\n".len() + b"0000000000 65535 f \n".len();
        for id in 1..=11u32 {
            let line = std::str::from_utf8(&bytes[cursor..cursor + 20]).unwrap();
            let offset: usize = line[..10].parse().unwrap();
            assert!(
                bytes[offset..].starts_with(format!("{id} 0 obj").as_bytes()),
                "object {id} offset {offset}"
            );
            cursor += 20;
        }

        let image_marker = bytes
            .windows(b"/Subtype /Image".len())
            .position(|w| w == b"/Subtype /Image")
            .unwrap();
        let stream_rel = bytes[image_marker..]
            .windows(b"stream\n".len())
            .position(|w| w == b"stream\n")
            .unwrap();
        let stream_marker = image_marker + stream_rel + b"stream\n".len();
        let length_marker = bytes
            .windows(b"\n6 0 obj\n".len())
            .position(|w| w == b"\n6 0 obj\n")
            .unwrap()
            + b"\n6 0 obj\n".len();
        let length_end = length_marker
            + bytes[length_marker..]
                .iter()
                .position(|b| *b == b'\n')
                .unwrap();
        let compressed_len: usize = std::str::from_utf8(&bytes[length_marker..length_end])
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let compressed = &bytes[stream_marker..stream_marker + compressed_len];
        let mut decoder = ZlibDecoder::new(compressed);
        let mut pixels = Vec::new();
        decoder.read_to_end(&mut pixels).unwrap();
        assert_eq!(pixels.len(), 77 * 76 * 4);
        let (source, _) = convert_full_cmyk8(&conv, &img);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 77 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        assert_eq!(at(0, 0), source[0]);
        assert_eq!(at(35, 0), source[0]);
        assert_eq!(at(36, 0), source[0]);
        assert_eq!(at(40, 0), source[4]);
        assert_eq!(at(41, 0), source[4]);
        assert_eq!(at(76, 0), source[4]);
        assert_eq!(at(0, 75), source[15]);
        assert_eq!(at(76, 75), source[19]);
        let _ = std::fs::remove_file(&path);

        let x1a = dir.join("x1a.pdf");
        let x1a_options = PdfOptions {
            standard: PdfStandard::PdfX1a2003,
            dpi: 72.0,
            bleed_mm: 0.0,
            title: Some("X1a".to_string()),
        };
        export_pdf(&conv, &img, &x1a, &x1a_options).unwrap();
        let x1a_bytes = std::fs::read(&x1a).unwrap();
        let x1a_text = String::from_utf8_lossy(&x1a_bytes);
        assert!(x1a_text.starts_with("%PDF-1.4\n"));
        assert!(x1a_text.contains("/GTS_PDFXVersion (PDF/X-1:2003)"));
        assert!(x1a_text.contains("/GTS_PDFXConformance (PDF/X-1a:2003)"));
        assert!(x1a_text.contains("<pdfxid:GTS_PDFXVersion>PDF/X-1:2003</pdfxid:GTS_PDFXVersion>"));
        assert!(
            x1a_text
                .contains("<pdfxid:GTS_PDFXConformance>PDF/X-1a:2003</pdfxid:GTS_PDFXConformance>")
        );
        assert!(!x1a_text.contains("/BleedBox"));
        let _ = std::fs::remove_file(&x1a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn analysis_reports_samples() {
        let ts =
            Arc::new(TransformSet::bundled(InputProfileSpec::srgb(), "pso-coated-v3").unwrap());
        let conv = Converter::new(ts, Settings::default());
        let img = synthetic_image();
        let stats = analyze_source_image(&conv, &img, 100);
        assert_eq!(stats.samples, 20);
        assert!(stats.max_tac_pct <= 300.1);
    }
}
