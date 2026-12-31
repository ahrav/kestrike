use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::{
    Host as CellHost, Manifest, OwnerLock, Recorded, Resolved, Unbound,
};
use super::super::cell::commands::{Owner, Var, once_each, own_euid, pinned, ruled, told};
use super::super::cell::exercise::last_start;
use super::super::cell::inputs::{Base, Placed, Reader, placed};
use super::super::cell::measure::{Ahead, Left, Reads, Steps, Unlocated, Untenured};
use super::super::cell::owner::{Cpus, Opened, Refused};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::{Printed, sha256_of};
use super::super::cell::units::{Systemd, Units};
use super::commands::{self, Records, usage};
use super::instant::{self, once};
use super::instants::{Given, Instant};
use super::relay::Tap;
use super::takeover::{self, Form};
use crate::bind::FreshRecords;
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::evidence::{Pair, Registrant, ReservationType};
use crate::failover::identity::{Exhid, Incarnation, Key as ReservationKey};
use crate::failover::poll::Holder;
use crate::failover::reconcile::{
    Binding, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{CoveragePage, ERA, Host, ShardRecord, VolumeRecord};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::LocalSource;
use crate::failover::retire::Target;
use crate::failover::standbys::{Population, Zone};
use crate::host::incarnation::{Device, Waiting};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Inputs, Link};
use crate::native::Environment;
use crate::net::ownership::{Shard, session_of};
use crate::storage::device::sim::SimDisk;
use crate::storage::device::spdk::connect::ConnectError;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Key, Store, StoreError, WatermarkLog};
use crate::storage::{
    BootClock, BufferArena, ReservationLimits, ServingClock, SpdkAttachError, parse_extended_report,
};

pub(crate) const FORMER_INSTANCE: &str = "FORMER_INSTANCE";
pub(crate) const FORMER_SESSION: &str = "FORMER_SESSION";
pub(crate) const DETACHED_US: &str = "DETACHED_US";
pub(crate) const LISTINGS: [&str; 2] = ["LISTING_FIRST", "LISTING_SECOND"];
pub(crate) const SETTLE_US: u64 = crate::failover::zone_loop::config::DETACH_SETTLE_US;
pub(crate) const ACTS: [&str; 6] = ["attach", "enroll", "reserve", "designate", "end", "mark"];
pub(crate) const CARRIED: &str = "carried";
const FORM: u64 = 1;
const ZONE: Zone = Zone(1);
const REPORTS: usize = 2;
pub(crate) const FRESH_US: u64 = 900_000_000;
pub(super) const STORE_FILES: usize = 4096;

pub(crate) const PLAYED: &str = "the harness established the mark this takeover starts from: it played the \
                                 zone loop's record writes through the product's reconciler behind the \
                                 provider's detach and both listings, with no attach recorded ahead of the \
                                 attach, no end ahead of the detach, no live nomination, no fresh listing \
                                 of its own and no host report read. The last listing that the product \
                                 takes behind its read of the volume record is the second listing given \
                                 again, so the exercise shows nothing of an attach between the two: the \
                                 caller holds every attachment of the volume and lists them once more \
                                 behind this act";
/// What `zone_loop` states in the place of [`PLAYED`] in the record of a start that takes over on a made mark
/// ([`Form::made`]). The sentence TAKEOVER-FENCE did not hold in a cycle of these forms: the product's compare-and-swap
/// and its preempt were issued with no control-plane detach of the predecessor, on a mark that the harness wrote in the
/// zone loop's place. The made words are a false word of the control plane.
pub(crate) const MADE: &str = "the harness made the mark this takeover starts from: it played the zone loop's \
                               record writes through the product's reconciler on an end time and two listings \
                               that the exercise gave with no detach of the former behind them. The former \
                               stayed attached and served up to the fence. This cycle shows what the device \
                               answers to a Preempt-and-Abort of a live registrant's key; it shows nothing of \
                               the takeover fence and not that the product takes over a live host";
/// The member that the record of a takeover on a made mark holds and no other record does, and its one value.
pub(crate) const DETACH: &str = "detach";
const NO_DETACH: &str = "none";
pub(crate) const WAITED: &str = "the enrollment ran in a first call of the product's wait and the takeover in a \
                                 second one, as a standby's process that was started again between the two";
pub(crate) const WRITERS: &str = "one host at a time wrote the store: the former owner's directory was copied \
                                  and no two hosts wrote one store";
/// What `writers` states in the place of [`WRITERS`] in the record of a start that takes over on a made mark. The former
/// serves up to the fence and can still publish to its own directory while the second host writes the copy: the sentence
/// claims one writer of each directory and no order of the two hosts' writes.
pub(crate) const MADE_WRITERS: &str = "no two hosts wrote one store: the former owner's directory was copied while \
                                       the former served";

pub(crate) fn host() -> Host {
    Host::new(2).expect("a nonzero host")
}

pub(crate) fn pair() -> Pair {
    let incarnation = Incarnation::new(2).expect("a keyed incarnation");
    Pair {
        exhid: Exhid::new([2; 16]).expect("a nonzero host identifier"),
        key: ReservationKey::attachment(incarnation),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) at_us: u64,
    pub(crate) volume: String,
    pub(crate) rows: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) former: InstanceId,
    pub(crate) session: u64,
    pub(crate) detached_us: u64,
    pub(crate) listings: [Listed; 2],
}

fn listed(text: &str) -> Option<Listed> {
    let (at, named) = text.split_once(':')?;
    let (volume, rows) = named.split_once(':')?;
    crate::failover::records::VolumeId::new(volume)?;
    let plain = !at.is_empty() && at.bytes().all(|byte| byte.is_ascii_digit());
    let at_us = plain.then(|| at.parse::<u64>().ok()).flatten()?;
    let row = |row: &str| {
        let formed =
            !row.is_empty() && row.len() <= 63 && row.bytes().all(|byte| byte.is_ascii_graphic());
        formed.then(|| row.to_owned())
    };
    let rows = match rows {
        "" => Some(Vec::new()),
        rows => rows.split(',').map(row).collect(),
    };
    Some(Listed {
        at_us,
        volume: volume.to_owned(),
        rows: rows?,
    })
}

impl Words {
    const SHORT: [&str; 5] = [
        FORMER_INSTANCE,
        FORMER_SESSION,
        DETACHED_US,
        LISTINGS[0],
        LISTINGS[1],
    ];

    pub(crate) fn names() -> Vec<String> {
        Self::SHORT.map(Reader::name).to_vec()
    }

