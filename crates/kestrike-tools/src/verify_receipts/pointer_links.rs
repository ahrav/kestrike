//! The forms by which a ledger entry names a record of the obligation catalog. A row names its
//! selection in its `judge`, a lane-backed property its record in its `intent.ref`, and a held
//! property's `check` names the record with the commit its lane judged. A row may also name,
//! among its `assumptions`, a record under which another lane holds its check. [`record`] finds
//! the named record in a catalog. [`judge_of`] is the one reading of a judge's words and
//! [`assumed`] the one reading of the records a row assumes: the pointer rule and the command
//! `row` both take a row's judge and its assumed records through them.

use std::collections::HashSet;

use super::admit::CATALOG;
use super::arguments::{KEYED, taken_as_values};
use super::fault::Fault;
use super::records::records_of;
use super::row_receipt::absolute;
use crate::classes::is_word;
use crate::json::{Object, Text, Value};

/// The forms of a row's judge. The module's word amends the clause of the verification
/// contract's specification by which a judge string keeps its form: the judge of a keyed job
/// holds that one word behind its job, and the judge of any other job holds none.
pub(super) const JUDGE_FORM: &str = "`scripts/tool.sh verify-receipts row --ledger <ledger path> [--project <project path>] --row <row id> --job <lane>`, then `--module <module>` for a job of `loom`, `genmc`, `kani` and `tlc`, whose records a module keys, and for no other job, and a selection, `--record <record id>` or `--package <package> --target <target>` with `--test <test id>` once or more, each value a word of `[A-Za-z0-9_./:-]` that the command's reader takes as a value and each test an id of `[A-Za-z0-9_:]` named once; a mutant run takes the target `lib`, the package's library, or the name of one of its integration tests";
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

/// `word` holds for a text that names one thing in one word: it holds a character and no white
/// space or control character.
fn word(word: &str) -> bool {
    !(word.is_empty() || word.contains(|c: char| c.is_whitespace() || c.is_control()))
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
/// `project.yaml` beside the ledger. `module` is the module that keys the records of the
/// judge's job, which the judge of a keyed job names and no other, by [`Judge::unfit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Judge<'a> {
    pub ledger: &'a str,
    pub project: Option<&'a str>,
    pub row: &'a str,
    pub job: &'a str,
    pub module: Option<&'a str>,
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
        words.extend(self.module.iter().flat_map(|module| ["--module", *module]));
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

    /// `whole` holds where each value is a word of `[A-Za-z0-9_./:-]+` that the command's own
    /// reader takes as a value, by [`taken_as_values`], so that no value reads as an option or
    /// as the syntax of a shell: an option, an unknown option, a prefix of two options and the
    /// `--` that ends the options name nothing, and `-` or a negative number is a value. A
    /// selection of exact tests holds a test, each an id of `[A-Za-z0-9_:]+` that it holds
    /// once.
    pub(super) fn whole(&self) -> bool {
        let of = worded;
        let mut values = vec![self.ledger, self.row, self.job];
        values.extend(self.project.into_iter().chain(self.module));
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
                let mut seen = HashSet::new();
                !tests.is_empty()
                    && tests
                        .iter()
                        .all(|test| of(test, "_:") && seen.insert(*test))
            }
        };
        tests && values.iter().all(|value| of(value, VALUE_MARKS)) && taken_as_values(&values)
    }

    /// `unfit` says how the judge's module misfits its job, and `None` where it fits: the
    /// judge of a job of [`KEYED`] names one module, and the judge of any other job none. For
    /// a keyed job an empty module, which the command `row` can be given and no judge that
    /// [`judge_of`] reads holds, names none; for any other job it is a module. `names` words
    /// the judge as the caller's reader knows it: `its judge names` for a row's, `the
    /// command's words name` for the command's. The rule stands beside the reader, which
    /// takes a module behind any job, so that the command and the pointer rule each refuse a
    /// misfit by the module and the job.
    pub(super) fn unfit(&self, names: &str) -> Option<String> {
        let job = self.job;
        match (KEYED.contains(&job), self.module) {
            (true, None | Some("")) => Some(format!(
                "the job {job} takes --module with a value, the module that keys its records, and {names} none"
            )),
            (false, Some(module)) => Some(format!(
                "the job {job} takes no --module, which keys the records of another job, and {names} the module {module:?}"
            )),
            _ => None,
        }
    }
}

