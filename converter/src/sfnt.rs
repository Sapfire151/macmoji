//! Minimal sfnt (TrueType container) reader and writer.

use std::collections::BTreeMap;

pub type Result<T> = std::result::Result<T, String>;

pub struct Font {
    pub flavor: u32,
    pub tables: BTreeMap<[u8; 4], Vec<u8>>,
}

pub fn bytes(data: &[u8], offset: usize, len: usize) -> Result<&[u8]> {
    offset
        .checked_add(len)
        .and_then(|end| data.get(offset..end))
        .ok_or_else(|| format!("font data is truncated (need {len} bytes at offset {offset})"))
}

pub fn u16_at(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(bytes(data, offset, 2)?.try_into().unwrap()))
}

pub fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(bytes(data, offset, 4)?.try_into().unwrap()))
}

pub fn put16(data: &mut [u8], offset: usize, value: i32) {
    data[offset..offset + 2].copy_from_slice(&(value as u16).to_be_bytes());
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

impl Font {
    pub fn parse(data: &[u8]) -> Result<Font> {
        let flavor = u32_at(data, 0).map_err(|_| "not a font file")?;
        match &flavor.to_be_bytes() {
            b"ttcf" => {
                return Err("font collections (.ttc) are not supported; use a single .ttf such as \
                            AppleColorEmoji-Linux.ttf"
                    .into())
            }
            [0, 1, 0, 0] | b"true" | b"OTTO" => {}
            _ => return Err("not a TrueType font (.woff/.woff2 must be unpacked first)".into()),
        }
        let mut tables = BTreeMap::new();
        for i in 0..u16_at(data, 4)? as usize {
            let record = bytes(data, 12 + i * 16, 16)?;
            let offset = u32_at(record, 8)? as usize;
            let len = u32_at(record, 12)? as usize;
            tables.insert(record[..4].try_into().unwrap(), bytes(data, offset, len)?.to_vec());
        }
        Ok(Font { flavor, tables })
    }

    /// Returns a table that must exist and be at least `min_len` bytes long.
    pub fn table(&self, tag: &[u8; 4], min_len: usize) -> Result<&[u8]> {
        let name = String::from_utf8_lossy(tag);
        let table = self.tables.get(tag).ok_or_else(|| format!("font has no {name} table"))?;
        if table.len() < min_len {
            return Err(format!("{name} table is truncated"));
        }
        Ok(table)
    }

    /// The file type Windows GDI wants. It rejects Apple's "true", and "OTTO" without a CFF table.
    pub fn windows_flavor(&self) -> u32 {
        if self.tables.contains_key(b"CFF ") { u32::from_be_bytes(*b"OTTO") } else { 0x0001_0000 }
    }

    pub fn write(mut self) -> Vec<u8> {
        if let Some(head) = self.tables.get_mut(b"head") {
            head[8..12].fill(0); // checkSumAdjustment counts as zero while summing
        }
        let count = self.tables.len() as u16;
        let log2 = count.ilog2() as u16;
        let search_range = 16u16 << log2;
        let mut out = self.flavor.to_be_bytes().to_vec();
        for value in [count, search_range, log2, count * 16 - search_range] {
            out.extend(value.to_be_bytes());
        }
        let mut offset = 12 + self.tables.len() * 16;
        for (tag, table) in &self.tables {
            out.extend(tag);
            for value in [checksum(table), offset as u32, table.len() as u32] {
                out.extend(value.to_be_bytes());
            }
            offset += table.len().next_multiple_of(4);
        }
        let mut head_offset = None;
        for (tag, table) in &self.tables {
            if tag == b"head" {
                head_offset = Some(out.len());
            }
            out.extend(table);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        if let Some(head) = head_offset {
            let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
            out[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
        }
        out
    }
}
