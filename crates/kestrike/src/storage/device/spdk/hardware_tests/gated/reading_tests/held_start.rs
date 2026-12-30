//! The gated check's command over a cycle that was held inside its first `start`, ahead of its open. Such a
//! cycle has no fill, so no pattern record and no ledger stand, and the cell's check asks the gated check
//! whether the first start was so held ([`held_ahead`]). Each case runs the command through its own record
//! reads, with the seams that the command hands the cell's check, beside the second start's owner over the
//! simulated disk. The commands take a caller in the host's PID namespace alone, so each case prints one
//! `skipped:` line and asserts nothing where the case's process runs in another.

use std::collections::HashMap;

use super::super::super::cell::channel::{Call, Replied, Reply, SOCKET};
use super::super::super::cell::commands::{self, Var};
use super::super::super::cell::exercise::Exercise;
use super::super::super::cell::inputs::Reader;
use super::super::super::cell::ledger::{Book, LEDGER};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::Pattern as Acts;
use super::super::super::cell::rules::Opening;
use super::super::check::{check_under, connected, held_ahead, listened};
use super::super::commands::judging;
use super::super::commands_tests::{KEYS, SPAN};
use super::super::covered;
use super::super::hold::PENDING;
use super::super::instant;
use super::super::owner_tests::SEED;
use super::super::replace_tests::{Cell, opening_of};
use super::*;

const FIXTURE: &str = include_str!("../../cell/fixtures/workload.json");

/// A connection that hands each request on and notes its operation and its key.
struct Counted<'a, C> {
    call: C,
    asked: &'a RefCell<Vec<(Op, u64)>>,
}

impl<C: Call> Call for Counted<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.borrow_mut().push((request.op, request.key));
        self.call.call(request)
    }

    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
    }
}

/// What one run of the command gave: its exit, what it printed, and the requests it sent the owner.
struct Ran {
    exit: i32,
    out: String,
    asked: Vec<(Op, u64)>,
}

impl Ran {
    /// The tags of the printed lines, in their order.
    fn tags(&self) -> Vec<&str> {
        let tagged = |line| str::split_once(line, ' ').map(|(tag, _)| tag);
        self.out.lines().filter_map(tagged).collect()
    }

    /// The object of the line of `tag`, where one such line was printed.
    fn stated(&self, tag: &str) -> Option<Value> {
        let lines = self.out.lines();
        let mut stated = lines.filter_map(|line| line.strip_prefix(tag)?.strip_prefix(' '));
        let line = stated.next().filter(|_| stated.next().is_none())?;
        serde_json::from_str(line).ok()
    }

    /// The exit with the `ok` and the `reason_code` of the one `RESULT` line, or with none where no one such
    /// line was printed.
    fn verdict(&self) -> (i32, Option<(bool, String)>) {
        let stated = self.stated("RESULT").and_then(|result| {
            let reason = result["reason_code"].as_str()?.to_owned();
            Some((result["ok"].as_bool()?, reason))
        });
        (self.exit, stated)
    }
}

/// One read of each key in the keys' order, the requests of a check that refills nothing.
fn one_read_a_key() -> Vec<(Op, u64)> {
    (0..KEYS).map(|key| (Op::Get, key)).collect()
}

fn passed() -> (i32, Option<(bool, String)>) {
    (0, Some((true, "opened cold".to_owned())))
}

fn failed(code: &str) -> (i32, Option<(bool, String)>) {
    (0, Some((false, code.to_owned())))
}

/// The names of the entries of `dir`, the lock files apart: a command takes its locks at names of their own,
/// which state nothing of the cycle.
fn names(dir: &Path) -> Vec<String> {
    let mut names = entries_of(dir);
    names.retain(|name| !name.ends_with(".lock"));
    names
}

/// A cycle that was held in its first start, where its second start's owner serves: the instant of the hold,
/// the state directory, the command's words, the host the command's caller is judged on, and what the
/// first start's returned park left at `cell-open.1`, a whole refused open record.
#[derive(Clone, Copy)]
struct Cycle<'c> {
    instant: Instant,
    dir: &'c Path,
    words: &'c HashMap<String, String>,
    host: &'c Host,
    refused_open: &'c [u8],
}

