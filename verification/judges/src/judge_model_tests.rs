use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::lanes::{Environ, QUINT, TLC};
use crate::phase::tests::{Scratch, fresh};
use crate::{quint, tlc};

const DEVICE_ROW: &str = "sample-device";
const KEYOPS_ROW: &str = "sample-keyops";
const CASE_TEXT: &str = quint::tests::MODULE;

const MC_TEXT: &str = "---- MODULE DeviceMC ----\n====\n";

const INSTALL: &[u8] = b"install";

fn split(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn device(invariant: &str) -> String {
    format!("--model tla/DeviceMC.tla --config tla/Device.cfg --invariant {invariant}")
}

fn outside() -> String {
    quint::tests::KEYOPS.replace(quint::tests::CASE, "quint/keyops.qnt")
}

fn row(lane: &str, id: &str, selectors: &str) -> Value {
    json!({
        "id": id,
        "judge": format!("verification/judges/{lane}-judge {id} {selectors}"),
        "mutant": {"path": "tla/Device.tla", "old": "a", "new": "b"},
        "status": "open",
    })
}

fn declaration() -> String {
    json!({
        "jar": {"sha256": tree::sha256(b"jar")},
        "models": {
            "Device.tla": ["ServedWhereWritten", "ReplacementIsNewGeneration", "SupersededNeverServed"],
            "Identity.tla": ["ExactBinding"],
        },
    })
    .to_string()
}

fn unset(_: &str) -> Option<OsString> {
    None
}

fn started(plan: &Plan, inherited: Option<OsString>) -> Judged<BTreeMap<String, String>> {
    starts(plan, searched(plan, inherited).as_deref(), true)
}

struct Fixture {
    scratch: Scratch,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let scratch = fresh();
        let root = scratch.path().join("root");
        for dir in ["verification/tlc", "verification/statements", "tla"] {
            fs::create_dir_all(root.join(dir)).expect("the root");
        }
        let root = root.canonicalize().expect("the root's canonical path");
        let rows = json!([
            row("tlc", DEVICE_ROW, &device("ServedWhereWritten")),
            row("tlc", "typeok", &device("TypeOK")),
            row("tlc", "identity-operator", &device("ExactBinding")),
            row("quint", KEYOPS_ROW, quint::tests::KEYOPS),
            row("quint", "outside", &outside()),
        ]);
        let ledger = json!({"schema": 1, "system": "kestrike", "rows": rows, "excluded": []});
        fs::write(root.join(LEDGER), ledger.to_string()).expect("the ledger");
        let project = format!(
            "system: kestrike\ntools:\n  - java 21.0.12.1\n  - tla2tools 2.0 2026-10-06\n  \
             - node 24.22.3\n  - quint 0.33.0\n  - quint-install {}\n",
            tree::sha256(INSTALL)
        );
        fs::write(root.join(PROJECT), project).expect("the project");
        fs::write(root.join("tla/DeviceMC.tla"), MC_TEXT).expect("the checked module");
        fs::write(root.join("tla/Device.cfg"), tlc::tests::DEVICE_CFG).expect("the configuration");
        fs::write(root.join(tlc::DECLARATION), declaration()).expect("the declaration");
        fs::write(root.join(quint::tests::CASE), CASE_TEXT).expect("the case");
        Fixture { scratch, root }
    }

    fn words(&self, id: &str, selectors: &str, tail: &[&str]) -> Vec<OsString> {
        let lane = if selectors.starts_with("--model") {
            "tlc"
        } else {
            "quint"
        };
        let launcher = format!("verification/judges/{lane}-judge");
        let mut words = vec![lane.to_owned(), launcher, id.to_owned()];
        words.extend(split(selectors));
        words.extend(tail.iter().map(|word| word.to_string()));
        words.into_iter().map(OsString::from).collect()
    }

    fn plan(&self, lane: &Lane, id: &str, selectors: &str, env: &Environ) -> Judged<Plan> {
        let parsed = words::parse(
            lane.selectors,
            self.words(id, selectors, &["--receipt", "r"]),
        );
        (lane.plan)(&parsed.expect("the words parse").selected, &self.root, env)
    }

    fn inputs(lane: &Lane) -> Value {
        if lane.name == "tlc" {
            json!({
                "tla/Device.tla": tree::sha256(b"model"),
                "tla/DeviceMC.tla": tree::sha256(MC_TEXT.as_bytes()),
                "tla/Device.cfg": tree::sha256(tlc::tests::DEVICE_CFG.as_bytes()),
                tlc::DECLARATION: tree::sha256(declaration().as_bytes()),
            })
        } else {
            json!({
                quint::tests::CASE: tree::sha256(CASE_TEXT.as_bytes()),
                "quint/keyops.qnt": tree::sha256(b"model"),
                quint::LOCK: tree::sha256(b"lock"),
            })
        }
    }

    fn evidence(
        &self,
        lane: &Lane,
        plan: &Plan,
        id: &str,
        phases: &[Phased],
        jar: &[u8],
    ) -> PathBuf {
        let dir = self.scratch.path().join("evidence");
        fs::create_dir(&dir).expect("the evidence directory");
        let mut starts = serde_json::Map::new();
        for probe in &plan.probes {
            starts.insert(probe.argv[0].clone(), json!(tree::sha256(b"tool")));
            if let Some(artifact) = &probe.artifact {
                starts.insert(artifact.path.clone(), json!(tree::sha256(jar)));
            }
        }
        for install in &plan.installs {
            starts.insert(install.tool.to_owned(), json!(tree::sha256(INSTALL)));
        }
        let record = json!({
            "row": id,
            "mode": "live",
            "command": plan.command(),
            "inputs": Fixture::inputs(lane),
            "starts": starts,
        });
        fs::write(dir.join("record.json"), record.to_string()).expect("the record");
        let mut ended = starts.clone();
        for probe in &plan.probes {
            if let Some(artifact) = &probe.artifact {
                ended.remove(&artifact.path);
            }
        }
        let ended = json!({ "starts": ended });
        fs::write(dir.join("ended.json"), ended.to_string()).expect("the end record");
        for phased in phases {
            let name = phased.name;
            fs::write(dir.join(format!("{name}.out")), &phased.out).expect("a stream");
            fs::write(dir.join(format!("{name}.err")), &phased.err).expect("a stream");
            fs::write(dir.join(format!("{name}.status")), &phased.status).expect("a status");
            if let Some(text) = &phased.file {
                let manifest = dir.join(format!("{name}.dir")).join(tlc::MANIFEST);
                fs::create_dir_all(manifest.parent().expect("its directory")).expect("a directory");
                fs::write(manifest, text).expect("the manifest");
            }
        }
        dir
    }

    fn replayed(
        &self,
        lane: &Lane,
        id: &str,
        selectors: &str,
        phases: &[Phased],
        jar: &[u8],
    ) -> (i32, Value) {
        let plan = self.plan(lane, id, selectors, &unset).expect("a plan");
        let dir = self.evidence(lane, &plan, id, phases, jar);
        let receipt = self.scratch.path().join("receipt.json");
        let tail = [
            "--evidence",
            dir.to_str().expect("a UTF-8 path"),
            "--receipt",
            receipt.to_str().expect("a UTF-8 path"),
        ];
        let code = judge(
            lane,
            &self.root,
            self.words(id, selectors, &tail),
            &AtomicI32::new(0),
            &unset,
        );
        let written = ledger::json(&receipt).expect("the receipt is written");
        let key = written["key"].clone();
        for field in [
            "row", "mode", "command", "inputs", "judge", "tool", "outcome", "detail",
        ] {
            assert!(key.get(field).is_some(), "the receipt's key lacks {field}");
        }
        assert_eq!(key["row"], id);
        assert_eq!(key["mode"], "replay");
        assert_eq!(key["inputs"], Fixture::inputs(lane));
        let outcome = ["credited", "mismatch", "tool-failure", "incomplete"];
        let named = usize::try_from(code)
            .ok()
            .and_then(|code| outcome.get(code));
        assert_eq!(key["outcome"].as_str(), named.copied(), "exit {code}");
        (code, key)
    }
}

