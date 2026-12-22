//! Turns a CBDT/CBLC emoji font into a drop-in "Segoe UI Emoji".

use crate::bitmap::{build_strikes, read_strikes, write_strikes, Strike};
use crate::borrow::{borrow, mirror_facing_right};
use crate::outline::{draw_text, trace, TracedGlyph, TEXT};
use crate::sfnt::{bytes, put16, u16_at, u32_at, Font, Result};
use crate::shaping::{all_emoji, gsub_table, ligatures_from_morx, picture_parts, Ligatures};
use std::collections::{btree_map::Entry, BTreeMap};

pub const FAMILY: &str = "Segoe UI Emoji";

/// Segoe UI Emoji's own vertical metrics, per 2048 units: apps lay out lines with these.
const ASCENT: f64 = 1491.0 / 2048.0;
const DESCENT: f64 = -431.0 / 2048.0;
const LINE_GAP: f64 = 269.0 / 2048.0;
const WIN_ASCENT: f64 = 2210.0 / 2048.0;
const WIN_DESCENT: f64 = 514.0 / 2048.0;

/// `older` is an optional second font to take larger and missing pictures from.
pub fn convert(input: &[u8], older: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut font = Font::parse(input)?;
    if !font.tables.contains_key(b"CBDT") || !font.tables.contains_key(b"CBLC") {
        return Err("font has no CBDT/CBLC colour bitmaps. Apple's own sbix font must first be \
                    repackaged; use AppleColorEmoji-Linux.ttf from \
                    https://github.com/samuelngs/apple-emoji-ttf/releases"
            .into());
    }
    let upem = u16_at(font.table(b"head", 54)?, 18)? as f64;
    if !(16.0..=16384.0).contains(&upem) {
        return Err(format!("font has an invalid units per em value ({upem})"));
    }
    let mut glyph_count = u16_at(font.table(b"maxp", 6)?, 4)?;
    let metric_count = u16_at(font.table(b"hhea", 36)?, 34)?;
    let mut cmap = read_cmap(&font)?;
    let units = |em: f64| (em * upem).round() as i32;

    let mut strikes = read_strikes(&font)?;
    let old_count = glyph_count;
    // Windows ignores Apple's morx rules. Without GSUB, flags and skin tones fall apart.
    let mut ligatures = None;
    if font.tables.contains_key(b"morx") && !font.tables.contains_key(b"GSUB") {
        let found = ligatures_from_morx(input, &cmap, &mut strikes, &mut glyph_count)?;
        font.tables.insert(*b"GSUB", gsub_table(&found));
        font.tables.remove(b"morx");
        ligatures = Some(found);
    }
    let glyphs = emoji_glyphs(input, &cmap, &strikes, ligatures.as_ref())?;
    let glyph_for = |text: &str| glyphs.get(text).copied();
    if let Some(older) = older {
        let borrowed = borrow(older, &strikes, glyph_for).map_err(|e| format!("older font: {e}"))?;
        strikes.push(borrowed);
    }
    mirror_facing_right(&mut strikes, glyph_for)?; // after borrowing, to mirror the larger picture
    if let Entry::Vacant(b) = cmap.entry('b' as u32) {
        b.insert(glyph_count); // see `TEXT`
        glyph_count = glyph_count.checked_add(1).ok_or("font has too many glyphs")?;
    }
    if let Some(vmtx) = font.tables.get_mut(b"vmtx") {
        vmtx.resize(vmtx.len() + (glyph_count - old_count) as usize * 2, 0);
    }

    let hmtx = font.table(b"hmtx", (metric_count as usize * 4).max(4))?;
    let advance = |gid: u16| u16_at(hmtx, gid.min(metric_count.max(1) - 1) as usize * 4).unwrap_or(0);
    let (strikes, mut traced) = build_strikes(
        strikes,
        |gid| advance(gid) as f64 / upem,
        |_, image, place| Ok((units(place.advance) as u16, trace(image, place, upem)?)),
    )?;
    // Outlines the font came with do not cover added glyphs and borrowed pictures, so then all are made anew.
    // shortcut: that drops any other letters it had, copy its outlines over if such a font turns up.
    let has_outlines = font.tables.contains_key(b"glyf") || font.tables.contains_key(b"CFF ");
    let keep_outlines = has_outlines && older.is_none() && glyph_count == old_count;
    if !keep_outlines {
        for (c, lines) in TEXT {
            if let Some(&gid) = cmap.get(&(c as u32)) {
                traced.entry(gid).or_insert_with(|| draw_text(lines, upem));
            }
        }
    }
    let advances: Vec<u16> =
        (0..glyph_count).map(|gid| traced.get(&gid).map_or_else(|| advance(gid), |t| t.0)).collect();
    let mut bearings: Vec<u16> = (0..glyph_count).map(|gid| left_bearing(hmtx, metric_count, gid)).collect();
    let outlines: BTreeMap<u16, TracedGlyph> = traced.into_iter().map(|(gid, t)| (gid, t.1)).collect();
    let (cbdt, cblc) = write_strikes(&strikes, (ASCENT, DESCENT));
    font.tables.insert(*b"CBDT", cbdt);
    font.tables.insert(*b"CBLC", cblc);

    // Windows GDI refuses to load a font without outlines, which hides it from Office and others.
    if !keep_outlines {
        // The bearing has to equal the outline's left edge, or Windows shifts the glyph.
        for (gid, bearing) in bearings.iter_mut().enumerate() {
            *bearing = outlines.get(&(gid as u16)).map_or(0, |o| o.bounds[0] as u16);
        }
        add_outlines(&mut font, &advances, outlines);
    }
    font.flavor = font.windows_flavor();

    let cmap_table = write_cmap(&font, &cmap)?;
    font.tables.insert(*b"cmap", cmap_table);
    font.tables.insert(*b"name", name_table());
    font.tables.insert(*b"OS/2", os2_table(&advances, &cmap, units));

    let post = font.tables.entry(*b"post").or_default();
    post.resize(32, 0);
    post[..4].copy_from_slice(&0x0003_0000u32.to_be_bytes()); // no glyph names

    let hhea = font.tables.get_mut(b"hhea").unwrap();
    put16(hhea, 4, units(ASCENT));
    put16(hhea, 6, units(DESCENT));
    put16(hhea, 8, units(LINE_GAP));
    put16(hhea, 10, *advances.iter().max().unwrap_or(&0) as i32);
    put16(hhea, 34, glyph_count as i32);
    // One full (advance, left bearing) record per glyph.
    let hmtx = advances.iter().zip(&bearings).flat_map(|(a, b)| [a.to_be_bytes(), b.to_be_bytes()].concat()).collect();
    font.tables.insert(*b"hmtx", hmtx);
    put16(font.tables.get_mut(b"head").unwrap(), 44, 0); // macStyle: regular
    font.tables.remove(b"DSIG"); // the signature no longer matches
    Ok(font.write())
}

