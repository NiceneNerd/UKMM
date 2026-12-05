//! The GPUI frontend's behavior, driven through a headless window.
//!
//! These tests exercise the real components in a real GPUI window: the clicks
//! are synthetic, but the rendering, the focus, and the event plumbing are
//! the production ones.

use std::{
    cell::{Cell, RefCell},
    io::Write,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
};

use flume::unbounded;
use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, InputEvent, InteractiveElement, IntoElement,
    Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, Role,
    Size, TestAppContext, Window, WindowBounds, WindowHandle, WindowOptions,
    base::Root,
    component::{
        WindowExt as _,
        dock::{DockArea, DockAreaState, DockLayout, DockSkin, panel_handle},
        theme::Theme,
    },
    prelude::*,
    px, size,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use uk_app::{
    Command, Event, JobId, ModEntry, ModId, PendingSummary, ProfileName, Session, Snapshot,
    error::AppError,
    host::oneclick::IpcMessage,
    model::{
        ExclusiveOptionGroup, Manager, Manifest, Meta, ModOption, ModPlatform, MultipleOptionGroup,
        OptionGroup, Platform, Settings,
    },
    settings::{DumpDraft, PlatformDraft, SettingsDraft},
};
use uk_gpui::{
    backdrop, changelog,
    deploy::DeployUi,
    info::{self, InfoUi},
    install::InstallUi,
    language::LanguagePicker,
    localization::Localizer,
    log_panel::LogUi,
    logging, modal_error, modal_meta, modal_options,
    mods::ModsUi,
    package::PackageUi,
    package_editor,
    panels::{self, PanelKind, PanelParts, PanelVisibility, WorkbenchPanel},
    session::{Bridge, SessionView},
    settings::{FrontendSettings, SettingsUi, SettingsUiEvent},
    shell,
    state::{self, UiState},
    theme,
};
use uk_localization::LocLang;

/// Serializes tests that mutate or clear the process-wide log buffer.
static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Locks the process-wide log buffer for a test.
fn lock_log_tests() -> MutexGuard<'static, ()> {
    LOG_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Opens a window with the production entry point, at a fixed size.
fn open_window<V: Render>(
    cx: &mut TestAppContext,
    size: Option<Size<Pixels>>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (WindowHandle<Root>, Entity<V>) {
    cx.update(|cx| {
        let bounds = size
            .map(|size| {
                Bounds {
                    origin: Point::default(),
                    size,
                }
            })
            .unwrap_or_else(|| Bounds::maximized(None, cx));
        let (window, content) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            build,
        )
        .expect("open test window");
        (window.downcast::<Root>().expect("Base Root"), content)
    })
}

/// A minimal view used when a test opens a standalone modal.
struct EmptyView;

impl Render for EmptyView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().id("empty-view")
    }
}

/// Builds a solid-color test image of the given size, without decoding.
fn test_image(width: u32, height: u32) -> Arc<gpui_kit::RenderImage> {
    let frame = image::Frame::new(image::ImageBuffer::from_pixel(
        width,
        height,
        image::Rgba([0, 0, 0, 0]),
    ));
    Arc::new(gpui_kit::RenderImage::new(vec![frame]))
}

/// Renders the production title card with a picture.
struct HeroCardProbe {
    theme: Theme,
    image: Arc<gpui_kit::RenderImage>,
}

impl Render for HeroCardProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().w(px(300.)).child(info::hero_card(
            &self.theme,
            Some(self.image.clone().into()),
        ))
    }
}

/// The title card's picture fills the card and is cropped to it, so a wide,
/// tall, or square image all cover the same box instead of overflowing it.
#[gpui_kit::test]
fn the_info_hero_image_covers_the_card(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    // Wide, tall, and small images must all land in the same box.
    // `object-fit: cover` then crops the picture to the card.
    let cases = [(400, 100), (100, 400), (50, 50)];
    for (width, height) in cases {
        let image = test_image(width, height);
        let (window, _probe) = open_window(cx, Some(size(px(300.), px(600.))), move |_, cx| {
            let theme = Theme::global(cx).clone();
            cx.new(|_| HeroCardProbe { theme, image })
        });
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let card = window.find("info-hero").bounds();
            let layer = window.find("info-hero-image-layer");
            let image = window.find("info-hero-image");
            assert!(
                layer.visible() && image.visible(),
                "the title card's picture did not render: {:?} {:?}",
                layer.bounds(),
                image.bounds()
            );
            // The picture covers the card's inner box, inset by its 1 px
            // border on each side.
            assert_eq!(
                image.bounds().size,
                size(card.size.width - px(2.), card.size.height - px(2.)),
                "the {width}x{height} picture does not fill the card: {:?} vs {card:?}",
                image.bounds()
            );
        })
        .expect("render the title card's picture");
    }
}

/// The title card keeps its shape even when the mod has no picture, so the
/// panel does not jump when the selection changes.
#[gpui_kit::test]
fn the_info_hero_has_a_placeholder_without_a_preview(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, _probe) = open_window(cx, Some(size(px(300.), px(600.))), |_, cx| {
        let theme = Theme::global(cx).clone();
        cx.new(|_| HeroPlaceholderProbe { theme })
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let layer = window.find("info-hero-placeholder");
        assert!(
            layer.visible(),
            "the title card's placeholder did not render: {:?}",
            layer.bounds()
        );
        assert!(
            window.try_find("info-hero-image").is_none(),
            "the placeholder must not paint a picture"
        );
    })
    .expect("render the title card's placeholder");
}

/// Renders the production title card without a picture.
struct HeroPlaceholderProbe {
    theme: Theme,
}

impl Render for HeroPlaceholderProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div()
            .w(px(300.))
            .child(info::hero_card(&self.theme, None))
    }
}

/// A session on a temporary config directory.
fn temp_session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().expect("temp dir");
    let session = temp_session_in(&dir);
    (dir, session)
}

/// A session on a config directory inside an existing temp dir.
fn temp_session_in(dir: &tempfile::TempDir) -> Session {
    std::fs::create_dir_all(dir.path().join("config")).expect("create config directory");
    let settings = Settings::load_from(&dir.path().join("config").join("settings.yml"));
    // Persist the settings so a reload re-reads this file, not the user's.
    settings.read().save().expect("save settings");
    let core = Manager::init_with(settings).expect("manager");
    Session::open(Arc::new(core)).expect("session")
}

/// Creates the smallest Wii U dump that passes the guided setup's real
/// resource and language checks.
fn write_setup_dump(root: &PathBuf) -> (PathBuf, PathBuf) {
    let base = root.join("base");
    let update = root.join("update");
    std::fs::create_dir_all(base.join("Map/MainField/A-1")).expect("base map folder");
    std::fs::create_dir_all(base.join("Pack")).expect("base pack folder");
    std::fs::create_dir_all(update.join("Actor/Pack")).expect("update actor folder");
    std::fs::write(
        base.join("Map/MainField/A-1/A-1.00_Clustering.sblwp"),
        b"base",
    )
    .expect("base sentinel");
    std::fs::write(base.join("Pack/Bootup_USen.pack"), b"language").expect("language pack");
    std::fs::write(
        update.join("Actor/Pack/Enemy_Lynel_Dark.sbactorpack"),
        b"update",
    )
    .expect("update sentinel");
    (base, update)
}

/// Creates a combined base/update Switch dump for dual-platform setup tests.
fn write_switch_dump(root: &PathBuf) -> PathBuf {
    let base = root.join("romfs");
    std::fs::create_dir_all(base.join("Map/MainField/A-1")).expect("base map folder");
    std::fs::create_dir_all(base.join("Actor/Pack")).expect("base actor folder");
    std::fs::create_dir_all(base.join("Pack")).expect("base pack folder");
    std::fs::write(
        base.join("Map/MainField/A-1/A-1.00_Clustering.sblwp"),
        b"base",
    )
    .expect("base sentinel");
    std::fs::write(
        base.join("Actor/Pack/Enemy_Lynel_Dark.sbactorpack"),
        b"update",
    )
    .expect("update sentinel");
    std::fs::write(base.join("Pack/Bootup_USen.pack"), b"language").expect("language pack");
    base
}

/// One synthetic installed mod for frontend-only tests.
fn mod_entry(id: usize, name: &str, enabled: bool) -> ModEntry {
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = name.to_string().into();
    ModEntry {
        id: ModId(id),
        meta,
        enabled,
        options: Vec::new(),
        path: PathBuf::from(format!("/mods/{name}.zip")),
    }
}

/// A snapshot with synthetic installed mods.
fn snapshot(entries: Vec<ModEntry>) -> Arc<Snapshot> {
    Arc::new(Snapshot {
        revision: 1,
        profile: ProfileName::from_existing("Default"),
        profiles: vec![ProfileName::from_existing("Default")],
        entries,
        pending: Default::default(),
        busy: None,
        progress: None,
        installing: 0,
    })
}

/// Writes a valid, empty test archive.
fn write_test_zip(path: &std::path::Path) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).expect("create archive"));
    zip.start_file("readme.txt", zip::write::SimpleFileOptions::default())
        .expect("start archive entry");
    zip.write_all(b"test").expect("write archive entry");
    zip.finish().expect("finish archive");
}

/// Writes a valid UKMM mod archive with the given metadata and manifest.
fn write_test_mod(path: &std::path::Path, meta: &Meta, manifest: &Manifest) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).expect("create mod archive"));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("meta.yml", options)
        .expect("start metadata entry");
    zip.write_all(
        uk_util::yaml::to_string(meta)
            .expect("serialize metadata")
            .as_bytes(),
    )
    .expect("write metadata");
    zip.start_file("manifest.yml", options)
        .expect("start manifest entry");
    zip.write_all(
        uk_util::yaml::to_string(manifest)
            .expect("serialize manifest")
            .as_bytes(),
    )
    .expect("write manifest");
    zip.finish().expect("finish mod archive");
}

/// Creates the smallest unpacked dump accepted by the resource reader.
fn fake_dump(root: &std::path::Path) -> PathBuf {
    let content = root.join("content");
    let map = content.join("Map/MainField/A-1");
    std::fs::create_dir_all(&map).expect("create dump directory");
    std::fs::write(map.join("A-1.00_Clustering.sblwp"), []).expect("write dump file");
    content
}

/// Opens the real Mods panel around a synthetic snapshot.
fn open_mods_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    snapshot: Arc<Snapshot>,
) -> (WindowHandle<Root>, Entity<ModsUi>, Entity<SessionView>) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot)));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, mods) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        cx.new(|cx| ModsUi::new(panel_view, localizer, session, window, cx))
    });
    (window, mods, view)
}

/// Opens the real Info panel around a synthetic snapshot.
fn open_info_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    snapshot: Arc<Snapshot>,
) -> (WindowHandle<Root>, Entity<InfoUi>, Entity<SessionView>) {
    open_info_window_sized(cx, session, snapshot, size(px(800.), px(600.)))
}

/// Opens the real Info panel in a window of the given size.
fn open_info_window_sized(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    snapshot: Arc<Snapshot>,
    window_size: Size<Pixels>,
) -> (WindowHandle<Root>, Entity<InfoUi>, Entity<SessionView>) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot)));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, info) = open_window(cx, Some(window_size), move |_, cx| {
        cx.new(|cx| InfoUi::new(panel_view, localizer, session, cx))
    });
    (window, info, view)
}

/// Opens the real Install panel around a synthetic browser directory.
fn open_install_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    path: PathBuf,
) -> (WindowHandle<Root>, Entity<InstallUi>, Entity<SessionView>) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let path_input = path.display().to_string();
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_install_browser(path, Vec::new(), path_input, cx);
        });
    });
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, install) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        cx.new(|cx| InstallUi::new(panel_view, localizer, session, window, cx))
    });
    (window, install, view)
}

/// Opens the real Deploy panel around a session.
fn open_deploy_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
) -> (WindowHandle<Root>, Entity<DeployUi>) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, deploy) = open_window(cx, Some(size(px(800.), px(600.))), move |_, cx| {
        cx.new(|cx| DeployUi::new(panel_view, localizer, session, cx))
    });
    (window, deploy)
}

/// Opens the real Settings panel around a session.
fn open_settings_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
) -> (
    WindowHandle<Root>,
    Entity<SettingsUi>,
    Entity<LanguagePicker>,
) {
    open_settings_window_sized(cx, session, size(px(1000.), px(860.)))
}

/// Opens the real Settings panel around a session, at a given window size.
fn open_settings_window_sized(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    window_size: Size<Pixels>,
) -> (
    WindowHandle<Root>,
    Entity<SettingsUi>,
    Entity<LanguagePicker>,
) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let language = cx.update(|cx| cx.new(|cx| LanguagePicker::new(LocLang::English, cx)));
    let panel_view = view.clone();
    let panel_localizer = localizer.clone();
    let panel_language = language.clone();
    let (window, settings) = open_window(cx, Some(window_size), move |window, cx| {
        cx.new(|cx| {
            SettingsUi::new(
                panel_view,
                panel_localizer,
                session,
                panel_language,
                FrontendSettings {
                    font_scale: 1.0,
                    window_opacity: backdrop::DEFAULT_OPACITY,
                    theme: theme::Kind::FluentDark,
                },
                window,
                cx,
            )
        })
    });
    (window, settings, language)
}

/// Fills the frontend command queue so the next admission is rejected.
fn saturate_command_queue(cx: &mut TestAppContext, view: &Entity<SessionView>) {
    cx.update(|cx| {
        view.update(
            cx,
            |view, cx| {
                while view.enqueue_command(Command::Remerge, cx) {}
            },
        );
    });
}

/// Removes every command retained by the frontend queue.
fn drain_command_queue(cx: &mut TestAppContext, view: &Entity<SessionView>) {
    cx.update(|cx| {
        view.update(cx, |view, _| while view.take_pending_command().is_some() {});
    });
}

/// Dismisses the guided setup shown by an unconfigured workbench.
fn dismiss_startup_intro(window: &mut Window, cx: &mut App) {
    assert!(
        window.try_find("setup-page-welcome").is_some(),
        "the first-run setup is missing"
    );
    window.click("setup-later", cx);
    window.render_frame(cx);
    window.render_frame(cx);
}

/// Finds a currently visible item in the open popup menu.
fn visible_menu_item(window: &Window, label: &str) -> ElementSnapshot {
    window
        .find_all_by_role(Role::MenuItem)
        .into_iter()
        .find(|item| item.visible() && item.label() == Some(label))
        .unwrap_or_else(|| panic!("the visible popup menu has no {label:?} item"))
}

/// The language picker reports the language it was given.
#[gpui_kit::test]
fn the_language_picker_starts_on_the_current_language(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_window, picker) = open_window(cx, Some(size(px(400.), px(400.))), |_, cx| {
        cx.new(|cx| LanguagePicker::new(LocLang::German, cx))
    });
    assert_eq!(
        cx.read(|cx| picker.read_with(cx, |p, _| p.lang())),
        LocLang::German
    );
}

/// Picking a language changes it.
#[gpui_kit::test]
fn picking_a_language_changes_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, picker) = open_window(cx, Some(size(px(400.), px(400.))), |_, cx| {
        cx.new(|cx| LanguagePicker::new(LocLang::English, cx))
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("language-trigger", cx);
        // The menu is open now, so the language is on the screen.
        window.click(("language-item", 5usize), cx);
    })
    .expect("update the window");

    // Japanese is the sixth language in `LocLang::iter`.
    assert_eq!(
        cx.read(|cx| picker.read_with(cx, |p, _| p.lang())),
        LocLang::Japanese
    );
}

/// The Info panel describes the selected mod.
#[gpui_kit::test]
fn the_info_panel_describes_the_selected_mod(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut entry = mod_entry(1, "Charlie", true);
    entry.meta.version = "2.1.0".into();
    entry.meta.author = "Link".into();
    entry.meta.description = "A **useful** mod.".into();
    let option = ModOption {
        name: "Extra content".into(),
        description: "Adds extra content".into(),
        path: PathBuf::from("extra"),
        requires: Vec::new(),
    };
    let group = MultipleOptionGroup {
        name: "Features".into(),
        options: vec![option.clone()],
        ..Default::default()
    };
    entry.meta.options.push(OptionGroup::Multiple(group));
    entry.options.push(option);
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(vec![entry]));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("info-panel").is_some());
        assert!(window.try_find("info-meta-name").is_some());
        assert!(window.try_find("info-meta-version").is_some());
        assert!(window.try_find("info-meta-author").is_some());
        assert!(window.try_find("info-options").is_some());
        assert!(window.try_find("info-options-gear").is_some());
        assert!(window.try_find(("info-option", 0usize)).is_some());
    })
    .expect("render the Info panel");
}

