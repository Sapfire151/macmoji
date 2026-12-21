//! Translates Apple's `morx` sequence rules (flags, skin tones, families) into the `GSUB` ligatures
//! Windows uses, by shaping every standard emoji sequence with the source font.

use crate::bitmap::{compose, Strike};
use crate::sfnt::Result;
use std::collections::BTreeMap;

/// Component glyphs -> ligature glyph.
pub type Ligatures = BTreeMap<Vec<u16>, u16>;

/// Finds the glyph for every standard sequence. Sequences the font draws as two overlapping halves
/// get a merged image under a new glyph id, counted up in `glyph_count`.
pub fn ligatures_from_morx(
    source: &[u8],
    cmap: &BTreeMap<u32, u16>,
    strikes: &mut [Strike],
    glyph_count: &mut u16,
) -> Result<Ligatures> {
    let face = rustybuzz::Face::from_slice(source, 0).ok_or("cannot read the font's sequence rules")?;
    let strike = strikes.iter_mut().max_by_key(|s| s.ppem).ok_or("font has no bitmap strikes")?;
    let mut merged: BTreeMap<Vec<u16>, u16> = BTreeMap::new();
    let mut ligatures = Ligatures::new();
    for text in all_emoji().flat_map(spellings) {
        let components: Option<Vec<u16>> = text.chars().map(|c| cmap.get(&(c as u32)).copied()).collect();
        let Some(components) = components.filter(|c| c.len() > 1) else { continue };
        let Some(parts) = picture_parts(&face, strike, &text) else { continue };
        let glyph = match parts[..] {
            [gid] => gid,
            [_, _] => match merged.get(&parts) {
                Some(&gid) => gid,
                None => {
                    let image = compose(&strike.glyphs[&parts[0]], &strike.glyphs[&parts[1]])?;
                    let gid = *glyph_count;
                    *glyph_count = gid.checked_add(1).ok_or("font has too many glyphs")?;
                    strike.glyphs.insert(gid, image);
                    merged.insert(parts, gid);
                    gid
                }
            },
            _ => continue, // the font has no single picture for this sequence
        };
        ligatures.insert(components, glyph);
    }
    Ok(ligatures)
}

/// Every standard emoji, with its skin tones.
pub fn all_emoji() -> impl Iterator<Item = &'static str> {
    emojis::iter()
        .flat_map(|e| e.skin_tones().map_or_else(|| vec![e], Iterator::collect))
        .map(|e| e.as_str())
}

/// The glyphs with a picture that `text` is drawn with. None if they sit side by side.
pub fn picture_parts(face: &rustybuzz::Face, strike: &Strike, text: &str) -> Option<Vec<u16>> {
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    let shaped = rustybuzz::shape(face, &[], buffer);
    let mut pen = 0;
    let mut parts = Vec::new();
    for (info, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let gid = info.glyph_id as u16;
        if strike.glyphs.contains_key(&gid) {
            if (pen + position.x_offset, position.y_offset) != (0, 0) {
                return None;
            }
            parts.push(gid);
        }
        pen += position.x_advance;
    }
    Some(parts)
}

/// The sequence with every combination of its optional U+FE0F selectors, as apps leave some out.
fn spellings(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for c in text.chars() {
        let without = if c == '\u{FE0F}' { out.clone() } else { Vec::new() };
        out.iter_mut().for_each(|s| s.push(c));
        out.extend(without);
    }
    out
}

/// Builds a GSUB table with one always-on (`ccmp`) ligature lookup.
pub fn gsub_table(ligatures: &Ligatures) -> Vec<u8> {
    let mut sets: BTreeMap<u16, Vec<(&[u16], u16)>> = BTreeMap::new();
    for (components, &glyph) in ligatures {
        sets.entry(components[0]).or_default().push((&components[1..], glyph));
    }
    // Offsets are 16-bit, so the sets are spread over several subtables.
    let mut subtables: Vec<Vec<(u16, Vec<u8>)>> = vec![Vec::new()];
    let mut size = 0;
    for (first, mut set) in sets {
        set.sort_by_key(|(rest, _)| std::cmp::Reverse(rest.len())); // longest match wins
        let mut table = (set.len() as u16).to_be_bytes().to_vec();
        let mut body = Vec::new();
        for (rest, glyph) in &set {
            table.extend(((2 + set.len() * 2 + body.len()) as u16).to_be_bytes());
            for value in [*glyph, rest.len() as u16 + 1].iter().chain(*rest) {
                body.extend(value.to_be_bytes());
            }
        }
        table.extend(body);
        size += table.len() + 6; // plus its offset and coverage entry
        if size > 60_000 {
            subtables.push(Vec::new());
            size = table.len() + 6;
        }
        subtables.last_mut().unwrap().push((first, table));
    }

    let mut out: Vec<u8> = Vec::new();
    let mut put = |values: &[u16]| out.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    put(&[1, 0, 10, 36, 50]); // version, then offsets of the script, feature and lookup lists
    let (dflt, latn, ccmp) = ([0x4446, 0x4C54], [0x6C61, 0x746E], [0x6363, 0x6D70]);
    put(&[2, dflt[0], dflt[1], 14, latn[0], latn[1], 14]); // both scripts share one entry
    put(&[4, 0, 0, 0xFFFF, 1, 0]); // default language: feature 0
    put(&[1, ccmp[0], ccmp[1], 8, 0, 1, 0]); // feature 0: lookup 0
    let count = subtables.len();
    put(&[1, 4, 7, 0, count as u16]); // one lookup of type 7, which allows 32-bit offsets
    put(&(0..count).map(|i| (6 + count * 2 + i * 8) as u16).collect::<Vec<_>>());
    let mut data = Vec::new();
    for (i, sets) in subtables.iter().enumerate() {
        put(&[1, 4]);
        let offset = ((count - i) * 8 + data.len()) as u32;
        put(&[(offset >> 16) as u16, offset as u16]);
        data.extend(ligature_subtable(sets));
    }
    out.extend(data);
    out
}

fn ligature_subtable(sets: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let count = sets.len();
    let coverage = 6 + count * 2;
    let mut values = vec![1, coverage as u16, count as u16];
    let mut offset = coverage + 4 + count * 2;
    for (_, set) in sets {
        values.push(offset as u16);
        offset += set.len();
    }
    values.extend([1, count as u16]);
    values.extend(sets.iter().map(|(first, _)| *first));
    let mut out: Vec<u8> = values.into_iter().flat_map(u16::to_be_bytes).collect();
    out.extend(sets.iter().flat_map(|(_, set)| set));
    out
}
