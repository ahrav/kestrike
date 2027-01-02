//! The record of one attempt of `replace`, and the one table that lets an act of it happen.
//!
//! WHOLE-RECORD: a record is a head, the line `head <SHA-256 of the head's text>`, and one line for each act begun,
//! each act ended and each later ruling. [`Record::read`] takes it only whole: one that is cut short, whose head has
//! another digest, or that holds a line out of the one legal order is no record and lets nothing act.
//!
//! ONE-TABLE: [`row`] gives each pair of a recorded [`Mark`] and a read [`Stands`] one [`Row`]. Every pair that it
//! does not name changes nothing, and so does every read that failed: no row that acts takes an `Unread`.
//!
//! RULED-OUT: no row starts a build that was ruled out or puts one in place.
//!
//! ONE-START: no row makes a start behind `begun start` or `begun restart`, since that start may have been made.

use std::path::PathBuf;

use kestrike_aws::sha256_hex;
use serde::{Deserialize, Serialize};

/// The places of the executable, the configuration and the unit file in each array of an attempt.
pub const BUILD: usize = 0;
pub const CONFIG: usize = 1;
pub const UNIT: usize = 2;

/// The acts of an order, in their order. `Restart` starts the outgoing build again and stands outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Act {
    Stop,
    Rename,
    Install,
    Unit,
    Reload,
    Start,
    Restart,
}

impl Act {
    pub const ALL: [Self; 7] = {
        use Act::*;
        [Stop, Rename, Install, Unit, Reload, Start, Restart]
    };
}

/// The word by which a record and a line name `named`, as an act, a [`Side`] or a [`Run`].
pub fn term(named: impl std::fmt::Debug) -> String {
    format!("{named:?}").to_lowercase()
}

/// What a record's last line on an act says. `Begun` holds whether the act was begun a second time with no end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Head,
    Begun(Act, bool),
    Ended(Act),
}

impl Mark {
    /// The mark behind one more line, `begun <act>` or `ended <act>`, or none where no order writes that line here.
    fn then(self, begun: bool, act: Act) -> Option<Self> {
        use Act::*;
        let next = |was: Act| was < Start && was as usize + 1 == act as usize;
        let legal = match (self, begun) {
            (Self::Begun(was, _), false) => return (was == act).then_some(Self::Ended(act)),
            (Self::Begun(was, again), true) if was == act => {
                return (!again && act < Start).then_some(Self::Begun(act, true));
            }
            (Self::Head, true) => act == Stop,
            (Self::Begun(Stop | Rename, _) | Self::Ended(Stop), true) if act == Restart => true,
            (Self::Begun(was, _), true) => was != Reload && next(was),
            (Self::Ended(was), true) => next(was),
            (_, false) => false,
        };
        legal.then_some(Self::Begun(act, false))
    }
}

/// One file as an attempt knows it: the SHA-256 of its bytes and its permission bits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub sha256: String,
    pub mode: u32,
}

/// A build that was ruled out, by its digest, and the entry that rules it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruling {
    pub sha256: String,
    pub by: String,
}

/// What an attempt states once, behind its preparation and ahead of its first act.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    /// The form of the record, [`FORM`].
    pub replace: u32,
    pub way_back: bool,
    /// The files that come in and the files they replace, at [`BUILD`], [`CONFIG`] and [`UNIT`].
    pub incoming: [Known; 3],
    pub outgoing: [Known; 3],
    pub paths: [PathBuf; 3],
    pub candidate: PathBuf,
    /// The unit ahead of the stop: `up`, `waiting` or `down`.
    pub unit: Run,
    pub invocation: String,
    pub verdict: i32,
    pub ruled_out: Option<Ruling>,
}

pub const FORM: u32 = 1;
const HEAD: &str = "\nhead ";

/// A record that was read whole, or written by this process (WHOLE-RECORD).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub head: Head,
    pub mark: Mark,
    pub rulings: Vec<Ruling>,
    /// The last line on an act, with its time, or `head`.
    pub last: String,
}

impl Record {
    pub fn new(head: Head) -> Self {
        Self {
            mark: Mark::Head,
            rulings: head.ruled_out.iter().cloned().collect(),
            last: "head".to_owned(),
            head,
        }
    }

    /// The text of the head with its digest's line behind it.
    pub fn opening(&self) -> String {
        let head = serde_json::to_string_pretty(&self.head).expect("a head is text and numbers");
        format!("{head}{HEAD}{}\n", sha256_hex(head.as_bytes()))
    }

    pub fn read(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
        let (head, rest) = text.split_once(HEAD)?;
        let mut lines = rest.split('\n');
        let whole = lines.next()? == sha256_hex(head.as_bytes());
        let head: Head = serde_json::from_str(head).ok()?;
        let mut record = (whole && head.replace == FORM).then(|| Self::new(head))?;
        for line in lines {
            record.take(line)?;
        }
        Some(record)
    }

