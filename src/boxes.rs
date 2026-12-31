//! Turns the detector's output into boxes around lines of text.
//!
//! The detector gives every pixel a score: how likely it is to be text. Touching
//! high-scoring pixels form a blob, and each blob is one line (or part of one).
//! This follows sumoocr's `db_postprocess`; the constants are its defaults.

pub type Point = [f32; 2];

/// Corners in order: top-left, top-right, bottom-right, bottom-left.
pub type Quad = [Point; 4];

const TEXT_PIXEL: f32 = 0.3;
const TEXT_BOX: f32 = 0.4;
const MIN_SIDE: f32 = 3.0;
/// Blobs hug the middle of the letters, so boxes are grown to cover all of them.
const GROW: f32 = 1.6;

pub fn find_boxes(scores: &[f32], width: usize, height: usize) -> Vec<Quad> {
    // Mark text pixels, spreading each one right and down to bridge hairline gaps.
    let mut is_text = vec![false; width * height];
    for y in 0..height {
        for x in 0..width {
            if scores[y * width + x] > TEXT_PIXEL {
                let (right, below) = ((x + 1).min(width - 1), (y + 1).min(height - 1));
                for (x, y) in [(x, y), (right, y), (x, below), (right, below)] {
                    is_text[y * width + x] = true;
                }
            }
        }
    }

    let mut boxes = Vec::new();
    for start in 0..is_text.len() {
        if is_text[start] {
            let blob = take_blob(&mut is_text, width, height, start);
            boxes.extend(blob_to_box(&blob, scores, width, height));
        }
    }
    boxes
}

/// Collects the pixels touching `start` and clears them. Only each row's first and
/// last pixel matter for the outline, but keeping all of them is simpler.
fn take_blob(is_text: &mut [bool], width: usize, height: usize, start: usize) -> Vec<Point> {
    let mut blob = Vec::new();
    let mut todo = vec![start];
    is_text[start] = false;
    while let Some(i) = todo.pop() {
        let (x, y) = (i % width, i / width);
        blob.push([x as f32, y as f32]);
        for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let n = ny * width + nx;
                if is_text[n] {
                    is_text[n] = false;
                    todo.push(n);
                }
            }
        }
    }
    blob
}

fn blob_to_box(blob: &[Point], scores: &[f32], width: usize, height: usize) -> Option<Quad> {
    let rect = smallest_rect(&convex_hull(blob));
    if rect.w.min(rect.h) < MIN_SIDE || rect.mean_score(scores, width, height) < TEXT_BOX {
        return None;
    }
    let grow = rect.w * rect.h * GROW / (rect.w + rect.h);
    let grown = Rect {
        w: rect.w + grow,
        h: rect.h + grow,
        ..rect
    };
    (grown.w.min(grown.h) >= MIN_SIDE + 2.0).then(|| grown.corners())
}

/// A rectangle that may be tilted. `dir` is the unit direction of its `w` side.
struct Rect {
    center: Point,
    dir: Point,
    w: f32,
    h: f32,
}

impl Rect {
    fn corners(&self) -> Quad {
        let ([cx, cy], [ux, uy]) = (self.center, self.dir);
        let (w, h) = (self.w / 2.0, self.h / 2.0);
        let mut c = [(-w, -h), (w, -h), (w, h), (-w, h)]
            .map(|(s, t)| [cx + s * ux - t * uy, cy + s * uy + t * ux]);
        // Two leftmost corners first, then sort each side top to bottom.
        c.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let by_y = |a: Point, b: Point| if a[1] <= b[1] { (a, b) } else { (b, a) };
        let ((tl, bl), (tr, br)) = (by_y(c[0], c[1]), by_y(c[2], c[3]));
        [tl, tr, br, bl]
    }

