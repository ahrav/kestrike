//! The census of the alarm catalog: every shipped row over series composed from its own control and clean twin, held
//! to the count of firings its shape gives.
//!
//! A standing series holds the row's condition on every record. A returning series holds it for a phase, clears it for
//! a phase and holds it again. A flipping series holds and clears it in turn. The census takes a row's shape from the
//! row's operator, source, signal, window and `again` count and, for a row over the withdrawal or the watermark of an
//! entry, from whether its control fires it on an entry withdrawn for a store regression. A withdrawn entry beside
//! another signal changes no count. It names no row, so a row that joins the catalog is walked as it stands, and a row whose
//! operator has no series here fails the case. It reads the fields from the catalog's JSON and the entry from the
//! control's last record, and asks the evaluator for none of them, so a field that the evaluator misreads can move
//! the firings and never the expected count, which stays where the catalog puts it. Some misreadings move no count over
//! these series. A returning series moves the tenure of the entry and that of its ended exit together, so a key by the
//! entry's tenure alone gives the counts of the exit's own key; the case that refuses it is
//! `an_ended_exit_fires_once_across_an_omitted_entry_and_a_second_exit_in_the_next_report_fires_again`. A firing
//! counts for a row only under the row's own id and severity; one under another id or severity fails the row's series
//! whatever their count.
//!
//! A row that fires once a tenure does so through one of two sets of its series: a row over `entries.retention`
//! through the one keyed by the activated tenure, and an `above` row of the report and a row that its control fires on an
//! entry withdrawn for a store regression through the one keyed by the tenure as read. A row over `entries.ended_exit`
//! compares the exit's tenure and operation with those it last fired on. The later tenure of a returning series is
//! activated and carries its own ended exit, so each of the four reads another key there. A returning series of such a
//! row shows each tenure with its condition clear before it first holds, so a row that takes the key of a tenure it has
//! not fired on misses the firing. Its other series open on a hold.
//!
//! For a row over `entries.retention` a record with no account stands in the place of a clear one. The report contract
//! fixes a tenure's account once it is known and keeps it behind a record with none, so such a record ends no
//! condition inside a tenure: the series of such a row show the control's one account present and then absent. Ahead
//! of a tenure's first account the record shows an account that is not known yet.

use core::slice;

use serde_json::Value;

use super::controls::{self, STEP, Step};
use super::{
    Deltas, Fired, Input, accepted, at, catalog, evaluate, firing_times, rate_steps, report,
    retime, row, row_at, validate, with_value,
};
use crate::failover::report::{Recovery, RecoveryNext, VolumeEntry};
use crate::failover::serving::State;
use crate::net::ownership::ActivatedEpoch;

/// What a row fires once for, over a condition that starts, ends and starts again.
#[derive(Clone, Copy)]
enum Per {
    /// Each start of its condition that lasts for the row's window. A `positive` row that states `again` 0 also
    /// fires where its count rises inside a run; its series here repeats one count, so it is one of these.
    Start,
    /// Each rise, whether or not the record ahead rose: a `delta` row that states `again` 0.
    Rise,
    /// Each tenure or each ended exit, however often the condition returns within it.
    Tenure,
}

/// What one record of a series shows the row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// The row's condition holds.
    Hold,
    /// The condition holds on the entry of a later tenure.
    Later,
    /// The condition does not hold.
    Clear,
    /// The condition does not hold on the entry of the later tenure.
    LaterClear,
}
use Shows::{Clear, Hold, Later, LaterClear};

impl Shows {
    fn holds(self) -> bool {
        matches!(self, Hold | Later)
    }
}

/// One composed series of a row.
#[derive(Debug, Clone, Copy)]
enum Over {
    Standing,
    Returning,
    /// The returning series whose second hold stands in a later tenure, which only a [`Per::Tenure`] row has.
    Across,
    /// [`Over::Across`] up to the later tenure's clear record, whose one firing is the first tenure's. A row that
    /// reads the later tenure by what the first one showed fires on that record and not on the hold behind it, so
    /// the whole series gives the count that its shape gives.
    Cut,
    Flipping,
    /// The flips of a row whose window counts microseconds, one exactly the window behind the last. Both comparisons
    /// with the window are strict, so the last rise still counts there and a status still comes in time.
    Edge,
}

