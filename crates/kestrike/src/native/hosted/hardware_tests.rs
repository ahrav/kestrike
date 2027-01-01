//! Two cases use [`contained_behind_a_stalled_stop`] to check that a containment during a stalled port stop wakes the client's callers and retains the client's memory: one uses the client host's ENA port, the other a detached port. A third case uses a scripted function to check that, when a bring-up stage fails, [`raised_or_held`] parks the case thread indefinitely, whatever the claim's stop of the function returned. A fourth checks that [`contained_behind_a_stalled_stop`] reserves the room of what grows with the entries as its first step: where the allocator refuses it, the function returns ahead of its bind and its attach.
//!
//! The device case is ignored by default. Run it as root on the lab pair's client host. It needs a dataplane ENI bound by `kestrike-bind`, a recorded next hop for the pair's owner, and reserved 2 MiB hugepages. `KESTRIKE_MAPPINGS` names the ENI's record, and its value is the supervisor's endpoint id. The hardware lane makes the controller's FIFOs and names them in `KESTRIKE_CONTROLLER_REQUESTS` and `KESTRIKE_CONTROLLER_ACKS`. The lane's controller may answer the request at any time after it is written. The case's process exits with the registration retained and the arena mapped. The controller restores the fenced endpoint, and `kestrike-bind --release` then restores the device.
//!
//! The device case supports hosts without an IOMMU, and it brings the dataplane up by hand, so THE DIRECT CALLER'S RULE of the bring-up is the case's to keep. As the direct caller of bring-up, the case claims the recorded network function before native initialization enables bus mastering. From the environment's initialization until the port starts, a stage that fails or unwinds parks the case thread indefinitely, so the process retains its memory ([`raised_or_held`]). The helper first asks the claim's stop for its clear. If an environment port establishes that the case controls the function, the claim clears bus mastering and verifies the clear by reading the command register. Otherwise, the claim reads the register once and requires the bus-master bit to be clear. Both paths then require the function to report zero pending requests. The claim's stop makes no reset of the function, and an ENA function counts as stopped only behind its own reset, read back, so the clear is no proof and the thread parks whatever the stop returned. The cost is the host's: such a run ends only by a platform reset of the host, as the park's notice asks, and a refusal of the initialization ahead of its native step parks as well. A stop of the claimed function that makes the function's reset would let such a run end, and `Claimed::stop` makes none. After the port starts, an unwind drops the port, whose destructor runs the stop before the guard aborts.
//!
//! The device case keeps the mark of the boot under the lock of its mappings' directory, so no start over that directory is admitted in a boot while the case's function could still write. Behind the claim and ahead of the arena's stage, the case admits the directory's mark against the mappings' boot ID. It lays its own behind the arena's map and directly ahead of the environment's initialization, the first step that turns the function's bus mastering on, so a run that ends ahead of that step leaves no mark. It lifts that mark at `Proven`, behind the port's proven stop, and at no other end. A run that parks or that ends from outside between the lay and that checkpoint leaves the mark, and the mark refuses the directory's next start in the boot.
//!
//! [`contained_behind_a_stalled_stop`] brings the client's dataplane up by hand and runs the runtime's serving loop on the case's thread while callers wait on queued gets. It then stops the port. The stop stalls after it clears bus mastering and before it reads the clear back. A 100 ms watchdog over the shell's supervisor starts at the stall's entry, and the stall lasts until the controller's request is written. The function checks two invariants:
//!
//! - WAKE FIRST, THEN HOLD: the serving loop's hook keeps every get queued so each caller has a parked waiter before the stop. After the controller's request, each caller returns `Contained` within `WOKEN`, and a later get is refused `Contained`. In the detached-port case, the controller acknowledges after `Held`, the checkpoint following the caller returns and the undo and release refusals. The device case reads the controller's acknowledgement from the lane's FIFO.
//! - A CONTAINED CLIENT HOLDS ITS MEMORY: after the stall, the stop produces the proof. The pools release on that proof; the registration takes the proof last. The expired watchdog blocks undo before its first native step. The registration retains its undo, and its single hold blocks arena release. At `Held`, the detached-port case checks the registration's `Fake` call log; the device case checks each page's translation and the host's free 2 MiB hugepage count. The count falls by at least the arena's pages from the first read to the read ahead of the stop and to the read at `Held`, and the read at `Held` equals the read at `Proven`, behind the pools' release. The device case does not hold that nothing rose between the read ahead of the stop and the read at `Proven`: the driver's stop frees the memory of its queues and a pool's release frees the pool's own structures, and with dynamic memory whole pages can return to the host.

