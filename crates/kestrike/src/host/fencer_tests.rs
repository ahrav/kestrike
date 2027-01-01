use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use super::fencer::{Connected, Fencer, Release};
use super::serve::loop_tests::{ROUND_US, staged_over_on};
use super::serve::tests::warm_volume_certified;
use super::{Exit, HostGate};
use crate::failover::evidence::{NotSole, Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::fresh::tests::registrant;
use crate::failover::record::LocalRecord;
use crate::failover::records::{Record, VolumeRecord};
use crate::failover::restart::tests::{
    self as restart_tests, own, sample, shard_now, shard_record, store as records,
};
use crate::failover::restart::{Check, Driver, Failed, Lineage, Refused, Restarted};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, ReportTrigger, State};
use crate::failover::takeover;
use crate::failover::takeover::tests::{
    self as takeover_tests, Reservation, c_host, c_pair, d_host, stored_c, takeover_of, with_c,
    with_c_and_b,
};
use crate::storage::device::connect::ConnectError;
use crate::storage::device::sim::{Fault, QuiesceMode, SimControl, SimDisk, Stage};
use crate::storage::gate_fixture::{
    Control, Reserving, Ticking, arena as reserving_arena, encode_report, foreign, limits,
    registry, reserving_as,
};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Key, Outcome, Store, Write};
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, device_with};
use crate::storage::warm_sim::storage;
use crate::storage::{
    Admission, BufferArena, CommandTable, DeviceStatus, Disk, EngineBudget, HolderRefusal,
    QuiesceProgress, Quiesced, RegistrantJudgment, ReservationCommand, ReservationLimits,
    ServingClock, SpdkAttachError, Terminal,
};

/// A serving clock that returns its scripted readings in order and panics past the script, so a step that reads
/// more often than the script allows fails instead of waiting.
struct Script(RefCell<VecDeque<Option<u64>>>);

impl Script {
    fn of(readings: &[Option<u64>]) -> Self {
        Self(RefCell::new(readings.iter().copied().collect()))
    }
}

impl ServingClock for Script {
    fn now_us(&self) -> Option<u64> {
        self.0
            .borrow_mut()
            .pop_front()
            .expect("the step read the clock past its script")
    }
}

/// `Lifting` returns each microsecond twice and releases all withheld `registry` completions when the reading equals
/// `lift_at`.
struct Lifting {
    ticks: Ticking,
    registry: Control,
    lift_at: u64,
}

impl ServingClock for Lifting {
    fn now_us(&self) -> Option<u64> {
        let now = self.ticks.now_us()? / 2;
        if now == self.lift_at {
            self.registry.borrow_mut().budget = None;
        }
        Some(now)
    }
}

/// A serving clock that advances one microsecond at every read and runs one tick of the simulated device under it,
/// so a medium command the fencer polls for executes and completes. Before the tick, each medium command the device
/// holds for the first time takes the next scripted fault, where `None` leaves it unfaulted.
pub(crate) struct Driving {
    now: Cell<u64>,
    control: SimControl,
    faults: RefCell<VecDeque<Option<Fault>>>,
    seen: RefCell<Vec<crate::storage::CommandToken>>,
    stands: Cell<Option<(usize, u64)>>,
    held: Cell<Option<crate::storage::CommandToken>>,
}

impl Driving {
    pub(crate) fn new(
        control: &SimControl,
        faults: impl IntoIterator<Item = Option<Fault>>,
    ) -> Self {
        Self {
            now: Cell::new(0),
            control: control.clone(),
            faults: RefCell::new(faults.into_iter().collect()),
            seen: RefCell::default(),
            stands: Cell::new(None),
            held: Cell::new(None),
        }
    }

    fn standing(self, count: usize, us: u64) -> Self {
        self.stands.set(Some((count, us)));
        self
    }
}

impl ServingClock for Driving {
    fn now_us(&self) -> Option<u64> {
        for token in self.control.ready(Stage::Execute) {
            let mut seen = self.seen.borrow_mut();
            if !seen.contains(&token) {
                seen.push(token);
                if let Some(Some(fault)) = self.faults.borrow_mut().pop_front() {
                    self.control.fault(token, fault);
                }
            }
        }
        let stood = if let Some(token) = self.held.take() {
            self.control.release(token);
            self.stands.take().map(|(_, us)| us)
        } else if let Some((count, us)) = self.stands.get()
            && count == self.seen.borrow().len()
            && let Some(token) = self.seen.borrow().last().copied()
        {
            self.control.hold(token);
            self.held.set(Some(token));
            Some(us)
        } else {
            None
        };
        self.control.tick(64);
        self.now.set(self.now.get() + stood.unwrap_or(0));
        let now = self.now.get();
        assert!(
            now < crate::storage::gate_fixture::TICKS,
            "a step read the clock past its budget"
        );
        self.now.set(now + 1);
        Some(now)
    }
}

/// Limits whose Report and preempt deadlines differ, so a step's clock readings show which deadline bounded it.
fn distinct_limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, 100, 300).unwrap()
}

/// One volume's reservation table holding `entries` under a type-2 reservation.
pub(super) fn shared_table(entries: Vec<Registrant>) -> Control {
    let registry = registry();
    {
        let mut registry = registry.borrow_mut();
        registry.entries = entries;
        registry.rtype = 2;
    }
    registry
}

/// A host double on `registry` issuing as `own` from controller `cntlid`, over fresh simulated media.
pub(crate) fn host(registry: &Control, own: Pair, cntlid: u16) -> (Reserving, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    (reserving_as(disk, registry, own, cntlid), control)
}

pub(super) fn connected<D>(disk: D, pair: Pair) -> impl FnOnce() -> Connected<D> {
    move || Ok((disk, pair))
}

const HELD_SIGNATURE: crate::storage::Unwritten =
    crate::storage::Unwritten::Guard(crate::storage::HeldBack::Signature);
const HELD_UNREAD: crate::storage::Unwritten =
    crate::storage::Unwritten::Guard(crate::storage::HeldBack::Unread);
pub(crate) const SLOT_READS: usize = 2;
pub(crate) const ZFS_LIST_READS: usize = 1;
pub(crate) const BTRFS_READS: usize = 1;
pub(crate) const UBERBLOCK_READS: usize = 32;
pub(crate) const LOOK_READS: usize = SLOT_READS + ZFS_LIST_READS + BTRFS_READS + UBERBLOCK_READS;

/// Fault scripts reserve the first [`LOOK_READS`] entries for the look, so `faults` apply to the commands behind
/// it.
pub(crate) fn behind_the_look(
    faults: impl IntoIterator<Item = Option<Fault>>,
) -> Vec<Option<Fault>> {
    let look = std::iter::repeat_n(None, LOOK_READS);
    look.chain(faults).collect()
}

pub(crate) fn fencer_of<'a, D: Disk>(
    disk: D,
    pair: Pair,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a dyn ServingClock,
) -> Fencer<'a, TestPlatform, D, impl FnOnce() -> Connected<D>> {
    let limits = disk.reservation_limits().unwrap_or_else(limits);
    Fencer::new(
        &HostGate::qualified(),
        connected(disk, pair),
        limits,
        arena,
        clock,
    )
}

pub(crate) fn commands(registry: &Control) -> Vec<&'static str> {
    registry
        .borrow()
        .log
        .iter()
        .map(|command| match command {
            ReservationCommand::Register { .. } => "register",
            ReservationCommand::Report { .. } => "report",
            ReservationCommand::Acquire { .. } => "acquire",
            ReservationCommand::PreemptAndAbort(_) => "preempt",
            ReservationCommand::PreemptLineage(_) => "lineage",
            ReservationCommand::PreemptEnded(_) => "ended",
        })
        .collect()
}

fn conflict() -> DeviceStatus {
    DeviceStatus::Nvme(RESERVATION_CONFLICT << 1)
}

/// The step-1 target of `shard_record(4)` after the restart's bump.
fn bumped() -> Target {
    Target {
        attempts: 5,
        ..Target::of(&shard_record(4))
    }
}

/// The table's pending and abandoned counts and its admission.
type Custody = (u32, u32, Admission);

fn custody(table: &CommandTable<'_, Reserving>) -> Custody {
    let report = table.report();
    (report.pending, report.abandoned, report.admission)
}

/// When the fencer returns a table with an outstanding command, the incarnation establishes `DeviceStopped` with
/// one quiesce of the simulated reset before reclaiming the driver.
pub(super) fn stop(mut table: CommandTable<'_, Reserving>, control: &SimControl) -> Reserving {
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(8);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    let Ok(disk) = table.release_idle() else {
        panic!("a stopped table holds no pending or abandoned record");
    };
    disk
}

/// A restart's outcome, comparable across devices: the refusal, or the session target of a restart that reached FB,
/// after checking that the stored shard record carries that target's attempts.
fn restart_outcome(result: Result<Restarted, Refused>, store: &Shared) -> Result<Target, Refused> {
    result.map(|restarted| {
        assert_eq!(
            shard_now(store).attempts,
            restarted.session().target().attempts
        );
        restarted.session().target()
    })
}

/// The restart through the fencer over a volume whose own pair holds beside C's recorded registration takes Report,
/// self Preempt-and-Abort and Report from the shared table, reaches FB at `E + 1`, leaves the own pair holding with C
/// still registered, and gives the driver back.
#[test]
fn a_restart_through_the_fencer_reaches_fb_and_releases_the_driver() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![
        registrant(own(), 1, true),
        registrant(c_pair(), 2, false),
    ]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let restarted = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap();
    assert_eq!(commands(&registry), ["report", "preempt", "report"]);
    assert_eq!(restarted.session().target().attempts, 5);
    assert_eq!(shard_now(&store).attempts, 5);
    assert_eq!(
        registry.borrow().entries,
        [registrant(own(), 1, true), registrant(c_pair(), 2, false)]
    );
    assert_eq!(registry.borrow().rtype, 2);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// The rows both restart devices express, and the alias row: the scripted card and the fencer over the shared table
/// give equal results and equal registrant tables on each, and each fencer gives its driver back. On the alias row,
/// two records under the own host ID, the driver's identity check refuses the Report and the restart still reads its
/// bytes, so it refuses `NotHolding(DuplicateOwnRecord)` with the flip to the step-1 target. On the unrecorded-holder
/// row, a pair the volume record ties to no attach holds beside the registered own pair, and the restart refuses
/// `NotHolding(ForeignHolder)` with the same flip.
#[test]
fn the_restart_rows_agree_between_the_card_and_the_fencer() {
    let alias = Pair {
        key: foreign().key,
        ..own()
    };
    let rows: [(&str, Vec<Registrant>); 6] = [
        (
            "own holds",
            vec![registrant(own(), 1, true), registrant(c_pair(), 2, false)],
        ),
        (
            "unrecorded registrant",
            vec![registrant(own(), 1, true), registrant(foreign(), 2, false)],
        ),
        (
            "recorded holder",
            vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)],
        ),
        (
            "unrecorded holder",
            vec![registrant(own(), 1, false), registrant(foreign(), 2, true)],
        ),
        (
            "nobody holds",
            vec![registrant(own(), 1, false), registrant(c_pair(), 2, false)],
        ),
        (
            "alias",
            vec![registrant(own(), 1, true), registrant(alias, 3, false)],
        ),
    ];
    for (row, entries) in rows {
        let scripted = records(shard_record(4), with_c());
        let mut card = restart_tests::Card::new();
        card.entries = entries.clone();
        let by_card = restart_outcome(
            restart_tests::restart().run(&mut client(&scripted), &sample(), &mut card),
            &scripted,
        );

        let fenced = records(shard_record(4), with_c());
        let registry = shared_table(entries);
        let (disk, _control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let by_fencer = restart_outcome(
            restart_tests::restart().run(&mut client(&fenced), &sample(), &mut fencer),
            &fenced,
        );
        assert_eq!(by_card, by_fencer, "{row}");
        assert_eq!(shard_now(&scripted), shard_now(&fenced), "{row}");
        assert_eq!(registry.borrow().entries, card.entries, "{row}");
        assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
        let cause = match row {
            "alias" => Some(NotSole::DuplicateOwnRecord),
            "unrecorded holder" => Some(NotSole::ForeignHolder),
            _ => None,
        };
        if let Some(cause) = cause {
            let refused = by_fencer.unwrap_err();
            assert_eq!(
                (&refused.check, refused.flip),
                (
                    &Check::NotHolding(cause),
                    Some(Target::of(&shard_record(4)))
                ),
                "{row}: {refused:?}"
            );
            assert_eq!(commands(&registry), ["report"], "{row}");
        }
    }
}

