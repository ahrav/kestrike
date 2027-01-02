super::binding::head_form! {
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::Scope;

use super::clocked::Provider;
use super::commands::Var;
use super::device::{Bound, noted};
use super::inputs::{Inputs, Reader, Workload, volume_rates};
use super::loads::{
    self, Answer, Ask, Begins, Beside, Flags, Life, Load, Pace, Planned, Running, SENDS_MOST, Said, Stated,
    Tenure, Waits,
};
use super::loads_tape::{Marked, Played, Road, Round, Sections, restarted, samples};
use super::memory::{Far, PEERS};
use super::ops::{Class, Compare, Pool, RUN_BYTES};
use super::owner::Cut;
use super::peer::{Prepares, Form, LaidLines, Peer, Setup, TTL_MS, Watch, Wire};
use super::phases::{Plan as Phases, Ran, Step};
use super::samples::Samples;
use super::shipped::{
    Behind, Card, Control, Custody, ENGINE_BYTES, Marks, Plan, Report, STORE_MS, Seats, Sizes,
    drive, uncheckpointed,
};
use self::sealed::{Lived, Order};
use super::tape::{Header, Tape};
use super::timed::Row;
use super::tools::{Pinned, Tools};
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
pub(super) struct Turned {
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
    lines: LaidLines,
    /// Whether the first peer thread changes one byte of one laid body in each paced phase.
    changes: bool,
    prepares: Prepares,
    ttl_ms: u32,
    turn_cpu: Option<u32>,
    commit: Option<String>,
    pub(super) several: Option<Several>,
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

    /// The plan of the run's one owner, or of owner `of` among several, with the run's store and listing.
    pub(super) fn plan(
        &self,
        sizes: &Sizes,
        mapped: &NvmeBinding,
        placed: (&std::path::Path, InstanceId),
        seats: Seats,
        of: Option<(u8, u8)>,
    ) -> Result<Plan, String> {
        let plan = match of {
            Some(of) => Plan::of_owner(sizes, mapped, placed, seats, self.store_ms, of),
            None => Plan::of(sizes, mapped, placed, seats, self.store_ms),
        };
        plan?.listing(self.listing_ms)
    }
}

fn turn_cpu(var: Var<'_>) -> Result<Option<u32>, String> {
    let limit = spdk_sys::RTE_MAX_LCORE;
    let cpu = counted(&Reader(var), TURN_CPU, 0..=u64::from(limit) - 1)?;
    Ok(cpu.and_then(|cpu| u32::try_from(cpu).ok()))
}

fn counted(
    reader: &Reader<'_>,
    name: &str,
    bounds: RangeInclusive<u64>,
) -> Result<Option<u64>, String> {
    let count = (reader.set(name)?)
        .map(|_| reader.number(name))
        .transpose()?;
    let rule = format!("{} to {}", bounds.start(), bounds.end());
    let held = |count| Reader::held(name, count, &rule, bounds.contains(&count));
    count.map_or(Ok(()), held).map(|()| count)
}

/// Refuses a run of several owners in the boot of a run on the same state directory that gave no word of its controller.
/// One owner's start may lift that mark behind its own proof of a quiet controller. A start of several takes a reboot.
pub(super) fn unmarked(var: Var<'_>, boot: &dyn Fn() -> Option<String>) -> Result<(), String> {
    if Several::asked(var)?.is_none() {
        return Ok(());
    }
    let state = Reader(var).path("STATE")?;
    let boot = boot().ok_or("the host's boot is unread")?;
    let refused = |why| format!("{}: {why}", state.display());
    super::measure::marked(&state, &boot).map_err(refused)
}

/// Moves the calling thread to the processor that the run's words name for the owner's turn. The thread's permitted
/// processors stay as they were.
pub(crate) fn stand(var: Var<'_>) -> Result<(), String> {
    let boot = || Some(crate::bind::Host::system().instance_and_boot()?.1);
    unmarked(var, &boot)?;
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
const LAID: &str = "LAID";
const CHANGED: &str = "CHANGED_BYTE";
const PREPARES: &str = "PREPARES";
const TTL: &str = "TTL_S";
/// What each phase of a run with the word `CHANGED_BYTE` states where nothing else failed it.
pub(super) const NO_ROW: &str = "no row: the run changes one byte of a laid body";
const SERIAL: &str = "ADMITTED_SERIAL";
const CAPACITY: &str = "CAPACITY_BYTES";
const HOSTS: &str = "ATTACHED_HOSTS";
const TARGETS: &str = "TARGETS";
const KINDS: &str = "the cell starts it on the kinds ebs, nvme and hdd alone";
const NO_OWNER: &str = "the product's owner starts in a lab build of this program alone";

/// Holds each word of `BESIDE_PRODUCT` of `cell/inputs.rs` to the constant by which this file reads that word, in the list's order. The list states the words themselves, since the start tree compiles that file and none of this one, so a word that changes on one side alone fails the head form's build here.
const _: () = {
    let own = [
        STORE,
        LISTING,
        SENDS,
        Ask::VARIABLE,
        PLAYS,
        YOUNG,
        ABOVE,
        ENGINE,
        ANSWERS,
        ZEROED,
        TRIMMED,
        BESIDE,
        PEER,
        WATCH,
        LAID,
        CHANGED,
        PREPARES,
        TTL,
        CAPACITY,
        HOSTS,
        OWNERS,
        OWNERS_STATE,
        OWNERS_SEATS,
        OWNERS_RECORD,
    ];
    let listed = super::inputs::BESIDE_PRODUCT;
    assert!(own.len() == listed.len());
    let mut at = 0;
    while at < own.len() {
        let (word, stated) = (own[at].as_bytes(), listed[at].as_bytes());
        assert!(word.len() == stated.len());
        let mut byte = 0;
        while byte < word.len() {
            assert!(word[byte] == stated[byte]);
            byte += 1;
        }
        at += 1;
    }
};

const STANDING: [&str; 6] = [
    "SHAPE",
    "ENDS",
    "FILLS_IN_FLIGHT",
    "GETS_IN_FLIGHT",
    "JOURNAL",
    "BODIES",
];
const LIVES: [u64; 2] = [1, 2];

fn life_dir(dir: &Path, life: u64) -> PathBuf {
    dir.join(format!("life-{life}"))
}

fn answering(dir: String) -> Result<PathBuf, String> {
    let dir = Reader::absolute(ANSWERS, dir)?;
    let vacant = |life| {
        let read = std::fs::symlink_metadata(life_dir(&dir, life));
        read.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    let free = dir.is_dir() && LIVES.into_iter().all(vacant);
    let rule = "an existing directory with no entry life-1 or life-2";
    Reader::held(ANSWERS, dir.display(), rule, free)?;
    Ok(dir)
}

/// The words of `var` send the run to the product's owner over the workload's tape.
pub(super) fn plays(var: Var<'_>) -> bool {
    let named = var(&Reader::name(OWNER));
    named.is_some_and(|word| word == PRODUCT) && var(&Reader::name(PLAYS)).is_some()
}
const OWNERS: &str = "OWNERS";
const OWNERS_STATE: &str = "OWNERS_STATE";
const OWNERS_SEATS: &str = "OWNERS_SEATS";
const OWNERS_RECORD: &str = "OWNERS_RECORD";

/// The words of a run of several owners of one local drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Several {
    pub(super) state: PathBuf,
    pub(super) seats: Vec<Seated>,
    pub(super) record: PathBuf,
}

/// One owner's processors: its turn's, those of its lane, its recovery and its checks, its peers', and its watcher's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seated {
    pub(super) turn: u32,
    pub(super) recovery: Vec<usize>,
    pub(super) peers: Vec<usize>,
    pub(super) watcher: Option<usize>,
}

const SEATS_RULE: &str = "one part an owner, parted by semicolons, each <turn>/<lane, recovery and checks>/<peers>, or in every part /<watcher> behind it, with processors and spans as 5-10 parted by commas, and each processor of the run named once, but a watcher's by two owners at most and one whole set for the lane, recovery and checks by four at most";
/// Hits below a page hand no bytes to the checking threads, so the lanes and the checks of four owners may stand on one set.
const SET_OWNERS: usize = 4;
const OWNERS_RULE: &str =
    "2 to 8, beside OWNERS_STATE, OWNERS_SEATS and OWNERS_RECORD and without PLAYS";
const WATCHERS_RULE: &str =
    "none or second beside several owners, and unset where OWNERS_SEATS names each owner's watcher";

fn processor(word: &str) -> Option<usize> {
    let cpu = word.parse::<usize>().ok()?;
    (cpu.to_string() == word).then_some(cpu)
}

fn processors(word: &str) -> Option<Vec<usize>> {
    let mut named = Vec::new();
    for part in word.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let span = processor(first)?..=processor(last)?;
        let most = CpuSet::from_cpus(&[*span.end()]).is_some();
        if span.is_empty() || !most {
            return None;
        }
        named.extend(span);
    }
    Some(named)
}

