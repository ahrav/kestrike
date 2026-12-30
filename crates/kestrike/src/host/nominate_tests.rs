//! The cases of the lab nomination, over the store's test double under the test build's gate: the six gated
//! writes in their order, a stale target retried from a new read, a census refusal that ends it with no
//! further write, and the same writes beside an owner that serves, which withdraws.

use std::cell::{Cell, RefCell};

use super::{Beside, Standby, Unnominated, ZONE, nominate};
use crate::bind::supervise::WITNESS_US;
use crate::failover::attachments::Peer;
use crate::failover::bounds::Bounds;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::identity::{Incarnation, Key as ReservationKey};
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate, enroll_standby};
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{
    host as owner_host, own, shard_now, shard_record, store, volume_id, volume_record_of,
};
use crate::failover::retire::Target;
use crate::failover::standbys::tests::listing;
use crate::failover::standbys::{Census, Entry, Refusal};
use crate::failover::takeover::tests::{
    c_host, d_host, fence_page_zero, holder_of, instance_of, successor_record, volume_now,
};
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::store::sim::{MemLog, Point, Recorder, Request, Shared, hooked};
use crate::storage::store::{Client, Key, Store};
use crate::storage::store_tests::{client, shard};

/// The attempt counter of the cases' owner: its shard record holds `E = 4`.
const ATTEMPTS: u32 = 4;

/// The owner's pair: the fixture's host identifier under the key of the volume's first attach entry, entry 0,
/// whose incarnation is 1, as a fresh volume's first owner enrolls. The standby's attach is then entry 1,
/// and its key holds incarnation 2.
fn owner_pair() -> Pair {
    Pair {
        key: ReservationKey::attachment(Incarnation::new(1).unwrap()),
        ..own()
    }
}

/// A pair's records as an owner that serves leaves them: the shard's record names host A owner of the
/// volume at `E = 4` with no standby, the volume's record holds A's one attach and its pair, and coverage
/// page 0 is fenced in the record's generation.
fn served() -> Shared {
    let volume = volume_record_of(volume_id(), owner_host(), owner_pair());
    let store = store(shard_record(ATTEMPTS), volume);
    fence_page_zero(&store);
    store
}

/// The instance of each host of the pair, as an owner's configuration lists them.
fn pair_of_hosts() -> [Peer; 2] {
    [owner_host(), d_host()].map(|host| Peer {
        host,
        instance: instance_of(host),
    })
}

/// The standby D of the cases.
fn standby<'s>(peers: &'s [Peer], bounds: &'s Bounds) -> Standby<'s> {
    Standby {
        shard: shard(),
        holder: holder_of(d_host()),
        peers,
        bounds,
    }
}

/// D's own enrollment over `over`, as its wait makes it once the records show its attach: under its own
/// gate, through a client of its own, with the local record of the key its attach gives.
fn enroll<S: Store>(over: S, bounds: &Bounds) {
    let gate = StandbyGate::qualified();
    let holder = holder_of(d_host());
    let persist = |key: ReservationKey| Ok(successor_record(d_host(), key.encode(), 0x5d));
    let mut own = Client::open(over, MemLog::default()).unwrap();
    enroll_standby(&gate, shard(), &holder, bounds, &mut own, persist)
        .expect("the standby enrolls the pair of its recorded attach");
}

/// The `(g, owner, E)` of the cases' owner at `attempts`, from the fixture's generation.
fn target(attempts: u32) -> Target {
    Target {
        generation: shard_record(ATTEMPTS).generation,
        owner: owner_host(),
        attempts,
    }
}

/// The census entry the store holds for the cases' shard.
fn slot(store: &Shared) -> Option<Entry> {
    let held = client(store).read::<Census>(Key::Standbys(ZONE)).ok()?;
    held.value().slot(shard())
}

/// What a nomination wrote, in order: a store write by its key, or the witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrote {
    Store(Key),
    Witness,
}

/// The clock's reading at a nomination's start, and what each wait adds to it: 100 s, a third of the settle
/// time of 300 s.
const START_US: u64 = 1_000;
const WAIT_US: u64 = 100_000_000;

