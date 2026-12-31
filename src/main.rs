//! picrg: ripgrep for the text inside images.

mod boxes;
mod cache;
mod engine;
mod mascot;
mod mcp;
mod ocr;
mod output;
mod pattern;
mod search;
mod setup;
mod sheet;
mod walk;

use anyhow::Result;
use cache::{Cache, Contents, Key};
use clap::{CommandFactory, Parser, error::ErrorKind};
use engine::Engine;
use ocr::{Ocr, Page};
use output::{Printer, plural};
use search::{Answer, Query};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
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
    /// Words to look for, or a regular expression. "" means all text
    ///
    /// Lowercase also finds capitals. Spaces next to symbols are optional, because
    /// reading an image often adds or drops them.
    pattern: Option<String>,

    /// Another way to give the pattern. Repeat it to look for any of several
    #[arg(
        short = 'e',
        long = "regexp",
        value_name = "PATTERN",
        allow_hyphen_values = true,
        hide_short_help = true
    )]
    patterns: Vec<String>,

    /// Images or folders to search
    #[arg(default_value = ".")]
    paths: Vec<PathBuf>,

    /// Ignore upper/lower case, even if the pattern has capitals
    #[arg(short, long, hide_short_help = true)]
    ignore_case: bool,

    /// Match upper/lower case exactly. Normally a pattern in lowercase finds both
    #[arg(short = 's', long, hide_short_help = true)]
    case_sensitive: bool,

    /// Match whole words only
    #[arg(short, long, hide_short_help = true)]
    word_regexp: bool,

    /// Treat the pattern as plain text, not a regular expression
    #[arg(short = 'F', long)]
    fixed_strings: bool,

    /// Print only the names of matching images
    #[arg(short = 'l', long)]
    files_with_matches: bool,

    /// Print only how many lines match in each image
    #[arg(
        short,
        long,
        conflicts_with = "files_with_matches",
        hide_short_help = true
    )]
    count: bool,

    /// Number the lines, counting from the top of the image
    #[arg(short = 'n', long, hide_short_help = true)]
    line_number: bool,

    /// Stop after this many matches in each image
    #[arg(short, long, value_name = "NUM", hide_short_help = true)]
    max_count: Option<usize>,

    /// Also show this many lines above and below each match
    #[arg(short = 'C', long, value_name = "LINES", default_value_t = 0)]
    context: usize,

    /// Also show this many lines above each match
    #[arg(short = 'B', long, value_name = "LINES", hide_short_help = true)]
    before_context: Option<usize>,

    /// Also show this many lines below each match
    #[arg(short = 'A', long, value_name = "LINES", hide_short_help = true)]
    after_context: Option<usize>,

    /// Only search images whose path matches, such as '*.png'. Start with ! to skip them
    #[arg(short, long, value_name = "GLOB", hide_short_help = true)]
    glob: Vec<String>,

    /// Also search hidden files and folders
    #[arg(long, hide_short_help = true)]
    hidden: bool,

    /// Also search files listed in .gitignore
    #[arg(long, hide_short_help = true)]
    no_ignore: bool,

    /// Show every match. Normally a terminal shows the first 5 in each image
    #[arg(short, long)]
    all: bool,

    /// Only look at the newest images, this many
    #[arg(long, value_name = "NUM")]
    newest: Option<usize>,

    /// Show the images found in one numbered picture
    ///
    /// With the pattern "" it takes every image and reads no text, so it's quick.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["crop", "json", "count", "unsure"])]
    sheet: Option<PathBuf>,

    /// Show just the matching parts in one picture, at full size
    #[arg(long, value_name = "FILE", conflicts_with_all = ["json", "count", "unsure"])]
    crop: Option<PathBuf>,

    /// Print one JSON object per match, with its position in the image in pixels
    #[arg(long, conflicts_with_all = ["files_with_matches", "count"], hide_short_help = true)]
    json: bool,

    /// List images with no text or with text too unclear to read. Takes no pattern
    #[arg(long, conflicts_with_all = ["json", "files_with_matches", "count", "patterns"], hide_short_help = true)]
    unsure: bool,

    /// Teach your AI agents (Claude Code, Codex and others) to use picrg
    #[arg(long, conflicts_with_all = ["pattern", "mcp"])]
    setup: bool,

    /// With --setup: don't ask first
    #[arg(long, requires = "setup", hide_short_help = true)]
    yes: bool,

    /// Run as an MCP server, for AI apps that can't run commands
    #[arg(long, conflicts_with = "pattern", hide_short_help = true)]
    mcp: bool,

    // rg habits that need no explaining here.
    #[arg(short = 'S', long, hide = true)]
    smart_case: bool,
    #[arg(short = 'H', long, hide = true)]
    with_filename: bool,
    #[arg(long, hide = true)]
    no_heading: bool,
    #[arg(long, hide = true, value_parser = ["never", "auto", "always", "ansi"])]
    color: Option<String>,
}

