//! Remembers the text of every image already read, so OCR runs once per image.
//!
//! This is the only part of picrg that keeps anything between runs. Text is saved by
//! what the file contains, and paths point to it, so renamed, moved and copied images
//! are not read again.
//!
//! Many threads or programs may read at once, each with its own `Cache`. Writers take turns.

use crate::ocr::{Line, Page};
use anyhow::{Context, Result};
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Identifies one version of a file. If it is edited, its size or modified time
/// changes, the lookup misses, and the image is looked at again.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key {
    path: Vec<u8>,
    size: i64,
    pub modified: i64,
}

impl Key {
    /// `path` must be the full path, so the same file always gets the same key.
    pub fn new(path: &Path, meta: &Metadata) -> Result<Key> {
        let modified = meta.modified()?.duration_since(UNIX_EPOCH)?;
        Ok(Key {
            path: path.as_os_str().as_encoded_bytes().to_vec(),
            size: meta.len() as i64,
            modified: modified.as_nanos() as i64,
        })
    }
}

/// A fingerprint of a file's contents.
pub type Contents = [u8; 32];

pub fn contents_of(bytes: &[u8]) -> Contents {
    blake3::hash(bytes).into()
}

/// A page as it is stored. Most pages don't match a search, so positions stay packed
/// until `unpack` is called.
pub struct Saved {
    text: String,
    boxes: Vec<u8>,
    pub unclear: usize,
}

impl Saved {
    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.text.lines()
    }

    pub fn unpack(&self) -> Page {
        let lines = self.lines().zip(self.boxes.chunks_exact(16));
        Page {
            lines: lines
                .map(|(text, numbers)| {
                    let number = |i: usize| {
                        let bytes = numbers[i * 4..][..4].try_into();
                        u32::from_le_bytes(bytes.expect("four bytes"))
                    };
                    Line {
                        text: text.to_string(),
                        x: number(0),
                        y: number(1),
                        width: number(2),
                        height: number(3),
                    }
                })
                .collect(),
            unclear: self.unclear,
        }
    }
}

pub struct Cache(Connection);

/// How long to wait for another picrg that is writing.
const PATIENCE: Duration = Duration::from_secs(5);
/// Queue for the right to write before starting. Asking halfway through fails at once
/// if another picrg got there first.
const WRITE: TransactionBehavior = TransactionBehavior::Immediate;

/// WAL makes the one-write-per-image pattern cheap, and lets searches run during it.
/// It is a lasting property of the file, so this only does something the first time.
/// SQLite doesn't wait its turn for this one change, so when several start together on
/// a new file, wait here.
fn use_wal(db: &Connection) -> Result<()> {
    let started = Instant::now();
    loop {
        match db.pragma_update(None, "journal_mode", "WAL") {
            Err(e)
                if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && started.elapsed() < PATIENCE =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return Ok(result?),
        }
    }
}

impl Cache {
    pub fn open(dir: &Path) -> Result<Cache> {
        // Rename this file when the OCR engine or the tables change, so old results are
        // not reused.
        let file = dir.join("text-sumoocr-4.db");
        let db = Connection::open(&file).with_context(|| format!("opening {}", file.display()))?;
        Cache::init(db)
    }

    fn init(db: Connection) -> Result<Cache> {
        // Another picrg may be writing: wait for it instead of failing.
        db.busy_timeout(PATIENCE)?;
        use_wal(&db)?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // Read the file through memory instead of one system call per 4 KB.
        db.pragma_update(None, "mmap_size", 1i64 << 32)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pages (
                id INTEGER PRIMARY KEY, contents BLOB UNIQUE, text TEXT, boxes BLOB,
                unclear INTEGER
             );
             CREATE TABLE IF NOT EXISTS files (
                path BLOB PRIMARY KEY, size INTEGER, modified INTEGER, page INTEGER
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS files_page ON files (page)",
        )?;
        Ok(Cache(db))
    }

    /// Holds one view of the saved text for the rest of this `Cache`'s life. Looking up
    /// many images is much cheaper that way than locking the file for each one.
    pub fn hold(self) -> Result<Cache> {
        self.0.execute_batch("BEGIN")?;
        Ok(self)
    }

    pub fn is_empty(&self) -> Result<bool> {
        let any = "SELECT NOT EXISTS (SELECT 1 FROM pages)";
        Ok(self.0.query_row(any, [], |row| row.get(0))?)
    }

    pub fn get(&self, key: &Key) -> Result<Option<Saved>> {
        let mut query = self.0.prepare_cached(
            "SELECT text, boxes, unclear FROM files JOIN pages ON pages.id = files.page
             WHERE path = ?1 AND size = ?2 AND modified = ?3",
        )?;
        let saved = query.query_row(params![key.path, key.size, key.modified], unpack_row);
        Ok(saved.optional()?)
    }

    /// The text of an image with exactly these contents, wherever it was when it was read.
    pub fn get_contents(&self, contents: &Contents) -> Result<Option<Saved>> {
        let mut query = self
            .0
            .prepare_cached("SELECT text, boxes, unclear FROM pages WHERE contents = ?1")?;
        Ok(query.query_row([contents], unpack_row).optional()?)
    }

