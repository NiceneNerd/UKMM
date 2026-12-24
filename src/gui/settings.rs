#![allow(unstable_name_collisions)]
use uk_localization::string_ext::LocString;
use std::{
    ops::Deref,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use anyhow::Result;
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use uk_content::{constants::Language, prelude::Endian};
use uk_localization::LocLang;
use uk_manager::{settings::{DeployConfig, Platform, PlatformSettings}};
use uk_manager::settings::UpdatePreference;
use uk_reader::ResourceReader;
use uk_ui::{
    egui::{self, Align, Checkbox, Button, InnerResponse, Layout, RichText, TextStyle, Ui},
    ext::UiExt,
    icons::{self, IconButtonExt},
    visuals::Theme,
};
use uk_util::OptionResultExt;

use super::{App, Message};

fn render_setting<R>(
    name: &str,
    description: &str,
    ui: &mut Ui,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let _icon_height = ui.text_style_height(&TextStyle::Small);
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).family(egui::FontFamily::Name("Bold".into())));
        ui.add(
            Button::image(icons::get_icon(ui.ctx(), icons::Icon::Info))
                .frame(false)
                .image_tint_follows_text_color(true),
        )
        .on_hover_text(description);
    });
    ui.horizontal(|ui| add_contents(ui))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type")]
pub enum DumpType {
    Unpacked {
        host_path:   PathBuf,
        content_dir: Option<PathBuf>,
        update_dir:  Option<PathBuf>,
        aoc_dir:     Option<PathBuf>,
    },
    ZArchive {
        content_dir: PathBuf,
        update_dir:  PathBuf,
        aoc_dir:     Option<PathBuf>,
        host_path:   PathBuf,
    },
    Packages {
        base:    PathBuf,
        update:  Option<PathBuf>,
        dlc:     Option<PathBuf>,
        keys:    PathBuf,
    },
}

