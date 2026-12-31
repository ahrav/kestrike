//! The measure's two ceilings over the stand-in for the raw driver's tools, whose kind is `made`, and the ignored case beside the kind `io2`'s.

use super::super::io2_ceiling::stand_in::{StandIn, tagged_lines};
use super::ceiling::CEILINGS;

/// The hit row's line holds the recorded read's 99th percentile and the fill row's the recorded write's. The recording holds the two apart, 2.146 and 3.883, so a table that gives the fill row a read figure prints no such line.
#[test]
fn the_hit_row_takes_the_raw_read_and_the_fill_row_the_raw_write() {
    let ran = StandIn::WHOLE.ran(CEILINGS);
    let lines = tagged_lines(&ran.printed, "MEASURE");
    for (row, figure) in [
        ("hit-latency-p99-duties-capture", "2.146"),
        ("fill-latency-p99-duties-capture", "3.883"),
    ] {
        let line = format!(
            r#"{{"target": "made.{row}", "value": {figure}, "low": {figure}, "high": {figure}, "#
        );
        let held = lines.iter().any(|printed| printed.starts_with(&line));
        assert!(held, "{row}: {lines:?}");
    }
}

/// A whole run prints two measure lines, the first under the hit row's id and the second under the fill row's, so no measure line stands under a sealed id of the kind. The driver prints its `RECORD` behind them.
#[test]
fn no_line_stands_under_another_id_than_the_two_rows() {
    let ran = StandIn::WHOLE.ran(CEILINGS);
    assert_eq!(ran.exit, 0);
    let lines = tagged_lines(&ran.printed, "MEASURE");
    let targets: Vec<_> = lines.iter().map(|line| line.split('"').nth(3)).collect();
    assert_eq!(
        targets,
        [
            Some("made.hit-latency-p99-duties-capture"),
            Some("made.fill-latency-p99-duties-capture"),
        ]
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
