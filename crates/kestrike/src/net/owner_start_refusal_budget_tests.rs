//! Owner starts refused at or after the boot nonce draw, and one refused ahead of it for its lookup work.
//!
//! An owner start that is refused returns its bundle and its transport and leaves the engine budget as it was, and
//! the transport it returns has taken no reclaim and no receive call. The refusals here are the ones at or after
//! the boot nonce draw: a nonce of all zeros and a failed draw (`Entropy`), a key of the wrong length (`Keys`), a
//! PUT grant that names an unconfigured principal (`Permits`), and a budget one byte short of the owner's whole
//! charge (`Budget`); and one ahead of the draw, a lookup work one step below the least that start admits over
//! the storage's fill table (`LookupWork`).
//!
//! The first scenario runs the five refusals in turn over one stack. Each start gets a budget that already carries
//! a charge, the configuration that passes every check before the draw, a nonce closure that counts its calls, and
//! the bundle and transport the refusal before it returned. After the last refusal the returned bundle and
//! transport start an owner under a budget with room for exactly one owner: the owner carries the supplied
//! nonce, and the budget ends full with its limit unchanged. The second scenario runs a first start twice, each
//! over a fresh stack with the same inputs and no refusal before it, and compares the bytes the two charge. The
//! third runs a first start with joins on and one with joins off, each at a batch of two over a fresh stack whose
//! index admits batches of eight keys, and compares their window charges and their whole charges. The fourth
//! refuses a start one step below the least lookup work, with a nonce closure that counts its calls, and then
//! starts an owner at that work from the returned bundle and transport, under a budget with room for exactly one
//! owner as a first start at that work charges it. In the first and the fourth scenario a reader registers ahead
//! of the bundle and leaves ahead of the first start, so the bundle's registration holds the record above a free
//! one, and the two records show behind each refusal whether the start returned the registration it was given.
//! The third and the fourth take their packet pool over an arena of their own scope, which ends with them.
//!
//! Each scenario decides its verdict into a value, returns its fixtures and then asserts, so a failure ends in a
//! result line.

use std::cell::Cell;

use crate::storage::owner_fixture::{
    Device, SimDisk, TestPlatform, arena, storage, storage_windowed,
};
use crate::storage::{
    BufferArena, EngineBudget, PoolKind, RegistrationIndex, RegistrationReport, Storage,
};

use super::auth::{EntropyError, KeyEntry, KeyError};
use super::link::{Faults, network};
use super::owner::{Bundle, Keys, Owner, OwnerConfig, OwnerError};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, entries, pool};
use super::packet::PacketPool;
use super::parked::{FollowConfig, Parked};

const NONCE: [u8; 16] = *b"supplied nonce 1";
const KEY: [u8; 16] = *b"supplied key 001";
const UNAVAILABLE: EntropyError = EntropyError::Unavailable { code: 5 };

/// Bytes each budget carries before the start.
const PRIOR: usize = 4096;

/// A principal no peer is configured with.
const STRANGER: u32 = 0x0BAD;

/// A key one byte short of a key's length.
const SHORT_KEY: [u8; 31] = [0x6D; 31];

/// The least lookup work start admits with joins on over [`storage`], whose largest fill table holds two records
/// under an index of depth one: the least proved miss and the least join over that table, `2 + 14 + 15 * 2`.
const LEAST_WORK: usize = 46;

/// What a scenario found: `Err` names a premise that did not form, and `Ok` lists each way a start departed from
/// the property, empty when it held.
type Verdict = Result<Vec<String>, String>;

/// A budget of `limit` bytes that already carries [`PRIOR`].
fn charged(limit: usize) -> Result<EngineBudget, String> {
    let mut budget = EngineBudget::new(limit);
    budget.charge(PRIOR).map_err(|refused| {
        format!("premise: a budget of {limit} takes the prior charge: {refused:?}")
    })?;
    Ok(budget)
}

/// Two simulated peer links behind one transport.
fn ends<'a>() -> Mux<'a> {
    let (_, a, _) = network(4, 8400, 1, [Faults::default(); 2]);
    let (_, b, _) = network(4, 8400, 2, [Faults::default(); 2]);
    Mux::new(vec![a, b])
}

/// The parts an owner consumes, over `storage` and `buffers`.
fn bundle<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> Result<Bundle<'s, 'a, TestPlatform, SimDisk>, String> {
    let Device { volume, .. } = Device::new(storage, buffers);
    let cache = storage
        .issue_cache()
        .map_err(|refused| format!("premise: the storage issues its cache: {refused:?}"))?;
    let registration = cache
        .register()
        .map_err(|refused| format!("premise: the cache registers: {refused:?}"))?;
    Ok(Bundle {
        cache,
        registration,
        volume,
    })
}

