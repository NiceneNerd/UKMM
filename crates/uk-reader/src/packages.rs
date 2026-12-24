use std::{
    cell::RefCell,
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

use libhac::{
    Keys, ReadAt, SubStorage, TitleId,
    cnmt::{Cnmt, MetaType},
    nca::{ContentType, Nca, TitleKeys},
    partition::PartitionFs,
    romfs::{RomFs, RomFsFile},
    ticket::Ticket,
    xci::XciRoot,
};
use serde::{Deserialize, Serialize};

use super::{
    BinType, FILE_MAP_NX, ROMError, ResourceLoader, ResourceReader, Result, construct_res_cache,
    construct_sarc_cache,
};

const BOTW_APPLICATION: TitleId = TitleId(0x01007EF00011E000);
const CONTENT_TEST: &str = "Map/MainField/A-1/A-1.00_Clustering.sblwp";
const UPDATE_TEST: &str = "Actor/Pack/Enemy_Lynel_Dark.sbactorpack";
const AOC_TEST: &str = "Pack/AocMainField.pack";

type FileNca = Nca<SubStorage<Arc<File>>>;

/// Paths to a Switch package dump. No keys or opened package state is
/// serialized. Each thread opens its own session on first use.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct Packages {
    application: u64,
    base: PathBuf,
    updates: Vec<PathBuf>,
    dlc: Vec<PathBuf>,
    keys: PathBuf,
}

struct OpenPackage {
    path: PathBuf,
    ncas: Vec<FileNca>,
    title_keys: TitleKeys,
    metas: Vec<Cnmt>,
}

fn invalid(path: &Path, message: impl ToString) -> ROMError {
    ROMError::InvalidDump(message.to_string().into(), path.to_path_buf())
}

fn hac(path: &Path, error: libhac::Error) -> ROMError {
    ROMError::Any(
        anyhow::Error::new(error)
            .context(format!("Failed to read Switch package {}", path.display())),
    )
}

impl OpenPackage {
    fn open(path: &Path, keys: &Keys) -> Result<Self> {
        let file = Arc::new(File::open(path)?);
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let entries = match extension.as_deref() {
            Some("nsp") => {
                PartitionFs::parse_pfs0(&file)
                    .map_err(|e| hac(path, e))?
                    .entries()
                    .to_vec()
            }
            Some("xci") => {
                let xci = XciRoot::parse(&file).map_err(|e| hac(path, e))?;
                let secure = xci.root.find("secure").ok_or_else(|| {
                    invalid(path, "XCI has no secure partition containing the game")
                })?;
                xci.partition(&file, secure)
                    .map_err(|e| hac(path, e))?
                    .entries()
                    .to_vec()
            }
            Some("nsz" | "xcz") => {
                return Err(invalid(path, "NSZ/XCZ packages are not supported yet"));
            }
            _ => {
                return Err(invalid(
                    path,
                    "Expected a plain .nsp or .xci package (split XCIs are not supported)",
                ));
            }
        };

        let mut title_keys = TitleKeys::new();
        for entry in entries.iter().filter(|e| e.name.ends_with(".tik")) {
            let bytes = file
                .read_vec(entry.offset, entry.size as usize)
                .map_err(|e| hac(path, e))?;
            let ticket = Ticket::parse(&bytes).map_err(|e| hac(path, e))?;
            if let Some(key) = ticket.title_key(keys) {
                title_keys.insert(ticket.rights_id, key);
            } else {
                log::warn!(
                    "Could not obtain a title key from the ticket in {}",
                    path.display()
                );
            }
        }

        let mut ncas = Vec::new();
        let mut metas = Vec::new();
        for entry in entries.iter().filter(|e| e.name.ends_with(".nca")) {
            let storage = SubStorage::new(file.clone(), entry.offset, entry.size)
                .map_err(|e| hac(path, e))?;
            let nca = Nca::open(keys, storage).map_err(|e| hac(path, e))?;
            if nca.content_type() == ContentType::META {
                let section = nca
                    .open_section(nca.data_section_index(), &title_keys)
                    .map_err(|e| hac(path, e))?;
                let pfs = PartitionFs::parse_pfs0(&section).map_err(|e| hac(path, e))?;
                for meta_entry in pfs.entries().iter().filter(|e| e.name.ends_with(".cnmt")) {
                    let bytes = section
                        .read_vec(meta_entry.offset, meta_entry.size as usize)
                        .map_err(|e| hac(path, e))?;
                    metas.push(Cnmt::parse(&bytes).map_err(|e| hac(path, e))?);
                }
            }
            ncas.push(nca);
        }
        if metas.is_empty() {
            return Err(invalid(path, "No content meta (CNMT) found"));
        }
        Ok(Self {
            path: path.to_path_buf(),
            ncas,
            title_keys,
            metas,
        })
    }

