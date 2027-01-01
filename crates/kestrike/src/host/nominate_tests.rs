//! The cases of the lab nomination, over the store's test double under the test build's gate: the six gated
//! writes in their order with the witness ahead of the fence, a stale target retried from a new read, a
//! census refusal that ends it with no further write, records that do not show the pair, and the same
//! writes beside an owner that serves, which withdraws.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{Beside, Fence, Standby, Unnominated, nominate};
use crate::bind::supervise::WITNESS_US;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::bounds::Bounds;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::{Incarnation, Key as ReservationKey};
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::reconcile::{ReconcileError, Reconciler, StandbyGate, enroll_standby};
use crate::failover::record::LocalRecord;
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{
    host as owner_host, own, shard_now, shard_record, store, volume_id, volume_record_of,
};
use crate::failover::retire::Target;
use crate::failover::standbys::tests::listing;
use crate::failover::standbys::{Census, Entry, Refusal, Zone};
use crate::failover::takeover::tests::{
    c_host, d_host, fence_page_zero, fence_page_zero_of, holder_of, instance_of, successor_record,
    taken, volume_now,
};
use crate::host::cycle::CycleEnd;
use crate::host::fencer_tests::{commands, shared_table};
use crate::host::recover::Role;
use crate::host::standby_tests::stood_with_no_handle_within;
use crate::host::{Exit, Rerun, role};
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::store::sim::{Arm, MemLog, Point, Recorder, Request, Shared, hooked};
use crate::storage::store::{
    Client, Item, Key, Outcome, Store, StoreError, Unavailable, Version, WatermarkLog, Write,
};
use crate::storage::store_tests::{client, shard};

/// The zone whose census a lab cell's nomination writes, written out: zone 1. The cases read and write
/// the census under this literal, so a nomination that reserved in another zone fails them.
const ZONE: Zone = Zone(1);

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
    served_at(ATTEMPTS)
}

/// [`served`] with the shard's record at `E = attempts`.
fn served_at(attempts: u32) -> Shared {
    let volume = volume_record_of(volume_id(), owner_host(), owner_pair());
    let store = store(shard_record(attempts), volume);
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

/// The incarnation D's assignment signs: 2, as `init` signs on a pair's second owner host, which is the
/// incarnation of the key the volume's second attach entry gives. D's own record takes no other key
/// ([`enroll`]), as `OwnerLock::persist_standby` takes none.
const SIGNED: u32 = 2;

/// The standby D of the cases.
fn standby(bounds: &Bounds) -> Standby<'_> {
    Standby {
        shard: shard(),
        holder: holder_of(d_host()),
        incarnation: Incarnation::new(SIGNED).unwrap(),
        instance: &listed,
        bounds,
    }
}

/// D's own enrollment over `over`, as its wait makes it once the records show its attach: under its own
/// gate, through a client of its own, with the local record of the key its attach gives. Returns that
/// local record, as D's state directory holds it behind the enrollment.
fn enroll<S: Store>(over: S, bounds: &Bounds) -> LocalRecord {
    let gate = StandbyGate::qualified();
    let holder = holder_of(d_host());
    let kept = RefCell::new(None);
    let persist = |key: ReservationKey| {
        let signed = key.incarnation().get() == SIGNED;
        let record = successor_record(d_host(), key.encode(), 0x5d);
        let record = signed.then_some(record).ok_or(AdmissionError::Key)?;
        kept.replace(Some(record.clone()));
        Ok(record)
    };
    let mut own = Client::open(over, MemLog::default()).unwrap();
    enroll_standby(&gate, shard(), &holder, bounds, &mut own, persist)
        .expect("the standby enrolls the pair of its recorded attach");
    kept.into_inner()
        .expect("the enrollment persisted a record")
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

/// The clock's reading at a nomination's start; what each wait adds to it, one second; and what the end
/// of the owner's attach entry takes: the clock stands seven seconds later behind that write's return
/// than ahead of it, so a reading ahead of the return and one behind it differ.
const START_US: u64 = 1_000;
const WAIT_US: u64 = 1_000_000;
const END_US: u64 = 7_000_000;

/// A store over `inner` that calls `wrote` behind each write of the volume's record.
struct Behind<'w, S> {
    inner: S,
    wrote: &'w dyn Fn(),
}

impl<S: Store> Store for Behind<'_, S> {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.inner.write(key, write);
        if *key == Key::Volume(volume_id()) {
            (self.wrote)();
        }
        outcome
    }
}

/// What a nomination did beside its store: the witnesses it wrote, the clock's reading at each listing
/// it asked for and at that listing's return, each reading that it took of the clock, how often it
/// waited, how often it looked for the
/// service, the local record the fixture's standby persisted at its enrollment, the clock's reading
/// at the nomination's end, and what a nomination that ran returned of the fence's mark.
#[derive(Debug, Default)]
struct Beheld {
    witnesses: Vec<Revalidated>,
    listed_us: Vec<u64>,
    returned_us: Vec<u64>,
    read_us: Vec<u64>,
    waits: usize,
    looks: usize,
    local: Option<LocalRecord>,
    ended_us: u64,
    fence: Option<Fence>,
}

/// One nomination of D over `over`, a store that reaches `store`, with a standby that enrolls at the
/// nomination's first wait, through `traced` where one is given, and whose record shows no service at
/// the nomination's first look for it and service at each later one. The listing it states names D's
/// instance alone, as a lab
/// standby's configuration does. `at` runs at each point the nomination hands control back: each wait,
/// the enrollment behind the first, each witness and each listing.
fn nominated<S: Store>(
    store: &Shared,
    over: S,
    traced: Option<&Recorder>,
    at: impl FnMut(&'static str),
) -> (Result<Option<Revalidated>, Unnominated>, Beheld) {
    nominated_taking(store, over, traced, at, (0, 0))
}

/// [`nominated`] on a clock on which each listing takes `took.0` and each write of a witness `took.1`,
/// in microseconds, between its request and its return.
fn nominated_taking<S: Store>(
    store: &Shared,
    over: S,
    traced: Option<&Recorder>,
    at: impl FnMut(&'static str),
    took: (u64, u64),
) -> (Result<Option<Revalidated>, Unnominated>, Beheld) {
    nominated_failing(store, over, traced, at, took, None)
}

/// [`nominated_taking`] with one call of one callback that fails. `fails` names the callback, `clock`,
/// `wait`, `listing` or `witness`, and the count of its calls that pass ahead of the one that fails: the
/// clock gives no reading, the wait and the witness's write give an error, and the listing is not
/// stated. The call that fails does nothing else: no time passes in it, the fixture's standby does not
/// enroll in it, and it is counted among no waits, listings or witnesses. Each later call passes.
/// Under the name `former` no call fails: the listing that so many listings precede names the former
/// owner's instance beside the standby's, and every other listing the standby's alone. Under the name
/// `empty` no call fails either: that listing names no instance.
fn nominated_failing<S: Store>(
    store: &Shared,
    over: S,
    traced: Option<&Recorder>,
    mut at: impl FnMut(&'static str),
    took: (u64, u64),
    fails: Option<(&'static str, usize)>,
) -> (Result<Option<Revalidated>, Unnominated>, Beheld) {
    let called = Cell::new(0_usize);
    let fail = |callback: &'static str| {
        let counted =
            |(failing, ahead)| failing == callback && called.replace(called.get() + 1) == ahead;
        fails.is_some_and(counted)
    };
    let failed = || std::io::Error::other("the fixture fails this call");
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    let (now, ended) = (Cell::new(START_US), Cell::new(false));
    let wrote = || {
        if !ended.get() && volume_now(store).ended(owner_host()) {
            ended.set(true);
            now.set(now.get() + END_US);
        }
    };
    let over = Behind {
        inner: over,
        wrote: &wrote,
    };
    let mut reconciler = Reconciler::new(Client::open(over, MemLog::default()).unwrap());
    let (enrolled, beheld) = (Cell::new(false), RefCell::new(Beheld::default()));
    let at = RefCell::new(&mut at);
    let ended = nominate(
        &gate,
        &mut reconciler,
        &standby(&bounds),
        Beside {
            now_us: &mut || {
                let read = (!fail("clock")).then(|| now.get());
                beheld.borrow_mut().read_us.extend(read);
                read
            },
            pause: &mut || {
                if fail("wait") {
                    return Err(failed());
                }
                now.set(now.get() + WAIT_US);
                beheld.borrow_mut().waits += 1;
                (*at.borrow_mut())("wait");
                if !enrolled.replace(true) && volume_now(store).enrolled(d_host()).is_none() {
                    let local = match traced {
                        Some(traced) => enroll(traced.clone(), &bounds),
                        None => enroll(store.clone(), &bounds),
                    };
                    beheld.borrow_mut().local = Some(local);
                    (*at.borrow_mut())("enrolled");
                }
                Ok(())
            },
            listed: &mut || {
                if fail("listing") {
                    return Err(crate::failover::attachments::Unlisted);
                }
                let (none, both) = (fail("empty"), fail("former"));
                beheld.borrow_mut().listed_us.push(now.get());
                (*at.borrow_mut())("listing");
                now.set(now.get() + took.0);
                beheld.borrow_mut().returned_us.push(now.get());
                let own = (!none).then(d_host);
                let rows = own.into_iter().chain(both.then(owner_host));
                Ok(rows
                    .map(|host| instance_of(host).as_str().to_owned())
                    .collect())
            },
            witness: &mut |witness| {
                if fail("witness") {
                    return Err(failed());
                }
                if let Some(traced) = traced {
                    traced.device("witness");
                }
                beheld.borrow_mut().witnesses.push(*witness);
                (*at.borrow_mut())("witness");
                now.set(now.get() + took.1);
                Ok(())
            },
            serves: &mut || {
                let mut beheld = beheld.borrow_mut();
                beheld.looks += 1;
                Ok(beheld.looks > 1)
            },
        },
    );
    let mut beheld = beheld.into_inner();
    beheld.ended_us = now.get();
    let ended = ended.map(|(witness, fence)| {
        beheld.fence = Some(fence);
        witness
    });
    (ended, beheld)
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

/// The six gated writes in the zone loop's order with the witness between the designation and the fence,
/// as the store sees each: the attach record, a write of the volume's record and the write-back of the
/// shard's behind it; the standby's enrollment, the same two; the census slot; the designation, a write
/// of the shard's record; the witness; the end of the owner's attach entry, a write of the volume's
/// record and the shard's write-back; and the mark, a write of the volume's record.
fn ordered() -> [Wrote; 10] {
    let (volume, record) = (Key::Volume(volume_id()), Key::Shard(shard()));
    [
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(Key::Standbys(ZONE)),
        Wrote::Store(record),
        Wrote::Witness,
        Wrote::Store(volume),
        Wrote::Store(record),
        Wrote::Store(volume),
    ]
}

/// The witness of a nomination that waited once, for the pair: the clock reads 1,000 at its start and
/// one second more behind that wait, and the witness expires four seconds behind that reading.
fn witness(attempts: u32) -> Revalidated {
    Revalidated {
        shard: shard(),
        target: target(attempts),
        until_us: 5_001_000,
    }
}

/// A nomination makes the six gated writes in the zone loop's order, with the witness behind the
/// designation and ahead of the fence: the attach, the standby's own enrollment, the slot, the
/// designation, the witness, the end of the owner's attach entry and, behind two listings a settle time
/// apart, its mark. The witness names the `(g, owner, E)` the shard's record holds and expires four
/// seconds behind the clock's reading at its write. The slot and the designation name the standby at that
/// target, and the volume's record holds the owner's mark. A nomination that wrote the fence ahead of the
/// witness, or the witness ahead of the designation, fails the order.
///
/// The times of the fence, on a clock that steps one second a wait and stands seven seconds later behind
/// the end's write than ahead of it. The nomination asks for four listings: the end's, as the witness
/// expires; the first of the mark's, 300 s behind the reading behind the end's return; the second, 300 s
/// behind the first; and the mark's newest, at that reading. It waits 606 times: once for the pair, four
/// times for the witness's expiry, 600 times behind the end, and once between its two looks for the
/// service, the first of which finds none; it writes nothing in that wait. A nomination that waited a
/// settle time of 201 s, one that read the clock ahead of the end's return, and one that stated a listing
/// once and used it again each fail the four readings, and one that returned behind its mark with no
/// look for the service fails the looks.
///
/// The nomination returns that it wrote the mark, under the word `written` of its report's field, beside
/// the ten writes the store took, the mark's last among them. A nomination that named every end alike
/// fails here or in the cases of a mark that stands and of a record that names the standby owner.
#[test]
fn a_nomination_makes_the_six_gated_writes_in_their_order_with_the_witness_ahead_of_the_fence() {
    let store = served();
    let traced = Recorder::new(&store);
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), |_| {});
    assert_eq!(WITNESS_US, 4_000_000, "a witness lives four seconds");
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS))));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)]);
    let listed = [5_001_000, 312_001_000, 612_001_000, 612_001_000];
    assert_eq!(
        (beheld.listed_us.as_slice(), beheld.waits),
        (&listed[..], 606)
    );
    assert_eq!(beheld.looks, 2, "one look with no service and one with it");
    assert_eq!(writes(&traced), ordered());
    assert_eq!(beheld.fence.map(Fence::word), Some("written"));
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

