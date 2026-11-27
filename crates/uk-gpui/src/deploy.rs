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
    px,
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
                .bg(ui.tokens.background)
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
            .id("deploy-panel")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .bg(ui.tokens.background)
            .p_2()
            .flex()
            .flex_col()
            .child(
                design::card(&ui)
                    .id("deploy-card")
                    .test_support()
                    // Centered when it fits, scrollable when the dock split is
                    // shorter than the card, and never wider than the side
                    // column (the dock gives this panel ~380 px).
                    .mx_auto()
                    .my_auto()
                    .w_full()
                    .max_w(px(440.))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(design::section_header(&ui, deploy_label.clone()))
                    .child(
                        div()
                            .id("deploy-method")
                            .test_support()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(ui.foreground)
                                    .child(method_label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ui.muted_foreground)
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
                            .gap_4()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(ui.foreground)
                                    .child(auto_label),
                            )
                            .child(design::pill(
                                &ui,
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
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(ui.foreground)
                                    .child(output_label),
                            )
                            .child(
                                Button::new("deploy-output")
                                    .label(output.clone())
                                    .w_full()
                                    .compact()
                                    .justify_start()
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
                    .when(config.executable.is_some(), |this| {
                        this.child(
                            Button::new("deploy-open-emulator")
                                .label(open_emulator_label.clone())
                                .w_full()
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
                    .when(auto_pending, |this| {
                        this.child(
                            div()
                                .id("deploy-auto-failed")
                                .rounded_md()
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
                        Button::new("deploy-deploy")
                            .label(deploy_label.clone())
                            .primary()
                            .compact()
                            .w_full()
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
            )
            .into_any_element()
    }
}
