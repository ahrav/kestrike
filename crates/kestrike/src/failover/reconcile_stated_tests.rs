use super::*;
use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::reconcile::Binding;
use crate::failover::sim::instance_of_host;

const WRONG: &str = "i-0eeeeeeeeeeeeeee0";
const OLDER: &str = "i-0ddddddddddddddd0";

fn id(text: &str) -> InstanceId {
    InstanceId::new(text).unwrap()
}

fn peer(h: u64, instance: InstanceId) -> Peer {
    Peer {
        host: host(h),
        instance,
    }
}

fn ids(listed: &[InstanceId]) -> Vec<String> {
    listed.iter().map(|id| id.as_str().to_owned()).collect()
}

fn bound(held: &VolumeRecord, h: u64) -> Option<InstanceId> {
    held.event(held.live(host(h)).unwrap()).unwrap().instance
}

/// `with_older` returns a copy of `held` with an additional `Ended` event for host `h` whose `instance` is `None`.
fn with_older(held: &VolumeRecord, h: u64) -> VolumeRecord {
    let mut next = held.clone();
    next.push(EventKind::Attach, host(h), ERA);
    next.events.last_mut().unwrap().kind = EventKind::Ended;
    next
}

type Recorded = (Result<(), ReconcileError>, Option<InstanceId>, bool);

fn first_record(
    seed: &dyn Fn(&VolumeRecord) -> VolumeRecord,
    row: InstanceId,
    listing: Option<&[InstanceId]>,
    stated: &[Peer],
) -> Recorded {
    first_record_over(seed, &[peer(OWNER, row)], listing, stated)
}

fn first_record_over(
    seed: &dyn Fn(&VolumeRecord) -> VolumeRecord,
    rows: &[Peer],
    listing: Option<&[InstanceId]>,
    stated: &[Peer],
) -> Recorded {
    let active = record().active;
    let store = seeded_with(seed(&stored_volume(&activated(), active)));
    let before = (
        commits(&store, Key::Volume(active)),
        stored_volume(&store, active),
    );
    let listing = listing.map(ids);
    let binding = Binding {
        stated,
        ..binding_of(SPARE, rows, listing.as_deref())
    };
    let gate = StandbyGate::qualified();
    let recorded = reconciler(&store)
        .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
        .map(drop);
    let held = stored_volume(&store, active);
    let owner = bound(&held, OWNER);
    let unwritten = before == (commits(&store, Key::Volume(active)), held);
    (recorded, owner, unwritten)
}

#[test]
fn a_first_record_binds_no_entry_by_a_row_that_a_fresh_report_contradicts() {
    let third = SPARE + 5;
    let (own, wrong) = (owner_peer()[0].instance, id(WRONG));
    let candidate = instance_of_host(host(SPARE));
    let attempt = |row, listing, stated: &[Peer]| first_record(&Clone::clone, row, listing, stated);
    let mismatch = (Err(ReconcileError::RowMismatch), None, true);
    let unlisted = (Err(ReconcileError::RowUnlisted), None, true);
    let binds = |row: InstanceId| (Ok(()), Some(row), false);
    let (empty, shown): (&[InstanceId], &[InstanceId]) = (&[], &[own]);

    assert_eq!(attempt(wrong, Some(empty), &[]), binds(wrong));
    assert_eq!(attempt(wrong, None, &[]), binds(wrong));

    let truth = [peer(OWNER, own)];
    assert_eq!(attempt(wrong, Some(empty), &truth), mismatch);
    assert_eq!(attempt(wrong, None, &truth), mismatch);
    assert_eq!(attempt(own, Some(shown), &truth), binds(own));
    assert_eq!(attempt(own, Some(empty), &truth), binds(own));

    let agrees = [peer(OWNER, wrong)];
    assert_eq!(attempt(wrong, Some(empty), &agrees), binds(wrong));
    assert_eq!(attempt(wrong, Some(shown), &agrees), unlisted);
    assert_eq!(attempt(wrong, Some(shown), &truth), unlisted);

    assert_eq!(attempt(own, Some(shown), &[peer(third, own)]), mismatch);
    assert_eq!(attempt(own, Some(shown), &[peer(third, wrong)]), binds(own));

    assert_eq!(attempt(own, Some(shown), &[peer(SPARE, wrong)]), mismatch);
    let taken = [peer(third, candidate)];
    assert_eq!(attempt(own, Some(shown), &taken), mismatch);
    let both = [peer(SPARE, candidate), peer(OWNER, own)];
    assert_eq!(attempt(own, Some(shown), &both), binds(own));
}