/// The entry part whose account the report contract fixes for a tenure once it is known.
const ACCOUNT: &str = "entries.retention.";

/// The entry parts whose fields a row reads once a tenure or once an ended exit, whatever its operator.
const ONCE: [&str; 2] = [ACCOUNT, "entries.ended_exit."];

/// The steps that a row's `control` or `clean` name selects, as [`controls::history`] gives them.
type History<'h> = dyn Fn(&Value, &str) -> Vec<Step> + 'h;

/// What the census reads of a row, each field from the row's JSON.
struct Shape<'r> {
    row: &'r Value,
    history: &'r History<'r>,
    op: &'r str,
    signal: &'r str,
    /// The window of a row that counts reports, and the window of a row that counts microseconds.
    reports: Option<u64>,
    us: Option<u64>,
    per: Per,
    /// The clear records that end a firing: the row's `again` count, and one where it is larger and [`leaves`] holds.
    again: u64,
    /// The consecutive records that fill the row's window. For a window in microseconds they span it and one step
    /// more, because both of the evaluator's comparisons with it are strict: `Rule::expire` keeps a rise that is
    /// exactly the window old, and `evaluate` reads an absence only past the window. Such a window is a whole number
    /// of steps, so that [`Over::Edge`] stands on it.
    window: usize,
    /// The records of a phase: the larger of the window and the `again` count, so a clear phase ends a firing.
    phase: usize,
}

impl<'r> Shape<'r> {
    fn of(row: &'r Value) -> Self {
        Self::over(row, &controls::history)
    }

    fn over(row: &'r Value, history: &'r History<'r>) -> Self {
        let signal = row["signal"].as_str().unwrap();
        let op = row["condition"]["op"].as_str().unwrap();
        let (reports, us) = (
            row["window"]["reports"].as_u64(),
            row["window"]["us"].as_u64(),
        );
        let stated = (row.get("again")).map_or(1, |again| again["reports"].as_u64().unwrap());
        let above = op == "above" && row["source"] == "report";
        let per = match (op, stated) {
            _ if above
                || ONCE.iter().any(|part| signal.starts_with(part))
                || regressed(row, history) =>
            {
                Per::Tenure
            }
            ("delta", 0) => Per::Rise,
            _ => Per::Start,
        };
        let window = us.map(|us| us / STEP + 1).or(reports).unwrap();
        let whole = us.is_none_or(|us| us % STEP == 0);
        assert!(whole, "{}: a window of no whole number of steps", row["id"]);
        let again = if stated > 1 && leaves(row, history) {
            1
        } else {
            stated
        };
        Self {
            row,
            history,
            op,
            signal,
            reports,
            us,
            per,
            again,
            window: window as usize,
            phase: window.max(again) as usize,
        }
    }

