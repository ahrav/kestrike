//! A predecessor's take-back of a shard from a successor that stopped, through the production wait and the
//! production incarnation, and what a host's agent seals over a successor's restarts laid on seconds.
//!
//! A is the warm volume's owner, C its named standby and B a third host. A takeover fences the host it displaces
//! (TAKEOVER-FENCE in `failover::takeover`), so behind C's own takeover A's attach has ended: A takes nothing back,
//! and a designation over C's tenure names B. A transfer that A's duties commit fences nobody, so behind it A's
//! attach stands with A's pair holding the reservation, and A, designated over C, takes the shard back once C is
//! fenced.
//!
//! Each case states the ends it holds: the road of the shard record, an exit, an open, the reservation commands, a
//! recovery part, the statuses, or what an agent sealed. The seconds are a schedule that the case hands the agent
//! over fixtures: no case measured one, and they bound no deployment.

use super::standby::c_holder;
use super::*;
use crate::failover::report::alarm_tests::{Deltas, Input, catalog, evaluate, row};
use crate::failover::report::{ExitStatus, Members, RecordedRole};
use crate::failover::restart::tests::store;
use crate::failover::takeover;
use crate::failover::takeover::tests::{attach_b, fence_owner, shard_record, with_c};
use crate::host::duties::transfer_tests::committed_transfer;
use crate::host::recover_tests::Identity;
use crate::host::serve::tests::warm_volume_certified;
use crate::host::standby_tests::{Took, takes_over, waits};
use crate::storage::HolderRefusal;
use crate::storage::device::sim::Captured;

#[path = "incarnation_take_back_seconds_tests.rs"]
mod seconds;

/// What a shard record says of its tenure: the owner, the standby and the attempts.
type Road = (Host, Option<Host>, u32);

fn road_of(record: &ShardRecord) -> Road {
    (record.owner, record.standby, record.attempts)
}

fn road(store: &Shared) -> Road {
    road_of(&shard_now(store))
}

fn a_host() -> Host {
    Identity::owner().host
}

/// The target that a refusal of the tenure at `owner` and `attempts` names, in the warm volume's generation.
fn target(owner: Host, attempts: u32) -> Target {
    Target {
        generation: shard_record().generation,
        owner,
        attempts,
    }
}

/// The epoch that a tenure at `attempts` serves at: two a tenure.
fn epoch(attempts: u32) -> ActivatedEpoch {
    ActivatedEpoch::new(2 * attempts).expect("an epoch")
}

/// A world whose shard record names C owner while A's pair holds the reservation, for C's restarts over it.
struct Named {
    /// The shard record while A owned the shard.
    before: ShardRecord,
    /// The shard record that names C owner.
    left: ShardRecord,
    /// The world, for an incarnation of C.
    world: World,
    /// The exit label that C's first restart starts with.
    ended: Label,
    /// The host a designation over C's tenure names.
    standby: Host,
}

/// The world behind a transfer that A's duties committed, with A's exit and the last status of its tracked request.
/// A's attach stands, so a designation names A.
fn handed() -> ((Exit, Option<ExitStatus>), Named) {
    hands_over(warm_volume_certified(0))
}

/// [`handed`] over the warm volume `volume`.
fn hands_over(volume: (Shared, Media)) -> ((Exit, Option<ExitStatus>), Named) {
    let left = committed_transfer(volume);
    let world = World {
        store: left.store,
        registry: left.registry,
        media: Some(left.media),
        standby: true,
        other: None,
        unformatted: None,
    };
    let named = Named {
        before: left.before,
        left: left.left,
        world,
        ended: Label::Rerun,
        standby: a_host(),
    };
    ((left.exit, left.status), named)
}

/// The world behind a takeover of C that the production wait ended behind its acknowledged compare-and-swap, at a
/// connect that refused, with what that takeover left. A is fenced, so a designation names B. The table holds A's
/// pair alone: a takeover registers its own pair behind its first Report, and this one reached none.
fn stopped() -> (Taken, Named) {
    let world = World {
        registry: shared_table(vec![registrant(own(), 1, true)]),
        ..World::fenced()
    };
    let before = shard_now(&world.store);
    let taken = takes(&world, Identity::standby(), Some(SpdkAttachError::Connect));
    let named = Named {
        before,
        left: shard_now(&world.store),
        world,
        ended: Label::Takeover,
        standby: b_host(),
    };
    (taken, named)
}

/// The product's designation write of `standby` over the stored shard record, by a second client, with the road of
/// the record it left. B attaches and enrolls right ahead of its own designation: C's takeover refuses while a live B
/// stands beside it.
fn designates(store: &Shared, standby: Host) -> Result<Road, StoreError> {
    if standby == b_host() {
        attach_b(store);
    }
    let mut other = crate::storage::store_tests::client(store);
    let read = other.read::<ShardRecord>(Key::Shard(shard()))?;
    let named = Target::of(read.value());
    let designated = other.designate(&read, named, standby)?;
    Ok(road_of(designated.value()))
}

/// What one takeover through the production wait left.
#[derive(Debug, PartialEq)]
struct Taken {
    from: Road,
    to: Road,
    /// The reservation commands the table logged in its time.
    issued: Vec<&'static str>,
    took: Took,
}