#[test]
fn two_exchanged_rows_under_a_listing_that_shows_both_are_refused_by_either_host_s_report() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let third = SPARE + 5;
    let (own, other) = (owner_peer()[0].instance, id(OLDER));
    let attempt = |rows: &[Peer], stated: &[Peer]| {
        let store = activated();
        bump(&store);
        edit_volume(&store, active, |held| {
            let mut next = held.clone();
            next.push(EventKind::Attach, host(third), ERA);
            next
        });
        let before = commits(&store, Key::Volume(active));
        let listing = ids(&[own, other]);
        let binding = Binding {
            stated,
            ..binding_of(SPARE, rows, Some(&listing))
        };
        let recorded = reconciler(&store)
            .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
            .map(drop);
        let held = stored_volume(&store, active);
        let wrote = commits(&store, Key::Volume(active)) - before;
        (recorded, bound(&held, OWNER), bound(&held, third), wrote)
    };
    let exchanged = [peer(OWNER, other), peer(third, own)];
    let truth = [peer(OWNER, own), peer(third, other)];
    let mismatch = (Err(ReconcileError::RowMismatch), None, None, 0);

    assert_eq!(
        attempt(&exchanged, &[]),
        (Ok(()), Some(other), Some(own), 1)
    );
    assert_eq!(attempt(&exchanged, &truth[..1]), mismatch);
    assert_eq!(attempt(&exchanged, &truth[1..]), mismatch);
    assert_eq!(attempt(&exchanged, &truth), mismatch);
    assert_eq!(attempt(&truth, &truth), (Ok(()), Some(own), Some(other), 1));
}

#[test]
fn an_end_binds_no_entry_by_a_row_that_a_fresh_report_contradicts() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (named, third, older) = (SPARE, SPARE + 1, SPARE + 5);
    let (owner, standby, own) = (
        instance_of_host(host(OWNER)),
        instance_of_host(host(named)),
        instance_of_host(host(third)),
    );
    let (wrong, old) = (id(WRONG), id(OLDER));
    type Seed<'a> = &'a dyn Fn(&mut VolumeRecord);
    let attempt = |seed: Seed<'_>, rows: &[Peer], listing: &[InstanceId], stated: &[Peer]| {
        let mut held = stored_volume(&standby_world(&[named, third], &[named]), active);
        seed(&mut held);
        let entry = held.live(host(third)).unwrap();
        let store = seeded_with(held.clone());
        let before = commits(&store, Key::Volume(active));
        let listing = ids(listing);
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                sid(),
                active,
                host(third),
                entry,
                rows,
                &listing,
                stated,
            )
            .map(drop);
        let stored = stored_volume(&store, active);
        let event = *stored.event(entry).unwrap();
        let wrote = commits(&store, Key::Volume(active)) - before;
        assert_eq!(wrote == 0, stored == held);
        (ended, event.kind, event.instance, wrote)
    };
    let unbind = |held: &mut VolumeRecord, h: u64| {
        let seq = held.live(host(h)).unwrap();
        let event = held.events.iter_mut().find(|event| event.seq == seq);
        event.unwrap().instance = None;
    };
    let third_alone: Seed<'_> = &|held| unbind(held, third);
    let both: Seed<'_> = &|held| [OWNER, third].into_iter().for_each(|h| unbind(held, h));
    let beside_older: Seed<'_> = &|held| {
        unbind(held, third);
        *held = with_older(held, older);
    };
    let ends = |row: InstanceId| (Ok(()), EventKind::Ended, Some(row), 1);
    let mismatch = (Err(ReconcileError::RowMismatch), EventKind::Attach, None, 0);
    let unlisted = (Err(ReconcileError::RowUnlisted), EventKind::Attach, None, 0);
    let (truth, gone) = ([peer(third, own)], [owner, standby]);

    let misnamed = [peer(third, wrong)];
    assert_eq!(attempt(third_alone, &misnamed, &gone, &[]), ends(wrong));
    assert_eq!(attempt(third_alone, &misnamed, &gone, &truth), mismatch);
    assert_eq!(attempt(third_alone, &misnamed, &[], &truth), mismatch);
    assert_eq!(attempt(third_alone, &truth, &gone, &truth), ends(own));
    assert_eq!(attempt(third_alone, &truth, &[], &truth), ends(own));

    let listed = [owner, standby, own];
    assert_eq!(
        attempt(third_alone, &misnamed, &listed, &misnamed),
        unlisted
    );
    assert_eq!(
        attempt(third_alone, &misnamed, &gone, &misnamed),
        ends(wrong)
    );

    let scene = [peer(OWNER, wrong), peer(third, owner)];
    assert_eq!(attempt(both, &scene, &gone, &[]), ends(owner));
    assert_eq!(
        attempt(both, &scene, &gone, &[peer(OWNER, owner)]),
        mismatch
    );
    assert_eq!(attempt(both, &scene, &gone, &truth), mismatch);

    let relisted = [owner, standby, old];
    assert_eq!(attempt(beside_older, &truth, &relisted, &truth), unlisted);
    assert_eq!(attempt(beside_older, &truth, &gone, &truth), ends(own));

    let lone = [peer(OWNER, wrong), peer(third, own)];
    let beside = [wrong, standby];
    assert_eq!(attempt(both, &lone, &beside, &[]), ends(own));
    assert_eq!(
        attempt(both, &lone, &beside, &[peer(OWNER, owner)]),
        mismatch
    );
    let aged = [peer(third, own), peer(older, old)];
    assert_eq!(attempt(beside_older, &aged, &relisted, &[]), ends(own));
    assert_eq!(attempt(beside_older, &aged, &relisted, &truth), ends(own));
    let moved = [peer(older, wrong)];
    assert_eq!(attempt(beside_older, &aged, &relisted, &moved), mismatch);

    let bound_entry: Seed<'_> = &|_| {};
    let elsewhere = [peer(third, wrong)];
    let ended = attempt(bound_entry, &truth, &listed, &elsewhere);
    assert_eq!(ended, ends(own));
}

