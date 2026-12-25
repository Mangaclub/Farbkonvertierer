//! Named GUI templates: settings plus input-profile selection, stored as JSON.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// Built-in templates compiled into the binary (display name, JSON source).
pub const BUNDLED_TEMPLATES: &[(&str, &str)] = &[(
    "PSO Coated v3 · Max Fidelity (Green & Blue)",
    include_str!("../assets/templates/pso-coated-v3-max-fidelity.json"),
)];

/// Persisted template wrapper. Plain settings files remain loadable via
/// `Settings::load_preset` as well.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Template {
    pub format: u32,
    pub name: String,
    pub settings: Settings,
    pub input: TemplateInput,
}

impl Default for Template {
    fn default() -> Self {
        Self {
            format: 1,
            name: String::new(),
            settings: Settings::default(),
            input: TemplateInput::Auto,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TemplateInput {
    #[default]
    Auto,
    Builtin {
        /// Key accepted by `BuiltinRgbSpace::from_key` (e.g. `srgb`, `display-p3`).
        space: String,
    },
    Custom {
        path: Option<String>,
        label: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateEntry {
    pub name: String,
    pub path: PathBuf,
    pub builtin: bool,
}

/// User template directory, overridable with `FARBKONVERTIERER_TEMPLATES_DIR`.
pub fn templates_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("FARBKONVERTIERER_TEMPLATES_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if cfg!(target_os = "windows") {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata)
                    .join("Farbkonvertierer")
                    .join("templates");
            }
        }
    }
    if cfg!(target_os = "macos") {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Farbkonvertierer")
                    .join("templates");
            }
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg)
                .join("farbkonvertierer")
                .join("templates");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".config")
                .join("farbkonvertierer")
                .join("templates");
        }
    }
    PathBuf::from("templates")
}

/// Makes a user-supplied template name safe for use as a file name.
pub fn sanitize_template_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.' | '(' | ')' | '+') {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.chars().count() >= 80 {
            break;
        }
    }
    let trimmed = out.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "template".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn template_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.json", sanitize_template_name(name)))
}

pub fn list_templates(dir: &Path) -> Vec<TemplateEntry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<TemplateEntry> = read
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_file())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .filter_map(|entry| {
            let name = entry.path().file_stem()?.to_string_lossy().to_string();
            if name.is_empty() {
                return None;
            }
            Some(TemplateEntry {
                name,
                path: entry.path(),
                builtin: false,
            })
        })
        .collect();
    entries.sort_by_key(|a| a.name.to_lowercase());
    entries
}

/// Built-in templates available in every installation.
pub fn bundled_templates() -> Vec<TemplateEntry> {
    let mut entries: Vec<TemplateEntry> = BUNDLED_TEMPLATES
        .iter()
        .map(|(name, _)| TemplateEntry {
            name: (*name).to_string(),
            path: PathBuf::from(*name),
            builtin: true,
        })
        .collect();
    entries.sort_by_key(|a| a.name.to_lowercase());
    entries
}

/// Built-in templates merged with user templates; a user template whose
/// sanitized name matches a built-in overrides that entry.
pub fn combined_templates(dir: &Path) -> Vec<TemplateEntry> {
    let mut entries = bundled_templates();
    for user in list_templates(dir) {
        let key = sanitize_template_name(&user.name).to_lowercase();
        if let Some(existing) = entries
            .iter_mut()
            .find(|entry| sanitize_template_name(&entry.name).to_lowercase() == key)
        {
            *existing = user;
        } else {
            entries.push(user);
        }
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

pub fn save_template(dir: &Path, name: &str, template: &Template) -> Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Enter a template name first.");
    }
    std::fs::create_dir_all(dir)
        .with_context(|| format!("Could not create template folder '{}'", dir.display()))?;
    let path = template_path(dir, name);
    let mut stored = template.clone();
    stored.format = 1;
    stored.name = name.to_string();
    stored.settings.normalize();
    let text = serde_json::to_string_pretty(&stored)?;
    std::fs::write(&path, text)
        .with_context(|| format!("Could not write template '{}'", path.display()))?;
    Ok(path)
}

