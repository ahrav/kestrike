//! A host's start can resume a first acquisition or leave it to the next start.

use super::super::cause::Cause;
use super::super::duties::{Duties, Records};
use super::super::exit::Rerun;
use super::super::held_shape_key_tests::pages;
use super::super::recover::Recovery;
use super::super::recover_tests::{Identity, class_of};
use super::super::serve::loop_tests::staged_restart_as;
use super::resume::{Behind, fence_of, first_start_ending, resumed_start, resumed_through};
use super::*;
use crate::bind::refusal_marker_tests as marker_tests;
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::fresh::Check;
use crate::failover::fresh::tests::twin::{Life, Seam};
use crate::failover::records::{CoveragePage, ShardRecord, VolumeId};
use crate::failover::report::{
    Ended as Label, Phase, RecordedRole, Recovery as Reported, RecoveryCheck, RecoveryKind,
    RecoveryNext, RecoveryOutcome,
};
use crate::failover::takeover::tests::{c_host, instance_of};
use crate::storage::CacheVersion;
use crate::storage::page_coverage::{Interval, encode_entries, page_of};
use crate::storage::store::sim::{Arm, MemLog, Point, hooked};
use crate::storage::store::{Client, Refusal as Rejected, StoreError};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::object_key;

type Listing = Result<Vec<String>, Unlisted>;

struct Listed(Box<dyn FnMut(&VolumeId) -> Listing>);

impl ControlPlane for Listed {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        (self.0)(volume)
    }
}

fn own_listing() -> Listed {
    let mut plane = fresh_tests::plane();
    Listed(Box::new(move |volume| plane.attachments(volume)))
}

struct Start {
    role: Role,
    listing: Listed,
    faults: Vec<Option<Fault>>,
    clock: Box<dyn crate::storage::ServingClock>,
    behind_the_page_fences: Box<dyn FnOnce()>,
}

impl Start {
    fn of(role: Role) -> Self {
        Self {
            role,
            listing: own_listing(),
            faults: Vec::new(),
            clock: Box::new(ZeroClock),
            behind_the_page_fences: Box::new(|| {}),
        }
    }
}

type Part = (
    Option<RecoveryKind>,
    Option<RecoveryOutcome>,
    Option<RecoveryCheck>,
    Option<RecoveryNext>,
    Option<u32>,
);

struct Ran {
    exit: Exit,
    cause: Option<Cause>,
    part: Part,
    parked: Option<Status>,
    handed: Option<Status>,
    sent: Vec<&'static str>,
    release: &'static str,
    marked: bool,
}

fn started(volume: &Volume, mut start: Start) -> Ran {
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, start.faults);
    let issued = commands(&volume.registry).len();
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let last_page = Key::Page(shard(), 1);
    let store = hooked(
        &volume.store,
        last_page,
        Point::AfterWrite,
        start.behind_the_page_fences,
    );
    let recovery = recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (start.role, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut Client::open(store, MemLog::default()).unwrap(),
            local: &mut owner_records(&volume.setup),
            plane: &mut start.listing,
            refusals: &mut Refusals::default(),
        },
        fencer_of(disk, own, &arena, &clock),
        start.clock,
        (&mut attempts, 0),
    );
    let Recovery::Ended(ended) = recovery else {
        panic!("the start took a tenure");
    };
    let part = attempts.recovery(0);
    let key = (&fresh_tests::holder(), shard(), run(1));
    let parked = super::super::recover::unheld_status(key, &ended.exit, &attempts);
    let handed = super::super::recover::held_status(key, &ended.exit, &attempts, 0)
        .or_else(|| super::super::recover::fresh_rerun_status(key, &ended.exit, &attempts, 0));
    assert_eq!(
        class_of(ended.refusal),
        part.check.zip(part.next),
        "the end and the status name one refusal"
    );
    let release = match ended.device {
        Release::Driver(_) => "driver",
        Release::Unconnected => "unconnected",
        Release::Refused => "refused",
        Release::Outstanding(table) => {
            drop(stop(table, &control));
            "table"
        }
    };
    Ran {
        exit: ended.exit,
        cause: ended.cause,
        part: (
            part.kind,
            part.outcome,
            part.check,
            part.next,
            part.attempts,
        ),
        parked,
        handed,
        sent: commands(&volume.registry)[issued..].to_vec(),
        release,
        marked: marker_path(&volume.setup, &fresh_tests::local_record()).exists(),
    }
}

fn refused(kind: RecoveryKind, check: RecoveryCheck, next: RecoveryNext, attempts: u32) -> Part {
    let refused = Some(RecoveryOutcome::Refused);
    (Some(kind), refused, Some(check), Some(next), Some(attempts))
}

fn serves(volume: &Volume, behind: Behind, attempt: u32) {
    let served = resumed_start(volume, behind, attempt, |staged| {
        let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        serve_one_fill(stage, None)
    });
    assert_eq!(served, whole(), "attempt {attempt}");
    assert_eq!(fresh_tests::shard_now(&volume.store).attempts, attempt);
    let generation = fresh_tests::shard_now(&volume.store).generation.get();
    let session = (generation << 32) | u64::from(2 * attempt);
    assert_eq!([0, 1].map(|page| fence_of(volume, page)), [session; 2]);
    assert!(!marker_path(&volume.setup, &fresh_tests::local_record()).exists());
}

