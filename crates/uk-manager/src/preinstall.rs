use std::path::PathBuf;
use std::sync::Arc;
use anyhow_ext::{Context, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use uk_content::util::HashMap;
use crate::settings::Settings;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct PreinstallCache {
    path: PathBuf,
    mods: HashMap<usize, PathBuf>,
}

impl PreinstallCache {
    pub fn init(settings: &Arc<RwLock<Settings>>) -> Result<Self> {
        let cache_path = settings.read().cache_dir();
        let manifest_path = cache_path.join("mods.yml");
        if !manifest_path.exists() {
            let cache = Self {
                path: cache_path.clone(),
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
            let mut cache = std::fs::read_to_string(&manifest_path)
                .context("Failed to read cache manifest")
                .and_then(|t|
                    serde_yaml::from_str::<PreinstallCache>(&t)
                        .context("Failed to parse cache manifest")
                )?;
            // Check for stale entries, e.g. a user deleted something
            let temp = cache.mods.clone();
            cache.mods.retain(|_, v| v.exists());
            if cache.mods != temp {
                cache.save()?;
            }
            Ok(cache)
        }
    }

    pub fn save(&self) -> Result<()> {
        let manifest_path = self.path.join("mods.yml");
        std::fs::create_dir_all(&self.path)?;
        std::fs::write(
            &manifest_path,
            serde_yaml::to_string(self)
                .context("Failed to serialize preinstall cache")?
        ).context("Failed to write preinstall cache")
    }

    pub fn get(&self, hash: usize) -> Option<&PathBuf> {
        let path = self.mods.get(&hash);
        path.and_then(|p| {
            if p.exists() { // Maybe a user deletes an archive from the folder but not from mods.yml
                Some(p)
            } else {
                None
            }
        })
    }

    pub fn insert(&mut self, hash: usize, path: PathBuf) -> Option<PathBuf> {
        if let (Some(parent), Some(file_name)) = (path.parent(), path.file_name()) &&
            parent != self.path.as_path() {
            let cache_file = self.path.join(file_name);
            if cache_file.exists() {
                std::fs::remove_file(&cache_file).ok()?;
            }
            std::fs::copy(&path, &cache_file).ok()?;
            let ret = self.mods.insert(hash, cache_file);
            self.save().ok()?;
            ret
        } else {
            None
        }
    }
}