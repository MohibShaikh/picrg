//! Remembers the text of every image already read, so OCR runs once per image.

use crate::ocr::Page;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Identifies one version of a file. If it is edited, its size or modified time
/// changes, the lookup misses, and the image is read again.
#[derive(Clone)]
pub struct Key {
    path: Vec<u8>,
    size: i64,
    modified: i64,
}

impl Key {
    pub fn of(path: &Path) -> Result<Key> {
        let full = path.canonicalize()?;
        let meta = full.metadata()?;
        let modified = meta.modified()?.duration_since(UNIX_EPOCH)?;
        Ok(Key {
            path: full.as_os_str().as_encoded_bytes().to_vec(),
            size: meta.len() as i64,
            modified: modified.as_nanos() as i64,
        })
    }
}

pub struct Cache(Connection);

impl Cache {
    pub fn open(dir: &Path) -> Result<Cache> {
        // Rename this file when the OCR engine or `Page` changes, so old results are not reused.
        let file = dir.join("text-sumoocr-3.db");
        let db = Connection::open(&file).with_context(|| format!("opening {}", file.display()))?;
        Cache::init(db)
    }

    fn init(db: Connection) -> Result<Cache> {
        // Another picrg may be writing: wait for it instead of failing.
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        // WAL makes the one-write-per-image pattern cheap.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS images (
                path BLOB PRIMARY KEY, size INTEGER, modified INTEGER, page TEXT
             ) WITHOUT ROWID",
        )?;
        Ok(Cache(db))
    }

    pub fn is_empty(&self) -> Result<bool> {
        let any = "SELECT NOT EXISTS (SELECT 1 FROM images)";
        Ok(self.0.query_row(any, [], |row| row.get(0))?)
    }

    pub fn get(&self, key: &Key) -> Result<Option<Page>> {
        let mut query = self.0.prepare_cached(
            "SELECT page FROM images WHERE path = ?1 AND size = ?2 AND modified = ?3",
        )?;
        let saved: Option<String> = query
            .query_row(params![key.path, key.size, key.modified], |row| row.get(0))
            .optional()?;
        Ok(saved.map(|page| serde_json::from_str(&page)).transpose()?)
    }

    pub fn put(&self, key: &Key, page: &Page) -> Result<()> {
        let page = serde_json::to_string(page)?;
        self.0
            .prepare_cached("INSERT OR REPLACE INTO images VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![key.path, key.size, key.modified, page])?;
        Ok(())
    }
}

/// Where the saved text lives, normally ~/.cache/picrg.
pub fn dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|h| h.join(".cache")))
        .context("no home directory; set XDG_CACHE_HOME")?;
    let dir = base.join("picrg");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_file_is_not_served_from_cache() {
        let cache = Cache::init(Connection::open_in_memory().unwrap()).unwrap();
        let old = Key {
            path: b"a.png".to_vec(),
            size: 10,
            modified: 1,
        };
        let edited = Key {
            modified: 2,
            ..old.clone()
        };
        let page = |unclear| Page {
            lines: Vec::new(),
            unclear,
        };
        let saved = |key| cache.get(key).unwrap().map(|page| page.unclear);
        assert!(cache.is_empty().unwrap());

        cache.put(&old, &page(1)).unwrap();
        assert!(!cache.is_empty().unwrap());
        assert_eq!(saved(&old), Some(1));
        assert_eq!(saved(&edited), None);

        cache.put(&edited, &page(2)).unwrap();
        assert_eq!(saved(&edited), Some(2));
        assert_eq!(saved(&old), None);
    }
}
