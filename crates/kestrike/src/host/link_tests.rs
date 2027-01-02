use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{
    INBOX, Inbound, Incarnation, Link, LinkError, Message, NOMINATE_LEN, PEER_LEN, REQUEST_MAX,
    Replaced, Request, Run, STATUS_LEN, Status, StatusCell, VERSION, decode, encode, encode_status,
};
use crate::failover::detect::host::Revalidated;
use crate::failover::records::{Host, VolumeId};
use crate::failover::report::tests::bare;
use crate::failover::report::{Ended, Phase, RecordedRole};
use crate::failover::retire::Target;
use crate::host::Exit;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

/// A call that a case plants at a place.
type Planted = (Between, Box<dyn FnOnce()>);

thread_local! {
    static TRAILING: Cell<bool> = const { Cell::new(false) };
    static PLANTED: RefCell<Vec<Planted>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn trailing() -> bool {
    TRAILING.with(Cell::get)
}

/// Five places of a call of the status cell between two of its acts on the slots' locks and flags, in the call's
/// order: a take behind its try of the second slot, behind its load of the first slot's flag and behind its release
/// of the first slot; a publication into the first slot behind its store there and behind its raise of the
/// superseded incarnation. A take has none behind its look at the superseded incarnation, and a publication of a
/// final status has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Between {
    SecondTried,
    FullRead,
    FirstLeft,
    FirstStored,
    Raised,
}

/// Runs what a case planted at `place`, in the order it was planted. A planted call passes its own places with nothing
/// planted there.
pub(super) fn between(place: Between) {
    let (here, later): (Vec<_>, Vec<_>) =
        (PLANTED.take().into_iter()).partition(|(at, _)| *at == place);
    for (_, run) in here {
        run();
    }
    PLANTED.set(later);
}

/// The incarnation `pid + 1`, which a test gives the run of process `pid`, so a test's runs of one volume order as
/// their pids do.
pub(crate) fn incarnation(pid: u32) -> Incarnation {
    Incarnation::new(u64::from(pid) + 1).unwrap()
}

/// The run of process `pid` at [`incarnation`]`(pid)`.
pub(crate) fn run(pid: u32) -> Run {
    (pid, incarnation(pid))
}

const PHASES: [Phase; 8] = [
    Phase::Starting,
    Phase::Recovering,
    Phase::Held,
    Phase::Standby,
    Phase::Serving,
    Phase::Withdrawn,
    Phase::Closing,
    Phase::Parked,
];

/// The largest shard generation.
const G_MAX: u64 = u32::MAX as u64;

/// The offset of a status's incarnation, after the header, the labels, the presence byte, the shard and the pid.
const INCARNATION_AT: usize = 14;

/// The offset of a status's tenure generation, after the fixed header fields, the incarnation and the volume field.
const TENURE_AT: usize = INCARNATION_AT + 8 + crate::failover::records::VOLUME;

fn volume() -> VolumeId {
    VolumeId::new("vol-0123456789abcdef0").unwrap()
}

fn target(g: u64, owner: u64, attempts: u32) -> Target {
    Target {
        generation: ShardGeneration::new(g).unwrap(),
        owner: Host::new(owner).unwrap(),
        attempts,
    }
}

fn full(phase: Phase, ended: Option<Ended>) -> Status {
    Status {
        tenure: Some((
            ShardGeneration::new(G_MAX).unwrap(),
            ActivatedEpoch::new(ActivatedEpoch::MAX).unwrap(),
        )),
        target: Some(target(G_MAX, u64::MAX, u32::MAX)),
        report_age_us: Some(u64::MAX),
        read_age_us: Some(u64::MAX),
        io: u64::MAX,
        completions: u64::MAX,
        pending: u64::MAX,
        other_version_frames: u64::MAX,
        entry: Some(bare("vol-0b", RecordedRole::Owner)),
        sampled_us: Some(u64::MAX),
        ended,
        ..Status::idle(
            Shard::new(u32::MAX).unwrap(),
            volume(),
            (u32::MAX, Incarnation::new(u64::MAX).unwrap()),
            phase,
        )
    }
}

fn messages() -> Vec<Inbound> {
    let witness = |shard: u32, until_us: u64, target: Target| {
        Inbound::Nominate(Revalidated {
            shard: Shard::new(shard).unwrap(),
            target,
            until_us,
        })
    };
    vec![
        witness(1, 0, target(1, 1, 0)),
        witness(u32::MAX, u64::MAX, target(G_MAX, u64::MAX, u32::MAX)),
        Inbound::Peer { read_at: None },
        Inbound::Peer { read_at: Some(0) },
        Inbound::Peer {
            read_at: Some(u64::MAX),
        },
        Inbound::Request(Request::new(&[7]).unwrap()),
        Inbound::Request(Request::new(&[0xa5; REQUEST_MAX]).unwrap()),
    ]
}

fn encoded(message: &Message) -> Vec<u8> {
    let mut out = vec![0; STATUS_LEN];
    let len = match message {
        Message::Status(status) => encode_status(status, &mut out),
        Message::Inbound(inbound) => encode(inbound, VERSION, &mut out),
    }
    .unwrap();
    out.truncate(len);
    out
}

fn every_message() -> Vec<Message> {
    let shard = Shard::new(1).unwrap();
    let mut all = Vec::new();
    for (i, phase) in PHASES.into_iter().enumerate() {
        let idle = Status::idle(shard, VolumeId::new("vol-0").unwrap(), run(0), phase);
        all.push(Message::Status(Box::new(idle)));
        let ended = [Ended::Stopped, Ended::Fault][i % 2];
        all.push(Message::Status(Box::new(full(phase, Some(ended)))));
    }
    all.extend(messages().into_iter().map(Message::Inbound));
    all
}

fn codec_rows() -> Result<(), String> {
    for message in every_message() {
        let bytes = encoded(&message);
        if decode(&bytes).as_ref() != Ok(&message) {
            return Err(format!("round trip of {message:?}"));
        }
        if encoded(&decode(&bytes).unwrap()) != bytes {
            return Err(format!("re-encoding of {message:?}"));
        }
        if decode(&bytes[..bytes.len() - 1]) != Err(LinkError::Length) {
            return Err(format!("one byte short of {message:?}"));
        }
        let mut long = bytes.clone();
        long.push(0);
        if decode(&long) != Err(LinkError::Length) {
            return Err(format!("one byte long of {message:?}"));
        }
        let mut version = bytes.clone();
        version[..2].copy_from_slice(&(super::READS.1 + 1).to_be_bytes());
        if decode(&version) != Err(LinkError::Version) {
            return Err(format!("wrong version of {message:?}"));
        }
        version[..2].copy_from_slice(&(super::READS.0 - 1).to_be_bytes());
        if decode(&version) != Err(LinkError::Version) {
            return Err(format!("the previous version of {message:?}"));
        }
    }
    Ok(())
}

#[test]
fn every_message_round_trips_at_its_bounds_and_refuses_short_long_and_wrong_version() {
    assert_eq!(codec_rows(), Ok(()));
    let lens = [NOMINATE_LEN, PEER_LEN, 5 + 1, 5 + REQUEST_MAX];
    let inbound: Vec<_> = messages()
        .iter()
        .map(|m| encoded(&Message::Inbound(*m)).len())
        .collect();
    assert_eq!(
        inbound,
        [
            lens[0], lens[0], lens[1], lens[1], lens[1], lens[2], lens[3]
        ]
    );
}