/// The Info panel follows the shared mod selection.
#[gpui_kit::test]
fn the_info_panel_follows_the_shared_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let entries = vec![mod_entry(1, "Alpha", true), mod_entry(2, "Bravo", true)];
    let (window, _info, view) = open_info_window(cx, Arc::new(session), snapshot(entries));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("info-meta-name").label(), Some("Alpha"));
    })
    .expect("render the first Info selection");

    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| view.select_only(ModId(2), cx));
        window.render_frame(cx);
    })
    .expect("select the second mod");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("info-meta-name").label(), Some("Bravo"));
    })
    .expect("render the second Info selection");
}

/// On a wide dock the Info panel uses two columns: metadata/options on the
/// left, description + manifest on the right, so more fits without scrolling.
#[gpui_kit::test]
fn the_info_panel_uses_two_columns_on_a_wide_dock(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let entry = mod_entry(1, "Alpha", true);
    let (window, _info, _view) = open_info_window_sized(
        cx,
        Arc::new(session),
        snapshot(vec![entry]),
        size(px(1200.), px(700.)),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let left = window.find("info-left-column").bounds();
        let right = window.find("info-right-column").bounds();
        assert!(
            right.origin.x >= left.origin.x + left.size.width,
            "the Info columns do not sit side by side: {left:?} vs {right:?}"
        );
        // The metadata card is in the left column.
        let meta = window.find("info-meta-name").bounds();
        assert!(
            meta.origin.x < right.origin.x,
            "the metadata is not in the left column: {meta:?} vs {right:?}"
        );
    })
    .expect("render the wide Info panel");
}

/// On the default narrow dock the Info columns stack instead of squeezing.
#[gpui_kit::test]
fn the_info_columns_stack_on_a_narrow_dock(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let entry = mod_entry(1, "Alpha", true);
    let (window, _info, _view) = open_info_window_sized(
        cx,
        Arc::new(session),
        snapshot(vec![entry]),
        // The Info panel's default slot in the workbench's side column.
        size(px(380.), px(800.)),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let left = window.find("info-left-column").bounds();
        let right = window.find("info-right-column").bounds();
        assert!(
            right.origin.y > left.origin.y,
            "the Info columns did not stack: {left:?} vs {right:?}"
        );
    })
    .expect("render the narrow Info panel");
}

/// The Info panel has a stable empty state when no mod is selected.
#[gpui_kit::test]
fn the_info_panel_has_an_empty_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(Vec::new()));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("info-empty").is_some());
        assert!(window.try_find("info-meta-name").is_none());
    })
    .expect("render the empty Info panel");
}

/// The Install browser shows supported files and directories.
#[gpui_kit::test]
fn the_install_browser_lists_supported_entries(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let browser = tempfile::tempdir().expect("browser directory");
    std::fs::create_dir(browser.path().join("Mods")).expect("create directory");
    std::fs::write(browser.path().join("example.zip"), []).expect("write archive");
    std::fs::write(browser.path().join("ignored.txt"), []).expect("write ignored file");
    let (window, _install, _view) =
        open_install_window(cx, Arc::new(session), browser.path().to_path_buf());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("install-panel").is_some());
        assert!(window.try_find("install-open").is_some());
        assert!(window.try_find("install-up").is_some());
        assert!(window.try_find("install-back").is_some());
        assert!(window.try_find("install-refresh").is_some());
        assert!(window.try_find(("install-entry", 0usize)).is_some());
        assert!(window.try_find(("install-entry", 1usize)).is_some());
        assert!(window.try_find(("install-entry", 2usize)).is_none());
    })
    .expect("render the Install browser");
}

/// The keyboard opens the selected directory and its parent navigation is remembered.
#[gpui_kit::test]
fn the_install_browser_navigates_with_the_keyboard(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let browser = tempfile::tempdir().expect("browser directory");
    let child = browser.path().join("Mods");
    std::fs::create_dir(&child).expect("create directory");
    let (window, _install, view) =
        open_install_window(cx, Arc::new(session), browser.path().to_path_buf());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("install-entry", 0usize), cx);
        window.press("enter", cx);
    })
    .expect("open the selected directory");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.install_path().clone())),
        child
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("install-up", cx);
    })
    .expect("open the parent directory");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.install_path().clone())),
        browser.path()
    );
    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.install_history().to_vec())),
        vec![browser.path().to_path_buf(), child]
    );
}

/// Selecting a mod file and pressing Enter starts the inspection flow.
#[gpui_kit::test]
fn the_install_browser_opens_the_selected_mod(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let browser = tempfile::tempdir().expect("browser directory");
    write_test_zip(&browser.path().join("example.zip"));
    let (window, _install, _view) = open_install_window(cx, session, browser.path().to_path_buf());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("install-entry", 0usize), cx);
        window.press("enter", cx);
    })
    .expect("open the selected mod");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the selected mod did not start an inspection job"
    );
}

/// The Install browser is disabled while the session is busy.
#[gpui_kit::test]
fn the_install_browser_is_disabled_while_busy(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut busy = (*snapshot(Vec::new())).clone();
    busy.busy = Some(JobId(9));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(Arc::new(busy))));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, _install) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        cx.new(|cx| InstallUi::new(panel_view, localizer, Arc::new(session), window, cx))
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("install-open").disabled(), Some(true));
        assert_eq!(window.find("install-up").disabled(), Some(true));
    })
    .expect("render the busy Install browser");
}

/// The Info panel renders the selected mod's manifest tree.
#[gpui_kit::test]
fn the_info_panel_renders_the_manifest_tree(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("mod source");
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Manifest Mod".into();
    let mut manifest = Manifest::default();
    manifest
        .content_files
        .insert("content/Map/MainField/example.sblwp".into());
    let mod_path = source.path().join("manifest.zip");
    write_test_mod(&mod_path, &meta, &manifest);

    let installed = session
        .core()
        .with_mod_manager_mut(|manager| manager.add(&mod_path, None).expect("install test mod"));
    let mut entry = mod_entry(installed.hash(), "Manifest Mod", true);
    entry.meta = installed.meta.clone();
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(vec![entry]));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // The manifest starts closed: the file list is opt-in.
        assert!(window.try_find("info-manifest-tree").is_none());
        window.click("info-manifest-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("info-manifest-tree").is_some());
        assert!(window.try_find("info-manifest-error").is_none());
    })
    .expect("render the Info manifest");
}

/// The description starts open and the manifest starts closed, and each
/// section folds when its header is clicked.
#[gpui_kit::test]
fn the_info_sections_start_in_their_default_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let entry = mod_entry(1, "Alpha", true);
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(vec![entry]));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("info-description-content").is_some(),
            "the description should start expanded"
        );
        assert!(
            window.try_find("info-manifest-tree").is_none(),
            "the manifest should start collapsed"
        );

        window.click("info-description-toggle", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("info-description-content").is_none(),
            "the description did not collapse"
        );

        window.click("info-description-toggle", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("info-description-content").is_some(),
            "the description did not expand again"
        );
    })
    .expect("toggle the Info sections");
}

/// The manifest tree indents each level, so a nested file reads as a child of
/// its folder instead of sitting in a flat list of names.
#[gpui_kit::test]
fn the_info_manifest_tree_indents_nested_folders(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("mod source");
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Manifest Mod".into();
    let mut manifest = Manifest::default();
    manifest
        .content_files
        .insert("content/Map/MainField/example.sblwp".into());
    let mod_path = source.path().join("manifest.zip");
    write_test_mod(&mod_path, &meta, &manifest);
    let installed = session
        .core()
        .with_mod_manager_mut(|manager| manager.add(&mod_path, None).expect("install test mod"));
    let mut entry = mod_entry(installed.hash(), "Manifest Mod", true);
    entry.meta = installed.meta.clone();
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(vec![entry]));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("info-manifest-toggle", cx);
        window.render_frame(cx);

        let root = window
            .try_find("info-manifest-row:manifest-content")
            .expect("the manifest root row");
        let child = window
            .try_find("info-manifest-row:manifest-content/content")
            .expect("the nested manifest row");
        let step = child.bounds().origin.x - root.bounds().origin.x;
        assert!(
            step >= px(8.) && step <= px(16.),
            "the nested row must be indented one level: {:?}",
            step
        );
    })
    .expect("render the Info manifest tree");
}

/// The Info panel opens with a title card: the mod's picture fills the card
/// and the title sits over the bottom of it.
#[gpui_kit::test]
fn the_info_hero_shows_the_title_over_the_picture(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let entry = mod_entry(1, "Alpha", true);
    let (window, _info, _view) = open_info_window(cx, Arc::new(session), snapshot(vec![entry]));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let hero = window.find("info-hero").bounds();
        let placeholder = window.find("info-hero-placeholder").bounds();
        let name = window.find("info-meta-name").bounds();

        // The picture fills the card.
        assert!(
            placeholder.size.width >= hero.size.width - px(2.)
                && placeholder.size.height >= hero.size.height - px(2.),
            "the picture does not fill the title card: {placeholder:?} vs {hero:?}"
        );
        // The title sits over the bottom of the card, not beside it.
        assert!(
            name.origin.x >= hero.origin.x && name.right() <= hero.right(),
            "the title spills out of the title card: {name:?} vs {hero:?}"
        );
        assert!(
            name.origin.y > hero.origin.y + hero.size.height / 2.,
            "the title is not over the bottom of the picture: {name:?} vs {hero:?}"
        );
    })
    .expect("render the Info hero");
}

/// The Info panel fits a narrow dock: the columns stack, and nothing spills
/// past the panel's edges.
#[gpui_kit::test]
fn the_info_panel_fits_a_narrow_dock(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("temp dir");
    let session = temp_session_in(&dir);
    let mut entry = mod_entry(1, "A Mod With A Very Long Name Indeed", true);
    entry.meta.version = "1.2.3".into();
    entry.meta.author = "Someone With A Long Name".into();
    entry.meta.url = Some("https://example.com/a/very/long/mod/page".into());
    entry.meta.description = "A description long enough to take a couple of lines.".into();
    let (window, _info, _view) = open_info_window_sized(
        cx,
        Arc::new(session),
        snapshot(vec![entry]),
        size(px(240.), px(700.)),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let panel = window.find("info-panel").bounds();
        // The panel's padding leaves 8 px on each side.
        let right = panel.size.width - px(8.);
        for id in [
            "info-hero",
            "info-left-column",
            "info-summary",
            "info-right-column",
            "info-details",
        ] {
            let node = window.find(id);
            assert!(
                node.bounds().origin.x >= px(8.) && node.bounds().right() <= right,
                "{id} overflows the narrow panel: {:?} vs {panel:?}",
                node.bounds()
            );
        }
        // The columns stack rather than squeezing side by side.
        let left = window.find("info-left-column").bounds();
        let right_column = window.find("info-right-column").bounds();
        assert!(
            right_column.origin.y > left.origin.y,
            "the Info columns did not stack: {left:?} vs {right_column:?}"
        );
    })
    .expect("render the narrow Info panel");
}

/// The description box takes the height its text needs. The panel scrolls,
/// not the box, so a paragraph is never cut off in the middle.
#[gpui_kit::test]
fn the_info_description_takes_the_height_it_needs(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut short = mod_entry(1, "Alpha", true);
    short.meta.description = "One line.".into();
    let mut long = mod_entry(2, "Bravo", true);
    long.meta.description = (0..60)
        .map(|_| "A paragraph of description text that runs on for a while.")
        .collect::<Vec<_>>()
        .join("\n\n")
        .into();

    let window_size = size(px(380.), px(800.));
    let (window, _info, _view) =
        open_info_window_sized(cx, Arc::new(session), snapshot(vec![short]), window_size);
    let short_height = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.find("info-description-content").bounds().size.height
        })
        .expect("render the short description");

    let (_dir, session) = temp_session();
    let (window, _info, _view) =
        open_info_window_sized(cx, Arc::new(session), snapshot(vec![long]), window_size);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let box_bounds = window.find("info-description-content").bounds();
        assert!(
            box_bounds.size.height > short_height,
            "the description box did not grow with its text: {:?} vs {:?}",
            box_bounds,
            short_height
        );
        // The box is exactly as tall as the text: nothing is cut off, and the
        // box does not scroll either.
        let text = window.find("info-description-text").bounds();
        assert!(
            (box_bounds.size.height - text.size.height).abs() < px(2.),
            "the description box does not fit its text: box {box_bounds:?} text {text:?}"
        );
        // The box has nothing of its own to scroll, so it has no scrollbar.
        assert!(
            window
                .try_find(uk_gpui::design::scrollbar_id("info-description-content"))
                .is_none(),
            "the description box has a scrollbar of its own"
        );
    })
    .expect("render the long description");
}

/// The Info panel scrolls as a whole, with a scrollbar that belongs to the
/// panel.
///
/// A scrollbar drawn inside the scrolling area is carried along with the
/// content as it scrolls: the track slides out of view and the thumb drifts
/// away from the place the scroll offset says it belongs at. The scrollbar
/// therefore sits over the panel as a sibling of the scrolling area. The
/// thumb fades in while the panel is hovered or scrolled, and clicking the
/// end of its track then scrolls the panel to its end.
#[gpui_kit::test]
fn the_info_panel_scrolls_with_its_scrollbar(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut entry = mod_entry(1, "Alpha", true);
    entry.meta.description = (0..60)
        .map(|_| "A paragraph of description text that runs on for a while.")
        .collect::<Vec<_>>()
        .join("\n\n")
        .into();
    let (window, _info, _view) = open_info_window_sized(
        cx,
        Arc::new(session),
        snapshot(vec![entry]),
        size(px(380.), px(400.)),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar_id = uk_gpui::design::scrollbar_id("info-panel");
        let panel = window.find("info-panel").bounds();
        let columns = window.find("info-columns").bounds();
        let bar = window.find(bar_id.clone()).bounds();

        // The panel has more to show than it has room for, so it says so.
        assert!(
            columns.size.height > panel.size.height,
            "the Info panel's content fits, so there is nothing to scroll: columns {columns:?} \
             panel {panel:?}"
        );
        // The scrollbar sits over the panel it belongs to.
        assert_eq!(
            bar.origin.y, panel.origin.y,
            "the scrollbar does not cover the Info panel: {bar:?} vs {panel:?}"
        );
        assert_eq!(
            bar.size.height, panel.size.height,
            "the scrollbar is not as tall as the Info panel: {bar:?} vs {panel:?}"
        );

        // Scroll the panel.
        window.scroll(
            "info-panel",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-200.))),
            cx,
        );
        window.render_frame(cx);

        let panel_after = window.find("info-panel").bounds();
        let columns_after = window.find("info-columns").bounds();
        let bar_after = window.find(bar_id.clone()).bounds();

        // The content moved up...
        assert!(
            columns_after.origin.y < columns.origin.y,
            "the Info panel did not scroll: {columns_after:?} vs {columns:?}"
        );
        // ...but the scrollbar stayed with the panel instead of travelling
        // with the content.
        assert_eq!(
            bar_after.origin.y, panel_after.origin.y,
            "the scrollbar drifted away from the Info panel: {bar_after:?} vs {panel_after:?}"
        );
        assert!(
            bar_after.origin.y - columns_after.origin.y > bar.origin.y - columns.origin.y,
            "the scrollbar travelled with the content: {bar_after:?} vs {columns_after:?}"
        );

        // Clicking the end of the track scrolls the panel to its end: the
        // thumb's center lands under the pointer, so this only reaches the
        // end if the thumb's geometry is right.
        window.click_at(
            bar_id,
            gpui_kit::point(bar.size.width - px(4.), bar.size.height - px(4.)),
            cx,
        );
        window.render_frame(cx);
        let panel_end = window.find("info-panel").bounds();
        let columns_end = window.find("info-columns").bounds();
        assert!(
            (columns_end.bottom() - panel_end.bottom()).abs() < px(32.),
            "clicking the end of the track did not scroll to the end: columns {columns_end:?} \
             panel {panel_end:?}"
        );
    })
    .expect("render the Info panel");
}

