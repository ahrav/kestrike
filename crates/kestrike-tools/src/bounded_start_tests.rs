//! The clock's reading is an argument of `settled`, so each row places it against the cutoff.

use std::time::{Duration, Instant};

use super::settled;

#[test]
fn a_complete_end_past_the_limit_is_clean_and_a_running_leader_there_is_ended() {
    let cutoff = Instant::now();
    let past = cutoff + Duration::from_secs(1);
    assert_eq!(settled(true, None, past, cutoff, 2), Ok(()));
    let late = "the limit of 2 seconds passed".to_owned();
    assert_eq!(settled(false, None, past, cutoff, 2), Err(late.clone()));
    assert_eq!(settled(false, None, cutoff, cutoff, 2), Err(late));
}

#[test]
fn a_stream_held_behind_the_leader_s_exit_is_named_at_any_reading() {
    let cutoff = Instant::now();
    for now in [cutoff, cutoff + Duration::from_secs(1)] {
        for name in ["standard output", "standard error"] {
            let reason = format!("the tool exited and a process it started holds its {name} open");
            assert_eq!(settled(true, Some(name), now, cutoff, 2), Err(reason));
        }
    }
}