impl Taken {
    /// A takeover that completes in its attempt, over the reservation commands `issued`.
    fn completed((from, owner): (Road, Host), issued: &[&'static str]) -> Self {
        let attempts = from.2 + 1;
        Self {
            from,
            to: (owner, None, attempts),
            issued: issued.to_vec(),
            took: Took {
                exit: None,
                tenure: Some(target(owner, attempts)),
                class: None,
                cause: None,
                device: "driver",
                writes: vec![
                    Key::Shard(shard()),
                    Key::Page(shard(), 0),
                    Key::Page(shard(), 1),
                ],
                recovery: (
                    Some(RecoveryKind::Takeover),
                    Some(RecoveryOutcome::Completed),
                    None,
                    None,
                ),
            },
        }
    }

    /// A takeover refused behind its compare-and-swap, its one write: the wait ends for a rerun. A report names the
    /// check by `class`, which keeps less of it than the typed `cause` of the wait's end.
    fn refused(
        (from, to): (Road, Road),
        (cause, class): (Cause, RecoveryCheck),
        device: &'static str,
        issued: &[&'static str],
    ) -> Self {
        Self {
            from,
            to,
            issued: issued.to_vec(),
            took: Took {
                exit: Some(Exit::Rerun(Rerun::Takeover)),
                tenure: None,
                class: Some((class, RecoveryNext::Restart)),
                cause: Some(cause),
                device,
                writes: vec![Key::Shard(shard())],
                recovery: (
                    Some(RecoveryKind::Takeover),
                    Some(RecoveryOutcome::Refused),
                    Some(class),
                    Some(RecoveryNext::Restart),
                ),
            },
        }
    }

    /// A takeover whose connect refuses, which issues no reservation command.
    fn unconnected(roads: (Road, Road)) -> Self {
        let connect = Cause::Open(OpenReason::Driver(SpdkAttachError::Connect));
        Self::refused(roads, (connect, RecoveryCheck::Ready), "refused", &[])
    }
}

/// One takeover of `identity`'s host over `store` and `registry` ([`takes_over`]).
fn takes_beside(
    (store, registry): (&Shared, &Control),
    identity: Identity,
    refused: Option<SpdkAttachError>,
    behind: Option<&dyn Fn()>,
) -> Taken {
    let (from, logged) = (road(store), commands(registry).len());
    let took = takes_over((store, registry), identity, refused, behind);
    Taken {
        from,
        to: road(store),
        issued: commands(registry).split_off(logged),
        took,
    }
}

fn takes(world: &World, identity: Identity, refused: Option<SpdkAttachError>) -> Taken {
    takes_beside((&world.store, &world.registry), identity, refused, None)
}

/// What a report entry says: the tenure, the role, the serving state, and the recovery part's kind and outcome.
type Entry = (
    Option<(ShardGeneration, ActivatedEpoch)>,
    Option<RecordedRole>,
    Option<State>,
    Option<RecoveryKind>,
    Option<RecoveryOutcome>,
);

/// What a status says: its phase, the exit label of the volume's last end that it carries, and its entry.
type Said = (Phase, Option<Label>, Option<Entry>);

fn said(status: &Status) -> Said {
    let entry = status.entry.map(|entry| {
        let recovery = entry.recovery;
        let ended = (recovery.kind, recovery.outcome);
        (entry.tenure, entry.role, entry.serving, ended.0, ended.1)
    });
    (status.phase, status.ended, entry)
}

/// What a volume's recovery part says: its kind, its outcome, its check, its next step and the store's class.
type Recovered = (
    Option<RecoveryKind>,
    Option<RecoveryOutcome>,
    Option<RecoveryCheck>,
    Option<RecoveryNext>,
    Option<StoreClass>,
);

/// How one incarnation ended.
#[derive(Debug, PartialEq)]
struct Ends {
    from: Road,
    to: Road,
    exit: Exit,
    open: Opening,
    /// The reservation commands the table logged in its time, whoever issued them.
    issued: Vec<&'static str>,
    recovery: Recovered,
    said: Vec<Said>,
    /// What the cold fallback of a bring-up that ended short of `Live` came to.
    fallback: Option<Fell>,
    /// Whether the shard record behind it names a checkpoint, the one that the record ahead of it named with the same
    /// cut.
    checkpoint: bool,
    /// Whether the record named the host in no role, so the incarnation waited.
    unnamed: bool,
}

impl Ends {
    /// A restart from the record `from`, started with the label `ended`, that completes one attempt on and serves
    /// to its stop. Under `RecoveryKind::Lineage` it registers and preempts the recorded holder, and under
    /// `RecoveryKind::Restart` it preempts its own pair. It says that it starts, that it serves, and that it serves
    /// with the owner's entry.
    fn serves(from: Road, by: RecoveryKind, ended: Label) -> Self {
        let (owner, standby, attempts) = from;
        let tenure = (shard_record().generation, epoch(attempts + 1));
        let issued = match by {
            RecoveryKind::Lineage => vec!["report", "register", "lineage", "report", "report"],
            _ => vec!["report", "preempt", "report", "report"],
        };
        let completed = Some(RecoveryOutcome::Completed);
        let entry = (
            Some(tenure),
            Some(RecordedRole::Owner),
            Some(State::Serving),
            Some(by),
            completed,
        );
        Self {
            from,
            to: (owner, standby, attempts + 1),
            exit: Exit::Stopped,
            open: Opening::Warm(tenure.0, tenure.1, None),
            issued,
            recovery: (Some(by), completed, None, None, None),
            said: vec![
                (Phase::Starting, Some(ended), None),
                (Phase::Serving, Some(ended), None),
                (Phase::Serving, Some(ended), Some(entry)),
            ],
            fallback: None,
            checkpoint: true,
            unnamed: false,
        }
    }

    /// A restart from `from` that ends held at its bump, refused on the exact version of its first record read since
    /// another writer moved the record to `to` behind that read. It issues its first Report alone and says that it
    /// starts, and nothing of the hold.
    fn held_at_its_bump((from, to): (Road, Road), ended: Label) -> Self {
        let refusal = crate::storage::store::Refusal::Condition;
        let check = restart::Check::Bump(StoreError::Refused(refusal));
        Self {
            to,
            exit: Exit::Held {
                recovery: target(from.0, from.2),
            },
            open: Opening::Refused(Cause::Restart(check)),
            issued: vec!["report"],
            recovery: (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Bump),
                Some(RecoveryNext::Hold),
                Some(StoreClass::Refused),
            ),
            said: vec![(Phase::Starting, Some(ended), None)],
            ..Self::serves(from, RecoveryKind::Restart, ended)
        }
    }

    /// What a restart says that ends held at a check behind the driver's attach: that it starts, and the hold, with
    /// the owner's entry at the tenure `attempts`.
    fn says_held(attempts: u32, by: RecoveryKind, ended: Label) -> Vec<Said> {
        let entry = (
            Some((shard_record().generation, epoch(attempts))),
            Some(RecordedRole::Owner),
            None,
            Some(by),
            Some(RecoveryOutcome::Refused),
        );
        vec![
            (Phase::Starting, Some(ended), None),
            (Phase::Held, Some(Label::Held), Some(entry)),
        ]
    }

    /// A restart from `from` that ends held in its lineage arm, behind its bump, at a Register that completes with
    /// Reservation Conflict.
    fn held_in_its_arm(from: Road, ended: Label) -> Self {
        let attempts = from.2 + 1;
        let register = restart::Lineage::Register(restart::Failed(Some(conflict())));
        Self {
            exit: Exit::Held {
                recovery: target(from.0, attempts),
            },
            open: Opening::Refused(Cause::Restart(restart::Check::Lineage(register))),
            issued: vec!["report", "register"],
            recovery: (
                Some(RecoveryKind::Lineage),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::RecordedHolder),
                Some(RecoveryNext::Hold),
                None,
            ),
            said: Self::says_held(attempts, RecoveryKind::Lineage, ended),
            ..Self::serves(from, RecoveryKind::Lineage, ended)
        }
    }
}

/// The status Reservation Conflict, which a device also gives a command of a registration that a preempt removed.
fn conflict() -> DeviceStatus {
    DeviceStatus::Nvme(crate::failover::evidence::RESERVATION_CONFLICT << 1)
}

/// How one incarnation starts, and what runs inside it.
struct Begins {
    /// The run it publishes as.
    run: Run,
    /// Whether a takeover write of an earlier run could still account for a role change that it reads.
    unsettled: bool,
    /// The exit label of the volume's last end.
    ended: Label,
    /// The exit that the first serving turn with an entry returns, in the place of the stop.
    exit: Option<Exit>,
    /// The attach error the connect returns in the driver's place.
    refused: Option<SpdkAttachError>,
    /// Runs in the connect, behind a restart's first record reads and ahead of its bump.
    connecting: Box<dyn FnMut()>,
    /// Runs at each reading of the turn clock.
    reading: Reading<'static>,
    /// Runs at each view period of a wait, behind the take of the status cell there.
    parking: Box<dyn FnMut()>,
}

impl Begins {
    /// The first run behind the production wait, which is run 7 ([`waits`]), or behind a hold the run next to it. It
    /// starts unsettled.
    fn under(ended: Label) -> Self {
        Self {
            run: run(if ended == Label::Held { 9 } else { 8 }),
            unsettled: true,
            ended,
            exit: None,
            refused: None,
            connecting: Box::new(|| {}),
            reading: Box::new(|_, _, _| {}),
            parking: Box::new(|| {}),
        }
    }
}

/// One incarnation over `world`, as C or, where the world is not the standby's, as A, with the statuses it
/// published, all of them through its link. A tenure stops at the first serving turn whose owner holds an entry, and
/// a wait at its second view period. The cell is read at each reading of the turn clock, at each view period and
/// behind the run.
///
/// It starts unsettled or settled as `begins` says. Each run of this file's own cases starts unsettled, as its
/// supervisor starts it: C's wait is the first run of C's supervisor, A's runs follow A's takeover, and none follows
/// one that served. Each run of A on the timelines of [`seconds`] starts settled, and there one follows a tenure that
/// served.
fn comes_up(world: &World, begins: Begins) -> (Ends, Vec<Status>) {
    let (link, taken) = (Link::default(), RefCell::new(Vec::new()));
    let take = || (taken.borrow_mut()).extend(std::iter::from_fn(|| link.status.take()));
    let (before, logged) = (shard_now(&world.store), commands(&world.registry).len());
    let (mut reading, mut parking) = (begins.reading, begins.parking);
    let mut park = || {
        take();
        parking();
    };
    let drive = Drive {
        holder: match world.standby {
            true => c_holder(),
            false => *inputs().holder(),
        },
        entered: true,
        run: begins.run,
        unsettled: begins.unsettled,
        exit: begins.exit,
        ended: Some(begins.ended),
        refused: begins.refused,
        connecting: begins.connecting,
        reading: Box::new(|count, device, stop| {
            take();
            reading(count, device, stop);
        }),
        park: &mut park,
        ..Drive::plain()
    };
    let ran = incarnation(world, &link, drive);
    take();
    ends_of(world, (before, logged), ran, taken.take())
}

/// How the incarnation `ran` over `world` ended, with the statuses it published, all of them through its link.
/// `before` is the shard record ahead of it, `logged` the count of commands the table had logged by then, and
/// `statuses` what its cell gave.
fn ends_of(
    world: &World,
    (before, logged): (ShardRecord, usize),
    ran: Ran,
    statuses: Vec<Status>,
) -> (Ends, Vec<Status>) {
    let ending = ran.ending.expect("an incarnation ends");
    assert_eq!(ending.unpublished, None, "the link took each status");
    let part = ran.status.recovery(0);
    let record = shard_now(&world.store);
    let named = |record: &ShardRecord| Some((record.checkpoint?, record.cut));
    let ends = Ends {
        from: road_of(&before),
        to: road_of(&record),
        exit: ending.exit,
        // The row leaves out what a warm open knows of its host's registrant, which the cases of
        // `incarnation_tests.rs` hold, so a row compares the open's generation and epoch.
        open: match ending.open {
            Opening::Warm(g, a, _) => Opening::Warm(g, a, None),
            other => other,
        },
        issued: commands(&world.registry).split_off(logged),
        recovery: (part.kind, part.outcome, part.check, part.next, part.store),
        said: statuses.iter().map(said).collect(),
        fallback: ending.fallback,
        checkpoint: named(&record).is_some() && named(&record) == named(&before),
        unnamed: ending.role == Some(Role::Unnamed),
    };
    (ends, statuses)
}

