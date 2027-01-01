//! Cases of a start whose allocator refuses behind the return of its native initialization. That initialization's bus probe has by then turned the network function's bus mastering on, so a start that ends there ends by a road that asks the function to show itself stopped, or parks: a refused allocation that ends the process is neither. Each case runs the environment's own initialization over scripted steps whose initialization writes its report under the capture, keeps the log in the slot of a start that keeps its native log, and refuses allocations from the scripted initialization's return on: a hosted start's case until the stages have answered the start's asking, and the case of the environment's stage alone until that stage returns. A refusal in the environment's stage loses text of the kept log and nothing else, and one behind it changes nothing of a start's road to its asking.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::super::runtime::{Failure, Observer, Stage, StageRefusal, StartError};
use super::{HELD_IN_REACH, PROMPT, QUIET, config};
use crate::instrument::{allocations, refusals, refuse_behind, refuse_every, refuse_next};
use crate::native::bringup::{self, KeptLog};
use crate::native::bringup_tests::{
    Script, Steps, hosted_start_observed, process_latch, run_in_scratch,
};
use crate::native::env::init_tests::{captured_start, harness_waits};
use crate::native::env::{EnvError, Environment};
use crate::native::hosted_tests::LIVE;

/// The libtest IDs of the cases, under which a child process runs each body.
const ASKED: &str = "native::hosted::runtime_tests::refused_growth::a_start_refused_every_allocation_behind_its_initialization_s_return_ends_with_that_result_and_its_function_asked";
const EACH: &str = "native::hosted::runtime_tests::refused_growth::a_refusal_at_each_allocation_behind_the_initialization_s_return_loses_whole_lines_of_the_kept_log_and_nothing_else";
const PARKED: &str = "native::hosted::runtime_tests::refused_growth::a_start_refused_every_allocation_to_its_asking_s_return_whose_function_is_not_shown_stopped_is_contained_and_parks";
const RIGGING: &str = "native::hosted::runtime_tests::refused_growth::a_start_that_a_stage_refuses_behind_its_port_s_attach_reaches_its_port_s_stop_with_nothing_asked_of_the_allocator";
const UNREADY: &str = "native::hosted::runtime_tests::refused_growth::a_start_whose_environment_came_back_live_and_not_ready_is_asked_with_nothing_asked_of_the_allocator";

/// What the scripted initialization of a failed start returns.
const FAILED: i32 = -libc::EIO;

/// What the scripted initialization writes under the capture: the bus's call of a driver for the first device the start is allowed, and a last line that ends with no line feed.
const REPORT: &CStr = c"PCI_BUS: Probe PCI driver: net_ena (1d0f:ec20) device: 0000:1f:00.0 (socket 0)\nEAL: a last line with no line feed";

/// [`REPORT`] as a kept log holds it, written out by hand: the bus's call of a driver, and the last line, which the kept log ends with a line feed.
const CALLED: &str =
    "PCI_BUS: Probe PCI driver: net_ena (1d0f:ec20) device: 0000:1f:00.0 (socket 0)\n";
const LAST: &str = "EAL: a last line with no line feed\n";

/// The line a hold of the native log has buffered where the initialization begins, and the same line as a kept log holds it.
const AHEAD: &CStr = c"EAL: ahead of the init\n";
const AHEAD_KEPT: &str = "EAL: ahead of the init\n";

/// Held text that ends with no line feed, and the same text as a kept log holds it, ended.
const FRAGMENT: &CStr = c"EAL: held with no line feed";
const FRAGMENT_KEPT: &str = "EAL: held with no line feed\n";

/// The line that stands in the place of a native log whose copy the allocator refused, written out by hand.
const LOST: &str = "kestrike: the native log's copy was refused its memory: the log is lost\n";

/// What the test allocator refuses from the scripted initialization's return on, until the environment's stage returns.
#[derive(Debug, Clone, Copy)]
enum Refused {
    /// Nothing.
    Nothing,
    /// The next allocation of the start's own thread and no other: the capture's copy of its log.
    Copy,
    /// Every allocation of the process behind this many that it grants.
    Behind(usize),
}

