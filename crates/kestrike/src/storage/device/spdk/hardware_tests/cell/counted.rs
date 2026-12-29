use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::Scope;

use super::clocked::Provider;
use super::commands::Var;
use super::device::{Bound, noted};
use super::inputs::{Reader, volume_rates};
use super::loads::{
    self, Answer, Ask, Beside, Flags, Life, Load, Pace, Planned, Said, Stated, Tenure, Waits,
};
use super::loads_tape::{Marked, Played, Road, Round, Sections, restarted, samples};
use super::memory::{Far, PEERS};
use super::ops::{Class, Compare, Pool, RUN_BYTES};
use super::owner::Cut;
use super::peer::{Form, Peer, Setup, Watch, Wire};
use super::phases::{Plan as Phases, Ran, Step};
use super::record::{SHIPPED, Shipped};
use super::samples::Samples;
use super::shipped::{
    Behind, Card, Control, Custody, ENGINE_BYTES, Marks, Plan, Report, STORE_MS, Seats, Sizes,
    drive,
};
use super::tape::Tape;
use crate::bind::{DeviceKind, Imds, Metadata, NvmeBinding};
use crate::failover::attachments::InstanceId;
use crate::failover::restart::LocalSource;
use crate::storage::CpuSet;

pub(crate) const OWNER: &str = "OWNER";
pub(crate) const PRODUCT: &str = "product";
pub(crate) const STORE: &str = "STORE_MS";
pub(crate) const SENDS: &str = "SENDS";
const LISTING: &str = "LISTING_MS";
const TURN_CPU: &str = "TURN_CPU";
const WAIT_NS: u64 = 600_000_000_000;
const LAY: &str = "lay";
/// The processors that a peer's thread leaves: one for the checks and one for the lane and the recovery's helpers.
const BESIDE_A_PEER: usize = 2;

/// The words of a run of the shipped owner beside those of the measure command.
pub(crate) struct Turned {
    store_ms: u64,
    listing_ms: u64,
    sends: u64,
    asks: Vec<Ask<'static>>,
    young_keys: Option<u64>,
    engine_bytes: u64,
    keys_above: u64,
    zeroed: Option<u64>,
    answers: Option<PathBuf>,
    said: Said,
    road: Option<Road>,
    /// Whether the peers lay each body ahead of its fill or run the product's client.
    ahead: bool,
    compare: Compare,
    watch: Watch,
    turn_cpu: Option<u32>,
    commit: Option<String>,
    rates: Option<(u64, u64)>,
    pub(super) called: Called,
}

/// What the call states of its volume. A volume that several hosts reach needs each of the three.
#[derive(Debug, Default)]
pub(super) struct Called {
    serial: Option<String>,
    capacity: Option<u64>,
    /// The hosts that the volume is attached to, as the operator counts them. The run reads no listing for it.
    hosts: Option<u64>,
}

impl Called {
    /// # Errors
    ///
    /// The first word that a volume of `kind` needs and the call leaves unset.
    fn whole(&self, kind: &str) -> Result<(), String> {
        let words = [
            (SERIAL, self.serial.is_some()),
            (CAPACITY, self.capacity.is_some()),
            (HOSTS, self.hosts.is_some()),
        ];
        let unset = words.iter().find(|(_, set)| !set);
        match unset.filter(|_| kind == DeviceKind::Ebs.name()) {
            Some((word, _)) => Err(format!(
                "{}: unset: a run of kind {kind} states it",
                Reader::name(word)
            )),
            None => Ok(()),
        }
    }

