//! What a build record binds, read for the descriptor's writer: the revision, each output with
//! the digest of its file and the line that names it, and for each output the rows of the print
//! that the record binds to it.
//!
//! RECORD-FORM is the form that the module `record` of the tool `build-record` writes and that
//! `kestrike-inspect formats built` reads. This reader refuses each record that the inspector's
//! refuses whole, so a descriptor is written from no record that the binding read would not
//! take: a line that is no line of a record in its place; a revision that is not 40 or 64
//! lowercase hexadecimal digits; an output's name out of the names' order, and a name or a
//! digest that two outputs share; an output that takes another file's set with no `because=`,
//! or states one for its own; an output other than `kestrike-owner` that states a `because=`;
//! a line of `kestrike-owner` that states none, or that names another digest than that of the
//! output `kestrike-inspect`; a set that is no print of PRINT-FORM, a set that no output of the
//! record prints, a second set of one digest, and an output whose set the record does not
//! hold; and a last line that no line feed ends.
//!
//! Two of those are refusals that the descriptor's ruling names. An output whose set the record
//! does not hold has no bound set, and the writer takes no other output's print for it. Two
//! sets of one digest conflict, whatever rows the second holds, and the writer takes neither.

use crate::tools::build_record::prints::rows;
use crate::tools::build_record::{INSPECTOR, OWNER};

/// One output of a build record with the set the record binds to it.
pub(super) struct Output<'r> {
    pub(super) name: &'r str,
    /// The digest of the output's file, as the record spells it.
    pub(super) own: &'r str,
    /// The name of the output whose print is this output's set: its own, or the inspector's
    /// for the owner.
    pub(super) printer: &'r str,
    /// The digest of the printer's file.
    pub(super) print: &'r str,
    /// The record's line that names the output, counted from 1.
    pub(super) line: usize,
    /// The rows of the print, each with its line feed.
    pub(super) rows: &'r str,
}

/// The digest `field` spells, as the field: 64 lowercase hexadecimal digits.
pub(super) fn spelled(field: &str) -> Option<&str> {
    let lower = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    (field.len() == 64 && field.bytes().all(lower)).then_some(field)
}

/// Whether `name` is a name of a record's form: one or more ASCII letters, digits, `-`, `_`
/// and `.`.
pub(super) fn named(name: &str) -> bool {
    let of_the_form = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    !name.is_empty() && name.bytes().all(of_the_form)
}

/// Whether `text` is a commit's full name: 40 or 64 lowercase hexadecimal digits.
pub(super) fn revision(text: &str) -> bool {
    let lower = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    matches!(text.len(), 40 | 64) && text.bytes().all(lower)
}

/// The name, the two digests and whether `because=it-prints-none` stands on the output line
/// `line`; none for a line that is no output line.
fn output(line: &str) -> Option<(&str, &str, &str, bool)> {
    let mut fields = line.strip_prefix("output=")?.split(' ');
    let name = fields.next()?;
    let own = spelled(fields.next()?.strip_prefix("executable-sha256=")?)?;
    let print = spelled(fields.next()?.strip_prefix("set-printed-by=")?)?;
    let because = match (fields.next(), fields.next()) {
        (None, _) => false,
        (Some("because=it-prints-none"), None) => true,
        _ => return None,
    };
    (named(name) && !(because && own == print)).then_some((name, own, print, because))
}