/// The takeover by C, the record's standby, through the takeover's scripted card and through the fencer over the
/// shared table: equal results and equal final tables where A holds, with C registered or not, with B, recorded,
/// registered beside, and where C itself holds; each fencer gives its driver back. The lineage preempt ends A's
/// registration alone, so B stays registered. On the alias row the driver withholds the Report, so the fencer's
/// takeover refuses at Report #1 where the card's refuses at its holder check; neither flips, both name C's tenure
/// as the recovery and leave the record at it.
#[test]
fn the_takeover_rows_agree_between_the_card_and_the_fencer() {
    let alias = Pair {
        key: foreign().key,
        ..c_pair()
    };
    let a = restart_tests::own();
    let b = takeover_tests::b_pair();
    type Row = (&'static str, Vec<Registrant>, fn() -> VolumeRecord);
    let rows: [Row; 5] = [
        (
            "A holds, C registered",
            vec![registrant(a, 1, true), registrant(c_pair(), 2, false)],
            with_c,
        ),
        (
            "A holds, C unregistered",
            vec![registrant(a, 1, true)],
            with_c,
        ),
        (
            "A holds, B registered",
            vec![registrant(a, 1, true), registrant(b, 5, false)],
            with_c_and_b,
        ),
        (
            "C holds",
            vec![registrant(a, 1, false), registrant(c_pair(), 2, true)],
            with_c,
        ),
        (
            "alias",
            vec![
                registrant(a, 1, true),
                registrant(c_pair(), 2, false),
                registrant(alias, 3, false),
            ],
            with_c,
        ),
    ];
    for (row, entries, record) in rows {
        let scripted = records(takeover_tests::shard_record(), record());
        takeover_tests::fence_owner(&scripted);
        let reservation = Rc::new(RefCell::new(Reservation {
            entries: entries.clone(),
            rtype: 2,
            ..Reservation::default()
        }));
        let mut card = takeover_tests::card_after_cas(&scripted, c_pair(), c_host(), &reservation);
        let by_card = takeover_of(&scripted, c_host())
            .run(&mut client(&scripted), &stored_c(), &mut card)
            .map(|restarted| restarted.session().target());

        let fenced = records(takeover_tests::shard_record(), record());
        takeover_tests::fence_owner(&fenced);
        let registry = shared_table(entries);
        let (disk, _control) = host(&registry, c_pair(), 9);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let observed = fenced.clone();
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            move || {
                assert_eq!(
                    shard_now(&observed).owner,
                    c_host(),
                    "the connect follows the committed takeover"
                );
                Ok((disk, c_pair()))
            },
            limits(),
            &arena,
            &clock,
        );
        let by_fencer = takeover_of(&fenced, c_host())
            .run(&mut client(&fenced), &stored_c(), &mut fencer)
            .map(|restarted| restarted.session().target());
        assert_eq!(shard_now(&scripted), shard_now(&fenced), "{row}");
        assert_eq!(
            registry.borrow().entries,
            reservation.borrow().entries,
            "{row}"
        );
        assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
        if row == "alias" {
            let (card, fencer) = (by_card.unwrap_err(), by_fencer.unwrap_err());
            assert_eq!(fencer.check, takeover::Check::FirstReport(Failed(None)));
            assert_eq!(
                card.check,
                takeover::Check::Holder(HolderRefusal::Registrants(NotSole::DuplicateOwnRecord))
            );
            let committed = takeover_tests::taken(&takeover_tests::shard_record(), c_host());
            assert_eq!(card.recovery, Some(Target::of(&committed)));
            assert_eq!(fencer.recovery, Some(Target::of(&committed)));
            assert_eq!(shard_now(&fenced), committed);
            assert_eq!(commands(&registry), ["report"]);
            continue;
        }
        assert_eq!(by_card, by_fencer, "{row}");
        if row == "A holds, B registered" {
            assert_eq!(
                registry.borrow().entries,
                [registrant(b, 5, false), registrant(c_pair(), 9, true)]
            );
        }
    }
}

/// The reservation table of `takeover_tests::a_holds_beside_ended_registrants` at `N_reg` rows, shared by the host
/// doubles, with its volume record in a store beside the takeover fixture's shard record.
fn a_full_table() -> (Shared, Control, usize) {
    let n_reg = limits().registrants() as usize;
    let (volume, reservation) =
        takeover_tests::a_holds_beside_ended_registrants(u8::try_from(n_reg).unwrap() - 1);
    let registry = shared_table(reservation.borrow().entries.clone());
    assert_eq!(registry.borrow().entries.len(), n_reg);
    (
        records(takeover_tests::shard_record(), volume),
        registry,
        n_reg,
    )
}

/// The same-host restart of `host`, whose stored local record is `local`, through a fencer of its own over
/// `registry`: the restart, and the reservation commands it issued.
fn restarts(
    store: &Shared,
    registry: &Control,
    host_id: crate::failover::records::Host,
    local: &LocalRecord,
) -> (Result<Restarted, Refused>, Vec<&'static str>) {
    let before = commands(registry).len();
    let (disk, _control) = host(registry, local.pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, local.pair(), &arena, &clock);
    let restarted = restart_tests::restart_of(
        crate::storage::store_tests::shard(),
        takeover_tests::holder_of(host_id),
    )
    .run(
        &mut client(store),
        &restart_tests::Stored(Ok(local.clone())),
        &mut fencer,
    );
    assert!(matches!(fencer.release(), Release::Driver(_)));
    (restarted, commands(registry)[before..].to_vec())
}

/// C's takeover through a fencer over `registry`, whose device fails the takeover's preempt after its Report #1 and
/// its Register: the refusal, with the table left at one registrant more.
fn c_registers_and_fails_its_preempt(store: &Shared, registry: &Control) -> takeover::Refused {
    let rows = registry.borrow().entries.len();
    registry.borrow_mut().fail_after = Some((2, conflict()));
    let (disk, _control) = host(registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let path = takeover_of(store, c_host());
    let refused = path
        .run(&mut client(store), &stored_c(), &mut fencer)
        .unwrap_err();
    let committed = takeover_tests::taken(&takeover_tests::shard_record(), c_host());
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (
            takeover::Check::Preempt(Failed(Some(conflict()))),
            Some(Target::of(&committed))
        )
    );
    assert_eq!(commands(registry), ["report", "register", "lineage"]);
    assert_eq!(
        registry.borrow().entries.len(),
        rows + 1,
        "the Register stands beside A's holding"
    );
    assert!(matches!(path.next(&refused), takeover::Next::Restart(_)));
    assert!(matches!(fencer.release(), Release::Driver(_)));
    refused
}

/// A transfers the shard to C, and C's standby registration raises the full table's count to `N_reg + 1`. C's
/// same-host restart through the fencer takes the lineage arm, and the device fails its preempt of A's key, so A
/// still holds and the shard record names C owner with no standby.
fn c_handed_over_fails_its_preempt(store: &Shared, registry: &Control) {
    use crate::storage::Session;
    use crate::storage::store::Outgoing;
    let mut owner = client(store);
    let read = owner.read::<crate::failover::records::ShardRecord>(Key::Shard(
        crate::storage::store_tests::shard(),
    ));
    let session = Session::activate(owner.bump(&read.unwrap()).unwrap()).unwrap();
    let read = owner.read(Key::Shard(crate::storage::store_tests::shard()));
    let gate = crate::failover::reconcile::StandbyGate::qualified();
    let outgoing = Outgoing::of(&session);
    owner
        .transfer(&gate, &read.unwrap(), &outgoing, c_host())
        .unwrap();
    registry
        .borrow_mut()
        .entries
        .push(registrant(c_pair(), 9, false));
    registry.borrow_mut().fail_after = Some((1, conflict()));
    let (restarted, issued) = restarts(store, registry, c_host(), &takeover_tests::c_record());
    registry.borrow_mut().fail_after = None;
    let held = restarted.expect_err("C's restart holds at its failed preempt");
    assert_eq!(
        held.check,
        Check::Lineage(Lineage::Preempt(Failed(Some(conflict()))))
    );
    assert_eq!(issued, ["report", "lineage"]);
    let record = shard_now(store);
    assert_eq!((record.owner, record.standby), (c_host(), None));
}

/// A takeover's Register into a full table through the fencer. A holds beside `N_reg - 1` registrations under ended
/// attaches' keys. C's takeover commits its CAS, reads Report #1 at `N_reg`, registers, and the device fails its
/// preempt, so the table stands at `N_reg + 1` and the takeover names C's restart. The driver's identity check
/// refuses that restart's Report #1 for its count, the restart reads the refused bytes, takes the lineage arm with
/// no second Register, preempts A after its own bump and reaches its fencing boundary with C the one holder at
/// `N_reg` registrants.
#[test]
fn a_takeover_into_a_full_table_that_fails_its_preempt_completes_on_its_restart_through_the_fencer()
{
    let (store, registry, n_reg) = a_full_table();
    takeover_tests::fence_owner(&store);
    c_registers_and_fails_its_preempt(&store, &registry);
    let committed = takeover_tests::taken(&takeover_tests::shard_record(), c_host());

    let (restarted, issued) = restarts(&store, &registry, c_host(), &takeover_tests::c_record());
    let restarted = restarted.unwrap_or_else(|refused| panic!("C's restart refused: {refused:?}"));
    assert!(restarted.lineage(), "the restart took the lineage arm");
    assert_eq!(
        issued,
        ["report", "lineage", "report"],
        "no second Register"
    );
    let entries = registry.borrow().entries.clone();
    assert_eq!(entries.len(), n_reg, "A's registration is gone");
    assert!(
        entries
            .iter()
            .all(|entry| entry.holder == (entry.pair == c_pair())),
        "C alone holds"
    );
    assert_eq!(
        Target::of(&shard_now(&store)),
        Target {
            attempts: committed.attempts + 1,
            ..Target::of(&committed)
        },
        "the restart bumped C's tenure once"
    );
}

/// A takeover whose Report #1 counts `N_reg + 1` with its own registration, holding nothing, beside the full table.
/// The takeover's Report #1 keeps the `N_reg` rule: through the scripted card its parse refuses `Unparsed(Excess)`,
/// and through the fencer the driver's identity check withholds the Report and it refuses
/// `FirstReport(Failed(None))`. Either way Report #1 is its last reservation command, the table is unchanged and the
/// refusal names C's committed tenure, whose same-host restart through the fencer reads the refused bytes and
/// completes through its lineage arm.
#[test]
fn a_takeover_over_its_own_register_beside_a_full_table_refuses_at_report_1_and_its_restart_completes()
 {
    let (scripted, table, n_reg) = a_full_table();
    takeover_tests::fence_owner(&scripted);
    let mut rows = table.borrow().entries.clone();
    rows.push(registrant(c_pair(), 2, false));
    let committed = takeover_tests::taken(&takeover_tests::shard_record(), c_host());

    let reservation = Rc::new(RefCell::new(Reservation {
        entries: rows.clone(),
        rtype: 2,
        ..Reservation::default()
    }));
    let mut card = takeover_tests::card_after_cas(&scripted, c_pair(), c_host(), &reservation);
    let by_card = takeover_of(&scripted, c_host())
        .run(&mut client(&scripted), &stored_c(), &mut card)
        .map(|restarted| restarted.session().target())
        .expect_err("the takeover's parse keeps the bound");
    assert_eq!(
        (by_card.check, by_card.recovery),
        (
            takeover::Check::Unparsed(NotSole::Excess),
            Some(Target::of(&committed))
        )
    );
    assert_eq!(card.log, ["start", "ready", "host", "report"]);
    assert_eq!(reservation.borrow().entries, rows);

    let (fenced, _, _) = a_full_table();
    takeover_tests::fence_owner(&fenced);
    let registry = shared_table(rows.clone());
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let path = takeover_of(&fenced, c_host());
    let by_fencer = path
        .run(&mut client(&fenced), &stored_c(), &mut fencer)
        .map(|restarted| restarted.session().target())
        .expect_err("the driver withholds a Report above the bound");
    assert_eq!(
        (by_fencer.check.clone(), by_fencer.recovery),
        (
            takeover::Check::FirstReport(Failed(None)),
            Some(Target::of(&committed))
        )
    );
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(registry.borrow().entries, rows);
    assert_eq!(shard_now(&fenced), committed);
    assert!(matches!(path.next(&by_fencer), takeover::Next::Restart(_)));
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let (restarted, issued) = restarts(&fenced, &registry, c_host(), &takeover_tests::c_record());
    let restarted = restarted.unwrap_or_else(|refused| panic!("C's restart refused: {refused:?}"));
    assert!(restarted.lineage(), "the restart took the lineage arm");
    assert_eq!(issued, ["report", "lineage", "report"], "no Register");
    let entries = registry.borrow().entries.clone();
    assert_eq!(entries.len(), n_reg, "A's registration is gone");
    assert!(
        entries
            .iter()
            .all(|entry| entry.holder == (entry.pair == c_pair())),
        "C alone holds"
    );
}

/// FULL-ABOVE-HOLDS at a table a stopped successor left at `N_reg + 1`, through the fencer: C registered into
/// a full table and its preempt failed, C's host is lost, and the reconciler designates the fresh host D over C's
/// tenure. D's CAS commits, the driver's identity check withholds D's Report #1 for its count, and D's takeover
/// refuses `FirstReport(Failed(None))` with Report #1 its one reservation command and names D's restart. That
/// restart reads the refused bytes, which hold no row of D's pair and whose every row the volume record admits,
/// and refuses `Lineage(Full)` before its bump with no flip request and D's tenure as the recovery hint, on each
/// of two runs, with the table and the shard record as they stood. With C's stale registration and one ended
/// registration gone from the table, D's rerun registers, preempts A after its own bump and ends as the one
/// holder.
#[test]
fn a_fresh_host_over_a_table_above_the_bound_refuses_at_report_1_and_its_restart_holds_with_no_flip()
 {
    let (store, registry, _) = a_full_table();
    takeover_tests::fence_owner(&store);
    c_registers_and_fails_its_preempt(&store, &registry);
    let left = registry.borrow().entries.clone();

    takeover_tests::fence_page_zero(&store);
    let d_record = takeover_tests::designate_fresh_host(&store);
    takeover_tests::fence_owner(&store);
    let d_target = Target::of(&takeover_tests::taken(&shard_now(&store), d_host()));
    let before = commands(&registry).len();
    let (disk, _control) = host(&registry, d_record.pair(), 11);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, d_record.pair(), &arena, &clock);
    let path = takeover_of(&store, d_host());
    let refused = path
        .run(
            &mut client(&store),
            &restart_tests::Stored(Ok(d_record.clone())),
            &mut fencer,
        )
        .unwrap_err();
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (takeover::Check::FirstReport(Failed(None)), Some(d_target)),
        "D's CAS committed and the driver withheld its Report #1"
    );
    assert_eq!(commands(&registry)[before..], ["report"]);
    assert!(matches!(path.next(&refused), takeover::Next::Restart(_)));
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let committed = shard_now(&store);
    for run in 0..2 {
        let (restarted, issued) = restarts(&store, &registry, d_host(), &d_record);
        let held = restarted.unwrap_err();
        assert_eq!(
            (held.check, held.flip, held.recovery),
            (Check::Lineage(Lineage::Full), None, Some(d_target)),
            "run {run}: D holds with no flip request"
        );
        assert_eq!(
            issued,
            ["report"],
            "run {run}: Report #1 is the last command"
        );
        assert_eq!(registry.borrow().entries, left, "run {run}: A still holds");
        assert_eq!(shard_now(&store), committed, "run {run}: no bump");
    }

    let ended = left
        .iter()
        .find(|entry| !entry.holder && entry.pair != c_pair())
        .unwrap()
        .pair;
    registry
        .borrow_mut()
        .entries
        .retain(|entry| entry.pair != c_pair() && entry.pair != ended);
    let (restarted, issued) = restarts(&store, &registry, d_host(), &d_record);
    let restarted = restarted.unwrap_or_else(|refused| panic!("D's rerun refused: {refused:?}"));
    assert!(restarted.lineage(), "the rerun took the lineage arm");
    assert_eq!(issued, ["report", "register", "lineage", "report"]);
    assert!(
        registry
            .borrow()
            .entries
            .iter()
            .all(|entry| entry.holder == (entry.pair == d_record.pair())),
        "D alone holds"
    );
    assert_eq!(
        Target::of(&shard_now(&store)),
        Target {
            attempts: d_target.attempts + 1,
            ..d_target
        },
        "the rerun bumped D's tenure once"
    );
}