/// [`bundle`] with its registration on the record above a free one: a reader registers ahead of the bundle and
/// leaves, so a registration taken anew would claim the lower record. With the bundle come the two records, the
/// free one first.
fn bundle_above_a_free_record<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> Result<
    (
        Bundle<'s, 'a, TestPlatform, SimDisk>,
        [RegistrationIndex; 2],
    ),
    String,
> {
    let lower = storage.register().map_err(|refused| {
        format!("premise: a reader registers ahead of the bundle: {refused:?}")
    })?;
    let parts = bundle(storage, buffers)?;
    let records = [lower.index(), parts.registration.index()];
    drop(lower);
    let found = reports(storage, records);
    if records[0] >= records[1]
        || found.map(|report| report.map(|report| report.claimed)) != [Some(false), Some(true)]
    {
        return Err(format!(
            "premise: the reader left the first of the records {records:?} free and the bundle's registration holds the second above it: {found:?}"
        ));
    }
    Ok((parts, records))
}

/// What `storage` reports of each of `records`: its claim, its pin and its intervals.
fn reports(
    storage: &Storage<TestPlatform>,
    records: [RegistrationIndex; 2],
) -> [Option<RegistrationReport>; 2] {
    records.map(|record| storage.registration_report(record))
}

/// One refused start: what makes it fail, and whether the refusal is the expected one.
struct Refusal<'k> {
    name: &'static str,
    entries: &'k [KeyEntry<'k>],
    put: &'k [u32],
    draw: Result<[u8; 16], EntropyError>,
    /// `Owner::start_with_nonce` calls the nonce closure once if the first draw returns an error or an all-zero nonce, and twice otherwise.
    draws: u32,
    /// Bytes the budget's limit lacks for the prior charge and one owner.
    short: usize,
    expected: fn(&OwnerError) -> bool,
}

fn drawn(
    first: Result<[u8; 16], EntropyError>,
    calls: &Cell<u32>,
) -> impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError> + '_ {
    move |bytes| {
        calls.set(calls.get() + 1);
        *bytes = if calls.get() == 1 { first? } else { KEY };
        Ok(())
    }
}

/// The bytes an owner's start under `config` charges over `storage`, a fresh one, with nothing refused before it,
/// and the bytes of that charge the owner states for its receive window.
fn first_charge(
    config: OwnerConfig,
    storage: Storage<TestPlatform>,
) -> Result<(usize, usize), String> {
    first_charge_under(config, storage, &pool())
}

/// [`first_charge`] with the packet pool over an arena of this call's scope, which ends with the call.
fn scoped_charge(
    config: OwnerConfig,
    storage: Storage<TestPlatform>,
) -> Result<(usize, usize), String> {
    let packets = packets();
    let receive = receive_over(&packets)?;
    first_charge_under(config, storage, &receive)
}

/// An arena of the packet buffers [`pool`] views, for a scenario that keeps it in its own scope.
fn packets() -> BufferArena<TestPlatform> {
    super::packet::test_arena(32, 16384)
}

/// The receive pool over `packets`, with the control reserve of [`pool`].
fn receive_over(packets: &BufferArena<TestPlatform>) -> Result<PacketPool<'_>, String> {
    PacketPool::new(packets, PoolKind::PacketReceive, 8)
        .map_err(|refused| format!("premise: the arena gives its receive pool: {refused:?}"))
}

/// [`first_charge`] of an owner that receives through `receive`.
fn first_charge_under(
    config: OwnerConfig,
    storage: Storage<TestPlatform>,
    receive: &PacketPool<'_>,
) -> Result<(usize, usize), String> {
    let entries = entries();
    let buffers = arena(8);
    let mut budget = charged(1 << 26)?;
    let calls = Cell::new(0u32);
    let started = Owner::start_with_nonce(
        config,
        bundle(&storage, &buffers)?,
        Keys {
            principals: &PRINCIPALS,
            entries: &entries,
            epoch: 1,
            put: &[],
        },
        ends(),
        receive,
        &mut budget,
        drawn(Ok(NONCE), &calls),
    );
    let (started, window) = match started {
        Ok(owner) => ((owner.boot_nonce(), calls.get()), owner.window_charge()),
        Err(refused) => {
            return Err(format!(
                "premise: a first start over a fresh stack is refused: {:?}",
                refused.error
            ));
        }
    };
    if started != (NONCE, 2) {
        return Err(format!(
            "premise: a first start draws twice and carries the first draw as its nonce: {started:?}"
        ));
    }
    budget
        .used()
        .checked_sub(PRIOR)
        .filter(|&charge| charge > 0)
        .map(|charge| (charge, window))
        .ok_or_else(|| format!("premise: a first start charges the budget: {budget:?}"))
}

