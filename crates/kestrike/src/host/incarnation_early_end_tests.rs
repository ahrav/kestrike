//! The ends of an incarnation ahead of serving that hand the host a final status with a report entry (EARLY-END
//! of `recover`), read where an operator reads them. Each case drives its end through [`incarnate`], takes the
//! status the link's cell holds behind it into a turn of the host's agent, and reads the report that turn seals
//! through the report's reader. The cases of the ends beside them drive those the same way: a request to retire
//! seals the entry of its request (REQUEST-PARK of `recover`), and every other finds no such entry. One case
//! reads the entries of a standby's own held load and of its own serving tenure behind its wait. The builders'
//! tables hold each builder to its own end.

use super::*;
use crate::failover::report::{
    ClockClass, Health, Members, Metadata, RecordedRole, Recovery as Part, RecoveryCheck,
    RecoveryNext, RecoveryOutcome, RecoveryRefusal, Retention, StoreClass, VolumeEntry,
    Withdrawal as Reported, tests::undamaged,
};
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::takeover::tests::fence_owner;
use crate::host::Inbound;
use crate::host::recover::{
    fresh_request_status, fresh_rerun_status, setup_fault_status, short_request_status,
    unsupported_status,
};
use crate::net::ownership::Shard;
use crate::storage::page_coverage::Withdraw;
use crate::storage::{MetadataOutcome, Slot};

/// What one turn of an agent sealed: every entry of the report, its producer gauge and its health bit.
pub(super) struct Sealed {
    pub(super) entries: Vec<VolumeEntry>,
    pub(super) missing: Members,
    pub(super) health: Option<Health>,
}

/// The gauge of a host whose one owned role no sealed entry credits.
const MISSING: Members = Members::Known { used: 1, limit: 1 };

/// One turn of `agent` at `now` over `statuses` and a sync of `store`'s shard record, and what the report it
/// seals reads through the report's reader.
pub(super) fn turned(
    host: (&mut Agent, &[(Host, Partition)]),
    store: &Shared,
    now: u64,
    statuses: &[Status],
) -> Sealed {
    turned_over(host, Some(shard_now(store)), now, statuses)
}

/// [`turned`] over a sync of `record`, or with no sync where there is none.
fn turned_over(
    (agent, placement): (&mut Agent, &[(Host, Partition)]),
    record: Option<ShardRecord>,
    now: u64,
    statuses: &[Status],
) -> Sealed {
    let directory = directory(1, placement);
    let turn = Turn {
        statuses,
        sync: record.as_ref().map(|record| Synced {
            records: std::slice::from_ref(record),
            directory: &directory,
        }),
        clock: clock(now),
        ..Turn::NONE
    };
    let out = agent.turn(now, turn);
    let report = out.report.expect("the turn is due a report");
    let report = Reader::default()
        .accept(&report, reader_key)
        .expect("the reader takes the sealed report");
    Sealed {
        entries: report.entries.to_vec(),
        missing: report.host.producer_missing,
        health: report.host.health,
    }
}

/// The turns of C's agent, each at a count of status periods and over a sync of the record it is given, if any.
type Turns = Rc<dyn Fn(u64, Option<ShardRecord>)>;

/// What each turn sealed, behind the phases of the statuses it took.
type Reports = Rc<RefCell<Vec<(Vec<Phase>, Sealed)>>>;

/// The turns of the agent of C, the standby that `world`'s record names beside its owner, and their reports. A
/// turn takes the status that `link`'s cell holds.
fn turns_of_c(world: &World, link: &'static Link) -> (Turns, Reports) {
    let (agent, placement) = agent_on(c_host(), shard_now(&world.store).owner);
    let (agent, sealed) = (RefCell::new(agent), Reports::default());
    let reports = Rc::clone(&sealed);
    let turns = move |period, record| {
        let statuses: Vec<Status> = link.status.take().into_iter().collect();
        let phases = statuses.iter().map(|status| status.phase).collect();
        let host = (&mut *agent.borrow_mut(), &placement[..]);
        let report = turned_over(host, record, period * STATUS_US, &statuses);
        reports.borrow_mut().push((phases, report));
    };
    (Rc::new(turns), sealed)
}

/// What the agent of the volume's owner seals of one incarnation over `world`: the status the link's cell holds
/// once the incarnation returned, which is its last, taken into the agent's first turn, which is due a report.
fn sealed_behind(world: &World, drive: Drive<'_>) -> (Ran, Status, Sealed) {
    sealed_over(world, &Link::default(), drive)
}

/// [`sealed_behind`] over `link`, for a case whose drive reads the link's cell inside the incarnation.
fn sealed_over(world: &World, link: &Link, drive: Drive<'_>) -> (Ran, Status, Sealed) {
    let ran = incarnation(world, link, drive);
    let last = (link.status.take()).expect("the cell holds the incarnation's last status");
    let (mut agent, placement) = agent_of(world);
    let sealed = turned((&mut agent, &placement), &world.store, STATUS_US, &[last]);
    (ran, last, sealed)
}

