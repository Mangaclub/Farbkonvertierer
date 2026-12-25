//! ICC-Profilverwaltung: gebündelte ECI-Druckprofile und eigene Profile.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use moxcms::{ColorProfile, DataColorSpace, ProfileText};

use crate::color::BuiltinRgbSpace;

pub const PSO_COATED_V3: &[u8] = include_bytes!("../assets/profiles/PSOcoated_v3.icc");
pub const PSO_UNCOATED_V3: &[u8] = include_bytes!("../assets/profiles/PSOuncoated_v3_FOGRA52.icc");
pub const ECICMYK_V2: &[u8] = include_bytes!("../assets/profiles/eciCMYK_v2.icc");

#[derive(Clone, Copy, Debug)]
pub struct BundledProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub default_tac: f32,
    pub bytes: &'static [u8],
}

pub const BUNDLED_OUTPUT_PROFILES: [BundledProfile; 3] = [
    BundledProfile {
        id: "pso-coated-v3",
        name: "PSO Coated v3 (FOGRA51)",
        description: "ISO 12647-2:2013 · Premium gestrichenes Papier · TAC 300 %",
        default_tac: 300.0,
        bytes: PSO_COATED_V3,
    },
    BundledProfile {
        id: "pso-uncoated-v3",
        name: "PSO Uncoated v3 (FOGRA52)",
        description: "ISO 12647-2:2013 · Naturpapier · TAC 300 %",
        default_tac: 300.0,
        bytes: PSO_UNCOATED_V3,
    },
    BundledProfile {
        id: "ecicmyk-v2",
        name: "eciCMYK v2 (FOGRA53/59)",
        description: "Medienneutraler CMYK-Austauschfarbraum (FOGRA53/FOGRA59)",
        default_tac: 300.0,
        bytes: ECICMYK_V2,
    },
];

pub fn bundled_output(id: &str) -> Option<&'static BundledProfile> {
    BUNDLED_OUTPUT_PROFILES.iter().find(|p| p.id == id)
}

static PROFILE_CACHE: OnceLock<Mutex<HashMap<String, Arc<ColorProfile>>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, Arc<ColorProfile>>> {
    PROFILE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn parse_profile(bytes: &[u8]) -> Result<ColorProfile> {
    ColorProfile::new_from_slice(bytes).context("ICC-Profil konnte nicht gelesen werden")
}

fn load_cached(key: &str, bytes: &[u8]) -> Result<Arc<ColorProfile>> {
    if let Some(found) = cache().lock().unwrap().get(key) {
        return Ok(found.clone());
    }
    let parsed = Arc::new(parse_profile(bytes)?);
    cache()
        .lock()
        .unwrap()
        .insert(key.to_string(), parsed.clone());
    Ok(parsed)
}

pub fn load_bundled_output(id: &str) -> Result<Arc<ColorProfile>> {
    let info = bundled_output(id).with_context(|| format!("Unbekanntes Ausgabeprofil '{id}'"))?;
    load_cached(info.id, info.bytes)
}

pub fn load_output_from_path(path: &Path) -> Result<(Arc<ColorProfile>, Vec<u8>, String)> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Profil '{}' konnte nicht gelesen werden", path.display()))?;
    let key = format!("custom-out:{}:{}", path.display(), bytes.len());
    let profile = load_cached(&key, &bytes)?;
    validate_output(&profile)
        .with_context(|| format!("'{}' ist kein CMYK-Ausgabeprofil", path.display()))?;
    let label = profile_description(&profile);
    Ok((profile, bytes, label))
}

pub fn validate_output(profile: &ColorProfile) -> Result<()> {
    if profile.color_space != DataColorSpace::Cmyk {
        bail!(
            "Ausgabeprofil muss den Farbraum CMYK haben (gefunden: {:?})",
            profile.color_space
        );
    }
    if profile.lut_b_to_a_perceptual.is_none()
        && profile.lut_b_to_a_colorimetric.is_none()
        && profile.lut_b_to_a_saturation.is_none()
    {
        bail!("Ausgabeprofil enthält keine B2A-LUT (PCS → CMYK)");
    }
    Ok(())
}

pub fn validate_input(profile: &ColorProfile) -> Result<()> {
    if profile.color_space != DataColorSpace::Rgb {
        bail!(
            "Eingabeprofil muss den Farbraum RGB haben (gefunden: {:?}). Graustufen werden über sRGB eingelesen.",
            profile.color_space
        );
    }
    Ok(())
}

pub fn load_input_from_icc(bytes: Vec<u8>) -> Result<InputProfileSpec> {
    let profile = parse_profile(&bytes)?;
    validate_input(&profile)?;
    let description = profile_description(&profile);
    let builtin = detect_builtin(&description);
    Ok(InputProfileSpec {
        label: description.clone(),
        description,
        kind: InputProfileKind::Icc {
            profile: Arc::new(profile),
            icc_bytes: Arc::new(bytes),
        },
        detected_builtin: builtin,
    })
}