fn whole() -> Served {
    Served {
        exit: Exit::Stopped,
        fill: (Ok(()), 0),
        filled: Some(Fetched::Complete),
        bytes: content(1, 0x5c),
        unfilled: Some(Fetched::Missing),
    }
}

#[test]
fn a_first_start_on_a_full_disk_writes_the_path_of_its_local_record_on_its_open_line() {
    use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
    let volume = awaiting();
    let full = [(RecordStep::FileSync, Scripted::Errno(libc::ENOSPC))];
    let (later, _) = scripted_run(&full, |_| {}, || later_start(&volume));
    assert_eq!(later.exit, Exit::Rerun(Rerun::Unactivated));
    let path = volume.setup.state.join("authority");
    let line = format!(
        "store states no longest request, so its store_deadline_us rests on the deployment's word: \
         volume=vol-0123456789abcdef0 incarnation=3 store_deadline_us=500\n\
         open volume=vol-0123456789abcdef0 incarnation=3 refused fresh::Check::Persist \
         error=DurableWrite(authority: sync: No space left on device (os error 28)) file={}\n",
        path.display()
    );
    assert_eq!(later.opened, line);
}

fn awaiting() -> Volume {
    Volume {
        setup: owner_setup(),
        store: fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record()),
        registry: shared_table(Vec::new()),
        media: media(MEDIA),
        activation: [0; RECORD_LEN],
    }
}

#[test]
fn a_first_bump_that_landed_behind_its_lost_reply_is_finished_by_the_next_start() {
    let volume = awaiting();
    (0..3).for_each(|_| volume.store.schedule(Arm::Pass));
    volume.store.schedule(Arm::Timeout { commit: true });
    let ran = started(&volume, Start::of(Role::Fresh));
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Records));
    assert_eq!(ran.cause, Some(Cause::Fresh(Check::Restart)));
    let restarts = (
        RecoveryKind::Fresh,
        RecoveryCheck::Restart,
        RecoveryNext::Restart,
    );
    assert_eq!(ran.part, refused(restarts.0, restarts.1, restarts.2, 1));
    assert_eq!(
        (ran.sent, ran.release, ran.marked),
        (vec![], "unconnected", false)
    );
    assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 1);
    serves(&volume, Behind::Bump, 2);
}

#[test]
fn a_resume_whose_admission_observed_nothing_ends_for_a_rerun_and_the_next_start_serves() {
    let unread = Cause::Fresh(Check::Records(StoreError::Unavailable));
    let page = (Exit::Rerun(Rerun::Records), unread);
    let unlisted = Cause::Fresh(Check::Unobserved);
    let unactivated = Exit::Rerun(Rerun::Unactivated);
    let listing = (unactivated.clone(), unlisted);
    let report = Cause::Fresh(Check::Report(Failed(Some(FAILING))));
    let report = (unactivated, report);
    for (name, (exit, cause)) in [("page 0", page), ("listing", listing), ("Report", report)] {
        let volume = first_start_ending(Behind::Bump, 2);
        let mut start = Start::of(Role::Restart);
        match name {
            "page 0" => {
                let (store, mut plane) = (volume.store.clone(), fresh_tests::plane());
                start.listing = Listed(Box::new(move |volume| {
                    store.schedule(Arm::Unavailable);
                    plane.attachments(volume)
                }));
            }
            "listing" => start.listing = Listed(Box::new(|_| Err(Unlisted))),
            _ => volume.registry.borrow_mut().fail_after = Some((1, FAILING)),
        }
        let ran = started(&volume, start);
        assert_eq!((ran.exit, ran.cause), (exit, Some(cause)), "{name}");
        assert_eq!(
            ran.part,
            refused(
                RecoveryKind::Restart,
                RecoveryCheck::Unheld,
                RecoveryNext::Hold,
                2
            ),
            "{name}"
        );
        let reports = 1 + usize::from(name == "Report");
        assert_eq!(ran.sent, vec!["report"; reports], "{name}");
        assert_eq!(
            (ran.release, ran.marked, ran.parked),
            ("driver", false, None),
            "{name}"
        );
        assert_eq!(
            fresh_tests::shard_now(&volume.store).attempts,
            1,
            "{name}: no bump"
        );
        serves(&volume, Behind::Bump, 2);
    }
}

/// Names `standby` in the stored shard record by an exact-version write past the store client's successor rule.
fn name_standby(store: &Shared, standby: crate::failover::records::Host) {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Store, Write};
    let key = Key::Shard(shard());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let named = ShardRecord {
        standby: Some(standby),
        ..ShardRecord::decode(&item.value).unwrap()
    };
    let write = Write::Exact {
        expect: item.version,
        value: named.encode(),
    };
    let written = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

