//! The ignored case `measure` of the journal tenure: one run on a bound Multi-Attach io2 volume, with the rows of its load and of its two spans and a `RECORD` that states what each row stands on. The run is `run::measured` over the bound volume's stand: a zeroing of the plan's prefix, the cold open with its log, the closed-loop load, the span "journal" with no pass in flight, the span "journal-capture" under one paced pass, the pass's end and the shut.
//!
//! - WORDS-AHEAD-OF-THE-DEVICE: the case reads the io2 case's variables by that case's readers. It refuses a step gate, a targets file, each variable of the cell that its run gives no meaning and an admitted serial of another form, each by its variable's name ([`words`]), ahead of the cell's input check and so ahead of every read of the state directory and of the device. No row of this run is a target of the kind, so a targets file has no meaning here.
//! - CONDITIONS-AHEAD-OF-THE-PRINT: a row is printed only where its stretch's own conditions hold ([`Measured::withheld`]), the run's end is clean, and the judge printed each line of the row's group ([`lines`]). A group that is withheld states one word of why in `RECORD`, and the other groups are printed all the same.
//! - THE-RECORD-IS-THE-CELL'S: the record's members of the build, the inputs and the workload are the cell's own, as the io2 case's record states them; the case adds its exit, its cut, its count of lines, its verdict, its judge's refusal and the member `journal_run` ([`recorded`]).
//!
//! The case takes the cell's admission under the io2 case's guard of the state directory, with the checks its own items state. It does not pin the identity claim or its output names under the admission's lock, compare an input with the reserved entries by device and inode, ask a busy release again or repair a record whose lines were not delivered: the io2 case's items for those are private to that module.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::binding::{self, Binder, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::inputs::{Base, Inputs, USAGE};
use super::super::cell::measure::{
    Admitted, Checked, Concluded, MARK_PAUSE, Reads, Stopped, Untenured, admit, approved, begun,
    bind, checked, clock_us, concluded, finished_held, inside, mark_written, marked, parted,
    queued, regular, release, runnable, sealing_inputs, settled, staged, timely,
};
use super::super::cell::owner::Cut;
use super::super::cell::phases::Ran;
use super::super::cell::record::{self, Ended, Provenance, Released, SAMPLES, ended, membered};
use super::super::cell::said;
use super::super::cell::samples::Samples;
use super::super::cell::state;
use super::super::cell::tools::{
    Pinned, Printed, children_awaited, limits_as_errors, sha256_of, taped,
};
use super::super::io2::admission::{Io2, admitted};
use super::super::io2::measure::{
    AdmittedDir, GUARDED_ELSEWHERE, class_admitted, load, relayed, reread, standing_of, stepped,
    unwound,
};
use super::super::io2::pass::GAP_S;
use super::super::io2::relay::clipped;
use super::super::io2::stand::{Volume, tenured};
use super::super::io2::tenure::{
    SHARE_PERCENT, Stand as Io2Stand, Stretch, UNHELD, held_form, identity,
};
use super::layout::POLLS_A_NS;
use super::run::{self, Arm, Closed, Measured, Rows, Stand};
use super::tenure::OPENING;
use super::tenure_form;
use crate::storage::warm_cycle;

/// What stands behind the kind's word and a judge's measure in the id of a row of the span "journal" and of the load, and of the span "journal-capture".
pub(super) const JOURNAL: &str = "-journal";
pub(super) const CAPTURE: &str = "-journal-capture";

/// The judge's measures of a span's two rows, and of the load's row.
pub(super) const TIMES: [&str; 2] = ["fill-latency-p99", "hit-latency-p99"];
pub(super) const RATE: [&str; 1] = ["fill-throughput"];

/// The measures the case takes of the first samples file's judge run: the span "journal" under `steady` and the load under `load`.
const FIRST: [&str; 3] = [TIMES[0], TIMES[1], RATE[0]];

/// The name of the second samples file in the state directory, the capture span's: the name the io2 case publishes its capture samples under.
pub(super) const CAPTURE_SAMPLES: &str = "cell-samples-capture";

/// The refusal of a run that names a targets file.
pub(super) const TARGETED: &str = "KESTRIKE_CELL_TARGETS: this entry reads no targets file: no row of its run is a target of the kind";

