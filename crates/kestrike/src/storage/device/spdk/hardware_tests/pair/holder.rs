//! The holder's run: the host that holds the volume's reservation registers, acquires, and keeps checked reads and
//! writes in flight on one queue pair while another host attaches its own controller withheld and stops it.
//!
//! - ONE-QUEUE-PAIR: the run makes one attach and one command table over it, and every command of the run, the
//!   Register, the Acquire, each Report, each read and each write, goes through that table to the driver's one
//!   I/O queue pair. Nothing in the run reconnects, resets or frees the pair before the stop.
//! - CHECKED-IO: each lane owns one block. It writes the block with a pattern of its lane and round, reads the
//!   block back, and compares every byte with that pattern before its next round, so each read is checked against
//!   the write ahead of it and a lane always has one command submitted through the table. Behind the run's bound
//!   a lane submits no further write and still reads back a write that ended, so every write that ended in
//!   success has its read: checked, or counted as an error where the read did not end in success.
//! - GATE-BEFORE-MEDIUM: the run submits no read or write until its own Register and Acquire ended with a success
//!   status and a Report it took behind them passed the driver's identity check and the shared parser's
//!   validation and shows its pair as the one holder of a type-2 reservation, with one row of its host
//!   identifier. Other registrants that hold nothing are printed and admitted: the non-holder's registration run
//!   leaves the other host's pair registered, and a later holder run finds it there. A Report that the driver's
//!   check or the parser refused prints its rows and admits nothing. The driver's check holds the rows of the own
//!   host identifier alone, so the parser is what refuses a key that stands under two host identifiers.
//! - EVERY-END-PRINTS: each command's end prints its own line with its raw status, as it is delivered. Once a
//!   second the run prints the ends since the last such line, or since the serving began, with the longest time
//!   that passed in them without an end, the driver's controller event and timeout reports, and submits a Report,
//!   whose line prints the generation, the type and every registrant row from the Report's bytes. A second that
//!   passed with no reading of the run's clock has no such lines and no Report: it prints as unsent ahead of the
//!   next second's lines, and no Report submitted later carries its number.
//! - The run releases nothing: the pair stays registered and holding behind it, and the lanes' blocks keep the
//!   last pattern written.

use std::time::Duration;

use super::super::super::disk::SpdkDisk;
use super::super::super::native::Native;
use super::super::cell::tools::hex;
use super::super::fence_premise::reserve::Table;
use super::super::{PATIENCE, stop, teardown};
use super::command::{Untabled, awaited, tabled};
use super::lines::{Recorded, ending, event_field, register_fields, status_field};
use super::station::{Console, Station};
use crate::bind::{Mappings, Metadata, NvmeBinding};
use crate::failover::evidence::Pair;
use crate::native::ArenaRegistration;
use crate::storage::device::{Exclusion, exclusion};
use crate::storage::gate_fixture::bounds_of;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::writable_tests::bytes;
use crate::storage::{
    BufferArena, CommandTable, CommandToken, ControllerEvent, DeviceRange, DeviceStatus, Fenced,
    Operation, PoolKind, QuiesceProgress, Refusal, ReportError, ReservationCommand,
    ReservationLimits, Terminal,
};

/// The lanes of checked reads and writes, each over its own block.
pub(super) const LANES: usize = 2;
/// One block's bytes.
pub(super) const SPAN: u32 = 16384;

/// What a run counted, for the case's judgement behind the teardown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Summary {
    /// Why the run submitted no read or write: the step of its gate that failed.
    pub(super) refused: Option<String>,
    /// Commands that ended, of every kind.
    pub(super) ends: u64,
    /// Ends other than a success status, a refused submit among them.
    pub(super) errors: u64,
    /// Reads whose bytes were not the pattern written ahead of them.
    pub(super) mismatches: u64,
    /// Reports taken, the gate's and the last one among them.
    pub(super) reports: u64,
    /// Reports that did not show the own pair as the one holder, seconds that took no Report because the one
    /// before was still in flight or because the run read no clock in them, and a last Report that a stalled run
    /// did not take.
    pub(super) unheld: u64,
    pub(super) event: Option<ControllerEvent>,
    pub(super) timeouts: u64,
    pub(super) gone: bool,
}

impl Summary {
    /// The fields of the `summary` line.
    fn fields(&self) -> String {
        format!(
            "ends {} errors {} mismatches {} reports {} unheld {} event {} timeouts {} gone {}",
            self.ends,
            self.errors,
            self.mismatches,
            self.reports,
            self.unheld,
            event_field(self.event),
            self.timeouts,
            u8::from(self.gone)
        )
    }

