//! The hosted client on the host pair: a client started through the library's public `start` passes a put, a get of the exact bytes, a miss and 100 gets from 4 threads against the lane's test owner, and a stop with requests in flight and a start that fails at its stations each leave every 2 MiB hugepage free.
//!
//! - PUBLIC COMPOSITION: each case calls [`hosted::start`], takes a [`Handle`] and stops by [`hosted::Runtime::stop`], the calls a service links; it builds no dataplane of its own and constructs no gate.
//! - FIVE KEYS: the sequence reads the owner's own four records, whose bytes this file derives itself, and publishes one object, the put fixture's under the put key, so the owner's index of eight keys holds it beside the reader role's gets. The seed's fill set is the request words' and is exercised by them, not here.
//! - THE SLOT CAP IS THE OWNER'S SHARE: the client's request-slot cap is the owner's configured share for one peer, `OWNER.peer_requests`, so four threads queue in the runtime's entries and the wire depth stays at that share. A get that ends in pressure fails its case.
//! - COUNTS: a count case reads the free and the total 2 MiB pages of the host ahead of its start and behind the release, and the free pages while the start holds them. It asserts that every page was free ahead of the start, that the count read lower while held, and that both counts stand as before behind the release, in the process; where the environment keeps pages to the process's exit, the case fails there and its message holds the counts.
//!
//! Each case runs as the client role beside `net::host_pair_tests::the_owner_serves_the_volume`, as root, alone in its process, with the host pair's inputs: `KESTRIKE_MAPPINGS`, the `mappings` file of the client's bind, whose directory's lock the start takes itself; `KESTRIKE_PEER`, the owner's ENI address; and `KESTRIKE_CLIENT`, the client's index among the owner's peers. The failed start reads `KESTRIKE_UNBOUND_PEER`, an address of the subnet the bind recorded no next hop for. The sequence prints `put published under the put key` once its put is published, which the reader role starts behind, and keeps gets in flight until the owner's close ends one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use super::*;
use crate::native::hosted::{
    self, Completion, Config, Handle, Outcome, PrincipalKey, Refused, Slot, StartError, Submitted,
    Taken,
};
use crate::native::{Stage, hosted::Stage as Hosted};
use crate::net::ena_hardware_tests::config as dataplane;

/// The requests the client's table holds at once.
const ENTRIES: u32 = 8;
/// The gets of the threaded step and its threads.
const GETS: u64 = 100;
const THREADS: u64 = 4;
/// The key nothing publishes.
const ABSENT: u8 = 0xEE;
/// The shard the lane's test owner announces in its READY: its tenure's session is the soak store's, whose one shard record, in `crates/kestrike/src/soak/store.rs`, is of shard 1. A store with another shard fails the two cases that submit a request at their first one, which ends `OwnerUnavailable` until the patience passes.
const OWNER_SHARD: u32 = 1;

/// The hosted client's configuration for this client toward `peers`: the host-pair cases' dataplane, the fixture's client under its principal and key at the owner's key epoch, with its slot cap at the owner's share for one peer, one slot that declares the test owner's shard for that client's endpoint, a table of [`ENTRIES`] entries whose caps hold the put fixture's metadata and the largest record, and the product's idle sleep.
fn config(peers: &[(Ipv4Addr, u16)]) -> Config {
    let plane = dataplane(CLIENT_PORT, peers);
    let mut client = client_config(client_index());
    client.caps.slots = OWNER.peer_requests;
    let key = entries()[client_index()].key.try_into();
    let open_us = (u64::from(client.bootstrap_attempts) + 1) * client.bootstrap_retry_us;
    Config {
        dataplane: hosted::Dataplane {
            pools: plane.arena.pools.to_vec(),
            page: plane.arena.hugepage,
            nodes: plane.arena.nodes,
            reserve: plane.reserve,
            descriptors: plane.descriptors,
            batch: plane.batch,
            port: plane.port,
            hugepage_dir: plane.hugepage_dir.to_path_buf(),
            dma: plane.dma,
            recovery: plane.recovery,
            teardown: plane.teardown,
            peers: peers.to_vec(),
            engine_bytes: 1 << 28,
        },
        mappings: std::env::var_os("KESTRIKE_MAPPINGS")
            .expect("set KESTRIKE_MAPPINGS; see the module docs")
            .into(),
        principal: client.principal,
        key: PrincipalKey::from_bytes(key.expect("a key of 32 bytes")),
        key_epoch: 1,
        clients: vec![client],
        slots: vec![Slot {
            shard: OWNER_SHARD,
            endpoints: vec![0],
        }],
        entries: ENTRIES,
        metadata_cap: PUT_METADATA as u32,
        body_cap: BODY_CAP as u32,
        idle_sleep_us: 0,
        backoff_ceiling_us: 4 * open_us,
        silence_floor_us: client.fetch.retry_us.max(client.upload.retry_us),
    }
}