/// The statuses an agent takes over a timeline, each with its second.
struct Feed(Vec<(u64, Status)>);

impl Feed {
    /// What C's production wait publishes over the shard record `before` to the second `until`.
    fn waits(before: ShardRecord, until: u64) -> Self {
        let mut stops = |second, stop: &AtomicBool| {
            stop.store(second >= until, Ordering::Release);
        };
        Self::to(until, &waits(&store(before, with_c()), &mut stops).0)
    }

    /// Those of `statuses` to the second `until`.
    fn to(until: u64, statuses: &[(u64, Status)]) -> Self {
        let taken = statuses.iter().filter(|(second, _)| *second <= until);
        Self(taken.copied().collect())
    }

    /// Adds `statuses` as their run published them: the first at the second `starting`, the second at `serving`,
    /// each later one a second on, and the last once more each second to `until`, as a serving tenure publishes each
    /// status period. None falls behind `until`.
    fn run(&mut self, statuses: &[Status], (starting, serving): (u64, u64), until: u64) {
        let (first, later) = statuses.split_first().expect("a run says that it starts");
        self.0.push((starting, *first));
        let laid = (serving..=until).zip(later.iter().chain(later.last().into_iter().cycle()));
        self.0
            .extend(laid.map(|(second, status)| (second, *status)));
    }
}

/// What an agent read and sealed over one timeline.
#[derive(Debug, PartialEq)]
struct Sealed {
    /// The seconds of the sealed reports.
    at: Vec<u64>,
    /// One mark a report, by the shard's entry in it: `s` in phase `Standby`, `h` in phase `Held`, `b` in another
    /// phase with no tenure, of a process that began again and has not served, `o` in phase `Serving` with the
    /// owner's role at the tenure that the synced record gives the agent's host, `?` in any other with a tenure, and
    /// `.` where the report holds no entry.
    marks: String,
    /// One figure a report: the count of the gauge producer-missing, and `-` where it reads unavailable.
    missing: String,
    /// The second of the first report marked `o`.
    owned: Option<u64>,
    /// The firings of the alarm row `producer-missing` over the reports, and the second of the first.
    fired: (usize, Option<u64>),
    /// The seconds whose turn left the health bit unhealthy.
    unhealthy: Vec<u64>,
    /// The turns at which the agent refused something, a sync among them.
    refusing: u64,
}

impl Sealed {
    /// A timeline whose host reads healthy throughout and whose alarm row is quiet: one report each ten seconds
    /// from the first second on.
    fn quiet(marks: &str, missing: &str, owned: Option<u64>) -> Self {
        Self {
            at: (0..marks.len() as u64).map(|at| 1 + 10 * at).collect(),
            marks: marks.to_owned(),
            missing: missing.to_owned(),
            owned,
            fired: (0, None),
            unhealthy: Vec::new(),
            refusing: 0,
        }
    }
}

/// The production agent of C's host over `seconds` seconds of a schedule: one turn a second, which is the product's
/// status period, and one report each ten, a writer period that the case sets. Each turn syncs the record that
/// `records` lists from the latest second at or before it and takes the statuses of `feed` at its second. The
/// reports are read as [`reported`] reads them.
fn seals(records: &[(u64, ShardRecord)], feed: &Feed, seconds: u64) -> Sealed {
    let own = c_host();
    let placement = [own, a_host(), b_host(), host(22)].map(|host| (host, Partition(1)));
    let directory = directory(1, &placement);
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own),
        reporting(own, 10 * STATUS_US),
    )
    .expect("an agent");
    let mut sealed = Sealed::quiet("", "", None);
    let mut reports = Vec::new();
    for second in 1..=seconds {
        let now = second * STATUS_US;
        let listed = records.iter().rfind(|(from, _)| *from <= second);
        let (_, record) = listed.expect("a record from the first second on");
        let taken = feed.0.iter().filter(|(at, _)| *at == second);
        let taken: Vec<Status> = taken.map(|(_, status)| *status).collect();
        let synced = Synced {
            records: &[*record],
            directory: &directory,
        };
        let out = agent.turn(
            now,
            Turn {
                statuses: &taken,
                sync: Some(synced),
                clock: clock(now),
                ..Turn::NONE
            },
        );
        sealed.refusing += u64::from(!out.refused.is_empty());
        if !agent.healthy(now) {
            sealed.unhealthy.push(second);
        }
        reports.extend(out.report.map(|bytes| (second, *record, bytes)));
    }
    let Reports {
        at,
        marks,
        missing,
        owned,
        fired,
    } = reported(own, reports);
    Sealed {
        at,
        marks,
        missing,
        owned,
        fired,
        ..sealed
    }
}

/// What the sealed reports of one host say: the fields of [`Sealed`] that no turn of its agent gives.
#[derive(Debug, Default, PartialEq)]
struct Reports {
    at: Vec<u64>,
    marks: String,
    missing: String,
    owned: Option<u64>,
    fired: (usize, Option<u64>),
}

/// The reading of the sealed reports of the host `own`, each given with its second and the record synced there. Each
/// report goes through the production reader and, as its contract view, to the reference evaluator of the alarm
/// catalog.
fn reported(own: Host, reports: Vec<(u64, ShardRecord, Vec<u8>)>) -> Reports {
    let (mut reader, mut inputs) = (Reader::default(), Vec::new());
    let mut sealed = Reports::default();
    for (second, record, bytes) in reports {
        let now = second * STATUS_US;
        let report = reader.accept(&bytes, reader_key).expect("a sealed report");
        let entry = report.entries.iter().find(|entry| entry.shard == shard());
        let tenure = (record.generation, epoch(record.attempts));
        let owner = (record.owner == own).then_some(tenure);
        let mark = match entry.map(|entry| (entry.phase, entry.role, entry.tenure)) {
            None => '.',
            Some((Some(Phase::Standby), ..)) => 's',
            Some((Some(Phase::Held), ..)) => 'h',
            Some((_, _, None)) => 'b',
            Some((Some(Phase::Serving), Some(RecordedRole::Owner), held)) if held == owner => 'o',
            Some(_) => '?',
        };
        if mark == 'o' {
            sealed.owned.get_or_insert(second);
        }
        sealed.at.push(second);
        sealed.marks.push(mark);
        sealed.missing += &match report.host.producer_missing {
            Members::Known { used, .. } => used.to_string(),
            Members::Unavailable => "-".to_owned(),
        };
        inputs.push(Input::Record {
            at_us: now,
            source: "report",
            view: crate::failover::report::tests::view(&report),
        });
    }
    let ticket = row(&catalog(), "producer-missing");
    let fired = evaluate(&ticket, &inputs, Deltas::ResetAware);
    let first = fired.first().map(|first| first.at_us / STATUS_US);
    sealed.fired = (fired.len(), first);
    sealed
}

/// The seconds of one handoff as a schedule that the case hands the agent of its target's host. No supervisor timed
/// one of them.
#[derive(Debug, Clone, Copy)]
struct Clock {
    /// The second of the first sync that lists the record the transfer wrote.
    write: u64,
    /// The seconds the wait goes on publishing behind that sync, short of its next role read.
    view: u64,
    /// The seconds laid between the wait's end and the restart's `Starting` status, for the supervisor's backoff.
    backoff: u64,
    /// The seconds laid from the `Starting` status to the first serving status, for the sequence, the bring-up and
    /// the load.
    load: u64,
}

