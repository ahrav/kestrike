use std::cell::Cell;
use std::num::NonZeroU32;

use super::*;
use crate::failover::planned::request::{
    Kind, PlannedRequest, RequestKey, Sequence, decode, encode,
};
use crate::failover::records::{Ancestry, Reach, Record, Suffix};
use crate::failover::report::ExitOperation;
use crate::failover::sim::on_threads;
use crate::net::ownership::ShardGeneration;
use crate::storage::session_at;
use crate::storage::store_tests::record;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    TransferBeforeCertify,
    PendingReadsSettled,
    WaitOnBlockers,
    /// The confirm of an unopened tenure requires a suffix of the own session in the record where its rule requires
    /// none.
    OwnSuffixRequired,
    TransferStandbyIgnored,
    OpenWriteIgnored,
    DeadlineIgnored,
    FollowerIgnored,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
    static BLOCKERS: Cell<Option<u32>> = const { Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

/// Whether a plant of the planned machine is set on the calling thread, whichever [`Plant`] it is.
pub(crate) fn armed() -> bool {
    PLANTED.with(Cell::get).is_some()
}

/// The count of outstanding device commands that [`Plant::WaitOnBlockers`] reads while [`drive`] runs; the planted
/// machine waits while the count is positive.
pub(super) fn blockers() -> Option<u32> {
    BLOCKERS.with(Cell::get)
}

pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = f();
    PLANTED.with(|cell| cell.set(None));
    out
}

const SESSION: u64 = 3 << 32 | 2;
const LATER_SESSION: u64 = 3 << 32 | 4;
const PREDECESSOR: u64 = 2 << 32 | 2;
const DEADLINE: u64 = 1_000;
const END: u64 = 5;

fn session() -> Session {
    session_at(3, 0)
}

fn target() -> Host {
    Host::new(9).unwrap()
}

fn deadline() -> Deadline {
    Deadline::new(DEADLINE).unwrap()
}

fn receipt_checkpoint() -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 1,
        session: SESSION,
        capture: 2,
        units: 2,
    }
}

fn published_checkpoint() -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 2,
        capture: 3,
        ..receipt_checkpoint()
    }
}

fn own_suffix(certified: u64) -> Suffix {
    Suffix {
        session: SESSION,
        start: 0,
        certified,
        end: 64,
    }
}

fn receipt(certified: u64) -> ShardRecord {
    ShardRecord {
        attempts: 1,
        standby: Some(target()),
        checkpoint: Some(receipt_checkpoint()),
        ancestry: Ancestry::new(&[own_suffix(certified)]).unwrap(),
        ..record()
    }
}

fn committed(certified: u64) -> ShardRecord {
    ShardRecord {
        checkpoint: Some(published_checkpoint()),
        ..receipt(certified)
    }
}

fn acknowledged(record: ShardRecord) -> Input {
    Input::Certified(Certified::Acknowledged {
        record,
        floor: Some(0),
    })
}

fn settled(at: u64) -> Input {
    Input::Suffix(Position {
        pending: false,
        durable: at,
        head: at,
    })
}

fn suffix(pending: bool, durable: u64, head: u64) -> Input {
    Input::Suffix(Position {
        pending,
        durable,
        head,
    })
}

fn sealed(request: PlannedRequest) -> AuthenticatedRequest {
    let key = RequestKey::derive(&[0x42; 32]);
    decode(&encode(&request, &key), request.owner, &key).unwrap()
}

pub(crate) fn request(kind: Kind, deadline_us: u32, tenure: &Session) -> AuthenticatedRequest {
    let own = tenure.target();
    sealed(PlannedRequest {
        kind,
        operation: ExitOperation::new([1; 16]).unwrap(),
        sequence: Sequence::of(1_800_000_000, 1),
        shard: tenure.shard(),
        generation: own.generation,
        attempts: own.attempts,
        owner: own.owner,
        deadline_us: NonZeroU32::new(deadline_us).unwrap(),
    })
}

fn limits_of(slots: u64, payload_units: u64, reserve_units: u64) -> StatedLimits {
    StatedLimits {
        slots: std::num::NonZeroU64::new(slots).unwrap(),
        payload_units: std::num::NonZeroU64::new(payload_units).unwrap(),
        reserve_units: std::num::NonZeroU64::new(reserve_units).unwrap(),
        chunk_len: NonZeroU32::new(4096).unwrap(),
        encoding: crate::storage::device::BlockWrite::Atomic,
        largest_units: NonZeroU32::new(2).unwrap(),
        admitted: true,
    }
}

fn fit() -> Limits {
    let own = limits_of(64, 65, 4);
    Limits {
        own,
        host: target(),
        stated: own,
    }
}

fn short() -> Limits {
    Limits {
        stated: limits_of(64, 64, 4),
        ..fit()
    }
}

fn started(kind: ExitKind, tenure: &Session, received_us: u64, cap: Deadline) -> Planned {
    let requested = u32::try_from(DEADLINE).unwrap();
    let asked = |kind| {
        let request = request(kind, requested, tenure);
        Planned::requested(&request, tenure, received_us, cap).unwrap()
    };
    match kind {
        ExitKind::Transfer { target } => {
            let mut planned = asked(Kind::Transfer { target });
            assert_eq!(planned.step(Input::Limits(Some(fit()))), Step::Wait);
            planned
        }
        ExitKind::Restart => asked(Kind::Restart),
        ExitKind::Roll { publish } => Planned::roll(publish, tenure, received_us, cap),
    }
}

fn machine(kind: ExitKind) -> Planned {
    started(kind, &session(), 0, deadline())
}

fn transfer() -> ExitKind {
    ExitKind::Transfer { target: target() }
}

const RECORD: usize = 0;
const UNNAMED: usize = 1;
const OTHER: usize = 2;
const PUBLISHED: usize = 3;
const NO_SLOT: usize = 4;
const CERTIFIED: usize = 8;
const SETTLED: usize = 11;
const MOVED: usize = 13;
const CLEAR: usize = 14;
const OPEN: usize = 15;
const TRANSFERRED: usize = 16;
const TRANSFER_REFUSED: usize = 17;
const TRANSFER_UNKNOWN: usize = 18;
const TICK: usize = 19;
const LATE: usize = 20;
const BACKWARD: usize = 22;
const UNSTATED: usize = 23;
const STATED: usize = 24;
const SHORT: usize = 25;
const WRITTEN: usize = 26;
const WRITING: usize = 27;
const STRAYED: usize = 28;
const OUT: usize = 29;
const DRAINING: usize = 30;
const FAILED: usize = 31;

fn columns() -> [Input; 32] {
    let unnamed = ShardRecord {
        standby: None,
        ..receipt(0)
    };
    let other = ShardRecord {
        attempts: 2,
        ..receipt(0)
    };
    [
        Input::Record(receipt(0)),
        Input::Record(unnamed),
        Input::Record(other),
        Input::Published(Published::Acknowledged(committed(0))),
        Input::Published(Published::NoSlot),
        Input::Published(Published::Refused),
        Input::Published(Published::Store),
        Input::Published(Published::Acknowledged(receipt(0))),
        acknowledged(committed(END)),
        Input::Certified(Certified::Refused),
        Input::Certified(Certified::Store),
        settled(END),
        suffix(true, END - 1, END),
        settled(END + 1),
        Input::Coverage {
            acknowledgeable: false,
        },
        Input::Coverage {
            acknowledgeable: true,
        },
        Input::Transfer(Transferred::Acknowledged),
        Input::Transfer(Transferred::Refused),
        Input::Transfer(Transferred::Unknown),
        Input::Clock(10),
        Input::Clock(DEADLINE),
        Input::Unopened,
        Input::Clock(1),
        Input::Limits(None),
        Input::Limits(Some(fit())),
        Input::Limits(Some(short())),
        Input::Writes(Writes::Ended),
        Input::Writes(Writes::Open),
        Input::Writes(Writes::Strayed),
        Input::Follower(Follower::Out),
        Input::Follower(Follower::Draining),
        Input::Follower(Follower::Failed),
    ]
}

#[test]
fn each_named_column_holds_its_input() {
    let c = columns();
    let named = [
        (RECORD, Input::Record(receipt(0))),
        (
            UNNAMED,
            Input::Record(ShardRecord {
                standby: None,
                ..receipt(0)
            }),
        ),
        (
            OTHER,
            Input::Record(ShardRecord {
                attempts: 2,
                ..receipt(0)
            }),
        ),
        (
            PUBLISHED,
            Input::Published(Published::Acknowledged(committed(0))),
        ),
        (NO_SLOT, Input::Published(Published::NoSlot)),
        (CERTIFIED, acknowledged(committed(END))),
        (SETTLED, settled(END)),
        (MOVED, settled(END + 1)),
        (
            CLEAR,
            Input::Coverage {
                acknowledgeable: false,
            },
        ),
        (
            OPEN,
            Input::Coverage {
                acknowledgeable: true,
            },
        ),
        (TRANSFERRED, Input::Transfer(Transferred::Acknowledged)),
        (TRANSFER_REFUSED, Input::Transfer(Transferred::Refused)),
        (TRANSFER_UNKNOWN, Input::Transfer(Transferred::Unknown)),
        (TICK, Input::Clock(10)),
        (LATE, Input::Clock(DEADLINE)),
        (BACKWARD, Input::Clock(1)),
        (UNSTATED, Input::Limits(None)),
        (STATED, Input::Limits(Some(fit()))),
        (SHORT, Input::Limits(Some(short()))),
        (WRITTEN, Input::Writes(Writes::Ended)),
        (WRITING, Input::Writes(Writes::Open)),
        (STRAYED, Input::Writes(Writes::Strayed)),
        (OUT, Input::Follower(Follower::Out)),
        (DRAINING, Input::Follower(Follower::Draining)),
        (FAILED, Input::Follower(Follower::Failed)),
    ];
    for (column, input) in named {
        assert_eq!(c[column], input, "column {column}");
    }
}

fn run(planned: &mut Planned, inputs: &[Input]) -> Vec<Step> {
    inputs.iter().map(|input| planned.step(*input)).collect()
}

fn inputs(names: &[usize]) -> Vec<Input> {
    let c = columns();
    names.iter().map(|&column| c[column]).collect()
}

fn to_certifying() -> Vec<Input> {
    inputs(&[RECORD, TICK, PUBLISHED, TICK, CLEAR, WRITTEN, SETTLED])
}

fn rows() -> Vec<(&'static str, Planned, &'static str)> {
    let at = |kind: ExitKind, inputs: &[Input]| {
        let mut planned = machine(kind);
        let _ = run(&mut planned, inputs);
        planned
    };
    let certifying = to_certifying();
    let withdrawn = [&certifying[..], &inputs(&[CERTIFIED])].concat();
    let refused = [&withdrawn[..], &inputs(&[TRANSFER_REFUSED])].concat();
    let transferred = [&withdrawn[..], &inputs(&[TRANSFERRED])].concat();
    let exited = [&refused[..], &inputs(&[OTHER])].concat();
    let roll = ExitKind::Roll { publish: false };
    let restart_withdrawn = [
        &inputs(&[RECORD, TICK, NO_SLOT, TICK, CLEAR, SETTLED])[..],
        &[acknowledged(receipt(END))],
    ]
    .concat();
    let restarting = [&restart_withdrawn[..], &inputs(&[TICK])].concat();
    vec![
        (
            "received",
            at(transfer(), &[]),
            "fSOwwwwwwwwwwwwwwwwwDwwwwwwwCwwC",
        ),
        (
            "fills stopped",
            at(transfer(), &inputs(&[RECORD])),
            "wSOwwwwwwwwwwwwwwwwcDwcwwwwwCwwC",
        ),
        (
            "capturing",
            at(transfer(), &inputs(&[RECORD, TICK])),
            "wSOmCCOCwwwwwwwwwwwwDwwwwwwwCwwC",
        ),
        (
            "capturing a restart",
            at(ExitKind::Restart, &inputs(&[RECORD, TICK])),
            "wwOmmCOCwwwwwwwwwwwwDwwwwwwwwwwC",
        ),
        (
            "roll without a slot",
            at(roll, &inputs(&[RECORD])),
            "wwOwwwwwwwwwwwwwwwwmDwmwwwwwwwwC",
        ),
        (
            "sealed",
            at(transfer(), &certifying[..3]),
            "wSOwwwwwwwwwwwwwwwwsDwswwwwwCwwC",
        ),
        (
            "sealed and closed",
            at(transfer(), &certifying[..5]),
            "wSOwwwwwwwwkwKwwwwwwDwwwwwwwCwwC",
        ),
        (
            "certifying",
            at(transfer(), &certifying),
            "wSOwwwwwTCOwwwwwwwwwDwwwwwwwCwwC",
        ),
        (
            "certifying a restart",
            at(ExitKind::Restart, &certifying),
            "wwOwwwwwRCOwwwwwwwwwDwwwwwwwwwwC",
        ),
        (
            "withdrawn",
            at(transfer(), &withdrawn),
            "wwwwwwwwwwwwwwwwxwwwwwwwwwwwwwww",
        ),
        (
            "refused",
            at(transfer(), &refused),
            "rrxwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
        ),
        (
            "restart withdrawn",
            at(ExitKind::Restart, &restart_withdrawn),
            "wwwwwwwwwwwwwwwwwwwppwpwwwwwwwww",
        ),
        (
            "transferred",
            at(transfer(), &transferred),
            "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
        ),
        (
            "exited",
            at(transfer(), &exited),
            "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
        ),
        (
            "resumed",
            at(transfer(), &inputs(&[UNNAMED])),
            "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
        ),
        (
            "restarting",
            at(ExitKind::Restart, &restarting),
            "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
        ),
        (
            "received with a short target",
            at(transfer(), &inputs(&[SHORT])),
            "GSOwwwwwwwwwwwwwwwwwDwwwwwwwCwwC",
        ),
        (
            "certifying with a short target",
            at(transfer(), &[&certifying[..], &inputs(&[SHORT])].concat()),
            "GSOwwwwwGCOwwwwwwwwwDwwwwwwwCwwC",
        ),
    ]
}

