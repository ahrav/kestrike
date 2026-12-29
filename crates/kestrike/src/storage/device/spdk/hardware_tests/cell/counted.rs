use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::thread::Scope;

use super::clocked::Provider;
use super::commands::Var;
use super::device::{Bound, noted};
use super::inputs::Reader;
use super::loads::{self, Answer, Ask, Load, Pace, Peer as _, Planned, Stated, Tenure, Waits};
use super::memory::Far;
use super::ops::{Class, Compare, Pool, RUN_BYTES};
use super::owner::Cut;
use super::peer::{Peer, Setup, Wire};
use super::phases::{Plan as Phases, Ran};
use super::samples::Samples;
use super::shipped::{
    Behind, Card, Control, Custody, Marks, Plan, Report, STORE_MS, Seats, Sizes, drive,
};
use super::tape::Tape;
use crate::bind::{Imds, Metadata};
use crate::failover::attachments::InstanceId;
use crate::failover::restart::LocalSource;
use crate::storage::CpuSet;

pub(crate) const OWNER: &str = "OWNER";
pub(crate) const PRODUCT: &str = "product";
pub(crate) const STORE: &str = "STORE_MS";
pub(crate) const SENDS: &str = "SENDS";
const WAIT_NS: u64 = 600_000_000_000;
const LAY: &str = "lay";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turned {
    pub(crate) store_ms: u64,
    pub(crate) sends: u64,
}

pub(crate) fn asked(var: Var<'_>) -> Result<Option<Turned>, String> {
    let word =
        |name: &str| var(&Reader::name(name)).map(|word| word.to_string_lossy().into_owned());
    match word(OWNER).as_deref() {
        None => return Ok(None),
        Some(PRODUCT) => {}
        Some(other) => {
            let name = Reader::name(OWNER);
            return Err(format!("{name}: {other}: the one word is {PRODUCT}"));
        }
    }
    let count = |name: &str, unset: u64| match word(name) {
        None => Ok(unset),
        Some(digits) => {
            let read = digits.parse::<u64>();
            read.map_err(|_| format!("{}: a count", Reader::name(name)))
        }
    };
    Ok(Some(Turned {
        store_ms: count(STORE, STORE_MS)?,
        sends: count(SENDS, 20_000)?,
    }))
}

struct Unanswered;

impl Metadata for Unanswered {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotConnected.into())
    }
}

/// The peer of one life. It starts once the owner's start has sent the wire.
struct Dialed<'s, 'e> {
    control: &'e Control,
    scope: &'s Scope<'s, 'e>,
    laid: Option<(Far, Receiver<Wire>)>,
    bodies: &'e [u8],
    classes: &'e [Class],
    cpu: Option<usize>,
    peer: Option<Peer<'s>>,
}

impl<'s> Dialed<'s, '_> {
    fn peer(&mut self) -> Result<&mut Peer<'s>, String> {
        self.peer
            .as_mut()
            .ok_or_else(|| "the peer has not started".to_owned())
    }

    fn stop(self) -> Result<(), String> {
        self.peer.map_or(Ok(()), Peer::stop)
    }
}

impl loads::Peer for Dialed<'_, '_> {
    fn ready(&mut self) -> Result<bool, String> {
        if let Some((far, wires)) = self.laid.take() {
            let wire = match wires.try_recv() {
                Ok(wire) => wire,
                Err(TryRecvError::Empty) => {
                    self.laid = Some((far, wires));
                    return Ok(false);
                }
                Err(TryRecvError::Disconnected) => {
                    return Err("the owner's start sent no wire".to_owned());
                }
            };
            let setup = Setup {
                far,
                wire,
                bodies: self.bodies,
                classes: self.classes,
                cpu: self.cpu,
            };
            let started = Peer::start(self.scope, setup);
            self.peer = Some(started.map_err(|error| format!("the peer's thread: {error}"))?);
        }
        let ready = self.peer()?.ready()?;
        Ok(ready && self.control.journal.load(Ordering::Acquire))
    }

    fn offer(&mut self, sends: &[Planned]) -> Result<u64, String> {
        self.peer()?.offer(sends)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        self.peer()?.take(into)
    }

    fn most(&self) -> (u32, u32, u32) {
        self.peer.as_ref().map_or((0, 0, 0), loads::Peer::most)
    }
}

