//! The restart's lineage arm: a host the shard record names owner bumps, registers when unlisted, rereads the
//! record and preempts another host's recorded holder, then reaches its fencing boundary at the bumped tenure.

use super::tests::{
    ARM, Card, FULL, Fault, Plant, a_page_fewer, below_the_empty_page, ending_later_at, fences,
    holder, host, invalidated_on_the_last_page, named_later_at, named_later_of, of_single_reach,
    own, past_limit, restart, sample, session_at_attempt, shard_now, shard_record, standby_host,
    standby_pair, store as seeded, volume_id, volume_record, with_plant, with_standby,
};
use super::*;
use crate::failover::records::{RecordedPair, VolumeState};
use crate::failover::takeover::tests::{lineage_on, rewrite};
use crate::storage::store::Refusal;
use crate::storage::store::sim::{Arm, MemLog, Point, Recorder, Request, Shared, hooked};
use crate::storage::store_tests::{client, shard};

/// The commands of the arm over a Report #1 that lists no record of the own pair.
const UNLISTED: [&str; 7] = [
    "start", "ready", "host", "report", "register", "lineage", "report",
];

/// A handoff target's volume record: the predecessor, the standby pair's host, attached first and still recorded,
/// and this host attached after it and enrolled under the own pair.
fn handed() -> VolumeRecord {
    lineage_on(
        volume_id(),
        (standby_host(), standby_pair()),
        &[(host(), own())],
    )
}

/// A Report #1 the predecessor's recorded pair holds, with no record of the own pair.
fn predecessor_holds() -> Card {
    let mut card = Card::new();
    card.entries = vec![holder(standby_pair(), 1)];
    card
}

/// The record states the arm's volume read is run under: active, as [`handed`] holds it, and the two past active,
/// each a contradiction of the shard record, which still names the volume active.
const STATES: [VolumeState; 3] = [
    VolumeState::Active,
    VolumeState::Retired,
    VolumeState::Deleted,
];

/// Moves the stored volume record to `state` by a write of its own, and writes nothing where it reads `state`.
fn store_state(store: &Shared, state: VolumeState) {
    let mut writer = client(store);
    let read = writer
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    if read.value().state != state {
        let mut next = read.value().clone();
        next.state = state;
        writer.replace(&read, next).unwrap();
    }
}

/// The state of the stored volume record.
fn state_now(store: &Shared) -> VolumeState {
    let read = client(store)
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    read.value().state
}

/// Runs the restart over a client that traces `store` and `card`'s commands together: the result and every request
/// and command in issue order.
fn traced(store: &Shared, card: &mut Card) -> (Result<Restarted, Refused>, Vec<Request>) {
    let recorder = Recorder::new(store);
    card.trace = Some(recorder.clone());
    let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let result = restart().run(&mut client, &sample(), card);
    (result, recorder.take())
}

/// OwnBumpBeforePreempt over a traced run: the shard-record write, the bump, is the run's first write and precedes
/// every Register and lineage preempt of the arm.
fn own_bump_first(trace: &[Request]) -> bool {
    let shard_key = Key::Shard(shard());
    let at = |wanted: &dyn Fn(&Request) -> bool| trace.iter().position(wanted);
    let bump = at(&|request| matches!(request, Request::Write(key, _) if *key == shard_key));
    let first_write = at(&|request| matches!(request, Request::Write(..)));
    let arm = at(&|request| matches!(request, Request::Device("register" | "lineage")));
    match (bump, arm) {
        (Some(bump), Some(arm)) => first_write == Some(bump) && bump < arm,
        _ => false,
    }
}

/// `NoPreemptOfForeignKey` over a traced run: a shard-record read directly precedes each lineage preempt, and the
/// run issued one.
fn reread_before_each_preempt(trace: &[Request]) -> bool {
    let shard_key = Key::Shard(shard());
    let preempts: Vec<usize> = (trace.iter().enumerate())
        .filter(|(_, request)| **request == Request::Device("lineage"))
        .map(|(at, _)| at)
        .collect();
    !preempts.is_empty()
        && preempts.iter().all(|&at| {
            at.checked_sub(1)
                .is_some_and(|before| trace[before] == Request::Read(shard_key))
        })
}

/// The handoff target's activation: the record names this host owner at `n + 1 = 5` after the predecessor's
/// transfer while the predecessor's recorded pair holds and this host holds no registration. The restart's commands
/// run start, ready, host ID, Report #1, Register, the lineage preempt naming the predecessor's key and Report #2,
/// with the acknowledged bump before the Register and a shard read directly before the preempt; the record ends at
/// `n + 2`, the session is that bump's, and `Fenced` comes from Report #2 with the own pair as the one holder.
#[test]
fn a_handoff_target_bumps_registers_rereads_and_preempts_the_recorded_predecessor() {
    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    let (result, trace) = traced(&store, &mut card);
    let restarted = result.unwrap();
    assert!(restarted.lineage());
    assert_eq!(card.log, UNLISTED);
    assert_eq!(card.preempted, [standby_pair().key]);
    assert!(own_bump_first(&trace), "{trace:?}");
    assert!(reread_before_each_preempt(&trace), "{trace:?}");
    assert_eq!(shard_now(&store), shard_record(6));
    assert_eq!(restarted.session().target(), Target::of(&shard_record(6)));
    assert_eq!(restarted.fenced().own(), own());
    let holders: Vec<Pair> = (card.entries.iter())
        .filter(|entry| entry.holder)
        .map(|entry| entry.pair)
        .collect();
    assert_eq!(holders, [own()]);
}

/// A bump refused on its condition and a bump of unknown outcome issue no Register and no preempt and hold with no
/// flip: the refusal names the step-1 target, and the unknown one the same target, since its commit is unproven. A
/// rerun over the record either outcome left takes the arm at the next `E` and reaches FB.
#[test]
fn a_refused_or_unknown_bump_issues_no_register_or_preempt_and_the_rerun_takes_the_arm() {
    for (arm, error) in [
        (None, StoreError::Refused(Refusal::Condition)),
        (Some(Arm::Timeout { commit: false }), StoreError::Unknown),
        (Some(Arm::Timeout { commit: true }), StoreError::Unknown),
    ] {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        match arm {
            Some(arm) => {
                for scheduled in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Pass, arm] {
                    store.schedule(scheduled);
                }
            }
            // Another incarnation's bump commits before this one's, so this bump fails its version condition.
            None => {
                let racing = store.clone();
                card.before_report = Some(Box::new(move || {
                    let mut writer = client(&racing);
                    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    writer.bump(&read).unwrap();
                }));
            }
        }
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: Check::Bump(error),
                flip: None,
                recovery: Some(Target::of(&shard_record(5))),
            },
            "{arm:?}"
        );
        assert_eq!(card.log, UNLISTED[..4], "{arm:?}: no Register, no preempt");
        assert!(card.preempted.is_empty(), "{arm:?}");
        let committed = shard_now(&store).attempts;
        let mut card = predecessor_holds();
        let rerun = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap();
        assert!(rerun.lineage(), "{arm:?}");
        assert_eq!(
            rerun.session().target().attempts,
            committed + 1,
            "{arm:?}: the rerun bumps from the record the bump left"
        );
        assert_eq!(card.preempted, [standby_pair().key], "{arm:?}");
    }
}

/// Moves the shard record as another writer would: a bump by another incarnation of this host, or a takeover by the
/// standby host over the record's current tenure.
type Mover = fn(&Shared);

const MOVERS: [(&str, Mover); 2] = [
    ("another bump", |store| {
        let mut writer = client(store);
        let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        writer.bump(&read).unwrap();
    }),
    ("a takeover", |store| {
        let mut writer = client(store);
        let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let read = writer
            .designate(&read, Target::of(read.value()), standby_host())
            .unwrap();
        writer
            .take_over(&read, Target::of(read.value()), standby_host())
            .unwrap();
    }),
];

/// A record that moves between the bump and the preempt refuses the arm at its reread: a takeover by another host
/// over the bumped tenure, or a bump by another incarnation of this host. The restart issues no preempt, requests no
/// flip and names the bumped target; a failed reread holds the same way as `Lineage::Reread` with the store error.
#[test]
fn a_record_moved_after_the_bump_refuses_at_the_reread_with_no_preempt() {
    for (case, mover) in MOVERS {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let moved = store.clone();
        card.after_register = Some(Box::new(move |_| mover(&moved)));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: Check::Lineage(Lineage::Superseded),
                flip: None,
                recovery: Some(Target::of(&shard_record(6))),
            },
            "{case}"
        );
        assert_eq!(card.log, UNLISTED[..5], "{case}: no preempt");
        assert!(card.preempted.is_empty(), "{case}");
    }

    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    let failing = store.clone();
    card.after_register = Some(Box::new(move |_| failing.schedule(Arm::Unavailable)));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Lineage(Lineage::Reread(StoreError::Unavailable)),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        }
    );
    assert_eq!(card.log, UNLISTED[..5]);
    assert!(card.preempted.is_empty());
}

