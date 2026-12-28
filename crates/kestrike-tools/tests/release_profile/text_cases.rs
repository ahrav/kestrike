use super::text::*;

/// The text `llvm-profdata merge -text` of LLVM 23 wrote for two functions, the second with one
/// kind of value data over two sites, with the names shortened.
const WRITTEN: &str = "\
# IR level Instrumentation Flag
:ir
_RNvNtCsftlCBzWs8ej_8kestrike3net4poll
# Func Hash:
742261418966908927
# Num Counters:
2
# Counter Values:
5
7

kestrike.b43a560e8d493739-cgu.0;_RNvNtCsftlCBzWs8ej_8kestrike3net5local
# Func Hash:
818040977772103004
# Num Counters:
1
# Counter Values:
3
# Num Value Kinds:
1
# ValueKind = IPVK_MemOPSize:
1
# NumValueSites:
2
2
7:1
5:4
0

";

fn read() -> Profile {
    Profile {
        header: vec![":ir".to_owned()],
        records: vec![
            Record {
                name: "_RNvNtCsftlCBzWs8ej_8kestrike3net4poll".to_owned(),
                hash: 742_261_418_966_908_927,
                counters: vec![5, 7],
                kinds: Vec::new(),
            },
            Record {
                name: "kestrike.b43a560e8d493739-cgu.0;_RNvNtCsftlCBzWs8ej_8kestrike3net5local"
                    .to_owned(),
                hash: 818_040_977_772_103_004,
                counters: vec![3],
                kinds: vec![(
                    1,
                    vec![vec![("7".to_owned(), 1), ("5".to_owned(), 4)], Vec::new()],
                )],
            },
        ],
    }
}

/// A reader that took the count of kinds for the next function's name, or a writer that dropped a
/// site with no value, would give another profile.
#[test]
fn a_profile_reads_as_its_records_and_is_written_as_it_reads() {
    assert_eq!(parse(WRITTEN), Ok(read()));
    assert_eq!(parse(&written(&read())), Ok(read()));
}

#[test]
fn a_record_cut_short_or_with_a_field_that_is_no_number_is_refused_by_its_function() {
    for (text, sentence) in [
        (
            "f\n1\n2\n5\n",
            "the profile ends inside the record of f, ahead of a counter",
        ),
        (
            "f\n0x1\n",
            "the record of f holds \"0x1\" where the hash stands",
        ),
        (
            "f\n1\n1\n-5\n",
            "the record of f holds \"-5\" where a counter stands",
        ),
        ("f\n1\n1\n5\n$2\n", "the record of f holds a bitmap"),
        (
            "f\n1\n1\n5\n1\n0\n1\n1\ng\n",
            "the record of f lacks a value line",
        ),
        (
            "f\n1\n1\n5\n1\n0\n1\n1\ng:x\n",
            "the record of f holds \"x\" where a count stands",
        ),
    ] {
        assert_eq!(parse(text), Err(sentence.to_owned()), "{text:?}");
    }
}

/// Records that differ in the count of their counters or of their sites are of two shapes, and
/// adding them by position would join counters of different blocks.
#[test]
fn records_add_by_position_and_by_value_and_refuse_another_shape() {
    let mut sum = read().records.remove(1);
    let mut other = sum.clone();
    other.counters = vec![u64::MAX];
    other.kinds[0].1[0] = vec![("5".to_owned(), 1), ("9".to_owned(), 2)];
    sum.add(&other).unwrap();
    assert_eq!(sum.counters, [u64::MAX]);
    assert_eq!(
        sum.kinds[0].1[0],
        [
            ("7".to_owned(), 1),
            ("5".to_owned(), 5),
            ("9".to_owned(), 2)
        ]
    );
    assert_eq!(sum.count(), u64::MAX);
    for change in [
        |record: &mut Record| record.counters.push(0),
        |record: &mut Record| record.kinds[0].0 = 0,
        |record: &mut Record| record.kinds[0].1.push(Vec::new()),
        |record: &mut Record| record.kinds.clear(),
    ] {
        let mut shaped = read().records.remove(1);
        change(&mut shaped);
        assert!(sum.clone().add(&shaped).is_err());
    }
}