/// The glyph that draws each standard emoji in the converted font.
fn emoji_glyphs(
    input: &[u8],
    cmap: &BTreeMap<u32, u16>,
    strikes: &[Strike],
    ligatures: Option<&Ligatures>,
) -> Result<BTreeMap<&'static str, u16>> {
    let face = rustybuzz::Face::from_slice(input, 0).ok_or("cannot read the font's sequence rules")?;
    let strike = strikes.iter().max_by_key(|s| s.ppem).ok_or("font has no bitmap strikes")?;
    let find = |text: &str| {
        let mut plain = text.chars().filter(|&c| c != '\u{FE0F}');
        if let (Some(c), None) = (plain.next(), plain.next()) {
            return cmap.get(&(c as u32)).copied(); // also when the glyph has no picture
        }
        if let Some(ligatures) = ligatures {
            // A font that lacks U+FE0F only has the spelling without it.
            let used = |c: &char| *c != '\u{FE0F}' || cmap.contains_key(&0xFE0F);
            let components: Option<Vec<u16>> =
                text.chars().filter(used).map(|c| cmap.get(&(c as u32)).copied()).collect();
            return ligatures.get(&components?).copied();
        }
        match picture_parts(&face, strike, text)?[..] {
            [gid] => Some(gid),
            _ => None,
        }
    };
    Ok(all_emoji().filter_map(|text| Some((text, find(text)?))).collect())
}

