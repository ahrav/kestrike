//! [`checked`] validates the header of a family's recorded starts against the pinned recording and
//! the rows against the family's declared cases and probes.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;

use super::Family;
use super::probes::{PROBES, Probe, TRACED, passing, worded};

/// The commit of `main` that every row was recorded at.
pub(super) const COMMIT: &str = "6a772fe6e0b16119f71ac3243cf1b1d7aa8b10f9";
/// The blob of `quint/check.py` that every row was recorded from.
pub(super) const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
pub(super) const PYTHON: &str = "3.9.25";
/// Each pair identifies a header field whose text the replay writes as a program and gives the
/// expected SHA-256 of that text.
pub(super) const PROGRAMS: [(&str, &str); 3] = [
    (
        "quint",
        "6dc65acbd8c5b0cb13ee4cb1405add9ac96fe8863ee1120deb68bc37b0f461ce",
    ),
    (
        "java",
        "ac221f11250943585b9f061696ee1667e5aaad946896aef18c714d113ffd3964",
    ),
    (
        "launcher",
        "0a2492df89ccd869aed24cf4a5ddf62120f13455ca09e6d2c2381d0f34fc0f65",
    ),
];

pub(super) fn object(value: &Value) -> Result<&Object, String> {
    match value {
        Value::Object(members) => Ok(members),
        other => Err(format!("{other:?} is no object")),
    }
}

pub(super) fn member<'a>(of: &'a Object, key: &str) -> Result<&'a Value, String> {
    of.get(key).ok_or_else(|| format!("no member {key}"))
}

pub(super) fn string(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => text.to_str().ok_or_else(|| format!("{text} is no UTF-8")),
        other => Err(format!("{other:?} is no text")),
    }
}

pub(super) fn text<'a>(of: &'a Object, key: &str) -> Result<&'a str, String> {
    string(member(of, key)?).map_err(|error| format!("{key}: {error}"))
}

pub(super) fn array<'a>(of: &'a Object, key: &str) -> Result<&'a [Value], String> {
    match member(of, key)? {
        Value::Array(items) => Ok(items),
        other => Err(format!("{key}: {other:?} is no array")),
    }
}

fn status(value: &Value) -> Result<i32, String> {
    match value {
        Value::Integer(code) => code
            .to_string()
            .parse()
            .map_err(|_| format!("{code} is no exit status")),
        other => Err(format!("{other:?} is no exit status")),
    }
}

/// `exit_byte` accepts stand-in exit statuses from 0 through 255.
fn exit_byte(value: &Value) -> Result<u8, String> {
    match value {
        Value::Integer(code) => code
            .to_string()
            .parse()
            .map_err(|_| format!("{code} is no exit status of a command")),
        other => Err(format!("{other:?} is no exit status of a command")),
    }
}

/// `file_name` requires a single normal path component with no `/` because a start writes the
/// case's report under that name.
fn file_name(name: &str) -> Result<&str, String> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) if !name.contains('/') => Ok(name),
        _ => Err(format!("{name:?} is no file name")),
    }
}

/// What a row records of one entry under the output directory.
#[derive(Debug, PartialEq)]
pub(super) enum Entry<'a> {
    Directory,
    /// The SHA-256 of a model's or an instance's bytes, or of a file's marked text.
    Digest(&'a str),
    Text(&'a str),
}

/// The count of a row's members, each a field of [`Row`].
pub(super) const MEMBERS: usize = 10;

pub(super) struct Row<'a> {
    pub(super) label: &'a str,
    pub(super) rule: Option<&'a str>,
    pub(super) cases: Vec<&'a str>,
    pub(super) probe: &'a str,
    /// Each case's report and the exit status its command ends with, `None` being 0.
    pub(super) reports: Vec<(&'a str, &'a str, Option<u8>)>,
    pub(super) exit: i32,
    pub(super) stdout: &'a str,
    pub(super) stderr: &'a str,
    /// The class and the sentence of the script's refusal.
    pub(super) refusal: Option<(&'a str, &'a str)>,
    pub(super) files: BTreeMap<&'a str, Entry<'a>>,
}

