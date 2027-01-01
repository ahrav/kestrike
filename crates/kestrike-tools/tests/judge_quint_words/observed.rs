//! [`observed`] starts one word of `judge-quint` on a scenario's evidence, and [`Observed`] holds
//! what the start gave beside the scratch directory's entries before and after it.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judge_quint::bound_files;
use kestrike_tools::python::hexdigest;

use super::evidence::{self, REGISTRY, runner, top};
use super::scenarios::Scenario;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

pub(super) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const WITHIN: Duration = Duration::from_secs(900);
const RUN_VARIABLES: [&str; 4] = [
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
    "QUINT_HOST_RUN",
];

pub(super) fn made() -> Scratch {
    Scratch::within(scratch_root(), "judge-quint-words")
}

pub(super) struct Ended {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

/// Of [`RUN_VARIABLES`], the child's environment holds those of `variables` alone. An instrumented
/// child writes its coverage profile to `/dev/null`, so the profile is no entry of a snapshot.
pub(super) fn started(directory: &Path, args: &[&str], variables: &[(&str, &str)]) -> Ended {
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .arg("judge-quint")
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null());
    for name in RUN_VARIABLES {
        command.env_remove(name);
    }
    command.envs(variables.iter().copied());
    command.env("LLVM_PROFILE_FILE", "/dev/null");
    let output = bounded(command, WITHIN);
    Ended {
        code: output.status.code(),
        out: String::from_utf8(output.stdout).expect("standard output is UTF-8"),
        err: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
    }
}

/// `snapshot` maps each entry below `root` to its kind, with a regular file's SHA-256 or a link's
/// target. It opens regular files alone.
pub(super) fn snapshot(root: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("the directory lists").path();
            let kind = fs::symlink_metadata(&path)
                .expect("the entry reads")
                .file_type();
            let below = path.strip_prefix(root).expect("an entry below the root");
            let held = if kind.is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                format!("link {}", target.display())
            } else if kind.is_dir() {
                pending.push(path.clone());
                "directory".to_owned()
            } else if kind.is_file() {
                format!(
                    "file {}",
                    hexdigest(&fs::read(&path).expect("the file reads"))
                )
            } else {
                "other".to_owned()
            };
            found.insert(below.display().to_string(), held);
        }
    }
    found
}

pub(super) fn parsed(text: &str, of: &str) -> Object {
    match json::parse_unique(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{of} is no JSON object: {other:?}"),
    }
}

/// One start of a word on a scenario's evidence, with the scratch directory's entries around it.
pub(super) struct Observed<'a> {
    scratch: &'a Path,
    pub ended: Ended,
    pub before: BTreeMap<String, String>,
    pub after: BTreeMap<String, String>,
    /// The evidence holds a `shards` directory.
    pub joined: bool,
}

/// The commit the tool reads where no revision is given: the ref `HEAD` of the checkout's top,
/// under none of the environment's Git variables.
pub(super) fn head_commit() -> &'static str {
    static HEAD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let mut git = Command::new("git");
        git.arg("-C")
            .arg(top())
            .args(["show-ref", "--verify", "--hash", "HEAD"])
            .env_clear();
        for name in ["PATH", "HOME"] {
            if let Some(value) = std::env::var_os(name) {
                git.env(name, value);
            }
        }
        let output = bounded(git, Duration::from_secs(60));
        assert!(output.status.success(), "git show-ref --verify --hash HEAD");
        String::from_utf8(output.stdout)
            .expect("UTF-8")
            .trim_end()
            .to_owned()
    })
}

pub(super) fn laid(scenario: &Scenario) -> Scratch {
    let scratch = made();
    (scenario.lay)(&scratch.0);
    scratch
}

pub(super) fn observed<'a>(scratch: &'a Scratch, scenario: &Scenario, word: &str) -> Observed<'a> {
    let scratch = scratch.0.as_path();
    let absolute = scratch.join("evidence");
    let evidence = if scenario.relative {
        "evidence"
    } else {
        absolute.to_str().expect("UTF-8")
    };
    let directory = if scenario.relative { scratch } else { top() };
    let mut args = vec![word.to_owned()];
    if word == "derive" {
        args.push(format!("--evidence={evidence}"));
        args.push(format!(
            "--revision={}",
            scenario.revision.unwrap_or_default()
        ));
    } else {
        args.extend(["--evidence".to_owned(), evidence.to_owned()]);
        if let Some(revision) = scenario.revision {
            args.extend(["--revision".to_owned(), revision.to_owned()]);
        }
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = snapshot(scratch);
    let ended = started(directory, &args, &scenario.environment);
    let after = snapshot(scratch);
    let joined = before
        .get("evidence/shards")
        .is_some_and(|kind| kind == "directory");
    Observed {
        scratch,
        ended,
        before,
        after,
        joined,
    }
}