    fn application(&self, title: TitleId) -> Result<&Cnmt> {
        self.metas
            .iter()
            .find(|m| m.meta_type == MetaType::APPLICATION && m.title_id == title)
            .ok_or_else(|| {
                invalid(
                    &self.path,
                    format!("Not the expected base-game package (expected title {title})"),
                )
            })
    }

    fn patch(&self, title: TitleId) -> Result<&Cnmt> {
        self.metas
            .iter()
            .find(|m| m.meta_type == MetaType::PATCH && m.application_title_id() == title)
            .ok_or_else(|| invalid(&self.path, "Not an update for the base-game package"))
    }

    fn add_on(&self, title: TitleId) -> Result<&Cnmt> {
        self.metas
            .iter()
            .find(|m| m.meta_type == MetaType::ADD_ON_CONTENT && m.application_title_id() == title)
            .ok_or_else(|| invalid(&self.path, "Not DLC for the base-game package"))
    }

    fn into_single(self, content_type: ContentType) -> Result<FileNca> {
        let mut matches = self
            .ncas
            .into_iter()
            .filter(|nca| nca.content_type() == content_type);
        let first = matches.next().ok_or_else(|| {
            invalid(
                &self.path,
                format!("No NCA with content type {content_type:?}"),
            )
        })?;
        if matches.next().is_some() {
            return Err(invalid(
                &self.path,
                format!("Multiple NCAs with content type {content_type:?}"),
            ));
        }
        Ok(first)
    }

    fn into_data(self) -> Result<Vec<FileNca>> {
        let ncas: Vec<_> = self
            .ncas
            .into_iter()
            .filter(|nca| {
                matches!(
                    nca.content_type(),
                    ContentType::DATA | ContentType::PUBLIC_DATA
                )
            })
            .collect();
        if ncas.is_empty() {
            return Err(invalid(&self.path, "No DLC data NCA found"));
        }
        Ok(ncas)
    }
}

struct PackageRomFs {
    reader: Box<dyn ReadAt>,
    romfs:  RomFs,
    files:  HashMap<String, RomFsFile>,
}

impl PackageRomFs {
    fn open(path: &Path, reader: Box<dyn ReadAt>) -> Result<Self> {
        let romfs = RomFs::open(&reader).map_err(|e| hac(path, e))?;
        let files = romfs
            .files()
            .map_err(|e| hac(path, e))?
            .into_iter()
            .map(|file| {
                let path = file.path.trim_start_matches('/').to_owned();
                (path, file)
            })
            .collect();
        Ok(Self {
            reader,
            romfs,
            files,
        })
    }

    fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn read(&self, source: &Path, path: &str) -> Result<Vec<u8>> {
        let file = self
            .files
            .get(path)
            .ok_or_else(|| ROMError::FileNotFound(path.into(), source.to_path_buf()))?;
        self.romfs
            .read_file(&self.reader, file)
            .map_err(|e| hac(source, e))
    }
}

struct PackageSession {
    base: PackageRomFs,
    dlc:  Vec<PackageRomFs>,
}

fn package_path(name: &Path) -> String {
    name.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned()
}

