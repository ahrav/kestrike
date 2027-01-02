//! The writer's steps of a trial, over any driver that runs reservation commands: a side with its inputs and its
//! record, the holder's taking of the reservation and its stamped writes. The cases on hardware and the cases
//! without it run these same steps.

use std::ffi::OsString;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::handoff;
use super::pace::Pace;
use super::reading::Trial;
use super::record::Record;
use super::reserve::{STEP, Steps, Table, named};
use super::stamp::{Form, LAYOUT, UNIT};
use super::writer::{BUDGET, Writer};
use crate::failover::evidence::{Holding, Pair};
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, CommandTable, Disk, QuiesceProgress, ReservationCommand, ReservationLimits,
};

/// A side's inputs: the `KESTRIKE_FENCE_` variables of the module documentation, with times in nanoseconds.
#[derive(Debug, Clone)]
pub(super) struct Inputs {
    /// The directory of the side's record.
    pub(super) record: PathBuf,
    /// The first byte of trial 0's region on the device, a whole count of [`UNIT`] bytes.
    pub(super) region: u64,
    /// The seed of the run, the same on both hosts: it enters the side's nonce.
    pub(super) seed: u64,
    /// The bytes of each trial's region, a positive whole count of [`UNIT`] bytes.
    pub(super) region_bytes: u64,
    pub(super) trials: u32,
    /// The time behind a fence through which the fencing side scans. A holder waits the window and a minute for
    /// its fence, and starts its next trial, or its stop behind a trial that holds a meeting, no sooner than the
    /// window and five seconds behind the fence's meeting.
    pub(super) window: u64,
    /// The time between two planned scans of the fencing side; a writer's steps read it nowhere.
    pub(super) interval: u64,
    /// The margin behind the window's end through which a holder looks for the issuer's word on the trial just
    /// ended, counted from the fence's meeting. An issuer waits that much longer for the holder's pair to hold
    /// behind its first trial.
    pub(super) word: u64,
    /// The controls of the run, which the other keys' form reads beside the other inputs
    /// ([`controlled`](Self::controlled)): at least one there, and none in the other forms.
    pub(super) controls: u32,
}

/// The number of a run's first control. A control is numbered apart from the trials: control `k` is number
/// `CONTROL + k` wherever a trial's number stands, in a stamp, in a seeded wait, in the name of a word's file
/// and in a record's line. No plan's trial reaches it, since a run holds at most 16,320 trials.
pub(super) const CONTROL: u32 = 1 << 31;

/// Which control `number` is, counted from zero; `None` for a trial's number.
pub(super) fn control(number: u32) -> Option<u32> {
    number.checked_sub(CONTROL)
}

/// `number` as a side's lines name it: a trial by its number, and control `k` as `control-k`.
pub(super) fn label(number: u32) -> String {
    control(number).map_or_else(
        || number.to_string(),
        |control| format!("control-{control}"),
    )
}

/// The most bytes a trial's region holds: 268,435,456. The fencing side keeps the scan it reads and the scan
/// before it in memory, two regions' bytes, and a host that cannot hold them ends that side by the kernel's
/// kill, with its driver attached and no proven stop. Both sides read the same inputs, so each refuses a longer
/// region ahead of its attach.
pub(super) const REGION_MOST: u64 = 1 << 28;

/// The most slots one trial's window holds: 65,536, the window over the interval and one. The inputs take a
/// window that is no multiple of the interval: the last planned slot then stands the window over the interval,
/// rounded down, intervals behind the fence's end, ahead of the window's end.
pub(super) const SLOTS_A_TRIAL: u64 = 1 << 16;

/// The bytes a slot costs a scanning side until the run's end, at most: 128. A slot is a scan or a missed
/// slot. A scan is a row of 64 bytes and a missed slot a number of 8, each in a vector that grows by doubling
/// and so holds at most twice its entries.
pub(super) const SLOT_KEPT: u64 = 128;

/// What a trial costs a scanning side until the run's end beside its slots, counted in slots: 256, which are
/// 32,768 bytes at [`SLOT_KEPT`]. Read from the scanning side's code, a kept trial holds its record of scans,
/// 880 bytes with the room of a control's plant and of the landing beside it, which a trial leaves empty, in a
/// vector of at most twice the trials, 1,760 bytes; its two vectors' least capacity of four
/// entries, 288 bytes; the path of its window's last image at up to twice its length, at most 8,192 bytes,
/// since the record's own path is one the kernel took, under 4,096 bytes; and its word in the record, 24
/// bytes: 10,264 bytes. A control's scans are dropped behind its line, so a control is charged as a trial and
/// keeps less. The one trial that ends a run adds a landing's two paths, 16,384 bytes, and a failure's
/// words. What the allocator adds to a trial's three blocks is unmeasured, and the rest of the 32,768 bytes
/// is left to it.
pub(super) const TRIAL_AS_SLOTS: u64 = 1 << 8;

