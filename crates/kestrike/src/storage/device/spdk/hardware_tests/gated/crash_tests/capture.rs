//! The cases of a cycle under a pass instant: `capture`, the `fill` of such a cycle, and `check` behind an
//! interruption at the hold.

use std::io::Write;

use super::super::capture::capturing;
use super::super::instants::{self, ASKED, Checkpoint, Loaded};
use super::super::owner_tests::shard_record;
use super::super::pass_check;
use super::super::passes::IDLE;
use super::mutation::{rows, served};
use super::*;

const PASSES: [Instant; 5] = [
    Instant::WalkDone,
    Instant::UnitWritten,
    Instant::UnitsVerified,
    Instant::PublishSubmitted,
    Instant::PublishCommitted,
];

/// What a start, a `fill` and a `capture` of a cycle under `instant` are given.
fn under(instant: Instant) -> Given {
    Given {
        instant: Some(instant),
        ..Given::default()
    }
}

/// An output that another thread reads while a command writes it.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Lines {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `capture` runs `capturing` on the host's clock over the socket's own probe, and returns its exit and its
/// lines.
fn capture(exercise: &Exercise, given: &Given) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let answers = commands::answering;
    let exit = capturing(exercise, own_euid(), given, answers, timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// What [`held`] returns: the exit and the lines of `capture`, what the case did while the hold stood, which is
/// `None` where `capture` returned ahead of its `INSTANT` line, and how long behind the raised kill `capture`
/// returned.
type Held<T> = ((i32, String), Option<T>, Duration);

/// `held` runs `capture` on a thread of its own, waits for its `INSTANT` line, runs `during` while the hold
/// stands, and then raises `kill`. `during` takes a flag that reads whether `capture` has returned. With
/// `expiring`, the command's clock reads past its limit from that line on.
fn held<T>(
    exercise: &Exercise,
    given: &Given,
    (kill, expiring): (&AtomicBool, bool),
    during: impl FnOnce(&AtomicBool) -> T,
) -> Held<T> {
    let word = given.instant.expect("a capture at a pass instant").word();
    let last = format!("\nINSTANT {word}\n");
    let (out, returned) = (Lines::default(), AtomicBool::new(false));
    std::thread::scope(|threads| {
        let (mut lines, read) = (out.clone(), out.clone());
        let (returning, relayed) = (&returned, &last);
        let command = threads.spawn(move || {
            let _returned = Raised(returning);
            let mut clock = || match expiring && read.text().ends_with(relayed) {
                true => Some(u64::MAX / 2),
                false => clock_us(),
            };
            let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
            let answers = commands::answering;
            capturing(exercise, own_euid(), given, answers, timing, &mut lines)
        });
        let begun = Reading::now();
        let relayed = || out.text().ends_with(&last);
        while !relayed() && !returned.load(Ordering::Acquire) && begun.elapsed() < SPAN {
            std::thread::sleep(Duration::from_millis(1));
        }
        let done = relayed().then(|| during(&returned));
        kill.store(true, Ordering::Release);
        let killed = Reading::now();
        let exit = command.join().unwrap();
        ((exit, out.text()), done, killed.elapsed())
    })
}

/// `capture_until` runs `capturing` on a clock that reads inside the limit for its first `readings` reads and
/// past it from then on, so a command that waits ends at its limit within that many pauses.
fn capture_until(exercise: &Exercise, given: &Given, readings: u32) -> (i32, String) {
    let (mut out, mut read) = (Vec::new(), 0);
    let mut clock = || {
        read += 1;
        Some(if read > readings { u64::MAX / 2 } else { 0 })
    };
    let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
    let answers = commands::answering;
    let exit = capturing(exercise, own_euid(), given, answers, timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// `answered` asks the owner of start 1 for its record and waits for the answer to that ask.
fn answered(dir: &Path, base: &Base) -> Record {
    let number = instants::ask(dir, base, 1).unwrap();
    let begun = Reading::now();
    loop {
        match Record::read(dir, base, 1).unwrap() {
            Some(record) if record.instant == ASKED && record.ask == Some(number) => return record,
            last if begun.elapsed() > SPAN => panic!("no answer to ask {number}: {last:?}"),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// The record that a line of `out` under `tag` states.
fn stated(out: &str, tag: &str) -> Record {
    let stated = tagged(out, tag).unwrap_or_else(|| panic!("no {tag} line: {out:?}"));
    serde_json::from_value(stated).unwrap()
}

/// The stage of the pass that `record` shows, and whether it shows the pass or the lane held there.
fn stood(record: &Record) -> Option<(&str, bool)> {
    let pass = record.pass.as_ref()?;
    Some((pass.stage.as_str(), pass.held))
}

/// The text of the ask numbered `number` that wants a pass of the owner of start `ordinal`.
fn pass_ask(ordinal: u64, number: u64) -> String {
    format!(
        "{{\"form\":1,\"run\":\"{RUN}\",\"cycle\":{CYCLE},\"ordinal\":{ordinal},\"ask\":{number},\"want\":\"pass\"}}\n"
    )
}

/// The rows of a ledger that holds each act of `acts` once, in the pattern's order, under `session`.
fn whole(acts: &Acts, session: u64) -> Vec<(Op, u64, u64, u64)> {
    let row =
        |act: super::super::super::cell::pattern::Act| (act.op, act.key, act.version, session);
    acts.acts().into_iter().map(row).collect()
}

#[test]
fn a_capture_at_each_pass_instant_relays_the_record_of_its_hold_and_ends_with_its_owner_which_serves_on()
 {
    for instant in PASSES {
        let cycle = Cycle::new();
        let (exercise, acts, dir) = (&cycle.exercise, &cycle.acts, cycle.dir());
        let (base, given, word) = (cycle.base(), under(instant), instant.word());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (filled, captured), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let filled = fill(exercise, &given);
                let during = |_: &AtomicBool| (answered(dir, base), connected(exercise));
                (filled, held(exercise, &given, (kill, false), during))
            });
        assert_eq!(filled, (0, String::new()), "{word}: the whole pattern");
        let ((exit, out), during, ended) = captured;
        let Some((answer, session)) = during else {
            panic!("{word}: capture relayed no hold: exit {exit}, {out:?}");
        };
        let hold = stated(&out, "HELD");
        assert_eq!(
            (exit, out.as_str()),
            (
                0,
                format!("\nHELD {}\nINSTANT {word}\n", line(&hold)).as_str()
            ),
            "{word}: the record of the hold, and the word on a line of its own"
        );
        assert_eq!(
            (hold.instant.as_str(), hold.session, stood(&hold)),
            (word, session, Some((word, true))),
            "{word}: the owner's record of the hold at the armed stage, under the open's session"
        );
        // The owner served on under the hold: it answered the case's ask on a later turn, the hold standing.
        assert_eq!(
            (answer.instant.as_str(), stood(&answer)),
            (ASKED, Some((word, true))),
            "{word}: the answer to an ask for the record while the pass holds"
        );
        let turns = |record: &Record| record.pass.as_ref().map(|pass| pass.turns);
        assert!(
            turns(&answer) > turns(&hold),
            "{word}: the owner's turns went on under the hold: {:?} and {:?}",
            turns(&hold),
            turns(&answer)
        );
        // `capture` sent no act: the owner counts the pattern's acts as acknowledged and none in flight, and the
        // ledger holds the fill's rows alone.
        let sent = acts.acts().len() as u64;
        assert_eq!(
            (hold.acked, answer.acked, answer.in_flight.is_none()),
            (sent, sent, true),
            "{word}: the acts that the owner counts behind the capture"
        );
        assert_eq!(rows(&cycle), whole(acts, session), "{word}: the ledger");
        assert!(
            ended < Duration::from_secs(20),
            "{word}: capture returned {ended:?} behind its owner's end"
        );
        assert_eq!(parks, 0, "{word}: a pass instant parks no owner");
        // Behind the kill no owner looks at an ask. The record that stands is from ahead of the next command's
        // ask, so it is none that the ask is owed, though it shows the pass held: that command ends at its
        // limit with no line.
        let unowed = capture_until(exercise, &given, 30);
        assert_eq!(
            unowed,
            (1, String::new()),
            "{word}: a record from ahead of the ask"
        );
        // A record that states the next command's ask under another session than the open's is refused.
        let standing = answer.ask.expect("the answer's number") + 1;
        let forged = std::thread::scope(|threads| {
            let forger = threads.spawn(|| {
                let begun = Reading::now();
                while begun.elapsed() < SPAN {
                    let ask = state::read(dir, "cell-ask.1").unwrap();
                    let ask = ask.and_then(|text| serde_json::from_str::<Value>(&text).ok());
                    let number = ask.and_then(|ask| ask["ask"].as_u64());
                    if let Some(number) = number.filter(|number| *number > standing) {
                        let mut forged = answer.clone();
                        (forged.ask, forged.session) = (Some(number), session + (1 << 32));
                        state::publish(dir, "cell-instant.1", line(&forged).as_bytes()).unwrap();
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                false
            });
            (capture_until(exercise, &given, 300), forger.join().unwrap())
        });
        assert_eq!(
            forged,
            ((1, String::new()), true),
            "{word}: a record behind the ask under another session"
        );
    }
}

#[test]
fn a_capture_with_no_word_beside_an_owner_that_no_pass_instant_armed_prints_the_answer_alone_and_returns_0()
 {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let ((exit, out), session, took) = served(&cycle, || {
        let begun = Reading::now();
        let captured = capture(exercise, &Given::default());
        (captured, connected(exercise), begun.elapsed())
    });
    assert!(
        took < SPAN,
        "the command returned {took:?} behind its start: it waits for nothing behind its line"
    );
    let answer = stated(&out, "ASKED");
    assert_eq!(
        (exit, out.as_str()),
        (0, format!("\nASKED {}", line(&answer)).as_str()),
        "one line, the owner's answer, while the owner serves on"
    );
    assert_eq!(
        (answer.instant.as_str(), answer.ask, answer.session),
        (ASKED, Some(1), session),
        "the answer to the cycle's first ask, under the open's session"
    );
    assert_eq!(answer.pass, None, "an owner that no pass instant armed");
    assert_eq!(
        state::read(cycle.dir(), "cell-ask.1").unwrap(),
        Some(pass_ask(1, 1)),
        "the ask wants a pass"
    );
}

#[test]
fn a_capture_exits_2_ahead_of_its_ask_for_a_word_that_is_no_pass_instant_s_or_not_the_last_start_s()
{
    let asked = |dir: &Path, ordinal: u64| state::read(dir, &record_name("ask", ordinal)).unwrap();
    let refusal = ((2, String::new()), None);
    // A start armed with no instant: each word is another than the start's, the two pass words among them.
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let words = [
        Instant::WalkDone,
        Instant::PublishCommitted,
        Instant::PayloadWrite,
        Instant::Streaming,
    ];
    let refused = served(&cycle, || {
        words.map(|instant| (capture_until(exercise, &under(instant), 50), asked(dir, 1)))
    });
    for (instant, refused) in words.into_iter().zip(refused) {
        assert_eq!(refused, refusal, "{} beside no instant", instant.word());
    }
    // A start armed with a held instant, and that word: the start's own, and no pass instant's.
    {
        let cycle = Cycle::new();
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let given = under(Instant::PayloadWrite);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, refused, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
            (capture_until(exercise, &given, 50), asked(dir, 1))
        });
        assert_eq!(
            refused, refusal,
            "a held instant's word, which the start was armed with"
        );
    }
    // A start armed with a pass instant: no word and another pass word are not the start's. Behind its kill the
    // next start is given the same word and arms no hold.
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let given = under(Instant::WalkDone);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let others = [Given::default(), under(Instant::UnitWritten)];
    let (_, refused, _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let refused = others.map(|other| (capture_until(exercise, &other, 50), asked(dir, 1)));
        kill.store(true, Ordering::Release);
        refused
    });
    assert_eq!(
        refused,
        [refusal.clone(), refusal.clone()],
        "another word than walk-done"
    );
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, refused, _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &given), |_| {
        (capture_until(exercise, &given, 50), asked(dir, 2))
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    assert_eq!(
        refused, refusal,
        "the start's word at a start behind an earlier start"
    );
}

#[test]
fn a_capture_behind_an_unchanged_log_is_answered_and_exits_1_at_its_limit_with_no_line() {
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let given = under(Instant::WalkDone);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    // No act is acknowledged behind the tenure's first Publish, so the duties defer the pass that the ask let go.
    let (_, (captured, record), _) = tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
        let captured = capture_until(exercise, &given, 60);
        (captured, Record::read(dir, base, 1).unwrap())
    });
    assert_eq!(
        captured,
        (1, String::new()),
        "no line, and exit 1 at the limit"
    );
    assert_eq!(
        state::read(dir, "cell-ask.1").unwrap(),
        Some(pass_ask(1, 1)),
        "the ask for a pass stands"
    );
    let answer = record.expect("the answer to the ask");
    assert_eq!(
        (answer.instant.as_str(), answer.ask, stood(&answer)),
        (ASKED, Some(1), Some((IDLE, false))),
        "the owner answered the ask and let the idle pass go, and no pass reached a stage"
    );
}

#[test]
fn a_capture_exits_1_with_no_ask_behind_an_owner_that_ended_and_where_its_line_cannot_be_written() {
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (exit, offered) = served(&cycle, || {
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let mut closed = super::mutation::Closed::default();
        let none = Given::default();
        let answers = commands::answering;
        let exit = capturing(exercise, own_euid(), &none, answers, timing, &mut closed);
        (exit, String::from_utf8(closed.0).unwrap())
    });
    let answer = stated(&offered, "ASKED");
    assert_eq!(
        (exit, offered.as_str(), answer.ask),
        (1, format!("\nASKED {}", line(&answer)).as_str(), Some(1)),
        "the output was offered the answer's line and refused it"
    );
    cycle.ended(1);
    assert_eq!(
        capture_until(exercise, &Given::default(), 50),
        (1, String::new()),
        "the owner of the last start has ended"
    );
    assert_eq!(
        state::read(dir, "cell-ask.1").unwrap(),
        Some(pass_ask(1, 1)),
        "the one ask is the first command's: the second published none"
    );
}

#[test]
fn a_capture_behind_its_relay_returns_0_at_its_limit_and_at_a_later_start_while_its_owner_serves_on()
 {
    // Behind its two lines the command returns at its limit, and at a later start of the cycle; in both the
    // owner of its start still listens, and answers an ask with the hold standing.
    for later in [false, true] {
        let cycle = Cycle::new();
        let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
        let given = under(Instant::WalkDone);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (filled, captured), _) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
                let filled = fill(exercise, &given);
                let during = |returned: &AtomicBool| {
                    if later {
                        opening_from(exercise, 1, (2, connected(exercise)), false);
                    }
                    let begun = Reading::now();
                    while !returned.load(Ordering::Acquire) && begun.elapsed() < SPAN {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let returned = returned.load(Ordering::Acquire);
                    (returned, answered(dir, base))
                };
                (filled, held(exercise, &given, (kill, !later), during))
            });
        assert_eq!(filled, (0, String::new()), "later start: {later}");
        let ((exit, out), during, _) = captured;
        let (returned, answer) = during.expect("the relay of the hold");
        assert_eq!(
            (exit, returned, out.ends_with("\nINSTANT walk-done\n")),
            (0, true, true),
            "later start: {later}: the command returned 0 behind its lines and ahead of the kill"
        );
        assert_eq!(
            stood(&answer),
            Some(("walk-done", true)),
            "later start: {later}: the owner serves on behind the command's return, the pass held"
        );
    }
}

