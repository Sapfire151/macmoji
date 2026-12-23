//! Everything the panel can type, the search through it, and what was used last.

use emojis::Group::{self, *};
use std::collections::HashMap;
use std::path::PathBuf;
use std::{env, fs};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub text: &'static str,
    pub name: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Emoji,
    Kaomoji,
    Character,
}

#[derive(Clone)]
pub struct Section {
    pub title: &'static str,
    /// From the Segoe Fluent Icons font.
    pub icon: &'static str,
    pub kind: Kind,
    pub items: Vec<Item>,
}

/// Grouped and with the icons of the Windows panel, plus the flags it lacks.
const EMOJI: [(&str, &str, &[Group]); 7] = [
    ("Smileys and animals", "\u{ED54}", &[SmileysAndEmotion, AnimalsAndNature]),
    ("People", "\u{ED53}", &[PeopleAndBody]),
    ("Celebrations and objects", "\u{ED55}", &[Activities, Objects]),
    ("Food", "\u{ED56}", &[FoodAndDrink]),
    ("Travel and places", "\u{ED57}", &[TravelAndPlaces]),
    ("Symbols", "\u{ED58}", &[Symbols]),
    ("Flags", "\u{E7C1}", &[Flags]),
];
const RECENT: usize = 18;

pub struct Catalog {
    sections: Vec<Section>,
    /// What search looks through: the name, then more words, each on its own line.
    words: HashMap<&'static str, String>,
    /// The skin tone in use, as its place in Unicode's order. 0 is yellow.
    tone: usize,
    recent: Vec<&'static str>,
    /// Remembers the tone and the recent emoji.
    file: PathBuf,
}

impl Catalog {
    /// `can_draw` leaves out emoji that are newer than the installed font.
    pub fn new(can_draw: impl Fn(&str) -> bool, file: PathBuf) -> Catalog {
        let mut words = HashMap::new();
        let mut sections = Vec::new();
        for (title, icon, groups) in EMOJI {
            let emoji = groups.iter().flat_map(|group| group.emojis()).filter(|e| can_draw(e.as_str()));
            let items = emoji.map(|e| {
                let shortcodes: String = e.shortcodes().map(|code| format!("{}\n", code.replace('_', " "))).collect();
                words.insert(e.as_str(), format!("{}\n{shortcodes}", e.name().to_lowercase()));
                Item { text: e.as_str(), name: e.name() }
            });
            sections.push(Section { title, icon, kind: Kind::Emoji, items: items.collect() });
        }
        let lists = [
            ("Kaomoji", "\u{ED59}", Kind::Kaomoji, include_str!("kaomoji.txt")),
            ("Special characters", "\u{E8C1}", Kind::Character, include_str!("characters.txt")),
        ];
        for (title, icon, kind, list) in lists {
            let items = list.lines().filter_map(|line| line.split_once('\t')).map(|(text, name)| Item { text, name });
            let items: Vec<Item> = items.collect();
            words.extend(items.iter().map(|item| (item.text, format!("{}\n", item.name))));
            sections.push(Section { title, icon, kind, items });
        }
        for (text, word) in windows_words() {
            if let Some(words) = words.get_mut(text.as_str()) {
                *words += &format!("{}\n", word.to_lowercase());
            }
        }
        let mut catalog = Catalog { sections, words, tone: 0, recent: Vec::new(), file };
        let saved = fs::read_to_string(&catalog.file).unwrap_or_default();
        let mut lines = saved.lines();
        catalog.tone = lines.next().and_then(|tone| tone.parse().ok()).unwrap_or(0);
        catalog.recent = lines.filter_map(|text| catalog.find(text)).map(|item| item.text).take(RECENT).collect();
        catalog
    }

    fn find(&self, text: &str) -> Option<Item> {
        let emoji = emojis::get(text).map(|e| Item { text: e.as_str(), name: e.name() });
        emoji.or_else(|| self.sections.iter().flat_map(|s| &s.items).find(|item| item.text == text).copied())
    }

    /// The emoji in the skin tone that was picked last.
    fn toned(&self, item: Item) -> Item {
        let toned = emojis::get(item.text).and_then(|e| e.skin_tones()?.nth(self.tone));
        toned.map_or(item, |e| Item { text: e.as_str(), name: e.name() })
    }

    pub fn sections(&self) -> Vec<Section> {
        let recent = self.recent.iter().filter_map(|text| self.find(text)).collect();
        let recent = Section { title: "Recently used", icon: "\u{ED5A}", kind: Kind::Emoji, items: recent };
        let mut sections = self.sections.clone();
        for item in sections.iter_mut().flat_map(|section| &mut section.items) {
            *item = self.toned(*item);
        }
        sections.insert(0, recent);
        sections.retain(|section| !section.items.is_empty());
        sections
    }

