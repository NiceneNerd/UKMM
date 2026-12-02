//! The Deploy panel.
//!
//! Deployment configuration remains in the core settings. This panel renders
//! the active platform's configuration and dispatches the same commands as
//! the legacy frontend.

use std::sync::Arc;

use gpui_kit::{
    Context, Entity, IntoElement, Render, TestSupportExt, Window,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        theme::Theme,
    },
    div,
    prelude::*,
};
use uk_app::{Command, FolderKind, Session};

use crate::{
    design,
    localization::Localizer,
    session::{SessionView, dispatch_command},
};

/// The Deploy panel's frontend state.
pub struct DeployUi {
    /// The shared session view and busy state.
    view: Entity<SessionView>,
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<Session>,
}

impl DeployUi {
    /// Builds the Deploy panel state.
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            view,
            localizer,
            session,
        }
    }

    /// Dispatches a deployment command when the frontend is idle.
    fn dispatch(&self, command: Command, cx: &mut Context<Self>) -> bool {
        if self.view.read(cx).is_busy() {
            return false;
        }
        let view = self.view.clone();
        let session = self.session.clone();
        dispatch_command(&view, &session, command, cx).is_ok_and(|job| job.is_some())
    }
}

impl Render for DeployUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let config = self
            .session
            .core()
            .settings()
            .platform_config()
            .and_then(|config| config.deploy_config.as_ref())
            .cloned();
        let Some(config) = config else {
            let message = self.localizer.read(cx).get("Deploy_NoConfig");
            return div()
                .id("deploy-panel")
                .test_support()
                .size_full()
                .child(
                    div()
                        .id("deploy-empty")
                        .test_support()
                        .size_full()
                        .child(design::empty_state(&ui, message)),
                )
                .into_any_element();
        };

        let localizer = self.localizer.read(cx);
        let method_label = localizer.get("Settings_Platform_Deploy_Method");
        let method_value = localizer.get(config.method.name());
        let auto_label = localizer.get("Settings_Platform_Deploy_Auto");
        let auto_value = localizer.get(if config.auto {
            "Generic_Yes"
        } else {
            "Generic_No"
        });
        let output_label = localizer.get("Settings_Platform_Deploy_Output");
        let output = config.output.display().to_string();
        let open_emulator_label = localizer.get("Deploy_OpenEmu");
        let deploy_label = localizer.get("Tab_Deploy");
        let auto_failed_label = localizer.get("Deploy_Auto_Failed");
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx);
        let auto_pending = config.auto
            && self
                .session
                .core()
                .with_deploy_manager(|manager| manager.pending());
        let output_session = self.session.clone();
        let output_view = self.view.clone();
        let emulator_session = self.session.clone();
        let emulator_view = self.view.clone();
        let this = cx.entity();

        div()
            .size_full()
            .child(design::scroll_area(
                "deploy-panel",
                div().p_2().flex().flex_col().child(
                    // The Deploy panel is a small configuration summary, not a
                    // form: it sits flat at the top of the panel, with one quiet
                    // row per setting and the actions at the bottom.
                    div()
                        .id("deploy-card")
                        .test_support()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .id("deploy-method")
                                .test_support()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ui.muted_foreground)
                                        .child(method_label),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(ui.foreground)
                                        .child(method_value),
                                ),
                        )
                        .child(
                            div()
                                .id("deploy-auto")
                                .test_support()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ui.muted_foreground)
                                        .child(auto_label),
                                )
                                .child(design::pill(
                                    auto_value,
                                    if config.auto {
                                        ui.success
                                    } else {
                                        ui.muted_foreground
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("deploy-output-field")
                                .test_support()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ui.muted_foreground)
                                        .flex_shrink_0()
                                        .child(output_label),
                                )
                                .child(
                                    Button::new("deploy-output")
                                        // The path is left-aligned and truncated
                                        // from the front, so the output folder
                                        // itself stays readable. The full path is
                                        // in the tooltip.
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .truncate()
                                                .text_ellipsis_start()
                                                .text_sm()
                                                .text_color(ui.foreground)
                                                .child(output.clone()),
                                        )
                                        .accessibility_label(output.clone())
                                        .min_w_0()
                                        .flex_1()
                                        .compact()
                                        .tooltip(output)
                                        .disabled(disabled)
                                        .on_click(move |_, window, cx| {
                                            if window.has_active_dialog(cx) {
                                                return;
                                            }
                                            let _ = dispatch_command(
                                                &output_view,
                                                &output_session,
                                                Command::OpenFolder(FolderKind::DeployOutput),
                                                cx,
                                            );
                                        }),
                                ),
                        )
                        .when(auto_pending, |this| {
                            this.child(
                                div()
                                    .id("deploy-auto-failed")
                                    .rounded(ui.radius)
                                    .bg(ui.danger.alpha(0.12))
                                    .border_1()
                                    .border_color(ui.danger.alpha(0.5))
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .text_color(ui.danger)
                                    .child(auto_failed_label.clone()),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(config.executable.is_some(), |this| {
                                    this.child(
                                        Button::new("deploy-open-emulator")
                                            .label(open_emulator_label.clone())
                                            .compact()
                                            .disabled(disabled)
                                            .on_click(move |_, window, cx| {
                                                if window.has_active_dialog(cx) {
                                                    return;
                                                }
                                                let _ = dispatch_command(
                                                    &emulator_view,
                                                    &emulator_session,
                                                    Command::LaunchEmulator,
                                                    cx,
                                                );
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("deploy-deploy")
                                        .label(deploy_label.clone())
                                        .primary()
                                        .compact()
                                        .flex_1()
                                        .disabled(disabled)
                                        .on_click(move |_, window, cx| {
                                            if window.has_active_dialog(cx) {
                                                return;
                                            }
                                            this.update(cx, |this, cx| {
                                                this.dispatch(Command::Deploy, cx);
                                            });
                                        }),
                                ),
                        ),
                ),
                window,
                cx,
            ))
            .into_any_element()
    }
}
