//! `replace` moves a gated cell's shard from its bound volume (the volume ahead) to a spare on the same host.

use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{Host as CellHost, OwnerLock};
use super::super::cell::commands::{Var, own_euid, pinned, roomed, ruled, told};
use super::super::cell::exercise::{
    ending, identity_serial, last_start, opening, ordinals, record_name, started,
};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::{Device, device, fits, marked, tagged};
use super::super::cell::owner::{FORM, MARKED, Opened, condemned_at_draw};
use super::super::cell::record::{IDENTITY, identity};
use super::super::cell::rules::{Composition, Event};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::{Printed, window};
use super::super::cell::units::{Systemd, Units, named, none_above, prefix};
use super::authority::{held_by, stated_by, unlocked, written};
use super::commands::usage;
use crate::bind::{AUTHORITY_NAME, MappingsError, REFUSAL_PREFIX};
use crate::failover::attachments::Unlisted;
use crate::failover::loss::{CreateError, Health, ListedLayout, Provider, Receipt};
use crate::failover::reconcile::{
    DisplacedListing, Fence, Flip, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, Host, Layout, MAX_ROOT_UNIT, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::restart::LocalSource;
use crate::failover::retire::Target;
use crate::net::ownership::Shard;
use crate::storage::IO_UNIT;
use crate::storage::store::{Key, Store, StoreError, WatermarkLog};

pub(crate) const GENERATION: &str = "generation";

pub(crate) const SETTLE_US: u64 = 1_000_000;

pub(super) const RESERVE: usize = 3;

pub(crate) const ROOT_BYTES: usize = 2 * MAX_ROOT_UNIT as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tenure {
    pub(crate) volume: VolumeId,
    pub(crate) generation: u64,
    pub(crate) owner: Host,
    pub(crate) attempts: u32,
}

impl Tenure {
    fn of(record: &ShardRecord) -> Self {
        Self {
            volume: record.active,
            generation: record.generation.get(),
            owner: record.owner,
            attempts: record.attempts,
        }
    }

    fn json(&self, serial: &str) -> Value {
        json!({
            "serial": serial,
            "generation": self.generation,
            "owner": self.owner.get(),
            "attempts": self.attempts,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) at_us: u64,
    pub(crate) rows: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fenced {
    pub(crate) requested_us: u64,
    pub(crate) listings: [Listed; 2],
    pub(crate) settle_us: u64,
}

pub(crate) struct Played<P, F> {
    pub(crate) report: (VolumeId, Health),
    pub(crate) others: usize,
    pub(crate) provider: P,
    pub(crate) fence: F,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spare {
    pub(crate) volume: VolumeId,
    pub(crate) units: u64,
    created: Option<Layout>,
}

impl Spare {
    pub(crate) fn new(volume: VolumeId, units: u64) -> Self {
        Self {
            volume,
            units,
            created: None,
        }
    }
}

impl Provider for Spare {
    fn create(&mut self, _: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        self.created = Some(layout);
        Ok(self.volume)
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        match volume == self.volume {
            true => Ok(ListedLayout {
                units: self.units,
                layout: self.created,
            }),
            false => Err(Unlisted),
        }
    }
}

pub(crate) fn timed(clock: &dyn Fn() -> Option<u64>, wait: &dyn Fn(u64)) -> Result<Fenced, String> {
    let read = || clock().ok_or_else(|| "the boot clock".to_owned());
    let requested_us = read()?;
    wait(SETTLE_US);
    let first = read()?;
    wait(SETTLE_US);
    let second = read()?;
    let listed = |at_us| Listed {
        at_us,
        rows: Vec::new(),
    };
    Ok(Fenced {
        requested_us,
        listings: [listed(first), listed(second)],
        settle_us: SETTLE_US,
    })
}

pub(crate) type Acts = Vec<(&'static str, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) ahead: Tenure,
    pub(crate) behind: Tenure,
    pub(crate) token: String,
    pub(crate) layout: Layout,
    pub(crate) fenced: Fenced,
    pub(crate) acts: Acts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unchanged {
    Unmet(String),
    Refused {
        act: &'static str,
        why: String,
        acts: Acts,
    },
}

impl std::fmt::Display for Unchanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unmet(why) => write!(f, "{why}; no step of the replacement ran"),
            Self::Refused { act, why, acts } => {
                let accepted: Vec<&str> = acts.iter().map(|(act, _)| *act).collect();
                write!(
                    f,
                    "the step {act} refused: {why}; the store keeps what that step and the steps ahead of \
                     it ({}) wrote",
                    accepted.join(", ")
                )
            }
        }
    }
}

#[derive(Default)]
struct Taken(Acts);

impl Taken {
    fn held<T>(
        &self,
        act: &'static str,
        result: Result<T, ReconcileError>,
    ) -> Result<T, Unchanged> {
        result.map_err(|error| self.refused(act, format!("{error:?}")))
    }

    fn refused(&self, act: &'static str, why: String) -> Unchanged {
        Unchanged::Refused {
            act,
            why,
            acts: self.0.clone(),
        }
    }

    fn done(&mut self, act: &'static str, said: impl Into<String>) {
        self.0.push((act, said.into()));
    }
}

fn required<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    (shard, host): (Shard, Host),
    lost: VolumeId,
) -> Result<(ShardRecord, Layout), Unchanged> {
    let unread = |what: &str, error: StoreError| Unchanged::Unmet(format!("{what}: {error:?}"));
    let record = match reconciler.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => *read.value(),
        Err(error) => return Err(unread("the shard record", error)),
    };
    if record.active != lost || record.owner != host || record.spare.is_some() {
        return Err(Unchanged::Unmet(format!(
            "the shard record names {} active under host {} with spare {:?}; the change takes {} active under \
             host {} with no spare",
            record.active.as_str(),
            record.owner.get(),
            record.spare.map(|(spare, _)| spare.as_str().to_owned()),
            lost.as_str(),
            host.get(),
        )));
    }
    match reconciler.read::<Receipt>(Key::Replacement(shard)) {
        Err(StoreError::Absent) => {}
        Ok(_) => return Err(Unchanged::Unmet("a replacement receipt stands".to_owned())),
        Err(error) => return Err(unread("the replacement receipt", error)),
    }
    match reconciler.read::<VolumeRecord>(Key::Volume(lost)) {
        Ok(read) => Ok((record, read.value().layout)),
        Err(error) => Err(unread("the volume record ahead", error)),
    }
}

pub(crate) fn changed<S, L, P, F>(
    reconciler: &mut Reconciler<S, L>,
    (shard, host): (Shard, Host),
    (lost, spare): (VolumeId, VolumeId),
    played: &mut Played<P, F>,
) -> Result<Changed, Unchanged>
where
    S: Store,
    L: WatermarkLog,
    P: Provider,
    F: FnMut() -> Result<Fenced, String>,
{
    let (record, layout) = required(reconciler, (shard, host), lost)?;
    let target = Target::of(&record);
    let gate = StandbyGate::qualified();
    let mut taken = Taken::default();
    let started = reconciler.replacement(&gate, shard, played.report, played.others, layout);
    let receipt = match taken.held("replacement", started)? {
        Some(receipt) if !receipt.value().held => receipt,
        Some(_) => {
            let why = "the product holds the replacement: its receipt stands held";
            return Err(taken.refused("replacement", why.to_owned()));
        }
        None => {
            let why = "the product retains the volume ahead and starts no receipt";
            return Err(taken.refused("replacement", why.to_owned()));
        }
    };
    let (request, token) = (receipt.value().request, receipt.value().token());
    let stated = format!(
        "receipt of generation {}, attempt {}",
        request.generation.get(),
        receipt.value().attempt
    );
    taken.done("replacement", stated);
    let created = reconciler.create_replacement(&gate, shard, played.others, &mut played.provider);
    let answered = taken.held("create_replacement", created)?.value().volume;
    if answered != spare {
        let why = format!(
            "the provider answered {}, and the cell's spare is {}",
            answered.as_str(),
            spare.as_str()
        );
        return Err(taken.refused("create_replacement", why));
    }
    taken.done("create_replacement", format!("volume {}", spare.as_str()));
    let attached = taken.held("record_attach", reconciler.record_attach(spare, host, ERA))?;
    taken.done("record_attach", "recorded");
    taken.held("add_spare", reconciler.add_spare(shard, target, &attached))?;
    taken.done("add_spare", "named");
    let witness = reconciler.displacement(&gate, shard, target, (spare, host), &[], &[]);
    let witness = taken.held("displacement", witness)?;
    taken.done(
        "displacement",
        format!("witnessed at attempt {}", witness.attempt()),
    );
    let fenced = (played.fence)().map_err(|why| taken.refused("displaced-listing", why))?;
    let listings = fenced.listings.each_ref().map(|listed| DisplacedListing {
        volume: lost,
        request: witness.request(),
        attempt: witness.attempt(),
        listing: Listing {
            at: listed.at_us,
            instances: &listed.rows,
        },
    });
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing: Settle {
            requested: fenced.requested_us,
            settle: fenced.settle_us,
        },
    };
    match taken.held("flip_to", reconciler.flip_to(&gate, fence))? {
        Flip::Flipped(_) => taken.done("flip_to", "flipped"),
        Flip::Past => {
            let why = "the shard record stands past the tenure ahead".to_owned();
            return Err(taken.refused("flip_to", why));
        }
    }
    taken.held("retire", reconciler.retire(shard, lost))?;
    taken.done("retire", "retired");
    let behind = match reconciler.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => Tenure::of(read.value()),
        Err(error) => return Err(taken.refused("shard-read", format!("{error:?}"))),
    };
    Ok(Changed {
        ahead: Tenure::of(&record),
        behind,
        token,
        layout,
        fenced,
        acts: taken.0,
    })
}