/// The most slots a run's trials hold together, each trial counted as its own slots and [`TRIAL_AS_SLOTS`]
/// more: 4,194,304. So a run holds at most 16,320 trials, of one slot each, and a scanning side's rows and
/// trials stay within 536,870,912 bytes until its end, whatever the plan. Both sides read the same inputs, so
/// each refuses a plan past either bound ahead of its attach.
pub(super) const SLOTS_A_RUN: u64 = 1 << 22;

/// The bytes a row of a trial's line costs while the line is written: 448. The line's value holds, for each
/// scan, a value of 32 bytes, an array of four values, 128 bytes, and the 64 digits of its digest; the value is
/// built once as a list and once more as the member of the line, and both stand until the second is whole. A
/// missed slot costs 32 bytes there. The line itself is written a buffer's length at a time.
pub(super) const ROW_WRITTEN: u64 = 448;

/// The bytes these bounds budget a side's history: 2,147,483,648.
pub(super) const HISTORY_MOST: u64 = 1 << 31;

/// The bytes of history a scanning side holds at most over a plan of `trials` trials of `slots` slots each on
/// regions of `region_bytes`: its slots and trials until its end; two scans of a region, each with 24 bytes a
/// unit for its image's vector, and one scan's ranges of 16 bytes a unit; and one trial's line as it is
/// written.
///
/// Unmeasured, and no part of the sum: what the allocator adds to each block; a trial's Reports, notes and
/// fence while its line is written; the arena and the driver's own memory; and, in the restart's form, the
/// earlier incarnation's writes, and in the own key's form its trial's writes, which the writer's budget bounds
/// and which stand until the trial's line is written.
pub(super) const fn history(slots: u64, trials: u64, region_bytes: u64) -> u64 {
    let kept = (slots + TRIAL_AS_SLOTS) * trials * SLOT_KEPT;
    let scans = 2 * region_bytes + region_bytes / UNIT as u64 * (2 * 24 + 16);
    kept + scans + slots * ROW_WRITTEN
}

/// The bound as an inequality, each side computed from the admitted figures. Every plan the inputs admit
/// keeps at most [`SLOTS_A_RUN`] slots, its trials counted in, of at most [`SLOTS_A_TRIAL`] a trial, on regions
/// of at most [`REGION_MOST`]: 4,194,304 slots of 128 bytes are 536,870,912 bytes; two scans of 268,435,456
/// bytes with their 16,384 units are 537,919,488; a line of 65,536 rows of 448 bytes is 29,360,128. The sum,
/// 1,104,150,528 bytes, is under the 2,147,483,648 of [`HISTORY_MOST`].
const _: () = {
    let kept = SLOTS_A_RUN * SLOT_KEPT;
    let scans = history(0, 0, REGION_MOST);
    let line = SLOTS_A_TRIAL * ROW_WRITTEN;
    assert!(kept == 536_870_912 && scans == 537_919_488 && line == 29_360_128);
    assert!(kept + scans + line == 1_104_150_528 && kept + scans + line <= HISTORY_MOST);
};

