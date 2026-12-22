//! CBDT/CBLC colour bitmaps: read the source strikes, resample, write Windows-friendly strikes.

use crate::sfnt::{bytes, u16_at, u32_at, Font, Result};
use fast_image_resize::{images::Image, FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use rayon::prelude::*;
use std::collections::BTreeMap;

/// Emoji image height in em. Apple draws a 160 px image at 137 ppem, which also makes the artwork
/// as large as Segoe UI Emoji's.
pub const IMAGE_EM: f64 = 160.0 / 137.0;
/// Vertical centre of Segoe UI Emoji's glyphs, in em above the baseline.
pub const CENTRE_EM: f64 = 722.0 / 2048.0;

/// DirectWrite takes the smallest strike >= the text size and shrinks it without mipmaps, so each
/// step stays near 1.5x. Common UI text sizes get an exact strike.
const PPEMS: [u32; 8] = [12, 14, 16, 20, 24, 32, 48, 64];
/// BearingY is an i8, which caps how far above the baseline a strike can start.
const MAX_PPEM: u32 = 137;

pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Strike {
    pub ppem: u8,
    pub image_formats: Vec<u16>,
    /// gid -> PNG glyph
    pub glyphs: BTreeMap<u16, SourceGlyph>,
}

#[derive(Clone)]
pub struct SourceGlyph {
    pub png: Vec<u8>,
    pub metrics_size: (u8, u8),
    bearing_y: i8,
}

pub struct Glyph {
    png: Vec<u8>,
    width: u8,
    height: u8,
    bearing_x: i8,
    bearing_y: i8,
    advance: u8,
}

pub struct OutStrike {
    pub ppem: u8,
    pub glyphs: BTreeMap<u16, Glyph>,
}

pub fn png_size(png: &[u8]) -> Result<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("bitmap glyph is not a PNG".into());
    }
    Ok((u32_at(png, 16)?, u32_at(png, 20)?))
}

pub fn decode(png: &[u8]) -> Result<Rgba> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    // Palette images must become real colours first: resampling palette indices gives jagged edges.
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| format!("bad PNG: {e}"))?;
    let size = reader.output_buffer_size().filter(|&size| size <= 1 << 28).ok_or("PNG is too large")?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).map_err(|e| format!("bad PNG: {e}"))?;
    pixels.truncate(info.buffer_size());
    if info.color_type == png::ColorType::GrayscaleAlpha {
        pixels = pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect();
    }
    Ok(Rgba { width: info.width, height: info.height, pixels })
}

pub fn encode(image: &Rgba) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("writing to memory");
    writer.write_image_data(&image.pixels).expect("writing to memory");
    writer.finish().expect("writing to memory");
    out
}

/// Draws `over` on top of `under`; both fill the same cell.
pub fn compose(under: &SourceGlyph, over: &SourceGlyph) -> Result<SourceGlyph> {
    let (mut image, top) = (decode(&under.png)?, decode(&over.png)?);
    if (image.width, image.height) != (top.width, top.height) {
        return Err("the halves of an emoji sequence differ in size".into());
    }
    for (a, b) in image.pixels.chunks_exact_mut(4).zip(top.pixels.chunks_exact(4)) {
        let over_alpha = b[3] as f64 / 255.0;
        let under_alpha = a[3] as f64 / 255.0 * (1.0 - over_alpha);
        let alpha = over_alpha + under_alpha;
        if alpha > 0.0 {
            for i in 0..3 {
                a[i] = ((b[i] as f64 * over_alpha + a[i] as f64 * under_alpha) / alpha).round() as u8;
            }
        }
        a[3] = (alpha * 255.0).round() as u8;
    }
    Ok(SourceGlyph { png: encode(&image), ..under.clone() })
}

/// Lanczos resampling with premultiplied alpha, so transparent pixels don't bleed into the edges.
pub fn resize(image: &Rgba, width: u32, height: u32) -> Result<Rgba> {
    let source = Image::from_vec_u8(image.width, image.height, image.pixels.clone(), PixelType::U8x4)
        .map_err(|e| e.to_string())?;
    let mut target = Image::new(width, height, PixelType::U8x4);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new().resize(&source, &mut target, &options).map_err(|e| e.to_string())?;
    Ok(Rgba { width, height, pixels: target.into_vec() })
}

