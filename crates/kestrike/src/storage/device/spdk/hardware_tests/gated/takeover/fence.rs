//! The fence record, `cell-fence.<ordinal>`: the reservation commands of a tenure's open as its driver carried them,
//! what each Report listed, and the rule by which a takeover's successor is a result.

use serde::{Deserialize, Serialize};

use super::super::super::cell::tools::hex;
use super::super::owner::limits;
use super::super::successor::{Report, Row};
use super::records::{Answer, Of, Raw};
use crate::failover::evidence::Pair;
use crate::failover::identity::Key;
use crate::storage::ReservationCommand;

/// The reservation commands that the driver took ahead of the tenure's first gate pass and those whose submit unwound,
/// in their order, the count of the Reports read behind that pass, and the first of those that did not show the own pair
/// alone holding. Both members of the serving Reports stop at the ask that the record answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Fence {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) commands: Vec<Command>,
    pub(super) serving: u64,
    pub(super) lost: Option<Lost>,
}

/// One reservation command. `current` and `next` are the two keys of its payload, null where the command takes none:
/// `next` is the key a register lays, and the key a preempt names. `status` is null until the command's terminal, and
/// `report` holds what a Report that succeeded listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Command {
    pub(super) kind: Kind,
    pub(super) issuer: Issuer,
    pub(super) current: Option<u64>,
    pub(super) next: Option<u64>,
    pub(super) status: Option<Raw>,
    pub(super) report: Option<Report>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Kind {
    Report,
    Register,
    Acquire,
    /// A Preempt-and-Abort, which asks the device to end the named registration's commands with it.
    PreemptAndAbort,
    /// A Preempt of an ended attach's registration, which holds nothing.
    PreemptEnded,
}

/// A reservation pair as a record states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Issuer {
    pub(super) host_id: String,
    pub(super) key: u64,
}

impl From<Pair> for Issuer {
    fn from(pair: Pair) -> Self {
        Self {
            host_id: hex(&pair.exhid.bytes()),
            key: pair.key.encode(),
        }
    }
}

/// The first Report behind the gate pass that did not show the own pair alone holding, with the clock's reading there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Lost {
    pub(super) at_us: Option<u64>,
    pub(super) report: Report,
}

/// What the disk has noted of its tenure's fence so far. `awaited` holds the place in `commands` of each Report of the
/// open whose bytes have not come, under the address of the buffer it was submitted over: the bytes come with no token,
/// and a pick can bring the terminals of two Reports ahead of the bytes of either. No address is read through. `gone` is
/// the first Report behind the gate pass that listed no registration of the own pair, which can come behind `lost`.
#[derive(Default)]
pub(super) struct Noted {
    commands: Vec<Command>,
    awaited: Vec<(usize, usize)>,
    serving: u64,
    lost: Option<Lost>,
    pub(super) gone: Option<Lost>,
}

impl Noted {
    /// `reused` drops the Report that awaits bytes at `buffer`, which another command is about to take.
    pub(super) fn reused(&mut self, buffer: usize) {
        self.awaited.retain(|(at, _)| *at != buffer);
    }

    /// `issued` notes a command ahead of the gate pass that goes to the driver over the buffer at `buffer`, and returns
    /// its place. The note stands ahead of the submit, which can unwind behind the driver's take.
    pub(super) fn issued(
        &mut self,
        command: ReservationCommand,
        own: &Issuer,
        buffer: usize,
    ) -> usize {
        let (at, command) = (self.commands.len(), Command::of(command, own));
        if command.kind == Kind::Report {
            self.awaited.push((buffer, at));
        }
        self.commands.push(command);
        at
    }

    /// `refused` takes back the last command issued, which the driver did not take.
    pub(super) fn refused(&mut self) {
        self.commands.pop();
        self.awaited.retain(|(_, at)| *at < self.commands.len());
    }

    pub(super) fn ended(&mut self, at: usize, status: Raw) {
        self.commands[at].status = Some(status);
    }

    /// `opened` gives what a Report listed to the command of the open that was submitted over `buffer`, and returns
    /// whether one was. Bytes that do not read take that place too and leave the command with no listing.
    pub(super) fn opened(&mut self, buffer: usize, report: Option<&Report>) -> bool {
        let Some(found) = self.awaited.iter().position(|(at, _)| *at == buffer) else {
            return false;
        };
        let (_, at) = self.awaited.swap_remove(found);
        self.commands[at].report = report.cloned();
        true
    }