/// The five refusals in turn over one stack, then a start with the bundle and transport the last one returned.
/// The bundle's registration holds the record above a free one.
fn refusals_then_a_start(charge: usize) -> Verdict {
    let receive = pool();
    let entries = entries();
    let malformed = [
        entries[0],
        KeyEntry {
            principal: PRINCIPALS[1],
            key: &SHORT_KEY,
        },
    ];
    let refusals = [
        Refusal {
            name: "a nonce of all zeros",
            entries: &entries,
            put: &[],
            draw: Ok([0; 16]),
            draws: 1,
            short: 0,
            expected: |error| *error == OwnerError::Entropy(EntropyError::Zero),
        },
        Refusal {
            name: "a failed draw",
            entries: &entries,
            put: &[],
            draw: Err(UNAVAILABLE),
            draws: 1,
            short: 0,
            expected: |error| *error == OwnerError::Entropy(UNAVAILABLE),
        },
        Refusal {
            name: "a key of the wrong length",
            entries: &malformed,
            put: &[],
            draw: Ok(NONCE),
            draws: 2,
            short: 0,
            expected: |error| {
                *error
                    == OwnerError::Keys(KeyError::Malformed {
                        principal: PRINCIPALS[1],
                        len: SHORT_KEY.len(),
                    })
            },
        },
        Refusal {
            name: "a PUT grant to an unconfigured principal",
            entries: &entries,
            put: &[STRANGER],
            draw: Ok(NONCE),
            draws: 2,
            short: 0,
            expected: |error| {
                *error
                    == OwnerError::Permits(KeyError::Unknown {
                        principal: STRANGER,
                    })
            },
        },
        Refusal {
            name: "a budget one byte short of the owner's charge",
            entries: &entries,
            put: &[],
            draw: Ok(NONCE),
            draws: 2,
            short: 1,
            expected: |error| matches!(error, OwnerError::Budget(_)),
        },
    ];
    let storage = storage(8);
    let buffers = arena(8);
    let (parts, records) = bundle_above_a_free_record(&storage, &buffers)?;
    let mut parts = (parts, ends());
    let mut departures = Vec::new();
    for refusal in refusals {
        let name = refusal.name;
        let given = reports(&storage, records);
        let mut budget = charged(PRIOR + charge - refusal.short)?;
        let before = budget;
        let calls = Cell::new(0u32);
        let started = Owner::start_with_nonce(
            OWNER,
            parts.0,
            Keys {
                principals: &PRINCIPALS,
                entries: refusal.entries,
                epoch: 1,
                put: refusal.put,
            },
            parts.1,
            &receive,
            &mut budget,
            drawn(refusal.draw, &calls),
        );
        let refused = match started {
            Ok(_) => return Err(format!("premise: the start under {name} is accepted")),
            Err(refused) => *refused,
        };
        if !(refusal.expected)(&refused.error) {
            return Err(format!(
                "premise: the start under {name} is refused with {:?}",
                refused.error
            ));
        }
        if calls.get() != refusal.draws {
            return Err(format!(
                "premise: the start under {name} calls its nonce closure {} times, not {}",
                calls.get(),
                refusal.draws
            ));
        }
        if budget != before {
            departures.push(format!(
                "the start refused for {name} with {:?} leaves the budget at {} used of {}, not at {} of {}",
                refused.error,
                budget.used(),
                budget.limit(),
                before.used(),
                before.limit()
            ));
        }
        if (refused.transport.reclaims, refused.transport.receives) != (0, 0) {
            departures.push(format!(
                "the transport returned by the start refused for {name} has taken {} reclaims and {} receives",
                refused.transport.reclaims, refused.transport.receives
            ));
        }
        if reports(&storage, records) != given {
            departures.push(format!(
                "the start refused for {name} with {:?} returns a registration of the record {:?} and leaves the records {records:?} at {:?}, not at {given:?} as it found them",
                refused.error,
                refused.bundle.registration.index(),
                reports(&storage, records)
            ));
        }
        parts = (refused.bundle, refused.transport);
    }
    let mut budget = charged(PRIOR + charge)?;
    let started = Owner::start_with_nonce(
        OWNER,
        parts.0,
        Keys {
            principals: &PRINCIPALS,
            entries: &entries,
            epoch: 1,
            put: &[],
        },
        parts.1,
        &receive,
        &mut budget,
        crate::entropy::fixed_draws(NONCE),
    );
    match started {
        Ok(owner) => {
            if owner.boot_nonce() != NONCE {
                departures.push(format!(
                    "the owner started from the returned bundle and transport carries the nonce {:?}",
                    owner.boot_nonce()
                ));
            }
            let whole = PRIOR + charge;
            if (budget.used(), budget.limit()) != (whole, whole) {
                departures.push(format!(
                    "the owner started from the returned bundle and transport leaves the budget at {} used of {}, not at {whole} of {whole}: the prior {PRIOR} and the {charge} a first start charges",
                    budget.used(),
                    budget.limit()
                ));
            }
        }
        Err(refused) => departures.push(format!(
            "the returned bundle and transport start no owner under a budget with room for one: {:?}",
            refused.error
        )),
    }
    Ok(departures)
}

