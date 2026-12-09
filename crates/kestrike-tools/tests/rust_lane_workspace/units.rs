use regex::Regex;

use crate::rust_lane_deadline::lane_script;
use crate::rust_lane_workflows::workflow::read;

fn counts<'a>(pattern: &str, source: &'a str) -> Vec<&'a str> {
    Regex::new(pattern)
        .unwrap()
        .captures_iter(source)
        .map(|capture| capture.get(1).unwrap().as_str())
        .collect()
}

#[test]
fn every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count() {
    let script = lane_script();
    let lane = counts(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$", &script);
    assert_eq!(lane.len(), 1, "{lane:?}");
    for (path, pattern) in [
        (
            "crates/kestrike-tools/src/scan_tag_compare/run.rs",
            "(?m)^pub const CODEGEN_UNITS: &str = \"(\\d+)\";$",
        ),
        (
            "scripts/reproduce-test.py",
            "(?m)^LIBRARY_TEST_UNITS = \"(\\d+)\"$",
        ),
        (
            "crates/kestrike-tools/src/tools/weaken_orderings/pins.rs",
            "(?m)^pub\\(super\\) const LIBRARY_TEST_UNITS: &str = \"(\\d+)\";$",
        ),
    ] {
        assert_eq!(counts(pattern, &read(path)), lane, "{path}");
    }
    assert_eq!(
        [kestrike_tools::test_run::LIBRARY_TEST_UNITS],
        lane.as_slice()
    );
    let functions = Regex::new(r"(?ms)^(\w+)\(\) \{\n(.*?)^\}$").unwrap();
    let release = Regex::new(r"\s--release\s").unwrap();
    let codegen =
        Regex::new("CARGO_PROFILE_RELEASE_CODEGEN_UNITS=\"?\\$LIBRARY_TEST_UNITS\\b").unwrap();
    let mut releasing = Vec::new();
    for function in functions.captures_iter(&script) {
        if release.is_match(&function[2]) {
            let name = function.get(1).unwrap().as_str();
            assert!(
                codegen.is_match(&function[2]),
                "{name} sets the codegen count"
            );
            releasing.push(name);
        }
    }
    releasing.sort_unstable();
    assert_eq!(releasing, ["campaign_fuzz", "loom", "tag_compare"]);
}
