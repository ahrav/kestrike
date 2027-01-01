//! Cases of the word a start's polling thread gives its observer where the start is contained with its network function in reach and did not come up: what the word names, where it stands between the containment's notice and the thread's park, and that the thread parks whatever the observer does with it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::super::runtime::{Observer, Stage, StartError};
use super::{HELD_IN_REACH, PROMPT, QUIET, config};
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
