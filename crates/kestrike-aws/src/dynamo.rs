//! `Table` is the store exchange over one DynamoDB table, the production
//! `Exchange` under `Dynamo`. Each `get` and each `write` sends at most one
//! item request and, behind its success, at most one description of the
//! table (ONE-TABLE), both under that call's single deadline.
//!
//! - An item holds `pk` (S, the record key `dynamo::text` builds), `ver`
//!   (N, the record version), `val` (B, the record's encoded bytes) and
//!   `wid` (B, the 16-byte write ID of the request that stored the item).
//! - A stored item decodes when each of its four attributes carries one
//!   type tag of the type above, `pk` is the requested key, `ver` is a
//!   positive canonical decimal, `val` decodes to at most `ITEM_LIMIT`
//!   bytes and `wid` decodes to 16 bytes.
//! - An HTTP 200 success requires a single JSON object. A `__type` member
//!   or another action's result member invalidates the response. For
//!   `GetItem`, an empty object signals a miss; otherwise, `Item` must
//!   contain a stored item for the requested key. A `write` sends
//!   `ReturnValues = ALL_OLD`: `Attributes` must contain a stored item for
//!   the requested key, and the committed version is that item's `ver + 1`;
//!   an empty object commits at version 1. Each write of a `write_all` call
//!   sends `ReturnConsumedCapacity = TOTAL`: the object's one member must be
//!   `ConsumedCapacity` with the table's name at `TableName`, and the
//!   committed version is the `ver` the request stores. An HTTP 4xx
//!   whose whole body parses as JSON with a `__type` of at most `CODE_MAX`
//!   visible ASCII characters is `Fault::Error` with that code. A call that
//!   `Client::send` ended at `Stage::Credentials` or `Stage::Connect`, before
//!   its first request-byte write, is `Fault::Unsent`. Every other reply, a
//!   coded 5xx included, and a call fault at `Stage::Exchange` are
//!   `Fault::Transport`, so a write whose reply was lost or unusable reads
//!   as unknown.
//! - Before taking a write ID or sending a request, `write` rejects a write
//!   whose next version overflows `u64` or whose item could exceed
//!   DynamoDB's 400 KB item limit at some version, a key that alone leaves
//!   no room for a value included. It also rejects a write when the
//!   `Table` has used every write-ID count. The rejection is
//!   `Fault::Error("ValidationException")`, the code DynamoDB gives an item
//!   it cannot store, so `Dynamo` reads it as "not committed". The item
//!   bound counts `ver` at its largest, so a value that fits at one version
//!   fits at every later one.
//! - A write ID is the 8-byte nonce a `Table` draws from the operating
//!   system at open, followed by that `Table`'s 8-byte big-endian count of
//!   the write requests it built, lost ones included. The count separates
//!   the write requests of one `Table`; the random nonce separates those of
//!   two `Table` values while their nonces differ. The count runs from 0
//!   to `u64::MAX - 1`, so no `Table` issues one write ID twice.
//! - `Table::open` admits a table keyed by `pk` alone whose `DescribeTable`
//!   reply lists no `Replicas`, and the table reports the `TableId` of that
//!   reply as its namespace until ONE-TABLE finds another. A version 2017.11.29
//!   global table exposes its replicas through `DescribeGlobalTable`, so
//!   the table's owner keeps the table single-Region. The namespace relies
//!   on DynamoDB giving every created or restored table its own `TableId`.
//!   A `Table` opened behind a restore under the old name reads the new one,
//!   and the lost one where the description still lags.
//! - ONE-TABLE: requests address the table by name, and no reply of a read
//!   or a write names the table that served it, so a success of a `Table`
//!   that has built a write counts only once the name is shown to stand for
//!   the opened table still. A read counts under the same rule as a write,
//!   since a holder can find a write of unknown outcome in what it reads. Two
//!   things show the name. A successful reply that ends within `STANDS`
//!   of the start of the last call known to be served by the opened table.
//!   And behind a longer silence, at the first write, and behind a
//!   `ResourceNotFoundException`, one `DescribeTable` sent behind the call's
//!   reply that names the opened table. The first rests on the uninterrupted
//!   interval with no successful read or write between the old table's last
//!   possible success and its replacement's first, which must exceed
//!   `STANDS`. The second rests on the lag of a description, an eventually
//!   consistent query: it may still name the old table after its last possible
//!   success for strictly less than the length of that interval. Every other
//!   description makes the success a `Fault::Transport`, since a write may
//!   have committed. One that names another table also gives the `Table` that
//!   table's ID as its namespace. From then on the `Table` sends nothing and
//!   refuses each read and each write, whatever a clock or a later description
//!   says, and the store client withdraws under NAMESPACE at its next call.
//!   The description runs under the deadline of the one write that it
//!   certifies, and under the full deadline where it certifies several. A
//!   `Table` that has built no write asks for a description only while it
//!   holds an unresolved miss: a `ResourceNotFoundException` with no
//!   description of the opened table behind it. The description that resolves
//!   the miss does not stand for the first write, which asks for its own.

