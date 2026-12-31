//! The members of a boundary record whose former was excluded by the device's preempt alone: a second host preempted its
//! registration while it stayed attached and served.
//!
//! Such a cycle has no detach and no listing of the provider, so the record states neither. Its order comes from the
//! length of the former's ledger: each row inside `pending` was acknowledged ahead of the line on which the second
//! host's start waited, and each row behind it counts as one behind the boundary. The record states what the former's
//! host knows. The preempt itself stands in the successor's fence record, on the other host.

use std::io::BufRead;
use std::path::Path;

use serde_json::{Map, Value};
use sha2::Digest;

use super::super::inputs::Launch;
use super::super::ledger::MAX_LEDGER;
use super::super::tools::hex;
use super::super::units::digest_formed;
use super::{WITHDRAWN, refused, regular};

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
/// number and by the digest of its start record, `launch` is the identifier of its launch, `None` where its open record
/// states none, and `stream` is the digest of the start's pending record as `mark` read
/// it: two streams of one start can share their ledger's reading. `pending` is the ledger as the former's stream of writes
/// stated it, and
/// `ledger` as `probe` closed it, `None` until then. `listened` is whether an owner listened at the former's socket behind
/// `mark`'s wait for its end. `beside` is no member of the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preempt {
    pub(crate) form: String,
    pub(crate) ordinal: u64,
    pub(crate) started: String,
    pub(crate) launch: Option<String>,
    pub(crate) stream: String,
    pub(crate) pending: Reading,
    pub(crate) listened: bool,
    pub(crate) ledger: Option<Reading>,
    pub(crate) beside: Beside,
}

/// What [`read`](super::read) finds in the open record that the caller carried with this one: the ordinal, the session
/// and the launch. The rules judge the former by that session. A boundary that names another start than the former's records is a
/// finding of the check that knows the preempt, and exit 2 here would hide it. `read` is false where the record did not
/// read again: such a one names no start, and so no other one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Beside {
    pub(crate) read: bool,
    pub(crate) ordinal: Option<u64>,
    pub(crate) session: Option<u64>,
    pub(crate) launch: Option<String>,
}

impl Beside {
    /// `of` reads the peer's open record at `open`.
    pub(super) fn of(open: &Path) -> Self {
        let text = super::text_at(open);
        let opened = text.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let number = |member: &str| opened.as_ref()?.get(member)?.as_u64();
        let launch = || opened.as_ref()?.get("launch")?.as_str();
        Self {
            read: opened.is_some(),
            ordinal: number("ordinal"),
            session: number("session"),
            launch: launch().map(str::to_owned),
        }
    }

    /// `another` is whether the open record reads and names another start than `ordinal` under `session`, or another launch
    /// than `launch` where the boundary states one. Two launches can draw one ordinal and one session.
    #[cfg(test)]
    pub(crate) fn another(&self, ordinal: u64, session: u64, launch: Option<&str>) -> bool {
        let same = (self.ordinal, self.session) == (Some(ordinal), Some(session));
        self.read && !(same && launch.is_none_or(|own| self.launch.as_deref() == Some(own)))
    }
}

/// `mixed` names a member or a limit in `object` that the form of its `excluded_by` does not hold and the other takeover
/// form does.
pub(super) fn mixed(object: &Map<String, Value>) -> Option<String> {
    let by = object.get("excluded_by").and_then(Value::as_str);
    let (members, limits): (&[&str], &[&str]) = match by? {
        EXCLUDED_BY => (&LISTED, &[PLAYED]),
        "listing" => (&["pending", "form"], &LIMITS[5..]),
        _ => return None,
    };
    let stated = object.get("limits").and_then(Value::as_array);
    let limited = |word: &&&str| stated.is_some_and(|all| all.iter().any(|one| one == **word));
    let member = members.iter().find(|name| object.contains_key(**name));
    let found = member.or_else(|| limits.iter().find(limited))?;
    let by = by?;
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
    let mut digest = |member: &str| {
        let digest = former.remove(member)?.as_str()?.to_owned();
        digest_formed(&digest).then_some(digest)
    };
    let (started, stream) = digest("started").zip(digest("stream")).ok_or_else(of)?;
    let ordinal = ordinal.ok_or_else(of)?;
    let launch = match former.remove("launch") {
        None => None,
        Some(launch) => {
            let launch = launch.as_str().filter(|id| Launch::formed(id));
            Some(launch.ok_or_else(of)?.to_owned())
        }
    };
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
        started,
        launch,
        stream,
        pending: reading(object.get("pending").unwrap_or(&Value::Null), "pending")?,
        listened: listened.ok_or_else(|| refused("listened"))?,
        ledger,
        beside: Beside::default(),
    };
    Ok((Value::Object(former), preempt))
}

