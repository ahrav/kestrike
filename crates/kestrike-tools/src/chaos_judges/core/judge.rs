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
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::fixtures::close;
use crate::json::{self, Object, Text, Value};
use crate::python;
use crate::text::text;

use super::evidence::Evidence;
use super::read::entry_of;
use super::receipt::{Judged, KEY, Start, class_of, receipt_directory, receipt_for, stamp_now};
use super::values::{cut, fault, held, named, object, shown, string};
use super::{
    Code, INCOMPLETE, INVALID, LEDGER_BYTES, ParseError, ReadError, Verdict, parse, read_regular,
};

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

    /// `judge` calls `decide` on evidence that has passed [`Evidence::check`] against `scenario`.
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
}

const OPTIONS: [Opt; 4] = [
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
    Opt {
        names: &["--help", "-h"],
        kind: Kind::Help,
    },
];

fn unreadable(class: &str, words: &Text) -> Verdict {
    let detail = text!("chaos/ledger.json is unreadable: ", class, ": ", words);
    Verdict::new(INVALID, detail)
}

/// The rows of one ledger section, each with its `id`.
type Rows<'a> = Vec<(&'a Object, &'a Value)>;

/// `rows_of` reads the ledger `<top>/chaos/ledger.json` and gives the row `row_id` of `section` and the
/// scenario rows. Each row of the sections `fences`, `invariants` and `scenarios` is an object with an
/// `id`, and each id stands once. A section that is an empty object or an empty string holds no row.
///
/// # Errors
///
/// `rows_of` returns `INVALID` for a ledger that is unreadable or of another form, an id that two rows
/// share, and a `row_id` that `section` lacks. `rows_of` reads the sections in order: `fences`,
/// `invariants`, `scenarios`. In a section the first row at fault decides the error class: `TypeError`
/// for a non-object row, `KeyError` for a missing `id`.
pub fn rows_of(
    top: &Path,
    section: Section,
    row_id: &Text,
) -> Result<(Object, Vec<Object>), Verdict> {
    let path = top.join("chaos").join("ledger.json");
    let data = read_regular(None, &path, LEDGER_BYTES).map_err(|error| {
        let class = match &error {
            ReadError::System(error) => class_of(error),
            ReadError::Irregular(_) | ReadError::Large(..) => "OSError",
        };
        unreadable(class, &error.sentence())
    })?;
    let ledger = parse(&data).map_err(|error| match error {
        ParseError::Memory(_) => fault("MemoryError: "),
        error => unreadable(error.class(), &Text::from(error.to_string())),
    })?;
    let type_error = |words: &str| unreadable("TypeError", &Text::from(words));
    let key_error = |name: &str| unreadable("KeyError", &Text::from(format!("'{name}'")));
    let Value::Object(ledger) = ledger else {
        return Err(type_error("the ledger is no JSON object"));
    };
    let rows_in = |name: &str| -> Result<Option<Rows<'_>>, Verdict> {
        let listed = match ledger.get(name) {
            None => return Ok(None),
            Some(Value::Array(listed)) => listed.as_slice(),
            Some(Value::Object(members)) if members.is_empty() => &[],
            Some(Value::String(text)) if text.is_empty() => &[],
            Some(_) => return Err(type_error("a section is no list of rows")),
        };
        let with_id = |row| {
            let row = object(row).ok_or_else(|| type_error("a row is no object"))?;
            Ok((row, row.get("id").ok_or_else(|| key_error("id"))?))
        };
        listed
            .iter()
            .map(with_id)
            .collect::<Result<_, _>>()
            .map(Some)
    };
    let (fences, invariants, scenarios) = (
        rows_in("fences")?,
        rows_in("invariants")?,
        rows_in("scenarios")?,
    );
    let ids: Vec<&Value> = [&fences, &invariants, &scenarios]
        .into_iter()
        .flatten()
        .flatten()
        .map(|(_, id)| *id)
        .collect();
    let keyed = |name: &str, rows: &Option<Rows<'_>>| {
        let rows = rows.as_ref().ok_or_else(|| key_error(name))?;
        let unhashable =
            |(_, id): &(&Object, &Value)| matches!(id, Value::Array(_) | Value::Object(_));
        match rows.iter().any(unhashable) {
            true => Err(type_error("a row's id is a list or an object")),
            false => Ok(()),
        }
    };
    let judged = match section {
        Section::Invariants => invariants,
        Section::Scenarios => scenarios.clone(),
    };
    keyed(section.name(), &judged)?;
    keyed("scenarios", &scenarios)?;
    let (rows, scenarios) = (judged.unwrap_or_default(), scenarios.unwrap_or_default());
    let twice = |id: &&&Value| ids.iter().filter(|other| python::same(id, other)).count() > 1;
    if let Some(shared) = ids.iter().filter(twice).map(|id| named(id)).min() {
        let rule = " to more than one row";
        let detail = text!("chaos/ledger.json gives the id ", shared.repr(), rule);
        return Err(Verdict::new(INVALID, detail));
    }
    let named_row = |(_, id): &&(&Object, &Value)| string(id) == Some(row_id);
    let Some((row, _)) = rows.iter().find(named_row) else {
        let place = format!(" under {} in chaos/ledger.json", section.name());
        return Err(Verdict::new(
            INVALID,
            text!("no row ", row_id.repr(), place),
        ));
    };
    let scenarios = scenarios.into_iter().map(|(row, _)| row.clone());
    Ok(((*row).clone(), scenarios.collect()))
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
    directory: &Path,
    family: &mut dyn Family,
    parts: &mut Parts,
) -> Result<(Code, Text), Verdict> {
    let section = family.section();
    let (row, scenarios) = rows_of(start.top, section, row_id)?;
    let row = parts.row.insert(row);
    let evidence = parts.evidence.insert(Evidence::open(directory)?);
    let names = held(evidence.run(), "scenario").clone();
    if matches!(names, Value::Array(_) | Value::Object(_)) {
        return Err(fault("the run record's scenario is a list or an object"));
    }
    let named_by_run = |row: &Object| string(held(row, "id")) == string(&names);
    parts.scenario = match &names {
        Value::String(_) => scenarios.into_iter().find(named_by_run),
        _ => None,
    };
    if let Some(problem) = evidence.problem() {
        return Err(problem.clone());
    }
    let Some(scenario) = &parts.scenario else {
        let detail = text!(
            "run.json names scenario ",
            shown(&names),
            ", which the ledger lacks"
        );
        return Err(Verdict::new(INVALID, detail));
    };
    evidence.check(scenario)?;
    let id = named(held(scenario, "id"));
    match section {
        Section::Invariants => {
            let listed = match held(scenario, "invariants") {
                Value::Array(listed) => listed.iter().any(|name| string(name) == Some(row_id)),
                _ => false,
            };
            if !listed {
                let detail = text!(row_id, " does not apply to scenario ", id);
                return Err(Verdict::new(INVALID, detail));
            }
        }
        Section::Scenarios if id != *row_id => {
            let detail = text!("the evidence is a run of ", id.repr());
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
    let refused = members.iter().find(own).map(|(name, _)| name.repr());
    match refused {
        Some(name) => {
            let tail = ", a member the receipt writes itself";
            Err(fault(&format!("the family's key names {name}{tail}")))
        }
        None => Ok(members),
    }
}

/// `ascii` writes each code point above U+007F as `\xXX`, `\uXXXX` or `\UXXXXXXXX`.
fn ascii(text: &Text) -> String {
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

/// `filed` creates the receipt `name` in `folder` exclusively, records the created path in `created`,
/// writes `text` followed by a line feed and closes the file. If both operations fail, `filed` returns
/// the write error.
fn filed(folder: &File, name: &OsStr, text: &str, created: &mut Option<PathBuf>) -> io::Result<()> {
    let path = entry_of(folder.as_fd()).join(name);
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o644)
        .open(&path)?;
    *created = Some(path);
    let written = file.write_all(format!("{text}\n").as_bytes());
    let closed = close(file);
    written.and(closed)
}

/// `judge` runs one judgement of the row that `args` name and returns the exit code: the verdict's, or
/// 2 for a rejected start or a reporting failure. When the argument reader refuses the arguments,
/// `judge` writes the reader's `<tool>: error: <words>` line and then the start line to `err`, each
/// refusal line in one write. When `args` request a receipt, `judge` creates it exclusively, writes it
/// and closes it before writing the verdict. `judge` writes the whole verdict line to `out` and flushes
/// `out`. If any step fails after receipt creation, `judge` tries once to remove the receipt's name
/// from the opened receipt directory and returns 2 whether or not the removal succeeds.
///
/// The caller sets the disposition of `SIGXFSZ` as the module states, so that a write past the soft
/// file size limit fails with `EFBIG` and reaches this removal.
pub fn judge(
    start: &Start<'_>,
    args: &[OsString],
    family: &mut dyn Family,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut warn = |line: Text| drop(err.write(format!("{line}\n").as_bytes()));
    let tool = start.tool;
    let usage = format!("start the judge as {tool} <row-id> --evidence DIR [--receipt FILE]");
    let reader = Reader::new(tool, &usage, &usage, Prefixes::Refuse, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        refusal => {
            if let Parsed::Refused { text, .. } = &refusal
                && let Some(error) = text.strip_prefix(&format!("{usage}\n"))
            {
                warn(Text::from(error.trim_end_matches('\n')));
            }
            warn(Text::from(usage.as_str()));
            return INVALID.exit();
        }
    };
    let row_id = Text::from_os(values.get("row").expect("the row is required"));
    let directory = values.get("--evidence").expect("--evidence is required");
    let asked = values.get("--receipt").map(Text::from_os);
    let folder = match asked.filter(|path| !path.is_empty()) {
        None => None,
        Some(path) => match receipt_directory(start.top, &path) {
            Ok(folder) => Some(folder),
            Err(refused) => {
                let head = ": refused the receipt path: ";
                warn(text!(row_id, head, refused.class, ": ", refused.words));
                return INVALID.exit();
            }
        },
    };
    let mut parts = Parts::default();
    let verdict = decided(start, &row_id, Path::new(directory), family, &mut parts);
    let (mut code, mut detail) = match verdict {
        Ok(decided) => decided,
        Err(verdict) => (verdict.code(), verdict.detail().clone()),
    };
    let unread = parts
        .evidence
        .as_mut()
        .and_then(|evidence| evidence.digests().err());
    if let Some(error) = &unread {
        let head = "an evidence file could not be read for the receipt's digest: ";
        (code, detail) = (INCOMPLETE, cut(&text!(head, error.sentence()), 600));
    }
    let mut added = Object::new();
    if code != INVALID && parts.decided {
        match extension(family) {
            Ok(members) => added = members,
            Err(refused) if unread.is_none() => {
                (code, detail) = (refused.code(), refused.detail().clone());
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
    let mut created: Option<PathBuf> = None;
    let filed = match folder.as_ref().zip(receipt.as_deref()) {
        Some(((folder, name), text)) => filed(folder, name, text, &mut created),
        None => Ok(()),
    };
    let reported = filed.and_then(|()| {
        let line = text!(row_id, ": ", code.word(), ": ", detail, "\n");
        out.write_all(ascii(&line).as_bytes())?;
        out.flush()
    });
    if let Err(error) = reported {
        if let Some(path) = created {
            let _ = fs::remove_file(path);
        }
        warn(text!(
            row_id,
            ": cannot report the verdict: ",
            class_of(&error)
        ));
        return INVALID.exit();
    }
    code.exit()
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
