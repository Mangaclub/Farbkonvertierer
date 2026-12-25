//! Konvertierungs-Einstellungen, Presets und Slider-Logik.

use std::path::Path;

use anyhow::{Context, Result};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::color::{Oklab, Oklch, band_weight, smoothstep};

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
#[value(rename_all = "kebab-case")]
pub enum Engine {
    /// Farbmetrische Trennung über das ICC-Ausgabeprofil (B2A/A2B).
    #[default]
    Icc,
    /// Farbmetrische GCR-Optimierung: K wird vorgegeben, CMY wird gegen das
    /// ICC-Vorwärtsmodell (CMYK → PCS) gelöst.
    #[value(alias = "gcr")]
    GcrOptimized,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Icc => "ICC-Profil (farbmetrisch)",
            Engine::GcrOptimized => "GCR-Optimierung (ICC-Vorwärtsmodell)",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Engine::Icc => "ICC",
            Engine::GcrOptimized => "GCR-Optimiert",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Engine::Icc => {
                "Nutzt die B2A-Tabellen des CMYK-Profils mit Rendering-Intent, BPC und optionalem OKLCh-Gamut-Mapping."
            }
            Engine::GcrOptimized => {
                "Vorgabe eines Schwarzaufbaus (GCR) und farbmetrische Lösung der CMY-Werte über die A2B-Tabellen des Profils. Immer relativ farbmetrisch + OKLCh Local-MINDE."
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
            Intent::Perceptual => "Perzeptuell",
            Intent::RelativeColorimetric => "Relativ farbmetrisch",
            Intent::Saturation => "Sättigung",
            Intent::AbsoluteColorimetric => "Absolut farbmetrisch",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Intent::Perceptual => "perzeptuell",
            Intent::RelativeColorimetric => "relativ",
            Intent::Saturation => "sättigung",
            Intent::AbsoluteColorimetric => "absolut",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Intent::Perceptual => {
                "Der Intent des Profils übernimmt das Gamut-Mapping; alle Farben werden in den druckbaren Bereich abgebildet."
            }
            Intent::RelativeColorimetric => {
                "Farben innerhalb des Gamuts bleiben exakt; Medienweiß wird auf Papierweiß abgebildet. Ideal mit OKLCh Local-MINDE."
            }
            Intent::Saturation => {
                "Erhält Sättigung statt Farbton; für Geschäftsgrafiken, nicht für Fotofarbtreue."
            }
            Intent::AbsoluteColorimetric => {
                "Simuliert das Papierweiß mit; für Proof-Anwendungen, bei denen das Medium Teil der Farbe ist."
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
    /// Kein eigenes Gamut-Mapping: der gewählte ICC-Intent entscheidet.
    Profile,
    /// CSS Color 4 Gamut Mapping in OKLCh (Local-MINDE, JND = 0.02).
    #[default]
    #[value(name = "oklch", alias = "oklch-local-minde")]
    OklchLocalMinde,
    /// Direktes Abschneiden (klassisches Clipping).
    Clip,
}

impl GamutMapping {
    pub fn label(self) -> &'static str {
        match self {
            GamutMapping::Profile => "Profil-Intent",
            GamutMapping::OklchLocalMinde => "OKLCh Local-MINDE",
            GamutMapping::Clip => "Hartes Clipping",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            GamutMapping::Profile => "profil",
            GamutMapping::OklchLocalMinde => "oklch",
            GamutMapping::Clip => "clip",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            GamutMapping::Profile => {
                "Überlässt das Gamut-Mapping vollständig dem ICC-Profil bzw. Rendering-Intent."
            }
            GamutMapping::OklchLocalMinde => {
                "Aktueller CSS Color 4 Algorithmus: Chroma wird in OKLCh binär reduziert, bis die Profil-Rückabbildung innerhalb der JND (ΔEOK ≤ 0,02) liegt. Farbton und Helligkeit bleiben erhalten."
            }
            GamutMapping::Clip => {
                "Schneidet Farben außerhalb des Druckgamuts hart ab – kann Farbtonverschiebungen und Banding erzeugen."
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

/// Bandzentren in OKLCh-Hue (Grad). Die Werte entsprechen den sRGB-Primären/Sekundären.
pub const HUE_BANDS: [HueBandDef; 7] = [
    HueBandDef {
        key: "red",
        name: "Rot",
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
        name: "Gelb",
        center: 109.77,
        swatch: [240, 214, 64],
    },
    HueBandDef {
        key: "green",
        name: "Grün",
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
        name: "Blau",
        center: 264.05,
        swatch: [55, 100, 240],
    },
    HueBandDef {
        key: "violet",
        name: "Violett",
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
    /// Sättigungs-/Chroma-Faktor (-1..+1; UI zeigt %)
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
    /// Globale Chroma-Änderung (-1..+1)
    pub global_chroma: f32,
    /// Globale Helligkeitsänderung in OKLab-L (-0.25..+0.25)
    pub global_lightness: f32,
    /// Breite des festen Kerns eines Hue-Bandes in Grad (10..80)
    pub band_width: f32,
    /// Weicher Auslauf des Bandes in Grad (5..90)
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
    /// Stärke der Schwarzzerlegung (0..1)
    pub strength: f32,
    /// Schwarzstart: ab welchem Grauanteil K einsetzt (0..0.5)
    pub black_start: f32,
    /// Breite des Übergangs bis zum vollen Schwarzaufbau (0.1..0.9)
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
    /// Ziel-K für einen Grauanteil g = 1 - max(R,G,B) in kodiertem sRGB.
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

    pub fn load_preset(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Preset '{}' konnte nicht gelesen werden", path.display()))?;
        let mut settings: Settings = serde_json::from_str(&text)
            .with_context(|| format!("Preset '{}' ist kein gültiges JSON", path.display()))?;
        settings.normalize();
        Ok(settings)
    }

    pub fn save_preset(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text).with_context(|| {
            format!(
                "Preset '{}' konnte nicht geschrieben werden",
                path.display()
            )
        })?;
        Ok(())
    }

    /// Kurzbeschreibung für TIFF-Tags und Reports.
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
}
