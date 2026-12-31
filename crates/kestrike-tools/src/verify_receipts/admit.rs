//! `admit` judges the obligation catalog, the atomic-site census, the intake register, the control
//! ratchet, with a base the catalog's contract against that base, and the ledgers the pointer rule
//! reads, and prints one report. The catalog's admission and the census also stand ahead of every
//! credit.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::catalog::{Catalog, WorkflowJob, checker_files, workflow_jobs};
use super::census::census_judgment;
use super::checker::QUINT_DECLARATION;
use super::contract::contract_command;
use super::evidence;
use super::fault::Fault;
use super::histories::history_names;
use super::intake::{Lookups, intake_judgment};
use super::models::Models;
use super::quint_cases::Runner;
use super::quint_declaration::QuintDeclaration;
use super::ratchet::ratchet_judgment;
use super::records::records_of;
use super::register::try_strict_json;
use super::regression::Regressions;
use super::report::{Output, Refusal};
use super::rows::Target;
use super::shapes::check_shape;
use super::shared::{Crash, Link, NUMBER_BYTES, READ_LIMIT, read_json, read_json_within, spelled};
use super::starts::Starts;
use super::values::{member, members};
use super::world_rules::rule_texts;
use crate::classes::{SPACE, compiled};
use crate::environ::Environ;
use crate::genmc::refusal::Error as JudgeError;
use crate::json::{Integer, Object, Text, Value};
use crate::selector::{self, Committed, Lanes, READ_BYTES, declare, qualified_lanes, read_within};
use crate::text::{newlines, text};

pub(super) const CATALOG: &str = "verification/obligations.json";
pub(super) const INVENTORY: &str = "scripts/test-inventory.json";
const REGISTRY: &str = "scripts/test-registry.json";
pub(super) const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
const INTAKE: &str = "verification/intake";
const CONTROL_LESS: &str = "verification/control-less.json";
const SAVED_JOIN_ONLY: &str = "saved-join-only";

/// `WITH` matches the line that opens a step's inputs, and captures its indentation. Blanks and a
/// comment may stand behind the key.
static WITH: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\n([ ]+)with:(?:[ \t]+(?:#[^\n]*)?)?\n"));

/// `QUINT_UPLOAD` matches the name of the Quint join's evidence among the inputs of its upload step,
/// from the key of the artifact's name, whose indentation it captures, and captures the leading run
/// of lines behind `path: |` that open with an expression, of which [`block`] keeps what stands in
/// the list. The name opens with `evidence-quint-` directly behind `name:`, on the key's line or
/// folded on the line behind `>-`, with blanks, tabs or a comment behind that mark or none. A name
/// that only ends in those words, behind a blank or behind any other character, is another step's.
static QUINT_UPLOAD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\n([ ]+)name:(?:[ ]+>-(?:[ \t]+(?:#[^\n]*)?)?\n)?[ ]+evidence-quint-\$\{{\{{ github\.run_id{SPACE}*\}}\}}-\$\{{\{{ github\.run_attempt \}}\}}\n{SPACE}*path: \|((?:\n[ ]+\$\{{\{{[^\n]*)+)"
    ))
});

/// The blanks that `line` opens with, and `None` for a line that is blank or a comment, which ends no
/// mapping of a workflow wherever it stands.
fn depth(line: &str) -> Option<usize> {
    let held = line.trim_start_matches(' ');
    let kept = !held.trim().is_empty() && !held.starts_with('#');
    kept.then(|| line.len() - held.len())
}

/// The action whose steps save a job's evidence.
const UPLOAD: &str = "actions/upload-artifact@";

/// `uploads` says whether the step whose key at `key` blanks stands between `ahead` and `behind` holds
/// `uses:` with [`UPLOAD`] at the same depth. The step's lines are those around that key which stand
/// no shallower, from the one that opens the step with a dash, so the inputs of another action's step,
/// and lines inside a script's text, are none of an upload's.
fn uploads(ahead: &str, behind: &str, key: usize) -> bool {
    let opens = |line: &str| {
        line.get(..key)
            .is_some_and(|dash| dash.trim_matches(' ') == "-")
    };
    let within = |line: &str| depth(line).is_none_or(|depth| depth >= key);
    let uses = |line: &str| {
        let own = opens(line) || depth(line) == Some(key);
        let action = line.get(key..).and_then(|said| said.strip_prefix("uses:"));
        own && action.is_some_and(|action| action.trim_start().starts_with(UPLOAD))
    };
    let mut above = ahead.lines().rev();
    let first = above.find(|line| uses(line) || opens(line) || !within(line));
    let mut below = behind
        .lines()
        .take_while(|line| !opens(line) && within(line));
    first.is_some_and(uses) || below.any(uses)
}

/// `quint_upload` is the captured path list of the first upload step, by [`uploads`], whose inputs
/// hold the name of the Quint upload, by [`QUINT_UPLOAD`], and the text of `workflow` ahead of it. A
/// step's inputs are the lines behind its `with:` up to the first that stands no deeper than that
/// key, and the name is one of theirs where it stands as deep as their first key, wherever it stands
/// among them: a `name:` of another mapping, or one inside another input's value, is none. A script's
/// text that holds a whole upload step is read as one.
fn quint_upload(workflow: &str) -> Option<(&str, &str)> {
    WITH.captures_iter(workflow).find_map(|with| {
        let (behind, key) = (with.get(0)?.end(), with.get(1)?.len());
        let (mut end, mut own) = (behind, None);
        for line in workflow[behind..].split_inclusive('\n') {
            match depth(line) {
                Some(depth) if depth <= key => break,
                depth => own = own.or(depth),
            }
            end += line.len();
        }
        if !uploads(&workflow[..with.get(0)?.start()], &workflow[end..], key) {
            return None;
        }
        // The line feed at the end of the key's own line stands ahead of the first input.
        let ahead = behind - 1;
        let mut named = QUINT_UPLOAD.captures_iter(&workflow[ahead..end]);
        let found = named.find(|found| found.get(1).map(|name| name.len()) == own)?;
        let list = found.get(2)?;
        Some((&workflow[..ahead + list.start()], list.as_str()))
    })
}

/// `Checkout` holds the committed inputs every command but `gate` reads: the catalog, the inventory
/// as it is committed and as the selector declares it, and the qualified lanes of the committed
/// inventory split into those without a target, the fuzz lanes, and those with one.
pub(super) struct Checkout<'a> {
    pub top: &'a Path,
    /// The Quint runner's cases, started from the image this process runs.
    pub quint: Runner,
    /// The Quint declaration's parse, which the catalog's lookup and [`saved_join_only`] share.
    pub declaration: QuintDeclaration<'a>,
    pub catalog: Value,
    /// The committed inventory, which the census's classifier declares for itself.
    pub committed: Value,
    pub inventory: Value,
    pub fuzz: Vec<Text>,
    pub qualified: Vec<Text>,
}