impl<'a> Row<'a> {
    pub(super) fn read(value: &'a Value) -> Result<Self, String> {
        let row = object(value)?;
        let label = text(row, "label")?;
        Self::members(row, label).map_err(|error| format!("{label}: {error}"))
    }

    fn members(row: &'a Object, label: &'a str) -> Result<Self, String> {
        if row.len() != MEMBERS {
            return Err(format!("the row holds other members than its {MEMBERS}"));
        }
        let rule = match member(row, "rule")? {
            Value::Null => None,
            rule => Some(string(rule)?),
        };
        let cases = array(row, "cases")?
            .iter()
            .map(|case| string(case).and_then(file_name))
            .collect::<Result<_, _>>()?;
        let mut reports = Vec::new();
        for (name, pair) in object(member(row, "reports")?)?.iter() {
            let name = file_name(name.to_str().ok_or("a report's name is no UTF-8")?)?;
            let Value::Array(pair) = pair else {
                return Err(format!("the report of {name} is no pair"));
            };
            let [report, exit] = pair.as_slice() else {
                return Err(format!("the report of {name} is no pair"));
            };
            let exit = match exit {
                Value::Null => None,
                exit => Some(
                    exit_byte(exit).map_err(|error| format!("the report of {name}: {error}"))?,
                ),
            };
            reports.push((name, string(report)?, exit));
        }
        let refusal = match member(row, "refusal")? {
            Value::Null => None,
            Value::Array(pair) => match pair.as_slice() {
                [class, sentence] => Some((string(class)?, string(sentence)?)),
                _ => return Err("the refusal is no pair".into()),
            },
            other => return Err(format!("{other:?} is no refusal")),
        };
        let mut files = BTreeMap::new();
        for (name, entry) in object(member(row, "files")?)?.iter() {
            let name = name.to_str().ok_or("a file's name is no UTF-8")?;
            let entry = match entry {
                Value::Null if name.ends_with('/') => Entry::Directory,
                Value::String(_) => Entry::Text(string(entry)?),
                Value::Object(digest) if digest.len() == 1 => {
                    Entry::Digest(text(digest, "sha256")?)
                }
                other => return Err(format!("{name} records {other:?}")),
            };
            files.insert(name, entry);
        }
        Ok(Row {
            label,
            rule,
            cases,
            probe: text(row, "probe")?,
            reports,
            exit: status(member(row, "exit")?)?,
            stdout: text(row, "stdout")?,
            stderr: text(row, "stderr")?,
            refusal,
            files,
        })
    }

    /// `recorded` requires the entries every start of the script on the row's cases leaves: the
    /// record, and for each case its directory, the family's model and the instance as digests, the
    /// TLC settings and the log. A stopped runner also leaves the case's `_apalache-out/`.
    fn recorded(&self, family: &str) -> Result<(), String> {
        let file = |entry: &Entry<'_>| !matches!(entry, Entry::Directory);
        let digest = |entry: &Entry<'_>| matches!(entry, Entry::Digest(_));
        let directory = |entry: &Entry<'_>| matches!(entry, Entry::Directory);
        type Form = fn(&Entry<'_>) -> bool;
        let mut wanted: Vec<(String, Form)> = vec![("results.json".to_owned(), |entry| {
            matches!(entry, Entry::Text(_))
        })];
        for case in &self.cases {
            wanted.push((format!("{case}/"), directory));
            wanted.push((format!("{case}/{family}.qnt"), digest));
            wanted.push((format!("{case}/case.qnt"), digest));
            wanted.push((format!("{case}/tlc.json"), file));
            wanted.push((format!("{case}/quint.log"), file));
            if self.rule == Some("stopped runner") {
                wanted.push((format!("{case}/_apalache-out/"), directory));
            }
        }
        for (name, form) in wanted {
            match self.files.get(name.as_str()) {
                None => return Err(format!("{}: the row records no {name}", self.label)),
                Some(entry) if !form(entry) => {
                    let label = self.label;
                    return Err(format!(
                        "{label}: the row records {name} as another kind of entry"
                    ));
                }
                Some(_) => (),
            }
        }
        Ok(())
    }
}

/// A document that [`checked`] passed: the stand-ins and the model of its head, and its rows.
pub(super) struct Corpus<'a> {
    pub(super) family: &'static str,
    pub(super) model: &'a str,
    pub(super) quint: &'a str,
    pub(super) java: &'a str,
    pub(super) launcher: &'a str,
    pub(super) rows: Vec<Row<'a>>,
}

