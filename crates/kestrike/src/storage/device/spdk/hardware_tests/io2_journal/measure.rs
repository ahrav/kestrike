//! The ignored case `measure` of the journal tenure: one run on a bound Multi-Attach io2 volume, with the rows of its load and of its two spans and a `RECORD` that states what each row stands on. The run is `run::measured` over the bound volume's stand: a zeroing of the plan's prefix, the cold open with its log, the closed-loop load, the span "journal" with no pass in flight, the span "journal-capture" under one paced pass, the pass's end and the shut.
//!
//! - WORDS-AHEAD-OF-THE-DEVICE: the case reads the io2 case's variables by that case's readers. It refuses a step gate, a targets file under another class than `candidate`, each variable of the cell that its run gives no meaning and an admitted serial of another form, each by its variable's name ([`words`]), ahead of the cell's input check and so ahead of every read of the state directory and of the device. Under the class `candidate` the cell's input check asks for a targets file: the case hands it on, and `RECORD` states the digest of its sealed copy as the io2 case's does. No row of this run is a target of the kind, so no judge of the case reads that file: the campaign's seal judges the five rows against it.
//! - REFUSED-AHEAD-OF-THE-BIND: what the case can refuse ahead of its bind it refuses there, by name: a limit below what the run needs by its own plan ([`budgeted`]), an input at a name it reserves in the state directory ([`reserved`]), an entry at the staging name of one of the four files it publishes ([`staged_at`]), which it does not remove, and a tools program that holds no tool `span-judge`, the judge of a samples file by its roles ([`judge_form`]), which it asks of the program's own usage text ahead of its admission.
//! - CONDITIONS-AHEAD-OF-THE-PRINT: a row is printed only where its stretch's own conditions hold ([`Measured::withheld`]), the run's end is clean, and the judge printed each line of the row's group ([`lines`]). A group that is withheld states one word of why in `RECORD`, and the other groups are printed all the same.
//! - THE-JUDGE-BY-ROLES: the run writes a samples file a stretch, and none is the file of a run of all five phases, which `measure-judge samples` holds a file to. The case runs the tool `span-judge` over each, which names what a file holds ([`judge_words`]): the load rows for the first file, the steady rows with the tape's keys for the second, and the steady rows with each miss key raised by the first span's count of misses for the third. Each file is judged apart, by its own role and shift, so a stretch that is cut touches no other stretch's judge, and its file is published as the cut found it ([`published`]).
//! - THE-RECORD-IS-THE-CELL'S: the record's members of the build, the inputs and the workload are the cell's own, as the io2 case's record states them; the case adds its exit, its cut, its count of lines, its verdict, its judge's refusal and the member `journal_run` ([`recorded`]), and leaves out the members that state what the cell's own five phases observed ([`UNOBSERVED`]). A seal that fails turns the record's groups inside the seal's one amendment, ahead of the print, and no write of the record follows the seal ([`sealed_turned`]).
//!
//! The case takes the cell's admission under the io2 case's guard of the state directory, with the checks its own items state. It does not pin the identity claim or its output names under the admission's lock, compare an input with the reserved entries by device and inode, ask a busy release again or repair a record whose lines were not delivered: the io2 case's items for those are private to that module. It holds the cell's lifecycle lock as the io2 case does, from ahead of its admission until its release or its hand-back has returned ([`cycle_held`]). The io2 case takes that lock at its guard by `AdmittedDir::alone` and frees it by `AdmittedDir::cycle_freed` (lines 979 and 992 of `io2/measure.rs`), and both are private to that module, so this case takes the lock by the cell's own `lifecycle`, the call that `alone` makes, and frees it by dropping what that call returned. So a start, fill, check or measure of the cell in this run's state directory ends as busy, and a stop waits up to its own limit, while the run can still release its binding.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::binding::{self, Binder, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::commands::lifecycle;
use super::super::cell::inputs::{Base, Inputs, USAGE};
use super::super::cell::measure::{
    Admitted, Checked, Concluded, MARK_PAUSE, Reads, Stopped, Untenured, admit, approved, begun,
    bind, checked, clock_us, concluded, inside, mark_written, marked, parted, queued, regular,
    release, runnable, sealing_inputs, settled, staged, state_rule, tagged, timely,
};
use super::super::cell::owner::Cut;
use super::super::cell::phases::{Plan, Ran};
use super::super::cell::record::{
    self, Ended, Provenance, RECORD, Released, SAMPLES, ended, membered,
};
use super::super::cell::said;
use super::super::cell::samples::Samples;
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, MEASURES, MEASURES_BYTES, Pinned, Printed, Tools, children_awaited, limits_as_errors,
    relayed as printed_by, sha256_of, taped, tool,
};
use super::super::io2::admission::{Io2, admitted};
use super::super::io2::measure::{
    AdmittedDir, BUSY, GUARDED_ELSEWHERE, class_admitted, load, reread, standing_of, stepped,
    unwound,
};
use super::super::io2::pass::GAP_S;
use super::super::io2::relay::{clipped, renamed};
use super::super::io2::stand::{Volume, tenured};
use super::super::io2::tenure::{
    SHARE_PERCENT, Stand as Io2Stand, Stretch, UNHELD, held_form, identity,
};
use super::layout::POLLS_A_NS;
use super::run::{self, Arm, Boundary, Closed, Measured, Rows, Stand};
use super::tenure::{CheckPolls, OPENING};
use super::tenure_form;
use crate::storage::warm_cycle;

/// What stands behind the kind's word and a judge's measure in the id of a row of the span "journal" and of the load, and of the span "journal-capture".
pub(super) const JOURNAL: &str = "-journal";
pub(super) const CAPTURE: &str = "-journal-capture";

/// The judge's measures of a span's two rows, and of the load's row.
pub(super) const TIMES: [&str; 2] = ["fill-latency-p99", "hit-latency-p99"];
pub(super) const RATE: [&str; 1] = ["fill-throughput"];

/// The name of the load's samples file in the state directory, and of the capture span's: the second is the name the io2 case publishes its capture samples under. The samples file of the span "journal" stands at the cell's own name of a run's samples.
pub(super) const LOAD_SAMPLES: &str = "cell-samples-load";
pub(super) const CAPTURE_SAMPLES: &str = "cell-samples-capture";

/// The names of the run's three samples files in the state directory, in the order of their stretches: the load's, the span "journal"'s and the span "journal-capture"'s.
pub(super) const FILES: [&str; 3] = [LOAD_SAMPLES, SAMPLES, CAPTURE_SAMPLES];

/// The refusal of a run that names a targets file under another class than `candidate`.
pub(super) const TARGETED: &str = "KESTRIKE_CELL_TARGETS: this entry takes a targets file beside the class candidate alone, where the cell's input check asks for one, and judges no row of its run against it";

/// The variables of the cell's input check that this run gives no meaning, each named behind `KESTRIKE_CELL_`: they choose the cell's owner, the compare and the form of a body, the pace of a body's fragments, the phase a run ends behind, the clock and the journal of the cell's tenures and the requests the cell holds in flight. The run's tenure is the module's own: it turns its own owner on its own clock with its log open, draws and compares whole bodies, holds the shape's concurrency in flight and ends behind its second span.
pub(super) const UNREAD: [&str; 9] = [
    "OWNER",
    "COMPARE",
    "ENDS",
    "CLOCK",
    "FILLS_IN_FLIGHT",
    "GETS_IN_FLIGHT",
    "JOURNAL",
    "BODIES",
    "ARRIVAL_US",
];