    /// The bound volume, held to the call ahead of the first command to it.
    ///
    /// # Errors
    ///
    /// The word of the call that names another volume, or that the kind needs and that is unset.
    pub(super) fn held(
        &self,
        bound: Option<NvmeBinding>,
        kind: &str,
    ) -> Result<NvmeBinding, String> {
        let bound = bound.ok_or("the mappings record no volume")?;
        if bound.kind.name() != kind {
            let read = bound.kind;
            return Err(format!(
                "the workload's kind is {kind}, and the bound volume's {read}"
            ));
        }
        self.whole(kind)?;
        let other = |word: &str, stated: &dyn std::fmt::Display, read: &dyn std::fmt::Display| {
            let word = Reader::name(word);
            Err(format!("{word}: {stated}: the bound volume reads {read}"))
        };
        match (&self.serial, self.capacity) {
            (Some(serial), _) if *serial != bound.serial => other(SERIAL, serial, &bound.serial),
            (_, Some(bytes)) if bytes != bound.capacity => other(CAPACITY, &bytes, &bound.capacity),
            _ => Ok(bound),
        }
    }
}

impl Turned {
    /// The words of a run whose workload fills its volume where `full` is set.
    pub(super) fn over(self, full: bool) -> Self {
        let said = if full {
            self.said.of(Life::Full)
        } else {
            self.said
        };
        Self { said, ..self }
    }
}

fn turn_cpu(var: Var<'_>) -> Result<Option<u32>, String> {
    let Some(word) = var(&Reader::name(TURN_CPU)) else {
        return Ok(None);
    };
    let limit = spdk_sys::RTE_MAX_LCORE;
    let cpu = word.to_str().and_then(|word| word.parse::<u32>().ok());
    let rule = || format!("{}: a processor below {limit}", Reader::name(TURN_CPU));
    cpu.filter(|cpu| *cpu < limit).ok_or_else(rule).map(Some)
}

/// Moves the calling thread to the processor that the run's words name for the owner's turn. The thread's permitted
/// processors stay as they were.
pub(crate) fn stand(var: Var<'_>) -> Result<(), String> {
    let Some(cpu) = turn_cpu(var)? else {
        return Ok(());
    };
    let refused = |why: String| format!("{}: {cpu}: {why}", Reader::name(TURN_CPU));
    let permitted = CpuSet::current().map_err(|error| refused(error.to_string()))?;
    let one = CpuSet::from_cpus(&[cpu as usize]).filter(|_| permitted.contains(cpu as usize));
    let one = one.ok_or_else(|| refused("the thread may not run there".to_owned()))?;
    (one.apply_current())
        .and_then(|()| permitted.apply_current())
        .map_err(|error| refused(error.to_string()))
}

const YOUNG: &str = "YOUNG_KEYS";
const ENGINE: &str = "ENGINE_BYTES";
const ABOVE: &str = "KEYS_ABOVE";
const ZEROED: &str = "ZEROED";
const ANSWERS: &str = "ANSWERS";
const TRIMMED: &str = "SINCE_TRIM_BYTES";
const BESIDE: &str = "BESIDE_RELEASE";
const PLAYS: &str = "PLAYS";
const PEER: &str = "PEER";
const WATCH: &str = "WATCH";

/// The words of `var` send the run to the product's owner over the workload's tape.
pub(super) fn plays(var: Var<'_>) -> bool {
    let named = var(&Reader::name(OWNER));
    named.is_some_and(|word| word == PRODUCT) && var(&Reader::name(PLAYS)).is_some()
}
const SERIAL: &str = "ADMITTED_SERIAL";
const CAPACITY: &str = "CAPACITY_BYTES";
const HOSTS: &str = "ATTACHED_HOSTS";