    fn series(&self) -> &'static [Over] {
        match (self.per, self.us) {
            (Per::Tenure, _) => &[
                Over::Standing,
                Over::Returning,
                Over::Across,
                Over::Flipping,
            ],
            (_, Some(_)) => &[Over::Standing, Over::Returning, Over::Edge, Over::Flipping],
            _ => &[Over::Standing, Over::Returning, Over::Flipping],
        }
    }

    /// The length that a standing and a flipping series aim at: four phases, and twelve records at the least. A
    /// standing series shows the row that many records. A flipping series shows it the whole flips that fit into that
    /// length, which can be fewer records. A series of a `delta`, a `flat` or an `absent` row opens with one record
    /// more than it shows, its baseline or its first status.
    fn length(&self) -> usize {
        (4 * self.phase).max(12)
    }

    /// The records that hold and the records that clear in one flip: one of each under a window of reports. Under a
    /// window in microseconds the flips are the gaps of an `absent` row, each past the window behind the status
    /// ahead of it, and the bursts of a `delta` row, each one record and more than the window behind the last. Over
    /// the edge each gap and each burst stands exactly the window behind the last.
    fn flip(&self, over: Over) -> (usize, usize) {
        match (self.us, self.op, over) {
            (None, ..) => (1, 1),
            (_, "absent", Over::Edge) => (self.window - 2, 1),
            (_, _, Over::Edge) => (1, self.window - 2),
            (_, "absent", _) => (self.window, 1),
            _ => (1, self.window - 1),
        }
    }

    fn flips(&self, over: Over) -> usize {
        let (holds, clears) = self.flip(over);
        let flips = self.length() / (holds + clears);
        // A second flip shows whether the firing of the first one stands or has ended.
        let id = &self.row["id"];
        assert!(flips >= 2, "{id}: fewer than two flips over {over:?}");
        flips
    }

    fn shows(&self, over: Over) -> Vec<Shows> {
        let phase = |shows| vec![shows; self.phase];
        match over {
            Over::Standing => vec![Hold; self.length()],
            // Each tenure of a row that fires once a tenure shows the condition clear ahead of its first hold.
            Over::Returning if matches!(self.per, Per::Tenure) => {
                [vec![Clear], phase(Hold), phase(Clear), phase(Hold)].concat()
            }
            Over::Returning => [phase(Hold), phase(Clear), phase(Hold)].concat(),
            Over::Across => [self.shows(Over::Cut), phase(Later)].concat(),
            Over::Cut => [vec![Clear], phase(Hold), phase(Clear), vec![LaterClear]].concat(),
            Over::Flipping | Over::Edge => {
                let (holds, clears) = self.flip(over);
                [vec![Hold; holds], vec![Clear; clears]]
                    .concat()
                    .repeat(self.flips(over))
            }
        }
    }

    /// The accepted records of a series that shows the row `shows`, one step apart. A record that holds is the last
    /// step of the row's control and one that clears the last step of its clean twin. In the place of a clear record a
    /// row over [`ACCOUNT`] reads the control's last step with no account: the clean twin carries a known one, and no
    /// tenure changes a known account for another. The ticks of a series of
    /// statuses go on from that step's own tick, since a status that counts more late surveys than its tick is
    /// refused.
    ///
    /// A row over a count reads copies of the control's last step, with the counts [`Self::count`] lays on them. An
    /// `absent` row reads evaluation instants, and statuses where the absence ends. Either series opens with one
    /// record that clears: the baseline of a count, and the status an absence is measured from.
    fn compose(&self, shows: &[Shows]) -> Vec<Input> {
        let (row, op) = (self.row, self.op);
        let last = |history: &str| {
            let mut steps = (self.history)(row, row[history].as_str().unwrap());
            steps.pop().unwrap()
        };
        let counts = ["delta", "flat"].contains(&op);
        let (hold, mut clear) = match op {
            "in" | "positive" | "full" | "ratio" | "above" => (last("control"), last("clean")),
            "delta" | "flat" => (last("control"), last("control")),
            "absent" => (Step::Tick, last("clean")),
            _ => panic!("{}: the census composes no series for {op}", row["id"]),
        };
        if self.signal.starts_with(ACCOUNT) {
            clear = hold.clone();
            let Step::Report { entries, .. } = &mut clear else {
                panic!("{}: a control that ends on no report", row["id"]);
            };
            entries[0].retention = None;
        }
        let mut shows = shows.to_vec();
        if counts || op == "absent" {
            shows.insert(0, Clear);
        }
        let steps: Vec<Step> = (shows.iter().zip(0..))
            .map(|(shows, behind)| {
                let mut step = if shows.holds() { &hold } else { &clear }.clone();
                match &mut step {
                    Step::Status(parts) => parts[0].tick += behind,
                    Step::Report { entries, .. } if matches!(shows, Later | LaterClear) => {
                        next_tenure(&mut entries[0])
                    }
                    _ => {}
                }
                step
            })
            .collect();
        let mut inputs = accepted(&row["id"], &steps);
        if counts {
            self.count(&shows, &mut inputs);
        }
        inputs
    }

    /// Lays a count on the row's signal in each accepted view, since no step names a count by a signal. A `delta`
    /// row's count rises by the row's number on each record that holds and stands on each that clears. A `flat`
    /// row's stands on each record that holds and rises on each that clears, so the record ahead of a phase that
    /// holds is its baseline and the row fires on the phase's last record. No count reaches the level at which the
    /// row reads it as saturated, from where it fires on every record.
    fn count(&self, shows: &[Shows], inputs: &mut [Input]) {
        let delta = self.op == "delta";
        let condition = &self.row["condition"];
        let step = condition["at_least"].as_u64().unwrap_or(1);
        let level = condition["saturated"].as_u64();
        let mut count = 0;
        for (input, shows) in inputs.iter_mut().zip(shows) {
            if delta == shows.holds() {
                count += step;
            }
            let rises = level.is_none_or(|level| count < level);
            assert!(rises, "{}: a count at its saturated level", self.row["id"]);
            *input = with_value(slice::from_ref(input), self.signal, &count.into()).remove(0);
        }
    }

    fn fired(&self, shows: &[Shows]) -> Vec<Fired> {
        evaluate(self.row, &self.compose(shows), Deltas::ResetAware)
    }

    /// The firings the row's shape gives over a series. Under a window in microseconds a [`Per::Start`] row fires on
    /// each burst or gap of its flips. At the edge the rises stay one burst, which fires once, and no gap passes the
    /// window. Under a window of reports a flip is one record that holds and one that clears. One clear record under a
    /// larger `again` count leaves the first firing standing, a run of more records than one never fills, and a rise
    /// stays in a `delta` row's longer window until the next, so that row fires once.
    fn expected(&self, over: Over) -> usize {
        match (self.per, over) {
            (Per::Start, Over::Standing | Over::Cut) => 1,
            (Per::Start, Over::Returning | Over::Across) => 2,
            (Per::Start, Over::Edge) => usize::from(self.op != "absent"),
            (Per::Start, Over::Flipping) => match self.reports {
                Some(1) if self.again > 1 => 1,
                Some(2..) => usize::from(self.op == "delta"),
                _ => self.flips(over),
            },
            (Per::Rise, _) => self
                .shows(over)
                .iter()
                .filter(|shows| shows.holds())
                .count(),
            (Per::Tenure, Over::Across) => 2,
            (Per::Tenure, _) => 1,
        }
    }

    /// The refusal of a series over which the evaluator raised `fired`, `None` where each firing names the row and
    /// the severity the catalog gives it and the row's shape gives their count.
    fn judge(&self, over: Over, fired: &[Fired]) -> Option<String> {
        let (id, severity) = (&self.row["id"], &self.row["severity"]);
        let other = (fired.iter()).find(|fired| *id != fired.row || *severity != fired.severity);
        if let Some(other) = other {
            let (row, at) = (&other.row, other.severity);
            return Some(format!(
                "a firing of {row} at {at} over {over:?}; the row is {id} at {severity}"
            ));
        }
        let (fired, expected) = (fired.len(), self.expected(over));
        let what = match over {
            Over::Standing => "one standing hold",
            Over::Returning => "a hold that returns",
            Over::Across => "a hold that returns in a later tenure",
            Over::Cut => "a hold whose later tenure shows a clear record alone",
            Over::Flipping => "its flips",
            Over::Edge => "flips one window apart",
        };
        (fired != expected)
            .then(|| format!("fires {fired} times over {what}; its shape gives {expected}"))
    }
}

