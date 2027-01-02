//! The shell's supervisor over a shell with no polling thread and no bring-up: the cases ask a containment on threads of their own, so the order of the notice and of the given supervisor's entries is the case's to hold.
//!
//! Every wait of a case ends at [`PROMPT`], and a wait that reaches it fails the case with what it waited for.

use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use super::contained;
use super::handle::Shell;
use super::runtime::{StartError, Told};
use crate::native::bringup;
use crate::native::watchdog::Supervisor;
use crate::net::driver::Limits;
use crate::net::driver::table::Table;

const LIMITS: Limits = Limits {
    metadata_cap: 4,
    body_cap: 12,
};

/// The bound of each wait of a case.
const PROMPT: Duration = Duration::from_secs(30);

/// The supervisor a start was given, in a case's hands. Each entry reads the shell's word as a stop's wait reads it and notes what it took, in the order of the entries. A case marks the word's end first, so a read finds the notice or nothing and waits for neither.
struct Noting {
    shell: Arc<Shell>,
    found: Mutex<Vec<Option<Told>>>,
    entered: Condvar,
}

impl Supervisor for Noting {
    fn contain(&self) {
        // The note is the case's own work on the asking thread and stays out of that thread's count of allocations.
        crate::instrument::unmeasured(|| {
            let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
            found.push(self.shell.tell.told());
            self.entered.notify_all();
        });
    }
}

/// A second asker enters the supervisor the start was given behind the first asker's notice. The first asker is held in its send, behind its take of the list and ahead of the word's write, and a second asker then asks through the same supervisor on a thread of its own. Each entry of the given supervisor reads the word as a stop's wait does: the first entry takes the notice with the two stages, the second takes nothing, and no word stands behind both.
///
/// Where the first asker holds the list's lock at its send, the second asker waits at that lock, and the case opens the gate. Where that lock stands free there, the second asker passes it, and the case waits for its entry of the supervisor ahead of opening the gate. So the case rejects a containment that releases the list's lock ahead of its notice: the second asker's entry then finds no notice. It rejects a second asker that tells a notice of its own, which an entry or the last read finds, and an asker that allocates on its way to the supervisor, as one that copies the list does: each asker's thread counts its allocations across its call. It rejects a taker that posts twice inside its section, whose second post replaces the first ahead of every read: the word counts its publications under its own lock, and the count reads one.
#[test]
fn a_second_asker_enters_the_given_supervisor_behind_the_first_asker_s_notice() {
    let shell = Shell::new(Table::new(1, LIMITS), 1);
    let completed = [bringup::Stage::Arena, bringup::Stage::Environment];
    completed.iter().for_each(|stage| shell.acquired(*stage));
    drop(shell.tell.ending());
    let given = Arc::new(Noting {
        shell: Arc::clone(&shell),
        found: Mutex::default(),
        entered: Condvar::new(),
    });
    let supervisor = contained::over(&shell, given.clone());
    let ((stands, stood), (open, opened)) = (mpsc::channel(), mpsc::channel());
    // The gate: the sender tells the case that it stands ahead of the word's write and waits there for the case's opening. The case's end lets it go as well, so no asker stays held behind a failed assertion.
    let gate = move || {
        crate::instrument::unmeasured(|| {
            let _ = stands.send(());
            let timeout = Err(mpsc::RecvTimeoutError::Timeout);
            assert_ne!(
                opened.recv_timeout(PROMPT),
                timeout,
                "the case opens the gate"
            );
        });
    };
    *shell.tell.gate.lock().expect("the gate") = Some(Box::new(gate));
    // An asker on a thread of its own, which tells the allocations its thread counted across its call.
    let asker = |supervisor: Arc<dyn Supervisor>| {
        let (ends, ended) = mpsc::channel();
        let asking = thread::spawn(move || {
            let before = crate::instrument::allocations();
            supervisor.contain();
            let _ = ends.send(crate::instrument::allocations() - before);
        });
        (ended, asking)
    };
    let first = asker(Arc::clone(&supervisor));
    let stood = stood.recv_timeout(PROMPT);
    stood.expect("the first asker reaches its send");
    let barred = shell.list_locked();
    let second = asker(supervisor);
    if !barred {
        let found = given.found.lock().expect("the entries");
        let unentered = |found: &mut Vec<_>| found.is_empty();
        let waited = given.entered.wait_timeout_while(found, PROMPT, unentered);
        let timed_out = waited.expect("the entries").1.timed_out();
        assert!(
            !timed_out,
            "the second asker passes the list's free lock and enters the supervisor"
        );
    }
    open.send(()).expect("the first asker waits at the gate");
    let allocated = [first, second].map(|(ended, asking)| {
        let allocated = ended.recv_timeout(PROMPT);
        let allocated = allocated.expect("an asker returns behind the gate's opening");
        asking.join().expect("an asker's thread ends");
        allocated
    });
    let held = completed.to_vec();
    let notice = Some(Err(StartError::Contained { held }));
    let found = given.found.lock().expect("the entries");
    assert_eq!(
        found.first(),
        Some(&notice),
        "the supervisor the start was given was entered ahead of the notice"
    );
    assert_eq!(found[1..], [None], "a second entry alone, with no notice");
    assert_eq!(shell.tell.told(), None, "a second notice was told");
    assert_eq!(allocated, [0, 0], "an asker allocated on its way");
    assert_eq!(
        shell.tell.sent(),
        1,
        "the word was published more than once, or not at all"
    );
}
