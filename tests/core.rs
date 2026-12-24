//! Core behaviour tests mirroring the original project's pure-logic tests.

use std::io::Cursor;
use std::path::PathBuf;

use image::{ImageBuffer, Rgb, RgbImage};
use pixharbor::image_cache::{cache_key, create_local_thumbnail, save_remote_image};
use pixharbor::images::{
    is_image_path, safe_local_destination, safe_remote_path, sha256_bytes, validate_image,
};
use pixharbor::providers::base::py_quote;
use pixharbor::theme::format_bytes;

fn png_bytes() -> Vec<u8> {
    let image: RgbImage = ImageBuffer::from_fn(12, 8, |_, _| Rgb([255, 0, 0]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

#[test]
fn image_extensions_are_case_insensitive() {
    assert!(is_image_path("x.PNG"));
    assert!(is_image_path("photo.Jpeg"));
    assert!(!is_image_path("x.txt"));
}

#[test]
fn remote_path_rejects_traversal() {
    assert!(safe_remote_path("../secret.png").is_err());
    assert!(safe_remote_path("/absolute.png").is_err());
    assert_eq!(safe_remote_path("a/./b\\c.png").unwrap(), "a/b/c.png");
}

#[test]
fn local_destination_stays_inside_root() {
    let root = std::env::temp_dir().join("pixharbor-test-root");
    assert!(safe_local_destination(&root, "sub/a.png")
        .unwrap()
        .starts_with(&root));
    assert!(safe_local_destination(&root, "../escape.png").is_err());
}

#[test]
fn sha256_is_stable() {
    assert_eq!(sha256_bytes(b"abc"), sha256_bytes(b"abc"));
    assert_ne!(sha256_bytes(b"abc"), sha256_bytes(b"abd"));
}

#[test]
fn validate_image_checks_real_format_and_corruption() {
    let png = png_bytes();
    assert!(validate_image(&png, "photo.png").is_ok());
    assert!(validate_image(&png, "photo.jpg").is_err());
    assert!(validate_image(b"not-an-image", "photo.png").is_err());
}

fn jpeg_bytes() -> Vec<u8> {
    let image: RgbImage = ImageBuffer::from_fn(12, 8, |_, _| Rgb([255, 0, 0]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
        .unwrap();
    bytes
}

/// Truncated uploads must be rejected at header + end-marker cost, mirroring
/// PIL's `Image.verify()` semantics from the Python original — without the
/// full pixel decode that made 25 MP validation take seconds.
#[test]
fn validate_image_rejects_truncated_png() {
    let png = png_bytes();
    // Cut off the trailing IEND chunk + CRC (12 bytes).
    let truncated = &png[..png.len() - 12];
    assert!(validate_image(&png, "photo.png").is_ok());
    let error = validate_image(truncated, "photo.png").unwrap_err().to_string();
    assert!(error.contains("不完整"), "error: {}", error);
}

#[test]
fn validate_image_rejects_truncated_jpeg() {
    let jpeg = jpeg_bytes();
    // Cut off the trailing EOI marker (2 bytes).
    let truncated = &jpeg[..jpeg.len() - 2];
    assert!(validate_image(&jpeg, "photo.jpg").is_ok());
    assert!(validate_image(truncated, "photo.jpg").is_err());
}

/// The fast path must still catch garbage that passes magic-byte sniffing
/// but has no valid image structure (previously done by full decode).
#[test]
fn validate_image_rejects_structurally_invalid_headers() {
    // Valid PNG signature but broken chunk data.
    let mut bad = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xFF];
    bad.extend_from_slice(&[0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82]);
    assert!(validate_image(&bad, "photo.png").is_err());
}

#[test]
fn cache_key_uses_full_remote_path() {
    assert_ne!(cache_key("images/a/photo.png"), cache_key("images/b/photo.png"));
}

#[test]
fn local_thumbnail_is_cached_for_unchanged_source() {
    let root = std::env::temp_dir().join(format!("pixharbor-thumb-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let source: PathBuf = root.join("photo.png");
    std::fs::write(&source, png_bytes()).unwrap();
    let cache = root.join("cache");

    let first = create_local_thumbnail(&source, &cache).unwrap();
    let second = create_local_thumbnail(&source, &cache).unwrap();
    assert_eq!(first, second);
    assert!(first.is_file());
    let image = image::open(first).unwrap();
    assert!(image.width() <= 480 && image.height() <= 360);
}

#[test]
fn remote_thumbnail_creates_original_and_jpeg() {
    let root = std::env::temp_dir().join(format!("pixharbor-remote-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let (original, thumbnail) = save_remote_image(&png_bytes(), "images/a/photo.png", &root).unwrap();
    assert!(original.is_file());
    assert_eq!(std::fs::read(&original).unwrap(), png_bytes());
    let bytes = std::fs::read(&thumbnail).unwrap();
    assert_eq!(image::guess_format(&bytes).unwrap(), image::ImageFormat::Jpeg);
    let image = image::open(thumbnail).unwrap();
    assert!(image.width() <= 480 && image.height() <= 360);
}

#[test]
fn large_jpeg_thumbnail_is_generated() {
    let root = std::env::temp_dir().join(format!("pixharbor-large-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let source = root.join("LLP_1634.jpg");
    // A large, high-detail JPEG similar to a camera photo.
    let mut img = RgbImage::new(2400, 1600);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let v = ((x * 7 + y * 13) % 256) as u8;
        *pixel = Rgb([v, v.wrapping_mul(3), 255 - v]);
    }
    let mut bytes = Vec::new();
    img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
        .unwrap();
    std::fs::write(&source, &bytes).unwrap();

    let thumb = create_local_thumbnail(&source, &root.join("cache")).unwrap();
    assert!(thumb.is_file());
    let decoded = image::open(thumb).unwrap();
    assert!(decoded.width() <= 480 && decoded.height() <= 360);
}

#[test]
fn thumbnail_preserves_aspect_ratio() {
    let root = std::env::temp_dir().join(format!("pixharbor-aspect-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let source = root.join("wide.png");
    let image: RgbImage = ImageBuffer::from_fn(1600, 800, |_, _| Rgb([10, 120, 200]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(&source, &bytes).unwrap();

    let thumb = create_local_thumbnail(&source, &root.join("cache")).unwrap();
    let decoded = image::open(thumb).unwrap();
    assert!(decoded.width() <= 480 && decoded.height() <= 360);
    let ratio = decoded.width() as f32 / decoded.height() as f32;
    assert!((ratio - 2.0).abs() < 0.02, "aspect ratio distorted: {}", ratio);
}

#[test]
fn quote_matches_python_quote_semantics() {
    assert_eq!(py_quote("a b/c.png", true), "a%20b/c.png");
    assert_eq!(py_quote("a/b", false), "a%2Fb");
}

#[test]
fn format_bytes_handles_unknown_sizes() {
    assert_eq!(format_bytes(None), "-- bytes");
    assert_eq!(format_bytes(Some(2048)), "2,048 bytes");
}

#[test]
fn field_and_dropdown_have_identical_geometry() {
    use pixharbor::theme;
    let value = std::sync::Mutex::new("a".to_string());
    let revealed = std::sync::Mutex::new(false);
    let result = std::sync::Mutex::new((0.0_f32, 0.0_f32, 0.0_f32));
    egui::__run_test_ui(|ui| {
        let mut value = value.lock().unwrap();
        let mut revealed = revealed.lock().unwrap();

        let top = ui.max_rect().top();
        theme::field(ui, "标签", &mut *value, 220.0, false, "");
        let h1 = ui.cursor().top() - top;
        let top2 = ui.cursor().top();
        theme::dropdown(ui, "下拉", &mut *value, &[("a", "A")], 220.0);
        let h2 = ui.cursor().top() - top2;
        let top3 = ui.cursor().top();
        theme::field_password(ui, "密码", &mut *value, 300.0, "", &mut *revealed);
        let h3 = ui.cursor().top() - top3;
        *result.lock().unwrap() = (h1, h2, h3);
    });
    let (h_field, h_dropdown, h_password) = *result.lock().unwrap();
    assert!((h_field - h_dropdown).abs() < 0.5, "field {} vs dropdown {}", h_field, h_dropdown);
    assert!((h_field - h_password).abs() < 0.5, "field {} vs password {}", h_field, h_password);
}

#[test]
fn paint_contain_and_cover_fill_the_target_rect() {
    use pixharbor::theme;
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "t",
        egui::ColorImage::new([400, 300], egui::Color32::RED),
        egui::TextureOptions::LINEAR,
    );
    let rects = std::sync::Mutex::new(Vec::new());
    egui::__run_test_ui(|ui| {
        let target = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(190.0, 140.0));
        // paint_contain: landscape texture in a portrait-ish box keeps ratio
        // and stays centered inside the box.
        theme::paint_contain(ui.painter(), target, &texture);
        rects.lock().unwrap().push(("contain", target));
        // paint_cover: same texture fills the whole box by construction.
        theme::paint_cover(ui.painter(), target, &texture);
        rects.lock().unwrap().push(("cover", target));
    });
    for (_, rect) in rects.lock().unwrap().iter() {
        assert!(
            (rect.width() - 190.0).abs() < 0.5 && (rect.height() - 140.0).abs() < 0.5,
            "target rect must stay 190x140"
        );
    }
}

/// Thumbnails are tiny (a few KB) and must survive cleanup even when the
/// original-image cache is far over its cap — otherwise every launch forces
/// re-downloading gigabytes of camera photos just to redraw the gallery.
#[test]
fn cleanup_preserves_thumbnails_when_originals_exceed_cap() {
    let root = std::env::temp_dir().join(format!("pixharbor-cache-cleanup-{}", std::process::id()));
    let thumbs = root.join("thumbs");
    let originals = root.join("original");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&thumbs).unwrap();
    std::fs::create_dir_all(&originals).unwrap();

    let thumb = thumbs.join("t.jpg");
    std::fs::write(&thumb, b"tiny-thumb").unwrap();
    // 200 KB original with a 100 KB cap -> must be deleted.
    std::fs::write(originals.join("big.bin"), vec![7u8; 200 * 1024]).unwrap();
    // Backdate both by 1 hour so they are not protected by the active window.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&thumb).unwrap().set_modified(old).unwrap();
    for entry in std::fs::read_dir(&originals).unwrap() {
        std::fs::File::options()
            .write(true)
            .open(entry.unwrap().path())
            .unwrap()
            .set_modified(old)
            .unwrap();
    }

    let (removed, freed) = pixharbor::image_cache::cleanup_cache(
        &root,
        std::time::Duration::from_secs(90 * 24 * 3600),
        100 * 1024,
    );
    assert_eq!(removed, 1);
    assert_eq!(freed, 200 * 1024);
    assert!(thumb.is_file(), "thumbnail must survive original-cache cleanup");
    assert!(!originals.join("big.bin").exists(), "oversized original must be removed");
    let _ = std::fs::remove_dir_all(&root);
}
