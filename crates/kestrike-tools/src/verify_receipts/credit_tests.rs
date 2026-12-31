//! Each case plants the receipt, the evidence or the catalog a rule of `credit` refuses beside the
//! honest one, so a rule that stopped refusing fails here.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::arguments::KEYED;
use super::checker::{PROFILED, TAG_COMPARE};
use super::credit::{CheckerAnswers, Lane, Workspace, blocked_lines, credit, credited_modules};
use super::fault::Fault;
use super::policy::{PENDING_JOBS, selected_jobs};
use crate::json::{self, Integer, Object, Text, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::python;

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

const CATALOG: &str = r#"{"records": [
    {"id": "alpha", "job": "campaigns", "tests": ["a::one"],
     "controls": [{"test": "a::control", "violation": "x"}]},
    {"id": "negative", "job": "campaigns", "tests": [],
     "controls": [{"test": "a::plant", "violation": "x"}]},
    {"id": "pr-record", "job": "genmc", "module": "pr", "tests": ["g::pr"], "controls": []},
    {"id": "nightly-record", "job": "genmc", "module": "scheduled", "tests": ["g::nightly"],
     "controls": []},
    {"id": "open", "job": "quint", "tests": ["q1"], "controls": []},
    {"id": "withheld", "job": "quint", "tests": ["q2"], "controls": []},
    {"id": "by-control", "job": "quint", "tests": ["q1"],
     "controls": [{"test": "q2", "violation": "x"}]},
    {"id": "built", "job": "workspace", "tests": ["w::one"], "controls": []},
    {"id": "interpreted", "job": "miri", "tests": ["m::one"], "controls": []},
    {"id": "unkeyed", "job": "loom", "tests": ["l::one"], "controls": []}
]}"#;

const INVENTORY: &str = r#"{
    "miri": {"controls": [{"test": "m::control", "diagnostic": "UB"}]},
    "asan": {"required": {}},
    "qemu": {"target": "kestrike", "tests": [], "namespace_cases": [], "member_drain_seconds": 0}
}"#;
const PINS: &str = "- rustc 1.99.0\n";
const COMMITTED: &str = "verification/obligations.json";
const MANIFEST: &str = "[workspace]\n";
const CONTRACT: &str = "test contract::case ... ok\n";
const PEAK: &str = "lib-0a\texit 0\t11534336\t4194304\n";

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(members) => members,
        _ => panic!("the case edits an object"),
    }
}

/// `put` sets the member at the dotted `path` of `receipt` to the JSON `value`, or removes it for
/// an empty `value`. A path that starts with `inputs:` names one bound file whole.
fn put(receipt: &mut Value, path: &str, value: &str) {
    let (holders, name) = match path.strip_prefix("inputs:") {
        Some(name) => ("inputs", name),
        None => path.rsplit_once('.').unwrap_or(("", path)),
    };
    let mut at = receipt;
    for holder in holders.split('.').filter(|holder| !holder.is_empty()) {
        at = object(at).get_mut(holder).expect("the path stands");
    }
    if value.is_empty() {
        object(at).remove(name);
    } else {
        object(at).insert(name, parsed(value));
    }
}

pub(super) type Edits<'a> = &'a [(&'a str, &'a str)];

/// A checkout's top level with the committed catalog, the Quint declaration and one lane's
/// evidence directory.
pub(super) struct World {
    top: Scratch,
}

impl World {
    pub(super) fn new(name: &str) -> Self {
        let top = Scratch::new(name);
        for (file, bytes) in [
            (COMMITTED, CATALOG),
            ("Cargo.toml", MANIFEST),
            (
                "verification/quint/expected.json",
                r#"{"tests": ["q1", "q2"], "blocked": {"q2": "gate 15"}}"#,
            ),
            ("evidence/report.json", "{}"),
            ("evidence/pins.txt", PINS),
            ("evidence/contract.txt", CONTRACT),
            ("evidence/peak-rss.txt", PEAK),
            ("evidence/extra.txt", "kept"),
            ("evidence/exit.txt", "0\n"),
            ("evidence/commit.txt", &format!("{REVISION}\n")),
        ] {
            let path = top.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        symlink("report.json", top.0.join("evidence/linked.json")).unwrap();
        Self { top }
    }

    pub(super) fn evidence(&self) -> std::path::PathBuf {
        self.top.0.join("evidence")
    }
}

/// `honest` is a completed receipt of `job` that binds each committed and evidence file by its
/// digest, holds a credited selection under the JSON `cfg`, and executed every test and control
/// of the catalog. `module` is JSON: a quoted name or `null`.
pub(super) fn honest(job: &str, module: &str, cfg: &str) -> Value {
    let digest = |bytes: &str| python::hexdigest(bytes.as_bytes());
    parsed(&format!(
        r#"{{
        "revision": "{REVISION}", "job": "{job}", "module": {module}, "completion": "completed",
        "inputs": {{"{COMMITTED}": "{}", "Cargo.toml": "{}", "report.json": "{}", "pins.txt": "{}",
                    "contract.txt": "{}", "peak-rss.txt": "{}"}},
        "selection": {{"credited": true, "cfg": {cfg}, "module": "{job}", "unbound": [],
                       "report": {{"credited": true, "differs": []}}}},
        "tool": {{"provenance": ["- rustc 1.99.0"]}},
        "executions": 3,
        "executed": ["a::one", "a::control", "a::plant", "g::pr", "g::nightly", "q1", "q2",
                     "w::one", "m::one", "l::one"],
        "failed": []
    }}"#,
        digest(CATALOG),
        digest(MANIFEST),
        digest("{}"),
        digest(PINS),
        digest(CONTRACT),
        digest(PEAK)
    ))
}

pub(super) fn planted(mut receipt: Value, edits: Edits<'_>) -> Value {
    for (path, value) in edits {
        put(&mut receipt, path, value);
    }
    receipt
}

/// `Declared` returns its stored declaration. `profile_cases` starts with `runner` cases, then
/// appends cases from `pr` and `module`, in that order, when their entries are arrays.
struct Declared {
    declaration: Value,
    runner: Vec<Value>,
    asked: usize,
}

impl Declared {
    fn new(declaration: &str, runner: &[&str]) -> Self {
        Self {
            declaration: parsed(declaration),
            runner: runner
                .iter()
                .map(|case| Value::String((*case).into()))
                .collect(),
            asked: 0,
        }
    }
}

impl CheckerAnswers for Declared {
    fn declaration(&mut self, _job: &str) -> Result<Value, Fault> {
        self.asked += 1;
        Ok(self.declaration.clone())
    }