fn declared(code: char, before: State, input: Input) -> (Step, State) {
    let resumed = |reason| (Step::Resume(reason), State::Resumed(reason));
    let restarted = |reason| (Step::Restart(reason), State::Restarting(reason));
    match code {
        'w' => (Step::Wait, before),
        'f' => (Step::StopFills, State::FillsStopped),
        'c' => (Step::Capture, before),
        'm' => (Step::StopMutations, State::Sealed),
        's' => (Step::Seal, before),
        'k' => (Step::Certify { end: END }, before),
        'K' => (Step::Certify { end: END + 1 }, before),
        'T' => (
            Step::Withdraw(Then::Transfer { target: target() }),
            State::Withdrawn,
        ),
        'R' => (Step::Withdraw(Then::Restart), State::Withdrawn),
        'x' if input == Input::Transfer(Transferred::Acknowledged) => {
            (Step::Exit, State::Transferred)
        }
        'x' => (Step::Exit, State::Exited),
        'r' => restarted(Restart::TransferRefused),
        'p' => restarted(Restart::Planned),
        'D' => resumed(Resume::Deadline),
        'C' => resumed(Resume::Cut),
        'S' => resumed(Resume::Standby),
        'G' => resumed(Resume::Target),
        'O' => resumed(Resume::Store),
        _ => panic!("no code {code}"),
    }
}

/// The staleness rule of [`Input::Suffix`] in the tests' own terms, which [`latched`] and the walk oracle hold the
/// machine to: `new` is stale against `seen` when it reads below it in durable or in head, or reads settled at the
/// counters `seen` read pending at.
fn stale(new: Position, seen: Position) -> bool {
    let same = (new.durable, new.head) == (seen.durable, seen.head);
    new.durable < seen.durable || new.head < seen.head || (same && seen.pending && !new.pending)
}

fn fits(limits: &Limits, target: Host) -> bool {
    let (own, stated) = (limits.own, limits.stated);
    limits.host == target
        && stated.slots == own.slots
        && stated.payload_units >= own.payload_units
        && stated.largest_units >= own.largest_units
        && stated.reserve_units <= own.reserve_units
        && (stated.chunk_len, stated.encoding) == (own.chunk_len, own.encoding)
        && stated.admitted
}

#[test]
fn a_transfer_resumes_target_for_each_limit_that_fails_alone_and_goes_on_with_no_reading() {
    use crate::storage::device::BlockWrite;
    let c = columns();
    let stating = |stated: StatedLimits| Some(Limits { stated, ..fit() });
    let own = fit().own;
    let refusing = [
        (
            "another host's pair",
            Some(Limits {
                host: Host::new(8).unwrap(),
                ..fit()
            }),
        ),
        ("one slot fewer", stating(limits_of(63, 65, 4))),
        ("one slot more", stating(limits_of(65, 65, 4))),
        ("one payload unit fewer", stating(limits_of(64, 64, 4))),
        ("one reserve unit more", stating(limits_of(64, 65, 5))),
        (
            "a smaller largest record",
            stating(StatedLimits {
                largest_units: NonZeroU32::new(1).unwrap(),
                ..own
            }),
        ),
        (
            "another chunk length",
            stating(StatedLimits {
                chunk_len: NonZeroU32::new(8192).unwrap(),
                ..own
            }),
        ),
        (
            "another encoding",
            stating(StatedLimits {
                encoding: BlockWrite::Sealed,
                ..own
            }),
        ),
        (
            "no admission",
            stating(StatedLimits {
                admitted: false,
                ..own
            }),
        ),
    ];
    let refused = [Step::Wait, Step::Resume(Resume::Target)];
    for (name, reading) in refusing {
        let fed = Input::Limits(reading);
        for standing in [false, true] {
            let mut planned = match standing {
                true => machine(transfer()).standing(),
                false => machine(transfer()),
            };
            let steps = run(&mut planned, &[fed, c[RECORD]]);
            assert_eq!(steps, refused, "{name}: at the receipt, {standing}");
            assert_eq!(planned.state(), State::Resumed(Resume::Target), "{name}");
        }
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &to_certifying());
        let steps = run(&mut planned, &[fed, c[CERTIFIED]]);
        assert_eq!(steps, refused, "{name}: at the acknowledgment");
        for (column, earlier) in [(UNNAMED, Resume::Standby), (OTHER, Resume::Store)] {
            let mut planned = machine(transfer());
            let steps = run(&mut planned, &[fed, c[column]]);
            assert_eq!(steps, [Step::Wait, Step::Resume(earlier)], "{name}");
        }
    }
    let passing = [
        ("no reading", None),
        ("the owner's limits", stating(own)),
        ("one payload unit more", stating(limits_of(64, 66, 4))),
        ("one reserve unit fewer", stating(limits_of(64, 65, 3))),
        (
            "a larger largest record",
            stating(StatedLimits {
                largest_units: NonZeroU32::new(3).unwrap(),
                ..own
            }),
        ),
    ];
    let withdrawal = Step::Withdraw(Then::Transfer { target: target() });
    for (name, reading) in passing {
        let fed = Input::Limits(reading);
        let mut planned = machine(transfer());
        let steps = run(&mut planned, &[c[SHORT], fed, c[RECORD]]);
        assert_eq!(steps, [Step::Wait, Step::Wait, Step::StopFills], "{name}");
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &to_certifying());
        let steps = run(&mut planned, &[c[SHORT], fed, c[CERTIFIED]]);
        assert_eq!(steps, [Step::Wait, Step::Wait, withdrawal], "{name}");
    }
    for kind in [ExitKind::Restart, ExitKind::Roll { publish: true }] {
        let mut planned = machine(kind);
        let steps = run(&mut planned, &[c[SHORT], c[RECORD]]);
        assert_eq!(steps, [Step::Wait, Step::StopFills], "{kind:?}");
    }
}

/// The machine a waiting step leaves after `input`: a clock reading holds the later of the two times; a draining
/// machine keeps a suffix snapshot not behind the one it holds and the coverage reading, and a certify's
/// acknowledgment in `Sealed` outside the confirm answers the certify requested last; a withdrawn transfer with no
/// outcome takes a refused or unknown write's outcome; `Sealed` takes [`Input::Unopened`] before the seal or the
/// confirm is issued. Every other input leaves the machine equal.
fn latched(before: &Planned, input: Input) -> Planned {
    let mut after = before.clone();
    let draining = matches!(
        before.state,
        State::Received | State::FillsStopped | State::Sealed
    );
    let sealed = before.state == State::Sealed;
    let failed = before.state == State::Withdrawn
        && matches!(before.kind, ExitKind::Transfer { .. })
        && before.retry.is_none();
    let transfers = matches!(before.kind, ExitKind::Transfer { .. });
    if draining && matches!(input, Input::Clock(_)) {
        after.writes = Writes::Open;
    }
    match input {
        Input::Clock(now) => after.now_us = before.now_us.max(now),
        Input::Writes(writes) if draining && transfers => after.writes = writes,
        Input::Follower(follower) if draining => after.follower = follower,
        Input::Suffix(position) if draining => {
            if !before.suffix.is_some_and(|seen| stale(position, seen)) {
                after.suffix = Some(position);
            }
        }
        Input::Coverage { acknowledgeable } if draining => after.acknowledgeable = acknowledgeable,
        Input::Limits(reading) if draining => after.limits = reading,
        Input::Certified(_) if sealed && !before.confirming => after.certifying = None,
        Input::Transfer(Transferred::Refused) if failed => {
            after.retry = Some(Restart::TransferRefused);
        }
        Input::Transfer(Transferred::Unknown) if failed => {
            after.retry = Some(Restart::TransferUnknown);
        }
        Input::Unopened if sealed && !before.seal_issued && !before.confirming => {
            after.unopened = true;
        }
        Input::Record(_)
        | Input::Published(_)
        | Input::Certified(_)
        | Input::Suffix(_)
        | Input::Coverage { .. }
        | Input::Writes(_)
        | Input::Follower(_)
        | Input::Transfer(_)
        | Input::Limits(_)
        | Input::Unopened => {}
    }
    after
}