/// The two halves of a lab takeover over one store and one clock. A nomination runs to its mark. The
/// standby's arm then runs for D over the records it left, with the local record that D's enrollment
/// persisted, on the clock as the nomination left it, and with a connect that finds no handle, as a
/// standby's does that waits at its controller's proven stop. The nomination's witness has expired on
/// that clock, so the fence's mark starts the takeover. The arm writes once, the compare-and-swap of the
/// shard's record, which names D owner at `E = 5` with no standby; its connect refuses, so the run ends
/// `Rerun(Takeover)` with no device command, the former owner's registration still the reservation's one
/// holder; and the next start reads the role `Restart`. The arm's wait is asked to stop in its third view
/// period, behind the one in which the mark starts the takeover: over a nomination whose records the
/// takeover refuses the arm starts nothing, ends `Stopped` with no write, and the case fails at its
/// assertion of the arm's end. So fails a nomination that left the owner's entry ended with no mark, one
/// that designated for another target than the shard's record holds, and one whose attach record the
/// standby's own record does not answer. The case shows that the two simulated halves agree, and nothing
/// of a device.
#[test]
fn the_standby_s_arm_takes_over_on_the_records_a_nomination_left_and_reruns_with_no_handle() {
    let store = served();
    let (ended, beheld) = nominated(&store, store.clone(), None, |_| {});
    let witness = ended.ok().flatten().expect("the nomination's witness");
    let local = beheld.local.expect("the record D's enrollment persisted");
    let now = Cell::new(beheld.ended_us);
    assert!(witness.until_us < now.get(), "the witness has expired");
    let registry = shared_table(vec![registrant(owner_pair(), 1, true)]);
    let before = shard_now(&store);
    let (exit, tenure, device, wrote) =
        stood_with_no_handle_within(&store, (d_host(), local), &registry, &now, witness, 3);
    assert_eq!(
        exit,
        Some(Exit::Rerun(Rerun::Takeover)),
        "the arm took over"
    );
    assert_eq!((tenure, device), (None, "refused"));
    assert!(commands(&registry).is_empty(), "no device command");
    assert_eq!(wrote, [Key::Shard(shard())], "the one compare-and-swap");
    let after = shard_now(&store);
    assert_eq!(after, taken(&before, d_host()));
    assert_eq!(
        (after.owner, after.attempts, after.standby),
        (d_host(), ATTEMPTS + 1, None)
    );
    let holders = registry.borrow().entries.clone();
    let holders: Vec<_> = holders.iter().filter(|entry| entry.holder).collect();
    assert_eq!(holders.len(), 1, "{holders:?}");
    assert_eq!(
        holders[0].pair,
        owner_pair(),
        "the former owner's pair holds"
    );
    let next = role(&mut client(&store), shard(), &holder_of(d_host()));
    assert_eq!(next, Ok(Role::Restart));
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
    let (ended, beheld) = nominated(&store, over, None, |_| {});
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS + 1))));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS + 1)]);
    let named = Entry {
        target: target(ATTEMPTS + 1),
        host: d_host(),
    };
    assert_eq!(slot(&store), Some(named));
    assert_eq!(shard_now(&store).standby, Some(d_host()));
}

/// A store over `inner` that runs `then` once, at the request of `at.2`'s kind on the key `at.0` that
/// `at.1` further such requests on that key precede: ahead of a write, behind a write's reply or behind
/// a read's.
struct Counted {
    inner: Shared,
    at: (Key, usize, Point),
    then: Option<Box<dyn FnOnce()>>,
}

impl Counted {
    fn run(&mut self, key: &Key, point: Point) {
        if (*key, point) != (self.at.0, self.at.2) {
            return;
        }
        match self.at.1.checked_sub(1) {
            Some(left) => self.at.1 = left,
            None => {
                if let Some(then) = self.then.take() {
                    then();
                }
            }
        }
    }
}

impl Store for Counted {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let read = self.inner.read(key);
        self.run(key, Point::AfterRead);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.run(key, Point::BeforeWrite);
        let outcome = self.inner.write(key, write);
        self.run(key, Point::AfterWrite);
        outcome
    }
}

/// STALE-RETRIES at the designation and at the second read of the target. The owner's `E` rises from 4 to
/// 5 at one of three places: behind the census slot's write, so the designation finds another target
/// than its slot's; ahead of the designation's write, the nomination's second write of the shard's record,
/// so that write loses its version condition; and behind the designation's write, ahead of the second
/// read of the target. In each the nomination starts again at the read of the target, and writes one
/// witness, which names `E = 5`, as the census slot does. A nomination that ended at the designation's
/// refusal fails the first two rows, and one that read the target once writes its witness for `E = 4` in
/// the third, a target the shard's record no longer holds.
#[test]
fn a_target_that_moves_at_the_designation_is_retried_and_the_one_witness_names_the_new_target() {
    let record = Key::Shard(shard());
    let rows = [
        (
            "behind the slot's write",
            (Key::Standbys(ZONE), 0, Point::AfterWrite),
        ),
        (
            "ahead of the designation's write",
            (record, 1, Point::BeforeWrite),
        ),
        (
            "behind the designation's write",
            (record, 1, Point::AfterWrite),
        ),
    ];
    let named = Entry {
        target: target(ATTEMPTS + 1),
        host: d_host(),
    };
    let mut wrong = Vec::new();
    for (row, at) in rows {
        let store = served();
        let moved = store.clone();
        let bump = move || {
            let mut owner = client(&moved);
            let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.bump(&read).expect("the owner's next attempt");
        };
        let over = Counted {
            inner: store.clone(),
            at,
            then: Some(Box::new(bump)),
        };
        let (ended, beheld) = nominated(&store, over, None, |_| {});
        let held = ended.as_ref().ok() == Some(&Some(witness(ATTEMPTS + 1)))
            && beheld.witnesses == [witness(ATTEMPTS + 1)]
            && slot(&store) == Some(named)
            && shard_now(&store).standby == Some(d_host());
        if !held {
            let stands = (slot(&store), shard_now(&store).standby);
            wrong.push((row, format!("{ended:?}"), beheld.witnesses, stands));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, end, witnesses, (slot, standby)): {wrong:#?}"
    );
}

/// STALE-RETRIES inside the fence. At the 450th wait behind the end of the owner's entry, in the second
/// settle time, the owner's `E` rises from 4 to 5. The mark's step finds another target and the
/// nomination starts again at the read of the target: it writes a second witness, which names `E = 5`,
/// waits for that witness's expiry, and waits both settle times again from a reading behind the second
/// end's return before it writes the mark. The seven listings stand at the end of the first round, 300 s
/// and 600 s behind its return, at the end of the second round, 300 s and 600 s behind that, and at the
/// mark. A nomination that kept the first witness for the new target, or that marked on the first
/// round's listings and waits, fails the witnesses or the readings.
#[test]
fn a_target_that_moves_inside_the_fence_asks_a_second_witness_and_both_settle_times_again() {
    let store = served();
    let waits = Cell::new(0_usize);
    let bump = |point: &'static str| {
        waits.set(waits.get() + usize::from(point == "wait"));
        if point == "wait" && waits.get() == 1 + 4 + 450 {
            let mut owner = client(&store);
            let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.bump(&read).expect("the owner's next attempt");
        }
    };
    let (ended, beheld) = nominated(&store, store.clone(), None, bump);
    let second = Revalidated {
        shard: shard(),
        target: target(ATTEMPTS + 1),
        until_us: 616_001_000,
    };
    assert_eq!(ended.ok(), Some(Some(second)));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS), second]);
    let listed = [
        5_001_000,
        312_001_000,
        612_001_000,
        616_001_000,
        916_001_000,
        1_216_001_000,
        1_216_001_000,
    ];
    assert_eq!(beheld.listed_us, listed);
    assert_eq!(beheld.waits, 1 + 4 + 600 + 4 + 600 + 1);
    assert!(volume_now(&store).deposed(owner_host()).is_some());
}

