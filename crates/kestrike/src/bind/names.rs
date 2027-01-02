//! The host's names files of `ip`, judged in one closed form ahead of the
//! first `ip` process of a bind that names a network interface and of a
//! release that restores one ([`check`]).
//!
//! `ip` compares a word with every name of the word's names file before it
//! reads the word as a number, and takes any text without white space as a
//! name, so a file can hold the binder's exact spelling under another
//! value. The words the binder hands to `ip`, and what the check holds for
//! each:
//!
//! | Word | Names file `ip` looks it up in | Held |
//! |---|---|---|
//! | a recorded route's `proto`, `scope`, `realm` and each side of `realms`, as numbers | `rt_protos` with its drop-in directory, `rt_scopes`, `rt_realms` | no name spells a number |
//! | a recorded route's `tos`, as `0x` and hexadecimal digits | `rt_dsfield` | the same |
//! | `table all`, in each route listing | `rt_tables` with its drop-in directory | the same, and no table is named `all` |
//! | a recorded built-in name of a protocol or a scope | `rt_protos` with its drop-in directory, `rt_scopes` | each built-in name at its built-in value |
//! | a device by its index, an address, a metric, an MTU, a route type | none | nothing |
//!
//! The binder also reads two words of a listing by their spelling: `table
//! local` on a route, as the kernel's own entry of an address, and `lookup
//! main` on a rule, as the main table. `ip` prints a table under the name
//! its file gives it, so the check holds the built-in table names `local`,
//! `main` and `default` to 255, 254 and 253.
//!
//! The names files of words the binder never hands over (link groups,
//! address protocols, netlink protocols) stay unread. A recorded name that
//! a host's own file gave is handed over as recorded: the check holds it to
//! one value at the check, and nothing holds that value from the bind to
//! the release.
//!
//! The closed form. One check reads every file of the set whole, within
//! its bounds, and refuses the first text outside the form by its file and
//! its line ([`NamesRefusal`]). White space is C's: space, tab, line feed,
//! vertical tab, form feed and carriage return. What the rows say of `ip`
//! is read from `lib/rt_names.c` of iproute2 6.10.0, whose reader of a line
//! and whose built-in tables hold the same text at 6.1.0.
//!
//! | Text | Accepted | Refused |
//! |---|---|---|
//! | the set | `rt_protos`, `rt_scopes`, `rt_realms`, `rt_dsfield` and `rt_tables` in each of `/etc/iproute2`, `/usr/share/iproute2` and `/usr/lib/iproute2`, and each `*.conf` of `rt_protos.d` and `rt_tables.d` there; an absent file or directory | an entry that is no regular file; one that cannot be read, a link whose target is gone and a listed drop-in file that does not open among them; more than 64 `*.conf` files in one drop-in directory |
//! | a file | at most 65,536 bytes and 1,024 entries, in lines that a line feed or the file's end closes | a larger file; more entries; a line of 511 bytes or more, which `ip` can read in two pieces through its buffer of 512 bytes; a NUL byte, at which `ip` ends its line |
//! | a line | spaces and tabs alone; a comment behind `#`; a number, white space and a name, with optional text behind white space and `#`; each behind leading spaces and tabs or none | every other line, for the safe side: `ip` takes a line once it has read the number and the name, whatever stands behind the name, and ends its read of a file at a line in which it reads no number and name |
//! | the number | decimal digits, or `0x` and hexadecimal digits; 0 to 255, and 0 to 4,294,967,295 for a table | every other first word, a sign and a number out of range among them, for the safe side: `ip` passes over a line with a negative number and reads on, reads a `+` as part of the number, and takes 256 one place past its table of 256; this reader refuses a greater number whatever `ip` makes of it |
//! | the name | text with no white space that spells no number (not digits alone, not `0x` or `0X` with hexadecimal digits, no sign ahead of either) and, in `rt_tables`, is not `all` | a name that spells a number; a built-in name of a protocol, a scope or a table at another value than its built-in one; another name at a built-in value of a protocol or a scope, which takes the built-in name out of `ip`'s table; one name at two values among the files of its kind |
//!
//! All three directories are judged, whichever the installed `ip` reads:
//! that its compiled directories are among the three is a premise the check
//! does not show. One check takes at most 3 × (5 + 2 × 64) = 399 names
//! files, of 399 × 65,536 = 26,148,864 bytes together, and reads one byte
//! more of a file to tell that it is larger. The 399 count the names
//! files, not the six drop-in directories it lists nor an entry of one
//! that is no `*.conf` file. It starts no process.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::host::Host;

