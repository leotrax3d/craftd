//! Server icons: `server-icon.png` in the server's data directory.
//!
//! Minecraft only shows a 64x64 PNG there. Whatever the user sends is
//! untrusted, so it is never stored as it is: [`normalize`] checks the size
//! and the format (PNG, JPEG or WebP, found by the content, not the name),
//! decodes it with limits, cuts the middle square, scales it to 64x64 and
//! encodes a fresh PNG. Metadata and trailing data are gone that way.
//!
//! Files are read and written through [`crate::safefile`] and `O_NOFOLLOW`,
//! the container could have replaced the file with a symlink.

use std::{
    fs,
    io::{Cursor, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use base64::Engine;
use image::{imageops::FilterType, DynamicImage, ImageFormat, ImageReader, Limits};

use crate::safefile::{self, SafeFileError};

pub const FILE_NAME: &str = "server-icon.png";
/// Side of the stored icon in pixels.
pub const SIZE: u32 = 64;
/// Largest accepted upload in bytes.
pub const MAX_INPUT_BYTES: usize = 1024 * 1024;
/// Smaller images would be blown up into a blur.
const MIN_SIDE: u32 = 16;
/// Larger images are refused before they are decoded (memory use).
const MAX_SIDE: u32 = 4096;
/// Allocation limit while decoding.
const MAX_ALLOC_BYTES: u64 = 96 * 1024 * 1024;
/// Icons written by craftd are small; refuse to serve anything bigger.
const MAX_SERVED_BYTES: u64 = 1024 * 1024;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum IconError {
    #[error("the image is larger than 1 MiB")]
    TooLarge,
    #[error("not a PNG, JPEG or WebP image")]
    Unsupported,
    #[error("the image must be between 16 and 4096 pixels wide and high")]
    Dimensions,
    #[error("the image cannot be decoded")]
    Decode,
}

fn limits() -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(MAX_SIDE);
    l.max_image_height = Some(MAX_SIDE);
    l.max_alloc = Some(MAX_ALLOC_BYTES);
    l
}

/// Validates an uploaded image and returns the 64x64 PNG to store.
pub fn normalize(bytes: &[u8]) -> Result<Vec<u8>, IconError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(IconError::TooLarge);
    }
    let reader = || ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let format = reader()
        .map_err(|_| IconError::Unsupported)?
        .format()
        .filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP))
        .ok_or(IconError::Unsupported)?;

    // Dimensions come from the header: huge images are refused unread.
    let (w, h) = reader()
        .map_err(|_| IconError::Decode)?
        .into_dimensions()
        .map_err(|_| IconError::Decode)?;
    if !(MIN_SIDE..=MAX_SIDE).contains(&w) || !(MIN_SIDE..=MAX_SIDE).contains(&h) {
        return Err(IconError::Dimensions);
    }

    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    let img = reader.decode().map_err(|_| IconError::Decode)?;

    let side = w.min(h);
    let square = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let icon = if side == SIZE {
        DynamicImage::ImageRgba8(square.to_rgba8())
    } else {
        // Nearest neighbour keeps pixel art crisp when it is scaled up by a
        // whole factor; everything else is smoothed.
        let filter = if side < SIZE && SIZE.is_multiple_of(side) {
            FilterType::Nearest
        } else {
            FilterType::Lanczos3
        };
        DynamicImage::ImageRgba8(image::imageops::resize(&square, SIZE, SIZE, filter))
    };
    let mut out = Cursor::new(Vec::new());
    icon.write_to(&mut out, ImageFormat::Png)
        .map_err(|_| IconError::Decode)?;
    Ok(out.into_inner())
}

/// Decodes the base64 of an upload sent inside a JSON body (no data URL
/// prefix) and runs it through [`normalize`].
pub fn normalize_base64(data: &str) -> Result<Vec<u8>, IconError> {
    // 4 characters per 3 bytes: check before allocating.
    if data.len() > MAX_INPUT_BYTES / 3 * 4 + 8 {
        return Err(IconError::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| IconError::Unsupported)?;
    normalize(&bytes)
}

/// Stores a normalized icon in the server directory.
pub fn write(dir: &Path, png: &[u8]) -> Result<(), SafeFileError> {
    let path = safefile::check_target(dir, FILE_NAME)?;
    safefile::write_atomic(dir, &path, png)
}

/// Removes the icon; returns whether there was one.
pub fn remove(dir: &Path) -> Result<bool, SafeFileError> {
    let path = safefile::check_target(dir, FILE_NAME)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Modification time of the icon in unix seconds (used as a cache key);
/// `None` if there is no regular file.
pub fn modified(dir: &Path) -> Option<i64> {
    let meta = fs::symlink_metadata(dir.join(FILE_NAME)).ok()?;
    if !meta.is_file() || meta.len() > MAX_SERVED_BYTES {
        return None;
    }
    let secs = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    i64::try_from(secs).ok()
}

/// Reads the icon for serving; `None` if there is none.
pub fn read(dir: &Path) -> Result<Option<Vec<u8>>, SafeFileError> {
    let path = safefile::check_target(dir, FILE_NAME)?;
    let f = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(SafeFileError::Unsafe),
    };
    if f.metadata()?.len() > MAX_SERVED_BYTES {
        return Err(SafeFileError::TooLarge);
    }
    let mut data = Vec::new();
    f.take(MAX_SERVED_BYTES).read_to_end(&mut data)?;
    Ok(Some(data))
}

#[cfg(test)]
mod tests;
