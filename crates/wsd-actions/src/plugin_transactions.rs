#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const FILE_REPLACEMENT_FORMAT: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileReplacementFault {
    AfterBackupRename,
    AfterStageRename,
}

#[derive(Debug)]
pub(crate) enum TransactionError {
    Failure(String),
    SimulatedCrash(String),
}

impl TransactionError {
    pub(crate) fn into_message(self) -> (String, bool) {
        match self {
            Self::Failure(message) => (message, false),
            Self::SimulatedCrash(message) => (message, true),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FileReplacementMarker {
    format: u8,
    operation: String,
    generation: String,
    destination: String,
    had_destination: bool,
    previous_sha256: Option<String>,
    staged_sha256: String,
}

struct FileReplacementPaths {
    destination: PathBuf,
    temporary: PathBuf,
    backup: PathBuf,
    marker: PathBuf,
    marker_temporary: PathBuf,
}

impl FileReplacementPaths {
    fn new(directory: &Path, destination_name: &str) -> Self {
        let marker = directory.join(format!(".{destination_name}.replace.json"));
        Self {
            destination: directory.join(destination_name),
            temporary: directory.join(format!("{destination_name}.tmp")),
            backup: directory.join(format!("{destination_name}.bak")),
            marker_temporary: directory.join(format!(".{destination_name}.replace.json.tmp")),
            marker,
        }
    }
}

pub(crate) fn recover_file_replacement<V>(
    directory: &Path,
    destination_name: &str,
    validate: V,
) -> Result<Vec<String>, String>
where
    V: Fn(&Path) -> Result<(), String>,
{
    let paths = FileReplacementPaths::new(directory, destination_name);
    let marker = read_marker_if_present(&paths.marker)?;
    if let Some(marker) = marker {
        return recover_marked_file(&paths, marker, &validate);
    }

    let mut recovered = Vec::new();
    if path_exists(&paths.marker_temporary)? {
        remove_regular_file(&paths.marker_temporary)?;
        recovered.push(format!(
            "removed incomplete replacement marker {}",
            paths.marker_temporary.display()
        ));
    }

    if path_exists(&paths.backup)? {
        let destination_valid = validate_existing(&paths.destination, &validate);
        if destination_valid {
            remove_regular_file(&paths.backup)?;
            recovered.push(format!(
                "kept {} and removed stale backup {}",
                paths.destination.display(),
                paths.backup.display()
            ));
        } else if validate_existing(&paths.backup, &validate) {
            if path_exists(&paths.destination)? {
                remove_regular_file(&paths.destination)?;
            }
            fs::rename(&paths.backup, &paths.destination).map_err(|error| {
                format!(
                    "could not restore {} from {}: {error}",
                    paths.destination.display(),
                    paths.backup.display()
                )
            })?;
            recovered.push(format!(
                "restored {} from stale backup {}",
                paths.destination.display(),
                paths.backup.display()
            ));
        } else {
            return Err(format!(
                "neither {} nor its backup {} is valid",
                paths.destination.display(),
                paths.backup.display()
            ));
        }
    }

    if path_exists(&paths.temporary)? {
        remove_regular_file(&paths.temporary)?;
        recovered.push(format!(
            "removed orphaned staged file {}",
            paths.temporary.display()
        ));
    }
    if !recovered.is_empty() {
        sync_directory(directory)?;
    }
    Ok(recovered)
}

pub(crate) fn replace_file_recoverably<V, F>(
    directory: &Path,
    destination_name: &str,
    bytes: &[u8],
    validate: V,
    fault: F,
) -> Result<(), TransactionError>
where
    V: Fn(&Path) -> Result<(), String>,
    F: Fn(FileReplacementFault) -> Result<(), TransactionError>,
{
    let paths = FileReplacementPaths::new(directory, destination_name);
    fs::create_dir_all(directory).map_err(|error| {
        TransactionError::Failure(format!(
            "could not create replacement directory {}: {error}",
            directory.display()
        ))
    })?;

    let recovery = recover_file_replacement(directory, destination_name, &validate)
        .map_err(TransactionError::Failure)?;
    if !recovery.is_empty() {
        return Err(TransactionError::Failure(format!(
            "recovered an interrupted {destination_name} replacement; retry the operation ({})",
            recovery.join("; ")
        )));
    }

    let had_destination = path_exists(&paths.destination).map_err(TransactionError::Failure)?;
    let previous_sha256 = if had_destination {
        validate(&paths.destination).map_err(TransactionError::Failure)?;
        Some(sha256_file(&paths.destination).map_err(TransactionError::Failure)?)
    } else {
        None
    };

    if let Err(error) = write_new_synced_file(&paths.temporary, bytes)
        .and_then(|()| validate(&paths.temporary).map_err(io::Error::other))
    {
        let cleanup = remove_regular_file_if_present(&paths.temporary);
        let message = format!("could not stage replacement: {error}");
        return Err(TransactionError::Failure(match cleanup {
            Ok(()) => message,
            Err(cleanup) => format!("{message}; staging cleanup also failed: {cleanup}"),
        }));
    }
    let staged_sha256 = sha256_file(&paths.temporary).map_err(TransactionError::Failure)?;
    let marker = FileReplacementMarker {
        format: FILE_REPLACEMENT_FORMAT,
        operation: "replace-file".into(),
        generation: Uuid::new_v4().to_string(),
        destination: destination_name.into(),
        had_destination,
        previous_sha256,
        staged_sha256,
    };
    if let Err(error) = write_marker(&paths, &marker) {
        let _ = remove_regular_file_if_present(&paths.temporary);
        return Err(TransactionError::Failure(error));
    }

    let commit_result = (|| -> Result<(), TransactionError> {
        if had_destination {
            fs::rename(&paths.destination, &paths.backup).map_err(|error| {
                TransactionError::Failure(format!(
                    "could not back up {}: {error}",
                    paths.destination.display()
                ))
            })?;
            sync_directory(directory).map_err(TransactionError::Failure)?;
            fault(FileReplacementFault::AfterBackupRename)?;
        }
        fs::rename(&paths.temporary, &paths.destination).map_err(|error| {
            TransactionError::Failure(format!(
                "could not publish staged replacement {}: {error}",
                paths.destination.display()
            ))
        })?;
        sync_directory(directory).map_err(TransactionError::Failure)?;
        fault(FileReplacementFault::AfterStageRename)?;
        if path_exists(&paths.backup).map_err(TransactionError::Failure)? {
            remove_regular_file(&paths.marker).map_err(TransactionError::Failure)?;
            sync_directory(directory).map_err(TransactionError::Failure)?;
            remove_regular_file(&paths.backup).map_err(TransactionError::Failure)?;
        } else {
            remove_regular_file(&paths.marker).map_err(TransactionError::Failure)?;
        }
        sync_directory(directory).map_err(TransactionError::Failure)?;
        Ok(())
    })();

    let Err(commit_error) = commit_result else {
        return Ok(());
    };
    let (message, simulated_crash) = commit_error.into_message();
    if simulated_crash {
        return Err(TransactionError::SimulatedCrash(message));
    }
    match rollback_file_replacement(&paths, &marker, &validate) {
        Ok(()) => Err(TransactionError::Failure(message)),
        Err(rollback) => Err(TransactionError::Failure(format!(
            "{message}; rollback also failed: {rollback}"
        ))),
    }
}

pub(crate) fn write_new_synced_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

pub(crate) fn sync_file(path: &Path) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("could not sync {}: {error}", path.display()))
}

#[cfg(unix)]
pub(crate) fn sync_directory(path: &Path) -> Result<(), String> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("could not sync directory {}: {error}", path.display()))
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    Ok(sha256_bytes(&fs::read(path).map_err(|error| {
        format!("could not read {}: {error}", path.display())
    })?))
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    hex_digest(Sha256::digest(bytes))
}