use std::cell::{Cell, RefCell};
use std::collections::TryReserveError;
use std::convert::Infallible;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::super::bringup::{Custody, DataplaneConfig, StartError};
use super::super::burst::{Burst, Port};
use super::super::containment::ControllerSupervisor;
use super::super::dataplane::{
    allowed_devices, attach_port_in, claim, start_port, stations, stop_port,
};
use super::super::dataplane_tests::{self, mappings};
use super::super::dma::{DmaPort, NativeDma};
use super::super::ena::{EnaPort, PortReading};
use super::super::env::{EnvConfig, Environment};
use super::super::ignore_write_signals;
use super::super::mempool::{MempoolError, PacketMempool, Role};
use super::super::mock;
use super::super::pci::{Command, Function};
use super::super::pci_tests::Dir;
use super::super::recovery::RecoveryWatch;
use super::super::registration::{ArenaRegistration, DeviceStopped, RegistrationStep};
use super::super::registration_tests::{self, Call, Fake};
use super::super::watchdog::{Supervisor, Watchdog};
use super::super::wire::Wire;
use super::config::{Config, Dataplane, Valid};
use super::config_tests;
use super::contained;
use super::handle::{Outcome, Refusal, Shell, Taken};
use super::runtime::{self, OnLoan, Parts, Reserved, Silent, serve};
use super::{HUGEPAGES, free_hugepages, kilobytes};
use crate::bind::{Host, Mappings, VFIO};
use crate::net::driver_tests::heap_arena;
use crate::net::ena_hardware_tests::{self, CLIENT_PORT, OWNER_PORT};
use crate::net::{PacketPool, Releases};
use crate::storage::device::AbortOnUnwind;
use crate::storage::device::connect::{HELD, ahead_of_a_park, hold};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, EngineBudget, HugepageSize, PoolKind};

/// This module's path, for the case that runs in a child process.
const TESTS: &str = "native::hosted::hardware_tests";
/// The stalled stop's watchdog measures `STALL` from the stall's entry.
const STALL: Duration = Duration::from_millis(100);
/// The longest a case waits for a step its own threads owe: a caller's ticket, a caller's park, the controller's request behind the stall, and the park of the refused stage's thread.
const PATIENCE: Duration = Duration::from_secs(10);
/// Each caller waits on one queued get.
const WAITERS: usize = 3;
/// Each get's deadline falls `WAIT_US` microseconds after submission.
const WAIT_US: u64 = 60_000_000;
/// Callers submit after this turn of the serving loop.
const TURNS: u32 = 3;
const CHILD_DEADLINE: Duration = Duration::from_secs(120);
/// The detached-port case's played controller answers when the held checks signal or when `ANSWER` elapses after the request, whichever comes first. `ANSWER` stays below `WOKEN`.
const ANSWER: Duration = Duration::from_secs(20);
/// Both cases use `WOKEN`, half of `WAIT_US`, as the bound for each caller's return.
const WOKEN: Duration = Duration::from_secs(30);
const ENDPOINT: &str = "detached-port";
/// `PROBED` enables memory decoding and bus mastering and sets the PCI command register's Interrupt Disable bit.
const PROBED: u16 = 0x0406;
/// `PROBED` with bus-master enable, bit 2 of the command register, clear.
const STOPPED: u16 = 0x0402;

/// A successful release passes the device's stop proof to the next holder; a refusal returns both the pool and the proof.
type PoolRelease<'a> = fn(
    PacketMempool<'a>,
    DeviceStopped,
) -> Result<DeviceStopped, (PacketMempool<'a>, DeviceStopped)>;

struct Raised<'a> {
    registration: ArenaRegistration<'a>,
    port: EnaPort<'a>,
    view: &'a PacketPool<'a>,
    /// The header, payload and receive pools, in the order `Burst::over` takes them.
    pools: [PacketMempool<'a>; 3],
    /// `PacketMempool::release` for native pools and [`mock_released`] for mock pools.
    release: PoolRelease<'a>,
}

fn mock_released<'a>(
    pool: PacketMempool<'a>,
    stopped: DeviceStopped,
) -> Result<DeviceStopped, (PacketMempool<'a>, DeviceStopped)> {
    let state = pool.ops();
    if stopped.device() != pool.device() || state.outstanding() != 0 {
        return Err((pool, stopped));
    }
    if state.role() != Role::Payload {
        state.pool().end_served();
    }
    Ok(stopped)
}

/// [`contained_behind_a_stalled_stop`] invokes the case hook at these checkpoints. The detached-port case's played controller acknowledges behind `Held`, so in that case the callers return while the acknowledgement is pending. The device case's controller may answer at any time behind the request.
#[derive(Clone, Copy)]
enum At {
    /// `Ahead` marks the interval after the serving loop returns and before the stop.
    Ahead,
    /// Behind the stop's proof, the watchdog's expiry and the pools' release on that proof, ahead of the registration's take of the proof.
    Proven,
    /// At `Held`, the registration retains its undo and blocks `arena.release()`.
    Held,
}

/// The host's free 2 MiB hugepages, as the client program reads the kernel's pools.
fn free_pages() -> u64 {
    let free = free_hugepages(Path::new(HUGEPAGES)).expect("the host's hugepage pools read");
    let pages = free.get(&kilobytes(HugepageSize::TwoMiB));
    *pages.expect("the host has a pool of 2 MiB pages")
}

type Refused = StartError<Infallible>;

const HELD_IN_REACH: &str = "the client-role case's network function may still reach memory: a stage of its bring-up failed ahead of its port's stop, and the clear of its bus mastering is no proof that it stopped: send the process no signal, and ask for a reboot of the host by a platform reset";

