//! Writes the layout tables of the structures, unions and listed enums of a `bindings.rs`.
//!
//! Usage: `layout_table <bindings.rs> <layout.inc> <layout_table.rs> <enum pattern>`
//!
//! The C table records `sizeof` and `_Alignof` of each entry and `offsetof` of each named
//! field; the Rust table records `size_of`, `align_of` and `offset_of!` of the same entries, so
//! a test can compare the two compilers' layouts of one list. An enum's row comes last, for each
//! type alias whose whole name the pattern matches. The program writes the C table first and
//! keeps it when the Rust table's write fails. Each refusal is one message on standard error,
//! opened by `layout_table: `, and exit 1.
//!
//! An item is `pub struct <name>` or `pub union <name>`, an optional `<…>` list, ` {` and a
//! line feed; its body runs to the first line that opens with `}`. A later item of a name
//! replaces the earlier one's body at the earlier one's place. A `pub struct` or `pub union` has
//! an entry unless its name holds `__` or opens with `_`, its body holds `_unused: [u8; 0]`, or
//! its body trimmed of white space is `pub _address: u8,`. A name that ends in `_t` is its own C
//! type; any other takes the keyword `struct` or `union` in C. An entry whose body holds
//! `_bindgen_opaque_blob` has a type row and no field row. A field has a row unless its name
//! opens with `_` or holds `bindgen`. A member whose name opens with `__bindgen_anon` adds the
//! fields of its type under the member's path, where that type is a body of the file without
//! `_bindgen_opaque_blob`, and adds no row otherwise. An alias is `pub type <name> = <value>;`
//! with a nonempty value.
//!
//! If an item, member or alias name continues outside ASCII, `layout_table` reports
//! `<file>: line <n>: a name or a number continues outside ASCII` ahead of either table.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::format;
use std::fs::File;
use std::io::Write;
use std::string::{String, ToString};
use std::vec::Vec;

include!("pattern.rs");

/// The count of nested `__bindgen_anon` members at which `fields` refuses a chain: the first
/// depth at which a recursive reading of the chain under Python 3.9's default recursion limit
/// of 1,000 frames ends in a `RecursionError`.
const DEPTH: usize = 995;

/// The array lists C field names. The C table drops the trailing `_` from their Rust spellings;
/// any other field keeps its spelling in C.
const RUST_KEYWORDS: [&str; 14] = [
    "type", "match", "ref", "mod", "fn", "use", "impl", "loop", "move", "box", "where", "priv",
    "crate", "gen",
];

#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    std::process::ExitCode::from(run(&args, &mut std::io::stderr()))
}

/// Runs on `args`, the arguments behind the program's name, and returns the exit code.
pub fn run(args: &[OsString], stderr: &mut dyn Write) -> u8 {
    run_within(args, stderr, LIMIT)
}

/// [`run`] with `limit` as the bound on the bytes of `bindings.rs`.
pub fn run_within(args: &[OsString], stderr: &mut dyn Write, limit: u64) -> u8 {
    match tables(args, limit) {
        Ok(()) => 0,
        Err(line) => {
            let _ = writeln!(stderr, "layout_table: {line}");
            1
        }
    }
}

/// A `pub struct` or `pub union` item, its body the lines between `{` and `}`.
struct Body<'a> {
    union: bool,
    name: &'a str,
    text: &'a str,
}

