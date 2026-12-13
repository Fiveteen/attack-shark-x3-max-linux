//! Persistent application configuration and state storage.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::macros::MacroItem;
use crate::profiles::{Profile, ProfileManager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub profiles: ProfileManager,
    pub macros: Vec<MacroItem>,
    pub auto_connect: bool,
    pub dark_theme: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            profiles: ProfileManager::default(),
            macros: vec![MacroItem::default()],
            auto_connect: true,
            dark_theme: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("attack-shark-x3");
        path.push("config.toml");
        path
    }

    pub fn exports_dir() -> PathBuf {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("attack-shark-x3");
        path.push("exports");
        path
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(content) = fs::read_to_string(&path) {
                if let Ok(mut cfg) = toml::from_str::<Self>(&content) {
                    for p in &mut cfg.profiles.profiles {
                        p.sensor.normalize();
                    }
                    return cfg;
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        fs::write(&path, content)?;
        Ok(())
    }

    pub fn export_profile(profile: &Profile) -> Result<PathBuf> {
        let dir = Self::exports_dir();
        fs::create_dir_all(&dir)?;
        let safe_name: String = profile
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let filename = if safe_name.is_empty() {
            "profile.json".to_string()
        } else {
            format!("{safe_name}.json")
        };
        let path = dir.join(filename);
        let json = serde_json::to_string_pretty(profile)?;
        fs::write(&path, json)?;
        Ok(path)
    }

    pub fn import_latest_profile() -> Result<(Profile, PathBuf)> {
        let dir = Self::exports_dir();
        if !dir.exists() {
            bail!("No .json in exports/");
        }
        let mut json_files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                json_files.push((mtime, path));
            }
        }
        if json_files.is_empty() {
            bail!("No .json in exports/");
        }
        json_files.sort_by(|a, b| b.0.cmp(&a.0));
        let path = json_files[0].1.clone();
        let content = fs::read_to_string(&path)?;
        let mut profile: Profile = serde_json::from_str(&content)
            .map_err(|_| anyhow::anyhow!("Invalid profile JSON"))?;
        profile.sensor.normalize();
        Ok((profile, path))
    }
}