pub fn profile_description(profile: &ColorProfile) -> String {
    let raw = match &profile.description {
        Some(ProfileText::PlainString(s)) => s.clone(),
        Some(ProfileText::Localizable(items)) => items
            .iter()
            .find(|l| !l.value.is_empty())
            .map(|l| l.value.clone())
            .unwrap_or_default(),
        Some(ProfileText::Description(d)) => {
            if !d.unicode_string.is_empty() {
                d.unicode_string.clone()
            } else {
                d.ascii_string.clone()
            }
        }
        None => String::new(),
    };
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.is_empty() {
        "Unbenanntes ICC-Profil".to_string()
    } else {
        cleaned
    }
}

/// Erkennt gängige RGB-Profilnamen, damit die exakte Matrix/TRC-Pipeline genutzt werden kann.
pub fn detect_builtin(description: &str) -> Option<BuiltinRgbSpace> {
    let d = description.to_ascii_lowercase();
    if d.contains("srgb") || d.contains("iec61966") || d.contains("iec 61966") {
        Some(BuiltinRgbSpace::Srgb)
    } else if d.contains("display p3") || d.contains("displayp3") {
        Some(BuiltinRgbSpace::DisplayP3)
    } else if d.contains("adobe rgb") || d.contains("adobergb") {
        Some(BuiltinRgbSpace::AdobeRgb)
    } else if d.contains("prophoto") || d.contains("romm") {
        Some(BuiltinRgbSpace::ProPhoto)
    } else if d.contains("rec. 2020") || d.contains("rec2020") || d.contains("bt.2020") {
        Some(BuiltinRgbSpace::Rec2020)
    } else {
        None
    }
}

#[derive(Clone)]
pub enum InputProfileKind {
    Builtin(BuiltinRgbSpace),
    Icc {
        profile: Arc<ColorProfile>,
        icc_bytes: Arc<Vec<u8>>,
    },
}

#[derive(Clone)]
pub struct InputProfileSpec {
    pub label: String,
    pub description: String,
    pub kind: InputProfileKind,
    /// Für eingebettete ICC-Profile: erkannte Standardprimaries für die exakte Pipeline.
    pub detected_builtin: Option<BuiltinRgbSpace>,
}

impl InputProfileSpec {
    pub fn builtin(space: BuiltinRgbSpace) -> Self {
        Self {
            label: space.label().to_string(),
            description: format!("Eingebauter Farbraum · {}", space.oklch_name()),
            kind: InputProfileKind::Builtin(space),
            detected_builtin: Some(space),
        }
    }

    pub fn srgb() -> Self {
        Self::builtin(BuiltinRgbSpace::Srgb)
    }

    pub fn effective_builtin(&self) -> Option<BuiltinRgbSpace> {
        match &self.kind {
            InputProfileKind::Builtin(space) => Some(*space),
            InputProfileKind::Icc { .. } => self.detected_builtin,
        }
    }

    pub fn icc_bytes(&self) -> Option<Arc<Vec<u8>>> {
        match &self.kind {
            InputProfileKind::Icc { icc_bytes, .. } => Some(icc_bytes.clone()),
            InputProfileKind::Builtin(_) => None,
        }
    }

    pub fn is_custom_icc(&self) -> bool {
        matches!(self.kind, InputProfileKind::Icc { .. }) && self.detected_builtin.is_none()
    }

    pub fn moxcms_profile(&self) -> Result<Arc<ColorProfile>> {
        match &self.kind {
            InputProfileKind::Builtin(space) => Ok(Arc::new(builtin_profile(*space))),
            InputProfileKind::Icc { profile, .. } => Ok(profile.clone()),
        }
    }
}

pub fn builtin_profile(space: BuiltinRgbSpace) -> ColorProfile {
    match space {
        BuiltinRgbSpace::Srgb => ColorProfile::new_srgb(),
        BuiltinRgbSpace::DisplayP3 => ColorProfile::new_display_p3(),
        BuiltinRgbSpace::AdobeRgb => ColorProfile::new_adobe_rgb(),
        BuiltinRgbSpace::ProPhoto => ColorProfile::new_pro_photo_rgb(),
        BuiltinRgbSpace::Rec2020 => ColorProfile::new_bt2020(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_profiles_parse_and_are_cmyk() {
        for info in BUNDLED_OUTPUT_PROFILES {
            let profile = load_bundled_output(info.id).unwrap();
            assert_eq!(profile.color_space, DataColorSpace::Cmyk);
            assert!(profile.lut_b_to_a_perceptual.is_some());
            assert!(profile.lut_b_to_a_colorimetric.is_some());
            eprintln!("{} -> {}", info.id, profile_description(&profile));
        }
    }

    #[test]
    fn detects_common_descriptions() {
        assert_eq!(
            detect_builtin("sRGB IEC61966-2.1"),
            Some(BuiltinRgbSpace::Srgb)
        );
        assert_eq!(
            detect_builtin("Display P3"),
            Some(BuiltinRgbSpace::DisplayP3)
        );
        assert_eq!(
            detect_builtin("Adobe RGB (1998)"),
            Some(BuiltinRgbSpace::AdobeRgb)
        );
        assert_eq!(
            detect_builtin("ProPhoto RGB"),
            Some(BuiltinRgbSpace::ProPhoto)
        );
        assert_eq!(detect_builtin("Rec. 2020"), Some(BuiltinRgbSpace::Rec2020));
    }
}
