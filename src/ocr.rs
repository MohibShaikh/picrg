//! Step 2: turn dots into words, using the two small sumoOCR models (see models/NOTICE).
//!
//! The detector finds where lines of text are, then the reader reads each line.
//! The steps around the models follow the sumoocr Python package, minus two parts:
//! its bias towards spaces, which suits documents but breaks `--flags` on screens, and
//! its check for pages that are sideways or upside down.

use crate::boxes::{self, Quad, distance};
use crate::engine::{Engine, Model};
use anyhow::Result;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};
use std::io::Cursor;

const DETECTOR: &[u8] = include_bytes!("../models/det.onnx");
const READER: &[u8] = include_bytes!("../models/rec.onnx");
/// The characters the reader knows. Its class 0 means "no character here".
const CHARACTERS: &str = include_str!("../models/characters.txt");

/// The reader expects lines exactly this tall.
const LINE_HEIGHT: usize = 40;
/// Longest image side given to the detector, and the limit used for small print.
const MAX_SIDE: f32 = 1280.0;
const MAX_SIDE_SMALL_PRINT: f32 = 2400.0;
const MAX_PIXELS: f32 = 6.0e6;
/// Lines the reader is less sure about than this are dropped as noise.
const MIN_CONFIDENCE: f32 = 0.85;

/// Everything read from one image.
pub struct Page {
    /// In reading order.
    pub lines: Vec<Line>,
    /// How many lines were dropped because the reader was not sure enough.
    pub unclear: usize,
}

/// A line of text and where it is, in pixels from the image's top-left corner.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Reads one image at a time and remembers nothing between them. To read several at
/// once, use one per thread.
pub struct Ocr {
    detector: Model,
    reader: Model,
    characters: Vec<char>,
}

impl Ocr {
    pub fn load(engine: &Engine, threads: usize) -> Result<Ocr> {
        Ok(Ocr {
            detector: engine.load(DETECTOR, threads)?,
            reader: engine.load(READER, threads)?,
            characters: CHARACTERS.chars().collect(),
        })
    }

    /// `file` is the image file's contents, still compressed.
    pub fn read(&mut self, file: &[u8]) -> Result<Page> {
        let image = open(file)?;
        let mut lines = Vec::new();
        let mut unclear = 0;
        for quad in self.find_lines(&image)? {
            let Some(crop) = cut_out(&image, &quad) else {
                continue;
            };
            let (text, confidence) = self.read_line(crop)?;
            let text = text.trim();
            if !text.is_empty() && confidence >= MIN_CONFIDENCE {
                lines.push((quad, text.to_string()));
            } else if text.chars().count() > 2 {
                unclear += 1; // Shorter ones are nearly always icons, not words.
            }
        }
        Ok(Page {
            lines: join_rows(lines),
            unclear,
        })
    }

    fn find_lines(&mut self, image: &RgbImage) -> Result<Vec<Quad>> {
        let long_side = image.width().max(image.height()) as f32;
        let scale = (MAX_SIDE / long_side).min(1.0);
        let quads = self.detect(image, scale)?;

        // Shrinking a big image can make small print unreadable: look again, larger.
        let mut heights: Vec<f32> = quads
            .iter()
            .map(|q| distance(q[0], q[1]).min(distance(q[0], q[3])) * scale)
            .filter(|h| *h >= 3.0)
            .collect();
        heights.sort_by(f32::total_cmp);
        let larger = (MAX_SIDE_SMALL_PRINT / long_side).min(1.0);
        if heights.len() >= 10 && heights[heights.len() / 2] < 13.0 && larger > scale * 1.25 {
            return self.detect(image, larger);
        }
        Ok(quads)
    }

