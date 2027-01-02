use kestrike::failover::records::{Host, VolumeId};

use super::Missing::{FenceMark, ReportSource, Words as NoWords, Zone};
use super::{Missing, Premises, Words};

const NAME: &str = "zz-fixture-1a";

/// A row of the judgment's table: the four premises, and the premises the start lacks.
type Row = ((bool, bool, bool, Option<&'static str>), &'static [Missing]);

/// The row with all four premises acts, each premise alone is named where it is missing, and a start that
/// lacks several names every one of them, in the fields' order. A judgment that returned the first missing
/// premise alone, one that passed a qualification of another zone or of none, and one that compared the zone's
/// name without its case each fail a row.
#[test]
fn a_start_acts_with_all_four_premises_and_names_every_missing_one() {
    let rows: [Row; 10] = [
        ((true, true, true, Some(NAME)), &[]),
        ((false, true, true, Some(NAME)), &[FenceMark]),
        ((true, false, true, Some(NAME)), &[ReportSource]),
        ((true, true, false, Some(NAME)), &[NoWords]),
        ((true, true, true, None), &[Zone]),
        ((true, true, true, Some("zz-fixture-1b")), &[Zone]),
        ((true, true, true, Some("ZZ-FIXTURE-1A")), &[Zone]),
        ((true, true, true, Some("")), &[Zone]),
        (
            (false, false, false, Some(NAME)),
            &[FenceMark, ReportSource, NoWords],
        ),
        (
            (false, false, false, None),
            &[FenceMark, ReportSource, NoWords, Zone],
        ),
    ];
    for ((marks, reports, words, zone), missing) in rows {
        let premises = Premises {
            marks,
            reports,
            words,
            zone,
        };
        let violation = "a judgment that names another set of premises than the start lacks";
        assert_eq!(premises.missing(NAME), missing, "{violation}: {premises:?}");
    }
}

/// The answer names each host whose word does not hold with its cause, and a volume only where a word names
/// it.
#[test]
fn the_words_answer_names_each_failed_host_and_the_volumes_it_holds() {
    let host = |number: u64| Host::new(number).unwrap();
    let volume = |name: &str| VolumeId::new(name).unwrap();
    let words = Words {
        hosts: vec![
            (host(1), Ok(())),
            (host(2), Err("no word".to_owned())),
            (host(3), Err("another zone".to_owned())),
        ],
        volumes: vec![volume("vol-a1")],
    };
    let failed: Vec<(u64, &str)> = words
        .failed()
        .map(|(host, cause)| (host.get(), cause))
        .collect();
    assert_eq!(failed, [(2, "no word"), (3, "another zone")]);
    assert!(words.names(volume("vol-a1")));
    assert!(!words.names(volume("vol-a2")));
}
