//! One run of a scenario read from its receipts: whether its receipts agree, whether each still
//! describes the ledger and the tree, and the run's verdict for its scenario.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::chaos_contract::Checker;
use crate::chaos_contract::checker::given;
use crate::chaos_contract::locale;
use crate::chaos_contract::python_text::unencodable;
use crate::chaos_contract::reads::{Refusal, STALE_ROW_DEPTH, row_digest_under};
use crate::chaos_contract::scenarios::judge_words;
use crate::chaos_contract::tools::{judge_tool, library};
use crate::chaos_contract::values::{
    Rows, as_dict, as_list, digests, get, inside, is_string, names, one_of, text,
};
use crate::chaos_judges::core::stamp;
use crate::json::{Object, Text, Value};
use crate::python::{equal, repr_3_9, str_3_9};
use crate::text::text;

/// The seconds since the Unix epoch, rounded down.
pub type Clock = fn() -> i64;

/// `system_clock` reads `SystemTime::now()` and converts the whole seconds through `gmtime_r`, as
/// Python's `datetime.now(timezone.utc)` does. Under a zone file with leap seconds, such as
/// `TZ=right/UTC`, a successful conversion subtracts the leap-second correction at the sampled
/// instant. If `civil` returns `None`, `system_clock` returns the raw seconds.
pub fn system_clock() -> i64 {
    let raw = since_epoch(SystemTime::now());
    civil(raw).unwrap_or(raw)
}

/// `civil` gives the seconds since the Unix epoch of the calendar fields `gmtime_r` reads for `raw`,
/// a second of 60 read as 59, and `None` where `gmtime_r` gives no fields or a year outside 0 to
/// 9999.
fn civil(raw: i64) -> Option<i64> {
    let seconds = libc::time_t::try_from(raw).ok()?;
    let mut fields = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `gmtime_r` reads the `time_t` behind its first pointer and writes one `tm` behind its
    // second. Both point to storage of this frame, and the fields are read after a non-null return.
    let fields = unsafe {
        if libc::gmtime_r(&seconds, fields.as_mut_ptr()).is_null() {
            return None;
        }
        fields.assume_init()
    };
    let year = fields.tm_year.checked_add(1900)?;
    if !(0..=9999).contains(&year) {
        return None;
    }
    let stamp = format!(
        "{year:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        fields.tm_mon.checked_add(1)?,
        fields.tm_mday,
        fields.tm_hour,
        fields.tm_min,
        fields.tm_sec.min(59)
    );
    (stamp.len() == 20 && stamp.is_ascii()).then(|| self::seconds(&stamp))
}

/// `since_epoch` gives the whole seconds from the Unix epoch to `now`, rounded down on both sides of
/// the epoch.
fn since_epoch(now: SystemTime) -> i64 {
    match now.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);
            if before.subsec_nanos() > 0 {
                whole.saturating_neg().saturating_sub(1)
            } else {
                whole.saturating_neg()
            }
        }
    }
}

/// 9999-12-31T00:00:00Z: from this second on, one day more passes the calendar's last year.
const LAST_DAY: i64 = 253_402_214_400;

/// `seconds` converts `time` to seconds since the Unix epoch in the proleptic Gregorian calendar, by
/// eras of 400 years that start on 1 March (Hinnant, *chrono-Compatible Low-Level Date Algorithms*,
/// `days_from_civil`); the caller has checked its form with [`stamp`].
fn seconds(time: &str) -> i64 {
    let field =
        |range: std::ops::Range<usize>| -> i64 { time[range].parse().expect("padded digits") };
    let (year, month, day) = (field(0..4), field(5..7), field(8..10));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_era_days - 719_468;
    days * 86_400 + field(11..13) * 3_600 + field(14..16) * 60 + field(17..19)
}