/// ENDED-GRANTS-NOTHING at the arm: an end of the own attach that commits after Report #1's volume reread and before
/// the arm's preempt, here right after the Register, refuses `Local::Ended` at the arm's volume read with no preempt,
/// no flip and no recovery hint, after the bump. The read judges the own entry and not the record's state, so the arm
/// refuses the same way where the record moves to retired or deleted behind that end ([`STATES`]).
#[test]
fn an_end_of_the_own_attach_after_the_register_refuses_the_arm_with_no_preempt() {
    use crate::failover::records::EventKind;
    for state in STATES {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let writes = store.clone();
        card.after_register = Some(Box::new(move |_| {
            let mut writer = client(&writes);
            let read = writer
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .unwrap();
            let mut next = read.value().clone();
            let own_attach = (next.events.iter_mut())
                .rfind(|event| event.host == host() && event.kind == EventKind::Attach)
                .expect("the target's attach");
            own_attach.kind = EventKind::Ended;
            writer.replace(&read, next).unwrap();
            store_state(&writes, state);
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Ended), None, None),
            "{state:?}"
        );
        assert_eq!(card.log, UNLISTED[..5], "{state:?}: no preempt");
        assert!(card.preempted.is_empty(), "{state:?}");
        assert_eq!(
            shard_now(&store).attempts,
            6,
            "{state:?}: the bump committed"
        );
        assert_eq!(state_now(&store), state, "{state:?}: the record's state");
    }
}

#[test]
fn another_shard_s_name_on_the_volume_record_after_the_register_refuses_the_arm_with_no_preempt() {
    let another = Shard::new(shard().get() + 1).unwrap();
    for (named, preempts) in [(None, false), (Some(shard()), true), (Some(another), false)] {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let writes = store.clone();
        card.after_register = Some(Box::new(move |_| super::tests::rename(&writes, named)));
        let ran = restart().run(&mut client(&store), &sample(), &mut card);
        let stored = client(&store)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap()
            .into_value();
        let expected = VolumeRecord {
            shard: named,
            ..handed()
        };
        assert_eq!(stored, expected, "naming {named:?}: the name alone moved");
        assert_eq!(
            shard_now(&store),
            shard_record(6),
            "naming {named:?}: the bump committed"
        );
        if preempts {
            let restarted = ran.unwrap_or_else(|refused| panic!("naming {named:?}: {refused:?}"));
            assert!(restarted.lineage(), "naming {named:?}");
            assert_eq!(card.log, UNLISTED, "naming {named:?}");
            assert_eq!(card.preempted, [standby_pair().key], "naming {named:?}");
            continue;
        }
        let refused = ran.unwrap_err();
        let held = Check::Lineage(Lineage::Confirm(Box::new(Check::Volume(
            Trigger::VolumeState,
        ))));
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (held, None, Some(Target::of(&shard_record(6)))),
            "the refusal behind the bump holds at the bumped target"
        );
        assert_eq!(card.log, UNLISTED[..5], "no preempt");
        assert!(card.preempted.is_empty());
    }
}

/// ENDED-GRANTS-NOTHING at the arm's volume read applies to the entry that step 1 enrolled the own pair for, under a
/// record of each state of [`STATES`]: the record's state, which step 1 and each Report's reread judge, decides
/// nothing at that read.
#[test]
fn an_own_entry_that_left_after_the_register_refuses_the_arm_with_no_preempt() {
    use crate::failover::records::{ERA, EventKind};
    let histories = STATES
        .into_iter()
        .flat_map(|state| [(state, false), (state, true)]);
    for (state, enrolled_again) in histories {
        let case = format!("{state:?}, enrolled again: {enrolled_again}");
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let st = store.clone();
        card.after_register = Some(Box::new(move |_| {
            let mut writer = client(&st);
            let mut step = |edit: &dyn Fn(&mut VolumeRecord)| {
                let read = writer
                    .read::<VolumeRecord>(Key::Volume(volume_id()))
                    .unwrap();
                let mut next = read.value().clone();
                edit(&mut next);
                writer.replace(&read, next).unwrap();
            };
            let own_entry = |next: &VolumeRecord| {
                (next.events.iter())
                    .rposition(|event| event.host == host())
                    .unwrap()
            };
            step(&|next| {
                let at = own_entry(next);
                next.events[at].kind = EventKind::Ended;
            });
            step(&|next| next.pairs.retain(|recorded| recorded.host != host()));
            if enrolled_again {
                step(&|next| {
                    next.push(EventKind::Attach, host(), ERA).unwrap();
                });
                step(&|next| {
                    let attach = next.live(host()).unwrap();
                    next.pairs.push(RecordedPair {
                        host: host(),
                        pair: own(),
                        attach,
                        limits: None,
                    });
                });
            } else {
                step(&|next| {
                    let at = own_entry(next);
                    next.events[at].kind = EventKind::Gone;
                });
                step(&|next| {
                    let at = own_entry(next);
                    next.events.remove(at);
                });
            }
            store_state(&st, state);
        }));
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Local(Local::Ended), None, None),
            "{case}"
        );
        assert_eq!(card.log, UNLISTED[..5], "{case}: no preempt");
        assert!(card.preempted.is_empty(), "{case}");
        assert_eq!(shard_now(&store).attempts, 6, "{case}: the bump committed");
        assert_eq!(state_now(&store), state, "{case}: the record's state");
    }
}

/// A target Report #1 already lists as a registrant takes the arm with no Register, and its reread before the
/// preempt still runs: a record another writer moves after the bump commits, and before its reply reaches the
/// restart, refuses `Lineage::Superseded` at the bumped target with no Register and no preempt.
#[test]
fn a_registered_target_rereads_before_its_preempt() {
    for (case, mover) in MOVERS {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        card.entries.push(Registrant {
            holder: false,
            ..holder(own(), 2)
        });
        let moved = store.clone();
        let hook = crate::storage::store::sim::hooked(
            &store,
            Key::Shard(shard()),
            crate::storage::store::sim::Point::AfterWrite,
            move || mover(&moved),
        );
        let mut client = Client::open(hook, MemLog::default()).unwrap();
        let refused = restart()
            .run(&mut client, &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: Check::Lineage(Lineage::Superseded),
                flip: None,
                recovery: Some(Target::of(&shard_record(6))),
            },
            "{case}"
        );
        assert_eq!(card.log, ["start", "ready", "host", "report"], "{case}");
        assert!(card.preempted.is_empty(), "{case}");
    }
}

/// A takeover that commits over the bumped tenure after the arm's reread, while its preempt runs, refuses the arm
/// at the reread after Report #2: Report #2 shows the own pair holding, and the restart returns no capability,
/// requests no flip, names the bumped target and writes no coverage page. The control with that reread planted away
/// reaches FB on the superseded tenure.
#[test]
fn a_takeover_during_the_preempt_refuses_the_arm_after_report_two() {
    let run = |plant: Option<Plant>| {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let moved = store.clone();
        card.after_lineage = Some(Box::new(move |_| MOVERS[1].1(&moved)));
        let (result, trace) = match plant {
            Some(plant) => with_plant(plant, || traced(&store, &mut card)),
            None => traced(&store, &mut card),
        };
        (result, trace, card)
    };
    let (result, trace, card) = run(None);
    assert_eq!(
        result.unwrap_err(),
        Refused {
            check: Check::Lineage(Lineage::Superseded),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        }
    );
    assert_eq!(card.log, UNLISTED);
    let holders: Vec<Pair> = (card.entries.iter())
        .filter(|entry| entry.holder)
        .map(|entry| entry.pair)
        .collect();
    assert_eq!(holders, [own()], "Report #2 showed the own pair holding");
    let writes = (trace.iter())
        .filter(|request| matches!(request, Request::Write(..)))
        .count();
    assert_eq!(writes, 1, "the bump alone: no coverage page write");

    let (result, trace, _) = run(Some(Plant::NoFinalReread));
    assert_eq!(
        result.unwrap_err().check,
        Check::Confirm(StoreError::Refused(Refusal::Condition)),
        "control: with no reread after Report #2 the close alone refuses the superseded arm"
    );
    let pages = (trace.iter())
        .filter(|request| matches!(request, Request::Write(Key::Page(..), _)))
        .count();
    assert_eq!(
        pages,
        usize::from(shard_record(5).pages.get()),
        "control: the superseded arm fenced every coverage page ahead of its close"
    );
}

#[test]
fn a_lineage_restart_closes_behind_its_last_page_fence_and_carries_the_read_its_close_returned() {
    let store = seeded(shard_record(5), handed());
    let (result, trace) = traced(&store, &mut predecessor_holds());
    let restarted = result.unwrap();
    assert!(restarted.lineage());
    let written: Vec<Key> = (trace.iter())
        .filter_map(|request| match request {
            Request::Write(key, _) => Some(*key),
            _ => None,
        })
        .collect();
    let record = Key::Shard(shard());
    let mut expected = vec![record];
    expected.extend((0..shard_record(5).pages.get()).map(|page| Key::Page(shard(), page)));
    expected.push(record);
    assert_eq!(written, expected, "the bump, each page fence, the close");
    let stored = client(&store).read::<ShardRecord>(record).unwrap();
    assert_eq!(stored.value(), &shard_record(6));
    assert_eq!(restarted.read(), &stored);
}