    /// Holds the run to what the holder's side of the pass asks.
    ///
    /// # Errors
    ///
    /// The gate's refusal, or the summary's fields where a command ended otherwise than in success, a read
    /// mismatched, a Report did not show the own pair holding, or the driver recorded an event or a timeout or
    /// turned gone.
    pub(super) fn judged(&self) -> Result<(), String> {
        if let Some(refused) = &self.refused {
            return Err(format!("the holder's gate refused: {refused}"));
        }
        let clean = self.errors == 0
            && self.mismatches == 0
            && self.unheld == 0
            && self.event.is_none()
            && self.timeouts == 0
            && !self.gone;
        if clean {
            Ok(())
        } else {
            Err(format!("the holder's run: {}", self.fields()))
        }
    }
}

fn range(lane: usize) -> DeviceRange {
    DeviceRange::new(lane as u64 * u64::from(SPAN), SPAN)
        .expect("a lane's block is one aligned span")
}

/// The bytes lane `lane` writes in round `round`.
fn pattern(lane: usize, round: u64) -> Vec<u8> {
    bytes(SPAN as usize, ((lane as u64) << 32) | round)
}

/// The fields of a Report's line from its extended data structure `bytes`, and whether the Report shows `own` as
/// the one holder: every row the header counts is in `bytes`, the type is Exclusive Access (2), exactly one row
/// carries the own host identifier, that row carries the own key and holds, and no other row holds.
///
/// The fields are the generation, the type, the header's registrant count, the persist-through-power-loss state,
/// the rows `bytes` holds and whether the own pair holds, then each row behind a bar: its controller ID, its
/// holder bit, its host identifier and its key. The fields come from the bytes as the controller wrote them and
/// pass no identity codec, so a row of any registrant prints.
pub(super) fn report_fields(bytes: &[u8], own: Pair) -> (String, bool) {
    let Some((header, rest)) = bytes.split_first_chunk::<64>() else {
        return ("unread: shorter than its header".to_owned(), false);
    };
    let generation = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let (rtype, counted) = (
        header[4],
        usize::from(u16::from_le_bytes([header[5], header[6]])),
    );
    let rows: Vec<&[u8; 64]> = rest.as_chunks::<64>().0.iter().take(counted).collect();
    let key = |row: &[u8; 64]| u64::from_le_bytes(row[8..16].try_into().expect("eight key bytes"));
    let (mut own_rows, mut own_holds, mut other_holds) = (0, false, false);
    let mut fields = String::new();
    for row in &rows {
        let holds = row[2] & 1 != 0;
        if row[16..32] == own.exhid.bytes() {
            own_rows += 1;
            own_holds |= holds && key(row) == own.key.encode();
        } else {
            other_holds |= holds;
        }
        fields.push_str(&format!(
            " | controller {:#06x} holds {} host {} key {:#018x}",
            u16::from_le_bytes([row[0], row[1]]),
            u8::from(holds),
            hex(&row[16..32]),
            key(row)
        ));
    }
    let held = rows.len() == counted && rtype == 2 && own_rows == 1 && own_holds && !other_holds;
    let head = format!(
        "generation {generation} type {rtype} registrants {counted} persist {} rows {} own-holds {}",
        header[9],
        rows.len(),
        u8::from(held)
    );
    (head + &fields, held)
}

/// What a lane has at the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flight {
    Idle,
    Write(CommandToken),
    Read(CommandToken),
    /// The table refused the lane's submit: the lane submits nothing more.
    Refused,
}

#[derive(Debug, Clone, Copy)]
struct Lane {
    flight: Flight,
    /// The round whose pattern the lane writes next, or wrote and reads back.
    round: u64,
}

/// What a lane submits behind a command's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rearm {
    /// Its next command, so the lane keeps one command at the device.
    Next,
    /// The read owed for a write that ended, and no further write: the run's bound has passed, and a lane ends
    /// its round with the check of its last write (CHECKED-IO).
    Owed,
    /// Nothing: the table is stopping.
    Nothing,
}