/// Reads every strike. Glyphs in non-PNG formats are left out; `image_formats` lists what was seen.
pub fn read_strikes(font: &Font) -> Result<Vec<Strike>> {
    let cblc = font.table(b"CBLC", 8)?;
    let cbdt = font.table(b"CBDT", 4)?;
    let mut strikes = Vec::new();
    for i in 0..u32_at(cblc, 4)? as usize {
        let record = bytes(cblc, 8 + i * 48, 48)?;
        let array = u32_at(record, 0)? as usize;
        let mut strike = Strike { ppem: record[45], image_formats: Vec::new(), glyphs: BTreeMap::new() };
        for j in 0..u32_at(record, 8)? as usize {
            let entry = bytes(cblc, array + j * 8, 8)?;
            let (first, last) = (u16_at(entry, 0)?, u16_at(entry, 2)?);
            let sub = array + u32_at(entry, 4)? as usize;
            let image_format = u16_at(cblc, sub + 2)?;
            let base = u32_at(cblc, sub + 4)? as usize;
            if !strike.image_formats.contains(&image_format) {
                strike.image_formats.push(image_format);
            }
            let (locations, shared_metrics) = locate_glyphs(cblc, sub, first, last)?;
            for (gid, start, end) in locations {
                if end <= start {
                    continue; // glyph has no bitmap
                }
                let data = bytes(cbdt, base + start, end - start)?;
                // Small and big metrics start with the same height, width, bearingX, bearingY.
                let (metrics, header) = match image_format {
                    17 => (data, 5),
                    18 => (data, 8),
                    19 => (shared_metrics.ok_or("CBLC index has no metrics for format 19")?, 0),
                    _ => continue,
                };
                let metrics = bytes(metrics, 0, 4)?;
                let png = bytes(data, header + 4, u32_at(data, header)? as usize)?.to_vec();
                let metrics_size = (metrics[1], metrics[0]);
                strike.glyphs.insert(gid, SourceGlyph { png, metrics_size, bearing_y: metrics[3] as i8 });
            }
        }
        strikes.push(strike);
    }
    Ok(strikes)
}

type Locations<'a> = (Vec<(u16, usize, usize)>, Option<&'a [u8]>);

/// Resolves one index subtable to (gid, start, end) offsets into the subtable's image data.
fn locate_glyphs(cblc: &[u8], sub: usize, first: u16, last: u16) -> Result<Locations<'_>> {
    let mut out = Vec::new();
    let mut metrics = None;
    let body = sub + 8;
    let gids = (first..=last).enumerate();
    match u16_at(cblc, sub)? {
        1 => {
            for (i, gid) in gids {
                let start = u32_at(cblc, body + i * 4)? as usize;
                out.push((gid, start, u32_at(cblc, body + i * 4 + 4)? as usize));
            }
        }
        2 => {
            let size = u32_at(cblc, body)? as usize;
            metrics = Some(bytes(cblc, body + 4, 8)?);
            out.extend(gids.map(|(i, gid)| (gid, i * size, (i + 1) * size)));
        }
        3 => {
            for (i, gid) in gids {
                let start = u16_at(cblc, body + i * 2)? as usize;
                out.push((gid, start, u16_at(cblc, body + i * 2 + 2)? as usize));
            }
        }
        4 => {
            for i in 0..u32_at(cblc, body)? as usize {
                let pair = bytes(cblc, body + 4 + i * 4, 8)?;
                out.push((u16_at(pair, 0)?, u16_at(pair, 2)? as usize, u16_at(pair, 6)? as usize));
            }
        }
        5 => {
            let size = u32_at(cblc, body)? as usize;
            metrics = Some(bytes(cblc, body + 4, 8)?);
            for i in 0..u32_at(cblc, body + 12)? as usize {
                out.push((u16_at(cblc, body + 16 + i * 2)?, i * size, (i + 1) * size));
            }
        }
        other => return Err(format!("unknown CBLC index format {other}")),
    }
    Ok((out, metrics))
}