/// FENCE-STATED on a clock on which a listing takes time: each returns eleven seconds behind its request.
/// The first listing of the mark is dated behind its return and the second ahead of its request, and a
/// settle time lies between the two. Worked by hand for a nomination with no retry: the witness is
/// written at 1,001,000 and expires at 5,001,000, where the end's listing is asked; it returns at
/// 16,001,000, the end's write takes seven seconds, and the reading behind it is 23,001,000. The first
/// listing is asked 300 s behind that, at 323,001,000, and returns at 334,001,000; the second is asked
/// 300 s behind that return, at 634,001,000, and the mark's newest behind its return, at 645,001,000.
/// The second half moves the target inside the fence, as the case above does, and holds the same
/// distance in the first round and in the retried one. A nomination that dated the first listing ahead
/// of its request asks the second 300 s behind that request, 289 s behind the first's return, and fails
/// each half. The two dates that the fence is given are readings of the clock: the first listing's is
/// held by that distance, and the second's by the readings, of which one stands at its request and none
/// at its return. A nomination that dated the second listing behind its return reads the clock there.
#[test]
fn the_second_listing_of_the_mark_is_asked_a_settle_time_behind_the_first_s_return() {
    const LISTING_US: u64 = 11_000_000;
    let store = served();
    let took = (LISTING_US, 0);
    let (ended, beheld) = nominated_taking(&store, store.clone(), None, |_| {}, took);
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS))));
    let listed = [5_001_000, 323_001_000, 634_001_000, 645_001_000];
    assert_eq!(
        (beheld.listed_us.as_slice(), beheld.waits),
        (&listed[..], 606)
    );
    assert_eq!(beheld.returned_us[1], 334_001_000);
    assert_eq!(beheld.listed_us[2] - beheld.returned_us[1], 300_000_000);
    let read = |at: u64| beheld.read_us.iter().filter(|read| **read == at).count();
    assert_eq!((read(634_001_000) > 0, read(645_001_000)), (true, 0));
    assert!(volume_now(&store).deposed(owner_host()).is_some());

    let store = served();
    let waits = Cell::new(0_usize);
    let bump = |point: &'static str| {
        waits.set(waits.get() + usize::from(point == "wait"));
        if point == "wait" && waits.get() == 1 + 4 + 450 {
            let mut owner = client(&store);
            let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            owner.bump(&read).expect("the owner's next attempt");
        }
    };
    let (ended, beheld) = nominated_taking(&store, store.clone(), None, bump, took);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(
        beheld.listed_us.len(),
        7,
        "two rounds of three and the newest"
    );
    for (first, second) in [(1, 2), (4, 5)] {
        let apart = beheld.listed_us[second] - beheld.returned_us[first];
        assert_eq!(apart, 300_000_000, "the listings {first} and {second}");
    }
    assert!(volume_now(&store).deposed(owner_host()).is_some());
}

/// FENCE-STATED: each of the mark's three samples of the listing is stated anew, the two that stand a
/// settle time apart and the newest. Three rows put the former owner's instance into one sample alone:
/// the first listing of the mark, the second, and the newest, with the standby's instance alone in every
/// other listing, the end's among them. Each ends with the fence's refusal: the owner's entry stands
/// ended with no mark, and no service is looked for. The newest listing is asked for in the third row
/// alone, since the mark's step refuses over the two samples ahead of it. A
/// nomination that stated a listing once and used its rows again for a later sample, the end's for the
/// first, the first's for the second or the second's for the newest, writes the mark in the row whose
/// one sample it never read.
#[test]
fn the_former_instance_in_one_sample_of_the_mark_s_listings_ends_the_nomination_with_no_mark() {
    let rows = [
        ("the first listing of the mark", 1, 3),
        ("the second listing of the mark", 2, 3),
        ("the mark's newest listing", 3, 4),
    ];
    let mut wrong = Vec::new();
    for (row, call, asked) in rows {
        let store = served();
        let former = Some(("former", call));
        let (ended, beheld) =
            nominated_failing(&store, store.clone(), None, |_| {}, (0, 0), former);
        let refused = ReconcileError::Conflict;
        let held = matches!(&ended, Err(Unnominated::Fence(fence)) if *fence == refused)
            && volume_now(&store).ended(owner_host())
            && volume_now(&store).deposed(owner_host()).is_none()
            && (beheld.listed_us.len(), beheld.looks) == (asked, 0);
        if !held {
            let marked = volume_now(&store).deposed(owner_host());
            wrong.push((row, format!("{ended:?}"), marked, beheld));
        }
    }
    assert!(wrong.is_empty(), "(row, end, mark, beside): {wrong:#?}");
}

/// FENCE-STATED: the end of the owner's entry is asked over a listing that names both instances of the
/// pair, the owner's added to the caller's statement, so the end is refused over a statement in which
/// the standby's instance does not stand. The fixture's listing names no instance at its first call, the
/// end's, and the standby's instance at every later one. The end is refused over the first listing with
/// no write, and the nomination starts again at the read of the target: it writes a second witness, at
/// the first one's expiry, and the owner's entry is live when each of the two is written. It then ends
/// the entry over its second listing and marks it. A nomination that asked the end over its caller's
/// statement alone ends the owner's entry over the listing that names no instance, behind one witness:
/// the owner stands down for a standby that no listing showed.
#[test]
fn an_end_over_a_listing_with_no_standby_is_refused_and_the_nomination_starts_again() {
    let store = served();
    let live = RefCell::new(Vec::new());
    let at = |point: &'static str| {
        if point == "witness" {
            let ended = volume_now(&store).ended(owner_host());
            live.borrow_mut().push(!ended);
        }
    };
    let empty = Some(("empty", 0));
    let (ended, beheld) = nominated_failing(&store, store.clone(), None, at, (0, 0), empty);
    let second = Revalidated {
        until_us: 9_001_000,
        ..witness(ATTEMPTS)
    };
    assert_eq!(
        (beheld.witnesses.as_slice(), live.into_inner().as_slice()),
        (&[witness(ATTEMPTS), second][..], &[true, true][..]),
        "two witnesses, with the owner's entry live at each"
    );
    assert_eq!(ended.ok(), Some(Some(second)));
    let listed = [5_001_000, 9_001_000, 316_001_000, 616_001_000, 616_001_000];
    assert_eq!(beheld.listed_us, listed);
    assert!(volume_now(&store).deposed(owner_host()).is_some());
}

/// The witness expires four seconds behind the clock's reading ahead of its write (ORDER), and a write
/// that takes longer leaves no time in which it is live: here the write takes five seconds, so it
/// returns at 6,001,000, behind the expiry of 5,001,000. The fence waits for nothing more: the end's
/// listing is asked at that return, and the nomination ends at its mark behind the 600 waits of the two
/// settle times alone. A nomination that counted the four seconds from the write's return would name
/// another expiry and wait four times ahead of the end's listing.
#[test]
fn a_witness_whose_write_outlasts_its_four_seconds_is_followed_by_the_fence_at_once() {
    let store = served();
    let took = (0, WITNESS_US + 1_000_000);
    let (ended, beheld) = nominated_taking(&store, store.clone(), None, |_| {}, took);
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS))));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)]);
    assert_eq!(beheld.listed_us[0], 6_001_000, "the end's listing");
    assert_eq!(beheld.waits, 1 + 600 + 1);
    assert!(volume_now(&store).deposed(owner_host()).is_some());
}

/// FENCE-ENDS-THE-WITNESSES in mid-run. At the 450th wait behind the end of the owner's entry the
/// shard's record comes to name the standby's host owner, as the takeover's write leaves it. The mark's
/// step finds another target, the nomination reads the record again and looks for the service alone: it
/// ends with the witness it wrote, writes no second one and no mark, and asks for no further listing. A
/// nomination that went on to reserve for the record it found ends with the reconciler's refusal in
/// the place of its witness, and one that ended on the moved target with the fence's: each fails the
/// case at its end. It returns `none` for the mark, which it did not write: one that named the end of
/// the owner's entry a mark written reads `written` here.
#[test]
fn a_record_that_names_the_standby_owner_in_mid_run_ends_with_the_earlier_witness_and_no_mark() {
    use crate::failover::takeover::tests::{rewrite, taken};
    let store = served();
    let waits = Cell::new(0_usize);
    let take = |point: &'static str| {
        waits.set(waits.get() + usize::from(point == "wait"));
        if point == "wait" && waits.get() == 1 + 4 + 450 {
            rewrite(&store, |record| taken(&record, d_host()));
        }
    };
    let (ended, beheld) = nominated(&store, store.clone(), None, take);
    assert_eq!(ended.ok(), Some(Some(witness(ATTEMPTS))));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)]);
    assert_eq!(beheld.listed_us, [5_001_000, 312_001_000, 612_001_000]);
    assert_eq!((beheld.waits, beheld.looks), (1 + 4 + 600 + 1, 2));
    assert_eq!(volume_now(&store).deposed(owner_host()), None);
    assert_eq!(beheld.fence.map(Fence::word), Some("none"));
}

/// FENCE-ENDS-THE-WITNESSES ahead of the first witness. Behind the standby's enrollment, inside the
/// nomination's first wait, the shard's record comes to name the standby's host owner, as a takeover's
/// write leaves it. The nomination's first read of the target finds it: it reserves nothing, designates
/// nothing and writes no witness, looks for the service alone and ends with no witness. Its writes are
/// the attach record's and, through the fixture's standby, the enrollment's; the census holds no slot;
/// it asks for no listing, and it waits twice, for the pair and
/// between its two looks for the service. A nomination that held the record's owner to its own host
/// only behind a witness goes on to reserve here and ends with the reconciler's refusal in the place
/// of this end: it fails the case at its end. It returns `none` for the mark, beside requests that
/// hold no write behind the enrollment's.
#[test]
fn a_record_that_names_the_standby_owner_at_the_first_target_ends_with_no_witness_and_no_slot() {
    use crate::failover::takeover::tests::{rewrite, taken};
    let store = served();
    let traced = Recorder::new(&store);
    let take = |point: &'static str| {
        if point == "enrolled" {
            rewrite(&store, |record| taken(&record, d_host()));
        }
    };
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), take);
    assert_eq!(ended.ok(), Some(None));
    assert!(beheld.witnesses.is_empty(), "{:?}", beheld.witnesses);
    assert!(beheld.listed_us.is_empty(), "{:?}", beheld.listed_us);
    assert_eq!((beheld.waits, beheld.looks), (1 + 1, 2));
    assert_eq!(writes(&traced), ordered()[..4]);
    assert_eq!(slot(&store), None);
    assert_eq!(volume_now(&store).deposed(owner_host()), None);
    assert_eq!(beheld.fence.map(Fence::word), Some("none"));
}

