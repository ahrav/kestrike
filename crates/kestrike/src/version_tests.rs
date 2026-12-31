use crate::failover::rollout::{Family, FormatRefusal, FormatSet, Versions};
use crate::version::{
    Access, Declared, Format, SET_BYTES, SetRefusal, asked, is_revision, revision, set_text, text,
};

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
fn a_format_of_the_binary_s_own_prints_its_one_version_as_both_bounds_under_each_access() {
    let line = |access| Format::Own("status.json", Versions::one(4), access).line();
    assert_eq!(line(Access::Reads), "family=status.json reads=4-4");
    assert_eq!(line(Access::Writes), "family=status.json writes=4-4");
    assert_eq!(
        line(Access::Both),
        "family=status.json reads=4-4 writes=4-4"
    );
}

#[test]
fn a_format_of_the_binary_s_own_prints_the_two_ends_of_each_range() {
    let read = Format::Own("directory", Versions::both(2, 3), Access::Reads);
    assert_eq!(read.line(), "family=directory reads=2-3");
    let uneven = Versions {
        reads: (2, 5),
        writes: (3, 4),
    };
    assert_eq!(
        Format::Own("log", uneven, Access::Both).line(),
        "family=log reads=2-5 writes=3-4"
    );
}

#[test]
fn each_family_s_line_holds_the_declared_set_s_reads_and_writes_in_their_places() {
    let declared = FormatSet::current();
    let mut uneven = 0;
    for family in Family::ALL {
        let versions = declared.versions(family);
        uneven += usize::from(versions.reads != versions.writes);
        let name = format!("{family:?}");
        let reads = format!("reads={}-{}", versions.reads.0, versions.reads.1);
        let writes = format!("writes={}-{}", versions.writes.0, versions.writes.1);
        let line = |access| Format::Family(family, access).line();
        assert_eq!(
            line(Access::Both),
            format!("family={name} {reads} {writes}")
        );
        assert_eq!(line(Access::Reads), format!("family={name} {reads}"));
        assert_eq!(line(Access::Writes), format!("family={name} {writes}"));
    }
    assert!(
        uneven > 0,
        "a family whose reads differ from its writes tells the two places apart"
    );
}