pub(super) fn asked(var: Var<'_>) -> Result<Option<Turned>, String> {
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
    let refused = |name: &str, rule: &str| format!("{}: {rule}", Reader::name(name));
    let count = |name: &str| {
        let digits = word(name).map(|digits| digits.parse::<u64>());
        digits.transpose().map_err(|_| refused(name, "a count"))
    };
    let trimmed = count(TRIMMED)?.ok_or_else(|| {
        refused(
            TRIMMED,
            "the bytes written to the drive since its last trim, a count",
        )
    })?;
    let beside = match word(BESIDE) {
        None => serde_json::json!("not measured"),
        Some(text) => serde_json::from_str(&text).map_err(|_| refused(BESIDE, "a JSON value"))?,
    };
    let road = (word(PLAYS))
        .map(|said| Road::worded(&said).ok_or_else(|| refused(PLAYS, Road::RULE)))
        .transpose()?;
    let life = match road {
        Some(Road::Tape(_)) => Life::Fresh,
        Some(Road::Restart { .. }) | None => Life::Asked,
    };
    Ok(Some(Turned {
        store_ms: count(STORE)?.unwrap_or(STORE_MS),
        listing_ms: match count(LISTING)?.unwrap_or(0) {
            ms @ 0..=1_000 => ms,
            _ => return Err(refused(LISTING, "a count of 0 to 1000")),
        },
        sends: count(SENDS)?.unwrap_or(20_000),
        asks: Ask::named(var)?,
        young_keys: count(YOUNG)?,
        engine_bytes: count(ENGINE)?.unwrap_or(ENGINE_BYTES),
        keys_above: count(ABOVE)?.unwrap_or(0),
        zeroed: count(ZEROED)?,
        answers: word(ANSWERS).map(PathBuf::from),
        said: Said::checked(trimmed, Some(beside))?.of(life),
        road,
        ahead: match word(PEER).as_deref() {
            None | Some("ahead") => true,
            Some("client") => false,
            Some(_) => return Err(refused(PEER, "ahead or client")),
        },
        compare: match var(&Reader::name(Compare::VARIABLE)) {
            None => Compare::Edges,
            Some(_) => Compare::named(var)?,
        },
        watch: match word(WATCH).as_deref() {
            None => Watch::None,
            Some(said) => Watch::worded(said).ok_or_else(|| refused(WATCH, Watch::RULE))?,
        },
        turn_cpu: turn_cpu(var)?,
        commit: word("COMMIT"),
        rates: volume_rates(var)?,
        called: Called {
            serial: word(SERIAL),
            capacity: count(CAPACITY)?,
            hosts: match count(HOSTS)? {
                Some(0) => return Err(refused(HOSTS, "a count of 1 or more")),
                hosts => hosts,
            },
        },
    }))
}

/// The compare and the engine budget of a run of the product's owner, and `None` where the words name no such owner. Such a
/// run compares the edges of its hits where no word states its compare.
pub(crate) fn stated(var: Var<'_>) -> Result<Option<(Compare, usize)>, String> {
    let Some(turned) = asked(var)? else {
        return Ok(None);
    };
    let budget = usize::try_from(turned.engine_bytes);
    let budget = budget.map_err(|_| format!("{}: a count of bytes", Reader::name(ENGINE)))?;
    Ok(Some((turned.compare, budget)))
}

