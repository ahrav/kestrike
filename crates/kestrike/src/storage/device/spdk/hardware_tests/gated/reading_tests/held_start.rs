//! The gated check after an interrupted first open, with its records on disk and only its owner replies scripted.

use super::super::super::cell::binding::spawn_quiet;
use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{self, Var};
use super::super::super::cell::exercise::Exercise;
use super::super::super::cell::ledger::{Book, LEDGER};
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::Pattern;
use super::super::super::cell::rules::Opening;
use super::super::check::check_under;
use super::super::commands_tests::{gated_line, hit};
use super::*;

fn reopened(instant: Instant) -> Cycle {
    let mut cycle = Cycle::new();
    for (name, value) in [
        ("RUN", RUN.to_owned()),
        ("CYCLE", CYCLE.to_string()),
        ("INSTANT", instant.name().to_owned()),
        ("KEYS", "2".to_owned()),
    ] {
        cycle.vars.insert(format!("KESTRIKE_CELL_{name}"), value);
    }
    cycle.started(1);
    let dir = &cycle.state;
    tenured(dir, 1);
    tenured(dir, 2);
    let header = Header {
        instant,
        ..header(1)
    };
    std::fs::write(dir.join(WRITES), format!("{}{}\n", header.line(), attach())).unwrap();
    let offset = match instant {
        Instant::ActivationWrite => ROOT_UNITS * UNIT,
        Instant::RootSlotWrite => 0,
        _ => panic!("not a pre-open hold"),
    };
    let medium = medium_with(&[], offset, &piece(3));
    kept_beside(dir, &medium, offset);
    taken(dir, &start(2), Road::Kernel, |plan| {
        observed(&mut Stored::of(&medium), plan)
    })
    .unwrap();
    let exercise = Exercise::read(&cycle.var()).unwrap();
    commands::readied(&exercise.base, 2, &sha256_of(&exercise.snapshot().unwrap())).unwrap();
    open_as(&cycle, Opened::Cold, false);
    cycle
}

fn open_as(cycle: &Cycle, open: Opened, named: bool) {
    let word = open.word();
    let line = gated_line(word, &format!("opened {word}"), (false, None));
    std::fs::write(cycle.state.join("cell-open.2"), line).unwrap();
    let gated = json!({"form": 3, "owner": "gated", "why": "restart", "run": RUN, "cycle": CYCLE,
        "ordinal": 2, "first_publish": {"cause": if named { "time-ceiling" } else { "cold-open" }, "turn_us": 7},
        "seeded": [], "played": [], "seed": 7, "keys": 2, "checkpoint_named": named,
        "queue": null, "ceiling_ns": 1000000, "recovery": null});
    std::fs::write(cycle.state.join("cell-gated.2"), format!("{gated}\n")).unwrap();
}

struct Gets<'a> {
    asked: &'a RefCell<Vec<u64>>,
    session: u64,
    hit: Option<(u64, Vec<u8>)>,
}

impl Call for Gets<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        assert_eq!(request.op, Op::Get, "nothing writes before judgment");
        self.asked.borrow_mut().push(request.key);
        let replied = match self.hit.take_if(|(key, _)| *key == request.key) {
            Some((_, bytes)) => hit(bytes),
            None => Replied::Miss,
        };
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

fn check(cycle: &Cycle, hit: Option<u64>) -> (i32, Vec<u8>, Vec<u64>) {
    let (asked, mut out) = (RefCell::new(Vec::new()), Vec::new());
    let owner = own_euid();
    let cell = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
        let exercise = Exercise::read(var).unwrap();
        let log = &asked;
        let replies = move |_: &Exercise, pattern: &Pattern, open: &Opening| {
            Ok(Gets {
                asked: log,
                session: open.session.unwrap(),
                hit: hit.map(|key| (key, pattern.content(key, 1))),
            })
        };
        let seams = (commands::answering, replies, seen);
        super::super::covered::checked(
            var,
            (owner, exercise),
            seams,
            commands::remote,
            &mut super::super::super::cell::measure::clock_us,
            printed,
        )
    };
    let exit = check_under(&cycle.var(), owner, cell, &mut out);
    (exit, out, asked.into_inner())
}

fn judged(cycle: &Cycle, hit: Option<u64>, expected: (bool, &str)) {
    let (exit, out, asked) = check(cycle, hit);
    assert_eq!(exit, 0);
    assert_eq!(asked, [0, 1]);
    let (result, tags) = lines_of(out);
    assert_eq!(verdict(&result), expected, "{result}");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    assert!(!cycle.state.join(commands::PATTERN).exists());
}

