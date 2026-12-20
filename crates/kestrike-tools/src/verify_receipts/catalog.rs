//! [`catalog_refusals`] judges the obligation catalog against the declared inventory and the jobs
//! of the workflow, as `admit` and every credit read it. [`workflow_jobs`] reads each job's needs,
//! timeout, step budgets, evidence upload and credit step from the workflow's lines, and
//! [`Catalog`] holds the checkout's answers that the judgment reads more than once in one call.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::checker::{CHECKERS, Checker, PROFILED, TAG_COMPARE, checker_declaration};
use super::fault::Fault;
use super::quint_cases::Runner;
use super::records::{keyed, malformed, records_of};
use super::report::Refusal;
use super::shared::nonblank;
use super::starts::{REJUDGE, Starts};
use super::values::{holds, member, members};
use super::workspace::{GATE, Job, structure_gaps};
use crate::classes::{WORD, compiled};
use crate::control_text::{ExpectedPanic, Reader};
use crate::json::{Integer, Object, Text, Value};
use crate::selector::selection_of;
use crate::text::text;
use crate::{python, tla_check};

/// The enveloped domains, each credited from its own receipt and judged by its job's structure.
pub(super) const ENVELOPED: [&str; 2] = ["asan", "qemu"];

/// `MIRI_SELECTIONS` pairs each lane with its scoped Miri inventory selection.
const MIRI_SELECTIONS: [(&str, &str); 2] = [("miri", "miri"), ("sweep", "miri_sweep")];

/// The text a workflow line holds where its step credits the lane through this tool.
const CREDIT_STEP: &str = "verify-receipts credit";

static JOB_LINE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A  (?:{WORD}|-)+:\z")));
static NEEDS: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A    needs: \[?([^\]]+)\]?\z"));
static TIMEOUT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A    timeout-minutes: (\d+)\z"));
static BUDGET: LazyLock<Regex> = LazyLock::new(|| compiled(r"timeout --kill-after=\d+s (\d+)m"));

#[derive(Debug)]
pub(super) struct WorkflowJob {
    pub needs: Vec<Text>,
    pub timeout: Option<Integer>,
    pub budget: Integer,
    pub upload: bool,
    pub credit: bool,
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
}

fn decimal(digits: &str) -> Result<Integer, Fault> {
    python::decimal(digits).map_err(|reason| Fault::new("ValueError", reason))
}

/// `workflow_jobs` parses `text` after the first exact `jobs:` line, with Python's
/// `str.splitlines` semantics. Two spaces followed by a job name and `:` open a job; a repeated
/// header resumes the job with that name. A line beginning with six spaces and `- ` opens a step.
/// A job's last `needs:` and `timeout-minutes:` line at an indent of four set its needs and
/// timeout, and every `timeout --kill-after=Ns Mm` of its lines adds `M` to its budget. A job
/// uploads where one step holds `uses: actions/upload-artifact`, `if: always()` and
/// `if-no-files-found: error`, and credits where one step holds [`CREDIT_STEP`] and `if: always()`.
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
            job.credit = steps.iter().any(|s| s.credit && s.always);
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
    if line.starts_with("      - ") {
        steps.push(Step::default());
        *open = true;
    }
    if let Some(step) = steps.last_mut().filter(|_| *open) {
        step.always |= line.contains("if: always()");
        step.upload |= line.contains("uses: actions/upload-artifact");
        step.strict |= line.contains("if-no-files-found: error");
        step.credit |= line.contains(CREDIT_STEP);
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
    for found in BUDGET.captures_iter(line) {
        let minutes = decimal(&found[1])?;
        job.budget = Integer::sum([&job.budget, &minutes])
            .ok_or_else(|| Fault::new("ValueError", "a job's step budget holds too many digits"))?;
    }
    Ok(())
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
/// a profiled job that the workflow credits, whose profiles the judgment holds to the records.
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
        let named =
            |(name, workflow): &(Text, WorkflowJob)| workflow.credit && name.to_str() == Some(job);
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

/// `Catalog` judges records for one command. It reads each checker declaration and each runner's
/// cases once, and its reader keeps the `fn` it selects for each control's test, since the
/// checkout's sources stay unchanged for the call.
pub(super) struct Catalog<'a> {
    top: &'a Path,
    quint: &'a Runner,
    inventory: &'a Value,
    fuzz: &'a [Text],
    qualified: &'a [Text],
    declarations: HashMap<&'static str, Value>,
    runners: HashMap<&'static str, HashMap<String, String>>,
    tests: HashMap<(String, String), bool>,
    reader: Reader<'a>,
}