/// Judges the words of a run of the shipped owner on an `ebs` volume ahead of the bind, and moves the calling thread
/// to the processor they name.
pub(crate) fn ahead(var: Var<'_>) -> Result<(), String> {
    match asked(var)? {
        Some(turned) => {
            turned.called.whole(DeviceKind::Ebs.name())?;
            stand(var)
        }
        None => Ok(()),
    }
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
    cpus: Vec<usize>,
    form: Form,
    watch: Watch,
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
                cpus: std::mem::take(&mut self.cpus),
                form: self.form,
                watch: self.watch,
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

/// The calling thread runs `owned`. Other threads run the `asks` load and its peer. The peer answers
/// until `owned` has returned.
#[cfg(test)]
pub(super) fn beside<R: Send>(
    control: &Control,
    laid: (Far, Receiver<Wire>),
    (load, asks, attended): (&mut Load, &[Ask<'_>], Beside<'_>),
    seats: &Seats,
    owned: impl FnOnce() -> Result<R, String>,
) -> Result<Tenure<R>, String> {
    played(control, laid, (load, asks, attended), seats, owned, false).map(|(tenure, _)| tenure)
}

pub(super) fn played<R: Send>(
    control: &Control,
    laid: (Far, Receiver<Wire>),
    (load, asks, mut attended): (&mut Load, &[Ask<'_>], Beside<'_>),
    seats: &Seats,
    owned: impl FnOnce() -> Result<R, String>,
    keep: bool,
) -> Result<(Tenure<R>, Vec<Round>), String> {
    let (bodies, classes) = (load.bodies().to_vec(), load.classes().to_vec());
    let (told, telling) = sync_channel::<()>(1);
    let over = AtomicBool::new(false);
    let ended = &|| match over.load(Ordering::Acquire) {
        true => Err("the owner's life ended ahead of the load's stop".to_owned()),
        false => Ok(()),
    };
    let (cpus, form, aside) = (seats.peers.clone(), seats.form, seats.recovery);
    let watch = seats.watch;
    std::thread::scope(|threads| {
        let (bodies, classes) = (&bodies, &classes);
        let loading = threads.spawn(move || {
            let placed = match cpus.is_empty() {
                true => Ok(()),
                false => aside.apply_current(),
            };
            std::thread::scope(|scope| {
                let marked = Marked::over(control);
                let peer = Dialed {
                    control,
                    scope,
                    laid: Some(laid),
                    bodies,
                    classes,
                    cpus,
                    form,
                    watch,
                    peer: None,
                };
                let mut peer = Played::over(&marked, peer, keep);
                let waits = Waits {
                    clock: &loads::clock,
                    wait_ns: WAIT_NS,
                };
                let mut phases = Vec::new();
                let on = (&marked, ended as &dyn Fn() -> Result<(), String>);
                let ran = loads::phased(
                    on,
                    &mut peer,
                    load,
                    asks,
                    &waits,
                    &mut attended,
                    &mut phases,
                );
                Flags::stop(control);
                let _ = telling.recv();
                let (peer, rounds) = peer.done();
                let stopped = peer.stop();
                let placed = placed.map_err(|error| format!("the load's seat: {error}"));
                (phases, rounds, ran.and(placed).and(stopped).err())
            })
        });
        let ending = Ending(told, &over);
        let report = owned();
        drop(ending);
        let loaded = loading.join();
        let (phases, rounds, cut) = loaded.map_err(|_| "the load's thread panicked".to_owned())?;
        let tenure = Tenure {
            report,
            phases,
            cut,
        };
        Ok((tenure, rounds))
    })
}

/// Tells the load that the owner's life has ended, also where that life unwinds.
struct Ending<'o>(SyncSender<()>, &'o AtomicBool);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.1.store(true, Ordering::Release);
        let _ = self.0.try_send(());
    }
}

/// A load with no gate and no file of its answers.
#[cfg(test)]
pub(super) fn unattended<'b>() -> Beside<'b> {
    Beside {
        step: None,
        limit_ns: u64::MAX,
        answers: None,
    }
}

/// A send that begins later than this behind its planned instant is late.
pub(super) const fn late_ns(kind: DeviceKind) -> u64 {
    match kind {
        DeviceKind::Hdd => 1_000_000,
        DeviceKind::Nvme => 10_000,
        DeviceKind::Ebs => 5_000,
    }
}

