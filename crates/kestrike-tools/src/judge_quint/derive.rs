//! [`derive`] judges one evidence directory, a single run or a join of two shards, and returns the
//! report and the receipt in memory; [`pins`] gives the `cases` entries of a run that `derive`
//! credits independently of the registry's `cases` map.
//!
//! A first turn judges the evidence and keeps its refusal; a second turn, which runs whatever the
//! first gave, takes the digests of the bound files, the provenance lines and the runner's
//! constants, and a second-turn refusal replaces the first turn's. The receipt takes each digest
//! from the rule's single read of the file, so the digest covers the bytes judged.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::architecture::{AARCH64, label};
use super::cases::Reads;
use super::installation::{REGISTRY, architecture};
use super::models::{Listing, judge_files, model_digests, model_files, rebuilt};
use super::readers::{read_below, read_json};
use super::registry::{Pinned, counted, entry};
use super::result::RunnerView;
use super::run::{CI_RUN, HOST_RUN, Run, RunKind, shard_run};
use super::shards::{judge, judge_shards, shard_manifest, shard_pins};
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::json::{self, Object, Value};
use crate::ownership::{is_dir, is_file};
use crate::paths::pure_bytes;
use crate::python::hexdigest;
use crate::quint_check::Case;
use crate::text::Text;
use crate::verify_receipts::pin_lines;

/// The evidence files a receipt binds by name, where each is a regular file below the evidence
/// directory.
const EVIDENCE_FILES: [&str; 7] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "quint.argv",
    "quint.exit",
    "quint.txt",
    "results.json",
];

/// The repository files a receipt binds ahead of the listing of the bound files.
const RECORDS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const ASSUMPTIONS: [&str; 12] = [
    "a finite instance at the constants each case states, with session sequences and epochs relabelled by rank; no refinement mapping to the implementation",
    "progress holds under weak fairness of stabilization and of each client's retry and bootstrap deliveries, after which no frame is lost, duplicated or delayed past a retry (session family)",
    "detect and route use each case's finite BOUND; detector progress runs under fixedStep, which schedules only observed windows, both probes and nomination, with ready evidence, weak fairness of each of those actions, and caller-validated placement",
    "AQ-15 withholds the credit of detector progress until the owner clears the gate for the detector-only case",
    "preserve cases assume END-self and END-foreign unless a case sets END = false, and NEW-EXCLUSION, DURABLE and EXPIRY-CLOCK; the model establishes none of these provider, storage and clock premises",
    "preserve rollback cases assume RESTORE: detection of the restore, no continued writes through the old store instance, a tenure floor at the highest issued tenure, the latest record and complete coverage",
    "preserve cases adopt the predecessor's volume at recovery and fence it with a Preempt-and-Abort naming every lineage registrant; both rest on the U4 revision of the tenure model's flip and issuance rule (NoPreemptOfForeignKey), and the fence reads the lineage registrant set from tenure arithmetic, a premise the model does not establish",
    "suffix cases assume END for the successor's fence, DURABLE for a completed block write and NEW-EXCLUSION; the model's blocks hold one record each, its atomic publish captures in one step, its pass splits the snapshot from the publication, and landings are unordered, so block packing and sequence continuity are checked by the Rust tests alone, and so is a hole whose two reads differ or whose block fails its content alone; the cases of quint/attempt.qnt assume CHECKSUM, that two fills' bytes have two checksums, and its searches of a joined write assume PLACE, that the unit of a run's member stays taken through the run's terminal",
    "join searches check composed projections: each search ranges from a declared prefix root up to the case's BOUND over two or three accepted models imported as instances. Before mutation a joint step takes one action of one model or one of each of two, leaving every other model unchanged, except for coverageReplacement's own steps and passPublication's two ghost-only steps; a passing join search is a finite check of that projection under its stated reductions and no inductive or refinement proof, and a join replay shows agreement with the code on its committed traces only",
    "saturation cases check each part's invariant from every typed state of that part within LSNs 0 to 5, a region of two blocks, three slots, a chain cap of two and a queue of one block, with the other part at its initial value; the takeover assumes END, and no refinement maps the counts to the appender, the possibly-named set or the store record",
    "keyops cases model one key of one live storage with one-unit objects, one write per fill and no reader pinned across a certification; joins, fingerprint collisions, sequences, the retired allowance, budgets and gate contention are checked by the Rust tests alone, and the replay shows agreement with Storage and the history oracle on the eight committed traces only",
    "binder cases model two binders, one NVMe controller and one ENI, with a kill as a SIGKILL between two steps while the kernel stays up; power loss, a third owner and the kernel's handling of each write are outside the model, and the replay shows agreement with two binder processes over the bind fixture's fake kernel on the two committed traces only",
];

