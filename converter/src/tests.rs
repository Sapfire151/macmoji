use crate::bitmap::{decode, encode, png_size, read_strikes, Rgba};
use crate::convert::{convert, read_cmap};
use crate::inspect::problems;
use crate::sfnt::{put16, u16_at, u32_at, Font};
use crate::shaping::{gsub_table, Ligatures};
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

fn outline(font: &Font, gid: usize) -> &[u8] {
    let at = |i: usize| u32_at(&font.tables[b"loca"], i * 4).unwrap() as usize;
    &font.tables[b"glyf"][at(gid)..at(gid + 1)]
}

/// A format 12 character map. `map` has to be sorted.
fn cmap_table(map: &[(u32, u32)]) -> Vec<u8> {
    let mut cmap = be16(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend(be32(&[16 + map.len() as u32 * 12, 0, map.len() as u32]));
    cmap.extend(map.iter().flat_map(|&(code, gid)| be32(&[code, code, gid])));
    cmap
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
    let tables = [
        (b"CBDT", cbdt),
        (b"CBLC", cblc),
        (b"cmap", cmap_table(&[(0x263A, 1), (0x1F600, 2)])),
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
    assert_eq!(read_cmap(&font).unwrap(), BTreeMap::from([('b' as u32, 3), (0x263A, 1), (0x1F600, 2)]));
    // glyphs 1 to 3 have an outline fallback, .notdef is empty
    let loca = &font.tables[b"loca"];
    assert_eq!(loca[..8], [0; 8]);
    assert_eq!(loca.len(), 20);
    assert!(font.tables[b"glyf"].len() > 100);
}

#[test]
fn reports_fonts_that_windows_would_not_use() {
    let converted = convert(&source_font(40, 40, 1, 17), None).unwrap();
    type Damage = fn(&mut Font);
    let damage: [(&str, Damage); 3] = [
        ("wrong file type", |font| font.flavor = u32::from_be_bytes(*b"true")),
        ("not named", |font| font.tables.get_mut(b"name").unwrap().fill(0)),
        ("no letter b", |font| drop(font.tables.insert(*b"cmap", cmap_table(&[(0x1F600, 2)])))),
    ];
    for (expected, damage) in damage {
        let mut font = Font::parse(&converted).unwrap();
        damage(&mut font);
        assert!(problems(&font).unwrap().iter().any(|p| p.starts_with(expected)), "{expected}");
    }
}

#[test]
fn text_is_visible_and_inside_the_font_bounds() {
    let mut font = Font::parse(&source_font(160, 160, 1, 17)).unwrap();
    put16(font.tables.get_mut(b"maxp").unwrap(), 4, 5);
    let map = [(' ' as u32, 3), ('1' as u32, 4), (0x263A, 1), (0x1F600, 2)]; // 3 and 4 are blank
    font.tables.insert(*b"cmap", cmap_table(&map));
    let font = Font::parse(&convert(&font.write(), None).unwrap()).unwrap();
    let outline = |gid: usize| outline(&font, gid);
    let edges = |data: &[u8], offset: usize| [0, 2, 4, 6].map(|i| u16_at(data, offset + i).unwrap() as i16);
    let drawn: Vec<usize> = (0..6).filter(|&gid| !outline(gid).is_empty()).collect();
    assert_eq!(drawn, [1, 2, 4, 5], "both emoji, the 1 and the added b");
    let advance = |gid: usize| u16_at(&font.tables[b"hmtx"], gid * 4).unwrap();
    assert_eq!([advance(3), advance(4)], [561, 1104]);

    let bounds = edges(&font.tables[b"head"], 36);
    let extreme = |i: usize| drawn.iter().map(move |&gid| edges(outline(gid), 2)[i]);
    assert_eq!(bounds[..2], [extreme(0).min().unwrap(), extreme(1).min().unwrap()]);
    assert_eq!(bounds[2..], [extreme(2).max().unwrap(), extreme(3).max().unwrap()]);
}

#[test]
fn merged_pictures_get_outlines_and_pictures_from_the_older_font() {
    // No advance: a sequence's pictures overlap, as the halves of Apple's couples do.
    let font = |size, extra: (&[u8; 4], Vec<u8>)| {
        let mut font = Font::parse(&source_font(size, size, 1, 17)).unwrap();
        put16(font.tables.get_mut(b"maxp").unwrap(), 4, 4);
        let map = [(0x200D, 3), (0x1F308, 2), (0x1F3F3, 1)]; // rainbow flag, without U+FE0F
        font.tables.extend([(*b"cmap", cmap_table(&map)), (*b"hmtx", vec![0; 8]), (*extra.0, extra.1)]);
        font
    };
    let mut new = font(96, (b"morx", be32(&[0x20000, 0])));
    new.tables.extend([(*b"glyf", vec![0; 4]), (*b"loca", vec![0; 10])]); // blank outlines of its own
    let older = font(160, (b"GSUB", gsub_table(&Ligatures::from([(vec![1, 3, 2], 2)]))));
    let font = Font::parse(&convert(&new.write(), Some(&older.write())).unwrap()).unwrap();
    // 4 is the merged picture, 5 the letter b
    assert_eq!(u16_at(&font.tables[b"maxp"], 4).unwrap(), 6);
    assert_eq!(u16_at(&font.tables[b"hhea"], 34).unwrap(), 6);
    assert_eq!(font.tables[b"loca"].len(), 7 * 4);
    assert_eq!(read_strikes(&font).unwrap().pop().unwrap().glyphs[&4].png, disc_png(160, 160));
}

#[test]
fn a_font_that_is_in_place_already_is_left_alone() {
    let target = std::env::temp_dir().join(format!("emoji-win-test-{}", std::process::id()));
    let place = |data| crate::install::place(&target, data).unwrap();
    assert_eq!([place(b"one"), place(b"one"), place(b"two")], [true, false, true]);
    assert_eq!(std::fs::read(&target).unwrap(), b"two");
    std::fs::remove_file(&target).unwrap();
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
    // The first conversion gave the font outlines, but none for the picture borrowed now.
    let again = convert(&convert(&new, None).unwrap(), Some(&older)).unwrap();
    assert!(!outline(&Font::parse(&again).unwrap(), 2).is_empty());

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
    let mut ligatures = Ligatures::from([
        (vec![1, 1], 3),
        (vec![1, 1, LAST], 4),
        (vec![LAST, 1], 5),
    ]);
    ligatures.extend((10..LAST).map(|gid| (vec![gid, 1], 6))); // too much for one subtable
    let gsub = gsub_table(&ligatures);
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
    for flavor in [[0, 1, 0, 0], *b"true", *b"OTTO"] {
        let mut source = source_font(160, 160, 1, 17);
        source[..4].copy_from_slice(&flavor);
        assert!(!loads(&source), "the bitmap-only source is what Windows rejects");
        let converted = convert(&source, None).unwrap();
        assert_eq!(u16_at(&converted, 4).unwrap(), 12);
        assert!(loads(&converted));
    }
}

/// Uniscribe shapes the text of GDI apps. If it refuses the font, they show boxes.
#[cfg(windows)]
#[test]
fn uniscribe_accepts_the_converted_font_for_emoji() {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    type Handle = *mut c_void;
    #[link(name = "gdi32")]
    extern "system" {
        fn AddFontMemResourceEx(data: *const u8, len: u32, reserved: Handle, count: *mut u32) -> Handle;
        fn RemoveFontMemResourceEx(font: Handle) -> i32;
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn DeleteDC(dc: Handle) -> i32;
        fn CreateFontIndirectW(font: *const [u16; 46]) -> Handle;
        fn SelectObject(dc: Handle, object: Handle) -> Handle;
        fn DeleteObject(object: Handle) -> i32;
    }
    #[link(name = "usp10")]
    extern "system" {
        fn ScriptItemize(
            text: *const u16, len: i32, max: i32, control: Handle, state: Handle, items: *mut [i32; 2], count: *mut i32,
        ) -> i32;
        fn ScriptShape(
            dc: Handle, cache: *mut Handle, text: *const u16, len: i32, max: i32, analysis: *mut i32, glyphs: *mut u16,
            clusters: *mut u16, attributes: *mut u16, count: *mut i32,
        ) -> i32;
        fn ScriptFreeCache(cache: *mut Handle) -> i32;
    }
    // A name of its own, so that Windows cannot pick the installed Segoe UI Emoji instead.
    let named = |name: &str| name.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
    let (old, new) = (named("Segoe UI Emoji"), named("emoji-win test"));
    let mut font = Font::parse(&convert(&source_font(160, 160, 1, 17), None).unwrap()).unwrap();
    let table = font.tables.get_mut(b"name").unwrap();
    while let Some(at) = table.windows(old.len()).position(|w| w == old) {
        table[at..at + new.len()].copy_from_slice(&new);
    }
    let data = font.write();
    let mut logfont = [0u16; 46]; // LOGFONTW: 28 bytes of settings, then the name
    logfont[14..28].copy_from_slice(&"emoji-win test".encode_utf16().collect::<Vec<_>>());
    let text: Vec<u16> = "\u{1F600}".encode_utf16().collect();
    let (mut items, mut count, mut cache) = ([[0i32; 2]; 4], 0, null_mut());
    let (mut glyphs, mut clusters, mut attributes) = ([0u16; 8], [0u16; 8], [0u16; 8]);
    // SAFETY: every buffer is as large as the length passed with it, and all handles are released.
    let result = unsafe {
        let loaded = AddFontMemResourceEx(data.as_ptr(), data.len() as u32, null_mut(), &mut 0);
        let (dc, font) = (CreateCompatibleDC(null_mut()), CreateFontIndirectW(&logfont));
        let before = SelectObject(dc, font);
        assert_eq!(ScriptItemize(text.as_ptr(), 2, 3, null_mut(), null_mut(), items.as_mut_ptr(), &mut count), 0);
        let result = ScriptShape(
            dc, &mut cache, text.as_ptr(), 2, 8, &mut items[0][1], glyphs.as_mut_ptr(), clusters.as_mut_ptr(),
            attributes.as_mut_ptr(), &mut count,
        );
        ScriptFreeCache(&mut cache);
        SelectObject(dc, before);
        DeleteObject(font);
        DeleteDC(dc);
        RemoveFontMemResourceEx(loaded);
        result
    };
    assert_eq!((result, &glyphs[..count as usize]), (0, &[2][..]));
}