struct Phased {
    name: &'static str,
    out: String,
    err: String,
    status: String,
    file: Option<String>,
}

fn phased(name: &'static str, out: &str, err: &str, status: &str) -> Phased {
    Phased {
        name,
        out: out.to_owned(),
        err: err.to_owned(),
        status: status.to_owned(),
        file: None,
    }
}

fn tlc_probes(java: &str, manifest: &str) -> Vec<Phased> {
    let mut extracted = phased("jar-manifest", "", "", "exit 0\n");
    extracted.file = Some(manifest.to_owned());
    vec![phased("java-version", "", java, "exit 0\n"), extracted]
}

fn tlc_case(sany: (&str, &str), run: (&str, &str, &str)) -> Vec<Phased> {
    let mut phases = tlc_probes(tlc::tests::JAVA, tlc::tests::MANIFEST_TEXT);
    phases.push(phased("build", sany.0, "", sany.1));
    phases.push(phased("run", run.0, run.1, run.2));
    phases
}

fn quint_case(run: (&str, &str, &str)) -> Vec<Phased> {
    vec![
        phased("node-version", "v24.22.3\n", "", "exit 0\n"),
        phased("quint-version", "0.33.0\n", "", "exit 0\n"),
        phased("run", run.0, run.1, run.2),
    ]
}

fn detail(key: &Value) -> &str {
    key["detail"].as_str().unwrap_or_default()
}

#[test]
fn evidence_of_one_conjunct_is_refused_for_another_conjunct_of_the_same_row() {
    let fixture = Fixture::new();
    let passed = (tlc::tests::SANY_PASSED, "exit 0\n");
    let checked = tlc::tests::checked();
    let phases = tlc_case(passed, (&checked, "", "exit 0\n"));
    let recorded = device("ServedWhereWritten");
    let plan = fixture
        .plan(&TLC, DEVICE_ROW, &recorded, &unset)
        .expect("a plan");
    let dir = fixture.evidence(&TLC, &plan, DEVICE_ROW, &phases, b"jar");
    let other = device("SupersededNeverServed");
    let rows = json!([row("tlc", DEVICE_ROW, &other)]);
    let ledger = json!({"schema": 1, "system": "kestrike", "rows": rows, "excluded": []});
    fs::write(fixture.root.join(LEDGER), ledger.to_string()).expect("the changed row");
    let receipt = fixture.scratch.path().join("receipt.json");
    let tail = [
        "--evidence",
        dir.to_str().expect("a UTF-8 path"),
        "--receipt",
        receipt.to_str().expect("a UTF-8 path"),
    ];
    let code = judge(
        &TLC,
        &fixture.root,
        fixture.words(DEVICE_ROW, &other, &tail),
        &AtomicI32::new(0),
        &unset,
    );
    assert_eq!(code, 2);
    let written = ledger::json(&receipt).expect("the receipt is written");
    let shown = detail(&written["key"]);
    assert!(
        shown.contains("the evidence records another command than the row's"),
        "{shown}"
    );
}

#[test]
fn the_tlc_lane_decides_each_recorded_case() {
    let selectors = device("ServedWhereWritten");
    let passed = (tlc::tests::SANY_PASSED, "exit 0\n");
    let (checked, violated, empty) = (
        tlc::tests::checked(),
        tlc::tests::violated(),
        tlc::tests::empty(),
    );
    let (starved, starved_err) = tlc::tests::starved();
    let cases = [
        (
            "credited",
            tlc_case(passed, (&checked, "", "exit 0\n")),
            0,
            "over 514544 distinct states",
        ),
        (
            "mismatch",
            tlc_case(passed, (&violated, "", "exit 12\n")),
            1,
            "invariant ServedWhereWritten is violated",
        ),
        (
            "no states",
            tlc_case(passed, (&empty, "", "exit 0\n")),
            1,
            "reached no distinct state",
        ),
        (
            "out of memory",
            tlc_case(passed, (&starved, starved_err, "exit 1\n")),
            3,
            "ran out of Java heap memory",
        ),
        (
            "unparsed",
            tlc_case(passed, ("garbage\n", "", "exit 0\n")),
            2,
            "output outside its decision lines",
        ),
        (
            "killed",
            tlc_case(passed, ("", "", "signal 9\n")),
            3,
            "SIGKILL",
        ),
        (
            "semantic error",
            tlc_case(
                (tlc::tests::SANY_SEMANTIC, "exit 0\n"),
                (&checked, "", "exit 0\n"),
            ),
            2,
            "SANY refused DeviceMC: *** Errors: 1",
        ),
        (
            "SANY out of memory",
            tlc_case((&starved, "exit 1\n"), (&checked, "", "exit 0\n")),
            3,
            "SANY ran out of Java heap memory",
        ),
    ];
    for (case, phases, code, shown) in cases {
        let fixture = Fixture::new();
        let (got, key) = fixture.replayed(&TLC, DEVICE_ROW, &selectors, &phases, b"jar");
        assert_eq!(got, code, "{case}: {}", detail(&key));
        assert!(detail(&key).contains(shown), "{case}: {}", detail(&key));
        if code == 0 {
            let tool = &key["tool"]["tla2tools"];
            assert_eq!(tool["pin"], "2.0 2026-10-06");
            assert_eq!(tool["line"], "Implementation-Version: 2.0 2026-10-06");
            assert_eq!(tool["sha256"], tree::sha256(b"jar"));
            assert_eq!(key["tool"]["java"]["pin"], "21.0.12.1");
        }
    }
}

