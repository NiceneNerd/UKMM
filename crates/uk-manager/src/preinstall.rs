use std::path::PathBuf;
use anyhow_ext::{Context, Result};
use serde::{Deserialize, Serialize};
use uk_content::util::HashMap;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct PreinstallCache {
    mods: HashMap<usize, PathBuf>,
}

impl PreinstallCache {
    pub fn init(cache_dir: impl Into<PathBuf>) -> Result<Self> {
        let cache_path = cache_dir.into();
        let manifest_path = cache_path.join("mods.yml");
        if !manifest_path.exists() {
            let cache = Self {
                mods: Default::default(),
            };
            std::fs::create_dir_all(&cache_path)?;
            std::fs::write(
                &manifest_path,
                serde_yaml::to_string(&cache)
                    .context("Failed to serialize preinstall cache")?
            )?;
            Ok(cache)
        } else {
            std::fs::read_to_string(&manifest_path)
                .context("Failed to read cache manifest")
                .and_then(|t|
                    serde_yaml::from_str::<PreinstallCache>(&t)
                        .context("Failed to parse cache manifest")
                )
        }
    }

    pub fn save(&self, cache_dir: impl Into<PathBuf>) -> Result<()> {
        let cache_path = cache_dir.into();
        let manifest_path = cache_path.join("mods.yml");
        std::fs::create_dir_all(&cache_path)?;
        std::fs::write(
            &manifest_path,
            serde_yaml::to_string(self)
                .context("Failed to serialize preinstall cache")?
        ).context("Failed to write preinstall cache")
    }

    #[inline]
    pub fn get(&self, hash: usize) -> Option<&PathBuf> {
        self.mods.get(&hash)
    }
    
    #[inline]
    pub fn insert(&mut self, hash: usize, path: PathBuf) -> Option<PathBuf> {
        self.mods.insert(hash, path)
    }
}