/// If `raise` returns `Err` or unwinds, `raised_or_held` asks the claim's stop for its clear of bus mastering, leaves the failed stage as a line for the park and parks the thread with [`HELD_IN_REACH`], whatever the stop returned. The claim's stop makes no reset of the function, and an ENA function counts as stopped only behind its own reset, read back, so the helper propagates no failure.
///
/// NOTHING BETWEEN THE CATCH AND THE PARK CAN UNWIND: an unwind there would end the process with the function in reach. The steps that make the park's line stand inside a catch of their own. The refusal and each caught payload are forgotten and never dropped, since a destructor can panic. The helper writes nothing itself: the park writes the line ahead of its notice and drops it where standard error refuses it.
fn raised_or_held<T, E: std::fmt::Debug>(
    custody: &RefCell<Custody>,
    raise: impl FnOnce() -> Result<T, E>,
) -> T {
    let failed = match catch_unwind(AssertUnwindSafe(raise)) {
        Ok(Ok(raised)) => return raised,
        failed => failed,
    };
    let line = catch_unwind(AssertUnwindSafe(|| {
        let cleared = custody.borrow().stop();
        let failed = match &failed {
            Ok(Err(refused)) => format!("refused at {refused:?}"),
            _ => "unwound".to_owned(),
        };
        format!("the bring-up {failed}; the claim's stop returned {cleared:?}")
    }));
    match line {
        Ok(line) => drop(ahead_of_a_park(Some(line))),
        Err(unwound) => std::mem::forget(unwound),
    }
    std::mem::forget(failed);
    hold(HELD_IN_REACH)
}