/// Whether the last record of the row's clean twin, which clears a run, leaves the row's `where` filter, and so ends
/// the run at once: a field of the filter, read in the record or in its one entry or zone part, holds no value of it.
/// A twin whose last record holds more entries or parts than one fails the case, since the series that leaves the
/// filter could then be another one than the series that fires on the control.
fn leaves(row: &Value, history: &History<'_>) -> bool {
    let twin = history(row, row["clean"].as_str().unwrap());
    let inputs = accepted(&row["id"], &twin);
    let Some(Input::Record { view, .. }) = inputs.last() else {
        return false;
    };
    (row["where"].as_array().into_iter().flatten()).any(|filter| {
        let field = filter["field"].as_str().unwrap();
        let (scope, path) = match field.split_once('.') {
            Some((part @ ("entries" | "zones"), rest)) => {
                let parts = view[part].as_array().unwrap();
                let id = &row["id"];
                assert_eq!(
                    parts.len(),
                    1,
                    "{id}: the {part} of its clean twin's last record"
                );
                (&parts[0], rest)
            }
            _ => (view, field),
        };
        let held = path.split('.').try_fold(scope, |value, key| value.get(key));
        !held.is_some_and(|held| filter["in"].as_array().unwrap().contains(held))
    })
}

/// The signals whose rows page an entry withdrawn for a store regression once a tenure.
const WITHDRAWN: [&str; 2] = ["withdrawal", "watermark"];

