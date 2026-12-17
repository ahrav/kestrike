//! The writer's steps of a trial, over any driver that runs reservation commands: a side with its inputs and its
//! record, the holder's taking of the reservation and its stamped writes. The cases on hardware and the cases
//! without it run these same steps.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::pace::Pace;
use super::reading::Trial;
use super::record::Record;
use super::reserve::{STEP, Steps, Table};
use super::stamp::{Form, LAYOUT, UNIT};
use super::writer::Writer;
use crate::failover::evidence::{Holding, Pair};
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
use crate::failover::report::tests::hex;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, Disk, ReservationCommand, ReservationLimits};

/// A side's inputs: the `KESTRIKE_FENCE_` variables of the module documentation, with times in nanoseconds.
#[derive(Debug, Clone)]
pub(super) struct Inputs {
    pub(super) record: PathBuf,
    pub(super) region: u64,
    pub(super) seed: u64,
    pub(super) region_bytes: u64,
    pub(super) trials: u32,
    pub(super) window: u64,
    pub(super) interval: u64,
}

impl Inputs {
    /// The first byte of trial `trial`'s region: two region lengths past the trial before it.
    pub(super) fn region_of(&self, trial: u32) -> u64 {
        self.region + 2 * u64::from(trial) * self.region_bytes
    }

    /// The nanoseconds a side waits for the other side's step: the window and a minute.
    pub(super) fn patience(&self) -> u64 {
        self.window + 60_000_000_000
    }
}

/// The pair a role of the other keys' form attaches under: role 1 holds and role 2 issues. A host keeps the host
/// identifier of its first attach for a boot, so each role's pair is fixed.
pub(super) fn pair(role: u8) -> Pair {
    let epoch = Epoch::new(0x4650).expect("an epoch in range");
    Pair {
        exhid: Exhid::new([0xf0 | role; 16]).expect("a host identifier other than zero"),
        key: Key::new(
            epoch,
            Incarnation::new(u32::from(role)).expect("a role above zero"),
        ),
    }
}

/// The reservation limits of the other keys' form: Reports of up to eight registrants, so a registrant beside the
/// two roles is read and recorded.
pub(super) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, 1_000_000, 1_000_000).expect("limits in range")
}

/// One side of a case: its form and nonce, its inputs, its reservation steps and clock, and its record.
pub(super) struct Side<'p> {
    pub(super) form: Form,
    pub(super) nonce: u64,
    pub(super) inputs: Inputs,
    pub(super) steps: Steps<'p>,
    pub(super) record: Record,
}

/// What a hardware run shows and what it does not, written into every record's header.
const LIMITS: [&str; 4] = [
    "a change ahead of a block's first read is never seen",
    "a late completion alone shows nothing",
    "a submit proves host custody alone; neither depth nor a withheld completion proves the provider held a write",
    "zero landings do not establish the premise; a bound from them assumes independent trials of one rate, unchecked",
];

/// What the restart's form shows and what it does not, written behind [`LIMITS`] into that form's header.
const RESTART_LIMITS: [&str; 2] = [
    "the restart's form shows what the device does with writes outstanding at a controller disable, a successor's \
     connect and a completed self Preempt-and-Abort; between the disable and the self-preempt stand the reset the \
     disable is, the detach, the connect, the ready check, the first Report and the epoch's bump",
    "the restart's form shows no abrupt death: the time from a process's death to the reset the kernel makes for \
     it, in which the device goes on with what it holds; a successor in a new process with a new attach; and a \
     transfer into memory the dead process held",
];

/// The realtime clock beside the side's monotonic clock, in nanoseconds.
fn clocks(pace: &dyn Pace) -> Value {
    let realtime = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    json!({"realtime_ns": realtime.map_or(0, |since| since.as_nanos() as u64), "monotonic_ns": pace.now()})
}

impl<'p> Side<'p> {
    /// Opens the side `name` of `form` with a new nonce: creates its record in the inputs' directory, with the
    /// form, nonce, seed, `boot`, both clocks, each pair of `pairs` as key and host identifier, the inputs and the
    /// stated limits in its header, and sends its lines to `lines`.
    ///
    /// # Panics
    ///
    /// When the record cannot be created.
    pub(super) fn open(
        (form, name): (Form, &str),
        inputs: Inputs,
        steps: Steps<'p>,
        (boot, pairs): (&str, &[(&str, Pair)]),
        lines: Box<dyn std::io::Write>,
    ) -> Self {
        let start = clocks(steps.pace);
        let nonce = start["realtime_ns"].as_u64().unwrap_or(0) ^ inputs.seed.rotate_left(32);
        let pair = |(role, pair): &(&str, Pair)| {
            let host = hex(&pair.exhid.bytes());
            json!({"role": role, "key": format!("{:#018x}", pair.key.encode()), "host": host})
        };
        let limits = match form {
            Form::OtherKeys => LIMITS.to_vec(),
            Form::Restart => [&LIMITS[..], &RESTART_LIMITS[..]].concat(),
        };
        let header = json!({
            "record": "fence-premise",
            "form": form.name(),
            "side": name,
            "nonce": format!("{nonce:#018x}"),
            "seed": format!("{:#018x}", inputs.seed),
            "boot_id": boot,
            "start": start,
            "pairs": pairs.iter().map(pair).collect::<Vec<_>>(),
            "region": inputs.region,
            "region_bytes": inputs.region_bytes,
            "trials": inputs.trials,
            "window_ns": inputs.window,
            "interval_ns": inputs.interval,
            "stamp": LAYOUT,
            "limits": limits,
        });
        let record = Record::create(&inputs.record, (form, name, nonce), &header, lines);
        Self {
            form,
            nonce,
            inputs,
            steps,
            record: record.expect("the side creates its record in KESTRIKE_FENCE_RECORD"),
        }
    }

