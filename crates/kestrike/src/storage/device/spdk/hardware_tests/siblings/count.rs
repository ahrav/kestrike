//! Starting at `first`, `count` advances when `adds` finds a mean rate ratio of at least [`GAIN`] for either
//! [`SMALL`] size.

use super::pairs::{Bound, Share};

pub(crate) const GAIN: f64 = 1.03;
pub(crate) const MOST: usize = 4;
pub(crate) const SMALL: [&str; 2] = ["hits-1000-rate", "hits-4096-rate"];

pub(crate) const ROWS: [(&str, Bound); 12] = [
    ("hits-1000-p99-half", Bound::TailOfOne),
    ("hits-1000-p99-nine-tenths", Bound::TailOfOne),
    ("hits-4096-p99-half", Bound::TailOfOne),
    ("hits-4096-p99-nine-tenths", Bound::TailOfOne),
    ("hits-16384-rate", Bound::RateOfOne),
    ("hits-68000-rate", Bound::RateOfOne),
    ("fills-p99-half", Bound::TailOfOne),
    ("fills-p99-nine-tenths", Bound::TailOfOne),
    ("mix-fills-p99-half", Bound::TailOfOne),
    ("mix-fills-p99-nine-tenths", Bound::TailOfOne),
    ("mix-hits-p99-half", Bound::TailOfOne),
    ("mix-hits-p99-nine-tenths", Bound::TailOfOne),
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
    /// `more[n - 1]` is the rate of `n + 1` owners over `n` owners.
    pub(crate) more: [[Option<Share>; 2]; MOST - 1],
    /// `over_one[n - 2]` is the rate of `n` owners over one owner.
    pub(crate) over_one: [[Option<Share>; 2]; MOST - 1],
    /// `rows[n - 2]` holds the shares of `n` owners over one owner in the order of [`ROWS`].
    pub(crate) rows: [[Option<Share>; ROWS.len()]; MOST - 1],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Count {
    Lands { owners: usize, ceiling: bool },
    Fails { owners: usize, row: String },
    Unread { what: String },
}

fn adds(more: [Option<Share>; 2]) -> Option<bool> {
    let [small, page] = more;
    Some(small?.mean >= GAIN || page?.mean >= GAIN)
}

pub(crate) const PLACES: u64 = 288;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Places {
    pub(crate) all: u64,
    pub(crate) reaches: bool,
    pub(crate) an_owner_needs: u64,
}

pub(crate) fn places(owners: usize, an_owner: u64) -> Option<Places> {
    let count = u64::try_from(owners).ok()?;
    let all = count.checked_mul(an_owner)?;
    (1..=MOST).contains(&owners).then(|| Places {
        all,
        reaches: all >= PLACES,
        an_owner_needs: PLACES.div_ceil(count),
    })
}

pub(crate) fn count(first: usize, table: &Table) -> Count {
    if !(1..=MOST).contains(&first) {
        let what = format!("the first count {first} is outside 1 to {MOST}");
        return Count::Unread { what };
    }
    let mut owners = first;
    while owners < MOST {
        match adds(table.more[owners - 1]) {
            None => {
                let what = format!("{} owners beside {owners}", owners + 1);
                return Count::Unread { what };
            }
            Some(true) => owners += 1,
            Some(false) => break,
        }
    }
    while owners > 1 && adds(table.more[owners - 2]) == Some(false) {
        owners -= 1;
    }
    let ceiling = owners == MOST;
    if owners == 1 {
        return Count::Lands { owners, ceiling };
    }
    for (name, share) in SMALL.iter().zip(table.over_one[owners - 2]) {
        match share {
            None => {
                let what = format!("{name} of {owners} owners over one");
                return Count::Unread { what };
            }
            Some(share) if !Bound::AboveOne.holds(share) => {
                let row = format!("{name} of {owners} owners over one");
                return Count::Fails { owners, row };
            }
            Some(_) => {}
        }
    }
    for ((name, bound), share) in ROWS.iter().zip(table.rows[owners - 2]) {
        match share {
            None => {
                let what = format!("{name} of {owners} owners beside one");
                return Count::Unread { what };
            }
            Some(share) if !bound.holds(share) => {
                let row = format!("{name} of {owners} owners beside one");
                return Count::Fails { owners, row };
            }
            Some(_) => {}
        }
    }
    Count::Lands { owners, ceiling }
}