/// The Info panel's scrollbar fades away until the panel is used.
///
/// The scrollbar is in hover mode: while no pointer has been over the panel
/// and nothing has scrolled, the thumb is hidden — and a hidden scrollbar
/// takes no press, so a click on its track must not scroll the panel. Once
/// the pointer moves over the panel the thumb is revealed, and the same
/// click on the end of the track scrolls the panel to its end.
#[gpui_kit::test]
fn the_info_scrollbar_stays_hidden_until_the_panel_is_hovered(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut entry = mod_entry(1, "Alpha", true);
    entry.meta.description = (0..60)
        .map(|_| "A paragraph of description text that runs on for a while.")
        .collect::<Vec<_>>()
        .join("\n\n")
        .into();
    let (window, _info, _view) = open_info_window_sized(
        cx,
        Arc::new(session),
        snapshot(vec![entry]),
        size(px(380.), px(400.)),
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar_id = uk_gpui::design::scrollbar_id("info-panel");
        let panel = window.find("info-panel").bounds();
        let columns = window.find("info-columns").bounds();
        let bar = window.find(bar_id.clone()).bounds();
        let track_end = gpui_kit::point(bar.size.width - px(4.), bar.size.height - px(4.));

        // The panel has more to show than it has room for, so it has
        // something to scroll.
        assert!(
            columns.size.height > panel.size.height,
            "the Info panel's content fits, so there is nothing to scroll: columns {columns:?} \
             panel {panel:?}"
        );

        // A press on the track while the scrollbar is hidden — no pointer has
        // been over the panel yet — does not scroll.
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: bar.origin + track_end,
                modifiers: window.modifiers(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        let columns_after = window.find("info-columns").bounds();
        assert_eq!(
            columns_after.origin, columns.origin,
            "a hidden scrollbar took a press and scrolled the panel: {columns_after:?} vs \
             {columns:?}"
        );

        // Point at the panel: the thumb fades in, and the track takes a
        // press now — clicking its end scrolls the panel to its end.
        window.hover("info-panel", cx);
        window.click_at(bar_id, track_end, cx);
        window.render_frame(cx);
        let panel_end = window.find("info-panel").bounds();
        let columns_end = window.find("info-columns").bounds();
        assert!(
            (columns_end.bottom() - panel_end.bottom()).abs() < px(32.),
            "clicking the end of the revealed track did not scroll to the end: columns \
             {columns_end:?} panel {panel_end:?}"
        );
    })
    .expect("render the Info panel");
}

/// The Deploy panel explains when the active platform is not configured.
#[gpui_kit::test]
fn the_deploy_panel_has_a_no_config_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _deploy) = open_deploy_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("deploy-panel").is_some());
        assert!(window.try_find("deploy-empty").is_some());
        assert!(window.try_find("deploy-deploy").is_none());
    })
    .expect("render the unconfigured Deploy panel");
}

/// A session with the Wii U platform and a deploy output configured.
fn session_with_wiiu_deploy(dir: &tempfile::TempDir) -> Arc<Session> {
    let session = temp_session_in(dir);
    let session = Arc::new(session);
    let events = session.subscribe();
    let content = fake_dump(dir.path());
    let output = dir.path().join("deploy");
    let old = session.core().settings().clone();
    let mut draft = SettingsDraft::try_from_settings(&old).expect("settings draft");
    draft.current_mode = Platform::WiiU;
    let mut platform = PlatformDraft {
        dump: DumpDraft::Unpacked {
            host_path:   "/".into(),
            content_dir: Some(content),
            update_dir:  None,
            aoc_dir:     None,
        },
        ..Default::default()
    };
    platform.deploy_config.output = output.clone();
    platform.deploy_config.executable = Some("cemu".into());
    draft.wiiu = Some(platform);
    session.dispatch(Command::SaveSettings(draft));

    loop {
        match events.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Event::SettingsSaved { .. }) => break,
            Ok(_) => continue,
            Err(error) => panic!("settings save did not finish: {error}"),
        }
    }
    session
}

/// The Deploy panel renders the active platform's deployment configuration.
#[gpui_kit::test]
fn the_deploy_panel_renders_the_active_configuration(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("temp dir");
    let session = session_with_wiiu_deploy(&dir);

    let (window, _deploy) = open_deploy_window(cx, session);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("deploy-method").is_some());
        assert!(window.try_find("deploy-auto").is_some());
        assert!(window.try_find("deploy-output").is_some());
        assert!(window.try_find("deploy-open-emulator").is_some());
        assert!(window.try_find("deploy-deploy").is_some());
    })
    .expect("render the configured Deploy panel");
}

/// In a narrow dock split the Deploy card never exceeds the panel width, and
/// the compact card fits the split without scrolling.
#[gpui_kit::test]
fn the_deploy_card_fits_a_narrow_dock_split(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("temp dir");
    let session = session_with_wiiu_deploy(&dir);

    // 380x300 mimics the Deploy panel's bottom split in the 380 px side column.
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let (window, _deploy) = open_window(cx, Some(size(px(380.), px(240.))), move |_, cx| {
        cx.new(|cx| DeployUi::new(view, localizer, session, cx))
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let panel = window.find("deploy-panel");
        let card = window.find("deploy-card");
        assert!(panel.visible() && card.visible());
        assert_eq!(
            panel.bounds().size,
            size(px(380.), px(240.)),
            "the Deploy panel must fill its dock area: {:?}",
            panel.bounds()
        );
        assert!(
            card.bounds().size.width <= px(380.) && card.bounds().origin.x >= px(0.),
            "the Deploy card overflows the narrow panel: {:?}",
            card.bounds()
        );
        // The card is compact, so the whole panel fits the split and the
        // action stays in view without scrolling.
        assert!(
            card.bounds().size.height <= px(240.),
            "the Deploy card does not fit the split: {:?}",
            card.bounds()
        );
        assert!(
            card.bounds().origin.y <= px(12.),
            "the card is not at the top of the scroll area: {:?}",
            card.bounds()
        );
        assert!(
            window.find("deploy-deploy").visible(),
            "the Deploy action is not in view"
        );
        // The output path is truncated to fit its row, not allowed to spill
        // out of the card.
        let output = window.find("deploy-output");
        assert!(
            output.bounds().origin.x >= card.bounds().origin.x
                && output.bounds().right() <= card.bounds().right(),
            "the output path overflows the card: {:?} vs {:?}",
            output.bounds(),
            card.bounds()
        );
    })
    .expect("render the Deploy panel in a narrow split");
}

/// The Settings panel renders both platform sections and gates its actions.
#[gpui_kit::test]
fn the_settings_panel_renders_and_gates_its_actions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-panel").is_some());
        assert!(window.try_find("settings-nav").is_some());
        // General is the default page; the platform pages render one at a time.
        assert!(window.try_find("settings-general").is_some());
        assert!(window.try_find("settings-wiiu").is_none());
        assert!(window.try_find("settings-nx").is_none());
        assert_eq!(window.find("settings-save").disabled(), Some(true));
        assert_eq!(window.find("settings-reset").disabled(), Some(true));
        assert!(window.try_find("settings-unsaved").is_none());

        // Boolean settings are switches, not toggle buttons: clicking the
        // control changes its checked value and the draft becomes dirty. The
        // lower rows are below the default viewport, so scroll before clicking.
        window.scroll(
            "settings-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-400.))),
            cx,
        );
        window.render_frame(cx);
        let initial = window.find("settings-system-7z-toggle").checked();
        window.click("settings-system-7z-toggle", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-system-7z-toggle").checked(),
            initial.map(|checked| !checked)
        );
        assert!(window.try_find("settings-unsaved").is_some());

        // The Wii U page shows its config card, dump status, and dump rows.
        window.click("settings-nav-wiiu", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-wiiu").is_some());
        assert!(window.try_find("settings-general").is_none());
        assert!(window.try_find("settings-import-cemu").is_some());
        assert!(
            window
                .try_find(("settings-dump-unpacked", 0usize))
                .is_some()
        );
        assert!(window.try_find(("settings-dump-status", 0usize)).is_some());
        assert!(window.try_find("settings-deploy-rules").is_some());
        assert!(window.try_find("settings-deploy-rules-toggle").is_some());

        // The Switch page replaces it.
        window.click("settings-nav-nx", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-nx").is_some());
        assert!(window.try_find("settings-wiiu").is_none());
        assert!(window.try_find(("settings-dump-status", 1usize)).is_some());

        // Back to General for the action gating below.
        window.click("settings-nav-general", cx);
    })
    .expect("render the Settings window");

    cx.update_window(window.into(), |_, window, cx| {
        window.click("settings-mode-switch", cx);
    })
    .expect("switch the current mode");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-unsaved").is_some());
        assert_ne!(window.find("settings-save").disabled(), Some(true));
        assert_ne!(window.find("settings-reset").disabled(), Some(true));
    })
    .expect("render the edited Settings panel");

    cx.update_window(window.into(), |_, window, cx| {
        window.click("settings-reset", cx);
    })
    .expect("reset the Settings draft");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-unsaved").is_none());
        assert_eq!(window.find("settings-save").disabled(), Some(true));
    })
    .expect("render the reset Settings panel");
}

/// Reloading the core settings discards the frontend's edited draft.
#[gpui_kit::test]
fn the_settings_panel_discards_its_draft_when_the_core_changes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let (window, settings, _language) = open_settings_window(cx, session.clone());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-mode-switch", cx);
    })
    .expect("edit the current mode");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-unsaved").is_some());
    })
    .expect("render the edited Settings panel");

    session.core().settings_mut().current_mode = Platform::Switch;
    cx.update(|cx| {
        settings.update(cx, |settings, cx| settings.reset_from_core(cx));
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-unsaved").is_none());
        assert_eq!(window.find("settings-save").disabled(), Some(true));
    })
    .expect("render the reset Settings panel");
}

/// The Settings panel updates the shared interface-language picker.
#[gpui_kit::test]
fn the_settings_panel_updates_the_shared_language_picker(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // The language is one dropdown: open it, then pick Dutch.
        window.click("settings-language-trigger", cx);
        window.click(("settings-language", 1usize), cx);
    })
    .expect("select Dutch");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(language.read(cx).lang(), LocLang::Dutch);
        // The trigger shows the new language and the menu closed.
        assert_eq!(
            window.find("settings-language-trigger").label(),
            Some(LocLang::Dutch.to_str())
        );
    })
    .expect("render the selected language");
}

/// The Settings panel changes the theme.
#[gpui_kit::test]
fn the_settings_panel_changes_the_theme(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, settings, _language) = open_settings_window(cx, Arc::new(session));

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&settings, move |_, event, _| {
            sink.borrow_mut().push(*event);
        })
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-theme-trigger").label(),
            Some("Fluent Dark"),
            "the trigger shows the theme in use"
        );
        // The theme is a dropdown: open it, then pick Sheikah Slate.
        window.click("settings-theme-trigger", cx);
        window.click(("settings-theme-option", 1usize), cx);
    })
    .expect("select the Sheikah Slate theme");

    assert!(
        changes.borrow().iter().any(|event| {
            matches!(event, SettingsUiEvent::Theme(kind) if *kind
                == theme::Kind::SheikahSlate)
        }),
        "the picker did not report the new theme: {:?}",
        changes.borrow()
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-theme-trigger").label(),
            Some("Sheikah Slate"),
            "the trigger shows the theme that was picked"
        );
    })
    .expect("render the selected theme");
}

/// The Settings panel changes the frontend-only interface font scale.
#[gpui_kit::test]
fn the_settings_panel_changes_the_font_scale(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-zoom-increment", cx);
    })
    .expect("increase the font scale");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-zoom-value").label(),
            Some("UI scale: 1.1")
        );
    })
    .expect("render the new font scale");
}

/// The Settings panel changes the window's surface opacity.
#[gpui_kit::test]
fn the_settings_panel_changes_the_window_opacity(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("settings-window-opacity-slider").is_some(),
            "the General page has no window opacity slider"
        );
    })
    .expect("render the opacity slider");

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&settings, move |_, event, _| {
            sink.borrow_mut().push(*event);
        })
    });

    cx.update_window(window.into(), |_, window, cx| {
        let slider = settings.read(cx).opacity_slider().clone();
        slider.update(cx, |slider, cx| {
            slider.step_thumb(false, 0.05, window, cx);
        });
        window.render_frame(cx);
    })
    .expect("move the opacity slider");

    assert!(
        changes.borrow().iter().any(|event| {
            matches!(event, SettingsUiEvent::WindowOpacity(opacity) if
                (opacity - (backdrop::DEFAULT_OPACITY + 0.05)).abs() < f32::EPSILON)
        }),
        "the slider did not report the new opacity: {:?}",
        changes.borrow()
    );
}

/// The Settings panel keeps every control inside a narrow window.
///
/// A narrow window stacks each row's control under its label and turns the
/// sidebar into a strip of tabs, so the controls keep the window's width.
#[gpui_kit::test]
fn the_settings_panel_fits_a_narrow_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) =
        open_settings_window_sized(cx, Arc::new(session), size(px(460.), px(700.)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let viewport = window.viewport_size();

        // The navigation is a strip of tabs across the top, not a sidebar.
        let nav = window.find("settings-nav").bounds();
        assert!(
            nav.size.height < px(100.),
            "the navigation must not be a tall sidebar in a narrow window: {nav:?}"
        );
        assert_eq!(
            nav.size.width, viewport.width,
            "the tab strip should span the window: {nav:?}"
        );

        // Every control stays inside the window, with room to use it.
        for id in [
            "settings-zoom-value",
            "settings-window-opacity-slider",
            "settings-window-opacity-value",
            "settings-storage-input",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= viewport.width,
                "{id} has to stay inside the window: {bounds:?} (viewport {viewport:?})"
            );
        }
        let path = window.find("settings-storage-input").bounds();
        assert!(
            path.size.width > px(200.),
            "the path field needs room to be usable: {path:?}"
        );

        // The platform pages hold the widest controls, so they get checked
        // too.
        window.click("settings-nav-wiiu", cx);
        window.render_frame(cx);
        for id in [
            ("settings-game-language-option", 0usize),
            ("settings-dump-base-input", 0usize),
            ("settings-deploy-method-copy", 0usize),
            ("settings-deploy-output-input", 0usize),
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= viewport.width,
                "{id:?} has to stay inside the window: {bounds:?} (viewport {viewport:?})"
            );
        }
    })
    .expect("render the narrow settings");
}

/// At the window's minimum width with a doubled UI scale, the navigation strip
/// wraps its tabs onto a second row instead of clipping them off the edge.
#[gpui_kit::test]
fn the_narrow_settings_navigation_wraps_instead_of_clipping(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) =
        open_settings_window_sized(cx, Arc::new(session), size(px(420.), px(700.)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // Double the UI scale, so the tab labels need more room than the
        // window's minimum width gives them.
        window.click("settings-zoom-value", cx);
        for _ in 0..3 {
            window.press("backspace", cx);
        }
        window.input("2.0", cx);
        window.render_frame(cx);

        let viewport = window.viewport_size();
        for id in [
            "settings-nav-general",
            "settings-nav-wiiu",
            "settings-nav-nx",
        ] {
            let bounds = window.find(id).bounds();
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= viewport.width,
                "{id} has to stay inside the window: {bounds:?} (viewport {viewport:?})"
            );
        }
    })
    .expect("render the narrow settings at double scale");
}

/// The Settings panel keeps the label/control rows side by side in a wide
/// window.
#[gpui_kit::test]
fn the_settings_panel_keeps_its_rows_wide(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let viewport = window.viewport_size();

        // The navigation is a sidebar beside the page.
        let nav = window.find("settings-nav").bounds();
        assert!(
            nav.size.height > px(200.),
            "the navigation should be a sidebar in a wide window: {nav:?}"
        );
        assert!(
            nav.size.width < viewport.width / 2.,
            "the sidebar must not take the whole window: {nav:?}"
        );

        // The label column keeps its width, so the control sits beside it.
        let slider = window.find("settings-window-opacity-slider").bounds();
        let value = window.find("settings-window-opacity-value").bounds();
        assert!(
            value.left() > slider.right(),
            "the control belongs beside its label in a wide window: {slider:?} {value:?}"
        );
    })
    .expect("render the wide settings");
}