    /// Saves what a file says.
    pub fn put(&mut self, key: &Key, contents: &Contents, page: &Page) -> Result<()> {
        let text: Vec<&str> = page.lines.iter().map(|line| line.text.as_str()).collect();
        let boxes: Vec<u8> = page
            .lines
            .iter()
            .flat_map(|line| [line.x, line.y, line.width, line.height])
            .flat_map(u32::to_le_bytes)
            .collect();
        let both = self.0.transaction_with_behavior(WRITE)?;
        both.prepare_cached(
            "INSERT OR IGNORE INTO pages (contents, text, boxes, unclear) VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(params![
            contents,
            text.join("\n"),
            boxes,
            page.unclear as i64
        ])?;
        both.prepare_cached(
            "INSERT OR REPLACE INTO files
             SELECT ?1, ?2, ?3, id FROM pages WHERE contents = ?4",
        )?
        .execute(params![key.path, key.size, key.modified, contents])?;
        both.commit()?;
        Ok(())
    }

    /// Forgets images that were deleted from inside `folder`, and text no image has now.
    pub fn forget_deleted(&mut self, folder: &Path) -> Result<()> {
        // A missing folder may be a drive that isn't plugged in. Keep its text.
        if !folder.is_dir() {
            return Ok(());
        }
        let both = self.0.transaction_with_behavior(WRITE)?;
        {
            let inside = folder.join("");
            let start = inside.as_os_str().as_encoded_bytes();
            let mut paths = both.prepare("SELECT path FROM files WHERE path >= ?1")?;
            let paths = paths.query_map([start], |row| row.get::<_, Vec<u8>>(0))?;
            let mut forget = both.prepare("DELETE FROM files WHERE path = ?1")?;
            let mut gone = Vec::new();
            for path in paths {
                let path = path?;
                if !path.starts_with(start) {
                    break;
                }
                if !exists(&path) {
                    gone.push(path);
                }
            }
            for path in gone {
                forget.execute([path])?;
            }
            both.execute(
                "DELETE FROM pages WHERE id NOT IN (SELECT page FROM files)",
                [],
            )?;
        }
        both.commit()?;
        Ok(())
    }
}

fn exists(path: &[u8]) -> bool {
    // SAFETY: these bytes came from `as_encoded_bytes` in `Key::new`, on this computer.
    let path = unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(path) };
    // When unsure, for example without permission to look, keep it.
    Path::new(path).try_exists().unwrap_or(true)
}

fn unpack_row(row: &rusqlite::Row) -> rusqlite::Result<Saved> {
    Ok(Saved {
        text: row.get(0)?,
        boxes: row.get(1)?,
        unclear: row.get::<_, i64>(2)? as usize,
    })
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

    fn key(path: &Path, modified: i64) -> Key {
        Key {
            path: path.as_os_str().as_encoded_bytes().to_vec(),
            size: 10,
            modified,
        }
    }

    fn page(text: &str) -> Page {
        Page {
            lines: vec![Line {
                text: text.to_string(),
                x: 1,
                y: 2,
                width: 300,
                height: 70_000,
            }],
            unclear: 3,
        }
    }

    fn cache() -> Cache {
        Cache::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    #[test]
    fn edited_file_is_not_served_from_cache() {
        let mut cache = cache();
        assert!(cache.is_empty().unwrap());
        let (old, edited) = (key(Path::new("a.png"), 1), key(Path::new("a.png"), 2));
        cache.put(&old, &contents_of(b"old"), &page("old")).unwrap();
        assert!(!cache.is_empty().unwrap());
        let saved = cache.get(&old).unwrap().unwrap().unpack();
        assert_eq!(saved.lines, page("old").lines);
        assert_eq!(saved.unclear, 3);
        assert!(cache.get(&edited).unwrap().is_none());

        cache
            .put(&edited, &contents_of(b"new"), &page("new"))
            .unwrap();
        assert_eq!(
            cache.get(&edited).unwrap().unwrap().unpack().lines[0].text,
            "new"
        );
        assert!(cache.get(&old).unwrap().is_none());
    }

    #[test]
    fn many_can_start_and_write_at_once() {
        // A new file each round, because creating it is the hard part.
        for round in 0..20 {
            let name = format!("picrg-many-{}-{round}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let go = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                for i in 0..8u8 {
                    let (folder, go) = (&folder, &go);
                    scope.spawn(move || {
                        go.wait();
                        let mut cache = Cache::open(folder).unwrap();
                        let path = format!("/elsewhere/{i}.png");
                        let key = key(Path::new(&path), 1);
                        cache.put(&key, &contents_of(&[i]), &page("text")).unwrap();
                        cache.forget_deleted(folder).unwrap();
                        assert!(cache.get(&key).unwrap().is_some());
                    });
                }
            });
            std::fs::remove_dir_all(&folder).unwrap();
        }
    }

    #[test]
    fn deleted_images_are_forgotten_but_copies_are_kept() {
        let folder = std::env::temp_dir().join(format!("picrg-forget-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (kept, gone) = (folder.join("kept.png"), folder.join("gone.png"));
        std::fs::write(&kept, "").unwrap();
        let mut cache = cache();
        let (shared, only) = (contents_of(b"shared"), contents_of(b"only"));
        cache.put(&key(&kept, 1), &shared, &page("shared")).unwrap();
        cache.put(&key(&gone, 1), &shared, &page("shared")).unwrap();
        let elsewhere = key(Path::new("/not/plugged/in.png"), 1);
        cache.put(&elsewhere, &only, &page("only")).unwrap();

        cache.forget_deleted(&folder).unwrap();
        cache.forget_deleted(Path::new("/not/plugged")).unwrap();
        assert!(cache.get(&key(&gone, 1)).unwrap().is_none());
        assert!(cache.get(&key(&kept, 1)).unwrap().is_some());
        assert!(cache.get(&elsewhere).unwrap().is_some());

        std::fs::remove_file(&kept).unwrap();
        cache.forget_deleted(&folder).unwrap();
        assert!(cache.get_contents(&shared).unwrap().is_none());
        assert!(cache.get_contents(&only).unwrap().is_some());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
