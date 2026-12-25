use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::anyhow;
use anyhow_ext::{Context, Result};
use dashmap::{DashMap, DashSet};
use fs_err as fs;
use rayon::prelude::*;
use roead::{
    aamp::{ParameterIO, ParameterList, ParameterListing},
    sarc::{File, Sarc, SarcWriter},
    yaz0::{compress_if, decompress_if},
};
use rustc_hash::FxHashMap;
use uk_content::{constants::Language, resource::ResourceData};
use uk_mod::pack::ModPacker;
use uk_reader::ResourceReader;
use uk_util::PathExt;

use crate::{settings::Platform, util::extract_7z};
mod actorinfo;
mod areadata;
mod aslist;
mod deepmerge;
mod drops;
mod dstatic;
mod effects;
mod events;
mod gamedata;
mod mainstatic;
mod maps;
mod old;
mod quests;
mod residents;
mod savedata;
mod shops;
mod texts;

type AampDiffMap = FxHashMap<String, AampDiffEntry>;

pub enum AampDiffEntry {
    Sarc(AampDiffMap),
    Aamp(ParameterList),
}

impl AampDiffEntry {
    pub fn as_mut_sarc(&mut self) -> &mut AampDiffMap {
        if let AampDiffEntry::Sarc(map) = self {
            map
        } else {
            panic!("Not a SARC entry")
        }
    }
}

pub fn parse_aamp_diff(header_name: &str, pio: &ParameterIO) -> Result<AampDiffMap> {
    pio.object(header_name)
        .context("Deepmerge log missing file table")?
        .0
        .values()
        .filter_map(|s| s.as_str().ok())
        .try_fold(
            FxHashMap::default(),
            |mut acc, file| -> Result<FxHashMap<String, AampDiffEntry>> {
                let parts = file.split("//").collect::<Vec<_>>();
                if parts.is_empty() {
                    anyhow_ext::bail!("Why are there no diff path parts?");
                }
                let root_path = parts[0];
                let plist = pio
                    .list(file)
                    .cloned()
                    .context("Missing entry in deepmerge log")?;
                if parts.len() == 1 {
                    acc.insert(root_path.to_string(), AampDiffEntry::Aamp(plist));
                    return Ok(acc);
                }
                let root = acc
                    .entry(root_path.to_string())
                    .or_insert_with(|| AampDiffEntry::Sarc(Default::default()))
                    .as_mut_sarc();
                // BCML logs paths as deep as the SARC nesting goes; walk every
                // middle segment so a path nested N levels deep lands in its
                // real parent instead of a bogus top-level entry.
                let parent = parts[1..parts.len() - 1].iter().fold(root, |map, part| {
                    map.entry(part.to_string())
                        .or_insert_with(|| AampDiffEntry::Sarc(Default::default()))
                        .as_mut_sarc()
                });
                parent.insert(
                    parts[parts.len() - 1].to_string(),
                    AampDiffEntry::Aamp(plist),
                );
                Ok(acc)
            },
        )
}

#[derive(Debug)]
struct BnpConverter {
    dump: Arc<ResourceReader>,
    game_lang: Language,
    platform: Platform,
    path: PathBuf,
    current_root: PathBuf,
    content: &'static str,
    aoc: &'static str,
    packs: Arc<DashSet<PathBuf>>,
    parent_packs: DashSet<PathBuf>,
    opt_master_cache: Arc<DashMap<PathBuf, Vec<u8>>>,
    root_maps: Arc<DashMap<String, Vec<u8>>>,
    opt_maps: Arc<DashMap<String, Vec<u8>>>,
}