    fn detect(&mut self, image: &RgbImage, scale: f32) -> Result<Vec<Quad>> {
        let (iw, ih) = (image.width() as f32, image.height() as f32);
        let scale = scale.min((MAX_PIXELS / (iw * ih)).sqrt());
        // The detector only accepts sides that are multiples of 32.
        let fit = |side: f32| ((side * scale / 32.0).round() as usize).max(1) * 32;
        let (w, h) = (fit(iw), fit(ih));
        let scores = self.detector.run([1, 3, h, w], shrink(image, w, h))?;

        let (sx, sy) = (iw / w as f32, ih / h as f32);
        let mut quads = boxes::find_boxes(&scores.values, w, h);
        for [x, y] in quads.iter_mut().flatten() {
            *x = (*x * sx).clamp(0.0, iw - 1.0);
            *y = (*y * sy).clamp(0.0, ih - 1.0);
        }
        quads.retain(|q| distance(q[0], q[1]) > 3.0 && distance(q[0], q[3]) > 3.0);
        Ok(quads)
    }

    /// Returns the text and how sure the reader is of it, from 0 to 1.
    fn read_line(&mut self, crop: Crop) -> Result<(String, f32)> {
        let shape = [1, 3, LINE_HEIGHT, crop.width];
        let scores = self.reader.run(shape, crop.pixels)?;
        Ok(decode(&scores.values, scores.group, &self.characters))
    }
}

/// Unpacks an image file, the right way up.
pub fn open(file: &[u8]) -> Result<RgbImage> {
    // Trust the file's contents over its extension: a .png is sometimes a JPEG.
    let mut decoder = ImageReader::new(Cursor::new(file))
        .with_guessed_format()?
        .into_decoder()?;
    // Phones often store photos sideways, with a note saying which way is up.
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgb8())
}

/// The reader slides along the line and scores every character at each step.
/// Take the best at each step, merge repeats ("ll" seen twice is one "l" unless a
/// "no character" step separates them), and drop the "no character" steps.
fn decode(scores: &[f32], classes: usize, characters: &[char]) -> (String, f32) {
    let mut text = String::new();
    let mut confidence = 0.0;
    let mut previous = 0;
    for step in scores.chunks_exact(classes) {
        let best = (0..classes)
            .max_by(|a, b| step[*a].total_cmp(&step[*b]))
            .unwrap_or(0);
        if best != 0 && best != previous {
            text.push(characters[best - 1]);
            confidence += step[best];
        }
        previous = best;
    }
    let count = text.chars().count().max(1);
    (text, confidence / count as f32)
}

/// Puts lines in reading order. Pieces of one row that sit close together are joined,
/// so a pattern can match across them; distant ones (columns) stay separate.
fn join_rows(mut pieces: Vec<(Quad, String)>) -> Vec<Line> {
    let middle = |q: &Quad| (q[0][1] + q[2][1]) / 2.0;
    let height = |q: &Quad| distance(q[0], q[3]);
    pieces.sort_by(|a, b| middle(&a.0).total_cmp(&middle(&b.0)));

    let mut lines = Vec::new();
    let mut rest = pieces.as_mut_slice();
    while let Some((first, _)) = rest.first() {
        let (row_middle, row_height) = (middle(first), height(first));
        let end = rest.partition_point(|(q, _)| middle(q) - row_middle <= row_height / 2.0);
        let (row, after) = rest.split_at_mut(end.max(1));
        row.sort_by(|a, b| a.0[0][0].total_cmp(&b.0[0][0]));
        for joined in row.chunk_by(|a, b| b.0[0][0] - a.0[1][0] < row_height) {
            let text: Vec<&str> = joined.iter().map(|(_, text)| text.as_str()).collect();
            let corners = || joined.iter().flat_map(|(quad, _)| quad);
            let low = |axis: usize| corners().map(|c| c[axis]).fold(f32::MAX, f32::min) as u32;
            let high = |axis: usize| corners().map(|c| c[axis]).fold(0.0, f32::max).ceil() as u32;
            let (x, y) = (low(0), low(1));
            let (width, height) = (high(0) - x, high(1) - y);
            lines.push(Line {
                text: text.join(" "),
                x,
                y,
                width,
                height,
            });
        }
        rest = after;
    }
    lines
}