/// One declared case of a family.
pub(super) struct Stated {
    pub(super) name: String,
    pub(super) typecheck: bool,
    pub(super) violation: bool,
    /// The count of the recipe's actions.
    pub(super) steps: usize,
    /// The declared length of an earlier trace.
    pub(super) trace: Option<usize>,
}

impl Stated {
    /// The states a violation's trace holds in the case's reports: the declared trace length, or
    /// else the recipe's action count plus one, or 3 for a case with no recipe.
    pub(super) fn last(&self) -> usize {
        let free = if self.steps > 0 { self.steps + 1 } else { 3 };
        self.trace.unwrap_or(free)
    }
}

/// The declared cases of a family that the recorded runner started, the index of the first case of each
/// [`super::probes::Kind`], and the index of the first mutant that declares the length of an earlier
/// trace. A case whose command is `replay` stands in the declared recording and in no row: the rows
/// were recorded before the family declared one, and a replay starts the test runner, which no
/// stand-in of the corpus answers.
struct Declared {
    cases: Vec<Stated>,
    kinds: [usize; 6],
    traced: Option<usize>,
}

/// One row a family's document holds at its place: the label, the cases, the `PROBE` word, each
/// case's report with its exit status, and for a refusing start its rule and its refusal's sentence.
struct Start<'d> {
    label: String,
    cases: Vec<&'d str>,
    word: &'static str,
    reports: Vec<(&'d str, String, Option<u8>)>,
    refusal: Option<(&'static str, String)>,
}

impl Declared {
    fn refusing<'d>(case: &'d Stated, probe: &Probe) -> Start<'d> {
        let name = case.name.as_str();
        Start {
            label: format!("{name}/{}", probe.suffix),
            cases: vec![name],
            word: probe.word,
            reports: vec![(name, probe.report.text(case), probe.exit)],
            refusal: Some((probe.rule, format!("{name}: {}", worded(probe.words, case)))),
        }
    }

    /// The rows of the family's document in order: a passing start for each case, one start that
    /// names every case in reverse order, each probe of [`PROBES`], and each probe of [`TRACED`]
    /// where a mutant declares an earlier trace.
    fn starts(&self, family: &str) -> Vec<Start<'_>> {
        fn report(case: &Stated) -> (&str, String, Option<u8>) {
            let (report, exit) = passing(case);
            (case.name.as_str(), report, exit)
        }
        let mut starts: Vec<Start<'_>> = self
            .cases
            .iter()
            .map(|case| Start {
                label: case.name.clone(),
                cases: vec![case.name.as_str()],
                word: "",
                reports: vec![report(case)],
                refusal: None,
            })
            .collect();
        starts.push(Start {
            label: format!("{family}/every-case"),
            cases: self
                .cases
                .iter()
                .rev()
                .map(|case| case.name.as_str())
                .collect(),
            word: "",
            reports: self.cases.iter().map(report).collect(),
            refusal: None,
        });
        for (kind, probe) in &PROBES {
            starts.push(Self::refusing(
                &self.cases[self.kinds[*kind as usize]],
                probe,
            ));
        }
        if let Some(traced) = self.traced {
            let case = &self.cases[traced];
            starts.extend(TRACED.iter().map(|probe| Self::refusing(case, probe)));
        }
        starts
    }
}

