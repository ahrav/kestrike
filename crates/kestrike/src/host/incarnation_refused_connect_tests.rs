//! What the caller's stop is handed behind a connect that ran and returned an attach error, read through
//! [`incarnate`]. Such a connect may have kept a controller that its partial attach left attached, and the
//! fencer released no disk: the custody says that the connect ran and refused ([`Held::Refused`]), the stop runs
//! once with it on an exit that parks and on one that does not, and no park follows a stop that failed for it.
//! The two controls hold the ends whose connect never ran: the transport alone ahead of a park, and no stop
//! behind an exit that does not park. One more case holds the end of a connect closure that unwound and
//! returned nothing, which is released as a connect that never ran is: no stop, no park, and the transport in
//! the result, for a restart role, for a fresh role and behind a standby's takeover's write.
//!
//! Each case's connect counts the controllers it kept, one a call: one where the connect ran, none where it
//! never ran.

use super::standby::{nominated, witness_of};
use super::*;
use crate::host::Inbound;

/// A drive whose connect counts one kept controller a call in `kept` and returns an attach error behind its
/// count, as a partial attach does.
fn keeping(kept: &Rc<Cell<u32>>) -> Drive<'static> {
    let kept = Rc::clone(kept);
    Drive {
        refused: Some(SpdkAttachError::Connect),
        connecting: Box::new(move || kept.set(kept.get() + 1)),
        ..Drive::plain()
    }
}

/// [`keeping`], with a connect that also leaves in `attempts` the attempts of the shard record the store holds
/// as it runs: 1 where the bump's write stands in the store when the connect runs, 0 where the connect runs
/// ahead of the bump. The hook looks at the store's current item and issues no store request, so it takes no
/// scheduled arm, applies no held write and adds nothing to the recorder.
fn keeping_at(
    kept: &Rc<Cell<u32>>,
    store: &Shared,
    attempts: &Rc<Cell<Option<u32>>>,
) -> Drive<'static> {
    let (store, attempts) = (store.clone(), Rc::clone(attempts));
    let base = keeping(kept);
    let mut counting = base.connecting;
    Drive {
        connecting: Box::new(move || {
            counting();
            let (_, record) = crate::storage::store_tests::stored(&store);
            attempts.set(Some(record.attempts));
        }),
        ..base
    }
}

/// A stop hook that leaves in the returned cell whether a parked status stood in `link`'s cell as the stop
/// ran. It looks at the cell as the agent's side would and takes nothing out of it, so it shows the cell at
/// that moment alone.
fn parked_at_the_stop(link: &Link) -> (Rc<Cell<Option<bool>>>, Box<dyn FnMut()>) {
    let (parked, cell) = (Rc::new(Cell::new(None)), link.status.clone());
    let seen = Rc::clone(&parked);
    let hook = move || {
        let status = *cell.hold();
        seen.set(Some(
            status.is_some_and(|status| status.phase == Phase::Parked),
        ));
    };
    (parked, Box::new(hook))
}

/// `base` with a connect that counts one kept controller a call in `kept` and unwinds behind its count, so the
/// closure returns neither a driver nor an attach error.
fn unwinding<'d>(kept: &Rc<Cell<u32>>, base: Drive<'d>) -> Drive<'d> {
    let kept = Rc::clone(kept);
    Drive {
        connecting: Box::new(move || {
            kept.set(kept.get() + 1);
            std::panic::resume_unwind(Box::new("the connect unwound"));
        }),
        ..base
    }
}

/// Holds `asked`, the store requests ahead of a stop, to the six that the fresh fixture of these cases issues up
/// to its bump, each by its kind and its key: the role read and the sequence's first step each read the
/// volume's record and the shard's, the sequence enrolls its host in the volume's record, and the bump writes
/// the shard's. The six are this fixture's, of its shard record at `E = 0` and its volume record, and they state
/// no rule of a fresh role. The list ends at the bump's write where no request stands between the
/// refused connect and the stop, since the connect makes no store request; that the connect runs behind the
/// bump is held by the attempts its hook finds in the store ([`keeping_at`]). A list with one write more, or with a read
/// behind the bump, fails here.
fn asked_up_to_the_bump(asked: &[Request]) {
    let volume = Some(Key::Volume(fresh_tests::volume_record().volume));
    let shard = Some(Key::Shard(shard()));
    let keyed = |request: &Request| match request {
        Request::Read(key) => ("read", Some(*key)),
        Request::Write(key, _) => ("write", Some(*key)),
        Request::Device(command) => (*command, None),
    };
    let asked: Vec<_> = asked.iter().map(keyed).collect();
    let reads = [("read", volume), ("read", shard)];
    let writes = [("write", volume), ("write", shard)];
    assert_eq!(
        asked,
        [reads, reads, writes].concat(),
        "the store requests ahead of the stop end at the bump's write"
    );
}

