use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    match args.first().map(String::as_str) {
        Some("sync-version") => sync_version(&args[1..]),
        Some("package") => package(&args[1..]),
        Some("admin-keygen") if args.len() == 1 => admin_keygen(),
        _ => Err("usage: cargo xtask sync-version [--check] | cargo xtask package <format> [--target <triple>] | cargo xtask admin-keygen".into()),
    }
}

/// Prints a fresh Ed25519 key pair for the debug login (see docs/security.md).
fn admin_keygen() -> Result<(), String> {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).map_err(|error| format!("no system randomness: {error}"))?;
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key();
    println!("Vercel environment variable (secret, never commit):");
    println!("ADMIN_SIGNING_KEY={}", STANDARD.encode(seed));
    println!();
    println!("GitHub Actions variable (public, embedded in desktop builds):");
    println!("WSD_ADMIN_PUBKEY={}", STANDARD.encode(public.to_bytes()));
    Ok(())
}

fn sync_version(args: &[String]) -> Result<(), String> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => return Err("usage: cargo xtask sync-version [--check]".into()),
    };

    let root = repository_root()?;
    let version = read_version(&root)?;

    if !is_valid_semver(&version) {
        return Err(format!("version.txt contains invalid SemVer: {version:?}"));
    }

    sync_required_text(
        &root.join("Cargo.toml"),
        &version,
        check,
        replace_workspace_version,
    )?;
    sync_optional_text(
        &root.join("web/package.json"),
        &version,
        check,
        replace_json_version,
    )?;
    sync_required_text(
        &root.join("npm/wireless-stream-deck/package.json"),
        &version,
        check,
        replace_npm_versions,
    )?;
    sync_required_text(
        &root.join("npm/wsd-plugin/package.json"),
        &version,
        check,
        replace_npm_versions,
    )?;
    sync_optional_text(
        &root.join("packaging/windows/main.wxs"),
        &version,
        check,
        replace_wix_version,
    )?;
    sync_optional_text(
        &root.join("packaging/macos/Info.plist"),
        &version,
        check,
        replace_plist_versions,
    )?;
    sync_linux_metadata(&root, &version, check)?;

    verify_cargo_lock(&root, check)?;

    if check {
        println!("All version references match {version}.");
    } else {
        println!("Synchronized version references to {version}.");
    }

    Ok(())
}

fn package(args: &[String]) -> Result<(), String> {
    let format = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "usage: cargo xtask package <format> [--target <triple>]".to_owned())?;
    let target = match &args[1..] {
        [] => host_target()?,
        [flag, target] if flag == "--target" => target.clone(),
        _ => return Err("usage: cargo xtask package <format> [--target <triple>]".into()),
    };

    let root = repository_root()?;
    fs::create_dir_all(root.join("dist"))
        .map_err(|error| format!("failed to create dist directory: {error}"))?;

    let mut command = if cfg!(windows) {
        if !matches!(format, "msi" | "portable-zip") {
            return Err(format!("format {format:?} is not supported on Windows"));
        }
        let mut command = Command::new("powershell.exe");
        command
            .arg("-NoProfile")
            .arg("-File")
            .arg(root.join("packaging/windows/package.ps1"))
            .arg("-Format")
            .arg(format)
            .arg("-Target")
            .arg(target)
            .arg("-OutputDirectory")
            .arg("dist");
        command
    } else if cfg!(target_os = "macos") {
        if format != "dmg" {
            return Err(format!("format {format:?} is not supported on macOS"));
        }
        let mut command = Command::new("bash");
        command
            .arg(root.join("packaging/macos/create-dmg.sh"))
            .arg(target)
            .arg("dist");
        command
    } else {
        if !matches!(format, "deb" | "rpm" | "appimage" | "flatpak" | "tar-gz") {
            return Err(format!("format {format:?} is not supported on Linux"));
        }
        let mut command = Command::new("bash");
        command
            .arg(root.join("packaging/linux/package.sh"))
            .arg(format)
            .arg(target)
            .arg("dist");
        command
    };

    command.current_dir(&root);
    let status = command
        .status()
        .map_err(|error| format!("failed to start package command: {error}"))?;
    if !status.success() {
        return Err(format!("package command failed with status {status}"));
    }

    Ok(())
}

