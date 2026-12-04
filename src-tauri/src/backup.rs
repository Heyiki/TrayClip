use std::io::Read as _;

use crate::{app_state::AppState, db};

fn add_dir_to_zip(
    zip: &mut zip::ZipWriter<std::fs::File>,
    dir: &std::path::Path,
    prefix: &str,
    options: zip::write::SimpleFileOptions,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        // A link would either duplicate the target inside the archive or send the walk in
        // circles. Restore writes plain files anyway, so links carry no value here.
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = format!("{}/{}", prefix, entry.file_name().to_string_lossy());
        if file_type.is_dir() {
            add_dir_to_zip(zip, &path, &name, options)?;
        } else {
            zip.start_file(&name, options)?;
            // Streamed: a single screenshot must not have to fit in memory to be backed up.
            let mut file = std::fs::File::open(&path)?;
            std::io::copy(&mut file, zip)?;
        }
    }
    Ok(())
}

pub(crate) fn create_backup(state: &AppState, save_path: String) -> Result<String, String> {
    let paths = &state.paths;

    // Held until the archive is closed: a retention pass or a manual delete would otherwise
    // remove an image file while it is being read.
    let _cleanup_guard = state.image_cleanup_lock.lock();

    // Snapshot first. The live database cannot simply be copied: rows committed since the
    // last checkpoint live in the `-wal` file, and the checkpoint that was supposed to flush
    // them can silently report "busy" and leave them behind.
    let snapshot = tempfile::Builder::new()
        .prefix("trayclip-backup-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let snapshot_db = snapshot.path().join("trayclip.db");
    {
        let conn = state.pool.get().map_err(|e| e.to_string())?;
        db::snapshot_database(&conn, &snapshot_db).map_err(|e| e.to_string())?;
    }

    // Refuse here rather than write an archive that restore would reject later.
    let db_bytes = std::fs::metadata(&snapshot_db).map_err(|e| e.to_string())?.len();
    let (images_bytes, files) = measure_dir(&paths.images_dir).map_err(|e| e.to_string())?;
    check_backup_limits(db_bytes, images_bytes, files)?;

    let file = std::fs::File::create(&save_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    // Add database
    zip.start_file("trayclip.db", options).map_err(|e| e.to_string())?;
    let mut db_file = std::fs::File::open(&snapshot_db).map_err(|e| e.to_string())?;
    std::io::copy(&mut db_file, &mut zip).map_err(|e| e.to_string())?;

    // Add images
    if paths.images_dir.exists() {
        add_dir_to_zip(&mut zip, &paths.images_dir, "images", options).map_err(|e| e.to_string())?;
    }

    zip.finish().map_err(|e| e.to_string())?;
    Ok(save_path)
}

/// Restore is the only path that writes attacker-controlled bytes to disk in bulk,
/// so the archive gets bounded instead of trusted.
const MAX_BACKUP_ENTRIES: usize = 20_000;
/// One image. The database is restored whole or not at all, so it gets its own budget.
const MAX_BACKUP_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
/// One `MAX_RETENTION_LIMIT` worth of 1 MiB text clips is an order of magnitude past a
/// single image, and the database cannot be split across entries the way images can.
const MAX_DATABASE_BYTES: u64 = 1024 * 1024 * 1024;
/// Deliberately generous: a screenshot-heavy history of 200 clips easily passes 1 GiB.
/// The streaming copy keeps peak memory independent of this number, so the limit only
/// bounds the temporary disk usage.
const MAX_BACKUP_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The database is the one entry that has to arrive complete, so it may use the database
/// budget; every other entry in an archive is an image.
fn entry_byte_limit(entry_name: &str) -> u64 {
    if entry_name == "trayclip.db" {
        MAX_DATABASE_BYTES
    } else {
        MAX_BACKUP_ENTRY_BYTES
    }
}

/// Returns how many bytes the current entry may consume. `declared_bytes` comes from
/// the archive itself, so it is only used for an early rejection — the hard limit is
/// enforced while copying.
fn restore_entry_budget(total_written: u64, declared_bytes: u64, entry_name: &str) -> Result<u64, String> {
    let budget = entry_byte_limit(entry_name).min(MAX_BACKUP_TOTAL_BYTES.saturating_sub(total_written));
    if declared_bytes > budget {
        return Err(format!(
            "backup entry {} exceeds the restore size limit: {} bytes declared, {} allowed",
            entry_name, declared_bytes, budget
        ));
    }
    Ok(budget)
}

/// Backup is the mirror of restore, so it applies the same limits before the first byte is
/// written instead of producing an archive that restore would refuse to read.
fn check_backup_limits(db_bytes: u64, images_bytes: u64, files: usize) -> Result<(), String> {
    if db_bytes > MAX_DATABASE_BYTES {
        return Err(format!(
            "history database is too large to back up: {} bytes, {} allowed",
            db_bytes, MAX_DATABASE_BYTES
        ));
    }
    // Entries are the database plus one per file; empty directories are not stored.
    if files + 1 > MAX_BACKUP_ENTRIES {
        return Err(format!(
            "history contains too many files to back up: {}, at most {} are supported",
            files,
            MAX_BACKUP_ENTRIES - 1
        ));
    }
    let total = db_bytes.saturating_add(images_bytes);
    if total > MAX_BACKUP_TOTAL_BYTES {
        return Err(format!(
            "backup would exceed the restore size limit: {} bytes, {} allowed",
            total, MAX_BACKUP_TOTAL_BYTES
        ));
    }
    Ok(())
}

/// Total size and file count of a tree, skipping links exactly like `add_dir_to_zip` so the
/// estimate matches what actually gets written. Metadata only: the cost is proportional to
/// the number of files, not to their size.
fn measure_dir(dir: &std::path::Path) -> std::io::Result<(u64, usize)> {
    let mut bytes = 0u64;
    let mut files = 0usize;
    if !dir.exists() {
        return Ok((0, 0));
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let (nested_bytes, nested_files) = measure_dir(&entry.path())?;
            bytes += nested_bytes;
            files += nested_files;
        } else {
            bytes += entry.metadata()?.len();
            files += 1;
        }
    }
    Ok((bytes, files))
}

pub(crate) fn stage_restore(zip_path: String, root_dir: &std::path::Path, marker_dir: &std::path::Path) -> Result<(), String> {
    // Randomly named staging directory under the system temp dir: the path cannot be
    // predicted (and therefore pre-created as a junction/symlink) by another process.
    let staging = tempfile::Builder::new()
        .prefix("trayclip-restore-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let staging_dir = staging.path().to_path_buf();

    // Extract zip to staging
    let file = std::fs::File::open(&zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    if archive.len() > MAX_BACKUP_ENTRIES {
        return Err(format!(
            "backup contains {} entries, at most {} are supported",
            archive.len(),
            MAX_BACKUP_ENTRIES
        ));
    }

    let mut total_bytes: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let entry_name = entry.name().to_string();
        let out_path = safe_zip_entry_path(&staging_dir, &entry_name)?;

        if entry_name.ends_with('/') {
            std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let budget = restore_entry_budget(total_bytes, entry.size(), &entry_name)?;
        let mut out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
        // Stream with a hard cap so the real decompressed size stays bounded even when
        // the archive declares a smaller size than it actually expands to.
        let written = match std::io::copy(&mut entry.by_ref().take(budget + 1), &mut out) {
            Ok(written) => written,
            Err(e) => {
                drop(out);
                let _ = std::fs::remove_file(&out_path);
                return Err(e.to_string());
            }
        };
        drop(out);
        if written > budget {
            let _ = std::fs::remove_file(&out_path);
            return Err(format!(
                "backup entry {} exceeds the restore size limit ({} bytes)",
                entry_name, budget
            ));
        }
        total_bytes += written;
    }

    if !staging_dir.join("trayclip.db").is_file() {
        return Err("backup is missing trayclip.db".into());
    }

    // Write the restore marker. Only the first line (the staging path) is consumed now —
    // the destination is recomputed on startup — but the second line is kept so that an
    // older build can still interpret a marker written by this one.
    std::fs::create_dir_all(marker_dir).map_err(|e| e.to_string())?;
    let marker_path = marker_dir.join(".restore-pending");
    // The caller derives the data directory from the database path.
    let marker_content = format!("{}\n{}", staging_dir.display(), root_dir.display());
    std::fs::write(&marker_path, marker_content).map_err(|e| e.to_string())?;

    // The staging directory has to outlive this process: apply_pending_restore
    // consumes it on the next launch and removes it afterwards.
    let _kept_staging = staging.keep();

    Ok(())
}

fn safe_zip_entry_path(root: &std::path::Path, entry_name: &str) -> Result<std::path::PathBuf, String> {
    let entry_path = std::path::Path::new(entry_name);
    if entry_name.is_empty() {
        return Err("backup contains an empty entry path".to_string());
    }

    for component in entry_path.components() {
        match component {
            std::path::Component::Prefix(_)
            | std::path::Component::RootDir
            | std::path::Component::ParentDir => {
                return Err(format!("backup contains an unsafe entry path: {}", entry_name));
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }

    Ok(root.join(entry_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::path::Path;

    #[test]
    fn restore_stages_files_and_writes_marker_without_touching_live_data() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("backup.zip");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        archive.start_file("trayclip.db", zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(b"snapshot").unwrap();
        archive.start_file("images/test.png", zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(b"image").unwrap();
        archive.finish().unwrap();
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        std::fs::write(live.join("trayclip.db"), b"unchanged").unwrap();
        let markers = dir.path().join("markers");
        stage_restore(archive_path.to_string_lossy().into_owned(), &live, &markers).unwrap();
        let marker = std::fs::read_to_string(markers.join(".restore-pending")).unwrap();
        let staging = std::path::PathBuf::from(marker.lines().next().unwrap());
        assert!(staging.starts_with(std::env::temp_dir()));
        assert!(staging.file_name().unwrap().to_string_lossy().starts_with("trayclip-restore-"));
        assert_eq!(std::fs::read(staging.join("trayclip.db")).unwrap(), b"snapshot");
        assert_eq!(std::fs::read(staging.join("images/test.png")).unwrap(), b"image");
        assert_eq!(marker.lines().nth(1).unwrap(), live.to_string_lossy());
        assert_eq!(std::fs::read(live.join("trayclip.db")).unwrap(), b"unchanged");
        std::fs::remove_dir_all(staging).unwrap();
    }

    #[test]
    fn rejected_restore_does_not_write_a_pending_marker() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("backup.zip");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        archive.start_file("../outside.txt", zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(b"unsafe").unwrap();
        archive.finish().unwrap();
        let markers = dir.path().join("markers");
        assert!(stage_restore(archive_path.to_string_lossy().into_owned(), dir.path(), &markers).is_err());
        assert!(!markers.join(".restore-pending").exists());
    }

    #[test]
    fn restore_accepts_stored_and_deflated_backups() {
        for method in [zip::CompressionMethod::Stored, zip::CompressionMethod::Deflated] {
            let dir = tempfile::tempdir().unwrap();
            let archive_path = dir.path().join("backup.zip");
            let mut archive = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
            archive.start_file("trayclip.db",
                zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
            archive.write_all(b"snapshot").unwrap();
            archive.finish().unwrap();
            let markers = dir.path().join("markers");
            stage_restore(archive_path.to_string_lossy().into_owned(), dir.path(), &markers).unwrap();
            let marker = std::fs::read_to_string(markers.join(".restore-pending")).unwrap();
            let staging = std::path::PathBuf::from(marker.lines().next().unwrap());
            assert_eq!(std::fs::read(staging.join("trayclip.db")).unwrap(), b"snapshot");
            std::fs::remove_dir_all(staging).unwrap();
        }
    }

    #[test]
    fn restore_rejects_empty_archives_without_scheduling_restore() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("empty.zip");
        zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap()).finish().unwrap();
        let markers = dir.path().join("markers");
        assert!(stage_restore(archive_path.to_string_lossy().into_owned(), dir.path(), &markers).is_err());
        assert!(!markers.join(".restore-pending").exists());
    }

    #[test]
    fn restore_rejects_unknown_compression_without_touching_live_data() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("unsupported.zip");
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive.start_file("trayclip.db",
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        archive.write_all(b"snapshot").unwrap();
        let mut bytes = archive.finish().unwrap().into_inner();
        // Change the method in both ZIP headers; 255 is deliberately unsupported.
        for (signature, offset) in [(b"PK\x03\x04", 8), (b"PK\x01\x02", 10)] {
            let index = bytes.windows(4).position(|part| part == signature).unwrap();
            bytes[index + offset..index + offset + 2].copy_from_slice(&255u16.to_le_bytes());
        }
        std::fs::write(&archive_path, bytes).unwrap();
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        std::fs::write(live.join("trayclip.db"), b"unchanged").unwrap();
        let markers = dir.path().join("markers");
        assert!(stage_restore(archive_path.to_string_lossy().into_owned(), &live, &markers).is_err());
        assert!(!markers.join(".restore-pending").exists());
        assert_eq!(std::fs::read(live.join("trayclip.db")).unwrap(), b"unchanged");
    }

    #[test]
    fn safe_zip_entry_path_accepts_paths_inside_staging_root() {
        let root = Path::new("staging");
        assert_eq!(safe_zip_entry_path(root, "images/icon.png").unwrap(), root.join("images/icon.png"));
    }

    #[test]
    fn safe_zip_entry_path_rejects_traversal_and_absolute_paths() {
        let root = Path::new("staging");
        assert!(safe_zip_entry_path(root, "../outside.txt").is_err());
        assert!(safe_zip_entry_path(root, "images/../../outside.txt").is_err());
        assert!(safe_zip_entry_path(root, "/absolute.txt").is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn safe_zip_entry_path_rejects_windows_absolute_paths() {
        let root = Path::new("staging");
        assert!(safe_zip_entry_path(root, "C:\\outside.txt").is_err());
        assert!(safe_zip_entry_path(root, r"\\server\share\outside.txt").is_err());
    }

    #[test]
    fn restore_entry_budget_caps_single_entry_and_total() {
        const IMAGE: &str = "images/a.png";
        const DB: &str = "trayclip.db";

        // Fresh restore: the per-entry limit is the binding constraint.
        assert_eq!(restore_entry_budget(0, 1024, IMAGE).unwrap(), MAX_BACKUP_ENTRY_BYTES);
        assert!(restore_entry_budget(0, MAX_BACKUP_ENTRY_BYTES + 1, IMAGE).is_err());

        // The database is allowed more than an image, which is what lets a fat history
        // round-trip through backup and restore.
        assert_eq!(restore_entry_budget(0, MAX_DATABASE_BYTES, DB).unwrap(), MAX_DATABASE_BYTES);
        assert!(restore_entry_budget(0, MAX_DATABASE_BYTES + 1, DB).is_err());

        // The total budget wins once it has less room left than one entry.
        let nearly_full = MAX_BACKUP_TOTAL_BYTES - 10;
        assert_eq!(restore_entry_budget(nearly_full, 10, IMAGE).unwrap(), 10);
        assert!(restore_entry_budget(nearly_full, 11, IMAGE).is_err());

        // Nothing left at all: only a zero-byte entry still fits.
        assert_eq!(restore_entry_budget(MAX_BACKUP_TOTAL_BYTES, 0, IMAGE).unwrap(), 0);
        assert!(restore_entry_budget(MAX_BACKUP_TOTAL_BYTES, 1, IMAGE).is_err());
    }

    #[test]
    fn check_backup_limits_accepts_exactly_what_restore_accepts() {
        assert!(check_backup_limits(MAX_DATABASE_BYTES, 0, 0).is_ok());
        assert!(check_backup_limits(0, MAX_BACKUP_TOTAL_BYTES, 0).is_ok());
        assert!(check_backup_limits(0, 0, MAX_BACKUP_ENTRIES - 1).is_ok());

        assert!(check_backup_limits(MAX_DATABASE_BYTES + 1, 0, 0).is_err());
        assert!(check_backup_limits(0, MAX_BACKUP_TOTAL_BYTES + 1, 0).is_err());
        assert!(check_backup_limits(0, 0, MAX_BACKUP_ENTRIES).is_err());
    }
}