fn path(top: &Path, relative: &str) -> PathBuf {
    spelled(&top.join(relative))
}

/// # Errors
///
/// `read_text` returns the fault of [`evidence::read_committed`], and a `UnicodeDecodeError` fault for
/// bytes outside UTF-8.
pub(super) fn read_text(path: &Path) -> Result<String, Fault> {
    let bytes = evidence::read_committed(path, READ_LIMIT)?;
    let text = String::from_utf8(bytes)
        .map_err(|error| Fault::new("UnicodeDecodeError", error.to_string()))?;
    Ok(newlines(text))
}

/// # Errors
///
/// `read_strict` returns the crash `unreadable <path>: <reason>` for a read, UTF-8 decoding or
/// strict JSON parsing error of the file `relative` under `top`, and for a parse that finds no
/// room, whose reason is the refused reservation. A parse that finds no room, and a fault of
/// `reader` that is one of [`Fault::found_no_room`], is a crash of [`Crash::no_room`].
pub(super) fn read_strict(
    top: &Path,
    relative: &str,
    reader: impl FnOnce(&Path) -> Result<String, Fault>,
) -> Result<Value, Fault> {
    let file = top.join(relative);
    let sentence = |reason: String| text!("unreadable ", file, ": ", reason);
    let unreadable = |reason: String| Fault::from(Crash::new(sentence(reason)));
    let unroomed = |room: String| Fault::from(Crash::no_room(sentence(room)));
    let text = reader(&spelled(&file)).map_err(|fault| {
        let reason = fault.reason().to_string();
        match fault.found_no_room() {
            true => unroomed(reason),
            false => unreadable(reason),
        }
    })?;
    match try_strict_json(&text) {
        Ok(read) => read.map_err(unreadable),
        Err(unfit) => Err(unroomed(unfit.to_string())),
    }
}

pub(super) fn limited(file: &Path) -> Result<String, Fault> {
    read_text(file)
}