    pub(crate) fn passed(var: Var<'_>) -> Result<Vec<(String, String)>, String> {
        let reader = Reader(var);
        (Self::SHORT.iter())
            .map(|short| Ok((Reader::name(short), reader.text(short)?)))
            .collect()
    }

    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let reader = Reader(var);
        let former = reader.text(FORMER_INSTANCE)?;
        let former = InstanceId::new(&former).ok_or_else(|| Reader::name(FORMER_INSTANCE))?;
        let session = reader.number(FORMER_SESSION)?;
        if !crate::storage::recovery::Session::is_activated(session) {
            return Err(Reader::name(FORMER_SESSION));
        }
        let detached_us = reader.number(DETACHED_US)?;
        let listing = |short: &str| {
            let text = reader.text(short)?;
            listed(&text).ok_or_else(|| Reader::name(short))
        };
        let listings = [listing(LISTINGS[0])?, listing(LISTINGS[1])?];
        Ok(Self {
            former,
            session,
            detached_us,
            listings,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Former {
    pub(crate) host: Host,
    pub(crate) pair: Option<Pair>,
    pub(crate) generation: u64,
    pub(crate) attempts: u32,
}

type Refusal = (&'static str, String);
type Played = (&'static str, Option<u64>, String);
type Reported = (Option<u64>, Vec<u8>);
type Registered = (String, u64);
type Digests = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Behind {
    pub(crate) ordinal: u64,
    pub(crate) session: u64,
    pub(crate) boots: [String; 2],
    pub(crate) tries: u64,
}

pub(crate) struct Taking {
    pub(crate) words: Option<Words>,
    made: bool,
    wall_us: Rc<dyn Fn() -> Option<u64>>,
    acts: RefCell<Vec<Played>>,
    reports: Rc<RefCell<Vec<Reported>>>,
    carried: RefCell<Option<Digests>>,
    behind: RefCell<Option<Behind>>,
    former: Cell<Option<Former>>,
    target: Cell<Option<Target>>,
    barrier: Cell<Option<crate::storage::store::Version>>,
    pub(crate) unmarked: Cell<bool>,
}

pub(crate) fn wall_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_REALTIME).map(|ticks| ticks / 1_000)
}

fn session_named(record: &ShardRecord) -> Option<u64> {
    let generation = u32::try_from(record.generation.get()).ok()?;
    Some(session_of(generation, record.attempts.checked_mul(2)?))
}

fn text_of(dir: &Path, name: &str) -> Result<String, String> {
    match state::read(dir, name) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(format!("{name} is absent")),
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    }
}

/// `filed` holds one row of a store's listing behind the row of the name `last`: the names rise, and the digest is 64
/// lowercase hexadecimal digits.
///
/// # Errors
///
/// The one of the two that the row breaks.
pub(super) fn filed(last: &str, (name, sha256): (&str, &str)) -> Result<(), String> {
    if name <= last {
        return Err("the listed files' names do not rise".to_owned());
    }
    let digit = |digit: u8| matches!(digit, b'0'..=b'9' | b'a'..=b'f');
    match sha256.len() == 64 && sha256.bytes().all(digit) {
        true => Ok(()),
        false => Err("a listed file's sha256 is no 64 lowercase hexadecimal digits".to_owned()),
    }
}

/// `digests` lists each file of the store of the state directory `state`, by its name and the SHA-256 of its bytes, in
/// the order of the names. It opens the store directory once, with no link followed, and reads each file through that
/// one.
///
/// Limit: it reads the directory that stands at the store's name then. The store's client opens that name by itself, and
/// nothing here holds the two to one directory.
pub(super) fn digests(state: &Path) -> Result<Digests, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(state.join(crate::soak::STORE_DIR));
    let entries = dir.and_then(|dir| Ok((std::fs::read_dir(pinned(&dir))?, dir)));
    let (entries, dir) = match entries {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("soak store: the state directory holds no store directory".to_owned());
        }
        Err(error) => return Err(format!("the store directory: {:?}", error.kind())),
    };
    let dir = &pinned(&dir);
    let mut files = Digests::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("the store directory: {:?}", error.kind()))?;
        let name = entry.file_name().into_string();
        let name = name.map_err(|_| "the store directory holds a name that is no text")?;
        if files.len() == STORE_FILES {
            return Err(format!(
                "the store directory holds more than {STORE_FILES} files"
            ));
        }
        let bytes = match state::read_bounded(dir, &name, state::TEXT_LIMIT) {
            Ok(Some(bytes)) if bytes.len() <= state::TEXT_LIMIT => bytes,
            Ok(Some(_)) => return Err(format!("the store's {name} passes a record file's size")),
            Ok(None) => return Err(format!("the store's {name} went behind its listing")),
            Err(error) => return Err(format!("the store's {name}: {error}")),
        };
        files.push((name, sha256_of(&bytes)));
    }
    files.sort();
    Ok(files)
}

fn followed(dir: &Path, (run, cycle, ordinal): (&str, u64, u64)) -> Result<Behind, String> {
    let stands = |name: String| match state::read(dir, &name) {
        Ok(read) => Ok(read.is_some()),
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    };
    let boot = |ordinal: u64| {
        let name = format!("cell-start.{ordinal}");
        let value: Value = serde_json::from_str(&text_of(dir, &name)?)
            .map_err(|_| format!("{name} is no JSON text"))?;
        let named = value["run"] == run && value["cycle"] == cycle && value["ordinal"] == ordinal;
        let boot = value["boot_id"].as_str().filter(|boot| !boot.is_empty());
        (boot.filter(|_| named).map(str::to_owned))
            .ok_or_else(|| format!("{name} states no boot of this start"))
    };
    let (mut before, mut tries) = (ordinal, 0_u64);
    loop {
        before = before
            .checked_sub(1)
            .filter(|before| *before > 0)
            .ok_or("no start ahead of this one entered a tenure")?;
        if stands(format!("cell-tenure.{before}"))? {
            break;
        }
        if stands(format!("cell-open.{before}"))? {
            return Err(format!(
                "start {before} left an open record and entered no tenure"
            ));
        }
        // A start with neither record is a try only where no other record of an entered owner stands for it.
        if let Some(name) = super::hold::left(dir, before)? {
            return Err(format!("{name} stands with no tenure record of its start"));
        }
        boot(before)?;
        tries += 1;
    }
    let record = Record::parse(&text_of(dir, &record_name(before))?)?;
    let open = Opening::parse(&text_of(dir, &format!("cell-open.{before}"))?);
    let open = open.ok_or("the open record does not parse")?;
    let named = (record.run.as_str(), record.cycle, record.ordinal) == (run, cycle, before);
    if !record.takeover || !named || open.open == Opened::Refused {
        return Err(format!(
            "start {before} is no accepted takeover of this run and cycle"
        ));
    }
    record.held_to(&open)?;
    if record.made {
        return Err(format!(
            "start {before} took over on a mark that the exercise made, and no restart stands behind one"
        ));
    }
    let session = record.session.ok_or("the takeover names no tenure")?;
    Ok(Behind {
        ordinal: before,
        session,
        boots: [boot(before)?, boot(ordinal)?],
        tries,
    })
}

impl Taking {
    pub(crate) fn new(words: Option<Words>, wall_us: Rc<dyn Fn() -> Option<u64>>) -> Self {
        Self {
            words,
            made: false,
            wall_us,
            acts: RefCell::new(Vec::with_capacity(ACTS.len())),
            reports: Rc::new(RefCell::new(Vec::with_capacity(REPORTS))),
            carried: RefCell::new(None),
            behind: RefCell::new(None),
            former: Cell::new(None),
            target: Cell::new(None),
            barrier: Cell::new(None),
            unmarked: Cell::new(false),
        }
    }

    /// `armed` is `self` for a start of the form `given`, whose record states a made mark for the forms that take one.
    /// The form alone decides it: nothing here tells made words from the provider's readings.
    pub(crate) fn armed(self, given: Option<Form>) -> Self {
        let made = given.is_some_and(Form::made);
        Self { made, ..self }
    }