/// A fresh acquisition whose connect kept a controller and returned an attach error retires behind its bump,
/// and its exit parks. The caller's stop runs once, ahead of the park, and is handed the custody that says the
/// connect ran and refused, so the stop knows that a controller is its to settle. The process then parks until
/// its stop request. Where the stop is handed the transport alone, it is not told that a connect ran and may
/// have kept a controller.
#[test]
fn a_fresh_role_whose_connect_kept_a_controller_hands_its_stop_a_custody_that_says_so() {
    let (world, link, kept) = (World::fresh(), Link::default(), Rc::default());
    let bumped = Rc::new(Cell::new(None));
    let (parked, stopping) = parked_at_the_stop(&link);
    let drive = Drive {
        stopping,
        ..keeping_at(&kept, &world.store, &bumped)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(kept.get(), 1, "premise: the connect ran once");
    assert_eq!(
        bumped.get(),
        Some(1),
        "a fresh role connects behind its bump: the connect read the record at one attempt"
    );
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
        parked.get(),
        Some(false),
        "no parked status stood in the cell as the stop ran"
    );
    asked_up_to_the_bump(&ran.before_stop);
}

/// A stop that fails for the custody of a refused connect is followed by no park: the incarnation ends on its
/// exit with the stop's error, no park period runs and no role is read behind the stop or between the refused
/// connect and the stop.
#[test]
fn a_stop_that_fails_for_the_custody_of_a_refused_connect_is_followed_by_no_park() {
    let (world, link, kept) = (World::fresh(), Link::default(), Rc::default());
    let bumped = Rc::new(Cell::new(None));
    let (parked, stopping) = parked_at_the_stop(&link);
    let drive = Drive {
        unproven: true,
        stopping,
        ..keeping_at(&kept, &world.store, &bumped)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert!(matches!(ending.exit, Exit::Retire(_)), "{:?}", ending.exit);
    assert_eq!(
        bumped.get(),
        Some(1),
        "the connect ran behind the bump: it read the record at one attempt"
    );
    assert_eq!(ran.custody, Some(Handed::Refused));
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Err(())), None),
        "no park behind the stop that failed"
    );
    assert_eq!(
        parked.get(),
        Some(false),
        "no parked status stood in the cell as the stop ran"
    );
    let queued: Vec<Status> = std::iter::from_fn(|| link.status.take()).collect();
    let unpublished = ending.unpublished.as_deref().copied();
    let parked = |status: &Status| status.phase == Phase::Parked;
    assert!(
        !queued.iter().chain(&unpublished).any(parked),
        "no parked status behind the stop that failed: {queued:?}, {unpublished:?}"
    );
    asked_up_to_the_bump(&ran.before_stop);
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
    let (world, link, kept) = (World::warm(false), Link::default(), Rc::default());
    let ran = incarnation(&world, &link, keeping(&kept));
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 4),
        "{:?}",
        ending.exit
    );
    assert_eq!(kept.get(), 1, "premise: the connect ran once");
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Ok(())), None),
        "one stop and no park"
    );
    assert_eq!(ran.custody, Some(Handed::Refused));
}

/// The custody of a refused connect stands where a drop of the caller's value changes the exit. The serving
/// clock that no authority took unwinds as the recovery drops it, behind a fresh acquisition's refusal, so
/// the incarnation ends `Rerun(Unwound)` in the place of its request to retire, through an exit that does not
/// park. The fencer's release is as the refusal left it, and the caller's stop runs once with the same custody.
#[test]
fn a_refused_connect_s_custody_reaches_the_stop_where_an_unused_clock_s_drop_changes_the_exit() {
    let (world, link, kept) = (World::fresh(), Link::default(), Rc::default());
    let drive = Drive {
        clock: Box::new(SourClock),
        ..keeping(&kept)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a fresh role runs its sequence");
    assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound));
    assert_eq!(
        ending.open,
        Opening::Refused(Cause::Open(OpenReason::Driver(SpdkAttachError::Connect))),
        "the refused open keeps the attach error as its cause under the exit the drop changed"
    );
    assert_eq!(kept.get(), 1, "premise: the connect ran once");
    assert_eq!(
        (&ran.events[..], ending.stopped, ending.left),
        (&["told", "stop"][..], Stopped::Custody(Ok(())), None),
        "one stop and no park"
    );
    assert_eq!(ran.custody, Some(Handed::Refused));
}