/// The run's table with what the run counts and prints.
struct Serving<'c, 'k, 'a, 'l, N: Native> {
    table: CommandTable<'a, SpdkDisk<'l, N>>,
    arena: &'a BufferArena<TestPlatform>,
    own: Pair,
    /// The limits the run attached under, which the shared parser validates its Reports under.
    limits: ReservationLimits,
    console: &'c mut Console<'k>,
    out: Vec<Terminal<'a>>,
    lanes: [Lane; LANES],
    /// The Report in flight behind the gate, with its number.
    report: Option<(CommandToken, u64)>,
    /// Reservation commands submitted, the last one's ordinal.
    ordinal: u64,
    /// The number of the next second whose lines print.
    second: u64,
    /// When the last command ended, or the serving began.
    last: Duration,
    /// The ends since the last `second` line, or since the serving began, and the longest time that passed in
    /// them without an end.
    ended: u64,
    gap: Duration,
    /// The reservation commands whose wait ended ahead of their terminal, each with the word its end prints
    /// under.
    late: Vec<(CommandToken, &'static str)>,
    summary: Summary,
}

impl<'a, N: Native> Serving<'_, '_, 'a, '_, N> {
    /// Prints one command's end (EVERY-END-PRINTS) and counts it: `status` is `None` for a command the stop ended,
    /// and `mismatch` marks a read whose bytes were not the pattern.
    fn end(
        &mut self,
        now: Duration,
        op: &str,
        lane: Option<usize>,
        status: Option<DeviceStatus>,
        mismatch: bool,
    ) {
        let (field, word) = match status {
            None => ("none".to_owned(), "stopped"),
            Some(status) if mismatch => (status_field(status), "mismatch"),
            Some(status) => (status_field(status), ending(status)),
        };
        self.summary.ends += 1;
        self.summary.mismatches += u64::from(word == "mismatch");
        self.summary.errors += u64::from(word != "success" && word != "mismatch");
        self.ended += 1;
        self.gap = self.gap.max(now.saturating_sub(self.last));
        self.last = now;
        let block = lane.map_or("-".to_owned(), |lane| lane.to_string());
        self.console.say(format!(
            "holder end: n {} at-ms {} op {op} block {block} status {field} end {word}",
            self.summary.ends,
            now.as_millis()
        ));
    }

    fn lane_of(&self, token: CommandToken) -> Option<usize> {
        self.lanes.iter().position(|lane| {
            lane.flight == Flight::Write(token) || lane.flight == Flight::Read(token)
        })
    }

    /// Prints a submit the table refused at `now`, counts it as an error and retires the lane.
    fn refused(&mut self, now: Duration, op: &str, lane: usize, refusal: Refusal) {
        self.summary.errors += 1;
        self.lanes[lane].flight = Flight::Refused;
        self.console.say(format!(
            "holder refused: at-ms {} op {op} block {lane} refusal {refusal:?}",
            now.as_millis()
        ));
    }

    /// Submits the lane's write of its round's pattern (CHECKED-IO).
    fn write(&mut self, lane: usize, now: Duration) {
        let mut buffer = (self.arena.acquire(PoolKind::ReceiveWrite))
            .expect("the arena holds a write buffer for each lane");
        buffer.bytes_mut()[..SPAN as usize].copy_from_slice(&pattern(lane, self.lanes[lane].round));
        match self.table.submit_write(buffer, range(lane)) {
            Ok(token) => self.lanes[lane].flight = Flight::Write(token),
            Err(rejected) => self.refused(now, "write", lane, rejected.refusal),
        }
    }

    /// Submits the lane's read of the block it wrote.
    fn read(&mut self, lane: usize, now: Duration) {
        let buffer = (self.arena.acquire(PoolKind::ReadResponse))
            .expect("the arena holds a read buffer for each lane");
        match self.table.submit_read(buffer, range(lane)) {
            Ok(token) => self.lanes[lane].flight = Flight::Read(token),
            Err(rejected) => self.refused(now, "read", lane, rejected.refusal),
        }
    }