/// FENCE-STATED over a mark that stands. A second nomination over the records a first one left finds
/// the owner's mark: it writes its witness, waits for that witness's expiry, and then writes no mark,
/// states no listing and waits no settle time, so its waits are the four of the expiry and the one
/// between its two looks for the service. It writes nothing behind its witness, and the volume's record
/// stands as the first nomination left it. A nomination that wrote the end or the mark again, or that
/// waited a settle time for a mark that stood, fails.
///
/// The two nominations return what each did with the mark: the first `written`, the second `standing`,
/// beside requests that hold no write behind its witness. A nomination that returned `written` for a
/// mark it found gives a cycle over a standing mark, which does not count, the report of one that does.
#[test]
fn a_nomination_over_a_standing_mark_writes_no_mark_and_waits_no_settle_time() {
    let store = served();
    let (first, ran) = nominated(&store, store.clone(), None, |_| {});
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(ran.fence.map(Fence::word), Some("written"));
    let marked = volume_now(&store);
    assert!(
        marked.deposed(owner_host()).is_some(),
        "the first nomination's mark"
    );
    let traced = Recorder::new(&store);
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), |_| {});
    let again = Revalidated {
        until_us: 4_001_000,
        ..witness(ATTEMPTS)
    };
    assert_eq!(ended.ok(), Some(Some(again)));
    assert_eq!((beheld.waits, beheld.listed_us.len()), (4 + 1, 0));
    let wrote = writes(&traced);
    let witnessed = wrote.iter().position(|write| *write == Wrote::Witness);
    assert_eq!(witnessed.map(|at| &wrote[at + 1..]), Some(&[][..]));
    assert_eq!(volume_now(&store), marked);
    assert_eq!(beheld.fence.map(Fence::word), Some("standing"));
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
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), |_| {});
    let refused = ReconcileError::Population(Refusal::Taken);
    assert!(
        matches!(&ended, Err(Unnominated::Census(census)) if *census == refused),
        "{ended:?}"
    );
    assert_eq!(beheld.witnesses, []);
    assert_eq!(writes(&traced), ordered()[..4]);
    assert_eq!(slot(&store), Some(taken));
    assert_eq!(shard_now(&store).standby, None);
}

/// A store over `inner`, which reaches `store`, in which one write ends unknown, as a write that timed
/// out: the write of `key` that `ahead` further writes of that key precede. The store takes that write
/// where `commit` and never otherwise, and its answer is lost in both.
struct LosesAnswer<S> {
    inner: S,
    store: Shared,
    key: Key,
    ahead: Option<usize>,
    commit: bool,
}

impl<S: Store> Store for LosesAnswer<S> {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if *key == self.key
            && let Some(ahead) = self.ahead
        {
            if ahead == 0 {
                let commit = self.commit;
                self.store.schedule(Arm::Timeout { commit });
            }
            self.ahead = ahead.checked_sub(1);
        }
        self.inner.write(key, write)
    }
}

/// REFUSAL-ENDS for a write whose answer is lost. The write of the fence's mark ends unknown in two rows:
/// in the first the store took it, in the second it never did. In both the nomination ends with the
/// fence's error, which holds the store's unknown outcome. It looks for no service, waits no further time,
/// writes no second witness and sends no request behind the mark's, and the volume's record holds the
/// owner's mark in the first row alone. A nomination that started again behind the unknown answer finds
/// its own committed mark in the first row, takes it for a mark that stood and goes on to its look and its
/// report; in the second row it waits both settle times again and writes the mark a second time. The
/// word's usage discards the cycle of a nomination whose write ended unknown.
#[test]
fn a_mark_whose_write_ends_unknown_ends_the_nomination_with_the_fence_s_error_and_no_look() {
    for commit in [true, false] {
        let store = served();
        let traced = Recorder::new(&store);
        // The mark is the nomination's third write of the volume's record, behind its attach record and
        // the end of the owner's entry: the standby's enrollment goes through a client of its own.
        let over = LosesAnswer {
            inner: traced.clone(),
            store: store.clone(),
            key: Key::Volume(volume_id()),
            ahead: Some(2),
            commit,
        };
        let (ended, beheld) = nominated(&store, over, Some(&traced), |_| {});
        let unknown = ReconcileError::Store(StoreError::Unknown);
        assert!(
            matches!(&ended, Err(Unnominated::Fence(refused)) if *refused == unknown),
            "commit={commit}: {ended:?}"
        );
        assert_eq!(beheld.witnesses, [witness(ATTEMPTS)], "commit={commit}");
        assert_eq!(
            (beheld.looks, beheld.waits),
            (0, 1 + 4 + 600),
            "commit={commit}"
        );
        assert_eq!(writes(&traced), ordered(), "commit={commit}");
        let marked = volume_now(&store).deposed(owner_host());
        assert_eq!(marked.is_some(), commit, "the mark stored");
    }
}

/// REFUSAL-ENDS for an answer that is lost at each write ahead of the mark, as the case above holds it
/// for the mark: the attach record, the census slot, the designation and the end of the owner's entry.
/// Each write ends unknown in two rows, taken by the store in the first and never in the second. The
/// nomination ends with the error of the step whose write it was, which holds the store's unknown
/// outcome; it sends no request behind that write, writes no witness behind it and looks for no service;
/// and the store holds the write in the first row alone. A nomination that started again behind such an
/// answer reaches its mark and its report in each of the eight rows.
#[test]
fn a_write_ahead_of_the_mark_that_ends_unknown_ends_the_nomination_with_its_step_s_error() {
    type Step = fn(&Unnominated) -> Option<&ReconcileError>;
    type Stored = fn(&Shared) -> bool;
    // A write's name, its key and how many of the nomination's writes of that key precede it, its step,
    // how many of a whole nomination's writes are sent, how many witnesses, and whether the store holds it.
    type Row = (&'static str, Key, usize, Step, usize, usize, Stored);
    let rows: [Row; 4] = [
        (
            "the attach record",
            Key::Volume(volume_id()),
            0,
            |end| match end {
                Unnominated::Attach(refused) => Some(refused),
                _ => None,
            },
            1,
            0,
            |store| volume_now(store).attach_key(d_host()).is_some(),
        ),
        (
            "the census slot",
            Key::Standbys(ZONE),
            0,
            |end| match end {
                Unnominated::Census(refused) => Some(refused),
                _ => None,
            },
            5,
            0,
            |store| slot(store).is_some(),
        ),
        (
            "the designation",
            Key::Shard(shard()),
            1,
            |end| match end {
                Unnominated::Designation(refused) => Some(refused),
                _ => None,
            },
            6,
            0,
            |store| shard_now(store).standby == Some(d_host()),
        ),
        (
            "the end of the owner's entry",
            Key::Volume(volume_id()),
            1,
            |end| match end {
                Unnominated::Fence(refused) => Some(refused),
                _ => None,
            },
            8,
            1,
            |store| volume_now(store).ended(owner_host()),
        ),
    ];
    let unknown = ReconcileError::Store(StoreError::Unknown);
    let mut wrong = Vec::new();
    for (row, key, ahead, step, sent, witnessed, stored) in rows {
        for commit in [true, false] {
            let store = served();
            let traced = Recorder::new(&store);
            let over = LosesAnswer {
                inner: traced.clone(),
                store: store.clone(),
                key,
                ahead: Some(ahead),
                commit,
            };
            let (ended, beheld) = nominated(&store, over, Some(&traced), |_| {});
            let wrote = writes(&traced);
            let held = ended.as_ref().err().and_then(step) == Some(&unknown)
                && wrote == ordered()[..sent]
                && beheld.witnesses == [witness(ATTEMPTS)][..witnessed]
                && beheld.looks == 0
                && stored(&store) == commit;
            if !held {
                let end = format!("{ended:?}");
                wrong.push((row, commit, end, wrote, stored(&store)));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, commit, end, writes, stored): {wrong:#?}"
    );
}

/// A store over `inner` whose next read gives no value where `fails` is set, which that read clears.
struct FailsRead<'f, S> {
    inner: S,
    fails: &'f Cell<bool>,
}

impl<S: Store> Store for FailsRead<'_, S> {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match self.fails.replace(false) {
            true => Err(Unavailable),
            false => self.inner.read(key),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }
}

/// REFUSAL-ENDS beside the store's refusals: a callback that fails, and a read that gives no value,
/// each end the nomination with the end that names it, with no look for the service and no write
/// behind the ones that stood ahead of the failure. Each row fails one call and holds the end, how many
/// of the ten writes of a whole nomination stand, in their order, and how many witnesses. The witness's
/// write: six writes, through the designation. The clock at the reading that dates the witness: the same
/// six. The clock at its hundredth reading behind that one, inside the first settle time: nine, through
/// the end of the owner's entry and its write-back, and no mark. The listing of the end: seven, through
/// the witness. The first listing of the mark: nine. The first wait for the witness's expiry: seven. And
/// the wait for the pair's first read of the volume's record behind the standby's enrollment: four, the
/// attach record and the enrollment, with no slot. A nomination that went on behind one of the seven
/// reaches its mark and its look in that row.
#[test]
fn a_callback_or_a_read_that_fails_ends_the_nomination_with_its_end_and_no_further_write() {
    type Named = fn(&Unnominated) -> bool;
    type Failing = (
        &'static str,
        Option<(&'static str, usize)>,
        Named,
        usize,
        usize,
    );
    let clock: Named = |end| matches!(end, Unnominated::Clock);
    let listing: Named = |end| matches!(end, Unnominated::Listing);
    let rows: [Failing; 7] = [
        (
            "the witness's write",
            Some(("witness", 0)),
            |end| matches!(end, Unnominated::Witness(_)),
            6,
            0,
        ),
        (
            "the clock ahead of the witness",
            Some(("clock", 0)),
            clock,
            6,
            0,
        ),
        (
            "the clock inside a settle time",
            Some(("clock", 100)),
            clock,
            9,
            1,
        ),
        (
            "the listing of the end",
            Some(("listing", 0)),
            listing,
            7,
            1,
        ),
        (
            "the first listing of the mark",
            Some(("listing", 1)),
            listing,
            9,
            1,
        ),
        (
            "the first wait for the witness's expiry",
            Some(("wait", 1)),
            |end| matches!(end, Unnominated::Look(_)),
            7,
            1,
        ),
        (
            "a read behind the standby's enrollment",
            None,
            |end| matches!(end, Unnominated::Records(StoreError::Unavailable)),
            4,
            0,
        ),
    ];
    let mut wrong = Vec::new();
    for (row, fails, named, stand, witnessed) in rows {
        let store = served();
        let traced = Recorder::new(&store);
        let unread = Cell::new(false);
        let over = FailsRead {
            inner: traced.clone(),
            fails: &unread,
        };
        let at = |point: &'static str| unread.set(fails.is_none() && point == "enrolled");
        let (ended, beheld) = nominated_failing(&store, over, Some(&traced), at, (0, 0), fails);
        let wrote = writes(&traced);
        let held = ended.as_ref().is_err_and(named)
            && wrote == ordered()[..stand]
            && beheld.witnesses == [witness(ATTEMPTS)][..witnessed]
            && beheld.looks == 0;
        if !held {
            wrong.push((row, format!("{ended:?}"), wrote, beheld));
        }
    }
    assert!(wrong.is_empty(), "(row, end, writes, beside): {wrong:#?}");
}

/// A store over `inner` in which one read of the volume's record gives no value: the read of that record
/// that `ahead` further reads of it precede, counted from where the cell is set. `then` runs at that
/// read, ahead of its answer.
struct LosesRead<'l, S> {
    inner: S,
    ahead: &'l Cell<Option<usize>>,
    then: &'l dyn Fn(),
}

impl<S: Store> Store for LosesRead<'_, S> {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if *key == Key::Volume(volume_id())
            && let Some(ahead) = self.ahead.get()
        {
            self.ahead.set(ahead.checked_sub(1));
            if ahead == 0 {
                (self.then)();
                return Err(Unavailable);
            }
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }
}

