//! Local cache for remote previews and generated thumbnails.
//! Mirrors `gitnest/image_cache.py`, including tolerant truncated-JPEG handling.

use std::path::{Path, PathBuf};

use image::imageops::thumbnail;
use image::{load_from_memory, DynamicImage, RgbImage};
use sha2::{Digest, Sha256};

/// One entry in the remote image cache.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CacheEntry {
    pub original: Option<String>,
    pub thumbnail: Option<String>,
    pub error: Option<String>,
}

/// Bumped whenever thumbnail generation changes so stale, distorted cached
/// images from an older build are never reused.
const CACHE_VERSION: &str = "v2";

pub fn cache_key(remote_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(CACHE_VERSION.as_bytes());
    hasher.update(b"\0");
    hasher.update(remote_path.as_bytes());
    hex::encode(hasher.finalize())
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

fn paths_for(remote_path: &str, cache_root: &Path) -> (PathBuf, PathBuf) {
    let root = expand_user(cache_root);
    let key = cache_key(remote_path);
    let suffix = Path::new(remote_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_else(|| ".img".to_string());
    (
        root.join("original").join(format!("{}{}", key, suffix)),
        root.join("thumbs").join(format!("{}.jpg", key)),
    )
}

/// Return cached (original, thumbnail) paths without downloading anything.
pub fn cached_remote_image(remote_path: &str, cache_root: &Path) -> Option<(PathBuf, PathBuf)> {
    let (original, thumbnail) = paths_for(remote_path, cache_root);
    if thumbnail.is_file() {
        Some((original, thumbnail))
    } else {
        None
    }
}

/// Decode a preview, tolerating a few missing trailing bytes in a JPEG.
/// Pillow's `LOAD_TRUNCATED_IMAGES` behaviour is emulated by appending an EOI
/// marker when it is missing; a genuinely unreadable file still fails.
fn decode_for_preview(content: &[u8]) -> Result<DynamicImage, String> {
    let is_jpeg = content.starts_with(&[0xFF, 0xD8]);
    let mut data = content.to_vec();
    if is_jpeg && !content.ends_with(&[0xFF, 0xD9]) {
        data.extend_from_slice(&[0xFF, 0xD9]);
    }
    load_from_memory(&data).map_err(|e| e.to_string())
}

/// Pillow fills undecoded JPEG blocks with mid-gray. Reject previews that are
/// almost entirely that fill colour, as they would be misleading.
/// Fit dimensions inside a bounding box while preserving aspect ratio,
/// matching Pillow's `Image.thumbnail` (unlike `imageops::thumbnail`, which
/// stretches to the exact box).
fn thumbnail_dims(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (max_width, max_height);
    }
    if width <= max_width && height <= max_height {
        return (width, height);
    }
    let scale = (max_width as f32 / width as f32).min(max_height as f32 / height as f32);
    (
        (width as f32 * scale).round().max(1.0) as u32,
        (height as f32 * scale).round().max(1.0) as u32,
    )
}

/// Produce a small RGBA preview directly from the native decoded buffer,
/// avoiding a full-size RGBA copy for large camera JPEGs.
fn small_rgba(image: &DynamicImage, max_width: u32, max_height: u32) -> image::RgbaImage {
    let (w, h) = thumbnail_dims(image.width(), image.height(), max_width, max_height);
    match image {
        DynamicImage::ImageRgba8(rgba) => thumbnail(rgba, w, h),
        DynamicImage::ImageRgb8(rgb) => {
            DynamicImage::ImageRgb8(thumbnail(rgb, w, h)).to_rgba8()
        }
        DynamicImage::ImageLuma8(gray) => {
            DynamicImage::ImageLuma8(thumbnail(gray, w, h)).to_rgba8()
        }
        DynamicImage::ImageLumaA8(gray_a) => {
            DynamicImage::ImageLumaA8(thumbnail(gray_a, w, h)).to_rgba8()
        }
        other => thumbnail(&other.to_rgba8(), w, h),
    }
}

/// Read the EXIF orientation tag from a JPEG APP1 segment (equivalent to
/// Pillow's `ImageOps.exif_transpose`).
fn jpeg_exif_orientation(content: &[u8]) -> image::metadata::Orientation {
    use image::metadata::Orientation;
    if !content.starts_with(&[0xFF, 0xD8]) {
        return Orientation::NoTransforms;
    }
    let mut pos = 2usize;
    while pos + 4 <= content.len() {
        if content[pos] != 0xFF {
            break;
        }
        let marker = content[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([content[pos + 2], content[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > content.len() {
            break;
        }
        let segment = &content[pos + 4..pos + 2 + len];
        if marker == 0xE1 && segment.starts_with(b"Exif\0\0") && segment.len() >= 14 {
            let tiff = &segment[6..];
            let little_endian = &tiff[0..2] == b"II";
            let u16_at = |buf: &[u8]| -> u16 {
                if little_endian {
                    u16::from_le_bytes([buf[0], buf[1]])
                } else {
                    u16::from_be_bytes([buf[0], buf[1]])
                }
            };
            let u32_at = |buf: &[u8]| -> u32 {
                if little_endian {
                    u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
                } else {
                    u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]])
                }
            };
            if u16_at(&tiff[2..4]) == 42 {
                let ifd = u32_at(&tiff[4..8]) as usize;
                if ifd + 2 <= tiff.len() {
                    let count = u16_at(&tiff[ifd..ifd + 2]) as usize;
                    for entry_index in 0..count {
                        let entry = ifd + 2 + entry_index * 12;
                        if entry + 12 > tiff.len() {
                            break;
                        }
                        if u16_at(&tiff[entry..entry + 2]) == 0x0112 {
                            let value = u16_at(&tiff[entry + 8..entry + 10]) as u8;
                            return Orientation::from_exif(value).unwrap_or(Orientation::NoTransforms);
                        }
                    }
                }
            }
        }
        pos += 2 + len;
    }
    Orientation::NoTransforms
}

fn mostly_undecoded(image: &DynamicImage) -> bool {
    let small = small_rgba(image, 160, 160);
    let total = small.width() as usize * small.height() as usize;
    if total == 0 {
        return false;
    }
    let fill = small
        .pixels()
        .filter(|p| {
            let [r, g, b, _] = p.0;
            (r as i32 - 128).abs() <= 2 && (g as i32 - 128).abs() <= 2 && (b as i32 - 128).abs() <= 2
        })
        .count();
    fill as f64 / total as f64 > 0.98
}

fn write_thumbnail(
    source: &DynamicImage,
    target: &Path,
    quality: u8,
    check_truncation: bool,
    orientation: image::metadata::Orientation,
) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if check_truncation && mostly_undecoded(source) {
        return Err("图片数据严重不完整，请重新下载或复制该文件".to_string());
    }
    let mut oriented;
    let image_ref = if orientation != image::metadata::Orientation::NoTransforms {
        oriented = source.clone();
        oriented.apply_orientation(orientation);
        &oriented
    } else {
        source
    };
    let small = small_rgba(image_ref, 480, 360);
    // Composite transparent pixels over white, as Pillow's thumbnail helper does.
    let mut rgb = RgbImage::new(small.width(), small.height());
    for (x, y, pixel) in small.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        let alpha = a as f32 / 255.0;
        let blend = |channel: u8| -> u8 {
            (channel as f32 * alpha + 255.0 * (1.0 - alpha)).round() as u8
        };
        rgb.put_pixel(x, y, image::Rgb([blend(r), blend(g), blend(b)]));
    }
    let mut file = std::fs::File::create(target).map_err(|e| e.to_string())?;
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, quality);
    encoder
        .encode(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())
}

