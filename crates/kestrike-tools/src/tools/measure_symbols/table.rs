//! `defined` includes untyped labels among the defined symbols it returns.

use std::borrow::Cow;
use std::ops::Range;

use crate::scan_barriers::{Header, SHF_EXECINSTR, SHT_PROGBITS, SHT_SYMTAB, STT_FUNC};

const STT_NOTYPE: u8 = 0;
const STT_GNU_IFUNC: u8 = 10;
const SHT_STRTAB: u32 = 3;
const SHN_LORESERVE: u16 = 0xFF00;
const ROW: usize = 24;

/// One defined function row: its name, and whether it is an `STT_FUNC` row whose section index is
/// below both `SHN_LORESERVE` and the count of headers.
pub(super) struct Row<'i> {
    name: Cow<'i, str>,
    placed: bool,
}

impl Row<'_> {
    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn placed(&self) -> bool {
        self.placed
    }
}

/// `defined` includes untyped labels among the defined symbols it returns.
///
/// # Errors
///
/// `defined` reports the first error it meets: zero or several `SHT_SYMTAB` headers, a `link`
/// outside `headers`, a symbol or string table ending past `image`, a row's name with no NUL byte
/// ahead of the end of the string table, and name scans that would read more bytes than `image`
/// holds.
pub(super) fn defined<'i>(image: &'i [u8], headers: &[Header]) -> Result<Vec<Row<'i>>, String> {
    let tables: Vec<&Header> = (headers.iter())
        .filter(|header| header.kind() == SHT_SYMTAB)
        .collect();
    let [table] = tables[..] else {
        return Err(format!("{} symbol tables, not one", tables.len()));
    };
    let strings = headers.get(table.link() as usize);
    let Some(strings) = strings.filter(|strings| strings.kind() == SHT_STRTAB) else {
        return Err("the symbol table names no string table".to_owned());
    };
    let (Some(rows), Some(names)) = (span(image, table), span(image, strings)) else {
        return Err("the symbol or string table lies outside the file".to_owned());
    };
    let (rows, []) = image[rows].as_chunks::<ROW>() else {
        return Err("the symbol table ends inside a row".to_owned());
    };
    let mut budget = image.len();
    let mut found = Vec::new();
    for row in rows {
        let name = u32::from_le_bytes(row[..4].try_into().expect("four bytes"));
        let kind = row[4] & 0xF;
        let index = u16::from_le_bytes(row[6..8].try_into().expect("two bytes"));
        if ![STT_NOTYPE, STT_FUNC, STT_GNU_IFUNC].contains(&kind) {
            continue;
        }
        let first = names.start.saturating_add(name as usize);
        let Some(window) = image.get(first..names.end) else {
            return Err("a symbol name runs past its string table".to_owned());
        };
        let scanned = &window[..window.len().min(budget)];
        let Some(length) = scanned.iter().position(|&byte| byte == 0) else {
            return Err(match scanned.len() < window.len() {
                true => "the function names hold more bytes than the file".to_owned(),
                false => "a symbol name runs past its string table".to_owned(),
            });
        };
        budget -= length + 1;
        if index == 0 {
            continue;
        }
        let raw = &window[..length];
        let widened: usize = (raw.utf8_chunks())
            .filter(|chunk| !chunk.invalid().is_empty())
            .map(|chunk| 3 - chunk.invalid().len())
            .sum();
        budget = (budget.checked_sub(widened))
            .ok_or_else(|| "the function names hold more bytes than the file".to_owned())?;
        let name = String::from_utf8_lossy(raw);
        let code = (headers.get(usize::from(index))).is_some_and(|section| {
            section.kind() == SHT_PROGBITS && section.flags() & SHF_EXECINSTR != 0
        });
        found.push(Row {
            name,
            placed: kind == STT_FUNC && index < SHN_LORESERVE && code,
        });
    }
    Ok(found)
}

fn span(image: &[u8], header: &Header) -> Option<Range<usize>> {
    let start = usize::try_from(header.offset()).ok()?;
    let end = start.checked_add(usize::try_from(header.size()).ok()?)?;
    (end <= image.len()).then_some(start..end)
}