impl Observed<'_> {
    /// `filled` returns `text` with the scratch directory and the checkout's commit for their tokens.
    pub(super) fn filled(&self, text: &str) -> String {
        let scratch = self.scratch.to_str().expect("a UTF-8 path");
        text.replace("<scratch>", scratch)
            .replace("<head>", head_commit())
    }

    /// The paths below the scratch directory whose entry the start made, changed or removed.
    pub(super) fn changed(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self
            .after
            .iter()
            .filter(|(path, held)| self.before.get(*path) != Some(held))
            .map(|(path, _)| path.as_str())
            .collect();
        let removed = |path: &&String| !self.after.contains_key(*path);
        paths.extend(self.before.keys().filter(removed).map(String::as_str));
        paths.sort_unstable();
        paths
    }

    pub(super) fn read(&self, name: &str) -> String {
        let path = self.scratch.join("evidence").join(name);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }
}

/// The evidence files a receipt binds by name.
const EVIDENCE_FILES: [&str; 7] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "quint.argv",
    "quint.exit",
    "quint.txt",
    "results.json",
];
const RECORDS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];
/// The session model's constants as the runner states them.
const CONSTANTS: &str = "{\"BOOTS\": \"2\", \"CAP_TO_CLIENT\": \"1\", \"CAP_TO_OWNER\": \"2\", \
    \"CLIENTS\": \"Set(\\\"c1\\\", \\\"c2\\\")\", \"COPIES\": \"2\", \"FAULTS\": \"2\", \
    \"REKEYS\": \"1\", \"REPEATS\": \"2\"}";
/// The SHA-256 of the receipt's twelve assumptions as one line of JSON.
const ASSUMPTIONS: &str = "285da8604a2821252cf58761e3a4203eff5bdce31ce8d743b30bca431726301b";

pub(super) fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        3 => "incomplete",
        _ => "tool failure",
    }
}

pub(super) fn quoted(text: &str) -> String {
    json::line(&Value::String(text.into()))
}

/// The digests of the checkout's files that every receipt binds, by path.
fn bound() -> &'static BTreeMap<String, String> {
    static BOUND: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    BOUND.get_or_init(|| {
        let environ: Environ = std::env::vars_os().collect();
        let listed = bound_files(top(), &environ).expect("the checkout lists its bound files");
        let listed = listed
            .iter()
            .map(|path| path.to_str().expect("a UTF-8 path"));
        let digest = |path: &str| {
            let read = fs::read(top().join(path));
            let bytes = read.unwrap_or_else(|error| panic!("{path}: {error}"));
            (path.to_owned(), hexdigest(&bytes))
        };
        listed
            .chain(RECORDS)
            .chain([REGISTRY, kestrike_tools::judge_tlc::REGISTRY])
            .map(digest)
            .collect()
    })
}

/// What a receipt states beside the checkout's bound files.
pub(super) struct Stated<'a> {
    /// The refusal's reason, or `None` for a credited run.
    pub reason: Option<&'a str>,
    pub completion: &'a str,
    /// The JSON text of the judged cases.
    pub cases: String,
    pub executed: Vec<&'a str>,
    pub provenance: Vec<String>,
    pub revision: Option<&'a str>,
    /// The digests of the evidence files the receipt binds, by name.
    pub evidence: BTreeMap<String, String>,
}