/// FULL-ABOVE-HOLDS for the predecessor whose own pair still holds, through the fencer: C registered into a full table
/// and its preempt failed, C's host is lost, and A, live with its attach and enrollment, is designated over C's
/// tenure. A's CAS commits, the driver's identity check withholds A's Report #1 for its count, and A's takeover
/// refuses `FirstReport(Failed(None))` with Report #1 its one reservation command and names A's restart. That
/// restart reads the refused bytes, A's own pair holding beside C's recorded registration and the ended attaches'
/// registrations, and refuses `Unobserved` before its bump with no flip request and A's tenure as the recovery hint,
/// on each of two runs, with the table and the shard record as they stood. With C's stale registration gone from
/// the table, A's rerun takes the self preempt after its own bump and ends as the one holder at `N_reg`. C's tenure
/// starts with A's transfer.
#[test]
fn the_predecessor_over_a_table_above_the_bound_holds_unobserved_and_serves_once_a_registration_leaves()
 {
    let (store, registry, n_reg) = a_full_table();
    c_handed_over_fails_its_preempt(&store, &registry);
    let left = registry.borrow().entries.clone();
    assert_eq!(left.len(), n_reg + 1);
    assert!(
        left.iter()
            .all(|entry| entry.holder == (entry.pair == own())),
        "A still holds"
    );

    let a_host = restart_tests::host();
    let a_record = crate::failover::assignment_tests::record();
    takeover_tests::designate(&store, Some(a_host));
    takeover_tests::fence_owner(&store);
    let a_target = Target::of(&takeover_tests::taken(&shard_now(&store), a_host));
    let before = commands(&registry).len();
    let (disk, _control) = host(&registry, own(), 11);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let path = takeover_of(&store, a_host);
    let refused = path
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (takeover::Check::FirstReport(Failed(None)), Some(a_target)),
        "A's CAS committed and the driver withheld its Report #1"
    );
    assert_eq!(commands(&registry)[before..], ["report"]);
    assert!(matches!(path.next(&refused), takeover::Next::Restart(_)));
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let committed = shard_now(&store);
    for run in 0..2 {
        let (restarted, issued) = restarts(&store, &registry, a_host, &a_record);
        let held = restarted.unwrap_err();
        assert_eq!(
            (held.check, held.flip, held.recovery),
            (Check::Unobserved, None, Some(a_target)),
            "run {run}: A holds with no flip request"
        );
        assert_eq!(
            issued,
            ["report"],
            "run {run}: Report #1 is the last command"
        );
        assert_eq!(registry.borrow().entries, left, "run {run}: A still holds");
        assert_eq!(shard_now(&store), committed, "run {run}: no bump");
    }

    registry
        .borrow_mut()
        .entries
        .retain(|entry| entry.pair != c_pair());
    let (restarted, issued) = restarts(&store, &registry, a_host, &a_record);
    let restarted = restarted.unwrap_or_else(|refused| panic!("A's rerun refused: {refused:?}"));
    assert!(!restarted.lineage(), "the rerun took the self preempt");
    assert_eq!(issued, ["report", "preempt", "report"]);
    let entries = registry.borrow().entries.clone();
    assert_eq!(entries.len(), n_reg);
    assert!(
        entries
            .iter()
            .all(|entry| entry.holder == (entry.pair == own())),
        "A alone holds"
    );
    assert_eq!(
        Target::of(&shard_now(&store)),
        Target {
            attempts: a_target.attempts + 1,
            ..a_target
        },
        "the rerun bumped A's tenure once"
    );
}

/// The serving owner's side of a table one above the bound, through the serving loop and the fencer. A serves as the
/// one holder beside the registrations of `N_reg - 1` ended attaches, a full table, and the late Register of one more
/// ended attach lands: the Report counts `N_reg + 1` and the volume record admits every row. The driver's identity
/// check withholds the serving authority's next Report for its count, the authority withdraws on `Excess` with the
/// flip to its own `(g, owner, E)`, and the tenure parks `Exit::Retire` at that target. The same host's restart reads
/// the refused bytes, its own pair holding beside rows its checks admit, and refuses `Unobserved` before its bump
/// with no flip request and its own tenure as the recovery hint, on each of two runs, with the table and the shard
/// record as they stood. The request ends with the incarnation that raised it.
#[test]
fn a_serving_owner_over_a_table_above_the_bound_retires_on_excess_and_its_restart_holds_unobserved()
{
    let n_reg = limits().registrants() as usize;
    let (full, reservation) =
        takeover_tests::a_holds_beside_ended_registrants(u8::try_from(n_reg).unwrap());
    let mut rows = reservation.borrow().entries.clone();
    let late = rows.pop().expect("the last ended attach's registration");
    assert_eq!(rows.len(), n_reg, "A serves over a full table");

    let (store, media) = warm_volume_certified(1);
    let key = Key::Volume(restart_tests::volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    assert_eq!(
        full.events[..record.events.len()],
        record.events[..],
        "the ended attaches follow the stored history"
    );
    (record.events, record.next) = (full.events.clone(), full.next);
    let ended = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let written = store.clone().write(&key, &ended);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");

    let registry = shared_table(rows);
    let volume = (store.clone(), media);
    let (target, landed_serving, judged) = staged_over_on(
        volume,
        registry.clone(),
        || storage(1),
        |mut stage| {
            let target = Target::of(&shard_now(&stage.store));
            let table = stage.registry.clone();
            let mut start = None;
            let (mut landed_serving, mut judged) = (None, None);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    let start = *start.get_or_insert(now);
                    if landed_serving.is_none() && now >= start + 20 * ROUND_US {
                        landed_serving = Some(owner.authority_state() == State::Serving);
                        table.borrow_mut().entries.push(late);
                    }
                    judged = Some(owner.authority_report());
                    None
                },
            );
            assert_eq!(served.exit, Exit::Retire(target), "the request parks");
            assert!(served.teardown.is_ok());
            (target, landed_serving, judged)
        },
    );
    assert_eq!(
        landed_serving,
        Some(true),
        "A served over the full table until the late Register"
    );
    let judged = judged.expect("the tenure's last turn");
    let excess = ReportTrigger::new(NotSole::Excess).unwrap();
    assert_eq!(
        (judged.withdrawal, judged.flip, judged.registrants),
        (
            Some(Cause::Report(excess)),
            Some(target),
            Some(RegistrantJudgment::Refused(NotSole::Excess))
        ),
        "the withdrawal requests the flip on the count"
    );
    let left = registry.borrow().entries.clone();
    assert_eq!(left.len(), n_reg + 1);
    assert!(
        left.iter()
            .all(|entry| entry.holder == (entry.pair == own())),
        "A still holds"
    );

    let committed = shard_now(&store);
    assert_eq!(Target::of(&committed), target, "the request stands");
    let a_record = crate::failover::assignment_tests::record();
    for run in 0..2 {
        let (restarted, issued) = restarts(&store, &registry, restart_tests::host(), &a_record);
        let held = restarted.unwrap_err();
        assert_eq!(
            (held.check, held.flip, held.recovery),
            (Check::Unobserved, None, Some(target)),
            "run {run}: A holds with no flip request"
        );
        assert_eq!(
            issued,
            ["report"],
            "run {run}: Report #1 is the last command"
        );
        assert_eq!(registry.borrow().entries, left, "run {run}: A still holds");
        assert_eq!(shard_now(&store), committed, "run {run}: no bump");
    }
}

/// Two host doubles on one volume's table: C's takeover registers and preempts A's key, after which C holds, A's
/// registration is gone, C's fencer gives its driver back, and A's Report and C's show the same table.
#[test]
fn two_hosts_share_one_reservation_table() {
    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let a = restart_tests::own();
    let registry = shared_table(vec![registrant(a, 1, true)]);
    let (c_disk, _c_control) = host(&registry, c_pair(), 9);
    let (a_disk, _a_control) = host(&registry, a, 1);
    let (c_arena, a_arena) = (reserving_arena(), reserving_arena());
    let clock = Ticking::default();
    let mut c = fencer_of(c_disk, c_pair(), &c_arena, &clock);
    takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut c)
        .unwrap();
    assert_eq!(
        commands(&registry),
        ["report", "register", "lineage", "report"]
    );
    assert_eq!(registry.borrow().entries, [registrant(c_pair(), 9, true)]);

    let seen_by_c = takeover::Device::report(&mut c).unwrap();
    assert!(matches!(c.release(), Release::Driver(_)));
    let mut a_fencer = fencer_of(a_disk, a, &a_arena, &clock);
    crate::failover::restart::Device::start(&mut a_fencer).unwrap();
    crate::failover::restart::Device::ready(&mut a_fencer).unwrap();
    let seen_by_a = crate::failover::restart::Device::report(&mut a_fencer).unwrap();
    assert_eq!(seen_by_a, seen_by_c);
}

/// A Report is a function of the table alone: C's Reports on buffers that earlier held a two-row Report equal A's
/// Report on a fresh table once a preempt leaves one row.
#[test]
fn a_report_after_a_preempt_shows_only_the_remaining_rows() {
    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let a = restart_tests::own();
    let registry = shared_table(vec![registrant(a, 1, true), registrant(c_pair(), 9, false)]);
    let (c_disk, _c_control) = host(&registry, c_pair(), 9);
    let (a_disk, _a_control) = host(&registry, a, 1);
    let (c_arena, a_arena) = (reserving_arena(), reserving_arena());
    let clock = Ticking::default();
    let mut c = fencer_of(c_disk, c_pair(), &c_arena, &clock);
    takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut c)
        .unwrap();
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    let seen_by_c = [
        takeover::Device::report(&mut c).unwrap(),
        takeover::Device::report(&mut c).unwrap(),
    ];
    let mut a_fencer = fencer_of(a_disk, a, &a_arena, &clock);
    crate::failover::restart::Device::start(&mut a_fencer).unwrap();
    crate::failover::restart::Device::ready(&mut a_fencer).unwrap();
    let seen_by_a = crate::failover::restart::Device::report(&mut a_fencer).unwrap();
    assert_eq!(seen_by_c, [seen_by_a.clone(), seen_by_a]);
}

/// Two host doubles keep their own pending commands: a Report A submitted stays with A while C's table polls and
/// its device stops, and C's Register runs only at C's poll, after A's Report took its bytes.
#[test]
fn each_host_double_completes_only_its_own_commands() {
    let a = restart_tests::own();
    let registry = shared_table(vec![registrant(a, 1, true)]);
    let (a_disk, _a_control) = host(&registry, a, 1);
    let (c_disk, c_control) = host(&registry, c_pair(), 9);
    let (a_arena, c_arena) = (reserving_arena(), reserving_arena());
    let budget = || EngineBudget::new(1 << 20);
    let mut a_table = CommandTable::new(a_disk, &a_arena, 3, &mut budget())
        .map_err(|(error, _)| error)
        .unwrap();
    let mut c_table = CommandTable::new(c_disk, &c_arena, 3, &mut budget())
        .map_err(|(error, _)| error)
        .unwrap();
    let mut out = Vec::with_capacity(8);

    let report = a_table
        .submit_reservation(ReservationCommand::Report { not_before: 0 }, 0)
        .unwrap();
    let polled = c_table.poll(&mut out);
    assert_eq!((polled.delivered, polled.stale), (0, 0));
    let register = c_table
        .submit_reservation(ReservationCommand::Register { new: c_pair().key }, 0)
        .unwrap();
    let polled = a_table.poll(&mut out);
    assert_eq!((polled.delivered, polled.stale), (1, 0));
    assert!(matches!(out.as_slice(), [Terminal::Reservation { token, .. }] if *token == report));
    out.clear();
    assert_eq!(registry.borrow().entries, [registrant(a, 1, true)]);
    let polled = c_table.poll(&mut out);
    assert_eq!((polled.delivered, polled.stale), (1, 0));
    assert!(matches!(out.as_slice(), [Terminal::Reservation { token, .. }] if *token == register));
    out.clear();
    assert_eq!(
        registry.borrow().entries,
        [registrant(a, 1, true), registrant(c_pair(), 9, false)]
    );

    registry.borrow_mut().budget = Some(0);
    let second = a_table
        .submit_reservation(ReservationCommand::Report { not_before: 1 }, 1)
        .unwrap();
    c_table
        .submit_reservation(ReservationCommand::Report { not_before: 1 }, 1)
        .unwrap();
    stop(c_table, &c_control);
    registry.borrow_mut().budget = None;
    let polled = a_table.poll(&mut out);
    assert_eq!((polled.delivered, polled.stale), (1, 0));
    assert!(matches!(out.as_slice(), [Terminal::Reservation { token, .. }] if *token == second));
}