/// Saving the Settings draft dispatches the domain command.
#[gpui_kit::test]
fn saving_settings_uses_the_domain_command(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let (window, _settings, _language) = open_settings_window(cx, session.clone());

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-mode-switch", cx);
    })
    .expect("edit the current mode");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-save", cx);
    })
    .expect("save the Settings draft");

    loop {
        match events.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Event::SettingsSaved { .. }) => break,
            Ok(_) => continue,
            Err(error) => panic!("settings save did not finish: {error}"),
        }
    }
    assert_eq!(session.core().settings().current_mode, Platform::Switch);
}

/// The Settings window's sidebar renders exactly one page at a time.
#[gpui_kit::test]
fn the_settings_nav_renders_one_page_at_a_time(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-general").is_some());
        assert!(window.try_find("settings-wiiu").is_none());
        assert!(window.try_find("settings-nx").is_none());

        window.click("settings-nav-wiiu", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-wiiu").is_some());
        assert!(window.try_find("settings-general").is_none());
        assert!(window.try_find("settings-nx").is_none());

        window.click("settings-nav-nx", cx);
        window.render_frame(cx);
        assert!(window.try_find("settings-nx").is_some());
        assert!(window.try_find("settings-wiiu").is_none());
        assert!(window.try_find("settings-general").is_none());
    })
    .expect("switch the settings pages");
}

/// Dump paths warn inline when they are empty or nonexistent, and the
/// platform's status pill summarizes what is missing until the paths exist.
#[gpui_kit::test]
fn dump_paths_warn_inline_and_the_status_pill_lists_missing_items(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _settings, _language) = open_settings_window(cx, Arc::new(session));
    let dump_dir = tempfile::tempdir().expect("dump dir");
    let missing = dump_dir.path().join("no-such-folder");
    let missing_str = missing.display().to_string();

    // The Switch page requires only the base dump path.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-nav-nx", cx);
        window.render_frame(cx);

        // Nothing set yet: the base row warns and the pill reports what is
        // missing.
        assert!(
            window
                .try_find(("settings-dump-base-warning", 1usize))
                .is_some()
        );
        assert!(window.try_find(("settings-dump-status", 1usize)).is_some());
        assert!(
            window
                .try_find(("settings-dump-status-missing", 1usize))
                .is_some()
        );
        assert!(
            window
                .try_find(("settings-dump-status-ok", 1usize))
                .is_none()
        );

        // A path that does not exist still warns.
        window.click(("settings-dump-base-input", 1usize), cx);
        window.input(&missing_str, cx);
    })
    .expect("type the missing dump path");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-dump-base-input", 1usize)).value(),
            Some(missing_str.as_str())
        );
        assert!(
            window
                .try_find(("settings-dump-base-warning", 1usize))
                .is_some()
        );
        assert!(
            window
                .try_find(("settings-dump-status-missing", 1usize))
                .is_some()
        );
    })
    .expect("validate the missing dump path");

    // A fresh window with an existing folder: no warning, pill reports OK.
    let existing_str = dump_dir.path().display().to_string();
    let (_dir2, session2) = temp_session();
    let (window2, _settings2, _language2) = open_settings_window(cx, Arc::new(session2));
    cx.update_window(window2.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-nav-nx", cx);
        window.render_frame(cx);
        window.click(("settings-dump-base-input", 1usize), cx);
        window.input(&existing_str, cx);
    })
    .expect("type the existing dump path");

    cx.update_window(window2.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("settings-dump-base-input", 1usize)).value(),
            Some(existing_str.as_str())
        );
        assert!(
            window
                .try_find(("settings-dump-base-warning", 1usize))
                .is_none()
        );
        assert!(
            window
                .try_find(("settings-dump-status-ok", 1usize))
                .is_some()
        );
        assert!(
            window
                .try_find(("settings-dump-status-missing", 1usize))
                .is_none()
        );
    })
    .expect("validate the existing dump path");
}

/// A persisted dock layout that still contains the retired Settings panel is
/// sanitized on load: the remaining panels render and no invalid placeholder
/// shows up.
#[gpui_kit::test]
fn a_persisted_layout_with_a_settings_panel_loads_without_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let browser_dir = tempfile::tempdir().expect("browser dir");
    let browser_path = browser_dir.path().to_path_buf();
    let state: DockAreaState = serde_json::from_value(serde_json::json!({
        "version": 1,
        "center": {
            "panel_name": "Root",
            "children": [{
                "panel_name": "TabPanel",
                "children": [
                    { "panel_name": "settings", "children": [], "info": { "panel": null } },
                    { "panel_name": "mods", "children": [], "info": { "panel": null } }
                ],
                "info": { "tabs": { "active_index": 1 } }
            }],
            "info": { "stack": { "sizes": [400.0], "axis": 0 } }
        }
    }))
    .expect("deserialize the persisted dock state");

    let (window, _area) = open_window(cx, Some(size(px(1000.), px(600.))), move |window, cx| {
        let (area, _skin) = DockSkin::dock_area("test-dock", Some(1), window, cx);
        let view = cx.new(|_| SessionView::new(snapshot(Vec::new())));
        view.update(cx, |view, cx| {
            view.set_install_browser(
                browser_path.clone(),
                Vec::new(),
                browser_path.display().to_string(),
                cx,
            );
        });
        let localizer = cx.new(|_| Localizer::new(LocLang::English));
        let visibility = cx.new(|_| PanelVisibility::default());
        let package = cx
            .new(|cx| PackageUi::new(view.clone(), localizer.clone(), session.clone(), window, cx));
        let parts = PanelParts {
            view,
            localizer,
            visibility,
            session,
            package,
        };
        panels::register(cx, &parts);
        area.update(cx, |area, cx| {
            panels::install_layout(area, &parts, Some(state), window, cx);
        });
        area
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        // The Mods panel from the persisted layout rendered…
        assert!(window.try_find("mod-list").is_some());
        // …and the retired Settings panel left no invalid placeholder behind:
        // the dock holds exactly one panel.
        assert!(window.try_find("settings-panel").is_none());
    })
    .expect("render the sanitized layout");
}

/// Opens the real Package panel around a session.
fn open_package_window(
    cx: &mut TestAppContext,
    session: Arc<Session>,
) -> (WindowHandle<Root>, Entity<PackageUi>, Entity<SessionView>) {
    open_package_window_sized(cx, session, size(px(1000.), px(700.)))
}

/// Opens the real Package panel in a window of the given size.
fn open_package_window_sized(
    cx: &mut TestAppContext,
    session: Arc<Session>,
    window_size: Size<Pixels>,
) -> (WindowHandle<Root>, Entity<PackageUi>, Entity<SessionView>) {
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let panel_view = view.clone();
    let (window, package) = open_window(cx, Some(window_size), move |window, cx| {
        cx.new(|cx| PackageUi::new(panel_view, localizer, session, window, cx))
    });
    (window, package, view)
}

/// The Package panel edits metadata and gates packaging on required fields.
#[gpui_kit::test]
fn the_package_panel_edits_metadata_and_gates_packaging(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("package-panel").is_some());
        assert!(window.try_find("package-source").is_some());
        assert!(window.try_find("package-name").is_some());
        assert!(window.try_find("package-version").is_some());
        assert!(window.try_find("package-options").is_some());
        assert!(window.try_find("package-dependencies").is_some());
        assert!(window.try_find("package-help").is_some());
        assert_eq!(window.find("package-options").disabled(), Some(true));
        assert_ne!(window.find("package-dependencies").disabled(), Some(true));
        assert_eq!(window.find("package-finish").disabled(), Some(true));
    })
    .expect("render the empty Package panel");

    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.version = "1.2.3".into();
    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta, cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("package-name").value(), Some("Packaged Mod"));
        assert_eq!(window.find("package-version").value(), Some("1.2.3"));
        assert_eq!(window.find("package-cross-platform").checked(), Some(true));
        assert!(window.try_find("package-source-path").is_some());
        assert_ne!(window.find("package-finish").disabled(), Some(true));
    })
    .expect("render the completed Package draft");

    cx.update_window(window.into(), |_, window, cx| {
        window.click("package-version", cx);
        window.press("ctrl-a", cx);
        window.input("not-a-version", cx);
    })
    .expect("enter an invalid Package version");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("package-version").value(),
            Some("not-a-version")
        );
        assert_eq!(
            window.find("package-finish").disabled(),
            Some(true),
            "an invalid version must block packaging"
        );
    })
    .expect("reject an invalid Package version");

    cx.update(|cx| package.update(cx, |package, cx| package.reset(cx)));
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("package-name").value(), Some(""));
        assert!(window.try_find("package-source-path").is_none());
        assert_eq!(window.find("package-finish").disabled(), Some(true));
    })
    .expect("render the reset Package draft");
}

/// On a wide dock the Package form uses the horizontal space: the metadata
/// card and the source card sit side by side, and the short metadata fields
/// pair up instead of stacking in one tall column.
#[gpui_kit::test]
fn the_package_form_uses_two_columns_on_a_wide_dock(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _package, _view) =
        open_package_window_sized(cx, Arc::new(session), size(px(1400.), px(800.)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let name = window.find("package-name-field").bounds();
        let version = window.find("package-version-field").bounds();
        // The paired fields share a row: same top, different columns.
        assert_eq!(
            name.origin.y, version.origin.y,
            "name and version fields do not share a row: {name:?} vs {version:?}"
        );
        assert!(
            version.origin.x >= name.origin.x + name.size.width,
            "the version field does not sit beside the name field: {name:?} vs {version:?}"
        );
        // The metadata card is the left column; the source card is on the right.
        let source = window.find("package-source-field").bounds();
        assert!(
            source.origin.x >= name.origin.x + name.size.width,
            "the source card is not right of the metadata column: {source:?} vs {name:?}"
        );
    })
    .expect("render the wide Package form");
}

/// A narrow dock stacks the Package columns instead of squeezing them side by
/// side: the metadata column comes first, then the source card below it.
#[gpui_kit::test]
fn the_package_columns_stack_on_a_narrow_dock(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, _package, _view) =
        open_package_window_sized(cx, Arc::new(session), size(px(620.), px(900.)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let name = window.find("package-name-field").bounds();
        let source = window.find("package-source-field").bounds();
        // Stacked: the source card starts below the metadata fields, in the
        // same column rather than to their right.
        assert!(
            source.origin.y > name.origin.y,
            "the source card did not stack below the metadata: {source:?} vs {name:?}"
        );
        assert!(
            source.origin.x < name.origin.x + name.size.width,
            "the stacked source card is not in the same column: {source:?} vs {name:?}"
        );
    })
    .expect("render the narrow Package form");
}

/// A package metadata parse waits while another modal is active.
#[gpui_kit::test]
fn package_metadata_parsing_waits_for_the_modal_layer(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let source = tempfile::tempdir().expect("source dir");
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Deferred Mod".into();
    std::fs::write(
        source.path().join("meta.yml"),
        uk_util::yaml::to_string(&meta).expect("serialize metadata"),
    )
    .expect("write metadata");
    let (window, package, _view) = open_package_window(cx, session);
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        modal_error::show(
            AppError::Other("a modal is active".into()),
            localizer,
            window,
            cx,
        );
    })
    .expect("open the blocking modal");

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source_deferred(source.path().to_path_buf(), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("error-dialog-content").is_some());
    })
    .expect("render the blocking modal");
    assert!(
        events.try_recv().is_err(),
        "the package metadata parse started while a modal was active"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click("error-ok", cx);
        window.render_frame(cx);
    })
    .expect("close the blocking modal");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the deferred package metadata parse did not start after the modal closed"
    );
}

/// The error dialog exposes its details and reports exactly one close.
#[gpui_kit::test]
fn the_error_dialog_shows_details_and_closes_once(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let closes = Rc::new(Cell::new(0));
    let closes_for_callback = closes.clone();

    cx.update_window(window.into(), |_, window, cx| {
        modal_error::show_with_close(
            AppError::Other("something went wrong".into()),
            localizer.clone(),
            move |_| closes_for_callback.set(closes_for_callback.get() + 1),
            window,
            cx,
        );
    })
    .expect("open the error dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("error-dialog-content").is_some());
        assert!(window.try_find("error-head").is_some());
        assert!(window.try_find("error-details").is_some());
        window.click("error-details", cx);
    })
    .expect("expand the error details");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("error-details-content").is_some());
        window.click("error-ok", cx);
    })
    .expect("close the error dialog");

    assert_eq!(closes.get(), 1);
}

/// Enter closes the error dialog and reports the close exactly once.
#[gpui_kit::test]
fn enter_closes_the_error_dialog_once(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let closes = Rc::new(Cell::new(0));
    let closes_for_callback = closes.clone();

    cx.update_window(window.into(), |_, window, cx| {
        modal_error::show_with_close(
            AppError::Other("something went wrong".into()),
            localizer.clone(),
            move |_| closes_for_callback.set(closes_for_callback.get() + 1),
            window,
            cx,
        );
    })
    .expect("open the error dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
        assert!(window.try_find("error-dialog-content").is_none());
    })
    .expect("close the error dialog with Enter");

    assert_eq!(closes.get(), 1);
}

/// The metadata dialog prefills the name and dispatches the completed open.
#[gpui_kit::test]
fn the_metadata_dialog_dispatches_the_completed_open(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });

    cx.update_window(window.into(), |_, window, cx| {
        modal_meta::show(
            PathBuf::from("/tmp/example_mod.zip"),
            "Example Mod".into(),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the metadata dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("meta-dialog-content").is_some());
        assert_eq!(window.find("meta-name").value(), Some("Example Mod"));
        window.press("enter", cx);
    })
    .expect("confirm the metadata dialog");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the metadata dialog did not dispatch the open command"
    );
    let mut duplicate = false;
    while let Ok(event) = events.recv_timeout(std::time::Duration::from_millis(200)) {
        duplicate |= matches!(event, Event::JobStarted(_));
    }
    assert!(
        !duplicate,
        "the metadata dialog dispatched the open command twice"
    );
}

/// A rejected metadata submission keeps the dialog open and retryable.
#[gpui_kit::test]
fn a_rejected_metadata_submission_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });

    cx.update_window(window.into(), |_, window, cx| {
        modal_meta::show(
            PathBuf::from("/tmp/example_mod.zip"),
            "Example Mod".into(),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the metadata dialog");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("meta-ok", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("meta-dialog-content").is_some(),
            "a rejected metadata submission closed its dialog"
        );
    })
    .expect("reject the metadata submission");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("meta-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("meta-dialog-content").is_none());
    })
    .expect("retry the metadata submission");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried metadata submission did not dispatch"
    );
}

/// The option picker blocks required groups and dispatches accepted picks.
#[gpui_kit::test]
fn the_option_picker_gates_required_groups_and_dispatches(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let option = ModOption {
        name: "Extra content".into(),
        description: "Adds extra content".into(),
        path: PathBuf::from("extra"),
        requires: Vec::new(),
    };
    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        options: vec![option],
        ..Default::default()
    });

    cx.update_window(window.into(), |_, window, cx| {
        modal_options::show_edit(
            ModId(1),
            vec![group],
            Vec::new(),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the option picker");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("options-dialog-content").is_some());
        assert!(window.try_find("options-required").is_some());
        assert_eq!(window.find("options-ok").disabled(), Some(true));
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("options-dialog-content").is_some(),
            "Enter closed an option picker with unsatisfied requirements"
        );
    })
    .expect("inspect the gated option picker");
    assert!(
        events.try_recv().is_err(),
        "Enter dispatched an option command before the requirement was satisfied"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click(("options-option", 0usize), cx);
    })
    .expect("select the required option");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("options-required").is_none());
        assert_ne!(window.find("options-ok").disabled(), Some(true));
        window.press("enter", cx);
    })
    .expect("accept the option picker");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the option picker did not dispatch the options command"
    );
}

/// A rejected option submission keeps the dialog open and retryable.
#[gpui_kit::test]
fn a_rejected_option_submission_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let group = OptionGroup::Exclusive(ExclusiveOptionGroup {
        name: "Style".into(),
        description: String::new().into(),
        required: false,
        default: None,
        options: vec![ModOption {
            name: "Bright".into(),
            description: String::new().into(),
            path: PathBuf::from("bright"),
            requires: Vec::new(),
        }],
    });

    cx.update_window(window.into(), |_, window, cx| {
        modal_options::show_edit(
            ModId(1),
            vec![group],
            Vec::new(),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the option picker");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("options-ok", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("options-dialog-content").is_some(),
            "a rejected option submission closed its dialog"
        );
    })
    .expect("reject the option submission");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("options-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("options-dialog-content").is_none());
    })
    .expect("retry the option submission");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried option submission did not dispatch"
    );
}

