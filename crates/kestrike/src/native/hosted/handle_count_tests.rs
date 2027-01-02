//! The cases of the hosted handle that write the report's count of turns themselves. They stand in a child module of `handle.rs`, since the count is private to that file and the shell has no call that sets it; the cases of `handle_tests.rs` stand beside the handle and count each turn by a report.

use super::super::handle_tests::quiet;
use super::*;

/// A shell of one endpoint whose report counts `turns` turns, each of them returned, with its handle. The count is written, since no case makes as many turns as the largest count holds.
fn counted(turns: u64) -> (Arc<Shell>, Handle) {
    let limits = driver::Limits {
        metadata_cap: 4,
        body_cap: 12,
    };
    let shell = Shell::new(table::Table::new(1, limits), 1);
    {
        let mut report = shell.turns.lock().expect("the report's lock");
        (report.poll_turns, report.returned_turns) = (turns, turns);
    }
    let handle = shell.handle();
    (shell, handle)
}

/// The count of turns and the longest turn that a snapshot states.
fn stated(counters: &Counters) -> (u64, Option<u64>) {
    (counters.poll_turns, counters.poll_longest_us)
}

/// What a closing snapshot states of the turns and, behind it, what a plain snapshot states of them at the same instant.
fn closing_and_plain(handle: &Handle) -> [(u64, Option<u64>); 2] {
    [handle.counters_closing(), handle.counters()].map(|counters| stated(&counters))
}

/// AT THE LARGEST COUNT A CLOSING SNAPSHOT ENDS NOTHING: the count stands there, so an end of the span at it would tell no turn from the next one, and the call states what a plain snapshot states at the same instant. The report's count stands one below the largest; the turn that reaches the largest count is counted and has not returned, and a span opens there. A closing snapshot states no longest turn, as the plain one does. The turn returns with 37 microseconds, and a closing snapshot states 37, as does a second one with no report between. One more turn, of 50 microseconds, leaves the count where it stands, and a closing snapshot states 50, so the closing calls ahead of it ended nothing. A closing call that states no longest turn at this count differs from the plain snapshot behind the first return.
#[test]
fn a_closing_snapshot_at_the_largest_count_ends_nothing_and_states_what_a_plain_snapshot_states() {
    let (shell, handle) = counted(u64::MAX - 1);
    shell.report(quiet(), None, 0);
    assert_eq!(stated(&handle.counters_opening()), (u64::MAX, None));
    assert_eq!(
        closing_and_plain(&handle),
        [(u64::MAX, None); 2],
        "ahead of the fold"
    );
    shell.turned(1_000, 1_037);
    assert_eq!(
        closing_and_plain(&handle),
        [(u64::MAX, Some(37)); 2],
        "behind the fold"
    );
    assert_eq!(
        closing_and_plain(&handle),
        [(u64::MAX, Some(37)); 2],
        "with no further report"
    );
    shell.report(quiet(), None, 0);
    shell.turned(2_000, 2_050);
    assert_eq!(
        closing_and_plain(&handle),
        [(u64::MAX, Some(50)); 2],
        "behind one more turn"
    );
}

/// A SPAN ENDED BELOW THE LARGEST COUNT KEEPS ITS END where the count reaches the largest: the count at which the span stands ended tells its last turn from the next one, so a closing snapshot states that count and the span's own longest turn. A span opens two below the largest count. A turn of 20 microseconds is counted and returns, and a closing snapshot ends the span one below the largest count and states 20. A turn of 90 microseconds reaches the largest count, which the plain snapshot states with 90, and a closing snapshot states the span's count and 20 again. A closing call that asks whether the count of turns is the largest, in the place of the count at which the span ends, states the largest count and 90 there.
#[test]
fn a_span_ended_below_the_largest_count_keeps_its_count_and_its_longest_turn_at_it() {
    let (shell, handle) = counted(u64::MAX - 2);
    assert_eq!(
        stated(&handle.counters_opening()),
        (u64::MAX - 2, None),
        "the opening snapshot"
    );
    shell.report(quiet(), None, 0);
    shell.turned(1_000, 1_020);
    assert_eq!(
        stated(&handle.counters_closing()),
        (u64::MAX - 1, Some(20)),
        "the span's end"
    );
    shell.report(quiet(), None, 0);
    shell.turned(2_000, 2_090);
    assert_eq!(
        closing_and_plain(&handle),
        [(u64::MAX - 1, Some(20)), (u64::MAX, Some(90))],
        "at the largest count"
    );
}