#[test]
fn the_text_is_the_name_with_the_revision_or_unrecorded_and_one_line_a_format() {
    let formats = [
        Format::Own("a", Versions::one(1), Access::Reads),
        Format::Own("b", Versions::one(2), Access::Writes),
    ];
    assert_eq!(
        text("kestrike-x", Some(SHA1), &formats),
        format!("kestrike-x {SHA1}\nfamily=a reads=1-1\nfamily=b writes=2-2\n")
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

const CENSUS: &str = "family=Census reads=1-1 writes=1-1\n";

fn printed(families: &[Family], row: impl Fn(Family) -> String) -> String {
    let mut text = format!("format-set=1\nexecutable-sha256={}\n", "ab".repeat(32));
    for &family in families {
        text.push_str(&row(family));
        text.push('\n');
    }
    text
}

fn plain() -> String {
    printed(&Family::ALL, |family| {
        format!("family={family:?} reads=1-1 writes=1-1")
    })
}

#[test]
fn the_set_text_names_the_form_the_digest_and_each_family_once_and_reads_back_to_this_build_s_set()
{
    let digest: [u8; 32] = std::array::from_fn(|at| u8::try_from(at).unwrap());
    let text = set_text(&digest);
    assert!(text.ends_with('\n'));
    assert!(u64::try_from(text.len()).unwrap() <= SET_BYTES);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("format-set=1"));
    assert_eq!(
        lines.next(),
        Some("executable-sha256=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
    );
    let named: Vec<&str> = lines.map(|line| line.split(' ').next().unwrap()).collect();
    let families = [
        "family=ShardRecord",
        "family=VolumeRecord",
        "family=CoveragePage",
        "family=Census",
        "family=Receipt",
        "family=HostRecord",
        "family=Activation",
        "family=RecordHeader",
        "family=RecoveryBlock",
        "family=CheckpointUnit",
        "family=Watermark",
        "family=Assignment",
        "family=Frame",
        "family=ClockContract",
        "family=Mappings",
        "family=Link",
        "family=Report",
        "family=Request",
        "family=Heartbeat",
        "family=Probe",
        "family=AttachmentEra",
        "family=TakeoverFence",
        "family=WaveGrade",
        "family=GenerationWait",
        "family=SuffixRun",
        "family=SuffixBound",
    ];
    assert_eq!(named, families);
    assert_eq!(families.len(), Family::COUNT);
    let set = FormatSet::current();
    assert_eq!(Declared::read(&text), Ok(Declared { digest, set }));
}

#[test]
fn a_row_is_read_under_the_family_its_line_names_whatever_the_order_of_the_lines() {
    let bounds = |family: Family| {
        let low = u32::try_from(family.position()).unwrap();
        (low, low + 1)
    };
    let own = |family: Family| {
        let (low, high) = bounds(family);
        format!("family={family:?} reads={low}-{high} writes={low}-{low}")
    };
    let mut reversed = Family::ALL;
    reversed.reverse();
    for order in [Family::ALL, reversed] {
        let read = Declared::read(&printed(&order, own)).unwrap();
        assert_eq!(read.digest, [0xab; 32]);
        for family in Family::ALL {
            let (low, high) = bounds(family);
            let versions = Versions {
                reads: (low, high),
                writes: (low, low),
            };
            assert_eq!(read.set.versions(family), versions, "{family:?}");
        }
    }
}

#[test]
fn a_text_outside_the_form_is_refused_with_the_line_or_the_family_it_fails_on() {
    let whole = plain();
    assert!(Declared::read(&whole).is_ok());
    let census = |row: &str| whole.replace(CENSUS, row);
    let digest = |from: &str, to: &str| whole.replacen(from, to, 1);
    let line = |row: &str| (census(row), SetRefusal::Line(6));
    let cases = [
        (
            whole.strip_suffix('\n').unwrap().to_owned(),
            SetRefusal::Cut,
        ),
        (String::new(), SetRefusal::Cut),
        (
            whole.replacen("format-set=1", "format-set=2", 1),
            SetRefusal::Form("format-set=2".to_owned()),
        ),
        (
            whole.replacen("format-set=1", "format-set=01", 1),
            SetRefusal::Form("format-set=01".to_owned()),
        ),
        (
            whole.replacen("format-set=1\n", "", 1),
            SetRefusal::Form(format!("executable-sha256={}", "ab".repeat(32))),
        ),
        ("format-set=1\n".to_owned(), SetRefusal::Digest),
        (digest("=ab", "=AB"), SetRefusal::Digest),
        (digest("=ab", "="), SetRefusal::Digest),
        (digest("=ab", "=abab"), SetRefusal::Digest),
        (digest("=ab", "=xb"), SetRefusal::Digest),
        (digest("executable-sha256=", "sha256="), SetRefusal::Digest),
        line("family=Census reads=1-1\n"),
        line("family=Census writes=1-1 reads=1-1\n"),
        line("family=Census reads=1 writes=1-1\n"),
        line("family=Census reads=01-1 writes=1-1\n"),
        line("family=Census reads=+1-1 writes=1-1\n"),
        line("family=Census reads=1-+1 writes=1-1\n"),
        line("family=Census reads=1-1 writes=1-01\n"),
        line("family=Census reads=1-1 writes=1-4294967296\n"),
        line("family=Census reads=1-1 writes=1-1 \n"),
        line("family=Census reads=1-1 writes=1-1\r\n"),
        line("Census reads=1-1 writes=1-1\n"),
        line("\n"),
        (format!("{whole}\n"), SetRefusal::Line(29)),
        (
            census("family=Status reads=1-1 writes=1-1\n"),
            SetRefusal::Unknown("Status".to_owned()),
        ),
        (
            census("family=census reads=1-1 writes=1-1\n"),
            SetRefusal::Unknown("census".to_owned()),
        ),
        (
            format!("{whole}{CENSUS}"),
            SetRefusal::Twice(Family::Census),
        ),
        (census(""), SetRefusal::Missing(Family::Census)),
        (
            census("family=Census reads=1-1 writes=1-2\n"),
            SetRefusal::Rows(FormatRefusal::Range(Family::Census)),
        ),
        (
            census("family=Census reads=1-2 writes=2-1\n"),
            SetRefusal::Rows(FormatRefusal::Range(Family::Census)),
        ),
    ];
    for (text, refusal) in cases {
        assert_eq!(Declared::read(&text), Err(refusal), "{text:?}");
    }
    let widest = census("family=Census reads=0-4294967295 writes=0-0\n");
    let versions = Versions {
        reads: (0, u32::MAX),
        writes: (0, 0),
    };
    let read = Declared::read(&widest).unwrap();
    assert_eq!(read.set.versions(Family::Census), versions);
}

#[test]
fn a_source_is_taken_whole_up_to_the_bound_and_refused_beyond_it_or_outside_utf_8() {
    let bound = usize::try_from(SET_BYTES).unwrap();
    let long = vec![b'a'; bound + 2];
    let fits = Declared::text(&long[..bound]).unwrap();
    assert_eq!(fits.map(|text| text.len()), Some(bound));
    assert_eq!(Declared::text(&long[..=bound]).unwrap(), None);
    let mut source = &long[..];
    assert_eq!(Declared::text(&mut source).unwrap(), None);
    assert_eq!(source.len(), 1);
    let outside = Declared::text(&b"format-set=1\n\xff"[..]).unwrap_err();
    assert_eq!(outside.kind(), std::io::ErrorKind::InvalidData);
}