impl<'a> Catalog<'a> {
    /// `new` constructs a `Catalog` for the declared `inventory`; `quint` lists the Quint
    /// runner's cases, `fuzz` names the lanes whose records may name no test, and `qualified`
    /// the qualified test lanes.
    pub(super) fn new(
        top: &'a Path,
        quint: &'a Runner,
        inventory: &'a Value,
        fuzz: &'a [Text],
        qualified: &'a [Text],
    ) -> Self {
        Self {
            top,
            quint,
            inventory,
            fuzz,
            qualified,
            declarations: HashMap::new(),
            runners: HashMap::new(),
            tests: HashMap::new(),
            reader: Reader::new(top),
        }
    }

    /// `checker_declaration` returns the declaration for `job`. For Kani, the judge expands the
    /// returned object's `profiles`.
    ///
    /// # Errors
    ///
    /// `checker_declaration` propagates declaration read faults and Kani startup faults, and
    /// returns a `KeyError` fault for a `job` absent from `CHECKERS`.
    pub(super) fn checker_declaration(&mut self, job: &str) -> Result<&Value, Fault> {
        let checker =
            Checker::of(job).ok_or_else(|| Fault::new("KeyError", Text::from(job).repr()))?;
        let name = checker.job();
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

    /// `control_text` returns the text of a control's test: a TLC or Quint runner case's
    /// declared outcome, or the function's own text in the reader's item of the one `fn` the
    /// test's module path reaches in `krate`, `*` for any crate, which [`Reader::own_text`]
    /// gives. The item is the function's run of one-line attributes, its header and the text
    /// through the close of the first `{` behind the header. That block is the body where the
    /// function has one and its signature holds no block; a block of the signature, as the
    /// length of an array, is the function's own. Behind a declaration with no body and no
    /// block in its signature the block is a later item's, and the text ends where the
    /// declaration ends, so it holds no part of that item. A
    /// control's violation is judged against that
    /// text where its test names no expected panic text, and [`unmet`] states the judgment of a
    /// test that names one. An unmatched name yields an
    /// empty string, and so does an item whose first line opens with the end of a comment or
    /// of a literal that opens above it. So does a `test` that holds a lone surrogate: behind
    /// the listing of the
    /// runner's cases for a `tlc` or `quint` job, whatever `krate` holds, and with no read of an
    /// item for another job, where a `krate` that holds one yields the empty string as well.
    /// A tag comparison control is judged against its site's [`Self::flags`].
    ///
    /// # Errors
    ///
    /// `control_text` returns the fault of [`Runner::outcomes`] when the Quint runner's cases
    /// cannot be listed and propagates declaration read and module lookup faults.
    pub(super) fn control_text(
        &mut self,
        test: &Text,
        job: &str,
        krate: &Text,
    ) -> Result<Text, Fault> {
        if let Some(runner) = ["tlc", "quint"].into_iter().find(|runner| *runner == job) {
            // The cases are listed first, and an id that holds a lone surrogate names none.
            let cases = self.runner_cases(runner)?;
            let text = test.to_str().and_then(|name| cases.get(name));
            return Ok(text
                .map(|text| Text::from(text.clone()))
                .unwrap_or_default());
        }
        // A test id or a crate name that holds a lone surrogate names no item.
        let (Some(name), Some(krate)) = (test.to_str(), krate.to_str()) else {
            return Ok(Text::default());
        };
        let text = self.reader.own_text(name, OsStr::new(krate))?;
        Ok(Text::from(text))
    }

    /// `expected_panic` returns what the attributes of a control's test say of the panic the
    /// test expects, for a control whose test [`Self::control_text`] reads from a source:
    /// the answer of [`Reader::expected_panic`] for the `fn` that text is the source of. The
    /// text of a `tlc` control is its runner case's outcome, and a test id or a crate name that
    /// holds a lone surrogate names no item, so each has no expected text. A `quint` control is
    /// judged by its case's outcome alone and does not reach this read.
    ///
    /// # Errors
    ///
    /// `expected_panic` propagates module lookup faults.
    fn expected_panic(
        &mut self,
        test: &Text,
        job: &str,
        krate: &Text,
    ) -> Result<ExpectedPanic, Fault> {
        let (Some(name), Some(krate), false) = (test.to_str(), krate.to_str(), job == "tlc") else {
            return Ok(ExpectedPanic::NoText);
        };
        Ok(self.reader.expected_panic(name, OsStr::new(krate))?)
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

    fn declares_test(&mut self, test: &Text, krate: &Text) -> Result<bool, Fault> {
        let (Some(test), Some(krate)) = (test.to_str(), krate.to_str()) else {
            return Ok(false);
        };
        let key = (test.to_owned(), krate.to_owned());
        if let Some(&declared) = self.tests.get(&key) {
            return Ok(declared);
        }
        let declared = self.reader.declares_test(&key.0, OsStr::new(&key.1))?;
        self.tests.insert(key, declared);
        Ok(declared)
    }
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
            "function"
        )),
    }
}

