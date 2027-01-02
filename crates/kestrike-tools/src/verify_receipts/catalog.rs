//! [`catalog_refusals`] judges the obligation catalog against the declared inventory and the jobs
//! of the workflow, as `admit` and every credit read it. [`workflow_jobs`] reads each job's needs,
//! timeout, step budgets, evidence upload and credit step from the workflow's lines, and
//! [`Catalog`] holds the checkout's answers that the judgment reads more than once in one call.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::checker::{CHECKERS, Checker, PROFILED, QUINT, TAG_COMPARE, checker_declaration};
use super::domains::selector_fault;
use super::fault::Fault;
use super::lane::{Arch, Build, Mode};
use super::placement::{LIBRARY_CRATE, Place, QEMU, Required, Resolved};
use super::quint_cases::Runner;
use super::quint_declaration::QuintDeclaration;
use super::records::{absent, keyed, malformed, records_of};
use super::report::Refusal;
use super::rooting::{Kind, Rooting, rooting_and_harness};
use super::shared::{nonblank, read_json, spelled};
use super::starts::{REJUDGE, Starts};
use super::values::{holds, member, members};
use super::workspace::{GATE, Job, structure_gaps};
use crate::classes::{WORD, compiled};
use crate::control_text::{ExpectedPanic, Reader, Start, live_text};
use crate::json::{Integer, Object, Text, Value};
use crate::selector::{Keepers, Kept, selection_of};
use crate::text::text;
use crate::{python, tla_check};

/// The checker job whose controls are read from Rust source: the harnesses of the package
/// that the job's declaration names.
const KANI: &str = "kani";

/// The job whose test build sets `loom`.
const LOOM: &str = "loom";

/// The job whose test build runs under address sanitizer.
const ASAN: &str = "asan";

/// The enveloped domains, each credited from its own receipt and judged by its job's structure.
pub(super) const ENVELOPED: [&str; 2] = ["asan", "qemu"];

/// `MIRI_SELECTIONS` pairs each lane with its scoped Miri inventory selection.
pub(super) const MIRI_SELECTIONS: [(&str, &str); 2] = [("miri", "miri"), ("sweep", "miri_sweep")];

/// The text a workflow line holds where its step credits the lane through this tool.
const CREDIT_STEP: &str = "verify-receipts credit";

/// What opens a step's first line, and the indent of its further keys.
const STEP: (&str, &str) = ("      - ", "        ");

/// What opens a `run` value that is no text: an anchor, an alias, a tag, a flow value, a
/// reserved sign and a block header of another form than [`BLOCK`].
const NO_TEXT: &str = "&*!{[%@`|>";

static JOB_LINE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A  (?:{WORD}|-)+:\z")));
static NEEDS: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A    needs: \[?([^\]]+)\]?\z"));
static TIMEOUT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A    timeout-minutes: (\d+)\z"));
static BUDGET: LazyLock<Regex> = LazyLock::new(|| compiled(r"timeout --kill-after=\d+s (\d+)m"));
/// The header of a literal or a folded block: its sign, at most one of `+` and `-`, and nothing
/// more but a comment.
static BLOCK: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[|>][+-]?(?:[ \t]+#.*)?\z"));
/// A job's `runs-on` line; group 1 holds the runner's labels as the line writes them.
static RUNS_ON: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A    runs-on: (.+)\z"));

/// The runner labels that name an architecture, with the architecture each names.
const RUNNERS: [(&str, Arch); 2] = [("x64", Arch::X86_64), ("arm64", Arch::Aarch64)];

#[derive(Debug)]
pub(super) struct WorkflowJob {
    pub needs: Vec<Text>,
    pub timeout: Option<Integer>,
    pub budget: Integer,
    pub upload: bool,
    pub credit: bool,
    /// Whether a step of the job starts the credit command, whatever the step's condition
    /// and its spelling: a line of the step holds the credit words, or the lines of its `run`
    /// hold them as the one text of [`Run::starts`]. `credit` asks the condition
    /// `if: always()` in that one spelling as well, and the words in one line of the step's
    /// `run` by [`Run::credits`], for the gate's structure; the check of an uncovered lane reads
    /// this member, so that neither a condition the reader does not recognize nor a command
    /// written over two lines hides a credit command from it.
    pub starts_credit: bool,
    /// The architecture of the hosts the job runs on, where its `runs-on` line names one.
    pub arch: Option<Arch>,
}

impl WorkflowJob {
    fn structure(&self) -> Job<'_> {
        Job {
            timeout: self.timeout.as_ref(),
            budget: &self.budget,
            upload: self.upload,
            credit: self.credit,
        }
    }
}

#[derive(Default)]
struct Step {
    always: bool,
    upload: bool,
    strict: bool,
    credit: bool,
    run: Run,
}

/// The form of a `run` value whose lines [`Run::read`] is reading.
#[derive(Clone, Copy)]
enum Form {
    /// A text on the key's line that no deeper line has followed.
    Line,
    /// A literal or a folded block, with the indent of its first line once that line is read.
    Block(Option<usize>),
    /// A block that a line less deep than its first line has ended.
    Ended,
    /// Every other form.
    Other,
}

/// What a step's `run` holds of the credit words, read line by line and judged once the step
/// is read whole.
#[derive(Default)]
struct Run {
    /// The form of the value whose lines are being read; `None` outside every `run`.
    form: Option<Form>,
    /// Whether one line of that value holds [`CREDIT_STEP`].
    shown: bool,
    /// Whether a value that has ended held the words in one line, in a form that credits.
    credited: bool,
    /// The words of the step's `run`, each behind one blank, or behind a line end where the
    /// line end ahead of it ends a command.
    text: String,
    /// Whether the value whose lines are being read is a literal block: one that `|` opens.
    literal: bool,
    /// Whether the line end ahead of the next line of the `run` ends a command.
    ended: bool,
}

impl Run {
    /// `read` takes one line of the step. The `run` key stands behind the step's opening or
    /// at the indent of the step's keys, with blanks or none ahead of its colon. What stands
    /// behind the colon and each deeper line that follows are the lines of the `run`; a line
    /// no deeper than the step's keys ends them.
    fn read(&mut self, line: &str) {
        let (first, keys) = STEP;
        let below = line.strip_prefix(keys);
        if let Some(deeper) = below.filter(|rest| rest.starts_with(' ')) {
            let Some(form) = self.form else { return };
            self.join(deeper);
            let depth = deeper.len() - deeper.trim_start_matches(' ').len();
            self.form = Some(match form {
                Form::Block(indent) if depth >= indent.unwrap_or(depth) => {
                    self.shown |= deeper.contains(CREDIT_STEP);
                    Form::Block(Some(indent.unwrap_or(depth)))
                }
                Form::Block(_) | Form::Ended => Form::Ended,
                Form::Line | Form::Other => Form::Other,
            });
            return;
        }
        (self.credited, self.form, self.shown) = (self.credits(), None, false);
        let value = line
            .strip_prefix(first)
            .or(below)
            .and_then(|key| key.strip_prefix("run"))
            .and_then(|rest| rest.trim_start_matches([' ', '\t']).strip_prefix(':'))
            .filter(|value| value.is_empty() || value.starts_with([' ', '\t']));
        let Some(value) = value.map(|value| value.trim_matches([' ', '\t'])) else {
            return;
        };
        (self.literal, self.ended) = (value.starts_with('|'), true);
        self.join(value);
        let mut notes = value.match_indices('#');
        let note = notes.find(|(at, _)| *at == 0 || value[..*at].ends_with([' ', '\t']));
        let text = &value[..note.map_or(value.len(), |(at, _)| at)];
        self.form = Some(if BLOCK.is_match(value) {
            Form::Block(None)
        } else if text.is_empty() || text.starts_with(|sign| NO_TEXT.contains(sign)) {
            Form::Other
        } else {
            self.shown = text.contains(CREDIT_STEP);
            Form::Line
        });
    }

    /// `join` adds the words of `line` to the one text of the step's `run`, each behind one
    /// blank: a run of blanks, a line end and a shell continuation, the `\` that ends a line,
    /// are one blank there. Two line ends are none: the one ahead of a value's first line, and
    /// in a literal block each that no shell continuation stands ahead of, since a shell ends
    /// a command there. The first word behind such a line end stands behind a line end in the
    /// text, which no search for [`CREDIT_STEP`] crosses.
    fn join(&mut self, line: &str) {
        let line = line.trim_end_matches([' ', '\t']);
        let whole = line.strip_suffix('\\');
        let mut gap = if self.ended { '\n' } else { ' ' };
        let words = whole.unwrap_or(line).split([' ', '\t']);
        for word in words.filter(|word| !word.is_empty()) {
            self.text.push(gap);
            self.text.push_str(word);
            gap = ' ';
        }
        self.ended = gap == '\n' || self.literal && whole.is_none();
    }

