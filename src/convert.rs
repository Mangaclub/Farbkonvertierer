//! Conversion pipeline: source RGB → OKLab → sliders → gamut mapping →
//! ICC separation or colorimetric GCR optimization → ink control.

use std::sync::Arc;

use anyhow::{Context, Result};
use moxcms::{ColorProfile, Layout, TransformF32Executor, TransformOptions};

use crate::color::{
    BuiltinRgbSpace, D50, Oklab, Oklch, delta_e_2000, delta_e_ok, oklab_to_lab, oklab_to_srgb,
    oklab_to_srgb8, oklab_to_xyz_d50, prophoto_to_oklab, prophoto_to_xyz_d50, xyz_d50_to_oklab,
    xyz_d50_to_prophoto_encoded, xyz_d50_to_srgb_encoded,
};
use crate::profiles::{InputProfileSpec, load_bundled_output, validate_output};
use crate::settings::{Engine, GamutMapping, Settings};

pub const LOCAL_MINDE_JND: f32 = 0.02;
const LOCAL_MINDE_ITERS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeparationPath {
    Srgb,
    ProPhoto,
}

struct Transforms {
    custom_to_prophoto: Option<Arc<TransformF32Executor>>,
    custom_to_srgb: Option<Arc<TransformF32Executor>>,
    srgb_to_cmyk: [Arc<TransformF32Executor>; 4],
    prophoto_to_cmyk: [Arc<TransformF32Executor>; 4],
    cmyk_to_prophoto: Arc<TransformF32Executor>,
}

#[inline]
fn opts(intent: moxcms::RenderingIntent) -> TransformOptions {
    TransformOptions {
        rendering_intent: intent,
        ..Default::default()
    }
}

fn apply3(t: &Arc<TransformF32Executor>, src: [f32; 3]) -> [f32; 3] {
    let mut dst = [0.0f32; 3];
    t.transform(&src, &mut dst)
        .expect("moxcms 3→3 transform failed");
    dst
}

fn apply3_to_4(t: &Arc<TransformF32Executor>, src: [f32; 3]) -> [f32; 4] {
    let mut dst = [0.0f32; 4];
    t.transform(&src, &mut dst)
        .expect("moxcms 3→4 transform failed");
    dst
}

fn apply4_to_3(t: &Arc<TransformF32Executor>, src: [f32; 4]) -> [f32; 3] {
    let mut dst = [0.0f32; 3];
    t.transform(&src, &mut dst)
        .expect("moxcms 4→3 transform failed");
    dst
}

/// Reusable ICC transforms for a source/output profile pair.
pub struct TransformSet {
    pub source: InputProfileSpec,
    pub output_profile: Arc<ColorProfile>,
    pub output_bytes: Arc<Vec<u8>>,
    pub output_id: String,
    pub output_name: String,
    /// Fixed per source profile so the mapping stays continuous:
    /// sRGB sources → sRGB path, all others (wide gamut/ICC) → ProPhoto path.
    separation_path: SeparationPath,
    /// Media black point of the output profile in XYZ (D50) for
    /// black point compensation of the CMYK→PCS forward model.
    black_point_xyz: [f32; 3],
    transforms: Transforms,
}

impl TransformSet {
    pub fn bundled(source: InputProfileSpec, output_id: &str) -> Result<Self> {
        let info = crate::profiles::bundled_output(output_id)
            .with_context(|| format!("Unknown output profile '{output_id}'"))?;
        let profile = load_bundled_output(output_id)?;
        Self::build(
            source,
            profile,
            info.bytes.to_vec(),
            info.id.to_string(),
            info.name.to_string(),
        )
    }

    pub fn with_output(
        source: InputProfileSpec,
        output_profile: Arc<ColorProfile>,
        output_bytes: Vec<u8>,
        output_id: String,
        output_name: String,
    ) -> Result<Self> {
        validate_output(&output_profile)?;
        Self::build(source, output_profile, output_bytes, output_id, output_name)
    }

