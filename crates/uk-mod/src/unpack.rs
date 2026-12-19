mod de;
use std::{
    collections::BTreeSet,
    io::{BufReader, Read, Write},
    ops::Deref,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use anyhow_ext::{Context, Result, bail};
use botw_utils::hashes::StockHashTable;
use dashmap::DashMap;
use fs_err as fs;
use join_str::jstr;
use jwalk::WalkDir;
use lenient_semver::Version;
use mmap_rs::{Mmap, MmapOptions};
use ouroboros::self_referencing;
use parking_lot::Mutex;
use path_slash::PathExt;
use rayon::prelude::*;
use roead::{
    sarc::SarcWriter,
    yaz0::{compress, compress_if},
};
use serde::Serialize;
use smartstring::alias::String;
use uk_content::{
    canonicalize,
    constants::Language,
    platform_content, platform_prefixes,
    prelude::{Endian, Mergeable, Resource},
    resource::{MergeableResource, ResourceData, SarcMap},
    util::{HashMap, IndexSet},
};
use uk_reader::{ResourceLoader, ResourceReader};

/// Identifies containers that are not UKMM mods so callers can try legacy conversion.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("Mod missing meta file")]
    MissingMeta,
    #[error("Not a valid zip archive")]
    NotAnArchive,
}

impl OpenError {
    /// Returns true for a missing `meta.yml` or an invalid ZIP archive.
    pub fn is_not_ukmm_mod(err: &anyhow_ext::Error) -> bool {
        err.downcast_ref::<Self>().is_some()
            || matches!(
                err.downcast_ref::<piz::result::ZipError>(),
                Some(piz::result::ZipError::InvalidArchive(_))
            )
    }
}

use crate::{Manifest, Meta, ModOption};

pub enum ZipData {
    Owned(Vec<u8>),
    Memory(Mmap),
}

impl Deref for ZipData {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        match self {
            ZipData::Owned(d) => d.as_slice(),
            ZipData::Memory(d) => d.as_slice(),
        }
    }
}

impl std::fmt::Debug for ZipData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ptr = match self {
            ZipData::Owned(v) => v.as_ptr() as usize,
            ZipData::Memory(m) => m.as_ptr() as usize,
        };
        f.debug_struct("ZipData")
            .field(
                match self {
                    ZipData::Owned(_) => "Owned",
                    ZipData::Memory(_) => "Memory",
                },
                &format!("0x{:x}", ptr),
            )
            .finish()
    }
}

#[self_referencing]
pub struct ParallelZipReader {
    data:  ZipData,
    #[borrows(data)]
    #[covariant]
    zip:   piz::ZipArchive<'this>,
    #[borrows(zip)]
    #[covariant]
    files: HashMap<&'this Path, &'this piz::read::FileMetadata<'this>>,
}

unsafe impl Send for ParallelZipReader {}
unsafe impl Sync for ParallelZipReader {}

impl std::fmt::Debug for ParallelZipReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ParallelZipReader").finish_non_exhaustive()
    }
}

impl ParallelZipReader {
    pub fn open(path: impl AsRef<Path>, peek: bool) -> Result<Self> {
        fn inner(path: &Path, peek: bool) -> Result<ParallelZipReader> {
            let mut file = std::fs::File::open(path)?;
            let len = file.metadata()?.len() as usize;
            let self_ = ParallelZipReaderTryBuilder {
            data: if len > (1024 * 1024 * 256) || peek {
                unsafe { ZipData::Memory(MmapOptions::new(len).expect("Bad map size").with_file(&file, 0).map()?) }
            } else {
                let mut buffer = vec![0u8; len];
                file.read_exact(&mut buffer)?;
                ZipData::Owned(buffer)
            },
            zip_builder: |map: &ZipData| -> Result<piz::ZipArchive<'_>> {
                Ok(piz::ZipArchive::new(map)?)
            },
            files_builder:
                |zip: &piz::ZipArchive<'_>| -> Result<HashMap<&Path, &piz::read::FileMetadata>> {
                    Ok(zip
                        .entries()
                        .iter()
                        .map(|e| (e.path.as_std_path(), e))
                        .collect::<HashMap<_, _>>())
                },
        }
        .try_build()?;
            Ok(self_)
        }
        inner(path.as_ref(), peek)
    }

    pub fn iter(&self) -> impl Iterator<Item = &&Path> {
        self.borrow_files().keys()
    }

    fn get_optional_file(&self, file: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
        fn inner(self_: &ParallelZipReader, file: &Path) -> Result<Option<Vec<u8>>> {
            let metadata = self_.borrow_files().get(file);
            let Some(metadata) = metadata else {
                return Ok(None);
            };
            let mut reader = self_
                .borrow_zip()
                .read(metadata)
                .with_context(|| format!("Failed to lookup file {} in ZIP", metadata.path))?;
            let mut buffer = vec![0u8; metadata.size];
            reader
                .read_exact(&mut buffer)
                .with_context(|| format!("Failed to read file {} from ZIP", metadata.path))?;
            Ok(Some(buffer))
        }
        inner(self, file.as_ref())
    }

    pub fn get_file(&self, file: impl AsRef<Path>) -> Result<Vec<u8>> {
        self.get_optional_file(file.as_ref())?
            .with_context(|| format!("File {} not found in ZIP", file.as_ref().display()))
    }
}