fn stopped(dir: &Path, base: &Base) -> Result<u64, String> {
    let unread = |what: &str, error: std::io::Error| format!("{what}: {:?}", error.kind());
    let last = last_start(dir).map_err(|error| unread("the start history", error))?;
    if last == 0 {
        return Err("no start of the cycle stands".to_owned());
    }
    none_above(dir, last)?;
    started(dir, last, base)?;
    let open = opening(dir, last, base)?.map(|(open, _)| open);
    let gated = open.is_some_and(|open| {
        open.open != Opened::Refused && matches!(open.composition, Composition::Cache { .. })
    });
    if !gated {
        let name = record_name("open", last);
        return Err(format!("{name} states no accepted open of the gated owner"));
    }
    if ending(dir, last, base)? != Some((0, true)) {
        let name = record_name("end", last);
        return Err(format!("{name} states no clean stop"));
    }
    let changes =
        ordinals(dir, GENERATION).map_err(|error| unread("the generation records", error))?;
    match changes.first() {
        None => Ok(last),
        Some(&ordinal) => Err(format!(
            "{} stands: a cycle takes one change",
            record_name(GENERATION, ordinal)
        )),
    }
}

pub(super) fn at_rest(lock: &crate::bind::OwnerLock, boot: &str) -> Result<(), String> {
    marked(&lock.directory().anchored(), boot)?;
    match lock.mappings() {
        Err(MappingsError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(
            "a mappings record stands: the device of the tenure ahead is not handed back"
                .to_owned(),
        ),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

fn bound(record: &LocalRecord, instance: &str) -> Option<VolumeId> {
    let binding = record.binding();
    VolumeId::new(&binding.volume).filter(|_| binding.instance == instance)
}

fn presented(
    dir: &Path,
    base: &Base,
    device: &Device,
    (ahead, spare): (VolumeId, VolumeId),
) -> Result<String, String> {
    let held = identity_serial(dir, base)?;
    let serial = |volume: VolumeId| crate::bind::serial_of(volume.as_str());
    if serial(ahead).as_deref() != Some(held.as_str()) {
        return Err(format!(
            "the identity record's serial {held} is not that of {}, the volume the host-local record binds",
            ahead.as_str()
        ));
    }
    if device.serial == held {
        return Err(format!(
            "{}: the device's serial {held} is the identity record's: it is the volume ahead",
            Reader::name("DEVICE")
        ));
    }
    if serial(spare).as_deref() != Some(device.serial.as_str()) {
        return Err(format!(
            "{}: the device's serial {} is not that of {}",
            Reader::name("DEVICE"),
            device.serial,
            spare.as_str()
        ));
    }
    if !fits(base.bytes, device.size) {
        return Err(Reader::name("BYTES"));
    }
    Ok(held)
}

pub(super) fn blank(root: Result<Vec<u8>, String>) -> Result<(), String> {
    let root = root.map_err(|why| format!("the spare's root area: {why}"))?;
    if root.len() != ROOT_BYTES {
        return Err(format!(
            "the spare's root area read {} of {ROOT_BYTES} bytes",
            root.len()
        ));
    }
    match root.iter().position(|byte| *byte != 0) {
        None => Ok(()),
        Some(at) => Err(format!(
            "the spare's root area holds a byte other than zero at {at}: the cell presents the spare blank"
        )),
    }
}

fn unstaged(dir: &Path, names: [&str; 3]) -> Result<(), String> {
    match names.into_iter().find(|name| state::staged(dir, name)) {
        None => Ok(()),
        Some(name) => Err(format!(
            "an entry stands at {name}.tmp, the staging name of a record the change writes, or does not read"
        )),
    }
}

fn unrefused(dir: &Path) -> Result<(), String> {
    let unread = |error: std::io::Error| format!("the state directory: {:?}", error.kind());
    for entry in std::fs::read_dir(dir).map_err(unread)? {
        let name = entry.map_err(unread)?.file_name();
        if name.to_string_lossy().starts_with(REFUSAL_PREFIX) {
            return Err(format!(
                "{} stands: the change takes a state directory in which no gated open retained a refusal",
                name.to_string_lossy()
            ));
        }
    }
    Ok(())
}

pub(super) fn stored(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir.join(crate::soak::STORE_DIR)) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err("the soak store's name holds no directory".to_owned()),
        Err(error) => return Err(format!("the soak store's directory: {:?}", error.kind())),
    }
    match condemned_at_draw(dir) {
        Ok(false) => Ok(()),
        Ok(true) => Err(MARKED.to_owned()),
        Err(cut) => Err(cut.what),
    }
}

pub(super) const CUT: &str =
    "the store names the spare active, so the cycle is cut and begins again at a wipe";

struct Stated<'s> {
    ordinal: u64,
    report: (VolumeId, Health),
    others: usize,
    instance: &'s str,
    serials: (&'s str, &'s str),
    nodes: (&'s str, &'s str),
    units: u64,
}