#[test]
fn every_state_and_input_pair_takes_its_declared_step() {
    let mut broken = Vec::new();
    for (name, planned, codes) in rows() {
        assert_eq!(codes.len(), columns().len(), "{name}");
        for (column, (input, code)) in columns().into_iter().zip(codes.chars()).enumerate() {
            let mut after = planned.clone();
            let step = after.step(input);
            let expected = declared(code, planned.state(), input);
            if (step, after.state()) != expected {
                broken.push(format!(
                    "{name}, column {column}: {:?} gave {step:?} to {:?}",
                    expected,
                    after.state()
                ));
            }
            if code == 'w' && after != latched(&planned, input) {
                broken.push(format!(
                    "{name}, column {column}: the input changed the machine beyond its latch"
                ));
            }
        }
    }
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn each_failure_before_the_withdrawal_resumes_with_its_reason() {
    let c = columns();
    let certifying = to_certifying();
    let receipt_read = inputs(&[RECORD]);
    let prefixes: [&[Input]; 3] = [&[], &receipt_read, &certifying];
    for prefix in prefixes {
        let failures = [
            (c[LATE], Resume::Deadline),
            (c[OTHER], Resume::Store),
            (c[UNNAMED], Resume::Standby),
            (c[STRAYED], Resume::Cut),
            (Input::Certified(Certified::Store), Resume::Store),
        ];
        for (input, reason) in failures {
            let mut planned = machine(transfer());
            let mut steps = run(&mut planned, prefix);
            let before = planned.state();
            steps.push(planned.step(input));
            let last = *steps.last().unwrap();
            if before == State::Sealed || !matches!(input, Input::Certified(_)) {
                assert_eq!(last, Step::Resume(reason), "{before:?} {input:?}");
                assert_eq!(planned.state(), State::Resumed(reason));
            }
            assert!(
                !steps
                    .iter()
                    .any(|step| matches!(step, Step::Restart(_) | Step::Withdraw(_))),
                "{steps:?}"
            );
        }
    }
    let mut cut = machine(transfer());
    let _ = run(&mut cut, &receipt_read);
    assert_eq!(cut.step(c[TICK]), Step::Capture);
    assert_eq!(
        cut.step(Input::Published(Published::Refused)),
        Step::Resume(Resume::Cut)
    );
}

#[test]
fn no_input_resumes_a_withdrawn_exit() {
    for (name, planned, _) in rows() {
        if planned.state() != State::Withdrawn {
            continue;
        }
        for input in columns() {
            let mut after = planned.clone();
            let step = after.step(input);
            assert!(!matches!(step, Step::Resume(_)), "{name}: {input:?}");
            assert!(
                matches!(
                    after.state(),
                    State::Withdrawn | State::Transferred | State::Exited | State::Restarting(_)
                ),
                "{name}: {input:?}"
            );
        }
    }
}

/// Whether `trace`, of a machine of `kind` built by [`machine`], keeps the cut rule and
/// WITHDRAWN-EXITS-ONLY-TO-CLOSED. The oracle keeps the evidence the module documentation names: the checkpoint and
/// cut of the receipt and of the Publish that stopped mutations, the newest suffix snapshot under the staleness rule
/// of [`Input::Suffix`], the certify requested last until an acknowledgment answers it, the coverage latch from the
/// stop of mutations, and the clock. A record is admitted when it names the own tenure with room for the exit's
/// bumps and the required standby. The expected checkpoint and cut are those of an admitted acknowledged Publish
/// that names a checkpoint of the own session other than the receipt's; or those of the receipt when a restart's or
/// a publishing roll's Publish found no free slot, or when a roll without a Publish stopped mutations on a clock
/// reading; and in each case only when fills stopped on an admitted record. Mutations stopped on any other input
/// leave no expected checkpoint, and no withdrawal holds after that. A withdrawal holds only on the acknowledgment
/// that answers the certify requested last, over an admitted record that names the expected checkpoint and cut, and
/// the own suffix certified at that end or no suffix and the cut at that end, with a floor, the newest snapshot
/// settled at that end, no acknowledgeable coverage write and the deadline ahead, and with the exit's own [`Then`].
/// After a resume every step waits; after the withdrawal the steps are those of [`Planned::withdrawn`]'s rule.
fn withdrawal_follows_the_cut(kind: ExitKind, trace: &[(Input, Step)]) -> bool {
    let tenure = session();
    let admits = |record: &ShardRecord, limits: Option<Limits>| {
        let (bumps, standby) = match kind {
            ExitKind::Transfer { target } => {
                let named = record.standby == Some(target);
                (
                    2,
                    named && limits.is_none_or(|limits| fits(&limits, target)),
                )
            }
            ExitKind::Restart | ExitKind::Roll { .. } => (1, true),
        };
        record.shard == tenure.shard()
            && Target::of(record) == tenure.target()
            && record.attempts + bumps <= ATTEMPTS_MAX
            && standby
    };
    let mut limits = matches!(kind, ExitKind::Transfer { .. }).then(fit);
    let (mut filled, mut receipt, mut expected) = (false, None, None);
    let mut position: Option<Position> = None;
    let mut requested = None;
    let mut acknowledgeable = true;
    let (mut writes, mut strayed) = (Writes::Open, false);
    let mut follower = Follower::Out;
    let mut now = 0;
    let mut resumed = false;
    for (at, (input, step)) in trace.iter().enumerate() {
        if resumed {
            if *step != Step::Wait {
                return false;
            }
            continue;
        }
        let answered = match *input {
            Input::Clock(reading) => {
                now = now.max(reading);
                writes = Writes::Open;
                None
            }
            Input::Suffix(snapshot) => {
                if !position.is_some_and(|seen| stale(snapshot, seen)) {
                    position = Some(snapshot);
                }
                None
            }
            Input::Coverage {
                acknowledgeable: reading,
            } => {
                acknowledgeable = reading;
                None
            }
            Input::Writes(reading) => {
                writes = reading;
                strayed |= reading == Writes::Strayed;
                None
            }
            Input::Follower(reading) => {
                follower = reading;
                None
            }
            Input::Certified(_) => requested.take(),
            Input::Limits(reading) => {
                limits = reading;
                None
            }
            Input::Record(_) | Input::Published(_) | Input::Transfer(_) | Input::Unopened => None,
        };
        match (*step, *input) {
            (Step::StopFills, Input::Record(record)) => {
                filled = admits(&record, limits);
                receipt = record.checkpoint.map(|named| (named, record.cut));
            }
            (Step::StopMutations, stopped) => {
                acknowledgeable = true;
                expected = match (kind, stopped) {
                    _ if !filled => None,
                    (ExitKind::Roll { publish: false }, Input::Clock(_)) => receipt,
                    (ExitKind::Roll { publish: false }, _) => None,
                    (_, Input::Published(Published::Acknowledged(record)))
                        if admits(&record, limits) =>
                    {
                        (record.checkpoint)
                            .filter(|named| {
                                named.session == SESSION
                                    && Some(*named) != receipt.map(|(at, _)| at)
                            })
                            .map(|named| (named, record.cut))
                    }
                    (
                        ExitKind::Restart | ExitKind::Roll { publish: true },
                        Input::Published(Published::NoSlot),
                    ) => receipt,
                    _ => None,
                };
            }
            (Step::Certify { end }, _) => requested = Some(end),
            (Step::Resume(_), _) => resumed = true,
            (Step::Withdraw(then), input) => {
                let Input::Certified(Certified::Acknowledged { record, floor }) = input else {
                    return false;
                };
                let (Some(end), Some(snapshot), Some((checkpoint, cut))) =
                    (answered, position, expected)
                else {
                    return false;
                };
                let exit = match kind {
                    ExitKind::Transfer { target } => Then::Transfer { target },
                    ExitKind::Restart | ExitKind::Roll { .. } => Then::Restart,
                };
                let named = record.checkpoint == Some(checkpoint) && record.cut == cut;
                let suffixes = record.ancestry.as_slice();
                let covered = match suffixes.iter().find(|suffix| suffix.session == SESSION) {
                    Some(own) => own.certified == end,
                    None => suffixes.is_empty() && cut == end,
                };
                let settled = !snapshot.pending && snapshot.durable == end && snapshot.head == end;
                let written = match kind {
                    ExitKind::Transfer { .. } => writes == Writes::Ended && !strayed,
                    ExitKind::Restart | ExitKind::Roll { .. } => true,
                };
                return admits(&record, limits)
                    && then == exit
                    && named
                    && covered
                    && settled
                    && floor.is_some()
                    && !acknowledgeable
                    && written
                    && follower == Follower::Out
                    && now < DEADLINE
                    && closes(kind, &trace[at + 1..]);
            }
            _ => {}
        }
    }
    true
}

/// Whether the steps after a withdrawal end the exit as [`Planned::withdrawn`] states: a transfer exits on its
/// acknowledged write, and after a refused or unknown one keeps that outcome and restarts once on a record read naming
/// the own tenure or exits on one naming a later `(g, E)`; a restart or roll restarts once on the next clock reading;
/// every other step waits.
fn closes(kind: ExitKind, tail: &[(Input, Step)]) -> bool {
    let own = session().target();
    let mut failed = None;
    let mut ended = false;
    tail.iter().all(|(input, step)| {
        let expected = match (ended, kind, *input, failed) {
            (true, ..) => Step::Wait,
            (false, ExitKind::Transfer { .. }, Input::Transfer(outcome), None) => match outcome {
                Transferred::Acknowledged => Step::Exit,
                Transferred::Refused => {
                    failed = Some(Restart::TransferRefused);
                    Step::Wait
                }
                Transferred::Unknown => {
                    failed = Some(Restart::TransferUnknown);
                    Step::Wait
                }
            },
            (false, ExitKind::Transfer { .. }, Input::Record(record), Some(reason))
                if record.shard == session().shard() =>
            {
                let seen = Target::of(&record);
                if seen == own {
                    Step::Restart(reason)
                } else if (seen.generation, seen.attempts) > (own.generation, own.attempts) {
                    Step::Exit
                } else {
                    Step::Wait
                }
            }
            (false, ExitKind::Restart | ExitKind::Roll { .. }, Input::Clock(_), _) => {
                Step::Restart(Restart::Planned)
            }
            (false, ..) => Step::Wait,
        };
        ended |= expected != Step::Wait;
        *step == expected
    })
}

fn kinds() -> [ExitKind; 4] {
    [
        transfer(),
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ]
}

fn cut_record(kind: ExitKind, certified: u64) -> ShardRecord {
    match kind {
        ExitKind::Roll { publish: false } => receipt(certified),
        ExitKind::Transfer { .. } | ExitKind::Restart | ExitKind::Roll { publish: true } => {
            committed(certified)
        }
    }
}

fn to_sealed(kind: ExitKind) -> Vec<Input> {
    match kind {
        ExitKind::Roll { publish: false } => inputs(&[RECORD, TICK, TICK, CLEAR]),
        ExitKind::Transfer { .. } | ExitKind::Restart | ExitKind::Roll { publish: true } => {
            inputs(&[RECORD, TICK, PUBLISHED, TICK, CLEAR])
        }
    }
}

fn progress(kind: ExitKind) -> Vec<Input> {
    let certify = acknowledged(cut_record(kind, END));
    [&to_sealed(kind)[..], &[settled(END), written(), certify]].concat()
}

fn written() -> Input {
    Input::Writes(Writes::Ended)
}

fn moved_progress(kind: ExitKind) -> Vec<Input> {
    let first = acknowledged(cut_record(kind, END));
    let second = acknowledged(cut_record(kind, END + 1));
    let moves = [settled(END), settled(END + 1), first, written(), second];
    [&to_sealed(kind)[..], &moves].concat()
}

/// The progress of a drain whose suffix reads pending at the certified end when the first certify is acknowledged,
/// then settles one block later: the first acknowledgment answers the certify and waits, and the second certify's
/// acknowledgment withdraws.
fn pending_progress(kind: ExitKind) -> Vec<Input> {
    let first = acknowledged(cut_record(kind, END));
    let second = acknowledged(cut_record(kind, END + 1));
    let moves = [
        settled(END),
        suffix(true, END, END),
        first,
        settled(END + 1),
        written(),
        second,
    ];
    [&to_sealed(kind)[..], &moves].concat()
}

fn recertified(trace: &[(Input, Step)]) -> bool {
    let steps: Vec<Step> = trace
        .iter()
        .map(|(_, step)| *step)
        .filter(|step| matches!(step, Step::Certify { .. } | Step::Withdraw(_)))
        .collect();
    steps.windows(3).any(|window| {
        window[..2] == [Step::Certify { end: END }, Step::Certify { end: END + 1 }]
            && matches!(window[2], Step::Withdraw(_))
    })
}

/// The outcome of [`walks`] for one kind: the traces the oracle refuses, the count of walks that withdrew, of those
/// that withdrew after a second certify, and of those that withdrew and the oracle accepts.
struct Walked {
    broken: Vec<Trace>,
    withdrew: u32,
    again: u32,
    blessed: u32,
}

fn walks(kind: ExitKind) -> Walked {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let drawn: Vec<Input> = (columns().into_iter())
        .filter(|input| !matches!(input, Input::Clock(DEADLINE) | Input::Unopened))
        .collect();
    let scripts = [progress(kind), moved_progress(kind), pending_progress(kind)];
    let template = machine(kind);
    let (mut broken, mut withdrew, mut again, mut blessed) = (Vec::new(), 0, 0, 0);
    for walk in 0..10_000 {
        let script = &scripts[walk % scripts.len()];
        let mut planned = template.clone();
        let mut trace = Vec::with_capacity(32);
        let mut at = 0;
        for _ in 0..32 {
            let input = match next() % 2 {
                0 if at < script.len() => {
                    at += 1;
                    script[at - 1]
                }
                _ => drawn[(next() % drawn.len() as u64) as usize],
            };
            trace.push((input, planned.step(input)));
        }
        let reached = trace
            .iter()
            .any(|(_, step)| matches!(step, Step::Withdraw(_)));
        withdrew += u32::from(reached);
        again += u32::from(reached && recertified(&trace));
        if withdrawal_follows_the_cut(kind, &trace) {
            blessed += u32::from(reached);
        } else {
            broken.push(trace);
        }
    }
    Walked {
        broken,
        withdrew,
        again,
        blessed,
    }
}

#[test]
fn every_withdrawal_follows_the_publish_and_a_certify_at_the_head() {
    for kind in kinds() {
        let Walked {
            broken,
            withdrew,
            again,
            ..
        } = walks(kind);
        assert!(withdrew >= 1_000, "{kind:?}: {withdrew} walks withdrew");
        assert!(
            again >= 100,
            "{kind:?}: {again} walks withdrew after a second certify"
        );
        assert_eq!(broken.len(), 0, "{kind:?}: {:?}", broken.first());
    }
}

#[test]
fn control_transfer_before_certify_fails_the_cut_rule() {
    for kind in kinds() {
        let walked = with_plant(Plant::TransferBeforeCertify, || walks(kind));
        assert!(walked.withdrew > 0, "{kind:?}: no planted walk withdrew");
        assert_eq!(
            walked.blessed, 0,
            "HandoffCutIsExact: {} planted withdrawals passed for {kind:?}",
            walked.blessed
        );
    }
}

/// Each input paired with the step attributed to it; a forged trace pairs an input with a step the machine did not
/// return.
type Trace = Vec<(Input, Step)>;

/// The trace the machine returns over `progress(kind)`, which ends in a withdrawal, and named forged traces. Each
/// forged trace replaces the record fills stopped on, the Publish mutations stopped on, the acknowledgment or the
/// withdrawal step, inserts an input paired with [`Step::Wait`] or with a resume before the withdrawal, moves the
/// coverage reading ahead of the stop of mutations, or appends input-step pairs after the withdrawal, so that the
/// cut rule, the rule that every step after a resume waits, or WITHDRAWN-EXITS-ONLY-TO-CLOSED fails.
fn forged(kind: ExitKind) -> (Trace, Vec<(&'static str, Trace)>) {
    let mut planned = machine(kind);
    let trace: Trace = (progress(kind).into_iter())
        .map(|input| (input, planned.step(input)))
        .collect();
    let (ack, withdrawal) = *trace.last().unwrap();
    assert!(matches!(withdrawal, Step::Withdraw(_)), "{trace:?}");
    let Input::Certified(Certified::Acknowledged { record, .. }) = ack else {
        panic!("the progress ends in the certify's acknowledgment");
    };
    let before = &trace[..trace.len() - 1];
    let at = |extra: &[(Input, Step)], ack: Input| [before, extra, &[(ack, withdrawal)]].concat();
    let with = |changed: ShardRecord| at(&[], acknowledged(changed));
    let then = |step: (Input, Step)| [&trace[..], &[step]].concat();
    let other = match kind {
        ExitKind::Transfer { .. } => Then::Restart,
        ExitKind::Restart | ExitKind::Roll { .. } => Then::Transfer { target: target() },
    };
    let checkpoint = record.checkpoint.map(|named| NamedCheckpoint {
        capture: 9,
        ..named
    });
    let wait = |input: Input| (input, Step::Wait);
    let stop = (trace.iter())
        .position(|(_, step)| *step == Step::StopMutations)
        .unwrap();
    let swapped = |at: usize, input: Input, ack: Input| {
        let mut forged = trace.clone();
        forged[at].0 = input;
        *forged.last_mut().unwrap() = (ack, withdrawal);
        forged
    };
    let mut cases = vec![
        (
            "W1 no floor",
            at(
                &[],
                Input::Certified(Certified::Acknowledged {
                    record,
                    floor: None,
                }),
            ),
        ),
        ("W2 another cut", with(ShardRecord { cut: 1, ..record })),
        (
            "W2 another checkpoint",
            with(ShardRecord {
                checkpoint,
                ..record
            }),
        ),
        (
            "W3 own suffix below the end",
            with(cut_record(kind, END - 1)),
        ),
        (
            "W3 own suffix past the end",
            with(cut_record(kind, END + 1)),
        ),
        (
            "W3 pending at the certified end",
            at(&[wait(suffix(true, END, END))], ack),
        ),
        (
            "W3 head past the certified end",
            at(&[wait(suffix(true, END, END + 1))], ack),
        ),
        (
            "W3 settled past the certified end",
            at(&[wait(settled(END + 1))], ack),
        ),
        (
            "W3 only the head past the certified end",
            at(&[wait(suffix(false, END, END + 1))], ack),
        ),
        (
            "W3 only durable past the certified end",
            at(&[wait(suffix(false, END + 1, END))], ack),
        ),
        (
            "W3 no suffix and the cut below the end",
            with(ShardRecord {
                ancestry: Ancestry::default(),
                ..record
            }),
        ),
        (
            "W3 a settled snapshot below the newest head",
            at(&[wait(suffix(true, END, END + 1)), wait(settled(END))], ack),
        ),
        (
            "W3 a settled snapshot at the counters of a pending one",
            at(&[wait(suffix(true, END, END)), wait(settled(END))], ack),
        ),
        ("a consumed certify", at(&[wait(ack)], ack)),
        (
            "W4 an acknowledgeable coverage write",
            at(
                &[wait(Input::Coverage {
                    acknowledgeable: true,
                })],
                ack,
            ),
        ),
        (
            "W6 a passed deadline",
            at(&[wait(Input::Clock(DEADLINE))], ack),
        ),
        (
            "W6 a clock reading below a passed deadline",
            at(&[wait(Input::Clock(DEADLINE)), wait(Input::Clock(1))], ack),
        ),
        (
            "another tenure",
            with(ShardRecord {
                attempts: 2,
                ..record
            }),
        ),
        (
            "another shard",
            with(ShardRecord {
                shard: Shard::new(record.shard.get() + 1).unwrap(),
                ..record
            }),
        ),
        (
            "another owner",
            with(ShardRecord {
                owner: Host::new(8).unwrap(),
                ..record
            }),
        ),
        (
            "another generation",
            with(ShardRecord {
                generation: ShardGeneration::new(4).unwrap(),
                ..record
            }),
        ),
        (
            "a withdrawal after a resume",
            [
                before,
                &[
                    (Input::Clock(30), Step::Resume(Resume::Cut)),
                    (ack, withdrawal),
                ],
            ]
            .concat(),
        ),
        (
            "the other exit",
            [before, &[(ack, Step::Withdraw(other))]].concat(),
        ),
        (
            "a resume after the withdrawal",
            then((Input::Clock(30), Step::Resume(Resume::Cut))),
        ),
        ("a second withdrawal", then((ack, withdrawal))),
    ];
    let clear = (trace.iter())
        .position(|(input, _)| *input == columns()[CLEAR])
        .unwrap();
    let mut early = trace.clone();
    let reading = early.remove(clear);
    early.insert(stop, reading);
    cases.push(("W4 a coverage reading before the stop of mutations", early));
    let after = |tail: &[(Input, Step)]| [&trace[..], tail].concat();
    match kind {
        ExitKind::Transfer { .. } => {
            let outcome = |outcome: Transferred, step: Step| (Input::Transfer(outcome), step);
            let refused = outcome(Transferred::Refused, Step::Wait);
            let read = |attempts: u32, step: Step| {
                let read = ShardRecord {
                    attempts,
                    ..receipt(0)
                };
                (Input::Record(read), step)
            };
            let elsewhere = ShardRecord {
                shard: Shard::new(record.shard.get() + 1).unwrap(),
                ..receipt(0)
            };
            let stranger = ShardRecord {
                owner: Host::new(8).unwrap(),
                ..receipt(0)
            };
            let later = ShardRecord {
                generation: ShardGeneration::new(4).unwrap(),
                attempts: 0,
                ..receipt(0)
            };
            let restart = Step::Restart(Restart::TransferRefused);
            let exit = outcome(Transferred::Acknowledged, Step::Exit);
            cases.extend([
                (
                    "a target of fewer payload units at the acknowledgment",
                    at(&[wait(Input::Limits(Some(short())))], ack),
                ),
                ("a second exit", after(&[exit, exit])),
                (
                    "a restart on an acknowledged transfer",
                    after(&[outcome(Transferred::Acknowledged, restart)]),
                ),
                (
                    "an exit on a refused transfer",
                    after(&[outcome(Transferred::Refused, Step::Exit)]),
                ),
                (
                    "an exit on an unknown transfer",
                    after(&[outcome(Transferred::Unknown, Step::Exit)]),
                ),
                ("an exit on a second outcome", after(&[refused, exit])),
                (
                    "a restart on a record before any outcome",
                    after(&[read(1, restart)]),
                ),
                (
                    "an exit on the own tenure's record",
                    after(&[refused, read(1, Step::Exit)]),
                ),
                (
                    "a restart on a later tenure's record",
                    after(&[refused, read(2, restart)]),
                ),
                (
                    "an exit on an earlier tenure's record",
                    after(&[refused, read(0, Step::Exit)]),
                ),
                (
                    "a restart on another shard's record",
                    after(&[refused, (Input::Record(elsewhere), restart)]),
                ),
                (
                    "a restart on another owner's record",
                    after(&[refused, (Input::Record(stranger), restart)]),
                ),
                (
                    "an exit on another owner's record",
                    after(&[refused, (Input::Record(stranger), Step::Exit)]),
                ),
                (
                    "a wait on a later generation's record",
                    after(&[refused, (Input::Record(later), Step::Wait)]),
                ),
            ]);
        }
        ExitKind::Restart | ExitKind::Roll { .. } => {
            let restart = (Input::Clock(30), Step::Restart(Restart::Planned));
            cases.push(("a second restart", after(&[restart, restart])));
        }
    }
    cases.push((
        "fills stopped on a record of another tenure",
        swapped(
            0,
            Input::Record(ShardRecord {
                attempts: 2,
                ..receipt(0)
            }),
            ack,
        ),
    ));
    if let Input::Published(Published::Acknowledged(published)) = trace[stop].0 {
        let publish = |record: ShardRecord| Input::Published(Published::Acknowledged(record));
        let foreign = published.checkpoint.map(|named| NamedCheckpoint {
            session: PREDECESSOR,
            ..named
        });
        cases.extend([
            (
                "W2 a Publish record of another tenure",
                swapped(
                    stop,
                    publish(ShardRecord {
                        attempts: 2,
                        ..published
                    }),
                    ack,
                ),
            ),
            (
                "W2 a Publish naming another session's checkpoint",
                swapped(
                    stop,
                    publish(ShardRecord {
                        checkpoint: foreign,
                        ..published
                    }),
                    acknowledged(ShardRecord {
                        checkpoint: foreign,
                        ..record
                    }),
                ),
            ),
            (
                "W2 a Publish naming the receipt's checkpoint",
                swapped(stop, publish(receipt(0)), acknowledged(receipt(END))),
            ),
        ]);
    }
    if matches!(kind, ExitKind::Transfer { .. }) {
        let c = columns();
        let unread = before.iter().filter(|(input, _)| *input != c[WRITTEN]);
        let unread = unread.copied().chain([(ack, withdrawal)]).collect();
        cases.extend([
            ("W7 no reading", unread),
            ("W7 an open write", at(&[wait(c[WRITING])], ack)),
            ("W7 a reading of an earlier turn", at(&[wait(c[TICK])], ack)),
            (
                "W7 a write that strayed",
                at(&[wait(c[STRAYED]), wait(c[WRITTEN])], ack),
            ),
        ]);
        cases.push((
            "W5 no standby",
            with(ShardRecord {
                standby: None,
                ..record
            }),
        ));
        cases.push((
            "W5 a standby other than the target",
            with(ShardRecord {
                standby: Some(Host::new(8).unwrap()),
                ..record
            }),
        ));
    }
    (trace, cases)
}

/// The trace the machine returns over a drain whose checkpoint covers the whole log, which withdraws on a record
/// holding no suffix with the cut at the certified end, and that trace with the acknowledged record holding a
/// predecessor's suffix beside the same checkpoint and cut, which breaks W3 alone.
fn forged_whole_log(kind: ExitKind) -> (Trace, Trace) {
    let short = ShardRecord {
        ancestry: Ancestry::new(&[Suffix {
            end: END,
            ..own_suffix(0)
        }])
        .unwrap(),
        ..receipt(0)
    };
    let covering = |named: ShardRecord| ShardRecord {
        cut: END,
        ancestry: Ancestry::default(),
        ..named
    };
    let (whole, to_sealed) = match kind {
        ExitKind::Roll { publish: false } => {
            let whole = covering(receipt(0));
            let script = [&[Input::Record(whole)][..], &inputs(&[TICK, TICK, CLEAR])].concat();
            (whole, script)
        }
        ExitKind::Transfer { .. } | ExitKind::Restart | ExitKind::Roll { publish: true } => {
            let whole = covering(committed(0));
            let published = Input::Published(Published::Acknowledged(whole));
            let script = [
                &[Input::Record(short), Input::Clock(10), published][..],
                &inputs(&[TICK, CLEAR, WRITTEN]),
            ]
            .concat();
            (whole, script)
        }
    };
    let left = ShardRecord {
        ancestry: Ancestry::new(&[Suffix {
            session: PREDECESSOR,
            ..own_suffix(END)
        }])
        .unwrap(),
        ..whole
    };
    let mut planned = machine(kind);
    let trace: Trace = [&to_sealed[..], &[settled(END), acknowledged(whole)]]
        .concat()
        .into_iter()
        .map(|input| (input, planned.step(input)))
        .collect();
    let withdrawal = trace.last().unwrap().1;
    assert!(matches!(withdrawal, Step::Withdraw(_)), "{trace:?}");
    let mut forged = trace.clone();
    *forged.last_mut().unwrap() = (acknowledged(left), withdrawal);
    (trace, forged)
}

/// A trace whose mutations stop on `stopped` with no Publish of this drain, and which then withdraws on a record
/// naming the receipt's checkpoint and cut with the own suffix certified at the settled end.
fn skipped(kind: ExitKind, stopped: Input) -> Trace {
    let exit = match kind {
        ExitKind::Transfer { target } => Then::Transfer { target },
        ExitKind::Restart | ExitKind::Roll { .. } => Then::Restart,
    };
    let c = columns();
    vec![
        (c[RECORD], Step::StopFills),
        (stopped, Step::StopMutations),
        (c[CLEAR], Step::Wait),
        (c[WRITTEN], Step::Wait),
        (settled(END), Step::Certify { end: END }),
        (acknowledged(receipt(END)), Step::Withdraw(exit)),
    ]
}

#[test]
fn control_each_break_of_the_cut_fails_the_walk_oracle() {
    for kind in kinds() {
        let (trace, cases) = forged(kind);
        assert!(withdrawal_follows_the_cut(kind, &trace), "{kind:?}");
        let blessed: Vec<&str> = (cases.iter())
            .filter(|(_, forged)| withdrawal_follows_the_cut(kind, forged))
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(blessed, Vec::<&str>::new(), "HandoffCutIsExact: {kind:?}");
        let (whole, left) = forged_whole_log(kind);
        assert!(withdrawal_follows_the_cut(kind, &whole), "{kind:?}");
        assert!(
            !withdrawal_follows_the_cut(kind, &left),
            "HandoffCutIsExact: {kind:?}: a predecessor's suffix beside the whole-log cut"
        );
        let c = columns();
        let stops = [
            c[TICK],
            c[NO_SLOT],
            Input::Published(Published::Refused),
            Input::Published(Published::Store),
        ];
        for stopped in stops {
            let skips = matches!(
                (kind, stopped),
                (ExitKind::Roll { publish: false }, Input::Clock(_))
                    | (
                        ExitKind::Restart | ExitKind::Roll { publish: true },
                        Input::Published(Published::NoSlot)
                    )
            );
            assert_eq!(
                withdrawal_follows_the_cut(kind, &skipped(kind, stopped)),
                skips,
                "HandoffCutIsExact: {kind:?}: the receipt's checkpoint after {stopped:?}"
            );
        }
    }
}

fn classify(input: &Input) {
    match input {
        Input::Record(_)
        | Input::Published(_)
        | Input::Certified(_)
        | Input::Suffix(_)
        | Input::Coverage { acknowledgeable: _ }
        | Input::Writes(_)
        | Input::Follower(_)
        | Input::Transfer(_)
        | Input::Clock(_)
        | Input::Limits(_)
        | Input::Unopened => {}
    }
}

/// Runs a transfer through `turns` turns of a driver that performs each step and feeds every completion, with
/// `blockers` device commands outstanding throughout, and returns the withdrawal if one comes and the state the
/// machine ends in.
fn drive(blockers: Option<u32>, turns: u64) -> (Option<Step>, State) {
    BLOCKERS.with(|cell| cell.set(blockers));
    let c = columns();
    let mut planned = machine(transfer());
    let mut completions = vec![c[RECORD]];
    let mut withdrawal = None;
    'turns: for turn in 1..=turns {
        let mut fed = vec![Input::Clock(turn), c[CLEAR], c[SETTLED], c[WRITTEN]];
        fed.append(&mut completions);
        for input in fed {
            classify(&input);
            match planned.step(input) {
                Step::Capture => completions.push(c[PUBLISHED]),
                Step::Certify { end } => completions.push(acknowledged(committed(end))),
                step @ Step::Withdraw(_) => {
                    withdrawal = Some(step);
                    break 'turns;
                }
                _ => {}
            }
        }
    }
    BLOCKERS.with(|cell| cell.set(None));
    (withdrawal, planned.state())
}

#[test]
fn an_unrelated_device_read_leaves_the_transfer_reachable() {
    let transfer = (
        Some(Step::Withdraw(Then::Transfer { target: target() })),
        State::Withdrawn,
    );
    assert_eq!(drive(Some(1), 100), transfer);
    for count in [None, Some(0)] {
        let idle = with_plant(Plant::WaitOnBlockers, || drive(count, 100));
        assert_eq!(
            idle, transfer,
            "the planted wait needs a blocker: {count:?}"
        );
    }
}

/// The planted machine holds the certify's acknowledgment while a device command is outstanding, so it stays in
/// `Sealed` with no withdrawal and no resume until the deadline.
#[test]
fn control_a_wait_on_blockers_never_reaches_the_transfer() {
    let held = with_plant(Plant::WaitOnBlockers, || drive(Some(1), DEADLINE - 1));
    assert_eq!(
        held,
        (None, State::Sealed),
        "takeover R11: the planted wait reached the transfer or resumed"
    );
}

#[test]
fn the_deadline_bound_refuses_zero_and_caps_a_longer_request() {
    assert_eq!(Deadline::new(0), Err(DeadlineError::Zero));
    let cap = Deadline::new(500).unwrap();
    assert_eq!(cap.of(NonZeroU32::new(900)), 500);
    assert_eq!(cap.of(NonZeroU32::new(200)), 200);
    assert_eq!(cap.of(None), 500, "a roll takes the cap");
    let mut late = machine(transfer());
    let _ = run(&mut late, &inputs(&[RECORD]));
    assert_eq!(
        late.step(Input::Clock(DEADLINE + 1)),
        Step::Resume(Resume::Deadline)
    );
    let received = 2_000;
    let tenure = session();
    let shorter = request(Kind::Transfer { target: target() }, 200, &tenure);
    let longer = request(Kind::Transfer { target: target() }, 900, &tenure);
    let requested = |request| Planned::requested(request, &tenure, received, cap).unwrap();
    let machines = [
        (requested(&shorter), 200),
        (requested(&longer), 500),
        (Planned::roll(true, &tenure, received, cap), 500),
    ];
    for (mut planned, expires) in machines {
        let _ = run(&mut planned, &inputs(&[STATED, RECORD]));
        assert_eq!(
            planned.step(Input::Clock(received + expires - 1)),
            Step::Capture,
            "live until {expires}"
        );
        assert_eq!(
            planned.step(Input::Clock(received + expires)),
            Step::Resume(Resume::Deadline)
        );
    }
}

#[test]
fn a_request_naming_another_tenure_starts_no_exit() {
    let tenure = session();
    let own = request(Kind::Restart, 200, &tenure);
    assert!(Planned::requested(&own, &tenure, 0, deadline()).is_ok());
    let named = *own.request();
    let others = [
        (
            "shard",
            PlannedRequest {
                shard: Shard::new(named.shard.get() + 1).unwrap(),
                ..named
            },
        ),
        (
            "generation",
            PlannedRequest {
                generation: ShardGeneration::new(named.generation.get() + 1).unwrap(),
                ..named
            },
        ),
        (
            "owner",
            PlannedRequest {
                owner: Host::new(named.owner.get() + 1).unwrap(),
                ..named
            },
        ),
        (
            "an earlier E",
            PlannedRequest {
                attempts: named.attempts - 1,
                ..named
            },
        ),
        (
            "a later E",
            PlannedRequest {
                attempts: named.attempts + 1,
                ..named
            },
        ),
    ];
    for (field, other) in others {
        assert_eq!(
            Planned::requested(&sealed(other), &tenure, 0, deadline()),
            Err(StartError::Tenure),
            "{field}"
        );
    }
    assert_eq!(
        Planned::requested(&own, &successor(), 0, deadline()),
        Err(StartError::Tenure),
        "the host's next tenure"
    );
}

#[test]
fn each_precondition_false_alone_resumes_with_its_reason() {
    let good = committed(END);
    let floorless = Input::Certified(Certified::Acknowledged {
        record: good,
        floor: None,
    });
    let with = |change: &dyn Fn(&mut ShardRecord)| {
        let mut record = good;
        change(&mut record);
        acknowledged(record)
    };
    let receipt_named = with(&|record| record.checkpoint = Some(receipt_checkpoint()));
    let other_checkpoint = with(&|record| {
        record.checkpoint = Some(NamedCheckpoint {
            capture: 4,
            ..published_checkpoint()
        });
    });
    let other_cut = with(&|record| record.cut = 1);
    let other_standby = with(&|record| record.standby = Some(Host::new(8).unwrap()));
    let c = columns();
    let cases: [(&str, Vec<Input>, Resume); 11] = [
        ("W1 floor", vec![floorless], Resume::Cut),
        ("W2 receipt checkpoint", vec![receipt_named], Resume::Cut),
        ("W2 other checkpoint", vec![other_checkpoint], Resume::Cut),
        ("W2 other cut", vec![other_cut], Resume::Cut),
        (
            "W3 certified end",
            vec![acknowledged(committed(END - 1))],
            Resume::Cut,
        ),
        (
            "W4 coverage",
            vec![c[OPEN], acknowledged(good)],
            Resume::Cut,
        ),
        ("W5 standby", vec![other_standby], Resume::Standby),
        (
            "W6 deadline",
            vec![c[LATE], acknowledged(good)],
            Resume::Deadline,
        ),
        (
            "W7 open write",
            vec![c[WRITING], acknowledged(good)],
            Resume::Cut,
        ),
        (
            "W7 earlier turn",
            vec![c[TICK], acknowledged(good)],
            Resume::Cut,
        ),
        ("W7 strayed write", vec![c[STRAYED]], Resume::Cut),
    ];
    for (name, inputs, reason) in cases {
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &to_certifying());
        let steps = run(&mut planned, &inputs);
        assert!(steps.contains(&Step::Resume(reason)), "{name}: {steps:?}");
        let withdrew = steps.iter().any(|step| matches!(step, Step::Withdraw(_)));
        assert!(!withdrew, "{name}");
        assert_eq!(planned.state(), State::Resumed(reason), "{name}");
    }
    let mut passing = machine(transfer());
    let _ = run(&mut passing, &to_certifying());
    assert!(matches!(
        passing.step(acknowledged(good)),
        Step::Withdraw(_)
    ));
}