/// DEVICE-FAILURE-HOLD: a Report that never completes refuses `FirstReport(Failed(None))` with no flip at its
/// `report_timeout`, the fencer keeps the timed-out Report's table detached and closed, a later Report refuses before
/// its clock reading and its submit, and the incarnation ends through a proven stop.
#[test]
fn a_report_that_never_completes_holds_and_keeps_its_table() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(0);
    let (disk, control) = host(&registry, own(), 1);
    let disk = disk.with_limits(distinct_limits());
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::FirstReport(Failed(None)),
            flip: None,
            recovery: Some(Target::of(&shard_record(4))),
        }
    );
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(
        clock.0.get(),
        103,
        "the Report waits its report_timeout of 100"
    );
    assert_eq!(
        crate::failover::restart::Device::ready(&mut fencer),
        Err(Failed(None))
    );
    assert_eq!(
        crate::failover::restart::Device::report(&mut fencer),
        Err(Failed(None))
    );
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(
        clock.0.get(),
        103,
        "a step over the detached Report refuses before it reads the clock"
    );
    let Release::Outstanding(table) = fencer.release() else {
        panic!("a timed-out Report keeps its slot until a proven stop");
    };
    assert_eq!(custody(&table), (0, 1, Admission::Closed));
    stop(table, &control);
    assert_eq!(shard_now(&store).attempts, 4);
}

/// A self Preempt-and-Abort that passes its deadline has an unknown outcome, and the next start assumes neither
/// one: it reads the reservation anew and follows that Report alone.
///
/// Each history runs a restart whose preempt is never answered. The restart refuses `Preempt(Failed(None))`
/// behind its bump to `E = 5` and ends through a proven stop. A second start then runs over the same records and
/// the same reservation table with a new driver.
///
/// - The device never carried the preempt out: the own pair still holds, and the second start reads Report #1,
///   bumps to `E = 6`, issues its own preempt and reaches FB.
/// - The device carried the preempt out and its answer was lost, on a device whose self preempt leaves the
///   caller registered: the table reads the same, and so does the second start.
/// - The device carried the preempt out and its answer was lost, on a device whose self preempt ends the
///   caller's registration too: the second start's Report #1 shows no holder, and it refuses `Unheld` with no
///   flip, ahead of any bump and with no command behind that Report.
///
/// A start that took the earlier preempt for carried out would issue none of its own, and one that took it for
/// not carried out would bump over a table with no holder.
#[test]
fn a_start_behind_a_preempt_that_passed_its_deadline_reads_the_reservation_anew() {
    // What the second start ended with (the attempts of its session, or its check and whether it asks a flip),
    // the commands it issued, and the attempts the shard record holds behind it.
    let history = |carried: bool, unregisters: bool| {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![
            registrant(own(), 1, true),
            registrant(c_pair(), 2, false),
        ]);
        {
            let mut table = registry.borrow_mut();
            table.preempt_unregisters = unregisters;
            match carried {
                true => table.unanswered = 1,
                false => table.budget = Some(1),
            }
        }
        let (disk, control) = host(&registry, own(), 1);
        let disk = disk.with_limits(distinct_limits());
        let (arena, clock) = (reserving_arena(), Ticking::default());
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (Check::Preempt(Failed(None)), None, Some(bumped())),
            "carried out {carried}"
        );
        let Release::Outstanding(table) = fencer.release() else {
            panic!("a pending preempt keeps its table until a proven stop");
        };
        stop(table, &control);
        registry.borrow_mut().budget = None;
        let first = commands(&registry).len();

        let (disk, _control) = host(&registry, own(), 1);
        let disk = disk.with_limits(distinct_limits());
        let (arena, clock) = (reserving_arena(), Ticking::default());
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let next = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
        let ended = match next {
            Ok(restarted) => Ok(restarted.session().target().attempts),
            Err(refused) => Err((refused.check, refused.flip.is_some())),
        };
        let issued = commands(&registry)[first..].to_vec();
        (ended, issued, shard_now(&store).attempts)
    };
    let reached = (Ok(6), vec!["report", "preempt", "report"], 6);
    assert_eq!(history(false, false), reached);
    assert_eq!(history(true, false), reached);
    assert_eq!(
        history(true, true),
        (Err((Check::Unheld, false)), vec!["report"], 5)
    );
}

/// DEVICE-FAILURE-HOLD after the bump: a self Preempt-and-Abort that never completes refuses `Preempt(Failed(None))`
/// with no flip at its `preempt_timeout`, keeps the command pending in a table closed to every later submit, and the
/// incarnation ends through a proven stop. A takeover whose Register never completes holds the same way.
#[test]
fn a_mutation_that_never_completes_holds_pending_with_admission_closed() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(1);
    let (disk, control) = host(&registry, own(), 1);
    let disk = disk.with_limits(distinct_limits());
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Preempt(Failed(None)),
            flip: None,
            recovery: Some(bumped()),
        }
    );
    assert_eq!(
        clock.0.get(),
        304,
        "Report #1 reads once; the preempt waits its preempt_timeout of 300"
    );
    assert_eq!(
        crate::failover::restart::Device::report(&mut fencer),
        Err(Failed(None))
    );
    assert_eq!(commands(&registry), ["report", "preempt"]);
    let Release::Outstanding(table) = fencer.release() else {
        panic!("a pending preempt keeps its table until a proven stop");
    };
    assert_eq!(custody(&table), (1, 0, Admission::Closed));
    stop(table, &control);

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(1);
    let (disk, control) = host(&registry, c_pair(), 9);
    let disk = disk.with_limits(distinct_limits());
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    let committed = Target::of(&takeover_tests::taken(
        &takeover_tests::shard_record(),
        c_host(),
    ));
    assert_eq!(
        (refused.check, refused.recovery),
        (takeover::Check::Register(Failed(None)), Some(committed))
    );
    assert_eq!(
        clock.0.get(),
        304,
        "the Register waits its preempt_timeout of 300"
    );
    assert_eq!(commands(&registry), ["report", "register"]);
    let Release::Outstanding(table) = fencer.release() else {
        panic!("a pending Register keeps its table until a proven stop");
    };
    assert_eq!(custody(&table), (1, 0, Admission::Closed));
    stop(table, &control);

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![
        registrant(own(), 1, true),
        registrant(c_pair(), 9, false),
    ]);
    registry.borrow_mut().budget = Some(1);
    let (disk, control) = host(&registry, c_pair(), 9);
    let disk = disk.with_limits(distinct_limits());
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.recovery),
        (takeover::Check::Preempt(Failed(None)), Some(committed))
    );
    assert_eq!(
        clock.0.get(),
        304,
        "the lineage preempt waits its preempt_timeout of 300"
    );
    assert_eq!(commands(&registry), ["report", "lineage"]);
    let Release::Outstanding(table) = fencer.release() else {
        panic!("a pending lineage preempt keeps its table until a proven stop");
    };
    assert_eq!(custody(&table), (1, 0, Admission::Closed));
    stop(table, &control);
}

/// A Report whose completion comes after several empty polls and before its deadline decides its step: the restart
/// reaches FB and the driver comes back.
#[test]
fn a_report_that_completes_before_its_deadline_decides_the_step() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(0);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Lifting {
        ticks: Ticking::default(),
        registry: Rc::clone(&registry),
        lift_at: 50,
    };
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap();
    assert_eq!(commands(&registry), ["report", "preempt", "report"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// At age `report_timeout`, the Report remains eligible for polling. A completion on that poll determines the
/// step's outcome.
#[test]
fn a_report_that_completes_at_its_deadline_decides_the_step() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(0);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Lifting {
        ticks: Ticking::default(),
        registry: Rc::clone(&registry),
        lift_at: limits().report_timeout(),
    };
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap();
    assert_eq!(commands(&registry), ["report", "preempt", "report"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// A clock reading of `None` before a step's submit refuses the step with nothing submitted and the driver idle, a
/// Report step and a Register step alike. A reading of `None`, or one below the previous reading, while a Report
/// waits ends the step and detaches the Report.
#[test]
fn an_unreadable_or_regressing_clock_holds() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Script::of(&[None]);
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::FirstReport(Failed(None)), None)
    );
    assert!(commands(&registry).is_empty());
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Script::of(&[Some(0), None]);
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    assert_eq!(refused.check, takeover::Check::Register(Failed(None)));
    assert_eq!(commands(&registry), ["report"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));

    for (case, readings) in [
        ("unreadable", vec![Some(0), None]),
        ("regressing", vec![Some(10), Some(12), Some(11)]),
    ] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        registry.borrow_mut().budget = Some(0);
        let (disk, control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Script::of(&readings);
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip),
            (Check::FirstReport(Failed(None)), None),
            "{case}"
        );
        let Release::Outstanding(table) = fencer.release() else {
            panic!("{case}: the detached Report keeps its slot until a proven stop");
        };
        assert_eq!(custody(&table), (0, 1, Admission::Closed), "{case}");
        stop(table, &control);
    }
}

/// DEVICE-FAILURE-HOLD for a completion with a failing status: Report #1 holds with its status and no flip, a self
/// preempt holds after the bump with its status and leaves the table as it was, and a takeover's Register holds with
/// its status; no later command follows, and each fencer gives its driver back.
#[test]
fn a_command_that_completes_with_a_failing_status_holds() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().report_status = Some(conflict());
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::FirstReport(Failed(Some(conflict()))),
            flip: None,
            recovery: Some(Target::of(&shard_record(4))),
        }
    );
    assert_eq!(commands(&registry), ["report"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().mutation_status = Some(conflict());
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Preempt(Failed(Some(conflict()))),
            flip: None,
            recovery: Some(bumped()),
        }
    );
    assert_eq!(commands(&registry), ["report", "preempt"]);
    assert_eq!(registry.borrow().entries, [registrant(own(), 1, true)]);
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().mutation_status = Some(conflict());
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused.check,
        takeover::Check::Register(Failed(Some(conflict())))
    );
    assert_eq!(commands(&registry), ["report", "register"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// `Latching` delegates clock reads to [`Ticking`]. On a read with exactly `after` commands logged and the device
/// still present, `Latching` scripts the driver to latch a device loss in the next pick, which still delivers its
/// completions.
struct Latching {
    ticks: Ticking,
    registry: Control,
    control: SimControl,
    after: usize,
}

impl ServingClock for Latching {
    fn now_us(&self) -> Option<u64> {
        let mut registry = self.registry.borrow_mut();
        if registry.log.len() == self.after && !self.control.gone() {
            registry.gone_at_pick = Some((self.control.clone(), false));
        }
        drop(registry);
        self.ticks.now_us()
    }
}

#[test]
fn a_step_whose_poll_records_a_device_loss_fails_behind_its_successful_terminal() {
    for latched in [true, false] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Latching {
            ticks: Ticking::default(),
            registry: Rc::clone(&registry),
            control: control.clone(),
            after: if latched { 2 } else { usize::MAX },
        };
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let restarted = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
        assert_eq!(
            (commands(&registry), control.gone()),
            (vec!["report", "preempt", "report"], latched),
            "premise: latched {latched}: the sequence issued its three commands, and the driver latched its loss behind the last"
        );
        assert_eq!(
            restarted
                .as_ref()
                .map(|_| ())
                .map_err(|refused| refused.check.clone()),
            if latched {
                Err(Check::SecondReport(Failed(None)))
            } else {
                Ok(())
            },
            "latched {latched}: {restarted:?}"
        );
        let Release::Driver(_) = fencer.release() else {
            panic!("latched {latched}: the last command ended, so the table is idle");
        };
    }
}

struct Checking {
    ticks: Ticking,
    registry: Control,
    check: Option<crate::storage::ReportError>,
    scripted: Cell<bool>,
}

impl ServingClock for Checking {
    fn now_us(&self) -> Option<u64> {
        let mut registry = self.registry.borrow_mut();
        if registry.log.len() == 2 && !self.scripted.replace(true) {
            registry.report_check = self.check;
            registry.report_check_unwinds = self.check.is_none();
        }
        drop(registry);
        self.ticks.now_us()
    }
}

#[test]
fn a_restart_whose_second_report_s_identity_check_unwinds_once_acquires_no_tenure() {
    use crate::storage::ReportError;
    for check in [None, Some(ReportError::OwnHostIdKey)] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Checking {
            ticks: Ticking::default(),
            registry: Rc::clone(&registry),
            check,
            scripted: Cell::new(false),
        };
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let restarted = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
        assert_eq!(
            (
                commands(&registry),
                registry.borrow().report_check_unwinds,
                control.gone()
            ),
            (vec!["report", "preempt", "report"], false, false),
            "premise: {check:?}: the second Report's check ran as scripted on a live device"
        );
        assert_eq!(
            restarted
                .as_ref()
                .map(|_| ())
                .map_err(|refused| refused.check.clone()),
            match check {
                None => Err(Check::SecondReport(Failed(None))),
                Some(_) => Ok(()),
            },
            "{check:?}: {restarted:?}"
        );
        assert_eq!(
            shard_now(&store).attempts,
            5,
            "{check:?}: the sequence's one bump stands and nothing follows the refused step"
        );
        assert!(matches!(fencer.release(), Release::Driver(_)), "{check:?}");
    }
}

#[test]
fn a_report_the_identity_check_never_judged_is_handed_to_no_sequence() {
    use crate::storage::ReportError;
    for check in [ReportError::Unchecked, ReportError::OwnHostIdKey] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        registry.borrow_mut().report_check = Some(check);
        let (disk, _control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let restarted = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
        let judged = check != ReportError::Unchecked;
        assert_eq!(
            restarted
                .as_ref()
                .map(|_| ())
                .map_err(|refused| refused.check.clone()),
            if judged {
                Ok(())
            } else {
                Err(Check::FirstReport(Failed(None)))
            },
            "{check:?}: {restarted:?}"
        );
        assert_eq!(
            commands(&registry),
            if judged {
                vec!["report", "preempt", "report"]
            } else {
                vec!["report"]
            },
            "{check:?}: the sequence parses the bytes of a judged Report and issues nothing behind an unjudged one"
        );
        assert!(matches!(fencer.release(), Release::Driver(_)), "{check:?}");
    }
}