/// CYCLE-ENDS where a step's refusal stands ahead of a read that failed. The end of the owner's entry
/// reads the volume's record and then the shard's, and answers `Stale` for a shard's record that moved
/// ahead of the volume read's error. Here that read of the volume's record fails as unavailable, the
/// second read of it behind the end's listing, and the owner's `E` rises from 4 to 5 beside it, so the
/// end answers `Stale` and the client's tally counts the read. The nomination ends by name on that
/// tally, with the cycle's end that an unavailable read names and no mark: it writes nothing behind the
/// failed read, so its writes stop at the one witness, and it looks for no service. A nomination that
/// took the `Stale` for a target that moved starts again at the read of the target and writes a second
/// witness, for `E = 5`, and then the fence, in a cycle that the failed read ended.
#[test]
fn a_read_that_failed_beside_a_target_that_moved_ends_the_nomination_on_its_client_s_tally() {
    let store = served();
    let traced = Recorder::new(&store);
    let ahead = Cell::new(None);
    let bump = || {
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        owner.bump(&read).expect("the owner's next attempt");
    };
    let over = LosesRead {
        inner: traced.clone(),
        ahead: &ahead,
        then: &bump,
    };
    let listed = Cell::new(false);
    // The deposition's read of the volume's record stands behind the end's listing, and the end's
    // own read behind that.
    let arm = |point: &'static str| {
        if point == "listing" && !listed.replace(true) {
            ahead.set(Some(1));
        }
    };
    let (ended, beheld) = nominated(&store, over, Some(&traced), arm);
    let wrote = writes(&traced);
    let unavailable = CycleEnd::Unavailable;
    assert!(
        matches!(&ended, Err(Unnominated::Cycle { end, marked: false }) if *end == unavailable),
        "{ended:?}, behind the witnesses {:?}",
        beheld.witnesses
    );
    assert_eq!(
        ahead.get(),
        None,
        "the end's read of the volume's record failed"
    );
    assert_eq!(Target::of(&shard_now(&store)), target(ATTEMPTS + 1));
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)]);
    assert_eq!(wrote, ordered()[..7]);
    assert_eq!(beheld.looks, 0);
    let line = ended.err().map(|end| end.to_string());
    let said = "cycle: a store request failed as unavailable, and the nomination ends with the store's \
                cycle";
    assert_eq!(line.as_deref(), Some(said));
}

/// A nomination ends by name ahead of its first write where the records do not show the pair it is given:
/// an owner whose instance the standby's lookup does not give; the standby's own host as the owner;
/// another active volume than the standby's; and a live attach entry of a third host, which the row
/// records for host C through the reconciler. The first row's lookup knows D alone, the second row's
/// standby is A itself, the third row's standby holds another volume, and the fourth row's records hold
/// C's attach. A nomination that took its own instance for an unlisted owner, or that went on for the host
/// the record names owner, ends with the attach record's refusal, which names no owner; one that read
/// neither the record's volume nor its entries writes its attach record in the third and fourth rows.
/// The last row's shard record states the reach of one instance, as a seed over a mapping of a single
/// reach states it, under the owner and the volume of the pair: the nomination ends at its first step,
/// the attach record, which the reconciler refuses for such a record behind its two reads, and the line
/// names that refusal. A nomination that took that refusal for a record written goes on to its wait.
#[test]
fn records_that_do_not_show_the_pair_end_the_nomination_ahead_of_its_first_write() {
    use crate::failover::records::Reach;
    use crate::failover::records::VolumeId;
    use crate::failover::takeover::tests::{holder_on, rewrite};
    let d_alone = |host: Host| (host == d_host()).then(|| instance_of(host));
    let other = VolumeId::new("vol-0fedcba9876543210").expect("a volume ID");
    let elsewhere = holder_on(other, d_host(), instance_of(d_host()));
    let rows: [(&str, Lookup<'_>, crate::failover::poll::Holder); 5] = [
        ("an unlisted owner", &d_alone, holder_of(d_host())),
        ("the standby's own host", &listed, holder_of(owner_host())),
        ("another active volume", &listed, elsewhere),
        ("a third host's live entry", &listed, holder_of(d_host())),
        ("a shard of single reach", &listed, holder_of(d_host())),
    ];
    let mut wrong = Vec::new();
    for (row, instance, holder) in rows {
        let store = served();
        let bounds = bounds_of(limits());
        if row == "a third host's live entry" {
            third_attaches(&store);
        }
        if row == "a shard of single reach" {
            let single = |record| ShardRecord {
                reach: Reach::Instance,
                spare: None,
                ..record
            };
            rewrite(&store, single);
        }
        let traced = Recorder::new(&store);
        let named = Standby {
            holder,
            instance,
            ..standby(&bounds)
        };
        let ended = short(&named, traced.clone());
        let refused = match (row, &ended) {
            ("another active volume", Err(Unnominated::Volume(active))) => *active == volume_id(),
            ("a third host's live entry", Err(Unnominated::Third(third))) => *third == c_host(),
            ("a shard of single reach", Err(refused @ Unnominated::Attach(_))) => {
                refused.to_string() == "the standby's attach record: SingleReach"
            }
            ("an unlisted owner" | "the standby's own host", Err(Unnominated::Owner(owner))) => {
                *owner == owner_host()
            }
            _ => false,
        };
        let wrote = writes(&traced);
        if !refused || !wrote.is_empty() {
            wrong.push((row, format!("{ended:?}"), wrote));
        }
    }
    assert!(wrong.is_empty(), "(row, end, writes): {wrong:#?}");
}

/// AHEAD-OF-THE-FIRST-WRITE for a host outside the pair, by the takeover's own rule. Host C's attach
/// entry is ended with no mark: a takeover refuses beside it, and the nomination ends by name with
/// nothing written. With C's mark behind that end the entry is fenced and the nomination passes it: it
/// ends at its next check, since D's entry would be the volume's third. A nomination that refused a live
/// entry alone goes on in the first row and would fence the owner for a standby that refuses in every
/// period; one that refused every entry of a third host ends on C in the second.
#[test]
fn a_third_host_s_entry_that_no_fence_closed_ends_the_nomination_ahead_of_its_first_write() {
    use crate::failover::records::EventKind;
    use crate::failover::takeover::tests::rewrite_volume;
    let bounds = bounds_of(limits());
    let store = served();
    third_attaches(&store);
    rewrite_volume(&store, |record| {
        let (seq, _) = record.latest(c_host()).expect("C's entry");
        let mut entries = record.events.iter_mut();
        let entry = entries.rfind(|entry| entry.seq == seq);
        entry.expect("C's entry").kind = EventKind::Ended;
    });
    let traced = Recorder::new(&store);
    let ended = short(&standby(&bounds), traced.clone());
    assert!(
        matches!(ended, Err(Unnominated::Third(third)) if third == c_host()),
        "{ended:?}"
    );
    assert_eq!(writes(&traced), []);
    rewrite_volume(&store, |record| {
        let era = crate::failover::records::ERA;
        (record.push(EventKind::Detach, c_host(), era)).expect("C's mark");
    });
    let ended = short(&standby(&bounds), traced.clone());
    assert!(matches!(ended, Err(Unnominated::Incarnation)), "{ended:?}");
    assert_eq!(writes(&traced), []);
}

/// What a row of the attempts' bound does to the shard's record as the standby enrolls: nothing, the
/// owner's next attempt, or a takeover's write for the standby.
#[derive(Clone, Copy)]
enum Enrolling {
    Stands,
    Bumped,
    Taken,
}

/// TWO-ATTEMPTS. A takeover's write takes one attempt and the standby's own restart a second, and the
/// nomination holds the shard's record to the planned transfer's bound, `E` at most `ATTEMPTS_MAX - 2`.
/// Four rows: the nomination's first read, and its first read of the target in the loop, where the
/// owner's `E` rose by one as the standby enrolled, each at the last `E` that passes and at the first
/// that is turned down. At the last `E` that passes the nomination runs to its mark, with its witness
/// for that `E`. At the first that is turned down it ends by name: at the first read the store's
/// requests hold no write, and in the loop they hold the attach record's and the enrollment's, with no
/// slot and no witness. A nomination that read no attempt counter runs to its mark in the two rows that
/// are turned down, and fences the owner for a standby whose restart is refused; one that held the
/// bound one attempt lower ends the two rows that pass.
///
/// The fifth row is a record that is not held to the bound. As the standby enrolls, the shard's record
/// comes to name the standby's host owner at `ATTEMPTS_MAX - 1`, as a takeover's write from the last
/// `E` that passes leaves it. The nomination ends well with no witness, with `none` for the mark and
/// with no write behind that read. A nomination that held every read of the target to the bound ends by
/// name behind a takeover that committed.
#[test]
fn a_record_with_room_for_fewer_than_two_attempts_ends_the_nomination_ahead_of_its_next_write() {
    use crate::failover::records::ATTEMPTS_MAX;
    use crate::failover::takeover::tests::{rewrite, taken};
    let last = ATTEMPTS_MAX - 2;
    // A row's name, the `E` at the nomination's start, what the record does as the standby enrolls, the
    // end (the witness's `E`, or none, of a nomination that ran; the `E` of one that the bound ended),
    // and how many of a whole nomination's ten writes stand.
    type Row = (
        &'static str,
        u32,
        Enrolling,
        Result<Option<u32>, u32>,
        usize,
    );
    let rows: [Row; 5] = [
        (
            "the first read, passed",
            last,
            Enrolling::Stands,
            Ok(Some(last)),
            10,
        ),
        (
            "the first read, turned down",
            last + 1,
            Enrolling::Stands,
            Err(last + 1),
            0,
        ),
        (
            "a read of the loop, passed",
            last - 1,
            Enrolling::Bumped,
            Ok(Some(last)),
            10,
        ),
        (
            "a read of the loop, turned down",
            last,
            Enrolling::Bumped,
            Err(last + 1),
            4,
        ),
        (
            "the standby's host named owner",
            last,
            Enrolling::Taken,
            Ok(None),
            4,
        ),
    ];
    let mut wrong = Vec::new();
    for (row, attempts, enrolling, end, stand) in rows {
        let store = served_at(attempts);
        let traced = Recorder::new(&store);
        let moves = |point: &'static str| match (point, enrolling) {
            ("enrolled", Enrolling::Bumped) => {
                let mut owner = client(&store);
                let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                owner.bump(&read).expect("the owner's next attempt");
            }
            ("enrolled", Enrolling::Taken) => rewrite(&store, |record| taken(&record, d_host())),
            _ => {}
        };
        let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), moves);
        let wrote = writes(&traced);
        let witnessed: Vec<Revalidated> = end.ok().flatten().map(witness).into_iter().collect();
        let named = match (&ended, end) {
            (Err(Unnominated::Attempts(held)), Err(turned)) => *held == turned,
            (Ok(ran), Ok(_)) => *ran == witnessed.first().copied(),
            _ => false,
        };
        let marked = volume_now(&store).deposed(owner_host()).is_some();
        let fence = end
            .ok()
            .map(|witness| witness.map_or("none", |_| "written"));
        let held = named
            && wrote == ordered()[..stand]
            && beheld.witnesses == witnessed
            && beheld.fence.map(Fence::word) == fence
            && marked == (stand == 10)
            && (stand == 10 || slot(&store).is_none());
        if !held {
            let end = format!("{ended:?}, fence {:?}", beheld.fence);
            wrong.push((row, end, wrote.len(), beheld.witnesses, marked));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, end, writes, witnesses, mark): {wrong:#?}"
    );
}

