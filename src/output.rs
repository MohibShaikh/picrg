//! Shows results. People get matches grouped under each image and a summary. When the
//! output goes to another program, it is plain `path:line` like rg, or JSON if asked.

use crate::Args;
use crate::ocr::{Line, Page};
use crate::search::Answer;
use crate::sheet::{self, Pick};
use anyhow::Result;
use regex::Regex;
use serde_json::json;
use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Matches shown per image in a terminal, unless `--all` is used.
const SHOWN: usize = 5;

pub struct Printer<'a> {
    args: &'a Args,
    out: BufWriter<io::Stdout>,
    for_people: bool,
    color: bool,
    /// Off when searching one named file, where the name would say nothing new.
    show_path: bool,
    home: Option<PathBuf>,
    matches: usize,
    images: usize,
    /// Images whose text may be incomplete, so "nothing found" is not certain.
    unsure: usize,
    /// For `--sheet` and `--crop`, which need everything before they can start.
    picks: Vec<Pick>,
}

impl Printer<'_> {
    pub fn new(args: &Args) -> Printer<'_> {
        let for_people = io::stdout().is_terminal() && !args.json;
        Printer {
            args,
            out: BufWriter::new(io::stdout()),
            for_people,
            color: for_people
                && args.color.as_deref() != Some("never")
                && std::env::var_os("NO_COLOR").is_none(),
            show_path: args.with_filename
                || !matches!(args.paths.as_slice(), [only] if only.is_file()),
            home: std::env::home_dir(),
            matches: 0,
            images: 0,
            unsure: 0,
            picks: Vec::new(),
        }
    }

    /// Prints what one image gave and reports whether that was anything.
    pub fn answer(&mut self, pattern: &Regex, path: &Path, answer: Answer) -> io::Result<bool> {
        match answer {
            Answer::Found(mut page, hits) if self.args.picture().is_some() => {
                let mut line = 0..;
                page.lines
                    .retain(|_| line.next().is_some_and(|i| hits.contains(&i)));
                self.matches += hits.len();
                let shown = path.strip_prefix(".").unwrap_or(path);
                self.pick(shown.to_path_buf(), page.lines);
                Ok(true)
            }
            Answer::Found(page, hits) => {
                self.found(pattern, path, &page, &hits)?;
                Ok(true)
            }
            Answer::Nothing { unsure } => {
                self.unsure += unsure as usize;
                Ok(false)
            }
        }
    }

    pub fn pick(&mut self, path: PathBuf, lines: Vec<Line>) {
        self.images += 1;
        self.picks.push(Pick { path, lines });
    }

    /// Makes the picture `--sheet` or `--crop` asked for and prints what is in it.
    /// Returns whether there was anything to show.
    pub fn save_picture(&mut self) -> Result<bool> {
        let Some(file) = self.args.picture() else {
            return Ok(false);
        };
        let picks = std::mem::take(&mut self.picks);
        if picks.is_empty() {
            return Ok(false);
        }
        let (sheets, left_out) = sheet::save(file, picks, self.args.crop.is_some())?;
        let mut number = 0;
        let mut saved = Vec::new();
        for sheet in &sheets {
            let first = number + 1;
            for label in &sheet.labels {
                number += 1;
                writeln!(self.out, "{number} {label}")?;
            }
            let numbers = match first == number {
                true => first.to_string(),
                false => format!("{first}-{number}"),
            };
            saved.push(format!("{numbers} in {}", sheet.file.display()));
        }
        self.out.flush()?;
        if number > 0 {
            eprintln!("picrg: saved {}", saved.join(", "));
        }
        if left_out > 0 {
            eprintln!("picrg: {left_out} more didn't fit. Use a narrower pattern or --newest");
        }
        Ok(number > 0)
    }

    fn found(
        &mut self,
        pattern: &Regex,
        path: &Path,
        page: &Page,
        hits: &[usize],
    ) -> io::Result<()> {
        // Like rg, show `a.png` rather than `./a.png`.
        let name = path.strip_prefix(".").unwrap_or(path).display().to_string();
        self.matches += hits.len();
        self.images += 1;
        if self.args.unsure {
            let why = match page.unclear {
                0 => "no text found".to_string(),
                n => format!("{} too unclear to read", plural(n, "line")),
            };
            return writeln!(self.out, "{}: {why}", self.title(path, name));
        }

        if self.args.files_with_matches {
            writeln!(self.out, "{}", self.title(path, name))?;
        } else if self.args.count {
            if self.show_path {
                write!(self.out, "{}:", self.title(path, name))?;
            }
            writeln!(self.out, "{}", hits.len())?;
        } else if self.args.json {
            self.json(&name, &page.lines, hits)?;
        } else {
            self.lines(pattern, path, name, &page.lines, hits)?;
        }
        Ok(())
    }

    fn lines(
        &mut self,
        pattern: &Regex,
        path: &Path,
        name: String,
        lines: &[Line],
        hits: &[usize],
    ) -> io::Result<()> {
        let grouped = self.show_path && self.for_people && !self.args.no_heading;
        if grouped {
            writeln!(self.out, "{}", self.title(path, name.clone()))?;
        }
        let shown = if grouped && !self.args.all {
            SHOWN
        } else {
            hits.len()
        };
        let shown = &hits[..shown.min(hits.len())];
        let indent = if grouped { "  " } else { "" };
        let blocks = blocks(lines, shown, self.args.context());
        for (n, block) in blocks.iter().enumerate() {
            // Like rg: `--` separates blocks, and `-` instead of `:` marks a nearby line.
            let first_overall = self.matches == hits.len() || grouped;
            if self.args.context() != (0, 0) && (n > 0 || !first_overall) {
                writeln!(self.out, "{indent}--")?;
            }
            for &i in block {
                let (text, is_hit) = (&lines[i].text, hits.contains(&i));
                let mark = if is_hit { ':' } else { '-' };
                write!(self.out, "{indent}")?;
                if self.show_path && !grouped {
                    write!(self.out, "{name}{mark}")?;
                }
                if self.args.line_number {
                    write!(self.out, "{}{mark}", i + 1)?;
                }
                match (self.color, is_hit) {
                    (true, true) => {
                        let text = pattern.replace_all(text, "\x1b[1;31m$0\x1b[0m");
                        writeln!(self.out, "{text}")?;
                    }
                    (true, false) => writeln!(self.out, "\x1b[2m{text}\x1b[0m")?,
                    (false, _) => writeln!(self.out, "{text}")?,
                }
            }
        }
        // Some later matches may already be on screen, as another match's nearby lines.
        let visible = |hit: &&usize| blocks.iter().any(|block| block.contains(*hit));
        let more = hits.len() - hits.iter().filter(visible).count();
        if more > 0 {
            writeln!(
                self.out,
                "{indent}+{more} more in this image (--all shows them)"
            )?;
        }
        if grouped {
            writeln!(self.out)?;
        }
        Ok(())
    }

    /// One JSON object per matching line.
    fn json(&mut self, name: &str, lines: &[Line], hits: &[usize]) -> io::Result<()> {
        let texts = |indexes: Vec<usize>| -> Vec<&str> {
            indexes
                .into_iter()
                .map(|i| lines[i].text.as_str())
                .collect()
        };
        for &i in hits {
            let line = &lines[i];
            let mut hit = json!({
                "path": name,
                "text": line.text,
                "box": { "x": line.x, "y": line.y, "width": line.width, "height": line.height },
            });
            if self.args.line_number {
                hit["line"] = (i + 1).into();
            }
            if self.args.context() != (0, 0) {
                let (above, below) = nearby(lines, i, self.args.context());
                hit["before"] = texts(above).into();
                hit["after"] = texts(below).into();
            }
            writeln!(self.out, "{hit}")?;
        }
        Ok(())
    }

    /// The image's name. In a terminal, it is shortened with `~` and links to the image.
    fn title(&self, path: &Path, name: String) -> String {
        if !self.for_people {
            return name;
        }
        let short = match self
            .home
            .as_ref()
            .and_then(|home| path.strip_prefix(home).ok())
        {
            Some(rest) => format!("~/{}", rest.display()),
            None => name,
        };
        match path.canonicalize() {
            Ok(full) if self.color => {
                let url = file_url(&full);
                format!("\x1b]8;;{url}\x1b\\\x1b[1;33m{short}\x1b[0m\x1b]8;;\x1b\\")
            }
            _ => short,
        }
    }

    /// Goes to stderr, so it never mixes with results sent to another program.
    pub fn summary(&self, searched: usize, took: Duration) {
        if searched == 0 {
            eprintln!(
                "picrg: found no images to search. Hidden and gitignored ones are skipped; \
                 --hidden and --no-ignore include them"
            );
            return;
        }
        let images = plural(self.images, "image");
        if self.for_people {
            let found = if self.args.unsure {
                format!("{images} may have text picrg missed")
            } else if self.images == 0 {
                "Nothing found".to_string()
            } else if self.args.files_with_matches {
                format!("Found in {images}")
            } else {
                format!("Found {} in {images}", plural(self.matches, "line"))
            };
            let (searched, seconds) = (plural(searched, "image"), took.as_secs_f64());
            eprintln!("{found}. Searched {searched} in {seconds:.2}s.");
        }
        // This only matters when nothing matched: the text may be there but unreadable.
        if self.images == 0 && self.unsure > 0 {
            let unsure = plural(self.unsure, "image");
            eprintln!(
                "picrg: {unsure} had no text or some unclear text, so this may have missed \
                 something. List them with: picrg --unsure [PATHS]"
            );
        }
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The lines directly above and below one line on the screen, top to bottom.
/// Neighbours in reading order would be wrong: they are often in another column.
fn nearby(lines: &[Line], hit: usize, (above, below): (usize, usize)) -> (Vec<usize>, Vec<usize>) {
    let target = &lines[hit];
    let middle = |i: usize| lines[i].y as f32 + lines[i].height as f32 / 2.0;
    let same_column =
        |line: &Line| line.x < target.x + target.width && target.x < line.x + line.width;
    // How far below the target each line is, in line heights.
    let below_by = |i: usize| (middle(i) - middle(hit)) / target.height.max(1) as f32;
    let nearest = |direction: f32, count: usize| -> Vec<usize> {
        let distance = |i: &usize| below_by(*i) * direction;
        let mut found: Vec<usize> = (0..lines.len())
            .filter(|i| same_column(&lines[*i]) && distance(i) > 0.5)
            // Further away than this is another part of the screen.
            .filter(|i| distance(i) <= 3.0 * count as f32)
            .collect();
        found.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        found.truncate(count);
        found
    };
    let (mut above, below) = (nearest(-1.0, above), nearest(1.0, below));
    above.reverse();
    (above, below)
}

/// Each match with its nearby lines. Matches that share a line form one block.
fn blocks(lines: &[Line], hits: &[usize], context: (usize, usize)) -> Vec<Vec<usize>> {
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for &hit in hits {
        let (mut block, below) = nearby(lines, hit, context);
        block.push(hit);
        block.extend(below);
        while let Some(at) = blocks
            .iter()
            .position(|b| b.iter().any(|i| block.contains(i)))
        {
            block.extend(blocks.remove(at));
        }
        block.sort_by_key(|&i| (lines[i].y, lines[i].x));
        block.dedup();
        blocks.push(block);
    }
    blocks
}

pub fn plural(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

/// Spaces and symbols must be written as %20 and so on inside a link.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'/' | b'.' | b'-' | b'_' | b'~' => url.push(*byte as char),
            b if b.is_ascii_alphanumeric() => url.push(*b as char),
            b => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: u32, y: u32, width: u32) -> Line {
        Line {
            text: text.to_string(),
            x,
            y,
            width,
            height: 20,
        }
    }

    #[test]
    fn nearby_lines_come_from_the_same_column() {
        // An editor: line numbers on the left, code on the right.
        let lines = [
            line("63", 0, 0, 20),
            line("try {", 50, 0, 100),
            line("64", 0, 30, 20),
            line("setError(x);", 50, 30, 200),
            line("65", 0, 60, 20),
            line("}", 50, 60, 10),
            line("footer", 50, 900, 100),
        ];
        assert_eq!(nearby(&lines, 3, (1, 1)), (vec![1], vec![5]));
        assert_eq!(
            nearby(&lines, 3, (5, 5)),
            (vec![1], vec![5]),
            "the footer is too far away"
        );
    }

    #[test]
    fn matches_that_share_lines_are_shown_once() {
        let lines: Vec<Line> = (0..8).map(|i| line("text", 0, i * 30, 100)).collect();
        assert_eq!(blocks(&lines, &[1, 3], (1, 1)), [vec![0, 1, 2, 3, 4]]);
        assert_eq!(
            blocks(&lines, &[1, 6], (1, 1)),
            [vec![0, 1, 2], vec![5, 6, 7]]
        );
        assert_eq!(blocks(&lines, &[1, 2], (0, 0)), [vec![1], vec![2]]);
    }

    #[test]
    fn links_survive_spaces_in_names() {
        assert_eq!(
            file_url(Path::new("/a/My shot #1.png")),
            "file:///a/My%20shot%20%231.png"
        );
    }
}