/// The kinds of a controller event as the owner's end record words them. This tree's enumeration has each; a line of `cell/`
/// names none of its members, since the measuring program builds this directory over an older one.
const EVENTS: [&str; 4] = ["Reset", "Abort", "QueueDelete", "DeviceRequest"];

/// `deposed` is whether `cause`, the member of an end record, is one that the loss of its registration gives the owner of
/// `session`, alone or with the kind of the controller event that the driver held at its stop behind it. A cause with a
/// requested stop is none.
///
/// The first is the request to retire the volume with that owner's own tenure in it, behind a Report that showed a holder
/// which its own records do not name: `withdrawn` of `host/serve.rs` gives it. The former of a pair is the host 1 of the
/// cell's records. The second is [`WITHDRAWN`], where a command of the cache met the device's refusal ahead of such a
/// Report. It counts only beside a write of the former's stream that was refused too, which the check that knows the
/// preempt asks for.
///
/// Limit: neither cause shows a preempt by itself. The owner gives the first for each request to retire its volume, a
/// recorded modification of the volume among them, and the second for a store client that withdrew as well.
pub(crate) fn deposed(cause: &str, session: u64) -> bool {
    let (generation, attempts) = (session >> 32, (session & u64::from(u32::MAX)) / 2);
    let own = format!(
        "Exit::Retire(Target {{ generation: ShardGeneration({generation}), owner: Host(1), attempts: {attempts} }})"
    );
    let behind = (cause.strip_prefix(&own)).or_else(|| cause.strip_prefix(WITHDRAWN));
    let kind = |word: &str| (word.strip_prefix(": ")).is_some_and(|kind| EVENTS.contains(&kind));
    behind.is_some_and(|word| word.is_empty() || kind(word))
}

/// `opened` reads the ledger at `path` once. It gives the count of the whole rows behind the header inside the first bytes
/// that `reading` states, and the length and the SHA-256 of the whole file. The count is `None` where no row ends at that
/// length and where those bytes have another digest. Both digests are of the file's own bytes: a row in another spelling
/// parses alike and is none of the reading's.
///
/// # Errors
///
/// As [`regular`], the failure of a read, and a file that grows past a ledger's size.
pub(crate) fn opened(
    path: &Path,
    (bytes, sha256): &Reading,
) -> std::io::Result<(Option<u64>, Reading)> {
    let mut file = std::io::BufReader::new(regular(path)?.0);
    let (mut inside, mut whole) = (sha2::Sha256::new(), sha2::Sha256::new());
    let (mut read, mut feeds, mut ended) = (0_u64, 0_u64, false);
    loop {
        let block = match file.fill_buf() {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            block => block?,
        };
        if block.is_empty() {
            break;
        }
        let left = usize::try_from(bytes.saturating_sub(read)).unwrap_or(usize::MAX);
        let head = &block[..left.min(block.len())];
        inside.update(head);
        whole.update(block);
        feeds += head.iter().filter(|byte| **byte == b'\n').count() as u64;
        ended = head.last().map_or(ended, |last| *last == b'\n');
        let taken = block.len();
        file.consume(taken);
        read += taken as u64;
        if read > MAX_LEDGER {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
    }
    let same = ended && read >= *bytes && hex(&inside.finalize()) == *sha256;
    let rows = feeds.checked_sub(1).filter(|_| same);
    Ok((rows, (read, hex(&whole.finalize()))))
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
        if let Some(launch) = &self.launch {
            record["former"]["launch"] = launch.as_str().into();
        }
        record["former"]["stream"] = self.stream.as_str().into();
        record["pending"] = reading(&self.pending);
        record["listened"] = self.listened.into();
        record["ledger"] = self.ledger.as_ref().map(reading).into();
        record["excluded_by"] = EXCLUDED_BY.into();
        record["store"] = "carried".into();
        record["limits"] = serde_json::json!(LIMITS);
    }
}
