//! A validated profile name plus the profile store: listing profiles and
//! reading their `profile.yml` data, so frontends never do raw fs ops under
//! the profiles dir themselves.

use std::fmt;

use anyhow_ext::{Result, bail};
use uk_manager::{mods::Profile, settings::Settings};

/// A profile name that is safe to join onto the profiles directory.
/// Construct user-supplied names only via [`ProfileName::parse`].
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct ProfileName(String);

impl ProfileName {
    /// Validates a user-supplied profile name: rejects empty names, `.`,
    /// `..`, path separators, and control characters.
    pub fn parse(name: impl AsRef<str>) -> Result<Self> {
        let name = name.as_ref();
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\\'])
            || name.chars().any(|c| c.is_control())
        {
            bail!("Invalid profile name: {name:?}");
        }
        Ok(Self(name.to_owned()))
    }

    /// Wraps an existing on-disk profile name without validation. Only for
    /// names read from disk; user input must go through [`ProfileName::parse`].
    pub fn from_existing(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    #[inline(always)]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[inline(always)]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for ProfileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl AsRef<str> for ProfileName {
    #[inline(always)]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// Reads the profile store (`<storage>/<platform>/profiles/`): the list of
/// profiles on disk and their `profile.yml` data.
pub struct ProfileService<'a> {
    settings: &'a Settings,
}

impl<'a> ProfileService<'a> {
    pub fn new(settings: &'a Settings) -> Self {
        Self { settings }
    }

    /// All profile directories on disk. On-disk names are trusted as-is (only
    /// user-typed names go through [`ProfileName::parse`]).
    pub fn list(&self) -> Vec<ProfileName> {
        self.settings
            .profiles()
            .map(ProfileName::from_existing)
            .collect()
    }

    /// A profile's saved data, or `None` when its `profile.yml` is missing or
    /// malformed (the profile still shows up in [`ProfileService::list`]).
    pub fn read(&self, name: &ProfileName) -> Result<Option<Profile>> {
        let path = self
            .settings
            .profiles_dir()
            .join(name.as_str())
            .join("profile.yml");
        let Ok(text) = fs_err::read_to_string(&path) else {
            log::warn!("Failed to read profile data from {}", path.display());
            return Ok(None);
        };
        match uk_util::yaml::from_str(&text) {
            Ok(data) => Ok(Some(data)),
            Err(e) => {
                log::warn!("Failed to parse profile data from {}: {e}", path.display());
                Ok(None)
            }
        }
    }

    /// Reads `name` exactly like [`ProfileService::read`], but silently.
    ///
    /// A missing or unparsable `profile.yml` yields `None` without a log
    /// warning. Intended for derived UI such as mod counts, where re-reading
    /// every profile on every snapshot reload would otherwise spam the log
    /// with one warning per incomplete profile.
    fn read_quiet(&self, name: &ProfileName) -> Result<Option<Profile>> {
        let path = self
            .settings
            .profiles_dir()
            .join(name.as_str())
            .join("profile.yml");
        let Ok(text) = fs_err::read_to_string(&path) else {
            return Ok(None);
        };
        uk_util::yaml::from_str(&text).map(Some).map_err(Into::into)
    }

