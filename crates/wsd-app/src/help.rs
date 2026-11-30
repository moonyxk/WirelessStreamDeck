//! Help links: the user wiki and the prefilled GitHub bug report form.

use crate::i18n::Locale;

pub const REPOSITORY_URL: &str = "https://github.com/moonyxk/WirelessStreamDeck";

const WIKI_URL: &str = "https://github.com/moonyxk/WirelessStreamDeck/wiki";

/// A page of the user wiki (`docs/wiki/{de,en}`, synced to the GitHub wiki).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Topics get used as the "?" buttons land in the page headers.
pub enum HelpTopic {
    Home,
    GettingStarted,
    Roles,
    Connections,
    Editor,
    Actions,
    Integrations,
    Plugins,
    Permissions,
    Settings,
    Headless,
    WebClient,
    Troubleshooting,
}

impl HelpTopic {
    #[cfg(test)]
    const ALL: [Self; 13] = [
        Self::Home,
        Self::GettingStarted,
        Self::Roles,
        Self::Connections,
        Self::Editor,
        Self::Actions,
        Self::Integrations,
        Self::Plugins,
        Self::Permissions,
        Self::Settings,
        Self::Headless,
        Self::WebClient,
        Self::Troubleshooting,
    ];

    /// Wiki page name; German pages have no suffix, English ones end in `-en`.
    fn page(self, locale: Locale) -> &'static str {
        let (german, english) = match self {
            Self::Home => ("Home", "Home-en"),
            Self::GettingStarted => ("Erste-Schritte", "Getting-Started-en"),
            Self::Roles => ("Rollen", "Roles-en"),
            Self::Connections => ("Verbinden", "Connecting-en"),
            Self::Editor => ("Editor", "Editor-en"),
            Self::Actions => ("Aktionen", "Actions-en"),
            Self::Integrations => ("Integrationen", "Integrations-en"),
            Self::Plugins => ("Plugins", "Plugins-en"),
            Self::Permissions => ("Berechtigungen", "Permissions-en"),
            Self::Settings => ("Einstellungen", "Settings-en"),
            Self::Headless => ("Headless-und-Pi", "Headless-and-Pi-en"),
            Self::WebClient => ("Web-Client", "Web-Client-en"),
            Self::Troubleshooting => ("Fehlerbehebung", "Troubleshooting-en"),
        };
        match locale {
            Locale::German => german,
            Locale::English => english,
        }
    }
}

/// Wiki page for `topic` in the app language.
pub fn help_url(topic: HelpTopic, locale: Locale) -> String {
    format!("{WIKI_URL}/{}", topic.page(locale))
}

const NEW_ISSUE_URL: &str = "https://github.com/moonyxk/WirelessStreamDeck/issues/new";

/// Opens the bug report issue form with version, OS and role prefilled.
///
/// Issue forms fill a field from the query parameter with the same id. Logs
/// and device IDs never go into the URL; users attach the diagnostics ZIP.
pub fn bug_report_url(version: &str, os: &str, role: &str) -> String {
    format!(
        "{NEW_ISSUE_URL}?template=bug_report.yml&version={}&os={}&role={}",
        encode(version),
        encode(os),
        encode(role)
    )
}

/// Operating system and architecture, e.g. `windows x86_64`.
pub fn platform() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

pub fn open_url(url: &str) {
    if let Err(error) = open::that_detached(url) {
        log::warn!("could not open {url} in the browser: {error}");
    }
}

/// Percent-encodes everything except RFC 3986 unreserved characters.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_url_uses_the_page_for_the_app_language() {
        assert_eq!(
            help_url(HelpTopic::GettingStarted, Locale::German),
            "https://github.com/moonyxk/WirelessStreamDeck/wiki/Erste-Schritte"
        );
        assert_eq!(
            help_url(HelpTopic::GettingStarted, Locale::English),
            "https://github.com/moonyxk/WirelessStreamDeck/wiki/Getting-Started-en"
        );
    }

    #[test]
    fn help_topic_pages_exist_in_the_wiki_sources() {
        let wiki = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/wiki");
        for topic in HelpTopic::ALL {
            for (locale, dir) in [(Locale::German, "de"), (Locale::English, "en")] {
                let file = wiki.join(dir).join(format!("{}.md", topic.page(locale)));
                assert!(file.is_file(), "missing wiki page {}", file.display());
            }
        }
    }

    #[test]
    fn bug_report_url_prefills_the_issue_form() {
        assert_eq!(
            bug_report_url("1.2.3", "windows x86_64", "Host"),
            "https://github.com/moonyxk/WirelessStreamDeck/issues/new\
             ?template=bug_report.yml&version=1.2.3&os=windows%20x86_64&role=Host"
        );
    }

    #[test]
    fn bug_report_url_encodes_reserved_and_unicode_characters() {
        let url = bug_report_url("1.0&x=1", "linux/ä#", "Host?=");
        assert!(url.ends_with("version=1.0%26x%3D1&os=linux%2F%C3%A4%23&role=Host%3F%3D"));
        assert_eq!(url.matches('&').count(), 3);
        assert_eq!(url.matches('?').count(), 1);
    }

    #[test]
    fn bug_report_url_carries_only_version_os_and_role() {
        let url = bug_report_url("1.0.0", "linux aarch64", "Client");
        let (_, query) = url.split_once('?').unwrap();
        let keys: Vec<_> = query
            .split('&')
            .map(|pair| pair.split_once('=').unwrap().0)
            .collect();
        assert_eq!(keys, ["template", "version", "os", "role"]);
    }
}