#[test]
fn the_control_that_ignores_trailing_bytes_fails_the_one_byte_long_row() {
    TRAILING.with(|plant| plant.set(true));
    let rows = codec_rows();
    TRAILING.with(|plant| plant.set(false));
    assert!(
        rows.as_ref()
            .is_err_and(|row| row.starts_with("one byte long")),
        "{rows:?}"
    );
}

#[test]
fn unknown_labels_and_bytes_outside_their_encoding_refuse() {
    let status = encoded(&Message::Status(Box::new(full(Phase::Serving, None))));
    let idle = encoded(&Message::Status(Box::new(Status::idle(
        Shard::new(1).unwrap(),
        volume(),
        run(1),
        Phase::Parked,
    ))));
    let with = |bytes: &[u8], at: usize, value: u8| {
        let mut bytes = bytes.to_vec();
        bytes[at] = value;
        decode(&bytes)
    };
    assert_eq!(with(&status, 2, 5), Err(LinkError::Kind));
    assert_eq!(with(&status, 2, 0), Err(LinkError::Kind));
    assert_eq!(with(&status, 3, 0), Err(LinkError::Field), "phase 0");
    assert_eq!(with(&status, 3, 9), Err(LinkError::Field), "phase 9");
    assert_eq!(with(&status, 5, 11), Err(LinkError::Field), "exit 11");
    assert_eq!(with(&status, 4, 0xff), Err(LinkError::Field), "presence");
    let mut zero_shard = status.clone();
    zero_shard[6..10].fill(0);
    assert_eq!(decode(&zero_shard), Err(LinkError::Field), "zero shard");
    let mut zero_incarnation = status.clone();
    zero_incarnation[INCARNATION_AT..INCARNATION_AT + 8].fill(0);
    assert_eq!(
        decode(&zero_incarnation),
        Err(LinkError::Field),
        "zero incarnation"
    );
    assert_eq!(
        with(&idle, TENURE_AT + 11, 2),
        Err(LinkError::Field),
        "absent tenure"
    );
    assert_eq!(
        with(&idle, STATUS_LEN - 9, 1),
        Err(LinkError::Field),
        "absent entry"
    );
    let mut high = status.clone();
    high[TENURE_AT..TENURE_AT + 8].copy_from_slice(&(G_MAX + 1).to_be_bytes());
    assert_eq!(
        decode(&high),
        Err(LinkError::Field),
        "generation above its bound"
    );
    let mut odd = status.clone();
    odd[TENURE_AT + 8..TENURE_AT + 12].copy_from_slice(&3u32.to_be_bytes());
    assert_eq!(decode(&odd), Err(LinkError::Field), "odd epoch");
    let mut entry = status.clone();
    entry[STATUS_LEN - 43] ^= 0xff;
    assert!(
        matches!(decode(&entry), Err(LinkError::Entry(_))),
        "{:?}",
        decode(&entry)
    );
    let peer = encoded(&Message::Inbound(Inbound::Peer { read_at: None }));
    assert_eq!(with(&peer, 3, 2), Err(LinkError::Field), "peer presence");
    assert_eq!(
        with(&peer, PEER_LEN - 1, 1),
        Err(LinkError::Field),
        "absent read time"
    );
    let mut nominate = encoded(&Message::Inbound(messages()[0]));
    nominate[3..7].fill(0);
    assert_eq!(decode(&nominate), Err(LinkError::Field), "zero shard");
    let mut request = encoded(&Message::Inbound(messages()[5]));
    request[3..5].copy_from_slice(&0u16.to_be_bytes());
    assert_eq!(decode(&request[..5]), Err(LinkError::Field), "no bytes");
    request[3..5].copy_from_slice(&(REQUEST_MAX as u16 + 1).to_be_bytes());
    assert_eq!(decode(&request), Err(LinkError::Field), "count above bound");
    assert_eq!(decode(&request[..4]), Err(LinkError::Length));
    assert_eq!(decode(&[0, 1]), Err(LinkError::Length));
    assert_eq!(Request::new(&[]), None);
    assert_eq!(Request::new(&[0; REQUEST_MAX + 1]), None);
}

#[test]
fn each_phase_and_exit_label_takes_its_table_place() {
    for (i, phase) in PHASES.into_iter().enumerate() {
        let bytes = encoded(&Message::Status(Box::new(Status::idle(
            Shard::new(1).unwrap(),
            volume(),
            run(1),
            phase,
        ))));
        assert_eq!(usize::from(bytes[3]), i + 1, "{phase:?}");
    }
    let exits = [
        (Exit::Stopped, Ended::Stopped),
        (Exit::Rerun(crate::host::Rerun::Records), Ended::Rerun),
        (
            Exit::Held {
                recovery: target(1, 1, 1),
            },
            Ended::Held,
        ),
        (Exit::Deposed, Ended::Deposed),
        (Exit::Retire(target(1, 1, 1)), Ended::Retire),
        (
            Exit::Refused(crate::host::Refusal::Restart(
                crate::failover::restart::Check::Unheld,
            )),
            Ended::Refused,
        ),
        (Exit::Retired, Ended::Retired),
        (Exit::Fault(String::new()), Ended::Fault),
        (
            Exit::Rerun(crate::host::Rerun::RoleChanged),
            Ended::RoleChanged,
        ),
        (Exit::Rerun(crate::host::Rerun::Takeover), Ended::Takeover),
    ];
    assert_eq!(exits.len(), super::ENDINGS.len());
    let idle = Status::idle(Shard::new(1).unwrap(), volume(), run(1), Phase::Serving);
    for (i, (exit, label)) in exits.iter().enumerate() {
        assert_eq!(Ended::from(exit), *label);
        let parked = Message::Status(Box::new(idle.parked(exit)));
        let bytes = encoded(&parked);
        assert_eq!(bytes[5], i as u8 + 1);
        assert_eq!(decode(&bytes), Ok(parked), "{label:?} decodes to itself");
    }
}

#[test]
fn a_parked_status_keeps_the_last_entry_with_its_flip_flag_and_the_exit_label() {
    let mut last = full(Phase::Serving, None);
    last.entry = last
        .entry
        .map(|entry| crate::failover::report::VolumeEntry {
            flip: true,
            serving: Some(crate::failover::serving::State::Withdrawn),
            ..entry
        });
    let exit = Exit::Retire(target(3, 4, 5));
    let parked = last.parked(&exit);
    assert_eq!(parked.phase, Phase::Parked);
    assert_eq!((parked.entry, parked.target), (last.entry, last.target));
    assert_eq!(parked.ended, Some(Ended::Retire));
    assert_eq!(parked.tenure, None);
    assert_eq!(parked.run(), last.run());
    let bytes = encoded(&Message::Status(Box::new(parked)));
    let Ok(Message::Status(decoded)) = decode(&bytes) else {
        panic!("the parked status decodes");
    };
    assert!(decoded.entry.is_some_and(|entry| entry.flip));
    assert_eq!(*decoded, parked);
}

#[test]
fn a_held_status_cell_refuses_the_publication_and_a_later_one_writes() {
    let link = Link::default();
    let first = Status::idle(Shard::new(1).unwrap(), volume(), run(1), Phase::Serving);
    let second = Status { io: 9, ..first };
    assert!(link.status.publish(first));
    {
        let _held = link.status.hold();
        assert!(!link.status.publish(second));
    }
    assert_eq!(link.status.take(), Some(first));
    assert_eq!(link.status.take(), None);
    assert!(link.status.publish(second));
    assert_eq!(link.status.take(), Some(second));
}