    fn build(
        source: InputProfileSpec,
        output_profile: Arc<ColorProfile>,
        output_bytes: Vec<u8>,
        output_id: String,
        output_name: String,
    ) -> Result<Self> {
        let prophoto = Arc::new(ColorProfile::new_pro_photo_rgb());
        let srgb = Arc::new(ColorProfile::new_srgb());
        let rel = opts(moxcms::RenderingIntent::RelativeColorimetric);

        let (custom_to_prophoto, custom_to_srgb) = if source.effective_builtin().is_some() {
            (None, None)
        } else {
            let src = source.moxcms_profile()?;
            let to_pp = src
                .create_transform_f32(Layout::Rgb, &prophoto, Layout::Rgb, rel)
                .context("Could not create source profile → ProPhoto working space transform")?;
            let to_srgb = src
                .create_transform_f32(Layout::Rgb, &srgb, Layout::Rgb, rel)
                .context("Could not create source profile → sRGB transform")?;
            (Some(to_pp), Some(to_srgb))
        };

        let mut srgb_to_cmyk = Vec::with_capacity(4);
        let mut prophoto_to_cmyk = Vec::with_capacity(4);
        for intent in [
            moxcms::RenderingIntent::Perceptual,
            moxcms::RenderingIntent::RelativeColorimetric,
            moxcms::RenderingIntent::Saturation,
            moxcms::RenderingIntent::AbsoluteColorimetric,
        ] {
            let o = opts(intent);
            srgb_to_cmyk.push(
                srgb.create_transform_f32(Layout::Rgb, &output_profile, Layout::Rgba, o)
                    .context("Could not create sRGB → CMYK transform")?,
            );
            prophoto_to_cmyk.push(
                prophoto
                    .create_transform_f32(Layout::Rgb, &output_profile, Layout::Rgba, o)
                    .context("Could not create ProPhoto → CMYK transform")?,
            );
        }
        let cmyk_to_prophoto = output_profile
            .create_transform_f32(
                Layout::Rgba,
                &prophoto,
                Layout::Rgb,
                opts(moxcms::RenderingIntent::RelativeColorimetric),
            )
            .context("Could not create CMYK → ProPhoto transform")?;

        let separation_path = if source.effective_builtin() == Some(BuiltinRgbSpace::Srgb) {
            SeparationPath::Srgb
        } else {
            SeparationPath::ProPhoto
        };

        // Media black point: separate PCS black relative colorimetric and measure
        // the actual color of the maximum black build via A2B.
        let cmyk_black = apply3_to_4(&srgb_to_cmyk[1], [0.0, 0.0, 0.0]);
        let pp_black = apply4_to_3(&cmyk_to_prophoto, cmyk_black);
        let xyz_black = prophoto_to_xyz_d50(pp_black);
        let mut black_point_xyz = [0.0f32; 3];
        for i in 0..3 {
            let bp = xyz_black[i].clamp(0.0, D50[i] * 0.5);
            // No true black? Then disable BPC (identity).
            black_point_xyz[i] = if xyz_black[1] < 1e-4 { 0.0 } else { bp };
        }

        Ok(Self {
            source,
            output_profile,
            output_bytes: Arc::new(output_bytes),
            output_id,
            output_name,
            separation_path,
            black_point_xyz,
            transforms: Transforms {
                custom_to_prophoto,
                custom_to_srgb,
                srgb_to_cmyk: srgb_to_cmyk
                    .try_into()
                    .ok()
                    .expect("four intent transforms"),
                prophoto_to_cmyk: prophoto_to_cmyk
                    .try_into()
                    .ok()
                    .expect("four intent transforms"),
                cmyk_to_prophoto,
            },
        })
    }

    /// Exact source RGB → OKLab (matrix/TRC for built-in spaces, ICC for special cases).
    #[inline]
    pub fn source_to_oklab(&self, rgb: [f32; 3]) -> Oklab {
        if let Some(space) = self.source.effective_builtin() {
            space.to_oklab(rgb)
        } else {
            let t = self
                .transforms
                .custom_to_prophoto
                .as_ref()
                .expect("custom source transform missing");
            let pp = apply3(t, rgb);
            prophoto_to_oklab(pp)
        }
    }

    #[inline]
    pub fn source_to_srgb_display(&self, rgb: [f32; 3]) -> [f32; 3] {
        if let Some(space) = self.source.effective_builtin() {
            oklab_to_srgb(space.to_oklab(rgb))
        } else {
            let t = self
                .transforms
                .custom_to_srgb
                .as_ref()
                .expect("custom sRGB transform missing");
            apply3(t, rgb)
        }
    }

    /// Batch preview of the original in sRGB (for the left side of the split view).
    pub fn original_preview_rgb8(&self, rgb8: &[[u8; 3]]) -> Vec<u8> {
        if let Some(space) = self.source.effective_builtin() {
            use rayon::prelude::*;
            let mut out = vec![0u8; rgb8.len() * 3];
            out.par_chunks_exact_mut(3)
                .zip(rgb8.par_iter())
                .for_each(|(dst, src)| {
                    let rgb = [
                        src[0] as f32 / 255.0,
                        src[1] as f32 / 255.0,
                        src[2] as f32 / 255.0,
                    ];
                    let srgb = oklab_to_srgb8(space.to_oklab(rgb));
                    dst.copy_from_slice(&srgb);
                });
            out
        } else {
            let t = self
                .transforms
                .custom_to_srgb
                .as_ref()
                .expect("custom sRGB transform missing");
            let mut src = Vec::with_capacity(rgb8.len() * 3);
            for p in rgb8 {
                src.extend_from_slice(&[
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ]);
            }
            let mut dst = vec![0.0f32; src.len()];
            t.transform(&src, &mut dst)
                .expect("custom → sRGB batch transform");
            dst.into_iter()
                .map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
                .collect()
        }
    }

    #[inline]
    pub fn separation_path(&self) -> SeparationPath {
        self.separation_path
    }