    /// Takes one terminal: prints its end, checks a read's bytes, and submits what `rearm` names of the lane's
    /// next command.
    fn taken(&mut self, terminal: Terminal<'a>, now: Duration, rearm: Rearm) {
        let lane = self.lane_of(terminal.token());
        let next = match &terminal {
            Terminal::Written { status, .. } => {
                self.end(now, "write", lane, Some(*status), false);
                Some(Operation::Read)
            }
            Terminal::Read { done, status, .. } => {
                let written = lane.map(|lane| pattern(lane, self.lanes[lane].round));
                let mismatch = written.is_none_or(|written| done.bytes() != written);
                self.end(now, "read", lane, Some(*status), mismatch);
                Some(Operation::Write)
            }
            Terminal::Failed { op, status, .. } => {
                self.end(now, op_word(*op), lane, Some(*status), false);
                Some(Operation::Write)
            }
            Terminal::Quiesced { op, .. } => {
                self.end(now, op_word(*op), lane, None, false);
                None
            }
            Terminal::Abandoned { op, status, .. } => {
                self.end(now, op_word(*op), lane, *status, false);
                None
            }
            Terminal::Reservation {
                token,
                status,
                report_error,
            } => {
                // A reservation command whose wait ended ahead of its terminal ends under its own word.
                let late = self.late.iter().position(|(late, _)| late == token);
                let word = late.map_or("report", |at| self.late.swap_remove(at).1);
                self.end(now, word, None, *status, false);
                if let Some((_, n)) = self.report.take_if(|(report, _)| report == token) {
                    let end = status.map(|status| (status, *report_error));
                    self.reported("report", n, now, *token, end);
                }
                None
            }
        };
        // The terminal's buffer returns to its pool ahead of the lane's next submit.
        drop(terminal);
        let Some(lane) = lane else { return };
        // A read follows its lane's write; every other end of a lane starts the next round with a write.
        self.lanes[lane].round += u64::from(next != Some(Operation::Read));
        self.lanes[lane].flight = Flight::Idle;
        match (next, rearm) {
            (Some(Operation::Read), Rearm::Next | Rearm::Owed) => self.read(lane, now),
            (Some(Operation::Write), Rearm::Next) => self.write(lane, now),
            _ => {}
        }
    }
}

fn op_word(op: Operation) -> &'static str {
    match op {
        Operation::Read => "read",
        Operation::Write => "write",
    }
}