#[test]
fn a_fill_under_each_pass_word_sends_the_whole_pattern_and_ends_behind_the_answer_of_an_owner_whose_idle_pass_stands_held()
 {
    for instant in PASSES {
        let cycle = Cycle::new();
        let (exercise, acts, dir, base) = (&cycle.exercise, &cycle.acts, cycle.dir(), cycle.base());
        let (given, word) = (under(instant), instant.word());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (_, (unworded, pattern, filled, session, record), parks) =
            tenure(&cycle, (&mut rig, &mut doubled), (1, &given), |_| {
                // With no word the fill is not what the start was armed with: it is refused ahead of the
                // pattern record, which the standing fill writes behind its connection.
                let unworded = fill(exercise, &Given::default());
                let pattern = state::read(dir, "cell-pattern").unwrap();
                let filled = fill(exercise, &given);
                let record = Record::read(dir, base, 1).unwrap();
                (unworded, pattern, filled, connected(exercise), record)
            });
        assert_eq!(
            (unworded, pattern),
            ((2, String::new()), None),
            "{word}: a fill with no word in a cycle armed with the word"
        );
        assert_eq!(
            filled,
            (0, String::new()),
            "{word}: neither HELD nor INSTANT"
        );
        assert_eq!(
            rows(&cycle),
            whole(acts, session),
            "{word}: a row for each act"
        );
        let (answer, sent) = (record.expect("the answer"), acts.acts().len() as u64);
        assert_eq!(
            (answer.instant.as_str(), answer.acked, answer.owed),
            (ASKED, sent, sent),
            "{word}: the fill ended once the answer counted each act as owed"
        );
        let pass = answer.pass.as_ref().expect("a pass instant's record");
        assert_eq!(
            (pass.stage.as_str(), pass.held, pass.reached, pass.before),
            (IDLE, true, false, None),
            "{word}: the answer of an owner whose idle pass stands held, with no pass let go"
        );
        assert_eq!(parks, 0, "{word}");
    }
}