/// The `at` hook observes `At::Held` while the registration retains its undo and blocks `arena.release()`.
///
/// THE START'S STORAGE IS RESERVED AHEAD OF THE BRING-UP, as the runtime's own start keeps it: the room of what grows with the entries is the function's first step, behind its caller's checks of the configuration and ahead of the completion table, of `bind` and of `attach`, whose port starts.
///
/// # Errors
///
/// The allocator's refusal of a block of that room, with nothing kept and neither `bind` nor `attach` called.
fn contained_behind_a_stalled_stop<B, W, R>(
    controller: &Arc<ControllerSupervisor<W, R>>,
    valid: Valid,
    mappings: &Mappings,
    lent: runtime::Wire,
    bind: impl FnOnce(&DataplaneConfig<'_>, &mut EngineBudget) -> (B, BufferArena<TestPlatform>),
    attach: impl for<'a> FnOnce(
        &'a B,
        &'a BufferArena<TestPlatform>,
        &DataplaneConfig<'_>,
        Arc<dyn Supervisor>,
        &mut EngineBudget,
    ) -> Raised<'a>,
    mut at: impl FnMut(At, &B),
) -> Result<(), TryReserveError>
where
    W: Write + Send + 'static,
    R: BufRead + Send + 'static,
{
    let storage = Reserved::of(valid.config())?;
    let (table, charged) = valid.table();
    let shell = Shell::new(table, charged.config.clients.len());
    let handle = shell.handle();
    // The port, the `RecoveryWatch` and the `Watchdog` share the supervisor that `contained::over` returns.
    let supervisor = contained::over(&shell, Arc::clone(controller) as Arc<dyn Supervisor>);
    // The worker starts idle, so a refused thread fails the case before the bring-up touches a device.
    let reserved = Watchdog::reserve(STALL, Arc::clone(&supervisor))
        .expect("the watchdog's worker starts ahead of the bring-up");
    let dataplane = charged.config.dataplane.config();
    let mut budget = charged.budget;
    let (bound, arena) = bind(&dataplane, &mut budget);
    let Raised {
        mut registration,
        port,
        view,
        pools,
        release,
    } = attach(
        &bound,
        &arena,
        &dataplane,
        Arc::clone(&supervisor),
        &mut budget,
    );
    // The registration, the pools and the arena are declared ahead of the guard, so an unwind aborts before any of them drops.
    let guard = AbortOnUnwind;
    // Rebinding `port` after `guard` lets the port's destructor run its stop before `guard` aborts on unwind, including when `burst` owns the port.
    let port = port;
    // Declared after the guard, so an unwind joins a begun watchdog before the guard aborts.
    let begun = Arc::new(Mutex::new(None));
    let (local, peers) = stations(mappings, dataplane.port, dataplane.peers)
        .expect("the mappings record a next hop for the peer");
    let wire = Wire::new(local, &peers, &mut budget).expect("the wire stands over the stations");
    let watch = RecoveryWatch::new(dataplane.recovery, Arc::clone(&supervisor));
    let (batch, lent_pools) = (dataplane.batch, pools.each_ref());
    let burst = Burst::over(
        port,
        wire,
        lent_pools,
        &registration,
        watch,
        batch,
        &mut budget,
    );
    let mut burst = burst.expect("the burst stands over the port and its pools");
    let slots = charged.config.request_slots();
    let releases = [Releases::new(slots, &mut budget).expect("the release board")];
    let parts = Parts {
        view,
        releases: &releases,
        arena: &arena,
        storage,
    };
    let (mut turns, mut callers, mut tickets) = (0, Vec::new(), Vec::new());
    let between = |_: u64| {
        turns += 1;
        if turns != TURNS {
            return;
        }
        let (told, ticketed) = mpsc::channel();
        for caller in 0..WAITERS {
            let (handle, told, (ends, ended)) = (handle.clone(), told.clone(), mpsc::channel());
            thread::spawn(move || {
                let deadline_us = handle.now_us() + WAIT_US;
                let submitted = handle.get([caller as u8; 32], 0, deadline_us);
                let ticket = submitted.expect("the table takes the caller's get").ticket;
                told.send(ticket).expect("the hook waits for each ticket");
                let outcome = match handle.wait(ticket) {
                    Taken::Done(completion) => completion.outcome(),
                    other => panic!("a wait returns its request's completion: {other:?}"),
                };
                let _ = ends.send(outcome);
            });
            callers.push(ended);
        }
        drop(told);
        for _ in 0..WAITERS {
            let ticket = ticketed.recv_timeout(PATIENCE);
            tickets.push(ticket.expect("each caller has its ticket"));
        }
        // The polling thread stands in this hook, so each get is still queued when admission closes.
        shell.lock.close();
    };
    let nonce = crate::entropy::os_entropy;
    let served = match lent {
        runtime::Wire::Port => {
            let loan = OnLoan::port(&mut burst);
            serve(
                &charged,
                &shell,
                loan,
                parts,
                &mut budget,
                nonce,
                || {},
                between,
            )
        }
        runtime::Wire::Silent => {
            let mut silent = Silent::beside(&burst);
            let loan = OnLoan::new(&mut silent);
            serve(
                &charged,
                &shell,
                loan,
                parts,
                &mut budget,
                nonce,
                || {},
                between,
            )
        }
    };
    assert_eq!(served, Ok(()), "the loop served to the close of admission");
    assert_eq!(callers.len(), WAITERS, "the hook started each caller");
    let contained = handle.contained();
    assert!(
        !contained,
        "the runtime is open to a containment at the stop"
    );
    let mut port = burst.into_port();
    at(At::Ahead, &bound);
    // The test requires a parked waiter on every caller's entry before it stalls the port, so containment can exercise the wake path.
    let began = Instant::now();
    let parked = loop {
        let parked = tickets
            .iter()
            .filter(|ticket| handle.parked_on(ticket.entry) > 0);
        let parked = parked.count();
        if parked == WAITERS || began.elapsed() >= PATIENCE {
            break parked;
        }
        thread::yield_now();
    };
    assert_eq!(parked, WAITERS, "each caller parks in its wait");
    let (waited, handed) = (Arc::clone(controller), Arc::clone(&begun));
    let stalled = Arc::new(AtomicBool::new(false));
    let stalling = Arc::clone(&stalled);
    port.stall_before_proof(move || {
        let unrequested_at_entry = !waited.requested();
        // `begin` starts the reserved watchdog's deadline inside the stall.
        *handed.lock().unwrap() = Some(reserved.begin());
        let start = Instant::now();
        while !waited.requested() && start.elapsed() < PATIENCE {
            thread::sleep(Duration::from_millis(5));
        }
        let inside = unrequested_at_entry && waited.requested();
        stalling.store(inside, Ordering::Release);
    });
    // The hardware lane's runner reads a containment's census from the lines of this output that hold the word, and fails a case whose request came with none.
    eprintln!(
        "census before stall: {parked} callers wait parked on queued gets, admission is closed"
    );
    let stopped = stop_port(&mut port);
    let watchdog: Watchdog = begun
        .lock()
        .unwrap()
        .take()
        .expect("the stall began the watchdog");
    let proof = stopped.expect("the stop proved once the stall ended");
    assert!(watchdog.expired(), "the stall outlasted the watchdog");
    eprintln!("stop proven late");
    // The case waits for the stop's proof before it checks `inside`, so a missed request fails the case with the port stopped.
    let inside = stalled.load(Ordering::Acquire);
    assert!(
        inside,
        "the request reached the controller inside the stall"
    );
    eprintln!("stalled until the request");
    assert_eq!(controller.calls(), 1, "one containment was asked");
    eprintln!("containment requests {}", controller.calls());
    // Checking the later get before reading the callers' returns exposes its refusal even if a caller remains in its wait.
    let later = handle.get([WAITERS as u8; 32], 0, handle.now_us() + WAIT_US);
    let refused = later.expect_err("a contained runtime takes no get");
    assert_eq!(refused.cause, Refusal::Contained);
    eprintln!("later get refused {:?}", refused.cause);
    // A shared `WOKEN` deadline bounds the total wait across all callers.
    let until = Instant::now() + WOKEN;
    let returned = callers.iter().enumerate().map(|(caller, ended)| {
        let left = until.saturating_duration_since(Instant::now());
        ended.recv_timeout(left).unwrap_or_else(|error| {
            panic!("caller {caller} gave no outcome of its wait within {WOKEN:?}: {error}")
        })
    });
    let outcomes: Vec<Outcome> = returned.collect();
    assert_eq!(outcomes, [Outcome::Contained; WAITERS]);
    eprintln!("waiters contained {}", outcomes.len());
    // Releasing all three pools on the port's proof isolates the retained registration as the blocker for arena release.
    let (header, payload, receive) = pools.into();
    let mut proof = proof;
    for (name, pool) in [
        ("receive", receive),
        ("header", header),
        ("payload", payload),
    ] {
        proof = release(pool, proof).unwrap_or_else(|(pool, _)| {
            panic!("the {name} pool refused its release: {:?}", pool.report())
        });
    }
    at(At::Proven, &bound);
    // Watchdog expiry blocks unregister after the registration accepts the stop proof.
    let taken = registration.device_stopped(proof);
    taken.expect("the registration takes its own port's proof");
    let undone = registration.unregister(&watchdog);
    let retained = undone.expect_err("the expired watchdog retains the registration's undo");
    eprintln!("retained after expiry: {:?}", retained.error.step);
    assert_eq!(retained.error.step, RegistrationStep::Watchdog);
    drop(retained);
    drop(port);
    let released = arena.release();
    let blocked = released.expect_err("the retained registration blocks the release");
    let (registrations, held, serving) = (blocked.registrations, blocked.held, blocked.served);
    // Forgetting `blocked` preserves the refused-release state for the hook's call at `At::Held`.
    std::mem::forget(blocked);
    assert_eq!(registrations, 1);
    assert!(
        held.iter().all(|(_, held)| *held == 0),
        "a buffer is held behind the pools' release: {held:?}"
    );
    assert!(
        serving.iter().all(|(_, served)| !served),
        "a kind is served behind the pools' release: {serving:?}"
    );
    eprintln!("release blocked registrations {registrations}, held buffers 0, served kinds 0");
    at(At::Held, &bound);
    drop(watchdog);
    eprintln!("controller acknowledged {}", controller.acknowledged());
    assert!(controller.acknowledged());
    drop(guard);
    Ok(())
}

