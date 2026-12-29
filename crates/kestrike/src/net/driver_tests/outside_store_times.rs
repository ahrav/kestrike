//! What a key answers behind the moment, save by save, and for how long.

use super::{Answer, KEY, Kind, Outcome, Status, Store, Value, Zone, value, zone};

/// Where the key's object stands at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    Object,
    /// The owner gave the object up, or its life ended.
    Gone,
}

/// The two orders of a save: `docs/agents/hosted-client.md`, "The order of a save".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    CommitThenPurge,
    PurgeThenCommit,
}

/// One save of process 1 behind the moment, with a get between its two steps and one behind it, and the fill that
/// follows a miss.
fn save(zone: &mut Zone<'_, '_>, store: &mut Store, order: Order) -> [String; 3] {
    let from = store.version;
    let commit = |store: &mut Store| {
        store.version += 1;
        store.value = value(store.history, store.version);
    };
    if order == Order::CommitThenPurge {
        commit(store);
    } else if from > 0 {
        zone.purge(1, KEY, from);
    }
    let between = said(zone.get(0, KEY), store);
    if order == Order::PurgeThenCommit {
        commit(store);
    } else if from > 0 {
        zone.purge(1, KEY, from);
    }
    let behind = zone.get(0, KEY);
    let filled = if behind == Answer::Miss {
        match zone.fill(0, KEY, store.version, store.value) {
            Answer::Done => "published".to_owned(),
            other => {
                let refused = Answer::Ended(Outcome::Failed, Some(Status::Contended));
                assert_eq!(other, refused);
                "status 3".to_owned()
            }
        }
    } else {
        "none".to_owned()
    };
    [between, said(behind, store), filled]
}

/// What a get answered, by the history and the version of its value.
fn said(answer: Answer, store: &Store) -> String {
    let named = |value: Value| {
        let own = match value {
            value if value == store.value => "own",
            value if value >> 32 == store.history => "old",
            _ => "LOST",
        };
        let history = if value >> 32 == 0 { 'A' } else { 'B' };
        format!("{own} {history}{}", value & 0xFFFF_FFFF)
    };
    match answer {
        Answer::Value(value) => named(value),
        Answer::Miss => "miss".to_owned(),
        other => format!("{other:?}"),
    }
}

/// The store goes from version `n` back to version `m`, and saves until the key is right again.
#[test]
fn outside_rows_of_each_save_behind_the_moment() {
    for (n, m) in [(5, 2), (5, 0), (1, 0), (3, 2)] {
        for order in [Order::CommitThenPurge, Order::PurgeThenCommit] {
            for stands in [Stands::Object, Stands::Gone] {
                zone(0x0C04, |zone| {
                    let mut store = Store::went_back(zone, n, m);
                    if m == 0 {
                        store.value = 0;
                    }
                    if stands == Stands::Gone {
                        zone.ahead_ns += (u64::from(zone.life_ms) + 1_000) * 1_000_000;
                        zone.rounds(2);
                    }
                    let mut row = vec![format!("read {}", said(zone.get(1, KEY), &store))];
                    if stands == Stands::Gone && m > 0 {
                        let filled = zone.fill(1, KEY, store.version, store.value);
                        row.push(format!("fill {filled:?}"));
                    }
                    for _ in m..=n {
                        let [between, behind, filled] = save(zone, &mut store, order);
                        row.push(format!(
                            "save {}: between {between}, behind {behind}, fill {filled}",
                            store.version
                        ));
                    }
                    println!("SAVES n={n} m={m} {order:?} {stands:?}: {}", row.join("; "));
                });
            }
        }
    }
}

/// How long a lost value is answered where nobody saves and nobody acts: `life_ms` from its put, which can land
/// behind the moment.
#[test]
fn outside_rows_of_how_long_a_lost_value_stays() {
    for life_ms in [2_000, 60_000, 3_600_000] {
        for (kind, late_us) in [
            (Kind::PutData, None),
            (Kind::PutData, Some(5_000_000)),
            (Kind::PutData, Some(29_000_000)),
            (Kind::PutData, Some(31_000_000)),
            (Kind::PutBegin, Some(5_000_000)),
            (Kind::PutBegin, Some(50_000_000)),
        ] {
            zone(0x0C05, |zone| {
                zone.life_ms = life_ms;
                let store = Store::went_back(zone, 4, 2);
                // The moment is now, on the storage's clock.
                let moment = zone.now() * 1_000 + zone.ahead_ns;
                let mut landed = None;
                if let Some(late_us) = late_us {
                    // Process 0 read version 5 ahead of the moment, and its BEGIN is late, or its bytes behind the grant.
                    zone.purge(0, KEY, 4);
                    let late = zone.hold(0, KEY, (5, value(0, 5)), kind);
                    zone.rounds(late_us / super::ROUND_US);
                    landed = Some(zone.land(0, late));
                }
                let mut last = None;
                let step_ns = u64::from(life_ms) * 1_000;
                for _ in 0..2_000 {
                    let answer = zone.get(1, KEY);
                    if answer == Answer::Miss {
                        break;
                    }
                    assert!(matches!(answer, Answer::Value(read) if read != store.value));
                    last = Some(zone.now() * 1_000 + zone.ahead_ns - moment);
                    zone.ahead_ns += step_ns;
                }
                println!(
                    "LIFE life_ms={life_ms} late={kind:?} by_us={late_us:?} landed={landed:?} last_lost_read_ms={:?}",
                    last.map(|ns| ns / 1_000_000)
                );
            });
        }
    }
}

/// A change taken back by hand as a save of its own: the old bytes under the next version.
#[test]
fn outside_a_change_taken_back_as_a_save_answers_no_value_that_it_took_back() {
    for order in [Order::CommitThenPurge, Order::PurgeThenCommit] {
        zone(0x0C0B, |zone| {
            let mut store = Store::went_back(zone, 5, 5);
            // Version 5 was the bad change. Version 6 holds the bytes of version 4, and a late put holds version 5.
            let late = zone.hold(0, KEY, (5, value(0, 5)), Kind::PutBegin);
            assert_eq!(zone.get(1, KEY), Answer::Value(value(0, 5)));
            if order == Order::PurgeThenCommit {
                zone.purge(1, KEY, 5);
            }
            (store.version, store.value) = (6, value(0, 4));
            if order == Order::CommitThenPurge {
                zone.purge(1, KEY, 5);
            }
            assert_eq!(zone.get(1, KEY), Answer::Miss);
            assert_eq!(zone.fill(1, KEY, store.version, store.value), Answer::Done);
            let refused = Answer::Ended(Outcome::Failed, Some(Status::Contended));
            assert_eq!(zone.land(0, late), refused);
            assert_eq!(zone.get(1, KEY), Answer::Value(store.value));
        });
    }
}