    /// `credits` holds where one line of the value of the step's `run` holds [`CREDIT_STEP`]
    /// and the value stands in one of three forms: a text that stands whole on the key's line,
    /// less a comment behind a blank and `#`; a literal block; and a folded block. A block's
    /// first line gives its indent, and a line less deep than that ends the block and is none
    /// of it. A text that goes on over deeper lines and every other form credits nothing: a
    /// value that a sign of [`NO_TEXT`] opens and one that opens behind its key's line, as
    /// behind a comment alone. So
    /// the step's name, a comment of the workflow and another key's value credit nothing. The
    /// reader reads lines and no shell: a line of a `run` that prints the words, or that
    /// holds them behind a `#` of the script, counts.
    fn credits(&self) -> bool {
        let known = matches!(self.form, Some(Form::Line | Form::Block(_) | Form::Ended));
        self.credited || self.shown && known
    }

    /// `starts` holds where the lines of the step's `run`, as the one text of [`Run::join`],
    /// hold [`CREDIT_STEP`]: a command whose two words stand on two lines, behind a shell
    /// continuation or two blanks apart. Of a value's forms it knows the literal block alone,
    /// by its `|`, and it searches once, so its work grows with the text. A quote around the
    /// whole value hides nothing from a search for a part of it. A form that hides the words
    /// altogether, as an alias, an expression, a quote inside the command or a script of its
    /// own, is not seen here, as it is not seen by a search of each line. Two kinds of text
    /// read as a started command though a shell starts none, and a search of each line
    /// admits both: a folded block's two lines that keep their line end, the second one
    /// deeper or behind an empty line; and two words that a continuation joins with no
    /// blank, in a literal block and between double quotes.
    fn starts(&self) -> bool {
        self.text.contains(CREDIT_STEP)
    }
}

fn decimal(digits: &str) -> Result<Integer, Fault> {
    python::decimal(digits).map_err(|reason| Fault::new("ValueError", reason))
}

/// `workflow_jobs` parses `text` after the first exact `jobs:` line, with Python's
/// `str.splitlines` semantics. Two spaces followed by a job name and `:` open a job; a repeated
/// header resumes the job with that name. A line beginning with six spaces and `- ` opens a step.
/// A job's last `needs:` and `timeout-minutes:` line at an indent of four set its needs and
/// timeout, and every `timeout --kill-after=Ns Mm` of its lines adds `M` to its budget. A job's
/// last `runs-on:` line at an indent of four sets its architecture by [`runner_arch`]. A job
/// uploads where one step holds `uses: actions/upload-artifact`, `if: always()` and
/// `if-no-files-found: error`, and credits where one step holds [`CREDIT_STEP`] and `if: always()`
/// and one line of that step's `run` holds the words, by [`Run::credits`].
/// It starts the credit command where one step holds [`CREDIT_STEP`], under any condition or
/// none, and where the lines of a step's `run` hold the words as one text, by [`Run::starts`].
///
/// # Errors
///
/// `workflow_jobs` returns the `ValueError` fault `'jobs:' is not in list` for a text with no
/// line `jobs:`, and a `ValueError` fault for a count of more digits than an [`Integer`] holds.
pub(super) fn workflow_jobs(text: &str) -> Result<Vec<(Text, WorkflowJob)>, Fault> {
    let all = Text::from(text);
    let mut lines = all.line_ranges().map(|range| &text[range]);
    if !lines.any(|line| line == "jobs:") {
        return Err(Fault::new("ValueError", "'jobs:' is not in list"));
    }
    let mut jobs: Vec<(Text, WorkflowJob, Vec<Step>)> = Vec::new();
    let mut current: Option<usize> = None;
    let mut open = false;
    for line in lines {
        if JOB_LINE.is_match(line) {
            let name = Text::from(&line[2..line.len() - 1]);
            let at = jobs.iter().position(|(seen, ..)| *seen == name);
            current = Some(at.unwrap_or_else(|| {
                let job = WorkflowJob {
                    needs: Vec::new(),
                    timeout: None,
                    budget: Integer::from(0u64),
                    upload: false,
                    credit: false,
                    starts_credit: false,
                    arch: None,
                };
                jobs.push((name, job, Vec::new()));
                jobs.len() - 1
            }));
            open = false;
            continue;
        }
        let Some((_, job, steps)) = current.and_then(|at| jobs.get_mut(at)) else {
            continue;
        };
        if Text::from(line).strip().is_empty() {
            continue;
        }
        read_line(line, job, steps, &mut open)?;
    }
    Ok(jobs
        .into_iter()
        .map(|(name, mut job, steps)| {
            job.upload = steps.iter().any(|s| s.upload && s.always && s.strict);
            job.credit = steps
                .iter()
                .any(|s| s.credit && s.always && s.run.credits());
            job.starts_credit = steps.iter().any(|s| s.credit || s.run.starts());
            (name, job)
        })
        .collect())
}

fn read_line(
    line: &str,
    job: &mut WorkflowJob,
    steps: &mut Vec<Step>,
    open: &mut bool,
) -> Result<(), Fault> {
    if line.starts_with(STEP.0) {
        steps.push(Step::default());
        *open = true;
    }
    if let Some(step) = steps.last_mut().filter(|_| *open) {
        step.always |= line.contains("if: always()");
        step.upload |= line.contains("uses: actions/upload-artifact");
        step.strict |= line.contains("if-no-files-found: error");
        step.credit |= line.contains(CREDIT_STEP);
        step.run.read(line);
    }
    if let Some(found) = NEEDS.captures(line) {
        job.needs = found[1]
            .split(',')
            .map(|name| Text::from(name).strip())
            .collect();
    }
    if let Some(found) = TIMEOUT.captures(line) {
        job.timeout = Some(decimal(&found[1])?);
    }
    if let Some(found) = RUNS_ON.captures(line) {
        job.arch = runner_arch(&found[1]);
    }
    for found in BUDGET.captures_iter(line) {
        let minutes = decimal(&found[1])?;
        job.budget = Integer::sum([&job.budget, &minutes])
            .ok_or_else(|| Fault::new("ValueError", "a job's step budget holds too many digits"))?;
    }
    Ok(())
}

/// The architecture that `labels`, the value of a job's `runs-on` line, names: the one
/// architecture whose label of [`RUNNERS`] stands among the labels as a whole word. A comment behind
/// the labels, from a `#` that a blank stands ahead of outside every quote, is no label. Labels
/// that name no architecture, or both, name none: such a job's hosts are of no one
/// architecture the reader can state, as a hosted image's or a matrix expression's.
fn runner_arch(labels: &str) -> Option<Arch> {
    let (mut quote, mut ahead) = (None, ' ');
    let comment = labels.char_indices().find(|&(_, c)| {
        let opens = c == '#' && quote.is_none() && matches!(ahead, ' ' | '\t');
        match quote {
            Some(open) if open == c => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            _ => {}
        }
        ahead = c;
        opens
    });
    let labels = &labels[..comment.map_or(labels.len(), |(at, _)| at)];
    let separators = |c: char| c.is_whitespace() || matches!(c, '[' | ']' | ',' | '"' | '\'');
    let mut named = RUNNERS
        .iter()
        .filter(|(label, _)| labels.split(separators).any(|word| word == *label));
    match (named.next(), named.next()) {
        (Some(&(_, arch)), None) => Some(arch),
        _ => None,
    }
}

/// `names` is the set of texts a Python `set` of `value` holds.
///
/// # Errors
///
/// `names` returns a `TypeError` fault for a value Python cannot iterate or an item it cannot hash.
fn names(value: &Value) -> Result<HashSet<Text>, Fault> {
    let items = python::iterated(value).ok_or_else(|| {
        let kind = python::type_name(value);
        Fault::new("TypeError", format!("'{kind}' object is not iterable"))
    })?;
    let mut names = HashSet::new();
    for item in items.iter() {
        if let Value::String(name) = super::values::key(item)? {
            names.insert(name.clone());
        }
    }
    Ok(names)
}