/// A handoff's target reports no owner's entry from the first sync that names it owner to the first serving status
/// that holds one, and the gauge producer-missing counts the owned role over each report in between. The alarm row
/// fires at the third such report in a row, so by the length of the gap and by where the sync falls between two
/// reports. The host reads healthy throughout, since the record names no standby.
///
/// A's duties commit the transfer inside C's wait, at second 25, right behind a role read of the wait. The wait
/// publishes each second to its next role read two seconds on, and ends there for a rerun: it started unsettled and
/// read no write under A's tenure, which would have settled it. C's restart behind that serves through its lineage
/// arm. The production agent of C's host meets both on the schedule of each clock.
///
/// The assertions are tuples. The pieces: the record ahead of A's tenure, the record it left, A's exit, the last
/// status of its tracked request, the wait's status with whether its entry reads named, the seconds it published at
/// and the second of its end with its exit, and the restart's ends. The seconds of a clock: the `Starting` status, the
/// first serving status, the first status with an entry, and the gap from the first sync that names C owner to that
/// status. What the agent sealed is a [`Sealed`].
#[test]
fn a_handoff_target_s_reports_count_its_role_missing_from_the_owner_sync_to_its_first_entry() {
    let volume = warm_volume_certified(0);
    let (store, mut volume, mut handed) = (volume.0.clone(), Some(volume), None);
    let transfers = &mut |second, _: &AtomicBool| {
        if second == 25 {
            handed = volume.take().map(hands_over);
        }
    };
    let (waited, waits) = waits(&store, transfers);
    let (transferred, named) = handed.expect("the transfer inside the wait");
    let (before, left, world) = (named.before, named.left, named.world);
    let mut published: Vec<u64> = waited.iter().map(|(second, _)| *second).collect();
    published.dedup();
    let says = |status: &Status| (said(status), status.entry.and_then(|entry| entry.named));
    let mut says: Vec<_> = waited.iter().map(|(_, status)| says(status)).collect();
    says.dedup();
    // The supervisor starts the restart under the label of the exit that the wait ended with.
    let exit = waits.1.as_ref().expect("the wait ended by itself");
    let (ends, restart) = comes_up(&world, Begins::under(Label::from(exit)));
    let standby = (None, Some(RecordedRole::Standby), None, None, None);
    let handed: Road = (c_host(), None, 6);
    assert_eq!(
        (
            (road_of(&before), road_of(&left)),
            transferred,
            (says, published, waits),
            ends,
        ),
        (
            ((a_host(), Some(c_host()), 4), handed),
            (Exit::Stopped, Some(ExitStatus::Exited)),
            (
                vec![((Phase::Standby, None, Some(standby)), Some(true))],
                (1..=27).collect(),
                (27, Some(Exit::Rerun(Rerun::RoleUnsettled))),
            ),
            Ends::serves(handed, RecoveryKind::Lineage, Label::Rerun),
        ),
        "the transfer, the wait and the restart"
    );
    let served = shard_now(&world.store);
    let seconds = 100;

    let stays = seals(&[(1, before)], &Feed::waits(before, seconds), seconds);
    let quiet = Sealed::quiet("ssssssssss", "0000000000", None);
    assert_eq!(stays, quiet, "control: a standby that stays one");

    let entered = *restart.last().expect("the restart's last status");
    let serves = Feed((1..=seconds).map(|second| (second, entered)).collect());
    let quiet = Sealed::quiet("oooooooooo", "0000000000", Some(1));
    let serves = seals(&[(1, served)], &serves, seconds);
    assert_eq!(serves, quiet, "control: an owner that serves throughout");

    let clock = |write, view, backoff, load| Clock {
        write,
        view,
        backoff,
        load,
    };
    let none = (0, None);
    let arms = [
        // The restart serves ahead of the next report, so no report misses the role.
        (
            (clock(25, 0, 1, 0), (26, 26, 27, 2)),
            ("sssooooooo", "0000000000", 31, none),
        ),
        (
            (clock(25, 2, 8, 0), (35, 35, 36, 11)),
            ("sss.oooooo", "0001000000", 41, none),
        ),
        (
            (clock(25, 0, 1, 20), (26, 46, 47, 22)),
            ("sssbbooooo", "0001100000", 51, none),
        ),
        (
            (clock(25, 2, 8, 20), (35, 55, 56, 31)),
            ("sss.bboooo", "0001110000", 61, (1, Some(51))),
        ),
        (
            (clock(25, 0, 1, 40), (26, 66, 67, 42)),
            ("sssbbbbooo", "0001111000", 71, (1, Some(51))),
        ),
        // One gap of 23 seconds covers three reports where the sync falls in a report's second, and two a second on.
        (
            (clock(21, 0, 1, 21), (22, 43, 44, 23)),
            ("sssbbooooo", "0011100000", 51, (1, Some(41))),
        ),
        (
            (clock(22, 0, 1, 21), (23, 44, 45, 23)),
            ("sssbbooooo", "0001100000", 51, none),
        ),
    ];
    let holds = restart.iter().position(|status| status.entry.is_some());
    let holds = holds.expect("a status with an entry") as u64;
    for ((at, laid), (marks, missing, owned, fired)) in arms {
        let starting = at.write + at.view + at.backoff;
        let serving = starting + at.load;
        let entered = serving + holds - 1;
        let gap = entered - at.write;
        assert_eq!((starting, serving, entered, gap), laid, "{at:?}");
        let mut feed = Feed::to(at.write + at.view, &waited);
        feed.run(&restart, (starting, serving), seconds);
        let records = [(1, before), (at.write, left), (serving, served)];
        let expected = Sealed {
            fired,
            ..Sealed::quiet(marks, missing, Some(owned))
        };
        assert_eq!(seals(&records, &feed, seconds), expected, "{at:?}");
    }
}

/// What the agent seals over one minute of the timeline that `laid` lays for a restart's load, at a load of one
/// second and of twenty: the short one leaves no report without the owner's entry, the long one two. A run that
/// starts at the eighth second under the label `held`, with a standby named elsewhere, reads unhealthy from that
/// second to its first serving status.
fn seals_by_load(arm: &str, held: bool, laid: impl Fn(u64) -> (Feed, Vec<(u64, ShardRecord)>)) {
    for (load, marks, missing, owned) in [(1, "sooooo", "000000", 11), (20, "sbbooo", "011000", 31)]
    {
        let (feed, records) = laid(load);
        let expected = Sealed {
            unhealthy: match held {
                true => (8..8 + load).collect(),
                false => Vec::new(),
            },
            ..Sealed::quiet(marks, missing, Some(owned))
        };
        let sealed = seals(&records, &feed, 60);
        assert_eq!(sealed, expected, "{arm}, {load} s of load");
    }
}

/// C's restart over the world of `named`, whose record names C owner at `attempts`, beside one designation over
/// C's tenure, in three arms over a world each:
///
/// - control: no designation. The restart serves.
/// - control: the designation ahead of the restart. The restart serves and keeps the standby.
/// - The designation in the restart's connect, behind its first record reads and ahead of its bump. The bump's
///   condition fails, the restart ends held, and the rerun under the label `held` serves and keeps the standby.
///
/// The host reads unhealthy in the third arm alone, while the rerun loads.
fn restarts_beside_a_designation(named: impl Fn() -> Named, attempts: u32) {
    let alone: Road = (c_host(), None, attempts);
    let lineage = RecoveryKind::Lineage;

    let arm = "control: no designation";
    let over = named();
    let (ends, statuses) = comes_up(&over.world, Begins::under(over.ended));
    assert_eq!(ends, Ends::serves(alone, lineage, over.ended), "{arm}");
    let served = shard_now(&over.world.store);
    seals_by_load(arm, false, |load| {
        let mut feed = Feed::waits(over.before, 5);
        feed.run(&statuses, (6, 6 + load), 60);
        let records = vec![(1, over.before), (5, over.left), (6 + load, served)];
        (feed, records)
    });

    let arm = "control: the designation ahead of the restart";
    let over = named();
    let beside: Road = (c_host(), Some(over.standby), attempts);
    let answered = designates(&over.world.store, over.standby);
    assert_eq!(answered, Ok(beside), "{arm}");
    let designated = shard_now(&over.world.store);
    let (ends, statuses) = comes_up(&over.world, Begins::under(over.ended));
    assert_eq!(ends, Ends::serves(beside, lineage, over.ended), "{arm}");
    let served = shard_now(&over.world.store);
    seals_by_load(arm, false, |load| {
        let mut feed = Feed::waits(over.before, 5);
        feed.run(&statuses, (6, 6 + load), 60);
        let ahead = [(1, over.before), (5, over.left), (6, designated)];
        (feed, [&ahead[..], &[(6 + load, served)]].concat())
    });

    let arm = "the designation in the restart's connect";
    let over = named();
    let answered = Rc::new(RefCell::new(None));
    let (racing, answers, standby) = (over.world.store.clone(), Rc::clone(&answered), over.standby);
    let begins = Begins {
        connecting: Box::new(move || {
            *answers.borrow_mut() = Some(designates(&racing, standby));
        }),
        ..Begins::under(over.ended)
    };
    let (ends, first) = comes_up(&over.world, begins);
    let held = Ends::held_at_its_bump((alone, beside), over.ended);
    assert_eq!(ends, held, "{arm}");
    assert_eq!(answered.take(), Some(Ok(beside)), "{arm}");
    let designated = shard_now(&over.world.store);
    let (ends, second) = comes_up(&over.world, Begins::under(Label::Held));
    let rerun = Ends::serves(beside, lineage, Label::Held);
    assert_eq!(ends, rerun, "the rerun behind {arm}");
    let served = shard_now(&over.world.store);
    seals_by_load(arm, true, |load| {
        let mut feed = Feed::waits(over.before, 5);
        feed.run(&first, (6, 6), 6);
        feed.run(&second, (8, 8 + load), 60);
        let ahead = [(1, over.before), (5, over.left), (6, designated)];
        (feed, [&ahead[..], &[(8 + load, served)]].concat())
    });
}