/// Builds the output strikes. `advance_em(gid)` is the glyph's advance width in em, and `visit`
/// receives each full-size decoded glyph with its placement, so the caller can derive outlines.
pub fn build_strikes<T: Send>(
    strikes: Vec<Strike>,
    advance_em: impl Fn(u16) -> f64 + Sync,
    visit: impl Fn(u16, &Rgba, Placement) -> Result<T> + Sync,
) -> Result<(Vec<OutStrike>, BTreeMap<u16, T>)> {
    // Take each glyph from the largest strike that has it.
    let mut sources: BTreeMap<u16, (SourceGlyph, StrikeInfo)> = BTreeMap::new();
    let mut infos = Vec::new();
    for strike in strikes {
        let mut info = StrikeInfo { height: 0, top: i8::MIN };
        for glyph in strike.glyphs.values() {
            info.height = info.height.max(png_size(&glyph.png)?.1);
            info.top = info.top.max(glyph.bearing_y);
        }
        infos.push((info, strike));
    }
    infos.sort_by_key(|(info, _)| info.height);
    let largest = infos.last().filter(|(info, _)| info.height > 0).ok_or("font has no PNG bitmaps")?.0;
    for (info, strike) in infos {
        sources.extend(strike.glyphs.into_iter().map(|(gid, glyph)| (gid, (glyph, info))));
    }

    let native_ppem = (largest.height as f64 / IMAGE_EM).round() as u32;
    let top_ppem = native_ppem.clamp(1, MAX_PPEM);
    let mut ppems: Vec<u32> = PPEMS.into_iter().filter(|p| p * 5 <= top_ppem * 4).collect();
    ppems.push(top_ppem);

    let glyphs: Vec<(u16, Vec<Glyph>, T)> = sources
        .into_par_iter()
        .map(|(gid, (source, info))| {
            let image = decode(&source.png).map_err(|e| format!("glyph {gid}: {e}"))?;
            let width = image.width as f64 / info.height as f64 * IMAGE_EM;
            let place = Placement {
                width,
                top: CENTRE_EM + IMAGE_EM / 2.0
                    - (info.top as f64 - source.bearing_y as f64) / info.height as f64 * IMAGE_EM,
                advance: advance_em(gid).max(width), // or neighbouring emoji would overlap
                px: IMAGE_EM / info.height as f64,
            };
            let mut out = Vec::new();
            for &ppem in &ppems {
                let scale = ppem as f64 * place.px;
                // The source's own resolution is copied byte for byte, never re-encoded.
                let verbatim = ppem == native_ppem && info.height == largest.height;
                let (width, height, png) = if verbatim {
                    (image.width, image.height, source.png.clone())
                } else {
                    let width = (image.width as f64 * scale).round().max(1.0) as u32;
                    let height = (image.height as f64 * scale).round().max(1.0) as u32;
                    (width, height, encode(&resize(&image, width, height)?))
                };
                let too_big = |_| format!("glyph {gid}: {width}x{height} bitmap is too large for CBDT");
                out.push(Glyph {
                    png,
                    width: u8::try_from(width).map_err(too_big)?,
                    height: u8::try_from(height).map_err(too_big)?,
                    bearing_x: (place.left() * ppem as f64).round().min(127.0) as i8,
                    bearing_y: (place.top * ppem as f64).round().clamp(-128.0, 127.0) as i8,
                    advance: (place.advance * ppem as f64).round().min(255.0) as u8,
                });
            }
            Ok((gid, out, visit(gid, &image, place)?))
        })
        .collect::<Result<_>>()?;

    let mut out: Vec<OutStrike> =
        ppems.iter().map(|&p| OutStrike { ppem: p as u8, glyphs: BTreeMap::new() }).collect();
    let mut visited = BTreeMap::new();
    for (gid, sizes, value) in glyphs {
        for (strike, glyph) in out.iter_mut().zip(sizes) {
            strike.glyphs.insert(gid, glyph);
        }
        visited.insert(gid, value);
    }
    Ok((out, visited))
}

#[derive(Clone, Copy)]
struct StrikeInfo {
    height: u32,
    top: i8,
}

/// Where a glyph image sits, in em.
#[derive(Clone, Copy)]
pub struct Placement {
    pub width: f64,
    pub top: f64,
    pub advance: f64,
    /// Size of one source pixel.
    pub px: f64,
}

impl Placement {
    pub fn left(&self) -> f64 {
        ((self.advance - self.width) / 2.0).max(0.0)
    }
}

/// Serialises strikes as CBDT/CBLC version 3 (index format 1, image format 17).
/// `line_em` is the font's (ascender, descender) in em.
pub fn write_strikes(strikes: &[OutStrike], line_em: (f64, f64)) -> (Vec<u8>, Vec<u8>) {
    let mut cbdt = 0x0003_0000u32.to_be_bytes().to_vec();
    let mut cblc = cbdt.clone();
    cblc.extend((strikes.len() as u32).to_be_bytes());
    let mut index = Vec::new();
    let index_base = 8 + strikes.len() * 48;

    for strike in strikes {
        let gids: Vec<u16> = strike.glyphs.keys().copied().collect();
        let runs: Vec<&[u16]> = gids.chunk_by(|a, b| b - a == 1).collect();
        let mut array = Vec::new();
        let mut subtables = Vec::new();
        for run in &runs {
            array.extend(run[0].to_be_bytes());
            array.extend(run[run.len() - 1].to_be_bytes());
            array.extend(((runs.len() * 8 + subtables.len()) as u32).to_be_bytes());
            let base = cbdt.len();
            subtables.extend([0, 1, 0, 17]);
            subtables.extend((base as u32).to_be_bytes());
            for gid in *run {
                let glyph = &strike.glyphs[gid];
                subtables.extend(((cbdt.len() - base) as u32).to_be_bytes());
                let (bx, by) = (glyph.bearing_x as u8, glyph.bearing_y as u8);
                cbdt.extend([glyph.height, glyph.width, bx, by, glyph.advance]);
                cbdt.extend((glyph.png.len() as u32).to_be_bytes());
                cbdt.extend(&glyph.png);
            }
            subtables.extend(((cbdt.len() - base) as u32).to_be_bytes());
        }

        for value in [index_base + index.len(), array.len() + subtables.len(), runs.len(), 0] {
            cblc.extend((value as u32).to_be_bytes());
        }
        let scale = |em: f64| (em * strike.ppem as f64).round() as i8 as u8;
        let width_max = strike.glyphs.values().map(|g| g.width).max().unwrap_or(0);
        for _direction in 0..2 {
            cblc.extend([scale(line_em.0), scale(line_em.1), width_max, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        cblc.extend(gids[0].to_be_bytes());
        cblc.extend(gids[gids.len() - 1].to_be_bytes());
        cblc.extend([strike.ppem, strike.ppem, 32, 1]);
        index.extend(array);
        index.extend(subtables);
    }
    cblc.extend(index);
    (cbdt, cblc)
}
