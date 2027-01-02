//! A clean end removes the run's own reservation registration.

use std::fmt;
use std::time::{Duration, Instant};

use spdk_sys::spdk_nvme_reservation_type_SPDK_NVME_RESERVE_EXCLUSIVE_ACCESS_ALL_REGS as LAST_TYPE;

use super::SoakFailure;
use super::bound::{Leaving, park_act, parks_behind, startup_notice};
use crate::failover::evidence::Pair;
use crate::storage::device::connect::hold;
use crate::storage::{
    AttachFacts, BufferArena, Classification, CommandTable, CommandToken, CompletionSink,
    DeviceGeometry, DeviceRange, Disk, DmaRange, EngineBudget, LossWord, Native, Platform,
    QuiesceProgress, QuiesceStatus, Quiesced, RefusalReason, ReportError, ReservationCommand,
    ReservationLimits, SpdkDisk, SubmitRefusal, Terminal,
};

/// Only this module and its descendants can construct the token that authorizes one call to
/// [`SpdkDisk::unregister_own`].
pub(crate) struct OwnUnregister(());

pub(super) struct Releasing<'l, N: Native>(pub(super) SpdkDisk<'l, N>);

const UNSUPPORTED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::Unsupported,
    code: None,
};

// SAFETY: each call goes to the run's driver, which upholds the contract, or ends at a refusal ahead of the device.
unsafe impl<N: Native> Disk for Releasing<'_, N> {
    fn geometry(&self) -> DeviceGeometry {
        self.0.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(UNSUPPORTED)
    }

    unsafe fn submit_write(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(UNSUPPORTED)
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.0.reservation_limits()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.0.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let own = self.0.pair().map(|own| own.key);
        match command {
            // SAFETY: The caller's guarantees apply to the forwarded `Report` because `token`, `command`, and
            // `memory` are unchanged.
            ReservationCommand::Report { .. } => unsafe {
                self.0.submit_reservation(token, command, memory)
            },
            // SAFETY: The caller's guarantees cover `token` and `memory`.
            ReservationCommand::Register { new } if Some(new) == own => unsafe {
                self.0.unregister_own(token, memory, OwnUnregister(()))
            },
            _ => Err(UNSUPPORTED),
        }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.0.pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.0.drained()
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.0.quiesce()
    }

    fn service(&mut self) {
        self.0.service();
    }

    fn ring(&mut self) -> u32 {
        self.0.ring()
    }

    fn lost(&self) -> bool {
        self.0.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.0.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.0.attach_facts()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OwnRow {
    own_key: bool,
    holds: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    rtype: u8,
    holders: usize,
    own_host: Option<OwnRow>,
}

const EXCLUSIVE_ACCESS: u8 = 2;

impl Shown {
    const HELD: Self = Self {
        rtype: EXCLUSIVE_ACCESS,
        holders: 1,
        own_host: Some(OwnRow {
            own_key: true,
            holds: true,
        }),
    };

    fn read(bytes: &[u8], own: Pair) -> Option<Self> {
        let header = bytes.get(..64)?;
        let count = usize::from(u16::from_le_bytes([header[5], header[6]]));
        let (rows, rest) = bytes.get(64..64 + count * 64)?.as_chunks::<64>();
        let mut own_rows = rows.iter().filter(|row| row[16..32] == own.exhid.bytes());
        let row = own_rows.next();
        if !rest.is_empty() || own_rows.next().is_some() || u32::from(header[4]) > LAST_TYPE {
            return None;
        }
        let key = own.key.encode().to_le_bytes();
        let holds = |row: &[u8; 64]| row[2] & 1 != 0;
        Some(Self {
            rtype: header[4],
            holders: rows.iter().filter(|row| holds(row)).count(),
            own_host: row.map(|row| OwnRow {
                own_key: row[8..16] == key,
                holds: holds(row),
            }),
        })
    }
}

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let own = match self.own_host {
            None => "no registration of this host ID",
            Some(OwnRow { own_key: false, .. }) => "this host ID under another key",
            Some(OwnRow { holds: false, .. }) => "this registration without the reservation",
            Some(OwnRow { holds: true, .. }) => "this registration holding the reservation",
        };
        write!(f, "reservation type {} and {own}", self.rtype)?;
        match self.holders {
            0 | 1 => Ok(()),
            holders => write!(f, ", with {holders} rows marked as holders"),
        }
    }
}

