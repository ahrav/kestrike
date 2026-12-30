//! The members of a boundary record whose former was excluded by the device's preempt alone: a second host preempted its
//! registration while it stayed attached and served.
//!
//! Such a cycle has no detach and no listing of the provider, so the record states neither. Its order comes from the
//! length of the former's ledger: each row inside `pending` was acknowledged ahead of the line on which the second
//! host's start waited, and each row behind it counts as one behind the boundary. The record states what the former's
//! host knows. The preempt itself stands in the successor's fence record, on the other host.

use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::Digest;

use super::super::exercise::record_name;
use super::super::tools::hex;
use super::super::units::digest_formed;
use super::{DEPOSED, WITHDRAWN, refused};
use crate::storage::{ControllerEvent, DeviceStatus};

pub(crate) const EXCLUDED_BY: &str = "preempt";
/// `mark-made`: the exercise made the mark that the takeover started from. `no-detach`: the former stayed attached.
/// `no-common-clock`: no instant of one host is compared with one of the other. The first five read as in the record of
/// a listing.
pub(crate) const LIMITS: [&str; 8] = [
    "store-carried",
    "one-store-writer",
    "no-invalidation-asked",
    "no-write-ruled-out",
    "ended-former-unasked",
    "mark-made",
    "no-detach",
    "no-common-clock",
];
pub(super) const MEMBERS: usize = 16;
/// The two words of `form`, as the takeover's record of a start states them.
const FORMS: [&str; 2] = ["foreign", "refused"];
/// The members that the record of a listing holds and this one does not.
const LISTED: [&str; 4] = ["asked", "detached", "at", "marked"];
const PLAYED: &str = "zone-loop-played";

/// The bytes and the SHA-256 of one reading of a ledger.
pub(crate) type Reading = (u64, String);

/// `form` is the word of the takeover that the former's start was given. `ordinal` and `started` name that start, by its
/// number and by the digest of its start record. `pending` is the ledger as the former's stream of writes stated it, and
/// `ledger` as `probe` closed it, `None` until then. `listened` is whether an owner listened at the former's socket behind
/// `mark`'s wait for its end. `beside` is no member of the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preempt {
    pub(crate) form: String,
    pub(crate) ordinal: u64,
    pub(crate) started: String,
    pub(crate) pending: Reading,
    pub(crate) listened: bool,
    pub(crate) ledger: Option<Reading>,
    pub(crate) beside: Beside,
}

/// What [`read`](super::read) finds in the former's records that the caller carried with this one: the ordinal and the
/// session that its open record states, and whether its pending record holds a write that ended with a status that deposes
/// the owner. That last one is `None` where no pending record of the boundary's own cycle states its stream's end beside
/// the open record. The rules judge the former by that session. A boundary that names another start than these two records
/// is a finding of the check that knows the preempt, and exit 2 here would hide it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Beside {
    pub(crate) ordinal: Option<u64>,
    pub(crate) session: Option<u64>,
    refused: Option<bool>,
}

impl Beside {
    /// `of` reads what stands beside the peer's open record at `open`, for a boundary of the cycle `cycle` of `run`.
    pub(super) fn of(open: &Path, (run, cycle): (&str, u64)) -> Self {
        let value = |path: &Path| serde_json::from_str::<Value>(&super::text_at(path)?).ok();
        let opened = value(open);
        let number = |member: &str| opened.as_ref()?.get(member)?.as_u64();
        let mut beside = Self {
            ordinal: number("ordinal"),
            session: number("session"),
            refused: None,
        };
        let stream = beside.stream(open).and_then(|path| value(&path));
        let own = |stream: &&Value| stream["run"] == run && stream["cycle"] == cycle;
        let stream = stream.as_ref().filter(own);
        let terminals = stream.and_then(|stream| stream["ended"]["terminals"].as_array());
        let deposes = |terminal: &Value| {
            let raw = terminal["status"]["nvme"].as_u64();
            let raw = raw.and_then(|raw| u16::try_from(raw).ok());
            raw.is_some_and(|raw| DeviceStatus::Nvme(raw).deposes())
        };
        beside.refused = terminals.map(|all| all.iter().any(deposes));
        beside
    }

    /// `stream` is the path of the former's pending record: it stands beside the open record at `open`, under the name that
    /// it has on the former's host.
    pub(crate) fn stream(&self, open: &Path) -> Option<PathBuf> {
        Some(open.with_file_name(record_name("pending", self.ordinal?)))
    }
}

/// `mixed` names a member or a limit in `object` that the form of its `excluded_by` does not hold and the other takeover
/// form does.
pub(super) fn mixed(object: &Map<String, Value>) -> Option<String> {
    let by = object.get("excluded_by").and_then(Value::as_str);
    let (members, limits): (&[&str], &[&str]) = match by {
        Some(EXCLUDED_BY) => (&LISTED, &[PLAYED]),
        _ => (&["pending", "form"], &LIMITS[5..]),
    };
    let stated = object.get("limits").and_then(Value::as_array);
    let limited = |word: &&&str| stated.is_some_and(|all| all.iter().any(|one| one == **word));
    let member = members.iter().find(|name| object.contains_key(**name));
    let found = member.or_else(|| limits.iter().find(limited))?;
    let by = by.unwrap_or("no form");
    Some(refused(&format!(
        "{found}: a record that is excluded_by {by} does not hold it"
    )))
}