    pub(crate) fn tap(&self) -> Tap {
        let (reports, wall) = (Rc::clone(&self.reports), Rc::clone(&self.wall_us));
        Rc::new(move |bytes: &[u8]| {
            let mut reports = reports.borrow_mut();
            if reports.len() < REPORTS {
                reports.push((wall(), bytes.to_vec()));
            }
        })
    }

    pub(crate) fn admitted(
        &self,
        lock: &crate::bind::OwnerLock,
        binding: &crate::failover::record::Binding,
        (dir, start): (&Path, (&str, u64, u64)),
    ) -> Result<(), String> {
        if self.words.is_some() {
            *self.carried.borrow_mut() = Some(digests(&lock.directory().anchored())?);
        }
        let bound = (crate::failover::records::VolumeId::new(&binding.volume))
            .zip(InstanceId::new(&binding.instance));
        let (volume, instance) =
            bound.ok_or("the local record's binding names no volume or instance")?;
        let holder = &Holder {
            volume,
            host: host(),
            instance,
        };
        let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
        let record = match client.read::<ShardRecord>(Key::Shard(shard)) {
            Ok(read) => read.into_value(),
            Err(StoreError::Absent) => return Err("the store holds no shard record".to_owned()),
            Err(error) => return Err(format!("the shard record: {error:?}")),
        };
        let Some(words) = &self.words else {
            let own = record.owner == holder.host && record.active == holder.volume;
            if !own || record.attempts == 0 {
                return Err(
                    "the shard record names no tenure of this host on the bound volume: a restart \
                     follows this host's own takeover"
                        .to_owned(),
                );
            }
            let behind = followed(dir, start)
                .map_err(|why| format!("a restart follows an accepted takeover: {why}"))?;
            if session_named(&record) != Some(behind.session) {
                return Err(
                    "a restart follows an accepted takeover: the shard record names another \
                     tenure than the takeover's record"
                        .to_owned(),
                );
            }
            *self.behind.borrow_mut() = Some(behind);
            return Ok(());
        };
        if record.owner == holder.host || session_named(&record) != Some(words.session) {
            let named = Reader::name(FORMER_SESSION);
            return Err(format!(
                "the shard record names another tenure than {named} states"
            ));
        }
        if record.active != holder.volume {
            return Err("the shard record names another volume than the bound one".to_owned());
        }
        if record.checkpoint.map(|named| named.session) != Some(words.session) {
            let named = Reader::name(FORMER_SESSION);
            return Err(format!(
                "the shard record names no checkpoint of the tenure {named} states"
            ));
        }
        for (listing, short) in words.listings.iter().zip(LISTINGS) {
            let named = Reader::name(short);
            if listing.volume != holder.volume.as_str() {
                return Err(format!("{named} names another volume than the bound one"));
            }
            let own = holder.instance.as_str();
            if !listing.rows.iter().any(|row| row == own) {
                return Err(format!(
                    "{named} lists no attachment of this host's instance"
                ));
            }
        }
        let held = match client.read::<VolumeRecord>(Key::Volume(holder.volume)) {
            Ok(read) => read.into_value(),
            Err(StoreError::Absent) => {
                return Err("the store holds no record of the bound volume".to_owned());
            }
            Err(error) => return Err(format!("the volume record: {error:?}")),
        };
        if held.latest(holder.host).is_some() {
            return Err("the volume record holds an entry of this host".to_owned());
        }
        let bound = held
            .latest(record.owner)
            .and_then(|(_, event)| event.instance);
        if bound != Some(words.former) {
            let named = Reader::name(FORMER_INSTANCE);
            return Err(format!(
                "{named} names another instance than the owner's entry binds"
            ));
        }
        for page in 0..record.pages.get() {
            match client.read::<CoveragePage>(Key::Page(shard, page)) {
                Ok(read) if read.value().fence == words.session => {}
                Ok(_) => {
                    let named = Reader::name(FORMER_SESSION);
                    return Err(format!(
                        "coverage page {page} is fenced at another session than {named} states"
                    ));
                }
                Err(StoreError::Absent) => return Err(format!("coverage page {page} is absent")),
                Err(error) => return Err(format!("coverage page {page}: {error:?}")),
            }
        }
        self.former.set(Some(Former {
            host: record.owner,
            pair: held.enrolled(record.owner),
            generation: record.generation.get(),
            attempts: record.attempts,
        }));
        Ok(())
    }

    fn act<T>(&self, name: &'static str, played: Result<T, ReconcileError>) -> Result<T, Refusal> {
        let outcome = match &played {
            Ok(_) => "ok".to_owned(),
            Err(error) => format!("{error:?}"),
        };
        (self.acts.borrow_mut()).push((name, (self.wall_us)(), outcome.clone()));
        played.map_err(|_| (name, outcome))
    }
}

impl Taking {
    fn read<T>(&self, read: Result<T, StoreError>) -> Result<T, Refusal> {
        read.map_err(|error| {
            let outcome = format!("{:?}", ReconcileError::Store(error));
            (self.acts.borrow_mut()).push(("read", (self.wall_us)(), outcome.clone()));
            ("read", outcome)
        })
    }

    fn attached<S: Store, L: WatermarkLog>(
        &self,
        steps: &mut Reconciler<S, L>,
        gate: &StandbyGate,
        (shard, holder): (Shard, &Holder),
        (bounds, words): (&crate::failover::bounds::Bounds, &Words),
    ) -> Result<(), Refusal> {
        let record = self.read(steps.read::<ShardRecord>(Key::Shard(shard)))?;
        let peers = [Peer {
            host: record.value().owner,
            instance: words.former,
        }];
        let binding = Binding {
            instance: holder.instance,
            unbound: &peers,
            listing: None,
            stated: &[],
        };
        let (volume, host) = (holder.volume, holder.host);
        let recorded = steps.record_standby(gate, shard, volume, host, ERA, bounds, &binding);
        self.act("attach", recorded.map(drop))?;
        let barrier = self.read(steps.read::<ShardRecord>(Key::Shard(shard)))?;
        self.barrier.set(Some(barrier.version()));
        Ok(())
    }

