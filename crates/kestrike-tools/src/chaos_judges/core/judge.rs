//! A judge's whole run: it reads its arguments, its own row and the scenario row the run names from the
//! ledger of its tree, checks the run record, decides, binds every listed evidence file to its digest,
//! writes the receipt as a new file and prints the verdict line.
//!
//! Every start that is no judgement of a row exits 2: a refused argument, a request for help and a
//! refused receipt path. A verdict that cannot be printed or whose receipt cannot be written exits 2 and
//! leaves no receipt.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::json::{self, Object, Text, Value};
use crate::python;
use crate::text::text;

use super::evidence::Evidence;
use super::receipt::{Judged, Start, receipt_directory, receipt_for, stamp_now};
use super::values::{cut, fault, held, named, object, shown, string};
use super::{Code, INCOMPLETE, INVALID, LEDGER_BYTES, Verdict, parse, read_regular};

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

    /// # Errors
    ///
    /// The verdict that ends the judgement ahead of a decided check.
    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict>;

    /// The members a receipt's key gains for a verdict other than invalid.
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

/// `rows_of` reads the ledger `<top>/chaos/ledger.json` and gives the row `row_id` of `section` and the
/// scenario rows. Each row of the sections `fences`, `invariants` and `scenarios` is an object with an
/// `id`, and each id stands once.
///
/// # Errors
///
/// `rows_of` returns `INVALID` for a ledger that is unreadable or of another form, an id that two rows
/// share, and a `row_id` that `section` lacks.
pub fn rows_of(
    top: &Path,
    section: Section,
    row_id: &Text,
) -> Result<(Object, Vec<Object>), Verdict> {
    let path = top.join("chaos").join("ledger.json");
    let data = read_regular(None, &path, LEDGER_BYTES)
        .map_err(|error| unreadable("OSError", &error.sentence()))?;
    let ledger =
        parse(&data).map_err(|error| unreadable(error.class(), &Text::from(error.to_string())))?;
    let type_error = |words: &str| unreadable("TypeError", &Text::from(words));
    let Value::Object(ledger) = ledger else {
        return Err(type_error("the ledger is no JSON object"));
    };
    let rows_in = |name: &str, required: bool| -> Result<Vec<&Object>, Verdict> {
        let listed = match ledger.get(name) {
            Some(Value::Array(listed)) => listed.as_slice(),
            None if !required => &[],
            None => return Err(unreadable("KeyError", &Text::from(format!("'{name}'")))),
            Some(_) => return Err(type_error("a section is no list of rows")),
        };
        let row = |row| object(row).ok_or_else(|| type_error("a row is no object"));
        listed.iter().map(row).collect()
    };
    let mut ids: Vec<&Value> = Vec::new();
    for name in ["fences", "invariants", "scenarios"] {
        for row in rows_in(name, false)? {
            ids.push(
                row.get("id")
                    .ok_or_else(|| unreadable("KeyError", &Text::from("'id'")))?,
            );
        }
    }
    let keyed = |name: &str| -> Result<Vec<&Object>, Verdict> {
        let rows = rows_in(name, true)?;
        let unhashable =
            |row: &&Object| matches!(held(row, "id"), Value::Array(_) | Value::Object(_));
        match rows.iter().any(unhashable) {
            true => Err(type_error("a row's id is a list or an object")),
            false => Ok(rows),
        }
    };
    let (rows, scenarios) = (keyed(section.name())?, keyed("scenarios")?);
    let twice = |id: &&&Value| ids.iter().filter(|other| python::equal(id, other)).count() > 1;
    let mut shared: Vec<Text> = ids.iter().filter(twice).map(|id| named(id)).collect();
    shared.sort();
    if let Some(shared) = shared.first() {
        let rule = " to more than one row";
        let detail = text!("chaos/ledger.json gives the id ", shared.repr(), rule);
        return Err(Verdict::new(INVALID, detail));
    }
    let named_row = |row: &&&Object| string(held(row, "id")) == Some(row_id);
    let Some(row) = rows.iter().find(named_row) else {
        let place = format!(" under {} in chaos/ledger.json", section.name());
        return Err(Verdict::new(
            INVALID,
            text!("no row ", row_id.repr(), place),
        ));
    };
    Ok(((*row).clone(), scenarios.into_iter().cloned().collect()))
}

