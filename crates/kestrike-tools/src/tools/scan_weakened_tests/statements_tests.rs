use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::asserted;
use crate::json::{self, Value};

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn document(path: &str) -> Value {
    let text = fs::read_to_string(checkout().join(path)).expect("the committed file reads");
    json::parse(&text).expect("the committed file is JSON")
}

fn object(value: &Value) -> &json::Object {
    let Value::Object(object) = value else {
        panic!("{value:?} is no object")
    };
    object
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("the directory is listed") {
        let path = entry.expect("the entry reads").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|kind| kind == "rs") {
            found.push(path);
        }
    }
}

/// Harnesses that the scan scores at zero, under the reason. The declaration counts a control's covers.
/// The scan does not see one of these lose its statement. They are not all the harnesses that state covers
/// alone: the two planted takes of `net/driver/table_kani.rs` score by a word, a method's name that an
/// asserting function of that file has as well.
#[rustfmt::skip]
const UNASSERTING: [(&str, &[&str]); 1] = [("a control: its covers alone state that the planted rule differs", &[
    "failover::loss_kani::verification::each_planted_judgment_of_a_named_shard_differs_from_the_rule",
    "failover::serving::record_window_kani::verification::each_planted_window_differs_from_the_reference",
    "failover::serving::report_window_kani::verification::each_planted_report_window_differs_from_the_reference",
    "failover::serving_kani::verification::each_planted_gate_differs_from_the_reference",
    "failover::standbys::population_kani::verification::the_pending_count_of_a_role_only_standby_credit_differs_from_the_reference",
    "failover::standbys::population_kani::verification::the_pending_count_of_an_inverted_standby_role_differs_from_the_reference",
    "failover::withhold::mark_kani::verification::each_planted_mark_differs_from_the_reference",
    "geometry_kani::verification::a_planted_unit_of_2048_bytes_admits_a_chunk_length_the_proof_refuses",
    "geometry_kani::verification::each_planted_fragment_rule_leaves_the_transfer_untiled",
    "geometry_kani::verification::each_planted_reading_of_the_limits_breaks_the_admission_rule",
    "host::fallback_kani::verification::each_planted_account_differs_from_the_reference",
    "storage::recovery::checkpoint::verification::a_planted_charge_of_the_quotient_alone_misses_a_window",
    "storage::recovery::sector_kani::verification::a_planted_stamp_over_sector_0_changes_a_byte_outside_the_tags",
    "storage::recovery::sector_kani::verification::each_planted_reading_of_the_stamp_predicate_admits_a_landing_the_reference_refuses",
    "storage::volume::activation::header_kani::verification::a_planted_decoder_that_skips_the_session_word_takes_a_header_the_comparison_refuses",
    "storage::volume::activation::tail_kani::verification::a_planted_scan_that_starts_one_byte_late_passes_a_tail_the_fold_finds_dirty",
])];

/// The names come from the lanes' own lists: the cases of the inventory's `loom` map, and the harnesses and
/// the band checks of the Kani declaration. Each stands in a function that the scan reads as a proof's and
/// that asserts, so the scan sees each of them lose its statement. [`UNASSERTING`] names the others.
#[test]
fn each_loom_case_and_each_kani_harness_of_the_checkout_is_read_with_its_assertions() {
    let (inventory, declared) = (
        document("scripts/test-inventory.json"),
        document("verification/kani/expected.json"),
    );
    let mut named: BTreeSet<String> = BTreeSet::new();
    for (_, module) in object(object(&inventory).get("loom").expect("the Loom map")).iter() {
        let Some(Value::Array(tests)) = object(module).get("tests") else {
            panic!("the module lists its tests")
        };
        named.extend(tests.iter().map(|test| match test {
            Value::String(test) => test.to_string(),
            other => panic!("{other:?} is no name"),
        }));
    }
    let singles = object(object(&declared).get("singles").expect("the singles"));
    named.extend(singles.iter().map(|(name, _)| name.to_string()));
    for (_, family) in object(object(&declared).get("families").expect("the families")).iter() {
        match object(family).get("check") {
            Some(Value::String(check)) => named.insert(check.to_string()),
            other => panic!("{other:?} is no check"),
        };
    }
    let mut read = BTreeSet::new();
    let mut paths = Vec::new();
    for package in ["kestrike", "kept-threads"] {
        sources(
            &checkout().join("crates").join(package).join("src"),
            &mut paths,
        );
    }
    for path in paths {
        let text = fs::read_to_string(&path).expect("the source reads");
        if text.contains("kani") || text.contains("loom") {
            let proofs = asserted("crates/a/src/a.rs", &text)
                .into_iter()
                .filter(|stated| stated.proof && stated.count > 0);
            read.extend(proofs.map(|stated| super::last(&stated.name).to_owned()));
        }
    }
    let unread: BTreeSet<&str> = named
        .iter()
        .map(String::as_str)
        .filter(|name| !read.contains(super::last(name)))
        .collect();
    assert!(named.len() > 200, "{}", named.len());
    let stated: BTreeSet<&str> = UNASSERTING
        .iter()
        .flat_map(|(_, names)| *names)
        .copied()
        .collect();
    assert_eq!(
        unread, stated,
        "the scan reads no assertion in a proof on the left alone: give it one that the scan reads, or name \
         it in UNASSERTING with its reason; one on the right alone asserts, so take it out"
    );
}