fn record(base: &Base, changed: &Changed, stated: &Stated<'_>) -> Value {
    let health = match stated.report.1 {
        Health::Available => "available",
        Health::Impaired => "impaired",
        Health::Lost => "lost",
    };
    let (former, successor) = (
        changed.ahead.volume.as_str(),
        changed.behind.volume.as_str(),
    );
    let layout = changed.layout;
    let (prefix, slots, slot_units, entries) = (
        layout.units,
        layout.slots,
        layout.slot_units,
        layout.entries,
    );
    let listing = |listed: &Listed| {
        json!({
            "play": "displaced-listing",
            "volume": former,
            "at_us": listed.at_us,
            "rows": listed.rows,
        })
    };
    let acts: Vec<Value> = (changed.acts.iter())
        .map(|(act, result)| json!({"act": act, "result": result}))
        .collect();
    json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": stated.ordinal,
        "former": changed.ahead.json(stated.serials.0),
        "successor": changed.behind.json(stated.serials.1),
        "report": "harness",
        "observed": false,
        "open": null,
        "composition": "cache",
        "reach": "shared",
        "volumes": {"former": former, "successor": successor},
        "nodes": {"former": stated.nodes.0, "successor": stated.nodes.1},
        "spare_root": {"bytes": ROOT_BYTES, "zero": true},
        "played": [
            {"play": "qualification", "gate": "the test build's"},
            {
                "play": "loss-report",
                "volume": stated.report.0.as_str(),
                "health": health,
                "others": stated.others,
            },
            {
                "play": "provider",
                "token": changed.token,
                "volume": successor,
                "units": stated.units,
                "layout": {
                    "units": prefix,
                    "slots": slots,
                    "slot_units": slot_units,
                    "entries": entries,
                },
            },
            {
                "play": "spare-health",
                "volume": successor,
                "health": "available",
                "stated_by": "harness",
            },
            {
                "play": "spare-attachment",
                "volume": successor,
                "rows": [stated.instance],
                "stated_by": "harness",
            },
            {"play": "peers", "rows": []},
            {"play": "era", "era": ERA},
            listing(&changed.fenced.listings[0]),
            listing(&changed.fenced.listings[1]),
        ],
        "settle": {
            "requested_us": changed.fenced.requested_us,
            "settle_us": changed.fenced.settle_us,
        },
        "acts": acts,
    })
}

