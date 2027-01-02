use std::ffi::CString;
use std::sync::{Barrier, Mutex};
use std::task::Poll;
use std::thread;
use std::time::Instant;

use super::*;
use crate::host::plan::Hosted;
use crate::host::several::{Lends, Ported, Ports, Serial, ported};
use crate::native::bringup::{OwnerPorts, PortOf, PortRefused, Raised, Shared, Why};
use crate::native::mock::{Far, MockPort};
use crate::native::registration::DeviceStopped;
use crate::net::{Outgoing, PacketLease, Payload, PeerId, Received};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::{BootClock, PacketLayout};

const OWN_UP: [Stage; 8] = [
    Stage::PortAttach,
    Stage::View,
    Stage::HeaderPool,
    Stage::PayloadPool,
    Stage::ReceivePool,
    Stage::PortStart,
    Stage::Stations,
    Stage::Wire,
];
const OWN_DOWN: [ReleaseStage; 5] = [
    ReleaseStage::PortBack,
    ReleaseStage::PortStop,
    ReleaseStage::ReceivePool,
    ReleaseStage::HeaderPool,
    ReleaseStage::PayloadPool,
];

pub(crate) fn record(slot: u8, owner: u8) -> Mappings {
    let mut record = mappings(false);
    let binding = record.eni.as_mut().unwrap();
    let eni = &mut binding.eni;
    eni.bdf = format!("0000:{slot:02x}:0{owner}.0");
    eni.mac = [0x0a, 0x11, 0x22, 0x33, slot, owner];
    eni.ipv4 = Ipv4Addr::new(10, 0, 1, 5 + owner);
    binding.net.addresses = vec![format!("{}/24", eni.ipv4)];
    record
}

type Act = (usize, Step);

#[derive(Clone, Copy, Default)]
struct Told {
    fail: Option<Stage>,
    plant: Option<Plant>,
    deaf: bool,
    lcore: bool,
}

pub(crate) struct Rigged<'e> {
    shared: Shared<'e>,
    records: &'e [Mappings],
    config: DataplaneConfig<'e>,
    told: [Mutex<Told>; 2],
    acts: Arc<Mutex<Vec<Act>>>,
    pause: Arc<dyn Fn(Act) + Send + Sync>,
    contained: Arc<Recorder>,
    calls: Option<Calls<'e>>,
}

pub(crate) type Calls<'e> = &'e (dyn Fn(usize, &StartupReport, PacketLayout) -> Far + Sync);

impl<'e> Rigged<'e> {
    fn new(env: &'e Registrations, records: &'e [Mappings]) -> Self {
        let contained = Arc::new(Recorder::new());
        Self {
            shared: Shared {
                registrations: env,
                probe: "",
                supervisor: contained.clone(),
                lines: None,
            },
            records,
            config: config(),
            told: Default::default(),
            acts: Arc::default(),
            pause: Arc::new(|_| {}),
            contained,
            calls: None,
        }
    }

    fn tell(&self, owner: usize, told: Told) {
        *self.told[owner].lock().unwrap() = told;
    }

    fn acts_of(&self, owner: usize) -> Vec<Step> {
        let acts = self.acts.lock().unwrap();
        let own = acts.iter().filter(|(by, _)| *by == owner);
        own.map(|(_, step)| *step).collect()
    }
}

pub(crate) struct Up<'e, 't> {
    owner: usize,
    raised: Raised<'e, 't, Scripted>,
    wire: Rc<RefCell<MockPort>>,
}

impl<'e> Ports<TestPlatform> for Rigged<'e> {
    type Up<'t> = Up<'e, 't>;
    type Refusal = PortRefused;

    fn up<'t>(
        &self,
        owner: usize,
        arena: &'t BufferArena<TestPlatform>,
        registration: &mut ArenaRegistration<'t>,
        budget: &mut EngineBudget,
    ) -> Result<Up<'e, 't>, PortRefused> {
        let told = *self.told[owner].lock().unwrap();
        let Process { script, stages, .. } = Process::new();
        script.fail.set(told.fail);
        script.plant.set(told.plant);
        script.card.resets.set(!told.deaf);
        script.lcore.set(told.lcore);
        script
            .sized
            .set(Some((self.config.receive, self.config.reserve)));
        let DataplaneConfig {
            descriptors,
            batch,
            recovery,
            ..
        } = self.config;
        script.lending.set(Some((descriptors, batch, recovery)));
        let wire = Rc::new(RefCell::new(MockPort::open()));
        *script.wire.borrow_mut() = Some(Rc::clone(&wire));
        let (acts, pause) = (Arc::clone(&self.acts), Arc::clone(&self.pause));
        *script.watch.borrow_mut() = Some(Box::new(move |step| {
            acts.lock().unwrap().push((owner, step));
            pause((owner, step));
        }));
        let of = PortOf {
            config: self.config,
            mappings: &self.records[owner],
        };
        let raised = Raised::raise(stages, owner, of, &self.shared, arena, registration, budget)?;
        Ok(Up {
            owner,
            raised,
            wire,
        })
    }

    fn down<'t>(&self, _: usize, up: Up<'e, 't>, registration: &mut ArenaRegistration<'t>) -> bool {
        up.raised.lower(registration).0
    }
}

impl<'e> Lends<'e, TestPlatform> for Rigged<'e> {
    fn lend<'t, X, R>(
        &self,
        up: &mut Up<'e, 't>,
        places: (&BufferArena<TestPlatform>, &ArenaRegistration<'t>),
        budget: &mut EngineBudget,
        beside: &mut X,
        body: impl for<'b> FnOnce(
            Dataplane<'b, 'e, TestPlatform>,
            &'b mut X,
        ) -> (Option<Returned<'b, 'e>>, R),
    ) -> Result<R, PortRefused> {
        let Up {
            owner,
            raised,
            wire,
        } = up;
        raised.lend(places, budget, beside, |dataplane, beside| {
            if let Some(calls) = self.calls {
                let far = calls(*owner, &dataplane.startup, dataplane.view.layout());
                wire.borrow_mut().far = Some(far);
            }
            body(dataplane, beside)
        })
    }
}

impl Rigged<'_> {
    pub(crate) fn deafen(&self, owner: usize) {
        let deaf = true;
        self.tell(
            owner,
            Told {
                deaf,
                ..Told::default()
            },
        );
    }
}