/// The standby's term is the last of the resume's admission. A start over a record that names a standby ends for the
/// rerun of a read that observed nothing, as it does over a record that names none, and where every other term
/// passes it parks at the restart's own refusal behind the admission's Report, with no bump.
#[test]
fn a_start_whose_resume_holds_on_a_named_standby_parks_behind_its_report_and_keeps_each_rerun() {
    let unread = Cause::Fresh(Check::Records(StoreError::Unavailable));
    let unheld = restart::Check::Unheld;
    let parks = (
        Exit::Refused(Refusal::Restart(unheld.clone())),
        Cause::Restart(unheld),
    );
    let unactivated = Exit::Rerun(Rerun::Unactivated);
    let rows = [
        ("nothing else", parks, 2),
        ("page 0", (Exit::Rerun(Rerun::Records), unread), 1),
        (
            "listing",
            (unactivated.clone(), Cause::Fresh(Check::Unobserved)),
            1,
        ),
        (
            "Report",
            (
                unactivated,
                Cause::Fresh(Check::Report(Failed(Some(FAILING)))),
            ),
            2,
        ),
    ];
    let mut found = Vec::new();
    for (name, (exit, cause), reports) in rows {
        let volume = first_start_ending(Behind::Bump, 2);
        name_standby(&volume.store, c_host());
        let record = fresh_tests::shard_now(&volume.store);
        assert_eq!(
            (record.standby, record.attempts),
            (Some(c_host()), 1),
            "{name}: premise"
        );
        for start in 0..2 {
            let mut begun = Start::of(Role::Restart);
            match name {
                "page 0" => {
                    let (store, mut plane) = (volume.store.clone(), fresh_tests::plane());
                    begun.listing = Listed(Box::new(move |volume| {
                        store.schedule(Arm::Unavailable);
                        plane.attachments(volume)
                    }));
                }
                "listing" => begun.listing = Listed(Box::new(|_| Err(Unlisted))),
                "Report" => volume.registry.borrow_mut().fail_after = Some((1, FAILING)),
                _ => {}
            }
            let ran = started(&volume, begun);
            // The restart's own refusal stands in the status, a park's status stands for the one end that parks, and
            // the shard record keeps its value: no bump.
            let unheld = refused(
                RecoveryKind::Restart,
                RecoveryCheck::Unheld,
                RecoveryNext::Hold,
                2,
            );
            let expected = (
                (exit.clone(), Some(cause.clone())),
                unheld,
                vec!["report"; reports],
                ("driver", false, name == "nothing else"),
                true,
            );
            let ended = (
                (ran.exit, ran.cause),
                ran.part,
                ran.sent,
                (ran.release, ran.marked, ran.parked.is_some()),
                fresh_tests::shard_now(&volume.store) == record,
            );
            if ended != expected {
                found.push(format!(
                    "{name}, start {start}: {ended:?} in the place of {expected:?}"
                ));
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn starts_whose_resume_never_reads_the_listing_or_page_0_page_for_nobody_holding_at_each_end() {
    use super::super::incarnation::tests::unheld_park::{firings, sealed, watched};
    const BACKOFF_PERIODS: [u64; 5] = [1, 2, 4, 8, 8];
    let holder = fresh_tests::holder();
    let unread = Check::Records(StoreError::Unavailable);
    for (listed, rerun, check) in [
        (false, Rerun::Unactivated, Check::Unobserved),
        (true, Rerun::Records, unread),
    ] {
        let volume = first_start_ending(Behind::Bump, 2);
        let link: &'static Link = Box::leak(Box::default());
        let (turn, turns) = watched(holder.host, &volume.store, link);
        let turn = Rc::new(RefCell::new(turn));
        let (starting, store) = (Rc::clone(&turn), volume.store.clone());
        let mut plane = fresh_tests::plane();
        let mut listing = Listed(Box::new(move |volume| {
            (starting.borrow_mut())();
            if !listed {
                return Err(Unlisted);
            }
            store.schedule(Arm::Unavailable);
            plane.attachments(volume)
        }));
        for (start, periods) in (2..).zip(BACKOFF_PERIODS) {
            let ran = later_start_on((link, run(start)), &volume, &mut listing, Vec::new());
            assert_eq!(
                (ran.exit, ran.left),
                (Exit::Rerun(rerun), None),
                "{check:?}"
            );
            let refused = Opening::Refused(Cause::Fresh(check.clone()));
            assert_eq!((ran.open, ran.sent), (refused, vec!["report"]));
            (0..periods).for_each(|_| (turn.borrow_mut())());
        }
        let mut pages = firings(&turns);
        pages.retain(|(row, ..)| row == "hold-no-holder");
        let at_each_end = [2, 4, 7, 12, 21].map(|at| ("hold-no-holder".to_owned(), "page", at));
        assert_eq!(pages, at_each_end, "{check:?}: {:?}", firings(&turns));
        let unheld = VolumeEntry {
            role: Some(RecordedRole::Owner),
            phase: Some(Phase::Starting),
            ended: Some(Label::Rerun),
            recovery: Reported {
                kind: Some(RecoveryKind::Restart),
                outcome: Some(RecoveryOutcome::Refused),
                check: Some(RecoveryCheck::Unheld),
                next: Some(RecoveryNext::Hold),
                store: None,
                attempts: Some(2),
                age_us: Some(100),
            },
            ..VolumeEntry::unobserved(holder.volume, shard())
        };
        let reports = sealed(&turns);
        let mut at = 0;
        for periods in BACKOFF_PERIODS {
            let unread = |entry: &VolumeEntry| entry.recovery == Reported::UNAVAILABLE;
            assert!(
                reports[at].iter().all(unread),
                "{check:?}: a start in flight"
            );
            assert_eq!(reports[at + 1], [unheld], "{check:?}: behind its end");
            at += 1 + periods as usize;
        }
        assert_eq!(at, reports.len());
        serves(&volume, Behind::Bump, 2);
    }
}

#[test]
fn a_resume_whose_own_bump_ends_unknown_leaves_no_marker_and_no_request_and_the_next_start_serves()
{
    for commit in [false, true] {
        let volume = first_start_ending(Behind::Bump, 2);
        let (store, mut plane) = (volume.store.clone(), fresh_tests::plane());
        let mut start = Start::of(Role::Restart);
        start.listing = Listed(Box::new(move |volume| {
            store.schedule(Arm::Pass);
            store.schedule(Arm::Timeout { commit });
            plane.attachments(volume)
        }));
        let ran = started(&volume, start);
        let unknown = Cause::Fresh(Check::Bump(StoreError::Unknown));
        assert_eq!(ran.exit, Exit::Rerun(Rerun::Unactivated), "commit {commit}");
        assert_eq!(ran.cause, Some(unknown), "commit {commit}");
        let (kind, check) = (RecoveryKind::Fresh, RecoveryCheck::Bump);
        assert_eq!(ran.part, refused(kind, check, RecoveryNext::Stop, 2));
        assert_eq!(ran.sent, ["report", "report"], "commit {commit}");
        assert_eq!((ran.release, ran.marked), ("driver", false));
        serves(&volume, Behind::Bump, 2 + u32::from(commit));
    }
}

#[test]
fn a_resume_whose_flip_asking_refusal_meets_an_unwinding_clock_keeps_its_marker_and_its_cause() {
    let volume = first_start_ending(Behind::Bump, 2);
    let mut start = Start::of(Role::Restart);
    start.faults = behind_the_look([Some(Fault::Status(FAILING))]);
    start.clock = super::super::recover_tests::serving_clock(true);
    let ran = started(&volume, start);
    let write = Cause::Fresh(Check::Write(Failed(Some(FAILING))));
    assert_eq!(
        (ran.exit, ran.cause),
        (Exit::Rerun(Rerun::Unwound), Some(write))
    );
    let (kind, check) = (RecoveryKind::Fresh, RecoveryCheck::Write);
    assert_eq!(ran.part, refused(kind, check, RecoveryNext::Flip, 2));
    assert_eq!((ran.release, ran.marked), ("driver", true));
    let next = started(&volume, Start::of(Role::Restart));
    let bumped = Target::of(&fresh_tests::shard_now(&volume.store));
    assert_eq!(bumped.attempts, 2);
    assert_eq!(next.exit, Exit::Retire(bumped));
    let retained = restart::Check::Local(restart::Local::Retained);
    assert_eq!(next.cause, Some(Cause::Restart(retained)));
    assert!(next.sent.is_empty(), "{:?}", next.sent);
}

#[test]
fn a_resume_whose_acquire_never_completes_returns_its_table_and_requests_the_flip() {
    for sours in [false, true] {
        let volume = first_start_ending(Behind::Bump, 2);
        volume.registry.borrow_mut().budget = Some(3);
        let mut start = Start::of(Role::Restart);
        start.clock = super::super::recover_tests::serving_clock(sours);
        let ran = started(&volume, start);
        let bumped = Target::of(&fresh_tests::shard_now(&volume.store));
        let exit = match sours {
            true => Exit::Rerun(Rerun::Unwound),
            false => Exit::Retire(bumped),
        };
        assert_eq!((ran.exit, bumped.attempts), (exit, 2), "{sours}");
        let acquire = Cause::Late(Box::new(Cause::Fresh(Check::Acquire(Failed(None)))));
        assert_eq!(ran.cause, Some(acquire), "{sours}");
        assert_eq!(ran.sent, ["report", "report", "register", "acquire"]);
        assert_eq!((ran.release, ran.marked), ("table", false), "{sours}");
    }
}

#[test]
fn a_resume_that_succeeds_over_a_table_with_a_command_out_holds_at_its_bumped_tenure() {
    for sours in [false, true] {
        let volume = first_start_ending(Behind::Bump, 2);
        volume.registry.borrow_mut().budget = Some(5);
        super::super::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(true));
        let mut start = Start::of(Role::Restart);
        start.clock = super::super::recover_tests::serving_clock(sours);
        let ran = started(&volume, start);
        let held = Exit::Held {
            recovery: Target::of(&fresh_tests::shard_now(&volume.store)),
        };
        let (exit, cause) = match sours {
            true => (Exit::Rerun(Rerun::Unwound), Some(Cause::Exit(held))),
            false => (held, None),
        };
        assert_eq!((ran.exit, ran.cause), (exit, cause), "{sours}");
        assert_eq!((ran.release, ran.marked), ("table", false), "{sours}");
        assert_eq!(ran.part.1, Some(RecoveryOutcome::Running), "{sours}");
    }
}

const INVALIDATED: (u64, u64) = (5, 9);

fn acknowledged_by_the_displaced_owner(store: &Shared, key: [u8; 32]) {
    let kept = marker_tests::displaced_owner();
    let own = Identity {
        host: c_host(),
        pair: kept.pair(),
        local: marker_tests::displaced_owner,
    };
    let holder = Holder {
        volume: VolumeId::new(&kept.binding().volume).unwrap(),
        host: own.host,
        instance: instance_of(own.host),
    };
    let registry = shared_table(vec![registrant(own.pair, 1, true)]);
    let volume = (store.clone(), media(MEDIA));
    staged_restart_as(own, (volume, registry), |mut stage| {
        let lane = Lane::inline(client(store), stage.storage);
        let mut duties = Duties::new(
            (&HostGate::qualified(), StandbyGate::qualified()),
            lane,
            Records {
                holder,
                instance: &|host| Some(instance_of(host)),
            },
            None,
            super::super::lane::tests::bounds(),
            periods(),
        );
        let (mut sent, mut answered) = (None, None);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let mut client = rounds.client.borrow_mut();
                if client.state() != SessionState::Active {
                    return;
                }
                let (low, high) = INVALIDATED;
                sent = sent.or_else(|| client.invalidate(key, low, high).ok());
                answered = answered.or_else(|| client.take_invalidated());
                stop.store(answered.is_some(), Ordering::Release);
            },
            |owner, now| duties.turn(owner, now),
        );
        assert_eq!(served.exit, Exit::Stopped);
        let answered = answered.expect("the owner's INVALIDATED");
        assert_eq!(
            (Some(answered.request), answered.key),
            (sent, key),
            "the serving owner acknowledged the client's INVALIDATE"
        );
        assert_eq!((answered.low, answered.high), INVALIDATED);
    });
}

#[test]
fn a_first_start_of_a_flipped_spare_s_host_that_ended_behind_its_bump_is_resumed_and_serves() {
    let store = marker_tests::spared_shard();
    let key = object_key(3);
    acknowledged_by_the_displaced_owner(&store, key);
    marker_tests::flip_onto_the_spare(&store);
    let volume = super::resume::first_start_over(store, Behind::Bump);
    let served = resumed_start(&volume, Behind::Bump, 2, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        let fencing = stage.owner.as_mut().unwrap().coverage_mut().unwrap();
        let admitted = [4, 5, 9, 10].map(|version| fencing.admits(&key, CacheVersion(version)));
        assert_eq!(admitted, [true, false, false, true]);
        serve_one_fill(stage, None)
    });
    assert_eq!(served, whole());
    let record = fresh_tests::shard_now(&volume.store);
    let page = Key::Page(shard(), page_of(&key, record.pages));
    let kept = client(&volume.store).read::<CoveragePage>(page).unwrap();
    let (low, high) = INVALIDATED;
    let interval = Interval::new(CacheVersion(low), CacheVersion(high)).unwrap();
    let fenced = CoveragePage {
        fence: (record.generation.get() << 32) | 4,
        saturated: false,
        entries: encode_entries(&[(key, interval)]),
        ..CoveragePage::default()
    };
    assert_eq!(kept.value(), &fenced);
}

