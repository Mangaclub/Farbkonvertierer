//! Reproduzierbarer Methodenvergleich auf einem sRGB-Farbwürfel.

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::color::{delta_e_2000, delta_e_ok, hue_distance, oklab_to_lab, srgb_to_oklab};
use crate::convert::{ClassicMethod, Converter, TransformSet, classic_separation};
use crate::lut::CmykLut;
use crate::metrics::{Stats, StatsAccumulator};
use crate::profiles::InputProfileSpec;
use crate::settings::{Engine, GamutMapping, Intent, Settings};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkRow {
    pub method: String,
    pub stats: Stats,
    /// Mittlere Hue-Verschiebung (Grad) für Farben mit Ziel-Chroma > 0,03.
    pub mean_hue_shift_deg: f32,
    pub p95_hue_shift_deg: f32,
    pub max_hue_shift_deg: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LutRow {
    pub resolution: usize,
    pub build_ms: f32,
    pub mean_ink_err_pp: f32,
    pub max_ink_err_pp: f32,
    pub size_kib: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub profile: String,
    pub grid_points: usize,
    pub methods: Vec<BenchmarkRow>,
    pub lut: Vec<LutRow>,
}

fn evaluate(
    name: &str,
    conv: &Converter,
    grid: &[[u8; 3]],
    classic: Option<ClassicMethod>,
) -> BenchmarkRow {
    let t0 = Instant::now();
    let mut acc = StatsAccumulator::default();
    let mut hue_shifts: Vec<f32> = Vec::new();
    for p in grid {
        let rgb = [
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        ];
        let target = srgb_to_oklab(rgb);
        let target_lab = oklab_to_lab(target);
        let (cmyk, mapped) = match classic {
            Some(m) => (
                conv.settings
                    .ink
                    .apply(classic_separation(rgb, m, &conv.settings.gcr)),
                false,
            ),
            None => {
                let core = conv.convert_cmyk(rgb);
                (core.cmyk, core.mapped)
            }
        };
        let proof = conv.transforms.cmyk_to_oklab(cmyk);
        let proof_lab = oklab_to_lab(proof);
        acc.add(
            delta_e_2000(target_lab, proof_lab),
            delta_e_ok(target, proof),
            cmyk,
            mapped,
        );
        let tl = target.to_oklch();
        let pl = proof.to_oklch();
        if tl.c > 0.03 && pl.c > 0.03 {
            hue_shifts.push(hue_distance(tl.h, pl.h));
        }
    }
    let render_ms = t0.elapsed().as_secs_f32() * 1000.0;
    hue_shifts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (mean_hue, p95_hue, max_hue) = if hue_shifts.is_empty() {
        (0.0, 0.0, 0.0)
    } else {
        let mean = hue_shifts.iter().sum::<f32>() / hue_shifts.len() as f32;
        let idx = ((hue_shifts.len() as f32 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(hue_shifts.len() - 1);
        (mean, hue_shifts[idx], *hue_shifts.last().unwrap())
    };
    BenchmarkRow {
        method: name.to_string(),
        stats: acc.finish(render_ms),
        mean_hue_shift_deg: mean_hue,
        p95_hue_shift_deg: p95_hue,
        max_hue_shift_deg: max_hue,
    }
}

fn lut_accuracy(conv: &Converter, res: usize) -> LutRow {
    let t0 = Instant::now();
    let lut = CmykLut::build(res, |r, g, b| conv.convert_cmyk([r, g, b]).cmyk);
    let build_ms = t0.elapsed().as_secs_f32() * 1000.0;

    let mut seed = 0x9e3779b9u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed >> 16) & 0xff) as f32 / 255.0
    };
    let mut sum = 0.0f64;
    let mut max = 0.0f32;
    let mut count = 0usize;
    for _ in 0..2000 {
        let rgb = [next(), next(), next()];
        let exact = conv.convert_cmyk(rgb).cmyk;
        let approx = lut.sample_f32(rgb);
        for c in 0..4 {
            let e = (exact[c] - approx[c]).abs();
            sum += e as f64;
            max = max.max(e);
            count += 1;
        }
    }
    LutRow {
        resolution: res,
        build_ms,
        mean_ink_err_pp: (sum / count as f64) as f32 * 100.0,
        max_ink_err_pp: max * 100.0,
        size_kib: lut.approx_bytes() / 1024,
    }
}

pub fn run_benchmark(profile_id: &str) -> Result<BenchmarkReport> {
    let n = 13usize;
    let mut grid = Vec::with_capacity(n * n * n);
    for r in 0..n {
        for g in 0..n {
            for b in 0..n {
                grid.push([
                    (r * 255 / (n - 1)) as u8,
                    (g * 255 / (n - 1)) as u8,
                    (b * 255 / (n - 1)) as u8,
                ]);
            }
        }
    }

    let ts = Arc::new(TransformSet::bundled(InputProfileSpec::srgb(), profile_id)?);
    let mut methods = Vec::new();

    let mut s = Settings::default();
    s.output_profile = profile_id.to_string();
    s.gamut = GamutMapping::Profile;
    let conv_clip = Converter::new(ts.clone(), s.clone());
    methods.push(evaluate(
        "Klassisch: Naive CMY (K = 0)",
        &conv_clip,
        &grid,
        Some(ClassicMethod::Naive),
    ));
    methods.push(evaluate(
        "Klassisch: UCR",
        &conv_clip,
        &grid,
        Some(ClassicMethod::Ucr),
    ));
    methods.push(evaluate(
        "Klassisch: GCR idealisiert",
        &conv_clip,
        &grid,
        Some(ClassicMethod::GcrIdeal),
    ));
    methods.push(evaluate(
        "ICC relativ + BPC + Clipping",
        &conv_clip,
        &grid,
        None,
    ));

    let mut s = Settings::default();
    s.output_profile = profile_id.to_string();
    s.gamut = GamutMapping::Profile;
    s.intent = Intent::Perceptual;
    let conv_perc = Converter::new(ts.clone(), s);
    methods.push(evaluate(
        "ICC perzeptuell (Profil-Intent)",
        &conv_perc,
        &grid,
        None,
    ));

    let mut s = Settings::default();
    s.output_profile = profile_id.to_string();
    s.gamut = GamutMapping::OklchLocalMinde;
    let conv_minde = Converter::new(ts.clone(), s);
    methods.push(evaluate(
        "ICC relativ + BPC + OKLCh Local-MINDE",
        &conv_minde,
        &grid,
        None,
    ));

    let mut s = Settings::default();
    s.output_profile = profile_id.to_string();
    s.engine = Engine::GcrOptimized;
    let conv_gcr = Converter::new(ts.clone(), s);
    methods.push(evaluate(
        "GCR-optimiert (A2B-Löser) + Local-MINDE",
        &conv_gcr,
        &grid,
        None,
    ));

    let lut = vec![
        lut_accuracy(&conv_minde, 17),
        lut_accuracy(&conv_minde, 33),
        lut_accuracy(&conv_minde, 65),
    ];

    Ok(BenchmarkReport {
        profile: ts.output_name.clone(),
        grid_points: grid.len(),
        methods,
        lut,
    })
}