/// The marks that a value of a judge may hold beside ASCII letters and digits.
const VALUE_MARKS: &str = "_./:-";

/// `worded` holds where `word` is one or more ASCII letters, digits and characters of `marks`.
fn worded(word: &str, marks: &str) -> bool {
    let named = |c: char| c.is_ascii_alphanumeric() || marks.contains(c);
    !word.is_empty() && word.chars().all(named)
}

/// `valued` holds where `id` is a record's id in the form a judge names one by, a word of
/// `[A-Za-z0-9_./:-]+`, that holds no absolute path as [`absolute`] reads one of a detail:
/// neither the id nor a part of it behind a `:`, at which that reader cuts a word, opens with
/// `/` and goes on. Such an id is one entry of a detail line, which parts its entries at
/// `; ` and holds no control character, and a detail that ends in it holds no absolute path,
/// which no key holds. The pointer rule and the command `row` both hold an
/// assumed record's id to it, and both word its form by [`VALUED`].
pub(super) fn valued(id: &str) -> bool {
    worded(id, VALUE_MARKS) && !absolute(id)
}

/// The form of [`valued`], as a refusal names what an id is none of.
pub(super) const VALUED: &str =
    "word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :";

/// `sampled` holds where `row` is of strength `sampled`, the one strength under which a row
/// may name a record among its `assumptions`. The pointer rule and the command `row` both ask
/// it, so the two hold one rule.
pub(super) fn sampled(row: &Object) -> bool {
    text(row, "strength") == Some("sampled")
}

/// `judge_of` reads `written` where it has [`JUDGE_FORM`], its words one space apart, and is
/// [`Judge::whole`]. It reads word by word and stops at the first that is none of the form's,
/// so a text of many spaces costs the reader no more than a judge does; an option at the
/// text's end with no value is none of the form's. It takes a module in its one place, behind
/// the job, for any job: whether the module fits the job is [`Judge::unfit`]'s to say.
pub(super) fn judge_of(written: &str) -> Option<Judge<'_>> {
    let mut words = written.split(' ').peekable();
    if !OPENING.iter().all(|word| words.next() == Some(*word)) {
        return None;
    }
    let mut dangling = false;
    let mut take = |option: &str| {
        words.next_if_eq(&option)?;
        let value = words.next();
        dangling |= value.is_none();
        value
    };
    let (ledger, project) = (take("--ledger")?, take("--project"));
    let (row, job, module) = (take("--row")?, take("--job")?, take("--module"));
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
        module,
        selection,
    };
    (!dangling && words.next().is_none() && judge.whole()).then_some(judge)
}

/// `judge` reads the `judge` of `row` through [`judge_of`].
pub(super) fn judge(row: &Object) -> Option<Judge<'_>> {
    judge_of(text(row, "judge")?)
}