impl BnpConverter {
    #[inline(always)]
    fn trim_prefixes<'f>(&self, file: &'f str) -> &'f str {
        file.trim_start_matches(self.content)
            //.trim_start_matches(self.aoc)
            .trim_start_matches('/')
            .trim_start_matches('\\')
    }

    #[inline]
    fn get_master_data(&self, path: impl AsRef<Path>) -> Result<Arc<ResourceData>> {
        if self.current_root == self.path {
            Ok(self.dump.get_data(path)?)
        } else {
            let root_path = self.path.join(self.content).join(path.as_ref());
            if root_path.exists() {
                let data = self
                    .opt_master_cache
                    .entry(path.as_ref().to_path_buf())
                    .or_try_insert_with(|| -> Result<Vec<u8>> { Ok(fs::read(root_path)?) })?;
                Ok(Arc::new(ResourceData::from_binary(
                    path.as_ref(),
                    data.as_slice(),
                )?))
            } else {
                Ok(self.dump.get_data(path)?)
            }
        }
    }

    fn get_master_bytes(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        if self.current_root == self.path {
            Ok(self.dump.get_bytes_uncached(path)?)
        } else {
            let root_path = self.path.join(self.content).join(path.as_ref());
            if root_path.exists() {
                let data = self
                    .opt_master_cache
                    .entry(path.as_ref().to_path_buf())
                    .or_try_insert_with(|| -> Result<Vec<u8>> { Ok(fs::read(root_path)?) })?;
                Ok(data.to_vec())
            } else {
                Ok(self.dump.get_bytes_uncached(path)?)
            }
        }
    }

    fn get_master_aoc_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let path: PathBuf = format!("Aoc/0010/{path}").into();
        if self.current_root == self.path {
            Ok(self.dump.get_aoc_bytes_uncached(path)?)
        } else {
            let root_path = self.path.join(self.aoc).join(&path);
            if root_path.exists() {
                let data = self
                    .opt_master_cache
                    .entry(path)
                    .or_try_insert_with(|| -> Result<Vec<u8>> { Ok(fs::read(root_path)?) })?;
                Ok(data.to_vec())
            } else {
                Ok(self.dump.get_aoc_bytes_uncached(path)?)
            }
        }
    }

    /// Like `get_master_bytes`, but `Ok(None)` means the file is genuinely
    /// absent everywhere (a mod-added loose file, whose BNP log reference was
    /// BCML's *merged* install state, which a standalone conversion does not
    /// have). Only a file outside the vanilla file map counts as absence; a
    /// mapped but unreadable file is a broken dump and stays an error.
    fn get_master_bytes_optional(&self, path: impl AsRef<Path>) -> Result<Option<Vec<u8>>> {
        let not_vanilla = !self.dump.has_vanilla_entry(path.as_ref());
        match self.get_master_bytes(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if not_vanilla && is_file_not_found(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    // This is only ever used to get from base game
    // If it ever needs to be used for DLC, adjust get_bytes_from_sarc args
    fn get_from_master_sarc(&self, path: &str) -> Result<Vec<u8>> {
        if self.current_root == self.path {
            Ok(self.dump.get_bytes_from_sarc(path, false)?)
        } else {
            let parts = path.split("//").collect::<Vec<_>>();
            let root_path = self.path.join(self.content).join(parts[0]);
            if root_path.exists() {
                let root_sarc = self
                    .opt_master_cache
                    .entry(parts[0].into())
                    .or_try_insert_with(|| -> Result<Vec<u8>> { Ok(fs::read(root_path)?) })?;
                let root_sarc = Sarc::new(root_sarc.as_slice())?;
                let nested_parent = if parts.len() == 3 {
                    let nested_data = self
                        .opt_master_cache
                        .entry(parts[1].into())
                        .or_try_insert_with(|| -> Result<Vec<u8>> {
                            root_sarc
                                .get(parts[1])
                                .ok_or_else(|| anyhow!("Sarc missing {}", parts[1]))
                                .map(|f| f.data().to_vec())
                        })?;
                    Some(Sarc::new(nested_data.to_vec())?)
                } else {
                    None
                };

                let parent = nested_parent.as_ref().unwrap_or(&root_sarc);
                Ok(decompress_if(
                    parent
                        .get_data(parts.last().expect("There is more than one part here"))
                        .with_context(|| format!("Could not get nested file at {path}"))?,
                )
                .into())
            } else {
                Ok(self.dump.get_bytes_from_sarc(path, false)?)
            }
        }
    }

    fn open_or_create_sarc(&self, dest_path: &Path, root_path: &str) -> Result<SarcWriter> {
        #[inline(always)]
        fn is_stripped_sarc(file: &File) -> bool {
            static BCML_SARC_EXTS: &[&str] = &[
                "sarc",
                "pack",
                "bactorpack",
                "bmodelsh",
                "stats",
                "ssarc",
                "sbactorpack",
                "sbmodelsh",
                "sstats",
                "sblarc",
                "blarc",
            ];
            file.is_sarc()
                && file
                    .name
                    .map(|n| {
                        let name = Path::new(n);
                        name.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| BCML_SARC_EXTS.contains(&e))
                            .unwrap_or(false)
                    })
                    .unwrap_or(false)
        }

        fn inflate_sarc(writer: &mut SarcWriter, stripped: &Sarc, base: Sarc) {
            writer.files.extend(base.files().filter_map(|file| {
                file.name().and_then(|name| {
                    match (stripped.get(name), is_stripped_sarc(&file)) {
                        // If it's not in the stripped SARC, add it from the base game
                        (None, _) => Some((name.into(), file.data.to_vec())),
                        // If it is in the stripped SARC, but it's not a nested SARC, skip it
                        (Some(_), false) => None,
                        // If it is in the stripped SARC, and it's a nested SARC, fill it up
                        (Some(stripped_file), true) => {
                            let stripped_nested = Sarc::new(stripped_file.data).ok()?;
                            let base_nested = Sarc::new(file.data).ok()?;
                            let mut nested_merged = SarcWriter::from_sarc(&base_nested);
                            if name.ends_with("arc") {
                                nested_merged.set_legacy_mode(true);
                            }
                            nested_merged
                                .files
                                .extend(stripped_nested.files().filter_map(|file| {
                                    file.name().map(|name| (name.into(), file.data.to_vec()))
                                }));
                            Some((
                                name.into(),
                                compress_if(&nested_merged.to_binary(), name).to_vec(),
                            ))
                        }
                    }
                })
            }))
        }

        let base_sarc = self.dump.get_bytes_uncached(root_path);
        if !dest_path.exists() {
            dest_path.parent().map(fs::create_dir_all).transpose()?;
            match base_sarc {
                Ok(base_sarc) => {
                    fs::write(dest_path, &base_sarc)?;
                    Ok(SarcWriter::from_sarc(&Sarc::new(&base_sarc).with_context(
                        || format!("Failed to parse SARC {root_path} from dump"),
                    )?))
                }
                // A log can target a SARC the BNP does not ship; BCML creates
                // the pack on inject, so start an empty one here. Only a
                // mod-added pack counts as absence — a vanilla pack that
                // cannot be read is a broken dump.
                Err(uk_reader::ROMError::FileNotFound(..))
                    if !self.dump.has_vanilla_entry(root_path) =>
                {
                    log::debug!("No base game SARC at {root_path}; creating an empty pack");
                    Ok(SarcWriter::new(self.platform.into()))
                }
                Err(err) => {
                    Err(anyhow_ext::Error::from(err))
                        .with_context(|| format!("Failed to get base game SARC at {root_path}"))
                }
            }
        } else {
            self.packs.remove(dest_path);
            match Sarc::new(fs::read(dest_path)?)
                .with_context(|| format!("Failed to parse SARC in mod at {root_path}"))
            {
                Ok(stripped) => {
                    let mut sarc = SarcWriter::from_sarc(&stripped);
                    if let Some(parent_sarc) = self
                        .parent_packs
                        .get(&self.path.join(self.content).join(root_path))
                        .or_else(|| {
                            self.parent_packs
                                .get(&self.path.join(self.aoc).join(root_path))
                        })
                        .and_then(|path| fs::read(&*path).ok())
                        .and_then(|bytes| Sarc::new(decompress_if(&bytes).to_vec()).ok())
                    {
                        inflate_sarc(&mut sarc, &stripped, parent_sarc);
                    }
                    match base_sarc
                        .and_then(|data| Ok(Sarc::new(data).map_err(anyhow_ext::Error::from)?))
                    {
                        Ok(base_sarc) => inflate_sarc(&mut sarc, &stripped, base_sarc),
                        Err(uk_reader::ROMError::FileNotFound(..))
                            if !self.dump.has_vanilla_entry(root_path) =>
                        {
                            log::debug!(
                                "No base game SARC at {root_path}; leaving the mod pack uninflated"
                            );
                        }
                        Err(err) => {
                            return Err(anyhow_ext::Error::from(err)).with_context(|| {
                                format!(
                                    "Failed to read base game SARC at {root_path} for inflation"
                                )
                            });
                        }
                    }
                    Ok(sarc)
                }
                Err(e) => {
                    static BCML_SPECIAL: &[&str] = &[
                        "gamedata",
                        "savedataformat",
                        "tera_resource.Nin_NX_NVN",
                        "Dungeon",
                        "Bootup_",
                        "AocMainField",
                    ];
                    if dest_path
                        .file_name()
                        .and_then(std::ffi::OsStr::to_str)
                        .map(|n| BCML_SPECIAL.iter().any(|s| n.starts_with(s)))
                        .unwrap_or(false)
                    {
                        let base_sarc = base_sarc?;
                        dest_path.parent().map(fs::create_dir_all).transpose()?;
                        fs::write(dest_path, &base_sarc)?;
                        Ok(SarcWriter::from_sarc(&Sarc::new(&base_sarc).with_context(
                            || format!("Failed to parse SARC {root_path} from dump"),
                        )?))
                    } else {
                        Err(e)
                    }
                }
            }
        }
    }

    fn inject_into_sarc(&self, nest_path: &str, data: Vec<u8>, dlc: bool) -> Result<()> {
        let parts = nest_path.split("//").collect::<Vec<_>>();
        if parts.len() < 2 {
            anyhow_ext::bail!("Bad nested path: {}", nest_path);
        }
        let base_path = self
            .current_root
            .join(if dlc { self.aoc } else { self.content })
            .join(parts[0]);
        let mut sarc = self.open_or_create_sarc(&base_path, parts[0])?;
        let mut nested = None;
        if parts.len() == 3 {
            let nested_path = parts[1];
            nested = Some(SarcWriter::from_sarc(&Sarc::new(
                sarc.get_file(nested_path).context("Missing nested SARC")?,
            )?));
        }
        let parent = nested.as_mut().unwrap_or(&mut sarc);
        let dest_path = *parts.iter().last().expect("This exists");
        let data = compress_if(&data, dest_path);
        parent.files.insert(dest_path.into(), data.to_vec());
        if let Some(mut nested) = nested {
            let nested_path = parts[1];
            sarc.add_file(nested_path, compress_if(&nested.to_binary(), nested_path));
        }
        base_path.parent().map(fs::create_dir_all).transpose()?;
        fs::write(&base_path, compress_if(&sarc.to_binary(), &base_path))?;
        Ok(())
    }

    fn convert_root(&self) -> Result<()> {
        let is_root = self
            .current_root
            .parent()
            .and_then(|p| p.file_stem())
            .and_then(|n| n.to_str())
            .map(|n| n != "options")
            .unwrap_or(false);
        let packs_path = self.current_root.join("logs/packs.json");
        if packs_path.exists() {
            let log: FxHashMap<String, String> = serde_json::from_str(
                &fs::read_to_string(packs_path).context("Failed to read packs.json")?,
            )
            .context("Failed to parse packs.json")?;
            for pack in log
                .iter()
                .filter(|&(k, _)| !(k.starts_with("Pack/Bootup_") && k.len() == 21))
                .map(|(_, v)| self.current_root.join(v.replace("\\", "/")))
            {
                if is_root {
                    self.parent_packs.insert(pack.clone());
                }
                self.packs.insert(pack);
            }
        };

        // BCML could not delete SARC members, so inflate every SARC, even when
        // `logs/packs.json` omits it.
        for sarc in find_sarcs(&self.current_root, self.content, self.aoc) {
            log::debug!("Found SARC to inflate: {}", sarc.display());
            if is_root {
                self.parent_packs.insert(sarc.clone());
            }
            self.packs.insert(sarc);
        }

        self.handle_actorinfo()
            .context("Failed to process actor info log")?;
        self.handle_aslist()
            .context("Failed to process AS list log")?;
        self.handle_areadata()
            .context("Failed to process areadata log")?;
        self.handle_deepmerge()
            .context("Failed to process deepmerge log")?;
        self.handle_drops().context("Failed to process drops log")?;
        self.handle_dungeon_static()
            .context("Failed to process dungeon static log")?;
        self.handle_events()
            .context("Failed to process eventinfo log")?;
        self.handle_gamedata()
            .context("Failed to process gamedata log")?;
        self.handle_mainfield_static()
            .context("Failed to process mainfield static log")?;
        self.handle_maps().context("Failed to process maps log")?;
        self.handle_quests()
            .context("Failed to process quests log")?;
        self.handle_residents()
            .context("Failed to process residents log")?;
        self.handle_savedata()
            .context("Failed to process savedata log")?;
        self.handle_shops().context("Failed to process shops log")?;
        self.handle_effects()
            .context("Failed to process status effect log")?;
        self.handle_texts().context("Failed to process texts log")?;

        let packs = DashSet::clone(&self.packs);
        self.packs.clear();

        packs
            .into_par_iter()
            .filter(|file| {
                !(file
                    .file_name()
                    .and_then(|n| n.to_str().map(|n| n == "AocMainField.pack"))
                    .unwrap_or(false)
                    && file.metadata().map(|m| m.len()).unwrap_or_default() == 0)
            })
            .try_for_each(|file| -> Result<()> {
                let mut sarc = self.open_or_create_sarc(
                    &file,
                    self.trim_prefixes(
                        file.strip_prefix(&self.current_root)
                            .expect("Impossible")
                            .to_str()
                            .unwrap_or_default(),
                    ),
                )?;
                let data = sarc.to_binary();
                let data = compress_if(&data, &file);
                fs::write(file, data)?;
                Ok(())
            })?;
        Ok(())
    }

    fn convert(mut self) -> Result<PathBuf> {
        let root = self.current_root.clone();
        self.set_up_temp_map_state()
            .context("Failed to set up temp map state for root")?;
        self.convert_root()?;

        let opt_dir = root.join("options");
        if opt_dir.exists() {
            for option in fs::read_dir(opt_dir)?.filter_map(|r| {
                r.ok().and_then(|r| {
                    let path = r.path();
                    path.is_dir().then_some(path)
                })
            }) {
                log::info!(
                    "Processing BNP logs for option {}",
                    option
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                );
                self.current_root = option;
                self.set_up_temp_map_state().with_context(|| {
                    format!(
                        "Failed to set up temp map state for {}",
                        self.current_root.display()
                    )
                })?;
                self.convert_root()?;
                self.clear_temp_map_state().with_context(|| {
                    format!(
                        "Failed to clear temp map state for {}",
                        self.current_root.display()
                    )
                })?;
            }
        }
        self.current_root = root;
        self.clear_temp_map_state()
            .context("Failed to clear temp map state for root")?;
        Ok(self.current_root)
    }
}

fn is_file_not_found(e: &anyhow_ext::Error) -> bool {
    e.downcast_ref::<uk_reader::ROMError>()
        .is_some_and(|r| matches!(r, uk_reader::ROMError::FileNotFound(..)))
}

fn find_sarcs(root: &Path, content: &str, aoc: &str) -> Vec<PathBuf> {
    [content, aoc]
        .into_iter()
        .flat_map(|prefix| {
            jwalk::WalkDir::new(root.join(prefix))
                .into_iter()
                .filter_map(|entry| entry.ok())
        })
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| is_sarc_file(&entry.path()))
        .map(|entry| entry.path())
        .collect()
}