/// One nomination of D over `over`, a store that reaches `store`, with a standby that enrolls at the
/// nomination's first wait, through `traced` where one is given, and whose record shows service once
/// `serves_at` witnesses stand. The listing it states names D's instance alone, as a lab standby's
/// configuration does. `at` runs at each point the nomination hands control back: each wait, the enrollment
/// behind the first, and each witness.
fn nominated<S: Store>(
    store: &Shared,
    over: S,
    (traced, serves_at): (Option<&Recorder>, usize),
    mut at: impl FnMut(&'static str),
) -> (Result<Option<Revalidated>, Unnominated>, Vec<Revalidated>) {
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    let peers = pair_of_hosts();
    let mut reconciler = Reconciler::new(Client::open(over, MemLog::default()).unwrap());
    let (enrolled, witnesses) = (Cell::new(false), RefCell::new(Vec::new()));
    let (at, now) = (RefCell::new(&mut at), Cell::new(START_US));
    let ended = nominate(
        &gate,
        &mut reconciler,
        &standby(&peers, &bounds),
        Beside {
            now_us: &mut || Some(now.get()),
            pause: &mut || {
                now.set(now.get() + WAIT_US);
                (*at.borrow_mut())("wait");
                if !enrolled.replace(true) {
                    match traced {
                        Some(traced) => enroll(traced.clone(), &bounds),
                        None => enroll(store.clone(), &bounds),
                    }
                    (*at.borrow_mut())("enrolled");
                }
                Ok(())
            },
            listed: &mut || Ok(vec![instance_of(d_host()).as_str().to_owned()]),
            witness: &mut |witness| {
                if let Some(traced) = traced {
                    traced.device("witness");
                }
                witnesses.borrow_mut().push(*witness);
                (*at.borrow_mut())("witness");
                Ok(())
            },
            serves: &mut || Ok(witnesses.borrow().len() >= serves_at),
        },
    );
    (ended, witnesses.into_inner())
}

/// The writes of `traced`, in order.
fn writes(traced: &Recorder) -> Vec<Wrote> {
    let wrote = |request| match request {
        Request::Write(key, _) => Some(Wrote::Store(key)),
        Request::Device(_) => Some(Wrote::Witness),
        Request::Read(_) => None,
    };
    traced.take().into_iter().filter_map(wrote).collect()
}

/// The six gated writes in the order the zone loop makes them, as the store sees each: the attach record, a
/// write of the volume's record and the write-back of the shard's behind it; the standby's enrollment, the
/// same two; the census slot; the designation, a write of the shard's record; the end of the owner's attach
/// entry, a write of the volume's record and the shard's write-back; the mark, a write of the volume's
/// record; and the witness last.
fn ordered() -> [Wrote; 10] {
    let (volume, record) = (Key::Volume(volume_id()), Key::Shard(shard()));
    [
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(Key::Standbys(ZONE)),
        Wrote::Store(record),
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(volume),
        Wrote::Witness,
    ]
}

/// The witness of a nomination that waits once for the pair and twice the settle time: the clock reads
/// 1,000 at its start, 100 s more behind the wait for the pair, 300 s more at the first listing and 300 s
/// more at the second, 700.001 s in all, and the witness expires four seconds behind that.
fn witness(attempts: u32) -> Revalidated {
    Revalidated {
        shard: shard(),
        target: target(attempts),
        until_us: 704_001_000,
    }
}

/// A nomination makes the six gated writes in the zone loop's order and writes the witness last: the
/// attach, the standby's own enrollment, the slot, the designation, the end of the owner's attach entry
/// and, behind two listings a settle time apart, its mark. The witness names the `(g, owner, E)` the
/// shard's record holds and expires four seconds behind the second listing. The slot and the designation
/// name the standby at that target, and the volume's record holds the owner's mark. A nomination that wrote
/// the witness ahead of the designation or of the mark fails the order; one that stated its listings with
/// no settle time between them fails the witness's expiry and leaves no mark.
#[test]
fn a_nomination_makes_the_six_gated_writes_in_their_order_and_the_witness_last() {
    let store = served();
    let traced = Recorder::new(&store);
    let (ended, witnesses) = nominated(&store, traced.clone(), (Some(&traced), 1), |_| {});
    assert_eq!(WITNESS_US, 4_000_000, "a witness lives four seconds");
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS))));
    assert_eq!(witnesses, [witness(ATTEMPTS)]);
    assert_eq!(writes(&traced), ordered());
    let named = Entry {
        target: target(ATTEMPTS),
        host: d_host(),
    };
    assert_eq!(slot(&store), Some(named));
    assert_eq!(shard_now(&store).standby, Some(d_host()));
    assert_eq!(Target::of(&shard_now(&store)), target(ATTEMPTS));
    let marked = volume_now(&store).deposed(owner_host());
    assert_eq!(marked, Some((0, instance_of(owner_host()))));
}

/// A target that moves under the reservation is retried from a new read: the owner's `E` rises from 4 to
/// 5 behind the nomination's read of the target, at the reservation's read of the census, so the
/// reservation finds another `(g, owner, E)` than the one it was given. The nomination reads the record
/// again, and the slot, the designation and the one witness name `E = 5`. A nomination that ended at the
/// stale target fails, and so does one that went on with the target it had read first.
#[test]
fn a_stale_target_is_retried_from_a_new_read() {
    let store = served();
    let moved = store.clone();
    let bump = move || {
        let mut owner = client(&moved);
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        owner.bump(&read).expect("the owner's next attempt");
    };
    let over = hooked(&store, Key::Standbys(ZONE), Point::AfterRead, bump);
    let (ended, witnesses) = nominated(&store, over, (None, 1), |_| {});
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS + 1))));
    assert_eq!(witnesses, [witness(ATTEMPTS + 1)]);
    let named = Entry {
        target: target(ATTEMPTS + 1),
        host: d_host(),
    };
    assert_eq!(slot(&store), Some(named));
    assert_eq!(shard_now(&store).standby, Some(d_host()));
}

