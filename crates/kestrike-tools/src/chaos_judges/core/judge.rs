//! A judge's whole run: it reads its arguments, its own row and the scenario row the run names from the
//! ledger of its tree, checks the run record, decides, reads the listed evidence files its verdict left
//! unread, in the listing's order up to the first failed read, and binds each file read to its digest,
//! writes the receipt as a new file if `--receipt` names a nonempty path, and prints the verdict line.
//! The receipt's map names each file the judge read with its digest.
//!
//! Every start that is no judgement of a row exits 2: a refused argument, a request for help and a
//! refused receipt path. `judge` returns 2 if writing the receipt or printing the verdict fails, and
//! tries once to remove any receipt it created by name in the opened receipt directory.
//!
//! The caller catches `SIGXFSZ` with [`crate::stream::catch_file_size_signal`], ignores it or blocks it
//! ahead of [`judge`]. Under the signal's default action a write of the receipt or of the verdict line
//! past the soft file size limit ends the process, and a receipt created by then stays on file.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd as _, BorrowedFd};
use std::path::{Path, PathBuf};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any, integer};
use crate::chaos_contract::locale;
use crate::fixtures::close;
use crate::json::{self, Object, Text, Value};
use crate::judges;
use crate::python;
use crate::text::{TryPiece, text, try_format, try_text};
use crate::tools::chaos_validate_contract::{fallible, reserve, short};

use super::evidence::{Evidence, FRAMES, Frames, entered};
use super::interpreter;
use super::read::{class_of, created_under, read_regular, removed_under, words_of};
use super::receipt::{Judged, KEY, LIBRARY, Start, receipt_for, receipt_place, stamp_now};
use super::values::{cut, fault, held, quoted, string, try_named, try_quoted, try_shown};
use super::{Code, INCOMPLETE, INVALID, LEDGER_BYTES, ReadError, Verdict, parse};

/// The ledger section a judge's row stands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Scenarios,
    Invariants,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Self::Scenarios => "scenarios",
            Self::Invariants => "invariants",
        }
    }
}

/// One judge's decision and what its family adds to every verdict.
pub trait Family {
    fn section(&self) -> Section;

    /// `judge` calls `decide` on evidence that has passed [`Evidence::check`] against `scenario`
    /// and that reads at [`Family::frames`]. Another caller installs those depths first with
    /// [`Evidence::read_as`]; evidence as [`Evidence::open`] gives it reads at the depths of
    /// `chaos/judges/core/validity.py`.
    ///
    /// # Errors
    ///
    /// The verdict that ends the judgement ahead of a decided check.
    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict>;

    /// For a verdict other than invalid, `judge` calls `key` once after [`Family::decide`] returned in
    /// the same judgement and adds its members to the receipt's key. A member under a name of [`KEY`]
    /// causes `judge` to discard every member returned by `key` and to report an invalid verdict for a
    /// judge fault. When `Evidence::digests` failed in that judgement, `judge` reports the `INCOMPLETE`
    /// verdict of the failed read and discards the members.
    fn key(&self) -> Object {
        Object::new()
    }

    /// The sentence that ends the detail of every verdict line and receipt.
    fn scope(&self) -> Option<&'static str> {
        None
    }

    /// The depths of the interpreter's call stack at the first reads of the family's script. The
    /// default is the depths of `chaos/judges/core/validity.py`.
    fn frames(&self) -> Frames {
        FRAMES
    }
}

