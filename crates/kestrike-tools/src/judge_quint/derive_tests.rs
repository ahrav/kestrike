//! The made checkout and evidence that the cases of this directory share, and the cases of [`derive`]
//! and [`pins`] over them. The cases of `tests/judge_quint_words/` hold each member of a report and
//! of a receipt on evidence of the checkout's own runner; the cases here hold which file, which run
//! and which refusal each member is taken from.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::derive::{Runner, derive, pins};
use super::models::with_judge;
use super::registry::Pinned;
use super::result::RunnerView;
use super::run::{Run, shard_run};
use crate::environ::Environ;
use crate::genmc::refusal::{Error, Refusal, tool_failure};
use crate::git::git_spawned;
use crate::json::{self, Integer, Object, Value};
use crate::judge_tlc::DeclaredJar;
use crate::paths::tests::Scratch;
use crate::process::{self, Interrupt};
use crate::python::hexdigest;
use crate::quint_check::{Case, CaseFields, Command};
use crate::text::Text;

const GIT_LIMIT: Duration = Duration::from_secs(30);

pub(super) const HOST: &str = "host-20261204T112307Z-9f2c61ab";
/// The values of `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `QUINT_HOST_RUN`.
pub(super) type Variables = [Option<&'static str>; 3];
pub(super) const GITHUB: Variables = [Some("42"), Some("3"), None];
pub(super) const HOSTED: Variables = [None, None, Some(HOST)];
const NAMES: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "QUINT_HOST_RUN"];

/// The Quint path of a shard's producer.
pub(super) const PRODUCER: &str = "/opt/quint/npm/node_modules/.bin/quint";
const MODEL: &str = "module made { val x = 1 }\n";
pub(super) const LOG: &str = "typechecked made\n";
/// The registry of the made checkout. Its two shards hold `made-b`, and `made-a` with `made-t`.
const EXPECTED: &str = r#"{"java": {"version": "21.0.1", "install": "aa"}, "node": {"version": "v24", "install": "bb"}, "apalache": {"version": "0.62.1", "install": "cc"}, "quint": {"version": "0.33.0", "install": "dd"}, "workers": 8, "tests": ["made-a", "made-b", "made-t"], "blocked": {}, "cases": {"made-a": {"outcome": "ok"}, "made-b": {"outcome": "ok"}, "made-t": {"outcome": "ok Safe", "distinct": 7}}}"#;
/// The registry of the made checkout of a host join: the three cases of [`EXPECTED`] and five more,
/// so each of a host run's eight shards holds one case. The last bytes of the names' SHA-256, as
/// `sha256sum` prints them, are `d8` for `made-h`, `29` for `made-f`, `da` for `made-b`, `6b` for
/// `made-e`, `54` for `made-c`, `0d` for `made-a`, `66` for `made-k` and `3f` for `made-t`, which
/// modulo eight are 0 to 7 in that order.
const HOST_EXPECTED: &str = r#"{"java": {"version": "21.0.1", "install": "aa"}, "node": {"version": "v24", "install": "bb"}, "apalache": {"version": "0.62.1", "install": "cc"}, "quint": {"version": "0.33.0", "install": "dd"}, "workers": 8, "tests": ["made-a", "made-b", "made-c", "made-e", "made-f", "made-h", "made-k", "made-t"], "blocked": {}, "cases": {"made-a": {"outcome": "ok"}, "made-b": {"outcome": "ok"}, "made-c": {"outcome": "ok"}, "made-e": {"outcome": "ok"}, "made-f": {"outcome": "ok"}, "made-h": {"outcome": "ok"}, "made-k": {"outcome": "ok"}, "made-t": {"outcome": "ok Safe", "distinct": 7}}}"#;
const TOOLS: &str = "java 21.0.1 tree sha256 aa; node v24 tree sha256 bb; apalache 0.62.1 tree sha256 \
                     cc; quint 0.33.0 tree sha256 dd";

pub(super) fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a UTF-8 text"),
        other => panic!("{other:?} is no text"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

pub(super) fn parsed(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{text} is no JSON object: {other:?}"),
    }
}

fn git(top: &Path, environ: &Environ, args: &[&OsStr]) {
    let child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A checkout under `top` whose repository tracks its files, with evidence under `evidence`.
/// `written` holds each file's bytes by its path below the scratch directory, `environ` the
/// environment of the listing's Git start and of the receipt, and `declared` the names of the
/// cases that the checkout's registry declares and its runner lists.
pub(super) struct Built {
    pub(super) scratch: Scratch,
    pub(super) written: BTreeMap<String, Vec<u8>>,
    pub(super) environ: Environ,
    declared: &'static [&'static str],
}

/// The names of the cases that shard `index` holds, or of each case for a single run.
pub(super) fn held(index: Option<usize>) -> &'static [&'static str] {
    match index {
        None => &["made-a", "made-b", "made-t"],
        Some(0) => &["made-b"],
        Some(_) => &["made-a", "made-t"],
    }
}

/// The name of the one case that shard `index` of a host run holds in the checkout of
/// [`host_joined`], or the name of each of its cases.
pub(super) fn host_held(index: Option<usize>) -> &'static [&'static str] {
    const EVERY: [&str; 8] = [
        "made-a", "made-b", "made-c", "made-e", "made-f", "made-h", "made-k", "made-t",
    ];
    const SHARDS: [[&str; 1]; 8] = [
        ["made-h"],
        ["made-f"],
        ["made-b"],
        ["made-e"],
        ["made-c"],
        ["made-a"],
        ["made-k"],
        ["made-t"],
    ];
    match index {
        None => &EVERY,
        Some(index) => &SHARDS[index],
    }
}

fn members(variables: Variables) -> String {
    let [id, attempt, host] =
        variables.map(|value| value.map_or("null".to_owned(), |value| format!("\"{value}\"")));
    format!(
        r#""ci": {{"GITHUB_RUN_ID": {id}, "GITHUB_RUN_ATTEMPT": {attempt}}}, "host": {{"QUINT_HOST_RUN": {host}}}"#
    )
}

impl Built {
    fn checkout() -> Self {
        Self::declaring(EXPECTED, held(None))
    }