    /// `served` counts a Report behind the gate pass. `clock` is read for the first that ends the own pair's hold, and for
    /// each later such one up to the first that lists no registration of the own pair. One that does not read, or that is
    /// no listing under the owner's limits, is counted and is no loss. A listing that repeats the own host or a key is a
    /// loss: it does not show the own pair alone holding.
    pub(super) fn served(
        &mut self,
        report: Option<Report>,
        own: &Issuer,
        clock: impl FnOnce() -> Option<u64>,
    ) {
        self.serving += 1;
        let lost = |report: &Report| report.listing() && !report.held_by(own);
        let Some(report) = report.filter(|report| self.gone.is_none() && lost(report)) else {
            return;
        };
        let gone = report.lists_none_of(own);
        let lost = Lost {
            at_us: clock(),
            report,
        };
        if gone {
            self.gone = Some(lost.clone());
        }
        self.lost.get_or_insert(lost);
    }

    pub(super) fn fence(&self, of: Of) -> Fence {
        Fence {
            of,
            commands: self.commands.clone(),
            serving: self.serving,
            lost: self.lost.clone(),
        }
    }
}

impl Answer for Fence {
    const KIND: &'static str = "fence";
    const TAG: &'static str = "SUCCESSOR";

    fn of(&self) -> &Of {
        &self.of
    }
}

/// The reservation's type Exclusive Access.
const EXCLUSIVE: u8 = 2;

impl Command {
    pub(super) fn of(command: ReservationCommand, issuer: &Issuer) -> Self {
        let mut payload = [0; 16];
        command.encode(&mut payload);
        let key = |at: usize| {
            let key = u64::from_le_bytes(std::array::from_fn(|byte| payload[at + byte]));
            Some(key).filter(|&key| key != 0)
        };
        Self {
            kind: match command {
                ReservationCommand::Report { .. } => Kind::Report,
                ReservationCommand::Register { .. } => Kind::Register,
                ReservationCommand::Acquire { .. } => Kind::Acquire,
                ReservationCommand::PreemptAndAbort(_) | ReservationCommand::PreemptLineage(_) => {
                    Kind::PreemptAndAbort
                }
                ReservationCommand::PreemptEnded(_) => Kind::PreemptEnded,
            },
            issuer: issuer.clone(),
            current: key(0),
            next: key(8),
            status: None,
            report: None,
        }
    }

    fn granted(&self) -> bool {
        self.status.is_some_and(Raw::granted)
    }

    /// Whether the record shows that the command changed nothing: the device answered it with a failure, or the driver did
    /// not send it. A command with no terminal may have been granted, and so may one with a kernel's result, which is no
    /// answer to a reservation command.
    fn refused(&self) -> bool {
        let answered = matches!(self.status, Some(Raw::Nvme(_) | Raw::Unsent));
        answered && !self.granted()
    }

    /// Whether the command is a Preempt-and-Abort of `own` under its own key that names the key of `named`. A restart's
    /// names its own.
    fn preempts(&self, own: &Issuer, named: &Issuer) -> bool {
        let keyed = (self.current, self.next) == (Some(own.key), Some(named.key));
        self.kind == Kind::PreemptAndAbort && self.issuer == *own && keyed
    }

    /// Whether the command is a Register of `own` that laid its key, in the one shape that a Register is encoded in: with no
    /// current key. The disk notes a listing for a Report alone, so a Register that states one proves nothing.
    fn registers(&self, own: &Issuer) -> bool {
        let laid = self.issuer == *own && (self.current, self.next) == (None, Some(own.key));
        self.kind == Kind::Register && laid && self.granted() && self.report.is_none()
    }
}