#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS, and the containment controller's FIFOs"]
fn a_port_stop_stalled_before_its_proof_contains_the_client_and_holds_its_memory() {
    // With the write signals ignored, a refused write is an error that `eprintln!` panics on. The case then ends on the unwind's path, which behind the guard ends in the guard's abort, in place of the signal's own end of the process.
    ignore_write_signals().expect("the write signals accept the ignore action");
    let first = free_pages();
    // Opening the requests FIFO for writing requires a reader. Opening the acks FIFO read-write lets the case proceed independently of the controller's writer.
    let requests = std::env::var("KESTRIKE_CONTROLLER_REQUESTS").unwrap();
    let requests = OpenOptions::new().write(true).open(requests).unwrap();
    let acks = std::env::var("KESTRIKE_CONTROLLER_ACKS").unwrap();
    let acks = OpenOptions::new()
        .read(true)
        .write(true)
        .open(acks)
        .unwrap();
    let endpoint = std::env::var("KESTRIKE_MAPPINGS").unwrap();
    let acks = BufReader::new(acks);
    let controller = ControllerSupervisor::new(endpoint.clone(), requests, acks).unwrap();
    let controller = Arc::new(controller);
    let (mappings, lock) = ena_hardware_tests::mappings();
    let hops = mappings.eni.as_ref().map(|binding| &binding.next_hops[..]);
    let (owner, _) = hops
        .and_then(<[_]>::first)
        .expect("the client host's bind recorded a next hop for its owner");
    let peers = [(*owner, OWNER_PORT)];
    let fixture = ena_hardware_tests::config(CLIENT_PORT, &peers);
    let dataplane = Dataplane {
        pools: fixture.arena.pools.to_vec(),
        page: fixture.arena.hugepage,
        nodes: fixture.arena.nodes,
        reserve: fixture.reserve,
        descriptors: fixture.descriptors,
        batch: fixture.batch,
        port: fixture.port,
        hugepage_dir: fixture.hugepage_dir.to_owned(),
        dma: fixture.dma,
        recovery: fixture.recovery,
        teardown: fixture.teardown,
        peers: fixture.peers.to_vec(),
        engine_bytes: 1 << 30,
    };
    let config = Config {
        dataplane,
        mappings: PathBuf::from(endpoint),
        ..config_tests::config()
    };
    let custody = RefCell::new(Custody::default());
    let claimed = claim(&Host::system(), &mappings, Command::open);
    let claimed = claimed.expect("the recorded function is claimed ahead of the environment");
    custody.borrow_mut().claim(claimed);
    // THE BOOT'S MARK IS READ AHEAD OF THE ARENA: the claim held the mappings to the running boot, so their boot ID is the one a standing mark is read against. A standing mark refuses the case with nothing mapped.
    let boot = mappings.boot.as_str();
    let admitted = lock.admit_boot(Some(boot));
    admitted.expect("the mappings' directory admits a start in the running boot");
    let (arena_pages, translated, laid) = (Cell::new(0), Cell::new(None), Cell::new(None));
    let (mut ahead, mut proven) = (None, None);
    let valid = config
        .validate()
        .expect("the case's configuration is valid");
    let served = contained_behind_a_stalled_stop(
        &controller,
        valid,
        &mappings,
        runtime::Wire::Port,
        |dataplane, budget| {
            let validated = dataplane.arena.validate().expect("the fixture's pools");
            let arena = BufferArena::initialize(&validated, TestPlatform::linux(), budget);
            let arena = arena.expect("the arena maps its hugepages");
            let backing = arena.backing();
            arena_pages.set((backing.extent() / backing.hugepage().bytes()) as u64);
            let core = crate::soak::current_cpu().expect("the case's thread reads its core");
            let allowed = allowed_devices(&mappings);
            let environment = EnvConfig {
                core,
                hugepage_dir: dataplane.hugepage_dir,
                allowed: &allowed,
            };
            // THE BOOT IS MARKED AHEAD OF THE ENVIRONMENT: the initialization is the first step that turns the function's bus mastering on, so every step ahead of it ends with no mark. A mark that is laid and not lifted refuses the directory's next start in the boot.
            let mark = lock.lay_boot_mark(boot);
            let mark = mark.expect("the case lays its mark of the boot ahead of its environment");
            laid.set(Some(mark));
            let env = raised_or_held(&custody, || Environment::initialize(&environment));
            // The reading stands behind the initialization, so it stands inside the helper. `env` stays in this frame, which a parked thread never leaves.
            raised_or_held(&custody, || -> Result<(), Infallible> {
                custody.borrow_mut().shown(|bdf| EnaPort::read(&env, bdf));
                Ok(())
            });
            (env, arena)
        },
        |env, arena, dataplane, supervisor, budget| {
            raised_or_held(&custody, || -> Result<_, Refused> {
                let host = Host::system();
                let registration = ArenaRegistration::register(env, arena, dataplane.dma);
                let mut registration = registration.map_err(Refused::Registration)?;
                custody.borrow_mut().shown(|bdf| EnaPort::read(env, bdf));
                let (receive, mut read) = (dataplane.receive, PortReading::Failed);
                let port = attach_port_in(
                    env.registrations(),
                    env.probe_log(),
                    &mut registration,
                    &host,
                    &mappings,
                    receive,
                    supervisor,
                    &mut read,
                );
                custody.borrow_mut().record(read);
                let mut port = port.map_err(Refused::PortAttach)?;
                registration.map().map_err(Refused::Map)?;
                registration.verify().map_err(Refused::Verify)?;
                let ((base, extent), page) =
                    (registration.range(), registration.report().page_size);
                let iovas = (0..extent / page).map(|at| registration.iova(base + at * page, page));
                translated.set(Some((base, page, iovas.collect::<Vec<_>>())));
                let view = PacketPool::new(arena, PoolKind::PacketReceive, dataplane.reserve);
                let view = &*Box::leak(Box::new(view.map_err(Refused::View)?));
                let device = port.device_lease();
                let device = device.ok_or(Refused::HeaderPool(MempoolError::Device))?;
                let header =
                    PacketMempool::header(arena, &registration, device, c"kestrike-hdr", budget);
                let header = header.map_err(Refused::HeaderPool)?;
                let (count, name) = (dataplane.descriptors, c"kestrike-pay");
                let payload =
                    PacketMempool::payload(arena, &registration, device, name, count, budget);
                let payload = payload.map_err(Refused::PayloadPool)?;
                let receive =
                    PacketMempool::receive(view, &registration, device, c"kestrike-rx", budget);
                let receive = receive.map_err(Refused::ReceivePool)?;
                let started = start_port(&mut port, &receive, &registration, &host, &mappings);
                let report = started.map_err(Refused::PortStart)?;
                // A refused write is dropped: an unwind here would park the case behind a port that started.
                let _ = writeln!(std::io::stderr(), "startup report:\n{report}");
                Ok(Raised {
                    registration,
                    port,
                    view,
                    pools: [header, payload, receive],
                    release: PacketMempool::release,
                })
            })
        },
        |at, _| match at {
            At::Ahead => {
                let (free, own) = (free_pages(), arena_pages.get());
                assert!(
                    first.checked_sub(free).is_some_and(|fall| fall >= own),
                    "{free} free ahead of the stop, {first} before the arena of {own} pages"
                );
                ahead = Some(free);
            }
            // The driver's stop and the pools' release may return pages of the library's heap to the host, so the count at `Proven` may stand above the count ahead of the stop.
            At::Proven => {
                // The port's stop has proved, so the function writes no memory and the directory's next start may be admitted.
                let laid = laid.take().expect("the case laid its mark once");
                let lifted = lock.lift_boot_mark(laid);
                lifted.expect("the mark of the boot lifts behind the port's proven stop");
                proven = Some(free_pages());
            }
            At::Held => {
                let (base, page, iovas) = translated.take().expect("the bring-up read each page");
                let mut listed = vec![None; iovas.len()];
                NativeDma.dpdk_translations(base, page, &mut listed);
                for (index, iova) in iovas.iter().enumerate() {
                    let whole = NativeDma.spdk_translate(base + index * page, page);
                    let whole = whole.and_then(|(iova, len)| (len == page).then_some(iova));
                    assert!(
                        iova.is_some() && whole == *iova && listed[index] == *iova,
                        "page {index} verified at {iova:?} and translates to {whole:?} by SPDK and {:?} by DPDK behind the refused undo",
                        listed[index]
                    );
                }
                eprintln!("pages verified behind the refused undo: {}", iovas.len());
                let ahead = ahead.expect("the count ahead of the stop was read");
                let proven = proven.expect("the count behind the pools' release was read");
                let (free, own) = (free_pages(), arena_pages.get());
                assert_eq!(free, proven, "the held client gave a hugepage back");
                assert!(
                    first.checked_sub(free).is_some_and(|fall| fall >= own),
                    "{free} free while held, {first} before the arena of {own} pages"
                );
                eprintln!(
                    "hugepages unchanged while held: {free} free, {proven} behind the pools' release, {ahead} ahead of the stop, {first} before the arena of {own} pages"
                );
            }
        },
    );
    served.expect("the allocator gives the start its room");
}