    fn fenced<S: Store, L: WatermarkLog>(
        &self,
        steps: &mut Reconciler<S, L>,
        gate: &StandbyGate,
        (shard, holder): (Shard, &Holder),
        (bounds, words): (&crate::failover::bounds::Bounds, &Words),
        (pair, persisted): (Pair, Option<String>),
    ) -> Result<(), Refusal> {
        let held = self.read(steps.read::<VolumeRecord>(Key::Volume(holder.volume)))?;
        let record = self.read(steps.read::<ShardRecord>(Key::Shard(shard)))?;
        let barred = Some(record.version()) != self.barrier.get();
        let outcome = match held.value().enrolled(holder.host) == Some(pair) && barred {
            true => Ok(()),
            false => Err(persisted.unwrap_or_else(|| {
                "the records show no enrollment of this host's pair behind its barrier write"
                    .to_owned()
            })),
        };
        let word = outcome.clone().err().unwrap_or_else(|| "seen".to_owned());
        (self.acts.borrow_mut()).push(("enroll", (self.wall_us)(), word));
        outcome.map_err(|why| ("enroll", why))?;
        let target = Target::of(record.value());
        self.target.set(Some(target));
        let candidate = crate::failover::standbys::tests::roomy(holder.host);
        let population = Population { cap: 1 };
        let slot = steps.reserve(
            gate,
            &population,
            bounds,
            ZONE,
            shard,
            target,
            &candidate,
            |_| None,
            |_, _, _| false,
        );
        let slot = self.act("reserve", slot)?;
        let designated = steps.designate(gate, &slot, holder.volume);
        self.act("designate", designated.map(drop))?;
        let peers = [
            Peer {
                host: target.owner,
                instance: words.former,
            },
            Peer {
                host: holder.host,
                instance: holder.instance,
            },
        ];
        let second = &words.listings[1];
        let behind = (self.wall_us)().and_then(|now| now.checked_sub(second.at_us));
        if !behind.is_some_and(|behind| behind <= FRESH_US) {
            let why =
                "the second listing lies ahead of this host's reading or more than 900 s behind it";
            return Err(("mark", why.to_owned()));
        }
        let (standby, former) = (holder.host, target.owner);
        let shown = &words.listings[0].rows;
        let ended = (steps.deposition(gate, shard, target, standby, former, &peers, &[])).and_then(
            |witness| {
                steps.end_deposed(
                    gate,
                    &witness,
                    Some(words.former),
                    &peers,
                    shown,
                    (&[], &[]),
                )
            },
        );
        self.act("end", ended)?;
        if self.unmarked.get() {
            return Ok(());
        }
        let listings = [0, 1].map(|at| Listing {
            at: words.listings[at].at_us,
            instances: &words.listings[at].rows,
        });
        let timing = Settle {
            requested: words.detached_us,
            settle: SETTLE_US,
        };
        let newest = || Ok(words.listings[1].rows.clone());
        let marked = (steps.deposition(gate, shard, target, standby, former, &peers, &[]))
            .and_then(|witness| {
                steps.mark_deposed(gate, &witness, &peers, &listings, &[], timing, newest)
            });
        self.act("mark", marked)
    }
}

impl Taking {
    pub(crate) fn enrolled<S: Store, L: WatermarkLog>(
        &self,
        (lock, pair): (&crate::bind::OwnerLock, Pair),
        inputs: &Inputs,
        (client, local): (&mut Client<S, L>, &FreshRecords<'_>),
        (arena, clock, time): (&BufferArena<TestPlatform>, &dyn ServingClock, &Source<'_>),
    ) -> Result<(), Refusal> {
        let Some(words) = &self.words else {
            return Ok(());
        };
        let (steps, _) =
            crate::soak::store::reconciler_client(lock).map_err(|why| (CARRIED, why))?;
        let mut steps = Reconciler::new(steps);
        let (gate, standby) = (HostGate::qualified(), StandbyGate::qualified());
        let (shard, holder, bounds) = (inputs.shard(), *inputs.holder(), inputs.bounds());
        let (stop, refused) = (AtomicBool::new(false), RefCell::new(None));
        let persisted = RefCell::new(None);
        let turn = Cell::new(0_u32);
        let named = (shard, &holder);
        let period = |_: u64| {
            let played = match turn.replace(turn.get().saturating_add(1)) {
                0 => self.attached(&mut steps, &standby, named, (&bounds, words)),
                _ => {
                    stop.store(true, Ordering::Release);
                    let persisted = persisted.borrow_mut().take();
                    self.fenced(
                        &mut steps,
                        &standby,
                        named,
                        (&bounds, words),
                        (pair, persisted),
                    )
                }
            };
            if let Err(refusal) = played {
                stop.store(true, Ordering::Release);
                *refused.borrow_mut() = Some(refusal);
            }
            true
        };
        let persist = |key: ReservationKey| {
            let kept = (LocalSource::local(local).map_err(|_| AdmissionError::Record)).and_then(
                |record| match record.pair() == pair && pair.key == key {
                    true => Ok(record),
                    false => Err(AdmissionError::Key),
                },
            );
            if let Err(error) = &kept {
                *persisted.borrow_mut() = Some(format!("Persist({error:?})"));
            }
            kept
        };
        let connect = || -> crate::storage::device::spdk::connect::Connected<SimDisk> {
            Err(ConnectError::Attach(SpdkAttachError::Connect))
        };
        let link = Link::default();
        let mut recovery = RecoveryStatus::NO_ATTEMPT;
        let boot_us = || {
            let ticks = crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME);
            ticks.map_or(u64::MAX, |ticks| ticks / 1_000)
        };
        let mut plane = crate::failover::fresh::tests::plane_of(&holder);
        let waited = crate::host::incarnation::standby(
            (&gate, &standby, time),
            (
                &link,
                crate::host::link::tests::run(std::process::id()),
                &mut crate::host::Settling::new(false),
            ),
            (inputs, &|_| None, &mut |_, _, _, _| Ok(())),
            (client, &mut plane, local),
            Device {
                connect,
                arena,
                clock,
                single: None,
            },
            Box::new(BootClock::default()),
            &mut recovery,
            Waiting {
                stop: &stop,
                period,
                now: boot_us,
                window_us: 0,
                persist,
                attached: &mut || true,
            },
        );
        match waited {
            Err(ended) if ended.exit == Exit::Stopped => {}
            Err(ended) => {
                return Err((
                    "wait",
                    format!("the enrollment's wait ended {:?}", ended.exit),
                ));
            }
            Ok(_) => return Err(("wait", "the enrollment's wait returned a tenure".to_owned())),
        }
        match refused.into_inner() {
            Some(refusal) => Err(refusal),
            None => Ok(()),
        }
    }

    pub(crate) fn planted(&self, link: &Link, shard: Shard) {
        if let (true, Some(target)) = (self.unmarked.get(), self.target.get()) {
            let witness = crate::failover::detect::host::Revalidated {
                shard,
                target,
                until_us: u64::MAX,
            };
            let _ = link.inbox.deliver(crate::host::Inbound::Nominate(witness));
        }
    }

    pub(crate) fn waits(&self) -> bool {
        self.words.is_some()
    }

    pub(crate) fn refusal(&self, status: &RecoveryStatus, now_us: u64) -> Option<String> {
        let (recovery, _) = status.takeover(now_us)?;
        recovery.check.map(|check| format!("takeover {check:?}"))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn paired(pair: Pair) -> Value {
    json!({"host_id": hex(&pair.exhid.bytes()), "key": pair.key.encode()})
}

/// What the bytes of one Report state: the generation, the reservation's type and each registrant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Report {
    pub(super) generation: u32,
    #[serde(rename = "type")]
    pub(super) reservation: u8,
    pub(super) rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Row {
    pub(super) cntlid: u16,
    pub(super) holder: bool,
    pub(super) key: u64,
    pub(super) host_id: String,
}

impl Report {
    /// `None` for bytes that end ahead of the header's 64 or of a declared registrant.
    pub(super) fn of(bytes: &[u8]) -> Option<Self> {
        let header: &[u8; 64] = bytes.first_chunk()?;
        let count = usize::from(u16::from_le_bytes([header[5], header[6]]));
        let row = |at: usize| {
            let start = at.checked_mul(64)?.checked_add(64)?;
            let row = bytes.get(start..start.checked_add(64)?)?;
            Some(Row {
                cntlid: u16::from_le_bytes([row[0], row[1]]),
                holder: row[2] & 1 == 1,
                key: u64::from_le_bytes(row[8..16].try_into().ok()?),
                host_id: hex(&row[16..32]),
            })
        };
        Some(Self {
            generation: u32::from_le_bytes(*header.first_chunk()?),
            reservation: header[4],
            rows: (0..count).map(row).collect::<Option<_>>()?,
        })
    }
}

fn rows(bytes: &[u8]) -> Option<Vec<Row>> {
    Report::of(bytes).map(|report| report.rows)
}

fn exclusive(bytes: &[u8], limits: ReservationLimits) -> bool {
    let row = Registrant {
        cntlid: 0,
        pair: pair(),
        holder: false,
    };
    let mut parsed = vec![row; limits.registrants() as usize];
    parse_extended_report(bytes, limits, 0, &mut parsed)
        .is_ok_and(|report| report.rtype == ReservationType::ExclusiveAccess)
}

pub(crate) struct Stated<'s> {
    pub(crate) run: &'s str,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) instance: &'s str,
    pub(crate) pair: Pair,
    pub(crate) open: &'s str,
    pub(crate) code: &'s str,
    pub(crate) session: Option<(u64, u64)>,
}

impl Taking {
    pub(crate) fn line(&self, stated: &Stated<'_>) -> String {
        let tenure = |session: u64| ((session & u64::from(u32::MAX)) / 2, session);
        let (attempts, session) = match stated.session {
            Some((_, session)) => (Some(tenure(session).0), Some(session)),
            None => (None, None),
        };
        let successor = json!({
            "instance": stated.instance,
            "host": host().get(),
            "pair": paired(stated.pair),
            "generation": stated.session.map(|(generation, _)| generation),
            "attempts": attempts,
            "session": session,
        });
        let reports: Vec<Value> = (self.reports.borrow().iter())
            .map(|(at_us, bytes)| json!({"at_us": at_us, "bytes": hex(bytes), "rows": rows(bytes)}))
            .collect();
        let mut value = json!({
            "form": FORM,
            "run": stated.run,
            "cycle": stated.cycle,
            "ordinal": stated.ordinal,
            "successor": successor,
            "reports": reports,
            "open": stated.open,
            "reason_code": stated.code,
        });
        let Some(words) = &self.words else {
            let behind = self.behind.borrow();
            value["start"] = "restart".into();
            value["store"] = "own".into();
            value["behind"] = (behind.as_ref())
                .map(|behind| json!({"ordinal": behind.ordinal, "session": behind.session, "boot_id": behind.boots[0]}))
                .into();
            value["boot_id"] = behind.as_ref().map(|behind| behind.boots[1].clone()).into();
            value["tries"] = behind.as_ref().map(|behind| behind.tries).into();
            return format!("{value}\n");
        };
        let former = self.former.get().map(|former| {
            let generation = u32::try_from(former.generation).ok();
            let session = (generation.zip(former.attempts.checked_mul(2)))
                .map(|(generation, epoch)| session_of(generation, epoch));
            json!({
                "instance": words.former.as_str(),
                "host": former.host.get(),
                "pair": former.pair.map(paired),
                "generation": former.generation,
                "attempts": former.attempts,
                "session": session,
            })
        });
        let listings: Vec<Value> = (words.listings.iter())
            .map(|listed| json!({"at_us": listed.at_us, "volume": listed.volume, "instances": listed.rows}))
            .collect();
        let acts: Vec<Value> = (self.acts.borrow().iter())
            .map(|(act, at_us, outcome)| json!({"act": act, "at_us": at_us, "outcome": outcome}))
            .collect();
        let carried = self.carried.borrow().as_ref().map(|files| {
            let file = |(name, sha256): &(String, String)| json!({"name": name, "sha256": sha256});
            files.iter().map(file).collect::<Vec<Value>>()
        });
        value["start"] = "takeover".into();
        value["store"] = CARRIED.into();
        value["carried"] = carried.into();
        value["former"] = former.into();
        value["detached_us"] = words.detached_us.into();
        value["settle_us"] = SETTLE_US.into();
        value["listings"] = listings.into();
        value["acts"] = acts.into();
        value["zone_loop"] = mark_of(self.made).into();
        if self.made {
            value[DETACH] = NO_DETACH.into();
        }
        value["waits"] = WAITED.into();
        value["writers"] = writers_of(self.made).into();
        format!("{value}\n")
    }
}

/// The sentence of a takeover's record on where its mark came from.
fn mark_of(made: bool) -> &'static str {
    if made { MADE } else { PLAYED }
}

/// The sentence of a takeover's record on who wrote the store, which goes with the sentence of [`mark_of`].
fn writers_of(made: bool) -> &'static str {
    if made { MADE_WRITERS } else { WRITERS }
}