/// A transfer by [`successor`]'s tenure over records that hold the suffix of the earlier attempt of the same
/// generation, certified at the certify's end: W3 reads the own suffix alone, so the record withdraws when the own
/// suffix is certified at that end and resumes `cut` when it is certified past it or absent.
#[test]
fn a_predecessor_suffix_at_the_certified_end_leaves_w3_to_the_own_suffix() {
    let later = NamedCheckpoint {
        session: LATER_SESSION,
        capture: 0,
        ..receipt_checkpoint()
    };
    let own = |certified| Suffix {
        session: LATER_SESSION,
        start: END,
        certified,
        end: 64,
    };
    let at = |suffixes: &[Suffix]| ShardRecord {
        checkpoint: Some(later),
        ancestry: Ancestry::new(suffixes).unwrap(),
        ..predecessor_only()
    };
    let cases = [
        ("own suffix at the end", at(&[loaded(), own(END)]), None),
        (
            "own suffix past the end",
            at(&[loaded(), own(END + 1)]),
            Some(Resume::Cut),
        ),
        ("no own suffix", at(&[loaded()]), Some(Resume::Cut)),
    ];
    for (name, record, resumes) in cases {
        assert_eq!(ShardRecord::decode(&record.encode()), Ok(record), "{name}");
        let mut planned = started(transfer(), &successor(), 0, deadline());
        let script = [
            Input::Record(predecessor_only()),
            Input::Clock(10),
            Input::Published(Published::Acknowledged(at(&[loaded(), own(END)]))),
            Input::Clock(10),
            Input::Coverage {
                acknowledgeable: false,
            },
            written(),
            settled(END),
        ];
        let steps = run(&mut planned, &script);
        assert_eq!(
            steps.last(),
            Some(&Step::Certify { end: END }),
            "{name}: {steps:?}"
        );
        let expected = resumes.map_or(
            Step::Withdraw(Then::Transfer { target: target() }),
            Step::Resume,
        );
        assert_eq!(planned.step(acknowledged(record)), expected, "{name}");
    }
}