#[test]
fn a_detached_port_s_stalled_stop_contains_the_client_before_the_controller_answers() {
    let name = "a_detached_port_s_stalled_stop_contains_the_client_before_the_controller_answers";
    crate::exact_child::run(&format!("{TESTS}::{name}"), CHILD_DEADLINE, || {
        let (requests, asking) = std::io::pipe().unwrap();
        let (acks, mut answering) = std::io::pipe().unwrap();
        let acks = BufReader::new(acks);
        let controller = ControllerSupervisor::new(ENDPOINT, asking, acks).unwrap();
        let controller = Arc::new(controller);
        let (checked, answer) = mpsc::channel();
        let played = thread::spawn(move || {
            let mut requests = BufReader::new(requests);
            let (mut request, mut further) = (String::new(), String::new());
            requests.read_line(&mut request).unwrap();
            let checked = answer.recv_timeout(ANSWER).is_ok();
            writeln!(answering, "contained {ENDPOINT}").unwrap();
            requests.read_to_string(&mut further).unwrap();
            (request, checked, further)
        });
        let fake = Fake::iommu();
        let valid = config_tests::config().validate();
        let valid = valid.expect("the case's configuration is valid");
        let served = contained_behind_a_stalled_stop(
            &controller,
            valid,
            &mappings(false),
            runtime::Wire::Silent,
            |dataplane, budget| {
                let arena = heap_arena(dataplane.arena.pools, budget);
                // The mock pools reach the arena's buffers by address.
                arena.backing().base().as_ptr().expose_provenance();
                (
                    (Environment::detached(), Dir::new(PROBED, Some(false))),
                    arena,
                )
            },
            |(env, function), arena, dataplane, supervisor, _| {
                let policy = registration_tests::IOMMU;
                let registration = registration_tests::register(env, arena, &fake, policy);
                let mut registration = registration.expect("the fake registers the arena");
                registration.map().expect("the fake maps the arena");
                registration
                    .verify()
                    .expect("the fake translates every page");
                let lease = registration.device_attached();
                let device = lease.device();
                let function = Function::file_backed(function.path()).unwrap();
                // The detached port uses the dangling pointer only as a receive-pool marker to trigger the started-port stop path on drop.
                let receive = Some(NonNull::dangling());
                let port =
                    EnaPort::detached(function, receive, registration.id(), false, supervisor);
                let port = port.leased(lease);
                let (header, receive) = (PoolKind::PacketHeader, PoolKind::PacketReceive);
                // SAFETY: The bind closure created `arena` with all buffers of both kinds free and their bytes unborrowed. Refusal of registration teardown keeps `arena` mapped through pool use and release.
                let (header, receive) = unsafe {
                    (
                        mock::unarmed_pool_over(arena, header, Role::Header),
                        mock::unarmed_pool_over(arena, receive, Role::Receive),
                    )
                };
                header.arm();
                receive.arm();
                let view = PacketPool::new(arena, PoolKind::PacketReceive, dataplane.reserve);
                let view = &*Box::leak(Box::new(view.expect("the receive view")));
                // SAFETY: The arena stays mapped while the burst and the pool's release read the payload pool's state.
                let payload = unsafe { mock::payload_pool_over(arena, dataplane.descriptors) };
                let pools = [header, payload, receive].map(|mock| {
                    let served = mock.state.role() == Role::Payload;
                    assert!(served || mock.state.pool().claim_served());
                    PacketMempool::mocked(mock.mp, mock.state, device)
                });
                Raised {
                    registration,
                    port,
                    view,
                    pools,
                    release: mock_released,
                }
            },
            |at, (_, function)| {
                if let At::Held = at {
                    assert_eq!(function.command(), STOPPED);
                    let calls = fake.calls();
                    let undo = [Call::SpdkUnregister, Call::Unmap, Call::ExtmemUnregister];
                    assert!(
                        !calls.iter().any(|call| undo.contains(call)),
                        "the refused undo made a native call: {calls:?}"
                    );
                    checked.send(()).unwrap();
                }
            },
        );
        served.expect("the allocator gives the start its room");
        drop(controller);
        let (request, checked, further) = played.join().unwrap();
        assert_eq!(request, format!("contain {ENDPOINT}\n"));
        assert_eq!(further, "", "the controller took one request");
        assert!(checked, "the controller answered after the held checks");
    });
}

