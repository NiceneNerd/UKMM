use anyhow_ext::{Context, Result};
use fs_err as fs;
use rayon::prelude::*;
use roead::{
    aamp::ParameterIO,
    sarc::{Sarc, SarcWriter},
    yaz0::compress_if,
};
use uk_content::util::merge_plist;

use super::{AampDiffEntry, BnpConverter, parse_aamp_diff};

fn handle_diff_entry(
    sarc: &mut SarcWriter,
    nest_root: &str,
    contents: &AampDiffEntry,
    endian: roead::Endian,
) -> Result<()> {
    let nested_bytes = sarc.get_file(nest_root);
    match contents {
        AampDiffEntry::Sarc(nest_map) => {
            // A log can add a brand-new nested SARC; BCML deletes nested
            // members its logs can reproduce, so absence means "create it".
            let mut nest_sarc = match nested_bytes {
                Some(nested_bytes) => SarcWriter::from_sarc(&Sarc::new(nested_bytes)?),
                None => SarcWriter::new(endian),
            };
            for (nested_file, nested_contents) in nest_map {
                handle_diff_entry(&mut nest_sarc, nested_file, nested_contents, endian)
                    .with_context(|| format!("Failed to process {}", nested_file))?;
            }
            let data = nest_sarc.to_binary();
            let data = compress_if(&data, nest_root);
            sarc.files.insert(nest_root.into(), data.to_vec());
        }
        AampDiffEntry::Aamp(plist) => {
            let mut pio = match nested_bytes {
                Some(nested_bytes) => ParameterIO::from_binary(nested_bytes)?,
                None => ParameterIO::new(),
            };
            pio.param_root = merge_plist(&pio.param_root, plist);
            let data = pio.to_binary();
            let data = compress_if(&data, nest_root);
            sarc.files.insert(nest_root.into(), data.to_vec());
        }
    }
    Ok(())
}

impl BnpConverter {
    pub fn handle_deepmerge(&self) -> Result<()> {
        let deepmerge_path = self.current_root.join("logs/deepmerge.aamp");
        if deepmerge_path.exists() {
            log::debug!("Processing deepmerge log");
            let data = fs::read(&deepmerge_path)?;
            let pio = match &data[0..4] {
                b"AAMP" => ParameterIO::from_binary(data),
                _ => ParameterIO::from_text(fs::read_to_string(&deepmerge_path)?),
            }?;
            let diff = parse_aamp_diff("FileTable", &pio)?;
            diff.into_par_iter()
                .try_for_each(|(root, contents)| -> Result<()> {
                    let base_path = self.current_root.join(&root);
                    base_path.parent().iter().try_for_each(fs::create_dir_all)?;
                    match contents {
                        AampDiffEntry::Sarc(map) => {
                            let mut sarc = self
                                .open_or_create_sarc(&base_path, self.trim_prefixes(&root))
                                .with_context(|| {
                                    format!(
                                        "Failed to open or create SARC at {}",
                                        base_path.display()
                                    )
                                })?;
                            map.iter().try_for_each(|(nest_root, contents)| {
                                handle_diff_entry(
                                    &mut sarc,
                                    nest_root,
                                    contents,
                                    self.platform.into(),
                                )
                                .with_context(|| {
                                    format!("Failed to process {} in {}", nest_root, root)
                                })
                            })?;
                            fs::write(&base_path, compress_if(&sarc.to_binary(), &root))?;
                        }
                        AampDiffEntry::Aamp(plist) => {
                            let mut pio = match self
                                .get_master_bytes_optional(self.trim_prefixes(&root))
                                .with_context(|| {
                                    format!("Failed to read base AAMP for log entry {root}")
                                })? {
                                Some(base) => ParameterIO::from_binary(base)?,
                                None if base_path.exists() => {
                                    // The BNP ships its own final copy; the log
                                    // only carries its delta against BCML's
                                    // merged state, so keep the shipped file.
                                    log::debug!("Keeping the BNP's own copy of {root}");
                                    return Ok(());
                                }
                                None => {
                                    log::warn!(
                                        "No vanilla copy of {root} in the game dump; applying the \
                                         log to an empty file"
                                    );
                                    ParameterIO::new()
                                }
                            };
                            pio.param_root = merge_plist(&pio.param_root, &plist);
                            fs::write(base_path, pio.to_binary())?;
                        }
                    }
                    Ok(())
                })?;
        }
        Ok(())
    }
}