pub(crate) fn record_name(ordinal: u64) -> String {
    format!("cell-successor.{ordinal}")
}

/// `made` is whether a takeover's record states that the exercise made its mark. The reader takes it only as one whole
/// pairing: the member [`DETACH`] with its one value beside [`MADE`] and [`MADE_WRITERS`], or no such member beside
/// [`PLAYED`] and [`WRITERS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) takeover: bool,
    pub(crate) made: bool,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) former: Option<u64>,
    pub(crate) former_instance: Option<String>,
    pub(crate) session: Option<u64>,
    pub(crate) acts: Vec<(String, Option<u64>, String)>,
    pub(crate) listings: Vec<u64>,
    pub(crate) detached_us: u64,
    pub(crate) reports: Vec<Option<u64>>,
    pub(crate) holders: Vec<(usize, Vec<Registered>)>,
    pub(crate) hosts: (Option<Registered>, Option<Registered>),
    pub(crate) carried: Option<usize>,
    pub(crate) behind: Option<Behind>,
    pub(crate) open: String,
    pub(crate) reason_code: String,
}

const RESTART: [&str; 10] = [
    "cycle",
    "form",
    "open",
    "ordinal",
    "reason_code",
    "reports",
    "run",
    "start",
    "store",
    "successor",
];
const RESTARTED: [&str; 3] = ["behind", "boot_id", "tries"];
const TAKEOVER: [&str; 9] = [
    "acts",
    "carried",
    "detached_us",
    "former",
    "listings",
    "settle_us",
    "waits",
    "writers",
    "zone_loop",
];
const TENURE: [&str; 6] = [
    "attempts",
    "generation",
    "host",
    "instance",
    "pair",
    "session",
];

fn members<'v>(
    value: &'v Value,
    names: &[&str],
    what: &str,
) -> Result<&'v serde_json::Map<String, Value>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| format!("{what} is no object"))?;
    let held = names.iter().all(|name| object.contains_key(*name));
    match held && object.len() == names.len() {
        true => Ok(object),
        false => Err(format!("{what} holds other members than {names:?}")),
    }
}

fn optional(value: &Value, what: &str) -> Result<Option<u64>, String> {
    match value {
        Value::Null => Ok(None),
        value => (value.as_u64().map(Some)).ok_or_else(|| format!("{what} is no number")),
    }
}

