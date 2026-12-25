//! `replace` moves a gated cell's shard from its bound volume (the volume ahead) to a spare on the same host.

use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{Host as CellHost, OwnerLock};
use super::super::cell::commands::{
    BUSY, LIFECYCLE, Var, lifecycle, own_euid, pinned, ruled, told, within,
};
use super::super::cell::exercise::{
    ending, identity_serial, last_start, opening, ordinals, record_name, reserved, started,
};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::{Device, device, fits, marked, tagged};
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::record::{IDENTITY, identity};
use super::super::cell::rules::{Composition, Event};
use super::super::cell::state;
use super::super::cell::tools::{Printed, window};
use super::super::cell::units::{Systemd, Units, named, none_above, prefix};
use super::authority::{held_by, stated_by, unlocked};
use super::commands::usage;
use crate::bind::MappingsError;
use crate::failover::attachments::Unlisted;
use crate::failover::loss::{CreateError, Health, ListedLayout, Provider, Receipt};
use crate::failover::reconcile::{
    DisplacedListing, Fence, Flip, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::record::LocalRecord;
use crate::failover::records::{ERA, Host, Layout, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::restart::LocalSource;
use crate::failover::retire::Target;
use crate::net::ownership::Shard;
use crate::storage::IO_UNIT;
use crate::storage::store::{Key, Store, StoreError, WatermarkLog};

pub(crate) const GENERATION: &str = "generation";

pub(crate) const SETTLE_US: u64 = 1_000_000;

pub(super) const RESERVE: usize = 4;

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
            "attempts": self.attempts,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) at_us: u64,
    pub(crate) rows: Vec<String>,
}

pub(crate) struct Played<P> {
    pub(crate) report: (VolumeId, Health),
    pub(crate) others: usize,
    pub(crate) provider: P,
    pub(crate) listings: [Listed; 2],
    pub(crate) timing: Settle,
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

    fn read_volume(&mut self, _: VolumeId) -> Result<ListedLayout, Unlisted> {
        Ok(ListedLayout {
            units: self.units,
            layout: self.created,
        })
    }
}

pub(crate) type Acts = Vec<(&'static str, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) ahead: Tenure,
    pub(crate) behind: Tenure,
    pub(crate) token: String,
    pub(crate) layout: Layout,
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
            Self::Unmet(why) => write!(f, "{why}; the store stands as it stood"),
            Self::Refused { act, why, acts } => {
                let returned: Vec<&str> = acts.iter().map(|(act, _)| *act).collect();
                write!(
                    f,
                    "the product's step {act}: {why}; the store keeps what the steps ahead of it wrote ({})",
                    returned.join(", ")
                )
            }
        }
    }
}

#[derive(Default)]
struct Taken(Acts);

impl Taken {
    fn took<T>(
        &mut self,
        act: &'static str,
        result: Result<T, ReconcileError>,
        said: impl FnOnce(&T) -> String,
    ) -> Result<T, Unchanged> {
        match result {
            Ok(value) => {
                self.0.push((act, said(&value)));
                Ok(value)
            }
            Err(error) => Err(self.refused(act, format!("{error:?}"))),
        }
    }