/// Models take each colour as its own layer, blue first, scaled from 0..255 to -1..1.
fn to_model_range(value: f32) -> f32 {
    value / 127.5 - 1.0
}

/// Resizes the whole image for the detector.
fn shrink(image: &RgbImage, w: usize, h: usize) -> Vec<f32> {
    // For each output position: the two nearest input positions and how to mix them.
    let mix = |out: usize, input: u32| -> Vec<(usize, usize, f32)> {
        let last = input as usize - 1;
        let step = input as f32 / out as f32;
        (0..out)
            .map(|i| {
                let at = ((i as f32 + 0.5) * step - 0.5).clamp(0.0, last as f32);
                (at as usize, (at as usize + 1).min(last), at.fract())
            })
            .collect()
    };
    let (columns, rows) = (mix(w, image.width()), mix(h, image.height()));
    let raw = image.as_raw();
    let stride = image.width() as usize * 3;
    let mut out = vec![0.0; 3 * w * h];
    let (blue, rest) = out.split_at_mut(w * h);
    let (green, red) = rest.split_at_mut(w * h);
    for (y, &(y0, y1, fy)) in rows.iter().enumerate() {
        let (top, bottom) = (&raw[y0 * stride..][..stride], &raw[y1 * stride..][..stride]);
        for (x, &(x0, x1, fx)) in columns.iter().enumerate() {
            let sample = |channel: usize| {
                let across = |row: &[u8]| {
                    let (a, b) = (row[x0 * 3 + channel] as f32, row[x1 * 3 + channel] as f32);
                    a + (b - a) * fx
                };
                let (a, b) = (across(top), across(bottom));
                to_model_range(a + (b - a) * fy)
            };
            let i = y * w + x;
            (red[i], green[i], blue[i]) = (sample(0), sample(1), sample(2));
        }
    }
    out
}

struct Crop {
    width: usize,
    pixels: Vec<f32>,
}

/// Cuts one line out of the full-size image, straightened and `LINE_HEIGHT` tall.
fn cut_out(image: &RgbImage, quad: &Quad) -> Option<Crop> {
    let [tl, tr, br, bl] = *quad;
    // Taller than wide means text running up or down the page: turn it on its side.
    let sideways = distance(tl, bl) >= 1.5 * distance(tl, tr);
    let (origin, along, down) = if sideways { (tr, br, tl) } else { (tl, tr, bl) };
    let (length, thickness) = (distance(origin, along), distance(origin, down));
    if length < 2.0 || thickness < 2.0 {
        return None;
    }
    let zoom = LINE_HEIGHT as f32 / thickness;
    let text_width = ((length * zoom).round() as usize).max(2);
    // The reader wants a multiple of 8; the leftover stays 0, which is mid-grey.
    let width = text_width.next_multiple_of(8);
    let mut pixels = vec![0.0; 3 * LINE_HEIGHT * width];
    let mut put = |x: usize, y: usize, color: [f32; 3]| {
        for (c, value) in color.into_iter().enumerate() {
            let layer = 2 - c; // red, green, blue -> blue first
            pixels[(layer * LINE_HEIGHT + y) * width + x] = to_model_range(value.clamp(0.0, 255.0));
        }
    };

    // When shrinking, average several samples per pixel so thin strokes survive.
    let samples = if zoom < 0.75 {
        (1.0 / zoom).ceil() as usize
    } else {
        1
    };
    let level = !sideways && tl[1] == tr[1] && tl[0] == bl[0];
    if level {
        // Nearly every line on a screen. Rows and columns can be mixed separately,
        // which gives the same pixels for much less work.
        let columns = mix(tl[0], length, text_width, samples, image.width());
        let rows = mix(tl[1], thickness, LINE_HEIGHT, samples, image.height());
        cut_level(image, &columns, &rows, put);
    } else {
        let weight = 1.0 / (samples * samples) as f32;
        for y in 0..LINE_HEIGHT {
            for x in 0..text_width {
                let mut sum = [0.0; 3];
                for sy in 0..samples {
                    for sx in 0..samples {
                        let part = |i: usize, s: usize| i as f32 + s as f32 / samples as f32;
                        let s = part(x, sx) / text_width as f32;
                        let t = part(y, sy) / LINE_HEIGHT as f32;
                        let at = |axis: usize| {
                            origin[axis]
                                + s * (along[axis] - origin[axis])
                                + t * (down[axis] - origin[axis])
                        };
                        let color = if samples == 1 {
                            sharp_sample(image, at(0), at(1))
                        } else {
                            nearest_sample(image, at(0), at(1))
                        };
                        for c in 0..3 {
                            sum[c] += color[c] * weight;
                        }
                    }
                }
                put(x, y, sum);
            }
        }
    }
    // The reader learned from documents, so it reads dark text on a light background
    // best: light-on-dark `failed` can come out as `fatled`. Flip dark lines.
    let is_dark = pixels.iter().sum::<f32>() < 0.0;
    if is_dark {
        pixels.iter_mut().for_each(|value| *value = -*value);
    }
    Some(Crop { width, pixels })
}

