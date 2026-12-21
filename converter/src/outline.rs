//! Black-and-white outline fallback, for apps that cannot draw colour bitmaps.

use crate::bitmap::{resize, Placement, Rgba};
use crate::sfnt::Result;
use std::collections::BTreeMap;

/// Resolution the outlines are traced at.
const GRID: u32 = 64;

type Point = (i32, i32);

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
        TracedGlyph { data, points: points.len() as u16, contours: contours.len() as u16 }
    }
}