    /// Takes one more line of the record, or none where it is no line that may stand here.
    pub fn take(&mut self, line: &str) -> Option<()> {
        let (step, rest) = line.split_once(' ')?;
        let (name, last) = rest.split_once(' ')?;
        if step == "ruled-out" {
            let (sha256, by) = (name.to_owned(), last.strip_prefix("by ")?.to_owned());
            self.rulings.push(Ruling { sha256, by });
            return Some(());
        }
        let act = Act::ALL.into_iter().find(|act| term(act) == name)?;
        last.parse::<u64>().ok()?;
        self.mark = match step {
            "begun" => self.mark.then(true, act)?,
            "ended" => self.mark.then(false, act)?,
            _ => return None,
        };
        self.last = line.to_owned();
        Some(())
    }

    fn ruled(&self, files: &[Known; 3]) -> bool {
        let build = &files[BUILD].sha256;
        self.rulings.iter().any(|ruling| ruling.sha256 == *build)
    }
}

/// Which file stands at a path: the one that comes in, the one it replaces, one that is both, or another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    In,
    Out,
    Both,
    Other,
    Unread,
}

/// The unit's state: a run, a run that waits for its automatic restart, none, or a job or a state between two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Run {
    Up,
    Waiting,
    Down,
    Between,
    Unread,
}

/// What one read of the host found, in the terms of one attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stands {
    /// What stands at the three paths.
    pub sides: [Side; 3],
    /// Whether the service manager holds the order's command loaded for the unit, and whether under `LimitCORE=1`.
    pub commanded: bool,
    pub limited: bool,
    pub run: Run,
    /// Whether the unit's `InvocationID` is the one that the head holds.
    pub same: bool,
    /// Whether the attempt's own executable, configuration and unit file are the ones of the head.
    pub sound: [bool; 3],
    /// Whether the wall clock stands two whole seconds above the configuration's change.
    pub settled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Act(Act),
    /// The incoming files stand, and the unit runs since this attempt's start.
    Ended,
    /// Nothing was renamed, and the unit runs on the outgoing files. The cause keeps the order from going on.
    Returned(&'static str),
    /// Nothing is changed, for this cause, and the escalation owner has the next word.
    Nothing(&'static str),
}

pub fn row(record: &Record, stands: &Stands) -> Row {
    use self::{Act::*, Mark::*, Run::*, Side::*};
    let (mark, before) = (record.mark, record.head.unit);
    let incoming = record.ruled(&record.head.incoming);
    let outgoing = record.ruled(&record.head.outgoing);
    let [build, config, unit] = stands.sides;
    let (untouched, placed) = (matches!(unit, Out | Both), matches!(unit, In | Both));
    let act = match (mark, (config, build), (stands.run, stands.same)) {
        (Head | Begun(Stop, _), (Out, Out | Both), (Up | Waiting, true)) if untouched => Stop,
        (Head, (Out, Out | Both), (Down, true)) if untouched && before == Down => Stop,
        (Begun(Stop | Rename, _) | Ended(Stop), (Out, Out | Both), (Down, true)) if untouched => {
            Rename
        }
        (Begun(Rename | Install, _) | Ended(Rename), (In, Out | Both), (Down, true))
            if untouched =>
        {
            Install
        }
        (Begun(Install, _) | Ended(Install), (In, In | Both), (Down, true)) if untouched => Unit,
        (Begun(Unit, _), (In, In | Both), (Down, true)) if unit == Out => Unit,
        (Begun(Unit | Reload, _) | Ended(Unit), (In, In | Both), (Down, true)) if placed => Reload,
        (Ended(Reload), (In, In | Both), (Down, true)) if placed => Start,
        (Begun(Start, _) | Ended(Start), (In, In | Both), (Up, false)) if placed && !incoming => {
            return Row::Ended;
        }
        (
            Head | Begun(Stop | Rename | Restart, _) | Ended(Stop | Restart),
            (Out, Out | Both),
            (Up, false),
        ) if untouched && !outgoing => return Row::Returned("the unit has another run"),
        (Begun(Start | Restart, _), ..) => {
            return Row::Nothing("the start may have been made, and no run of it is seen");
        }
        _ => return Row::Nothing("no row of the order's table holds what stands"),
    };
    // Each act needs the attempt's own files that it and the acts behind it put in place.
    let needed = match act {
        Stop | Rename => [BUILD, CONFIG, UNIT].as_slice(),
        Install => &[BUILD, UNIT],
        Unit => &[UNIT],
        _ => &[],
    };
    let cause = match act {
        _ if incoming => "the build that comes in was ruled out",
        _ if !stands.commanded => "the service manager holds another command for the unit",
        _ if needed.iter().any(|&at| !stands.sound[at]) => {
            "a file of the attempt is not the head's"
        }
        _ if mark == Begun(act, true) => "the act was begun twice and did not end",
        Start if !stands.limited => "the unit is not loaded with `LimitCORE=1`",
        Start if !stands.settled => "the clock is not two seconds above the configuration's change",
        _ => return Row::Act(act),
    };
    match act {
        Rename if before == Up && !outgoing && stands.commanded => Row::Act(Restart),
        Stop if stands.run == Up && !outgoing => Row::Returned(cause),
        _ => Row::Nothing(cause),
    }
}

#[cfg(test)]
#[path = "attempt_tests.rs"]
mod tests;