fn is_sarc_file(path: &Path) -> bool {
    // The Yaz0 header is 16 bytes, followed by the first chunk's flag byte.
    const YAZ0_LEN: usize = 0x11;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; YAZ0_LEN + 4];
    let Ok(read) = std::io::Read::read(&mut file, &mut magic) else {
        return false;
    };
    let magic = &magic[..read];
    magic.starts_with(b"SARC") || magic.get(YAZ0_LEN..YAZ0_LEN + 4) == Some(b"SARC")
}

pub fn unpack_bnp(core: &crate::core::Manager, path: &Path) -> Result<PathBuf> {
    let tempdir = crate::util::get_temp_folder();
    if path.is_dir() {
        crate::util::copy_dir(path, tempdir.as_path())
            .context("Failed to copy files to temp folder")?;
    } else {
        log::info!("Extracting BNP…");
        extract_7z(path, &tempdir).context("Failed to extract BNP")?;
    }
    if tempdir.join("rules.txt").exists() && !tempdir.join("info.json").exists() {
        old::Bnp2xConverter::new(&tempdir)
            .convert()
            .context("Failed to upgrade 2.x BNP")?;
    }
    let (content, aoc) = uk_content::platform_prefixes(core.settings().current_mode.into());
    log::info!("Processing BNP logs…");
    let converter = BnpConverter {
        platform: core.settings().current_mode,
        game_lang: core
            .settings()
            .platform_config()
            .context("No config for current platform. Have you configured your settings?")?
            .language,
        dump: core
            .settings()
            .dump()
            .context("No dump for current mode. Have you configured your settings?")?,
        content,
        aoc,
        packs: Default::default(),
        parent_packs: Default::default(),
        current_root: tempdir.clone(),
        path: tempdir.clone(),
        opt_master_cache: Default::default(),
        root_maps: Default::default(),
        opt_maps: Default::default(),
    };
    let path = converter.convert()?;
    log::info!("BNP unpacked");
    Ok(path)
}