    fn profile_cases(
        &mut self,
        _job: &str,
        expected: &Value,
        module: &Text,
    ) -> Result<Vec<Value>, Fault> {
        let Value::Object(expected) = expected else {
            panic!("the declaration is an object");
        };
        let Some(Value::Object(profiles)) = expected.get("profiles") else {
            panic!("the declaration holds its profiles");
        };
        let mut cases = self.runner.clone();
        for profile in [profiles.get("pr"), profiles.get_text(module)] {
            if let Some(Value::Array(declared)) = profile {
                cases.extend(declared.iter().cloned());
            }
        }
        Ok(cases)
    }
}

const PROFILES: &str = r#"{"profiles": {"pr": ["c1"], "scheduled": ["c2"]}}"#;

type Refusals = Vec<(String, String, String)>;

/// `judge` credits `receipt` as the lane `job` and `module` of `world`, and returns the ids of
/// the records judged and each refusal's code, record as JSON and reason as text. `unheld` is
/// the gap the lane's unheld rule returns, its lab rule returns none, and `asked` counts the calls
/// of the two rules.
fn judge(
    world: &World,
    lane: (&str, Option<&str>),
    receipt: &Value,
    unheld: Option<&str>,
    asked: &Cell<usize>,
) -> Result<(Vec<String>, Refusals), Fault> {
    judge_under(world, lane, receipt, (unheld, None), asked, true)
}

/// `judge_under` is [`judge`] for a lane that holds the workspace lane's bounds under
/// `bounded` and none without it, and whose unheld rule and lab rule return the two of `gaps`.
fn judge_under(
    world: &World,
    lane: (&str, Option<&str>),
    receipt: &Value,
    gaps: (Option<&str>, Option<&str>),
    asked: &Cell<usize>,
    bounded: bool,
) -> Result<(Vec<String>, Refusals), Fault> {
    let (records, refusals) = credited(world, lane, receipt, gaps, asked, bounded)?;
    let id = |record: &Value| match record {
        Value::Object(record) => python::str_of(record.get("id").unwrap()).to_string(),
        _ => panic!("a record is an object"),
    };
    let row = |refusal: &super::credit::Refused| {
        let reason = python::str_of(&refusal.reason).to_string();
        (refusal.code.to_owned(), json::line(&refusal.record), reason)
    };
    Ok((
        records.iter().map(id).collect(),
        refusals.iter().map(row).collect(),
    ))
}

/// `credited` is what `credit` returns for `receipt` as the lane `job` and `module` of
/// `world`: the records judged and the refusals, as the command's judgment reads them. The
/// lane holds the workspace lane's bounds under `bounded` and none without it. Its unheld rule
/// returns the first gap of `gaps` and its lab rule the second, and `asked` counts the calls of
/// the two.
pub(super) fn credited(
    world: &World,
    (job, module): (&str, Option<&str>),
    receipt: &Value,
    (unheld, lab): (Option<&str>, Option<&str>),
    asked: &Cell<usize>,
    bounded: bool,
) -> Result<(Vec<Value>, Vec<super::credit::Refused>), Fault> {
    let texts = |names: &[&str]| -> Vec<Text> { names.iter().map(|name| (*name).into()).collect() };
    let (job_text, revision) = (Text::from(job), Text::from(REVISION));
    let module = module.map(Text::from);
    let answer = |gap: Option<&str>| -> Result<Option<Text>, Fault> {
        asked.set(asked.get() + 1);
        Ok(gap.map(Text::from))
    };
    let unheld_gap = |_: &Path, _: &Value| answer(unheld);
    let lab_gap = |_: &Path, _: &Value| answer(lab);
    let mut lane = Lane {
        job: &job_text,
        module: module.as_ref(),
        revision: &revision,
        evidence: &world.evidence(),
        top: &world.top.0,
        committed: &texts(&[COMMITTED, "Cargo.toml"]),
        evidence_files: &match job {
            "quint" => texts(&["report.json", "pins.txt", "results.json"]),
            _ => texts(&["report.json", "pins.txt"]),
        },
        cfg: match job {
            "campaigns" | "search" => Some("qualified"),
            "workspace" => Some("ordinary"),
            "miri" | "asan" | "qemu" | "loom" => Some(job),
            _ => None,
        },
        qualified: &texts(&["campaigns", "search"]),
        fuzz: &texts(&["fuzz"]),
        workspace: Some(Workspace {
            contract_case: "contract::case",
            processes: &[OsStr::new("lib-[0-9a-f]+")],
            peak_mib: &Integer::from(4096u64),
            tree_mib: Some(&Integer::from(11264u64)),
            unheld_gap: &unheld_gap,
            lab_gap: &lab_gap,
        }),
    };
    if !bounded {
        lane.workspace = None;
    }
    let catalog = parsed(CATALOG);
    let mut answers = Declared::new(PROFILES, &[]);
    let (records, refusals) = credit(&catalog, receipt, &lane, &parsed(INVENTORY), &mut answers)?;
    Ok((records.into_iter().cloned().collect(), refusals))
}

fn one(code: &str, reason: &str) -> Refusals {
    vec![(code.to_owned(), "null".to_owned(), reason.to_owned())]
}

