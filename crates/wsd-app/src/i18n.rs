include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    English,
    German,
}

impl Locale {
    #[cfg(feature = "gui")]
    #[must_use]
    pub const fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::German => "Deutsch",
        }
    }

    #[must_use]
    pub fn detect() -> Self {
        if cfg!(test) {
            return Self::English;
        }
        fastframe_i18n::detect(|tag| match tag.language.as_str() {
            "de" => Some(Self::German),
            "en" => Some(Self::English),
            _ => None,
        })
        .unwrap_or_default()
    }
}

impl fastframe_i18n::Locale for Locale {
    fn catalog(self) -> Option<&'static dyn fastframe_i18n::Translator> {
        match self {
            Self::English => None,
            Self::German => Some(&de::Translator),
        }
    }
}

#[must_use]
#[cfg(feature = "gui")]
pub fn text(locale: Locale, source: &'static str) -> String {
    fastframe_i18n::gettext(locale, source).into_owned()
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::*;

    #[test]
    fn german_catalog_translates_core_labels() {
        assert_eq!(text(Locale::German, "Editor"), "Editor");
        assert_eq!(text(Locale::German, "Settings"), "Einstellungen");
        assert_eq!(text(Locale::German, "Open page"), "Seite öffnen");
        assert_eq!(text(Locale::English, "Settings"), "Settings");
    }
}