#[test]
fn a_resume_s_retirement_request_parks_on_a_status_as_a_first_acquisition_s_does() {
    let faults = || behind_the_look([Some(Fault::Status(FAILING))]);
    let resumed = first_start_ending(Behind::Bump, 2);
    let ran = later_start_by(&resumed, &mut fresh_tests::plane(), faults());
    let bumped = Target::of(&fresh_tests::shard_now(&resumed.store));
    assert_eq!((ran.exit, bumped.attempts), (Exit::Retire(bumped), 2));
    assert_eq!(ran.left, Some(Exit::Stopped));

    let first = awaiting();
    let undisturbed = later_start_by(&first, &mut fresh_tests::plane(), faults());
    let bumped = Target::of(&fresh_tests::shard_now(&first.store));
    assert_eq!(
        (undisturbed.exit, bumped.attempts),
        (Exit::Retire(bumped), 1)
    );
    assert!(
        undisturbed.took[0].is_some(),
        "the first acquisition's park publishes"
    );
    // The status of a parked request carries the request's own target and its recovery part's attempt, which
    // state each history's own numbers: the resume's bump and its attempt are the second, the first
    // acquisition's the first. Every other field of each publication equals the other start's.
    let numbers = |took: &[Option<Status>]| {
        let epoch = |status: &Status| status.target.map(|target| target.attempts);
        let attempt = |status: &Status| status.entry.and_then(|entry| entry.recovery.attempts);
        let read = |status: &Option<Status>| status.as_ref().map(|at| (epoch(at), attempt(at)));
        took.iter().map(read).collect::<Vec<_>>()
    };
    let rest = |took: &[Option<Status>]| {
        let level = |status: Status| Status {
            target: status.target.map(|target| Target {
                attempts: 0,
                ..target
            }),
            entry: status.entry.map(|entry| VolumeEntry {
                recovery: Reported {
                    attempts: None,
                    ..entry.recovery
                },
                ..entry
            }),
            ..status
        };
        let leveled = |status: &Option<Status>| status.map(level);
        took.iter().map(leveled).collect::<Vec<_>>()
    };
    assert_eq!(numbers(&ran.took), [Some((Some(2), Some(2))); PARK_PERIODS]);
    assert_eq!(
        numbers(&undisturbed.took),
        [Some((Some(1), Some(1))); PARK_PERIODS]
    );
    assert_eq!(rest(&ran.took), rest(&undisturbed.took));
}