pub fn load_template(path: &Path) -> Result<Template> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("Could not read template '{}'", path.display()))?;
    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Template")
        .to_string();
    parse_template_text(&text, &path.display().to_string(), &fallback_name)
}

pub fn load_template_entry(entry: &TemplateEntry) -> Result<Template> {
    if entry.builtin {
        let (_, text) = BUNDLED_TEMPLATES
            .iter()
            .find(|(name, _)| *name == entry.name)
            .with_context(|| format!("Unknown built-in template '{}'", entry.name))?;
        parse_template_text(text, &entry.name, &entry.name)
    } else {
        load_template(&entry.path)
    }
}

/// Loads a preset from a JSON file, or a built-in template when `source` names one.
pub fn load_preset_or_bundled(source: &Path) -> Result<Settings> {
    if source.is_file() {
        return Settings::load_preset(source);
    }
    if let Some(name) = source.to_str() {
        let wanted = name.trim();
        if let Some((bundled_name, text)) = BUNDLED_TEMPLATES.iter().find(|(bundled, _)| {
            bundled.eq_ignore_ascii_case(wanted)
                || sanitize_template_name(bundled).eq_ignore_ascii_case(wanted)
        }) {
            return Ok(parse_template_text(text, bundled_name, bundled_name)?.settings);
        }
    }
    Settings::load_preset(source)
}

fn parse_template_text(text: &str, label: &str, fallback_name: &str) -> Result<Template> {
    let value: serde_json::Value = serde_json::from_str(text)
        .with_context(|| format!("Template '{label}' is not valid JSON"))?;
    let mut template: Template = if value.get("settings").is_some() {
        serde_json::from_value(value)
            .with_context(|| format!("Template '{label}' is not a valid template"))?
    } else {
        let settings: Settings = serde_json::from_value(value)
            .with_context(|| format!("Template '{label}' is not valid settings JSON"))?;
        Template {
            name: fallback_name.to_string(),
            settings,
            ..Default::default()
        }
    };
    template.settings.normalize();
    if template.name.trim().is_empty() {
        template.name = fallback_name.to_string();
    }
    Ok(template)
}