impl Seated {
    fn worded(word: &str) -> Option<Self> {
        let mut parts = word.split('/');
        let turn = u32::try_from(processor(parts.next()?)?).ok()?;
        let (recovery, peers) = (processors(parts.next()?)?, processors(parts.next()?)?);
        let watcher = match parts.next() {
            Some(word) => Some(processor(word)?),
            None => None,
        };
        parts.next().is_none().then_some(Self {
            turn,
            recovery,
            peers,
            watcher,
        })
    }

    /// The processors that no other owner may name.
    fn own(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(self.turn as usize).chain(self.peers.iter().copied())
    }

    #[cfg(any(test, kestrike_lab))]
    fn named(&self) -> impl Iterator<Item = usize> + '_ {
        self.own().chain(self.recovery.iter().copied())
    }

    /// The threads of this owner over a drive of `kind`, with the run's word for the watcher where its part names none.
    #[cfg(any(test, kestrike_lab))]
    pub(super) fn seats(&self, turned: &Turned, kind: DeviceKind) -> Result<Seats, String> {
        let recovery = CpuSet::from_cpus(&self.recovery);
        Ok(Seats {
            owner: Some(self.turn),
            recovery: recovery.ok_or("a processor is beyond the affinity mask")?,
            node: super::binding::node_of(self.turn),
            peers: self.peers.clone(),
            form: form_of(turned.ahead, kind),
            watch: self.watcher.map_or(turned.watch, Watch::At),
            lines: turned.lines,
            changes: turned.changes,
            prepares: turned.prepares,
            ttl_ms: turned.ttl_ms,
        })
    }
}