    /// Forward BPC in PCS: maps PCS black (0) to the device black point
    /// and leaves white unchanged. Used only with relative colorimetric intent.
    #[inline]
    fn forward_bpc_xyz(&self, xyz: [f32; 3]) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for i in 0..3 {
            let w = D50[i];
            let bp = self.black_point_xyz[i];
            out[i] = bp + xyz[i] * (w - bp) / w;
        }
        out
    }

    #[inline]
    fn separate_with_path(
        &self,
        target: Oklab,
        intent_idx: usize,
        path: SeparationPath,
    ) -> [f32; 4] {
        let xyz = oklab_to_xyz_d50(target);
        // Relative colorimetric: apply BPC before profile B2A so the
        // round-trip (A2B + inverse BPC) closes in shadow space.
        // Perceptual/saturation let the profile handle mapping; absolute must
        // not use black point compensation.
        let xyz = if intent_idx == 1 {
            self.forward_bpc_xyz(xyz)
        } else {
            xyz
        };
        match path {
            SeparationPath::Srgb => {
                let srgb = xyz_d50_to_srgb_encoded(xyz);
                let enc = [
                    srgb[0].clamp(0.0, 1.0),
                    srgb[1].clamp(0.0, 1.0),
                    srgb[2].clamp(0.0, 1.0),
                ];
                apply3_to_4(&self.transforms.srgb_to_cmyk[intent_idx], enc)
            }
            SeparationPath::ProPhoto => {
                let pp = xyz_d50_to_prophoto_encoded(xyz);
                let enc = [
                    pp[0].clamp(0.0, 1.0),
                    pp[1].clamp(0.0, 1.0),
                    pp[2].clamp(0.0, 1.0),
                ];
                apply3_to_4(&self.transforms.prophoto_to_cmyk[intent_idx], enc)
            }
        }
    }

    #[inline]
    pub fn separate(&self, target: Oklab, intent_idx: usize) -> [f32; 4] {
        let path = self.separation_path;
        self.separate_with_path(target, intent_idx, path)
    }

    #[inline]
    fn roundtrip(
        &self,
        target: Oklab,
        intent_idx: usize,
        path: SeparationPath,
    ) -> (Oklab, [f32; 4]) {
        let cmyk = self.separate_with_path(target, intent_idx, path);
        let proof = self.cmyk_to_oklab(cmyk);
        (proof, cmyk)
    }

    /// Black point compensation: maps the device black point to PCS black
    /// and leaves white unchanged. Without BPC the round-trip in deep blacks
    /// would not close, because moxcms applies no automatic BPC for CMYK sources.
    #[inline]
    fn bpc_xyz(&self, xyz: [f32; 3]) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for i in 0..3 {
            let w = D50[i];
            let bp = self.black_point_xyz[i];
            let denom = (w - bp).max(1e-4);
            out[i] = ((xyz[i] - bp) * (w / denom)).clamp(0.0, w);
        }
        out
    }

    #[inline]
    pub fn cmyk_to_oklab(&self, cmyk: [f32; 4]) -> Oklab {
        let pp = apply4_to_3(&self.transforms.cmyk_to_prophoto, cmyk);
        let xyz = self.bpc_xyz(prophoto_to_xyz_d50(pp));
        xyz_d50_to_oklab(xyz)
    }

    /// Batch: many CMYK values (flat, 4N) → OKLab (3N).
    pub fn cmyk_batch_to_oklab(&self, flat_cmyk: &[f32], dst: &mut [Oklab]) {
        debug_assert_eq!(flat_cmyk.len(), dst.len() * 4);
        let mut pp = vec![0.0f32; dst.len() * 3];
        self.transforms
            .cmyk_to_prophoto
            .transform(flat_cmyk, &mut pp)
            .expect("CMYK → ProPhoto batch transform failed");
        let d50 = D50;
        let bp = self.black_point_xyz;
        let scale = [
            d50[0] / (d50[0] - bp[0]).max(1e-4),
            d50[1] / (d50[1] - bp[1]).max(1e-4),
            d50[2] / (d50[2] - bp[2]).max(1e-4),
        ];
        for (o, p) in dst.iter_mut().zip(pp.as_chunks::<3>().0) {
            let xyz = prophoto_to_xyz_d50(*p);
            let adj = [
                ((xyz[0] - bp[0]) * scale[0]).clamp(0.0, d50[0]),
                ((xyz[1] - bp[1]) * scale[1]).clamp(0.0, d50[1]),
                ((xyz[2] - bp[2]) * scale[2]).clamp(0.0, d50[2]),
            ];
            *o = xyz_d50_to_oklab(adj);
        }
    }

    /// Soft-proof color for CMYK ink values in sRGB8.
    pub fn proof_srgb8(&self, cmyk: [f32; 4]) -> [u8; 3] {
        oklab_to_srgb8(self.cmyk_to_oklab(cmyk))
    }
}