#[derive(Clone, Copy, Debug)]
pub struct Runner<'a> {
    cases: Result<&'a [Case], &'a Refusal>,
    constants: Result<&'a Value, &'a Refusal>,
}

impl<'a> Runner<'a> {
    pub fn new(cases: &'a [Case], constants: &'a Value) -> Self {
        Self {
            cases: Ok(cases),
            constants: Ok(constants),
        }
    }

    /// `unloaded` is the runner whose load ended in `refusal`: both turns end in it where the
    /// script's runner raised, the first where it reads the runner's cases and the second before
    /// it takes the constants, which stay null.
    pub fn unloaded(refusal: &'a Refusal) -> Self {
        Self {
            cases: Err(refusal),
            constants: Err(refusal),
        }
    }

    /// `unlisted` is the runner that loaded with `constants` and whose listing of cases ended in
    /// `refusal`: the first turn ends in it where it reads the runner's cases, and the second turn
    /// takes the constants.
    pub fn unlisted(refusal: &'a Refusal, constants: &'a Value) -> Self {
        Self {
            cases: Err(refusal),
            constants: Ok(constants),
        }
    }

    pub fn cases(&self) -> &'a [Case] {
        self.cases.unwrap_or_default()
    }
}

/// A credited turn has code `0`, reason `None` and completion `completed`.
struct Ending {
    code: u8,
    reason: Option<String>,
    completion: &'static str,
}

impl Ending {
    fn credited() -> Self {
        Self {
            code: 0,
            reason: None,
            completion: "completed",
        }
    }

    fn refused(refusal: &Refusal) -> Self {
        Self {
            code: refusal.code().exit(),
            reason: Some(refusal.reason().to_owned()),
            completion: refusal.completion(),
        }
    }

    fn failed(reason: String) -> Self {
        Self {
            code: Code::ToolFailure.exit(),
            reason: Some(reason),
            completion: "tool failure",
        }
    }
}

/// `first` keeps a refusal's exit code, reason and completion; for every other error it uses the
/// [`Code::ToolFailure`] exit code and the completion `tool failure`.
fn first(error: Error) -> Ending {
    match error {
        Error::Refusal(refusal) => Ending::refused(&refusal),
        Error::Os(error) => Ending::failed(format!("unreadable input: {error}")),
        other => Ending::failed(format!("malformed evidence: {}", represented(&other))),
    }
}

/// `represented` uses `error.to_string()` for `Error::Refusal` and `Error::Os` and Python exception
/// syntax for the remaining variants: `Error::Key` supplies the key's `repr` directly, and `Value`,
/// `Type`, `Runtime`, `Loop` and `Index` use [`Text::repr`] for the exception argument.
fn represented(error: &Error) -> String {
    let (class, text) = match error {
        Error::Key(key) => return format!("KeyError({key})"),
        Error::Value(text) => ("ValueError", text),
        Error::Type(text) => ("TypeError", text),
        Error::Runtime(text) | Error::Loop(text) => ("RuntimeError", text),
        Error::Index(text) => ("IndexError", text),
        Error::Refusal(_) | Error::Os(_) => return error.to_string(),
    };
    format!("{class}({})", Text::from(text.as_str()).repr())
}

fn variable(environ: &Environ, name: &str) -> Option<Text> {
    environ::get(environ, name).map(|value| Text::from_os(value))
}

/// `Bound` computes the listing of the bound files at most once per [`derive`] call. `registry` is
/// the base directory of [`REGISTRY`].
struct Bound<'a> {
    top: &'a Path,
    registry: &'a Path,
    environ: &'a Environ,
    listed: Option<Result<Listing, Error>>,
}

impl Bound<'_> {
    fn listing(&mut self) -> Result<&Listing, Error> {
        let (top, environ) = (self.top, self.environ);
        let listed = self.listed.get_or_insert_with(|| {
            model_files(top, environ).map(|files| model_digests(top, &files))
        });
        listed.as_ref().map_err(rebuilt)
    }

    fn digests(&mut self) -> Result<Object, Error> {
        self.listing()?.digests()
    }
}