fn bounded(file: &Path, bound: u64) -> Result<String, Fault> {
    let refused = |reason: String| Fault::new("ValueError", reason);
    let text = read_within(file, bound).map_err(|error| refused(error.to_string()))?;
    let decoded = text.to_str().map(str::to_owned);
    decoded.ok_or_else(|| refused("it holds a lone surrogate".to_owned()))
}

/// `admitted` is the catalog the declaration reads. For a catalog object whose `records` is a
/// list, an object or a text it is an object of one member, `records`: the items of the list
/// that [`check_shape`] admits under the lanes of `fuzz`, in the catalog's order, and an empty
/// list for an object or a text. Every other catalog is lent as it stands.
pub(super) fn admitted<'a>(catalog: &'a Value, fuzz: &[Text]) -> Cow<'a, Value> {
    let records = match catalog {
        Value::Object(top) => top.get("records"),
        _ => None,
    };
    let kept = match records {
        Some(Value::Array(records)) => {
            let admits = |record: &&Value| check_shape(record, fuzz).is_none();
            if records.iter().all(|record| admits(&record)) {
                return Cow::Borrowed(catalog);
            }
            records.iter().filter(admits).cloned().collect()
        }
        Some(Value::Object(_) | Value::String(_)) => Vec::new(),
        _ => return Cow::Borrowed(catalog),
    };
    let mut admitted = Object::new();
    admitted.insert("records", Value::Array(kept));
    Cow::Owned(Value::Object(admitted))
}

impl<'a> Checkout<'a> {
    /// `read` reads the inventory, the registry and the catalog of the checkout at `top` and
    /// declares the inventory. `fuzz` and `qualified` are the [`qualified_lanes`] of the inventory
    /// that [`selector::read_committed`] checked and [`declare`] reads, so the filter, the declaration and
    /// each judgment take one list of lanes. `catalog` is the whole catalog as [`read_strict`]
    /// read it. The declaration takes the records of that parse that [`check_shape`] admits, so a
    /// record the rule fails stays in `catalog` for the admission to refuse and gives the
    /// declaration no test.
    ///
    /// # Errors
    ///
    /// `read` returns the first error in this order: [`read_json_within`] on the inventory under
    /// [`Link::Refused`]; a `qualified`
    /// member, or a lane in it, that is not an object; [`read_strict`] on the inventory;
    /// [`read_strict`] on the catalog; the selector's error for the three files; the
    /// declaration's error. A selector's refusal is a `Refusal` fault and its fault a
    /// `ValueError` fault.
    pub(super) fn read(top: &'a Path) -> Result<Self, Fault> {
        Self::read_through(top, READ_BYTES, selector::read_committed)
    }

    /// `read_through` matches [`Checkout::read`] when `bound` is [`READ_BYTES`] and `selector` is
    /// [`selector::read_committed`].
    /// The strict read of the inventory refuses a file of more than `bound` bytes.
    fn read_through(
        top: &'a Path,
        bound: u64,
        selector: impl FnOnce(&Path, &Path, &Path) -> Result<Committed, crate::selector::Error>,
    ) -> Result<Self, Fault> {
        // The faults of this read stand ahead of the catalog's crash and the selector's errors.
        // The lanes come from the selector's read.
        let inventory = path(top, INVENTORY);
        let first = read_json_within(&inventory, Link::Refused, READ_LIMIT, NUMBER_BYTES)?;
        for (_, declared) in members(member(&first, "qualified")?)?.iter() {
            members(declared)?;
        }
        read_strict(top, INVENTORY, |file| bounded(file, bound))?;
        let catalog = read_strict(top, CATALOG, limited)?;
        let fault = |error| match error {
            crate::selector::Error::Refused(refusal) => Fault::new("Refusal", refusal.to_string()),
            crate::selector::Error::Fault(reason) => Fault::new("ValueError", reason),
        };
        let committed = selector(
            &path(top, INVENTORY),
            &path(top, REGISTRY),
            &path(top, CATALOG),
        )
        .map_err(fault)?;
        drop(committed.catalog);
        let Lanes {
            fuzz,
            tests: qualified,
        } = qualified_lanes(&committed.inventory);
        let records = admitted(&catalog, &fuzz);
        let inventory =
            declare(&committed.inventory, &committed.registry, &records).map_err(fault)?;
        Ok(Self {
            top,
            quint: Runner::new(Starts::own(top)),
            declaration: QuintDeclaration::new(top),
            catalog,
            committed: committed.inventory,
            inventory,
            fuzz,
            qualified,
        })
    }