fn text_of(value: Option<&Value>) -> Option<&Text> {
    match value {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

/// `checker_files` names each file of a checker job's declaration that the judgment of
/// `catalog` under the workflow's `jobs` reads by its path in the checkout, each once and in the order of
/// [`CHECKERS`]: the files of [`Checker::admission_files`] for a job that a record of the
/// catalog names, whose tests and modules the judgment holds to the job's declaration, and for
/// a profiled job whose workflow job starts the credit command, under any condition of the
/// step, whose profiles the judgment holds to the records.
/// A record that the judgment passes over, a malformed one among them, names its job here as
/// well, so the list holds each such file the judgment opens and may hold one it does not.
/// It holds no model under `quint/`: the listing of the Quint runner's cases, which the
/// judgment starts for a control of a Quint record, reads the lane's models by their paths
/// in the checkout as well.
///
/// # Errors
///
/// `checker_files` returns the fault of [`records_of`].
pub(super) fn checker_files(
    catalog: &Value,
    jobs: &[(Text, WorkflowJob)],
) -> Result<Vec<&'static str>, Fault> {
    let records = records_of(catalog)?;
    let recorded = |job: &str| {
        records.iter().any(|record| match record {
            Value::Object(fields) => {
                text_of(fields.get("job")).is_some_and(|named| named.to_str() == Some(job))
            }
            _ => false,
        })
    };
    let credited = |job: &str| {
        let named = |(name, workflow): &(Text, WorkflowJob)| {
            workflow.starts_credit && name.to_str() == Some(job)
        };
        jobs.iter().any(named)
    };
    let mut files = Vec::new();
    for checker in &CHECKERS {
        let job = checker.job();
        if recorded(job) || checker.profiled() && credited(job) {
            for file in checker.admission_files() {
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
    }
    Ok(files)
}

/// `Catalog` judges records for one command. It reads each checker declaration, each runner's
/// cases, each control's text and each place's manifest once, and its reader keeps the `fn` it
/// selects for each control's test, since the checkout's sources stay unchanged for the call.
/// The Quint declaration is the one parse its command lends it, which the admission's check of
/// the `blocked` mapping reads too.
pub(super) struct Catalog<'a> {
    top: &'a Path,
    quint: &'a Runner,
    declaration: &'a QuintDeclaration<'a>,
    inventory: &'a Value,
    fuzz: &'a [Text],
    qualified: &'a [Text],
    declarations: HashMap<&'static str, Value>,
    runners: HashMap<&'static str, HashMap<String, String>>,
    /// The text and the expected panic text [`Self::item`] gives for an item, read once.
    texts: HashMap<Item, (String, ExpectedPanic)>,
    tests: HashMap<Item, bool>,
    /// What [`rooting_and_harness`] answers for a crate, a target and a kind, read once.
    rooted: HashMap<(String, String, Kind), (Rooting, bool)>,
    cases: HashMap<(String, Origin, Builds), Result<Vec<String>, String>>,
    /// The package the `kani` checker's declaration names, read once.
    package: Option<Option<Text>>,
    /// The crate whose library the commands of the lanes `miri`, `sweep` and `qemu` run.
    library: &'a str,
    /// The targets that keep the unit tests of the kernel crate, each tree read once.
    keepers: Keepers,
    reader: Reader<'a>,
}

impl<'a> Catalog<'a> {
    /// `new` constructs a `Catalog` for the declared `inventory`; `quint` lists the Quint
    /// runner's cases, `declaration` is the command's parse of the Quint declaration, `fuzz`
    /// names the lanes whose records may name no test, and `qualified` the qualified test
    /// lanes.
    pub(super) fn new(
        top: &'a Path,
        quint: &'a Runner,
        declaration: &'a QuintDeclaration<'a>,
        inventory: &'a Value,
        fuzz: &'a [Text],
        qualified: &'a [Text],
    ) -> Self {
        Self {
            top,
            quint,
            declaration,
            inventory,
            fuzz,
            qualified,
            declarations: HashMap::new(),
            runners: HashMap::new(),
            texts: HashMap::new(),
            tests: HashMap::new(),
            rooted: HashMap::new(),
            cases: HashMap::new(),
            package: None,
            library: LIBRARY_CRATE,
            keepers: Keepers::default(),
            reader: Reader::new(top),
        }
    }

    /// This catalog for a checkout whose lane script runs the library of `krate` for the
    /// lanes `miri`, `sweep` and `qemu`, where a case plants a crate of another name than
    /// [`LIBRARY_CRATE`].
    #[cfg(test)]
    pub(super) fn running(mut self, krate: &'a str) -> Self {
        self.library = krate;
        self
    }

    /// `checker_declaration` returns the declaration for `job`. For Kani, the judge expands the
    /// returned object's `profiles`. For Quint it is the parse of [`QuintDeclaration`] that the
    /// command lends.
    ///
    /// # Errors
    ///
    /// `checker_declaration` propagates declaration read faults and Kani startup faults, and
    /// returns a `KeyError` fault for a `job` absent from `CHECKERS`.
    pub(super) fn checker_declaration(&mut self, job: &str) -> Result<&Value, Fault> {
        let checker =
            Checker::of(job).ok_or_else(|| Fault::new("KeyError", Text::from(job).repr()))?;
        let name = checker.job();
        if name == QUINT {
            return self.declaration.value();
        }
        if !self.declarations.contains_key(name) {
            let declared = checker_declaration(&Starts::own(self.top), REJUDGE, checker)?;
            self.declarations.insert(name, declared);
        }
        Ok(&self.declarations[name])
    }

    fn profiles(&mut self, job: &str) -> Result<&Object, Fault> {
        let declared = self.checker_declaration(job)?;
        match member(declared, "profiles")? {
            Value::Object(profiles) => Ok(profiles),
            other => Err(Fault::new(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'get'",
                    python::type_name(other)
                ),
            )),
        }
    }

    /// `modules_of` returns, sorted, the Loom module names for `loom`, the profile names for a
    /// profiled job, or `[None]` for other jobs.
    ///
    /// # Errors
    ///
    /// `modules_of` propagates declaration read faults and returns a `KeyError` fault for an
    /// inventory missing `loom` when `job` is `"loom"`.
    pub(super) fn modules_of(&mut self, job: &str) -> Result<Vec<Option<Text>>, Fault> {
        let mut modules: Vec<Text> = if job == "loom" {
            members(member(self.inventory, "loom")?)?
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        } else if PROFILED.contains(&job) {
            self.profiles(job)?
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        } else {
            return Ok(vec![None]);
        };
        modules.sort();
        Ok(modules.into_iter().map(Some).collect())
    }

    /// `known_tests` returns two sets for `job` and `module`: the names a record may cite and the
    /// names the inventory or registry ignores. Miri lanes pair the selected tests with the `miri`
    /// ignored set.
    ///
    /// # Errors
    ///
    /// `known_tests` propagates declaration read faults and returns `KeyError` when the declared
    /// inventory lacks a member it reads.
    pub(super) fn known_tests(
        &mut self,
        job: &Text,
        module: Option<&Text>,
    ) -> Result<(HashSet<Text>, HashSet<Text>), Fault> {
        let inventory = self.inventory;
        let none = HashSet::new;
        let word = job.to_str().unwrap_or_default();
        if word == "loom" {
            let loom = members(member(inventory, "loom")?)?;
            let Some(declared) = module.and_then(|module| loom.get_text(module)) else {
                return Ok((none(), none()));
            };
            let tests = names(member(declared, "tests")?)?;
            return Ok((tests, names(member(declared, "ignored")?)?));
        }
        if PROFILED.contains(&word) {
            let profiles = self.profiles(word)?;
            let tests = module.and_then(|module| profiles.get_text(module));
            return Ok((tests.map(names).transpose()?.unwrap_or_default(), none()));
        }
        if Checker::of(word).is_some() {
            let declared = self.checker_declaration(word)?;
            return Ok((names(member(declared, "tests")?)?, none()));
        }
        if let Some(&(_, selection)) = MIRI_SELECTIONS.iter().find(|(lane, _)| *lane == word) {
            let tests = names(member(member(inventory, selection)?, "tests")?)?;
            let ignored = names(member(member(inventory, "miri")?, "ignored")?)?;
            return Ok((tests, ignored));
        }
        if self.qualified.contains(job) {
            let declared = member(member(inventory, "qualified")?, word)?;
            let tests =
                selection_of(declared).map_err(|error| Fault::new("Refusal", error.to_string()))?;
            return Ok((tests.into_iter().collect(), none()));
        }
        if word == "qemu" {
            let tests = names(member(member(inventory, "qemu")?, "tests")?)?;
            return Ok((tests, none()));
        }
        let (mut declared, mut ignored) = (none(), none());
        let mut witnesses = |required: &Value| -> Result<(), Fault> {
            for (_, witnesses) in members(required)?.iter() {
                declared.extend(names(member(witnesses, "tests")?)?);
            }
            Ok(())
        };
        if word == "asan" {
            let asan = member(inventory, "asan")?;
            witnesses(member(asan, "required")?)?;
            for (_, listed) in members(member(asan, "ignored")?)?.iter() {
                ignored.extend(names(listed)?);
            }
            return Ok((declared, ignored));
        }
        for (_, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            if let Some(required) = members(declaration)?.get("required") {
                witnesses(required)?;
            }
            for (_, listed) in members(member(declaration, "ignored")?)?.iter() {
                ignored.extend(names(listed)?);
            }
        }
        Ok((declared, ignored))
    }

    /// Whether a record of `job` and `module` may cite `test` by [`Self::known_tests`]: the
    /// inventory declares the test for them and does not ignore it.
    ///
    /// # Errors
    ///
    /// The faults of [`Self::known_tests`].
    pub(super) fn citable(
        &mut self,
        test: &Text,
        job: &Text,
        module: Option<&Text>,
    ) -> Result<bool, Fault> {
        let (declared, ignored) = self.known_tests(job, module)?;
        Ok(declared.contains(test) && !ignored.contains(test))
    }

    fn runner_cases(&mut self, job: &'static str) -> Result<&HashMap<String, String>, Fault> {
        if !self.runners.contains_key(job) {
            let cases = if job == "tlc" {
                tla_check::cases()
                    .into_iter()
                    .map(|case| (case.name, case.expected))
                    .collect()
            } else {
                self.quint.outcomes()?
            };
            self.runners.insert(job, cases);
        }
        Ok(&self.runners[job])
    }

    /// `runner_text` returns the declared outcome of the case `test` names where `job` is `tlc`
    /// or `quint`, whose controls are judged against their runner's cases and never against a
    /// Rust item, and `None` for every other job. A name that no case holds yields an empty
    /// text, and so does a `test` that holds a lone surrogate, behind the listing of the
    /// runner's cases.
    ///
    /// # Errors
    ///
    /// `runner_text` returns the fault of [`Runner::outcomes`] when the Quint runner's cases
    /// cannot be listed.
    pub(super) fn runner_text(&mut self, test: &Text, job: &str) -> Result<Option<Text>, Fault> {
        let Some(runner) = ["tlc", "quint"].into_iter().find(|runner| *runner == job) else {
            return Ok(None);
        };
        // The cases are listed first, and an id that holds a lone surrogate names none.
        let cases = self.runner_cases(runner)?;
        let text = test.to_str().and_then(|name| cases.get(name));
        Ok(Some(
            text.map(|text| Text::from(text.clone()))
                .unwrap_or_default(),
        ))
    }

    /// `item` returns the function's own text in the item of the one `fn` that `test`'s
    /// module path reaches in `krate` from the one root `origin` names: its library root, its
    /// binary root, the root of one integration target, or the file of a target directly in
    /// `src`, with what the function's attributes say of the panic the test expects, as
    /// [`Reader::own_text_in`] and [`Reader::expected_panic_in`] give them from one selection.
    /// The item is the function's run of one-line attributes, its header and the text through
    /// the close of the first `{` behind the header. That block is the body where the function
    /// has one and its signature holds no block; a block of the signature, as the length of an
    /// array, is the function's own. Behind a declaration with no body and no block in its
    /// signature the block is a later item's, and the text ends where the declaration ends, so
    /// it holds no part of that item. A control's violation is judged against that text where
    /// its test names no expected panic text, and [`unmet`] states the judgment of a test that
    /// names one. An unmatched name
    /// yields an empty string and no expected text, and so does a name that holds a lone
    /// surrogate and an item whose first line opens with the end of a comment or of a literal
    /// that opens above it. Each answer is
    /// read once. The text is read for each build of `builds`, and it is
    /// the one text every build that holds the function gives: two builds that give two texts
    /// yield an empty string and no expected text, and two builds that give one text and two
    /// answers on its expected panic text yield the unreadable answer. For a lane that runs
    /// libtest, a build holds the function where
    /// it holds it as a test: a plain function of the name in a build that holds no such test
    /// is no text of the test, and does not stand against the text of the build that does. A
    /// build that can hold the test where the reader does not read it, as
    /// [`Reader::unread_in`] says, or that holds it with a text the reader does not give, stands
    /// against every text: the control is refused on another build's.
    /// A harness of the `kani` lane is no libtest function, and its text is the function's.
    /// The text is the function's as the build reads it, by [`live_text`]: its comments are
    /// blank, and a function whose body holds a statement under a `cfg` gives no text.
    ///
    /// # Errors
    ///
    /// The fault of a source read, of any build that is asked: a text that one build gives
    /// stands for the lane only where every build answers, so the fault of another build is
    /// returned ahead of that text.
    fn item(
        &mut self,
        test: &Text,
        krate: &Text,
        origin: Origin,
        builds: Builds,
    ) -> Result<(Text, ExpectedPanic), Fault> {
        let Some(key) = item_key(test, krate, origin, builds) else {
            return Ok((Text::default(), ExpectedPanic::NoText));
        };
        if let Some((text, expected)) = self.texts.get(&key) {
            return Ok((Text::from(text.clone()), expected.clone()));
        }
        let (krate, start) = (OsStr::new(&key.1), key.2.start());
        let mut read = Vec::new();
        for build in builds.each() {
            let gate = &mut |attributes: &str| build.compiles(&key.1, attributes);
            let name = build.name();
            let reader = &mut self.reader;
            if build.mode != Mode::Kani
                && !reader.declares_test_in(&key.0, krate, start, name, gate)?
            {
                if reader.unread_in(&key.0, krate, start, name, gate)? {
                    read.push((String::new(), ExpectedPanic::NoText));
                }
                continue;
            }
            let text = reader.own_text_in(&key.0, krate, start, name, gate)?;
            let expected = match text.is_empty() {
                true => ExpectedPanic::NoText,
                false => reader.expected_panic_in(&key.0, krate, start, name, gate)?,
            };
            read.push((text, expected));
        }
        let found = match read.pop() {
            None => (String::new(), ExpectedPanic::NoText),
            Some((text, expected)) if read.iter().all(|(other, _)| *other == text) => {
                let agreed = read.iter().all(|(_, other)| *other == expected);
                let expected = if agreed {
                    expected
                } else {
                    ExpectedPanic::Unreadable
                };
                (live_text(&text).unwrap_or_default(), expected)
            }
            Some(_) => (String::new(), ExpectedPanic::NoText),
        };
        self.texts.insert(key, found.clone());
        Ok((Text::from(found.0), found.1))
    }

    /// The builds a record of `job` is read for, where `runner` is the architecture of the
    /// hosts the workflow runs the job on. A lane that names a build of its own is read for
    /// that build on the runner's architecture alone, since its command compiles for no other:
    /// the test build under Miri for the lanes that run one crate's library under it, the
    /// `loom` lane's build, the build of the `kani` lane's harnesses, the `asan` lane's
    /// build under address sanitizer and the plain test build that the `qemu` lane's
    /// command compiles on its runner. A qualified lane is read for the workspace lane's test
    /// build on the one architecture that its entry names as its `arch`, or, for an entry
    /// that names none, on the runner's. Each of those lanes is [`Builds::Unread`] where that
    /// architecture is not established: a job the workflow gives no runner of one known
    /// architecture, and an entry whose `arch` is no architecture of the lane's hosts. No
    /// build is read in the place of the one the lane's command compiles. Every other job is
    /// read for the workspace lane's test build on each architecture.
    pub(super) fn builds_of(&self, job: &str, runner: Option<Arch>) -> Builds {
        let own = |mode| runner.map_or(Builds::Unread, |arch| Builds::One(Build { arch, mode }));
        if MIRI_SELECTIONS.iter().any(|(lane, _)| *lane == job) {
            return own(Mode::Miri);
        }
        if job == LOOM {
            return own(Mode::Loom);
        }
        if job == KANI {
            return own(Mode::Kani);
        }
        if job == ASAN {
            return own(Mode::Asan);
        }
        if job == QEMU {
            return own(Mode::Plain);
        }
        let entry = match self.inventory {
            Value::Object(inventory) => match inventory.get("qualified") {
                Some(Value::Object(qualified)) => qualified.get(job),
                _ => None,
            },
            _ => None,
        };
        let Some(entry) = entry else {
            return Builds::Each(Mode::Plain);
        };
        let arch = match entry {
            Value::Object(entry) => entry.get("arch"),
            _ => None,
        };
        match arch {
            None => own(Mode::Plain),
            Some(arch) => {
                let named = text_of(Some(arch))
                    .and_then(|arch| Arch::LANE.into_iter().find(|one| *arch == one.name()));
                named.map_or(Builds::Unread, |arch| {
                    Builds::One(Build {
                        arch,
                        mode: Mode::Plain,
                    })
                })
            }
        }
    }

    /// `case_problem` returns why `test` names no case of the target of `krate` whose root
    /// `origin` names, a target that runs its own harness, or `None` where the table of cases
    /// in that root holds the case: the entry itself, and not the same spelling elsewhere in
    /// the source. The table is read for each build of `builds`, once a root: a build counts
    /// where it compiles the table with every module that encloses it and where its one
    /// `main` passes the table to a call, and a case of one such build is a case, as a test
    /// that one build holds is a test.
    ///
    /// # Errors
    ///
    /// The fault of the root's read. Where no build gives a table, the first build's fault:
    /// among them a module around the table under a condition the build's tables give no
    /// answer for, with the file's path.
    fn case_problem(
        &mut self,
        test: &Text,
        krate: &Text,
        origin: Origin,
        builds: Builds,
    ) -> Result<Option<Text>, Fault> {
        let (Some(name), Some(krate)) = (test.to_str(), krate.to_str()) else {
            return Ok(Some(Text::from("its name names no case")));
        };
        let key = (krate.to_owned(), origin, builds);
        if !self.cases.contains_key(&key) {
            // The catalog retains one copy of each case name across builds for the same root.
            let mut found: Option<BTreeSet<String>> = None;
            let (mut unread, mut refused) = (None, None);
            for build in builds.each() {
                let gate = &mut |attributes: &str| build.compiles(krate, attributes);
                let start = key.1.start();
                match self
                    .reader
                    .cases_from(OsStr::new(krate), start, build.name(), gate)
                {
                    Ok(Ok(cases)) => found.get_or_insert_default().extend(cases),
                    Ok(Err(problem)) => unread = unread.or(Some(problem)),
                    Err(error) => refused = refused.or(Some(error)),
                }
            }
            let found = match (found, refused, unread) {
                (Some(cases), ..) => Ok(cases.into_iter().collect()),
                (None, Some(error), _) => return Err(error.into()),
                (None, None, unread) => Err(unread.unwrap_or_default()),
            };
            self.cases.insert(key.clone(), found);
        }
        Ok(match &self.cases[&key] {
            Ok(cases) if cases.iter().any(|case| case == name) => None,
            Ok(_) => Some(Text::from(
                "the table of cases in its root holds no such case",
            )),
            Err(problem) => Some(text!("its root ", problem.as_str())),
        })
    }

    #[cfg(test)]
    pub(super) fn held_case_bytes(&self) -> usize {
        let held = self.cases.values().flatten().flatten();
        held.map(String::len).sum()
    }

    /// `scoped` returns whether the library of `krate`, rooted at `src/lib.rs`, runs its own
    /// harness, or why it has no root to read. `krate` is the crate that a lane
    /// that runs one library names, or the package that the `kani` checker's declaration
    /// names: that file is the one both queries of such a lane's citation read, and the one
    /// a `kani` control is read from. The library is asked as the command's `--lib` builds
    /// it, by [`Kind::Library`]: a binary of the library's key beside it refuses nothing,
    /// and a crate with no library gives its refusal, never the binary.
    ///
    /// # Errors
    ///
    /// `scoped` propagates [`rooting_and_harness`] faults, among them a crate with no manifest.
    fn scoped(&mut self, krate: &Text) -> Result<Result<bool, Text>, Fault> {
        let Some(name) = krate.to_str() else {
            return Ok(Err(Text::from("that crate's name names no directory")));
        };
        let target = name.replace('-', "_");
        let key = (name.to_owned(), target, Kind::Library);
        let (rooting, custom) = match self.rooted.get(&key) {
            Some(rooted) => rooted.clone(),
            None => {
                let rooted = rooting_and_harness(self.top, name, &key.1, key.2)?;
                self.rooted.insert(key.clone(), rooted.clone());
                rooted
            }
        };
        Ok(match rooting {
            Rooting::First => Ok(custom),
            other => {
                let words = other.cited_refusal(name, &key.1);
                let none = || format!("the manifest of {name} roots no library at src/lib.rs");
                Err(Text::from(words.unwrap_or_else(none)))
            }
        })
    }

    /// `flags` returns the `flags` of the first site named `test` in the declaration of the
    /// tag comparison job `job`, and an empty text for a site without the member and for a name
    /// that no site holds.
    fn flags(&mut self, test: &Text, job: &str) -> Result<Value, Fault> {
        let declared = self.checker_declaration(job)?;
        for site in super::values::items(member(declared, "sites")?, "sites")? {
            if python::equal(member(site, "site")?, &Value::String(test.clone())) {
                let flags = members(site)?.get("flags").cloned();
                return Ok(flags.unwrap_or_else(|| Value::String(Text::default())));
            }
        }
        Ok(Value::String(Text::default()))
    }

    /// `declares_test` returns whether `test` names a `#[test]` function where
    /// [`Self::item`] reads its text for `krate`, `origin` and `builds`. That is
    /// whether one build of `builds` compiles the function with every module on its
    /// way: the builds are asked in their order until one holds the test, each from the root
    /// through the function, so the attributes of a
    /// module and of the function below it are weighed for one and the same build.
    ///
    /// # Errors
    ///
    /// The fault of a source read. Where no build holds the test, the first
    /// build's fault: among them a module or a scope on the way under a condition the build's
    /// tables give no answer for, with the file's path.
    fn declares_test(
        &mut self,
        test: &Text,
        krate: &Text,
        origin: Origin,
        builds: Builds,
    ) -> Result<bool, Fault> {
        let Some(key) = item_key(test, krate, origin, builds) else {
            return Ok(false);
        };
        if let Some(&declared) = self.tests.get(&key) {
            return Ok(declared);
        }
        let (krate, start) = (OsStr::new(&key.1), key.2.start());
        let mut refused = None;
        let mut declared = false;
        for build in builds.each() {
            let gate = &mut |attributes: &str| build.compiles(&key.1, attributes);
            let name = build.name();
            match self
                .reader
                .declares_test_in(&key.0, krate, start, name, gate)
            {
                // One build that holds the test answers: no later build is asked.
                Ok(true) => {
                    declared = true;
                    break;
                }
                Ok(false) => {}
                Err(error) => refused = refused.or(Some(error)),
            }
        }
        if let (false, Some(error)) = (declared, refused) {
            return Err(error.into());
        }
        self.tests.insert(key, declared);
        Ok(declared)
    }

    /// `origin` returns where the sources of `place` are read from, by
    /// [`rooting_and_harness`]: the one root
    /// of its target, for a holder's place, for a place that a committed list of a target
    /// that is no holder gives a test, of another crate or of the holder's own, and for the
    /// place that the entry of a lane names. That root is
    /// the crate's library file, its binary root, `tests/<target>.rs` where the manifest builds
    /// the target there, or the file directly in `src` that the target's table names. For a
    /// target whose rooting table sets `harness = false`, the library's, a binary's or a test
    /// target's, and a holder among them, cited ids
    /// identify case strings, and `origin` asks the target's root for its
    /// table of cases ([`Read::Cases`]). Every other place is refused with
    /// [`Rooting::cited_refusal`]'s message.
    /// A holder's place at its crate's library is rooted as every other place is: by the
    /// crate's manifest, at the library file that manifest selects, with no read of another
    /// root of the crate. `origin` reads a crate's manifest once for a target and a kind. A lone
    /// surrogate in a place's crate or target makes the place
    /// unresolvable before `origin` performs any reads.
    /// `lane` says that the entry of the citing lane gives the place. Such a lane's command
    /// builds one kind of target, [`Kind::of_entry`]'s for the place, and the place is
    /// rooted among the targets of that kind alone: a key that only a binary holds is no
    /// target of a `--test` command. A holder's place and a committed list's are rooted
    /// across kinds, as a command that names none builds them.
    ///
    /// # Errors
    ///
    /// `origin` propagates the faults of [`rooting_and_harness`]: a manifest read that fails,
    /// a manifest that is no TOML package declaration or holds a `harness` member that is no
    /// boolean, and a crate or a target that names no directory entry.
    fn origin(&mut self, place: Place<'_>, lane: bool) -> Result<Read, Fault> {
        let (Some(krate), Some(target)) = (place.krate.to_str(), place.target.to_str()) else {
            return Ok(Read::Nothing);
        };
        let kind = if lane {
            Kind::of_entry(krate, target)
        } else {
            Kind::Every
        };
        let key = (krate.to_owned(), target.to_owned(), kind);
        let (rooting, custom) = match self.rooted.get(&key) {
            Some(rooted) => rooted.clone(),
            None => {
                let rooted = rooting_and_harness(self.top, krate, target, kind)?;
                self.rooted.insert(key, rooted.clone());
                rooted
            }
        };
        // A target that runs its own harness lists cases by strings of its own and holds no
        // test function under a cited id, so its root is asked for its table of cases. A
        // target is one by the table that roots it, and by no other table of its key.
        let read = |origin| {
            if custom {
                Read::Cases(origin)
            } else {
                Read::From(origin)
            }
        };
        Ok(match rooting {
            Rooting::First => read(Origin::Library),
            Rooting::Binary => read(Origin::Binary),
            Rooting::Tests => read(Origin::Target(target.to_owned())),
            Rooting::Source(path) => {
                // The path names one file directly in `src`, by its last component.
                let file = path.rsplit('/').next().unwrap_or(&path);
                read(Origin::Source(file.to_owned()))
            }
            Rooting::Elsewhere(_) | Rooting::Unbuilt | Rooting::Unread(_) => {
                let words = rooting.cited_refusal(krate, target);
                words.map_or(Read::Nothing, |words| Read::Refused(Text::from(words)))
            }
        })
    }
}

/// What [`Catalog::origin`] finds for a place: where its sources are read from, that its names
/// name no item, that its root is asked for a table of cases, or why its target has no root
/// to read.
enum Read {
    From(Origin),
    Nothing,
    /// The place is a target that runs its own harness: its cited ids are case strings of the
    /// table of cases in its root, read from where the origin names, and no path of a function.
    Cases(Origin),
    Refused(Text),
}

/// A [`Start`] as a cached answer's key holds it: one root of one crate, and never each root
/// of a crate or of every crate.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin {
    Library,
    Binary,
    Target(String),
    /// The root of a target at the file named, a file directly in `src` of its crate.
    Source(String),
}