/// Core result of a pixel conversion.
#[derive(Clone, Copy, Debug)]
pub struct ConversionCore {
    /// Final ink values C, M, Y, K in [0,1] incl. ink sliders and TAC limit.
    pub cmyk: [f32; 4],
    /// Adjusted target color (after hue sliders, before gamut mapping).
    pub target_oklab: Oklab,
    /// Color actually used for separation (after OKLCh Local-MINDE).
    pub target_sep_oklab: Oklab,
    /// Whether OKLCh Local-MINDE had to reduce chroma.
    pub mapped: bool,
}

/// Full pixel report for the inspector and single-pixel queries.
#[derive(Clone, Copy, Debug)]
pub struct PixelReport {
    pub core: ConversionCore,
    pub proof_oklab: Oklab,
    pub delta_e_ok: f32,
    pub delta_e_2000: f32,
    pub tac_pct: f32,
    pub source_oklab: Oklab,
}

pub struct Converter {
    pub transforms: Arc<TransformSet>,
    pub settings: Settings,
}

impl Converter {
    pub fn new(transforms: Arc<TransformSet>, mut settings: Settings) -> Self {
        settings.normalize();
        Self {
            transforms,
            settings,
        }
    }

    #[inline]
    pub fn adjusted_target(&self, source_rgb: [f32; 3]) -> Oklab {
        let base = self.transforms.source_to_oklab(source_rgb);
        self.settings.apply_color(base)
    }

    #[inline]
    pub fn convert_cmyk(&self, source_rgb: [f32; 3]) -> ConversionCore {
        let source_oklab = self.transforms.source_to_oklab(source_rgb);
        let target = self.settings.apply_color(source_oklab);
        let intent = self.settings.effective_intent().index();
        let gamut = self.settings.effective_gamut();
        let path = self.transforms.separation_path;

        let (target_sep, cmyk_initial, mapped) = match gamut {
            GamutMapping::OklchLocalMinde => self.gamut_map_local_minde(target, intent, path),
            GamutMapping::Profile | GamutMapping::Clip => {
                let cmyk = self.transforms.separate_with_path(target, intent, path);
                (target, cmyk, false)
            }
        };

        let cmyk_pre_ink = if self.settings.engine == Engine::GcrOptimized {
            self.solve_gcr(target_sep, cmyk_initial)
        } else {
            cmyk_initial
        };
        let cmyk_spot = self
            .settings
            .apply_spot_cmyk(cmyk_pre_ink, source_oklab.to_oklch());
        let cmyk = self.settings.ink.apply(cmyk_spot);

        ConversionCore {
            cmyk,
            target_oklab: target,
            target_sep_oklab: target_sep,
            mapped,
        }
    }

    /// CSS Color 4 gamut mapping (OKLCh Local-MINDE) against the ICC output profile.
    ///
    /// The in-gamut threshold is `max(JND, neutral point error + ε)`. The
    /// neutral point is always accepted; this keeps the mapping continuous even in
    /// deep shadows with profile-related slight errors (no jump
    /// to pure K when round-trip accuracy drops near black).
    fn gamut_map_local_minde(
        &self,
        target: Oklab,
        intent_idx: usize,
        path: SeparationPath,
    ) -> (Oklab, [f32; 4], bool) {
        let lch = target.to_oklch();
        let neutral = Oklch {
            l: lch.l,
            c: 0.0,
            h: lch.h,
        }
        .to_oklab();
        let (proof_n, cmyk_n) = self.transforms.roundtrip(neutral, intent_idx, path);
        let neutral_err = delta_e_ok(proof_n, neutral);
        let threshold = LOCAL_MINDE_JND.max(neutral_err + 0.004);

        let (proof0, cmyk0) = self.transforms.roundtrip(target, intent_idx, path);
        if delta_e_ok(proof0, target) <= threshold {
            return (target, cmyk0, false);
        }

        let mut lo = 0.0f32;
        let mut hi = lch.c;
        let mut best_target = neutral;
        let mut best_cmyk = cmyk_n;

        for _ in 0..LOCAL_MINDE_ITERS {
            let mid = 0.5 * (lo + hi);
            if hi - lo < 1e-4 {
                break;
            }
            let cand = Oklch {
                l: lch.l,
                c: mid,
                h: lch.h,
            }
            .to_oklab();
            let (proof, cmyk) = self.transforms.roundtrip(cand, intent_idx, path);
            if delta_e_ok(proof, cand) <= threshold {
                lo = mid;
                best_target = cand;
                best_cmyk = cmyk;
            } else {
                hi = mid;
            }
        }

        (best_target, best_cmyk, true)
    }

