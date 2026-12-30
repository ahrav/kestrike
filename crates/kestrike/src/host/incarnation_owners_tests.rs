//! Two owners in one process: each runs an incarnation over its own simulated device, on its own thread, under
//! its own [`StopWord`] and inside its own call of [`bounded`]. A serving turn hands its number to the case and
//! goes on once the case took it.

use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use super::*;
use crate::host::{PanicNote, StopWord, bounded};
use crate::net::serving::{Serving, only};

const MODULE: &str = "host::incarnation::tests::owners";
const WAIT: Duration = Duration::from_secs(60);
const DEADLINE: Duration = Duration::from_secs(300);

struct Sibling {
    word: Arc<StopWord>,
    turns: Receiver<u32>,
    thread: JoinHandle<(Option<Exit>, Option<PanicNote>)>,
}

/// The test receives turn `n` before `strikes == Some(n)` triggers the hook's panic.
fn sibling(name: &'static str, strikes: Option<u32>) -> Sibling {
    let word = Arc::new(StopWord::registered().expect("a free stop word"));
    let (turned, turns) = sync_channel(0);
    let handed = Arc::clone(&word);
    // The fixtures take a thread whose name holds `::` for a case's own.
    let named = std::thread::Builder::new().name(format!("{MODULE}::{name}"));
    let body = move || {
        let (exit, note) = bounded(name, || {
            let mut turn = 0;
            let hooked = move |_: Open| -> Option<Exit> {
                turn += 1;
                let _ = turned.send(turn);
                assert!(strikes != Some(turn), "planted in {name}");
                None
            };
            let drive = Drive {
                word: Some(handed.flag()),
                hooked: Some(Box::new(hooked)),
                ..Drive::plain()
            };
            let ran = incarnation(&World::warm(false), &Link::default(), drive);
            ran.ending.map(|ending| ending.exit)
        });
        (exit.flatten(), note)
    };
    let thread = named.spawn(body).expect("the owner's thread");
    Sibling {
        word,
        turns,
        thread,
    }
}

impl Sibling {
    fn turn(&self) -> u32 {
        self.turns.recv_timeout(WAIT).expect("a serving turn")
    }

    /// `ended` drains the rendezvous channel before joining so a pending turn cannot block the owner. It
    /// returns the count of drained turns, the exit and the note.
    fn ended(self) -> (u32, Option<Exit>, Option<PanicNote>) {
        let mut further = 0;
        loop {
            match self.turns.recv_timeout(WAIT) {
                Ok(_) => further += 1,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("the owner neither turned nor ended"),
            }
        }
        let (exit, note) = self.thread.join().expect("the owner's thread");
        (further, exit, note)
    }
}

/// Setting the first owner's `StopWord` stops that owner after at most one further turn. The sibling serves
/// turns 2 through 9 with its `StopWord` unset.
#[test]
fn one_owner_s_stop_leaves_its_sibling_serving() {
    let id = format!("{MODULE}::one_owner_s_stop_leaves_its_sibling_serving");
    crate::exact_child::run(&id, DEADLINE, || {
        let (first, second) = (sibling("owner.0", None), sibling("owner.1", None));
        let served = (first.turn(), second.turn());
        first.word.flag().store(true, Ordering::Release);
        let stopped = first.ended();
        let beside: Vec<u32> = (0..8).map(|_| second.turn()).collect();
        let unset = !second.word.flag().load(Ordering::Acquire);
        second.word.flag().store(true, Ordering::Release);
        let last = second.ended();
        assert_eq!(served, (1, 1), "premise: both owners serve");
        assert!(stopped.0 <= 1, "{stopped:?}");
        assert_eq!((stopped.1, stopped.2), (Some(Exit::Stopped), None));
        assert_eq!(beside, [2, 3, 4, 5, 6, 7, 8, 9]);
        assert!(unset, "the sibling's word");
        assert_eq!((last.1, last.2), (Some(Exit::Stopped), None));
    });
}

/// A SIGTERM that the sending thread blocks reaches the close handler on another thread and ends both owners
/// stopped.
#[test]
fn a_sigterm_stops_every_registered_owner() {
    let id = format!("{MODULE}::a_sigterm_stops_every_registered_owner");
    crate::exact_child::run(&id, DEADLINE, || {
        let serving = Serving::installed();
        let (first, second) = (sibling("owner.0", None), sibling("owner.1", None));
        let served = (first.turn(), second.turn());
        let unset = !first.word.flag().load(Ordering::Acquire);
        let term = only(libc::SIGTERM);
        // SAFETY: `term` is an initialized set, a null old mask is valid, and the signal's action is the close
        // handler `serving` installed.
        let sent = unsafe {
            libc::pthread_sigmask(libc::SIG_BLOCK, &term, std::ptr::null_mut()) == 0
                && libc::kill(libc::getpid(), libc::SIGTERM) == 0
        };
        let (first, second) = (first.ended(), second.ended());
        let requested = Serving::requested();
        drop(serving);
        assert_eq!(served, (1, 1), "premise: both owners serve");
        assert!(
            unset && sent && requested,
            "premise: the signal set the request"
        );
        assert_eq!((first.1, first.2), (Some(Exit::Stopped), None));
        assert_eq!((second.1, second.2), (Some(Exit::Stopped), None));
    });
}

/// The owner's `PanicNote` records its name and the panic's location and message when its hook panics on turn
/// 2. The sibling serves turns 2 through 5 and ends with no note.
#[test]
fn a_panic_in_one_owner_is_noted_under_its_name_and_its_sibling_s_note_is_empty() {
    let id = format!(
        "{MODULE}::a_panic_in_one_owner_is_noted_under_its_name_and_its_sibling_s_note_is_empty"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let (first, second) = (sibling("owner.0", Some(2)), sibling("owner.1", None));
        let served = (first.turn(), second.turn());
        let struck = first.ended();
        let beside: Vec<u32> = (0..4).map(|_| second.turn()).collect();
        second.word.flag().store(true, Ordering::Release);
        let last = second.ended();
        assert_eq!(served, (1, 1), "premise: both owners serve");
        let note = struck.2.expect("the struck owner's note");
        assert_eq!(note.owner, "owner.0");
        assert!(
            note.text.contains(file!()) && note.text.contains("planted in owner.0"),
            "{note:?}"
        );
        assert_eq!(beside, [2, 3, 4, 5]);
        assert_eq!((last.1, last.2), (Some(Exit::Stopped), None));
    });
}