pub fn convert_bnp(core: &crate::core::Manager, path: &Path) -> Result<PathBuf> {
    let tempdir = unpack_bnp(core, path).with_context(|| {
        format!(
            "Failed to unpack {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
        )
    })?;
    let tempfile = std::env::temp_dir();
    let meta = if let Some(info_path) = tempdir.join("info.json").exists_then() {
        ModPacker::parse_info(info_path)?
    } else {
        ModPacker::parse_rules(tempdir.join("rules.txt")).context("Failed to parse BNP metadata")?
    };
    let name = meta.name.clone();
    crate::util::fetch_remote_meta_image(&tempdir);
    let new_mod = ModPacker::new(tempdir, tempfile.as_path(), Some(meta), vec![
        core.settings()
            .dump()
            .context("No dump for current platform")?,
    ])
    .with_context(|| format!("Failed to package converted BNP for mod {}", name))?;
    new_mod.pack()
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use roead::{
        Endian as RoeadEndian,
        aamp::{Parameter, ParameterIO, ParameterList, ParameterListing, ParameterObject},
        byml::{Byml, map},
        sarc::SarcWriter,
        yaz0::compress,
    };
    use uk_content::{
        constants::Language,
        data::savedata::{Flag, SaveData, SaveDataHeader},
        prelude::{Endian, Resource as _},
        resource::{GameDataPack, SaveDataPack},
    };
    use uk_reader::ResourceReader;
    use uk_testkit::DumpBuilder;

    use super::{
        AampDiffEntry, AampDiffMap, BnpConverter, find_sarcs, is_sarc_file, parse_aamp_diff,
        unpack_bnp,
    };

    fn aamp_diff_sarc(entry: &AampDiffEntry) -> Option<&AampDiffMap> {
        match entry {
            AampDiffEntry::Sarc(map) => Some(map),
            _ => None,
        }
    }
    use crate::settings::{Platform, PlatformSettings, Settings};

    fn sarc_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = SarcWriter::new(RoeadEndian::Big);
        for (name, data) in files {
            writer.files.insert((*name).into(), data.to_vec());
        }
        writer.to_binary()
    }

    fn write_sarc(path: &Path, files: &[(&str, &[u8])]) {
        let parent = path.parent().expect("the SARC has a parent folder");
        std::fs::create_dir_all(parent).expect("create the SARC's parent folder");
        std::fs::write(path, sarc_bytes(files)).expect("write the SARC");
    }

    #[test]
    fn sarcs_are_found_by_their_magic() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let pack = dir.path().join("content/Pack/Foo.pack");
        write_sarc(&pack, &[("Foo", b"data")]);
        let compressed = dir.path().join("content/Pack/Foo.spack");
        let parent = compressed.parent().expect("the SARC has a parent folder");
        std::fs::create_dir_all(parent).expect("create the SARC's parent folder");
        let data = std::fs::read(&pack).expect("read the SARC");
        std::fs::write(&compressed, compress(data)).expect("write the compressed SARC");
        let text = dir.path().join("content/Text/foo.txt");
        let parent = text.parent().expect("the text file has a parent folder");
        std::fs::create_dir_all(parent).expect("create the text file's parent folder");
        std::fs::write(&text, b"not a sarc").expect("write the text file");

        assert!(is_sarc_file(&pack));
        assert!(is_sarc_file(&compressed));
        assert!(!is_sarc_file(&text));

        let mut found = find_sarcs(dir.path(), "content", "aoc/0010");
        found.sort();
        let mut expected = vec![pack, compressed];
        expected.sort();
        assert_eq!(found, expected);
    }

    #[test]
    fn a_sarc_missing_from_the_pack_log_is_still_inflated() {
        let dir = tempfile::tempdir().expect("create a temporary directory");

        let content = dir.path().join("dump/content");
        let clustering = content.join("Map/MainField/A-1/A-1.00_Clustering.sblwp");
        std::fs::create_dir_all(
            clustering
                .parent()
                .expect("the dump file has a parent folder"),
        )
        .expect("create the dump's folder");
        std::fs::write(&clustering, b"").expect("write the dump's test file");
        write_sarc(&content.join("Pack/Dungeon000.pack"), &[
            ("a.txt", b"base a"),
            ("b.txt", b"base b"),
        ]);
        let dump = Arc::new(
            ResourceReader::from_unpacked_dirs(
                Some(&content),
                None::<&Path>,
                None::<&Path>,
                Endian::Big,
            )
            .expect("create the dump reader"),
        );

        let root = dir.path().join("bnp");
        let pack = root.join("content/Pack/Dungeon000.pack");
        write_sarc(&pack, &[("a.txt", b"mod a")]);

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("convert the BNP");

        let data = std::fs::read(&pack).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        assert!(
            sarc.get_data("a.txt").is_some(),
            "the mod's own file went missing"
        );
        assert!(
            sarc.get_data("b.txt").is_some(),
            "the base game's file was not added to the pack"
        );
    }

    #[test]
    fn a_corrupt_base_sarc_fails_instead_of_skipping_inflation() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Pack/TitleBG.pack", b"garbage, not a SARC")
            .build()
            .reader();
        let root = dir.path().join("bnp");
        let pack = root.join("content/Pack/TitleBG.pack");
        write_sarc(&pack, &[("a.txt", b"mod a")]);

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        let error = converter
            .convert()
            .expect_err("a corrupt base SARC must fail the conversion");
        assert!(
            format!("{error:?}").contains("TitleBG.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    /// BNP root with a single `logs/<name>` log, and a converter over `dump`.
    fn converter_with_log(
        dir: &tempfile::TempDir,
        dump: Arc<ResourceReader>,
        log: &str,
        log_data: &str,
    ) -> BnpConverter {
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs directory");
        std::fs::write(root.join(log), log_data).expect("write the log");
        BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        }
    }

    fn dump_with_bootup_member(
        dir: &tempfile::TempDir,
        member: &str,
        data: &[u8],
    ) -> Arc<ResourceReader> {
        // The real game serves Pack/Bootup.pack from the update tier; the file
        // map resolves it there, so the fake dump must too.
        DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Pack/Bootup.pack", sarc_bytes(&[(member, data)]))
            .build()
            .reader()
    }

    #[test]
    fn a_corrupt_stock_areadata_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_bootup_member(
            &dir,
            "Ecosystem/AreaData.sbyml",
            b"garbage bytes, not a BYML",
        );
        let converter = converter_with_log(&dir, dump, "logs/areadata.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock AreaData must fail the conversion");
        assert!(
            format!("{error:?}").contains("AreaData.sbyml"),
            "the error must name the resource: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_eventinfo_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_bootup_member(
            &dir,
            "Event/EventInfo.product.sbyml",
            b"garbage bytes, not a BYML",
        );
        let converter = converter_with_log(&dir, dump, "logs/eventinfo.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock EventInfo must fail the conversion");
        assert!(
            format!("{error:?}").contains("EventInfo.product.sbyml"),
            "the error must name the resource: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_residents_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_bootup_member(
            &dir,
            "Actor/ResidentActors.byml",
            b"garbage bytes, not a BYML",
        );
        let converter = converter_with_log(&dir, dump, "logs/residents.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock ResidentActors must fail the conversion");
        assert!(
            format!("{error:?}").contains("ResidentActors.byml"),
            "the error must name the resource: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_actorinfo_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Actor/ActorInfo.product.sbyml", b"bad")
            .build()
            .reader();
        let converter = converter_with_log(&dir, dump, "logs/actorinfo.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock ActorInfo must fail the conversion");
        // The reader canonicalizes .sbyml to .byml, so the error names the
        // canonical resource.
        assert!(
            format!("{error:?}").contains("ActorInfo.product"),
            "the error must name the resource: {error:?}"
        );
    }

    fn texts_json() -> String {
        r#"{"USen": {"StaticMsg/SpecialStatus.msyt": {"AddLifePlus_Name":
            {"contents": [{"text": "Durability Up +"}]}}}}"#
            .to_string()
    }

    #[test]
    fn a_missing_stock_language_pack_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .build()
            .reader();
        let converter = converter_with_log(&dir, dump, "logs/texts.json", &texts_json());
        let error = converter
            .convert()
            .expect_err("a missing stock language pack must fail the conversion");
        assert!(
            format!("{error:?}").contains("USen"),
            "the error must name the language: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_message_pack_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Pack/Bootup_USen.pack",
                sarc_bytes(&[("Message/Msg_USen.product.ssarc", b"garbage, not a SARC")]),
            )
            .build()
            .reader();
        let converter = converter_with_log(&dir, dump, "logs/texts.json", &texts_json());
        let error = converter
            .convert()
            .expect_err("a corrupt stock message pack must fail the conversion");
        assert!(
            format!("{error:?}").contains("Msg_USen.product.ssarc"),
            "the error must name the resource: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_gamedata_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_bootup_member(&dir, "GameData/gamedata.ssarc", b"garbage, not a SARC");
        let converter = converter_with_log(&dir, dump, "logs/gamedata.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock gamedata must fail the conversion");
        assert!(
            format!("{error:?}").contains("gamedata.ssarc"),
            "the error must name the resource: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    #[test]
    fn a_malformed_gamedata_flag_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let stock = GameDataPack::default().into_binary(Endian::Big);
        let dump = dump_with_bootup_member(&dir, "GameData/gamedata.ssarc", &stock);
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/gamedata.yml",
            "f32_data:\n  add:\n    Bad_Flag_Name:\n      not: a flag\n",
        );
        let error = converter
            .convert()
            .expect_err("a malformed gamedata flag must fail the conversion");
        assert!(
            format!("{error:?}").contains("Bad_Flag_Name"),
            "the error must name the flag: {error:?}"
        );
    }

    #[test]
    fn a_corrupt_stock_savedata_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_bootup_member(
            &dir,
            "GameData/savedataformat.ssarc",
            b"garbage, not a SARC",
        );
        let converter = converter_with_log(&dir, dump, "logs/savedata.yml", "{}");
        let error = converter
            .convert()
            .expect_err("corrupt stock savedata must fail the conversion");
        assert!(
            format!("{error:?}").contains("savedataformat.ssarc"),
            "the error must name the resource: {error:?}"
        );
        assert!(
            format!("{error:?}").contains("Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    #[test]
    fn a_malformed_savedata_log_entry_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let mut pack = SaveDataPack::default();
        pack.0.insert("game_data.sav".into(), SaveData {
            header: SaveDataHeader {
                file_name: "game_data.sav".into(),
                ..Default::default()
            },
            // A flag is needed: an empty save writes no `.bgsvdata` member
            // at all, so the pack would come back empty.
            flags:  [Flag {
                name: "Test_Flag".into(),
                hash: 1234,
            }]
            .into_iter()
            .collect(),
        });
        let stock = pack.into_binary(Endian::Big);
        let dump = dump_with_bootup_member(&dir, "GameData/savedataformat.ssarc", &stock);
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/savedata.yml",
            "add:\n  - garbage entry that is not a flag\n",
        );
        let error = converter
            .convert()
            .expect_err("a malformed savedata entry must fail the conversion");
        assert!(
            format!("{error:?}").contains("savedata"),
            "the error must name the log: {error:?}"
        );
    }

    /// A stock drop table: the BCML `drops.json` layout, with one table
    /// holding one item.
    fn stock_drop_table(table_name: &str, item_name: &str, probability: f32) -> Vec<u8> {
        ParameterIO::new()
            .with_object(
                "Header",
                ParameterObject::new()
                    .with_parameter("TableNum", Parameter::I32(1))
                    .with_parameter(
                        "Table01",
                        Parameter::String64(Box::new(table_name.to_string().into())),
                    ),
            )
            .with_object(
                table_name,
                ParameterObject::new()
                    .with_parameter("RepeatNumMin", Parameter::I32(1))
                    .with_parameter("RepeatNumMax", Parameter::I32(1))
                    .with_parameter("ApproachType", Parameter::I32(1))
                    .with_parameter("OccurrenceSpeedType", Parameter::I32(1))
                    .with_parameter("ColumnNum", Parameter::I32(1))
                    .with_parameter(
                        "ItemName01",
                        Parameter::String64(Box::new(item_name.to_string().into())),
                    )
                    .with_parameter("ItemProbability01", Parameter::F32(probability)),
            )
            .to_binary()
    }

    fn drops_json(items: &str) -> String {
        format!(
            r#"{{"Pack/Bootup.pack//Actor/DropTable/Animal_Bear_A.bdrop": {{"TestTable":
             {{"repeat_num_min":1,"repeat_num_max":1,"approach_type":1,
               "occurrence_speed_type":1,"items":{{{items}}}}}}}}}"#
        )
    }

    fn dump_with_drop_table(dir: &tempfile::TempDir, table: &[u8]) -> Arc<ResourceReader> {
        DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Pack/Bootup.pack", sarc_bytes(&[]))
            .with_update_file(
                "Actor/Pack/Animal_Bear_A.sbactorpack",
                sarc_bytes(&[("Actor/DropTable/Animal_Bear_A.bdrop", table)]),
            )
            .build()
            .reader()
    }

    /// The drop table the conversion wrote, read back out of the pack.
    fn converted_drop_table(dir: &tempfile::TempDir) -> roead::aamp::ParameterObject {
        let pack = std::fs::read(dir.path().join("bnp/content/Pack/Bootup.pack"))
            .expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(pack).expect("parse the converted pack");
        let data = sarc
            .get_data("Actor/DropTable/Animal_Bear_A.bdrop")
            .expect("read the converted drop table");
        let pio = ParameterIO::from_binary(data).expect("parse the converted drop table");
        pio.object("TestTable")
            .expect("the converted table")
            .clone()
    }

    #[test]
    fn an_underride_against_a_corrupt_stock_drop_table_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_drop_table(&dir, b"garbage, not an AAMP");
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/drops.json",
            &drops_json(r#""Item_A":"UNDERRIDE_CONST""#),
        );
        let error = converter
            .convert()
            .expect_err("a corrupt stock drop table must fail the conversion");
        assert!(
            format!("{error:?}").contains("Animal_Bear_A.bdrop"),
            "the error must name the drop table: {error:?}"
        );
    }

    #[test]
    fn an_underride_for_an_item_absent_from_a_valid_stock_table_skips_it_and_counts_columns() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_drop_table(&dir, &stock_drop_table("TestTable", "Stock_Item", 0.9));
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/drops.json",
            &drops_json(r#""Item_A":"UNDERRIDE_CONST","Item_B":0.5"#),
        );
        converter.convert().expect("the conversion must succeed");

        let table = converted_drop_table(&dir);
        assert_eq!(
            table.get("ColumnNum").and_then(|p| p.as_int().ok()),
            Some(1),
            "ColumnNum must count the columns actually written"
        );
        assert_eq!(
            table.get("ItemName01").and_then(|p| p.as_str().ok()),
            Some("Item_B"),
            "the written item must be numbered from one"
        );
        assert_eq!(
            table.get("ItemProbability01").and_then(|p| p.as_f32().ok()),
            Some(0.5),
            "the written item must keep its probability"
        );
        assert!(
            table.get("ItemName02").is_none(),
            "the skipped item must not leave a column behind"
        );
    }

    #[test]
    fn an_underride_resolves_to_the_stock_probability() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_drop_table(&dir, &stock_drop_table("TestTable", "Stock_Item", 0.9));
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/drops.json",
            &drops_json(r#""Stock_Item":"UNDERRIDE_CONST""#),
        );
        converter.convert().expect("the conversion must succeed");

        let table = converted_drop_table(&dir);
        assert_eq!(
            table.get("ItemName01").and_then(|p| p.as_str().ok()),
            Some("Stock_Item"),
            "the underride item must be written"
        );
        assert_eq!(
            table.get("ItemProbability01").and_then(|p| p.as_f32().ok()),
            Some(0.9),
            "the underride item must take the stock probability"
        );
    }

    #[test]
    fn an_underride_referencing_a_mod_added_drop_table_skips_the_item() {
        // A mod can add its own drop table and still use UNDERRIDE_CONST, whose
        // reference point is BCML's *merged* install state — which a standalone
        // conversion does not have. Absence from the dump must skip the
        // underride item, not fail the whole conversion.
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .build()
            .reader();
        let drops = r#"{"content/Actor/Pack/BrandNew_B.sbactorpack//Actor/DropTable/BrandNew_B.bdrop":
            {"TestTable": {"repeat_num_min":1,"repeat_num_max":1,"approach_type":1,
             "occurrence_speed_type":1,"items":{"Item_A":"UNDERRIDE_CONST","Item_B":0.5}}}}"#;
        let converter = converter_with_log(&dir, dump, "logs/drops.json", drops);

        converter.convert().expect("the conversion must succeed");

        let pack = dir
            .path()
            .join("bnp/content/Actor/Pack/BrandNew_B.sbactorpack");
        let data = std::fs::read(&pack).expect("read the created pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the created pack");
        let table_data = sarc
            .get_data("Actor/DropTable/BrandNew_B.bdrop")
            .expect("the injected drop table");
        let pio = ParameterIO::from_binary(table_data).expect("parse the drop table");
        let table = pio
            .object("TestTable")
            .expect("the converted table")
            .clone();
        assert_eq!(
            table.get("ColumnNum").and_then(|p| p.as_int().ok()),
            Some(1),
            "only the resolvable item may be written"
        );
        assert_eq!(
            table.get("ItemName01").and_then(|p| p.as_str().ok()),
            Some("Item_B"),
            "the underride item must be skipped, not written"
        );
        assert_eq!(
            table.get("ItemProbability01").and_then(|p| p.as_f32().ok()),
            Some(0.5),
            "the plain item must keep its probability"
        );
    }

    #[test]
    fn a_drops_log_for_a_mod_added_actor_pack_converts() {
        // A mod like Second Wind ships its own custom actor pack and a drops
        // log entry targeting it. No vanilla pack exists to inflate from, so
        // the conversion must treat that as absence and keep going.
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_drop_table(&dir, &stock_drop_table("TestTable", "Stock_Item", 0.9));
        let drops = r#"{"content/Actor/Pack/Enemy_Chuchu_Boss.sbactorpack//Actor/DropTable/Enemy_Chuchu_Boss.bdrop": {"TestTable":
            {"repeat_num_min":1,"repeat_num_max":1,"approach_type":1,
             "occurrence_speed_type":1,"items":{"Item_A":0.5}}}}"#;
        let converter = converter_with_log(&dir, dump, "logs/drops.json", drops);
        let pack = dir
            .path()
            .join("bnp/content/Actor/Pack/Enemy_Chuchu_Boss.sbactorpack");
        write_sarc(&pack, &[(
            "Actor/GeneralParamList/Enemy_Chuchu_Boss.bgparamlist",
            b"",
        )]);

        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(&pack).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        assert_eq!(
            sarc.files().count(),
            2,
            "the pack must keep its own file and gain exactly the drop table"
        );
        let table_data = sarc
            .get_data("Actor/DropTable/Enemy_Chuchu_Boss.bdrop")
            .expect("the injected drop table");
        let pio = ParameterIO::from_binary(table_data).expect("parse the drop table");
        let table = pio.object("TestTable").expect("the converted table");
        assert_eq!(
            table.get("ItemName01").and_then(|p| p.as_str().ok()),
            Some("Item_A"),
            "the injected table must keep its items"
        );
    }

    #[test]
    fn a_drops_log_for_an_unshipped_mod_added_pack_creates_it() {
        // A log can target a SARC that is neither shipped by the BNP nor in
        // the dump. BCML creates the pack on inject; the conversion must too.
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .build()
            .reader();
        let drops = r#"{"content/Actor/Pack/BrandNew_A.sbactorpack//Actor/DropTable/BrandNew_A.bdrop":
            {"TestTable": {"repeat_num_min":1,"repeat_num_max":1,"approach_type":1,
             "occurrence_speed_type":1,"items":{"Item_A":0.5}}}}"#;
        let converter = converter_with_log(&dir, dump, "logs/drops.json", drops);

        converter.convert().expect("the conversion must succeed");

        let pack = dir
            .path()
            .join("bnp/content/Actor/Pack/BrandNew_A.sbactorpack");
        let data = std::fs::read(&pack).expect("the pack must be created");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the created pack");
        let table_data = sarc
            .get_data("Actor/DropTable/BrandNew_A.bdrop")
            .expect("the injected drop table");
        let pio = ParameterIO::from_binary(table_data).expect("parse the drop table");
        let table = pio.object("TestTable").expect("the converted table");
        assert_eq!(
            table.get("ItemName01").and_then(|p| p.as_str().ok()),
            Some("Item_A"),
            "the new pack must carry the logged drop table"
        );
    }

    /// An aslist log adding a brand-new `.baslist` member to a stock actor
    /// pack. BCML deletes nested members its logs can reproduce, so the
    /// member exists in neither the shipped pack nor the base.
    #[test]
    fn an_aslist_log_adding_a_new_member_converts() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Actor/Pack/Animal_Bear_A.sbactorpack",
                sarc_bytes(&[(
                    "Actor/GeneralParamList/Animal_Bear_A.bgparamlist",
                    b"unrelated",
                )]),
            )
            .build()
            .reader();
        let root = dir.path().join("bnp");
        let pack = root.join("content/Actor/Pack/Animal_Bear_A.sbactorpack");
        write_sarc(&pack, &[(
            "Actor/GeneralParamList/Animal_Bear_A.bgparamlist",
            b"mod",
        )]);
        let member_path =
            "content/Actor/Pack/Animal_Bear_A.sbactorpack//Actor/ASList/Animal_Bear_A.baslist";
        let diff = ParameterList::new()
            .with_list("AddReses", ParameterList::new())
            .with_list(
                "ASDefines",
                ParameterList::new().with_object(
                    "ASDefine_0",
                    ParameterObject::new()
                        .with_parameter("Name", Parameter::String64(Box::new("NewAnim".into())))
                        .with_parameter(
                            "Filename",
                            Parameter::String64(Box::new("NewAnim.bas".into())),
                        ),
                ),
            );
        let log = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(member_path.into())),
            )
            .with_list(member_path, diff)
            .to_binary();
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/aslist.aamp"), log).expect("write the log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(&pack).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        let baslist = sarc
            .get_data("Actor/ASList/Animal_Bear_A.baslist")
            .expect("the new AS list member");
        let aslist = uk_content::resource::ASList::try_from(
            &ParameterIO::from_binary(baslist).expect("parse the new AS list"),
        )
        .expect("the new AS list is valid");
        assert_eq!(
            aslist
                .as_defines
                .get(uk_content::prelude::String64::from("NewAnim"))
                .map(|f| f.as_str()),
            Some("NewAnim.bas"),
            "the new member must carry the log's AS define"
        );
        assert!(
            sarc.get_data("Actor/GeneralParamList/Animal_Bear_A.bgparamlist")
                .is_some(),
            "the pack must keep its other members"
        );
    }

    /// A shop log adding a brand-new `.bshop` member to a stock actor pack.
    #[test]
    fn a_shop_log_adding_a_new_member_converts() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Actor/Pack/Npc_TripMaster_00.sbactorpack",
                sarc_bytes(&[(
                    "Actor/GeneralParamList/Npc_TripMaster_00.bgparamlist",
                    b"unrelated",
                )]),
            )
            .build()
            .reader();
        let root = dir.path().join("bnp");
        let pack = root.join("content/Actor/Pack/Npc_TripMaster_00.sbactorpack");
        write_sarc(&pack, &[(
            "Actor/GeneralParamList/Npc_TripMaster_00.bgparamlist",
            b"mod",
        )]);
        let member_path = "content/Actor/Pack/Npc_TripMaster_00.sbactorpack//Actor/ShopData/\
                           Npc_TripMaster_00.bshop";
        let diff = ParameterList::new()
            .with_list(
                "Additions",
                ParameterList::new().with_list(
                    "Normal",
                    ParameterList::new().with_object(
                        "Item_A",
                        ParameterObject::new()
                            .with_parameter(
                                "ItemName",
                                Parameter::String64(Box::new("Item_A".into())),
                            )
                            .with_parameter("ItemNum", Parameter::I32(1))
                            .with_parameter("ItemAdjustPrice", Parameter::I32(0))
                            .with_parameter("ItemLookGetFlg", Parameter::Bool(false))
                            .with_parameter("ItemAmount", Parameter::I32(1)),
                    ),
                ),
            )
            .with_list("Removals", ParameterList::new());
        let log = ParameterIO::new()
            .with_object(
                "Filenames",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(member_path.into())),
            )
            .with_list(member_path, diff)
            .to_binary();
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/shop.aamp"), log).expect("write the log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(&pack).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        let bshop = sarc
            .get_data("Actor/ShopData/Npc_TripMaster_00.bshop")
            .expect("the new shop member");
        let shop = uk_content::actor::params::shop::ShopData::from_binary(bshop)
            .expect("parse the new shop");
        let table = shop
            .0
            .get(&uk_content::prelude::String64::from("Normal"))
            .and_then(|t| t.as_ref())
            .expect("the new shop's table");
        let item = table
            .get(&uk_content::prelude::String64::from("Item_A"))
            .expect("the added item");
        assert_eq!(item.num, 1, "the new item must keep its values");
    }

    /// A deepmerge log adding a brand-new nested SARC to a stock pack.
    #[test]
    fn a_deepmerge_log_adding_a_new_nested_sarc_converts() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Pack/Bootup.pack", sarc_bytes(&[("a.txt", b"base")]))
            .build()
            .reader();
        let root = dir.path().join("bnp");
        let pack = root.join("content/Pack/Bootup.pack");
        let member_path = "content/Pack/Bootup.pack//Ecosystem/New.ssarc//Data/New.bgparamlist";
        let diff = ParameterList::new().with_object(
            "NewObject",
            ParameterObject::new().with_parameter("NewParam", Parameter::I32(7)),
        );
        let log = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(member_path.into())),
            )
            .with_list(member_path, diff)
            .to_binary();
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/deepmerge.aamp"), log).expect("write the log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(&pack).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        let nested = roead::yaz0::decompress_if(
            sarc.get_data("Ecosystem/New.ssarc")
                .expect("the new nested SARC"),
        );
        let nested = roead::sarc::Sarc::new(nested).expect("parse the nested SARC");
        let pio = ParameterIO::from_binary(
            nested
                .get_data("Data/New.bgparamlist")
                .expect("the new member"),
        )
        .expect("parse the new member");
        assert_eq!(
            pio.object("NewObject")
                .and_then(|o| o.get("NewParam"))
                .and_then(|p| p.as_int().ok()),
            Some(7),
            "the new member must carry the log's diff"
        );
    }

    /// An effects log in the root and another in an option. BCML consolidates
    /// the two before merging, so the option's copy must be built on top of
    /// the root's converted pack — otherwise deploying with the option
    /// enabled silently drops the root's changes.
    #[test]
    fn an_option_effects_log_includes_the_roots_changes() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let stock = Byml::Array(vec![Byml::Map(Default::default())]).to_binary(RoeadEndian::Big);
        let dump = dump_with_bootup_member(&dir, "Ecosystem/StatusEffectList.sbyml", &stock);
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/effects.yml"), "RootEffect:\n  A: 1\n")
            .expect("write the root log");
        let option = root.join("options/opt1/logs");
        std::fs::create_dir_all(&option).expect("create the option logs folder");
        std::fs::write(option.join("effects.yml"), "OptionEffect:\n  B: 2\n")
            .expect("write the option log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let pack = root.join("options/opt1/content/Pack/Bootup.pack");
        let data = std::fs::read(&pack).expect("read the option's pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the option's pack");
        let effects = Byml::from_binary(roead::yaz0::decompress_if(
            sarc.get_data("Ecosystem/StatusEffectList.sbyml")
                .expect("the effects member"),
        ))
        .expect("parse the effects member")
        .into_array()
        .expect("the effects member is an array")
        .remove(0)
        .into_map()
        .expect("the first entry is a map");
        assert!(
            effects.contains_key("RootEffect"),
            "the option's copy must carry the root's changes: {effects:?}"
        );
        assert!(
            effects.contains_key("OptionEffect"),
            "the option's own changes must be present: {effects:?}"
        );
    }

    /// The same union for quests: the option's quest pack must include the
    /// root's quest edits, not just its own.
    #[test]
    fn an_option_quests_log_includes_the_roots_changes() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let stock = Byml::Array(vec![map! {"Name" => Byml::String("StockQuest".into())}])
            .to_binary(RoeadEndian::Big);
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Pack/TitleBG.pack",
                sarc_bytes(&[("Quest/QuestProduct.sbquestpack", &stock)]),
            )
            .build()
            .reader();
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/quests.yml"), "add:\n  - Name: RootQuest\n")
            .expect("write the root log");
        let option = root.join("options/opt1/logs");
        std::fs::create_dir_all(&option).expect("create the option logs folder");
        std::fs::write(option.join("quests.yml"), "add:\n  - Name: OptQuest\n")
            .expect("write the option log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let pack = root.join("options/opt1/content/Pack/TitleBG.pack");
        let data = std::fs::read(&pack).expect("read the option's pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the option's pack");
        let quests = Byml::from_binary(roead::yaz0::decompress_if(
            sarc.get_data("Quest/QuestProduct.sbquestpack")
                .expect("the quest member"),
        ))
        .expect("parse the quest member")
        .into_array()
        .expect("the quest member is an array");
        let names = quests
            .iter()
            .filter_map(|quest| {
                quest
                    .as_map()
                    .ok()
                    .and_then(|m| m.get("Name"))
                    .and_then(|n| n.as_string().ok().cloned())
            })
            .collect::<Vec<_>>();
        for expected in ["StockQuest", "RootQuest", "OptQuest"] {
            assert!(
                names.iter().any(|n| n.as_str() == expected),
                "the option's quest pack must contain {expected}: {names:?}"
            );
        }
    }

    #[test]
    fn aamp_diff_paths_nest_arbitrarily_deep() {
        // BCML's deepmerge logs paths as deep as the SARC nesting goes, and
        // one root's entries nest at different depths.
        let paths = [
            "loose.baflist",
            "a.pack//b.ssarc//c.bgparamlist",
            "a.pack//b.ssarc//c.ssarc//d.bgparamlist",
        ];
        let pio = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new().with_parameters(
                    paths
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (format!("File{i}"), Parameter::StringRef((*p).into()))),
                ),
            )
            .with_lists(
                paths
                    .iter()
                    .map(|p| ((*p).to_string(), ParameterList::new())),
            );

        let diff = parse_aamp_diff("FileTable", &pio).expect("parse the diff table");

        assert!(
            matches!(diff.get("loose.baflist"), Some(AampDiffEntry::Aamp(_))),
            "a loose file is a top-level AAMP entry: {:?}",
            diff.keys().collect::<Vec<_>>()
        );
        let a = diff.get("a.pack").and_then(aamp_diff_sarc);
        let b = a.and_then(|m| m.get("b.ssarc").and_then(aamp_diff_sarc));
        let b = b.expect("a.pack//b.ssarc must be a nested SARC entry");
        assert!(
            b.get("c.bgparamlist")
                .is_some_and(|e| matches!(e, AampDiffEntry::Aamp(_))),
            "a three-part path must stay a member of b.ssarc"
        );
        let c = b
            .get("c.ssarc")
            .and_then(aamp_diff_sarc)
            .expect("a four-part path must nest one level deeper");
        assert!(
            c.get("d.bgparamlist")
                .is_some_and(|e| matches!(e, AampDiffEntry::Aamp(_))),
            "the deepest path must be a member of c.ssarc, not a bogus top-level entry"
        );
    }

    /// A deepmerge log whose target is a loose AAMP the mod added itself
    /// (BCML's log references its merged install state, which a standalone
    /// conversion does not have). The log alone defines the file, so the
    /// conversion must build it instead of failing.
    #[test]
    fn a_deepmerge_log_for_a_mod_added_loose_aamp_converts() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .build()
            .reader();
        let log_path = "content/Actor/New/New.bgparamlist";
        let diff = ParameterList::new().with_object(
            "NewObject",
            ParameterObject::new().with_parameter("NewParam", Parameter::I32(7)),
        );
        let log = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(log_path.into())),
            )
            .with_list(log_path, diff)
            .to_binary();
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/deepmerge.aamp"), log).expect("write the log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(root.join(log_path)).expect("the file must be created");
        let pio = ParameterIO::from_binary(data).expect("parse the created file");
        assert_eq!(
            pio.object("NewObject")
                .and_then(|o| o.get("NewParam"))
                .and_then(|p| p.as_int().ok()),
            Some(7),
            "the created file must carry the log's diff"
        );
    }

    /// The same log, but the BNP ships its own full copy of the file. The log
    /// only carries the delta against BCML's merged state, so the shipped
    /// copy — not the delta — is authoritative and must be left alone.
    #[test]
    fn a_deepmerge_log_leaves_a_shipped_mod_added_loose_file_alone() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .build()
            .reader();
        let log_path = "content/Actor/New/New.bgparamlist";
        let diff = ParameterList::new().with_object(
            "NewObject",
            ParameterObject::new().with_parameter("NewParam", Parameter::I32(7)),
        );
        let log = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(log_path.into())),
            )
            .with_list(log_path, diff)
            .to_binary();
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/deepmerge.aamp"), log).expect("write the log");
        let shipped = ParameterIO::new()
            .with_object(
                "ExtraObject",
                ParameterObject::new().with_parameter("ExtraParam", Parameter::I32(9)),
            )
            .to_binary();
        std::fs::create_dir_all(root.join("content/Actor/New")).expect("create the file's folder");
        std::fs::write(root.join(log_path), shipped).expect("write the shipped copy");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let data = std::fs::read(root.join(log_path)).expect("the shipped file must survive");
        let pio = ParameterIO::from_binary(data).expect("parse the shipped file");
        assert_eq!(
            pio.object("ExtraObject")
                .and_then(|o| o.get("ExtraParam"))
                .and_then(|p| p.as_int().ok()),
            Some(9),
            "the shipped copy's own content must survive the conversion"
        );
        assert!(
            pio.object("NewObject").is_none(),
            "the log's delta must not be re-applied onto the shipped copy"
        );
    }

    /// A log targeting a *vanilla* pack whose dump copy is missing has hit a
    /// broken dump — that must fail, not produce an empty pack missing all
    /// its base members.
    #[test]
    fn a_log_targeting_a_pack_missing_from_the_dump_fails() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        // An unrelated update file, so the update folder exists and the
        // missing pack surfaces as FileNotFound rather than MissingDumpDir.
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Actor/ActorInfo.product.sbyml", b"")
            .build()
            .reader();
        let drops = r#"{"content/Pack/Bootup.pack//Actor/DropTable/Animal_Bear_A.bdrop":
            {"TestTable": {"repeat_num_min":1,"repeat_num_max":1,"approach_type":1,
             "occurrence_speed_type":1,"items":{"Item_A":0.5}}}}"#;
        let converter = converter_with_log(&dir, dump, "logs/drops.json", drops);

        let error = converter
            .convert()
            .expect_err("a mapped pack missing from the dump must fail the conversion");
        assert!(
            format!("{error:?}").contains("Pack/Bootup.pack"),
            "the error must name the pack: {error:?}"
        );
    }

    /// The loose-file arms must treat a mapped-but-unreadable file the same
    /// way: a broken dump is fatal, never "apply the log to an empty file".
    #[test]
    fn a_loose_log_targeting_a_file_missing_from_the_dump_fails() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file("Actor/ActorInfo.product.sbyml", b"")
            .build()
            .reader();
        let log_path = "content/Actor/GeneralParamList/Animal_Bear_A.bgparamlist";
        let diff = ParameterList::new().with_object(
            "NewObject",
            ParameterObject::new().with_parameter("NewParam", Parameter::I32(7)),
        );
        let log = ParameterIO::new()
            .with_object(
                "FileTable",
                ParameterObject::new()
                    .with_parameter("File0", Parameter::StringRef(log_path.into())),
            )
            .with_list(log_path, diff)
            .to_text();
        let converter = converter_with_log(&dir, dump, "logs/deepmerge.aamp", &log);

        let error = converter
            .convert()
            .expect_err("a mapped loose file missing from the dump must fail the conversion");
        assert!(
            format!("{error:?}").contains("Animal_Bear_A.bgparamlist"),
            "the error must name the resource: {error:?}"
        );
    }

    /// A stock static map: an empty `Objs` array, yaz0-compressed.
    fn stock_static_map() -> Vec<u8> {
        let byml = map! { "Objs" => Byml::Array(vec![]) };
        compress(byml.to_binary(RoeadEndian::Big))
    }

    fn dump_with_static_map(dir: &tempfile::TempDir) -> Arc<ResourceReader> {
        DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Pack/TitleBG.pack",
                sarc_bytes(&[("Map/MainField/A-1/A-1_Static.smubin", &stock_static_map())]),
            )
            .build()
            .reader()
    }

    fn map_log(add: &str) -> String {
        format!(r#"{{"A-1_Static": {{"Objs": {{"add": [{add}]}}}}}}"#)
    }

    #[test]
    fn a_garbage_shipped_map_pack_is_rebuilt_from_the_dump() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_static_map(&dir);
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("content/Pack")).expect("create the pack folder");
        std::fs::write(
            root.join("content/Pack/TitleBG.pack"),
            b"garbage, not a SARC",
        )
        .expect("write the garbage pack");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(root.join("logs/map.yml"), map_log("")).expect("write the map log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let pack =
            std::fs::read(root.join("content/Pack/TitleBG.pack")).expect("read the rebuilt pack");
        let sarc = roead::sarc::Sarc::new(pack).expect("the rebuilt pack must be a SARC");
        assert!(
            sarc.get_data("Map/MainField/A-1/A-1_Static.smubin")
                .is_some(),
            "the rebuilt pack must come from the game dump"
        );
    }

    #[test]
    fn a_static_map_edit_lands_inside_the_map_pack() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = dump_with_static_map(&dir);
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(
            root.join("logs/map.yml"),
            map_log(r#"{HashId: 1234, Name: "Added"}"#),
        )
        .expect("write the map log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let pack =
            std::fs::read(root.join("content/Pack/TitleBG.pack")).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(pack).expect("parse the converted pack");
        let data = sarc
            .get_data("Map/MainField/A-1/A-1_Static.smubin")
            .expect("the static map must be inside the pack");
        let map = Byml::from_binary(roead::yaz0::decompress_if(data)).expect("parse the map");
        let objects = map.as_map().expect("the map is a map").get("Objs");
        let objects = objects
            .and_then(|o| o.as_array().ok())
            .expect("the map has objects");
        assert!(
            objects.iter().any(|obj| {
                obj.as_map()
                    .ok()
                    .and_then(|m| m.get("HashId"))
                    .and_then(|h| h.as_int().ok())
                    == Some(1234)
            }),
            "the map edit must be inside the pack the game reads"
        );
    }

    #[test]
    fn a_malformed_resident_entry_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let stock = Byml::Array(vec![map! {
            "name"     => Byml::String("Resident_A".into()),
            "only_res" => Byml::Bool(false),
        }]);
        let dump = dump_with_bootup_member(
            &dir,
            "Actor/ResidentActors.byml",
            &stock.to_binary(RoeadEndian::Big),
        );
        let converter =
            converter_with_log(&dir, dump, "logs/residents.yml", "Resident_B: not a map\n");
        let error = converter
            .convert()
            .expect_err("a malformed resident entry must fail the conversion");
        assert!(
            format!("{error:?}").contains("Resident_B"),
            "the error must name the entry: {error:?}"
        );
    }

    #[test]
    fn a_malformed_savedata_delete_hash_fails_the_conversion() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let mut pack = SaveDataPack::default();
        pack.0.insert("game_data.sav".into(), SaveData {
            header: SaveDataHeader {
                file_name: "game_data.sav".into(),
                ..Default::default()
            },
            flags:  [Flag {
                name: "Test_Flag".into(),
                hash: 1234,
            }]
            .into_iter()
            .collect(),
        });
        let stock = pack.into_binary(Endian::Big);
        let dump = dump_with_bootup_member(&dir, "GameData/savedataformat.ssarc", &stock);
        let converter = converter_with_log(
            &dir,
            dump,
            "logs/savedata.yml",
            "del:\n  - not an integer\n",
        );
        let error = converter
            .convert()
            .expect_err("a malformed savedata delete hash must fail the conversion");
        assert!(
            format!("{error:?}").contains("not an integer"),
            "the error must name the offending value: {error:?}"
        );
    }

    #[test]
    fn a_dynamic_map_edit_is_written_loose() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_update_file(
                "Pack/TitleBG.pack",
                sarc_bytes(&[("Map/MainField/A-1/A-1_Static.smubin", &stock_static_map())]),
            )
            .with_update_file("Map/MainField/A-1/A-1_Dynamic.smubin", stock_static_map())
            .build()
            .reader();
        let root = dir.path().join("bnp");
        std::fs::create_dir_all(root.join("logs")).expect("create the logs folder");
        std::fs::write(
            root.join("logs/map.yml"),
            r#"{"A-1_Dynamic": {"Objs": {"add": [{HashId: 4321, Name: "Added"}]}}}"#,
        )
        .expect("write the map log");

        let converter = BnpConverter {
            platform: Platform::WiiU,
            game_lang: Language::USen,
            dump,
            content: "content",
            aoc: "aoc/0010",
            packs: Default::default(),
            parent_packs: Default::default(),
            current_root: root.clone(),
            path: root.clone(),
            opt_master_cache: Default::default(),
            root_maps: Default::default(),
            opt_maps: Default::default(),
        };
        converter.convert().expect("the conversion must succeed");

        let loose = root.join("content/Map/MainField/A-1/A-1_Dynamic.smubin");
        assert!(
            loose.is_file(),
            "a dynamic map must be written as a loose file"
        );
        let pack =
            std::fs::read(root.join("content/Pack/TitleBG.pack")).expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(pack).expect("parse the converted pack");
        assert!(
            sarc.get_data("Map/MainField/A-1/A-1_Dynamic.smubin")
                .is_none(),
            "a dynamic map must not go into the pack"
        );
    }

    #[test]
    fn a_bnp_directory_converts_against_a_fake_dump() {
        let dir = tempfile::tempdir().expect("create a temporary directory");
        let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
            .with_base_file(
                "Pack/Dungeon000.pack",
                sarc_bytes(&[("a.txt", b"base a"), ("b.txt", b"base b")]),
            )
            .build();
        let bnp = dir.path().join("bnp");
        write_sarc(&bnp.join("content/Pack/Dungeon000.pack"), &[(
            "a.txt", b"mod a",
        )]);
        std::fs::write(
            bnp.join("info.json"),
            r#"{"name":"Test BNP","desc":"Test conversion","version":"1.0.0","platform":"wiiu"}"#,
        )
        .expect("write the BNP metadata");

        let settings = Settings::load_from(&dir.path().join("config/settings.yml"));
        settings.write().wiiu_config = Some(PlatformSettings {
            language: Language::USen,
            profile: "Default".into(),
            dump: dump.reader(),
            deploy_config: None,
        });
        let core = crate::core::Manager::init_with(settings).expect("create the manager");
        let converted = unpack_bnp(&core, &bnp).expect("convert the BNP");
        let data = std::fs::read(converted.join("content/Pack/Dungeon000.pack"))
            .expect("read the converted pack");
        let sarc = roead::sarc::Sarc::new(data).expect("parse the converted pack");
        assert_eq!(sarc.get_data("a.txt"), Some(b"mod a".as_slice()));
        assert_eq!(sarc.get_data("b.txt"), Some(b"base b".as_slice()));
    }
}