/// PAIR-HELD. Behind the nomination's first read and its attach record, as the standby enrolls, the
/// shard's record comes to name host C owner, a host outside the pair, and in a second row another active
/// volume. The nomination's next read of the target ends it by name, with no slot, no designation and no
/// witness. A nomination that held the pair at its first read alone goes on to the reservation with the
/// first owner's instance, for an owner or a volume that is not the pair's, and ends by whichever refusal
/// the reconciler's own reads meet.
#[test]
fn a_record_that_leaves_the_pair_behind_the_first_read_ends_the_nomination_by_name() {
    use crate::failover::records::VolumeId;
    use crate::failover::takeover::tests::rewrite;
    let other = VolumeId::new("vol-0fedcba9876543210").expect("a volume ID");
    for row in ["another owner", "another active volume"] {
        let store = served();
        let leave = |point: &'static str| {
            let edit = |record| match row {
                "another owner" => ShardRecord {
                    owner: c_host(),
                    ..record
                },
                _ => ShardRecord {
                    active: other,
                    ..record
                },
            };
            if point == "enrolled" {
                rewrite(&store, edit);
            }
        };
        let (ended, beheld) = nominated(&store, store.clone(), None, leave);
        let named = match (row, &ended) {
            ("another owner", Err(Unnominated::Moved(owner))) => *owner == c_host(),
            ("another active volume", Err(Unnominated::Volume(active))) => *active == other,
            _ => false,
        };
        assert!(named, "{row}: {ended:?}");
        assert_eq!(beheld.witnesses, [], "{row}");
        assert_eq!(
            (slot(&store), shard_now(&store).standby),
            (None, None),
            "{row}"
        );
    }
}

/// PAIR-HELD in the wait for the pair. The standby does not enroll, and at the wait's first pause the
/// shard's record comes to name host C owner, a host outside the pair, and in a second row another active
/// volume. The wait's next look ends the nomination by name behind that one pause, with no slot, no
/// designation and no witness. The pause gives an error from its fourth call on: a wait that read the
/// volume's record alone goes on to its caller's deadline with no name of the cause, and here ends by the
/// pause's error.
#[test]
fn a_record_that_leaves_the_pair_in_the_wait_for_the_pair_ends_the_wait_by_name() {
    use crate::failover::records::VolumeId;
    use crate::failover::takeover::tests::rewrite;
    let other = VolumeId::new("vol-0fedcba9876543210").expect("a volume ID");
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    for row in ["another owner", "another active volume"] {
        let store = served();
        let mut reconciler = Reconciler::new(client(&store));
        let mut waits = 0;
        let ended = nominate(
            &gate,
            &mut reconciler,
            &standby(&bounds),
            Beside {
                now_us: &mut || Some(START_US),
                pause: &mut || {
                    waits += 1;
                    if waits == 1 {
                        rewrite(&store, |record| match row {
                            "another owner" => ShardRecord {
                                owner: c_host(),
                                ..record
                            },
                            _ => ShardRecord {
                                active: other,
                                ..record
                            },
                        });
                    }
                    match waits {
                        1..=3 => Ok(()),
                        _ => Err(std::io::Error::other("the wait for the pair went on")),
                    }
                },
                listed: &mut || panic!("no listing is stated ahead of the pair"),
                witness: &mut |_| panic!("no witness is written ahead of the pair"),
                serves: &mut || panic!("no service is looked for ahead of the pair"),
            },
        );
        let named = match (row, &ended) {
            ("another owner", Err(Unnominated::Moved(owner))) => *owner == c_host(),
            ("another active volume", Err(Unnominated::Volume(active))) => *active == other,
            _ => false,
        };
        assert!(named, "{row}: {ended:?}");
        assert_eq!(waits, 1, "{row}");
        assert_eq!(volume_now(&store).enrolled(d_host()), None, "{row}");
        assert_eq!(
            (slot(&store), shard_now(&store).standby),
            (None, None),
            "{row}"
        );
    }
}

/// Puts the pair on `other` under the `(g, owner, E)` the shard's record holds: the volume's record as it
/// stands goes under `other`'s key with `other`'s ID, and the shard's record comes to name `other` its
/// active volume. Returns the version `other`'s record is made at.
fn moved_to(store: &Shared, other: crate::failover::records::VolumeId) -> Version {
    use crate::failover::records::Record;
    use crate::failover::takeover::tests::rewrite;
    let copy = VolumeRecord {
        volume: other,
        ..volume_now(store)
    };
    let mut raw = store.clone();
    let made = Store::write(&mut raw, &Key::Volume(other), &Write::Create(copy.encode()));
    let Outcome::Committed(version) = made else {
        panic!("the other volume's record: {made:?}");
    };
    rewrite(store, |record| ShardRecord {
        active: other,
        ..record
    });
    version
}

/// PAIR-HELD at the fence's two depositions. Each deposition takes the active volume of its own read of
/// the shard's record, and between the nomination's last read of the target and the fence lie the wait
/// for the witness's expiry and two settle times. In the first row the shard's record comes to name
/// another active volume under the same `(g, owner, E)` as the witness is written, ahead of the first
/// deposition; in the second at the 450th wait behind the end of the owner's entry, ahead of the second.
/// The other volume's record is the pair's own as it stands at that point, so the reconciler's
/// deposition passes over it. The nomination ends by name at that deposition, with nothing written by
/// its step: the other volume's record reads at the version it was made at, the nomination's own volume
/// holds no end in the first row and an end with no mark in the second, and no service is looked for. A
/// nomination that wrote where its deposition pointed writes the end of the owner's entry onto the other
/// volume's record in the first row and the mark in the second, each over listings stated for the
/// nomination's volume.
#[test]
fn a_deposition_over_another_active_volume_ends_the_fence_with_nothing_written_on_that_volume() {
    use crate::failover::records::VolumeId;
    let other = VolumeId::new("vol-0fedcba9876543210").expect("a volume ID");
    let rows = [
        ("ahead of the end", None, false),
        ("ahead of the mark", Some(1 + 4 + 450), true),
    ];
    let mut wrong = Vec::new();
    for (row, wait, ends) in rows {
        let store = served();
        let (waits, made) = (Cell::new(0_usize), Cell::new(None));
        let leave = |point: &'static str| {
            waits.set(waits.get() + usize::from(point == "wait"));
            let due = match wait {
                None => point == "witness",
                Some(wait) => point == "wait" && waits.get() == wait,
            };
            if due {
                made.set(Some(moved_to(&store, other)));
            }
        };
        let (ended, beheld) = nominated(&store, store.clone(), None, leave);
        let stands = store.0.borrow().current(&Key::Volume(other)).cloned();
        let stands = stands.map(|item| item.version);
        let own = volume_now(&store);
        let own = (own.ended(owner_host()), own.deposed(owner_host()));
        let held = matches!(&ended, Err(Unnominated::Volume(active)) if *active == other)
            && made.get().is_some()
            && stands == made.get()
            && own == (ends, None)
            && beheld.witnesses == [witness(ATTEMPTS)]
            && beheld.looks == 0;
        if !held {
            let versions = (made.get(), stands);
            wrong.push((row, format!("{ended:?}"), versions, own, beheld.looks));
        }
    }
    assert!(
        wrong.is_empty(),
        "(row, end, the other volume's record (made at, stands at), the own volume's (end, mark), \
         looks): {wrong:#?}"
    );
}

/// PAIR-HELD for the entry the mark names. At the 450th wait behind the end of the owner's entry, the
/// volume's record comes to hold a newer entry of the owner's host, ended under the owner's instance
/// and holding its pair, as another writer's end of a second attach leaves one. The fence's second
/// deposition reads that entry as the owner's ended one. The nomination ended the entry of sequence 0
/// and is given a mark's witness for another: it ends by name, with a line that says the ended entry is
/// no longer the one it ended, so a reader does not take the end for a store that failed. Its requests
/// to the store stop at the write-back behind the end, the ninth of a whole nomination's ten writes:
/// they hold no mark's write, the volume's record holds no mark, and no service is looked for. A
/// nomination that marked whatever ended entry its second deposition showed writes the mark for an
/// entry it never ended, whose end no listing of its own stood under.
#[test]
fn the_mark_is_refused_over_another_ended_entry_of_the_owner_than_the_one_the_fence_ended() {
    use crate::failover::records::{ERA, EventKind};
    use crate::failover::takeover::tests::rewrite_volume;
    let store = served();
    let traced = Recorder::new(&store);
    let waits = Cell::new(0_usize);
    let again = |point: &'static str| {
        waits.set(waits.get() + usize::from(point == "wait"));
        if point == "wait" && waits.get() == 1 + 4 + 450 {
            rewrite_volume(&store, |record| {
                let newer = record.push(EventKind::Ended, owner_host(), ERA);
                let newer = newer.expect("a second entry of the owner");
                let entry = record.events.last_mut().expect("that entry");
                entry.instance = Some(instance_of(owner_host()));
                let mut pairs = record.pairs.iter_mut();
                let pair = pairs.find(|pair| pair.host == owner_host());
                pair.expect("the owner's pair").attach = newer;
            });
        }
    };
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), again);
    let held = volume_now(&store);
    let marked = held.deposed(owner_host());
    let line = ended.as_ref().err().map(ToString::to_string);
    let superseded = "the fence of the former owner: Conflict: the owner's ended entry is no longer the \
                      one this nomination ended, and no mark is written";
    assert_eq!(
        line.as_deref(),
        Some(superseded),
        "{ended:?}, with the mark {marked:?}"
    );
    let newest = held.latest(owner_host()).map(|(seq, _)| seq);
    assert_ne!(newest, Some(0), "the owner's newer entry stands");
    assert_eq!(writes(&traced), ordered()[..9], "no mark's write");
    assert_eq!(marked, None, "a mark for that entry");
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)]);
    assert_eq!(beheld.looks, 0);
}

