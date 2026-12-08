use std::{path::Path, sync::Arc};

use fs_err as fs;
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
        ResourceReader::from_zarchive(dump).expect("open the WUA dump from UKMM_TEST_DUMP")
    } else {
        ResourceReader::from_unpacked_dirs(
            Some(dump.join("content")),
            dump.join("aoc/0010")
                .exists()
                .then(|| dump.join("aoc/0010")),
            None::<&Path>,
            Endian::Big,
        )
        .expect("open the unpacked Wii U dump from UKMM_TEST_DUMP")
    };
    let reader = Arc::new(reader);

    let dir = tempfile::tempdir().expect("create temporary directory for the real-dump test");
    let source = dir.path().join("source");
    let actor_info_dir = source.join("content/Actor/Info");
    fs::create_dir_all(&actor_info_dir).expect("create fixture ActorInfo directory");
    let mod_file = actor_info_dir.join("ActorInfo.product.sbyml");
    fs::write(mod_file, MOD_ACTOR_INFO).expect("write fixture ActorInfo file");
    let mut meta = Meta::blank(ModPlatform::Specific(Endian::Big));
    meta.name = "Real Dump E2E Mod".into();
    let mod_path = ModPacker::new(&source, dir.path().join("mod.zip"), Some(meta), vec![
        reader.clone(),
    ])
    .expect("initialize real-dump mod packer")
    .pack()
    .expect("pack fixture mod against the real dump");

    let out = dir.path().join("deploy");
    let settings = Settings::load_from(&dir.path().join("config/settings.yml"));
    fs::create_dir_all(dir.path().join("config")).expect("create temporary config directory");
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
        settings.save().expect("save real-dump test settings");
    }
    let core = Manager::init_with(settings).expect("initialize manager with the real dump");
    core.with_mod_manager(|mods| {
        let id = mods
            .add(&mod_path, None)
            .expect("install packed fixture mod");
        mods.set_enabled(id.as_map_id(), true, None)
            .expect("enable packed fixture mod");
    });
    uk_app::apply_changes(&core, vec![], None).expect("apply fixture mod against the real dump");
    core.with_deploy_manager(|deploy| deploy.deploy())
        .expect("deploy the merged fixture mod");

    let data = fs::read(out.join("content/Actor/Info/ActorInfo.product.sbyml"))
        .expect("read deployed ActorInfo file");
    let merged = Byml::from_binary(decompress_if(&data)).expect("parse deployed ActorInfo BYML");
    let expected =
        Byml::from_binary(decompress_if(MOD_ACTOR_INFO)).expect("parse fixture ActorInfo BYML");
    assert_eq!(merged, expected);
}