/// The fixture reserves its start's room ahead of its bring-up: with the allocator's scripted refusal armed for the fixture's first allocation, [`contained_behind_a_stalled_stop`] over the detached port's configuration returns the refusal, which fired once, and has called neither its bind nor its attach. The scripted refusal stands in a test build with debug assertions alone.
///
/// The case rejects a fixture that reserves the room behind its completion table, its bind or its attach, whose port starts: the refusal then meets an allocation that aborts, which ends the child process the case runs in, or the bind is called.
#[cfg(debug_assertions)]
#[cfg_attr(
    miri,
    ignore = "runs in a child process, whose start reads the test executable's path, which Miri's isolation refuses"
)]
#[test]
fn a_fixture_whose_room_the_allocator_refuses_returns_ahead_of_its_bind_and_its_attach() {
    let name =
        "a_fixture_whose_room_the_allocator_refuses_returns_ahead_of_its_bind_and_its_attach";
    crate::exact_child::run(&format!("{TESTS}::{name}"), CHILD_DEADLINE, || {
        let controller = ControllerSupervisor::new(ENDPOINT, std::io::sink(), std::io::empty());
        let controller = Arc::new(controller.unwrap());
        let valid = config_tests::config().validate();
        let valid = valid.expect("the case's configuration is valid");
        let inventory = mappings(false);
        let (binds, attaches) = (Cell::new(0), Cell::new(0));
        let fired = crate::instrument::refusals();
        crate::instrument::refuse_next();
        let refused = contained_behind_a_stalled_stop(
            &controller,
            valid,
            &inventory,
            runtime::Wire::Silent,
            |_, _| -> ((), BufferArena<TestPlatform>) {
                binds.set(binds.get() + 1);
                panic!("the fixture binds behind a refused reservation")
            },
            |(), _, _, _, _| {
                attaches.set(attaches.get() + 1);
                panic!("the fixture attaches behind a refused reservation")
            },
            |_, ()| {},
        );
        let fired = crate::instrument::refusals() - fired;
        assert_eq!(fired, 1, "the refusal met the fixture's room");
        assert!(refused.is_err(), "the fixture returns the refusal");
        assert_eq!((binds.get(), attaches.get()), (0, 0), "binds and attaches");
    });
}