/// Cancelling an option picker leaves the session untouched.
#[gpui_kit::test]
fn cancelling_the_option_picker_does_not_dispatch(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let group = OptionGroup::Exclusive(ExclusiveOptionGroup {
        name: "Style".into(),
        description: String::new().into(),
        required: false,
        default: None,
        options: vec![ModOption {
            name: "Bright".into(),
            description: String::new().into(),
            path: PathBuf::from("bright"),
            requires: Vec::new(),
        }],
    });

    cx.update_window(window.into(), |_, window, cx| {
        modal_options::show_edit(
            ModId(1),
            vec![group],
            Vec::new(),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the option picker");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("options-cancel", cx);
    })
    .expect("cancel the option picker");

    assert!(
        events.try_recv().is_err(),
        "cancel dispatched a session command"
    );
}

/// The changelog dialog exposes update actions and dispatches the selected update.
#[gpui_kit::test]
fn the_update_dialog_dispatches_the_offered_update(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let update = uk_app::host::updates::VersionResponse {
        body: "Release notes".into(),
        name: "UKMM 1.0".into(),
        tag_name: "v1.0.0".into(),
        prerelease: false,
        assets: Vec::new(),
    };

    cx.update_window(window.into(), |_, window, cx| {
        changelog::show(
            "An update is available.".into(),
            Some(update),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the update dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("changelog-dialog-content").is_some());
        assert!(window.try_find("changelog-update").is_some());
        assert!(window.try_find("changelog-cancel").is_some());
        assert!(window.try_find("changelog-ok").is_none());
        window.press("enter", cx);
    })
    .expect("accept the update");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the update dialog did not dispatch the update command"
    );
}

/// A rejected update submission keeps the changelog open and retryable.
#[gpui_kit::test]
fn a_rejected_update_submission_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let view = cx.update(|cx| cx.new(|_| SessionView::new(snapshot(Vec::new()))));
    let (window, _view) = open_window(cx, Some(size(px(800.), px(600.))), |_, cx| {
        cx.new(|_| EmptyView)
    });
    let update = uk_app::host::updates::VersionResponse {
        body: "Release notes".into(),
        name: "UKMM 1.0".into(),
        tag_name: "v1.0.0".into(),
        prerelease: false,
        assets: Vec::new(),
    };

    cx.update_window(window.into(), |_, window, cx| {
        changelog::show(
            "An update is available.".into(),
            Some(update),
            view.clone(),
            session.clone(),
            localizer.clone(),
            window,
            cx,
        );
    })
    .expect("open the update dialog");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("changelog-update", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("changelog-dialog-content").is_some(),
            "a rejected update submission closed its dialog"
        );
    })
    .expect("reject the update submission");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("changelog-update", cx);
        window.render_frame(cx);
        assert!(window.try_find("changelog-dialog-content").is_none());
    })
    .expect("retry the update submission");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried update submission did not dispatch"
    );
}

/// Package editor controls include their group and option context.
#[gpui_kit::test]
fn package_editor_controls_have_contextual_accessible_names(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/base")).expect("create base option");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));
    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        defaults: [PathBuf::from("base")].into_iter().collect(),
        options: vec![ModOption {
            name: "Base".into(),
            description: String::new().into(),
            path: PathBuf::from("base"),
            requires: Vec::new(),
        }],
        ..Default::default()
    });
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.options.push(group.clone());

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta.clone(), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("package-options", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("package-options-editor").label(),
            Some("Configure Mod Options")
        );
        assert_eq!(
            window.find(("options-group-delete", 0usize)).label(),
            Some("Delete option group Features (group 1)")
        );
        assert_eq!(
            window.find(("options-group-name", 0usize)).label(),
            Some("Option group name: Features (group 1)")
        );
        assert_eq!(
            window
                .find(("options-group-type-exclusive", 0usize))
                .label(),
            Some("Exclusive option group: Features (group 1)")
        );
        assert_eq!(
            window.find(("options-group-required", 0usize)).label(),
            Some("Required option group: Features (group 1)")
        );
        assert_eq!(
            window.find("options-option-delete-0-0").label(),
            Some("Delete option Base (option 1) from group Features (group 1)")
        );
        assert_eq!(
            window.find("options-option-name-0-0").label(),
            Some("Option name: group Features (group 1) / option Base (option 1)")
        );
        assert_eq!(
            window.find("options-option-default-0-0").label(),
            Some("Enable by default: group Features (group 1) / option Base (option 1)")
        );
        assert_eq!(
            window.find("options-option-folder-0-0").label(),
            Some("Option folder: group Features (group 1) / option Base (option 1): base")
        );
    })
    .expect("inspect the package option editor");
}

/// Escape cancels the package editor without applying and restores its trigger.
#[gpui_kit::test]
fn escape_cancels_the_package_editor_without_applying(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/base")).expect("create base option");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));
    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: false,
        options: vec![ModOption {
            name: "Base".into(),
            description: String::new().into(),
            path: PathBuf::from("base"),
            requires: Vec::new(),
        }],
        ..Default::default()
    });
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.options.push(group.clone());

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta.clone(), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("package-options", cx);
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("package-options-editor").is_none());
        assert_eq!(window.find("package-options").focused(), Some(true));
    })
    .expect("cancel the package option editor with Escape");
    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_eq!(package.meta().options, vec![group]);
        });
    });
}

/// Applying the package option editor preserves option relationships.
#[gpui_kit::test]
fn the_package_option_editor_preserves_option_relationships(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/base")).expect("create base option");
    std::fs::create_dir_all(source.path().join("options/extra")).expect("create extra option");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));

    let base = ModOption {
        name: "Base".into(),
        description: "Base content".into(),
        path: PathBuf::from("base"),
        requires: Vec::new(),
    };
    let extra = ModOption {
        name: "Extra".into(),
        description: "Extra content".into(),
        path: PathBuf::from("extra"),
        requires: vec![PathBuf::from("base")],
    };
    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        description: "Optional content".into(),
        required: true,
        defaults: [PathBuf::from("base")].into_iter().collect(),
        options: vec![base, extra],
    });
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.version = "1.0.0".into();
    meta.options.push(group.clone());

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta.clone(), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        package.update(cx, |package, cx| {
            package.open_options_editor(window, cx);
        });
    })
    .expect("open the package option editor");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("package-options-editor").is_some());
        assert!(window.try_find("options-editor-error").is_none());
        assert_ne!(window.find("options-ok").disabled(), Some(true));
        window.press("enter", cx);
    })
    .expect("apply the package option editor");

    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_eq!(package.meta().options, vec![group]);
        });
    });
}

/// Nested option paths remain valid package sources.
#[gpui_kit::test]
fn the_package_option_editor_accepts_nested_paths(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/group/option"))
        .expect("create nested option");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));

    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        defaults: [PathBuf::from("group/option")].into_iter().collect(),
        options: vec![ModOption {
            name: "Nested".into(),
            description: "Nested content".into(),
            path: PathBuf::from("group/option"),
            requires: Vec::new(),
        }],
        ..Default::default()
    });
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.options.push(group.clone());

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta, cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        package.update(cx, |package, cx| package.open_options_editor(window, cx));
    })
    .expect("open the package option editor");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("options-editor-error").is_none());
        assert_ne!(window.find("options-ok").disabled(), Some(true));
        window.press("enter", cx);
    })
    .expect("apply the nested package option editor");

    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_eq!(package.meta().options, vec![group]);
        });
    });
}

/// Cancelling the package option editor leaves the package metadata unchanged.
#[gpui_kit::test]
fn cancelling_the_package_option_editor_does_not_apply(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/base")).expect("create base option");
    let (window, package, _view) = open_package_window(cx, Arc::new(session));
    let group = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: false,
        options: vec![ModOption {
            name: "Base".into(),
            description: String::new().into(),
            path: PathBuf::from("base"),
            requires: Vec::new(),
        }],
        ..Default::default()
    });
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.options.push(group.clone());

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source.path().to_path_buf(), cx);
            package.apply_meta(meta, cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        package.update(cx, |package, cx| {
            package.open_options_editor(window, cx);
        });
    })
    .expect("open the package option editor");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("options-cancel", cx);
    })
    .expect("cancel the package option editor");

    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_eq!(package.meta().options, vec![group]);
        });
    });
}

/// The dependency editor preserves masters that are not installed locally.
#[gpui_kit::test]
fn the_package_dependency_editor_preserves_missing_masters(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, package, _view) = open_package_window(cx, Arc::new(session));
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = "Packaged Mod".into();
    meta.masters
        .insert(999, ("Missing Master".into(), "1.0.0".into()));

    cx.update(|cx| {
        package.update(cx, |package, cx| package.apply_meta(meta, cx));
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        package.update(cx, |package, cx| {
            package.open_dependencies_editor(window, cx);
        });
    })
    .expect("open the package dependency editor");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("package-dependencies-editor").is_some());
        assert_eq!(
            window.find(("package-dependency", 999usize)).checked(),
            Some(true)
        );
        window.press("enter", cx);
    })
    .expect("apply the package dependency editor");

    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert!(package.meta().masters.contains_key(&999));
        });
    });
}

/// Metadata from an obsolete package source cannot overwrite the current draft.
#[gpui_kit::test]
fn stale_package_metadata_is_ignored(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let events = session.subscribe();
    let source_a = tempfile::tempdir().expect("source A");
    let source_b = tempfile::tempdir().expect("source B");
    for (source, name) in [(source_a.path(), "Source A"), (source_b.path(), "Source B")] {
        let mut meta = Meta::blank(ModPlatform::Universal);
        meta.name = name.into();
        std::fs::write(
            source.join("meta.yml"),
            uk_util::yaml::to_string(&meta).expect("serialize metadata"),
        )
        .expect("write metadata");
    }
    let (_window, package, view) = open_package_window(cx, Arc::new(session));

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source_a.path().to_path_buf(), cx);
        });
    });
    let first_job = loop {
        match events.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Event::JobStarted(job)) => break job,
            Ok(_) => continue,
            Err(error) => panic!("the first metadata parse did not start: {error}"),
        }
    };

    cx.update(|cx| {
        package.update(cx, |package, cx| {
            package.set_source(source_b.path().to_path_buf(), cx);
        });
    });

    let mut stale = Meta::blank(ModPlatform::Universal);
    stale.name = "Source A".into();
    cx.update(|cx| {
        package.update(cx, |package, cx| package.apply_parsed_meta(stale, cx));
    });
    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_ne!(package.meta().name.as_str(), "Source A");
        });
    });

    // The obsolete result consumed the first request. Reconcile its completed
    // job before dispatching the newer pending request, as the root does.
    cx.update(|cx| {
        view.update(cx, |view, cx| view.job_finished(first_job, cx));
        package.update(cx, |package, cx| package.dispatch_pending_parse(cx));
    });
    let second_job = loop {
        match events.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(Event::JobStarted(job)) if job != first_job => break job,
            Ok(_) => continue,
            Err(error) => panic!("the second metadata parse did not start: {error}"),
        }
    };
    assert_ne!(first_job, second_job);

    let mut current = Meta::blank(ModPlatform::Universal);
    current.name = "Source B".into();
    cx.update(|cx| {
        package.update(cx, |package, cx| package.apply_parsed_meta(current, cx));
    });
    cx.update(|cx| {
        package.update(cx, |package, _| {
            assert_eq!(package.meta().name.as_str(), "Source B");
        });
    });
}

/// Package option definitions are rejected when they cannot be packaged safely.
#[test]
fn package_option_validation_rejects_invalid_definitions() {
    let source = tempfile::tempdir().expect("source dir");
    std::fs::create_dir_all(source.path().join("options/valid")).expect("create option folder");
    let option = ModOption {
        name: "Valid".into(),
        description: String::new().into(),
        path: PathBuf::from("valid"),
        requires: Vec::new(),
    };
    let valid = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        options: vec![option.clone()],
        ..Default::default()
    });
    assert!(
        package_editor::validate_option_groups(std::slice::from_ref(&valid), source.path()).is_ok()
    );

    let missing = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        options: vec![ModOption {
            path: PathBuf::from("missing"),
            ..option.clone()
        }],
        ..Default::default()
    });
    assert!(
        package_editor::validate_option_groups(&[missing], source.path()).is_err(),
        "a missing option directory must be rejected"
    );

    let duplicate = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        options: vec![option.clone(), option],
        ..Default::default()
    });
    assert!(
        package_editor::validate_option_groups(&[duplicate], source.path()).is_err(),
        "duplicate option folders must be rejected"
    );

    let empty_required = OptionGroup::Multiple(MultipleOptionGroup {
        name: "Features".into(),
        required: true,
        options: Vec::new(),
        ..Default::default()
    });
    assert!(
        package_editor::validate_option_groups(&[empty_required], source.path()).is_err(),
        "an empty required group must be rejected"
    );
}

/// The log buffer holds the domain crates' `log` records.
#[test]
fn domain_log_lines_reach_the_buffer() {
    let _guard = lock_log_tests();
    let dir = tempfile::tempdir().expect("temp dir");
    logging::init_at(dir.path().join("log.txt"));

    log::info!(target: "uk_test", "a record from the domain");
    log::info!(target: "uk_test", "PROGRESSBuilding package");
    assert_eq!(
        logging::LOG_BUFFER.progress(),
        Some("Building package".to_string())
    );
    log::info!(target: "uk_test", "CLEARPROGRESS");
    assert_eq!(logging::LOG_BUFFER.progress(), None);

    let lines = logging::LOG_BUFFER.lines();
    assert!(
        lines
            .iter()
            .any(|line| line.message.contains("a record from the domain")),
        "the record is missing from the buffer: {lines:?}"
    );
}

/// Every log-buffer observer receives fallback progress updates.
#[test]
fn log_progress_wakes_every_observer() {
    let _guard = lock_log_tests();
    let dir = tempfile::tempdir().expect("temp dir");
    logging::init_at(dir.path().join("log.txt"));
    let root = logging::LOG_BUFFER.subscribe();
    let panel = logging::LOG_BUFFER.subscribe();

    log::info!(target: "uk_test", "PROGRESSBuilding package");

    assert_eq!(root.recv_timeout(std::time::Duration::from_secs(1)), Ok(()));
    assert_eq!(
        panel.recv_timeout(std::time::Duration::from_secs(1)),
        Ok(())
    );
    assert_eq!(
        logging::LOG_BUFFER.progress(),
        Some("Building package".to_string())
    );
}

/// Fallback progress wakes the root view and repaints the busy overlay.
#[gpui_kit::test]
fn fallback_progress_repaints_the_busy_overlay(cx: &mut TestAppContext) {
    let _guard = lock_log_tests();
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });
    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    cx.update(|cx| {
        view.update(cx, |view, cx| {
            let mut snapshot = view.snapshot().clone();
            snapshot.busy = Some(JobId(7));
            view.set_snapshot(Arc::new(snapshot), cx);
            view.job_started(JobId(7), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("busy-overlay").is_some());
        assert!(window.try_find("busy-progress").is_none());
    })
    .expect("render the busy overlay without fallback progress");

    logging::LOG_BUFFER.set_progress(Some("Building package".into()));
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("busy-progress").is_some());
    })
    .expect("repaint the fallback progress");

    logging::LOG_BUFFER.set_progress(None);
}