#[inline]
pub fn init_decompressor() -> Arc<Mutex<zstd::bulk::Decompressor<'static>>> {
    Arc::new(Mutex::new(
        zstd::bulk::Decompressor::with_dictionary(super::DICTIONARY).unwrap(),
    ))
}

#[derive(Clone, Serialize)]
pub struct ModReader {
    pub path: PathBuf,
    options: Vec<ModOption>,
    pub meta: Meta,
    pub manifest: Manifest,
    #[serde(skip, default = "init_decompressor")]
    decompressor: Arc<Mutex<zstd::bulk::Decompressor<'static>>>,
    #[serde(skip_serializing)]
    zip: Arc<Option<ParallelZipReader>>,
}

impl std::fmt::Debug for ModReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModReader")
            .field("path", &self.path)
            .field("options", &self.options)
            .field("meta", &self.meta)
            .field("manifest", &self.manifest)
            .field("decompressor", &"zstd::bulk::Decompressor<'static>")
            .field("zip", &self.zip)
            .finish()
    }
}

#[typetag::serde]
impl ResourceLoader for ModReader {
    fn get_base_file_data(&self, name: &Path) -> uk_reader::Result<Vec<u8>> {
        self.get_file_data(name)
    }

    fn get_update_file_data(&self, name: &Path) -> uk_reader::Result<Vec<u8>> {
        self.get_file_data(name)
    }

    fn get_aoc_file_data(&self, name: &Path) -> uk_reader::Result<Vec<u8>> {
        self.get_file_data(format!("Aoc/0010/{}", name.to_string_lossy()))
    }

    fn file_exists(&self, name: &Path) -> bool {
        let name: String = name.to_slash_lossy().into();
        self.manifest.content_files.contains(&name) || self.manifest.aoc_files.contains(&name)
    }

    fn host_path(&self) -> &Path {
        &self.path
    }
}