#[test]
fn the_inbox_holds_its_bound_and_drains_in_order() {
    let link = Link::default();
    let peers: Vec<_> = (0..INBOX as u64)
        .map(|at| Inbound::Peer { read_at: Some(at) })
        .collect();
    for peer in &peers {
        assert!(link.inbox.deliver(*peer));
    }
    let extra = Inbound::Peer { read_at: None };
    assert!(!link.inbox.deliver(extra));
    let mut drained = Vec::new();
    link.inbox.drain(|message| drained.push(message));
    assert_eq!(drained, peers);
    let [first, second] = [messages()[0], messages()[1]];
    for message in [first, messages()[2], second] {
        assert!(link.inbox.deliver(message));
    }
    let Inbound::Nominate(latest) = second else {
        unreachable!()
    };
    assert_eq!(link.inbox.nomination(), Some(latest));
    assert_eq!(link.inbox.nomination(), None);
}

#[test]
fn a_nomination_replaces_the_queued_one_so_a_full_inbox_takes_the_newest() {
    let link = Link::default();
    let [older, newer] = [messages()[0], messages()[1]];
    assert!(link.inbox.deliver(older));
    let peers: Vec<_> = (1..INBOX as u64)
        .map(|at| Inbound::Peer { read_at: Some(at) })
        .collect();
    for peer in &peers {
        assert!(link.inbox.deliver(*peer));
    }
    assert!(
        !link.inbox.deliver(Inbound::Peer { read_at: None }),
        "the inbox is full"
    );
    assert!(
        link.inbox.deliver(newer),
        "the newer nomination replaces the queued one"
    );
    let mut drained = Vec::new();
    link.inbox.drain(|message| drained.push(message));
    let mut expected = peers;
    expected.push(newer);
    assert_eq!(drained, expected);
}

/// The longest a concurrent test waits for its other thread before it reports what arrived.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

/// One thread delivers numbered messages and retries each refusal while another drains. Under that contention
/// the drain passes every message once, in delivery order, and a last drain after the deliverer ends finds the
/// inbox empty. The run samples the schedules the host produces; it explores no chosen interleaving.
#[test]
fn a_concurrent_drain_takes_every_delivered_message_in_order() {
    const COUNT: u64 = 20_000;
    let link = Link::default();
    let deadline = std::time::Instant::now() + PATIENCE;
    let late = || std::time::Instant::now() >= deadline;
    let mut drained = Vec::with_capacity(COUNT as usize);
    std::thread::scope(|scope| {
        let deliverer = scope.spawn(|| {
            for at in 0..COUNT {
                while !link.inbox.deliver(Inbound::Peer { read_at: Some(at) }) {
                    if late() {
                        return;
                    }
                    std::thread::yield_now();
                }
            }
        });
        while drained.len() < COUNT as usize && !(deliverer.is_finished() || late()) {
            link.inbox.drain(|message| drained.push(message));
        }
    });
    link.inbox.drain(|message| drained.push(message));
    assert_eq!(drained.len(), COUNT as usize, "messages drained");
    let expected: Vec<_> = (0..COUNT)
        .map(|at| Inbound::Peer { read_at: Some(at) })
        .collect();
    assert_eq!(drained, expected);
    link.inbox.drain(|_| panic!("the inbox is empty"));
}

/// While the other side holds the lock, a take and a drain return nothing and leave the status and the messages
/// with their flags set, so the next call takes them; that call clears the flag.
#[test]
fn a_take_or_drain_refused_by_a_held_lock_leaves_the_value_for_the_next_call() {
    use std::sync::atomic::Ordering::Relaxed;
    let link = Link::default();
    let status = Status::idle(Shard::new(1).unwrap(), volume(), run(1), Phase::Serving);
    assert!(link.status.publish(status));
    {
        let held = link.status.hold();
        assert_eq!(link.status.take(), None);
        assert_eq!(*held, Some(status));
    }
    assert!(link.status.0.full.load(Relaxed));
    assert_eq!(link.status.take(), Some(status));
    assert!(!link.status.0.full.load(Relaxed));
    let peers: Vec<_> = (0..2)
        .map(|at| Inbound::Peer { read_at: Some(at) })
        .collect();
    for peer in &peers {
        assert!(link.inbox.deliver(*peer));
    }
    {
        let held = link.inbox.hold();
        link.inbox
            .drain(|_| panic!("the link side holds the inbox"));
        assert_eq!(held.len(), 2);
    }
    assert!(link.inbox.waiting.load(Relaxed));
    let mut drained = Vec::new();
    link.inbox.drain(|message| drained.push(message));
    assert_eq!(drained, peers);
    assert!(!link.inbox.waiting.load(Relaxed));
}

/// A drain whose callback unwinds leaves the messages after the one it took for the next drain.
#[test]
fn a_drain_that_unwinds_leaves_the_later_messages_queued() {
    let link = Link::default();
    let peers: Vec<_> = (0..3)
        .map(|at| Inbound::Peer { read_at: Some(at) })
        .collect();
    for peer in &peers {
        assert!(link.inbox.deliver(*peer));
    }
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        link.inbox
            .drain(|_| panic!("the callback unwinds on the first message"));
    }));
    assert!(unwound.is_err());
    let mut drained = Vec::new();
    link.inbox.drain(|message| drained.push(message));
    assert_eq!(drained, peers[1..]);
}

/// One thread publishes statuses with a rising count while another takes. Every taken status is newer than the
/// one before it, and the take after the publisher ends returns the last status when no earlier take did. The
/// run samples the schedules the host produces; it explores no chosen interleaving.
#[test]
fn a_concurrent_take_sees_rising_statuses_and_the_last_one() {
    const COUNT: u64 = 20_000;
    let link = Link::default();
    let first = Status::idle(Shard::new(1).unwrap(), volume(), run(1), Phase::Serving);
    let deadline = std::time::Instant::now() + PATIENCE;
    let mut taken = Vec::new();
    std::thread::scope(|scope| {
        let publisher = scope.spawn(|| {
            for io in 1..=COUNT {
                while !link.status.publish(Status { io, ..first }) {
                    if std::time::Instant::now() >= deadline {
                        return;
                    }
                    std::thread::yield_now();
                }
            }
        });
        while !publisher.is_finished() {
            taken.extend(link.status.take().map(|status| status.io));
        }
    });
    taken.extend(link.status.take().map(|status| status.io));
    assert!(taken.windows(2).all(|pair| pair[0] < pair[1]), "{taken:?}");
    assert_eq!(taken.last(), Some(&COUNT));
    assert_eq!(link.status.take(), None);
}

/// The `Starting` status of the run of process `pid`, and that run's final status for a hold on a collided load,
/// which waits in the cell's second slot.
pub(super) fn starting_and_final(pid: u32) -> [Status; 2] {
    use crate::host::agent::tests::{OWN, collided_load_final, record};
    let last = collided_load_final(&record(1, OWN, None), run(pid));
    let starting = Status::idle(last.shard, last.volume, run(pid), Phase::Starting);
    [starting, last]
}

/// A call of the status cell: a publication of the status it names, or a take.
pub(super) type Call = Option<Status>;

pub(super) const TAKE: Call = None;

/// What a call gave.
#[derive(Clone, Copy)]
pub(super) enum Gave {
    Published(Status, bool),
    Took(Option<Status>),
}

impl std::fmt::Debug for Gave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let named = |status: &Status| (status.pid, status.phase);
        match self {
            Self::Published(status, true) => write!(f, "published {:?}", named(status)),
            Self::Published(status, false) => write!(f, "refused {:?}", named(status)),
            Self::Took(taken) => write!(f, "took {:?}", taken.as_ref().map(named)),
        }
    }
}

pub(super) fn made(cell: &StatusCell, call: Call) -> Gave {
    match call {
        Some(status) => Gave::Published(status, cell.publish(status)),
        TAKE => Gave::Took(cell.take()),
    }
}

