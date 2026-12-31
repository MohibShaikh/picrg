//! Runs the real program on real images.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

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

#[test]
fn accepts_the_flags_people_know_from_rg() {
    let cache = std::env::temp_dir().join(format!("picrg-flags-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    let run = |args: &[&str]| {
        let output = picrg(&cache, args);
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.code(), text.replace('\\', "/"))
    };
    let (_, counts) = run(&["-c", "", "images"]);
    assert_eq!(counts.lines().count(), 2, "{counts}");
    let (_, numbered) = run(&["-nS", "--color=never", "FAILED|failed to init", "images"]);
    let number = numbered.split(':').nth(1).unwrap();
    assert!(number.parse::<usize>().is_ok(), "{numbered}");
    let (_, one) = run(&["-m1", "-g", "!settings*", "", "images"]);
    assert_eq!(one.lines().count(), 1, "{one}");
    let (_, either) = run(&["-l", "-e", "no such words", "-e", "failed to", "images"]);
    assert_eq!(either, "images/terminal.png\n");
    // This match is the first line of the image, so there is only something below it.
    let (_, above) = run(&["-B1", "failed to init", "images/terminal.png"]);
    let (_, below) = run(&["-A1", "failed to init", "images/terminal.png"]);
    assert_eq!(
        (above.lines().count(), below.lines().count()),
        (1, 2),
        "{below}"
    );
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn puts_what_it_finds_in_one_picture() {
    let folder = std::env::temp_dir().join(format!("picrg-sheet-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str| folder.join(name).to_str().unwrap().to_string();
    let lines = |args: &[&str]| {
        let output = picrg(&folder, args);
        let text = String::from_utf8(output.stdout).unwrap().replace('\\', "/");
        (output.status.code(), text)
    };
    let (sheet, crop) = (file("sheet.png"), file("crop.png"));
    let (code, text) = lines(&["", "images", "--sheet", &sheet]);
    assert_eq!((code, text.lines().count()), (Some(0), 2), "{text}");
    // Making it again is fine, and the new one replaces the old.
    let (_, text) = lines(&["", "images", "--sheet", &sheet, "--newest", "1"]);
    assert_eq!(text.lines().count(), 1, "{text}");
    let (_, text) = lines(&["-l", "failed to init", "images", "--crop", &crop]);
    assert!(
        text.starts_with("1 images/terminal.png:error: failed"),
        "{text}"
    );
    assert!(std::fs::metadata(&crop).unwrap().len() > 1000);
    // The folder's own sheet is not one of its images.
    let (code, _) = lines(&["", &sheet, "--sheet", &sheet]);
    assert_eq!(code, Some(1));

    // Too many for one page: the numbers carry on, and later pages are safe to redo too.
    let many = folder.join("many");
    std::fs::create_dir_all(&many).unwrap();
    for i in 0..23 {
        let image = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/images/settings.png");
        std::fs::copy(image, many.join(format!("{i}.png"))).unwrap();
    }
    // Saved among the images themselves, they must not be counted the second time.
    let inside = many.join("sheet.png").to_str().unwrap().to_string();
    for _ in 0..2 {
        let (_, text) = lines(&["", many.to_str().unwrap(), "--sheet", &inside]);
        assert_eq!(text.lines().count(), 23, "{text}");
        assert!(text.lines().last().unwrap().starts_with("23 "), "{text}");
        assert!(many.join("sheet-2.png").exists() && !many.join("sheet-3.png").exists());
    }

    // Someone's photo must survive a mistyped name.
    let photo = file("photo.png");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/images/settings.png"),
        &photo,
    )
    .unwrap();
    let before = std::fs::read(&photo).unwrap();
    let (code, _) = lines(&["", "images", "--sheet", &photo]);
    assert_eq!(code, Some(2));
    assert_eq!(std::fs::read(&photo).unwrap(), before);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn setup_adds_the_guide_only_where_agents_are() {
    let home = std::env::temp_dir().join(format!("picrg-home-{}", std::process::id()));
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    let setup = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_picrg"))
            .args(args)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let guide = home.join(".agents/skills/picrg/SKILL.md");
    assert_eq!(setup(&["--setup"]).status.code(), Some(2));
    assert!(!guide.exists(), "must not write without a yes");
    assert!(setup(&["--setup", "--yes"]).status.success());
    assert!(guide.exists());
    assert!(!home.join(".claude").exists());
    let again = String::from_utf8(setup(&["--setup"]).stdout).unwrap();
    assert!(again.contains("Already set up"), "{again}");
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn mcp_server_finds_the_image() {
    let cache = std::env::temp_dir().join(format!("picrg-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_picrg"))
        .arg("--mcp")
        .env("XDG_CACHE_HOME", &cache)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let images = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/images");
    let mut input = server.stdin.take().unwrap();
    for (id, pattern) in ["failed to init", "no such words"].iter().enumerate() {
        let arguments = serde_json::json!({ "pattern": pattern, "path": images });
        let params = serde_json::json!({ "name": "search_images", "arguments": arguments });
        let call = serde_json::json!({ "id": id, "method": "tools/call", "params": params });
        writeln!(input, "{call}").unwrap();
    }
    drop(input);
    let output = String::from_utf8(server.wait_with_output().unwrap().stdout).unwrap();
    let answers: Vec<&str> = output.lines().collect();
    assert_eq!(answers.len(), 2, "{output}");
    assert!(
        answers[0].contains("terminal.png:error: failed to init"),
        "{output}"
    );
    assert!(answers[1].contains("No match."), "{output}");
    assert!(
        answers.iter().all(|a| a.contains("\"isError\":false")),
        "{output}"
    );
    std::fs::remove_dir_all(&cache).unwrap();
}
