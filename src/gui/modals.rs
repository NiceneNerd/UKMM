use std::ops::DerefMut;

use uk_app::model::{Meta, ModCategory, ModPlatform, Platform};
use uk_localization::string_ext::LocString;
use util::SmartStringWrapper;

use super::*;

#[derive(Debug)]
pub struct MetaInputModal {
    meta:   Option<Meta>,
    path:   Option<PathBuf>,
    sender: Sender<Message>,
}

impl MetaInputModal {
    pub fn new(sender: Sender<Message>) -> Self {
        Self {
            meta: None,
            path: None,
            sender,
        }
    }

    pub fn clear(&mut self) {
        self.meta = None;
        self.path = None;
    }

    pub fn take(&mut self) -> Option<Meta> {
        self.meta.take()
    }

    pub fn open(&mut self, path: PathBuf, platform: Platform, suggested_name: &str) {
        let mut meta = Meta::blank(ModPlatform::Specific(platform.into()));
        // Prefill from the session's suggestion (the file stem); fall back
        // to the stem ourselves if it was empty.
        let name = if suggested_name.is_empty() {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            suggested_name.to_owned()
        };
        meta.name = name.replace('_', " ").into();
        self.meta = Some(meta);
        self.path = Some(path);
    }

    pub fn is_open(&self) -> bool {
        self.meta.is_some()
    }

