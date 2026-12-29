//! One side's reservation commands through its command table, each run to its terminal or its deadline, and the
//! registrant table a Report shows, kept whole.

use serde_json::{Value, json};

use super::super::cell::tools::hex;
use super::pace::Pace;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Holding, Pair, Registrant, Report, ReservationType};
use crate::storage::{
    Classification, CommandTable, CommandToken, DeviceStatus, Disk, Fenced, ReportError,
    ReservationCommand, ReservationLimits, Terminal, parse_extended_report,
};

/// The nanoseconds one command may take, and the collection of a fenced writer's terminals.
pub(super) const STEP: u64 = 30_000_000_000;

/// A pair as every line of a record names it: its key as sixteen hex digits behind `0x`, and its host identifier
/// in hex.
pub(in super::super) fn named(pair: Pair) -> (String, String) {
    let key = format!("{:#018x}", pair.key.encode());
    (key, hex(&pair.exhid.bytes()))
}

/// One extended Report: its bytes as the device wrote them, with the generation in bytes 0 to 3 and the
/// persist-through-power-loss state in byte 9, and the registrants they list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct Table {
    pub(super) raw: Vec<u8>,
    pub(in super::super) registrants: Vec<Registrant>,
    rtype: ReservationType,
}

impl Table {
    /// The table `raw` shows under `limits`; `own` only fills the rows the parse has yet to write.
    ///
    /// # Errors
    ///
    /// The refusal of the Report's parse.
    pub(in super::super) fn parse(
        raw: &[u8],
        limits: ReservationLimits,
        own: Pair,
    ) -> Result<Self, ReportError> {
        let row = Registrant {
            cntlid: 0,
            pair: own,
            holder: false,
        };
        let mut registrants = vec![row; limits.registrants() as usize];
        let report = parse_extended_report(raw, limits, 0, &mut registrants)?;
        let (rtype, listed) = (report.rtype, report.entries.len());
        registrants.truncate(listed);
        Ok(Self {
            raw: raw[..64 + 64 * listed].to_vec(),
            registrants,
            rtype,
        })
    }

    fn report(&self) -> Report<'_> {
        Report {
            submitted_at: 0,
            rtype: self.rtype,
            regctl: self.registrants.len() as u32,
            entries: &self.registrants,
        }
    }

    /// Who holds the type-2 reservation.
    pub(super) fn holding(&self, bounds: &Bounds) -> Holding {
        self.report().holding(bounds)
    }

    pub(super) fn lists(&self, pair: Pair) -> bool {
        self.registrants.iter().any(|row| row.pair == pair)
    }

    /// The pairs the Report lists beside `own`.
    pub(super) fn others(&self, own: Pair) -> Vec<Pair> {
        let rows = self.registrants.iter().map(|row| row.pair);
        rows.filter(|pair| *pair != own).collect()
    }

    /// The Report as a record holds it: the step that took it, the time of its return, the generation, the
    /// persist-through-power-loss state, each registrant, and the bytes whole.
    pub(super) fn json(&self, step: &str, at: u64) -> Value {
        let row = |row: &Registrant| {
            let (key, host) = named(row.pair);
            json!({"cntlid": row.cntlid, "key": key, "host": host, "holder": row.holder})
        };
        json!({
            "step": step,
            "at": at,
            "generation": u32::from_le_bytes(*self.raw.first_chunk().expect("a header")),
            "ptpls": self.raw[9],
            "registrants": self.registrants.iter().map(row).collect::<Vec<_>>(),
            "raw": hex(&self.raw),
        })
    }

    /// The gate value for `own` where the Report shows `own` as the one holder, its host ID on one row and every
    /// other registrant holding nothing: the check that opens a side's medium.
    pub(in super::super) fn fenced(&self, own: Pair, bounds: &Bounds) -> Option<Fenced> {
        Fenced::restarted(&self.report(), own, &self.others(own), bounds).ok()
    }

    /// The preempt of `holder`'s key by `own`, resolved from this Report: `holder` is the one holder and every
    /// other registrant a pair this Report lists.
    ///
    /// # Errors
    ///
    /// The refusal of the resolution, as words.
    pub(super) fn preempt_of(
        &self,
        holder: Pair,
        own: Pair,
        bounds: &Bounds,
    ) -> Result<ReservationCommand, String> {
        let (listed, admitted) = (self.others(own), [holder]);
        crate::storage::LineagePreempt::resolve(&self.report(), &listed, &admitted, own, bounds)
            .map(ReservationCommand::PreemptLineage)
            .map_err(|refusal| format!("the preempt of the holder's key refused: {refusal:?}"))
    }

    /// The preempt of `own`'s key by `own`, resolved from this Report, which shows `own` as the one holder with
    /// its host identifier on one row: the Preempt-and-Abort that names the own key as both of its keys, the
    /// command the host's fencer sends at a same-host restart. The own key's form sends it as its fence.
    ///
    /// # Errors
    ///
    /// In words, where the Report shows another table.
    pub(super) fn own_fence(
        &self,
        own: Pair,
        bounds: &Bounds,
    ) -> Result<ReservationCommand, String> {
        crate::storage::SelfPreempt::from_report(&self.report(), bounds, own)
            .map(ReservationCommand::PreemptAndAbort)
            .ok_or_else(|| "the Report does not admit the preempt of the own key".to_owned())
    }
}