/// The words that the run refuses ahead of the cell's input check, each by its variable's name, and the serial that the run's caller admitted for the volume: a step gate, which the io2 case refuses in the same words ([`stepped`]), a targets file under another class than `candidate` ([`TARGETED`]), each variable of [`UNREAD`] that is set, whatever its value, and an admitted serial of another form than the kind's, by the kind's own read of it. Under the class `candidate` a targets file is handed on to the cell's input check, which asks for one there and refuses one under every other class; the case seals it and states its digest as the io2 case does, and judges no row against it. Nothing but those thirteen variables is read, the class among them, so a run that is refused here has read no state directory and no device.
pub(super) fn words(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<String>, String> {
    if let Some(refusal) = stepped(var) {
        return Err(refusal.to_owned());
    }
    let candidate = var("KESTRIKE_CELL_CLASS").is_some_and(|class| class == "candidate");
    if !candidate && var("KESTRIKE_CELL_TARGETS").is_some() {
        return Err(TARGETED.to_owned());
    }
    let unread = |name: &&&str| var(&format!("KESTRIKE_CELL_{name}")).is_some();
    if let Some(name) = UNREAD.iter().find(unread) {
        return Err(format!(
            "KESTRIKE_CELL_{name}: this entry gives the variable no meaning: its tenure is the module's own"
        ));
    }
    tenure_form::serial_named(var)
}

/// `var` with the admitted serial served as [`words`] read it, its absence included, so the cell's input check reads the variable as the case did and every other variable from the caller. The io2 case's reader of the same name is private to that module, so this module holds its own.
fn serial_reader<'a>(
    var: &'a dyn Fn(&str) -> Option<OsString>,
    serial: Option<&'a str>,
) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |name| match name {
        "KESTRIKE_CELL_ADMITTED_SERIAL" => serial.map(OsString::from),
        _ => var(name),
    }
}

/// The time that a run of one plan takes at the least by that plan, in its parts, each in microseconds: the opening's wait at its bound ([`OPENING`]), the last due row of each of the two spans, which stands one row's interval short of the steady seconds, and the bound of the pass's unpaced end ([`GAP_S`]). The zeroing, the load, the check behind the run and the shut take the volume's time beside these, which no plan states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Needed {
    pub(super) opening_us: u64,
    pub(super) spans_us: [u64; 2],
    pub(super) pass_end_us: u64,
}

impl Needed {
    /// The parts of a run of `plan`, or `None` for a plan whose parts pass `u64`.
    pub(super) fn of(plan: &Plan) -> Option<Self> {
        let rows = plan.rate.checked_mul(plan.steady_s)?;
        let last = rows.checked_sub(1)?.checked_mul(1_000_000)?;
        let due_us = last.checked_div(plan.rate)?;
        Some(Self {
            opening_us: u64::try_from(OPENING.as_micros()).ok()?,
            spans_us: [due_us; 2],
            pass_end_us: GAP_S.checked_mul(1_000_000)?,
        })
    }

    /// The sum of the parts, or `None` where it passes `u64`.
    pub(super) fn sum_us(&self) -> Option<u64> {
        let [first, second] = self.spans_us;
        let spans = first.checked_add(second)?;
        (self.opening_us.checked_add(spans)?).checked_add(self.pass_end_us)
    }
}

/// Holds a run's limit of `limit_s` seconds to what the run of `plan` needs by its own plan ([`Needed`]): a limit below the sum of those parts is refused by its variable's name with each part, since such a run works for the time it is given and loses its rows to the limit in its second span.
pub(super) fn budgeted(limit_s: u64, plan: &Plan) -> Result<(), String> {
    let needed = Needed::of(plan);
    let sum_us = needed.and_then(|needed| needed.sum_us());
    let (Some(needed), Some(sum_us)) = (needed, sum_us) else {
        return Err(
            "KESTRIKE_CELL_LIMIT_S: the run's plan states no time that a limit holds".to_owned(),
        );
    };
    if limit_s
        .checked_mul(1_000_000)
        .is_some_and(|limit_us| limit_us < sum_us)
    {
        let Needed {
            opening_us,
            spans_us: [first, second],
            pass_end_us,
        } = needed;
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S: {limit_s} s are fewer than the {sum_us} us that the run needs by its plan: {opening_us} us for the opening's wait at its bound, {first} us and {second} us to the last due row of the span journal and of the span journal-capture, and {pass_end_us} us for the pass's end at its bound; the zeroing, the load and the shut take their time beside these"
        ));
    }
    Ok(())
}

/// What the entry holds once its words and the cell's input check have passed: the serial its caller admitted, what the cell's check read, the digest of the sealed copy of a candidate's targets file, and the workload file's bytes as both of its reads gave them.
pub(super) struct Entered {
    pub(super) serial: Option<String>,
    pub(super) checked: Checked,
    pub(super) targets_sha256: Option<String>,
    pub(super) bytes: Vec<u8>,
}

/// The entry's steps ahead of its first read of a device and its first change of the state directory, over `var`: the words it refuses ([`words`]), the cell's input check, which seals a candidate's targets file, the class ([`class_admitted`]), the limit against the plan ([`budgeted`]), the inputs against the names the run reserves in the state directory ([`reserved`]), and the workload file read again ([`reread`]). What refuses the run names its variable.
pub(super) fn entered(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Entered, String> {
    let serial = words(var)?;
    let (checked, targets_sha256, bytes) = {
        let read = &serial_reader(var, serial.as_deref());
        let first = read("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
        let checked = checked(read)?;
        let targets_sha256 = checked.targets_sha256().map(str::to_owned);
        if checked.step.is_some() {
            return Err("KESTRIKE_CELL_STEP: this entry takes no step gate".to_owned());
        }
        let inputs = &checked.inputs;
        class_admitted(&inputs.class)?;
        budgeted(inputs.limit_s, &checked.plan)?;
        // The checked inputs name the sealed copy of a targets file in its place, so the path is the variable's.
        let targets = read("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
        let given = [
            ("KESTRIKE_CELL_WC_MANIFEST", Some(&inputs.wc_manifest)),
            ("KESTRIKE_CELL_WORKLOAD", Some(&inputs.workload)),
            ("KESTRIKE_CELL_TOOLS", Some(&inputs.tools)),
            ("KESTRIKE_CELL_TOP", Some(&inputs.top)),
            ("KESTRIKE_CELL_TARGETS", targets.as_ref()),
            ("KESTRIKE_CELL_SHAPE", inputs.shape.as_ref()),
        ];
        if let Some(name) = reserved(&inputs.state, &given) {
            return Err(name.to_owned());
        }
        let bytes = reread(inputs, &checked.workload, first.as_deref())?;
        (checked, targets_sha256, bytes)
    };
    Ok(Entered {
        serial,
        checked,
        targets_sha256,
        bytes,
    })
}

/// The bound volume's stand as the journal run takes it: the directory is the held form of the stand's owner lock, each stretch runs over a fresh rig of the stand, and the draw is the io2 stand's own.
impl<'a> Stand<'a> for Volume<'a, '_> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        let lock = Io2Stand::lock(self).ok_or_else(|| Cut::new(UNHELD))?;
        held_form(lock, dir)
    }

    fn over(&mut self, arm: &mut Arm<'_>, stretch: Stretch) -> Result<(), Cut> {
        self.rigged(|rig| arm.stretch(rig, stretch))?
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Io2Stand::draw(self)
    }
}

/// What a judge run over one of the run's samples files gave the case: the lines of the file's measures, each under its row's id, or what refused the run. `None` where no judge ran over the file.
pub(super) type Judged = Option<Result<Vec<String>, String>>;

/// What one samples file of the run holds of the tape, as the judge is told it: the tape's rows that the file holds, by the word the judge reads for them, and the count that the key of each steady miss stands above the tape's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Filed {
    pub(super) roles: &'static str,
    pub(super) shift: u64,
}

/// The load's samples file, which holds the load rows, the file of the span "journal", which holds the steady rows with the tape's own keys, and the file of the span "journal-capture", which holds them with each miss key raised by `misses`, the first span's count of misses: in the order of [`FILES`].
pub(super) fn filed(misses: u64) -> [Filed; 3] {
    let load = Filed {
        roles: "load",
        shift: 0,
    };
    let journal = Filed {
        roles: "steady",
        shift: 0,
    };
    let capture = Filed {
        roles: "steady",
        shift: misses,
    };
    [load, journal, capture]
}

