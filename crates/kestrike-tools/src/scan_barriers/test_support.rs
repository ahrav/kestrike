//! The image builder the barrier cases share: [`elf`] writes a little-endian ELF64 image whose
//! planted words stand in order from file offset 64, at [`TEXT`] in the address space, ahead of the
//! cut of `Shape::truncate`, which [`elf`] makes last. The recorded-value readers [`object`],
//! [`array`], [`string`] and [`get`] treat a wrong type or missing member as a fixture error.

use super::{EM_AARCH64, ET_DYN, SHF_EXECINSTR, SHT_PROGBITS, SHT_SYMTAB, STT_FUNC};

use crate::json::{Object, Value};

pub(super) fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(super) fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(super) fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text
            .to_str()
            .expect("a recorded text holds no lone surrogate"),
        other => panic!("a text, not {other:?}"),
    }
}

pub(super) fn get<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value)
        .get(key)
        .unwrap_or_else(|| panic!("the member {key} is recorded"))
}

pub(crate) const ISH: u32 = 0xD503_3BBF;
pub(crate) const SY: u32 = 0xD503_3FBF;
pub(crate) const ISHLD: u32 = 0xD503_39BF;
pub(crate) const ISHST: u32 = 0xD503_3ABF;
pub(crate) const NSHLD: u32 = 0xD503_35BF;
pub(crate) const NSH: u32 = 0xD503_37BF;
pub(crate) const NOP: u32 = 0xD503_201F;
pub(crate) const DSB_SY: u32 = 0xD503_3F9F;
pub(crate) const RET: u32 = 0xD65F_03C0;
pub(crate) const TEXT: u64 = 0x1000;

/// A function [`elf`] writes: its name, its words and, where `placed` holds them, the address and size
/// of its symbol in place of the words' own.
#[derive(Clone, Debug)]
pub(crate) struct Planted {
    pub(crate) name: String,
    pub(crate) words: Vec<u32>,
    pub(crate) placed: Option<(u64, u64)>,
}

impl Planted {
    pub(crate) fn new(name: &str, words: &[u32]) -> Self {
        Self {
            name: name.to_owned(),
            words: words.to_vec(),
            placed: None,
        }
    }

    pub(crate) fn at(mut self, address: u64, size: u64) -> Self {
        self.placed = Some((address, size));
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) machine: u16,
    pub(crate) kind: u16,
    pub(crate) flags: u64,
    pub(crate) data: u8,
    pub(crate) truncate: usize,
    pub(crate) text_offset: Option<u64>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            machine: EM_AARCH64,
            kind: ET_DYN,
            flags: SHF_EXECINSTR,
            data: 1,
            truncate: 0,
            text_offset: None,
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument for each field of a section header"
)]
fn section(
    kind: u32,
    flags: u64,
    addr: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    align: u64,
    entsize: u64,
) -> Vec<u8> {
    let mut header = Vec::with_capacity(64);
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&kind.to_le_bytes());
    for field in [flags, addr, offset, size] {
        header.extend_from_slice(&field.to_le_bytes());
    }
    header.extend_from_slice(&link.to_le_bytes());
    header.extend_from_slice(&info.to_le_bytes());
    header.extend_from_slice(&align.to_le_bytes());
    header.extend_from_slice(&entsize.to_le_bytes());
    header
}

/// `elf` returns an image with four sections: the null section, the `PROGBITS` text section with
/// `shape.flags` and `SHF_ALLOC`, a symbol table of one `STT_FUNC` symbol per planted function in
/// section 1 behind its null symbol, and the string table it links. The planted words stand from file
/// offset 64 whatever `shape` holds, and `shape.text_offset`, when set, replaces the offset that the
/// text section's header names. `elf` lays the image out whole and then removes the last
/// `shape.truncate` bytes, so a cut takes the section headers first and then the tables and words
/// ahead of them.
pub(crate) fn elf(functions: &[Planted], shape: Shape) -> Vec<u8> {
    let mut text = Vec::new();
    let mut symbols = Vec::new();
    for function in functions {
        let address = TEXT + text.len() as u64;
        for word in &function.words {
            text.extend_from_slice(&word.to_le_bytes());
        }
        let (address, size) = function
            .placed
            .unwrap_or((address, 4 * function.words.len() as u64));
        symbols.push((function.name.as_str(), address, size));
    }
    let mut strtab = vec![0u8];
    let mut symtab = vec![0u8; 24];
    for (name, address, size) in symbols {
        symtab.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
        symtab.extend_from_slice(&[STT_FUNC, 0]);
        symtab.extend_from_slice(&1u16.to_le_bytes());
        symtab.extend_from_slice(&address.to_le_bytes());
        symtab.extend_from_slice(&size.to_le_bytes());
        strtab.extend_from_slice(name.as_bytes());
        strtab.push(0);
    }
    let text_at = 64u64;
    let sym_at = text_at + text.len() as u64;
    let str_at = sym_at + symtab.len() as u64;
    let shoff = str_at + strtab.len() as u64;
    let headers = [
        vec![0u8; 64],
        section(
            SHT_PROGBITS,
            shape.flags | 0x2,
            TEXT,
            shape.text_offset.unwrap_or(text_at),
            text.len() as u64,
            0,
            0,
            4,
            0,
        ),
        section(SHT_SYMTAB, 0, 0, sym_at, symtab.len() as u64, 3, 1, 8, 24),
        section(3, 0, 0, str_at, strtab.len() as u64, 0, 0, 1, 0),
    ];
    let mut image = vec![0u8; 64];
    image[..6].copy_from_slice(&[0x7F, b'E', b'L', b'F', 2, shape.data]);
    image[16..18].copy_from_slice(&shape.kind.to_le_bytes());
    image[18..20].copy_from_slice(&shape.machine.to_le_bytes());
    image[40..48].copy_from_slice(&shoff.to_le_bytes());
    image[58..60].copy_from_slice(&64u16.to_le_bytes());
    image[60..62].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    image.extend_from_slice(&text);
    image.extend_from_slice(&symtab);
    image.extend_from_slice(&strtab);
    for header in headers {
        image.extend_from_slice(&header);
    }
    assert!(shape.truncate <= image.len(), "the cut fits the image");
    image.truncate(image.len() - shape.truncate);
    image
}
