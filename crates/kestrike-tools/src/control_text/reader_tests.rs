use super::is_test;
use crate::control_text::items::direct_items;

/// Each scope is a direct `#[test]` fn `named`; a comment between `fn` and the name leaves the
/// original header unmatched, and a comment behind the name keeps it a test.
#[test]
fn a_test_header_is_read_from_the_item_s_original_text() {
    for (scope, tested) in [
        ("#[test]\nfn /* x */ named() {}\n", false),
        ("#[test]\nfn named() {}\n", true),
        ("#[test]\nfn named/* x */() {}\n", true),
    ] {
        let items = direct_items(scope, "named");
        assert_eq!(items.len(), 1, "{scope:?}");
        assert_eq!(is_test(items[0], "named"), tested, "{scope:?}");
    }
}