#[test]
fn a_commit_between_a_lineage_restart_s_bump_and_its_close_leaves_it_held_with_no_tenure() {
    let last_page = Key::Page(shard(), shard_record(5).pages.get() - 1);
    for behind in [Key::Shard(shard()), last_page] {
        let store = seeded(shard_record(5), handed());
        let other = store.clone();
        let commits = hooked(&store, behind, Point::AfterWrite, move || {
            rewrite(&other, |record| record);
        });
        let mut client = Client::open(commits, MemLog::default()).unwrap();
        let mut card = predecessor_holds();
        let refused = restart()
            .run(&mut client, &sample(), &mut card)
            .expect_err("the close asks for the version that the arm's own bump returned");
        let held = Refused {
            check: Check::Confirm(StoreError::Refused(Refusal::Condition)),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        };
        assert_eq!(refused, held, "a commit behind the write of {behind:?}");
        assert_eq!(card.log, UNLISTED, "{behind:?}");
        assert_eq!(shard_now(&store), shard_record(6), "{behind:?}");
    }
}

/// The handoff target's record at `E = 5`, naming a checkpoint of an earlier session in the layout's slot 1.
fn named() -> ShardRecord {
    let generation = shard_record(5).generation.get() as u32;
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: crate::net::ownership::session_of(generation, 4),
            capture: 3,
            units: 2,
        }),
        cut: 5,
        ..shard_record(5)
    }
}

/// The handoff target's restart over [`named`] and a shard record that a writer outside the host replaces with
/// `replace` of it once the lineage preempt completes: an exact-version write at the tenure the arm's bump made,
/// behind the bump, the reread ahead of the preempt and the preempt, and ahead of the arm's last shard read. `None`
/// leaves the record as the bump wrote it.
fn restarted_with(
    replace: Option<fn(ShardRecord) -> ShardRecord>,
) -> (Result<Restarted, Refused>, Card, Shared) {
    let store = seeded(named(), handed());
    let mut card = predecessor_holds();
    if let Some(replace) = replace {
        let stored = store.clone();
        card.after_lineage = Some(Box::new(move |_| rewrite(&stored, replace)));
    }
    let result = restart().run(&mut client(&store), &sample(), &mut card);
    (result, card, store)
}

/// The lineage arm judges the shard record of its last read, the one its completion fences and reads the warm
/// source from, by step 2's two last checks. A record put in place at the bumped tenure behind the arm's bump that
/// names a checkpoint of a later identity at the volume layout's slot count refuses as the arm's confirmation of
/// `Named`, and so does one that names it in the layout's last slot with one unit past a slot's units, which a
/// judgment by the slot alone would pass. One whose page cap lies one byte below the encoded empty page refuses
/// `Coverage`. Each refusal holds with no flip and the bumped tenure as the recovery hint, follows Report #2 with
/// no further command and leaves every coverage page at the fence it was seeded with.
#[test]
fn a_lineage_restart_refuses_a_record_replaced_behind_its_bump_ahead_of_its_completion() {
    let outside: fn(ShardRecord) -> ShardRecord =
        |record| named_later_at(record, handed().layout.slots);
    let wide: fn(ShardRecord) -> ShardRecord = |record| {
        let layout = handed().layout;
        named_later_of(record, layout.slots - 1, layout.slot_units + 1)
    };
    let narrow: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        page_cap: below_the_empty_page(),
        ..record
    };
    let confirmed = Check::Lineage(Lineage::Confirm(Box::new(Check::Named)));
    let page_cap = Check::Coverage(FenceRefused::Fencing(
        crate::storage::page_coverage::FencingRefusal::PageCap,
    ));
    let unfenced = fences(&seeded(named(), handed()));
    let rows = [
        (outside, confirmed.clone()),
        (wide, confirmed),
        (narrow, page_cap),
    ];
    for (at, (replace, check)) in rows.into_iter().enumerate() {
        let (result, card, store) = restarted_with(Some(replace));
        let refused =
            result.expect_err("the last read's record is refused ahead of the completion");
        let held = Refused {
            check,
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        };
        assert_eq!(refused, held, "row {at}");
        assert_eq!(card.log, UNLISTED, "row {at}: no command after Report #2");
        assert_eq!(
            fences(&store),
            unfenced,
            "row {at}: no coverage page is fenced"
        );
    }
}

/// Control of the last read's judgment: the same restart over a record the layout holds completes through the arm
/// at the bumped tenure behind the same commands, with every coverage page fenced under its session and the
/// checkpoint its last read named as the returned read's and the warm source's. Row 0 leaves the record as the bump
/// wrote it. Row 1 replaces it at the same hook with one that names a later checkpoint in the layout's last slot,
/// which a judgment that refused every changed checkpoint would refuse and a completion on the record the bump
/// committed would not return.
#[test]
fn control_the_same_lineage_restart_over_a_record_the_layout_holds_completes() {
    let inside: fn(ShardRecord) -> ShardRecord =
        |record| named_later_at(record, handed().layout.slots - 1);
    let later = inside(named()).checkpoint;
    let rows = [(None, named().checkpoint), (Some(inside), later)];
    for (at, (replace, checkpoint)) in rows.into_iter().enumerate() {
        let (result, card, store) = restarted_with(replace);
        let restarted = result.expect("the arm completes over a record the layout holds");
        assert!(restarted.lineage(), "row {at}");
        assert_eq!(
            restarted.session().target(),
            Target::of(&shard_record(6)),
            "row {at}"
        );
        assert_eq!(card.log, UNLISTED, "row {at}");
        let fenced = vec![restarted.session().get(); usize::from(named().pages.get())];
        assert_eq!(fences(&store), fenced, "row {at}");
        assert_eq!(restarted.read().value().checkpoint, checkpoint, "row {at}");
        let warm = restarted.warm().map(|source| source.named());
        assert_eq!(warm, checkpoint, "row {at}: the warm source");
    }
}

/// The lineage arm holds the record of its last shard read to the successor rule against the record its own bump
/// committed. A writer outside the product replaces the record once the lineage preempt completes, at the bumped
/// tenure, with one that counts one page where the bump's record counts two and keeps every other member. The
/// second page stands above its first version, with a fence of an earlier session and one entry that one write
/// laid. The arm
/// refuses its reread, `Lineage::Reread` of `Successor(Pages)`, and holds with no flip and the bumped tenure as
/// the recovery hint, behind Report #2 with no further command and with both pages at the bytes they were seeded
/// with.
///
/// A last read that judges the layout and the cap alone goes on to its fence over the replaced record. It fails
/// the check's assertion, which then reads `Coverage` where the fence refuses the count, and the `expect_err`
/// where the fence sizes its coverage from whatever count it is handed. A comparison that stands in the takeover
/// and not in the arm fails the same way.
#[test]
fn a_lineage_restart_refuses_a_record_with_a_page_fewer_put_behind_its_bump() {
    use crate::failover::records::SuccessorRule;
    use crate::storage::store_tests::page;
    let store = seeded(named(), handed());
    invalidated_on_the_last_page(&store, session_at_attempt(&named(), 4));
    let left = [page(&store, 0), page(&store, 1)];
    let mut card = predecessor_holds();
    let stored = store.clone();
    card.after_lineage = Some(Box::new(move |_| rewrite(&stored, a_page_fewer)));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the last read's record counts a page fewer than the bump committed");
    let held = Refused {
        check: Check::Lineage(Lineage::Reread(StoreError::Successor(SuccessorRule::Pages))),
        flip: None,
        recovery: Some(Target::of(&shard_record(6))),
    };
    assert_eq!(refused, held);
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(
        [page(&store, 0), page(&store, 1)],
        left,
        "no coverage page is fenced"
    );
}

/// A record that holds a suffix and names no checkpoint, at the arm's last read. The record that step 1 reads
/// names no checkpoint and holds no suffix. A writer outside the product replaces the record once the lineage
/// preempt completes, at the bumped tenure, with one that keeps every member, appends one suffix of the bumped
/// tenure's session and names no checkpoint. The arm's last read stands ahead of its fence, so the arm refuses
/// `Lineage` of `Reread(Successor(Ancestry))` with no flip and the bumped tenure as the recovery hint, follows
/// Report #2 with no further command and fences no page.
///
/// A last read that judges the layout and the cap alone fences both pages from the record and refuses only at the
/// close, the write a restart over a record that names no checkpoint makes at the version of its bump: `Confirm`
/// of a failed condition. It fails the check's assertion.
#[test]
fn a_lineage_restart_refuses_a_record_with_a_suffix_and_no_checkpoint_put_behind_its_bump() {
    use crate::failover::records::SuccessorRule;
    use crate::failover::restart::tests::with_a_suffix_alone;
    use crate::storage::store_tests::page;
    let store = seeded(shard_record(5), handed());
    let left = [page(&store, 0), page(&store, 1)];
    let mut card = predecessor_holds();
    let stored = store.clone();
    card.after_lineage = Some(Box::new(move |_| rewrite(&stored, with_a_suffix_alone)));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the last read's record holds a suffix and names no checkpoint");
    let held = Refused {
        check: Check::Lineage(Lineage::Reread(StoreError::Successor(
            SuccessorRule::Ancestry,
        ))),
        flip: None,
        recovery: Some(Target::of(&shard_record(6))),
    };
    assert_eq!(refused, held);
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(
        [page(&store, 0), page(&store, 1)],
        left,
        "no coverage page is fenced"
    );
}