/// What the first turn leaves for the second: its ending, the judged outcomes, a join's manifest
/// of the shards that passed, the run a join read, the registry with its digest and the
/// [`architecture`] of a single run's trees once the run is judged.
struct Judged {
    ending: Ending,
    cases: Object,
    manifest: Option<Object>,
    run: Option<Run>,
    registry: Option<(Object, String)>,
    built_for: Option<&'static str>,
}

#[allow(clippy::too_many_arguments)]
fn first_turn(
    view: &impl RunnerView,
    evidence: &Path,
    revision: Option<&Text>,
    pinned: Pinned,
    given: Option<&Run>,
    runner: Runner<'_>,
    bound: &mut Bound<'_>,
    directory: &Path,
    reads: &mut Reads,
) -> Judged {
    let mut judged = Judged {
        ending: Ending::credited(),
        cases: Object::new(),
        manifest: None,
        run: None,
        registry: None,
        built_for: None,
    };
    let result = (|| -> Result<Object, Error> {
        let (registry, digest) = read_json(bound.registry, Path::new(REGISTRY))?;
        let registry = &judged.registry.insert((registry, digest));
        let shards = evidence.join("shards");
        if is_dir(&shards).map_err(|error| Error::Os(error.into_error()))? {
            let manifest = judged.manifest.insert(Object::new());
            let run = match given {
                Some(run) => run.clone(),
                None => shard_run(
                    variable(bound.environ, CI_RUN[0]).as_ref(),
                    variable(bound.environ, CI_RUN[1]).as_ref(),
                    variable(bound.environ, HOST_RUN).as_ref(),
                )?,
            };
            let run = judged.run.insert(run);
            let models = bound.digests();
            judge_shards(
                view,
                (&registry.0, &registry.1),
                evidence,
                revision,
                runner.cases,
                pinned,
                run,
                &models,
                directory,
                reads,
                manifest,
            )
        } else {
            let below = Path::new("identity.json");
            let (record, read) = read_json(evidence, below)?;
            reads.record(below, &read);
            let models = bound.digests();
            let cases = runner
                .cases
                .map_err(|refusal| Error::Refusal(refusal.clone()))?;
            let judged_cases = judge(
                view,
                (&registry.0, &registry.1),
                evidence,
                &record,
                revision,
                cases,
                pinned,
                &models,
                directory,
                reads,
            )?;
            judged.built_for = Some(architecture(&registry.0, &record)?);
            Ok(judged_cases)
        }
    })();
    match result {
        Ok(cases) => judged.cases = cases,
        Err(error) => judged.ending = first(error),
    }
    judged
}

/// `Inputs` keeps what the receipt binds when `second_turn` returns an error.
struct Inputs {
    inputs: Object,
    provenance: Vec<Value>,
    constants: Value,
}

fn regular(path: &Path) -> Result<bool, Error> {
    is_file(path).map_err(|error| Error::Os(error.into_error()))
}

fn regular_below(directory: &Path, below: &Path) -> Result<bool, Error> {
    let pure = pure_bytes(directory.as_os_str().as_bytes());
    regular(&Path::new(OsStr::from_bytes(&pure)).join(below))
}

fn texts(lines: impl IntoIterator<Item = Text>) -> Vec<Value> {
    lines.into_iter().map(Value::String).collect()
}

/// `labelled` holds the first two of `pins`, the JDK's line and that of Node.js, to `built_for`: a line
/// names aarch64 where the trees are that one's, and a line with no name is one of x86-64. The name
/// is a sentence of the run's writer, and the trees' digests are what the judge has compared.
///
/// # Errors
///
/// A tool failure, where one of the two lines names another architecture than `built_for` or a tree
/// of aarch64 has no line that names it.
fn labelled(pins: &[Text], built_for: &str) -> Result<(), Error> {
    for (at, tool) in ["JDK", "Node.js"].into_iter().enumerate() {
        let line = pins.get(at).map(Text::to_string).unwrap_or_default();
        let (version, _) = line.split_once(" at ").unwrap_or((&line, ""));
        if version.ends_with(&label(AARCH64)) != (built_for == AARCH64) {
            return Err(tool_failure(format!(
                "pins.txt and the {tool} install tree name two architectures: the tree is the one declared for {built_for}"
            )));
        }
    }
    Ok(())
}

