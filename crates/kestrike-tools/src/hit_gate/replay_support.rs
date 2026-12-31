//! Coverage requires a successful run of the cases as well as a trace that names the recorded rows.

use std::collections::BTreeSet;
use std::io::Write;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use crate::hit_gate::run_support::as_object;
use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::text::Text;

const TRACE: &str = "KESTRIKE_HIT_GATE_REPLAY_TRACE";
const PREFIX: &str = "hit-gate replay row: ";
static TRACING: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os(TRACE).is_some_and(|v| v == "1"));

pub(crate) fn used(file: &str, name: &str) {
    if *TRACING {
        let line = traced(&row_id(file, name));
        let mut err = std::io::stderr().lock();
        err.write_all(line.as_bytes())
            .expect("the replay trace is written");
    }
}

fn traced(row: &str) -> String {
    format!("\n{PREFIX}{row}\n")
}

fn rows(trace: &str) -> Rows {
    trace
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .map(str::to_owned)
        .collect()
}

type Rows = BTreeSet<String>;

fn row_id(file: &str, name: &str) -> String {
    json::text(&Value::Array(vec![
        Value::String(Text::from(file)),
        Value::String(Text::from(name)),
    ]))
}

fn expected(file: &str, fixture: &str, header: &str) -> Rows {
    let fixture = json::parse_unique(fixture).expect("a recording has unique keys");
    let doc = as_object(&fixture);
    let actual = doc.get("recorded").expect("a recording has provenance");
    assert_eq!(
        hexdigest(json::text(actual).as_bytes()),
        header,
        "{file}: recorded provenance"
    );
    let rows: &Object = as_object(doc.get("rows").expect("the case table is present"));
    assert!(!rows.is_empty(), "{file}: the recording has no rows");
    rows.iter()
        .map(|(key, _)| row_id(file, key.to_str().expect("a row name is UTF-8")))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Coverage {
    Empty,
    Different { unreplayed: Rows, unrecorded: Rows },
}

fn coverage(expected: &Rows, executed: &Rows) -> Result<(), Coverage> {
    if executed.is_empty() {
        return Err(Coverage::Empty);
    }
    if expected != executed {
        return Err(Coverage::Different {
            unreplayed: expected.difference(executed).cloned().collect(),
            unrecorded: executed.difference(expected).cloned().collect(),
        });
    }
    Ok(())
}

#[test]
fn a_row_traced_inside_another_thread_s_line_is_read_whole() {
    let row = row_id("read", "fifo");
    let trace = format!(
        "thread 'other' panicked at {}src/lib.rs:1:1:\n",
        traced(&row)
    );
    assert_eq!(rows(&trace), Rows::from([row]));
}

#[test]
fn every_recorded_seam_row_is_used() {
    let expected: Rows = [
        expected(
            "command",
            include_str!("command_recorded.json"),
            "60b4422f9847a6eae950fd10f3e936985fb45018e7feb95ab81ffe5a1f7f95d1",
        ),
        expected(
            "arguments through command",
            include_str!("command_args_recorded.json"),
            "4ab40d49faa2af1e57e40e9eac94e1b893cb9064888edba9d261bb73cb9c4921",
        ),
        expected(
            "credit through command",
            include_str!("command_credit_recorded.json"),
            "67cd9c87615571189e5f1f3558b8f5b4ea6659522826a99eacd19963e2c13596",
        ),
        expected(
            "depth through command",
            include_str!("command_depth_recorded.json"),
            "09dd2deddbc5be7e2453990ad0540f234f8b2060932fb9ad3e0a3a62fb5027a4",
        ),
        expected(
            "number through command",
            include_str!("command_number_recorded.json"),
            "ed3bb1b65df660aba0d8ed6c8992bcb6b88457e3d5cb945f313ffd6f9b37cff1",
        ),
        expected(
            "evidence depth through command",
            include_str!("command_evidence_depth_recorded.json"),
            "85f829860daaf46e0f95f85aa43f7846e9be85b36920c87ebbb0dd4867283b22",
        ),
        expected(
            "evidence number through command",
            include_str!("command_evidence_number_recorded.json"),
            "72d762186b64dc9193df49d9d0f2bd1dbd3fd8a5bd9c669c8b1de2c210e81a6c",
        ),
        expected(
            "rules through command",
            include_str!("command_rules_recorded.json"),
            "b30b6fd16a38a482f051cb81548d2968fbfc6f42331738b788c4a80d36ed6dfa",
        ),
        expected(
            "safety through command",
            include_str!("command_safety_recorded.json"),
            "e124e5074652bdc8604f90f6caa32125fc4c5a3216d15d4045df57f5157d95f6",
        ),
        expected(
            "qualification through command",
            include_str!("command_qualification_recorded.json"),
            "38a6ac1eeb3f8a8c74400c7b9ccdc27245546fa16c02c60bff7d6ba66719999a",
        ),
        expected(
            "read",
            include_str!("read_guard_recorded.json"),
            "4254d5d9103fd9b4dc5dbfdb6563e6e510760cfb15151257f2999af3544ca069",
        ),
        expected(
            "tree",
            include_str!("tree_recorded.json"),
            "7e4cb1f6a121a3cd7ffd1cd99f3e1f4203f318f7934beea40598afab236b6b62",
        ),
        expected(
            "write",
            include_str!("write_recorded.json"),
            "7e31fe067d5a45315844188b856d925c4b4286da0513bbbfe488827b15320793",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let exe = std::env::current_exe().expect("the test executable has a path");
    let mut child = Command::new(exe);
    child
        .args([
            "hit_gate::command::tests::",
            "hit_gate::read::tests::the_read_guards_return_the_recorded_bytes_or_named_refusal",
            "hit_gate::read::tests::a_failed_close_returns_reference_bytes_and_faults_in_rust",
            "hit_gate::tree::tests::",
            "hit_gate::write::tests::",
            "--nocapture",
        ])
        .env(TRACE, "1");
    let output = crate::restart::bounded(child, Duration::from_secs(1800));
    let err = String::from_utf8(output.stderr).expect("the replay trace is UTF-8");
    assert!(
        output.status.success(),
        "{}\n{err}",
        String::from_utf8_lossy(&output.stdout)
    );
    let executed = rows(&err);
    assert_eq!(coverage(&expected, &executed), Ok(()));
    for refusal in [
        row_id("command", "equal revisions"),
        row_id("rules through command", "p99-only"),
        row_id("read", "fifo"),
        row_id("tree", "linked"),
        row_id("write", "parent_link"),
    ] {
        let mut missing_record = expected.clone();
        assert!(missing_record.remove(&refusal));
        assert_eq!(
            coverage(&missing_record, &executed),
            Err(Coverage::Different {
                unreplayed: Rows::new(),
                unrecorded: Rows::from([refusal.clone()]),
            })
        );
        let mut missing_execution = executed.clone();
        assert!(missing_execution.remove(&refusal));
        assert_eq!(
            coverage(&expected, &missing_execution),
            Err(Coverage::Different {
                unreplayed: Rows::from([refusal]),
                unrecorded: Rows::new(),
            })
        );
    }
    assert_eq!(coverage(&expected, &Rows::new()), Err(Coverage::Empty));
}