/// `behind_a_cut` runs a cycle of two starts under `instant`. Start 1 takes the fill of the whole pattern and,
/// with `relayed`, a `capture` to its relay, and is killed there; `commands` runs beside start 2, which is given
/// the same word. It returns the lines of that `capture`, the checkpoint that the store named behind the kill,
/// and what `commands` returned.
fn behind_a_cut<T: Send>(
    cycle: &Cycle,
    (instant, relayed): (Instant, bool),
    commands: impl FnOnce() -> T + Send,
) -> (String, Option<Checkpoint>, T) {
    let (exercise, given) = (&cycle.exercise, under(instant));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (_, (filled, captured), _) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |kill| {
        let filled = fill(exercise, &given);
        if !relayed {
            kill.store(true, Ordering::Release);
            return (filled, String::new());
        }
        let ((exit, out), during, _) = held(exercise, &given, (kill, false), |_| ());
        assert_eq!(
            (exit, during),
            (0, Some(())),
            "the capture's relay: {out:?}"
        );
        (filled, out)
    });
    assert_eq!(filled, (0, String::new()), "the fill of start 1");
    let named = shard_record(&cycle.setup).checkpoint.map(Checkpoint::from);
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let (second, done, _) = tenure(cycle, (&mut rig, &mut doubled), (2, &given), |_| commands());
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    (captured, named, done)
}