fn under(code: &str, record: &str, reason: &str) -> (String, String, String) {
    (code.to_owned(), format!(r#""{record}""#), reason.to_owned())
}

fn campaigns(world: &World, edits: Edits<'_>) -> Refusals {
    let receipt = planted(honest("campaigns", "null", r#""qualified""#), edits);
    let (records, refusals) = judge(world, ("campaigns", None), &receipt, None, &Cell::new(0))
        .expect("credit judges the receipt");
    assert_eq!(records, ["alpha", "negative"]);
    refusals
}

#[test]
fn a_run_is_credited_only_at_the_commit_that_its_lane_recorded() {
    let unheld = "the lane run is held to no commit it ran on: its";
    let absent = format!(
        "{unheld} evidence holds no commit.txt, which the lane writes ahead of its first build in a checkout at one commit"
    );
    let ran = "89abcdef0123456789abcdef0123456789abcdef";
    let moved =
        format!("{unheld} commit.txt holds \"{ran}\\n\", and the judged commit is {REVISION}");
    for (job, module, cfg) in [
        ("campaigns", None, r#""qualified""#),
        ("asan", None, r#""asan""#),
        ("miri", None, r#""miri""#),
        ("verus", None, "null"),
        ("genmc", Some("pr"), "null"),
        ("tag-compare-aarch64", None, "null"),
        ("quint", None, "null"),
    ] {
        let world = World::new("credit-recorded-commit");
        let record = world.evidence().join("commit.txt");
        let quoted = module.map_or("null".to_owned(), |module: &str| format!("\"{module}\""));
        let results = format!("\"{}\"", python::hexdigest(b"kept"));
        fs::write(world.evidence().join("results.json"), "kept").unwrap();
        let bound = [("inputs:results.json", results.as_str())];
        let receipt = planted(honest(job, &quoted, cfg), &bound);
        let refused = || {
            let read = judge(&world, (job, module), &receipt, None, &Cell::new(0));
            let (_, refusals) = read.expect("credit judges the receipt");
            refusals
        };
        let standing = refused();
        let behind = |why: &str| match job {
            "quint" => standing.clone(),
            _ => [one("unbound-revision", why), standing.clone()].concat(),
        };
        let unbound = |refusals: &Refusals| {
            refusals
                .iter()
                .filter(|(code, ..)| code == "unbound-revision")
                .count()
        };
        assert_eq!(unbound(&standing), 0, "{job}: {standing:?}");
        let sorted = |mut refusals: Refusals| {
            refusals.sort();
            refusals
        };
        fs::write(&record, format!("{ran}\n")).unwrap();
        assert_eq!(sorted(refused()), sorted(behind(&moved)), "{job}");
        fs::remove_file(&record).unwrap();
        assert_eq!(sorted(refused()), sorted(behind(&absent)), "{job}");
    }
}

#[test]
fn a_committed_input_behind_a_linked_directory_is_refused() {
    let world = World::new("credit-linked-parent");
    let outside = Scratch::new("credit-linked-outside");
    assert_eq!(campaigns(&world, &[]), []);
    let held = world.top.0.join("verification");
    fs::rename(&held, outside.0.join("verification")).unwrap();
    symlink(outside.0.join("verification"), &held).unwrap();
    // The catalog's bytes stand at the committed name by path, through the link.
    assert_eq!(
        fs::read(world.top.0.join(COMMITTED)).unwrap(),
        CATALOG.as_bytes()
    );
    assert_eq!(
        campaigns(&world, &[]),
        one(
            "unbound-input",
            &format!("{COMMITTED} changed since the receipt or is missing")
        )
    );
}

#[test]
fn a_receipt_off_its_revision_lane_inputs_completion_or_selection_is_refused() {
    let world = World::new("credit-bound");
    assert_eq!(campaigns(&world, &[]), []);
    let kept = format!(r#""{}""#, python::hexdigest(b"kept"));
    assert_eq!(campaigns(&world, &[("inputs:extra.txt", &kept)]), []);
    let linked = format!(r#""{}""#, python::hexdigest(b"{}"));
    let stray = |name: &str| {
        format!("the receipt binds '{name}', no committed or declared input of the lane")
    };
    let changed = |name: &str| format!("{name} changed since the receipt or is missing");
    let cases: [(Edits<'_>, &str, &str); 26] = [
        (
            &[("revision", r#""ffff""#)],
            "unbound-revision",
            &format!("receipt revision 'ffff', expected {REVISION}"),
        ),
        (
            &[("job", r#""search""#)],
            "unbound-lane",
            "receipt lane 'search' module None, expected 'campaigns' module None",
        ),
        (
            &[("inputs:report.json", "")],
            "unbound-input",
            "the receipt binds no digest for report.json",
        ),
        (
            &[("inputs:report.json", r#""00""#)],
            "unbound-input",
            &changed("report.json"),
        ),
        (
            &[("inputs:report.json", "7")],
            "unbound-input",
            &changed("report.json"),
        ),
        (
            &[("inputs:verification/obligations.json", r#""00""#)],
            "unbound-input",
            &changed(COMMITTED),
        ),
        (
            &[("inputs:../outside.txt", &kept)],
            "unbound-input",
            &stray("../outside.txt"),
        ),
        (
            &[("inputs:/etc/hostname", &kept)],
            "unbound-input",
            &stray("/etc/hostname"),
        ),
        (
            &[("inputs:verification/quint/expected.json", &kept)],
            "unbound-input",
            &stray("verification/quint/expected.json"),
        ),
        (
            &[("inputs:linked.json", &linked)],
            "unbound-input",
            &changed("linked.json"),
        ),
        (
            &[("inputs:absent.txt", &kept)],
            "unbound-input",
            &changed("absent.txt"),
        ),
        (&[("inputs:..", &kept)], "unbound-input", &stray("..")),
        (
            &[("completion", r#""timeout""#), ("detail", r#""ran past""#)],
            "timeout",
            "ran past",
        ),
        (
            &[("completion", r#""correspondence drift""#)],
            "correspondence-drift",
            "completion 'correspondence drift'",
        ),
        (
            &[("completion", r#""odd""#)],
            "tool-failure",
            "completion 'odd'",
        ),
        (
            &[("completion", r#""exhausted""#)],
            "exhausted",
            "completion 'exhausted'",
        ),
        (
            &[("completion", r#""unsupported""#)],
            "unsupported",
            "completion 'unsupported'",
        ),
        (
            &[("completion", r#""skipped""#)],
            "skipped",
            "completion 'skipped'",
        ),
        (&[("completion", "")], "tool-failure", "completion None"),
        (
            &[
                ("selection.credited", "false"),
                ("selection.reason", r#""two targets""#),
            ],
            "selection-refused",
            "two targets",
        ),
        (
            &[("selection.report.credited", "false")],
            "selection-refused",
            "the saved report.json is not credited",
        ),
        (
            &[("selection.cfg", r#""ordinary""#)],
            "unbound-lane",
            "the selection was judged under cfg 'ordinary', expected 'qualified'",
        ),
        (
            &[("selection.module", r#""search""#)],
            "unbound-lane",
            "the selection was judged for lane 'search', expected 'campaigns'",
        ),
        (
            &[("failed", r#"["a::two"]"#)],
            "raw-failed",
            "FAILED outcomes ['a::two']",
        ),
        (
            &[("tool.provenance", r#"["- other"]"#)],
            "missing-provenance",
            "the receipt's tool provenance differs from the lane's pins.txt",
        ),
        (
            &[("executions", "0")],
            "zero-executions",
            "the receipt counts no executions",
        ),
    ];
    for (edits, code, reason) in cases {
        assert_eq!(campaigns(&world, edits), one(code, reason), "{edits:?}");
    }
    for tool in ["{}", "0"] {
        assert_eq!(
            campaigns(&world, &[("tool", tool)]),
            one(
                "missing-provenance",
                "the receipt names no tool provenance; the lane wrote no pins"
            ),
            "{tool}"
        );
    }
    let unbound: Refusals = [COMMITTED, "Cargo.toml", "report.json", "pins.txt"]
        .iter()
        .flat_map(|name| {
            one(
                "unbound-input",
                &format!("the receipt binds no digest for {name}"),
            )
        })
        .chain(one("missing-provenance", UNBOUND_PINS))
        .collect();
    assert_eq!(campaigns(&world, &[("inputs", "0")]), unbound);
    // The module of a receipt binds a keyed lane alone.
    assert_eq!(campaigns(&world, &[("module", r#""other""#)]), []);
}

const UNBOUND_PINS: &str = "the receipt binds no digest of the lane's pins.txt";

fn changed(name: &str) -> Refusals {
    one(
        "unbound-input",
        &format!("{name} changed since the receipt or is missing"),
    )
}

#[test]
fn the_guest_console_is_judged_from_the_one_read_that_checks_its_digest() {
    let world = World::new("credit-console");
    let evidence = world.evidence();
    let console = "cargo\nguest-binder: ready kernel=k\n";
    fs::write(evidence.join("run.txt"), console).unwrap();
    let digest = format!(r#""{}""#, python::hexdigest(console.as_bytes()));
    let qemu = |edits: Edits<'_>| {
        let receipt = planted(honest("qemu", "null", r#""qemu""#), edits);
        let judged = judge(&world, ("qemu", None), &receipt, None, &Cell::new(0));
        judged.expect("credit judges the receipt").1
    };
    let consoles = |refusals: &Refusals| -> Vec<String> {
        let said = |(_, _, reason): &(String, String, String)| {
            reason.strip_prefix("guest console: ").map(str::to_owned)
        };
        refusals.iter().filter_map(said).collect()
    };
    let handshake = |ready: &str| {
        format!("the console's handshake {ready} differs from the guest record's ready facts")
    };
    let mut opens = Opens::own(&evidence);
    let refusals = qemu(&[("inputs:run.txt", &digest)]);
    let opens = opens.counted();
    assert_eq!(opens.get("run.txt"), Some(&1), "{opens:?}");
    assert!(consoles(&refusals).contains(&handshake("'kernel=k'")));
    let codes: Vec<&str> = refusals.iter().map(|(code, _, _)| code.as_str()).collect();
    assert_eq!(codes, ["unqualified"; 6], "{refusals:?}");

    let refusals = qemu(&[("inputs:run.txt", r#""00""#)]);
    assert_eq!(refusals[0], changed("run.txt")[0]);
    assert_eq!(
        consoles(&refusals),
        ["run.txt is missing or differs from the digest the receipt binds"]
    );
    assert!(consoles(&qemu(&[])).contains(&handshake("None")));
}

#[test]
fn the_provenance_is_judged_from_the_one_read_of_the_pins_that_checks_their_digest() {
    let world = World::new("credit-pins");
    let evidence = world.evidence();
    let mut opens = Opens::own(&evidence);
    assert_eq!(campaigns(&world, &[]), []);
    let opens = opens.counted();
    assert_eq!(opens.get("pins.txt"), Some(&1), "{opens:?}");

    let pins = evidence.join("pins.txt");
    let other = ("tool.provenance", r#"["- other"]"#);
    for stale in [Some("- other\n"), None] {
        fs::remove_file(&pins).unwrap();
        if let Some(stale) = stale {
            fs::write(&pins, stale).unwrap();
        }
        assert_eq!(campaigns(&world, &[]), changed("pins.txt"), "{stale:?}");
        assert_eq!(
            campaigns(&world, &[other]),
            changed("pins.txt"),
            "{stale:?}"
        );
    }
    let unnamed = one("unbound-input", "the receipt binds no digest for pins.txt");
    assert_eq!(campaigns(&world, &[("inputs:pins.txt", "")]), unnamed);
    fs::write(&pins, PINS).unwrap();
    let stands: Refusals = unnamed
        .into_iter()
        .chain(one("missing-provenance", UNBOUND_PINS))
        .collect();
    assert_eq!(campaigns(&world, &[("inputs:pins.txt", "")]), stands);
    assert_eq!(campaigns(&world, &[]), []);
}

/// The provenance rule holds `pins.txt` to 4,096 lines. A receipt that lists each line of a file at
/// the bound is credited, and one line more is the gap of the count, whatever the receipt lists.
#[test]
fn a_pins_file_past_its_line_bound_is_a_gap_of_its_count() {
    let world = World::new("credit-pins-lines");
    let pins = world.evidence().join("pins.txt");
    let judged = |text: &str, provenance: &str| {
        fs::write(&pins, text).unwrap();
        let digest = format!(r#""{}""#, python::hexdigest(text.as_bytes()));
        let edits = [
            ("inputs:pins.txt", &*digest),
            ("tool.provenance", provenance),
        ];
        campaigns(&world, &edits)
    };
    let listed = |lines: usize| {
        let listed = vec![Value::String("- pin".into()); lines];
        judged(&"- pin\n".repeat(lines), &json::line(&Value::Array(listed)))
    };
    let over = one(
        "missing-provenance",
        "the lane's pins.txt holds more than 4096 lines",
    );
    assert_eq!(listed(4096), []);
    assert_eq!(listed(4097), over);
    // The line feeds stand inside the text, so the strip of both ends keeps them.
    let flooded = format!("- first{}- last", "\n".repeat(100_000));
    assert_eq!(judged(&flooded, r#"["- first", "- last"]"#), over);
}

#[test]
fn a_pins_file_past_its_byte_bound_is_a_gap_of_its_count() {
    let world = World::new("credit-pins-bytes");
    let pins = world.evidence().join("pins.txt");
    let judged = |characters: usize| {
        let text = "\u{1}".repeat(characters);
        fs::write(&pins, &text).unwrap();
        let digest = format!(r#""{}""#, python::hexdigest(text.as_bytes()));
        let provenance = json::line(&Value::Array(vec![Value::String(text.as_str().into())]));
        let edits = [
            ("inputs:pins.txt", &*digest),
            ("tool.provenance", &*provenance),
        ];
        campaigns(&world, &edits)
    };
    assert_eq!(judged(1 << 20), []);
    let over = one(
        "missing-provenance",
        "the lane's pins.txt holds more than 1048576 bytes",
    );
    assert_eq!(judged((1 << 20) + 1), over);
}

#[test]
fn a_record_is_credited_by_the_ok_outcome_of_each_test_and_control() {
    let world = World::new("credit-records");
    assert_eq!(
        campaigns(&world, &[("executed", r#"["a::control", "a::plant"]"#)]),
        [under("missing-result", "alpha", "a::one has no ok outcome")]
    );
    assert_eq!(
        campaigns(&world, &[("executed", r#"["a::one"]"#)]),
        [
            under(
                "missing-result",
                "alpha",
                "control a::control has no ok outcome"
            ),
            under(
                "missing-result",
                "negative",
                "control a::plant has no ok outcome"
            ),
        ]
    );
    let met = |violation: &str| {
        let violation = format!(r#""{violation}""#);
        campaigns(
            &world,
            &[("completion", r#""violation""#), ("violation", &violation)],
        )
    };
    let positive = |violation: &str| {
        let reason = format!("a positive obligation met the violation '{violation}'");
        under("wrong-violation", "alpha", &reason)
    };
    assert_eq!(met("x"), [positive("x")]);
    let other = "receipt violation 'y', record 'x'";
    assert_eq!(
        met("y"),
        [
            under("wrong-violation", "alpha", other),
            positive("y"),
            under("wrong-violation", "negative", other),
        ]
    );

    let search = honest("search", "null", r#""qualified""#);
    let (records, refusals) =
        judge(&world, ("search", None), &search, None, &Cell::new(0)).unwrap();
    assert_eq!(records, [] as [&str; 0]);
    assert_eq!(
        refusals,
        [under(
            "uncovered-lane",
            "search",
            "no record names the lane search; nothing to credit"
        )]
    );
}

#[test]
fn a_profiled_receipt_credits_each_profile_whose_cases_its_run_judges() {
    let modules = |job: &str, module: &str, declared: &mut Declared| -> Vec<String> {
        let credited = credited_modules(job, &Text::from(module), declared).unwrap();
        credited.iter().map(ToString::to_string).collect()
    };
    let mut declared = Declared::new(PROFILES, &[]);
    assert_eq!(
        modules("genmc", "scheduled", &mut declared),
        ["pr", "scheduled"]
    );
    assert_eq!(modules("kani", "pr", &mut declared), ["pr"]);
    assert_eq!(
        modules("genmc", "undeclared", &mut declared),
        ["undeclared"]
    );
    assert_eq!(
        modules("loom", "grace_model", &mut declared),
        ["grace_model"]
    );
    assert_eq!(declared.asked, 3, "a Loom lane asks no judge");
    // The runner's `scheduled` profile judges `c1` from `pr` and `c3` from `runner`.
    let tiers = r#"{"profiles": {"pr": ["c1"], "nightly": ["c3"], "soak": ["c1", "c4"]}}"#;
    let mut runner = Declared::new(tiers, &["c3"]);
    assert_eq!(modules("tlc", "scheduled", &mut runner), ["pr", "nightly"]);
    assert_eq!(modules("tlc", "undeclared", &mut runner), ["undeclared"]);
    assert_eq!(modules("genmc", "scheduled", &mut runner), ["scheduled"]);

    let world = World::new("credit-profiled");
    let lane = |module: &str| {
        let receipt = honest("genmc", &format!(r#""{module}""#), "null");
        judge(
            &world,
            ("genmc", Some(module)),
            &receipt,
            None,
            &Cell::new(0),
        )
        .unwrap()
    };
    assert_eq!(
        lane("scheduled"),
        (vec!["pr-record".into(), "nightly-record".into()], vec![])
    );
    assert_eq!(lane("pr"), (vec!["pr-record".into()], vec![]));
    for (module, name) in [("undeclared", "genmc undeclared"), ("", "genmc")] {
        let reason = format!("no record names the lane {name}; nothing to credit");
        assert_eq!(
            lane(module),
            (vec![], vec![under("uncovered-lane", name, &reason)])
        );
    }
    let bare = honest("loom", "null", r#""loom""#);
    let unkeyed = judge(&world, ("loom", None), &bare, None, &Cell::new(0)).unwrap();
    assert_eq!(unkeyed, (vec!["unkeyed".into()], vec![]));
    let other = honest("genmc", r#""pr""#, "null");
    let (records, refusals) = judge(
        &world,
        ("genmc", Some("scheduled")),
        &other,
        None,
        &Cell::new(0),
    )
    .unwrap();
    assert_eq!(records, ["pr-record", "nightly-record"]);
    assert_eq!(
        refusals,
        one(
            "unbound-lane",
            "receipt lane 'genmc' module 'pr', expected 'genmc' module 'scheduled'"
        )
    );
}

#[test]
fn a_quint_lane_leaves_out_the_records_an_external_gate_withholds() {
    let world = World::new("credit-quint");
    let quint = |edits: Edits<'_>| {
        let receipt = planted(honest("quint", "null", "null"), edits);
        judge(&world, ("quint", None), &receipt, None, &Cell::new(0)).unwrap()
    };
    let single = one(
        "unbound-input",
        "the receipt binds no digest for results.json",
    );
    assert_eq!(quint(&[]), (vec!["open".into()], single));
    // A Quint join receipt must bind both `quint-shards.json` and `pins.txt` by digest.
    let shards = world.evidence().join("quint-shards.json");
    fs::write(shards, "[]").unwrap();
    fs::create_dir(world.evidence().join("shards")).unwrap();
    let bound = format!(r#""{}""#, python::hexdigest(b"[]"));
    let join: Edits<'_> = &[
        ("inputs:quint-shards.json", &bound),
        ("inputs:pins.txt", ""),
    ];
    let unnamed: Refusals = one("unbound-input", "the receipt binds no digest for pins.txt")
        .into_iter()
        .chain(one("missing-provenance", UNBOUND_PINS))
        .collect();
    assert_eq!(quint(join).1, unnamed);
    assert_eq!(quint(&[("inputs:quint-shards.json", &bound)]).1, []);

    let Value::Object(withheld) = parsed(r#"{"b": {"y": "g2", "x": "g1"}, "a": {"z": "g3"}}"#)
    else {
        panic!("the withheld records are an object");
    };
    let lines: Vec<String> = blocked_lines(&withheld)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        lines,
        [
            "- a: z withheld at g3; no credit",
            "- b: x withheld at g1; no credit",
            "- b: y withheld at g2; no credit",
        ]
    );
}

#[test]
fn a_completed_receipt_of_a_lane_that_records_its_end_is_credited_by_an_end_of_0_alone() {
    let world = World::new("credit-lane-end");
    let set = |name: &str, text: Option<&str>| {
        let path = world.evidence().join(name);
        match text {
            Some(text) => fs::write(path, text).unwrap(),
            None => drop(fs::remove_file(path)),
        }
    };
    let digest = format!(r#""{}""#, python::hexdigest(b"{}"));
    set("results.json", Some("{}"));
    set("quint-shards.json", Some("{}"));
    let shards = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| format!("shards/quint-{index}"));
    for shard in &shards {
        fs::create_dir_all(world.evidence().join(shard)).unwrap();
    }
    let ends = |job: &str, module: Option<&str>, edits: Edits<'_>| {
        let quoted = module.map_or("null".to_owned(), |module| format!(r#""{module}""#));
        let cfg = match job {
            "workspace" => r#""ordinary""#,
            "loom" => r#""loom""#,
            _ => "null",
        };
        let receipt = planted(honest(job, &quoted, cfg), edits);
        let (_, refusals) = judge(&world, (job, module), &receipt, None, &Cell::new(0)).unwrap();
        let ended = |(code, _, _): &(String, String, String)| code != "uncovered-lane";
        refusals.into_iter().filter(ended).collect::<Refusals>()
    };
    let gap = |why: &str| {
        let head = "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: ";
        one("tool-failure", &format!("{head}{why}"))
    };
    let failed = gap("the evidence holds failure.txt, which the lane writes where it fails");
    let absent = gap("the evidence holds no exit.txt, which the lane writes behind its judge");
    let other = |exit: &str| {
        gap(&format!(
            "exit.txt holds \"{exit}\", where a lane that ends behind its judge's credit records 0"
        ))
    };
    let results: Edits<'_> = &[("inputs:results.json", &digest)];
    let join: Edits<'_> = &[("inputs:quint-shards.json", &digest)];
    for (job, module, edits) in [
        ("rc11", None, &[][..]),
        ("genmc", Some("pr"), &[]),
        ("verus", None, &[]),
        ("kani", Some("pr"), &[]),
        ("tlc", Some("pr"), &[]),
        ("quint", None, results),
        ("quint", None, join),
        ("rc11", None, join),
        ("genmc", Some("pr"), join),
        ("verus", None, join),
        ("kani", Some("pr"), join),
        ("tlc", Some("pr"), join),
    ] {
        let joined = job == "quint" && edits == join;
        let ended = || ends(job, module, edits);
        set("exit.txt", Some("0\n"));
        assert_eq!(ended(), [], "{job}: the lane ended on its judge's credit");
        for (exit, shown) in [
            ("143\n", "143\\n"),
            ("0", "0"),
            ("0\n0\n", "0\\n0\\n"),
            ("", ""),
        ] {
            set("exit.txt", Some(exit));
            assert_eq!(ended(), other(shown), "{job}: {exit:?}");
        }
        set("exit.txt", None);
        let unended = if joined { Vec::new() } else { absent.clone() };
        assert_eq!(ended(), unended, "{job}: no end record");
        for failure in ["Cargo.lock changed during the lane\n", ""] {
            set("failure.txt", Some(failure));
            assert_eq!(ended(), failed, "{job}: no end record and {failure:?}");
            set("exit.txt", Some("0\n"));
            assert_eq!(ended(), failed, "{job}: {failure:?}");
            set("exit.txt", None);
            set("failure.txt", None);
        }
        set("exit.txt", Some("1\n"));
        set("failure.txt", Some("the judgment refused\n"));
        let refused = [
            edits,
            &[
                ("selection.credited", "false"),
                ("selection.reason", r#""c1: outcome mismatch""#),
            ],
        ]
        .concat();
        assert_eq!(
            ends(job, module, &refused),
            one("selection-refused", "c1: outcome mismatch"),
            "{job}: the judge's own refusal"
        );
        set("failure.txt", None);
    }
    for (shard, record) in shards
        .iter()
        .flat_map(|shard| ["exit.txt", "failure.txt"].map(|record| (shard, record)))
    {
        let below = format!("{shard}/{record}");
        let stopped = gap(&format!(
            "the join holds {below}, which a shard's lane writes only where it fails or is stopped"
        ));
        for end in [Some("0\n"), None] {
            set("exit.txt", end);
            assert_eq!(ends("quint", None, join), [], "every shard ended");
            set(&below, Some("143\n"));
            assert_eq!(ends("quint", None, join), stopped, "{below}");
            set(&below, None);
        }
    }
    for job in TAG_COMPARE {
        set("exit.txt", Some("0\n"));
        let killed = "the evidence holds no end.txt, which the lane writes behind its judge";
        assert_eq!(ends(job, None, &[]), gap(killed), "{job}");
        set("end.txt", Some(""));
        let cut = "end.txt holds \"\", where a lane that ends behind its judge's credit records 0";
        assert_eq!(ends(job, None, &[]), gap(cut), "{job}");
        set("end.txt", Some("0\n"));
        for callers in ["0\n", "1\n"] {
            set("exit.txt", Some(callers));
            assert_eq!(ends(job, None, &[]), [], "{job}: the callers' exit");
            set("failure.txt", Some("Cargo.lock changed during the lane\n"));
            assert_eq!(ends(job, None, &[]), failed, "{job}");
            set("failure.txt", None);
        }
        set("end.txt", None);
    }
    set("elsewhere", Some("0\n"));
    for name in ["exit.txt", "failure.txt"] {
        set("exit.txt", Some("0\n"));
        set(name, None);
        symlink("elsewhere", world.evidence().join(name)).unwrap();
        let receipt = honest("tlc", r#""pr""#, "null");
        let lane = ("tlc", Some("pr"));
        let fault = judge(&world, lane, &receipt, None, &Cell::new(0)).unwrap_err();
        let linked = format!("'{name}' is a symbolic link");
        assert!(fault.to_string().contains(&linked), "{name}: {fault}");
        set(name, None);
    }
    let ran = "     Running unittests src/lib.rs (target/debug/deps/lib-0a)\n";
    set("run.txt", Some(ran));
    let log = format!(r#""{}""#, python::hexdigest(ran.as_bytes()));
    for (job, module) in [("workspace", None), ("loom", None)] {
        for exit in [Some("143\n"), None] {
            set("exit.txt", exit);
            let refusals = ends(job, module, &[("inputs:run.txt", &log)]);
            assert_eq!(refusals, [], "{job}: {exit:?}");
        }
    }
    let kept = "loom-env.txt holds a LOOM_ variable that the lane's environment kept";
    for (environment, refused) in [
        ("", Vec::new()),
        ("LOOM_MAX_BRANCHES=1\n", one("tool-failure", kept)),
    ] {
        set("loom-env.txt", Some(environment));
        let bound = format!(r#""{}""#, python::hexdigest(environment.as_bytes()));
        let edits = [("inputs:run.txt", &*log), ("inputs:loom-env.txt", &*bound)];
        assert_eq!(ends("loom", None, &edits), refused, "{environment:?}");
        let stopped = [&edits[..], &[("completion", r#""timeout""#)]].concat();
        let timeout = one("timeout", "completion 'timeout'");
        assert_eq!(ends("loom", None, &stopped), timeout, "{environment:?}");
    }
}

/// A Quint lane holds the declaration's `blocked` mapping to the declaration's rule: a mapping
/// that names a case the declaration's `tests` do not hold is the lane's refusal of the
/// declaration, and `credit` returns it as its fault and judges no record. The mapping here
/// names `q3` beside the tests `q1` and `q2`, and no record of the catalog cites `q3`, so a
/// rule that read the mapping and did not validate it would withhold nothing and judge all
/// three Quint records.
#[test]
fn a_quint_lane_is_a_fault_where_the_blocked_mapping_names_an_undeclared_case() {
    let world = World::new("credit-quint-undeclared");
    fs::write(
        world.top.0.join("verification/quint/expected.json"),
        r#"{"tests": ["q1", "q2"], "blocked": {"q3": "gate 15"}}"#,
    )
    .unwrap();
    let receipt = honest("quint", "null", "null");
    let fault = judge(&world, ("quint", None), &receipt, None, &Cell::new(0))
        .expect_err("the lane refuses the mapping");
    assert_eq!(
        fault.to_string(),
        "Crash: the blocked mapping names an undeclared case or empty gate"
    );
}

#[test]
fn a_completed_workspace_receipt_needs_its_contract_line_its_peak_its_unheld_run_and_its_lab_run() {
    let world = World::new("credit-workspace");
    let asked = Cell::new(0);
    let ran = "     Running unittests src/lib.rs (target/debug/deps/lib-0a)\n";
    fs::write(world.evidence().join("run.txt"), ran).unwrap();
    let log = format!(r#""{}""#, python::hexdigest(ran.as_bytes()));
    let listed = |edits: Edits<'_>, gaps: (Option<&str>, Option<&str>)| {
        let edits = [&[("inputs:run.txt", log.as_str())], edits].concat();
        let receipt = planted(honest("workspace", "null", r#""ordinary""#), &edits);
        judge_under(&world, ("workspace", None), &receipt, gaps, &asked, true)
            .unwrap()
            .1
    };
    let workspace = |edits: Edits<'_>, unheld: Option<&str>| listed(edits, (unheld, None));
    assert_eq!(workspace(&[], None), []);
    assert_eq!(
        workspace(&[], Some("unheld.txt holds no passing run")),
        one("missing-result", "unheld.txt holds no passing run")
    );
    assert_eq!(asked.get(), 4, "a completed receipt asks both rules");
    let lab = "lab-test.txt holds no passing run";
    assert_eq!(listed(&[], (None, Some(lab))), one("missing-result", lab));
    let mut both = one("missing-result", "unheld.txt holds no passing run");
    both.extend(one("missing-result", lab));
    assert_eq!(
        listed(&[], (Some("unheld.txt holds no passing run"), Some(lab))),
        both,
        "the gap of the unheld run stands ahead of the lab run's"
    );
    assert_eq!(asked.get(), 8);
    assert_eq!(
        listed(
            &[("completion", r#""timeout""#)],
            (Some("unasked"), Some("unasked"))
        ),
        one("timeout", "completion 'timeout'")
    );
    assert_eq!(
        asked.get(),
        8,
        "a receipt short of completion asks no workspace rule"
    );

    let evidence = world.evidence();
    let rebind = |name: &str, bytes: &str| {
        fs::write(evidence.join(name), bytes).unwrap();
        format!(r#""{}""#, python::hexdigest(bytes.as_bytes()))
    };
    let failed = rebind("contract.txt", "test contract::case ... FAILED\n");
    assert_eq!(
        workspace(&[("inputs:contract.txt", &failed)], None),
        one(
            "missing-result",
            "the protocol contract case contract::case has no passing line in the contract.txt \
             the receipt binds"
        )
    );
    rebind("contract.txt", CONTRACT);
    let gap = "no peak-rss.txt that the receipt binds shows each library test process within its \
               bounds";
    let over = rebind("peak-rss.txt", "lib-0a\texit 0\t4194305\t4194305\n");
    let line = "the library's test process lib-0a (exit 0) peaked at 4097 MiB resident, above \
                its bound of 4096 MiB, and the largest process of its tree at 4097 MiB resident, \
                within that tree's bound of 11264 MiB";
    assert_eq!(
        workspace(&[("inputs:peak-rss.txt", &over)], None),
        one("missing-result", &format!("{gap}: {line}"))
    );
    let mut unbound = one(
        "unbound-input",
        "peak-rss.txt changed since the receipt or is missing",
    );
    unbound.extend(one("missing-result", gap));
    assert_eq!(workspace(&[], None), unbound);

    let other = rebind("peak-rss.txt", &PEAK.replace("lib-0a", "lib-0b"));
    assert_eq!(
        workspace(&[("inputs:peak-rss.txt", &other)], None),
        one(
            "missing-result",
            &format!(
                "{gap}: peak-rss.txt holds a row of lib-0b, which no Running line of the run names"
            )
        )
    );
    rebind("peak-rss.txt", PEAK);
    assert_eq!(workspace(&[], None), []);
    let unnamed = honest("workspace", "null", r#""ordinary""#);
    assert_eq!(
        judge(&world, ("workspace", None), &unnamed, None, &asked)
            .unwrap()
            .1,
        one(
            "missing-result",
            &format!(
                "{gap}: the receipt binds no run.txt that names the executables the run started"
            )
        )
    );
}

#[test]
fn a_completed_workspace_receipt_judged_with_no_bounds_is_a_fault() {
    let world = World::new("credit-no-bounds");
    let receipt = honest("workspace", "null", r#""ordinary""#);
    let lane = ("workspace", None);
    let judged = judge_under(&world, lane, &receipt, (None, None), &Cell::new(0), false);
    assert_eq!(
        judged.expect_err("credit has no bounds").to_string(),
        "AttributeError: the workspace lane is credited with no bounds of scripts/rust-lane.sh"
    );
}

#[test]
fn the_miri_and_enveloped_lanes_add_their_own_rules() {
    let world = World::new("credit-lanes");
    let lane = |job: &str| {
        let receipt = honest(job, "null", &format!(r#""{job}""#));
        judge(&world, (job, None), &receipt, None, &Cell::new(0)).unwrap()
    };
    assert_eq!(
        lane("miri"),
        (
            vec!["interpreted".into()],
            one(
                "missing-result",
                "control m::control has no recorded failing run"
            )
        )
    );
    let unenveloped = "the receipt carries no qualified envelope; the lane wrote no readable \
                       qualified.json";
    assert_eq!(lane("asan"), (vec![], one("unqualified", unenveloped)));
    let (records, refusals) = lane("qemu");
    assert_eq!(records, [] as [&str; 0]);
    let reasons: Vec<&str> = refusals
        .iter()
        .map(|(code, record, reason)| {
            assert_eq!((code.as_str(), record.as_str()), ("unqualified", "null"));
            reason.as_str()
        })
        .collect();
    assert_eq!(
        reasons,
        [
            "guest console: namespace witnesses differ: expected ['namespace tools ready'], \
             got []",
            "guest console: the console's handshake None differs from the guest record's ready \
             facts",
            "guest console: the guest reports exit None, not one exit 0",
            "guest console: the guest's test summary [] is not one passing test",
            unenveloped,
            "the receipt carries no guest record; the harness wrote no guest.json",
        ]
    );
}

#[test]
fn a_receipt_member_of_another_kind_is_a_fault() {
    let world = World::new("credit-faults");
    let class = |receipt: &Value| {
        judge(&world, ("campaigns", None), receipt, None, &Cell::new(0))
            .unwrap_err()
            .class()
    };
    let edited = |edits: Edits<'_>| planted(honest("campaigns", "null", r#""qualified""#), edits);
    assert_eq!(class(&parsed("[]")), "AttributeError");
    assert_eq!(class(&edited(&[("inputs", "[1]")])), "AttributeError");
    assert_eq!(class(&edited(&[("inputs", "7")])), "TypeError");
    assert_eq!(class(&edited(&[("tool", r#""cargo""#)])), "AttributeError");
    assert_eq!(class(&edited(&[("executed", "7")])), "TypeError");
    let met = ("completion", r#""violation""#);
    assert_eq!(class(&edited(&[met, ("selection", "")])), "KeyError");
    assert_eq!(
        class(&edited(&[met, ("selection", "[1]")])),
        "AttributeError"
    );
}

/// The jobs whose receipt `credit` holds to the lane's module are the jobs whose judge names
/// one, the list of the options' check: a receipt of a module that is judged as a lane of no
/// module is refused for its module where the job is one of that list, and for no other
/// job. `credit` spells its jobs by its own rule, the Loom job and each profiled checker's,
/// and this case holds the two equal as sets: it asks `credit` of each job the gate selects
/// or holds pending, of each job of `credit`'s own spelling and of each keyed job, so a job
/// that either spelling gains alone fails it, whatever the gate lists and in whatever order.
#[test]
fn credit_keys_by_a_module_the_jobs_whose_judge_names_one() {
    let world = World::new("credit-keyed");
    let pending = PENDING_JOBS.iter().map(|(job, _)| *job);
    let own = ["loom"].into_iter().chain(PROFILED);
    let jobs: BTreeSet<&str> = selected_jobs(true)
        .chain(pending)
        .chain(own)
        .chain(KEYED)
        .collect();
    let held: BTreeSet<&str> = jobs
        .into_iter()
        .filter(|job| {
            let receipt = honest(job, r#""a_model""#, "null");
            let lane = judge(&world, (job, None), &receipt, None, &Cell::new(0));
            let (_, refusals) = lane.expect("the receipt is judged");
            let module =
                format!("receipt lane '{job}' module 'a_model', expected '{job}' module None");
            refusals
                .iter()
                .any(|(code, _, reason)| code == "unbound-lane" && *reason == module)
        })
        .collect();
    assert_eq!(held, BTreeSet::from(KEYED));
}

#[test]
fn a_reply_holds_one_row_for_each_code_with_its_first_refusal_and_the_count_of_the_others() {
    use super::credit::{Refused, reply_rows};
    let refused = |code: &'static str, record: &str, reason: &str| Refused {
        code,
        record: parsed(record),
        reason: parsed(reason),
    };
    assert_eq!(json::line(&reply_rows(&[])), "[]");
    let refusals = [
        refused("missing-result", r#""R1""#, r#""a::one has no ok outcome""#),
        refused("unbound-input", "null", r#""run.txt changed""#),
        refused("missing-result", r#""R2""#, r#""a::two has no ok outcome""#),
        refused("selection-refused", "null", r#"{"why": [1, 2.5, null]}"#),
        refused(
            "missing-result",
            r#""R1""#,
            r#""control a::three has no ok outcome""#,
        ),
    ];
    assert_eq!(
        json::line(&reply_rows(&refusals)),
        concat!(
            r#"[{"code": "missing-result", "record": "R1", "#,
            r#""reason": "a::one has no ok outcome", "more": 2}, "#,
            r#"{"code": "unbound-input", "record": null, "reason": "run.txt changed", "#,
            r#""more": 0}, {"code": "selection-refused", "record": null, "#,
            r#""reason": {"why": [1, 2.5, null]}, "more": 0}]"#
        )
    );

    let quoted = |value: &str| {
        let rows = reply_rows(&[refused("unqualified", value, value)]);
        let Value::Array(rows) = rows else {
            panic!("the rows are a list");
        };
        let [Value::Object(row)] = rows.as_slice() else {
            panic!("one refusal gives one row");
        };
        let (record, reason) = (row.get("record").unwrap(), row.get("reason").unwrap());
        assert_eq!(record, reason);
        json::line(reason)
    };
    let text = |count: usize| format!(r#""{}""#, "\u{e9}".repeat(count));
    let cut = |more: usize| {
        let first = "\\u00e9".repeat(8192);
        format!(r#""{first} (cut behind 8192 characters, {more} more)""#)
    };
    assert_eq!(
        quoted(&text(8192)),
        format!(r#""{}""#, "\\u00e9".repeat(8192))
    );
    assert_eq!(quoted(&text(8193)), cut(1));
    assert_eq!(quoted(&text(70 << 20)), cut((70 << 20) - 8192));
    // A list of 2,730 zeros is a line of 8,190 characters, and one of 2,732 a line of 8,196.
    let zeros = |count: usize| format!("[{}]", vec!["0"; count].join(", "));
    assert_eq!(quoted(&zeros(2730)), zeros(2730));
    let first: String = zeros(2732).chars().take(8192).collect();
    assert_eq!(
        quoted(&zeros(2732)),
        format!(r#""{first} (cut behind 8192 characters, 4 more)""#)
    );
}

/// An evidence file whose read buffer finds no room is a fault of the judgment and no input
/// that changed or is missing: the file stands with spaces behind it up to twice the thread's
/// limit and the receipt binds its digest, so with room the credit takes it as bound. Under
/// the limit the buffer is refused the one reservation that would take it past the limit,
/// and the credit ends with the fault of a bounded read that found no room. The workspace's
/// read of a bound evidence file goes through the same reader and ends with the same fault.
/// A reader that takes every fault of the read as a file it does not hold refuses the input
/// as `unbound-input` in the credit and returns no bytes to the workspace's rules.
#[test]
fn a_bound_input_whose_read_buffer_finds_no_room_is_a_fault_and_no_changed_input() {
    use super::test_support::{BUFFER_NO_ROOM, ROOM, padded};
    use super::workspace::bound_bytes;
    use crate::heap::limited;

    let world = World::new("credit-input-no-room");
    let wide = padded("kept");
    let file = world.evidence().join("extra.txt");
    fs::write(&file, &wide).unwrap();
    let digest = format!(r#""{}""#, python::hexdigest(wide.as_bytes()));
    let edits: Edits<'_> = &[("inputs:extra.txt", &digest)];
    assert_eq!(campaigns(&world, edits), []);
    let inputs = parsed(&format!(r#"{{"extra.txt": {digest}}}"#));
    let held = |read: Result<Option<Vec<u8>>, Fault>| {
        let bytes = read.map(|bytes| bytes.map(|bytes| bytes.len()));
        bytes.map_err(|fault| fault.to_string())
    };
    assert_eq!(
        held(bound_bytes(&world.evidence(), &inputs, "extra.txt")),
        Ok(Some(wide.len()))
    );

    let receipt = planted(honest("campaigns", "null", r#""qualified""#), edits);
    let credited = limited(ROOM, || {
        let judged = judge(&world, ("campaigns", None), &receipt, None, &Cell::new(0));
        judged.map_err(|fault| fault.to_string())
    });
    let read = limited(ROOM, || {
        held(bound_bytes(&world.evidence(), &inputs, "extra.txt"))
    });
    let room = format!("OSError: {}: {BUFFER_NO_ROOM}", file.display());
    assert_eq!(
        (credited, read),
        (Err(room.clone()), Err(room)),
        "the credit, then the workspace's read"
    );
}