pub(crate) struct Given<'g> {
    pub(crate) base: &'g Base,
    pub(crate) host: (&'g str, &'g str),
    pub(crate) device: &'g Device,
    pub(crate) local: &'g LocalRecord,
    pub(crate) node: &'g dyn Fn(&str) -> Result<String, String>,
    pub(crate) root: &'g dyn Fn() -> Result<Vec<u8>, String>,
}

pub(crate) fn acted<P, F>(
    lock: &mut crate::bind::OwnerLock,
    given: &Given<'_>,
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Played<P, F>,
) -> Result<Value, String>
where
    P: Provider,
    F: FnMut() -> Result<Fenced, String>,
{
    let (base, (instance, boot)) = (given.base, given.host);
    let anchored = lock.directory().anchored();
    let dir = anchored.as_path();
    let last = stopped(dir, base)?;
    let ordinal = last
        .checked_add(1)
        .ok_or("the cycle's starts are past u64")?;
    at_rest(lock, boot)?;
    let standing = LocalSource::local(&*lock)
        .map_err(|refused| format!("the host-local record: {refused:?}"))?;
    let ahead = bound(&standing, instance).ok_or_else(|| {
        let binding = standing.binding();
        format!(
            "the host-local record binds {} at {}, and this host is {instance}",
            binding.volume, binding.instance
        )
    })?;
    let spare = bound(given.local, instance).ok_or_else(|| {
        let name = Reader::name(super::authority::INSTANCE);
        format!("{name}: this host is {instance}")
    })?;
    let former = presented(dir, base, given.device, (ahead, spare))?;
    let node = (given.node)(&former).map_err(|why| {
        format!("the volume ahead, serial {former}, stands at no block node: {why}")
    })?;
    blank((given.root)())?;
    let name = record_name(GENERATION, ordinal);
    unstaged(dir, [AUTHORITY_NAME, IDENTITY, &name])?;
    unrefused(dir)?;
    stored(dir)?;
    let units = given.device.size / IO_UNIT as u64;
    let mut played = play((ahead, spare), units);
    let (client, (shard, host, _)) = crate::soak::gated_client(lock)?;
    let mut reconciler = Reconciler::new(client);
    let changed = changed(&mut reconciler, (shard, host), (ahead, spare), &mut played);
    drop(reconciler);
    let mut changed = changed.map_err(|unchanged| unchanged.to_string())?;
    written(lock, given.local)
        .map_err(|unlaid| format!("the host-local record: {unlaid:?}; {CUT}"))?;
    let laid = format!("laid for {}", spare.as_str());
    changed.acts.push(("host-local-record", laid));
    let stated = Stated {
        ordinal,
        report: played.report,
        others: played.others,
        instance,
        serials: (&former, &given.device.serial),
        nodes: (&node, &given.device.namespace),
        units,
    };
    let value = record(base, &changed, &stated);
    state::lodged_first(dir, &name, format!("{value}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}; {CUT}", error.kind()))?;
    let line = identity(base, &given.device.serial, &given.device.namespace);
    state::publish(dir, IDENTITY, line.as_bytes())
        .map_err(|error| {
            format!(
                "{IDENTITY}: {:?}; {name} stands, and the identity record names the spare where the failure \
                 came behind its rename; {CUT}",
                error.kind()
            )
        })?;
    Ok(value)
}