/// A start one step below [`LEAST_WORK`] over a fresh stack, then a start at that work with the bundle and
/// transport the refusal returned. The bundle's registration holds the record above a free one.
fn a_lookup_work_refusal_then_a_start() -> Verdict {
    let packets = packets();
    let receive = receive_over(&packets)?;
    let entries = entries();
    let keys = Keys {
        principals: &PRINCIPALS,
        entries: &entries,
        epoch: 1,
        put: &[],
    };
    let least = OwnerConfig {
        lookup_work: LEAST_WORK,
        ..OWNER
    };
    let short = OwnerConfig {
        lookup_work: LEAST_WORK - 1,
        ..OWNER
    };
    let (charge, _) = scoped_charge(least, storage(8))?;
    let storage = storage(8);
    let buffers = arena(8);
    if storage.join_minimum() != Some(LEAST_WORK) {
        return Err(format!(
            "premise: the least lookup work over the storage is {LEAST_WORK}: {:?}",
            storage.join_minimum()
        ));
    }
    let (parts, records) = bundle_above_a_free_record(&storage, &buffers)?;
    let given = reports(&storage, records);
    let mut budget = charged(PRIOR + charge)?;
    let before = budget;
    let calls = Cell::new(0u32);
    let started = Owner::start_with_nonce(
        short,
        parts,
        keys,
        ends(),
        &receive,
        &mut budget,
        drawn(Ok(NONCE), &calls),
    );
    let refused = match started {
        Ok(_) => {
            return Err(format!(
                "premise: the start at a lookup work of {} is accepted",
                short.lookup_work
            ));
        }
        Err(refused) => *refused,
    };
    let mut departures = Vec::new();
    let expected = OwnerError::LookupWork {
        minimum: LEAST_WORK,
    };
    if refused.error != expected || calls.get() != 0 {
        departures.push(format!(
            "the start at a lookup work of {} is refused with {:?} behind {} calls of its nonce closure, not with {expected:?} ahead of the draw",
            short.lookup_work,
            refused.error,
            calls.get()
        ));
    }
    if budget != before {
        departures.push(format!(
            "the start refused with {:?} leaves the budget at {} used of {}, not at {} of {}",
            refused.error,
            budget.used(),
            budget.limit(),
            before.used(),
            before.limit()
        ));
    }
    if (refused.transport.reclaims, refused.transport.receives) != (0, 0) {
        departures.push(format!(
            "the transport returned by the start refused with {:?} has taken {} reclaims and {} receives",
            refused.error, refused.transport.reclaims, refused.transport.receives
        ));
    }
    if reports(&storage, records) != given {
        departures.push(format!(
            "the start refused with {:?} returns a registration of the record {:?} and leaves the records {records:?} at {:?}, not at {given:?} as it found them",
            refused.error,
            refused.bundle.registration.index(),
            reports(&storage, records)
        ));
    }
    let mut budget = charged(PRIOR + charge)?;
    let started = Owner::start_with_nonce(
        least,
        refused.bundle,
        keys,
        refused.transport,
        &receive,
        &mut budget,
        crate::entropy::fixed_draws(NONCE),
    );
    match started {
        Ok(_) => {
            let whole = PRIOR + charge;
            if (budget.used(), budget.limit()) != (whole, whole) {
                departures.push(format!(
                    "the owner started at a lookup work of {LEAST_WORK} from the returned bundle and transport leaves the budget at {} used of {}, not at {whole} of {whole}: the prior {PRIOR} and the {charge} a first start at that work charges",
                    budget.used(),
                    budget.limit()
                ));
            }
        }
        Err(refused) => departures.push(format!(
            "the returned bundle and transport start no owner at a lookup work of {LEAST_WORK} under a budget with room for one: {:?}",
            refused.error
        )),
    }
    Ok(departures)
}