const DIRECTORIES: [&str; 3] = ["/etc/iproute2", "/usr/share/iproute2", "/usr/lib/iproute2"];
/// The bounds of one file's bytes and entries and of one drop-in directory's `*.conf` files.
const BYTES: u64 = 65_536;
const ENTRIES: usize = 1_024;
const DROP_INS: usize = 64;
/// `ip` reads a line through `fgets` into 512 bytes, which holds 511 bytes and the terminator: a line of 510
/// bytes fits with its line feed, and a longer one can read as two.
const LINE: usize = 511;

/// The file that names the values of one kind, whether a drop-in directory `<file>.d` stands beside it, the
/// greatest value of the kind, and the names `ip` holds built in for the kind that a record can hold or that
/// the binder reads in a listing.
type Kind = (&'static str, bool, u32, &'static [(&'static str, u32)]);

const KINDS: [Kind; 5] = [
    ("rt_protos", true, 255, &PROTOCOLS),
    ("rt_scopes", false, 255, &SCOPES),
    ("rt_realms", false, 255, &[]),
    ("rt_dsfield", false, 255, &[]),
    ("rt_tables", true, u32::MAX, &TABLES),
];

/// The protocol, scope and table names of `ip`'s own tables, which it prints without reading a names file.
#[rustfmt::skip]
const PROTOCOLS: [(&str, u32); 21] = [
    ("unspec", 0), ("redirect", 1), ("kernel", 2), ("boot", 3), ("static", 4), ("gated", 8), ("ra", 9),
    ("mrt", 10), ("zebra", 11), ("bird", 12), ("dnrouted", 13), ("xorp", 14), ("ntk", 15), ("dhcp", 16),
    ("keepalived", 18), ("babel", 42), ("bgp", 186), ("isis", 187), ("ospf", 188), ("rip", 189), ("eigrp", 192),
];
#[rustfmt::skip]
const SCOPES: [(&str, u32); 5] = [("global", 0), ("site", 200), ("link", 253), ("host", 254), ("nowhere", 255)];
const TABLES: [(&str, u32); 3] = [("default", 253), ("main", 254), ("local", 255)];

/// The name `ip` holds built in for the protocol `number`, under which it prints the protocol where no names
/// file names it otherwise; `None` for a number it holds no name for, which it prints as the number.
pub(crate) fn protocol(number: u32) -> Option<&'static str> {
    (PROTOCOLS.iter().find(|(_, value)| *value == number)).map(|(name, _)| *name)
}

/// The name `ip` holds built in for the scope `number`, as [`protocol`] gives a protocol's.
pub(crate) fn scope(number: u32) -> Option<&'static str> {
    (SCOPES.iter().find(|(_, value)| *value == number)).map(|(name, _)| *name)
}

/// A names file, or a drop-in directory, outside the closed form: its path on the host, the line counted from 1,
/// or 0 where the entry itself is refused, and the refused construct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamesRefusal {
    pub file: PathBuf,
    pub line: usize,
    pub row: &'static str,
}