/// NOT KEPT: the page count across the arm's rerun, on a host that kept no record. The handoff target's restart
/// runs over a record that a writer outside the product lowers from two pages to one once the lineage preempt
/// completes, as in the case above, and whatever that restart returned, the record then stands at the bumped
/// tenure with one page, the own pair holds, and the second page stands above its first version, with a fence of
/// an earlier session and one entry that one write laid. The rerun runs here under a store client that kept
/// nothing, so it has that count alone. It finds its own pair holding, bumps, preempts itself, fences the one
/// page the record counts and completes at the next tenure with a coverage of one page. The second page keeps
/// its bytes under no fence of that tenure.
///
/// What is lost: an invalidation acknowledged on the second page, for which the fixture's entry stands, is in no
/// coverage that the completed tenure asks. A rerun of the host that kept the committed record is turned down
/// ahead of this (`the_start_behind_a_lineage_restart_turned_down_over_a_lowered_page_count_holds_with_no_bump`);
/// this case is the rerun that kept none.
///
/// The assertion that turns once a coverage page names the count it was written under: the `expect` of a
/// completed rerun becomes an `expect_err`. The fence under a count of one reads page 0, which was written
/// under two pages, and hands no coverage out; the unit that brings the page's count names that refusal.
#[test]
fn not_kept_the_rerun_behind_a_lineage_restart_over_a_lowered_page_count_completes_over_one_page_on_a_host_that_kept_nothing()
 {
    use crate::storage::store_tests::page;
    let store = seeded(named(), handed());
    invalidated_on_the_last_page(&store, session_at_attempt(&named(), 4));
    let left = page(&store, 1);
    let mut card = predecessor_holds();
    let stored = store.clone();
    card.after_lineage = Some(Box::new(move |_| rewrite(&stored, a_page_fewer)));
    drop(restart().run(&mut client(&store), &sample(), &mut card));
    assert_eq!(card.log, UNLISTED, "the arm ran to its last read");
    assert_eq!(
        shard_now(&store),
        a_page_fewer(ShardRecord {
            attempts: 6,
            ..named()
        }),
        "the lowered record stands at the bumped tenure"
    );

    let mut again = Card::new();
    again.entries = card.entries.clone();
    let restarted = restart()
        .run(&mut client(&store), &sample(), &mut again)
        .expect("a rerun that kept nothing completes over the lowered count");
    assert_eq!(
        restarted.session().target(),
        Target::of(&shard_record(7)),
        "the rerun completes one attempt on"
    );
    assert_eq!(
        restarted.fencing().pages().get(),
        1,
        "the coverage counts the one page of the lowered record"
    );
    assert_eq!(
        again.log, FULL,
        "the rerun preempted itself ahead of its fence"
    );
    assert_eq!(
        page(&store, 1),
        left,
        "the page above the count keeps its bytes"
    );
    assert_eq!(
        page(&store, 0).fence,
        session_at_attempt(&named(), 7),
        "the page below the count carries the completed tenure's fence"
    );
}

/// The arm's last shard read judges the record's reach by the successor rule. A record put in place at the
/// bumped tenure once the lineage preempt completes, in single-reach form, with every member the form admits as
/// the bump wrote it, breaks the tenure's rule at an unchanged tenure: the arm refuses `Lineage::Reread` of
/// `Successor(Tenure)`, as it refuses every break, and holds with no flip and the bumped tenure as the recovery
/// hint, behind Report #2 with no further command and no page fenced.
///
/// A last read that compares the page count alone, and a comparison that stands in the takeover and not in the
/// arm, complete on the single-reach record and fail the `expect_err`. A mapping that reads the break as
/// another tenure, `Superseded`, fails the check's assertion.
#[test]
fn a_lineage_restart_refuses_a_record_of_single_reach_form_put_behind_its_bump() {
    use crate::failover::records::SuccessorRule;
    let unfenced = fences(&seeded(named(), handed()));
    let (result, card, store) = restarted_with(Some(of_single_reach));
    let refused =
        result.expect_err("the last read's record is of another reach than the committed one");
    let held = Refused {
        check: Check::Lineage(Lineage::Reread(StoreError::Successor(
            SuccessorRule::Tenure,
        ))),
        flip: None,
        recovery: Some(Target::of(&shard_record(6))),
    };
    assert_eq!(refused, held);
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(fences(&store), unfenced, "no coverage page is fenced");
}

/// The rerun over a record of single-reach form is stable with no comparison of a last read: the restart judges
/// the reach at its first step. Whatever the handoff target's restart returned over the record put in place once
/// its lineage preempt completed, its rerun refuses `Reach` with no flip and no hint, ahead of any device command
/// and any write.
#[test]
fn the_rerun_behind_a_lineage_restart_over_a_record_of_single_reach_form_refuses_the_reach_at_its_first_step()
 {
    use crate::storage::store_tests::stored;
    let (_, card, store) = restarted_with(Some(of_single_reach));
    let before = stored(&store);
    let recorder = Recorder::new(&store);
    let mut rerunner = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let mut again = Card::new();
    again.entries = card.entries.clone();
    let refused = restart()
        .run(&mut rerunner, &sample(), &mut again)
        .expect_err("the shared-reach restart refuses a record of another reach");
    let held = Refused {
        check: Check::Reach(Reach::Instance),
        flip: None,
        recovery: None,
    };
    assert_eq!(refused, held);
    assert!(again.log.is_empty(), "{:?}", again.log);
    assert_eq!(stored(&store), before, "the rerun wrote no record");
    let mut sent = recorder.take().into_iter();
    assert!(
        sent.all(|request| matches!(request, Request::Read(_))),
        "the rerun sent the store no write"
    );
}

