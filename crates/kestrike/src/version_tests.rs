use crate::failover::rollout::{Family, FormatSet};
use crate::version::{Access, Format, asked, is_revision, revision, text};

const SHA1: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const _: () = assert!(revision(None).is_none());
const _: () = assert!(revision(Some("")).is_none());
const DIRTY: Option<&str> = revision(Some("0123456789abcdef0123456789abcdef01234567-dirty"));

#[test]
fn a_revision_is_40_or_64_lowercase_hexadecimal_digits_with_an_optional_dirty_suffix() {
    for digits in [SHA1, SHA256] {
        assert!(is_revision(digits), "{digits}");
        assert!(is_revision(&format!("{digits}-dirty")), "{digits}-dirty");
        let (short, long) = (&digits[1..], format!("{digits}0"));
        for refused in [
            short.to_owned(),
            long.clone(),
            format!("{short}-dirty"),
            format!("{long}-dirty"),
            digits.to_uppercase(),
            digits.replacen('0', "g", 1),
            format!("{digits}-Dirty"),
            format!("{digits}-dirt"),
            format!("{digits}-dirty\n"),
            format!("{digits}\n"),
            format!(" {digits}"),
            format!("{digits}-dirty-dirty"),
            format!("{digits}abcdef"),
            format!("{}-dirty", &digits[6..]),
        ] {
            assert!(!is_revision(&refused), "{refused:?}");
        }
    }
    for refused in ["", "-dirty", "unrecorded", "HEAD", "v1.2.3"] {
        assert!(!is_revision(refused), "{refused:?}");
    }
}

#[test]
fn an_absent_value_and_the_empty_one_read_as_none_and_a_revision_reads_as_itself() {
    assert_eq!(revision(None), None);
    assert_eq!(revision(Some("")), None);
    assert_eq!(revision(Some(SHA1)), Some(SHA1));
    assert_eq!(revision(Some(SHA256)), Some(SHA256));
    assert_eq!(
        DIRTY,
        Some("0123456789abcdef0123456789abcdef01234567-dirty")
    );
}

#[test]
#[should_panic(expected = "KESTRIKE_SOURCE_REVISION takes the empty value or 40 or 64")]
fn a_value_of_another_form_panics_with_the_variable_s_name() {
    let _ = revision(Some("v1.2.3"));
}

#[test]
fn a_format_of_the_binary_s_own_prints_its_one_version_under_each_access() {
    let line = |access| Format::Own("status.json", 4, access).line();
    assert_eq!(line(Access::Reads), "format status.json reads 4");
    assert_eq!(line(Access::Writes), "format status.json writes 4");
    assert_eq!(line(Access::Both), "format status.json reads 4 writes 4");
}

fn range(printed: &str) -> (u32, u32) {
    match printed.split_once('-') {
        Some((low, high)) => (low.parse().unwrap(), high.parse().unwrap()),
        None => {
            let one = printed.parse().unwrap();
            (one, one)
        }
    }
}

#[test]
fn each_family_s_line_holds_the_declared_set_s_reads_and_writes_in_their_places() {
    let declared = FormatSet::current();
    let mut uneven = 0;
    for family in Family::ALL {
        let versions = declared.versions(family);
        uneven += usize::from(versions.reads != versions.writes);
        let name = format!("{family:?}");
        let both = Format::Family(family, Access::Both).line();
        let words: Vec<&str> = both.split(' ').collect();
        let [format, named, reads, read, writes, written] = words[..] else {
            panic!("{both}");
        };
        assert_eq!(
            [format, named, reads, writes],
            ["format", &name, "reads", "writes"]
        );
        assert_eq!(
            (range(read), range(written)),
            (versions.reads, versions.writes),
            "{both}"
        );
        assert_eq!(
            (read.contains('-'), written.contains('-')),
            (
                versions.reads.0 != versions.reads.1,
                versions.writes.0 != versions.writes.1
            )
        );
        assert_eq!(
            Format::Family(family, Access::Reads).line(),
            format!("format {name} reads {read}")
        );
        assert_eq!(
            Format::Family(family, Access::Writes).line(),
            format!("format {name} writes {written}")
        );
    }
    assert!(
        uneven > 0,
        "a family whose reads differ from its writes tells the two places apart"
    );
}

#[test]
fn the_text_is_the_name_with_the_revision_or_unrecorded_and_one_line_a_format() {
    let formats = [
        Format::Own("a", 1, Access::Reads),
        Format::Own("b", 2, Access::Writes),
    ];
    assert_eq!(
        text("kestrike-x", Some(SHA1), &formats),
        format!("kestrike-x {SHA1}\nformat a reads 1\nformat b writes 2\n")
    );
    assert_eq!(text("kestrike-x", None, &[]), "kestrike-x unrecorded\n");
}

#[test]
fn the_two_options_are_found_at_any_place_and_no_other_word_is() {
    assert!(asked(&["--version"]));
    assert!(asked(&["-V"]));
    assert!(asked(&["--wc-manifest", "--version", "--volume"]));
    assert!(asked(&["--image", "-V"]));
    for words in [
        &[][..],
        &["version"],
        &["-v"],
        &["--versions"],
        &["--version=1"],
        &["-Vv"],
        &["--Version"],
    ] {
        assert!(!asked(words), "{words:?}");
    }
}
