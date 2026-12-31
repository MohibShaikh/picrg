//! Step 1: find the images.

use crate::Args;
use anyhow::Result;
use ignore::{WalkBuilder, overrides::OverrideBuilder};
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];

/// Lists the images to search, skipping hidden and .gitignored files like rg does.
/// A file named directly is always included, whatever its extension.
/// The second list holds anything that could not be read.
pub fn find_images(args: &Args) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let mut globs = OverrideBuilder::new(std::env::current_dir()?);
    for glob in &args.glob {
        globs.add(glob)?;
    }
    let globs = globs.build()?;
    let mut images = Vec::new();
    let mut errors = Vec::new();
    for root in &args.paths {
        let walk = WalkBuilder::new(root)
            .hidden(!args.hidden)
            .ignore(!args.no_ignore)
            .git_ignore(!args.no_ignore)
            .git_global(!args.no_ignore)
            .git_exclude(!args.no_ignore)
            .parents(!args.no_ignore)
            .overrides(globs.clone())
            .build();
        for entry in walk {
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
    Ok((images, errors))
}

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}