/// The standby's exception of the comparison is naming alone. The record the arm's bump committed names a
/// standby, and a writer outside the product replaces it once the lineage preempt completes, at the bumped
/// tenure, with one that names none and keeps every other member. The reconciler's designation names a standby
/// and never clears one (`flip::designated`), so the read is judged with its own standby: it breaks the tenure
/// rule at an unchanged tenure, and the arm refuses `Lineage` of `Reread(Successor(Tenure))` with no flip and the
/// bumped tenure as the recovery hint, follows Report #2 with no further command and fences no page.
///
/// A comparison that sets the standby aside whatever the read names completes the arm on the record and fails
/// the `expect_err`. A mapping that reads the break as another tenure, `Superseded`, fails the check's
/// assertion.
#[test]
fn a_lineage_restart_refuses_a_record_whose_standby_was_cleared_behind_its_bump() {
    use crate::failover::records::SuccessorRule;
    let baseline = ShardRecord {
        standby: Some(standby_host()),
        ..named()
    };
    let store = seeded(baseline, handed());
    let unfenced = fences(&store);
    let mut card = predecessor_holds();
    let stored = store.clone();
    card.after_lineage = Some(Box::new(move |_| {
        rewrite(&stored, |record| {
            assert_eq!(
                record.standby,
                Some(standby_host()),
                "the bump's record names the standby"
            );
            ShardRecord {
                standby: None,
                ..record
            }
        });
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .expect_err("the last read's record names no standby where the bump's record names one");
    let held = Refused {
        check: Check::Lineage(Lineage::Reread(StoreError::Successor(
            SuccessorRule::Tenure,
        ))),
        flip: None,
        recovery: Some(Target::of(&shard_record(6))),
    };
    assert_eq!(refused, held);
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(fences(&store), unfenced, "no coverage page is fenced");
}

/// Control of the comparison against the committed record: each record that a writer of the product may put in
/// place at the bumped tenure behind the arm's bump completes the arm on that record. Row 0 names a standby that
/// the volume record enrolls, as
/// the reconciler's designation writes it (`flip::designated`), which the successor rule alone would refuse as a
/// change of the tenure. Row 1 drops the spare, as the reconciler's retirement of a spare writes it. Row 2 writes
/// the record back at its own value, as a write-back does, so the version moves and the value stands. Row 3 names
/// a later checkpoint in the layout's last slot. Each completes through the arm at the bumped tenure behind the
/// same commands, with every page fenced under its session and the last read's record as the returned read.
///
/// A last read that turns every changed record down fails rows 0, 1 and 3. One that compares versions fails
/// row 2. One that holds the read to the bare successor rule fails row 0. One that compares against the record
/// step 1 read fails every row, since that record holds the tenure ahead of the sequence's own write.
#[test]
fn control_a_lineage_restart_completes_on_each_rightful_successor_of_the_record_its_bump_committed()
{
    let designated: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        standby: Some(standby_host()),
        ..record
    };
    let unspared: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        spare: None,
        ..record
    };
    let same: fn(ShardRecord) -> ShardRecord = |record| record;
    let later: fn(ShardRecord) -> ShardRecord =
        |record| named_later_at(record, handed().layout.slots - 1);
    let committed = ShardRecord {
        attempts: 6,
        ..named()
    };
    assert!(
        committed.spare.is_some(),
        "row 1 drops a spare the record names"
    );
    for (at, replace) in [designated, unspared, same, later].into_iter().enumerate() {
        let (result, card, store) = restarted_with(Some(replace));
        let restarted = result.unwrap_or_else(|refused| {
            panic!(
                "row {at}: the arm completes on each rightful successor of its committed record: {refused:?}"
            )
        });
        assert!(restarted.lineage(), "row {at}");
        assert_eq!(
            restarted.session().target(),
            Target::of(&shard_record(6)),
            "row {at}"
        );
        assert_eq!(card.log, UNLISTED, "row {at}");
        let fenced = vec![restarted.session().get(); usize::from(named().pages.get())];
        assert_eq!(fences(&store), fenced, "row {at}");
        assert_eq!(*restarted.read().value(), replace(committed), "row {at}");
    }
}

/// The lineage arm applies the writer's LSN bound to the record from its last shard read. Under `narrow_writer`
/// it refuses the replacement, whose first suffix ends at `NARROW_LIMIT + 2`, with `Lineage::Confirm` of
/// `PastLimit`, `flip` `None` and the bumped tenure as the recovery hint. The device log ends at Report #2 and
/// every coverage page keeps its seeded fence. With the guard dropped the same restart completes over the same
/// replacement with every page fenced under its session.
#[test]
fn a_lineage_restart_judges_the_final_records_lsn_bound_before_its_warm_source() {
    use crate::storage::store_tests::{NARROW_LIMIT, narrow_writer};
    let crossed: fn(ShardRecord) -> ShardRecord =
        |record| ending_later_at(record, 1, NARROW_LIMIT + 2);
    let unfenced = fences(&seeded(named(), handed()));

    let narrow = narrow_writer();
    let (result, card, store) = restarted_with(Some(crossed));
    let refused = result.expect_err("the narrow writer refuses the last read's record");
    let confirmed = Check::Lineage(Lineage::Confirm(Box::new(Check::PastLimit(past_limit(6)))));
    let held = Refused {
        check: confirmed,
        flip: None,
        recovery: Some(Target::of(&shard_record(6))),
    };
    assert_eq!(refused, held);
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(fences(&store), unfenced, "no coverage page is fenced");
    drop(narrow);

    let (result, card, store) = restarted_with(Some(crossed));
    let restarted = result.expect("this build's writer completes on the same record");
    assert!(restarted.lineage());
    assert_eq!(restarted.session().target(), Target::of(&shard_record(6)));
    assert_eq!(card.log, UNLISTED);
    let fenced = vec![restarted.session().get(); usize::from(named().pages.get())];
    assert_eq!(fences(&store), fenced);
    let read = *restarted.read().value();
    assert_eq!(read, shard_now(&store), "the last read's record");
    assert_eq!(
        (read.cut, read.ancestry.as_slice()[0].end),
        (NARROW_LIMIT - 14, NARROW_LIMIT + 2)
    );
    assert_eq!(read.checkpoint, crossed(named()).checkpoint);
    let warm = restarted.warm().map(|source| source.named());
    assert_eq!(warm, read.checkpoint, "the warm source");
}

/// A Register, a lineage preempt, a Report #2 command or a Report #2 whose bytes fail the parse in the arm holds
/// with no flip, names the bumped target and issues no later command. Each rerun reaches FB from the next `E`: through
/// the arm again while the predecessor holds, and through the self preempt once the failed Report #2 followed a preempt
/// that landed.
#[test]
fn a_failed_step_of_the_arm_holds_and_the_rerun_takes_the_arm_again() {
    let conflict = Failed(Some(DeviceStatus::Nvme(0x83 << 1)));
    type Row = (Option<Fault>, Option<usize>, Check, usize, bool);
    let rows: [Row; 4] = [
        (
            Some(Fault::Register(0x83)),
            None,
            Check::Lineage(Lineage::Register(conflict)),
            5,
            true,
        ),
        (
            Some(Fault::Preempt(0x83)),
            None,
            Check::Lineage(Lineage::Preempt(conflict)),
            6,
            true,
        ),
        (
            None,
            Some(6),
            Check::Lineage(Lineage::Confirm(Box::new(Check::SecondReport(Failed(
                None,
            ))))),
            7,
            false,
        ),
        (
            Some(Fault::ReportTruncated(2)),
            None,
            Check::Lineage(Lineage::Confirm(Box::new(Check::NotSole(
                NotSole::Unreadable,
            )))),
            7,
            false,
        ),
    ];
    for (fault, stop_at, check, issued, again) in rows {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        card.fault = fault;
        card.stop_at = stop_at;
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: check.clone(),
                flip: None,
                recovery: Some(Target::of(&shard_record(6))),
            },
            "{check:?}"
        );
        assert_eq!(card.log, UNLISTED[..issued], "{check:?}");
        assert_eq!(disposition(&check), Disposition::Hold, "{check:?}");
        let entries = card.entries.clone();
        let mut card = Card::new();
        card.entries = entries;
        let rerun = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap();
        assert_eq!(rerun.lineage(), again, "{check:?}");
        assert_eq!(
            rerun.session().target(),
            Target::of(&shard_record(7)),
            "{check:?}"
        );
    }
}

/// The arm preempts only a recorded pair of another host. A holder recorded for this host's own earlier attach, a
/// holder outside the recorded pairs, and a Report with nobody holding keep their refusals with no bump and no
/// preempt: `RecordedHolder` with no flip, the unrecorded-holder refusal with its flip, and `Unheld` with no flip.
#[test]
fn only_a_recorded_holder_of_another_host_takes_the_arm() {
    let earlier = Pair {
        exhid: Exhid::new([0x5e; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((5 << 32) | 5).unwrap(),
    };
    use crate::failover::records::{ERA, EventKind};
    let mut own_earlier = super::tests::volume_record_of(volume_id(), host(), earlier);
    own_earlier.push(EventKind::Detach, host(), ERA);
    let attach = own_earlier.push(EventKind::Attach, host(), ERA).unwrap();
    own_earlier.pairs.push(RecordedPair {
        host: host(),
        pair: own(),
        attach,
        limits: None,
    });
    let rows: [(&str, VolumeRecord, Vec<Registrant>, Check, bool); 3] = [
        (
            "this host's earlier pair",
            own_earlier,
            vec![
                Registrant {
                    holder: false,
                    ..holder(own(), 1)
                },
                holder(earlier, 2),
            ],
            Check::RecordedHolder,
            false,
        ),
        (
            "an unrecorded holder",
            volume_record(),
            vec![
                Registrant {
                    holder: false,
                    ..holder(own(), 1)
                },
                holder(standby_pair(), 2),
            ],
            Check::NotHolding(NotSole::ForeignHolder),
            true,
        ),
        (
            "nobody holds",
            with_standby(),
            vec![
                Registrant {
                    holder: false,
                    ..holder(own(), 1)
                },
                Registrant {
                    holder: false,
                    ..holder(standby_pair(), 2)
                },
            ],
            Check::Unheld,
            false,
        ),
    ];
    for (case, volume, entries, check, flips) in rows {
        let store = seeded(shard_record(4), volume);
        let mut card = Card::new();
        card.entries = entries;
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(refused.check, check, "{case}");
        assert_eq!(refused.flip.is_some(), flips, "{case}");
        assert_eq!(card.log, ARM[..4], "{case}: no command after Report #1");
        assert!(card.preempted.is_empty(), "{case}");
        assert_eq!(shard_now(&store), shard_record(4), "{case}: no bump");
    }
}

/// A record that names another owner, or names this host its standby, deposes the restart before any write and any
/// device command, whoever holds the reservation.
#[test]
fn a_record_naming_another_owner_or_this_host_as_standby_deposes_before_any_command() {
    for (case, record) in [
        (
            "another owner",
            ShardRecord {
                owner: standby_host(),
                ..shard_record(5)
            },
        ),
        (
            "this host as standby",
            ShardRecord {
                owner: standby_host(),
                standby: Some(host()),
                ..shard_record(5)
            },
        ),
    ] {
        let store = seeded(record, handed());
        let mut card = predecessor_holds();
        let refused = restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Deposed, None, None),
            "{case}"
        );
        assert!(card.log.is_empty(), "{case}");
        assert_eq!(shard_now(&store), record, "{case}: no write");
    }
}

/// Control: with the lineage arm planted away, the handoff target's restart refuses `Check::RecordedHolder` at
/// Report #1 and the predecessor keeps the reservation, so the activation the arm passes fails.
#[test]
fn control_a_restart_with_no_lineage_arm_holds_the_handoff_target() {
    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    let refused = with_plant(Plant::NoLineage, || {
        restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err()
    });
    assert_eq!(refused.check, Check::RecordedHolder);
    assert!(card.preempted.is_empty());
    assert_eq!(shard_now(&store), shard_record(5));
}

/// Control of `Plant::ShardRereadBeforeVolume` itself: the planted shard reread is the arm's first request after
/// its Register and is judged where it runs. A store that fails that read refuses the arm as `Lineage::Reread` at
/// the bumped target, and the shard read is the run's last request: no volume reread and no preempt follow it.
#[test]
fn control_a_planted_shard_reread_that_fails_ends_the_arm_before_its_volume_reread() {
    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    let failing = store.clone();
    card.after_register = Some(Box::new(move |_| failing.schedule(Arm::Unavailable)));
    let (result, trace) = with_plant(Plant::ShardRereadBeforeVolume, || traced(&store, &mut card));
    assert_eq!(
        result.unwrap_err(),
        Refused {
            check: Check::Lineage(Lineage::Reread(StoreError::Unavailable)),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        }
    );
    let register = trace
        .iter()
        .position(|request| *request == Request::Device("register"))
        .expect("the arm registered");
    assert_eq!(
        trace[register + 1..],
        [Request::Read(Key::Shard(shard()))],
        "{trace:?}"
    );
    assert!(card.preempted.is_empty());
}

