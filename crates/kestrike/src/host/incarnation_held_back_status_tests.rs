//! `held_back_status` and `unsupported_status` use the same phase for each non-serving authority state. Both return `None` for `State::Serving`.

use super::*;
use crate::host::recover::held_back_status;

#[test]
fn a_held_back_first_format_s_final_status_takes_the_phase_of_its_authority_s_state() {
    let fixed = inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let at = Target::of(&fresh_tests::shard_record(1));
    let held = Exit::Held { recovery: at };
    let mut completed = running(RecoveryKind::Restart);
    completed.complete();
    let phases = [
        (State::PreBoundary, Phase::Recovering),
        (State::Recovering, Phase::Recovering),
        (State::Withdrawn, Phase::Withdrawn),
        (State::Closed, Phase::Closing),
    ];
    for (state, phase) in phases {
        let part = Part {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(1),
            age_us: Some(7),
            ..Part::UNAVAILABLE
        };
        let entry = VolumeEntry {
            metadata: Some(Metadata::Unformatted),
            recovery: part,
            ..early(phase, Label::Held)
        };
        let status = held_back_status(key, &held, state, completed, 7);
        assert_eq!(status, Some(final_of(entry, Some(at))), "{state:?}");
    }
    let serving = held_back_status(key, &held, State::Serving, completed, 7);
    assert_eq!(serving, None, "an authority that serves");
    let retiring = held_back_status(key, &Exit::Retire(at), State::Recovering, completed, 7);
    assert_eq!(retiring, None, "a request to retire");
}