#[test]
fn each_drift_of_a_tlc_tool_is_a_tool_failure() {
    let selectors = device("ServedWhereWritten");
    let older = tlc::tests::JAVA.replace("\"21.0.12.1\"", "\"21.0.11\"");
    let later = tlc::tests::MANIFEST_TEXT.replace("2.0 2026-10-06", "2.0 2026-12-15");
    let manifest = tlc::tests::MANIFEST_TEXT;
    let cases = [
        (
            tlc_probes(&older, manifest),
            b"jar".as_slice(),
            "drift: java is pinned at 21.0.12.1",
        ),
        (
            tlc_probes(tlc::tests::JAVA, &later),
            b"jar".as_slice(),
            "drift: tla2tools is pinned at 2.0 2026-10-06",
        ),
        (
            tlc_probes(tlc::tests::JAVA, manifest),
            b"another jar".as_slice(),
            "drift: tla2tools is declared at sha256",
        ),
    ];
    for (phases, jar, shown) in cases {
        let fixture = Fixture::new();
        let (got, key) = fixture.replayed(&TLC, DEVICE_ROW, &selectors, &phases, jar);
        assert_eq!(got, 2, "{}", detail(&key));
        assert!(detail(&key).starts_with(shown), "{}", detail(&key));
    }
}

#[test]
fn the_quint_lane_decides_each_recorded_case() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let short = passed.replace(
        "in 20 trace(s) out of 20 explored",
        "in 19 trace(s) out of 19 explored",
    );
    let unwitnessed = passed.replace("in 20 trace(s)", "in 7 trace(s)");
    let violated = "error: Invariant violated\n";
    let cases = [
        (
            "credited",
            quint_case((&passed, "", "exit 0\n")),
            0,
            "witnessed in 20 trace(s) out of 20",
        ),
        (
            "violation",
            quint_case((quint::tests::VIOLATION_RUN, violated, "exit 1\n")),
            1,
            "invariant safety is violated",
        ),
        (
            "short",
            quint_case((&short, "", "exit 0\n")),
            1,
            "unmet witness: Quint explored 19 traces of 20",
        ),
        (
            "unwitnessed",
            quint_case((&unwitnessed, "", "exit 0\n")),
            1,
            "witness count is 7 of 20 traces",
        ),
        (
            "type error",
            quint_case(("", quint::tests::TYPE_ERROR, "exit 1\n")),
            2,
            "Quint reported an error",
        ),
        (
            "unparsed",
            quint_case(("garbage\n", "", "exit 0\n")),
            2,
            "output outside its decision lines",
        ),
        (
            "deadline",
            quint_case(("", "", "sent 124\n")),
            3,
            "deadline (124)",
        ),
    ];
    for (case, phases, code, shown) in cases {
        let fixture = Fixture::new();
        let (got, key) = fixture.replayed(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &phases, b"");
        assert_eq!(got, code, "{case}: {}", detail(&key));
        assert!(detail(&key).contains(shown), "{case}: {}", detail(&key));
    }
    for (probe, line, shown) in [
        (0, "v24.22.2\n", "drift: node is pinned at 24.22.3"),
        (1, "0.34.0\n", "drift: quint is pinned at 0.33.0"),
    ] {
        let mut phases = quint_case((&passed, "", "exit 0\n"));
        phases[probe].out = line.to_owned();
        let fixture = Fixture::new();
        let (got, key) = fixture.replayed(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &phases, b"");
        assert_eq!(got, 2, "{}", detail(&key));
        assert!(detail(&key).starts_with(shown), "{}", detail(&key));
    }
}

#[test]
fn a_row_outside_the_lanes_items_is_refused_with_no_receipt() {
    let cases = [
        (
            &TLC,
            "typeok",
            device("TypeOK"),
            "TypeOK is no Safety conjunct of Device.tla",
        ),
        (
            &TLC,
            "identity-operator",
            device("ExactBinding"),
            "ExactBinding is no Safety conjunct of Device.tla",
        ),
        (
            &QUINT,
            "outside",
            outside(),
            "--case quint/keyops.qnt is not a file verification/statements/<name>.qnt",
        ),
    ];
    for (lane, id, selectors, reason) in cases {
        let fixture = Fixture::new();
        let receipt = fixture.scratch.path().join("receipt.json");
        let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
        let refused = prepare(
            lane,
            &fixture.root,
            fixture.words(id, &selectors, &tail),
            &unset,
        );
        let found = refused
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default();
        assert!(found.starts_with(reason), "{id}: {found}");
        let code = judge(
            lane,
            &fixture.root,
            fixture.words(id, &selectors, &tail),
            &AtomicI32::new(0),
            &unset,
        );
        assert_eq!(code, 2, "{id}");
        assert!(!receipt.exists(), "{id} wrote a receipt");
        assert!(
            !fixture
                .scratch
                .path()
                .join("receipt.json.evidence")
                .exists(),
            "{id}"
        );
    }
}

#[test]
fn evidence_whose_inputs_differ_from_the_files_the_plan_read_is_refused() {
    let fixture = Fixture::new();
    let changed = declaration().replace("Identity.tla", "Other.tla");
    fs::write(fixture.root.join(tlc::DECLARATION), &changed).expect("a changed declaration");
    let plan = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &unset)
        .expect("a plan");
    let source = |path: &str, text: &str| (path.to_owned(), tree::sha256(text.as_bytes()));
    assert_eq!(
        plan.read,
        [
            source(tlc::DECLARATION, &changed),
            source("tla/DeviceMC.tla", MC_TEXT),
            source("tla/Device.cfg", tlc::tests::DEVICE_CFG),
        ]
    );
    let held = Fixture::inputs(&TLC);
    let detail = bound(&plan, &held).expect_err("another declaration").detail;
    assert!(
        detail.starts_with("the plan read verification/tlc/expected.json at sha256"),
        "{detail}"
    );
    let detail = bound(&plan, &json!({})).expect_err("no declaration").detail;
    assert!(
        detail.ends_with("the copy's inputs hold no such input"),
        "{detail}"
    );
    let quint = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &unset)
        .expect("a plan");
    bound(&quint, &Fixture::inputs(&QUINT)).expect("the case module's digest");
    let detail = bound(&quint, &Fixture::inputs(&TLC))
        .expect_err("an untracked case")
        .detail;
    assert!(
        detail.starts_with("the plan read verification/statements/keyops-safety.qnt"),
        "{detail}"
    );
}

