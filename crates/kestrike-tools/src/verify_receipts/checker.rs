//! A checker lane's judge derives the lane's report and receipt from the lane's evidence
//! directory. [`derive_checker_receipt`] starts the judge's tool with the command `derive` and
//! returns the receipt the tool prints, with the answer whether the lane's `report.json` holds
//! the report the tool prints.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::credit::CheckerAnswers;
use super::evidence::named;
use super::fault::Fault;
use super::rows::repo_relative;
use super::shared::{Crash, read_json, same_json, spelled};
use super::starts::{Limit, Starts, Variable};
use super::values::said;
use crate::genmc::refusal::Error as JudgeError;
use crate::json::{Object, Text, Value};
use crate::judge_quint::{CI_RUN, HOST_RUN};
use crate::text::text;
use crate::{genmc, judge_tlc, kani, python};

/// The tag comparison lanes, one for each architecture. Both share one declaration and one judge.
pub const TAG_COMPARE: [&str; 2] = ["tag-compare-x86-64", "tag-compare-aarch64"];

/// The checker jobs whose records and receipts name a profile as their module.
pub const PROFILED: [&str; 3] = ["genmc", "kani", "tlc"];

/// The job of the Quint lane, whose records the pointer rule reads a link to.
pub(super) const QUINT: &str = "quint";

/// The path of the Quint lane's declaration below a checkout's top.
pub(super) const QUINT_DECLARATION: &str = "verification/quint/expected.json";

/// A checker job, the path of its declaration below the top level, and the tool that judges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checker {
    job: &'static str,
    declaration: &'static str,
    tool: &'static str,
}

const fn checker(job: &'static str, declaration: &'static str, tool: &'static str) -> Checker {
    Checker {
        job,
        declaration,
        tool,
    }
}

const TAG_DECLARATION: &str = "verification/tag-compare/expected.json";
const TAG_TOOL: &str = "scan-tag-compare";

pub const CHECKERS: [Checker; 8] = [
    checker("rc11", "verification/rc11/expected.json", "judge-rc11"),
    checker("genmc", "verification/genmc/expected.json", "judge-genmc"),
    checker("verus", "verification/verus/expected.json", "judge-verus"),
    checker("kani", "verification/kani/expected.json", "judge-kani"),
    checker("tlc", "verification/tlc/expected.json", "judge-tlc"),
    checker(QUINT, QUINT_DECLARATION, "judge-quint"),
    checker(TAG_COMPARE[0], TAG_DECLARATION, TAG_TOOL),
    checker(TAG_COMPARE[1], TAG_DECLARATION, TAG_TOOL),
];

impl Checker {
    pub fn of(job: &str) -> Option<&'static Self> {
        CHECKERS.iter().find(|checker| checker.job == job)
    }

    pub fn job(&self) -> &'static str {
        self.job
    }

    pub fn declaration(&self) -> &'static str {
        self.declaration
    }

    pub fn tool(&self) -> &'static str {
        self.tool
    }

    pub fn profiled(&self) -> bool {
        PROFILED.contains(&self.job)
    }

    /// `admission_files` names the files that the catalog's judgment reads by their paths in
    /// the checkout where it reads this checker's declaration: the declaration, and for the
    /// Kani lane, whose judge expands its declaration against the Verus lane's, that lane's
    /// declaration and its trust inventory as well.
    pub(super) fn admission_files(&self) -> Vec<&'static str> {
        match self.job {
            "kani" => vec![self.declaration, kani::VERUS, kani::INVENTORY],
            _ => vec![self.declaration],
        }
    }
}

/// The workflow run and attempt whose shard runs a Quint join judges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    id: OsString,
    attempt: OsString,
}

impl Run {
    pub fn new(id: &OsStr, attempt: &OsStr) -> Self {
        Self {
            id: id.to_owned(),
            attempt: attempt.to_owned(),
        }
    }

    /// `variables` names this run in a judge's environment as a workflow run: the run's id and
    /// attempt in the two variables of [`CI_RUN`], and [`HOST_RUN`] removed, since
    /// [`crate::judge_quint::shard_run`] refuses a host run beside either of the two.
    pub(super) fn variables(&self) -> [Variable<'_>; 3] {
        [
            (CI_RUN[0], Some(&self.id)),
            (CI_RUN[1], Some(&self.attempt)),
            (HOST_RUN, None),
        ]
    }
}