#[test]
fn a_second_attachment_that_writes_while_nobody_holds_parks_the_start_with_no_write_of_its_own() {
    let volume = first_start_ending(Behind::Bump, 2);
    let written = 8 * IO_UNIT..9 * IO_UNIT;
    volume.media.borrow_mut()[written].fill(0xa5);
    let media = volume.media.borrow().clone();
    let mut listed = fresh_tests::plane();
    let own = fresh_tests::holder().volume;
    let second = crate::failover::sim::FOREIGN.to_owned();
    listed.listed.get_mut(&own).unwrap().push(second);
    let ran = later_start_by(&volume, &mut listed, Vec::new());
    let unheld = restart::Check::Unheld;
    assert_eq!(ran.exit, Exit::Refused(Refusal::Restart(unheld.clone())));
    assert_eq!(ran.open, Opening::Refused(Cause::Restart(unheld)));
    assert_eq!((ran.sent, ran.left), (vec!["report"], Some(Exit::Stopped)));
    let part = ran.took[0]
        .and_then(|status| status.entry)
        .unwrap()
        .recovery;
    assert_eq!(
        (
            part.kind,
            part.outcome,
            part.check,
            part.next,
            part.attempts
        ),
        refused(
            RecoveryKind::Restart,
            RecoveryCheck::Unheld,
            RecoveryNext::Hold,
            2
        ),
        "the refused resume counts beside the restart whose refusal stands"
    );
    assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 1);
    assert!(*volume.media.borrow() == media, "the start changed no byte");
}

