use std::{path::Path, sync::Arc};

use fs_err as fs;
use roead::{byml::Byml, yaz0::decompress_if};
use uk_content::prelude::Endian;
use uk_manager::{
    core::Manager,
    mods::LookupMod,
    settings::{DeployConfig, DeployLayout, DeployMethod, Platform, PlatformSettings},
};
use uk_mod::{Meta, ModPlatform, pack::ModPacker};
use uk_reader::ResourceReader;
use uk_testkit::{DumpBuilder, FakeDump, ModBuilder};

const BASE_ACTOR_INFO: &[u8] =
    include_bytes!("../../uk-content/test/Actor/ActorInfo.product.sbyml");
const MOD_ACTOR_INFO: &[u8] =
    include_bytes!("../../uk-content/test/Actor/ActorInfo.product.mod.sbyml");

fn manager(dir: &Path, dump: &FakeDump, out: &Path) -> Manager {
    fs::create_dir_all(dir.join("config")).expect("create temporary config directory");
    let settings =
        uk_manager::settings::Settings::load_from(&dir.join("config").join("settings.yml"));
    {
        let mut settings = settings.write();
        settings.wiiu_config = Some(PlatformSettings {
            language: uk_content::constants::Language::USen,
            profile: "Default".into(),
            dump: dump.reader(),
            deploy_config: Some(DeployConfig {
                output: out.to_path_buf(),
                method: DeployMethod::Copy,
                auto: false,
                cemu_rules: false,
                executable: None,
                layout: DeployLayout::WithoutName,
            }),
        });
        settings.save().expect("save Wii U fixture settings");
    }
    Manager::init_with(settings).expect("initialize manager with Wii U fixture settings")
}

fn read_byml(path: &Path) -> Byml {
    let data = fs::read(path).expect("read ActorInfo BYML file");
    Byml::from_binary(decompress_if(&data)).expect("parse ActorInfo BYML")
}

#[test]
fn install_reorder_apply_deploy() {
    let dir = tempfile::tempdir().expect("create temporary Wii U test directory");
    let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big).build();
    let out = dir.path().join("deploy");
    let core = manager(dir.path(), &dump, &out);
    let mod_a = ModBuilder::new(dir.path().join("a"), "Manager E2E Mod A", Endian::Big)
        .with_file("content/Model/Test.bfres", b"from A".as_slice())
        .pack(dir.path().join("a.zip"), &dump);
    let mod_b = ModBuilder::new(dir.path().join("b"), "Manager E2E Mod B", Endian::Big)
        .with_file("content/Model/Test.bfres", b"from B".as_slice())
        .pack(dir.path().join("b.zip"), &dump);

    core.with_mod_manager(|mods| {
        let a = mods.add(&mod_a, None).expect("install mod A");
        let b = mods.add(&mod_b, None).expect("install mod B");
        mods.set_enabled(a.as_map_id(), true, None)
            .expect("enable mod A");
        mods.set_enabled(b.as_map_id(), true, None)
            .expect("enable mod B");
        let mut order = mods.all_mods().collect::<Vec<_>>();
        uk_app::move_selected(&mut order, std::slice::from_ref(&b), 0);
        mods.set_order(order.iter().map(|mod_| mod_.hash()).collect());
        mods.save().expect("save reordered mods");
    });

    uk_app::apply_changes(&core, vec![], None).expect("apply reordered mods");
    core.with_deploy_manager(|deploy| deploy.deploy())
        .expect("deploy reordered mods");
    let output = out.join("content/Model/Test.bfres");
    assert_eq!(fs::read(&output).expect("read deployed model"), b"from A");

    core.with_mod_manager(|mods| {
        let a = mods
            .all_mods()
            .find(|mod_| mod_.meta.name == "Manager E2E Mod A")
            .expect("find installed mod A");
        mods.set_enabled(a.as_map_id(), false, None)
            .expect("disable mod A");
    });
    uk_app::apply_changes(&core, vec![], None).expect("apply changes after disabling mod A");
    core.with_deploy_manager(|deploy| deploy.deploy())
        .expect("deploy after disabling mod A");
    assert_eq!(fs::read(output).expect("read redeployed model"), b"from B");
}