/// The receipt a judge derives from a lane's evidence, and whether the lane's `report.json` is
/// the report of that judgment by [`same_json`].
#[derive(Clone, Debug, PartialEq)]
pub struct Derived {
    receipt: Value,
    reported: bool,
}

impl Derived {
    pub fn receipt(&self) -> &Value {
        &self.receipt
    }

    pub fn into_receipt(self) -> Value {
        self.receipt
    }

    pub fn reported(&self) -> bool {
        self.reported
    }
}

/// The bounds of one start of the tool `judge-tlc`: 60 seconds and a result of 64 MiB.
pub const TLC: Limit = Limit::new(NonZeroU32::new(60).unwrap(), 64 << 20);

fn option(name: &str, value: &OsStr) -> OsString {
    let mut word = OsString::from(name);
    word.push("=");
    word.push(value);
    word
}

/// `pair` reads the document a judge's `derive` printed: one object whose only members are
/// `receipt` and `report`, in either order.
fn pair(printed: Value) -> Result<(Value, Value), String> {
    let Value::Object(members) = printed else {
        return Err("it holds no JSON object".to_owned());
    };
    let (mut receipt, mut report) = (None, None);
    for (name, member) in members.into_members() {
        match name.to_str() {
            Some("receipt") => receipt = Some(member),
            Some("report") => report = Some(member),
            _ => return Err(format!("it holds the member {}", name.repr())),
        }
    }
    receipt
        .zip(report)
        .ok_or_else(|| "it lacks a receipt or a report".to_owned())
}

/// `derive_checker_receipt` starts `<tool> derive --evidence=<evidence>` under `limit`, with
/// `--revision=<revision>` for a given revision and `--profile=<module>` for a given module of a
/// job in [`PROFILED`], and then reads `report.json` of `evidence` once. The judge of the job
/// `tlc` starts under [`TLC`] and always takes a revision, the text `None` where none is given,
/// since `judge-tlc derive` needs the option. The judge of the job
/// `quint` started with a `run` has this process's environment changed by [`Run::variables`];
/// with no `run`, and for every other job, the judge has this process's environment.
///
/// # Errors
///
/// `derive_checker_receipt` returns the crashes of [`Starts::json`], so a judge that exits
/// with another code than 0, writes to standard error, runs past `limit` or prints more than its
/// bytes derives no receipt, and neither does an output whose read finds no room. It returns
/// the crash `<tool> derive printed no report and receipt:
/// <reason>` for an output that is no UTF-8, no strict JSON, no object, or an object with a
/// member other than the two or without one of them, and the crash of [`read_json`] for the
/// lane's `report.json`.
pub fn derive_checker_receipt(
    starts: &Starts,
    limit: Limit,
    checker: &Checker,
    module: Option<&OsStr>,
    evidence: &Path,
    revision: Option<&OsStr>,
    run: Option<&Run>,
) -> Result<Derived, Crash> {
    let mut words = vec![
        OsString::from("derive"),
        option("--evidence", evidence.as_os_str()),
    ];
    let tlc = checker.job == "tlc";
    let revision = revision.or_else(|| tlc.then_some(OsStr::new("None")));
    words.extend(revision.map(|revision| option("--revision", revision)));
    let limit = if tlc { TLC } else { limit };
    let profile = module.filter(|_| checker.profiled());
    words.extend(profile.map(|module| option("--profile", module)));
    let variables = run.filter(|_| checker.job == QUINT).map(Run::variables);
    let environment = variables.as_ref().map_or(&[][..], |set| &set[..]);
    let printed = starts.json(checker.tool, &words, limit, environment)?;
    let (receipt, report) = printed.and_then(pair).map_err(|reason| {
        Crash::new(text!(
            *checker.tool,
            " derive printed no report and receipt: ",
            *reason.as_str()
        ))
    })?;
    let saved = read_json(&named(evidence, "report.json"))?;
    Ok(Derived {
        receipt,
        reported: same_json(&report, &saved),
    })
}

