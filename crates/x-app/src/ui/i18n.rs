//! Translations installed for CPUI's `t!` macro and framework text.

use cpui::i18n::Translations;
use cpui::{Appearance, Locale};

use crate::settings::{LanguagePreference, ThemePreference};

/// The application catalogs embedded in the executable.
fn translations() -> Translations {
    Translations::new()
        .add("en-US", include_str!("../../locales/en-US/app.ftl"))
        .add("zh-CN", include_str!("../../locales/zh-CN/app.ftl"))
}

/// Installs the catalogs and selects the stored language.
pub fn install(preference: LanguagePreference) {
    translations().install();
    let _ = cpui::i18n::set_language(tag(preference));
}

/// Returns the language tag for a stored preference.
#[must_use]
pub fn tag(preference: LanguagePreference) -> &'static str {
    preference.tag().unwrap_or_else(system_tag)
}

/// Returns the user's system language, defaulting to English.
#[must_use]
pub fn system_tag() -> &'static str {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        let Some(value) = std::env::var_os(key) else {
            continue;
        };
        let value = value.to_string_lossy().to_ascii_lowercase();
        if !value.is_empty() && value != "c" && value != "posix" {
            return if value.starts_with("zh") {
                "zh-CN"
            } else {
                "en-US"
            };
        }
    }
    "en-US"
}

/// Returns the framework text for a language preference.
#[must_use]
pub fn locale(preference: LanguagePreference) -> Locale {
    Locale::for_language(tag(preference)).unwrap_or_else(Locale::en)
}

/// Returns the CPUI appearance for a stored theme preference.
#[must_use]
pub const fn appearance(preference: ThemePreference) -> Appearance {
    match preference {
        ThemePreference::System => Appearance::System,
        ThemePreference::Light => Appearance::Light,
        ThemePreference::Dark => Appearance::Dark,
    }
}

#[cfg(test)]
mod tests {
    use super::translations;

    #[test]
    fn catalogs_are_valid_and_complete() {
        let problems = translations().check();
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