impl Cycle<'_> {
    fn var(&self) -> impl Fn(&str) -> Option<OsString> + '_ {
        move |name| self.words.get(name).map(OsString::from)
    }

    /// The command over the cycle's words.
    fn check(&self) -> Ran {
        self.check_over(&self.var())
    }

    /// The command over the words of `var`, as `gated::check::check_command` composes it: the cell's check
    /// through `covered::checked`, with the witness's notes ahead of both seams and the witness's instant, and
    /// a connection that counts what it hands on to the cell's own.
    fn check_over(&self, var: Var<'_>) -> Ran {
        let asked = RefCell::new(Vec::new());
        let caller = (own_euid(), (0, self.host));
        let counted = |exercise: &Exercise, pattern: &Acts, open: &Opening| {
            let call = commands::remote(exercise, pattern, open)?;
            Ok(Counted {
                call,
                asked: &asked,
            })
        };
        let cell = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
            let base = Exercise::read(var).map(|exercise| exercise.base);
            let answers = listened(seen, base, commands::answering);
            let calls = connected(seen, counted);
            let seams = (answers, calls);
            let (step, under) = (commands::remote, seen.under());
            covered::checked(var, caller, seams, step, under, &mut clock_us, printed)
        };
        let mut out = Vec::new();
        let exit = check_under(var, own_euid(), cell, &mut out);
        let out = String::from_utf8(out).unwrap();
        Ran {
            exit,
            out,
            asked: asked.into_inner(),
        }
    }

    /// The answer of the question that the cell's check asks, over the records as they stand and the words
    /// as the gated check reads them.
    fn held(&self) -> bool {
        let var = self.var();
        let Ok(exercise) = Exercise::read(&var) else {
            return false;
        };
        let open = opening_of(&exercise.base, 2, KEYS);
        held_ahead(judging(&var).ok().flatten(), &exercise, 2, &open)
    }

    /// The command is refused with nothing printed, nothing asked of the owner and no name added or taken
    /// away: the usage refusal, whose line goes to standard error.
    fn unjudged(&self, what: &str) {
        let before = names(self.dir);
        let ran = self.check();
        let refused = (ran.exit, ran.out.as_str(), ran.asked.len());
        assert_eq!(refused, (2, "", 0), "{what}");
        assert_eq!(names(self.dir), before, "{what}: the names");
    }

    /// [`Cycle::unjudged`] by the question's own answer: the records as they stand give no proof.
    fn refused(&self, what: &str) {
        assert!(!self.held(), "{what}: the question's answer");
        self.unjudged(what);
    }

    /// The command judges the cycle and passes it, with one read of each key.
    fn judged(&self, what: &str) -> Ran {
        assert!(self.held(), "{what}: the question's answer");
        let ran = self.check();
        assert_eq!(ran.verdict(), passed(), "{what}: {}", ran.out);
        assert_eq!(ran.asked, one_read_a_key(), "{what}");
        ran
    }

    /// The cycle under `words` in the place of its own.
    fn worded<'w>(&'w self, words: &'w HashMap<String, String>) -> Cycle<'w> {
        Cycle { words, ..*self }
    }

    /// The cycle's words with `word` set to `value`, or taken away.
    fn words_with(&self, word: &str, value: Option<&str>) -> HashMap<String, String> {
        let mut words = self.words.clone();
        match value {
            Some(value) => words.insert(Reader::name(word), value.to_owned()),
            None => words.remove(&Reader::name(word)),
        };
        words
    }

    /// Lays `bytes` at `name` for the run of `row`, and puts back what stood there, or nothing.
    fn with<T>(&self, name: &str, bytes: &[u8], row: impl FnOnce() -> T) -> T {
        let path = self.dir.join(name);
        let stood = std::fs::read(&path).ok();
        std::fs::write(&path, bytes).unwrap();
        let ran = row();
        match stood {
            Some(stood) => std::fs::write(&path, stood).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        ran
    }
}