/// One type's rows: its name, its C spelling, and each field's Rust path with its C name.
type Entry<'a> = (&'a str, String, Vec<(String, &'a str)>);

fn tables(args: &[OsString], limit: u64) -> Result<(), String> {
    let [bindings, c_out, rust_out, enums, ..] = args else {
        return Err(
            "usage: layout_table <bindings.rs> <layout.inc> <layout_table.rs> \
                    <enum pattern>"
                .into(),
        );
    };
    let enums = enums.to_str().ok_or("the enum pattern is not UTF-8")?;
    let enums = Pattern::compile(enums)?;
    let text = File::open(bindings)
        .map_err(|error| error.to_string())
        .and_then(|file| read_text(file, limit))
        .map_err(|reason| format!("cannot read {}: {reason}", shown(bindings)))?;
    let mut start = 0;
    for (index, line) in text.split('\n').enumerate() {
        if continues_outside(line, &text[start..]) {
            return Err(continued(bindings, index));
        }
        start += line.len() + 1;
    }
    let (bodies, index) = structures(&text);
    let mut entries: Vec<Entry> = Vec::new();
    for (at, body) in bodies.iter().enumerate() {
        let name = body.name;
        if name.contains("__")
            || name.starts_with('_')
            || body.text.contains("_unused: [u8; 0]")
            || body.text.trim_matches(is_space) == "pub _address: u8,"
        {
            continue;
        }
        let keyword = if body.union { "union" } else { "struct" };
        let c_type = if name.ends_with("_t") {
            name.to_string()
        } else {
            format!("{keyword} {name}")
        };
        let fields = if body.text.contains("_bindgen_opaque_blob") {
            Vec::new()
        } else {
            fields(&bodies, &index, at)?
        };
        entries.push((name, c_type, fields));
    }
    for name in aliases(&text) {
        if enums.full_match(name) {
            entries.push((name, format!("enum {name}"), Vec::new()));
        }
    }
    let c_table = |out: &mut std::io::BufWriter<File>| {
        out.write_all(b"/* Generated by crates/spdk-sys/regenerate.sh from bindings.rs. */\n")?;
        out.write_all(b"static const struct spdk_sys_layout spdk_sys_layouts[] = {\n")?;
        for (name, c_type, fields) in &entries {
            writeln!(
                out,
                "\t{{\"{name}\", NULL, sizeof({c_type}), _Alignof({c_type}), 0}},"
            )?;
            for (rust_field, c_field) in fields {
                writeln!(
                    out,
                    "\t{{\"{name}\", \"{rust_field}\", 0, 0, offsetof({c_type}, {c_field})}},"
                )?;
            }
        }
        out.write_all(b"};\n")
    };
    let rust_table = |out: &mut std::io::BufWriter<File>| {
        out.write_all(b"// Generated by crates/spdk-sys/regenerate.sh from bindings.rs.\n\n")?;
        out.write_all(b"use core::mem::{align_of, offset_of, size_of};\n\nuse crate::*;\n\n")?;
        out.write_all(
            b"/// `(type, field, size, align, offset)` entries; type rows have no field.\n",
        )?;
        out.write_all(
            b"pub(crate) const RUST_LAYOUTS: &[(&str, Option<&str>, usize, usize, usize)] = &[\n",
        )?;
        for (name, _, fields) in &entries {
            writeln!(
                out,
                "    (\"{name}\", None, size_of::<{name}>(), align_of::<{name}>(), 0),"
            )?;
            for (rust_field, _) in fields {
                writeln!(
                    out,
                    "    (\"{name}\", Some(\"{rust_field}\"), 0, 0, offset_of!({name}, {rust_field})),"
                )?;
            }
        }
        out.write_all(b"];\n")
    };
    written(c_out.as_ref(), c_table)
        .and_then(|()| written(rust_out.as_ref(), rust_table))
        .map_err(|error| format!("cannot write the layout tables: {error}"))
}

/// Returns `true` when a candidate struct, union, alias or member name has an optional ASCII
/// word prefix followed by a non-white-space character above `0x7f`. The name continues up to
/// white space or an ASCII character other than a letter, a digit or `_`. A member requires `:`
/// behind the name; a struct or union requires ` {` and a line feed behind optional `<…>` text;
/// an alias requires ` = ` followed by a nonempty value and `;`. `rest` is the text from the
/// start of `line` to the end of the file.
fn continues_outside(line: &str, rest: &str) -> bool {
    let named = |rest: &str, form: Form| {
        let ascii = word_len(rest);
        let ends =
            |c: char| is_space(c) || (c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_');
        let run = rest[ascii..].find(ends).unwrap_or(rest.len() - ascii);
        outside(&rest[ascii..]) && form(&rest[ascii + run..])
    };
    let structure = |after: &str| match after.strip_prefix('<') {
        Some(generic) => generic
            .split_once('>')
            .is_some_and(|(_, after)| after.starts_with(" {\n")),
        None => after.starts_with(" {\n"),
    };
    let alias = |after: &str| {
        let value = after.strip_prefix(" = ").unwrap_or_default();
        value.find(';').is_some_and(|end| end > 0)
    };
    let item = |(item, form): &(&str, Form)| {
        let mut found = line.match_indices(*item);
        found.any(|(at, _)| named(&rest[at + item.len()..], *form))
    };
    let member = |after: &str| after.starts_with(':');
    let items: [(&str, Form); 3] = [
        ("pub struct ", structure),
        ("pub union ", structure),
        ("pub type ", alias),
    ];
    line.strip_prefix("    pub ")
        .is_some_and(|rest| named(rest, member))
        || items.iter().any(item)
}

/// `continues_outside` uses this predicate to validate the suffix for each name kind.
type Form = fn(&str) -> bool;

fn structures(text: &str) -> (Vec<Body<'_>>, BTreeMap<&str, usize>) {
    let (mut bodies, mut index) = (Vec::new(), BTreeMap::new());
    let mut from = 0;
    while let Some(found) = text[from..].find("pub ") {
        let at = from + found;
        let Some((body, len)) = structure_at(&text[at + 4..]) else {
            from = at + 1;
            continue;
        };
        from = at + 4 + len;
        match index.get(body.name) {
            Some(&place) => bodies[place] = body,
            None => {
                index.insert(body.name, bodies.len());
                bodies.push(body);
            }
        }
    }
    (bodies, index)
}

fn structure_at(rest: &str) -> Option<(Body<'_>, usize)> {
    let (union, named) = match rest.strip_prefix("struct ") {
        Some(named) => (false, named),
        None => (true, rest.strip_prefix("union ")?),
    };
    let len = word_len(named);
    if len == 0 {
        return None;
    }
    let (name, mut after) = named.split_at(len);
    if after.starts_with('<') {
        after = &after[after.find('>')? + 1..];
    }
    let body = after.strip_prefix(" {\n")?;
    let end = body.find("\n}")?;
    let read = rest.len() - body.len() + end + 2;
    let text = &body[..end];
    Some((Body { union, name, text }, read))
}

fn fields<'a>(
    bodies: &[Body<'a>],
    index: &BTreeMap<&str, usize>,
    start: usize,
) -> Result<Vec<(String, &'a str)>, String> {
    let mut fields = Vec::new();
    // Each frame holds a body's index, the field path that leads to it and the offset where its
    // member scan resumes. The offset starts at 0 and advances to the end of each member's type
    // before descent, so the rows follow the members' order depth first.
    let mut path: Vec<(usize, String, usize)> = std::vec![(start, String::new(), 0)];
    while let Some((body, prefix, from)) = path.last_mut() {
        let Some((field, ty, end)) = next_member(bodies[*body].text, *from) else {
            path.pop();
            continue;
        };
        *from = end;
        let rust_field = format!("{prefix}{field}");
        if field.starts_with("__bindgen_anon") {
            let segment = ty
                .trim_end_matches(',')
                .split("::")
                .last()
                .unwrap_or_default();
            let Some(&inner) = index.get(segment) else {
                continue;
            };
            if bodies[inner].text.contains("_bindgen_opaque_blob") {
                continue;
            }
            let name = bodies[start].name;
            if path.iter().any(|(on_path, _, _)| *on_path == inner) {
                return Err(format!(
                    "the member {rust_field} of {name} leads back to {segment}"
                ));
            }
            if path.len() >= DEPTH {
                return Err(format!("the anonymous members of {name} nest {DEPTH} deep"));
            }
            path.push((inner, format!("{rust_field}."), 0));
            continue;
        }
        if field.starts_with('_') || field.contains("bindgen") {
            continue;
        }
        let c_field = field
            .strip_suffix('_')
            .filter(|bare| RUST_KEYWORDS.contains(bare))
            .unwrap_or(field);
        fields.push((rust_field, c_field));
    }
    Ok(fields)
}

/// Returns the first member found by scanning forward from `from`, where `from` is 0 or the end
/// of a type that `next_member` returned; a nonzero `from` resumes at the next line.
fn next_member(text: &str, from: usize) -> Option<(&str, &str, usize)> {
    let mut at = from;
    if at > 0 {
        at += text[at..].find('\n')? + 1;
    }
    loop {
        if let Some(member) = member_at(text, at) {
            return Some(member);
        }
        at += text[at..].find('\n')? + 1;
    }
}

fn member_at(text: &str, at: usize) -> Option<(&str, &str, usize)> {
    let rest = text[at..].strip_prefix("    pub ")?;
    let len = word_len(rest);
    if len == 0 {
        return None;
    }
    let (name, after) = rest.split_at(len);
    let after = after.strip_prefix(':')?;
    let ty = after.trim_start_matches(is_space);
    let start = text.len() - ty.len();
    let ty = &ty[..ty.find(is_space).unwrap_or(ty.len())];
    if ty.is_empty() {
        return None;
    }
    Some((name, ty, start + ty.len()))
}

fn aliases(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("pub type ") {
        let at = from + found + "pub type ".len();
        let len = word_len(&text[at..]);
        let value = text[at + len..].strip_prefix(" = ").filter(|_| len > 0);
        match value.and_then(|value| {
            value
                .find(';')
                .filter(|&end| end > 0)
                .map(|end| (value, end))
        }) {
            Some((value, end)) => {
                names.push(&text[at..at + len]);
                from = text.len() - value.len() + end + 1;
            }
            None => from += found + 1,
        }
    }
    names
}
