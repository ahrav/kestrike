//! The fleet directory file: one JSON object with the fields of `zone_loop::directory::Listing`, each host's
//! placement inline, and the report key and the planned-request key of every listed host. [`read`] rejects unknown
//! fields and checks the listing through `Directory::new`, so a returned directory holds the reconciler projection's
//! keys only (DERIVED-KEYS-ONLY) and passes ONE-IDENTITY. The file holds keys, so it must be private to the
//! process's user.
//!
//! NO-KEY-TEXT: a [`DirectoryError`] carries no text copied from the file. A parse error names its line and column
//! and, for a missing or repeated field, the field's name from this module's schema; a value error names the field,
//! the host or shard number and the form or the words the field takes; a listing refusal names its check, with the
//! host or shard number where the check has one, and the condition the check refuses ([`condition`]).

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use kestrike::failover::arbiter::Partition;
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::records::{Host, Layout, MIN_SLOTS, Reach, VolumeId};
use kestrike::failover::report::{MAX_ENTRIES, ReportKey};
use kestrike::failover::standbys::{MAX_SLOTS, Zone};
use kestrike::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryRefusal, DirectoryState, DiskEntry, HostEntry, Listing,
    MAX_HOSTS, Placement, ReconcilerProjection, ShardEntry,
};
use kestrike::net::ownership::Shard;
use kestrike_aws::sha256_hex;
use serde::Deserialize;
use serde::de::value::{Error as Unread, StrDeserializer};
use serde::de::{Deserializer, Visitor};

use crate::file::{self, Access, FileError};

/// The lowest and the highest format that [`read`] takes.
pub const READS: (u32, u32) = (2, 3);
/// The first format that admits `disks`.
const DISKS: u32 = 3;
pub const LIMIT: u64 = 4 << 20;
/// `SUCCESSION` describes which listings a loop admits after its last admission (`Directory::repeats`,
/// `Directory::succeeds`).
pub const SUCCESSION: &str = "the loop admits that listing and its report and request keys at its `version`, or a \
                              higher `version` that keeps every host it listed, with its instance and zone, and \
                              every retired host retired";

#[derive(Debug)]
pub enum DirectoryError {
    File(FileError),
    /// A JSON parse or shape error; the message names the line, the column and, for a missing or repeated field,
    /// its name, and quotes nothing from the file.
    Syntax(String),
    Format(u32),
    /// The file holds `disks` under this format, which is below [`DISKS`].
    Disks(u32),
    /// A host or shard number of zero, a malformed instance or volume ID, a host's state or a disk's reach
    /// outside its words, or a key other than 64 lowercase hexadecimal digits. The text names the entry and the
    /// rule it failed.
    Value(String),
    /// `Directory::new` refused the listing. The text is `refused: `, the refusal's `Debug` form, then
    /// [`condition`]'s words for it.
    Refused(DirectoryRefusal),
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "{error}"),
            Self::Syntax(error) => write!(f, "{error}"),
            Self::Format(format) => {
                write!(f, "format {format}, expected {} or {}", READS.0, READS.1)
            }
            Self::Disks(format) => write!(
                f,
                "`disks` in a file of format {format}: raise `format` to {DISKS} once every loop of the zone runs a \
                 build that reads format {DISKS}"
            ),
            Self::Value(value) => f.write_str(value),
            Self::Refused(refusal) => write!(f, "refused: {refusal:?}: {}", condition(refusal)),
        }
    }
}