#[test]
fn each_model_plan_covers_exactly_its_lanes_inputs() {
    let fixture = Fixture::new();
    let tlc = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &unset)
        .expect("a plan");
    let quint = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &unset)
        .expect("a plan");
    let paths = [
        ("tla/Device.tla", true, false),
        ("tla/README.md", true, false),
        ("verification/tlc/expected.json", true, false),
        ("verification/tlc/other.json", false, false),
        ("tlax/Device.tla", false, false),
        (quint::tests::CASE, false, true),
        ("verification/statements/other.qnt", false, false),
        ("quint/keyops.qnt", false, true),
        ("quint/README.md", false, false),
        ("verification/quint/package-lock.json", false, true),
        ("verification/quint/package.json", false, false),
        ("crates/kestrike/src/lib.rs", false, false),
    ];
    for (path, in_tlc, in_quint) in paths {
        assert_eq!(tlc.covers(path), in_tlc, "tlc {path}");
        assert_eq!(quint.covers(path), in_quint, "quint {path}");
    }
}

#[test]
fn each_model_lane_runs_the_tickets_commands() {
    let fixture = Fixture::new();
    let tools = |key: &str| match key {
        "JUDGE_JAVA" => Some(OsString::from("/jdk/bin/java")),
        "JUDGE_TLA_TOOLS_JAR" => Some(OsString::from("/tools/tla2tools.jar")),
        "JUDGE_NODE" => Some(OsString::from("/node/bin/node")),
        "JUDGE_QUINT" => Some(OsString::from("/npm/bin/quint")),
        "PATH" => Some(OsString::from("/usr/bin:/bin")),
        _ => None,
    };
    let tlc = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &tools)
        .expect("a plan");
    let (java, jar) = ("/jdk/bin/java", "/tools/tla2tools.jar");
    let expected = json!({
        "env": {},
        "dir": "tla",
        "phases": {
            "java-version": [java, "-version"],
            "jar-manifest": [java, "-m", "jdk.jartool/sun.tools.jar.Main", "--extract", "--file", jar, "META-INF/MANIFEST.MF"],
            "build": [java, "-cp", jar, "tla2sany.SANY", "DeviceMC.tla"],
            "run": [java, "-Xmx4g", "-XX:+UseParallelGC", "-cp", jar, "tlc2.TLC", "-workers", "1", "-fp", "0", "-seed", "1", "-config", "Device.ServedWhereWritten.judge.cfg", "DeviceMC.tla"],
        },
    });
    assert_eq!(tlc.command(), expected);
    assert_eq!(tlc.probes[1].digested(), jar);
    let quint = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &tools)
        .expect("a plan");
    let expected = json!({
        "env": {"PATH": "/node/bin:/usr/bin:/bin"},
        "phases": {
            "node-version": ["/node/bin/node", "--version"],
            "quint-version": ["/npm/bin/quint", "--version"],
            "run": ["/npm/bin/quint", "run", quint::tests::CASE, "--main", "keyopsSafety", "--backend", "typescript", "--seed", "1", "--max-samples", "20", "--max-steps", "10", "--invariant", "safety", "--witnesses", "safety"],
        },
    });
    assert_eq!(quint.command(), expected);
    let bare = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &unset)
        .expect("a plan");
    assert_eq!(bare.command()["env"], json!({}));
    assert_eq!(
        bare.command()["phases"]["node-version"],
        json!(["node", "--version"])
    );
}

#[test]
fn a_tool_variable_that_names_no_absolute_path_or_another_node_is_refused() {
    let fixture = Fixture::new();
    let with = |key: &'static str, value: &'static str| {
        move |asked: &str| (asked == key).then(|| OsString::from(value))
    };
    let tlc = |env: &Environ| fixture.plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), env);
    let quint = |env: &Environ| fixture.plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, env);
    let cases = [
        (
            tlc(&with("JUDGE_JAVA", "jdk/bin/java")),
            "JUDGE_JAVA holds no absolute UTF-8 path",
        ),
        (
            tlc(&with("JUDGE_TLA_TOOLS_JAR", "tla2tools.jar")),
            "JUDGE_TLA_TOOLS_JAR holds no absolute UTF-8 path",
        ),
        (
            quint(&with("JUDGE_QUINT", "quint")),
            "JUDGE_QUINT holds no absolute UTF-8 path",
        ),
        (
            quint(&with("JUDGE_NODE", "/usr/bin/nodejs")),
            "/usr/bin/nodejs is not named node, the name quint's #! line starts",
        ),
    ];
    for (planned, reason) in cases {
        let detail = planned
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default();
        assert_eq!(detail, reason);
    }
    let unreadable = |asked: &str| match asked {
        "JUDGE_NODE" => Some(OsString::from("/node/bin/node")),
        "PATH" => Some(OsString::from_vec(vec![b'/', 0xff])),
        _ => None,
    };
    let detail = quint(&unreadable)
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert_eq!(detail, "PATH is not UTF-8");
}

#[test]
fn a_live_run_hashes_each_tool_on_the_lanes_path_and_the_jar_as_a_file() {
    let fixture = Fixture::new();
    let bin = fixture.scratch.path().join("bin");
    fs::create_dir(&bin).expect("a tool directory");
    let write = |name: &str, text: &str, mode: u32| {
        fs::write(bin.join(name), text).expect("a stand-in");
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(mode)).expect("its mode");
    };
    write("java", "java", 0o755);
    write("tla2tools.jar", "jar", 0o644);
    let path = bin.clone().into_os_string();
    let env = |asked: &str| (asked == "PATH").then(|| path.clone());
    let plan = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &env)
        .expect("a plan");
    let jar = bin
        .join("tla2tools.jar")
        .to_str()
        .expect("a UTF-8 path")
        .to_owned();
    let java = bin.join("java").to_str().expect("a UTF-8 path").to_owned();
    assert_eq!(plan.probes[0].argv[0], java);
    assert_eq!(plan.probes[1].digested(), jar);
    let found = started(&plan, Some(path.clone())).expect("the starts");
    let expected = BTreeMap::from([
        (java.clone(), tree::sha256(b"java")),
        (jar, tree::sha256(b"jar")),
    ]);
    assert_eq!(found, expected);
    write("java", "java", 0o644);
    let detail = started(&plan, Some(path.clone()))
        .expect_err("no executable java")
        .detail;
    assert_eq!(detail, format!("{java} is no executable regular file"));
    let unplanned = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &env)
        .expect("a plan");
    assert_eq!(unplanned.probes[0].argv[0], "java");
    let detail = started(&unplanned, Some(path.clone()))
        .expect_err("no executable java")
        .detail;
    assert_eq!(detail, "no java on PATH");
    let relative =
        |asked: &str| (asked == "PATH").then(|| OsString::from(format!("bin:{}", bin.display())));
    let skipped = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &relative)
        .expect("a plan");
    assert_eq!(
        skipped.probes[1].digested(),
        bin.join("tla2tools.jar").to_str().expect("a UTF-8 path")
    );
    let node = |asked: &str| match asked {
        "JUDGE_NODE" => Some(bin.join("node").into_os_string()),
        _ => None,
    };
    write("node", "node", 0o755);
    let package = fixture.scratch.path().join("npm/node_modules/quint");
    fs::create_dir_all(package.join("dist")).expect("a package");
    fs::write(package.join("package.json"), "{}\n").expect("its manifest");
    let cli = package.join("dist/cli.js");
    fs::write(&cli, "#!/usr/bin/env node\n").expect("the entry");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("its mode");
    std::os::unix::fs::symlink(&cli, bin.join("quint")).expect("the launcher");
    let plan = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &node)
        .expect("a plan");
    let quint = bin.join("quint").to_str().expect("a UTF-8 path").to_owned();
    assert_eq!(plan.probes[1].argv[0], quint);
    assert_eq!(plan.run[0], quint);
    let found = started(&plan, None).expect("the starts on the plan's own PATH");
    assert_eq!(found[&quint], tree::sha256(b"#!/usr/bin/env node\n"));
    let listing = format!(
        "{}  dist/cli.js\n{}  package.json\n",
        tree::sha256(b"#!/usr/bin/env node\n"),
        tree::sha256(b"{}\n")
    );
    assert_eq!(found[quint::INSTALL], tree::sha256(listing.as_bytes()));
    fs::write(&cli, "#!/opt/other/node\n").expect("another interpreter");
    let detail = started(&plan, None)
        .expect_err("another interpreter")
        .detail;
    assert_eq!(
        detail,
        format!("{quint} opens with `#!/opt/other/node`, not `#!/usr/bin/env node`")
    );
    fs::write(&cli, "#!/usr/bin/env node\n").expect("the entry again");
    std::os::unix::fs::symlink(&cli, package.join("dist/linked.js"))
        .expect("a link in the package");
    let detail = started(&plan, None).expect_err("a linked entry").detail;
    assert!(
        detail.ends_with("holds dist/linked.js, a link or no regular file"),
        "{detail}"
    );
}

