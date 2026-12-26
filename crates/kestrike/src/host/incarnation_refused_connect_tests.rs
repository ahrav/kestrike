//! What the caller's stop is handed behind a connect that ran and returned an attach error, read through
//! [`incarnate`]. Such a connect may have kept a controller that its partial attach left attached, and the
//! fencer released no disk: the custody says that the connect ran and refused ([`Held::Refused`]), the stop runs
//! once with it on an exit that parks and on one that does not, and no park follows a stop that failed for it.
//! The two controls hold the ends whose connect never ran to what they were: the transport alone ahead of a
//! park, and no stop behind an exit that does not park.
//!
//! Each case's connect counts the controllers it kept, one a call, and each case's stop notes the count that
//! stood when it ran: one where the stop ran behind such a connect, none where no connect ran.

use super::*;

/// The controllers a case's connect kept, and the count the caller's stop found when it ran.
#[derive(Default)]
struct Kept {
    controllers: Rc<Cell<u32>>,
    at_stop: Rc<Cell<Option<u32>>>,
}

impl Kept {
    /// A drive whose connect counts one kept controller a call, and whose stop notes the count it finds.
    /// With `refuses` the connect returns an attach error behind its count, as a partial attach does.
    fn drive(&self, refuses: bool) -> Drive<'static> {
        let (kept, counted) = (Rc::clone(&self.controllers), Rc::clone(&self.controllers));
        let at_stop = Rc::clone(&self.at_stop);
        Drive {
            refused: refuses.then_some(SpdkAttachError::Connect),
            connecting: Box::new(move || kept.set(kept.get() + 1)),
            stopping: Box::new(move || at_stop.set(Some(counted.get()))),
            ..Drive::plain()
        }
    }
}

/// A fresh acquisition whose connect kept a controller and returned an attach error retires behind its bump,
/// and its exit parks. The caller's stop runs once, ahead of the park, behind the connect, and is handed the
/// custody that says the connect ran and refused, so the stop knows that a controller is its to settle. The
/// process then parks until its stop request. Where the stop is handed the transport alone, it is told of no
/// controller, and a park follows a stop that proved the transport's device and nothing else.
#[test]
fn a_fresh_role_whose_connect_kept_a_controller_hands_its_stop_a_custody_that_says_so() {
    let (world, link, kept) = (World::fresh(), Link::default(), Kept::default());
    let ran = incarnation(&world, &link, kept.drive(true));
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(kept.controllers.get(), 1, "premise: the connect ran once");
    assert_eq!(ran.custody, Some(Handed::Refused));
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (
            &["told", "stop", "park", "park"][..],
            Stopped::Custody(Ok(())),
            Some(Exit::Stopped)
        ),
        "one stop, ahead of the park"
    );
    assert_eq!(
        kept.at_stop.get(),
        Some(1),
        "the stop ran behind the connect"
    );
}

/// A stop that fails for the custody of a refused connect is followed by no park: the incarnation ends on its
/// exit with the stop's error, no park period runs and no role is read behind the stop.
#[test]
fn a_stop_that_fails_for_the_custody_of_a_refused_connect_is_followed_by_no_park() {
    let (world, link, kept) = (World::fresh(), Link::default(), Kept::default());
    let drive = Drive {
        unproven: true,
        ..kept.drive(true)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(ran.custody, Some(Handed::Refused));
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Err(())), None),
        "no park behind the stop that failed"
    );
    assert!(
        ran.recorder.take().is_empty(),
        "no role read behind the stop"
    );
}

/// A restart whose connect kept a controller and returned an attach error holds ahead of its bump, and its
/// exit does not park. The caller's stop still runs, once, with the same custody: the stop alone can settle or
/// prove what the connect kept, so the result reads the stop's answer and not that nothing was to stop.
#[test]
fn a_restart_role_whose_connect_refused_runs_its_stop_once_with_the_same_custody() {
    let (world, link, kept) = (World::warm(false), Link::default(), Kept::default());
    let ran = incarnation(&world, &link, kept.drive(true));
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{:?}",
        ending.exit
    );
    assert_eq!(kept.controllers.get(), 1, "premise: the connect ran once");
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Ok(())), None),
        "one stop and no park"
    );
    assert_eq!(ran.custody, Some(Handed::Refused));
    assert_eq!(
        kept.at_stop.get(),
        Some(1),
        "the stop ran behind the connect"
    );
}

/// Control: a role that connects nothing and parks hands its transport alone, with no word of a refused
/// connect. A retired role runs no sequence, so its connect never runs, and the stop ahead of its park finds no
/// kept controller.
#[test]
fn control_a_role_that_connects_nothing_and_parks_hands_its_transport_alone() {
    let (world, link, kept) = (World::retired(), Link::default(), Kept::default());
    let ran = incarnation(&world, &link, kept.drive(true));
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(ending.exit, Exit::Retired);
    assert_eq!(
        (kept.controllers.get(), kept.at_stop.get()),
        (0, Some(0)),
        "premise: the connect never ran"
    );
    assert_eq!(ran.custody, Some(Handed::Transport));
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (
            &["told", "stop", "park", "park"][..],
            Stopped::Custody(Ok(())),
            Some(Exit::Stopped)
        )
    );
}

/// Control: an end whose connect never ran and whose exit does not park runs no stop, and its transport
/// returns in the result. The vetting step refuses a restart role's records ahead of the sequence, so the
/// incarnation ends on a fault with its connect uncalled.
#[test]
fn control_an_end_whose_connect_never_ran_and_does_not_park_runs_no_stop() {
    let (world, link, kept) = (World::warm(false), Link::default(), Kept::default());
    let drive = Drive {
        vet: Box::new(|_, _, _, _| Err("refused".to_owned())),
        ..kept.drive(true)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role's refused records end it");
    assert!(matches!(ending.exit, Exit::Fault(_)), "{:?}", ending.exit);
    assert_eq!(
        (kept.controllers.get(), kept.at_stop.get()),
        (0, None),
        "premise: neither the connect nor the stop ran"
    );
    assert_eq!(
        (&ran.events[..], ending.stopped, ran.custody),
        (&["told"][..], Stopped::Nothing(()), None)
    );
}