/// One run: the members its first receipt gives, and its receipts by the stem of their files.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub(super) id: Text,
    /// A stem given twice keeps its first place and its last receipt.
    pub(super) receipts: Rows,
    pub(super) usable: bool,
    /// The identity of the run's history of operations, which [`Checker::run_of`] leaves empty.
    pub(super) records: Text,
    pub(super) evidence: Value,
    pub(super) scenario: Value,
    pub(super) mode: Value,
    pub(super) defect: Value,
    pub(super) system_build: Value,
    pub(super) started: Value,
}

impl Run {
    pub fn id(&self) -> &Text {
        &self.id
    }

    /// `usable` holds where [`Checker::run_of`] found the receipts agreeing, formed and fresh; a later
    /// check of the run's evidence, an earlier usable live run of the same history, or the
    /// `incomplete-receipts` finding of [`Checker::receipts`] can clear it.
    pub fn usable(&self) -> bool {
        self.usable
    }

    pub fn receipt(&self, stem: &Text) -> Option<&Object> {
        self.receipts.get(stem)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Incomplete,
    Broken,
    Held,
    Undecided,
}

impl Reading {
    pub fn word(self) -> &'static str {
        match self {
            Self::Incomplete => "incomplete",
            Self::Broken => "broken",
            Self::Held => "held",
            Self::Undecided => "none",
        }
    }
}

const SHARED: [&str; 7] = [
    "scenario",
    "mode",
    "defect",
    "system_build",
    "harness",
    "evidence",
    "started",
];

/// `digested` is the second malformed-run test: each receipt's judge, harness and evidence maps are
/// digests, the evidence names `run.json`, and it names a second file or every outcome is
/// `incomplete`.
fn digested(run: &Run) -> bool {
    let evidence = as_dict(&run.evidence);
    run.receipts.iter().all(|(_, receipt)| {
        ["judge", "harness", "evidence"]
            .iter()
            .all(|kind| digests(get(receipt, kind)))
    }) && evidence.get("run.json").is_some()
        && (evidence.len() >= 2
            || run
                .receipts
                .iter()
                .all(|(_, receipt)| is_string(get(receipt, "outcome"), "incomplete")))
}

impl Checker {
    /// `set_clock` replaces the source the validator's [`Checker::stamp`] reads.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// `stamp` holds for a padded time at most 86,400 seconds ahead of the clock, read once at each call
    /// whose value passed the form.
    ///
    /// # Errors
    ///
    /// A clock reading at or past [`LAST_DAY`] ends the check with `OverflowError`.
    pub fn stamp(&self, value: &Value) -> Result<bool, Refusal> {
        let Value::String(time) = value else {
            return Ok(false);
        };
        let Some(time) = time.to_str().filter(|_| stamp(value)) else {
            return Ok(false);
        };
        let now = (self.clock)();
        if now >= LAST_DAY {
            return Err(Refusal::failed(Text::from(
                "OverflowError: date value out of range",
            )));
        }
        Ok(seconds(time) <= now.saturating_add(86_400))
    }

