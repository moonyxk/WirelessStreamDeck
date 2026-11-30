//! Help links: the documentation and the prefilled GitHub bug report form.

pub const REPOSITORY_URL: &str = "https://github.com/moonyxk/WirelessStreamDeck";

/// Target of the "Help" entry. Switch this to the wiki once it exists (#15).
pub const HELP_URL: &str = "https://github.com/moonyxk/WirelessStreamDeck/tree/main/docs";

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