impl ModReader {
    /// Reads one stored resource, returning `None` only when its path is absent.
    fn read_stored(&self, path: &Path, canon: &str) -> Result<Option<Vec<u8>>> {
        if let Some(zip) = self.zip.as_ref() {
            let data = zip.get_optional_file(path).with_context(|| {
                format!(
                    "Failed to read resource {canon} from mod {}",
                    self.meta.name
                )
            })?;
            data.map(|data| self.decompress(data.as_slice()))
                .transpose()
                .with_context(|| {
                    format!(
                        "Failed to decompress resource {canon} from mod {}",
                        self.meta.name
                    )
                })
        } else {
            let full_path = self.path.join(path);
            match fs::read(&full_path) {
                Ok(data) => Ok(Some(data)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => {
                    Err(error).with_context(|| {
                        format!(
                            "Failed to read resource {canon} from mod {} at {}",
                            self.meta.name,
                            full_path.display()
                        )
                    })
                }
            }
        }
    }

    /// Finds the base or first enabled-option copy of a resource.
    fn read_file_data(&self, name: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
        let canon = canonicalize(name);
        if let Some(data) = self.read_stored(Path::new(canon.as_str()), canon.as_str())? {
            return Ok(Some(data));
        }
        for opt in &self.options {
            let path = Path::new("options").join(&opt.path).join(canon.as_str());
            if let Some(data) = self.read_stored(&path, canon.as_str())? {
                return Ok(Some(data));
            }
        }
        Ok(None)
    }

    fn get_file_data(&self, name: impl AsRef<Path>) -> uk_reader::Result<Vec<u8>> {
        let canon = canonicalize(name.as_ref());
        let data = self.read_file_data(name.as_ref())?.with_context(|| {
            format!(
                "Failed to find file {} (canonical path {}) from mod {}",
                name.as_ref().display(),
                canon,
                self.meta.name
            )
        })?;
        Ok(data)
    }

    #[inline]
    fn decompress(&self, data: &[u8]) -> Result<Vec<u8>> {
        let mut decomp = self.decompressor.lock();
        let size = zstd::bulk::Decompressor::upper_bound(data).unwrap_or(data.len() * 1024);
        decomp
            .decompress(data, size)
            .or_else(|e| zstd::decode_all(data).context(e))
    }

    fn open_inner(path: &Path, options: Vec<ModOption>, peek: bool) -> Result<Self> {
        let path = path.to_path_buf();
        let result = if path.is_file() {
            match peek {
                true => ModReader::open_zipped_peek(path, options),
                false => ModReader::open_zipped(path, options),
            }
        } else {
            ModReader::open_unzipped(path, options)
        }?;
        let name = result.meta.name.as_str();
        let mod_api = Version::parse(&result.meta.api)
            .map_err(|e| anyhow_ext::anyhow!("{e}"))
            .context("Invalid API version for mod")?;
        let current_api = Version::parse(env!("CARGO_PKG_VERSION"))?;
        if current_api.major != mod_api.major {
            bail!("{name} build with unsupported UKMM version: {mod_api}")
        } else if current_api.minor > mod_api.minor && current_api.major == 0 {
            log::warn!(
                "{name} is from an older UKMM prerelease (v{mod_api}), compatibility not \
                 guaranteed"
            )
        } else if current_api.minor < mod_api.minor {
            log::warn!(
                "{name} was made with a newer UKMM version (v{mod_api}), might contain \
                 incompatible features"
            )
        }
        Ok(result)
    }

    pub fn open(path: impl AsRef<Path>, options: impl Into<Vec<ModOption>>) -> Result<Self> {
        Self::open_inner(path.as_ref(), options.into(), false)
    }

    pub fn open_peek(path: impl AsRef<Path>, options: impl Into<Vec<ModOption>>) -> Result<Self> {
        Self::open_inner(path.as_ref(), options.into(), true)
    }

    fn open_unzipped(path: PathBuf, options: Vec<ModOption>) -> Result<Self> {
        let meta: Meta =
            uk_util::yaml::from_str(&fs::read_to_string(path.join("meta.yml")).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    anyhow_ext::Error::from(OpenError::MissingMeta)
                } else {
                    e.into()
                }
            })?)?;
        let mut manifest: Manifest =
            uk_util::yaml::from_str(&fs::read_to_string(path.join("manifest.yml"))?)?;
        for option in &options {
            let opt_manifest: Manifest = uk_util::yaml::from_str(
                &fs::read_to_string(path.join(option.manifest_path())).with_context(|| {
                    format!(
                        "Mod missing option manifest file for option {} ({})",
                        option.name,
                        option.manifest_path().display()
                    )
                })?,
            )
            .with_context(|| {
                format!(
                    "Failed to parse option manifest file for option {}",
                    option.name
                )
            })?;
            manifest.content_files.extend(opt_manifest.content_files);
            manifest.aoc_files.extend(opt_manifest.aoc_files);
        }
        Ok(Self {
            path,
            decompressor: init_decompressor(),
            options,
            meta,
            manifest,
            zip: Arc::new(None),
        })
    }

    pub fn from_archive(
        path: PathBuf,
        zip: ParallelZipReader,
        options: Vec<ModOption>,
    ) -> Result<Self> {
        let mut buffer = vec![0; 524288]; // 512kb
        let mut read;
        let mut size;
        let meta: Meta = {
            let meta = zip
                .borrow_files()
                .get(Path::new("meta.yml"))
                .ok_or(OpenError::MissingMeta)?;
            size = meta.size;
            let mut reader = zip.borrow_zip().read(meta)?;
            read = reader.read(&mut buffer)?;
            if read != size {
                bail!("Failed to read meta file from mod {}", path.display());
            }
            uk_util::yaml::from_slice(&buffer[..read])
                .context("Failed to parse meta file from mod")?
        };
        let mut manifest = {
            let manifest = zip
                .borrow_files()
                .get(Path::new("manifest.yml"))
                .context("Mod missing manifest file")?;
            size = manifest.size;
            let mut reader = zip.borrow_zip().read(manifest)?;
            read = reader.read(&mut buffer)?;
            if read != size {
                bail!("Failed to read manifest file from mod")
            }
            uk_util::yaml::from_str::<Manifest>(std::str::from_utf8(&buffer[..read])?)
                .context("Failed to parse manifest file")?
        };
        for opt in &options {
            let opt_manifest = zip
                .borrow_files()
                .get(opt.manifest_path().as_path())
                .with_context(|| {
                    format!(
                        "Mod missing option manifest file for option {} ({})",
                        opt.name,
                        opt.manifest_path().display()
                    )
                })?;
            size = opt_manifest.size;
            let mut reader = zip.borrow_zip().read(opt_manifest)?;
            read = reader.read(&mut buffer)?;
            if read != size {
                bail!(
                    "Failed to read option manifest file from mod for option {}",
                    opt.name
                )
            }
            let opt_manifest =
                uk_util::yaml::from_str::<Manifest>(std::str::from_utf8(&buffer[..read])?)
                    .with_context(|| {
                        format!(
                            "Failed to parse option manifest file for option {}",
                            opt.name
                        )
                    })?;
            manifest.content_files.extend(opt_manifest.content_files);
            manifest.aoc_files.extend(opt_manifest.aoc_files);
        }
        Ok(Self {
            path,
            decompressor: init_decompressor(),
            options,
            meta,
            manifest,
            zip: Arc::new(Some(zip)),
        })
    }

    fn open_zipped(path: PathBuf, options: Vec<ModOption>) -> Result<Self> {
        let zip = ParallelZipReader::open(&path, false)?;
        Self::from_archive(path, zip, options)
    }

    fn open_zipped_peek(path: PathBuf, options: Vec<ModOption>) -> Result<Self> {
        let zip = ParallelZipReader::open(&path, true)?;
        Self::from_archive(path, zip, options)
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn thumbnail(&self) -> Result<Option<Vec<u8>>> {
        read_thumbnail(&self.path)
    }

    /// Returns every base and enabled-option version, plus the AOC fallback.
    /// An empty vector means this mod does not supply the resource.
    pub fn get_versions(&self, name: &Path) -> Result<Vec<Vec<u8>>> {
        let canon = canonicalize(name);
        let mut versions = Vec::with_capacity(1);
        if let Some(data) = self.read_stored(Path::new(canon.as_str()), canon.as_str())? {
            versions.push(data);
        }
        for opt in &self.options {
            let path = Path::new("options").join(&opt.path).join(canon.as_str());
            if let Some(data) = self.read_stored(&path, canon.as_str())? {
                versions.push(data);
            }
        }
        if let Some(data) = self.read_file_data(format!("Aoc/0010/{}", name.to_string_lossy()))? {
            versions.push(data);
        }
        Ok(versions)
    }
}

static RSTB_EXCLUDE_EXTS: &[&str] = &[
    "pack", "bgdata", "txt", "bgsvdata", "yml", "msbt", "bat", "ini", "png", "bfstm", "py", "sh",
];
static RSTB_EXCLUDE_NAMES: &[&str] = &["ActorInfo.product.byml"];