/// The check refuses `cycle` ahead of its first request: exit 2, no line, no get and no check report.
/// `what` names the planted contradiction in a failure.
fn refused(cycle: &Cycle, what: &str) {
    let (exit, out, asked) = check(cycle, None);
    assert_eq!((exit, out.len(), asked), (2, 0, Vec::new()), "{what}");
    assert!(!cycle.state.join("cell-check.2").exists(), "{what}");
}

#[test]
fn the_check_reads_all_keys_after_the_activation_write_held_the_first_open() {
    let cycle = reopened(Instant::ActivationWrite);
    let _quiet = spawn_quiet();
    judged(&cycle, None, (true, "opened cold"));
    judged(&cycle, Some(0), (false, "check:1")); // The first act's exact bytes are still unissued.
    open_as(&cycle, Opened::Cold, true);
    judged(&cycle, None, (false, "check:3"));
}

#[test]
fn the_check_reads_all_keys_after_the_root_slot_write_held_the_first_open() {
    let cycle = reopened(Instant::RootSlotWrite);
    let _quiet = spawn_quiet();
    judged(&cycle, None, (true, "opened cold"));
    // Key 0's first fill is the act an ordinary pattern credits over a ledger with no row.
    judged(&cycle, Some(0), (false, "check:1"));
    open_as(&cycle, Opened::Warm, true);
    judged(&cycle, None, (true, "opened warm"));
    judged(&cycle, Some(1), (false, "check:1"));
    taken(&cycle.state, &start(2), Road::Kernel, |plan| {
        observed(&mut Stored::of(&piece(9)), plan)
    })
    .unwrap();
    judged(&cycle, None, (false, "check:held-unit"));
}

#[test]
fn a_missing_pattern_is_no_empty_history_without_the_first_starts_hold() {
    let mut cycle = reopened(Instant::ActivationWrite);
    let _quiet = spawn_quiet();
    let dir = cycle.state.clone();
    let earlier =
        gated_line("cold", "opened cold", (false, None)).replace("\"ordinal\":2", "\"ordinal\":1");
    std::fs::write(dir.join("cell-open.1"), earlier).unwrap();
    refused(&cycle, "cell-open.1");
    std::fs::remove_file(dir.join("cell-open.1")).unwrap();
    for name in [
        "cell-ready.1",
        "cell-endings.1",
        "cell-reuse.1",
        "cell-armed.1",
        "cell-loaded.1",
        "cell-instant.1",
        "cell-trip-pending",
        "cell-trip-pending.7.aside",
    ] {
        std::fs::write(dir.join(name), b"contradictory record").unwrap();
        refused(&cycle, name);
        std::fs::remove_file(dir.join(name)).unwrap();
    }
    for name in [TRIP, WRITES, "cell-tenure.1"] {
        std::fs::rename(dir.join(name), dir.join("aside")).unwrap();
        refused(&cycle, name);
        std::fs::rename(dir.join("aside"), dir.join(name)).unwrap();
    }
    let start = dir.join("cell-start.1");
    let line = std::fs::read(&start).unwrap();
    std::fs::write(
        &start,
        start_record(&cycle.base(), 1, "another-boot", (2, None, None), true),
    )
    .unwrap();
    refused(&cycle, "a start record of another boot");
    std::fs::write(start, line).unwrap();
    let word = "KESTRIKE_CELL_INSTANT".to_owned();
    for other in ["root-slot-write", "segment-write", ""] {
        cycle.vars.insert(word.clone(), other.to_owned());
        refused(&cycle, other);
    }
    cycle.vars.insert(word, "activation-write".to_owned());
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let mut book = Book::create(&dir, &exercise.header()).unwrap();
    book.append(Op::Fill, 0, 1, (1 << 32) + 2).unwrap();
    drop(book);
    let ledger = dir.join(LEDGER);
    let bytes = std::fs::read(&ledger).unwrap();
    refused(&cycle, "a ledger row");
    let head = bytes.iter().position(|b| *b == b'\n').unwrap() + 1;
    std::fs::write(&ledger, &bytes[..head + 1]).unwrap();
    refused(&cycle, "a part of a ledger row");
    assert_eq!(std::fs::read(ledger).unwrap(), bytes[..head + 1]);
}

#[test]
fn a_mutation_recorded_behind_the_second_open_is_no_empty_history() {
    let cycle = reopened(Instant::RootSlotWrite);
    let _quiet = spawn_quiet();
    for name in ["cell-reuse.2", "cell-endings.2"] {
        std::fs::write(cycle.state.join(name), b"contradictory record").unwrap();
        refused(&cycle, name);
        std::fs::remove_file(cycle.state.join(name)).unwrap();
    }
    // The judged start's own check report shows no mutation, so a second check judges as the first.
    judged(&cycle, None, (true, "opened cold"));
    assert!(cycle.state.join("cell-check.2").exists());
    judged(&cycle, None, (true, "opened cold"));
}
