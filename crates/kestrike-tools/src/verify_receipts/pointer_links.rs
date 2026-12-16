//! The forms by which a ledger entry names a record of the obligation catalog. A row names its
//! selection in its `judge`, a lane-backed property its record in its `intent.ref`, and a held
//! property's `check` names the record with the commit its lane judged. [`record`] finds the
//! named record in a catalog. [`judge_of`] is the one reading of a judge's words: the pointer
//! rule and the command `row` both take a row's judge through it.

use super::fault::Fault;
use super::records::records_of;
use crate::json::{Object, Text, Value};

/// The forms of a row's judge.
pub(super) const JUDGE_FORM: &str = "`scripts/tool.sh verify-receipts row --ledger <ledger path> [--project <project path>] --row <row id> --job <lane>` and a selection, `--record <record id>` or `--package <package> --target <target>` with `--test <test id>` once or more, each value a word of `[A-Za-z0-9_./:-]` that opens with no `-` and each test an id of `[A-Za-z0-9_:]` named once";
/// The words every judge opens with.
const OPENING: [&str; 3] = ["scripts/tool.sh", "verify-receipts", "row"];
/// The opening of an `intent.ref` that links a property to a record.
pub(super) const REF_FORM: &str = "verification/obligations.json, record ";
/// The two statuses a lane-backed property reads.
pub(super) const UNCHECKED: &str = "unchecked";
pub(super) const HELD_BOUNDED: &str = "held-bounded";
/// The members of a held property that its credit writes and its record file holds.
pub(super) const KEPT: [&str; 3] = ["status", "bounds", "check"];

/// `text` is the member `name` of `holder` where it is a text.
pub(super) fn text<'a>(holder: &'a Object, name: &str) -> Option<&'a str> {
    match holder.get(name) {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// `texts` lends the items of `value` where it is an array of texts.
pub(super) fn texts(value: Option<&Value>) -> Option<Vec<&str>> {
    let Some(Value::Array(items)) = value else {
        return None;
    };
    let texts = items.iter().map(|item| match item {
        Value::String(text) => text.to_str(),
        _ => None,
    });
    texts.collect()
}

/// What a judge selects: one record of the obligation catalog, or exact tests of one cargo
/// target, which the `workspace` lane alone reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection<'a> {
    Record(&'a str),
    Exact {
        package: &'a str,
        target: &'a str,
        tests: Vec<&'a str>,
    },
}

/// What a row's judge names. `project` is the project file the judge names, and `None` for the
/// `project.yaml` beside the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Judge<'a> {
    pub ledger: &'a str,
    pub project: Option<&'a str>,
    pub row: &'a str,
    pub job: &'a str,
    pub selection: Selection<'a>,
}

impl<'a> Judge<'a> {
    /// The record the judge selects, and `None` for a selection of exact tests.
    pub(super) fn record(&self) -> Option<&'a str> {
        match self.selection {
            Selection::Record(record) => Some(record),
            Selection::Exact { .. } => None,
        }
    }

    /// The selection as a detail line names it: the record, or `<package> <target>`.
    pub(super) fn subject(&self) -> String {
        match self.selection {
            Selection::Record(record) => record.to_owned(),
            Selection::Exact {
                package, target, ..
            } => format!("{package} {target}"),
        }
    }

    /// `words` is the judge in the one order of [`JUDGE_FORM`], a word an item.
    pub(super) fn words(&self) -> Vec<&'a str> {
        let mut words = OPENING.to_vec();
        words.extend(["--ledger", self.ledger]);
        words.extend(
            self.project
                .iter()
                .flat_map(|project| ["--project", *project]),
        );
        words.extend(["--row", self.row, "--job", self.job]);
        match &self.selection {
            Selection::Record(record) => words.extend(["--record", *record]),
            Selection::Exact {
                package,
                target,
                tests,
            } => {
                words.extend(["--package", *package, "--target", *target]);
                words.extend(tests.iter().flat_map(|test| ["--test", *test]));
            }
        }
        words
    }

    /// `whole` holds where each value is a word of `[A-Za-z0-9_./:-]+` that opens with no `-`,
    /// so that no value reads as an option or as the syntax of a shell, and a selection of
    /// exact tests holds a test, each an id of `[A-Za-z0-9_:]+` that it holds once.
    pub(super) fn whole(&self) -> bool {
        let of = |word: &str, marks: &str| {
            let named = |c: char| c.is_ascii_alphanumeric() || marks.contains(c);
            !word.is_empty() && !word.starts_with('-') && word.chars().all(named)
        };
        let mut values = vec![self.ledger, self.row, self.job];
        values.extend(self.project);
        let tests = match &self.selection {
            Selection::Record(record) => {
                values.push(record);
                true
            }
            Selection::Exact {
                package,
                target,
                tests,
            } => {
                values.extend([*package, *target]);
                let once = |at: usize| !tests[..at].contains(&tests[at]);
                !tests.is_empty()
                    && tests.iter().all(|test| of(test, "_:"))
                    && (0..tests.len()).all(once)
            }
        };
        tests && values.into_iter().all(|value| of(value, "_./:-"))
    }
}

