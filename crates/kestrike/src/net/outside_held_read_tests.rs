//! These tests measure client GET outcomes when disk reads stall or owner polling pauses.

use super::fetch::Outcome;
use super::frame::Status;
use super::held::{self, Counts, Rule};
use super::outside_ack_cadence_tests::{Flight, MAIN, Scene, Setup, with_scene};
use super::owner_tests::key;
use super::requests::RequestId;

/// The class of 241,011 body bytes.
const LARGE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The harness restores the disk's tick cadence after the specified number of turns.
    Disk(u64),
    /// The owner resumes its turns once every GET is decided.
    Owner,
}

#[derive(Debug, Clone)]
struct Row {
    outcomes: Vec<Option<Outcome>>,
    /// Turns from the stop to the first and to the last outcome.
    turns: (u64, u64),
    bytes: usize,
    get_retries: u64,
    ack_retries: u64,
    /// `restarts` counts the increase in `FetchReport::parked_answers` during the run.
    restarts: u64,
    duplicates: u64,
    dropped_replies: u64,
    counts: Counts,
}

fn client_turn(scene: &mut Scene<'_, '_>, ids: &[RequestId], flight: &mut Flight) {
    scene.net.borrow_mut().advance(scene.turn);
    let _ = scene.client.poll(scene.turn * 100);
    for id in ids {
        while let Some(fragment) = scene.client.take(*id) {
            flight.bytes += fragment.bytes().len();
        }
    }
    scene.turn += 1;
}

fn held_gets(
    scene: &mut Scene<'_, '_>,
    (class, count): (usize, usize),
    after: usize,
    stop: Stop,
    (wait_us, limit): (u64, u64),
) -> Row {
    let now = scene.turn * 100;
    let name = key(class as u8 + 1);
    let ids: Vec<RequestId> = (0..count)
        .map(|_| scene.client.get(name, 64, 1 << 20, now, wait_us).unwrap())
        .collect();
    let fetch = scene.client.fetch_report();
    let serve = scene.owner.serve_report();
    let _ = held::take();
    let mut flight = Flight::default();
    let tick = scene.tick;
    let (mut stopped, mut first, mut last) = (None, None, None);
    for _ in 0..limit {
        if stopped.is_none() && flight.bytes >= after {
            stopped = Some(scene.turn);
            if matches!(stop, Stop::Disk(_)) {
                scene.tick = u32::MAX;
            }
        }
        let resumed = match (stop, stopped) {
            (Stop::Disk(turns), Some(at)) => scene.turn >= at + turns,
            (Stop::Owner, Some(_)) => last.is_some(),
            (_, None) => false,
        };
        if resumed {
            scene.tick = tick;
        }
        if stop == Stop::Owner && stopped.is_some() && !resumed {
            client_turn(scene, &ids, &mut flight);
        } else {
            scene.turn(&ids, &mut flight);
        }
        let decided = (ids.iter())
            .filter(|id| scene.client.outcome(**id).is_some())
            .count();
        if decided > 0 && first.is_none() {
            first = Some(scene.turn);
        }
        if decided == count && last.is_none() {
            last = Some(scene.turn);
        }
        let census = scene.owner.census();
        let running = resumed || after == usize::MAX;
        if last.is_some() && running && census.active + census.draining == 0 {
            break;
        }
    }
    scene.tick = tick;
    let outcomes: Vec<Option<Outcome>> = ids.iter().map(|id| scene.client.outcome(*id)).collect();
    for id in ids {
        assert!(scene.client.retire(id), "{outcomes:?}");
    }
    let (fetch_after, serve_after) = (scene.client.fetch_report(), scene.owner.serve_report());
    let from = stopped.unwrap_or(0);
    Row {
        outcomes,
        turns: (
            first.unwrap_or(0).saturating_sub(from),
            last.unwrap_or(0).saturating_sub(from),
        ),
        bytes: flight.bytes,
        get_retries: fetch_after.get_retries - fetch.get_retries,
        ack_retries: fetch_after.ack_retries - fetch.ack_retries,
        restarts: fetch_after.parked_answers - fetch.parked_answers,
        duplicates: serve_after.duplicates - serve.duplicates,
        dropped_replies: serve_after.dropped_replies - serve.dropped_replies,
        counts: held::take(),
    }
}

