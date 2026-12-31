//! `--sheet` and `--crop`: puts what was found into one picture, so an AI agent opens one
//! image instead of twenty. Tiles are numbered, and the numbers are printed with their paths.

use crate::ocr::{self, Line};
use anyhow::{Context, Result, bail};
use image::{DynamicImage, GenericImage, ImageFormat, Rgb, RgbImage, imageops};
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Vision models shrink anything much larger than this, which would blur small text.
const MAX_SIDE: u32 = 1560;
/// More tiles than this are too small to make out.
const MAX_TILES: usize = 20;
/// More pages than this mean the search is too wide to be worth looking at.
const MAX_PAGES: usize = 5;
const BAR: u32 = 22;
const GAP: u32 = 6;
const BACKGROUND: Rgb<u8> = Rgb([24, 24, 27]);
const NUMBER: Rgb<u8> = Rgb([255, 214, 10]);
/// Follows the picture in files made here. Image readers ignore it.
const MARK: &[u8] = b"made by picrg";

/// An image to show, and the lines in it that matched.
pub struct Pick {
    pub path: PathBuf,
    pub lines: Vec<Line>,
}

struct Tile {
    picture: RgbImage,
    label: String,
}

/// Fails if saving to `file` would destroy something picrg didn't make.
pub fn check(file: &Path) -> Result<()> {
    ImageFormat::from_path(file).context("the picture's name must end in .png or .jpg")?;
    match std::fs::read(file) {
        Ok(old) if !old.ends_with(MARK) => bail!(
            "{} already exists and picrg didn't make it. Choose another name",
            file.display()
        ),
        _ => Ok(()),
    }
}

/// One saved picture and what each number in it stands for.
pub struct Sheet {
    pub file: PathBuf,
    pub labels: Vec<String>,
}

/// Saves the picture, and more pages (`name-2.png`) if one is not enough. Also returns
/// how many images were left out.
pub fn save(file: &Path, mut picks: Vec<Pick>, crop: bool) -> Result<(Vec<Sheet>, usize)> {
    picks.sort_by_cached_key(|pick| {
        let modified = pick.path.metadata().and_then(|meta| meta.modified()).ok();
        (std::cmp::Reverse(modified), pick.path.clone())
    });
    let columns = match picks.len() {
        _ if crop => 1,
        0..=1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        _ => 4,
    };
    let mut picks = picks.as_slice();
    let mut waiting: Vec<Tile> = Vec::new();
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut number = 1;
    while sheets.len() < MAX_PAGES {
        while waiting.len() < MAX_TILES && !picks.is_empty() {
            // A few at a time: photos are big once unpacked.
            let (some, rest) = picks.split_at(num_cpus::get().min(picks.len()));
            waiting.extend(tiles(some, columns, crop));
            picks = rest;
        }
        if waiting.is_empty() {
            break;
        }
        let page = &waiting[..waiting.len().min(MAX_TILES)];
        let (picture, shown) = arrange(page, columns as usize, number);
        let file = numbered(file, sheets.len() + 1);
        write(&file, &picture)?;
        let labels = waiting.drain(..shown).map(|tile| tile.label).collect();
        sheets.push(Sheet { file, labels });
        number += shown;
    }
    Ok((sheets, picks.len() + waiting.len()))
}

/// Every file a search might save its pages to.
pub fn pages(file: &Path) -> impl Iterator<Item = PathBuf> {
    (1..=MAX_PAGES).map(move |page| numbered(file, page))
}

/// Page 1 of `found.png` is itself, and page 2 is `found-2.png`.
fn numbered(file: &Path, page: usize) -> PathBuf {
    if page == 1 {
        return file.to_path_buf();
    }
    let part = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_os_string();
    let mut name = part(file.file_stem());
    name.push(format!("-{page}."));
    name.push(part(file.extension()));
    file.with_file_name(name)
}

fn write(file: &Path, picture: &RgbImage) -> Result<()> {
    check(file)?;
    let mut bytes = Vec::new();
    picture.write_to(&mut Cursor::new(&mut bytes), ImageFormat::from_path(file)?)?;
    bytes.extend_from_slice(MARK);
    std::fs::write(file, bytes).with_context(|| format!("writing {}", file.display()))
}

/// Opens images, one thread each, and makes their tiles.
fn tiles(picks: &[Pick], columns: u32, crop: bool) -> Vec<Tile> {
    let width = (MAX_SIDE - GAP * (columns + 1)) / columns;
    let one = |pick: &Pick| -> Result<Vec<Tile>> {
        let read = || ocr::open(&std::fs::read(&pick.path)?);
        let image = read().context("can't open it")?;
        if crop {
            return Ok(areas(&image, pick));
        }
        let (w, h) = (width, width * 3 / 4);
        let picture = match image.width() > w || image.height() > h {
            true => DynamicImage::from(image).thumbnail(w, h).into_rgb8(),
            false => image,
        };
        let label = pick.path.display().to_string();
        Ok(vec![Tile { picture, label }])
    };
    std::thread::scope(|scope| {
        let jobs: Vec<_> = picks.iter().map(|pick| scope.spawn(|| one(pick))).collect();
        let mut all = Vec::new();
        for (job, pick) in jobs.into_iter().zip(picks) {
            match job.join().expect("a tile thread crashed") {
                Ok(tiles) => all.extend(tiles),
                // One broken file should not cost the others.
                Err(e) => eprintln!("picrg: {}: {e:#}", pick.path.display()),
            }
        }
        all
    })
}

