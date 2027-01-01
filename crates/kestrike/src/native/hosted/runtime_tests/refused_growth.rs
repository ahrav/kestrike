//! Cases of a start whose allocator refuses behind the return of its native initialization. That initialization's bus probe has by then turned the network function's bus mastering on, so a start that ends there ends by a road that asks the function to show itself stopped, or parks: a refused allocation that ends the process is neither. Each case runs the environment's own initialization over scripted steps whose initialization writes its report under the capture, keeps the log in the slot of a start that keeps its native log, and refuses allocations from the scripted initialization's return to the return of the environment's stage. A refusal there loses text of the kept log and nothing else.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::runtime::{Failure, Observer, Stage, StageRefusal, StartError};
use super::{QUIET, config};
use crate::instrument::{refusals, refuse_behind, refuse_every, refuse_next};
use crate::native::bringup::{self, KeptLog};
use crate::native::bringup_tests::{Script, Steps, hosted_start_observed, process_latch};
use crate::native::env::EnvError;
use crate::native::env::init_tests::{captured_start, harness_waits};

/// The libtest IDs of the cases, under which a child process runs each body.
const ASKED: &str = "native::hosted::runtime_tests::refused_growth::a_start_refused_every_allocation_behind_its_initialization_s_return_ends_with_that_result_and_its_function_asked";
const EACH: &str = "native::hosted::runtime_tests::refused_growth::a_refusal_at_each_allocation_behind_the_initialization_s_return_loses_whole_lines_of_the_kept_log_and_nothing_else";

/// What the scripted initialization of a failed start returns.
const FAILED: i32 = -libc::EIO;

/// The scripted initialization's report as a kept log holds it, written out by hand: the bus's call of a driver, and the last line, which the report ends with no line feed and the kept log ends with one.
const CALLED: &str =
    "PCI_BUS: Probe PCI driver: net_ena (1d0f:ec20) device: 0000:1f:00.0 (socket 0)\n";
const LAST: &str = "EAL: a last line with no line feed\n";

/// The line a start under a hold of the native log has held where its initialization begins.
const AHEAD: &str = "EAL: ahead of the init\n";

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
        true => [AHEAD, CALLED, LAST].concat(),
        false => [CALLED, LAST].concat(),
    }
}

/// The environment's stage of a start that keeps its native log, as the native stages run it, over the scripted steps of [`captured_start`]: the log goes to `slot` whatever the initialization returned, and `refused` holds from the scripted initialization's return until the stage returns.
fn stage(slot: &KeptLog, hold: bool, rc: i32, refused: Refused) -> Result<(), EnvError> {
    let mut kept = String::new();
    let at_return = move || match refused {
        Refused::Nothing => {}
        Refused::Copy => refuse_next(),
        Refused::Behind(granted) => refuse_behind(granted),
    };
    // SAFETY: no other thread of the child writes a native log or changes the native log's settings while the hold installs its callback.
    let started = unsafe { captured_start(hold, rc, &mut kept, at_return) };
    slot.keep(kept);
    refuse_every(false);
    started
}

/// The observer of a case's start, which keeps what the start's release gave it as the environment's native log.
struct Released(Arc<Mutex<Option<Option<String>>>>);

impl Observer for Released {
    fn released(&mut self, native_log: Option<String>) {
        *self.0.lock().unwrap() = Some(native_log);
    }
}

