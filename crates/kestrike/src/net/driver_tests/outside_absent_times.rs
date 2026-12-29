//! How long a marker answers for a row that stands, and what each step of a row's life answers.

use super::{Answer, FENCED, KEY, Kind, NONE, ROUND_US, Zone, zone};

/// The last "no such row" behind the row's first save, which purges nothing, where nobody saves again: a marker that
/// stands at the save, and one whose BEGIN or whose bytes come behind it.
#[test]
fn outside_rows_of_how_long_a_wrong_marker_stays() {
    for life_ms in [2_000, 60_000, 3_600_000] {
        for (kind, late_us) in [
            (Kind::PutData, None),
            (Kind::PutBegin, Some(5_000)),
            (Kind::PutBegin, Some(900_000)),
            (Kind::PutBegin, Some(5_000_000)),
            (Kind::PutBegin, Some(50_000_000)),
            (Kind::PutData, Some(29_000_000)),
            (Kind::PutData, Some(31_000_000)),
        ] {
            for put_us in [1_000_000, super::LONG_US] {
                zone(0x0D05, |zone| {
                    zone.life_ms = life_ms;
                    zone.put_us = put_us;
                    let mut landed = None;
                    let saved;
                    if let Some(late_us) = late_us {
                        let late = zone.hold(0, KEY, (0, NONE), kind);
                        saved = zone.now() * 1_000 + zone.ahead_ns;
                        zone.rounds(late_us / ROUND_US);
                        landed = Some(zone.land(0, late));
                    } else {
                        assert_eq!(zone.fill(0, KEY, 0, NONE), Answer::Done);
                        saved = zone.now() * 1_000 + zone.ahead_ns;
                    }
                    let mut last = None;
                    for _ in 0..2_000 {
                        let answer = zone.get(1, KEY);
                        if answer == Answer::Miss {
                            break;
                        }
                        assert_eq!(answer, Answer::Value(NONE));
                        last = Some(zone.now() * 1_000 + zone.ahead_ns - saved);
                        zone.ahead_ns += u64::from(life_ms) * 1_000;
                    }
                    println!(
                        "LIFE life_ms={life_ms} late={kind:?} by_us={late_us:?} put_deadline_us={put_us} landed={landed:?} last_wrong_ms={:?}",
                        last.map(|ns| ns / 1_000_000)
                    );
                });
            }
        }
    }
}

/// What the service does at each save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recipe {
    /// The guide's letter: the marker at 0, and 1 through the version before.
    Letter,
    /// The marker at 0, and 0 through the version before.
    FromZero,
    /// The absence is version 1 and a deleted row's absence the next one: 1 through the version before.
    Absence,
}

fn said(answer: Answer, value: u64) -> String {
    match answer {
        Answer::Value(NONE) => if value == 0 { "none" } else { "NONE" }.to_owned(),
        Answer::Value(read) if read == value => "row".to_owned(),
        Answer::Value(_) => "OLD".to_owned(),
        Answer::Miss => "miss".to_owned(),
        FENCED => "status 3".to_owned(),
        Answer::Done => "published".to_owned(),
        other => format!("{other:?}"),
    }
}

/// A row that is asked for, made, changed, deleted, made again and changed, each save run commit first, with a get
/// behind each step, the fill or the marker that follows a miss, and a get behind that.
#[test]
fn outside_rows_of_each_step_of_a_rows_life() {
    for recipe in [Recipe::Letter, Recipe::FromZero, Recipe::Absence] {
        zone(0x0D06, |zone| {
            let start = u64::from(recipe == Recipe::Absence);
            let (mut version, mut value) = (start, 0);
            let mut row = Vec::new();
            let steps = [
                "asked",
                "made",
                "changed",
                "deleted",
                "made again",
                "changed again",
            ];
            for (at, step) in steps.into_iter().enumerate() {
                if at > 0 {
                    let deletes = step == "deleted";
                    let below = version;
                    if !deletes || recipe == Recipe::Absence {
                        version += 1;
                    }
                    value = if deletes { 0 } else { at as u64 };
                    let low = u64::from(recipe != Recipe::FromZero);
                    if low <= below {
                        zone.purge_from(1, KEY, low, below);
                    }
                }
                let first = zone.get(0, KEY);
                let mut cell = said(first, value);
                if first == Answer::Miss {
                    let put = match (value, recipe) {
                        (0, Recipe::Absence) => (version, NONE),
                        (0, _) => (0, NONE),
                        _ => (version, value),
                    };
                    let filled = zone.fill(0, KEY, put.0, put.1);
                    let next = zone.get(1, KEY);
                    cell = format!(
                        "{cell}, put {}, then {}",
                        said(filled, value),
                        said(next, value)
                    );
                }
                row.push(format!("{step}: {cell}"));
            }
            println!("STEPS {recipe:?}: {}", row.join("; "));
        });
    }
}

impl Zone<'_, '_> {
    /// A name's answer, and the put that a miss draws: the row at version 1, or the marker at version 0.
    pub(super) fn asked(&mut self, name: u32, value: u64) -> Answer {
        let answer = self.get(0, name);
        if answer == Answer::Miss {
            let version = u64::from(value != NONE);
            assert_eq!(self.fill(0, name, version, value), Answer::Done);
        }
        answer
    }
}
