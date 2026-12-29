//! A tenure under the plan's capture ceiling is ended behind its acts as a kill ends it, and the restart takes the
//! acts from the journal.

use super::super::owner_tests::{record, shard_record};
use super::*;

/// What a gated start and its owner read of the words where `KESTRIKE_CELL_CEILING` holds `word`.
fn given(word: Option<&'static str>) -> Given {
    let var = move |name: &str| {
        let word = word.filter(|_| name == "KESTRIKE_CELL_CEILING");
        word.map(std::ffi::OsString::from)
    };
    Given::read(&var).unwrap().recording(&var).unwrap()
}

/// Under the plan's ceiling a tenure's second pass is due 60 s of the turn clock behind its first. The case steps no
/// clock to that pass: the rig's paced clock advances by at most 10 ms a reading, and the fill ends within a second
/// of it. So the kill stands behind the acts and ahead of the pass, and the store still names the tenure's first
/// capture, which holds no act.
///
/// The restart, which has the word unset, names that checkpoint, replays a record for each act, installs each key
/// that the pattern leaves filled, and passes the check. Its conversion omits no entry. A recovery that drops a
/// removal of the suffix changes that count alone: the removed entry stays live in the replay, and the conversion
/// omits it for the acknowledged invalidation that the store's coverage page holds, so the check passes there too.
#[test]
fn a_restart_behind_a_kill_under_the_plan_s_ceiling_takes_every_act_from_the_journal() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let mut doubled = Doubled::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let words = given(Some("plan"));
    let (first, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &words), |kill| {
        let filled = fill(exercise, &words);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_eq!(filled, (0, String::new()));
    let acts = cycle.acts.steps().count() as u64;
    let asked = cycle.record(1).expect("the record behind the fill's asks");
    assert_eq!((asked.acked, asked.owed), (acts, acts), "every act is owed");
    let session = record(&cycle.setup, "cell-open.1")["session"].as_u64();
    let named = shard_record(&cycle.setup).checkpoint.expect("a checkpoint");
    assert_eq!(
        (Some(named.session), named.capture),
        (session, 1),
        "the store names the tenure's first Publish: {named:?}"
    );

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let restart = (2, &given(None));
    let (second, (exit, out), _) = tenure(&cycle, (&mut rig, &mut doubled), restart, |_| {
        check(exercise)
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let start = record(&cycle.setup, "cell-gated.2");
    assert_eq!(start["checkpoint_named"], true, "{start}");
    let replayed = start["recovery"]["replayed"].as_u64();
    assert!(replayed >= Some(acts), "{acts} acts: {start}");
    let kept = |key: &u64| cycle.acts.fate(*key) != Fate::Invalidated;
    let filled = (0..KEYS).filter(kept).count();
    assert_eq!(start["recovery"]["installed"], filled, "{start}");
    assert_eq!(start["recovery"]["omitted"], 0, "{start}");
    let result = tagged(&out, "RESULT").expect("a result");
    assert_eq!((exit, &result["ok"]), (0, &json!(true)), "{out}");
}