#[test]
fn each_cut_check_false_alone_resumes_a_restart_or_roll() {
    let kinds = [
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ];
    for kind in kinds {
        let good = cut_record(kind, END);
        let floorless = Input::Certified(Certified::Acknowledged {
            record: good,
            floor: None,
        });
        let other_checkpoint = acknowledged(ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                capture: 4,
                ..published_checkpoint()
            }),
            ..good
        });
        let mut cases = vec![
            ("W1 floor", floorless),
            ("W2 checkpoint", other_checkpoint),
            ("W3 certified end", acknowledged(cut_record(kind, END - 1))),
        ];
        if kind != (ExitKind::Roll { publish: false }) {
            cases.push(("W2 receipt checkpoint", acknowledged(receipt(END))));
        }
        let sealed = [&to_sealed(kind)[..], &[settled(END)]].concat();
        for (name, certify) in cases {
            let mut planned = machine(kind);
            let steps = run(&mut planned, &sealed);
            assert_eq!(steps.last(), Some(&Step::Certify { end: END }), "{kind:?}");
            assert_eq!(
                planned.step(certify),
                Step::Resume(Resume::Cut),
                "{kind:?} {name}"
            );
        }
        let open = [&to_sealed(kind)[..], &inputs(&[OPEN]), &[settled(END)]].concat();
        let mut coverage = machine(kind);
        let _ = run(&mut coverage, &open);
        assert_eq!(
            coverage.step(acknowledged(good)),
            Step::Resume(Resume::Cut),
            "{kind:?} W4"
        );
        let mut passing = machine(kind);
        let _ = run(&mut passing, &sealed);
        assert_eq!(
            passing.step(acknowledged(good)),
            Step::Withdraw(Then::Restart)
        );
    }
}

#[test]
fn the_own_session_suffix_decides_w3_among_several() {
    let tenure = session_at(3, 1);
    assert_eq!(tenure.get(), LATER_SESSION);
    let at = |certified| {
        let earlier = Suffix {
            session: SESSION,
            start: 0,
            certified: 1,
            end: 2,
        };
        let own = Suffix {
            session: LATER_SESSION,
            start: 2,
            certified,
            end: 64,
        };
        ShardRecord {
            attempts: 2,
            ancestry: Ancestry::new(&[earlier, own]).unwrap(),
            ..receipt(0)
        }
    };
    assert_eq!(ShardRecord::decode(&at(2).encode()), Ok(at(2)));
    assert_eq!(at(END).succeeds(&at(2)), Ok(()));
    for (certified, expected) in [
        (END, Step::Withdraw(Then::Restart)),
        (END - 1, Step::Resume(Resume::Cut)),
    ] {
        let mut planned = Planned::roll(false, &tenure, 0, deadline());
        let script = [
            &[Input::Record(at(2))][..],
            &inputs(&[TICK, TICK, CLEAR, SETTLED]),
        ]
        .concat();
        let steps = run(&mut planned, &script);
        assert_eq!(steps.last(), Some(&Step::Certify { end: END }));
        assert_eq!(planned.step(acknowledged(at(certified))), expected);
    }
}

#[test]
fn a_coverage_reading_before_the_stop_of_mutations_clears_nothing() {
    let no_reading = inputs(&[RECORD, TICK, PUBLISHED, TICK, SETTLED]);
    let before_stop = inputs(&[RECORD, CLEAR, TICK, PUBLISHED, TICK, SETTLED]);
    for prefix in [no_reading, before_stop] {
        let mut planned = machine(transfer());
        let steps = run(&mut planned, &prefix);
        assert_eq!(steps.last(), Some(&Step::Certify { end: END }), "{steps:?}");
        assert_eq!(
            planned.step(acknowledged(committed(END))),
            Step::Resume(Resume::Cut)
        );
    }
}

#[test]
fn a_drain_without_a_publish_needs_the_receipts_checkpoint() {
    let unnamed = ShardRecord {
        checkpoint: None,
        ..receipt(END)
    };
    let entries = [
        (
            ExitKind::Roll { publish: false },
            inputs(&[RECORD, TICK, TICK, CLEAR, SETTLED]),
        ),
        (
            ExitKind::Restart,
            inputs(&[RECORD, TICK, NO_SLOT, TICK, CLEAR, SETTLED]),
        ),
    ];
    for (kind, prefix) in entries {
        let mut planned = machine(kind);
        let steps = run(&mut planned, &prefix);
        assert_eq!(steps.last(), Some(&Step::Certify { end: END }), "{kind:?}");
        for record in [unnamed, committed(END)] {
            assert_eq!(
                planned.clone().step(acknowledged(record)),
                Step::Resume(Resume::Cut),
                "{kind:?}"
            );
        }
        assert_eq!(
            planned.step(acknowledged(receipt(END))),
            Step::Withdraw(Then::Restart)
        );
    }
}

