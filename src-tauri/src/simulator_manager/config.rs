//! Project-committed simulator configuration: `.proofstack/simulator.json`.

use super::allowlist::{self, SlimProfileKind};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSimulatorConfig {
    pub profile: String,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub keep_features: Vec<String>,
}

impl Default for ProjectSimulatorConfig {
    fn default() -> Self {
        Self {
            profile: SlimProfileKind::Balanced.as_str().to_string(),
            requires: Vec::new(),
            device: None,
            runtime: Some("latest".into()),
            keep_features: Vec::new(),
        }
    }
}

pub fn config_path(project_root: &Path) -> PathBuf {
    project_root.join(".proofstack").join("simulator.json")
}

pub fn load(project_root: &Path) -> Result<ProjectSimulatorConfig, String> {
    let path = config_path(project_root);
    if !path.exists() {
        return Ok(ProjectSimulatorConfig::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("Could not read .proofstack/simulator.json: {error}"))?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<ProjectSimulatorConfig, String> {
    let config: ProjectSimulatorConfig = serde_json::from_str(text)
        .map_err(|_| "`.proofstack/simulator.json` is not valid JSON.".to_string())?;
    SlimProfileKind::parse(&config.profile)?;
    allowlist::resolve_features(&config.requires)?;
    allowlist::resolve_features(&config.keep_features)?;
    Ok(config)
}

pub fn save(project_root: &Path, config: &ProjectSimulatorConfig) -> Result<(), String> {
    SlimProfileKind::parse(&config.profile)?;
    allowlist::resolve_features(&config.requires)?;
    let dir = project_root.join(".proofstack");
    fs::create_dir_all(&dir).map_err(|error| format!("Could not create .proofstack: {error}"))?;
    let body = serde_json::to_string_pretty(config)
        .map_err(|error| format!("Could not encode simulator config: {error}"))?;
    fs::write(config_path(project_root), body)
        .map_err(|error| format!("Could not write .proofstack/simulator.json: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_profile_is_rejected() {
        assert!(parse(r#"{"profile":"turbo"}"#).is_err());
    }

    #[test]
    fn unknown_requires_is_rejected() {
        assert!(parse(r#"{"profile":"balanced","requires":["telepathy"]}"#).is_err());
    }

    #[test]
    fn balanced_default_parses() {
        let config = parse(r#"{"profile":"balanced","requires":["push","universal-links"],"device":"iPhone 17 Pro","runtime":"latest"}"#).unwrap();
        assert_eq!(config.profile, "balanced");
        assert_eq!(config.requires, vec!["push", "universal-links"]);
    }
}