/// Runs `owner` on the calling thread, and the load of `asks` with its peer on threads beside it. The peer answers
/// until `owner` has returned.
pub(super) fn beside<R: Send>(
    control: &Control,
    laid: (Far, Receiver<Wire>),
    (load, asks): (&mut Load, &[Ask<'_>]),
    seats: &Seats,
    owner: impl FnOnce() -> Result<R, String>,
) -> Result<Tenure<R>, String> {
    let (bodies, classes) = (load.bodies().to_vec(), load.classes().to_vec());
    let (told, telling) = sync_channel(1);
    let (cpu, aside) = (seats.peers.first().copied(), seats.recovery);
    std::thread::scope(|threads| {
        let (bodies, classes) = (&bodies, &classes);
        let loading = threads.spawn(move || {
            let placed = if cpu.is_some() {
                aside.apply_current()
            } else {
                Ok(())
            };
            std::thread::scope(|scope| {
                let mut peer = Dialed {
                    control,
                    scope,
                    laid: Some(laid),
                    bodies,
                    classes,
                    cpu,
                    peer: None,
                };
                let unsaid = || Err("the owner's life unwound".to_owned());
                let life = move || telling.recv().unwrap_or_else(|_| unsaid());
                let waits = Waits {
                    clock: &loads::clock,
                    wait_ns: WAIT_NS,
                };
                let mut tenure = loads::tenure(control, life, &mut peer, load, asks, &waits);
                let stopped = peer.stop();
                let placed = placed.map_err(|error| format!("the load's seat: {error}"));
                tenure.cut = tenure.cut.or(placed.and(stopped).err());
                tenure
            })
        });
        let _ = told.send(owner());
        drop(told);
        loading
            .join()
            .map_err(|_| "the load's thread panicked".to_owned())
    })
}

/// The processors that share `cpu`'s core, `cpu` among them.
fn core(cpu: usize) -> Result<Vec<usize>, String> {
    let path = format!("/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list");
    let listed =
        std::fs::read_to_string(&path).map_err(|error| format!("seats: {path}: {error}"))?;
    let number = |word: &str| word.parse::<usize>().ok();
    let span = |part: &str| match part.split_once('-') {
        Some((first, last)) => Some(number(first)?..=number(last)?),
        None => number(part).map(|only| only..=only),
    };
    let spans: Option<Vec<_>> = listed.trim_end().split(',').map(span).collect();
    let cpus: Vec<usize> = spans.into_iter().flatten().flatten().collect();
    match cpus.contains(&cpu) {
        true => Ok(cpus),
        false => Err(format!("seats: {path} reads {listed:?}")),
    }
}

/// Seats of the owner on `owner` and of the other threads on `rest`, on the owner's memory node where the host states
/// one. The owner's core and the peer's core run no other thread of the run.
pub(super) fn seated(
    owner: u32,
    rest: CpuSet,
    node_of: &dyn Fn(u32) -> Option<u32>,
    core: &dyn Fn(usize) -> Result<Vec<usize>, String>,
) -> Result<Seats, String> {
    let node = node_of(owner);
    let near = |cpu: &usize| u32::try_from(*cpu).is_ok_and(|cpu| node_of(cpu) == node);
    let held = core(owner as usize)?;
    let mut free: Vec<usize> = (rest.cpus().filter(near))
        .filter(|cpu| !held.contains(cpu))
        .collect();
    let peer = free
        .pop()
        .ok_or("seats: no processor is left for the peer")?;
    let held = core(peer)?;
    free.retain(|cpu| !held.contains(cpu));
    Ok(Seats {
        owner: Some(owner),
        recovery: CpuSet::from_cpus(&free).ok_or("seats: a processor is beyond the mask")?,
        node,
        peers: vec![peer],
    })
}

fn turn(
    turned: Turned,
    bench: &mut Bound<'_, '_>,
    (phases, tape): (&Phases, &Tape),
    var: Var<'_>,
) -> Result<Vec<(Tenure<Report>, bool)>, String> {
    let (env, bytes) = (bench.env, bench.bytes);
    let cpus = phases
        .shape
        .cpus
        .ok_or("recovery-cpus: the shape states none")?;
    let (lock, _) = bench.sessions.lent();
    let lock = &lock.0;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    let mapped = mappings.nvme.ok_or("the mappings record no volume")?;
    let record = LocalSource::local(lock).map_err(|error| {
        format!(
            "the host-local record: {error:?}: lay it with the gated prepare of the device's kind"
        )
    })?;
    let instance = InstanceId::new(&record.binding().instance);
    let instance = instance.ok_or("the host-local record's instance names no record")?;
    let host = crate::bind::Host::system();
    let imds = Imds::connect(60);
    let metadata: &dyn Metadata = match &imds {
        Ok(imds) => imds,
        Err(error) => {
            noted("instance metadata", &error.kind());
            &Unanswered
        }
    };
    let node = |cpu| super::binding::node_of(cpu);
    let seats = seated(cpus.owner(), cpus.recovery(), &node, &core)?;
    let largest = phases.shape.classes.iter().map(|class| class.body).max();
    let sizes = Sizes {
        volume_bytes: bytes,
        keys_max: phases.shape.keys,
        object_bytes: largest.ok_or("the shape states no class")? as u64,
        engine_bytes: crate::host::config::ENGINE_BYTES,
    };
    let state = lock.directory().anchored();
    let plan = Plan::of(&sizes, &mapped, (&state, instance), seats, turned.store_ms)?;
    let store = Behind::new(turned.store_ms);
    let marks = Marks::laid(&state).map_err(|error| format!("the watermark's file: {error}"))?;
    let custody = Custody {
        env,
        lock,
        host: &host,
        metadata,
        bytes,
        clock: Provider::named(var)?,
    };
    let classes = phases.shape.classes.clone();
    let largest = classes.iter().map(Class::staged).max().unwrap_or(0);
    let pool = Pool::drawn(tape.header().seed, largest, RUN_BYTES)
        .ok_or("the load: no memory for the bodies")?;
    let gets: Vec<_> = (tape.open().iter())
        .filter(|row| row.request.op == super::ops::Op::Get)
        .copied()
        .collect();
    let mut load = Load::new(tape.load(), &gets, classes, pool, Compare::Whole)?;
    let sends = turned.sends;
    let pace = Pace::Closed;
    let fresh = [
        Ask::Standing,
        Ask::Hits { pace, sends },
        Ask::Fills {
            pace,
            sends,
            passes: 0,
        },
    ];
    let warm = [Ask::Hits { pace, sends }];
    let mut lives = Vec::new();
    for (incarnation, asks) in [(1, &fresh[..]), (2, &warm[..])] {
        let control = Control::default();
        let (card, far, wires) = Card::laid(&plan);
        let (mut started, mut unstopped) = (Vec::new(), false);
        let tenure = beside(
            &control,
            (far, wires),
            (&mut load, asks),
            plan.seats(),
            || {
                let grounds = (&store, &marks);
                let driven = drive(&custody, &plan, grounds, &card, &control, incarnation);
                (started, unstopped) = (driven.started, driven.unstopped);
                driven.report
            },
        );
        bench.started.extend(started);
        bench.unstopped |= unstopped;
        let mut tenure = tenure?;
        if let Ok(report) = &tenure.report {
            logged(report, &mut tenure.phases);
        }
        let failed = tenure.phases.iter().any(|phase| phase.failed.is_some());
        let closed = tenure
            .report
            .as_ref()
            .is_ok_and(|report| report.closed_cleanly);
        let clean = closed && tenure.cut.is_none() && !failed;
        lives.push((tenure, clean));
        if !clean {
            break;
        }
    }
    Ok(lives)
}

/// Fails each phase but the lay whose journal the owner states closed at its begin or its end.
pub(super) fn logged(report: &Report, phases: &mut [Stated]) {
    for (at, phase) in phases
        .iter_mut()
        .enumerate()
        .filter(|(_, phase)| phase.name != LAY)
    {
        let open = |end: &str| {
            report
                .journal
                .get(at)
                .is_some_and(|read| read[end]["open"] == true)
        };
        if !(open("begin") && open("end")) {
            let why = || "the owner's journal was closed at the phase's begin or end".to_owned();
            phase.failed.get_or_insert_with(why);
        }
    }
}

/// The report of one life beside the statement of each of its phases.
pub(super) fn said(tenure: Tenure<Report>) -> serde_json::Value {
    let Tenure {
        report,
        mut phases,
        cut,
    } = tenure;
    let owner = match &report {
        Ok(report) => serde_json::to_value(report).unwrap_or_else(|error| error.to_string().into()),
        Err(why) => serde_json::json!({ "failed": why }),
    };
    let of = |name: &str, at: usize| owner[name].get(at).cloned().unwrap_or_default();
    let phases: Vec<_> = (phases.iter_mut().enumerate())
        .map(|(at, phase)| phase.json(of("drive_seconds", at), of("owner_refused", at)))
        .collect();
    serde_json::json!({ "owner": owner, "phases": phases, "cut": cut })
}

pub(crate) fn ran(
    turned: Turned,
    bench: &mut Bound<'_, '_>,
    (phases, tape): (&Phases, &Tape),
    var: Var<'_>,
) -> Ran {
    let cut = match turn(turned, bench, (phases, tape), var) {
        Ok(lives) => {
            let whole = lives.len() == 2 && lives.iter().all(|(_, clean)| *clean);
            for (tenure, _) in lives {
                let stated = said(tenure).to_string();
                let _ = super::measure::tagged(&mut super::tools::Printed, "cell-shipped", &stated);
            }
            (!whole).then(|| Cut::new("a life of the shipped owner failed or did not close clean"))
        }
        Err(why) => Some(Cut::new(why)),
    };
    Ran {
        samples: Samples::bounded(phases.samples_limit),
        opens: Vec::new(),
        peaks: Vec::new(),
        drained: Vec::new(),
        written: Vec::new(),
        drive_seconds: Vec::new(),
        restart_wait_us: None,
        busy: Vec::new(),
        concurrency: phases.shape.concurrency,
        fills: phases.fills.unwrap_or(phases.shape.concurrency),
        journal: super::journal::Journaled::default(),
        cut,
    }
}