/// C's restart over the world of `named`, whose record names C owner at `attempts`, that ends held in its lineage
/// arm: its Register completes with Reservation Conflict behind its bump. The designation over C's tenure commits
/// behind that hold, and the rerun under the label `held` takes the arm again and serves.
///
/// The rerun loads for thirty seconds, so three reports in a row count the owned role missing and the alarm row
/// fires. The health is that rerun's: its `Starting` status under the label `held` reaches the agent at second 8, ahead
/// of each sync that names a standby. The host reads healthy throughout while the synced record names none, and
/// unhealthy from the second of the sync that names one to the first serving status. No sync that names a standby falls
/// inside the first hold, whose host this says nothing of.
fn a_designation_behind_a_held_restart(named: &Named, attempts: u32) {
    let (world, standby) = (&named.world, named.standby);
    world.registry.borrow_mut().mutation_status = Some(conflict());
    let alone: Road = (c_host(), None, attempts);
    let (ends, first) = comes_up(world, Begins::under(named.ended));
    let held = Ends::held_in_its_arm(alone, named.ended);
    assert_eq!(ends, held, "the restart whose Register meets a conflict");
    let held = shard_now(&world.store);

    let beside: Road = (c_host(), Some(standby), attempts + 1);
    let answered = designates(&world.store, standby);
    assert_eq!(answered, Ok(beside), "the designation behind the hold");
    let designated = shard_now(&world.store);

    let (ends, second) = comes_up(world, Begins::under(Label::Held));
    let rerun = Ends::serves(beside, RecoveryKind::Lineage, Label::Held);
    assert_eq!(ends, rerun, "the rerun behind the hold");
    let served = shard_now(&world.store);

    let (serving, seconds) = (8 + 30, 70);
    let mut feed = Feed::waits(named.before, 5);
    feed.run(&first, (6, 6), 6);
    feed.run(&second, (8, serving), seconds);
    let fires = || Sealed {
        fired: (1, Some(31)),
        ..Sealed::quiet("shhhooo", "0111000", Some(41))
    };
    let unnamed = ShardRecord {
        standby: None,
        ..served
    };
    let behind = [(1, named.before), (5, named.left), (6, held)];
    let records = [&behind[..], &[(serving, unnamed)]].concat();
    let sealed = seals(&records, &feed, seconds);
    assert_eq!(sealed, fires(), "control: no standby to the end");
    let records = [&behind[..], &[(16, designated), (serving, served)]].concat();
    let expected = Sealed {
        unhealthy: (16..serving).collect(),
        ..fires()
    };
    let sealed = seals(&records, &feed, seconds);
    assert_eq!(sealed, expected, "the designation synced at second 16");
}

/// A designation of the former owner that commits between the first record read of a handoff target's restart and
/// its bump ends that restart held. The rerun behind it completes and keeps the standby, and the target's host reads
/// unhealthy while that rerun loads.
///
/// The arms and their readings are those of [`restarts_beside_a_designation`]: an incarnation's [`Ends`], the road
/// that a designation answered, and a timeline's [`Sealed`].
#[test]
fn a_designation_between_a_handoff_target_s_record_read_and_its_bump_holds_the_restart() {
    restarts_beside_a_designation(|| handed().1, 6);
}

/// A handoff's target whose lineage arm held loads again under the label `held`. While it loads, its host reads
/// healthy for as long as the record names no standby, and unhealthy once its agent syncs the designation of the
/// former owner.
///
/// The readings are those of [`a_designation_behind_a_held_restart`]: an incarnation's [`Ends`], the road that the
/// designation answered, and a timeline's [`Sealed`].
#[test]
fn a_handoff_target_held_on_its_lineage_arm_reads_unhealthy_once_the_outgoing_owner_is_designated()
{
    a_designation_behind_a_held_restart(&handed().1, 6);
}

/// C's takeover that stops behind its acknowledged write, at a connect that refuses, leaves the record naming C over
/// A's holding, and C's restarts from there go the roads of a handoff's target: each serves through the lineage arm,
/// a designation in the connect holds one restart at its bump, and a designation behind a held restart turns the
/// host unhealthy while the rerun loads. The takeover fenced A, so each designation names B.
///
/// The agent of these timelines sent no nomination for C's tenure, as one that started again behind the takeover. A
/// host whose own agent sent it reads healthy there until C serves, where that agent's first sync that names C owner
/// reads one attempt above the nomination's target (`Agent::sync` in `host::agent` marks the takeover). A first sync
/// behind the bump of C's next start reads two above it and marks nothing, and the host is judged as here.
///
/// A designation inside a takeover needs a live B, which the takeover finds unfenced when it reads the volume record
/// behind its second Report: it refuses behind its write, and the record keeps the standby. The control beside it
/// completes.
///
/// The readings are a takeover's [`Taken`], those of [`restarts_beside_a_designation`] and of
/// [`a_designation_behind_a_held_restart`], and the road that the designation inside the takeover answered.
#[test]
fn a_takeover_stopped_behind_its_write_restarts_through_the_lineage_arm_under_a_designation() {
    let from: Road = (a_host(), Some(c_host()), 4);
    let (taken, named) = stopped();
    let left: Road = (c_host(), None, 5);
    let refused = Taken::unconnected((from, left));
    assert_eq!(taken, refused, "the takeover whose connect refuses");
    restarts_beside_a_designation(|| stopped().1, 5);
    a_designation_behind_a_held_restart(&named, 5);

    let commands = ["report", "lineage", "report"];
    let taken = takes(&World::fenced(), Identity::standby(), None);
    let completed = Taken::completed((from, c_host()), &commands);
    assert_eq!(taken, completed, "control: no designation inside it");

    let world = World::fenced();
    let answered = RefCell::new(None);
    let designating = || *answered.borrow_mut() = Some(designates(&world.store, b_host()));
    let taken = takes_beside(
        (&world.store, &world.registry),
        Identity::standby(),
        None,
        Some(&designating),
    );
    let beside: Road = (c_host(), Some(b_host()), 5);
    let unfenced = Cause::Takeover(takeover::Check::Unfenced);
    let unfenced = (unfenced, RecoveryCheck::Unfenced);
    let refused = Taken::refused((from, beside), unfenced, "driver", &commands);
    assert_eq!(taken, refused, "a designation inside the takeover");
    assert_eq!(answered.take(), Some(Ok(beside)), "that designation");
}

/// The world behind A's takeover over the tenure that A's own transfer gave C, for A's next incarnation, with the
/// road that A's designation answered and what the takeover left. C is fenced behind the designation, as the
/// takeover requires.
fn taken_back() -> (Result<Road, StoreError>, Taken, World) {
    let world = handed().1.world;
    let answered = designates(&world.store, a_host());
    fence_owner(&world.store);
    let taken = takes(&world, Identity::owner(), None);
    let world = World {
        standby: false,
        ..world
    };
    (answered, taken, world)
}

/// A, designated over a successor that stopped while A's own pair still holds the reservation, takes the shard back
/// in two incarnations. Its takeover commits and refuses at its first Report: the holder is its own pair, which no
/// lineage preempt names, and the wait's typed cause says so. The wait ends for a rerun, and A's next incarnation, one
/// attempt on, preempts that pair and serves. A designation of B that commits in that incarnation's connect holds it
/// at its bump, and the rerun behind it serves with the standby kept.
///
/// The readings are an incarnation's [`Ends`], a takeover's [`Taken`] and the road that a designation answered.
#[test]
fn a_predecessor_designated_over_a_stopped_successor_takes_the_shard_back_in_two_incarnations() {
    let successor: Road = (c_host(), None, 6);
    let over = handed().1;
    let (ends, _) = comes_up(&over.world, Begins::under(over.ended));
    let serves = Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);
    assert_eq!(ends, serves, "control: the successor's restart");

    let (answered, taken, world) = taken_back();
    let designated: Road = (c_host(), Some(a_host()), 6);
    assert_eq!(answered, Ok(designated), "the predecessor's designation");
    let back: Road = (a_host(), None, 7);
    let own_holds = Cause::Takeover(takeover::Check::Holder(HolderRefusal::Own));
    let holds = (own_holds, RecoveryCheck::Holder);
    let refused = Taken::refused((designated, back), holds, "driver", &["report"]);
    assert_eq!(taken, refused, "the takeover on its own holder");
    let (ends, _) = comes_up(&world, Begins::under(Label::Takeover));
    let serves = Ends::serves(back, RecoveryKind::Restart, Label::Takeover);
    assert_eq!(ends, serves, "the predecessor's next incarnation");

    let (_, _, world) = taken_back();
    let answered = Rc::new(RefCell::new(None));
    let (racing, answers) = (world.store.clone(), Rc::clone(&answered));
    let begins = Begins {
        connecting: Box::new(move || {
            *answers.borrow_mut() = Some(designates(&racing, b_host()));
        }),
        ..Begins::under(Label::Takeover)
    };
    let (ends, _) = comes_up(&world, begins);
    let beside: Road = (a_host(), Some(b_host()), 7);
    let held = Ends::held_at_its_bump((back, beside), Label::Takeover);
    assert_eq!(ends, held, "a designation in that incarnation's connect");
    assert_eq!(answered.take(), Some(Ok(beside)), "B's designation");
    let (ends, _) = comes_up(&world, Begins::under(Label::Held));
    let serves = Ends::serves(beside, RecoveryKind::Restart, Label::Held);
    assert_eq!(ends, serves, "the rerun behind the hold");

    let taken = takes(&World::fenced(), Identity::standby(), None);
    let from: Road = (a_host(), Some(c_host()), 4);
    let completed = Taken::completed((from, c_host()), &["report", "lineage", "report"]);
    assert_eq!(
        taken, completed,
        "control: C's takeover while A's pair holds"
    );
}

