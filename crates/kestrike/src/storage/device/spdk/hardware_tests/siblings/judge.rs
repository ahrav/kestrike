//! Each arm contributes to its share of raw whenever its figure is present. Comparisons between arms require
//! both figures in the same pair.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::json::{Field, parse};
use super::super::cell::measure::regular;
use super::super::cell::said;
use super::count::{Count, MOST, ROWS, SMALL, Table, count, places};
use super::pairs::{Bound, Pair, Share, log_ratio};

pub(crate) const WORD: &str = "siblings";
pub(crate) const PAIRS: &str = "KESTRIKE_SIBLINGS_PAIRS";
pub(crate) const USAGE: &str = "siblings: KESTRIKE_SIBLINGS_PAIRS names a JSON file: {\"first\": the count the sweep gave, \
     \"places_an_owner\": an owner's GET places, \"pairs\": [{\"row\": a row's name, \"raw\": [raw's figure before, \
     behind], \"owners\": [[a count of owners, its figure], ...]}, ...]}; a rate is whole operations a second and \
     a p99 whole microseconds";
const FIGURE_MOST: u64 = 1 << 53;
const NAMES: usize = SMALL.len() + ROWS.len();

fn name(row: usize) -> &'static str {
    match row.checked_sub(SMALL.len()) {
        None => SMALL[row],
        Some(row) => ROWS[row].0,
    }
}

fn of_raw(row: usize) -> Bound {
    match row.checked_sub(SMALL.len()).map(|row| ROWS[row].1) {
        Some(Bound::TailOfOne) => Bound::TailOfRaw,
        _ => Bound::RateOfRaw,
    }
}

struct Sitting {
    row: usize,
    raw: [f64; 2],
    owners: [Option<f64>; MOST],
}

fn figure(field: &Field<'_>) -> Result<f64, String> {
    field.integer(1, FIGURE_MOST).map(|figure| figure as f64)
}

fn sitting(pair: &Field<'_>) -> Result<Sitting, String> {
    let [row, raw, arms] = pair.members(["row", "raw", "owners"])?;
    let named = row.text()?;
    let row = (0..NAMES)
        .find(|&at| name(at) == named)
        .ok_or_else(|| row.refuse("is no row of the count's rule"))?;
    let [before, behind] = &raw.items()?[..] else {
        return Err(raw.refuse("is not raw's figure before and behind"));
    };
    let mut owners = [None; MOST];
    let read = arms.items()?;
    if read.is_empty() {
        return Err(arms.refuse("holds no count of owners"));
    }
    for arm in &read {
        let [count, read] = &arm.items()?[..] else {
            return Err(arm.refuse("is not a count of owners and its figure"));
        };
        let at = count.integer(1, MOST as u64)? as usize - 1;
        if owners[at].replace(figure(read)?).is_some() {
            return Err(count.refuse("is a count the pair holds twice"));
        }
    }
    Ok(Sitting {
        row,
        raw: [figure(before)?, figure(behind)?],
        owners,
    })
}

#[derive(Default)]
struct Ratios {
    of_raw: [[Vec<f64>; MOST]; NAMES],
    more: [[Vec<f64>; 2]; MOST - 1],
    over_one: [[Vec<f64>; 2]; MOST - 1],
    rows: [[Vec<f64>; ROWS.len()]; MOST - 1],
}

impl Ratios {
    fn take(&mut self, sitting: &Sitting) -> Result<(), String> {
        let [raw_before, raw_behind] = sitting.raw;
        let over = |owners: f64| {
            Pair {
                owners,
                raw_before,
                raw_behind,
            }
            .log_ratio()
        };
        let row = sitting.row;
        for (at, read) in sitting.owners.iter().enumerate() {
            if let Some(read) = read {
                self.of_raw[row][at].push(over(*read)?);
            }
        }
        let beside = |at: usize, below: usize| {
            let (above, below) = (sitting.owners[at]?, sitting.owners[below]?);
            log_ratio(above, below)
        };
        for at in 1..MOST {
            match row.checked_sub(SMALL.len()) {
                None => {
                    self.more[at - 1][row].extend(beside(at, at - 1));
                    self.over_one[at - 1][row].extend(beside(at, 0));
                }
                Some(row) => self.rows[at - 1][row].extend(beside(at, 0)),
            }
        }
        Ok(())
    }