    fn refused(&self, act: &'static str, why: String) -> Unchanged {
        Unchanged::Refused {
            act,
            why,
            acts: self.0.clone(),
        }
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

pub(crate) fn changed<S: Store, L: WatermarkLog, P: Provider>(
    reconciler: &mut Reconciler<S, L>,
    (shard, host): (Shard, Host),
    (lost, spare): (VolumeId, VolumeId),
    played: &mut Played<P>,
) -> Result<Changed, Unchanged> {
    let (record, layout) = required(reconciler, (shard, host), lost)?;
    let target = Target::of(&record);
    let gate = StandbyGate::qualified();
    let mut taken = Taken::default();
    let started = reconciler.replacement(&gate, shard, played.report, played.others, layout);
    let receipt = match started {
        Ok(Some(receipt)) if !receipt.value().held => receipt,
        Ok(Some(_)) => {
            let why = "the product holds the replacement: its receipt stands held";
            return Err(taken.refused("replacement", why.to_owned()));
        }
        Ok(None) => {
            let why = "the product retains the volume ahead and starts no receipt";
            return Err(taken.refused("replacement", why.to_owned()));
        }
        Err(error) => return Err(taken.refused("replacement", format!("{error:?}"))),
    };
    let (request, token) = (receipt.value().request, receipt.value().token());
    let stated = format!(
        "receipt of generation {}, attempt {}",
        request.generation.get(),
        receipt.value().attempt
    );
    taken.0.push(("replacement", stated));
    let created = reconciler.create_replacement(&gate, shard, played.others, &mut played.provider);
    let created = taken.took("create_replacement", created, |record| {
        format!("volume {}", record.value().volume.as_str())
    })?;
    let answered = created.value().volume;
    if answered != spare {
        let why = format!(
            "the provider answered {}, and the cell's spare is {}",
            answered.as_str(),
            spare.as_str()
        );
        return Err(taken.refused("create_replacement", why));
    }
    let attached = reconciler.record_attach(spare, host, ERA);
    let attached = taken.took("record_attach", attached, |_| "recorded".to_owned())?;
    let spared = reconciler.add_spare(shard, target, &attached);
    taken.took("add_spare", spared, |_| "named".to_owned())?;
    let witness = reconciler.displacement(&gate, shard, target, (spare, host), &[]);
    let witness = taken.took("displacement", witness, |witness| {
        format!("witnessed at attempt {}", witness.attempt())
    })?;
    let listings = played.listings.each_ref().map(|listed| DisplacedListing {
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
        timing: played.timing,
    };
    let flipped = reconciler.flip_to(&gate, fence);
    let flipped = taken.took("flip_to", flipped, |flip| match flip {
        Flip::Flipped(_) => "flipped".to_owned(),
        Flip::Past => "past".to_owned(),
    })?;
    if !matches!(flipped, Flip::Flipped(_)) {
        let why = "the shard record stands past the tenure ahead".to_owned();
        return Err(taken.refused("flip_to", why));
    }
    let retired = reconciler.retire(shard, lost);
    taken.took("retire", retired, |_| "retired".to_owned())?;
    let behind = match reconciler.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => Tenure::of(read.value()),
        Err(error) => return Err(taken.refused("retire", format!("the shard record: {error:?}"))),
    };
    Ok(Changed {
        ahead: Tenure::of(&record),
        behind,
        token,
        layout,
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

fn at_rest(lock: &crate::bind::OwnerLock, dir: &Path, boot: &str) -> Result<(), String> {
    marked(dir, boot)?;
    match lock.mappings() {
        Err(MappingsError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(
            "a mappings record stands: the device of the tenure ahead is not handed back"
                .to_owned(),
        ),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

fn bound_ahead(lock: &crate::bind::OwnerLock, instance: &str) -> Result<VolumeId, String> {
    let record = LocalSource::local(lock)
        .map_err(|refused| format!("the host-local record: {refused:?}"))?;
    let binding = record.binding();
    (VolumeId::new(&binding.volume))
        .filter(|_| binding.instance == instance)
        .ok_or_else(|| {
            format!(
                "the host-local record binds {} at {}, and this host is {instance}",
                binding.volume, binding.instance
            )
        })
}

fn presented(
    dir: &Path,
    base: &Base,
    device: &Device,
    (ahead, spare): (VolumeId, VolumeId),
) -> Result<(String, String), String> {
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
    Ok((held, device.serial.clone()))
}

fn stored(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir.join(crate::soak::STORE_DIR)) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err("the soak store's name holds no directory".to_owned()),
        Err(error) => Err(format!("the soak store's directory: {:?}", error.kind())),
    }
}

const CUT: &str =
    "the store names the spare active, so the cycle is cut and begins again at a wipe";

fn relaid(lock: &mut crate::bind::OwnerLock, record: &LocalRecord) -> Result<(), String> {
    (lock.persist_local(record))
        .map_err(|error| format!("the host-local record: {error:?}; {CUT}"))?;
    match LocalSource::local(&*lock) {
        Ok(read) if &read == record => Ok(()),
        Ok(_) => Err(format!(
            "the host-local record reads back as another record; {CUT}"
        )),
        Err(refused) => Err(format!("the host-local record: {refused:?}; {CUT}")),
    }
}

fn record<P>(
    (base, ordinal): (&Base, u64),
    changed: &Changed,
    played: &Played<P>,
    ((ahead, behind), units): ((&str, &str), u64),
) -> Value {
    let health = match played.report.1 {
        Health::Available => "available",
        Health::Impaired => "impaired",
        Health::Lost => "lost",
    };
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
            "volume": changed.ahead.volume.as_str(),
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
        "ordinal": ordinal,
        "former": changed.ahead.json(ahead),
        "successor": changed.behind.json(behind),
        "report": "harness",
        "owner": "gated",
        "reach": "shared",
        "host": changed.behind.owner.get(),
        "volumes": {
            "former": changed.ahead.volume.as_str(),
            "successor": changed.behind.volume.as_str(),
        },
        "former_attached": true,
        "played": [
            {
                "play": "loss-report",
                "volume": played.report.0.as_str(),
                "health": health,
                "others": played.others,
            },
            {
                "play": "provider",
                "token": changed.token,
                "volume": changed.behind.volume.as_str(),
                "units": units,
                "layout": {
                    "units": prefix,
                    "slots": slots,
                    "slot_units": slot_units,
                    "entries": entries,
                },
            },
            listing(&played.listings[0]),
            listing(&played.listings[1]),
        ],
        "settle": {
            "requested_us": played.timing.requested,
            "settle_us": played.timing.settle,
        },
        "acts": acts,
    })
}

pub(crate) struct Given<'g> {
    pub(crate) base: &'g Base,
    pub(crate) host: (&'g str, &'g str),
    pub(crate) device: &'g Device,
    pub(crate) local: &'g LocalRecord,
}

pub(crate) fn acted<P: Provider>(
    lock: &mut crate::bind::OwnerLock,
    given: &Given<'_>,
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Result<Played<P>, String>,
) -> Result<Value, String> {
    let (base, dir) = (given.base, given.base.state.as_path());
    let (instance, boot) = given.host;
    let last = stopped(dir, base)?;
    let ordinal = last
        .checked_add(1)
        .ok_or("the cycle's starts are past u64")?;
    at_rest(lock, dir, boot)?;
    let ahead = bound_ahead(lock, instance)?;
    let binding = given.local.binding();
    let spare = (VolumeId::new(&binding.volume))
        .filter(|_| binding.instance == instance)
        .ok_or_else(|| {
            format!(
                "{}: this host is {instance}",
                Reader::name(super::authority::INSTANCE)
            )
        })?;
    let serials = presented(dir, base, given.device, (ahead, spare))?;
    stored(dir)?;
    let units = given.device.size / IO_UNIT as u64;
    let mut played = play((ahead, spare), units)?;
    let (client, (shard, host, _)) = crate::soak::gated_client(lock)?;
    let mut reconciler = Reconciler::new(client);
    let named = ((shard, host), (ahead, spare));
    let changed = changed(&mut reconciler, named.0, named.1, &mut played);
    drop(reconciler);
    let mut changed = changed.map_err(|unchanged| unchanged.to_string())?;
    relaid(lock, given.local)?;
    let laid = format!("laid for {}", spare.as_str());
    changed.acts.push(("host-local-record", laid));
    let line = identity(base, &given.device.serial, &given.device.namespace);
    state::publish(dir, IDENTITY, line.as_bytes())
        .map_err(|error| format!("{IDENTITY}: {:?}; {CUT}", error.kind()))?;
    let published = format!("published for {}", given.device.serial);
    changed.acts.push(("identity", published));
    let serials = (serials.0.as_str(), serials.1.as_str());
    let value = record((base, ordinal), &changed, &played, (serials, units));
    let name = record_name(GENERATION, ordinal);
    state::lodged_first(dir, &name, format!("{value}\n").as_bytes())
        .map_err(|error| format!("{name}: {:?}; {CUT}", error.kind()))?;
    Ok(value)
}

impl Played<Spare> {
    pub(crate) fn timed(
        (lost, spare): (VolumeId, VolumeId),
        units: u64,
        clock: &mut dyn FnMut() -> Option<u64>,
        wait: &mut dyn FnMut(u64),
    ) -> Result<Self, String> {
        let mut read = || clock().ok_or_else(|| "the boot clock".to_owned());
        let requested = read()?;
        wait(SETTLE_US);
        let first = read()?;
        wait(SETTLE_US);
        let second = read()?;
        let listed = |at_us| Listed {
            at_us,
            rows: Vec::new(),
        };
        Ok(Self {
            report: (lost, Health::Lost),
            others: 0,
            provider: Spare::new(spare, units),
            listings: [listed(first), listed(second)],
            timing: Settle {
                requested,
                settle: SETTLE_US,
            },
        })
    }
}

fn boot_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME).map(|ticks| ticks / 1_000)
}

fn refused(why: &str) -> i32 {
    usage(&format!("{why}\n{}", super::authority::inputs()))
}

pub(crate) fn replaced_by<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &CellHost)),
    units: impl FnOnce(&Base) -> U,
    probe: impl FnOnce(&Base, &OwnerLock) -> Result<Device, String>,
    out: &mut impl Write,
) -> i32 {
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
    let cycle = match lifecycle(&within(&held)) {
        Ok(cycle) => cycle,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return usage(BUSY),
        Err(error) => return failed(format!("{LIFECYCLE}: {:?}", error.kind())),
    };
    if let Err(why) = reserved(&base.state, "replace", RESERVE) {
        return usage(&why);
    }
    let mut clock = super::super::cell::measure::clock_us;
    let Some(limit) = window(&mut clock, base.limit_s) else {
        return failed("the clock".to_owned());
    };
    match units(&base).active(&prefix(&base), limit) {
        Ok(live) if live.is_empty() => {}
        Ok(live) => return usage(&format!("the unit {} is still active", named(&live))),
        Err(why) => return failed(why),
    }
    let Some((instance, boot)) = caller.1.instance_and_boot() else {
        return usage("the host's instance and boot ids are unreadable");
    };
    let mut lock = match OwnerLock::acquire(&base.state) {
        Ok(lock) => lock,
        Err(error) => return failed(unlocked(error.kind())),
    };
    let device = match probe(&base, &lock) {
        Ok(device) => device,
        Err(why) => return usage(&format!("{}: {why}", Reader::name("DEVICE"))),
    };
    let given = Given {
        base: &base,
        host: (&instance, &boot),
        device: &device,
        local: &local,
    };
    let acted = acted(&mut lock.0, &given, |volumes, units| {
        let mut wait = |us| std::thread::sleep(std::time::Duration::from_micros(us));
        Played::timed(volumes, units, &mut boot_us, &mut wait)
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

pub(super) fn replace_command(var: Var<'_>) -> i32 {
    let host = CellHost::system();
    replaced_by(
        var,
        (0, (own_euid(), &host)),
        |base| Systemd::new(base.limit_s),
        |base, lock| device(base, &host, lock),
        &mut Printed,
    )
}