/// What a case runs inside a successor's load ([`acts_inside`]).
struct Inside {
    /// The reading of the turn clock it acts at, counted among those with a medium command of C's not yet executed;
    /// none for zero.
    nth: u32,
    act: Act,
    /// From that reading on, gives each medium command of C's not yet executed the status Reservation Conflict.
    fences: bool,
}

enum Act {
    Nothing,
    /// A's takeover, whose connect returns the attach error given, in the driver's place.
    Takes(Option<SpdkAttachError>),
    /// The reservation table holds A's pair alone, as the holder, and the shard record stays as it is.
    TableOfA,
}

/// What [`acts_inside`] did.
#[derive(Default)]
struct Acted {
    /// The reading of the turn clock at which it acted, counted as [`Inside::nth`] is.
    at: Cell<Option<u32>>,
    /// The readings with a medium command of C's not yet executed.
    waiting: Cell<u32>,
    /// The device of C's incarnation.
    device: RefCell<Option<SimControl>>,
    /// The road that A's designation answered.
    answered: RefCell<Option<Result<Road, StoreError>>>,
    taken: RefCell<Option<Taken>>,
    /// The medium commands it gave the status.
    faulted: Cell<u32>,
}

impl Acted {
    /// The reading, the answer and the count of commands.
    fn readings(&self) -> (Option<u32>, Option<Result<Road, StoreError>>, u32) {
        (self.at.get(), self.answered.take(), self.faulted.get())
    }

    /// The deposing statuses that C's device delivered, in their order. The device goes with the call.
    fn deposing(&self) -> Vec<DeviceStatus> {
        let device = self.device.take().expect("a reading of C's turn clock");
        let capture = device.capture();
        assert!(!capture.overflow, "the capture holds every completion");
        let delivered = capture.events.into_iter().filter_map(|event| match event {
            Captured::Delivered { status, .. } => Some(status),
            Captured::Submitted { .. } => None,
        });
        delivered.filter(|status| status.deposes()).collect()
    }
}

/// A hook for the turn clock of C's incarnation over `world` that acts once inside its load, as `inside` states. The
/// predecessor's takeover is its designation over the tenure C's restart left, C's fence, and the production wait.
/// The reservation double completes a medium command in every state of its table while its switches are off, so
/// `inside.fences` draws the exclusion of the preempted C on C's own commands.
fn acts_inside(world: &World, mut inside: Inside) -> (Reading<'static>, Rc<Acted>) {
    let acted = Rc::new(Acted::default());
    let (store, registry, noting) = (
        world.store.clone(),
        Rc::clone(&world.registry),
        Rc::clone(&acted),
    );
    let hook: Reading<'static> = Box::new(move |_, device, _| {
        (noting.device.borrow_mut()).get_or_insert_with(|| device.clone());
        let mut waiting = device.held();
        waiting.retain(|held| !held.moved && !held.posted);
        if waiting.is_empty() {
            return;
        }
        let seen = noting.waiting.get() + 1;
        noting.waiting.set(seen);
        if seen == inside.nth {
            noting.at.set(Some(seen));
            match std::mem::replace(&mut inside.act, Act::Nothing) {
                Act::Nothing => {}
                Act::Takes(refused) => {
                    *noting.answered.borrow_mut() = Some(designates(&store, a_host()));
                    fence_owner(&store);
                    let taken = takes_beside((&store, &registry), Identity::owner(), refused, None);
                    *noting.taken.borrow_mut() = Some(taken);
                }
                Act::TableOfA => registry.borrow_mut().entries = vec![registrant(own(), 1, true)],
            }
        }
        if inside.fences && seen >= inside.nth {
            for held in waiting {
                let fault = Fault::Status(conflict());
                let given = device.try_fault(held.token, fault).is_ok();
                noting.faulted.set(noting.faulted.get() + u32::from(given));
            }
        }
    });
    (hook, acted)
}

/// C's restart behind A's transfer, whose load a deposing status cuts, over a record that then reads `to`. The
/// bring-up ends held at C's own tenure of attempt 7 with its bootstrap unfinished, its one cold fallback holds
/// with the checkpoint still named, and it says that it starts and no more. Behind C's own commands the table
/// logged `inside`.
fn load_cut(to: Road, inside: &[&'static str]) -> Ends {
    use crate::host::fallback::Held;
    use crate::storage::MetadataOutcome::Bootstrapping;
    let successor: Road = (c_host(), None, 6);
    let serves = Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);
    Ends {
        to,
        exit: Exit::Held {
            recovery: target(c_host(), 7),
        },
        open: Opening::Refused(Cause::Open(OpenReason::Metadata(Bootstrapping))),
        issued: [&serves.issued[..], inside].concat(),
        said: vec![(Phase::Starting, Some(Label::Rerun), None)],
        fallback: Some(Fell::Back(Fallback::Held(Held::Outcome))),
        ..serves
    }
}

/// C's restart behind A's transfer, whose load goes on to its end beside a takeover of A that moved the record. The
/// open is warm at C's own tenure of attempt 7, no fallback runs, and the tenure ends deposed. Behind C's own
/// commands the table logged `inside`.
fn load_deposed(inside: &[&'static str]) -> Ends {
    let successor: Road = (c_host(), None, 6);
    let serves = Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);
    let withdrawn = (
        Some((shard_record().generation, epoch(7))),
        Some(RecordedRole::Standby),
        Some(State::Withdrawn),
        Some(RecoveryKind::Lineage),
        Some(RecoveryOutcome::Completed),
    );
    Ends {
        to: (a_host(), None, 8),
        exit: Exit::Deposed,
        issued: [&serves.issued[..], inside].concat(),
        said: vec![
            (Phase::Starting, Some(Label::Rerun), None),
            (Phase::Serving, Some(Label::Rerun), None),
            (Phase::Withdrawn, Some(Label::Rerun), Some(withdrawn)),
        ],
        ..serves
    }
}

/// C's next incarnation behind a held load, over the record `to`, which names C in no role. C is fenced, so its
/// wait's entry reads unrecorded. It issues no command and stops with the wait.
fn waits_unnamed(to: Road) -> Ends {
    let unrecorded = (None, Some(RecordedRole::Unrecorded), None, None, None);
    Ends {
        from: to,
        to,
        exit: Exit::Stopped,
        open: Opening::Refused(Cause::Exit(Exit::Stopped)),
        issued: Vec::new(),
        recovery: (None, None, None, None, None),
        said: vec![
            (Phase::Starting, Some(Label::Held), None),
            (Phase::Standby, None, Some(unrecorded)),
        ],
        fallback: None,
        checkpoint: true,
        unnamed: true,
    }
}