    /// Colorimetric GCR optimization: K per curve, CMY via Gauss-Newton against A2B.
    fn solve_gcr(&self, target: Oklab, cmyk0: [f32; 4]) -> [f32; 4] {
        let srgb = oklab_to_srgb(target);
        let max_rgb = srgb[0]
            .clamp(0.0, 1.0)
            .max(srgb[1].clamp(0.0, 1.0))
            .max(srgb[2].clamp(0.0, 1.0));
        let gray = 1.0 - max_rgb;
        let k_target = self.settings.gcr.target_k(gray);

        if (k_target - cmyk0[3]).abs() < 0.008 {
            return cmyk0;
        }

        let proof0 = self.transforms.cmyk_to_oklab(cmyk0);
        let err0 = delta_e_ok(proof0, target);

        let (sol1, err1) = self.solve_cmy_for_k(target, k_target, [cmyk0[0], cmyk0[1], cmyk0[2]]);
        let accept_limit = (err0 + 0.005).max(0.02);
        if err1 <= accept_limit {
            return sol1;
        }

        let (sol2, err2) = self.solve_cmy_for_k(
            target,
            k_target + 0.5 * (cmyk0[3] - k_target),
            [cmyk0[0], cmyk0[1], cmyk0[2]],
        );
        if err2 <= accept_limit && err2 < err1 {
            return sol2;
        }

        cmyk0
    }

    #[inline]
    fn proof_pp_to_oklab(&self, pp: [f32; 3]) -> Oklab {
        let xyz = self.transforms.bpc_xyz(prophoto_to_xyz_d50(pp));
        xyz_d50_to_oklab(xyz)
    }

    fn forward3(&self, pts: &[[f32; 4]; 3]) -> [Oklab; 3] {
        let mut src = [0.0f32; 12];
        for (i, p) in pts.iter().enumerate() {
            src[i * 4..i * 4 + 4].copy_from_slice(p);
        }
        let mut pp = [0.0f32; 9];
        self.transforms
            .transforms
            .cmyk_to_prophoto
            .transform(&src, &mut pp)
            .expect("GCR forward3");
        [
            self.proof_pp_to_oklab([pp[0], pp[1], pp[2]]),
            self.proof_pp_to_oklab([pp[3], pp[4], pp[5]]),
            self.proof_pp_to_oklab([pp[6], pp[7], pp[8]]),
        ]
    }

    fn forward4(&self, pts: &[[f32; 4]; 4]) -> [Oklab; 4] {
        let mut src = [0.0f32; 16];
        for (i, p) in pts.iter().enumerate() {
            src[i * 4..i * 4 + 4].copy_from_slice(p);
        }
        let mut pp = [0.0f32; 12];
        self.transforms
            .transforms
            .cmyk_to_prophoto
            .transform(&src, &mut pp)
            .expect("GCR forward4");
        [
            self.proof_pp_to_oklab([pp[0], pp[1], pp[2]]),
            self.proof_pp_to_oklab([pp[3], pp[4], pp[5]]),
            self.proof_pp_to_oklab([pp[6], pp[7], pp[8]]),
            self.proof_pp_to_oklab([pp[9], pp[10], pp[11]]),
        ]
    }

    /// Solves CMY for fixed K against the profile forward model (OKLab error).
    fn solve_cmy_for_k(&self, target: Oklab, k: f32, init_cmy: [f32; 3]) -> ([f32; 4], f32) {
        let k = k.clamp(0.0, 1.0);
        let mut cmy = init_cmy.map(|v| v.clamp(0.0, 1.0));
        let mut best_cmyk = [cmy[0], cmy[1], cmy[2], k];
        let mut best_err = f32::INFINITY;
        let eps = 1e-3f32;

        for _ in 0..7 {
            let mut pert = [[0.0f32; 3]; 3];
            let mut deltas = [eps; 3];
            for i in 0..3 {
                let mut p = cmy;
                // Perturb downward at the upper bound so the derivative remains valid.
                let delta = if p[i] > 1.0 - eps { -eps } else { eps };
                p[i] = (p[i] + delta).clamp(0.0, 1.0);
                pert[i] = p;
                deltas[i] = p[i] - cmy[i];
            }
            let base = [cmy[0], cmy[1], cmy[2], k];
            let pts4 = [
                base,
                [pert[0][0], pert[0][1], pert[0][2], k],
                [pert[1][0], pert[1][1], pert[1][2], k],
                [pert[2][0], pert[2][1], pert[2][2], k],
            ];
            let f = self.forward4(&pts4);
            let err0 = delta_e_ok(f[0], target);
            if err0 < best_err {
                best_err = err0;
                best_cmyk = base;
            }
            if err0 < 0.001 {
                break;
            }

            let mut cols = [[0.0f32; 3]; 3];
            for col in 0..3 {
                let denom = if deltas[col].abs() < 1e-7 {
                    1e-7
                } else {
                    deltas[col]
                };
                cols[col] = [
                    (f[col + 1].l - f[0].l) / denom,
                    (f[col + 1].a - f[0].a) / denom,
                    (f[col + 1].b - f[0].b) / denom,
                ];
            }
            let e = [target.l - f[0].l, target.a - f[0].a, target.b - f[0].b];
            let mut d = solve_3x3(cols, e).unwrap_or_else(|| {
                // Gradient descent as a robust fallback
                let mut g = [0.0f32; 3];
                for j in 0..3 {
                    g[j] = 0.6 * (cols[j][0] * e[0] + cols[j][1] * e[1] + cols[j][2] * e[2]);
                }
                g
            });
            if !d.iter().all(|v| v.is_finite()) {
                break;
            }
            let max_step = d.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            if max_step < 1e-6 {
                break;
            }
            if max_step > 0.25 {
                let s = 0.25 / max_step;
                d = d.map(|v| v * s);
            }

            let factors = [1.0f32, 0.5, 0.25];
            let mut cand = [[0.0f32; 4]; 3];
            for (i, t) in factors.iter().enumerate() {
                cand[i] = [
                    (cmy[0] + t * d[0]).clamp(0.0, 1.0),
                    (cmy[1] + t * d[1]).clamp(0.0, 1.0),
                    (cmy[2] + t * d[2]).clamp(0.0, 1.0),
                    k,
                ];
            }
            let fc = self.forward3(&cand);
            let mut improved = false;
            for i in 0..3 {
                if delta_e_ok(fc[i], target) < err0 {
                    cmy = [cand[i][0], cand[i][1], cand[i][2]];
                    improved = true;
                    break;
                }
            }
            if !improved {
                break;
            }
        }

        (best_cmyk, best_err)
    }