/// Judges the host's names files by the closed form of this module, each read through the binder's bounded read
/// of a host's file ([`Host::regular`], [`Host::bytes_within`]), and returns the names the files of
/// `rt_dsfield` give a type of service, for [`respells_number`].
///
/// # Errors
///
/// The first text outside the form: by kind in the order of [`KINDS`], by directory, a kind's file ahead of its
/// drop-in files and those by name, and by line.
pub(crate) fn check(host: &Host) -> Result<BTreeMap<Vec<u8>, u32>, NamesRefusal> {
    let mut services = BTreeMap::new();
    for kind @ (file, drop_ins, ..) in KINDS {
        // Each name of the kind with its value, across the three directories.
        let mut names = BTreeMap::new();
        for directory in DIRECTORIES.map(Path::new) {
            judge(host, &directory.join(file), false, kind, &mut names)?;
            if drop_ins {
                for conf in conf_files(host, &directory.join(format!("{file}.d")))? {
                    judge(host, &conf, true, kind, &mut names)?;
                }
            }
        }
        if file == "rt_dsfield" {
            services = names;
        }
    }
    Ok(services)
}

/// Whether no entry stands at `path`, a link included: a link whose target is gone stands and cannot be read.
fn absent(host: &Host, path: &Path) -> bool {
    let entry = std::fs::symlink_metadata(host.under_root(path));
    matches!(entry, Err(error) if error.kind() == ErrorKind::NotFound)
}

/// The `*.conf` files of the drop-in directory `directory`, by name, and none for an absent directory.
fn conf_files(host: &Host, directory: &Path) -> Result<Vec<PathBuf>, NamesRefusal> {
    let refused = |row| NamesRefusal {
        file: directory.to_owned(),
        line: 0,
        row,
    };
    let listing = match std::fs::read_dir(host.under_root(directory)) {
        Err(error) if error.kind() == ErrorKind::NotFound && absent(host, directory) => {
            return Ok(Vec::new());
        }
        listing => listing.map_err(|_| refused("an entry that cannot be read"))?,
    };
    let mut files = Vec::new();
    for entry in listing {
        let entry = entry.map_err(|_| refused("an entry that cannot be read"))?;
        if entry.file_name().as_encoded_bytes().ends_with(b".conf") {
            if files.len() == DROP_INS {
                return Err(refused("more drop-in files than the bound"));
            }
            files.push(directory.join(entry.file_name()));
        }
    }
    files.sort();
    Ok(files)
}

/// Judges the names file at `path` of `kind` and adds each of its names to `names`, the names of the kind's
/// files judged ahead of it. An absent file holds no line, unless it is `listed`: an entry that a drop-in
/// directory's listing returned must open.
fn judge(
    host: &Host,
    path: &Path,
    listed: bool,
    (file, _, most, built_in): Kind,
    names: &mut BTreeMap<Vec<u8>, u32>,
) -> Result<(), NamesRefusal> {
    let refused = |line, row| NamesRefusal {
        file: path.to_owned(),
        line,
        row,
    };
    let bytes = match Host::regular(&host.under_root(path)) {
        Err(error) if error.kind() == ErrorKind::NotFound && !listed && absent(host, path) => {
            return Ok(());
        }
        Err(error) if error.kind() == ErrorKind::InvalidInput => {
            return Err(refused(0, "an entry that is no regular file"));
        }
        opened => opened
            .and_then(|opened| Host::bytes_within(opened, BYTES))
            .map_err(|_| refused(0, "an entry that cannot be read"))?
            .ok_or_else(|| refused(0, "a file above the byte bound"))?,
    };
    let mut entries = 0;
    for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
        let refused = |row| refused(index + 1, row);
        let Some((value, name)) = entry(line, most).map_err(refused)? else {
            continue;
        };
        entries += 1;
        if entries > ENTRIES {
            return Err(refused("more entries than the bound"));
        }
        if file == "rt_tables" && name == b"all" {
            return Err(refused("a table named all"));
        }
        if (built_in.iter()).any(|(held, at)| held.as_bytes() == name && *at != value) {
            return Err(refused("a built-in name at another value"));
        }
        // `ip` keeps one name a protocol and a scope, so another name at a built-in number takes the built-in
        // name out of its table. It keeps every name of a table, so the rule leaves the tables' numbers free.
        let renamed = |(held, at): &(&str, u32)| *at == value && held.as_bytes() != name;
        if file != "rt_tables" && built_in.iter().any(renamed) {
            return Err(refused("a built-in value under another name"));
        }
        if *names.entry(name.to_owned()).or_insert(value) != value {
            return Err(refused("a name at two values"));
        }
    }
    Ok(())
}