/// What a side runs its reservation commands with: its pair, the limits and bounds its Reports are read under,
/// its clock, and the ordinal of its next submission.
pub(super) struct Steps<'p> {
    pub(super) own: Pair,
    pub(super) limits: ReservationLimits,
    pub(super) bounds: Bounds,
    pub(super) pace: &'p dyn Pace,
    ordinal: u64,
}

impl<'p> Steps<'p> {
    pub(super) fn new(own: Pair, limits: ReservationLimits, pace: &'p dyn Pace) -> Self {
        Self {
            own,
            limits,
            bounds: crate::storage::gate_fixture::bounds_of(limits),
            pace,
            ordinal: 0,
        }
    }

    /// Submits `command` and polls `table` until its terminal, and returns its token and the status it ended
    /// with. The deadline bounds the wait and not the result: a terminal a poll returns is the step's result
    /// whenever it comes, and the step ends without one only at a poll that returned none behind [`STEP`].
    ///
    /// # Errors
    ///
    /// The errors of [`ended`](Self::ended).
    pub(super) fn run<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        command: ReservationCommand,
    ) -> Result<(CommandToken, DeviceStatus), String> {
        let ended = self.ended(table, command);
        ended.map(|(token, status, _)| (token, status))
    }

    /// [`run`](Self::run), with the refusal of the driver's own check of a Report's bytes where it refused them.
    /// A step runs on a table that holds no other command, so every terminal a step's polls return is its own.
    ///
    /// # Errors
    ///
    /// The step in words: a table that holds another command, with nothing submitted; a refused submit; a
    /// terminal of another command or of a proven stop; or no terminal within [`STEP`], which closes the table's
    /// admission with the command outstanding.
    fn ended<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        command: ReservationCommand,
    ) -> Result<(CommandToken, DeviceStatus, Option<ReportError>), String> {
        let held = table.report();
        if held.pending != 0 || held.abandoned != 0 {
            return Err(format!(
                "{command:?} met a table that holds another command"
            ));
        }
        let ordinal = self.ordinal;
        self.ordinal += 1;
        let token = table
            .submit_reservation(command, ordinal)
            .map_err(|refusal| format!("{command:?} was refused: {refusal:?}"))?;
        let start = self.pace.now();
        let mut out = Vec::with_capacity(usize::from(held.depth));
        loop {
            table.poll(&mut out);
            match out.pop() {
                Some(Terminal::Reservation {
                    token: ended,
                    status: Some(status),
                    report_error,
                }) if ended == token => return Ok((token, status, report_error)),
                Some(other) => return Err(format!("{command:?} met {other:?}")),
                None if self.pace.now() - start > STEP => {
                    table.close();
                    return Err(format!("{command:?} passed its deadline"));
                }
                None => self.pace.turn(),
            }
        }
    }

    /// Takes a Report and returns the table it shows. Only bytes the driver's own check passed make a table: a
    /// Report that check refused, one with the own host identifier on two rows or under another key among them,
    /// names no table a reservation command may follow, and its bytes go into the error whole.
    ///
    /// # Errors
    ///
    /// The failed step in words: the errors of [`ended`](Self::ended), a status other than success, bytes the
    /// driver's check refused, or bytes that refuse their parse, each of the last two with the bytes in hex.
    pub(super) fn report<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
    ) -> Result<Table, String> {
        let command = ReservationCommand::Report { not_before: 0 };
        let (token, status, refused) = self.ended(table, command)?;
        if status.classify(command.len(self.limits)) != Classification::Success {
            return Err(format!("the Report ended {status:?}"));
        }
        let Some(bytes) = table.reservation_report(token) else {
            let bytes = table.refused_report(token);
            let bytes = bytes.ok_or("the Report left no bytes")?;
            let refused = format!("the driver's check refused the Report, {refused:?}");
            return Err(format!("{refused}: {}", hex(bytes)));
        };
        Table::parse(bytes, self.limits, self.own)
            .map_err(|refusal| format!("the Report refused its parse, {refusal:?}: {}", hex(bytes)))
    }

    /// Runs a Register, an Acquire or a preempt to its end.
    ///
    /// # Errors
    ///
    /// The errors of [`run`](Self::run), or the status other than success the command ended with.
    pub(super) fn change<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        command: ReservationCommand,
    ) -> Result<(), String> {
        let (_, status) = self.run(table, command)?;
        match status.classify(command.len(self.limits)) {
            Classification::Success => Ok(()),
            _ => Err(format!("{command:?} ended {status:?}")),
        }
    }

    /// Submits `command` under the side's next ordinal and polls nothing: the table may hold the side's writes,
    /// and the caller's polls take the command's terminal beside theirs. The own key's form sends its fence
    /// through this, since [`ended`](Self::ended) runs a command only on a table that holds no other and reads
    /// another command's terminal as the step's failure.
    ///
    /// # Errors
    ///
    /// In words, the table's refusal, with nothing submitted.
    pub(super) fn send<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        command: ReservationCommand,
    ) -> Result<CommandToken, String> {
        let ordinal = self.ordinal;
        self.ordinal += 1;
        table
            .submit_reservation(command, ordinal)
            .map_err(|refusal| format!("{command:?} was refused: {refusal:?}"))
    }
}
