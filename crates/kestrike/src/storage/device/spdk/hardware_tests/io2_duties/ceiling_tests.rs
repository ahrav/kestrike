//! The measure's two ceilings over the stand-in for the raw driver's tools, whose kind is `made`, and the ignored case beside the kind `io2`'s.

use super::super::io2_ceiling::stand_in::{StandIn, tagged_lines};
use super::ceiling::CEILINGS;

/// The hit row's line holds the recorded read's 99th percentile and the fill row's the recorded write's, each as one whole line: a time as the driver prints it, with the member of the stand-in's install run of 1,048,576 bytes and the closing brace of its object. The recording holds the two apart, 2.146 and 3.883, so a table that gives the fill row a read figure prints no such line, and a line that is cut short ahead of its last brace is no such line either.
#[test]
fn the_hit_row_takes_the_raw_read_and_the_fill_row_the_raw_write() {
    let ran = StandIn::WHOLE.ran(CEILINGS);
    let lines = tagged_lines(&ran.printed, "MEASURE");
    let line = |row: &str, figure: &str| {
        format!(
            r#"{{"target": "made.{row}", "value": {figure}, "low": {figure}, "high": {figure}, "members": {{"warm_install_run": 1048576}}}}"#
        )
    };
    assert_eq!(
        lines,
        [
            line("hit-latency-p99-duties-capture", "2.146"),
            line("fill-latency-p99-duties-capture", "3.883"),
        ]
    );
}

/// A whole run prints two measure lines, the first under the hit row's id and the second under the fill row's, so no measure line stands under a sealed id of the kind. Each line is read as one JSON object and its id taken from that object's `target`, so a line that no reader of measures can take is no line of a row. The driver prints its `RECORD` behind them.
#[test]
fn no_line_stands_under_another_id_than_the_two_rows() {
    let ran = StandIn::WHOLE.ran(CEILINGS);
    assert_eq!(ran.exit, 0);
    let lines = tagged_lines(&ran.printed, "MEASURE");
    let target = |line: &&str| -> Option<String> {
        let measure: serde_json::Value = serde_json::from_str(line).ok()?;
        Some(measure.as_object()?.get("target")?.as_str()?.to_owned())
    };
    let targets: Vec<_> = lines.iter().map(target).collect();
    assert_eq!(
        targets,
        [
            Some("made.hit-latency-p99-duties-capture".to_owned()),
            Some("made.fill-latency-p99-duties-capture".to_owned()),
        ],
        "{lines:?}"
    );
}

/// The ignored case has the signature and the statements of the kind `io2`'s own, token for token but for the duties' table that it hands to the driver, and it is a test that is ignored. No run of it is made here.
#[test]
fn the_ignored_case_is_the_kind_s_with_the_duties_table() {
    use syn::spanned::Spanned;
    let tokens = |text: &str| -> String {
        let tokens: proc_macro2::TokenStream = text.parse().expect("the text tokenizes");
        tokens.to_string()
    };
    let case = |source: &str| -> (Vec<String>, String) {
        let file = syn::parse_file(source).expect("the source parses");
        let found = file.items.iter().find_map(|item| match item {
            syn::Item::Fn(item) if item.sig.ident == "characterize" => Some(item),
            _ => None,
        });
        let found = found.expect("the case");
        let attributes = found.attrs.iter().filter_map(|of| of.path().get_ident());
        assert!(matches!(found.vis, syn::Visibility::Inherited), "private");
        let from = found.sig.span().byte_range().start;
        let text = tokens(&source[from..found.block.span().byte_range().end]);
        (attributes.map(ToString::to_string).collect(), text)
    };
    let (kind, text) = case(include_str!("../io2/characterize.rs"));
    let call = "|| characterized(&|name| std::env::var_os(name))";
    let handed = "|| { characterized(CEILINGS, &|name| std::env::var_os(name)) }";
    assert!(text.contains(&tokens(call)), "premise: {text}");
    let handed = text.replacen(&tokens(call), &tokens(handed), 1);
    assert_eq!(case(include_str!("ceiling.rs")), (kind.clone(), handed));
    assert_eq!(kind, ["doc", "test", "ignore"]);
}