    pub(super) fn catalog(&self) -> Catalog<'_> {
        Catalog::new(
            self.top,
            &self.quint,
            &self.declaration,
            &self.inventory,
            &self.fuzz,
            &self.qualified,
        )
    }

    /// `admission` returns the catalog's refusals against the workflow's jobs, then the census's,
    /// and the needs-kernel obligations the census reports. The census stages its two input
    /// files in a directory of its own under `root`.
    ///
    /// # Errors
    ///
    /// `admission` propagates the faults of the workflow's read, the catalog's judgment and the
    /// census.
    pub(super) fn admission(&self, root: &Path) -> Result<(Vec<Refusal>, Value), Fault> {
        let jobs = self.jobs()?;
        let mut refusals = self.catalog().refusals(&self.catalog, &jobs)?;
        let (census, reported) =
            census_judgment(self.top, root, &self.catalog, &self.committed, &self.fuzz)?;
        refusals.extend(census);
        Ok((refusals, reported))
    }

    fn jobs(&self) -> Result<Vec<(Text, WorkflowJob)>, Fault> {
        workflow_jobs(&read_text(&path(self.top, WORKFLOW))?)
    }

    /// `checker_files` names the files of the checker jobs' declarations that [`Checkout::admission`] reads
    /// by their paths in the checkout, by [`checker_files`] over the checkout's catalog and
    /// its workflow's jobs.
    ///
    /// # Errors
    ///
    /// `checker_files` propagates the faults of the workflow's read and of [`checker_files`].
    pub(super) fn checker_files(&self) -> Result<Vec<&'static str>, Fault> {
        checker_files(&self.catalog, &self.jobs()?)
    }
}

/// `Sources` answers the intake register's lookups for one `admit`. It reads the rule texts and
/// the history names once each, at the first row that asks, and keeps one [`Regressions`] and one
/// [`Models`] across all rows.
struct Sources<'a> {
    top: &'a Path,
    rules: Option<HashSet<Text>>,
    histories: Option<HashSet<Text>>,
    regressions: Regressions,
    models: Models<'a>,
}

impl Lookups for Sources<'_> {
    fn is_rule_text(&mut self, text: &Text) -> Result<bool, Fault> {
        if self.rules.is_none() {
            self.rules = Some(rule_texts(self.top)?);
        }
        Ok(self
            .rules
            .as_ref()
            .is_some_and(|rules| rules.contains(text)))
    }

    fn is_history_name(&mut self, name: &Text) -> Result<bool, Fault> {
        if self.histories.is_none() {
            self.histories = Some(history_names(self.top)?);
        }
        Ok(self
            .histories
            .as_ref()
            .is_some_and(|names| names.contains(name)))
    }

    fn model_gap(&mut self, model: &Value, name: &Text) -> Result<Option<Text>, Fault> {
        self.models.gap(model, name)
    }

    fn regression_gap(&mut self, target: &Target, test: &Value) -> Result<Option<Text>, Fault> {
        self.regressions.regression_gap(target, test)
    }
}

/// `quint_gates` is the `blocked` mapping of the Quint declaration `declared`, as the lane
/// validates it.
///
/// # Errors
///
/// `quint_gates` returns the fault of [`crate::judge_quint::blocked_cases`]. It is a `Crash`
/// fault for a `blocked` member that is no object, for a mapping that names a case the
/// declaration's `tests` do not hold, which is every case where `tests` hold none, and for a
/// gate that is not a nonempty text. `tests` are read only where `blocked` holds a name:
/// there it is a `KeyError` fault for a declaration without `tests`, and a `TypeError` fault
/// for `tests` that are neither a list nor an object and for a list that holds a value that
/// is no name. `quint_gates` returns an `AttributeError` fault for a declaration that is no
/// object.
pub(crate) fn quint_gates(declared: &Value) -> Result<Object, Fault> {
    crate::judge_quint::blocked_cases(members(declared)?).map_err(|error| {
        let class = match &error {
            JudgeError::Refusal(_) => "Crash",
            JudgeError::Key(_) => "KeyError",
            _ => "TypeError",
        };
        Fault::new(class, error.to_string())
    })
}

