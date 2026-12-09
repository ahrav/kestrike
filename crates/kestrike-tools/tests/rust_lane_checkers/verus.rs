use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use super::{made, member, refuse_evidence_aliases, string, written};
use crate::rust_lane::Lane;

fn receipt_with_log(lane: &Lane) -> Value {
    let receipt =
        json::parse_unique(&lane.read("evidence/receipt.json")).expect("Verus receipt JSON");
    let recorded = member(member(&receipt, "inputs"), "verus.txt");
    assert_eq!(
        string(recorded),
        hexdigest(&lane.bytes(&lane.path("evidence/verus.txt")))
    );
    receipt
}

#[test]
fn verus_receipt_and_log_require_regular_artifacts_in_the_held_tree() {
    let lane = Lane::new();
    made(&lane.path("evidence"));
    let log = b"verification results:: 19 verified, 0 errors\n";
    let receipt = format!("{{\"inputs\":{{\"verus.txt\":\"{}\"}}}}\n", hexdigest(log));
    let files = [
        ("evidence/receipt.json", receipt.as_bytes()),
        ("evidence/verus.txt", log.as_slice()),
    ];
    for (name, bytes) in files {
        written(&lane.path(name), bytes);
    }
    for (name, bytes) in files {
        refuse_evidence_aliases(&lane, name, bytes, || {
            receipt_with_log(&lane);
        });
    }
}