enum Kept {
    Unsent(String),
    Unshown(String),
}

/// What the lines of a run's own failure take from the run on a shared reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// The pair whose registration may remain on the volume.
    Registration(Pair),
    /// The store that the volume refused is not known to hold the refusal's mark.
    Unmarked,
}

impl Left {
    pub(super) fn pair(self) -> Option<Pair> {
        match self {
            Self::Registration(own) => Some(own),
            Self::Unmarked => None,
        }
    }
}

/// The pair's host ID as 32 digits and its key as `0x` and 16 digits, the forms in which the soak names both.
pub(super) fn digits(own: Pair) -> (String, String) {
    let host = (own.exhid.bytes().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    (host, format!("{:#018x}", own.key.encode()))
}

fn named(own: Pair) -> String {
    let (host, key) = digits(own);
    format!("host ID {host} under key {key}")
}

pub(super) const STEPS: &str = "the steps of RB-bind-volume, \"What the run leaves on the volume\", come first, ahead of a further run and ahead of giving the volume away";

/// The line of a run on a shared reach that sent no unregister. The run can have ended ahead of its Register or with
/// that command unconfirmed, and another host can have taken the pair since, so the line says what may be.
pub(super) fn left_line(own: Pair) -> String {
    format!(
        "kestrike-soak: left on the volume: this run sent no unregister, so a registration for this pair may remain on the volume and may hold its reservation: {}",
        named(own)
    )
}

impl Kept {
    fn line(&self, own: Pair) -> String {
        let (head, why) = match self {
            Self::Unsent(why) => ("the run sent no unregister", why),
            Self::Unshown(why) => (
                "the run sent its unregister, and no Report shows its registration removed",
                why,
            ),
        };
        format!(
            "release: {head}: {why}. The run registered as {}; RB-bind-volume, \"What the run leaves on the volume\", states the steps",
            named(own)
        )
    }
}

struct Release<'a, 'l, N: Native> {
    table: CommandTable<'a, Releasing<'l, N>>,
    own: Pair,
    limits: ReservationLimits,
    ordinal: u64,
}

impl<'l, N: Native> Release<'_, 'l, N> {
    fn submit(&mut self, command: ReservationCommand) -> Result<CommandToken, String> {
        let ordinal = self.ordinal;
        self.ordinal += 1;
        self.table
            .submit_reservation(command, ordinal)
            .map_err(|refusal| format!("was refused at its submit: {refusal:?}"))
    }

    fn answered(&mut self, token: CommandToken, command: ReservationCommand) -> Result<(), String> {
        let timeout = if command.is_report() {
            self.limits.report_timeout()
        } else {
            self.limits.preempt_timeout()
        };
        let requested = command.len(self.limits);
        let sent = Instant::now();
        let mut out = Vec::with_capacity(usize::from(self.table.report().depth));
        loop {
            self.table.poll(&mut out);
            let ended = out.drain(..).find(|terminal| terminal.token() == token);
            let unanswered = if self.table.recorded_loss() {
                "met a device loss".to_owned()
            } else if let Some(terminal) = ended {
                return match terminal {
                    Terminal::Reservation {
                        status: Some(status),
                        report_error: None,
                        ..
                    } if status.classify(requested) == Classification::Success => Ok(()),
                    Terminal::Reservation {
                        status,
                        report_error,
                        ..
                    } => Err(format!(
                        "ended with status {status:?} and the Report check {report_error:?}"
                    )),
                    _ => Err("ended as a medium command".to_owned()),
                };
            } else if sent.elapsed() > Duration::from_micros(timeout) {
                format!("had no answer within {timeout} us")
            } else {
                continue;
            };
            self.table.timeout_report(token);
            self.table.close();
            return Err(unanswered);
        }
    }

    fn report(&mut self) -> Result<Shown, String> {
        let command = ReservationCommand::Report { not_before: 0 };
        let token = self.submit(command)?;
        self.answered(token, command)?;
        let bytes = (self.table.reservation_report(token))
            .ok_or("gave no bytes that passed the driver's check")?;
        Shown::read(bytes, self.own).ok_or_else(|| "did not read as an Extended Report".to_owned())
    }

    fn run(&mut self) -> Result<(), Kept> {
        const AHEAD: &str = "the Report ahead of the unregister";
        const BEHIND: &str = "the Report behind the unregister";
        let ahead = (self.report()).map_err(|why| Kept::Unsent(format!("{AHEAD} {why}")))?;
        if ahead != Shown::HELD {
            return Err(Kept::Unsent(format!("{AHEAD} shows {ahead}")));
        }
        let unregister = ReservationCommand::Register { new: self.own.key };
        let token = (self.submit(unregister))
            .map_err(|why| Kept::Unsent(format!("the unregister {why}")))?;
        self.answered(token, unregister)
            .map_err(|why| Kept::Unshown(format!("the unregister {why}")))?;
        let behind = (self.report()).map_err(|why| Kept::Unshown(format!("{BEHIND} {why}")))?;
        match behind.own_host {
            None => Ok(()),
            Some(_) => Err(Kept::Unshown(format!("{BEHIND} shows {behind}"))),
        }
    }

    fn into_driver(self, patience: Duration) -> SpdkDisk<'l, N> {
        let mut table = self.table;
        let report = table.report();
        if report.pending + report.abandoned > 0 {
            let stopping = Instant::now();
            let mut out = Vec::with_capacity(usize::from(report.depth));
            while !matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_)) {
                out.clear();
                if stopping.elapsed() > patience {
                    hold("the release's table stayed unquiesced");
                }
            }
        }
        match table.release_idle() {
            Ok(Releasing(disk)) => disk,
            Err(_) => hold("the release's quiesced table still owned a command"),
        }
    }
}