/// `quint_blocks` maps the id of each Quint record of `catalog` that [`check_shape`] admits under
/// `fuzz` and whose tests or controls the Quint declaration's `blocked` mapping names to those
/// cases and the external gate of each.
/// A record's cases stand under its id: where several records of one id cite a blocked case,
/// the id maps to the cases of the last of them in the catalog's order, and a record that
/// cites no blocked case changes no mapping. Each call reads the declaration at its path under
/// `top` with [`read_json`], which keeps the last value of a repeated member; an admission's
/// [`QuintDeclaration`] is a separate read.
///
/// # Errors
///
/// `quint_blocks` propagates the first `Fault` from [`read_json`], [`quint_gates`], or
/// [`records_of`].
pub(crate) fn quint_blocks(top: &Path, catalog: &Value, fuzz: &[Text]) -> Result<Object, Fault> {
    let blocked = quint_gates(&read_json(&path(top, QUINT_DECLARATION))?)?;
    let mut result = Object::new();
    let admitted = records_of(catalog)?
        .iter()
        .filter(|record| check_shape(record, fuzz).is_none());
    for record in admitted {
        if !matches!(member(record, "job")?, Value::String(job) if *job == "quint") {
            continue;
        }
        let names = cited(record)?;
        let mut gates = Object::new();
        for (name, gate) in blocked.iter() {
            if names.contains(name) {
                gates.insert(name.clone(), gate.clone());
            }
        }
        if !gates.is_empty() {
            result.insert(
                super::values::said(member(record, "id")?),
                Value::Object(gates),
            );
        }
    }
    Ok(result)
}

/// `cited` is the names that the Quint record `record` cites: each of its tests and the test of
/// each of its controls.
fn cited(record: &Value) -> Result<HashSet<Text>, Fault> {
    let mut names = HashSet::new();
    for test in super::values::items(member(record, "tests")?, "tests")? {
        names.insert(super::values::said(test));
    }
    for control in super::values::items(member(record, "controls")?, "controls")? {
        names.insert(super::values::said(member(control, "test")?));
    }
    Ok(names)
}

/// `withheld` is the ids that the mapping `blocked` of [`quint_gates`] withholds among
/// `records`: the id of each Quint record that cites a blocked case, by a test or by a
/// control's test as [`cited`] reads them. Over the same mapping, and records that [`check_shape`]
/// admits, these are the ids under which [`quint_blocks`] holds a mapping. `withheld` borrows the
/// records and the mapping, compares each record's names in the owned set that [`cited`] makes of
/// them, returns ids of its own and copies no gate's text.
///
/// # Errors
///
/// `withheld` returns, for each record in the order given, a `KeyError` fault for a record
/// with no `job` and a `TypeError` fault for one that is no object, the faults of [`cited`] for
/// a Quint record, and a `KeyError` fault for a withheld record that holds no `id`.
fn withheld<'a>(
    blocked: &Object,
    records: impl IntoIterator<Item = &'a Value>,
) -> Result<HashSet<Text>, Fault> {
    let mut ids = HashSet::new();
    for record in records {
        if !matches!(member(record, "job")?, Value::String(job) if *job == "quint") {
            continue;
        }
        let names = cited(record)?;
        if blocked.iter().any(|(name, _)| names.contains(name)) {
            ids.insert(super::values::said(member(record, "id")?));
        }
    }
    Ok(ids)
}

/// `quint_withheld` reads the declaration under `top` independently of [`quint_blocks`] and
/// returns the IDs of Quint records in `catalog` that an external gate withholds. It reads every
/// record and applies no shape rule, where [`quint_blocks`] reads the records that
/// [`check_shape`] admits.
///
/// # Errors
///
/// `quint_withheld` propagates the first `Fault` from [`read_json`], [`quint_gates`], `member`
/// or `items` on `catalog.records`, or [`withheld`], in that order.
pub(crate) fn quint_withheld(top: &Path, catalog: &Value) -> Result<HashSet<Text>, Fault> {
    let declared = read_json(&path(top, QUINT_DECLARATION))?;
    let blocked = quint_gates(&declared)?;
    withheld(
        &blocked,
        super::values::items(member(catalog, "records")?, "records")?,
    )
}