impl Inputs {
    /// The inputs `lookup` holds under the names of the module documentation, with its defaults.
    ///
    /// # Errors
    ///
    /// In words that name the variable: one that is missing and has no default; one that is set to other than a
    /// whole number, text that is no UTF-8 among it, whether or not it has a default; a count of milliseconds
    /// whose nanoseconds pass 63 bits; a region that is no positive count of whole units; an interval or a trial
    /// count of zero; trials whose regions end past 64 bits; a region longer than [`REGION_MOST`]; and a plan of
    /// more slots than [`SLOTS_A_TRIAL`] a trial or, with [`TRIAL_AS_SLOTS`] more a trial, [`SLOTS_A_RUN`] a run.
    pub(super) fn read(lookup: impl Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let number = |name: &str, default: Option<u64>| {
            let name = format!("KESTRIKE_FENCE_{name}");
            match (lookup(&name), default) {
                (Some(text), _) => {
                    let number = text.to_str().and_then(|text| text.parse::<u64>().ok());
                    number.ok_or(format!("{name} is a whole number"))
                }
                (None, Some(default)) => Ok(default),
                (None, None) => Err(format!("set {name}; see the module documentation")),
            }
        };
        let nanos = |name: &str, default: u64| {
            let nanos = number(name, Some(default))?.checked_mul(1_000_000);
            let nanos = nanos.filter(|nanos| *nanos <= u64::MAX / 2);
            nanos.ok_or(format!(
                "KESTRIKE_FENCE_{name} is a count of milliseconds whose nanoseconds fit 63 bits"
            ))
        };
        let record = lookup("KESTRIKE_FENCE_RECORD");
        let trials = u32::try_from(number("TRIALS", Some(1))?);
        let inputs = Self {
            record: record
                .ok_or("set KESTRIKE_FENCE_RECORD; see the module documentation")?
                .into(),
            region: number("REGION", None)?,
            seed: number("SEED", None)?,
            region_bytes: number("REGION_BYTES", Some(1 << 20))?,
            trials: trials
                .map_err(|_| "KESTRIKE_FENCE_TRIALS is a count of trials that fits 32 bits")?,
            window: nanos("WINDOW_MS", 120_000)?,
            interval: nanos("INTERVAL_MS", 100)?,
            word: nanos("WORD_MS", 60_000)?,
            controls: 0,
        };
        let whole = |bytes: u64| bytes.is_multiple_of(u64::from(UNIT));
        if !whole(inputs.region) || !whole(inputs.region_bytes) || inputs.region_bytes == 0 {
            let unit = "KESTRIKE_FENCE_REGION and KESTRIKE_FENCE_REGION_BYTES are whole counts of";
            return Err(format!("{unit} {UNIT} bytes, the second above zero"));
        }
        if inputs.interval == 0 || inputs.trials == 0 {
            return Err(
                "KESTRIKE_FENCE_INTERVAL_MS and KESTRIKE_FENCE_TRIALS are above zero".to_owned(),
            );
        }
        if inputs.end_of(inputs.trials - 1).is_none() {
            return Err("the trials' regions of KESTRIKE_FENCE_REGION end past 64 bits".to_owned());
        }
        if inputs.region_bytes > REGION_MOST {
            let held = "a scanning side keeps two scans of a region in memory";
            return Err(format!(
                "KESTRIKE_FENCE_REGION_BYTES is at most {REGION_MOST}: {held}"
            ));
        }
        let slots = inputs.window / inputs.interval + 1;
        let trials = u64::from(inputs.trials);
        if slots > SLOTS_A_TRIAL || (slots + TRIAL_AS_SLOTS) * trials > SLOTS_A_RUN {
            let plan = "KESTRIKE_FENCE_WINDOW_MS over KESTRIKE_FENCE_INTERVAL_MS";
            let held = "a scanning side keeps a row for each slot and a record for each trial";
            return Err(format!(
                "{plan} gives {slots} slots a trial, at most {SLOTS_A_TRIAL}, and KESTRIKE_FENCE_TRIALS \
                 trials of them, each counted as {TRIAL_AS_SLOTS} slots more, at most {SLOTS_A_RUN} a run: \
                 {held}"
            ));
        }
        Ok(inputs)
    }