pub(crate) fn cards<'e>(
    env: &'e Registrations,
    records: &'e [Mappings],
    config: DataplaneConfig<'e>,
    calls: Option<Calls<'e>>,
) -> Rigged<'e> {
    Rigged {
        config,
        calls,
        ..Rigged::new(env, records)
    }
}

pub(crate) fn registered<'a>(
    env: &'a Registrations,
    arena: &'a BufferArena<TestPlatform>,
) -> ArenaRegistration<'a> {
    arena.backing().base().as_ptr().expose_provenance();
    let hold = arena.hold_registration();
    let policy = config().dma;
    let made = ArenaRegistration::register_with(env, hold, policy, Box::new(Fake::iommu()));
    let mut registration = made.unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    registration
}

fn arena_of(pools: &[PoolSpec]) -> BufferArena<TestPlatform> {
    let config = BufferConfig {
        pools,
        ..config().arena
    };
    let validated = config.validate().unwrap();
    let mut budget = EngineBudget::unlimited();
    BufferArena::initialize(&validated, TestPlatform::heap(4096), &mut budget).unwrap()
}

fn exchanged(
    record: &Mappings,
    dataplane: &mut Dataplane<'_, '_, TestPlatform>,
    wire: &Rc<RefCell<MockPort>>,
    word: &str,
) {
    let (local, peers) = stations(record, config().port, config().peers).unwrap();
    let (frame, meta) = mock::inbound(&local, &peers[0], word.as_bytes());
    let headroom = spdk_sys::RTE_PKTMBUF_HEADROOM as u16;
    let receive = dataplane.pools[2].ops();
    let arrived = mock::arrive_on(receive, dataplane.view.layout(), &frame, meta, headroom);
    wire.borrow_mut().arriving.push(arrived);
    let mut leases: [Option<PacketLease<'_>>; 1] = [None];
    let mut read = [Received::default(); 1];
    let transport = &mut dataplane.transport;
    assert_eq!(
        transport.receive(dataplane.view, &mut leases, &mut read),
        Ok(1)
    );
    assert_eq!(leases[0].as_ref().unwrap().bytes(), word.as_bytes());

    let header = [0x22; 32];
    let answer = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [Payload::Inline(word.as_bytes()), Payload::EMPTY],
    };
    assert_eq!(transport.send(&[answer]), Ok(1));
    let sent = wire.borrow_mut().take_accepted();
    let sent = mock::chain_bytes(sent[0]);
    wire.borrow_mut().complete();
    assert_eq!(
        sent[..6],
        peers[0].mac,
        "the frame goes to the peer's next hop"
    );
    assert_eq!(
        sent[6..12],
        local.mac,
        "the frame leaves by the owner's own card"
    );
    assert!(sent.ends_with(word.as_bytes()));
}

fn expected(up: &[Stage], down: &[ReleaseStage]) -> Vec<Step> {
    let ups = up.iter().map(|stage| Step::Up(*stage));
    ups.chain(down.iter().map(|stage| Step::Down(*stage)))
        .collect()
}

fn whole() -> Vec<Step> {
    expected(&[&OWN_UP[..], &[Stage::Burst]].concat(), &OWN_DOWN)
}

type Outcome = Result<Ported<()>, PortRefused>;

fn tenure<'t>(
    rigged: &Rigged<'_>,
    serial: &Serial,
    owner: usize,
    arena: &'t BufferArena<TestPlatform>,
    registration: &mut ArenaRegistration<'t>,
    serve: impl FnOnce(&mut dyn FnMut(&str)),
) -> Outcome {
    let mut budget = EngineBudget::unlimited();
    let record = &rigged.records[owner];
    ported(
        rigged,
        owner,
        arena,
        registration,
        &mut budget,
        serial,
        |up: &mut Up<'_, 't>, registration, budget| {
            let wire = Rc::clone(&up.wire);
            let lent = up.raised.lend(
                (arena, registration),
                budget,
                &mut (),
                |mut dataplane, ()| {
                    serve(&mut |word| exchanged(record, &mut dataplane, &wire, word));
                    (Some(Returned::Transport(dataplane.transport)), ())
                },
            );
            lent.expect("a raised port lends its transport");
        },
    )
}

const PROVEN: Ported<()> = Ported {
    served: Some(()),
    proven: true,
};

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn two_ports_of_one_environment_each_serve_a_datagram_each_way_and_stop_in_either_order() {
    for (slot, first) in [(0x60, 0), (0x61, 1)] {
        let env = Environment::detached();
        let records = [record(slot, 0), record(slot, 1)];
        let rigged = Rigged::new(env.registrations(), &records);
        let (serial, both, ended) = (Serial::default(), Barrier::new(2), Barrier::new(2));
        thread::scope(|scope| {
            for owner in 0..2 {
                let (rigged, serial, both, ended) = (&rigged, &serial, &both, &ended);
                scope.spawn(move || {
                    let arena = new_arena_of_config();
                    let mut registration = registered(rigged.shared.registrations, &arena);
                    let ran = tenure(rigged, serial, owner, &arena, &mut registration, |serve| {
                        serve(&format!("owner {owner} beside its neighbour"));
                        both.wait();
                        if owner != first {
                            ended.wait();
                            serve(&format!("owner {owner} behind its neighbour's stop"));
                        }
                    });
                    if owner == first {
                        ended.wait();
                    }
                    assert_eq!(ran, Ok(PROVEN), "owner {owner}");
                    assert_eq!(registration.devices(), 0);
                    registration
                        .unregister(&watchdog())
                        .expect("the undo of an owner's own map");
                    assert!(matches!(arena.release(), Ok(Released::Complete)));
                });
            }
        });
        for owner in 0..2 {
            assert_eq!(rigged.acts_of(owner), whole(), "owner {owner}: no close");
        }
        assert_eq!(rigged.contained.requests(), 0);
        assert_eq!(env.registrations().lost_port(), None);
    }
}

