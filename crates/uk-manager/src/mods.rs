use std::{
    hash::{Hash, Hasher},
    io::BufReader,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
};

use anyhow_ext::{Context, Result};
use dashmap::{DashMap, mapref::one::MappedRef};
use fs_err as fs;
use lenient_semver::Version;
use parking_lot::{RwLock, RwLockReadGuard, RwLockWriteGuard};
use sanitise_file_name as sfn;
use serde::{Deserialize, Serialize};
use serde_with::{DisplayFromStr, serde_as};
use smartstring::alias::String;
use uk_content::platform_prefixes;
use uk_mod::{Manifest, Meta, ModOption, pack::ModPacker, unpack::ModReader};

use crate::{
    settings::Settings,
    util::{self, HashMap, extract_7z},
};

type ManifestCache =
    LazyLock<RwLock<HashMap<(PathBuf, usize, Vec<PathBuf>), (ArchiveStamp, Arc<Manifest>)>>>;

/// The size and modification time of a mod archive. A manifest is only reused
/// while the archive it was read from is unchanged.
#[derive(Clone, PartialEq, Eq)]
struct ArchiveStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl ArchiveStamp {
    fn of(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

#[serde_as]
#[derive(Clone, Serialize, Deserialize)]
pub struct Mod {
    pub meta: Meta,
    pub enabled_options: Vec<ModOption>,
    pub enabled: bool,
    pub path: PathBuf,
    #[serde_as(as = "DisplayFromStr")]
    pub(crate) hash: usize,
}

impl std::fmt::Debug for Mod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mod")
            .field("meta", &self.meta)
            .field("enabled_options", &self.enabled_options)
            .field("enabled", &self.enabled)
            .field("path", &self.path)
            .field("hash", &self.hash)
            .finish()
    }
}

impl Hash for Mod {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.hash)
    }
}

impl PartialEq for Mod {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}

impl Mod {
    pub fn from_reader(reader: ModReader) -> Self {
        let mut hasher = rustc_hash::FxHasher::default();
        reader.meta.hash(&mut hasher);
        Self {
            hash: hasher.finish() as usize,
            meta: reader.meta,
            enabled_options: vec![],
            path: reader.path,
            enabled: false,
        }
    }

    pub fn manifest(&self) -> Result<Arc<Manifest>> {
        self.manifest_with_options(&self.enabled_options)
    }

    pub fn manifest_with_options(&self, options: impl AsRef<[ModOption]>) -> Result<Arc<Manifest>> {
        static MANIFEST_CACHE: ManifestCache = LazyLock::new(|| RwLock::new(HashMap::default()));
        let key = (
            self.path.clone(),
            self.hash,
            options.as_ref().iter().map(|o| o.path.clone()).collect(),
        );
        // Only archives are cached: reading a directory mod's manifest is
        // cheap, and a directory's timestamp does not change when a file
        // inside it does.
        let stamp = self
            .path
            .is_file()
            .then(|| ArchiveStamp::of(&self.path))
            .flatten();
        if let Some(stamp) = &stamp
            && let Some((cached, manifest)) = MANIFEST_CACHE.read().get(&key)
            && cached == stamp
        {
            return Ok(manifest.clone());
        }
        // Do not hold the write lock during archive I/O; a racing duplicate load
        // is cheaper than blocking every reader.
        let manifest = ModReader::open(&self.path, options.as_ref())
            .map(|reader| Arc::new(reader.manifest))
            .with_context(|| {
                format!(
                    "Failed to read the manifest of mod {} at {}",
                    self.meta.name,
                    self.path.display()
                )
            })?;
        // Only cache the manifest if the archive did not change while it was
        // being read; otherwise the stamp would describe different bytes.
        if let Some(stamp) = stamp
            && ArchiveStamp::of(&self.path).as_ref() == Some(&stamp)
        {
            MANIFEST_CACHE
                .write()
                .insert(key, (stamp, manifest.clone()));
        }
        Ok(manifest)
    }

