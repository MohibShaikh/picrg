//! picrg: ripgrep for the text inside images.

// The models misread every line on Mac, and a search tool that quietly finds nothing
// is worse than one that won't install.
#[cfg(target_os = "macos")]
compile_error!("picrg does not work on macOS yet: https://github.com/MohibShaikh/picrg#install");

mod boxes;
mod cache;
mod mascot;
mod ocr;
mod output;
mod pattern;
mod walk;

use anyhow::Result;
use cache::{Cache, Key};
use clap::{CommandFactory, Parser, error::ErrorKind};
use output::{Printer, plural};
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

/// Find images by the words inside them.
///
/// The first search reads every image, which takes a while. The words are saved,
/// so later searches are instant.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Words or regular expression to look for. Spaces next to symbols are optional,
    /// because reading an image often adds or drops them
    pattern: Option<String>,

    /// Images or folders to search
    #[arg(default_value = ".")]
    paths: Vec<PathBuf>,

    /// Ignore upper/lower case
    #[arg(short, long)]
    ignore_case: bool,

    /// Treat the pattern as plain text, not a regular expression
    #[arg(short = 'F', long)]
    fixed_strings: bool,

    /// Print only the names of matching images
    #[arg(short = 'l', long)]
    files_with_matches: bool,

    /// Also show this many lines above and below each match
    #[arg(short = 'C', long, value_name = "LINES", default_value_t = 0)]
    context: usize,

    /// Show every match. Normally a terminal shows the first 5 in each image
    #[arg(short, long)]
    all: bool,

    /// Print one JSON object per match, with its position in the image in pixels
    #[arg(long, conflicts_with = "files_with_matches")]
    json: bool,

    /// List images with no text or with text too unclear to read. Takes no pattern
    #[arg(long, conflicts_with_all = ["json", "files_with_matches"])]
    unsure: bool,
}

const WELCOME: [&str; 7] = [
    "\x1b[1mpicrg\x1b[0m finds pictures by the words inside them.",
    "",
    "picrg \"error\" ~/Pictures     search a folder",
    "picrg -i \"error\" ~/Pictures  ignore case",
    "picrg \"\" photo.png           all text in one image",
    "",
    "\x1b[2mpicrg --help shows everything else.\x1b[0m",
];

fn show_magpie() -> bool {
    io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn main() -> ExitCode {
    // Same exit codes as rg: 0 = found, 1 = nothing found, 2 = something went wrong.
    let mut args = Args::parse();
    if args.unsure {
        // Without a pattern, the first argument is a path. Only one path was given if
        // `paths` still holds its default.
        if let Some(path) = args.pattern.take() {
            if args.paths == [PathBuf::from(".")] {
                args.paths.clear();
            }
            args.paths.insert(0, path.into());
        }
    } else if args.pattern.is_none() {
        if !show_magpie() {
            let message = "a PATTERN is required, for example: picrg \"error\" ~/Pictures";
            Args::command()
                .error(ErrorKind::MissingRequiredArgument, message)
                .exit();
        }
        eprint!("{}", mascot::beside(WELCOME));
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(Outcome { errors: true, .. }) => ExitCode::from(2),
        Ok(Outcome { found: true, .. }) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        // The reader went away, as in `picrg foo | head -1`. Not an error.
        Err(e) if is_broken_pipe(&e) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("picrg: {e:#}");
            ExitCode::from(2)
        }
    }
}

#[derive(Default)]
struct Outcome {
    found: bool,
    errors: bool,
}

fn run(args: &Args) -> Result<Outcome> {
    let text = args.pattern.as_deref().unwrap_or_default();
    let pattern = pattern::build(text, args.fixed_strings, args.ignore_case)?;
    let started = Instant::now();
    let mut outcome = Outcome::default();
    let mut printer = Printer::new(args);

    let (images, walk_errors) = walk::find_images(&args.paths);
    for e in walk_errors {
        eprintln!("picrg: {e}");
        outcome.errors = true;
    }

    // Images we have read before: just match their saved text. This is the fast path.
    let cache_dir = cache::dir()?;
    let cache = Cache::open(&cache_dir)?;
    let searched = images.len();
    let mut unread = Vec::new();
    for path in images {
        let key = match Key::of(&path) {
            Ok(key) => key,
            Err(e) => {
                eprintln!("picrg: {}: {e:#}", path.display());
                outcome.errors = true;
                continue;
            }
        };
        match cache.get(&key)? {
            Some(page) => outcome.found |= printer.page(&pattern, &path, &page)?,
            None => unread.push((path, key)),
        }
    }
    printer.flush()?;
    if unread.is_empty() {
        printer.summary(searched, started.elapsed());
        return Ok(outcome);
    }

    // New images: read them on several cores. Workers send text back here, so only
    // this thread touches the database and the screen. Each result is saved right
    // away, so stopping with Ctrl-C keeps the images already done.
    let workers = ocr::Ocr::load_workers(unread.len())?;
    let next = AtomicUsize::new(0);
    let total = unread.len();
    let show_progress = io::stderr().is_terminal();
    let reading_since = Instant::now();
    let images = plural(total, "new image");
    if show_progress && show_magpie() && cache.is_empty()? {
        let reading = format!(
            "\x1b[1mReading {} for the first time.\x1b[0m",
            plural(total, "image")
        );
        eprint!(
            "{}",
            mascot::beside([
                "",
                "",
                &reading,
                "Later searches will be instant.",
                "",
                "\x1b[2mCtrl-C is safe. Run it again to continue.\x1b[0m",
                "",
            ])
        );
    } else if show_progress {
        eprintln!("Reading the words in {images}. This happens once per image; Ctrl-C is safe.");
    } else if total >= 10 {
        // For programs and AI agents, which may stop a command that seems stuck.
        eprintln!("picrg: reading {images} once; if stopped, run again to continue");
    }
    let (sender, results) = mpsc::sync_channel(16);
    std::thread::scope(|scope| {
        for mut ocr in workers {
            let (sender, next, unread) = (sender.clone(), &next, &unread);
            scope.spawn(move || {
                while let Some((path, key)) = unread.get(next.fetch_add(1, Ordering::Relaxed)) {
                    // A failed send means the main thread has stopped, so stop reading too.
                    if sender.send((path, key, ocr.read(path))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender); // Only workers hold senders now, so results end when they finish.
        // Owned here so that returning early drops it and stops the workers.
        let results = results;
        for (done, (path, key, page)) in results.iter().enumerate() {
            if show_progress {
                eprint!("\r\x1b[K");
            }
            match page {
                Ok(page) => {
                    cache.put(key, &page)?;
                    outcome.found |= printer.page(&pattern, path, &page)?;
                    printer.flush()?;
                }
                Err(e) => {
                    eprintln!("picrg: {}: {e}", path.display());
                    outcome.errors = true;
                }
            }
            if show_progress && done + 1 < total {
                let done = done + 1;
                let left =
                    reading_since.elapsed().as_secs_f64() / done as f64 * (total - done) as f64;
                eprint!("Reading images: {done} of {total}, about {left:.0}s left");
            }
        }
        printer.summary(searched, started.elapsed());
        Ok(outcome)
    })
}

fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}