/// `assumed` is each record that the `assumptions` of `row` name, in their order: the id
/// behind [`REF_FORM`] of each assumption that opens with those words, by which a row names the
/// record under which another lane holds its check. An assumption in other words names no
/// record. A row with no such member assumes none, and `None` is a member that is no list of
/// texts, of which no record is read. An id is taken as it is written, white space and control
/// characters with it, so the pointer rule shows one quoted.
pub(super) fn assumed(row: &Object) -> Option<Vec<&str>> {
    let Some(listed) = row.get("assumptions") else {
        return Some(Vec::new());
    };
    let assumptions = texts(Some(listed))?;
    let ids = assumptions
        .iter()
        .filter_map(|named| named.strip_prefix(REF_FORM));
    Some(ids.collect())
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

/// `linked` is the record id that the `intent.ref` of `property` names behind [`REF_FORM`]: one
/// [`word`], so that a refusal that names it is one line.
pub(super) fn linked(property: &Object) -> Option<&str> {
    let id = reference(property)?.to_str()?.strip_prefix(REF_FORM)?;
    word(id).then_some(id)
}

/// `names_catalog` holds where `named`, an `intent.ref` that [`linked`] does not read, spells
/// the catalog's path as a path of its own. A path of the text is a run of letters, digits and
/// `._-/~+@`, and it is matched part by part: a `.` part and an empty part, which a doubled `/`
/// leaves, are dropped, and a `..` part folds onto the part before it, so
/// `verification/./obligations.json`, `verification//obligations.json` and
/// `verification/../verification/obligations.json` name the catalog, as its plain path and that
/// path behind a run of `./` do. The parts ahead of the catalog's name fold to the catalog's
/// directory and to nothing more: a path that opens with `/`, one whose `..` part has no part
/// to fold onto and one of another directory or of an address name another file, and so does
/// one in which a `~`, a `+` or a `@` joins the directory's name to a longer part. Behind the
/// catalog's name stands none of a longer name, an extension, a `~`, a `+` and a `/` among
/// them, so `verification/obligations.json/` and `verification/obligations.json/.` name none.
/// A text that names another file whose path only holds the catalog's is none of the rule's. A
/// surrogate ends a path as a character outside one does, and joins it to nothing. The text's
/// bytes are read in place, in time that grows with their count alone, so a long text costs no
/// copy of it.
pub(super) fn names_catalog(named: &Text) -> bool {
    let mut folders = CATALOG.split('/');
    let name = folders.next_back().unwrap_or_default();
    let folders: Vec<&str> = folders.collect();
    let joined =
        |c: Option<char>, marks: &str| c.is_some_and(|c| c.is_alphanumeric() || marks.contains(c));
    let spelled = |path: &str| {
        if path.starts_with('/') {
            return false;
        }
        // The parts read so far that stand: their count, and how many of them open the
        // catalog's directory.
        let (mut depth, mut matched) = (0, 0);
        // Each part is read with the `/` that ends it, which stands behind the catalog's name
        // where a path goes on.
        for piece in path.split_inclusive('/') {
            let within = depth == matched && matched == folders.len();
            if within && let Some(behind) = piece.strip_prefix(name) {
                let mut behind = behind.chars();
                let (next, second) = (behind.next(), behind.next());
                let longer = joined(next, "_-/~+") || (next == Some('.') && joined(second, "_-~+"));
                if !longer {
                    return true;
                }
            }
            match piece.strip_suffix('/').unwrap_or(piece) {
                "" | "." => {}
                // The path leaves the checkout's top, and no part behind leads back into it.
                ".." if depth == 0 => return false,
                ".." => {
                    matched -= usize::from(matched == depth);
                    depth -= 1;
                }
                part => {
                    let next = matched == depth && folders.get(matched) == Some(&part);
                    matched += usize::from(next);
                    depth += 1;
                }
            }
        }
        false
    };
    let mut paths = named.as_bytes().utf8_chunks().flat_map(|chunk| {
        let parted = move |c: char| !joined(Some(c), "._-/~+@");
        chunk.valid().split(parted)
    });
    paths.any(spelled)
}

/// What a held property's `check` names: `<job>:<record id>@<commit>`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check<'a> {
    pub job: &'a str,
    pub record: &'a str,
    pub commit: &'a str,
}

/// `check` reads `value` where it is a text of the lane form: a job in the characters a
/// workflow's job name holds, a record id of one [`word`], and the commit in 40 lower-case
/// hexadecimal digits.
pub(super) fn check(value: Option<&Value>) -> Option<Check<'_>> {
    let Some(Value::String(written)) = value else {
        return None;
    };
    let (named, commit) = written.to_str()?.rsplit_once('@')?;
    let (job, record) = named.split_once(':')?;
    let whole = commit.len() == 40 && crate::git::is_object_id(commit);
    let lane = !job.is_empty() && job.chars().all(|c| is_word(c) || c == '-');
    (whole && lane && word(record)).then_some(Check {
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