fn replay_after(
    fixture: &Fixture,
    lane: &Lane,
    id: &str,
    selectors: &str,
    phases: &[Phased],
    change: impl Fn(),
) -> (i32, Value) {
    let plan = fixture.plan(lane, id, selectors, &unset).expect("a plan");
    let dir = fixture.evidence(lane, &plan, id, phases, b"jar");
    change();
    let receipt = fixture.scratch.path().join("receipt.json");
    let tail = [
        "--evidence",
        dir.to_str().expect("a UTF-8 path"),
        "--receipt",
        receipt.to_str().expect("a UTF-8 path"),
    ];
    let code = judge(
        lane,
        &fixture.root,
        fixture.words(id, selectors, &tail),
        &AtomicI32::new(0),
        &unset,
    );
    let key = ledger::json(&receipt).expect("the receipt is written")["key"].clone();
    (code, key)
}

#[test]
fn a_replay_against_another_declaration_or_case_is_refused() {
    let fixture = Fixture::new();
    let selectors = device("ServedWhereWritten");
    let passed = (tlc::tests::SANY_PASSED, "exit 0\n");
    let checked = tlc::tests::checked();
    let phases = tlc_case(passed, (&checked, "", "exit 0\n"));
    let changed = declaration().replace("Identity.tla", "Other.tla");
    let declared = fixture.root.join(tlc::DECLARATION);
    let (code, key) = replay_after(&fixture, &TLC, DEVICE_ROW, &selectors, &phases, || {
        fs::write(&declared, &changed).expect("a changed declaration")
    });
    assert_eq!(code, 2, "{}", detail(&key));
    assert!(
        detail(&key).starts_with("the plan read verification/tlc/expected.json at sha256"),
        "{}",
        detail(&key)
    );
    assert_eq!(key["inputs"], Fixture::inputs(&TLC));
    let fixture = Fixture::new();
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let phases = quint_case((&passed, "", "exit 0\n"));
    let case = fixture.root.join(quint::tests::CASE);
    let (code, key) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || {
            fs::write(
                &case,
                "module keyopsSafety { val safety = true val x = 1 }\n",
            )
            .expect("a changed case")
        },
    );
    assert_eq!(code, 2, "{}", detail(&key));
    assert!(
        detail(&key).starts_with("the plan read verification/statements/keyops-safety.qnt"),
        "{}",
        detail(&key)
    );
}

const JAVA_STAND_IN: &str = r#"#!/bin/sh
case "$1" in
  -version) printf 'openjdk version "21.0.12.1" 2026-08-18 LTS\n' >&2 ;;
  -m) mkdir -p META-INF && printf 'Manifest-Version: 1.0\r\nImplementation-Version: 2.0 2026-10-06\r\n\r\n' > META-INF/MANIFEST.MF ;;
  -cp) case "$PWD" in */tree/tla) ;; *) exit 9 ;; esac
       printf 'Semantic processing of module DeviceMC\n' ;;
  -Xmx4g) case "$PWD" in */tree/tla) ;; *) exit 9 ;; esac
          grep -qx 'INVARIANTS TypeOK ServedWhereWritten' Device.ServedWhereWritten.judge.cfg || exit 8
          printf 'Model checking completed. No error has been found.\n7 states generated, 5 distinct states found, 0 states left on queue.\n' ;;
  *) exit 7 ;;
esac
"#;

fn git(root: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn a_live_tlc_run_judges_the_rewritten_configuration_in_the_copys_models() {
    let fixture = Fixture::new();
    let tla = fixture.root.join("tla");
    fs::create_dir_all(&tla).expect("the models' directory");
    fs::write(tla.join("Device.cfg"), tlc::tests::DEVICE_CFG).expect("the configuration");
    fs::write(tla.join("Device.tla"), "---- MODULE Device ----\n====\n").expect("a model");
    fs::write(
        tla.join("DeviceMC.tla"),
        "---- MODULE DeviceMC ----\n====\n",
    )
    .expect("a model");
    git(&fixture.root, &["init", "--quiet"]);
    git(&fixture.root, &["add", "--all"]);
    let bin = fixture.scratch.path().join("bin");
    fs::create_dir(&bin).expect("a tool directory");
    fs::write(bin.join("java"), JAVA_STAND_IN).expect("a stand-in");
    fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).expect("its mode");
    fs::write(bin.join("tla2tools.jar"), "jar").expect("a jar");
    let path = bin.clone().into_os_string();
    let env = |asked: &str| (asked == "PATH").then(|| path.clone());
    let receipt = fixture.scratch.path().join("receipt.json");
    let selectors = device("ServedWhereWritten");
    let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
    let code = judge(
        &TLC,
        &fixture.root,
        fixture.words(DEVICE_ROW, &selectors, &tail),
        &AtomicI32::new(0),
        &env,
    );
    let key = ledger::json(&receipt).expect("the receipt is written")["key"].clone();
    assert_eq!(code, 0, "{}", detail(&key));
    assert_eq!(
        detail(&key),
        "TLC checked TypeOK and ServedWhereWritten over 5 distinct states"
    );
    assert_eq!(
        key["inputs"][tlc::DECLARATION],
        tree::sha256(declaration().as_bytes())
    );
    assert_eq!(
        key["inputs"]["tla/Device.cfg"],
        tree::sha256(tlc::tests::DEVICE_CFG.as_bytes())
    );
    assert_eq!(key["tool"]["tla2tools"]["sha256"], tree::sha256(b"jar"));
    let evidence = fixture.scratch.path().join("receipt.json.evidence");
    let manifest = evidence.join("jar-manifest.dir").join(tlc::MANIFEST);
    assert!(
        manifest.is_file(),
        "the manifest stands in the probe's own directory"
    );
    assert_eq!(
        fs::read_to_string(tla.join("Device.cfg")).expect("the tree's file"),
        tlc::tests::DEVICE_CFG
    );
    assert!(
        !tla.join("Device.ServedWhereWritten.judge.cfg").exists(),
        "the rewrite stands in the copy alone"
    );
}