// #[derive(Debug)]
pub struct ModUnpacker {
    dump:     Arc<ResourceReader>,
    manifest: Option<Manifest>,
    mods:     Vec<ModReader>,
    endian:   Endian,
    lang:     Language,
    rstb:     DashMap<String, Option<u32>>,
    hashes:   StockHashTable,
    out_dir:  PathBuf,
}

impl ModUnpacker {
    pub fn new(
        dump: Arc<ResourceReader>,
        endian: Endian,
        lang: Language,
        mods: Vec<ModReader>,
        out_dir: PathBuf,
    ) -> Self {
        Self {
            dump,
            manifest: None,
            mods,
            lang,
            endian,
            rstb: DashMap::new(),
            hashes: StockHashTable::new(match endian {
                Endian::Little => botw_utils::hashes::Platform::Switch,
                Endian::Big => botw_utils::hashes::Platform::WiiU,
            }),
            out_dir,
        }
    }

    pub fn with_manifest(mut self, manifest: Manifest) -> Self {
        self.manifest = Some(manifest);
        self
    }

    pub fn unpack(self) -> Result<DashMap<String, Option<u32>>> {
        if !self.out_dir.exists() {
            fs::create_dir_all(&self.out_dir)?;
        }
        let mut content_files: BTreeSet<&String>;
        let aoc_files: BTreeSet<&String>;
        if let Some(manifest) = self.manifest.as_ref() {
            content_files = manifest.content_files.iter().collect();
            aoc_files = manifest.aoc_files.iter().collect();
        } else {
            content_files = self
                .mods
                .iter()
                .flat_map(|mod_| mod_.manifest.content_files.iter())
                .collect();
            aoc_files = self
                .mods
                .iter()
                .flat_map(|mod_| mod_.manifest.aoc_files.iter())
                .collect();
        }
        let mut modded_langs: IndexSet<Language> = Default::default();
        for lang in self.mods.iter().flat_map(|m| m.manifest.languages()) {
            modded_langs.insert(lang);
            content_files.remove(&lang.bootup_path());
        }
        let (content, aoc) = platform_prefixes(self.endian);
        let total = content_files.len() + aoc_files.len();
        let current = AtomicUsize::new(0);
        std::thread::scope(|s| -> Result<()> {
            let jobs = [
                s.spawn(|| {
                    log::info!("Unpacking base files…");
                    self.unpack_files(
                        content_files,
                        self.out_dir.join(content),
                        total,
                        &current,
                        false,
                    )
                    .map(|_| "base files")
                }),
                s.spawn(|| {
                    log::info!("Unpacking DLC files…");
                    self.unpack_files(aoc_files, self.out_dir.join(aoc), total, &current, true)
                        .map(|_| "DLC files")
                }),
                s.spawn(|| {
                    log::info!("Unpacking game texts…");
                    self.unpack_texts(modded_langs).map(|_| "game texts")
                }),
            ];
            for job in jobs {
                match job.join() {
                    Ok(Err(e)) => bail!(e),
                    Ok(Ok(what)) => log::info!("Finished unpacking {what}"),
                    Err(e) => {
                        bail!(
                            e.downcast::<std::string::String>()
                                .or_else(|e| {
                                    e.downcast::<&'static str>().map(|s| Box::new((*s).into()))
                                })
                                .unwrap_or_else(|_| {
                                    Box::new(
                                        "An unknown error occured, check the log for possible \
                                         details."
                                            .to_string(),
                                    )
                                })
                        )
                    }
                }
            }
            log::trace!("CLEARPROGRESS");
            Ok(())
        })?;
        Ok(self.rstb)
    }

    fn unpack_texts(&self, mut langs: IndexSet<Language>) -> Result<()> {
        if !langs.is_empty() {
            log::info!("Unpacking game texts");
            let Some(MergeableResource::MessagePack(mut base)) = ResourceData::clone(
                self.dump
                    .get_data(self.lang.message_path().as_str())?
                    .deref(),
            )
            .take_mergeable() else {
                bail!("Broken stock language pack for {}", self.lang);
            };
            langs.sort_unstable_by(|l1, l2| {
                (*l2 == self.lang).cmp(&(*l1 == self.lang)).then_with(|| {
                    (l2.short() == self.lang.short()).cmp(&(l1.short() == self.lang.short()))
                })
            });
            for mod_ in &self.mods {
                for lang in &langs {
                    let packs = mod_
                        .get_versions(lang.message_path().as_str().as_ref())
                        .with_context(|| {
                            format!(
                                "Failed to read messages for {lang} from mod {}",
                                mod_.meta.name
                            )
                        })?;
                    if packs.is_empty() {
                        continue;
                    }
                    for pack in packs {
                        let resource = minicbor_ser::from_slice::<ResourceData>(&pack)
                            .with_context(|| {
                                format!(
                                    "Failed to deserialize messages for {lang} from mod {}",
                                    mod_.meta.name
                                )
                            })?;
                        let Some(MergeableResource::MessagePack(version)) =
                            resource.take_mergeable()
                        else {
                            bail!(
                                "Broken mod language pack for {lang} in mod {}",
                                mod_.meta.name
                            );
                        };
                        *base = base.merge(&version);
                    }
                    break;
                }
            }
            let out = self
                .out_dir
                .join(platform_content(self.endian))
                .join(self.lang.bootup_path().as_str());
            out.parent().map(fs::create_dir_all).transpose()?;
            let data = base.into_binary(self.endian);
            self.rstb.insert(
                format!("Message/Msg_{}.product.sarc", self.lang).into(),
                rstb::calc::calc_from_size_and_name(data.len(), "Msg.sarc", self.endian.into()),
            );
            let mut sarc = SarcWriter::new(self.endian.into())
                .with_file(self.lang.message_path(), compress(data));
            fs::write(out, sarc.to_binary())?;
        }
        Ok(())
    }