impl Several {
    /// Reads the words of a run of several owners, and `None` where one owner runs.
    ///
    /// At its end the run replaces a regular file at the record's path in full. So the reader refuses a record path in or below the path of `STATE`, where that word is set, or of `OWNERS_STATE`, below which each owner's state directory stands. It compares the paths by their components as given and opens no file: it follows no link, and it refuses a `..` component in either of the owners' two paths. A state directory of another run of the cell is the caller's to keep apart, and so is a path that reaches one of this run's directories under another name: the writer follows a link in the path's parent.
    fn asked(var: Var<'_>) -> Result<Option<Self>, String> {
        let reader = Reader(var);
        let refused = |name: &str, said: &str, rule: &str| Reader::refused(name, said, rule);
        let Some(count) = reader.set(OWNERS)? else {
            let beside = [OWNERS_STATE, OWNERS_SEATS, OWNERS_RECORD];
            let alone = beside
                .iter()
                .find(|name| var(&Reader::name(name)).is_some());
            return alone.map_or(Ok(None), |name| {
                Err(format!("{}: set with no OWNERS", Reader::name(name)))
            });
        };
        if count == "1" {
            return Ok(None);
        }
        let owners = processor(&count).filter(|owners| (2..=8).contains(owners));
        let owners = owners.filter(|_| var(&Reader::name(PLAYS)).is_none());
        let owners = owners.ok_or_else(|| refused(OWNERS, &count, OWNERS_RULE))?;
        let word = reader.text(OWNERS_SEATS)?;
        let seats: Option<Vec<Seated>> = word.split(';').map(Seated::worded).collect();
        let mut held = std::collections::BTreeSet::new();
        let seats = seats.filter(|seats| {
            let watched = seats.iter().filter(|seat| seat.watcher.is_some()).count();
            let mut sets = std::collections::BTreeMap::<&[usize], usize>::new();
            for seat in seats {
                *sets.entry(&seat.recovery).or_default() += 1;
            }
            seats.len() == owners
                && (watched == 0 || watched == owners)
                && sets.values().all(|owners| *owners <= SET_OWNERS)
                && (sets.keys().copied().flatten().copied())
                    .chain(seats.iter().flat_map(Seated::own))
                    .all(|cpu| held.insert(cpu))
                && seats.iter().filter_map(|seat| seat.watcher).all(|cpu| {
                    let owners = seats.iter().filter(|seat| seat.watcher == Some(cpu));
                    owners.count() <= 2 && !held.contains(&cpu)
                })
        });
        let absolute = |name: &str| {
            let path = PathBuf::from(reader.text(name)?);
            let upward = |part| part == std::path::Component::ParentDir;
            let named = path.is_absolute() && path.file_name().is_some();
            let whole = named && !path.components().any(upward);
            let rule = "an absolute path that ends in a name and holds no .. component";
            whole
                .then_some(path.clone())
                .ok_or_else(|| refused(name, &path.display().to_string(), rule))
        };
        let seats = seats.ok_or_else(|| refused(OWNERS_SEATS, &word, SEATS_RULE))?;
        if let Some(watch) = reader.set(WATCH)? {
            let shared = Watch::worded(&watch).is_none_or(|watch| matches!(watch, Watch::At(_)));
            if shared || seats[0].watcher.is_some() {
                return Err(refused(WATCH, &watch, WATCHERS_RULE));
            }
        }
        let (state, record) = (absolute(OWNERS_STATE)?, absolute(OWNERS_RECORD)?);
        let cell = reader.set("STATE")?;
        let cell = cell.map(|text| Reader::absolute("STATE", text)).transpose()?;
        let inside = (cell.iter().chain([&state])).any(|dir| record.starts_with(dir));
        let rule = "a path neither in nor below that of STATE or of OWNERS_STATE";
        Reader::held(OWNERS_RECORD, record.display(), rule, !inside)?;
        Ok(Some(Self {
            state,
            seats,
            record,
        }))
    }
}