/// ONE-TIME-NAMESPACE for a nomination, whose witness holds an expiry on its own boot clock that the
/// standby's wait compares with a reading of its own. In another time namespace than the initial one, a
/// nomination's session ends with the refusal's text ahead of the log's record: the state directory holds
/// no entry. In the initial one it records its log. A session that read no namespace records its log in
/// the first row, and a nomination behind it stamps a witness with an offset clock.
///
/// OWN-LOG over a log that stands. The first session's client reads the shard's record, and its log then
/// holds what it read, as a `FileLog` over the same file loads it. A second session over that state
/// directory keeps the log: the file loads what the first read, and the session's client opens at it. A
/// session that recorded its log empty at each start opens the second client at the empty watermark,
/// under which a record that reads older than the first read it passes.
#[test]
fn a_nomination_s_session_in_another_time_namespace_ends_ahead_of_its_log_s_record() {
    use crate::host::config::tests::Scratch;
    use crate::host::time_namespace::Source;
    use crate::storage::store::{FileLog, Watermark};
    use std::os::fd::AsFd;
    let state = Scratch::new("nominate-time");
    let entries = || std::fs::read_dir(state.path("")).unwrap().count();
    let offset = super::session(&state.path(""), served(), &Source::reading(1));
    let refused = "nominate: the time namespace: time_namespace::Refused::Other inode=1 \
                   initial=4026531834 rule=ONE-TIME-NAMESPACE";
    assert_eq!(offset.err().as_deref(), Some(refused));
    assert_eq!(entries(), 0);
    let initial = super::session(&state.path(""), served(), &Source::INITIAL);
    assert!(initial.is_ok(), "{:?}", initial.err());
    assert!(state.path(super::NOMINATE_LOG).exists());

    let loaded = || {
        let directory = std::fs::File::open(state.path("")).expect("the state directory");
        let log = FileLog::in_dir(directory.as_fd(), super::NOMINATE_LOG).expect("the log");
        log.load().expect("the log's watermark")
    };
    let mut first = initial.expect("the first session");
    let read = first.read::<ShardRecord>(Key::Shard(shard()));
    assert!(read.is_ok(), "{:?}", read.err());
    let stood = loaded();
    assert_ne!(
        stood,
        Watermark::default(),
        "the log holds the first's read"
    );
    drop(first);
    let second = super::session(&state.path(""), served(), &Source::INITIAL);
    let second = second.expect("a session over a log that stands");
    assert_eq!(loaded(), stood, "the log is kept");
    assert_eq!(second.watermark(), &stood);
}

/// One nomination of D through `client` that is cut at its first wait: the wait gives an error, so a
/// nomination that reaches it ends there, behind its attach record and ahead of the pair.
fn cut_at_the_pair<S: Store, L: WatermarkLog>(
    client: Client<S, L>,
) -> Result<Option<Revalidated>, Unnominated> {
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    let mut reconciler = Reconciler::new(client);
    let ended = nominate(
        &gate,
        &mut reconciler,
        &standby(&bounds),
        Beside {
            now_us: &mut || Some(START_US),
            pause: &mut || Err(std::io::Error::other("the case cuts the nomination here")),
            listed: &mut || panic!("no listing is stated ahead of the pair"),
            witness: &mut |_| panic!("no witness is written ahead of the pair"),
            serves: &mut || panic!("no service is looked for ahead of the pair"),
        },
    );
    ended.map(|(witness, _)| witness)
}

/// OWN-LOG across two nominations of one cycle. Two nominations run over one state directory and one
/// store, each through a session of its own and each cut at its first wait. The first writes its attach
/// record, whose step writes the shard's record back, so its log holds that record above its first
/// version. The store then answers the second nomination's first request, its read of the shard's
/// record, with the version ahead of that write-back, as a store does that lost a write. The second
/// nomination is refused by its client at that read, as a record that reads older than it was read
/// before, and its requests hold no write. A session that laid its log empty at each start takes the
/// older record for the current one: the second nomination goes on to its attach record's step and
/// writes the shard's record back.
#[test]
fn a_second_nomination_of_a_cycle_is_refused_a_record_that_reads_older_than_the_first_read_it() {
    use crate::host::config::tests::Scratch;
    use crate::host::time_namespace::Source;
    let state = Scratch::new("nominate-twice");
    let store = served();
    let first = super::session(&state.path(""), store.clone(), &Source::INITIAL);
    let ended = cut_at_the_pair(first.expect("the first nomination's session"));
    assert!(matches!(ended, Err(Unnominated::Look(_))), "{ended:?}");
    assert!(volume_now(&store).attach_key(d_host()).is_some());
    let traced = Recorder::new(&store);
    let second = super::session(&state.path(""), traced.clone(), &Source::INITIAL);
    let second = second.expect("the second nomination's session");
    store.schedule(Arm::StaleCurrentRead);
    let ended = cut_at_the_pair(second);
    let wrote = writes(&traced);
    assert!(
        matches!(&ended, Err(Unnominated::Records(StoreError::Regression(_)))),
        "{ended:?}, behind the writes {wrote:?}"
    );
    assert_eq!(wrote, [], "no write of the table behind the refusal");
}

/// OWN-LOG across a cycle's reset. A first cycle's nomination leaves its log with the shard's record
/// above its first version. The reset that starts the next cycle removes the volume's local records
/// under the owner lock, the nomination's log among them. The next cycle's table starts again, with the
/// shard's record at its first version, and a nomination over it lays a log of its own and goes on to
/// its attach record. A reset that left the nomination's log has that nomination turned down at its
/// first read, as a record that reads older than the log holds it, and so every nomination behind a
/// first cycle.
#[test]
fn a_reset_removes_a_nomination_s_log_and_the_next_cycle_s_nomination_goes_on() {
    use crate::bind::OwnerLock;
    use crate::host::config::tests::Scratch;
    use crate::host::time_namespace::Source;
    let state = Scratch::new("nominate-reset");
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&state.path("mappings")).unwrap();
    let first = super::session(&state.path(""), served(), &Source::INITIAL);
    let ended = cut_at_the_pair(first.expect("the first cycle's session"));
    assert!(matches!(ended, Err(Unnominated::Look(_))), "{ended:?}");
    assert!(state.path(super::NOMINATE_LOG).exists());
    let mut lock = OwnerLock::acquire(&state.path("")).expect("the owner lock");
    let removed = crate::soak::store::emptied(&mut lock, &[]);
    let next = served();
    let traced = Recorder::new(&next);
    let second = super::session(&state.path(""), traced.clone(), &Source::INITIAL);
    let ended = cut_at_the_pair(second.expect("the next cycle's session"));
    let wrote = writes(&traced);
    assert!(
        matches!(ended, Err(Unnominated::Look(_))),
        "{ended:?}, behind a reset that removed {removed:?} and the writes {wrote:?}"
    );
    assert_eq!(removed, Ok(1), "the nomination's log");
    assert_eq!(wrote, ordered()[..2], "the attach record");
    assert!(state.path(super::NOMINATE_LOG).exists());
}

/// The reset's removal of a nomination's log, by the names `log_entry` tells. A reset removes the log,
/// its staging entry, the entry a converting record displaces it to and a spelling of each in another
/// ASCII case, and it leaves the witness file, a name that only begins with the log's and the mappings.
/// A second reset over that directory, which holds no entry of the log, removes nothing and ends as a
/// reset did ahead of this rule. Where an entry under one of the log's names is no regular file, a
/// directory here, the reset ends by name with nothing removed, as for each other local record: the
/// log's staging entry beside it stands. A reset that told the log by its one exact name leaves the
/// staging entry and the other spellings, and one that removed what it found ahead of its read of
/// every entry removes the staging entry in the last row.
#[test]
fn a_reset_removes_each_entry_of_a_nomination_s_log_and_nothing_beside_one_that_is_no_file() {
    use crate::bind::OwnerLock;
    use crate::host::config::tests::Scratch;
    let state = Scratch::new("nominate-entries");
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&state.path("mappings")).unwrap();
    let stands = |name: &str| std::fs::exists(state.path(name)).unwrap();
    // One lock for the case's three resets, as a reset's caller holds it.
    let mut lock = OwnerLock::acquire(&state.path("")).expect("the owner lock");
    let mut reset = || crate::soak::store::emptied(&mut lock, &[]);
    let entries = [
        "nominate-watermark",
        "nominate-watermark.tmp",
        "nominate-watermark.displaced",
        "Nominate-Watermark",
        "NOMINATE-WATERMARK.TMP",
    ];
    let kept = ["witness", "nominate-watermarks", "mappings"];
    for name in entries.iter().chain(&kept[..2]) {
        std::fs::write(state.path(name), b"an entry").unwrap();
    }
    assert!(entries.iter().all(|name| super::log_entry(name.as_bytes())));
    assert!(!kept.iter().any(|name| super::log_entry(name.as_bytes())));
    assert_eq!(reset(), Ok(entries.len()));
    assert_eq!(entries.map(stands), [false; 5]);
    assert_eq!(kept.map(stands), [true; 3]);
    assert_eq!(reset(), Ok(0), "a reset with no log of a nomination");
    assert_eq!(kept.map(stands), [true; 3]);

    std::fs::create_dir(state.path("nominate-watermark")).unwrap();
    std::fs::write(state.path("nominate-watermark.tmp"), b"a staged log").unwrap();
    let refused = reset().expect_err("an entry that is no regular file");
    let named = "local records: the entry \"nominate-watermark\" of the state directory is no regular \
                 file, and a reset removes records alone; nothing is removed";
    assert_eq!(refused, named);
    assert!(stands("nominate-watermark.tmp"), "nothing is removed");
}

/// Records host C's attach over `store` through the reconciler, as a zone loop records a third host's.
fn third_attaches(store: &Shared) {
    use crate::failover::reconcile::Binding;
    let (gate, bounds) = (StandbyGate::qualified(), bounds_of(limits()));
    let rows = [owner_host(), c_host()].map(|host| Peer {
        host,
        instance: instance_of(host),
    });
    let third = Binding {
        instance: instance_of(c_host()),
        unbound: &rows,
        listing: None,
        stated: &[],
    };
    let era = crate::failover::records::ERA;
    Reconciler::new(client(store))
        .record_standby(&gate, shard(), volume_id(), c_host(), era, &bounds, &third)
        .expect("the attach record of a third host");
}

/// One nomination of `named` over `over` that ends ahead of its first wait: it waits for nothing, states
/// no listing, writes no witness and looks for no service.
fn short<S: Store>(named: &Standby<'_>, over: S) -> Result<Option<Revalidated>, Unnominated> {
    let gate = StandbyGate::qualified();
    let mut reconciler = Reconciler::new(Client::open(over, MemLog::default()).unwrap());
    let ended = nominate(
        &gate,
        &mut reconciler,
        named,
        Beside {
            now_us: &mut || Some(START_US),
            pause: &mut || panic!("a nomination that ends short waits for nothing"),
            listed: &mut || panic!("a nomination that ends short states no listing"),
            witness: &mut |_| panic!("a nomination that ends short writes no witness"),
            serves: &mut || panic!("a nomination that ends short looks for no service"),
        },
    );
    ended.map(|(witness, _)| witness)
}

