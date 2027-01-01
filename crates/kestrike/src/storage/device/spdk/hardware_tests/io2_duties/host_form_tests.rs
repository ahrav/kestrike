//! The two forms of the calls that differ between the trees.

use super::super::io2::tenure_tests::form_functions;

/// A function that one form lacks, repeats, orders otherwise or gives another signature, and a `cfg` in either form,
/// fails here ahead of the build of the start tree.
#[test]
fn the_two_forms_of_the_host_s_calls_hold_one_set_of_functions_with_one_signature_each() {
    let [compiled, start] = [
        include_str!("host_form.rs"),
        include_str!("host_form.start.rs"),
    ]
    .map(|form| form_functions(form).unwrap_or_else(|why| panic!("{why}")));
    assert_eq!(compiled, start);
    let names: Vec<&str> = compiled.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "lane",
            "host",
            "volume_on",
            "handover",
            "gated",
            "released",
            "watermarks",
            "owe",
            "attachment",
            "bound_writes",
            "write_room",
            "check_threads",
            "end_checks",
            "rest",
            "endpoint",
            "fragment",
            "hit_end",
            "mismatched",
            "stray"
        ]
    );
}
