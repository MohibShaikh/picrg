//! Runs the real program on real images.

use std::path::Path;
use std::process::{Command, Output};

fn picrg(cache: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_picrg"))
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests"))
        .env("XDG_CACHE_HOME", cache)
        .output()
        .unwrap()
}

#[test]
fn finds_text_in_images_and_remembers_it() {
    let cache = std::env::temp_dir().join(format!("picrg-test-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    // The second round is answered from saved text and must give the same result.
    for round in ["read", "saved"] {
        let found = picrg(&cache, &["failed to initialize", "images"]);
        let text = String::from_utf8(found.stdout).unwrap();
        let everything = picrg(&cache, &["", "images"]);
        assert_eq!(
            found.status.code(),
            Some(0),
            "{round}, but read: {everything:?}"
        );
        assert_eq!(text.lines().count(), 1, "{round}: {text}");
        assert!(
            text.contains("terminal.png:error: failed to initialize function"),
            "{text}"
        );
    }
    let missing = picrg(&cache, &["no such words", "images"]);
    assert_eq!(missing.status.code(), Some(1));
    let bad_path = picrg(&cache, &["x", "no-such-folder"]);
    assert_eq!(bad_path.status.code(), Some(2));
    std::fs::remove_dir_all(&cache).unwrap();
}