/// `quint_shards_uploaded` returns whether the workflow's `evidence-quint` upload lists the
/// directory of the join's raw shard runs: a name of [`Names`], the text behind the leading
/// `${{ ... }}` expression of a listed line, that is `shards` behind one separator or more,
/// once the blanks and the separators behind the name are dropped. The upload action drops
/// those from a listed line and reads a run of separators as one, and [`action_trims`] says
/// which characters it drops as blanks. Every other name answers false: a file below the
/// directory, a name that only opens or only ends with `shards`, the name behind no
/// separator, a directory `shards` under another parent written behind the expression, and a
/// glob. A listed line whose leading expression does not end in the list gives no name.
///
/// The answer is of the list's text and not of the artifact. It reads the leading run of lines
/// that open with `${{`, the last of which may end the file with no newline, as far as
/// [`block`] keeps it, and no line behind the first that opens otherwise, a blank or a
/// comment among them, it expands no glob, and it leaves unread which directory the leading
/// expression names. False therefore means that those lines name no such directory, and an
/// upload whose list a glob or a later line completes can still carry the shard runs: an
/// expression that runs on to a line that opens otherwise ends on no line this reads. True
/// means that a name of the text is the directory: where a leading expression runs over a
/// line end and its value keeps the string that holds that line end, the action reads two
/// lines there, which need not name the directory. A line ends at a line feed, which the read
/// also gives for a carriage return, and at no other character, so a name with U+0085 behind
/// it answers false, as the action's trim leaves it, also where a YAML reader ends the line
/// at that character.
///
/// # Errors
///
/// `quint_shards_uploaded` returns a `Crash` fault for a workflow with no upload step of the form
/// it reads, and the fault of the workflow's read.
fn quint_shards_uploaded(top: &Path) -> Result<bool, Fault> {
    let workflow = read_text(&path(top, WORKFLOW))?;
    let list = quint_upload(&workflow)
        .and_then(|(ahead, list)| block(ahead, list))
        .ok_or_else(|| {
            Fault::new(
                "Crash",
                "the committed workflow holds no evidence-quint upload step of the shape this checkout reads",
            )
        })?;
    Ok(Names(list).any(|name| {
        let name = name.trim_end_matches(action_trims).trim_end_matches('/');
        name.starts_with('/') && name.trim_start_matches('/') == "shards"
    }))
}

/// `block` is the part of the captured `list` that the YAML block of the path list holds:
/// its lines up to the first that stands shallower than its first line, where the block ends
/// whatever that line opens with. It is `None` where the first line stands no deeper than
/// the `path` key, which is the last line of `ahead`: the key's block then holds no line, and
/// the captured lines stand behind it. `list` is what [`QUINT_UPLOAD`] captures, a line feed
/// ahead of each line, and `ahead` is the workflow's text up to it.
fn block<'a>(ahead: &str, list: &'a str) -> Option<&'a str> {
    let depth = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let first = depth(&list[1..]);
    let key = ahead.rsplit_once('\n').map_or(ahead, |(_, key)| key);
    if first <= depth(key) {
        return None;
    }
    let shallower = |&(at, _): &(usize, &str)| depth(&list[at + 1..]) < first;
    let end = list.match_indices('\n').find(shallower);
    Some(end.map_or(list, |(at, _)| &list[..at]))
}

/// `Names` yields the texts of a path list that stand behind the leading expression of a
/// listed line, each from the expression's end to the end of that end's line. Its text is
/// where the walk seeks the next expression: at first what [`block`] keeps of the capture, a
/// line feed ahead of each line, and then the text behind the end of the last expression
/// read, which opens with the name just yielded. The walk reads the list as the workflow
/// runner reads a text: each `${{` outside an expression opens one, [`behind_expression`]
/// gives its end, and the next is sought behind that end. An expression leads a listed line
/// where a line ends between the text the walk has read and its `${{`, so a line that stands
/// inside an expression, the leading one or one behind a name, opens no listed line. The
/// walk reads no entry behind the name it yields, and it ends at an expression with no end
/// in the list.
struct Names<'a>(&'a str);

impl<'a> Iterator for Names<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        loop {
            let (ahead, opened) = self.0.split_once("${{")?;
            self.0 = behind_expression(opened)?;
            if ahead.contains('\n') {
                return Some(self.0.split_once('\n').map_or(self.0, |(name, _)| name));
            }
        }
    }
}

/// `behind_expression` is the text behind the end of an expression, where `opened` is the
/// text behind the expression's `${{`, and `None` where `opened` holds no end. The expression
/// ends at the first `}}` outside a single-quoted string, as the workflow runner ends one:
/// each quote opens or closes a string, so the doubled quote that stands for a quote inside a
/// string closes it and opens it again. A string runs on over the ends of lines, so the end
/// may stand on a later line than the `${{`.
fn behind_expression(opened: &str) -> Option<&str> {
    let mut quoted = false;
    let mut ahead = ' ';
    for (at, here) in opened.char_indices() {
        if here == '\'' {
            quoted = !quoted;
        } else if !quoted && here == '}' && ahead == '}' {
            return Some(&opened[at + 1..]);
        }
        ahead = here;
    }
    None
}

