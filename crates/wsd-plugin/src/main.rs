use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use ed25519_dalek::SigningKey;
use wsd_plugin_format::{
    PluginManifest, SignatureStatus, encode_private_key, encode_public_key, package_directory,
    parse_public_keys, parse_signing_key, sign_package, validate_package_id, verify_package,
};

const SAMPLE_CARGO: &str = include_str!("../../../plugins/sample/Cargo.toml");
const SAMPLE_MANIFEST: &str = include_str!("../../../plugins/sample/plugin.toml");
const SAMPLE_SOURCE: &str = include_str!("../../../plugins/sample/src/lib.rs");
const SAMPLE_WIT: &str = include_str!("../../../plugins/sample/wit/plugin.wit");

#[derive(Debug, Parser)]
#[command(
    name = "wsd-plugin",
    version,
    about = "Build, package and verify Wireless Stream Deck plugins"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Create a new plugin project from the bundled sample template
    New {
        id: String,
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        #[arg(long, value_name = "PATH")]
        path: Option<PathBuf>,
    },
    /// Build the project as a WASI-P2 component named plugin.wasm
    Build {
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Pack plugin.toml, plugin.wasm and optional icon.png into a .wsd archive
    Pack {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Add an Ed25519 signature to a package
    Sign {
        package: PathBuf,
        #[arg(long, value_name = "PRIVATE_KEY", required = true)]
        key: PathBuf,
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Verify hashes, manifests and the optional Ed25519 signature
    Verify {
        package: PathBuf,
        /// Additional trusted publisher key (base64/hex text or a file)
        #[arg(long = "public-key", action = clap::ArgAction::Append)]
        public_keys: Vec<String>,
    },
    /// Generate a private signing key file and its public counterpart
    Keygen {
        #[arg(long, value_name = "PRIVATE_KEY")]
        output: PathBuf,
        #[arg(long, value_name = "PUBLIC_KEY")]
        public_key: Option<PathBuf>,
    },
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("wsd-plugin: {error:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Commands::New { id, name, path } => new_project(&id, name.as_deref(), path.as_deref()),
        Commands::Build { project } => build_project(&project),
        Commands::Pack { project, output } => pack_project(&project, output.as_deref()),
        Commands::Sign {
            package,
            key,
            output,
        } => sign(&package, &key, output.as_deref()),
        Commands::Verify {
            package,
            public_keys,
        } => verify(&package, &public_keys),
        Commands::Keygen { output, public_key } => keygen(&output, public_key.as_deref()),
    }
}

fn new_project(id: &str, name: Option<&str>, output: Option<&Path>) -> Result<()> {
    if !validate_package_id(id) {
        bail!("plugin ID may contain only ASCII letters, digits, '-' and '_'");
    }
    let destination = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| env::current_dir().unwrap_or_default().join(id));
    fs::create_dir(&destination)
        .with_context(|| format!("could not create {}", destination.display()))?;
    for subdirectory in ["src", "wit"] {
        fs::create_dir_all(destination.join(subdirectory))?;
    }
    let display_name = name.map(str::to_owned).unwrap_or_else(|| title_case(id));
    let display_name_toml = toml::Value::String(display_name).to_string();
    let crate_name = format!("wsd-{id}");
    fs::write(
        destination.join("Cargo.toml"),
        SAMPLE_CARGO
            .replace(
                r#"name = "wsd-sample-plugin""#,
                &format!(r#"name = "{crate_name}""#),
            )
            .replace(
                r#"wsd-plugin-sdk = { path = "../../crates/wsd-plugin-sdk" }"#,
                r#"wsd-plugin-sdk = { git = "https://github.com/moonyxk/WirelessStreamDeck" }"#,
            ),
    )?;
    fs::write(
        destination.join("plugin.toml"),
        SAMPLE_MANIFEST
            .replace(r#"id = "sample""#, &format!(r#"id = "{id}""#))
            .replace(
                r#"name = "Sample Plugin""#,
                &format!("name = {display_name_toml}"),
            ),
    )?;
    fs::write(destination.join("src").join("lib.rs"), SAMPLE_SOURCE)?;
    fs::write(destination.join("wit").join("plugin.wit"), SAMPLE_WIT)?;
    println!(
        "Created plugin {} in {}",
        id,
        destination
            .canonicalize()
            .unwrap_or(destination.clone())
            .display()
    );
    Ok(())
}

fn build_project(project: &Path) -> Result<()> {
    let status = Command::new("cargo")
        .args(["build", "--release", "--target", "wasm32-wasip2"])
        .current_dir(project)
        .status()
        .context("could not start cargo")?;
    if !status.success() {
        bail!("cargo build failed with {status}");
    }
    let cargo_toml = fs::read_to_string(project.join("Cargo.toml"))?;
    let package: toml::Value = toml::from_str(&cargo_toml)?;
    let crate_name = package
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .context("Cargo.toml has no package.name")?;
    let wasm_name = format!("{}.wasm", crate_name.replace('-', "_"));
    let built = project
        .join("target")
        .join("wasm32-wasip2")
        .join("release")
        .join(wasm_name);
    fs::copy(&built, project.join("plugin.wasm"))
        .with_context(|| format!("could not copy {}", built.display()))?;
    println!("Built {}", project.join("plugin.wasm").display());
    Ok(())
}

fn pack_project(project: &Path, output: Option<&Path>) -> Result<()> {
    let manifest_text = fs::read_to_string(project.join("plugin.toml"))?;
    let manifest: PluginManifest = toml::from_str(&manifest_text)?;
    wsd_plugin_format::validate_plugin_manifest(&manifest)
        .map_err(|error| anyhow::anyhow!(error))?;
    let output = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| project.join(format!("{}-{}.wsd", manifest.id, manifest.version)));
    let info = package_directory(project, &output, None)?;
    println!(
        "Packed {} v{} as {} ({})",
        info.name,
        info.version,
        output.display(),
        signature_label(&info.signature)
    );
    Ok(())
}

fn sign(package: &Path, key: &Path, output: Option<&Path>) -> Result<()> {
    let key_text = fs::read_to_string(key)
        .with_context(|| format!("could not read signing key {}", key.display()))?;
    let signing_key = parse_signing_key(key_text.trim())?;
    let info = sign_package(package, output, &signing_key)?;
    println!(
        "Signed {} v{} as {}",
        info.name,
        info.version,
        output.unwrap_or(package).display()
    );
    Ok(())
}

fn verify(package: &Path, key_values: &[String]) -> Result<()> {
    let mut trusted = match env::var("WSD_PLUGIN_PUBKEY") {
        Ok(value) if !value.trim().is_empty() => parse_public_keys(&value)?,
        _ => Vec::new(),
    };
    for value in key_values {
        let path = Path::new(value);
        let encoded = if path.is_file() {
            fs::read_to_string(path)?
        } else {
            value.clone()
        };
        trusted.extend(parse_public_keys(&encoded)?);
    }
    trusted.sort_by_key(|key| key.to_bytes());
    trusted.dedup_by_key(|key| key.to_bytes());
    let package = verify_package(package, &trusted)?;
    println!("{} v{}", package.info.name, package.info.version);
    println!("ID: {}", package.info.id);
    println!("Signature: {}", signature_label(&package.info.signature));
    if package.info.capabilities.is_empty()
        || package
            .info
            .capabilities
            .iter()
            .all(|capability| capability == "none")
    {
        println!("Capabilities: none");
    } else {
        println!("Capabilities: {}", package.info.capabilities.join(", "));
    }
    Ok(())
}

fn keygen(output: &Path, public_output: Option<&Path>) -> Result<()> {
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).context("system randomness is unavailable")?;
    let signing_key = SigningKey::from_bytes(&seed);
    let public_path = public_output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("{}.pub", output.display())));
    write_new_private_file(output, &format!("{}\n", encode_private_key(&signing_key)))?;
    write_new_file(
        &public_path,
        &format!("{}\n", encode_public_key(signing_key.verifying_key())),
    )?;
    println!("Private key written to {}", output.display());
    println!("Public key written to {}", public_path.display());
    Ok(())
}