/// The place in [`FILES`] of the samples file of the stretch that carries the lines of `rows`.
pub(super) fn file_of(rows: Rows) -> usize {
    match rows {
        Rows::Rate => 0,
        Rows::Journal => 1,
        Rows::Capture => 2,
    }
}

/// The words of the judge's run over `samples`, one samples file of this measure, behind the tools' program and its checkout: the tool `span-judge`, with the file's roles and the shift of its miss keys. `measure-judge samples` holds a file to every phase of the tape and refuses each file of a whole run: the load's and the first span's for the phases that hold no row, and the second span's for its raised miss keys as well.
pub(super) fn judge_words(workload: &Path, samples: &Path, filed: Filed) -> [OsString; 9] {
    let shift = filed.shift.to_string();
    let words: [&OsStr; 9] = [
        SPAN.as_ref(),
        "--workload".as_ref(),
        workload.as_os_str(),
        "--samples".as_ref(),
        samples.as_os_str(),
        "--roles".as_ref(),
        filed.roles.as_ref(),
        "--shift".as_ref(),
        shift.as_ref(),
    ];
    words.map(OsStr::to_owned)
}

/// What the case takes of a judge's run that ended with `code` and printed `text`: the lines of the measures in `names`, each under its target's name with `suffix` added, where the run exited 0 and each line it printed is a measure of `kind`, as the cell's relay reads one; otherwise what refused the run.
pub(super) fn taken(
    (code, text): (i32, &str),
    kind: &str,
    named: (&[&str], &str),
) -> Result<Vec<String>, String> {
    if code != 0 {
        return Err(format!("{SPAN} exited {code}"));
    }
    let lines = printed_by(text, kind)?;
    Ok(renamed(&lines, kind, named))
}

/// The judge's run over `samples`, the sealed copy of one samples file of the run, by the words of [`judge_words`] for what the file holds, through the cell's tool runner, and what the case takes of it ([`taken`]).
fn relayed_as(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    (samples, filed): (&Path, Filed),
    clock: Clock<'_>,
    named: (&[&str], &str),
) -> Result<Vec<String>, String> {
    let words = judge_words(&inputs.workload, samples, filed);
    let words: Vec<&OsStr> = words.iter().map(OsString::as_os_str).collect();
    let (code, text) = tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), clock)?;
    taken((code, &text), kind, named)
}

/// The tool of the tools program that judges one samples file of a run that writes a file a stretch.
const SPAN: &str = "span-judge";

/// The flag of [`SPAN`] that names what a samples file holds, which the tool's usage text names.
const ROLES: &str = "--roles";

/// The most bytes of a usage text that the run reads of the tools program.
const USAGE_BYTES: u64 = 1 << 20;

/// What the run takes of the tools program's answer to `span-judge --help`, its exit code and what it printed: the program holds the tool where it exited 0 and its usage text names `--roles`. Every other answer refuses the run by the tools' variable, with what the program lacks: a program of a head without the tool exits 2 there and prints no usage text.
pub(super) fn roled((code, text): (i32, &str)) -> Result<(), String> {
    if code == 0 && text.contains(ROLES) {
        return Ok(());
    }
    Err(format!(
        "KESTRIKE_CELL_TOOLS: the tools program lacks the tool {SPAN} with {ROLES} and --shift, which judges each samples file of this run: its answer to {SPAN} --help is no usage text that names {ROLES}; hand the run the tools of the head that is measured"
    ))
}

/// Asks the tools program the usage text of [`SPAN`], by `span-judge --help` through the cell's tool runner, and holds the answer to the tool ([`roled`]). The run asks ahead of its admission, and so ahead of its bind and of every write on the device: a program without the tool would judge neither file behind the run's release, and the run would have worked for no row. A program that cannot be asked, whose start fails or whose answer passes [`USAGE_BYTES`] or the run's limit, refuses the run as well, by the tools' variable.
pub(super) fn judge_form(run: (&Inputs, &Tools), clock: Clock<'_>) -> Result<(), String> {
    let words: [&OsStr; 2] = [SPAN.as_ref(), "--help".as_ref()];
    let asked = tool(run, &words, (MEASURES, USAGE_BYTES), clock);
    let (code, text) =
        asked.map_err(|why| format!("KESTRIKE_CELL_TOOLS: the usage text of {SPAN}: {why}"))?;
    roled((code, &text))
}

/// One group of rows as the run ends it: the word that withholds its lines, `None` where they are printed, and the lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) rows: Rows,
    pub(super) withheld: Option<&'static str>,
    pub(super) lines: Vec<String>,
}

/// The id of a row: the kind's word, a dot, the judge's measure and the stretch's suffix.
pub(super) fn id(kind: &str, measure: &str, suffix: &str) -> String {
    format!("{kind}.{measure}{suffix}")
}

/// The measures and the suffix of the rows of `rows`.
pub(super) fn named(rows: Rows) -> (&'static [&'static str], &'static str) {
    match rows {
        Rows::Journal => (&TIMES, JOURNAL),
        Rows::Capture => (&TIMES, CAPTURE),
        Rows::Rate => (&RATE, JOURNAL),
    }
}

/// The groups of a run's rows in the order the run prints them, the span "journal", the span "journal-capture" and the load's rate, each with its lines or the word that withholds them. `ran` is what the run left, `None` for a run that was refused ahead of its tenure; `clean` says that the run's end lets lines stand, as the cell's own end holds it: the device was released, no teardown step failed, no driver's stop is unproven and the limit has not passed. The run reads the limit for the last time behind its last judge run and ahead of the seal of its record, so the limit covers the run up to its last judge: a seal that ends past the limit withholds no line and states no passed limit. `judged` holds the judge runs over the three samples files, in the order of [`FILES`].
///
/// A group's lines are printed where the run's own conditions let them stand ([`Measured::withheld`]), the end is clean and the judge of the group's own file printed one line of each of the group's measures. The words beside the run's own: `end` for an end that is not clean, `unrun` for a run with no tenure, `unjudged` for a file no judge ran over, `judge` for a judge that refused its file, and `lines` for a judge that printed another count of the group's lines than its measures.
pub(super) fn lines(
    ran: Option<&Measured>,
    kind: &str,
    clean: bool,
    judged: [&Judged; 3],
) -> [Group; 3] {
    [Rows::Journal, Rows::Capture, Rows::Rate].map(|rows| {
        let (measures, suffix) = named(rows);
        let judged = judged[file_of(rows)];
        let head =
            |measure: &&str| format!("MEASURE {{\"target\": \"{}\", ", id(kind, measure, suffix));
        // The group's lines stand in the order of its measures, whatever order the judge printed them in.
        let kept: Vec<String> = match judged {
            Some(Ok(lines)) => (measures.iter())
                .filter_map(|measure| lines.iter().find(|line| line.starts_with(&head(measure))))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let withheld = match (ran.map(|ran| ran.withheld(rows)), judged) {
            _ if !clean => Some("end"),
            (None, _) => Some("unrun"),
            (Some(Some(word)), _) => Some(word),
            (Some(None), None) => Some("unjudged"),
            (Some(None), Some(Err(_))) => Some("judge"),
            (Some(None), Some(Ok(_))) if kept.len() != measures.len() => Some("lines"),
            (Some(None), Some(Ok(_))) => None,
        };
        let lines = match withheld {
            None => kept,
            Some(_) => Vec::new(),
        };
        Group {
            rows,
            withheld,
            lines,
        }
    })
}

/// The name of a group of rows in `RECORD`.
fn word(rows: Rows) -> &'static str {
    match rows {
        Rows::Journal => "journal",
        Rows::Capture => "capture",
        Rows::Rate => "rate",
    }
}