/// `second_turn` fills `taken` in the order the receipt binds: the evidence files, then, once the
/// listing of the bound files stands, the three records, the registry, each listed file and each
/// source of the judge the listing lacks, then the provenance lines and the runner's constants. The evidence files enter `taken` together, so
/// an error in the evidence-file loop leaves `taken.inputs` unchanged.
fn second_turn(
    evidence: &Path,
    judged: &Judged,
    runner: Runner<'_>,
    bound: &mut Bound<'_>,
    reads: &Reads,
    taken: &mut Inputs,
) -> Result<(), Error> {
    let mut named = Object::new();
    let mut pins = None;
    for name in EVIDENCE_FILES {
        let below = Path::new(name);
        let saved = reads.digest(below).filter(|_| name != "pins.txt");
        let digest = match saved {
            Some(digest) => digest.to_owned(),
            None if !regular_below(evidence, below)? => continue,
            None if name == "pins.txt" => {
                let read = read_below(evidence, below)?;
                let digest = read.digest().to_owned();
                pins = Some(read);
                digest
            }
            None => read_below(evidence, below)?.digest().to_owned(),
        };
        named.insert(name, Value::String(Text::from(digest)));
    }
    taken.inputs = named;
    let (top, registry) = (bound.top, bound.registry);
    let listing = bound.listing()?;
    for record in RECORDS {
        let below = Path::new(record);
        if regular_below(top, below)? {
            let digest = read_below(top, below)?.digest().to_owned();
            taken
                .inputs
                .insert(record, Value::String(Text::from(digest)));
        }
    }
    let digest = match &judged.registry {
        Some((_, digest)) => Some(digest.clone()),
        None if regular_below(registry, Path::new(REGISTRY))? => Some(
            read_below(registry, Path::new(REGISTRY))?
                .digest()
                .to_owned(),
        ),
        None => None,
    };
    if let Some(digest) = digest {
        taken
            .inputs
            .insert(REGISTRY, Value::String(Text::from(digest)));
    }
    for (name, read) in listing.entries() {
        let path = name
            .to_os()
            .map(PathBuf::from)
            .ok_or_else(|| Error::Value(format!("{} names no file", name.repr())))?;
        match read {
            Ok(digest) => {
                taken
                    .inputs
                    .insert(name.clone(), Value::String(Text::from(digest)));
            }
            Err(error) if regular_below(top, &path)? => return Err(rebuilt(error)),
            Err(_) => {}
        }
    }
    for path in judge_files() {
        let name = Text::from_os(path.as_os_str());
        if !listing.holds(&name) && regular_below(top, &path)? {
            let digest = read_below(top, &path)?.digest().to_owned();
            taken.inputs.insert(name, Value::String(Text::from(digest)));
        }
    }
    match (&judged.manifest, &judged.registry) {
        (Some(manifest), Some((registry, _))) => {
            let lines = shard_pins(registry, manifest)?;
            let mut text = lines.join("\n");
            text.push('\n');
            taken.provenance = texts(lines.into_iter().map(Text::from));
            taken
                .inputs
                .insert("pins.txt", Value::String(hexdigest(text.as_bytes()).into()));
            let written = shard_manifest(manifest);
            taken.inputs.insert(
                "quint-shards.json",
                Value::String(hexdigest(written.as_bytes()).into()),
            );
        }
        _ => {
            if let Some(read) = pins {
                let text = std::str::from_utf8(read.bytes())
                    .map_err(|error| Error::Value(format!("pins.txt: {error}")))?;
                let bounded = |bound| Error::Value(format!("pins.txt: it holds {bound}"));
                let lines = pin_lines(text, true, bounded)?;
                if let Some(built_for) = judged.built_for {
                    labelled(&lines, built_for)?;
                }
                taken.provenance = texts(lines);
            }
        }
    }
    taken.constants = runner
        .constants
        .map_err(|refusal| Error::Refusal(refusal.clone()))?
        .clone();
    Ok(())
}

fn code_of(code: u8) -> Code {
    match code {
        1 => Code::Mismatch,
        3 => Code::Incomplete,
        _ => Code::ToolFailure,
    }
}

fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        3 => "incomplete",
        _ => "tool failure",
    }
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, |text| Value::String(Text::from(text)))
}

fn object_of(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// `derive` judges the evidence directory `evidence` of the checkout at `top` and returns the report
/// and the receipt. `derive` reads [`REGISTRY`] under `registry`. `run` is a run the caller made for a join, or `None` for the run that
/// [`shard_run`] reads from `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `QUINT_HOST_RUN` of
/// `environ`; the receipt's `ci` takes `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `GITHUB_JOB` from
/// `environ`, or three nulls beside `host` where the run is a host run. `environ` is also the
/// environment of the listing's Git start, and `directory` the working directory a relative path of
/// the evidence resolves against.
///
/// The first turn's refusal gives the report's code, reason and completion; `Error::Os` there
/// gives the tool failure `unreadable input: <words>`, and every other first-turn error the tool
/// failure `malformed evidence: <words>`. A second-turn refusal overrides the first-turn ending,
/// and a second-turn `Error::Os` or `Error::Value` gives the tool failure `unreadable receipt
/// input: <words>`.
///
/// # Errors
///
/// `derive` returns each error of `second_turn` other than `Error::Refusal`, `Error::Os` and
/// `Error::Value` unchanged.
#[allow(clippy::too_many_arguments)]
pub fn derive(
    view: &impl RunnerView,
    top: &Path,
    registry: &Path,
    evidence: &Path,
    revision: Option<&Text>,
    pinned: Pinned,
    run: Option<&Run>,
    runner: Runner<'_>,
    environ: &Environ,
    directory: &Path,
) -> Result<(Value, Value), Error> {
    let mut bound = Bound {
        top,
        registry,
        environ,
        listed: None,
    };
    let mut reads = Reads::new();
    let judged = first_turn(
        view, evidence, revision, pinned, run, runner, &mut bound, directory, &mut reads,
    );
    let mut taken = Inputs {
        inputs: Object::new(),
        provenance: Vec::new(),
        constants: Value::Null,
    };
    let turned = second_turn(evidence, &judged, runner, &mut bound, &reads, &mut taken);
    let ending = match turned {
        Ok(()) => judged.ending,
        Err(Error::Refusal(refusal)) => Ending::refused(&refusal),
        Err(error @ (Error::Os(_) | Error::Value(_))) => {
            Ending::failed(format!("unreadable receipt input: {error}"))
        }
        Err(other) => return Err(other),
    };
    let credited = ending.code == 0;
    let reason = optional(ending.reason.as_deref());
    let cases = Value::Object(judged.cases.clone());
    let mut report = Object::new();
    report.insert("code", Value::Integer(u64::from(ending.code).into()));
    report.insert("verdict", Value::String(verdict(ending.code).into()));
    report.insert("credited", Value::Bool(credited));
    report.insert("reason", reason.clone());
    report.insert("cases", cases.clone());
    if let Some(manifest) = &judged.manifest {
        report.insert("shards", Value::Object(manifest.clone()));
    }
    let executed: Vec<Value> = judged
        .cases
        .iter()
        .filter(|(_, bounds)| match bounds {
            Value::Object(bounds) => bounds.get("blocked").is_none(),
            _ => true,
        })
        .map(|(name, _)| name.clone())
        .collect::<std::collections::BTreeSet<Text>>()
        .into_iter()
        .map(Value::String)
        .collect();
    let registry = judged.registry.as_ref().map(|(registry, _)| registry);
    let member = |key: &str| registry.and_then(|registry| registry.get(key)).cloned();
    let host = match judged.run.as_ref().or(run).map(Run::kind) {
        Some(RunKind::Host(host)) => Some(host.name().to_owned()),
        _ => None,
    };
    let ci_value = |name: &str| match host {
        Some(_) => Value::Null,
        None => variable(environ, name).map_or(Value::Null, Value::String),
    };
    let mut receipt = Object::new();
    receipt.insert("job", Value::String("quint".into()));
    receipt.insert("module", Value::Null);
    receipt.insert("lane", Value::String("quint".into()));
    receipt.insert(
        "revision",
        revision.map_or(Value::Null, |revision| Value::String(revision.clone())),
    );
    receipt.insert("inputs", Value::Object(taken.inputs));
    receipt.insert(
        "tool",
        object_of(vec![
            ("name", Value::String("quint".into())),
            ("provenance", Value::Array(taken.provenance)),
        ]),
    );
    receipt.insert(
        "assumptions",
        Value::Array(
            ASSUMPTIONS
                .iter()
                .map(|sentence| Value::String(Text::from(*sentence)))
                .collect(),
        ),
    );
    receipt.insert(
        "bounds",
        object_of(vec![
            ("workers", member("workers").unwrap_or(Value::Null)),
            ("constants", taken.constants),
            ("cases", cases),
        ]),
    );
    receipt.insert("completion", Value::String(ending.completion.into()));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", reason.clone());
    receipt.insert(
        "selection",
        object_of(vec![
            ("credited", Value::Bool(credited)),
            ("reason", reason),
        ]),
    );
    let count = if credited { executed.len() } else { 0 };
    receipt.insert("executions", Value::Integer(count.into()));
    receipt.insert(
        "executed",
        Value::Array(if credited { executed } else { Vec::new() }),
    );
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "blocked",
        member("blocked").unwrap_or_else(|| Value::Object(Object::new())),
    );
    receipt.insert(
        "replay",
        Value::String("bash scripts/rust-lane.sh quint".into()),
    );
    receipt.insert(
        "ci",
        object_of(vec![
            (CI_RUN[0], ci_value(CI_RUN[0])),
            (CI_RUN[1], ci_value(CI_RUN[1])),
            ("GITHUB_JOB", ci_value("GITHUB_JOB")),
        ]),
    );
    if let Some(host) = host {
        receipt.insert(
            "host",
            object_of(vec![(HOST_RUN, Value::String(host.into()))]),
        );
    }
    Ok((Value::Object(report), Value::Object(receipt)))
}