impl Observed<'_> {
    /// The digest of each of [`EVIDENCE_FILES`] that stands in the evidence, as `entries` hold it.
    pub(super) fn evidence_files(
        &self,
        entries: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let digest = |name: &&str| {
            let held = entries.get(&format!("evidence/{name}"))?;
            Some(((*name).to_owned(), held.strip_prefix("file ")?.to_owned()))
        };
        EVIDENCE_FILES.iter().filter_map(digest).collect()
    }

    /// `receipt_holds` compares each member of `receipt` with what `stated` and the start's
    /// `environment` give.
    pub(super) fn receipt_holds(
        &self,
        of: &str,
        receipt: &Object,
        environment: &[(&str, &str)],
        stated: &Stated,
    ) {
        let variable = |name: &str| environment.iter().find(|(held, _)| *held == name);
        let minted = |(_, name): &&(&str, &str)| name.starts_with("host-");
        let github = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"];
        let alone = self.joined && github.iter().all(|name| variable(name).is_none());
        let host = variable("QUINT_HOST_RUN").filter(|held| alone && minted(held));
        let ci = |name: &str| match (host, variable(name)) {
            (None, Some((_, value))) => quoted(value),
            _ => "null".to_owned(),
        };
        let reason = stated.reason.map_or("null".to_owned(), quoted);
        let credited = stated.reason.is_none();
        let registry = &runner().registry;
        let registered = |key: &str| json::line_sorted(registry.get(key).expect("a member"));
        let executed: Vec<String> = stated.executed.iter().map(|name| quoted(name)).collect();
        let provenance: Vec<String> = stated.provenance.iter().map(|line| quoted(line)).collect();
        let mut expected = vec![
            ("blocked", registered("blocked")),
            (
                "bounds",
                format!(
                    "{{\"cases\": {}, \"constants\": {CONSTANTS}, \"workers\": {}}}",
                    stated.cases,
                    registered("workers")
                ),
            ),
            (
                "ci",
                format!(
                    "{{\"GITHUB_JOB\": {}, \"GITHUB_RUN_ATTEMPT\": {}, \"GITHUB_RUN_ID\": {}}}",
                    ci("GITHUB_JOB"),
                    ci("GITHUB_RUN_ATTEMPT"),
                    ci("GITHUB_RUN_ID")
                ),
            ),
            ("completion", quoted(stated.completion)),
            ("detail", reason.clone()),
            ("executed", format!("[{}]", executed.join(", "))),
            ("executions", executed.len().to_string()),
            ("failed", "[]".to_owned()),
            ("job", "\"quint\"".to_owned()),
            ("lane", "\"quint\"".to_owned()),
            ("module", "null".to_owned()),
            ("replay", "\"bash scripts/rust-lane.sh quint\"".to_owned()),
            (
                "revision",
                stated.revision.map_or("null".to_owned(), quoted),
            ),
            (
                "selection",
                format!("{{\"credited\": {credited}, \"reason\": {reason}}}"),
            ),
            (
                "tool",
                format!(
                    "{{\"name\": \"quint\", \"provenance\": [{}]}}",
                    provenance.join(", ")
                ),
            ),
            ("violation", "null".to_owned()),
        ];
        if let Some((_, name)) = host {
            expected.push(("host", format!("{{\"QUINT_HOST_RUN\": {}}}", quoted(name))));
        }
        for (key, expected) in &expected {
            let held = receipt.get(key).unwrap_or_else(|| panic!("{of}: no {key}"));
            assert_eq!(json::line_sorted(held), *expected, "{of}: {key}");
        }
        let assumptions = receipt.get("assumptions").expect("the assumptions");
        assert_eq!(
            hexdigest(json::line(assumptions).as_bytes()),
            ASSUMPTIONS,
            "{of}"
        );
        assert_eq!(
            receipt.len(),
            expected.len() + 2,
            "{of}: the receipt's members"
        );
        let Some(Value::Object(inputs)) = receipt.get("inputs") else {
            panic!("{of}: the receipt holds no inputs");
        };
        let held: BTreeMap<String, String> = inputs
            .iter()
            .map(|(path, digest)| (path.to_string(), evidence::text(digest)))
            .collect();
        let mut binds = bound().clone();
        binds.extend(stated.evidence.clone());
        assert_eq!(held, binds, "{of}: the receipt's inputs");
    }
}

/// What the shards that passed add to a join's judgment.
pub(super) struct Passed {
    /// The manifest as one line of JSON with sorted members.
    pub manifest: String,
    pub provenance: Vec<String>,
}

impl Passed {
    pub(super) fn none() -> Self {
        Self {
            manifest: "{}".into(),
            provenance: Vec::new(),
        }
    }

    /// The text of the join's `pins.txt`.
    pub(super) fn pins(&self) -> String {
        format!("{}\n", self.provenance.join("\n"))
    }

    /// The text of the join's `quint-shards.json`.
    pub(super) fn written(&self) -> String {
        let manifest = json::parse_unique(&self.manifest).expect("the manifest is JSON");
        format!(
            "{}\n",
            json::indented_by(&manifest, 2).expect("finite numbers")
        )
    }
}

/// `indented` returns the one-line form of `text`, a JSON object written with sorted members, an
/// indent of two spaces and a final line feed.
pub(super) fn indented(text: &str, of: &str) -> String {
    let value = Value::Object(parsed(text, of));
    let written = json::indented_by(&value, 2).expect("finite numbers");
    assert_eq!(text, format!("{written}\n"), "{of}: the file's form");
    json::line_sorted(&value)
}
