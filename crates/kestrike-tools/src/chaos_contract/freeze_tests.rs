use super::listed;
use crate::json::Text;

#[test]
fn a_listing_record_reads_its_words_over_the_whole_record_and_refuses_fewer_than_three() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tpath with space").expect("a record"),
        ["path with space", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx y").expect("a record whose path gives the third word"),
        ["x y", "100644", "x"].map(String::from)
    );
    let refused = read("100644\tx").expect_err("two words");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: IndexError: list index out of range"
    );
}

#[test]
fn a_listing_record_cuts_its_path_at_the_first_tab_and_takes_three_words() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tdir\tname").expect("a path that holds a tab"),
        ["dir\tname", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx").expect("three words"),
        ["x", "100644", "x"].map(String::from)
    );
}