/// What the peers run over a drive of `kind`. Over a rotating disk no body lies ahead of its fill, so a fill's time there
/// holds every byte's way into the owner's memory.
pub(super) fn form_of(ahead: bool, kind: DeviceKind) -> Form {
    match kind {
        _ if !ahead => Form::Client,
        DeviceKind::Hdd => Form::Unlaid,
        DeviceKind::Ebs | DeviceKind::Nvme => Form::Laid,
    }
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
/// one. The owner's core and each peer thread's core run no other thread of the run. A session of the peer has a
/// thread of its own where two processors are left behind it for the checks and the lane.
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
    let mut peers = Vec::new();
    for _ in 0..PEERS {
        let Some(peer) = free.last().copied() else {
            break;
        };
        let held = core(peer)?;
        let left: Vec<usize> = (free.iter().copied())
            .filter(|cpu| !held.contains(cpu))
            .collect();
        if left.len() < BESIDE_A_PEER {
            break;
        }
        free = left;
        peers.push(peer);
    }
    if peers.is_empty() {
        return Err("seats: no processor is left for the peer".to_owned());
    }
    Ok(Seats {
        owner: Some(owner),
        recovery: CpuSet::from_cpus(&free).ok_or("seats: a processor is beyond the mask")?,
        node,
        peers,
        form: Form::Laid,
        watch: Watch::None,
    })
}

struct Lives {
    lived: Vec<(Tenure<Report>, bool)>,
    asked: usize,
    samples: Option<Samples>,
    left_out: Option<u64>,
    boot: String,
}

type Asked<'g> = (&'g Phases, &'g Tape, Option<&'g mut Step>);