impl Report {
    /// Whether the table is a listing under the owner's limits: no more rows than they take, each under a key that
    /// [`Key::decode`] takes and a host identifier that is not zero, in the rendering that the disk gives one. The cache's
    /// parser refuses a table that is none.
    /// The driver's own check, whose bytes the disk notes ahead of its answer, refuses one of too many rows as well and
    /// reads the rows of the own host alone, so it passes another host's row under a key that does not decode. The two
    /// refuse some listings too: the driver's check one that repeats the own host, and the parser one that repeats a
    /// key under another host. [`Report::held_by`] refuses each of these with the own pair in it.
    fn listing(&self) -> bool {
        let digit = |digit: u8| matches!(digit, b'0'..=b'9' | b'a'..=b'f');
        let hosted = |host: &str| {
            host.len() == 32 && host.bytes().all(digit) && host.bytes().any(|digit| digit != b'0')
        };
        let named = |row: &Row| Key::decode(row.key).is_ok() && hosted(&row.host_id);
        let bound = limits().map_or(0, |limits| limits.registrants() as usize);
        self.rows.len() <= bound && self.rows.iter().all(named)
    }

    /// Whether `issuer` alone holds the reservation, which is of the type Exclusive Access, by a listing
    /// ([`Report::listing`]). One row names the issuer's host or its key, that row names both and holds, and no other row
    /// holds. A registrant that holds nothing passes.
    pub(super) fn held_by(&self, issuer: &Issuer) -> bool {
        let (host, key) = (&issuer.host_id, issuer.key);
        let named = |row: &&Row| row.holder || row.host_id == *host || row.key == key;
        let own = |row: &Row| row.holder && row.host_id == *host && row.key == key;
        let mut named = self.rows.iter().filter(named);
        let alone = named.next().is_some_and(own) && named.next().is_none();
        self.listing() && self.reservation == EXCLUSIVE && alone
    }

    /// Whether the table is a listing in which one registrant holds, under a reservation of the type Exclusive Access.
    pub(super) fn held(&self) -> bool {
        let holders = self.rows.iter().filter(|row| row.holder).count();
        self.listing() && self.reservation == EXCLUSIVE && holders == 1
    }

    /// Whether the table shows `issuer` with no registration: a listing with no row of its host and none under its key. It
    /// is one that the cache's parser takes: of the type Exclusive Access or of none, with no key under two hosts. The
    /// parser calls another table no observation, so its missing row is none either.
    pub(super) fn lists_none_of(&self, issuer: &Issuer) -> bool {
        let named = |row: &Row| row.host_id == issuer.host_id || row.key == issuer.key;
        let shares = |row: &Row, other: &Row| row.key == other.key && row.host_id != other.host_id;
        let shared = |row: &Row| self.rows.iter().any(|other| shares(row, other));
        self.listing()
            && matches!(self.reservation, 0 | EXCLUSIVE)
            && !self.rows.iter().any(|row| named(row) || shared(row))
    }
}

/// The place of the last Report of `commands` and what it listed, where it is one of `own` that shows `holder` alone
/// holding.
fn last_shows<'c>(
    commands: &'c [Command],
    own: &Issuer,
    holder: &Issuer,
) -> Option<(usize, &'c Report)> {
    let at = (commands.iter()).rposition(|command| command.kind == Kind::Report)?;
    let last = &commands[at];
    let read = last.issuer == *own && last.granted();
    let report = last.report.as_ref();
    let report = report.filter(|report| read && report.held_by(holder))?;
    Some((at, report))
}

impl Fence {
    /// Whether a Preempt-and-Abort of the fence names another key than its issuer's own, as that of a second host does. A
    /// restart's names its own.
    pub(super) fn displaces(&self) -> bool {
        let other = |command: &Command| command.next.is_some() && command.next != command.current;
        let mut preempts =
            (self.commands.iter()).filter(|command| command.kind == Kind::PreemptAndAbort);
        preempts.any(other)
    }

    /// `preempted` holds the fence to what a restart's takeover needs: a Preempt-and-Abort of `own` that names its own
    /// key and succeeded, with the last Report ahead of it and the last Report behind it each showing `own` alone
    /// holding. A restart builds its preempt from such a Report. `own` is the pair that the serving host issues its
    /// commands as and comes from outside the record. The rule reads the last such preempt and no command behind it but
    /// the last Report.
    ///
    /// # Errors
    ///
    /// What the fence lacks of these, and the first of its commands that did not succeed, by its place, its kind
    /// and its status.
    pub(super) fn preempted(&self, own: Pair) -> Result<(), String> {
        let own = Issuer::from(own);
        let lacks = [
            "Preempt-and-Abort that names the own key and succeeded",
            "Report ahead of its Preempt-and-Abort that shows the own pair alone holding",
        ];
        self.between(&own, &own, lacks).map(drop)
    }