/// The id of the row that `line` states, a judge's line as the run relays it: the text between the line's head and the quote that closes its target.
fn target(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
    rest.split_once('"').map(|(id, _)| id)
}

/// One stretch of the run as `RECORD` states it: its phase and length; the rows it sampled, by outcome as the io2 case's record states a span's; `fills`, its acknowledged fills; `records`, `sealed` and `written`, the journal records the log appended and the blocks it sealed and the volume wrote between the stretch's two readings of the log, with both readings under `log`; `boundary_sealed`, the blocks that the log sealed at the stretch's boundary, between a reading ahead of the pass's start and the stretch's opening reading, which `sealed` does not count and whose write `written` can: null for a stretch with no pass's start at its boundary, and the word `unread` for a stretch with one where a reading of the log on one side of that start failed, so that a boundary that was not read is not stated as a run without one; the microseconds under a poll that read a pass in flight and released; `polls`, the steps of the paced rig inside it, each counted in the tenure's clock, and of those polls and the stretch's closing read the ones that read a pass in flight, that read one released and that could not read the storage's word; the serving thread's processor microseconds; and `sealed_unwritten_sampled_most`, the most blocks the log read sealed and not yet written at the stretch's two ends and at its settles that ended published fills, which is a sample of the sealed blocks at those readings and counts no record of the log's open block.
fn stretch(closed: &Closed) -> Value {
    let read = |log: super::tenure::Logged| json!({"records": log.records, "sealed": log.sealed, "written": log.written});
    let (opened, ended, rows) = (closed.opened, closed.closed, closed.span.rows);
    let boundary = match closed.boundary_sealed {
        Boundary::Unstarted => Value::Null,
        Boundary::Unread => "unread".into(),
        Boundary::Sealed(blocks) => blocks.into(),
    };
    json!({
        "phase": closed.span.phase,
        "length_us": closed.span.length_us,
        "completed": rows.completed,
        "hits": rows.hits,
        "refused": rows.refused,
        "failed": rows.failed,
        "fills_refused": rows.fills_refused,
        "fills_failed": rows.fills_failed,
        "fills": closed.fills,
        "records": ended.records.saturating_sub(opened.records),
        "sealed": ended.sealed.saturating_sub(opened.sealed),
        "written": ended.written.saturating_sub(opened.written),
        "log": {"opened": read(opened), "closed": read(ended)},
        "boundary_sealed": boundary,
        "in_flight_us": closed.span.flight.in_flight_us,
        "released_us": closed.span.flight.released_us,
        "cpu_us": closed.span.cpu_us,
        "polls": closed.polls,
        "polls_in_flight": closed.seen.in_flight,
        "polls_released": closed.seen.released,
        "polls_unread": closed.seen.unread,
        "sealed_unwritten_sampled_most": closed.unwritten,
    })
}