fn host_target() -> Result<String, String> {
    let output = Command::new("rustc")
        .args(["-vV"])
        .output()
        .map_err(|error| format!("failed to query the Rust host target: {error}"))?;
    if !output.status.success() {
        return Err("rustc failed while querying the host target".into());
    }
    let stdout = String::from_utf8(output.stdout)
        .map_err(|error| format!("rustc host metadata is not UTF-8: {error}"))?;
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_owned)
        .ok_or_else(|| "rustc host metadata has no host target".into())
}

fn read_version(root: &Path) -> Result<String, String> {
    fs::read_to_string(root.join("version.txt"))
        .map(|contents| contents.trim().to_owned())
        .map_err(|error| format!("failed to read version.txt: {error}"))
}

fn repository_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "xtask manifest has no repository parent".into())
}

fn sync_required_text(
    path: &Path,
    version: &str,
    check: bool,
    replace: fn(&str, &str) -> Result<String, String>,
) -> Result<(), String> {
    let contents = fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    sync_text(path, &contents, version, check, replace)
}

fn sync_optional_text(
    path: &Path,
    version: &str,
    check: bool,
    replace: fn(&str, &str) -> Result<String, String>,
) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }

    sync_required_text(path, version, check, replace)
}

fn sync_text(
    path: &Path,
    contents: &str,
    version: &str,
    check: bool,
    replace: fn(&str, &str) -> Result<String, String>,
) -> Result<(), String> {
    let updated = replace(contents, version)?;
    if contents == updated {
        return Ok(());
    }
    if check {
        return Err(format!(
            "{} is not synchronized with version.txt",
            path.display()
        ));
    }

    fs::write(path, updated).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn sync_linux_metadata(root: &Path, version: &str, check: bool) -> Result<(), String> {
    let directory = root.join("packaging/linux");
    if !directory.exists() {
        return Ok(());
    }

    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("failed to read packaging/linux: {error}"))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "failed to read an entry in {}: {error}",
                directory.display()
            )
        })?;
        let path = entry.path();
        if path.extension() == Some(OsStr::new("xml"))
            && path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".metainfo.xml"))
        {
            paths.push(path);
        }
    }
    paths.sort();

    for path in paths {
        sync_required_text(&path, version, check, replace_metainfo_release)?;
    }
    Ok(())
}

fn verify_cargo_lock(root: &Path, check: bool) -> Result<(), String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(root);

    if check {
        command
            .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
            .stdout(Stdio::null());
    } else {
        command.args(["update", "--workspace"]);
    }

    let status = command
        .status()
        .map_err(|error| format!("failed to update or verify Cargo.lock: {error}"))?;
    if !status.success() {
        return Err("Cargo.lock is not synchronized with the workspace".into());
    }

    Ok(())
}

fn replace_workspace_version(contents: &str, version: &str) -> Result<String, String> {
    replace_quoted_in_section(contents, "[workspace.package]", "version", version)
}

fn replace_json_version(contents: &str, version: &str) -> Result<String, String> {
    replace_quoted_value_after(contents, "\"version\"", ':', version)
}

fn replace_npm_versions(contents: &str, version: &str) -> Result<String, String> {
    let mut contents = replace_json_version(contents, version)?;
    let package = if contents.contains("\"name\": \"wsd-plugin\"") {
        "wsd-plugin"
    } else if contents.contains("\"name\": \"wireless-stream-deck\"") {
        "wireless-stream-deck"
    } else {
        return Err("npm manifest has no supported package name".into());
    };
    for platform in [
        "darwin-arm64",
        "darwin-x64",
        "linux-arm",
        "linux-arm64",
        "linux-x64",
        "win32-arm64",
        "win32-x64",
    ] {
        let key = format!("\"{package}-{platform}\"");
        contents = replace_quoted_value_after(&contents, &key, ':', version)?;
    }
    Ok(contents)
}

fn replace_wix_version(contents: &str, version: &str) -> Result<String, String> {
    replace_between(contents, "<?define ProductVersion = \"", "\"", version)
}

fn replace_plist_versions(contents: &str, version: &str) -> Result<String, String> {
    let contents = replace_plist_string(contents, "CFBundleShortVersionString", version)?;
    replace_plist_string(&contents, "CFBundleVersion", version)
}

