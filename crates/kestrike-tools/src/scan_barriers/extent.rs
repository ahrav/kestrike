//! An extent record holds `words` only where the symbol's whole extent lies inside one executable
//! `PROGBITS` section and inside the image.

use std::collections::{BTreeSet, HashMap};

use super::declaration::Site;
use super::elf::{Function, Header, SHF_EXECINSTR, SHT_PROGBITS};
use super::words::call_offset;
use crate::json::{Integer, Object, Value};
use crate::text::{Text, text};

/// `hex` matches Python's `hex(value)`: it prefixes lowercase digits with `0x` and places `-` before
/// `0x` for negative values.
pub fn hex(value: i128) -> String {
    if value < 0 {
        format!("-{:#x}", value.unsigned_abs())
    } else {
        format!("{value:#x}")
    }
}

fn sized(address: u64, size: u64) -> Object {
    let mut object = Object::new();
    object.insert(
        "address",
        Value::String(Text::from(hex(i128::from(address)))),
    );
    object.insert("size", Value::Integer(Integer::from(size)));
    object
}

/// `site_extent` returns the extent record of `site` given `matches`, the function symbols whose
/// demangled name is the site's symbol, and `names`, each function's demangled name by address.
///
/// The record takes one of three forms. For a count of matches other than one, `refused` names the
/// count and `extents` lists each match's address and size. For one match, `refused` names the first
/// of these problems, beside the match's `address` and `size`: a size of 0, an address or size that is
/// not a multiple of four, a section that is not executable `PROGBITS`, an extent outside its section,
/// and an extent past the end of `image`. `refused` reports a section that is not executable
/// `PROGBITS` for index 0, an index outside `headers`, or a section that lacks `SHF_EXECINSTR` or has
/// a type other than `SHT_PROGBITS`. Otherwise the record holds `address`, `size`, `words` as `0x` and
/// eight hexadecimal digits each, and `calls`.
///
/// `calls` holds the sorted distinct targets of the extent's `BL` words, each the symbol's address plus
/// four times the word's index plus the branch offset, as the name `names` gives the target or as
/// [`hex`] writes it. The sums are exact, so a target can lie below 0 or at 2^64 and beyond.
pub fn site_extent(
    image: &[u8],
    headers: &[Header],
    site: &Site,
    matches: &[&Function],
    names: &HashMap<u64, Text>,
) -> Value {
    let [symbol] = matches else {
        let mut record = Object::new();
        record.insert(
            "refused",
            Value::String(text!(
                matches.len(),
                " function symbols named ",
                site.symbol().clone()
            )),
        );
        let extents = matches
            .iter()
            .map(|found| Value::Object(sized(found.value(), found.size())))
            .collect();
        record.insert("extents", Value::Array(extents));
        return Value::Object(record);
    };
    let (value, size) = (symbol.value(), symbol.size());
    let index = usize::from(symbol.shndx());
    let section = (0 < index).then(|| headers.get(index)).flatten();
    let problem = if size == 0 {
        Some("zero size")
    } else if value % 4 != 0 || size % 4 != 0 {
        Some("an address or size that is not a multiple of four")
    } else if section.is_none_or(|section| {
        section.kind() != SHT_PROGBITS || section.flags() & SHF_EXECINSTR == 0
    }) {
        Some("a section that is not executable PROGBITS")
    } else {
        let section = section.expect("a section stands behind the PROGBITS check");
        let (low, high) = (
            u128::from(section.addr()),
            u128::from(section.addr()) + u128::from(section.size()),
        );
        let end = u128::from(value) + u128::from(size);
        if u128::from(value) < low || end > high {
            Some("an extent outside its section")
        } else if u128::from(section.offset()) + (u128::from(value) - low) + u128::from(size)
            > image.len() as u128
        {
            Some("an extent past the end of the file")
        } else {
            None
        }
    };
    let mut record = Object::new();
    if let Some(problem) = problem {
        record.insert("refused", Value::String(Text::from(problem)));
        for (key, member) in sized(value, size).into_members() {
            record.insert(key, member);
        }
        return Value::Object(record);
    }
    let section = section.expect("a section stands behind every problem check");
    let start = (section.offset() + (value - section.addr())) as usize;
    let words: Vec<u32> = image[start..start + size as usize]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    let targets: BTreeSet<i128> = words
        .iter()
        .enumerate()
        .filter_map(|(at, &word)| {
            call_offset(word).map(|branch| i128::from(value) + 4 * at as i128 + i128::from(branch))
        })
        .collect();
    let calls = targets
        .into_iter()
        .map(|target| {
            let named = u64::try_from(target).ok().and_then(|at| names.get(&at));
            Value::String(named.cloned().unwrap_or_else(|| Text::from(hex(target))))
        })
        .collect();
    for (key, member) in sized(value, size).into_members() {
        record.insert(key, member);
    }
    let words = words
        .iter()
        .map(|word| Value::String(Text::from(format!("{word:#010x}"))))
        .collect();
    record.insert("words", Value::Array(words));
    record.insert("calls", Value::Array(calls));
    Value::Object(record)
}