/// The registrants a fencer tells of its host are three digests of three pairs where the Report lists them
/// apart: the connected pair, the row that carries the host's identifier under another key, and the row of
/// another host that holds the reservation. A fencer that connected no driver tells none, and one that took
/// no Report tells the connected pair alone. A fencer that told the own row by the connected pair would name
/// no own row here, and one that told the connected pair's digest for it would name that digest twice.
#[test]
fn a_fencer_tells_the_connected_pair_its_host_s_row_under_another_key_and_the_holder_s_row_apart() {
    use crate::failover::evidence::RegistrantDigests;
    let rekeyed = Pair {
        exhid: own().exhid,
        key: foreign().key,
    };
    let holder = c_pair();
    let digests = [own().digest(), rekeyed.digest(), holder.digest()];
    assert!(
        digests[0] != digests[1] && digests[1] != digests[2] && digests[0] != digests[2],
        "premise: three pairs of three digests"
    );
    let registry = shared_table(vec![
        registrant(rekeyed, 1, false),
        registrant(holder, 9, true),
    ]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    assert_eq!(fencer.registrants(), None, "no driver is connected");
    crate::failover::restart::Device::start(&mut fencer).unwrap();
    crate::failover::restart::Device::ready(&mut fencer).unwrap();
    let connected = RegistrantDigests {
        local: digests[0],
        own: None,
        holder: None,
    };
    assert_eq!(fencer.registrants(), Some(connected), "no Report is taken");
    crate::failover::restart::Device::report(&mut fencer).unwrap();
    let listed = RegistrantDigests {
        local: digests[0],
        own: Some(digests[1]),
        holder: Some(digests[2]),
    };
    assert_eq!(fencer.registrants(), Some(listed));
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// A reservation terminal classifies against its command's transfer length: a kernel result equal to the Report's
/// buffer length or to a preempt's key data length succeeds, and the restart reaches FB; one byte short of either
/// holds with that result.
#[test]
fn a_kernel_result_classifies_against_the_command_s_transfer_length() {
    let report = |registry: &Control| {
        let (disk, _) = host(registry, own(), 1);
        crate::storage::Disk::reservation_limits(&disk)
            .unwrap()
            .report_bytes()
    };
    let kernel = |bytes: u32| DeviceStatus::Kernel(i32::try_from(bytes).unwrap());
    for short in [false, true] {
        for command in ["report", "preempt"] {
            let store = records(shard_record(4), with_c());
            let registry = shared_table(vec![registrant(own(), 1, true)]);
            let full = if command == "report" {
                report(&registry)
            } else {
                16
            };
            let status = kernel(full - u32::from(short));
            if command == "report" {
                registry.borrow_mut().report_status = Some(status);
            } else {
                registry.borrow_mut().mutation_status = Some(status);
            }
            let (disk, _control) = host(&registry, own(), 1);
            let arena = reserving_arena();
            let clock = Ticking::default();
            let mut fencer = Fencer::new(
                &HostGate::qualified(),
                connected(disk, own()),
                limits(),
                &arena,
                &clock,
            );
            let result = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
            match (short, command) {
                (false, _) => {
                    assert_eq!(result.unwrap().session().target().attempts, 5, "{command}")
                }
                (true, "report") => assert_eq!(
                    result.unwrap_err().check,
                    Check::FirstReport(Failed(Some(status)))
                ),
                (true, _) => assert_eq!(
                    result.unwrap_err().check,
                    Check::Preempt(Failed(Some(status)))
                ),
            }
            assert!(matches!(fencer.release(), Release::Driver(_)), "{command}");
        }
    }
}

/// The fresh path's `write` and `read` require a `Fenced` value for the connected pair and the activation unit
/// before the medium admission. A value for another pair at the activation unit, and the connected pair's value at
/// unit 0 or the unit past the activation unit, each return `Err(Failed(None))`; `registry.admissions` stays empty,
/// `registry.medium` stays at 0, and `release` returns the driver.
#[test]
fn an_activation_command_for_another_pair_or_unit_refuses_before_its_admission() {
    use crate::failover::fresh::Device as _;
    use crate::storage::Fenced;
    let registry = shared_table(Vec::new());
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        connected(disk, own()),
        limits(),
        &arena,
        &clock,
    );
    crate::failover::fresh::Device::set_host_id(&mut fencer, own().exhid).unwrap();
    let record = [0; crate::storage::activation::RECORD_LEN];
    let other = Fenced::assumed_for(Pair {
        exhid: own().exhid,
        key: foreign().key,
    });
    let own_gate = Fenced::assumed_for(own());
    let unit = crate::storage::activation::UNIT;
    assert_eq!(fencer.write(&other, unit, &record), Err(Failed(None)));
    assert_eq!(fencer.read(&other, unit), Err(Failed(None)));
    for foreign in [0, unit + 1] {
        assert_eq!(fencer.write(&own_gate, foreign, &record), Err(Failed(None)));
        assert_eq!(fencer.read(&own_gate, foreign), Err(Failed(None)));
    }
    let registry = registry.borrow();
    assert!(registry.admissions.is_empty());
    assert_eq!(registry.medium, 0);
    drop(registry);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

#[test]
fn an_activation_command_that_never_completes_waits_the_report_timeout() {
    use crate::failover::fresh::Device as _;
    use crate::storage::Fenced;
    let record = [0; crate::storage::activation::RECORD_LEN];
    for write in [true, false] {
        let registry = shared_table(Vec::new());
        let (disk, control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connected(disk.with_limits(distinct_limits()), own()),
            distinct_limits(),
            &arena,
            &clock,
        );
        crate::failover::fresh::Device::set_host_id(&mut fencer, own().exhid).unwrap();
        let gate = Fenced::assumed_for(own());
        if write {
            assert_eq!(
                fencer.write(&gate, crate::storage::activation::UNIT, &record),
                Err(Failed(None))
            );
        } else {
            assert_eq!(
                fencer.read(&gate, crate::storage::activation::UNIT),
                Err(Failed(None))
            );
        }
        assert_eq!(
            clock.0.get(),
            103,
            "write {write}: the activation-unit command waits its report_timeout of 100"
        );
        assert_eq!(registry.borrow().medium, 1, "write {write}");
        let Release::Outstanding(table) = fencer.release() else {
            panic!(
                "write {write}: a pending activation-unit command keeps its table until a proven stop"
            );
        };
        assert_eq!(custody(&table), (1, 0, Admission::Closed), "write {write}");
        stop(table, &control);
    }
}

/// When `registry.ticks_before_pick` is `Some`, `now_us` returns `Some(first)`. When the field is `None`, `now_us` consumes `behind` in FIFO order, calls `stood` before returning the final reading, and panics if `behind` is already empty.
struct Stood<'a, F: Fn()> {
    registry: &'a Control,
    first: u64,
    behind: RefCell<VecDeque<Option<u64>>>,
    stood: F,
}

impl<F: Fn()> ServingClock for Stood<'_, F> {
    fn now_us(&self) -> Option<u64> {
        if self.registry.borrow().ticks_before_pick.is_some() {
            return Some(self.first);
        }
        let (reading, last) = {
            let mut behind = self.behind.borrow_mut();
            let reading = behind
                .pop_front()
                .expect("the step read the clock behind its last poll");
            (reading, behind.is_empty())
        };
        if last {
            (self.stood)();
        }
        reading
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Wait {
    Report,
    Register,
    Acquire,
    Write,
    Read,
}

const WAITS: [Wait; 5] = [
    Wait::Report,
    Wait::Register,
    Wait::Acquire,
    Wait::Write,
    Wait::Read,
];

impl Wait {
    fn deadline(self) -> u64 {
        match self {
            Self::Register | Self::Acquire => distinct_limits().preempt_timeout(),
            Self::Report | Self::Write | Self::Read => distinct_limits().report_timeout(),
        }
    }

    fn kept(self) -> Custody {
        match self {
            Self::Report => (0, 1, Admission::Closed),
            Self::Register | Self::Acquire | Self::Write | Self::Read => (1, 0, Admission::Closed),
        }
    }
}

/// The second value is the custody of a table that `Fencer::release` returned with a command outstanding, read
/// ahead of that table's proven stop; `None` means `Release::Driver`.
fn stood_step(
    wait: Wait,
    first: u64,
    behind: &[Option<u64>],
    stood: impl Fn(&Control, &SimControl),
) -> (Result<(), Failed>, Option<Custody>) {
    use crate::failover::fresh::Device as _;
    let registry = shared_table(match wait {
        Wait::Acquire => vec![registrant(own(), 1, false)],
        Wait::Report | Wait::Register | Wait::Write | Wait::Read => Vec::new(),
    });
    {
        let mut registry = registry.borrow_mut();
        registry.budget = Some(0);
        registry.unrung = true;
    }
    let (disk, control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Stood {
        registry: &registry,
        first,
        behind: RefCell::new(behind.iter().copied().collect()),
        stood: || stood(&registry, &control),
    };
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        connected(disk.with_limits(distinct_limits()), own()),
        distinct_limits(),
        &arena,
        &clock,
    );
    crate::failover::fresh::Device::set_host_id(&mut fencer, own().exhid).unwrap();
    let gate = crate::storage::Fenced::assumed_for(own());
    let unit = crate::storage::activation::UNIT;
    let record = [0; crate::storage::activation::RECORD_LEN];
    registry.borrow_mut().ticks_before_pick = Some(control.clone());
    let result = match wait {
        Wait::Report => crate::failover::fresh::Device::report(&mut fencer).map(drop),
        Wait::Register => fencer.register(own()),
        Wait::Acquire => fencer.acquire(own()),
        Wait::Write => fencer.write(&gate, unit, &record),
        Wait::Read => fencer.read(&gate, unit).map(drop),
    };
    assert!(
        clock.behind.borrow().is_empty(),
        "{wait:?}: the step ended ahead of a scripted reading"
    );
    let kept = match fencer.release() {
        Release::Driver(_) => None,
        Release::Outstanding(mut table) => {
            let kept = custody(&table);
            control.set_quiesce(QuiesceMode::Reset);
            let ended = table.quiesce(&mut Vec::with_capacity(8));
            assert!(
                matches!(ended, QuiesceProgress::Quiesced(_)),
                "{wait:?}: {ended:?}"
            );
            assert!(table.release_idle().is_ok(), "{wait:?}");
            Some(kept)
        }
        Release::Unconnected | Release::Refused => {
            panic!("{wait:?}: the step ran on a connected driver")
        }
    };
    (result, kept)
}

/// `completes` lifts the registry's budget and ticks the simulated device, so the next poll delivers the terminal
/// of a reservation command or of a medium command.
fn completes(registry: &Control, control: &SimControl) {
    registry.borrow_mut().budget = None;
    control.tick(64);
}

/// The first post-poll reading starts the deadline interval, even when that reading exceeds `wait.deadline()`.
#[test]
fn a_step_s_deadline_counts_from_its_first_reading_behind_a_poll() {
    for wait in WAITS {
        let heard = wait.deadline() + 1;
        assert_eq!(
            stood_step(wait, 0, &[Some(heard), Some(heard + 1)], completes),
            (Ok(()), None),
            "{wait:?}"
        );
        let at_deadline = heard + wait.deadline();
        let readings = [Some(heard), Some(at_deadline), Some(at_deadline + 1)];
        assert_eq!(
            stood_step(wait, 0, &readings, |_, _| ()),
            (Err(Failed(None)), Some(wait.kept())),
            "{wait:?}"
        );
    }
}

/// A step whose second post-poll reading exceeds the first by more than `wait.deadline()` takes one more poll, and the terminal that poll delivers decides the step.
#[test]
fn a_command_done_while_the_thread_stood_past_the_deadline_decides_its_step() {
    for wait in WAITS {
        assert_eq!(
            stood_step(wait, 0, &[Some(0), Some(wait.deadline() + 1)], completes),
            (Ok(()), None),
            "{wait:?}"
        );
    }
}

/// A step whose second post-poll reading exceeds the first by more than `wait.deadline()` returns `Failed(None)` when the poll after that reading delivers no terminal.
#[test]
fn a_command_still_out_at_the_poll_behind_its_deadline_holds() {
    for wait in WAITS {
        assert_eq!(
            stood_step(wait, 0, &[Some(0), Some(wait.deadline() + 1)], |_, _| ()),
            (Err(Failed(None)), Some(wait.kept())),
            "{wait:?}"
        );
    }
}

/// A `None` reading and a reading below the previous one each end the step with `Failed(None)` while the
/// completed Register stays pending in the closed table. Behind a reading past the deadline, the poll that
/// delivers the successful terminal with a recorded device loss returns `Failed(None)`, and the poll that
/// delivers a failing status returns that status; `Fencer::release` returns the driver in both.
#[test]
fn a_last_poll_follows_a_reading_past_the_deadline_alone_and_judges_its_terminal() {
    let late = Wait::Register.deadline() + 1;
    let pending = Some((1, 0, Admission::Closed));
    assert_eq!(
        stood_step(Wait::Register, 0, &[None], completes),
        (Err(Failed(None)), pending),
        "unreadable"
    );
    assert_eq!(
        stood_step(Wait::Register, late, &[Some(late - 1)], completes),
        (Err(Failed(None)), pending),
        "regressing"
    );
    let lost = |registry: &Control, control: &SimControl| {
        completes(registry, control);
        registry.borrow_mut().gone_at_pick = Some((control.clone(), false));
    };
    assert_eq!(
        stood_step(Wait::Register, 0, &[Some(0), Some(late)], lost),
        (Err(Failed(None)), None),
        "lost"
    );
    let refused = |registry: &Control, control: &SimControl| {
        completes(registry, control);
        registry.borrow_mut().mutation_status = Some(conflict());
    };
    assert_eq!(
        stood_step(Wait::Register, 0, &[Some(0), Some(late)], refused),
        (Err(Failed(Some(conflict()))), None),
        "refused"
    );
}

struct Twice {
    now: Cell<u64>,
    registry: Control,
    control: SimControl,
    nth: usize,
    stand: u64,
    stood: Cell<u8>,
}

impl ServingClock for Twice {
    fn now_us(&self) -> Option<u64> {
        let stands = match self.stood.get() {
            0 => {
                let mut registry = self.registry.borrow_mut();
                if registry.log.len() + 1 == self.nth {
                    registry.ticks_before_pick = Some(self.control.clone());
                }
                registry.log.len() == self.nth && registry.ticks_before_pick.is_none()
            }
            1 => {
                self.registry.borrow_mut().budget = None;
                true
            }
            _ => false,
        };
        if stands {
            self.stood.set(self.stood.get() + 1);
            self.now.set(self.now.get() + self.stand);
        }
        let now = self.now.get();
        self.now.set(now + 1);
        Some(now)
    }
}

#[test]
fn a_preempt_that_completes_behind_two_stands_of_its_owner_reaches_fb() {
    let twice = |registry: &Control, control: &SimControl| Twice {
        now: Cell::new(0),
        registry: Rc::clone(registry),
        control: control.clone(),
        nth: 2,
        stand: limits().preempt_timeout(),
        stood: Cell::new(0),
    };
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(1);
    let (disk, control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = twice(&registry, &control);
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let restarted = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap();
    assert_eq!(clock.stood.get(), 2, "restart");
    assert_eq!(commands(&registry), ["report", "preempt", "report"]);
    assert_eq!(restarted.session().target(), bumped());
    assert_eq!(registry.borrow().entries, [registrant(own(), 1, true)]);
    assert!(matches!(fencer.release(), Release::Driver(_)), "restart");

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![
        registrant(own(), 1, true),
        registrant(c_pair(), 9, false),
    ]);
    registry.borrow_mut().budget = Some(1);
    let (disk, control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = twice(&registry, &control);
    let mut fencer = fencer_of(disk, c_pair(), &arena, &clock);
    let taken = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap();
    assert_eq!(clock.stood.get(), 2, "takeover");
    assert_eq!(commands(&registry), ["report", "lineage", "report"]);
    let committed = takeover_tests::taken(&takeover_tests::shard_record(), c_host());
    assert_eq!(taken.session().target(), Target::of(&committed));
    assert_eq!(registry.borrow().entries, [registrant(c_pair(), 9, true)]);
    assert!(matches!(fencer.release(), Release::Driver(_)), "takeover");
}

/// A controller connected under the own host ID with another key refuses the restart's self preempt and the
/// takeover's Register before their submit: the table shows only Report #1, and the driver comes back.
#[test]
fn a_command_for_a_pair_other_than_the_connected_one_refuses_before_its_submit() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let other_key = Pair {
        key: foreign().key,
        ..own()
    };
    let mut fencer = fencer_of(disk, other_key, &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (Check::Preempt(Failed(None)), None)
    );
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(registry.borrow().entries, [registrant(own(), 1, true)]);
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let other_key = Pair {
        key: foreign().key,
        ..c_pair()
    };
    let mut fencer = fencer_of(disk, other_key, &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    assert_eq!(refused.check, takeover::Check::Register(Failed(None)));
    assert_eq!(commands(&registry), ["report"]);
    assert_eq!(registry.borrow().entries, [registrant(own(), 1, true)]);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// NoPredecessorEffectAfterFB, the release control: a driver that comes back while a command of the fencer's table is
/// outstanding would deliver that command's completion to the next table over it. For a restart whose first Report
/// and a fresh path whose Register never completes, the fencer returns the table, a proven stop drains it, and a
/// second table over the driver sees no terminal of the first and has its own Report refused by the stopped driver.
#[test]
fn a_second_table_over_a_released_driver_sees_no_terminal_of_the_first() {
    use crate::failover::fresh::Refusals;
    use crate::failover::fresh::tests::{self as fresh_tests, records as fresh_records};
    for sequence in ["restart", "fresh"] {
        let own = match sequence {
            "restart" => own(),
            _ => fresh_tests::local_record().pair(),
        };
        let registry = shared_table(vec![registrant(own, 1, true)]);
        registry.borrow_mut().budget = Some(0);
        let (disk, control) = host(&registry, own, 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = fencer_of(disk, own, &arena, &clock);
        if sequence == "restart" {
            let store = records(shard_record(4), with_c());
            restart_tests::restart()
                .run(&mut client(&store), &sample(), &mut fencer)
                .unwrap_err();
        } else {
            let store =
                fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
            fresh_tests::fresh_of(crate::storage::store_tests::shard(), fresh_tests::holder())
                .run(
                    &mut client(&store),
                    &mut fresh_tests::plane(),
                    &mut fresh_records(&fresh_tests::Log::default()),
                    &mut fencer,
                    &mut Refusals::default(),
                )
                .unwrap_err();
        }
        assert_eq!(commands(&registry).len(), 1, "{sequence}");
        let disk = match fencer.release() {
            Release::Driver(disk) => disk,
            Release::Outstanding(table) => stop(table, &control),
            Release::Unconnected | Release::Refused => panic!("the {sequence} connected"),
        };
        registry.borrow_mut().budget = None;
        let next = reserving_arena();
        let mut second = CommandTable::new(disk, &next, 3, &mut EngineBudget::new(1 << 20))
            .map_err(|(error, _)| error)
            .unwrap();
        let mut out = Vec::with_capacity(8);
        let report = second.poll(&mut out);
        assert_eq!((report.delivered, report.stale), (0, 0), "{sequence}");
        assert_eq!(
            second.submit_reservation(ReservationCommand::Report { not_before: 0 }, 0),
            Err(crate::storage::Refusal::DeviceLost),
            "{sequence}: the stopped driver accepts no command of a later table"
        );
    }
}

/// A connect that fails with a kernel binding, with a held device lock, with a size other than the recorded one and
/// with a transport error, a controller connected under another host ID, and a refused submission: each holds with
/// the step-1 target as its recovery and
/// no flip, and issues no reservation command. A driver condition refuses every later start too, and the connect
/// closure runs once. `release` returns no driver where the connect produced none, and the driver otherwise.
#[test]
fn connect_and_submit_failures_hold() {
    type Connect = Box<dyn FnOnce(Reserving) -> Connected<Reserving>>;
    let unready = |refused: SpdkAttachError| -> Connect {
        Box::new(move |disk| {
            let reason = crate::storage::device::connect::Unready::Install(refused);
            Err(ConnectError::Unready(Box::new(disk), reason))
        })
    };
    let timeout = SpdkAttachError::HostIdUnconfirmed(crate::storage::HostIdFailure::Timeout);
    let cases: [(&str, Connect, Check, bool); 8] = [
        (
            "kernel binding",
            Box::new(|_| Err(ConnectError::Attach(SpdkAttachError::KernelBinding))),
            Check::Driver(Driver::KernelBinding),
            false,
        ),
        (
            "device lock",
            Box::new(|_| {
                Err(ConnectError::Attach(SpdkAttachError::DeviceLock(
                    std::io::ErrorKind::WouldBlock,
                )))
            }),
            Check::Driver(Driver::LiveQueues),
            false,
        ),
        (
            "size",
            Box::new(|_| Err(ConnectError::Attach(SpdkAttachError::Geometry))),
            Check::Driver(Driver::GeometryMismatch),
            false,
        ),
        (
            "transport",
            Box::new(|_| Err(ConnectError::Attach(SpdkAttachError::Connect))),
            Check::Ready(Failed(None)),
            false,
        ),
        (
            "host ID",
            Box::new(|disk| Ok((disk, c_pair()))),
            Check::HostId(Failed(None)),
            true,
        ),
        (
            "host ID command past its limit",
            unready(timeout),
            Check::HostId(Failed(None)),
            true,
        ),
        (
            "host ID read back as another",
            unready(SpdkAttachError::HostIdMismatch),
            Check::HostId(Failed(None)),
            true,
        ),
        (
            "install refused on its geometry",
            unready(SpdkAttachError::Geometry),
            Check::Ready(Failed(None)),
            true,
        ),
    ];
    for (case, connect, check, driver) in cases {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let runs = Cell::new(0);
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            || {
                runs.set(runs.get() + 1);
                connect(disk)
            },
            limits(),
            &arena,
            &clock,
        );
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            refused,
            Refused {
                check: check.clone(),
                flip: None,
                recovery: Some(Target::of(&shard_record(4))),
            },
            "{case}"
        );
        let again = match check {
            Check::Driver(condition) => Err(condition),
            _ => Ok(()),
        };
        assert_eq!(
            crate::failover::restart::Device::start(&mut fencer),
            again,
            "{case}"
        );
        assert_eq!(runs.get(), 1, "{case}");
        assert!(commands(&registry).is_empty(), "{case}");
        let released = fencer.release();
        assert_eq!(matches!(released, Release::Driver(_)), driver, "{case}");
        assert!(driver || matches!(released, Release::Refused), "{case}");
    }

    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().refuse = Some(crate::storage::RefusalReason::DeviceGone);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::FirstReport(Failed(None)),
            flip: None,
            recovery: Some(Target::of(&shard_record(4))),
        }
    );
    assert!(commands(&registry).is_empty());
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// A takeover whose controller connected under another host ID than its local record's refuses at its host-ID step
/// with its committed tenure as the recovery, issues no reservation command, and gives the driver back.
#[test]
fn a_takeover_over_a_controller_with_another_host_id_holds() {
    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, foreign(), &arena, &clock);
    let refused = takeover_of(&store, c_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    let committed = Target::of(&takeover_tests::taken(
        &takeover_tests::shard_record(),
        c_host(),
    ));
    assert_eq!(
        (refused.check, refused.recovery),
        (takeover::Check::HostId(Failed(None)), Some(committed))
    );
    assert!(commands(&registry).is_empty());
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

/// A connected driver over which `ready` builds no table refuses `Ready(Failed(None))` with no reservation command
/// and comes back through `release`: a driver without reservation limits, an arena without the reservation reserve,
/// and a reservation share whose table depth `u16` cannot hold.
#[test]
fn a_driver_without_a_table_refuses_ready_and_comes_back() {
    let expect_hold = |refused: Refused| {
        assert_eq!(
            refused,
            Refused {
                check: Check::Ready(Failed(None)),
                flip: None,
                recovery: Some(Target::of(&shard_record(4))),
            }
        );
    };
    let store = records(shard_record(4), with_c());
    let (plain, _control): (SimDisk, _) = device_with(7, BUFFER);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let mut fencer = fencer_of(plain, own(), &arena, &clock);
    expect_hold(
        restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err(),
    );
    assert!(matches!(fencer.release(), Release::Driver(_)));

    let bare = crate::storage::volume_fixture::arena();
    let wide = |commands| ReservationLimits::new(8, commands, 100, 100).unwrap();
    for (case, limits, arena) in [
        ("no reserve", crate::storage::gate_fixture::limits(), &bare),
        ("u16::MAX share", wide(u32::from(u16::MAX)), &arena),
        ("u32::MAX share", wide(u32::MAX), &arena),
    ] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, own(), 1);
        let mut fencer = fencer_of(disk.with_limits(limits), own(), arena, &clock);
        expect_hold(
            restart_tests::restart()
                .run(&mut client(&store), &sample(), &mut fencer)
                .unwrap_err(),
        );
        assert!(commands(&registry).is_empty(), "{case}");
        assert!(matches!(fencer.release(), Release::Driver(_)), "{case}");
    }
}

#[test]
fn ready_refuses_a_driver_whose_limits_the_fencer_s_limits_do_not_read_reported() {
    fn ready_refused<D: Disk>(disk: D, limits: ReservationLimits) -> bool {
        let store = records(shard_record(4), with_c());
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connected(disk, own()),
            limits,
            &arena,
            &clock,
        );
        let ran = restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer);
        matches!(ran, Err(refused) if refused.check == Check::Ready(Failed(None)))
    }
    let fencer = limits();
    let slower = ReservationLimits::new(
        fencer.registrants(),
        fencer.commands(),
        fencer.report_timeout(),
        fencer.preempt_timeout() + 1,
    )
    .unwrap();
    for (case, driver, reported) in [
        ("the fencer's limits", fencer, true),
        ("a longer preempt timeout", slower, false),
    ] {
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, own(), 1);
        let refused = ready_refused(disk.with_limits(driver), fencer);
        assert_eq!(refused, !reported, "{case}");
        assert_eq!(fencer.reported_by(Some(driver)), reported, "{case}");
    }
    let (plain, _control): (SimDisk, _) = device_with(7, BUFFER);
    assert!(ready_refused(plain, fencer), "a driver with no limits");
    assert!(!fencer.reported_by(None));
}

