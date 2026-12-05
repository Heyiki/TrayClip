use std::io::Read;
use std::path::Path;
use crate::{app_state::AppState, db, models::{ClipContentType, ClipRecord}};
use tauri::Manager;

static QR_JOB: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
const MAX_BYTES: u64 = 32 * 1024 * 1024;

fn recognize_record(record: &ClipRecord, images_dir: &Path, requested: &str) -> Result<Vec<String>, String> {
    let belongs = match record.content_type {
        ClipContentType::Image => record.image_path.as_deref() == Some(requested),
        ClipContentType::FilePaths => record.file_paths.iter().any(|path| path == requested),
        _ => false,
    };
    if !belongs { return Err("qr_unavailable".into()); }
    if !Path::new(requested).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
        return Err("qr_format".into());
    }
    let path = std::fs::canonicalize(requested).map_err(|_| "qr_unavailable")?;
    if record.content_type == ClipContentType::Image {
        let root = std::fs::canonicalize(images_dir).map_err(|_| "qr_unavailable")?;
        if !path.starts_with(root) { return Err("qr_unavailable".into()); }
    }
    let file = std::fs::File::open(path).map_err(|_| "qr_unavailable")?;
    let metadata = file.metadata().map_err(|_| "qr_unavailable")?;
    if !metadata.is_file() { return Err("qr_unavailable".into()); }
    if metadata.len() > MAX_BYTES { return Err("qr_too_large".into()); }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|_| "qr_unavailable")?;
    if bytes.len() as u64 > MAX_BYTES { return Err("qr_too_large".into()); }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => "qr_too_large",
        _ => "qr_invalid_image",
    })?;
    // Transparent screenshots should have a white background, not turn into black modules.
    let rgba = image.into_rgba8();
    let gray = image::GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let pixel = rgba.get_pixel(x, y);
        let alpha = pixel[3] as u32;
        let luma = (299 * pixel[0] as u32 + 587 * pixel[1] as u32 + 114 * pixel[2] as u32) / 1000;
        image::Luma([((luma * alpha + 255 * (255 - alpha)) / 255) as u8])
    });
    drop(rgba);
    let mut decoder = quircs::Quirc::default();
    let mut results = Vec::new();
    let mut unsupported = false;
    let mut failed = false;
    for code in decoder.identify(gray.width() as usize, gray.height() as usize, gray.as_raw()) {
        let Some(data) = code.ok().and_then(|code| code.decode().ok()) else {
            failed = true;
            continue;
        };
        if data.data_type == Some(quircs::DataType::Kanji)
            || data.eci.is_some_and(|eci| eci != quircs::Eci::Utf8) {
            unsupported = true;
            continue;
        }
        match String::from_utf8(data.payload) {
            Ok(text) if !text.is_empty() => {
                if !results.contains(&text) { results.push(text); }
            }
            _ => unsupported = true,
        }
    }
    if results.is_empty() && unsupported { return Err("qr_encoding".into()); }
    if results.is_empty() && failed { return Err("qr_decode_failed".into()); }
    Ok(results)
}