use std::fmt;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kestrike::failover::records::Namespace;
use kestrike::net::{EntropyError, boot_nonce};
use kestrike::storage::store::dynamo::{Exchange, Fault, classify};
use kestrike::storage::store::{
    AT_ONCE, Ask, CallTimes, ITEM_LIMIT, Item, Outcome, Pace, SLOW_CALL_US, Version, Write,
};
use serde_json::{Map, Value, json};

use crate::client::{Call, Client, Fault as CallFault, Stage};
use crate::clock::{Clock, SystemClock};
use crate::config::ASK;
use crate::wire::{IDLE_CONNECTIONS, Reply, Wire};

const CONTENT_TYPE: &str = "application/x-amz-json-1.0";

/// The longest error code a reply's `__type` may carry.
const CODE_MAX: usize = 256;

/// The result members of the three actions: `Table` for `DescribeTable`,
/// `Item` for `GetItem` and `Attributes` for `PutItem`.
const RESULTS: [&str; 3] = ["Table", "Item", "Attributes"];

/// DynamoDB returns the item a `write` replaced.
const OLD_ITEM: (&str, &str) = ("ReturnValues", "ALL_OLD");

/// DynamoDB returns the capacity each write of a `write_all` call consumed.
const CAPACITY: (&str, &str) = ("ReturnConsumedCapacity", "TOTAL");

/// The bytes of an item outside `pk`'s value and `val`'s bytes, by
/// DynamoDB's item sizing: the attribute names `pk`, `ver`, `val` and `wid`
/// (11 bytes), `ver` at its largest (a 20-digit number, 11 bytes), and the
/// 16-byte `wid`.
const FIXED_BYTES: usize = 11 + 11 + 16;

const CALL_BYTES: usize = AT_ONCE * ITEM_LIMIT;

/// The code of a write `Table` rejects before sending, and of each call once its name was found on another table.
const REFUSED: &str = "ValidationException";

/// How long a call that the opened table served vouches for the table's name (ONE-TABLE). It is longer than the
/// 2.5 s between two reads of a serving owner's record with the one-second deadline of a call, so such an owner asks
/// for a description at its first write alone.
const STANDS: Duration = Duration::from_secs(5);

/// The code of a call on a name under which no table serves.
const ABSENT: &str = "ResourceNotFoundException";

/// `Table` provides the store exchange for one DynamoDB table, which its
/// requests address by name. Its namespace is the `TableId` that `open`
/// read, until the name is found to stand for another table (ONE-TABLE).
pub struct Table<W, C = SystemClock> {
    client: Client<W, C>,
    name: String,
    /// The table that `open` read.
    table: Namespace,
    namespace: Namespace,
    nonce: [u8; 8],
    writes: u64,
    faults: Faults,
    opened: Instant,
    asked: Option<Instant>,
    calls: Calls,
    /// The boot time at the start of the last call known to be served by the opened table, `None` ahead of the first
    /// write.
    stood: Option<Duration>,
    /// A call was answered `ABSENT`, and no description has named the opened table since.
    missed: bool,
}

const MINUTE_US: u64 = 60_000_000;

/// `slow` counts the calls that took longer than `SLOW_CALL_US`. Each entry of `minutes` holds a minute's
/// number since `Table::open`, plus one, and the longest call that ended in that minute, in microseconds.
struct Calls {
    slow: u64,
    minutes: [(u64, u64); 60],
}

impl Calls {
    const NONE: Self = Self {
        slow: 0,
        minutes: [(0, 0); 60],
    };

    fn note(&mut self, ended_us: u64, took_us: u64) {
        if took_us > SLOW_CALL_US {
            self.slow = self.slow.saturating_add(1);
        }
        let minute = ended_us / MINUTE_US;
        let kept = &mut self.minutes[(minute % 60) as usize];
        if kept.0 != minute + 1 {
            *kept = (minute + 1, 0);
        }
        kept.1 = kept.1.max(took_us);
    }