    /// These inputs with the controls `lookup` holds under `KESTRIKE_FENCE_CONTROLS`, one where it holds none:
    /// the inputs of the other keys' form, whose run begins with a control. No value leaves the first control
    /// out.
    ///
    /// # Errors
    ///
    /// In words that name the variable: a value that is no whole number from 1 to the count of trials; a window
    /// of one slot, which leaves no gap between two planned scans for a control's plant; a region of one unit,
    /// under the region's own variable, since the plant takes a unit whole and a stamp of the holder's has to
    /// stand beside it; and a plan whose controls, each counted as a trial is, pass [`SLOTS_A_RUN`].
    pub(super) fn controlled(
        self,
        lookup: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, String> {
        let name = "KESTRIKE_FENCE_CONTROLS";
        let controls = match lookup(name) {
            Some(text) => text.to_str().and_then(|text| text.parse::<u32>().ok()),
            None => Some(1),
        };
        let controls = controls.filter(|controls| (1..=self.trials).contains(controls));
        let controls = controls.ok_or(format!(
            "{name} is a whole number from 1 to KESTRIKE_FENCE_TRIALS: a run of the other keys' form begins \
             with a control, and each further one stands ahead of a trial of its own"
        ))?;
        let slots = self.window / self.interval + 1;
        if slots < 2 {
            return Err(format!(
                "{name}: a control plants its write between two planned scans, and \
                 KESTRIKE_FENCE_WINDOW_MS under KESTRIKE_FENCE_INTERVAL_MS plans one"
            ));
        }
        if self.region_bytes < 2 * u64::from(UNIT) {
            return Err(format!(
                "KESTRIKE_FENCE_REGION_BYTES is at least two units of {UNIT} bytes in a run with a control: \
                 the plant takes one unit whole, and the issuer's word on a control names the holder's run \
                 by a stamp of the holder's that stands beside it"
            ));
        }
        let entries = u64::from(self.trials) + u64::from(controls);
        if (slots + TRIAL_AS_SLOTS) * entries > SLOTS_A_RUN {
            return Err(format!(
                "{name}: a control costs a scanning side what a trial costs, and {entries} trials and \
                 controls of {slots} slots, each counted as {TRIAL_AS_SLOTS} slots more, pass {SLOTS_A_RUN} \
                 a run"
            ));
        }
        Ok(Self { controls, ..self })
    }

    /// The trial that control `control` stands ahead of: the controls stand evenly through the trials, the
    /// first ahead of trial 0, and no two ahead of one trial, since a run holds no more controls than trials.
    pub(super) fn ahead_of(&self, control: u32) -> u32 {
        (u64::from(control) * u64::from(self.trials) / u64::from(self.controls.max(1))) as u32
    }

    /// The run's plan: the numbers of its trials in their order, each control ahead of the trial it stands
    /// ahead of. Both sides of the other keys' form read it from the same inputs.
    pub(super) fn plan(&self) -> Vec<u32> {
        let mut plan = Vec::with_capacity((self.trials + self.controls) as usize);
        let mut next = 0;
        for trial in 0..self.trials {
            if next < self.controls && self.ahead_of(next) == trial {
                plan.push(CONTROL + next);
                next += 1;
            }
            plan.push(trial);
        }
        plan
    }

    /// The plan's entry behind `number`; `None` behind its last, and for a number the plan does not hold.
    pub(super) fn behind(&self, number: u32) -> Option<u32> {
        let plan = self.plan();
        let at = plan.iter().position(|planned| *planned == number)?;
        plan.get(at + 1).copied()
    }

    /// The plan as an issuer's word on a control states it and as a holder compares it with its own.
    pub(super) fn stated(&self) -> handoff::Plan {
        handoff::Plan {
            trials: self.trials,
            controls: self.controls,
            region_bytes: self.region_bytes,
        }
    }

    /// The trial whose region `number` works on: its own for a trial, and for a control the trial it stands
    /// ahead of.
    fn place(&self, number: u32) -> u32 {
        control(number).map_or(number, |control| self.ahead_of(control))
    }

    /// The first byte of trial `trial`'s region: two region lengths past the trial before it. It is read for a
    /// trial whose region [`fits`](Self::fits). A control works on the region of the trial it stands ahead of,
    /// so it takes no byte of the volume that the trials do not take.
    pub(super) fn region_of(&self, trial: u32) -> u64 {
        self.region + 2 * u64::from(self.place(trial)) * self.region_bytes
    }

    /// The byte behind trial `trial`'s region; `None` where it passes 64 bits.
    fn end_of(&self, trial: u32) -> Option<u64> {
        let lengths = u64::from(trial) * 2 + 1;
        self.region
            .checked_add(lengths.checked_mul(self.region_bytes)?)
    }

    /// Whether the region of every trial of the run, and of trial `trial`, lies whole on a volume of `capacity`
    /// bytes: the whole region and not the units a writer keeps in flight, since the fencing side scans it whole.
    pub(super) fn fits(&self, trial: u32, capacity: u64) -> bool {
        let last = self.place(trial).max(self.trials.saturating_sub(1));
        self.end_of(last).is_some_and(|end| end <= capacity)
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
pub(super) const LIMITS: [&str; 4] = [
    "a change ahead of a block's first read is never seen",
    "a late completion alone shows nothing",
    "a submit proves host custody alone; neither depth nor a withheld completion proves the provider held a write",
    "zero landings do not establish the premise; a bound from them assumes independent trials of one rate, unchecked",
];

/// What the restart's form shows and what it does not, written behind [`LIMITS`] into that form's header.
const RESTART_LIMITS: [&str; 2] = [
    "the restart's form records, for each write outstanding at a controller disable, a successor's connect and \
     a completed self Preempt-and-Abort, the status with which that write ended or, where the disable ended it \
     with no status, that it had no end there; between the disable and the self-preempt stand the reset the \
     disable is, the detach, the connect, the ready check, the first Report and the epoch's bump",
    "the restart's form shows no abrupt death: the time from a process's death to the reset the kernel makes for \
     it, in which the device goes on with what it holds; a successor in a new process with a new attach; and a \
     transfer into memory the dead process held",
];

/// What the own key's form shows and what it does not, written behind [`LIMITS`] into that form's header.
const OWN_KEY_LIMITS: [&str; 3] = [
    "the own key's form records, for each stamped write of the sender's own registration that its host had set \
     up and whose terminal no poll had returned when it sent a Preempt-and-Abort of its own key over the attach \
     that carries them, the status with which that write ended or, for a write whose terminal no poll admitted \
     by the collection's bound returned, that it had no terminal, with no controller disable ahead of the fence; \
     a counted trial holds an identified earlier write of the sender's own whose terminal the side received \
     with the status of an abort by a preempt, status type 0 and code 0x1b; it shows neither that the service \
     held no further attempt, nor that no byte of that write reached the medium, nor a time at the device",
    "the own key's form shows no restart and no host loss: no controller disable, detach, connect or death of a \
     process stands between its writes and its fence, so its trials are counted with none of the restart's form \
     and show nothing of a write outstanding at a disable, at a death or behind a successor's attach",
    "the scans of the own key's form start behind the last terminal of the trial's writes and the confirming \
     Report, through the driver that carried the writes: a change between the fence's end and a block's first \
     read is never seen; a write in flight at the fence whose success came no sooner than the fence's end is \
     named in the trial's veto and stands in the meeting's count and in its census under success, and nothing \
     shows whether or when its bytes reached the medium",
];

/// What a run with controls shows and what it does not, written behind the other limits into the header of a
/// side whose plan holds a control.
const CONTROL_LIMITS: [&str; 5] = [
    "a control reads seen where the scanner saw the change that the issuer planted, through the driver that \
     scans, at a seeded moment between two planned scans: it says so of that change in that look and nothing \
     of other places, and it is no proof that the images were fresh; it shows nothing of another window, and \
     a trial whose scans went blind behind the last control reads as a trial with no landing",
    "a landing on the plant's own blocks between the issuer's read of them ahead of the plant and the plant's \
     write is overwritten by the plant and read as the plant",
    "a control takes no closing scan, since the trial behind it writes the control's region, and no plant \
     stands ahead of a closing scan: nothing shows that a closing scan would have seen a change, so a landing \
     that only a closing scan could show is not claimed as excluded",
    "a write that lands ahead of a unit's first read stands in the first image already, in a control as in a \
     trial, and neither excludes such a write: the boundary is the unit's first read and not the scan's start",
    "a control works on the region of the trial behind it: a write of the control's holder that lands behind \
     the control's last scan and ahead of that trial's first read of its unit is looked at by nobody and is \
     written over, and from that first read on the trial's scans read such a late write as a landing of \
     their own trial, which it is",
];

/// The realtime clock in nanoseconds since 1970; `None` where the host's clock reads earlier.
pub(super) fn realtime() -> Option<u64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.ok().map(|since| since.as_nanos() as u64)
}

/// `realtime` beside the side's monotonic clock, in nanoseconds. The realtime is decimal text, since it passes
/// the 53 bits a reader that holds numbers as doubles keeps, and null where the clock gave none.
pub(super) fn clocks(pace: &dyn Pace, realtime: Option<u64>) -> Value {
    json!({"realtime_ns": realtime.map(|at| at.to_string()), "monotonic_ns": pace.now()})
}

impl<'p> Side<'p> {
    /// Opens the side `name` of `form` with a new nonce: creates its record in the inputs' directory, with the
    /// form, nonce, seed, `boot`, both clocks, each pair of `pairs` as key and host identifier, the inputs, the
    /// budget of writes a trial and the stated limits in its header, and sends its lines to `lines`.
    ///
    /// # Panics
    ///
    /// When the realtime clock reads ahead of 1970, or the record cannot be created.
    pub(super) fn open(
        (form, name): (Form, &str),
        inputs: Inputs,
        steps: Steps<'p>,
        (boot, pairs): (&str, &[(&str, Pair)]),
        lines: Box<dyn std::io::Write>,
    ) -> Self {
        let started = realtime().expect("a realtime clock behind 1970");
        let nonce = started ^ inputs.seed.rotate_left(32);
        let pair = |(role, pair): &(&str, Pair)| {
            let (key, host) = named(*pair);
            json!({"role": role, "key": key, "host": host})
        };
        let mut limits = match form {
            Form::OtherKeys | Form::Plant => LIMITS.to_vec(),
            Form::Restart => [&LIMITS[..], &RESTART_LIMITS[..]].concat(),
            Form::OwnKey => [&LIMITS[..], &OWN_KEY_LIMITS[..]].concat(),
        };
        if inputs.controls > 0 {
            limits.extend(CONTROL_LIMITS);
        }
        let mut header = json!({
            "record": "fence-premise",
            "form": form.name(),
            "side": name,
            "nonce": format!("{nonce:#018x}"),
            "seed": format!("{:#018x}", inputs.seed),
            "boot_id": boot,
            "start": clocks(steps.pace, Some(started)),
            "pairs": pairs.iter().map(pair).collect::<Vec<_>>(),
            "region": inputs.region,
            "region_bytes": inputs.region_bytes,
            "trials": inputs.trials,
            "window_ns": inputs.window,
            "interval_ns": inputs.interval,
            "write_budget": BUDGET,
            "stamp": LAYOUT,
            "limits": limits,
        });
        // The margin of the issuer's word is the other keys' form's alone: the restart's form hands no word.
        if form == Form::OtherKeys {
            header["word_ns"] = json!(inputs.word);
        }
        // The own key's form stamps a third value of the form's byte, so its header states the stamp in words
        // that name it; the other forms' headers keep theirs.
        if form == Form::OwnKey {
            header["stamp"] = json!(super::stamp::OWN_KEY_LAYOUT);
        }
        // A run with controls states their count, which both sides read from the same inputs, and how the
        // stamp of a control's plant reads.
        if inputs.controls > 0 {
            header["controls"] = json!(inputs.controls);
            header["stamp"] = json!(super::stamp::PLANT_LAYOUT);
        }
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
        self.record.close(&clocks(self.steps.pace, realtime()))
    }
}

/// The holder's first step of a trial: it reads the table and takes the reservation, by an Acquire where nobody
/// holds and by the hand-back where `issuer` holds, a Preempt-and-Abort of the issuer's key with no write
/// outstanding, which is no counted fence. It then opens its medium as [`held`] does. A first Report that shows
/// the side's own pair holding is another table: a trial starts from the table the cell cleared or the issuer's
/// fence left, and a form that starts under a reservation its pair holds opens its medium by [`held`] alone.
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
        Holding::One(holder) if holder == issuer => seen.preempt_of(issuer, own, &bounds)?,
        Holding::Nobody => ReservationCommand::Acquire { current: own.key },
        other => return Err(format!("the first Report shows another table: {other:?}")),
    };
    if !seen.lists(own) {
        let register = ReservationCommand::Register { new: own.key };
        side.steps.change(table, register)?;
    }
    let taken = side.steps.change(table, taking);
    let note = format!("the reservation was taken by {taking:?}: {taken:?}");
    trial.notes.push((side.steps.pace.now(), note));
    taken?;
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
/// that ended with success. It lets the device move only behind a round that took no terminal: a round's poll
/// is what hands the device the writes the round before set up, so a round that took a terminal is followed at
/// once, and the first round runs ahead of the first wait.
///
/// `deadline` is a reading of the side's clock, which the caller forms. The clock is read ahead of each round,
/// behind the wait where one stands ahead of it, and a round's poll is admitted only where that reading is no
/// later than `deadline`: no poll is admitted behind `deadline`, and every terminal of an admitted poll is
/// taken, also where the poll returns behind it.
///
/// # Errors
///
/// In words: the errors of [`Writer::round`], a `READY` the side's output refused, or a reading behind
/// `deadline` ahead of a round, with `done` not yet holding.
pub(super) fn write_until<'a, D: Disk>(
    side: &mut Side<'_>,
    writer: &mut Writer,
    (table, arena): (&mut CommandTable<'a, D>, &'a BufferArena<TestPlatform>),
    done: impl Fn(&Writer) -> bool,
    deadline: u64,
) -> Result<(), String> {
    let (pace, trial) = (side.steps.pace, writer.trial());
    let mut took = 1;
    while !done(writer) {
        if took == 0 {
            pace.turn();
        }
        if pace.now() > deadline {
            return Err("the writer passed its deadline".to_owned());
        }
        let ready = writer.ready.is_some();
        took = writer.round(table, arena, pace)?;
        if !ready && writer.ready.is_some() {
            side.record.ready(trial)?;
        }
    }
    Ok(())
}