    fn unpack_files(
        &self,
        files: BTreeSet<&String>,
        dir: PathBuf,
        total_files: usize,
        current_file: &AtomicUsize,
        aoc: bool,
    ) -> Result<()> {
        files.into_par_iter().try_for_each(|file| -> Result<()> {
            let data = self.build_file(file.as_str(), aoc)?;
            let out_file = dir.join(file.as_str());
            out_file.parent().map(fs::create_dir_all).transpose()?;
            let mut writer = std::io::BufWriter::new(fs::File::create(&out_file)?);
            writer.write_all(&compress_if(data.as_ref(), &out_file))?;
            let progress = 1 + current_file.load(Ordering::Relaxed);
            current_file.store(progress, Ordering::Relaxed);
            let percent = (progress as f64 / total_files as f64) * 100.0;
            let fract = percent.fract();
            if fract <= 0.1 || fract >= 0.95 || percent == 100.0 {
                log::trace!(
                    "PROGRESSBuilding {} files: {}%",
                    total_files,
                    percent as usize
                );
            }
            Ok(())
        })
    }

    fn build_file(&self, file: &str, aoc: bool) -> Result<Vec<u8>> {
        let mut versions = std::collections::VecDeque::with_capacity(
            (self.mods.len() as f32 / 2.).ceil() as usize,
        );
        let filepath = match (aoc, file.starts_with("Aoc/0010/")) {
            (true, false) => jstr!("Aoc/0010/{file}"),
            _ => file.to_owned(),
        };
        let canon = canonicalize(&filepath);
        let canon_path = Path::new(canon.as_str());
        let mut rstb_val = None;
        let can_rstb = !RSTB_EXCLUDE_EXTS.contains(
            &canon_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default(),
        ) && !RSTB_EXCLUDE_NAMES.contains(
            &canon_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default(),
        );
        if self.dump.has_vanilla_entry(&filepath) {
            let ref_res = self.dump.get_data(&filepath).with_context(|| {
                format!(
                    "Failed to load vanilla resource {filepath} (canonical path {canon}) from its \
                     mapped dump location"
                )
            })?;
            versions.push_back(ref_res);
        }
        for mod_ in &self.mods {
            let mod_versions = mod_.get_versions(filepath.as_ref()).with_context(|| {
                format!(
                    "Failed to read resource {canon} from mod {} at {}",
                    mod_.meta.name,
                    mod_.path.display()
                )
            })?;
            for data in mod_versions {
                let res = minicbor_ser::from_slice(&data);
                match res {
                    Ok(res) => versions.push_back(Arc::new(res)),
                    Err(e) => {
                        let mod_name = &mod_.meta.name;
                        let msg = format!("{}", e);
                        if msg.contains("unknown variant") {
                            bail!(
                                "Error deserializing resource {canon} from mod {mod_name}. This \
                                 is probably because this mod was built with an old, incompatible \
                                 beta of UKMM."
                            );
                        } else {
                            bail!(
                                "Error deserializing resource {canon} from mod {mod_name}. Error: \
                                 {e}"
                            );
                        }
                    }
                }
            }
        }
        let base_version = versions.pop_front().with_context(|| {
            anyhow_ext::anyhow!(
                "No copy of {} found in game dump or any mod. Sometimes this is a problem with the mod or \
                your game dump. However, it can also be a temporary cache error. If you know your dump and its \
                configuration are sound, try restarting UKMM. If it persists, copy the error details and post \
                as a comment to https://github.com/NiceneNerd/UKMM/issues/120.", filepath
            )
        })?;
        let is_modded = !versions.is_empty() || self.hashes.is_file_new(&canon);
        let data = match base_version.as_ref() {
            ResourceData::Binary(_) => {
                let res = versions.pop_back().unwrap_or(base_version);
                if can_rstb && is_modded {
                    rstb_val = Some(rstb::calc::estimate_from_slice_and_name(
                        res.as_binary().expect("Binary"),
                        &filepath,
                        self.endian.into(),
                    ));
                }
                match Arc::try_unwrap(res) {
                    Ok(res) => res.take_binary().context("No binary resource?")?,
                    Err(res) => {
                        res.as_binary()
                            .map(|b| b.to_vec())
                            .context("No binary resource?")?
                    }
                }
            }
            ResourceData::Mergeable(base_res) => {
                let merged = versions
                    .into_iter()
                    .fold(base_res.clone(), |mut res, version| {
                        if let Some(mergeable) = version.as_mergeable() {
                            res = res.merge(mergeable);
                        }
                        res
                    });
                let data = merged.into_binary(self.endian);
                if can_rstb && (is_modded || self.hashes.is_file_modded(&canon, &data, true)) {
                    rstb_val = Some(rstb::calc::estimate_from_slice_and_name(
                        &data,
                        &canon,
                        self.endian.into(),
                    ));
                    // if canon.ends_with("bphysics") || self.endian == Endian::Little {
                    //     rstb_val = rstb_val.map(|v| v.map(|v| (v as f32 * 1.25) as u32));
                    // }
                }
                data
            }
            ResourceData::Sarc(base_sarc) => {
                let merged = versions
                    .into_iter()
                    .fold(base_sarc.clone(), |mut res, version| {
                        if let Some(sarc) = version.as_sarc() {
                            res = res.merge(sarc);
                        }
                        res
                    });
                let data = self
                    .build_sarc(merged, aoc)
                    .with_context(|| jstr!("Failed to build SARC file {&file}"))?;
                if can_rstb {
                    rstb_val = Some(rstb::calc::calc_from_size_and_name(
                        data.len(),
                        &canon,
                        self.endian.into(),
                    ));
                }
                data
            }
        };
        if let Some(val) = rstb_val {
            self.rstb.insert(canon, val);
        }
        Ok(data)
    }

