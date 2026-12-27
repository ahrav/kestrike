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

/// The ignored case has the signature and the statements of the kind `io2`'s own, token for token but for the journal's table that it hands to the driver, and it is a test that is ignored. No run of it is made here.
#[test]
fn the_ignored_case_is_the_kind_s_with_the_journal_s_table() {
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

/// The start form of the root declares the ceilings' two files and nothing else, and the compiled root declares each as it does: private, with no attribute that turns it off or gives it another path. Over the start commit's tree it takes the root's place, where the module's other files do not build.
#[test]
fn the_start_form_of_the_root_names_the_ceilings_files_as_the_compiled_root_does() {
    let configured = |attributes: &[syn::Attribute]| {
        let mut attributes = attributes.iter();
        attributes.any(|of| !of.path().is_ident("doc"))
    };
    let declared = |source: &str| -> usize {
        let file = syn::parse_file(source).expect("the root parses");
        assert!(!configured(&file.attrs), "an attribute of the root");
        for name in ["ceiling", "ceiling_tests"] {
            let plain = file.items.iter().filter(|item| match item {
                syn::Item::Mod(item) => {
                    let private = matches!(item.vis, syn::Visibility::Inherited);
                    let bare = item.content.is_none() && !configured(&item.attrs);
                    item.ident == name && private && bare
                }
                _ => false,
            });
            assert_eq!(plain.count(), 1, "{name}");
        }
        file.items.len()
    };
    assert_eq!(declared(include_str!("mod.start.rs")), 2, "nothing else");
    declared(include_str!("mod.rs"));
}