/// A's takeover inside the load of the successor that preempted it completes in its attempt, and the exclusion of the
/// preempted C cuts that load: C ends held at its own tenure, and not deposed, with its cold fallback held and the
/// checkpoint kept. C's next incarnation finds the record naming it in no role and waits. The takeover falls at the
/// first and at the third reading with a command of the load pending. The status alone, over a record that still
/// names C, ends the load the same way, and the rerun behind it serves by a preempt of C's own pair.
///
/// The readings are an incarnation's [`Ends`], a takeover's [`Taken`], and what the hook did: the reading it acted at,
/// the road that A's designation answered, and the medium commands it gave the status.
#[test]
fn a_predecessor_s_takeover_inside_a_successor_s_load_ends_that_load_held() {
    let loaded: Road = (c_host(), None, 7);
    let over = handed().1;
    let (ends, _) = comes_up(&over.world, Begins::under(over.ended));
    let serves = Ends::serves((c_host(), None, 6), RecoveryKind::Lineage, Label::Rerun);
    assert_eq!(ends, serves, "control: nothing inside the load");

    for nth in [1, 3] {
        let over = handed().1;
        let inside = Inside {
            nth,
            act: Act::Takes(None),
            fences: true,
        };
        let (reading, acted) = acts_inside(&over.world, inside);
        let begins = Begins {
            reading,
            ..Begins::under(over.ended)
        };
        let (ends, _) = comes_up(&over.world, begins);
        let designated: Road = (c_host(), Some(a_host()), 7);
        let completed = Taken::completed((designated, a_host()), &TAKES_FROM_C);
        let taken = acted.taken.take();
        assert_eq!(taken, Some(completed), "the takeover at reading {nth}");
        let back: Road = (a_host(), None, 8);
        assert_eq!(ends, load_cut(back, &TAKES_FROM_C), "the load cut at {nth}");
        let did = (Some(nth), Some(Ok(designated)), 1);
        assert_eq!(acted.readings(), did, "the hook at reading {nth}");

        let (ends, _) = comes_up(&over.world, Begins::under(Label::Held));
        assert_eq!(
            ends,
            waits_unnamed(back),
            "C's next incarnation behind {nth}"
        );
    }

    let over = handed().1;
    let inside = Inside {
        nth: 1,
        act: Act::Nothing,
        fences: true,
    };
    let (reading, acted) = acts_inside(&over.world, inside);
    let begins = Begins {
        reading,
        ..Begins::under(over.ended)
    };
    let (ends, _) = comes_up(&over.world, begins);
    assert_eq!(ends, load_cut(loaded, &[]), "control: the status alone");
    let did = (Some(1), None, 1);
    assert_eq!(acted.readings(), did, "control: the hook's status alone");
    let (ends, _) = comes_up(&over.world, Begins::under(Label::Held));
    let serves = Ends::serves(loaded, RecoveryKind::Restart, Label::Held);
    assert_eq!(ends, serves, "the rerun behind the status alone");
}

/// A's takeover inside the load of the successor that preempted it, which stops behind its write at a connect that
/// refuses, removes no registration of C's. C's load goes on to its end under the record that names A: the open is
/// warm at C's own attempt, no fallback runs, and the tenure ends deposed. A's next incarnation, whose connect
/// refuses again, holds at the takeover's attempt with no bump and no command.
///
/// The readings are an incarnation's [`Ends`], a takeover's [`Taken`], and what the hook did: the reading it acted at,
/// the road that A's designation answered, and the medium commands it gave a status.
#[test]
fn a_predecessor_s_takeover_that_stops_behind_its_write_leaves_the_successor_s_load_to_end_deposed()
{
    let over = handed().1;
    let (ends, _) = comes_up(&over.world, Begins::under(over.ended));
    let serves = Ends::serves((c_host(), None, 6), RecoveryKind::Lineage, Label::Rerun);
    assert_eq!(ends, serves, "control: nothing inside the load");

    let world = handed().1.world;
    let inside = Inside {
        nth: 1,
        act: Act::Takes(Some(SpdkAttachError::Connect)),
        fences: false,
    };
    let (reading, acted) = acts_inside(&world, inside);
    let begins = Begins {
        reading,
        ..Begins::under(Label::Rerun)
    };
    let (ends, _) = comes_up(&world, begins);
    let designated: Road = (c_host(), Some(a_host()), 7);
    let back: Road = (a_host(), None, 8);
    let stopped = Taken::unconnected((designated, back));
    assert_eq!(acted.taken.take(), Some(stopped), "the stopped takeover");
    assert_eq!(
        ends,
        load_deposed(&[]),
        "the load beside the stopped takeover"
    );
    let did = (Some(1), Some(Ok(designated)), 0);
    assert_eq!(acted.readings(), did, "the hook");

    let predecessor = World {
        standby: false,
        ..world
    };
    let begins = Begins {
        refused: Some(SpdkAttachError::Connect),
        ..Begins::under(Label::Takeover)
    };
    let (ends, _) = comes_up(&predecessor, begins);
    let connect = OpenReason::Driver(SpdkAttachError::Connect);
    let held = Ends {
        to: back,
        exit: Exit::Held {
            recovery: target(a_host(), 8),
        },
        open: Opening::Refused(Cause::Open(connect)),
        issued: Vec::new(),
        recovery: (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Ready),
            Some(RecoveryNext::Hold),
            None,
        ),
        said: Ends::says_held(8, RecoveryKind::Restart, Label::Takeover),
        ..Ends::serves(back, RecoveryKind::Restart, Label::Takeover)
    };
    assert_eq!(ends, held, "the predecessor's next incarnation");
}

/// The reservation commands of A's takeover over C, whose restart preempted A's registration.
const TAKES_FROM_C: [&str; 4] = ["report", "register", "lineage", "report"];

/// The rules of the reservation double that a case switches on (`Registry::exclusion` and `Registry::abort`).
#[derive(Debug, Clone, Copy)]
struct Rules {
    exclusion: bool,
    abort: bool,
}

const NEITHER: Rules = Rules {
    exclusion: false,
    abort: false,
};
const EXCLUSION: Rules = Rules {
    exclusion: true,
    ..NEITHER
};
const ABORT: Rules = Rules {
    abort: true,
    ..NEITHER
};
const BOTH: Rules = Rules {
    exclusion: true,
    abort: true,
};

/// What stood behind C's load over a reservation double with rules of its own.
#[derive(Debug, PartialEq)]
struct Ruled {
    /// The reading of the turn clock at which the hook acted, counted as [`Inside::nth`] is.
    at: Option<u32>,
    /// The readings with a medium command of C's not yet executed.
    waiting: u32,
    taken: Option<Taken>,
    /// The medium commands that the exclusion ended, and those that the abort ended.
    excluded: usize,
    aborted: usize,
    /// The deposing statuses that C's device delivered, in their order.
    deposing: Vec<DeviceStatus>,
    /// The table's registrants, each with whether it holds.
    table: Vec<(Pair, bool)>,
}

/// The status that the abort gives a command of a registration that a preempt removes.
fn preempted() -> DeviceStatus {
    DeviceStatus::Nvme(crate::failover::evidence::PREEMPT_ABORTED << 1)
}

impl Ruled {
    /// Behind A's takeover at the reading `at`, which completed: A's pair stands alone in the table and holds. Each
    /// command that a rule ended completed at C's device with the rule's own status.
    fn taken_at(at: u32, waiting: u32, (excluded, aborted): (usize, usize)) -> Self {
        let designated: Road = (c_host(), Some(a_host()), 7);
        Self {
            at: Some(at),
            waiting,
            taken: Some(Taken::completed((designated, a_host()), &TAKES_FROM_C)),
            excluded,
            aborted,
            deposing: [vec![preempted(); aborted], vec![conflict(); excluded]].concat(),
            table: vec![(own(), true)],
        }
    }
}

/// C's restart behind A's transfer over a double with `rules` switched on and each other switch at its default, with
/// `act` at the `nth` reading at which a medium command of C's waits, and no status given by hand.
fn loads(rules: Rules, nth: u32, act: Act) -> (World, Ends, Ruled) {
    let Named { world, ended, .. } = handed().1;
    let mut table = world.registry.borrow_mut();
    table.exclusion |= rules.exclusion;
    table.abort |= rules.abort;
    drop(table);
    let inside = Inside {
        nth,
        act,
        fences: false,
    };
    let (reading, acted) = acts_inside(&world, inside);
    let begins = Begins {
        reading,
        ..Begins::under(ended)
    };
    let (ends, _) = comes_up(&world, begins);
    let table = world.registry.borrow();
    let registrants = table.entries.iter();
    let ruled = Ruled {
        at: acted.at.get(),
        waiting: acted.waiting.get(),
        taken: acted.taken.take(),
        excluded: table.excluded,
        aborted: table.aborted,
        deposing: acted.deposing(),
        table: registrants
            .map(|entry| (entry.pair, entry.holder))
            .collect(),
    };
    drop(table);
    (world, ends, ruled)
}

/// A takeover of A inside C's load: the reading it fell at, the commands that the exclusion and the abort ended, the
/// deposing statuses that C's device delivered, and C's ends.
type Swept = (Option<u32>, (usize, usize), Vec<DeviceStatus>, Ends);

/// A's takeover at each reading at which a medium command of C's load waits, in turn, over a world each. The last
/// entry is the load with no such reading left for the takeover.
fn sweep(rules: Rules) -> Vec<Swept> {
    let mut swept = Vec::new();
    for nth in 1.. {
        let (_, ends, ruled) = loads(rules, nth, Act::Takes(None));
        let counts = (ruled.excluded, ruled.aborted);
        swept.push((ruled.at, counts, ruled.deposing, ends));
        if ruled.at.is_none() {
            break;
        }
    }
    swept
}

