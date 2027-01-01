//! Cases of the word a start's polling thread gives its observer where the start is contained with its network function in reach and did not come up: what the word names, where it stands between the containment's notice and the thread's park, and that the thread parks whatever the observer does with it.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use super::super::runtime::{AT_CONTAINMENT, Observer, Plant as TurnPlant, Stage, StartError};
use super::super::{Free, Probe, Seen};
use super::contained::{ended, on_the_notice};
use super::{HELD_IN_REACH, PROMPT, QUIET, Scripted, config, stop_returned};
use crate::native::bringup::{self, ReleaseStage};
use crate::native::bringup_tests::{
    Plant, Script, hosted_start_observed, process_latch, run_in_scratch,
};
use crate::native::ena::PortError;
use crate::native::hosted_tests::{LIVE, reaches};

/// The libtest ID of the case, under which a child process runs its body.
const TOLD: &str = "native::hosted::runtime_tests::observer_told::a_start_contained_where_it_did_not_come_up_tells_its_observer_behind_the_notice_and_parks_whatever_the_observer_does";

/// What the case's observer was told: the stage that refused, the stage held, the stages whose times it was given, and whether the start's call had returned by then.
type Word = (Stage, Option<ReleaseStage>, Vec<bringup::Stage>, bool);

/// An observer that sends the word of a contained start to its case and then, where the case has it unwind, panics.
struct Told {
    word: mpsc::Sender<Word>,
    /// Set by the case where its start's call has returned.
    returned: Arc<AtomicBool>,
    unwinds: bool,
}

impl Observer for Told {
    fn contained(
        &mut self,
        failed: Stage,
        held: Option<ReleaseStage>,
        times: &[(bringup::Stage, u64)],
    ) {
        // The start's call returns on the containment's notice alone, so a word that stands behind the notice finds it returned inside the cases' deadline.
        let returned = reaches(|| self.returned.load(Ordering::SeqCst));
        let completed = times.iter().map(|(stage, _)| *stage).collect();
        let _ = self.word.send((failed, held, completed, returned));
        assert!(!self.unwinds, "the case's observer unwinds");
    }
}

/// A start that is contained where it did not come up tells its observer, once, the stage that refused it, the stage its release is held at and the time of each stage that completed, behind the containment's notice and ahead of its polling thread's park; and the thread parks whatever the observer does. Three starts run over the scripted stages and the fixture's live function, which no port of the start holds, so its register reads bus mastering on and the function is not shown stopped. One is refused at its environment's stage: its release ran to its end, so the word names no stage as held and the one stage that completed. One is refused at its port's attach: its release is held at the port's stop, where the asking stands, and the word names that stage and the four that completed. The third is the first again under an observer that unwinds behind its word. Each start returns contained, its observer's word finds the start's call returned, and the polling thread parks with the notice of a function in reach, behind the word. A fourth start is the control: the same refusal at the environment's stage over a function that reads bus mastering off returns its refusal, and its observer is told nothing.
///
/// The case rejects a polling thread that tells its observer ahead of the containment's notice, whose word would wait on the start's call for the whole deadline and find it unreturned; one that names the release as held where it ran to its end, or names no stage where it is held; one that tells the observer of a start that returns its refusal; and one whose frames an observer's unwind leaves, which would drop the port and the arena with the function in reach and never park.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_contained_where_it_did_not_come_up_tells_its_observer_behind_the_notice_and_parks_whatever_the_observer_does()
 {
    use bringup::Stage::{Arena, CallerAttach, Environment, PortAttach, Registration};
    run_in_scratch(TOLD, Duration::from_secs(120), || {
        let identity = Plant::Attach(PortError::Identity);
        let attached = vec![Arena, Environment, Registration, CallerAttach];
        // Each start: the stage that refuses it and what the script plants, the register its function reads, whether its observer unwinds, and the word its observer is told, `None` for a start that returns its refusal.
        let rows = [
            (
                "a failed initialization",
                (Environment, None),
                LIVE,
                false,
                Some((Stage::Dataplane(Environment), None, vec![Arena])),
            ),
            (
                "a refused attach",
                (PortAttach, Some(identity)),
                LIVE,
                false,
                Some((
                    Stage::Dataplane(PortAttach),
                    Some(ReleaseStage::PortStop),
                    attached,
                )),
            ),
            (
                "an observer that unwinds",
                (Environment, None),
                LIVE,
                true,
                Some((Stage::Dataplane(Environment), None, vec![Arena])),
            ),
            (
                "a function that reads stopped",
                (Environment, None),
                QUIET,
                false,
                None,
            ),
        ];
        for (row, (fail, plant), function, unwinds, told) in rows {
            let (word, heard) = mpsc::channel();
            let (noticed, parked) = mpsc::channel();
            let returned = Arc::new(AtomicBool::new(false));
            let prepare = move |script: &Script| {
                // The park's notice is written on the polling thread.
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = noticed.send(why.to_owned());
                })));
                script.fail.set(Some(fail));
                script.plant.set(plant);
                script.unheld.set(true);
                script.function.set(Some(function));
                Box::new(|_| {}) as Box<dyn FnMut(u64)>
            };
            let observer = Told {
                word,
                returned: Arc::clone(&returned),
                unwinds,
            };
            let ended = hosted_start_observed(config(), process_latch(), prepare, move || {
                Box::new(observer)
            });
            returned.store(true, Ordering::SeqCst);
            let Some((failed, held, completed)) = told else {
                let refused = matches!(ended, Err(StartError::Stage(_)));
                assert!(refused, "{row}: the start returns its refusal");
                let untold = heard.recv_timeout(Duration::from_millis(200));
                assert!(untold.is_err(), "{row}: the observer is told nothing");
                continue;
            };
            let contained = StartError::Contained {
                held: completed.clone(),
            };
            assert_eq!(ended.err(), Some(contained), "{row}: the start's answer");
            let heard_word = heard.recv_timeout(PROMPT);
            let word = (failed, held, completed, true);
            assert_eq!(heard_word, Ok(word), "{row}: the observer's word");
            let notice = parked.recv_timeout(PROMPT);
            let in_reach = Ok(HELD_IN_REACH.to_owned());
            assert_eq!(notice, in_reach, "{row}: the thread parks behind the word");
            let again = heard.recv_timeout(Duration::from_millis(200));
            assert!(again.is_err(), "{row}: the observer is told once");
        }
    });
}