    /// Every profile on disk paired with the number of mods it actually
    /// contains.
    ///
    /// A profile's count is the number of entries in its load order that
    /// still resolve to a saved mod — the same rule the detail view uses — so
    /// dangling hashes don't inflate the number. Every profile is read
    /// quietly ([`ProfileService::read_quiet`]); an unreadable profile counts
    /// as zero.
    pub fn counts(&self) -> Vec<(ProfileName, usize)> {
        let mut out = Vec::new();
        for name in self.list() {
            let count = self
                .read_quiet(&name)
                .ok()
                .flatten()
                .map(|profile| {
                    let mods = profile.mods();
                    profile
                        .load_order()
                        .iter()
                        .filter_map(|hash| mods.get(hash))
                        .count()
                })
                .unwrap_or(0);
            out.push((name, count));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_are_accepted() {
        for name in ["Default", "my profile 2", "100% Orange Juice", "üñïçødé"] {
            let parsed = ProfileName::parse(name).expect("parse valid profile name");
            assert_eq!(parsed.as_str(), name);
        }
    }

    #[test]
    fn dangerous_names_are_rejected() {
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "../profiles",
            "a\0b",
            "a\nb",
            "/etc",
        ] {
            assert!(
                ProfileName::parse(name).is_err(),
                "{name:?} must be rejected"
            );
        }
    }

    fn temp_settings() -> (tempfile::TempDir, Settings) {
        let dir = tempfile::tempdir().expect("create temporary profile fixture directory");
        let settings = Settings::load_from(&dir.path().join("settings.yml"))
            .read()
            .clone();
        (dir, settings)
    }

    #[test]
    fn service_lists_and_reads_profiles() {
        let (_dir, settings) = temp_settings();
        let profiles_dir = settings.profiles_dir();
        fs_err::create_dir_all(profiles_dir.join("Default"))
            .expect("create Default profile directory");
        fs_err::write(
            profiles_dir.join("Default").join("profile.yml"),
            uk_util::yaml::to_string(&Profile::default())
                .expect("serialize default profile fixture"),
        )
        .expect("write Default profile fixture");
        // A profile dir without profile.yml: listed, but reads as None.
        fs_err::create_dir_all(profiles_dir.join("broken"))
            .expect("create incomplete profile directory");

        let service = ProfileService::new(&settings);
        let list = service.list();
        let names: Vec<&str> = list.iter().map(|p| p.as_str()).collect();
        assert!(names.contains(&"Default"));
        assert!(names.contains(&"broken"));
        assert!(
            service
                .read(&ProfileName::from_existing("Default"))
                .expect("read Default profile")
                .is_some()
        );
        assert!(
            service
                .read(&ProfileName::from_existing("broken"))
                .expect("look up profile without profile.yml")
                .is_none()
        );
        assert!(
            service
                .read(&ProfileName::from_existing("missing"))
                .expect("look up missing profile")
                .is_none()
        );
    }

    #[test]
    fn counts_counts_only_available_mods() {
        let (_dir, settings) = temp_settings();
        let profiles_dir = settings.profiles_dir();

        fs_err::create_dir_all(profiles_dir.join("Default"))
            .expect("create Default profile directory");
        fs_err::write(
            profiles_dir.join("Default").join("profile.yml"),
            concat!(
                "---\n",
                "mods:\n",
                "  1:\n",
                "    meta:\n",
                "      name: Charlie\n",
                "      version: \"1.0.0\"\n",
                "      author: Someone\n",
                "      category: Other\n",
                "      description: \"\"\n",
                "      platform: Universal\n",
                "      option_groups: []\n",
                "      masters: {}\n",
                "    enabled_options: []\n",
                "    enabled: true\n",
                "    path: mods/charlie\n",
                "    hash: \"1\"\n",
                "load_order: [1, 2]\n",
            ),
        )
        .expect("write profile fixture with a dangling load-order entry");
        // A profile with no mods.
        fs_err::create_dir_all(profiles_dir.join("Other")).expect("create Other profile directory");
        fs_err::write(
            profiles_dir.join("Other").join("profile.yml"),
            "---\nmods: {}\nload_order: []\n",
        )
        .expect("write profile fixture without mods");
        // A profile dir without profile.yml: listed, but counts as zero.
        fs_err::create_dir_all(profiles_dir.join("Empty")).expect("create Empty profile directory");
        // Malformed YAML: counts as zero without warning.
        fs_err::create_dir_all(profiles_dir.join("Broken"))
            .expect("create Broken profile directory");
        fs_err::write(
            profiles_dir.join("Broken").join("profile.yml"),
            "this: [is not valid\n",
        )
        .expect("write malformed profile fixture");

        let service = ProfileService::new(&settings);
        let counts = service.counts();
        let count = |name: &str| {
            counts
                .iter()
                .find(|(profile, _)| profile.as_str() == name)
                .map(|(_, count)| *count)
        };
        assert_eq!(count("Default"), Some(1));
        assert_eq!(count("Other"), Some(0));
        assert_eq!(count("Empty"), Some(0));
        assert_eq!(count("Broken"), Some(0));
    }
}