#[test]
fn a_check_behind_a_kill_at_each_pass_instant_passes_where_the_start_loaded_the_checkpoint_the_hold_names()
 {
    for instant in PASSES {
        let cycle = Cycle::new();
        let (exercise, word) = (&cycle.exercise, instant.word());
        let (captured, named, (exit, out)) =
            behind_a_cut(&cycle, (instant, true), || check(exercise));
        // The store names, behind the kill, the checkpoint that the interruption binds the recovery to: the
        // one ahead of the pass at the first four instants, whose Publish made no store write, and the pass's
        // own at `publish-committed`. The record of the hold names the same one for its instant.
        let hold = stated(&captured, "HELD");
        let pass = hold.pass.as_ref().expect("a pass instant's record");
        let committed = instant == Instant::PublishCommitted;
        let bound = match committed {
            true => pass.committed,
            false => pass.before,
        };
        assert_eq!(
            (bound, named.is_some(), pass.committed.is_some()),
            (named, true, committed),
            "{word}: the checkpoint that the hold's record names is the one the store names"
        );
        assert_ne!(
            pass.before, pass.committed,
            "{word}: the pass's own checkpoint"
        );
        let loaded = Loaded::read(cycle.dir(), cycle.base(), 2).unwrap();
        assert_eq!(
            loaded.map(|loaded| loaded.checkpoint),
            Some(named),
            "{word}: the start behind the kill loaded that checkpoint"
        );
        let result = tagged(&out, "RESULT").unwrap_or_else(|| panic!("{word}: {exit}, {out}"));
        assert_eq!(
            (exit, result["ok"].as_bool()),
            (0, Some(true)),
            "{word}: {out}"
        );
        let report = cycle.report(2);
        assert_eq!(
            report["pass"],
            json!({"word": word, "open": "warm", "named": named, "loaded": named, "installed": null}),
            "{word}: the restart's figures in the report"
        );
        assert_eq!(
            (report["instant"].as_str(), report["interrupted"].as_u64()),
            (Some(word), Some(1)),
            "{word}: {report}"
        );
        assert_eq!(
            (result_of(&report), &report["no_result"]),
            (&result, &Value::Null)
        );
    }
}