/// `pins` gives the `cases` entries of the run in `evidence`, one line each in name order joined
/// by a comma and a line feed: four spaces, the name as JSON, `: ` and the entry as JSON, the
/// entry's `distinct` taken from the case's bounds for a passing TLC case.
///
/// # Errors
///
/// `pins` calls [`derive`] with the registry's `cases` map unchecked and returns its errors. A
/// report code other than 0 gives [`Error::Refusal`] with that code and reason, and a case the
/// runner lacks or a passing TLC case's bounds without `distinct` give [`Error::Key`].
#[allow(clippy::too_many_arguments)]
pub fn pins(
    view: &impl RunnerView,
    top: &Path,
    registry: &Path,
    evidence: &Path,
    revision: Option<&Text>,
    runner: Runner<'_>,
    environ: &Environ,
    directory: &Path,
) -> Result<String, Error> {
    let (report, _) = derive(
        view,
        top,
        registry,
        evidence,
        revision,
        Pinned::Unchecked,
        None,
        runner,
        environ,
        directory,
    )?;
    let Value::Object(report) = report else {
        unreachable!("derive returns an object");
    };
    let code = match report.get("code") {
        Some(Value::Integer(code)) => code.to_string(),
        other => unreachable!("derive writes an integer code, not {other:?}"),
    };
    if code != "0" {
        let reason = match report.get("reason") {
            Some(Value::String(reason)) => reason.to_string(),
            _ => String::new(),
        };
        let code = code.parse().unwrap_or(2);
        return Err(Error::Refusal(Refusal::new(code_of(code), reason)));
    }
    let Some(Value::Object(cases)) = report.get("cases") else {
        unreachable!("derive writes its cases as an object");
    };
    let mut named: Vec<&(Text, Value)> = cases.iter().collect();
    named.sort_by(|left, right| left.0.cmp(&right.0));
    let mut lines = Vec::new();
    for (name, bounds) in named {
        let case = runner
            .cases()
            .iter()
            .find(|case| name.to_str() == Some(case.fields().name.as_str()))
            .ok_or_else(|| Error::Key(name.repr()))?;
        let distinct = if counted(case) {
            match bounds {
                Value::Object(bounds) => Some(
                    bounds
                        .get("distinct")
                        .ok_or_else(|| Error::Key(Text::from("distinct").repr()))?,
                ),
                _ => return Err(Error::Type("the bounds are no object".to_owned())),
            }
        } else {
            None
        };
        lines.push(format!(
            "    {}: {}",
            json::line(&Value::String(name.clone())),
            json::line(&Value::Object(entry(case, distinct)))
        ));
    }
    Ok(lines.join(",\n"))
}