impl Record {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let line = text
            .strip_suffix('\n')
            .ok_or("the record ends in no line feed")?;
        let value: Value = serde_json::from_str(line).map_err(|_| "the record is no JSON line")?;
        if serde_json::to_string(&value).ok().as_deref() != Some(line) {
            return Err("the record is not in its canonical form".to_owned());
        }
        let takeover = match value["start"].as_str() {
            Some("takeover") => true,
            Some("restart") => false,
            _ => return Err("the record states no start".to_owned()),
        };
        let mut names = RESTART.to_vec();
        names.extend(match takeover {
            true => &TAKEOVER[..],
            false => &RESTARTED[..],
        });
        let made = takeover && value.get(DETACH).is_some();
        names.extend(made.then_some(DETACH));
        let object = members(&value, &names, "the record")?;
        let number =
            |name: &str| (object[name].as_u64()).ok_or_else(|| format!("{name} is no number"));
        let word = |name: &str| {
            let word = object[name].as_str().map(str::to_owned);
            word.ok_or_else(|| format!("{name} is no text"))
        };
        if number("form")? != FORM {
            return Err("the record is of another form".to_owned());
        }
        let store = match takeover {
            true => CARRIED,
            false => "own",
        };
        if word("store")? != store {
            return Err(format!("the record's store is not {store}"));
        }
        let successor = members(&object["successor"], &TENURE, "successor")?;
        let session = optional(&successor["session"], "the successor's session")?;
        let reports = (object["reports"].as_array()).ok_or("reports is no array")?;
        let mut stamped = Vec::with_capacity(reports.len());
        let mut held = Vec::with_capacity(reports.len());
        let keyed = |row: &Value| Some((row["host_id"].as_str()?.to_owned(), row["key"].as_u64()?));
        let host_id = |tenure: &Value| keyed(&tenure["pair"]);
        let limits = super::owner::limits()
            .map_err(|refused| format!("the reservation limits: {}", refused.code))?;
        for report in reports {
            let report = members(report, &["at_us", "bytes", "rows"], "a report")?;
            let bytes = report["bytes"]
                .as_str()
                .ok_or("a report's bytes are no text")?;
            let digits = bytes
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
            if !digits || bytes.len() % 2 != 0 {
                return Err("a report's bytes are no lowercase hexadecimal".to_owned());
            }
            stamped.push(optional(&report["at_us"], "a report's at_us")?);
            let raw: Option<Vec<u8>> = (bytes.as_bytes().chunks(2))
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
                .collect();
            if json!(raw.as_deref().and_then(rows)) != report["rows"] {
                return Err("a report's rows are not what its bytes hold".to_owned());
            }
            let listed = report["rows"].as_array().map_or(&[][..], Vec::as_slice);
            let holds = raw.as_deref().is_some_and(|raw| exclusive(raw, limits));
            let holding = listed.iter().filter(|row| holds && row["holder"] == true);
            held.push((listed.len(), holding.filter_map(keyed).collect()));
        }
        if reports.len() > REPORTS {
            return Err(format!("the record holds more than {REPORTS} reports"));
        }
        let mut record = Self {
            takeover,
            made,
            run: word("run")?,
            cycle: number("cycle")?,
            ordinal: number("ordinal")?,
            former: None,
            former_instance: None,
            session,
            acts: Vec::new(),
            listings: Vec::new(),
            detached_us: 0,
            reports: stamped,
            holders: held,
            hosts: (None, host_id(&object["successor"])),
            carried: None,
            behind: None,
            open: word("open")?,
            reason_code: word("reason_code")?,
        };
        if !takeover {
            let own = match &object["boot_id"] {
                Value::Null => None,
                boot => Some(boot.as_str().ok_or("boot_id is no text")?.to_owned()),
            };
            let behind = match &object["behind"] {
                Value::Null => None,
                behind => {
                    let behind = members(behind, &["boot_id", "ordinal", "session"], "behind")?;
                    let whole = (behind["ordinal"].as_u64())
                        .zip(behind["session"].as_u64())
                        .zip(behind["boot_id"].as_str());
                    Some(whole.ok_or("behind states no ordinal, session and boot")?)
                }
            };
            let tries = optional(&object["tries"], "tries")?;
            record.behind = match (behind, own, tries) {
                (Some(((ordinal, session), boot)), Some(own), Some(tries)) => Some(Behind {
                    ordinal,
                    session,
                    boots: [boot.to_owned(), own],
                    tries,
                }),
                (None, None, None) => None,
                _ => {
                    return Err("behind, boot_id and tries stand one without another".to_owned());
                }
            };
            return Ok(record);
        }
        if !object["carried"].is_null() {
            let files = object["carried"].as_array().ok_or("carried is no array")?;
            let mut last = "";
            for file in files {
                let file = members(file, &["name", "sha256"], "a carried file")?;
                let name = file["name"].as_str().unwrap_or_default();
                let sha256 = file["sha256"].as_str().unwrap_or_default();
                filed(last, (name, sha256))?;
                last = name;
            }
            record.carried = Some(files.len());
        }
        if made && word(DETACH)? != NO_DETACH {
            return Err(format!("{DETACH} states another word than {NO_DETACH}"));
        }
        for (name, sentence) in [
            ("zone_loop", mark_of(made)),
            ("waits", WAITED),
            ("writers", writers_of(made)),
        ] {
            if word(name)? != sentence {
                return Err(format!("{name} states another sentence"));
            }
        }
        if number("settle_us")? != SETTLE_US {
            return Err("settle_us is not the product's settle time".to_owned());
        }
        record.detached_us = number("detached_us")?;
        if !object["former"].is_null() {
            let former = members(&object["former"], &TENURE, "former")?;
            record.former = optional(&former["session"], "the former's session")?;
            record.hosts.0 = host_id(&object["former"]);
            record.former_instance = match &former["instance"] {
                Value::Null => None,
                Value::String(id) if InstanceId::new(id).is_some() => Some(id.clone()),
                _ => return Err("the former's instance is no instance ID".to_owned()),
            };
        }
        let listings = (object["listings"].as_array()).filter(|listings| listings.len() == 2);
        for listing in listings.ok_or("listings holds other than two listings")? {
            let listing = members(listing, &["at_us", "instances", "volume"], "a listing")?;
            let at_us = listing["at_us"]
                .as_u64()
                .ok_or("a listing's at_us is no number")?;
            let rows = listing["instances"].as_array();
            let texts = rows.is_some_and(|rows| rows.iter().all(Value::is_string));
            if !texts || !listing["volume"].is_string() {
                return Err("a listing's volume or instances are no text".to_owned());
            }
            record.listings.push(at_us);
        }
        let acts = object["acts"].as_array().ok_or("acts is no array")?;
        for (at, act) in acts.iter().enumerate() {
            let act = members(act, &["act", "at_us", "outcome"], "an act")?;
            let name = act["act"].as_str().ok_or("an act's name is no text")?;
            let read = name == "read" && at + 1 == acts.len();
            if !read && ACTS.get(at) != Some(&name) {
                return Err(format!(
                    "act {at} is {name}: the acts are {ACTS:?} in that order"
                ));
            }
            let outcome = act["outcome"]
                .as_str()
                .ok_or("an act's outcome is no text")?;
            let at_us = optional(&act["at_us"], "an act's at_us")?;
            record
                .acts
                .push((name.to_owned(), at_us, outcome.to_owned()));
        }
        Ok(record)
    }

    /// `held_to` holds an accepted open to a warm one behind the rules of [`held_beside`](Self::held_beside).
    pub(crate) fn held_to(&self, open: &Opening) -> Result<(), String> {
        self.held_beside(open)?;
        match open.open {
            super::super::cell::owner::Opened::Cold => Err(format!(
                "the open record says {}: a successor's start opens warm",
                open.open.word()
            )),
            _ => Ok(()),
        }
    }

    /// `held_beside` holds the record to the open record of its start, whichever way that start opened: a takeover whose
    /// start then opened cold took the volume over all the same.
    pub(crate) fn held_beside(&self, open: &Opening) -> Result<(), String> {
        if (self.run.as_str(), self.cycle) != (open.run.as_str(), open.cycle) {
            return Err("the record is of another run or cycle than the open record".to_owned());
        }
        if (self.open.as_str(), &self.reason_code) != (open.open.word(), &open.reason_code) {
            return Err("the record states another open than the open record".to_owned());
        }
        let acts = self.acts.iter().map(|(_, at_us, _)| *at_us);
        let read: Option<Vec<u64>> = acts.chain(self.reports.iter().copied()).collect();
        if !read.is_some_and(|read| read.windows(2).all(|pair| pair[0] <= pair[1])) {
            return Err(
                "an act or a Report states no reading, or one below the reading before it"
                    .to_owned(),
            );
        }
        let accepted = open.open != super::super::cell::owner::Opened::Refused;
        if !accepted {
            let played = (self.acts.iter())
                .filter(|(_, _, outcome)| matches!(outcome.as_str(), "ok" | "seen"));
            return match self.takeover && played.count() != ACTS.len() && !self.reports.is_empty() {
                true => Err(
                    "the record holds a Report with an act of the mark's sequence not played"
                        .to_owned(),
                ),
                false => Ok(()),
            };
        }
        if self.session.is_none() || self.session != open.session {
            return Err("the record names another tenure than the open record's".to_owned());
        }
        if self.reports.is_empty() {
            return Err("the record of an accepted open holds no Report".to_owned());
        }
        if !self.takeover {
            let held = self.holders.first().map(|(_, holding)| {
                let own = |host: &Registered| Some(host) == self.hosts.1.as_ref();
                (holding.iter().any(own), holding.iter().all(own))
            });
            let refused = match held {
                Some((true, true)) => None,
                Some((true, false)) => Some(
                    "the restart's first Report shows another pair holding beside the successor's",
                ),
                _ => Some("the restart's first Report shows the successor's pair holding nothing"),
            };
            if let Some(why) = refused {
                return Err(why.to_owned());
            }
            let own = (self.behind.as_ref())
                .and_then(|behind| behind.ordinal.checked_add(behind.tries)?.checked_add(1));
            if own != Some(self.ordinal) {
                return Err(
                    "the restart names no takeover that its tries alone part from its own start"
                        .to_owned(),
                );
            }
            return Ok(());
        }
        if !self.carried.is_some_and(|files| files > 0) {
            return Err(
                "the record of an accepted takeover holds no digest of the carried store"
                    .to_owned(),
            );
        }
        let outcomes = (self.acts.iter()).map(|(_, _, outcome)| outcome.as_str());
        let named = self.acts.iter().map(|(act, _, _)| act.as_str());
        let expected = ACTS.map(|act| match act {
            "enroll" => "seen",
            _ => "ok",
        });
        if !named.eq(ACTS) || !outcomes.eq(expected) {
            return Err(format!(
                "the record of an accepted takeover lacks an act of {ACTS:?}"
            ));
        }
        let marked = self.acts.last().and_then(|(_, at_us, _)| *at_us);
        let second = self.listings.get(1).copied();
        let readings = [
            Some(self.detached_us),
            self.listings.first().copied(),
            second,
        ];
        let settled = readings.windows(2).all(|pair| {
            let gap =
                (pair[0].zip(pair[1])).and_then(|(earlier, later)| later.checked_sub(earlier));
            gap.is_some_and(|gap| gap >= SETTLE_US)
        });
        if !settled {
            return Err(
                "the detach and the two listings stand nearer than the settle time".to_owned(),
            );
        }
        let behind = marked
            .zip(second)
            .and_then(|(marked, second)| marked.checked_sub(second));
        if !behind.is_some_and(|behind| behind <= FRESH_US) {
            return Err(
                "the mark stands ahead of its second listing or more than 900 s behind it"
                    .to_owned(),
            );
        }
        let one = |host: &Option<Registered>| host.clone().map(|host| vec![host]);
        if self.hosts.1.is_none() {
            return Err(
                "the record of an accepted takeover names no pair of the successor".to_owned(),
            );
        }
        let before = self.holders.first().map(|(_, holding)| holding.clone());
        let after = self.holders.get(1).filter(|(rows, _)| *rows == 1);
        let after = after.map(|(_, holding)| holding.clone());
        if self.reports.len() != REPORTS
            || before != one(&self.hosts.0)
            || after != one(&self.hosts.1)
        {
            return Err("the Reports show another holder than the former owner first and the successor alone last".to_owned());
        }
        if self.hosts.0 == self.hosts.1 {
            return Err(
                "the record names one pair as the former owner's and the successor's".to_owned(),
            );
        }
        Ok(())
    }
}