/// `Plant::ShardRereadBeforeVolume` adds one read and takes none away. Over a store that answers every read, an arm
/// that registers issues its volume reread and then its shard reread between its Register and its lineage preempt.
/// The planted run issues the unplanted run's requests and commands, in their order, with one shard read more
/// directly behind the Register, so it reaches the preempt and the fencing boundary through the same two rereads.
#[test]
fn a_planted_shard_reread_stands_ahead_of_the_arms_two_rereads_and_replaces_neither() {
    let shard_read = Request::Read(Key::Shard(shard()));
    let run = |plant: Option<Plant>| {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let (result, trace) = match plant {
            Some(plant) => with_plant(plant, || traced(&store, &mut card)),
            None => traced(&store, &mut card),
        };
        assert!(result.unwrap().lineage(), "{plant:?}");
        assert_eq!(card.preempted, [standby_pair().key], "{plant:?}");
        trace
    };
    let unplanted = run(None);
    let at = |command| {
        unplanted
            .iter()
            .position(|request| *request == Request::Device(command))
            .expect("the arm's command")
    };
    let (register, preempt) = (at("register"), at("lineage"));
    assert_eq!(
        unplanted[register + 1..preempt],
        [Request::Read(Key::Volume(volume_id())), shard_read.clone()],
        "{unplanted:?}"
    );
    let mut expected = unplanted;
    expected.insert(register + 1, shard_read);
    assert_eq!(run(Some(Plant::ShardRereadBeforeVolume)), expected);
}

/// Control: an arm that preempts with no bump, and one that registers and preempts before its bump, each issue the
/// planted commands with a shard read before each preempt, so the reread check passes and only the own-bump order
/// `own_bump_first` rejects them. The unplanted arm passes both checks.
#[test]
fn control_a_preempt_before_or_without_the_bump_fails_the_own_bump_order() {
    let shard_key = Key::Shard(shard());
    for plant in [Plant::NoBump, Plant::PreemptBeforeBump] {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let (_, trace) = with_plant(plant, || traced(&store, &mut card));
        let first_preempt = trace
            .iter()
            .position(|request| *request == Request::Device("lineage"))
            .expect("the plant issued its lineage preempt");
        let bump = trace
            .iter()
            .position(|request| matches!(request, Request::Write(key, _) if *key == shard_key));
        match plant {
            Plant::NoBump => assert_eq!(bump, None, "{trace:?}"),
            _ => assert!(bump.is_some_and(|bump| first_preempt < bump), "{trace:?}"),
        }
        assert!(reread_before_each_preempt(&trace), "{plant:?}: {trace:?}");
        assert!(!own_bump_first(&trace), "{plant:?}: {trace:?}");
    }
    let store = seeded(shard_record(5), handed());
    let (result, trace) = traced(&store, &mut predecessor_holds());
    assert!(result.is_ok() && own_bump_first(&trace) && reread_before_each_preempt(&trace));
}

/// ENDED-NEVER-RETIRES in the arm: a registrant under an ended attach's key that is no recorded pair, beside the
/// predecessor's recorded holder, stays through the arm as it stays through the self preempt. The target bumps,
/// registers, rereads, preempts the predecessor's key and reaches FB with the ended registrant admitted at Report #2.
#[test]
fn an_ended_key_registrant_beside_the_recorded_holder_takes_the_arm() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, Host};
    let mut volume = handed();
    let seq = volume.next;
    volume.next += 1;
    volume.events.push(AttachmentEvent {
        seq,
        kind: EventKind::Ended,
        host: Host::new(host().get() + 7).unwrap(),
        era: ERA,
        instance: Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap()),
    });
    let ended = Pair {
        exhid: Exhid::new([0x77; 16]).unwrap(),
        key: crate::failover::records::attachment_key(seq).unwrap(),
    };
    let store = seeded(shard_record(5), volume);
    let mut card = predecessor_holds();
    card.entries.push(Registrant {
        cntlid: 3,
        pair: ended,
        holder: false,
    });
    let (result, trace) = traced(&store, &mut card);
    let restarted = result.unwrap();
    assert!(restarted.lineage());
    assert_eq!(card.log, UNLISTED);
    assert_eq!(card.preempted, [standby_pair().key]);
    assert!(own_bump_first(&trace), "{trace:?}");
    let admitted = restarted.into_parts().recorded;
    assert!(
        admitted.contains(&ended) && admitted.contains(&own()),
        "{admitted:?}"
    );
}

/// The card's lineage preempt follows the shared reservation table: a registered issuer whose preempt names a key
/// that no longer holds removes that key's registrations and leaves the current holder. A recorded host that takes
/// the reservation after the arm's Register and reread, before its preempt executes, keeps it: Report #2 refuses
/// the arm and the restart holds at the bumped target with no capability.
#[test]
fn a_holder_change_before_the_preempt_executes_refuses_the_arm_at_report_two() {
    let later = Pair {
        exhid: Exhid::new([0x6b; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((6 << 32) | 6).unwrap(),
    };
    let volume = lineage_on(
        volume_id(),
        (standby_host(), standby_pair()),
        &[
            (host(), own()),
            (
                crate::failover::records::Host::new(host().get() + 9).unwrap(),
                later,
            ),
        ],
    );
    let store = seeded(shard_record(5), volume);
    let mut card = predecessor_holds();
    card.after_register = Some(Box::new(move |entries| {
        for entry in entries.iter_mut() {
            entry.holder = false;
        }
        entries.push(holder(later, 4));
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(refused.flip, None);
    assert_eq!(refused.recovery, Some(Target::of(&shard_record(6))));
    assert_eq!(
        refused.check,
        Check::Lineage(Lineage::Confirm(Box::new(Check::RecordedHolder))),
        "Report #2 takes no lineage arm: the recorded holder refuses inside the arm's hold"
    );
    assert_eq!(card.log, UNLISTED);
    assert_eq!(card.preempted, [standby_pair().key]);
    let holders: Vec<Pair> = (card.entries.iter())
        .filter(|entry| entry.holder)
        .map(|entry| entry.pair)
        .collect();
    assert_eq!(holders, [later], "the later holder keeps the reservation");
}

/// A Report #2 of the arm whose observed registrants refuse it, here an unrecorded registrant that joined after the
/// preempt, holds at the bumped target: the arm carries the refusal in `Lineage::Confirm` and requests no flip, and no
/// command follows Report #2; `report::recovery`'s tests read that refusal as `recorded-holder` and `hold`. Outside
/// the arm the same Report #2 refusal requests the flip.
#[test]
fn an_observed_report_two_refusal_of_the_arm_holds_at_the_bumped_target() {
    let stranger = Registrant {
        cntlid: 7,
        pair: crate::storage::gate_fixture::foreign(),
        holder: false,
    };
    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    card.after_lineage = Some(Box::new(move |entries| entries.push(stranger)));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    let observed = Check::NotSole(NotSole::ForeignRegistrant);
    assert_eq!(
        refused,
        Refused {
            check: Check::Lineage(Lineage::Confirm(Box::new(observed.clone()))),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        }
    );
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
    assert_eq!(disposition(&observed), Disposition::Flip, "outside the arm");
}

/// The two ends of the arm after Report #2 that are no hold of an observed Report. A record read that fails after
/// Report #2 holds with the store's error: `admit`'s volume reread of Report #2 refuses `Lineage::Confirm` of
/// `Check::Records`, and the arm's shard reread after it refuses `Lineage::Reread`. Either way the restart returns
/// no capability, requests no flip, names the bumped target and writes no coverage page, where a restart that
/// fenced from its step-1 read would reach FB. A successor's takeover that committed over the bumped tenure and
/// whose enrolled pair holds at Report #2 refuses `Deposed` itself, outside `Lineage::Confirm`, with no flip and no
/// recovery target, so the host ends `Deposed` and holds nothing.
#[test]
fn a_failed_read_after_report_two_holds_and_a_successor_holding_there_deposes_unwrapped() {
    let confirm = Check::Lineage(Lineage::Confirm(Box::new(Check::Records(
        StoreError::Unavailable,
    ))));
    let reread = Check::Lineage(Lineage::Reread(StoreError::Unavailable));
    for (passes, check) in [(0, confirm), (1, reread)] {
        let store = seeded(shard_record(5), handed());
        let mut card = predecessor_holds();
        let failing = store.clone();
        // The first `passes` reads after Report #2 pass, and the next one fails.
        card.after_lineage = Some(Box::new(move |_| {
            for _ in 0..passes {
                failing.schedule(Arm::Pass);
            }
            failing.schedule(Arm::Unavailable);
        }));
        let (result, trace) = traced(&store, &mut card);
        assert_eq!(
            result.unwrap_err(),
            Refused {
                check: check.clone(),
                flip: None,
                recovery: Some(Target::of(&shard_record(6))),
            }
        );
        assert_eq!(card.log, UNLISTED, "{check:?}: no command after Report #2");
        let writes = (trace.iter())
            .filter(|request| matches!(request, Request::Write(..)))
            .count();
        assert_eq!(
            writes, 1,
            "{check:?}: the bump alone, no coverage page write"
        );
    }

    let store = seeded(shard_record(5), handed());
    let mut card = predecessor_holds();
    let moved = store.clone();
    card.after_lineage = Some(Box::new(move |entries| {
        MOVERS[1].1(&moved);
        for entry in entries.iter_mut() {
            entry.holder = entry.pair == standby_pair();
        }
        if !entries.iter().any(|entry| entry.holder) {
            entries.push(holder(standby_pair(), 4));
        }
    }));
    let refused = restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Deposed,
            flip: None,
            recovery: None,
        }
    );
    assert_eq!(card.log, UNLISTED, "no command after Report #2");
}

/// The handoff target's record and Report #1 with `ended` registrants under ended attaches' keys beside the
/// predecessor's recorded holder, each an `Ended` entry of a host of its own; `listed` adds the own pair's record.
fn table(ended: u8, listed: bool) -> (Shared, Card) {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{AttachmentEvent, ERA, EventKind, Host};
    let mut volume = handed();
    let mut card = predecessor_holds();
    if listed {
        card.entries.push(Registrant {
            cntlid: 2,
            holder: false,
            pair: own(),
        });
    }
    for at in 0..ended {
        let seq = volume.next;
        volume.next += 1;
        volume.events.push(AttachmentEvent {
            seq,
            kind: EventKind::Ended,
            host: Host::new(host().get() + 7 + u64::from(at)).unwrap(),
            era: ERA,
            instance: Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap()),
        });
        card.entries.push(Registrant {
            cntlid: 3 + u16::from(at),
            holder: false,
            pair: Pair {
                exhid: Exhid::new([0x70 + at; 16]).unwrap(),
                key: crate::failover::records::attachment_key(seq).unwrap(),
            },
        });
    }
    (seeded(shard_record(5), volume), card)
}

/// `N_reg` of the restart fixture's bounds.
fn n_reg() -> u8 {
    u8::try_from(restart().bounds.registrant_max()).unwrap()
}

/// REGISTER-ROOM: a Report #1 at `N_reg` registrants that lists no record of the own pair refuses the arm before its
/// bump as `Lineage::Full`: no flip, the step-1 target as the recovery hint, no command after Report #1, no Register,
/// no preempt and `E` unchanged. A rerun over the same table refuses the same way.
#[test]
fn a_full_table_without_the_own_pair_holds_before_the_bump() {
    let (store, mut card) = table(n_reg() - 1, false);
    assert_eq!(card.entries.len(), usize::from(n_reg()));
    for run in 0..2 {
        card.log.clear();
        let (result, trace) = traced(&store, &mut card);
        let refused = result.unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: Check::Lineage(Lineage::Full),
                flip: None,
                recovery: Some(Target::of(&shard_record(5))),
            },
            "run {run}"
        );
        assert_eq!(disposition(&refused.check), Disposition::Hold);
        assert_eq!(
            card.log,
            UNLISTED[..4],
            "run {run}: no command after Report #1"
        );
        assert!(card.preempted.is_empty(), "run {run}");
        assert_eq!(card.entries.len(), usize::from(n_reg()), "run {run}");
        assert!(
            !trace
                .iter()
                .any(|request| matches!(request, Request::Write(..))),
            "run {run}: no write: {trace:?}"
        );
        assert_eq!(shard_now(&store), shard_record(5), "run {run}: no bump");
    }
}