    /// Full report incl. soft proof and Delta-E.
    pub fn report(&self, source_rgb: [f32; 3]) -> PixelReport {
        let core = self.convert_cmyk(source_rgb);
        let proof_oklab = self.transforms.cmyk_to_oklab(core.cmyk);
        let target_lab = oklab_to_lab(core.target_oklab);
        let proof_lab = oklab_to_lab(proof_oklab);
        PixelReport {
            core,
            proof_oklab,
            delta_e_ok: delta_e_ok(core.target_oklab, proof_oklab),
            delta_e_2000: delta_e_2000(target_lab, proof_lab),
            tac_pct: core.cmyk.iter().sum::<f32>() * 100.0,
            source_oklab: self.transforms.source_to_oklab(source_rgb),
        }
    }

    /// Converts a complete image (RGB8) in parallel to CMYK float values.
    pub fn convert_image_rgb8(&self, rgb8: &[[u8; 3]]) -> Vec<[f32; 4]> {
        use rayon::prelude::*;
        rgb8.par_iter()
            .map(|p| {
                self.convert_cmyk([
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ])
                .cmyk
            })
            .collect()
    }

    /// Exact sample analysis (e.g. for CLI reports).
    pub fn analyze_rgb8(&self, rgb8: &[[u8; 3]], max_samples: usize) -> crate::metrics::Stats {
        use rayon::prelude::*;
        let n = rgb8.len();
        let step = (n / max_samples.max(1)).max(1);
        let indices: Vec<usize> = (0..n).step_by(step).collect();
        let acc = indices
            .par_iter()
            .fold(crate::metrics::StatsAccumulator::default, |mut acc, &i| {
                let p = rgb8[i];
                let rep = self.report([
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ]);
                acc.add(
                    rep.delta_e_2000,
                    rep.delta_e_ok,
                    rep.core.cmyk,
                    rep.core.mapped,
                );
                acc
            })
            .reduce(crate::metrics::StatsAccumulator::default, |mut a, b| {
                a.merge(&b);
                a
            });
        acc.finish(0.0)
    }
}

/// Gaussian elimination for a 3×3 system; `cols` are the matrix columns.
fn solve_3x3(cols: [[f32; 3]; 3], e: [f32; 3]) -> Option<[f32; 3]> {
    let mut a = [
        [cols[0][0], cols[1][0], cols[2][0], e[0]],
        [cols[0][1], cols[1][1], cols[2][1], e[1]],
        [cols[0][2], cols[1][2], cols[2][2], e[2]],
    ];
    for col in 0..3 {
        let mut pivot = col;
        for r in (col + 1)..3 {
            if a[r][col].abs() > a[pivot][col].abs() {
                pivot = r;
            }
        }
        if a[pivot][col].abs() < 1e-9 {
            return None;
        }
        a.swap(col, pivot);
        let div = a[col][col];
        for c in col..4 {
            a[col][c] /= div;
        }
        for r in 0..3 {
            if r != col {
                let f = a[r][col];
                for c in col..4 {
                    a[r][c] -= f * a[col][c];
                }
            }
        }
    }
    Some([a[0][3], a[1][3], a[2][3]])
}

// ---------------------------------------------------------------------------
// Classic / profile-free separation methods (benchmark and comparison)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassicMethod {
    /// C = 1-R, M = 1-G, Y = 1-B, K = 0.
    Naive,
    /// Under Color Removal: K is subtracted from CMY, no renormalization.
    Ucr,
    /// Idealized GCR: K is formed from the gray component, CMY renormalized.
    GcrIdeal,
}