/// Which input pixels make up one output pixel along one side: the first, then how much
/// of it and of each one after it.
type Mix = (usize, Vec<f32>);

/// Spreads `length` input pixels from `start` over `out` output pixels, sampling at the
/// same points as `sharp_sample` and `nearest_sample`.
fn mix(start: f32, length: f32, out: usize, samples: usize, limit: u32) -> Vec<Mix> {
    let last = limit as i32 - 1;
    let one = |i: usize| -> Mix {
        let mut parts = Vec::new();
        for s in 0..samples {
            let at = start + (i as f32 + s as f32 / samples as f32) / out as f32 * length;
            if samples > 1 {
                parts.push((at.round() as i32, 1.0 / samples as f32));
            } else {
                parts.extend((at.floor() as i32 - 1..).zip(sharp_weights(at - at.floor())));
            }
        }
        parts.iter_mut().for_each(|(p, _)| *p = (*p).clamp(0, last));
        let first = parts.iter().map(|(p, _)| *p).min().unwrap_or(0);
        let end = parts.iter().map(|(p, _)| *p).max().unwrap_or(0);
        let mut weights = vec![0.0; (end - first + 1) as usize];
        for (p, weight) in parts {
            weights[(p - first) as usize] += weight;
        }
        (first as usize, weights)
    };
    (0..out).map(one).collect()
}

fn cut_level(
    image: &RgbImage,
    columns: &[Mix],
    rows: &[Mix],
    mut put: impl FnMut(usize, usize, [f32; 3]),
) {
    let stride = image.width() as usize * 3;
    let first = rows.iter().map(|(at, _)| *at).min().unwrap_or(0);
    let end = rows.iter().map(|(at, w)| at + w.len()).max().unwrap_or(0);
    let mut narrow = Vec::with_capacity((end - first) * columns.len());
    for y in first..end {
        let row = &image.as_raw()[y * stride..][..stride];
        for (at, weights) in columns {
            let mut sum = [0.0; 3];
            for (pixel, weight) in row[at * 3..].chunks_exact(3).zip(weights) {
                for c in 0..3 {
                    sum[c] += pixel[c] as f32 * weight;
                }
            }
            narrow.push(sum);
        }
    }
    for (y, (at, weights)) in rows.iter().enumerate() {
        for x in 0..columns.len() {
            let mut sum = [0.0; 3];
            for (k, weight) in weights.iter().enumerate() {
                let pixel: [f32; 3] = narrow[(at - first + k) * columns.len() + x];
                for c in 0..3 {
                    sum[c] += pixel[c] * weight;
                }
            }
            put(x, y, sum);
        }
    }
}

fn pixel(image: &RgbImage, x: i32, y: i32) -> [f32; 3] {
    let x = x.clamp(0, image.width() as i32 - 1) as u32;
    let y = y.clamp(0, image.height() as i32 - 1) as u32;
    image.get_pixel(x, y).0.map(f32::from)
}

