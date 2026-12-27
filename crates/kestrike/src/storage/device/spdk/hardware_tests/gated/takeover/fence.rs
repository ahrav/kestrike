//! The fence record, `cell-fence.<ordinal>`: the reservation commands of a tenure's open as its driver carried them,
//! what each Report listed, and the rule by which a takeover's successor is a result.

use serde::{Deserialize, Serialize};

use super::super::super::cell::tools::hex;
use super::super::successor::{Report, Row};
use super::records::{Act, Answer, Of, Raw};
use crate::failover::evidence::Pair;
use crate::storage::ReservationCommand;

/// The reservation commands that the driver took ahead of the tenure's first gate pass, in their order, the count of
/// the Reports read behind that pass, and the first of those that did not show the own pair alone holding.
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
    /// A Preempt-and-Abort, which ends the named registration's commands with it.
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

/// What the disk has noted of its tenure's fence so far.
#[derive(Default)]
pub(super) struct Noted {
    commands: Vec<Command>,
    serving: u64,
    lost: Option<Lost>,
}

impl Noted {
    /// `issued` notes a command that the driver took ahead of the gate pass, and returns its place.
    pub(super) fn issued(&mut self, command: ReservationCommand, own: &Issuer) -> usize {
        self.commands.push(Command::of(command, own));
        self.commands.len() - 1
    }

    pub(super) fn ended(&mut self, at: usize, status: Raw) {
        self.commands[at].status = Some(status);
    }

    /// `opened` gives what a Report of the open listed to the last one that has a terminal and lists nothing yet.
    pub(super) fn opened(&mut self, report: Option<Report>) {
        let read = |command: &&mut Command| {
            command.kind == Kind::Report && command.status.is_some() && command.report.is_none()
        };
        if let Some(command) = self.commands.iter_mut().rfind(read) {
            command.report = report;
        }
    }

    /// `served` counts a Report behind the gate pass. `clock` is read for the first that ends the own pair's hold.
    pub(super) fn served(
        &mut self,
        report: Option<Report>,
        own: &Issuer,
        clock: fn() -> Option<u64>,
    ) {
        self.serving += 1;
        let lost = report.filter(|report| self.lost.is_none() && !report.held_by(own));
        if let Some(report) = lost {
            let at_us = clock();
            self.lost = Some(Lost { at_us, report });
        }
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
    const ACT: Act = Act::Fence;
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

    /// Whether the command is a Preempt-and-Abort that names its issuer's own key, as a restart's is.
    fn preempts_itself(&self) -> bool {
        let own = Some(self.issuer.key);
        self.kind == Kind::PreemptAndAbort && (self.current, self.next) == (own, own)
    }
}

impl Report {
    /// Whether `issuer` alone holds the reservation, which is of the type Exclusive Access.
    pub(super) fn held_by(&self, issuer: &Issuer) -> bool {
        let mut holders = self.rows.iter().filter(|row| row.holder);
        let own = |row: &Row| row.key == issuer.key && row.host_id == issuer.host_id;
        self.reservation == EXCLUSIVE && holders.next().is_some_and(own) && holders.next().is_none()
    }
}

impl Fence {
    /// `preempted` holds the fence to what a restart's takeover needs: a Preempt-and-Abort that names the own key
    /// and succeeded, a Report ahead of it, and a last Report behind it that shows the issuer alone holding.
    ///
    /// # Errors
    ///
    /// What the fence lacks of these, and the first of its commands that did not succeed, by its place, its kind
    /// and its status.
    pub(super) fn preempted(&self) -> Result<(), String> {
        let read = |command: &&Command| command.granted() && command.report.is_some();
        let preempt = |command: &Command| command.granted() && command.preempts_itself();
        let Some(at) = self.commands.iter().rposition(preempt) else {
            return self.lacks("Preempt-and-Abort that names the own key and succeeded");
        };
        if self.commands[..at].iter().find(read).is_none() {
            return self.lacks("Report ahead of its Preempt-and-Abort");
        }
        let last = self.commands[at..].iter().rfind(read);
        let alone = |last: &Command| {
            let report = last.report.as_ref();
            report.is_some_and(|report| report.held_by(&last.issuer))
        };
        match last.is_some_and(alone) {
            true => Ok(()),
            false => self.lacks("last Report that shows the own pair alone holding"),
        }
    }

    fn lacks(&self, what: &str) -> Result<(), String> {
        let refused = self.commands.iter().position(|command| !command.granted());
        let named = refused.map(|at| {
            let Command { kind, status, .. } = &self.commands[at];
            let status = status.map_or("no terminal".to_owned(), |status| format!("{status:?}"));
            format!(": its command {}, {kind:?}, ended with {status}", at + 1)
        });
        Err(format!(
            "the fence of start {} holds no {what}{}",
            self.of.ordinal,
            named.unwrap_or_default()
        ))
    }
}