/// One trial of the holder: [`take`], then stamped writes in flight on `in_flight` units until the fence meets
/// the writer at its first refused completion, then the collection of every terminal still owed. A trial whose
/// writing ended by a fault collects its terminals the same way, with no further write set up, so the trial
/// holds the end of every write whose terminal a poll admitted by the collection's bound returns; a write silent
/// past that bound takes its end from the case's stop, by [`settle`]. A run whose regions do not lie whole on the
/// volume takes no step: its trial reads `failure` with neither the reservation nor the medium touched.
pub(super) fn hold<'a, D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'a, D>,
    arena: &'a BufferArena<TestPlatform>,
    (number, in_flight): (u32, usize),
    issuer: Pair,
) -> Trial {
    if !side.inputs.fits(number, table.geometry().capacity()) {
        let mut trial = Trial::new(number, side.inputs.region);
        trial.fault = Some("the trials' regions do not lie whole on the volume".to_owned());
        return trial;
    }
    let mut trial = Trial::new(number, side.inputs.region_of(number));
    let mut writer = side.writer(number, in_flight);
    let (patience, pace) = (side.inputs.patience(), side.steps.pace);
    let held = take(side, table, &mut trial, issuer).and_then(|()| {
        writer.start(table, arena, pace);
        let met = |writer: &Writer| writer.met.is_some();
        let patient = pace.now() + patience;
        let met = write_until(side, &mut writer, (&mut *table, arena), met, patient);
        writer.close();
        let collected = |writer: &Writer| writer.tokens().is_empty();
        let bound = pace.now() + STEP;
        met.and(write_until(
            side,
            &mut writer,
            (table, arena),
            collected,
            bound,
        ))
    });
    trial.fault = held.err();
    trial.writes = Some(writer);
    trial
}