impl<'l, N: Native> Serving<'_, '_, '_, 'l, N> {
    /// Submits one reservation command, waits for its end and prints it. `Ok` carries a success status.
    ///
    /// # Errors
    ///
    /// In words: the table's refusal, a command that did not end, or its status where it is no success.
    fn settled(
        &mut self,
        word: &'static str,
        command: ReservationCommand,
    ) -> Result<(CommandToken, DeviceStatus, Option<ReportError>), String> {
        self.ordinal += 1;
        let clock = &mut *self.console.clock;
        let (token, awaited) = awaited(&mut self.table, command, self.ordinal, clock)
            .map_err(|refusal| format!("the table refused the {word}: {refusal:?}"))?;
        let now = (self.console.clock)();
        for other in awaited.others {
            self.taken(other, now, Rearm::Owed);
        }
        let Some((status, report_error)) = awaited.end else {
            if awaited.pending {
                self.late.push((token, word));
            }
            return Err(format!("the {word} did not end"));
        };
        self.end(now, word, None, Some(status), false);
        match ending(status) {
            "success" => Ok((token, status, report_error)),
            other => Err(format!(
                "the {word} ended in {other}, status {}",
                status_field(status)
            )),
        }
    }

    /// The gate (GATE-BEFORE-MEDIUM): Register, Acquire and a Report that shows the own pair as the one holder,
    /// then the driver's medium admission under the capability that Report grants the pair.
    fn gate(&mut self) -> Result<(), String> {
        let key = self.own.key;
        self.settled("register", ReservationCommand::Register { new: key })?;
        self.settled("acquire", ReservationCommand::Acquire { current: key })?;
        let not_before = self.ordinal + 1;
        let (token, status, report_error) =
            self.settled("report", ReservationCommand::Report { not_before })?;
        let now = (self.console.clock)();
        let end = Some((status, report_error));
        let Some(fenced) = self.reported("gate-report", 0, now, token, end) else {
            return Err(
                "the Report behind the Acquire does not show the own pair as the one holder"
                    .to_owned(),
            );
        };
        self.table.admit_medium(&fenced);
        Ok(())
    }

    /// Prints the line of Report `n` under `word` and returns the admission the Report grants the own pair, which
    /// is `Some` exactly where the Report shows the pair as the one holder: the driver's identity check passed
    /// it, the shared parser validated its bytes under the run's limits, and the validated Report and the rows of
    /// its bytes both show the pair so. A Report the driver passed and the parser refused prints the parser's
    /// refusal as its check, and one the driver refused prints that refusal; both print their rows as the
    /// controller wrote them and show nothing held, so neither opens the gate. `end` is the Report command's
    /// status with the driver's identity refusal, or `None` for a Report that did not end in a status.
    fn reported(
        &mut self,
        word: &str,
        n: u64,
        now: Duration,
        token: CommandToken,
        end: Option<(DeviceStatus, Option<ReportError>)>,
    ) -> Option<Fenced> {
        let succeeded = end.filter(|(status, _)| ending(*status) == "success");
        let bytes = match succeeded {
            Some((_, None)) => self.table.reservation_report(token),
            Some((_, Some(_))) => self.table.refused_report(token),
            None => None,
        };
        // The driver checks only a Report that ended in success, and the parser reads only one that check passed.
        let parsed = match (succeeded, bytes) {
            (Some((_, None)), Some(bytes)) => Some(Table::parse(bytes, self.limits, self.own)),
            _ => None,
        };
        let refusal = succeeded.and_then(|(_, refused)| refused).or_else(|| {
            let parsed = parsed.as_ref()?;
            parsed.as_ref().err().copied()
        });
        let check = match (succeeded, refusal) {
            (_, Some(refusal)) => format!("{refusal:?}"),
            (Some(_), None) => "passed".to_owned(),
            (None, None) => "none".to_owned(),
        };
        let (fields, shown) = bytes.map_or(("unread".to_owned(), false), |bytes| {
            report_fields(bytes, self.own)
        });
        let fenced = parsed
            .and_then(Result::ok)
            .filter(|_| shown)
            .and_then(|table| table.fenced(self.own, &bounds_of(self.limits)));
        self.summary.reports += 1;
        self.summary.unheld += u64::from(fenced.is_none());
        self.console.say(format!(
            "holder {word}: n {n} at-ms {} check {check} {fields}",
            now.as_millis()
        ));
        fenced
    }

    /// What the driver recorded, with the table's reading of its loss.
    fn driver(&mut self) -> Recorded {
        let gone = self.table.lost();
        Recorded::of(self.table.driver(), gone)
    }

    /// The lines of second `n` (EVERY-END-PRINTS), and the submit of its Report where none is in flight. The
    /// `in-flight` field counts the commands the table holds without an end, dispatched to the device or not.
    fn tick(&mut self, n: u64, now: Duration) {
        let gap = self.gap.max(now.saturating_sub(self.last));
        let pending = self.table.report().pending;
        self.console.say(format!(
            "holder second: n {n} at-ms {} ended {} gap-us {} in-flight {pending}",
            now.as_millis(),
            self.ended,
            gap.as_micros()
        ));
        (self.ended, self.gap) = (0, Duration::ZERO);
        let recorded = self.driver().fields();
        self.console.say(format!(
            "holder driver: n {n} at-ms {} {recorded}",
            now.as_millis()
        ));
        if let Some((_, earlier)) = self.report {
            // The second took no Report, so it shows no holder: it counts with the Reports that showed none.
            self.summary.unheld += 1;
            self.console.say(format!(
                "holder report: n {n} at-ms {} unsent: report {earlier} is in flight",
                now.as_millis()
            ));
            return;
        }
        self.ordinal += 1;
        let command = ReservationCommand::Report {
            not_before: self.ordinal,
        };
        match self.table.submit_reservation(command, self.ordinal) {
            Ok(token) => self.report = Some((token, n)),
            Err(refusal) => {
                self.summary.errors += 1;
                self.console.say(format!(
                    "holder report: n {n} at-ms {} unsent: {refusal:?}",
                    now.as_millis()
                ));
            }
        }
    }

    /// Says that second `n` passed with no sample: the run read no clock between the second's time and `now`,
    /// where a later second's time has come as well. The second took no Report, so it shows no holder and counts
    /// with the Reports that showed none.
    fn unsampled(&mut self, n: u64, now: Duration) {
        self.summary.unheld += 1;
        self.console.say(format!(
            "holder report: n {n} at-ms {} unsent: the second passed with no reading of the clock",
            now.as_millis()
        ));
    }
}

