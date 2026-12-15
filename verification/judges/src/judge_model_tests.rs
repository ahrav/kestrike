use std::fs;

use super::*;
use crate::lanes::{QUINT, TLC};
use crate::phase::tests::{Scratch, fresh};
use crate::{quint, tlc};

const DEVICE_ROW: &str = "sample-device";
const KEYOPS_ROW: &str = "sample-keyops";

fn split(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn device(invariant: &str) -> String {
    format!("--model tla/DeviceMC.tla --config tla/Device.cfg --invariant {invariant}")
}

fn row(lane: &str, id: &str, selectors: &str) -> Value {
    json!({
        "id": id,
        "judge": format!("verification/judges/{lane}-judge {id} {selectors}"),
        "mutant": {"path": "tla/Device.tla", "old": "a", "new": "b"},
        "status": "open",
    })
}

struct Fixture {
    scratch: Scratch,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let scratch = fresh();
        let root = scratch.path().join("root");
        for dir in ["verification/tlc", "verification/statements"] {
            fs::create_dir_all(root.join(dir)).expect("the root");
        }
        let root = root.canonicalize().expect("the root's canonical path");
        let rows = json!([
            row("tlc", DEVICE_ROW, &device("ServedWhereWritten")),
            row("tlc", "typeok", &device("TypeOK")),
            row("tlc", "identity-operator", &device("ExactBinding")),
            row("quint", KEYOPS_ROW, quint::tests::KEYOPS),
            row(
                "quint",
                "outside",
                &quint::tests::KEYOPS.replace(quint::tests::CASE, "quint/keyops.qnt")
            ),
        ]);
        let ledger = json!({"schema": 1, "system": "kestrike", "rows": rows, "excluded": []});
        fs::write(root.join(LEDGER), ledger.to_string()).expect("the ledger");
        let project = "system: kestrike\ntools:\n  - java 21.0.12.1\n  - tla2tools 2.0 2026-10-06\n  \
                       - node 24.22.3\n  - quint 0.33.0\n";
        fs::write(root.join(PROJECT), project).expect("the project");
        let declaration = json!({
            "jar": {"sha256": tree::sha256(b"jar")},
            "models": {
                "Device.tla": ["ServedWhereWritten", "ReplacementIsNewGeneration", "SupersededNeverServed"],
                "Identity.tla": ["ExactBinding"],
            },
        });
        fs::write(root.join(tlc::DECLARATION), declaration.to_string()).expect("the declaration");
        fs::write(root.join(quint::tests::CASE), "module keyopsSafety {}\n").expect("the case");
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

    fn plan(&self, lane: &Lane, id: &str, selectors: &str) -> Plan {
        let parsed = words::parse(
            lane.selectors,
            self.words(id, selectors, &["--receipt", "r"]),
        );
        (lane.plan)(&parsed.expect("the words parse").selected, &self.root).expect("a plan")
    }

    fn evidence(&self, plan: &Plan, id: &str, phases: &[Phased], jar: &[u8]) -> PathBuf {
        let dir = self.scratch.path().join("evidence");
        fs::create_dir(&dir).expect("the evidence directory");
        let mut starts = serde_json::Map::new();
        for probe in &plan.probes {
            starts.insert(probe.argv[0].clone(), json!(tree::sha256(b"tool")));
        }
        for probe in plan.probes.iter().filter(|probe| probe.file.is_some()) {
            starts.insert(probe.start().to_owned(), json!(tree::sha256(jar)));
        }
        let record = json!({
            "row": id,
            "mode": "live",
            "command": plan.command(),
            "inputs": {"tla/Device.tla": tree::sha256(b"model")},
            "starts": starts,
        });
        fs::write(dir.join("record.json"), record.to_string()).expect("the record");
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
        let plan = self.plan(lane, id, selectors);
        let dir = self.evidence(&plan, id, phases, jar);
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

fn detail(key: &Value) -> &str {
    key["detail"].as_str().unwrap_or_default()
}

#[test]
fn the_tlc_lane_decides_each_recorded_case() {
    let selectors = device("ServedWhereWritten");
    let passed = (tlc::tests::SANY_PASSED, "exit 0\n");
    let (checked, violated) = (tlc::tests::checked(), tlc::tests::violated());
    let (starved, starved_err) = tlc::tests::starved();
    let empty = checked.replace("2410133 states generated, 514544", "0 states generated, 0");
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
            "over 0 distinct states",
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
            "no verdict line",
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
    ];
    for (case, phases, code, shown) in cases {
        let fixture = Fixture::new();
        let (got, key) = fixture.replayed(&TLC, DEVICE_ROW, &selectors, &phases, b"jar");
        assert_eq!(got, code, "{case}: {}", detail(&key));
        assert!(detail(&key).contains(shown), "{case}: {}", detail(&key));
        assert_eq!(key["inputs"]["tla/Device.tla"], tree::sha256(b"model"));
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
    let cases = [
        (
            tlc_probes(&older, tlc::tests::MANIFEST_TEXT),
            b"jar".as_slice(),
            "drift: java is pinned at 21.0.12.1",
        ),
        (
            tlc_probes(tlc::tests::JAVA, &later),
            b"jar".as_slice(),
            "drift: tla2tools is pinned at 2.0 2026-10-06",
        ),
        (
            tlc_probes(tlc::tests::JAVA, tlc::tests::MANIFEST_TEXT),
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

fn quint_case(run: (&str, &str, &str)) -> Vec<Phased> {
    vec![
        phased("node-version", "v24.22.3\n", "", "exit 0\n"),
        phased("quint-version", "0.33.0\n", "", "exit 0\n"),
        phased("run", run.0, run.1, run.2),
    ]
}

#[test]
fn the_quint_lane_decides_each_recorded_case() {
    let passed = format!("{}{}", quint::tests::EXAMPLE, quint::tests::PASSED_RUN);
    let short = passed.replace("out of 20 explored", "out of 19 explored");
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
            "explored 19 traces of 20",
        ),
        (
            "type error",
            quint_case(("", quint::tests::TYPE_ERROR, "exit 1\n")),
            2,
            "parse or type error",
        ),
        (
            "unparsed",
            quint_case(("garbage\n", "", "exit 0\n")),
            2,
            "no verdict line",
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
            "ExactBinding is no Safety conjunct",
        ),
        (
            &QUINT,
            "outside",
            quint::tests::KEYOPS.replace(quint::tests::CASE, "quint/keyops.qnt"),
            "--case quint/keyops.qnt is not a file verification/statements/<name>.qnt",
        ),
    ];
    for (lane, id, selectors, reason) in cases {
        let fixture = Fixture::new();
        let receipt = fixture.scratch.path().join("receipt.json");
        let tail = ["--receipt", receipt.to_str().expect("a UTF-8 path")];
        let code = judge(
            lane,
            &fixture.root,
            fixture.words(id, &selectors, &tail),
            &AtomicI32::new(0),
        );
        assert_eq!(code, 2, "{id}");
        assert!(!receipt.exists(), "{id} wrote a receipt");
        let parsed = words::parse(lane.selectors, fixture.words(id, &selectors, &tail));
        let refused = (lane.plan)(&parsed.expect("the words parse").selected, &fixture.root);
        let found = refused
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default();
        assert!(found.contains(reason), "{found}");
    }
}