/// The holder's trials, one behind the other in the order of the run's plan, which both sides read from the
/// same inputs: a control stands in it as a trial does, under its own number, and the holder's steps in a
/// control are those of any trial. Each is recorded at its end, the next starts no sooner than the
/// window and five seconds behind the fence's meeting and only behind the issuer's word on the trial just ended,
/// as [`admitted`] reads it, and none follows a landing, a failure or a line the record refused. Behind its last
/// trial the loop waits and looks for the issuer's word the same way, and returns only behind that word or the
/// look's deadline. The case's stop, which follows the loop, writes a controller disable, and a reset of the
/// deposed host inside the issuer's window would be a second act on the write attempts the fence is to end. The
/// issuer saves its word behind its window's scans, so a stop behind the word follows the issuer's window,
/// whenever the issuer saw its fence end; the word stands ahead of the issuer's closing scans, and nothing is
/// claimed of them. Where no word comes by the deadline the loop returns all the same, with an `unadmitted`
/// line in the record: the stop follows, and the side ends at a status other than 0. A trial that stopped the
/// run, by its word or by a line the record refused, is followed by no look for the word: where it holds a
/// meeting the loop returns no sooner than the window and five seconds behind it, as behind every other
/// trial, and where it holds none, at once, since no fence met its writes.
///
/// A trial that ends with a command of the table still owed its terminal, a write silent past the collection's
/// bound or a reservation command past its step's, is the last and is not recorded at its end: the case's stop
/// ends that command. The trial is written into the record as it stands, synced, ahead of the stop's quiesce,
/// so a side that ends inside the driver's calls of that quiesce leaves the trial in its record. The line counts
/// under no word of the record's end, and the trial is returned for [`settle`], which records it with the
/// terminals the stop returns. Where that trial holds a meeting the loop keeps the same wait between the line
/// and its return, so the disable of that stop is written no sooner than that wait behind the holder's reading
/// of the meeting as well. The wait is a lower bound on the holder's clock: only the issuer's word, which no
/// early leave looks for, shows that the issuer's window ended.
pub(super) fn holding<'a, D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'a, D>,
    arena: &'a BufferArena<TestPlatform>,
    in_flight: usize,
    issuer: Pair,
) -> Option<Trial> {
    for number in side.inputs.plan() {
        let trial = hold(side, table, arena, (number, in_flight), issuer);
        let met = trial.writes.as_ref().and_then(|writer| writer.met);
        // Ahead of this time no step of the side follows the trial, on any leave of the loop: a trial with no
        // meeting has none to wait behind.
        let earliest = met.map_or(0, |met| met.at + side.inputs.window + 5_000_000_000);
        let owned = table.report();
        if owned.pending + owned.abandoned > 0 {
            side.record.ahead_of_stop(&trial);
            side.steps.pace.until(earliest);
            return Some(trial);
        }
        let word = side.record.trial(&trial);
        let goes_on = !word.stops() && side.record.refused().is_none();
        side.steps.pace.until(earliest);
        let Some(met) = met.filter(|_| goes_on) else {
            break;
        };
        if !admitted(side, number, met.at) {
            break;
        }
    }
    None
}