pub(crate) fn sha256_directory(path: &Path, maximum_bytes: u64) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    hash_directory_entry(path, Path::new(""), &mut hasher, &mut total, maximum_bytes)?;
    Ok(hex_digest(hasher.finalize()))
}

pub(crate) fn path_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("could not inspect {}: {error}", path.display())),
    }
}

pub(crate) fn remove_regular_file_if_present(path: &Path) -> Result<(), String> {
    if path_exists(path)? {
        remove_regular_file(path)?;
    }
    Ok(())
}

pub(crate) fn remove_regular_file(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    fs::remove_file(path).map_err(|error| format!("could not remove {}: {error}", path.display()))
}

fn recover_marked_file<V>(
    paths: &FileReplacementPaths,
    marker: FileReplacementMarker,
    validate: &V,
) -> Result<Vec<String>, String>
where
    V: Fn(&Path) -> Result<(), String>,
{
    validate_marker(paths, &marker)?;
    let destination_new =
        recover_candidate_matches(&paths.destination, &marker.staged_sha256, validate);
    let temporary_new =
        recover_candidate_matches(&paths.temporary, &marker.staged_sha256, validate);
    let backup_valid = if let Some(previous_sha256) = marker.previous_sha256.as_deref() {
        file_matches(&paths.backup, previous_sha256, validate).unwrap_or(false)
    } else {
        !path_exists(&paths.backup)?
    };

    if destination_new {
        remove_if_present(&paths.temporary)?;
        if path_exists(&paths.backup)? {
            remove_regular_file(&paths.backup)?;
        }
        remove_regular_file(&paths.marker)?;
        remove_if_present(&paths.marker_temporary)?;
        sync_directory(
            paths
                .destination
                .parent()
                .expect("replacement destination has a parent"),
        )?;
        return Ok(vec![format!(
            "completed interrupted replacement of {}",
            paths.destination.display()
        )]);
    }

    if temporary_new
        && (!path_exists(&paths.destination)? && (backup_valid || !marker.had_destination))
    {
        fs::rename(&paths.temporary, &paths.destination).map_err(|error| {
            format!(
                "could not finish replacement of {}: {error}",
                paths.destination.display()
            )
        })?;
        if path_exists(&paths.backup)? {
            remove_regular_file(&paths.backup)?;
        }
        remove_regular_file(&paths.marker)?;
        remove_if_present(&paths.marker_temporary)?;
        sync_directory(
            paths
                .destination
                .parent()
                .expect("replacement destination has a parent"),
        )?;
        return Ok(vec![format!(
            "completed interrupted replacement of {}",
            paths.destination.display()
        )]);
    }

    rollback_file_replacement(paths, &marker, validate)?;
    Ok(vec![format!(
        "rolled back incomplete replacement of {}",
        paths.destination.display()
    )])
}

