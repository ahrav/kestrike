//! No status of the phase `Parked` or `Held` publishes an entry that reads `serving`.
//!
//! The host's agent seals a status's own entry under the status's phase, so an entry of the phase `parked` or
//! `held` in a report is the entry of a status that one of these builders made:
//!
//! - [`Status::parked`] over the ending status of a served tenure. A serving turn's own exits park only with a
//!   request to retire: the duties withdraw the authority ahead of that exit, and the owner's state names it only
//!   once the authority withdrew or closed. The hook of each caller of [`incarnate`] returns a fault alone
//!   ([`CycleEnd::exit`](crate::host::cycle::CycleEnd::exit)), which parks nothing.
//! - The statuses of a park ahead of a served tenure, which `recover` builds: for want of a holder, over a
//!   record of another reach, over a record that no host can complete on, behind a fresh acquisition's request
//!   to retire, over another or a blank device, and behind a bring-up that ended short of `Live` with a request
//!   to retire. The last one alone carries a serving state, the authority's at that end.
//! - [`Gone::status`], the status of an owner that is gone, which keeps a serving state only where the owner
//!   withdrew or closed.
//! - The two held statuses, of a restart held on its bump and of a bring-up held on its warm load, which set no
//!   serving state.
//!
//! A `Parked` status with no entry, as the park under another shard's name publishes, seals none.
//!
//! Each row of the table runs one builder through the product's own code and reads what the host's reports
//! then hold. A reader that asks for present service reads the phase ahead of the state
//! ([`VolumeEntry::in_service`]). The zone's status builder collects a serving claim from the state alone, so a
//! producer that left `serving` in such an entry would count toward `stale_serving`: the control builds that
//! entry by hand, and the builder's case `a_serving_entry_below_the_record_s_tenure_reads_stale` counts it.

use super::unheld_park::{sealed, watched};
use super::*;
use crate::failover::single_reach::tests::{instance, single};
use crate::host::gone::{Gone, Named};

/// Whether `entry` reads `serving` under the phase `parked` or `held`: the entry of a process that serves
/// nothing, which a reader of the serving state alone takes for one in present service.
fn serves_under_a_park_or_a_hold(entry: &VolumeEntry) -> bool {
    matches!(entry.phase, Some(Phase::Parked | Phase::Held))
        && entry.serving == Some(State::Serving)
}

