mod packages;
mod unpacked;
mod zarchive;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::Context;
use dashmap::DashMap;
use dyn_clone::DynClone;
use include_flate::flate;
use moka::sync::Cache;
use roead::sarc::Sarc;
use serde::{Deserialize, Serialize};
use smartstring::alias::String;
use uk_content::{
    canonicalize, constants::Language, platform_prefixes, prelude::Endian, resource::*,
};
use uk_util::PathExt;

use self::{unpacked::Unpacked, zarchive::ZArchive};

#[derive(Debug, thiserror::Error)]
pub enum ROMError {
    #[error("File not found in game dump: {0}\n(Using source at {1})")]
    FileNotFound(String, PathBuf),
    #[error("Missing required {0} folder in game dump\n(Using ROM at {1})")]
    MissingDumpDir(&'static str, PathBuf),
    #[error("Invalid resource path: {0}")]
    InvalidPath(String),
    #[error("Invalid Switch package dump: {0}\n(Using source at {1})")]
    InvalidDump(String, PathBuf),
    #[error(transparent)]
    IOError(#[from] std::io::Error),
    #[error(transparent)]
    WUAError(#[from] ::zarchive::ZArchiveError),
    #[error(transparent)]
    UKError(#[from] uk_content::UKError),
    #[error("{0}")]
    OtherMessage(&'static str),
    #[error(transparent)]
    Any(#[from] anyhow_ext::Error),
}

impl From<ROMError> for uk_content::UKError {
    fn from(err: ROMError) -> Self {
        Self::Any(err.into())
    }
}

flate!(static MAP_SRC_U: str from "data/filemap_wiiu.json");
static FILE_MAP_U: LazyLock<Arc<DashMap<String, [&'static str; 3]>>> =
    LazyLock::new(|| Arc::new(serde_json::from_str(MAP_SRC_U.as_ref()).unwrap()));
flate!(static MAP_SRC_NX: str from "data/filemap_nx.json");
static FILE_MAP_NX: LazyLock<Arc<DashMap<String, [&'static str; 3]>>> =
    LazyLock::new(|| Arc::new(serde_json::from_str(MAP_SRC_NX.as_ref()).unwrap()));
type ResourceCache = Cache<String, Arc<ResourceData>>;
type SarcCache = Cache<String, Arc<Sarc<'static>>>;
const CACHE_SIZE: usize = 10000;
pub type Result<T> = std::result::Result<T, ROMError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinType {
    Nintendo,
    MiniCbor,
}

#[typetag::serde(tag = "type")]
pub trait ResourceLoader: std::fmt::Debug + Send + Sync + DynClone {
    fn get_base_file_data(&self, name: &Path) -> Result<Vec<u8>>;
    fn get_update_file_data(&self, name: &Path) -> Result<Vec<u8>>;
    fn get_aoc_file_data(&self, name: &Path) -> Result<Vec<u8>>;
    fn file_exists(&self, name: &Path) -> bool;
    fn host_path(&self) -> &Path;
}

dyn_clone::clone_trait_object!(ResourceLoader);

fn construct_res_cache() -> ResourceCache {
    log::debug!(
        "Initializing resource cache (up to {} resources)",
        CACHE_SIZE
    );
    ResourceCache::builder()
        .max_capacity(CACHE_SIZE as u64)
        .initial_capacity(CACHE_SIZE / 10)
        .time_to_idle(Duration::from_secs(30))
        .build()
}

fn construct_sarc_cache() -> SarcCache {
    Cache::new(100)
}

#[derive(Serialize, Deserialize)]
pub struct YAMLResourceReader {
    bin_type: BinType,
    source:   Box<dyn ResourceLoader>,
    endian:   Option<Endian>,
}

impl From<ResourceReader> for YAMLResourceReader {
    fn from(value: ResourceReader) -> Self {
        Self {
            endian:   match &value
                .source
                .file_exists(&PathBuf::from("Movie/Demo101_0.mp4"))
            {
                false => Some(Endian::Little),
                true => Some(Endian::Big),
            },
            bin_type: value.bin_type,
            source:   value.source,
        }
    }
}

impl From<YAMLResourceReader> for ResourceReader {
    fn from(value: YAMLResourceReader) -> Self {
        Self {
            file_map: match value.endian {
                Some(e) => {
                    match e {
                        Endian::Little => FILE_MAP_NX.clone(),
                        Endian::Big => FILE_MAP_U.clone(),
                    }
                }
                None => {
                    match &value
                        .source
                        .file_exists(&PathBuf::from("Movie/Demo101_0.mp4"))
                    {
                        false => FILE_MAP_NX.clone(),
                        true => FILE_MAP_U.clone(),
                    }
                }
            },
            bin_type: value.bin_type,
            source: value.source,
            cache: construct_res_cache(),
            sarc_cache: construct_sarc_cache(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "YAMLResourceReader", into = "YAMLResourceReader")]
pub struct ResourceReader {
    bin_type: BinType,
    source: Box<dyn ResourceLoader>,
    cache: ResourceCache,
    sarc_cache: SarcCache,
    file_map: Arc<DashMap<String, [&'static str; 3]>>,
}

impl PartialEq for ResourceReader {
    fn eq(&self, other: &Self) -> bool {
        self.bin_type == other.bin_type && self.source.host_path() == other.source.host_path()
    }
}

impl std::fmt::Debug for ResourceReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceReader")
            .field("bin_type", &self.bin_type)
            .field("source", &self.source)
            .field("cache_len", &self.cache.entry_count())
            .finish()
    }
}

impl ResourceReader {
    pub fn clear_cache(&self) {
        self.cache.invalidate_all();
    }

    pub fn source(&self) -> &dyn ResourceLoader {
        self.source.as_ref()
    }

    pub fn source_ser(&self) -> std::string::String {
        serde_json::to_string(&self.source).unwrap()
    }

    pub fn from_zarchive(archive_path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            source: Box::new(ZArchive::new(archive_path)?),
            cache: construct_res_cache(),
            sarc_cache: construct_sarc_cache(),
            bin_type: BinType::Nintendo,
            file_map: FILE_MAP_U.clone(),
        })
    }

    pub fn from_unpacked_dirs(
        content_dir: Option<impl AsRef<Path>>,
        update_dir: Option<impl AsRef<Path>>,
        aoc_dir: Option<impl AsRef<Path>>,
        endian: Endian,
    ) -> Result<Self> {
        Ok(Self {
            source: Box::new(Unpacked::new(content_dir, update_dir, aoc_dir, true)?),
            cache: construct_res_cache(),
            sarc_cache: construct_sarc_cache(),
            bin_type: BinType::Nintendo,
            file_map: match endian {
                Endian::Little => FILE_MAP_NX.clone(),
                Endian::Big => FILE_MAP_U.clone(),
            },
        })
    }

    pub fn from_unpacked_mod(mod_dir: impl AsRef<Path>) -> Result<Self> {
        fn inner(mod_dir: &Path) -> Result<ResourceReader> {
            let endian = match mod_dir.join("content").exists() {
                true => Endian::Big,
                false => Endian::Little,
            };
            let (content, aoc) = platform_prefixes(endian);
            let content_dir = mod_dir.join(content).exists_then();
            let update_dir = match endian {
                Endian::Big => mod_dir.join(content).exists_then(),
                Endian::Little => None,
            };
            let aoc_dir = mod_dir.join(aoc).exists_then();
            Ok(ResourceReader {
                source: Box::new(Unpacked::new(content_dir, update_dir, aoc_dir, false)?),
                cache: construct_res_cache(),
                sarc_cache: construct_sarc_cache(),
                bin_type: BinType::Nintendo,
                file_map: match endian {
                    Endian::Little => FILE_MAP_NX.clone(),
                    Endian::Big => FILE_MAP_U.clone(),
                },
            })
        }
        inner(mod_dir.as_ref())
    }

    pub fn get_data(&self, path: impl AsRef<Path>) -> Result<Arc<ResourceData>> {
        let canon = canonicalize(path.as_ref());
        log::trace!("Loading resource {}", canon);
        self.cache
            .try_get_with(canon.clone(), || -> Result<_> {
                log::trace!("Resource {} not in cache, pulling", canon);
                let data = self.get_bytes_uncached(path)?;
                let resource = match self.bin_type {
                    BinType::Nintendo => {
                        let data = roead::yaz0::decompress_if(data.as_slice());
                        ResourceData::from_binary(canon.as_str(), data.as_ref())?
                    }
                    BinType::MiniCbor => {
                        minicbor_ser::from_slice(data.as_slice())
                            .map_err(anyhow_ext::Error::from)?
                    }
                };
                Ok(Arc::new(resource))
            })
            .map_err(|e| Arc::try_unwrap(e).unwrap_or_else(|e| anyhow::format_err!("{e}").into()))
    }

    /// Returns whether `path` has an entry in the vanilla file map, without checking the dump.
    pub fn has_vanilla_entry(&self, path: impl AsRef<Path>) -> bool {
        self.file_map.contains_key(&canonicalize(path.as_ref()))
    }

    /// Reads `path` from the location selected by the vanilla file map.
    pub fn get_bytes_uncached(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        let canon = canonicalize(path.as_ref());
        // Drop the map guard before nested SARC lookups recurse into the map.
        // A map miss means the path is not a vanilla file at all (e.g. a
        // mod-added resource); callers distinguish absence from a broken dump
        // by this variant, so it must not surface as a generic error.
        let paths = *self
            .file_map
            .get(&canon)
            .ok_or_else(|| ROMError::FileNotFound(canon.clone(), self.source.host_path().into()))?;
        let Some((dump, file_path)) = paths
            .iter()
            .enumerate()
            .find(|(_, file_path)| !file_path.is_empty())
        else {
            return Err(ROMError::FileNotFound(
                canon,
                self.source.host_path().into(),
            ));
        };
        if file_path.contains("//") {
            self.get_bytes_from_sarc(file_path, dump == 0)
        } else {
            match dump {
                0 => {
                    self.source
                        .get_aoc_file_data(&PathBuf::from(file_path.to_string()))
                }
                1 => {
                    self.source
                        .get_update_file_data(&PathBuf::from(file_path.to_string()))
                }
                2 => {
                    self.source
                        .get_base_file_data(&PathBuf::from(file_path.to_string()))
                }
                _ => unreachable!("An [Arc<&str>;3] cannot be longer than length 3"),
            }
        }
    }

    pub fn get_aoc_bytes_uncached(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        let canon = canonicalize(path.as_ref());
        // Drop the map guard before nested SARC lookups recurse into the map.
        // Same as `get_bytes_uncached`: a map miss is absence, not a dump error.
        let paths = *self
            .file_map
            .get(&canon)
            .ok_or_else(|| ROMError::FileNotFound(canon.clone(), self.source.host_path().into()))?;
        let file_path = paths[0];
        if file_path.is_empty() {
            return Err(ROMError::FileNotFound(
                canon,
                self.source.host_path().into(),
            ));
        }
        if file_path.contains("//") {
            self.get_bytes_from_sarc(file_path, true)
        } else {
            self.source
                .get_aoc_file_data(&PathBuf::from(file_path.to_string()))
        }
    }

    pub fn get_bytes_from_sarc(&self, nest_path: &str, aoc: bool) -> Result<Vec<u8>> {
        let parts = nest_path.split("//").collect::<Vec<_>>();
        let root_str = format!("Aoc/0010/{}", parts[0]);
        let root = if aoc { root_str.as_str() } else { parts[0] };
        let (super_container_path, container_path, file_path) = match parts.len() {
            2 => (None, root, parts[1]),
            3 => (Some(root), parts[1], parts[2]),
            _ => unreachable!("All sarc paths have 2 or 3 parts"),
        };
        let parent = self
            .sarc_cache
            .try_get_with(container_path.into(), || -> Result<_> {
                match super_container_path {
                    None => {
                        Ok(Arc::new(
                            Sarc::new(self.get_bytes_uncached(container_path)?)
                                .map_err(|e| anyhow::format_err!("{e}"))?,
                        ))
                    }
                    Some(p) => {
                        let root = self
                            .sarc_cache
                            .try_get_with(p.into(), || -> anyhow_ext::Result<Arc<Sarc<'static>>> {
                                Ok(Arc::new(
                                    Sarc::new(self.get_bytes_uncached(p)?)
                                        .map_err(|e| anyhow::format_err!("{e}"))?,
                                ))
                            })
                            .map_err(|e| {
                                Arc::try_unwrap(e).unwrap_or_else(|e| anyhow::format_err!("{e}"))
                            })?;
                        let sarc = Sarc::new(
                            root.get_data(container_path)
                                .context("Couldn't get nested SARC")?
                                .to_vec(),
                        )
                        .map_err(|e| {
                            ROMError::FileNotFound(format!("{e}").into(), container_path.into())
                        })?;
                        Ok(Arc::new(sarc))
                    }
                }
            })
            .map_err(|e| Arc::try_unwrap(e).unwrap_or_else(|e| ROMError::Any(e.into())))?;
        Ok(roead::yaz0::decompress_if(
            parent
                .get_data(file_path)
                .with_context(|| format!("Could not get nested file at {nest_path}"))?,
        )
        .into())
    }

    pub fn languages(&self) -> dashmap::mapref::one::RefMut<'_, PathBuf, Vec<Language>> {
        static LANGS: LazyLock<DashMap<PathBuf, Vec<Language>>> = LazyLock::new(Default::default);
        LANGS
            .entry(self.source().host_path().to_path_buf())
            .or_insert_with(|| {
                Language::iter()
                    .filter(|l| self.source().file_exists(l.bootup_path().as_str().as_ref()))
                    .copied()
                    .collect()
            })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use roead::{Endian as RoeadEndian, sarc::SarcWriter};

    use super::ResourceReader;
    use crate::ROMError;

    // `Unpacked::new` validates dumps by looking for these marker files.
    fn make_content_dump(root: &Path) -> PathBuf {
        let content = root.join("content");
        let clustering = content.join("Map/MainField/A-1/A-1.00_Clustering.sblwp");
        std::fs::create_dir_all(
            clustering
                .parent()
                .expect("the dump file has a parent folder"),
        )
        .expect("create the dump's folder");
        std::fs::write(&clustering, b"").expect("write the dump's test file");
        content
    }

    fn make_update_dump(root: &Path) -> PathBuf {
        let update = root.join("update");
        let test = update.join("Actor/Pack/Enemy_Lynel_Dark.sbactorpack");
        std::fs::create_dir_all(test.parent().expect("the dump file has a parent folder"))
            .expect("create the dump's folder");
        std::fs::write(&test, b"").expect("write the dump's test file");
        update
    }

    fn write_base_arrow(content: &Path, data: &[u8]) {
        let mut outer = SarcWriter::new(RoeadEndian::Big);
        outer.files.insert(
            "Actor/Pack/AncientArrow.sbactorpack".into(),
            arrow_pack(data),
        );
        std::fs::create_dir_all(content.join("Pack")).expect("create the base pack folder");
        std::fs::write(content.join("Pack/TitleBG.pack"), outer.to_binary())
            .expect("write the base TitleBG pack");
    }

    fn write_update_arrow(update: &Path, data: &[u8]) {
        let pack = update.join("Actor/Pack/Weapon_Arrow_020.sbactorpack");
        std::fs::create_dir_all(pack.parent().expect("the update pack has a parent"))
            .expect("create the update actor pack folder");
        std::fs::write(pack, arrow_pack(data)).expect("write the update actor pack");
    }

    fn arrow_pack(data: &[u8]) -> Vec<u8> {
        let mut pack = SarcWriter::new(RoeadEndian::Big);
        pack.files
            .insert("Actor/AIProgram/ArrowRoot.baiprog".into(), data.to_vec());
        pack.to_binary()
    }

    #[test]
    fn the_mapped_update_copy_wins_over_the_base_copy() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let content = make_content_dump(dir.path());
        let update = make_update_dump(dir.path());
        write_base_arrow(&content, b"base");
        write_update_arrow(&update, b"update");
        let reader = ResourceReader::from_unpacked_dirs(
            Some(&content),
            Some(&update),
            None::<&Path>,
            uk_content::prelude::Endian::Big,
        )
        .expect("create the dump reader");

        let data = reader
            .get_bytes_uncached("Actor/AIProgram/ArrowRoot.baiprog")
            .expect("read the mapped update resource");
        assert_eq!(data, b"update");
    }

    #[test]
    fn a_missing_update_copy_does_not_fall_back_to_the_base_dump() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let content = make_content_dump(dir.path());
        let update = make_update_dump(dir.path());
        write_base_arrow(&content, b"valid but wrong base copy");
        let reader = ResourceReader::from_unpacked_dirs(
            Some(&content),
            Some(&update),
            None::<&Path>,
            uk_content::prelude::Endian::Big,
        )
        .expect("create the dump reader");

        reader
            .get_bytes_uncached("Actor/AIProgram/ArrowRoot.baiprog")
            .expect_err("a valid base copy must not replace the missing update copy");
    }

    #[test]
    fn a_file_that_is_nowhere_is_an_error() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let content = make_content_dump(dir.path());
        let update = make_update_dump(dir.path());
        let reader = ResourceReader::from_unpacked_dirs(
            Some(&content),
            Some(&update),
            None::<&Path>,
            uk_content::prelude::Endian::Big,
        )
        .expect("create the dump reader");

        // This resource has only an update-dump location.
        let error = reader
            .get_bytes_uncached("Model/Weapon_Sword_050.bfres")
            .expect_err("the file is not in the dump");
        assert!(
            matches!(error, ROMError::FileNotFound(..)),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn a_path_absent_from_the_vanilla_file_map_is_file_not_found() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let content = make_content_dump(dir.path());
        let reader = ResourceReader::from_unpacked_dirs(
            Some(&content),
            None::<&Path>,
            None::<&Path>,
            uk_content::prelude::Endian::Big,
        )
        .expect("create the dump reader");

        // A mod-added resource is not in the vanilla file map at all. Callers
        // (e.g. BNP pack inflation) treat FileNotFound as genuine absence and
        // every other error as a broken dump, so the miss must keep that shape.
        let error = reader
            .get_bytes_uncached("Actor/Pack/Enemy_Chuchu_Boss.bactorpack")
            .expect_err("the file is not a vanilla resource");
        assert!(
            matches!(error, ROMError::FileNotFound(..)),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn an_aoc_path_absent_from_the_vanilla_file_map_is_file_not_found() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let content = make_content_dump(dir.path());
        let reader = ResourceReader::from_unpacked_dirs(
            Some(&content),
            None::<&Path>,
            None::<&Path>,
            uk_content::prelude::Endian::Big,
        )
        .expect("create the dump reader");

        let error = reader
            .get_aoc_bytes_uncached("Actor/Pack/Enemy_Chuchu_Boss.bactorpack")
            .expect_err("the file is not a vanilla resource");
        assert!(
            matches!(error, ROMError::FileNotFound(..)),
            "unexpected error: {error}"
        );
    }
}
