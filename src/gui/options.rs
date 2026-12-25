use eframe::egui::Button;
use uk_localization::string_ext::LocString;
use uk_mod::{ModOptionGroup, OptionGroup};
use uk_ui::{
    egui::{self, Align, Checkbox, Context, Layout, Vec2},
    visuals,
};

use super::{App, Message};

impl App {
    pub fn render_option_picker(&mut self, ctx: &Context) {
        let is_opt_mod = self.options_mod.is_some();
        if !is_opt_mod {
            return;
        }
        egui::Window::new("Options_Select".localize())
            .collapsible(false)
            .scroll([false, true])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::default())
            .show(ctx, |ui| {
                let mod_ = unsafe { &mut self.options_mod.as_mut().unwrap_unchecked().0 };
                let mut done = true;
                mod_.meta.options.iter().for_each(|group| {
                    egui::CollapsingHeader::new(group.name())
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 8.0;
                                let desc = match group {
                                    OptionGroup::Multiple(g) => g.description(),
                                    OptionGroup::Exclusive(g) => g.description(),
                                };
                                if !desc.is_empty() {
                                    ui.label(desc);
                                }
                                match group {
                                    OptionGroup::Exclusive(group) => {
                                        if !group.required
                                            && ui
                                                .radio(
                                                    !group.options.iter().any(|opt| {
                                                        mod_.enabled_options.contains(opt)
                                                    }),
                                                    "Options_None".localize(),
                                                )
                                                .clicked()
                                        {
                                            mod_.enabled_options
                                                .retain(|opt| !group.options.contains(opt));
                                        }
                                        group.options.iter().for_each(|opt| {
                                            if ui
                                                .radio(
                                                    mod_.enabled_options.contains(opt),
                                                    opt.name.as_str(),
                                                )
                                                .clicked()
                                            {
                                                mod_.enabled_options
                                                    .retain(|o| !group.options.contains(o));
                                                mod_.enabled_options.push(opt.clone());
                                            }
                                            if !opt.description.is_empty() {
                                                ui.small(opt.description.as_str());
                                            }
                                        });
                                    }
                                    OptionGroup::Multiple(group) => {
                                        group.options.iter().for_each(|opt| {
                                            let mut checked = mod_.enabled_options.contains(opt);
                                            if ui
                                                .add(Checkbox::new(&mut checked, opt.name.as_str()))
                                                .clicked()
                                            {
                                                if checked {
                                                    mod_.enabled_options.push(opt.clone());
                                                } else {
                                                    mod_.enabled_options.retain(|o| o != opt);
                                                }
                                            }
                                            if !opt.description.is_empty() {
                                                ui.small(opt.description.as_str());
                                            }
                                        });
                                    }
                                }
                            });
                        });
                    if group.required()
                        && !group
                            .options()
                            .iter()
                            .any(|opt| mod_.enabled_options.contains(opt))
                    {
                        done = false;
                    }
                });
                if !done {
                    ui.colored_label(visuals::RED, "Options_Required".localize());
                }
                ui.horizontal(|ui| {
                    ui.add_space(2.);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(done, Button::new("Generic_OK".localize())).clicked() {
                            let (mod_, update, priority) = self.options_mod.take().unwrap();
                            if update {
                                self.do_update(Message::UpdateOptions(mod_));
                            } else {
                                self.do_update(Message::InstallMod(mod_, priority));
                            }
                        }
                        if ui.button("Generic_Cancel".localize()).clicked() {
                            self.options_mod = None;
                        }
                    });
                });
            });
    }
}