/// A sweep's last entry: no reading is left for the takeover, and C's load serves with nothing inside it.
fn swept_past() -> Swept {
    let successor: Road = (c_host(), None, 6);
    let serves = Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);
    (None, (0, 0), Vec::new(), serves)
}

/// The sweep under the exclusion alone over a load of `length` readings. A takeover ahead of the last one cuts the
/// load at the next command that C submits, and at the last one C submits no further command of the load.
fn swept_by_exclusion(length: u32) -> Vec<Swept> {
    let back: Road = (a_host(), None, 8);
    let cut = |nth| {
        let cut = load_cut(back, &TAKES_FROM_C);
        (Some(nth), (1, 0), vec![conflict()], cut)
    };
    let deposed = load_deposed(&TAKES_FROM_C);
    let last = (Some(length), (0, 0), Vec::new(), deposed);
    (1..length).map(cut).chain([last, swept_past()]).collect()
}

/// Under the double's exclusion rule (NEW-EXCLUSION, `Registry::exclusion`) A's takeover inside the load of the
/// successor that preempted it ends that load, with no status given by hand: the next medium command that C submits
/// behind the takeover's preempt completes with Reservation Conflict, the one deposing status that C's device
/// delivers. That no byte of such a command moves is held by the double's own cases. C ends held at its own tenure
/// with the checkpoint kept, and its next incarnation waits unnamed. With the rule off the load goes on to its end
/// and the tenure ends deposed. The rule reads the table alone: A's pair set as its holder by hand ends the load over
/// a record that still names C, and the rerun behind it preempts A through its lineage arm.
///
/// The rule ends no command submitted ahead of the preempt, so a takeover while the load's last command waits
/// leaves the load to its end. The checkpoint sets the count of the load's readings with a command waiting. The case
/// takes that count from the load with nothing inside it and holds each other load to it: under the rule the first
/// command submitted behind the takeover is the last one that waits.
///
/// The rule models an external assumption for a reservation of type 2 and shows nothing of a device. The takeover
/// fences C first, and on a volume that fence's detach already stops C's commands (FENCE-EXCLUSION); the rule draws
/// the reservation alone.
///
/// The readings are an incarnation's [`Ends`], what stood behind the load as a [`Ruled`], and for a sweep one tuple a
/// takeover: the reading it fell at, the commands the rule ended, the deposing statuses that C's device delivered, and
/// C's ends.
#[test]
fn a_predecessor_s_takeover_inside_a_successor_s_load_ends_that_load_by_the_double_s_exclusion_rule()
 {
    let successor: Road = (c_host(), None, 6);
    let loaded: Road = (c_host(), None, 7);
    let back: Road = (a_host(), None, 8);
    let serves = || Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);

    let (_, ends, ruled) = loads(EXCLUSION, 0, Act::Nothing);
    let length = ruled.waiting;
    // The arm at the third reading needs a later command to exclude, so the load holds a first, a middle and a last
    // reading at the least, and no sweep passes empty.
    assert!(length > 3, "the load outlasts its third reading");
    assert_eq!(ends, serves(), "control: the rule with nothing inside");
    let quiet = Ruled {
        at: None,
        waiting: length,
        taken: None,
        excluded: 0,
        aborted: 0,
        deposing: Vec::new(),
        table: vec![(c_pair(), true)],
    };
    assert_eq!(ruled, quiet, "control: the rule ends nothing of its holder");

    let (_, ends, ruled) = loads(NEITHER, 1, Act::Takes(None));
    let deposed = load_deposed(&TAKES_FROM_C);
    assert_eq!(ends, deposed, "control: the takeover with the rule off");
    let taken = Ruled::taken_at(1, length, (0, 0));
    assert_eq!(ruled, taken, "control: the rule that is off ends nothing");

    for nth in [1, 3] {
        let (world, ends, ruled) = loads(EXCLUSION, nth, Act::Takes(None));
        let cut = load_cut(back, &TAKES_FROM_C);
        assert_eq!(ends, cut, "the load with the takeover at {nth}");
        let taken = Ruled::taken_at(nth, nth + 1, (1, 0));
        assert_eq!(ruled, taken, "the takeover at {nth}");
        let (ends, _) = comes_up(&world, Begins::under(Label::Held));
        let waits = waits_unnamed(back);
        assert_eq!(ends, waits, "C's next incarnation behind {nth}");
    }

    let (world, ends, ruled) = loads(EXCLUSION, 1, Act::TableOfA);
    assert_eq!(ends, load_cut(loaded, &[]), "the load over A's table");
    let table = Ruled {
        at: Some(1),
        waiting: 2,
        taken: None,
        excluded: 1,
        aborted: 0,
        deposing: vec![conflict()],
        table: vec![(own(), true)],
    };
    assert_eq!(ruled, table, "A's table by hand");
    let (ends, _) = comes_up(&world, Begins::under(Label::Held));
    let rerun = Ends::serves(loaded, RecoveryKind::Lineage, Label::Held);
    assert_eq!(ends, rerun, "the rerun behind A's table");

    assert_eq!(
        sweep(EXCLUSION),
        swept_by_exclusion(length),
        "the sweep with the rule on"
    );
    let deposed = |nth| {
        let deposed = load_deposed(&TAKES_FROM_C);
        (Some(nth), (0, 0), Vec::new(), deposed)
    };
    let unruled: Vec<_> = (1..=length).map(deposed).chain([swept_past()]).collect();
    assert_eq!(sweep(NEITHER), unruled, "the sweep with the rule off");
}

/// Under the double's abort rule (END-foreign, `Registry::abort`) A's takeover inside the load of the successor that
/// preempted it ends the command of that load that waits at the device: the takeover's preempt completes it with the
/// status of an abort, the one deposing status that C's device delivers. That no byte of such a command moves is held
/// by the double's own cases. C ends held at its own tenure with the checkpoint kept, and its next incarnation waits
/// unnamed. The abort cuts the load at each reading with a command waiting, the last one among them, where the
/// exclusion alone lets the load go on to its end. Under both rules the abort acts first and leaves the exclusion
/// nothing to end.
///
/// The rule models an external assumption for a reservation of type 2 and shows nothing of a device. It acts at a
/// preempt of another host's key: the first arm's restart preempts A's registration, whose device holds no command, and
/// no arm preempts an issuer's own key.
///
/// The readings are those of the exclusion's case, and the load's length is its control's.
#[test]
fn a_predecessor_s_takeover_inside_a_successor_s_load_ends_the_command_in_flight_by_the_double_s_abort_rule()
 {
    let successor: Road = (c_host(), None, 6);
    let back: Road = (a_host(), None, 8);

    let (_, ends, ruled) = loads(ABORT, 0, Act::Nothing);
    let length = ruled.waiting;
    assert!(length > 2, "a first, a middle and a last reading");
    let serves = Ends::serves(successor, RecoveryKind::Lineage, Label::Rerun);
    assert_eq!(ends, serves, "control: the rule with nothing inside");
    let quiet = Ruled {
        at: None,
        waiting: length,
        taken: None,
        excluded: 0,
        aborted: 0,
        deposing: Vec::new(),
        table: vec![(c_pair(), true)],
    };
    assert_eq!(ruled, quiet, "control: the rule ends nothing");

    let cut = || load_cut(back, &TAKES_FROM_C);
    for (rules, nth) in [(ABORT, 1), (ABORT, length), (BOTH, length)] {
        let (world, ends, ruled) = loads(rules, nth, Act::Takes(None));
        let arm = format!("{rules:?} at reading {nth} of the load");
        assert_eq!(ends, cut(), "the load under {arm}");
        let taken = Ruled::taken_at(nth, nth, (0, 1));
        assert_eq!(ruled, taken, "the takeover under {arm}");
        let (ends, _) = comes_up(&world, Begins::under(Label::Held));
        let waits = waits_unnamed(back);
        assert_eq!(ends, waits, "C's next incarnation under {arm}");
    }

    let (_, ends, ruled) = loads(EXCLUSION, length, Act::Takes(None));
    let deposed = load_deposed(&TAKES_FROM_C);
    assert_eq!(ends, deposed, "control: the exclusion at the last reading");
    let taken = Ruled::taken_at(length, length, (0, 0));
    assert_eq!(ruled, taken, "control: the exclusion ends nothing there");

    for rules in [ABORT, BOTH] {
        let aborted = (1..=length).map(|nth| (Some(nth), (0, 1), vec![preempted()], cut()));
        let aborted: Vec<_> = aborted.chain([swept_past()]).collect();
        assert_eq!(sweep(rules), aborted, "the sweep under {rules:?}");
    }
    assert_eq!(
        sweep(EXCLUSION),
        swept_by_exclusion(length),
        "control: the sweep under the exclusion alone"
    );
}
