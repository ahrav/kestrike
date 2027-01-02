//! The cases of `capture` beside an owner over the store and device doubles.

use super::super::super::ordered::capturing;
use super::*;

/// The output of a `capture` that runs on a thread of its own, which another thread reads.
#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap().push(b'|');
        Ok(())
    }
}

impl Output {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// Runs `capture` until its clock gives no reading, which `until` decides by the output so far.
fn capture(exercise: &Exercise, until: impl Fn(&str) -> bool) -> (i32, String) {
    let out = Output::default();
    let begun = Reading::now();
    let read = out.clone();
    let mut clock = move || {
        let waits = begun.elapsed() < SPAN && !until(&read.text());
        waits.then(clock_us).flatten()
    };
    let timing: Timing<'_> = (&mut clock, &mut |pace| std::thread::sleep(pace));
    let exit = capturing(exercise, own_euid(), timing, &mut out.clone());
    (exit, out.text())
}

/// Runs `capture` beside a pass that goes by its instant, and ends it once the owner states that pass's checkpoint. The
/// next ask waits for the order's answer, since an ask that replaces an order takes it away.
fn capture_gone_by(client: &Client<'_>) -> (i32, String) {
    let (stood, gone) = (client.ask(None).ask, AtomicBool::new(false));
    std::thread::scope(|threads| {
        let held = threads.spawn(|| capture(client.exercise, |_| gone.load(Ordering::Acquire)));
        client.until("the order's answer", |record| record.ask > stood);
        client.asks_until("the pass's end", |pass| pass.published.is_some());
        gone.store(true, Ordering::Release);
        held.join().unwrap()
    })
}

/// A command that printed its instant on the line of the record, or ahead of the hold, leaves a controller that kills
/// at that line with no cycle; one that returned at its lines would end a step that the cell holds.
#[test]
fn capture_holds_the_pass_at_each_instant_and_prints_the_record_and_then_the_instant_alone() {
    let id = "storage::device::spdk::hardware_tests::gated::crash_tests::pass::ordered::capture_holds_the_pass_at_each_instant_and_prints_the_record_and_then_the_instant_alone";
    crate::exact_child::run(id, CHILD, || {
        for stage in Stage::HELD {
            let (cycle, given) = (Cycle::new(), given(stage));
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let armed = (1, &given, stage.on_lane());
            let (tenured, ()) = run(&cycle, (&mut rig, &mut Doubled::new()), armed, |client| {
                client.fill(&given);
                let (printed, released) = (AtomicBool::new(false), AtomicBool::new(false));
                let word = stage.word();
                let (exit, out, served) = std::thread::scope(|threads| {
                    let held = threads.spawn(|| {
                        capture(client.exercise, |out| {
                            printed.fetch_or(out.contains("\nINSTANT "), Ordering::Release);
                            released.load(Ordering::Acquire)
                        })
                    });
                    let record = client.until("the hold", |record| record.ask.is_none());
                    // An answer to an ask of this thread would replace the record that the command is to print.
                    while !printed.load(Ordering::Acquire) && !held.is_finished() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    let served = client.reads_whole(&mut client.remote());
                    let still = passing(&client.ask(None));
                    assert_eq!(still, passing(&record), "{word}: the pass moved on");
                    assert!(
                        !held.is_finished(),
                        "{word}: capture waits behind its lines"
                    );
                    released.store(true, Ordering::Release);
                    let (exit, out) = held.join().unwrap();
                    let expected = format!("\nHELD {}|\nINSTANT {word}\n|", line(&record));
                    assert_eq!(out, expected, "{word}");
                    (exit, out, served)
                });
                assert_eq!(exit, 0, "{out}");
                assert!(served > 0, "{word}: a read is served beside the hold");
            });
            stops_clean(&tenured);
        }
    });
}

/// An inline lane holds no Publish, so the ordered pass passes the armed instant by, as a stage of one unit passes
/// `unit-written`.
#[test]
fn capture_prints_no_hold_where_none_stands_and_refuses_a_start_that_arms_none() {
    for (ordinal, instant) in [
        (1, Some(Stage::PublishSubmitted)),
        (1, None),
        (2, Some(Stage::WalkDone)),
    ] {
        let given = instant.map_or_else(Given::default, given);
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let first = |client: &Client<'_>| {
            client.fill(&given);
            if ordinal == 2 {
                client.kill.store(true, Ordering::Release);
                return;
            }
            let (ended, expected) = match instant {
                Some(_) => (capture_gone_by(client), 1),
                None => (capture(client.exercise, |_| false), 2),
            };
            assert_eq!(ended, (expected, String::new()));
        };
        let armed = (1, &given, false);
        run(&cycle, (&mut rig, &mut doubled), armed, first);
        if ordinal == 2 {
            let fresh = shape().arena(TestPlatform::heap(4096));
            let mut rig = rebooted(&rig, &fresh);
            let behind = (2, &given, false);
            run(&cycle, (&mut rig, &mut doubled), behind, |client| {
                let refused = capture(client.exercise, |_| false);
                assert_eq!(refused, (2, String::new()), "a start behind an earlier one");
            });
        }
    }
}