impl DumpType {
    pub fn host_path(&self) -> &Path {
        match self {
            DumpType::Unpacked { host_path, .. } => host_path.as_path(),
            DumpType::ZArchive { host_path, .. } => host_path.as_path(),
            DumpType::Packages { base, .. } => base.as_path(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            DumpType::Unpacked {
                content_dir,
                update_dir,
                aoc_dir,
                ..
            } => {
                content_dir
                    .as_ref()
                    .map(|d| d.as_os_str().is_empty())
                    .unwrap_or(true)
                    && update_dir
                        .as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
                    && aoc_dir
                        .as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
            }
            DumpType::ZArchive { host_path, .. } => host_path.as_os_str().is_empty(),
            DumpType::Packages {
                base,
                update,
                dlc,
                keys,
            } => {
                base.as_os_str().is_empty()
                    && update.as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
                    && dlc.as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
                    && keys.as_os_str().is_empty()
            }
        }
    }
}

impl From<&ResourceReader> for DumpType {
    fn from(reader: &ResourceReader) -> Self {
        serde_json::from_str(&reader.source_ser()).unwrap()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformSettingsUI {
    pub language: Language,
    pub profile: String,
    pub dump: DumpType,
    pub deploy_config: DeployConfig,
}

impl Default for PlatformSettingsUI {
    fn default() -> Self {
        PlatformSettingsUI {
            language: Language::USen,
            profile: "Default".into(),
            dump: DumpType::Unpacked {
                host_path:   Default::default(),
                content_dir: Default::default(),
                update_dir:  Default::default(),
                aoc_dir:     Default::default(),
            },
            deploy_config: Default::default(),
        }
    }
}

impl TryFrom<PlatformSettingsUI> for PlatformSettings {
    type Error = anyhow::Error;

    fn try_from(settings: PlatformSettingsUI) -> Result<Self> {
        let dump = match settings.dump {
            DumpType::Unpacked {
                content_dir,
                update_dir,
                aoc_dir,
                ..
            } => {
                let endian = content_dir
                    .as_ref()
                    .and_then(|p| p.to_string_lossy()
                        .contains("content")
                        .then_some(Endian::Big)
                        .or(Some(Endian::Little))
                    )
                    .ok_or_else(||
                        uk_reader::ROMError::MissingDumpDir(
                            "Base",
                            content_dir.clone().unwrap_or_default()
                        )
                    )?;
                Arc::new(ResourceReader::from_unpacked_dirs(
                    content_dir,
                    update_dir,
                    aoc_dir,
                    endian,
                )?)
            }
            DumpType::ZArchive { host_path, .. } => {
                Arc::new(ResourceReader::from_zarchive(host_path)?)
            }
            DumpType::Packages { base, update, dlc, keys } => {
                Arc::new(ResourceReader::from_packages(base, update, dlc, keys)?)
            }
        };
        Ok(Self {
            language: settings.language,
            profile: settings.profile.into(),
            dump,
            deploy_config: if settings.deploy_config.output.as_os_str().is_empty() {
                None
            } else {
                Some(settings.deploy_config)
            },
        })
    }
}

impl From<&PlatformSettings> for PlatformSettingsUI {
    fn from(settings: &PlatformSettings) -> Self {
        Self {
            language: settings.language,
            profile: settings.profile.to_string(),
            dump: settings.dump.as_ref().into(),
            deploy_config: settings.deploy_config.as_ref().cloned().unwrap_or_default(),
        }
    }
}

impl PartialEq<PlatformSettings> for PlatformSettingsUI {
    fn eq(&self, other: &PlatformSettings) -> bool {
        self.language == other.language
            && other.deploy_config.contains(&self.deploy_config)
            && self.dump.host_path() == other.dump.source().host_path()
    }
}

pub static CONFIG: LazyLock<RwLock<FxHashMap<Platform, PlatformSettingsUI>>> =
    LazyLock::new(|| RwLock::new(Default::default()));

fn render_deploy_config(config: &mut DeployConfig, platform: Platform, ui: &mut Ui) -> bool {
    ui.label("Settings_Platform_Deploy".localize());
    let mut changed = false;
    ui.group(|ui| {
        let width = ui.available_width().max(0.0);
        ui.allocate_space([width, 0.0].into());
        let mut name = "Settings_Platform_Deploy_Method".localize();
        let mut description = "Settings_Platform_Deploy_Method_Desc".localize();
        render_setting(
            &name,
            &description,
            ui,
            |ui| {
                changed |= ui
                    .radio_value(
                        &mut config.method,
                        uk_manager::settings::DeployMethod::Copy,
                        "Settings_Platform_Deploy_Method_Copy".localize(),
                    )
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut config.method,
                        uk_manager::settings::DeployMethod::HardLink,
                        "Settings_Platform_Deploy_Method_HardLink".localize(),
                    )
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut config.method,
                        uk_manager::settings::DeployMethod::Symlink,
                        "Settings_Platform_Deploy_Method_Symlink".localize(),
                    )
                    .changed();
            },
        );
        name = "Settings_Platform_Deploy_Layout".localize();
        description = match platform {
            Platform::WiiU => "Settings_Platform_Deploy_Layout_WiiU_Desc".localize(),
            Platform::Switch => "Settings_Platform_Deploy_Layout_NX_Desc".localize(),
        };
        render_setting(
            &name,
            &description,
            ui,
            |ui| {
                changed |= ui
                    .radio_value(
                        &mut config.layout,
                        uk_manager::settings::DeployLayout::WithoutName,
                        match platform {
                            Platform::WiiU =>
                                "Settings_Platform_Deploy_Layout_WiiU_WithoutName".localize(),
                            Platform::Switch =>
                                "Settings_Platform_Deploy_Layout_NX_WithoutName".localize(),
                        },
                    )
                    .changed();
                changed |= ui
                    .radio_value(
                        &mut config.layout,
                        uk_manager::settings::DeployLayout::WithName,
                        match platform {
                            Platform::WiiU =>
                                "Settings_Platform_Deploy_Layout_WiiU_WithName".localize(),
                            Platform::Switch =>
                                "Settings_Platform_Deploy_Layout_NX_WithName".localize(),
                        },
                    )
                    .changed();
            }
        );
        name = "Settings_Platform_Deploy_Auto".localize();
        description = "Settings_Platform_Deploy_Auto_Desc".localize();
        render_setting(
            &name,
            &description,
            ui,
            |ui| {
                changed |= ui.checkbox(&mut config.auto, "").changed();
            },
        );
        if platform == Platform::WiiU {
            name = "Settings_Platform_Deploy_Rules".localize();
            description = "Settings_Platform_Deploy_Rules_Desc".localize();
            render_setting(
                &name,
                &description,
                ui,
                |ui| {
                    changed |= ui.checkbox(&mut config.cemu_rules, "").changed();
                },
            );
            ui.add_space(8.0);
        }
        name = "Settings_Platform_Deploy_Output".localize();
        description = "Settings_Platform_Deploy_Output_Desc".localize();
        render_setting(
            &name,
            &description,
            ui,
            |ui| {
                changed |= ui.folder_picker(&mut config.output).changed();
            },
        );
        name = "Settings_Platform_Deploy_Emu".localize();
        description = "Settings_Platform_Deploy_Emu_Desc".localize();
        render_setting(
            &name,
            &description,
            ui,
            |ui| {
                changed |= ui
                    .file_picker_string(config.executable.get_or_insert_default())
                    .changed();
            },
        );
    });
    changed
}

fn render_platform_config(
    config: &mut Option<PlatformSettings>,
    platform: Platform,
    ui: &mut Ui,
) -> bool {
    let mut changed = false;
    let mut conf_lock = CONFIG.write();
    let current_config = conf_lock
        .entry(platform)
        .or_insert_with(|| config.as_ref().map(|c| c.into()).unwrap_or_default());
    let settings_platform: Option<PlatformSettingsUI> = config.as_ref().map(|c| c.into());
    let mut name = "Settings_Platform_Language".localize();
    let mut description = "Settings_Platform_Language_Desc".localize();
    render_setting(
        &name,
        &description,
        ui,
        |ui| {
            egui::ComboBox::new(format!("lang-{platform}"), "")
                .selected_text(current_config.language.to_str())
                .show_ui(ui, |ui| {
                    Language::iter().for_each(|lang| {
                        changed |= ui
                            .selectable_value(&mut current_config.language, *lang, lang.to_str())
                            .changed();
                    });
                });
        },
    );
    ui.add_space(8.0);
    ui.label("Settings_Platform_Dump".localize());
    ui.group(|ui| {
        let width = ui.available_width().max(0.0);
        ui.allocate_space([width, 0.0].into());
        match platform {
            Platform::WiiU => {
                name = "Settings_Platform_Dump_Type".localize();
                description = "Settings_Platform_Dump_Type_WiiU_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        if ui
                            .radio(
                                matches!(current_config.dump, DumpType::Unpacked { .. }),
                                "Settings_Platform_Dump_Type_Unpacked".localize()
                            )
                            .clicked()
                        {
                            current_config.dump = DumpType::Unpacked {
                                host_path:   Default::default(),
                                content_dir: Default::default(),
                                update_dir:  Default::default(),
                                aoc_dir:     Default::default(),
                            };
                            changed = true;
                        }
                        if ui
                            .radio(
                                matches!(current_config.dump, DumpType::ZArchive { .. }),
                                "Settings_Platform_Dump_Type_WUA".localize()
                            )
                            .clicked()
                        {
                            current_config.dump = DumpType::ZArchive {
                                content_dir: Default::default(),
                                update_dir:  Default::default(),
                                aoc_dir:     Default::default(),
                                host_path:   Default::default(),
                            };
                            changed = true;
                        }
                    },
                );
            },
            Platform::Switch => {
                name = "Settings_Platform_Dump_Type".localize();
                description = "Settings_Platform_Dump_Type_NX_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        if ui
                            .radio(
                                matches!(current_config.dump, DumpType::Unpacked { .. }),
                                "Settings_Platform_Dump_Type_Unpacked".localize()
                            )
                            .clicked()
                        {
                            current_config.dump = DumpType::Unpacked {
                                host_path:   Default::default(),
                                content_dir: Default::default(),
                                update_dir:  Default::default(),
                                aoc_dir:     Default::default(),
                            };
                            changed = true;
                        }
                        if ui
                            .radio(
                                matches!(current_config.dump, DumpType::Packages { .. }),
                                "Settings_Platform_Dump_Type_Packages".localize()
                            )
                            .clicked()
                        {
                            current_config.dump = DumpType::Packages {
                                base: Default::default(),
                                update: Default::default(),
                                dlc: Default::default(),
                                keys: Default::default(),
                            };
                            changed = true;
                        }
                    },
                );
            }
        }
        match &mut current_config.dump {
            DumpType::Unpacked {
                host_path,
                content_dir,
                update_dir,
                aoc_dir,
            } => {
                (name, description) = match platform {
                    Platform::WiiU => (
                        "Settings_Platform_Dump_WiiU_Base".localize(),
                        "Settings_Platform_Dump_WiiU_Base_Desc".localize()
                    ),
                    Platform::Switch => (
                        "Settings_Platform_Dump_NX_Base".localize(),
                        "Settings_Platform_Dump_NX_Base_Desc".localize()
                    ),
                };
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        if ui
                            .folder_picker(content_dir.get_or_insert_default())
                            .changed()
                        {
                            *host_path = "/".into();
                        }
                    },
                );
                if platform == Platform::WiiU {
                    name = "Settings_Platform_Dump_Update".localize();
                    description = "Settings_Platform_Dump_Update_Desc".localize();
                    render_setting(
                        &name,
                        &description,
                        ui,
                        |ui| {
                            if ui
                                .folder_picker(update_dir.get_or_insert_default())
                                .changed()
                            {
                                *host_path = "/".into();
                            }
                        },
                    );
                }
                name = "Settings_Platform_Dump_DLC".localize();
                description = match platform {
                    Platform::WiiU => "Settings_Platform_Dump_DLC_WiiU_Desc".localize(),
                    Platform::Switch => "Settings_Platform_Dump_DLC_NX_Desc".localize(),
                };
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        if ui.folder_picker(aoc_dir.get_or_insert_default()).changed() {
                            *host_path = "/".into();
                        }
                    },
                );
            }
            DumpType::ZArchive {
                content_dir: _,
                update_dir: _,
                aoc_dir: _,
                host_path,
            } => {
                name = "Settings_Platform_Dump_WUA".localize();
                description = "Settings_Platform_Dump_WUA_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        ui.file_picker(host_path);
                    },
                );
            }
            DumpType::Packages {
                base,
                update,
                dlc,
                keys
            } => {
                name = "Settings_Platform_Dump_Packages_Base".localize();
                description = "Settings_Platform_Dump_Packages_Base_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        ui.file_picker(base);
                    },
                );
                name = "Settings_Platform_Dump_Packages_Update".localize();
                description = "Settings_Platform_Dump_Packages_Update_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        ui.file_picker(update.get_or_insert_default());
                    },
                );
                name = "Settings_Platform_Dump_Packages_DLC".localize();
                description = "Settings_Platform_Dump_Packages_DLC_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        ui.file_picker(dlc.get_or_insert_default());
                    },
                );
                name = "Settings_Platform_Dump_Packages_Keys".localize();
                description = "Settings_Platform_Dump_Packages_Keys_Desc".localize();
                render_setting(
                    &name,
                    &description,
                    ui,
                    |ui| {
                        ui.file_picker(keys);
                    },
                );
            }
        }
    });
    changed |= settings_platform.map(|p| p.dump != current_config.dump)
        .unwrap_or_default();
    changed |= render_deploy_config(&mut current_config.deploy_config, platform, ui);
    changed
}