/// RecordsBeforeDevice, CAS-BEFORE-DEVICE: a restart whose shard record awaits its fresh first acquisition and a
/// takeover by a host the record does not name each refuse before `Device::start`, so the connect closure never runs.
#[test]
fn a_sequence_that_refuses_before_its_start_runs_no_connect() {
    let store = records(shard_record(0), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Ticking::default();
    let ran = Cell::new(false);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        || {
            ran.set(true);
            Ok((disk, own()))
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(refused.check, Check::Fresh);
    assert!(!ran.get());
    assert!(matches!(fencer.release(), Release::Unconnected));

    let store = records(takeover_tests::shard_record(), with_c());
    takeover_tests::fence_owner(&store);
    let before = shard_now(&store);
    let (disk, _control) = host(&registry, c_pair(), 9);
    let ran = Cell::new(false);
    let mut fencer = Fencer::new(
        &HostGate::qualified(),
        || {
            ran.set(true);
            Ok((disk, c_pair()))
        },
        limits(),
        &arena,
        &clock,
    );
    let refused = takeover_of(&store, d_host())
        .run(&mut client(&store), &stored_c(), &mut fencer)
        .unwrap_err();
    assert_eq!(refused.recovery, None, "{refused:?}");
    assert!(!ran.get());
    assert_eq!(shard_now(&store), before);
    assert!(commands(&registry).is_empty());
    assert!(matches!(fencer.release(), Release::Unconnected));
}

/// `NoEpochReuse`, CAS-BEFORE-DEVICE: a write whose outcome is unknown licenses nothing, whether or not it committed.
#[test]
fn a_write_that_stays_unknown_is_followed_by_no_connect_and_no_fencing_command() {
    use crate::failover::fresh::tests::{self as fresh_tests, records as fresh_records};
    use crate::failover::fresh::{Check as FreshCheck, Refusals};
    use crate::storage::store::StoreError;
    use crate::storage::store::sim::Arm;
    for commit in [false, true] {
        let unknown = Arm::Timeout { commit };
        let registry = shared_table(Vec::new());
        let (disk, _control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let ran = Cell::new(false);
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            || {
                ran.set(true);
                Ok((disk, own()))
            },
            limits(),
            &arena,
            &clock,
        );
        let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        (0..3).for_each(|_| store.schedule(Arm::Pass));
        fresh_tests::lose_first_bump(&store, unknown);
        let refused =
            fresh_tests::fresh_of(crate::storage::store_tests::shard(), fresh_tests::holder())
                .run(
                    &mut client(&store),
                    &mut fresh_tests::plane(),
                    &mut fresh_records(&fresh_tests::Log::default()),
                    &mut fencer,
                    &mut Refusals::default(),
                )
                .unwrap_err();
        assert_eq!(
            refused.check,
            FreshCheck::Bump(StoreError::Unknown),
            "{commit}"
        );
        assert!(!ran.get(), "fresh, commit {commit}");
        assert!(commands(&registry).is_empty(), "fresh, commit {commit}");
        assert!(
            matches!(fencer.release(), Release::Unconnected),
            "fresh, commit {commit}"
        );

        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, c_pair(), 9);
        let ran = Cell::new(false);
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            || {
                ran.set(true);
                Ok((disk, c_pair()))
            },
            limits(),
            &arena,
            &clock,
        );
        let store = records(takeover_tests::shard_record(), with_c());
        takeover_tests::fence_owner(&store);
        let nominated = takeover_of(&store, c_host());
        for arm in [Arm::Pass, Arm::Pass, unknown] {
            store.schedule(arm);
        }
        let refused = nominated
            .run(&mut client(&store), &stored_c(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            refused.check,
            takeover::Check::TakeOver(StoreError::Unknown),
            "{commit}"
        );
        assert!(!ran.get(), "takeover, commit {commit}");
        assert!(commands(&registry).is_empty(), "takeover, commit {commit}");
        assert!(
            matches!(fencer.release(), Release::Unconnected),
            "takeover, commit {commit}"
        );

        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, own(), 1);
        let mut fencer = fencer_of(disk, own(), &arena, &clock);
        let store = records(shard_record(4), with_c());
        for arm in [Arm::Pass, Arm::Pass, Arm::Pass, unknown] {
            store.schedule(arm);
        }
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip),
            (Check::Bump(StoreError::Unknown), None),
            "{commit}"
        );
        assert_eq!(commands(&registry), ["report"], "restart, commit {commit}");
        assert!(
            matches!(fencer.release(), Release::Driver(_)),
            "restart, commit {commit}"
        );
    }
}