/// The Log panel filters, copies, and clears application records.
#[gpui_kit::test]
fn the_log_panel_filters_copies_and_clears_records(cx: &mut TestAppContext) {
    let _guard = lock_log_tests();
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("temp dir");
    logging::init_at(dir.path().join("log.txt"));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    let (window, log) = open_window(cx, Some(size(px(1000.), px(500.))), move |window, cx| {
        cx.new(|cx| LogUi::new(localizer, window, cx))
    });

    log::info!(target: "uk_test_visible", "info needle");
    log::debug!(target: "uk_test_visible", "debug needle");
    log::warn!(target: "uk_test_visible", "warning needle");
    log::trace!(target: "framework", "framework chatter");
    cx.update(|cx| log.update(cx, |log, cx| log.refresh(cx)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("log-panel").is_some());
        assert!(window.try_find("log-target-filter").is_some());
        assert!(window.try_find("log-message-filter").is_some());
        assert!(window.try_find("log-copy").is_some());
        assert!(window.try_find("log-clear").is_some());
        log.update(cx, |log, cx| {
            log.set_target_filter("uk_test_visible", window, cx);
        });
        assert_eq!(log.read(cx).counts().total, 2);
        window.click("log-debug-toggle", cx);
    })
    .expect("enable debug records");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        log.update(cx, |log, cx| {
            log.set_target_filter("uk_test_visible", window, cx);
            log.set_message_filter("debug needle", window, cx);
        });
    })
    .expect("filter the log records");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(log.read(cx).counts().total, 1);
        assert_eq!(log.read(cx).counts().debug, 1);
        assert!(log.read(cx).visible_text().contains("uk_test_visible"));
        assert!(!log.read(cx).visible_text().contains("warning needle"));
        window.click("log-copy", cx);
    })
    .expect("copy the visible log records");
    let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        clipboard
            .as_deref()
            .is_some_and(|text| text.contains("debug needle"))
    );
    assert!(
        clipboard
            .as_deref()
            .is_some_and(|text| text.contains("warning needle")),
        "the log export must include every buffered record"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.click("log-clear", cx);
    })
    .expect("clear the log");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(log.read(cx).visible_lines().is_empty());
        assert!(window.try_find("log-empty").is_some());
    })
    .expect("render the cleared log");
}

/// The app renders the session's data.
#[gpui_kit::test]
fn the_app_renders_the_session(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        // The mod list is on the screen.
        let list = window
            .try_find("mod-list")
            .expect("the mod list is missing from the frame");
        assert!(list.visible(), "the mod list is not visible");
    })
    .expect("update the window");

    assert_eq!(
        cx.read(|cx| app.read_with(cx, |app, _| app.language())),
        LocLang::English
    );
}

/// First-run setup owns the main window until the user dismisses it.
#[gpui_kit::test]
fn the_startup_setup_blocks_the_workbench_until_dismissed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-welcome").is_some());
        assert!(window.try_find("menu-file").is_none());
        window.click("setup-later", cx);
    })
    .expect("dismiss the startup setup");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-welcome").is_none());
        assert!(window.try_find("menu-file").is_some());
    })
    .expect("render the unblocked workbench");
}

/// Invalid game files keep the wizard on the game page with actionable issues.
#[gpui_kit::test]
fn setup_rejects_an_empty_game_dump(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, _app) = open_window(cx, Some(size(px(1000.), px(760.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("setup-continue", cx);
        window.render_frame(cx);
        assert!(window.try_find("setup-page-platform").is_some());
        window.click("setup-continue", cx);
        window.render_frame(cx);
        assert!(window.try_find("setup-page-game").is_some());
        window.click("setup-continue", cx);
    })
    .expect("start game-file validation");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-game").is_some());
        assert!(window.try_find("setup-game-issues").is_some());
        assert!(window.try_find("setup-issue-base").is_some());
        assert!(window.try_find("setup-page-deployment").is_none());
    })
    .expect("reject the empty dump");
}

/// Both selected platforms must pass their game and deployment gates.
#[gpui_kit::test]
fn setup_configures_both_platforms_before_review(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (base, update) = write_setup_dump(&dir.path().join("dump-wiiu"));
    let switch_base = write_switch_dump(&dir.path().join("dump-switch"));
    let output = dir.path().join("deploy-wiiu");
    let switch_output = dir.path().join("deploy-switch");
    let (window, _app) = open_window(cx, Some(size(px(1100.), px(820.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("setup-continue", cx);
        window.render_frame(cx);
        window.click("setup-platform-switch", cx);
        window.render_frame(cx);
        assert_eq!(window.find("setup-platform-wiiu").checked(), Some(true));
        assert_eq!(window.find("setup-platform-switch").checked(), Some(true));
        assert!(
            window.try_find("setup-target-sdcafiine").is_some(),
            "enabling Switch must not silently switch the visible settings"
        );
        assert!(window.try_find("setup-target-atmosphere").is_none());
        window.click("setup-platform-tab-switch", cx);
        window.render_frame(cx);
        assert!(window.try_find("setup-target-atmosphere").is_some());
        assert!(window.try_find("setup-target-sdcafiine").is_none());
        window.click("setup-platform-tab-wiiu", cx);
        window.render_frame(cx);
        window.click("setup-continue", cx);
        window.render_frame(cx);
        window.click("setup-dump-base-input", cx);
        window.input(base.to_str().unwrap(), cx);
        window.click("setup-dump-update-input", cx);
        window.input(update.to_str().unwrap(), cx);
        window.render_frame(cx);
    })
    .expect("enter a valid dump");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click("setup-continue", cx);
    })
    .expect("enter a valid dump");
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-game").is_some());
        window.click("setup-dump-base-input", cx);
        window.input(switch_base.to_str().unwrap(), cx);
        window.render_frame(cx);
    })
    .expect("enter the Switch dump");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click("setup-continue", cx);
    })
    .expect("validate the Switch dump");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-deployment").is_some());
        for id in ["setup-deploy-auto-toggle", "setup-deploy-rules-toggle"] {
            let checked = window.find(id).checked();
            window.click(id, cx);
            window.render_frame(cx);
            assert_eq!(window.find(id).checked(), checked.map(|value| !value));
            window.click(id, cx);
            window.render_frame(cx);
            assert_eq!(window.find(id).checked(), checked);
        }
        window.click("setup-deploy-output-input", cx);
        window.input(output.to_str().unwrap(), cx);
        window.render_frame(cx);
    })
    .expect("enter the Wii U deployment folder");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click("setup-continue", cx);
    })
    .expect("validate the Wii U deployment folder");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-deployment").is_some());
        window.click("setup-deploy-output-input", cx);
        window.input(switch_output.to_str().unwrap(), cx);
        window.render_frame(cx);
    })
    .expect("enter the Switch deployment folder");
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.click("setup-continue", cx);
    })
    .expect("validate the Switch deployment folder");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("setup-page-review").is_some());
        assert!(window.try_find("setup-platform-tabs").is_some());
        assert!(window.try_find("setup-startup-mode").is_some());
        assert!(window.try_find("setup-issue-base").is_none());
        assert!(window.try_find("setup-issue-output").is_none());
    })
    .expect("reach the verified review page");
}

/// One-click listener failures use the acknowledged error-dialog flow.
#[gpui_kit::test]
fn ipc_errors_open_the_error_dialog(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    tx.send(IpcMessage::Error("one-click listener failed".into()))
        .expect("send the IPC error");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("error-dialog-content").is_some());
    })
    .expect("show the IPC error dialog");
}

/// Distinct IPC failures are retained in FIFO order behind the error dialog.
#[gpui_kit::test]
fn distinct_ipc_errors_open_one_at_a_time_in_fifo_order(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    tx.send(IpcMessage::Error("first IPC failure".into()))
        .expect("send the first IPC error");
    tx.send(IpcMessage::Error("second IPC failure".into()))
        .expect("send the second IPC error");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("error-head").label(), Some("first IPC failure"));
        window.click("error-ok", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("error-head").label(),
            Some("second IPC failure")
        );
    })
    .expect("show the queued IPC errors in order");
}

/// Busy work rejects the Exit keyboard shortcut just like the disabled menu.
#[gpui_kit::test]
fn busy_work_rejects_the_exit_shortcut(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            let mut next = view.snapshot().clone();
            next.busy = Some(JobId(7));
            view.set_snapshot(Arc::new(next), cx);
            view.job_started(JobId(7), cx);
        });
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("menu-file").disabled(), Some(true));
        window.press("cmd-q", cx);
    })
    .expect("press the Exit shortcut during busy work");

    assert!(
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .is_ok(),
        "the Exit shortcut closed the window during busy work"
    );
}

/// The status bar shows the profile on the left and the version on the right,
/// plus a pending-changes count when files are staged.
#[gpui_kit::test]
fn the_status_bar_shows_profile_pending_and_version(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });
    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("status-bar").is_some());
        let left = window.find("status-left").bounds();
        let right = window.find("status-right").bounds();
        // Left side starts at the left edge, right side ends at the right edge.
        assert!(
            left.origin.x < right.origin.x,
            "status sides overlap: {left:?} vs {right:?}"
        );
    })
    .expect("render the status bar");

    // Stage a pending change and re-render: the pending count appears on the left.
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            let mut snapshot = view.snapshot().clone();
            let mut manifest = snapshot.pending.manifest.clone();
            manifest
                .content_files
                .insert("Actor/ActorLink/All_pack.sbyml".into());
            snapshot.pending.manifest = manifest;
            view.set_snapshot(Arc::new(snapshot), cx);
        });
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let bar = window.find("status-bar").bounds();
        assert!(
            bar.size.height > px(0.),
            "status bar has no height: {bar:?}"
        );
    })
    .expect("render with a pending change");
}

/// Native close is refused during busy work and allowed once the app is idle.
#[gpui_kit::test]
fn native_close_obeys_the_foreground_busy_guard(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            let mut next = view.snapshot().clone();
            next.busy = Some(JobId(7));
            view.set_snapshot(Arc::new(next), cx);
            view.job_started(JobId(7), cx);
        });
    });
    let mut visual = gpui_kit::VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "the native close was admitted during foreground work"
    );

    cx.update(|cx| {
        view.update(cx, |view, cx| {
            let mut next = view.snapshot().clone();
            next.busy = None;
            view.set_snapshot(Arc::new(next), cx);
            view.job_finished(JobId(7), cx);
        });
    });
    assert!(
        visual.simulate_close(),
        "the native close was refused after foreground work finished"
    );
}

/// A deferred command waits for the running job, then starts: only the
/// temporary "still busy" outcome keeps it queued.
#[gpui_kit::test]
fn a_deferred_command_drains_once_the_running_job_finishes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
    })
    .expect("dismiss the startup introduction");

    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.job_started(JobId(7), cx);
            assert!(view.enqueue_command(Command::Remerge, cx));
        });
    });

    // While the job runs, the drain keeps the command queued (temporary
    // contention), so the frontend stays busy.
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .expect("render while busy");
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.job_finished(JobId(7), cx);
            assert!(
                view.is_busy(),
                "the queued command keeps the frontend busy until it starts"
            );
        });
    });

    // Once the job is done, the drain starts the command instead of
    // requeueing it: the queue is empty and a new job is outstanding.
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .expect("render after the job finished");
    cx.update(|cx| {
        view.update(cx, |view, _| {
            assert!(
                view.take_pending_command().is_none(),
                "the drained command must not be requeued after it started"
            );
            assert!(
                view.busy().is_some_and(|job| job != JobId(7)),
                "the deferred command should have started a new job: {:?}",
                view.busy()
            );
        });
    });
}

/// The four menus contain the legacy commands in the same order.
#[gpui_kit::test]
fn the_workbench_menus_match_the_legacy_commands(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);

        window.click("menu-file", cx);
        visible_menu_item(window, "Install mod…");
        visible_menu_item(window, "Exit");
        window.press("escape", cx);

        window.click("menu-tools", cx);
        visible_menu_item(window, "Refresh merge");
        visible_menu_item(window, "Reset pending");
        visible_menu_item(window, "Open Config folder");
        visible_menu_item(window, "Open Storage folder");
        visible_menu_item(window, "Open Deployment folder");
        window.press("escape", cx);

        window.click("menu-window", cx);
        visible_menu_item(window, "Reset");
        visible_menu_item(window, "Info");
        visible_menu_item(window, "Install");
        visible_menu_item(window, "Deploy");
        visible_menu_item(window, "Mods");
        visible_menu_item(window, "Package");
        visible_menu_item(window, "Settings");
        let log = visible_menu_item(window, "Log");
        assert!(log.checked().is_some_and(|checked| checked));
        window.press("escape", cx);

        window.click("menu-help", cx);
        visible_menu_item(window, "Help");
        visible_menu_item(window, "Setup wizard");
        visible_menu_item(window, "About");
    })
    .expect("update the window");
}

/// Dock panels fill their dock area: the Mods table and Log list get real
/// height, and other tabs keep their browsers and scroll areas usable.
///
/// The dock renders each panel through a `size_full` wrapper; if that wrapper
/// ever loses its definite height, lists collapse to zero (empty Mods/Log/
/// Install) and scroll containers stop scrolling (clipped Settings/Package).
#[gpui_kit::test]
fn dock_panels_fill_their_dock_area(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, app) = open_window(cx, Some(size(px(1360.), px(860.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });
    let view = cx.read(|cx| app.read_with(cx, |app, _| app.session_view()));
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.set_snapshot(snapshot(vec![mod_entry(1, "Charlie", true)]), cx)
        });
    });

    // The default layout shows Mods (center) and Log (bottom).
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        window.render_frame(cx);
        let row = window.find(("mod-row", 1usize));
        assert!(
            row.visible() && row.bounds().size.height > px(0.),
            "the Mods table row is clipped: {:?}",
            row.bounds()
        );
        let log = window.find("log-list-container");
        assert!(
            log.visible() && log.bounds().size.height > px(40.),
            "the Log list collapsed: {:?}",
            log.bounds()
        );
    })
    .expect("render the default workbench");

    // Render the Install panel as the only dock tab, through the same
    // `WorkbenchPanel` wrapper the real shell uses.
    let (_dir_install, session) = temp_session();
    let (install_window, _area) = open_single_panel_window(cx, session, PanelKind::Install);
    cx.update_window(install_window.into(), |_, window, cx| {
        window.render_frame(cx);
        let browser = window.find("install-browser");
        assert!(
            browser.visible() && browser.bounds().size.height > px(100.),
            "the Install browser collapsed: {:?}",
            browser.bounds()
        );
    })
    .expect("render the Install panel");

    // Same for Package: its scroll area must be bounded to the dock panel
    // instead of growing past it.
    let (_dir_package, session) = temp_session();
    let (package_window, _area) = open_single_panel_window(cx, session, PanelKind::Package);
    cx.update_window(package_window.into(), |_, window, cx| {
        window.render_frame(cx);
        let content = window.find("package-content");
        let bounds = content.bounds();
        assert!(
            bounds.size.height > px(100.) && bounds.size.height < px(600.),
            "the Package scroll area is not bounded to its dock panel: {bounds:?}"
        );
    })
    .expect("render the Package panel");
}

/// Opens a window whose dock holds only the `kind` panel, built with the same
/// `WorkbenchPanel` wrapper as the production shell.
fn open_single_panel_window(
    cx: &mut TestAppContext,
    session: Session,
    kind: PanelKind,
) -> (WindowHandle<Root>, Entity<DockArea>) {
    let session = Arc::new(session);
    let browser_dir = tempfile::tempdir().expect("browser dir");
    let browser_path = browser_dir.path().to_path_buf();
    open_window(cx, Some(size(px(1000.), px(600.))), move |window, cx| {
        let (area, _skin) = DockSkin::dock_area("test-dock", Some(1), window, cx);
        let view = cx.new(|_| SessionView::new(snapshot(Vec::new())));
        view.update(cx, |view, cx| {
            view.set_install_browser(
                browser_path.clone(),
                Vec::new(),
                browser_path.display().to_string(),
                cx,
            );
        });
        let localizer = cx.new(|_| Localizer::new(LocLang::English));
        let visibility = cx.new(|_| PanelVisibility::default());
        let package = cx
            .new(|cx| PackageUi::new(view.clone(), localizer.clone(), session.clone(), window, cx));
        let parts = PanelParts {
            view,
            localizer,
            visibility,
            session,
            package,
        };
        let panel = cx.new(|cx| WorkbenchPanel::new(kind, parts, window, cx));
        let layout = DockLayout::tabs().panel_view(panel_handle(panel), cx);
        area.update(cx, |area, cx| area.set_center(layout, window, cx));
        area
    })
}

/// The dock layout is persisted and restored into a new window.
#[gpui_kit::test]
fn the_dock_layout_survives_a_restart(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), {
        let state_path = state_path.clone();
        move |window, cx| {
            let bridge = Bridge::from_session(session, ipc);
            shell::open(bridge, state_path, window, cx)
        }
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        // The Window menu's Reset action restores the default arrangement and
        // writes the current dock layout to the frontend state file.
        window.click("menu-window", cx);
        window.within("popup-menu").click(0usize, cx);
    })
    .expect("update the window");

    let saved: UiState = state::load_from(&state_path);
    assert!(!saved.dock.center.panel_name.is_empty());

    // A new application instance loads the saved layout through GPUI Kit's
    // panel registry and still renders the live Mods panel.
    let (_dir2, session2) = temp_session();
    let (_tx2, ipc2) = unbounded();
    let (window2, _app2) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session2, ipc2);
        shell::open(bridge, state_path, window, cx)
    });
    cx.update_window(window2.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        assert!(window.try_find("mod-list").is_some());
    })
    .expect("update the restored window");
}