impl App {
    pub fn render_settings(&mut self, ui: &mut Ui) {
        egui::Frame::NONE.inner_margin(4.0).show(ui, |ui| {
            let mut wiiu_changed = false;
            let mut switch_changed = false;
            let scroll_height = ui.available_height() - 38.0_f32;
            egui::ScrollArea::vertical().auto_shrink(
                [false, false]
            ).max_height(scroll_height).show(ui, |ui| {
                ui.vertical(|ui| {
                    let settings = &mut self.temp_settings;
                    let mut theme_change: Option<Theme> = None;
                    let mut lang_change: Option<LocLang> = None;
                    egui::CollapsingHeader::new("Settings_General".localize())
                        .default_open(true)
                        .show(ui, |ui| {
                            if ui
                                .icon_text_button("Settings_Migrate".localize(), icons::Icon::Import)
                                .clicked()
                            {
                                self.channel
                                    .0
                                    .clone()
                                    .send(Message::MigrateBcml)
                                    .expect("Broken channel");
                            }
                            if ui
                                .button("Settings_OneClick".localize())
                                .on_hover_text("Settings_OneClick_Desc".localize())
                                .clicked()
                            {
                                match crate::gui::tasks::register_handlers() {
                                    Ok(()) => log::info!("GameBanana 1-click handler registered"),
                                    Err(e) => {
                                        self.channel
                                            .0
                                            .clone()
                                            .send(Message::Error(e))
                                            .expect("Broken channel")
                                    }
                                }
                            }
                            let mut name = "Settings_Zoom".localize();
                            let mut description = "Settings_Zoom_Description".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    ui.add(egui::Slider::new(
                                        &mut settings.zoom_factor,
                                        0.1_f32..=2.0_f32)
                                        .update_while_editing(false)
                                        .fixed_decimals(1)
                                        .step_by(0.1))
                                }
                            );
                            name = "Settings_Theme".localize();
                            description = "Settings_Theme_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    egui::ComboBox::new("ui-theme", "")
                                        .selected_text(self.theme.name())
                                        .show_ui(ui, |ui| {
                                            let mut current_theme = self.theme;
                                            for theme in Theme::iter() {
                                                if ui
                                                    .selectable_value(
                                                        &mut current_theme,
                                                        theme,
                                                        theme.name(),
                                                    )
                                                    .clicked()
                                                {
                                                    theme_change = Some(theme);
                                                }
                                            }
                                        });
                                }
                            );
                            name = "Settings_Language".localize();
                            description = "Settings_Language_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    egui::ComboBox::new("lang-ukmm", "")
                                        .selected_text(settings.lang.to_str())
                                        .show_ui(ui, |ui| {
                                            for lang in LocLang::iter() {
                                                if ui
                                                    .selectable_value(
                                                        &mut settings.lang,
                                                        *lang,
                                                        lang.to_str()
                                                    )
                                                    .changed()
                                                {
                                                    lang_change = Some(*lang);
                                                }
                                            };
                                        });
                                },
                            );
                            name = "Settings_Mode".localize();
                            description = "Settings_Mode_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    ui.radio_value(
                                        &mut settings.current_mode,
                                        Platform::WiiU,
                                        "Settings_Mode_WiiU".localize(),
                                    );
                                    ui.radio_value(
                                        &mut settings.current_mode,
                                        Platform::Switch,
                                        "Settings_Mode_Switch".localize(),
                                    );
                                },
                            );
                            name = "Settings_Storage".localize();
                            description = "Settings_Storage_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    ui.folder_picker(&mut settings.storage_dir);
                                },
                            );
                            name = "Settings_Sys7z".localize();
                            description = "Settings_Sys7z_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| ui.checkbox(&mut settings.system_7z, ""),
                            );
                            name = "Settings_Update".localize();
                            description = "Settings_Update_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| {
                                    egui::ComboBox::new("check-updates", "")
                                        .selected_text(settings.check_updates.to_str())
                                        .show_ui(ui, |ui| {
                                            for pref in UpdatePreference::iter() {
                                                ui.selectable_value(
                                                    &mut settings.check_updates,
                                                    *pref,
                                                    pref.to_str()
                                                );
                                            };
                                        });
                                },
                            );
                            name = "Settings_Changelog".localize();
                            description = "Settings_Changelog_Desc".localize();
                            render_setting(
                                &name,
                                &description,
                                ui,
                                |ui| ui.add(Checkbox::new(&mut settings.show_changelog, "")),
                            );
                        });
                    egui::CollapsingHeader::new("Settings_Config_WiiU".localize()).show(ui, |ui| {
                        if ui
                            .icon_text_button(
                                "Settings_Config_WiiU_ImportCemu".localize(),
                                icons::Icon::Import
                            )
                            .clicked()
                        {
                            self.channel
                                .0
                                .clone()
                                .send(Message::ImportCemu)
                                .expect("Broken channel");
                        }
                        wiiu_changed =
                            render_platform_config(&mut settings.wiiu_config, Platform::WiiU, ui);
                    });
                    egui::CollapsingHeader::new("Settings_Config_NX".localize()).show(ui, |ui| {
                        switch_changed =
                            render_platform_config(&mut settings.switch_config, Platform::Switch, ui);
                    });
                    if let Some(theme) = theme_change {
                        self.do_update(Message::SetTheme(theme));
                    }
                    if let Some(lang) = lang_change {
                        self.do_update(Message::SetLanguage(lang));
                    }
                });
                switch_changed |= {
                    match (
                        CONFIG.read().get(&Platform::Switch),
                        self.temp_settings.switch_config.as_ref(),
                    ) {
                        (None, None) | (None, Some(_)) => false,
                        (Some(config), None) => {
                            !config.dump.is_empty()
                                || !config.deploy_config.output.as_os_str().is_empty()
                        }
                        (Some(tmp_config), Some(config)) => tmp_config.ne(config),
                    }
                };
                wiiu_changed |= {
                    match (
                        CONFIG.read().get(&Platform::WiiU),
                        self.temp_settings.wiiu_config.as_ref(),
                    ) {
                        (None, None) | (None, Some(_)) => false,
                        (Some(config), None) => {
                            !config.dump.is_empty()
                                || !config.deploy_config.output.as_os_str().is_empty()
                        }
                        (Some(tmp_config), Some(config)) => tmp_config.ne(config),
                    }
                };
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let platform_config_changed =
                        self.temp_settings.ne(self.core.settings().deref())
                            || wiiu_changed
                            || switch_changed;
                    ui.add_enabled_ui(platform_config_changed, |ui| {
                        if ui.button("Generic_Save".localize()).clicked() {
                            if wiiu_changed {
                                let wiiu_config_ui =
                                    CONFIG.write().get(&Platform::WiiU).unwrap().clone();
                                let wiiu_config = wiiu_config_ui.try_into();
                                match wiiu_config {
                                    Ok(conf) => {
                                        CONFIG.write().remove(&Platform::WiiU);
                                        self.temp_settings.wiiu_config = Some(conf)
                                    }
                                    Err(e) => {
                                        self.do_update(Message::Error(e));
                                        return;
                                    }
                                }
                            }
                            if switch_changed {
                                let switch_config_ui =
                                    CONFIG.write().get(&Platform::Switch).unwrap().clone();
                                let switch_config = switch_config_ui.try_into();
                                match switch_config {
                                    Ok(conf) => {
                                        CONFIG.write().remove(&Platform::Switch);
                                        self.temp_settings.switch_config = Some(conf)
                                    }
                                    Err(e) => {
                                        self.do_update(Message::Error(e));
                                        return;
                                    }
                                }
                            }
                            if self.temp_settings.zoom_factor != self.core.settings().zoom_factor {
                                self.do_update(Message::UpdateZoomFactor(self.temp_settings.zoom_factor));
                            }
                            self.do_update(Message::SaveSettings);
                        }
                        if ui.button("Generic_Reset".localize()).clicked() {
                            self.do_update(Message::SetLanguage(self.core.settings().lang));
                            CONFIG.write().clear();
                            self.do_update(Message::ResetSettings);
                        }
                    });
                    if platform_config_changed {
                        ui.label(
                            RichText::new("Changes to settings have not been saved")
                                .color(uk_ui::visuals::RED)
                                .heading()
                                .size(13.0_f32),
                        );
                    }
                });
            });
        });
    }
}