    pub fn ui(&mut self, ctx: &egui::Context) {
        let mut should_clear = false;
        if let Some(meta) = self.meta.as_mut() {
            egui::Window::new("Info_Provide_Label".localize())
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label("Info_Provide_Message".localize());
                    ui.label("Info_Name".localize());
                    ui.text_edit_singleline(&mut SmartStringWrapper(&mut meta.name));
                    ComboBox::new("mod-meta-cat", "Info_Category".localize())
                        .selected_text(meta.category.to_loc_str().localize())
                        .show_ui(ui, |ui| {
                            ModCategory::iter().for_each(|cat| {
                                ui.selectable_value(
                                    &mut meta.category,
                                    *cat,
                                    cat.to_loc_str().localize(),
                                );
                            });
                        });
                    ui.label("Info_Description".localize());
                    ui.small("Generic_MarkdownSupported".localize());
                    let string = ui.create_temp_string(
                        "mod-meta-desc",
                        Some(meta.description.as_str().into()),
                    );
                    if egui::TextEdit::multiline(string.write().deref_mut())
                        .desired_width(f32::INFINITY)
                        .show(ui)
                        .response
                        .changed()
                    {
                        meta.description = string.read().as_str().into();
                    }
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui.button("Generic_OK".localize()).clicked() {
                                    self.sender
                                        .send(Message::OpenMod(
                                            self.path
                                                .take()
                                                .expect("There should be a mod path here"),
                                        ))
                                        .expect("Broken channel");
                                }
                                if ui.button("Generic_Close".localize()).clicked() {
                                    should_clear = true;
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
            if should_clear {
                self.clear();
            }
        }
    }
}

impl App {
    pub fn render_error(&mut self, ctx: &egui::Context) {
        if let Some(err) = self.error.as_ref() {
            let mut chain = err.chain();
            let label = match chain.len() {
                0 | 1 => "An error has occurred. Check the details for more information.".into(),
                _ => unsafe {
                    format!(
                        "{}: {}",
                        // We know these exist because this arm is for when there are 2 or more
                        chain.next().unwrap_unchecked(),
                        chain.next_back().unwrap_unchecked()
                    )
                },
            };
            egui::Window::new("Error_Label".localize())
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .auto_sized()
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    ui.add_space(8.);
                    ui.label(label);
                    ui.add_space(8.);
                    egui::CollapsingHeader::new("Error_Details".localize()).show(ui, |ui| {
                        err.chain().enumerate().for_each(|(i, e)| {
                            ui.label(RichText::new(format!("{i}. {e}")).code());
                        });
                    });
                    ui.add_space(8.);
                    let context = err.chain().find_map(|e| {
                        e.downcast_ref::<uk_app::model::UKError>()
                            .and_then(|e| e.context_data())
                            .map(|context| format!("{context:#?}"))
                            .or_else(|| {
                                e.downcast_ref::<uk_app::error::AppError>()
                                    .and_then(|e| e.context_data())
                                    .map(|context| format!("{context:#?}"))
                            })
                    });
                    if let Some(context) = context {
                        egui::CollapsingHeader::new("Error_Context".localize()).show(ui, |ui| {
                            ui.label(context);
                        });
                    }
                    ui.add_space(8.);
                    let width = ui.min_size().x;
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui.button("Generic_OK".localize()).clicked() {
                                    self.do_update(Message::CloseError);
                                }
                                if ui.button("Generic_Copy".localize()).clicked() {
                                    arboard::Clipboard::new()
                                        .map(|mut clipboard| {
                                            clipboard
                                                .set_text(format!("{err:?}"))
                                                .unwrap_or_default();
                                        })
                                        .unwrap_or_default();
                                    self.do_update(Message::Toast(
                                        "Generic_Copied".localize().into(),
                                    ));
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
        }
    }

    pub fn render_confirm(&mut self, ctx: &egui::Context) {
        let is_confirm = self.confirm.is_some();
        if is_confirm {
            egui::Window::new("Generic_Confirm".localize())
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .auto_sized()
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    ui.add_space(8.);
                    ui.label(&self.confirm.as_ref().unwrap().1);
                    ui.add_space(8.);
                    let width = ui.min_size().x;
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui.button("Generic_OK".localize()).clicked() {
                                    let cmd = self.confirm.take().unwrap().0;
                                    self.session.dispatch(*cmd);
                                }
                                if ui.button("Generic_Close".localize()).clicked() {
                                    self.do_update(Message::CloseConfirm);
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
        }
    }

    pub fn render_new_profile(&mut self, ctx: &egui::Context) {
        let is_open = self.new_profile.is_some();
        if is_open {
            egui::Window::new("Profile_New".localize())
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .auto_sized()
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    ui.add_space(8.);
                    ui.label("Profile_New_Label".localize());
                    ui.add_space(8.);
                    ui.text_edit_singleline(self.new_profile.as_mut().unwrap());
                    let width = ui.min_size().x;
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui
                                    .add_enabled(
                                        !self.new_profile.contains(&String::default()),
                                        egui::Button::new("Generic_OK".localize()),
                                    )
                                    .clicked()
                                    && let Some(name) = self.new_profile.take()
                                {
                                    match ProfileName::parse(&name) {
                                        Ok(profile) => {
                                            self.session.dispatch(Command::CreateProfile(profile));
                                        }
                                        Err(e) => self.error = Some(e),
                                    }
                                }
                                if ui.button("Generic_Close".localize()).clicked() {
                                    self.new_profile = None;
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
        }
    }

    pub fn render_busy(&self, ctx: &egui::Context, _frame: &eframe::Frame) {
        // The busy overlay reads straight from the session snapshot — the
        // frontend never sets its own busy flag.
        if self.snap.busy.is_some() {
            egui::Window::new("Busy_Working".localize())
                .default_size([240., 80.])
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .collapsible(false)
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    let max_width = (ui.available_width() / 2.)
                        .min(ctx.content_rect().size().x - 64.0)
                        .max(0.0);
                    ui.vertical_centered(|ui| {
                        let text_height = ui.text_style_height(&TextStyle::Body) * 2.;
                        let padding = (80. - text_height - 8.).max(0.0);
                        ui.allocate_space([max_width, (padding / 2.).max(0.0)].into());
                        ui.horizontal(|ui| {
                            ui.add_space(8.);
                            ui.add(Spinner::new().size(text_height));
                            ui.add_space(8.);
                            ui.vertical(|ui| {
                                ui.label("Busy_Processing".localize());
                                let progress = self
                                    .snap
                                    .progress
                                    .clone()
                                    .or_else(|| crate::logger::LOGGER.get_progress());
                                if let Some(progress) = progress {
                                    ui.add(
                                        Label::new(progress)
                                            .wrap_mode(egui::TextWrapMode::Truncate),
                                    );
                                }
                            });
                            ui.shrink_width_to_current();
                        });
                        ui.allocate_space([0., (padding / 2.).max(0.0)].into());
                    });
                });
        }
    }

    pub fn render_about(&self, ctx: &egui::Context) {
        if self.show_about {
            egui::Window::new("Menu_Help_About".localize())
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .fixed_size([360.0, 240.0])
                .frame(Frame::window(&ctx.style()).inner_margin(8.))
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.vertical_centered(|ui| {
                        ui.strong_heading("U-King Mod Manager");
                        ui.label(crate::COPYRIGHT);
                        let ver = "Info_Version".localize();
                        let ver_no = env!("CARGO_PKG_VERSION");
                        ui.label(format!("{ver} {ver_no}"));
                    });
                    egui::Grid::new("about_box").num_columns(2).show(ui, |ui| {
                        ui.label("GitHub:");
                        if ui.link("https://github.com/NiceneNerd/UKMM").clicked() {
                            uk_app::host::shell::open_url("https://github.com/NiceneNerd/UKMM");
                        }
                        ui.end_row();
                        ui.label("Menu_Help_About_GUI".localize());
                        if ui.link("egui").clicked() {
                            uk_app::host::shell::open_url("https://github.com/emilk/egui");
                        }
                        ui.end_row();
                    });
                    let width = ui.min_size().x;
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if ui.button("Generic_OK".localize()).clicked() {
                                    self.do_update(Message::CloseAbout);
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
        }
    }

    pub fn render_profile_menu(&mut self, ui: &mut Ui) {
        Frame::NONE
            .inner_margin(Margin {
                left: 2,
                ..Default::default()
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let current_profile = self.snap.profile.as_str().to_owned();
                    ComboBox::from_id_salt("profiles")
                        .selected_text(&current_profile)
                        .show_ui(ui, |ui| {
                            // The profile list comes from the snapshot, not a
                            // per-frame fs read (GUI_REF §22.25).
                            self.snap.profiles.iter().for_each(|profile| {
                                if ui
                                    .selectable_label(
                                        profile.as_str() == current_profile,
                                        profile.as_str(),
                                    )
                                    .clicked()
                                    && current_profile != profile.as_str()
                                {
                                    self.session.dispatch(Command::SwitchProfile(
                                        ProfileName::from_existing(profile.as_str()),
                                    ));
                                }
                            });
                        })
                        .response
                        .on_hover_text("Profile_Select".localize());
                    if ui
                        .icon_button(Icon::Add)
                        .on_hover_text("Profile_New".localize())
                        .clicked()
                    {
                        self.do_update(Message::NewProfile);
                    };
                    if ui
                        .icon_button(Icon::Menu)
                        .on_hover_text("Profile_Manage".localize())
                        .clicked()
                    {
                        self.profiles_state.borrow_mut().show = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.);
                        let filter = self.mod_list_filter.to_lowercase();
                        ui.label(
                            RichText::new(format!(
                                "{} {} / {} {} / {} {}",
                                self.snap.entries.iter().filter(|e| e.enabled).count(),
                                "Profile_ActiveMods_2".localize(),
                                self.snap.entries.len(),
                                "Profile_ActiveMods_1".localize(),
                                self.snap
                                    .entries
                                    .iter()
                                    .filter(|e| e.meta.name.to_lowercase().contains(&filter))
                                    .count(),
                                "Profile_ActiveMods_3".localize(),
                            ))
                            .strong(),
                        );
                        ui.add_space(20.);
                        if ui.text_edit_singleline(&mut self.mod_list_filter).changed() {
                            self.visible_dirty = true;
                        }
                        ui.label(RichText::new("Mod_Filter".localize()).strong());
                    });
                });
            });
    }

    pub fn render_pending(&self, ui: &mut Ui) {
        if !self.snap.pending.is_empty() {
            egui::Window::new("Pending_Changes".localize())
                .anchor(Align2::RIGHT_BOTTOM, [-32.0, -32.0])
                .collapsible(true)
                .show(ui.ctx(), |ui| {
                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                        egui::ScrollArea::new([false, true])
                            .id_salt("pending_files")
                            .auto_shrink([true, true])
                            .max_height(200.)
                            .show(ui, |ui| {
                                egui::CollapsingHeader::new("Pending_Files".localize()).show(
                                    ui,
                                    |ui| {
                                        info::render_manifest(&self.snap.pending.manifest, ui);
                                    },
                                );
                            });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .icon_text_button("Generic_Apply".localize(), Icon::Check)
                                    .clicked()
                                {
                                    self.session.dispatch(Command::Apply);
                                }
                                if ui
                                    .icon_text_button("Generic_Cancel".localize(), Icon::Cancel)
                                    .clicked()
                                {
                                    self.session.dispatch(Command::CancelPending);
                                }
                            });
                        });
                    });
                });
        }
    }

    pub fn render_changelog(&self, ctx: &egui::Context) {
        if let Some(ref last_version) = self.changelog {
            egui::Window::new("Changelog_New".localize())
                .collapsible(false)
                .scroll([false, true])
                .anchor(Align2::CENTER_CENTER, Vec2::default())
                .frame(Frame::window(&ctx.style()).inner_margin(6.))
                .default_width(600.0)
                .default_height(500.0)
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let md_cache = ui.data_mut(|d| {
                        d.get_temp_mut_or_default::<Arc<Mutex<egui_commonmark::CommonMarkCache>>>(
                            Id::new("md_cache_changelog"),
                        )
                        .clone()
                    });
                    egui_commonmark::CommonMarkViewer::new(/* "changelog" */).show(
                        ui,
                        &mut md_cache.lock(),
                        last_version,
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .icon_text_button("Changelog_Subscribe".localize(), Icon::Patreon)
                            .on_hover_text("https://www.patreon.com/nicenenerd")
                            .clicked()
                        {
                            uk_app::host::shell::open_url("https://www.patreon.com/nicenenerd");
                        }
                        if ui
                            .icon_text_button("Changelog_Bitcoin".localize(), Icon::Bitcoin)
                            .on_hover_text("Changelog_Bitcoin_Copy".localize())
                            .clicked()
                        {
                            arboard::Clipboard::new()
                                .map(|mut clipboard| {
                                    clipboard
                                        .set_text("392YEGQ8WybkRSg4oyeLf7Pj2gQNhPcWoa")
                                        .unwrap_or_default();
                                })
                                .unwrap_or_default();
                            self.do_update(Message::Toast(
                                "Changelog_Bitcoin_Copied".localize().into(),
                            ));
                        }
                    });
                    let width = ui.min_size().x;
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(width, ui.min_size().y),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                if self.new_version.is_some() {
                                    if ui.button("Generic_Update".localize()).clicked() {
                                        self.do_update(Message::DoUpdate);
                                    }
                                    if ui.button("Generic_Cancel".localize()).clicked() {
                                        self.do_update(Message::CloseChangelog);
                                    }
                                } else if ui.button("Generic_OK".localize()).clicked() {
                                    self.do_update(Message::CloseChangelog);
                                }
                                ui.shrink_width_to_current();
                            },
                        );
                    });
                });
        }
    }
}
