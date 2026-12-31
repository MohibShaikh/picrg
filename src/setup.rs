//! `picrg --setup`: gives AI agents a short guide (a "skill") on when to use picrg.

use anyhow::{Context, Result, bail};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SKILL: &str = include_str!("../skills/picrg/SKILL.md");

/// The guide's location for each kind of agent found on this computer.
fn places(home: &Path, claude: Option<PathBuf>) -> Vec<(&'static str, PathBuf)> {
    let mut places = Vec::new();
    let claude = claude.unwrap_or_else(|| home.join(".claude"));
    if claude.is_dir() {
        places.push(("Claude Code", claude));
    }
    // These all read the same shared folder.
    let others = [
        ".agents",
        ".codex",
        ".gemini",
        ".copilot",
        ".config/opencode",
    ];
    if others.iter().any(|dir| home.join(dir).is_dir()) {
        places.push((
            "Codex, Antigravity, Gemini, Copilot, OpenCode",
            home.join(".agents"),
        ));
    }
    for (_, path) in &mut places {
        path.push("skills/picrg/SKILL.md");
    }
    places
}

pub fn run(yes: bool) -> Result<()> {
    let home = std::env::home_dir().context("no home directory")?;
    let claude = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let places = places(&home, claude);
    if places.is_empty() {
        bail!(
            "found no Claude Code, Codex, Antigravity, Gemini, Copilot or OpenCode on this computer"
        );
    }
    let is_current = |path: &Path| std::fs::read_to_string(path).is_ok_and(|text| text == SKILL);
    let (done, todo): (Vec<_>, Vec<_>) = places.iter().partition(|(_, path)| is_current(path));
    for (agents, path) in done {
        println!("Already set up for {agents}: {}", path.display());
    }
    if !todo.is_empty() {
        println!("This adds a short guide, so your AI agents know when to use picrg:\n");
        for (agents, path) in &todo {
            let action = if path.exists() { "replace" } else { "add" };
            println!("  {agents}\n    {action} {}", path.display());
        }
        println!();
        if !yes && !confirm()? {
            println!("Nothing changed.");
            return Ok(());
        }
        for (_, path) in todo {
            let write = || {
                std::fs::create_dir_all(path.parent().unwrap_or(path))?;
                std::fs::write(path, SKILL)
            };
            write().with_context(|| format!("writing {}", path.display()))?;
        }
        println!("Done. New agent sessions will use it. To undo, delete the picrg folders above.");
    }
    let on_path = Command::new("picrg")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if on_path.is_err() {
        println!("Note: agents run `picrg`, but that isn't on your PATH yet.");
    }
    Ok(())
}

fn confirm() -> Result<bool> {
    if !io::stdin().is_terminal() {
        bail!("nothing changed. To go ahead without being asked: picrg --setup --yes");
    }
    print!("Go ahead? [Y/n] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    // Zero bytes means the input was closed, which is not a yes.
    let closed = io::stdin().read_line(&mut answer)? == 0;
    let answer = answer.trim().to_lowercase();
    Ok(!closed && matches!(answer.as_str(), "" | "y" | "yes"))
}