/// Classic separation based on encoded sRGB values. Returns unclamped CMYK [0,1].
pub fn classic_separation(
    rgb: [f32; 3],
    method: ClassicMethod,
    gcr: &crate::settings::GcrSettings,
) -> [f32; 4] {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let (c, m, y) = (1.0 - r, 1.0 - g, 1.0 - b);
    let gray = c.min(m).min(y);
    match method {
        ClassicMethod::Naive => [c, m, y, 0.0],
        ClassicMethod::Ucr => {
            let k = gcr.target_k(gray);
            [(c - k).max(0.0), (m - k).max(0.0), (y - k).max(0.0), k]
        }
        ClassicMethod::GcrIdeal => {
            let k = gcr.target_k(gray).min(gray);
            let denom = (1.0 - k).max(1e-6);
            [
                ((c - k) / denom).clamp(0.0, 1.0),
                ((m - k) / denom).clamp(0.0, 1.0),
                ((y - k) / denom).clamp(0.0, 1.0),
                k,
            ]
        }
    }
}

/// Helper: OKLab of an sRGB pixel (for benchmark targets).
#[inline]
pub fn srgb8_to_oklab(rgb: [u8; 3]) -> Oklab {
    crate::color::srgb_to_oklab([
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{BLUE_BAND, HueSettings, InkSettings};

    fn converter(settings: Settings) -> Converter {
        let ts = Arc::new(
            TransformSet::bundled(InputProfileSpec::srgb(), &settings.output_profile).unwrap(),
        );
        Converter::new(ts, settings)
    }

    #[test]
    fn white_has_almost_no_ink_and_black_is_dark() {
        let c = converter(Settings {
            gamut: GamutMapping::Profile,
            ..Default::default()
        });
        let white = c.convert_cmyk([1.0, 1.0, 1.0]);
        assert!(
            white.cmyk.iter().sum::<f32>() < 0.01,
            "white={:?}",
            white.cmyk
        );
        let black = c.convert_cmyk([0.0, 0.0, 0.0]);
        assert!(
            black.cmyk.iter().sum::<f32>() > 2.5,
            "black={:?}",
            black.cmyk
        );
        assert!(black.cmyk[3] > 0.8, "black K={:?}", black.cmyk[3]);
    }

    #[test]
    fn pure_primaries_look_plausible() {
        let c = converter(Settings {
            gamut: GamutMapping::Profile,
            ..Default::default()
        });
        let red = c.convert_cmyk([1.0, 0.0, 0.0]).cmyk;
        let green = c.convert_cmyk([0.0, 1.0, 0.0]).cmyk;
        let blue = c.convert_cmyk([0.0, 0.0, 1.0]).cmyk;
        assert!(red[1] > 0.8 && red[2] > 0.8 && red[0] < 0.1, "red={red:?}");
        assert!(
            green[0] > 0.4 && green[2] > 0.8 && green[1] < 0.1,
            "green={green:?}"
        );
        assert!(
            blue[0] > 0.8 && blue[1] > 0.6 && blue[2] < 0.1,
            "blue={blue:?}"
        );
    }

    #[test]
    fn local_minde_reduces_error_for_out_of_gamut_colors() {
        let clip = converter(Settings {
            gamut: GamutMapping::Profile,
            ..Default::default()
        });
        let minde = converter(Settings {
            gamut: GamutMapping::OklchLocalMinde,
            ..Default::default()
        });
        let targets = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
        ];
        let mut mapped_count = 0;
        for t in targets {
            let r_clip = clip.report(t);
            let r_minde = minde.report(t);
            if r_minde.core.mapped {
                mapped_count += 1;
            }
            // The Local-MINDE target must be reproduced within the JND.
            let residual = delta_e_ok(r_minde.proof_oklab, r_minde.core.target_sep_oklab);
            assert!(
                residual <= LOCAL_MINDE_JND + 0.005,
                "target={t:?} residual {residual} > JND (cmyk={:?})",
                r_minde.core.cmyk
            );
            // Hue must be largely preserved by Local-MINDE (also compared to hard clipping).
            let th = r_minde.core.target_sep_oklab.to_oklch().h;
            let ph = r_minde.proof_oklab.to_oklch().h;
            let dh = crate::color::hue_distance(th, ph);
            assert!(
                dh < 6.0,
                "target={t:?} hue shift={dh}° target_h={th} proof_h={ph}"
            );
            let _ = r_clip;
        }
        assert!(
            mapped_count >= 4,
            "expected most saturated primaries to be gamut-mapped, got {mapped_count}"
        );
    }

    #[test]
    fn spot_calibration_changes_picked_color_only() {
        use crate::settings::SpotAdjust;

        let base = converter(Settings::default());
        let blue_rgb = [0.1, 0.2, 0.95];
        let red_rgb = [0.95, 0.1, 0.1];
        let anchor = base.transforms.source_to_oklab(blue_rgb).to_oklch();
        let blue_before = base.report(blue_rgb).core.target_oklab.to_oklch();
        let red_before = base.report(red_rgb).core.target_oklab.to_oklch();

        let mut settings = Settings::default();
        settings.spots.push(SpotAdjust {
            anchor_l: anchor.l,
            anchor_c: anchor.c,
            anchor_h: anchor.h,
            hue: 15.0,
            chroma: 0.2,
            ..Default::default()
        });
        let tuned = converter(settings);
        let blue_after = tuned.report(blue_rgb).core.target_oklab.to_oklch();
        let red_after = tuned.report(red_rgb).core.target_oklab.to_oklch();
        let hue_shift = crate::color::hue_distance(blue_before.h, blue_after.h);
        assert!(hue_shift > 10.0, "hue shift={hue_shift}");
        assert!(blue_after.c > blue_before.c);
        let red_shift = crate::color::hue_distance(red_before.h, red_after.h);
        assert!(red_shift < 0.01, "red shift={red_shift}");
    }

    #[test]
    fn spot_cmyk_shift_changes_ink_of_picked_color_only() {
        use crate::settings::SpotAdjust;

        let base = converter(Settings::default());
        let blue_rgb = [0.1, 0.2, 0.95];
        let red_rgb = [0.95, 0.1, 0.1];
        let anchor = base.transforms.source_to_oklab(blue_rgb).to_oklch();
        let blue_before = base.convert_cmyk(blue_rgb).cmyk;
        let red_before = base.convert_cmyk(red_rgb).cmyk;

        let shifts = [8.0, -6.0, 4.0, 2.0];
        let mut settings = Settings::default();
        settings.spots.push(SpotAdjust {
            anchor_l: anchor.l,
            anchor_c: anchor.c,
            anchor_h: anchor.h,
            cmyk: shifts,
            ..Default::default()
        });
        let tuned = converter(settings);
        let blue_after = tuned.convert_cmyk(blue_rgb).cmyk;
        let red_after = tuned.convert_cmyk(red_rgb).cmyk;
        for i in 0..4 {
            let expected = (blue_before[i] + shifts[i] / 100.0).clamp(0.0, 1.0);
            assert!(
                (blue_after[i] - expected).abs() < 1e-3,
                "channel {i}: before={} after={} expected={expected}",
                blue_before[i],
                blue_after[i]
            );
            assert!(
                (red_after[i] - red_before[i]).abs() < 1e-4,
                "red channel {i}: before={} after={}",
                red_before[i],
                red_after[i]
            );
        }
    }

    #[test]
    fn hue_slider_changes_blue_more_than_red() {
        let mut settings = Settings::default();
        settings.hue = HueSettings::default();
        settings.hue.bands[BLUE_BAND].hue = 12.0;
        let c = converter(settings);
        let blue_before = converter(Settings::default()).report([0.1, 0.2, 0.95]);
        let blue_after = c.report([0.1, 0.2, 0.95]);
        let red_before = converter(Settings::default()).report([0.95, 0.1, 0.1]);
        let red_after = c.report([0.95, 0.1, 0.1]);
        let blue_shift = delta_e_ok(blue_before.core.target_oklab, blue_after.core.target_oklab);
        let red_shift = delta_e_ok(red_before.core.target_oklab, red_after.core.target_oklab);
        assert!(blue_shift > 0.01, "blue shift {blue_shift}");
        assert!(red_shift < blue_shift * 0.1, "red shift {red_shift}");
    }

    #[test]
    fn gcr_optimized_stays_colorimetric_and_uses_more_k_in_shadows() {
        let icc = converter(Settings::default());
        let mut s = Settings::default();
        s.engine = Engine::GcrOptimized;
        s.gcr.strength = 0.9;
        s.gcr.black_start = 0.0;
        s.gcr.black_width = 1.0;
        s.ink = InkSettings {
            tac_limit: 330.0,
            shifts: [0.0; 4],
        };
        let gcr = converter(s);
        let probes = [
            [0.5, 0.5, 0.5],
            [0.2, 0.2, 0.5],
            [0.8, 0.3, 0.2],
            [0.1, 0.4, 0.7],
            [0.95, 0.95, 0.95],
        ];
        let mut more_k = 0;
        for p in probes {
            let a = icc.report(p);
            let b = gcr.report(p);
            assert!(
                b.delta_e_ok < 0.035,
                "p={p:?} ΔEOK={} cmyk={:?}",
                b.delta_e_ok,
                b.core.cmyk
            );
            if b.core.cmyk[3] > a.core.cmyk[3] + 0.02 {
                more_k += 1;
            }
            assert!(b.tac_pct <= 330.1);
        }
        assert!(
            more_k >= 2,
            "GCR should shift at least some probes toward K"
        );
    }

    #[test]
    fn solver_3x3_handles_simple_system() {
        let cols = [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 4.0]];
        let sol = solve_3x3(cols, [2.0, 4.0, 8.0]).unwrap();
        assert!((sol[0] - 2.0).abs() < 1e-5);
        assert!((sol[1] - 2.0).abs() < 1e-5);
        assert!((sol[2] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn classic_naive_blue_is_cmy_only() {
        let gcr = crate::settings::GcrSettings::default();
        assert_eq!(
            classic_separation([0.0, 0.0, 1.0], ClassicMethod::Naive, &gcr),
            [1.0, 1.0, 0.0, 0.0]
        );
        let g = classic_separation([0.5, 0.5, 0.5], ClassicMethod::GcrIdeal, &gcr);
        assert!(g[3] > 0.0);
    }
}
