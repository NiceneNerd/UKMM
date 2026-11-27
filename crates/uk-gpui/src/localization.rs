//! Localization.
//!
//! `uk-localization` hands out `Cow<'static, str>`, but GPUI wants retained
//! text as `SharedString`: a `Cow` borrowed from the localization table is
//! cheap, but the fallback path allocates on every call, and calling
//! `.localize()` inside `render()` would do that every frame.
//!
//! [`Localizer`] caches the localized strings as `SharedString`s and is
//! rebuilt when the language changes.

use std::collections::HashMap;

use gpui_kit::{Context, SharedString};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use strfmt::Format;
use uk_localization::{LocLang, string_ext::LocString};

/// Localized labels for the native mod file pickers.
#[derive(Debug, Clone)]
pub struct FilePickerLabels {
    /// The filter that accepts every supported mod format.
    pub any_mod:    String,
    /// The filter that accepts UKMM packages.
    pub ukmm_mod:   String,
    /// The filter that accepts BCML BNP archives.
    pub bcml_mod:   String,
    /// The filter that accepts legacy mod archives.
    pub legacy_mod: String,
    /// The filter that accepts every file.
    pub all_files:  String,
}

/// Builds the localized labels used by native file pickers.
pub fn file_picker_labels(localizer: &Localizer) -> FilePickerLabels {
    FilePickerLabels {
        any_mod:    localizer.get("FilePicker_AnyMod").to_string(),
        ukmm_mod:   localizer.get("FilePicker_UKMMod").to_string(),
        bcml_mod:   localizer.get("FilePicker_BCMLMod").to_string(),
        legacy_mod: localizer.get("FilePicker_LegacyMod").to_string(),
        all_files:  localizer.get("FilePicker_AllFiles").to_string(),
    }
}

/// A cache of localized strings.
pub struct Localizer {
    lang:    LocLang,
    strings: Mutex<FxHashMap<&'static str, SharedString>>,
}

impl Localizer {
    /// Builds a localizer for `lang`.
    pub fn new(lang: LocLang) -> Self {
        uk_localization::LOCALIZATION.write().update_language(&lang);
        Self {
            lang,
            strings: Mutex::default(),
        }
    }

    /// The language this localizer serves.
    pub fn lang(&self) -> LocLang {
        self.lang
    }

    /// Switches to another language and drops the cache.
    ///
    /// The localizer is kept as an observable entity so every panel that
    /// observes it redraws with the new language.
    pub fn set_lang(&mut self, lang: LocLang, cx: &mut Context<Self>) {
        if lang == self.lang {
            return;
        }
        uk_localization::LOCALIZATION.write().update_language(&lang);
        self.lang = lang;
        self.strings.lock().clear();
        cx.notify();
    }

    /// The localized text for `key`.
    ///
    /// The lookup is cached: the first call for a key resolves it, later calls
    /// are a hash lookup and a `SharedString` clone.
    pub fn get(&self, key: &'static str) -> SharedString {
        if let Some(value) = self.strings.lock().get(key) {
            return value.clone();
        }
        let value: SharedString = key.localize().as_ref().into();
        self.strings.lock().insert(key, value.clone());
        value
    }
}

/// Formats a localized message with named placeholders.
///
/// The original message is returned unchanged if a placeholder is malformed,
/// so a localization defect cannot hide the surrounding UI.
pub fn format_message(message: impl AsRef<str>, variables: &[(&str, String)]) -> String {
    let variables = variables
        .iter()
        .map(|(name, value)| ((*name).to_string(), value.clone()))
        .collect::<HashMap<_, _>>();
    message
        .as_ref()
        .format(&variables)
        .unwrap_or_else(|_| message.as_ref().to_string())
}
