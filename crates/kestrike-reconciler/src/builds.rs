//! This program's build entry in the zone's table (`kestrike::failover::rollout::builds` holds its form). The
//! word `builds-enter` runs here over the store table the binary opens, and `run` reads its own entry once.
//!
//! ENTRY-FIRST: [`stand`] creates an item where the table holds none under its key and never writes over
//! one: it sends one `Write::Create`, and where that put committed or met its condition, one read of the same
//! key, the exchange's strongly consistent `get`. It returns `Ok` only where that read gave the bytes it was
//! to put. Every other end of the put, a put with no answer among them, returns with no read, and the caller
//! ends with the line that names the key and has sent nothing else. [`enter`] is that one pair of calls for
//! this build's entry. A program that writes a record to the table calls [`stand`] for its entry between the
//! table's opening and its first other write.
//!
//! RUN-READS: [`seen`] sends one `get` of this build's entry and no write, and `run` calls nothing else of
//! this module.

use kestrike::failover::report::BuildIdentity;
use kestrike::failover::rollout::builds::{self as forms, Entry, Key};
use kestrike::failover::standbys::Zone;
use kestrike::storage::store::dynamo::{Exchange, Fault, classify};
use kestrike::storage::store::{Outcome, Refusal, Write};
use kestrike::version;

use crate::cli;
use crate::config::Service;
use crate::run::table_id;
use crate::sources::word;

/// The source revision this program's build recorded, which its entry states (REVISION-FORM of
/// `kestrike::version`).
pub const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

/// What a word and `run` say where this process's executable could not be read.
pub const UNREAD: &str =
    "build entry: reading /proc/self/exe failed, so this build's key is unknown";

/// This build's entry for `zone`: the reconciler's kind, the SHA-256 of `/proc/self/exe` and the set this
/// build declares. `None` where the executable could not be read.
pub fn own(zone: Zone) -> Option<Entry> {
    let digest = BuildIdentity::running().digest?;
    let key = Key::new(zone, forms::RECONCILER, digest)?;
    Some(Entry::declared(key, REVISION))
}

/// Why [`stand`] did not find its bytes under its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unstood {
    /// The put ended otherwise than committed or refused by its condition; nothing was read behind it.
    Put(Fault),
    /// The read behind the put failed.
    Read(Fault),
    /// The read behind the put found no item.
    Absent,
    /// The table holds other bytes under the key.
    Other,
}

impl Unstood {
    /// The line that names `item`, as `build entry <pk>`, with this end.
    pub fn line(&self, item: &str) -> String {
        match self {
            Self::Put(fault) => format!(
                "{item}: not put: PutItem returned {}, and nothing else was written",
                word(fault)
            ),
            Self::Read(fault) => format!(
                "{item}: not read back: GetItem returned {}, and nothing else was written",
                word(fault)
            ),
            Self::Absent => format!(
                "{item}: the store holds no item under this key behind its put, and nothing else was written"
            ),
            Self::Other => format!(
                "{item}: the store holds other bytes under this key, and nothing was written over them"
            ),
        }
    }
}

/// Leaves `value` standing under `pk` (ENTRY-FIRST).
///
/// # Errors
///
/// [`Unstood`] where the read behind the put did not give `value`, or no read was made.
pub fn stand<X: Exchange>(exchange: &mut X, pk: &str, value: &[u8]) -> Result<(), Unstood> {
    match exchange.write(pk, &Write::Create(value.to_vec())) {
        Ok(_) => {}
        Err(Fault::Error(code)) if classify(&code) == Outcome::NotCommitted(Refusal::Condition) => {
        }
        Err(fault) => return Err(Unstood::Put(fault)),
    }
    match exchange.get(pk) {
        Ok(Some(item)) if item.value == value => Ok(()),
        Ok(Some(_)) => Err(Unstood::Other),
        Ok(None) => Err(Unstood::Absent),
        Err(fault) => Err(Unstood::Read(fault)),
    }
}

fn named(entry: &Entry) -> String {
    format!("build entry {}", entry.key())
}

/// Leaves `entry` standing in the table (ENTRY-FIRST) and returns the line that says so.
///
/// # Errors
///
/// The line that names the entry and the end of its put or its read.
pub fn enter<X: Exchange>(exchange: &mut X, entry: &Entry) -> Result<String, String> {
    let item = named(entry);
    let pk = entry.key().to_string();
    match stand(exchange, &pk, &entry.encode()) {
        Ok(()) => Ok(format!("{item}: stands")),
        Err(unstood) => Err(unstood.line(&item)),
    }
}

/// What `run` says of this build's entry at its opening, behind one `get` of the entry's key (RUN-READS):
/// the entry stands, is absent, holds other bytes or was not read, or [`UNREAD`].
pub fn seen<X: Exchange>(exchange: &mut X, zone: Zone) -> String {
    let Some(entry) = own(zone) else {
        return UNREAD.to_owned();
    };
    let item = named(&entry);
    match exchange.get(&entry.key().to_string()) {
        Ok(Some(read)) if read.value == entry.encode() => format!("{item}: stands"),
        Ok(Some(_)) => format!("{item}: the store holds other bytes under this key"),
        Ok(None) => format!(
            "{item}: absent, so the store's list of builds does not name this build; builds-enter puts it"
        ),
        Err(fault) => format!("{item}: not read: GetItem returned {}", word(&fault)),
    }
}

/// A word of this module over the table `opened` gives: `work` returns the word's report for standard
/// output, or the line of its end for standard error. The word ends [`cli::EXIT_OK`] where the report was
/// written whole, and [`cli::EXIT_OPEN`] where the table did not open, the work ended by a line or standard
/// output refused the report; what the word wrote to the table stands in each case.
pub fn word_over<T: Exchange>(
    service: &Service,
    opened: Result<T, String>,
    work: impl FnOnce(&mut T, &str) -> Result<String, String>,
) -> u8 {
    let mut table = match opened {
        Ok(table) => table,
        Err(error) => {
            let (name, host) = (&service.table, service.dynamodb.host());
            cli::report(format_args!("store table {name:?} at {host}: {error}"));
            return cli::EXIT_OPEN;
        }
    };
    let id = table_id(table.namespace());
    match work(&mut table, &id) {
        Ok(report) => cli::reported(
            report.as_bytes(),
            cli::EXIT_OK,
            format_args!("; what the word wrote to the store table stands"),
        ),
        Err(line) => {
            cli::report(format_args!("{line}"));
            cli::EXIT_OPEN
        }
    }
}

/// `builds-enter`: leaves this build's entry standing in the table and prints the line that says so.
pub fn enter_word<T: Exchange>(service: &Service, opened: Result<T, String>) -> u8 {
    let zone = service.bounds().config().zone;
    word_over(service, opened, |table, id| {
        let entry = own(zone).ok_or(UNREAD)?;
        let line = enter(table, &entry)?;
        Ok(format!(
            "{line} in store table {:?}, TableId {id}\n",
            service.table
        ))
    })
}

#[cfg(test)]
#[path = "builds_tests.rs"]
mod tests;
