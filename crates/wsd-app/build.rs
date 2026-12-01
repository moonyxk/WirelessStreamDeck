fn main() {
    println!("cargo:rerun-if-env-changed=WSD_UPDATE_PUBLIC_KEY");
    if let Ok(key) = std::env::var("WSD_UPDATE_PUBLIC_KEY")
        && !key.trim().is_empty()
    {
        println!("cargo:rustc-env=WSD_UPDATE_PUBLIC_KEY_EFFECTIVE={key}");
    }
    embed_from_dotenv(&[
        "WSD_ADMIN_PUBKEY",
        "WSD_PLUGIN_PUBKEY",
        "WSD_AUTH_URL",
        "WSD_API_BASE",
        "WSD_SUPABASE_URL",
        "WSD_SUPABASE_ANON_KEY",
    ]);
    fastframe_i18n::build::compile_catalogs("../../i18n");
}

/// Local builds may keep these in the repository's `.env`; a set environment
/// variable (as in CI) always wins.
fn embed_from_dotenv(keys: &[&str]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.env");
    for key in keys {
        println!("cargo:rerun-if-env-changed={key}");
    }
    // A missing file would make Cargo rerun this script on every build.
    if !path.exists() {
        return;
    }
    println!("cargo:rerun-if-changed={}", path.display());
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if line.starts_with('#') || !keys.contains(&key) {
            continue;
        }
        if std::env::var(key).is_ok_and(|set| !set.trim().is_empty()) {
            continue;
        }
        let value = value.trim();
        let value = ['"', '\'']
            .into_iter()
            .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
            .unwrap_or(value);
        if !value.is_empty() {
            println!("cargo:rustc-env={key}={value}");
        }
    }
}
