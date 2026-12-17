//! One side's reservation commands through its command table, each run to its terminal or its deadline, and the
//! registrant table a Report shows, kept whole.

use serde_json::{Value, json};

use super::pace::Pace;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Holding, Pair, Registrant, Report, ReservationType};
use crate::failover::report::tests::hex;
use crate::storage::{
    Classification, CommandTable, CommandToken, DeviceStatus, Disk, Fenced, ReportError,
    ReservationCommand, ReservationLimits, Terminal, parse_extended_report,
};

/// The nanoseconds one command may take, and the collection of a fenced writer's terminals.
pub(super) const STEP: u64 = 30_000_000_000;

/// One extended Report: its bytes as the device wrote them, with the generation in bytes 0 to 3 and the
/// persist-through-power-loss state in byte 9, and the registrants they list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Table {
    pub(super) raw: Vec<u8>,
    pub(super) registrants: Vec<Registrant>,
    rtype: ReservationType,
}

impl Table {
    /// The table `raw` shows under `limits`; `own` only fills the rows the parse has yet to write.
    ///
    /// # Errors
    ///
    /// The refusal of the Report's parse.
    pub(super) fn parse(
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
            json!({
                "cntlid": row.cntlid,
                "key": format!("{:#018x}", row.pair.key.encode()),
                "host": hex(&row.pair.exhid.bytes()),
                "holder": row.holder,
            })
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
    pub(super) fn fenced(&self, own: Pair, bounds: &Bounds) -> Option<Fenced> {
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
    /// with. The table holds no other command while a step runs.
    ///
    /// # Errors
    ///
    /// The step in words: a refused submit, a terminal of another command or of a proven stop, or no terminal
    /// within [`STEP`], which closes the table's admission with the command outstanding.
    pub(super) fn run<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        command: ReservationCommand,
    ) -> Result<(CommandToken, DeviceStatus), String> {
        let ordinal = self.ordinal;
        self.ordinal += 1;
        let token = table
            .submit_reservation(command, ordinal)
            .map_err(|refusal| format!("{command:?} was refused: {refusal:?}"))?;
        let start = self.pace.now();
        let mut out = Vec::with_capacity(usize::from(table.report().depth));
        loop {
            table.poll(&mut out);
            match out.pop() {
                Some(Terminal::Reservation {
                    token: ended,
                    status: Some(status),
                    ..
                }) if ended == token => return Ok((token, status)),
                Some(other) => return Err(format!("{command:?} met {other:?}")),
                None if self.pace.now() - start > STEP => {
                    table.close();
                    return Err(format!("{command:?} passed its deadline"));
                }
                None => self.pace.turn(),
            }
        }
    }

    /// Takes a Report and returns the table it shows.
    ///
    /// # Errors
    ///
    /// The failed step in words: the errors of [`run`](Self::run), a status other than success, or bytes that
    /// refuse their parse.
    pub(super) fn report<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
    ) -> Result<Table, String> {
        let command = ReservationCommand::Report { not_before: 0 };
        let (token, status) = self.run(table, command)?;
        if status.classify(command.len(self.limits)) != Classification::Success {
            return Err(format!("the Report ended {status:?}"));
        }
        let bytes = table
            .reservation_report(token)
            .or_else(|| table.refused_report(token))
            .ok_or("the Report left no bytes")?;
        Table::parse(bytes, self.limits, self.own)
            .map_err(|refusal| format!("the Report refused its parse: {refusal:?}"))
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
}