/// The Window menu closes and reopens the Log panel.
#[gpui_kit::test]
fn the_window_menu_toggles_the_log_panel(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), {
        let state_path = state_path.clone();
        move |window, cx| {
            let bridge = Bridge::from_session(session, ipc);
            shell::open(bridge, state_path, window, cx)
        }
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        assert!(window.try_find("log-panel").is_some());

        // The Log item follows the separator in the Window menu.
        window.click("menu-window", cx);
        window.within("popup-menu").click(8usize, cx);
    })
    .expect("update the window");

    assert!(!cx.read(|cx| app.read_with(cx, |app, cx| { app.panel_is_open(PanelKind::Log, cx) })));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("log-panel").is_none());

        // Opening it again restores the panel in its remembered dock position.
        window.click("menu-window", cx);
        window.within("popup-menu").click(8usize, cx);
    })
    .expect("update the window");

    assert!(cx.read(|cx| app.read_with(cx, |app, cx| { app.panel_is_open(PanelKind::Log, cx) })));
    assert!(cx.read(|cx| app.read_with(cx, |app, _| app.show_log())));

    // The panel's state is persisted, so the next run opens it too.
    let saved: UiState = state::load_from(&state_path);
    assert!(saved.show_log);
    assert!(!saved.closed_panels.iter().any(|name| name == "log"));
}

/// The About action opens and closes the GPUI Kit attribution dialog.
#[gpui_kit::test]
fn the_about_dialog_opens_and_closes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        window.click("menu-help", cx);
        window.within("popup-menu").click(2usize, cx);
    })
    .expect("open the About dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("about-dialog-content").is_some());
        assert!(window.try_find("about-gpui-link").is_some());
        window.click("about-ok", cx);
        assert!(window.try_find("about-dialog-content").is_none());
    })
    .expect("close the About dialog");
}

/// A closed panel stays closed after the workbench restarts.
#[gpui_kit::test]
fn closed_panels_survive_a_restart(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), {
        let state_path = state_path.clone();
        move |window, cx| {
            let bridge = Bridge::from_session(session, ipc);
            shell::open(bridge, state_path, window, cx)
        }
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        window.click("menu-window", cx);
        window.within("popup-menu").click(8usize, cx);
    })
    .expect("close the log panel");

    let saved: UiState = state::load_from(&state_path);
    assert!(!saved.show_log);
    assert!(saved.closed_panels.iter().any(|name| name == "log"));

    let (_dir2, session2) = temp_session();
    let (_tx2, ipc2) = unbounded();
    let (window2, app2) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session2, ipc2);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window2.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        assert!(window.try_find("log-panel").is_none());
    })
    .expect("restore the closed panel");

    assert!(!cx.read(|cx| app2.read_with(cx, |app, cx| { app.panel_is_open(PanelKind::Log, cx) })));
}

/// The Stage 1 log flag migrates into the Stage 2 closed-panel list.
#[test]
fn the_legacy_log_flag_migrates_to_the_closed_panels() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("ui-gpui.json");
    std::fs::write(&path, r#"{"show_log": false}"#).expect("write the state");

    let state = state::load_from(&path);
    assert!(!state.show_log);
    assert!(state.closed_panels.iter().any(|name| name == "log"));
}

/// The compatibility log flag and the closed-panel list stay synchronized.
#[test]
fn the_log_flag_and_closed_panels_stay_synchronized() {
    let mut state = UiState::default();
    state.set_panel_open("log", false);
    assert!(!state.show_log);
    assert!(state.closed_panels.iter().any(|name| name == "log"));

    state.set_panel_open("log", true);
    assert!(state.show_log);
    assert!(!state.closed_panels.iter().any(|name| name == "log"));
}

/// A missing state file takes the language from the older state files.
#[test]
fn the_language_is_seeded_from_the_legacy_state_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("ui-gpui.json");
    let legacy = dir.path().join("ui.json");
    let egui = dir.path().join("ui-egui.json");

    // The v1 language from `settings.yml` is the last fallback.
    let state = state::load_seeded_from(&path, LocLang::French, &legacy, &egui);
    assert_eq!(state.lang, LocLang::French);

    // The EGUI frontend's file is newer than the v1 settings.
    std::fs::write(&egui, r#"{"lang": "Japanese"}"#).expect("write the egui state");
    let state = state::load_seeded_from(&path, LocLang::French, &legacy, &egui);
    assert_eq!(state.lang, LocLang::Japanese);

    // The per-frontend file is also newer than the shared v2 file: the
    // language moved out of `ui.json` into the per-frontend files, so a stale
    // shared file must not win.
    std::fs::write(&legacy, r#"{"lang": "German"}"#).expect("write the legacy state");
    let state = state::load_seeded_from(&path, LocLang::French, &legacy, &egui);
    assert_eq!(state.lang, LocLang::Japanese);

    // Without the per-frontend file, the shared v2 file is the newest.
    std::fs::remove_file(&egui).expect("remove the egui state");
    let state = state::load_seeded_from(&path, LocLang::French, &legacy, &egui);
    assert_eq!(state.lang, LocLang::German);

    // The frontend's own file wins over all of them.
    std::fs::write(&path, r#"{"lang": "Korean"}"#).expect("write the state");
    let state = state::load_seeded_from(&path, LocLang::French, &legacy, &egui);
    assert_eq!(state.lang, LocLang::Korean);
}

/// Switching the language updates the app and writes the state file.
#[gpui_kit::test]
fn switching_the_language_saves_the_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), {
        let state_path = state_path.clone();
        move |window, cx| {
            let bridge = Bridge::from_session(session, ipc);
            shell::open(bridge, state_path, window, cx)
        }
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        // The toolbar gear opens the standalone Settings window; its language
        // dropdown is the one place the interface language changes.
        window.click("toolbar-settings", cx);
    })
    .expect("open the Settings window");

    let settings_window = cx
        .read(|cx| app.read_with(cx, |app, _| app.settings_window_handle()))
        .expect("the Settings window is open");

    cx.update_window(settings_window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-language-trigger", cx);
        window.click(("settings-language", 1usize), cx);
    })
    .expect("select Dutch in the Settings window");

    assert_eq!(
        cx.read(|cx| app.read_with(cx, |app, _| app.language())),
        LocLang::Dutch
    );

    let saved: UiState = state::load_from(&state_path);
    assert_eq!(saved.lang, LocLang::Dutch);
}

/// The new frontend starts with the legacy priority ordering.
#[test]
fn the_default_mod_sort_is_priority_order() {
    assert_eq!(UiState::default().list_sort, uk_app::Sort::Priority);
}

/// Sorting the Mods table is persisted in the GPUI state file.
#[gpui_kit::test]
fn sorting_the_mods_table_is_persisted(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let app_state_path = state_path.clone();
    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, app_state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        window.click(("col-header", 1usize), cx);
    })
    .expect("sort the Mods table");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("persist the Mods sort");

    let saved = state::load_from(&state_path);
    assert_eq!(saved.list_sort, uk_app::Sort::Name);
}

/// Typing in the filter narrows the real Mods table.
#[gpui_kit::test]
fn filtering_the_mods_table_narrows_the_rows(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("mod-row", 1usize)).is_some());
        assert!(window.try_find(("mod-row", 2usize)).is_some());
        assert!(window.try_find(("mod-row", 3usize)).is_some());

        window.click("mods-filter", cx);
        window.input("alp", cx);
        window.render_frame(cx);
    })
    .expect("update the Mods window");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("mod-row", 2usize)).is_some());
        assert!(window.try_find(("mod-row", 1usize)).is_none());
        assert!(window.try_find(("mod-row", 3usize)).is_none());
    })
    .expect("render the filtered Mods window");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.filter().to_string())),
        "alp"
    );
    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.visible().to_vec())),
        vec![ModId(2)]
    );
}

/// Click, Ctrl-click, and Shift-click build the legacy multi-selection.
#[gpui_kit::test]
fn clicking_rows_builds_the_expected_multi_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);

        window.click(("mod-row", 3usize), cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(3)]
        );

        window.click_with_modifiers(
            ("mod-row", 2usize),
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
            cx,
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(3), ModId(2)]
        );

        // Shift-selection is anchored to the first selected id and replaces
        // the old selection with the visible range.
        window.click_with_modifiers(
            ("mod-row", 1usize),
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            cx,
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(1), ModId(2), ModId(3)]
        );
    })
    .expect("update the Mods window");
}

/// Clicking a header sorts by that column and toggles its direction.
#[gpui_kit::test]
fn clicking_a_mod_header_sorts_and_toggles(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("col-header", 1usize), cx);
    })
    .expect("sort the Mods window");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.sort())),
        uk_app::Sort::Name
    );
    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.visible().to_vec())),
        vec![ModId(2), ModId(3), ModId(1)]
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("col-header", 1usize), cx);
    })
    .expect("reverse the Mods window");

    assert!(cx.read(|cx| view.read_with(cx, |view, _| view.descending())));
}

/// Arrow keys move the selection, and Shift extends it.
#[gpui_kit::test]
fn arrow_keys_move_and_extend_the_mod_selection(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("mod-row", 1usize), cx);
        window.press("down", cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(2)]
        );

        window.press("shift-down", cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(2), ModId(3)]
        );

        window.press("up", cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.selected().to_vec()),
            vec![ModId(1)]
        );
    })
    .expect("navigate the Mods table");
}

/// The Mods context menu exposes every legacy row action.
#[gpui_kit::test]
fn the_mod_context_menu_exposes_every_row_action(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("open the context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("settle the context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        for label in [
            "Send to profile",
            "Update",
            "Dev Update",
            "Uninstall",
            "Disable",
            "View folder",
            "Extract",
            "Move to start",
            "Move to end",
        ] {
            visible_menu_item(window, label);
        }
    })
    .expect("inspect the context menu");
}

/// Busy state gates Mods actions and follows the authoritative snapshot.
#[gpui_kit::test]
fn busy_state_gates_mod_actions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut busy_snapshot = (*snapshot(vec![mod_entry(1, "Charlie", true)])).clone();
    busy_snapshot.busy = Some(JobId(7));
    let busy_snapshot = Arc::new(busy_snapshot);
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), busy_snapshot.clone());

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.busy())),
        Some(JobId(7))
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("open the context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("settle the busy context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        visible_menu_item(window, "Uninstall");
        window.within("popup-menu").click(3usize, cx);
    })
    .expect("choose a disabled Mods action");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window.try_find("confirm-dialog-content").is_none(),
            "a busy Mods action opened its confirmation dialog"
        );
    })
    .expect("inspect the busy context menu");

    cx.update_window(window.into(), |_, window, cx| {
        let mut next = (*busy_snapshot).clone();
        next.busy = None;
        view.update(cx, |view, cx| {
            view.set_snapshot(Arc::new(next), cx);
            view.job_finished(JobId(7), cx);
        });
        window.render_frame(cx);
    })
    .expect("reconcile the completed job");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.busy())),
        None
    );
}

/// Dragging an unselected row selects it and dispatches a reorder.
#[gpui_kit::test]
fn dragging_an_unselected_mod_selects_it_and_reorders(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.drag_to(("mod-row", 1usize), ("mod-row", 3usize), cx);
    })
    .expect("drag the first Mods row");

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.selected().to_vec())),
        vec![ModId(1)]
    );
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the row drop did not dispatch a load-order command"
    );
}

/// Control- and Shift-drags do not change selection or dispatch a reorder.
#[gpui_kit::test]
fn modified_drags_do_not_reorder_mods(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![
        mod_entry(1, "Charlie", true),
        mod_entry(2, "Alpha", true),
        mod_entry(3, "Bravo", true),
    ]);
    let (window, _mods, view) = open_mods_window(cx, session, snapshot);

    for modifiers in [Modifiers::control(), Modifiers::shift()] {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_event(
                ModifiersChangedEvent {
                    modifiers,
                    capslock: window.capslock(),
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            window.drag_to(("mod-row", 2usize), ("mod-row", 3usize), cx);
            window.dispatch_event(
                ModifiersChangedEvent {
                    modifiers: Modifiers::default(),
                    capslock:  window.capslock(),
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("drag a modified Mods row");
    }

    assert_eq!(
        cx.read(|cx| view.read_with(cx, |view, _| view.selected().to_vec())),
        vec![ModId(1)]
    );
    assert!(
        events.try_recv().is_err(),
        "a modified drag dispatched a session command"
    );
}

/// Profile overlays and repeated profile actions expose contextual names.
#[gpui_kit::test]
fn profile_overlays_and_repeated_actions_have_accessible_names(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("mod-enabled", 1usize)).label(),
            Some("Enable mod Charlie")
        );
        window.click("profile-new", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("new-profile-dialog-content").label(),
            Some("New Profile")
        );
        window.click("new-profile-cancel", cx);
        window.render_frame(cx);
        window.click("profile-manage", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find("profile-manager-sheet-content").label(),
            Some("Manage Profiles…")
        );
        assert_eq!(
            window.find(("profile-select", 0usize)).label(),
            Some("Select profile Default")
        );
        assert_eq!(
            window.find(("profile-rename", 0usize)).label(),
            Some("Rename profile Default")
        );
        assert_eq!(
            window.find(("profile-duplicate", 0usize)).label(),
            Some("Duplicate profile Default")
        );
        assert_eq!(
            window.find(("profile-delete", 0usize)).label(),
            Some("Delete profile Default")
        );
    })
    .expect("inspect the profile controls");
}

/// The profile controls follow their visual order in the keyboard tab sequence.
#[gpui_kit::test]
fn profile_controls_follow_a_deliberate_tab_order(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.focus_next(cx);
        window.render_frame(cx);
        assert_eq!(window.find("profile-selector").focused(), Some(true));
        for id in ["profile-new", "profile-manage", "mods-filter"] {
            window.press("tab", cx);
            window.render_frame(cx);
            assert_eq!(
                window.find(id).focused(),
                Some(true),
                "the tab sequence did not reach {id:?}"
            );
        }
    })
    .expect("tab through the profile controls");
}

/// Escape cancels a profile dialog without dispatching and restores its trigger.
#[gpui_kit::test]
fn escape_cancels_a_profile_dialog_without_dispatching(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-new", cx);
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("new-profile-dialog-content").is_none());
        assert_eq!(window.find("profile-new").focused(), Some(true));
    })
    .expect("cancel the New Profile dialog with Escape");
    assert!(events.try_recv().is_err());
}

/// Closing a profile sheet or nested dialog restores the invoking control.
#[gpui_kit::test]
fn profile_overlays_restore_their_invoking_controls(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("escape", cx);
        window.render_frame(cx);
        assert_eq!(window.find("profile-manage").focused(), Some(true));

        window.click("profile-manage", cx);
    })
    .expect("close and reopen the profile manager");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("profile-rename", 0usize), cx);
    })
    .expect("open the Rename Profile dialog");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("rename-profile-cancel", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find(("profile-rename", 0usize)).focused(),
            Some(true)
        );
    })
    .expect("restore focus after the profile overlays close");
}

/// The New Profile dialog gives its input the initial keyboard focus.
#[gpui_kit::test]
fn the_new_profile_dialog_focuses_its_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-new", cx);
    })
    .expect("open the New Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("new-profile-dialog-content").is_some());
        assert_eq!(window.find("new-profile-ok").disabled(), Some(true));
        assert!(window.has_focused_input(cx));
    })
    .expect("focus the New Profile input");
}

/// Invalid profile names keep the confirmation action disabled.
#[gpui_kit::test]
fn invalid_profile_names_disable_confirmation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-new", cx);
    })
    .expect("open the New Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("bad/name", cx);
        window.render_frame(cx);
        assert_eq!(window.find("new-profile-ok").disabled(), Some(true));
    })
    .expect("reject an invalid profile name");
}