impl<'l, N: Native> Serving<'_, '_, '_, 'l, N> {
    /// Polls once and takes every terminal the poll delivered, each stamped with the clock's reading behind the
    /// poll.
    fn polled(&mut self, rearm: Rearm) {
        self.table.poll(&mut self.out);
        let now = (self.console.clock)();
        let mut delivered = std::mem::take(&mut self.out);
        for terminal in delivered.drain(..) {
            self.taken(terminal, now, rearm);
        }
        self.out = delivered;
    }

    /// Keeps each lane's command in flight for `bound` with the lines of each second, then lets each lane end
    /// its round: the read owed for a write that ended is still submitted, and no further write. The first
    /// second's sample starts here, so it counts no end and no wait of the attach or the gate. A reading of the
    /// clock samples the newest second whose time has come, and every second ahead of it that had no sample is
    /// unsent ([`unsampled`](Self::unsampled)): a run that did not run across several seconds takes one sample
    /// behind them, under the last one's number. It returns early where the table lost its device, and
    /// [`PATIENCE`] past the bound where a command stays in flight: the stop then ends what is outstanding.
    /// Returns whether the run may take its last Report: `false` only for that stall, where a Report would run
    /// ahead of the ends of the commands still in flight.
    fn serve(&mut self, bound: Duration) -> bool {
        let start = (self.console.clock)();
        (self.last, self.ended, self.gap) = (start, 0, Duration::ZERO);
        for lane in 0..LANES {
            self.write(lane, start);
        }
        loop {
            let now = (self.console.clock)();
            let elapsed = now.saturating_sub(start);
            let due = elapsed.as_secs().min(bound.as_secs());
            if self.second <= due {
                for passed in self.second..due {
                    self.unsampled(passed, now);
                }
                self.tick(due, now);
                self.second = due + 1;
            }
            let ending = elapsed >= bound;
            self.polled(if ending { Rearm::Owed } else { Rearm::Next });
            let idle = self.report.is_none()
                && (self.lanes.iter())
                    .all(|lane| matches!(lane.flight, Flight::Idle | Flight::Refused));
            if (ending && idle) || self.table.lost() {
                return true;
            }
            if elapsed > bound + PATIENCE {
                return false;
            }
        }
    }

    /// Says that the run takes no last Report: commands stayed in flight past the bound and their patience, and
    /// the stop prints their ends. The Report that was not taken shows no holder, so it counts as one that showed
    /// none.
    fn untaken(&mut self) {
        self.summary.unheld += 1;
        let (n, at) = (self.second, self.console.ms());
        self.console.say(format!(
            "holder last-report: n {n} at-ms {at} untaken: commands stayed in flight past the bound"
        ));
    }

    /// Takes the run's last Report behind the lanes' last ends and prints it.
    fn last_report(&mut self) {
        let (n, not_before) = (self.second, self.ordinal + 1);
        match self.settled("report", ReservationCommand::Report { not_before }) {
            Ok((token, status, report_error)) => {
                let now = (self.console.clock)();
                self.reported("last-report", n, now, token, Some((status, report_error)));
            }
            Err(why) => {
                (self.summary.reports, self.summary.unheld) =
                    (self.summary.reports + 1, self.summary.unheld + 1);
                let at = self.console.ms();
                self.console.say(format!(
                    "holder last-report: n {n} at-ms {at} unread: {why}"
                ));
            }
        }
    }

    /// Reads what the driver recorded, quiesces the table, printing each command the stop ended, prints the
    /// summary and gives the driver back for its stop.
    fn stopped(mut self) -> (SpdkDisk<'l, N>, Summary) {
        let recorded = self.driver();
        (self.summary.event, self.summary.timeouts, self.summary.gone) =
            (recorded.event, recorded.timeouts, recorded.gone);
        let started = (self.console.clock)();
        loop {
            let progress = self.table.quiesce(&mut self.out);
            let now = (self.console.clock)();
            let mut delivered = std::mem::take(&mut self.out);
            for terminal in delivered.drain(..) {
                self.taken(terminal, now, Rearm::Nothing);
            }
            self.out = delivered;
            if matches!(progress, QuiesceProgress::Quiesced(_)) {
                break;
            }
            if now.saturating_sub(started) > PATIENCE {
                // The controller may write the buffer of a command the table still owns, so the thread parks with
                // the table and the registration live.
                super::super::super::connect::hold(&format!(
                    "the holder's table stayed unquiesced: {progress:?}"
                ));
            }
        }
        let (at, fields) = (self.console.ms(), self.summary.fields());
        self.console
            .say(format!("holder summary: at-ms {at} {fields}"));
        let Self { table, summary, .. } = self;
        let Ok(disk) = table.release_idle() else {
            panic!("a quiesced table holds no command");
        };
        (disk, summary)
    }
}

/// The fields of the `identity` line: the instance, the boot, the volume and the bound address of `mappings`,
/// which the run read ahead of its attach and the attach admitted no other entry than, then the controller's
/// serial and ID from the attach's facts, and the pair the driver holds. Nothing here reads a file: the
/// controller is attached.
fn identity<N: Native>(
    mappings: &Mappings,
    table: &CommandTable<'_, SpdkDisk<'_, N>>,
    own: Pair,
) -> String {
    let entry = (mappings.nvme.as_ref()).expect("the mappings record a volume");
    let facts = (table.attach_facts()).expect("the attached driver keeps its attach facts");
    let page = facts.identify.raw().controller();
    format!(
        "instance {} boot {} volume {} address {} serial {} controller {:#06x} host {} key {:#018x}",
        mappings.instance,
        mappings.boot,
        entry.volume,
        entry.bdf,
        facts.identity.serial,
        u16::from_le_bytes([page[78], page[79]]),
        hex(&own.exhid.bytes()),
        own.key.encode()
    )
}