/// `listed_paths` starts `<tool> <command>` under `limit`, with `--evidence=<evidence>` for a
/// given `evidence`, and parses its UTF-8 output as
/// strict JSON: one array of nonempty strings. Each string is a path, joined to the top level of
/// `starts`, so an absolute path stands as the judge printed it.
///
/// # Errors
///
/// `listed_paths` returns a `Crash` fault: the crash of [`Starts::json`], or `<tool> <command>
/// printed no list of paths: <reason>` for any other output.
fn listed_paths(
    starts: &Starts,
    limit: Limit,
    tool: &str,
    command: &str,
    evidence: Option<&Path>,
) -> Result<Vec<PathBuf>, Fault> {
    let words: Vec<OsString> = std::iter::once(OsString::from(command))
        .chain(evidence.map(|evidence| option("--evidence", evidence.as_os_str())))
        .collect();
    let printed = starts.json(tool, &words, limit, &[])?;
    let refused = |reason: &str| {
        let sentence = text!(*tool, " ", *command, " printed no list of paths: ", *reason);
        Fault::from(Crash::new(sentence))
    };
    let Value::Array(paths) = printed.map_err(|reason| refused(&reason))? else {
        return Err(refused("it holds no JSON array"));
    };
    let joined = |path: &Value| match path {
        Value::String(path) if !path.is_empty() => path.to_os(),
        _ => None,
    };
    paths
        .iter()
        .map(|path| {
            joined(path)
                .map(|path| starts.top().join(path))
                .ok_or_else(|| refused(&format!("it holds {}", python::repr_3_9(path))))
        })
        .collect()
}

/// `repository_paths` starts `<tool> <command>` under `limit` and reads its output as UTF-8
/// lines, one repository path a line: the output ends in a line feed, no line stands twice, and
/// each line is a path [`repo_relative`] takes with no empty, `.` or `..` component. Each path
/// is joined to the top level of `starts`.
///
/// # Errors
///
/// `repository_paths` returns a `Crash` fault: the crash of [`Starts::output`], `<tool>
/// <command> printed no UTF-8: <reason>`, and for any other output `<tool> <command> printed
/// <text>, which is no list of repository paths`, with the output's first 200 code points
/// written as Python 3.9 writes a text.
fn repository_paths(
    starts: &Starts,
    limit: Limit,
    tool: &str,
    command: &str,
) -> Result<Vec<PathBuf>, Fault> {
    let printed = starts.output(tool, &[OsString::from(command)], limit, &[])?;
    let text = str::from_utf8(&printed).map_err(|error| {
        let reason = error.to_string();
        Crash::new(text!(*tool, " ", *command, " printed no UTF-8: ", *reason))
    })?;
    let paths: Vec<&str> = text
        .strip_suffix('\n')
        .map_or(Vec::new(), |body| body.split('\n').collect());
    let named = |path: &&str| {
        repo_relative(&Value::String(Text::from(*path)))
            && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
    };
    let distinct: HashSet<&str> = paths.iter().copied().collect();
    if paths.is_empty() || distinct.len() != paths.len() || !paths.iter().all(named) {
        let opening: String = text.chars().take(200).collect();
        let shown = python::repr_3_9(&Value::String(Text::from(opening.as_str())));
        let sentence = text!(
            *tool,
            " ",
            *command,
            " printed ",
            *shown,
            ", which is no list of repository paths"
        );
        return Err(Crash::new(sentence).into());
    }
    Ok(paths.iter().map(|path| starts.top().join(path)).collect())
}

/// `patches` returns the entries of `folder` whose names end in `.patch`, in ascending order of
/// their names' bytes. It returns an empty list when opening `folder` yields `ENOENT`, `ENOTDIR` or
/// `ELOOP`.
fn patches(folder: &Path) -> Result<Vec<PathBuf>, Fault> {
    let listed = fs::read_dir(folder).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()
    });
    let absent = [libc::ENOENT, libc::ENOTDIR, libc::ELOOP];
    let mut names = match listed {
        Ok(names) => names,
        Err(error)
            if error
                .raw_os_error()
                .is_some_and(|code| absent.contains(&code)) =>
        {
            Vec::new()
        }
        Err(error) => return Err(Fault::system(folder, &error)),
    };
    names.retain(|name| name.as_bytes().ends_with(b".patch"));
    names.sort();
    Ok(names.into_iter().map(|name| folder.join(name)).collect())
}