    /// `slow` covers all minutes; `longest_us` covers calls that ended in the minute containing `now_us` or the
    /// preceding 59 minutes.
    fn times(&self, now_us: u64) -> CallTimes {
        let minute = now_us / MINUTE_US;
        let recent = (self.minutes.iter()).filter(|(at, _)| *at != 0 && at + 59 > minute);
        CallTimes {
            slow: self.slow,
            longest_us: recent.map(|&(_, took_us)| took_us).max().unwrap_or(0),
        }
    }
}

fn micros(span: Duration) -> u64 {
    u64::try_from(span.as_micros()).unwrap_or(u64::MAX)
}

impl<W, C> fmt::Debug for Table<W, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Table")
            .field("name", &self.name)
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// The error of `Table::open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// `DescribeTable` ended before a complete reply.
    Call(CallFault),
    /// `DescribeTable` returned a 4xx or 5xx with this string `__type`,
    /// including any `#` namespace.
    Code(String),
    /// `DescribeTable` returned this non-200 status. A 4xx or 5xx reply with
    /// a well-formed string `__type` yields `Code` instead.
    Status(u16),
    /// The reply is an HTTP 200 that fails one of `open`'s checks: a JSON
    /// object without `__type` or another action's result member, a `Table`
    /// keyed by one `HASH` key `pk` of type `S` with no `Replicas`, and a
    /// nonzero UUID at `TableId`.
    Reply,
    /// The operating system's entropy failed to supply a write-ID nonce.
    Entropy(EntropyError),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call(fault) => write!(f, "DescribeTable call failed: {fault:?}"),
            Self::Code(code) => write!(f, "DescribeTable returned {code:?}"),
            Self::Status(status) => {
                write!(f, "DescribeTable answered HTTP {status} with no code")
            }
            Self::Reply => f.write_str("DescribeTable reply is unusable"),
            Self::Entropy(error) => write!(f, "write-ID nonce draw failed: {error:?}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// `first` is the first `get` or `write` call that ended before a complete reply since
/// the last `Faults::take`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallFaults {
    pub first: CallFault,
}

/// A handle on a `Table`'s first call fault, for a holder that has
/// given the `Table` to a store client.
#[derive(Debug, Clone, Default)]
pub struct Faults(Arc<Mutex<Option<CallFaults>>>);

impl Faults {
    pub fn take(&self) -> Option<CallFaults> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn noted(&self, failure: Failure) -> Failure {
        if let Failure::Call(fault) = &failure {
            let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            held.get_or_insert(CallFaults { first: *fault });
        }
        failure
    }
}

enum Failure {
    Call(CallFault),
    /// A 4xx reply's error code.
    Code(String),
    /// A 5xx reply's error code.
    Server(String),
    /// A non-200 reply's status. A 4xx or 5xx reply with a well-formed
    /// string `__type` is `Code` or `Server` instead.
    Status(u16),
    Unparsed,
}

impl Failure {
    /// Whether `Table::open` sends `DescribeTable` a second time after its
    /// first call ended with this failure.
    fn asks_again(&self) -> bool {
        match self {
            Self::Call(_) | Self::Server(_) => true,
            Self::Status(status) => (500..=599).contains(status),
            Self::Code(code) => classify(code) == Outcome::Throttled,
            Self::Unparsed => false,
        }
    }
}

/// A call that ends at `Stage::Credentials` or `Stage::Connect` maps to `Fault::Unsent` because both stages
/// precede the first request-byte write.
/// A call fault at `Stage::Exchange` may follow a delivered request, and a coded 5xx can follow a committed
/// write, so both are `Fault::Transport`.
impl From<Failure> for Fault {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Code(code) => Fault::Error(code),
            Failure::Call(fault) => match fault.stage {
                Stage::Credentials | Stage::Connect => Fault::Unsent,
                Stage::Exchange => Fault::Transport,
            },
            Failure::Server(_) | Failure::Status(_) | Failure::Unparsed => Fault::Transport,
        }
    }
}

impl From<Failure> for OpenError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Call(fault) => OpenError::Call(fault),
            Failure::Code(code) | Failure::Server(code) => OpenError::Code(code),
            Failure::Status(status) => OpenError::Status(status),
            Failure::Unparsed => OpenError::Reply,
        }
    }
}

impl<W: Wire, C: Clock> Table<W, C> {
    /// `open` sends `DescribeTable` at most twice. It sends the second
    /// request when the first call ends before a complete reply, with a 5xx
    /// reply, or with a 4xx reply whose code `classify` maps to
    /// `Outcome::Throttled`. If the second call succeeds, `open` continues
    /// with its reply.
    ///
    /// # Errors
    ///
    /// `open` returns `OpenError::Call` when the call ends before a reply,
    /// `OpenError::Code` for a coded 4xx or 5xx reply, `OpenError::Status`
    /// for any other non-200 reply, `OpenError::Reply` for an HTTP 200 reply
    /// that fails a check of its body, key schema, replica list or
    /// `TableId`, and `OpenError::Entropy` when the nonce draw fails.
    pub fn open(client: Client<W, C>, name: &str) -> Result<Self, OpenError> {
        Self::open_with(client, name, boot_nonce)
    }

