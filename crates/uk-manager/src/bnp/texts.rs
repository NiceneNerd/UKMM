use anyhow_ext::{Context, Result};
use fs_err as fs;
use roead::sarc::SarcWriter;
use rustc_hash::FxHashMap;
use smartstring::alias::String;
use uk_content::{constants::Language, message::*, prelude::Resource};

use super::BnpConverter;

pub(crate) type TextsLog = FxHashMap<Language, FxHashMap<String, FxHashMap<String, Entry>>>;

impl BnpConverter {
    pub fn handle_texts(&self) -> Result<()> {
        let texts_path = self.current_root.join("logs/texts.json");
        if texts_path.exists() {
            log::debug!("Processing texts log");
            let mut diff: TextsLog = serde_json::from_str(&fs::read_to_string(texts_path)?)?;
            if diff.is_empty() {
                log::debug!("Empty text diff, moving on");
                return Ok(());
            }
            let langs = diff.keys().copied().collect::<Vec<_>>();
            let lang = self.game_lang.nearest(&langs);
            let diff = diff.remove(lang).with_context(|| {
                format!(
                    "No match for {lang} in diff, which is weird. Options: {:?}",
                    langs
                )
            })?;
            let base = self
                .get_from_master_sarc(&format!(
                    "Pack/Bootup_{}.pack//Message/Msg_{}.product.ssarc",
                    self.game_lang, self.game_lang,
                ))
                .with_context(|| {
                    format!(
                        "Your language in UKMM's settings should be a language your dump has: \
                         failed to read the {lang} message pack",
                        lang = self.game_lang
                    )
                })?;
            let mut texts = MessagePack::from_binary(base).with_context(|| {
                format!(
                    "Failed to parse stock Message/Msg_{lang}.product.ssarc for language {lang}",
                    lang = self.game_lang
                )
            })?;
            for (file, diff) in diff {
                let msyt = texts
                    .0
                    .entry(file.trim_end_matches(".msyt").into())
                    .or_insert_with(|| {
                        Msyt {
                            entries: Default::default(),
                            msbt:    MsbtInfo {
                                group_count: diff.len() as u32,
                                atr1_unknown: Some(if file.contains("EventFlowMsg") {
                                    0
                                } else {
                                    4
                                }),
                                ato1: None,
                                tsy1: None,
                                nli1: None,
                            },
                        }
                    });
                msyt.entries
                    .extend(diff.into_iter().map(|(k, v)| (k.into(), v)));
            }
            let out = self
                .current_root
                .join(self.content)
                .join(self.game_lang.bootup_path().as_str());
            out.parent().iter().try_for_each(fs::create_dir_all)?;
            let mut sarc = SarcWriter::new(self.platform.into()).with_file(
                format!("Message/Msg_{}.product.ssarc", self.game_lang),
                roead::yaz0::compress(texts.into_binary(self.platform.into())),
            );
            fs::write(out, sarc.to_binary())?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn legacy_raw_text_controls_deserialize() {
        // BCML BNP text logs use Serde's externally tagged representation for raw controls.
        let json = r##"{
            "USen": {
                "StaticMsg/SpecialStatus.msyt": {
                    "AddLifePlus_Name": {
                        "contents": [
                            { "text": "Durability Up +" },
                            {
                                "control": {
                                    "kind": "raw",
                                    "two": {
                                        "one_field": [13, { "field_1": 0 }]
                                    }
                                }
                            }
                        ]
                    }
                }
            }
        }"##;

        let diff: TextsLog = serde_json::from_str(json).unwrap();
        let entry = diff
            .get(&Language::USen)
            .unwrap()
            .get("StaticMsg/SpecialStatus.msyt")
            .unwrap()
            .get("AddLifePlus_Name")
            .unwrap();
        assert_eq!(entry.contents.len(), 2);

        let value = serde_json::to_value(diff).unwrap();
        assert_eq!(
            value["USen"]["StaticMsg/SpecialStatus.msyt"]["AddLifePlus_Name"]["contents"][1]
                ["control"]["two"]["one_field"][1]["field_1"],
            0
        );
    }
}
