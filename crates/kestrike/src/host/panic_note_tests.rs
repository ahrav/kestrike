use std::time::Duration;

use super::{adopt, bounded, mark, owner, strike};
use crate::storage::contain;

const MODULE: &str = "host::panic_note::tests";
const DEADLINE: Duration = Duration::from_secs(120);

fn quiet<T: Send>(body: impl FnOnce() -> T + Send) -> T {
    #[expect(
        clippy::disallowed_methods,
        reason = "the case holds a thread's panic to the owner that the thread carries"
    )]
    std::thread::scope(|scope| scope.spawn(body).join().expect("the thread ends whole"))
}

#[test]
fn a_panic_counts_against_the_owner_its_thread_carries_and_against_no_other() {
    let id = format!(
        "{MODULE}::a_panic_counts_against_the_owner_its_thread_carries_and_against_no_other"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let (own, beside) = (mark(0), mark(1));
        quiet(|| {
            adopt(Some(0));
            let carried = owner();
            let started = quiet(move || {
                adopt(carried);
                (
                    owner(),
                    contain(|| panic!("planted on a thread that owner 0 started")).is_err(),
                )
            });
            assert_eq!(started, (Some(0), true));
        });
        assert!(
            own.struck(),
            "the panic of its thread counts against owner 0"
        );
        assert!(!beside.struck(), "and against no neighbour");
        assert_eq!(owner(), None, "the case's own thread carries no owner");
        let (own, beside) = (mark(0), mark(1));
        assert!(!own.struck() && !beside.struck(), "a new mark starts even");
    });
}

#[test]
fn a_panic_on_a_thread_of_no_owner_counts_against_every_owner() {
    let id = format!("{MODULE}::a_panic_on_a_thread_of_no_owner_counts_against_every_owner");
    crate::exact_child::run(&id, DEADLINE, || {
        let marks = [mark(0), mark(1), mark(7)];
        assert!(quiet(
            || contain(|| panic!("planted on the loop's thread")).is_err()
        ));
        assert!(
            marks.iter().all(|mark| mark.struck()),
            "each owner's tenure met it"
        );
        let marks = [mark(0), mark(1)];
        quiet(|| {
            adopt(Some(super::OWNERS));
            assert!(contain(|| panic!("planted under an index past the last owner")).is_err());
        });
        assert!(
            marks.iter().all(|mark| mark.struck()),
            "an index that names no owner of the process counts for all"
        );
    });
}

#[test]
fn a_strike_counts_against_its_owner_alone_and_a_note_stays_with_its_own_call() {
    let id = format!(
        "{MODULE}::a_strike_counts_against_its_owner_alone_and_a_note_stays_with_its_own_call"
    );
    crate::exact_child::run(&id, DEADLINE, || {
        let (own, beside) = (mark(3), mark(4));
        strike(3);
        assert!(own.struck() && !beside.struck());
        let (own, beside) = (mark(3), mark(4));
        adopt(Some(4));
        let (returned, note) = bounded("owner.4", || panic!("planted in the tenure"));
        assert_eq!(returned, None::<()>);
        assert_eq!(note.map(|note| note.owner).as_deref(), Some("owner.4"));
        assert!(!own.struck() && beside.struck());
        adopt(None);
    });
}