    /// A checkout whose registry is `registry`, which declares the cases `declared`.
    fn declaring(registry: &str, declared: &'static [&'static str]) -> Self {
        let scratch = Scratch::new("judge-quint-derive");
        let environ = vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("GIT_CEILING_DIRECTORIES".into(), scratch.0.clone().into()),
        ];
        let mut built = Self {
            scratch,
            written: BTreeMap::new(),
            environ,
            declared,
        };
        for (path, text) in [
            ("Cargo.toml", "[workspace]\n"),
            ("crates/kestrike/Cargo.toml", "[package]\n"),
            ("crates/kestrike/src/lib.rs", "pub fn made() {}\n"),
            ("crates/spdk-sys/Cargo.toml", "[package]\n"),
            ("quint/check.py", "# the stand-in runner\n"),
            ("quint/made.qnt", MODEL),
            ("scripts/test-inventory.json", "{}\n"),
            ("scripts/test-registry.json", "{\"tests\": []}\n"),
            ("verification/obligations.json", "{\"records\": []}\n"),
            (REGISTRY, registry),
        ] {
            built.write(&format!("top/{path}"), text);
        }
        let top = built.scratch.0.join("top");
        git(&top, &built.environ, &["init", "-q"].map(OsStr::new));
        git(&top, &built.environ, &["add", "--", "."].map(OsStr::new));
        built
    }

    pub(super) fn write(&mut self, path: &str, text: &str) {
        let at = self.scratch.0.join(path);
        fs::create_dir_all(at.parent().expect("a file has a parent")).expect("it is made");
        fs::write(at, text).expect("the file is written");
        self.written
            .insert(path.to_owned(), text.as_bytes().to_vec());
    }

    /// The digests of the files that a judgment of the made checkout binds, beside the judge's own.
    pub(super) fn listing(&self) -> Object {
        let mut listing = Object::new();
        for (path, bytes) in &self.written {
            let bound = path
                .strip_prefix("top/")
                .filter(|path| !path.starts_with("scripts/") && !path.starts_with("verification/"));
            if let Some(path) = bound {
                listing.insert(path, Value::String(hexdigest(bytes).into()));
            }
        }
        listing
    }

    /// Writes passing evidence below `below`: that of shard `index` of the run `variables`, or of a
    /// single run, with the cases `names`. A shard's record states the digest of the checkout's
    /// registry as it stands at the call.
    fn evidence(&mut self, below: &str, shard: Option<(usize, Variables)>, names: &[&str]) {
        let index = shard.map(|(index, _)| index);
        let own = self.scratch.0.display().to_string();
        let (quint, output) = match index {
            None => (format!("{own}/tools/quint"), format!("{own}/{below}/quint")),
            Some(index) => (PRODUCER.to_owned(), format!("/work/{index}/quint")),
        };
        let named = members(shard.map_or([None; 3], |(_, variables)| variables));
        let registry = hexdigest(&self.written[&format!("top/{REGISTRY}")]);
        let marker = index.map_or(String::new(), |index| {
            format!(
                r#", "shard": {{"index": {index}, {named}, "registry": "{registry}", "output": "{output}", "executable": "{PRODUCER}"}}"#
            )
        });
        let models = json::line(&Value::Object(with_judge(&self.listing())));
        self.write(
            &format!("{below}/identity.json"),
            &format!(
                r#"{{"java": {{"version": "openjdk \"21.0.1\" LTS", "install": {{"sha256": "aa"}}}}, "node": {{"version": "v24", "install": {{"sha256": "bb"}}}}, "apalache": {{"install": {{"sha256": "cc"}}}}, "quint": {{"path": "{quint}", "version": "0.33.0", "apalache": "0.62.1", "install": {{"sha256": "dd"}}}}, "models": {models}{marker}}}"#
            ),
        );
        let mut argv = format!(
            "/usr/bin/bash\nscripts/tool.sh\nquint-check\n--quint\n{quint}\n--workers\n8\n--output\n{output}\n"
        );
        let model = hexdigest(MODEL.as_bytes());
        let mut results = Vec::new();
        fs::create_dir_all(self.scratch.0.join(below).join("quint")).expect("it is made");
        for name in names {
            if index.is_some() {
                argv.push_str(&format!("--case\n{name}\n"));
            }
            self.write(&format!("{below}/quint/{name}/made.qnt"), MODEL);
            self.write(&format!("{below}/quint/{name}/quint.log"), LOG);
            let (word, facts) = match *name {
                "made-t" => (
                    "tlc",
                    r#", "port": 40000, "states": [10, 7, 0], "depth": 4"#,
                ),
                _ => ("typecheck", ""),
            };
            results.push(format!(
                r#"{{"case": "{name}", "expected": "ok", "command": ["{word}", "{output}/{name}/made.qnt"], "returncode": 0, "inputs": {{"made.qnt": "{model}"}}, "seconds": 1.5{facts}}}"#
            ));
        }
        self.write(&format!("{below}/quint.argv"), &argv);
        self.write(&format!("{below}/quint.exit"), "0\n");
        self.write(&format!("{below}/quint.txt"), "All verified.\n");
        self.write(
            &format!("{below}/results.json"),
            &format!(
                r#"{{"quint": "0.33.0", "runtime": "openjdk \"21.0.1\" LTS\n", "results": [{}], "complete": true, "failure": null, "dirty": [], "revision": "{}", "date": "2026-12-04T11:24:07+00:00", {named}}}"#,
                results.join(", "),
                "f".repeat(40)
            ),
        );
    }

    /// Sets the member at `path` of the JSON file `file` to the JSON text `value`, or takes it out for
    /// an empty text.
    pub(super) fn set(&mut self, file: &str, path: &[&str], value: &str) {
        let text = fs::read_to_string(self.scratch.0.join(file)).expect("the file reads");
        let mut document = parsed(&text);
        set(&mut document, path, value);
        self.write(file, &json::line(&Value::Object(document)));
    }
}

pub(super) fn set(document: &mut Object, path: &[&str], value: &str) {
    let (last, parents) = path.split_last().expect("a path of one name or more");
    let mut object = document;
    for name in parents {
        object = match object.get_mut(name) {
            Some(Value::Object(object)) => object,
            other => panic!("{other:?} at {name} is no object"),
        };
    }
    if value.is_empty() {
        object.remove(last).expect("the member stands");
    } else {
        object.insert(*last, json::parse(value).expect("a JSON value"));
    }
}

/// A single run whose evidence credits its three cases.
pub(super) fn single() -> Built {
    let mut built = Built::checkout();
    built.evidence("evidence", None, held(None));
    built.write("evidence/pins.txt", "- quint\n");
    built
}

pub(super) fn shard_of(index: usize, variables: Variables) -> String {
    let run = match variables {
        [_, _, Some(host)] => host.to_owned(),
        [id, attempt, None] => format!("{}-{}", id.unwrap(), attempt.unwrap()),
    };
    format!("quint-shard-{index}-{run}")
}

/// A join of the run `variables` whose shards 0 and 1 credit their cases, with those variables
/// set: each shard of a GitHub run. Under a host run these are the two directories that a host
/// run of two shards had, under the names of its shards 0 and 1 and each with the cases of a
/// whole parity, which the shards 0 and 1 of a host run's eight do not hold.
pub(super) fn joined(variables: Variables) -> Built {
    let mut built = Built::checkout();
    for index in [0, 1] {
        let below = format!("evidence/shards/{}", shard_of(index, variables));
        built.evidence(&below, Some((index, variables)), held(Some(index)));
    }
    built.named(variables);
    built
}

