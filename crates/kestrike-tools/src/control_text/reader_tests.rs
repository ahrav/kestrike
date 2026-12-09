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

/// The ids `named` and `::named` share the name before no separator and before the first one, and
/// the walk gives them different scopes: the crate root for the first, and the module of the empty
/// name, which no source declares, for the second. One reader answers each id as a reader of its
/// own does, whichever id it reads first.
#[test]
fn an_id_that_opens_with_the_separator_shares_no_scopes_with_the_bare_name() {
    use std::ffi::OsStr;
    use std::fs;

    use super::Reader;
    use crate::paths::tests::Scratch;

    let top = Scratch::new("reader-keys");
    let source = top.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), "#[test]\nfn named() {}\n").unwrap();
    fs::write(
        top.0.join("crates/k/Cargo.toml"),
        "[package]\nname = \"k\"\n",
    )
    .unwrap();
    let any = OsStr::new("*");
    let alone = |id: &str| Reader::new(&top.0).control_text(id, any).unwrap();
    let (bare, rooted) = (alone("named"), alone("::named"));
    assert_eq!(bare, "#[test]\nfn named() {}");
    assert_eq!(rooted, "");
    for order in [["named", "::named"], ["::named", "named"]] {
        let mut reader = Reader::new(&top.0);
        for id in order {
            let expected = if id == "named" { &bare } else { &rooted };
            assert_eq!(
                &reader.control_text(id, any).unwrap(),
                expected,
                "{order:?}"
            );
        }
    }
}