/// Makes `call` and, where it reaches each place of `others`, the call planted there. A try of a lock that the
/// running thread holds is refused as a try of another thread's is, so each planted call overlaps `call` at its
/// place. `None` where `call` did not reach each place.
fn overlapped(
    cell: &StatusCell,
    call: Call,
    others: &[(Between, Call)],
) -> Option<(Gave, Vec<Gave>)> {
    let gave = Rc::new(RefCell::new(Vec::new()));
    PLANTED.set(
        (others.iter())
            .map(|&(place, other)| {
                let (cell, gave) = (cell.clone(), Rc::clone(&gave));
                let run = move || gave.borrow_mut().push(made(&cell, other));
                (place, Box::new(run) as Box<dyn FnOnce()>)
            })
            .collect(),
    );
    let own = made(cell, call);
    let reached = PLANTED.take().is_empty();
    reached.then(|| (own, gave.take()))
}

/// The rule of the status cell under one lock, where calls take effect one behind another: a final status waits
/// behind the other statuses, and each other status drops one of an earlier incarnation. Its runs publish no held
/// status that the cell keeps in the first slot, so the phase alone names a final status here. It lists each status
/// that a later one replaced, and reads off the whole list what the taken one tells of them ([`Status::replaced`]).
#[derive(Clone, Copy, Default)]
pub(super) struct OneLock {
    status: Option<Status>,
    last: Option<Status>,
    /// The incarnation of each status replaced since the last take, and whether it served, in their order.
    replaced: [Option<(Incarnation, bool)>; 8],
}

impl OneLock {
    pub(super) fn publish(&mut self, status: Status) {
        if status.phase == Phase::Held {
            self.last = Some(status);
            return;
        }
        if (self.last).is_some_and(|last| last.incarnation < status.incarnation) {
            self.last = None;
        }
        if let Some(old) = self.status.replace(status) {
            let free = self.replaced.iter_mut().find(|place| place.is_none());
            *free.expect("no run replaces more than eight") = Some((old.incarnation, old.served()));
        }
    }

    /// What `taken` tells of the statuses replaced ahead of it: how often the incarnation rises along them and it,
    /// behind the last that served, or behind the first where none did.
    fn told(&self, taken: &Status) -> Option<Replaced> {
        let run: Vec<_> = (self.replaced.iter().flatten().copied())
            .chain([(taken.incarnation, taken.served())])
            .collect();
        let served = run.iter().rposition(|&(_, served)| served);
        let behind = &run[served.unwrap_or(0)..];
        let starts = behind.windows(2).filter(|pair| pair[1].0 > pair[0].0);
        let told = Replaced {
            from: behind[0].0,
            served: served.is_some(),
            starts: starts.count() as u32,
        };
        let nothing = !told.served && (told.from, told.starts) == (taken.incarnation, 0);
        (!taken.served() && !nothing).then_some(told)
    }

    fn take(&mut self) -> Option<Status> {
        let Some(status) = self.status.take() else {
            return self.last.take();
        };
        let replaced = self.told(&status);
        self.replaced = Default::default();
        Some(Status { replaced, ..status })
    }

    /// Whether this cell gives what a call gave. A refused call has no effect, and a take that gave nothing can have
    /// been refused.
    pub(super) fn gave(&mut self, gave: &Gave) -> bool {
        match *gave {
            Gave::Published(status, accepted) => {
                if accepted {
                    self.publish(status);
                }
                true
            }
            Gave::Took(None) => true,
            Gave::Took(taken) => self.take() == taken,
        }
    }

    /// Whether this cell gives what `calls` gave in their order, and then `left`.
    pub(super) fn gives<'g>(
        mut self,
        calls: impl IntoIterator<Item = &'g Gave>,
        left: &[Status],
    ) -> bool {
        calls.into_iter().all(|gave| self.gave(gave))
            && std::iter::from_fn(|| self.take()).eq(left.iter().copied())
    }
}

/// Every sequence of at most `most` items of `alphabet`, the empty one first.
fn sequences<T: Copy>(alphabet: &[T], most: usize) -> Vec<Vec<T>> {
    let mut every = vec![vec![]];
    let mut from = 0;
    for _ in 0..most {
        let to = every.len();
        for at in from..to {
            for &item in alphabet {
                every.push([&every[at][..], &[item]].concat());
            }
        }
        from = to;
    }
    every
}

/// Overlapping calls of the cell give what a cell of one lock gives for one order of them, and leave what it leaves.
/// Every history of at most two publications of two incarnations' statuses and final statuses stands ahead of a
/// take or of a publication, and at most three calls stand at its places of [`Between`]: publications and takes
/// inside a take, since a park takes on the publisher's thread, and takes inside a publication. A publication is
/// refused only where its slot is held, which here is a final status's inside a take that holds the second. Each
/// planted call runs to its end on the one thread, so no run has two calls that each wait partway, or a load that
/// reads an older value than the last store.
#[test]
fn overlapping_calls_give_what_one_lock_gives_for_one_order_of_them() {
    use Between::{FirstLeft, FirstStored, FullRead, Raised, SecondTried};
    let publications = [starting_and_final(7), starting_and_final(8)]
        .concat()
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    let every = [&publications[..], &[TAKE]].concat();
    let at = |places: &[Between], calls: &[Call]| -> Vec<(Between, Call)> {
        let placed = |&place| calls.iter().map(move |&call| (place, call));
        places.iter().flat_map(placed).collect()
    };
    let order = [SecondTried, FullRead, FirstLeft, FirstStored, Raised];
    let rank = |place: Between| order.iter().position(|at| *at == place);
    let in_order = |others: &Vec<(Between, Call)>| others.is_sorted_by_key(|(at, _)| rank(*at));
    let planted = |places: &[Between], calls: &[Call], most: usize| -> Vec<Vec<(Between, Call)>> {
        let others = sequences(&at(places, calls), most);
        others.into_iter().filter(in_order).collect()
    };
    let in_a_take = planted(&[SecondTried, FullRead, FirstLeft], &every, 3);
    let in_a_publication = planted(&[FirstStored, Raised], &[TAKE], 3);
    let mut reached = 0;
    for before in sequences(&publications, 2) {
        for &call in &every {
            let inside = match call {
                TAKE => &in_a_take,
                Some(_) => &in_a_publication,
            };
            for others in inside {
                let (cell, mut one_lock) = (StatusCell::default(), OneLock::default());
                for &published in &before {
                    let gave = made(&cell, published);
                    assert!(matches!(gave, Gave::Published(_, true)), "alone: {gave:?}");
                    one_lock.gave(&gave);
                }
                let Some((own, gave)) = overlapped(&cell, call, others) else {
                    continue;
                };
                reached += 1;
                let left: Vec<Status> = std::iter::from_fn(|| cell.take()).collect();
                let ordered = (0..=gave.len()).any(|at| {
                    let (ahead, behind) = gave.split_at(at);
                    one_lock.gives(ahead.iter().chain([&own]).chain(behind), &left)
                });
                // Only the outer take holds a slot around a planted call: the second, where a final status waited.
                let held = matches!(call, TAKE) && one_lock.last.is_some();
                let accepted = |gave: &Gave, held: bool| {
                    let Gave::Published(status, false) = gave else {
                        return true;
                    };
                    held && status.phase == Phase::Held
                };
                let accepted =
                    accepted(&own, false) && gave.iter().all(|gave| accepted(gave, held));
                let places: Vec<Between> = others.iter().map(|(place, _)| *place).collect();
                assert!(
                    ordered && accepted && !cell.waiting(),
                    "behind {:?}: {own:?} with {gave:?} at {places:?}, and {:?} left",
                    before
                        .iter()
                        .map(|&call| made(&StatusCell::default(), call))
                        .collect::<Vec<_>>(),
                    left.iter()
                        .map(|&status| Gave::Took(Some(status)))
                        .collect::<Vec<_>>()
                );
            }
        }
    }
    // The figure, from the places and the calls. A take has three places, and up to three of five calls stand there in
    // the places' order: 1 + 5 * 3 + 25 * 6 + 125 * 10 = 1,416 plants behind each of 1 + 4 + 16 = 21 histories,
    // 29,736. A publication has takes alone planted. A final status passes no place: one plant for each of two behind
    // the 21, 42. A status passes both places behind the 13 histories that leave a final status waiting, with
    // 1 + 2 + 3 + 4 = 10 plants, and the first alone behind the other 8, with 4: 2 * (13 * 10 + 8 * 4) = 324.
    assert_eq!(reached, 29_736 + 42 + 324, "schedules");
}