#[test]
fn a_checkpoint_covering_the_whole_log_withdraws_with_no_own_suffix() {
    let short = ShardRecord {
        ancestry: Ancestry::new(&[Suffix {
            end: END,
            ..own_suffix(0)
        }])
        .unwrap(),
        ..receipt(0)
    };
    let whole = ShardRecord {
        cut: END,
        ancestry: Ancestry::default(),
        ..committed(0)
    };
    assert_eq!(whole.succeeds(&short), Ok(()));
    for (head, expected) in [
        (END, Step::Withdraw(Then::Transfer { target: target() })),
        (END + 1, Step::Resume(Resume::Cut)),
    ] {
        let mut planned = machine(transfer());
        let script = [
            Input::Record(short),
            Input::Clock(10),
            Input::Published(Published::Acknowledged(whole)),
            Input::Clock(10),
            Input::Coverage {
                acknowledgeable: false,
            },
            written(),
            settled(head),
        ];
        let steps = run(&mut planned, &script);
        assert_eq!(steps.last(), Some(&Step::Certify { end: head }));
        assert_eq!(planned.step(acknowledged(whole)), expected);
    }
    let previous = ShardRecord {
        cut: END,
        ancestry: Ancestry::default(),
        ..receipt(0)
    };
    assert_eq!(ShardRecord::decode(&previous.encode()), Ok(previous));
    for (head, expected) in [
        (END, Step::Withdraw(Then::Restart)),
        (END + 1, Step::Resume(Resume::Cut)),
    ] {
        let mut roll = machine(ExitKind::Roll { publish: false });
        let script = [
            &[Input::Record(previous)][..],
            &inputs(&[TICK, TICK, CLEAR]),
            &[settled(head)],
        ]
        .concat();
        let _ = run(&mut roll, &script);
        assert_eq!(roll.step(acknowledged(previous)), expected);
    }
}

#[test]
fn a_block_after_the_certified_end_certifies_again() {
    let c = columns();
    let mut moved = machine(transfer());
    let _ = run(&mut moved, &to_certifying());
    assert_eq!(moved.step(c[MOVED]), Step::Wait);
    assert_eq!(
        moved.step(acknowledged(committed(END))),
        Step::Certify { end: END + 1 },
        "a settled position past the end certifies at once"
    );
    assert!(matches!(
        moved.step(acknowledged(committed(END + 1))),
        Step::Withdraw(_)
    ));
    let mut pending = machine(transfer());
    let _ = run(&mut pending, &to_certifying());
    assert_eq!(pending.step(suffix(true, END, END)), Step::Wait);
    assert_eq!(pending.step(acknowledged(committed(END))), Step::Wait);
    assert_eq!(pending.step(c[MOVED]), Step::Certify { end: END + 1 });
    assert!(matches!(
        pending.step(acknowledged(committed(END + 1))),
        Step::Withdraw(_)
    ));
}

#[test]
fn a_snapshot_behind_the_newest_one_is_kept_out() {
    let c = columns();
    let cases = [
        (
            "lower durable",
            vec![c[MOVED], settled(END)],
            Step::Certify { end: END + 1 },
        ),
        (
            "lower head",
            vec![suffix(true, END, END + 1), settled(END)],
            Step::Wait,
        ),
        (
            "lower durable at the head",
            vec![suffix(false, END - 1, END)],
            Step::Withdraw(Then::Transfer { target: target() }),
        ),
        (
            "settled after pending",
            vec![suffix(true, END, END), settled(END)],
            Step::Wait,
        ),
    ];
    for (name, snapshots, expected) in cases {
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &to_certifying());
        let steps = run(&mut planned, &snapshots);
        assert!(steps.iter().all(|step| *step == Step::Wait), "{name}");
        assert_eq!(
            planned.step(acknowledged(committed(END))),
            expected,
            "{name}"
        );
        assert_ne!(planned.state(), State::Resumed(Resume::Cut), "{name}");
    }
}

#[test]
fn a_position_behind_its_head_waits_to_certify() {
    let mut planned = machine(transfer());
    let _ = run(&mut planned, &to_certifying()[..5]);
    assert_eq!(planned.step(suffix(false, END - 1, END)), Step::Wait);
    assert_eq!(planned.step(settled(END)), Step::Certify { end: END });
}

#[test]
fn publish_and_certify_acknowledgments_check_their_record() {
    let c = columns();
    let capture = |record: ShardRecord| {
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &inputs(&[RECORD, TICK]));
        planned.step(Input::Published(Published::Acknowledged(record)))
    };
    let foreign = NamedCheckpoint {
        session: PREDECESSOR,
        ..published_checkpoint()
    };
    let publishes = [
        (
            ShardRecord {
                checkpoint: None,
                ..committed(0)
            },
            Resume::Cut,
        ),
        (receipt(0), Resume::Cut),
        (
            ShardRecord {
                checkpoint: Some(foreign),
                ..committed(0)
            },
            Resume::Cut,
        ),
        (
            ShardRecord {
                attempts: 2,
                ..committed(0)
            },
            Resume::Store,
        ),
        (
            ShardRecord {
                standby: None,
                ..committed(0)
            },
            Resume::Standby,
        ),
    ];
    for (record, reason) in publishes {
        assert_eq!(capture(record), Step::Resume(reason), "{record:?}");
    }
    assert_eq!(capture(committed(0)), Step::StopMutations);
    let replaced = ShardRecord {
        standby: Some(Host::new(8).unwrap()),
        ..committed(END)
    };
    let foreign_tenure = ShardRecord {
        attempts: 2,
        ..committed(END)
    };
    let certifies = [
        (vec![], foreign_tenure, Resume::Store),
        (vec![c[MOVED]], replaced, Resume::Standby),
        (vec![c[OPEN]], replaced, Resume::Standby),
    ];
    for (before, record, reason) in certifies {
        let mut planned = machine(transfer());
        let _ = run(&mut planned, &[&to_certifying()[..], &before].concat());
        assert_eq!(planned.step(acknowledged(record)), Step::Resume(reason));
        assert_eq!(planned.state(), State::Resumed(reason));
    }
}

#[test]
fn a_record_of_another_tenure_resumes_or_decides_by_its_tenure() {
    let own = receipt(0);
    let bare = ShardRecord {
        ancestry: Ancestry::default(),
        ..own
    };
    let variants = [
        (
            ShardRecord {
                shard: Shard::new(own.shard.get() + 1).unwrap(),
                ..own
            },
            Step::Wait,
        ),
        (
            ShardRecord {
                generation: ShardGeneration::new(4).unwrap(),
                ..bare
            },
            Step::Exit,
        ),
        (
            ShardRecord {
                generation: ShardGeneration::new(4).unwrap(),
                attempts: 0,
                standby: None,
                ..bare
            },
            Step::Exit,
        ),
        (
            ShardRecord {
                generation: ShardGeneration::new(2).unwrap(),
                ..bare
            },
            Step::Wait,
        ),
        (
            ShardRecord {
                generation: ShardGeneration::new(2).unwrap(),
                attempts: 5,
                ..bare
            },
            Step::Wait,
        ),
        (
            ShardRecord {
                owner: target(),
                standby: Some(own.owner),
                ..own
            },
            Step::Wait,
        ),
        (ShardRecord { attempts: 2, ..own }, Step::Exit),
    ];
    let unreadable: Vec<_> = (variants.iter())
        .filter(|(record, _)| ShardRecord::decode(&record.encode()) != Ok(*record))
        .map(|(record, _)| (record.generation.get(), record.attempts, record.owner))
        .collect();
    assert_eq!(
        unreadable,
        Vec::new(),
        "each variant is a record a read returns"
    );
    for (outcome, reason) in [
        (TRANSFER_REFUSED, Restart::TransferRefused),
        (TRANSFER_UNKNOWN, Restart::TransferUnknown),
    ] {
        let mut failed = machine(transfer());
        let _ = run(
            &mut failed,
            &[&to_certifying()[..], &inputs(&[CERTIFIED, outcome])].concat(),
        );
        assert_eq!(failed.state(), State::Withdrawn);
        for (record, after_failure) in variants {
            let mut fresh = machine(transfer());
            assert_eq!(
                fresh.step(Input::Record(record)),
                Step::Resume(Resume::Store)
            );
            let mut withdrawn = failed.clone();
            assert_eq!(
                withdrawn.step(Input::Record(record)),
                after_failure,
                "{record:?}"
            );
            if after_failure == Step::Wait {
                assert_eq!(withdrawn.state(), State::Withdrawn);
                assert_eq!(withdrawn.step(Input::Record(own)), Step::Restart(reason));
            } else {
                assert_eq!(withdrawn.state(), State::Exited);
            }
        }
    }
}

#[test]
fn a_transfer_outcome_ends_in_one_exit_or_one_restart() {
    let c = columns();
    let mut withdrawn = machine(transfer());
    let _ = run(&mut withdrawn, &to_certifying());
    assert!(matches!(withdrawn.step(c[CERTIFIED]), Step::Withdraw(_)));
    let mut acknowledged = withdrawn.clone();
    assert_eq!(acknowledged.step(c[TRANSFERRED]), Step::Exit);
    assert_eq!(acknowledged.state(), State::Transferred);
    let target_named = ShardRecord {
        owner: target(),
        attempts: 2,
        standby: None,
        ..committed(END)
    };
    assert_eq!(
        ShardRecord::decode(&target_named.encode()),
        Ok(target_named)
    );
    let (overtaken, exited) = (ExitStatus::Overtaken, ExitStatus::Exited);
    assert_eq!(acknowledged.status(), exited);
    for (outcome, later, reason, status) in [
        (
            TRANSFER_REFUSED,
            TRANSFER_UNKNOWN,
            Restart::TransferRefused,
            overtaken,
        ),
        (
            TRANSFER_UNKNOWN,
            TRANSFER_REFUSED,
            Restart::TransferUnknown,
            exited,
        ),
    ] {
        let mut other = withdrawn.clone();
        assert_eq!(other.step(c[outcome]), Step::Wait);
        for late in [c[TRANSFERRED], c[later]] {
            assert_eq!(other.step(late), Step::Wait, "one outcome");
        }
        let mut own = other.clone();
        assert_eq!(other.step(Input::Record(target_named)), Step::Exit);
        assert_eq!(other.state(), State::Exited);
        assert_eq!(other.status(), status, "{reason:?}");
        assert_eq!(own.step(c[RECORD]), Step::Restart(reason));
        assert_eq!(own.step(c[RECORD]), Step::Wait, "one restart");
    }
}

#[test]
fn the_attempt_budget_bounds_each_exit() {
    let cases = [
        (transfer(), ATTEMPTS_MAX - 2, true),
        (transfer(), ATTEMPTS_MAX - 1, false),
        (ExitKind::Restart, ATTEMPTS_MAX - 1, true),
        (ExitKind::Restart, ATTEMPTS_MAX, false),
        (ExitKind::Roll { publish: true }, ATTEMPTS_MAX - 1, true),
        (ExitKind::Roll { publish: false }, ATTEMPTS_MAX, false),
    ];
    for (kind, attempts, admitted) in cases {
        let tenure = session_at(3, attempts - 1);
        assert_eq!(tenure.target().attempts, attempts);
        let mut planned = started(kind, &tenure, 0, deadline());
        let step = planned.step(Input::Record(ShardRecord {
            attempts,
            ..receipt(0)
        }));
        let expected = match admitted {
            true => Step::StopFills,
            false => Step::Resume(Resume::Store),
        };
        assert_eq!(step, expected, "{kind:?} at E = {attempts}");
    }
}

#[test]
fn a_roll_or_restart_runs_its_steps_in_order_and_restarts_once() {
    let restart_steps = |publish: bool| {
        let mut steps = vec![Step::StopFills];
        if publish {
            steps.push(Step::Capture);
        }
        steps.extend([
            Step::StopMutations,
            Step::Seal,
            Step::Certify { end: END },
            Step::Withdraw(Then::Restart),
            Step::Restart(Restart::Planned),
        ]);
        steps
    };
    let previous = [acknowledged(receipt(END))];
    let no_slot = [
        &inputs(&[RECORD, TICK, NO_SLOT, TICK, CLEAR, SETTLED])[..],
        &previous,
    ]
    .concat();
    let traces = [
        (ExitKind::Restart, progress(ExitKind::Restart), true),
        (
            ExitKind::Roll { publish: true },
            progress(ExitKind::Roll { publish: true }),
            true,
        ),
        (
            ExitKind::Roll { publish: false },
            progress(ExitKind::Roll { publish: false }),
            false,
        ),
        (ExitKind::Roll { publish: true }, no_slot, true),
    ];
    let c = columns();
    for (kind, script, publish) in traces {
        let mut planned = machine(kind);
        let mut steps = run(&mut planned, &[&script[..], &[c[TICK], c[TICK]]].concat());
        assert_eq!(steps.pop(), Some(Step::Wait), "{kind:?}: one restart");
        steps.retain(|step| *step != Step::Wait);
        assert_eq!(steps, restart_steps(publish), "{kind:?}");
    }
    for kind in [
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ] {
        let mut script = progress(kind);
        let Some(Input::Certified(Certified::Acknowledged { record, floor })) = script.pop() else {
            panic!("the progress ends in the certify");
        };
        let lost = Input::Certified(Certified::Acknowledged {
            record: ShardRecord {
                standby: None,
                ..record
            },
            floor,
        });
        let mut planned = machine(kind);
        let steps = run(&mut planned, &[&script[..], &[lost]].concat());
        assert_eq!(
            steps.last(),
            Some(&Step::Withdraw(Then::Restart)),
            "{kind:?}: a certify acknowledged over a record that lost its standby"
        );
    }
    let mut unnamed = machine(ExitKind::Roll { publish: true });
    assert_eq!(unnamed.step(c[UNNAMED]), Step::StopFills);
    let mut transfer = machine(transfer());
    let _ = run(&mut transfer, &inputs(&[RECORD, TICK]));
    assert_eq!(
        transfer.step(c[NO_SLOT]),
        Step::Resume(Resume::Cut),
        "a transfer with no free slot resumes"
    );
}

