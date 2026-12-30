//! The cases of the lab nomination, over the store's test double under the test build's gate: the order of its
//! writes, a stale target retried from a new read, a census refusal that ends it with no further write, an
//! owner that is not the pair's other host, and the same writes beside an owner that serves.

use std::cell::{Cell, RefCell};

use super::{Beside, Standby, Unnominated, ZONE, nominate};
use crate::bind::supervise::WITNESS_US;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::bounds::Bounds;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::identity::{Incarnation, Key as ReservationKey};
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate, enroll_standby};
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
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

/// The lookup of an owner host's instance, as the standby's configuration lists the pair: A and D.
fn listed(host: Host) -> Option<InstanceId> {
    [owner_host(), d_host()]
        .contains(&host)
        .then(|| instance_of(host))
}

/// A lookup of an owner host's instance, as a nomination takes one.
type Lookup<'l> = &'l dyn Fn(Host) -> Option<InstanceId>;

/// The standby D of the cases.
fn standby(bounds: &Bounds) -> Standby<'_> {
    Standby {
        shard: shard(),
        holder: holder_of(d_host()),
        instance: &listed,
        bounds,
    }
}

/// D's own enrollment, as its wait makes it once the records show its attach: under its own gate, through
/// a client of its own, with the local record of the key its attach gives.
fn enroll(store: &Shared, bounds: &Bounds) {
    let gate = StandbyGate::qualified();
    let holder = holder_of(d_host());
    let persist = |key: ReservationKey| Ok(successor_record(d_host(), key.encode(), 0x5d));
    enroll_standby(&gate, shard(), &holder, bounds, &mut client(store), persist)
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

/// One nomination of D over `over`, a store that reaches `store`, with a standby that enrolls at the
/// nomination's first wait and whose record shows service once a witness stands. `at` runs at each point
/// the nomination hands control back: each wait, the enrollment behind the first, and each witness.
fn nominated<S: Store>(
    store: &Shared,
    over: S,
    traced: Option<&Recorder>,
    mut at: impl FnMut(&'static str),
) -> (Result<Option<Revalidated>, Unnominated>, Vec<Revalidated>) {
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    let mut reconciler = Reconciler::new(Client::open(over, MemLog::default()).unwrap());
    let (enrolled, witnesses) = (Cell::new(false), RefCell::new(Vec::new()));
    let at = RefCell::new(&mut at);
    let ended = nominate(
        &gate,
        &mut reconciler,
        &standby(&bounds),
        Beside {
            now_us: &mut || Some(1_000),
            pause: &mut || {
                (*at.borrow_mut())("wait");
                if !enrolled.replace(true) {
                    enroll(store, &bounds);
                    (*at.borrow_mut())("enrolled");
                }
                Ok(())
            },
            witness: &mut |witness| {
                if let Some(traced) = traced {
                    traced.device("witness");
                }
                witnesses.borrow_mut().push(*witness);
                (*at.borrow_mut())("witness");
                Ok(())
            },
            serves: &mut || Ok(!witnesses.borrow().is_empty()),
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

/// The order the ticket states, as the store sees it: the attach record, which is a write of the volume's
/// record and the write-back of the shard's behind it; the census slot; the designation, a write of the
/// shard's record; and the witness last.
fn ordered() -> [Wrote; 5] {
    [
        Wrote::Store(Key::Volume(volume_id())),
        Wrote::Store(Key::Shard(shard())),
        Wrote::Store(Key::Standbys(ZONE)),
        Wrote::Store(Key::Shard(shard())),
        Wrote::Witness,
    ]
}

/// A nomination writes the standby's attach record, then the census slot, then the designation, and the
/// witness last, which names the `(g, owner, E)` the shard's record holds and expires four seconds behind
/// the clock's reading of 1,000. The slot and the designation name the standby at that target. A
/// nomination that wrote the witness ahead of the designation, or the designation ahead of the slot, fails
/// the order; one that named another target than the record's fails the witness.
#[test]
fn a_nomination_writes_the_attach_the_slot_and_the_designation_and_the_witness_last() {
    let store = served();
    let traced = Recorder::new(&store);
    let (ended, witnesses) = nominated(&store, traced.clone(), Some(&traced), |_| {});
    let witness = Revalidated {
        shard: shard(),
        target: target(ATTEMPTS),
        until_us: 1_000 + 4_000_000,
    };
    assert_eq!(WITNESS_US, 4_000_000, "a witness lives four seconds");
    assert_eq!(ended.ok(), Some(Some(witness)));
    assert_eq!(witnesses, [witness]);
    assert_eq!(writes(&traced), ordered());
    let named = Entry {
        target: target(ATTEMPTS),
        host: d_host(),
    };
    assert_eq!(slot(&store), Some(named));
    assert_eq!(shard_now(&store).standby, Some(d_host()));
    assert_eq!(Target::of(&shard_now(&store)), target(ATTEMPTS));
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
    let (ended, witnesses) = nominated(&store, over, None, |_| {});
    let witness = Revalidated {
        shard: shard(),
        target: target(ATTEMPTS + 1),
        until_us: 1_000 + 4_000_000,
    };
    assert_eq!(ended.ok(), Some(Some(witness)));
    assert_eq!(witnesses, [witness]);
    let named = Entry {
        target: target(ATTEMPTS + 1),
        host: d_host(),
    };
    assert_eq!(slot(&store), Some(named));
    assert_eq!(shard_now(&store).standby, Some(d_host()));
}

/// A census that refuses the candidate ends the nomination with the census's error and no further write:
/// the census lists the shard's slot for host C, which the nomination does not call lost, so the
/// reservation refuses `Taken`. Behind the attach record's two writes the nomination writes nothing: no
/// slot, no designation and no witness. A nomination that designated or witnessed behind the refusal
/// fails, and so does one that told the reservation that every other host is lost, which takes the slot.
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
    let (ended, witnesses) = nominated(&store, traced.clone(), Some(&traced), |_| {});
    let refused = ReconcileError::Population(Refusal::Taken);
    assert!(
        matches!(&ended, Err(Unnominated::Census(census)) if *census == refused),
        "{ended:?}"
    );
    assert_eq!(witnesses, []);
    assert_eq!(writes(&traced), ordered()[..2]);
    assert_eq!(slot(&store), Some(taken));
    assert_eq!(shard_now(&store).standby, None);
}

/// A nomination ends by name ahead of its first write where the shard's record names an owner that is not
/// the pair's other host: a host whose instance the standby's lookup does not give, and the standby's own
/// host. The first row's lookup knows D alone, and the second row's standby is A itself, which the record
/// names owner. A nomination that took its own instance for an unlisted owner, or that went on for the host
/// the record names owner, ends with the attach record's refusal, which names no owner.
#[test]
fn an_owner_that_is_not_the_pair_s_other_host_ends_the_nomination_ahead_of_its_first_write() {
    let d_alone = |host: Host| (host == d_host()).then(|| instance_of(host));
    let rows: [(Lookup<'_>, Host); 2] = [(&d_alone, d_host()), (&listed, owner_host())];
    let mut wrong = Vec::new();
    for (instance, host) in rows {
        let store = served();
        let traced = Recorder::new(&store);
        let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
        let mut reconciler =
            Reconciler::new(Client::open(traced.clone(), MemLog::default()).unwrap());
        let named = Standby {
            holder: holder_of(host),
            instance,
            ..standby(&bounds)
        };
        let ended = nominate(
            &gate,
            &mut reconciler,
            &named,
            Beside {
                now_us: &mut || Some(1_000),
                pause: &mut || panic!("a nomination that named no pair waits for nothing"),
                witness: &mut |_| panic!("a nomination that named no pair writes no witness"),
                serves: &mut || panic!("a nomination that named no pair looks for no service"),
            },
        );
        let owner = owner_host();
        let refused = matches!(&ended, Err(Unnominated::Owner(named)) if *named == owner);
        if !refused || !writes(&traced).is_empty() {
            wrong.push((host, format!("{ended:?}"), writes(&traced)));
        }
    }
    assert!(wrong.is_empty(), "(standby, end, writes): {wrong:#?}");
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

/// The nomination's writes are the same beside an owner whose status is `Serving`, and they leave that
/// owner serving: its poll continues ahead of the nomination, behind the attach record, behind the
/// standby's enrollment, and behind the designation, where the witness is written. The nomination is told
/// nothing of that owner: its inputs hold the standby, the pair's instances and the store. A nomination
/// whose attach record or designation made the serving owner's poll withdraw or ask for its retirement
/// fails at that point, and one that wrote in another order fails the order.
#[test]
fn the_writes_beside_an_owner_at_serving_are_the_same_and_leave_it_serving() {
    let store = served();
    assert_eq!(
        owner_polls(&store),
        Verdict::Continue,
        "ahead of the nomination"
    );
    let traced = Recorder::new(&store);
    let polled = RefCell::new(Vec::new());
    let (ended, witnesses) = nominated(&store, traced.clone(), Some(&traced), |point| {
        polled.borrow_mut().push((point, owner_polls(&store)));
    });
    assert_eq!(witnesses.len(), 1, "{ended:?}");
    // The wait stands behind the attach record and ahead of the enrollment, which the fixture's standby
    // writes inside it; the witness stands behind the designation.
    let serving = ["wait", "enrolled", "witness"].map(|point| (point, Verdict::Continue));
    assert_eq!(polled.into_inner(), serving);
    assert_eq!(writes(&traced), ordered());
    assert_eq!(
        owner_polls(&store),
        Verdict::Continue,
        "behind the nomination"
    );
}