fn reserved_entry(mappings: &Mappings) -> &NvmeBinding {
    let entry = (mappings.nvme.as_ref()).expect("the mappings record a volume");
    let (kind, (vendor, device)) = (entry.kind.name(), entry.pci);
    assert!(
        exclusion(kind, entry.pci) == Some(Exclusion::Reservations),
        "the holder's gate needs a volume that NVMe reservations guard, and the locked entry of kind {kind} on {vendor:04x}:{device:04x} takes no NVMe reservations"
    );
    entry
}

/// The holder's run over `station`: the production attach under the state directory's records, which `metadata`
/// confirms, with the device entry of the lock's mappings as the binding it expects (`SpdkDisk::attach_mapped`),
/// so it admits that entry and no other; then the gate, `bound` of checked reads and writes with the lines of
/// each second, the last Report, and then the driver's proven stop, the registration's undo and the detach. The
/// summary comes back behind the detach, so the caller judges with no controller attached.
///
/// # Panics
///
/// Where the attach refuses, the registration does not map or verify, or the stop or the teardown fails. A caller
/// on a device aborts on such an unwind, since the controller may still be attached.
pub(super) fn hold<N: Native>(
    station: Station<'_, '_, '_>,
    metadata: &dyn Metadata,
    bound: Duration,
    console: &mut Console<'_>,
) -> Summary {
    let Station {
        host,
        lock,
        arena,
        mut registration,
        config,
        limits,
    } = station;
    let unix_ms = console.unix_ms;
    console.say(format!(
        "holder start: unix-ms {unix_ms} seconds {} lanes {LANES} span {SPAN}",
        bound.as_secs()
    ));
    // The lock's mappings are read once, ahead of the attach: the attach admits their entry and no other, and
    // the identity line is of them, so no file is read while the controller is attached.
    let mappings = lock
        .mappings()
        .expect("the owner lock's mappings file reads");
    let entry = reserved_entry(&mappings);
    let admitted = (Some(limits), entry, None);
    let mut disk =
        super::super::super::connect::attach_or_hold(&mut registration, |registration| {
            SpdkDisk::<N>::attach_mapped(host, lock, metadata, registration, config, admitted)
        })
        .unwrap_or_else(|error| panic!("the holder's attach refused: {error}"));
    if let Err(unready) = super::super::super::connect::ready(&mut registration, &mut disk) {
        // If `stop` cannot prove the controller disabled within `PATIENCE`, it parks with the registration live.
        let stop = super::super::super::connect::stop(disk, registration, PATIENCE).map(drop);
        panic!("the holder's driver did not turn ready: {unready:?}; its stop: {stop:?}");
    }
    let own = disk.own();
    let table = match tabled(disk, arena) {
        Ok(table) => table,
        Err(refused) => {
            let Untabled { error, disk } = *refused;
            // The driver came back with the refusal, attached: it stops and detaches as a run's driver does.
            let refused = format!("the command table refused the attached driver: {error:?}");
            let at = console.ms();
            console.say(format!("holder gate: at-ms {at} refused: {refused}"));
            let summary = Summary {
                refused: Some(refused),
                ..Summary::default()
            };
            return ended(registration, disk, summary, console);
        }
    };
    let depth = table.report().depth;
    let at = console.ms();
    console.say(format!(
        "holder identity: at-ms {at} {}",
        identity(&mappings, &table, own)
    ));
    let mut serving = Serving {
        table,
        arena,
        own,
        limits,
        console,
        out: Vec::with_capacity(usize::from(depth)),
        lanes: [Lane {
            flight: Flight::Idle,
            round: 0,
        }; LANES],
        report: None,
        ordinal: 0,
        second: 1,
        last: Duration::ZERO,
        ended: 0,
        gap: Duration::ZERO,
        late: Vec::new(),
        summary: Summary::default(),
    };
    match serving.gate() {
        Ok(()) => {
            if serving.serve(bound) {
                serving.last_report();
            } else {
                serving.untaken();
            }
        }
        Err(refused) => {
            let at = serving.console.ms();
            serving
                .console
                .say(format!("holder gate: at-ms {at} refused: {refused}"));
            serving.summary.refused = Some(refused);
        }
    }
    let (disk, summary) = serving.stopped();
    ended(registration, disk, summary, console)
}

