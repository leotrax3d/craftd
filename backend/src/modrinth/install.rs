//! Writing downloaded mods and plugins into a server directory.

use std::path::Path;

use super::{
    client::{Client, VersionFile},
    validate_download_url, validate_filename, ModrinthError, MAX_JAR_BYTES,
};
use crate::files::{fs, FileError, RelPath, Root};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Modrinth(#[from] ModrinthError),
    #[error(transparent)]
    File(#[from] FileError),
}

/// Downloads `file` into `<server_dir>/<folder>/` (blocking).
///
/// The name and URL are validated, the data is streamed into a temporary
/// file and only renamed to its final name after the SHA-512 matched. With
/// `overwrite == false` an existing file of that name is never touched.
/// Returns the lowercase SHA-512 hex of the stored file.
pub fn install_file(
    client: &Client,
    server_dir: &Path,
    folder: &str,
    file: &VersionFile,
    overwrite: bool,
) -> Result<String, InstallError> {
    let name = validate_filename(&file.filename)?;
    validate_download_url(&file.url)?;
    let sha512 = file
        .hashes
        .sha512
        .as_deref()
        .ok_or_else(|| ModrinthError::BadResponse("file has no SHA-512 hash".into()))?
        .to_ascii_lowercase();
    if file.size > MAX_JAR_BYTES {
        return Err(ModrinthError::TooLarge.into());
    }

    let root = Root::open(server_dir)?;
    let folder_path = RelPath::parse(folder)?;
    match fs::mkdir(&root, &folder_path) {
        Ok(()) | Err(FileError::Exists) => {}
        Err(e) => return Err(e.into()),
    }
    let (tmp, mut out) = fs::prepare_upload(&root, &folder_path, name, overwrite)?;
    client.download_verified(&file.url, &sha512, MAX_JAR_BYTES, &mut out)?;
    out.sync_all().map_err(FileError::from)?;
    drop(out);
    tmp.commit(overwrite)?;
    Ok(sha512)
}

/// Deletes `<folder>/<filename>` from the server directory. A file that is
/// already gone is not an error.
pub fn remove_file(server_dir: &Path, folder: &str, filename: &str) -> Result<(), InstallError> {
    validate_filename(filename)?;
    let root = Root::open(server_dir)?;
    let path = RelPath::parse(&format!("{folder}/{filename}"))?;
    match fs::delete(&root, &path) {
        Ok(()) | Err(FileError::NotFound) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
