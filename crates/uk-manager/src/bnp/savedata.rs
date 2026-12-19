use anyhow_ext::{Context, Result};
use fs_err as fs;
use roead::byml::Byml;
use uk_content::{data::savedata::Flag, prelude::Resource, resource::SaveDataPack};

use super::BnpConverter;

impl BnpConverter {
    pub fn handle_savedata(&self) -> Result<()> {
        let save_path = self.current_root.join("logs/savedata.yml");
        if save_path.exists() {
            log::debug!("Processing savedata log");
            let mut diff = Byml::from_text(fs::read_to_string(save_path)?)?.into_map()?;
            let base =
                self.get_from_master_sarc("Pack/Bootup.pack//GameData/savedataformat.ssarc")?;
            let mut base = SaveDataPack::from_binary(base).with_context(|| {
                "Failed to parse stock GameData/savedataformat.ssarc from Pack/Bootup.pack"
            })?;
            if let Some(data) = base.0.get_mut("game_data.sav") {
                if let Some(add) = diff.remove("add") {
                    let mut flags = Vec::new();
                    for flag in add.as_array()? {
                        let flag: Flag = flag.try_into().with_context(|| {
                            format!("Failed to parse savedata flag from BNP log: {flag:?}")
                        })?;
                        flags.push(flag);
                    }
                    data.flags.extend(flags);
                }
                if let Some(del) = diff.remove("del") {
                    for hash in del.into_array()?.into_iter() {
                        let hash = hash.as_i32().with_context(|| {
                            format!("Failed to parse savedata delete hash {hash:?} from BNP log")
                        })?;
                        if let Some(flag) = data.flags.iter_full_mut().find(|f| f.0.hash == hash) {
                            *flag.1 = true;
                        }
                    }
                    data.flags.delete();
                }
            }
            self.inject_into_sarc(
                "Pack/Bootup.pack//GameData/savedataformat.ssarc",
                base.into_binary(self.platform.into()),
                false,
            )?;
        }
        Ok(())
    }
}