impl Args {
    /// Lines to show above and below each match.
    fn context(&self) -> (usize, usize) {
        let or_both = |one: Option<usize>| one.unwrap_or(self.context);
        (or_both(self.before_context), or_both(self.after_context))
    }

    /// The picture to make, if any.
    fn picture(&self) -> Option<&Path> {
        self.sheet.as_deref().or(self.crop.as_deref())
    }

    /// `--sheet` with an empty pattern wants every image, even those without text.
    fn needs_no_text(&self) -> bool {
        self.sheet.is_some() && self.pattern.as_deref() == Some("") && self.patterns.is_empty()
    }
}

const WELCOME: [&str; 7] = [
    "\x1b[1mpicrg\x1b[0m finds pictures by the words inside them.",
    "",
    "picrg \"error\" ~/Pictures     search a folder",
    "picrg \"error\"                search this folder",
    "picrg \"\" photo.png           all text in one image",
    "picrg --setup               teach your AI agents to use it",
    "\x1b[2mpicrg --help shows everything else.\x1b[0m",
];

fn show_magpie() -> bool {
    io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn main() -> ExitCode {
    // Same exit codes as rg: 0 = found, 1 = nothing found, 2 = something went wrong.
    let mut args = Args::parse();
    if args.setup || args.mcp {
        let result = if args.mcp {
            mcp::serve()
        } else {
            setup::run(args.yes)
        };
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    if args.unsure || !args.patterns.is_empty() {
        // Then the first argument is a path, not a pattern. Only one was given if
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
        Err(e) => fail(&e),
    }
}

fn fail(e: &anyhow::Error) -> ExitCode {
    eprintln!("picrg: {e:#}");
    ExitCode::from(2)
}

#[derive(Default)]
struct Outcome {
    found: bool,
    errors: bool,
}

/// The stages, each knowing nothing about the others: list the images, look up and match
/// the ones read before, read and match the new ones. Only this function prints and saves.
fn run(args: &Args) -> Result<Outcome> {
    let query = Query::new(args)?;
    let started = Instant::now();
    let mut outcome = Outcome::default();
    let mut printer = Printer::new(args);

    if let Some(file) = args.picture() {
        sheet::check(file)?;
    }
    let (images, walk_errors) = walk::find_images(args)?;
    for e in walk_errors {
        eprintln!("picrg: {e}");
        outcome.errors = true;
    }

    if args.needs_no_text() {
        for image in &images {
            printer.pick(image.path.clone(), Vec::new());
        }
        outcome.found = printer.save_picture()?;
        printer.summary(images.len(), started.elapsed());
        return Ok(outcome);
    }

    if images.is_empty() && outcome.errors {
        return Ok(outcome); // The error already explains it.
    }

    // Images we have read before: just match their saved text. This is the fast path.
    let cache_dir = cache::dir()?;
    let mut cache = Cache::open(&cache_dir)?;
    let mut unread = Vec::new();
    for (image, looked) in images.iter().zip(look_up(&images, &query, &cache_dir)?) {
        match looked {
            Ok(Lookup::Read(answer)) => {
                outcome.found |= printer.answer(&query.pattern, &image.path, answer)?;
            }
            Ok(Lookup::Unread(key)) => unread.push((image.path.as_path(), key)),
            Err(e) => {
                eprintln!("picrg: {}: {e:#}", image.path.display());
                outcome.errors = true;
            }
        }
    }
    printer.flush()?;
    if !unread.is_empty() {
        // The newest are the likeliest to be wanted, so they come first.
        unread.sort_by_key(|(_, key)| std::cmp::Reverse(key.modified));
        read_new(
            &unread,
            &query,
            &mut cache,
            &cache_dir,
            &mut printer,
            &mut outcome,
        )?;
        for folder in args
            .paths
            .iter()
            .filter_map(|path| path.canonicalize().ok())
        {
            cache.forget_deleted(&folder)?;
        }
    }
    printer.save_picture()?;
    printer.summary(images.len(), started.elapsed());
    Ok(outcome)
}

enum Lookup {
    Read(Answer),
    Unread(Key),
}

/// Answers from saved text, in the same order as `images`, using every core.
fn look_up(images: &[walk::Image], query: &Query, cache_dir: &Path) -> Result<Vec<Result<Lookup>>> {
    let look = |cache: &Cache, query: &Query, image: &walk::Image| {
        let key = Key::new(&image.full, &image.full.metadata()?)?;
        Ok(match cache.get(&key)? {
            Some(saved) => Lookup::Read(query.saved(&saved)),
            None => Lookup::Unread(key),
        })
    };
    // Starting a thread costs more than looking up a few hundred images.
    let share = images.len().div_ceil(num_cpus::get()).max(250);
    std::thread::scope(|scope| {
        let workers: Vec<_> = images
            .chunks(share)
            .map(|images| {
                scope.spawn(move || -> Result<Vec<_>> {
                    let cache = Cache::open(cache_dir)?.hold()?;
                    let query = query.clone();
                    Ok(images
                        .iter()
                        .map(|image| look(&cache, &query, image))
                        .collect())
                })
            })
            .collect();
        let mut all = Vec::with_capacity(images.len());
        for worker in workers {
            all.extend(worker.join().expect("a lookup thread crashed")?);
        }
        Ok(all)
    })
}

/// Reads images that have no saved text yet, on several cores. Workers send text back,
/// so only this thread touches the screen and saves. Each result is saved right away,
/// so stopping with Ctrl-C keeps the images already done.
fn read_new(
    unread: &[(&Path, Key)],
    query: &Query,
    cache: &mut Cache,
    cache_dir: &Path,
    printer: &mut Printer,
    outcome: &mut Outcome,
) -> Result<()> {
    let total = unread.len();
    let show_progress = io::stderr().is_terminal();
    announce(total, show_progress, cache)?;

    // One core per image when there are plenty, several per image when there are few.
    let cores = num_cpus::get_physical().max(1);
    let workers = cores.min(total);
    let engine = Engine::new()?;
    let next = AtomicUsize::new(0);
    let reading_since = Instant::now();
    let (sender, results) = mpsc::sync_channel(16);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let (sender, next, engine) = (sender.clone(), &next, &engine);
            scope.spawn(move || {
                let mut reader = Reader {
                    engine,
                    cores: cores / workers,
                    cache_dir,
                    ready: None,
                };
                while let Some((path, key)) = unread.get(next.fetch_add(1, Ordering::Relaxed)) {
                    // A failed send means the main thread has stopped, so stop reading too.
                    if sender.send((path, key, reader.read(path))).is_err() {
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
                Ok((contents, page)) => {
                    cache.put(key, &contents, &page)?;
                    outcome.found |= printer.answer(&query.pattern, path, query.page(page))?;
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
        Ok(())
    })
}

/// One worker's tools. The models load only when an image really needs reading: a
/// renamed or copied one doesn't.
struct Reader<'a> {
    engine: &'a Engine,
    cores: usize,
    cache_dir: &'a Path,
    ready: Option<(Cache, Option<Ocr>)>,
}

impl Reader<'_> {
    fn read(&mut self, path: &Path) -> Result<(Contents, Page)> {
        let file = std::fs::read(path)?;
        let contents = cache::contents_of(&file);
        let (cache, ocr) = match &mut self.ready {
            Some(ready) => ready,
            None => self.ready.insert((Cache::open(self.cache_dir)?, None)),
        };
        if let Some(saved) = cache.get_contents(&contents)? {
            return Ok((contents, saved.unpack()));
        }
        let ocr = match ocr {
            Some(ocr) => ocr,
            None => ocr.insert(Ocr::load(self.engine, self.cores)?),
        };
        Ok((contents, ocr.read(&file)?))
    }
}

/// Says why this will take a while.
fn announce(total: usize, show_progress: bool, cache: &Cache) -> Result<()> {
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
        return Ok(());
    }
    let images = plural(total, "new image");
    if show_progress {
        eprintln!("Reading the words in {images}. This happens once per image; Ctrl-C is safe.");
    } else if total >= 10 {
        // For programs and AI agents, which may stop a command that seems stuck.
        eprintln!("picrg: reading {images} once; if stopped, run again to continue");
    }
    Ok(())
}

fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}