fn nearest_sample(image: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    pixel(image, x.round() as i32, y.round() as i32)
}

/// Bicubic sampling: how much of the 4 pixels around a point to use, keeping edges crisp
/// when small text is enlarged. Same curve as OpenCV's INTER_CUBIC.
fn sharp_weights(f: f32) -> [f32; 4] {
    const A: f32 = -0.75;
    let near = |d: f32| ((A + 2.0) * d - (A + 3.0)) * d * d + 1.0;
    let far = |d: f32| ((A * d - 5.0 * A) * d + 8.0 * A) * d - 4.0 * A;
    [far(1.0 + f), near(f), near(1.0 - f), far(2.0 - f)]
}

fn sharp_sample(image: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (wx, wy) = (sharp_weights(x - x.floor()), sharp_weights(y - y.floor()));
    let (x0, y0) = (x.floor() as i32 - 1, y.floor() as i32 - 1);
    let mut out = [0.0; 3];
    for (j, wy) in wy.into_iter().enumerate() {
        for (i, wx) in wx.into_iter().enumerate() {
            let color = pixel(image, x0 + i as i32, y0 + j as i32);
            for c in 0..3 {
                out[c] += color[c] * wx * wy;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_merges_repeats_but_keeps_double_letters() {
        // Classes: none, a, b, space. Steps: a a none a b space b
        let steps = [1, 1, 0, 1, 2, 3, 2];
        let scores: Vec<f32> = steps
            .iter()
            .flat_map(|s| (0..4).map(move |c| if c == *s { 0.97 } else { 0.01 }))
            .collect();
        let (text, confidence) = decode(&scores, 4, &['a', 'b', ' ']);
        assert_eq!(text, "aab b");
        assert!(confidence > 0.9);
    }

    #[test]
    fn the_quick_way_to_cut_gives_the_same_pixels() {
        let image = RgbImage::from_fn(200, 90, |x, y| {
            image::Rgb([(x * 7 + y * 13) as u8, (x * y) as u8, (x * 31) as u8])
        });
        // The last one hangs over the edge. Heights cover both enlarging and shrinking.
        for (x, y, w, h) in [
            (10.3, 5.6, 90.0, 21.4),
            (3.0, 2.2, 150.5, 80.0),
            (190.0, 60.0, 9.0, 29.0),
        ] {
            let level: Quad = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
            let mut tilted = level;
            tilted[1][1] += 1e-4; // Too little to matter, enough to take the slow way.
            let (quick, slow) = (
                cut_out(&image, &level).unwrap(),
                cut_out(&image, &tilted).unwrap(),
            );
            assert_eq!(quick.width, slow.width);
            let off = quick
                .pixels
                .iter()
                .zip(&slow.pixels)
                .map(|(a, b)| (a - b).abs());
            // Rounding to the nearest pixel may differ right on a boundary.
            let wrong = off.filter(|d| *d > 0.02).count();
            assert!(
                wrong * 50 < quick.pixels.len(),
                "{wrong} of {} at height {h}",
                quick.pixels.len()
            );
        }
    }

    #[test]
    fn close_pieces_join_and_columns_stay_apart() {
        let piece = |x: f32, y: f32, text: &str| {
            let quad = [[x, y], [x + 50.0, y], [x + 50.0, y + 20.0], [x, y + 20.0]];
            (quad, text.to_string())
        };
        let lines = vec![
            piece(0.0, 40.0, "below"),
            piece(60.0, 1.0, "world"),
            piece(300.0, 0.0, "column"),
            piece(0.0, 0.0, "hello"),
        ];
        let lines = join_rows(lines);
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["hello world", "column", "below"]);
        let hello = &lines[0];
        assert_eq!(
            (hello.x, hello.y, hello.width, hello.height),
            (0, 0, 110, 21)
        );
    }
}