impl Origin {
    fn start(&self) -> Start<'_> {
        match self {
            Self::Library => Start::Library,
            Self::Binary => Start::Binary,
            Self::Target(target) => Start::Target(target),
            Self::Source(file) => Start::Source(file),
        }
    }
}

/// The builds a read from one root asks for a record, by the lane that cites: the workspace
/// lane's build on each architecture of the lane's hosts, the one build that the citing
/// lane's command compiles, or none where that build's architecture is not established.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Builds {
    Each(Mode),
    One(Build),
    /// The citing lane's command compiles one build, and nothing establishes its
    /// architecture: no build is read, and a citation that needs a source is refused.
    Unread,
}

impl Builds {
    /// The builds, in the lane's order of architectures.
    fn each(self) -> Vec<Build> {
        match self {
            Self::Each(mode) => Arch::LANE.map(|arch| Build { arch, mode }).to_vec(),
            Self::One(build) => vec![build],
            Self::Unread => Vec::new(),
        }
    }
}

/// The key of an item's cached answer: the test id, the crate, where the lookup starts and
/// the builds it is read for.
type Item = (String, String, Origin, Builds);

/// `item_key` returns the key of `test` in `krate` from `origin` for `builds`, or `None` where
/// the test or the crate holds a lone surrogate, which names no item.
fn item_key(test: &Text, krate: &Text, origin: Origin, builds: Builds) -> Option<Item> {
    Some((
        test.to_str()?.to_owned(),
        krate.to_str()?.to_owned(),
        origin,
        builds,
    ))
}