fn rollback_file_replacement<V>(
    paths: &FileReplacementPaths,
    marker: &FileReplacementMarker,
    validate: &V,
) -> Result<(), String>
where
    V: Fn(&Path) -> Result<(), String>,
{
    validate_marker(paths, marker)?;
    if marker.had_destination {
        if path_exists(&paths.backup)? {
            validate(&paths.backup)?;
            let previous_sha256 = marker
                .previous_sha256
                .as_deref()
                .ok_or_else(|| "replacement marker has no previous digest".to_owned())?;
            if sha256_file(&paths.backup)? != previous_sha256 {
                return Err(format!(
                    "replacement backup {} does not match the marker",
                    paths.backup.display()
                ));
            }
            if path_exists(&paths.destination)? {
                remove_regular_file(&paths.destination)?;
            }
            fs::rename(&paths.backup, &paths.destination).map_err(|error| {
                format!(
                    "could not restore {} from {}: {error}",
                    paths.destination.display(),
                    paths.backup.display()
                )
            })?;
        } else {
            let Some(previous_sha256) = marker.previous_sha256.as_deref() else {
                return Err("replacement marker has no previous digest".into());
            };
            if !file_matches(&paths.destination, previous_sha256, validate)? {
                return Err(format!(
                    "cannot restore {} because its backup is missing",
                    paths.destination.display()
                ));
            }
        }
    } else if path_exists(&paths.destination)? {
        remove_regular_file(&paths.destination)?;
    }
    remove_if_present(&paths.temporary)?;
    remove_if_present(&paths.marker_temporary)?;
    remove_if_present(&paths.marker)?;
    sync_directory(
        paths
            .destination
            .parent()
            .expect("replacement destination has a parent"),
    )?;
    Ok(())
}

fn write_marker(
    paths: &FileReplacementPaths,
    marker: &FileReplacementMarker,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(marker)
        .map_err(|error| format!("could not encode replacement marker: {error}"))?;
    bytes.push(b'\n');
    write_new_synced_file(&paths.marker_temporary, &bytes)
        .map_err(|error| format!("could not stage replacement marker: {error}"))?;
    fs::rename(&paths.marker_temporary, &paths.marker)
        .map_err(|error| format!("could not publish replacement marker: {error}"))?;
    sync_directory(
        paths
            .destination
            .parent()
            .expect("replacement destination has a parent"),
    )
}