/// A hosted start whose allocator refuses every allocation behind its native initialization's return ends with that initialization's result and with its function asked. In a child process of the case's own, the start runs over the scripted stages, whose environment stage runs the environment's own initialization over scripted steps: the scripted initialization writes a report of two lines under the capture, the second with no line feed, and fails, behind a probe that called a driver for a device the start is allowed. From that initialization's return to the return of the environment's stage the test allocator refuses every allocation of the process. The start returns its refusal at the environment's stage with the initialization's own result, behind a release that ran to its end; its stages were asked once to show the network function stopped; and its release gives, as the native log, the one line that stands in a lost log's place, since the capture's copy was refused. One arm runs with no hold of the native log, as a hosted start does, and one under a hold, with a line held ahead of the initialization.
///
/// The case rejects a start that allocates infallibly anywhere in that stretch: the capture's copy of its log, the held lines, the append of the report to the kept log, the address a failed initialization's log is read for, or the kept log's last line feed. Each meets the refusal, which ends the child with nothing asked. The control arm of each pair, with an allocator that refuses nothing, keeps the report whole, behind the held line under a hold, with a line feed added where the report ended with none.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_refused_every_allocation_behind_its_initialization_s_return_ends_with_that_result_and_its_function_asked()
 {
    crate::exact_child::run(ASKED, Duration::from_secs(120), || {
        harness_waits();
        let arms = [
            (false, Refused::Nothing),
            (false, Refused::Behind(0)),
            (true, Refused::Nothing),
            (true, Refused::Behind(0)),
        ];
        for (hold, refused) in arms {
            let arm = format!("hold {hold}, refused {refused:?}");
            let steps: Arc<Mutex<Option<Arc<Steps>>>> = Arc::default();
            let released = Arc::new(Mutex::new(None));
            let prepare = {
                let steps = Arc::clone(&steps);
                move |script: &Script| {
                    *steps.lock().unwrap() = Some(Arc::clone(&script.counted));
                    script.fail.set(Some(bringup::Stage::Environment));
                    // A start refused in its environment's stage holds no port of its function, so it returns only over a function that reads bus mastering off.
                    script.function.set(Some(QUIET));
                    script.initialization.replace(Some(Box::new(move |slot| {
                        let started = stage(slot, hold, FAILED, refused);
                        started.expect_err("the scripted initialization failed")
                    })));
                    Box::new(|_| {}) as Box<dyn FnMut(u64)>
                }
            };
            let observer = {
                let released = Arc::clone(&released);
                move || Box::new(Released(released)) as Box<dyn Observer>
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
            let kept = match refused {
                Refused::Nothing => whole(hold),
                _ => LOST.to_owned(),
            };
            let released = released.lock().unwrap().clone();
            assert_eq!(released, Some(Some(kept)), "{arm}: the kept log");
        }
    });
}

/// A refusal at each allocation behind the native initialization's return, in turn, loses lines of the kept log and nothing else. In a child process of the case's own, the environment's stage of a start that keeps its log runs over the scripted steps once for each count from zero on: the test allocator grants that many allocations from the scripted initialization's return and refuses every later one, until a run meets no refusal. The rows are a failed initialization and one that returned 0, each with no hold of the native log and under one.
///
/// Every run returns the initialization's own result, and its kept log holds lines of the whole log in their order, each with its line feed, or the one line of a lost log. Written out by hand: a run that is granted nothing keeps no line of the log, a failed start the line of a lost log in its place, which goes to its keeper with no copy, and a good start nothing, since its keeper gets a copy; a failed start that is granted its capture's copy and nothing else keeps the report's finished line, since its report is moved to the kept log and not copied; the run whose one refusal is the last allocation of the stretch, the growth for the last line feed, keeps every line but the unfinished last one; and the run that meets no refusal keeps the log whole.
///
/// The last rows refuse the capture's copy alone, in a failed start: the start's result is the initialization's own, and the kept log holds the line of a lost log, behind the held line under a hold.
///
/// The case rejects an infallible allocation at any place of the stretch, which ends the child at the count that refuses it; a refusal that changes the initialization's result, as a reading does that takes a log with no capture in it for the log of a failure ahead of the bus; a kept log whose last line stands with no line feed; and a copy of a failed start's report where a move serves.
#[test]
fn a_refusal_at_each_allocation_behind_the_initialization_s_return_loses_whole_lines_of_the_kept_log_and_nothing_else()
 {
    crate::exact_child::run(EACH, Duration::from_secs(120), || {
        harness_waits();
        for (hold, rc) in [(false, FAILED), (true, FAILED), (false, 0), (true, 0)] {
            let result = match rc {
                0 => Ok(()),
                rc => Err(EnvError::Init(rc)),
            };
            let whole = whole(hold);
            let unfinished = &whole[..whole.len() - LAST.len()];
            let mut last = None;
            let ended = (0..32).find(|granted| {
                let row = format!("hold {hold}, result {rc}, granted {granted}");
                let slot = KeptLog::default();
                let fired = refusals();
                let started = stage(&slot, hold, rc, Refused::Behind(*granted));
                let fired = refusals() - fired;
                assert_eq!(started, result, "{row}: the initialization's result");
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
        for (hold, kept) in [(false, LOST.to_owned()), (true, [AHEAD, LOST].concat())] {
            let slot = KeptLog::default();
            let fired = refusals();
            let started = stage(&slot, hold, FAILED, Refused::Copy);
            assert_eq!(refusals() - fired, 1, "hold {hold}: the copy was refused");
            let result = Err(EnvError::Init(FAILED));
            assert_eq!(started, result, "hold {hold}: the initialization's result");
            assert_eq!(slot.take(), Some(kept), "hold {hold}: the lost log's line");
        }
    });
}
