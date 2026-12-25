//! Conversion settings, presets and slider logic.

use std::path::Path;

use anyhow::{Context, Result};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::color::{Oklab, Oklch, band_weight, hue_distance, smoothstep};

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum Engine {
    /// Colorimetric separation through the ICC output profile (B2A/A2B).
    #[default]
    Icc,
    /// Colorimetric GCR optimization: K is prescribed and CMY is solved against
    /// the ICC forward model (CMYK → PCS).
    #[value(alias = "gcr")]
    GcrOptimized,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Icc => "ICC profile (colorimetric)",
            Engine::GcrOptimized => "GCR optimization (ICC forward model)",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Engine::Icc => "ICC",
            Engine::GcrOptimized => "GCR-optimized",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Engine::Icc => {
                "Uses the CMYK profile's B2A tables with rendering intent, BPC and optional OKLCh gamut mapping."
            }
            Engine::GcrOptimized => {
                "Prescribes a black generation (GCR) curve and solves CMY colorimetrically against the profile's A2B tables. Always relative colorimetric + OKLCh Local-MINDE."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Intent {
    #[value(name = "perceptual")]
    Perceptual,
    #[default]
    #[value(name = "relative", alias = "relative-colorimetric")]
    RelativeColorimetric,
    #[value(name = "saturation")]
    Saturation,
    #[value(name = "absolute", alias = "absolute-colorimetric")]
    AbsoluteColorimetric,
}

impl Intent {
    pub fn label(self) -> &'static str {
        match self {
            Intent::Perceptual => "Perceptual",
            Intent::RelativeColorimetric => "Relative colorimetric",
            Intent::Saturation => "Saturation",
            Intent::AbsoluteColorimetric => "Absolute colorimetric",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Intent::Perceptual => "perceptual",
            Intent::RelativeColorimetric => "relative",
            Intent::Saturation => "saturation",
            Intent::AbsoluteColorimetric => "absolute",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Intent::Perceptual => {
                "The profile's rendering intent handles gamut mapping; all colors are mapped into the printable range."
            }
            Intent::RelativeColorimetric => {
                "Colors inside the gamut stay exact; media white is mapped to paper white. Ideal with OKLCh Local-MINDE."
            }
            Intent::Saturation => {
                "Preserves saturation instead of hue; suited to business graphics, not photographic color fidelity."
            }
            Intent::AbsoluteColorimetric => {
                "Simulates paper white; for proofing applications where the medium is part of the color."
            }
        }
    }

    pub fn moxcms(self) -> moxcms::RenderingIntent {
        match self {
            Intent::Perceptual => moxcms::RenderingIntent::Perceptual,
            Intent::RelativeColorimetric => moxcms::RenderingIntent::RelativeColorimetric,
            Intent::Saturation => moxcms::RenderingIntent::Saturation,
            Intent::AbsoluteColorimetric => moxcms::RenderingIntent::AbsoluteColorimetric,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Intent::Perceptual => 0,
            Intent::RelativeColorimetric => 1,
            Intent::Saturation => 2,
            Intent::AbsoluteColorimetric => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum GamutMapping {
    /// No dedicated gamut mapping: the selected ICC intent decides.
    Profile,
    /// CSS Color 4 gamut mapping in OKLCh (Local-MINDE, JND = 0.02).
    #[default]
    #[value(name = "oklch", alias = "oklch-local-minde")]
    OklchLocalMinde,
    /// Direct clipping (classic hard clip).
    Clip,
}

impl GamutMapping {
    pub fn label(self) -> &'static str {
        match self {
            GamutMapping::Profile => "Profile intent",
            GamutMapping::OklchLocalMinde => "OKLCh Local-MINDE",
            GamutMapping::Clip => "Hard clipping",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            GamutMapping::Profile => "profile",
            GamutMapping::OklchLocalMinde => "oklch",
            GamutMapping::Clip => "clip",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            GamutMapping::Profile => {
                "Leaves gamut mapping entirely to the ICC profile / rendering intent."
            }
            GamutMapping::OklchLocalMinde => {
                "Current CSS Color 4 algorithm: chroma is reduced in OKLCh by bisection until the profile round-trip lies within the JND (ΔEOK ≤ 0.02). Hue and lightness are preserved."
            }
            GamutMapping::Clip => {
                "Hard-clips colors outside the print gamut – may cause hue shifts and banding."
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Hue-selektive Sliders (OKLCh)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct HueBandDef {
    pub key: &'static str,
    pub name: &'static str,
    pub center: f32,
    pub swatch: [u8; 3],
}

/// Band centers in OKLCh hue (degrees). Values correspond to sRGB primaries/secondaries.
pub const HUE_BANDS: [HueBandDef; 7] = [
    HueBandDef {
        key: "red",
        name: "Red",
        center: 29.23,
        swatch: [232, 62, 62],
    },
    HueBandDef {
        key: "orange",
        name: "Orange",
        center: 55.0,
        swatch: [242, 143, 38],
    },
    HueBandDef {
        key: "yellow",
        name: "Yellow",
        center: 109.77,
        swatch: [240, 214, 64],
    },
    HueBandDef {
        key: "green",
        name: "Green",
        center: 142.50,
        swatch: [64, 190, 88],
    },
    HueBandDef {
        key: "cyan",
        name: "Cyan",
        center: 194.77,
        swatch: [40, 190, 215],
    },
    HueBandDef {
        key: "blue",
        name: "Blue",
        center: 264.05,
        swatch: [55, 100, 240],
    },
    HueBandDef {
        key: "violet",
        name: "Violet",
        center: 328.36,
        swatch: [165, 74, 222],
    },
];

pub const BLUE_BAND: usize = 5;

pub fn hue_band_index(key: &str) -> Option<usize> {
    let key = key.to_ascii_lowercase();
    HUE_BANDS
        .iter()
        .position(|b| b.key == key || b.name.to_ascii_lowercase() == key)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandAdjust {
    /// Farbtonverschiebung in Grad (-45..+45)
    pub hue: f32,
    /// Saturation/chroma factor (-1..+1; UI shows %)
    pub chroma: f32,
    /// Helligkeitsverschiebung in OKLab-L (-0.25..+0.25)
    pub lightness: f32,
}

impl BandAdjust {
    pub fn is_neutral(&self) -> bool {
        self.hue.abs() < 1e-4 && self.chroma.abs() < 1e-4 && self.lightness.abs() < 1e-4
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HueSettings {
    /// Globale Farbtondrehung in Grad (-30..+30)
    pub global_hue: f32,
    /// Global chroma change (-1..+1)
    pub global_chroma: f32,
    /// Global lightness change in OKLab L (-0.25..+0.25)
    pub global_lightness: f32,
    /// Width of the fixed core of a hue band in degrees (10..80)
    pub band_width: f32,
    /// Soft feather of the band in degrees (5..90)
    pub band_feather: f32,
    pub bands: [BandAdjust; 7],
}

impl Default for HueSettings {
    fn default() -> Self {
        Self {
            global_hue: 0.0,
            global_chroma: 0.0,
            global_lightness: 0.0,
            band_width: 40.0,
            band_feather: 25.0,
            bands: [BandAdjust::default(); 7],
        }
    }
}

impl HueSettings {
    pub fn is_neutral(&self) -> bool {
        self.global_hue.abs() < 1e-4
            && self.global_chroma.abs() < 1e-4
            && self.global_lightness.abs() < 1e-4
            && self.bands.iter().all(|b| b.is_neutral())
    }

    pub fn reset_band(&mut self, index: usize) {
        if let Some(band) = self.bands.get_mut(index) {
            *band = BandAdjust::default();
        }
    }

    pub fn active_bands(&self) -> usize {
        self.bands.iter().filter(|b| !b.is_neutral()).count()
    }

    pub fn apply(&self, oklab: Oklab) -> Oklab {
        if self.is_neutral() {
            return oklab;
        }
        let lch = oklab.to_oklch();
        let mut l = lch.l + self.global_lightness;
        let mut c = lch.c * (1.0 + self.global_chroma);
        let mut h = lch.h + self.global_hue;

        for (def, adj) in HUE_BANDS.iter().zip(self.bands.iter()) {
            if adj.is_neutral() {
                continue;
            }
            let w = band_weight(lch.h, def.center, self.band_width, self.band_feather);
            if w > 1e-5 {
                l += w * adj.lightness;
                c *= 1.0 + w * adj.chroma;
                h += w * adj.hue;
            }
        }

        Oklch {
            l: l.clamp(0.0, 1.0),
            c: c.max(0.0),
            h: h.rem_euclid(360.0),
        }
        .to_oklab()
    }
}

// ---------------------------------------------------------------------------
// Spot color calibration (picked colors + optional lighter/darker neighbors)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotAdjust {
    pub enabled: bool,
    pub name: String,
    pub swatch: [u8; 3],
    /// Matching anchor in OKLCh (source color before adjustments).
    pub anchor_l: f32,
    pub anchor_c: f32,
    pub anchor_h: f32,
    /// Optional source RGB of the picked pixel for live CMYK previews.
    pub anchor_rgb: Option<[f32; 3]>,
    /// Hue shift in degrees (-45..+45).
    pub hue: f32,
    /// Saturation/chroma factor (-1..+1).
    pub chroma: f32,
    /// Lightness shift in OKLab L (-0.25..+0.25).
    pub lightness: f32,
    /// Direct weighted CMYK channel shifts in percentage points (-100..+100),
    /// applied before global ink shifts and the TAC clamp.
    pub cmyk: [f32; 4],
    /// Whether the lighter/darker gradient and neighboring colors are included.
    pub include_neighbors: bool,
    /// Half-open tolerance around the anchor when `include_neighbors` is on.
    pub range_l: f32,
    pub range_c: f32,
    pub range_h: f32,
    /// Fraction of the range used as soft edge (0..0.95).
    pub feather: f32,
}

impl Default for SpotAdjust {
    fn default() -> Self {
        Self {
            enabled: true,
            name: "Spot".to_string(),
            swatch: [128, 128, 128],
            anchor_l: 0.6,
            anchor_c: 0.12,
            anchor_h: 240.0,
            anchor_rgb: None,
            hue: 0.0,
            chroma: 0.0,
            lightness: 0.0,
            cmyk: [0.0; 4],
            include_neighbors: false,
            range_l: 0.18,
            range_c: 0.10,
            range_h: 25.0,
            feather: 0.5,
        }
    }
}

impl SpotAdjust {
    pub fn has_oklch_adjust(&self) -> bool {
        self.enabled
            && (self.hue.abs() >= 1e-4 || self.chroma.abs() >= 1e-4 || self.lightness.abs() >= 1e-4)
    }

    pub fn has_cmyk_adjust(&self) -> bool {
        self.enabled && self.cmyk.iter().any(|v| v.abs() >= 1e-4)
    }

    pub fn is_neutral(&self) -> bool {
        !self.has_oklch_adjust() && !self.has_cmyk_adjust()
    }

    pub fn anchor_oklch(&self) -> Oklch {
        Oklch {
            l: self.anchor_l,
            c: self.anchor_c,
            h: self.anchor_h,
        }
    }

    /// Matching tolerances: tight around the picked color, or the optional
    /// lighter/darker gradient and neighbor ranges.
    pub fn matching_ranges(&self) -> (f32, f32, f32, f32) {
        if self.include_neighbors {
            (
                self.range_l.max(0.001),
                self.range_c.max(0.001),
                self.range_h.max(0.1),
                self.feather.clamp(0.0, 0.95),
            )
        } else {
            (0.025, 0.025, 4.0, 0.5)
        }
    }

    /// Soft membership of a source color in this spot's correction zone.
    pub fn weight(&self, source: Oklch) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let (rl, rc, rh, feather) = self.matching_ranges();
        let dl = (source.l - self.anchor_l).abs() / rl;
        let dc = (source.c - self.anchor_c).abs() / rc;
        let dh = if self.anchor_c.max(source.c) < 0.02 {
            0.0
        } else {
            hue_distance(source.h, self.anchor_h) / rh
        };
        let d = dl.max(dc).max(dh);
        if d >= 1.0 {
            return 0.0;
        }
        let core = 1.0 - feather;
        if d <= core {
            1.0
        } else {
            1.0 - smoothstep(core, 1.0, d)
        }
    }

    /// Applies this spot's OKLCh correction to a color and returns the adjusted OKLCh.
    pub fn adjusted_lch(&self, source: Oklch) -> Oklch {
        if !self.has_oklch_adjust() {
            return source;
        }
        let w = self.weight(source);
        if w <= 1e-5 {
            return source;
        }
        Oklch {
            l: (source.l + w * self.lightness).clamp(0.0, 1.0),
            c: (source.c * (1.0 + w * self.chroma)).max(0.0),
            h: (source.h + w * self.hue).rem_euclid(360.0),
        }
    }
}

// ---------------------------------------------------------------------------
// Ink controls
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InkSettings {
    /// Total Area Coverage in Prozent (150..350)
    pub tac_limit: f32,
    /// Additive Korrektur je Kanal in Prozentpunkten (-20..+20): C, M, Y, K
    pub shifts: [f32; 4],
}

impl Default for InkSettings {
    fn default() -> Self {
        Self {
            tac_limit: 300.0,
            shifts: [0.0; 4],
        }
    }
}

impl InkSettings {
    pub fn is_neutral(&self) -> bool {
        self.shifts.iter().all(|s| s.abs() < 1e-4)
    }

    pub fn apply(&self, mut cmyk: [f32; 4]) -> [f32; 4] {
        for (v, shift) in cmyk.iter_mut().zip(self.shifts.iter()) {
            *v = (*v + shift / 100.0).clamp(0.0, 1.0);
        }
        let limit = (self.tac_limit / 100.0).max(0.5);
        let sum: f32 = cmyk.iter().sum();
        if sum > limit {
            let k = cmyk[3];
            if k >= limit {
                cmyk = [0.0, 0.0, 0.0, limit.min(1.0)];
            } else {
                let cmy: f32 = cmyk[0] + cmyk[1] + cmyk[2];
                if cmy > 1e-6 {
                    let scale = ((limit - k).max(0.0) / cmy).min(1.0);
                    for v in cmyk.iter_mut().take(3) {
                        *v *= scale;
                    }
                }
            }
        }
        cmyk
    }
}

// ---------------------------------------------------------------------------
// GCR
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GcrSettings {
    /// Strength of black generation (0..1)
    pub strength: f32,
    /// Black start: gray component at which K begins (0..0.5)
    pub black_start: f32,
    /// Width of the transition to full black build (0.1..0.9)
    pub black_width: f32,
}

impl Default for GcrSettings {
    fn default() -> Self {
        Self {
            strength: 0.65,
            black_start: 0.10,
            black_width: 0.60,
        }
    }
}

impl GcrSettings {
    /// Target K for a gray component g = 1 - max(R,G,B) in encoded sRGB.
    pub fn target_k(&self, gray: f32) -> f32 {
        let g = gray.clamp(0.0, 1.0);
        let start = self.black_start.clamp(0.0, 0.75);
        let end = (start + self.black_width.clamp(0.05, 1.0)).min(1.0);
        let t = smoothstep(start, end, g);
        (self.strength.clamp(0.0, 1.0) * t * g).clamp(0.0, 1.0)
    }
}

// ---------------------------------------------------------------------------
// Komplette Einstellungen
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub engine: Engine,
    pub intent: Intent,
    pub gamut: GamutMapping,
    pub output_profile: String,
    pub hue: HueSettings,
    pub spots: Vec<SpotAdjust>,
    pub ink: InkSettings,
    pub gcr: GcrSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: Engine::Icc,
            intent: Intent::RelativeColorimetric,
            gamut: GamutMapping::OklchLocalMinde,
            output_profile: "pso-coated-v3".to_string(),
            hue: HueSettings::default(),
            spots: Vec::new(),
            ink: InkSettings::default(),
            gcr: GcrSettings::default(),
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.hue.global_hue = self.hue.global_hue.clamp(-30.0, 30.0);
        self.hue.global_chroma = self.hue.global_chroma.clamp(-1.0, 1.0);
        self.hue.global_lightness = self.hue.global_lightness.clamp(-0.25, 0.25);
        self.hue.band_width = self.hue.band_width.clamp(5.0, 85.0);
        self.hue.band_feather = self.hue.band_feather.clamp(0.0, 95.0);
        for b in &mut self.hue.bands {
            b.hue = b.hue.clamp(-45.0, 45.0);
            b.chroma = b.chroma.clamp(-1.0, 1.0);
            b.lightness = b.lightness.clamp(-0.25, 0.25);
        }
        if self.spots.len() > 32 {
            self.spots.truncate(32);
        }
        for s in &mut self.spots {
            s.anchor_l = s.anchor_l.clamp(0.0, 1.0);
            s.anchor_c = s.anchor_c.clamp(0.0, 0.45);
            s.anchor_h = s.anchor_h.rem_euclid(360.0);
            if let Some(rgb) = &mut s.anchor_rgb {
                for v in rgb.iter_mut() {
                    *v = v.clamp(0.0, 1.0);
                }
            }
            s.hue = s.hue.clamp(-45.0, 45.0);
            s.chroma = s.chroma.clamp(-1.0, 1.0);
            s.lightness = s.lightness.clamp(-0.25, 0.25);
            for v in &mut s.cmyk {
                *v = v.clamp(-100.0, 100.0);
            }
            s.range_l = s.range_l.clamp(0.01, 0.5);
            s.range_c = s.range_c.clamp(0.01, 0.35);
            s.range_h = s.range_h.clamp(1.0, 180.0);
            s.feather = s.feather.clamp(0.0, 0.95);
            if s.name.trim().is_empty() {
                s.name = "Spot".to_string();
            }
        }
        self.ink.tac_limit = self.ink.tac_limit.clamp(150.0, 350.0);
        for s in &mut self.ink.shifts {
            *s = s.clamp(-20.0, 20.0);
        }
        self.gcr.strength = self.gcr.strength.clamp(0.0, 1.0);
        self.gcr.black_start = self.gcr.black_start.clamp(0.0, 0.5);
        self.gcr.black_width = self.gcr.black_width.clamp(0.1, 0.9);
        if self.engine == Engine::GcrOptimized {
            self.intent = Intent::RelativeColorimetric;
            self.gamut = GamutMapping::OklchLocalMinde;
        }
    }

    pub fn reset_hue(&mut self) {
        self.hue = HueSettings::default();
    }

    pub fn reset_ink(&mut self) {
        self.ink = InkSettings::default();
    }

    pub fn reset_all(&mut self) {
        let output = self.output_profile.clone();
        *self = Settings::default();
        self.output_profile = output;
    }

    pub fn effective_intent(&self) -> Intent {
        if self.engine == Engine::GcrOptimized {
            Intent::RelativeColorimetric
        } else {
            self.intent
        }
    }

    pub fn effective_gamut(&self) -> GamutMapping {
        if self.engine == Engine::GcrOptimized {
            GamutMapping::OklchLocalMinde
        } else {
            self.gamut
        }
    }

    /// Applies hue bands, global controls and spot calibrations in OKLCh.
    /// Spot weights always match against the unmodified source color.
    pub fn apply_color(&self, source: Oklab) -> Oklab {
        let adjusted = self.hue.apply(source);
        if !self.spots.iter().any(|s| s.has_oklch_adjust()) {
            return adjusted;
        }
        let src = source.to_oklch();
        let mut lch = adjusted.to_oklch();
        for spot in &self.spots {
            if !spot.has_oklch_adjust() {
                continue;
            }
            let w = spot.weight(src);
            if w > 1e-5 {
                lch.l += w * spot.lightness;
                lch.c *= 1.0 + w * spot.chroma;
                lch.h += w * spot.hue;
            }
        }
        Oklch {
            l: lch.l.clamp(0.0, 1.0),
            c: lch.c.max(0.0),
            h: lch.h.rem_euclid(360.0),
        }
        .to_oklab()
    }

    /// Weighted direct CMYK channel shifts for every spot matching the source
    /// color. Applied after separation and before global ink shifts/TAC clamp.
    pub fn apply_spot_cmyk(&self, mut cmyk: [f32; 4], source: Oklch) -> [f32; 4] {
        if !self.spots.iter().any(|s| s.has_cmyk_adjust()) {
            return cmyk;
        }
        for spot in &self.spots {
            if !spot.has_cmyk_adjust() {
                continue;
            }
            let w = spot.weight(source);
            if w <= 1e-5 {
                continue;
            }
            for i in 0..4 {
                cmyk[i] += w * spot.cmyk[i] / 100.0;
            }
        }
        cmyk.map(|v| v.clamp(0.0, 1.0))
    }

    pub fn active_spots(&self) -> usize {
        self.spots.iter().filter(|s| !s.is_neutral()).count()
    }

    pub fn load_preset(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Could not read preset '{}'", path.display()))?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .with_context(|| format!("Preset '{}' is not valid JSON", path.display()))?;
        // Accept both plain settings JSON and GUI template wrappers.
        let settings_value = match value.get("settings") {
            Some(inner) if inner.is_object() => inner.clone(),
            _ => value,
        };
        let mut settings: Settings = serde_json::from_value(settings_value)
            .with_context(|| format!("Preset '{}' is not valid settings JSON", path.display()))?;
        settings.normalize();
        Ok(settings)
    }

    pub fn save_preset(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text)
            .with_context(|| format!("Could not write preset '{}'", path.display()))?;
        Ok(())
    }

    /// Short description for TIFF tags and reports.
    pub fn summary(&self) -> String {
        let mut parts = vec![
            format!("engine={}", self.engine.short()),
            format!("intent={}", self.effective_intent().short()),
            format!("gamut={}", self.effective_gamut().short()),
            format!("profile={}", self.output_profile),
            format!("TAC={:.0}%", self.ink.tac_limit),
        ];
        if self.engine == Engine::GcrOptimized {
            parts.push(format!(
                "GCR={:.0}%/start={:.0}%/width={:.0}%",
                self.gcr.strength * 100.0,
                self.gcr.black_start * 100.0,
                self.gcr.black_width * 100.0
            ));
        }
        let hue = &self.hue;
        for (def, band) in HUE_BANDS.iter().zip(hue.bands.iter()) {
            if !band.is_neutral() {
                parts.push(format!(
                    "{}:h{:+}° c{:+}% l{:+}%",
                    def.key,
                    band.hue.round(),
                    (band.chroma * 100.0).round(),
                    (band.lightness * 100.0).round()
                ));
            }
        }
        if !hue.is_neutral() {
            parts.push(format!(
                "band={:.0}°/{:.0}°",
                hue.band_width, hue.band_feather
            ));
        }
        for spot in self.spots.iter().filter(|s| !s.is_neutral()) {
            let mut desc = format!(
                "spot#{:02X}{:02X}{:02X}",
                spot.swatch[0], spot.swatch[1], spot.swatch[2]
            );
            if spot.has_oklch_adjust() {
                desc.push_str(&format!(
                    ":h{:+} c{:+}% l{:+}%",
                    spot.hue.round(),
                    (spot.chroma * 100.0).round(),
                    (spot.lightness * 100.0).round()
                ));
            }
            if spot.has_cmyk_adjust() {
                desc.push_str(&format!(
                    ":cmyk{:+}/{:+}/{:+}/{:+}pp",
                    spot.cmyk[0].round(),
                    spot.cmyk[1].round(),
                    spot.cmyk[2].round(),
                    spot.cmyk[3].round()
                ));
            }
            if spot.include_neighbors {
                desc.push_str(&format!(
                    " nbr:L±{:.2} C±{:.2} h±{:.0}° soft{:.0}%",
                    spot.range_l,
                    spot.range_c,
                    spot.range_h,
                    spot.feather * 100.0
                ));
            }
            parts.push(desc);
        }
        if !self.ink.is_neutral() {
            parts.push(format!(
                "ink={:+.0}/{:+.0}/{:+.0}/{:+.0}pp",
                self.ink.shifts[0], self.ink.shifts[1], self.ink.shifts[2], self.ink.shifts[3]
            ));
        }
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tac_limit_is_never_exceeded() {
        let ink = InkSettings {
            tac_limit: 220.0,
            shifts: [20.0, 20.0, 20.0, 20.0],
        };
        let out = ink.apply([0.9, 0.8, 0.7, 0.9]);
        let tac: f32 = out.iter().sum::<f32>() * 100.0;
        assert!(tac <= 220.0 + 1e-3, "TAC={tac}");
        assert!(out.iter().all(|v| *v >= 0.0 && *v <= 1.0));
    }

    #[test]
    fn blue_hue_slider_only_moves_blue_band() {
        let mut hue = HueSettings::default();
        hue.bands[BLUE_BAND].hue = 15.0;
        let blue = crate::color::Oklch {
            l: 0.6,
            c: 0.15,
            h: 264.0,
        }
        .to_oklab();
        let red = crate::color::Oklch {
            l: 0.6,
            c: 0.15,
            h: 29.0,
        }
        .to_oklab();
        let blue_out = hue.apply(blue).to_oklch();
        let red_out = hue.apply(red).to_oklch();
        assert!((blue_out.h - 279.0).abs() < 0.5, "blue hue={}", blue_out.h);
        assert!((red_out.h - 29.0).abs() < 0.5, "red hue={}", red_out.h);
    }

    #[test]
    fn gcr_target_curve_is_plausible() {
        let gcr = GcrSettings::default();
        assert_eq!(gcr.target_k(0.0), 0.0);
        assert!((gcr.target_k(1.0) - gcr.strength).abs() < 1e-4);
        let mid = gcr.target_k(0.5);
        assert!(mid > 0.1 && mid < 0.4, "mid K={mid}");
    }

    #[test]
    fn gcr_engine_forces_relative_and_oklch() {
        let mut s = Settings::default();
        s.engine = Engine::GcrOptimized;
        s.intent = Intent::Perceptual;
        s.gamut = GamutMapping::Clip;
        s.normalize();
        assert_eq!(s.effective_intent(), Intent::RelativeColorimetric);
        assert_eq!(s.effective_gamut(), GamutMapping::OklchLocalMinde);
    }

    #[test]
    fn spot_calibration_matches_anchor_and_optional_gradient() {
        let anchor = Oklch {
            l: 0.6,
            c: 0.15,
            h: 264.0,
        };
        let spot = SpotAdjust {
            anchor_l: anchor.l,
            anchor_c: anchor.c,
            anchor_h: anchor.h,
            hue: 20.0,
            chroma: 0.2,
            lightness: -0.05,
            include_neighbors: true,
            range_l: 0.2,
            range_c: 0.05,
            range_h: 20.0,
            feather: 0.5,
            ..Default::default()
        };
        assert!((spot.weight(anchor) - 1.0).abs() < 1e-5);
        let lighter = Oklch { l: 0.75, ..anchor };
        let w_lighter = spot.weight(lighter);
        assert!(w_lighter > 0.2 && w_lighter < 1.0, "weight={w_lighter}");
        let adjusted = spot.adjusted_lch(lighter);
        assert!((adjusted.h - 284.0).abs() < 20.0);
        assert!(adjusted.h > lighter.h);
        let far_hue = Oklch { h: 30.0, ..anchor };
        assert_eq!(spot.weight(far_hue), 0.0);
        assert_eq!(spot.adjusted_lch(far_hue), far_hue);

        let mut tight = spot.clone();
        tight.include_neighbors = false;
        assert_eq!(tight.weight(lighter), 0.0);
        let mut disabled = spot.clone();
        disabled.enabled = false;
        assert_eq!(disabled.weight(anchor), 0.0);
        assert!(disabled.is_neutral());

        let mut settings = Settings {
            spots: vec![spot],
            ..Default::default()
        };
        settings.normalize();
        let blue = settings.apply_color(anchor.to_oklab()).to_oklch();
        assert!((blue.h - 284.0).abs() < 0.2, "blue hue={}", blue.h);
        assert!(blue.c > anchor.c);
        assert!(blue.l < anchor.l);
        let red = Oklch {
            l: 0.6,
            c: 0.15,
            h: 30.0,
        }
        .to_oklab();
        assert!((settings.apply_color(red).to_oklch().h - 30.0).abs() < 1e-4);
    }

    #[test]
    fn spot_cmyk_shifts_are_weighted_and_clamped() {
        let anchor = Oklch {
            l: 0.6,
            c: 0.15,
            h: 264.0,
        };
        let spot = SpotAdjust {
            anchor_l: anchor.l,
            anchor_c: anchor.c,
            anchor_h: anchor.h,
            cmyk: [10.0, -20.0, 5.0, 15.0],
            ..Default::default()
        };
        assert!(!spot.is_neutral());
        assert!(!spot.has_oklch_adjust());
        assert!(spot.has_cmyk_adjust());
        assert_eq!(spot.adjusted_lch(anchor), anchor);

        let settings = Settings {
            spots: vec![spot.clone()],
            ..Default::default()
        };
        let base = [0.5, 0.5, 0.4, 0.2];
        let at_anchor = settings.apply_spot_cmyk(base, anchor);
        assert!((at_anchor[0] - 0.6).abs() < 1e-5, "{at_anchor:?}");
        assert!((at_anchor[1] - 0.3).abs() < 1e-5, "{at_anchor:?}");
        assert!((at_anchor[2] - 0.45).abs() < 1e-5, "{at_anchor:?}");
        assert!((at_anchor[3] - 0.35).abs() < 1e-5, "{at_anchor:?}");
        let far = Oklch { h: 30.0, ..anchor };
        assert_eq!(settings.apply_spot_cmyk(base, far), base);

        let mut neighbor_spot = spot.clone();
        neighbor_spot.include_neighbors = true;
        neighbor_spot.range_l = 0.18;
        neighbor_spot.range_c = 0.08;
        neighbor_spot.range_h = 25.0;
        neighbor_spot.feather = 0.5;
        let neighbor_settings = Settings {
            spots: vec![neighbor_spot],
            ..Default::default()
        };
        let lighter = Oklch { l: 0.68, ..anchor };
        let at_lighter = neighbor_settings.apply_spot_cmyk(base, lighter);
        for i in 0..4 {
            assert!(
                at_lighter[i] > base[i].min(at_anchor[i]) - 1e-5
                    && at_lighter[i] < base[i].max(at_anchor[i]) + 1e-5,
                "channel {i}: base={} lighter={} anchor={}",
                base[i],
                at_lighter[i],
                at_anchor[i]
            );
        }

        let mut disabled = spot.clone();
        disabled.enabled = false;
        assert!(disabled.is_neutral());
        let disabled_settings = Settings {
            spots: vec![disabled],
            ..Default::default()
        };
        assert_eq!(disabled_settings.apply_spot_cmyk(base, anchor), base);

        let mut huge = spot;
        huge.cmyk = [100.0; 4];
        let huge_settings = Settings {
            spots: vec![huge],
            ..Default::default()
        };
        let clamped = huge_settings.apply_spot_cmyk([0.99, 0.0, 0.0, 0.0], anchor);
        assert_eq!(clamped, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn spot_fields_are_normalized() {
        let mut s = Settings {
            spots: vec![SpotAdjust {
                name: "  ".to_string(),
                anchor_l: 2.0,
                anchor_c: -1.0,
                anchor_h: 725.0,
                hue: 90.0,
                chroma: 5.0,
                lightness: -2.0,
                cmyk: [150.0, -150.0, 50.0, -0.5],
                range_l: 0.0,
                range_c: 9.0,
                range_h: 0.0,
                feather: 2.0,
                ..Default::default()
            }],
            ..Default::default()
        };
        s.normalize();
        let spot = &s.spots[0];
        assert_eq!(spot.name, "Spot");
        assert_eq!(spot.anchor_l, 1.0);
        assert_eq!(spot.anchor_c, 0.0);
        assert!((spot.anchor_h - 5.0).abs() < 1e-4);
        assert_eq!(spot.hue, 45.0);
        assert_eq!(spot.chroma, 1.0);
        assert_eq!(spot.lightness, -0.25);
        assert_eq!(spot.cmyk, [100.0, -100.0, 50.0, -0.5]);
        assert_eq!(spot.range_l, 0.01);
        assert_eq!(spot.range_c, 0.35);
        assert_eq!(spot.range_h, 1.0);
        assert_eq!(spot.feather, 0.95);
    }
}