/// `held_cycle` runs one cycle whose first start is held at `instant` and `rows` beside its second start's
/// owner, and returns what `rows` gave, or `None` where the commands' premise does not stand.
///
/// It lays the cycle in the order of the cell's commands. The first start is [`hung`]; its park returns, which
/// a unit's never does, so what that return left is taken away and the directory is held to its entries at the
/// park. The second start's record is laid once, in a second boot, and the reading is made against it. The
/// second tenure runs over the same medium by [`Cell::serving`], which writes no start record: its owner
/// writes its own gated, loaded and open records. Behind `rows` the start record of the start 2 still has the
/// digest it was laid with. With `other`, the reading reads the held unit's other image: the medium it reads
/// holds bytes of the case's own in the unit's range, and the trip record states their digests as the write's.
fn held_cycle<T: Send>(
    instant: Instant,
    other: bool,
    rows: impl FnOnce(&Cycle<'_>) -> T + Send,
) -> Option<T> {
    let host = Host::system();
    let name = instant.name();
    let cell = Cell::sized(1 << 30);
    // The cell's own guard says whether a command takes this caller: it refuses one outside the host's PID
    // namespace, and a refusal on any other ground fails the case.
    if let Err(why) = commands::ruled(&cell.base, own_euid(), (0, &host)) {
        let outside = host.in_initial_pid_namespace().ok() == Some(false);
        assert!(outside, "{name}: the commands' guard: {why}");
        eprintln!("skipped: the commands need the host's PID namespace");
        return None;
    }
    let dir = cell.base.state.clone();
    let scratch = Scratch::new();
    // The owner of these cases is sized by `acts()`, whose weights the fixture states the other way round.
    let text = FIXTURE.replace("\"weights\": [1, 3]", "\"weights\": [3, 1]");
    assert_ne!(text, FIXTURE, "premise: the fixture's weights");
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, &text).unwrap();
    let base = &cell.base;
    let words: HashMap<String, String> = [
        ("RUN", base.run.clone()),
        ("CYCLE", base.cycle.to_string()),
        ("DEVICE", base.device.to_str().unwrap().to_owned()),
        ("BYTES", base.bytes.to_string()),
        ("STATE", base.state.to_str().unwrap().to_owned()),
        ("LIMIT_S", base.limit_s.to_string()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", workload.to_str().unwrap().to_owned()),
        ("SEED", SEED.to_string()),
        ("KEYS", KEYS.to_string()),
        (instant::INSTANT, name.to_owned()),
    ]
    .into_iter()
    .map(|(name, word)| (Reader::name(name), word))
    .collect();
    let var = |name: &str| words.get(name).map(OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let loaded = exercise.loaded().unwrap().0;
    assert_eq!(loaded, acts(), "premise: the command's pattern");

    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let Hung {
        tenured,
        at_park,
        doubled,
        ..
    } = hung(&cell.setup, &mut rig, instant, true);
    let at_park = at_park.unwrap_or_else(|| panic!("{name}: {tenured:?}"));
    assert_eq!(tenured.open, Opened::Refused, "{name}: no open");
    let refused_open = std::fs::read(dir.join(record_name("open", 1))).unwrap();
    for behind in ["open", "status"] {
        std::fs::remove_file(dir.join(record_name(behind, 1))).unwrap();
    }
    if instant == Instant::ActivationWrite {
        let stored = std::fs::read(dir.join("authority")).unwrap();
        let record = LocalRecord::decode(&stored).unwrap();
        std::fs::remove_file(marker_path(&cell.setup, &record)).unwrap();
    }
    assert_eq!(entries_of(&dir), at_park.entries, "{name}: at the park");

    restarted(&dir);
    let laid = launched(&dir, 2).expect("the start record of the start 2");
    let mut medium = rig.media.borrow().clone();
    if other {
        let trip = at_park.trip.clone().expect("the trip record at the park");
        assert!(trip.kept, "{name}: a kept write never reaches the medium");
        let range = trip.start as usize..(trip.start + u64::from(trip.len)) as usize;
        medium[range.clone()].fill(0x5a);
        let new = medium[range].chunks(PIECE).map(sha256_of).collect();
        let restated = Trip { new, ..trip };
        state::publish(&dir, TRIP, restated.line().as_bytes()).unwrap();
    }
    let rooted = hosted(&scratch);
    let node = prebind(&rooted, &medium, Fault::None);
    bound(&cell.setup, &scratch, &rooted, Some(node));
    let report = standing(&dir).unwrap().expect("the start's report");
    assert_eq!(report.started.as_ref(), Some(&laid), "{name}: the reading");

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let mut doubled = doubled;
    let run = Run {
        pattern: counted(&acts()),
        ..Run::of(2)
    };
    let cycle = Cycle {
        instant,
        dir: &dir,
        words: &words,
        host: &host,
        refused_open: &refused_open,
    };
    let on = (&mut rig, &mut doubled);
    let (second, done) = cell.serving(on, (run, text.as_bytes()), || {
        // The owner's socket takes its name behind the open record; the rows compare the directory's names.
        let (socket, begun) = (dir.join(SOCKET), std::time::Instant::now());
        while !socket.exists() && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let done = rows(&cycle);
        let stands = launched(&dir, 2);
        assert_eq!(stands.as_ref(), Some(&laid), "{name}: one start record");
        done
    });
    assert_eq!(second.open, Opened::Cold, "{name}: {second:?}");
    Some(done)
}

/// A cycle held at `instant` whose second start opened is judged by the command with no pattern record and
/// no ledger: exit 0, one `RESULT` line that passes the cold open, one `CLOCK` line and one `READING` line, and
/// one read of each key. The check writes no pattern record: it adds the ledger it creates and its report. The
/// report of the reading that the `READING` line states names the start record that stands. A status record
/// of the start 1, which an owner writes ahead of its open, takes nothing from the proof. And the instant is
/// read once: a lookup that names the state at its first read and a state of a fill at each later one is judged
/// as the first names it.
fn judged_with_no_pattern_record(instant: Instant) {
    let name = instant.name();
    let ran = held_cycle(instant, false, |cycle| {
        let before = names(cycle.dir);
        let absent = |entry: &str| !before.iter().any(|name| name == entry);
        assert!(absent("cell-pattern") && absent(LEDGER), "{before:?}");
        let first = cycle.judged("the cycle as the cut left it");
        let added: Vec<String> = (names(cycle.dir).into_iter())
            .filter(|entry| !before.contains(entry))
            .collect();
        let laid = launched(cycle.dir, 2);
        let status = record_name("status", 1);
        cycle.with(&status, b"", || {
            cycle.judged("a status record of the start 1")
        });
        let reads = std::cell::Cell::new(0_u32);
        let word = Reader::name(instant::INSTANT);
        let moved = |name: &str| {
            if name == word {
                reads.set(reads.get() + 1);
            }
            match name == word && reads.get() > 1 {
                true => Some(OsString::from(Instant::SegmentWrite.name())),
                false => cycle.words.get(name).map(OsString::from),
            }
        };
        let again = cycle.check_over(&moved);
        (first, added, laid, again)
    });
    let Some((first, added, laid, again)) = ran else {
        return;
    };
    assert_eq!(first.tags(), ["RESULT", "CLOCK", READING_TAG], "{name}");
    assert_eq!(added, [record_name("check", 2).as_str(), LEDGER], "{name}");
    let reading = first.stated(READING_TAG).expect("one READING line");
    assert_eq!(reading["ordinal"], 2, "{name}: {reading}");
    assert_eq!(Some(&reading["started"]), laid.map(Value::from).as_ref());
    assert_eq!(again.verdict(), passed(), "{name}: one read of the word");
    assert_eq!(again.asked, one_read_a_key(), "{name}");
}

#[test]
fn a_cycle_held_at_activation_write_whose_second_start_opened_is_judged_with_no_pattern_record() {
    judged_with_no_pattern_record(Instant::ActivationWrite);
}

#[test]
fn a_cycle_held_at_root_slot_write_whose_second_start_opened_is_judged_with_no_pattern_record() {
    judged_with_no_pattern_record(Instant::RootSlotWrite);
}

/// The proof is a record of the first start: with the trip record gone the question answers no and the
/// command keeps the cell's refusal, whatever else stands; the missing pattern record and the missing open
/// record of the start 1 prove nothing. With the record put back the cycle is judged.
fn refused_with_no_trip_record(instant: Instant) {
    held_cycle(instant, false, |cycle| {
        assert!(cycle.held(), "premise: the cycle as the cut left it");
        let trip = std::fs::read(cycle.dir.join(TRIP)).unwrap();
        std::fs::remove_file(cycle.dir.join(TRIP)).unwrap();
        cycle.refused("no trip record");
        state::publish(cycle.dir, TRIP, &trip).unwrap();
        cycle.judged("the trip record put back");
    });
}

#[test]
fn a_cycle_held_at_activation_write_with_no_trip_record_keeps_the_refusal_of_no_pattern_record() {
    refused_with_no_trip_record(Instant::ActivationWrite);
}

#[test]
fn a_cycle_held_at_root_slot_write_with_no_trip_record_keeps_the_refusal_of_no_pattern_record() {
    refused_with_no_trip_record(Instant::RootSlotWrite);
}

/// The proof reads its records and is not their presence. One thing is wrong a row, over records that are
/// valid in everything else: a writes record of another run and of another cycle; another start record at
/// the start 1 than the one the header's digest states; a trip record of another hold than the record's last
/// line states; the mark of a pending publish, and that mark moved aside; and an entry at each name that an
/// owner writes only behind an accepted open, the open record as the refused one that the returned park
/// left. Each is the cell's refusal, and behind the last row the cycle, as it stood, is judged.
#[test]
fn a_record_of_the_first_start_that_does_not_prove_the_hold_keeps_the_refusal_of_no_pattern_record()
{
    held_cycle(Instant::RootSlotWrite, false, |cycle| {
        let dir = cycle.dir;
        assert!(cycle.held(), "premise: the cycle as the cut left it");
        let writes = std::fs::read(dir.join(WRITES)).unwrap();
        let of = Header::of(&writes).expect("the writes record's header");
        let behind = &writes[of.line().len()..];
        let headed = |header: Header| [header.line().as_bytes(), behind].concat();
        let another_run = Header {
            run: format!("{}-2", of.run),
            ..of.clone()
        };
        let another_cycle = Header {
            cycle: of.cycle + 1,
            ..of.clone()
        };
        cycle.with(WRITES, &headed(another_run), || {
            cycle.refused("a writes record of another run");
        });
        cycle.with(WRITES, &headed(another_cycle), || {
            cycle.refused("a writes record of another cycle");
        });
        let restarted = start_record(&base(dir), 1, SECOND_BOOT, (2, None, None), true);
        cycle.with(&record_name("start", 1), restarted.as_bytes(), || {
            cycle.refused("another start record at the start 1");
        });
        let trip = Trip::standing(dir).unwrap().expect("the trip record");
        let slot = u64::from(trip.len);
        let elsewhere = Trip {
            start: slot - trip.start.min(slot),
            ..trip.clone()
        };
        assert_ne!(elsewhere.start, trip.start, "the other slot");
        cycle.with(TRIP, elsewhere.line().as_bytes(), || {
            cycle.refused("a trip record of another hold");
        });
        cycle.with(PENDING, b"", || cycle.refused("a pending mark"));
        let aside = format!("{PENDING}.7.aside");
        cycle.with(&aside, b"", || cycle.refused("a mark moved aside"));
        let open = record_name("open", 1);
        cycle.with(&open, cycle.refused_open, || {
            cycle.refused("the refused open record of the start 1");
        });
        for kind in ["ready", "endings", "loaded"] {
            let name = record_name(kind, 1);
            cycle.with(&name, b"", || cycle.refused(&name));
        }
        cycle.judged("each record as the cut left it");
    });
}

/// Every other check keeps the refusal: one word of the command is changed a row, to the control arm, to an
/// event, to no instant, to the other state of the first start and to a state of a fill. Behind the last row
/// the cycle under its own words is judged.
#[test]
fn a_check_under_other_words_than_the_held_cycle_s_keeps_the_refusal_of_no_pattern_record() {
    for instant in [Instant::ActivationWrite, Instant::RootSlotWrite] {
        let ran = held_cycle(instant, false, |cycle| {
            assert!(cycle.held(), "premise: the cycle as the cut left it");
            let other = match instant {
                Instant::ActivationWrite => Instant::RootSlotWrite,
                _ => Instant::ActivationWrite,
            };
            let rows = [
                ("the control arm", instant::ARM, Some("control")),
                ("the event cut", "EVENT", Some("cut")),
                ("no instant", instant::INSTANT, None),
                ("the other state", instant::INSTANT, Some(other.name())),
                ("a state of a fill", instant::INSTANT, Some("segment-write")),
            ];
            for (what, word, value) in rows {
                let words = cycle.words_with(word, value);
                cycle.worded(&words).refused(what);
            }
            cycle.judged("the cycle's own words");
        });
        if ran.is_none() {
            return;
        }
    }
}

/// A hit of any key fails the cycle, since no fill was sent: the owner is sent one fill ahead of the check,
/// with no ledger row, of the key of the pattern's first act in one cycle and of another key in the next. The
/// check prints its lines and exits 0 with `check:1`.
#[test]
fn a_hit_of_any_key_behind_a_cycle_held_in_its_first_start_reads_check_1() {
    let first = acts().acts()[0];
    assert_eq!((first.op, first.version), (Op::Fill, 1), "the first act");
    for key in [first.key, (first.key + 5) % KEYS] {
        let ran = held_cycle(Instant::RootSlotWrite, false, |cycle| {
            let exercise = Exercise::read(&cycle.var()).unwrap();
            let open = opening_of(&exercise.base, 2, KEYS);
            let acts = acts();
            let mut early = commands::remote(&exercise, &acts, &open).unwrap();
            let fill = Request {
                op: Op::Fill,
                key,
                version: 1,
                class: acts.class(key),
            };
            assert_eq!(early.call(fill).unwrap().replied, Replied::Acked);
            drop(early);
            assert!(cycle.held(), "the question's answer");
            cycle.check()
        });
        let Some(ran) = ran else {
            return;
        };
        assert_eq!(ran.verdict(), failed("check:1"), "key {key}: {}", ran.out);
        assert_eq!(ran.tags(), ["RESULT", "CLOCK", READING_TAG], "key {key}");
        assert_eq!(ran.asked, one_read_a_key(), "key {key}");
    }
}

/// The second open stays with rule 3. The gated record of the start 2 alone is restated as its owner writes
/// it for a start whose store named a checkpoint: `checkpoint_named` true and the first Publish's cause
/// `time-ceiling`, with its turn and the other thirteen members as they stood. A cold open behind a named
/// checkpoint is owed warm: the check prints its lines and exits 0 with `check:3`.
#[test]
fn a_cold_second_open_behind_a_named_checkpoint_reads_check_3_in_a_cycle_held_in_its_first_start() {
    let ran = held_cycle(Instant::ActivationWrite, false, |cycle| {
        let name = record_name("gated", 2);
        let stood = std::fs::read_to_string(cycle.dir.join(&name)).unwrap();
        let mut record: Value = serde_json::from_str(stood.trim_end()).unwrap();
        let members = record.as_object().map_or(0, serde_json::Map::len);
        let first = &record["first_publish"];
        let written = (members, &record["checkpoint_named"], &first["cause"]);
        assert_eq!(written, (15, &json!(false), &json!("cold-open")), "{stood}");
        assert!(first["turn_us"].is_u64(), "the turn of a committed Publish");
        record["checkpoint_named"] = true.into();
        record["first_publish"]["cause"] = "time-ceiling".into();
        let named = format!("{record}\n");
        cycle.with(&name, named.as_bytes(), || cycle.check())
    });
    let Some(ran) = ran else {
        return;
    };
    assert_eq!(ran.verdict(), failed("check:3"), "{}", ran.out);
    assert_eq!(ran.tags(), ["RESULT", "CLOCK", READING_TAG]);
    assert_eq!(ran.asked, one_read_a_key());
}

/// The held unit stays with the reading's verdict, and the proof asks nothing of the reading. Where the
/// second start's reading read the unit as its other image, the check reads `check:held-unit` and states the
/// report. Where no report of a reading stands, it reads `check:reading` and prints no `READING` line. Both
/// print the cell's lines and exit 0.
#[test]
fn the_held_unit_s_reading_is_judged_behind_the_result_of_a_cycle_held_in_its_first_start() {
    for instant in [Instant::ActivationWrite, Instant::RootSlotWrite] {
        let name = instant.name();
        let imaged = held_cycle(instant, true, |cycle| {
            assert!(cycle.held(), "{name}: the question's answer");
            cycle.check()
        });
        let Some(imaged) = imaged else {
            return;
        };
        assert_eq!(imaged.verdict(), failed(UNHELD), "{name}: {}", imaged.out);
        assert_eq!(imaged.tags(), ["RESULT", "CLOCK", READING_TAG], "{name}");
        let reading = imaged.stated(READING_TAG).expect("one READING line");
        let read = &reading["held"]["whole"];
        assert_eq!(*read, CLASSES[1], "{name}: the unit's other image");
    }
    let unread = held_cycle(Instant::RootSlotWrite, false, |cycle| {
        std::fs::remove_file(cycle.dir.join(READING)).unwrap();
        assert!(cycle.held(), "the question's answer");
        cycle.check()
    });
    let Some(unread) = unread else {
        return;
    };
    assert_eq!(unread.verdict(), failed(UNREAD), "{}", unread.out);
    assert_eq!(unread.tags(), ["RESULT", "CLOCK"]);
}

/// Behind the proof the check takes two histories: no ledger, or a ledger that holds its header line alone.
/// A ledger that holds the pattern's first act as a valid row, and one that holds that row torn, are each the
/// cell's refusal, with the question answered yes and the file byte for byte as it stood. The header alone,
/// as a first check of the cycle leaves it, is judged.
#[test]
fn a_ledger_with_a_row_keeps_the_refusal_and_a_header_alone_is_judged_in_a_cycle_held_in_its_first_start()
 {
    held_cycle(Instant::ActivationWrite, false, |cycle| {
        let exercise = Exercise::read(&cycle.var()).unwrap();
        let session = opening_of(&exercise.base, 2, KEYS).session.unwrap();
        let first = acts().acts()[0];
        let mut book = Book::create(cycle.dir, &exercise.header()).unwrap();
        book.append(first.op, first.key, first.version, session)
            .unwrap();
        drop(book);
        let row = std::fs::read(cycle.dir.join(LEDGER)).unwrap();
        let feed = row.iter().position(|byte| *byte == b'\n').unwrap();
        let (head, torn) = (&row[..=feed], &row[..row.len() - 9]);
        for (what, ledger) in [("a valid row", &row[..]), ("a torn row", torn)] {
            std::fs::write(cycle.dir.join(LEDGER), ledger).unwrap();
            assert!(cycle.held(), "{what}: the question's answer");
            cycle.unjudged(what);
            let stands = std::fs::read(cycle.dir.join(LEDGER)).unwrap();
            assert_eq!(stands, ledger, "{what}: the look writes no byte");
        }
        std::fs::write(cycle.dir.join(LEDGER), head).unwrap();
        cycle.judged("a header alone");
        cycle.judged("a second check of the cycle");
    });
}

/// The question comes with no publisher, so the cell's check still refuses the cycle of a takeover ahead
/// of the question, the ledger and the connect: beside a record of a takeover's form the command exits 2 with
/// no line, creates no ledger and sends the owner nothing, though the question would answer yes.
#[test]
fn a_takeover_s_record_beside_a_cycle_held_in_its_first_start_keeps_the_check_refused_ahead_of_the_ledger()
 {
    held_cycle(Instant::RootSlotWrite, false, |cycle| {
        let form = record_name("takeover", 1);
        cycle.with(&form, b"", || {
            assert!(cycle.held(), "the question's answer");
            cycle.unjudged("a record of a takeover's form");
            assert!(!cycle.dir.join(LEDGER).exists(), "no ledger was created");
        });
        cycle.judged("the record taken away");
    });
}
