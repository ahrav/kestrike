//! The case of the hosted handle that writes the report's count of turns itself. It is a child module of `handle.rs`, since the count is private to that file and the shell has no call that sets it; the cases of `handle_tests.rs` stand beside the handle and count each turn by a report.

use super::super::handle_tests::quiet;
use super::*;

/// A closing snapshot at the largest count states no longest turn: the count stands there, so the span's end tells no turn from the next one. The case writes the report's count, one below the largest value, since no case makes that many turns, and the report that reaches the largest count is made and has published no length. A span opens there, and a closing snapshot ends it and states no longest turn. The turn publishes 37 microseconds, and a closing snapshot states none again, as does one more with no report between. A closing call that stated the span's maximum there states 37 behind the fold.
#[test]
fn a_closing_snapshot_at_the_largest_count_states_no_longest_turn() {
    let limits = driver::Limits {
        metadata_cap: 4,
        body_cap: 12,
    };
    let shell = Shell::new(table::Table::new(1, limits), 1);
    let handle = shell.handle();
    {
        let mut turns = shell.turns.lock().expect("the report's lock");
        (turns.poll_turns, turns.returned_turns) = (u64::MAX - 1, u64::MAX - 1);
    }
    shell.report(quiet(), None, 0);
    let stated = |counters: Counters| (counters.poll_turns, counters.poll_longest_us);
    assert_eq!(stated(handle.counters_opening()), (u64::MAX, None));
    assert_eq!(
        stated(handle.counters_closing()),
        (u64::MAX, None),
        "ahead of the first fold"
    );
    shell.turned(1_000, 1_037);
    assert_eq!(
        stated(handle.counters_closing()),
        (u64::MAX, None),
        "behind the first fold"
    );
    assert_eq!(
        stated(handle.counters_closing()),
        (u64::MAX, None),
        "with no further report"
    );
}