/// `action_trims` is whether the upload action drops `here` from the ends of a listed line.
/// The action trims each line with JavaScript's `trim`, whose blanks are U+FEFF and the
/// `White_Space` characters of Unicode but U+0085.
fn action_trims(here: char) -> bool {
    here == '\u{feff}' || (here.is_whitespace() && here != '\u{85}')
}

/// `saved_join_only` returns, sorted, the ids of the shape-valid Quint records that no external
/// gate withholds while [`quint_shards_uploaded`] answers false for the workflow's
/// `evidence-quint` upload, and no id once it answers true. Under either answer it holds the
/// `blocked` mapping of `declaration`, the parse that the catalog's lookup also takes, to
/// [`quint_gates`]. Where the upload answers false, a gate withholds by id: no record of an id
/// is named where one shape-valid Quint record of that id cites a blocked case, as [`withheld`]
/// reads them, and every other such record is named, each record
/// of an id that none withholds among them. Where the upload answers true it judges the
/// declaration as the command's first open of it found it. That open is
/// the lookup's where the lookup asked first, so a declaration that was read stays judged where
/// its file is gone or replaced by now, and only a first open that found no file is no
/// declaration: such a checkout names no id under an upload that lists the directory. It
/// names none either, and ends in no fault of the declaration, where the upload answers false
/// over a catalog that holds no shape-valid Quint record: no record asks for the file there,
/// as none does under an upload that lists the directory.
///
/// # Errors
///
/// `saved_join_only` propagates the fault of [`quint_shards_uploaded`]. Where the upload
/// answers true, it returns the crash of [`QuintDeclaration::standing`], for a declaration
/// whose open fails with another error than an absent file's or that gives no value once
/// opened, and the fault of [`quint_gates`]. Where the upload answers false, it propagates, in
/// this order, the fault of [`records_of`], the crash of [`QuintDeclaration::value`], that of
/// an absent declaration among them where the catalog holds a shape-valid Quint record, the
/// fault of [`quint_gates`], and the faults of [`withheld`] for each record in the catalog's
/// order.
pub(super) fn saved_join_only(
    top: &Path,
    declaration: &QuintDeclaration<'_>,
    catalog: &Value,
    fuzz: &[Text],
) -> Result<Vec<Text>, Fault> {
    if quint_shards_uploaded(top)? {
        if let Some(declared) = declaration.standing()? {
            quint_gates(declared)?;
        }
        return Ok(Vec::new());
    }
    let records: Vec<&Value> = records_of(catalog)?
        .iter()
        .filter(|record| check_shape(record, fuzz).is_none())
        .filter(|record| matches!(member(record, "job"), Ok(Value::String(job)) if *job == "quint"))
        .collect();
    if records.is_empty() && declaration.standing()?.is_none() {
        return Ok(Vec::new());
    }
    let blocked = quint_gates(declaration.value()?)?;
    let withheld = withheld(&blocked, records.iter().copied())?;
    let mut ids: Vec<Text> = records
        .iter()
        .map(|record| super::values::said(member(record, "id").unwrap_or(&Value::Null)))
        .filter(|id| !withheld.contains(id))
        .collect();
    ids.sort();
    Ok(ids)
}

/// `crashed` is the report of a command that `fault` ended: the crash document on standard output,
/// and on standard error the lines `notices` already holds and the crash's own line.
pub(super) fn crashed(command: &str, fault: &Fault, mut notices: String) -> Output {
    let mut output = Output::crashed(command, fault.to_string());
    notices.push_str(&format!(
        "{}: crash: {}\n",
        super::report::TOOL,
        fault.reason()
    ));
    output.stderr = notices;
    output
}