/// Whether the row's own signal is a withdrawal's and the entry that fires it, in the last record of its control, is
/// withdrawn for a store regression. Each such withdrawal pages once, so the row fires once a tenure. A row over the
/// same field whose control holds another withdrawal fires at each start of its condition, and so does a row over
/// another signal beside which an entry is withdrawn.
fn regressed(row: &Value, history: &History<'_>) -> bool {
    let signal = row["signal"].as_str().unwrap();
    let part = signal.strip_prefix("entries.");
    let Some(part) = part.filter(|part| WITHDRAWN.contains(part)) else {
        return false;
    };
    let control = history(row, row["control"].as_str().unwrap());
    let inputs = accepted(&row["id"], &control);
    let Some(Input::Record { view, .. }) = inputs.last() else {
        return false;
    };
    let values = row["condition"]["values"].as_array().unwrap();
    let mut entries = view["entries"].as_array().into_iter().flatten();
    entries.any(|entry| values.contains(&entry[part]) && entry["withdrawal"] == "regression")
}

/// Moves `entry` to its shard's next tenure, and its ended exit with it.
fn next_tenure(entry: &mut VolumeEntry) {
    let (generation, epoch) = entry.tenure.unwrap();
    let next = (generation, ActivatedEpoch::new(epoch.get() + 2).unwrap());
    entry.tenure = Some(next);
    if let Some(ended) = &mut entry.ended_exit {
        ended.tenure = next;
    }
}

/// The line of `row`, its firings over each of its series, and the refusal of each series that its shape refuses,
/// [`Over::Cut`] among them, which the line leaves out.
fn walk(row: &Value) -> (String, Vec<String>) {
    walk_over(row, &controls::history)
}

fn walk_over(row: &Value, history: &History<'_>) -> (String, Vec<String>) {
    let shape = Shape::over(row, history);
    let counts: Vec<(Over, Vec<Fired>)> = (shape.series().iter())
        .map(|&over| (over, shape.fired(&shape.shows(over))))
        .collect();
    let (id, op) = (row["id"].as_str().unwrap(), shape.op);
    let printed: Vec<String> = (counts.iter())
        .map(|(over, fired)| format!("{over:?} {}", fired.len()))
        .collect();
    let (window, flips) = (&row["window"], shape.flips(Over::Flipping));
    let line = format!(
        "{id}: {op} over {window}: {} of {flips}",
        printed.join(", ")
    );
    let cut = matches!(shape.per, Per::Tenure).then(|| {
        let fired = shape.fired(&shape.shows(Over::Cut));
        (Over::Cut, fired)
    });
    let refusals = (counts.iter().chain(&cut))
        .filter_map(|(over, fired)| shape.judge(*over, fired))
        .map(|refusal| format!("{line}: {refusal}"))
        .collect();
    (line, refusals)
}

/// Each row of the shipped catalog fires once over a standing hold and again when its condition returns, and over
/// flips as often as its window lets it. A `delta` row that states `again` 0 fires on each rise, and a row that fires
/// once a tenure fires a second time in a later tenure alone. The case prints one line a row, and a row that breaks a
/// count fails it with that line. A latch that starts a firing on every record that holds fails here.
#[test]
fn every_row_fires_over_a_standing_a_returning_and_a_flipping_hold_as_its_shape_gives() {
    let mut refusals = Vec::new();
    for row in catalog()["rows"].as_array().unwrap() {
        let (line, refused) = walk(row);
        println!("{line}");
        refusals.extend(refused);
    }
    assert!(refusals.is_empty(), "{}", refusals.join("\n"));
}