/// A take beside a held second slot gives the status that waits in the first slot. It gives no final status, with
/// one waiting behind that status and with one waiting alone, and the final status stays for a later take.
#[test]
fn a_take_beside_a_held_second_slot_gives_the_first_slot_s_status_and_no_final_status() {
    let [starting, last] = starting_and_final(7);
    let cell = StatusCell::default();
    assert!(cell.publish(starting) && cell.publish(last));
    let second = cell.0.second.lock().unwrap();
    assert_eq!([cell.take(), cell.take()], [Some(starting), None]);
    drop(second);
    assert!(cell.waiting());
    assert_eq!((cell.take(), cell.waiting()), (Some(last), false));
}

/// The cell accepts a successor's `Starting` status at each of the three places of a take of a lone waiting final
/// status. The final status is an earlier incarnation's, and each place stands ahead of the take's look at the
/// superseded incarnation, so no take gives it: the takes give the successor's status alone, and nothing where the
/// publisher's own take has it back ahead of them.
#[test]
fn a_successor_s_status_is_accepted_at_each_place_of_a_take_of_a_lone_final_status() {
    let [_, last] = starting_and_final(7);
    let [successor, _] = starting_and_final(8);
    let publish = Some(successor);
    for place in [Between::SecondTried, Between::FullRead, Between::FirstLeft] {
        for (calls, given) in [(&[publish][..], &[successor][..]), (&[publish, TAKE], &[])] {
            let cell = StatusCell::default();
            assert!(cell.publish(last));
            let others: Vec<_> = calls.iter().map(|&call| (place, call)).collect();
            let (own, gave) = overlapped(&cell, TAKE, &others).expect("the take passes it");
            assert!(
                matches!(gave[0], Gave::Published(_, true)),
                "{place:?}: {gave:?}"
            );
            if let Some(back) = gave.get(1) {
                let own = matches!(back, Gave::Took(Some(status)) if *status == successor);
                assert!(own, "{place:?}: the publisher {back:?}");
            }
            let Gave::Took(taken) = own else {
                unreachable!("the call is a take");
            };
            let taken: Vec<Status> = [taken, cell.take(), cell.take()]
                .into_iter()
                .flatten()
                .collect();
            assert_eq!(
                (&taken[..], cell.waiting()),
                (given, false),
                "{place:?}: {gave:?}"
            );
        }
    }
}

/// A take that a publication into the first slot refuses gives nothing, and a take behind that publication gives
/// what waits: the published status, and no final status, which the publication itself drops here.
#[test]
fn a_take_refused_by_a_publication_leaves_its_status_to_the_next_take() {
    let [_, last] = starting_and_final(7);
    let [successor, _] = starting_and_final(8);
    for place in [Between::FirstStored, Between::Raised] {
        let cell = StatusCell::default();
        assert!(cell.publish(last));
        let gave = overlapped(&cell, Some(successor), &[(place, TAKE)]);
        let refused = matches!(&gave, Some((Gave::Published(_, true), gave)) if matches!(gave[..], [Gave::Took(None)]));
        assert!(refused, "{place:?}: {gave:?}");
        assert_eq!(
            (cell.take(), cell.waiting()),
            (Some(successor), false),
            "{place:?}"
        );
    }
}

/// A final status that the cell takes behind a later incarnation's status is not superseded, also where that status
/// superseded one ahead of it: two takes give both, in the slots' order. A successor of both supersedes it. The
/// incarnation's whole value orders the three: they are one process's by its id, and the low half of each value is
/// below that of the one ahead.
#[test]
fn a_final_status_published_behind_a_later_incarnation_s_status_waits_behind_it() {
    let of = |status: Status, at: u64| Status {
        incarnation: Incarnation::new((at << 32) + 9 - at).unwrap(),
        ..status
    };
    let [starting, last] = starting_and_final(7);
    let (late, starting, successor) = (of(last, 1), of(starting, 2), of(starting, 3));
    let cell = StatusCell::default();
    assert!(cell.publish(late) && cell.publish(starting) && cell.publish(late));
    assert_eq!([cell.take(), cell.take()], [Some(starting), Some(late)]);
    assert!(cell.publish(starting) && cell.publish(late) && cell.publish(successor));
    let replaced = Some(Replaced {
        from: starting.incarnation,
        served: false,
        starts: 1,
    });
    let successor = Status {
        replaced,
        ..successor
    };
    assert_eq!((cell.take(), cell.waiting()), (Some(successor), false));
}

/// A range's loop takes each status from its owner's cell and publishes it to the range's. What the status tells goes
/// on with it: as it is into an empty slot, and joined to what an untaken status tells in its place. A cell that
/// writes the field anew at each publication loses the start, or the service, that the first cell replaced.
#[test]
fn a_status_taken_from_one_cell_tells_as_much_in_the_next() {
    let [earlier, first, second] = [6, 7, 8].map(|pid| starting_and_final(pid)[0]);
    let serving = Status {
        phase: Phase::Serving,
        tenure: ShardGeneration::new(3).zip(ActivatedEpoch::new(4)),
        ..first
    };
    for (replaced, from, served, starts) in [(first, earlier, false, 2), (serving, first, true, 1)]
    {
        let (owner, range) = (StatusCell::default(), StatusCell::default());
        assert!(owner.publish(replaced) && owner.publish(second));
        let taken = owner.take().unwrap();
        assert!(range.publish(taken));
        assert_eq!(range.take(), Some(taken));
        assert!(range.publish(earlier) && range.publish(taken));
        let from = from.incarnation;
        let told = Some(Replaced {
            from,
            served,
            starts,
        });
        assert_eq!(range.take().unwrap().replaced, told);
    }
}

#[test]
fn each_message_kind_writes_its_kind_byte_after_the_version() {
    let kinds: Vec<_> = (every_message().iter())
        .map(|message| {
            let bytes = encoded(message);
            (bytes[..2].to_vec(), bytes[2])
        })
        .collect();
    assert!(
        kinds
            .iter()
            .all(|(version, _)| version == &VERSION.to_be_bytes())
    );
    let mut seen: Vec<u8> = kinds.iter().map(|(_, kind)| *kind).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen,
        [1, 2, 3, 4],
        "status 1, nominate 2, peer 3, request 4"
    );
    let status = (every_message().into_iter())
        .find(|message| matches!(message, Message::Status(_)))
        .unwrap();
    assert_eq!(encoded(&status)[2], 1);
    let nominate = Message::Inbound(messages()[0]);
    assert_eq!(encoded(&nominate)[2], 2);
    let peer = Message::Inbound(messages()[2]);
    assert_eq!(encoded(&peer)[2], 3);
    let request = Message::Inbound(messages()[5]);
    assert_eq!(encoded(&request)[2], 4);
}