impl PackageSession {
    fn open(config: &Packages) -> Result<Self> {
        let keys = Keys::load(&config.keys).map_err(|e| hac(&config.keys, e))?;
        let application = TitleId(config.application);
        let base_package = OpenPackage::open(&config.base, &keys)?;
        base_package.application(application)?;
        let base_title_keys = base_package.title_keys.clone();
        let base_nca = base_package.into_single(ContentType::PROGRAM)?;

        let mut selected_update = None;
        for path in &config.updates {
            let package = OpenPackage::open(path, &keys)?;
            let version = package.patch(application)?.title_version;
            if selected_update
                .as_ref()
                .is_none_or(|(current, _): &(u32, OpenPackage)| version > *current)
            {
                selected_update = Some((version, package));
            }
        }

        let base = if let Some((_, update_package)) = selected_update {
            let update_path = update_package.path.clone();
            let update_title_keys = update_package.title_keys.clone();
            let update_nca = update_package.into_single(ContentType::PROGRAM)?;
            let data = update_nca.data_section_index();
            let reader = update_nca
                .into_patch_section(base_nca, data, &update_title_keys, &base_title_keys)
                .map_err(|e| hac(&update_path, e))?;
            PackageRomFs::open(&update_path, Box::new(reader))?
        } else {
            let data = base_nca.data_section_index();
            let reader = base_nca
                .into_section(data, &base_title_keys)
                .map_err(|e| hac(&config.base, e))?;
            PackageRomFs::open(&config.base, Box::new(reader))?
        };

        if application == BOTW_APPLICATION {
            if !base.contains(CONTENT_TEST) {
                return Err(ROMError::MissingDumpDir("base game", config.base.clone()));
            }
            if !base.contains(UPDATE_TEST) {
                return Err(ROMError::MissingDumpDir(
                    "1.6.0 update",
                    config
                        .updates
                        .last()
                        .cloned()
                        .unwrap_or_else(|| config.base.clone()),
                ));
            }
        }

        let mut dlc = Vec::new();
        for path in &config.dlc {
            let package = OpenPackage::open(path, &keys)?;
            let meta = package.add_on(application)?;
            let title_id = meta.title_id;
            let version = meta.title_version;
            let title_keys = package.title_keys.clone();
            for nca in package.into_data()? {
                let data = nca.data_section_index();
                let reader = nca
                    .into_section(data, &title_keys)
                    .map_err(|e| hac(path, e))?;
                dlc.push((
                    title_id,
                    version,
                    PackageRomFs::open(path, Box::new(reader))?,
                ));
            }
        }
        dlc.sort_by_key(|(title_id, version, _)| (*title_id, *version));
        if application == BOTW_APPLICATION
            && !dlc.is_empty()
            && !dlc.iter().any(|(_, _, package)| package.contains(AOC_TEST))
        {
            return Err(ROMError::MissingDumpDir("DLC", config.base.clone()));
        }
        Ok(Self {
            base,
            dlc: dlc.into_iter().map(|(_, _, package)| package).collect(),
        })
    }

    fn read_base(&self, source: &Path, path: &str) -> Result<Vec<u8>> {
        self.base.read(source, path)
    }

    fn read_aoc(&self, source: &Path, path: &str) -> Result<Vec<u8>> {
        for package in self.dlc.iter().rev() {
            if package.contains(path) {
                return package.read(source, path);
            }
        }
        Err(ROMError::FileNotFound(path.into(), source.to_path_buf()))
    }

    fn exists(&self, path: &str) -> bool {
        self.base.contains(path) || self.dlc.iter().rev().any(|p| p.contains(path))
    }
}

thread_local! {
    static SESSIONS: RefCell<HashMap<Packages, PackageSession>> = RefCell::new(HashMap::new());
}

impl Packages {
    fn new(
        application: TitleId,
        base: PathBuf,
        updates: Vec<PathBuf>,
        dlc: Vec<PathBuf>,
        keys: PathBuf,
    ) -> Self {
        Self {
            application: application.0,
            base,
            updates,
            dlc,
            keys,
        }
    }

