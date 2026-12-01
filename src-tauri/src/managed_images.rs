use crate::app_state::AppState;

/// Whether an already canonicalized path sits inside an already canonicalized `root`.
///
/// The root is resolved by the caller rather than here because a batch cleanup would
/// otherwise re-open the same directory once per file. Pass the result of
/// [`canonicalize`](std::fs::canonicalize) for the images directory, nothing else.
///
/// `direct_child` narrows it to an immediate file of `root`: managed images are stored flat
/// under `images/`, so anything deeper is not ours to delete. Preview uses plain containment,
/// because a recorded file path may point into a subfolder the user copied from. Both rules
/// live here so "inside the images directory" has exactly one meaning per call site.
pub(crate) fn is_within_canonical_root(root: &std::path::Path, canonical: &std::path::Path, direct_child: bool) -> bool {
    if direct_child {
        return canonical.parent() == Some(root);
    }
    canonical.starts_with(root)
}

/// Resolves the managed images directory, reporting `None` when it is unavailable. Cleanup
/// must refuse to delete in that case: without a resolved root there is no way to tell our
/// own files apart from an arbitrary path, which is the whole point of the whitelist.
pub(crate) fn canonical_images_root(images_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    images_dir.canonicalize().ok()
}

/// Deletes a file only when it is a direct child of the managed images directory.
/// A restored backup can carry arbitrary `image_path` values, so paths read back
/// from the database are never trusted for deletion.
fn remove_managed_image(images_root: &std::path::Path, file_path: &str) -> bool {
    let path = std::path::Path::new(file_path);
    let Ok(canonical) = path.canonicalize() else {
        // File is already gone — nothing to delete.
        return true;
    };
    if !is_within_canonical_root(images_root, &canonical, true) {
        eprintln!("[cleanup] refused to delete file outside images dir: {}", path.display());
        return false;
    }
    match std::fs::remove_file(&canonical) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[cleanup] failed to delete {}: {}", canonical.display(), e);
            false
        }
    }
}

/// Deletes a batch of managed images. Backup holds the same lock for its whole run, so a
/// retention pass cannot pull a file out from under an archive that is being written.
pub(crate) fn remove_managed_images(state: &AppState, image_paths: Vec<String>) {
    let _guard = state.image_cleanup_lock.lock();
    if image_paths.is_empty() {
        return;
    }
    // Resolved once for the whole batch; an unavailable directory refuses every file in it.
    let Some(images_root) = canonical_images_root(&state.paths.images_dir) else {
        eprintln!("[cleanup] images dir unavailable: {}", state.paths.images_dir.display());
        return;
    };
    for file_path in image_paths {
        remove_managed_image(&images_root, &file_path);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn managed_image_cleanup_removes_only_direct_managed_files() {
        let dir = tempfile::tempdir().unwrap();
        let images = dir.path().join("images");
        std::fs::create_dir_all(images.join("nested")).unwrap();
        let managed = images.join("managed.png");
        let nested = images.join("nested/keep.png");
        let external = dir.path().join("external.png");
        for path in [&managed, &nested, &external] {
            std::fs::write(path, b"image").unwrap();
        }
        let root = super::canonical_images_root(&images).unwrap();
        assert!(!super::remove_managed_image(&root, external.to_str().unwrap()));
        assert!(!super::remove_managed_image(&root, nested.to_str().unwrap()));
        assert!(super::remove_managed_image(&root, managed.to_str().unwrap()));
        assert!(external.exists());
        assert!(nested.exists());
        assert!(!managed.exists());
        assert!(super::remove_managed_image(&root, managed.to_str().unwrap()));
    }

    #[test]
    fn managed_image_preview_containment_allows_nested_but_not_external_paths() {
        let dir = tempfile::tempdir().unwrap();
        let images = dir.path().join("images");
        std::fs::create_dir_all(images.join("nested")).unwrap();
        let nested = images.join("nested/keep.png");
        let external = dir.path().join("external.png");
        std::fs::write(&nested, b"image").unwrap();
        std::fs::write(&external, b"image").unwrap();
        let root = super::canonical_images_root(&images).unwrap();
        assert!(super::is_within_canonical_root(&root, &nested.canonicalize().unwrap(), false));
        assert!(!super::is_within_canonical_root(&root, &external.canonicalize().unwrap(), false));
        assert!(super::canonical_images_root(&dir.path().join("missing")).is_none());
    }

}