#[tauri::command]
pub async fn recognize_qr_codes(app: tauri::AppHandle, clip_id: i64, image_path: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _job = QR_JOB.try_lock().ok_or("qr_busy")?;
        let state = app.state::<AppState>();
        let record = {
            let connection = state.pool.get().map_err(|_| "qr_unavailable")?;
            db::get_clip_by_id(&connection, clip_id).map_err(|_| "qr_unavailable")?
        };
        recognize_record(&record, &state.paths.images_dir, &image_path)
    }).await.map_err(|_| "qr_decode_failed".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClipContentType, ClipRecord};
    use image::{GrayImage, Luma};
    use qrcode::{Color, QrCode};
    use std::path::Path;

    fn code(payload: &[u8]) -> GrayImage {
        let qr = QrCode::new(payload).unwrap();
        let colors = qr.to_colors();
        let side = qr.width();
        GrayImage::from_fn(((side + 8) * 6) as u32, ((side + 8) * 6) as u32, |x, y| {
            let x = x as usize / 6;
            let y = y as usize / 6;
            let dark = x >= 4 && y >= 4 && x < side + 4 && y < side + 4
                && colors[(y - 4) * side + x - 4] == Color::Dark;
            Luma([if dark { 0 } else { 255 }])
        })
    }

    fn record(path: &Path) -> ClipRecord {
        serde_json::from_value(serde_json::json!({
            "id": 1, "content_type": "image", "plain_text": null, "rich_text": null,
            "summary": "", "image_path": path.to_str().unwrap(), "file_paths": [],
            "source_app": "", "is_pinned": false, "is_truncated": false, "group_id": null,
            "created_at": "", "updated_at": "", "last_used_at": null
        })).unwrap()
    }

    #[test]
    fn qr_reads_unicode_rotated_and_multiple_codes_from_recorded_png() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("codes.png");
        let first = code("你好 TrayClip".as_bytes());
        let second = image::imageops::rotate90(&code(b"https://example.com/path?x=1"));
        let mut image = GrayImage::from_pixel(first.width() + second.width() + 40,
            first.height().max(second.height()), Luma([255]));
        image::imageops::replace(&mut image, &first, 0, 0);
        image::imageops::replace(&mut image, &second, (first.width() + 40) as i64, 0);
        image.save(&path).unwrap();
        let mut results = recognize_record(&record(&path), root.path(), path.to_str().unwrap()).unwrap();
        results.sort();
        assert_eq!(results, ["https://example.com/path?x=1", "你好 TrayClip"]);
    }

    #[test]
    fn qr_empty_image_returns_no_results_and_duplicates_are_collapsed() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("blank.png");
        GrayImage::from_pixel(200, 200, Luma([255])).save(&path).unwrap();
        assert!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).unwrap().is_empty());
        let qr = code(b"same");
        let mut image = GrayImage::from_pixel(qr.width() * 2, qr.height(), Luma([255]));
        image::imageops::replace(&mut image, &qr, 0, 0);
        image::imageops::replace(&mut image, &qr, qr.width() as i64, 0);
        image.save(&path).unwrap();
        assert_eq!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).unwrap(), ["same"]);
    }

    #[test]
    fn qr_only_reads_the_requested_image_owned_by_the_record() {
        let root = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let path = external.path().join("external.PNG");
        code(b"recorded external image").save_with_format(&path, image::ImageFormat::Png).unwrap();
        let mut clip = record(&path);
        assert!(recognize_record(&clip, root.path(), path.to_str().unwrap()).is_err(),
            "managed image records cannot point outside images_dir");
        clip.content_type = ClipContentType::FilePaths;
        assert!(recognize_record(&clip, root.path(), path.to_str().unwrap()).is_err());
        clip.file_paths.push(path.to_str().unwrap().to_owned());
        assert_eq!(recognize_record(&clip, root.path(), path.to_str().unwrap()).unwrap(), ["recorded external image"]);
        assert!(recognize_record(&clip, root.path(), "unrecorded.png").is_err());
        clip.content_type = ClipContentType::PlainText;
        assert!(recognize_record(&clip, root.path(), path.to_str().unwrap()).is_err());
    }

    #[test]
    fn qr_rejects_corrupt_large_unsupported_and_non_text_images() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("test.png");
        std::fs::write(&path, b"not an image").unwrap();
        assert!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).is_err());
        GrayImage::new(4097, 1).save(&path).unwrap();
        assert!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).is_err());
        code(&[0xff, 0xfe, 0xfd]).save(&path).unwrap();
        assert!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).is_err());
        let large = std::fs::File::create(&path).unwrap();
        large.set_len(32 * 1024 * 1024 + 1).unwrap();
        assert!(recognize_record(&record(&path), root.path(), path.to_str().unwrap()).is_err());
        let jpg = root.path().join("test.jpg");
        code(b"not png extension").save_with_format(&jpg, image::ImageFormat::Png).unwrap();
        assert!(recognize_record(&record(&jpg), root.path(), jpg.to_str().unwrap()).is_err());
    }
}