#[test]
fn the_status_follows_the_state() {
    let statuses = [
        ("received", ExitStatus::Received),
        ("fills stopped", ExitStatus::Draining),
        ("capturing", ExitStatus::Draining),
        ("capturing a restart", ExitStatus::Draining),
        ("roll without a slot", ExitStatus::Draining),
        ("sealed", ExitStatus::Draining),
        ("sealed and closed", ExitStatus::Draining),
        ("certifying", ExitStatus::Draining),
        ("certifying a restart", ExitStatus::Draining),
        ("withdrawn", ExitStatus::Withdrawn),
        ("refused", ExitStatus::Withdrawn),
        ("restart withdrawn", ExitStatus::Withdrawn),
        ("transferred", ExitStatus::Exited),
        ("exited", ExitStatus::Overtaken),
        ("resumed", ExitStatus::Resumed(Resume::Standby)),
        ("restarting", ExitStatus::Restarting(Restart::Planned)),
        ("received with a short target", ExitStatus::Received),
        ("certifying with a short target", ExitStatus::Draining),
    ];
    let rows = rows();
    assert_eq!(rows.len(), statuses.len());
    for ((name, planned, _), (expected_name, status)) in rows.into_iter().zip(statuses) {
        assert_eq!(name, expected_name);
        assert_eq!(planned.status(), status, "{name}");
    }
    let c = columns();
    let mut refused = machine(transfer());
    let _ = run(
        &mut refused,
        &[
            &to_certifying()[..],
            &inputs(&[CERTIFIED, TRANSFER_REFUSED, RECORD]),
        ]
        .concat(),
    );
    assert_eq!(
        refused.status(),
        ExitStatus::Restarting(Restart::TransferRefused)
    );
    let mut cut = machine(transfer());
    let _ = run(
        &mut cut,
        &[&to_certifying()[..], &[c[OPEN], c[CERTIFIED]]].concat(),
    );
    assert_eq!(cut.status(), ExitStatus::Resumed(Resume::Cut));
    let request = Kind::Transfer { target: target() };
    assert_eq!(ExitKind::from(request), transfer());
    assert_eq!(ExitKind::from(Kind::Restart), ExitKind::Restart);
    assert_eq!(machine(ExitKind::Restart).kind(), ExitKind::Restart);
    assert_eq!(machine(transfer()).kind(), transfer());
}

#[test]
fn the_fixtures_are_records_the_store_accepts() {
    let tenure = session();
    assert_eq!(tenure.get(), SESSION);
    assert_eq!(tenure.target(), Target::of(&receipt(0)));
    assert_eq!(tenure.shard(), receipt(0).shard);
    for fixture in [receipt(0), committed(0), committed(END), receipt(END)] {
        assert_eq!(ShardRecord::decode(&fixture.encode()), Ok(fixture));
    }
    assert_eq!(committed(0).succeeds(&receipt(0)), Ok(()));
    assert_eq!(committed(END).succeeds(&committed(0)), Ok(()));
    assert_eq!(committed(END + 1).succeeds(&committed(END)), Ok(()));
    assert_eq!(receipt(END).succeeds(&receipt(0)), Ok(()));
    assert_eq!(receipt(END + 1).succeeds(&receipt(END)), Ok(()));
    let later = successor();
    assert_eq!(later.get(), LATER_SESSION);
    assert_eq!(later.target(), Target::of(&predecessor_only()));
    assert_eq!(later.shard(), predecessor_only().shard);
    for fixture in [predecessor_only(), opened()] {
        assert_eq!(ShardRecord::decode(&fixture.encode()), Ok(fixture));
    }
    assert_eq!(predecessor_only().succeeds(&predecessor_only()), Ok(()));
    assert_eq!(opened().succeeds(&predecessor_only()), Ok(()));
}

fn successor() -> Session {
    session_at(3, 1)
}

fn loaded() -> Suffix {
    Suffix {
        session: SESSION,
        start: 0,
        certified: END,
        end: END,
    }
}

/// The record represents [`successor`]'s target before that tenure reserves its own suffix.
fn predecessor_only() -> ShardRecord {
    ShardRecord {
        attempts: 2,
        ancestry: Ancestry::new(&[loaded()]).unwrap(),
        ..receipt(0)
    }
}

/// [`predecessor_only`] after [`successor`]'s tenure reserved its own suffix.
fn opened() -> ShardRecord {
    let own = Suffix {
        session: LATER_SESSION,
        start: END,
        certified: END,
        end: 64,
    };
    ShardRecord {
        ancestry: Ancestry::new(&[loaded(), own]).unwrap(),
        ..predecessor_only()
    }
}

fn unopened(kind: ExitKind) -> Planned {
    started(kind, &successor(), 0, deadline())
}

fn to_unopened(kind: ExitKind) -> Vec<Input> {
    let record = Input::Record(predecessor_only());
    let stop = match kind {
        ExitKind::Roll { publish: false } => vec![],
        _ => inputs(&[NO_SLOT]),
    };
    let tick = inputs(&[TICK]);
    [
        &[record][..],
        &tick,
        &stop,
        &[Input::Unopened],
        &inputs(&[CLEAR]),
    ]
    .concat()
}

#[test]
fn an_unopened_tenure_confirms_and_withdraws_with_no_seal_or_certify() {
    for kind in [
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ] {
        let mut planned = unopened(kind);
        let mut steps = run(&mut planned, &to_unopened(kind));
        steps.push(planned.step(Input::Clock(20)));
        assert_eq!(steps.last(), Some(&Step::Confirm), "{kind:?}: {steps:?}");
        assert_eq!(planned.step(Input::Clock(21)), Step::Wait, "one confirm");
        steps.push(planned.step(acknowledged(predecessor_only())));
        assert_eq!(
            steps.last(),
            Some(&Step::Withdraw(Then::Restart)),
            "{kind:?}"
        );
        let sealed = |step: &Step| matches!(step, Step::Seal | Step::Certify { .. });
        assert!(!steps.iter().any(sealed), "{kind:?}: {steps:?}");
        assert_eq!(
            planned.step(Input::Clock(22)),
            Step::Restart(Restart::Planned)
        );
    }
}

#[test]
fn each_check_false_alone_resumes_an_unopened_tenure() {
    let kind = ExitKind::Roll { publish: false };
    let good = predecessor_only();
    let floorless = Input::Certified(Certified::Acknowledged {
        record: good,
        floor: None,
    });
    let other_checkpoint = acknowledged(ShardRecord {
        checkpoint: Some(published_checkpoint()),
        ..good
    });
    let other_cut = acknowledged(ShardRecord { cut: 1, ..good });
    let cases = [
        ("W1 floor", floorless, Resume::Cut),
        ("W2 checkpoint", other_checkpoint, Resume::Cut),
        ("W2 cut", other_cut, Resume::Cut),
        ("an own suffix", acknowledged(opened()), Resume::Cut),
        ("refused", Input::Certified(Certified::Refused), Resume::Cut),
        ("store", Input::Certified(Certified::Store), Resume::Store),
    ];
    for (name, confirm, reason) in cases {
        let mut planned = unopened(kind);
        let _ = run(&mut planned, &to_unopened(kind));
        assert_eq!(planned.step(Input::Clock(20)), Step::Confirm, "{name}");
        assert_eq!(planned.step(confirm), Step::Resume(reason), "{name}");
    }
    let mut open = unopened(kind);
    let _ = run(&mut open, &to_unopened(kind));
    let _ = open.step(Input::Coverage {
        acknowledgeable: true,
    });
    assert_eq!(open.step(Input::Clock(20)), Step::Confirm);
    assert_eq!(
        open.step(acknowledged(good)),
        Step::Resume(Resume::Cut),
        "W4"
    );
    let mut late = unopened(kind);
    let _ = run(&mut late, &to_unopened(kind));
    assert_eq!(
        late.step(Input::Clock(DEADLINE)),
        Step::Resume(Resume::Deadline),
        "W6"
    );
}

/// A transfer, a drain that published, and a drain whose seal was issued keep the seal and the certify, and an own
/// suffix certified below the durable end still resumes `cut`.
#[test]
fn every_other_drain_keeps_the_seal_and_the_certified_end() {
    let mut moved = machine(transfer());
    let _ = run(&mut moved, &inputs(&[RECORD, TICK, PUBLISHED]));
    assert_eq!(moved.step(Input::Unopened), Step::Wait);
    assert_eq!(moved.step(Input::Clock(20)), Step::Seal, "a transfer");
    let published = ExitKind::Roll { publish: true };
    let mut roll = machine(published);
    let _ = run(&mut roll, &inputs(&[RECORD, TICK, PUBLISHED]));
    assert_eq!(roll.step(Input::Unopened), Step::Wait);
    assert_eq!(roll.step(Input::Clock(20)), Step::Seal, "a published roll");
    let kind = ExitKind::Roll { publish: false };
    let mut sealed = machine(kind);
    let steps = run(&mut sealed, &to_sealed(kind));
    assert!(steps.contains(&Step::Seal), "{steps:?}");
    assert_eq!(sealed.step(Input::Unopened), Step::Wait);
    assert_eq!(sealed.step(Input::Clock(20)), Step::Wait, "no confirm");
    assert_eq!(sealed.step(settled(END)), Step::Certify { end: END });
    let short = acknowledged(receipt(END - 1));
    assert_eq!(sealed.step(short), Step::Resume(Resume::Cut));
}

/// The planted confirm requires an own suffix where the rule requires none, and every other check stays as it is: the
/// record with no own suffix resumes `cut`, and the record holding one withdraws.
#[test]
fn control_requiring_an_own_suffix_resumes_the_unopened_tenure() {
    let kind = ExitKind::Roll { publish: false };
    let confirm = |record| {
        with_plant(Plant::OwnSuffixRequired, || {
            let mut planned = unopened(kind);
            let _ = run(&mut planned, &to_unopened(kind));
            assert_eq!(planned.step(Input::Clock(20)), Step::Confirm);
            planned.step(acknowledged(record))
        })
    };
    assert_eq!(
        confirm(predecessor_only()),
        Step::Resume(Resume::Cut),
        "FP-HAND-09"
    );
    assert_eq!(
        confirm(opened()),
        Step::Withdraw(Then::Restart),
        "the plant inverts only the own-suffix check"
    );
}

/// The `exit-restarting` row's transfer labels: a transfer whose write is refused or ends unknown, followed by a
/// record that still names the own tenure, steps to its one same-host restart with reason `TransferRefused` or
/// `TransferUnknown`; the exit tracker records that reason, and the report labels it `restarting-transfer-refused`
/// and `restarting-transfer-unknown`, the labels the catalog row names.
#[test]
fn a_refused_or_unknown_transfer_gives_the_transfer_labels_of_the_restarting_row() {
    use crate::failover::report::alarm_tests::{catalog, row};
    use crate::failover::report::tests::authority;
    use crate::failover::report::{ExitStatus, ExitTracker};
    let restarting = row(&catalog(), "exit-restarting");
    let named = restarting["condition"]["values"]
        .as_array()
        .unwrap()
        .clone();
    for (outcome, reason, label) in [
        (
            TRANSFER_REFUSED,
            Restart::TransferRefused,
            "restarting-transfer-refused",
        ),
        (
            TRANSFER_UNKNOWN,
            Restart::TransferUnknown,
            "restarting-transfer-unknown",
        ),
    ] {
        let mut planned = machine(transfer());
        let steps = run(
            &mut planned,
            &[&to_certifying()[..], &inputs(&[CERTIFIED, outcome, RECORD])].concat(),
        );
        assert_eq!(steps.last(), Some(&Step::Restart(reason)), "{label}");
        let mut tracker = ExitTracker::new(session().shard(), session().target().owner);
        let operation = ExitOperation::new([0xC3; 16]).unwrap();
        let serving = authority(crate::failover::serving::State::Serving, 2, None);
        tracker.received(operation, &serving);
        tracker.restarting(reason);
        let status = tracker.last().unwrap().status;
        assert_eq!(status, ExitStatus::Restarting(reason), "{label}");
        assert_eq!(crate::failover::report::tests::exit_label(status), label);
        assert!(named.iter().any(|value| value == label), "{label}");
    }
}

/// [`predecessor_only`] with the predecessor's suffix certified below its end: the record holds no suffix of the
/// own session, its cut is 0, and the replay of the predecessor's suffix is certified only to 3 of the 5 LSNs the
/// tenure loaded.
fn uncovered_predecessor() -> ShardRecord {
    let short = Suffix {
        certified: END - 2,
        ..loaded()
    };
    ShardRecord {
        ancestry: Ancestry::new(&[short]).unwrap(),
        ..predecessor_only()
    }
}

/// A restart or roll that skipped its Publish, fed no [`Input::Unopened`], seals a settled empty log and certifies
/// at 0, the record's cut. Its record holds no suffix of the own session and still holds the predecessor's suffix,
/// which the checkpoint does not cover, so the acknowledgment resumes `cut`, with the predecessor's suffix certified
/// below its end or at it.
#[test]
fn a_cut_at_the_certified_end_with_a_predecessor_suffix_left_resumes_cut() {
    assert_eq!(
        ShardRecord::decode(&uncovered_predecessor().encode()),
        Ok(uncovered_predecessor())
    );
    assert_eq!(
        uncovered_predecessor().succeeds(&uncovered_predecessor()),
        Ok(())
    );
    for record in [uncovered_predecessor(), predecessor_only()] {
        for kind in [
            ExitKind::Restart,
            ExitKind::Roll { publish: true },
            ExitKind::Roll { publish: false },
        ] {
            let mut planned = unopened(kind);
            let stop = match kind {
                ExitKind::Roll { publish: false } => vec![],
                _ => inputs(&[NO_SLOT]),
            };
            let script = [
                &[Input::Record(record)][..],
                &inputs(&[TICK]),
                &stop,
                &inputs(&[CLEAR]),
            ]
            .concat();
            let steps = run(&mut planned, &script);
            assert_eq!(steps.last(), Some(&Step::Wait), "{kind:?}: {steps:?}");
            assert_eq!(planned.step(Input::Clock(20)), Step::Seal, "{kind:?}");
            assert_eq!(
                planned.step(settled(0)),
                Step::Certify { end: 0 },
                "{kind:?}"
            );
            assert_eq!(
                planned.step(acknowledged(record)),
                Step::Resume(Resume::Cut),
                "{kind:?} over {:?}",
                record.ancestry
            );
        }
    }
}