fn filled_unit(volume: &Volume, blank: &[u8]) -> Vec<usize> {
    let media = volume.media.borrow();
    let unit = FILL_UNIT as usize * IO_UNIT;
    assert!(media[unit..unit + IO_UNIT] != blank[unit..unit + IO_UNIT]);
    (unit..media.len())
        .step_by(IO_UNIT)
        .take_while(|&at| media[at..at + IO_UNIT] != blank[at..at + IO_UNIT])
        .collect()
}

#[test]
fn a_write_of_an_unlisted_writer_that_lands_over_a_filled_unit_returns_none_of_its_bytes() {
    let earlier = first_start_ending(Behind::Bump, 2);
    let blank = earlier.media.borrow().clone();
    serves(&earlier, Behind::Bump, 2);
    let units = filled_unit(&earlier, &blank);
    let whole_unit = earlier.media.borrow().clone();
    for (name, foreign) in [("other bytes", None), ("a whole unit", Some(whole_unit))] {
        let volume = first_start_ending(Behind::Bump, 2);
        if foreign.is_some() {
            let mut writer = client(&volume.store);
            let read = writer.read(Key::Shard(shard())).unwrap();
            writer.bump(&read).unwrap();
        }
        let attempt = 2 + u32::from(foreign.is_some());
        let (media, units) = (Rc::clone(&volume.media), units.clone());
        let lands = move || {
            let mut media = media.borrow_mut();
            for &at in &units {
                let unit = at..at + IO_UNIT;
                match &foreign {
                    None => media[unit].fill(0xa5),
                    Some(from) => {
                        assert!(media[unit.clone()] != from[unit.clone()], "{name}");
                        media[unit.clone()].copy_from_slice(&from[unit]);
                    }
                }
            }
        };
        let served = resumed_start(&volume, Behind::Bump, attempt, |staged| {
            let stage = staged.unwrap_or_else(|short| panic!("{name}: {short:?}"));
            serve_one_fill(stage, Some(&lands))
        });
        assert_eq!(
            (served.fill, served.exit),
            ((Ok(()), 0), Exit::Stopped),
            "{name}"
        );
        let refused = Some(Fetched::Failed(crate::net::Status::IntegrityError));
        assert_eq!((served.filled, served.bytes.len()), (refused, 0), "{name}");
        assert_eq!(served.unfilled, Some(Fetched::Missing), "{name}");
    }
}

#[test]
fn a_fill_behind_a_damaged_read_replaces_the_object_and_the_next_get_returns_its_bytes() {
    let earlier = first_start_ending(Behind::Bump, 2);
    let blank = earlier.media.borrow().clone();
    serves(&earlier, Behind::Bump, 2);
    let units = filled_unit(&earlier, &blank);
    let volume = first_start_ending(Behind::Bump, 2);
    let media = Rc::clone(&volume.media);
    let lands = move || {
        let mut media = media.borrow_mut();
        (units.iter()).for_each(|&at| media[at..at + IO_UNIT].fill(0xa5));
    };
    let contents = [content(1, 0x5c), content(1, 0x6d)];
    let (filled, reads) = resumed_start(&volume, Behind::Bump, 2, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        let storage = stage.storage;
        let (filled, read) = (Cell::new(0), Cell::new(0));
        let mut filling: Filling<'_> = None;
        let mut reads: Vec<(RequestId, Vec<u8>, Option<Fetched>)> = Vec::new();
        let served = stage.serve(
            |rounds, _, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && filled.get() > reads.len() {
                    if reads.is_empty() {
                        lands();
                    }
                    reads.push((rounds.get(1), Vec::new(), None));
                }
                if let Some((id, bytes, outcome @ None)) = reads.last_mut() {
                    *outcome = rounds.fetched(*id, bytes);
                }
                if reads.len() == 2 && reads[1].2.is_some() {
                    stop.store(true, Ordering::Release);
                }
                read.set(
                    reads
                        .iter()
                        .filter(|(_, _, outcome)| outcome.is_some())
                        .count(),
                );
            },
            |owner, _| {
                let at = filled.get();
                if at == 2 || read.get() < at {
                    return;
                }
                if let Some(result) = fill(owner, storage, &mut filling, (1, &contents[at])) {
                    assert_eq!(result, Ok(()));
                    filled.set(at + 1);
                }
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        (filled.get(), reads)
    });
    let reads: Vec<_> = (reads.into_iter())
        .map(|(_, bytes, end)| (end, bytes))
        .collect();
    let damaged = Fetched::Failed(crate::net::Status::IntegrityError);
    assert_eq!(filled, 2);
    assert_eq!(
        reads,
        [
            (Some(damaged), Vec::new()),
            (Some(Fetched::Complete), contents[1].clone()),
        ]
    );
}

