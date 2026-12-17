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

/// `headers` skips a line start that cannot open a header. For every Rust test id the committed
/// catalog cites, in every scope its module path reaches in any package, and in every item found
/// there, the skip gives the headers the pattern gives at every line start, so the admission's
/// report on the committed catalog is the report it gives with no skip. The counts hold the
/// comparison to scopes that hold headers and to line starts the skip passes over.
#[test]
fn the_skip_of_a_line_start_keeps_every_header_of_a_test_the_committed_catalog_cites() {
    use std::collections::BTreeSet;
    use std::ffi::OsStr;

    use super::Reader;
    use crate::control_text::item_tests::at_every_line;
    use crate::control_text::items::headers;
    use crate::control_text::recorded_tests::{array, checkout, field, string};

    let top = checkout();
    let catalog = std::fs::read_to_string(top.join("verification/obligations.json")).unwrap();
    let catalog = crate::json::parse_unique(&catalog).unwrap();
    let mut cited = BTreeSet::new();
    for record in array(field(&catalog, "records")) {
        let tests = array(field(record, "tests")).iter();
        let controls = array(field(record, "controls")).iter();
        for test in tests.chain(controls.map(|control| field(control, "test"))) {
            if string(test).contains("::") {
                cited.insert(string(test));
            }
        }
    }
    let mut reader = Reader::new(top);
    let (mut scopes, mut found, mut skipped) = (0, 0, 0);
    for test in cited {
        let name = test.rsplit("::").next().unwrap();
        for scope in reader.scopes(test, OsStr::new("*")).unwrap().iter() {
            let expected = at_every_line(&scope.text, &scope.code, name);
            assert_eq!(headers(&scope.text, &scope.code, name), expected, "{test}");
            scopes += 1;
            found += expected.len();
            skipped += scope
                .code
                .split('\n')
                .filter(|line| {
                    let line = line.trim_start_matches([' ', '\t']);
                    !["#[", "pub", "async", "fn"]
                        .iter()
                        .any(|word| line.starts_with(word))
                })
                .count();
            for item in scope.items(name) {
                assert_eq!(
                    headers(item, item, name),
                    at_every_line(item, item, name),
                    "{test}: {item}"
                );
            }
        }
    }
    assert!(scopes >= 1000, "{scopes} scopes");
    assert!(found >= 1000, "{found} headers");
    assert!(skipped >= 1_000_000, "{skipped} line starts");
}

/// The text and the expected panic text of one id come from one selection: the reader keeps the
/// places it selects on an id's first read, and the other answer reads those. In each order of
/// the two reads the kept selection is replaced behind the first by one with no place, and the
/// second read gives that selection's answer, where a second lookup by the function's name
/// would find the `fn` and its text again.
#[test]
fn the_second_answer_for_an_id_reads_the_selection_that_the_first_kept() {
    use std::ffi::OsStr;
    use std::fs;
    use std::rc::Rc;

    use super::Reader;
    use crate::control_text::ExpectedPanic;
    use crate::paths::tests::Scratch;

    let top = Scratch::new("reader-selection");
    let source = top.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    let item = "#[test]\n#[should_panic(expected = \"a text\")]\nfn named() {}";
    fs::write(source.join("lib.rs"), format!("{item}\n")).unwrap();
    let any = OsStr::new("*");
    let key = ("named".to_owned(), any.to_owned());
    let emptied = |reader: &mut Reader| {
        let kept = reader
            .definitions
            .get_mut(&key)
            .expect("the first read kept a selection");
        kept.1 = Rc::from([]);
    };

    let mut reader = Reader::new(&top.0);
    assert_eq!(reader.control_text("named", any).unwrap(), item);
    emptied(&mut reader);
    assert_eq!(
        reader.expected_panic("named", any).unwrap(),
        ExpectedPanic::NoText
    );

    let mut reader = Reader::new(&top.0);
    assert_eq!(
        reader.expected_panic("named", any).unwrap(),
        ExpectedPanic::Text("a text".to_owned())
    );
    emptied(&mut reader);
    assert_eq!(reader.control_text("named", any).unwrap(), "");
}