pub(super) fn asked(var: Var<'_>) -> Result<Option<Turned>, String> {
    let reader = Reader(var);
    let set = |names: &[&'static str]| {
        let set = |name: &&str| var(&Reader::name(name)).is_some();
        names.iter().copied().find(set).map(Reader::name)
    };
    let product = format!("{}={PRODUCT}", Reader::name(OWNER));
    let Some(word) = reader.set(OWNER)? else {
        return reader.unowned().map(|()| None);
    };
    Reader::held(OWNER, &word, "the one word is product", word == PRODUCT)?;
    Reader::held(OWNER, &word, NO_OWNER, super::shipped::STARTS)?;
    super::shipped::built_here()?;
    if let Some(name) = set(&STANDING) {
        return Err(format!("{name}: no word beside {product}"));
    }
    let count = |name: &str, bounds| counted(&reader, name, bounds);
    let any = 0..=u64::MAX;
    let trimmed = count(TRIMMED, any.clone())?.ok_or_else(|| {
        let name = Reader::name(TRIMMED);
        format!("{name} is not set: the bytes written to the drive since its last trim")
    })?;
    let beside = match reader.set(BESIDE)? {
        None => serde_json::json!("not measured"),
        Some(text) => serde_json::from_str(&text)
            .map_err(|_| Reader::refused(BESIDE, &text, "a JSON value"))?,
    };
    let road = reader
        .set(PLAYS)?
        .map(|said| Road::worded(&said).ok_or_else(|| Reader::refused(PLAYS, &said, Road::RULE)));
    let road = road.transpose()?;
    if let Some(name) = road.and_then(|_| set(&[SENDS, Ask::VARIABLE])) {
        let plays = Reader::name(PLAYS);
        return Err(format!(
            "{name}: no word beside {plays}, whose word states the sends"
        ));
    }
    let sealed = matches!(road, Some(Road::Sealed { .. }));
    if sealed {
        let plays = Reader::name(PLAYS);
        let others = [YOUNG, ANSWERS, CHANGED, OWNERS, PEER, WATCH, "STEP"];
        if let Some(name) = set(&others) {
            return Err(format!("{name}: no word beside {plays}=sealed:<gets>"));
        }
        if var(&Reader::name(TARGETS)).is_none() {
            let name = Reader::name(TARGETS);
            return Err(format!("{name}: unset: {plays}=sealed:<gets> states each measure that this file names"));
        }
        if var(&Reader::name(ABOVE)).is_none() {
            let name = Reader::name(ABOVE);
            return Err(format!("{name}: unset: {plays}=sealed:<gets> lays keys that an owner sized for them alone evicts, and sealed-order.md states the count for each kind"));
        }
    }
    let peer = reader.set(PEER)?;
    let ahead = match peer.as_deref() {
        None | Some("ahead") => true,
        Some("client") => false,
        Some(other) => return Err(Reader::refused(PEER, other, "ahead or client")),
    };
    let life = match road {
        Some(Road::Tape(_)) => Life::Fresh,
        Some(Road::Restart { .. } | Road::Sealed { .. }) | None => Life::Asked,
    };
    Ok(Some(Turned {
        store_ms: count(STORE, any.clone())?.unwrap_or(STORE_MS),
        listing_ms: count(LISTING, 0..=1_000)?.unwrap_or(0),
        sends: count(SENDS, 1..=SENDS_MOST)?.unwrap_or(20_000),
        asks: Ask::named(var)?,
        young_keys: count(YOUNG, 1..=u64::MAX)?,
        engine_bytes: count(ENGINE, any.clone())?.unwrap_or(ENGINE_BYTES),
        keys_above: count(ABOVE, any.clone())?.unwrap_or(0),
        zeroed: count(ZEROED, any)?,
        answers: reader.set(ANSWERS)?.map(answering).transpose()?,
        said: Said::checked(trimmed, Some(beside))?.of(life),
        road,
        ahead,
        changes: match reader.set(CHANGED)?.as_deref() {
            None => false,
            Some("1") => true,
            Some(other) => return Err(Reader::refused(CHANGED, other, "1")),
        },
        prepares: match reader.set(PREPARES)? {
            None => Prepares::Authority,
            Some(said) => Prepares::worded(&said)
                .ok_or_else(|| Reader::refused(PREPARES, &said, Prepares::RULE))?,
        },
        ttl_ms: count(TTL, 1..=u64::from(u32::MAX / 1000))?.map_or(TTL_MS, |s| s as u32 * 1000),
        compare: match reader.set(Compare::VARIABLE)? {
            None if sealed => Compare::Whole,
            None => Compare::Edges,
            Some(said) if sealed && said != Compare::Whole.word() => {
                let rule = "whole beside PLAYS=sealed:<gets>, since a sealed row is read under the whole compare";
                return Err(Reader::refused(Compare::VARIABLE, &said, rule));
            }
            Some(_) => Compare::named(var)?,
        },
        lines: match reader.set(LAID)? {
            None => LaidLines::Cache,
            Some(said) => LaidLines::worded(&said)
                .ok_or_else(|| Reader::refused(LAID, &said, LaidLines::RULE))?,
        },
        turn_cpu: turn_cpu(var)?,
        watch: match reader.set(WATCH)? {
            None => Watch::None,
            Some(said) => {
                Watch::worded(&said).ok_or_else(|| Reader::refused(WATCH, &said, Watch::RULE))?
            }
        },
        commit: reader.set("COMMIT")?,
        several: Several::asked(var)?,
        rates: volume_rates(var)?,
        called: Called {
            serial: reader.set(SERIAL)?,
            capacity: count(CAPACITY, 1..=u64::MAX)?,
            hosts: count(HOSTS, 1..=u64::MAX)?,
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

pub(crate) fn several_named(var: Var<'_>) -> Result<bool, String> {
    Ok(asked(var)?.is_some_and(|turned| turned.several.is_some()))
}

pub(super) fn metadata() -> Box<dyn Metadata> {
    match Imds::connect(60) {
        Ok(imds) => Box::new(imds),
        Err(error) => {
            noted("instance metadata", &error.kind());
            Box::new(Unanswered)
        }
    }
}

impl Turned {
    fn seated_on(&self, phases: &Phases) -> Result<(), String> {
        let took = phases.shape.cpus.map(|cpus| cpus.owner());
        let (Some(cpu), Some(took)) = (self.turn_cpu, took) else {
            return Ok(());
        };
        let rule = format!("the run took processor {took} for its turn");
        Reader::held(TURN_CPU, cpu, &rule, cpu == took)
    }

    /// Holds the processors of a run that names its turn to the turn's memory node, where `node_of` gives each one's.
    /// The run's one owner takes its other threads from `rest`. Several owners have seats of their own.
    ///
    /// # Errors
    ///
    /// The first processor of `rest` that lies off that node, and their count.
    pub(super) fn on_one_node(
        &self,
        rest: CpuSet,
        node_of: &dyn Fn(u32) -> Option<u32>,
    ) -> Result<(), String> {
        let Some(turn) = self.turn_cpu.filter(|_| self.several.is_none()) else {
            return Ok(());
        };
        let node = node_of(turn);
        let far = |cpu: &usize| u32::try_from(*cpu).map_or(true, |cpu| node_of(cpu) != node);
        let far: Vec<usize> = rest.cpus().filter(far).collect();
        let rule = |first: &usize| {
            let node = node.map_or("none".to_owned(), |node| node.to_string());
            let count = far.len();
            format!("each processor of the run on its node, {node}: {count} lie off it, {first} the first")
        };
        let rule = far.first().map(rule).unwrap_or_default();
        Reader::held(TURN_CPU, turn, &rule, far.is_empty())
    }

    fn sizes(&self, phases: &Phases, volume_bytes: u64) -> Result<Sizes, String> {
        let largest = phases.shape.classes.iter().map(|class| class.body).max();
        Ok(Sizes {
            volume_bytes,
            keys_max: (phases.shape.keys.checked_add(self.keys_above))
                .ok_or("the keys above the population pass u64")?,
            object_bytes: largest.ok_or("the shape states no class")? as u64,
            engine_bytes: self.engine_bytes,
            rates: self.rates,
        })
    }

    /// The pages of 2 MiB that the arenas of the run's owners take, and those of them on the node of the calling
    /// thread's processor. Each of several owners binds its arena to the node of its own turn, so none is counted there.
    fn held(
        &self,
        phases: &Phases,
        volume_bytes: u64,
        kind: &str,
    ) -> Result<(u64, u64), String> {
        self.seated_on(phases)?;
        let rows = crate::bind::Host::system().identity_rows();
        let row = DeviceKind::parse(kind)
            .and_then(|kind| rows.into_iter().find(|row| row.kind == kind))
            .ok_or_else(|| Reader::refused(OWNER, PRODUCT, KINDS))?;
        self.called.whole(kind)?;
        if let Some(young) = self.young_keys {
            let laid = phases.shape.keys;
            let rule = format!("at most the {laid} keys that the workload lays");
            Reader::held(YOUNG, young, &rule, young <= laid)?;
        }
        let first = (self.several.as_ref()).map(|several| (several.seats.len() as u8, 0));
        let mut names = vec![STORE, ENGINE, ABOVE];
        names.extend(first.map(|_| OWNERS));
        let names = names.into_iter().map(Reader::name).collect::<Vec<_>>();
        let refused = |why: String| format!("{}: {why}", names.join(", "));
        let planned = NvmeBinding {
            volume: "vol-00000000000000".to_owned(),
            bdf: String::new(),
            nsid: 1,
            sector_size: 4096,
            capacity: volume_bytes.saturating_mul(first.map_or(1, |(owners, _)| u64::from(owners))),
            original_driver: String::new(),
            original_override: None,
            kind: row.kind,
            serial: String::new(),
            pci: row.identity.pci,
        };
        let instance = InstanceId::new("i-00000000").ok_or("the plan's instance")?;
        let recovery = phases
            .shape
            .cpus
            .map_or(CpuSet::empty(), |cpus| cpus.recovery());
        self.on_one_node(recovery, &super::binding::node_of)?;
        let seats = Seats {
            owner: None,
            recovery,
            node: None,
            peers: Vec::new(),
            form: form_of(self.ahead, row.kind),
            watch: self.watch,
            lines: self.lines,
            changes: self.changes,
            prepares: self.prepares,
            ttl_ms: self.ttl_ms,
        };
        let sizes = self.sizes(phases, volume_bytes).map_err(refused)?;
        let at = (Path::new("/"), instance);
        let plan = self.plan(&sizes, &planned, at, seats, first);
        let backing = plan.and_then(|plan| plan.product().backing());
        let pages = backing.map_err(refused)?.div_ceil(2 << 20);
        Ok(match first {
            Some((owners, _)) => (pages.saturating_mul(u64::from(owners)), 0),
            None => (pages, pages),
        })
    }
}

pub(crate) fn owner_worded(var: Var<'_>) -> Result<(), String> {
    asked(var).map(drop)
}

pub(crate) fn owner_planned(
    var: Var<'_>,
    (phases, bytes, kind): (&Phases, u64, &str),
) -> Result<(u64, u64), String> {
    asked(var)?.map_or(Ok((0, 0)), |turned| turned.held(phases, bytes, kind))
}

struct Unanswered;

impl Metadata for Unanswered {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotConnected.into())
    }
}

/// The peer of one life. It starts once the owner's start has sent the wire.
pub(super) struct Dialed<'s, 'e> {
    control: &'e Control,
    scope: &'s Scope<'s, 'e>,
    laid: Option<(Far, Receiver<Wire>)>,
    bodies: &'e [u8],
    classes: &'e [Class],
    cpus: Vec<usize>,
    form: Form,
    watch: Watch,
    lines: LaidLines,
    changes: bool,
    prepares: Prepares,
    ttl_ms: u32,
    peer: Option<Peer<'s>>,
}

impl<'s, 'e> Dialed<'s, 'e> {
    pub(super) fn over(
        control: &'e Control,
        scope: &'s Scope<'s, 'e>,
        laid: (Far, Receiver<Wire>),
        (bodies, classes): (&'e [u8], &'e [Class]),
        seats: &Seats,
    ) -> Self {
        Self {
            control,
            scope,
            laid: Some(laid),
            bodies,
            classes,
            cpus: seats.peers.clone(),
            form: seats.form,
            watch: seats.watch,
            lines: seats.lines,
            changes: seats.changes,
            prepares: seats.prepares,
            ttl_ms: seats.ttl_ms,
            peer: None,
        }
    }

    fn peer(&mut self) -> Result<&mut Peer<'s>, String> {
        self.peer
            .as_mut()
            .ok_or_else(|| "the peer has not started".to_owned())
    }

    pub(super) fn stop(self) -> Result<(), String> {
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
                lines: self.lines,
                changes: self.changes,
                prepares: self.prepares,
                ttl_ms: self.ttl_ms,
            };
            let started = Peer::start(self.scope, setup);
            self.peer = Some(started.map_err(|error| format!("the peer's thread: {error}"))?);
        }
        let ready = self.peer()?.ready()?;
        let unjournaled = self.control.unjournaled.load(Ordering::Acquire);
        Ok(ready && (unjournaled || self.control.journal.load(Ordering::Acquire)))
    }

    fn bound(&mut self, bound: loads::Bound) {
        if let Some(peer) = &mut self.peer {
            peer.bound(bound);
        }
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        self.peer()?.offer_from(sends, begins)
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
pub(super) fn played<R: Send>(
    control: &Control,
    laid: (Far, Receiver<Wire>),
    (load, asks, attended): (&mut Load, &[Ask<'_>], Beside<'_>),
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
    #[cfg(test)]
    let seat = loads::turns::another();
    std::thread::scope(|threads| {
        let (bodies, classes) = (&bodies, &classes);
        let loading = threads.spawn(move || {
            #[cfg(test)]
            if seat.is_some() {
                loads::turns::hold(seat);
            }
            let placed = match seats.peers.is_empty() {
                true => Ok(()),
                false => seats.recovery.apply_current(),
            };
            std::thread::scope(|scope| {
                let marked = Marked::over(control);
                let peer = Dialed::over(control, scope, laid, (bodies, classes), seats);
                let mut peer = Played::over(&marked, peer, keep);
                let waits = Waits {
                    clock: &loads::clock,
                    wait_ns: WAIT_NS,
                };
                let mut lives = [Running {
                    flags: &marked,
                    ended,
                    peer: &mut peer,
                    load,
                    answers: attended.answers,
                    phases: Vec::new(),
                }];
                let mut gate = (attended.step, attended.limit_ns);
                let ran = loads::phased(&mut lives, asks, &waits, &mut gate);
                let [Running { phases, .. }] = lives;
                Flags::stop(control);
                #[cfg(test)]
                let _ = loads::turns::leave();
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
pub(super) struct Ending<'o>(pub(super) SyncSender<()>, pub(super) &'o AtomicBool);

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
        lines: LaidLines::Cache,
        changes: false,
        prepares: Prepares::Authority,
        ttl_ms: TTL_MS,
    })
}

struct Lives {
    lived: Vec<Tenure<Report>>,
    records: Vec<serde_json::Value>,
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
    turned.seated_on(phases)?;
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
        lines: turned.lines,
        changes: turned.changes,
        prepares: turned.prepares,
        ttl_ms: turned.ttl_ms,
        ..seated(cpus.owner(), cpus.recovery(), &node, &core)?
    };
    let mut seats = seats;
    if matches!(turned.road, Some(Road::Sealed { .. })) {
        seats.peers.truncate(1);
    }
    let sizes = turned.sizes(phases, bytes)?;
    let state = lock.directory().anchored();
    let plan = turned.plan(&sizes, &mapped, (&state, instance), seats, None)?;
    let store = Behind::new(turned.store_ms);
    let clock = Provider::named(var)?;
    let marks = Marks::laid(&state).map_err(|error| format!("the watermark's file: {error}"))?;
    let sections = turned
        .road
        .and_then(Road::plays)
        .map(|plays| Sections::of(tape, phases.saturation_s, plays, phases.full));
    let sections = sections.transpose()?;
    let cycled = sections.is_some() || matches!(turned.road, Some(Road::Sealed { .. }));
    let gets: Vec<_> = match cycled {
        true => tape.saturation().to_vec(),
        false => (tape.open().iter())
            .filter(|row| row.request.op == super::ops::Op::Get)
            .copied()
            .collect(),
    };
    let of = (plan.mapped().kind, tape.header().seed);
    let mut load = load_of(
        turned,
        (tape.load(), &gets),
        (&phases.shape.classes, above(phases, tape)),
        of,
    )?;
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
    let keeps = named.is_some() || matches!(turned.road, Some(Road::Sealed { .. }));
    let classes = &phases.shape.classes;
    let mut live = |incarnation: u64, asks: &[Ask<'_>]| -> Result<Lived, String> {
        let unread = "the clock gave no reading";
        let ahead = loads::clock().ok_or(unread)?;
        // The assignment is checked against the instance at each start, and a session ends after 60 s.
        let metadata = metadata();
        let custody = Custody {
            env,
            lock,
            host: &host,
            metadata: &*metadata,
            bytes,
            clock,
        };
        let control = Control::default();
        sealed::readied(&mut load, &control, asks)?;
        let (card, far, wires) = Card::laid(&plan);
        let (mut started, mut unstopped) = (Vec::new(), false);
        let kept = (turned.answers.as_ref()).map(|dir| life_dir(dir, incarnation));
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
        let tenure = played(&control, laid, loaded, plan.seats(), owned, keeps);
        bench.started.extend(started);
        bench.unstopped |= unstopped;
        let (mut tenure, rounds) = tenure?;
        if let Ok(report) = &tenure.report {
            logged(report, &mut tenure.phases);
            load.stopped(report.evicted_behind("held", &tenure.phases));
        }
        Ok(Lived {
            tenure,
            rounds,
            ahead,
            command: Flags::command(&control),
        })
    };
    if let Some(Road::Sealed { gets }) = turned.road {
        let order = Order::of(phases, tape, gets, turned.ttl_ms)?;
        let mut cell = Ordered {
            live: &mut live,
            uncheckpointed: &|| uncheckpointed(&plan, (&store, &marks)),
            turned,
            boot: &boot,
            judge: Judge::of(var, lock.state_dir(), phases.limit_us)?,
        };
        let keys = [phases.shape.keys, sizes.keys_max];
        let counted = cell.judge.counted(tape.header(), turned, keys)?;
        let line = counted.to_string();
        let _ = super::measure::tagged(&mut super::tools::Printed, "cell-sealed", &line);
        let to = (phases.run.as_str(), phases.samples_limit, classes.as_slice());
        let targets = cell.judge.ids.clone();
        let sealed::Played { records, samples } =
            sealed::played(&order, to, (counted, &targets), &mut cell);
        return Ok(Lives {
            lived: Vec::new(),
            records,
            samples,
            left_out: None,
            boot,
        });
    }
    let mut sampled = None;
    let mut lives = Vec::new();
    for (incarnation, asks) in planned {
        let lived = live(incarnation, asks).map(|lived| {
            let Lived {
                mut tenure, rounds, ..
            } = lived;
            if let Some(named) = &named {
                let to = (tape.header(), phases.run.as_str(), phases.samples_limit);
                match samples(to, named, classes, &rounds) {
                    Ok(samples) => {
                        let mismatched = samples.mismatched();
                        if mismatched > 0 {
                            let why = || format!("{mismatched} gets of the tape ended mismatched");
                            tenure.cut.get_or_insert_with(why);
                        }
                        sampled = Some(samples);
                    }
                    Err(why) => drop(tenure.cut.get_or_insert(why)),
                }
            }
            tenure
        });
        let lived = lived.unwrap_or_else(|why| Tenure {
            report: Err(why),
            phases: Vec::new(),
            cut: None,
        });
        let closed = (lived.report.as_ref()).is_ok_and(|report| report.closed_cleanly);
        let whole = closed && lived.cut.is_none();
        lives.push(lived);
        // A late phase fails the run, and the next life still runs behind it.
        if !whole {
            break;
        }
    }
    Ok(Lives {
        lived: lives,
        records: Vec::new(),
        samples: sampled,
        left_out: sections.as_ref().map(Sections::left_out),
        boot,
    })
}

type Living<'c> = &'c mut dyn FnMut(u64, &[Ask<'_>]) -> Result<Lived, String>;

struct Ordered<'c> {
    live: Living<'c>,
    uncheckpointed: &'c dyn Fn() -> Result<(), String>,
    turned: &'c Turned,
    boot: &'c str,
    judge: Judge,
}

impl sealed::Cell for Ordered<'_> {
    fn live(&mut self, life: u64, asks: &[Ask<'_>]) -> Result<Lived, String> {
        (self.live)(life, asks)
    }

    fn uncheckpointed(&mut self) -> Result<(), String> {
        (self.uncheckpointed)()
    }

    fn stated(&self, life: u64, tenure: Tenure<Report>) -> serde_json::Value {
        said(self.turned, (life, None, self.boot), tenure)
    }

    fn judged(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.judge.lines(text)
    }
}

struct Judge {
    inputs: Inputs,
    tools: Tools,
    targets: Pinned,
    ids: Vec<String>,
    kind: String,
    seeds: Vec<u64>,
    workload_sha256: String,
    limit_us: u64,
}

impl Judge {
    fn of(var: Var<'_>, state: &Path, limit_us: u64) -> Result<Self, String> {
        let inputs = Inputs::read(var)?;
        let read = |name: &str, path: &Path| {
            let read = super::measure::regular(path);
            read.map_err(|error| format!("{}: {:?}", Reader::name(name), error.kind()))
        };
        let bytes = read("WORKLOAD", &inputs.workload)?;
        let workload_sha256 = super::tools::sha256_of(&bytes);
        let workload = Workload::parse(&bytes)?;
        let targets = inputs.targets.as_deref().ok_or("the targets file is unset")?;
        let targets = read(TARGETS, targets)?;
        let ids = sealed::targeted(&targets, &workload.kind)?;
        let targets = Pinned::of(&targets).map_err(|error| format!("the targets: {error}"))?;
        let tools = Tools::pinned(&inputs.tools).map_err(|why| format!("the tools: {why:?}"))?;
        let inputs = Inputs {
            state: state.to_owned(),
            targets: Some(targets.path()),
            ..inputs
        };
        Ok(Self {
            inputs,
            tools,
            targets,
            ids,
            kind: workload.kind,
            seeds: workload.seeds,
            workload_sha256,
            limit_us,
        })
    }

    fn counted(
        &self,
        header: &Header,
        turned: &Turned,
        keys: [u64; 2],
    ) -> Result<serde_json::Value, String> {
        let digests = (self.tools.sha256(), self.targets.sha256());
        let build = super::shipped::build(turned.commit.as_deref());
        if build["program_sha256"].is_null() {
            return Err("the program's digest is unread".to_owned());
        }
        if self.workload_sha256 != header.workload_sha256 {
            return Err("the workload file is another one than the tape's".to_owned());
        }
        let top = &self.inputs.top;
        sealed::counted(header, &self.seeds, keys, digests, build, top)
    }

    fn lines(&self, text: &str) -> Result<Vec<String>, String> {
        let samples = Pinned::of(text.as_bytes());
        let samples = samples.map_err(|error| format!("the samples: {error}"))?;
        let mut clock = super::measure::clock_us;
        let judging = (&self.inputs, &self.tools);
        let within: super::tools::Clock<'_> = (&mut clock, self.limit_us);
        super::tools::judged(judging, &self.kind, &samples.path(), within)
    }
}

/// The first key past each that the tape asks for, where the workload fills its volume.
fn above(phases: &Phases, tape: &Tape) -> Option<u64> {
    let last = tape.open().iter().map(|row| row.request.key).max();
    let above = last.map_or(0, |key| key.saturating_add(1));
    phases.full.then_some(above)
}

/// The load of one owner under the run's words, whose bodies are drawn from `seed`.
pub(super) fn load_of(
    turned: &Turned,
    (laid, gets): (&[Row], &[Row]),
    (classes, above): (&[Class], Option<u64>),
    (kind, seed): (DeviceKind, u64),
) -> Result<Load, String> {
    let largest = classes.iter().map(Class::staged).max().unwrap_or(0);
    let pool = Pool::drawn(seed, largest, RUN_BYTES);
    let pool = pool.ok_or("the load: no memory for the bodies")?;
    let load = Load::new(
        laid,
        gets,
        classes.to_vec(),
        pool,
        turned.compare,
        late_ns(kind),
    )?;
    let load = match turned.young_keys {
        Some(keys) => load.youngest(keys)?,
        None => load,
    };
    Ok(match above {
        Some(above) => load.filling(above),
        None => load,
    })
}

/// The run of the several owners that the command's words name, over the drive that `bench` bound. It gives each
/// owner's record and the process's, and whether the run stands.
#[cfg(any(test, kestrike_lab))]
fn owned(
    (turned, several): (&Turned, &Several),
    bench: &mut Bound<'_, '_>,
    (phases, tape, step): Asked<'_>,
    var: Var<'_>,
) -> Result<(Vec<serde_json::Value>, bool), String> {
    use super::{lent, owners};
    let cpus = (phases.shape.cpus).ok_or("recovery-cpus: the shape states none")?;
    let lock = &bench.sessions.lent().0.0;
    let mappings = lock.mappings();
    let mappings = mappings.map_err(|error| format!("the mappings: {error:?}"))?;
    let mapped = turned
        .called
        .held(mappings.nvme.clone(), &tape.header().kind)?;
    let instance = InstanceId::new(&mappings.instance);
    let instance = instance.ok_or("the mappings' instance names no record")?;
    let named = |cpu: &usize| cpus.recovery().contains(*cpu) || cpus.owner() as usize == *cpu;
    if let Some(cpu) = (several.seats.iter().flat_map(Seated::named)).find(|cpu| !named(cpu)) {
        let name = Reader::name(OWNERS_SEATS);
        return Err(format!("{name}: {cpu}: the process may not run there"));
    }
    let sizes = turned.sizes(phases, bench.bytes)?;
    let count = u8::try_from(several.seats.len()).map_err(|error| error.to_string())?;
    let store = Behind::new(turned.store_ms);
    let classes = &phases.shape.classes;
    let gets: Vec<_> = (tape.open().iter())
        .filter(|row| row.request.op == super::ops::Op::Get)
        .copied()
        .collect();
    let (mut run, mut laid, mut loads) = (Vec::new(), Vec::new(), Vec::new());
    for (at, seated) in (0..count).zip(&several.seats) {
        let seats = seated.seats(turned, mapped.kind)?;
        let placed = (several.state.as_path(), instance);
        let plan = turned.plan(&sizes, &mapped, placed, seats, Some((count, at)));
        let plan = plan.map_err(|why| format!("owner {at}: {why}"))?;
        let state = plan.state().to_owned();
        let (member, wired) = owners::Member::laid(plan, state, store.clone())
            .map_err(|why| format!("owner {at}: {why}"))?;
        // A sibling holds the same keys under other bytes, so a body of a sibling's range compares unlike.
        let seed = tape.header().seed.wrapping_add(u64::from(at));
        let asked = (classes.as_slice(), above(phases, tape));
        let load = load_of(turned, (tape.load(), &gets), asked, (mapped.kind, seed))?;
        if let Some(dir) = &turned.answers {
            let dir = dir.join(format!("owner-{at}"));
            let made = std::fs::create_dir(&dir);
            made.map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        run.push(member);
        laid.push(wired);
        loads.push(load);
    }
    let plans: Vec<&Plan> = run.iter().map(|member| &member.plan).collect();
    let seats = owners::seated(&plans, cpus.owner())?;
    let mut asks = vec![Ask::Standing, Ask::Own];
    match turned.asks.is_empty() {
        true => asks.push(Ask::Hits {
            pace: Pace::Closed,
            sends: turned.sends,
        }),
        false => asks.extend(&turned.asks),
    }
    let host = crate::bind::Host::system();
    let custody = lent::Custody {
        env: bench.env,
        arena: bench.arena,
        host: &host,
        lock,
        drive: &mappings,
        clock: Provider::named(var)?,
        bytes: bench.bytes,
    };
    let attended = Beside {
        step,
        limit_ns: phases.limit_us.saturating_mul(1_000),
        answers: turned.answers.as_deref(),
    };
    let (served, end) = lent::held(
        &custody,
        &run,
        (&mut loads, laid),
        (&asks, WAIT_NS, attended),
    );
    let closed = match end {
        lent::End::Whole => Ok(()),
        lent::End::Kept(why) => {
            bench.unstopped = true;
            Err(why)
        }
    };
    let served = served.map_err(|why| match &closed {
        Ok(()) => why,
        Err(kept) => format!("{why}; the drive stays held: {kept}"),
    })?;
    // Without that word the custody mark of this boot stays, so the next run on this state directory is refused.
    bench.unstopped |= !served.off_ahead_of_each_arena();
    let mut records = Vec::with_capacity(run.len());
    let mut made = |at: usize, mut tenure: Tenure<Report>| {
        if let Ok(report) = &tenure.report {
            logged(report, &mut tenure.phases);
        }
        let failed = tenure.phases.iter().any(|phase| phase.failed.is_some());
        let whole = tenure.cut.is_none() && !failed;
        let mut stated = said(turned, (1, None, &mappings.boot), tenure);
        stated["owner"] = at.into();
        records.push(stated.clone());
        (whole && stated["exit"] == 0, stated)
    };
    let made: (_, owners::Made<'_>) = (&seats, &mut made);
    let (stands, record) = owners::record(served, &run, made, ("one drive", &closed));
    let line = record.to_string();
    let _ = super::measure::tagged(&mut super::tools::Printed, "cell-owners", &line);
    let place = several.record.parent().zip(several.record.file_name());
    let (dir, name) = place.ok_or("the record's file has no name")?;
    let name = name
        .to_str()
        .ok_or("the record's file has a name outside UTF-8")?;
    let written = super::state::publish(dir, name, line.as_bytes());
    written.map_err(|error| format!("{}: {error}", several.record.display()))?;
    Ok((records, stands))
}

#[cfg(not(any(test, kestrike_lab)))]
fn owned(
    (_, several): (&Turned, &Several),
    _: &mut Bound<'_, '_>,
    _: Asked<'_>,
    _: Var<'_>,
) -> Result<(Vec<serde_json::Value>, bool), String> {
    let (owners, record) = (several.seats.len(), several.record.display());
    Err(format!(
        "{owners} owners of one drive start in a lab build of this program alone, and {record} is not written"
    ))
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
        let begun = phase.name == sealed::RESTART || open("begin");
        if !(begun && open("end")) {
            let why = || "the owner's journal was closed at the phase's begin or end".to_owned();
            phase.failed.get_or_insert_with(why);
        }
    }
}

/// The record of one life. A life with no report, or with one that the record refuses, states why.
pub(super) fn said(
    turned: &Turned,
    (life, left_out, boot): (u64, Option<u64>, &str),
    tenure: Tenure<Report>,
) -> serde_json::Value {
    let Tenure {
        report,
        mut phases,
        mut cut,
    } = tenure;
    if let Ok(report) = &report
        && !report.closed_cleanly
    {
        let why = || {
            let (ended, stopped) = (&report.ended_by, &report.stopped);
            format!("the owner did not close clean: {ended}, stopped {stopped:?}")
        };
        cut.get_or_insert_with(why);
    }
    let hosts = (turned.called.hosts).map_or("not stated".into(), Into::into);
    let build = super::shipped::build(turned.commit.as_deref());
    let zeroed = turned.zeroed.map_or("not stated".into(), Into::into);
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
    let ended_by = report.as_ref().map(|report| report.ended_by.clone()).ok();
    let kept = matches!((turned.road, life), (Some(Road::Sealed { .. }), 1));
    let fresh = kept.then(|| turned.said.clone().of(Life::Fresh));
    let read = fresh.as_ref().unwrap_or(&turned.said);
    let made = report.and_then(|report| {
        if turned.changes {
            for phase in &mut phases {
                phase.failed.get_or_insert_with(|| NO_ROW.to_owned());
            }
        }
        let owner = serde_json::to_value(report).map_err(|error| error.to_string())?;
        loads::record(
            base.clone(),
            read,
            &owner,
            &mut phases,
            cut.as_deref(),
        )
        .map_err(|why| format!("{why}; the owner's report: {owner}"))
    });
    made.unwrap_or_else(|why| {
        let mut failed = serde_json::Value::Object(base);
        failed["failed"] = why.into();
        failed["ended_by"] = ended_by.into();
        failed["cut"] = cut.into();
        failed["exit"] = 1.into();
        failed
    })
}

/// The run of the product's owner over `bench`, and `None` where the command's words name no such owner.
pub(crate) fn ran(
    bench: &mut Bound<'_, '_>,
    (phases, tape, step): Asked<'_>,
    var: Var<'_>,
) -> Option<Ran> {
    let turned = asked(var).transpose()?;
    let turned = turned.map(|turned| turned.over(phases.full));
    let several = turned
        .as_ref()
        .ok()
        .and_then(|turned| turned.several.clone());
    if let (Some(several), Ok(turned)) = (several, &turned) {
        let ran = owned((turned, &several), bench, (phases, tape, step), var);
        let (lives, cut) = match ran {
            Ok((lives, stands)) => (standing(lives, stands), None),
            Err(why) => (Vec::new(), Some(Cut::new(why))),
        };
        return Some(left(phases, (None, lives), cut));
    }
    let lived = turned.and_then(|turned| {
        let lives = turn(&turned, bench, (phases, tape, step), var)?;
        let (samples, left_out, boot) = (lives.samples, lives.left_out, lives.boot);
        let stated = (1..)
            .zip(lives.lived)
            .map(|(life, tenure)| said(&turned, (life, left_out, &boot), tenure));
        Ok((stated.chain(lives.records).collect(), samples))
    });
    let (lives, sampled, cut) = match lived {
        Ok((lives, sampled)) => (lives, sampled, None),
        Err(why) => (Vec::new(), None, Some(Cut::new(why))),
    };
    Some(left(phases, (sampled, lives), cut))
}

/// The records of several owners. Where the process fell and each owner's record stands, the last record states the cut.
pub(super) fn standing(mut lives: Vec<serde_json::Value>, stands: bool) -> Vec<serde_json::Value> {
    let whole = lives.iter().all(|life| life["exit"] == 0);
    if let Some(last) = lives.last_mut().filter(|_| !stands && whole) {
        last["cut"] = "the process of several owners did not close clean".into();
        last["exit"] = 1.into();
    }
    lives
}

fn left(
    phases: &Phases,
    (sampled, lives): (Option<Samples>, Vec<serde_json::Value>),
    cut: Option<Cut>,
) -> Ran {
    Ran {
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
        lives,
        cut,
    }
}
}

pub(super) mod sealed;
#[cfg(test)]
mod sealed_tests;