    fn mean_score(&self, scores: &[f32], width: usize, height: usize) -> f32 {
        let corners = self.corners();
        let range = |axis: usize, limit: usize| {
            let values = corners.map(|c| c[axis]);
            let low = values
                .iter()
                .copied()
                .fold(f32::MAX, f32::min)
                .floor()
                .max(0.0);
            let high = values.iter().copied().fold(f32::MIN, f32::max).ceil();
            low as usize..=(high as usize).min(limit - 1)
        };
        let (mut sum, mut count) = (0.0, 0u32);
        for y in range(1, height) {
            for x in range(0, width) {
                let (dx, dy) = (x as f32 - self.center[0], y as f32 - self.center[1]);
                let along = (dx * self.dir[0] + dy * self.dir[1]).abs();
                let across = (dy * self.dir[0] - dx * self.dir[1]).abs();
                if along <= self.w / 2.0 + 0.01 && across <= self.h / 2.0 + 0.01 {
                    sum += scores[y * width + x];
                    count += 1;
                }
            }
        }
        sum / count.max(1) as f32
    }
}

/// The outline of the points, as if a rubber band were stretched around them.
fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |points: &mut dyn Iterator<Item = Point>| {
        let mut hull: Vec<Point> = Vec::new();
        for p in points {
            while let [.., a, b] = hull[..] {
                let turn = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                if turn > 0.0 {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        hull
    };
    let mut hull = half(&mut sorted.iter().copied());
    hull.extend(half(&mut sorted.iter().rev().copied()));
    hull
}

/// The smallest rectangle around the outline always lies along one of its edges,
/// so trying every edge finds it.
fn smallest_rect(hull: &[Point]) -> Rect {
    let mut best = Rect {
        center: [0.0; 2],
        dir: [1.0, 0.0],
        w: 0.0,
        h: 0.0,
    };
    let mut best_area = f32::MAX;
    for (i, a) in hull.iter().enumerate() {
        let b = hull[(i + 1) % hull.len()];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = dx.hypot(dy);
        if length == 0.0 {
            continue;
        }
        let (ux, uy) = (dx / length, dy / length);
        let (mut s0, mut s1, mut t0, mut t1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for [x, y] in hull {
            let (s, t) = (x * ux + y * uy, y * ux - x * uy);
            (s0, s1, t0, t1) = (s0.min(s), s1.max(s), t0.min(t), t1.max(t));
        }
        let (w, h) = (s1 - s0, t1 - t0);
        if w * h < best_area {
            best_area = w * h;
            let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
            best = Rect {
                center: [s * ux - t * uy, s * uy + t * ux],
                dir: [ux, uy],
                w,
                h,
            };
        }
    }
    best
}

pub fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scores(width: usize, height: usize, inside: impl Fn(f32, f32) -> bool) -> Vec<f32> {
        (0..width * height)
            .map(|i| {
                if inside((i % width) as f32, (i / width) as f32) {
                    0.9
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn finds_separate_lines_and_grows_them() {
        let map = scores(200, 100, |x, y| {
            (20.0..=120.0).contains(&x)
                && ((20.0..=29.0).contains(&y) || (60.0..=69.0).contains(&y))
        });
        let boxes = find_boxes(&map, 200, 100);
        assert_eq!(boxes.len(), 2);
        let [tl, _, br, _] = boxes[0];
        assert!(tl[0] < 20.0 && tl[1] < 20.0, "{tl:?}");
        assert!(br[0] > 120.0 && br[1] > 29.0 && br[1] < 60.0, "{br:?}");
    }

    #[test]
    fn follows_tilted_text() {
        // A 100 x 10 bar, tilted by about 11 degrees.
        let map = scores(200, 100, |x, y| {
            let (dx, dy) = (x - 100.0, y - 50.0);
            (dx * 0.98 + dy * 0.2).abs() <= 50.0 && (dy * 0.98 - dx * 0.2).abs() <= 5.0
        });
        let boxes = find_boxes(&map, 200, 100);
        assert_eq!(boxes.len(), 1);
        let [tl, tr, _, bl] = boxes[0];
        let slope = (tr[1] - tl[1]) / (tr[0] - tl[0]);
        assert!((slope - 0.204).abs() < 0.03, "slope {slope}");
        assert!(distance(tl, tr) > 4.0 * distance(tl, bl));
    }
}