fn activation_of(attempt: u32) -> [u8; RECORD_LEN] {
    let generation = fresh_tests::shard_record(0).generation.get();
    let session = crate::storage::session_at(generation, attempt - 1);
    assert_eq!(session.get(), generation << 32 | u64::from(2 * attempt));
    let own = fresh_tests::holder().volume;
    let mut record = [0; RECORD_LEN];
    crate::storage::activation::Activation::of(own, &session)
        .encode(crate::storage::Crc32c::detect(), &mut record);
    record
}

#[test]
fn a_late_activation_write_of_the_ended_start_changes_nothing_outside_the_resume_s_read_back() {
    let late = activation_of(1);
    let at = ACTIVATION_UNIT as usize * IO_UNIT;
    for serving in [false, true] {
        let volume = first_start_ending(Behind::Bump, 2);
        let media = Rc::clone(&volume.media);
        let lands = move || media.borrow_mut()[at..at + RECORD_LEN].copy_from_slice(&late);
        if !serving {
            lands();
        }
        let landing: Option<&dyn Fn()> = if serving { Some(&lands) } else { None };
        let served = resumed_start(&volume, Behind::Bump, 2, |staged| {
            let stage = staged.unwrap_or_else(|short| panic!("{serving}: {short:?}"));
            serve_one_fill(stage, landing)
        });
        assert_eq!(served, whole(), "serving {serving}");
        let kept = volume.media.borrow()[at..at + RECORD_LEN] == late;
        assert_eq!(
            kept, serving,
            "the resume wrote over the one that landed first"
        );
    }
}

#[test]
fn a_resume_over_an_activation_unit_that_holds_foreign_bytes_writes_its_own_record_and_serves() {
    let record = activation_of(2);
    let start = ACTIVATION_UNIT as usize * IO_UNIT;
    for (name, foreign) in crate::storage::foreign_images::host_pages() {
        for len in [IO_UNIT, IO_UNIT / 2, RECORD_LEN / 2] {
            let volume = first_start_ending(Behind::Bump, 2);
            volume.media.borrow_mut()[start..start + len].copy_from_slice(&foreign[..len]);
            serves(&volume, Behind::Bump, 2);
            assert!(
                volume.media.borrow()[start..start + RECORD_LEN] == record,
                "{name}, {len} bytes: the unit holds the resume's own record"
            );
        }
    }
}

const BEHIND_THE_CONFIRM: usize = 5;

fn first_start_of<'a>(
    volume: &Volume,
    life: &Rc<Life>,
    fencer: super::super::fencer::Fencer<
        'a,
        TestPlatform,
        crate::storage::gate_fixture::Reserving,
        impl super::super::fencer::Connect<crate::storage::gate_fixture::Reserving>,
    >,
    serving: Box<dyn crate::storage::ServingClock>,
) -> Recovery<'a, TestPlatform, crate::storage::gate_fixture::Reserving> {
    life.acts.set(0);
    let store = Seam {
        life: Rc::clone(life),
        inner: volume.store.clone(),
    };
    recover(
        (&HostGate::qualified(), &Source::INITIAL),
        (Role::Fresh, reached_over(&volume.store)),
        (&inputs(), &[]),
        Sources {
            client: &mut Client::open(store, MemLog::default()).unwrap(),
            local: &mut owner_records(&volume.setup),
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        serving,
        (&mut RecoveryStatus::NO_ATTEMPT.clone(), 0),
    )
}

fn paused_behind_its_confirm() -> (Volume, Rc<Life>) {
    let volume = awaiting();
    let life = Rc::new(Life::default());
    life.stands_at.set(Some(BEHIND_THE_CONFIRM));
    let own = fresh_tests::own();
    let (disk, control) = host_over(&volume.registry, &volume.media, own);
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let fencer = fencer_of(disk, own, &arena, &clock);
    let paused = first_start_of(&volume, &life, fencer, Box::new(ZeroClock));
    let Recovery::Ended(ended) = paused else {
        panic!("the first start passed its Confirm and its page fences");
    };
    assert_eq!(ended.exit, Exit::Rerun(Rerun::Unwound));
    let committed = volume.store.0.borrow().commit_count(&Key::Shard(shard()));
    assert_eq!(
        committed, 3,
        "the record's creation, the bump and the Confirm"
    );
    assert_eq!([0, 1].map(|page| fence_of(&volume, page)), [0; 2]);
    life.stands_at.set(None);
    volume.registry.borrow_mut().entries.clear();
    volume.registry.borrow_mut().rtype = 0;
    (volume, life)
}

fn woken(volume: &Volume, life: &Rc<Life>) -> (Exit, Option<Cause>) {
    let (table, disk) = (shared_table(Vec::new()), media(MEDIA));
    let (disk, control) = host_over(&table, &disk, fresh_tests::own());
    let arena = arena_with(16, 9);
    let clock = Driving::new(&control, []);
    let fencer = fencer_of(disk, fresh_tests::own(), &arena, &clock);
    let Recovery::Ended(ended) = first_start_of(volume, life, fencer, Box::new(ZeroClock)) else {
        panic!("the paused start took a tenure beside the resume's");
    };
    (ended.exit, ended.cause)
}