/// A start refused at the nonce draw, at the key set, at the PUT grant or at the budget returns a bundle and a
/// transport that start an owner afterwards, makes no reclaim or receive call on that transport, and leaves a
/// budget that already carried a charge exactly as it was. The registration it returns is the one it was given:
/// behind each refusal the bundle's record and the free record below it report what they reported ahead of it,
/// claim, pin and intervals, where a refusal that dropped its registration and took another would claim the
/// lower record.
#[test]
fn a_start_refused_at_or_after_the_nonce_draw_returns_its_parts_and_leaves_the_budget() {
    let verdict =
        first_charge(OWNER, storage(8)).and_then(|(charge, _)| refusals_then_a_start(charge));
    let departures = verdict.unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        departures.is_empty(),
        "a refused owner start changed the budget or kept its parts: {departures:#?}"
    );
}

/// With nothing refused before it, a start over a fresh stack draws its nonce once and charges the same bytes each
/// time.
#[test]
fn a_start_with_nothing_refused_charges_the_same_bytes_each_time() {
    let fresh = || first_charge(OWNER, storage(8));
    let verdict = fresh().and_then(|first| Ok((first, fresh()?)));
    let (first, second) = verdict.unwrap_or_else(|premise: String| panic!("{premise}"));
    assert_eq!(
        first, second,
        "two first starts over fresh stacks charge different bytes"
    );
}

/// At a batch of two under an index that admits batches of eight keys, an owner with joins on and one with joins
/// off charge the same receive window, and their whole charges differ by the parked table alone. The window
/// holds as many key and tag pairs as the smaller of the batch and the index's limit, so a width taken from the
/// limit where joins are on would charge eight pairs in place of two. The width itself is held with joins off, by
/// `start_charges_the_receive_window_from_its_capacity` of the owner's cases, which measures this batch and limit
/// against an owner with no window: two pairs there and the equality here leave two pairs with joins on.
#[test]
fn joins_add_the_parked_table_alone_to_the_charge_of_a_batch_below_the_index_limit() {
    let narrow = OwnerConfig { batch: 2, ..OWNER };
    let charge = |follow| scoped_charge(OwnerConfig { follow, ..narrow }, storage_windowed(8, 4));
    let verdict = charge(OWNER.follow).and_then(|on| Ok((on, charge(FollowConfig::OFF)?)));
    let ((on, on_window), (off, off_window)) =
        verdict.unwrap_or_else(|premise: String| panic!("{premise}"));
    let peers = u16::try_from(PRINCIPALS.len()).unwrap();
    let table = Parked::<TestPlatform>::bytes(OWNER.follow, OWNER.request_slots, peers);
    assert!(table > 0, "premise: joins on charge a parked table");
    assert_eq!(
        on_window, off_window,
        "the receive window of a batch of two under a limit of eight costs the same with joins on and off"
    );
    assert_eq!(
        on,
        off + table,
        "joins on add the parked table alone to the charge"
    );
}

/// A start refused for a lookup work one step below the least, a check that stands ahead of the nonce draw,
/// draws no nonce, makes no reclaim or receive call on the transport it returns, and leaves a budget that
/// already carried a charge exactly as it was. The registration it returns is the one it was given: the record
/// below it, free at the refusal, and its own report on return what they reported ahead of the start, claim, pin
/// and intervals, where a refusal that dropped its registration and took another would claim the lower record
/// and one that entered an interval would leave its pin or its count. The bundle and the transport it returns
/// then start an owner at the least work, whose charge is that of a first start at that work: a refusal that
/// charged the budget, used the transport or spoiled the bundle would depart from one of these.
#[test]
fn a_start_refused_for_its_lookup_work_draws_no_nonce_returns_its_parts_and_leaves_the_budget() {
    let verdict = a_lookup_work_refusal_then_a_start();
    let departures = verdict.unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        departures.is_empty(),
        "a start refused for its lookup work drew a nonce, changed the budget or kept its parts: {departures:#?}"
    );
}