/// The free and the total 2 MiB hugepages of the host.
fn pages() -> (u64, u64) {
    let read = |name: &str| {
        let path = format!("/sys/kernel/mm/hugepages/hugepages-2048kB/{name}");
        let count = std::fs::read_to_string(&path).expect("the pool's count");
        count.trim().parse::<u64>().expect("a count of pages")
    };
    (read("free_hugepages"), read("nr_hugepages"))
}

/// Submits through `submit` and waits for the completion; a request that ended `OwnerUnavailable`, of which nothing was sent, is submitted again within the patience, as a start that awaits no session asks of its first requests.
fn settled(handle: &Handle, submit: impl Fn(u64) -> Result<Submitted, Refused>) -> Completion {
    let began = Instant::now();
    loop {
        let deadline_us = handle.now_us() + WAIT_US;
        let ticket = submit(deadline_us)
            .expect("the table takes the request")
            .ticket;
        let Taken::Done(completion) = handle.wait(ticket) else {
            panic!("a waited ticket gives its completion");
        };
        if completion.outcome() != Outcome::OwnerUnavailable {
            return completion;
        }
        assert!(began.elapsed() < PATIENCE, "the session opens");
    }
}

/// A get of `key`.
fn got(handle: &Handle, key: [u8; 32]) -> Completion {
    settled(handle, |deadline_us| {
        handle.get(key, handle.now_us(), deadline_us)
    })
}

/// Submits a put of the put fixture's object under the put key, with `deadline_us`.
fn put(handle: &Handle, deadline_us: u64) -> Result<Submitted, Refused> {
    let mut lent = handle.lend()?;
    assert!(lent.write(&put_object()), "the put's object fits its entry");
    let (metadata, body) = (PUT_METADATA as u32, PUT_BODY as u32);
    lent.put(
        key(PUT_KEY),
        1,
        metadata,
        body,
        PUT_TTL_MS,
        handle.now_us(),
        deadline_us,
    )
}

/// The key and the bytes of the object at place `n` of the sequence's reads: the owner's four records, then the put.
fn object(n: usize) -> ([u8; 32], Vec<u8>) {
    match n % (RECORDS.len() + 1) {
        put if put == RECORDS.len() => (key(PUT_KEY), put_object()),
        n => (key(n as u8 + 1), record(n)),
    }
}

/// The sequence through the public handle against the lane's test owner: the put fixture's object is published under the put key and read back exact with its lengths, a key nothing publishes is missing, and 100 gets from 4 threads, each with a clone of the handle, each return their object's exact bytes, with no get ended in pressure. The case then keeps gets of the largest record in flight until the owner's close ends one, and stops: the stop's outcome is `Stopped` and its release ran to its end.
#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_hosted_client_passes_the_sequence_through_its_handle() {
    let runtime = hosted::start(config(&[(peer(), OWNER_PORT)])).expect("the client starts");
    eprintln!("start by stage, in microseconds: {:?}", runtime.stages());
    let handle = runtime.handle();
    let published = settled(&handle, |deadline_us| put(&handle, deadline_us));
    assert_eq!(published.outcome(), Outcome::Published);
    eprintln!("put published under the put key");
    let read = got(&handle, key(PUT_KEY));
    assert_eq!(read.outcome(), Outcome::Complete);
    let lengths = (read.metadata_len() as usize, read.body_len() as usize);
    assert_eq!(lengths, (PUT_METADATA, PUT_BODY));
    assert!(
        read.bytes() == put_object(),
        "the get returned the put's bytes"
    );
    let took = |completion: &Completion| completion.end_us() - completion.attempted_us();
    eprintln!(
        "observe: a put of {} bytes in {} us and a get of it in {} us",
        PUT_METADATA + PUT_BODY,
        took(&published),
        took(&read)
    );
    drop((published, read));
    assert_eq!(got(&handle, key(ABSENT)).outcome(), Outcome::Missing);
    let (pressed, began) = (AtomicU64::new(0), Instant::now());
    thread::scope(|scope| {
        for thread in 0..THREADS {
            let (handle, pressed) = (handle.clone(), &pressed);
            scope.spawn(move || {
                for get in (thread..GETS).step_by(THREADS as usize) {
                    let (key, bytes) = object(get as usize);
                    let read = got(&handle, key);
                    // A get that ended in pressure is counted and judged behind the threads, so the run's line holds the count.
                    if read.outcome() == Outcome::Pressure {
                        pressed.fetch_add(1, Ordering::SeqCst);
                        continue;
                    }
                    assert_eq!(read.outcome(), Outcome::Complete, "get {get}");
                    assert!(read.bytes() == bytes, "get {get} returned its object");
                }
            });
        }
    });
    let pressed = pressed.load(Ordering::SeqCst);
    eprintln!(
        "observe: {GETS} gets from {THREADS} threads in {:?} at a slot cap of {}, {pressed} ended in pressure",
        began.elapsed(),
        OWNER.peer_requests
    );
    assert_eq!(
        pressed, 0,
        "no get at or under the owner's share ends in pressure"
    );
    let (largest, bytes) = object(2);
    let tail = Instant::now();
    loop {
        assert!(tail.elapsed() < TAIL, "the owner closed");
        let read = got(&handle, largest);
        if read.outcome() != Outcome::Complete {
            let (outcome, status) = (read.outcome(), read.status());
            eprintln!("the owner's close ended a GET: {outcome:?} with status {status:?}");
            break;
        }
        assert!(
            read.bytes() == bytes,
            "a get before the owner's close is exact"
        );
    }
    let report = runtime.stop();
    assert_eq!(report.outcome, Some(Outcome::Stopped), "a proven stop");
    report.release.expect("the release ran to its end");
}