/// FULL-ABOVE-HOLDS: a Report #1 one row above `N_reg` with no own Register beside it is judged under `N_reg + 1`
/// and ends in a refusal before the bump, with no command after Report #1 and no write. Every row admitted, the
/// predecessor's recorded holder beside registrations under ended attaches' keys, refuses `Lineage::Full` with no
/// flip; the own pair holding beside admitted rows refuses `Unobserved` with no flip; nobody holding among admitted
/// rows, under a type-2 reservation or none, refuses `Unheld` with no flip; an unknown registrant beside the recorded
/// holder and an unrecorded holder refuse `ForeignHolder`, an unknown registrant beside the own pair holding or
/// beside nobody holding under a type-2 reservation refuses `ForeignRegistrant`, an unknown registrant under no
/// type-2 reservation refuses `ReservationType`, and an own-host row under another key and a count two above the
/// bound refuse `Excess`, each with its flip.
#[test]
fn a_table_one_above_the_bound_holds_only_over_admitted_rows() {
    let unknown = Pair {
        exhid: Exhid::new([0x5a; 16]).unwrap(),
        key: crate::failover::records::attachment_key(900).unwrap(),
    };
    let at = Target::of(&shard_record(5));
    type Row = (&'static str, u8, fn(&mut Card, Pair), Check, Option<Target>);
    let rows: [Row; 11] = [
        (
            "every row admitted",
            n_reg(),
            |_, _| {},
            Check::Lineage(Lineage::Full),
            None,
        ),
        (
            "the own pair holding",
            n_reg(),
            |card, _| {
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false);
                let last = card.entries.last_mut().unwrap();
                (last.pair, last.holder) = (own(), true);
            },
            Check::Unobserved,
            None,
        ),
        (
            "nobody holding",
            n_reg(),
            |card, _| {
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false)
            },
            Check::Unheld,
            None,
        ),
        (
            "no type-2 reservation over admitted rows",
            n_reg(),
            |card, _| {
                card.rtype = 0;
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false)
            },
            Check::Unheld,
            None,
        ),
        (
            "an unknown registrant",
            n_reg(),
            |card, unknown| card.entries.last_mut().unwrap().pair = unknown,
            Check::NotHolding(NotSole::ForeignHolder),
            Some(at),
        ),
        (
            "the own pair holding beside an unknown registrant",
            n_reg(),
            |card, unknown| {
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false);
                card.entries[1].pair = unknown;
                let last = card.entries.last_mut().unwrap();
                (last.pair, last.holder) = (own(), true);
            },
            Check::NotHolding(NotSole::ForeignRegistrant),
            Some(at),
        ),
        (
            "nobody holding beside an unknown registrant",
            n_reg(),
            |card, unknown| {
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false);
                card.entries.last_mut().unwrap().pair = unknown;
            },
            Check::NotHolding(NotSole::ForeignRegistrant),
            Some(at),
        ),
        (
            "no type-2 reservation beside an unknown registrant",
            n_reg(),
            |card, unknown| {
                card.rtype = 0;
                card.entries
                    .iter_mut()
                    .for_each(|entry| entry.holder = false);
                card.entries.last_mut().unwrap().pair = unknown;
            },
            Check::NotHolding(NotSole::ReservationType),
            Some(at),
        ),
        (
            "an unrecorded holder",
            n_reg(),
            |card, unknown| {
                let holder = card.entries.iter_mut().find(|entry| entry.holder).unwrap();
                holder.pair = unknown;
            },
            Check::NotHolding(NotSole::ForeignHolder),
            Some(at),
        ),
        (
            "an own-host row under another key",
            n_reg(),
            |card, unknown| {
                card.entries.last_mut().unwrap().pair = Pair {
                    key: unknown.key,
                    ..own()
                };
            },
            Check::NotHolding(NotSole::Excess),
            Some(at),
        ),
        (
            "two above the bound",
            n_reg() + 1,
            |_, _| {},
            Check::NotHolding(NotSole::Excess),
            Some(at),
        ),
    ];
    for (case, ended, change, check, flip) in rows {
        let (store, mut card) = table(ended, false);
        change(&mut card, unknown);
        assert_eq!(
            card.entries.len(),
            usize::from(ended) + 1,
            "{case}: the table's rows"
        );
        let (result, trace) = traced(&store, &mut card);
        let refused = result.unwrap_err();
        assert_eq!((&refused.check, refused.flip), (&check, flip), "{case}");
        assert_eq!(refused.recovery.is_some(), flip.is_none(), "{case}");
        assert_eq!(
            card.log,
            UNLISTED[..4],
            "{case}: no command after Report #1"
        );
        assert!(
            !trace
                .iter()
                .any(|request| matches!(request, Request::Write(..))),
            "{case}: no write: {trace:?}"
        );
        assert_eq!(shard_now(&store), shard_record(5), "{case}: no bump");
    }
}

/// A full table that already lists the own pair needs no Register, and a table with room for it takes the Register:
/// both take the arm, preempt the predecessor and reach FB at the bumped tenure.
#[test]
fn a_full_table_listing_the_own_pair_and_a_table_with_room_take_the_arm() {
    let rows: [(&str, u8, bool, &[&str]); 2] = [
        (
            "full, own pair listed",
            n_reg() - 2,
            true,
            &["start", "ready", "host", "report", "lineage", "report"],
        ),
        ("room for the Register", n_reg() - 2, false, &UNLISTED),
    ];
    for (case, ended, listed, log) in rows {
        let (store, mut card) = table(ended, listed);
        let at_bound = card.entries.len() == usize::from(n_reg());
        assert_eq!(at_bound, listed, "{case}");
        let (result, trace) = traced(&store, &mut card);
        let restarted = result.unwrap_or_else(|refused| panic!("{case}: {refused:?}"));
        assert!(restarted.lineage(), "{case}");
        assert_eq!(card.log, log, "{case}");
        assert_eq!(card.preempted, [standby_pair().key], "{case}");
        assert!(own_bump_first(&trace), "{case}: {trace:?}");
        assert!(reread_before_each_preempt(&trace), "{case}: {trace:?}");
        assert_eq!(shard_now(&store), shard_record(6), "{case}");
        assert_eq!(
            card.entries.len(),
            usize::from(n_reg()) - 1,
            "{case}: the preempt removed the predecessor's registration"
        );
    }
}