/// `litmus_tests` resolves `<name>.litmus` against `litmus` for each name (absolute paths retain
/// their root). It takes the names from `tests`: an object's member names or an array's
/// elements, in the order [`python::sorted`] gives them. A name that is not a string takes its
/// Python `str` form.
fn litmus_tests(litmus: &Path, tests: &Value) -> Result<Vec<PathBuf>, Fault> {
    let names: Vec<Value> = match tests {
        Value::Object(tests) => tests
            .iter()
            .map(|(name, _)| Value::String(name.clone()))
            .collect(),
        Value::Array(names) => names.clone(),
        other => {
            let kind = python::type_name(other);
            return Err(Fault::new(
                "TypeError",
                format!("the tests are a {kind}, no list"),
            ));
        }
    };
    let names = python::sorted(names).map_err(|pair| {
        let (later, earlier) = (
            python::type_name(&pair.later),
            python::type_name(&pair.earlier),
        );
        let reason = format!("'<' not supported between instances of '{later}' and '{earlier}'");
        Fault::new("TypeError", reason)
    })?;
    names
        .iter()
        .map(|name| {
            let file = text!(said(name), ".litmus");
            file.to_os().map(|file| litmus.join(file)).ok_or_else(|| {
                Fault::new("UnicodeEncodeError", text!(file.repr(), " names no file"))
            })
        })
        .collect()
}

/// `checker_inputs` returns the path of a checker lane's declaration and of each committed input
/// its receipt binds. `checker_inputs` preserves absolute paths from judge output and absolute
/// litmus paths. By job:
///
/// - `verus` and `kani`: the list `<tool> committed` prints;
/// - `tlc`: the declaration, then the files of [`judge_tlc::model_files`];
/// - `quint`: the declaration, the TLC registry, which declares the jar of the temporal cases, then the paths
///   `judge-quint model-files` prints, one a line;
/// - a job of [`TAG_COMPARE`]: the declaration alone;
/// - every other job, read from its declaration. A declaration with a member `tests` binds
///   itself and the paths [`litmus_tests`] resolves against the sibling `litmus` directory. A
///   declaration without `tests` binds itself, the RC11 declaration, `provision.sh` and each
///   `patches/*.patch` beside it, and the list `<tool> declared-sources` prints.
///
/// # Errors
///
/// `checker_inputs` returns a `Crash` fault for a judge's list that [`Starts::output`] refuses,
/// for a list of `verus`, `kani` or `genmc` whose read finds no room or that is no JSON array
/// of nonempty strings, for a
/// list of `quint` that is no lines of distinct repository paths, and for a declaration
/// [`read_json`] refuses;
/// an `OSError` fault if listing `tla` fails; a system fault if listing `patches` fails with an
/// error other than `ENOENT`, `ENOTDIR` or `ELOOP`; and a `TypeError`
/// fault for a declaration that is no object, for `tests` that are neither an object nor an
/// array, and for test names that Python's `<` leaves unordered.
pub fn checker_inputs(
    starts: &Starts,
    limit: Limit,
    checker: &Checker,
    evidence: &Path,
) -> Result<Vec<PathBuf>, Fault> {
    let top = starts.top();
    let declaration = top.join(checker.declaration);
    let listed =
        |command: &str, evidence| listed_paths(starts, limit, checker.tool, command, evidence);
    let mut inputs = vec![declaration.clone()];
    match checker.job {
        "verus" => return listed("committed", None),
        "kani" => return listed("committed", Some(evidence)),
        "tlc" => inputs.extend(judge_tlc::model_files(top).map_err(judge_fault)?),
        QUINT => {
            inputs.push(top.join(judge_tlc::REGISTRY));
            inputs.extend(repository_paths(
                starts,
                limit,
                checker.tool,
                "model-files",
            )?);
        }
        job if TAG_COMPARE.contains(&job) => {}
        _ => {
            let Value::Object(declared) = read_json(&spelled(&declaration))? else {
                let reason = text!(*checker.declaration, " holds no JSON object");
                return Err(Fault::new("TypeError", reason));
            };
            if let Some(tests) = declared.get("tests") {
                let litmus = declaration.with_file_name("litmus");
                inputs.extend(litmus_tests(&litmus, tests)?);
            } else {
                let sources = listed("declared-sources", None)?;
                inputs.push(top.join(CHECKERS[0].declaration));
                inputs.push(declaration.with_file_name("provision.sh"));
                inputs.extend(patches(&declaration.with_file_name("patches"))?);
                inputs.extend(sources);
            }
        }
    }
    Ok(inputs)
}

