//! A starting point for the game engine.

use std::path::PathBuf;

/// Settings for the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// Asset directory, relative to the process's working directory if not absolute.
    pub asset_root: PathBuf,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            asset_root: PathBuf::from("assets"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn default_config_uses_workspace_assets_directory() {
        assert_eq!(EngineConfig::default().asset_root, Path::new("assets"));
    }
}
