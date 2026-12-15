//! The rule that classifies the spans of a model's coverage listings as unreached.
//!
//! A span is a [`Location`]: a module and a first and last position, each a line and a column. One span
//! contains another of the same module when it starts no later and ends no earlier. An occurrence of a
//! span in one section's span lines is a line whose location contains the span and under which no nested
//! line's location also contains it; the occurrence has a positive count when that line's count is
//! positive. A span is evaluated in a set of span-line lists when one of its occurrences there, or an
//! occurrence of a listed span inside it, has a positive count.
//!
//! For N span lines, [`unreached`] makes O(N²) calls of `contains`: `positive` reads each line a bounded
//! number of times, and the filter that keeps outer spans compares pairs of unreached spans.

use std::collections::{BTreeMap, BTreeSet};

use crate::json::Integer;
use crate::tla_check::{Location, Section};

type Spans = [(usize, Location, Integer)];

/// One section's span lines and the locations they list that have an occurrence with a positive count.
struct Lines<'a> {
    spans: &'a Spans,
    inside: BTreeSet<&'a Location>,
}

#[cfg(test)]
thread_local! {
    static CONTAINS_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn contains(outer: &Location, inner: &Location) -> bool {
    #[cfg(test)]
    CONTAINS_CALLS.with(|calls| calls.set(calls.get() + 1));
    outer.module == inner.module && outer.first <= inner.first && inner.last <= outer.last
}

/// Whether an occurrence of `target` in `spans` has a positive count. The scan under a line ends at the
/// first nested line that contains `target`, so the scans of one call share no line.
fn positive(spans: &Spans, target: &Location) -> bool {
    let zero = Integer::from(0u64);
    spans
        .iter()
        .enumerate()
        .any(|(at, (depth, location, count))| {
            *count > zero
                && contains(location, target)
                && spans
                    .iter()
                    .skip(at + 1)
                    .find(|(nested, location, _)| nested <= depth || contains(location, target))
                    .is_none_or(|(nested, _, _)| nested <= depth)
        })
}

fn reached(spans: &Spans) -> BTreeSet<&Location> {
    let listed: BTreeSet<&Location> = spans.iter().map(|(_, location, _)| location).collect();
    listed
        .into_iter()
        .filter(|location| positive(spans, location))
        .collect()
}

fn evaluated(target: &Location, listings: &[&Lines<'_>]) -> bool {
    listings.iter().any(|lines| {
        positive(lines.spans, target)
            || lines
                .inside
                .iter()
                .any(|location| contains(target, location))
    })
}

/// The unreached spans of one model's listings, each listing the sections of one case, as pairs of a
/// section name and a location, sorted by location, then by name.
///
/// For a section name that ran in one listing or more, a span it lists with count 0 in a listing where
/// it ran is unreached when it is not evaluated in that name's span lines of the listings where it ran.
/// For a section name that ran in no listing, a span it lists is unreached when it is not evaluated in
/// the span lines of any section of any listing. Of two unreached spans of one name, one inside the
/// other, only the outer one is in the result.
pub fn unreached(listings: &[&[Section]]) -> Vec<(String, Location)> {
    let every: Vec<(&Section, Lines<'_>)> = listings
        .iter()
        .flat_map(|listing| listing.iter())
        .map(|section| {
            let lines = Lines {
                spans: &section.spans,
                inside: reached(&section.spans),
            };
            (section, lines)
        })
        .collect();
    let all: Vec<&Lines<'_>> = every.iter().map(|(_, lines)| lines).collect();
    let mut ran: BTreeMap<&str, Vec<&Lines<'_>>> = BTreeMap::new();
    for (section, lines) in &every {
        if section.ran {
            ran.entry(section.name.as_str()).or_default().push(lines);
        }
    }
    let zero = Integer::from(0u64);
    let candidates: BTreeSet<(&str, &Location)> = every
        .iter()
        .flat_map(|(section, _)| {
            section
                .spans
                .iter()
                .map(move |(_, location, count)| (*section, location, count))
        })
        .filter(|(section, _, count)| {
            !ran.contains_key(section.name.as_str()) || (section.ran && **count == zero)
        })
        .map(|(section, location, _)| (section.name.as_str(), location))
        .collect();
    let found: BTreeSet<(&str, &Location)> = candidates
        .into_iter()
        .filter(|(name, location)| {
            !evaluated(
                location,
                ran.get(name).map_or(all.as_slice(), Vec::as_slice),
            )
        })
        .collect();
    let mut kept: Vec<(String, Location)> = found
        .iter()
        .filter(|(name, location)| {
            !found.iter().any(|(other, outer)| {
                other == name && outer != location && contains(outer, location)
            })
        })
        .map(|(name, location)| ((*name).to_owned(), (*location).clone()))
        .collect();
    kept.sort_by(|(one, at), (other, place)| at.cmp(place).then_with(|| one.cmp(other)));
    kept
}

#[cfg(test)]
#[path = "spans_tests.rs"]
mod tests;