fn refusal(code: &'static str, record: Value, reason: impl Into<Text>) -> Refusal {
    Refusal {
        code,
        record,
        reason: reason.into(),
    }
}

fn lane_name(job: &Text, module: Option<&Text>) -> Text {
    match module {
        Some(module) if !module.is_empty() => text!(*job, " ", *module),
        _ => job.clone(),
    }
}

/// `unmet` is the reason a control of `test` is refused for its violation `written`, or `None`
/// where the violation is admitted. `stands` says whether the text of the control's test holds
/// the violation, or for a tag comparison the flags of its site, and `expected` is the
/// reader's answer on the test's expected panic text, which is no text also for a control
/// whose test no `fn` was read for.
/// With no expected text the violation is admitted where it stands. With one, it is admitted
/// where the expected text holds it, whole or as a part, also where the function's text as
/// written lacks it: a test whose written `should_panic` the build keeps passes on a panic
/// whose message holds the expected text, so a
/// violation outside that text names no message the test is held to; the read is of the source
/// as written and expands no macro. An unreadable
/// `should_panic` refuses the control whatever its violation. A violation the expected text
/// holds does not show that the panic is the check the record means.
fn unmet(written: &Text, test: &Text, stands: bool, expected: ExpectedPanic) -> Option<Text> {
    let absent = || {
        text!(
            written.repr(),
            " is absent from the attributes and body of ",
            *test
        )
    };
    match expected {
        ExpectedPanic::NoText => (!stands).then(absent),
        ExpectedPanic::Text(expected) => {
            let expected = Text::from(expected);
            if expected.contains(written) {
                None
            } else if stands {
                Some(text!(
                    written.repr(),
                    " is absent from the expected panic text ",
                    expected.repr(),
                    " of ",
                    *test
                ))
            } else {
                Some(absent())
            }
        }
        ExpectedPanic::Unreadable => Some(text!(
            "the expected panic text of ",
            *test,
            " is unreadable: should_panic stands in another form than one #[should_panic] or ",
            "one #[should_panic(expected = \"<text>\")], or differs between the places of the ",
            "function, or macro syntax hides where the function's body opens"
        )),
    }
}