fn read_marker_if_present(path: &Path) -> Result<Option<FileReplacementMarker>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(format!(
                "replacement marker {} is not a file",
                path.display()
            ));
        }
        Ok(metadata) if metadata.len() > 64 * 1024 => {
            return Err(format!(
                "replacement marker {} exceeds 64 KiB",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "could not inspect replacement marker {}: {error}",
                path.display()
            ));
        }
    }
    let marker: FileReplacementMarker =
        serde_json::from_slice(&fs::read(path).map_err(|error| {
            format!(
                "could not read replacement marker {}: {error}",
                path.display()
            )
        })?)
        .map_err(|error| format!("replacement marker {} is invalid: {error}", path.display()))?;
    Ok(Some(marker))
}

fn validate_marker(
    paths: &FileReplacementPaths,
    marker: &FileReplacementMarker,
) -> Result<(), String> {
    if marker.format != FILE_REPLACEMENT_FORMAT
        || marker.operation != "replace-file"
        || marker.destination
            != paths
                .destination
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        || Uuid::parse_str(&marker.generation).is_err()
        || marker.staged_sha256.len() != 64
        || marker
            .staged_sha256
            .chars()
            .any(|character| !character.is_ascii_hexdigit())
        || marker.previous_sha256.as_ref().is_some_and(|digest| {
            digest.len() != 64
                || digest
                    .chars()
                    .any(|character| !character.is_ascii_hexdigit())
        })
    {
        return Err(format!(
            "replacement marker {} is inconsistent",
            paths.marker.display()
        ));
    }
    if marker.had_destination != marker.previous_sha256.is_some() {
        return Err(format!(
            "replacement marker {} has inconsistent prior state",
            paths.marker.display()
        ));
    }
    Ok(())
}

fn validate_existing<V>(path: &Path, validate: &V) -> bool
where
    V: Fn(&Path) -> Result<(), String>,
{
    path_exists(path).is_ok_and(|exists| exists && validate(path).is_ok())
}

fn recover_candidate_matches<V>(path: &Path, expected_sha256: &str, validate: &V) -> bool
where
    V: Fn(&Path) -> Result<(), String>,
{
    file_matches(path, expected_sha256, validate).unwrap_or(false)
}

fn file_matches<V>(path: &Path, expected_sha256: &str, validate: &V) -> Result<bool, String>
where
    V: Fn(&Path) -> Result<(), String>,
{
    if !path_exists(path)? {
        return Ok(false);
    }
    validate(path)?;
    Ok(sha256_file(path)? == expected_sha256)
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    if path_exists(path)? {
        remove_regular_file(path)?;
    }
    Ok(())
}

fn hash_directory_entry(
    root: &Path,
    relative: &Path,
    hasher: &mut Sha256,
    total: &mut u64,
    maximum_bytes: u64,
) -> Result<(), String> {
    let path = root.join(relative);
    let metadata = fs::symlink_metadata(&path)
        .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(&path)
            .map_err(|error| format!("could not read symlink {}: {error}", path.display()))?;
        let target = target.to_string_lossy().replace('\\', "/");
        *total = total
            .checked_add(target.len() as u64)
            .ok_or_else(|| "plugin directory size overflowed".to_owned())?;
        if *total > maximum_bytes {
            return Err(format!("plugin directory exceeds {maximum_bytes} bytes"));
        }
        hasher.update(b"L");
        hash_name(hasher, relative);
        hasher.update((target.len() as u64).to_le_bytes());
        hasher.update(target.as_bytes());
        return Ok(());
    }
    if metadata.is_file() {
        let size = metadata.len();
        *total = total
            .checked_add(size)
            .ok_or_else(|| "plugin directory size overflowed".to_owned())?;
        if *total > maximum_bytes {
            return Err(format!("plugin directory exceeds {maximum_bytes} bytes"));
        }
        hasher.update(b"F");
        hash_name(hasher, relative);
        let bytes = fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
        return Ok(());
    }
    if !metadata.is_dir() {
        return Err(format!(
            "plugin transaction contains special file {}",
            path.display()
        ));
    }
    hasher.update(b"D");
    hash_name(hasher, relative);
    let mut entries = fs::read_dir(&path)
        .map_err(|error| format!("could not list {}: {error}", path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("could not list {}: {error}", path.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        hash_directory_entry(
            root,
            &relative.join(entry.file_name()),
            hasher,
            total,
            maximum_bytes,
        )?;
    }
    Ok(())
}

fn hash_name(hasher: &mut Sha256, relative: &Path) {
    let name = relative.to_string_lossy().replace('\\', "/");
    hasher.update((name.len() as u64).to_le_bytes());
    hasher.update(name.as_bytes());
}

fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