    fn with_session<R>(&self, f: impl FnOnce(&PackageSession) -> Result<R>) -> Result<R> {
        SESSIONS.with(|sessions| {
            let mut sessions = sessions.borrow_mut();
            if !sessions.contains_key(self) {
                let session = PackageSession::open(self)?;
                sessions.insert(self.clone(), session);
            }
            let session = sessions.get(self).ok_or(ROMError::OtherMessage(
                "Failed to initialize package session",
            ))?;
            f(session)
        })
    }

    fn validate(&self) -> Result<()> {
        self.with_session(|_| Ok(()))
    }
}

#[typetag::serde]
impl ResourceLoader for Packages {
    fn get_base_file_data(&self, name: &Path) -> Result<Vec<u8>> {
        let path = package_path(name);
        self.with_session(|session| session.read_base(&self.base, &path))
    }

    fn get_update_file_data(&self, name: &Path) -> Result<Vec<u8>> {
        // UKMM's NX file map has no separate update tier: base is patched.
        self.get_base_file_data(name)
    }

    fn get_aoc_file_data(&self, name: &Path) -> Result<Vec<u8>> {
        let path = package_path(name);
        self.with_session(|session| session.read_aoc(&self.base, &path))
    }

    fn file_exists(&self, name: &Path) -> bool {
        let path = package_path(name);
        self.with_session(|session| Ok(session.exists(&path)))
            .unwrap_or(false)
    }

    fn host_path(&self) -> &Path {
        &self.base
    }
}