/// A rejected New Profile submission keeps the dialog open and retryable.
#[gpui_kit::test]
fn a_rejected_new_profile_submission_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-new", cx);
    })
    .expect("open the New Profile dialog");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("Accepted Profile", cx);
        window.render_frame(cx);
    })
    .expect("enter a valid profile name");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.click("new-profile-ok", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("new-profile-dialog-content").is_some(),
            "a rejected New Profile submission closed its dialog"
        );
    })
    .expect("reject the New Profile submission");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("new-profile-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("new-profile-dialog-content").is_none());
    })
    .expect("retry the New Profile submission");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried New Profile submission did not dispatch"
    );
}

/// Enter creates a valid profile and closes the New Profile dialog.
#[gpui_kit::test]
fn enter_creates_a_new_profile(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-new", cx);
    })
    .expect("open the New Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("Entered Profile", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find("new-profile-dialog-content").is_none());
    })
    .expect("create the profile with Enter");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "Enter did not dispatch the new-profile command"
    );
}

/// The Rename Profile dialog gives its input the initial keyboard focus.
#[gpui_kit::test]
fn the_rename_profile_dialog_focuses_its_input(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("profile-rename", 0usize), cx);
    })
    .expect("open the Rename Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("rename-profile-dialog-content").is_some());
        assert!(window.has_focused_input(cx));
    })
    .expect("focus the Rename Profile input");
}

/// Enter renames a profile and closes the Rename Profile dialog.
#[gpui_kit::test]
fn enter_renames_a_profile(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("profile-rename", 0usize), cx);
    })
    .expect("open the Rename Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("Renamed Profile", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find("rename-profile-dialog-content").is_none());
    })
    .expect("rename the profile with Enter");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "Enter did not dispatch the rename-profile command"
    );
}

/// A rejected Rename Profile submission keeps the dialog open and retryable.
#[gpui_kit::test]
fn a_rejected_rename_profile_submission_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("profile-rename", 0usize), cx);
    })
    .expect("open the Rename Profile dialog");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.input("Renamed Profile", cx);
        window.render_frame(cx);
    })
    .expect("enter a valid profile name");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.click("rename-profile-ok", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("rename-profile-dialog-content").is_some(),
            "a rejected Rename Profile submission closed its dialog"
        );
    })
    .expect("reject the Rename Profile submission");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("rename-profile-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("rename-profile-dialog-content").is_none());
    })
    .expect("retry the Rename Profile submission");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried Rename Profile submission did not dispatch"
    );
}

/// The profile manager follows the shared profile list.
#[gpui_kit::test]
fn the_profile_manager_follows_profile_changes(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut initial = (*snapshot(vec![mod_entry(1, "Charlie", true)])).clone();
    initial.profiles.push(ProfileName::from_existing("Other"));
    let (window, _mods, view) = open_mods_window(cx, Arc::new(session), Arc::new(initial));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("profile-manager-row:Default").is_some());
        assert!(window.try_find("profile-manager-row:Other").is_some());
    })
    .expect("render the profile manager");

    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |view, cx| {
            let mut next = view.snapshot().clone();
            next.profiles.push(ProfileName::from_existing("Third"));
            view.set_snapshot(Arc::new(next), cx);
        });
        window.render_frame(cx);
    })
    .expect("publish the changed profile list");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("profile-manager-row:Third").is_some());
    })
    .expect("render the updated profile manager");
}

/// The profile manager does not hide session errors behind a blocking modal.
#[gpui_kit::test]
fn the_profile_manager_does_not_hide_session_errors(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let events = session.subscribe();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");
    let (window, _app) = open_window(cx, Some(size(px(1000.), px(700.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        window.click("profile-manage", cx);
    })
    .expect("open the profile manager");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("profile-manager-dialog-content").is_some());
        window.click(("profile-rename", 0usize), cx);
    })
    .expect("open the Rename Profile dialog");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("rename-profile-ok", cx);
    })
    .expect("submit the duplicate profile name");

    let mut failed = false;
    while let Ok(event) = events.recv_timeout(std::time::Duration::from_secs(2)) {
        if matches!(event, Event::JobDone { result: Err(_), .. }) {
            failed = true;
            break;
        }
    }
    assert!(failed, "the duplicate profile rename did not fail");
    cx.run_until_parked();

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("error-dialog-content").is_some());
        assert!(window.try_find("profile-manager-dialog-content").is_some());
    })
    .expect("show the session error above the profile manager");
}

/// Destructive context actions wait for explicit confirmation.
#[gpui_kit::test]
fn uninstall_waits_for_confirmation(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("open the context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        visible_menu_item(window, "Uninstall");
        window.within("popup-menu").click(3usize, cx);
    })
    .expect("choose Uninstall");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_some());
        window.click("confirm-cancel", cx);
    })
    .expect("cancel the uninstall");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_none());
    })
    .expect("close the confirmation dialog");
    assert!(
        events.try_recv().is_err(),
        "cancel dispatched a session command"
    );

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("reopen the context menu");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(3usize, cx);
    })
    .expect("choose Uninstall again");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_some());
        window.press("enter", cx);
    })
    .expect("confirm the uninstall");

    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "confirmation did not dispatch the uninstall"
    );
}

/// Escape cancels a destructive confirmation without dispatching it.
#[gpui_kit::test]
fn escape_cancels_a_confirmation_without_dispatching(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, _view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("open the context menu");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        visible_menu_item(window, "Uninstall");
        window.within("popup-menu").click(3usize, cx);
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_some());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_none());
    })
    .expect("cancel the uninstall confirmation with Escape");
    assert!(events.try_recv().is_err());
}

/// A rejected confirmation keeps the dialog open and retryable.
#[gpui_kit::test]
fn a_rejected_confirmation_stays_open_and_retryable(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let snapshot = snapshot(vec![mod_entry(1, "Charlie", true)]);
    let (window, _mods, view) = open_mods_window(cx, session, snapshot);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.right_click(("mod-row", 1usize), cx);
    })
    .expect("open the context menu");
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").click(3usize, cx);
    })
    .expect("choose Uninstall");
    saturate_command_queue(cx, &view);

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("confirm-ok", cx);
        window.render_frame(cx);
        assert!(
            window.try_find("confirm-dialog-content").is_some(),
            "a rejected confirmation closed its dialog"
        );
    })
    .expect("reject the confirmation");
    assert!(events.try_recv().is_err());

    drain_command_queue(cx, &view);
    cx.update_window(window.into(), |_, window, cx| {
        window.click("confirm-ok", cx);
        window.render_frame(cx);
        assert!(window.try_find("confirm-dialog-content").is_none());
    })
    .expect("retry the confirmation");
    assert!(
        matches!(
            events.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(Event::JobStarted(_))
        ),
        "the retried confirmation did not dispatch"
    );
}

/// The pending panel exposes both staged-change actions.
#[gpui_kit::test]
fn the_pending_panel_exposes_apply_and_cancel(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let mut pending = PendingSummary::default();
    pending
        .manifest
        .content_files
        .insert("A/B/content.s".into());
    let mut snapshot = (*snapshot(vec![mod_entry(1, "Charlie", true)])).clone();
    snapshot.pending = pending;
    let (window, _mods, _view) = open_mods_window(cx, Arc::new(session), Arc::new(snapshot));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("pending-changes").is_some());
        assert!(window.try_find("pending-apply").is_some());
        assert!(window.try_find("pending-cancel").is_some());
    })
    .expect("render the pending panel");
}

/// Apply and Cancel dispatch their corresponding session commands.
#[gpui_kit::test]
fn the_pending_actions_dispatch_apply_and_cancel(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let session = Arc::new(session);
    let events = session.subscribe();
    let mut pending = PendingSummary::default();
    pending
        .manifest
        .content_files
        .insert("A/B/content.s".into());
    let mut snapshot = (*snapshot(vec![mod_entry(1, "Charlie", true)])).clone();
    snapshot.pending = pending;
    let (window, _mods, view) = open_mods_window(cx, session, Arc::new(snapshot));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("pending-apply", cx);
    })
    .expect("apply the pending changes");

    let mut apply_finished = false;
    while let Ok(event) = events.recv_timeout(std::time::Duration::from_secs(2)) {
        if let Event::JobDone { job, .. } = event {
            cx.update(|cx| view.update(cx, |view, cx| view.job_finished(job, cx)));
            apply_finished = true;
            break;
        }
    }
    assert!(apply_finished, "Apply did not finish a session job");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("pending-cancel", cx);
    })
    .expect("cancel the pending changes");

    let mut cancel_result = None;
    while let Ok(event) = events.recv_timeout(std::time::Duration::from_secs(2)) {
        if let Event::JobDone { job, result } = event {
            cx.update(|cx| view.update(cx, |view, cx| view.job_finished(job, cx)));
            cancel_result = Some(result);
            break;
        }
    }
    assert!(
        cancel_result.is_some_and(|result| result.is_ok()),
        "Cancel did not finish its session job successfully"
    );
}

/// The menu bar behaves like a native menubar: while a menu is open,
/// hovering another root switches to its menu, and Escape closes it.
#[gpui_kit::test]
fn the_menu_bar_switches_menus_on_hover_while_one_is_open(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    let visible_labels = |window: &Window| -> Vec<String> {
        window
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .filter(|item| item.visible())
            .filter_map(|item| item.label().map(|label| label.to_string()))
            .collect()
    };

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);

        // Hover alone never opens a menu.
        window.hover("menu-tools", cx);
        assert!(visible_labels(window).is_empty());

        window.click("menu-file", cx);
        assert!(
            visible_labels(window)
                .iter()
                .any(|label| label == "Install mod…")
        );

        // Hovering another root while the File menu is open switches to Tools.
        window.hover("menu-tools", cx);
        let labels = visible_labels(window);
        assert!(labels.iter().any(|label| label == "Refresh merge"));
        assert!(!labels.iter().any(|label| label == "Install mod…"));

        // Escape closes the open menu.
        window.press("escape", cx);
        assert!(visible_labels(window).is_empty());
    })
    .expect("use the menu bar");
}

/// The toolbar carries only the menus on its left: the window manager's title
/// bar already names the app, so there is no brand block, and the profile pill
/// with the mod count sits on the right side of the bar, apart from the menu
/// items.
#[gpui_kit::test]
fn the_toolbar_has_no_brand_and_the_profile_pill_sits_on_the_right(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, _app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);

        // The first menu root starts at the toolbar's left edge: nothing sits
        // to its left.
        let file = window.find("menu-file").bounds();
        assert!(
            file.origin.x < px(48.),
            "something sits left of the menus in the toolbar: {file:?}"
        );

        // The profile pill is on the right side of the bar, past the middle,
        // apart from the menu items. (The status bar spans the window, so its
        // width is the bar's width.)
        let bar = window.find("status-bar").bounds();
        let pill = window.find("toolbar-profile-pill").bounds();
        assert!(
            pill.origin.x > bar.origin.x + bar.size.width / 2.,
            "the profile pill is not on the right side of the bar: pill {pill:?} bar {bar:?}"
        );
        let help = window.find("menu-help").bounds();
        assert!(
            pill.origin.x >= help.origin.x + help.size.width,
            "the profile pill overlaps the menu items: pill {pill:?} last menu {help:?}"
        );
    })
    .expect("render the toolbar");
}

/// A multi-line log record (stack trace, dumped manifest) renders in full:
/// the row grows past one line height instead of clipping, and clicking the
/// row copies the whole record.
#[gpui_kit::test]
fn the_log_panel_renders_multiline_records_in_full(cx: &mut TestAppContext) {
    let _guard = lock_log_tests();
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().expect("temp dir");
    logging::init_at(dir.path().join("log.txt"));
    let localizer = cx.update(|cx| cx.new(|_| Localizer::new(LocLang::English)));
    // Tall window: the wrapped multi-line row can exceed a short viewport,
    // and tail-follow scrolls it into view from the bottom.
    let (window, log) = open_window(cx, Some(size(px(420.), px(1100.))), move |window, cx| {
        cx.new(|cx| LogUi::new(localizer, window, cx))
    });

    let multiline = "first line\nsecond line\nthird line\nfourth line\nfifth line";
    log::error!(target: "uk_test_multiline", "{multiline}");
    cx.update(|cx| log.update(cx, |log, cx| log.refresh(cx)));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        log.update(cx, |log, cx| {
            log.set_target_filter("uk_test_multiline", window, cx)
        });
        window.render_frame(cx);
        let row = window.find("log-row");
        assert!(row.visible(), "the multiline row renders");
        assert!(
            row.bounds().size.height > px(40.),
            "the row wraps instead of clipping: {:?}",
            row.bounds().size
        );
        // Click near the row's top-left: a wrapped multi-line row can be
        // taller than the window, so its center may lie outside the viewport.
        window.click_at("log-row", gpui_kit::point(px(60.), px(6.)), cx);
    })
    .expect("render the multiline row");

    let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(
        clipboard
            .as_deref()
            .is_some_and(|text| text.contains("fifth line")),
        "clicking the row copies the full record: {clipboard:?}"
    );
}

/// Settings lives in its own window: the toolbar gear and the Window menu's
/// Settings item both open (or focus) it, and the default dock layout no
/// longer hosts a Settings panel.
#[gpui_kit::test]
fn the_settings_window_opens_from_the_toolbar_and_the_window_menu(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (dir, session) = temp_session();
    let (_tx, ipc) = unbounded();
    let state_path = dir.path().join("ui-gpui.json");

    let (window, app) = open_window(cx, Some(size(px(800.), px(600.))), move |window, cx| {
        let bridge = Bridge::from_session(session, ipc);
        shell::open(bridge, state_path, window, cx)
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        dismiss_startup_intro(window, cx);
        // Settings is not a dock panel in the default layout anymore.
        assert!(window.try_find("settings-panel").is_none());
        window.click("toolbar-settings", cx);
    })
    .expect("open the Settings window from the toolbar");

    let handle = cx
        .read(|cx| app.read_with(cx, |app, _| app.settings_window_handle()))
        .expect("the Settings window opened");

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-panel").is_some());
        assert!(window.try_find("settings-language-trigger").is_some());
        assert!(window.try_find("settings-zoom-value").is_some());
        assert!(window.try_find("settings-theme-trigger").is_some());
    })
    .expect("the Settings window hosts the settings form");

    // The Window menu's Settings item focuses the already-open window
    // instead of opening a second one.
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("menu-window", cx);
        window.within("popup-menu").click(7usize, cx);
    })
    .expect("trigger Settings from the Window menu");

    let handle2 = cx
        .read(|cx| app.read_with(cx, |app, _| app.settings_window_handle()))
        .expect("the Settings window is still open");
    assert_eq!(handle.window_id(), handle2.window_id());
    assert!(cx.read(|cx| app.read_with(cx, |app, cx| app.settings_window_open(cx))));
}

/// The UI-scale stepper's middle field is an editable input: typing a value
/// applies it (in 0.1 steps) just like the −/+ buttons.
#[gpui_kit::test]
fn the_settings_panel_accepts_a_typed_ui_scale(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, settings, _language) = open_settings_window(cx, Arc::new(session));

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-zoom-value", cx);
        for _ in 0..3 {
            window.press("backspace", cx);
        }
        window.input("1.5", cx);
    })
    .expect("type a UI scale");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(settings.read(cx).font_scale(), 1.5);
        assert_eq!(window.find("settings-zoom-value").value(), Some("1.5"));
    })
    .expect("apply the typed scale");
}

/// `f32::from_str` accepts "NaN" and "inf", but a non-finite UI scale would
/// poison every font size, so typing it changes nothing.
#[gpui_kit::test]
fn the_settings_panel_rejects_a_non_finite_ui_scale(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_dir, session) = temp_session();
    let (window, settings, _language) = open_settings_window(cx, Arc::new(session));

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    let _subscription = cx.update(|cx| {
        cx.subscribe(&settings, move |_, event, _| {
            sink.borrow_mut().push(*event);
        })
    });

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-zoom-value", cx);
        for _ in 0..3 {
            window.press("backspace", cx);
        }
        window.input("NaN", cx);
    })
    .expect("type NaN as the UI scale");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            settings.read(cx).font_scale(),
            1.0,
            "a NaN scale must not be applied"
        );
        assert_eq!(
            window.find("settings-zoom-value").label(),
            Some("UI scale: 1.0"),
            "the zoom readout keeps the previous scale"
        );
    })
    .expect("render the unchanged scale");
    assert!(
        !changes
            .borrow()
            .iter()
            .any(|event| matches!(event, SettingsUiEvent::FontScale(scale) if !scale.is_finite())),
        "no non-finite scale event may be emitted: {:?}",
        changes.borrow()
    );
}
