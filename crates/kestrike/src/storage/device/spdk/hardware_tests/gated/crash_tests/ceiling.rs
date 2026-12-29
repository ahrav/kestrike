//! A tenure under the plan's capture ceiling is ended behind its acts as a kill ends it, and the restart takes the
//! acts from the journal.

use super::super::ceiling_tests::read;
use super::super::owner::VETTING;
use super::super::owner_tests::{record, shard_read, shard_record};
use super::*;
use crate::failover::records::{Record as _, ShardRecord};
use crate::storage::store::Key;
use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};

/// The restart behind a kill under the plan's ceiling: its start's record, the acts of the pattern, and the keys that
/// the pattern leaves filled and those it leaves invalidated.
struct Restarted {
    start: Value,
    acts: u64,
    filled: u64,
    gone: u64,
}

/// `restarted` runs a cycle's fill under the plan's ceiling, ends its tenure by a kill behind the acts, runs `ahead`
/// and holds what it returns over the restart, which has the word unset and whose check passes.
///
/// Under the plan's ceiling a tenure's second capture is due by time 60 s of the turn clock behind its first. The case
/// steps no clock to it: the rig's paced clock advances by no more than the host's, so a host that holds the fill for
/// a minute fails the case at the tenure's watchdog or at the assertion on the capture, and passes none. Behind the
/// kill the store still names the tenure's first capture, which holds no act, so no later Publish committed.
fn restarted<G>(ahead: impl FnOnce(&Cycle) -> G) -> Restarted {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let mut doubled = Doubled::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let words = read(Some("plan"), None).unwrap();
    let (first, filled, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &words), |kill| {
        let filled = fill(exercise, &words);
        kill.store(true, Ordering::Release);
        filled
    });
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    assert_ne!(first.stopped, Stopped::Clean, "no kill: {first:?}");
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
    let held = ahead(&cycle);
    let restart = (2, &read(None, None).unwrap());
    let (second, (exit, out), _) = tenure(&cycle, (&mut rig, &mut doubled), restart, |_| {
        check(exercise)
    });
    drop(held);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let start = record(&cycle.setup, "cell-gated.2");
    assert_eq!(start["checkpoint_named"], true, "{start}");
    let result = tagged(&out, "RESULT").expect("a result");
    assert_eq!((exit, &result["ok"]), (0, &json!(true)), "{out}");
    let filled = refilled(&cycle.acts);
    assert!(
        filled < KEYS,
        "premise: a key whose last act is its invalidation"
    );
    Restarted {
        start,
        acts,
        filled,
        gone: KEYS - filled,
    }
}

/// The restart reads a record of the journal for each act, installs each key that the pattern leaves filled, and its
/// conversion omits no entry.
#[test]
fn a_restart_behind_a_kill_under_the_plan_s_ceiling_takes_every_act_from_the_journal() {
    let ran = restarted(|_| ());
    let expected = json!({"installed": ran.filled, "omitted": 0, "replayed": ran.acts});
    assert_eq!(ran.start["recovery"], expected);
}

/// Control (planted: the replay of the restart excludes nothing): an entry whose removal the replay drops stays live
/// where no later fill of its key supersedes it, and the conversion omits it for the invalidation that the store's
/// coverage page holds. So the check passes, and `omitted` alone tells the defect. It counts the keys whose last act
/// is their invalidation: a removal ahead of a refill of its key drops unseen.
#[test]
fn a_replay_that_drops_the_removals_passes_the_check_and_states_the_entries_it_omitted() {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            DELTA_REPLAY_PLANT.with(|plant| plant.set(None));
        }
    }
    let ran = restarted(|_| {
        DELTA_REPLAY_PLANT.with(|plant| plant.set(Some(DeltaReplayPlant::NoExclusion)));
        Cleared
    });
    let expected = json!({"installed": ran.filled, "omitted": ran.gone, "replayed": ran.acts});
    assert_eq!(ran.start["recovery"], expected);
}

/// The restart's sequence reads the shard record again behind the vetting step, and its load takes its cut from that
/// read. The record that the vetting step reads names a cut behind every act, and the one the sequence reads the cut
/// that stood at the kill: the count holds each act.
#[test]
fn the_count_follows_the_record_that_the_load_took_and_not_the_one_that_was_vetted() {
    struct Unhooked;
    impl Drop for Unhooked {
        fn drop(&mut self) {
            VETTING.with(|at| drop(at.borrow_mut().take()));
        }
    }
    let ran = restarted(|cycle| {
        let (lock, path) = (
            &cycle.setup.lock,
            cycle.dir().join(crate::soak::STORE_DIR).join("shard-1"),
        );
        let stood = shard_read(&cycle.setup);
        let record = *stood.value();
        let end = record.ancestry.as_slice().last().expect("a journal").end;
        let vetted = ShardRecord {
            cut: end - 1,
            ..record
        };
        let written = |record: &ShardRecord| {
            let expect = shard_read(&cycle.setup).version();
            crate::soak::planted(lock, Key::Shard(record.shard), expect, record.encode());
            std::fs::read(&path).unwrap()
        };
        let (first, second) = (written(&vetted), written(&record));
        std::fs::write(&path, first).unwrap();
        let hook = Box::new(move || std::fs::write(&path, &second).unwrap());
        VETTING.with(|at| *at.borrow_mut() = Some(hook));
        Unhooked
    });
    assert_eq!(ran.start["recovery"]["replayed"], ran.acts);
}
