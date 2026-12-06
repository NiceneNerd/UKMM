use std::{path::Path, sync::Arc};

use roead::{byml::Byml, yaz0::decompress_if};
use uk_content::prelude::Endian;
use uk_manager::{
    core::Manager,
    mods::LookupMod,
    settings::{DeployConfig, DeployLayout, DeployMethod, PlatformSettings, Settings},
};
use uk_mod::{Meta, ModPlatform, pack::ModPacker};
use uk_reader::ResourceReader;

const MOD_ACTOR_INFO: &[u8] =
    include_bytes!("../../uk-content/test/Actor/ActorInfo.product.mod.sbyml");

#[test]
#[ignore = "requires UKMM_TEST_DUMP to point at a real unpacked dump or WUA"]
fn real_dump_pack_apply_deploy() {
    let dump = std::env::var_os("UKMM_TEST_DUMP").expect("UKMM_TEST_DUMP is required");
    let dump = Path::new(&dump);
    assert!(dump.exists(), "dump does not exist: {}", dump.display());
    let reader = if dump.is_file() {
        ResourceReader::from_zarchive(dump).unwrap()
    } else {
        ResourceReader::from_unpacked_dirs(
            Some(dump.join("content")),
            dump.join("aoc/0010")
                .exists()
                .then(|| dump.join("aoc/0010")),
            None::<&Path>,
            Endian::Big,
        )
        .unwrap()
    };
    let reader = Arc::new(reader);

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let mod_file = source.join("content/Actor/Info/ActorInfo.product.sbyml");
    std::fs::create_dir_all(mod_file.parent().unwrap()).unwrap();
    std::fs::write(mod_file, MOD_ACTOR_INFO).unwrap();
    let mut meta = Meta::blank(ModPlatform::Specific(Endian::Big));
    meta.name = "Real Dump E2E Mod".into();
    let mod_path = ModPacker::new(&source, dir.path().join("mod.zip"), Some(meta), vec![
        reader.clone(),
    ])
    .unwrap()
    .pack()
    .unwrap();

    let out = dir.path().join("deploy");
    let settings = Settings::load_from(&dir.path().join("config/settings.yml"));
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    {
        let mut settings = settings.write();
        settings.wiiu_config = Some(PlatformSettings {
            language: uk_content::constants::Language::USen,
            profile: "Default".into(),
            dump: reader,
            deploy_config: Some(DeployConfig {
                output: out.clone(),
                method: DeployMethod::Copy,
                auto: false,
                cemu_rules: false,
                executable: None,
                layout: DeployLayout::WithoutName,
            }),
        });
        settings.save().unwrap();
    }
    let core = Manager::init_with(settings).unwrap();
    core.with_mod_manager(|mods| {
        let id = mods.add(&mod_path, None).unwrap();
        mods.set_enabled(id.as_map_id(), true, None).unwrap();
    });
    uk_app::apply_changes(&core, vec![], None).unwrap();
    core.with_deploy_manager(|deploy| deploy.deploy()).unwrap();

    let data = std::fs::read(out.join("content/Actor/Info/ActorInfo.product.sbyml")).unwrap();
    let merged = Byml::from_binary(decompress_if(&data)).unwrap();
    let expected = Byml::from_binary(decompress_if(MOD_ACTOR_INFO)).unwrap();
    assert_eq!(merged, expected);
}
