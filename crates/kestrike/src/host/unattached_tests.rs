use std::sync::atomic::{AtomicBool, Ordering};

use super::{Unattached, ahead, wait};
use crate::failover::records::{EventKind, Host, VolumeRecord, VolumeState};
use crate::failover::restart::tests::{host as owner_host, shard_record, store};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    b_host, c_host, d_host, holder_of, rewrite, rewrite_volume, taken, with_c_and_b,
};
use crate::host::recover::Role;
use crate::host::recover_tests::two_reads;
use crate::host::wait_tests::keyed;
use crate::host::{Exit, HostGate, Rerun};
use crate::storage::store::sim::{Arm, MemLog, Recorder, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::shard;

/// `record` with the live attach entry of `host` ended, as the zone's end write leaves it: the entry keeps its
/// number, its host, its era and its instance and reads `to`. A gone entry is one that no recorded pair pins,
/// so the pairs of `host` leave with it.
fn ended(mut record: VolumeRecord, host: Host, to: EventKind) -> VolumeRecord {
    let seq = record.live(host).expect("the host's live attach");
    let entry = record.events.iter_mut().find(|event| event.seq == seq);
    entry.expect("the live attach's entry").kind = to;
    if to == EventKind::Gone {
        record.pairs.retain(|pair| pair.host != host);
    }
    record
}

/// ENDED-HOLDS-NOTHING and NO-TENURE-NO-ENTRY, row by row. Over its live entry a host starts in every role.
/// Over an entry that reads ended or gone it holds no device in every role, the owner's among them. With no
/// entry at all it holds none in a role that takes no tenure, and starts where the shard record names it
/// owner. A rule that asked the role alone would start the former owner of the second block, whose shard
/// record still names it, and one that asked the ended entry alone would start the host of the last row,
/// whose gone entry has left the record.
#[test]
fn a_start_holds_no_device_over_an_ended_or_gone_entry_or_with_neither_a_tenure_nor_a_live_entry() {
    use EventKind::{Ended, Gone};
    let (live, owner) = (with_c_and_b(), owner_host());
    let standby = Role::Standby {
        target: Target::of(&shard_record(4)),
    };
    let left = VolumeRecord {
        events: (live.events.iter().copied())
            .filter(|event| event.host != owner)
            .collect(),
        ..live.clone()
    };
    let rows = [
        (
            "an owner over its live entry",
            Role::Restart,
            &live,
            owner,
            None,
        ),
        (
            "a fresh owner over its live entry",
            Role::Fresh,
            &live,
            owner,
            None,
        ),
        (
            "a standby over its live entry",
            standby,
            &live,
            b_host(),
            None,
        ),
        (
            "an unnamed host over its live entry",
            Role::Unnamed,
            &live,
            c_host(),
            None,
        ),
        (
            "a retired volume's host over its live entry",
            Role::Retired,
            &live,
            owner,
            None,
        ),
        (
            "an owner with no entry",
            Role::Restart,
            &live,
            d_host(),
            None,
        ),
        (
            "a fresh owner with no entry",
            Role::Fresh,
            &live,
            d_host(),
            None,
        ),
    ];
    for (row, role, record, host, cause) in rows {
        assert_eq!(Unattached::of(role, record, host), cause, "{row}");
    }
    for to in [Ended, Gone] {
        let record = ended(live.clone(), owner, to);
        for role in [
            Role::Restart,
            Role::Fresh,
            standby,
            Role::Unnamed,
            Role::Retired,
        ] {
            let cause = Unattached::of(role, &record, owner);
            assert_eq!(cause, Some(Unattached::Ended), "{role:?} over {to:?}");
            assert_eq!(
                Unattached::of(Role::Unnamed, &record, c_host()),
                None,
                "a peer"
            );
        }
    }
    for role in [standby, Role::Unnamed, Role::Retired] {
        let unplaced = Some(Unattached::Unplaced);
        assert_eq!(Unattached::of(role, &live, d_host()), unplaced, "{role:?}");
        assert_eq!(
            Unattached::of(role, &left, owner),
            unplaced,
            "{role:?}, left"
        );
    }
}

/// The client of a case over `store`, with the recorder of its requests.
fn client_of(store: &Shared) -> (Recorder, Client<Recorder, MemLog>) {
    let recorder = Recorder::new(store);
    let client = Client::open(recorder.clone(), MemLog::default()).expect("the client opens");
    (recorder, client)
}

/// FIRST-READ-DECIDES-NOTHING-ELSE: the read ahead of the claim is one role read, the volume record and then the
/// shard record, and names a cause from two answered reads alone. Over a live entry it names none, the control.
/// Over an ended entry it names the entry. Where the store answers the first of the two reads with nothing,
/// or the second, it names none, whatever the record holds, so that start goes on as a start did before the
/// rule and its own role read judges the store. A read that named the cause from the one record it got, or
/// that waited on a store that does not answer, fails the last two rows.
#[test]
fn the_read_ahead_of_the_claim_names_a_cause_from_two_answered_reads_and_none_where_the_store_does_not_answer()
 {
    let holder = holder_of(owner_host());
    let over = |volume: VolumeRecord, arms: &[Arm]| {
        let store = store(shard_record(4), volume);
        let (recorder, mut client) = client_of(&store);
        drop(keyed(&recorder));
        for arm in arms {
            store.schedule(*arm);
        }
        let cause = ahead(&mut client, shard(), &holder);
        (cause, keyed(&recorder))
    };
    let gone = || ended(with_c_and_b(), owner_host(), EventKind::Ended);
    assert_eq!(over(with_c_and_b(), &[]), (None, two_reads()));
    assert_eq!(over(gone(), &[]), (Some(Unattached::Ended), two_reads()));
    let (cause, calls) = over(gone(), &[Arm::Unavailable]);
    assert_eq!((cause, &calls[..]), (None, &two_reads()[..1]));
    let (cause, calls) = over(gone(), &[Arm::Pass, Arm::Unavailable]);
    assert_eq!((cause, calls), (None, two_reads()));
}

/// What a wait of a start that holds no device did: its exit, the view periods it took and its store requests.
struct Waited {
    exit: Exit,
    periods: u32,
    calls: Vec<(bool, Key)>,
}

/// [`wait`] for `host` over `store`; `script` runs at each view period with the period's number and the stop
/// flag, ahead of that period's stop check and read.
fn waited(store: &Shared, host: Host, mut script: impl FnMut(u32, &AtomicBool)) -> Waited {
    let (recorder, mut client) = client_of(store);
    drop(keyed(&recorder));
    let stop = AtomicBool::new(false);
    let mut periods = 0;
    let holder = holder_of(host);
    let gate = HostGate::qualified();
    let exit = wait(&gate, (shard(), &holder), &mut client, &stop, || {
        periods += 1;
        assert!(periods < 100, "the wait never ended");
        script(periods, &stop);
    });
    Waited {
        exit,
        periods,
        calls: keyed(&recorder),
    }
}

/// WAIT-READS-ALONE. A former owner whose entry reads ended waits over it with one role read a view period and
/// no other request, while the shard record still names it owner and behind the takeover that names another,
/// and ends stopped on its stop request, ahead of that period's read. The wait ends with a rerun that does
/// not park at the first read that gives the host a live entry again, the zone's new attach: the next start
/// claims its device. A host that no entry names waits the same way and ends where the shard record comes to
/// name it owner. A wait that ended where the takeover committed would start the former owner in a row over
/// a device that has left, and one that read its role alone would not see the new entry.
#[test]
fn a_start_with_no_device_waits_on_role_reads_alone_until_its_stop_or_a_live_entry_or_a_tenure() {
    let former = || {
        store(
            shard_record(4),
            ended(with_c_and_b(), owner_host(), EventKind::Ended),
        )
    };
    let stopped = former();
    let waited_out = waited(&stopped, owner_host(), |period, stop| {
        if period == 2 {
            rewrite(&stopped, |record| taken(&record, b_host()));
        }
        stop.store(period == 5, Ordering::Release);
    });
    assert_eq!((waited_out.exit, waited_out.periods), (Exit::Stopped, 5));
    assert_eq!(waited_out.calls, two_reads().repeat(4));

    let attached = former();
    let again = waited(&attached, owner_host(), |period, _| {
        if period == 3 {
            rewrite_volume(&attached, |record| {
                let era = record.events[0].era;
                let attach = record.push(EventKind::Attach, owner_host(), era);
                attach.expect("a new attach entry");
            });
        }
    });
    let changed = Exit::Rerun(Rerun::RoleChanged);
    assert_eq!((again.exit, again.periods), (changed.clone(), 3));
    assert_eq!(again.calls, two_reads().repeat(3));

    let named = store(shard_record(4), with_c_and_b());
    rewrite(&named, |record| taken(&record, b_host()));
    let placed = waited(&named, d_host(), |period, _| {
        if period == 2 {
            rewrite(&named, |record| taken(&record, d_host()));
        }
    });
    assert_eq!((placed.exit, placed.periods), (changed, 2));
}

/// A wait over a store that answers a read with nothing ends at that read with a rerun, since the client's
/// tally then names an end of its store cycle, which the wait's caller reads from it: the cycle is over and
/// no later read of the wait brings it back. A retired volume's record changes nothing of the wait: the entry
/// decides, and the wait stays to its stop request.
#[test]
fn a_wait_ends_at_the_read_that_ends_its_store_cycle_and_stays_over_a_retired_volume() {
    let unanswered = store(
        shard_record(4),
        ended(with_c_and_b(), owner_host(), EventKind::Gone),
    );
    let waited_out = waited(&unanswered, owner_host(), |period, _| {
        if period == 2 {
            unanswered.schedule(Arm::Unavailable);
        }
    });
    let records = Exit::Rerun(Rerun::Records);
    assert_eq!((waited_out.exit, waited_out.periods), (records, 2));
    // The second period's volume read went unanswered, so its role read issued no shard read.
    let mut expected = two_reads().repeat(2);
    expected.pop();
    assert_eq!(waited_out.calls, expected);

    let retired = VolumeRecord {
        state: VolumeState::Retired,
        ..ended(with_c_and_b(), owner_host(), EventKind::Ended)
    };
    let store = store(shard_record(4), retired);
    let stays = waited(&store, owner_host(), |period, stop| {
        stop.store(period == 4, Ordering::Release);
    });
    assert_eq!((stays.exit, stays.periods), (Exit::Stopped, 4));
}
