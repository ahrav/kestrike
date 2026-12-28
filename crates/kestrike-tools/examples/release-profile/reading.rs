//! How much of a profile a tree can still use.
//!
//! A function of the profile fits where a build holds its name with its shape hash: the compiler
//! gives a function its profile under exactly those two. A reading holds two shares of the
//! profile's counts that lie in functions that fit: of all counts, and of the counts outside the
//! largest function. One loop can hold most of a profile's counts, so the first share alone can
//! stay above the bound while every other function has lost its profile. The largest function is
//! the one with the most counts over the names it is written under, which differ in the crate
//! hashes and the unit alone.

use std::collections::{BTreeMap, HashSet};

use super::names::symbol;
use super::text::Profile;

/// The least share, in percent, of the profile's counts that lies in functions that fit.
pub const BOUND: u128 = 95;

/// The count of functions that do not fit which a reading names.
const NAMED: usize = 10;

/// What [`judged`] reads: the counts of the profile and of its functions that fit, the same outside
/// the largest function, that function's key, and each function that does not fit with its counts
/// and whether a build holds its name under another hash, largest first.
pub struct Reading {
    pub all: (u128, u128),
    pub rest: (u128, u128),
    pub largest: String,
    pub lost: Vec<(String, u128, bool)>,
}

/// `keyed` returns `name` with its unit and the hash of each crate path left out.
fn keyed(name: &str) -> String {
    let mut pieces = symbol(name).split("Cs");
    let mut key = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let digits = piece.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let hash = piece[digits..].starts_with('_') && digits > 0;
        key.push_str("Cs");
        key.push_str(if hash { &piece[digits..] } else { piece });
    }
    key
}

impl Reading {
    /// `fits` holds where both shares reach [`BOUND`] percent; a profile with no counts does not fit.
    pub fn fits(&self) -> bool {
        let reaches = |(kept, total): (u128, u128)| kept * 100 >= total * BOUND;
        self.all.1 > 0 && reaches(self.all) && reaches(self.rest)
    }

    /// `lines` returns the reading's lines: the two shares, then up to [`NAMED`] functions that do
    /// not fit.
    pub fn lines(&self) -> Vec<String> {
        let percent = |(kept, total): (u128, u128)| match total {
            0 => "no count".to_owned(),
            _ => format!(
                "{}.{:02} percent",
                kept * 100 / total,
                kept * 10_000 / total % 100
            ),
        };
        let mut lines = vec![format!(
            "release-profile: fit: {} of the profile's counts lie in functions the builds hold \
             with the same shape, and {} of the counts outside the largest function, {}; the \
             bound of each is {BOUND} percent",
            percent(self.all),
            percent(self.rest),
            self.largest
        )];
        for (name, count, reshaped) in self.lost.iter().take(NAMED) {
            let held = match reshaped {
                true => "the builds hold it with another shape",
                false => "no build holds its name",
            };
            lines.push(format!(
                "release-profile: lost: {} of the counts, {name}: {held}",
                percent((*count, self.all.1))
            ));
        }
        lines
    }
}

/// `judged` reads `profile` against the names and hashes of `builds`.
pub fn judged(profile: &Profile, builds: &[Profile]) -> Reading {
    let held: HashSet<(&str, u64)> = builds
        .iter()
        .flat_map(|build| &build.records)
        .map(|record| (record.name.as_str(), record.hash))
        .collect();
    let names: HashSet<&str> = held.iter().map(|(name, _)| *name).collect();
    let mut functions: BTreeMap<String, (u128, u128)> = BTreeMap::new();
    let mut all = (0, 0);
    let mut lost = Vec::new();
    for record in &profile.records {
        let count = u128::from(record.count());
        let fits = held.contains(&(record.name.as_str(), record.hash));
        let kept = if fits { count } else { 0 };
        let function = functions.entry(keyed(&record.name)).or_default();
        *function = (function.0 + kept, function.1 + count);
        all = (all.0 + kept, all.1 + count);
        if !fits && count > 0 {
            lost.push((
                record.name.clone(),
                count,
                names.contains(record.name.as_str()),
            ));
        }
    }
    let largest = functions.iter().max_by_key(|(_, (_, count))| *count);
    let (largest, (kept, count)) = largest
        .map(|(key, counts)| (key.clone(), *counts))
        .unwrap_or_default();
    let rest = (all.0 - kept, all.1 - count);
    lost.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    Reading {
        all,
        rest,
        largest,
        lost,
    }
}
