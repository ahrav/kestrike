//! The same-schedule property for the hit gate's form: each point the workload file and the
//! header's seed fix, changed alone in the fixture, refuses the file.

use super::super::fixtures::{Desk, gate, member, with};

/// Each refusal of the hit gate's form has a file that differs from the fixture in that one
/// point alone: a member of the header, the count of lines, one line's intended send, one
/// line's record, one line's length and one line's order of times. The command prints no line
/// for it and exits 1 with the point's refusal.
#[test]
fn each_point_of_the_hit_gate_s_schedule_refuses_the_file_that_differs_in_it() {
    let base = gate();
    let mut padded = base.clone();
    padded[3] = padded[3].replace(",0]", &format!(",{}0]", " ".repeat(4096)));
    let headed = |from: &str, to: &str| {
        let mut lines = base.clone();
        assert!(lines[0].contains(from), "the header holds {from}");
        lines[0] = lines[0].replace(from, to);
        lines
    };
    let number = |at: usize, place: usize| {
        let number = member(&base[at], place).parse::<u64>();
        number.expect("the member is a number")
    };
    let lined = |at: usize, place: usize, value: u64| {
        let mut lines = base.clone();
        lines[at] = with(&lines[at], place, value);
        lines
    };
    assert_ne!(number(2, 0), number(2, 1), "sample 1 is first tried late");
    let cases = [
        (
            headed(
                "\"workload\":\"request-weighted\"",
                "\"workload\":\"large-object\"",
            ),
            "the header's workload is not request-weighted",
        ),
        (
            headed("[8192,48]", "[8192,47]"),
            "the header's records are not the workload file's body and metadata sizes",
        ),
        (
            headed("\"weights\":[1,1,1,1]", "\"weights\":[1,1,2,1]"),
            "the header's weights are not the workload file's",
        ),
        (
            headed("\"rate\":400", "\"rate\":401"),
            "the header's rate is not the workload file's requests_per_second",
        ),
        (
            headed("\"requests\":3200", "\"requests\":3199"),
            "the header's requests are not its rate times the workload file's steady_s",
        ),
        (
            headed("\"seed\":1", "\"seed\":3"),
            "the header's seed is none of the workload file's seeds",
        ),
        (
            base[..base.len() - 1].to_vec(),
            "the file holds 3199 samples where its header plans 3200",
        ),
        (
            lined(2, 0, number(2, 0) + 1),
            "sample 1: is intended off the fixed-interval schedule",
        ),
        (
            lined(9, 4, (number(9, 4) + 1) % 4),
            "sample 8: names another record than the seeded draw",
        ),
        (padded, "sample 2: is longer than 4096 bytes"),
        (
            lined(4, 3, number(4, 2) - 1),
            "sample 3: is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]",
        ),
    ];
    let desk = Desk::new();
    for (lines, reason) in cases {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(reason), "{reason}: {:?}", ended.err);
    }
    let ended = desk.lines(&base, &[]);
    assert_eq!(
        ended.code, 0,
        "the fixture itself is taken: {:?}",
        ended.err
    );
}