/// How the line of a row over reports ends, whose condition stands in one record: `once` for a row that fires once a
/// tenure, and else for one that fires at each start of its condition. A flipping series shows one record that holds
/// and one that clears in turn, over four windows and twelve records at the least, and no flip fills a window of more
/// reports than one.
fn counts(row: &Value, once: bool) -> String {
    let window = row["window"]["reports"].as_u64().unwrap();
    let flips = (4 * window).max(12) / 2;
    match (once, window) {
        (true, _) => format!("Standing 1, Returning 1, Across 2, Flipping 1 of {flips}"),
        (false, 1) => format!("Standing 1, Returning 2, Flipping {flips} of {flips}"),
        (false, _) => format!("Standing 1, Returning 2, Flipping 0 of {flips}"),
    }
}

/// A withdrawal row's count comes from the entry of its control, whatever the row's id and the control's name: each
/// shipped row over `entries.withdrawal` walks under another one's id, and with its own control under the name of that
/// one's, as it does under its own. `withdrawn-regression`, whose control holds an entry withdrawn for a store
/// regression, fires once over a hold that returns inside one tenure and again in a later one. The two rows whose
/// controls hold another withdrawal fire at each return that fills their window, and so does one of them over a window
/// of one report more.
#[test]
fn a_withdrawal_row_s_count_comes_from_its_control_s_entry_under_any_id() {
    let catalog = catalog();
    let longer = edited("withdrawn-unverified", "window", "reports", 31);
    for (own, other, once) in [
        (
            row(&catalog, "withdrawn-regression"),
            "hold-no-holder-serving",
            true,
        ),
        (
            row(&catalog, "withdrawn-unverified"),
            "withdrawn-regression",
            false,
        ),
        (longer, "withdrawn-regression", false),
        (
            row(&catalog, "hold-no-holder-serving"),
            "withdrawn-regression",
            false,
        ),
    ] {
        let (line, refusals) = walk(&own);
        assert_eq!(refusals, [""; 0]);
        assert!(line.ends_with(&counts(&own, once)), "{line}");
        let (id, control) = (
            own["id"].as_str().unwrap(),
            own["control"].as_str().unwrap(),
        );
        let (mut under, named) = (own.clone(), row(&catalog, other)["control"].take());
        (under["id"], under["control"]) = (other.into(), named.clone());
        let history = |row: &Value, name: &str| {
            let name = if named == name { control } else { name };
            controls::history(row, name)
        };
        let (renamed, refusals) = walk_over(&under, &history);
        assert_eq!(refusals, [""; 0], "{id} under the id {other}");
        assert_eq!(renamed.replacen(other, id, 1), line, "under the id {other}");
    }
}

/// An entry withdrawn for a store regression changes the count of no row over another signal: `owner-unstarted`, which
/// reads a count of the host, with such an entry on the report that holds it and none on the clean one, and
/// `registrant-foreign`, which reads another field of that entry. Each fires at each start of its condition.
#[test]
fn a_withdrawn_entry_beside_another_signal_changes_no_count() {
    let beside = |row: &Value, name: &str| {
        let mut steps = controls::history(row, name);
        let Some(Step::Report { entries, .. }) = steps.last_mut() else {
            panic!("{}: a control that ends on no report", row["id"]);
        };
        if !name.ends_with(".clean") {
            if entries.is_empty() {
                entries.push(controls::owner());
            }
            (entries[0].serving, entries[0].flip) = (Some(State::Withdrawn), false);
            entries[0].withdrawal = controls::withdrawn_regression().fault;
        }
        steps
    };
    for id in ["owner-unstarted", "registrant-foreign"] {
        let row = row(&catalog(), id);
        let own = walk(&row);
        assert!(own.0.contains("Standing 1, Returning 2, "), "{}", own.0);
        assert_eq!(
            walk_over(&row, &beside),
            own,
            "{id} beside a withdrawn entry"
        );
        assert_eq!(own.1, [""; 0]);
    }
}

