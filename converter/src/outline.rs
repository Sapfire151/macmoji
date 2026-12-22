//! Black-and-white outline fallback, for apps that cannot draw colour bitmaps.

use crate::bitmap::{resize, Placement, Rgba};
use crate::sfnt::Result;
use std::collections::BTreeMap;

/// Resolution the outlines are traced at.
const GRID: u32 = 64;

type Point = (i32, i32);

/// Characters that emoji fonts leave blank or out, though apps use the font for text typed next to emoji too.
/// Windows' older text system even draws every emoji as a box if the font has no "b".
/// Each is drawn as lines between points on a grid: "46" is column 4 of 0-4, row 6 of 0-6.
pub const TEXT: [(char, &str); 14] = [
    (' ', ""),
    ('#', "1016 3036 0242 0444"),
    ('*', "2226 0345 0543"),
    ('0', "103041453616050110"),
    ('1', "042620"),
    ('2', "05163645440040"),
    ('3', "05163645443313 334241301001"),
    ('4', "30360242"),
    ('5', "46060314344341301001"),
    ('6', "453616050110304143341403"),
    ('7', "064610"),
    ('8', "13040516364544331302011030414233"),
    ('9', "011030414536160503123243"),
    ('b', "0600 0110304143341403"),
];

/// Draws the `lines` of a `TEXT` character. Returns its advance width and outline.
pub fn draw_text(lines: &str, upem: f64) -> (u16, TracedGlyph) {
    /// The pen is an octagon, listed clockwise. All sizes are per 2048 units and follow Segoe UI Emoji.
    const PEN: [(f64, f64); 8] =
        [(-35.0, 85.0), (35.0, 85.0), (85.0, 35.0), (85.0, -35.0), (35.0, -85.0), (-35.0, -85.0), (-85.0, -35.0), (-85.0, 35.0)];
    let unit = upem / 2048.0;
    let mut contours = Vec::new();
    for line in lines.split(' ') {
        let at = |digit: u8| (digit - b'0') as f64 * 205.0;
        let points: Vec<(f64, f64)> = line.as_bytes().chunks(2).map(|p| (142.0 + at(p[0]), 85.0 + at(p[1]))).collect();
        for ends in points.windows(2) {
            let (a, b) = (ends[0], ends[1]);
            // Dragging the pen from a to b: its front half ends up at b, the rest stays at a.
            let drag = |&(x, y): &(f64, f64)| {
                let end = if x * (b.0 - a.0) + y * (b.1 - a.1) > 0.0 { b } else { a };
                (((end.0 + x) * unit).round() as i16, ((end.1 + y) * unit).round() as i16)
            };
            contours.push(PEN.iter().map(drag).collect());
        }
    }
    let advance = if lines.is_empty() { 561.0 } else { 1104.0 };
    ((advance * unit).round() as u16, TracedGlyph::new(&contours))
}

/// Traces an emoji's silhouette edge and dark details into a TrueType simple glyph.
pub fn trace(image: &Rgba, place: Placement, upem: f64) -> Result<TracedGlyph> {
    let scale = GRID as f64 / image.width.max(image.height) as f64;
    let width = (image.width as f64 * scale).round().max(1.0) as u32;
    let height = (image.height as f64 * scale).round().max(1.0) as u32;
    let small = resize(image, width, height)?;
    let unit = place.px / scale * upem;
    let (left, top) = (place.left() * upem, place.top * upem);
    let contours = contours(&small)
        .into_iter()
        .map(|c| {
            let to_units = |(x, y): Point| {
                ((left + x as f64 * unit).round() as i16, (top - y as f64 * unit).round() as i16)
            };
            c.into_iter().map(to_units).collect()
        })
        .collect::<Vec<Vec<(i16, i16)>>>();
    Ok(TracedGlyph::new(&contours))
}