    pub fn faults(&self) -> Faults {
        self.faults.clone()
    }

    /// `open` with the nonce drawn by `draw`, after the reply checks pass.
    fn open_with(
        mut client: Client<W, C>,
        name: &str,
        draw: impl FnOnce() -> Result<[u8; 16], EntropyError>,
    ) -> Result<Self, OpenError> {
        let request = json!({ "TableName": name });
        let mut ask = || {
            let deadline = client.deadline_from_now();
            describe(&mut client, &request, deadline)
        };
        let reply = match ask() {
            Err(failure) if failure.asks_again() => ask(),
            ended => ended,
        }?;
        let namespace = reply
            .get("Table")
            .filter(|table| keyed_by_pk(table) && single_region(table))
            .and_then(table_id)
            .ok_or(OpenError::Reply)?;
        let drawn = draw().map_err(OpenError::Entropy)?;
        let mut nonce = [0; 8];
        nonce.copy_from_slice(&drawn[..8]);
        Ok(Self {
            client,
            name: name.to_owned(),
            table: namespace,
            namespace,
            nonce,
            writes: 0,
            faults: Faults::default(),
            opened: Instant::now(),
            asked: None,
            calls: Calls::NONE,
            stood: None,
            missed: false,
        })
    }

    /// The next write ID: the nonce, then the count of write requests
    /// built before this one. Advances the count, and returns `None` once
    /// the count reaches `u64::MAX`.
    fn next_wid(&mut self) -> Option<[u8; 16]> {
        let count = self.writes;
        self.writes = count.checked_add(1)?;
        let mut wid = [0; 16];
        wid[..8].copy_from_slice(&self.nonce);
        wid[8..].copy_from_slice(&count.to_be_bytes());
        Some(wid)
    }
}