const FORMS: [(&str, Rule, bool); 5] = [
    ("tree", Rule::Tree, false),
    ("each-today", Rule::Each, false),
    ("each-changed", Rule::Each, true),
    ("spaced-changed", Rule::Spaced(100_000), true),
    ("tree-changed", Rule::Tree, true),
];

const WAIT_US: u64 = 30_000_000;
const LIMIT: u64 = 400_000;

fn summary(outcomes: &[Option<Outcome>]) -> String {
    let mut kinds: Vec<(Option<Outcome>, usize)> = Vec::new();
    for outcome in outcomes {
        match kinds.iter_mut().find(|(kind, _)| kind == outcome) {
            Some((_, count)) => *count += 1,
            None => kinds.push((*outcome, 1)),
        }
    }
    let parts = kinds.iter().map(|(kind, count)| match kind {
        Some(outcome) => format!("{count}x{outcome:?}"),
        None => format!("{count}xUndecided"),
    });
    parts.collect::<Vec<_>>().join("+")
}

fn print(form: &str, name: &str, row: &Row) {
    let Row {
        outcomes,
        turns,
        bytes,
        get_retries,
        ack_retries,
        restarts,
        duplicates,
        dropped_replies,
        counts,
    } = row;
    println!(
        "held {form} {name} outcomes={} turns={}..{} bytes={bytes} get_retries={get_retries} \
         ack_retries={ack_retries} restarts={restarts} duplicates={duplicates} \
         dropped_replies={dropped_replies} owner gets={} acks={} shared={} dropped={} spaced={} \
         reader fresh={} kept={} counted={}",
        summary(outcomes),
        turns.0,
        turns.1,
        counts.gets,
        counts.acks,
        counts.shared,
        counts.dropped,
        counts.spaced,
        counts.fresh,
        counts.kept,
        counts.counted,
    );
}