fn count(case: &Object, key: &str, name: &str) -> Result<Option<usize>, String> {
    match member(case, key)? {
        Value::Null => Ok(None),
        Value::Integer(held) => match held.to_string().parse() {
            Ok(held) => Ok(Some(held)),
            Err(_) => Err(format!("{name}: {held} is no {key} length")),
        },
        other => Err(format!("{name}: {other:?} is no {key} length")),
    }
}

fn declared(family: &Family) -> Result<(Value, Declared), String> {
    use super::probes::Kind;
    let document = json::parse_unique(family.declared).map_err(|error| error.to_string())?;
    let mut cases = Vec::new();
    let mut kinds: [Option<usize>; 6] = [None; 6];
    let mut traced = None;
    for case in array(object(&document)?, "cases")? {
        let case = object(case)?;
        if text(case, "command")? == "replay" {
            continue;
        }
        let at = cases.len();
        let name = text(case, "name")?;
        let steps = array(case, "recipe")?.len();
        let mutated = !array(case, "mutations")?.is_empty();
        let violation = text(case, "expected")? == "violation";
        let typecheck = text(case, "command")? == "typecheck";
        let trace = count(case, "trace", name)?;
        let kind = match (typecheck, violation, steps, mutated, trace) {
            (true, ..) => Some(Kind::Typecheck),
            (_, false, 0, false, None) => Some(Kind::Safety),
            (_, true, 0, false, None) => Some(Kind::Reach),
            (_, false, 1.., false, None) => Some(Kind::Run),
            (_, true, 1.., false, None) => Some(Kind::Reached),
            (_, true, 2.., true, None) => Some(Kind::Mutant),
            (_, true, 1, true, None) => None,
            (_, true, 1.., true, Some(trace)) if (3..=steps).contains(&trace) => {
                traced.get_or_insert(at);
                None
            }
            _ => return Err(format!("{name}: the case has a form no probe names")),
        };
        if let Some(kind) = kind {
            kinds[kind as usize].get_or_insert(at);
        }
        cases.push(Stated {
            name: name.to_owned(),
            typecheck,
            violation,
            steps,
            trace,
        });
    }
    let mut first = [0; 6];
    for (kind, at) in kinds.into_iter().enumerate() {
        first[kind] = at.ok_or_else(|| format!("{}: a form declares no case", family.name))?;
    }
    let declared = Declared {
        cases,
        kinds: first,
        traced,
    };
    Ok((document, declared))
}

/// `provenance` holds the head to [`COMMIT`], [`RUNNER`], [`PYTHON`], the two blobs the family's
/// declared recording names, a model text of the recorded blob and the programs of [`PROGRAMS`].
fn provenance(family: &Family, head: &Object, declared: &Value) -> Result<(), String> {
    let commit = text(head, "commit")?;
    if commit != COMMIT {
        return Err(format!(
            "the rows were recorded at the commit {commit}, where {COMMIT} stands"
        ));
    }
    let named = object(member(object(declared)?, "recorded")?)?;
    for (document, head) in [
        ("the run recording", head),
        ("the declared recording", named),
    ] {
        let blob = text(head, "blob")?;
        if blob != RUNNER {
            return Err(format!(
                "{document} names the runner's blob {blob}, where {RUNNER} stands"
            ));
        }
    }
    if text(head, "python")? != PYTHON {
        return Err(format!(
            "the rows were recorded under another Python than {PYTHON}"
        ));
    }
    for key in ["command", "recorder"] {
        if text(head, key)?.trim().is_empty() {
            return Err(format!("recorded.{key} is empty"));
        }
    }
    for (key, digest) in PROGRAMS {
        if hexdigest(text(head, key)?.as_bytes()) != digest {
            return Err(format!(
                "recorded.{key} is another text than the pinned program"
            ));
        }
    }
    let blobs = object(member(head, "blobs")?)?;
    let wanted = object(member(named, "blobs")?)?;
    let model = format!("quint/{}.qnt", family.name);
    for path in [format!("quint/{}_check.py", family.name), model.clone()] {
        let (found, wanted) = (text(blobs, &path)?, text(wanted, &path)?);
        if found != wanted {
            return Err(format!(
                "{path} is recorded as blob {found}, declared as {wanted}"
            ));
        }
    }
    if blobs.len() != 2 {
        return Err("recorded.blobs names other files than the model and the family module".into());
    }
    let held = blob_id::<sha1::Sha1>(text(head, "model")?.as_bytes());
    if held != text(blobs, &model)? {
        return Err(format!(
            "recorded.model is blob {held}, where the head names another"
        ));
    }
    Ok(())
}

