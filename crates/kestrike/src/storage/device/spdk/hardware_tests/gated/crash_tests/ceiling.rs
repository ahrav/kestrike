//! A tenure under the plan's capture ceiling is ended behind its acts as a kill ends it, and the restart takes the
//! acts from the journal.

use std::os::fd::AsFd;

use super::super::ceiling_tests::read;
use super::super::owner::VETTING;
use super::super::owner_tests::{record, shard_read, shard_record};
use super::*;
use crate::failover::records::{Ancestry, Layout, Record as _, ShardRecord, VolumeRecord};
use crate::storage::device::BlockWrite;
use crate::storage::store::{FileLog, Key, Version};
use crate::storage::volume_fixture::OneBlock;
use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};

/// The restart behind a kill under the plan's ceiling: its start's record, the acts of the pattern, and the keys that
/// the pattern leaves filled and those it leaves invalidated.
struct Restarted {
    start: Value,
    acts: u64,
    filled: u64,
    gone: u64,
}

/// A cycle behind its restart: the cycle, the acts of its pattern, the restart's tenure, and the exit and the output
/// of the check that ran beside it.
struct Interrupted {
    cycle: Cycle,
    acts: u64,
    second: Tenured,
    checked: (i32, String),
}

/// `interrupted` runs a cycle's fill under the plan's ceiling, ends its tenure by a kill behind the acts, runs `ahead`
/// and holds what it returns over the restart, which has the word unset and a check beside it.
///
/// Under the plan's ceiling a tenure's second capture is due by time 60 s of the turn clock behind its first. The case
/// steps no clock to it: the rig's paced clock advances by no more than the host's, so a host that holds the fill for
/// a minute fails the case at the tenure's watchdog or at the assertion on the capture, and passes none. Behind the
/// kill the store still names the tenure's first capture, which holds no act, so no later Publish committed.
fn interrupted<G>(ahead: impl FnOnce(&Cycle) -> G) -> Interrupted {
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
    assert_eq!(first.ended, None, "it ended ahead of the kill: {first:?}");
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
    let (second, checked, _) = tenure(&cycle, (&mut rig, &mut doubled), restart, |_| {
        check(exercise)
    });
    drop(held);
    Interrupted {
        cycle,
        acts,
        second,
        checked,
    }
}

/// `restarted` is [`interrupted`] for a restart that opens warm and whose check passes.
fn restarted<G>(ahead: impl FnOnce(&Cycle) -> G) -> Restarted {
    let Interrupted {
        cycle,
        acts,
        second,
        checked: (exit, out),
    } = interrupted(ahead);
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let start = record(&cycle.setup, "cell-gated.2");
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
/// conversion omits no entry. The second cycle runs over a device whose attach seals each journal block: a count that
/// opens every block as an atomic write reads no record there.
#[test]
fn a_restart_behind_a_kill_under_the_plan_s_ceiling_takes_every_act_from_the_journal() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let ran = restarted(|_| ());
        assert_eq!(ran.start["checkpoint_named"], true, "{}", ran.start);
        let expected = json!({"installed": ran.filled, "omitted": 0, "replayed": ran.acts});
        assert_eq!(ran.start["recovery"], expected, "{write:?}");
    }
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

/// The restart's sequence reads the shard record again behind the vetting step, and its load follows that read. Here
/// the vetting step reads the record as it stood ahead of the interrupted tenure's first Publish, which names no
/// checkpoint and no journal, and the sequence the one that stood at the kill: the count holds each act.
#[test]
fn the_count_follows_the_record_that_the_load_took_and_not_the_one_that_was_vetted() {
    struct Unhooked;
    impl Drop for Unhooked {
        fn drop(&mut self) {
            VETTING.with(|at| drop(at.borrow_mut().take()));
        }
    }
    let ran = restarted(|cycle| {
        let store = cycle.dir().join(crate::soak::STORE_DIR);
        let path = store.join("shard-1");
        let stood = shard_read(&cycle.setup);
        let record = *stood.value();
        let vetted = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..record
        };
        assert_eq!(record.succeeds(&vetted), Ok(()), "premise");
        let written = |record: &ShardRecord, expect: Version| {
            let key = Key::Shard(record.shard);
            crate::soak::planted(&cycle.setup.lock, key, expect, record.encode());
            std::fs::read(&path).unwrap()
        };
        let first = written(&vetted, stood.version());
        let second = written(&record, stood.version().next().unwrap());
        std::fs::write(&path, first).unwrap();
        // The watermark holds the named record's mark, which a read of the earlier record would break.
        std::fs::remove_file(store.join("watermark")).unwrap();
        let held = std::fs::File::open(&store).unwrap();
        let mut log = FileLog::in_dir(held.as_fd(), "watermark").unwrap();
        log.seed().unwrap();
        let hook = Box::new(move || std::fs::write(&path, &second).unwrap());
        VETTING.with(|at| *at.borrow_mut() = Some(hook));
        Unhooked
    });
    assert_eq!(ran.start["checkpoint_named"], false, "{}", ran.start);
    assert_eq!(ran.start["recovery"]["replayed"], ran.acts);
}

/// The owner hands the count the layout that the restart's load took. Here the vetting step reads the volume record
/// as it stood at the kill, and the sequence's read behind it one whose layout holds one entry more. The load takes
/// the later one and the count began with the earlier, so the owner cannot count: the restart ends with the fault
/// `replayed records` and its start's record states no recovery. The journal's region stands at the same units under
/// both layouts, so an owner that handed the count the layout it began with would state the acts, and one that
/// stated 0 for a count it cannot make would open warm.
#[test]
fn a_restart_whose_load_took_another_layout_than_the_count_began_with_ends_with_the_fault_and_states_no_count()
 {
    struct Unhooked;
    impl Drop for Unhooked {
        fn drop(&mut self) {
            VETTING.with(|at| drop(at.borrow_mut().take()));
        }
    }
    let ran = interrupted(|cycle| {
        let store = cycle.dir().join(crate::soak::STORE_DIR);
        let (mut client, _) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
        let key = Key::Volume(shard_record(&cycle.setup).active);
        let stood = client.read::<VolumeRecord>(key).unwrap();
        drop(client);
        let vetted = stood.value().clone();
        let path = store.join(format!("volume-{}", vetted.volume.as_str()));
        let first = std::fs::read(&path).unwrap();
        let layout = vetted.layout;
        let loaded = VolumeRecord {
            layout: Layout {
                entries: layout.entries + 1,
                ..layout
            },
            ..vetted
        };
        crate::soak::planted(&cycle.setup.lock, key, stood.version(), loaded.encode());
        let second = std::fs::read(&path).unwrap();
        std::fs::write(&path, first).unwrap();
        let hook = Box::new(move || std::fs::write(&path, &second).unwrap());
        VETTING.with(|at| *at.borrow_mut() = Some(hook));
        Unhooked
    });
    let start = record(&ran.cycle.setup, "cell-gated.2");
    let ended = (ran.second.open, ran.second.reason.as_deref());
    assert_eq!(
        ended,
        (Opened::Refused, Some("replayed records")),
        "{:?}",
        ran.second
    );
    assert_eq!(start.get("recovery"), Some(&Value::Null), "{start}");
    let result = tagged(&ran.checked.1, "RESULT").expect("a result");
    assert_eq!(result["ok"], false, "{}", ran.checked.1);
}