/// The whole kept log of a start, written out by hand: the held line under a hold, and the report with its last line ended.
fn whole(hold: bool) -> String {
    match hold {
        true => [AHEAD_KEPT, CALLED, LAST].concat(),
        false => [CALLED, LAST].concat(),
    }
}

/// The log the environment of a good start holds, written out by hand: the report as it was written, its last line with no line feed, behind the held line under a hold.
fn written(hold: bool) -> String {
    let unended = LAST.trim_end_matches('\n');
    match hold {
        true => [AHEAD_KEPT, CALLED, unended].concat(),
        false => [CALLED, unended].concat(),
    }
}

/// The environment's stage of a start that keeps its native log, through the fill the native stages run ([`KeptLog::fill`]), over the scripted steps of [`captured_start`]: the log goes to `slot` whatever the initialization returned, and `refused` holds from the scripted initialization's return until the stage returns. The stage gives the refusal of a failed initialization, and the log that the environment of a good one holds.
fn stage(
    slot: &KeptLog,
    held: Option<&'static CStr>,
    report: &'static CStr,
    rc: i32,
    refused: Refused,
) -> Result<String, EnvError> {
    let started = filled(slot, held, report, rc, refused);
    refuse_every(false);
    started.map(|env| env.probe_log().to_owned())
}

/// The environment's stage of [`stage`] with its refusal left standing: `refused` holds from the scripted initialization's return on, through the stage's return, until the stage's caller lifts it.
fn filled(
    slot: &KeptLog,
    held: Option<&'static CStr>,
    report: &'static CStr,
    rc: i32,
    refused: Refused,
) -> Result<Environment, EnvError> {
    let at_return = move || match refused {
        Refused::Nothing => {}
        Refused::Copy => refuse_next(),
        Refused::Behind(granted) => refuse_behind(granted),
    };
    KeptLog::fill(Some(slot), |kept| {
        let kept = kept.expect("a start with a slot keeps its log");
        // SAFETY: no other thread of the child writes a native log or changes the native log's settings while the hold installs its callback.
        unsafe { captured_start(held, report, rc, kept, at_return) }
    })
}

/// The polling thread's count of allocation calls where its environment's stage returned, and where its asking answered.
type Calls = Arc<[AtomicUsize; 2]>;

/// What a case's start does on its polling thread where its environment's stage returned and where its asking returned. At each it keeps the thread's count of allocation calls in `calls`. At the asking's return it then reads whether the allocator still refuses there, by a growth that may fail, keeps the answer in `held`, and lifts the refusal.
fn lift_at_answer(script: &Script, held: &Arc<AtomicBool>, calls: &Calls) {
    let returned = Arc::clone(calls);
    script.at_exit.replace(Some(Box::new(move || {
        returned[0].store(allocations(), Ordering::SeqCst);
    })));
    let (held, calls) = (Arc::clone(held), Arc::clone(calls));
    script.at_answer.replace(Some(Box::new(move || {
        calls[1].store(allocations(), Ordering::SeqCst);
        let refused = Vec::<u8>::new().try_reserve_exact(1).is_err();
        refuse_every(false);
        held.store(refused, Ordering::SeqCst);
    })));
}

/// Asserts that the polling thread of `row`'s start asked the allocator for nothing from its environment stage's return to its asking's answer: its count of allocation calls, which counts a call whether or not it is granted, reads the same at both.
fn asked_nothing(calls: &Calls, row: &str) {
    let [returned, answered] = [&calls[0], &calls[1]].map(|count| count.load(Ordering::SeqCst));
    assert_ne!(
        returned, 0,
        "{row}: the premise: the environment's stage returned"
    );
    assert_eq!(
        answered, returned,
        "{row}: the polling thread's allocation calls from the stage's return to the asking's answer"
    );
}

/// The observer of a case's start, which keeps what the start's release gave it as the environment's native log, and whether the start called its place ahead of the arena's release.
struct Released(Arc<Mutex<Option<Option<String>>>>, Arc<AtomicBool>);

impl Observer for Released {
    fn ahead_of_arena_release(&mut self, _view: bool) {
        self.1.store(true, Ordering::SeqCst);
    }

    fn released(&mut self, native_log: Option<String>) {
        *self.0.lock().unwrap() = Some(native_log);
    }
}

