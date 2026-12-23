use crate::catalog::{read_words, skin_tones, Catalog, Item, Kind, Section};
use crate::keyboard::{message_for, BACKSPACE, TARGET};
use crate::view::{Content, Painter, Scene, HEIGHT, WIDTH};
use crate::window::TOGGLE;
use std::sync::atomic::Ordering::Relaxed;
use std::{env, fs, process};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn catalog(file: &str) -> Catalog {
    Catalog::new(|_| true, env::temp_dir().join(format!("macmoji-test-{}-{file}", process::id())))
}

fn first(catalog: &Catalog, query: &str) -> &'static str {
    catalog.search(query).first().map_or("", |section| section.items[0].text)
}

#[test]
fn finds_what_the_windows_panel_lacks() {
    let catalog = catalog("search");
    let has = |text: &str| catalog.sections().iter().any(|s| s.items.iter().any(|item| item.text == text));
    let letters = '\u{1F1E6}'..='\u{1F1FF}';
    let flags = letters.clone().flat_map(|a| letters.clone().map(move |b| format!("{a}{b}")));
    assert!(flags.filter(|flag| emojis::get(flag).is_some()).filter(|flag| has(flag)).count() >= 258);
    assert!(["🖕", "🏴󠁧󠁢󠁥󠁮󠁧󠁿", "🏴󠁧󠁢󠁳󠁣󠁴󠁿", "🏴󠁧󠁢󠁷󠁬󠁳󠁿"].iter().all(|text| has(text)));
    for (query, expected) in [("thai", "🇹🇭"), ("Middle finger", "🖕"), ("cat", "🐈"), ("face joy", "😂"), ("+1", "👍")] {
        assert_eq!(first(&catalog, query), expected, "{query}");
    }
    assert_eq!(first(&catalog, "table flip"), "(╯°□°)╯︵ ┻━┻");
    assert_eq!(first(&catalog, "em dash"), "—");
    assert!(catalog.search("no such thing").is_empty());
}

#[test]
fn remembers_recent_emoji_and_the_skin_tone() {
    let mut used = catalog("recent");
    let item = |text: &str| emojis::get(text).map(|e| Item { text: e.as_str(), name: e.name() }).unwrap();
    assert_eq!(skin_tones(item("👍")).unwrap().items.len(), 6);
    assert!(skin_tones(item("🐈")).is_none());
    for text in ["🐈", "👍🏽", "🐈"] {
        used.remember(item(text));
    }
    used.remember(Item { text: "(^_^)", name: "happy" }); // too wide
    let reopened = catalog("recent");
    let sections = reopened.sections();
    assert_eq!(sections[0].items.iter().map(|item| item.text).collect::<Vec<_>>(), ["🐈", "👍🏽"]);
    assert_eq!(first(&reopened, "waving hand"), "👋🏽");
    fs::remove_file(env::temp_dir().join(format!("macmoji-test-{}-recent", process::id()))).unwrap();
}

#[test]
fn reads_windows_search_words_and_survives_other_files() {
    let text = |text: &str| text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let entry = |emoji: u32, word: u32, count: i32| [emoji, word, count as u32].map(u32::to_le_bytes).concat();
    // One table entry, then "😀" at 0, "grin" at 6, an entry, "yay" at 28 and another entry.
    let data = [vec![1, 0, 0, 0, 9, 9, 9, 9], text("😀"), text("grin"), entry(0, 6, -2), text("yay"), entry(0, 28, -3)];
    let expected = [("😀", "grin"), ("😀", "yay")].map(|(a, b)| (a.to_string(), b.to_string()));
    assert_eq!(read_words(&data.concat()), expected);
    let data = data.concat();
    for i in 0..data.len() {
        let mut damaged = data.clone();
        damaged[i] ^= 0xFF;
        read_words(&damaged);
        read_words(&data[..i]);
    }
}

