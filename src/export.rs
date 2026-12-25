//! Vollauflösende Exporte: CMYK-TIFF mit ICC, Softproof-PNG, Farbauszüge, Analyse.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::oklab_to_srgb8;
use crate::convert::{Converter, PixelReport};
use crate::image_io::{SourceImage, save_plates_png, save_softproof_png};
use crate::metrics::{Stats, StatsAccumulator};
use crate::tiff::{write_cmyk_tiff_u8, write_cmyk_tiff_u16};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InkSummary {
    pub pixels: u64,
    pub max_tac_pct: f32,
    pub mean_tac_pct: f32,
    pub mean_ink_pct: [f32; 4],
}

impl InkSummary {
    fn from_f32_iter(iter: impl Iterator<Item = [f32; 4]>) -> Self {
        let mut n = 0u64;
        let mut max_tac = 0.0f32;
        let mut sum_tac = 0.0f64;
        let mut sum_ink = [0.0f64; 4];
        for p in iter {
            n += 1;
            let tac: f32 = p.iter().sum();
            max_tac = max_tac.max(tac);
            sum_tac += tac as f64;
            for i in 0..4 {
                sum_ink[i] += p[i] as f64;
            }
        }
        if n == 0 {
            return Self::default();
        }
        let nf = n as f64;
        Self {
            pixels: n,
            max_tac_pct: max_tac * 100.0,
            mean_tac_pct: (sum_tac / nf) as f32 * 100.0,
            mean_ink_pct: [
                (sum_ink[0] / nf) as f32 * 100.0,
                (sum_ink[1] / nf) as f32 * 100.0,
                (sum_ink[2] / nf) as f32 * 100.0,
                (sum_ink[3] / nf) as f32 * 100.0,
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

pub fn convert_full_cmyk8(converter: &Converter, img: &SourceImage) -> (Vec<[u8; 4]>, InkSummary) {
    let pixels: Vec<[u8; 4]> = img
        .pixels16
        .par_iter()
        .map(|p| {
            let core = converter.convert_cmyk([
                p[0] as f32 / 65535.0,
                p[1] as f32 / 65535.0,
                p[2] as f32 / 65535.0,
            ]);
            core.cmyk.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
        })
        .collect();
    let summary = InkSummary::from_f32_iter(pixels.iter().map(|p| {
        [
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
            p[3] as f32 / 255.0,
        ]
    }));
    (pixels, summary)
}

pub fn convert_full_cmyk16(
    converter: &Converter,
    img: &SourceImage,
) -> (Vec<[u16; 4]>, InkSummary) {
    let pairs: Vec<([u16; 4], [f32; 4])> = img
        .pixels16
        .par_iter()
        .map(|p| {
            let core = converter.convert_cmyk([
                p[0] as f32 / 65535.0,
                p[1] as f32 / 65535.0,
                p[2] as f32 / 65535.0,
            ]);
            let q = core
                .cmyk
                .map(|v| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16);
            (q, core.cmyk)
        })
        .collect();
    let summary = InkSummary::from_f32_iter(pairs.iter().map(|(_, c)| *c));
    let pixels = pairs.into_iter().map(|(q, _)| q).collect();
    (pixels, summary)
}

pub fn export_cmyk_tiff(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
    bits: u8,
    dpi: f32,
) -> Result<ExportInfo> {
    let t0 = Instant::now();
    let description = format!(
        "Farbkonvertierer | {} | {}",
        converter.transforms.output_name,
        converter.settings.summary()
    );
    let icc = converter.transforms.output_bytes.as_slice();
    let ink = match bits {
        8 => {
            let (pixels, ink) = convert_full_cmyk8(converter, img);
            write_cmyk_tiff_u8(
                path,
                img.width,
                img.height,
                &pixels,
                Some(icc),
                &description,
                dpi,
            )?;
            ink
        }
        16 => {
            let (pixels, ink) = convert_full_cmyk16(converter, img);
            write_cmyk_tiff_u16(
                path,
                img.width,
                img.height,
                &pixels,
                Some(icc),
                &description,
                dpi,
            )?;
            ink
        }
        other => anyhow::bail!("Ungültige TIFF-Bittiefe: {other} (erlaubt: 8 oder 16)"),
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

/// Vollauflösendes Softproof-PNG (sRGB, 8 Bit).
pub fn export_softproof_png(
    converter: &Converter,
    img: &SourceImage,
    path: &Path,
) -> Result<ExportInfo> {
    let t0 = Instant::now();
    let (cmyk8, ink) = convert_full_cmyk8(converter, img);
    let n = cmyk8.len();
    let mut flat = Vec::with_capacity(n * 4);
    for p in &cmyk8 {
        for v in p {
            flat.push(*v as f32 / 255.0);
        }
    }
    let mut proof = vec![crate::color::Oklab::default(); n];
    converter.transforms.cmyk_batch_to_oklab(&flat, &mut proof);
    let rgb: Vec<[u8; 3]> = proof.par_iter().map(|o| oklab_to_srgb8(*o)).collect();
    let rgb_flat: Vec<u8> = rgb.into_iter().flatten().collect();
    save_softproof_png(path, img.width, img.height, &rgb_flat)?;
    Ok(ExportInfo {
        path: path.to_path_buf(),
        width: img.width,
        height: img.height,
        bits: 8,
        duration_ms: t0.elapsed().as_secs_f32() * 1000.0,
        ink,
    })
}

/// Vier Graustufen-Farbauszüge im angegebenen Ordner.
pub fn export_plates(
    converter: &Converter,
    img: &SourceImage,
    dir: &Path,
) -> Result<(Vec<PathBuf>, ExportInfo)> {
    let t0 = Instant::now();
    let (cmyk8, ink) = convert_full_cmyk8(converter, img);
    let stem = img
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bild");
    let paths = save_plates_png(dir, stem, img.width, img.height, &cmyk8)?;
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

/// Exakte Stichprobenanalyse des Vollbilds (keine LUT-Näherung).
pub fn analyze_source_image(converter: &Converter, img: &SourceImage, max_samples: usize) -> Stats {
    let t0 = Instant::now();
    let n = img.pixels16.len();
    let step = (n / max_samples.max(1)).max(1);
    let indices: Vec<usize> = (0..n).step_by(step).collect();
    let acc = indices
        .par_iter()
        .fold(StatsAccumulator::default, |mut acc, &i| {
            let p = img.pixels16[i];
            let rep: PixelReport = converter.report([
                p[0] as f32 / 65535.0,
                p[1] as f32 / 65535.0,
                p[2] as f32 / 65535.0,
            ]);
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

/// Konvertiert ein einzelnes Pixel vollständig (Inspektor).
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
                pixels16.push([
                    (x * 65535 / 4) as u16,
                    (y * 65535 / 3) as u16,
                    ((x + y) * 65535 / 7) as u16,
                ]);
            }
        }
        SourceImage {
            path: PathBuf::from("synthetic.png"),
            width: 5,
            height: 4,
            pixels16,
            embedded_icc: None,
            was_16bit: true,
        }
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
        // Pixel 0 muss mit dem direkten Pixelreport übereinstimmen (Reihenfolge erhalten).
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