/// Persist the original bytes and a display-sized JPEG thumbnail.
pub fn save_remote_image(
    content: &[u8],
    remote_path: &str,
    cache_root: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let (original, thumbnail) = paths_for(remote_path, cache_root);
    if let Some(parent) = original.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if let Some(parent) = thumbnail.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if !original.exists() || std::fs::read(&original).map_or(true, |old| old != content) {
        std::fs::write(&original, content).map_err(|e| e.to_string())?;
    }
    let source = decode_for_preview(content)
        .map_err(|e| format!("无法生成图片缩略图：{}（{}）", remote_path, e))?;
    let missing_eoi = content.starts_with(&[0xFF, 0xD8]) && !content.ends_with(&[0xFF, 0xD9]);
    let orientation = jpeg_exif_orientation(content);
    write_thumbnail(&source, &thumbnail, 84, missing_eoi, orientation)
        .map_err(|e| format!("无法生成图片缩略图：{}（{}）", remote_path, e))?;
    Ok((original, thumbnail))
}

/// Create or reuse a small local preview without loading the original twice.
pub fn create_local_thumbnail(path: &Path, cache_root: &Path) -> Result<PathBuf, String> {
    let source_path = expand_user(path);
    let metadata = std::fs::metadata(&source_path).map_err(|e| e.to_string())?;
    let identity = format!(
        "{}\0{}\0{}\0{}",
        CACHE_VERSION,
        source_path.display(),
        metadata.len(),
        metadata.modified().map_or(0, |t| t
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()))
    );
    let mut hasher = Sha256::new();
    hasher.update(identity.as_bytes());
    let key = hex::encode(hasher.finalize());
    let root = expand_user(cache_root).join("local-thumbs");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let thumbnail = root.join(format!("{}.jpg", key));
    if thumbnail.is_file() {
        return Ok(thumbnail);
    }

    // Check the JPEG EOI marker by seeking to the tail instead of reading the
    // entire (possibly tens of MB) file twice.
    let mut handle = std::fs::File::open(&source_path).map_err(|e| e.to_string())?;
    let len = handle.metadata().map_err(|e| e.to_string())?.len();
    let mut tail = [0u8; 2];
    let missing_eoi = if len >= 2 {
        use std::io::{Read, Seek, SeekFrom};
        handle
            .seek(SeekFrom::End(-2))
            .and_then(|_| handle.read_exact(&mut tail))
            .map_err(|e| e.to_string())?;
        tail != [0xFF, 0xD9]
    } else {
        true
    };
    drop(handle);

    let content = std::fs::read(&source_path).map_err(|e| e.to_string())?;
    let source = decode_for_preview(&content)
        .map_err(|e| format!("无法生成图片缩略图：{}（{}）", source_path.display(), e))?;
    let orientation = jpeg_exif_orientation(&content);
    write_thumbnail(&source, &thumbnail, 82, missing_eoi, orientation)
        .map_err(|e| format!("无法生成图片缩略图：{}（{}）", source_path.display(), e))?;
    Ok(thumbnail)
}