/// The variables of the cell's input check that this run gives no meaning, each named behind `KESTRIKE_CELL_`: they choose the cell's owner, the compare and the form of a body, the phase a run ends behind, the clock and the journal of the cell's tenures and the requests the cell holds in flight. The run's tenure is the module's own: it turns its own owner on its own clock with its log open, draws and compares whole bodies, holds the shape's concurrency in flight and ends behind its second span.
pub(super) const UNREAD: [&str; 8] = [
    "OWNER",
    "COMPARE",
    "ENDS",
    "CLOCK",
    "FILLS_IN_FLIGHT",
    "GETS_IN_FLIGHT",
    "JOURNAL",
    "BODIES",
];

/// The words that the run refuses ahead of the cell's input check, each by its variable's name, and the serial that the run's caller admitted for the volume: a step gate, which the io2 case refuses in the same words ([`stepped`]), a targets file ([`TARGETED`]), each variable of [`UNREAD`] that is set, whatever its value, and an admitted serial of another form than the kind's, by the kind's own read of it. Nothing but those eleven variables is read, so a run that is refused here has read no state directory and no device.
pub(super) fn words(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Option<String>, String> {
    if let Some(refusal) = stepped(var) {
        return Err(refusal.to_owned());
    }
    if var("KESTRIKE_CELL_TARGETS").is_some() {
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

/// The groups of a run's rows in the order the run prints them, the span "journal", the span "journal-capture" and the load's rate, each with its lines or the word that withholds them. `ran` is what the run left, `None` for a run that was refused ahead of its tenure; `clean` says that the run's end lets lines stand, as the cell's own end holds it: the device was released, no teardown step failed, no driver's stop is unproven and the limit has not passed; `first` and `second` are the judge runs over the two samples files.
///
/// A group's lines are printed where the run's own conditions let them stand ([`Measured::withheld`]), the end is clean and the judge of the group's file printed one line of each of the group's measures. The words beside the run's own: `end` for an end that is not clean, `unrun` for a run with no tenure, `unjudged` for a file no judge ran over, `judge` for a judge that refused its file, and `lines` for a judge that printed another count of the group's lines than its measures.
pub(super) fn lines(
    ran: Option<&Measured>,
    kind: &str,
    clean: bool,
    (first, second): (&Judged, &Judged),
) -> [Group; 3] {
    [Rows::Journal, Rows::Capture, Rows::Rate].map(|rows| {
        let (measures, suffix) = named(rows);
        let judged = match rows {
            Rows::Capture => second,
            Rows::Journal | Rows::Rate => first,
        };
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

/// One stretch of the run as `RECORD` states it: its phase and length; the rows it sampled, by outcome as the io2 case's record states a span's; `fills`, its acknowledged fills; `records`, `sealed` and `written`, the journal records the log appended and the blocks it sealed and the volume wrote between the stretch's two readings of the log, with both readings under `log`; the microseconds a poll read a pass in flight and released; the serving thread's processor microseconds; `polls`, the steps of the paced rig inside it, each counted in the tenure's clock; and `unwritten_most`, the most blocks the log read sealed and not yet written at the stretch's two ends and at its settles that ended published fills.
fn stretch(closed: &Closed) -> Value {
    let read = |log: super::tenure::Logged| json!({"records": log.records, "sealed": log.sealed, "written": log.written});
    let (opened, ended, rows) = (closed.opened, closed.closed, closed.span.rows);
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
        "in_flight_us": closed.span.flight.in_flight_us,
        "released_us": closed.span.flight.released_us,
        "cpu_us": closed.span.cpu_us,
        "polls": closed.polls,
        "unwritten_most": closed.unwritten,
    })
}

/// What the case states of a run's end beside the cell's record.
pub(super) struct Stated<'s> {
    /// What the run left, `None` for a run that was refused ahead of its tenure.
    pub(super) ran: Option<&'s Measured>,
    /// The step that ended the run early, or what refused it.
    pub(super) cut: Option<&'s str>,
    pub(super) groups: &'s [Group; 3],
    /// The digests of the sealed copies of the two samples files, the first file's and the capture span's, `None` for a file that was not published.
    pub(super) digests: [Option<&'s str>; 2],
    pub(super) judged: (&'s Judged, &'s Judged),
    /// The workload's open-loop rate.
    pub(super) rate: u64,
    /// The install tick of the run's executable, which each line carries as its member.
    pub(super) install_run: usize,
}

/// The run's end: `ended`, the cell's end of a run that its five phases did not make, which states the cell's members of the build, the inputs and the workload, with the case's own members set over it. The run exits 0 where it prints a line; its lines are the groups' lines in their order, each with the io2 case's member. `cut` is the step that ended the run early or what refused it, and `judge` the refusal of a judge run, the first file's ahead of the second's; both null where there was none. `verdict` is null: a run that prints no line exits 1.
///
/// `journal_run` states: under `rows`, for each group, whether its lines were printed, the word that withheld them and the ids of the lines printed; the digests of the two samples files; the session of the run's open and whether its log read open; `opening`, the turns and the microseconds of the machine's clock that the wait of the tenure's opening took, whose bound is the working value `opening_bound_s`; each stretch that closed ([`stretch`]); the pass's units, pace, encode time, whether it ran intact to its end and what ended it early; `polls`, the polls counted in the tenure's clock where the run's own steps ended, ahead of the check behind them, with `polls_a_ns`, the polls that move that clock by one nanosecond, and `clock_polls_most`, the poll that sets the clock's last reading; where the unwritten blocks were read; `cut_in`, the stretch whose own step cut the run; each judge's refusal; and the working values.
pub(super) fn recorded(mut ended: Ended, stated: Stated<'_>) -> Ended {
    let Stated {
        ran,
        cut,
        groups,
        digests,
        judged,
        rate,
        install_run,
    } = stated;
    let printed = groups.iter().flat_map(|group| &group.lines);
    ended.measures = printed.map(|line| membered(line, install_run)).collect();
    ended.exit = i32::from(ended.measures.is_empty());
    let refusal = |judged: &Judged| match judged {
        Some(Err(why)) => Value::from(clipped(why)),
        _ => Value::Null,
    };
    let rows: serde_json::Map<String, Value> = (groups.iter())
        .map(|group| {
            let targets: Vec<&str> = group.lines.iter().filter_map(|line| target(line)).collect();
            let stated = json!({
                "printed": group.withheld.is_none(),
                "withheld": group.withheld,
                "targets": targets,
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
            "ended": ran.pass_cut.as_ref().map(|cut| clipped(&cut.what)),
        })
    });
    let record = &mut ended.record;
    record["exit"] = ended.exit.into();
    record["cut"] = cut.map(clipped).into();
    record["measures"] = ended.measures.len().into();
    record["verdict"] = Value::Null;
    record["judge"] = match refusal(judged.0) {
        Value::Null => refusal(judged.1),
        first => first,
    };
    record["journal_run"] = json!({
        "rows": rows,
        "samples_sha256": {"journal": digests[0], "capture": digests[1]},
        "session": ran.and_then(|ran| ran.session),
        "log_open": ran.is_some_and(|ran| ran.logged),
        "opening": (ran.and_then(|ran| ran.opening))
            .map(|took| json!({"polls": took.polls, "us": took.us})),
        "stretches": closed.iter().map(stretch).collect::<Vec<Value>>(),
        "pass": pass,
        "polls": ran.map(|ran| ran.polls),
        "polls_a_ns": POLLS_A_NS,
        "clock_polls_most": super::layout::CLOCK_POLLS,
        "unwritten_read_at": "the two ends of each stretch and each settle of it that ended published fills",
        "cut_in": ran.and_then(|ran| ran.cut_in),
        "judge": {"journal": refusal(judged.0), "capture": refusal(judged.1)},
        "working": {
            "in_flight_share_percent": SHARE_PERCENT,
            "pace_gap_s": GAP_S,
            "requests_per_second": rate,
            "opening_bound_s": OPENING.as_secs(),
        },
    });
    ended
}

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures fills and hits of a workload of kind io2
in a tenure whose suffix log is open, on one Multi-Attach io2 volume, which it binds as that text's volume:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2_journal::measure::measure --nocapture
with that text's variables and KESTRIKE_CELL_ADMITTED_SERIAL as the io2 entry reads it, and under every class
of that text but characterization. It refuses by name, ahead of the input check, the state directory and the
device: KESTRIKE_CELL_STEP, since it takes no step gate; KESTRIKE_CELL_TARGETS, since no row of its run is a
target of the kind; KESTRIKE_CELL_OWNER, KESTRIKE_CELL_COMPARE, KESTRIKE_CELL_ENDS, KESTRIKE_CELL_CLOCK,
KESTRIKE_CELL_FILLS_IN_FLIGHT, KESTRIKE_CELL_GETS_IN_FLIGHT, KESTRIKE_CELL_JOURNAL and KESTRIKE_CELL_BODIES
where one is set, whatever its value, since the run's tenure is this module's own: it turns its own owner on
its own clock with its log open, draws and compares whole bodies, holds the shape's concurrency in flight and
ends behind its second span; and an admitted serial of another form than 1 to 20 printable ASCII characters
with no space and no =. An input at or below cell-samples-capture in the state directory is refused as well.
One run is one tenure: a zeroing of the prefix of the tenure's plan, a cold open, the opening of the suffix
log behind a first capture pass and Publish over a store of the run's own, a closed-loop load of the tape's
load rows, the span journal, which plays the tape's steady rows at their intended times with no pass in
flight, the span journal-capture, which plays them again under one paced capture pass with each miss key
raised by the first span's count of misses, the pass's unpaced end and the stop.
The run prints five lines, each under the kind's word and with the member warm_install_run:
fill-latency-p99-journal and hit-latency-p99-journal of the span journal, fill-latency-p99-journal-capture and
hit-latency-p99-journal-capture of the span journal-capture, and fill-throughput-journal of the load. The
judge runs on a sealed copy of a samples file a span: cell-samples holds the load and the span journal, and
cell-samples-capture the span journal-capture.
A group of lines is printed only where its own stretch stands. The load's line: the load ran whole with the
log open and no fill refused. The lines of the span journal: no poll of the span read a pass in flight or
released, the log read open at the span's two ends, no fill was refused, and the log's records rose by the
span's acknowledged fills. The lines of the span journal-capture: the same, but the pass stood in flight for
95 percent of the span or more and read released at no poll, and ran intact to its end. A group that is
withheld states one word in RECORD: cut, unrun, samples, flight, released, share, records, pass, end,
unjudged, judge or lines. The other groups are printed. A cut of the tenure outside its stretches and an end
that is not clean (a failed release or teardown step, an unproven stop, a passed limit) withhold every line.
The run exits 0 where it printed a line and 1 where it printed none. It exits 2 with this text where it is
refused ahead of its bind: for a refused variable, a process that is not root in the host's PID namespace and
a refused admission.
RECORD states the cell's members of the build, the inputs and the workload, exit, cut, measures and
judge, and under journal_run: rows, for each group whether it was printed, the word that withheld it and the
ids printed; samples_sha256 of both files; session and log_open; stretches, for the load and each span that
closed its length, its rows by outcome, its acknowledged fills, the journal records appended and the blocks
sealed and written with the log's reading at both ends, the microseconds a poll read a pass in flight and
released, the thread's processor microseconds, the polls of the paced rig, each counted in the tenure's clock,
and the most unwritten blocks read at the stretch's two ends and at its settles that ended published fills;
opening, the turns and the microseconds that the wait of the tenure's opening took, under the working value
opening_bound_s; pass, its units, pace, encode time, whether it ran intact and what ended it early; polls, the
count of the tenure's clock where the run's own steps ended, with polls_a_ns and clock_polls_most; cut_in, the
stretch whose own step cut the run; each judge's refusal; and the working values. The case judged of this
module reads that record.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The variable of the first path of `given`, a run's input paths with their variables, that stands at or below the name the run publishes its second samples file under in the state directory `state`, or that name with `.tmp` behind it: each path as given and as it resolves is held against that name under the state directory as it resolves. The cell's own check of the inputs reserves the names its run writes, and this name is none of them. The io2 case's check of the same name walks each level of a path and of the links it leads through; this one reads the two spellings of each path and no more.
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
        (first.and_then(|first| first.as_os_str().to_str()))
            .is_some_and(|name| name.strip_suffix(".tmp").unwrap_or(name) == CAPTURE_SAMPLES)
    };
    let taken = |path: &PathBuf| {
        own(path) || std::fs::canonicalize(path).is_ok_and(|resolved| own(&resolved))
    };
    (given.iter()).find_map(|(name, path)| path.is_some_and(taken).then_some(*name))
}

/// Removes the second samples file that an earlier run left in the held state directory `held`, where a regular file stands at its name; an entry there that is no regular file is another writer's and refuses the run. The io2 case's removal of that file is private to that module, so this module holds its own.
pub(super) fn stale(held: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{CAPTURE_SAMPLES}: {:?}", error.kind());
    match std::fs::symlink_metadata(held.join(CAPTURE_SAMPLES)) {
        Ok(entry) if entry.is_file() => state::remove(held, CAPTURE_SAMPLES).map_err(failed),
        Ok(_) => Err(format!("{CAPTURE_SAMPLES}: no regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(error)),
    }
}

/// Seals a copy of a whole samples file and publishes the file as `name` in the directory the owner lock `lock` holds: the sealed copy, which the file's judge reads and whose digest `RECORD` states, where both succeeded and the copy's digest is the text's. A file with a phase open is neither sealed nor published.
fn published(lock: &OwnerLock, name: &str, samples: &Samples) -> Option<Pinned> {
    let text = samples.whole().then(|| samples.text())?;
    let copy = Pinned::of(text.as_bytes()).ok()?;
    let held = binding::held_state(lock);
    state::publish(&held, name, text.as_bytes()).ok()?;
    (copy.sha256() == sha256_of(text.as_bytes())).then_some(copy)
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
    let serial = match words(var) {
        Ok(serial) => serial,
        Err(reason) => return usage(&reason),
    };
    let var = &serial_reader(var, serial.as_deref());
    let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
    let checked = match checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        cpus,
        step,
        hugepages,
        ..
    } = checked;
    if step.is_some() || inputs.targets.is_some() {
        return usage("KESTRIKE_CELL_STEP or KESTRIKE_CELL_TARGETS: this entry takes neither");
    }
    if let Err(reason) = class_admitted(&inputs.class) {
        return usage(&reason);
    }
    let given = [
        ("KESTRIKE_CELL_WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("KESTRIKE_CELL_WORKLOAD", Some(&inputs.workload)),
        ("KESTRIKE_CELL_TOOLS", Some(&inputs.tools)),
        ("KESTRIKE_CELL_TOP", Some(&inputs.top)),
        ("KESTRIKE_CELL_SHAPE", inputs.shape.as_ref()),
    ];
    if let Some(name) = reserved(&inputs.state, &given) {
        return usage(name);
    }
    let limit_us = plan.limit_us;
    let bytes = match reread(&inputs, &workload, first.as_deref()) {
        Ok(bytes) => bytes,
        Err(reason) => return usage(&reason),
    };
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
        targets_sha256: None,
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
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    // The run seals in the directory it was admitted in: under the tenure's own lock where an unproven stop left it in custody, and else under the lock of that directory taken again through the guard's held form, where it holds the guard's directory and the state path still names it.
    let again = || {
        let lock = OwnerLock::acquire(&guard.held()).ok()?;
        let here = guard.identity().is_some() && identity(&lock) == guard.identity();
        (here && binding::state_held(Some(&lock), &inputs.state).is_ok()).then_some(lock)
    };
    let sealing = custody.or_else(again);
    let left = ran.as_ref().ok();
    // Each samples file that is whole is published with a sealed copy of its bytes, which its judge reads.
    let copies = match (left, sealing.as_ref()) {
        (Some(left), Some(lock)) => [
            published(lock, SAMPLES, &left.journal),
            published(lock, CAPTURE_SAMPLES, &left.capture),
        ],
        _ => [None, None],
    };
    provenance.load_end = load();
    let ended_clean = released.is_ok() && provenance.teardown.is_none() && !unstopped;
    let judge = |copy: Option<&Pinned>, rows: &[Rows], named: (&[&str], &str)| -> Judged {
        let (left, copy) = (left?, copy?);
        let stands = rows.iter().any(|rows| left.withheld(*rows).is_none());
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
            let lines = relayed((&held, tools), &workload.kind, &copy.path(), clock, named)?;
            binding::state_held(sealing.as_ref(), &inputs.state)?;
            tools.unchanged((&mut now, limit_us))?;
            Ok(lines)
        };
        Some(judged())
    };
    let first = judge(
        copies[0].as_ref(),
        &[Rows::Rate, Rows::Journal],
        (&FIRST, JOURNAL),
    );
    let second = judge(copies[1].as_ref(), &[Rows::Capture], (&TIMES, CAPTURE));
    provenance.limit_reached = !inside(clock_us(), limit_us);
    provenance.samples_sha256 = copies[0].as_ref().map(|copy| copy.sha256().to_owned());
    let clean = ended_clean && !provenance.limit_reached;
    let groups = lines(left, &workload.kind, clean, (&first, &second));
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
    let digests = [0, 1].map(|file| copies[file].as_ref().map(Pinned::sha256));
    let ended = recorded(
        base,
        Stated {
            ran: left,
            cut: cut.as_deref(),
            groups: &groups,
            digests,
            judged: (&first, &second),
            rate: plan.rate,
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
    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);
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