/// The fresh first acquisition through the fencer over the shared table and the scripted fresh card give equal
/// results, flips included, on the rows both express: an activation; a connect that fails with a kernel binding,
/// that fails its transport, and that connected with another host ID, each refused at the host-ID step before any
/// reservation command; an Acquire that a foreign holder refuses; a Register the driver refuses; a Report that never
/// completes; a Report the driver's identity check refuses for a second record under the own host ID, whose bytes
/// the sequence still reads; an activation-unit write that fails with a status that ends the tenure, one that fails with
/// another status, and one that never completes; and a read-back that fails once and passes on its retry. On the
/// activation the connect runs only after the acknowledged `E: 0 -> 1` bump, Register, Acquire and Report precede the
/// medium admission, and the activation-unit write and read follow it.
#[test]
fn the_fresh_rows_agree_between_the_card_and_the_fencer() {
    use crate::failover::fresh::tests::{self as fresh_tests, records as fresh_records};
    use crate::failover::fresh::{Check as FreshCheck, Refusals};
    // The fresh owner's pair is entry 0's, the key its local record carries.
    let own = || fresh_tests::local_record().pair();
    let failing = DeviceStatus::Nvme(0x02 << 1);
    let alias = Pair {
        exhid: own().exhid,
        key: foreign().key,
    };
    let rows = [
        "activates",
        "kernel binding",
        "transport",
        "host id",
        "foreign holder",
        "register refused",
        "report silent",
        "alias",
        "write deposed",
        "write failed",
        "write silent",
        "read once",
        "read deposed",
        "read silent",
        "read corrupt",
        "register wrong key",
        "look signature",
        "look slot failed",
        "look place failed",
        "look area refused",
        "write late",
        "read late",
    ];
    for row in rows {
        let scripted =
            fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let log = fresh_tests::Log::default();
        let mut card = fresh_tests::Card::new(&log);
        match row {
            "kernel binding" | "transport" | "host id" => card.fail = Some("host"),
            "foreign holder" => card.loss = Some("host"),
            "register refused" => card.fail = Some("register"),
            "report silent" => card.stop_at = Some(4),
            "alias" => {
                card.report_override = Some(encode_report(
                    2,
                    &[registrant(own(), 1, true), registrant(alias, 2, false)],
                ));
            }
            "write deposed" => card.write_status = Some(conflict()),
            "write failed" => card.write_status = Some(failing),
            "write silent" => card.stop_at = Some(6),
            "read once" => card.read_status = Some(failing),
            "read deposed" => card.read_status = Some(conflict()),
            "read silent" => card.stop_at = Some(7),
            "read corrupt" => card.torn = 2,
            "look signature" => card.held = Some(HELD_SIGNATURE),
            "look slot failed" => card.look_status = Some(failing),
            "look place failed" => card.held = Some(HELD_UNREAD),
            "look area refused" => card.held = Some(crate::storage::Unwritten::Area),
            "register wrong key" => card.fail = Some("register"),
            _ => {}
        }
        let mut local = fresh_records(&log);
        let by_card =
            fresh_tests::fresh_of(crate::storage::store_tests::shard(), fresh_tests::holder())
                .run(
                    &mut client(&scripted),
                    &mut fresh_tests::plane(),
                    &mut local,
                    &mut card,
                    &mut Refusals::default(),
                )
                .map(|activated| activated.session().target());

        let fenced = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
        let registry = shared_table(match row {
            "foreign holder" => vec![registrant(foreign(), 9, true)],
            _ => Vec::new(),
        });
        match row {
            "register refused" => {
                registry.borrow_mut().refuse = Some(crate::storage::RefusalReason::DeviceGone);
            }
            "report silent" => registry.borrow_mut().budget = Some(2),
            "alias" => registry.borrow_mut().after_acquire = Some(registrant(alias, 2, false)),
            "write late" | "read late" => registry.borrow_mut().unrung = true,
            _ => {}
        }
        let one_block = (row == "look area refused").then(|| {
            crate::storage::volume_fixture::OneBlock::hold(
                crate::storage::device::BlockWrite::Atomic,
            )
        });
        let (disk, control) = host(&registry, own(), 1);
        drop(one_block);
        if row == "look signature" {
            control.shared_media().borrow_mut()[65_600..65_608].copy_from_slice(b"_BHRfS_M");
        }
        let before = control.shared_media().borrow().clone();
        let arena = reserving_arena();
        let clock = Driving::new(
            &control,
            match row {
                "look slot failed" => vec![Some(Fault::Status(failing))],
                "look place failed" => vec![None, None, Some(Fault::Status(failing))],
                "write deposed" => behind_the_look([Some(Fault::Status(conflict()))]),
                "write failed" => behind_the_look([Some(Fault::Status(failing))]),
                "write silent" => behind_the_look([Some(Fault::DropCompletion)]),
                "read once" => behind_the_look([None, Some(Fault::Status(failing))]),
                "read deposed" => behind_the_look([None, Some(Fault::Status(conflict()))]),
                "read silent" => behind_the_look([None, Some(Fault::DropCompletion)]),
                "read corrupt" => behind_the_look([
                    None,
                    Some(Fault::CorruptSuccess),
                    Some(Fault::CorruptSuccess),
                ]),
                _ => Vec::new(),
            },
        );
        let late = limits().report_timeout();
        let clock = match row {
            "write late" => clock.standing(LOOK_READS + 1, late),
            "read late" => clock.standing(LOOK_READS + 2, late),
            _ => clock,
        };
        let observed = fenced.clone();
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            move || {
                assert_eq!(
                    shard_now(&observed).attempts,
                    1,
                    "the connect follows the acknowledged bump"
                );
                match row {
                    "kernel binding" => Err(ConnectError::Attach(SpdkAttachError::KernelBinding)),
                    "transport" => Err(ConnectError::Attach(SpdkAttachError::Connect)),
                    "host id" => Ok((disk, foreign())),
                    "register wrong key" => Ok((
                        disk,
                        Pair {
                            exhid: own().exhid,
                            key: foreign().key,
                        },
                    )),
                    _ => Ok((disk, own())),
                }
            },
            limits(),
            &arena,
            &clock,
        );
        let log = fresh_tests::Log::default();
        let mut fenced_local = fresh_records(&log);
        let by_fencer =
            fresh_tests::fresh_of(crate::storage::store_tests::shard(), fresh_tests::holder())
                .run(
                    &mut client(&fenced),
                    &mut fresh_tests::plane(),
                    &mut fenced_local,
                    &mut fencer,
                    &mut Refusals::default(),
                )
                .map(|activated| activated.session().target());
        assert_eq!(by_card, by_fencer, "{row}");
        assert_eq!(shard_now(&scripted), shard_now(&fenced), "{row}");
        assert_eq!(local.refused, fenced_local.refused, "{row}");
        let (admissions, medium) = {
            let registry = registry.borrow();
            (registry.admissions.clone(), registry.medium)
        };
        match row {
            "activates" | "read once" | "write late" | "read late" => {
                assert!(by_fencer.is_ok(), "{row}");
                assert_eq!(commands(&registry), ["register", "acquire", "report"]);
                let reads = if row == "read once" { 2 } else { 1 };
                assert_eq!(
                    admissions,
                    [(3, false)]
                        .into_iter()
                        .chain(std::iter::repeat_n((3, true), LOOK_READS + reads))
                        .collect::<Vec<_>>(),
                    "{row}"
                );
                assert_eq!(
                    medium,
                    LOOK_READS + 1 + reads,
                    "{row}: the look, one activation-unit write and its read-backs"
                );
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            "kernel binding" | "transport" | "host id" => {
                assert_eq!(
                    by_fencer.unwrap_err().check,
                    FreshCheck::HostId(Failed(None)),
                    "{row}"
                );
                assert!(commands(&registry).is_empty(), "{row}");
                let released = fencer.release();
                if row == "host id" {
                    assert!(matches!(released, Release::Driver(_)), "{row}");
                } else {
                    assert!(matches!(released, Release::Refused), "{row}");
                }
            }
            "alias" => {
                let refused = by_fencer.unwrap_err();
                assert_eq!(
                    refused.check,
                    FreshCheck::NotSole(NotSole::DuplicateOwnRecord),
                    "{row}"
                );
                assert!(refused.flip.is_some(), "{row}");
                assert!(admissions.is_empty() && medium == 0, "{row}");
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            "write deposed" | "write failed" => {
                let refused = by_fencer.unwrap_err();
                let status = if row == "write deposed" {
                    conflict()
                } else {
                    failing
                };
                assert_eq!(
                    refused.check,
                    FreshCheck::Write(Failed(Some(status))),
                    "{row}"
                );
                assert_eq!(refused.flip.is_none(), row == "write deposed", "{row}");
                assert_eq!(medium, LOOK_READS + 1, "{row}");
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            "report silent" | "write silent" => {
                let check = by_fencer.unwrap_err().check;
                if row == "report silent" {
                    assert_eq!(check, FreshCheck::Report(Failed(None)));
                } else {
                    assert_eq!(check, FreshCheck::Write(Failed(None)));
                }
                let Release::Outstanding(table) = fencer.release() else {
                    panic!("{row}: a command that never completes keeps its table");
                };
                stop(table, &control);
            }
            "foreign holder" | "register refused" => {
                assert!(by_fencer.is_err(), "{row}");
                assert!(admissions.is_empty() && medium == 0, "{row}");
            }
            "register wrong key" => {
                assert_eq!(
                    by_fencer.unwrap_err().check,
                    FreshCheck::Register(Failed(None))
                );
                assert!(commands(&registry).is_empty(), "{row}");
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            "read deposed" => {
                let refused = by_fencer.unwrap_err();
                assert_eq!(refused.check, FreshCheck::Read(Failed(Some(conflict()))));
                assert!(refused.flip.is_none(), "{row}");
                assert_eq!(
                    medium,
                    LOOK_READS + 2,
                    "{row}: one write and one read, no retry"
                );
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            "read silent" | "read corrupt" => {
                let refused = by_fencer.unwrap_err();
                assert!(
                    matches!(refused.check, FreshCheck::Activation(_)),
                    "{row}: {refused:?}"
                );
                assert!(refused.flip.is_none(), "{row}");
                if row == "read silent" {
                    assert_eq!(
                        medium,
                        LOOK_READS + 2,
                        "{row}: the retry finds the table closed"
                    );
                    let Release::Outstanding(table) = fencer.release() else {
                        panic!("{row}: the silent read keeps its table");
                    };
                    assert_eq!(custody(&table), (1, 0, Admission::Closed), "{row}");
                    stop(table, &control);
                } else {
                    assert_eq!(
                        medium,
                        LOOK_READS + 3,
                        "{row}: one write and two read-backs"
                    );
                    assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
                }
            }
            "look signature" | "look slot failed" | "look place failed" | "look area refused" => {
                let refused = by_fencer.unwrap_err();
                let (check, reads) = match row {
                    "look signature" => (
                        FreshCheck::Activation(crate::storage::activation::Fault::Held(
                            HELD_SIGNATURE,
                        )),
                        SLOT_READS + ZFS_LIST_READS + BTRFS_READS,
                    ),
                    "look slot failed" => (FreshCheck::Read(Failed(Some(failing))), 1),
                    "look area refused" => (
                        FreshCheck::Activation(crate::storage::activation::Fault::Held(
                            crate::storage::Unwritten::Area,
                        )),
                        0,
                    ),
                    _ => (
                        FreshCheck::Activation(crate::storage::activation::Fault::Held(
                            HELD_UNREAD,
                        )),
                        SLOT_READS + ZFS_LIST_READS,
                    ),
                };
                assert_eq!((refused.check, refused.flip), (check, None), "{row}");
                assert_eq!(
                    medium, reads,
                    "{row}: the look ends at the read that decides it"
                );
                assert!(
                    *control.shared_media().borrow() == before,
                    "{row}: a byte of the medium changed"
                );
                assert!(matches!(fencer.release(), Release::Driver(_)), "{row}");
            }
            other => panic!("no expectation for the row {other}"),
        }
    }
}

#[test]
fn a_driver_reporting_other_limits_refuses_ready() {
    for (case, reported) in [
        ("deadline", ReservationLimits::new(8, 2, 100, 101).unwrap()),
        (
            "registrants",
            ReservationLimits::new(7, 2, 100, 100).unwrap(),
        ),
    ] {
        let store = records(shard_record(4), with_c());
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, own(), 1);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connected(disk.with_limits(reported), own()),
            limits(),
            &arena,
            &clock,
        );
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut fencer)
            .unwrap_err();
        assert_eq!(refused.check, Check::Ready(Failed(None)), "{case}");
        assert!(commands(&registry).is_empty(), "{case}");
        assert_eq!(shard_now(&store).attempts, 4, "{case}");
        assert!(matches!(fencer.release(), Release::Driver(_)), "{case}");

        let store = records(takeover_tests::shard_record(), with_c());
        takeover_tests::fence_owner(&store);
        let registry = shared_table(vec![registrant(own(), 1, true)]);
        let (disk, _control) = host(&registry, c_pair(), 9);
        let mut fencer = Fencer::new(
            &HostGate::qualified(),
            connected(disk.with_limits(reported), c_pair()),
            limits(),
            &arena,
            &clock,
        );
        let refused = takeover_of(&store, c_host())
            .run(&mut client(&store), &stored_c(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            refused.check,
            takeover::Check::Ready(Failed(None)),
            "{case}"
        );
        assert!(commands(&registry).is_empty(), "{case}");
        assert!(matches!(fencer.release(), Release::Driver(_)), "{case}");
    }
}

#[test]
fn a_step_that_unwinds_leaves_its_command_in_a_closed_table() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    registry.borrow_mut().budget = Some(0);
    let (disk, control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Script::of(&[Some(0)]);
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        restart_tests::restart().run(&mut client(&store), &sample(), &mut fencer)
    }));
    assert!(unwound.is_err());
    assert_eq!(
        crate::failover::restart::Device::report(&mut fencer),
        Err(Failed(None))
    );
    assert_eq!(commands(&registry), ["report"]);
    let Release::Outstanding(table) = fencer.release() else {
        panic!("the pending Report keeps its table until a proven stop");
    };
    assert_eq!(custody(&table), (1, 0, Admission::Closed));
    stop(table, &control);
}

