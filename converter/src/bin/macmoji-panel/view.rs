//! Where everything in the panel is, and how it is drawn.

use crate::catalog::{skin_tones, Item, Kind, Section};
use std::mem::ManuallyDrop;
use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{BOOL, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;

/// All sizes are for a screen at 100 %.
pub const WIDTH: f32 = 360.0;
pub const HEIGHT: f32 = 440.0;
/// The part that scrolls.
pub const LIST: D2D_RECT_F = D2D_RECT_F { left: 0.0, top: 106.0, right: WIDTH, bottom: HEIGHT - 32.0 };
const BAR: f32 = 30.0;
const CLOSE: f32 = WIDTH - 40.0;
const SEARCH: D2D_RECT_F = D2D_RECT_F { left: MARGIN, top: 32.0, right: WIDTH - MARGIN, bottom: 64.0 };
const TABS: f32 = 68.0;
const TITLE: f32 = 34.0;
const MARGIN: f32 = 12.0;

pub struct Cell {
    pub item: Item,
    kind: Kind,
    pub area: D2D_RECT_F,
}

/// The scrolling list. Positions count from its top.
#[derive(Default)]
pub struct Content {
    pub cells: Vec<Cell>,
    pub titles: Vec<(&'static str, f32)>,
    pub height: f32,
}

impl Content {
    pub fn new(sections: &[Section]) -> Content {
        let mut content = Content::default();
        for section in sections {
            let (columns, height) = match section.kind {
                Kind::Emoji => (6, 56.0),
                Kind::Kaomoji => (2, 40.0),
                Kind::Character => (8, 42.0),
            };
            content.titles.push((section.title, content.height));
            content.height += TITLE;
            let width = (WIDTH - 2.0 * MARGIN) / columns as f32;
            for (i, &item) in section.items.iter().enumerate() {
                let left = MARGIN + (i % columns) as f32 * width;
                let top = content.height + (i / columns) as f32 * height;
                let area = D2D_RECT_F { left, top, right: left + width, bottom: top + height };
                content.cells.push(Cell { item, kind: section.kind, area });
            }
            content.height += section.items.len().div_ceil(columns) as f32 * height;
        }
        content
    }

    pub fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        self.cells.iter().position(|c| x >= c.area.left && x < c.area.right && y >= c.area.top && y < c.area.bottom)
    }

    /// The closest cell above (-1) or below (1) another one.
    pub fn next_row(&self, from: usize, direction: f32) -> usize {
        let Some(start) = self.cells.get(from).map(|cell| cell.area) else { return from };
        let rows = |i: usize| (self.cells[i].area.top - start.top) * direction;
        let steps = |i: usize| rows(i) * WIDTH + (self.cells[i].area.left - start.left).abs();
        let others = (0..self.cells.len()).filter(|&i| rows(i) > 0.0);
        others.min_by(|&a, &b| steps(a).total_cmp(&steps(b))).unwrap_or(from)
    }
}

pub enum Place {
    Bar,
    Close,
    Tab(usize),
    List,
}

pub fn place(x: f32, y: f32, tabs: usize) -> Place {
    if y < BAR {
        if x < CLOSE { Place::Bar } else { Place::Close }
    } else if (TABS..LIST.top).contains(&y) {
        Place::Tab(((x - MARGIN).max(0.0) / tab_width(tabs)) as usize)
    } else if (LIST.top..LIST.bottom).contains(&y) {
        Place::List
    } else {
        Place::Bar
    }
}

fn tab_width(tabs: usize) -> f32 {
    (WIDTH - 2.0 * MARGIN) / tabs as f32
}

/// What the panel shows right now.
pub struct Scene<'a> {
    pub content: &'a Content,
    pub tabs: &'a [&'static str],
    pub tab: Option<usize>,
    pub query: &'a str,
    pub selected: usize,
    pub scroll: f32,
    pub dark: bool,
}