pub(crate) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::gated::commands::successor_owner";
pub(crate) const RESTART_CASE: &str =
    "storage::device::spdk::hardware_tests::gated::commands::successor_restart_owner";

pub(crate) struct Succeeding<'o> {
    pub(crate) inner: &'o dyn Owner,
    pub(crate) case: &'static str,
    pub(crate) passed: Vec<(String, String)>,
}

impl Reads for Succeeding<'_> {
    fn host(&self) -> &CellHost {
        self.inner.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        self.inner.held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        self.inner.resolved(serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.inner.located(serial)
    }
}

impl Steps for Succeeding<'_> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.inner.attached(kind)
    }

    fn state_dir(&self) -> &Path {
        self.inner.state_dir()
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        self.inner.bind(serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        self.inner.bound(state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        self.inner.release(serial, whole, left)
    }
}

impl Owner for Succeeding<'_> {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        self.inner.admitted(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        self.case
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = self.inner.passed();
        passed.extend(self.passed.iter().cloned());
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = self.inner.read_names();
        names.extend(Words::names());
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.inner.recorded_serial()
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        self.inner.release_within(lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        self.inner.waits_behind_its_bind()
    }
}

pub(crate) fn prepared_by(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &CellHost)),
    out: &mut impl std::io::Write,
    placed: Placed<'_>,
) -> i32 {
    let refused = |why: &str| usage(&format!("{why}\n{}", super::authority::inputs()));
    let (state, record) = match super::authority::stated_by(var, placed) {
        Ok(stated) => stated,
        Err(why) => return refused(&why),
    };
    let record = super::authority::record(record.binding().clone(), pair());
    let base = super::authority::based(state);
    let held = ruled(&base, owner, caller)
        .and_then(|()| super::authority::held_by(&base.state, owner, placed));
    match held {
        Ok(held) => super::authority::locked(&held, &record, out),
        Err(why) => refused(&why),
    }
}

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &CellHost::system()));
    prepared_by(var, caller, &mut Printed, &placed)
}

fn taken(var: Var<'_>, takes: bool) -> Result<Option<Words>, String> {
    match takes {
        true => Words::read(var).map(Some),
        false => Ok(None),
    }
}