#[test]
fn a_check_fails_with_check_checkpoint_where_the_start_loaded_another_checkpoint_than_the_hold_names()
 {
    let cycle = Cycle::new();
    let (exercise, dir, base) = (&cycle.exercise, cycle.dir(), cycle.base());
    let (_, named, ((exit, out), other)) = behind_a_cut(&cycle, (Instant::WalkDone, true), || {
        // The record of the load is written again with the capture number above the one the start loaded.
        let loaded = Loaded::read(dir, base, 2)
            .unwrap()
            .expect("the loaded record");
        let loaded = loaded.checkpoint.expect("a warm load's checkpoint");
        let other = Checkpoint {
            capture: loaded.capture + 1,
            ..loaded
        };
        let record = Loaded::of((RUN, CYCLE, 2), Some(other));
        state::publish(dir, "cell-loaded.2", line(&record).as_bytes()).unwrap();
        (check(exercise), other)
    });
    let result = tagged(&out, "RESULT").unwrap_or_else(|| panic!("{exit}, {out}"));
    assert_eq!(
        (exit, result["ok"].as_bool(), result["reason_code"].as_str()),
        (0, Some(false), Some("check:checkpoint")),
        "{out}"
    );
    let report = cycle.report(2);
    assert_eq!(
        (&report["pass"]["named"], &report["pass"]["loaded"]),
        (&json!(named), &json!(other)),
        "the report states the checkpoint the hold names beside the one the record of the load names"
    );
    assert_eq!(result_of(&report), &result);
}