fn turn(
    turned: &Turned,
    bench: &mut Bound<'_, '_>,
    (phases, tape, mut step): Asked<'_>,
    var: Var<'_>,
) -> Result<Lives, String> {
    let (env, bytes) = (bench.env, bench.bytes);
    let cpus = phases
        .shape
        .cpus
        .ok_or("recovery-cpus: the shape states none")?;
    if let Some(cpu) = turned.turn_cpu.filter(|cpu| *cpu != cpus.owner()) {
        return Err(format!(
            "{}: {cpu}: the run took processor {} for its turn",
            Reader::name(TURN_CPU),
            cpus.owner()
        ));
    }
    let (lock, _) = bench.sessions.lent();
    let lock = &lock.0;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    let boot = mappings.boot;
    let mapped = turned.called.held(mappings.nvme, &tape.header().kind)?;
    let record = LocalSource::local(lock).map_err(|error| {
        format!(
            "the host-local record: {error:?}: lay it with the gated prepare of the device's kind"
        )
    })?;
    let instance = InstanceId::new(&record.binding().instance);
    let instance = instance.ok_or("the host-local record's instance names no record")?;
    let host = crate::bind::Host::system();
    let node = |cpu| super::binding::node_of(cpu);
    let seats = Seats {
        form: form_of(turned.ahead, mapped.kind),
        watch: turned.watch,
        ..seated(cpus.owner(), cpus.recovery(), &node, &core)?
    };
    let largest = phases.shape.classes.iter().map(|class| class.body).max();
    let sizes = Sizes {
        volume_bytes: bytes,
        keys_max: (phases.shape.keys.checked_add(turned.keys_above))
            .ok_or("the keys above the population pass u64")?,
        object_bytes: largest.ok_or("the shape states no class")? as u64,
        engine_bytes: turned.engine_bytes,
        rates: turned.rates,
    };
    let state = lock.directory().anchored();
    let plan = Plan::of(&sizes, &mapped, (&state, instance), seats, turned.store_ms)?;
    let plan = plan.listing(turned.listing_ms)?;
    let store = Behind::new(turned.store_ms);
    let clock = Provider::named(var)?;
    let marks = Marks::laid(&state).map_err(|error| format!("the watermark's file: {error}"))?;
    let classes = phases.shape.classes.clone();
    let largest = classes.iter().map(Class::staged).max().unwrap_or(0);
    let pool = Pool::drawn(tape.header().seed, largest, RUN_BYTES)
        .ok_or("the load: no memory for the bodies")?;
    let sections = turned
        .road
        .and_then(Road::plays)
        .map(|plays| Sections::of(tape, phases.saturation_s, plays, phases.full));
    let sections = sections.transpose()?;
    let gets: Vec<_> = match sections {
        Some(_) => tape.saturation().to_vec(),
        None => (tape.open().iter())
            .filter(|row| row.request.op == super::ops::Op::Get)
            .copied()
            .collect(),
    };
    let load = Load::new(
        tape.load(),
        &gets,
        classes,
        pool,
        turned.compare,
        late_ns(plan.mapped().kind),
    )?;
    let mut load = match turned.young_keys {
        Some(keys) => load.youngest(keys)?,
        None => load,
    };
    if phases.full {
        let above = tape.open().iter().map(|row| row.request.key).max();
        load = load.filling(above.map_or(0, |key| key.saturating_add(1)));
    }
    let sends = turned.sends;
    let pace = Pace::Closed;
    let mut fresh = vec![Ask::Standing];
    match turned.asks.is_empty() {
        true => fresh.extend([
            Ask::Hits { pace, sends },
            Ask::Fills {
                pace,
                sends,
                passes: 0,
            },
        ]),
        false => fresh.extend(&turned.asks),
    }
    let warm = [Ask::Hits { pace, sends }];
    let restart = match turned.road {
        Some(Road::Restart { fills }) => Some(restarted(fills)),
        _ => None,
    };
    let named = sections.as_ref().map(Sections::asks);
    let taped: Option<Vec<Ask<'_>>> =
        (named.as_ref()).map(|named| named.iter().map(|&(_, ask)| ask).collect());
    let planned = match (&taped, &restart) {
        (Some(taped), _) => vec![(1, taped.as_slice())],
        (None, Some((ahead, behind))) => vec![(1, &ahead[..]), (2, &behind[..])],
        (None, None) => vec![(1, &fresh[..]), (2, &warm[..])],
    };
    let (asked, mut lives, mut sampled) = (planned.len(), Vec::new(), None);
    for (incarnation, asks) in planned {
        // The assignment is checked against the instance at each start, and a session ends after 60 s.
        let imds = Imds::connect(60);
        let metadata: &dyn Metadata = match &imds {
            Ok(imds) => imds,
            Err(error) => {
                noted("instance metadata", &error.kind());
                &Unanswered
            }
        };
        let custody = Custody {
            env,
            lock,
            host: &host,
            metadata,
            bytes,
            clock,
        };
        let control = Control::default();
        let (card, far, wires) = Card::laid(&plan);
        let (mut started, mut unstopped) = (Vec::new(), false);
        let kept = (turned.answers.as_ref()).map(|dir| dir.join(format!("life-{incarnation}")));
        if let Some(dir) = &kept {
            let made = std::fs::create_dir(dir);
            made.map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        let attended = Beside {
            step: step.as_deref_mut(),
            limit_ns: phases.limit_us.saturating_mul(1_000),
            answers: kept.as_deref(),
        };
        let owned = || {
            let grounds = (&store, &marks);
            let driven = drive(&custody, &plan, grounds, &card, &control, incarnation);
            (started, unstopped) = (driven.started, driven.unstopped);
            driven.report
        };
        let laid = (far, wires);
        let loaded = (&mut load, asks, attended);
        let tenure = played(&control, laid, loaded, plan.seats(), owned, named.is_some());
        bench.started.extend(started);
        bench.unstopped |= unstopped;
        let (mut tenure, rounds) = tenure?;
        if let Some(named) = &named {
            let to = (tape.header(), phases.run.as_str(), phases.samples_limit);
            sampled = Some(samples(to, named, load.classes(), &rounds)?);
        }
        if let Ok(report) = &tenure.report {
            logged(report, &mut tenure.phases);
            load.stopped(report.evicted_behind("held", &tenure.phases));
        }
        let failed = tenure.phases.iter().any(|phase| phase.failed.is_some());
        let closed = tenure
            .report
            .as_ref()
            .is_ok_and(|report| report.closed_cleanly);
        let whole = closed && tenure.cut.is_none();
        lives.push((tenure, whole && !failed));
        // A late phase fails the run, and the next life still runs behind it.
        if !whole {
            break;
        }
    }
    Ok(Lives {
        lived: lives,
        asked,
        samples: sampled,
        left_out: sections.as_ref().map(Sections::left_out),
        boot,
    })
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

/// The record of one life. A life with no report, or with one that the record refuses, states why.
pub(super) fn said(
    turned: &Turned,
    (life, left_out, boot): (usize, Option<u64>, &str),
    tenure: Tenure<Report>,
) -> (bool, serde_json::Value) {
    let Tenure {
        report,
        mut phases,
        cut,
    } = tenure;
    let zeroed = turned.zeroed.map_or("not stated".into(), Into::into);
    let hosts = (turned.called.hosts).map_or("not stated".into(), Into::into);
    let build = super::shipped::build(turned.commit.as_deref());
    let laid = (report.as_ref()).is_ok_and(|report| report.seats["peers_run"] == Form::Laid.word());
    let begins = match laid {
        true => "at its BEGIN, every fragment ready",
        false => "at its BEGIN",
    };
    let base = [
        ("attached_hosts", hosts),
        ("life", life.into()),
        ("build", build),
        ("boot_id", boot.into()),
        ("zeroed_prefix_bytes", zeroed),
        ("compare", turned.compare.word().into()),
        ("turn", "plan".into()),
        ("arrival", "in the turn".into()),
        ("begins", begins.into()),
        ("bodies", "packets".into()),
    ];
    let base = base.map(|(name, value): (_, serde_json::Value)| (name.to_owned(), value));
    let mut base = serde_json::Map::from_iter(base);
    if let Some(gets) = left_out {
        base.insert("gets_left_out".to_owned(), gets.into());
    }
    let mut unmade = base.clone();
    let ended_by = report.as_ref().map(|report| report.ended_by.clone()).ok();
    let made = report.and_then(|report| {
        let owner = serde_json::to_value(report).map_err(|error| error.to_string())?;
        loads::record(base, &turned.said, &owner, &mut phases, cut.as_deref())
            .map_err(|why| format!("{why}; the owner's report: {owner}"))
    });
    match made {
        Ok(record) => (record["exit"] == 0, record),
        Err(why) => {
            unmade.insert("failed".to_owned(), why.into());
            unmade.insert("ended_by".to_owned(), ended_by.into());
            unmade.insert("cut".to_owned(), cut.into());
            (false, unmade.into())
        }
    }
}

/// The run of the product's owner over `bench`, and `None` where the command's words name no such owner.
pub(crate) fn ran(
    bench: &mut Bound<'_, '_>,
    (phases, tape, step): Asked<'_>,
    var: Var<'_>,
) -> Option<Ran> {
    let turned = asked(var).transpose()?;
    let turned = turned.map(|turned| turned.over(phases.full));
    let lived = turned.and_then(|turned| {
        let lives = turn(&turned, bench, (phases, tape, step), var)?;
        Ok((turned, lives))
    });
    let (mut sampled, mut records) = (None, Vec::new());
    let cut = match lived {
        Ok((turned, lives)) => {
            sampled = lives.samples;
            let left_out = lives.left_out;
            let mut whole = lives.lived.len() == lives.asked;
            for (at, (tenure, clean)) in lives.lived.into_iter().enumerate() {
                let (passed, stated) = said(&turned, (at + 1, left_out, &lives.boot), tenure);
                whole &= clean && passed;
                let line = stated.to_string();
                let _ = super::measure::tagged(&mut super::tools::Printed, SHIPPED, &line);
                records.push(stated);
            }
            (!whole).then(|| Cut::new("a life of the shipped owner failed or did not close clean"))
        }
        Err(why) => Some(Cut::new(why)),
    };
    Some(Ran {
        samples: sampled.unwrap_or_else(|| Samples::bounded(phases.samples_limit)),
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
        shipped: Some(Shipped::of(&records)),
        cut,
    })
}