#[test]
fn session_install_reorder_apply_deploy() {
    let dir = tempfile::tempdir().expect("create temporary session test directory");
    let dump = DumpBuilder::new(dir.path().join("dump"), Endian::Big)
        .with_base_file("Actor/Info/ActorInfo.product.sbyml", BASE_ACTOR_INFO)
        .build();
    let out = dir.path().join("deploy");
    let core = Arc::new(manager(dir.path(), &dump, &out));
    let session = uk_app::Session::open(core.clone()).expect("open the test app session");
    let rx = session.subscribe();

    let mod_a = ModBuilder::new(dir.path().join("a"), "Session E2E Mod A", Endian::Big)
        .with_file("content/Model/Test.bfres", b"from A".as_slice())
        .pack(dir.path().join("a.zip"), &dump);
    let mod_b = ModBuilder::new(dir.path().join("b"), "Session E2E Mod B", Endian::Big)
        .with_file("content/Actor/Info/ActorInfo.product.sbyml", MOD_ACTOR_INFO)
        .pack(dir.path().join("b.zip"), &dump);
    let mut ids = vec![];
    for path in [mod_a, mod_b] {
        let events = run_job(&session, &rx, uk_app::Command::Open { path, meta: None });
        let candidate = events
            .iter()
            .find_map(|event| {
                match event {
                    uk_app::Event::Inspection(uk_app::Inspection::Ready(candidate)) => {
                        Some(candidate.clone())
                    }
                    _ => None,
                }
            })
            .expect("the mod is ready to install");
        let events = run_job(&session, &rx, uk_app::Command::Install(candidate));
        let id = events
            .iter()
            .find_map(|event| {
                match event {
                    uk_app::Event::Installed { id } => Some(*id),
                    _ => None,
                }
            })
            .expect("the mod was installed");
        ids.push(id);
    }

    run_job(&session, &rx, uk_app::Command::MoveTo {
        ids:   vec![ids[1]],
        index: 0,
    });
    let profile_path = core.settings().profile_dir().join("profile.yml");
    let profile_yaml = fs::read_to_string(profile_path).expect("read the saved test profile");
    let profile: uk_manager::mods::Profile =
        uk_util::yaml::from_str(&profile_yaml).expect("parse the saved test profile");
    assert_eq!(profile.load_order().clone(), vec![ids[1].0, ids[0].0]);

    run_job(&session, &rx, uk_app::Command::Apply);
    run_job(&session, &rx, uk_app::Command::Deploy);
    let actor_info = out.join("content/Actor/Info/ActorInfo.product.sbyml");
    assert_eq!(
        read_byml(&actor_info),
        read_byml(
            &dir.path()
                .join("b/content/Actor/Info/ActorInfo.product.sbyml")
        )
    );
    assert_eq!(
        fs::read(out.join("content/Model/Test.bfres")).expect("read deployed model"),
        b"from A"
    );

    run_job(&session, &rx, uk_app::Command::SetEnabled {
        ids:     vec![ids[1]],
        enabled: false,
    });
    run_job(&session, &rx, uk_app::Command::Remerge);
    run_job(&session, &rx, uk_app::Command::Deploy);
    assert!(
        !actor_info.exists(),
        "a full remerge must stage the disabled mod's deployed file for deletion"
    );
    assert!(out.join("content/Model/Test.bfres").exists());
}

#[test]
fn package_dump_install_apply_deploy() {
    let dir = tempfile::tempdir().expect("create temporary Switch test directory");
    let fixture = uk_testkit::switch::switch_packages(dir.path());
    let dump = Arc::new(
        ResourceReader::from_packages(
            &fixture.base_xci,
            vec![fixture.update_nsp.clone()],
            vec![fixture.dlc_nsp.clone()],
            &fixture.keys,
        )
        .expect("open the fixture Switch packages"),
    );
    let out = dir.path().join("deploy");
    fs::create_dir_all(dir.path().join("config")).expect("create temporary config directory");
    let settings =
        uk_manager::settings::Settings::load_from(&dir.path().join("config").join("settings.yml"));
    {
        let mut settings = settings.write();
        settings.current_mode = Platform::Switch;
        settings.switch_config = Some(PlatformSettings {
            language: uk_content::constants::Language::USen,
            profile: "Default".into(),
            dump: dump.clone(),
            deploy_config: Some(DeployConfig {
                output: out.clone(),
                method: DeployMethod::Copy,
                auto: false,
                cemu_rules: false,
                executable: None,
                layout: DeployLayout::WithoutName,
            }),
        });
        settings.save().expect("save Switch fixture settings");
    }
    let core =
        Manager::init_with(settings).expect("initialize manager with Switch fixture settings");

    let source = dir.path().join("mod");
    let actor_info_dir = source.join("01007EF00011E000/romfs/Actor/Info");
    fs::create_dir_all(&actor_info_dir).expect("create Switch mod ActorInfo directory");
    let actor_info = actor_info_dir.join("ActorInfo.product.sbyml");
    fs::write(&actor_info, MOD_ACTOR_INFO).expect("write fixture ActorInfo file");
    let mut meta = Meta::blank(ModPlatform::Specific(Endian::Little));
    meta.name = "Package E2E Mod".into();
    let mod_path = ModPacker::new(&source, dir.path().join("mod.zip"), Some(meta), vec![dump])
        .expect("initialize Switch mod packer")
        .pack()
        .expect("pack Switch fixture mod");

    core.with_mod_manager(|mods| {
        let id = mods
            .add(&mod_path, None)
            .expect("install Switch fixture mod");
        mods.set_enabled(id.as_map_id(), true, None)
            .expect("enable Switch fixture mod");
    });
    uk_app::apply_changes(&core, vec![], None).expect("apply Switch fixture mod");
    core.with_deploy_manager(|deploy| deploy.deploy())
        .expect("deploy Switch fixture mod");
    assert_eq!(
        read_byml(&out.join("01007EF00011E000/romfs/Actor/Info/ActorInfo.product.sbyml")),
        read_byml(&actor_info)
    );
}

fn run_job(
    session: &uk_app::Session,
    rx: &flume::Receiver<uk_app::Event>,
    cmd: uk_app::Command,
) -> Vec<uk_app::Event> {
    let job = session.dispatch(cmd);
    let mut events = vec![];
    loop {
        let event = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("session event");
        let done = matches!(&event, uk_app::Event::JobDone { job: j, .. } if *j == job);
        events.push(event);
        if done {
            break;
        }
    }
    assert!(
        events
            .iter()
            .any(|event| matches!(event, uk_app::Event::JobDone { result: Ok(()), .. })),
        "the job failed: {events:?}"
    );
    events
}
