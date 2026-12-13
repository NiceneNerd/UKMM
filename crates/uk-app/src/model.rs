//! Re-exports core types used by frontends.

pub use uk_content::{UKError, constants::Language, util::HashMap};
pub use uk_manager::{
    core::Manager,
    mods::{LookupMod, Mod, Profile},
    settings::{
        DeployConfig, DeployLayout, DeployMethod, Platform, PlatformSettings, Settings,
        UpdatePreference,
    },
    util::clear_temp,
};
pub use uk_mod::{
    ExclusiveOptionGroup, Manifest, Meta, ModCategory, ModOption, ModOptionGroup, ModPlatform,
    MultipleOptionGroup, OptionGroup, pack,
};
pub use uk_util::OptionResultExt;