impl Catalog<'_> {
    /// `refusals` reports `baseline-mismatch` first when the catalog and inventory baselines
    /// differ. It then reports refusals in record order, followed by those for lanes whose job
    /// starts the credit command and that no record names, or that declare no module for a
    /// record to name, then those of the enveloped domains.
    ///
    /// # Errors
    ///
    /// `refusals` propagates read faults.
    pub(super) fn refusals(
        &mut self,
        catalog: &Value,
        jobs: &[(Text, WorkflowJob)],
    ) -> Result<Vec<Refusal>, Fault> {
        let mut refusals = Vec::new();
        let inventory = self.inventory;
        let baseline = members(catalog)?.get("baseline").unwrap_or(&Value::Null);
        let declared_baseline = member(inventory, "baseline")?;
        if !python::equal(baseline, declared_baseline) {
            let reason = text!(
                "catalog baseline ",
                python::repr_3_9(baseline),
                ", inventory ",
                super::values::said(declared_baseline)
            );
            refusals.push(refusal("baseline-mismatch", Value::Null, reason));
        }
        let job = |name: &str| {
            jobs.iter()
                .find(|(job, _)| *job == name)
                .map(|(_, job)| job)
        };
        let needs = job(GATE).map_or(&[][..], |gate| &gate.needs[..]);
        let required = Required::read(inventory, catalog, self.fuzz, self.library)?;
        let mut marks = Marks::default();
        let records = records_of(catalog)?;
        refusals.extend(absent(catalog)?);
        refusals.extend(keyed(catalog, self.fuzz));
        for (index, record) in records.iter().enumerate() {
            if let Some(refused) = malformed(index, record, self.fuzz) {
                refusals.push(refused);
                continue;
            }
            self.record(record, (needs, &job), &required, &mut marks, &mut refusals)?;
        }
        for (name, workflow) in jobs {
            if !workflow.starts_credit || ENVELOPED.contains(&name.to_str().unwrap_or_default()) {
                continue;
            }
            let modules = self.modules_of(name.to_str().unwrap_or_default())?;
            // A keyed job whose declaration names no module has no lane for a record to name,
            // so the loop below would check nothing of a job that starts the credit command.
            if modules.is_empty() {
                let reason = text!(
                    "the credited lane ",
                    name,
                    " declares no module for a record to name; its credit step would credit nothing"
                );
                let lane = Value::String(name.clone());
                refusals.push(refusal("uncovered-lane", lane, reason));
            }
            for module in modules {
                if !marks.covered.contains(&(name.clone(), module.clone())) {
                    let lane = lane_name(name, module.as_ref());
                    let reason = text!(
                        "no record names the credited lane ",
                        lane,
                        "; its credit step would credit nothing"
                    );
                    refusals.push(refusal("uncovered-lane", Value::String(lane), reason));
                }
            }
        }
        for name in ENVELOPED {
            let Some(workflow) = job(name) else {
                let reason = format!("the enveloped domain {name} has no workflow job");
                refusals.push(refusal("missing-job", Value::String(name.into()), reason));
                continue;
            };
            for reason in structure_gaps(&Text::from(name), workflow.structure(), needs)? {
                refusals.push(refusal(
                    "gate-structure",
                    Value::String(name.into()),
                    reason,
                ));
            }
        }
        Ok(refusals)
    }
}

#[derive(Default)]
struct Marks {
    seen: HashSet<Text>,
    covered: HashSet<(Text, Option<Text>)>,
}

type Jobs<'j> = (&'j [Text], &'j dyn Fn(&str) -> Option<&'j WorkflowJob>);