/// The end of a holder's run behind its table: the driver's proven stop, the registration's undo and the detach,
/// each with its line, and then what the run left behind it. Returns `summary`.
fn ended<N: Native>(
    registration: ArenaRegistration<'_>,
    mut disk: SpdkDisk<'_, N>,
    summary: Summary,
    console: &mut Console<'_>,
) -> Summary {
    stop(&mut disk);
    let read = disk.witness().stop.map_or("unread".to_owned(), |report| {
        format!(
            "proven {} {}",
            u8::from(report.proven),
            register_fields(report.cc, report.csts)
        )
    });
    let at = console.ms();
    console.say(format!("holder stop: at-ms {at} {read}"));
    teardown(registration, disk);
    let at = console.ms();
    console.say(format!("holder detached: at-ms {at}"));
    let reservation = match summary.reports {
        0 => "the run took no Report of the pair's registration and reservation",
        _ => "the pair's registration and reservation stand as the last Report shows them",
    };
    let medium = match summary.refused {
        None => format!(
            "the run submitted writes of the lanes' patterns to the first {} bytes of the volume",
            LANES as u32 * SPAN
        ),
        Some(_) => "the run wrote nothing to the medium".to_owned(),
    };
    console.say(format!("holder left: {reservation}, and {medium}"));
    summary
}

/// The holder's side of the observation on a pair of hosts, on the bound volume: the production attach under the
/// state directory's records, which the case writes where they are absent as the production attach case does,
/// then [`hold`] for the seconds `KESTRIKE_PAIR_HOLDER_SECONDS` gives. Every line goes to standard error as it is
/// formed. The case judges behind the detach: it fails where its gate refused, a command ended otherwise than in
/// success, a read mismatched, a Report did not show its pair as the one holder or a second took none, its driver
/// recorded a controller event or a timeout or turned gone, or a line's write to standard error failed.
///
/// The volume must be Multi-Attach io2, bound as a disposable test binding under a state directory outside
/// `/run`, whose records are this attach entry's or absent: the case refuses a directory that holds another
/// entry's, or records of another volume or instance than the run's.
/// The run overwrites the volume's first 32 KiB and leaves its pair registered and holding the type-2
/// reservation: the driver binds no command that releases either.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the non-holder's host, whose first 32 KiB the run overwrites, and KESTRIKE_MAPPINGS and KESTRIKE_PAIR_HOLDER_SECONDS of the module documentation"]
fn the_holder_keeps_checked_reads_and_writes_in_flight_and_prints_its_reservation_each_second() {
    use super::super::super::native::Spdk;
    use super::super::fence_premise::start_behind;
    use super::super::{
        AbortOnUnwind, CONFIG, Unreachable, arena_on, locked, recorded_as, registered,
    };
    use super::inputs;
    use super::station::{Started, limits, on_stderr};
    use crate::bind::{Host, Imds};
    use crate::native::{DmaPolicy, Watchdog};
    use std::sync::Arc;
    let seconds = inputs::seconds(std::env::var(inputs::SECONDS).ok().as_deref())
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    // Read ahead of the environment's initialization, so the lines' times count from ahead of it.
    let started = Started::now();
    let (mut lock, mappings) = locked();
    reserved_entry(&mappings);
    let host = Host::system();
    let check = || recorded_as(&mut lock, &host, 0, || Imds::connect(60).unwrap());
    let behind = start_behind(check, || super::super::started(&mappings));
    let ((), env) = behind.unwrap_or_else(|why| panic!("{why}"));
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let registration = registered(&env, &arena, policy)
        .unwrap_or_else(|unready| unready.end("the holder's registration failed"));
    // Declared behind the registration, so an unwind aborts before the arena unmaps under a controller that may
    // still be attached.
    let guard = AbortOnUnwind;
    let station = Station {
        host: &host,
        lock: &lock,
        arena: &arena,
        registration,
        config: CONFIG,
        limits: limits(),
    };
    let (summary, dropped) = on_stderr(&started, |console| {
        let metadata = Imds::connect(60).unwrap();
        hold::<Spdk>(station, &metadata, seconds, console)
    });
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
    // The judgement first: where lines were dropped, its panic is the one place that says why the run failed.
    if let Err(why) = summary.judged() {
        panic!("{why}");
    }
    assert_eq!(
        dropped, 0,
        "lines of the run were not written to standard error"
    );
}