fn judged(
    top: &Path,
    base: Option<&OsStr>,
    ledgers: &[OsString],
    environ: &Environ,
    notices: &mut String,
) -> Result<Output, Fault> {
    let checkout = Checkout::read(top)?;
    let (mut refusals, reported) = checkout.admission(&std::env::temp_dir())?;
    let mut sources = Sources {
        top,
        rules: None,
        histories: None,
        regressions: Regressions::new(top),
        models: Models::new(top, &checkout.quint),
    };
    let catalog = &checkout.catalog;
    let (intake, opened, rows) = intake_judgment(
        top,
        catalog,
        &top.join(INTAKE),
        &checkout.fuzz,
        &mut sources,
    )?;
    let (ratchet, listed) = ratchet_judgment(catalog, &path(top, CONTROL_LESS), &checkout.fuzz)?;
    let compared = contract_command(top, catalog, base, environ, &checkout.fuzz, &rows)?;
    if let Some(notice) = compared.notice {
        notices.push_str(notice);
        notices.push('\n');
    }
    let base = match compared.extra.get("contract_base") {
        Some(Value::String(base)) => base.to_str(),
        _ => None,
    };
    let (inventory, quint) = (&checkout.inventory, &checkout.quint);
    let pointed = super::pointer::judgment(top, environ, catalog, inventory, quint, ledgers, base)?;
    for notice in &pointed.notices {
        notices.push_str(notice);
        notices.push('\n');
    }
    let joined = saved_join_only(top, &checkout.declaration, catalog, &checkout.fuzz)?;
    if !joined.is_empty() {
        notices.push_str(&format!(
            "{}: {SAVED_JOIN_ONLY}: aggregation refuses the quint lane and credits none of its {} records, because the path list of the evidence-quint upload names no shards directory\n",
            super::report::TOOL,
            joined.len()
        ));
    }
    refusals.extend(intake);
    refusals.extend(ratchet);
    refusals.extend(compared.refusals);
    refusals.extend(pointed.refusals);
    let mut extra = Object::new();
    let records = members(catalog)?
        .get("records")
        .and_then(crate::python::len)
        .unwrap_or(0);
    extra.insert("records", Value::Integer(Integer::from(records)));
    extra.insert("census_needs_kernel", reported);
    extra.insert("control_less", Value::Integer(Integer::from(listed)));
    extra.insert(
        SAVED_JOIN_ONLY,
        Value::Array(joined.into_iter().map(Value::String).collect()),
    );
    for (key, value) in opened.into_members().chain(compared.extra.into_members()) {
        extra.insert(key, value);
    }
    if !pointed.read.is_empty() {
        extra.insert("ledgers", Value::Array(pointed.read));
    }
    let mut output = Output::emit("admit", refusals, extra);
    output.stderr.insert_str(0, notices);
    Ok(output)
}

/// `admit` is the command `admit [--base REF] [--ledger PATH]...`: the report of
/// [`Checkout::admission`], the intake register, the control ratchet, the contract against `base`
/// and the pointer rule over `ledgers` or the listed ledgers, with exit 0 where none of them
/// refuses and 1 where one does, or the crash report with exit 2 for a fault. The report holds
/// the member `ledgers`, the paths read, where the pointer rule read a ledger.
pub(super) fn admit(
    top: &Path,
    base: Option<&OsStr>,
    ledgers: &[OsString],
    environ: &Environ,
) -> Output {
    let mut notices = String::new();
    judged(top, base, ledgers, environ, &mut notices)
        .unwrap_or_else(|fault| crashed("admit", &fault, notices))
}

#[cfg(test)]
#[path = "admit_tests.rs"]
mod tests;

/// The cases of [`Names`] and of [`action_trims`]. The cases' file reads the path list
/// through [`quint_shards_uploaded`] alone.
#[cfg(test)]
mod walk_tests {
    use super::{Names, action_trims};

    /// The walk of a path list seeks its next expression behind the end of the last one it
    /// read: behind the first name its text opens at the end of that name's expression, with
    /// the name and every later entry in it.
    #[test]
    fn the_walk_of_a_path_list_seeks_its_next_expression_behind_the_end_of_the_last_one_read() {
        let mut walk = Names("\n  ${{ a }}/shards\n  ${{ b }}/receipt.json");
        assert_eq!(walk.next(), Some("/shards"));
        assert_eq!(walk.0, "/shards\n  ${{ b }}/receipt.json");
        assert_eq!(walk.next(), Some("/receipt.json"));
        assert_eq!(walk.next(), None);
    }

    /// `action_trims` holds for the 25 code points that JavaScript's `trim` drops, the
    /// language's white space and line terminators, and for no other character.
    #[test]
    fn the_action_s_trim_drops_the_white_space_and_the_line_terminators_of_javascript() {
        let dropped: Vec<u32> = ('\0'..=char::MAX)
            .filter(|here| action_trims(*here))
            .map(u32::from)
            .collect();
        let listed: Vec<u32> = (0x9..=0xd)
            .chain([0x20, 0xa0, 0x1680])
            .chain(0x2000..=0x200a)
            .chain([0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff])
            .collect();
        assert_eq!(dropped, listed);
    }
}