pub(crate) type Root<'r> = &'r dyn Fn(&Path, u64) -> Result<Vec<u8>, String>;

pub(crate) struct Reads<'r> {
    pub(crate) identity: Option<(String, String)>,
    pub(crate) probe: &'r dyn Fn(&Base, &OwnerLock) -> Result<Device, String>,
    pub(crate) node: &'r dyn Fn(&str) -> Result<String, String>,
    pub(crate) root: Root<'r>,
    pub(crate) clock: &'r dyn Fn() -> Option<u64>,
    pub(crate) wait: &'r dyn Fn(u64),
}

fn inputs() -> String {
    let own = [
        "RUN",
        "CYCLE",
        "DEVICE",
        "BYTES",
        "STATE",
        "LIMIT_S",
        "WC_MANIFEST",
        "EVENT",
    ];
    let spare = [
        super::authority::INSTANCE,
        super::authority::VOLUME,
        super::authority::ATTACHMENT,
    ];
    let names: Vec<String> = own.into_iter().chain(spare).map(Reader::name).collect();
    format!(
        "replace reads {}: the cell's variables with the spare's block node as the device, the event \
         replace, and the spare's instance, volume and attachment in the forms prepare takes. Its step and \
         its exit statuses stand in the gated guide, hardware_tests/gated/guide.md.",
        names.join(", ")
    )
}

