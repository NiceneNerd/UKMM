use std::{io::Write as _, path::PathBuf, sync::Arc};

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
            cache.save()?;
            Ok(cache)
        } else {
            let mut cache = std::fs::read_to_string(&manifest_path)
                .context("Failed to read cache manifest")
                .and_then(|t| {
                    uk_util::yaml::from_str::<PreinstallCache>(&t)
                        .context("Failed to parse cache manifest")
                })?;
            cache.path = cache_path;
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
        let yaml =
            uk_util::yaml::to_string(self).context("Failed to serialize preinstall cache")?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.path)
            .context("Failed to create temporary preinstall cache manifest")?;
        temp.write_all(yaml.as_bytes())
            .context("Failed to write temporary preinstall cache manifest")?;
        temp.persist(&manifest_path)
            .map(|_| ())
            .map_err(|error| error.error)
            .context("Failed to write preinstall cache")
    }

    pub fn get(&self, hash: usize) -> Option<&PathBuf> {
        self.mods.get(&hash).filter(|path| path.exists())
    }

    pub fn insert(&mut self, hash: usize, path: PathBuf) -> Result<Option<PathBuf>> {
        let Some(file_name) = path.file_name() else {
            return Ok(None);
        };
        if !path.is_file() {
            return Ok(None);
        }
        if self.mods.get(&hash) == Some(&path) {
            return Ok(None);
        }
        let mut name = std::ffi::OsString::from(format!("{hash}-"));
        name.push(file_name);
        let cache_file = self.path.join(name);
        crate::util::atomic_copy(&path, &cache_file)?;
        let previous = self.mods.insert(hash, cache_file);
        if let Err(error) = self.save() {
            match &previous {
                Some(path) => self.mods.insert(hash, path.clone()),
                None => self.mods.remove(&hash),
            };
            return Err(error);
        }
        Ok(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_save_restores_the_previous_index() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let settings = Settings::load_from(&dir.path().join("settings.yml"));
        let mut cache = PreinstallCache::init(&settings).expect("initial cache");
        let first = dir.path().join("first.zip");
        let second = dir.path().join("second.zip");
        std::fs::write(&first, b"first").expect("write first source");
        std::fs::write(&second, b"second").expect("write second source");
        cache.insert(1, first).expect("cache first source");

        let manifest_path = cache.path.join("mods.yml");
        let saved_path = cache.path.join("mods.yml.saved");
        std::fs::rename(&manifest_path, &saved_path).expect("move manifest aside");
        std::fs::create_dir(&manifest_path).expect("block manifest path with a directory");
        std::fs::write(manifest_path.join("keep"), b"not empty").expect("write marker");

        let error = cache
            .insert(2, second)
            .expect_err("saving over a directory must fail");
        assert!(
            cache.get(2).is_none(),
            "failed save must not add index 2: {error:#}"
        );
        assert!(
            cache.get(1).is_some(),
            "failed save must keep index 1: {error:#}"
        );

        std::fs::remove_file(manifest_path.join("keep")).expect("remove marker");
        std::fs::remove_dir(&manifest_path).expect("remove blocking directory");
        std::fs::rename(&saved_path, &manifest_path).expect("restore manifest");
        let reloaded = PreinstallCache::init(&settings).expect("reload cache");
        assert!(
            reloaded.get(2).is_none(),
            "saved manifest must not reference index 2"
        );
        assert!(
            reloaded.get(1).is_some(),
            "saved manifest must keep index 1"
        );
    }
}