/// Composes as the owner program does, over the transport that `owner`'s port lends, and gives the first count that the
/// composition's reader has read of it. The port's card has counted 100 + `owner` packets past its bandwidth allowance.
fn counted<'t>(
    rigged: &Rigged<'_>,
    serial: &Serial,
    owner: usize,
    arena: &'t BufferArena<TestPlatform>,
    registration: &mut ArenaRegistration<'t>,
    beside: &Barrier,
) -> Option<u64> {
    let mut budget = EngineBudget::unlimited();
    let ran = ported(
        rigged,
        owner,
        arena,
        registration,
        &mut budget,
        serial,
        |up: &mut Up<'_, 't>, registration, budget| {
            up.wire.borrow_mut().egress = Some(Arc::new(move || Some(100 + owner as u64)));
            let places = (arena, &*registration);
            let lent = up
                .raised
                .lend(places, budget, &mut (), |mut dataplane, ()| {
                    let hosted = Hosted::read_at_once(
                        ScriptedClock::trusted(),
                        TestPlatform::heap(4096),
                        Box::new(BootClock::default()),
                        *dataplane.budget,
                    );
                    let (hosted, reader) = hosted.rereading(&mut dataplane.transport);
                    let reads = thread::spawn(move || reader.run(|| Ok(())));
                    beside.wait();
                    let until = Instant::now() + Duration::from_secs(20);
                    let count = loop {
                        match dataplane.transport.egress_exceeded() {
                            Poll::Ready(count) => break count,
                            Poll::Pending if Instant::now() < until => thread::yield_now(),
                            Poll::Pending => break None,
                        }
                    };
                    beside.wait();
                    drop(hosted);
                    let returned = Returned::Transport(dataplane.transport);
                    (Some(returned), (count, reads))
                });
            let (count, reads) = lent.expect("a raised port lends its transport");
            reads
                .join()
                .expect("the reader ends with its composition and its transport");
            count
        },
    );
    ran.expect("the port comes up").served.flatten()
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_owner_s_reader_reads_the_allowance_count_of_its_own_port_beside_its_neighbour() {
    let env = Environment::detached();
    let records = [record(0x6b, 0), record(0x6b, 1)];
    let rigged = Rigged::new(env.registrations(), &records);
    let (serial, beside) = (Serial::default(), Barrier::new(2));
    let read = thread::scope(|scope| {
        let owners = [0, 1].map(|owner: usize| {
            let (rigged, serial, beside) = (&rigged, &serial, &beside);
            scope.spawn(move || {
                let arena = new_arena_of_config();
                let mut registration = registered(rigged.shared.registrations, &arena);
                counted(rigged, serial, owner, &arena, &mut registration, beside)
            })
        });
        owners.map(|owner| owner.join().expect("the owner's thread"))
    });
    assert_eq!(read, [Some(100), Some(101)]);
}

fn new_arena_of_config() -> BufferArena<TestPlatform> {
    arena_of(&POOLS)
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_ladder_of_one_owner_and_the_port_of_an_owner_of_several_take_the_same_steps_in_one_order() {
    let mut process = Process::new();
    let (ended, log) = process.served(None, None);
    ended.release.expect("the release ran to its end");
    let own = whole();
    let shared: Vec<Step> = log.into_iter().filter(|step| own.contains(step)).collect();
    assert_eq!(shared, own);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn no_step_of_a_neighbour_s_port_runs_inside_a_start_or_a_stop_and_an_owner_attaches_beside_a_serving_one()
 {
    let env = Environment::detached();
    let records = [record(0x62, 0), record(0x62, 1)];
    let mut rigged = Rigged::new(env.registrations(), &records);
    let waits: Arc<[AtomicBool; 2]> = Arc::default();
    let inside: Arc<[AtomicBool; 2]> = Arc::default();
    let (near, within) = (Arc::clone(&waits), Arc::clone(&inside));
    rigged.pause = Arc::new(move |act| {
        let held = [
            (0, Step::Up(Stage::PortStart)),
            (0, Step::Down(ReleaseStage::PortStop)),
        ];
        let Some(at) = held.iter().position(|held| *held == act) else {
            return;
        };
        within[at].store(true, Ordering::Release);
        while !near[at].load(Ordering::Acquire) {
            thread::yield_now();
        }
        thread::sleep(Duration::from_millis(100));
    });
    let (serial, serving, served) = (Serial::default(), Barrier::new(2), Barrier::new(2));
    let near = |at: usize| {
        while !inside[at].load(Ordering::Acquire) {
            thread::yield_now();
        }
        waits[at].store(true, Ordering::Release);
    };
    thread::scope(|scope| {
        let (rigged, serial, near) = (&rigged, &serial, &near);
        let (serving, served) = (&serving, &served);
        scope.spawn(move || {
            let arena = new_arena_of_config();
            let mut registration = registered(rigged.shared.registrations, &arena);
            let ran = tenure(rigged, serial, 0, &arena, &mut registration, |serve| {
                serving.wait();
                serve("owner 0 beside its neighbour's attach");
                served.wait();
            });
            assert_eq!(ran, Ok(PROVEN));
        });
        scope.spawn(move || {
            let arena = new_arena_of_config();
            let mut registration = registered(rigged.shared.registrations, &arena);
            near(0);
            let ran = tenure(rigged, serial, 1, &arena, &mut registration, |serve| {
                serving.wait();
                serve("owner 1 beside its neighbour");
                served.wait();
                near(1);
            });
            assert_eq!(ran, Ok(PROVEN));
            let ran = tenure(rigged, serial, 1, &arena, &mut registration, |serve| {
                serve("owner 1 behind its next attach");
            });
            assert_eq!(ran, Ok(PROVEN));
        });
    });
    let locked = |step: &Step| {
        !matches!(
            step,
            Step::Up(Stage::Wire | Stage::Burst) | Step::Down(ReleaseStage::PortBack)
        )
    };
    let acts = rigged.acts.lock().unwrap();
    let runs = acts.iter().filter(|(_, step)| locked(step));
    let mut spans: Vec<usize> = runs.map(|(owner, _)| *owner).collect();
    spans.dedup();
    assert_eq!(
        spans,
        [0, 1, 0, 1],
        "each start and each stop is one span: {acts:?}"
    );
}

struct Ends<'o>(&'o AtomicBool);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn alone(owner: usize) -> Outcome {
    Err(PortRefused {
        owner,
        pool: None,
        why: Why::Owner,
        kept: None,
    })
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_start_of_port_1_gives_its_own_pools_and_proof_back_and_leaves_port_0_serving() {
    let env = Environment::detached();
    let records = [record(0x63, 0), record(0x63, 1)];
    let rigged = Rigged::new(env.registrations(), &records);
    let (serial, serving, over) = (Serial::default(), Barrier::new(2), AtomicBool::new(false));
    let receive = CString::new("kestrike-rx.1").unwrap();
    let header = CString::new("kestrike-hdr.1").unwrap();
    let payload = CString::new("kestrike-pay.1").unwrap();
    let port = |error| StartError::PortStart(DataplaneError::Port(error));
    let failures = [
        (
            Stage::View,
            Some(&receive),
            StartError::View(PacketPoolError::Reserve),
            0,
        ),
        (
            Stage::HeaderPool,
            Some(&header),
            StartError::HeaderPool(MempoolError::Native(libc::ENOMEM)),
            0,
        ),
        (
            Stage::PayloadPool,
            Some(&payload),
            StartError::PayloadPool(MempoolError::Count),
            1,
        ),
        (
            Stage::ReceivePool,
            Some(&receive),
            StartError::ReceivePool(MempoolError::Kind),
            2,
        ),
        (Stage::PortStart, None, port(PortError::NotReady), 3),
        (
            Stage::Stations,
            None,
            StartError::Stations(DataplaneError::Peer(Ipv4Addr::UNSPECIFIED)),
            3,
        ),
    ];
    thread::scope(|scope| {
        let (rigged, serial, serving, over) = (&rigged, &serial, &serving, &over);
        let neighbour = scope.spawn(move || {
            let arena = new_arena_of_config();
            let mut registration = registered(rigged.shared.registrations, &arena);
            tenure(rigged, serial, 0, &arena, &mut registration, |serve| {
                serving.wait();
                while !over.load(Ordering::Acquire) {
                    serve("owner 0 beside a failing neighbour");
                    thread::sleep(Duration::from_millis(1));
                }
            })
        });
        let arena = new_arena_of_config();
        let mut registration = registered(rigged.shared.registrations, &arena);
        serving.wait();
        let ends = Ends(over);
        for (stage, pool, error, made) in failures {
            rigged.acts.lock().unwrap().retain(|(owner, _)| *owner == 0);
            let fail = Some(stage);
            rigged.tell(
                1,
                Told {
                    fail,
                    ..Told::default()
                },
            );
            let mut budget = EngineBudget::unlimited();
            let refused = rigged.up(1, &arena, &mut registration, &mut budget).err();
            let expected_refusal = PortRefused {
                owner: 1,
                pool: pool.cloned(),
                why: Why::Step(Box::new(error)),
                kept: None,
            };
            assert_eq!(refused, Some(expected_refusal), "{stage:?}");
            assert_eq!((registration.devices(), budget.used()), (0, 0), "{stage:?}");
            let ups = 1 + OWN_UP.iter().position(|up| *up == stage).unwrap();
            let given = match made {
                0 => &[][..],
                1 => &[ReleaseStage::HeaderPool],
                2 => &[ReleaseStage::HeaderPool, ReleaseStage::PayloadPool],
                _ => &OWN_DOWN[2..],
            };
            let down = [&[ReleaseStage::PortStop], given].concat();
            assert_eq!(
                rigged.acts_of(1),
                expected(&OWN_UP[..ups], &down),
                "{stage:?}"
            );
        }
        rigged.tell(1, Told::default());
        let again = tenure(rigged, serial, 1, &arena, &mut registration, |serve| {
            serve("owner 1 over the arena of its failed starts");
        });
        assert_eq!(again, Ok(PROVEN));
        drop(ends);
        assert_eq!(neighbour.join().unwrap(), Ok(PROVEN));
    });
    assert_eq!(rigged.contained.requests(), 0);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_pool_that_finds_its_owner_s_arena_too_small_refuses_by_its_name_and_gives_the_port_back() {
    let env = Environment::detached();
    let records = [record(0x64, 0), record(0x64, 1)];
    let mut rigged = Rigged::new(env.registrations(), &records);
    (rigged.config.receive, rigged.config.reserve) = (2, 2);
    let sized = |kind: PoolKind, count: u32| {
        let mut pools = POOLS.to_vec();
        pools.retain(|spec| spec.kind != kind || count > 0);
        for spec in pools.iter_mut().filter(|spec| spec.kind == kind) {
            spec.count = count;
        }
        arena_of(&pools)
    };
    let rows = [
        (
            PoolKind::PacketReceive,
            2,
            3,
            "kestrike-rx.1",
            "View(Reserve)",
        ),
        (
            PoolKind::PacketHeader,
            0,
            8,
            "kestrike-hdr.1",
            "HeaderPool(Kind)",
        ),
    ];
    for (kind, short, enough, pool, named) in rows {
        let arena = sized(kind, short);
        let mut registration = registered(env.registrations(), &arena);
        let mut budget = EngineBudget::unlimited();
        let refused = rigged.up(1, &arena, &mut registration, &mut budget).err();
        let refused = refused
            .expect("an arena that holds too few buffers")
            .to_string();
        let line = format!("the port of owner 1 is refused: Step({named}); its pool {pool}");
        assert_eq!(refused, line);
        assert_eq!((registration.devices(), budget.used()), (0, 0));

        let arena = sized(kind, enough);
        let mut registration = registered(env.registrations(), &arena);
        let up = rigged.up(1, &arena, &mut registration, &mut budget);
        let up = up.unwrap_or_else(|refused| panic!("{pool} of {enough}: {refused}"));
        assert!(rigged.down(1, up, &mut registration));
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_body_that_unwinds_leaves_its_port_stopped_its_proof_given_and_its_owner_free_to_start_again() {
    let env = Environment::detached();
    let records = [record(0x65, 0), record(0x65, 1)];
    let rigged = Rigged::new(env.registrations(), &records);
    let serial = Serial::default();
    let arena = new_arena_of_config();
    let mut registration = registered(env.registrations(), &arena);
    let struck = tenure(&rigged, &serial, 0, &arena, &mut registration, |serve| {
        serve("owner 0 ahead of its panic");
        panic!("planted in a turn over the port");
    });
    let unwound = Ported {
        served: None,
        proven: true,
    };
    assert_eq!(struck, Ok(unwound));
    assert_eq!(
        registration.devices(),
        0,
        "the unwound port's proof reached its registration"
    );
    let again = tenure(&rigged, &serial, 0, &arena, &mut registration, |serve| {
        serve("owner 0 behind its panic");
    });
    assert_eq!(again, Ok(PROVEN));
    assert_eq!(rigged.contained.requests(), 0);
    assert_eq!(env.registrations().lost_port(), None);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_body_that_hands_no_port_back_ends_on_the_proof_that_the_dropped_port_left_or_on_none() {
    for (slot, deaf) in [(0x6a, false), (0x6b, true)] {
        let env = Environment::detached();
        let records = [record(slot, 0), record(slot, 1)];
        let rigged = Rigged::new(env.registrations(), &records);
        rigged.tell(
            0,
            Told {
                deaf,
                ..Told::default()
            },
        );
        let serial = Serial::default();
        let arena = new_arena_of_config();
        let mut registration = registered(env.registrations(), &arena);
        let mut budget = EngineBudget::unlimited();
        let ran = ported(
            &rigged,
            0,
            &arena,
            &mut registration,
            &mut budget,
            &serial,
            |up: &mut Up<'_, '_>, registration, budget| {
                let mut lend = || {
                    let places = (&arena, &*registration);
                    up.raised.lend(places, budget, &mut (), |dataplane, ()| {
                        drop(dataplane.transport);
                        (None, ())
                    })
                };
                (lend(), lend().map_err(|refused| refused.why))
            },
        );
        let served = Some((Ok(()), Err(Why::Down)));
        let proven = !deaf;
        assert_eq!(ran, Ok(Ported { served, proven }), "deaf: {deaf}");
        assert_eq!(
            (
                registration.devices(),
                env.registrations().lost_port().is_some()
            ),
            (u32::from(deaf), deaf),
            "a port that showed no reset stays counted"
        );
        std::mem::forget(registration);
    }
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn behind_a_lost_port_no_port_attaches_and_the_neighbour_s_own_stop_still_proves() {
    let kept = Kept::default();
    let lines = Handoff::over(kept.clone(), "lost-owner-port", 16, 4096).unwrap();
    let env = Environment::detached();
    let records = [record(0x66, 0), record(0x66, 1)];
    let mut rigged = Rigged::new(env.registrations(), &records);
    rigged.shared.lines = Some(&lines);
    let serial = Serial::default();
    let arenas = [new_arena_of_config(), new_arena_of_config()];
    let [mut lost, mut own] = [0, 1].map(|at: usize| registered(env.registrations(), &arenas[at]));
    let deaf = true;
    rigged.tell(
        0,
        Told {
            deaf,
            ..Told::default()
        },
    );
    let mut budget = EngineBudget::unlimited();
    let beside = rigged.up(1, &arenas[1], &mut own, &mut budget).ok();
    let beside = beside.expect("a port beside one that is not lost yet");

    let ran = tenure(&rigged, &serial, 0, &arenas[0], &mut lost, |serve| {
        serve("owner 0 ahead of a stop that shows no reset");
    });
    let unproven = Ported {
        served: Some(()),
        proven: false,
    };
    assert_eq!(ran, Ok(unproven));
    let address = records[0].eni.as_ref().unwrap().eni.bdf.clone();
    assert_eq!(env.registrations().lost_port(), Some(address.as_str()));
    assert_eq!((lost.devices(), rigged.contained.requests()), (1, 1));
    let down = [ReleaseStage::PortBack, ReleaseStage::PortStop];
    let ups = [&OWN_UP[..], &[Stage::Burst]].concat();
    assert_eq!(
        rigged.acts_of(0),
        expected(&ups, &down),
        "no pool goes back"
    );

    assert!(rigged.down(1, beside, &mut own), "a stop is no start");
    assert_eq!(own.devices(), 0);
    let next = rigged.up(1, &arenas[1], &mut own, &mut budget).err();
    let Some(PortRefused {
        why: Why::Step(error),
        owner: 1,
        ..
    }) = &next
    else {
        panic!("the next start is refused at a step: {next:?}");
    };
    let StartError::PortAttach(DataplaneError::Port(PortError::LostPort(by))) = **error else {
        panic!("the next start is refused by the lost port's address: {next:?}");
    };
    assert_eq!((by, own.devices()), (address.as_str(), 0));
    drop(rigged);
    assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0));
    let line = kept.text();
    let act = "; this process keeps the memory that the function can write: the host's IOMMU contains the function, so end the process\n";
    assert!(
        line.starts_with(&format!("no stop is shown of the function at {address}: "))
            && line.ends_with(act),
        "the arena is registered behind an IOMMU: {line}"
    );
}

#[test]
fn an_owner_that_the_ports_do_not_name_is_refused_with_no_step() {
    let env = Environment::detached();
    let supervisor = Arc::new(crate::native::Asked::default());
    let said = |line: String| panic!("{line}");
    let ports = OwnerPorts::new(env.registrations(), "", Vec::new(), supervisor, None, &said);
    let arena = new_arena_of_config();
    let mut registration = registered(env.registrations(), &arena);
    let mut budget = EngineBudget::unlimited();
    for owner in [0, 7, 300] {
        let up = Ports::<TestPlatform>::up(&ports, owner, &arena, &mut registration, &mut budget);
        assert_eq!(
            up.map(drop).map_err(Err::<Ported<()>, _>),
            Err(alone(owner))
        );
    }
}

#[cfg_attr(miri, ignore = "the case initializes the native environment")]
#[test]
fn each_owner_s_thread_holds_an_lcore_of_its_own_and_keeps_its_processor_until_its_port_is_down() {
    const ID: &str = "native::bringup_tests::owner_ports::each_owner_s_thread_holds_an_lcore_of_its_own_and_keeps_its_processor_until_its_port_is_down";
    crate::exact_child::run(ID, Duration::from_secs(120), || {
        native_environment();
        let permitted = processors();
        let own = [permitted[0], *permitted.last().unwrap()];
        let env = Environment::detached();
        let records = [record(0x67, 0), record(0x67, 1)];
        let rigged = Rigged::new(env.registrations(), &records);
        let lcore = true;
        (0..2).for_each(|owner| {
            rigged.tell(
                owner,
                Told {
                    lcore,
                    ..Told::default()
                },
            )
        });
        let (serial, both) = (Serial::default(), Barrier::new(2));
        let held = thread::scope(|scope| {
            let threads = [0, 1].map(|owner| {
                let (rigged, serial, both) = (&rigged, &serial, &both);
                scope.spawn(move || {
                    pinned(own[owner]);
                    let arena = new_arena_of_config();
                    let mut registration = registered(rigged.shared.registrations, &arena);
                    let mut held = (0, Vec::new());
                    let ran = tenure(rigged, serial, owner, &arena, &mut registration, |_| {
                        held = (lcore_id(), processors());
                        both.wait();
                    });
                    assert_eq!(ran, Ok(PROVEN));
                    assert_eq!(
                        lcore_id(),
                        u32::MAX,
                        "the stopped port's thread holds no lcore"
                    );
                    assert_eq!(processors(), [own[owner]]);
                    held
                })
            });
            threads.map(|thread| thread.join().unwrap())
        });
        let [(first, on), (second, beside)] = held;
        assert!(first < spdk_sys::RTE_MAX_LCORE && second < spdk_sys::RTE_MAX_LCORE);
        assert_ne!(first, second);
        assert_eq!([on, beside], own.map(|processor| vec![processor]));
    });
}

fn native_environment() {
    let mut opts = spdk_sys::spdk_env_opts {
        opts_size: size_of::<spdk_sys::spdk_env_opts>(),
        ..Default::default()
    };
    // SAFETY: `opts` is a sized options structure and its name is a static C string.
    let started = unsafe {
        spdk_sys::spdk_env_opts_init(&mut opts);
        opts.name = c"kestrike-owner-ports".as_ptr();
        opts.no_pci = true;
        opts.no_huge = true;
        opts.mem_size = 64;
        opts.shm_id = -1;
        spdk_sys::spdk_env_init(&opts)
    };
    assert_eq!(started, 0);
}

#[cfg_attr(miri, ignore = "starts a native environment in a child")]
#[test]
fn an_unwind_ahead_of_the_driver_s_start_gives_the_thread_s_lcore_back_and_one_behind_it_keeps_the_lcore_with_the_port_s_lease_counted()
 {
    const ID: &str = "native::bringup_tests::owner_ports::an_unwind_ahead_of_the_driver_s_start_gives_the_thread_s_lcore_back_and_one_behind_it_keeps_the_lcore_with_the_port_s_lease_counted";
    crate::exact_child::run(ID, Duration::from_secs(120), || {
        native_environment();
        let env = Environment::detached();
        let records = [record(0x67, 0), record(0x67, 1)];
        let rigged = Rigged::new(env.registrations(), &records);
        let struck = |stage: Stage| {
            let plant = Some(Plant::Strikes(stage));
            rigged.tell(
                0,
                Told {
                    lcore: true,
                    plant,
                    ..Told::default()
                },
            );
            thread::scope(|scope| {
                let rigged = &rigged;
                let thread = scope.spawn(move || {
                    let arena = new_arena_of_config();
                    let mut registration = registered(rigged.shared.registrations, &arena);
                    let mut budget = EngineBudget::unlimited();
                    let up = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let up = Ports::<TestPlatform>::up(
                            rigged,
                            0,
                            &arena,
                            &mut registration,
                            &mut budget,
                        );
                        up.map(drop)
                    }));
                    assert!(up.is_err(), "{stage:?}: the planted stage unwinds");
                    (lcore_id(), registration.devices())
                });
                thread.join().unwrap()
            })
        };
        assert_eq!(
            struck(Stage::PortAttach),
            (u32::MAX, 0),
            "an unwind of the attach leaves its thread no lcore and its registration no device, so the owner starts again and takes one slot"
        );
        let (kept, devices) = struck(Stage::PortStart);
        assert!(
            kept < spdk_sys::RTE_MAX_LCORE && devices == 1,
            "behind the driver's start the thread keeps its lcore, and the port's lease stays counted, which ends the owner held: lcore {kept}, {devices} devices"
        );
        let again = struck(Stage::PortAttach);
        assert_eq!(
            again,
            (u32::MAX, 0),
            "a later unwind of an attach gives its slot back as the first did"
        );
    });
}

fn lcore_id() -> u32 {
    // SAFETY: reads this thread's lcore identity.
    unsafe { spdk_sys::spdk_sys_rte_lcore_id() }
}

fn processors() -> Vec<usize> {
    // SAFETY: the set is plain data that the call fills for the calling thread.
    let set = unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        assert_eq!(libc::sched_getaffinity(0, size_of_val(&set), &mut set), 0);
        set
    };
    let within = 0..libc::CPU_SETSIZE as usize;
    // SAFETY: every index lies inside the set.
    within
        .filter(|cpu| unsafe { libc::CPU_ISSET(*cpu, &set) })
        .collect()
}

fn pinned(processor: usize) {
    // SAFETY: the set is plain data, and the index lies inside it.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(processor, &mut set);
        assert_eq!(libc::sched_setaffinity(0, size_of_val(&set), &set), 0);
    }
}

#[test]
fn a_port_dropped_behind_its_stop_leaves_its_proof_once_and_a_lost_one_leaves_none() {
    for deaf in [false, true] {
        let env = Environment::detached();
        let arena = new_arena_of_config();
        let mut registration = registered(env.registrations(), &arena);
        let dir = Dir::new(PROBED, Some(true));
        let card = Rc::new(Card::default());
        card.resets.set(!deaf);
        let supervisor: Arc<dyn Supervisor> = Arc::new(Recorder::new());
        let function = Function::file_backed(&dir.0).unwrap();
        let receive = Some(std::ptr::NonNull::dangling());
        let port = EnaPort::detached(function, receive, registration.id(), false, supervisor);
        let mut port = port.leased(registration.device_attached()).device(card);
        let left: Rc<Cell<Option<DeviceStopped>>> = Rc::default();
        port.leave_proof_in(Rc::clone(&left));
        drop(port);
        let proof = left.take();
        assert_eq!(proof.is_none(), deaf);
        if let Some(proof) = proof {
            registration.device_stopped(proof).unwrap();
        }
        assert_eq!(registration.devices(), u32::from(deaf));
    }
}

fn ended_beside_a_lost_port(slot: u8, asked: bool) -> Vec<(usize, bool)> {
    let env: &'static Environment = Box::leak(Box::new(Environment::detached()));
    let records: &'static [Mappings] = Box::leak(Box::new([record(slot, 0), record(slot, 1)]));
    let mut rigged = Rigged::new(env.registrations(), records);
    let supervisor = asked.then(|| Arc::new(crate::native::Asked::default()));
    if let Some(supervisor) = &supervisor {
        rigged.shared.supervisor = supervisor.clone();
    }
    let deaf = true;
    rigged.tell(
        0,
        Told {
            deaf,
            ..Told::default()
        },
    );
    let rigged: &'static Rigged<'static> = Box::leak(Box::new(rigged));
    let serial: &'static Serial = Box::leak(Box::default());
    let both: &'static Barrier = Box::leak(Box::new(Barrier::new(2)));
    let (ends, ended) = std::sync::mpsc::channel();
    for owner in 0..2 {
        let (ends, asked) = (ends.clone(), supervisor.clone().filter(|_| owner == 1));
        thread::spawn(move || {
            let arena = &*Box::leak(Box::new(new_arena_of_config()));
            let mut registration = registered(rigged.shared.registrations, arena);
            let ran = tenure(rigged, serial, owner, arena, &mut registration, |_| {
                both.wait();
                while asked.as_ref().is_some_and(|asked| asked.requests() == 0) {
                    thread::yield_now();
                }
            });
            let ran = ran.expect("each port comes up");
            assert_eq!(ran.served, Some(()));
            std::mem::forget(registration);
            ends.send((owner, ran.proven)).unwrap();
        });
    }
    let mut ran: Vec<(usize, bool)> = (0..2)
        .map_while(|_| ended.recv_timeout(Duration::from_secs(5)).ok())
        .collect();
    ran.sort_unstable();
    ran
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_pool_still_in_use_behind_a_proven_stop_stays_and_its_owner_s_registration_gets_the_proof() {
    let env = Environment::detached();
    let records = [record(0x68, 0), record(0x68, 1)];
    let rigged = Rigged::new(env.registrations(), &records);
    let plant = Some(Plant::Refuse(ReleaseStage::HeaderPool));
    rigged.tell(
        0,
        Told {
            plant,
            ..Told::default()
        },
    );
    let arena = new_arena_of_config();
    let mut registration = registered(env.registrations(), &arena);
    let mut budget = EngineBudget::unlimited();
    let up = rigged.up(0, &arena, &mut registration, &mut budget).ok();
    let lowered = up.expect("a port").raised.lower(&mut registration);
    let (proven, kept) = lowered;
    assert!(
        matches!(
            kept,
            Some((ReleaseStage::HeaderPool, Cause::Pool { outstanding: 1, .. }))
        ),
        "{kept:?}"
    );
    assert_eq!((proven, registration.devices()), (true, 0));
    assert_eq!(env.registrations().lost_port(), None);
    registration
        .unregister(&watchdog())
        .expect("a quiet card's map is undone");
    let blocked = arena.release().map_err(|blocked| {
        std::mem::forget(blocked.arena);
        blocked.served
    });
    let served = blocked.expect_err("the pool's buffer keeps the arena mapped");
    assert!(served.contains(&(PoolKind::PacketHeader, true)));
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn control_a_supervisor_that_returns_ends_the_owner_of_a_lost_port_and_its_neighbour_s_stop_proves()
{
    assert_eq!(
        ended_beside_a_lost_port(0x68, false),
        [(0, false), (1, true)]
    );
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_whose_stop_shows_no_reset_ends_its_own_owner_and_holds_no_neighbour_s_stop_back() {
    assert_eq!(
        ended_beside_a_lost_port(0x69, true),
        [(0, false), (1, true)],
        "over the supervisor that the ports of several owners take, the lost port's owner returns and its neighbour's port goes down behind it with its stop proven"
    );
}

#[cfg_attr(miri, ignore = "starts a native environment in a child")]
#[test]
fn an_attach_that_unwinds_gives_its_thread_s_lcore_back() {
    const ID: &str =
        "native::bringup_tests::owner_ports::an_attach_that_unwinds_gives_its_thread_s_lcore_back";
    crate::exact_child::run(ID, Duration::from_secs(120), || {
        let mut opts = spdk_sys::spdk_env_opts {
            opts_size: size_of::<spdk_sys::spdk_env_opts>(),
            ..Default::default()
        };
        // SAFETY: `opts` is a sized options structure and its name is a static C string.
        let started = unsafe {
            spdk_sys::spdk_env_opts_init(&mut opts);
            opts.name = c"kestrike-owner-ports".as_ptr();
            opts.no_pci = true;
            opts.no_huge = true;
            opts.mem_size = 64;
            opts.shm_id = -1;
            spdk_sys::spdk_env_init(&opts)
        };
        assert_eq!(started, 0);
        let env = Environment::detached();
        let records = [record(0x6a, 0), record(0x6a, 1)];
        let mut rigged = Rigged::new(env.registrations(), &records);
        rigged.pause = Arc::new(|act| {
            if act == (0, Step::Up(Stage::PortAttach)) {
                panic!("planted in the attach");
            }
        });
        let lcore = true;
        (0..2).for_each(|owner| {
            rigged.tell(
                owner,
                Told {
                    lcore,
                    ..Told::default()
                },
            )
        });
        let serial = Serial::default();
        let left = thread::scope(|scope| {
            let struck = scope.spawn(|| {
                let arena = new_arena_of_config();
                let mut registration = registered(rigged.shared.registrations, &arena);
                let ran = crate::storage::contain(|| {
                    drop(tenure(
                        &rigged,
                        &serial,
                        0,
                        &arena,
                        &mut registration,
                        |_| {},
                    ));
                });
                assert!(ran.is_err(), "premise: the attach unwinds");
                assert_eq!(registration.devices(), 0, "premise: no port was leased");
                lcore_id()
            });
            struck.join().unwrap()
        });
        assert_eq!(left, u32::MAX, "the thread ends with no lcore of its own");
    });
}

#[test]
fn the_line_of_a_card_that_one_of_several_owners_lost_leaves_the_act_to_that_owner_s_own_line() {
    for contained in [true, false] {
        let kept = Kept::default();
        let lines = Handoff::over(kept.clone(), "one-of-several", 16, 4096).unwrap();
        let why = "the function at 0000:00:06.0: no reset is shown";
        crate::native::ena::unstopped(&lines, why, &crate::native::Asked::default(), contained);
        assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0));
        let line = "no stop is shown of the function at 0000:00:06.0: no reset is shown; one owner of several in \
                    this process keeps the memory that the function can write, and that owner's own line behind \
                    this one states the act\n";
        assert_eq!(kept.text(), line, "contained: {contained}");
    }
}

/// The port of one owner of several in a process, attached by the bring-up under the supervisor that such
/// ports take and lent a writer, loses its card where its stop shows no reset: it asks that supervisor
/// once, and its line leaves the act to the owner's own line.
///
/// The case rejects a port that asks its supervisor whether it shares its process and throws the answer
/// away: its line then names an act of this process's own, by the IOMMU's reading.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_lost_port_of_one_of_several_owners_leaves_the_act_to_that_owner_s_own_line() {
    let kept = Kept::default();
    let lines = Handoff::over(kept.clone(), "one-of-several-port", 16, 4096).unwrap();
    let env = Environment::detached();
    let records = [record(0x6d, 0), record(0x6d, 1)];
    let asked = Arc::new(crate::native::Asked::default());
    let mut rigged = Rigged::new(env.registrations(), &records);
    rigged.shared.supervisor = asked.clone();
    rigged.shared.lines = Some(&lines);
    let deaf = true;
    rigged.tell(
        0,
        Told {
            deaf,
            ..Told::default()
        },
    );
    let serial = Serial::default();
    let arena = new_arena_of_config();
    let mut lost = registered(env.registrations(), &arena);
    let ran = tenure(&rigged, &serial, 0, &arena, &mut lost, |serve| {
        serve("owner 0 ahead of a stop that shows no reset");
    });
    let unproven = Ported {
        served: Some(()),
        proven: false,
    };
    assert_eq!(ran, Ok(unproven));
    assert_eq!(asked.requests(), 1);
    let address = records[0].eni.as_ref().unwrap().eni.bdf.clone();
    drop(rigged);
    assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0));
    let line = kept.text();
    let act = "; one owner of several in this process keeps the memory that the function can write, and that \
               owner's own line behind this one states the act\n";
    assert!(
        line.starts_with(&format!("no stop is shown of the function at {address}: "))
            && line.ends_with(act),
        "{line}"
    );
}

