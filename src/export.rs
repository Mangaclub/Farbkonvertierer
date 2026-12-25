//! Full-resolution exports: CMYK TIFF with ICC, soft-proof PNG, plates, analysis.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::oklab_to_srgb8;
use crate::convert::{Converter, PixelReport};
use crate::image_io::{PngStream, SourceImage, SourcePixels};
use crate::metrics::{Stats, StatsAccumulator};
use crate::tiff::CmykTiffWriter;

const BAND_PIXELS: usize = 2 * 1024 * 1024;
const TIFF_SOFTWARE: &str = "Farbkonvertierer 0.3.0 (Rust)";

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