/// The number, at most `most`, and the name of `line`, a line of a names file without its line feed, and `None`
/// for a line of spaces and tabs alone and for a comment.
///
/// # Errors
///
/// The construct of the line that the closed form refuses.
fn entry(line: &[u8], most: u32) -> Result<Option<(u32, &[u8])>, &'static str> {
    if line.len() >= LINE {
        return Err("a line of 511 bytes or more");
    }
    if line.contains(&0) {
        return Err("a NUL byte");
    }
    // `ip` passes over spaces and tabs alone ahead of a line's first word.
    let lead = (line.iter())
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    let text = &line[lead..];
    if text.first().is_none_or(|byte| *byte == b'#') {
        return Ok(None);
    }
    let mut words = text.split(|byte| white(*byte));
    let value = (words.next().and_then(spelled))
        .and_then(|(digits, radix)| u32::from_str_radix(digits, radix).ok())
        .filter(|value| *value <= most)
        .ok_or("a number outside the form or its range")?;
    let mut words = words.filter(|word| !word.is_empty());
    let name = words.next().ok_or("a line outside the form")?;
    if words.next().is_some_and(|behind| behind[0] != b'#') {
        return Err("a line outside the form");
    }
    if spells_number(name) {
        return Err("a name that spells a number");
    }
    Ok(Some((value, name)))
}

/// Whether `byte` is white space to C's `isspace`, at which `ip` ends a number and a name: a space, and a tab
/// through a carriage return.
fn white(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

/// The digits and the radix of `word` where it is decimal digits, or `0x` and hexadecimal digits.
fn spelled(word: &[u8]) -> Option<(&str, u32)> {
    let text = std::str::from_utf8(word).ok()?;
    let (digits, radix) = text.strip_prefix("0x").map_or((text, 10), |hex| (hex, 16));
    let digit = |byte: u8| char::from(byte).is_digit(radix);
    (!digits.is_empty() && digits.bytes().all(digit)).then_some((digits, radix))
}

/// The digits of `word` behind an optional sign and an optional `0x` or `0X`, and whether such a prefix stands.
fn digits(word: &[u8]) -> (&[u8], bool) {
    let signed = word.strip_prefix(b"+").or(word.strip_prefix(b"-"));
    let signed = signed.unwrap_or(word);
    let hex = signed.strip_prefix(b"0x").or(signed.strip_prefix(b"0X"));
    (hex.unwrap_or(signed), hex.is_some())
}

/// Whether `word` spells a number: decimal digits, or `0x` or `0X` and hexadecimal digits, with or without a
/// sign ahead.
fn spells_number(word: &[u8]) -> bool {
    let (digits, hex) = digits(word);
    let digit = |byte: &u8| char::from(*byte).is_digit(if hex { 16 } else { 10 });
    !digits.is_empty() && digits.iter().all(digit)
}

/// Whether `tos`, the word a recorded route holds behind `tos`, is a number in another form than `0x` and
/// hexadecimal digits and is named in none of the `rt_dsfield` files [`check`] judged, whose names are
/// `named`. `ip` looks a word up among the names of the `rt_dsfield` it reads, and the check does not find
/// out which file that is; `ip` reads any other word as a number, hexadecimal digits behind a sign and `0x`
/// or `0X` or neither. It lists a type of service under its name or as `0x` and its digits, so a capture
/// records no other form, and the module's table covers no other: a release refuses the record that holds
/// one.
pub(crate) fn respells_number(tos: &str, named: &BTreeMap<Vec<u8>, u32>) -> bool {
    let (digits, _) = digits(tos.as_bytes());
    let number = !digits.is_empty() && digits.iter().all(u8::is_ascii_hexdigit);
    number
        && !named.contains_key(tos.as_bytes())
        && !matches!(spelled(tos.as_bytes()), Some((_, 16)))
}