/// `judge_of` reads `written` where it has [`JUDGE_FORM`], its words one space apart, and is
/// [`Judge::whole`].
pub(super) fn judge_of(written: &str) -> Option<Judge<'_>> {
    let words: Vec<&str> = written.split(' ').collect();
    let mut rest = words.strip_prefix(&OPENING)?;
    let mut take = |option: &str| match rest {
        [first, value, behind @ ..] if *first == option => {
            rest = behind;
            Some(*value)
        }
        _ => None,
    };
    let (ledger, project) = (take("--ledger")?, take("--project"));
    let (row, job) = (take("--row")?, take("--job")?);
    let selection = match take("--record") {
        Some(record) => Selection::Record(record),
        None => Selection::Exact {
            package: take("--package")?,
            target: take("--target")?,
            tests: std::iter::from_fn(|| take("--test")).collect(),
        },
    };
    let judge = Judge {
        ledger,
        project,
        row,
        job,
        selection,
    };
    (rest.is_empty() && judge.whole()).then_some(judge)
}

/// `judge` reads the `judge` of `row` through [`judge_of`].
pub(super) fn judge(row: &Object) -> Option<Judge<'_>> {
    judge_of(text(row, "judge")?)
}

/// `reference` is the `intent.ref` of `property` where it is a text.
pub(super) fn reference(property: &Object) -> Option<&Text> {
    match property.get("intent") {
        Some(Value::Object(intent)) => match intent.get("ref") {
            Some(Value::String(named)) => Some(named),
            _ => None,
        },
        _ => None,
    }
}

/// `linked` is the record id that the `intent.ref` of `property` names behind [`REF_FORM`].
pub(super) fn linked(property: &Object) -> Option<&str> {
    let id = reference(property)?.to_str()?.strip_prefix(REF_FORM)?;
    (!id.is_empty()).then_some(id)
}

/// What a held property's `check` names: `<job>:<record id>@<commit>`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check<'a> {
    pub job: &'a str,
    pub record: &'a str,
    pub commit: &'a str,
}

/// `check` reads `value` where it is a text of the lane form, the commit in 40 lower-case
/// hexadecimal digits.
pub(super) fn check(value: Option<&Value>) -> Option<Check<'_>> {
    let Some(Value::String(written)) = value else {
        return None;
    };
    let (named, commit) = written.to_str()?.rsplit_once('@')?;
    let (job, record) = named.split_once(':')?;
    let whole = commit.len() == 40 && crate::git::is_object_id(commit);
    (whole && !job.is_empty() && !record.is_empty()).then_some(Check {
        job,
        record,
        commit,
    })
}

/// `record` returns the record of `catalog` whose `id` is `id`; a catalog that [`records_of`]
/// refuses is its fault.
pub(super) fn record<'a>(catalog: &'a Value, id: &str) -> Result<Option<&'a Value>, Fault> {
    let named = |record: &&Value| match record {
        Value::Object(record) => text(record, "id") == Some(id),
        _ => false,
    };
    Ok(records_of(catalog)?.iter().find(named))
}
