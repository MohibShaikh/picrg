//! Step 1: find the images.

use ignore::WalkBuilder;
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];

/// Lists images under `roots`, skipping hidden and .gitignored files like rg does.
/// A file named directly is always included, whatever its extension.
/// The second list holds anything that could not be read.
pub fn find_images(roots: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    let mut images = Vec::new();
    let mut errors = Vec::new();
    for root in roots {
        for entry in WalkBuilder::new(root).build() {
            match entry {
                Ok(e) => {
                    let named_directly = e.depth() == 0;
                    if e.path().is_file() && (named_directly || has_image_extension(e.path())) {
                        images.push(e.into_path());
                    }
                }
                Err(e) => errors.push(e.to_string()),
            }
        }
    }
    images.sort();
    images.dedup();
    (images, errors)
}

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}
