//! Both cases exercise the hosted client's containment by holding during a stalled port stop through [`contained_behind_a_stalled_stop`]: one uses the client host's ENA port, the other a detached port.
//!
//! The device case is ignored by default. Run it as root on the lab pair's client host. It needs a dataplane ENI bound by `kestrike-bind`, a recorded next hop for the pair's owner, and reserved 2 MiB hugepages. `KESTRIKE_MAPPINGS` names the ENI's record, and its value is the supervisor's endpoint id. The hardware lane makes the controller's FIFOs and names them in `KESTRIKE_CONTROLLER_REQUESTS` and `KESTRIKE_CONTROLLER_ACKS`. The case's process exits with the registration retained and the arena mapped. The controller restores the fenced endpoint, and `kestrike-bind --release` then restores the device.
//!
//! [`contained_behind_a_stalled_stop`] brings the client's dataplane up by hand and runs the runtime's serving loop on the case's thread while callers wait on queued gets. It then stops the port. The stop stalls after it clears bus mastering and before it reads the clear back. A 100 ms watchdog over the shell's supervisor starts at the stall's entry, and the stall lasts until the controller's request is written. The function checks two invariants:
//!
//! - WAKE FIRST, THEN HOLD: while the controller's acknowledgement is pending, every waiting caller returns `Contained` and a later get is refused `Contained`. The detached-port case plays the controller and acknowledges only after the function has checked that the registration is retained and the arena's release is refused.
//! - A CONTAINED CLIENT HOLDS ITS MEMORY: the stop produces its proof after the stall, and the registration takes that proof as the release's path hands it over. The undo then refuses at the expired watchdog, ahead of its first native step, so the registration keeps its undo, and the arena refuses its release with one registration hold. On the device, the free 2 MiB hugepage count behind the refused undo and release matches the count read where the stop proved, and both are below the count read before the arena.

use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::super::bringup::DataplaneConfig;
use super::super::burst::{Burst, Port};
use super::super::containment::ControllerSupervisor;
use super::super::dataplane::{allowed_devices, attach_port, start_port, stations, stop_port};
use super::super::dataplane_tests::mappings;
use super::super::ena::{EnaPort, PortReading};
use super::super::env::{EnvConfig, Environment};
use super::super::mempool::{PacketMempool, Role};
use super::super::mock;
use super::super::pci::Function;
use super::super::pci_tests::Dir;
use super::super::recovery::RecoveryWatch;
use super::super::registration::{ArenaRegistration, RegistrationStep};
use super::super::registration_tests;
use super::super::watchdog::{Supervisor, Watchdog};
use super::super::wire::Wire;
use super::super::{BUS_MASTER, ignore_write_signals};
use super::config::{Config, Dataplane};
use super::config_tests;
use super::contained;
use super::handle::{Outcome, Refusal, Shell, Taken};
use super::runtime::{self, OnLoan, Parts, Silent, serve};
use super::{HUGEPAGES, free_hugepages, kilobytes};
use crate::bind::{Host, Mappings};
use crate::net::driver_tests::heap_arena;
use crate::net::ena_hardware_tests::{self, CLIENT_PORT, OWNER_PORT};
use crate::net::{PacketPool, Releases};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, EngineBudget, HugepageSize, PoolKind};

/// This module's path, for the case that runs in a child process.
const TESTS: &str = "native::hosted::hardware_tests";
/// The stalled stop's watchdog measures `STALL` from the stall's entry.
const STALL: Duration = Duration::from_millis(100);
/// The longest the stall waits for the controller's request, and the longest the serving loop's hook waits for a caller's ticket.
const PATIENCE: Duration = Duration::from_secs(10);
/// Each caller waits on one queued get.
const WAITERS: usize = 3;
/// Each get's deadline is `WAIT_US` microseconds after its submit. Both cases expect the containment to wake the caller before the deadline; `Expired` indicates a timeout.
const WAIT_US: u64 = 60_000_000;
/// Callers submit after this turn of the serving loop.
const TURNS: u32 = 3;
const CHILD_DEADLINE: Duration = Duration::from_secs(120);
/// The 5-second timeout keeps the detached-port controller's wait for the held checks below the 120-second child deadline.
const ANSWER: Duration = Duration::from_secs(5);
const ENDPOINT: &str = "detached-port";
/// `PROBED` enables memory decoding and bus mastering and sets the PCI command register's Interrupt Disable bit.
const PROBED: u16 = 0x0406;

/// `AbortOnUnwind` aborts the process when dropped during unwinding to prevent reuse of buffers the device or the controller may still access.
struct AbortOnUnwind;

impl Drop for AbortOnUnwind {
    fn drop(&mut self) {
        if thread::panicking() {
            std::process::abort();
        }
    }
}

struct Raised<'a> {
    registration: ArenaRegistration<'a>,
    port: EnaPort<'a>,
    view: &'a PacketPool<'a>,
    /// The header, payload and receive pools, in the order `Burst::over` takes them.
    pools: [&'a PacketMempool<'a>; 3],
}

