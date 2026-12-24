use std::sync::Arc;

use anyhow_ext::{Context, Result};
use parking_lot::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::{
    deploy, mods,
    preinstall::PreinstallCache,
    settings::{Platform, Settings},
};

#[derive(Debug, Clone)]
pub struct Manager {
    mod_manager: Arc<RwLock<mods::Manager>>,
    deploy_manager: Arc<RwLock<deploy::Manager>>,
    settings: Arc<RwLock<Settings>>,
    preinstall_lock: Arc<Mutex<()>>,
}

impl std::panic::RefUnwindSafe for Manager {}

impl Manager {
    pub fn init() -> Result<Self> {
        Self::init_with_mode(None)
    }

    /// Applies `mode` before constructing the mod and deployment managers without saving it.
    pub fn init_with_mode(mode: Option<Platform>) -> Result<Self> {
        Self::init_with_mode_from(Settings::load(), mode)
    }

    pub fn init_with_mode_from(
        settings: Arc<RwLock<Settings>>,
        mode: Option<Platform>,
    ) -> Result<Self> {
        if let Some(mode) = mode {
            settings.write().current_mode = mode;
        }
        Self::init_with(settings)
    }

    /// Shares `settings` with the mod and deployment managers.
    pub fn init_with(settings: Arc<RwLock<Settings>>) -> Result<Self> {
        let mod_manager = Arc::new(RwLock::new(
            mods::Manager::init(&settings).context("Failed to initialize mod manager")?,
        ));
        Ok(Self {
            deploy_manager: Arc::new(RwLock::new(
                deploy::Manager::init(&settings, &mod_manager)
                    .context("Failed to initialize deployment manager")?,
            )),
            mod_manager,
            settings,
            preinstall_lock: Arc::new(Mutex::new(())),
        })
    }

    pub fn reload(&self) -> Result<()> {
        self.settings.write().reload();
        *self.mod_manager.write() =
            mods::Manager::init(&self.settings).context("Failed to initialize mod manager")?;
        *self.deploy_manager.write() = deploy::Manager::init(&self.settings, &self.mod_manager)
            .context("Failed to initialize deployment manager")?;
        Ok(())
    }

    pub fn change_profile(&self, profile: impl AsRef<str>) -> Result<()> {
        self.mod_manager.write().set_profile(profile.as_ref())?;
        if let Some(config) = self.settings.write().platform_config_mut() {
            config.profile = profile.as_ref().into();
        }
        Ok(())
    }

    #[inline(always)]
    pub fn settings(&self) -> RwLockReadGuard<'_, Settings> {
        self.settings.read()
    }

    #[inline(always)]
    pub fn settings_mut(&self) -> RwLockWriteGuard<'_, Settings> {
        self.settings.write()
    }

    /// The read-lock guard is dropped before this method returns.
    #[inline(always)]
    pub fn with_mod_manager<R>(&self, f: impl FnOnce(&mods::Manager) -> R) -> R {
        f(&self.mod_manager.read())
    }

    #[inline(always)]
    pub fn with_mod_manager_mut<R>(&self, f: impl FnOnce(&mut mods::Manager) -> R) -> R {
        f(&mut self.mod_manager.write())
    }

    #[inline(always)]
    pub fn with_deploy_manager<R>(&self, f: impl FnOnce(&deploy::Manager) -> R) -> R {
        f(&self.deploy_manager.read())
    }

    pub fn with_preinstall_cache<R>(
        &self,
        f: impl FnOnce(&mut PreinstallCache) -> Result<R>,
    ) -> Result<R> {
        let _guard = self.preinstall_lock.lock();
        let mut cache = PreinstallCache::init(&self.settings)?;
        f(&mut cache)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Platform;

    #[test]
    fn a_mode_override_applies_to_the_session_without_being_saved() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let settings_path = directory.path().join("settings.yml");
        let settings = Settings::load_from(&settings_path);
        settings.read().save().expect("save the settings");

        let manager = Manager::init_with_mode_from(settings.clone(), Some(Platform::Switch))
            .expect("create the manager");
        assert_eq!(manager.settings().current_mode, Platform::Switch);

        let reloaded = Settings::load_from(&settings_path);
        assert_eq!(reloaded.read().current_mode, Platform::WiiU);
    }
}