    /// What fits every word of the query, the best first.
    pub fn search(&self, query: &str) -> Vec<Section> {
        let query = query.trim().to_lowercase();
        let score = |item: &Item| {
            let words = &self.words[item.text];
            let ranks: Option<Vec<u32>> = query.split_whitespace().map(|word| rank(words, word)).collect();
            Some((words.lines().next() != Some(&query), ranks?.iter().sum::<u32>()))
        };
        let kinds = [("Emoji", Kind::Emoji), ("Kaomoji", Kind::Kaomoji), ("Special characters", Kind::Character)];
        let found = kinds.map(|(title, kind)| {
            let items = self.sections.iter().filter(|section| section.kind == kind).flat_map(|section| &section.items);
            let mut found: Vec<_> = items.filter_map(|item| Some((score(item)?, self.toned(*item)))).collect();
            found.sort_by_key(|(score, _)| *score);
            Section { title, icon: "", kind, items: found.into_iter().map(|(_, item)| item).collect() }
        });
        found.into_iter().filter(|section| !section.items.is_empty()).collect()
    }

    /// Remembers something that was typed, and its skin tone for the other emoji.
    pub fn remember(&mut self, item: Item) {
        let emoji = emojis::get(item.text);
        if emoji.is_none() && item.text.chars().count() > 1 {
            return; // kaomoji are too wide for the recent ones
        }
        if let Some(tone) = emoji.and_then(|e| e.skin_tone()).map(|tone| tone as usize).filter(|&tone| tone < 6) {
            self.tone = tone;
        }
        self.recent.retain(|&text| text != item.text);
        self.recent.insert(0, item.text);
        self.recent.truncate(RECENT);
        let _ = fs::write(&self.file, format!("{}\n{}\n", self.tone, self.recent.join("\n")));
    }
}

/// The other skin tones of an emoji, if it has any.
pub fn skin_tones(item: Item) -> Option<Section> {
    let tones = emojis::get(item.text)?.skin_tones()?;
    let items = tones.map(|e| Item { text: e.as_str(), name: e.name() }).collect();
    Some(Section { title: "Skin tones", icon: "", kind: Kind::Emoji, items })
}

/// How well something fits a word of the query: the lower, the better. `words` starts with its name.
fn rank(words: &str, word: &str) -> Option<u32> {
    let name = words.find('\n').unwrap_or(words.len());
    let between = |at: usize| words.as_bytes().get(at).is_none_or(|b| b.is_ascii() && !b.is_ascii_alphanumeric());
    let starts = words.match_indices(word).map(|(at, _)| at).filter(|&at| at == 0 || between(at - 1));
    starts.map(|at| 2 * u32::from(at > name) + u32::from(!between(at + word.len()))).min()
}

/// The search words of the Windows panel, in every language installed on this PC.
fn windows_words() -> Vec<(String, String)> {
    let windows = env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let files = |folder| fs::read_dir(folder).into_iter().flatten().flatten();
    files(windows.join("System32"))
        .filter(|folder| folder.file_name().to_string_lossy().contains('-')) // en-US and so on
        .flat_map(|folder| files(folder.path()))
        .filter(|file| file.file_name().to_string_lossy().starts_with("datamap."))
        .flat_map(|file| read_words(&fs::read(file.path()).unwrap_or_default()))
        .collect()
}

/// Reads pairs of an emoji and a word. Microsoft does not document this format, so if it ever changes
/// this finds nothing and search is left with the English names.
///
/// After a table come texts and, between them, entries of three numbers: where the emoji is, where
/// the word is, and a counter that runs down from -2.
pub fn read_words(data: &[u8]) -> Vec<(String, String)> {
    let number = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let text = |at: usize| -> Vec<u16> {
        let units = data.get(at..).unwrap_or_default().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        units.take_while(|&unit| unit != 0).collect()
    };
    let start = 4 + 4 * number(0).unwrap_or(0) as usize;
    let (mut pairs, mut at) = (Vec::new(), start);
    while let (Some(emoji), Some(word), Some(count)) = (number(at), number(at + 4), number(at + 8)) {
        if count == u32::MAX - 1 - pairs.len() as u32 {
            pairs.push([emoji, word].map(|offset| String::from_utf16_lossy(&text(start + offset as usize))).into());
            at += 12;
        } else {
            at += 2 * text(at).len() + 2;
        }
    }
    pairs
}
