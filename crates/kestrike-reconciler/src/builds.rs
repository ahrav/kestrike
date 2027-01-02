//! This program's build entry in the zone's table, the origin of the table's list of entries and the capture
//! that the list is read from (`kestrike::failover::rollout::builds` and `capture` hold the forms). The words
//! `builds-enter`, `builds-origin` and `builds-capture` run here over the store table the binary opens, and
//! `run` reads its own entry once.
//!
//! ENTRY-FIRST: [`stand`] creates an item where the table holds none under its key and never writes over
//! one: it sends one `Write::Create`, and where that put committed or met its condition, one read of the same
//! key, the exchange's strongly consistent `get`. It returns `Ok` only where that read gave the bytes it was
//! to put. Every other end of the put, a put with no answer among them, returns with no read, and the caller
//! ends with the line that names the key and has sent nothing else. [`enter`] is that one pair of calls for
//! this build's entry. A program that writes a record to the table calls [`stand`] for its entry between the
//! table's opening and its first other write; [`originate`] does so ahead of the origin.
//!
//! RUN-READS: [`seen`] sends one `get` of this build's entry and no write, and `run` calls nothing else of
//! this module. `run` holds its table as an `Exchange`, which has no call for a page of keys ([`Keyed`]).
//!
//! ORIGIN-ONCE: [`originate`] reads every page of the table's keys first, each behind the key the page
//! ahead of it named, to the page that names none. It makes nothing where a page is not read or holds a key
//! that is no `build#` key. A page that holds no key and names a next one does not end the reading. An
//! item that another program puts between the last page and the origin's create is not seen.

use std::time::SystemTime;

use kestrike::failover::report::BuildIdentity;
use kestrike::failover::rollout::builds::{self as forms, Entry, Key, Origin};
use kestrike::failover::rollout::capture;
use kestrike::failover::standbys::Zone;
use kestrike::storage::store::dynamo::{Exchange, Fault, classify};
use kestrike::storage::store::{Outcome, Refusal, Write};
use kestrike::version;
use kestrike_aws::Keys;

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

/// A table that gives its keys page by page, `kestrike_aws::Table::keys`.
pub trait Keyed {
    /// One page of the table's keys, read behind `behind` or from the table's start.
    ///
    /// # Errors
    ///
    /// The fault of a page that was not read.
    fn keys(&mut self, behind: Option<&str>) -> Result<Keys, Fault>;
}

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

/// Makes the origin of the table with `table_id` (ORIGIN-ONCE): reads every page of the table's keys, then
/// leaves `entry` standing, then the origin, and returns the line that says so.
///
/// # Errors
///
/// The line of the first end that made nothing more: a page that was not read, an item that is no `build#`
/// key, or the end of [`stand`] for the entry or for the origin.
pub fn originate<T: Exchange + Keyed>(
    table: &mut T,
    entry: &Entry,
    table_id: &str,
) -> Result<String, String> {
    let origin = Origin::new(table_id).ok_or_else(|| format!("{table_id:?} is no TableId"))?;
    let mut behind: Option<String> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        let page = table.keys(behind.as_deref()).map_err(|fault| {
            format!(
                "build origin: not made: page {pages} of the table's keys was not read: Scan returned {}",
                word(&fault)
            )
        })?;
        if let Some(record) = (page.keys.iter()).find(|key| !key.starts_with(forms::PREFIX)) {
            return Err(format!(
                "build origin: not made: the table holds the item {}, which is no build entry, and an origin \
                 says that its table held no record when it was made",
                record.escape_debug()
            ));
        }
        match page.next {
            Some(next) => behind = Some(next),
            None => break,
        }
    }
    enter(table, entry)?;
    let item = format!("build origin {}", forms::ORIGIN);
    match stand(table, forms::ORIGIN, &origin.encode()) {
        Ok(()) => Ok(format!(
            "{item}: stands for TableId {table_id}; pages of keys read: {pages}, none with a record"
        )),
        Err(unstood) => Err(unstood.line(&item)),
    }
}

/// The capture of the table `name` with `table_id` (CAPTURE-LINES of `kestrike::failover::rollout::capture`):
/// every page of the table's keys, each stamped with `wall` at its read, and behind each page the item of
/// each `build#` key of it, read by one `get`.
///
/// # Errors
///
/// The line of the page or the item that was not read. No part of a capture is returned with it.
pub fn captured<T: Exchange + Keyed>(
    table: &mut T,
    (name, table_id): (&str, &str),
    mut wall: impl FnMut() -> SystemTime,
) -> Result<String, String> {
    let mut text = capture::head(name, table_id);
    let mut behind: Option<String> = None;
    let (mut pages, mut keys, mut builds) = (0usize, 0usize, 0usize);
    loop {
        pages += 1;
        let page = table.keys(behind.as_deref()).map_err(|fault| {
            format!(
                "build capture: page {pages} of the table's keys was not read: Scan returned {}",
                word(&fault)
            )
        })?;
        let stamp = kestrike_aws::basic(wall());
        let entries: Vec<&String> = (page.keys.iter())
            .filter(|key| key.starts_with(forms::PREFIX))
            .collect();
        let counts = (page.keys.len(), entries.len());
        let chain = (behind.as_deref(), page.next.as_deref());
        text.push_str(&capture::page(pages, chain, counts, &stamp));
        for pk in entries {
            let item = table.get(pk).map_err(|fault| {
                format!(
                    "build capture: the item {} was not read: GetItem returned {}",
                    pk.escape_debug(),
                    word(&fault)
                )
            })?;
            let read = item.as_ref().map(|item| (item.version.get(), &*item.value));
            text.push_str(&capture::item(pk, read));
        }
        keys += counts.0;
        builds += counts.1;
        match page.next {
            Some(next) => behind = Some(next),
            None => break,
        }
    }
    text.push_str(&capture::end(pages, keys, builds));
    Ok(text)
}

/// One of the three words over the table `opened` gives: `work` returns the word's report for standard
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

/// `builds-origin`: makes the table's origin (ORIGIN-ONCE) and prints the line that says so.
pub fn origin_word<T: Exchange + Keyed>(service: &Service, opened: Result<T, String>) -> u8 {
    let zone = service.bounds().config().zone;
    word_over(service, opened, |table, id| {
        let entry = own(zone).ok_or(UNREAD)?;
        let line = originate(table, &entry, id)?;
        Ok(format!("{line}; store table {:?}\n", service.table))
    })
}

/// `builds-capture`: prints the capture of the table, stamped by the wall clock.
pub fn capture_word<T: Exchange + Keyed>(service: &Service, opened: Result<T, String>) -> u8 {
    word_over(service, opened, |table, id| {
        captured(table, (&service.table, id), SystemTime::now)
    })
}

#[cfg(test)]
#[path = "builds_tests.rs"]
mod tests;