    pub fn state_eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled && self.enabled_options == other.enabled_options
    }

    pub fn thumbnail(&self) -> Result<Option<Vec<u8>>> {
        uk_mod::unpack::read_thumbnail(&self.path)
    }

    #[inline(always)]
    pub fn hash(&self) -> usize {
        self.hash
    }

    pub fn enable_default_options(&mut self) {
        if !self.meta.options.is_empty() {
            for group in self.meta.options.iter_mut() {
                match group {
                    uk_mod::OptionGroup::Exclusive(group) => {
                        self.enabled_options
                            .extend(group.default.iter().filter_map(|path| {
                                group.options.iter().find(|o| &o.path == path).cloned()
                            }));
                    }
                    uk_mod::OptionGroup::Multiple(group) => {
                        self.enabled_options
                            .extend(group.defaults.iter().filter_map(|path| {
                                group.options.iter().find(|o| &o.path == path).cloned()
                            }));
                    }
                };
            }
        }
    }
}

pub trait LookupMod {
    fn as_map_id(&self) -> usize;
}

impl LookupMod for Mod {
    #[inline(always)]
    fn as_map_id(&self) -> usize {
        self.hash
    }
}

impl LookupMod for &Mod {
    #[inline(always)]
    fn as_map_id(&self) -> usize {
        self.hash
    }
}

impl LookupMod for usize {
    #[inline(always)]
    fn as_map_id(&self) -> usize {
        *self
    }
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Profile {
    mods: RwLock<HashMap<usize, Mod>>,
    load_order: RwLock<Vec<usize>>,
}

impl Clone for Profile {
    fn clone(&self) -> Self {
        Self {
            mods: RwLock::new(self.mods.read().clone()),
            load_order: RwLock::new(self.load_order.read().clone()),
        }
    }
}

impl Profile {
    pub fn mods(&self) -> RwLockReadGuard<'_, HashMap<usize, Mod>> {
        self.mods.read()
    }

    pub fn mods_mut(&self) -> RwLockWriteGuard<'_, HashMap<usize, Mod>> {
        self.mods.write()
    }

    #[allow(unused)]
    pub fn load_order(&self) -> RwLockReadGuard<'_, Vec<usize>> {
        self.load_order.read()
    }

    pub fn load_order_mut(&self) -> RwLockWriteGuard<'_, Vec<usize>> {
        self.load_order.write()
    }

    pub fn iter(self_: MappedRef<'_, String, Profile>) -> ModIterator<'_> {
        ModIterator {
            profile: self_,
            index:   0,
        }
    }

    pub fn validate(&mut self, all_mods: &HashMap<String, Mod>) {
        let mut mods = self.mods.write();
        let mut mods_by_invalid_hash = HashMap::<usize, Mod>::default();
        mods.retain(|h, m| {
            match all_mods.get(&m.meta.name) {
                None => {
                    log::warn!(
                        "{} not found at {}, removing from mod list...",
                        m.meta.name,
                        m.path.display()
                    );
                    false
                }
                Some(m_) => {
                    if m.path != m_.path {
                        log::warn!(
                            "{} not found at {}, loading from {} instead...",
                            m.meta.name,
                            m.path.display(),
                            m_.path.display()
                        );
                        m.path = m_.path.clone();
                    }
                    if *h != m_.hash {
                        log::info!("{} has a hash mismatch. Reassigning hash...", m.meta.name);
                        m.hash = m_.hash;
                        mods_by_invalid_hash.insert(*h, m.clone());
                        false
                    } else {
                        true
                    }
                }
            }
        });
        for m in mods_by_invalid_hash.values() {
            mods.insert(m.hash, m.clone());
        }
        let mut load_order = self.load_order.write();
        for i in 0..load_order.len() {
            if let Some(mod_) = mods_by_invalid_hash.get(&load_order[i]) {
                load_order[i] = mod_.hash;
            }
        }
        for h in load_order.iter() {
            if !mods.contains_key(h)
                && let Some((_, m)) = all_mods.iter().find(|(_, m)| *h == m.hash)
            {
                log::warn!(
                    "{} found in load order but not in profile mod list. Adding to profile with \
                     no options selected. You will need to reselect mod options from the Info tab \
                     if you want this mod to continue working.",
                    m.meta.name
                );
                mods.insert(*h, m.clone());
            }
        }
        load_order.retain(|k| mods.contains_key(k));
        let keys_missing_from_order = mods
            .keys()
            .filter(|&k| !load_order.contains(k))
            .collect::<Vec<_>>();
        load_order.extend(keys_missing_from_order);
    }
}

