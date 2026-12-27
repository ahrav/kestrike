//! The journal tenure's ceilings over the stand-in for the raw driver's tools, the ignored case beside the kind `io2`'s, and the start form of the module's root.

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

/// The ignored case runs what the kind `io2`'s own does, statement for statement, with the journal's table handed to the driver, and it is a test that is ignored. No run of it is made here.
#[test]
fn the_ignored_case_is_the_kind_s_with_the_journal_s_table() {
    use syn::spanned::Spanned;
    let case = |source: &str| -> (Vec<String>, String) {
        let file = syn::parse_file(source).expect("the source parses");
        let found = file.items.iter().find_map(|item| match item {
            syn::Item::Fn(item) if item.sig.ident == "characterize" => Some(item),
            _ => None,
        });
        let found = found.expect("the case");
        let attributes = found.attrs.iter().filter_map(|of| of.path().get_ident());
        let body = &source[found.block.span().byte_range()];
        let body: String = body.split_whitespace().collect();
        (attributes.map(ToString::to_string).collect(), body)
    };
    let (kind, body) = case(include_str!("../io2/characterize.rs"));
    let handed = body.replacen("characterized(", "characterized(CEILINGS,", 1);
    let handed = handed.replacen("queued(||", "queued(||{", 1);
    let handed = handed.replacen("var_os(name))", "var_os(name))}", 1);
    assert_eq!(case(include_str!("ceiling.rs")), (kind.clone(), handed));
    assert_eq!(kind, ["doc", "test", "ignore"]);
}

/// The start form of the root holds the `mod` lines of the ceilings' two files and nothing else but comments, and each stands in the compiled root, which gives no module another path. Over the start commit's tree it takes the root's place, where the module's other files do not build.
#[test]
fn the_start_form_of_the_root_names_the_ceilings_files_as_the_compiled_root_does() {
    let code = |root: &'static str| -> Vec<&'static str> {
        let lines = root.lines().map(str::trim);
        lines
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .collect()
    };
    let start = code(include_str!("mod.start.rs"));
    assert_eq!(start, ["mod ceiling;", "mod ceiling_tests;"]);
    let compiled = code(include_str!("mod.rs"));
    assert!(
        start.iter().all(|line| compiled.contains(line)),
        "{compiled:?}"
    );
    let attribute = compiled.iter().find(|line| line.starts_with('#'));
    assert_eq!(attribute, None, "an attribute can give a file another path");
}