    /// `took` holds the fence to what a takeover from a former that serves needs, on the second host: a
    /// Preempt-and-Abort of `own` that names the key of `former` and succeeded, the last Report ahead of it showing
    /// `former` alone holding, and the last Report behind it showing `own` alone holding with no registration of `former`
    /// left. So the preempted key was a live registrant's, and that registrant's loss is on record. `own` was registered at
    /// the preempt: the Report ahead of it lists that pair, or a Register between the two laid its key. The device grants
    /// a preempt to a registrant alone. Each other command between the two Reports that can change the reservation was
    /// refused ([`Command::refused`]): behind one that was granted, or that may have been, the hold and the loss that they
    /// show would not be this preempt's. Both pairs come from outside
    /// the record.
    ///
    /// # Errors
    ///
    /// As [`preempted`](Self::preempted), and the other command by its kind and its status.
    pub(super) fn took(&self, own: Pair, former: &Issuer) -> Result<(), String> {
        let own = Issuer::from(own);
        let lacks = [
            "Preempt-and-Abort that names the former's key and succeeded",
            "Report ahead of its Preempt-and-Abort that shows the former's pair alone holding",
        ];
        let (ahead, behind, last) = self.between(&own, former, lacks)?;
        let listed = |row: &Row| row.host_id == own.host_id && row.key == own.key;
        let registered = match ahead {
            [first, rest @ ..] => {
                let rows = first.report.iter().flat_map(|report| &report.rows);
                rows.into_iter().any(listed) || rest.iter().any(|command| command.registers(&own))
            }
            [] => false,
        };
        if !registered {
            return Err(self.lacks("registration of the own pair ahead of its Preempt-and-Abort"));
        }
        let changes = |command: &&Command| {
            command.kind != Kind::Report && !command.refused() && !command.registers(&own)
        };
        if let Some(other) = ahead.iter().chain(behind).find(changes) {
            let ended = match other.granted() {
                true => "a granted",
                false => "an unanswered",
            };
            return Err(format!(
                "the fence of start {} holds {ended} {:?} beside its Preempt-and-Abort between the two Reports",
                self.of.ordinal, other.kind
            ));
        }
        match last.lists_none_of(former) {
            true => Ok(()),
            false => Err(self.lacks("last Report with no registration of the former")),
        }
    }

    /// `between` finds the last Preempt-and-Abort of `own` that names the key of `named` and succeeded. It returns the
    /// commands ahead of that one from the last Report on, which shows `named` alone holding, those behind it up to the
    /// last Report, and what that one listed: `own` alone holding. `lacks` words the first two of these three for the
    /// reason.
    fn between(
        &self,
        own: &Issuer,
        named: &Issuer,
        [preempt, ahead]: [&str; 2],
    ) -> Result<(&[Command], &[Command], &Report), String> {
        let preempts = |command: &Command| command.granted() && command.preempts(own, named);
        let at = self.commands.iter().rposition(preempts);
        let at = at.ok_or_else(|| self.lacks(preempt))?;
        let (from, _) =
            last_shows(&self.commands[..at], own, named).ok_or_else(|| self.lacks(ahead))?;
        let behind = &self.commands[at + 1..];
        let (to, last) = last_shows(behind, own, own)
            .ok_or_else(|| self.lacks("last Report that shows the own pair alone holding"))?;
        Ok((&self.commands[from..at], &behind[..to], last))
    }

    fn lacks(&self, what: &str) -> String {
        let refused = self.commands.iter().position(|command| !command.granted());
        let named = refused.map(|at| {
            let Command { kind, status, .. } = &self.commands[at];
            let status = status.map_or("no terminal".to_owned(), |status| format!("{status:?}"));
            format!(": its command {}, {kind:?}, ended with {status}", at + 1)
        });
        format!(
            "the fence of start {} holds no {what}{}",
            self.of.ordinal,
            named.unwrap_or_default()
        )
    }
}