/// A link whose cell a drive's hook reads, the status that hook keeps, and the hook: it keeps the status the
/// cell holds at the caller's stop, which runs ahead of a park's first publication. The hook reads the cell and
/// takes nothing from it.
type Watched = (&'static Link, Rc<Cell<Option<Status>>>, Box<dyn FnMut()>);

/// A link, the status kept at the caller's stop and the drive's stopping hook that keeps it.
fn watched() -> Watched {
    let link: &'static Link = Box::leak(Box::default());
    let stopped = Rc::new(Cell::new(None));
    let at_stop = Rc::clone(&stopped);
    (
        link,
        stopped,
        Box::new(move || at_stop.set(*link.status.hold())),
    )
}

/// The entry of an early end for the volume of the incarnation's inputs: the role `Owner`, no tenure, `phase`
/// and the exit label `ended`, with every other field absent or unavailable. A case adds what its end observed.
/// The absent fields are those of the report cases' own fixture, which writes each field out and does not call
/// [`VolumeEntry::unobserved`], so a value that constructor would supply for a field no end observed fails the
/// comparison of the decoded entry.
pub(super) fn early(phase: Phase, ended: Label) -> VolumeEntry {
    let fixed = inputs();
    let volume = fixed.holder().volume;
    VolumeEntry {
        volume,
        shard: fixed.shard(),
        phase: Some(phase),
        ended: Some(ended),
        ..crate::failover::report::tests::bare(volume.as_str(), RecordedRole::Owner)
    }
}

/// The final status of an early end of run 2 that carries `entry`: the entry's phase and exit label, no tenure
/// and `target`.
pub(super) fn final_of(entry: VolumeEntry, target: Option<Target>) -> Status {
    let phase = entry.phase.expect("an early end's entry states its phase");
    Status {
        target,
        entry: Some(entry),
        ended: entry.ended,
        ..Status::idle(entry.shard, entry.volume, run(2), phase)
    }
}

/// A fresh first acquisition whose sequence refuses with no retirement request and reruns hands its host the
/// entry of that refusal. The role read takes two store requests, the sequence's step 1 two more and its
/// enrollment one. So the arm of request 3 fails the step's volume read, which ends `Rerun(Records)`, and an arm
/// of request 6 that sends nothing fails the bump, which ends `Rerun(Unactivated)`. The sealed entry reads the
/// role `owner`, no tenure, the phase `starting`, the label `rerun` and the refusal's recovery part: kind
/// `fresh`, outcome `refused`, the check, the next step `stop`, the store's class, one attempt, and the 100
/// microseconds from the turn clock's first reading, which dates the start, to its second, which dates the
/// status. Every other field reads absent, and the owned role stays missing in the producer gauge. Where the
/// agent's caller holds the cell across every try, the same status returns unpublished to the incarnation's
/// caller. Where the clock's second reading unwinds, the status is handed over dated at the start.
#[test]
fn a_fresh_refusal_that_reruns_hands_over_the_entry_of_its_refusal() {
    let rows = [
        (
            3,
            Arm::Unavailable,
            Rerun::Records,
            RecoveryCheck::Records,
            StoreClass::Unavailable,
        ),
        (
            6,
            Arm::Unsent,
            Rerun::Unactivated,
            RecoveryCheck::Bump,
            StoreClass::Refused,
        ),
    ];
    for (request, arm, rerun, check, store) in rows {
        let world = World::fresh();
        for _ in 1..request {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(arm);
        let (ran, last, sealed) = sealed_behind(&world, Drive::plain());
        let ending = ran.ending.expect("a fresh role runs its sequence");
        assert_eq!(ending.exit, Exit::Rerun(rerun), "{check:?}");
        assert_eq!(ending.left, None, "{check:?}: a rerun does not park");
        assert!(
            ending.unpublished.is_none(),
            "{check:?}: the cell took the final status"
        );
        let refused = Part {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(check),
            next: Some(RecoveryNext::Stop),
            store: Some(store),
            attempts: Some(1),
            age_us: Some(100),
        };
        let entry = VolumeEntry {
            recovery: refused,
            ..early(Phase::Starting, Label::Rerun)
        };
        assert_eq!(sealed.entries, [entry], "{check:?}");
        assert_eq!(last, final_of(entry, None), "{check:?}");
        assert_eq!(
            sealed.missing, MISSING,
            "{check:?}: the entry credits no owned role"
        );

        // The same refusal with the cell held from the vetting step on, which runs ahead of the sequence.
        let world = World::fresh();
        for _ in 1..request {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(arm);
        let link: &'static Link = Box::leak(Box::default());
        let drive = Drive {
            vet: Box::new(move |client, role, volume, shard| {
                std::mem::forget(link.status.hold());
                admitted(client, role, volume, shard)
            }),
            ..Drive::plain()
        };
        let ending = incarnation(&world, link, drive).ending;
        let ending = ending.expect("a fresh role runs its sequence");
        assert_eq!(ending.exit, Exit::Rerun(rerun), "{check:?}");
        assert_eq!(
            ending.unpublished.as_deref(),
            Some(&final_of(entry, None)),
            "{check:?}: a cell that refuses every try"
        );

        // The same refusal where the reading that dates the status, the turn clock's second, unwinds: the status
        // is handed over dated at the start, so its age reads zero.
        let world = World::fresh();
        for _ in 1..request {
            world.store.schedule(Arm::Pass);
        }
        world.store.schedule(arm);
        let drive = Drive {
            reading: Box::new(|reading, _, _| {
                if reading == 2 {
                    std::panic::resume_unwind(Box::new("the turn clock unwound"));
                }
            }),
            ..Drive::plain()
        };
        let (ran, last, sealed) = sealed_behind(&world, drive);
        let ending = ran.ending.expect("a fresh role runs its sequence");
        assert_eq!(ending.exit, Exit::Rerun(rerun), "{check:?}");
        let undated = VolumeEntry {
            recovery: Part {
                age_us: Some(0),
                ..refused
            },
            ..entry
        };
        assert_eq!(sealed.entries, [undated], "{check:?}");
        assert_eq!(last, final_of(undated, None), "{check:?}");
    }
}

/// A bring-up that ends on a setup fault hands its host the entry of that fault. The storage is closed, so the
/// volume's attach refuses and the bring-up ends ahead of its first turn. The sealed entry reads the role
/// `owner`, no tenure, the phase `starting` and the label `fault`, with no recovery part, since the end reads no
/// clock, and every other field absent; the owned role stays missing in the producer gauge. The bring-up hands
/// the status over itself: its caller's settling, which hands over a status a bring-up left unpublished, hands
/// over none. Where the agent's
/// caller holds the cell across every try, the same status returns unpublished to the incarnation's caller. A
/// fresh first acquisition whose bump committed ends the same way over a closed storage, with the same entry.
#[test]
fn a_setup_fault_of_the_bring_up_hands_over_an_entry_with_no_recovery_part() {
    let world = World::warm(false);
    let drive = Drive {
        closed: true,
        ..Drive::plain()
    };
    let (ran, last, sealed) = sealed_behind(&world, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let fault = "volume attach: Closed".to_owned();
    assert_eq!(ending.exit, Exit::Fault(fault));
    assert!(
        ending.unpublished.is_none(),
        "the cell took the final status"
    );
    assert!(
        !ran.events.contains(&"handed"),
        "the bring-up handed the status over itself, and its caller's settling handed over nothing"
    );
    let entry = early(Phase::Starting, Label::Fault);
    assert_eq!(sealed.entries, [entry]);
    assert_eq!(last, final_of(entry, None));
    assert_eq!(sealed.missing, MISSING, "the entry credits no owned role");

    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let drive = Drive {
        closed: true,
        connecting: Box::new(move || std::mem::forget(link.status.hold())),
        ..Drive::plain()
    };
    let ending = incarnation(&world, link, drive).ending;
    let ending = ending.expect("a restart role runs its sequence");
    assert_eq!(
        ending.unpublished.as_deref(),
        Some(&final_of(entry, None)),
        "a cell that refuses every try"
    );

    // The same end behind the tenure of a fresh first acquisition, whose bump committed.
    let world = World::fresh();
    let unbumped = shard_now(&world.store);
    let drive = Drive {
        closed: true,
        ..Drive::plain()
    };
    let (ran, last, sealed) = sealed_behind(&world, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert_eq!(ending.exit, Exit::Fault("volume attach: Closed".to_owned()));
    assert_ne!(
        shard_now(&world.store),
        unbumped,
        "the fresh acquisition's bump committed"
    );
    assert_eq!(sealed.entries, [entry]);
    assert_eq!(last, final_of(entry, None));
    assert_eq!(sealed.missing, MISSING, "the entry credits no owned role");
}

/// A setup fault behind a standby's takeover hands over the same entry, and that entry takes the wait's entry
/// out of the host's reports. C's agent turns over each status the link's cell holds, a status period apart:
/// the `Starting` status in the wait's first view period, the wait's `Standby` status in the takeover's connect,
/// which follows the takeover's write, and the final status behind the incarnation. The storage's facade is
/// already issued, so the bring-up of the takeover's tenure ends on a setup fault. The report sealed behind the
/// wait's status holds the wait's entry, of role `standby`. The report sealed behind the final status holds
/// exactly one entry of the volume, of role `owner` with no tenure, the phase `starting` and the label `fault`,
/// and the gauge counts the role C owns since its takeover as missing. A final status of phase `Standby` seals
/// nothing there, since the agent seals a `Standby` status's entry only under the role of a host that waits, and
/// with no final status the last report still holds the wait's entry.
#[test]
fn a_setup_fault_behind_a_standby_s_takeover_takes_the_wait_s_entry_out_of_the_reports() {
    let world = World::fenced();
    let link: &'static Link = Box::leak(Box::default());
    let witness = standby::witness_of(&world.store);
    let (turn, sealed) = turns_of_c(&world, link);
    let (second, store) = (Rc::clone(&turn), world.store.clone());
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
        turn(1, Some(shard_now(&world.store)));
    };
    let drive = Drive {
        issued: true,
        connecting: Box::new(move || second(2, Some(shard_now(&store)))),
        ..standby::nominated(&mut deliver)
    };
    let ran = incarnation(&world, link, drive);
    turn(3, Some(shard_now(&world.store)));
    let ending = ran.ending.expect("the setup fault ends the incarnation");
    let fault = "storage: the facade is already issued".to_owned();
    assert_eq!(ending.exit, Exit::Fault(fault));
    assert_eq!(
        shard_now(&world.store).owner,
        c_host(),
        "the takeover committed"
    );
    let sealed = sealed.take();
    let taken: Vec<&[Phase]> = sealed.iter().map(|(phases, _)| &phases[..]).collect();
    assert_eq!(
        taken,
        [
            &[Phase::Starting][..],
            &[Phase::Standby],
            &[Phase::Starting]
        ],
        "each status of the cell, in its order"
    );
    let waiting: Vec<_> = (sealed[1].1.entries.iter())
        .map(|entry| (entry.role, entry.phase))
        .collect();
    assert_eq!(
        waiting,
        [(Some(RecordedRole::Standby), Some(Phase::Standby))],
        "the wait's entry, in the report behind its status"
    );
    let last = &sealed[2].1;
    assert_eq!(last.entries, [early(Phase::Starting, Label::Fault)]);
    assert_eq!(last.missing, MISSING, "the entry credits no owned role");
}

/// C's own entry behind the takeovers of its wait takes the place of the wait's entry in its host's reports, and
/// it counts both takeovers. The first nomination names a target one attempt below the record's, so its takeover
/// is refused and the wait goes on. The owner's attach then ends, and the takeover of the second nomination
/// acquires the tenure `(g, 10)`. C's agent turns over each status it takes from the link's cell, with a sync of
/// the record in the two view periods and with none from the takeover's connect on, so its last sync names the
/// former owner. The first report, behind the `Starting` status, holds no entry. The report sealed in the connect
/// holds the wait's entry with the refused takeover. The report sealed in the caller's stop holds one entry, of
/// role `owner` at the tenure, whose recovery part reads a completed takeover, two attempts, and the time from 999,
/// the witness clock's reading at the second takeover's start, to the turn clock's reading that dates the status.
///
/// Where the load is refused for the clock, that entry is the held load's. It first appears in the stop's report,
/// while its status is fresh, under the stale last sync. It stands unchanged in three later reports: one with no
/// sync, sealed past that status's freshness bound, one under a sync that names C owner, and one under a sync that
/// names the former owner its standby, which alone turns the host unhealthy. Where the load is accepted, the entry
/// is the serving tenure's, in the status of its stop turn, the first turn whose owner has an entry.
#[test]
fn a_standby_s_own_entry_behind_its_takeovers_takes_the_place_of_its_wait_s_entry() {
    for held in [true, false] {
        let world = World::standby();
        let link: &'static Link = Box::leak(Box::default());
        let waited = shard_now(&world.store);
        let witness = standby::witness_of(&world.store);
        let mut stale = witness;
        stale.target.attempts -= 1;
        let (turn, sealed) = turns_of_c(&world, link);
        let (connected, stopped) = (Rc::clone(&turn), Rc::clone(&turn));
        let mut period = 0;
        let mut park = || {
            period += 1;
            let nominated = match period {
                1 => stale,
                2 => witness,
                _ => return,
            };
            turn(period, Some(shard_now(&world.store)));
            if period == 2 {
                fence_owner(&world.store);
            }
            assert!(link.inbox.deliver(Inbound::Nominate(nominated)));
        };
        let drive = Drive {
            untrusted: held,
            entered: true,
            park_periods: 3,
            connecting: Box::new(move || connected(3, None)),
            stopping: Box::new(move || stopped(4, None)),
            ..standby::nominated(&mut park)
        };
        let ran = incarnation(&world, link, drive);
        let record = shard_now(&world.store);
        assert_eq!(
            (record.owner, record.standby, record.attempts),
            (c_host(), None, 5),
            "held {held}: the second takeover alone committed"
        );
        if held {
            let beside = ShardRecord {
                standby: Some(waited.owner),
                ..record
            };
            turn(8, None);
            turn(9, Some(record));
            turn(10, Some(beside));
        }
        let sealed = sealed.take();
        let taken: Vec<&[Phase]> = sealed.iter().map(|(phases, _)| &phases[..]).collect();
        let own = if held { Phase::Held } else { Phase::Serving };
        assert_eq!(
            taken[..4],
            [
                &[Phase::Starting][..],
                &[Phase::Standby],
                &[Phase::Standby],
                &[own]
            ],
            "each status of the cell, in its order"
        );
        assert_eq!(sealed[0].1.entries, [], "held {held}: the first report");
        let tenure = |epoch| ActivatedEpoch::new(epoch).map(|epoch| (record.generation, epoch));
        let refused = Part {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Stale),
            next: Some(RecoveryNext::Stop),
            attempts: Some(1),
            ..Part::UNAVAILABLE
        };
        // The turn clock reads 100 microseconds more at each reading, and the last one ahead of this point dates
        // the status.
        let point = if held { "short" } else { "turn" };
        let dated = ran.order.iter().rposition(|&passed| passed == point);
        let ahead = &ran.order[..dated.expect("the point that follows the status's reading")];
        let readings = ahead.iter().filter(|&&passed| passed == "clock").count() as u64;
        let completed = Part {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(2),
            age_us: Some(readings * 100 - 999),
            ..Part::UNAVAILABLE
        };
        let read = |entry: &VolumeEntry| (entry.role, entry.phase, entry.tenure, entry.recovery);
        let entries: Vec<Vec<_>> = (sealed[1..4].iter())
            .map(|(_, report)| report.entries.iter().map(read).collect())
            .collect();
        let (standby, waits) = (Some(RecordedRole::Standby), Some(Phase::Standby));
        assert_eq!(
            entries,
            [
                [(standby, waits, None, Part::UNAVAILABLE)],
                [(standby, waits, tenure(6), refused)],
                [(Some(RecordedRole::Owner), Some(own), tenure(10), completed)]
            ],
            "held {held}: the wait's entry, the same behind the refused takeover, and C's own in its place"
        );
        if held {
            let entry = VolumeEntry {
                tenure: tenure(10),
                metadata: Some(Metadata::Unloadable),
                load_refusal: Some(LoadRefusal::Unrestorable),
                load_cause: Some(LoadCause::Clock),
                clock_class: Some(ClockClass::MissingInput),
                retention: Some(Retention {
                    suffix_wide: Some(0),
                    ..undamaged(0)
                }),
                served: Some(0),
                recovery: completed,
                ..early(Phase::Held, Label::Held)
            };
            let read: Vec<_> = (sealed[3..].iter())
                .map(|(_, report)| (&report.entries[..], report.health))
                .collect();
            let (healthy, unhealthy) = (Some(Health::Healthy), Some(Health::Unhealthy));
            assert_eq!(
                read,
                [
                    (&[entry][..], healthy),
                    (&[entry], healthy),
                    (&[entry], healthy),
                    (&[entry], unhealthy)
                ],
                "the held load's entry under each sync"
            );
        }
    }
}

/// A bring-up that holds short of `Live` over a root of an unsupported version hands its host the entry of that
/// hold. The record names no checkpoint, so the restart attaches cold, and the version field of both roots is
/// damaged, so the probe reads `Unsupported` and the bring-up holds with no refused load. The sealed entry reads
/// the role `owner`, no tenure, the phase `recovering` of an authority that stands, the label `held`, metadata
/// `unsupported` and the recovery part of the restart that acquired the tenure: kind `restart`, outcome
/// `completed`, one attempt, and the time from the turn clock's first reading, which dates the start, to the
/// rise's last one, at 100 microseconds a reading. Every other field reads absent and the owned role stays
/// missing in the producer gauge. The status carries the tenure's `(g, owner, E)` as its target, and its label
/// reads the process held to the host-health rule: the record names a standby on another host, so the report's
/// health bit reads unhealthy. The bring-up hands the status over itself, and its caller's settling hands over
/// none. Where the agent's caller holds the cell across every try, the same status returns unpublished to the
/// incarnation's caller.
#[test]
fn a_hold_short_of_live_over_an_unsupported_root_hands_over_the_entry_of_that_hold() {
    let world = cold();
    let media = world.media.as_ref().expect("the warm volume's media");
    for slot in [0, crate::storage::IO_UNIT] {
        media.borrow_mut()[slot + 8] ^= 0x07;
    }
    let (ran, last, sealed) = sealed_behind(&world, Drive::plain());
    // The count of the turn clock's readings up to the point where the driver took the short bring-up.
    let rise = ran.order.iter().take_while(|&&point| point != "short");
    let rose = rise.filter(|&&point| point == "clock").count() as u64;
    assert!(
        ran.order.contains(&"short"),
        "premise: the rise ended short"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    let Exit::Held { recovery: target } = ending.exit else {
        panic!("the bring-up ended {:?}", ending.exit);
    };
    assert_eq!(
        first_word(&ending.open),
        "MetadataOutcome::Unsupported",
        "premise: the root's outcome"
    );
    assert!(
        ending.unpublished.is_none(),
        "the cell took the final status"
    );
    assert!(
        !ran.events.contains(&"handed"),
        "the bring-up handed the status over itself, and its caller's settling handed over nothing"
    );
    assert!(rose > 1, "premise: the rise read the turn clock");
    let completed = Part {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(1),
        age_us: Some((rose - 1) * 100),
        ..Part::UNAVAILABLE
    };
    let entry = VolumeEntry {
        metadata: Some(Metadata::Unsupported),
        recovery: completed,
        ..early(Phase::Recovering, Label::Held)
    };
    assert_eq!(sealed.entries, [entry]);
    assert_eq!(last, final_of(entry, Some(target)));
    assert_eq!(sealed.missing, MISSING, "the entry credits no owned role");
    assert_eq!(
        sealed.health,
        Some(Health::Unhealthy),
        "the label held reads the process held"
    );

    // The same hold with the cell held from the restart's connect on: the rise reads the turn clock as often,
    // so the status that returns unpublished is the one above.
    let world = cold();
    let media = world.media.as_ref().expect("the warm volume's media");
    for slot in [0, crate::storage::IO_UNIT] {
        media.borrow_mut()[slot + 8] ^= 0x07;
    }
    let link: &'static Link = Box::leak(Box::default());
    let drive = Drive {
        connecting: Box::new(move || std::mem::forget(link.status.hold())),
        ..Drive::plain()
    };
    let ending = incarnation(&world, link, drive).ending;
    let ending = ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Held { recovery: target });
    assert_eq!(
        ending.unpublished.as_deref(),
        Some(&final_of(entry, Some(target))),
        "a cell that refuses every try"
    );
}

/// A fresh first acquisition that refuses with a request to retire hands over no final status: its park
/// publishes the parked status of that request, so the report holds the request's entry of the volume, which
/// names no tenure. The producer gauge reads no owned role missing behind it: the agent counts a parked entry
/// as its role's, since the process that parks still runs. The connect refuses here, and the acquisition
/// retires behind its bump. At the caller's stop, which runs ahead of the park's first publication, the cell
/// still holds the `Starting` status, which carries no entry: the parked status replaced no final one. Where the
/// reading that dates the status, the turn clock's second, unwinds, the incarnation ends on the same request and
/// parks on the same status dated at the start, so its age reads zero.
#[test]
fn a_fresh_refusal_that_asks_to_retire_seals_the_entry_of_its_request() {
    let world = World::fresh();
    let (link, stopped, stopping) = watched();
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        stopping,
        ..Drive::plain()
    };
    let (ran, last, sealed) = sealed_over(&world, link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    let ahead = stopped.get().expect("the cell held a status at the stop");
    assert_eq!(
        (ahead.phase, ahead.entry),
        (Phase::Starting, None),
        "ahead of the park"
    );
    assert_eq!(last, refused_connect_request(&world.store));
    assert_eq!(
        sealed.entries,
        [fresh_request_entry(RecoveryCheck::HostId, None)]
    );
    assert_eq!(sealed.missing, Members::Known { used: 0, limit: 1 });

    let world = World::fresh();
    let drive = Drive {
        refused: Some(SpdkAttachError::Connect),
        reading: Box::new(|reading, _, _| {
            if reading == 2 {
                std::panic::resume_unwind(Box::new("the turn clock unwound"));
            }
        }),
        ..Drive::plain()
    };
    let (ran, last, sealed) = sealed_behind(&world, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    let undated = VolumeEntry {
        recovery: Part {
            age_us: Some(0),
            ..fresh_request_entry(RecoveryCheck::HostId, None).recovery
        },
        ..fresh_request_entry(RecoveryCheck::HostId, None)
    };
    let target = Target::of(&shard_now(&world.store));
    assert_eq!(
        (ending.exit, ending.left, ran.custody),
        (
            Exit::Retire(target),
            Some(Exit::Stopped),
            Some(Handed::Refused)
        ),
        "the request, its park and its stop stand behind the reading that unwound"
    );
    assert_eq!(last, final_of(undated, Some(target)));
    assert_eq!(sealed.entries, [undated]);
}

/// A fault outside the bring-up's setup hands over no final status. The caller's vetting step refuses the
/// records, so the incarnation ends with a fault ahead of its sequence: the cell holds its `Starting` status,
/// which carries no entry, and the report holds no entry of the volume.
#[test]
fn a_fault_ahead_of_the_sequence_seals_no_entry() {
    let world = World::warm(false);
    let drive = Drive {
        vet: Box::new(|_, _, _, _| Err("the step refuses".to_owned())),
        ..Drive::plain()
    };
    let (ran, last, sealed) = sealed_behind(&world, drive);
    let ending = ran.ending.expect("the refused records end the incarnation");
    assert!(matches!(ending.exit, Exit::Fault(_)), "{:?}", ending.exit);
    assert_eq!((last.phase, last.entry), (Phase::Starting, None));
    assert_eq!(sealed.entries, []);
    assert_eq!(sealed.missing, MISSING);
}

/// An agent handed an incarnation's `Starting` status alone seals no entry of the volume. The link side takes the
/// status the cell holds at the restart's connect, which carries no entry and no exit label, and the agent is
/// handed nothing else of the run: the report holds no entry of the volume, and the gauge counts the volume
/// missing.
#[test]
fn a_process_that_ended_behind_its_starting_status_alone_seals_no_entry() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let taken = Rc::new(Cell::new(None));
    let took = Rc::clone(&taken);
    let drive = Drive {
        connecting: Box::new(move || took.set(link.status.take())),
        ..Drive::plain()
    };
    let _served = incarnation(&world, link, drive);
    let starting: Status = taken.get().expect("the cell held a status at the connect");
    assert_eq!(
        (starting.phase, starting.entry, starting.ended),
        (Phase::Starting, None, None)
    );
    let (mut agent, placement) = agent_of(&world);
    let sealed = turned(
        (&mut agent, &placement),
        &world.store,
        STATUS_US,
        &[starting],
    );
    assert_eq!(sealed.entries, []);
    assert_eq!(sealed.missing, MISSING);
}

/// One rise over the warm volume: its world and its drive.
type Rise = fn() -> (World, Drive<'static>);

/// A rise over a root of another outcome than `Unsupported` seals no entry of an early end: no entry that
/// names no tenure. Each row states the root's outcome by the first word of the refused open's cause, or
/// `opened` for an open that was accepted, the phase of the incarnation's last status and the entries the
/// report holds of the volume. A root that opens brings its owner `Live`, whose statuses name its tenure. A
/// root another build formatted ends with a request to retire, whose park publishes the entry of that request,
/// which names the bring-up's tenure. A warm load that
/// ends refused is `Unloadable`: behind a refusal the cold fallback drops, no final status is handed over, and a
/// load refused for the clock hands over the held load's entry, at the tenure's `(g, 2E)`. A stop request
/// during the bootstrap holds with no refused load over a root that is still `Bootstrapping`, and hands over
/// nothing. In each row the status the cell holds at the caller's stop, which runs ahead of any park, carries
/// no entry that names no tenure either, so a park's status replaced no early end's.
#[test]
fn a_rise_over_a_root_of_another_outcome_seals_no_entry_of_an_early_end() {
    let rows: [(&str, Rise, Phase, usize); 5] = [
        (
            "opened",
            || (World::warm(false), Drive::plain()),
            Phase::Serving,
            0,
        ),
        (
            "MetadataOutcome::ForeignFormat",
            || {
                let world = World::warm(false);
                earlier_format(world.media.as_ref().expect("the warm volume's media"));
                (world, Drive::plain())
            },
            Phase::Parked,
            1,
        ),
        (
            "LoadRefusal::StaleWrite",
            || (World::warm(true), Drive::plain()),
            Phase::Starting,
            0,
        ),
        (
            "LoadRefusal::Unrestorable",
            || {
                let drive = Drive {
                    untrusted: true,
                    ..Drive::plain()
                };
                (World::warm(false), drive)
            },
            Phase::Held,
            1,
        ),
        (
            "MetadataOutcome::Bootstrapping",
            || {
                let drive = Drive {
                    stop_at_connect: true,
                    ..Drive::plain()
                };
                (World::warm(false), drive)
            },
            Phase::Starting,
            0,
        ),
    ];
    for (outcome, rise, phase, entries) in rows {
        let (world, mut drive) = rise();
        let (link, stopped, stopping) = watched();
        drive.stopping = stopping;
        let (ran, last, sealed) = sealed_over(&world, link, drive);
        let ending = ran.ending.as_ref();
        let ending = ending.expect("a restart role runs its sequence");
        let cause = match &ending.open {
            Opening::Refused(_) => first_word(&ending.open),
            _ => "opened".to_owned(),
        };
        assert_eq!(cause, outcome, "premise: the root's outcome");
        let ahead = stopped.get().expect("the cell held a status at the stop");
        assert!(
            ahead.entry.is_none_or(|entry| entry.tenure.is_some()),
            "{outcome}: at the stop, ahead of any park, the cell held {ahead:?}"
        );
        assert_eq!(last.phase, phase, "{outcome}");
        assert_eq!(sealed.entries.len(), entries, "{outcome}");
        assert!(
            sealed.entries.iter().all(|entry| entry.tenure.is_some()),
            "{outcome}: {:?}",
            sealed.entries
        );
        let retires = matches!(ending.exit, Exit::Retire(_));
        let foreign = outcome == "MetadataOutcome::ForeignFormat";
        assert_eq!(retires, foreign, "{outcome}: premise: the one request");
        if retires {
            let request = foreign_format_entry(&ran, &shard_now(&world.store));
            assert_eq!(sealed.entries, [request], "{outcome}");
            let (firing, _) = crate::failover::report::alarm_tests::report_rows_firing(request);
            assert_eq!(
                firing,
                [("retirement-by-format".to_owned(), 1)],
                "{outcome}: the alarm rows over the park's entry"
            );
        }
    }
}

/// The volume's recovery status behind one attempt of `kind` that `refusal` ended.
fn refused(kind: RecoveryKind, refusal: RecoveryRefusal) -> RecoveryStatus {
    let mut status = running(kind);
    status.refuse(refusal);
    status
}

/// The volume's recovery status behind one attempt of `kind` that no refusal ended, as a sequence that unwound
/// leaves it.
fn running(kind: RecoveryKind) -> RecoveryStatus {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(kind, 0);
    status
}

/// The builder of a fresh refusal's final status builds one for its two reruns and for no other end. A failed
/// read of the sequence's step 1 and a bump the client did not send each give the status of their rerun, whose
/// recovery part is the refusal's at the reading it is given: its check, its next step and the store class of a
/// check that has one. A refusal that asks for a restart is handed over with that next step, under either rerun:
/// a step 1 that found the volume's restart due, which names no store result, and a confirming read that failed
/// behind the bump. No status is built for a restart role's refusal
/// that reruns the same way, for a refusal that ends deposed, for either refusal that parks (a coverage refusal
/// that recurs, and a record of another reach, which runs no sequence), for a request to retire, for a refusal
/// whose end unwound as its clock or its connector dropped, or for an end with no refusal: a sequence that
/// unwound, a role read that failed ahead of any attempt, and an attempt that still runs.
#[test]
fn the_final_status_of_a_fresh_refusal_is_built_for_its_two_reruns_alone() {
    let fixed = inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let at = Target::of(&fresh_tests::shard_record(0));
    let fresh_refusal = |check: fresh::Check, flip: Option<Target>| {
        refused(
            RecoveryKind::Fresh,
            RecoveryRefusal::from(&fresh::Refused { check, flip }),
        )
    };
    let unread = StoreError::Unavailable;
    let unsent = StoreError::Refused(crate::storage::store::Refusal::Unsent);
    let (stop, again) = (RecoveryNext::Stop, RecoveryNext::Restart);
    let built = [
        (
            Rerun::Records,
            fresh::Check::Records(unread),
            (RecoveryCheck::Records, stop, Some(StoreClass::Unavailable)),
        ),
        (
            Rerun::Unactivated,
            fresh::Check::Bump(unsent),
            (RecoveryCheck::Bump, stop, Some(StoreClass::Refused)),
        ),
        (
            Rerun::Records,
            fresh::Check::Restart,
            (RecoveryCheck::Restart, again, None),
        ),
        (
            Rerun::Unactivated,
            fresh::Check::Confirm(unread),
            (RecoveryCheck::Confirm, again, Some(StoreClass::Unavailable)),
        ),
    ];
    for (rerun, check, (class, next, store)) in built {
        let exit = Exit::Rerun(rerun);
        let status = fresh_rerun_status(key, &exit, &fresh_refusal(check, None), 7);
        let part = Part {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(class),
            next: Some(next),
            store,
            attempts: Some(1),
            age_us: Some(7),
        };
        let entry = VolumeEntry {
            recovery: part,
            ..early(Phase::Starting, Label::Rerun)
        };
        assert_eq!(status, Some(final_of(entry, None)), "{rerun:?} {class:?}");
    }
    let recurs = fresh::Check::Fence(Withdraw::Malformed { page: 0 });
    let reach = SingleReachCheck::Reach(Reach::Instance);
    let restart_refusal = RecoveryRefusal::from(&restart::Refused {
        check: restart::Check::Records(unread),
        flip: None,
        recovery: None,
    });
    let register = fresh::Check::Register(restart::Failed(None));
    let none = [
        (
            "a restart role's refusal",
            Exit::Rerun(Rerun::Records),
            refused(RecoveryKind::Restart, restart_refusal),
        ),
        (
            "a refusal that ends deposed",
            Exit::Deposed,
            fresh_refusal(fresh::Check::Deposed, None),
        ),
        (
            "a coverage refusal that recurs",
            Exit::Refused(Refusal::Fresh(recurs.clone())),
            fresh_refusal(recurs, None),
        ),
        (
            "a record of another reach",
            Exit::Refused(Refusal::SingleReach(reach)),
            RecoveryStatus::NO_ATTEMPT,
        ),
        (
            "a request to retire",
            Exit::Retire(at),
            fresh_refusal(register, Some(at)),
        ),
        (
            "a sequence that unwound",
            Exit::Rerun(Rerun::Unwound),
            running(RecoveryKind::Fresh),
        ),
        (
            "a refusal whose end unwound",
            Exit::Rerun(Rerun::Unwound),
            fresh_refusal(fresh::Check::Records(unread), None),
        ),
        (
            "a role read that failed",
            Exit::Rerun(Rerun::Records),
            RecoveryStatus::NO_ATTEMPT,
        ),
        (
            "an attempt that still runs",
            Exit::Rerun(Rerun::Unactivated),
            running(RecoveryKind::Fresh),
        ),
    ];
    for (end, exit, recovery) in none {
        assert_eq!(fresh_rerun_status(key, &exit, &recovery, 7), None, "{end}");
    }
}

/// The builders of a bring-up's two early ends each build for their own end alone. A setup fault's status is
/// built for a fault and for no other exit a start-up ends with. A hold's status is built for a hold
/// over a root of an unsupported version, under the phase the duties' publication states for the
/// rise's authority state (`recovering` ahead of the boundary and behind it, `withdrawn`, `closing`), with the
/// tenure's `(g, owner, E)` as its target and the recovery part dated at the reading it is given. It is not
/// built under an authority that serves, which no rise short of `Live` reads, for a root of another outcome, a
/// refused load's and each other outcome a single-reach or a damaged root holds a bring-up on among them, or for
/// another exit over the same root.
#[test]
fn the_final_status_of_a_bring_up_s_early_end_is_built_for_its_own_end_alone() {
    let fixed = inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let at = Target::of(&fresh_tests::shard_record(1));
    let held = Exit::Held { recovery: at };
    let fault = Exit::Fault("volume attach: Closed".to_owned());
    let faulted = final_of(early(Phase::Starting, Label::Fault), None);
    assert_eq!(setup_fault_status(key, &fault), Some(faulted));
    for exit in [held.clone(), Exit::Rerun(Rerun::Unwound)] {
        assert_eq!(setup_fault_status(key, &exit), None, "{exit:?}");
    }

    let mut completed = running(RecoveryKind::Restart);
    completed.complete();
    let unsupported = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    let build = |exit: &Exit, state, metadata| {
        unsupported_status(key, exit, (state, metadata), completed, 7)
    };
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
            metadata: Some(Metadata::Unsupported),
            recovery: part,
            ..early(phase, Label::Held)
        };
        let status = build(&held, state, unsupported);
        assert_eq!(status, Some(final_of(entry, Some(at))), "{state:?}");
    }
    let serving = build(&held, State::Serving, unsupported);
    assert_eq!(serving, None, "an authority that serves");
    let foreign = MetadataOutcome::ForeignFormat {
        slot: Slot::A,
        version: 0x8003,
    };
    let others = [
        MetadataOutcome::Open,
        foreign,
        MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
        MetadataOutcome::Bootstrapping,
        MetadataOutcome::OtherDevice,
        MetadataOutcome::BlankDevice,
        MetadataOutcome::FormatMismatch,
        MetadataOutcome::SlotUnreadable { slot: Slot::A },
        MetadataOutcome::Unformatted,
        MetadataOutcome::TiedRoots,
    ];
    for metadata in others {
        let status = build(&held, State::Recovering, metadata);
        assert_eq!(status, None, "{metadata:?}");
    }
    let retiring = build(&Exit::Retire(at), State::Recovering, unsupported);
    assert_eq!(retiring, None, "a request to retire");
}

/// The row `metadata-unsupported` over the entries that the host's own builders make, which name no tenure.
/// The decision on the row rules that it reads the label `unsupported` in phase `recovering`, `withdrawn` and
/// `closing`, on one report, and the catalog that a run of matching reports is one firing. The entry of a hold
/// over an unsupported root fires the row once in each of the three phases, which are the phases the
/// builder's table above states for it. Three successive reports that carry that entry in phase `recovering`,
/// then `closing`, then `withdrawn` fire the row once, on the first report: a row that names two phases ends
/// its run at the closing entry and fires twice, and so does this row beside a second row that reads the
/// phase `closing` in its place. The entry of a first format held back under a closed authority reads
/// `unformatted` in phase `closing`, as its builder's table states, and names no tenure either. It fires
/// neither this row nor `first-format-held`: a row that read every entry of phase `closing` with no tenure as
/// an unsupported root fires on it, while the catalog's own table of labels and phases, whose entries name a
/// tenure, stays silent under such a row.
#[test]
fn the_row_of_an_unsupported_root_fires_once_over_a_hold_s_own_entries_of_three_phases_and_on_no_held_back_format()
 {
    use crate::failover::report::alarm_tests::fired_on_entries as fired;
    use crate::host::recover::held_back_status;
    let fixed = inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let at = Target::of(&fresh_tests::shard_record(1));
    let held = Exit::Held { recovery: at };
    let mut completed = running(RecoveryKind::Restart);
    completed.complete();
    let root = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    let own = |status: Option<Status>| {
        let status = status.expect("the hold's final status");
        status.entry.expect("the final status holds an entry")
    };
    let phases = [
        (State::Recovering, Phase::Recovering),
        (State::Closed, Phase::Closing),
        (State::Withdrawn, Phase::Withdrawn),
    ];
    let entries = phases.map(|(state, phase)| {
        let entry = own(unsupported_status(key, &held, (state, root), completed, 7));
        assert_eq!(
            (entry.metadata, entry.phase, entry.tenure),
            (Some(Metadata::Unsupported), Some(phase), None),
            "{state:?}"
        );
        assert_eq!(fired("metadata-unsupported", &[entry]), 1, "{state:?}");
        entry
    });
    let first = fired("metadata-unsupported", &entries[..1]);
    assert_eq!(first, 1, "the first report of the three");
    let whole = fired("metadata-unsupported", &entries);
    assert_eq!(
        whole, 1,
        "one run of matching reports across the three phases"
    );
    let held_back = own(held_back_status(key, &held, State::Closed, completed, 7));
    assert_eq!(
        (held_back.metadata, held_back.phase, held_back.tenure),
        (Some(Metadata::Unformatted), Some(Phase::Closing), None)
    );
    for id in ["metadata-unsupported", "first-format-held"] {
        assert_eq!(fired(id, &[held_back]), 0, "{id}");
    }
}

/// The final status of a fresh first acquisition whose bump the client did not send and that reruns, as that
/// end's own builder makes it (`recover::fresh_rerun_status`) for the run `key` names: from the recovery
/// status that one refused attempt of kind `fresh` leaves, read at the time its attempt started. Its entry
/// reads kind `fresh`, outcome `refused` and the next step `stop`. A store request that the class refused ends
/// no cycle (`CycleEnd::of`), so an owner's process behind this refusal exits as a rerun and its supervisor
/// starts the next one; behind a read of the records that failed as unavailable, the sequence's other rerun,
/// that process's cycle ends and no successor follows. The cases of a supervised host's sealed reports,
/// which stand outside the host module, lay the status out as a frame of a stub child that exits as a rerun.
pub(crate) fn fresh_refusal_final(key: (&Holder, Shard, Run)) -> Status {
    let refusal = fresh::Refused {
        check: fresh::Check::Bump(StoreError::Refused(crate::storage::store::Refusal::Unsent)),
        flip: None,
    };
    let recovery = refused(RecoveryKind::Fresh, RecoveryRefusal::from(&refusal));
    let exit = Exit::Rerun(Rerun::Unactivated);
    fresh_rerun_status(key, &exit, &recovery, 0).expect("a fresh refusal's final status")
}

/// The final status of a bring-up that held short of `Live` under the authority state and over the root's
/// outcome that `risen` gives, as that end's own builder makes it (`recover::unsupported_status`) for the run
/// `key` names: behind a restart's sequence that completed, read at the time its attempt started, with the
/// tenure of the holder's own host as its target. `None` where the builder builds no status, as over a root
/// that reads open. For the cases of a supervised host's sealed reports, as [`fresh_refusal_final`] is.
pub(crate) fn short_rise_final(
    key: (&Holder, Shard, Run),
    risen: (State, MetadataOutcome),
) -> Option<Status> {
    let acquired = Target {
        owner: key.0.host,
        ..Target::of(&fresh_tests::shard_record(1))
    };
    let held = Exit::Held { recovery: acquired };
    let mut completed = running(RecoveryKind::Restart);
    completed.complete();
    unsupported_status(key, &held, risen, completed, 0)
}

#[path = "incarnation_held_back_status_tests.rs"]
mod held_back;

/// The builders of the parked status of a request to retire each build for their own end alone (REQUEST-PARK of
/// `recover`). A fresh acquisition's is built for a request behind a refused attempt of kind `fresh`: the
/// request's `(g, owner, E)` as its target and the refusal's recovery part at the reading it is given, with the
/// store class of a check that has one. It is not built for a restart role's request, which its incarnation
/// hands to its caller, for another exit behind the same refusal, or for a request with no refused attempt
/// behind it. A bring-up's is built for a request alone, and its entry reads what the builder is given of the
/// owner in custody: under an authority that stands, the tenure, the state and the metadata with no flip flag
/// and no withdrawal, and under one that withdrew with a flip request, the state `withdrawn`, the flag set and
/// the withdrawal's cause.
#[test]
fn the_parked_status_of_a_request_to_retire_is_built_for_its_own_end_alone() {
    let fixed = inputs();
    let key = (fixed.holder(), fixed.shard(), run(2));
    let record = fresh_tests::shard_record(1);
    let at = Target::of(&record);
    let (retire, held) = (Exit::Retire(at), Exit::Held { recovery: at });
    let asks = |check: fresh::Check| {
        let flip = Some(at);
        let refusal = RecoveryRefusal::from(&fresh::Refused { check, flip });
        refused(RecoveryKind::Fresh, refusal)
    };
    let register = || fresh::Check::Register(restart::Failed(None));
    let unknown = fresh::Check::Bump(StoreError::Unknown);
    let built = [
        (register(), RecoveryCheck::Register, None),
        (unknown, RecoveryCheck::Bump, Some(StoreClass::Unknown)),
    ];
    for (check, class, store) in built {
        let part = Part {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(class),
            next: Some(RecoveryNext::Flip),
            store,
            attempts: Some(1),
            age_us: Some(7),
        };
        let entry = VolumeEntry {
            recovery: part,
            ..early(Phase::Parked, Label::Retire)
        };
        let status = fresh_request_status(key, &retire, &asks(check), 7);
        assert_eq!(status, Some(final_of(entry, Some(at))), "{class:?}");
    }
    let restart_refusal = RecoveryRefusal::from(&restart::Refused {
        check: restart::Check::Records(StoreError::Unavailable),
        flip: Some(at),
        recovery: None,
    });
    let none = [
        (
            "a restart role's request",
            retire.clone(),
            refused(RecoveryKind::Restart, restart_refusal),
        ),
        (
            "a refusal that reruns",
            Exit::Rerun(Rerun::Unactivated),
            asks(register()),
        ),
        ("a refusal that holds", held.clone(), asks(register())),
        (
            "a sequence that unwound",
            retire.clone(),
            running(RecoveryKind::Fresh),
        ),
        ("no attempt", retire.clone(), RecoveryStatus::NO_ATTEMPT),
    ];
    for (end, exit, recovery) in none {
        let status = fresh_request_status(key, &exit, &recovery, 7);
        assert_eq!(status, None, "{end}");
    }

    let mut completed = running(RecoveryKind::Restart);
    completed.complete();
    let epoch = ActivatedEpoch::new(2 * record.attempts).expect("the tenure's epoch");
    let tenure = (record.generation, epoch);
    let part = Part {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Completed),
        attempts: Some(1),
        age_us: Some(7),
        ..Part::UNAVAILABLE
    };
    let rose = VolumeEntry {
        tenure: Some(tenure),
        recovery: part,
        ..early(Phase::Parked, Label::Retire)
    };
    let foreign = MetadataOutcome::ForeignFormat {
        slot: Slot::A,
        version: 0x8003,
    };
    let stands = VolumeEntry {
        serving: Some(State::Recovering),
        metadata: Some(Metadata::ForeignFormat),
        ..rose
    };
    let withdrew = VolumeEntry {
        serving: Some(State::Withdrawn),
        flip: true,
        withdrawal: Some(Reported::ForceDetach),
        metadata: Some(Metadata::Bootstrapping),
        ..rose
    };
    let detached = Some(Withdrawal::ForceDetach);
    let rows = [
        ((tenure, State::Recovering, None, None), foreign, stands),
        (
            (tenure, State::Withdrawn, Some(at), detached),
            MetadataOutcome::Bootstrapping,
            withdrew,
        ),
    ];
    for (risen, metadata, entry) in rows {
        let status = short_request_status(key, &retire, (risen, metadata), completed, 7);
        assert_eq!(status, Some(final_of(entry, Some(at))), "{:?}", risen.1);
        let status = short_request_status(key, &held, (risen, metadata), completed, 7);
        assert_eq!(status, None, "{:?}: a hold", risen.1);
    }
}