/// `worded` reads the takeover's word at a command of this host, whose successor takes over for the forms that name the
/// second host's ([`Form::crosses`]), on a made mark for those that take one ([`Form::made`]). `takes` is whether the
/// command takes the volume over: a restart takes no form. The word arms a start here as it arms the former's, and the
/// rule on one form a cycle holds it to the starts that this directory records: this host's own, and in the form `joined`
/// the former's, whose records the caller laid here.
///
/// # Errors
///
/// The variable with the word, for each other pairing of the two, and [`unjoined`]'s refusal.
pub(super) fn worded(var: Var<'_>, takes: bool) -> Result<Option<Form>, String> {
    let form = match Form::read(var)? {
        None => return Ok(None),
        Some(form) if takes && form.crosses() => return unjoined(var, form).map(|()| Some(form)),
        Some(form) => form,
    };
    let rule = match takes {
        true => "the successor of this form is the former's own host",
        false => "the second host's restart takes no form of a takeover",
    };
    Err(Reader::refused(takeover::TAKEOVER, form.word(), rule))
}

/// `unjoined` refuses beside `form`, at a command of the second host, a held instant and the instant `late`. A start that
/// took a held one would hold a tenure of its own, and the record of a made mark would state a former that served up to the
/// fence. No start of a form runs under `late`, whose cycle has no takeover. The rule reads this command's own words and
/// nothing of the former's run: that the former of a made mark was armed with no instant is the caller's to check, and the
/// form `joined` reads its former's instant from the carried records ([`takeover::witnessed`]). The crash's reader takes the
/// instant's word or the point's under either arm, and the writes record's reader takes a state of the write path under
/// the event arm alone, so a word that arms no hold passes.
///
/// # Errors
///
/// The takeover's variable with the form, and the refusal of an instant's word or an arm's that does not read.
pub(super) fn unjoined(var: Var<'_>, form: Form) -> Result<(), String> {
    let crash = Given::read(&instant::crash_words(var)).map_err(|why| instant::beside(&why))?;
    let ends = |instant: Instant| instant.held() || instant == Instant::Late;
    let held = crash.instant.is_some_and(ends) || instant::named(var)?.is_some();
    let rule = "the second host's takeover stands beside no held instant and not beside late";
    match held {
        true => Err(Reader::refused(takeover::TAKEOVER, form.word(), rule)),
        false => Ok(()),
    }
}

/// `taking_of` is what the owner's command takes the volume over with, or restarts with: the takeover's five words where
/// it `takes`, and the mark that its form gives ([`worded`]).
///
/// # Errors
///
/// As [`worded`], and ahead of a start's own words; and the name of a word of the five that does not read.
pub(super) fn taking_of(var: Var<'_>, takes: bool) -> Result<Taking, String> {
    let form = worded(var, takes)?;
    Ok(Taking::new(taken(var, takes)?, Rc::new(wall_us)).armed(form))
}

fn owner_of(var: Var<'_>, takes: bool) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(takeover::TAKEOVER));
    match taking_of(var, takes) {
        Ok(taking) => commands::owner_taking(var, &commands::ebs, Some(&taking)),
        Err(why) => usage(&why),
    }
}

pub(super) fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, true)
}

pub(super) fn restart_owner_command(var: Var<'_>) -> i32 {
    owner_of(var, false)
}

/// `recorded_as` reads the record that the start behind the ordinal `before` left, beside its open record. `takes` is
/// whether that start takes the volume over, and `given` its form: the record states a made mark where that form takes
/// one, and the played mark elsewhere.
pub(super) fn recorded_as(dir: &Path, (takes, given): (bool, Option<Form>), before: u64) -> i32 {
    let checked = commands::launched_start(dir, before).and_then(|ordinal| {
        let record = Record::parse(&text_of(dir, &record_name(ordinal))?)?;
        let open = Opening::parse(&text_of(dir, &format!("cell-open.{ordinal}"))?);
        let open = open.ok_or("the open record does not parse")?;
        if record.takeover != takes {
            return Err("the record is of another start than this command's".to_owned());
        }
        if record.made != given.is_some_and(Form::made) {
            return Err("the record states another mark than the start's word gives".to_owned());
        }
        if record.ordinal != ordinal {
            return Err("the record states another start".to_owned());
        }
        record.held_to(&open)?;
        if takes || open.open == Opened::Refused {
            return Ok(());
        }
        let stands = followed(dir, (&open.run, open.cycle, ordinal))?;
        match record.behind == Some(stands) {
            true => Ok(()),
            false => Err(
                "the record states another takeover or other boots than the state directory holds"
                    .to_owned(),
            ),
        }
    });
    match checked {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("the successor's record: {why}"));
            1
        }
    }
}

fn start_of(var: Var<'_>, takes: bool) -> i32 {
    commands::hosted(var, |var, caller, launch| {
        let units = |base: &Base| Systemd::new(base.limit_s);
        start_over(var, takes, caller, units, launch)
    })
}

/// `behind` is the last start of `base`'s directory, behind which a start of the form `form` is about to be launched.
/// `session` is the word for the former's session.
///
/// # Errors
///
/// A start history that does not read, and in the form `joined` a directory that shows no hold of a former
/// ([`takeover::witnessed`]) or one of another session than the word names: the second host takes no volume over there.
pub(super) fn behind(base: &Base, form: Option<Form>, session: Option<u64>) -> Result<u64, String> {
    let before = last_start(&base.state);
    let before = before.map_err(|error| format!("the start history: {:?}", error.kind()))?;
    if form == Some(Form::Joined) {
        let held = takeover::witnessed(base, before.saturating_add(1))?;
        if session != Some(held) {
            let name = Reader::name(FORMER_SESSION);
            return Err(format!(
                "{name} names another session than the carried hold, which is of session {held}"
            ));
        }
    }
    Ok(before)
}

pub(super) fn start_over<U: Units>(
    var: Var<'_>,
    takes: bool,
    caller: (u32, (u32, &CellHost)),
    units: impl FnOnce(&Base) -> U,
    launch: commands::Launch<'_, U>,
) -> i32 {
    let var: Var<'_> = &once(var, Reader::name(takeover::TAKEOVER));
    let form = match worded(var, takes) {
        Ok(form) => form,
        Err(why) => return usage(&why),
    };
    let read = match takes {
        true => {
            let words: Var<'_> = &once_each(var, Words::names());
            Words::read(words).and_then(|read| Ok((Some(read.session), Words::passed(words)?)))
        }
        false => Ok((None, Vec::new())),
    };
    let (session, passed) = match read {
        Ok(passed) => passed,
        Err(why) => return usage(&why),
    };
    let case = match takes {
        true => OWNER_CASE,
        false => RESTART_CASE,
    };
    commands::start_under(
        var,
        caller,
        units,
        |exercise, held, manifest, units, binder, workload_sha256| {
            let binder = Succeeding {
                inner: binder,
                case,
                passed,
            };
            let before = match behind(&exercise.base, form, session) {
                Ok(before) => before,
                Err(why) => return usage(&why),
            };
            match launch(exercise, held, manifest, units, &binder, workload_sha256) {
                0 => recorded_as(&pinned(held), (takes, form), before),
                exit => exit,
            }
        },
    )
}

pub(super) fn start_command(var: Var<'_>) -> i32 {
    start_of(var, true)
}

pub(super) fn restart_command(var: Var<'_>) -> i32 {
    start_of(var, false)
}