impl<W: Wire, C: Clock> Exchange for Table<W, C> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let boot = self.begins()?;
        let body = self.key_body(key);
        let start = Instant::now();
        let deadline = self.client.deadline_from_now();
        let sent = self.client.send(&get_call(&body));
        self.ended(start);
        let mut read = [got(&self.faults, sent, key)];
        self.stands(boot, deadline, &mut read);
        let [read] = read;
        read
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        let boot = match self.begins() {
            Ok(boot) => boot,
            Err(refused) => return vec![Err(refused); keys.len()],
        };
        let deadline = self.client.deadline_from_now();
        let mut read = Vec::with_capacity(keys.len());
        for group in keys.chunks(IDLE_CONNECTIONS) {
            let bodies: Vec<_> = group.iter().map(|key| self.key_body(key)).collect();
            let calls: Vec<Call<'_>> = bodies.iter().map(|body| get_call(body)).collect();
            let start = Instant::now();
            let sent = self.client.send_all(&calls);
            self.ended(start);
            let mut sent = sent.into_iter();
            read.extend(group.iter().map(|key| match sent.next() {
                Some(reply) => got(&self.faults, reply, key),
                None => Err(Fault::Transport),
            }));
        }
        self.stands(boot, deadline, &mut read);
        read
    }

    /// A write whose next version overflows, whose value exceeds the key's
    /// value budget, or that finds every write-ID count used returns
    /// `Fault::Error("ValidationException")` without sending.
    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        let boot = self.begins()?;
        let (_, body) = self.put(key, write, OLD_ITEM)?;
        let start = Instant::now();
        let deadline = self.client.deadline_from_now();
        let sent = self.client.send(&put_call(&body));
        self.ended(start);
        let mut written = [committed(&self.faults, sent, key)];
        self.stands(boot, deadline, &mut written);
        let [written] = written;
        written
    }

    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        let boot = match self.begins() {
            Ok(boot) => boot,
            Err(refused) => return vec![Err(refused); writes.len()],
        };
        let deadline = self.client.deadline_from_now();
        let mut written = self.write_groups(writes, None);
        self.stands(boot, deadline, &mut written);
        written
    }

    /// `Ask::Short` sets the last write's deadline to `ASK` after `write_asked` starts, or to the service deadline
    /// where that is earlier. `Ask::Rest` measures the service deadline from the saved silent `Ask::Short` start
    /// when present; otherwise it uses the same deadline as `Ask::Full`. A short ask is silent when its call timed
    /// out at `Stage::Exchange`. A committed last write yields `Pace::Brisk` when less than `ASK / 2` has elapsed
    /// since `write_asked` started, the description behind it included. That description runs under the full
    /// deadline where a write beside the last one succeeded, and under the last write's own otherwise.
    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        ask: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        let boot = match self.begins() {
            Ok(boot) => boot,
            Err(refused) => return (vec![Err(refused); writes.len()], Pace::Slow),
        };
        let start = Instant::now();
        let full = self.client.deadline_from_now();
        let saved = self.asked.take().filter(|_| ask == Ask::Rest);
        let lead = match ask {
            Ask::Short => full.min(start + ASK),
            Ask::Rest => saved.map_or(full, |asked| asked + (full - start)),
            Ask::Full => full,
        };
        let (mut written, timed_out) = match writes {
            [(key, write)] => self.write_until(key, write, lead),
            writes => {
                let split = writes.len().saturating_sub(1) / IDLE_CONNECTIONS * IDLE_CONNECTIONS;
                let (beside, led) = writes.split_at(split);
                let mut written = self.write_groups(beside, Some(full));
                let (group, timed_out) = self.write_group(led, Some(full), Some(lead));
                written.extend(group);
                (written, timed_out)
            }
        };
        let throttled = matches!(written.last(), Some(Err(Fault::Error(code)))
            if classify(code) == Outcome::Throttled);
        if throttled {
            self.asked = Some(saved.unwrap_or(start));
        }
        let beside = written.iter().rev().skip(1).any(Result::is_ok);
        let deadline = if beside { full } else { lead };
        self.stands(boot, deadline, &mut written);
        let committed = written.last().is_some_and(Result::is_ok);
        let pace = match (ask, timed_out) {
            (Ask::Short, true) => {
                self.asked = Some(start);
                Pace::Silent
            }
            _ if committed && start.elapsed() < ASK / 2 => Pace::Brisk,
            _ => Pace::Slow,
        };
        (written, pace)
    }

    fn namespace(&self) -> Namespace {
        self.namespace
    }

    fn limit(&self, key: &str) -> usize {
        budget(key).unwrap_or(0)
    }

    /// `pause` returns `None` before sleeping if `asked` is set and the requested nonzero delay would reach or
    /// exceed the `Ask::Rest` deadline measured from `asked`.
    fn pause(&mut self, us: u64) -> Option<u64> {
        let pause = Duration::from_micros(us);
        let now = Instant::now();
        let full = self.client.deadline_from_now();
        let spent = (self.asked).is_some_and(|asked| {
            (now.checked_add(pause)).is_none_or(|end| end >= asked + (full - now))
        });
        if us > 0 && spent {
            return None;
        }
        std::thread::sleep(pause);
        Some(micros(self.opened.elapsed()))
    }

    fn call_times(&self) -> Option<CallTimes> {
        Some(self.calls.times(micros(self.opened.elapsed())))
    }

    fn at_once(&self) -> usize {
        IDLE_CONNECTIONS
    }

    fn call_bytes(&self) -> usize {
        CALL_BYTES
    }

    fn request_us(&self) -> Option<u64> {
        Some(micros(self.client.deadline()))
    }
}

impl<W: Wire, C: Clock> Table<W, C> {
    /// The boot time at which a call begins, for `stands` behind its replies, or the refusal of every call once the
    /// name was found on another table (ONE-TABLE).
    fn begins(&self) -> Result<Option<Duration>, Fault> {
        if self.namespace != self.table {
            return Err(Fault::Error(REFUSED.to_owned()));
        }
        Ok(self.client.boot())
    }

    /// Keeps the successes of a call that began at `boot` only where the name is shown to stand for the opened table
    /// behind them (ONE-TABLE). Only a call so shown moves `stood`, and none ahead of the first write does. A `Table`
    /// that built no write asks for a description only while it is `missed`.
    fn stands<T>(
        &mut self,
        boot: Option<Duration>,
        deadline: Instant,
        results: &mut [Result<T, Fault>],
    ) {
        if results.iter().any(absent) {
            self.stood = None;
            self.missed = true;
        }
        let asks = self.writes > 0 || self.missed;
        if !asks || !results.iter().any(Result::is_ok) {
            return;
        }
        let within = (self.stood.zip(self.client.boot()))
            .and_then(|(stood, now)| now.checked_sub(stood))
            .is_some_and(|silent| silent < STANDS);
        if within {
            self.stood = boot;
            return;
        }
        let request = json!({ "TableName": self.name });
        let start = Instant::now();
        let described = describe(&mut self.client, &request, deadline);
        self.ended(start);
        match described.map(|reply| reply.get("Table").and_then(table_id)) {
            Ok(Some(named)) if named == self.table => {
                self.stood = boot.filter(|_| self.writes > 0);
                self.missed = false;
                return;
            }
            Ok(Some(named)) => self.namespace = named,
            Ok(None) => {}
            Err(failure) => drop(self.faults.noted(failure)),
        }
        for result in results.iter_mut().filter(|result| result.is_ok()) {
            *result = Err(Fault::Transport);
        }
    }