/// A hosted start whose allocator refuses every allocation from its native initialization's return to the return of its asking ends with that initialization's result and with its function asked. In a child process of the case's own, the start runs over the scripted stages, whose environment stage runs the environment's own initialization over scripted steps: the scripted initialization writes a report of two lines under the capture, the second with no line feed, and fails, behind a probe that called a driver for a device the start is allowed. From that initialization's return on, through the return of the environment's stage, the release and the bring-up's return, until the stages have answered the start's asking to show its function stopped, the test allocator refuses every allocation of the process. The start returns its refusal at the environment's stage with the initialization's own result, behind a release that ran to its end; its stages were asked once to show the network function stopped, with the allocator still refusing where they answered; and its release gives, as the native log, the one line that stands in a lost log's place, since the capture's copy was refused. On every arm the polling thread's count of allocation calls reads the same where the environment's stage returned and where the stages answered: the release and the bring-up's return ask the allocator for nothing, granted or not. One arm runs with no hold of the native log, as a hosted start does, and one under a hold, with a line held ahead of the initialization.
///
/// The case rejects a start that allocates infallibly anywhere in that stretch. Ahead of the environment stage's return: the capture's copy of its log, the held lines, the append of the report to the kept log, the address a failed initialization's log is read for, or the kept log's last line feed. Behind it: a release whose list of stages grows at its first push, where the arena's release completes. Each meets the refusal, which ends the child with nothing asked. It rejects a reservation that is tried between the stage's return and the asking's answer and whose failure is ignored, as one at the arena's release, which the count reads. It also rejects a start that calls its observer's place ahead of the arena's release, which stands ahead of the asking and where the client program reads a directory. The control arm of each pair, with an allocator that refuses nothing, keeps the report whole, behind the held line under a hold, with a line feed added where the report ended with none.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_every_allocation_behind_its_initialization_s_return_ends_with_that_result_and_its_function_asked()
 {
    crate::exact_child::run(ASKED, Duration::from_secs(120), || {
        harness_waits();
        // Each arm: what the hold has buffered where the initialization begins, what is refused, and the kept log, written out by hand.
        let arms: [(Option<&'static CStr>, Refused, String); 5] = [
            (None, Refused::Nothing, whole(false)),
            (None, Refused::Behind(0), LOST.to_owned()),
            (Some(AHEAD), Refused::Nothing, whole(true)),
            (Some(AHEAD), Refused::Behind(0), LOST.to_owned()),
            (
                Some(FRAGMENT),
                Refused::Copy,
                [LOST, FRAGMENT_KEPT].concat(),
            ),
        ];
        for (held, refused, kept) in arms {
            let arm = format!("held {held:?}, refused {refused:?}");
            let steps: Arc<Mutex<Option<Arc<Steps>>>> = Arc::default();
            let released = Arc::new(Mutex::new(None));
            let stood = Arc::new(AtomicBool::new(false));
            let placed = Arc::new(AtomicBool::new(false));
            let calls = Calls::default();
            let prepare = {
                let (steps, stood) = (Arc::clone(&steps), Arc::clone(&stood));
                let calls = Arc::clone(&calls);
                move |script: &Script| {
                    *steps.lock().unwrap() = Some(Arc::clone(&script.counted));
                    script.fail.set(Some(bringup::Stage::Environment));
                    // A start refused in its environment's stage holds no port of its function, so it returns only over a function that reads bus mastering off.
                    script.function.set(Some(QUIET));
                    script.initialization.replace(Some(Box::new(move |slot| {
                        let started = filled(slot, held, REPORT, FAILED, refused);
                        started.expect_err("the scripted initialization failed")
                    })));
                    lift_at_answer(script, &stood, &calls);
                    Box::new(|_| {}) as Box<dyn FnMut(u64)>
                }
            };
            let observer = {
                let (released, placed) = (Arc::clone(&released), Arc::clone(&placed));
                move || Box::new(Released(released, placed)) as Box<dyn Observer>
            };
            let ended = hosted_start_observed(config(), process_latch(), prepare, observer).err();
            let Some(StartError::Stage(refusal)) = ended else {
                panic!("{arm}: the environment's stage refuses the start: {ended:?}");
            };
            let StageRefusal {
                stage,
                cause,
                release,
                ..
            } = *refusal;
            assert_eq!(stage, Stage::Dataplane(bringup::Stage::Environment));
            let result = bringup::StartError::Environment(EnvError::Init(FAILED));
            assert_eq!(
                cause,
                Failure::Dataplane(result),
                "{arm}: the initialization's result"
            );
            release.unwrap_or_else(|held| panic!("{arm}: the release ran to its end: {held:?}"));
            let steps = steps.lock().unwrap().clone();
            let steps = steps.expect("the start reached its stages");
            assert_eq!(steps.clears(), 1, "{arm}: the function is asked once");
            let refusing = matches!(refused, Refused::Behind(_));
            let stood = stood.load(Ordering::SeqCst);
            assert_eq!(stood, refusing, "{arm}: the refusal at the asking's return");
            asked_nothing(&calls, &arm);
            let placed = placed.load(Ordering::SeqCst);
            assert!(
                !placed,
                "{arm}: no call of the observer ahead of the asking"
            );
            let released = released.lock().unwrap().clone();
            assert_eq!(released, Some(Some(kept)), "{arm}: the kept log");
        }
    });
}

/// A refusal at each allocation behind the native initialization's return, in turn, loses lines of the kept log and nothing else. In a child process of the case's own, the environment's stage of a start that keeps its log runs over the scripted steps once for each count from zero on: the test allocator grants that many allocations from the scripted initialization's return and refuses every later one, until a run meets no refusal. The rows are a failed initialization and one that returned 0, each with no hold of the native log and under one.
///
/// Every run returns the initialization's own result, read from the initialization's code alone: a start whose initialization returned 0 is a live environment on every row, whatever was refused. Its kept log holds lines of the whole log in their order, each with its line feed, or the one line of a lost log. Written out by hand: a run that is granted nothing keeps no line of the log, a failed start the line of a lost log in its place, which goes to its keeper with no copy, and a good start nothing, since its keeper gets a copy; a failed start that is granted its capture's copy and nothing else keeps the report's finished line, since its report is moved to the kept log and not copied; the run whose one refusal is the last allocation of the stretch, the growth for the last line feed, keeps every line but the unfinished last one; and the run that meets no refusal keeps the log whole. A good start's environment holds its own log beside the keeper's: the report as it was written where the keeper's copy was the first allocation refused, and the line of a lost log where the capture's copy was.
///
/// The last rows refuse the capture's copy alone, in a failed start: the start's result is the initialization's own, and the kept log holds the line of a lost log first, on a line of its own, with the held text behind it, also where that text ends with no line feed. A capture that gives no byte beside a held line reads the same way, with nothing refused: the failure counts as probed, a good start's environment holds an empty log, and the held line stands in the keeper alone. A fill with no slot gives its initialization no keeper and returns its result.
///
/// The case rejects an infallible allocation at any place of the stretch, which ends the child at the count that refuses it; a refusal that changes the initialization's result, as a reading does that takes held text with no capture in it, or with the line of a lost one joined to its last line, for the log of a failure ahead of the bus; a kept log whose last line stands with no line feed; a copy of a failed start's report where a move serves; a fill that copies the log it keeps, which meets the refusal and ends the child; an environment that loses its own log with its keeper's copy, whose port's attach would then find no placement in it; a good start that is refused as a failed one where its capture and its keeper's copy are both refused; held text put into a good start's environment where its capture was empty; and a fill that gives a keeper to a start with no slot, which would keep the log such a start echoes.
#[test]
fn a_refusal_at_each_allocation_behind_the_initialization_s_return_loses_whole_lines_of_the_kept_log_and_nothing_else()
 {
    crate::exact_child::run(EACH, Duration::from_secs(120), || {
        harness_waits();
        for (hold, rc) in [(false, FAILED), (true, FAILED), (false, 0), (true, 0)] {
            let whole = whole(hold);
            let unfinished = &whole[..whole.len() - LAST.len()];
            let mut last = None;
            let ended = (0..32).find(|granted| {
                let row = format!("hold {hold}, result {rc}, granted {granted}");
                let slot = KeptLog::default();
                let fired = refusals();
                let held = hold.then_some(AHEAD);
                let started = stage(&slot, held, REPORT, rc, Refused::Behind(*granted));
                let fired = refusals() - fired;
                // The result is chosen by the initialization's code alone: a good start is a live environment on every row, whatever was refused.
                match rc {
                    // A good start's environment holds the line of a lost log where nothing was granted, and else the report as it was written, behind the held line where their join was granted.
                    0 => {
                        let log = started.as_ref().unwrap_or_else(|refused| {
                            panic!("{row}: a good start is refused: {refused:?}")
                        });
                        let shown = match *granted {
                            0 => log == LOST,
                            _ => *log == written(false) || *log == written(hold),
                        };
                        assert!(shown, "{row}: the environment's log: {log:?}");
                        let joined = fired > 0 || *log == written(hold);
                        assert!(joined, "{row}: no refusal, the environment's whole log");
                    }
                    rc => {
                        let result = Err(EnvError::Init(rc));
                        assert_eq!(started, result, "{row}: the initialization's result");
                    }
                }
                let kept = slot.take().unwrap_or_default();
                let mut lines = whole.split_inclusive('\n');
                let in_order = kept
                    .split_inclusive('\n')
                    .all(|line| lines.any(|whole| whole == line));
                assert!(
                    in_order || kept == LOST,
                    "{row}: lines of the whole log, each ended, or the line of a lost log: {kept:?}"
                );
                if *granted == 0 {
                    let told = if rc == 0 { "" } else { LOST };
                    assert_eq!(kept, told, "{row}: nothing granted, no line of the log");
                }
                if *granted == 1 && rc != 0 {
                    assert_eq!(kept, CALLED, "{row}: the report is moved, not copied");
                }
                if *granted == 1 && rc == 0 && !hold {
                    // The keeper's copy is the first allocation refused: the environment holds the report as it was written, and the keeper nothing.
                    assert_eq!(started, Ok(written(false)), "{row}: the environment's log");
                    assert_eq!(kept, "", "{row}: the keeper's copy was refused");
                }
                if fired == 0 {
                    assert_eq!(kept, whole, "{row}: no refusal, the whole log");
                } else {
                    last = Some((fired, kept));
                }
                fired == 0
            });
            assert!(
                ended.is_some(),
                "hold {hold}, result {rc}: a run met no refusal"
            );
            let last = last.expect("a run met a refusal");
            assert_eq!(
                last,
                (1, unfinished.to_owned()),
                "hold {hold}, result {rc}: the last line feed's growth refused"
            );
        }
        // The capture's copy alone is refused: the line of a lost log stands first, on a line of its own, and the held text follows it, whatever that text ends with. A good start's environment holds that line as its log.
        let copies: [(Option<&'static CStr>, i32, String); 5] = [
            (None, FAILED, LOST.to_owned()),
            (Some(AHEAD), FAILED, [LOST, AHEAD_KEPT].concat()),
            (Some(FRAGMENT), FAILED, [LOST, FRAGMENT_KEPT].concat()),
            (None, 0, LOST.to_owned()),
            (Some(AHEAD), 0, [LOST, AHEAD_KEPT].concat()),
        ];
        for (held, rc, kept) in copies {
            let slot = KeptLog::default();
            let fired = refusals();
            let started = stage(&slot, held, REPORT, rc, Refused::Copy);
            assert_eq!(refusals() - fired, 1, "held {held:?}: the copy was refused");
            let result = match rc {
                0 => Ok(LOST.to_owned()),
                rc => Err(EnvError::Init(rc)),
            };
            assert_eq!(
                started, result,
                "held {held:?}: the initialization's result"
            );
            assert_eq!(
                slot.take(),
                Some(kept),
                "held {held:?}: the lost log's line"
            );
        }
        // A capture that gives no byte beside held text shows nothing either: the failure reads as probed, a good start's environment holds an empty log, and the held line is kept by the keeper alone.
        for (rc, result) in [
            (FAILED, Err(EnvError::Init(FAILED))),
            (0, Ok(String::new())),
        ] {
            let slot = KeptLog::default();
            let started = stage(&slot, Some(AHEAD), c"", rc, Refused::Nothing);
            assert_eq!(started, result, "result {rc}: an empty capture");
            let kept = Some(AHEAD_KEPT.to_owned());
            assert_eq!(slot.take(), kept, "result {rc}: an empty capture");
        }
        // A start with no slot keeps no log: its initialization is given no keeper, so it echoes, and the fill returns what the initialization returned. The row's code says whether a keeper was given.
        let echoed = KeptLog::fill(None, |kept| Err(EnvError::Init(i32::from(kept.is_some()))));
        assert_eq!(
            echoed.map(drop),
            Err(EnvError::Init(0)),
            "a fill with no slot"
        );
    });
}

/// A hosted start whose allocator refuses every allocation from its native initialization's return to the return of its asking, and whose function is not shown stopped, is contained, and its polling thread parks. In a child process of the case's own, the start runs as the start of the case above with no hold, over the fixture's live function: its command register reads bus mastering on, and the start, refused at its environment's stage, holds no port that shows it to control the function. So the stages write nothing to the function and answer the asking with their refusal, under the allocator's refusal, which the case lifts where that answer returned. The start returns contained, naming the one stage it completed; its polling thread parks with the notice of a function in reach; the stages were asked once; the function's register reads as it stood; and the polling thread's count of allocation calls reads the same where the environment's stage returned and where the stages answered.
///
/// The case rejects an asking whose refusal takes memory of the allocator, as a message on the heap does: it meets the allocator's refusal, which ends the child with the function in reach and nothing parked.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_every_allocation_to_its_asking_s_return_whose_function_is_not_shown_stopped_is_contained_and_parks()
 {
    run_in_scratch(PARKED, Duration::from_secs(120), || {
        harness_waits();
        let steps: Arc<Mutex<Option<Arc<Steps>>>> = Arc::default();
        let held = Arc::new(AtomicBool::new(false));
        let calls = Calls::default();
        let (told, parked) = mpsc::channel();
        let prepare = {
            let (steps, held) = (Arc::clone(&steps), Arc::clone(&held));
            let calls = Arc::clone(&calls);
            move |script: &Script| {
                // The park's notice is written on the polling thread.
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                *steps.lock().unwrap() = Some(Arc::clone(&script.counted));
                script.fail.set(Some(bringup::Stage::Environment));
                script.initialization.replace(Some(Box::new(move |slot| {
                    let started = filled(slot, None, REPORT, FAILED, Refused::Behind(0));
                    started.expect_err("the scripted initialization failed")
                })));
                lift_at_answer(script, &held, &calls);
                Box::new(|_| {}) as Box<dyn FnMut(u64)>
            }
        };
        let ended = hosted_start_observed(config(), process_latch(), prepare, || Box::new(()));
        let held_stages = vec![bringup::Stage::Arena];
        assert_eq!(
            ended.err(),
            Some(StartError::Contained { held: held_stages }),
            "the start is contained behind the one stage it completed"
        );
        let notice = parked.recv_timeout(PROMPT);
        assert_eq!(notice, Ok(HELD_IN_REACH.to_owned()), "the thread parks");
        let steps = steps.lock().unwrap().clone();
        let steps = steps.expect("the start reached its stages");
        assert_eq!(steps.clears(), 1, "the function is asked once");
        let held = held.load(Ordering::SeqCst);
        assert!(held, "the refusal at the asking's return");
        asked_nothing(&calls, "a function that is not shown stopped");
        let left = steps.behind_asking();
        assert_eq!(left, Some(LIVE), "nothing is written to the function");
    });
}

/// A hosted start whose environment came back live and not ready, and whose function no port of it holds, asks its function and is held and contained with nothing asked of the allocator from the environment stage's return to its thread's entry into its containment. The environment's probe ran, so the function's bus mastering is on where the stage returns, and the release asks the claim's stop and then the function's reset at its port's stop stage, inside the bring-up's call, behind the reading that shows whether the start controls the function. In a child process of the case's own, the start runs over the made kernel and library on a host with no guest IOMMU, which refuse the hold of the first page the library takes inside the initialization: the scripted initialization returns 0 and the environment goes back live and not ready. No port of the start holds the function, whose register reads bus mastering off, through an access that takes no write: the stop is shown by that read, nothing resets the function, and the release is held at that stage. Where the environment's stage returns, the test allocator refuses every allocation of the process, and the polling thread's count of allocation calls is read; it is read again where the asking answered. The refusal stands on through the reset to the thread's entry into its containment, where a growth that may fail reads whether it still stands and the refusal is lifted. The start returns contained behind its arena, its thread parks with its notice, the function is asked once and reads as it stood, the refusal stood at the containment's entry, and the two counts are the same.
///
/// The case rejects a diagnostic that is formed on the heap between the stage's return and the answer, at the reading or at the stop of what the environment was allowed, which meets the refusal and ends the child; a refusal of the reset that is formed on the heap, as a text of why nothing resets the function is, which meets the refusal and ends the child with the function in reach and nothing parked; a reservation that is tried between the stage's return and the answer and whose failure is ignored, which the count reads; a release that takes the read of a quiet register for the stop of a function it cannot reset and goes on to the environment's finish, which returns a refusal where the case reads a containment; and a stop that writes the register of a function the start is not shown to control, also where it writes what the register reads, which fails at the access.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_environment_came_back_live_and_not_ready_is_asked_with_nothing_asked_of_the_allocator()
 {
    use crate::native::dma::DmaPolicy;
    use crate::native::pin_tests::Made;
    run_in_scratch(UNREADY, Duration::from_secs(120), || {
        harness_waits();
        let steps: Arc<Mutex<Option<Arc<Steps>>>> = Arc::default();
        let stood = Arc::new(AtomicBool::new(false));
        let calls = Calls::default();
        let (told, parked) = mpsc::channel();
        let mut made = Made::new();
        // The second hold the start asks for is the first page its library takes inside the initialization.
        made.refuse = Some((2, libc::ENOMEM));
        let prepare = {
            let (steps, stood) = (Arc::clone(&steps), Arc::clone(&stood));
            let calls = Arc::clone(&calls);
            move |script: &Script| {
                *steps.lock().unwrap() = Some(Arc::clone(&script.counted));
                script.physical.set(true);
                script.made.replace(Some(made));
                script.unheld.set(true);
                script.function.set(Some(QUIET));
                // The access the start claims to the register takes no write: a stop that wrote the register it was not shown to control would fail there.
                script.unwritable.set(true);
                // The park's notice is written on the polling thread.
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                let returned = Arc::clone(&calls);
                script.at_exit.replace(Some(Box::new(move || {
                    refuse_behind(0);
                    returned[0].store(allocations(), Ordering::SeqCst);
                })));
                script.at_answer.replace(Some(Box::new(move || {
                    calls[1].store(allocations(), Ordering::SeqCst);
                })));
                // The refusal stands through the reset the release asks behind the answer, to the thread's entry into its containment.
                crate::native::hosted::runtime::AT_CONTAINMENT.set(Some(Box::new(move || {
                    let refused = Vec::<u8>::new().try_reserve_exact(1).is_err();
                    refuse_every(false);
                    stood.store(refused, Ordering::SeqCst);
                })));
                Box::new(|_| {}) as Box<dyn FnMut(u64)>
            }
        };
        let mut admitting = config();
        admitting.dataplane.dma = DmaPolicy {
            allow_no_iommu: true,
        };
        let ended = hosted_start_observed(admitting, process_latch(), prepare, || Box::new(()));
        let held_stages = vec![bringup::Stage::Arena];
        assert_eq!(
            ended.err(),
            Some(StartError::Contained { held: held_stages }),
            "the start is contained behind the one stage it completed"
        );
        let notice = parked.recv_timeout(PROMPT);
        assert_eq!(notice, Ok(HELD_IN_REACH.to_owned()), "the thread parks");
        let steps = steps.lock().unwrap().clone();
        let steps = steps.expect("the start reached its stages");
        assert_eq!(steps.clears(), 1, "the function is asked once");
        assert_eq!(
            steps.behind_asking(),
            Some(QUIET),
            "nothing is written to the function"
        );
        assert!(
            stood.load(Ordering::SeqCst),
            "the refusal at the entry into the containment"
        );
        asked_nothing(&calls, "an environment that is live and not ready");
    });
}

/// A hosted start that a stage refuses behind its port's attach reaches its port's stop with nothing asked of the allocator. The port is attached where the first of those stages runs and started where the last one does, so the function can reach memory from the refusal to the stop. In a child process of the case's own, one start a row runs over the scripted stages, and the script fails one stage of the rig: the view, the header pool, the payload pool, the receive pool, the port's start and, behind a port that started, the stations. Where that stage refuses, the test allocator refuses every allocation of the process, and the polling thread's count of allocation calls is read; the count is read again where the scripted port's stop stage returns, ahead of the growth that reads whether the refusal still stands and of the refusal's lift. Each start ends with the refusal of its stage, behind a release that ran to its end; its function was not asked, since the port's own stop gave its proof; the refusal stood at the stop's return; and the two counts are the same.
///
/// The case rejects a rig that hands a refused stage's refusal back in a box, with the view and the pools it made: the box meets the allocator's refusal, which ends the child with the port attached, or started, and not stopped. It rejects a reservation that is tried between the refusal and the stop and whose failure is ignored, which the count reads. A port that holds no lease hands its refusal back by the same value and is no row here: its release has no proof of a stop to give.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_a_stage_refuses_behind_its_port_s_attach_reaches_its_port_s_stop_with_nothing_asked_of_the_allocator()
 {
    crate::exact_child::run(RIGGING, Duration::from_secs(120), || {
        harness_waits();
        let rows = [
            bringup::Stage::View,
            bringup::Stage::HeaderPool,
            bringup::Stage::PayloadPool,
            bringup::Stage::ReceivePool,
            bringup::Stage::PortStart,
            bringup::Stage::Stations,
        ];
        for refused in rows {
            let row = format!("{refused:?}");
            let steps: Arc<Mutex<Option<Arc<Steps>>>> = Arc::default();
            let stood = Arc::new(AtomicBool::new(false));
            let calls = Calls::default();
            let prepare = {
                let (steps, stood) = (Arc::clone(&steps), Arc::clone(&stood));
                let calls = Arc::clone(&calls);
                move |script: &Script| {
                    *steps.lock().unwrap() = Some(Arc::clone(&script.counted));
                    script.fail.set(Some(refused));
                    let at_refusal = Arc::clone(&calls);
                    script.at_refusal.replace(Some(Box::new(move || {
                        refuse_behind(0);
                        at_refusal[0].store(allocations(), Ordering::SeqCst);
                    })));
                    script.at_port_stop.replace(Some(Box::new(move || {
                        calls[1].store(allocations(), Ordering::SeqCst);
                        let refused = Vec::<u8>::new().try_reserve_exact(1).is_err();
                        refuse_every(false);
                        stood.store(refused, Ordering::SeqCst);
                    })));
                    Box::new(|_| {}) as Box<dyn FnMut(u64)>
                }
            };
            let ended = hosted_start_observed(config(), process_latch(), prepare, || Box::new(()));
            let ended = ended.err();
            let Some(StartError::Stage(refusal)) = ended else {
                panic!("{row}: the stage refuses the start: {ended:?}");
            };
            let StageRefusal { stage, release, .. } = *refusal;
            assert_eq!(
                stage,
                Stage::Dataplane(refused),
                "{row}: the stage that refused"
            );
            release.unwrap_or_else(|held| panic!("{row}: the release ran to its end: {held:?}"));
            let steps = steps.lock().unwrap().clone();
            let steps = steps.expect("the start reached its stages");
            assert_eq!(
                steps.clears(),
                0,
                "{row}: the port's own stop gave its proof"
            );
            assert!(
                stood.load(Ordering::SeqCst),
                "{row}: the refusal at the port's stop"
            );
            let [refused_at, stopped] =
                [&calls[0], &calls[1]].map(|count| count.load(Ordering::SeqCst));
            assert_ne!(refused_at, 0, "{row}: the premise: the stage refused");
            assert_eq!(
                stopped, refused_at,
                "{row}: the polling thread's allocation calls from the refusal to the port's stop"
            );
        }
    });
}