#[test]
fn a_jar_path_java_splits_is_refused_before_any_phase_runs() {
    let fixture = Fixture::new();
    let tla = fixture.root.join("tla");
    fs::create_dir_all(&tla).expect("the models' directory");
    fs::write(tla.join("Device.cfg"), tlc::tests::DEVICE_CFG).expect("the configuration");
    fs::write(tla.join("Device.tla"), "---- MODULE Device ----\n====\n").expect("a model");
    fs::write(
        tla.join("DeviceMC.tla"),
        "---- MODULE DeviceMC ----\n====\n",
    )
    .expect("a model");
    git(&fixture.root, &["init", "--quiet"]);
    git(&fixture.root, &["add", "--all"]);
    let bin = fixture.scratch.path().join("bin");
    let split = bin.join("a:b");
    fs::create_dir_all(&split).expect("a tool directory");
    fs::write(bin.join("java"), JAVA_STAND_IN).expect("a stand-in");
    fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).expect("its mode");
    fs::write(split.join("tla2tools.jar"), "jar").expect("a jar");
    let jar = split.join("tla2tools.jar").into_os_string();
    let path = bin.clone().into_os_string();
    let env = |asked: &str| match asked {
        "PATH" => Some(path.clone()),
        "JUDGE_TLA_TOOLS_JAR" => Some(jar.clone()),
        _ => None,
    };
    let selectors = device("ServedWhereWritten");
    let shown = jar.to_str().expect("a UTF-8 path");
    let planned = fixture.plan(&TLC, DEVICE_ROW, &selectors, &env);
    let refused = planned
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert_eq!(
        refused,
        format!("{shown} is no single Java class path entry")
    );
    let receipt = fixture.scratch.path().join("receipt.json");
    let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
    let code = judge(
        &TLC,
        &fixture.root,
        fixture.words(DEVICE_ROW, &selectors, &tail),
        &AtomicI32::new(0),
        &env,
    );
    assert_eq!(code, 2);
    assert!(
        fs::symlink_metadata(&receipt).is_err(),
        "no receipt is written"
    );
    let evidence = fixture.scratch.path().join("receipt.json.evidence");
    assert!(
        fs::symlink_metadata(&evidence).is_err(),
        "no phase's evidence directory or file is written"
    );
}

#[test]
fn a_quint_plan_reads_the_invariants_declaration_and_binds_each_model_it_read() {
    let fixture = Fixture::new();
    let case = fixture.root.join(quint::tests::CASE);
    let plan = |text: &str| {
        fs::write(&case, text).expect("a case");
        fixture.plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &unset)
    };
    let refused = |planned: Judged<Plan>| {
        planned
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default()
    };
    let action = "module keyopsSafety {\n  var x: int\n  action safety = x' = 1\n}\n";
    assert_eq!(
        refused(plan(action)),
        "--invariant safety is declared by action in verification/statements/keyops-safety.qnt, \
         not by val or def alone"
    );
    let sibling =
        "module keyopsSafety {\n  import helper.* from \"./helper\"\n  val safety = true\n}\n";
    assert_eq!(
        refused(plan(sibling)),
        "verification/statements/keyops-safety.qnt imports \"./helper\", which resolves to \
         verification/statements/helper.qnt, not a file quint/<name>.qnt"
    );
    fs::create_dir(fixture.root.join(quint::MODELS)).expect("the models' directory");
    let model = fixture.root.join("quint/keyops.qnt");
    fs::write(&model, "module keyops {}\n").expect("a model");
    let importing = "module keyopsSafety {\n  import keyops.* from \"../../quint/keyops\"\n  val safety = true\n}\n";
    let planned = plan(importing).expect("a plan");
    let digest = |text: &str| tree::sha256(text.as_bytes());
    let read = [
        (quint::tests::CASE.to_owned(), digest(importing)),
        ("quint/keyops.qnt".to_owned(), digest("module keyops {}\n")),
    ];
    assert_eq!(planned.read, read);
    let held = json!({
        quint::tests::CASE: digest(importing),
        "quint/keyops.qnt": digest("module keyops {}\n"),
        quint::LOCK: digest("lock"),
    });
    bound(&planned, &held).expect("the copy holds each file the plan read");
    fs::write(&model, "module keyops {\n  val other = true\n}\n").expect("a changed model");
    let planned = plan(importing).expect("a plan");
    let detail = bound(&planned, &held).expect_err("a changed model").detail;
    assert!(
        detail.starts_with("the plan read quint/keyops.qnt at sha256"),
        "{detail}"
    );
}

fn edited_record(fixture: &Fixture, edit: impl Fn(&mut Value)) {
    let path = fixture.scratch.path().join("evidence/record.json");
    let mut record = ledger::json(&path).expect("the record");
    edit(&mut record);
    fs::write(&path, record.to_string()).expect("the edited record");
}

