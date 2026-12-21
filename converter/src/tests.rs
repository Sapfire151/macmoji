use crate::bitmap::{decode, encode, png_size, read_strikes, Rgba};
use crate::convert::{convert, read_cmap};
use crate::inspect::problems;
use crate::sfnt::{put16, u16_at, Font};
use std::collections::BTreeMap;

fn be16(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn be32(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// A palette PNG of a red disc on transparency, the format Apple's glyphs come in.
fn disc_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_palette(vec![0, 0, 0, 200, 30, 30]);
    encoder.set_trns(vec![0, 255]);
    let inside = |i: u32| {
        let (x, y) = ((i % width) as f64 + 0.5, (i / width) as f64 + 0.5);
        let (cx, cy) = (width as f64 / 2.0, height as f64 / 2.0);
        ((x - cx).powi(2) + (y - cy).powi(2) < (cy * 0.9).powi(2)) as u8
    };
    let pixels: Vec<u8> = (0..width * height).map(inside).collect();
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    out
}

/// CBLC/CBDT holding `pngs` as glyphs 1.., in the given index and image format.
fn bitmap_tables(pngs: &[Vec<u8>], ppem: u8, index_format: u16, image_format: u16) -> (Vec<u8>, Vec<u8>) {
    let (width, height) = png_size(&pngs[0]).unwrap();
    let mut metrics = vec![height as u8, width as u8, 0, 100, width as u8, 0, 0, 0];
    let mut cbdt = be32(&[0x30000]);
    let mut offsets = vec![0u32];
    for png in pngs {
        match image_format {
            17 => cbdt.extend(&metrics[..5]),
            18 => cbdt.extend(&metrics),
            _ => {}
        }
        cbdt.extend(be32(&[png.len() as u32]));
        cbdt.extend(png);
        offsets.push(cbdt.len() as u32 - 4);
    }
    metrics.resize(8, 0);
    let last = pngs.len() as u16;
    let mut sub = be16(&[index_format, image_format]);
    sub.extend(be32(&[4]));
    match index_format {
        1 => sub.extend(be32(&offsets)),
        2 => {
            sub.extend(be32(&[offsets[1]]));
            sub.extend(&metrics);
        }
        3 => sub.extend(offsets.iter().flat_map(|&o| (o as u16).to_be_bytes())),
        4 => {
            sub.extend(be32(&[last as u32]));
            for (i, &offset) in offsets.iter().enumerate() {
                sub.extend(be16(&[i as u16 + 1, offset as u16]));
            }
        }
        _ => {
            sub.extend(be32(&[offsets[1]]));
            sub.extend(&metrics);
            sub.extend(be32(&[last as u32]));
            sub.extend(be16(&(1..=last).collect::<Vec<_>>()));
        }
    }
    let mut cblc = be32(&[0x30000, 1, 56, 8 + sub.len() as u32, 1, 0]);
    cblc.extend([0; 24]);
    cblc.extend(be16(&[1, last]));
    cblc.extend([ppem, ppem, 32, 1]);
    cblc.extend(be16(&[1, last]));
    cblc.extend(be32(&[8]));
    cblc.extend(sub);
    (cbdt, cblc)
}

/// A bitmap-only font like apple-emoji-ttf's Linux build: glyph 1 is U+263A, glyph 2 is U+1F600.
fn source_font(width: u32, height: u32, index_format: u16, image_format: u16) -> Vec<u8> {
    let pngs = vec![disc_png(width, height); 2];
    let (cbdt, cblc) = bitmap_tables(&pngs, 137, index_format, image_format);
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    put16(&mut head, 16, 11);
    put16(&mut head, 18, 2048);
    put16(&mut head, 46, 8);
    let mut hhea = vec![0; 36];
    hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
    put16(&mut hhea, 4, 1900);
    put16(&mut hhea, 34, 1);
    let mut cmap = be16(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend(be32(&[40, 0, 2, 0x263A, 0x263A, 1, 0x1F600, 0x1F600, 2]));
    let tables = [
        (b"CBDT", cbdt),
        (b"CBLC", cblc),
        (b"cmap", cmap),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", be16(&[2550, 0, 0, 0])),
        (b"maxp", be16(&[0, 0x5000, 3])),
    ];
    Font { flavor: 0x10000, tables: tables.into_iter().map(|(tag, data)| (*tag, data)).collect() }.write()
}

#[test]
fn converted_font_has_no_known_problems() {
    let source = source_font(160, 160, 1, 17);
    assert!(!problems(&Font::parse(&source).unwrap()).unwrap().is_empty());
    let font = Font::parse(&convert(&source, None).unwrap()).unwrap();
    assert_eq!(problems(&font).unwrap(), Vec::<String>::new());
    assert_eq!(read_cmap(&font).unwrap(), BTreeMap::from([(0x263A, 1), (0x1F600, 2)]));
    // glyphs 1 and 2 have an outline fallback, .notdef is empty
    let loca = &font.tables[b"loca"];
    assert_eq!(loca[..8], [0; 8]);
    assert_eq!(loca.len(), 16);
    assert!(font.tables[b"glyf"].len() > 100);
}

#[test]
fn small_strikes_are_smooth_and_the_largest_is_untouched() {
    let font = Font::parse(&convert(&source_font(160, 160, 1, 17), None).unwrap()).unwrap();
    let strikes = read_strikes(&font).unwrap();
    let ppems: Vec<u8> = strikes.iter().map(|s| s.ppem).collect();
    assert_eq!(ppems, [12, 14, 16, 20, 24, 32, 48, 64, 137]);
    assert_eq!(strikes[8].glyphs[&2].png, disc_png(160, 160));
    let small = decode(&strikes[2].glyphs[&2].png).unwrap();
    let soft = small.pixels.chunks(4).filter(|p| p[3] > 20 && p[3] < 235).count();
    assert!(soft > 10, "edges are not anti-aliased");
}

#[test]
fn keeps_the_aspect_ratio_of_wide_glyphs() {
    // Samsung and Noto glyphs are 136x128
    let font = Font::parse(&convert(&source_font(136, 128, 1, 17), None).unwrap()).unwrap();
    for strike in read_strikes(&font).unwrap() {
        let (width, height) = png_size(&strike.glyphs[&1].png).unwrap();
        assert!((width as f64 - height as f64 * 1.0625).abs() <= 1.0, "{width}x{height}");
    }
}

#[test]
fn reads_every_index_and_image_format() {
    for (index_format, image_format) in [(1, 17), (1, 18), (2, 19), (3, 17), (4, 18), (5, 19)] {
        let font = Font::parse(&source_font(40, 40, index_format, image_format)).unwrap();
        let strikes = read_strikes(&font).unwrap();
        assert_eq!(strikes[0].glyphs.len(), 2, "format {index_format}/{image_format}");
        assert_eq!(strikes[0].glyphs[&2].png, disc_png(40, 40));
        assert_eq!(strikes[0].glyphs[&2].metrics_size, (40, 40));
    }
}

#[test]
fn damaged_fonts_give_errors_not_panics() {
    let source = source_font(16, 16, 1, 17);
    // the last two bytes are only padding
    for len in 0..source.len() - 2 {
        assert!(convert(&source[..len], None).is_err());
    }
    for i in 0..source.len() {
        let mut damaged = source.clone();
        damaged[i] ^= 0xFF;
        let _ = convert(&damaged, None);
    }
}

#[test]
fn png_round_trip() {
    let image = Rgba { width: 2, height: 1, pixels: vec![1, 2, 3, 4, 250, 251, 252, 255] };
    assert_eq!(decode(&encode(&image)).unwrap().pixels, image.pixels);
}

#[test]
fn neighbouring_emoji_do_not_overlap() {
    let mut font = Font::parse(&source_font(160, 160, 1, 17)).unwrap();
    font.tables.insert(*b"hmtx", be16(&[2048, 0, 0, 0])); // narrower than the images
    let converted = Font::parse(&convert(&font.write(), None).unwrap()).unwrap();
    assert!(u16_at(&converted.tables[b"hmtx"], 4).unwrap() >= (2048.0 * crate::bitmap::IMAGE_EM) as u16);
}

/// A square with only its left half filled.
fn half_png(size: u32) -> Vec<u8> {
    let pixels = (0..size * size).flat_map(|i| if i % size < size / 2 { [0, 90, 200, 255] } else { [0; 4] });
    encode(&Rgba { width: size, height: size, pixels: pixels.collect() })
}

#[test]
fn borrows_missing_and_larger_pictures_but_not_redrawn_ones() {
    let with_pictures = |pngs: &[Vec<u8>], ppem| {
        let mut font = Font::parse(&source_font(160, 160, 1, 17)).unwrap();
        let (cbdt, cblc) = bitmap_tables(pngs, ppem, 1, 17);
        font.tables.extend([(*b"CBDT", cbdt), (*b"CBLC", cblc)]);
        font.write()
    };
    let largest = |new: &[u8], older: &[u8]| {
        let font = Font::parse(&convert(new, Some(older)).unwrap()).unwrap();
        read_strikes(&font).unwrap().pop().unwrap().glyphs
    };
    let older = with_pictures(&[disc_png(160, 160), half_png(160)], 137);

    let new = with_pictures(&[disc_png(96, 96)], 82); // glyph 2 has no picture
    let glyphs = largest(&new, &older);
    assert_eq!(glyphs[&1].png, disc_png(160, 160));
    assert_eq!(glyphs[&2].png, half_png(160));

    let new = with_pictures(&[half_png(96), half_png(96)], 82); // glyph 1 was redrawn
    let glyphs = largest(&new, &older);
    let first = decode(&glyphs[&1].png).unwrap();
    assert_eq!(first.pixels[(80 * 160 + 120) * 4 + 3], 0, "the older disc must not come back");
    assert_eq!(glyphs[&2].png, half_png(160));
}

#[test]
fn right_facing_emoji_are_mirrored() {
    let mut font = Font::parse(&source_font(160, 160, 1, 17)).unwrap();
    let (cbdt, cblc) = bitmap_tables(&[half_png(40), half_png(40)], 34, 1, 17);
    font.tables.extend([(*b"CBDT", cbdt), (*b"CBLC", cblc)]);
    let mut strikes = read_strikes(&font).unwrap();
    let glyph_for = |text: &str| match text {
        "\u{1F6B6}" => Some(1),
        "\u{1F6B6}\u{200D}\u{27A1}\u{FE0F}" => Some(2),
        _ => None,
    };
    for _ in 0..2 {
        crate::borrow::mirror_facing_right(&mut strikes, glyph_for).unwrap(); // twice: must not flip back
    }
    let alpha = |gid: u16, x: usize| decode(&strikes[0].glyphs[&gid].png).unwrap().pixels[x * 4 + 3];
    assert_eq!([alpha(1, 0), alpha(1, 39), alpha(2, 0), alpha(2, 39)], [255, 0, 0, 255]);
}

#[test]
fn gsub_ligatures_shape_across_subtables() {
    const LAST: u16 = 10_000;
    let mut font = Font::parse(&source_font(16, 16, 1, 17)).unwrap();
    put16(font.tables.get_mut(b"maxp").unwrap(), 4, LAST as i32 + 1);
    let cmap = font.tables.get_mut(b"cmap").unwrap();
    let end = cmap.len();
    put16(cmap, end - 2, LAST as i32); // U+1F600
    let mut ligatures = crate::shaping::Ligatures::from([
        (vec![1, 1], 3),
        (vec![1, 1, LAST], 4),
        (vec![LAST, 1], 5),
    ]);
    ligatures.extend((10..LAST).map(|gid| (vec![gid, 1], 6))); // too much for one subtable
    let gsub = crate::shaping::gsub_table(&ligatures);
    assert!(gsub.len() > 0x10000);
    font.tables.insert(*b"GSUB", gsub);
    let data = font.write();
    let face = rustybuzz::Face::from_slice(&data, 0).unwrap();
    for (text, expected) in [("\u{263A}\u{263A}", 3), ("\u{263A}\u{263A}\u{1F600}", 4), ("\u{1F600}\u{263A}", 5)] {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let glyphs: Vec<u32> = shaped.glyph_infos().iter().map(|i| i.glyph_id).collect();
        assert_eq!(glyphs, [expected]);
    }
}

/// Office and other desktop apps only see fonts that GDI accepts.
#[cfg(windows)]
#[test]
fn gdi_accepts_the_converted_font() {
    use std::ffi::c_void;
    #[link(name = "gdi32")]
    extern "system" {
        fn AddFontMemResourceEx(data: *const u8, len: u32, reserved: *mut c_void, count: *mut u32) -> *mut c_void;
        fn RemoveFontMemResourceEx(handle: *mut c_void) -> i32;
    }
    let loads = |data: &[u8]| {
        let mut count = 0;
        // SAFETY: the pointer and length describe `data`; GDI copies it before returning.
        unsafe {
            let handle = AddFontMemResourceEx(data.as_ptr(), data.len() as u32, std::ptr::null_mut(), &mut count);
            !handle.is_null() && RemoveFontMemResourceEx(handle) != 0
        }
    };
    let source = source_font(160, 160, 1, 17);
    assert!(!loads(&source), "the bitmap-only source is what Windows rejects");
    let converted = convert(&source, None).unwrap();
    assert_eq!(u16_at(&converted, 4).unwrap(), 12);
    assert!(loads(&converted));
}
