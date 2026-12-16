//! In the two-peer PUT scene, peer 1 floods the owner while client 0 runs one transfer. Peer 1's frames are
//! scripted and client 0 is the production client. Each case counts the owner turns of client 0's transfer
//! with the flood and with none. The scene's multiplexer hands each link half of a receive batch, so peer 1
//! delivers at most `batch / 2` datagrams a turn. A case prints its rows when `OUTSIDE_FLOOD` is set.

use std::collections::BTreeMap;

use crate::sim::round::Actor;

use super::adapters::{FRAGMENT, upload};
use super::datagram::MAX_DATAGRAM;
use super::fetch::Outcome;
use super::frame::{Kind, Status};
use super::owner::{DropReason, OwnerConfig};
use super::owner_tests::{LEND_SLOTS, OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, cancel, error, prepare, request, scene_with};
use super::requests::RequestId;
use super::upload::UploadOutcome;

fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

const FLOODER: usize = 1;
const FLOOD_NAME: u8 = 5;
const NAME: u8 = 6;
const ABSENT: u8 = 90;
/// Fragments of one upload window under the fixture's owner configuration.
const WINDOW: usize = 4;

/// Where the owner keeps the fragments the flooding peer resends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// In the lane ring, where the owner compares a resend's bytes.
    Held,
    /// On the device, where the owner compares a resend's tag.
    Consumed,
}

#[derive(Debug, Clone, Copy)]
struct Flood {
    copy_bytes: usize,
    /// The owner's receive batch; each link takes half.
    batch: u32,
    /// Full-fragment resends the flooding peer hands its link each turn.
    resends_a_turn: usize,
    kept: Kept,
    /// GETs of an absent key the flooding peer hands its link each turn.
    gets_a_turn: usize,
    /// BEGINs of fresh keys the flooding peer hands its link each turn.
    begins_a_turn: usize,
    object_fragments: usize,
    wait_us: u64,
    /// Client 0 uploads its object before the flood and reads it back beside the flood.
    reads: bool,
    /// The turn at which the flooding peer cancels its upload and goes on resending.
    cancels_at: Option<u64>,
    /// Milliseconds the flooding peer's BEGIN asks for its upload.
    flood_wait_ms: u32,
    /// The multiplexer hands a link every slot of a receive batch the earlier link left.
    lends_slots: bool,
    /// The first turn and the count of the turns in which the device completes no command.
    stall: Option<(u64, u64)>,
    /// The turn at which client 0 starts a GET of the key it uploads; ten turns later it starts a GET of the
    /// scene's resident object. Each waits 100 ms.
    probes_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// The outcome of client 0's upload beside the flood, `None` at the turn cap and in a row that reads.
    upload: Option<UploadOutcome>,
    /// The outcome of client 0's read beside the flood, `None` at the turn cap and in a row that uploads.
    read: Option<Outcome>,
    /// Counts turns from the start of client 0's transfer beside the flood until the transfer produces an
    /// outcome or the count reaches the turn cap.
    turns: u64,
    resends_sent: u64,
    /// PUT DATA frames the PUT core refused in those turns.
    declined: u64,
    /// Bytes the copy budget debited in those turns.
    debited: u64,
    /// Turns whose debit left less than one fragment of the budget.
    spent_turns: u64,
    /// The copy budget's debit in each of the first 40 of those turns.
    first_debits: Vec<usize>,
    flood_errors: Vec<Status>,
    /// Frames the owner sent the flooding peer in those turns, by kind and status.
    answers: BTreeMap<String, u64>,
    /// Client 0's key reads back as its object.
    exact: bool,
    /// A second upload of client 0, begun once the flood stopped, published.
    recovered: bool,
    /// Client 0's GET of the key under upload and its GET of the resident object: each one's outcome, or its
    /// refusal at the client, and the turns it took.
    probes: Vec<String>,
    /// The PUT core's counts over those turns: consume passes that waited for a write command, write commands
    /// submitted, and PUTs published, timed out and cancelled.
    put: [u64; 5],
}

