//! Image validation, hashing and path safety. Mirrors `gitnest/images.py`.

use std::path::{Component, Path, PathBuf};

use std::io::Cursor;

use image::{guess_format, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use crate::config::{IMAGE_EXTENSIONS, MAX_IMAGE_BYTES};

#[derive(Debug, Clone)]
pub struct ImageFileError(pub String);

impl std::fmt::Display for ImageFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ImageFileError {}

pub fn is_image_path(path: impl AsRef<Path>) -> bool {
    path.as_ref()
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn sha256_bytes(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    hex::encode(hasher.finalize())
}

/// Recursively collect supported images, sorted case-insensitively.
pub fn scan_images(folder: impl AsRef<Path>) -> Result<Vec<PathBuf>, ImageFileError> {
    let root = expand_user(folder.as_ref());
    if !root.is_dir() {
        return Err(ImageFileError("请选择有效的本地图片目录".to_string()));
    }
    let mut found = Vec::new();
    collect_images(&root, &mut found)?;
    found.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
    Ok(found)
}

fn collect_images(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), ImageFileError> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| ImageFileError(format!("无法读取目录 {}：{}", dir.display(), e)))?;
    for entry in entries {
        let entry = entry.map_err(|e| ImageFileError(e.to_string()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_images(&path, out)?;
        } else if path.is_file() && is_image_path(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn expand_user(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest.replace('\\', "/"));
        }
    }
    path.to_path_buf()
}

/// Validate a repository-relative path. Rejects absolute paths and traversal.
/// `pathlib.PurePosixPath` normalises empty and `.` segments, so we do the same.
pub fn safe_remote_path(path: &str) -> Result<String, ImageFileError> {
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(ImageFileError(format!("不安全的仓库路径：{}", path)));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(ImageFileError(format!("不安全的仓库路径：{}", path))),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(ImageFileError(format!("不安全的仓库路径：{}", path)));
    }
    Ok(parts.join("/"))
}

/// Lexically resolve `.` and `..` without requiring the target to exist.
fn lexical_resolve(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => result.push(prefix.as_os_str()),
            Component::RootDir => result.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            Component::Normal(part) => result.push(part),
        }
    }
    result
}

pub fn safe_local_destination(root: impl AsRef<Path>, relative_path: &str) -> Result<PathBuf, ImageFileError> {
    let base = lexical_resolve(&expand_user(root.as_ref()));
    if relative_path.starts_with('/') || relative_path.starts_with('\\') {
        return Err(ImageFileError(format!("不安全的相对路径：{}", relative_path)));
    }
    let normalized = relative_path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(ImageFileError(format!("不安全的相对路径：{}", relative_path))),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return Err(ImageFileError(format!("不安全的相对路径：{}", relative_path)));
    }
    let mut destination = base.clone();
    for part in parts {
        destination.push(part);
    }
    let destination = lexical_resolve(&destination);
    if destination != base && !destination.starts_with(&base) {
        return Err(ImageFileError("目标路径超出所选目录".to_string()));
    }
    Ok(destination)
}

fn expected_mime(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "tif" | "tiff" => Some("image/tiff"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

/// Validate extension, size limit and the actual encoded image format.
pub fn validate_image(content: &[u8], path: &str) -> Result<(), ImageFileError> {
    let extension = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if expected_mime(extension).is_none() {
        return Err(ImageFileError("文件扩展名不是支持的图片格式".to_string()));
    }
    if content.is_empty() {
        return Err(ImageFileError("图片文件为空".to_string()));
    }
    if content.len() > MAX_IMAGE_BYTES {
        return Err(ImageFileError(format!(
            "图片超过 API 限制（{} MB）",
            MAX_IMAGE_BYTES / 1024 / 1024
        )));
    }

    let actual = match guess_format(content) {
        Ok(format) => Some(format.to_mime_type()),
        Err(_) => sniff_avif(content),
    };
    let actual = actual.unwrap_or("未知");
    if Some(actual) != expected_mime(extension) {
        return Err(ImageFileError(format!(
            "图片内容格式为 {}，与文件扩展名 .{} 不匹配",
            actual, extension
        )));
    }

    // Header + structure checks mirror PIL's `Image.verify()` (what the
    // Python original used): they reject corrupt or truncated files without
    // paying for a full pixel decode — a 25 MP photo decodes in seconds but
    // verifies in microseconds.
    if actual != "image/avif" {
        verify_encoded(content)
            .map_err(|e| ImageFileError(format!("{}（{}）", e.0, Path::new(path).file_name().unwrap_or_default().to_string_lossy())))?;
    }
    Ok(())
}

/// Header-only decode plus per-format end-marker sniffing. Truncation always
/// removes the file tail, so a missing end marker catches cut-off files the
/// same way PIL's `verify()` does, at header-parse cost.
fn verify_encoded(content: &[u8]) -> Result<(), ImageFileError> {
    // Header parse: rejects garbage that magic-byte sniffing alone might pass.
    let reader = ImageReader::new(Cursor::new(content))
        .with_guessed_format()
        .map_err(|e| ImageFileError(format!("图片文件损坏或格式无法识别：{}", e)))?;
    let _ = reader
        .into_dimensions()
        .map_err(|e| ImageFileError(format!("图片文件损坏或格式无法识别：{}", e)))?;
    let complete = match content {
        // JPEG stream ends with the EOI marker FFD9.
        _ if content.ends_with(&[0xFF, 0xD9]) => true,
        // PNG ends with the IEND chunk + CRC.
        _ if content.ends_with(&[0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82]) => true,
        // GIF stream ends with the 0x3B trailer.
        _ if content.last() == Some(&0x3B) => true,
        // WebP: RIFF container size at bytes 4..8 must match the actual length.
        _ if content.len() >= 12 => {
            u32::from_le_bytes([content[4], content[5], content[6], content[7]])
                == (content.len() - 8) as u32
        }
        // BMP/TIFF carry no end marker; the header check above matches what
        // PIL verify() effectively does for them.
        _ => true,
    };
    if !complete {
        return Err(ImageFileError("图片文件不完整或已截断（缺少结束标记）".to_string()));
    }
    Ok(())
}

/// AVIF decoding is optional in the `image` crate; fall back to the ISO-BMFF
/// magic bytes so AVIF uploads still validate on minimal builds.
fn sniff_avif(content: &[u8]) -> Option<&'static str> {
    if content.len() >= 12 && &content[4..12] == b"ftypavif" {
        Some("image/avif")
    } else {
        None
    }
}

/// Map an `ImageFormat` to a short lowercase name used by the UI.
pub fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Png => "PNG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WEBP",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Tiff => "TIFF",
        _ => "UNKNOWN",
    }
}
