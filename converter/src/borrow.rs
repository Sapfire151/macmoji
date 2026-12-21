//! Repairs pictures the source font lacks or has wrong, partly from an older Apple font.

use crate::bitmap::{decode, encode, png_size, read_strikes, resize, SourceGlyph, Strike};
use crate::convert::read_cmap;
use crate::sfnt::{Font, Result};
use crate::shaping::{all_emoji, picture_parts};
use rayon::prelude::*;
use std::collections::BTreeMap;

/// Pictures further apart than this are different drawings. The same drawing stays below 0.08 even
/// when Apple adjusted its shading; a changed skin tone or design is above it.
const SAME_DRAWING: f64 = 0.08;

const FACING_RIGHT: &str = "\u{200D}\u{27A1}\u{FE0F}";

/// apple-emoji-ttf drops Apple's "mirror this picture" flag, so its right-facing people face left.
pub fn mirror_facing_right(strikes: &mut [Strike], glyph_for: impl Fn(&str) -> Option<u16>) -> Result<()> {
    for text in all_emoji() {
        let Some(left) = text.strip_suffix(FACING_RIGHT) else { continue };
        let (Some(gid), Some(left)) = (glyph_for(text), glyph_for(left)) else { continue };
        let png = |strike: &Strike, gid| strike.glyphs.get(&gid).map(|g: &SourceGlyph| g.png.clone());
        let faces_left = |s: &Strike| png(s, gid).is_some() && png(s, gid) == png(s, left);
        if gid == left || !strikes.iter().any(faces_left) {
            continue;
        }
        for strike in strikes.iter_mut() {
            let Some(mut glyph) = strike.glyphs.get(&left).cloned() else { continue };
            let mut image = decode(&glyph.png)?;
            for row in image.pixels.chunks_exact_mut(image.width as usize * 4) {
                row.as_chunks_mut::<4>().0.reverse();
            }
            glyph.png = encode(&image);
            strike.glyphs.insert(gid, glyph);
        }
    }
    Ok(())
}

/// Finds pictures in `older` that `strikes` lacks, or has smaller. A picture Apple redrew since is
/// not taken. The result is an extra strike with the glyph ids of the font being converted.
pub fn borrow(older: &[u8], strikes: &[Strike], glyph_for: impl Fn(&str) -> Option<u16>) -> Result<Strike> {
    let font = Font::parse(older)?;
    let cmap = read_cmap(&font)?;
    let largest = |strikes: Vec<Strike>| strikes.into_iter().max_by_key(|s| s.ppem);
    let mut old = largest(read_strikes(&font)?).ok_or("the older font has no bitmap strikes")?;
    let face = rustybuzz::Face::from_slice(older, 0).ok_or("cannot read the older font")?;
    let new = strikes.iter().max_by_key(|s| s.ppem).ok_or("font has no bitmap strikes")?;

    let mut pairs: BTreeMap<u16, u16> = BTreeMap::new();
    for text in all_emoji() {
        // A missing first character would shape as .notdef or drop out, leaving a wrong picture.
        let known = text.chars().all(|c| c == '\u{FE0F}' || cmap.contains_key(&(c as u32)));
        if let (true, Some(gid), Some([old_gid])) =
            (known, glyph_for(text), picture_parts(&face, &old, text).as_deref())
        {
            pairs.insert(gid, *old_gid);
        }
    }
    let wanted: Vec<(u16, u16)> = pairs
        .into_par_iter()
        .map(|(gid, old_gid)| {
            let candidate = &old.glyphs[&old_gid];
            let take = match new.glyphs.get(&gid) {
                None => true,
                Some(current) => {
                    png_size(&candidate.png)?.1 > png_size(&current.png)?.1
                        && difference(current, candidate)? < SAME_DRAWING
                }
            };
            Ok(take.then_some((gid, old_gid)))
        })
        .filter_map(Result::transpose)
        .collect::<Result<_>>()?;
    old.glyphs = wanted.into_iter().map(|(gid, old_gid)| (gid, old.glyphs[&old_gid].clone())).collect();
    Ok(old)
}

/// Root mean square difference of two pictures at a common size: 0 is identical, 1 is opposite.
fn difference(a: &SourceGlyph, b: &SourceGlyph) -> Result<f64> {
    const SIZE: u32 = 48;
    let small = |glyph: &SourceGlyph| resize(&decode(&glyph.png)?, SIZE, SIZE);
    let (a, b) = (small(a)?, small(b)?);
    let mut sum = 0.0;
    for (a, b) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0) {
        // Hidden colours of transparent pixels must not count.
        let shown = |p: &[u8; 4], i: usize| p[i] as f64 * p[3] as f64 / 255.0;
        sum += (0..3).map(|i| (shown(a, i) - shown(b, i)).powi(2)).sum::<f64>();
        sum += (a[3] as f64 - b[3] as f64).powi(2);
    }
    Ok((sum / (SIZE * SIZE * 4) as f64).sqrt() / 255.0)
}