/// Control: a role that connects nothing and parks hands its transport alone, with no word of a refused
/// connect. A retired role runs no sequence, so its connect never runs.
#[test]
fn control_a_role_that_connects_nothing_and_parks_hands_its_transport_alone() {
    let (world, link, kept) = (World::retired(), Link::default(), Rc::default());
    let ran = incarnation(&world, &link, keeping(&kept));
    let ending = ran.ending.expect("a retired role ends its incarnation");
    assert_eq!(ending.exit, Exit::Retired);
    assert_eq!(kept.get(), 0, "premise: the connect never ran");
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
    let (world, link, kept) = (World::warm(false), Link::default(), Rc::default());
    let drive = Drive {
        vet: Box::new(|_, _, _, _| Err("refused".to_owned())),
        ..keeping(&kept)
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role's refused records end it");
    assert!(matches!(ending.exit, Exit::Fault(_)), "{:?}", ending.exit);
    assert_eq!(kept.get(), 0, "premise: the connect never ran");
    assert_eq!(
        (&ran.events[..], ending.stopped, ran.custody),
        (&["told"][..], Stopped::Nothing(()), None)
    );
}

/// A connect closure that unwinds returns neither a driver nor an attach error, so the fencer releases as it
/// does for a connect that never ran, and the sequence's unwind boundary ends the incarnation
/// `Rerun(Unwound)`, which does not park. The caller is told of the refused open once, no stop runs, no park
/// follows, and the transport and the store client return in the result. The rows are the two roles that run
/// a sequence of their own, a restart role and a fresh role, whose connect runs behind its bump, and a
/// standby's takeover, which calls the connect behind its acknowledged write: the wait's one view period
/// stands ahead of the open there, and the record names the standby owner. An
/// incarnation that ran a stop there would read `stop` among its events and a custody, and one that lost the
/// transport in the unwinding frame would have none to return in `Stopped::Nothing`.
#[test]
fn a_connect_closure_that_unwinds_ends_unwound_with_no_stop_no_park_and_its_transport_returned() {
    let rows = [
        ("restart", World::warm(false), false),
        ("fresh", World::fresh(), false),
        ("a standby's takeover", World::fenced(), true),
    ];
    for (role, world, takeover) in rows {
        let (link, kept) = (Link::default(), Rc::default());
        let witness = takeover.then(|| witness_of(&world.store));
        let mut deliver = || {
            if let Some(witness) = witness {
                let _ = link.inbox.deliver(Inbound::Nominate(witness));
            }
        };
        let base = if takeover {
            nominated(&mut deliver)
        } else {
            Drive::plain()
        };
        let ran = incarnation(&world, &link, unwinding(&kept, base));
        let ending = ran.ending.expect("a role that holds a sequence ends");
        assert_eq!(kept.get(), 1, "{role}: premise: the connect ran once");
        assert_eq!(ending.exit, Exit::Rerun(Rerun::Unwound), "{role}");
        assert_eq!(
            ending.open,
            Opening::Refused(Cause::Exit(Exit::Rerun(Rerun::Unwound))),
            "{role}: the connect returned no attach error, so the refused open's cause is the exit"
        );
        let events: &[&str] = if takeover {
            &["park", "told"]
        } else {
            &["told"]
        };
        assert_eq!(
            (&ran.events[..], ending.stopped, ending.left, ran.custody),
            (events, Stopped::Nothing(()), None, None),
            "{role}: no stop and no park behind the open, and the transport in the result"
        );
        assert!(ending.client.is_some(), "{role}: the store client returns");
        if takeover {
            assert_eq!(
                shard_now(&world.store).owner,
                c_host(),
                "{role}: the connect ran behind the write, which stands"
            );
        }
    }
}