/// The caller must hold the state directory's owner lock throughout [`released`]. A run on a shared reach leaves its
/// pair in `receipt` where its act is a further run or where its receipt failed: it sent no unregister.
pub(super) fn released<'l, N: Native, P: Platform>(
    receipt: &mut impl Leaving,
    failure: Option<SoakFailure>,
    proof: Quiesced,
    disk: SpdkDisk<'l, N>,
    arena: &BufferArena<P>,
    depth: u16,
    patience: Duration,
) -> (Result<Option<SoakFailure>, String>, SpdkDisk<'l, N>) {
    let (Some(limits), Some(own)) = (disk.reservation_limits(), disk.pair()) else {
        return (Ok(failure), disk);
    };
    if let Some(failure) = failure {
        if failure.reruns() || matches!(failure, SoakFailure::Receipt { .. }) {
            receipt.left(Left::Registration(own));
            // The final stop call is still ahead, so this line has the short bound: no reader that stopped holds that
            // call back. The failure's own lines say it again behind that call, where the call neither fails nor parks.
            startup_notice(match failure.reruns() {
                true => format!("{}; {STEPS}", left_line(own)),
                false => left_line(own),
            });
        }
        return (Ok(Some(failure)), disk);
    }
    if proof != Quiesced::AllReturned {
        let stopped = "the run's close stopped the controller with a command outstanding";
        return (Err(Kept::Unsent(stopped.to_owned()).line(own)), disk);
    }
    let mut budget = EngineBudget::new(1 << 24);
    let table = match CommandTable::new(Releasing(disk), arena, depth, &mut budget) {
        Ok(table) => table,
        Err((error, Releasing(disk))) => {
            let unbuilt = format!("the command table of the release refused: {error:?}");
            return (Err(Kept::Unsent(unbuilt).line(own)), disk);
        }
    };
    let mut release = Release {
        table,
        own,
        limits,
        ordinal: 0,
    };
    let outcome = (release.run().map(|()| None)).map_err(|kept| kept.line(own));
    parks_behind(&outcome, true, park_act(arena));
    (outcome, release.into_driver(patience))
}