pub struct ModIterator<'a> {
    profile: MappedRef<'a, String, Profile>,
    index:   usize,
}

impl<'a> Iterator for ModIterator<'a> {
    type Item = Mod;

    fn next(&mut self) -> Option<Self::Item> {
        let loads = self.profile.load_order();
        let mods = self.profile.mods();
        if self.index < loads.len() {
            let hash = loads[self.index];
            self.index += 1;
            Some(mods[&hash].clone())
        } else {
            None
        }
    }
}

#[derive(Debug)]
pub struct Manager {
    dir: PathBuf,
    profiles: DashMap<String, Profile>,
    current_profile: String,
    settings: Weak<RwLock<Settings>>,
}

impl Manager {
    #[inline(always)]
    pub fn path(&self) -> PathBuf {
        self.dir.join(self.current_profile.as_str())
    }

    #[inline(always)]
    pub fn profile(&self) -> MappedRef<'_, String, Profile> {
        self.profiles
            .get(self.current_profile.as_str())
            .expect("Invalid profile")
            .map(|f| f)
    }

    #[inline(always)]
    pub fn get_profile(&self, profile: Option<&String>) -> MappedRef<'_, String, Profile> {
        let profile = profile.unwrap_or(&self.current_profile);
        self.profiles
            .get(profile.as_str())
            .expect("Invalid profile")
            .map(|f| f)
    }

    pub fn add_profile(&self, name: String) {
        self.profiles.insert(
            name.clone(),
            uk_util::yaml::from_str(
                &fs_err::read_to_string(
                    self.settings
                        .upgrade()
                        .expect("Settings is GONE!")
                        .read()
                        .profiles_dir()
                        .join(name.to_string())
                        .join("profile.yml"),
                )
                .expect("Lost profile we just created?"),
            )
            .expect("Copied profile contains errors?"),
        );
    }

    pub fn create_profile_if(&self, profile: &str) -> Result<()> {
        let path = self.dir.join(profile);
        if !path.exists() {
            log::info!("Profile {profile} does not exist, creating it now");
            fs::create_dir_all(path)?;
            self.profiles.insert(profile.into(), Default::default());
            self.save()?;
        }
        Ok(())
    }

    pub fn set_profile(&mut self, profile: &str) -> Result<()> {
        self.current_profile = profile.into();
        self.create_profile_if(profile)?;
        Ok(())
    }

    pub fn init(settings: &Arc<RwLock<Settings>>) -> Result<Self> {
        log::info!("Initializing mod manager");
        // Skip unreadable archives with a warning so one bad mod does not abort initialization.
        let all_mods = glob::glob(&settings.read().mods_dir().join("*.zip").to_string_lossy())?
            .filter_map(|p| {
                match p {
                    Ok(path) => {
                        match ModReader::open(&path, vec![]) {
                            Ok(reader) => {
                                let mod_ = Mod::from_reader(reader);
                                Some(Ok((mod_.meta.name.clone(), mod_)))
                            }
                            Err(e) => {
                                log::warn!("Skipping unreadable mod archive {path:?}: {e:?}");
                                None
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!("Skipping unreadable mod path: {e:?}");
                        None
                    }
                }
            })
            .collect::<Result<HashMap<String, Mod>>>()?;
        let current_profile = settings
            .read()
            .platform_config()
            .as_ref()
            .map(|c| c.profile.clone())
            .unwrap_or_else(|| "Default".into());
        log::info!("Current profile: {}", current_profile);
        let path = settings.read().profiles_dir();
        // Missing or malformed profiles fall back to empty profiles with a warning.
        let profiles = settings
            .read()
            .profiles()
            .map(|profile| {
                let profile_path = path.join(profile.as_str()).join("profile.yml");
                let data = fs::read_to_string(&profile_path)
                    .with_context(|| {
                        format!(
                            "Failed to read profile data from {}",
                            profile_path.to_string_lossy()
                        )
                    })
                    .and_then(|t| {
                        uk_util::yaml::from_str::<Profile>(&t).with_context(|| {
                            format!(
                                "Failed to parse profile data from {}",
                                profile_path.to_string_lossy()
                            )
                        })
                    });
                match data {
                    Ok(mut p) => {
                        p.validate(&all_mods);
                        (profile, p)
                    }
                    Err(e) => {
                        log::warn!("Using empty profile {profile}: {e:?}");
                        (profile, Profile::default())
                    }
                }
            })
            .collect::<DashMap<_, _>>();
        let self_ = Self {
            dir: path,
            profiles,
            current_profile: current_profile.clone(),
            settings: Arc::downgrade(settings),
        };
        self_.create_profile_if(&current_profile)?;
        Ok(self_)
    }

    pub fn save(&self) -> Result<()> {
        fs::write(
            self.path().join("profile.yml"),
            uk_util::yaml::to_string(self.profile().deref())?,
        )?;
        log::info!("Saved profile data");
        log::debug!("{:#?}", self.profile());
        Ok(())
    }

    /// Iterate all mods, including disabled, in load order.
    pub fn all_mods(&self) -> ModIterator<'_> {
        Profile::iter(self.profile())
    }

    /// Iterate all enabled mods in load order.
    pub fn mods(&self) -> impl Iterator<Item = Mod> + '_ {
        self.all_mods().filter(|m| m.enabled)
    }

    /// Collects all enabled mods which modify any files in the given manifest.
    ///
    /// A mod whose manifest cannot be read is an error: without it the mod
    /// would be silently left out of a limited merge.
    pub fn mods_by_manifest(&self, ref_manifest: &Manifest) -> Result<Vec<Mod>> {
        let ref_edits_text = !ref_manifest.languages().is_empty();
        let mut selected = Vec::new();
        for mod_ in self.mods() {
            let manifest = mod_
                .manifest()
                .with_context(|| "Failed to select the mods that modify the requested files")?;
            let intersects = !ref_manifest
                .content_files
                .is_disjoint(&manifest.content_files)
                || !ref_manifest.aoc_files.is_disjoint(&manifest.aoc_files)
                || (ref_edits_text && !manifest.languages().is_empty());
            if intersects {
                selected.push(mod_);
            }
        }
        Ok(selected)
    }

    /// Add a mod to the list of installed mods. This function assumes that the
    /// mod at the provided path has already been validated.
    pub fn add(&self, mod_path: &Path, profile: Option<&String>) -> Result<Mod> {
        let mut old_version = None;
        let mod_name = {
            let peeker = ModReader::open_peek(mod_path, vec![])?;
            let name = peeker.meta.name.as_str();
            if let Some(mod_) =
                Profile::iter(self.get_profile(profile)).find(|m| m.meta.name == name)
            {
                if Version::parse(peeker.meta.version.as_str())
                    .and_then(|pv| Version::parse(mod_.meta.version.as_str()).map(|mv| pv > mv))
                    .map_err(|e| anyhow_ext::anyhow!("{e}"))
                    .context("Bad version strings")?
                {
                    log::info!("Updating {name} to version {}", peeker.meta.version);
                    old_version = Some(mod_);
                } else {
                    anyhow_ext::bail!("Mod \"{}\" already installed", peeker.meta.name);
                }
            }
            peeker.meta.name
        };
        let san_opts: sfn::Options<Option<char>> = sfn::Options {
            url_safe: true,
            collapse_replacements: true,
            ..Default::default()
        };
        let sanitized = sfn::sanitise_with_options(&mod_name, &san_opts);
        let stored_path = self
            .settings
            .upgrade()
            .expect("Settings is GONE!")
            .read()
            .mods_dir()
            .join(sanitized + ".zip");
        if stored_path.exists() && old_version.is_none() {
            log::debug!("Mod already stored, no need to store it");
        } else {
            stored_path.parent().map(fs::create_dir_all).transpose()?;
            if mod_path.is_file() {
                util::atomic_copy(mod_path, &stored_path)
                    .context("Failed to copy mod to storage folder")?;
            } else {
                util::copy_dir(mod_path, &stored_path)
                    .context("Failed to copy mod to storage folder")?;
            }
        }
        let reader = ModReader::open_peek(&stored_path, vec![])?;
        let mut mod_ = Mod::from_reader(reader);
        mod_.enabled = true;
        let profile_data = self.get_profile(profile);
        profile_data.load_order_mut().push(mod_.hash);
        profile_data.mods_mut().insert(mod_.hash, mod_.clone());
        if let Some(old_mod) = old_version {
            profile_data.load_order_mut().retain(|h| *h != old_mod.hash);
            profile_data.mods_mut().remove(&old_mod.hash);
            log::info!(
                "Updated mod {} in profile {} to version {}",
                mod_.meta.name,
                profile.unwrap_or(&self.current_profile).as_str(),
                mod_.meta.version
            );
        } else {
            log::info!(
                "Added mod {} to profile {}",
                mod_.meta.name,
                profile.unwrap_or(&self.current_profile).as_str()
            );
        }
        log::debug!("{:#?}", mod_);
        Ok(mod_)
    }

    pub fn del(&self, mod_: impl LookupMod, profile: Option<&String>) -> Result<Arc<Manifest>> {
        let hash = mod_.as_map_id();
        let profile_data = self.get_profile(profile);
        let mod_ = profile_data.mods_mut().remove(&hash);
        if let Some(mod_) = mod_ {
            let manifest = mod_.manifest()?;
            // Only delete the mod file if no other profiles are using it
            if !self
                .profiles
                .iter()
                .any(|p| p.value().mods().contains_key(&hash))
            {
                if mod_.path.is_dir() {
                    util::remove_dir_all(&mod_.path)?;
                } else {
                    fs::remove_file(&mod_.path)?;
                }
            }
            profile_data.load_order_mut().retain(|m| m != &hash);
            log::info!(
                "Deleted mod {} from profile {}",
                mod_.meta.name,
                profile.unwrap_or(&self.current_profile).as_str()
            );
            Ok(manifest)
        } else {
            log::warn!("Mod with ID {} does not exist, doing nothing", hash);
            Ok(Default::default())
        }
    }

    /// Copies a mod into another profile, preserving its options and enabled
    /// state. The profiles share the same mod archive.
    ///
    /// Returns the mod and its manifest, or `None` if it is already present.
    pub fn copy_to_profile(
        &self,
        hash: usize,
        profile: Option<&String>,
    ) -> Result<Option<(Mod, Arc<Manifest>)>> {
        let source = self
            .profile()
            .mods()
            .get(&hash)
            .cloned()
            .context("The mod is not installed in this profile")?;
        let profile_name = profile.unwrap_or(&self.current_profile);
        let profile_data = self.get_profile(profile);
        let mut mods = profile_data.mods_mut();
        let mut load_order = profile_data.load_order_mut();
        if mods.contains_key(&hash) {
            log::info!(
                "Mod {} is already in profile {}",
                source.meta.name,
                profile_name.as_str()
            );
            return Ok(None);
        }
        // Match installation semantics: replace a same-named mod only when newer.
        let old_hash = mods
            .iter()
            .find(|(_, mod_)| mod_.meta.name == source.meta.name)
            .map(|(hash, _)| *hash);
        if let Some(old_hash) = old_hash {
            let old_version = mods
                .get(&old_hash)
                .map(|mod_| mod_.meta.version.as_str())
                .unwrap_or_default();
            let newer = Version::parse(source.meta.version.as_str())
                .and_then(|new| Version::parse(old_version).map(|old| new > old))
                .map_err(|e| anyhow_ext::anyhow!("{e}"))
                .context("Bad version strings")?;
            if !newer {
                anyhow_ext::bail!("Mod \"{}\" already installed", source.meta.name);
            }
            log::info!(
                "Replacing mod {} in profile {} with version {}",
                source.meta.name,
                profile_name.as_str(),
                source.meta.version
            );
            mods.remove(&old_hash);
            load_order.retain(|hash| *hash != old_hash);
        }
        let manifest = source.manifest()?;
        mods.insert(hash, source.clone());
        load_order.push(hash);
        log::info!(
            "Copied mod {} to profile {}",
            source.meta.name,
            profile_name.as_str()
        );
        Ok(Some((source, manifest)))
    }

    pub fn replace(&self, mut mod_: Mod, old_hash: usize) -> Result<Mod> {
        let profile_data = self.profile();
        let old_mod = profile_data
            .mods_mut()
            .remove(&old_hash)
            .expect("The old mod has to be in the profile");
        mod_.enabled = old_mod.enabled;
        mod_.path = old_mod.path;
        profile_data.mods_mut().insert(mod_.hash, mod_.clone());
        let mut load_order = profile_data.load_order_mut();
        if let Some(idx) = load_order.iter().position(|m| *m == old_hash) {
            load_order[idx] = mod_.hash;
        }
        Ok(mod_)
    }

    pub fn set_enabled(
        &self,
        mod_: impl LookupMod,
        enabled: bool,
        profile: Option<&String>,
    ) -> Result<Arc<Manifest>> {
        let hash = mod_.as_map_id();
        let manifest;
        let profile_data = self.get_profile(profile);
        if let Some(mod_) = profile_data.mods_mut().get_mut(&hash) {
            mod_.enabled = enabled;
            manifest = mod_.manifest()?;
            log::info!(
                "{} mod {} in profile {}",
                if enabled { "Enabled" } else { "Disabled" },
                mod_.meta.name,
                profile.unwrap_or(&self.current_profile).as_str()
            );
        } else {
            log::warn!("Mod with ID {} does not exist, doing nothing", hash);
            return Ok(Default::default());
        }
        Ok(manifest)
    }

    pub fn set_enabled_options(
        &self,
        mod_: impl LookupMod,
        options: Vec<ModOption>,
    ) -> Result<Arc<Manifest>> {
        let hash = mod_.as_map_id();
        let manifest;
        if let Some(mod_) = self.profile().mods_mut().get_mut(&hash) {
            manifest = mod_.manifest_with_options(&options)?;
            mod_.enabled_options = options;
        } else {
            log::warn!("Mod with ID {} does not exist, doing nothing", hash);
            return Ok(Default::default());
        }
        Ok(manifest)
    }

    pub fn set_order(&self, order: Vec<usize>) {
        *self.profile().load_order_mut() = order;
    }

    pub fn get_mod(&self, hash: usize) -> Option<Mod> {
        self.profile().mods().get(&hash).cloned()
    }
}