/// The recorded ENA port establishes control of the claimed function. `raised_or_held` parks the thread behind the registration's refusal in both rows: where the command register takes the claim's clear, and where it takes no write. A helper that propagated the refusal behind the clear would end the first row's thread.
#[test]
fn a_refused_stage_of_the_bring_up_parks_its_thread_whatever_the_claim_s_stop_returned() {
    let (host, root) = dataplane_tests::host();
    let inventory = mappings(false);
    let recorded = inventory.eni.as_ref().map(|binding| &binding.eni);
    let eni = recorded.expect("the fixture records an interface");
    let (bdf, mac) = (eni.bdf.clone(), eni.mac);
    dataplane_tests::bound(&host, &bdf, VFIO);
    for writable in [true, false] {
        let function = Dir::new(PROBED, Some(false));
        let (told, heard) = mpsc::channel();
        let (host, inventory) = (host.clone(), inventory.clone());
        let path = function.path().to_owned();
        let stage = thread::spawn(move || {
            let parks = told.clone();
            HELD.set(Some(Box::new(move |why: &str| {
                let _ = parks.send(Err(why.to_owned()));
            })));
            let open = |_: &Host, _: &str| match writable {
                true => Command::file_backed(&path),
                false => Command::read_only(&path),
            };
            let claimed = claim(&host, &inventory, open);
            let custody = RefCell::new(Custody::default());
            (custody.borrow_mut()).claim(claimed.expect("the scripted function is claimed"));
            let port = PortReading::Port(c"net_ena".to_owned(), mac);
            custody.borrow_mut().record(port);
            let left = catch_unwind(AssertUnwindSafe(|| {
                raised_or_held(&custody, || {
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    Err::<(), _>(registration_tests::refused(&env, &arena, false).step)
                })
            }));
            // Only a helper that goes on behind the refusal reaches this line.
            let _ = told.send(Ok(left.is_ok()));
        });
        let ended = heard.recv_timeout(PATIENCE);
        let ended = ended.expect("the stage's thread tells its end");
        let cleared = match writable {
            true => STOPPED,
            false => PROBED,
        };
        assert_eq!(
            (ended, function.command()),
            (Err(HELD_IN_REACH.to_owned()), cleared),
            "a command register that takes a write: {writable}"
        );
        // Joining `stage` would block, since the thread parks.
        std::mem::forget(stage);
    }
    std::fs::remove_dir_all(root).unwrap();
}