/// The condition `Directory::new` refuses under `refusal`, in this module's words and in numbers: a host or shard
/// number, and the bounds the check holds a listing to. The reconciler projection holds two kinds of key, so its
/// key lists together hold at most twice [`MAX_HOSTS`] entries.
fn condition(refusal: &DirectoryRefusal) -> String {
    use DirectoryRefusal as Refusal;
    match *refusal {
        Refusal::TooMany => format!(
            "the file lists more than {MAX_HOSTS} hosts, more than {} keys in `report_keys` and `request_keys` \
             together, or more than {MAX_SLOTS} shards",
            2 * MAX_HOSTS
        ),
        Refusal::RolesMax => format!("`host_roles_max` is 0 or above {MAX_ENTRIES}"),
        Refusal::DuplicateHost(host) => format!("host {} is listed more than once", host.get()),
        Refusal::DuplicateInstance(host) => format!(
            "host {} names the instance of a lower-numbered host",
            host.get()
        ),
        Refusal::DuplicateShard(shard) => {
            format!("shard {} is listed more than once", shard.get())
        }
        Refusal::ForeignShard(shard) => format!(
            "shard {} belongs to another zone than the directory's",
            shard.get()
        ),
        Refusal::Layout(shard, _) => format!(
            "the layout of shard {} has fewer than {MIN_SLOTS} slots, a `slot_units` other than its `entries` \
             require, or `units` below the floor of its slots",
            shard.get()
        ),
        Refusal::TooManyDisks => format!("the file lists more than {MAX_SLOTS} disks"),
        Refusal::UnlistedDisk(host) => format!(
            "a disk names host {}, which `hosts` does not list",
            host.get()
        ),
        Refusal::ForeignDisk(host) => format!(
            "a disk names host {}, which `hosts` lists in another zone than the directory's",
            host.get()
        ),
        Refusal::SharedDisk(host) => format!(
            "a disk of host {} has the reach `shared`, and `disks` takes `instance` or `attached`",
            host.get()
        ),
        Refusal::EmptyDisk(host) => format!("a disk of host {} has 0 `units`", host.get()),
        Refusal::DuplicateDisk(host) => format!(
            "a disk of host {} names the volume of an earlier entry of `disks`",
            host.get()
        ),
        Refusal::MissingKey(host) => {
            format!("host {} lacks a report key or a request key", host.get())
        }
        Refusal::ForeignKey(host) => format!(
            "a key of host {} is of a kind the reconciler's key lists do not hold",
            host.get()
        ),
        Refusal::DuplicateKey(host) => format!(
            "host {} has two report keys or two request keys",
            host.get()
        ),
        Refusal::SharedKey(host) => format!(
            "a key of host {} holds the value of an earlier entry of `report_keys` or `request_keys`",
            host.get()
        ),
        Refusal::UnlistedKey(host) => format!(
            "a key names host {}, which `hosts` does not list",
            host.get()
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectoryFile {
    #[serde(rename = "format")]
    _format: u32,
    version: u64,
    zone: u16,
    zone_hold: bool,
    host_roles_max: u32,
    hosts: Vec<Object<HostFile>>,
    shards: Vec<Object<ShardFile>>,
    report_keys: Vec<Object<KeyFile>>,
    request_keys: Vec<Object<KeyFile>>,
    #[serde(default, deserialize_with = "crate::config::present")]
    disks: Option<Vec<Object<DiskFile>>>,
}

/// A record that decodes only from a JSON object, so each value binds to its field by name.
pub(crate) struct Object<T>(pub(crate) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Fields<T> {
            type Value = T;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
            }
        }
        let fields = Fields(std::marker::PhantomData);
        deserializer.deserialize_map(fields).map(Self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HostFile {
    host: u64,
    instance: String,
    zone: u16,
    partition: u32,
    color: u16,
    #[serde(deserialize_with = "state")]
    state: Option<DirectoryState>,
}

/// The value that `of` gives for the string at `deserializer`, or `None` for a string it gives no value for.
/// The visitor matches the word where the parse holds it, so a tick that parses the file decodes each known
/// word with no copy of its text, and the text of any other word is not kept.
fn spelled<'de, D: Deserializer<'de>, T>(
    deserializer: D,
    of: fn(&str) -> Option<T>,
) -> Result<Option<T>, D::Error> {
    struct Word<T>(fn(&str) -> Option<T>);
    impl<T> Visitor<'_> for Word<T> {
        type Value = Option<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a string")
        }

        fn visit_str<E: serde::de::Error>(self, word: &str) -> Result<Option<T>, E> {
            Ok((self.0)(word))
        }
    }
    deserializer.deserialize_str(Word(of))
}

/// A host's `state`, or `None` for a string outside its three words.
fn state<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<DirectoryState>, D::Error> {
    spelled(deserializer, |word| match word {
        "active" => Some(DirectoryState::Active),
        "draining" => Some(DirectoryState::Draining),
        "retired" => Some(DirectoryState::Retired),
        _ => None,
    })
}

/// A disk's `reach`, or `None` for a string outside the words of [`ReachName`].
fn reach<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Reach>, D::Error> {
    spelled(deserializer, |word| {
        ReachName::deserialize(StrDeserializer::<Unread>::new(word)).ok()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShardFile {
    shard: u32,
    layout: Object<LayoutFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayoutFile {
    units: u64,
    slots: u32,
    slot_units: u32,
    entries: u32,
}

impl LayoutFile {
    pub(crate) fn layout(&self) -> Layout {
        Layout {
            units: self.units,
            slots: self.slots,
            slot_units: self.slot_units,
            entries: self.entries,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskFile {
    host: u64,
    volume: String,
    #[serde(deserialize_with = "reach")]
    reach: Option<Reach>,
    units: u64,
}

/// The three words of a reach as the file spells them. The loader reads the word through this copy, so this
/// crate's sources name no reach of the cache crate apart.
#[derive(Deserialize)]
#[serde(remote = "Reach", rename_all = "lowercase")]
enum ReachName {
    Shared,
    Instance,
    Attached,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    host: u64,
    key: String,
}

/// The [`DirectoryError::Syntax`] of `error`: `file::shape`'s text, which quotes nothing of the file, an unknown
/// field's name included.
fn syntax(error: &serde_json::Error) -> DirectoryError {
    DirectoryError::Syntax(file::shape(error, false))
}

fn host(value: u64) -> Result<Host, DirectoryError> {
    let zero = || DirectoryError::Value("host 0: expected a host number above 0".to_owned());
    Host::new(value).ok_or_else(zero)
}

/// The key `text` spells for `host`'s entry of the `kind` key list (`report` or `request`), or the
/// [`DirectoryError::Value`] that names the entry and the digits a key holds.
fn key(text: &str, kind: &str, host: u64) -> Result<[u8; 32], DirectoryError> {
    file::key(text).ok_or_else(|| {
        DirectoryError::Value(format!(
            "the {kind} key of host {host}: expected 64 lowercase hexadecimal digits"
        ))
    })
}

/// `Keys` retains the checked directory file's report and planned-request keys for comparison across listings.
/// [`Keys::replaced`] identifies key changes by host number.
pub struct Keys {
    reports: BTreeMap<Host, [u8; 32]>,
    requests: BTreeMap<Host, [u8; 32]>,
}

/// The comparison processes all 32 byte pairs regardless of where the keys differ.
fn same(left: &[u8; 32], right: &[u8; 32]) -> bool {
    left.iter()
        .zip(right)
        .fold(0, |diff, (a, b)| diff | (a ^ b))
        == 0
}

fn differing(next: &BTreeMap<Host, [u8; 32]>, prior: &BTreeMap<Host, [u8; 32]>) -> Vec<Host> {
    let differs = |(host, key): (&Host, &[u8; 32])| {
        let other = prior.get(host)?;
        (!same(key, other)).then_some(*host)
    };
    next.iter().filter_map(differs).collect()
}

impl Keys {
    /// The hosts that this file and `prior` both list whose report key differs, then those whose planned-request
    /// key differs, each ascending.
    pub fn replaced(&self, prior: &Self) -> (Vec<Host>, Vec<Host>) {
        (
            differing(&self.reports, &prior.reports),
            differing(&self.requests, &prior.requests),
        )
    }

    pub fn report_digest(&self, host: Host) -> Option<String> {
        self.reports.get(&host).map(|key| sha256_hex(key))
    }

    pub fn request_digest(&self, host: Host) -> Option<String> {
        self.requests.get(&host).map(|key| sha256_hex(key))
    }
}

/// The checked directory in the file at `path`.
///
/// # Errors
///
/// The first failed check, in order: the file read ([`DirectoryError::File`]), the `format` field, read alone
/// ([`DirectoryError::Format`], or [`DirectoryError::Syntax`] without one), the JSON shape
/// ([`DirectoryError::Syntax`]), then each disk's reach, then `disks` in a file of a format below [`DISKS`]
/// ([`DirectoryError::Disks`]), then in file order each host's number, instance and state,
/// each shard's number, each key's digits and host and each disk's host and volume
/// ([`DirectoryError::Value`]), then `Directory::new`
/// ([`DirectoryError::Refused`]).
pub fn read(path: &Path) -> Result<Directory<ReconcilerProjection>, DirectoryError> {
    read_keyed(path).map(|(directory, _)| directory)
}

/// [`read`] with the file's [`Keys`].
///
/// # Errors
///
/// As [`read`].
pub fn read_keyed(path: &Path) -> Result<(Directory<ReconcilerProjection>, Keys), DirectoryError> {
    let bytes = file::read(path, LIMIT, Access::Private).map_err(DirectoryError::File)?;
    checked(&bytes)
}

pub(crate) fn checked(
    bytes: &[u8],
) -> Result<(Directory<ReconcilerProjection>, Keys), DirectoryError> {
    let Values {
        listing,
        keys,
        held,
    } = values(bytes, true)?;
    let directory = Directory::new(listing, keys).map_err(DirectoryError::Refused)?;
    Ok((directory, held))
}

/// `Values` holds parsed directory data before `Directory::new` checks the listing and keys.
struct Values {
    listing: Listing,
    keys: Vec<(Host, DerivedKey)>,
    held: Keys,
}

/// `hosts` preserves duplicate host entries from the file.
pub(crate) struct Rows {
    pub(crate) version: u64,
    pub(crate) zone_hold: bool,
    pub(crate) host_roles_max: u32,
    pub(crate) hosts: Vec<HostEntry>,
    pub(crate) shards: Vec<ShardEntry>,
    keys: Vec<(Host, DerivedKey)>,
}

impl Rows {
    /// `key_digests` returns the SHA-256 of each report key and of each request key that the file gives `host`.
    pub(crate) fn key_digests(&self, host: Host) -> (Vec<String>, Vec<String>) {
        let (mut reports, mut requests) = (Vec::new(), Vec::new());
        for (_, key) in self.keys.iter().filter(|(named, _)| *named == host) {
            match key {
                DerivedKey::Report(ReportKey(key)) => reports.push(sha256_hex(key)),
                DerivedKey::Request(key) => requests.push(sha256_hex(key)),
                DerivedKey::Heartbeat(_) | DerivedKey::Probe(_) => {}
            }
        }
        (reports, requests)
    }
}

/// `rows` accepts otherwise valid files containing `disks` in readable formats below [`DISKS`]; [`checked`]
/// rejects them.
pub(crate) fn rows(bytes: &[u8]) -> Option<Rows> {
    let Values { listing, keys, .. } = values(bytes, false).ok()?;
    Some(Rows {
        version: listing.version,
        zone_hold: listing.zone_hold,
        host_roles_max: listing.host_roles_max,
        hosts: listing.hosts,
        shards: listing.shards,
        keys,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    Host(Host),
    Shard(Shard),
    RolesMax,
}

pub(crate) fn named(refusal: &DirectoryRefusal) -> Option<Named> {
    use DirectoryRefusal as Refusal;
    match *refusal {
        Refusal::DuplicateHost(host)
        | Refusal::DuplicateInstance(host)
        | Refusal::UnlistedDisk(host)
        | Refusal::ForeignDisk(host)
        | Refusal::SharedDisk(host)
        | Refusal::EmptyDisk(host)
        | Refusal::DuplicateDisk(host)
        | Refusal::MissingKey(host)
        | Refusal::ForeignKey(host)
        | Refusal::DuplicateKey(host)
        | Refusal::SharedKey(host)
        | Refusal::UnlistedKey(host) => Some(Named::Host(host)),
        Refusal::DuplicateShard(shard)
        | Refusal::ForeignShard(shard)
        | Refusal::Layout(shard, _) => Some(Named::Shard(shard)),
        Refusal::RolesMax => Some(Named::RolesMax),
        Refusal::TooMany | Refusal::TooManyDisks => None,
    }
}

/// With `disks_by_format` set, `values` returns [`DirectoryError::Disks`] for `disks` below format [`DISKS`].
fn values(bytes: &[u8], disks_by_format: bool) -> Result<Values, DirectoryError> {
    let format = file::format(bytes).map_err(|error| syntax(&error))?;
    if format < READS.0 || READS.1 < format {
        return Err(DirectoryError::Format(format));
    }
    let parsed: DirectoryFile = serde_json::from_slice(bytes).map_err(|error| syntax(&error))?;
    // A reach outside its words is refused ahead of every other check behind the parse, where the parse itself
    // once refused it: no other fault of the file then names a line under which a reader lists `disks` with
    // the refused word in it. `shared` is a reach the listing's own check refuses, by the disk's host
    // (`SharedDisk`).
    let worded = |host: u64| {
        DirectoryError::Value(format!(
            "the reach of a disk of host {host}: expected `instance` or `attached`"
        ))
    };
    let unworded = (parsed.disks.iter().flatten()).find(|Object(entry)| entry.reach.is_none());
    if let Some(Object(entry)) = unworded {
        return Err(worded(entry.host));
    }
    if disks_by_format && parsed.disks.is_some() && format < DISKS {
        return Err(DirectoryError::Disks(format));
    }
    let zone = Zone(parsed.zone);
    let mut hosts = Vec::with_capacity(parsed.hosts.len());
    for Object(entry) in parsed.hosts {
        let host = host(entry.host)?;
        let instance = InstanceId::new(&entry.instance).ok_or_else(|| {
            DirectoryError::Value(format!(
                "the instance of host {}: expected `i-` and 8 or 17 lowercase hexadecimal digits",
                entry.host
            ))
        })?;
        let state = entry.state.ok_or_else(|| {
            DirectoryError::Value(format!(
                "the state of host {}: expected `active`, `draining` or `retired`",
                entry.host
            ))
        })?;
        hosts.push(HostEntry {
            host,
            instance,
            placement: Placement {
                zone: Zone(entry.zone),
                partition: Partition(entry.partition),
                color: Color(entry.color),
            },
            state,
        });
    }
    let mut shards = Vec::with_capacity(parsed.shards.len());
    for Object(entry) in parsed.shards {
        let zero = || DirectoryError::Value("shard 0: expected a shard number above 0".to_owned());
        let shard = Shard::new(entry.shard).ok_or_else(zero)?;
        shards.push(ShardEntry {
            shard,
            zone,
            layout: entry.layout.0.layout(),
        });
    }
    let mut keys = Vec::with_capacity(parsed.report_keys.len() + parsed.request_keys.len());
    let (mut reports, mut requests) = (BTreeMap::new(), BTreeMap::new());
    for Object(entry) in parsed.report_keys {
        let key = key(&entry.key, "report", entry.host)?;
        let host = host(entry.host)?;
        reports.insert(host, key);
        keys.push((host, DerivedKey::Report(ReportKey(key))));
    }
    for Object(entry) in parsed.request_keys {
        let key = key(&entry.key, "request", entry.host)?;
        let host = host(entry.host)?;
        requests.insert(host, key);
        keys.push((host, DerivedKey::Request(key)));
    }
    let mut disks = Vec::new();
    for Object(entry) in parsed.disks.unwrap_or_default() {
        let reach = entry.reach.ok_or_else(|| worded(entry.host))?;
        let host = host(entry.host)?;
        let volume = VolumeId::new(&entry.volume).ok_or_else(|| {
            DirectoryError::Value(format!(
                "the volume of a disk of host {}: expected `vol-` and 1 to 17 lowercase hexadecimal digits",
                entry.host
            ))
        })?;
        disks.push(DiskEntry {
            host,
            volume,
            reach,
            units: entry.units,
        });
    }
    let listing = Listing {
        version: parsed.version,
        zone,
        zone_hold: parsed.zone_hold,
        host_roles_max: parsed.host_roles_max,
        hosts,
        shards,
        disks,
    };
    let held = Keys { reports, requests };
    Ok(Values {
        listing,
        keys,
        held,
    })
}

#[cfg(test)]
#[path = "directory_tests.rs"]
mod tests;