    fn write_groups(
        &mut self,
        writes: &[(String, &Write)],
        full: Option<Instant>,
    ) -> Vec<Result<Version, Fault>> {
        let mut written = Vec::with_capacity(writes.len());
        for group in writes.chunks(IDLE_CONNECTIONS) {
            written.extend(self.write_group(group, full, None).0);
        }
        written
    }

    fn ended(&mut self, start: Instant) {
        let ended_us = micros(self.opened.elapsed());
        self.calls.note(ended_us, micros(start.elapsed()));
    }

    fn key_body(&self, key: &str) -> Vec<u8> {
        let request = json!({
            "TableName": self.name,
            "Key": { "pk": { "S": key } },
            "ConsistentRead": true,
        });
        request.to_string().into_bytes()
    }

    /// `lead` applies only if the group's last write produced a request. The flag is true only when `lead`
    /// applies and that write's call timed out at `Stage::Exchange`.
    fn write_group(
        &mut self,
        writes: &[(String, &Write)],
        full: Option<Instant>,
        lead: Option<Instant>,
    ) -> (Vec<Result<Version, Fault>>, bool) {
        let puts: Vec<_> = writes
            .iter()
            .map(|(key, write)| self.put(key, write, CAPACITY))
            .collect();
        let calls: Vec<Call<'_>> = puts
            .iter()
            .filter_map(|put| put.as_ref().ok())
            .map(|(_, body)| put_call(body))
            .collect();
        let lead = lead.filter(|_| puts.last().is_some_and(Result::is_ok));
        let start = Instant::now();
        let sent = self.client.send_group(&calls, full, lead);
        self.ended(start);
        let timed_out = lead.is_some() && sent.last().is_some_and(timed_out);
        let mut sent = sent.into_iter();
        let written = puts
            .iter()
            .map(|put| {
                let (version, _) = put.as_ref().map_err(Clone::clone)?;
                sent.next().map_or(Err(Fault::Transport), |reply| {
                    charged(&self.faults, reply, &self.name, *version)
                })
            })
            .collect();
        (written, timed_out)
    }

    fn write_until(
        &mut self,
        key: &str,
        write: &Write,
        lead: Instant,
    ) -> (Vec<Result<Version, Fault>>, bool) {
        let body = match self.put(key, write, OLD_ITEM) {
            Ok((_, body)) => body,
            Err(fault) => return (vec![Err(fault)], false),
        };
        let start = Instant::now();
        let reply = self.client.send_until(&put_call(&body), lead);
        self.ended(start);
        let timed_out = timed_out(&reply);
        (vec![committed(&self.faults, reply, key)], timed_out)
    }

    fn put(
        &mut self,
        key: &str,
        write: &Write,
        returns: (&str, &str),
    ) -> Result<(Version, Vec<u8>), Fault> {
        let (value, version, condition, values) = match write {
            Write::Create(value) => (
                value,
                Some(Version::FIRST),
                "attribute_not_exists(pk)",
                None,
            ),
            Write::Exact { expect, value } => (
                value,
                expect.next(),
                "ver = :expect",
                Some(json!({ ":expect": { "N": expect.get().to_string() } })),
            ),
        };
        let Some((version, wid)) = version
            .filter(|_| budget(key).is_some_and(|budget| value.len() <= budget))
            .and_then(|version| Some((version, self.next_wid()?)))
        else {
            return Err(Fault::Error(REFUSED.to_owned()));
        };
        let mut request = json!({
            "TableName": self.name,
            "Item": {
                "pk": { "S": key },
                "ver": { "N": version.get().to_string() },
                "val": { "B": STANDARD.encode(value) },
                "wid": { "B": STANDARD.encode(wid) },
            },
            "ConditionExpression": condition,
        });
        request[returns.0] = json!(returns.1);
        if let Some(values) = values {
            request["ExpressionAttributeValues"] = values;
        }
        Ok((version, request.to_string().into_bytes()))
    }
}