#[test]
fn an_older_ended_entry_s_listed_instance_refuses_a_correct_first_row_until_it_detaches() {
    let (own, old) = (owner_peer()[0].instance, id(OLDER));
    let older = |held: &VolumeRecord| with_older(held, SPARE + 5);
    let truth = [peer(OWNER, own)];
    let unlisted = (Err(ReconcileError::RowUnlisted), None, true);
    for stated in [&truth[..], &[]] {
        let listed = [old, own];
        assert_eq!(first_record(&older, own, Some(&listed), stated), unlisted);
        let detached = first_record(&older, own, Some(&[own]), stated);
        assert_eq!(detached, (Ok(()), Some(own), false));
    }
}

#[test]
fn a_replaced_host_s_row_that_names_a_third_instance_is_refused_by_its_fresh_report() {
    let gate = StandbyGate::qualified();
    let active = record().active;
    let (owner, old) = (instance_of_host(host(OWNER)), instance_of_host(host(SPARE)));
    let third = id(WRONG);
    let attempt = |stated: &[Peer]| {
        let mut held = stored_volume(&standby_world(&[SPARE], &[]), active);
        let seq = held.live(host(SPARE)).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().kind = EventKind::Gone;
        assert_eq!(bound(&held, OWNER), Some(owner));
        let store = seeded_with(held.clone());
        let listing = ids(&[owner, old]);
        let binding = Binding {
            instance: third,
            stated,
            ..binding_of(SPARE, &[], Some(&listing))
        };
        let recorded = reconciler(&store)
            .record_standby(&gate, sid(), active, host(SPARE), ERA, &wide(), &binding)
            .map(drop);
        let stored = stored_volume(&store, active);
        let live = stored.live(host(SPARE));
        let taken = live.and_then(|seq| stored.event(seq).unwrap().instance);
        (recorded, taken, stored == held)
    };
    let refused = (Err(ReconcileError::RowMismatch), None, true);
    assert_eq!(attempt(&[peer(SPARE, old)]), refused);
    assert_eq!(attempt(&[peer(OWNER, third)]), refused);
    assert_eq!(attempt(&[]), (Ok(()), Some(third), false));
    assert_eq!(attempt(&[peer(SPARE, third)]), (Ok(()), Some(third), false));
}

#[test]
fn a_contradicted_row_of_an_older_ended_entry_accounts_for_no_listed_instance_at_a_first_record() {
    let (own, old, wrong) = (owner_peer()[0].instance, id(OLDER), id(WRONG));
    let older = |held: &VolumeRecord| with_older(held, SPARE + 5);
    let rows = [peer(OWNER, own), peer(SPARE + 5, old)];
    let listed: &[InstanceId] = &[old, own];
    let binds = (Ok(()), Some(own), false);
    assert_eq!(first_record_over(&older, &rows, Some(listed), &[]), binds);
    let agrees = [peer(SPARE + 5, old), peer(OWNER, own)];
    assert_eq!(
        first_record_over(&older, &rows, Some(listed), &agrees),
        binds
    );
    let moved = [peer(SPARE + 5, wrong)];
    let mismatch = (Err(ReconcileError::RowMismatch), None, true);
    assert_eq!(
        first_record_over(&older, &rows, Some(listed), &moved),
        mismatch
    );
    assert_eq!(
        first_record_over(&older, &rows, Some(&[own]), &moved),
        binds
    );
}
