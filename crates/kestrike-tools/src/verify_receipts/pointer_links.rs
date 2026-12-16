//! The forms by which a ledger entry names a record of the obligation catalog. A row names its
//! selection in its `judge`, a lane-backed property its record in its `intent.ref`, and a held
//! property's `check` names the record with the commit its lane judged. [`record`] finds the
//! named record in a catalog. [`judge_of`] is the one reading of a judge's words: the pointer
//! rule and the command `row` both take a row's judge through it.

use super::fault::Fault;
use super::records::records_of;
use crate::json::{Object, Text, Value};

/// The forms of a row's judge.
pub(super) const JUDGE_FORM: &str = "`scripts/tool.sh verify-receipts row --ledger <ledger path> [--project <project path>] --row <row id> --job <lane>` and a selection, `--record <record id>` or `--package <package> --target <target>` with `--test <test id>` once or more";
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

/// What a row's judge names. `project` is the project file the judge names, and `None` for the
/// `project.yaml` beside the ledger. The selection is one `record` of the obligation catalog,
/// or a `package` and a `target` with exact `tests`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Judge<'a> {
    pub ledger: &'a str,
    pub project: Option<&'a str>,
    pub row: &'a str,
    pub job: &'a str,
    pub record: Option<&'a str>,
    pub package: Option<&'a str>,
    pub target: Option<&'a str>,
    pub tests: Vec<&'a str>,
}

impl<'a> Judge<'a> {
    /// `words` is the judge in the one order of [`JUDGE_FORM`], a word an item.
    pub(super) fn words(&self) -> Vec<&'a str> {
        let one = |option: &'a str, value: Option<&'a str>| value.map(|value| [option, value]);
        let options = [
            one("--ledger", Some(self.ledger)),
            one("--project", self.project),
            one("--row", Some(self.row)),
            one("--job", Some(self.job)),
            one("--record", self.record),
            one("--package", self.package),
            one("--target", self.target),
        ];
        let tests = self.tests.iter().map(|test| ["--test", *test]);
        let options = options.into_iter().flatten().chain(tests).flatten();
        OPENING.into_iter().chain(options).collect()
    }

    /// `whole` holds where the selection is one record or a package and a target with a test,
    /// each word holds a character and no white space or control character, and each test is
    /// an id of `[A-Za-z0-9_:]+` that the selection holds once.
    pub(super) fn whole(&self) -> bool {
        let word = |word: &&str| {
            !(word.is_empty() || word.contains(|c: char| c.is_whitespace() || c.is_control()))
        };
        let id = |test: &&str| {
            test.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_:".contains(c))
        };
        let once = |at: usize| !self.tests[..at].contains(&self.tests[at]);
        let exact = [
            self.package.is_some(),
            self.target.is_some(),
            !self.tests.is_empty(),
        ];
        let selected = exact == [self.record.is_none(); 3];
        let tests = self.tests.iter().all(id) && (0..self.tests.len()).all(once);
        selected && tests && self.words().iter().all(word)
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
    let judge = Judge {
        ledger: take("--ledger")?,
        project: take("--project"),
        row: take("--row")?,
        job: take("--job")?,
        record: take("--record"),
        package: take("--package"),
        target: take("--target"),
        tests: std::iter::from_fn(|| take("--test")).collect(),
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
