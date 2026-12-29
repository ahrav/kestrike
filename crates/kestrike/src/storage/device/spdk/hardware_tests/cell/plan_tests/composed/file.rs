use serde_json::{Map, Value, json};

use super::cell::owner::Cut;
use super::cell::tape::Header;
use super::cell::timed::Sample;
use super::cell::tools::sha256_of;
use super::ops::{OUTCOMES, Tally, Word};

pub(super) const COMPOSED: &str = "cell-composed";
pub(super) const FORM: u64 = 1;
pub(super) const FILE_LIMIT: usize = 1 << 30;
const SEAL_TEXT: [&str; 3] = [
    "{\"composed_sha256\":\"",
    "\",\"samples_sha256\":\"",
    "\"}\n",
];
pub(super) const SEAL_BYTES: usize =
    SEAL_TEXT[0].len() + SEAL_TEXT[1].len() + SEAL_TEXT[2].len() + 2 * 64;
/// `ROW_BYTES` is the length of the longest row: three times, a key and a size of twenty digits each, the word `invalidate`, the outcome word `mismatched`, and thirteen bytes of brackets, commas, quotes and the line feed.
pub(super) const ROW_BYTES: usize = 5 * 20 + "invalidate".len() + "mismatched".len() + 13;
/// `LINES_ROOM` reserves 65,536 bytes for each of six lines: the run line and the five phase lines.
const LINES_ROOM: usize = 6 << 16;

pub(super) fn rows_within(limit: usize) -> u64 {
    (limit.saturating_sub(SEAL_BYTES + LINES_ROOM) / ROW_BYTES) as u64
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Figures {
    pub(super) retired_units: u64,
    pub(super) reserve_units: u64,
    pub(super) low_units: u64,
    pub(super) attach_budget: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Phased {
    pub(super) phase: &'static str,
    pub(super) open: usize,
    pub(super) tally: Tally,
    pub(super) evicted: u64,
    pub(super) elapsed_us: Option<u64>,
    pub(super) fill_bytes: Option<u64>,
}

#[derive(Debug)]
pub(super) struct Lines {
    text: String,
    rows: u64,
    limit: usize,
}

impl Lines {
    pub(super) fn begun(header: &Header, run: &str, figures: &Figures) -> Self {
        Self::within(header, run, figures, FILE_LIMIT)
    }

    pub(super) fn within(header: &Header, run: &str, figures: &Figures, limit: usize) -> Self {
        let line = json!({
            "form": FORM,
            "run": run,
            "kind": header.kind,
            "seed": header.seed,
            "workload_sha256": header.workload_sha256,
            "retired_units": figures.retired_units,
            "reserve_units": figures.reserve_units,
            "low_units": figures.low_units,
            "attach_budget_bytes": figures.attach_budget,
        });
        Self {
            text: format!("{line}\n"),
            rows: 0,
            limit,
        }
    }

    fn appended(&mut self, line: &str) -> Result<(), Cut> {
        let limit = self.limit;
        let room = limit.saturating_sub(SEAL_BYTES);
        if line.len() > room.saturating_sub(self.text.len()) {
            return Err(Cut::new(format!(
                "composed: the file would pass {limit} bytes"
            )));
        }
        let short = |_| Cut::new("composed: no memory for a line of the file");
        self.text.try_reserve(line.len()).map_err(short)?;
        self.text.push_str(line);
        Ok(())
    }

    pub(super) fn row(&mut self, word: Word, sample: &Sample) -> Result<(), Cut> {
        let line = format!(
            "[{},{},{},\"{}\",{},{},\"{}\"]\n",
            sample.intended_us,
            sample.start_us,
            sample.end_us,
            word.word(),
            sample.key,
            sample.bytes,
            sample.outcome.word()
        );
        self.appended(&line)?;
        self.rows = self.rows.saturating_add(1);
        Ok(())
    }

    pub(super) fn phase(&mut self, phased: &Phased) -> Result<(), Cut> {
        let tally = &phased.tally;
        let by_word = |counts: &dyn Fn(usize) -> Value| -> Map<String, Value> {
            (Word::ALL.iter().enumerate())
                .map(|(at, word)| (word.word().to_owned(), counts(at)))
                .collect()
        };
        let ended = |word: usize| -> Value {
            let outcomes: Map<String, Value> = (OUTCOMES.iter().enumerate())
                .map(|(at, outcome)| (outcome.word().to_owned(), tally.ended[word][at].into()))
                .collect();
            outcomes.into()
        };
        let maintained: Map<String, Value> = (tally.maintained.iter())
            .map(|(&result, &(calls, us))| (result.to_owned(), json!({"calls": calls, "us": us})))
            .collect();
        let mut line = json!({
            "phase": phased.phase,
            "open": phased.open,
            "rows": self.rows,
            "issued": by_word(&|word| tally.issued[word].into()),
            "ended": by_word(&ended),
            "refused": tally.refused,
            "history": tally.history,
            "held": tally.held,
            "absent": tally.absent,
            "restarted": tally.restarted,
            "evicted": phased.evicted,
            "writes_failed": tally.writes_failed,
            "maintained": maintained,
            "elapsed_us": phased.elapsed_us,
        });
        if let Some(waits) = tally.waits {
            line["waits"] = waits.into();
        }
        if let Some(waits) = tally.record_waits {
            line[super::turn::RECORD_WAITS] = waits.into();
        }
        if let Some(misses) = tally.unmeant_misses {
            line[super::turn::UNMEANT_MISSES] = misses.into();
        }
        if let Some(bytes) = phased.fill_bytes {
            line["fill_bytes"] = bytes.into();
        }
        self.appended(&format!("{line}\n"))?;
        self.rows = 0;
        Ok(())
    }

    pub(super) fn into_text(self) -> String {
        self.text
    }
}

pub(super) fn seal(text: &mut String, samples_sha256: &str) -> Result<(), String> {
    let [opening, between, closing] = SEAL_TEXT;
    let own = sha256_of(text.as_bytes());
    let line = format!("{opening}{own}{between}{samples_sha256}{closing}");
    if line.len() != SEAL_BYTES {
        return Err(format!(
            "{COMPOSED}: its digest line holds {} bytes in place of {SEAL_BYTES}",
            line.len()
        ));
    }
    let short = |_| format!("{COMPOSED}: no memory for its digest line");
    text.try_reserve(line.len()).map_err(short)?;
    text.push_str(&line);
    Ok(())
}

pub(super) fn closing(text: &mut String, samples_sha256: &str, cut: bool) -> Result<(), String> {
    match cut {
        true => Ok(()),
        false => seal(text, samples_sha256),
    }
}
