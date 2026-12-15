//! `sections` and `functions` compute each end offset of a table as a `u128` sum, so an end offset
//! beyond `u64::MAX` exceeds the image length.

use super::refusal::Refusal;
use crate::text::text;

pub const EM_AARCH64: u16 = 183;
pub const ET_EXEC: u16 = 2;
pub const ET_DYN: u16 = 3;
pub const SHT_PROGBITS: u32 = 1;
pub const SHT_SYMTAB: u32 = 2;
pub const SHF_EXECINSTR: u64 = 0x4;
pub const STT_FUNC: u8 = 2;

/// One section header as `sections` reads it: `kind` is the header's `sh_type`, and every field
/// holds the file's value unchecked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    kind: u32,
    flags: u64,
    addr: u64,
    offset: u64,
    size: u64,
    link: u32,
}

impl Header {
    pub fn kind(&self) -> u32 {
        self.kind
    }

    pub fn flags(&self) -> u64 {
        self.flags
    }

    pub fn addr(&self) -> u64 {
        self.addr
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn link(&self) -> u32 {
        self.link
    }
}

/// One `STT_FUNC` symbol as `functions` reads it: `value` is its address, and its section index and
/// size stay unchecked until `site_extent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    name: String,
    shndx: u16,
    value: u64,
    size: u64,
}

impl Function {
    /// The symbol's mangled name, with U+FFFD for each invalid UTF-8 sequence.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn shndx(&self) -> u16 {
        self.shndx
    }

    pub fn value(&self) -> u64 {
        self.value
    }

    pub fn size(&self) -> u64 {
        self.size
    }
}

fn u16_at(image: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(image[at..at + 2].try_into().expect("two bytes"))
}

fn u32_at(image: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(image[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(image: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(image[at..at + 8].try_into().expect("eight bytes"))
}

/// Python's list display of `machines`, as `[62, 183]`.
fn listed(machines: &[u16]) -> String {
    let items: Vec<String> = machines.iter().map(u16::to_string).collect();
    format!("[{}]", items.join(", "))
}

/// `sections` returns the section headers of a little-endian ELF64 executable or shared object whose
/// machine is one of `machines`.
///
/// # Errors
///
/// `sections` returns `Refusal` for the first of these conditions: fewer than 64 bytes or no ELF
/// magic, another class or byte order, a machine outside `machines`, a type other than `ET_EXEC` and
/// `ET_DYN`, and a section entry size other than 64 or a section header table ending past `image`.
pub fn sections(image: &[u8], machines: &[u16]) -> Result<Vec<Header>, Refusal> {
    if image.len() < 64 || image[..4] != *b"\x7fELF" {
        return Err(Refusal::new("not an ELF file"));
    }
    if image[4] != 2 || image[5] != 1 {
        return Err(Refusal::new("not a little-endian ELF64 file"));
    }
    let (e_type, e_machine) = (u16_at(image, 16), u16_at(image, 18));
    if !machines.contains(&e_machine) {
        return Err(Refusal::new(format!(
            "machine {e_machine}, not one of {}",
            listed(machines)
        )));
    }
    if e_type != ET_EXEC && e_type != ET_DYN {
        return Err(Refusal::new(format!(
            "ELF type {e_type}, not a linked executable or shared object"
        )));
    }
    let shoff = u64_at(image, 40);
    let (shentsize, shnum) = (u16_at(image, 58), u16_at(image, 60));
    if shentsize != 64 || u128::from(shoff) + u128::from(shnum) * 64 > image.len() as u128 {
        return Err(Refusal::new(
            "the section header table lies outside the file",
        ));
    }
    let shoff = shoff as usize;
    Ok((0..usize::from(shnum))
        .map(|index| {
            let at = shoff + index * 64;
            Header {
                kind: u32_at(image, at + 4),
                flags: u64_at(image, at + 8),
                addr: u64_at(image, at + 16),
                offset: u64_at(image, at + 24),
                size: u64_at(image, at + 32),
                link: u32_at(image, at + 40),
            }
        })
        .collect())
}

/// `functions` returns every `STT_FUNC` symbol from the sole `SHT_SYMTAB` in `headers`, including
/// undefined symbols, in table order. `functions` ignores trailing bytes that form a partial 24-byte
/// entry.
///
/// # Errors
///
/// `functions` returns `Refusal` for the first of these conditions: zero or multiple `SHT_SYMTAB`
/// headers, a `link` outside `headers`, a symbol or string table ending past `image`, or a function
/// name with no NUL byte between its starting offset and the end of the string table.
pub fn functions(image: &[u8], headers: &[Header]) -> Result<Vec<Function>, Refusal> {
    let tables: Vec<&Header> = headers.iter().filter(|h| h.kind == SHT_SYMTAB).collect();
    let [table] = tables[..] else {
        return Err(Refusal::new(text!(tables.len(), " symbol tables, not one")));
    };
    let Some(strings) = headers.get(table.link as usize) else {
        return Err(Refusal::new("the symbol table names no string table"));
    };
    let ends = |header: &Header| u128::from(header.offset) + u128::from(header.size);
    if ends(table) > image.len() as u128 || ends(strings) > image.len() as u128 {
        return Err(Refusal::new(
            "the symbol or string table lies outside the file",
        ));
    }
    let (start, end) = (table.offset as usize, ends(table) as usize);
    let (low, high) = (strings.offset as usize, ends(strings) as usize);
    let mut found = Vec::new();
    let mut at = start;
    while at + 24 <= end {
        let (name, info) = (u32_at(image, at), image[at + 4]);
        if info & 0xF == STT_FUNC {
            let first = low.saturating_add(name as usize);
            let terminator = image
                .get(first..high)
                .and_then(|names| names.iter().position(|&byte| byte == 0));
            let Some(length) = terminator else {
                return Err(Refusal::new("a symbol name runs past its string table"));
            };
            found.push(Function {
                name: String::from_utf8_lossy(&image[first..first + length]).into_owned(),
                shndx: u16_at(image, at + 6),
                value: u64_at(image, at + 8),
                size: u64_at(image, at + 16),
            });
        }
        at += 24;
    }
    Ok(found)
}