/// A join of the host run [`HOSTED`] whose eight shards credit their cases, with its variable set.
pub(super) fn host_joined() -> Built {
    let mut built = Built::declaring(HOST_EXPECTED, host_held(None));
    for index in 0..8 {
        let below = format!("evidence/shards/{}", shard_of(index, HOSTED));
        built.evidence(&below, Some((index, HOSTED)), host_held(Some(index)));
    }
    built.named(HOSTED);
    built
}

impl Built {
    /// Sets the variables of the run `variables` in the environment.
    fn named(&mut self, variables: Variables) {
        for (name, value) in NAMES.iter().zip(variables) {
            if let Some(value) = value {
                self.environ.push((name.into(), value.into()));
            }
        }
    }

    /// The cases of the checkout's runner, which are the ones its registry declares.
    pub(super) fn cases(&self) -> Vec<Case> {
        cases_of(self.declared)
    }
}

pub(super) fn run_of(variables: Variables) -> Run {
    let [id, attempt, host] = variables.map(|value| value.map(Text::from));
    shard_run(id.as_ref(), attempt.as_ref(), host.as_ref()).expect("one run")
}

/// A runner whose cases each check one model with no setting, and which refuses a log other than
/// [`LOG`] with any lines of a TLC version. `fails` makes it fail at a case's constants, and `unread` at
/// the read of the TLC registry.
#[derive(Default)]
pub(super) struct Made {
    pub(super) fails: bool,
    unread: bool,
}