#[test]
fn a_replay_whose_record_lacks_a_tool_or_install_digest_is_refused() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let quint_phases = quint_case((&passed, "", "exit 0\n"));
    let tlc_phases = tlc_case(
        (tlc::tests::SANY_PASSED, "exit 0\n"),
        (&tlc::tests::checked(), "", "exit 0\n"),
    );
    let cases: [(&Lane, &str, String, &[Phased], &str); 5] = [
        (
            &QUINT,
            KEYOPS_ROW,
            quint::tests::KEYOPS.to_owned(),
            &quint_phases,
            "node",
        ),
        (
            &QUINT,
            KEYOPS_ROW,
            quint::tests::KEYOPS.to_owned(),
            &quint_phases,
            "quint",
        ),
        (
            &QUINT,
            KEYOPS_ROW,
            quint::tests::KEYOPS.to_owned(),
            &quint_phases,
            quint::INSTALL,
        ),
        (
            &TLC,
            DEVICE_ROW,
            device("ServedWhereWritten"),
            &tlc_phases,
            "java",
        ),
        (
            &TLC,
            DEVICE_ROW,
            device("ServedWhereWritten"),
            &tlc_phases,
            "tla2tools.jar",
        ),
    ];
    for (lane, row, selectors, phases, key) in cases {
        for value in [
            None,
            Some(json!("ABC")),
            Some(json!(tree::sha256(b"tool").to_uppercase())),
        ] {
            let fixture = Fixture::new();
            let (code, receipt) = replay_after(&fixture, lane, row, &selectors, phases, || {
                edited_record(&fixture, |record| {
                    let starts = record["starts"].as_object_mut().expect("the starts");
                    match &value {
                        None => {
                            starts.remove(key).expect("a recorded start");
                        }
                        Some(value) => {
                            starts
                                .insert(key.to_owned(), value.clone())
                                .expect("a recorded start");
                        }
                    }
                })
            });
            assert_eq!(code, 2, "{key} {value:?}: {}", detail(&receipt));
            assert_eq!(
                detail(&receipt),
                format!("the evidence records no sha256 of {key}")
            );
        }
        let fixture = Fixture::new();
        let (code, receipt) = replay_after(&fixture, lane, row, &selectors, phases, || {});
        assert_eq!(code, 0, "{}", detail(&receipt));
    }
}

#[test]
fn an_installed_quint_tree_other_than_its_pin_is_drift() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let phases = quint_case((&passed, "", "exit 0\n"));
    let fixture = Fixture::new();
    let other = tree::sha256(b"other");
    let (code, receipt) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || {
            edited_record(&fixture, |record| {
                record["starts"][quint::INSTALL] = json!(other)
            })
        },
    );
    assert_eq!(code, 2, "{}", detail(&receipt));
    let pin = tree::sha256(INSTALL);
    assert_eq!(
        detail(&receipt),
        format!(
            "drift: quint-install is pinned at sha256 {pin}; the installed package's tree holds {other}"
        )
    );
    let fixture = Fixture::new();
    let (code, receipt) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || {},
    );
    assert_eq!(code, 0, "{}", detail(&receipt));
    assert_eq!(
        receipt["tool"][quint::INSTALL],
        json!({"pin": pin, "sha256": pin})
    );
}

#[test]
fn a_bare_tool_beside_a_relative_or_empty_path_entry_is_refused() {
    let fixture = Fixture::new();
    let bin = fixture.scratch.path().join("bin");
    fs::create_dir(&bin).expect("a tool directory");
    fs::write(bin.join("java"), "java").expect("a stand-in");
    fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).expect("its mode");
    let mut plan = fixture
        .plan(&TLC, DEVICE_ROW, &device("ServedWhereWritten"), &unset)
        .expect("a plan with a bare java");
    assert_eq!(plan.probes[0].argv[0], "java");
    let detail = started(&plan, Some(bin.clone().into_os_string()))
        .expect_err("a model tool its plan found nowhere")
        .detail;
    assert_eq!(detail, "no java on PATH");
    plan.located = false;
    for (path, entry) in [
        (format!("tools:{}", bin.display()), "tools"),
        (format!(":{}", bin.display()), ""),
        (format!("{}::/usr/bin", bin.display()), ""),
    ] {
        let detail = started(&plan, Some(OsString::from(&path)))
            .expect_err("a relative entry")
            .detail;
        assert_eq!(
            detail,
            format!(
                "PATH holds the entry `{entry}`, which a phase searches below the copy for java"
            ),
            "{path}"
        );
    }
}

fn live_tlc(java: &str) -> (Fixture, PathBuf, i32, Value) {
    live_tlc_in(Fixture::new(), java)
}

fn live_tlc_in(fixture: Fixture, java: &str) -> (Fixture, PathBuf, i32, Value) {
    let tla = fixture.root.join("tla");
    fs::write(tla.join("Device.tla"), "---- MODULE Device ----\n====\n").expect("a model");
    git(&fixture.root, &["init", "--quiet"]);
    git(&fixture.root, &["add", "--all"]);
    let bin = fixture.scratch.path().join("bin");
    fs::create_dir(&bin).expect("a tool directory");
    fs::write(bin.join("java"), java).expect("a stand-in");
    fs::set_permissions(bin.join("java"), fs::Permissions::from_mode(0o755)).expect("its mode");
    fs::write(bin.join("tla2tools.jar"), "jar").expect("a jar");
    for companion in ["CommunityModules-deps.jar", "CommunityModules.jar"] {
        fs::write(bin.join(companion), "companion").expect("a companion jar");
    }
    let path = bin.clone().into_os_string();
    let env = |asked: &str| (asked == "PATH").then(|| path.clone());
    let receipt = fixture.scratch.path().join("receipt.json");
    let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
    let code = judge(
        &TLC,
        &fixture.root,
        fixture.words(DEVICE_ROW, &device("ServedWhereWritten"), &tail),
        &AtomicI32::new(0),
        &env,
    );
    let key = ledger::json(&receipt).expect("the receipt is written")["key"].clone();
    (fixture, bin, code, key)
}

#[test]
fn a_live_tlc_run_starts_a_staged_copy_of_the_jar_alone() {
    let scratch = fresh();
    let log = scratch.path().join("java.log");
    let recording = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nls \"$(dirname \"$5\")\" >> '{}'\n",
        log.display(),
        log.display()
    );
    let java = JAVA_STAND_IN.replacen("#!/bin/sh\n", &recording, 1);
    let (_fixture, bin, code, key) = live_tlc(&java);
    assert_eq!(code, 0, "{}", detail(&key));
    let logical = bin
        .join("tla2tools.jar")
        .to_str()
        .expect("a UTF-8 path")
        .to_owned();
    let phases = &key["command"]["phases"];
    assert_eq!(phases["build"][2], json!(logical));
    assert_eq!(phases["jar-manifest"][5], json!(logical));
    assert_eq!(key["tool"]["tla2tools"]["sha256"], tree::sha256(b"jar"));
    let started = fs::read_to_string(&log).expect("the stand-in's log");
    let jars: Vec<&str> = started
        .lines()
        .flat_map(str::split_whitespace)
        .filter(|word| word.contains('/') && word.ends_with("tla2tools.jar"))
        .collect();
    assert_eq!(jars.len(), 3, "{started}");
    for jar in jars {
        assert!(jar.ends_with("/artifact-0/tla2tools.jar"), "{started}");
        assert_ne!(jar, logical);
    }
    assert!(!started.contains("CommunityModules"), "{started}");
    let listed: Vec<&str> = started.lines().filter(|line| !line.contains(' ')).collect();
    assert!(listed.contains(&"tla2tools.jar"), "{started}");
}