/// `kani_declaration` starts `judge-kani profiles` under `limit` and returns an object whose one
/// member `profiles` holds what the judge printed: each profile's name with the harnesses the
/// judge expands the declaration's band families into.
///
/// # Errors
///
/// `kani_declaration` returns the crash of [`Starts::json`], and the crash `judge-kani
/// profiles printed no profiles: <reason>` for an output that is no UTF-8, no strict JSON, or
/// no object whose members are arrays of strings.
pub fn kani_declaration(starts: &Starts, limit: Limit) -> Result<Value, Crash> {
    const TOOL: &str = "judge-kani";
    let printed = starts.json(TOOL, &[OsString::from("profiles")], limit, &[])?;
    let refused =
        |reason: &str| Crash::new(text!(*TOOL, " profiles printed no profiles: ", *reason));
    let profiles = printed.map_err(|reason| refused(&reason))?;
    let lists = |harnesses: &Value| {
        matches!(harnesses, Value::Array(names)
            if names.iter().all(|name| matches!(name, Value::String(_))))
    };
    match &profiles {
        Value::Object(members) if members.iter().all(|(_, harnesses)| lists(harnesses)) => {}
        _ => return Err(refused("it holds no object of string lists")),
    }
    let mut declared = Object::new();
    declared.insert("profiles", profiles);
    Ok(Value::Object(declared))
}

pub fn checker_declaration(
    starts: &Starts,
    limit: Limit,
    checker: &Checker,
) -> Result<Value, Crash> {
    if checker.job == "kani" {
        return kani_declaration(starts, limit);
    }
    read_json(&spelled(&starts.top().join(checker.declaration)))
}

/// `judge_fault` keeps the class of an error a judge's library returns: a judge's own refusal is
/// a `Crash` fault with its reason, and every other error a fault of the Python exception class
/// the library's variant stands for.
fn judge_fault(error: JudgeError) -> Fault {
    let class = match &error {
        JudgeError::Refusal(_) => "Crash",
        JudgeError::Os(_) => "OSError",
        JudgeError::Value(_) => "ValueError",
        JudgeError::Key(_) => "KeyError",
        JudgeError::Type(_) => "TypeError",
        JudgeError::Runtime(_) => "RecursionError",
        JudgeError::Loop(_) => "RuntimeError",
        JudgeError::Index(_) => "IndexError",
    };
    Fault::new(class, error.to_string())
}

fn unknown(job: &str) -> Fault {
    Fault::new("KeyError", Text::from(job).repr())
}

/// `CheckerJudges` supplies judge data for checker-lane credit. `CheckerJudges` reads declaration files, calls
/// judge libraries in process, or runs a judge's tool under the limit it holds.
#[derive(Clone, Copy, Debug)]
pub struct CheckerJudges<'a> {
    starts: &'a Starts,
    limit: Limit,
}

impl<'a> CheckerJudges<'a> {
    pub fn new(starts: &'a Starts, limit: Limit) -> Self {
        Self { starts, limit }
    }

    /// `evidence_files` returns the names `judge-kani evidence-files --profile=<module>` prints:
    /// the evidence files a completed Kani receipt of that profile binds beside the lane's fixed
    /// files.
    ///
    /// # Errors
    ///
    /// `evidence_files` returns the `Crash` faults of [`CheckerJudges::lines`].
    pub fn evidence_files(&self, module: &Text) -> Result<Vec<Value>, Fault> {
        self.lines("judge-kani", "evidence-files", module)
    }