/// What the case states of a run's end beside the cell's record.
pub(super) struct Stated<'s> {
    /// What the run left, `None` for a run that was refused ahead of its tenure.
    pub(super) ran: Option<&'s Measured>,
    /// The step that ended the run early, or what refused it.
    pub(super) cut: Option<&'s str>,
    pub(super) groups: &'s [Group; 3],
    /// The digests of the three samples files as the run published them, in the order of [`FILES`], `None` for a file that was not published.
    pub(super) digests: [Option<&'s str>; 3],
    /// The judge runs over the three files, in the same order.
    pub(super) judged: [&'s Judged; 3],
    /// The workload's open-loop rate, its steady seconds and its population, which fix the rows of each stretch.
    pub(super) rate: u64,
    pub(super) steady_s: u64,
    pub(super) population: u64,
    /// The install tick of the run's executable, which each line carries as its member.
    pub(super) install_run: usize,
}

/// The run's end: `ended`, the cell's end of a run that its five phases did not make, which states the cell's members of the build, the inputs and the workload, with the case's own members set over it and the members of the cell's own phases left out ([`UNOBSERVED`]). The run exits 0 where it prints a line; its lines are the groups' lines in their order, each with the io2 case's member. `cut` is the step that ended the run early or what refused it, and for a run that no step cut and that printed no line the word that withheld each group, so a record whose exit is not 0 states by what; it is null for a run that printed a line and that no step cut. `judge` is the refusal of a judge run, the first in the order of the files, null where there was none. `verdict` is null: a run that prints no line exits 1.
///
/// `journal_run` states: under `rows`, for each group, whether its lines were printed, the word that withheld them, the ids of the lines printed and under `lines` each of those lines whole, as the run printed it, so that a reader can hold it to a judgement of its own; under `judged`, for each samples file, whether a judge ran over it and the case took its lines; the digests of the three samples files as the run published them, a cut stretch's file among them, and under `samples_held` what each file holds of the tape as its judge was told it, the roles and the shift of its miss keys; the session of the run's open and whether its log read open; `opening`, the turns and the microseconds of the machine's clock that the wait of the tenure's opening took, whose bound is the working value `opening_bound_s`, with what they leave out and hold: the attach ahead of the wait is in neither, and the wait's last turn, which read the volume live, is none of the turns while its time is part of the microseconds; each stretch that closed ([`stretch`]); the pass's units, pace, encode time, whether it ran intact to its end, and the three things that word holds: `proven`, whether the storage gave it the proof that its cut may publish, `stage_ended`, whether it reached its ended stage, and `ended`, what ended it early; `polls`, the polls counted in the tenure's clock, apart for the spans that closed, for the pass's unpaced end, for the drain behind the run and for the read of the check behind that drain, with their sum: the pass's end is the rest of the run's own count behind the spans that closed, so for a run that was cut inside a span the polls of the cut stretch stand under it, and no further counter sets them apart; beside `polls_a_ns`, the polls that move that clock by one nanosecond, and `clock_polls_most`, the poll that sets the clock's last reading; where the unwritten blocks were read; `cut_in`, the stretch whose own step cut the run; each judge's refusal; and the working values, with the workload's rate, steady seconds and population, which fix the rows of each stretch.
pub(super) fn recorded(mut ended: Ended, stated: Stated<'_>) -> Ended {
    let Stated {
        ran,
        cut,
        groups,
        digests,
        judged,
        rate,
        steady_s,
        population,
        install_run,
    } = stated;
    let printed = groups.iter().flat_map(|group| &group.lines);
    ended.measures = printed.map(|line| membered(line, install_run)).collect();
    ended.exit = i32::from(ended.measures.is_empty());
    // A run that printed no line and that no step cut states what withheld each group: a record whose exit is not 0 says by what.
    let unprinted = || {
        let words = groups.iter().map(|group| {
            let why = group.withheld.unwrap_or("lines");
            format!("{} {why}", word(group.rows))
        });
        format!("no line: {}", words.collect::<Vec<String>>().join(", "))
    };
    let cut = match (cut, ended.exit) {
        (Some(cut), _) => Some(clipped(cut).to_owned()),
        (None, 0) => None,
        (None, _) => Some(unprinted()),
    };
    let refusal = |judged: &Judged| match judged {
        Some(Err(why)) => Value::from(clipped(why)),
        _ => Value::Null,
    };
    let rows: serde_json::Map<String, Value> = (groups.iter())
        .map(|group| {
            let targets: Vec<&str> = group.lines.iter().filter_map(|line| target(line)).collect();
            let printed = group.lines.iter().map(|line| membered(line, install_run));
            let stated = json!({
                "printed": group.withheld.is_none(),
                "withheld": group.withheld,
                "targets": targets,
                "lines": printed.collect::<Vec<String>>(),
            });
            (word(group.rows).to_owned(), stated)
        })
        .collect();
    let closed = ran.map_or(&[][..], |ran| &ran.closed[..]);
    let pass = ran.map(|ran| {
        json!({
            "units": ran.units,
            "pace_us": ran.pace_us,
            "encode_us": ran.encode_us,
            "intact": ran.intact,
            "proven": ran.proven,
            "stage_ended": ran.pass_ended,
            "ended": ran.pass_cut.as_ref().map(|cut| clipped(&cut.what)),
        })
    });
    let record = &mut ended.record;
    // The cell's end states what its five phases observed; this run makes none of them and states its stretches itself, so those members are left out and not stated as empty or as zero.
    if let Some(members) = record.as_object_mut() {
        for name in UNOBSERVED {
            members.remove(name);
        }
    }
    record["exit"] = ended.exit.into();
    record["cut"] = cut.into();
    record["measures"] = ended.measures.len().into();
    record["verdict"] = Value::Null;
    record["judge"] = (judged.iter())
        .map(|judged| refusal(judged))
        .find(|refusal| !refusal.is_null())
        .unwrap_or(Value::Null);
    // The three files' members stand under the names of their stretches, in the order of the files.
    let by_file = |stated: [Value; 3]| {
        let [load, journal, capture] = stated;
        json!({"load": load, "journal": journal, "capture": capture})
    };
    let held = ran.map(|ran| {
        by_file(filed(ran.misses).map(|filed| json!({"roles": filed.roles, "shift": filed.shift})))
    });
    let polls = ran.map(|ran| {
        let spans: u64 = ran.closed.iter().map(|closed| closed.polls).sum();
        let CheckPolls { drain, read } = ran.checked;
        json!({
            "spans": spans,
            "pass_end": ran.polls.saturating_sub(spans),
            "drain": drain,
            "check_read": read,
            "all": ran.polls.saturating_add(drain).saturating_add(read),
        })
    });
    record["journal_run"] = json!({
        "rows": rows,
        "samples_sha256": by_file(digests.map(Value::from)),
        "samples_held": held,
        "session": ran.and_then(|ran| ran.session),
        "log_open": ran.is_some_and(|ran| ran.logged),
        "opening": (ran.and_then(|ran| ran.opening)).map(|took| json!({
            "polls": took.polls,
            "us": took.us,
            "leaves_out": "the attach ahead of the wait, which is in neither; the wait's last turn, which read the volume live, is none of the polls, and its time is part of the microseconds",
        })),
        "stretches": closed.iter().map(stretch).collect::<Vec<Value>>(),
        "pass": pass,
        "polls": polls,
        "polls_a_ns": POLLS_A_NS,
        "clock_polls_most": super::layout::CLOCK_POLLS,
        "unwritten_read_at": "the two ends of each stretch and each settle of it that ended published fills",
        "cut_in": ran.and_then(|ran| ran.cut_in),
        "judge": by_file(judged.map(refusal)),
        "judged": by_file(judged.map(|judged| matches!(judged, Some(Ok(_))).into())),
        "working": {
            "in_flight_share_percent": SHARE_PERCENT,
            "pace_gap_s": GAP_S,
            "requests_per_second": rate,
            "steady_s": steady_s,
            "population": population,
            "opening_bound_s": OPENING.as_secs(),
        },
    });
    ended
}

/// The members of the cell's record that state what the cell's five phases observed: its opens, the gets it reported from the draining state and the payload writes of each phase, the seconds of its drives, the wait of its restart, the word of its journal and the phases it closed. This run opens its own tenure with its log open and closes no phase of the cell's, so its record leaves them out; `journal_run` states what the run observed.
pub(super) const UNOBSERVED: [&str; 7] = [
    "opens",
    "gets_reported_from_draining",
    "payload_writes",
    "drive_seconds",
    "restart_wait_us",
    "journal",
    "phases",
];

/// The word of a group that a failed seal of the run's record withheld.
pub(super) const UNSEALED: &str = "seal";

/// Turns the groups of `record`, a run's record, where its seal failed: the cell's seal amends a record whose publication failed to exit 1 with no measure and the failure's kind under `unsynced`, and no line of such a run is printed, so each group reads as withheld by [`UNSEALED`] with no id, and a record that stated no cut states the seal as its cut. Returns whether the record was one whose seal failed.
pub(super) fn unsealed(record: &mut Value) -> bool {
    let failed = record
        .get("unsynced")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(kind) = failed else {
        return false;
    };
    for rows in [Rows::Journal, Rows::Capture, Rows::Rate] {
        record["journal_run"]["rows"][word(rows)] =
            json!({"printed": false, "withheld": UNSEALED, "targets": [], "lines": []});
    }
    if record["cut"].is_null() {
        record["cut"] = format!("{UNSEALED}: the record's publication: {kind}").into();
    }
    true
}

/// What one publication of the run's record gives its seal: the file that it wrote, where the writer handed that file back, beside its result. The start commit's writer hands no file back.
pub(super) type Published = (Option<std::fs::File>, std::io::Result<()>);

/// The bytes of one publication of the run's record as the seal hands them on: a record that states the seal's failure under `unsynced`, which is the cell's amended one, with its groups turned ([`unsealed`]), and every other publication's bytes as they are.
fn turned(line: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(line).ok();
    let record = text.and_then(|text| serde_json::from_str::<Value>(text).ok());
    let turned = record.and_then(|mut record| unsealed(&mut record).then_some(record));
    match turned {
        Some(record) => format!("{record}\n").into_bytes(),
        None => line.to_vec(),
    }
}

/// The cell's seal of the run's record with the groups turned inside its one amendment. The cell's seal amends a record whose first publication failed to exit 1 with no measure and publishes the amended record in the first one's place, only where that first failure reads neither as another writer's entry at the record's name nor as a staging conflict; it leaves what the case stated of its groups, which would read as printed beside no line. So the amended publication carries the groups turned ([`turned`]), and the end that the run prints is turned the same way: where the amendment went through, the record at the name is the one the run prints. No write of the record follows the seal: where the seal kept another writer's entry at the name, or its amended publication failed, the file stays as the seal left it, and the run, which then reads exit 1 with no measure, prints no row. `stood`, `publish`, `retire` and `settle` are the seal's own, as the cell's `sealed_by` of this tree states them; the seal is reached through the tenure's form ([`tenure_form::sealed_over`]), since the start commit's seal takes a publication's result alone.
pub(super) fn sealed_turned(
    ended: Ended,
    stood: Option<std::fs::File>,
    mut publish: impl FnMut(&[u8]) -> Published,
    mut retire: impl FnMut(&[std::fs::File]) -> bool,
    settle: impl Fn(&str),
) -> Ended {
    let mut turning = |line: &[u8]| publish(&turned(line));
    let mut ended = tenure_form::sealed_over(ended, stood, &mut turning, &mut retire, &settle);
    unsealed(&mut ended.record);
    ended
}

/// [`sealed_turned`] over the state directory of `inputs`, as the cell's `sealed` seals a record there: the caller holds the directory's owner lock where `locked`, and with no lock the record reads exit 1 with `unsynced` and the seal reads, writes and removes nothing in the directory. The entry that stood at the record's name, each publication and the retirement are the tree's own, through the tenure's form: the cell's `sealed` keeps its retirement and its sync private to its module, and the start commit's seal holds neither a file of a publication nor a sync. The sync behind a replaced publication and behind a retirement that removed nothing is the cell's `state::sync_directory`, whose failure is said on the error stream.
fn sealed(inputs: &Inputs, ended: Ended, locked: bool) -> Ended {
    let (dir, name) = (&inputs.state, RECORD);
    let stood = locked.then(|| tenure_form::standing(dir, name)).flatten();
    let publish = |line: &[u8]| match locked {
        true => tenure_form::published(dir, name, line),
        false => {
            let unlocked = std::io::Error::new(std::io::ErrorKind::WouldBlock, "the owner lock");
            (None, Err(unlocked))
        }
    };
    let retire = |held: &[std::fs::File]| locked && tenure_form::retired(dir, name, held);
    let settle = |behind: &str| {
        if let Err(error) = state::sync_directory(dir) {
            let kind = error.kind();
            said::said(format_args!(
                "measure: {name}: the state directory's sync behind {behind}: {kind:?}"
            ));
        }
    };
    sealed_turned(ended, stood, publish, retire, settle)
}

/// Seals the run's record and prints its end as the cell's `finished_held` does. The seal is the module's own over the cell's ([`sealed`]): where it fails, the groups are turned inside its one amendment and in the end that is printed, ahead of the print, so the run prints no line and a record whose groups read as withheld by the seal, and the record at the name states the same wherever the amendment went through. `hold` runs behind the print, as the cell's does.
pub(super) fn finished(
    inputs: &Inputs,
    ended: Ended,
    locked: bool,
    out: &mut impl Write,
    hold: impl FnOnce(),
) -> i32 {
    let _said = said::Deferred::begin();
    let ended = sealed(inputs, ended, locked);
    let printed = (ended.measures.iter())
        .try_for_each(|measure| {
            let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
            tagged(out, tag, text)
        })
        .and_then(|()| tagged(out, "RECORD", &ended.record.to_string()));
    let exit = match printed {
        Ok(()) => ended.exit,
        Err(error) => {
            said::said(format_args!("measure: standard output: {:?}", error.kind()));
            1
        }
    };
    hold();
    exit
}

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures fills and hits of a workload of kind io2
in a tenure whose suffix log is open, on one Multi-Attach io2 volume, which it binds as that text's volume:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2_journal::measure::measure --nocapture
with that text's variables and KESTRIKE_CELL_ADMITTED_SERIAL as the io2 entry reads it, and under every class
of that text but characterization. It refuses by name, ahead of the input check, the state directory and the
device: KESTRIKE_CELL_STEP, since it takes no step gate; KESTRIKE_CELL_TARGETS under every class but
candidate, where the input check asks for it: the entry hands it on, RECORD states the digest of its sealed
copy, and no judge of this entry reads it, since no row of its run is a target of the kind;
KESTRIKE_CELL_OWNER, KESTRIKE_CELL_COMPARE, KESTRIKE_CELL_ENDS, KESTRIKE_CELL_CLOCK,
KESTRIKE_CELL_FILLS_IN_FLIGHT, KESTRIKE_CELL_GETS_IN_FLIGHT, KESTRIKE_CELL_JOURNAL, KESTRIKE_CELL_BODIES and
KESTRIKE_CELL_ARRIVAL_US where one is set, whatever its value, since the run's tenure is this module's own:
it turns its own owner on its own clock with its log open, draws and compares whole bodies, holds the
shape's concurrency in flight and ends behind its second span; and an admitted serial of another form than
1 to 20 printable ASCII characters with no space and no =. An input at or below cell-samples-load or
cell-samples-capture in the state directory is refused as well,
and so, ahead of the bind, are a KESTRIKE_CELL_LIMIT_S below what the run needs by its plan, which is 180
seconds for the opening's wait, the last due row of each of the two spans and 30 seconds for the pass's end,
and an entry at cell-samples-load.tmp, cell-samples.tmp, cell-samples-capture.tmp or cell-record.tmp in the
state directory, the staging names of the files the run publishes: the entry is named and stays.
One run is one tenure: a zeroing of the prefix of the tenure's plan, a cold open, the opening of the suffix
log behind a first capture pass and Publish over a store of the run's own, a closed-loop load of the tape's
load rows, the span journal, which plays the tape's steady rows at their intended times with no pass in
flight, the span journal-capture, which plays them again under one paced capture pass with each miss key
raised by the first span's count of misses, the pass's unpaced end and the stop.
The run prints five lines, each under the kind's word and with the member warm_install_run:
fill-latency-p99-journal and hit-latency-p99-journal of the span journal, fill-latency-p99-journal-capture and
hit-latency-p99-journal-capture of the span journal-capture, and fill-throughput-journal of the load. The
judge runs on a sealed copy of a samples file a stretch: cell-samples-load holds the load, cell-samples the
span journal and cell-samples-capture the span journal-capture. Each is judged apart by the tool span-judge
with --roles and --shift, which names the rows a file holds: load and 0 for the first, steady and 0
for the second, and steady and the first span's count of misses for the third. RECORD states the three under
samples_held. A stretch that is cut leaves its file as the cut found it, with its phase open behind the rows
it wrote: the file is published so and judged by nobody, and no other stretch's file holds a row of it.
A group of lines is printed only where its own stretch stands. The load's line: the load ran whole with the
log open and no fill refused. The lines of the span journal: no poll of the span read a pass in flight or
released, whatever time its reads sum, each poll read the storage's word, the log read open at the span's
two ends, no fill was refused, and the log's records rose by the span's acknowledged fills. The lines of the
span journal-capture: the same, but the pass stood in flight for 95 percent of the span or more, counted
from a reading behind the pass's start with the time up to a poll that could not read the word left out,
read released at no poll, and ran intact to its end. A group that is withheld states one word in RECORD:
cut, unrun, samples, flight, unread, released, share, records, pass, end, unjudged, judge, lines or seal.
The other groups are printed. A cut of the tenure outside its stretches and an end
that is not clean (a failed release or teardown step, an unproven stop, a passed limit) withhold every line,
and so does a seal of the record that fails: the groups then read seal, ahead of the print. The limit is read
for the last time behind the last judge run and ahead of the record's seal: it covers the run up to its last
judge, and a seal that ends past it withholds nothing.
The run exits 0 where it printed a line and 1 where it printed none, and its cut then states by what. It
exits 2 with this text where it is refused ahead of its bind: for a refused variable, a short limit, an entry
at a staging name, a process that is not root in the host's PID namespace, a state directory whose lifecycle
lock another command of the cell holds and a refused admission. It exits 2 with one line and no more where
the tools program lacks the tool span-judge: the run asks the program that tool's usage text, by
span-judge --help, ahead of its admission, and a program whose answer is no usage text that names --roles is refused there by
KESTRIKE_CELL_TOOLS, since it could judge no file of the run behind its release. The run holds that lock from ahead of its
admission until its release or its hand-back has returned, so a start, fill, check or measure of the cell in
its state directory ends as busy until then, and a stop waits up to its own limit.
RECORD states the cell's members of the build, the inputs and the workload, exit, cut, measures and
judge, and leaves out what the cell states of its own five phases. Under journal_run it states: rows, for
each group whether it was printed, the word that withheld it, the ids printed and each printed line whole;
judged, for each samples file whether a judge ran over it and the run took its lines; samples_sha256 and
samples_held of the three files; session and log_open; stretches, for the load and each span that closed its
length, its rows by outcome, its acknowledged fills, the journal records appended and the blocks sealed and
written with the log's reading at both ends, boundary_sealed, the blocks that the pass's start sealed at the
capture span's boundary, ahead of that span's opening reading, or the word unread where a reading of the log
beside that start failed, the microseconds under a poll that read a pass
in flight and released, the polls of the paced rig, each counted in the tenure's clock, with those of them
and of the closing read that read a pass in flight, that read one released and that could not read the
word, the thread's processor microseconds, and sealed_unwritten_sampled_most, the most sealed blocks read
unwritten at the stretch's two ends and at its settles that ended published fills, a sample that counts no
record of the log's open block; opening, the turns and the microseconds that the wait of the tenure's opening
took, with what they leave out and hold (the attach is in neither, and the turn that read the volume live is
none of the turns while its time is part of the microseconds), under the working value opening_bound_s; pass,
its units, pace, encode
time, whether it ran intact, and the three things that holds: proven, stage_ended and ended, what ended it
early; polls, the tenure's count apart for the spans that closed, the
pass's end, the drain behind the run and the read of the check behind it, with their sum, polls_a_ns and
clock_polls_most; cut_in, the stretch whose own step cut the run; each judge's refusal; and the working
values, the workload's rate, steady seconds and population among them. The case judged of this module reads
that record and the three samples files, and runs the judge again over each file whose lines were printed.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The end of a run whose tools program lacks what the run needs of it: one line that says what, and exit 2.
fn lacking(why: &str) -> i32 {
    said::said(format_args!("measure: {why}"));
    2
}

/// The variable of the first path of `given`, a run's input paths with their variables, that stands at or below a name the run publishes a samples file of its own under in the state directory `state`, the load's or the capture span's, or that name with `.tmp` behind it: each path as given and as it resolves is held against those names under the state directory as it resolves. The cell's own check of the inputs reserves the names its run writes, the name of the span "journal"'s file among them, and these two are none of them. The io2 case's check of the same name walks each level of a path and of the links it leads through; this one reads the two spellings of each path and no more.
pub(super) fn reserved(
    state: &Path,
    given: &[(&'static str, Option<&PathBuf>)],
) -> Option<&'static str> {
    let state = std::fs::canonicalize(state).ok()?;
    let own = |path: &Path| {
        let first = path
            .strip_prefix(&state)
            .ok()
            .and_then(|below| below.components().next());
        (first.and_then(|first| first.as_os_str().to_str())).is_some_and(|name| {
            let name = name.strip_suffix(".tmp").unwrap_or(name);
            name == LOAD_SAMPLES || name == CAPTURE_SAMPLES
        })
    };
    let taken = |path: &PathBuf| {
        own(path) || std::fs::canonicalize(path).is_ok_and(|resolved| own(&resolved))
    };
    (given.iter()).find_map(|(name, path)| path.is_some_and(taken).then_some(*name))
}

/// The staging name of the first of the four files that the run publishes, the three samples files and the record, at which an entry stands in the held state directory `held`: the file's name with `.tmp` behind it. The cell's publication writes a file at that name and renames it, and refuses where the name links another file than the one it wrote: an entry that stands there ahead of the run would refuse the file's publication behind both spans. The run removes no such entry, which it did not write.
pub(super) fn staged_at(held: &Path) -> Option<String> {
    let mut names = FILES.into_iter().chain([RECORD]);
    let staged = names.find(|name| state::staged(held, name));
    staged.map(|name| format!("{name}.tmp"))
}

/// The cell's lifecycle lock of the state directory that `guard` holds, taken without waiting through the guard's held form by the cell's own `lifecycle`, the call that the io2 case's guard makes. While the returned file lives, a start, fill, check or measure of the cell in that directory ends as busy, and a stop waits for the lock up to its own limit. A lock that another command holds refuses the run with the io2 case's [`BUSY`], and every other failure with its kind, each by the state's variable.
pub(super) fn cycle_held(guard: &AdmittedDir) -> Result<std::fs::File, String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    lifecycle(&guard.held()).map_err(|error| match error.kind() {
        std::io::ErrorKind::WouldBlock => stated(BUSY.to_owned()),
        kind => stated(format!("the lifecycle lock: {kind:?}")),
    })
}

/// Removes the load's and the capture span's samples file that an earlier run left in the held state directory `held`, where a regular file stands at its name; an entry there that is no regular file is another writer's and refuses the run, ahead of either removal. The cell's own retirement takes the file of the span "journal", which stands at the cell's name. The io2 case's removal of its capture file is private to that module, so this module holds its own.
pub(super) fn stale(held: &Path) -> Result<(), String> {
    let mut left = Vec::new();
    for name in [LOAD_SAMPLES, CAPTURE_SAMPLES] {
        match std::fs::symlink_metadata(held.join(name)) {
            Ok(entry) if entry.is_file() => left.push(name),
            Ok(_) => return Err(format!("{name}: no regular file")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
        }
    }
    let removed = |name: &str| {
        state::remove(held, name).map_err(|error| format!("{name}: {:?}", error.kind()))
    };
    left.into_iter().try_for_each(removed)
}

/// Publishes a samples file of the run as `name` in the directory the owner lock `lock` holds, and seals a copy of a whole one: the digest of the bytes it published, which `RECORD` states, and the sealed copy, which the file's judge reads, where the file is whole, the copy was sealed and its digest is the text's. A file whose stretch did not begin holds its header alone and is not published. A file whose stretch was cut is published as the cut found it, with its phase open behind the rows it wrote, and no copy of it is sealed: no judge reads it.
pub(super) fn published(
    lock: &OwnerLock,
    name: &str,
    samples: &Samples,
) -> Option<(String, Option<Pinned>)> {
    let text = samples.text();
    text.lines().nth(1)?;
    let held = binding::held_state(lock);
    state::publish(&held, name, text.as_bytes()).ok()?;
    let digest = sha256_of(text.as_bytes());
    let sealed = || Pinned::of(text.as_bytes()).ok();
    let copy = samples.whole().then(sealed).flatten();
    let copy = copy.filter(|copy| copy.sha256() == digest);
    Some((digest, copy))
}

/// What a run's tenure and the release behind it left: the run's value or what refused it, the release, a failed teardown step, and whether a driver's stop is unproven.
pub(super) struct Tenured {
    pub(super) ran: Result<Measured, String>,
    pub(super) released: Released,
    pub(super) teardown: Option<String>,
    pub(super) unstopped: bool,
    /// A driver's stop is unproven behind a tenure that ran: the run then writes the stop mark at its end.
    pub(super) unproven: bool,
}

/// The cell's conclusion of a tenure, for a run whose value is the journal run's: a tenure that was refused is concluded by the cell's own `concluded`, and one that ran by the cell's rule for its stop, which that function states for the five phases' value alone: a clean stop and a failed teardown step behind a proven stop release the device, and an unproven stop does not.
pub(super) fn tenure_concluded(
    ran: Result<(Measured, Stopped), Untenured>,
    release: impl FnOnce() -> Released,
) -> Tenured {
    let (ran, stopped) = match ran {
        Ok(ran) => ran,
        Err(refused) => {
            let refused: Result<(Ran, Stopped), Untenured> = Err(refused);
            let Concluded {
                ran,
                released,
                teardown,
                unstopped,
                unproven,
            } = concluded(refused, release);
            return Tenured {
                ran: Err(ran.err().unwrap_or_default()),
                released,
                teardown,
                unstopped,
                unproven,
            };
        }
    };
    let (teardown, unstopped) = match stopped {
        Stopped::Clean => (None, false),
        Stopped::Unfinished(what) => (Some(what), false),
        Stopped::Unproven(what) => (Some(what), true),
    };
    let released = match unstopped {
        true => Err("no release behind an unproven driver stop".to_owned()),
        false => release(),
    };
    Tenured {
        ran: Ok(ran),
        released,
        teardown,
        unstopped,
        unproven: unstopped,
    }
}

/// `command` holds each line the run sends through `said` until the run returns, and the lines SPDK and DPDK log with them, as the io2 case's command does.
fn command(var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { HeldLog::begin() };
    let exit = queued(|| measured(var));
    drop(held);
    exit
}

fn measured(var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let Entered {
        serial,
        checked,
        targets_sha256,
        bytes,
    } = match entered(var) {
        Ok(entered) => entered,
        Err(reason) => return usage(&reason),
    };
    let var = &serial_reader(var, serial.as_deref());
    // The sealed copy of a candidate's targets file stays with `checked` until the run's end.
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        cpus,
        hugepages,
        ..
    } = checked;
    let limit_us = plan.limit_us;
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let binder = match admitted(var, host, &inputs.state, &workload.kind) {
        Ok(binder) => binder,
        Err(reason) => return usage(&reason),
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    // The run's guard is the io2 case's: a second run of either entry in this directory is refused while this one lives. The admission takes its owner lock through the guarded directory and is held to that directory's numbers behind it.
    let guard = match AdmittedDir::at(&inputs.state) {
        Ok(guard) => guard,
        Err(reason) => return usage(&reason),
    };
    if let Some(name) = staged_at(&guard.held()) {
        return usage(&format!(
            "{name}: an entry stands at this staging name in the state directory, and the publication of the run's file would refuse it behind both spans; the run removes no entry that it did not write"
        ));
    }
    // The rule of mode and owner comes ahead of the lifecycle lock, whose acquisition makes the lock file: a directory that the rule refuses gains no entry. The run holds the lock until its release or its hand-back has returned.
    let cycle = state_rule(&guard.held().join("."), 0)
        .map_err(|why| format!("KESTRIKE_CELL_STATE: {why}"))
        .and_then(|()| cycle_held(&guard));
    let cycle = match cycle {
        Ok(cycle) => cycle,
        Err(reason) => return usage(&reason),
    };
    // The tool of the spans is asked of the tools program here, under the lifecycle lock and ahead of the admission: the tool runner's stage file is made and removed in the guarded directory. A program that was not pinned is refused behind the admission, ahead of the bind, as it was.
    if let Ok(tools) = &tools {
        let staging = Inputs {
            state: guard.held(),
            ..inputs.clone()
        };
        let mut now = clock_us;
        if let Err(reason) = judge_form((&staging, tools), (&mut now, limit_us)) {
            return lacking(&reason);
        }
    }
    let through = Base {
        state: guard.held().join("."),
        ..inputs.base()
    };
    let probe = |lock: &OwnerLock| {
        let host = Reads::host(&binder).instance_and_boot();
        let (_, boot) = host.ok_or("the host's identity")?;
        marked(&binding::held_state(lock), &boot)?;
        tenure_form::probed(serial.as_deref(), &inputs, &binder, lock)
    };
    let Admitted { device, lock, left } = match admit(&through, 0, probe) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    if guard.identity().is_none() || identity(&lock) != guard.identity() {
        return usage(GUARDED_ELSEWHERE);
    }
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    // Behind the admission the bind, the tenure and the release go through the path the admission's lock resolved.
    let binder = Io2::over(Binder::new(
        Reads::host(&binder).clone(),
        inputs.state.clone(),
    ));
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: (tools.as_ref().ok()).map(|tools| tools.sha256().to_owned()),
        workload_sha256: workload_sha256.clone(),
        wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),
        samples_sha256: None,
        targets_sha256,
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        install_run: warm_cycle::install_run(),
        io: None,
        shape,
        cpus,
        generator: Value::Null,
        hugepages,
    };
    let install_run = provenance.install_run;
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let held = binding::held_state(&lock);
    let retired = begun(&held, &device, left)
        .and_then(|()| stale(&held).map_err(|why| (why, standing_of(device.step))));
    let Tenured {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match retired
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            // The cell's tool runner makes and removes its stage file under the state path it is handed: the guard's held form keeps that file in the admitted directory.
            let staging = Inputs {
                state: guard.held(),
                ..inputs.clone()
            };
            let tape = taped(
                (&staging, tools),
                (&workload.kind, &workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            // The tenure is held to the admitted directory by a descriptor of it that the io2 stand's tenure is lent.
            let admitted_in = std::fs::File::open(guard.held()).ok();
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                let of = tenure_form::tenures(
                    (&inputs.state, guard.identity()),
                    &binding,
                    &plan.shape,
                    (&inputs.run, inputs.cycle),
                    plan.limit_us,
                    &device.boot,
                    &binder,
                );
                let over = |volume: &mut Volume<'_, '_>| {
                    run::measured(volume, &inputs.state, &plan, tape, clock_us)
                };
                let last = |ran: &Measured| ran.session;
                let (io, admitted_in) = (&mut provenance.io, admitted_in.as_ref());
                tenured(&of, io, &mut custody, admitted_in, over, last)
            });
            tenure_concluded(ran, || {
                release(&device.serial, Some(&binding), &binder, || limit_us)
            })
        }
        Err((why, standing)) => Tenured {
            ran: Err(why),
            released: unwound(&device, standing, (&binder, &guard), limit_us),
            teardown: None,
            unstopped: false,
            unproven: false,
        },
    };
    drop(cycle);
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    // The run seals in the directory it was admitted in: under the tenure's own lock where an unproven stop left it in custody, and else under the lock of that directory taken again through the guard's held form, where it holds the guard's directory and the state path still names it.
    let again = || {
        let lock = OwnerLock::acquire(&guard.held()).ok()?;
        let here = guard.identity().is_some() && identity(&lock) == guard.identity();
        (here && binding::state_held(Some(&lock), &inputs.state).is_ok()).then_some(lock)
    };
    let sealing = custody.or_else(again);
    let left = ran.as_ref().ok();
    // Each samples file whose stretch began is published, a cut stretch's as the cut found it, and a sealed copy of each whole one is kept for its judge.
    let files = match (left, sealing.as_ref()) {
        (Some(left), Some(lock)) => [
            published(lock, LOAD_SAMPLES, &left.load),
            published(lock, SAMPLES, &left.journal),
            published(lock, CAPTURE_SAMPLES, &left.capture),
        ],
        _ => [None, None, None],
    };
    provenance.load_end = load();
    let ended_clean = released.is_ok() && provenance.teardown.is_none() && !unstopped;
    let judge = |rows: Rows| -> Judged {
        let file = file_of(rows);
        let (_, copy) = files[file].as_ref()?;
        let (left, copy) = (left?, copy.as_ref()?);
        let filed = filed(left.misses)[file];
        let stands = left.withheld(rows).is_none();
        if !(ended_clean && stands && inside(clock_us(), limit_us)) {
            return None;
        }
        let judged = || {
            let tools = tools.as_ref().map_err(Clone::clone)?;
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            // The tool runner's stage file is made and removed in the locked directory, whatever the state directory's name leads to.
            let held = sealing_inputs(&inputs, sealing.as_ref());
            let mut now = clock_us;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let copied = (copy.path(), filed);
            let over = (copied.0.as_path(), copied.1);
            let lines = relayed_as((&held, tools), &workload.kind, over, clock, named(rows))?;
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            tools.unchanged((&mut now, limit_us))?;
            Ok(lines)
        };
        Some(judged())
    };
    // Each file is judged apart, by its own role and shift, in the order of the files.
    let judged = [Rows::Rate, Rows::Journal, Rows::Capture].map(judge);
    let judged = judged.each_ref();
    // The limit's last look stands here, behind the last judge run and ahead of the seal of the record: the limit covers the run up to its last judge.
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let digest = |file: usize| files[file].as_ref().map(|(digest, _)| digest.as_str());
    provenance.samples_sha256 = digest(file_of(Rows::Journal)).map(str::to_owned);
    let clean = ended_clean && !provenance.limit_reached;
    let groups = lines(left, &workload.kind, clean, judged);
    let cut = match &ran {
        Ok(left) => left.cut.as_ref().map(|cut| cut.what.clone()),
        Err(why) => Some(why.clone()),
    };
    // The cell's end of a run that its five phases did not make states the cell's members of the record; the case sets its own over them.
    let refused: Result<&Ran, String> = Err(cut.clone().unwrap_or_default());
    let unjudged = || Ok(Vec::new());
    let base = ended(
        (&inputs, &workload.kind),
        refused,
        released,
        unjudged,
        provenance,
    );
    let digests = [0, 1, 2].map(digest);
    let ended = recorded(
        base,
        Stated {
            ran: left,
            cut: cut.as_deref(),
            groups: &groups,
            digests,
            judged,
            rate: plan.rate,
            steady_s: plan.steady_s,
            population: plan.population,
            install_run,
        },
    );
    let locked = sealing.is_some();
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    let hold = || {
        if unproven {
            let boot = || Some(device.boot.clone());
            mark_written(&sealed_in.state, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let exit = finished(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing, unstopped);
    exit
}

/// The measured run of a journal tenure on a bound Multi-Attach io2 volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume that is bound or bindable, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    said::entered();
    std::process::exit(command(&|name| std::env::var_os(name)));
}
