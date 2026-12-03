//! The language picker.
//!
//! The language is frontend state (it lives in `ui-gpui.json`), and switching
//! it rebuilds the [`Localizer`](crate::localization::Localizer)'s cache and
//! redraws the window.

use gpui_kit::{
    Anchor, Context, IntoElement, ParentElement, Render, Styled, Window,
    base::{Popup, Selectable},
    component::button::Button,
    div, px,
};
use uk_localization::LocLang;

/// The language picker.
pub struct LanguagePicker {
    /// The language in effect.
    lang: LocLang,
    /// Whether the menu is open.
    open: bool,
}

impl LanguagePicker {
    /// Builds a picker for `lang`.
    pub fn new(lang: LocLang, cx: &mut Context<Self>) -> Self {
        cx.notify();
        Self { lang, open: false }
    }

    /// The language in effect.
    pub fn lang(&self) -> LocLang {
        self.lang
    }

    /// Sets the language, without touching the menu's open state.
    pub fn set_lang(&mut self, lang: LocLang, cx: &mut Context<Self>) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        cx.notify();
    }
}

impl Render for LanguagePicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.lang;
        let this = cx.entity();

        let trigger = Button::new("language-trigger")
            .label(current.to_str())
            .dropdown_caret(true)
            .on_click(move |_, _window, cx| {
                this.update(cx, |picker, cx| {
                    picker.open = !picker.open;
                    cx.notify();
                });
            });

        let popup = Popup::new("language-popup", trigger).anchor(Anchor::TopRight);
        if !self.open {
            return popup;
        }

        popup.content(
            div()
                .p_1()
                .flex()
                .flex_col()
                .gap_1()
                .min_w(px(160.))
                .children(LocLang::iter().enumerate().map(|(index, lang)| {
                    let this = cx.entity();
                    Button::new(("language-item", index))
                        .label(lang.to_str())
                        .selected(*lang == current)
                        .on_click(move |_, _window, cx| {
                            this.update(cx, |picker, cx| {
                                picker.open = false;
                                picker.set_lang(*lang, cx);
                            });
                        })
                })),
        )
    }
}