/// With `add_help=False`, the script's parser reports `-h` and `--help` as unrecognized arguments,
/// and so does the reader of this table.
const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["row"],
        kind: Kind::Positional,
    },
    Opt {
        names: &["--evidence"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--receipt"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

/// `usage` gives the usage block that Python 3.9's `argparse` prints for the script's parser under
/// the program name `tool`, wrapped at `width` columns.
fn usage(tool: &str, width: usize) -> String {
    let (prefix, options, row) = (
        "usage: ",
        ["--evidence", "EVIDENCE", "[--receipt RECEIPT]"],
        "row",
    );
    let whole = format!("{prefix}{tool} {} {row}", options.join(" "));
    if whole.chars().count() <= width {
        return format!("{whole}\n");
    }
    let lines = |parts: &[&str], indent: usize, first: Option<usize>| {
        let mut lines: Vec<Vec<&str>> = vec![Vec::new()];
        let mut length = first.unwrap_or(indent) - 1;
        for part in parts {
            let open = lines.last().is_some_and(|line| !line.is_empty());
            if length + 1 + part.chars().count() > width && open {
                lines.push(Vec::new());
                length = indent - 1;
            }
            lines.last_mut().expect("one line").push(part);
            length += part.chars().count() + 1;
        }
        lines
            .into_iter()
            .map(|line| line.join(" "))
            .collect::<Vec<_>>()
    };
    let name = prefix.len() + tool.chars().count();
    let (indent, wrapped) = if 4 * name <= 3 * width {
        let mut wrapped = lines(
            &[tool, options[0], options[1], options[2]],
            name + 1,
            Some(prefix.len()),
        );
        wrapped.push(row.to_owned());
        (name + 1, wrapped)
    } else {
        let mut wrapped = lines(
            &[options[0], options[1], options[2], row],
            prefix.len(),
            None,
        );
        if wrapped.len() > 1 {
            wrapped = lines(&options, prefix.len(), None);
            wrapped.push(row.to_owned());
        }
        wrapped.insert(0, tool.to_owned());
        (prefix.len(), wrapped)
    };
    let pad = format!("\n{}", " ".repeat(indent));
    format!("{prefix}{}\n", wrapped.join(&pad))
}

/// `columns` gives the width at which `argparse` wraps its usage: the columns it takes, minus two
/// with a floor of zero. For
/// a `set` that [`integer`] reads as a positive number, the width is that number, capped at
/// `usize::MAX`. For any other `set`, the width is the columns of `terminal`, or 80 for `None`.
fn columns(set: Option<&OsStr>, terminal: Option<u16>) -> usize {
    let read = set.and_then(|value| integer(&Text::from_os(value)).ok());
    let digits = read.map(|columns| columns.to_string());
    let positive =
        digits.filter(|digits| !digits.starts_with('-') && digits.bytes().any(|b| b != b'0'));
    let columns = match positive {
        Some(digits) => digits.parse::<usize>().unwrap_or(usize::MAX),
        None => terminal.map_or(80, usize::from),
    };
    columns.saturating_sub(2)
}

fn unreadable(class: &str, words: impl TryPiece) -> Verdict {
    try_text!("chaos/ledger.json is unreadable: ", class, ": ", words)
        .map(|detail| Verdict::new(INVALID, detail))
        .unwrap_or_else(Verdict::from)
}

/// `rows_of` reads the ledger `<top>/chaos/ledger.json` and gives the row `row_id` of `section` and the
/// scenario rows. Each row of the sections `fences`, `invariants` and `scenarios` is an object with an
/// `id`, and each id stands once. A section that is an empty object or an empty string holds no row.
///
/// # Errors
///
/// `rows_of` returns `INVALID` for a ledger that is unreadable or of another form, an id that two rows
/// share, and a `row_id` that `section` lacks. `rows_of` reads the sections in order: `fences`,
/// `invariants`, `scenarios`. In a section the first row at fault decides the error class: `TypeError`
/// for a non-object row, `KeyError` for a missing `id`. Where the system refuses the
/// reservation for the ledger's read, `rows_of` returns the `INVALID` verdict of a judge fault,
/// `judge fault: MemoryError: `, once the ledger has opened as a regular file.
pub fn rows_of(
    top: &Path,
    section: Section,
    row_id: &Text,
) -> Result<(Object, Vec<Object>), Verdict> {
    rows_under(top, section, row_id, 3)
}

/// `subscripted` gives `row["id"]` as the script's interpreter evaluates it, with the words of its
/// `KeyError` or `TypeError`.
fn subscripted(row: &Value) -> Result<&Value, Verdict> {
    match row {
        Value::Object(row) => row.get("id").ok_or_else(|| unreadable("KeyError", "'id'")),
        Value::Array(_) => Err(unreadable(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(unreadable("TypeError", "string indices must be integers")),
        other => Err(unreadable(
            "TypeError",
            try_text!(
                "'",
                python::type_name(other),
                "' object is not subscriptable"
            )?,
        )),
    }
}

/// `rows_under` is [`rows_of`] where the script's interpreter opens the ledger as the descriptor
/// `descriptor`, which the `IsADirectoryError` of a ledger that is a directory names.
fn rows_under(
    top: &Path,
    section: Section,
    row_id: &Text,
    descriptor: usize,
) -> Result<(Object, Vec<Object>), Verdict> {
    let mut path = PathBuf::new();
    path.try_reserve_exact(
        top.as_os_str()
            .len()
            .saturating_add("/chaos/ledger.json".len()),
    )?;
    path.push(top);
    path.push("chaos/ledger.json");
    let read = read_regular(None, &path, LEDGER_BYTES);
    let data = read.map_err(|error| match error {
        ReadError::Memory => fault("MemoryError: "),
        error => {
            let (class, words) = error.raised(&locale::decode(path.as_os_str()), descriptor);
            unreadable(class, &words)
        }
    })?;
    let ledger = parse(&data).map_err(|error| match error {
        error if error.memory() => fault("MemoryError: "),
        error => error
            .try_words()
            .map(|words| unreadable(error.class(), words))
            .unwrap_or_else(Verdict::from),
    })?;
    drop(data);
    let Value::Object(mut ledger) = ledger else {
        return Err(unreadable("TypeError", "the ledger is no JSON object"));
    };
    let mut rows_in = |name: &str| -> Result<Option<Vec<Object>>, Verdict> {
        let Some(listed) = ledger.remove(name) else {
            return Ok(None);
        };
        let rows = match listed {
            Value::Array(rows) => rows,
            Value::Object(map) if map.is_empty() => Vec::new(),
            Value::String(text) if text.is_empty() => Vec::new(),
            Value::Object(_) | Value::String(_) => {
                return Err(unreadable("TypeError", "string indices must be integers"));
            }
            other => {
                let kind = python::type_name(&other);
                return Err(unreadable(
                    "TypeError",
                    try_text!("'", kind, "' object is not iterable")?,
                ));
            }
        };
        let mut checked = Vec::new();
        checked.try_reserve_exact(rows.len())?;
        for row in rows {
            subscripted(&row)?;
            let Value::Object(row) = row else {
                unreachable!("a row with an id is an object");
            };
            checked.push(row);
        }
        Ok(Some(checked))
    };
    let (fences, invariants, scenarios) = (
        rows_in("fences")?,
        rows_in("invariants")?,
        rows_in("scenarios")?,
    );
    let ids = || {
        [&fences, &invariants, &scenarios]
            .into_iter()
            .flatten()
            .flatten()
            .map(|row| held(row, "id"))
    };
    let keyed = |name: &str, rows: &Option<Vec<Object>>| {
        let Some(rows) = rows else {
            return Err(unreadable("KeyError", try_text!("'", name, "'")?));
        };
        let unhashable = rows.iter().find_map(|row| match held(row, "id") {
            Value::Array(_) => Some("list"),
            Value::Object(_) => Some("dict"),
            _ => None,
        });
        match unhashable {
            Some(kind) => Err(unreadable(
                "TypeError",
                try_text!("unhashable type: '", kind, "'")?,
            )),
            None => Ok(()),
        }
    };
    let judged = match section {
        Section::Invariants => &invariants,
        Section::Scenarios => &scenarios,
    };
    keyed(section.name(), judged)?;
    keyed("scenarios", &scenarios)?;
    let mut shared = None;
    for id in ids() {
        let mut seen = false;
        for other in ids() {
            if python::try_same(id, other)? {
                if seen {
                    let name = try_named(id)?;
                    if shared.as_ref().is_none_or(|earlier| name < *earlier) {
                        shared = Some(name);
                    }
                    break;
                }
                seen = true;
            }
        }
    }
    if let Some(shared) = shared {
        let rule = " to more than one row";
        let detail = try_text!(
            "chaos/ledger.json gives the id ",
            try_quoted(&shared)?,
            rule
        )?;
        return Err(Verdict::new(INVALID, detail));
    }
    let rows = judged.as_deref().unwrap_or_default();
    let named_row = |row: &Object| string(held(row, "id")) == Some(row_id);
    let Some(at) = rows.iter().position(named_row) else {
        return Err(Verdict::new(
            INVALID,
            try_text!(
                "no row ",
                try_quoted(row_id)?,
                " under ",
                section.name(),
                " in chaos/ledger.json"
            )?,
        ));
    };
    let row = match section {
        Section::Scenarios => rows[at].try_clone()?,
        Section::Invariants => invariants
            .expect("the judged section exists")
            .swap_remove(at),
    };
    Ok((row, scenarios.expect("the scenario section exists")))
}

/// What a judgement holds for its receipt once it ends, with a verdict or without one: the rows and the
/// evidence it reached, and whether the family decided.
#[derive(Default)]
struct Parts {
    row: Option<Object>,
    scenario: Option<Object>,
    evidence: Option<Evidence>,
    decided: bool,
}

fn decided(
    start: &Start<'_>,
    row_id: &Text,
    directory: Option<&Path>,
    family: &mut dyn Family,
    parts: &mut Parts,
    descriptors: (usize, usize),
) -> Result<(Code, Text), Verdict> {
    let section = family.section();
    let (row, scenarios) = rows_under(start.top, section, row_id, descriptors.0)?;
    let row = parts.row.insert(row);
    // The script's parser reads `--evidence=--` as an empty list, which is no path.
    let Some(directory) = directory else {
        let words = "TypeError: expected str, bytes or os.PathLike object, not list";
        return Err(fault(words));
    };
    let evidence = parts
        .evidence
        .insert(Evidence::open_under(directory, descriptors.1)?);
    evidence.read_as(family.frames());
    let names = evidence.header("scenario");
    let unhashable = match names {
        Value::Array(_) => Some("list"),
        Value::Object(_) => Some("dict"),
        _ => None,
    };
    if let Some(kind) = unhashable {
        return Err(fault(&try_format(format_args!(
            "TypeError: unhashable type: '{kind}'"
        ))?));
    }
    for row in scenarios {
        if python::try_same(held(&row, "id"), names)? {
            parts.scenario = Some(row);
            break;
        }
    }
    if let Some(problem) = evidence.problem() {
        return Err(problem.try_clone()?);
    }
    let Some(scenario) = &parts.scenario else {
        let detail = try_text!(
            "run.json names scenario ",
            try_shown(names)?,
            ", which the ledger lacks"
        )?;
        return Err(Verdict::new(INVALID, detail));
    };
    evidence.check(scenario)?;
    let id = held(scenario, "id");
    match section {
        Section::Invariants => {
            let listed = match held(scenario, "invariants") {
                Value::Array(listed) => listed.iter().any(|name| string(name) == Some(row_id)),
                _ => false,
            };
            if !listed {
                let detail = try_text!(row_id, " does not apply to scenario ", try_named(id)?)?;
                return Err(Verdict::new(INVALID, detail));
            }
        }
        Section::Scenarios if string(id) != Some(row_id) => {
            let detail = try_text!("the evidence is a run of ", try_shown(id)?)?;
            return Err(Verdict::new(INVALID, detail));
        }
        Section::Scenarios => {}
    }
    parts.decided = true;
    family.decide(row, scenario, evidence)
}

/// `extension` gives the members the family adds to the receipt's key.
///
/// # Errors
///
/// `extension` returns the `INVALID` verdict of a judge fault that names the family's first member
/// under a name of [`KEY`].
fn extension(family: &dyn Family) -> Result<Object, Verdict> {
    let members = family.key();
    let own = |(name, _): &&(Text, Value)| KEY.iter().any(|written| *name == *written);
    let refused = members.iter().find(own).map(|(name, _)| quoted(name));
    match refused {
        Some(name) => {
            let tail = ", a member the receipt writes itself";
            Err(fault(&format!("the family's key names {name}{tail}")))
        }
        None => Ok(members),
    }
}

/// `ascii` writes each code point above U+007F as `\xXX`, `\uXXXX` or `\UXXXXXXXX`.
pub(super) fn ascii(text: &Text) -> String {
    let mut out = String::new();
    for code in text.code_points() {
        match code {
            0..0x80 => out.extend(char::from_u32(code)),
            0x80..0x100 => out.push_str(&format!("\\x{code:02x}")),
            0x100..0x1_0000 => out.push_str(&format!("\\u{code:04x}")),
            _ => out.push_str(&format!("\\U{code:08x}")),
        }
    }
    out
}

/// `filed` resolves a relative `name` from `folder` and an absolute `name` from the root. After
/// exclusive creation, `filed` sets `*created` to `true`. With a handler in `arming`, `filed`
/// passes it [`Stage::Receipt`] ahead of the creation, with `cannot` as the line for descriptor 2,
/// and [`Stage::Created`] right behind the creation, with no allocation between the creation and
/// that call. `filed` then
/// writes `text` followed by a line feed and closes the file. If both operations fail, `filed` returns
/// the write error.
fn filed(
    folder: &File,
    name: &OsStr,
    text: &str,
    created: &mut bool,
    cannot: &str,
    arming: Option<&dyn Fn(Stage<'_>)>,
) -> io::Result<()> {
    if let Some(arming) = arming {
        arming(Stage::Receipt {
            descriptor: libc::STDERR_FILENO,
            line: cannot.to_owned(),
            exit: INVALID.exit(),
            folder: folder.as_fd(),
            name,
        });
    }
    let mut file = created_under(folder.as_fd(), name)?;
    *created = true;
    if let Some(arming) = arming {
        arming(Stage::Created);
    }
    let written = file.write_all(format!("{text}\n").as_bytes());
    let closed = close(file);
    written.and(closed)
}

/// Why the digest of the judges' sources in the judged tree is not read: the class Python 3.9
/// gives the error and the words of its `str`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unhashed {
    pub class: &'static str,
    pub words: Text,
}

/// What [`judge_armed`] passes its handler as the judgement moves through its stages. The
/// handler uses `Fault` to arm the allocator's line and exit for a refused allocation, and the
/// receipt stages to manage the removal of a created receipt.
pub enum Stage<'a> {
    /// On allocation failure, the armed allocator writes `line` on `descriptor` and exits with
    /// `exit` for complete or empty output. `cannot` is the head of the line the script's
    /// `warn` writes on descriptor 2 where `line` cannot be written:
    /// `<row>: cannot report the verdict: `.
    Fault {
        descriptor: libc::c_int,
        line: String,
        exit: u8,
        cannot: Option<String>,
    },
    /// The judgement is about to create the receipt `name` in `folder`. The handler prepares a
    /// record with the members of [`Stage::Fault`] that also removes `name` from `folder`, and
    /// installs it at [`Stage::Created`].
    Receipt {
        descriptor: libc::c_int,
        line: String,
        exit: u8,
        folder: BorrowedFd<'a>,
        name: &'a OsStr,
    },
    /// The receipt exists. The handler installs the prepared record without allocating.
    Created,
    /// The judgement reported the verdict or removed the receipt. The handler ends the removal
    /// that the installed record owes, without allocating.
    Settled,
}

fn armed(arming: Option<&dyn Fn(Stage<'_>)>, descriptor: libc::c_int, line: &str, exit: u8) {
    armed_with(arming, descriptor, line, exit, None);
}

fn armed_with(
    arming: Option<&dyn Fn(Stage<'_>)>,
    descriptor: libc::c_int,
    line: &str,
    exit: u8,
    cannot: Option<String>,
) {
    if let Some(arming) = arming {
        arming(Stage::Fault {
            descriptor,
            line: line.to_owned(),
            exit,
            cannot,
        });
    }
}

/// The class of the exception the script's interpreter raises at a refused allocation.
const MEMORY: &str = "MemoryError";

/// `UNCAUGHT` holds the traceback header and the exception line for a `MemoryError` that
/// escapes the script's `main` while it hashes the judge's sources at the start, while it
/// opens the receipt's directory, or in the digest pass.
const UNCAUGHT: &str = "Traceback (most recent call last):\nMemoryError\n";

/// `uncaught` writes [`UNCAUGHT`] on `err` and gives the interpreter's exit for an exception
/// that escapes `main`: 1 if writing and flushing succeed or either fails with `EBADF`, the
/// error of a standard error absent at the start, which the interpreter holds as `None`; 120
/// for any other write or flush error, the interpreter's exit with text it cannot flush.
fn uncaught(err: &mut dyn Write) -> u8 {
    let written = err
        .write_all(UNCAUGHT.as_bytes())
        .and_then(|()| err.flush());
    match written {
        Err(error) if error.raw_os_error() != Some(libc::EBADF) => 120,
        _ => 1,
    }
}

/// `judge` runs one judgement of the row that `args` name and returns the exit code: the verdict's,
/// 2 for a rejected start or a reporting failure, the exit of [`refused_usage`] for a command
/// line the argument reader refuses, or 1 where a reservation for an evidence file's read
/// fails in the digest pass ([`traced`]) or a reservation fails while the judges' sources are
/// hashed at the start, which the script's interpreter ends with a traceback whose last line is
/// `MemoryError`, or 120 if writing or flushing that traceback fails with an error other than
/// `EBADF` ([`uncaught`]). `judge` reads the digest of the judges' sources under `start.top`
/// ahead of the ledger: a failed read, and a digest other than the build's, end the start with
/// `<row>: cannot read the judge: <class>: <words>` on `err` and exit 2. When `args` request a
/// receipt, `judge` creates it exclusively, writes it
/// and closes it before writing the verdict. `judge` writes the whole verdict line to `out` and flushes
/// `out`. If any step fails after receipt creation, `judge` tries once to remove the receipt's name
/// from the opened receipt directory and returns 2 whether or not the removal succeeds.
///
/// Where the system refuses the memory for the parsed form of an evidence document
/// ([`interpreter::exhaust`]), `judge` reports the `INVALID` verdict of a judge fault,
/// `judge fault: MemoryError: `, as the script's handler does around the decision.
///
/// The caller sets the disposition of `SIGXFSZ` as the module states, so that a write past the soft
/// file size limit fails with `EFBIG` and reaches this removal.
///
/// `judge` wraps the usage block for the `COLUMNS` of the environment, or for 80 columns.
pub fn judge(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    judge_on(start, args, family, out, err, None)
}

/// `judge_on` is [`judge`] with `terminal`, the columns of the terminal on standard output, for
/// which it wraps the usage block where `COLUMNS` supplies no positive integer.
pub fn judge_on(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: Option<u16>,
) -> u8 {
    judged_on(start, args, family, out, err, terminal, None)
}

/// `judge_armed` is [`judge_on`] for the judge tool's root: it passes `arming` the [`Stage`] of
/// each stage the judgement enters, with which the root arms the binary's allocator.
/// `judge_armed` alone delivers stages to a handler.
pub fn judge_armed(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: Option<u16>,
    arming: &dyn Fn(Stage<'_>),
) -> u8 {
    judged_on(start, args, family, out, err, terminal, Some(arming))
}

fn judged_on(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    terminal: Option<u16>,
    arming: Option<&dyn Fn(Stage<'_>)>,
) -> u8 {
    let hashed = || {
        judges::tree_digest_reserving(LIBRARY, start.top).map_err(|error| match error {
            // A refused reservation of the hasher is an error of kind `OutOfMemory` without a
            // number, which the script's interpreter raises as `MemoryError`.
            judges::TreeError::Io { error, .. }
                if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none() =>
            {
                Unhashed {
                    class: MEMORY,
                    words: Text::from(""),
                }
            }
            judges::TreeError::Io { path, error } => Unhashed {
                class: class_of(&error),
                words: words_of(&error, Some(&locale::decode(path.as_os_str()))),
            },
            other => Unhashed {
                class: "ValueError",
                words: Text::from(other.to_string()),
            },
        })
    };
    let width = columns(std::env::var_os("COLUMNS").as_deref(), terminal);
    judged(start, args, family, out, err, &hashed, width, arming)
}

/// `judge_hashed` is [`judge`] with `hashed`, which gives the digest of the judges' sources in the
/// judged tree or the error that left them unread. A caller that judges a tree without the tool's
/// sources passes a `hashed` that gives the build's digest, [`judges::digest`] of [`LIBRARY`].
///
/// An error at the start, and a digest that differs from the digest the build compiled in, end the
/// start with `cannot read the judge` and exit 2. `judge_hashed` calls `hashed` again behind the
/// decision: another digest is the invalid verdict `a judge file changed while the judge ran`, and
/// an error is a verdict that cannot be reported.
pub fn judge_hashed(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    hashed: &dyn Fn() -> Result<String, Unhashed>,
) -> u8 {
    let width = columns(std::env::var_os("COLUMNS").as_deref(), None);
    judge_within(start, args, family, out, err, hashed, width)
}

/// The script's `main` catches `OSError` alone around the digests, so its interpreter ends a
/// refused reservation there with a traceback, whose last line is `MemoryError`, and exit 1. For
/// an `unread` of [`ReadError::Memory`], `traced` gives the exit of [`uncaught`] on `err`.
fn traced(unread: Option<&ReadError>, err: &mut dyn Write) -> Option<u8> {
    matches!(unread, Some(ReadError::Memory)).then(|| uncaught(err))
}

/// `refused_usage` writes the usage block `block` and the error line `error` as the script's
/// argument reader writes them through `sys.stderr`, and returns `INVALID.exit()` when both
/// writes and flushes succeed. `refused_usage` treats `EBADF` while writing or flushing `block`
/// on `err` as a standard error closed at startup, which the interpreter holds as `None`: the
/// reader then writes the block to standard output and no error line. If writing or flushing
/// `block` on `out` also yields `EBADF`, `refused_usage` returns `INVALID.exit()`. Every
/// remaining write or flush failure returns 120, the interpreter's exit with text it cannot flush.
fn refused_usage(out: &mut dyn Write, err: &mut dyn Write, block: &str, error: &str) -> u8 {
    let closed = |error: &io::Error| error.raw_os_error() == Some(libc::EBADF);
    let put = |stream: &mut dyn Write, text: &str| {
        stream
            .write_all(text.as_bytes())
            .and_then(|()| stream.flush())
    };
    let line = format!("{}\n", error.strip_suffix('\n').unwrap_or(error));
    let written = match put(err, block) {
        Err(error) if closed(&error) => match put(out, block) {
            Err(error) if closed(&error) => Ok(()),
            written => written,
        },
        written => written.and_then(|()| put(err, &line)),
    };
    match written {
        Ok(()) => INVALID.exit(),
        Err(_) => 120,
    }
}

/// `judge_within` is [`judge_hashed`] with the usage block wrapped at `width` columns, whatever
/// `COLUMNS` holds: 78 is the width of `argparse` for 80 columns. A caller that replays a
/// recorded start passes the recorder's width.
pub fn judge_within(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    hashed: &dyn Fn() -> Result<String, Unhashed>,
    width: usize,
) -> u8 {
    judged(start, args, family, out, err, hashed, width, None)
}

/// `judged` is [`judge_within`] with `arming`, the handler of [`judge_armed`]. Stage
/// construction requires `Some(arming)`; with `None`, `judged` calls `Family::scope` only after
/// the decision.
#[expect(
    clippy::too_many_arguments,
    reason = "the one body of the module's entries takes each entry's arguments"
)]
fn judged(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
    hashed: &dyn Fn() -> Result<String, Unhashed>,
    width: usize,
    arming: Option<&dyn Fn(Stage<'_>)>,
) -> u8 {
    let tool = start.tool;
    let started = format!("start the judge as {tool} <row-id> --evidence DIR [--receipt FILE]");
    let block = usage(tool, width);
    let reader = Reader::new(
        tool,
        block.trim_end_matches('\n'),
        &started,
        Prefixes::Refuse,
        &OPTIONS,
    );
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        refusal => {
            let mut exit = INVALID.exit();
            if let Parsed::Refused { text, .. } = &refusal
                && let Some(error) = text.strip_prefix(block.as_str())
            {
                exit = refused_usage(out, err, &block, error);
            }
            let _ = err.write(format!("{started}\n").as_bytes());
            return exit;
        }
    };
    let warn = |err: &mut dyn Write, line: Text| drop(err.write(format!("{line}\n").as_bytes()));
    let row_id = locale::argument(values.get("row").expect("the row is required"));
    super::forms::prepare_decision();
    armed(arming, libc::STDERR_FILENO, UNCAUGHT, 1);
    let compiled = judges::digest(LIBRARY).expect("the build hashes the judges' directory");
    let hashed_first = hashed();
    let loaded = match hashed_first {
        Ok(loaded) if loaded == compiled => loaded,
        Ok(_) => {
            let words = ": cannot read the judge: ValueError: the judge was not built from the \
                         sources its tree holds";
            warn(err, text!(row_id, words));
            return INVALID.exit();
        }
        Err(unread) if unread.class == MEMORY => return uncaught(err),
        Err(unread) => {
            let head = ": cannot read the judge: ";
            warn(err, text!(row_id, head, unread.class, ": ", unread.words));
            return INVALID.exit();
        }
    };
    let directory = values.get("--evidence").expect("--evidence is required");
    let asked = values.get("--receipt").map(locale::argument);
    // The script's parser reads `--receipt=--` as an empty list, which asks for no receipt.
    let folder = match asked.filter(|path| !path.is_empty() && *path != "--") {
        None => None,
        Some(path) => match receipt_place(start.top, &path) {
            Ok((folder, name, depth)) => Some(((folder, name), depth)),
            Err(refused) => {
                let head = ": refused the receipt path: ";
                warn(err, text!(row_id, head, refused.class, ": ", refused.words));
                return INVALID.exit();
            }
        },
    };
    if directory != "--"
        && let Err(error) = entered(Path::new(directory))
        && error.kind() == io::ErrorKind::NotFound
    {
        let (head, named) = (": refused the evidence path: ", locale::argument(directory));
        let words = words_of(&error, Some(&named));
        warn(err, text!(row_id, head, class_of(&error), ": ", words));
        return INVALID.exit();
    }
    let mut parts = Parts::default();
    // The script's interpreter opens the ledger as its lowest free descriptor: 3, or 4 where the
    // receipt's directory holds 3, which it does at an even number of directories below
    // `chaos/receipts`.
    let descriptor = match &folder {
        Some((_, depth)) if depth % 2 == 0 => 4,
        _ => 3,
    };
    let file_descriptor = 4 + usize::from(folder.is_some());
    let folder = folder.map(|(folder, _)| folder);
    let directory = Some(Path::new(directory)).filter(|path| path.as_os_str() != "--");
    let descriptors = (descriptor, file_descriptor);
    let cannot = format!(
        "{}\n",
        text!(row_id, ": cannot report the verdict: ", MEMORY)
    );
    // The script files the receipt of a judge fault and reports its verdict. With a receipt
    // requested and `arming.is_some()`, the allocator holds a reserve through the stage and
    // releases it at the first refused allocation on a thread outside `unyielding`; `short()`
    // reports that refusal after
    // `decided` returns. During this decision a reservation receives the retry's error
    // and can return a judge fault with the evidence already read.
    let reserving = arming.is_some() && folder.is_some();
    if reserving {
        armed(arming, libc::STDERR_FILENO, &cannot, INVALID.exit());
        reserve();
    } else if arming.is_some() {
        let detail = match family.scope() {
            Some(scope) => text!("judge fault: MemoryError: ; ", scope),
            None => Text::from("judge fault: MemoryError: "),
        };
        let faulted = ascii(&text!(row_id, ": ", INVALID.word(), ": ", detail, "\n"));
        let cannot = text!(row_id, ": cannot report the verdict: ").to_string();
        let (descriptor, exit) = (libc::STDOUT_FILENO, INVALID.exit());
        armed_with(arming, descriptor, &faulted, exit, Some(cannot));
    }
    // `interpreter::exhausted()` clears the thread's exhaustion flag so an earlier judgement
    // cannot affect the check after `decided`.
    let _ = interpreter::exhausted();
    let mut decide = || decided(start, &row_id, directory, family, &mut parts, descriptors);
    let verdict = if reserving {
        fallible(decide)
    } else {
        decide()
    };
    // The script catches a `MemoryError` raised from the ledger's read to the decision as a
    // judge fault. A refused parse of an evidence document already gave that verdict, so the
    // call to `interpreter::exhausted()` clears the exhaustion flag; `short()` replaces the
    // decision's verdict with a judge fault if an allocation refusal released the reserve.
    let _ = interpreter::exhausted();
    let verdict = match reserving && short() {
        true => Err(fault("MemoryError: ")),
        false => verdict,
    };
    let (mut code, mut detail) = match verdict {
        Ok(decided) => decided,
        Err(verdict) => verdict.into_parts(),
    };
    armed(arming, libc::STDERR_FILENO, UNCAUGHT, 1);
    let unread = parts
        .evidence
        .as_mut()
        .and_then(|evidence| evidence.digests().err());
    if let Some(exit) = traced(unread.as_ref(), err) {
        return exit;
    }
    if let Some(error) = &unread {
        let head = "an evidence file could not be read for the receipt's digest: ";
        (code, detail) = (INCOMPLETE, cut(&text!(head, error.sentence()), 600));
    }
    armed(arming, libc::STDERR_FILENO, &cannot, INVALID.exit());
    let rehashed = hashed();
    if let Ok(after) = &rehashed
        && loaded != *after
    {
        let changed = "a judge file changed while the judge ran";
        (code, detail) = (INVALID, Text::from(changed));
    }
    let mut added = Object::new();
    if code != INVALID && parts.decided {
        match extension(family) {
            Ok(members) => added = members,
            Err(refused) if unread.is_none() => {
                (code, detail) = refused.into_parts();
            }
            Err(_) => {}
        }
    }
    if let Some(scope) = family.scope() {
        detail = text!(detail, "; ", scope);
    }
    let receipt = folder.as_ref().map(|_| {
        let judged = Judged {
            row_id: &row_id,
            row: parts.row.as_ref(),
            scenario: parts.scenario.as_ref(),
            evidence: parts.evidence.as_ref(),
            code,
            detail: &detail,
        };
        let mut receipt = receipt_for(start, &judged, &stamp_now());
        if let Some(Value::Object(key)) = receipt.get_mut("key") {
            for (name, member) in added.into_members() {
                key.insert(name, member);
            }
        }
        json::indented_by_nonfinite(&Value::Object(receipt), 2)
    });
    let mut created = false;
    let filed = match folder.as_ref().zip(receipt.as_deref()) {
        Some(_) if rehashed.is_err() => Ok(()),
        Some(((folder, name), text)) => filed(folder, name, text, &mut created, &cannot, arming),
        None => Ok(()),
    };
    // The script writes the receipt with sorted member names, and its `rows` map holds the judged
    // row's id, a string, beside the scenario row's id. The interpreter raises `TypeError` when it
    // sorts a string with an id of another type, after it has created the receipt.
    let mixed = parts.scenario.as_ref().map(|row| held(row, "id"));
    let unsorted = folder.is_some() && mixed.is_some_and(|id| string(id).is_none());
    let reported = match (rehashed, filed, unsorted) {
        (Err(unread), _, _) => Err(unread.class),
        (_, Err(error), _) => Err(class_of(&error)),
        (_, Ok(()), true) => Err("TypeError"),
        (_, Ok(()), false) => {
            let line = text!(row_id, ": ", code.word(), ": ", detail, "\n");
            let written = out.write_all(ascii(&line).as_bytes());
            let flushed = written.and_then(|()| out.flush());
            if let (Ok(()), Some(arming)) = (&flushed, arming) {
                arming(Stage::Settled);
            }
            flushed.map_err(|error| class_of(&error))
        }
    };
    if let Err(class) = reported {
        if let Some((folder, name)) = folder.as_ref().filter(|_| created) {
            let _ = removed_under(folder.as_fd(), name);
        }
        if let Some(arming) = arming {
            arming(Stage::Settled);
        }
        warn(err, text!(row_id, ": cannot report the verdict: ", class));
        return INVALID.exit();
    }
    code.exit()
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "retry_tests.rs"]
mod retry_tests;