/// The eight rows of one GET under `rule` and `reader`, by name.
fn single(rule: Rule, reader: bool) -> Vec<(&'static str, Row)> {
    let mut rows = Vec::new();
    held::set(rule, reader);
    with_scene(MAIN, 1, |scene, _| {
        let _ = scene.gets(key(LARGE as u8 + 1), 1);
        let plan: [(&'static str, usize, Stop, u64); 8] = [
            ("first-750ms", 0, Stop::Disk(7_500), WAIT_US),
            ("first-5s", 0, Stop::Disk(50_000), WAIT_US),
            ("later-750ms", 100_000, Stop::Disk(7_500), WAIT_US),
            ("later-5s", 100_000, Stop::Disk(50_000), WAIT_US),
            ("first-past-2s", 0, Stop::Disk(30_000), 2_000_000),
            ("later-past-2s", 100_000, Stop::Disk(30_000), 2_000_000),
            ("owner-first", 0, Stop::Owner, WAIT_US),
            ("owner-later", 100_000, Stop::Owner, WAIT_US),
        ];
        for (name, after, stop, wait_us) in plan {
            let row = held_gets(scene, (LARGE, 1), after, stop, (wait_us, LIMIT));
            rows.push((name, row));
        }
        let _ = scene.gets(key(LARGE as u8 + 1), 1);
    });
    held::set(Rule::Tree, false);
    rows
}

#[test]
fn outside_probe_prints_the_rows_of_a_held_get() {
    for (form, rule, reader) in FORMS {
        for (name, row) in single(rule, reader) {
            print(form, name, &row);
        }
    }
}

#[test]
fn outside_probe_prints_the_answers_of_a_slow_disk() {
    let forms = [
        ("tree", Rule::Tree),
        ("each-changed", Rule::Each),
        ("spaced-24ms", Rule::Spaced(24_000)),
        ("spaced-100ms", Rule::Spaced(100_000)),
    ];
    for (form, rule) in forms {
        for turns in [20, 40, 100, 400, 1_000, 3_000] {
            held::set(rule, true);
            let setup = Setup {
                tick: turns * 1_000,
                ..MAIN
            };
            with_scene(setup, 1, |scene, _| {
                let row = held_gets(
                    scene,
                    (LARGE, 1),
                    usize::MAX,
                    Stop::Disk(0),
                    (WAIT_US, LIMIT),
                );
                print(form, &format!("command-{}us", turns * 100), &row);
            });
            held::set(Rule::Tree, false);
        }
    }
}

#[test]
fn outside_probe_prints_the_rows_of_many_held_gets() {
    let forms = [
        ("tree", Rule::Tree, false),
        ("each-today", Rule::Each, false),
        ("each-changed", Rule::Each, true),
        ("spaced-changed", Rule::Spaced(100_000), true),
        ("spaced-300ms-changed", Rule::Spaced(300_000), true),
    ];
    let count = 8;
    for replies in [8, 4, 2, 1] {
        for (form, rule, reader) in forms {
            let plan = [
                ("first-750ms", 0, 7_500),
                ("first-5s", 0, 50_000),
                ("later-5s", 400_000, 50_000),
            ];
            for (name, after, stall) in plan {
                held::set(rule, reader);
                let setup = Setup { replies, ..MAIN };
                with_scene(setup, count, |scene, _| {
                    let stop = Stop::Disk(stall);
                    let row = held_gets(scene, (LARGE, count), after, stop, (WAIT_US, LIMIT));
                    print(form, &format!("{count}-gets-ring-{replies}-{name}"), &row);
                });
                held::set(Rule::Tree, false);
            }
        }
    }
}

/// The outcome of one GET of the large class whose read stops for `turns` turns behind `after` bytes, with the
/// turns to it and the counts.
fn one(rule: Rule, reader: bool, after: usize, stop: Stop, wait_us: u64) -> Row {
    let mut row = None;
    held::set(rule, reader);
    with_scene(MAIN, 1, |scene, objects| {
        let _ = scene.gets(key(LARGE as u8 + 1), 1);
        row = Some(held_gets(scene, (LARGE, 1), after, stop, (wait_us, LIMIT)));
        let flight = scene.gets(key(LARGE as u8 + 1), 1);
        assert_eq!(flight.bytes, objects[LARGE].len());
    });
    held::set(Rule::Tree, false);
    row.unwrap()
}

const UNAVAILABLE: Status = Status::OwnerUnavailable;

/// The owner answers each duplicate GET of a request whose first read command stays out for 750 ms with PARKED:
/// the tree's reader restarts its count at each answer and the GET completes, where the tree's owner leaves the
/// same GET to end `Failed(OwnerUnavailable)` 693.1 ms behind the stop.
#[test]
fn an_answered_get_outlasts_the_ladder_ahead_of_start() {
    let tree = one(Rule::Tree, false, 0, Stop::Disk(7_500), WAIT_US);
    assert_eq!(tree.outcomes, [Some(Outcome::Failed(UNAVAILABLE))]);
    assert_eq!(
        (tree.turns.1, tree.counts.gets, tree.restarts),
        (6_931, 0, 0)
    );
    let answered = one(Rule::Each, false, 0, Stop::Disk(7_500), WAIT_US);
    assert_eq!(answered.outcomes, [Some(Outcome::Complete)]);
    let Row {
        get_retries,
        restarts,
        counts,
        ..
    } = answered;
    assert_eq!(
        (get_retries, restarts, counts.gets, counts.fresh),
        (33, 33, 33, 33)
    );
}

/// Behind START the tree's reader takes each PARKED frame and keeps its count, so the answered GET ends
/// `Incomplete(OwnerUnavailable)` as the unanswered one does. A reader that restarts a started request's count
/// at a PARKED frame completes the GET.
#[test]
fn a_started_get_outlasts_the_ladder_where_its_reader_counts_the_answer() {
    let today = one(Rule::Each, false, 100_000, Stop::Disk(7_500), WAIT_US);
    assert_eq!(today.outcomes, [Some(Outcome::Incomplete(UNAVAILABLE))]);
    let Counts {
        acks,
        kept,
        counted,
        ..
    } = today.counts;
    assert_eq!(
        (today.turns.1, acks, kept, counted, today.restarts),
        (6_931, 30, 30, 0, 0)
    );
    let changed = one(Rule::Each, true, 100_000, Stop::Disk(7_500), WAIT_US);
    assert_eq!(changed.outcomes, [Some(Outcome::Complete)]);
    let Counts {
        acks,
        kept,
        counted,
        ..
    } = changed.counts;
    assert_eq!((acks, kept, counted, changed.restarts), (33, 0, 33, 33));
}

/// An owner that takes no turn sends no answer, and the GET ends `OwnerUnavailable` at the ladder's end under
/// the answering rule and the counting reader as under the tree's. A read that stays out past the GET's wait of
/// 2 s ends the answered GET `TimedOut` at that wait.
#[test]
fn an_answered_get_ends_at_its_deadline_and_a_stopped_owner_ends_it_at_the_ladder() {
    let first = one(Rule::Each, true, 0, Stop::Owner, WAIT_US);
    assert_eq!(first.outcomes, [Some(Outcome::Failed(UNAVAILABLE))]);
    let later = one(Rule::Each, true, 100_000, Stop::Owner, WAIT_US);
    assert_eq!(later.outcomes, [Some(Outcome::Incomplete(UNAVAILABLE))]);
    assert_eq!((first.turns.1, later.turns.1), (6_931, 6_931));
    assert_eq!((first.restarts, later.restarts), (0, 0));
    let timed = Status::TimedOut;
    let first = one(Rule::Each, true, 0, Stop::Disk(30_000), 2_000_000);
    assert_eq!(first.outcomes, [Some(Outcome::Failed(timed))]);
    let later = one(Rule::Each, true, 100_000, Stop::Disk(30_000), 2_000_000);
    assert_eq!(later.outcomes, [Some(Outcome::Incomplete(timed))]);
    assert!(
        first.turns.1 <= 20_001 && later.turns.1 <= 20_001,
        "{first:?} {later:?}"
    );
}

fn eight(rule: Rule, replies: u32) -> Row {
    let mut row = None;
    held::set(rule, true);
    let setup = Setup { replies, ..MAIN };
    with_scene(setup, 8, |scene, _| {
        let stop = Stop::Disk(50_000);
        row = Some(held_gets(scene, (LARGE, 8), 0, stop, (WAIT_US, LIMIT)));
    });
    held::set(Rule::Tree, false);
    row.unwrap()
}

fn ended(row: &Row, outcome: Outcome) -> usize {
    let same = |ended: &&Option<Outcome>| **ended == Some(outcome);
    row.outcomes.iter().filter(same).count()
}

/// Eight GETs of one peer wait on one disk stopped for 5 s. Where the owner answers each duplicate, a reply ring
/// of four entries carries four GETs, and the other four end `Failed(OwnerUnavailable)` at the ladder's end with
/// 30 answers dropped each. Where the owner spaces a request's answers 100 ms apart, rings of four and of two
/// entries carry all eight.
#[test]
fn a_ring_narrower_than_the_waiting_gets_carries_them_where_the_answers_are_spaced() {
    let each = eight(Rule::Each, 4);
    let failed = ended(&each, Outcome::Failed(UNAVAILABLE));
    assert_eq!(
        (ended(&each, Outcome::Complete), failed),
        (4, 4),
        "{each:?}"
    );
    assert_eq!(
        (each.turns.0, each.counts.dropped),
        (6_931, 120),
        "{each:?}"
    );
    for replies in [4, 2] {
        let spaced = eight(Rule::Spaced(100_000), replies);
        assert_eq!(
            ended(&spaced, Outcome::Complete),
            8,
            "{replies}: {spaced:?}"
        );
    }
}