#[test]
fn a_check_prints_no_result_and_exits_1_where_the_record_does_not_show_the_pass_at_its_instant_or_no_load_is_recorded()
 {
    // The kill lands behind the fill and ahead of any capture: the owner's last record is the answer to the
    // fill's ask, which shows the idle pass held.
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (_, _, (exit, out)) = behind_a_cut(&cycle, (Instant::WalkDone, false), || check(exercise));
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{out}");
    let report = cycle.report(2);
    assert_eq!(
        (result_of(&report), report["no_result"].as_str()),
        (
            &Value::Null,
            Some("the record of start 1 does not show the pass held at walk-done")
        ),
        "{report}"
    );
    // The hold stood at the kill, and the start behind it left no record of the checkpoint it loaded.
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let (_, _, (exit, out)) = behind_a_cut(&cycle, (Instant::WalkDone, true), || {
        std::fs::remove_file(dir.join("cell-loaded.2")).unwrap();
        check(exercise)
    });
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{out}");
    let report = cycle.report(2);
    assert_eq!(
        (result_of(&report), report["no_result"].as_str()),
        (
            &Value::Null,
            Some("the judged start left no record of the checkpoint it loaded")
        ),
        "{report}"
    );
}

#[test]
fn the_pass_s_road_states_the_restart_s_figures_fails_a_verdict_that_holds_for_an_open_that_is_not_warm_and_keeps_every_other_verdict()
 {
    use super::super::super::cell::rules::{Clock, Load, Said};
    let cycle = Cycle::new();
    let instant = Instant::UnitsVerified;
    let (captured, named, ()) = behind_a_cut(&cycle, (instant, true), || ());
    let hold = stated(&captured, "HELD");
    let (_, warm) = last_open(&cycle.exercise, WORKLOAD).unwrap();
    let judge = |opening: &Opening, verdict: Result<Value, String>| {
        let loaded = Loaded::read(cycle.dir(), cycle.base(), 2);
        pass_check::ruled(
            (instant, Some(&hold)),
            opening,
            loaded,
            (json!({}), verdict),
        )
    };
    let holds = || Ok(json!({"ok": true}));
    let (report, verdict) = judge(&warm, holds());
    assert_eq!(
        verdict,
        holds(),
        "a warm open that loaded the checkpoint the hold names"
    );
    assert_eq!(
        report,
        json!({"pass": {
            "word": "units-verified", "open": "warm", "named": named, "loaded": named, "installed": null,
        }}),
        "the figures, and no installed count in an open record that states no load"
    );
    // The open record of a tenure under the shipped clock states its warm load, with the installed count.
    let mut counted = warm.clone();
    let load = Load {
        installed: 7,
        omitted: 0,
        cause: None,
        reason: None,
    };
    counted.clock = Clock::Segment(Said::Trusted, Some(load));
    let (report, verdict) = judge(&counted, holds());
    assert_eq!(
        (verdict, &report["pass"]["installed"]),
        (holds(), &json!(7))
    );
    let mut cold = warm.clone();
    cold.open = Opened::Cold;
    let (report, verdict) = judge(&cold, holds());
    let failed = json!({"ok": false, "reason_code": "check:checkpoint"});
    assert_eq!(verdict, Ok(failed.clone()), "an open that is not warm");
    assert_eq!(
        (report["pass"]["open"].as_str(), &report["result"]),
        (Some("cold"), &failed)
    );
    // A verdict that fails and a cycle with no result stay as they read.
    let missed = json!({"ok": false, "reason_code": "check:missed-fill"});
    assert_eq!(judge(&cold, Ok(missed.clone())).1, Ok(missed));
    let withheld = Err("withheld".to_owned());
    assert_eq!(judge(&cold, withheld.clone()).1, withheld);
}