/// The nanoseconds between two looks of a holder that waits for the issuer's word.
const LOOK_GAP: u64 = 10_000_000;

/// Whether the holder may go on behind trial `number`, whose fence met its writer at `met`: to the next trial,
/// or, behind the run's last trial, to its stop. It may only behind the issuer's word on trial `number`, for
/// this run. A landing or a failure stops the issuer and not its peer, and a holder that went on alone would
/// take the reservation back and write the next trial's region behind a landing the issuer read; and the stop
/// of a holder that did not wait would write its controller disable inside a window the issuer still scans. So
/// the holder looks into its own record directory for a word of the issuer that names trial `number`, the
/// run's seed and its own nonce, every 10 ms from this call until the window and the inputs' margin behind the
/// meeting, and at least once. It sends no command and reads nothing of the device while it looks. A file that
/// is empty, cut short, of another run, seed or trial holds no word and is looked at again at each look.
///
/// With a word the record takes a line with the word whole: an `admitted` line ahead of the next trial's first
/// Report, or, behind the last trial, a `word_ahead_of_stop` line, which admits no trial and shows that the
/// issuer's window had ended ahead of the holder's stop. The word on a control states the issuer's plan, its
/// counts of trials and of controls and the bytes of a region. The two sides read their own environments, so
/// the holder compares that plan with its own: where they differ, or where the word on a control states
/// none, the record takes an `unadmitted` line that names the variable with both values, and the side starts
/// no trial. The word counts only where the record's file took that
/// line: a word whose line the file refused starts no trial, and the side then ends at a status other than 0
/// by the record's refusal. Without a word the record takes an `unadmitted` line with the trial the holder does
/// not start, behind the last trial the one past the plan's last, and why: the side starts no further trial and
/// ends at a status other than 0. A word that comes late or is lost so costs the rest of the run, and never
/// starts a trial.
pub(super) fn admitted(side: &mut Side<'_>, number: u32, met: u64) -> bool {
    let pace = side.steps.pace;
    let margin = side.inputs.window.saturating_add(side.inputs.word);
    let (deadline, own) = (met.saturating_add(margin), (side.inputs.seed, side.nonce));
    let next = side.inputs.behind(number);
    loop {
        let looked = handoff::look(&side.inputs.record, own, number);
        let at = clocks(pace, realtime());
        if let Some((file, word)) = looked.word {
            // The two sides read their own environments. The word on a control states the issuer's plan, and
            // a holder whose plan differs starts no trial: its stamps, its regions and its count of trials
            // would be another run's.
            let differs = match (control(number), word.plan) {
                (Some(_), None) => Some("the issuer's word on a control states no plan".to_owned()),
                (_, Some(stated)) => stated.differs(&side.inputs.stated()),
                (None, None) => None,
            };
            if let Some(differs) = differs {
                let why = format!("the issuer's plan is not this side's: {differs}");
                side.record
                    .unadmitted(next.unwrap_or(number + 1), &why, &at);
                return false;
            }
            let word = word.line();
            if let Some(next) = next {
                side.record.admitted(next, (&file, &word), &at);
            } else {
                side.record.word_ahead_of_stop(number, (&file, &word), &at);
            }
            return side.record.refused().is_none();
        }
        if pace.now() > deadline {
            let margin = side.inputs.word / 1_000_000;
            let why = format!(
                "no word of the issuer on trial {} for this run stood in the record directory {margin} \
                 ms behind the window's end; {} files under that trial's name held none",
                label(number),
                looked.others
            );
            side.record
                .unadmitted(next.unwrap_or(number + 1), &why, &at);
            return false;
        }
        pace.until(pace.now() + LOOK_GAP);
    }
}