fn reading(value: &Value, what: &str) -> Result<Reading, String> {
    let object = value.as_object().filter(|reading| reading.len() == 2);
    let bytes = object.and_then(|reading| reading.get("bytes")?.as_u64());
    let digest = object.and_then(|reading| reading.get("sha256")?.as_str());
    let digest = digest.filter(|digest| digest_formed(digest));
    let read = bytes
        .zip(digest)
        .map(|(bytes, digest)| (bytes, digest.to_owned()));
    read.ok_or_else(|| refused(what))
}

/// `parsed` reads the form's own members, and the former's cell and session as the member that the landed forms hold.
pub(super) fn parsed(object: &Map<String, Value>) -> Result<(Value, Preempt), String> {
    let of = || refused("former");
    let former = object.get("former").and_then(Value::as_object);
    let mut former = former.cloned().ok_or_else(of)?;
    let ordinal = former.remove("ordinal").and_then(|at| at.as_u64());
    let started = former.remove("started");
    let started = started.as_ref().and_then(Value::as_str);
    let started = started.filter(|started| digest_formed(started));
    let (ordinal, started) = ordinal.zip(started).ok_or_else(of)?;
    let form = object.get("form").and_then(Value::as_str);
    let form = form.filter(|form| FORMS.contains(form));
    let listened = object.get("listened").and_then(Value::as_bool);
    let ledger = match object.get("ledger") {
        Some(Value::Null) => None,
        Some(closed) => Some(reading(closed, "ledger")?),
        None => return Err(refused("ledger")),
    };
    let preempt = Preempt {
        form: form.ok_or_else(|| refused("form"))?.to_owned(),
        ordinal,
        started: started.to_owned(),
        pending: reading(object.get("pending").unwrap_or(&Value::Null), "pending")?,
        listened: listened.ok_or_else(|| refused("listened"))?,
        ledger,
        beside: Beside::default(),
    };
    Ok((Value::Object(former), preempt))
}

/// The former of a pair is the first host in the cell's records.
const FIRST_HOST: &str = "1";

/// `deposed` is whether `cause`, the member of an end record, is one that the loss of its registration gives the owner of
/// `session`, alone or with the kind of the controller event that the driver held at its stop behind it. A cause with a
/// requested stop is none. A Report that showed another holder gives [`DEPOSED`] with that owner's own tenure in it. A
/// command of the cache that the device refused ahead of such a Report gives [`WITHDRAWN`], which counts only beside a
/// write of the former's stream that was refused too. Where no record of that stream's end was carried, [`WITHDRAWN`] is
/// undecided and is no finding: the check that knows the preempt gives no result without that record.
///
/// Limit: neither cause shows a preempt by itself. The owner gives the first for each request to retire its volume, a
/// recorded modification of the volume among them, and the second for a store client that withdrew as well.
pub(super) fn deposed(cause: &str, session: u64, beside: &Beside) -> bool {
    let events = [
        ControllerEvent::Reset,
        ControllerEvent::Abort,
        ControllerEvent::QueueDelete,
        ControllerEvent::DeviceRequest,
    ];
    let (generation, attempts) = (session >> 32, (session & u64::from(u32::MAX)) / 2);
    let own = (DEPOSED.replace("{g}", &generation.to_string()))
        .replace("{h}", FIRST_HOST)
        .replace("{a}", &attempts.to_string());
    let refused = beside.refused.unwrap_or(true).then_some(WITHDRAWN);
    let behind = (cause.strip_prefix(&own)).or_else(|| cause.strip_prefix(refused?));
    behind.is_some_and(|word| {
        word.is_empty() || events.iter().any(|event| word == format!(": {event:?}"))
    })
}

/// `rows_of` counts the rows behind the header in the first bytes of the ledger at `path`, which `opening` states. It is
/// `None` where the file is shorter, where those bytes have another digest, and where they end inside a row.
///
/// # Errors
///
/// The failure of the open or of a read, and an entry that is no regular file.
pub(crate) fn rows_of(path: &Path, opening: &Reading) -> std::io::Result<Option<u64>> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let (bytes, sha256) = opening;
    let mut file = file.take(*bytes);
    let (mut digest, mut block) = (sha2::Sha256::new(), vec![0; 1 << 16]);
    let (mut read, mut ends, mut last) = (0, 0_u64, 0);
    loop {
        let taken = match file.read(&mut block) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            taken => &block[..taken?],
        };
        let Some(end) = taken.last() else { break };
        (last, read) = (*end, read + taken.len() as u64);
        ends += taken.iter().filter(|byte| **byte == b'\n').count() as u64;
        digest.update(taken);
    }
    let whole = read == *bytes && last == b'\n' && hex(&digest.finalize()) == *sha256;
    Ok(ends.checked_sub(1).filter(|_| whole))
}

#[cfg(test)]
impl Preempt {
    /// `stated` puts the form's members into `record`, whose `former` stands.
    pub(super) fn stated(&self, record: &mut Value) {
        let reading =
            |(bytes, sha256): &Reading| serde_json::json!({"bytes": bytes, "sha256": sha256});
        record["form"] = self.form.as_str().into();
        record["former"]["ordinal"] = self.ordinal.into();
        record["former"]["started"] = self.started.as_str().into();
        record["pending"] = reading(&self.pending);
        record["listened"] = self.listened.into();
        record["ledger"] = self.ledger.as_ref().map(reading).into();
        record["excluded_by"] = EXCLUDED_BY.into();
        record["store"] = "carried".into();
        record["limits"] = serde_json::json!(LIMITS);
    }
}