/// A supervisor that counts its requests and the calls of its two answers, and shares its process from
/// the moment a case says so.
#[derive(Default)]
struct Answering {
    requests: AtomicU32,
    leaves: AtomicU32,
    shares: AtomicU32,
    shared: AtomicBool,
}

impl Answering {
    /// The calls of the answer on leaving, of the answer on sharing, and the requests, so far.
    fn asked(&self) -> (u32, u32, u32) {
        (
            self.leaves.load(Ordering::SeqCst),
            self.shares.load(Ordering::SeqCst),
            self.requests.load(Ordering::SeqCst),
        )
    }
}

impl Supervisor for Answering {
    fn contain(&self) {
        self.requests.fetch_add(1, Ordering::SeqCst);
    }

    fn leaves(&self) -> bool {
        self.leaves.fetch_add(1, Ordering::SeqCst);
        false
    }

    fn shares(&self) -> bool {
        self.shares.fetch_add(1, Ordering::SeqCst);
        self.shared.load(Ordering::SeqCst)
    }
}

/// A start that loses nothing asks its supervisor for neither of its two answers: a port comes up
/// through the bring-up's own attach with a writer lent, serves, and goes down by a stop that is shown,
/// and the supervisor counts no call of either answer and no request.
///
/// The case rejects a bring-up, or a port, that asks the answers where the writer is lent, for a loss
/// that may never come.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_loses_nothing_asks_its_supervisor_for_neither_answer() {
    let lines = Handoff::over(Kept::default(), "no-answer-asked", 16, 4096).unwrap();
    let env = Environment::detached();
    let records = [record(0x6e, 0), record(0x6e, 1)];
    let supervisor = Arc::new(Answering::default());
    let mut rigged = Rigged::new(env.registrations(), &records);
    rigged.shared.supervisor = supervisor.clone();
    rigged.shared.lines = Some(&lines);
    let serial = Serial::default();
    let arena = new_arena_of_config();
    let mut registration = registered(env.registrations(), &arena);
    let up = &supervisor;
    let ran = tenure(&rigged, &serial, 0, &arena, &mut registration, |serve| {
        assert_eq!(up.asked(), (0, 0, 0), "behind the attach, with the port up");
        serve("owner 0 ahead of a stop that is shown");
    });
    let proven = Ported {
        served: Some(()),
        proven: true,
    };
    assert_eq!(ran, Ok(proven));
    assert_eq!(supervisor.asked(), (0, 0, 0), "behind the proven stop");
    assert_eq!(registration.devices(), 0);
}

