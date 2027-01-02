//! The service's hold on the record of the zone's acting loop (ONE-ACTING-LOOP in `failover::acting_loop`): a
//! round acts only behind its own acknowledged exact-version write of the record `acting#<zone>`.
//!
//! - HOLD-PER-ROUND: [`Holder::hold`] runs ahead of each round's first act. A loop that holds the record writes
//!   it back at the version of its own last acknowledged write. A write that loses its condition shows another
//!   loop's write: this loop reads the record, names the holder and carries nothing out for the rest of its
//!   run. A write with any other unanswered end, a reply that did not come and a store that refused or did not
//!   answer among them, ends the round with nothing carried out, and the next round reads the record first.
//! - A loop that holds no acknowledged write reads the record. Where the table holds none it creates the record
//!   with its own host's number, which the table accepts for one of two loops that start at one instant. Where
//!   the record names its own host it writes it back and goes on, as the same host's next start does. Where
//!   the record names another host the loop is turned away and names that host; it takes the zone over only in
//!   the first round of its run and only where the configuration's word names the very host
//!   the record holds, by one write at the version it read. No reading of time takes a zone over.
//! - TAKEOVER-AT-START: a loop takes a zone over in its first round alone, the round of the zone loop's first
//!   survey, so the loop that took over carries its first step out behind the whole warm-up of a new start,
//!   whose plan holds no step (`Holds::warm_up` of the survey's status), and records a gone host's next attach
//!   entry a settle time behind that first survey, as every new loop does (RECORD-SETTLED in the zone loop's
//!   actuation, whose memory of a former loop's detach requests is empty). A
//!   round of the former holder that began ahead of the takeover can still act for as long as one tick and one
//!   call last, so a person stops the former loop first (`docs/agents/reconciler.md`).
//! - The reads and writes go through a second handle of the exchange the store client reads through
//!   ([`Shared`]), which forwards every call to the one exchange, so the record meets the same table under the
//!   same credentials and no second client is opened.

use std::cell::RefCell;
use std::rc::Rc;

use kestrike::failover::acting_loop::ActingLoop;
use kestrike::failover::records::{Host, Namespace};
use kestrike::failover::standbys::Zone;
use kestrike::storage::store::dynamo::{Exchange, Fault, classify};
use kestrike::storage::store::{Ask, CallTimes, Item, Outcome, Pace, Refusal, Version, Write};

/// A handle of one exchange that two holders share: each call goes to the exchange as it was made.
pub struct Shared<X>(pub(super) Rc<RefCell<X>>);

impl<X: Exchange> Exchange for Shared<X> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.0.borrow_mut().get(key)
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        self.0.borrow_mut().get_all(keys)
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.0.borrow_mut().write(key, write)
    }

    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        self.0.borrow_mut().write_all(writes)
    }

    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        ask: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        self.0.borrow_mut().write_asked(writes, ask)
    }

    fn request_us(&self) -> Option<u64> {
        self.0.borrow().request_us()
    }

    fn call_times(&self) -> Option<CallTimes> {
        self.0.borrow().call_times()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.0.borrow_mut().pause(us)
    }

    fn at_once(&self) -> usize {
        self.0.borrow().at_once()
    }

    fn call_bytes(&self) -> usize {
        self.0.borrow().call_bytes()
    }

    fn limit(&self, key: &str) -> usize {
        self.0.borrow().limit(key)
    }

    fn namespace(&self) -> Namespace {
        self.0.borrow().namespace()
    }
}

/// Where this loop stands on the zone's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The loop holds no acknowledged write: its next round reads the record first.
    Unread,
    /// The loop's last write of the record was acknowledged at this version.
    Held(Version),
    /// Another host's loop holds the zone, and this loop carries nothing out for the rest of its run.
    Away(Host),
}

/// What a round's hold gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Hold {
    /// This round's write of the record was acknowledged: the round acts.
    Held,
    /// As `Held`, by the write that took the zone over from this host on the configuration's word.
    TookOver(Host),
    /// The round carries nothing out, for this cause.
    No(String),
    /// As `No`, behind a write of this round that lost its condition to another loop's write.
    Overtaken(String),
}

/// The loop's hold on the zone's record (HOLD-PER-ROUND).
pub(super) struct Holder<X> {
    /// The exchange the service's table opened, `None` until it opens.
    table: Rc<RefCell<Option<Rc<RefCell<X>>>>>,
    zone: Zone,
    /// The host the configuration's word names as the holder to take the zone over from.
    word: Option<Host>,
    standing: Standing,
}

impl<X: Exchange> Holder<X> {
    pub(super) fn new(
        table: Rc<RefCell<Option<Rc<RefCell<X>>>>>,
        zone: Zone,
        word: Option<Host>,
    ) -> Self {
        Self {
            table,
            zone,
            word,
            standing: Standing::Unread,
        }
    }