impl Catalog<'_> {
    /// `unresolved` returns why the cited `test` names no one test function where `resolved`
    /// places it for a record read for `builds`, or `None` for a test that does and for a
    /// case of a checker's declaration, which lists it. A unit test that names one function
    /// where it is placed is refused all the same where the target it is placed in drops it,
    /// or where no target is proved to keep it ([`Self::dropped`]). A test that no holder,
    /// no committed
    /// list and no entry of its lane places is refused: no source answers for it, and none is
    /// searched for. A test whose
    /// place, a holder's, another crate's, that of a target no holder answers for or the one
    /// its lane's entry names, is a
    /// target its manifest roots at a path no reader follows, or does not build, is refused
    /// with that reason. A test of a lane
    /// that runs one crate's library is asked of that crate's library file alone, under the
    /// lane's build, and is refused where the inventory names no crate for the lane or the
    /// crate's manifest roots no library the reader takes. A cited id of a target that runs
    /// its own harness is asked of the table of cases in that target's root, and is refused
    /// where the table holds no such case or is in a form the reader does not read. A test
    /// that a source answers for is refused where `builds` is [`Builds::Unread`]: its lane's
    /// command compiles one build, and nothing establishes that build's architecture.
    ///
    /// # Errors
    ///
    /// `unresolved` propagates the faults of a source read and the faults of [`Self::origin`]
    /// for the place of a test, among them a
    /// crate without a manifest, and the faults of [`Self::dropped`] for a test that a root
    /// declares. A read of a tools package's `src/tools/mod.rs` or
    /// `tests/tools.rs` also returns the faults of the splice of the build script's module
    /// lists, each with the path it implicates: the listed directory for a listing that fails,
    /// the entry for one the build script refuses or whose status lookup fails, and the
    /// including file where an outer attribute stands on its include.
    pub(super) fn unresolved(
        &mut self,
        test: &Text,
        resolved: Resolved<'_>,
        builds: Builds,
    ) -> Result<Option<Text>, Fault> {
        let head = || text!(*test, " is no #[test] fn under its module path in the ");
        // A citation that a source answers for needs the one build its lane's command compiles.
        let sourced = !matches!(
            resolved,
            Resolved::Unplaced
                | Resolved::Case
                | Resolved::Library(None)
                | Resolved::Foreign(_)
                | Resolved::NoLibrary(_)
                | Resolved::Shared(..)
        );
        if sourced && builds == Builds::Unread {
            let unread = " is cited by a lane whose command compiles one build, and nothing \
                          establishes that build's architecture: the workflow gives the \
                          lane's job no runner of one known architecture, or the lane's entry \
                          names an arch the reader does not know";
            return Ok(Some(text!(*test, unread)));
        }
        let (place, lane) = match resolved {
            Resolved::Unplaced => {
                let unplaced = " is placed by no required target and by no entry of the lane \
                                that cites it, so no source answers for it";
                return Ok(Some(text!(*test, unplaced)));
            }
            Resolved::Case => return Ok(None),
            Resolved::Library(None) => {
                let lane = " is cited by a lane that runs one crate's library, and the \
                            inventory's miri entry names no crate";
                return Ok(Some(text!(*test, lane)));
            }
            Resolved::Library(Some(krate)) => {
                let lane = text!(" is cited by a lane that runs the library of ", *krate);
                let custom = match self.scoped(krate)? {
                    Ok(custom) => custom,
                    Err(reason) => return Ok(Some(text!(*test, lane, ", and ", reason))),
                };
                // A library that runs its own harness is asked for its table of cases.
                if custom {
                    let problem = self.case_problem(test, krate, Origin::Library, builds)?;
                    return Ok(problem.map(|words| text!(*test, lane, ", and ", words)));
                }
                let declared = self.declares_test(test, krate, Origin::Library, builds)?;
                if declared {
                    let library = krate.to_str().unwrap_or_default().replace('-', "_");
                    let target = &Text::from(library);
                    return self.dropped(test, Place { krate, target }, &Origin::Library);
                }
                return Ok(Some(text!(head(), "library of the ", *krate, " sources")));
            }
            Resolved::Holder(place) | Resolved::Target(place) => (place, false),
            Resolved::Lane(place) => (place, true),
            Resolved::Shared(first, second) => {
                let targets = text!(first.shown(), " and ", second.shown());
                let listed = text!(*test, " is listed by the required targets ", targets);
                let reason = text!(listed, ", and a cited test belongs to one target");
                return Ok(Some(reason));
            }
            Resolved::Foreign(krate) => {
                let lane = " is cited by a lane whose command runs the library of ";
                let named = ", and the lane's entry in the inventory names the crate ";
                return Ok(Some(text!(*test, lane, self.library, named, *krate)));
            }
            Resolved::NoLibrary(place) => {
                let lane = " is cited by a lane whose command runs one crate's library, and \
                            the lane's entry names the target ";
                let other = ", which is no library of that crate";
                return Ok(Some(text!(*test, lane, place.shown(), other)));
            }
        };
        let listed = || text!(*test, " is listed for the target ", place.target);
        let origin = match self.origin(place, lane)? {
            Read::From(origin) => Some(origin),
            Read::Nothing => None,
            Read::Cases(origin) => {
                let problem = self.case_problem(test, place.krate, origin, builds)?;
                let listed = text!(listed(), " of crate ", place.krate);
                return Ok(problem.map(|words| text!(listed, ", and ", words)));
            }
            Read::Refused(reason) => {
                let listed = text!(listed(), " of crate ", place.krate);
                return Ok(Some(text!(listed, ", and ", reason)));
            }
        };
        if let Some(origin) = &origin
            && self.declares_test(test, place.krate, origin.clone(), builds)?
        {
            return self.dropped(test, place, origin);
        }
        // A read of one root names its place by target and crate.
        let target = text!("target ", place.target, " of the ", place.krate);
        Ok(Some(text!(head(), target, " sources")))
    }

    /// Why the target of `place` is no target of the unit test `test`, which its root at
    /// `origin` declares, or `None` for a test that the target's build keeps. A root that
    /// brings in the unit-test attribute hands each test function to the `unit_test!` in
    /// scope, which hands it to one root macro, and a target whose root expands that macro
    /// to nothing drops the function ahead of type checking: the function stands in each
    /// such root's text and is a test of one target, or of two for a direct test of a file
    /// of commands, whose macro the library's root and `cell_unit`'s both expand to the
    /// test. The targets are those the selector's check holds
    /// the crate's sources to, by [`Keepers`], and a test whose `unit_test!` definitions
    /// that check does not read is refused as kept by no proved target.
    ///
    /// # Errors
    ///
    /// The faults of [`Keepers::kept`].
    fn dropped(
        &mut self,
        test: &Text,
        place: Place<'_>,
        origin: &Origin,
    ) -> Result<Option<Text>, Fault> {
        let root = match origin {
            Origin::Library => "src/lib.rs".to_owned(),
            Origin::Binary => "src/main.rs".to_owned(),
            Origin::Target(target) => format!("tests/{target}.rs"),
            Origin::Source(file) => format!("src/{file}"),
        };
        let krate = place.krate.to_str().unwrap_or_default();
        let root = Path::new("crates").join(krate).join(root);
        let kept = self.keepers.kept(self.top, &root, test);
        let placed = text!(*test, " is placed in the target ", place.shown());
        Ok(match kept.map_err(selector_fault)? {
            Kept::Plain => None,
            Kept::In(targets) if targets.iter().any(|kept| *place.target == *kept) => None,
            Kept::In(targets) => {
                let drops = ", whose build drops it: the `unit_test!` in scope hands the test \
                             to the target ";
                Some(text!(placed, drops, targets.join(" and ").as_str()))
            }
            Kept::Unread(problem) => {
                let unproved = ", and no target is proved to keep it, since the selector's \
                                check does not read the `unit_test!` definitions that decide \
                                for it: ";
                Some(text!(placed, unproved, problem))
            }
        })
    }

    /// The package that the declaration of the `kani` checker names as the one its harnesses
    /// are compiled in, or `None` where the declaration holds no `package` that is a string.
    /// The declaration is read once.
    ///
    /// # Errors
    ///
    /// The fault of the declaration's read.
    fn kani_package(&mut self) -> Result<Option<Text>, Fault> {
        if self.package.is_none() {
            let checker = Checker::of(KANI).expect("kani is a checker's job");
            let declared = read_json(&spelled(&self.top.join(checker.declaration())))?;
            let package = match &declared {
                Value::Object(members) => text_of(members.get("package")).cloned(),
                _ => None,
            };
            self.package = Some(package);
        }
        Ok(self.package.clone().flatten())
    }

    /// `resolved_item` returns the text a control of `test` is judged against where `resolved`
    /// places the test, read for `builds`. For a `tlc` job that is the runner case's declared
    /// outcome, wherever the
    /// test is placed and also where two targets share it, as [`Self::runner_text`] gives it; a
    /// `quint` control and a tag comparison control are judged before a placement is asked. For
    /// a job that reads Rust source it is the function of the test's own target for a test
    /// that another crate lists or that the entry of its lane places, the function a holder
    /// resolves for a holder's test, from the one root of the holder's target, the library
    /// among them, the function in the library file of the crate a lane
    /// that runs one crate's library names, for a record of such a lane, and the empty text
    /// for a cited case of a target that runs its own harness: the case runs the function its
    /// table's entry names, which no reader binds to the case, so no function of the case's
    /// name answers for it. For a case of the `kani` checker it is the function of that path in the
    /// library of the package the checker's declaration names, and the empty text where the
    /// declaration names none or the package's manifest roots no library the reader takes;
    /// for a case of every other checker with no runner it is the empty text, which holds no
    /// violation. It is `None` for a test two targets
    /// share, for which no one function stands, for a test that nothing places and for a test
    /// whose target or lane has no root to read, each of which [`Self::unresolved`] refuses.
    ///
    /// With the text it returns what the attributes of the function the text is read from say
    /// of the panic the test expects, the answer of [`Self::item`]. A runner case's outcome and
    /// each empty text that no function is read for have no expected text. A `quint` control is
    /// judged by its case's outcome alone and does not reach this read.
    ///
    /// # Errors
    ///
    /// The faults of [`Self::unresolved`], the fault of a runner's listing and the fault of
    /// the read of the `kani` checker's declaration.
    fn resolved_item(
        &mut self,
        test: &Text,
        job: &str,
        resolved: Resolved<'_>,
        builds: Builds,
    ) -> Result<Option<(Text, ExpectedPanic)>, Fault> {
        let unread = |text: Text| Some((text, ExpectedPanic::NoText));
        if let Some(outcome) = self.runner_text(test, job)? {
            return Ok(unread(outcome));
        }
        let (place, lane) = match resolved {
            Resolved::Unplaced => return Ok(None),
            Resolved::Case => {
                let package = if job == KANI {
                    self.kani_package()?
                } else {
                    None
                };
                let Some(package) = package else {
                    return Ok(unread(Text::default()));
                };
                if self.scoped(&package)?.is_err() {
                    return Ok(unread(Text::default()));
                }
                return self.item(test, &package, Origin::Library, builds).map(Some);
            }
            Resolved::Library(None) => return Ok(None),
            Resolved::Library(Some(krate)) => {
                return Ok(match self.scoped(krate)? {
                    Ok(false) => Some(self.item(test, krate, Origin::Library, builds)?),
                    Ok(true) => unread(Text::default()),
                    Err(_) => None,
                });
            }
            Resolved::Shared(..) | Resolved::Foreign(_) | Resolved::NoLibrary(_) => {
                return Ok(None);
            }
            Resolved::Holder(place) | Resolved::Target(place) => (place, false),
            Resolved::Lane(place) => (place, true),
        };
        Ok(match self.origin(place, lane)? {
            Read::From(origin) => Some(self.item(test, place.krate, origin, builds)?),
            Read::Nothing | Read::Cases(_) => unread(Text::default()),
            Read::Refused(_) => None,
        })
    }

    /// The own text of `test` that a control of it is judged against for a record of `job`, whose
    /// lane runs on the architecture `runner`, by the text of [`Self::resolved_item`]. It is
    /// empty for a test that [`Self::unresolved`] refuses for the record, among them one that
    /// nothing places and a unit test that the build of its target drops.
    ///
    /// # Errors
    ///
    /// The faults of [`Self::unresolved`] and of [`Self::resolved_item`].
    pub(super) fn cited_text(
        &mut self,
        test: &Text,
        job: &str,
        resolved: Resolved<'_>,
        runner: Option<Arch>,
    ) -> Result<String, Fault> {
        let builds = self.builds_of(job, runner);
        if self.unresolved(test, resolved, builds)?.is_some() {
            return Ok(String::new());
        }
        let item = self.resolved_item(test, job, resolved, builds)?;
        let text = item.and_then(|(text, _)| text.to_str().map(str::to_owned));
        Ok(text.unwrap_or_default())
    }

    /// The text of [`Self::resolved_item`] alone, which the catalog's cases compare.
    #[cfg(test)]
    pub(super) fn resolved_text(
        &mut self,
        test: &Text,
        job: &str,
        resolved: Resolved<'_>,
        builds: Builds,
    ) -> Result<Option<Text>, Fault> {
        let item = self.resolved_item(test, job, resolved, builds)?;
        Ok(item.map(|(text, _)| text))
    }

    /// Whether `resolved` places a test in a target that runs its own harness, whose cited
    /// ids are case strings of the table of cases in its root.
    ///
    /// # Errors
    ///
    /// The faults of [`Self::origin`] for the place.
    fn runs_cases(&mut self, resolved: &Resolved<'_>) -> Result<bool, Fault> {
        let (place, lane) = match resolved {
            Resolved::Holder(place) | Resolved::Target(place) => (*place, false),
            Resolved::Lane(place) => (*place, true),
            Resolved::Library(Some(krate)) => return Ok(matches!(self.scoped(krate)?, Ok(true))),
            _ => return Ok(false),
        };
        Ok(matches!(self.origin(place, lane)?, Read::Cases(_)))
    }

    fn record(
        &mut self,
        record: &Value,
        (needs, job_of): Jobs<'_>,
        required: &Required,
        marks: &mut Marks,
        refusals: &mut Vec<Refusal>,
    ) -> Result<(), Fault> {
        let fields = members(record)?;
        let (Some(name), Some(job)) = (text_of(fields.get("id")), text_of(fields.get("job")))
        else {
            return Ok(());
        };
        let module = text_of(fields.get("module"));
        marks.covered.insert((job.clone(), module.cloned()));
        let named = || Value::String(name.clone());
        if !marks.seen.insert(name.clone()) {
            refusals.push(refusal(
                "duplicate-record",
                named(),
                "id repeats an earlier record",
            ));
        }
        let word = job.to_str().unwrap_or_default();
        match job_of(word).filter(|_| word != GATE) {
            None => {
                let reason = text!("job ", job.repr(), " is not a workflow job");
                refusals.push(refusal("missing-job", named(), reason));
            }
            Some(workflow) => {
                for reason in structure_gaps(job, workflow.structure(), needs)? {
                    refusals.push(refusal("gate-structure", named(), reason));
                }
            }
        }
        if word == "loom" || PROFILED.contains(&word) {
            let modules = self.modules_of(word)?;
            if !modules.iter().any(|known| known.as_ref() == module) {
                let shown = Value::Array(
                    modules
                        .into_iter()
                        .map(|module| module.map_or(Value::Null, Value::String))
                        .collect(),
                );
                let reason = text!(
                    "module ",
                    python::repr_3_9(fields.get("module").unwrap_or(&Value::Null)),
                    " is not among the ",
                    *job,
                    " modules ",
                    python::repr_3_9(&shown)
                );
                refusals.push(refusal("nonexistent-test", named(), reason));
            }
        }
        let (declared, ignored) = self.known_tests(job, module)?;
        let builds = self.builds_of(word, job_of(word).and_then(|job| job.arch));
        let controls = super::values::items(member(record, "controls")?, "controls")?;
        let cited = super::values::items(member(record, "tests")?, "tests")?
            .iter()
            .chain(
                controls
                    .iter()
                    .filter_map(|control| members(control).ok()?.get("test")),
            );
        for test in cited.filter_map(|test| text_of(Some(test))) {
            if ignored.contains(test) {
                let reason = text!(*test, " is a declared ignore");
                refusals.push(refusal("ignored-required-test", named(), reason));
            } else if !declared.contains(test) {
                let reason = text!(*test, " is not in the inventory for job ", *job);
                refusals.push(refusal("nonexistent-test", named(), reason));
            } else if let Some(reason) =
                self.unresolved(test, required.resolved(test, job, module), builds)?
            {
                refusals.push(refusal("nonexistent-test", named(), reason));
            }
        }
        for control in controls {
            let test = text_of(members(control)?.get("test"))
                .cloned()
                .unwrap_or_default();
            let violation = member(control, "violation")?;
            let Value::String(written) = violation else {
                let reason = text!("control ", test, " names no violation text");
                refusals.push(refusal("missing-violation", named(), reason));
                continue;
            };
            if !nonblank(violation) {
                let reason = text!("control ", test, " names no violation text");
                refusals.push(refusal("missing-violation", named(), reason));
                continue;
            }
            if !declared.contains(&test) {
                continue;
            }
            let reason = if word == "quint" {
                let outcome = self.runner_text(&test, word)?.unwrap_or_default();
                (*written != outcome)
                    .then(|| text!(written.repr(), " differs from the outcome of ", test))
            } else {
                // A tag comparison control states the flags of a site, which names no `fn`.
                let (stands, expected) = if TAG_COMPARE.contains(&word) {
                    let stands = holds(&self.flags(&test, word)?, written)?;
                    (stands, ExpectedPanic::NoText)
                } else {
                    let resolved = required.resolved(&test, job, module);
                    // A case of a target that runs its own harness runs the function its
                    // table's entry names, which no reader binds to the case: a control on it
                    // has no source to be judged against.
                    if self.runner_text(&test, word)?.is_none() && self.runs_cases(&resolved)? {
                        let unbound = " is on a case of a target that runs its own harness, \
                                       and no reader binds a case to the function that runs it";
                        let reason = text!("control ", test, unbound);
                        refusals.push(refusal("missing-violation", named(), reason));
                        continue;
                    }
                    // A citation that two targets share, or whose target has no root to read, is
                    // refused above and has no text.
                    let item = self.resolved_item(&test, word, resolved, builds)?;
                    let Some((text, expected)) = item else {
                        continue;
                    };
                    (text.contains(written), expected)
                };
                unmet(written, &test, stands, expected)
            };
            if let Some(reason) = reason {
                refusals.push(refusal("missing-violation", named(), reason));
            }
        }
        if !nonblank(member(record, "reference")?) {
            let reason = "the record names no independent reference";
            refusals.push(refusal("missing-reference", named(), reason));
        }
        Ok(())
    }
}