fn extract_rar(path: &Path, destination: &Path) -> Result<()> {
    let archive =
        rars::ArchiveReader::read_path(path).context("Failed to open RAR for extraction")?;
    for member in archive.members().filter(|member| !member.meta.is_directory) {
        log::info!("Extracting {}...", member.meta.name_lossy());
    }
    archive
        .extract_to_dir(destination, &rars::ExtractDirOptions::default())
        .context("Failed to extract RAR")?;
    Ok(())
}

pub fn convert_gfx(
    core: &crate::core::Manager,
    path: &Path,
    meta: Option<Meta>,
) -> Result<PathBuf> {
    log::info!("Attempting to convert mod at {}", path.display());
    // Only an archive we extracted ourselves gets a downloaded image written
    // next to its metadata; a user's own folder is left alone.
    let mut extracted = false;
    let path = if path.is_file() {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_uppercase();

        let find_rules = |path: &Path| -> Option<PathBuf> {
            jwalk::WalkDir::new(path)
                .into_iter()
                .filter_map(Result::ok)
                .find_map(|f| {
                    [Some("rules.txt"), Some("info.json")]
                        .contains(&f.file_name().to_str())
                        .then(|| f.parent_path().into())
                })
        };

        let find_root = |path: &Path| -> Option<PathBuf> {
            let (content, dlc) = platform_prefixes(core.settings().current_mode.into());
            jwalk::WalkDir::new(path)
                .into_iter()
                .filter_map(Result::ok)
                .find_map(|f| {
                    (f.path().join(content).exists() || f.path().join(dlc).exists())
                        .then(|| f.path())
                        .or_else(|| {
                            [Some(content), Some(dlc)]
                                .contains(&f.file_name().to_str())
                                .then(|| f.parent_path().into())
                        })
                })
        };

        if ext == "ZIP" {
            log::info!("Extracting ZIP file...");
            let tmpdir = util::get_temp_folder();
            zip::ZipArchive::new(BufReader::new(fs::File::open(path)?))
                .context("Failed to open ZIP")?
                .extract(&*tmpdir)
                .context("Failed to extract ZIP")?;
            extracted = true;
            if meta.is_none() {
                find_rules(&tmpdir).context("Could not find rules.txt in extracted mod")?
            } else {
                find_root(&tmpdir)
                    .context("Could not find base or DLC content folder in extracted mod")?
            }
        } else if ext == "7Z" {
            log::info!("Extracting 7Z file...");
            let tmpdir = util::get_temp_folder();
            extract_7z(path, &tmpdir).context("Failed to extract 7Z file")?;
            extracted = true;
            if meta.is_none() {
                find_rules(&tmpdir).context("Could not find rules.txt in extracted mod")?
            } else {
                find_root(&tmpdir)
                    .context("Could not find base or DLC content folder in extracted mod")?
            }
        } else if ext == "RAR" {
            log::info!("Extracting RAR file...");
            let tmpdir = util::get_temp_folder();
            extract_rar(path, tmpdir.as_path())?;
            extracted = true;
            if meta.is_none() {
                find_rules(&tmpdir).context("Could not find rules.txt in extracted mod")?
            } else {
                find_root(&tmpdir)
                    .context("Could not find base or DLC content folder in extracted mod")?
            }
        } else if path.file_name().context("No file name")?.to_str() == Some("rules.txt") {
            path.parent()
                .expect("Parent path gotta' exist, right?")
                .to_owned()
        } else {
            log::error!("{} is not a supported mod archive", path.display());
            anyhow_ext::bail!("{} files are not supported", ext)
        }
    } else {
        log::info!("Unpacked mod, that's easy");
        path.to_path_buf()
    };
    let temp = util::get_temp_folder();
    log::debug!("Temp folder: {}", temp.display());
    log::info!("Attempting to convert mod...");
    if extracted {
        util::fetch_remote_meta_image(&path);
    }
    let packer = ModPacker::new(path, &*temp, meta, vec![
        core.settings()
            .dump()
            .context("No dump available for current platform")?,
    ])?;
    let result_path = packer.pack()?;
    log::info!("Conversion complete");
    Ok(result_path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[test]
fn san_test() {
    let mut san_opts = sanitise_file_name::Options::DEFAULT;
    san_opts.url_safe = true;
    let sanitized = sanitise_file_name::sanitise_with_options(
        Path::new("mod8378&$*#*FIDIFKHLGF*&#KFDJK2020..+=.zip")
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .trim_start_matches('.'),
        &san_opts,
    );
    dbg!(sanitized);
}

#[cfg(test)]
mod rar_tests {
    use super::*;

    #[test]
    fn rar50_and_solid_rar30_mods_extract_correctly() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../uk-app/tests/fixtures/rars");
        for name in ["mod-rar50.rar", "mod-rar30-solid.rar"] {
            let destination = tempfile::tempdir().expect("create an extraction directory");
            extract_rar(&fixtures.join(name), destination.path()).expect("extract the RAR fixture");
            assert_eq!(
                fs::read(
                    destination
                        .path()
                        .join("content/Actor/Pack/Demo.sbactorpack")
                )
                .expect("read the extracted actor pack"),
                b"demo",
                "incorrect actor pack contents in {name}"
            );
            assert!(destination.path().join("rules.txt").is_file());
            assert!(destination.path().join("content/ゼルダ.txt").is_file());
        }
    }
}

#[cfg(test)]
mod init_tests {
    use super::*;

    #[test]
    fn init_skips_an_unreadable_archive_and_keeps_valid_mods() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let settings = Settings::load_from(&directory.path().join("config/settings.yml"));
        let mods_dir = settings.read().mods_dir();
        fs::create_dir_all(&mods_dir).expect("create the mod storage folder");
        fs::write(mods_dir.join("broken.zip"), b"not a ZIP archive")
            .expect("write the broken archive");
        let good_path = uk_testkit::mod_zip_named(&mods_dir, "good.zip", "Good Mod");
        let good = Mod::from_reader(ModReader::open(&good_path, vec![]).expect("open good mod"));
        let good_hash = good.hash;
        let profile = Profile::default();
        profile.mods_mut().insert(good_hash, good);
        profile.load_order_mut().push(good_hash);
        let default_profile = settings.read().profiles_dir().join("Default");
        fs::create_dir_all(&default_profile).expect("create the Default profile folder");
        fs::write(
            default_profile.join("profile.yml"),
            uk_util::yaml::to_string(&profile).expect("serialize the profile"),
        )
        .expect("write the profile");

        let manager = Manager::init(&settings).expect("initialize despite the broken archive");
        let mods: Vec<_> = manager.all_mods().collect();
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].meta.name, "Good Mod");
    }

    #[test]
    fn init_loads_a_malformed_profile_as_empty_without_overwriting_it() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let settings = Settings::load_from(&directory.path().join("config/settings.yml"));
        let default_profile = settings.read().profiles_dir().join("Default");
        fs::create_dir_all(&default_profile).expect("create the Default profile folder");
        let profile_path = default_profile.join("profile.yml");
        let malformed = "not: [valid";
        fs::write(&profile_path, malformed).expect("write malformed profile YAML");

        let manager = Manager::init(&settings).expect("initialize despite the malformed profile");
        let profile = manager.profile();
        assert!(profile.mods().is_empty());
        assert!(profile.load_order().is_empty());
        assert_eq!(
            fs::read_to_string(profile_path).expect("read the malformed profile"),
            malformed,
            "initialization must not overwrite the damaged file"
        );
    }
}