pub struct Painter {
    target: ID2D1DCRenderTarget,
    write: IDWriteFactory,
    analyzer: IDWriteTextAnalyzer,
    /// The installed emoji font.
    face: IDWriteFontFace,
    emoji: IDWriteTextFormat,
    kaomoji: IDWriteTextFormat,
    character: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    small_icon: IDWriteTextFormat,
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    small: IDWriteTextFormat,
}

const EMOJI_FONT: PCWSTR = w!("Segoe UI Emoji");
/// The pictures are a little larger than the font size.
const EMOJI_SIZE: f32 = 32.0 / 1.168;

impl Painter {
    pub fn new() -> Result<Painter> {
        // SAFETY: plain calls; every pointer is to a local that outlives its call.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            // The panel is small enough to draw without the graphics card, which saves the memory its
            // driver would take in a program that always runs.
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (mut fonts, mut index, mut found) = (None, 0, BOOL(0));
            write.GetSystemFontCollection(&mut fonts, false)?;
            let fonts: IDWriteFontCollection = fonts.unwrap();
            fonts.FindFamilyName(EMOJI_FONT, &mut index, &mut found)?;
            let (normal, bold) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
            let (upright, regular) = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            let face = fonts.GetFontFamily(index)?.GetFirstMatchingFont(normal, regular, upright)?.CreateFontFace()?;
            let format = |family, size, weight, alignment| -> Result<IDWriteTextFormat> {
                let format = write.CreateTextFormat(family, None, weight, upright, regular, size, w!("en-us"))?;
                format.SetTextAlignment(alignment)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                Ok(format)
            };
            let (left, center) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
            let (text, icons) = (w!("Segoe UI Variable Text"), w!("Segoe Fluent Icons"));
            Ok(Painter {
                emoji: format(EMOJI_FONT, EMOJI_SIZE, normal, center)?,
                kaomoji: format(text, 14.0, normal, center)?,
                character: format(text, 18.0, normal, center)?,
                icon: format(icons, 16.0, normal, center)?,
                small_icon: format(icons, 10.0, normal, center)?,
                title: format(text, 12.0, bold, left)?,
                body: format(text, 14.0, normal, left)?,
                small: format(text, 12.0, normal, left)?,
                analyzer: write.CreateTextAnalyzer()?,
                target,
                write,
                face,
            })
        }
    }

    fn width(&self, text: &str, format: &IDWriteTextFormat) -> Result<f32> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = DWRITE_TEXT_METRICS::default();
        // SAFETY: both pointers are to locals.
        unsafe { self.write.CreateTextLayout(&text, format, WIDTH, HEIGHT)?.GetMetrics(&mut size)? };
        Ok(size.widthIncludingTrailingWhitespace)
    }

    /// The number of the installed font's picture for this emoji. None if it takes more than one, as
    /// Windows writes a flag that it does not know as two letters.
    fn picture(&self, emoji: &str) -> Option<u16> {
        const MAX: usize = 64;
        let text: Vec<u16> = emoji.encode_utf16().collect();
        let (mut clusters, mut characters) = ([0; MAX], [DWRITE_SHAPING_TEXT_PROPERTIES::default(); MAX]);
        let (mut glyphs, mut shapes) = ([0; MAX], [DWRITE_SHAPING_GLYPH_PROPERTIES::default(); MAX]);
        let mut count = 0;
        // SAFETY: the buffers are as large as the call is told, and it fails if that is too small.
        unsafe {
            self.analyzer.GetGlyphs(
                PCWSTR(text.as_ptr()), text.len().min(MAX) as u32, &self.face, false, false,
                &DWRITE_SCRIPT_ANALYSIS::default(), None, None, None, None, 0, MAX as u32, clusters.as_mut_ptr(),
                characters.as_mut_ptr(), glyphs.as_mut_ptr(), shapes.as_mut_ptr(), &mut count,
            )
        }
        .ok()?;
        (count == 1 && glyphs[0] != 0).then_some(glyphs[0])
    }

    pub fn can_draw(&self, emoji: &str) -> bool {
        self.picture(emoji).is_some()
    }

    /// Draws one of the emoji font's pictures in the middle of an area.
    fn draw_picture(&self, picture: u16, area: &D2D_RECT_F) -> Result<()> {
        let (mut font, mut glyph) = (DWRITE_FONT_METRICS::default(), DWRITE_GLYPH_METRICS::default());
        // SAFETY: plain calls, with pointers to locals.
        unsafe {
            self.face.GetMetrics(&mut font);
            self.face.GetDesignGlyphMetrics(&picture, 1, &mut glyph, false)?;
            let size = |units: f32| units * EMOJI_SIZE / font.designUnitsPerEm as f32;
            let origin = D2D_POINT_2F {
                x: (area.left + area.right - size(glyph.advanceWidth as f32)) / 2.0,
                y: (area.top + area.bottom + size(font.ascent as f32 - font.descent as f32)) / 2.0,
            };
            let run = DWRITE_GLYPH_RUN {
                fontFace: ManuallyDrop::new(Some(self.face.clone())),
                fontEmSize: EMOJI_SIZE,
                glyphCount: 1,
                glyphIndices: &picture,
                ..Default::default()
            };
            let (natural, snap) = (DWRITE_MEASURING_MODE_NATURAL, D2D1_COLOR_BITMAP_GLYPH_SNAP_OPTION_DEFAULT);
            let context: ID2D1DeviceContext4 = self.target.cast()?;
            context.DrawColorBitmapGlyphRun(DWRITE_GLYPH_IMAGE_FORMATS_PNG, origin, &run, natural, snap);
            drop(ManuallyDrop::into_inner(run.fontFace));
        }
        Ok(())
    }

    pub fn paint(&self, dc: HDC, area: &RECT, scene: &Scene) -> Result<()> {
        let dpi = 96.0 * (area.right - area.left) as f32 / WIDTH;
        let target = &self.target;
        // SAFETY: `dc` is valid while this runs, and the other pointers are to locals.
        unsafe {
            target.BindDC(dc, area)?;
            target.SetDpi(dpi, dpi);
            target.BeginDraw();
            // The colours of the Windows panel.
            let (back, ink) = if scene.dark { (0.14, 1.0) } else { (0.95, 0.1) };
            let grey = |level, a| D2D1_COLOR_F { r: level, g: level, b: level, a };
            let brush = |alpha| target.CreateSolidColorBrush(&grey(ink, alpha), None);
            let (strong, dim, faint) = (brush(1.0)?, brush(0.65)?, brush(0.08)?);
            let write = |text: &str, format: &IDWriteTextFormat, area: D2D_RECT_F, brush: &ID2D1SolidColorBrush| {
                let text: Vec<u16> = text.encode_utf16().collect();
                let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP;
                target.DrawText(&text, format, &area, brush, options, DWRITE_MEASURING_MODE_NATURAL);
            };
            let rounded = |rect, radius| D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
            let area = |left, top, right, bottom| D2D_RECT_F { left, top, right, bottom };
            target.Clear(Some(&grey(back, 1.0)));

            target.FillRoundedRectangle(&rounded(area(WIDTH / 2.0 - 16.0, 11.0, WIDTH / 2.0 + 16.0, 15.0), 2.0), &dim);
            write("\u{E8BB}", &self.small_icon, area(CLOSE, 0.0, WIDTH, BAR), &strong);

            target.FillRoundedRectangle(&rounded(SEARCH, 4.0), &faint);
            target.FillRectangle(&area(SEARCH.left + 2.0, SEARCH.bottom - 1.5, SEARCH.right - 2.0, SEARCH.bottom), &dim);
            let line = area(SEARCH.left + 12.0, SEARCH.top, SEARCH.right - 36.0, SEARCH.bottom);
            let (shown, brush) = if scene.query.is_empty() { ("Search", &dim) } else { (scene.query, &strong) };
            write(shown, &self.body, line, brush);
            let end = (line.left + self.width(scene.query, &self.body)?).min(line.right);
            target.FillRectangle(&area(end - 1.0, SEARCH.top + 8.0, end, SEARCH.bottom - 8.0), &strong);
            write("\u{E721}", &self.icon, area(SEARCH.right - 36.0, SEARCH.top, SEARCH.right, SEARCH.bottom), &dim);

            let width = tab_width(scene.tabs.len());
            for (i, icon) in scene.tabs.iter().enumerate() {
                let left = MARGIN + i as f32 * width;
                let active = scene.tab == Some(i);
                write(icon, &self.icon, area(left, TABS, left + width, LIST.top), if active { &strong } else { &dim });
                if active {
                    let middle = left + width / 2.0;
                    let line = area(middle - 8.0, LIST.top - 5.0, middle + 8.0, LIST.top - 2.0);
                    target.FillRoundedRectangle(&rounded(line, 1.5), &strong);
                }
            }

            target.PushAxisAlignedClip(&LIST, D2D1_ANTIALIAS_MODE_ALIASED);
            let offset = LIST.top - scene.scroll;
            let visible = |top: f32, bottom: f32| bottom + offset > LIST.top && top + offset < LIST.bottom;
            for &(title, top) in scene.content.titles.iter().filter(|(_, top)| visible(*top, top + TITLE)) {
                write(title, &self.title, area(MARGIN + 4.0, top + offset, WIDTH, top + offset + TITLE), &strong);
            }
            for (i, cell) in scene.content.cells.iter().enumerate() {
                if !visible(cell.area.top, cell.area.bottom) {
                    continue;
                }
                let place = area(cell.area.left, cell.area.top + offset, cell.area.right, cell.area.bottom + offset);
                if i == scene.selected {
                    let frame = area(place.left + 2.0, place.top + 2.0, place.right - 2.0, place.bottom - 2.0);
                    target.FillRoundedRectangle(&rounded(frame, 5.0), &faint);
                    target.DrawRoundedRectangle(&rounded(frame, 5.0), &strong, 2.0, None);
                }
                let format = match cell.kind {
                    Kind::Emoji => &self.emoji,
                    Kind::Kaomoji => &self.kaomoji,
                    Kind::Character => &self.character,
                };
                // Written as text, the flags of England, Scotland and Wales would all be plain black.
                let flag = cell.item.text.ends_with('\u{E007F}').then(|| self.picture(cell.item.text)).flatten();
                match flag {
                    Some(picture) => self.draw_picture(picture, &place)?,
                    None => write(cell.item.text, format, place, &strong),
                }
            }
            if scene.content.cells.is_empty() {
                write("Nothing found", &self.body, area(MARGIN + 4.0, LIST.top, WIDTH, LIST.top + 48.0), &dim);
            }
            let shown = LIST.bottom - LIST.top;
            if scene.content.height > shown {
                let part = shown / scene.content.height;
                let top = LIST.top + scene.scroll * part;
                let bar = area(WIDTH - 6.0, top, WIDTH - 3.0, (top + shown * part).max(top + 24.0));
                target.FillRoundedRectangle(&rounded(bar, 1.5), &dim);
            }
            target.PopAxisAlignedClip();

            if let Some(cell) = scene.content.cells.get(scene.selected) {
                let hint = if skin_tones(cell.item).is_some() { "  ·  right-click for skin tones" } else { "" };
                let line = area(MARGIN + 4.0, LIST.bottom, WIDTH - MARGIN, HEIGHT);
                write(&format!("{}{hint}", cell.item.name), &self.small, line, &dim);
            }
            target.EndDraw(None, None)
        }
    }
}