/// The revision and the outputs of the build record `text`, each output with the rows the
/// record binds to it (RECORD-FORM).
///
/// # Errors
///
/// The sentence of the first fault of the record's form, with its line counted from 1.
pub(super) fn read(text: &str) -> Result<(&str, Vec<Output<'_>>), String> {
    let place = |line: usize| format!("line {line} is no line of a build record in its place");
    if !text.is_empty() && !text.ends_with('\n') {
        let last = text.lines().count();
        return Err(format!("line {last} is not ended by a line feed"));
    }
    let rest = text
        .strip_prefix("build-record=1\n")
        .ok_or_else(|| place(1))?;
    let (stated, mut rest) = rest.split_once('\n').ok_or_else(|| place(2))?;
    let stated = stated.strip_prefix("source-revision=");
    let stated = stated.ok_or_else(|| place(2))?;
    if !revision(stated) {
        return Err(
            "line 2 states no revision of 40 or 64 lowercase hexadecimal digits".to_owned(),
        );
    }
    // Each output's name, its two digests and its line.
    let mut named_outputs: Vec<(&str, &str, &str, usize)> = Vec::new();
    while rest.starts_with("output=") {
        let number = named_outputs.len() + 3;
        let (line, behind) = rest.split_once('\n').ok_or_else(|| place(number))?;
        let (name, own, print, because) = output(line).ok_or_else(|| place(number))?;
        let last = named_outputs.last().map(|(name, ..)| *name);
        let inspector = named_outputs.iter().find(|(name, ..)| *name == INSPECTOR);
        let fault = if last == Some(name) {
            Some("names an output that an earlier line names")
        } else if last.is_some_and(|last| last > name) {
            Some("names an output out of the order of the names")
        } else if named_outputs.iter().any(|(_, held, ..)| *held == own) {
            Some("states a digest that an earlier output holds")
        } else if !because && own != print {
            Some("takes another file's set with no because=")
        } else if name != OWNER {
            because.then_some("states because= for an output other than kestrike-owner")
        } else if !because {
            Some("gives kestrike-owner a set of its own print")
        } else if inspector.is_none_or(|(_, held, ..)| *held != print) {
            Some("takes the set of another file than kestrike-inspect")
        } else {
            None
        };
        if let Some(fault) = fault {
            return Err(format!("line {number} {fault}"));
        }
        named_outputs.push((name, own, print, number));
        rest = behind;
    }
    if named_outputs.is_empty() {
        return Err(place(3));
    }
    // Each set's digest with its rows, in the record's order.
    let mut sets: Vec<(&str, &str)> = Vec::new();
    let mut opens = named_outputs.len() + 3;
    while !rest.is_empty() {
        // A set ends ahead of the next form line, or with the text.
        let next = rest.get(1..).and_then(|tail| tail.find("\nformat-set=1\n"));
        let (set, behind) = rest.split_at(next.map_or(rest.len(), |at| at + 2));
        let digest = set.strip_prefix("format-set=1\nexecutable-sha256=");
        let digest = digest.and_then(|stated| spelled(stated.get(..64)?));
        let held = digest.and_then(|digest| Some((digest, rows(set, digest)?)));
        let Some((digest, held)) = held else {
            return Err(format!(
                "line {opens} opens no print of a format set in its form"
            ));
        };
        if sets.iter().any(|(other, _)| *other == digest) {
            return Err(format!(
                "line {opens} opens a second set of the digest {digest}: two sets of one digest \
                 conflict"
            ));
        }
        let prints =
            |(_, own, print, _): &(&str, &str, &str, usize)| *own == digest && own == print;
        if !named_outputs.iter().any(prints) {
            return Err(format!(
                "line {opens} opens a set that no output of the record prints"
            ));
        }
        sets.push((digest, held));
        opens += set.matches('\n').count();
        rest = behind;
    }
    let mut outputs = Vec::new();
    for (name, own, print, line) in &named_outputs {
        let Some((_, rows)) = sets.iter().find(|(digest, _)| digest == print) else {
            return Err(format!(
                "line {line} names the print of {print} as the set of {name}, and the record holds \
                 no set of that digest: a digest with no bound set returns the question to the \
                 ruling"
            ));
        };
        let printer = named_outputs.iter().find(|(_, held, ..)| held == print);
        let printer = printer.map_or(*name, |(printer, ..)| *printer);
        outputs.push(Output {
            name,
            own,
            printer,
            print,
            line: *line,
            rows,
        });
    }
    Ok((stated, outputs))
}