fn refused(why: &str) -> i32 {
    usage(&format!("{why}\n{}", inputs()))
}

pub(crate) fn replaced_by<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &CellHost)),
    units: impl FnOnce(&Base) -> U,
    reads: &Reads<'_>,
    out: &mut impl Write,
) -> i32 {
    let _said = Deferred::begin();
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let reader = Reader(var);
    let stated = reader.base().and_then(|base| {
        let event = reader.set("EVENT")?;
        if Event::parse(event.as_deref()) != Some(Event::Replace) {
            let name = Reader::name("EVENT");
            return Err(format!(
                "{name}: replace runs under the event replace alone"
            ));
        }
        let (_, local) = stated_by(var, &placed)?;
        ruled(&base, owner, caller)?;
        let held = held_by(&base.state, owner, &placed)?;
        Ok((base, local, held))
    });
    let (base, local, held) = match stated {
        Ok(stated) => stated,
        Err(why) => return refused(&why),
    };
    let base = Base {
        state: pinned(&held),
        ..base
    };
    let cycle = match roomed(&base, "replace", RESERVE) {
        Ok(cycle) => cycle,
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return failed(why),
    };
    let mut clock = super::super::cell::measure::clock_us;
    let Some(limit) = window(&mut clock, base.limit_s) else {
        return failed("the clock".to_owned());
    };
    match units(&base).active(&prefix(&base), limit) {
        Ok(live) if live.is_empty() => {}
        Ok(live) => return usage(&format!("the unit {} is still active", named(&live))),
        Err(why) => return failed(why),
    }
    let Some((instance, boot)) = &reads.identity else {
        return usage("the host's instance and boot ids are unreadable");
    };
    let mut lock = match OwnerLock::acquire(&base.state) {
        Ok(lock) => lock,
        Err(error) => return failed(unlocked(error.kind())),
    };
    if let Err(why) = at_rest(&lock.0, boot) {
        return failed(why);
    }
    let device = match (reads.probe)(&base, &lock) {
        Ok(device) => device,
        Err(why) => return usage(&format!("{}: {why}", Reader::name("DEVICE"))),
    };
    let given = Given {
        base: &base,
        host: (instance, boot),
        device: &device,
        local: &local,
        node: reads.node,
        root: &|| (reads.root)(&base.device, base.limit_s),
    };
    let acted = acted(&mut lock.0, &given, |(lost, spare), units| Played {
        report: (lost, Health::Lost),
        others: 0,
        provider: Spare::new(spare, units),
        fence: || timed(reads.clock, reads.wait),
    });
    drop(lock);
    drop(cycle);
    match acted {
        Ok(value) => match tagged(out, "GENERATION", &value.to_string()) {
            Ok(()) => 0,
            Err(error) => failed(format!(
                "standard output: {:?}; the change is made and its record stands",
                error.kind()
            )),
        },
        Err(why) => failed(why),
    }
}

fn boot_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME).map(|ticks| ticks / 1_000)
}

pub(super) fn node_within<T: Send + 'static>(
    limit_s: u64,
    act: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, String> {
    let (sent, read) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("root-area".to_owned())
        .spawn(move || {
            let _ = sent.send(act().map_err(|error| format!("{:?}", error.kind())));
        })
        .map_err(|error| format!("the root area's thread: {:?}", error.kind()))?;
    match read.recv_timeout(std::time::Duration::from_secs(limit_s)) {
        Ok(got) => got,
        Err(_) => Err(format!("no answer inside {limit_s} s")),
    }
}

pub(crate) fn root_within(node: &Path, limit_s: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let node = node.to_owned();
    node_within(limit_s, move || {
        let mut bytes = vec![0; ROOT_BYTES];
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&node)?;
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    })
}

pub(super) fn replace_command(var: Var<'_>) -> i32 {
    let host = CellHost::system();
    let reads = Reads {
        identity: host.instance_and_boot(),
        probe: &|base, lock| device(base, &host, lock),
        node: &|serial| {
            let found = host.resolved(serial)?;
            Ok(found.namespace().to_owned())
        },
        root: &root_within,
        clock: &boot_us,
        wait: &|us| std::thread::sleep(std::time::Duration::from_micros(us)),
    };
    replaced_by(
        var,
        (0, (own_euid(), &host)),
        |base| Systemd::new(base.limit_s),
        &reads,
        &mut Printed,
    )
}