impl ResourceReader {
    /// Open a Switch dump from plain NSP/XCI packages. The base is one NSP
    /// or XCI, updates and DLC are NSP lists, and `keys` is a `prod.keys`
    /// path. The highest supplied BOTW update is applied.
    pub fn from_packages(
        base: impl AsRef<Path>,
        updates: Vec<PathBuf>,
        dlc: Vec<PathBuf>,
        keys: impl AsRef<Path>,
    ) -> Result<Self> {
        let source = Packages::new(
            BOTW_APPLICATION,
            base.as_ref().to_path_buf(),
            updates,
            dlc,
            keys.as_ref().to_path_buf(),
        );
        source.validate()?;
        Ok(Self {
            source: Box::new(source),
            cache: construct_res_cache(),
            sarc_cache: construct_sarc_cache(),
            bin_type: BinType::Nintendo,
            file_map: FILE_MAP_NX.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOTK_APPLICATION: TitleId = TitleId(0x0100F2C0115B6000);

    #[test]
    fn synthetic_nsp_and_xci_packages_work() {
        let dir = tempfile::tempdir().expect("fixture tempdir");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        for base in [&fixture.base_nsp, &fixture.base_xci] {
            let reader = ResourceReader::from_packages(
                base,
                vec![fixture.old_update_nsp.clone(), fixture.update_nsp.clone()],
                vec![fixture.dlc_nsp.clone()],
                &fixture.keys,
            )
            .expect("open synthetic packages");
            assert_eq!(
                reader
                    .source()
                    .get_base_file_data(Path::new(uk_testkit::switch::PACK_TEST))
                    .expect("read updated pack"),
                uk_testkit::switch::UPDATED_PACK
            );
            assert_eq!(
                reader
                    .get_bytes_uncached(uk_testkit::switch::PACK_TEST)
                    .expect("read through the NX file map"),
                uk_testkit::switch::UPDATED_PACK
            );
            assert_eq!(
                reader
                    .get_aoc_bytes_uncached("Aoc/0010/Pack/AocMainField.pack")
                    .expect("read DLC through the NX file map"),
                uk_testkit::switch::DLC_PACK
            );
            assert_eq!(
                reader
                    .get_bytes_uncached("Actor/DropTable/Enemy_Lynel_Dark.bdrop")
                    .expect("read a resource nested in an actor pack"),
                uk_testkit::switch::DROP_TABLE
            );
            assert_eq!(
                reader
                    .source()
                    .get_aoc_file_data(Path::new(uk_testkit::switch::AOC_TEST))
                    .expect("read DLC pack"),
                uk_testkit::switch::DLC_PACK
            );
            assert!(
                reader
                    .source()
                    .file_exists(Path::new(uk_testkit::switch::UPDATE_TEST))
            );

            let cloned = reader.clone();
            let from_thread = std::thread::spawn(move || {
                cloned
                    .source()
                    .get_base_file_data(Path::new(uk_testkit::switch::PACK_TEST))
                    .expect("read on another thread")
            })
            .join()
            .expect("join reader thread");
            assert_eq!(from_thread, uk_testkit::switch::UPDATED_PACK);
        }
    }

    #[test]
    fn synthetic_updated_base_only() {
        let dir = tempfile::tempdir().expect("fixture tempdir");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        let reader =
            ResourceReader::from_packages(&fixture.updated_nsp, vec![], vec![], &fixture.keys)
                .expect("open plain updated base");
        assert_eq!(
            reader
                .source()
                .get_base_file_data(Path::new(uk_testkit::switch::PACK_TEST))
                .expect("read plain pack"),
            uk_testkit::switch::UPDATED_PACK
        );
    }

    #[test]
    fn public_data_dlc_is_readable() {
        let dir = tempfile::tempdir().expect("fixture tempdir");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        let reader = ResourceReader::from_packages(
            &fixture.updated_nsp,
            vec![],
            vec![fixture.public_dlc_nsp],
            &fixture.keys,
        )
        .expect("open public-data DLC");
        assert_eq!(
            reader
                .source()
                .get_aoc_file_data(Path::new(uk_testkit::switch::AOC_TEST))
                .expect("read public DLC pack"),
            uk_testkit::switch::DLC_PACK
        );
    }

    #[test]
    fn synthetic_update_selection_and_validation() {
        let dir = tempfile::tempdir().expect("fixture tempdir");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        for updates in [
            vec![fixture.update_nsp.clone(), fixture.old_update_nsp.clone()],
            vec![fixture.old_update_nsp.clone(), fixture.update_nsp.clone()],
        ] {
            let reader =
                ResourceReader::from_packages(&fixture.base_nsp, updates, vec![], &fixture.keys)
                    .expect("select newest update");
            assert_eq!(
                reader
                    .source()
                    .get_base_file_data(Path::new(uk_testkit::switch::PACK_TEST))
                    .expect("read selected update"),
                uk_testkit::switch::UPDATED_PACK
            );
        }

        ResourceReader::from_packages(&fixture.updated_nsp, vec![], vec![], &fixture.keys)
            .expect("accept an already updated base");
        assert!(
            ResourceReader::from_packages(&fixture.base_nsp, vec![], vec![], &fixture.keys)
                .is_err(),
            "an unupdated base without an update must be rejected"
        );
        assert!(
            ResourceReader::from_packages(&fixture.update_nsp, vec![], vec![], &fixture.keys)
                .is_err(),
            "an update is not a base-game package"
        );
    }

    #[test]
    #[ignore = "requires local Switch packages and prod.keys"]
    fn reads_a_real_base_xci_and_update_nsp() {
        let Ok(base) = std::env::var("UKMM_TEST_SWITCH_BASE") else {
            return;
        };
        let Ok(update) = std::env::var("UKMM_TEST_SWITCH_UPDATE") else {
            return;
        };
        let Ok(keys) = std::env::var("UKMM_TEST_SWITCH_KEYS") else {
            return;
        };
        let packages = Packages::new(
            TOTK_APPLICATION,
            base.into(),
            vec![update.into()],
            vec![],
            keys.into(),
        );
        packages.validate().expect("open real packages");
        let bytes = packages
            .get_base_file_data(Path::new(
                "WorldMgr/WorldParam/CDungeon.game__wm__WorldParam.bgyml",
            ))
            .expect("read a patched resource");
        assert_eq!(bytes.len(), 240);
        assert!(packages.file_exists(Path::new(
            "WorldMgr/WorldParam/CDungeon.game__wm__WorldParam.bgyml"
        )));
        let cloned = packages.clone();
        assert_eq!(
            bytes,
            cloned
                .get_update_file_data(Path::new(
                    "WorldMgr/WorldParam/CDungeon.game__wm__WorldParam.bgyml"
                ))
                .expect("read through cloned package loader")
        );
    }
}