fn replace_metainfo_release(contents: &str, version: &str) -> Result<String, String> {
    let tag_start = contents
        .find("<release ")
        .ok_or_else(|| "metainfo XML has no <release> element".to_owned())?;
    let tag_end = contents[tag_start..]
        .find('>')
        .map(|offset| tag_start + offset)
        .ok_or_else(|| "metainfo XML release element is unterminated".to_owned())?;
    let version_start = contents[tag_start..tag_end]
        .find("version=\"")
        .map(|offset| tag_start + offset + "version=\"".len())
        .ok_or_else(|| "metainfo XML release element has no version".to_owned())?;

    replace_quoted_at(contents, version_start, version)
}

fn replace_plist_string(contents: &str, key: &str, version: &str) -> Result<String, String> {
    let key_start = contents
        .find(&format!("<key>{key}</key>"))
        .ok_or_else(|| format!("Info.plist has no {key} key"))?;
    let value_start = contents[key_start..]
        .find("<string>")
        .map(|offset| key_start + offset + "<string>".len())
        .ok_or_else(|| format!("Info.plist has no string value for {key}"))?;
    let value_end = contents[value_start..]
        .find("</string>")
        .map(|offset| value_start + offset)
        .ok_or_else(|| format!("Info.plist value for {key} is unterminated"))?;

    let mut updated = String::with_capacity(contents.len());
    updated.push_str(&contents[..value_start]);
    updated.push_str(version);
    updated.push_str(&contents[value_end..]);
    Ok(updated)
}

fn replace_quoted_in_section(
    contents: &str,
    section_name: &str,
    key: &str,
    version: &str,
) -> Result<String, String> {
    let section_start = contents
        .find(section_name)
        .ok_or_else(|| format!("Cargo.toml has no {section_name} section"))?;
    let section_end = contents[section_start + section_name.len()..]
        .find("\n[")
        .map_or(contents.len(), |offset| {
            section_start + section_name.len() + offset
        });
    let section = &contents[section_start..section_end];
    let value_start = section
        .find(&format!("{key} = \""))
        .map(|offset| section_start + offset + key.len() + " = \"".len())
        .ok_or_else(|| format!("{section_name} has no quoted {key}"))?;

    replace_quoted_at(contents, value_start, version)
}

fn replace_quoted_value_after(
    contents: &str,
    key: &str,
    separator: char,
    version: &str,
) -> Result<String, String> {
    let key_start = contents
        .find(key)
        .ok_or_else(|| format!("file has no {key} field"))?;
    let separator_start = contents[key_start..]
        .find(separator)
        .map(|offset| key_start + offset)
        .ok_or_else(|| format!("file has no separator after {key}"))?;
    let value_start = contents[separator_start..]
        .find('"')
        .map(|offset| separator_start + offset + 1)
        .ok_or_else(|| format!("file has no quoted value after {key}"))?;

    replace_quoted_at(contents, value_start, version)
}

fn replace_between(
    contents: &str,
    prefix: &str,
    suffix: &str,
    version: &str,
) -> Result<String, String> {
    let start = contents
        .find(prefix)
        .map(|offset| offset + prefix.len())
        .ok_or_else(|| format!("file has no {prefix:?} marker"))?;
    let end = contents[start..]
        .find(suffix)
        .map(|offset| start + offset)
        .ok_or_else(|| format!("file has no closing marker {suffix:?}"))?;

    let mut updated = String::with_capacity(contents.len());
    updated.push_str(&contents[..start]);
    updated.push_str(version);
    updated.push_str(&contents[end..]);
    Ok(updated)
}

fn replace_quoted_at(contents: &str, start: usize, replacement: &str) -> Result<String, String> {
    let end = contents[start..]
        .find('"')
        .map(|offset| start + offset)
        .ok_or_else(|| "quoted value is unterminated".to_owned())?;
    let mut updated = String::with_capacity(contents.len());
    updated.push_str(&contents[..start]);
    updated.push_str(replacement);
    updated.push_str(&contents[end..]);
    Ok(updated)
}