/// The line of a lost port states its act by what its supervisor answers at the loss. The supervisor
/// does not share its process while the port comes up and serves, and shares it from then on; the port's
/// stop shows no reset, the port asks each answer once and for containment once, and its line leaves the
/// act to the owner's own line, as for a supervisor that shares.
///
/// The case rejects a port whose line states the act of an answer that was asked ahead of the loss.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_answer_that_changed_behind_the_attach_is_the_one_a_lost_port_s_line_states() {
    let kept = Kept::default();
    let lines = Handoff::over(kept.clone(), "answer-changed", 16, 4096).unwrap();
    let env = Environment::detached();
    let records = [record(0x6f, 0), record(0x6f, 1)];
    let supervisor = Arc::new(Answering::default());
    let mut rigged = Rigged::new(env.registrations(), &records);
    rigged.shared.supervisor = supervisor.clone();
    rigged.shared.lines = Some(&lines);
    let deaf = true;
    rigged.tell(
        0,
        Told {
            deaf,
            ..Told::default()
        },
    );
    let serial = Serial::default();
    let arena = new_arena_of_config();
    let mut lost = registered(env.registrations(), &arena);
    let up = &supervisor;
    let ran = tenure(&rigged, &serial, 0, &arena, &mut lost, |serve| {
        assert_eq!(up.asked(), (0, 0, 0), "behind the attach, with the port up");
        up.shared.store(true, Ordering::SeqCst);
        serve("owner 0 ahead of a stop that shows no reset");
    });
    let unproven = Ported {
        served: Some(()),
        proven: false,
    };
    assert_eq!(ran, Ok(unproven));
    assert_eq!(
        supervisor.asked(),
        (1, 1, 1),
        "each answer and the request, once"
    );
    let address = records[0].eni.as_ref().unwrap().eni.bdf.clone();
    drop(rigged);
    assert_eq!(lines.finish(DEADLINE), tally(1, 0, 1, 0));
    let line = kept.text();
    let act = "; one owner of several in this process keeps the memory that the function can write, and that \
               owner's own line behind this one states the act\n";
    assert!(
        line.starts_with(&format!("no stop is shown of the function at {address}: "))
            && line.ends_with(act),
        "{line}"
    );
}