fn config(flood: Flood) -> OwnerConfig {
    OwnerConfig {
        batch: flood.batch,
        put: PutConfig {
            copy_bytes: flood.copy_bytes,
            ..OWNER.put
        },
        ..OWNER
    }
}

/// One turn: client 0's poll, then the links, the device and the owner.
fn turn(scene: &mut Scene<'_, '_>) {
    scene.turn_with(&mut [(Actor::Client(0), &mut |clients, _, now| {
        let _ = clients[0].poll(now);
    })]);
}

/// One turn in which the device completes no command: client 0's poll, then the links and the owner.
fn stalled_turn(scene: &mut Scene<'_, '_>) {
    let now = scene.turn * 100;
    let _ = scene.clients[0].poll(now);
    scene.polls(1);
}

/// Brings the flooding peer's upload to READY and delivers the fragments it will resend: fragments 1 to 3, held
/// in the lane ring while fragment 0 is absent, or fragments 0 to 3 of a six-fragment object, consumed.
fn arm(scene: &mut Scene<'_, '_>, kept: Kept, wait_ms: u32) -> (u64, u64, Vec<u8>, Vec<u32>) {
    let at = request(1, 1);
    let (count, indexes) = match kept {
        Kept::Held => (WINDOW, 1..WINDOW as u32),
        Kept::Consumed => (WINDOW + 2, 0..WINDOW as u32),
    };
    let object = payload(count * FRAGMENT, 41);
    let begin = scene.frame(FLOODER, Kind::PutBegin, at, FLOOD_NAME, |header| {
        header.remaining_ms = wait_ms;
    });
    let serial = scene.one(FLOODER, &begin).allocation;
    let shape = prepare(serial, object.len() as u32, 60_000);
    let header = scene.frame(FLOODER, Kind::PutPrepare, at, FLOOD_NAME, shape);
    assert_eq!(scene.one(FLOODER, &header).kind, Kind::PutReady);
    let indexes: Vec<u32> = indexes.collect();
    for &index in &indexes {
        let (header, body) = scene.fragment_from(FLOODER, at, serial, FLOOD_NAME, &object, index);
        scene.inject_edited(FLOODER, &header, &body, |_| {});
    }
    for _ in 0..8 {
        turn(scene);
    }
    let errors: Vec<_> = scene.replies(FLOODER).iter().filter_map(error).collect();
    assert_eq!(errors, [], "the flooding peer's upload is open");
    (at, serial, object, indexes)
}

fn piece(object: &[u8], index: u32) -> &[u8] {
    let start = index as usize * FRAGMENT;
    &object[start..object.len().min(start + FRAGMENT)]
}

/// Supplies the fragments of `object` from `next` on that client 0's source slots take, and returns the next
/// index to supply.
fn supply(scene: &mut Scene<'_, '_>, id: RequestId, object: &[u8], mut next: u32) -> u32 {
    let count = object.len().div_ceil(FRAGMENT) as u32;
    while next < count
        && scene.clients[0]
            .supply(id, next, piece(object, next))
            .is_ok()
    {
        next += 1;
    }
    next
}

/// Client 0's upload of `object` under key `name` with no flood: its outcome within 400 turns.
fn quiet_upload(scene: &mut Scene<'_, '_>, name: u8, object: &[u8]) -> Option<UploadOutcome> {
    let id = upload(scene, name, object, 200_000);
    let mut next = 0;
    for _ in 0..400 {
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
        next = supply(scene, id, object, next);
        turn(scene);
    }
    scene.clients[0].put_outcome(id)
}

fn put_counts(scene: &Scene<'_, '_>) -> [u64; 5] {
    let report = scene.owner.put_report();
    [
        report.command_waits,
        report.write_commands,
        report.published,
        report.failed_timed_out,
        report.cancelled,
    ]
}

fn declined(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.report().dropped_by[DropReason::Declined as usize]
}