/// A status carries its incarnation big-endian at its offset, and a version-1 encoding refuses by its version ahead
/// of its fields, its length and its kind.
#[test]
fn a_status_carries_its_incarnation_at_its_offset_and_a_version_1_reader_s_bytes_refuse() {
    let status = Status {
        incarnation: Incarnation::new(0x0102_0304_0506_0708).unwrap(),
        ..full(Phase::Serving, None)
    };
    let bytes = encoded(&Message::Status(Box::new(status)));
    assert_eq!(
        bytes[INCARNATION_AT..INCARNATION_AT + 8],
        [1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(bytes[10..14], u32::MAX.to_be_bytes(), "the pid before it");
    let mut older = bytes.clone();
    older[..2].copy_from_slice(&1u16.to_be_bytes());
    assert_eq!(decode(&older), Err(LinkError::Version));
    // Each input also fails one later check, so `Version` shows the version compared ahead of that check.
    let mut unlabeled = older.clone();
    unlabeled[3] = 0;
    assert_eq!(
        decode(&unlabeled),
        Err(LinkError::Version),
        "phase 0, which a field read refuses"
    );
    let mut short = older.clone();
    short.drain(INCARNATION_AT..INCARNATION_AT + 8);
    assert_eq!(
        decode(&short),
        Err(LinkError::Version),
        "the length without the incarnation"
    );
    assert_eq!(
        decode(&[0, 1, 0]),
        Err(LinkError::Version),
        "a header of kind 0"
    );
}

/// What a status replaced stays in its process: no byte of its encoding tells it, and the decoded status tells of
/// none.
#[test]
fn no_byte_of_a_status_carries_what_it_replaced() {
    let plain = full(Phase::Withdrawn, None);
    let replaced = Some(Replaced {
        from: incarnation(7),
        served: true,
        starts: 2,
    });
    let bytes = encoded(&Message::Status(Box::new(Status { replaced, ..plain })));
    let message = Message::Status(Box::new(plain));
    assert_eq!(bytes, encoded(&message));
    assert_eq!(decode(&bytes), Ok(message));
}

/// The fixed bytes test `encoded` and `decode` independently against the stored layout of a nomination, a peer read
/// and a status. A round trip passes if `encoded` and `decode` agree on the same incorrect layout.
#[test]
fn each_message_encodes_its_stored_bytes() {
    let owner = [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28];
    let named = target(0x1112_1314, u64::from_be_bytes(owner), 0x3132_3334);
    let target_bytes = [
        &[0, 0, 0, 0, 0x11, 0x12, 0x13, 0x14][..],
        &owner,
        &[0x31, 0x32, 0x33, 0x34],
    ]
    .concat();
    let shard = Shard::new(0x0102_0304).unwrap();

    let nominate = Message::Inbound(Inbound::Nominate(Revalidated {
        shard,
        target: named,
        until_us: 0x4142_4344_4546_4748,
    }));
    let stored = [
        &[0, 17, 2][..],
        &[0x01, 0x02, 0x03, 0x04],
        &target_bytes,
        &[0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48],
    ]
    .concat();
    assert_eq!(stored.len(), NOMINATE_LEN);
    assert_eq!(encoded(&nominate), stored);
    assert_eq!(decode(&stored), Ok(nominate));

    let peer = Message::Inbound(Inbound::Peer {
        read_at: Some(0x5152_5354_5556_5758),
    });
    let stored = [
        &[0, 17, 3, 1][..],
        &[0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58],
    ]
    .concat();
    assert_eq!(stored.len(), PEER_LEN);
    assert_eq!(encoded(&peer), stored);
    assert_eq!(decode(&stored), Ok(peer));

    let status = Message::Status(Box::new(Status {
        tenure: Some((
            ShardGeneration::new(0x6162_6364).unwrap(),
            ActivatedEpoch::new(0x7172_7374).unwrap(),
        )),
        target: Some(named),
        report_age_us: Some(0x8182_8384_8586_8788),
        read_age_us: Some(0x9192_9394_9596_9798),
        io: 0xa1a2_a3a4_a5a6_a7a8,
        completions: 0xb1b2_b3b4_b5b6_b7b8,
        pending: 0xc1c2_c3c4_c5c6_c7c8,
        other_version_frames: 0xf1f2_f3f4_f5f6_f7f8,
        sampled_us: Some(0xe1e2_e3e4_e5e6_e7e8),
        ended: Some(Ended::Rerun),
        ..Status::idle(
            shard,
            volume(),
            (
                0x0a0b_0c0d,
                Incarnation::new(0xd1d2_d3d4_d5d6_d7d8).unwrap(),
            ),
            Phase::Serving,
        )
    }));
    let stored = [
        &[0, 17, 1][..],
        &[5, 0x2f, 2],
        &[0x01, 0x02, 0x03, 0x04],
        &[0x0a, 0x0b, 0x0c, 0x0d],
        &[0xd1, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8],
        &[21],
        b"vol-0123456789abcdef0",
        &[0, 0, 0, 0, 0x61, 0x62, 0x63, 0x64],
        &[0x71, 0x72, 0x73, 0x74],
        &target_bytes,
        &[0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88],
        &[0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98],
        &[0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8],
        &[0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8],
        &[0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8],
        &[0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8],
        &[0; crate::failover::report::ENTRY_LEN],
        &[0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8],
    ]
    .concat();
    assert_eq!(stored.len(), STATUS_LEN);
    assert_eq!(encoded(&status), stored);
    assert_eq!(decode(&stored), Ok(status));
}

/// `Incarnation::next` assigns the clock reading, or one above the last incarnation where that is greater, and
/// refuses zero with no last incarnation and a last incarnation at the top of its range.
#[test]
fn the_next_incarnation_exceeds_the_last_and_follows_the_clock() {
    let at = |value| Incarnation::new(value).unwrap();
    let next = |last: Option<u64>, now| Incarnation::next(last.map(at), now).map(Incarnation::get);
    assert_eq!(next(None, 5), Some(5));
    assert_eq!(next(None, 0), None);
    assert_eq!(next(Some(9), 5), Some(10), "one above the last");
    assert_eq!(next(Some(9), 20), Some(20), "the clock past the last");
    assert_eq!(next(Some(9), 10), Some(10));
    assert_eq!(next(Some(u64::MAX - 1), 0), Some(u64::MAX));
    assert_eq!(next(Some(u64::MAX), u64::MAX), None);
    assert_eq!(Incarnation::new(0), None);
}

#[test]
fn a_retried_older_nomination_leaves_the_newer_witness_queued() {
    let link = Link::default();
    let [older, newer] = [messages()[0], messages()[1]];
    assert!(link.inbox.deliver(newer));
    assert!(
        link.inbox.deliver(older),
        "the older witness counts as handled"
    );
    let mut drained = Vec::new();
    link.inbox.drain(|message| drained.push(message));
    assert_eq!(drained, [newer], "the witness with the later expiry stays");
}

#[test]
fn a_version_11_status_decodes_the_end_labels_of_schema_10_and_refuses_an_ended_exit() {
    use crate::failover::report::{
        ENTRY_9, ENTRY_10, ENTRY_LEN, EndedExit, Exit, ExitOperation, ExitStatus, VolumeEntry,
    };
    let status = full(Phase::Serving, Some(Ended::Rerun));
    let entry = status.entry.unwrap();
    let sealed = encoded(&Message::Status(Box::new(status)));
    assert_eq!(sealed[..2], 17_u16.to_be_bytes());
    let head = sealed.len() - ENTRY_LEN - 8;
    let earlier = |version: u16, entry: &[u8]| {
        let mut bytes = sealed[..head].to_vec();
        bytes[..2].copy_from_slice(&version.to_be_bytes());
        bytes.extend(entry);
        bytes
    };
    let former = earlier(10, &entry.encode_as::<ENTRY_9>().unwrap());
    let eleven = earlier(11, &entry.encode_as::<ENTRY_10>().unwrap());
    let uncounted = Status {
        other_version_frames: 0,
        ..status
    };
    let same = Message::Status(Box::new(uncounted));
    assert_eq!(decode(&former), Ok(same.clone()));
    assert_eq!(decode(&eleven), Ok(same));
    let ending = super::HEADER + 2;
    for (code, label) in [(9, Ended::RoleChanged), (10, Ended::Takeover)] {
        let labelled = Status {
            ended: Some(label),
            ..status
        };
        let bytes = encoded(&Message::Status(Box::new(labelled)));
        assert_eq!(bytes[ending], code, "{label:?}");
        assert_eq!(decode(&bytes), Ok(Message::Status(Box::new(labelled))));
        let mut read = eleven.clone();
        read[ending] = code;
        let labelled = Status {
            ended: Some(label),
            ..uncounted
        };
        assert_eq!(decode(&read), Ok(Message::Status(Box::new(labelled))));
        let mut refused = former.clone();
        refused[ending] = code;
        assert_eq!(decode(&refused), Err(LinkError::Field), "{label:?}");
    }
    for bytes in [&eleven, &sealed] {
        let mut past = bytes.clone();
        past[ending] = 11;
        assert_eq!(decode(&past), Err(LinkError::Field));
    }
    let kept = VolumeEntry {
        ended_exit: Some(EndedExit {
            exit: Exit {
                operation: ExitOperation::new([7; 16]).unwrap(),
                status: ExitStatus::Exited,
            },
            tenure: entry.tenure.unwrap_or(status.tenure.unwrap()),
            withdrawal: None,
        }),
        ..entry
    };
    let carrying = earlier(11, &kept.encode_as::<ENTRY_10>().unwrap());
    assert_eq!(decode(&carrying), Err(LinkError::Field));
    let mut carrying = sealed[..head].to_vec();
    carrying.extend(kept.encode_as::<ENTRY_LEN>().unwrap());
    carrying.extend(&sealed[sealed.len() - 8..]);
    assert_eq!(decode(&carrying), Err(LinkError::Field));
    assert_eq!(decode(&sealed), Ok(Message::Status(Box::new(status))));
    let carried = Status {
        entry: Some(kept),
        ..status
    };
    let mut out = vec![0; STATUS_LEN];
    assert_eq!(encode_status(&carried, &mut out), Err(LinkError::Field));
    assert_eq!(out, vec![0; STATUS_LEN]);
}

#[test]
fn an_inbound_message_is_written_under_each_version_the_link_reads_and_under_no_other() {
    use super::{READS, version_of};
    use crate::failover::report::{ENTRY_9, ENTRY_10, ENTRY_11, ENTRY_LEN};
    let status = full(Phase::Standby, None);
    let sealed = encoded(&Message::Status(Box::new(status)));
    let head = sealed.len() - ENTRY_LEN - 8;
    let uncounted = Status {
        other_version_frames: 0,
        ..status
    };
    let mut earlier = sealed[..head].to_vec();
    earlier[..2].copy_from_slice(&10_u16.to_be_bytes());
    earlier.extend(status.entry.unwrap().encode_as::<ENTRY_9>().unwrap());
    let mut eleven = sealed[..head].to_vec();
    eleven[..2].copy_from_slice(&11_u16.to_be_bytes());
    eleven.extend(status.entry.unwrap().encode_as::<ENTRY_10>().unwrap());
    for bytes in [&earlier, &eleven] {
        assert_eq!(decode(bytes), Ok(Message::Status(Box::new(uncounted))));
    }
    let mut twelve = sealed[..head].to_vec();
    twelve[..2].copy_from_slice(&12_u16.to_be_bytes());
    twelve.extend(status.entry.unwrap().encode_as::<ENTRY_11>().unwrap());
    twelve.extend(&sealed[sealed.len() - 8..]);
    assert_eq!(twelve.len() + 25 + 38 + 86 + 28, sealed.len());
    assert_eq!(decode(&twelve), Ok(Message::Status(Box::new(status))));
    let last = sealed.len() - 8;
    assert_eq!(sealed.len(), super::STATUS_MOST);
    assert_eq!(sealed[last - 28..last], [255; 28]);
    let mut sixteen = [&sealed[..last - 28], &sealed[last..]].concat();
    sixteen[..2].copy_from_slice(&16_u16.to_be_bytes());
    assert_eq!(decode(&sixteen), Ok(Message::Status(Box::new(status))));
    let entry = status.entry.unwrap();
    assert_eq!((entry.read_errors, entry.write_errors), (None, None));
    assert_eq!(sealed[head + 571..head + 573], [255, 255]);
    // A version-14 status has the bytes of a version-15 one behind its version field.
    let [fourteen, fifteen] = [14_u16, 15].map(|version| {
        let mut bytes = [&sealed[..head + 611], &sealed[sealed.len() - 8..]].concat();
        bytes[..2].copy_from_slice(&version.to_be_bytes());
        bytes
    });
    for bytes in [&fourteen, &fifteen] {
        assert_eq!(decode(bytes), Ok(Message::Status(Box::new(status))));
    }
    assert_eq!(
        [
            &earlier, &eleven, &twelve, &fourteen, &fifteen, &sixteen, &sealed
        ]
        .map(|bytes| version_of(bytes)),
        [Ok(10), Ok(11), Ok(12), Ok(14), Ok(15), Ok(16), Ok(17)]
    );
    let witness = Revalidated {
        shard: Shard::new(7).unwrap(),
        target: target(3, 2, 4),
        until_us: 0x0102_0304_0506_0708,
    };
    let request = Request::new(&[0xAB, 0xCD, 0xEF]).unwrap();
    for version in [10_u16, 11, 12, 13, 14, 15, 16, 17] {
        let low = version.to_be_bytes()[1];
        let mut nominate = vec![0, low, 2];
        nominate.extend(7_u32.to_be_bytes());
        nominate.extend(3_u64.to_be_bytes());
        nominate.extend(2_u64.to_be_bytes());
        nominate.extend(4_u32.to_be_bytes());
        nominate.extend(0x0102_0304_0506_0708_u64.to_be_bytes());
        let rows = [
            (Inbound::Nominate(witness), nominate),
            (
                Inbound::Request(request),
                vec![0, low, 4, 0, 3, 0xAB, 0xCD, 0xEF],
            ),
            (
                Inbound::Peer { read_at: Some(9) },
                vec![0, low, 3, 1, 0, 0, 0, 0, 0, 0, 0, 9],
            ),
        ];
        for (message, expected) in rows {
            let mut out = [0; NOMINATE_LEN];
            let len = encode(&message, version, &mut out).unwrap();
            assert_eq!(out[..len], expected[..], "{message:?} at {version}");
            assert_eq!(decode(&out[..len]), Ok(Message::Inbound(message)));
        }
    }
    let mut out = [0; PEER_LEN];
    let peer = Inbound::Peer { read_at: Some(9) };
    for version in [READS.0 - 1, READS.1 + 1] {
        assert_eq!(
            encode(&peer, version, &mut out),
            Err(LinkError::Version),
            "{version}"
        );
        assert_eq!(out, [0; PEER_LEN], "{version}");
        let mut unread = earlier.clone();
        unread[..2].copy_from_slice(&version.to_be_bytes());
        assert_eq!(version_of(&unread), Err(LinkError::Version), "{version}");
    }
    assert_eq!(version_of(&[0]), Err(LinkError::Length));
}

#[test]
fn the_link_s_label_tables_and_status_length_change_only_with_its_version() {
    let labels: Vec<String> = (super::PHASES.iter().map(|phase| format!("{phase:?}")))
        .chain(super::ENDINGS.iter().map(|ended| format!("{ended:?}")))
        .collect();
    let pinned = "Starting Recovering Held Standby Serving Withdrawn Closing Parked \
                  Stopped Rerun Held Deposed Retire Refused Retired Fault RoleChanged Takeover";
    assert_eq!(
        (VERSION, STATUS_LEN, labels.join(" ").as_str()),
        (17, 3 + 3 + 4 + 4 + 8 + 22 + 12 + 20 + 7 * 8 + 725, pinned),
        "a label table or the status length of the link changed: the link's version moves with it, and this pin \
         moves with the version"
    );
}

const FORMER_STATUS: &str = include_str!("../failover/fixtures/link-version-10-status.hex");

#[test]
fn the_version_10_writer_s_status_frame_decodes_to_the_status_that_writer_encoded() {
    let stated = Status {
        tenure: Some((
            ShardGeneration::new(0x0102).unwrap(),
            ActivatedEpoch::new(0x0304).unwrap(),
        )),
        target: Some(target(0x0506, 0x0708, 0x090a)),
        report_age_us: Some(0x0b0c),
        read_age_us: Some(0x0d0e),
        io: 0x0f10,
        completions: 0x1112,
        pending: 0x1314,
        entry: Some(crate::failover::report::VolumeEntry {
            read_defects: Some(0x21),
            served: Some(0x22),
            ..bare("vol-0b", RecordedRole::Owner)
        }),
        sampled_us: Some(0x1516),
        ended: Some(Ended::Rerun),
        ..Status::idle(
            Shard::new(0x1718).unwrap(),
            volume(),
            (0x191a, Incarnation::new(0x1b1c).unwrap()),
            Phase::Serving,
        )
    };
    let frame = crate::failover::report::tests::unhex(FORMER_STATUS.trim());
    assert_eq!(frame[..3], [0, 10, 1]);
    assert_eq!(super::version_of(&frame), Ok(10));
    assert_eq!(decode(&frame), Ok(Message::Status(Box::new(stated))));
    let again = encoded(&Message::Status(Box::new(stated)));
    assert_eq!(again[..3], [0, 17, 1]);
    assert_eq!(
        again.len() - frame.len(),
        crate::failover::report::ENTRY_LEN - crate::failover::report::ENTRY_9 + 8
    );
}

#[test]
fn a_suspended_end_of_each_version_that_has_the_label_declares_no_hold() {
    use crate::failover::report::{
        ENTRY_9, ENTRY_10, ENTRY_11, ENTRY_12, ENTRY_13, ENTRY_15, ENTRY_LEN, VolumeEntry,
        Withdrawal,
    };
    use crate::failover::serving::State;
    use crate::host::agent::tests::healthy_behind;
    let shard = Shard::new(7).unwrap();
    let own = |tenure| Status {
        tenure,
        entry: Some(VolumeEntry {
            tenure,
            serving: Some(State::Withdrawn),
            withdrawal: Some(Withdrawal::Suspend),
            ..bare("vol-0b", RecordedRole::Owner)
        }),
        ended: Some(Ended::Held),
        ..Status::idle(
            shard,
            VolumeId::new("vol-0b").unwrap(),
            run(1),
            Phase::Withdrawn,
        )
    };
    let served = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(4).unwrap(),
    );
    for status in [own(None), own(Some(served))] {
        let sealed = encoded(&Message::Status(Box::new(status)));
        let head = sealed.len() - ENTRY_LEN - 8;
        let entry = status.entry.unwrap();
        let frame = |version: u16, entry: &[u8], counts: &[u8]| {
            let mut bytes = [&sealed[..head], entry, counts].concat();
            bytes[..2].copy_from_slice(&version.to_be_bytes());
            bytes
        };
        let counts = &sealed[sealed.len() - 8..];
        let thirteen = entry.encode_as::<ENTRY_13>().unwrap();
        for (version, bytes) in [
            (12, &entry.encode_as::<ENTRY_11>().unwrap()[..]),
            (13, &entry.encode_as::<ENTRY_12>().unwrap()[..]),
            (14, &thirteen[..]),
            (15, &thirteen[..]),
            (16, &entry.encode_as::<ENTRY_15>().unwrap()[..]),
        ] {
            let read = decode(&frame(version, bytes, counts));
            assert_eq!(read, Ok(Message::Status(Box::new(status))), "{version}");
            let Ok(Message::Status(read)) = read else {
                unreachable!()
            };
            assert!(healthy_behind(&read), "{version}: {:?}", status.tenure);
        }
        let last_label = VolumeEntry {
            withdrawal: Some(Withdrawal::HolderVolume),
            ..entry
        };
        for (version, bytes) in [
            (10, &last_label.encode_as::<ENTRY_9>().unwrap()[..]),
            (11, &last_label.encode_as::<ENTRY_10>().unwrap()[..]),
        ] {
            let mut bytes = frame(version, bytes, &[]);
            assert!(decode(&bytes).is_ok(), "{version}: premise");
            assert_eq!(bytes[head + 38] + 1, sealed[head + 38], "{version}");
            bytes[head + 38] += 1;
            let read = decode(&bytes);
            assert!(matches!(read, Err(LinkError::Entry(_))), "{version}");
        }
        let bare = Status {
            entry: None,
            ..status
        };
        assert!(!healthy_behind(&bare), "the same end with no entry");
    }
}

const ELEVENTH_STATUS: &str = include_str!("../failover/fixtures/link-version-11-status.hex");

#[test]
fn the_version_11_writer_s_status_frame_decodes_to_the_status_that_writer_encoded() {
    let stated = Status {
        tenure: Some((
            ShardGeneration::new(0x0102).unwrap(),
            ActivatedEpoch::new(0x0304).unwrap(),
        )),
        target: Some(target(0x0506, 0x0708, 0x090a)),
        report_age_us: Some(0x0b0c),
        read_age_us: Some(0x0d0e),
        io: 0x0f10,
        completions: 0x1112,
        pending: 0x1314,
        entry: Some(crate::failover::report::VolumeEntry {
            read_defects: Some(0x21),
            served: Some(0x22),
            ..bare("vol-0b", RecordedRole::Owner)
        }),
        sampled_us: Some(0x1516),
        ended: Some(Ended::Takeover),
        ..Status::idle(
            Shard::new(0x1718).unwrap(),
            volume(),
            (0x191a, Incarnation::new(0x1b1c).unwrap()),
            Phase::Serving,
        )
    };
    let frame = crate::failover::report::tests::unhex(ELEVENTH_STATUS.trim());
    assert_eq!(frame[..3], [0, 11, 1]);
    assert_eq!(super::version_of(&frame), Ok(11));
    assert_eq!(decode(&frame), Ok(Message::Status(Box::new(stated))));
    let again = encoded(&Message::Status(Box::new(stated)));
    assert_eq!(again[..3], [0, 17, 1]);
    assert_eq!(
        again.len() - frame.len(),
        crate::failover::report::ENTRY_LEN - crate::failover::report::ENTRY_10 + 8
    );
}