#[test]
fn a_tool_that_changes_during_the_phases_is_drift() {
    let changing = JAVA_STAND_IN.replacen(
        "  -Xmx4g) ",
        "  -Xmx4g) printf '#\\n' >> \"$0\"\n          ",
        1,
    );
    let (_fixture, bin, code, key) = live_tlc(&changing);
    assert_eq!(code, 2, "{}", detail(&key));
    let java = bin.join("java").display().to_string();
    let before = tree::sha256(changing.as_bytes());
    let after = tree::sha256(format!("{changing}#\n").as_bytes());
    assert_eq!(
        detail(&key),
        format!("drift: {java} held sha256 {before} before the phases and {after} after them")
    );
}

#[test]
fn a_replay_of_tools_that_changed_during_the_phases_or_with_no_end_record_is_refused() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let phases = quint_case((&passed, "", "exit 0\n"));
    let ended = |fixture: &Fixture| fixture.scratch.path().join("evidence/ended.json");
    let fixture = Fixture::new();
    let (code, receipt) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || {
            let path = ended(&fixture);
            let mut end = ledger::json(&path).expect("the end record");
            end["starts"]["node"] = json!(tree::sha256(b"another node"));
            fs::write(&path, end.to_string()).expect("a changed end record");
        },
    );
    assert_eq!(code, 2, "{}", detail(&receipt));
    let (before, after) = (tree::sha256(b"tool"), tree::sha256(b"another node"));
    assert_eq!(
        detail(&receipt),
        format!("drift: node held sha256 {before} before the phases and {after} after them")
    );
    let fixture = Fixture::new();
    let (code, receipt) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || fs::remove_file(ended(&fixture)).expect("the end record removed"),
    );
    assert_eq!(code, 2, "{}", detail(&receipt));
    assert_eq!(
        detail(&receipt),
        "the evidence holds no readable ended.json"
    );
}

#[test]
fn a_replay_with_a_malformed_input_digest_or_a_drifted_jar_is_refused_before_its_probes() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let phases = quint_case((&passed, "", "exit 0\n"));
    let fixture = Fixture::new();
    let (code, receipt) = replay_after(
        &fixture,
        &QUINT,
        KEYOPS_ROW,
        quint::tests::KEYOPS,
        &phases,
        || {
            edited_record(&fixture, |record| {
                record["inputs"][quint::LOCK] = json!("lock")
            })
        },
    );
    assert_eq!(code, 2, "{}", detail(&receipt));
    assert_eq!(
        detail(&receipt),
        format!(
            "the evidence records no sha256 of the input {}",
            quint::LOCK
        )
    );
    let fixture = Fixture::new();
    let selectors = device("ServedWhereWritten");
    let (code, receipt) = replay_after(&fixture, &TLC, DEVICE_ROW, &selectors, &[], || {
        edited_record(&fixture, |record| {
            record["starts"]["tla2tools.jar"] = json!(tree::sha256(b"another jar"))
        })
    });
    assert_eq!(code, 2, "{}", detail(&receipt));
    let declared = tree::sha256(b"jar");
    let held = tree::sha256(b"another jar");
    assert_eq!(
        detail(&receipt),
        format!("drift: tla2tools is declared at sha256 {declared}; its file holds {held}")
    );
}

#[test]
fn a_live_quint_run_whose_launcher_starts_another_interpreter_is_refused_before_any_phase() {
    let fixture = Fixture::new();
    let bin = fixture.scratch.path().join("bin");
    fs::create_dir(&bin).expect("a tool directory");
    fs::write(bin.join("node"), "node").expect("a stand-in");
    fs::set_permissions(bin.join("node"), fs::Permissions::from_mode(0o755)).expect("its mode");
    let package = fixture.scratch.path().join("npm/node_modules/quint");
    fs::create_dir_all(package.join("dist")).expect("a package");
    fs::write(package.join("package.json"), "{}\n").expect("its manifest");
    let cli = package.join("dist/cli.js");
    fs::write(&cli, "#!/usr/bin/env node\n").expect("the entry");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("its mode");
    std::os::unix::fs::symlink(&cli, bin.join("quint")).expect("the launcher");
    let (node, quint) = (
        bin.join("node").into_os_string(),
        bin.join("quint").into_os_string(),
    );
    let env = |asked: &str| match asked {
        "JUDGE_NODE" => Some(node.clone()),
        "JUDGE_QUINT" => Some(quint.clone()),
        _ => None,
    };
    let plan = fixture
        .plan(&QUINT, KEYOPS_ROW, quint::tests::KEYOPS, &env)
        .expect("a plan");
    started(&plan, None).expect("the supported launcher passes every start check");
    fs::write(&cli, "#!/opt/other/node\n").expect("another interpreter");
    let shown = bin.join("quint").display().to_string();
    let refused = started(&plan, None)
        .expect_err("another interpreter")
        .detail;
    assert_eq!(
        refused,
        format!("{shown} opens with `#!/opt/other/node`, not `#!/usr/bin/env node`")
    );
    let receipt = fixture.scratch.path().join("receipt.json");
    let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
    let code = judge(
        &QUINT,
        &fixture.root,
        fixture.words(KEYOPS_ROW, quint::tests::KEYOPS, &tail),
        &AtomicI32::new(0),
        &env,
    );
    assert_eq!(code, 2);
    assert!(
        fs::symlink_metadata(&receipt).is_err(),
        "no receipt is written"
    );
    let evidence = fixture.scratch.path().join("receipt.json.evidence");
    assert!(
        fs::symlink_metadata(&evidence).is_err(),
        "no phase's file is written"
    );
}

#[test]
fn a_live_tlc_run_over_a_tracked_nested_class_is_refused_before_any_phase() {
    let fixture = Fixture::new();
    let overrides = fixture.root.join("tla/tlc2/overrides");
    fs::create_dir_all(&overrides).expect("a package directory");
    fs::write(overrides.join("TLCOverrides.class"), "class").expect("an inert class");
    let (fixture, _, code, key) = live_tlc_in(fixture, JAVA_STAND_IN);
    assert_eq!(code, 2, "{}", detail(&key));
    assert_eq!(
        detail(&key),
        "the copy's tla/tlc2 is a directory, a link, a Java class or jar, or no regular file"
    );
    let evidence = fixture.scratch.path().join("receipt.json.evidence");
    let statuses = fs::read_dir(&evidence)
        .expect("the evidence")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".status"))
        .count();
    assert_eq!(statuses, 0, "no phase ran");
}