#[test]
fn a_clock_that_regresses_between_steps_refuses_the_next_step() {
    let store = records(shard_record(4), with_c());
    let registry = shared_table(vec![registrant(own(), 1, true)]);
    let (disk, _control) = host(&registry, own(), 1);
    let arena = reserving_arena();
    let clock = Script::of(&[Some(500), Some(3)]);
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut fencer)
        .unwrap_err();
    assert_eq!(
        refused,
        Refused {
            check: Check::Preempt(Failed(None)),
            flip: None,
            recovery: Some(bumped()),
        }
    );
    assert_eq!(commands(&registry), ["report"]);
    assert!(matches!(fencer.release(), Release::Driver(_)));
}

#[test]
fn a_lineage_preempt_refused_or_failed_holds() {
    let committed = Target::of(&takeover_tests::taken(
        &takeover_tests::shard_record(),
        c_host(),
    ));
    let seeded = vec![registrant(own(), 1, true), registrant(c_pair(), 9, false)];
    let other_key = Pair {
        key: foreign().key,
        ..c_pair()
    };
    for (case, connected_as, status, check, log) in [
        (
            "other key",
            other_key,
            None,
            takeover::Check::Preempt(Failed(None)),
            &["report"][..],
        ),
        (
            "conflict",
            c_pair(),
            Some(conflict()),
            takeover::Check::Preempt(Failed(Some(conflict()))),
            &["report", "lineage"][..],
        ),
    ] {
        let store = records(takeover_tests::shard_record(), with_c());
        takeover_tests::fence_owner(&store);
        let registry = shared_table(seeded.clone());
        registry.borrow_mut().mutation_status = status;
        let (disk, _control) = host(&registry, c_pair(), 9);
        let arena = reserving_arena();
        let clock = Ticking::default();
        let mut fencer = fencer_of(disk, connected_as, &arena, &clock);
        let refused = takeover_of(&store, c_host())
            .run(&mut client(&store), &stored_c(), &mut fencer)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.recovery),
            (check, Some(committed)),
            "{case}"
        );
        assert_eq!(commands(&registry), log, "{case}");
        assert_eq!(registry.borrow().entries, seeded, "{case}");
        assert_eq!(registry.borrow().rtype, 2, "{case}");
        assert!(matches!(fencer.release(), Release::Driver(_)), "{case}");
    }
}

fn submit_once(
    registry: &Control,
    own: Pair,
    cntlid: u16,
    command: ReservationCommand,
) -> Result<Option<DeviceStatus>, crate::storage::Refusal> {
    let (disk, _control) = host(registry, own, cntlid);
    let arena = reserving_arena();
    let mut table = CommandTable::new(disk, &arena, 3, &mut EngineBudget::new(1 << 20))
        .map_err(|(error, _)| error)
        .unwrap();
    let submitted = table.submit_reservation(command, 0);
    let mut out = Vec::with_capacity(8);
    table.poll(&mut out);
    let status = match out.as_slice() {
        [Terminal::Reservation { status, .. }] => *status,
        _ => None,
    };
    submitted.map(|_| status)
}

fn exclusive<'r>(entries: &'r [Registrant]) -> crate::failover::evidence::Report<'r> {
    crate::failover::evidence::Report {
        submitted_at: 0,
        rtype: crate::failover::evidence::ReservationType::ExclusiveAccess,
        regctl: entries.len() as u32,
        entries,
    }
}

#[test]
fn a_self_preempt_by_a_non_holder_ends_its_own_registration() {
    let a = restart_tests::own();
    let bounds = crate::storage::gate_fixture::bounds_of(limits());
    let holding = [registrant(a, 1, true)];
    let preempt =
        crate::storage::SelfPreempt::from_report(&exclusive(&holding), &bounds, a).unwrap();
    for (case, entries, rtype, remaining) in [
        (
            "another holder",
            vec![registrant(a, 1, false), registrant(c_pair(), 9, true)],
            2,
            vec![registrant(c_pair(), 9, true)],
        ),
        (
            "nobody holds",
            vec![registrant(a, 1, false), registrant(c_pair(), 9, false)],
            0,
            vec![registrant(c_pair(), 9, false)],
        ),
    ] {
        let registry = shared_table(entries);
        registry.borrow_mut().rtype = rtype;
        let status = submit_once(
            &registry,
            a,
            1,
            ReservationCommand::PreemptAndAbort(preempt),
        );
        assert_eq!(status, Ok(Some(DeviceStatus::Nvme(0))), "{case}");
        assert_eq!(registry.borrow().entries, remaining, "{case}");
        assert_eq!(registry.borrow().rtype, rtype, "{case}");
    }
}

#[test]
fn the_reserving_double_refuses_a_preempt_for_another_pair() {
    let a = restart_tests::own();
    let bounds = crate::storage::gate_fixture::bounds_of(limits());
    let seeded = vec![registrant(a, 1, true), registrant(c_pair(), 9, false)];
    let c_holding = [registrant(c_pair(), 9, true)];
    let self_preempt =
        crate::storage::SelfPreempt::from_report(&exclusive(&c_holding), &bounds, c_pair())
            .unwrap();
    let lineage = crate::storage::LineagePreempt::resolve(
        &exclusive(&seeded),
        [a, c_pair()].iter(),
        [a].iter(),
        c_pair(),
        &bounds,
    )
    .unwrap();
    for (case, command) in [
        ("self", ReservationCommand::PreemptAndAbort(self_preempt)),
        ("lineage", ReservationCommand::PreemptLineage(lineage)),
    ] {
        let registry = shared_table(seeded.clone());
        let refused = submit_once(&registry, a, 1, command).unwrap_err();
        assert_eq!(
            refused,
            crate::storage::Refusal::Device(crate::storage::SubmitRefusal {
                reason: crate::storage::RefusalReason::NotVerified,
                code: None,
            }),
            "{case}"
        );
        assert_eq!(registry.borrow().entries, seeded, "{case}");
        assert_eq!(registry.borrow().rtype, 2, "{case}");
        assert!(commands(&registry).is_empty(), "{case}");
    }

    let registry = shared_table(seeded.clone());
    let (disk, _control) = host(&registry, c_pair(), 9);
    let arena = reserving_arena();
    let mut table = CommandTable::new(disk, &arena, 3, &mut EngineBudget::new(1 << 20))
        .map_err(|(error, _)| error)
        .unwrap();
    table
        .submit_reservation(ReservationCommand::PreemptLineage(lineage), 0)
        .unwrap();
    registry.borrow_mut().entries = vec![registrant(a, 1, true)];
    let mut out = Vec::with_capacity(8);
    table.poll(&mut out);
    assert!(matches!(
        out.as_slice(),
        [Terminal::Reservation { status: Some(status), .. }] if *status == conflict()
    ));
    assert_eq!(registry.borrow().entries, [registrant(a, 1, true)]);
    assert_eq!(registry.borrow().rtype, 2);
}

/// The ended-key Preempt over the reservation double: the registrations under the ended key end and the holder and
/// the type stay. A target that leaves the table after the resolve and before the execution completes with status 0
/// and changes nothing, so the status shows no key absent; only a later Report does.
#[test]
fn an_ended_preempt_ends_the_registrations_under_its_key_and_keeps_the_holder() {
    let a = restart_tests::own();
    let bounds = crate::storage::gate_fixture::bounds_of(limits());
    let mut volume = with_c();
    let entry = (volume.events.iter_mut())
        .rfind(|event| event.host == c_host())
        .unwrap();
    entry.kind = crate::failover::records::EventKind::Ended;
    let other = registrant(takeover_tests::b_pair(), 5, false);
    let seeded = vec![
        registrant(a, 1, true),
        registrant(c_pair(), 9, false),
        other,
    ];
    let ended = crate::storage::EndedPreempt::resolve(
        &exclusive(&seeded),
        &volume,
        c_pair().key,
        a,
        &bounds,
    )
    .unwrap();
    let registry = shared_table(seeded.clone());
    assert_eq!(
        submit_once(&registry, a, 1, ReservationCommand::PreemptEnded(ended)),
        Ok(Some(DeviceStatus::Nvme(0)))
    );
    assert_eq!(registry.borrow().entries, [registrant(a, 1, true), other]);
    assert_eq!(registry.borrow().rtype, 2);
    assert_eq!(commands(&registry), ["ended"]);

    let registry = shared_table(seeded.clone());
    let refused = submit_once(
        &registry,
        c_pair(),
        9,
        ReservationCommand::PreemptEnded(ended),
    );
    assert_eq!(
        refused,
        Err(crate::storage::Refusal::Device(
            crate::storage::SubmitRefusal {
                reason: crate::storage::RefusalReason::NotVerified,
                code: None,
            }
        )),
        "another host's double refuses the preempt resolved for A"
    );
    assert_eq!(registry.borrow().entries, seeded);
    assert_eq!(registry.borrow().rtype, 2);
    assert!(commands(&registry).is_empty());

    let registry = shared_table(seeded);
    let (disk, _control) = host(&registry, a, 1);
    let arena = reserving_arena();
    let mut table = CommandTable::new(disk, &arena, 3, &mut EngineBudget::new(1 << 20))
        .map_err(|(error, _)| error)
        .unwrap();
    table
        .submit_reservation(ReservationCommand::PreemptEnded(ended), 0)
        .unwrap();
    registry.borrow_mut().entries = vec![registrant(a, 1, true)];
    let mut out = Vec::with_capacity(8);
    table.poll(&mut out);
    assert!(matches!(
        out.as_slice(),
        [Terminal::Reservation { status: Some(status), .. }] if *status == DeviceStatus::Nvme(0)
    ));
    assert_eq!(registry.borrow().entries, [registrant(a, 1, true)]);
    assert_eq!(registry.borrow().rtype, 2);
}

#[test]
fn a_refused_report_snapshot_binds_to_its_token() {
    let a = restart_tests::own();
    let registry = shared_table(vec![registrant(a, 1, true)]);
    {
        let mut registry = registry.borrow_mut();
        registry.budget = Some(1);
        registry.report_check = Some(crate::storage::ReportError::Unchecked);
    }
    let (disk, control) = host(&registry, a, 1);
    let arena = reserving_arena();
    let mut table = CommandTable::new(disk, &arena, 3, &mut EngineBudget::new(1 << 20))
        .map_err(|(error, _)| error)
        .unwrap();
    let first = table
        .submit_reservation(ReservationCommand::Report { not_before: 0 }, 0)
        .unwrap();
    let second = table
        .submit_reservation(ReservationCommand::Report { not_before: 1 }, 1)
        .unwrap();
    let mut out = Vec::with_capacity(8);
    table.poll(&mut out);
    assert!(matches!(out.as_slice(), [Terminal::Reservation { token, .. }] if *token == first));
    out.clear();
    let mut expected = crate::storage::gate_fixture::encode_report(2, &[registrant(a, 1, true)]);
    expected.resize(limits().report_bytes() as usize, 0);
    assert_eq!(table.refused_report(first), Some(&expected[..]));
    assert_eq!(table.reservation_report(first), None);
    assert_eq!(table.refused_report(second), None);
    assert_eq!(table.reservation_report(second), None);

    registry.borrow_mut().budget = None;
    table.poll(&mut out);
    out.clear();
    assert_eq!(table.refused_report(second), Some(&expected[..]));
    registry.borrow_mut().budget = Some(0);
    let third = table
        .submit_reservation(ReservationCommand::Report { not_before: 2 }, 2)
        .unwrap();
    assert_eq!(table.refused_report(first), None);
    assert_eq!(table.reservation_report(first), None);
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert_eq!(table.refused_report(third), None);
    assert_eq!(table.reservation_report(third), None);
}