/// A census that refuses the candidate ends the nomination with the census's error and no further write:
/// the census lists the shard's slot for host C, which the nomination does not call lost, so the
/// reservation refuses `Taken`. Behind the attach record and the standby's enrollment the nomination
/// writes nothing: no slot, no designation and no witness. A nomination that designated or witnessed behind
/// the refusal fails, and so does one that told the reservation that every other host is lost, which takes
/// the slot. The reconciler refuses a fence with no designation, so no case holds one behind the refusal.
#[test]
fn a_census_refusal_ends_the_nomination_with_its_error_and_no_further_write() {
    let store = served();
    let taken = Entry {
        target: target(ATTEMPTS),
        host: c_host(),
    };
    (client(&store).create(Key::Standbys(ZONE), listing(ZONE, shard(), taken)))
        .expect("the census of the zone");
    let traced = Recorder::new(&store);
    let (ended, witnesses) = nominated(&store, traced.clone(), (Some(&traced), 1), |_| {});
    let refused = ReconcileError::Population(Refusal::Taken);
    assert!(
        matches!(&ended, Err(Unnominated::Census(census)) if *census == refused),
        "{ended:?}"
    );
    assert_eq!(witnesses, []);
    assert_eq!(writes(&traced), ordered()[..4]);
    assert_eq!(slot(&store), Some(taken));
    assert_eq!(shard_now(&store).standby, None);
}

/// The poll of the owner A over the records as they stand, as an owner that serves makes it: its Report
/// shows its own pair as the one registrant and the holder, its listing is its configuration's, which
/// names its own attachment alone, and its lookup of a peer's instance names the pair's other host.
fn owner_polls(store: &Shared) -> Verdict {
    let (record, volume): (ShardRecord, VolumeRecord) = (shard_now(store), volume_now(store));
    let entries = [Registrant {
        cntlid: 1,
        pair: owner_pair(),
        holder: true,
    }];
    let report = Report {
        submitted_at: 0,
        rtype: ReservationType::ExclusiveAccess,
        regctl: 1,
        entries: &entries,
    };
    let listed = [instance_of(owner_host()).as_str().to_owned()];
    let peers = pair_of_hosts();
    let reads = Reads {
        shard: Some(&record),
        volume: Some(&volume),
        listed: Some(&listed),
        peers: &peers[1..],
    };
    poll::poll(
        &holder_of(owner_host()),
        (shard(), target(ATTEMPTS)),
        owner_pair(),
        Some(0),
        Ok(&report),
        &reads,
        &bounds_of(limits()),
    )
}

/// The nomination's writes are the same beside an owner whose status is `Serving`, and that owner reads its
/// deposition and withdraws with no request. Its poll continues ahead of the nomination, behind the attach
/// record and behind the standby's enrollment. Behind the end of its attach entry, at each of the six waits
/// of the two settle times and at the witness, its poll withdraws: it stops its I/O and asks for no
/// retirement. The nomination is told nothing of that owner: its inputs hold the standby, the pair's
/// instances, the stated listing and the store. A nomination that ended no entry leaves the owner's poll
/// continuing at the first settle wait; one whose writes made the owner ask for its retirement fails at that
/// point; and one that wrote in another order fails the order.
#[test]
fn the_writes_beside_an_owner_at_serving_are_the_same_and_it_withdraws_with_no_request() {
    let store = served();
    assert_eq!(
        owner_polls(&store),
        Verdict::Continue,
        "ahead of the nomination"
    );
    let traced = Recorder::new(&store);
    let polled = RefCell::new(Vec::new());
    let (ended, witnesses) = nominated(&store, traced.clone(), (Some(&traced), 1), |point| {
        polled.borrow_mut().push((point, owner_polls(&store)));
    });
    assert_eq!(witnesses, [witness(ATTEMPTS)], "{ended:?}");
    // The first wait stands behind the attach record and ahead of the enrollment, which the fixture's
    // standby writes inside it; the six waits behind it stand behind the end of the owner's entry.
    let mut read = vec![("wait", Verdict::Continue), ("enrolled", Verdict::Continue)];
    read.extend((0..6).map(|_| ("wait", Verdict::Withdraw)));
    read.push(("witness", Verdict::Withdraw));
    assert_eq!(polled.into_inner(), read);
    assert_eq!(writes(&traced), ordered());
    assert_eq!(
        owner_polls(&store),
        Verdict::Withdraw,
        "behind the nomination"
    );
}