/// The shipped row `id` with `key` counting `count` of `unit`, a number that the owner of the edited row chooses. The
/// edited row stands in the shipped catalog and passes its validator, so a case walks no row that the catalog would
/// refuse.
fn edited(id: &str, key: &str, unit: &str, count: u64) -> Value {
    let mut catalog = catalog();
    let at = row_at(&catalog, id);
    let row = &mut catalog["rows"][at];
    row[key] = serde_json::json!({unit: count});
    row["basis"][format!("{key}.{unit}")] = "owner".into();
    assert_eq!(validate(&catalog, &controls::names()), []);
    catalog["rows"][at].take()
}

/// A row fires once over flips where one clear record ends no firing, and no shipped row has either form:
/// `shard-blocked` over one report, whose `again` of 30 outlasts each clear record, and `read-defect` over two
/// reports, whose window holds a rise on every record behind the first.
#[test]
fn a_firing_that_one_clear_record_does_not_end_stands_over_every_flip() {
    for (id, reports) in [("shard-blocked", 1), ("read-defect", 2)] {
        let (line, refusals) = walk(&edited(id, "window", "reports", reports));
        assert_eq!(refusals, [""; 0]);
        assert!(line.contains("Flipping 1 of "), "{line}");
    }
}

/// A clear record outside the row's `where` filter ends a firing at once, whatever the `again` count, and no shipped
/// row has both: `hold-device` with an `again` of three reports, whose clean twin holds nothing, fires at each flip.
/// An entry leaves that filter in two ways, and each alone between two held refusals lets the second one fire: its
/// next step is absent, as a completed restart's is, or it is present and is another one, as a refusal's that stops.
#[test]
fn a_clear_record_outside_the_row_s_filter_ends_a_firing_whatever_the_again_count() {
    let row = edited("hold-device", "again", "reports", 3);
    let (line, refusals) = walk(&row);
    assert_eq!(refusals, [""; 0]);
    assert!(line.ends_with("Flipping 6 of 6"), "{line}");
    let held = controls::hold_device().fault;
    let stopped = Recovery {
        next: Some(RecoveryNext::Stop),
        ..held
    };
    for between in [controls::completed(), stopped] {
        let steps = [held, between, held].map(|recovery| {
            report(VolumeEntry {
                recovery,
                ..controls::owner()
            })
        });
        let (on, at) = firing_times(&row, &steps);
        assert_eq!(on, [at[0], at[2]], "{:?} between two holds", between.next);
    }
}

/// A firing that has ended gives the next one no rise: `store-unknown-rate`, whose number is three, fires on a rise of
/// three, and one rise of one alone, more than the window behind it, fires nothing.
#[test]
fn one_rise_below_the_row_s_number_fires_nothing_behind_an_ended_firing() {
    let id = "store-unknown-rate";
    let rate = row(&catalog(), id);
    assert_eq!(rate["condition"]["at_least"], 3);
    let mut inputs = accepted(id, &rate_steps(id, &[0, 3, 4]));
    let burst = at(&inputs[1]);
    retime(
        &mut inputs[2],
        burst + rate["window"]["us"].as_u64().unwrap() + 1,
    );
    let fired = evaluate(&rate, &inputs, Deltas::ResetAware);
    let times: Vec<u64> = fired.iter().map(|fired| fired.at_us).collect();
    assert_eq!(times, [burst]);
}

/// A run that a clear report ended gives the next one no report: `handoff-due`, whose window is three reports, fires
/// once over three holds, one clear report and two holds, and a second time on the third hold behind that report.
/// `an_ended_firing_fires_again_only_behind_its_row_s_count_of_clear_reports` brackets the `again` count itself, at
/// 29 and 30 clear reports.
#[test]
fn a_run_behind_a_clear_report_counts_from_its_own_first_hold() {
    let row = row(&catalog(), "handoff-due");
    assert_eq!(row["window"]["reports"], 3);
    let shape = Shape::of(&row);
    let shows = [Hold, Hold, Hold, Clear, Hold, Hold, Hold];
    assert_eq!(shape.fired(&shows[..6]).len(), 1);
    assert_eq!(shape.fired(&shows).len(), 2);
}