/// `checked` reads `document` as the family's corpus.
///
/// # Errors
///
/// `checked` returns a sentence for a head [`provenance`] refuses, for a document with no row, and
/// for the first row that is missing, stands out of place, lacks a member or an entry, or differs
/// from the start of its place in its cases, its `PROBE` word, its reports or its end. A passing
/// start ends 0 with an empty standard error. A refusing start ends with its rule's exit and class
/// and its probe's sentence.
pub(super) fn checked<'a>(family: &Family, document: &'a Value) -> Result<Corpus<'a>, String> {
    let name = family.name;
    let document = object(document)?;
    let head = object(member(document, "recorded")?)?;
    let (cases, declared) = declared(family)?;
    provenance(family, head, &cases)?;
    let entries = array(document, "rows")?;
    if entries.is_empty() {
        return Err(format!("{name}: the document holds no row"));
    }
    let rows = entries
        .iter()
        .map(Row::read)
        .collect::<Result<Vec<_>, _>>()?;
    let starts = declared.starts(name);
    for (at, start) in starts.iter().enumerate() {
        let label = start.label.as_str();
        let row = match rows.get(at) {
            None => return Err(format!("{name}: the row {label} is missing")),
            Some(row) if row.label != label => {
                let found = row.label;
                return Err(format!("{name}: row {at} is {found}, where {label} stands"));
            }
            Some(row) => row,
        };
        if row.cases != start.cases || row.probe != start.word {
            return Err(format!(
                "{label}: the row starts other cases or another probe"
            ));
        }
        let given = row.reports.iter().copied();
        if !given.eq(start
            .reports
            .iter()
            .map(|(case, report, exit)| (*case, report.as_str(), *exit)))
        {
            return Err(format!(
                "{label}: the row's reports are not those of its start"
            ));
        }
        match &start.refusal {
            Some((rule, sentence)) => {
                if row.rule != Some(*rule) {
                    return Err(format!("{label}: the row names another rule than {rule}"));
                }
                let (class, exit) = match *rule {
                    "incomplete end" => ("Incomplete", 124),
                    "stopped runner" => ("SystemExit", 143),
                    _ => ("RuntimeError", 1),
                };
                if row.refusal != Some((class, sentence.as_str())) || row.exit != exit {
                    return Err(format!(
                        "{label}: the row records another end than exit {exit} with {class}: {sentence}"
                    ));
                }
                let traced = row
                    .stderr
                    .starts_with("Traceback (most recent call last):\n")
                    && row.stderr.ends_with(&format!("\n{class}: {sentence}\n"));
                if if exit == 1 {
                    !traced
                } else {
                    !row.stderr.is_empty()
                } {
                    return Err(format!(
                        "{label}: the row's standard error is not its refusal's"
                    ));
                }
            }
            None => {
                let passed = row.rule.is_none() && row.refusal.is_none() && row.exit == 0;
                if !passed || !row.stderr.is_empty() {
                    return Err(format!("{label}: the row records no passing start"));
                }
            }
        }
        row.recorded(name)?;
    }
    if let Some(row) = rows.get(starts.len()) {
        return Err(format!(
            "{name}: the row {} stands behind the last",
            row.label
        ));
    }
    Ok(Corpus {
        family: name,
        model: text(head, "model")?,
        quint: text(head, "quint")?,
        java: text(head, "java")?,
        launcher: text(head, "launcher")?,
        rows,
    })
}
