//! Fast preview rendering: CMYK and target LUT, batch soft proof, metrics.

use std::time::Instant;

use rayon::prelude::*;

use crate::color::{Oklab, delta_e_2000, delta_e_ok, oklab_to_lab, oklab_to_srgb8};
use crate::convert::Converter;
use crate::image_io::PreviewBase;
use crate::lut::{CmykLut, FloatLut3};
use crate::metrics::{JND_OK, Stats, StatsAccumulator};

/// Default resolution of the CMYK preview LUT (65³ = 274,625 nodes, 2.1 MiB).
pub const PREVIEW_LUT_RES: usize = 65;
/// Resolution of the target OKLab LUT (smooth function, 33³ is sufficient).
pub const TARGET_LUT_RES: usize = 33;

/// Reusable preview LUTs. Built once per settings snapshot and
/// used for both the full-frame preview and detail rendering while zooming.
pub struct PreviewLuts {
    cmyk: CmykLut,
    target: FloatLut3,
    resolution: usize,
}

impl PreviewLuts {
    pub fn build(converter: &Converter, sample_pixels: usize) -> Self {
        let resolution = if sample_pixels < 20_000 {
            33
        } else {
            PREVIEW_LUT_RES
        };
        let cmyk = CmykLut::build(resolution, |r, g, b| converter.convert_cmyk([r, g, b]).cmyk);
        let target = FloatLut3::build(TARGET_LUT_RES, |r, g, b| {
            let t = converter.adjusted_target([r, g, b]);
            [t.l, t.a, t.b]
        });
        Self {
            cmyk,
            target,
            resolution,
        }
    }

    pub fn resolution(&self) -> usize {
        self.resolution
    }
}

pub struct PreviewRender {
    pub width: usize,
    pub height: usize,
    /// Soft proof in sRGB8 (3 bytes/pixel).
    pub proof_rgb: Vec<u8>,
    /// CMYK8 values for plate views and inspector (0..255 = 0..100 %).
    pub cmyk8: Vec<[u8; 4]>,
    /// 255 where print deviation ΔEOK > JND (gamut warning).
    pub gamut_mask: Vec<u8>,
    /// Total area coverage, normalized to 0..255 ≙ 0..300 %.
    pub tac8: Vec<u8>,
    pub stats: Stats,
    pub lut_resolution: usize,
}

pub fn render_preview(converter: &Converter, base: &PreviewBase) -> PreviewRender {
    let luts = PreviewLuts::build(converter, base.rgb8.len());
    render_preview_with_luts(converter, &luts, base)
}

/// Renders a preview using already-built LUTs (e.g. for detail crops).
pub fn render_preview_with_luts(
    converter: &Converter,
    luts: &PreviewLuts,
    base: &PreviewBase,
) -> PreviewRender {
    let t0 = Instant::now();
    let n = base.rgb8.len();
    let lut_res = luts.resolution;
    let cmyk_lut = &luts.cmyk;
    let target_lut = &luts.target;

    let mut cmyk_flat = vec![0.0f32; n * 4];
    let mut cmyk8 = vec![[0u8; 4]; n];
    let mut targets = vec![Oklab::default(); n];

    cmyk_flat
        .par_chunks_exact_mut(4)
        .zip(cmyk8.par_iter_mut())
        .zip(targets.par_iter_mut())
        .zip(base.rgb8.par_iter())
        .for_each(|(((flat, c8), tgt), rgb)| {
            let q = cmyk_lut.sample_u8(*rgb);
            for c in 0..4 {
                flat[c] = q[c] as f32 / 65535.0;
                c8[c] = ((q[c] as u32 * 255 + 32767) / 65535) as u8;
            }
            let t = target_lut.sample_u8(*rgb);
            *tgt = Oklab::new(t[0], t[1], t[2]);
        });

    let mut proof = vec![Oklab::default(); n];
    converter
        .transforms
        .cmyk_batch_to_oklab(&cmyk_flat, &mut proof);

    let mut proof_rgb = vec![0u8; n * 3];
    let mut gamut_mask = vec![0u8; n];
    let mut tac8 = vec![0u8; n];

    let acc = proof_rgb
        .par_chunks_exact_mut(3)
        .zip(gamut_mask.par_chunks_exact_mut(1))
        .zip(tac8.par_chunks_exact_mut(1))
        .zip(proof.par_iter())
        .zip(targets.par_iter())
        .zip(cmyk8.par_iter())
        .fold(
            StatsAccumulator::default,
            |mut acc, (((((rgb, gm), tm), proof), target), c8)| {
                let proof = *proof;
                let target = *target;
                let out = oklab_to_srgb8(proof);
                rgb.copy_from_slice(&out);

                let de_ok = delta_e_ok(target, proof);
                let de2000 = delta_e_2000(oklab_to_lab(target), oklab_to_lab(proof));
                let beyond = de_ok > JND_OK;
                gm[0] = if beyond { 255 } else { 0 };

                let sum: u32 = c8.iter().map(|v| *v as u32).sum();
                tm[0] = (sum / 3).min(255) as u8;

                let cmyk = [
                    c8[0] as f32 / 255.0,
                    c8[1] as f32 / 255.0,
                    c8[2] as f32 / 255.0,
                    c8[3] as f32 / 255.0,
                ];
                acc.add(de2000, de_ok, cmyk, beyond);
                acc
            },
        )
        .reduce(StatsAccumulator::default, |mut a, b| {
            a.merge(&b);
            a
        });

    let render_ms = t0.elapsed().as_secs_f32() * 1000.0;
    PreviewRender {
        width: base.width,
        height: base.height,
        proof_rgb,
        cmyk8,
        gamut_mask,
        tac8,
        stats: acc.finish(render_ms),
        lut_resolution: lut_res,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::TransformSet;
    use crate::profiles::InputProfileSpec;
    use crate::settings::Settings;
    use std::sync::Arc;

    #[test]
    fn preview_renders_rgb_and_stats() {
        let ts =
            Arc::new(TransformSet::bundled(InputProfileSpec::srgb(), "pso-coated-v3").unwrap());
        let conv = Converter::new(ts, Settings::default());
        let base = PreviewBase {
            width: 3,
            height: 1,
            rgb8: vec![[255, 255, 255], [0, 0, 0], [40, 90, 200]],
        };
        let out = render_preview(&conv, &base);
        assert_eq!(out.proof_rgb.len(), 9);
        assert_eq!(out.stats.samples, 3);
        assert!(out.stats.max_de2000 < 25.0);
        let white_cmyk = out.cmyk8[0];
        assert!(
            white_cmyk.iter().map(|v| *v as u32).sum::<u32>() < 20,
            "white cmyk={white_cmyk:?}"
        );
        assert_eq!(out.tac8.len(), 3);
        assert!(out.cmyk8.len() == 3 && out.gamut_mask.len() == 3);
    }
}