    /// `formed` is the first malformed-run test, its terms read in order up to the first that fails.
    ///
    /// # Errors
    ///
    /// As [`Checker::stamp`].
    fn formed(&self, run: &Run) -> Result<bool, Refusal> {
        let leading = one_of(&run.mode, &["live", "control"])
            && text(&run.scenario)
            && text(&run.system_build);
        if !leading || !self.stamp(&run.started)? {
            return Ok(false);
        }
        let (Value::String(defect), Value::String(started)) = (&run.defect, &run.started) else {
            return Ok(false);
        };
        if is_string(&run.mode, "live") && !defect.is_empty() {
            return Ok(false);
        }
        for (_, receipt) in run.receipts.iter() {
            let judged = get(receipt, "judged");
            if !self.stamp(judged)? {
                return Ok(false);
            }
            if !matches!(judged, Value::String(judged) if judged >= started) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// # Errors
    ///
    /// `run_of` stops and returns the first [`Refusal`] from [`Checker::stamp`] and [`Checker::stale`].
    pub fn run_of(&mut self, name: &Text, receipts: Vec<(Text, Object)>) -> Result<Run, Refusal> {
        let receipts: Rows = receipts.into_iter().collect();
        let empty = Object::new();
        let first = receipts
            .iter()
            .next()
            .map_or(&empty, |(_, receipt)| receipt);
        let mut problem = None;
        for (stem, receipt) in receipts.iter() {
            let (row, run_id) = (get(receipt, "row"), get(receipt, "run_id"));
            if !equal(row, &Value::String(stem.clone()))
                || !equal(run_id, &Value::String(name.clone()))
            {
                problem = Some(text!(
                    "receipt ",
                    stem,
                    ".json names row ",
                    repr_3_9(row),
                    " of run ",
                    repr_3_9(run_id)
                ));
            } else if SHARED
                .iter()
                .any(|key| !equal(get(receipt, key), get(first, key)))
            {
                problem = Some(text!(
                    "receipt ",
                    stem,
                    ".json disagrees with the run's other receipts on its scenario, mode, build, harness or evidence"
                ));
            }
        }
        let member = |key: &str| get(first, key).clone();
        let (evidence, scenario, mode) = (member("evidence"), member("scenario"), member("mode"));
        let (defect, system_build, started) =
            (member("defect"), member("system_build"), member("started"));
        let mut run = Run {
            id: name.clone(),
            receipts,
            usable: true,
            records: Text::new(),
            evidence,
            scenario,
            mode,
            defect,
            system_build,
            started,
        };
        if run.receipts.is_empty() {
            let detail = "the run has a receipt directory and no receipt; judge its evidence";
            self.add(Some(name), "incomplete-receipts", Text::from(detail));
        } else if let Some(problem) = problem {
            self.add(Some(name), "inconsistent-receipts", problem);
        } else if !self.formed(&run)? {
            let detail = "the receipts need mode live or control, no seeded defect for a live run, a scenario, a build, and a \
                          start time before each judgement, each time written as 2026-11-20T22:58:00Z and no later than this clock";
            self.add(Some(name), "malformed-run", Text::from(detail));
        } else if !digested(&run) {
            let detail = "each receipt needs the SHA-256 digests of its judge files, of the harness files and of the evidence \
                          files, run.json among them and a record file beside it for any verdict but incomplete, so that the \
                          verdict is bound to the code and the records that produced it";
            self.add(Some(name), "malformed-run", Text::from(detail));
        } else {
            for (stem, receipt) in run.receipts.iter() {
                if let Some(reason) = self.stale(stem, receipt)? {
                    self.add(Some(name), "stale-receipt", text!(stem, ": ", reason));
                    run.usable = false;
                }
            }
            return Ok(run);
        }
        run.usable = false;
        Ok(run)
    }

    /// `stale` gives the first reason that `receipt`, filed under `stem`, no longer describes the ledger
    /// and the tree: its rows, its scenario's members, its command, its judge map, the harness map of a
    /// judge-written receipt (the harness map must name `chaos-run-scenario`), and, with a root, each
    /// member of its judge and harness maps: a file's digest, or for a chaos tool the digest
    /// `judges::tree_digest` computes from the tool's library under the root.
    pub fn stale(&mut self, stem: &Text, receipt: &Object) -> Result<Option<Text>, Refusal> {
        let named = str_3_9(get(receipt, "scenario"));
        let scenario = self.scenarios.get(&named);
        let row = self
            .scenarios
            .get(stem)
            .or_else(|| self.invariants.get(stem));
        let (Some(scenario), Some(row)) = (scenario, row) else {
            return Ok(Some(Text::from("its row or scenario is not in the ledger")));
        };
        let own_digest = row_digest_under(row, STALE_ROW_DEPTH)?;
        let scenario_digest = row_digest_under(scenario, STALE_ROW_DEPTH)?;
        let mut expected = Object::new();
        expected.insert(stem.clone(), Value::String(Text::from(own_digest)));
        expected.insert(named, Value::String(Text::from(scenario_digest)));
        if !equal(get(receipt, "rows"), &Value::Object(expected)) {
            return Ok(Some(Text::from(
                "the row or its scenario changed since the judgement",
            )));
        }
        let own = matches!(get(scenario, "id"), Value::String(id) if id == stem);
        if !own && !names(get(scenario, "invariants")).contains(&stem) {
            return Ok(Some(Text::from("its scenario does not judge this row")));
        }
        let words = judge_words(row).into_iter().map(Value::String).collect();
        if !equal(get(receipt, "command"), &Value::Array(words)) {
            return Ok(Some(Text::from(
                "it was judged by another command than the row's judge",
            )));
        }
        let command = as_list(get(receipt, "command"));
        let mapped = match command.first() {
            Some(Value::String(script)) => {
                as_dict(get(receipt, "judge")).get_text(script).is_some()
            }
            _ => false,
        };
        if !mapped {
            return Ok(Some(Text::from(
                "its judge digests leave out the script that judged it",
            )));
        }
        let native = matches!(command.first(), Some(Value::String(tool)) if judge_tool(tool));
        let runner = crate::tools::chaos_run_scenario::NAME;
        if native && as_dict(get(receipt, "harness")).get(runner).is_none() {
            return Ok(Some(Text::from(
                "its harness digests leave out chaos-run-scenario",
            )));
        }
        if given(&self.args.root).is_none() {
            return Ok(None);
        }
        for kind in ["judge", "harness"] {
            for (path, digest) in as_dict(get(receipt, kind)).iter() {
                if let Some(library) = library(path) {
                    let built = self
                        .root
                        .as_ref()
                        .and_then(|root| crate::judges::tree_digest(library, root).ok())
                        .map(Text::from);
                    if !equal(&built.map_or(Value::Null, Value::String), digest) {
                        return Ok(Some(text!(
                            path,
                            " differs from the build that produced it"
                        )));
                    }
                    continue;
                }
                let differs = if inside(&Value::String(path.clone())) {
                    let encoded = locale::encode(path).ok();
                    let (Some(root), Some(name)) = (self.root.as_ref(), encoded) else {
                        let root = self.args.root.clone().unwrap_or_default();
                        let joined = if root.ends_with(&Text::from("/")) {
                            text!(root, path)
                        } else {
                            text!(root, "/", path)
                        };
                        let words = "UnicodeEncodeError: surrogates not allowed";
                        return Err(unencodable(&joined).map_or_else(
                            || Refusal::failed(Text::from(words)),
                            |raised| Refusal::raised_by(&raised),
                        ));
                    };
                    let found = match self.files.sha256_file(&root.join(name))? {
                        Some(found) => Value::String(Text::from(found)),
                        None => Value::Null,
                    };
                    !equal(&found, digest)
                } else {
                    true
                };
                if differs {
                    return Ok(Some(text!(path, " differs from the file that produced it")));
                }
            }
        }
        Ok(None)
    }

    /// `verdict` reads one run of the scenario `row` from its receipts, whether or not the run is
    /// usable: incomplete where a receipt of the scenario or of a listed invariant is missing, then
    /// broken, held or undecided.
    pub fn verdict(row: &Object, run: &Run) -> Reading {
        let listed = names(get(row, "invariants"));
        let Some(scenario) = (match get(row, "id") {
            Value::String(id) => run.receipt(id),
            _ => None,
        }) else {
            return Reading::Incomplete;
        };
        let Some(outcomes) = listed
            .iter()
            .map(|name| run.receipt(name).map(|receipt| get(receipt, "outcome")))
            .collect::<Option<Vec<&Value>>>()
        else {
            return Reading::Incomplete;
        };
        if outcomes.iter().any(|outcome| is_string(outcome, "broken")) {
            Reading::Broken
        } else if is_string(get(scenario, "outcome"), "held")
            && outcomes.iter().all(|outcome| is_string(outcome, "held"))
        {
            Reading::Held
        } else {
            Reading::Undecided
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