    fn table(&self) -> Table {
        let shares = |ratios: &Vec<f64>| Share::of(ratios);
        Table {
            more: self
                .more
                .each_ref()
                .map(|sizes| sizes.each_ref().map(shares)),
            over_one: (self.over_one.each_ref()).map(|sizes| sizes.each_ref().map(shares)),
            rows: self.rows.each_ref().map(|rows| rows.each_ref().map(shares)),
        }
    }
}

fn share(share: Option<Share>) -> Value {
    match share {
        Some(share) => json!({ "mean": share.mean, "lower": share.lower, "upper": share.upper }),
        None => Value::Null,
    }
}

/// `judged` propagates parsing and validation errors but continues processing pairs when `ratios.take` returns
/// `Err`.
pub(crate) fn judged(bytes: &[u8]) -> Result<Value, String> {
    let value = parse(bytes)?;
    let root = Field::root(&value);
    let [first, an_owner, pairs] = root.members(["first", "places_an_owner", "pairs"])?;
    let first = first.integer(1, MOST as u64)? as usize;
    let an_owner = an_owner.integer(1, u64::from(u16::MAX))?;
    let mut ratios = Ratios::default();
    let mut void = Vec::new();
    for (at, pair) in pairs.items()?.iter().enumerate() {
        let sitting = sitting(pair)?;
        if let Err(why) = ratios.take(&sitting) {
            void.push(json!({ "pair": at, "row": name(sitting.row), "why": why }));
        }
    }
    let mut rows = Vec::new();
    for (row, arms) in ratios.of_raw.iter().enumerate() {
        let read = arms.iter().enumerate().filter(|(_, arm)| !arm.is_empty());
        for (at, arm) in read {
            let read = Share::of(arm);
            let bar = match read {
                Some(read) if of_raw(row).holds(read) => "met",
                Some(_) => "missed",
                None => "unread",
            };
            rows.push(json!({
                "row": name(row),
                "owners": at + 1,
                "pairs": arm.len(),
                "of_raw": share(read),
                "bar": bar,
            }));
        }
    }
    let (landed, placed) = match count(first, &ratios.table()) {
        Count::Lands { owners, ceiling } => (
            json!({ "lands": owners, "next_unread": ceiling }),
            places(owners, an_owner),
        ),
        Count::Fails { owners, row } => (json!({ "fails": owners, "row": row }), None),
        Count::Unread { what } => (json!({ "unread": what }), None),
    };
    let placed = placed.map(|placed| {
        json!({
            "an_owner": an_owner,
            "all": placed.all,
            "reaches": placed.reaches,
            "an_owner_needs": placed.an_owner_needs,
        })
    });
    Ok(json!({
        "form": 1,
        "network": "none",
        "rows": rows,
        "void": void,
        "count": landed,
        "places": placed,
    }))
}

pub(crate) fn command(var: &dyn Fn(&str) -> Option<OsString>, out: &mut impl Write) -> i32 {
    let usage = |why: &str| {
        said::said(format_args!("siblings: {why}\n{USAGE}"));
        2
    };
    let Some(path) = var(PAIRS) else {
        return usage(&format!("{PAIRS} is unset"));
    };
    let bytes = match regular(Path::new(&path)) {
        Ok(bytes) => bytes,
        Err(error) => return usage(&format!("{PAIRS}: the read gave {:?}", error.kind())),
    };
    let judgement = match judged(&bytes) {
        Ok(judgement) => judgement,
        Err(why) => return usage(&format!("{PAIRS}: {why}")),
    };
    match writeln!(out, "{judgement}").and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(error) => {
            let kind = error.kind();
            said::said(format_args!(
                "siblings: standard output refused the judgement: {kind:?}"
            ));
            1
        }
    }
}

pub(crate) fn entered(arguments: impl Iterator<Item = OsString>) -> bool {
    let words: Vec<OsString> = arguments.skip(1).collect();
    matches!(&words[..], [word] if word == WORD)
}

#[cfg(not(test))]
pub(crate) fn main() -> ! {
    said::entered();
    let var = |name: &str| std::env::var_os(name);
    let status = command(&var, &mut super::super::cell::tools::Printed);
    std::process::exit(status)
}