/// Marks the pixels to draw: the silhouette's edge plus everything darker than mid-tone.
fn ink_mask(image: &Rgba) -> impl Fn(i32, i32) -> bool {
    let (width, height) = (image.width as i32, image.height as i32);
    let luma: Vec<Option<u32>> = image
        .pixels
        .chunks_exact(4)
        .map(|p| (p[3] >= 128).then(|| (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000))
        .collect();
    let darkest = luma.iter().flatten().min().copied().unwrap_or(0);
    let lightest = luma.iter().flatten().max().copied().unwrap_or(0);
    let middle = (darkest + lightest) / 2;
    move |x, y| {
        let at = |x: i32, y: i32| {
            let inside = x >= 0 && y >= 0 && x < width && y < height;
            if inside { luma[(y * width + x) as usize] } else { None }
        };
        let is_edge = || [(-2, 0), (2, 0), (0, -2), (0, 2)].iter().any(|(dx, dy)| at(x + dx, y + dy).is_none());
        at(x, y).is_some_and(|value| value < middle || is_edge())
    }
}

/// Closed contours around the ink pixels, clockwise on screen as TrueType wants filled areas.
fn contours(image: &Rgba) -> Vec<Vec<Point>> {
    let is_ink = ink_mask(image);
    let mut edges: BTreeMap<Point, Vec<Point>> = BTreeMap::new();
    for y in 0..image.height as i32 {
        for x in 0..image.width as i32 {
            if !is_ink(x, y) {
                continue;
            }
            for (neighbour, from, to) in [
                ((x, y - 1), (x, y), (x + 1, y)),
                ((x + 1, y), (x + 1, y), (x + 1, y + 1)),
                ((x, y + 1), (x + 1, y + 1), (x, y + 1)),
                ((x - 1, y), (x, y + 1), (x, y)),
            ] {
                if !is_ink(neighbour.0, neighbour.1) {
                    edges.entry(from).or_default().push(to);
                }
            }
        }
    }
    let mut out = Vec::new();
    while let Some((&start, _)) = edges.first_key_value() {
        let mut path = vec![start];
        loop {
            let from = path[path.len() - 1];
            // Every corner has as many edges in as out, so a walk always gets back to its start.
            let targets = edges.get_mut(&from).expect("contour is closed");
            let to = targets.pop().expect("empty entries are removed");
            if targets.is_empty() {
                edges.remove(&from);
            }
            if to == start {
                break;
            }
            path.push(to);
        }
        let n = path.len();
        let is_corner = |i: usize| {
            let (a, b) = (path[(i + n - 1) % n], path[(i + 1) % n]);
            a.0 != b.0 && a.1 != b.1
        };
        out.push((0..n).filter(|&i| is_corner(i)).map(|i| path[i]).collect());
    }
    out
}

#[derive(Default)]
pub struct TracedGlyph {
    /// `glyf` entry, padded to 4 bytes; empty when there is nothing to draw.
    pub data: Vec<u8>,
    /// Left, bottom, right and top edge.
    pub bounds: [i16; 4],
    pub points: u16,
    pub contours: u16,
}

impl TracedGlyph {
    fn new(contours: &[Vec<(i16, i16)>]) -> TracedGlyph {
        let points: Vec<(i16, i16)> = contours.iter().flatten().copied().collect();
        if points.is_empty() {
            return TracedGlyph::default();
        }
        let xs = || points.iter().map(|p| p.0);
        let ys = || points.iter().map(|p| p.1);
        let mut data = Vec::new();
        let bounds = [xs().min(), ys().min(), xs().max(), ys().max()].map(Option::unwrap);
        for value in [contours.len() as i16].into_iter().chain(bounds) {
            data.extend(value.to_be_bytes());
        }
        let mut end = 0;
        for contour in contours {
            end += contour.len() as u16;
            data.extend((end - 1).to_be_bytes());
        }
        data.extend([0, 0]); // no instructions
        let (mut flags, mut dxs, mut dys) = (Vec::new(), Vec::new(), Vec::new());
        let mut previous = (0, 0);
        for &(x, y) in &points {
            let mut flag = 0x01; // on curve
            for (delta, same_bit, out) in
                [(x.wrapping_sub(previous.0), 0x10, &mut dxs), (y.wrapping_sub(previous.1), 0x20, &mut dys)]
            {
                if delta == 0 {
                    flag |= same_bit;
                } else {
                    out.extend(delta.to_be_bytes());
                }
            }
            flags.push(flag);
            previous = (x, y);
        }
        data.extend(flags);
        data.extend(dxs);
        data.extend(dys);
        data.resize(data.len().next_multiple_of(4), 0);
        TracedGlyph { data, bounds, points: points.len() as u16, contours: contours.len() as u16 }
    }
}