#[test]
fn a_first_start_paused_behind_its_confirm_ends_for_a_rerun_at_its_close_while_the_resume_serves() {
    let (volume, life) = paused_behind_its_confirm();
    let volume = Rc::new(volume);
    let ended = Rc::new(RefCell::new(None));
    let (first, slot) = (Rc::clone(&volume), Rc::clone(&ended));
    let page = Key::Page(shard(), 0);
    let store = hooked(&volume.store, page, Point::BeforeWrite, move || {
        *slot.borrow_mut() = Some(woken(&first, &life));
    });
    let served = resumed_through(&volume, Behind::Bump, store, 2, |staged| {
        let stage = staged.unwrap_or_else(|short| panic!("{short:?}"));
        serve_one_fill(stage, None)
    });
    let lost = Check::Confirm(StoreError::Refused(Rejected::Condition));
    assert_eq!(
        ended.take(),
        Some((Exit::Rerun(Rerun::Unactivated), Some(Cause::Fresh(lost))))
    );
    assert_eq!(served, whole());
    assert_eq!(fresh_tests::shard_now(&volume.store).attempts, 2);
    assert!(!marker_path(&volume.setup, &fresh_tests::local_record()).exists());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closes {
    AnotherWriteLanded,
    Unanswered { commit: bool },
}

#[test]
fn a_start_whose_close_is_refused_or_unanswered_takes_no_tenure_and_the_next_start_is_the_ordinary_restart()
 {
    let closes = [
        (
            Closes::AnotherWriteLanded,
            StoreError::Refused(Rejected::Condition),
            [Some("hold-store"), None],
        ),
        (
            Closes::Unanswered { commit: false },
            StoreError::Unknown,
            [Some("unknown-recovery-write"); 2],
        ),
        (
            Closes::Unanswered { commit: true },
            StoreError::Unknown,
            [Some("unknown-recovery-write"); 2],
        ),
    ];
    for behind in [None, Some(Behind::Bump), Some(Behind::Report)] {
        for (close, error, [held, rerun]) in closes {
            for cleared in [false, true] {
                let name = format!("{behind:?}, {close:?}, registration cleared: {cleared}");
                let (role, volume, first) = match behind {
                    None => (Role::Fresh, awaiting(), 1),
                    Some(behind) => (Role::Restart, first_start_ending(behind, 2), 2),
                };
                let store = volume.store.clone();
                let ran = started(
                    &volume,
                    Start {
                        behind_the_page_fences: Box::new(move || match close {
                            Closes::AnotherWriteLanded => {
                                let mut other = client(&store);
                                let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                                other.replace(&read, *read.value()).unwrap();
                            }
                            Closes::Unanswered { commit } => {
                                store.schedule(Arm::Timeout { commit })
                            }
                        }),
                        ..Start::of(role)
                    },
                );
                let (exit, cause, kind, next, attempts, page) = match behind {
                    Some(Behind::Report) => (
                        Exit::Held {
                            recovery: Target::of(&fresh_tests::shard_record(first)),
                        },
                        Cause::Restart(restart::Check::Confirm(error)),
                        RecoveryKind::Restart,
                        RecoveryNext::Hold,
                        1,
                        held,
                    ),
                    _ => (
                        Exit::Rerun(Rerun::Unactivated),
                        Cause::Fresh(Check::Confirm(error)),
                        RecoveryKind::Fresh,
                        RecoveryNext::Restart,
                        first,
                        rerun,
                    ),
                };
                assert_eq!(ran.exit, exit, "{name}");
                assert_eq!(ran.cause, Some(cause), "{name}");
                let part = refused(kind, RecoveryCheck::Confirm, next, attempts);
                assert_eq!(ran.part, part, "{name}");
                let handed = ran.handed.and_then(|status| status.entry);
                let paged = pages(handed.expect("the end hands an entry over"));
                assert_eq!(paged, Vec::from_iter(page), "{name}");
                assert_eq!(
                    (ran.release, ran.marked, ran.parked),
                    ("driver", false, None),
                    "{name}"
                );
                assert_eq!(
                    fresh_tests::shard_now(&volume.store).attempts,
                    first,
                    "{name}"
                );
                let generation = fresh_tests::shard_now(&volume.store).generation.get();
                let session = (generation << 32) | u64::from(2 * first);
                assert_eq!(
                    [0, 1].map(|page| fence_of(&volume, page)),
                    [session; 2],
                    "{name}"
                );
                if cleared {
                    volume.registry.borrow_mut().entries.clear();
                    volume.registry.borrow_mut().rtype = 0;
                }
                let next = later_start(&volume);
                if cleared {
                    let unheld = Exit::Refused(Refusal::Restart(restart::Check::Unheld));
                    assert_eq!((next.exit, next.sent), (unheld, vec!["report"]), "{name}");
                    assert_eq!(
                        fresh_tests::shard_now(&volume.store).attempts,
                        first,
                        "{name}"
                    );
                    continue;
                }
                let serving = Exit::Fault("the later start served".to_owned());
                assert_eq!(next.exit, serving, "{name}");
                assert_eq!(next.sent[..3], ["report", "preempt", "report"], "{name}");
                assert_eq!(
                    fresh_tests::shard_now(&volume.store).attempts,
                    first + 1,
                    "{name}"
                );
            }
        }
    }
}