/// The exit of one incarnation over `world`, driven as `customize` changes a plain drive, and the entries of the
/// shard in every report the host's agent sealed: the agent turns once in each call of the incarnation's park, a
/// status period apart, and once more behind the incarnation's end, each time over the status the link's cell
/// then holds.
fn reported(
    world: &World,
    customize: impl FnOnce(Drive<'static>) -> Drive<'static>,
) -> (Exit, Vec<VolumeEntry>) {
    let link: &'static Link = Box::leak(Box::default());
    let (turn, turns) = watched(inputs().holder().host, &world.store, link);
    let turn = Rc::new(RefCell::new(turn));
    let in_park = Rc::clone(&turn);
    let drive = Drive {
        park: Box::leak(Box::new(move || (in_park.borrow_mut())())),
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(world, link, customize(drive));
    (turn.borrow_mut())();
    let ending = ran.ending.expect("each row's role ends its incarnation");
    (ending.exit, sealed(&turns).concat())
}

/// The last status of a warm tenure that served to its stop request, which the link's cell holds behind the
/// incarnation, with the world and the link it ran over. The status has the phase `Serving` and its entry reads
/// `serving`.
fn served_to_its_stop() -> (Status, World, &'static Link) {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let drive = Drive {
        entered: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Stopped);
    let last = link.status.take().expect("the tenure's last status");
    let serving = last.entry.map(|entry| entry.serving);
    assert_eq!(
        (last.phase, serving),
        (Phase::Serving, Some(Some(State::Serving))),
        "premise: the tenure served at its last status"
    );
    (last, world, link)
}

/// The entries of the shard in the one report the host's agent seals over `status`, published to `link`.
fn sealed_over(world: &World, link: &'static Link, status: Status) -> Vec<VolumeEntry> {
    assert!(
        link.status.publish(status),
        "the free cell takes the status"
    );
    let (mut turn, turns) = watched(inputs().holder().host, &world.store, link);
    turn();
    sealed(&turns).concat()
}

fn retired_by_its_duties() -> Vec<VolumeEntry> {
    let (exit, entries) = reported(&World::warm(false), |drive| Drive {
        hooked: Some(Box::new(|_| None)),
        serving: retiring(),
        ..drive
    });
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    entries
}

fn retired_by_its_authority() -> Vec<VolumeEntry> {
    let (exit, entries) = reported(&World::warm(false), |drive| Drive {
        detached: true,
        entered: true,
        ..drive
    });
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    entries
}

fn retired_behind_its_close() -> Vec<VolumeEntry> {
    let closes = |_, _| vec![Event::Withdraw(Withdrawal::ForceDetach), Event::Close];
    let (exit, entries) = reported(&World::warm(false), |drive| Drive {
        applying: Some(Box::new(closes)),
        entered: true,
        ..drive
    });
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    entries
}

fn parked_for_want_of_a_holder() -> Vec<VolumeEntry> {
    let (exit, entries) = reported(&unheld(), |drive| drive);
    let check = restart::Check::Unheld;
    assert_eq!(exit, Exit::Refused(Refusal::Restart(check)));
    entries
}

fn parked_over_another_reach() -> Vec<VolumeEntry> {
    let world = World::warm(false);
    rewrite(&world.store, |record| single(record, instance()));
    let (exit, entries) = reported(&world, |drive| drive);
    let reach = matches!(exit, Exit::Refused(Refusal::SingleReach(_)));
    assert!(reach, "{exit:?}");
    entries
}

fn parked_over_a_record_no_host_completes_on() -> Vec<VolumeEntry> {
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        page_cap: restart::tests::below_the_empty_page(),
        ..record
    });
    let (exit, entries) = reported(&world, |drive| drive);
    assert!(crate::host::recover::uncompletable(&exit), "{exit:?}");
    entries
}

fn parked_on_a_fresh_request() -> Vec<VolumeEntry> {
    let (exit, entries) = reported(&World::fresh(), |drive| Drive {
        refused: Some(SpdkAttachError::Connect),
        ..drive
    });
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    entries
}

fn parked_over_a_blank_device() -> Vec<VolumeEntry> {
    super::single_reach::reported_over_a_blank_device().concat()
}

fn parked_short_of_live_on_a_request() -> Vec<VolumeEntry> {
    let world = World::warm(false);
    earlier_format(world.media.as_ref().expect("the warm volume's media"));
    let (exit, entries) = reported(&world, |drive| drive);
    assert!(matches!(exit, Exit::Retire(_)), "{exit:?}");
    entries
}

fn gone_behind_a_serving_status() -> Vec<VolumeEntry> {
    let (last, world, link) = served_to_its_stop();
    let named = Named {
        shard: last.shard,
        volume: last.volume,
        process: last.incarnation,
    };
    let gone = Gone {
        label: Some(Label::Fault),
        incarnation: None,
    };
    let status = gone.status(Some(&last), named);
    sealed_over(
        &world,
        link,
        status.expect("a last status gives a final one"),
    )
}

fn held_on_its_bump() -> Vec<VolumeEntry> {
    let world = World::warm(false);
    for _ in 0..5 {
        world.store.schedule(Arm::Pass);
    }
    world.store.schedule(Arm::Timeout { commit: true });
    let (exit, entries) = reported(&world, |drive| drive);
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    entries
}

fn held_on_its_warm_load() -> Vec<VolumeEntry> {
    let world = World::warm(true);
    let store = world.store.clone();
    let moves = move || {
        rewrite(&store, |record| ShardRecord {
            standby: None,
            ..record
        });
    };
    let (exit, entries) = reported(&world, |drive| Drive {
        short: Box::new(moves),
        ..drive
    });
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    entries
}

/// One producer of a `Parked` or a `Held` status: what ends the process, the run that gives the entries of its
/// shard in the host's reports, and the phase and the serving state its entry reads there.
type Row = (
    &'static str,
    fn() -> Vec<VolumeEntry>,
    (Phase, Option<State>),
);

