//! The holders that answer for a test to a record of another job than `workspace`, read
//! from the lists that [`Required::read`] keeps: each gain by its crate, its target and its
//! position among several holders.

use super::{Required, Resolved};
use crate::json::{self, Text};

/// Four holders in the inventory's order: `alpha` of the crate `alpha`, the `workspace`
/// holder `kernel` and the holder `unit` behind it in the crate `kernel`, and `held` of the
/// crate `tools` behind both. The committed list of `cases` of `tools` holds `x::taken`,
/// which the `workspace` job cites: the `workspace` holder loses the test to that list. The
/// holders `unit` and `held` each list the test, and each one's own job cites it.
const INVENTORY: &str = r#"{"ordinary": {
  "alpha": {"required": {"alpha": {"catalog": "first", "tests": ["a::own"]}}},
  "kernel": {"required": {
    "kernel": {"catalog": "workspace", "tests": ["k::own"]},
    "unit": {"catalog": "other", "tests": ["u::own", "x::taken"]}}},
  "tools": {"required": {
    "cases": {"tests": ["x::taken"]},
    "held": {"catalog": "third", "tests": ["x::taken", "t::own"]}}}}}"#;

fn record(job: &str, tests: &[&str]) -> String {
    let tests: Vec<String> = tests.iter().map(|test| format!("\"{test}\"")).collect();
    format!(
        r#"{{"id": "{job}", "property": "p", "transition": "t", "invariant": "i", "job": "{job}",
            "tests": [{}], "controls": [], "reference": "r"}}"#,
        tests.join(", ")
    )
}

/// A test that a list of another crate took from the `workspace` holder stands back in
/// that holder's list, at that holder's place among the holders, for a record of every
/// other job. The holder behind it in its own crate gained the test by that loss alone
/// and answers for it no longer; a holder of another crate that lists the test gained
/// nothing by it and keeps it, behind the `workspace` holder. So the holders of the test
/// are the `workspace` holder and then the other crate's, each by its crate and target,
/// and every other test stays with the one holder that lists it.
#[test]
fn a_gain_stands_at_its_holder_s_place_among_several_holders() {
    let inventory = json::parse(INVENTORY).unwrap();
    let records = [
        record("first", &["a::own"]),
        record("workspace", &["k::own", "x::taken"]),
        record("other", &["u::own", "x::taken"]),
        record("third", &["x::taken", "t::own"]),
    ];
    let catalog = format!(r#"{{"records": [{}]}}"#, records.join(", "));
    let catalog = json::parse(&catalog).unwrap();
    let required = Required::read(&inventory, &catalog, &[], "kernel").unwrap();
    let held = |test: &str| -> Vec<String> {
        let places = required.held.get(&Text::from(test));
        let places = places.map_or(&[][..], Vec::as_slice);
        places
            .iter()
            .map(|place| place.shown().to_string())
            .collect()
    };
    assert_eq!(
        held("x::taken"),
        ["kernel of crate kernel", "held of crate tools"]
    );
    assert_eq!(held("k::own"), ["kernel of crate kernel"]);
    assert_eq!(held("u::own"), ["unit of crate kernel"]);
    assert_eq!(held("t::own"), ["held of crate tools"]);
    assert_eq!(held("a::own"), ["alpha of crate alpha"]);
    let resolved = |job: &str| {
        let taken = Text::from("x::taken");
        match required.resolved(&taken, &Text::from(job), None) {
            Resolved::Holder(place) => format!("the holder {}", place.shown()),
            Resolved::Target(place) => format!("the target {}", place.shown()),
            other => format!("{other:?}"),
        }
    };
    assert_eq!(resolved("workspace"), "the target cases of crate tools");
    assert_eq!(resolved("other"), "the holder kernel of crate kernel");
    assert_eq!(resolved("third"), "the holder held of crate tools");
    assert_eq!(resolved("first"), "the holder held of crate tools");
    assert_eq!(resolved("elsewhere"), "the holder held of crate tools");
}