    /// `names` starts `judge-tlc profile-cases --profile=<module>` under [`TLC`] and reads its
    /// output as UTF-8 and as strict JSON: one array of strings, the names of the profile's cases.
    ///
    /// # Errors
    ///
    /// `names` returns a `Crash` fault: `profile <repr> is not declared` with no start for a
    /// `module` that holds a surrogate no path encodes, the crash of [`Starts::json`], and
    /// `judge-tlc profile-cases printed no array of strings` for any other output.
    fn names(&self, module: &Text) -> Result<Vec<Value>, Fault> {
        let Some(profile) = module.to_os() else {
            let sentence = text!("profile ", module.repr(), " is not declared");
            return Err(Crash::new(sentence).into());
        };
        let words = [
            OsString::from("profile-cases"),
            option("--profile", &profile),
        ];
        match self.starts.json("judge-tlc", &words, TLC, &[])? {
            Ok(Value::Array(names))
                if names.iter().all(|name| matches!(name, Value::String(_))) =>
            {
                Ok(names)
            }
            _ => {
                Err(Crash::new("judge-tlc profile-cases printed no array of strings".into()).into())
            }
        }
    }

    /// `lines` starts `<tool> <command> --profile=<module>` and reads its output as UTF-8 lines
    /// that each end in a line feed. An empty output gives no name.
    ///
    /// # Errors
    ///
    /// `lines` returns a `Crash` fault: `profile <repr> is not declared` with no start for a
    /// `module` that holds a surrogate no path encodes, the crash of [`Starts::output`], and
    /// `<tool> <command> printed no lines of names: <reason>` for an output that is no UTF-8,
    /// whose last line has no line feed, or that holds an empty line or one line twice.
    fn lines(&self, tool: &str, command: &str, module: &Text) -> Result<Vec<Value>, Fault> {
        let Some(profile) = module.to_os() else {
            let sentence = text!("profile ", module.repr(), " is not declared");
            return Err(Crash::new(sentence).into());
        };
        let words = [OsString::from(command), option("--profile", &profile)];
        let printed = self.starts.output(tool, &words, self.limit, &[])?;
        let refused = |reason: &str| {
            let sentence = text!(
                *tool,
                " ",
                *command,
                " printed no lines of names: ",
                *reason
            );
            Fault::from(Crash::new(sentence))
        };
        let text = str::from_utf8(&printed).map_err(|error| refused(&error.to_string()))?;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let Some(body) = text.strip_suffix('\n') else {
            return Err(refused("its last line has no line feed"));
        };
        let mut names: Vec<&str> = Vec::new();
        for line in body.split('\n') {
            if line.is_empty() {
                return Err(refused("it holds an empty line"));
            }
            if names.contains(&line) {
                let shown = Text::from(line).repr();
                return Err(refused(&format!("it holds the line {shown} twice")));
            }
            names.push(line);
        }
        Ok(names
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect())
    }
}

impl CheckerAnswers for CheckerJudges<'_> {
    /// # Errors
    ///
    /// `declaration` returns a `KeyError` fault for a `job` outside [`CHECKERS`] and the crash
    /// of [`checker_declaration`] as a `Crash` fault.
    fn declaration(&mut self, job: &str) -> Result<Value, Fault> {
        let checker = Checker::of(job).ok_or_else(|| unknown(job))?;
        Ok(checker_declaration(self.starts, self.limit, checker)?)
    }

    /// For `genmc` the answer comes from calling [`genmc::profile::profile_cases`] in-process
    /// with `expected` and `module`. For `kani` the answer is the lines `judge-kani cases
    /// --profile=<module>` prints, and for `tlc` the array `judge-tlc profile-cases
    /// --profile=<module>` prints; both tools read their own declaration.
    ///
    /// # Errors
    ///
    /// `profile_cases` returns a `KeyError` fault for any other `job`, the fault [`judge_fault`]
    /// gives an error of the GenMC library, and the `Crash` faults of [`CheckerJudges::lines`]
    /// and [`CheckerJudges::names`].
    fn profile_cases(
        &mut self,
        job: &str,
        expected: &Value,
        module: &Text,
    ) -> Result<Vec<Value>, Fault> {
        match job {
            "genmc" => {
                let profile = Value::String(module.clone());
                genmc::profile::profile_cases(expected, &profile).map_err(judge_fault)
            }
            "kani" => self.lines("judge-kani", "cases", module),
            "tlc" => self.names(module),
            _ => Err(unknown(job)),
        }
    }
}