/// An arm that registered into a full table and held, with REGISTER-ROOM planted away so it registers: the table
/// stands at `N_reg + 1` with the own pair's registration holding nothing, and the rerun reads Report #1 as the own
/// Register beside the full table, issues no second Register, preempts the predecessor after its own bump and
/// reaches FB at the next `E` with no flip.
#[test]
fn an_arm_that_registered_into_a_full_table_completes_on_its_rerun() {
    let (store, mut card) = registered_into_a_full_table();
    let (result, trace) = traced(&store, &mut card);
    let restarted = result.unwrap_or_else(|refused| panic!("the rerun refused: {refused:?}"));
    assert!(restarted.lineage());
    assert_eq!(
        card.log,
        ["start", "ready", "host", "report", "lineage", "report"],
        "no second Register"
    );
    assert_eq!(card.preempted, [standby_pair().key]);
    assert!(own_bump_first(&trace), "{trace:?}");
    assert!(reread_before_each_preempt(&trace), "{trace:?}");
    assert_eq!(card.entries.len(), usize::from(n_reg()));
    assert_eq!(shard_now(&store), shard_record(7));
}

/// Control: with the parse of the own Register beside a full table planted away, the rerun over the table an arm
/// left at `N_reg + 1` refuses Report #1 as `NotHolding(Excess)` and requests the flip of the healthy volume, the
/// outcome `parse_above_bound` prevents.
#[test]
fn control_an_arm_that_registers_into_a_full_table_requests_the_flip_on_a_rerun_with_no_beside_parse()
 {
    let (store, mut card) = registered_into_a_full_table();
    let rerun = with_plant(Plant::NoBeside, || {
        restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err()
    });
    assert_eq!(rerun.check, Check::NotHolding(NotSole::Excess));
    assert_eq!(rerun.flip, Some(Target::of(&shard_record(6))));
}

/// The arm's Register into a full table with REGISTER-ROOM planted away, then a failed reread before its preempt: the
/// store at the bumped record and a card over the `N_reg + 1` registrations it left.
fn registered_into_a_full_table() -> (Shared, Card) {
    let (store, mut card) = table(n_reg() - 1, false);
    let failing = store.clone();
    card.after_register = Some(Box::new(move |_| failing.schedule(Arm::Unavailable)));
    let refused = with_plant(Plant::NoRoom, || {
        restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err()
    });
    assert_eq!(
        refused.check,
        Check::Lineage(Lineage::Reread(StoreError::Unavailable))
    );
    assert_eq!(card.entries.len(), usize::from(n_reg()) + 1);
    let entries = card.entries.clone();
    let mut card = Card::new();
    card.entries = entries;
    (store, card)
}

/// The hold of the arm's turn-down reaches the next start of its host. The handoff target's restart is turned
/// down at its last read over a record that a writer outside the product lowered from two pages to one at the
/// bumped tenure, as in the cases above. The next start runs over the same store, through a new client over the
/// same watermark log, with the own pair holding. It holds at the bumped tenure: no flip, no bump, no write, no
/// device command and both pages at the bytes they held, and it reads `records` of the store class `successor`
/// with the next step `hold`.
///
/// A start that judges the record by itself alone bumps, preempts itself, fences the one page and completes over
/// the lowered count, one `E` on: it fails the `expect_err` of the hold.
#[test]
fn the_start_behind_a_lineage_restart_turned_down_over_a_lowered_page_count_holds_with_no_bump() {
    use crate::failover::records::SuccessorRule;
    use crate::failover::report::{
        RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass,
    };
    use crate::storage::store_tests::page;
    let store = seeded(named(), handed());
    invalidated_on_the_last_page(&store, session_at_attempt(&named(), 4));
    let log = MemLog::default();
    let mut card = predecessor_holds();
    let stored = store.clone();
    card.after_lineage = Some(Box::new(move |_| rewrite(&stored, a_page_fewer)));
    let mut arm = Client::open(store.clone(), log.clone()).unwrap();
    let refused = restart()
        .run(&mut arm, &sample(), &mut card)
        .expect_err("the last read's record counts a page fewer than the bump committed");
    let turned = Check::Lineage(Lineage::Reread(StoreError::Successor(SuccessorRule::Pages)));
    assert_eq!(refused.check, turned);
    let stood = shard_now(&store);
    assert_eq!(Target::of(&stood), Target::of(&shard_record(6)));
    let left = [page(&store, 0), page(&store, 1)];

    let recorder = Recorder::new(&store);
    let mut next = Client::open(recorder.clone(), log.clone()).unwrap();
    let mut again = Card::new();
    again.entries = card.entries.clone();
    let result = restart().run(&mut next, &sample(), &mut again);
    assert!(
        result.is_err(),
        "the next start completed over the record the arm turned down, and the record now holds E = {}",
        shard_now(&store).attempts
    );
    let held = result.unwrap_err();
    assert_eq!(
        (held.flip, held.recovery),
        (None, Some(Target::of(&stood))),
        "the start holds at the turned-down tenure: {:?}",
        held.check
    );
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 0);
    status.refuse(RecoveryRefusal::from(&held));
    let part = status.recovery(0);
    assert_eq!(
        (part.check, part.next, part.store),
        (
            Some(RecoveryCheck::Records),
            Some(RecoveryNext::Hold),
            Some(StoreClass::Successor)
        )
    );
    assert_eq!(shard_now(&store), stood, "no bump");
    let sent = recorder.take();
    assert!(
        sent.iter()
            .all(|request| matches!(request, Request::Read(_))),
        "the start sent the store no write: {sent:?}"
    );
    assert!(again.log.is_empty(), "no device command: {:?}", again.log);
    assert_eq!(
        [page(&store, 0), page(&store, 1)],
        left,
        "no coverage page is fenced"
    );
}

/// The arm keeps the record its bump would commit ahead of the bump, and drops it on a definite no alone. The
/// handoff target's restart runs over a journal of its log's writes, and its bump ends in each way:
///
/// - Refused on its condition, the one attempt that was sent, since another incarnation's bump committed first.
///   No attempt of this bump can have landed: the log got two whole records, the keep and its durable drop, and a
///   client that opens next over the log holds no kept record.
/// - Timed out, with the bump committed or not. The log got the keep's one whole record, and the next client
///   holds the record one attempt above the read.
/// - Throttled with the bump committed, so that the client asks again and the second ask loses its condition to
///   the first. Two asks were sent and the client returns `Unknown`, not the refusal: the kept record stays, as
///   for the timed-out bump that committed.
///
/// An arm that keeps behind its bump leaves the next client no record where the reply timed out. One that drops
/// on every refusal of the store drops the record of the throttled bump that committed.
#[test]
fn a_lineage_restart_keeps_the_record_of_its_bump_ahead_of_the_bump_and_drops_it_on_a_definite_no_alone()
 {
    use crate::storage::store::Ask;
    use crate::storage::store::sim::{Asking, Journal};
    let intended = ShardRecord {
        attempts: 6,
        ..shard_record(5)
    };
    let refused = StoreError::Refused(Refusal::Condition);
    for (arm, error, asked, whole, kept) in [
        (None, refused, 1, 2, None),
        (
            Some(Arm::Timeout { commit: false }),
            StoreError::Unknown,
            1,
            1,
            Some(intended),
        ),
        (
            Some(Arm::Timeout { commit: true }),
            StoreError::Unknown,
            1,
            1,
            Some(intended),
        ),
        (
            Some(Arm::Throttled { commit: true }),
            StoreError::Unknown,
            2,
            1,
            Some(intended),
        ),
    ] {
        let store = seeded(shard_record(5), handed());
        let asking = Asking::over(&store).clocked();
        let journal = Journal::default();
        let mut card = predecessor_holds();
        match arm {
            Some(arm) => asking.record.borrow_mut().push_back(arm),
            None => {
                let racing = store.clone();
                card.before_report = Some(Box::new(move || {
                    let mut writer = client(&racing);
                    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    writer.bump(&read).unwrap();
                }));
            }
        }
        let mut restarting = Client::open(asking.clone(), journal.clone()).unwrap();
        // The open's own whole record is no write of the restart.
        drop(journal.take());
        let held = restart()
            .run(&mut restarting, &sample(), &mut card)
            .unwrap_err();
        assert_eq!(held.check, Check::Bump(error), "{arm:?}");
        let asks = asking.asks.borrow();
        assert_eq!(asks.len(), asked, "{arm:?}: the asks of the bump");
        assert!(
            asked == 1 || matches!(asks[1].1, Ask::Rest),
            "{arm:?}: the second ask is the bump's again"
        );
        let wrote = journal.take();
        let records = wrote.iter().filter(|(keys, _)| keys.is_none()).count();
        assert_eq!(records, whole, "{arm:?}: the whole records of the log");
        let reopened = Client::open(store.clone(), journal.log.clone()).unwrap();
        assert_eq!(reopened.turned_down(shard()).copied(), kept, "{arm:?}");
    }
}
