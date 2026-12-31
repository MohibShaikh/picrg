//! Step 1: find the images.

use crate::{Args, sheet};
use anyhow::Result;
use ignore::{DirEntry, WalkBuilder, overrides::OverrideBuilder};
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"];

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Image {
    /// As the user would write it, for printing.
    pub path: PathBuf,
    /// The same file whatever folder picrg runs in, for the cache.
    pub full: PathBuf,
}

/// Lists the images to search, skipping hidden and .gitignored files like rg does.
/// A file named directly is always included, whatever its extension.
/// The second list holds anything that could not be read.
pub fn find_images(args: &Args) -> Result<(Vec<Image>, Vec<String>)> {
    let mut globs = OverrideBuilder::new(std::env::current_dir()?);
    for glob in &args.glob {
        globs.add(glob)?;
    }
    let globs = globs.build()?;
    let mut images = Vec::new();
    let mut errors = Vec::new();
    for root in &args.paths {
        if !root.exists() {
            errors.push(format!("{} doesn't exist", root.display()));
            continue;
        }
        // Working this out once per folder is far cheaper than once per image.
        let full_root = root.canonicalize();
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
                Ok(e) if is_image(&e) => {
                    let inside = e.path().strip_prefix(root).ok();
                    let full = match (&full_root, inside) {
                        (Ok(root), Some(inside)) if e.depth() > 0 && !e.path_is_symlink() => {
                            Ok(root.join(inside))
                        }
                        _ => e.path().canonicalize(),
                    };
                    match full {
                        Ok(full) => images.push(Image {
                            path: e.into_path(),
                            full,
                        }),
                        Err(error) => errors.push(format!("{}: {error}", e.path().display())),
                    }
                }
                Ok(_) => {}
                Err(e) => errors.push(e.to_string()),
            }
        }
    }
    images.sort();
    images.dedup();
    // Pages made by the last run of this search are not among the images.
    if let Some(file) = args.picture() {
        let made: Vec<PathBuf> = sheet::pages(file)
            .filter_map(|page| page.canonicalize().ok())
            .collect();
        images.retain(|image| !made.contains(&image.full));
    }
    if let Some(count) = args.newest {
        let modified = |image: &Image| image.full.metadata().and_then(|m| m.modified()).ok();
        images.sort_by_cached_key(|image| std::cmp::Reverse(modified(image)));
        images.truncate(count);
    }
    Ok((images, errors))
}

fn is_image(entry: &DirEntry) -> bool {
    let named_directly = entry.depth() == 0;
    let is_file = match entry.file_type() {
        // Asking about a link means following it, so only do it for links.
        Some(kind) if !kind.is_symlink() => kind.is_file(),
        _ => entry.path().is_file(),
    };
    is_file && (named_directly || has_image_extension(entry.path()))
}

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}