#[test]
fn arrow_keys_move_between_rows_of_different_widths() {
    let items = |count| vec![Item { text: "x", name: "x" }; count];
    let section = |kind, count| Section { title: "", icon: "", kind, items: items(count) };
    // 0-5 and 6-7 are rows of six, 8-9 is a row of two.
    let content = Content::new(&[section(Kind::Emoji, 8), section(Kind::Kaomoji, 2)]);
    let down = |from| content.next_row(from, 1.0);
    let up = |from| content.next_row(from, -1.0);
    assert_eq!([down(1), down(5), down(7), down(9)], [7, 7, 8, 9]);
    assert_eq!([up(9), up(7), up(1)], [7, 1, 1]);
    assert_eq!(content.cell_at(content.cells[9].area.left + 1.0, content.cells[9].area.top + 1.0), Some(9));
    assert_eq!(Content::default().next_row(0, 1.0), 0);
}

#[test]
fn takes_only_the_keys_meant_for_the_panel() {
    // SAFETY: a plain call.
    let front = unsafe { GetDesktopWindow() }; // stands in for the app in front
    let ask = |key: VIRTUAL_KEY, held: &[VIRTUAL_KEY]| {
        let event = KBDLLHOOKSTRUCT { vkCode: key.0 as u32, ..Default::default() };
        message_for(&event, false, front, |key| held.contains(&key)).map(|(message, _)| message)
    };
    assert_eq!(ask(VK_OEM_PERIOD, &[VK_LWIN]), Some(TOGGLE));
    for held in [&[][..], &[VK_LWIN, VK_SHIFT], &[VK_LWIN, VK_CONTROL], &[VK_LWIN, VK_MENU]] {
        assert_eq!(ask(VK_OEM_PERIOD, held), None, "with {held:?}");
    }
    assert_eq!([VK_A, VK_RETURN, VK_ESCAPE, VK_LWIN].map(|key| ask(key, &[])), [None; 4], "while closed");

    TARGET.store(front.0, Relaxed);
    assert_eq!([VK_A, VK_1, VK_SPACE].map(|key| ask(key, &[])), [Some(WM_CHAR); 3]);
    assert_eq!([VK_RETURN, VK_TAB, VK_DOWN].map(|key| ask(key, &[])), [Some(WM_KEYDOWN); 3]);
    assert_eq!([VK_F5, VK_DELETE, VK_SHIFT, VK_LWIN].map(|key| ask(key, &[])), [None; 4], "for the app");
    assert_eq!([ask(VK_C, &[VK_CONTROL]), ask(VK_TAB, &[VK_MENU]), ask(VK_D, &[VK_LWIN])], [None; 3]);
    assert_eq!(ask(VK_BACK, &[]), None, "takes back an emoji in the app");
    BACKSPACE.store(true, Relaxed);
    assert_eq!(ask(VK_BACK, &[]), Some(WM_KEYDOWN), "edits the search");
    assert_eq!(ask(VK_ESCAPE, &[]), Some(WM_KEYDOWN));
    assert_eq!(ask(VK_A, &[]), None, "Esc gives the keyboard back at once");
}

/// Draws the panel in memory. Returns its width and its pixels as blue, green, red and nothing.
pub fn draw(scene: &Scene, scale: f32) -> (usize, Vec<u8>) {
    let (width, height) = ((WIDTH * scale) as i32, (HEIGHT * scale) as i32);
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    // SAFETY: Windows allocates the bitmap with the size that is read, and all handles are released.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let before = SelectObject(dc, bitmap);
        Painter::new().unwrap().paint(dc, &RECT { left: 0, top: 0, right: width, bottom: height }, scene).unwrap();
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize).to_vec();
        SelectObject(dc, before);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(dc);
        (width as usize, pixels)
    }
}

#[test]
fn draws_emoji_in_colour() {
    let painter = Painter::new().unwrap();
    assert!(painter.can_draw("😀"));
    assert!(!painter.can_draw("😀😀"), "two pictures");
    assert!(!painter.can_draw("\u{10FFFF}"), "no such character");
    let content = Content::new(&catalog("draw").search("grinning face"));
    let scene = Scene { content: &content, tabs: &[], tab: None, query: "", selected: 1, scroll: 0.0, dark: true };
    let (width, pixels) = draw(&scene, 1.0);
    let area = content.cells[0].area;
    let (x, y) = ((area.left + area.right) as usize / 2, (area.top + area.bottom) as usize / 2 + 106);
    let [blue, _, red, _] = pixels[(y * width + x) * 4..][..4] else { unreachable!() };
    assert!(red > 200 && blue < 120, "expected a yellow face, got red {red} and blue {blue}");
}