pub fn delete_template(path: &Path) -> Result<()> {
    std::fs::remove_file(path)
        .with_context(|| format!("Could not delete template '{}'", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_roundtrip_preserves_settings_and_input() {
        let dir = std::env::temp_dir().join("farbkonvertierer-template-test");
        let _ = std::fs::remove_dir_all(&dir);
        let mut settings = Settings::default();
        settings.hue.global_hue = 5.0;
        settings.spots.push(crate::settings::SpotAdjust {
            name: "Blue".to_string(),
            anchor_l: 0.6,
            anchor_c: 0.15,
            anchor_h: 264.0,
            hue: 12.0,
            cmyk: [5.0, -3.0, 2.0, 1.0],
            anchor_rgb: Some([0.1, 0.2, 0.8]),
            include_neighbors: true,
            range_l: 0.2,
            ..Default::default()
        });
        let template = Template {
            name: "Blue print".to_string(),
            settings,
            input: TemplateInput::Builtin {
                space: "display-p3".to_string(),
            },
            ..Default::default()
        };
        let path = save_template(&dir, "Blue print", &template).unwrap();
        assert_eq!(path.file_name().unwrap(), "Blue print.json");
        let loaded = load_template(&path).unwrap();
        assert_eq!(loaded.name, "Blue print");
        assert_eq!(loaded.settings.hue.global_hue, 5.0);
        assert_eq!(loaded.settings.spots.len(), 1);
        assert_eq!(loaded.settings.spots[0].hue, 12.0);
        assert_eq!(loaded.settings.spots[0].cmyk, [5.0, -3.0, 2.0, 1.0]);
        assert_eq!(loaded.settings.spots[0].anchor_rgb, Some([0.1, 0.2, 0.8]));
        assert!(loaded.settings.spots[0].include_neighbors);
        assert_eq!(loaded.input, template.input);

        let list = list_templates(&dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Blue print");

        let preset = Settings::load_preset(&path).unwrap();
        assert_eq!(preset.spots.len(), 1);
        assert_eq!(preset.hue.global_hue, 5.0);

        delete_template(&path).unwrap();
        assert!(list_templates(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_max_fidelity_template_targets_pso_coated_v3() {
        let entries = bundled_templates();
        let entry = entries
            .iter()
            .find(|e| e.name.contains("Max Fidelity"))
            .expect("bundled max-fidelity template");
        assert!(entry.builtin);
        let template = load_template_entry(entry).unwrap();
        let s = &template.settings;
        assert_eq!(s.output_profile, "pso-coated-v3");
        assert_eq!(s.engine, crate::settings::Engine::Icc);
        assert_eq!(s.intent, crate::settings::Intent::RelativeColorimetric);
        assert_eq!(s.gamut, crate::settings::GamutMapping::Profile);
        assert_eq!(s.ink.tac_limit, 300.0);
        assert_eq!(s.spots.len(), 2);
        assert!(
            s.spots
                .iter()
                .all(|spot| spot.enabled && spot.include_neighbors)
        );
        assert!(s.spots[0].range_c <= 0.1 && s.spots[1].range_c <= 0.1);
        assert!(s.spots[1].chroma < 0.0);
        assert_eq!(s.spots[1].cmyk, [0.0, 0.0, -5.0, 0.0]);
        assert_eq!(template.input, TemplateInput::Auto);
    }

    #[test]
    fn builtin_template_name_works_as_cli_preset() {
        let name = bundled_templates()[0].name.clone();
        let from_name = load_preset_or_bundled(Path::new(&name)).unwrap();
        assert_eq!(from_name.output_profile, "pso-coated-v3");
        assert_eq!(from_name.spots.len(), 2);
        let sanitized = sanitize_template_name(&name);
        let from_sanitized = load_preset_or_bundled(Path::new(&sanitized)).unwrap();
        assert_eq!(from_sanitized.output_profile, "pso-coated-v3");
        assert!(load_preset_or_bundled(Path::new("Missing preset.json")).is_err());
    }

    #[test]
    fn user_template_overrides_builtin_with_same_name() {
        let dir = std::env::temp_dir().join("farbkonvertierer-template-override-test");
        let _ = std::fs::remove_dir_all(&dir);
        let name = bundled_templates()[0].name.clone();
        let mut settings = Settings::default();
        settings.ink.tac_limit = 280.0;
        let template = Template {
            name: name.clone(),
            settings,
            ..Default::default()
        };
        save_template(&dir, &name, &template).unwrap();
        let combined = combined_templates(&dir);
        let builtins = combined.iter().filter(|entry| entry.builtin).count();
        assert_eq!(builtins, bundled_templates().len() - 1);
        let loaded = combined
            .iter()
            .find(|entry| !entry.builtin && entry.path.starts_with(&dir))
            .expect("user override entry");
        assert_eq!(loaded.name, sanitize_template_name(&name));
        let template = load_template_entry(loaded).unwrap();
        assert_eq!(template.settings.ink.tac_limit, 280.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_preset_json_can_be_loaded_as_template() {
        let dir = std::env::temp_dir().join("farbkonvertierer-template-plain-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Plain preset.json");
        let mut settings = Settings::default();
        settings.ink.tac_limit = 280.0;
        settings.save_preset(&path).unwrap();
        let template = load_template(&path).unwrap();
        assert_eq!(template.name, "Plain preset");
        assert_eq!(template.settings.ink.tac_limit, 280.0);
        assert_eq!(template.input, TemplateInput::Auto);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn template_names_are_sanitized() {
        assert_eq!(sanitize_template_name("  ../evil/name  "), "_evil_name");
        assert_eq!(sanitize_template_name("Print · Blue"), "Print _ Blue");
        assert_eq!(sanitize_template_name("   "), "template");
    }
}