    /// Holds the zone for one round of the loop of host `own`, ahead of the round's first act. `first` says
    /// that the round is the first of the loop's run, the one round in which the configuration's word takes a
    /// zone over (TAKEOVER-AT-START).
    pub(super) fn hold(&mut self, own: Host, first: bool) -> Hold {
        let Some(table) = self.table.borrow().clone() else {
            return Hold::No("the store's table is not open".to_owned());
        };
        let table = &mut *table.borrow_mut();
        let key = ActingLoop::key(self.zone);
        let value = ActingLoop {
            zone: self.zone,
            holder: own,
        };
        let value = value.encode();
        match self.standing {
            Standing::Away(holder) => Hold::No(away(self.zone, holder)),
            Standing::Held(expect) => {
                let write = Write::Exact { expect, value };
                match written(table.write(&key, &write)) {
                    Ok(version) => self.held(version, None),
                    Err(Unwritten::Lost) => self.taken(table, &key),
                    Err(Unwritten::Unanswered(end)) => self.unanswered(&end),
                }
            }
            Standing::Unread => {
                let read = match table.get(&key) {
                    Ok(read) => read,
                    Err(fault) => {
                        return Hold::No(format!(
                            "the record {key} of the zone's acting loop did not read ({fault:?})"
                        ));
                    }
                };
                let Some(item) = read else {
                    return match written(table.write(&key, &Write::Create(value))) {
                        Ok(version) => self.held(version, None),
                        Err(Unwritten::Lost) => self.taken(table, &key),
                        Err(Unwritten::Unanswered(end)) => self.unanswered(&end),
                    };
                };
                let holder = match ActingLoop::decode(&item.value) {
                    Ok(record) if record.zone == self.zone => record.holder,
                    Ok(record) => {
                        return Hold::No(format!(
                            "the record {key} names zone {}, and a person repairs it",
                            record.zone.0
                        ));
                    }
                    Err(error) => {
                        return Hold::No(format!(
                            "the record {key} does not decode ({error:?}), and a person repairs it"
                        ));
                    }
                };
                let over = (holder != own).then_some(holder);
                if let Some(holder) = over
                    && !(first && self.word == Some(holder))
                {
                    self.standing = Standing::Away(holder);
                    return Hold::No(away(self.zone, holder));
                }
                let write = Write::Exact {
                    expect: item.version,
                    value,
                };
                match written(table.write(&key, &write)) {
                    Ok(version) => self.held(version, over),
                    Err(Unwritten::Lost) => self.taken(table, &key),
                    Err(Unwritten::Unanswered(end)) => self.unanswered(&end),
                }
            }
        }
    }

    fn held(&mut self, version: Version, over: Option<Host>) -> Hold {
        self.standing = Standing::Held(version);
        over.map_or(Hold::Held, Hold::TookOver)
    }

    fn unanswered(&mut self, end: &str) -> Hold {
        self.standing = Standing::Unread;
        Hold::No(format!(
            "this round's write of the record of the zone's acting loop got no acknowledgement ({end}), and the \
             next round reads the record first"
        ))
    }

    /// Behind a write that lost its condition: reads the record and turns this loop away where it names
    /// another host.
    fn taken(&mut self, table: &mut X, key: &str) -> Hold {
        let read = table.get(key).ok().flatten();
        let record = read.and_then(|item| ActingLoop::decode(&item.value).ok());
        match record {
            Some(record) => {
                self.standing = Standing::Away(record.holder);
                Hold::Overtaken(away(self.zone, record.holder))
            }
            None => {
                self.standing = Standing::Unread;
                Hold::Overtaken("the next round reads the record first".to_owned())
            }
        }
    }
}

fn away(zone: Zone, holder: Host) -> String {
    format!(
        "host {}'s loop holds zone {} by the record acting#{}, so this loop carries nothing out until its next \
         start, and a start takes the zone over only in its first round and only by `takes_over` of `lab_acts` \
         naming host {}",
        holder.get(),
        zone.0,
        zone.0,
        holder.get()
    )
}

enum Unwritten {
    /// The write's condition did not hold: the record is at another version than the write expected.
    Lost,
    /// Every other end, in words: a reply that did not come, a refusal and a call that was not sent.
    Unanswered(String),
}

fn written(reply: Result<Version, Fault>) -> Result<Version, Unwritten> {
    match reply {
        Ok(version) => Ok(version),
        Err(Fault::Error(code)) => match classify(&code) {
            Outcome::NotCommitted(Refusal::Condition) => Err(Unwritten::Lost),
            outcome => Err(Unwritten::Unanswered(format!("{outcome:?}"))),
        },
        Err(fault) => Err(Unwritten::Unanswered(format!("{fault:?}"))),
    }
}
