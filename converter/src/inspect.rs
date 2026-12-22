//! `diagnose` and `analyze` commands.

use crate::bitmap::{png_size, read_strikes};
use crate::convert::{cmap_records, read_cmap, FAMILY};
use crate::sfnt::{u16_at, Font, Result};
use rustybuzz::ttf_parser::name::{name_id, Name, Table};

/// One emoji from each recent Unicode release, to spot source fonts that are out of date.
const RECENT: [(u32, &str); 3] =
    [(0x1FAE8, "15.0 (shaking face)"), (0x1FAE9, "16.0 (face with bags under eyes)"), (0x1FAEF, "17.0 (fight cloud)")];

/// Gaps in the source font that conversion cannot fill. They stay visible after installing, because
/// the font replaces Segoe UI Emoji.
pub fn gaps(font: &Font) -> Result<Vec<String>> {
    let cmap = read_cmap(font)?;
    let mut out: Vec<String> = RECENT
        .iter()
        .filter(|(code, _)| !cmap.contains_key(code))
        .map(|(_, name)| format!("source font predates Unicode {name}; newer emoji will show as boxes"))
        .collect();
    if font.tables.contains_key(b"CBDT") && font.tables.contains_key(b"CBLC") {
        let strikes = read_strikes(font)?;
        let has_picture = |gid| strikes.iter().any(|s| s.glyphs.contains_key(gid));
        let blank: Vec<&str> = emojis::iter()
            .map(|e| e.as_str())
            .filter(|text| {
                let mut codes = text.chars().filter(|&c| c != '\u{FE0F}');
                let first = codes.next().and_then(|c| cmap.get(&(c as u32)));
                codes.next().is_none() && first.is_some_and(|gid| !has_picture(gid))
            })
            .collect();
        if !blank.is_empty() {
            out.push(format!("source font has no picture for {}; these will be blank", blank.join(" ")));
        }
    }
    Ok(out)
}

/// Lists everything that stops a font from working as the Windows emoji font.
pub fn problems(font: &Font) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if !font.tables.contains_key(b"glyf") && !font.tables.contains_key(b"CFF ") {
        out.push("no outline table (glyf): Windows GDI rejects the font, so Office and many desktop apps ignore it".into());
    }
    if font.flavor != font.windows_flavor() {
        out.push("wrong file type in the header: Windows GDI rejects the font, so Office and many desktop apps ignore it".into());
    }
    let is_family = |name: Name| name.name_id == name_id::FAMILY && name.to_string().as_deref() == Some(FAMILY);
    if !font.tables.get(b"name").and_then(|t| Table::parse(t)).is_some_and(|t| t.names.into_iter().any(is_family)) {
        out.push(format!("not named {FAMILY}: apps look for the emoji font by that name"));
    }
    if read_cmap(font).is_ok_and(|cmap| !cmap.contains_key(&('b' as u32))) {
        out.push("no letter b: Windows' older text system then draws every emoji as a box".into());
    }
    if font.tables.contains_key(b"morx") && !font.tables.contains_key(b"GSUB") {
        out.push("only Apple's sequence rules (morx): flags, skin tones and family emoji fall apart".into());
    }
    let records = cmap_records(font.table(b"cmap", 4)?)?;
    for (encoding, name) in [(1, "BMP"), (10, "full Unicode")] {
        if !records.iter().any(|r| (r.0, r.1) == (3, encoding)) {
            out.push(format!("no Windows {name} character map"));
        }
    }
    if !font.tables.contains_key(b"CBDT") || !font.tables.contains_key(b"CBLC") {
        if !font.tables.contains_key(b"COLR") {
            out.push("no colour glyphs that Windows can draw (CBDT/CBLC or COLR)".into());
        }
        return Ok(out);
    }
    let strikes = read_strikes(font)?;
    for strike in &strikes {
        if strike.image_formats.iter().any(|f| !(17..=19).contains(f)) {
            out.push(format!("strike {}: has bitmaps that are not PNG", strike.ppem));
        }
        let mut wrong = 0;
        for glyph in strike.glyphs.values() {
            let (width, height) = png_size(&glyph.png)?;
            wrong += ((width, height) != (glyph.metrics_size.0 as u32, glyph.metrics_size.1 as u32)) as usize;
        }
        if wrong > 0 {
            out.push(format!(
                "strike {}: {wrong} glyphs have metrics that don't match their image \
                 (made by emoji-win 1.x? convert the original font again)",
                strike.ppem
            ));
        }
    }
    if strikes.iter().map(|s| s.ppem).min().is_none_or(|ppem| ppem > 24) {
        out.push("no small bitmap strikes: emoji look jagged at text sizes".into());
    }
    Ok(out)
}

pub fn diagnose(font: &Font) -> Result<()> {
    let problems = problems(font)?;
    for problem in &problems {
        println!("- {problem}");
    }
    for gap in gaps(font)? {
        println!("- {gap}");
    }
    if problems.is_empty() {
        println!("No Windows compatibility problems found.");
    } else {
        println!("\n`emoji-win convert` fixes these, starting from the original font.");
    }
    Ok(())
}

pub fn analyze(font: &Font) -> Result<()> {
    println!("Tables:");
    for (tag, data) in &font.tables {
        println!("  {} {:>10} bytes", String::from_utf8_lossy(tag), data.len());
    }
    println!("Glyphs: {}", u16_at(font.table(b"maxp", 6)?, 4)?);
    println!("Units per em: {}", u16_at(font.table(b"head", 54)?, 18)?);
    println!("Characters: {}", read_cmap(font)?.len());
    let cmap = font.table(b"cmap", 4)?;
    for (platform, encoding, offset) in cmap_records(cmap)? {
        println!("  platform {platform}, encoding {encoding}, format {}", u16_at(cmap, offset)?);
    }
    if font.tables.contains_key(b"CBDT") && font.tables.contains_key(b"CBLC") {
        println!("Bitmap strikes:");
        for strike in read_strikes(font)? {
            println!("  {} ppem, {} glyphs, image formats {:?}", strike.ppem, strike.glyphs.len(), strike.image_formats);
        }
    }
    if let Some(os2) = font.tables.get(b"OS/2").filter(|t| t.len() >= 78) {
        let field = |offset| u16_at(os2, offset).unwrap() as i16;
        println!("Line metrics: ascender {}, descender {}, gap {}", field(68), field(70), field(72));
    }
    Ok(())
}