/// A stop issued with a put and a get in flight leaves every 2 MiB hugepage free. The put is the put fixture's object; the get reads the owner's largest record, so its bytes are still arriving when the stop comes: the case waits for the engine's count of the get's first send and for no terminal. The put ends `Stopped`, neither `NotStarted` nor `Published`, and the get `Stopped`, each with its admission published; the free count reads lower while the start is up, and behind the release the free and the total count stand as before the start, with every page free.
#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn a_stop_with_requests_in_flight_leaves_every_hugepage_free() {
    let before = pages();
    assert_eq!(
        before.0, before.1,
        "every reserved page is free ahead of the start"
    );
    let runtime = hosted::start(config(&[(peer(), OWNER_PORT)])).expect("the client starts");
    let held = pages();
    let handle = runtime.handle();
    let (largest, bytes) = object(2);
    let read = got(&handle, largest);
    assert!(read.outcome() == Outcome::Complete && read.bytes() == bytes);
    drop(read);
    let sent = || {
        let fetch = handle.counters().fetch.expect("a turn has finished");
        fetch.first_sends.iter().sum::<u64>()
    };
    let (first_sends, deadline_us) = (sent(), handle.now_us() + WAIT_US);
    let put = put(&handle, deadline_us).expect("the table takes the put");
    let get = handle.get(largest, handle.now_us(), deadline_us);
    let get = get.expect("the table takes the get");
    let began = Instant::now();
    while sent() == first_sends {
        assert!(began.elapsed() < PATIENCE, "the get's first frame is sent");
        std::hint::spin_loop();
    }
    let report = runtime.stop();
    assert_eq!(report.outcome, Some(Outcome::Stopped), "a proven stop");
    report.release.expect("the release ran to its end");
    let after = pages();
    let ended = [put.ticket, get.ticket].map(|ticket| match handle.take(ticket) {
        Taken::Done(completion) => (completion.outcome(), completion.admitted_us().is_some()),
        other => panic!("behind a proven stop every ticket answers: {other:?}"),
    });
    eprintln!(
        "observe: hugepages free and total {before:?} before, {held:?} while started, {after:?} behind a stop with a put and a get in flight, which ended {ended:?}"
    );
    assert_eq!(
        ended,
        [(Outcome::Stopped, true); 2],
        "the stop met the put and the get in flight"
    );
    assert!(
        held.0 < before.0,
        "the free count reads lower while started"
    );
    assert_eq!(
        after, before,
        "every page is free again behind the release, in the process"
    );
}

/// A start that fails at its stations, on a peer the bind recorded no next hop for, leaves every 2 MiB hugepage free: the start refuses at the stations' stage with its release run to its end, the free count read lower while the start held its arena, and behind the start's return the free and the total count stand as before, with every page free.
#[test]
#[ignore = "needs the client host's ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS, and KESTRIKE_UNBOUND_PEER, an address of the subnet with no recorded next hop"]
fn a_failed_start_leaves_every_hugepage_free() {
    let unbound = std::env::var("KESTRIKE_UNBOUND_PEER").expect("set KESTRIKE_UNBOUND_PEER");
    let unbound: Ipv4Addr = unbound.parse().expect("an IPv4 address");
    let before = pages();
    assert_eq!(
        before.0, before.1,
        "every reserved page is free ahead of the start"
    );
    let (ended, lowest) = (AtomicBool::new(false), AtomicU64::new(before.0));
    let refused = thread::scope(|scope| {
        // The start's caller is inside its call while the pages are held, so a second thread reads the count meanwhile.
        scope.spawn(|| {
            while !ended.load(Ordering::SeqCst) {
                lowest.fetch_min(pages().0, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(1));
            }
        });
        let refused = hosted::start(config(&[(unbound, OWNER_PORT)]));
        ended.store(true, Ordering::SeqCst);
        refused
    });
    let after = pages();
    let Err(StartError::Stage(refusal)) = refused.map(drop) else {
        panic!("a start toward a peer with no next hop fails at a stage");
    };
    let lowest = lowest.load(Ordering::SeqCst);
    eprintln!(
        "observe: hugepages free and total {before:?} before, {lowest} free at the lowest while the start held them, {after:?} behind a start that failed at {:?}",
        refusal.stage
    );
    assert_eq!(refusal.stage, Hosted::Dataplane(Stage::Stations));
    refusal.release.expect("the release ran to its end");
    assert!(
        lowest < before.0,
        "the free count read lower while the start held its pages"
    );
    assert_eq!(
        after, before,
        "every page is free again behind the failed start, in the process"
    );
}