/// Summary of the on-disk preview cache: `(file count, total bytes)`.
pub fn cache_stats(cache_root: &Path) -> (usize, u64) {
    let root = expand_user(cache_root);
    let mut count = 0;
    let mut bytes = 0u64;
    for sub in ["original", "thumbs"] {
        let dir = root.join(sub);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        count += 1;
                        bytes += meta.len();
                    }
                }
            }
        }
    }
    (count, bytes)
}

/// Remove cached files older than `max_age`, then enforce a total size cap by
/// deleting the oldest files first. Returns `(files removed, bytes freed)`.
///
/// Thumbnails (a few KB each) are managed SEPARATELY from full-size originals
/// (20-30 MB each): keeping `thumbs/` intact means the remote gallery stays
/// instant even when `original/` is cleaned to reclaim space — the UI only
/// needs the thumbnail path to display a card, and re-downloads an original
/// only when the user opens a full-size preview. Files modified within the
/// last 10 minutes are never deleted so a concurrent download cannot lose
/// its output mid-write.
pub fn cleanup_cache(cache_root: &Path, max_age: std::time::Duration, max_bytes: u64) -> (usize, u64) {
    let root = expand_user(cache_root);
    let now = std::time::SystemTime::now();
    let active_cutoff = std::time::Duration::from_secs(10 * 60);
    const THUMB_MAX_BYTES: u64 = 100 * 1024 * 1024;

    let mut removed = 0usize;
    let mut freed = 0u64;

    for (sub, cap) in [("original", max_bytes), ("thumbs", THUMB_MAX_BYTES)] {
        let dir = root.join(sub);
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<(std::time::SystemTime, std::path::PathBuf, u64)> = Vec::new();
        for entry in read.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() { continue }
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            entries.push((modified, entry.path(), meta.len()));
        }
        let mut keep: Vec<(std::time::SystemTime, std::path::PathBuf, u64)> = Vec::new();
        for (modified, path, size) in entries {
            let recent = now.duration_since(modified).map_or(false, |age| age < active_cutoff);
            let expired = now.duration_since(modified).map_or(false, |age| age > max_age);
            if expired && !recent && std::fs::remove_file(&path).is_ok() {
                removed += 1;
                freed += size;
            } else {
                keep.push((modified, path, size));
            }
        }
        keep.sort_by_key(|(modified, _, _)| *modified);
        let mut total: u64 = keep.iter().map(|(_, _, size)| *size).sum();
        for (modified, path, size) in keep {
            if total <= cap { break }
            let recent = now.duration_since(modified).map_or(false, |age| age < active_cutoff);
            if recent { continue }
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
                freed += size;
                total = total.saturating_sub(size);
            }
        }
    }
    if removed > 0 {
        log::info!("缓存清理完成：删除 {} 个文件，释放 {} 字节（缩略图与原图分开管理）", removed, freed);
    }
    (removed, freed)
}

/// Current original-image cache cap (4 GB fits ~140 25 MB camera photos).
/// Thumbnails use their own 100 MB cap inside `cleanup_cache`.
pub const ORIGINAL_CACHE_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Cached thumbnails expire after 90 days unless over the 100 MB cap.
pub const CACHE_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(90 * 24 * 3600);