/// Glyphs past `metric_count` share the last advance and only store a bearing.
fn left_bearing(hmtx: &[u8], metric_count: u16, gid: u16) -> u16 {
    let (gid, full) = (gid as usize, metric_count as usize);
    let offset = if gid < full { gid * 4 + 2 } else { full * 4 + (gid - full) * 2 };
    u16_at(hmtx, offset).unwrap_or(0)
}

/// `advances` has one entry per glyph.
fn add_outlines(font: &mut Font, advances: &[u16], mut outlines: BTreeMap<u16, TracedGlyph>) {
    // Hinting programs of the replaced outlines would need more than the new maxp allows.
    for tag in [b"CFF ", b"cvt ", b"fpgm", b"prep"] {
        font.tables.remove(tag);
    }
    let (mut glyf, mut loca) = (Vec::new(), Vec::new());
    let (mut max_points, mut max_contours) = (0, 0);
    let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    let mut right_bearing = i32::MAX;
    for (gid, &advance) in advances.iter().enumerate() {
        loca.extend((glyf.len() as u32).to_be_bytes());
        let Some(outline) = outlines.remove(&(gid as u16)).filter(|o| !o.data.is_empty()) else { continue };
        glyf.extend(outline.data);
        max_points = max_points.max(outline.points);
        max_contours = max_contours.max(outline.contours);
        let [left, bottom, right, top] = outline.bounds.map(i32::from);
        bounds = [bounds[0].min(left), bounds[1].min(bottom), bounds[2].max(right), bounds[3].max(top)];
        right_bearing = right_bearing.min(advance as i32 - right);
    }
    loca.extend((glyf.len() as u32).to_be_bytes());
    font.tables.insert(*b"glyf", glyf);
    font.tables.insert(*b"loca", loca);

    let mut maxp = vec![0; 32];
    maxp[..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    put16(&mut maxp, 4, advances.len() as i32);
    put16(&mut maxp, 6, max_points as i32);
    put16(&mut maxp, 8, max_contours as i32);
    put16(&mut maxp, 14, 2); // maxZones
    font.tables.insert(*b"maxp", maxp);

    let head = font.tables.get_mut(b"head").unwrap();
    for (i, edge) in bounds.into_iter().enumerate() {
        put16(head, 36 + i * 2, edge); // GDI cuts off whatever lies outside
    }
    put16(head, 50, 1); // long loca offsets
    put16(head, 52, 0);
    let hhea = font.tables.get_mut(b"hhea").unwrap();
    for (offset, extreme) in [(12, bounds[0]), (14, right_bearing), (16, bounds[2])] {
        put16(hhea, offset, extreme);
    }
}

/// Reads the font's widest Unicode character map.
pub fn read_cmap(font: &Font) -> Result<BTreeMap<u32, u16>> {
    let cmap = font.table(b"cmap", 4)?;
    let mut best = BTreeMap::new();
    for (platform, encoding, offset) in cmap_records(cmap)? {
        if !matches!((platform, encoding), (0, _) | (3, 1) | (3, 10)) {
            continue;
        }
        let mut map = BTreeMap::new();
        match u16_at(cmap, offset)? {
            4 => {
                let segments = u16_at(cmap, offset + 6)? as usize / 2;
                let field = |n: usize, i: usize| offset + 14 + n * segments * 2 + i * 2;
                for i in 0..segments {
                    let end = u16_at(cmap, field(0, i))?;
                    let start = u16_at(cmap, field(1, i) + 2)?;
                    let delta = u16_at(cmap, field(2, i) + 2)?;
                    let range_at = field(3, i) + 2;
                    let range = u16_at(cmap, range_at)? as usize;
                    for code in start..=end {
                        let mut gid = code;
                        if range != 0 {
                            // The 0xFFFF end marker may point past the table; treat it as unmapped.
                            gid = u16_at(cmap, range_at + range + (code - start) as usize * 2).unwrap_or(0);
                        }
                        if range == 0 || gid != 0 {
                            gid = gid.wrapping_add(delta);
                        }
                        if gid != 0 && code != 0xFFFF {
                            map.insert(code as u32, gid);
                        }
                    }
                }
            }
            12 => {
                for i in 0..u32_at(cmap, offset + 12)? as usize {
                    let group = bytes(cmap, offset + 16 + i * 12, 12)?;
                    let (start, end) = (u32_at(group, 0)?, u32_at(group, 4)?.min(0x10FFFF));
                    for code in start..=end {
                        let gid = u32_at(group, 8)?.wrapping_add(code - start) as u16;
                        if gid != 0 {
                            map.insert(code, gid);
                        }
                    }
                }
            }
            _ => {}
        }
        if map.len() > best.len() {
            best = map;
        }
    }
    if best.is_empty() {
        return Err("font has no usable Unicode character map".into());
    }
    Ok(best)
}

pub fn cmap_records(cmap: &[u8]) -> Result<Vec<(u16, u16, usize)>> {
    (0..u16_at(cmap, 2)? as usize)
        .map(|i| {
            let record = bytes(cmap, 4 + i * 8, 8)?;
            Ok((u16_at(record, 0)?, u16_at(record, 2)?, u32_at(record, 4)? as usize))
        })
        .collect()
}

/// Writes the subtables Segoe UI Emoji has: variation sequences, Windows BMP, Windows full Unicode.
fn write_cmap(font: &Font, map: &BTreeMap<u32, u16>) -> Result<Vec<u8>> {
    let mut subtables: Vec<(u16, u16, Vec<u8>)> = Vec::new();
    let old = font.table(b"cmap", 4)?;
    for (platform, encoding, offset) in cmap_records(old)? {
        if (platform, encoding) == (0, 5) && u16_at(old, offset)? == 14 {
            let len = u32_at(old, offset + 2)? as usize;
            subtables.push((0, 5, bytes(old, offset, len)?.to_vec()));
        }
    }

    let all: Vec<(u32, u16)> = map.iter().map(|(&code, &gid)| (code, gid)).collect();
    let consecutive = |a: &(u32, u16), b: &(u32, u16)| b.0 - a.0 == 1 && b.1.wrapping_sub(a.1) == 1;

    let bmp = &all[..all.partition_point(|&(code, _)| code < 0xFFFF)];
    // (start, end, delta) per segment, closed by the mandatory 0xFFFF segment
    let mut segments: Vec<(u16, u16, u16)> = bmp
        .chunk_by(consecutive)
        .map(|run| {
            let start = run[0].0 as u16;
            (start, run[run.len() - 1].0 as u16, run[0].1.wrapping_sub(start))
        })
        .collect();
    segments.push((0xFFFF, 0xFFFF, 1));
    let count = segments.len();
    let len = u16::try_from(16 + count * 8).map_err(|_| "too many BMP characters for a format 4 cmap")?;
    let log2 = count.ilog2() as u16;
    let search_range = 2u16 << log2;
    let count2 = count as u16 * 2;
    let mut format4: Vec<u16> = vec![4, len, 0, count2, search_range, log2, count2 - search_range];
    format4.extend(segments.iter().map(|s| s.1));
    format4.push(0);
    format4.extend(segments.iter().map(|s| s.0));
    format4.extend(segments.iter().map(|s| s.2));
    format4.extend(vec![0; count]);
    subtables.push((3, 1, format4.into_iter().flat_map(u16::to_be_bytes).collect()));

    let groups: Vec<&[(u32, u16)]> = all.chunk_by(consecutive).collect();
    let mut format12 = vec![12 << 16, 16 + groups.len() as u32 * 12, 0, groups.len() as u32];
    for run in groups {
        format12.extend([run[0].0, run[run.len() - 1].0, run[0].1 as u32]);
    }
    subtables.push((3, 10, format12.into_iter().flat_map(u32::to_be_bytes).collect()));

    let mut out = vec![0, 0];
    out.extend((subtables.len() as u16).to_be_bytes());
    let mut offset = 4 + subtables.len() * 8;
    for (platform, encoding, data) in &subtables {
        out.extend(platform.to_be_bytes());
        out.extend(encoding.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        offset += data.len();
    }
    out.extend(subtables.into_iter().flat_map(|(_, _, data)| data));
    Ok(out)
}

fn name_table() -> Vec<u8> {
    let names = [
        (1u16, FAMILY),
        (2, "Regular"),
        (3, "emoji-win:Segoe UI Emoji"),
        (4, FAMILY),
        (5, "Version 2.00"),
        (6, "SegoeUIEmoji"),
    ];
    let mut records = Vec::new();
    let mut strings: Vec<u8> = Vec::new();
    for (platform, encoding, language) in [(1u16, 0u16, 0u16), (3, 1, 0x409)] {
        for (id, text) in names {
            let data: Vec<u8> = match platform {
                1 => text.bytes().collect(),
                _ => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            };
            for value in [platform, encoding, language, id, data.len() as u16, strings.len() as u16] {
                records.extend(value.to_be_bytes());
            }
            strings.extend(data);
        }
    }
    let mut out = Vec::new();
    for value in [0, records.len() as u16 / 12, 6 + records.len() as u16] {
        out.extend(value.to_be_bytes());
    }
    out.extend(records);
    out.extend(strings);
    out
}

/// OS/2 version 4 with Segoe UI Emoji's values, scaled to the font's units per em.
fn os2_table(advances: &[u16], cmap: &BTreeMap<u32, u16>, units: impl Fn(f64) -> i32) -> Vec<u8> {
    let mut os2 = vec![0; 96];
    let widths = || advances.iter().filter(|&&a| a > 0).map(|&a| a as usize);
    put16(&mut os2, 0, 4);
    put16(&mut os2, 2, (widths().sum::<usize>() / widths().count().max(1)) as i32); // average width
    put16(&mut os2, 4, 400); // regular weight
    put16(&mut os2, 6, 5); // normal width
    put16(&mut os2, 8, 8); // editable embedding, so Office can save it in documents
    let scaled = [
        (10, 1434), // subscript and superscript size and offset
        (12, 1331),
        (16, 283),
        (18, 1434),
        (20, 1331),
        (24, 977),
        (26, 102), // strikeout
        (28, 530),
        (86, 1024), // x-height, cap height
        (88, 1434),
    ];
    for (offset, value) in scaled {
        put16(&mut os2, offset, units(value as f64 / 2048.0));
    }
    put16(&mut os2, 30, 0x0805);
    os2[32..42].copy_from_slice(&[2, 11, 5, 2, 4, 2, 4, 2, 2, 3]); // PANOSE
    for (offset, value) in [(42, 1u32), (46, 1 << 25), (50, 1 << 27)] {
        os2[offset..offset + 4].copy_from_slice(&value.to_be_bytes()); // Unicode ranges
    }
    os2[58..62].copy_from_slice(b"MS  ");
    put16(&mut os2, 62, 64); // fsSelection: REGULAR
    put16(&mut os2, 64, (*cmap.keys().next().unwrap()).min(0xFFFF) as i32);
    put16(&mut os2, 66, (*cmap.keys().last().unwrap()).min(0xFFFF) as i32);
    put16(&mut os2, 68, units(ASCENT));
    put16(&mut os2, 70, units(DESCENT));
    put16(&mut os2, 72, units(LINE_GAP));
    put16(&mut os2, 74, units(WIN_ASCENT));
    put16(&mut os2, 76, units(WIN_DESCENT));
    os2[78..82].copy_from_slice(&1u32.to_be_bytes()); // code page: Latin 1
    put16(&mut os2, 92, 32); // break character
    put16(&mut os2, 94, 10); // longest ligature context: a kiss with two skin tones
    os2
}