const DESCRIBE_HEADERS: [(&str, &str); 2] = [
    ("content-type", CONTENT_TYPE),
    ("x-amz-target", "DynamoDB_20120810.DescribeTable"),
];

const PUT_HEADERS: [(&str, &str); 2] = [
    ("content-type", CONTENT_TYPE),
    ("x-amz-target", "DynamoDB_20120810.PutItem"),
];

const GET_HEADERS: [(&str, &str); 2] = [
    ("content-type", CONTENT_TYPE),
    ("x-amz-target", "DynamoDB_20120810.GetItem"),
];

fn get_call(body: &[u8]) -> Call<'_> {
    Call {
        action: "GetItem",
        headers: &GET_HEADERS,
        body,
    }
}

fn got(faults: &Faults, reply: Result<Reply, CallFault>, key: &str) -> Result<Option<Item>, Fault> {
    let reply = reply.map_err(|fault| faults.noted(Failure::Call(fault)))?;
    let reply = parsed(&reply, "Item")?;
    member(&reply, "Item", key)
}

fn put_call(body: &[u8]) -> Call<'_> {
    Call {
        action: "PutItem",
        headers: &PUT_HEADERS,
        body,
    }
}

fn timed_out(reply: &Result<Reply, CallFault>) -> bool {
    matches!(reply, Err(fault) if fault.stage == Stage::Exchange && fault.kind == io::ErrorKind::TimedOut)
}

fn committed(
    faults: &Faults,
    reply: Result<Reply, CallFault>,
    key: &str,
) -> Result<Version, Fault> {
    let reply = reply.map_err(|fault| faults.noted(Failure::Call(fault)))?;
    let reply = parsed(&reply, "Attributes")?;
    match member(&reply, "Attributes", key)? {
        Some(old) => old.version.next().ok_or(Fault::Transport),
        None => Ok(Version::FIRST),
    }
}

/// `charged` returns `version` when the reply is an HTTP 200 whose one
/// member is `ConsumedCapacity` with `name` at `TableName`. Any other HTTP
/// 200 is `Fault::Transport`.
fn charged(
    faults: &Faults,
    reply: Result<Reply, CallFault>,
    name: &str,
    version: Version,
) -> Result<Version, Fault> {
    let reply = reply.map_err(|fault| faults.noted(Failure::Call(fault)))?;
    let reply = answer(&reply)?;
    let named = reply.len() == 1
        && (reply.get("ConsumedCapacity")).is_some_and(|used| used["TableName"] == name);
    if named {
        Ok(version)
    } else {
        Err(Fault::Transport)
    }
}

fn absent<T>(result: &Result<T, Fault>) -> bool {
    matches!(result, Err(Fault::Error(code)) if code.rsplit('#').next() == Some(ABSENT))
}

/// The largest value whose item under `key` fits DynamoDB's item limit at
/// every version, or `None` when the key alone leaves no room.
fn budget(key: &str) -> Option<usize> {
    ITEM_LIMIT.checked_sub(FIXED_BYTES + key.len())
}

/// `describe` makes one `Client::send_until` call, which sends at most one
/// `DescribeTable` request with `body`. It returns the reply object of an
/// HTTP 200 that carries no result member of another action.
fn describe<W: Wire, C: Clock>(
    client: &mut Client<W, C>,
    body: &Value,
    deadline: Instant,
) -> Result<Map<String, Value>, Failure> {
    let bytes = body.to_string().into_bytes();
    let call = Call {
        action: "DescribeTable",
        headers: &DESCRIBE_HEADERS,
        body: &bytes,
    };
    let reply = client.send_until(&call, deadline).map_err(Failure::Call)?;
    parsed(&reply, "Table")
}

fn table_id(table: &Value) -> Option<Namespace> {
    let id = table.get("TableId")?.as_str()?;
    uuid(id).and_then(Namespace::new)
}

fn parsed(reply: &Reply, member: &str) -> Result<Map<String, Value>, Failure> {
    let object = answer(reply)?;
    if RESULTS
        .iter()
        .any(|result| *result != member && object.contains_key(*result))
    {
        return Err(Failure::Unparsed);
    }
    Ok(object)
}

/// A body that parses whole as a JSON object is a success at HTTP 200
/// without `__type`, and a coded failure at 4xx or 5xx with a well-formed
/// string `__type`.
fn answer(reply: &Reply) -> Result<Map<String, Value>, Failure> {
    let uncoded = || match reply.status {
        200 => Failure::Unparsed,
        status => Failure::Status(status),
    };
    let Ok(Value::Object(mut object)) = serde_json::from_slice::<Value>(&reply.body) else {
        return Err(uncoded());
    };
    match (reply.status, object.remove("__type")) {
        (200, None) => Ok(object),
        (400..=499, Some(Value::String(code))) if well_formed(&code) => Err(Failure::Code(code)),
        (500..=599, Some(Value::String(code))) if well_formed(&code) => Err(Failure::Server(code)),
        _ => Err(uncoded()),
    }
}