/// Each producer's entry reads its own phase and a serving state that is not `serving`: `withdrawn` or `closed`
/// behind a served tenure, the authority's `recovering` behind a bring-up that ended short of `Live`, and none
/// in every other row. The expected states are written out here from the builders' texts. A park that kept
/// `serving` in its entry, as a verdict to retire that did not withdraw the authority would leave it, fails its
/// row at the comparison.
#[test]
fn no_producer_of_a_parked_or_a_held_status_publishes_an_entry_that_reads_serving() {
    use Phase::{Held, Parked};
    use State::{Closed, Recovering, Withdrawn};
    let rows: [Row; 12] = [
        (
            "a served tenure that its duties retire",
            retired_by_its_duties,
            (Parked, Some(Withdrawn)),
        ),
        (
            "a served tenure whose authority withdrew with a request to retire",
            retired_by_its_authority,
            (Parked, Some(Withdrawn)),
        ),
        (
            "a served tenure whose authority closed behind that withdrawal",
            retired_behind_its_close,
            (Parked, Some(Closed)),
        ),
        (
            "a restart that nobody holds for",
            parked_for_want_of_a_holder,
            (Parked, None),
        ),
        (
            "a restart over a record of another reach",
            parked_over_another_reach,
            (Parked, None),
        ),
        (
            "a restart over a record that no host can complete on",
            parked_over_a_record_no_host_completes_on,
            (Parked, None),
        ),
        (
            "a fresh acquisition that asks to retire",
            parked_on_a_fresh_request,
            (Parked, None),
        ),
        (
            "an owner over a blank device",
            parked_over_a_blank_device,
            (Parked, None),
        ),
        (
            "a bring-up short of live that asks to retire",
            parked_short_of_live_on_a_request,
            (Parked, Some(Recovering)),
        ),
        (
            "an owner that is gone behind a serving status",
            gone_behind_a_serving_status,
            (Parked, None),
        ),
        ("a restart held on its bump", held_on_its_bump, (Held, None)),
        (
            "a bring-up held on its warm load",
            held_on_its_warm_load,
            (Held, None),
        ),
    ];
    for (name, run, (phase, serving)) in rows {
        let entries = run();
        let kept = |entry: &&VolumeEntry| matches!(entry.phase, Some(Parked | Held));
        let kept: Vec<&VolumeEntry> = entries.iter().filter(kept).collect();
        assert!(
            !kept.is_empty(),
            "{name}: premise: a report holds the entry of the park or of the hold: {entries:?}"
        );
        for entry in kept {
            assert!(
                !serves_under_a_park_or_a_hold(entry),
                "{name}: its entry reads serving under the phase {:?}",
                entry.phase
            );
            assert_eq!(
                (entry.phase, entry.serving),
                (Some(phase), serving),
                "{name}"
            );
        }
    }
}

/// The control of the table: the entry it is there to find, built by hand as the agent's case
/// `a_parked_owners_kept_serving_entry_refuses_a_move_of_its_standby_s_host` builds it. The last status of a
/// tenure that served to its stop is parked by hand with an exit that parks, and laid under the phase `Held` by
/// hand: the agent seals each with the serving state the tenure left, the comparison of the table recognises
/// both, and neither states present service.
#[test]
fn control_a_serving_status_parked_or_held_by_hand_seals_an_entry_that_reads_serving() {
    for phase in [Phase::Parked, Phase::Held] {
        let (last, world, link) = served_to_its_stop();
        let by_hand = match phase {
            Phase::Held => Status { phase, ..last },
            _ => last.parked(&Exit::Retired),
        };
        let entries = sealed_over(&world, link, by_hand);
        let read: Vec<_> = (entries.iter())
            .map(|entry| (entry.phase, entry.serving))
            .collect();
        assert_eq!(read, [(Some(phase), Some(State::Serving))]);
        assert!(serves_under_a_park_or_a_hold(&entries[0]), "{phase:?}");
        assert!(!entries[0].in_service(), "{phase:?}");
    }
}