impl Catalog<'_> {
    /// `refusals` reports `baseline-mismatch` first when the catalog and inventory baselines
    /// differ. It then reports refusals in record order, followed by those for credited lanes that
    /// no record names, then those of the enveloped domains.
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
        let mut derived: HashMap<Text, Text> = HashMap::new();
        for (krate, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            let Some(required) = members(declaration)?.get("required") else {
                continue;
            };
            for (_, witnesses) in members(required)?.iter() {
                if members(witnesses)?.get("catalog").is_some() {
                    for name in python::iterated(member(witnesses, "tests")?)
                        .unwrap_or_default()
                        .iter()
                    {
                        if let Value::String(name) = super::values::key(name)? {
                            derived.insert(name.clone(), krate.clone());
                        }
                    }
                }
            }
        }
        let mut marks = Marks::default();
        let records = records_of(catalog)?;
        refusals.extend(keyed(catalog, self.fuzz));
        for (index, record) in records.iter().enumerate() {
            if let Some(refused) = malformed(index, record, self.fuzz) {
                refusals.push(refused);
                continue;
            }
            self.record(record, (needs, &job), &derived, &mut marks, &mut refusals)?;
        }
        for (name, workflow) in jobs {
            if !workflow.credit || ENVELOPED.contains(&name.to_str().unwrap_or_default()) {
                continue;
            }
            for module in self.modules_of(name.to_str().unwrap_or_default())? {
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
    fn record(
        &mut self,
        record: &Value,
        (needs, job_of): Jobs<'_>,
        derived: &HashMap<Text, Text>,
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
            } else if let Some(krate) = derived.get(test)
                && !self.declares_test(test, krate)?
            {
                let reason = text!(
                    *test,
                    " is no #[test] fn under its module path in the ",
                    *krate,
                    " sources"
                );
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
            let any = Text::from("*");
            let krate = derived.get(&test).unwrap_or(&any);
            let reason = if word == "quint" {
                (*written != self.control_text(&test, word, &any)?)
                    .then(|| text!(written.repr(), " differs from the outcome of ", test))
            } else {
                // A tag comparison control states the flags of a site, which names no `fn`.
                let (stands, expected) = if TAG_COMPARE.contains(&word) {
                    let stands = holds(&self.flags(&test, word)?, written)?;
                    (stands, ExpectedPanic::NoText)
                } else {
                    let stands = self.control_text(&test, word, krate)?.contains(written);
                    (stands, self.expected_panic(&test, word, krate)?)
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
