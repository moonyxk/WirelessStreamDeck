//! Diagnostics bundle: logs, panic log, audit log, redacted settings and a
//! system summary in one ZIP that a user can attach to a bug report.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use time::OffsetDateTime;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

const REDACTED: &str = "<redacted>";
const SECRET_HINTS: [&str; 4] = ["key", "secret", "token", "password"];

/// Writes the bundle into `folder` and returns its path. Missing files are
/// left out; `texts` are added as given.
pub fn write_bundle(
    folder: &Path,
    files: &[(&str, PathBuf)],
    texts: &[(&str, String)],
    now: OffsetDateTime,
) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let path = folder.join(format!(
        "wsd-diagnostics-{:04}{:02}{:02}-{:02}{:02}{:02}.zip",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    ));
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, text) in texts {
        zip.start_file(*name, options).map_err(io::Error::other)?;
        zip.write_all(text.as_bytes())?;
    }
    for (name, source) in files {
        let bytes = match fs::read(source) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => format!("could not read {}: {error}\n", source.display()).into_bytes(),
        };
        zip.start_file(*name, options).map_err(io::Error::other)?;
        zip.write_all(&bytes)?;
    }
    zip.finish().map_err(io::Error::other)?;
    Ok(path)
}

/// `settings.json` with every non-empty value under a key that names a
/// secret (key, secret, token, password) replaced.
#[must_use]
pub fn redact_settings(json: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(mut value) => {
            redact(&mut value);
            serde_json::to_string_pretty(&value).unwrap_or_default()
        }
        Err(error) => format!("settings.json could not be parsed: {error}"),
    }
}

fn redact(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                let key = key.to_lowercase();
                let secret = SECRET_HINTS.iter().any(|hint| key.contains(hint));
                match value {
                    serde_json::Value::String(text) if secret && !text.is_empty() => {
                        *text = REDACTED.to_owned();
                    }
                    _ => redact(value),
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    #[test]
    fn redacts_secrets_and_keeps_the_rest() {
        let redacted = redact_settings(
            r#"{"network":{"anon_key":"eyJ","api_base_url":"https://x"},"integrations":{"obs_password":"","spotify_client_id":"abc"}}"#,
        );
        assert!(!redacted.contains("eyJ"));
        assert!(redacted.contains(REDACTED));
        assert!(redacted.contains("https://x"));
        assert!(redacted.contains("abc"));
    }

    #[test]
    fn bundles_present_files_and_texts() {
        let temp = tempfile::tempdir().unwrap();
        let log = temp.path().join("app.log");
        fs::write(&log, "[t INFO app] hello\n").unwrap();
        let path = write_bundle(
            &temp.path().join("out"),
            &[
                ("logs/app.log", log),
                ("logs/missing.log", temp.path().join("missing.log")),
            ],
            &[("system.txt", "Version: 1".to_owned())],
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap();
        assert!(path.ends_with("wsd-diagnostics-19700101-000000.zip"));
        let mut archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut text = String::new();
        archive
            .by_name("logs/app.log")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "[t INFO app] hello\n");
    }
}