/// The first part of the holder's stop, ahead of the record's end: quiesces `table` until every command of it
/// ended or `within` nanoseconds passed, and gives `owed`, the trial [`holding`] kept back, each terminal a
/// quiesce returns, at the side's clock behind that call. A write's terminal is its row's end, so a write the
/// device serves only here, set up behind the first refused completion, reads as the landing it is. A terminal
/// of no write of the trial is a note. A proven stop's terminal carries no status: it ends the write's custody
/// and writes no end, so a stop that returns no success of the device gives the trial none. The quiesce sets up
/// no write and sends no reservation command; its poll can hand the device a write an earlier round set up, and
/// on the bound volume its first call that finds a command outstanding starts the controller's disable. `owed`
/// is then recorded as every trial is, with a note where the quiesce stayed unproven.
///
/// Returns the nanoseconds the quiesce took on the side's clock where it is proven, read ahead of the trial's
/// line: the stop of the driver takes the patience they leave, and the record's lines are charged to neither.
/// Returns `None` where the quiesce is not proven: the table still owns a command whose buffer the controller
/// may write, and the case parks with the table, its buffers and its registration held.
pub(super) fn settle<D: Disk>(
    side: &mut Side<'_>,
    table: &mut CommandTable<'_, D>,
    mut owed: Option<Trial>,
    within: u64,
) -> Option<u64> {
    let pace = side.steps.pace;
    let started = pace.now();
    let deadline = started + within;
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    let (progress, ended) = loop {
        let progress = table.quiesce(&mut out);
        let seen = pace.now();
        // One call of the quiesce is one poll: a meeting among its terminals counts that poll's endings beside
        // the fence alone.
        if let Some(writer) = owed.as_mut().and_then(|trial| trial.writes.as_mut()) {
            writer.polled();
        }
        for terminal in out.drain(..) {
            let Some(trial) = owed.as_mut() else {
                continue;
            };
            let other = match trial.writes.as_mut() {
                Some(writer) => writer.take(terminal, seen).err(),
                None => Some(format!("a trial with no writer met {terminal:?}")),
            };
            let note = other.map(|other| (seen, format!("at the stop: {other}")));
            trial.notes.extend(note);
        }
        if matches!(progress, QuiesceProgress::Quiesced(_)) || seen > deadline {
            break (progress, seen);
        }
        pace.turn();
    };
    let proven = matches!(progress, QuiesceProgress::Quiesced(_));
    if let Some(mut trial) = owed {
        if !proven {
            let note = format!("the stop's quiesce stayed unproven: {progress:?}");
            trial.notes.push((ended, note));
        }
        side.record.trial(&trial);
    }
    proven.then_some(ended - started)
}