/// What a judgement holds for its receipt once it ends, with a verdict or without one.
#[derive(Default)]
struct Held {
    row: Option<Object>,
    scenario: Option<Object>,
    evidence: Option<Evidence>,
}

fn decided(
    start: &Start<'_>,
    row_id: &Text,
    directory: &Path,
    family: &mut dyn Family,
    held_parts: &mut Held,
) -> Result<(Code, Text), Verdict> {
    let section = family.section();
    let (row, scenarios) = rows_of(start.top, section, row_id)?;
    let row = held_parts.row.insert(row);
    let evidence = held_parts.evidence.insert(Evidence::open(directory)?);
    let names = held(evidence.run(), "scenario").clone();
    if matches!(names, Value::Array(_) | Value::Object(_)) {
        return Err(fault("the run record's scenario is a list or an object"));
    }
    let found = scenarios
        .into_iter()
        .find(|row| string(held(row, "id")) == string(&names));
    held_parts.scenario = found;
    if let Some(problem) = evidence.problem() {
        return Err(problem.clone());
    }
    let Some(scenario) = &held_parts.scenario else {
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
    family.decide(row, scenario, evidence)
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

fn class_of(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::BrokenPipe => "BrokenPipeError",
        _ => "OSError",
    }
}

/// `judge` runs one judgement of the row that `args` name and returns the exit code: the verdict's, or
/// 2 for a start that is no judgement and for a verdict that could not be reported. The verdict line
/// goes to `out` whole and each refusal line to `err` in one write. A receipt is created exclusively,
/// and one whose verdict line fails to print is removed again.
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
    let Parsed::Run(values) = reader.parse(args) else {
        warn(Text::from(usage.as_str()));
        return INVALID.exit();
    };
    let value = |name: &str| values.get(name).map(Text::from_os);
    let (Some(row_id), Some(directory)) = (value("row"), values.get("--evidence")) else {
        warn(Text::from(usage.as_str()));
        return INVALID.exit();
    };
    let folder = match value("--receipt").filter(|path| !path.is_empty()) {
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
    let mut parts = Held::default();
    let verdict = decided(start, &row_id, Path::new(directory), family, &mut parts);
    let (mut code, mut detail) = match verdict {
        Ok(decided) => decided,
        Err(verdict) => (verdict.code(), verdict.detail().clone()),
    };
    if let Some(evidence) = &mut parts.evidence
        && let Err(error) = evidence.digests()
    {
        let head = "an evidence file could not be read for the receipt's digest: ";
        (code, detail) = (INCOMPLETE, cut(&text!(head, error.sentence()), 600));
    }
    if let Some(scope) = family.scope() {
        detail = text!(detail, "; ", scope);
    }
    let mut created: Option<PathBuf> = None;
    let mut reported = || -> io::Result<()> {
        if let Some((folder, name)) = &folder {
            let judged = Judged {
                row_id: &row_id,
                row: parts.row.as_ref(),
                scenario: parts.scenario.as_ref(),
                evidence: parts.evidence.as_ref(),
                code,
                detail: &detail,
            };
            let mut receipt = receipt_for(start, &judged, &stamp_now());
            if code != INVALID
                && let Some(Value::Object(key)) = receipt.get_mut("key")
            {
                for (name, member) in family.key().into_members() {
                    key.insert(name, member);
                }
            }
            let text = json::indented_by_nonfinite(&Value::Object(receipt), 2);
            let path = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd())).join(name);
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .mode(0o644)
                .open(&path)?;
            created = Some(path);
            file.write_all(format!("{text}\n").as_bytes())?;
        }
        let line = text!(row_id, ": ", code.word(), ": ", detail, "\n");
        out.write_all(ascii(&line).as_bytes())
    };
    if let Err(error) = reported() {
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
