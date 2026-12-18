use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};

use super::*;

fn encode(img: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    match format {
        // JPEG has no alpha channel.
        ImageFormat::Jpeg => DynamicImage::ImageRgba8(img.clone())
            .to_rgb8()
            .write_to(&mut out, format),
        _ => img.write_to(&mut out, format),
    }
    .expect("encode");
    out.into_inner()
}

fn solid(w: u32, h: u32, color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba(color))
}

fn decode(png: &[u8]) -> RgbaImage {
    assert_eq!(
        image::guess_format(png).expect("format"),
        ImageFormat::Png,
        "output is a PNG"
    );
    image::load_from_memory(png).expect("decode").to_rgba8()
}

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "craftd-icon-{}",
        crate::auth::random_hex(8).expect("rnd")
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[test]
fn every_accepted_format_becomes_a_64px_png() {
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
        // Not square: the middle is cut out, then scaled.
        let out = normalize(&encode(&solid(300, 120, [200, 30, 30, 255]), format))
            .unwrap_or_else(|e| panic!("{format:?}: {e}"));
        let icon = decode(&out);
        assert_eq!(icon.dimensions(), (SIZE, SIZE), "{format:?}");
        let p = icon.get_pixel(32, 32).0;
        assert!(p[0] > 150 && p[1] < 80 && p[3] == 255, "{format:?} {p:?}");
    }
}

#[test]
fn exact_size_is_kept_pixel_for_pixel() {
    let mut img = solid(64, 64, [0, 0, 0, 0]);
    img.put_pixel(3, 4, Rgba([10, 20, 30, 255]));
    let icon = decode(&normalize(&encode(&img, ImageFormat::Png)).expect("ok"));
    assert_eq!(icon.get_pixel(3, 4).0, [10, 20, 30, 255]);
    assert_eq!(icon.get_pixel(4, 4).0[3], 0);
}

#[test]
fn small_pixel_art_is_scaled_without_blur() {
    let mut img = solid(32, 32, [0, 0, 0, 255]);
    img.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
    let icon = decode(&normalize(&encode(&img, ImageFormat::Png)).expect("ok"));
    // One source pixel is a sharp 2x2 block.
    for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert_eq!(icon.get_pixel(x, y).0, [255, 255, 255, 255]);
    }
    assert_eq!(icon.get_pixel(2, 0).0, [0, 0, 0, 255]);
}

#[test]
fn other_files_are_rejected() {
    let png = encode(&solid(64, 64, [1, 2, 3, 255]), ImageFormat::Png);
    let gif = b"GIF89a\x40\x00\x40\x00\x00\x00\x00;".to_vec();
    for (name, data) in [
        ("empty", Vec::new()),
        ("text", b"hello world".to_vec()),
        ("html", b"<html><script>alert(1)</script></html>".to_vec()),
        (
            "svg",
            b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'/>".to_vec(),
        ),
        ("gif", gif),
        ("zip", b"PK\x03\x04restofzip".to_vec()),
        ("jar", {
            let mut v = b"PK\x03\x04".to_vec();
            v.extend_from_slice(&png);
            v
        }),
    ] {
        assert_eq!(normalize(&data), Err(IconError::Unsupported), "{name}");
    }
}

#[test]
fn size_and_dimension_limits() {
    assert_eq!(
        normalize(&vec![0u8; MAX_INPUT_BYTES + 1]),
        Err(IconError::TooLarge)
    );
    for (w, h) in [(8, 8), (15, 64), (64, 15), (4097, 16), (16, 4097)] {
        let data = encode(&solid(w, h, [9, 9, 9, 255]), ImageFormat::Png);
        assert_eq!(normalize(&data), Err(IconError::Dimensions), "{w}x{h}");
    }
    assert!(normalize(&encode(&solid(16, 4096, [9, 9, 9, 255]), ImageFormat::Png)).is_ok());
}

#[test]
fn damaged_images_and_trailing_data() {
    let png = encode(&solid(128, 128, [50, 60, 70, 255]), ImageFormat::Png);
    assert_eq!(normalize(&png[..png.len() / 2]), Err(IconError::Decode));

    // Data hidden behind the image does not survive re-encoding.
    let mut with_tail = png.clone();
    with_tail.extend_from_slice(b"SECRET-PAYLOAD");
    let out = normalize(&with_tail).expect("ok");
    assert!(!out.windows(14).any(|w| w == b"SECRET-PAYLOAD"));
}

#[test]
fn base64_upload() {
    let png = encode(&solid(100, 100, [5, 5, 5, 255]), ImageFormat::Png);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    assert!(normalize_base64(&b64).is_ok());
    assert_eq!(
        normalize_base64("not base64!!"),
        Err(IconError::Unsupported)
    );
    let text = base64::engine::general_purpose::STANDARD.encode("plain text");
    assert_eq!(normalize_base64(&text), Err(IconError::Unsupported));
    assert_eq!(
        normalize_base64(&"A".repeat(MAX_INPUT_BYTES * 2)),
        Err(IconError::TooLarge)
    );
}

#[test]
fn files_roundtrip_and_refuse_symlinks() {
    let dir = temp_dir();
    assert_eq!(read(&dir).expect("read"), None);
    assert_eq!(modified(&dir), None);
    let png = normalize(&encode(&solid(64, 64, [1, 1, 1, 255]), ImageFormat::Png)).expect("ok");
    write(&dir, &png).expect("write");
    assert_eq!(read(&dir).expect("read"), Some(png.clone()));
    assert!(modified(&dir).is_some());
    assert!(remove(&dir).expect("remove"));
    assert!(!remove(&dir).expect("remove"));

    let outside = temp_dir().join("secret.txt");
    fs::write(&outside, "secret").expect("write");
    std::os::unix::fs::symlink(&outside, dir.join(FILE_NAME)).expect("link");
    assert!(matches!(read(&dir), Err(SafeFileError::Unsafe)));
    assert!(matches!(write(&dir, &png), Err(SafeFileError::Unsafe)));
    assert!(matches!(remove(&dir), Err(SafeFileError::Unsafe)));
    assert_eq!(modified(&dir), None);
    assert_eq!(fs::read_to_string(&outside).expect("read"), "secret");
}