/// The census refuses a window in microseconds that is no whole number of the fixtures' steps, since no record of its
/// series stands exactly such a window behind another: `status-late` over fifteen seconds, one step and a half.
#[test]
#[should_panic(expected = "\"status-late\": a window of no whole number of steps")]
fn a_window_of_no_whole_number_of_steps_is_refused() {
    walk(&edited("status-late", "window", "us", 15_000_000));
}

/// The census refuses a row whose operator it composes no series for: `load-refused` under the operator `unknown`.
/// The row goes past the catalog's validator, which admits no operator without a series.
#[test]
#[should_panic(expected = "\"load-refused\": the census composes no series for unknown")]
fn an_operator_with_no_series_is_refused() {
    let mut row = row(&catalog(), "load-refused");
    row["condition"]["op"] = "unknown".into();
    walk(&row);
}

/// The judge refuses a standing series that fires twice: `load-refused` over a hold that one clean record cuts.
#[test]
fn a_standing_hold_cut_by_one_clean_record_is_refused() {
    let row = row(&catalog(), "load-refused");
    let shape = Shape::of(&row);
    let mut cut = shape.shows(Over::Standing);
    cut[6] = Clear;
    let refusal = shape.judge(Over::Standing, &shape.fired(&cut)).unwrap();
    assert!(
        refusal.contains("fires 2 times over one standing hold"),
        "{refusal}"
    );
}

/// The judge refuses a returning series that fires once: `first-hit-slow` inside one tenure, judged as a row that
/// fires at each start of its condition.
#[test]
fn a_tenure_row_judged_as_one_that_fires_at_each_start_is_refused() {
    let row = row(&catalog(), "first-hit-slow");
    let shape = Shape {
        per: Per::Start,
        ..Shape::of(&row)
    };
    let returning = shape.shows(Over::Returning);
    let refusal = shape.judge(Over::Returning, &shape.fired(&returning));
    let counts = "fires 1 times over a hold that returns; its shape gives 2";
    assert_eq!(refusal.as_deref(), Some(counts));
}

/// The judge refuses a firing that names a sibling row, and one at another severity than the row's, where the count
/// of firings is the one the row's shape gives: each of the two pages of `report-forged` over a returning hold in its
/// turn, since a judge that reads one position of the firings alone passes a corruption of the other, and the third
/// of its six pages over its flips, since a judge that reads the first and the last one alone passes both of those.
/// It reads the firings ahead of their count, so a sibling's firing alone is refused by its row.
#[test]
fn a_firing_of_another_row_or_severity_is_refused_at_the_expected_count() {
    let row = row(&catalog(), "report-forged");
    let shape = Shape::of(&row);
    let mut corrupt = Vec::new();
    for (over, count, at) in [
        (Over::Returning, 2, 0),
        (Over::Returning, 2, 1),
        (Over::Flipping, 6, 2),
    ] {
        let fired = shape.fired(&shape.shows(over));
        assert_eq!(fired.len(), count);
        assert_eq!(shape.judge(over, &fired), None);
        let (mut sibling, mut ticket) = (fired.clone(), fired);
        sibling[at].row = "report-schema".to_owned();
        ticket[at].severity = "ticket";
        corrupt.push((over, sibling, "a firing of report-schema at page"));
        corrupt.push((over, ticket, "a firing of report-forged at ticket"));
    }
    let (over, sibling, names) = &corrupt[0];
    corrupt.push((*over, vec![sibling[0].clone()], *names));
    for (at, (over, fired, names)) in corrupt.iter().enumerate() {
        let refusal = shape.judge(*over, fired).unwrap_or_default();
        assert!(refusal.contains(names), "corruption {at}: {refusal:?}");
    }
}