/// Where [`contained_behind_a_stalled_stop`] calls its case's hook. The device case reads the host's free hugepage count at `Proven` and `Held`. The detached-port case reads its function's command register at `Held`.
#[derive(Clone, Copy)]
enum At {
    /// Behind the stop's proof and the watchdog's expiry, ahead of the undo.
    Proven,
    /// Behind the refused undo and the refused release, while the controller's acknowledgement is pending.
    Held,
}

/// The host's free 2 MiB hugepages, as the client program reads the kernel's pools.
fn free_pages() -> u64 {
    let free = free_hugepages(Path::new(HUGEPAGES)).expect("the host's hugepage pools read");
    let pages = free.get(&kilobytes(HugepageSize::TwoMiB));
    *pages.expect("the host has a pool of 2 MiB pages")
}

/// The case requires the client to reach `Contained` before the controller acknowledges the stalled stop.
fn contained_behind_a_stalled_stop<B, W, R>(
    controller: &Arc<ControllerSupervisor<W, R>>,
    config: Config,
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
) where
    W: Write + Send + 'static,
    R: BufRead + Send + 'static,
{
    let valid = config
        .validate()
        .expect("the case's configuration is valid");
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
    } = attach(
        &bound,
        &arena,
        &dataplane,
        Arc::clone(&supervisor),
        &mut budget,
    );
    // Declared after the registration, the port and the arena, so an unwind aborts before any of them drops.
    let guard = AbortOnUnwind;
    // Declared after the guard, so an unwind joins a begun watchdog before the guard aborts.
    let begun = Arc::new(Mutex::new(None));
    let (local, peers) = stations(mappings, dataplane.port, dataplane.peers)
        .expect("the mappings record a next hop for the peer");
    let wire = Wire::new(local, &peers, &mut budget).expect("the wire stands over the stations");
    let watch = RecoveryWatch::new(dataplane.recovery, Arc::clone(&supervisor));
    let batch = dataplane.batch;
    let mut burst = Burst::over(port, wire, pools, &registration, watch, batch, &mut budget)
        .expect("the burst stands over the port and its pools");
    let slots = charged.config.clients[0].caps.slots;
    let releases = Releases::new(slots, &mut budget).expect("the release board");
    let parts = Parts {
        view,
        releases: &releases,
        arena: &arena,
    };
    let (mut turns, mut waiters) = (0, Vec::new());
    let between = |_: u64| {
        turns += 1;
        if turns != TURNS {
            return;
        }
        let (told, tickets) = mpsc::channel();
        for caller in 0..WAITERS {
            let (handle, told) = (handle.clone(), told.clone());
            waiters.push(thread::spawn(move || {
                let deadline_us = handle.now_us() + WAIT_US;
                let submitted = handle.get([caller as u8; 32], 0, deadline_us);
                let ticket = submitted.expect("the table takes the caller's get").ticket;
                told.send(()).expect("the hook waits for each ticket");
                match handle.wait(ticket) {
                    Taken::Done(completion) => completion.outcome(),
                    other => panic!("a wait returns its request's completion: {other:?}"),
                }
            }));
        }
        drop(told);
        for _ in 0..WAITERS {
            let ticketed = tickets.recv_timeout(PATIENCE);
            ticketed.expect("each caller has its ticket");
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
            let loan = OnLoan::plain(&mut silent);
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
    assert_eq!(waiters.len(), WAITERS, "the hook started each caller");
    let contained = handle.contained();
    assert!(
        !contained,
        "the runtime is open to a containment at the stop"
    );
    let mut port = burst.into_port();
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
        "census before stall: {} callers wait on queued gets, admission is closed",
        waiters.len()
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
    at(At::Proven, &bound);
    // The case waits for the stop's proof before it checks `inside`, so a missed request fails the case with the port stopped.
    let inside = stalled.load(Ordering::Acquire);
    assert!(
        inside,
        "the request reached the controller inside the stall"
    );
    eprintln!("stalled until the request");
    assert_eq!(controller.calls(), 1, "one containment was asked");
    eprintln!("containment requests {}", controller.calls());
    // Checking the later get before joining the waiters exposes its refusal even if a waiter remains blocked.
    let later = handle.get([WAITERS as u8; 32], 0, handle.now_us() + WAIT_US);
    let refused = later.expect_err("a contained runtime takes no get");
    assert_eq!(refused.cause, Refusal::Contained);
    eprintln!("later get refused {:?}", refused.cause);
    let returned = waiters.into_iter().map(|waiter| waiter.join());
    let outcomes: Vec<Outcome> = returned.map(|outcome| outcome.unwrap()).collect();
    assert_eq!(outcomes, [Outcome::Contained; WAITERS]);
    eprintln!("waiters contained {}", outcomes.len());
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
    let registrations = blocked.registrations;
    // Forgetting `blocked` preserves the refused-release state for the hook's call at `At::Held`.
    std::mem::forget(blocked);
    assert_eq!(registrations, 1);
    eprintln!("release blocked registrations {registrations}");
    at(At::Held, &bound);
    drop(watchdog);
    eprintln!("controller acknowledged {}", controller.acknowledged());
    assert!(controller.acknowledged());
    drop(guard);
}

#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS, and the containment controller's FIFOs"]
fn a_port_stop_stalled_before_its_proof_contains_the_client_and_holds_its_memory() {
    // Ignoring the write signals lets the process continue after a write error.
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
    let (mappings, _lock) = ena_hardware_tests::mappings();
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
    let second = Cell::new(None);
    contained_behind_a_stalled_stop(
        &controller,
        config,
        &mappings,
        runtime::Wire::Port,
        |dataplane, budget| {
            let validated = dataplane.arena.validate().expect("the fixture's pools");
            let arena = BufferArena::initialize(&validated, TestPlatform::linux(), budget);
            let arena = arena.expect("the arena maps its hugepages");
            let core = crate::soak::current_cpu().expect("the case's thread reads its core");
            let allowed = allowed_devices(&mappings);
            let environment = EnvConfig {
                core,
                hugepage_dir: dataplane.hugepage_dir,
                allowed: &allowed,
            };
            let env = Environment::initialize(&environment).expect("the environment starts");
            (env, arena)
        },
        |env, arena, dataplane, supervisor, budget| {
            let host = Host::system();
            let registration = ArenaRegistration::register(env, arena, dataplane.dma);
            let mut registration = registration.expect("the arena registers");
            let (receive, mut read) = (dataplane.receive, PortReading::Failed);
            let port = attach_port(
                env,
                &mut registration,
                &host,
                &mappings,
                receive,
                supervisor,
                &mut read,
            );
            let mut port = port.expect("the recorded port attaches");
            registration.map().expect("the registration maps");
            registration.verify().expect("every page verifies");
            let view = PacketPool::new(arena, PoolKind::PacketReceive, dataplane.reserve);
            let view = &*Box::leak(Box::new(view.expect("the receive view")));
            let device = port
                .device_lease()
                .expect("an attached port holds its lease");
            let header =
                PacketMempool::header(arena, &registration, device, c"kestrike-hdr", budget);
            let count = dataplane.descriptors;
            let name = c"kestrike-pay";
            let payload = PacketMempool::payload(arena, &registration, device, name, count, budget);
            let receive =
                PacketMempool::receive(view, &registration, device, c"kestrike-rx", budget);
            let pools = [header, payload, receive];
            let pools = pools.map(|pool| &*Box::leak(Box::new(pool.expect("a packet pool"))));
            let started = start_port(&mut port, pools[2], &registration, &host, &mappings);
            eprintln!("startup report:\n{}", started.expect("the port starts"));
            Raised {
                registration,
                port,
                view,
                pools,
            }
        },
        |at, _| match at {
            // The driver's stop may return a heap page. The free 2 MiB hugepage count must match the post-stop baseline through both the refused undo and the refused release.
            At::Proven => second.set(Some(free_pages())),
            At::Held => {
                let second = second.get().expect("the proven stop read the second count");
                let third = free_pages();
                assert!(
                    second < first,
                    "{second} free where the stop proved, {first} before the arena"
                );
                assert_eq!(third, second, "the held client gave a hugepage back");
                eprintln!("hugepages unchanged while held: {third} free, {first} before the arena");
            }
        },
    );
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
        contained_behind_a_stalled_stop(
            &controller,
            config_tests::config(),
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
                let mut registration = registration_tests::ready(env, arena);
                let lease = registration.device_attached();
                let device = lease.device();
                let function = Function::file_backed(function.path()).unwrap();
                // The detached port uses the dangling pointer only as a receive-pool marker to trigger the started-port stop path on drop.
                let receive = Some(NonNull::dangling());
                let port =
                    EnaPort::detached(function, receive, registration.id(), false, supervisor);
                let port = port.leased(lease);
                let (header, receive) = (PoolKind::PacketHeader, PoolKind::PacketReceive);
                // SAFETY: `arena` is the one the bind closure just made, so every buffer of both kinds is free and no reference into their bytes is live. `contained_behind_a_stalled_stop` reads the pools until its burst ends, and its refused release leaves the arena mapped after that.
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
                // SAFETY: The arena stays mapped while the burst reads the payload pool's state.
                let payload = unsafe { mock::payload_pool_over(arena, dataplane.descriptors) };
                let pools = [header, payload, receive].map(|mock| {
                    let served = mock.state.role() == Role::Payload;
                    assert!(served || mock.state.pool().claim_served());
                    &*Box::leak(Box::new(PacketMempool::mocked(mock.mp, mock.state, device)))
                });
                Raised {
                    registration,
                    port,
                    view,
                    pools,
                }
            },
            |at, (_, function)| {
                if let At::Held = at {
                    assert_eq!(function.command(), PROBED & !BUS_MASTER);
                    checked.send(()).unwrap();
                }
            },
        );
        drop(controller);
        let (request, checked, further) = played.join().unwrap();
        assert_eq!(request, format!("contain {ENDPOINT}\n"));
        assert_eq!(further, "", "the controller took one request");
        assert!(checked, "the controller answered after the held checks");
    });
}
