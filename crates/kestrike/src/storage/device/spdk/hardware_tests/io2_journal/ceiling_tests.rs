//! The journal tenure's ceilings over the stand-in for the raw driver's tools, and the start form of the module's root.

use super::super::io2_ceiling::stand_in::{StandIn, tagged_lines};
use super::ceiling::CEILINGS;

/// The five lines stand under the journal's ids in the table's order: the two fill times with the recorded write's 99th percentile, the two hit times with the recorded read's, and the fill rate with the recorded write rate times 273,022 over 274,432, the bodies over the whole blocks of the kind's classes, each figure rounded down.
#[test]
fn the_five_ceilings_print_under_the_journal_s_ids() {
    let ran = StandIn::WHOLE.ran(CEILINGS);
    assert_eq!(ran.exit, 0);
    assert_eq!(
        tagged_lines(&ran.printed, "MEASURE"),
        [
            r#"{"target": "made.fill-latency-p99-journal", "value": 3.883, "low": 3.883, "high": 3.883, "members": {"warm_install_run": 1048576}}"#,
            r#"{"target": "made.fill-latency-p99-journal-capture", "value": 3.883, "low": 3.883, "high": 3.883, "members": {"warm_install_run": 1048576}}"#,
            r#"{"target": "made.hit-latency-p99-journal", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
            r#"{"target": "made.hit-latency-p99-journal-capture", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
            r#"{"target": "made.fill-throughput-journal", "value": 654467933, "low": 645425026, "high": 667640663, "members": {"warm_install_run": 1048576}}"#,
        ]
    );
    assert_eq!(ran.words.len(), 2, "one run of each tool gives the five");
}

/// The start form of the root names the ceilings' two files and nothing else, each by the `mod` line of the compiled root. Over the start commit's tree it takes the root's place, where the module's other files do not build.
#[test]
fn the_start_form_of_the_root_names_the_ceilings_files_as_the_compiled_root_does() {
    let mods = |root: &str| -> Vec<String> {
        let file = syn::parse_file(root).expect("the root parses");
        let named = |item: &syn::Item| match item {
            syn::Item::Mod(item) if item.content.is_none() => {
                let open = matches!(item.vis, syn::Visibility::Restricted(_));
                format!("{}{}", if open { "pub(super) " } else { "" }, item.ident)
            }
            _ => panic!("an item of a root that is no `mod` line"),
        };
        file.items.iter().map(named).collect()
    };
    let start = mods(include_str!("mod.start.rs"));
    assert_eq!(start, ["ceiling", "ceiling_tests"]);
    let compiled = mods(include_str!("mod.rs"));
    assert!(
        start.iter().all(|line| compiled.contains(line)),
        "{compiled:?}"
    );
}