/// ENROLLS-AS-SIGNED. A standby whose assignment signs incarnation 1, as an owner's does and as every
/// host's did before `init` numbered them, would hold the volume's second attach entry, whose key holds
/// incarnation 2: the nomination ends by name ahead of its first write. Where host C's attach is recorded
/// behind the nomination's first read of the volume's record, D's entry is the volume's third and its key
/// holds incarnation 3 where D's assignment signs 2: the nomination writes its attach record, ends by name
/// at the first read of the wait for the pair and waits for nothing; the row holds the incarnation of
/// D's entry, 3, and that the volume's record shows no enrollment of D. A nomination that read no
/// incarnation goes on to a wait in each row, which the fixture fails.
/// The entry's incarnation stands above the assignment's in both rows. In a third the assignment signs 3,
/// below which the second attach entry's incarnation, 2, stands: the nomination ends by name ahead of its
/// first write there too, and one that refused an entry above its assignment's incarnation alone goes on
/// to its attach record.
#[test]
fn an_attach_entry_under_another_incarnation_than_the_assignment_s_ends_the_nomination_by_name() {
    let bounds = bounds_of(limits());
    for signed in [1, 3] {
        let store = served();
        let traced = Recorder::new(&store);
        let other = Standby {
            incarnation: Incarnation::new(signed).unwrap(),
            ..standby(&bounds)
        };
        let ended = short(&other, traced.clone());
        assert!(
            matches!(ended, Err(Unnominated::Incarnation)),
            "an assignment that signs {signed}: {ended:?}"
        );
        assert_eq!(writes(&traced), [], "an assignment that signs {signed}");
    }

    let store = served();
    let third = store.clone();
    let attach = move || third_attaches(&third);
    let over = hooked(&store, Key::Volume(volume_id()), Point::AfterRead, attach);
    let ended = short(&standby(&bounds), over);
    assert!(matches!(ended, Err(Unnominated::Incarnation)), "{ended:?}");
    let entry = volume_now(&store).attach_key(d_host());
    assert_eq!(entry.map(|key| key.incarnation().get()), Some(3));
    assert_eq!(volume_now(&store).enrolled(d_host()), None);
}

/// A store over `inner` that runs `then` ahead of the write of the shard's record that `ahead` further
/// writes of that record precede, and that takes at most [`BackedWrites::MOST`] requests on that record:
/// a nomination that retries one step without end fails its case. `wrote` holds each write through this
/// store in order, by its key and whether the store committed it.
struct BackedWrites {
    inner: Shared,
    ahead: usize,
    seen: usize,
    asked: usize,
    then: Option<Box<dyn FnOnce()>>,
    wrote: Rc<RefCell<Vec<(Key, bool)>>>,
}

impl BackedWrites {
    const MOST: usize = 200;

    fn asked(&mut self, key: &Key) -> bool {
        let record = *key == Key::Shard(shard());
        self.asked += usize::from(record);
        assert!(
            self.asked <= Self::MOST,
            "the nomination asks for the shard's record without end"
        );
        record
    }
}

impl Store for BackedWrites {
    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.asked(key);
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if self.asked(key) {
            if self.seen == self.ahead
                && let Some(then) = self.then.take()
            {
                then();
            }
            self.seen += 1;
        }
        let outcome = self.inner.write(key, write);
        let committed = matches!(outcome, Outcome::Committed(_));
        self.wrote.borrow_mut().push((*key, committed));
        outcome
    }
}

/// One row of a write-back that lost its condition: its name, how many writes of the shard's record
/// precede the one that loses, the nomination's writes in order, each with whether the store took it,
/// and its witnesses.
type LostWriteBack<'r> = (&'r str, usize, &'r [(Key, bool)], &'r [Revalidated]);

/// STALE-RETRIES at the two write-backs. The attach record and the end of the owner's entry each write
/// the shard's record back at the version they read. In the first two rows another client writes that
/// record back unchanged ahead of that write, as the standby's enrollment does beside a nomination: ahead
/// of the attach record's write-back, the nomination's first write of the shard's record, and ahead of
/// the end's, its third. The write-back loses its condition and the step returns `Conflict`; the
/// nomination writes the attach record again, or starts again at the read of the target, and ends with
/// the owner's mark. A nomination that took that `Conflict` for a refusal ends short in both rows, in the
/// second behind the owner's end with no mark.
///
/// Each of the two rows holds that the other client's write ran, and the nomination's own writes in
/// their order, each with whether the store took it. In the first row the write-back that the store
/// refused is followed by a second one, which the store takes, ahead of the census slot: a nomination
/// that took the refused write-back for an attach record written goes on to its wait, where the
/// fixture's standby enrolls and writes the shard's record back itself, and reaches its mark with no
/// second write-back of its own. In the second row the refused write-back stands behind the end of the
/// owner's entry, and the nomination starts again at the read of the target: it writes a second witness,
/// eleven seconds behind the first, since the end's write took seven and the witness's expiry four, and
/// then writes the shard's record back and the mark. A nomination that wrote the fence again with no new
/// read of the target reaches its mark behind one witness.
///
/// The third row runs over the same records, in which page 0 is fenced in the record's generation. Ahead
/// of the attach record's write-back, the nomination's first write of the shard's record, the fixture
/// raises page 0's fence to the next generation's, as a later tenure's fencing leaves it. The store takes
/// the attach entry and the write-back, and the check of the owner's service behind the write-back fails
/// with `Conflict`: the nomination ends with that refusal, with its entry and its write-back standing and
/// three requests on the shard's record, its first read, the attach record's read and the write-back.
/// One that retried every `Conflict`, or every one behind which the shard record's version had moved,
/// as its own write-back moved it here, makes a second attempt, which asks for the shard's record again
/// and is refused at its first check.
#[test]
fn a_write_back_that_lost_its_condition_is_retried_and_a_conflict_of_another_cause_ends_it() {
    let (volume, record) = (Key::Volume(volume_id()), Key::Shard(shard()));
    let census = Key::Standbys(ZONE);
    let again = Revalidated {
        until_us: 16_001_000,
        ..witness(ATTEMPTS)
    };
    let rows: [LostWriteBack<'_>; 2] = [
        (
            "the attach record's",
            0,
            &[
                (volume, true),
                (record, false),
                (record, true),
                (census, true),
                (record, true),
                (volume, true),
                (record, true),
                (volume, true),
            ],
            &[witness(ATTEMPTS)],
        ),
        (
            "the end's",
            2,
            &[
                (volume, true),
                (record, true),
                (census, true),
                (record, true),
                (volume, true),
                (record, false),
                (record, true),
                (volume, true),
            ],
            &[witness(ATTEMPTS), again],
        ),
    ];
    for (row, ahead, writes, witnesses) in rows {
        let store = served();
        let beside = store.clone();
        let ran = Rc::new(Cell::new(false));
        let seen = Rc::clone(&ran);
        let back = move || {
            let mut other = client(&beside);
            let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            (other.replace(&read, *read.value())).expect("another client's write-back");
            seen.set(true);
        };
        let wrote = Rc::default();
        let over = BackedWrites {
            inner: store.clone(),
            ahead,
            seen: 0,
            asked: 0,
            then: Some(Box::new(back)),
            wrote: Rc::clone(&wrote),
        };
        let (ended, beheld) = nominated(&store, over, None, |_| {});
        assert!(ended.is_ok(), "{row} write-back: {ended:?}");
        let marked = volume_now(&store).deposed(owner_host());
        assert!(marked.is_some(), "{row} write-back: no mark");
        assert!(ran.get(), "{row} write-back: the other client wrote");
        assert_eq!(*wrote.borrow(), writes, "{row} write-back");
        assert_eq!(beheld.witnesses, witnesses, "{row} write-back");
    }
    let store = served();
    let beside = store.clone();
    let raised = Rc::new(Cell::new(false));
    let seen = Rc::clone(&raised);
    let raise = move || {
        let next = shard_record(ATTEMPTS).generation.get() + 1;
        fence_page_zero_of(&beside, shard(), next);
        seen.set(true);
    };
    let wrote = Rc::default();
    let over = BackedWrites {
        inner: store.clone(),
        ahead: 0,
        seen: 0,
        asked: 0,
        then: Some(Box::new(raise)),
        wrote: Rc::clone(&wrote),
    };
    let asked = |store: &Shared| store.0.borrow().requests(&record);
    let before = asked(&store);
    let ended = short(&standby(&bounds_of(limits())), over);
    assert!(
        matches!(&ended, Err(Unnominated::Attach(ReconcileError::Conflict))),
        "{ended:?}"
    );
    assert!(raised.get(), "the fence of page 0 was raised");
    assert_eq!(*wrote.borrow(), [(volume, true), (record, true)]);
    assert!(volume_now(&store).attach_key(d_host()).is_some());
    assert_eq!(asked(&store) - before, 3, "one attempt");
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

/// The nomination's writes are the same beside an owner whose status is `Serving`, and that owner reads
/// its deposition and withdraws with no request. Its poll continues ahead of the nomination, behind the
/// attach record, behind the standby's enrollment and at the witness. Behind the witness the nomination
/// waits four times more, whether or not the standby took it, the last of which reaches the witness's
/// expiry, and the owner's poll still continues at each and at the listing of the end: no end is written
/// while a witness still lives. Behind the end of its attach entry, at each of the 600 waits of the two
/// settle times and at the three listings of the mark, the owner's poll
/// withdraws: it stops its I/O and asks for no retirement. The nomination is told nothing of that owner:
/// its inputs hold the standby, the lookup, the stated listing and the store. A nomination that ended the
/// entry ahead of the witness, or while the witness lived, makes the poll withdraw at an earlier
/// point; one whose writes made the owner ask for its retirement fails at that point; and one that wrote
/// in another order fails the order.
#[test]
fn an_owner_at_serving_polls_on_until_its_entry_s_end_and_then_withdraws_with_no_request() {
    let store = served();
    assert_eq!(
        owner_polls(&store),
        Verdict::Continue,
        "ahead of the nomination"
    );
    let traced = Recorder::new(&store);
    let polled = RefCell::new(Vec::new());
    let (ended, beheld) = nominated(&store, traced.clone(), Some(&traced), |point| {
        polled.borrow_mut().push((point, owner_polls(&store)));
    });
    assert_eq!(beheld.witnesses, [witness(ATTEMPTS)], "{ended:?}");
    // The first wait stands behind the attach record and ahead of the enrollment, which the fixture's
    // standby writes inside it; the four waits behind the witness reach its expiry; the listing of the
    // end stands ahead of the end's write; every later point stands behind it, the wait between the two
    // looks for the service among them.
    let waits = |count: usize| (0..count).map(|_| ("wait", Verdict::Withdraw));
    let listings = |count: usize| (0..count).map(|_| ("listing", Verdict::Withdraw));
    let mut read = vec![
        ("wait", Verdict::Continue),
        ("enrolled", Verdict::Continue),
        ("witness", Verdict::Continue),
    ];
    read.extend((0..4).map(|_| ("wait", Verdict::Continue)));
    read.push(("listing", Verdict::Continue));
    read.extend(waits(300).chain(listings(1)));
    read.extend(waits(300).chain(listings(2)).chain(waits(1)));
    assert_eq!(polled.into_inner(), read);
    assert_eq!(writes(&traced), ordered());
    assert_eq!(
        owner_polls(&store),
        Verdict::Withdraw,
        "behind the nomination"
    );
}