#[test]
fn an_older_start_s_pass_instant_withholds_the_result_ahead_of_the_road_of_the_latest_start_s_point()
 {
    use super::super::instant::Instant as State;
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let passed = under(Instant::WalkDone);
    let pointed = under(Instant::Point(State::InvalidationWrite));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    // Start 1 is killed at the hold of its pass, and start 2, which was given a point, is killed as well.
    let (_, (filled, captured), _) =
        tenure(&cycle, (&mut rig, &mut doubled), (1, &passed), |kill| {
            let filled = fill(exercise, &passed);
            (filled, held(exercise, &passed, (kill, false), |_| ()))
        });
    assert_eq!(
        (filled, captured.1),
        ((0, String::new()), Some(())),
        "{captured:?}"
    );
    let second = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &second);
    let (second, (), _) = tenure(&cycle, (&mut rig, &mut doubled), (2, &pointed), |kill| {
        kill.store(true, Ordering::Release);
    });
    assert_eq!(second.open, Opened::Warm, "{second:?}");
    let third = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &third);
    let (third, (exit, out), _) = tenure(&cycle, (&mut rig, &mut doubled), (3, &pointed), |_| {
        check(exercise)
    });
    assert_eq!(third.open, Opened::Warm, "{third:?}");
    // Both roads withhold this cycle's result: the pass instant of start 1, which `check` judges at the
    // latest interruption alone, and the point of start 2, which held no write. The reason is the first
    // one's, and the point's road states its member behind it.
    assert_eq!((exit, tagged(&out, "RESULT")), (1, None), "{out}");
    let report = cycle.report(3);
    assert_eq!(
        (result_of(&report), report["no_result"].as_str()),
        (
            &Value::Null,
            Some(
                "start 1 was armed with walk-done, and check judges a pass instant at the latest \
                 interruption alone"
            )
        ),
        "{report}"
    );
    assert_eq!(
        (
            report["interrupted"].as_u64(),
            report["point"]["word"].as_str(),
            &report["pass"]
        ),
        (Some(2), Some("invalidation-write"), &Value::Null),
        "the point's road spoke behind the refusal, and the pass's road judged no latest start: {report}"
    );
}

#[test]
fn a_check_behind_a_reuse_passes_a_cycle_that_was_killed_at_the_hold_of_a_pass_or_of_its_publish() {
    // The cycle's recovery runs `reuse` ahead of `check`: behind a pass instant's hold, which names no range,
    // the reuse tries each key once, and the check keeps its verdict and its figures behind that record.
    for instant in [Instant::WalkDone, Instant::PublishCommitted] {
        let cycle = Cycle::new();
        let (exercise, word) = (&cycle.exercise, instant.word());
        let (_, named, (reused, (exit, out))) = behind_a_cut(&cycle, (instant, true), || {
            let reused = reusing(exercise, own_euid(), commands::remote, &mut clock_us);
            (reused, check(exercise))
        });
        let result = tagged(&out, "RESULT").unwrap_or_else(|| panic!("{word}: {exit}, {out}"));
        assert_eq!(
            (reused, exit, result["ok"].as_bool()),
            (0, 0, Some(true)),
            "{word}: {out}"
        );
        let report = cycle.report(2);
        assert_eq!(
            (
                &report["pass"]["named"],
                &report["pass"]["loaded"],
                named.is_some()
            ),
            (&json!(named), &json!(named), true),
            "{word}: {report}"
        );
        assert_eq!(
            (report["missed_failing"].as_u64(), &report["no_result"]),
            (Some(0), &Value::Null),
            "{word}: no fill that the recovery owed missed: {report}"
        );
    }
}