    /// Takes a Report for `step` and keeps it whole in `trial`.
    pub(super) fn report<D: Disk>(
        &mut self,
        table: &mut CommandTable<'_, D>,
        trial: &mut Trial,
        step: &'static str,
    ) -> Result<Table, String> {
        let shown = self.steps.report(table)?;
        trial
            .reports
            .push((step, self.steps.pace.now(), shown.clone()));
        Ok(shown)
    }

    /// A writer for trial `number` over the units of its region, at most `in_flight` of them.
    pub(super) fn writer(&self, number: u32, in_flight: usize) -> Writer {
        let units = (self.inputs.region_bytes / u64::from(UNIT)) as usize;
        let stamp = (self.form, self.nonce, number);
        let region = self.inputs.region_of(number);
        Writer::new(stamp, region, units.min(in_flight))
    }

    /// Ends the side: its record's end line with both clocks, then `RESULT`. Returns whether the side ends at
    /// status 0.
    pub(super) fn end(&mut self) -> bool {
        self.record.close(&clocks(self.steps.pace))
    }
}

/// The holder's first step of a trial: it reads the table and takes the reservation, by an Acquire where nobody
/// holds and by the hand-back where `issuer` holds, a Preempt-and-Abort of the issuer's key with no write
/// outstanding, which is no counted fence. It then opens its medium as [`held`] does.
///
/// # Errors
///
/// In words, the step that failed or the other table a Report showed.
pub(super) fn take<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    trial: &mut Trial,
    issuer: Pair,
) -> Result<(), String> {
    let (own, bounds) = (side.steps.own, side.steps.bounds);
    let seen = side.report(table, trial, "first")?;
    let taking = match seen.holding(&bounds) {
        Holding::One(holder) if holder == own => None,
        Holding::One(holder) if holder == issuer => Some(seen.preempt_of(issuer, own, &bounds)?),
        Holding::Nobody => Some(ReservationCommand::Acquire { current: own.key }),
        other => return Err(format!("the first Report shows another table: {other:?}")),
    };
    if let Some(taking) = taking {
        if !seen.lists(own) {
            let register = ReservationCommand::Register { new: own.key };
            side.steps.change(table, register)?;
        }
        let taken = side.steps.change(table, taking);
        let note = format!("the reservation was taken by {taking:?}: {taken:?}");
        trial.notes.push((side.steps.pace.now(), note));
        taken?;
    }
    held(side, table, trial)
}

/// Opens a writer's medium behind a Report, kept in `trial`, that shows the side's own pair as the one holder.
///
/// # Errors
///
/// In words, the failed Report or that it shows another table.
pub(super) fn held<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    trial: &mut Trial,
) -> Result<(), String> {
    let held = side.report(table, trial, "held")?;
    let fenced = held.fenced(side.steps.own, &side.steps.bounds);
    table.admit_medium(&fenced.ok_or("the Report does not show the own pair as the one holder")?);
    Ok(())
}

/// Keeps the trial's writes going, round by round, until `done` holds, and says `READY` behind the first write
/// that ended with success.
///
/// # Errors
///
/// In words: a terminal that is no write's, or `within` nanoseconds passed first.
pub(super) fn write_until<'a, D: Disk>(
    side: &mut Side<'_>,
    writer: &mut Writer,
    (table, arena): (&mut CommandTable<'a, D>, &'a BufferArena<TestPlatform>),
    done: impl Fn(&Writer) -> bool,
    within: u64,
) -> Result<(), String> {
    let pace = side.steps.pace;
    let (deadline, trial) = (pace.now() + within, writer.trial());
    while !done(writer) {
        if pace.now() > deadline {
            return Err("the writer passed its deadline".to_owned());
        }
        pace.turn();
        let ready = writer.ready.is_some();
        writer.round(table, arena, pace.now())?;
        if !ready && writer.ready.is_some() {
            side.record.ready(trial);
        }
    }
    Ok(())
}

/// One trial of the holder: [`take`], then stamped writes in flight on `in_flight` units until the fence meets
/// the writer at its first refused completion, then the collection of every terminal still owed.
pub(super) fn hold<'a, D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'a, D>,
    arena: &'a BufferArena<TestPlatform>,
    (number, in_flight): (u32, usize),
    issuer: Pair,
) -> Trial {
    let mut trial = Trial::new(number, side.inputs.region_of(number));
    let mut writer = side.writer(number, in_flight);
    let patience = side.inputs.patience();
    let held = take(side, table, &mut trial, issuer).and_then(|()| {
        writer.start(table, arena, side.steps.pace.now());
        let met = |writer: &Writer| writer.met.is_some();
        write_until(side, &mut writer, (&mut *table, arena), met, patience)?;
        let collected = |writer: &Writer| writer.tokens().is_empty();
        write_until(side, &mut writer, (table, arena), collected, STEP)
    });
    trial.fault = held.err();
    trial.writes = Some(writer);
    trial
}