/// Puts tiles in rows, each under a bar with its number, counting from `first`. Returns
/// how many fit.
fn arrange(tiles: &[Tile], columns: usize, first: usize) -> (RgbImage, usize) {
    let rows: Vec<&[Tile]> = tiles.chunks(columns).collect();
    let height = |row: &[Tile]| {
        let tallest = row.iter().map(|tile| tile.picture.height()).max();
        BAR + tallest.unwrap_or(0) + GAP
    };
    let mut total = 0;
    let fits = |row: &&&[Tile]| {
        total += height(row);
        total <= MAX_SIDE
    };
    let rows = &rows[..rows.iter().take_while(fits).count().max(1).min(rows.len())];
    let column = |tile: &Tile| tile.picture.width() + GAP;
    let step = rows
        .iter()
        .flat_map(|row| row.iter())
        .map(column)
        .max()
        .unwrap_or(0);
    let widest = rows.iter().map(|row| row.len()).max().unwrap_or(0) as u32;
    let mut out = RgbImage::from_pixel(
        (GAP + step * widest).max(1),
        rows.iter().map(|row| height(row)).sum::<u32>().max(1),
        BACKGROUND,
    );
    let (mut y, mut shown) = (0, 0);
    for row in rows {
        for (i, tile) in row.iter().enumerate() {
            let x = GAP + step * i as u32;
            write_number(&mut out, first + shown, x, y + 4);
            shown += 1;
            out.copy_from(&tile.picture, x, y + BAR)
                .expect("the picture was made large enough");
        }
        y += height(row);
    }
    (out, shown)
}

/// The parts of an image around its matches, at full size. Matches that are close
/// together share one.
fn areas(image: &RgbImage, pick: &Pick) -> Vec<Tile> {
    struct Area {
        left: u32,
        top: u32,
        right: u32,
        bottom: u32,
        text: Vec<String>,
        line_height: u32,
    }
    let mut areas: Vec<Area> = Vec::new();
    for line in &pick.lines {
        // Enough around it to see what it belongs to: a few lines, and some width.
        let (above, beside) = (line.height * 3, line.height * 8);
        let mut area = Area {
            left: line.x.saturating_sub(beside),
            top: line.y.saturating_sub(above),
            right: (line.x + line.width + beside).min(image.width()),
            bottom: (line.y + line.height + above).min(image.height()),
            text: vec![line.text.clone()],
            line_height: line.height,
        };
        let touches = |a: &Area, b: &Area| {
            a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
        };
        while let Some(at) = areas.iter().position(|other| touches(other, &area)) {
            let mut other = areas.remove(at);
            other.left = other.left.min(area.left);
            other.top = other.top.min(area.top);
            other.right = other.right.max(area.right);
            other.bottom = other.bottom.max(area.bottom);
            other.line_height = other.line_height.min(area.line_height);
            other.text.append(&mut area.text);
            area = other;
        }
        areas.push(area);
    }
    let room = (MAX_SIDE - 2 * GAP, MAX_SIDE - BAR - GAP);
    areas
        .into_iter()
        .filter(|area| area.left < area.right && area.top < area.bottom)
        .map(|area| {
            let (w, h) = (area.right - area.left, area.bottom - area.top);
            let part = imageops::crop_imm(image, area.left, area.top, w, h).to_image();
            // Tiny text is easier to read enlarged.
            let picture = if w > room.0 || h > room.1 {
                DynamicImage::from(part)
                    .thumbnail(room.0, room.1)
                    .into_rgb8()
            } else if area.line_height < 24 && w * 2 <= room.0 && h * 2 <= room.1 {
                imageops::resize(&part, w * 2, h * 2, imageops::FilterType::CatmullRom)
            } else {
                part
            };
            Tile {
                picture,
                label: format!("{}:{}", pick.path.display(), area.text.join(" | ")),
            }
        })
        .collect()
}

/// Digits, 3 dots wide and 5 tall. Each number is one row, its bits the dots.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

fn write_number(out: &mut RgbImage, number: usize, x: u32, y: u32) {
    const DOT: u32 = 3;
    for (i, digit) in number.to_string().bytes().enumerate() {
        for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
            for column in (0..3).filter(|column| bits >> (2 - column) & 1 == 1) {
                let (left, top) = (x + (i as u32 * 4 + column) * DOT, y + row as u32 * DOT);
                for (dx, dy) in (0..DOT).flat_map(|dx| (0..DOT).map(move |dy| (dx, dy))) {
                    if left + dx < out.width() && top + dy < out.height() {
                        out.put_pixel(left + dx, top + dy, NUMBER);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(w: u32, h: u32) -> Tile {
        Tile {
            picture: RgbImage::new(w, h),
            label: String::new(),
        }
    }

    #[test]
    fn a_sheet_never_gets_too_big_to_read() {
        let tiles: Vec<Tile> = (0..20).map(|_| tile(382, 286)).collect();
        let (sheet, shown) = arrange(&tiles, 4, 1);
        assert!(sheet.width() <= MAX_SIDE && sheet.height() <= MAX_SIDE);
        assert_eq!(shown, 16);
        let (_, shown) = arrange(&[tile(100, 1500), tile(100, 1500)], 1, 1);
        assert_eq!(shown, 1);
        assert_eq!(arrange(&[], 1, 1).1, 0);
    }

    #[test]
    fn close_matches_share_one_area() {
        let line = |y| Line {
            text: format!("at {y}"),
            x: 300,
            y,
            width: 100,
            height: 30,
        };
        let pick = Pick {
            path: "a.png".into(),
            lines: vec![line(100), line(140), line(900)],
        };
        let labels: Vec<String> = areas(&RgbImage::new(1000, 1000), &pick)
            .into_iter()
            .map(|tile| tile.label)
            .collect();
        assert_eq!(labels, ["a.png:at 100 | at 140", "a.png:at 900"]);
    }
}