fn write_new_private_file(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

fn write_new_file(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

fn signature_label(status: &SignatureStatus) -> &'static str {
    match status {
        SignatureStatus::Official => "official",
        SignatureStatus::Foreign { .. } => "foreign",
        SignatureStatus::Unsigned => "unsigned",
    }
}

fn title_case(value: &str) -> String {
    value
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut characters = part.chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + characters.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plugin_ids() {
        assert!(validate_package_id("sample-plugin_2"));
        assert!(!validate_package_id("../sample"));
    }

    #[test]
    fn titles_generated_projects() {
        assert_eq!(title_case("my-cool_plugin"), "My Cool Plugin");
    }

    #[test]
    fn creates_the_bundled_sample_template() {
        let temporary = tempfile::tempdir().unwrap();
        new_project(
            "demo",
            Some("Demo Plugin"),
            Some(&temporary.path().join("demo")),
        )
        .unwrap();
        assert!(temporary.path().join("demo/wit/plugin.wit").is_file());
        let source = fs::read_to_string(temporary.path().join("demo/src/lib.rs")).unwrap();
        assert!(source.contains("wsd_plugin_sdk::export_plugin!"));
        let manifest = fs::read_to_string(temporary.path().join("demo/plugin.toml")).unwrap();
        assert!(manifest.contains("id = \"demo\""));
        assert!(manifest.contains("name = \"Demo Plugin\""));
    }

    #[test]
    fn packs_and_signs_the_repository_sample() {
        let temporary = tempfile::tempdir().unwrap();
        let package = temporary.path().join("sample-0.1.0.wsd");
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/sample");
        pack_project(&sample, Some(&package)).unwrap();
        let unsigned = verify_package(&package, &[]).unwrap();
        assert_eq!(unsigned.info.signature, SignatureStatus::Unsigned);

        let key = SigningKey::from_bytes(&[11; 32]);
        sign_package(&package, None, &key).unwrap();
        let official = verify_package(&package, &[key.verifying_key()]).unwrap();
        assert_eq!(official.info.signature, SignatureStatus::Official);
    }

    #[test]
    fn keygen_only_persists_the_requested_private_file() {
        let temporary = tempfile::tempdir().unwrap();
        let private = temporary.path().join("signing.key");
        let public = temporary.path().join("signing.pub");
        keygen(&private, Some(&public)).unwrap();
        let signing = parse_signing_key(fs::read_to_string(&private).unwrap().trim()).unwrap();
        assert_eq!(
            fs::read_to_string(public).unwrap().trim(),
            encode_public_key(signing.verifying_key())
        );
    }
}