fn is_valid_semver(version: &str) -> bool {
    let (core_and_pre, build) = version
        .split_once('+')
        .map_or((version, None), |(core, build)| (core, Some(build)));
    let (core, pre) = core_and_pre
        .split_once('-')
        .map_or((core_and_pre, None), |(core, pre)| (core, Some(pre)));

    let core_parts = core.split('.').collect::<Vec<_>>();
    if core_parts.len() != 3
        || !core_parts.iter().all(|part| {
            !part.is_empty()
                && part.chars().all(|character| character.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
    {
        return false;
    }

    is_valid_identifiers(pre, false) && is_valid_identifiers(build, true)
}

fn is_valid_identifiers(identifiers: Option<&str>, allow_leading_zero: bool) -> bool {
    identifiers.is_none_or(|value| {
        !value.is_empty()
            && value.split('.').all(|identifier| {
                !identifier.is_empty()
                    && identifier
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '-')
                    && (allow_leading_zero
                        || identifier
                            .chars()
                            .any(|character| !character.is_ascii_digit())
                        || identifier.len() == 1
                        || !identifier.starts_with('0'))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_semver() {
        for valid in ["0.1.0", "1.0.0-rc.1", "2.3.4+build.007"] {
            assert!(is_valid_semver(valid), "{valid} should be valid");
        }
        for invalid in ["0.1", "01.2.3", "1.2.3-", "1.2.3+meta..data"] {
            assert!(!is_valid_semver(invalid), "{invalid} should be invalid");
        }
    }

    #[test]
    fn replaces_workspace_version_only() {
        let manifest = "[workspace]\nresolver = \"3\"\n\n[workspace.package]\nversion = \"9.9.9\"\nedition = \"2024\"\n\n[workspace.dependencies]\nfoo = \"9.9.9\"\n";
        let updated = replace_workspace_version(manifest, "0.1.0").unwrap();
        assert!(updated.contains("version = \"0.1.0\""));
        assert!(updated.contains("foo = \"9.9.9\""));
    }

    #[test]
    fn replaces_supported_release_metadata() {
        assert_eq!(
            replace_json_version("{\n  \"version\": \"9.9.9\"\n}\n", "0.1.0").unwrap(),
            "{\n  \"version\": \"0.1.0\"\n}\n"
        );
        assert_eq!(
            replace_wix_version("<?define ProductVersion = \"9.9.9\" ?>\n", "0.1.0").unwrap(),
            "<?define ProductVersion = \"0.1.0\" ?>\n"
        );
    }

    #[test]
    fn replaces_npm_launcher_and_platform_versions() {
        let manifest = r#"{
  "name": "wireless-stream-deck",
  "version": "9.9.9",
  "optionalDependencies": {
    "wireless-stream-deck-darwin-arm64": "9.9.9",
    "wireless-stream-deck-darwin-x64": "9.9.9",
    "wireless-stream-deck-linux-arm": "9.9.9",
    "wireless-stream-deck-linux-arm64": "9.9.9",
    "wireless-stream-deck-linux-x64": "9.9.9",
    "wireless-stream-deck-win32-arm64": "9.9.9",
    "wireless-stream-deck-win32-x64": "9.9.9"
  }
}"#;
        let updated = replace_npm_versions(manifest, "0.1.0").unwrap();
        assert!(!updated.contains("9.9.9"));
        assert_eq!(updated.matches("\"0.1.0\"").count(), 8);
    }

    #[test]
    fn replaces_plugin_npm_launcher_and_platform_versions() {
        let manifest = r#"{
  "name": "wsd-plugin",
  "version": "9.9.9",
  "optionalDependencies": {
    "wsd-plugin-darwin-arm64": "9.9.9",
    "wsd-plugin-darwin-x64": "9.9.9",
    "wsd-plugin-linux-arm": "9.9.9",
    "wsd-plugin-linux-arm64": "9.9.9",
    "wsd-plugin-linux-x64": "9.9.9",
    "wsd-plugin-win32-arm64": "9.9.9",
    "wsd-plugin-win32-x64": "9.9.9"
  }
}"#;
        let updated = replace_npm_versions(manifest, "0.1.0").unwrap();
        assert!(!updated.contains("9.9.9"));
        assert_eq!(updated.matches("\"0.1.0\"").count(), 8);
    }
}