    fn build_sarc(&self, sarc: SarcMap, aoc: bool) -> Result<Vec<u8>> {
        let mut writer = SarcWriter::new(self.endian.into()).with_min_alignment(sarc.alignment);
        for file in sarc.files.into_iter() {
            let data = self
                .build_file(&file, aoc)
                .with_context(|| jstr!("Failed to build file {&file} for SARC"))?;
            writer.add_file(file.as_str(), compress_if(data.as_ref(), file.as_str()));
        }
        Ok(writer.to_binary())
    }
}

/// Reads thumbnail bytes without parsing mod metadata. Archive thumbnails use uncompressed ZIP
/// entries; directory mods read the thumbnail from disk.
pub fn read_thumbnail(path: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
    let path = path.as_ref();
    let zip = path
        .is_file()
        .then(|| ParallelZipReader::open(path, true))
        .transpose()?;
    for ext in ["jpg", "jpeg", "png", "svg"] {
        let name = format!("thumb.{ext}");
        if let Some(zip) = &zip {
            if let Ok(data) = zip.get_file(&name) {
                return Ok(Some(data));
            }
        } else {
            let file = path.join(&name);
            if file.is_file() {
                return Ok(Some(fs::read(file)?));
            }
        }
    }
    Ok(None)
}

/// Extract a zipped mod, decompressing the binary files, but otherwise
/// leaving the format intact.
pub fn unzip_mod(mod_path: &Path, out_path: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(fs::File::open(mod_path)?))
        .context("Failed to open mod ZIP")?;
    zip.extract(out_path)?;
    let decompressor = init_decompressor();
    WalkDir::new(out_path)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|f| {
            f.file_type.is_file() && {
                f.file_name()
                    .to_str()
                    .map(|n| !n.ends_with(".yml") && !n.starts_with("thumb"))
                    .unwrap_or(true)
            }
        })
        .par_bridge()
        .try_for_each(|f| -> Result<()> {
            let f = f.path();
            let data =
                fs::read(&f).with_context(|| format!("Failed to read file at {}", f.display()))?;
            let size = zstd::bulk::Decompressor::upper_bound(&data).unwrap_or(data.len() * 1024);
            let data = decompressor
                .lock()
                .decompress(&data, size)
                .or_else(|error| zstd::decode_all(data.as_slice()).context(error))
                .with_context(|| format!("Failed to decompress file at {}", f.display()))?;
            fs::write(&f, data)
                .with_context(|| format!("Failed to write unpacked file at {}", f.display()))?;
            Ok(())
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {

    use super::*;

    fn write_archive(path: &Path, manifest: Manifest, entries: &[(&str, Vec<u8>)]) {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        zip.start_file("meta.yml", options).unwrap();
        let mut meta = Meta::blank(crate::ModPlatform::Specific(Endian::Big));
        meta.name = "Test Mod".into();
        std::io::Write::write_all(
            &mut zip,
            uk_util::yaml::to_string(&meta).unwrap().as_bytes(),
        )
        .unwrap();
        zip.start_file("manifest.yml", options).unwrap();
        std::io::Write::write_all(
            &mut zip,
            uk_util::yaml::to_string(&manifest).unwrap().as_bytes(),
        )
        .unwrap();
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            std::io::Write::write_all(&mut zip, data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn encode_resource(resource: &ResourceData) -> Vec<u8> {
        let data = minicbor_ser::to_vec(resource).unwrap();
        zstd::bulk::compress(&data, 0).unwrap()
    }

    #[test]
    fn archive_manifest_paths_and_svg_thumbnail_are_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mod.zip");
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let meta = Meta::blank(crate::ModPlatform::Universal);
        zip.start_file("meta.yml", options).unwrap();
        std::io::Write::write_all(
            &mut zip,
            uk_util::yaml::to_string(&meta).unwrap().as_bytes(),
        )
        .unwrap();
        let manifest = Manifest {
            content_files: ["Actor/Info/Test.product.byml".into()]
                .into_iter()
                .collect(),
            aoc_files:     ["Map/MainField/A-1/A-1_Dynamic.smubin".into()]
                .into_iter()
                .collect(),
        };
        zip.start_file("manifest.yml", options).unwrap();
        std::io::Write::write_all(
            &mut zip,
            uk_util::yaml::to_string(&manifest).unwrap().as_bytes(),
        )
        .unwrap();
        let thumbnail = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        zip.start_file("thumb.svg", options).unwrap();
        std::io::Write::write_all(&mut zip, thumbnail).unwrap();
        zip.finish().unwrap();

        let reader = ModReader::open(&path, vec![]).unwrap();
        assert!(reader.file_exists(Path::new("Actor/Info/Test.product.byml")));
        assert!(reader.file_exists(Path::new("Map/MainField/A-1/A-1_Dynamic.smubin")));
        assert!(!reader.file_exists(Path::new("Actor/Info/Missing.product.byml")));
        assert_eq!(
            read_thumbnail(&path).unwrap().as_deref(),
            Some(thumbnail.as_slice())
        );
    }

    #[test]
    fn nested_sarc_resources_are_found_in_the_mod() {
        let directory = tempfile::tempdir().unwrap();
        let mod_path = directory.path().join("mod.zip");
        let pack = "Actor/Pack/Item_Test_999.sbactorpack";
        let inner = "Actor/AIProgram/Item_Test_999.baiprog";
        let manifest = Manifest {
            content_files: [pack.into()].into_iter().collect(),
            aoc_files:     Default::default(),
        };
        write_archive(&mod_path, manifest, &[
            (
                "Actor/Pack/Item_Test_999.bactorpack",
                encode_resource(&ResourceData::Sarc(SarcMap {
                    alignment: 0x1000,
                    files:     [String::from(inner)].into_iter().collect(),
                })),
            ),
            (
                inner,
                encode_resource(&ResourceData::Binary(b"nested resource".to_vec())),
            ),
        ]);

        // `from_unpacked_dirs` requires this marker file.
        let content = directory.path().join("content");
        let test_file = content.join("Map/MainField/A-1/A-1.00_Clustering.sblwp");
        std::fs::create_dir_all(test_file.parent().unwrap()).unwrap();
        std::fs::write(&test_file, b"").unwrap();
        let dump = ResourceReader::from_unpacked_dirs(
            Some(&content),
            None::<&Path>,
            None::<&Path>,
            Endian::Big,
        )
        .unwrap();
        assert!(!dump.has_vanilla_entry(pack));
        assert!(!dump.has_vanilla_entry(inner));
        let out_dir = directory.path().join("out");
        ModUnpacker::new(
            Arc::new(dump),
            Endian::Big,
            Language::USen,
            vec![ModReader::open(&mod_path, vec![]).unwrap()],
            out_dir.clone(),
        )
        .unpack()
        .unwrap();

        let data = std::fs::read(out_dir.join("content").join(pack)).unwrap();
        let sarc = roead::sarc::Sarc::new(data).unwrap();
        let data = sarc.get_data(inner).unwrap();
        assert_eq!(
            roead::yaz0::decompress_if(data).as_ref(),
            b"nested resource"
        );
    }

    #[test]
    fn a_broken_mapped_stock_resource_fails_even_with_a_mod_copy() {
        let directory = tempfile::tempdir().unwrap();
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big).build();
        let mod_path = directory.path().join("mod.zip");
        let file = "Model/Weapon_Sword_050.sbfres";
        let canon = "Model/Weapon_Sword_050.bfres";
        write_archive(
            &mod_path,
            Manifest {
                content_files: [file.into()].into_iter().collect(),
                aoc_files:     Default::default(),
            },
            &[(
                canon,
                encode_resource(&ResourceData::Binary(b"mod replacement".to_vec())),
            )],
        );
        let dump_reader = dump.reader();
        assert!(dump_reader.has_vanilla_entry(canon));

        let error = ModUnpacker::new(
            dump_reader,
            Endian::Big,
            Language::USen,
            vec![ModReader::open(&mod_path, vec![]).unwrap()],
            directory.path().join("out"),
        )
        .unpack()
        .expect_err("a mod copy must not hide a broken mapped stock resource");
        let message = format!("{error:?}");
        assert!(message.contains("mapped dump location"), "{message}");
        assert!(message.contains(canon), "{message}");
    }

    #[test]
    fn a_corrupt_mod_resource_is_not_treated_as_absent() {
        let directory = tempfile::tempdir().unwrap();
        let file = "Model/Weapon_Sword_050.sbfres";
        let canon = "Model/Weapon_Sword_050.bfres";
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big)
            .with_update_file(file, b"stock".as_slice())
            .build();
        let mod_path = directory.path().join("mod.zip");
        write_archive(
            &mod_path,
            Manifest {
                content_files: [file.into()].into_iter().collect(),
                aoc_files:     Default::default(),
            },
            &[(canon, b"not zstandard data".to_vec())],
        );

        let error = ModUnpacker::new(
            dump.reader(),
            Endian::Big,
            Language::USen,
            vec![ModReader::open(&mod_path, vec![]).unwrap()],
            directory.path().join("out"),
        )
        .unpack()
        .expect_err("a corrupt mod resource must fail instead of silently using stock data");
        let message = format!("{error:?}");
        assert!(
            message.contains("Failed to decompress resource"),
            "{message}"
        );
        assert!(message.contains(canon), "{message}");
        assert!(message.contains("Test Mod"), "{message}");
    }

    #[test]
    fn read_mod() {
        let directory = tempfile::tempdir().unwrap();
        let path = uk_testkit::mod_zip_named(directory.path(), "mod.zip", "Test Mod");
        let reader = ModReader::open(path, vec![]).unwrap();
        assert_eq!(reader.meta.name, "Test Mod");
        assert!(reader.manifest.content_files.is_empty());
    }

    #[test]
    fn later_mods_take_precedence() {
        let directory = tempfile::tempdir().unwrap();
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big).build();
        let pack = |name: &str, data: &'static [u8]| {
            uk_testkit::ModBuilder::new(directory.path().join(name), name, Endian::Big)
                .with_file("content/Model/Test.bfres", data)
                .pack(directory.path().join(format!("{name}.zip")), &dump)
        };
        let a = ModReader::open(pack("a", b"from A"), vec![]).unwrap();
        let b = ModReader::open(pack("b", b"from B"), vec![]).unwrap();

        for (mods, expected, out_name) in [
            (vec![a.clone(), b.clone()], b"from B".as_slice(), "ab"),
            (vec![b, a], b"from A".as_slice(), "ba"),
        ] {
            let out = directory.path().join(out_name);
            ModUnpacker::new(
                dump.reader(),
                Endian::Big,
                Language::USen,
                mods,
                out.clone(),
            )
            .unpack()
            .unwrap();
            assert_eq!(
                std::fs::read(out.join("content/Model/Test.bfres")).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn dlc_and_message_resources_roundtrip() {
        const STOCK_MESSAGES: &[u8] =
            include_bytes!("../../uk-content/test/Message/Msg_USen.product.ssarc");

        let stock_data = roead::yaz0::decompress_if(STOCK_MESSAGES);
        let stock = roead::sarc::Sarc::new(stock_data.as_ref()).unwrap();
        let text = uk_content::message::Msyt::from_msbt_bytes(
            stock.get_data("ActorType/Bullet.msbt").unwrap(),
        )
        .unwrap();
        let mut modified = text.clone();
        let entry = modified.entries.values().next().unwrap().clone();
        modified.entries.insert("UkmmTestEntry".into(), entry);
        let base_messages = uk_content::message::MessagePack(
            [("ActorType/Bullet".into(), text)].into_iter().collect(),
        )
        .into_binary(Endian::Big);
        let mod_messages = uk_content::message::MessagePack(
            [("ActorType/Bullet".into(), modified)]
                .into_iter()
                .collect(),
        )
        .into_binary(Endian::Big);
        let base_pack = uk_content::message::MessagePack::from_binary(&base_messages).unwrap();
        let mod_pack = uk_content::message::MessagePack::from_binary(&mod_messages).unwrap();
        let diff = Mergeable::diff(&base_pack, &mod_pack);
        let merged = Mergeable::merge(&base_pack, &diff);
        assert_eq!(merged, mod_pack);

        fn bootup(messages: &[u8]) -> Vec<u8> {
            SarcWriter::new(roead::Endian::Big)
                .with_file(
                    "Message/Msg_USen.product.ssarc",
                    roead::yaz0::compress(messages),
                )
                .to_binary()
        }

        fn message_pack(data: &[u8]) -> uk_content::message::MessagePack {
            let data = roead::yaz0::decompress_if(data);
            let outer = roead::sarc::Sarc::new(data.as_ref()).unwrap();
            let inner = roead::yaz0::decompress_if(
                outer.get_data("Message/Msg_USen.product.ssarc").unwrap(),
            );
            uk_content::message::MessagePack::from_binary(inner).unwrap()
        }

        let directory = tempfile::tempdir().unwrap();
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big)
            .with_base_file("Pack/Bootup_USen.pack", bootup(&base_messages))
            .with_update_file("Pack/Bootup_USen.pack", bootup(&base_messages))
            .build();
        let mod_path = uk_testkit::ModBuilder::new(
            directory.path().join("source"),
            "DLC and Text Mod",
            Endian::Big,
        )
        .with_file("content/Pack/Bootup_USen.pack", bootup(&mod_messages))
        .with_file("aoc/0010/Model/Dlc.bfres", b"DLC model".as_slice())
        .pack(directory.path().join("mod.zip"), &dump);
        let reader = ModReader::open(mod_path, vec![]).unwrap();
        let out = directory.path().join("out");
        ModUnpacker::new(
            dump.reader(),
            Endian::Big,
            Language::USen,
            vec![reader],
            out.clone(),
        )
        .unpack()
        .unwrap();

        let messages = std::fs::read(out.join("content/Pack/Bootup_USen.pack")).unwrap();
        let expected = uk_content::message::MessagePack::from_binary(roead::yaz0::decompress_if(
            &mod_messages,
        ))
        .unwrap();
        assert_eq!(message_pack(&messages), expected);
        assert_eq!(
            std::fs::read(out.join("aoc/0010/Model/Dlc.bfres")).unwrap(),
            b"DLC model"
        );
    }

    #[test]
    fn unzip_mod() {
        let directory = tempfile::tempdir().unwrap();
        let dump = uk_testkit::DumpBuilder::new(directory.path().join("dump"), Endian::Big).build();
        let mod_path =
            uk_testkit::ModBuilder::new(directory.path().join("source"), "Test Mod", Endian::Big)
                .with_file("content/Model/Test.bfres", b"model data".as_slice())
                .pack(directory.path().join("mod.zip"), &dump);
        let out = directory.path().join("unzipped");
        super::unzip_mod(&mod_path, &out).unwrap();

        let data = std::fs::read(out.join("Model/Test.bfres")).unwrap();
        let resource = minicbor_ser::from_slice::<ResourceData>(&data).unwrap();
        assert_eq!(resource.as_binary(), Some(b"model data".as_slice()));
    }
}