/// One GET of client 0 beside the flood: its label, the turn it started, its handle or its refusal at the
/// client, and its outcome with the turns it took.
type Probe = (&'static str, u64, Result<RequestId, String>, Option<String>);

/// The flooding peer's frames of one turn, handed to its link.
struct Frames {
    at: u64,
    serial: u64,
    object: Vec<u8>,
    kept: Vec<u32>,
    resends_sent: u64,
    generation: u64,
}

impl Frames {
    fn send(&mut self, scene: &mut Scene<'_, '_>, flood: Flood) {
        for _ in 0..flood.resends_a_turn {
            let index = self.kept[self.resends_sent as usize % self.kept.len()];
            let (header, body) = scene.fragment_from(
                FLOODER,
                self.at,
                self.serial,
                FLOOD_NAME,
                &self.object,
                index,
            );
            scene.inject_edited(FLOODER, &header, &body, |_| {});
            self.resends_sent += 1;
        }
        // Wire slot 1 carries the flooding peer's upload.
        for _ in 0..flood.gets_a_turn {
            self.generation += 1;
            let slot = [0, 2, 3][self.generation as usize % 3];
            let header = scene.get(FLOODER, request(slot, self.generation), ABSENT);
            scene.inject(FLOODER, &header);
        }
        for _ in 0..flood.begins_a_turn {
            self.generation += 1;
            let slot = [0, 2, 3][self.generation as usize % 3];
            let name = 100 + (self.generation % 100) as u8;
            let begin = request(slot, self.generation);
            let header = scene.frame(FLOODER, Kind::PutBegin, begin, name, |_| {});
            scene.inject(FLOODER, &header);
        }
    }
}

/// Sets the multiplexer's slot lending on this thread and clears it on drop.
struct Lending;

impl Lending {
    fn set(on: bool) -> Self {
        LEND_SLOTS.set(on);
        Self
    }
}

impl Drop for Lending {
    fn drop(&mut self) {
        LEND_SLOTS.set(false);
    }
}

fn run(flood: Flood) -> Seen {
    let _lending = Lending::set(flood.lends_slots);
    let mut seen = None;
    scene_with(config(flood), &PRINCIPALS, |mut scene| {
        let (at, serial, flood_object, kept) = arm(&mut scene, flood.kept, flood.flood_wait_ms);
        let mut frames = Frames {
            at,
            serial,
            object: flood_object,
            kept,
            resends_sent: 0,
            generation: 16,
        };
        let object = payload(flood.object_fragments * FRAGMENT, 43);
        let now = |scene: &Scene<'_, '_>| scene.turn * 100;
        let (put, get) = if flood.reads {
            assert_eq!(
                quiet_upload(&mut scene, NAME, &object),
                Some(UploadOutcome::Published),
                "client 0's object is resident before the flood"
            );
            let started = now(&scene);
            let key = super::owner_tests::key(NAME);
            let get = scene.clients[0].get(key, 0, 1 << 20, started, flood.wait_us);
            (None, Some(get.expect("client 0's GET starts")))
        } else {
            (Some(upload(&mut scene, NAME, &object, flood.wait_us)), None)
        };
        scene.sent(FLOODER);
        let declined_before = declined(&scene);
        let put_before = put_counts(&scene);
        let cap = flood.wait_us / 100 + 2_000;
        let (mut next, mut turns) = (0u32, 0u64);
        let (mut debited, mut spent_turns) = (0u64, 0u64);
        let mut flood_errors = Vec::new();
        let mut first_debits = Vec::new();
        let mut answers = BTreeMap::new();
        let mut bytes = Vec::new();
        let decided = |scene: &Scene<'_, '_>| match (put, get) {
            (Some(put), _) => scene.clients[0].put_outcome(put).is_some(),
            (_, Some(get)) => scene.clients[0].outcome(get).is_some(),
            (None, None) => true,
        };
        let mut probes: Vec<Probe> = Vec::new();
        let mut outcome_turn = None;
        loop {
            if outcome_turn.is_none() && decided(&scene) {
                outcome_turn = Some(turns);
            }
            let probing = flood.probes_at.is_some_and(|first| {
                turns <= first + 10
                    || probes
                        .iter()
                        .any(|probe| probe.2.is_ok() && probe.3.is_none())
            });
            if (outcome_turn.is_some() && !probing) || turns >= cap {
                break;
            }
            if let Some(put) = put {
                next = supply(&mut scene, put, &object, next);
            }
            for (label, name, at_turn) in [("uploading", NAME, 0), ("resident", 1, 10)] {
                if flood.probes_at.map(|first| first + at_turn) == Some(turns) {
                    let key = super::owner_tests::key(name);
                    let started = scene.clients[0].get(key, 0, 1 << 20, now(&scene), 100_000);
                    probes.push((
                        label,
                        turns,
                        started.map_err(|refused| format!("{refused:?}")),
                        None,
                    ));
                }
            }
            if flood.cancels_at == Some(turns) {
                let stop = scene.frame(FLOODER, Kind::PutCancel, at, FLOOD_NAME, cancel(serial));
                scene.inject(FLOODER, &stop);
            }
            frames.send(&mut scene, flood);
            if flood
                .stall
                .is_some_and(|(first, count)| (first..first + count).contains(&turns))
            {
                stalled_turn(&mut scene);
            } else {
                turn(&mut scene);
            }
            if let Some(get) = get {
                while let Some(fragment) = scene.clients[0].take(get) {
                    bytes.extend_from_slice(fragment.bytes());
                }
            }
            for (_, started, id, ended) in &mut probes {
                let Ok(id) = id else { continue };
                while scene.clients[0].take(*id).is_some() {}
                if ended.is_none()
                    && let Some(outcome) = scene.clients[0].outcome(*id)
                {
                    *ended = Some(format!("{outcome:?} in {} turns", turns + 1 - *started));
                }
            }
            let copied = scene.owner.put_turn_copy_bytes();
            if first_debits.len() < 40 {
                first_debits.push(copied);
            }
            debited += copied as u64;
            spent_turns += u64::from(flood.copy_bytes - copied < FRAGMENT);
            for header in scene.sent(FLOODER) {
                let status = Status::from_wire(header.status);
                if header.kind == Kind::PutError && header.request == at {
                    flood_errors.extend(status);
                }
                let answer = match status {
                    Some(status) => format!("{:?}:{status:?}", header.kind),
                    None => format!("{:?}", header.kind),
                };
                *answers.entry(answer).or_insert(0) += 1;
            }
            turns += 1;
        }
        let upload = put.and_then(|put| scene.clients[0].put_outcome(put));
        let read = get.and_then(|get| scene.clients[0].outcome(get));
        let declined = declined(&scene) - declined_before;
        let probes = probes
            .into_iter()
            .map(|(label, _, id, ended)| {
                if let Ok(id) = id {
                    assert!(scene.clients[0].retire(id), "the probe {label} ended");
                }
                match (id, ended) {
                    (Err(refused), _) => format!("{label}: refused {refused}"),
                    (Ok(_), Some(ended)) => format!("{label}: {ended}"),
                    (Ok(_), None) => format!("{label}: undecided"),
                }
            })
            .collect();
        let mut put_counts = put_counts(&scene);
        for (count, before) in put_counts.iter_mut().zip(put_before) {
            *count -= before;
        }
        for _ in 0..64 {
            turn(&mut scene);
        }
        let exact = if flood.reads {
            bytes == object
        } else {
            scene.visible(NAME) && scene.fetch(NAME) == object
        };
        let again = payload(2 * FRAGMENT, 47);
        let recovered =
            quiet_upload(&mut scene, NAME + 1, &again) == Some(UploadOutcome::Published);
        seen = Some(Seen {
            upload,
            read,
            turns: outcome_turn.unwrap_or(turns),
            resends_sent: frames.resends_sent,
            declined,
            debited,
            spent_turns,
            first_debits,
            flood_errors,
            answers,
            exact,
            recovered,
            probes,
            put: put_counts,
        });
    });
    seen.expect("the scene ran")
}

/// A flood of resends alone beside client 0's upload of six fragments.
fn resends(copy_bytes: usize, batch: u32, resends_a_turn: usize, kept: Kept) -> Flood {
    Flood {
        copy_bytes,
        batch,
        resends_a_turn,
        kept,
        gets_a_turn: 0,
        begins_a_turn: 0,
        object_fragments: 6,
        wait_us: 200_000,
        reads: false,
        cancels_at: None,
        flood_wait_ms: 1_000,
        lends_slots: false,
        stall: None,
        probes_at: None,
    }
}

fn row(label: &str, flood: Flood) -> Seen {
    let seen = run(flood);
    if printing() {
        println!(
            "row {label} copy_bytes={} batch={} resends_a_turn={} kept={:?} gets_a_turn={} begins_a_turn={} \
             object_fragments={} wait_us={} reads={} cancels_at={:?} flood_wait_ms={} lends_slots={} stall={:?} | \
             upload={:?} \
             read={:?} turns={} resends_sent={} declined={} debited={} spent_turns={} flood_errors={:?} \
             answers={:?} exact={} recovered={} put={:?}",
            flood.copy_bytes,
            flood.batch,
            flood.resends_a_turn,
            flood.kept,
            flood.gets_a_turn,
            flood.begins_a_turn,
            flood.object_fragments,
            flood.wait_us,
            flood.reads,
            flood.cancels_at,
            flood.flood_wait_ms,
            flood.lends_slots,
            flood.stall,
            seen.upload,
            seen.read,
            seen.turns,
            seen.resends_sent,
            seen.declined,
            seen.debited,
            seen.spent_turns,
            seen.flood_errors,
            seen.answers,
            seen.exact,
            seen.recovered,
            seen.put,
        );
        if flood.stall.is_some() {
            println!("debits {label} {:?}", seen.first_debits);
        }
        if flood.probes_at.is_some() {
            println!("probes {label} {:?}", seen.probes);
        }
    }
    seen
}

#[test]
fn outside_flood_resends_against_the_copy_budget() {
    if !printing() {
        return;
    }
    for kept in [Kept::Held, Kept::Consumed] {
        for copy_bytes in [2 * MAX_DATAGRAM, 3 * FRAGMENT, 4 * FRAGMENT, 8 * FRAGMENT] {
            for resends_a_turn in 0..=4 {
                row("resends", resends(copy_bytes, 8, resends_a_turn, kept));
            }
        }
    }
    for (copy_bytes, resends_a_turn) in [(3 * FRAGMENT + 4096, 3), (3 * FRAGMENT + 1024, 3)] {
        row(
            "remainder",
            resends(copy_bytes, 8, resends_a_turn, Kept::Held),
        );
    }
    for object_fragments in [1, 2, 4, 6] {
        let flood = Flood {
            object_fragments,
            ..resends(2 * MAX_DATAGRAM, 8, 2, Kept::Held)
        };
        row("remainder-by-size", flood);
    }
    for resends_a_turn in [0, 4, 6, 7, 8] {
        let flood = Flood {
            lends_slots: true,
            ..resends(OWNER.put.copy_bytes, 8, resends_a_turn, Kept::Held)
        };
        row("lent-slots", flood);
        for count in [2, 10, 50] {
            let stalled = Flood {
                stall: Some((0, count)),
                ..flood
            };
            row("lent-slots-stalled", stalled);
        }
    }
    for fragments in [4, 6, 7] {
        for resends_a_turn in [fragments, 8] {
            let flood = Flood {
                lends_slots: true,
                ..resends(fragments * FRAGMENT, 8, resends_a_turn, Kept::Held)
            };
            row("lent-slots-below-batch", flood);
        }
    }
    for resends_a_turn in [0, 4] {
        let stalled = Flood {
            stall: Some((0, 10)),
            ..resends(OWNER.put.copy_bytes, 8, resends_a_turn, Kept::Held)
        };
        row("stalled", stalled);
    }
    let stopping = resends(3 * FRAGMENT, 8, 3, Kept::Held);
    for resends_a_turn in [0, 2, 3] {
        row(
            "probed",
            Flood {
                resends_a_turn,
                probes_at: Some(50),
                ..stopping
            },
        );
    }
    for flood_wait_ms in [1_000, 30_000] {
        row(
            "long",
            Flood {
                wait_us: 2_000_000,
                flood_wait_ms,
                ..stopping
            },
        );
    }
    row(
        "cancelled",
        Flood {
            cancels_at: Some(500),
            ..stopping
        },
    );
}

#[test]
fn outside_flood_slots_replies_and_reads() {
    if !printing() {
        return;
    }
    let quiet = resends(OWNER.put.copy_bytes, 8, 0, Kept::Held);
    for (gets_a_turn, begins_a_turn) in [(0, 0), (4, 0), (0, 4), (2, 2)] {
        let flood = Flood {
            gets_a_turn,
            begins_a_turn,
            ..quiet
        };
        row("upload-beside", flood);
        row(
            "read-beside",
            Flood {
                reads: true,
                ..flood
            },
        );
    }
    for resends_a_turn in [0, 3] {
        let flood = Flood {
            reads: true,
            ..resends(3 * FRAGMENT, 8, resends_a_turn, Kept::Held)
        };
        row("read-beside-resends", flood);
    }
}

/// Under a copy budget of three fragments, three full-fragment resends a turn from peer 1 debit the whole
/// budget of every turn. Client 0's upload then ends `Unknown` at its deadline with its key absent, while the
/// flooding peer's upload stays open. Two resends a turn leave one fragment of the budget and the upload
/// publishes inside twice its turns alone. An upload begun once the flood stopped publishes.
#[test]
fn one_peers_resends_at_the_copy_budget_stop_the_other_peers_upload() {
    let copy_bytes = 3 * FRAGMENT;
    for kept in [Kept::Held, Kept::Consumed] {
        let alone = run(resends(copy_bytes, 8, 0, kept));
        let under = run(resends(copy_bytes, 8, 2, kept));
        let at = run(resends(copy_bytes, 8, 3, kept));
        let published = (Some(UploadOutcome::Published), true);
        assert_eq!(
            (alone.upload, alone.exact),
            published,
            "{kept:?}: {alone:?}"
        );
        assert_eq!(
            (under.upload, under.exact),
            published,
            "{kept:?}: {under:?}"
        );
        assert!(
            under.turns <= 2 * alone.turns,
            "{kept:?}: one fragment of the budget a turn publishes the upload: {under:?} against {alone:?}"
        );
        assert_eq!(
            (at.upload, at.exact),
            (Some(UploadOutcome::Unknown), false),
            "{kept:?}: the upload ends at its deadline unpublished: {at:?}"
        );
        assert_eq!(
            (at.spent_turns, at.debited),
            (at.turns, at.turns * copy_bytes as u64),
            "{kept:?}: the resends debit the whole budget of every turn: {at:?}"
        );
        assert_eq!(at.declined, 0, "{kept:?}: the budget paid for every resend");
        assert_eq!(
            at.put[..3],
            [0, 0, 0],
            "{kept:?}: no consume pass waited for a write command, none was submitted and no PUT published: \
             {at:?}"
        );
        assert_eq!(
            at.flood_errors,
            [],
            "{kept:?}: the flooding upload stays open"
        );
        assert!(
            at.recovered,
            "{kept:?}: an upload after the flood publishes"
        );
    }
}

/// With the multiplexer lending slots, the flooding peer delivers a whole receive batch of eight resends in each
/// turn client 0 sends nothing. A copy budget of seven fragments, one below the batch, is then debited whole and
/// client 0's upload ends `Unknown` at its deadline. Under the fixture's budget of eight fragments each datagram
/// of client 0 takes a slot from the resends, so the upload keeps its turns; behind a device stall of ten turns
/// it publishes later than the same stall alone.
#[test]
fn a_copy_budget_below_the_batch_stops_the_upload_and_the_fixtures_budget_delays_it() {
    let lent = |fragments: usize, resends_a_turn: usize, stall: Option<(u64, u64)>| {
        run(Flood {
            lends_slots: true,
            stall,
            ..resends(fragments * FRAGMENT, 8, resends_a_turn, Kept::Held)
        })
    };
    assert_eq!(
        OWNER.put.copy_bytes,
        8 * FRAGMENT,
        "premise: the fixture's budget is its batch"
    );
    let below = lent(7, 8, None);
    assert_eq!(
        (below.upload, below.exact, below.spent_turns),
        (Some(UploadOutcome::Unknown), false, below.turns),
        "{below:?}"
    );
    let published = (Some(UploadOutcome::Published), true);
    let (alone, flooded) = (lent(8, 0, None), lent(8, 8, None));
    assert_eq!((alone.upload, alone.exact), published, "{alone:?}");
    assert_eq!(
        (flooded.upload, flooded.exact, flooded.turns),
        (published.0, published.1, alone.turns),
        "{flooded:?}"
    );
    let stall = Some((0, 10));
    let (alone, flooded) = (lent(8, 0, stall), lent(8, 8, stall));
    assert_eq!((alone.upload, alone.exact), published, "{alone:?}");
    assert_eq!((flooded.upload, flooded.exact), published, "{flooded:?}");
    assert!(
        flooded.turns > alone.turns + 10,
        "behind the stall the upload waits for its client's retry: {flooded:?} against {alone:?}"
    );
}

/// The flooding peer's resends debit the copy budget only while its upload is live: once it cancels the upload,
/// the PUT core refuses each resend with no debit and client 0's upload publishes beside them.
#[test]
fn resends_of_a_cancelled_upload_debit_nothing_and_the_other_peers_upload_publishes() {
    let stopping = resends(3 * FRAGMENT, 8, 3, Kept::Held);
    let seen = run(Flood {
        cancels_at: Some(100),
        ..stopping
    });
    assert_eq!(
        (seen.upload, seen.exact),
        (Some(UploadOutcome::Published), true),
        "{seen:?}"
    );
    assert!(
        seen.turns > 100,
        "the upload stood while the flood was paid for: {seen:?}"
    );
    assert_eq!(seen.flood_errors, [Status::Cancelled], "{seen:?}");
    assert!(
        seen.declined > 0,
        "the resends behind the cancel are refused: {seen:?}"
    );
}

/// Beside the resends that stop an upload, client 0's read of a resident object completes in the turns it takes
/// alone. Beside four GETs or four BEGINs a turn from the flooding peer, whose upload holds one of its two
/// request records, client 0's upload and read keep their turns, one GET a turn is answered `Missing`, and
/// every other frame of the flood is answered `RequestPressure`.
#[test]
fn reads_and_admission_of_the_other_peer_keep_their_turns_beside_a_flood() {
    let stopping = Flood {
        reads: true,
        ..resends(3 * FRAGMENT, 8, 3, Kept::Held)
    };
    let alone = run(Flood {
        resends_a_turn: 0,
        ..stopping
    });
    let beside = run(stopping);
    assert_eq!((alone.read, alone.exact), (Some(Outcome::Complete), true));
    assert_eq!(
        (beside.read, beside.exact, beside.turns),
        (Some(Outcome::Complete), true, alone.turns),
        "{beside:?}"
    );
    assert_eq!(beside.spent_turns, beside.turns, "{beside:?}");
    let quiet = resends(OWNER.put.copy_bytes, 8, 0, Kept::Held);
    let upload_alone = run(quiet);
    for (gets_a_turn, begins_a_turn) in [(4, 0), (0, 4)] {
        let flood = Flood {
            gets_a_turn,
            begins_a_turn,
            ..quiet
        };
        let upload = run(flood);
        assert_eq!(
            (upload.upload, upload.exact, upload.turns),
            (Some(UploadOutcome::Published), true, upload_alone.turns),
            "{upload:?}"
        );
        let read = run(Flood {
            reads: true,
            ..flood
        });
        assert_eq!(
            (read.read, read.exact, read.turns),
            (Some(Outcome::Complete), true, alone.turns),
            "{read:?}"
        );
        let answered = |kind: &str| upload.answers.get(kind).copied().unwrap_or(0);
        let expected: u64 = if gets_a_turn > 0 {
            answered("Error:Missing") + answered("Error:RequestPressure")
        } else {
            answered("PutError:RequestPressure")
        };
        assert_eq!(
            expected,
            4 * upload.turns,
            "each frame of the flood drew its typed answer: {upload:?}"
        );
        if gets_a_turn > 0 {
            assert_eq!(answered("Error:Missing"), upload.turns, "{upload:?}");
        }
    }
}

/// Peer 1's one-fragment upload, admitted behind client 0's six-fragment upload when `behind`: the turns from
/// its fragment's delivery to its PUT RESULT, and the turns to client 0's outcome.
fn later_upload(copy_bytes: usize, behind: bool) -> (Option<u64>, Option<u64>) {
    let config = OwnerConfig {
        put: PutConfig {
            copy_bytes,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut seen = (None, None);
    scene_with(config, &PRINCIPALS, |mut scene| {
        let large = payload(6 * FRAGMENT, 51);
        let small = payload(FRAGMENT, 53);
        let earlier = behind.then(|| upload(&mut scene, NAME, &large, 200_000));
        let at = request(1, 1);
        let begin = scene.frame(FLOODER, Kind::PutBegin, at, FLOOD_NAME, |_| {});
        let serial = scene.one(FLOODER, &begin).allocation;
        let shape = prepare(serial, small.len() as u32, 60_000);
        let header = scene.frame(FLOODER, Kind::PutPrepare, at, FLOOD_NAME, shape);
        assert_eq!(scene.one(FLOODER, &header).kind, Kind::PutReady);
        let (header, body) = scene.fragment_from(FLOODER, at, serial, FLOOD_NAME, &small, 0);
        scene.inject_edited(FLOODER, &header, &body, |_| {});
        let mut next = 0;
        for turns in 1..=400 {
            if let Some(earlier) = earlier {
                next = supply(&mut scene, earlier, &large, next);
            }
            turn(&mut scene);
            let result = |header: &super::frame::Header| header.kind == Kind::PutResult;
            if seen.0.is_none() && scene.sent(FLOODER).iter().any(result) {
                seen.0 = Some(turns);
            }
            let ended = earlier.is_none_or(|id| scene.clients[0].put_outcome(id).is_some());
            if seen.1.is_none() && earlier.is_some() && ended {
                seen.1 = Some(turns);
            }
            if seen.0.is_some() && ended {
                break;
            }
        }
    });
    seen
}

#[test]
fn outside_flood_admission_order_against_the_copy_budget() {
    if !printing() {
        return;
    }
    for copy_bytes in [2 * MAX_DATAGRAM, 3 * FRAGMENT, 4 * FRAGMENT, 8 * FRAGMENT] {
        for behind in [false, true] {
            let (later, earlier) = later_upload(copy_bytes, behind);
            println!(
                "row admission-order copy_bytes={copy_bytes} behind={behind} | later_result_turn={later:?} \
                 earlier_outcome_turn={earlier:?}"
            );
        }
    }
}

/// While the resends stop client 0's upload, its GET of the key under upload parks behind the fill and ends
/// `TimedOut` at the GET's own deadline of 100 ms. Its GET of the scene's resident object, started ten turns
/// later, is refused `RequestPressure`: the upload and the parked GET hold the peer's two request records. With
/// no resend both GETs complete.
#[test]
fn the_stopped_uploads_peer_has_its_get_parked_and_its_next_get_refused() {
    let probed = |resends_a_turn: usize| {
        run(Flood {
            resends_a_turn,
            probes_at: Some(50),
            ..resends(3 * FRAGMENT, 8, 3, Kept::Held)
        })
    };
    assert_eq!(
        OWNER.peer_requests, 2,
        "premise: a peer holds two request records"
    );
    let alone = probed(0);
    assert_eq!(
        alone.probes,
        [
            "uploading: Complete in 10 turns",
            "resident: Complete in 4 turns"
        ],
        "{alone:?}"
    );
    let stopped = probed(3);
    assert_eq!(stopped.upload, Some(UploadOutcome::Unknown), "{stopped:?}");
    assert_eq!(
        stopped.probes,
        [
            "uploading: Failed(TimedOut) in 1001 turns",
            "resident: Pressure(RequestPressure) in 2 turns"
        ],
        "{stopped:?}"
    );
}
