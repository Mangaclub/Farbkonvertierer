//! Named GUI templates: settings plus input-profile selection, stored as JSON.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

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
            })
        })
        .collect();
    entries.sort_by_key(|a| a.name.to_lowercase());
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
    let value: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("Template '{}' is not valid JSON", path.display()))?;
    let file_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Template")
        .to_string();
    let mut template: Template = if value.get("settings").is_some() {
        serde_json::from_value(value)
            .with_context(|| format!("Template '{}' is not a valid template", path.display()))?
    } else {
        let settings: Settings = serde_json::from_value(value)
            .with_context(|| format!("Template '{}' is not valid settings JSON", path.display()))?;
        Template {
            name: file_name.clone(),
            settings,
            ..Default::default()
        }
    };
    template.settings.normalize();
    if template.name.trim().is_empty() {
        template.name = file_name;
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