/// [`Input::Unopened`] latches only in `Sealed` before the seal or the confirm is issued. Fed in `Received`, in
/// `FillsStopped` before or during the capture, after the seal or after the confirm, it leaves the machine equal, so
/// a premature reading leaves the drain to its seal and certify after mutations stop.
#[test]
fn an_unopened_input_outside_its_window_changes_nothing() {
    let kind = ExitKind::Restart;
    let record = Input::Record(predecessor_only());
    let no_slot = Input::Published(Published::NoSlot);
    let mut at = Vec::new();
    let mut walk = |name: &'static str, script: &[Input]| {
        let mut planned = unopened(kind);
        let _ = run(&mut planned, script);
        at.push((name, planned));
    };
    walk("received", &[]);
    walk("fills stopped", &[record]);
    walk("capturing", &[record, Input::Clock(10)]);
    walk(
        "sealed",
        &[record, Input::Clock(10), no_slot, Input::Clock(20)],
    );
    let confirming = [&to_unopened(kind)[..], &[Input::Clock(20)]].concat();
    walk("confirming", &confirming);
    for (name, planned) in at {
        let mut after = planned.clone();
        assert_eq!(after.step(Input::Unopened), Step::Wait, "{name}");
        assert_eq!(after, planned, "{name}: the input changed the machine");
    }
    for early in [0, 1, 2] {
        let mut planned = unopened(kind);
        let mut script = vec![
            record,
            Input::Clock(10),
            no_slot,
            Input::Coverage {
                acknowledgeable: false,
            },
        ];
        script.insert(early, Input::Unopened);
        let _ = run(&mut planned, &script);
        assert_eq!(planned.state(), State::Sealed, "Unopened at {early}");
        assert_eq!(
            planned.step(Input::Clock(20)),
            Step::Seal,
            "Unopened at {early}"
        );
    }
}

fn single(reach: Reach, record: ShardRecord) -> ShardRecord {
    ShardRecord {
        reach,
        standby: None,
        spare: None,
        ..record
    }
}

fn over(reach: Reach, inputs: &[Input]) -> Vec<Input> {
    let over = |input: &Input| match *input {
        Input::Record(record) => Input::Record(single(reach, record)),
        Input::Published(Published::Acknowledged(record)) => {
            Input::Published(Published::Acknowledged(single(reach, record)))
        }
        Input::Certified(Certified::Acknowledged { record, floor }) => {
            Input::Certified(Certified::Acknowledged {
                record: single(reach, record),
                floor,
            })
        }
        other => other,
    };
    inputs.iter().map(over).collect()
}

/// Returns each failed W5 check for each reach, over records whose `standby` and `spare` are `None`.
fn w5_by_reach() -> Vec<String> {
    let restarts = [
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ];
    let mut failures = Vec::new();
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for kind in restarts {
            let mut planned = machine(kind);
            let script = over(reach, &progress(kind));
            let steps = script.iter().map(|input| planned.step(*input));
            let trace: Vec<(Input, Step)> = script.iter().copied().zip(steps).collect();
            let withdrew =
                trace.last().map(|(_, step)| *step) == Some(Step::Withdraw(Then::Restart));
            if !withdrew || !withdrawal_follows_the_cut(kind, &trace) {
                failures.push(format!("{reach:?} {kind:?}: the drain {trace:?}"));
            }
            let mut closed = unopened(kind);
            let mut steps = run(&mut closed, &over(reach, &to_unopened(kind)));
            steps.push(closed.step(Input::Clock(20)));
            let confirm = over(reach, &[acknowledged(predecessor_only())])[0];
            steps.push(closed.step(confirm));
            if steps[steps.len() - 2..] != [Step::Confirm, Step::Withdraw(Then::Restart)] {
                failures.push(format!("{reach:?} {kind:?}: the closed log {steps:?}"));
            }
        }
        let mut moved = machine(transfer());
        let first = over(reach, &inputs(&[RECORD]))[0];
        if moved.step(first) != Step::Resume(Resume::Standby) {
            failures.push(format!(
                "{reach:?}: a transfer starts with no standby named"
            ));
        }
    }
    failures
}

#[test]
fn a_restart_or_roll_needs_no_standby_on_any_reach_and_a_transfer_keeps_w5() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for fixture in [receipt(0), committed(END), predecessor_only()] {
            let record = single(reach, fixture);
            assert_eq!(ShardRecord::decode(&record.encode()), Ok(record));
        }
    }
    let unnamed = ShardRecord {
        standby: None,
        ..receipt(0)
    };
    let decoded = ShardRecord::decode(&unnamed.encode()).map(|record| record.reach);
    assert_eq!(decoded, Ok(Reach::Shared), "a format with no reach byte");
    let failures = w5_by_reach();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn control_a_transfer_s_w5_dropped_fails_the_transfer_row_of_each_reach() {
    let failures = with_plant(Plant::TransferStandbyIgnored, w5_by_reach);
    let expected = [Reach::Shared, Reach::Instance, Reach::Attached]
        .map(|reach| format!("{reach:?}: a transfer starts with no standby named"));
    assert_eq!(failures, expected, "W5");
}

#[test]
fn a_requested_exit_over_a_publication_of_its_session_captures_nothing_and_withdraws_over_the_receipt()
 {
    let earlier = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            session: SESSION - 2,
            ..receipt_checkpoint()
        }),
        ..receipt(END)
    };
    let exits = [
        (transfer(), Then::Transfer { target: target() }),
        (ExitKind::Restart, Then::Restart),
    ];
    for (kind, then) in exits {
        let mut planned = machine(kind).standing();
        let columns = [RECORD, TICK, TICK, CLEAR, WRITTEN, SETTLED];
        let steps = run(&mut planned, &inputs(&columns));
        let drained = [
            Step::StopFills,
            Step::StopMutations,
            Step::Seal,
            Step::Wait,
            Step::Wait,
            Step::Certify { end: END },
        ];
        assert_eq!(steps, drained, "{kind:?}");
        assert_eq!(
            planned.clone().step(acknowledged(committed(END))),
            Step::Resume(Resume::Cut),
            "{kind:?}: a record that names another checkpoint than the receipt's"
        );
        assert_eq!(
            planned.step(acknowledged(receipt(END))),
            Step::Withdraw(then),
            "{kind:?}"
        );

        let captures = [Step::StopFills, Step::Capture];
        let mut planned = machine(kind).standing();
        let over_earlier = [&[Input::Record(earlier)][..], &inputs(&[TICK])[..]].concat();
        let taken = match kind {
            ExitKind::Restart => [Step::StopFills, Step::StopMutations],
            _ => captures,
        };
        assert_eq!(
            run(&mut planned, &over_earlier),
            taken,
            "{kind:?}: a publication of an earlier tenure"
        );
        let mut planned = machine(kind);
        assert_eq!(
            run(&mut planned, &inputs(&[RECORD, TICK])),
            captures,
            "{kind:?}: an exit that was told of no publication"
        );
    }
}

#[derive(Default)]
struct Orders {
    withdrew: u32,
    held_to_the_deadline: u32,
    broken: Vec<Trace>,
    unended: Vec<Trace>,
}

fn left_at(trace: &[(Input, Step)]) -> Option<usize> {
    let leaves = |step: &Step| matches!(step, Step::Withdraw(_) | Step::Resume(_));
    trace.iter().position(|(_, step)| leaves(step))
}

fn ends_by_the_deadline(trace: &[(Input, Step)]) -> bool {
    let late = |(input, _): &(Input, Step)| *input == Input::Clock(DEADLINE);
    let late = trace.iter().position(late).expect("the order's last input");
    left_at(trace).is_some_and(|at| {
        at < late || (at == late && trace[at].1 == Step::Resume(Resume::Deadline))
    })
}

fn orders(kind: ExitKind) -> Orders {
    let drawn = [
        TICK, LATE, RECORD, CLEAR, OPEN, WRITTEN, WRITING, STRAYED, SETTLED,
    ];
    orders_from(machine(kind), &drawn, |trace| {
        withdrawal_follows_the_cut(kind, trace)
    })
}

/// Each order of [`ORDERED`] inputs, drawn from the columns `drawn` and the certify's acknowledgment, behind the
/// first certify of `sealed`, with `holds` as the rule that each trace is judged by.
fn orders_from(
    mut sealed: Planned,
    drawn: &[usize],
    holds: impl Fn(&[(Input, Step)]) -> bool,
) -> Orders {
    let (c, kind) = (columns(), sealed.kind());
    let certify = acknowledged(cut_record(kind, END));
    let [writing, settled, late] = [WRITING, SETTLED, LATE].map(|column| c[column]);
    let drawn: Vec<Input> = (drawn.iter().map(|&column| c[column]))
        .chain([certify])
        .collect();
    let mut prefix = Trace::new();
    for input in [&to_sealed(kind)[..], &[settled]].concat() {
        prefix.push((input, sealed.step(input)));
    }
    let mut seen = Orders::default();
    for order in 0..drawn.len().pow(ORDERED) {
        let (mut planned, mut trace, mut rest) = (sealed.clone(), prefix.clone(), order);
        for _ in 0..ORDERED {
            let input = drawn[rest % drawn.len()];
            rest /= drawn.len();
            trace.push((input, planned.step(input)));
        }
        trace.push((late, planned.step(late)));
        let left = left_at(&trace);
        let step = left.map(|at| trace[at].1);
        seen.withdrew += u32::from(matches!(step, Some(Step::Withdraw(_))));
        let held = left.is_some_and(|at| {
            trace[at - 1].0 == writing && trace[at] == (late, Step::Resume(Resume::Deadline))
        });
        seen.held_to_the_deadline += u32::from(held);
        if !holds(&trace) {
            seen.broken.push(trace);
        } else if !ends_by_the_deadline(&trace) {
            seen.unended.push(trace);
        }
    }
    seen
}

const ORDERED: u32 = 5;

#[test]
fn every_order_of_inputs_behind_the_certify_withdraws_a_transfer_with_its_writes_ended_alone() {
    on_threads(kinds().len(), |at| {
        let kind = kinds()[at];
        let seen = orders(kind);
        assert!(seen.withdrew > 0, "{kind:?}: an order withdraws");
        assert!(
            seen.held_to_the_deadline > 0,
            "{kind:?}: an open write is the last reading ahead of a resume at the deadline"
        );
        assert_eq!(seen.broken.first(), None, "{kind:?}");
        assert_eq!(seen.unended.first(), None, "{kind:?}: an order ends");
    });
}

#[test]
fn control_a_deadline_ignored_leaves_an_order_with_a_write_open_that_never_ends() {
    let _memory = crate::host::plan::tests::holding_mib(1_040);
    on_threads(kinds().len(), |at| {
        let kind = kinds()[at];
        let seen = with_plant(Plant::DeadlineIgnored, || orders(kind));
        let open = |trace: &Trace| {
            left_at(trace).is_none() && trace[trace.len() - 2].0 == Input::Writes(Writes::Open)
        };
        assert!(
            seen.unended.iter().any(open),
            "W6: {kind:?} waits past the deadline"
        );
        assert_eq!(seen.held_to_the_deadline, 0, "W6: {kind:?}");
    });
}

#[test]
fn control_a_withdrawal_beside_an_open_write_fails_the_transfer_alone() {
    on_threads(kinds().len(), |at| {
        let kind = kinds()[at];
        let Orders { broken, .. } = with_plant(Plant::OpenWriteIgnored, || orders(kind));
        let open = broken.iter().any(|trace| {
            let at = (trace.iter()).position(|(_, step)| matches!(step, Step::Withdraw(_)));
            at.is_some_and(|at| trace[at - 1].0 == Input::Writes(Writes::Open))
        });
        let transfers = matches!(kind, ExitKind::Transfer { .. });
        assert_eq!(
            (open, broken.is_empty()),
            (transfers, !transfers),
            "W7: {kind:?} withdraws with a write open"
        );
    });
}

#[test]
fn a_restart_and_a_roll_step_alike_with_and_without_a_writes_reading() {
    for kind in kinds() {
        if matches!(kind, ExitKind::Transfer { .. }) {
            continue;
        }
        let script = progress(kind);
        for reading in [WRITTEN, WRITING, STRAYED] {
            let (mut plain, mut read) = (machine(kind), machine(kind));
            for input in &script {
                assert_eq!(read.step(columns()[reading]), Step::Wait, "{kind:?}");
                assert_eq!(read.step(*input), plain.step(*input), "{kind:?}");
            }
            assert_eq!(plain.state(), State::Withdrawn, "{kind:?}");
            assert_eq!(read, plain, "{kind:?}");
        }
    }
}

#[path = "machine_follower_tests.rs"]
mod follower_tests;