/// For `get` and `write`, `member` accepts the reply's member `name` as a
/// stored item for `key`, and returns `None` when the reply is the empty
/// object. Any other reply is `Fault::Transport`.
fn member(reply: &Map<String, Value>, name: &str, key: &str) -> Result<Option<Item>, Fault> {
    match reply.get(name) {
        Some(item) => stored(item, key).map(Some).ok_or(Fault::Transport),
        None if reply.is_empty() => Ok(None),
        None => Err(Fault::Transport),
    }
}

/// A code is well formed when it holds at most `CODE_MAX` visible ASCII
/// characters. Any other `__type` is unparsed, so a stray line break or
/// prefix cannot turn a reply into a refusal code.
fn well_formed(code: &str) -> bool {
    code.len() <= CODE_MAX && code.bytes().all(|byte| byte.is_ascii_graphic())
}

/// A table is keyed by `pk` alone when its key schema is one `HASH` key
/// named `pk` and its attribute definitions give `pk` the string type.
/// DynamoDB evaluates a conditional write against the item at the request's
/// full primary key, so `attribute_not_exists(pk)` admits one item per
/// record key only when `pk` is the whole primary key.
fn keyed_by_pk(table: &Value) -> bool {
    let schema = table
        .get("KeySchema")
        .and_then(Value::as_array)
        .is_some_and(|keys| {
            matches!(keys.as_slice(), [key] if key["AttributeName"] == "pk" && key["KeyType"] == "HASH")
        });
    let typed = table
        .get("AttributeDefinitions")
        .and_then(Value::as_array)
        .is_some_and(|definitions| {
            let pk: Vec<&Value> = definitions
                .iter()
                .filter(|definition| definition["AttributeName"] == "pk")
                .collect();
            matches!(pk.as_slice(), [definition] if definition["AttributeType"] == "S")
        });
    schema && typed
}

/// `open` rejects a version 2019.11.21 global table when `DescribeTable`
/// lists `Replicas`. With multi-Region eventual consistency, two Regions
/// can each satisfy the write condition against the same item version and
/// commit conflicting successors. Version 2017.11.29 exposes replica
/// membership through `DescribeGlobalTable`, so the owner must keep the
/// table single-Region.
fn single_region(table: &Value) -> bool {
    table
        .get("Replicas")
        .is_none_or(|replicas| replicas.as_array().is_some_and(Vec::is_empty))
}

/// A returned item decodes to a record when its `pk` equals `key`, its
/// `ver` is a positive canonical decimal, its `val` decodes to at most
/// `ITEM_LIMIT` bytes, and its `wid` decodes to 16 bytes.
fn stored(item: &Value, key: &str) -> Option<Item> {
    if attribute(item, "pk", "S")? != key {
        return None;
    }
    let text = attribute(item, "ver", "N")?;
    let version = text
        .parse::<u64>()
        .ok()
        .filter(|number| number.to_string() == text)
        .and_then(Version::new)?;
    let value = STANDARD
        .decode(attribute(item, "val", "B")?)
        .ok()
        .filter(|value| value.len() <= ITEM_LIMIT)?;
    STANDARD
        .decode(attribute(item, "wid", "B")?)
        .ok()
        .filter(|wid| wid.len() == 16)?;
    Some(Item { version, value })
}

/// The string of `item`'s attribute `name` when that attribute carries the
/// one type tag `tag`.
fn attribute<'a>(item: &'a Value, name: &str, tag: &str) -> Option<&'a str> {
    let value = item.get(name)?.as_object()?;
    if value.len() != 1 {
        return None;
    }
    value.get(tag)?.as_str()
}

/// `uuid` reads 32 hexadecimal digits in hyphen-separated groups of 8, 4,
/// 4, 4 and 12 as 16 bytes.
fn uuid(text: &str) -> Option<[u8; 16]> {
    let shaped = text.split('-').map(str::len).eq([8, 4, 4, 4, 12])
        && text
            .bytes()
            .all(|byte| byte == b'-' || byte.is_ascii_hexdigit());
    if !shaped {
        return None;
    }
    u128::from_str_radix(&text.replace('-', ""), 16)
        .ok()
        .map(u128::to_be_bytes)
}

#[cfg(test)]
#[path = "dynamo_tests.rs"]
mod tests;