impl RunnerView for Made {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        _port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        let word = match case.fields().command {
            Command::Tlc => "tlc",
            _ => "typecheck",
        };
        Ok(vec![
            Text::from_os(quint.as_os_str()),
            Text::from(word),
            Text::from_os(directory.join("made.qnt").as_os_str()),
        ])
    }

    fn inputs(&self, _case: &Case) -> Result<Vec<(String, String)>, Error> {
        Ok(vec![("made.qnt".to_owned(), MODEL.to_owned())])
    }

    fn judge(&self, case: &Case, log: &str, _returncode: &Integer) -> Result<Object, Error> {
        let banner = |line: &&str| line.starts_with("TLC2 Version");
        let rest: Vec<&str> = log
            .split_inclusive('\n')
            .filter(|line| !banner(line))
            .collect();
        if rest.concat() != LOG {
            let name = &case.fields().name;
            return Err(Error::Runtime(format!(
                "{name} logs no typecheck of made.qnt"
            )));
        }
        Ok(match case.fields().command {
            Command::Tlc => parsed(r#"{"states": [10, 7, 0]}"#),
            _ => Object::new(),
        })
    }

    fn tools_jar(&self) -> Result<DeclaredJar, Error> {
        Ok(DeclaredJar {
            sha256: "ee".into(),
            banner: JAR_BANNER.into(),
        })
    }

    fn tools_registry(&self) -> Result<String, Error> {
        if self.unread {
            return Err(tool_failure("the registry is unreadable".to_owned()));
        }
        Ok("the registry's digest".into())
    }

    fn constants(&self, _case: &Case) -> Result<Object, Error> {
        if self.fails {
            return Err(Error::Runtime("the constants fail".to_owned()));
        }
        Ok(parsed(r#"{"N": 2}"#))
    }

    fn replays(&self, _case: &Case) -> Result<bool, Error> {
        Ok(false)
    }

    fn replay_traces(&self) -> u64 {
        0
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    fn samples(&self) -> String {
        "0".to_owned()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }
}

pub(super) fn cases() -> Vec<Case> {
    cases_of(held(None))
}

fn cases_of(names: &[&str]) -> Vec<Case> {
    let case = |name: &&str| {
        let mut fields = CaseFields::new(*name);
        match *name {
            "made-t" => fields.invariant = Some("Safe".to_owned()),
            _ => fields.command = Command::Typecheck,
        }
        Case::try_from(fields).expect("the case validates")
    };
    names.iter().map(case).collect()
}

/// How one call of [`derive`] is made beside its evidence: the runner's failure at its constants, the
/// judged revision, the pin mode and a given run.
struct Call {
    fails: bool,
    revision: Option<Text>,
    pinned: Pinned,
    run: Option<Run>,
}

impl Call {
    fn plain() -> Self {
        Self {
            fails: false,
            revision: Some(Text::from("f".repeat(40))),
            pinned: Pinned::Checked,
            run: None,
        }
    }

    fn derived(&self, built: &Built) -> (Object, Object) {
        let (cases, constants) = (built.cases(), Value::Object(parsed(r#"{"BOUND": 3}"#)));
        let (root, top) = (&built.scratch.0, built.scratch.0.join("top"));
        let (report, receipt) = derive(
            &Made {
                fails: self.fails,
                ..Made::default()
            },
            &top,
            &top,
            &root.join("evidence"),
            self.revision.as_ref(),
            self.pinned,
            self.run.as_ref(),
            Runner::new(&cases, &constants),
            &built.environ,
            root,
        )
        .expect("the evidence is judged");
        (object(&report).clone(), object(&receipt).clone())
    }

    fn pinned(&self, built: &Built) -> Result<String, Error> {
        let (cases, constants) = (built.cases(), Value::Null);
        let (root, top) = (&built.scratch.0, built.scratch.0.join("top"));
        pins(
            &Made {
                fails: self.fails,
                ..Made::default()
            },
            &top,
            &top,
            &root.join("evidence"),
            self.revision.as_ref(),
            Runner::new(&cases, &constants),
            &built.environ,
            root,
        )
    }

    /// The reason the report, the receipt's detail and its selection give alike, with `{top}` for the
    /// scratch directory.
    fn refusal(&self, built: &Built, code: u8, completion: &str) -> String {
        let (report, receipt) = self.derived(built);
        let verdict = ["credited", "outcome mismatch", "tool failure", "incomplete"];
        assert_eq!(json::line(get(&report, "code")), code.to_string());
        assert_eq!(string(get(&report, "verdict")), verdict[usize::from(code)]);
        assert_eq!(get(&report, "credited"), &Value::Bool(false));
        assert_eq!(string(get(&receipt, "completion")), completion);
        let reason = get(&report, "reason");
        let selection = object(get(&receipt, "selection"));
        assert_eq!(get(&receipt, "detail"), reason);
        assert_eq!(get(selection, "reason"), reason);
        assert_eq!(get(selection, "credited"), &Value::Bool(false));
        assert_eq!(json::line(get(&receipt, "executions")), "0");
        assert_eq!(json::line(get(&receipt, "executed")), "[]");
        if self.run.is_none() && self.pinned == Pinned::Checked {
            match self.pinned(built) {
                Err(Error::Refusal(refusal)) => {
                    assert_eq!(refusal.code().exit(), code);
                    assert_eq!(refusal.reason(), string(reason));
                }
                other => panic!("{other:?} for {reason:?}"),
            }
        }
        let top = built.scratch.0.to_str().expect("a UTF-8 path");
        string(reason).replace(top, "{top}")
    }
}

/// The digests that `receipt` binds, by name.
fn bound(receipt: &Object) -> BTreeMap<String, String> {
    let inputs = object(get(receipt, "inputs")).iter();
    inputs
        .map(|(name, digest)| (name.to_string(), string(digest).to_owned()))
        .collect()
}

fn provenance(receipt: &Object) -> String {
    json::line(get(object(get(receipt, "tool")), "provenance"))
}

const PINS: &str = "    \"made-a\": {\"outcome\": \"ok\"},\n    \"made-b\": {\"outcome\": \"ok\"},\n    \
                    \"made-t\": {\"outcome\": \"ok Safe\", \"distinct\": 7}";
/// The pins of the eight cases that the checkout of [`host_joined`] declares.
const HOST_PINS: &str = "    \"made-a\": {\"outcome\": \"ok\"},\n    \"made-b\": {\"outcome\": \"ok\"},\n    \
                         \"made-c\": {\"outcome\": \"ok\"},\n    \"made-e\": {\"outcome\": \"ok\"},\n    \
                         \"made-f\": {\"outcome\": \"ok\"},\n    \"made-h\": {\"outcome\": \"ok\"},\n    \
                         \"made-k\": {\"outcome\": \"ok\"},\n    \
                         \"made-t\": {\"outcome\": \"ok Safe\", \"distinct\": 7}";

/// A join of the run `variables` that holds each shard of its kind: the two of a GitHub run, or
/// the eight of a host run.
fn whole(variables: Variables) -> Built {
    if variables == HOSTED {
        host_joined()
    } else {
        joined(variables)
    }
}
const BOUNDS: [(&str, &str); 3] = [
    (
        "made-a",
        r#"{"command": "typecheck", "seconds": 1.5, "constants": {"N": 2}}"#,
    ),
    (
        "made-b",
        r#"{"command": "typecheck", "seconds": 1.5, "constants": {"N": 2}}"#,
    ),
    (
        "made-t",
        r#"{"command": "tlc", "seconds": 1.5, "constants": {"N": 2}, "distinct": 7, "depth": 4}"#,
    ),
];

/// The receipt binds each evidence file, each record, the registry and each listed file by the digest
/// of its bytes. A blocked case keeps its bounds and is no execution, and its registry's gate
/// stands in the receipt.
#[test]
fn a_credited_single_run_binds_its_files_and_reports_each_case() {
    let mut built = single();
    built.set(
        &format!("top/{REGISTRY}"),
        &["blocked"],
        r#"{"made-b": "AQ-1"}"#,
    );
    built.write("evidence/pins.txt", "\n- java \n\n- quint\n\n");
    built.environ.push(("GITHUB_RUN_ID".into(), "7".into()));
    built.environ.push(("GITHUB_JOB".into(), "quint".into()));
    let (report, receipt) = Call::plain().derived(&built);
    let gated = BOUNDS[1]
        .1
        .replace("}}", r#"}, "blocked": "AQ-1", "credited": false}"#);
    let cases = [BOUNDS[0].1, &gated, BOUNDS[2].1];
    let cases: Vec<String> = BOUNDS
        .iter()
        .zip(cases)
        .map(|((name, _), bounds)| format!("\"{name}\": {bounds}"))
        .collect();
    let cases = format!("{{{}}}", cases.join(", "));
    assert_eq!(
        json::line(&Value::Object(report)),
        format!(
            r#"{{"code": 0, "verdict": "credited", "credited": true, "reason": null, "cases": {cases}}}"#
        )
    );
    let digest = |path: &str| hexdigest(&built.written[path]);
    let mut wanted: BTreeMap<String, String> = BTreeMap::new();
    for path in built.written.keys() {
        let below = path.strip_prefix("top/").or(path.strip_prefix("evidence/"));
        let below = below.filter(|below| !below.starts_with("quint/made-"));
        if let Some(below) = below {
            wanted.insert(below.to_owned(), digest(path));
        }
    }
    let tlc = ("verification/tlc/expected.json", "the registry's digest");
    wanted.insert(tlc.0.to_owned(), tlc.1.to_owned());
    assert_eq!(bound(&receipt), wanted);
    assert_eq!(provenance(&receipt), r#"["- java ", "", "- quint"]"#);
    for (member, value) in [
        ("executed", r#"["made-a", "made-t"]"#),
        ("executions", "2"),
        ("blocked", r#"{"made-b": "AQ-1"}"#),
        ("completion", r#""completed""#),
        ("detail", "null"),
        ("selection", r#"{"credited": true, "reason": null}"#),
        (
            "ci",
            r#"{"GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": null, "GITHUB_JOB": "quint"}"#,
        ),
        (
            "bounds",
            &format!(r#"{{"workers": 8, "constants": {{"BOUND": 3}}, "cases": {cases}}}"#),
        ),
    ] {
        assert_eq!(json::line(get(&receipt, member)), value, "{member}");
    }
    assert!(receipt.get("host").is_none());
    assert_eq!(Call::plain().pinned(&built).expect("the run credits"), PINS);
}

/// The unpinned mode and `pins` leave the registry's `cases` map unread, which the pinned mode refuses.
#[test]
fn a_stale_cases_map_is_refused_by_the_pinned_mode_alone() {
    let mut built = single();
    let registry = format!("top/{REGISTRY}");
    built.set(&registry, &["cases", "made-t", "distinct"], "8");
    let mut call = Call::plain();
    let (report, _) = call.derived(&built);
    let reason = "made-t's quint.log records 7 distinct states, the registry pins 8";
    assert_eq!(string(get(&report, "reason")), reason);
    assert_eq!(call.pinned(&built).expect("the run credits"), PINS);
    call.pinned = Pinned::Unchecked;
    assert_eq!(string(get(&call.derived(&built).0, "verdict")), "credited");
}

/// A join's receipt binds the manifest and the pin lines it wrote, whatever an earlier join left in
/// their place, and names its run by the run's own variables. A GitHub run's join holds its two
/// shards and a host run's its eight, each with the cases of its index, so a join that took a host
/// run for two shards, or a GitHub run for eight, credits neither.
#[test]
fn a_credited_join_binds_its_manifest_and_names_its_run_by_kind() {
    let two: [&[&str]; 2] = [held(Some(0)), held(Some(1))];
    let eight: [&[&str]; 8] = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| host_held(Some(index)));
    for (variables, ci, host, shards, executed, pinned) in [
        (
            GITHUB,
            r#"{"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3", "GITHUB_JOB": "quint"}"#,
            None,
            &two[..],
            r#"["made-a", "made-b", "made-t"]"#,
            PINS,
        ),
        (
            HOSTED,
            r#"{"GITHUB_RUN_ID": null, "GITHUB_RUN_ATTEMPT": null, "GITHUB_JOB": null}"#,
            Some(format!(r#"{{"QUINT_HOST_RUN": "{HOST}"}}"#)),
            &eight[..],
            r#"["made-a", "made-b", "made-c", "made-e", "made-f", "made-h", "made-k", "made-t"]"#,
            HOST_PINS,
        ),
    ] {
        let mut built = whole(variables);
        built.environ.push(("GITHUB_JOB".into(), "quint".into()));
        built.write("evidence/pins.txt", "- an earlier join's pin\n");
        built.write("evidence/quint-shards.json", "{}\n");
        let (report, receipt) = Call::plain().derived(&built);
        assert_eq!(string(get(&report, "verdict")), "credited");
        let mut entries = Vec::new();
        for (index, cases) in shards.iter().enumerate() {
            let name = shard_of(index, variables);
            let input = |file: &str| {
                let bytes = &built.written[&format!("evidence/shards/{name}/{file}")];
                format!("\"{file}\": \"{}\"", hexdigest(bytes))
            };
            let inputs = [
                "identity.json",
                "quint.argv",
                "quint.exit",
                "quint.txt",
                "results.json",
            ];
            let count = cases.len();
            let logs = hexdigest(LOG.as_bytes()).repeat(count);
            entries.push(format!(
                r#""{name}": {{"inputs": {{{}}}, "case_logs_sha256": "{}", "cases": {count}}}"#,
                inputs.map(input).join(", "),
                hexdigest(logs.as_bytes())
            ));
        }
        let manifest = parsed(&format!("{{{}}}", entries.join(", ")));
        assert_eq!(get(&report, "shards"), &Value::Object(manifest.clone()));
        let lines: Vec<String> = (0..shards.len())
            .map(|index| format!("- Quint shard {index}: {TOOLS}"))
            .collect();
        assert_eq!(
            provenance(&receipt),
            format!("[\"{}\"]", lines.join("\", \""))
        );
        let inputs = bound(&receipt);
        let pins = format!("{}\n", lines.join("\n"));
        assert_eq!(inputs["pins.txt"], hexdigest(pins.as_bytes()));
        let written = json::indented_by(&Value::Object(manifest), 2).expect("finite numbers");
        let written = format!("{written}\n");
        assert_eq!(inputs["quint-shards.json"], hexdigest(written.as_bytes()));
        assert_eq!(json::line(get(&receipt, "ci")), ci);
        let named = receipt.get("host").map(json::line);
        assert_eq!(named, host);
        assert_eq!(json::line(get(&receipt, "executed")), executed);
        assert_eq!(
            Call::plain().pinned(&built).expect("the join credits"),
            pinned
        );
    }
}

/// A refused join keeps the shards that passed ahead of the refusal in its report, its manifest and
/// its provenance, and states no case.
#[test]
fn a_refused_join_keeps_the_shards_that_passed() {
    for variables in [GITHUB, HOSTED] {
        let mut built = whole(variables);
        let second = format!("evidence/shards/{}", shard_of(1, variables));
        built.write(&format!("{second}/quint.exit"), "1\n");
        let call = Call::plain();
        let reason = call.refusal(&built, 2, "tool failure");
        assert_eq!(
            reason,
            "the runner exited 1 before recording a case outcome"
        );
        let (report, receipt) = call.derived(&built);
        let shards: Vec<String> = object(get(&report, "shards"))
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(shards, [shard_of(0, variables)]);
        assert_eq!(
            provenance(&receipt),
            format!("[\"- Quint shard 0: {TOOLS}\"]")
        );
        assert_eq!(json::line(get(&report, "cases")), "{}");
        assert_eq!(receipt.get("host").is_some(), variables == HOSTED);
    }
}

/// A join reads its run from the variables unless its caller gives one, and the refusals of the run
/// come ahead of the shards.
#[test]
fn a_join_judges_the_given_run_or_the_one_its_variables_name() {
    let mut built = joined(GITHUB);
    let ours = built.environ.len() - 2;
    built.environ.push(("QUINT_HOST_RUN".into(), HOST.into()));
    let mut call = Call::plain();
    let reason = call.refusal(&built, 2, "tool failure");
    let both = "Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ID and \
                GITHUB_RUN_ATTEMPT";
    assert_eq!(reason, both);
    call.run = Some(run_of(GITHUB));
    let (report, receipt) = call.derived(&built);
    assert_eq!(string(get(&report, "verdict")), "credited");
    assert!(receipt.get("host").is_none());
    call.run = Some(run_of([Some("7"), Some("1"), None]));
    let reason = call.refusal(&built, 3, "exhausted");
    let precisely = "Quint needs precisely this attempt's shard artifacts: ['quint-shard-0-7-1', \
                     'quint-shard-1-7-1']";
    assert_eq!(reason, precisely);
    built.environ.truncate(ours);
    call.run = None;
    let reason = call.refusal(&built, 2, "tool failure");
    assert!(
        reason.starts_with("Quint shards require a GitHub run"),
        "{reason}"
    );
    let (report, _) = call.derived(&built);
    assert_eq!(json::line(get(&report, "shards")), "{}");

    call.run = Some(run_of(HOSTED));
    for mut built in [host_joined(), single()] {
        for (name, value) in [
            ("GITHUB_RUN_ID", "42"),
            ("GITHUB_RUN_ATTEMPT", "3"),
            ("GITHUB_JOB", "quint"),
        ] {
            built.environ.push((name.into(), value.into()));
        }
        let (report, receipt) = call.derived(&built);
        assert_eq!(string(get(&report, "verdict")), "credited");
        assert_eq!(
            json::line(get(&receipt, "host")),
            format!(r#"{{"QUINT_HOST_RUN": "{HOST}"}}"#)
        );
        assert_eq!(
            json::line(get(&receipt, "ci")),
            r#"{"GITHUB_RUN_ID": null, "GITHUB_RUN_ATTEMPT": null, "GITHUB_JOB": null}"#
        );
    }
}

/// Each refusal keeps its code, its reason and its completion, and an error of another class is
/// malformed evidence or an unreadable input.
#[test]
fn a_refused_single_run_gives_its_refusal_to_the_report_the_receipt_and_pins() {
    let registry = format!("top/{REGISTRY}");
    let call = Call::plain();
    let changed = |change: &dyn Fn(&mut Built)| {
        let mut built = single();
        change(&mut built);
        built
    };
    let gone = |built: &Built, path: &str| {
        fs::remove_file(built.scratch.0.join(path)).expect("the file leaves");
    };
    let timed = changed(&|built| built.write("evidence/quint.exit", "143\n"));
    let interrupted = "the run was interrupted (exit 143)";
    assert_eq!(call.refusal(&timed, 3, "timeout"), interrupted);
    let partial = changed(&|built| built.set("evidence/results.json", &["complete"], "false"));
    let incomplete = "the runner's record is incomplete";
    assert_eq!(call.refusal(&partial, 1, "completed"), incomplete);
    let absent = "No such file or directory (os error 2)";
    let malformed = "malformed evidence: ";
    for (built, reason) in [
        (
            changed(&|built| gone(built, "evidence/identity.json")),
            format!("unreadable {{top}}/evidence/identity.json: {absent}"),
        ),
        (
            changed(&|built| gone(built, "evidence/quint.argv")),
            format!("the lane recorded no runner command or exit: {absent}"),
        ),
        (
            changed(&|built| gone(built, &registry)),
            format!("unreadable {{top}}/{registry}: {absent}"),
        ),
        (
            changed(&|built| built.set(&registry, &["tests"], r#"["made-a", "made-t"]"#)),
            "the declaration names [] the runner lacks and omits ['made-b']".to_owned(),
        ),
        (
            changed(&|built| built.set(&registry, &["workers"], "")),
            format!("{malformed}KeyError('workers')"),
        ),
        (
            changed(&|built| built.set("evidence/identity.json", &["quint", "path"], "7")),
            format!("{malformed}TypeError(\"the record's Quint path is no string\")"),
        ),
        (
            changed(&|built| built.write("top/quint/made.qnt", "module other {}\n")),
            "the model, runner or replay source changed since the identity was taken".to_owned(),
        ),
    ] {
        assert_eq!(call.refusal(&built, 2, "tool failure"), reason);
    }
    let failing = Call {
        fails: true,
        ..Call::plain()
    };
    let reason = format!("{malformed}RuntimeError('the constants fail')");
    assert_eq!(failing.refusal(&single(), 2, "tool failure"), reason);
    let unjudged = Call {
        revision: None,
        ..Call::plain()
    };
    let ran = "f".repeat(40);
    let reason = format!("runner revision '{ran}' differs from receipt revision None");
    assert_eq!(unjudged.refusal(&single(), 2, "tool failure"), reason);
    assert_eq!(
        get(&unjudged.derived(&single()).1, "revision"),
        &Value::Null
    );
}

/// The line in which the TLC of the declared jar names its version, and the one of the TLC inside Apalache.
const JAR_BANNER: &str = "TLC2 Version 9 (rev: 0a1)";
const OTHER_BANNER: &str = "TLC2 Version 2026.12.31.075051";

/// One result file of a run, the jar that its results name, and the versions that the log of its first case
/// names. The log of each other case names the declared jar's.
#[derive(Clone)]
struct Ran {
    file: String,
    jar: Option<&'static str>,
    named: &'static [&'static str],
}

/// Each case of the run has a temporal property.
fn under_jars(mut built: Built, results: &[Ran]) -> (Object, Object) {
    let entries = held(None).iter();
    let entries =
        entries.map(|name| format!(r#""{name}": {{"outcome": "ok live", "distinct": 7}}"#));
    let entries = format!("{{{}}}", entries.collect::<Vec<_>>().join(", "));
    built.set(&format!("top/{REGISTRY}"), &["cases"], &entries);
    for Ran { file, jar, named } in results {
        let text = fs::read_to_string(built.scratch.0.join(file)).expect("the results read");
        let mut document = parsed(&text);
        let Some(Value::Array(held)) = document.get_mut("results") else {
            panic!("{file} holds no results");
        };
        let mut names = Vec::new();
        for result in held {
            let Value::Object(result) = result else {
                panic!("a result is an object");
            };
            names.push(string(get(result, "case")).to_owned());
            let Some(Value::Array(command)) = result.get_mut("command") else {
                panic!("a result holds its command");
            };
            command[0] = Value::String("tlc".into());
            set(result, &["port"], "40000");
            set(result, &["states"], "[10, 7, 0]");
            set(result, &["depth"], "4");
            if let Some(jar) = jar {
                set(result, &["tools_jar"], &format!("\"{jar}\""));
            }
        }
        built.write(file, &json::line(&Value::Object(document)));
        for (at, name) in names.iter().enumerate() {
            let named = if at == 0 { named } else { &[JAR_BANNER][..] };
            let lines: String = named.iter().map(|line| format!("{line}\n")).collect();
            let log = file.replace("results.json", &format!("quint/{name}/quint.log"));
            built.write(&log, &format!("{LOG}{lines}"));
        }
    }
    let temporal = |name: &&str| {
        let mut fields = CaseFields::new(*name);
        fields.temporal = Some("live".to_owned());
        Case::try_from(fields).expect("the case validates")
    };
    let (cases, constants) = (
        held(None).iter().map(temporal).collect::<Vec<_>>(),
        Value::Null,
    );
    let (root, top) = (&built.scratch.0, built.scratch.0.join("top"));
    let (report, receipt) = derive(
        &Made::default(),
        &top,
        &top,
        &root.join("evidence"),
        Some(&Text::from("f".repeat(40))),
        Pinned::Checked,
        None,
        Runner::new(&cases, &constants),
        &built.environ,
        root,
    )
    .expect("the evidence is judged");
    (object(&report).clone(), object(&receipt).clone())
}

#[test]
fn a_temporal_case_is_credited_under_the_declared_jar_alone_in_a_single_run_and_in_either_shard() {
    let shard = |index| format!("evidence/shards/{}/results.json", shard_of(index, GITHUB));
    let (alone, shards) = (["evidence/results.json".to_owned()], [shard(0), shard(1)]);
    for files in [&alone[..], &shards[..]] {
        let made = || match files.len() {
            1 => single(),
            _ => joined(GITHUB),
        };
        let own = |file: &String| Ran {
            file: file.clone(),
            jar: Some("ee"),
            named: &[JAR_BANNER],
        };
        let own: Vec<_> = files.iter().map(own).collect();
        let (report, receipt) = under_jars(made(), &own);
        let inputs = object(get(&receipt, "inputs"));
        let bound = get(inputs, "verification/tlc/expected.json");
        assert_eq!(string(bound), "the registry's digest");
        assert_eq!(get(&report, "credited"), &Value::Bool(true), "{report:?}");
        for (at, file) in files.iter().enumerate() {
            let first = held((files.len() > 1).then_some(at))[0];
            let refused = |change: &dyn Fn(&mut Ran), wanted: String| {
                let mut results = own.clone();
                change(&mut results[at]);
                let (report, _) = under_jars(made(), &results);
                let credited = get(&report, "credited");
                assert_eq!(credited, &Value::Bool(false), "{file}: {wanted}");
                let reason = string(get(&report, "reason"));
                assert_eq!(reason, format!("{first}{wanted}"), "{file}");
            };
            for (jar, said) in [(None, "None"), (Some("ff"), "'ff'")] {
                let ran = format!(" ran under the TLA+ tools jar {said}, declared 'ee'");
                refused(&|row| row.jar = jar, ran);
            }
            let other = "'TLC2 Version 2026.12.31.075051'";
            let versions: [(&[&str], &str); 3] = [
                (&[], "no line of a TLC version"),
                (&[OTHER_BANNER], other),
                (&[JAR_BANNER, OTHER_BANNER], other),
            ];
            for (named, said) in versions {
                let names =
                    format!(": quint.log holds {said}, declared 'TLC2 Version 9 (rev: 0a1)'");
                refused(&|row| row.named = named, names);
            }
        }
    }
}

/// A failure of the receipt's own reads replaces the judgment's ending. The evidence files are bound
/// ahead of the listing, so a listing that Git refuses leaves them alone bound.
#[test]
fn a_refused_read_of_the_receipt_s_inputs_replaces_the_judgment_s_ending() {
    let call = Call::plain();
    let mut raw = single();
    fs::write(raw.scratch.0.join("evidence/pins.txt"), b"\xff\n").expect("the pins are written");
    let lead = "unreadable receipt input: pins.txt: invalid utf-8";
    let reason = call.refusal(&raw, 2, "tool failure");
    assert!(reason.starts_with(lead), "{reason}");
    fs::remove_file(raw.scratch.0.join("evidence/results.json")).expect("the results leave");
    let reason = call.refusal(&raw, 2, "tool failure");
    assert!(reason.starts_with(lead), "{reason}");
    raw.write("evidence/pins.txt", &"- pin\n".repeat(5000));
    let reason = call.refusal(&raw, 2, "tool failure");
    assert_eq!(
        reason,
        "unreadable receipt input: pins.txt: it holds more than 4096 lines"
    );

    let alone = single();
    fs::remove_dir_all(alone.scratch.0.join("top/.git")).expect("the repository leaves");
    let reason = call.refusal(&alone, 2, "tool failure");
    assert!(
        reason.starts_with("git ls-files cannot list the compiled packages: "),
        "{reason}"
    );
    let (_, receipt) = call.derived(&alone);
    let evidence = [
        "identity.json",
        "pins.txt",
        "quint.argv",
        "quint.exit",
        "quint.txt",
        "results.json",
    ];
    let digests = evidence.map(|name| {
        let bytes = &alone.written[&format!("evidence/{name}")];
        (name.to_owned(), hexdigest(bytes))
    });
    assert_eq!(bound(&receipt), BTreeMap::from(digests));
    assert_eq!(
        get(object(get(&receipt, "bounds")), "constants"),
        &Value::Null
    );
}

/// A record, an evidence file or a listed file that is no regular file is left out of the inputs.
#[test]
fn a_file_that_does_not_stand_is_left_out_of_the_receipt() {
    let built = single();
    let top = built.scratch.0.join("top");
    fs::remove_file(top.join("verification/obligations.json")).expect("the record leaves");
    fs::remove_file(top.join("scripts/test-inventory.json")).expect("the record leaves");
    fs::create_dir(top.join("scripts/test-inventory.json")).expect("the directory is made");
    fs::remove_file(built.scratch.0.join("evidence/pins.txt")).expect("the pins leave");
    fs::write(built.scratch.0.join("evidence/shards"), "a file\n").expect("the file is written");
    let (report, receipt) = Call::plain().derived(&built);
    assert_eq!(string(get(&report, "verdict")), "credited");
    let inputs = bound(&receipt);
    let absent = [
        "verification/obligations.json",
        "scripts/test-inventory.json",
        "pins.txt",
        "report.json",
    ];
    for name in absent {
        assert!(!inputs.contains_key(name), "{name}");
    }
    assert!(inputs.contains_key("scripts/test-registry.json"));
    assert_eq!(provenance(&receipt), "[]");
    fs::remove_file(top.join("crates/kestrike/src/lib.rs")).expect("the source leaves");
    let reason = Call::plain().refusal(&built, 2, "tool failure");
    assert!(reason.contains("os error 2"), "{reason}");
    let inputs = bound(&Call::plain().derived(&built).1);
    assert!(!inputs.contains_key("crates/kestrike/src/lib.rs"));
    assert!(inputs.contains_key("Cargo.toml"));
}

/// A runner that did not load ends the first turn where its cases are read and the second at its
/// constants; one whose listing failed keeps its constants.
#[test]
fn a_runner_without_cases_ends_the_judgment_in_its_refusal() {
    let Error::Refusal(refusal) = tool_failure("the runner did not load".to_owned()) else {
        panic!("a tool failure is a refusal");
    };
    let constants = Value::Integer(3u64.into());
    let ended = |built: &Built, runner: Runner<'_>| {
        let (root, top) = (&built.scratch.0, built.scratch.0.join("top"));
        let revision = Text::from("f".repeat(40));
        let (report, receipt) = derive(
            &Made::default(),
            &top,
            &top,
            &root.join("evidence"),
            Some(&revision),
            Pinned::Checked,
            None,
            runner,
            &built.environ,
            root,
        )
        .expect("the evidence is judged");
        assert_eq!(
            string(get(object(&report), "reason")),
            "the runner did not load"
        );
        get(object(get(object(&receipt), "bounds")), "constants").clone()
    };
    let refusal: &Refusal = &refusal;
    for built in [single(), joined(GITHUB)] {
        assert_eq!(ended(&built, Runner::unloaded(refusal)), Value::Null);
        assert_eq!(
            ended(&built, Runner::unlisted(refusal, &constants)),
            constants
        );
    }
}

struct Leaving<'a> {
    made: Made,
    gone: &'a [PathBuf],
    with: Option<&'a [u8]>,
}

impl RunnerView for Leaving<'_> {
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error> {
        self.made.command(case, quint, directory, port)
    }

    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error> {
        self.made.inputs(case)
    }

    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error> {
        for path in self.gone {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => panic!("{}: {error}", path.display()),
            }
            if let Some(bytes) = self.with {
                File::options()
                    .write(true)
                    .create_new(true)
                    .mode(0o644)
                    .open(path)
                    .and_then(|mut file| file.write_all(bytes))
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
        }
        self.made.judge(case, log, returncode)
    }

    fn tools_registry(&self) -> Result<String, Error> {
        self.made.tools_registry()
    }

    fn constants(&self, case: &Case) -> Result<Object, Error> {
        self.made.constants(case)
    }

    fn replays(&self, case: &Case) -> Result<bool, Error> {
        self.made.replays(case)
    }

    fn replay_traces(&self) -> u64 {
        self.made.replay_traces()
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.made.replay_actions()
    }

    fn samples(&self) -> String {
        self.made.samples()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.made.witnesses()
    }
}

const REGISTRY: &str = "verification/quint/expected.json";

fn declared(scratch: &Path, bytes: &[u8]) -> PathBuf {
    let at = scratch.join("declared");
    let path = at.join(REGISTRY);
    fs::create_dir_all(path.parent().expect("a file has a parent")).expect("it is made");
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    at
}

fn padded(directory: &Path) -> PathBuf {
    let length = directory.as_os_str().len() + 4200;
    padded_to(directory, length)
}

fn padded_to(directory: &Path, length: usize) -> PathBuf {
    let mut spelled = directory.as_os_str().to_owned();
    while spelled.len() + 2 <= length {
        spelled.push("/.");
    }
    if spelled.len() < length {
        spelled.push("/");
    }
    assert_eq!(spelled.len(), length);
    PathBuf::from(spelled)
}

fn derived_under(
    built: &Built,
    registry: &Path,
    evidence: &Path,
    view: &impl RunnerView,
) -> (Object, Object) {
    let root = built.scratch.0.as_path();
    let top = root.join("top");
    let cases = cases();
    let constants = Value::Null;
    let revision = Text::from("f".repeat(40));
    let (report, receipt) = derive(
        view,
        &top,
        registry,
        evidence,
        Some(&revision),
        Pinned::Checked,
        None,
        Runner::new(&cases, &constants),
        &built.environ,
        root,
    )
    .expect("the evidence is judged");
    let inputs = object(get(object(&receipt), "inputs")).clone();
    (object(&report).clone(), inputs)
}

fn digest_at(inputs: &Object, name: &str) -> Option<String> {
    inputs.get(name).map(|digest| string(digest).to_owned())
}

#[test]
fn the_receipt_binds_the_bytes_the_first_turn_read_of_files_that_leave_before_the_second() {
    for with in [None, Some(&b"replaced\n"[..])] {
        let built = single();
        let root = built.scratch.0.as_path();
        let registry = declared(root, &built.written["top/verification/quint/expected.json"]);
        fs::remove_file(root.join("top").join(REGISTRY)).expect("the checkout's copy goes");
        let gone = [
            registry.join(REGISTRY),
            root.join("evidence/results.json"),
            root.join("top/quint/made.qnt"),
            root.join("top/verification/tlc/expected.json"),
        ];
        let tlc = gone.last().expect("the TLC registry");
        fs::create_dir_all(tlc.parent().expect("a directory")).expect("it is made");
        fs::write(tlc, "no pin\n").expect("the TLC registry is written");
        let view = Leaving {
            made: Made::default(),
            gone: &gone,
            with,
        };
        let (report, inputs) = derived_under(&built, &registry, &root.join("evidence"), &view);
        assert_eq!(get(&report, "verdict"), &Value::String("credited".into()));
        for path in &gone {
            let now = fs::read(path).ok();
            assert_eq!(now.as_deref(), with, "{}", path.display());
        }
        let bound = [
            (REGISTRY, "top/verification/quint/expected.json"),
            ("results.json", "evidence/results.json"),
            ("quint/made.qnt", "top/quint/made.qnt"),
        ];
        let found: Vec<(&str, Option<String>)> = bound
            .iter()
            .map(|(name, _)| (*name, digest_at(&inputs, name)))
            .collect();
        let wanted: Vec<(&str, Option<String>)> = bound
            .iter()
            .map(|(name, written)| (*name, Some(hexdigest(&built.written[*written]))))
            .collect();
        assert_eq!(found, wanted, "{with:?}");
        let tlc = digest_at(&inputs, "verification/tlc/expected.json");
        assert_eq!(tlc.as_deref(), Some("the registry's digest"), "{with:?}");
    }
}

/// A receipt that lacks the TLC registry's digest is credited nowhere, and an earlier refusal keeps its reason.
#[test]
fn a_tlc_registry_that_cannot_be_read_ends_a_passing_run_and_leaves_a_refused_one_its_reason() {
    let built = single();
    let root = built.scratch.0.as_path();
    let view = Made {
        unread: true,
        ..Made::default()
    };
    let judged = || derived_under(&built, &root.join("top"), &root.join("evidence"), &view).0;
    let report = judged();
    assert_eq!(get(&report, "credited"), &Value::Bool(false));
    assert_eq!(string(get(&report, "reason")), "the registry is unreadable");
    fs::remove_file(root.join("evidence/results.json")).expect("the results leave");
    let report = judged();
    assert_eq!(get(&report, "credited"), &Value::Bool(false));
    let reason = string(get(&report, "reason"));
    assert!(reason.contains("results.json"), "{reason}");
}

#[test]
fn a_registry_directory_spelled_past_path_max_is_judged_and_bound_as_its_plain_spelling() {
    let built = single();
    let root = built.scratch.0.as_path();
    let bytes = &built.written["top/verification/quint/expected.json"];
    let registry = declared(root, bytes);
    let view = Made::default();
    let evidence = root.join("evidence");
    let plain = derived_under(&built, &registry, &evidence, &view);
    assert_eq!(get(&plain.0, "verdict"), &Value::String("credited".into()));
    assert_eq!(digest_at(&plain.1, REGISTRY), Some(hexdigest(bytes)));
    let long = derived_under(&built, &padded(&registry), &evidence, &view);
    assert_eq!(long.0, plain.0);
    assert_eq!(digest_at(&long.1, REGISTRY), digest_at(&plain.1, REGISTRY));
    let unread = Scratch::new("judge-quint-derive-unread");
    let registry = declared(&unread.0, b"no json\n");
    let (report, inputs) = derived_under(&built, &padded(&registry), &evidence, &view);
    assert_eq!(
        get(&report, "verdict"),
        &Value::String("tool failure".into())
    );
    let reason = string(get(&report, "reason"));
    assert!(reason.ends_with(": expected a value at byte 0"), "{reason}");
    assert_eq!(digest_at(&inputs, REGISTRY), Some(hexdigest(b"no json\n")));
}

#[test]
fn an_evidence_directory_spelled_past_path_max_below_its_files_is_judged_as_its_plain_spelling() {
    let built = single();
    let root = built.scratch.0.as_path();
    let (top, evidence) = (root.join("top"), root.join("evidence"));
    let view = Made::default();
    let plain = derived_under(&built, &top, &evidence, &view);
    assert_eq!(get(&plain.0, "verdict"), &Value::String("credited".into()));
    let long = padded_to(&evidence, 4086);
    assert!(long.join("shards").as_os_str().len() < 4096);
    assert!(long.join("report.json").as_os_str().len() >= 4096);
    assert_eq!(derived_under(&built, &top, &long, &view), plain);
}

#[test]
fn a_listed_link_to_a_regular_file_refuses_the_receipt_and_a_dangling_one_is_left_out() {
    for dangling in [false, true] {
        let built = single();
        let root = built.scratch.0.as_path();
        fs::remove_file(root.join("evidence/identity.json")).expect("the record leaves");
        let top = root.join("top");
        let (model, kept) = (top.join("quint/made.qnt"), root.join("kept.qnt"));
        fs::rename(&model, &kept).expect("the model moves");
        std::os::unix::fs::symlink(&kept, &model).expect("the link is made");
        if dangling {
            fs::remove_file(&kept).expect("the link's target goes");
        }
        let (report, inputs) =
            derived_under(&built, &top, &root.join("evidence"), &Made::default());
        let reason = string(get(&report, "reason"));
        assert!(digest_at(&inputs, "quint/check.py").is_some(), "{inputs:?}");
        if dangling {
            assert!(reason.contains("evidence/identity.json"), "{reason}");
            assert!(digest_at(&inputs, "Cargo.toml").is_some(), "{inputs:?}");
        } else {
            assert!(
                reason.ends_with("quint/made.qnt is a symbolic link"),
                "{reason}"
            );
            assert_eq!(digest_at(&inputs, "Cargo.toml"), None);
        }
    }
}