#[cfg(test)]
mod manifest_tests {
    use uk_content::prelude::Endian;

    use super::*;

    fn install_mods(directory: &tempfile::TempDir, names: &[&str]) -> (Manager, Vec<Mod>) {
        let settings = Settings::load_from(&directory.path().join("config/settings.yml"));
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big).build();
        let manager = Manager::init(&settings).expect("initialize the mod manager");
        let mut installed = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let zip = uk_testkit::ModBuilder::new(
                directory.path().join(["source", &i.to_string()].concat()),
                name,
                Endian::Big,
            )
            .with_file("content/a.txt", b"modded".as_slice())
            .pack(
                directory
                    .path()
                    .join(["mod", &i.to_string(), ".zip"].concat()),
                &dump,
            );
            installed.push(manager.add(&zip, None).expect("install the mod"));
        }
        (manager, installed)
    }

    #[test]
    fn a_manifest_error_stops_manifest_selection() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let (manager, installed) = install_mods(&directory, &["Shared Mod"]);
        let installed_path = manager
            .get_mod(installed[0].hash())
            .expect("installed mod")
            .path;
        fs::write(&installed_path, b"not a zip").expect("corrupt the installed archive");
        let error = manager
            .mods_by_manifest(&Manifest::default())
            .expect_err("a broken manifest must stop the selection");
        assert!(
            format!("{error:?}").contains("Shared Mod"),
            "the error must name the mod: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("manifest"),
            "the error must say what failed: {error:?}"
        );
    }

    #[test]
    fn mods_that_list_the_same_file_are_all_selected() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let (manager, _) = install_mods(&directory, &["Shared Mod", "Shared Mod 2"]);
        let selected = manager
            .mods_by_manifest(&Manifest {
                content_files: ["a.txt"].into_iter().map(Into::into).collect(),
                ..Default::default()
            })
            .expect("select the mods");
        assert_eq!(selected.len(), 2, "both mods list the same file");
        assert_eq!(
            selected[0].meta.name, "Shared Mod",
            "the mods must come back in load order"
        );
        assert_eq!(
            selected[1].meta.name, "Shared Mod 2",
            "the mods must come back in load order"
        );
    }

    #[test]
    fn a_changed_archive_is_not_served_from_the_manifest_cache() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let settings = Settings::load_from(&directory.path().join("config/settings.yml"));
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big).build();
        let zip =
            uk_testkit::ModBuilder::new(directory.path().join("source"), "Cached Mod", Endian::Big)
                .with_file("content/a.txt", b"modded".as_slice())
                .pack(directory.path().join("mod.zip"), &dump);
        let manager = Manager::init(&settings).expect("initialize the mod manager");
        let installed = manager.add(&zip, None).expect("install the mod");
        let mod_ = manager.get_mod(installed.hash()).expect("installed mod");
        mod_.manifest().expect("read the manifest once");
        let original = fs::read(&mod_.path).expect("read the installed archive");
        fs::write(&mod_.path, b"not a zip").expect("corrupt the installed archive");
        let error = mod_
            .manifest()
            .expect_err("the cached manifest must not survive the archive");
        assert!(format!("{error:?}").contains("Cached Mod"), "{error:?}");

        // A failure must not be cached either: a repaired archive reads again.
        fs::write(&mod_.path, original).expect("repair the installed archive");
        mod_.manifest().expect("a repaired archive must read again");
    }
}