/// A count of `pages` free pages of 2 MiB and none of 1 GiB.
fn free(pages: u64) -> Option<Free> {
    Some(Free::from([(2048, pages), (1_048_576, 0)]))
}

/// A start that came up in its polling thread's eyes and whose first turn unwinds, with a starter that reads no count, reads its second count behind its port's stop: the client program's own observer stands over the scripted stages, the turn's unwind contains the runtime, and the release behind it runs to its end. The case is the start's starter and reads no second count, as a starter does that has not read the start's success where the turn unwinds. Each read of a count is recorded with whether the containment had been entered and whether the scripted port's stop had run by then.
///
/// The case rejects a runtime that tells its observer that the release begins ahead of the port's stop for a start that came up: the observer then reads the second count between the containment and that stop, where the production reader asks the allocator and a refused allocation ends the process with the function in reach.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_that_came_up_and_whose_first_turn_unwinds_reads_its_second_count_behind_its_port_s_stop()
{
    let scene = Scripted::new();
    let config = config();
    let (contained, stopped) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let on_polling_thread = {
        let contained = Arc::clone(&contained);
        move || {
            AT_CONTAINMENT.set(Some(Box::new(move || {
                contained.store(true, Ordering::SeqCst);
            })));
        }
    };
    let first_turn = Some(TurnPlant::TurnPanics);
    let scripted = scene.scripted(&config, None, first_turn, on_polling_thread);
    let prepare = {
        let stopped = Arc::clone(&stopped);
        move |script: &Script| {
            script.at_port_stop.replace(Some(Box::new(move || {
                stopped.store(true, Ordering::SeqCst);
            })));
            scripted(script)
        }
    };
    let reads = Arc::new(Mutex::new(Vec::new()));
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let observer = {
        let (reads, seen) = (Arc::clone(&reads), Arc::clone(&seen));
        move || -> Box<dyn Observer> {
            let read = move || {
                let at = (
                    contained.load(Ordering::SeqCst),
                    stopped.load(Ordering::SeqCst),
                );
                reads.lock().unwrap().push(at);
                free(6)
            };
            Box::new(Probe {
                began: Instant::now(),
                counts: Arc::new(Mutex::new(read)),
                seen,
                aside: None,
            })
        }
    };
    let started = hosted_start_observed(config, scene.latch, prepare, observer);
    // The start's call reads the word that stands where it wakes: the start's success, or the containment that the turn's unwind told behind it. A runtime it holds is stopped on a thread of its own, ahead of the assertions, since a contained runtime that drops in a failed assertion's unwind parks this thread.
    let stop = started.ok().map(|runtime| {
        let runtime = ManuallyDrop::new(runtime);
        let stopper = std::thread::spawn(move || ManuallyDrop::into_inner(runtime).stop());
        stop_returned(&scene.gate, stopper)
    });
    ended(&scene);
    let reads = reads.lock().unwrap().clone();
    let ahead: Vec<_> = (reads.iter().copied())
        .filter(|(entered, stopped)| *entered && !*stopped)
        .collect();
    assert_eq!(
        ahead,
        [],
        "the reads of a count between the containment and the port's stop"
    );
    assert_eq!(
        reads.get(..3),
        Some(&[(false, false), (false, false), (true, true)][..]),
        "the counts behind the arena's and the environment's stage, then the second count behind the port's stop"
    );
    if let Some(report) = stop {
        let on_the_notice = on_the_notice();
        assert_eq!(report, on_the_notice, "a stop of the start");
    }
    let second = seen.lock().unwrap().second.clone();
    assert_eq!(second, Some(free(6)), "the second count the start keeps");
}
