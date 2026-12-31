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
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                rows,
                &listing,
                stated,
                crate::failover::reconcile::Judged::Exempt,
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

/// BIND-LISTED reads a listed instance that a gone entry of another host binds as that host's, so a row that
/// names it binds no entry. The fresh report of the row's own host lifts that one clause: where it states the
/// row's instance, the first record and the end bind it. Every other refusal stands under that statement: an
/// instance the listing shows and nothing accounts for, a second live entry whose row names the same instance,
/// and a statement of the gone entry's host for the same instance. A writer that reads no statement in the
/// clause refuses the first record and the end under the host's own statement as well.
#[test]
fn a_host_s_own_statement_lifts_the_gone_entry_s_claim_on_its_row_s_instance_and_no_other_refusal()
{
    let (earlier, third) = (SPARE + 5, SPARE + 1);
    let (own, other) = (owner_peer()[0].instance, id(OLDER));
    let gone = |held: &VolumeRecord| {
        let mut next = held.clone();
        next.push(EventKind::Attach, host(earlier), ERA);
        let entry = next.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (EventKind::Gone, Some(own));
        next
    };
    let rows = [peer(OWNER, own)];
    let shown: &[InstanceId] = &[own];
    let unlisted = (Err(ReconcileError::RowUnlisted), None, true);
    let mismatch = (Err(ReconcileError::RowMismatch), None, true);
    let binds = (Ok(()), Some(own), false);
    let first = |listing: &[InstanceId], stated: &[Peer]| {
        first_record_over(&gone, &rows, Some(listing), stated)
    };
    assert_eq!(first(shown, &[]), unlisted);
    assert_eq!(first(shown, &[peer(OWNER, own)]), binds);
    assert_eq!(first(shown, &[peer(OWNER, other)]), unlisted);
    assert_eq!(first(shown, &[peer(earlier, own)]), unlisted);
    assert_eq!(first(shown, &[peer(third, own)]), unlisted);
    let both = [peer(OWNER, own), peer(earlier, own)];
    assert_eq!(first(shown, &both), mismatch);
    assert_eq!(first(&[], &[]), binds);
    assert_eq!(first(&[own, other], &[peer(OWNER, own)]), unlisted);
    let beside = |held: &VolumeRecord| {
        let mut next = gone(held);
        next.push(EventKind::Attach, host(third), ERA);
        next
    };
    let doubled = [peer(OWNER, own), peer(third, own)];
    let twice = first_record_over(&beside, &doubled, Some(shown), &[peer(OWNER, own)]);
    assert_eq!(twice, unlisted);

    let gate = StandbyGate::qualified();
    let active = record().active;
    let (owner, standby, stuck) = (
        instance_of_host(host(OWNER)),
        instance_of_host(host(SPARE)),
        instance_of_host(host(third)),
    );
    let end = |stated: &[Peer]| {
        let mut held = stored_volume(&standby_world(&[SPARE, third], &[SPARE]), active);
        let entry = held.live(host(third)).unwrap();
        let live = held.events.iter_mut().find(|event| event.seq == entry);
        live.unwrap().instance = None;
        held.push(EventKind::Attach, host(earlier), ERA);
        let last = held.events.last_mut().unwrap();
        (last.kind, last.instance) = (EventKind::Gone, Some(stuck));
        let store = seeded_with(held.clone());
        let listing = ids(&[owner, standby, stuck]);
        let rows = [peer(third, stuck)];
        let ended = reconciler(&store)
            .end_attach_bound(
                &gate,
                ZONE,
                sid(),
                active,
                host(third),
                entry,
                &rows,
                &listing,
                stated,
                crate::failover::reconcile::Judged::Exempt,
            )
            .map(drop);
        let stored = stored_volume(&store, active);
        let event = *stored.event(entry).unwrap();
        (ended, event.kind, event.instance, stored == held)
    };
    let refused = (
        Err(ReconcileError::RowUnlisted),
        EventKind::Attach,
        None,
        true,
    );
    assert_eq!(end(&[]), refused);
    let ended = (Ok(()), EventKind::Ended, Some(stuck), false);
    assert_eq!(end(&[peer(third, stuck)]), ended);
    assert_eq!(end(&[peer(third, other)]), refused);
    assert_eq!(end(&[peer(earlier, stuck)]), refused);
}

/// DETACH-RELISTED beside a statement. A live host whose entry binds no instance holds, through its row, the
/// relisted instance of another host's gone entry, so that instance takes no detach. The host's own fresh
/// report of another instance than its row takes the hold away, and the witness names the gone entry and its
/// instance. No other statement moves the hold: the host's statement of its row's instance, the gone entry's
/// host's statement, and a third host's. A witness that passes over every row a statement contradicts is
/// given under the gone entry's host's statement as well.
#[test]
fn a_host_that_states_another_instance_than_its_row_holds_no_relisted_instance_through_that_row() {
    let active = record().active;
    let earlier = SPARE + 5;
    let (own, other) = (owner_peer()[0].instance, id(OLDER));
    let mut held = stored_volume(&activated(), active);
    held.push(EventKind::Attach, host(earlier), ERA);
    let entry = held.events.last_mut().unwrap();
    (entry.kind, entry.instance) = (EventKind::Gone, Some(own));
    let seq = entry.seq;
    assert_eq!(bound(&held, OWNER), None);
    let store = seeded_with(held);
    let rows = [peer(OWNER, own)];
    let witness = |stated: &[Peer]| {
        reconciler(&store)
            .relisted(
                ZONE,
                &shard_held(&store),
                active,
                host(earlier),
                &rows,
                stated,
                stated,
            )
            .map(|relisted| (relisted.seq(), relisted.instance()))
    };
    let held_by_row = Err(ReconcileError::Conflict);
    assert_eq!(witness(&[]), held_by_row);
    assert_eq!(witness(&[peer(OWNER, own)]), held_by_row);
    assert_eq!(witness(&[peer(OWNER, other)]), Ok((seq, own)));
    assert_eq!(witness(&[peer(earlier, own)]), held_by_row);
    assert_eq!(witness(&[peer(SPARE, other)]), held_by_row);
    let both = [peer(earlier, own), peer(OWNER, other)];
    assert_eq!(witness(&both), Ok((seq, own)));
}

/// BIND-STATED at the two detach witnesses. A fresh report of a host that is live in the record and is not the
/// entry's own states the instance the entry binds, so the detach would remove that host's attachment: the
/// relisted detach of a gone entry and the detach of an ended entry give no witness, whatever the rows name.
/// The first form exchanges two rows: the owner's row names another instance and its report states the entry's,
/// a third live host's row names the entry's instance and its report states another. The second form has no
/// third row. A report of a host with no entry in the record holds nothing, and neither does the report of the
/// entry's own host. A guard that reads rows alone gives both witnesses under the owner's statement, and a
/// relisted guard that drops each contradicted row gives its witness in the first form.
#[test]
fn a_live_host_s_statement_of_an_entry_s_instance_holds_its_detach_whatever_the_rows_name() {
    let active = record().active;
    let (earlier, third, absent, left) = (SPARE + 5, SPARE + 1, SPARE + 2, SPARE + 3);
    let (own, other) = (owner_peer()[0].instance, id(OLDER));
    let scene = |kind: EventKind| {
        use crate::failover::records::RecordedPair;
        let mut held = stored_volume(&activated(), active);
        held.push(EventKind::Attach, host(third), ERA);
        held.push(EventKind::Attach, host(left), ERA);
        held.events.last_mut().unwrap().kind = EventKind::Ended;
        let paired = held.push(EventKind::Attach, host(earlier), ERA).unwrap();
        let pair = crate::failover::evidence::Pair {
            key: held.attach_key(host(earlier)).unwrap(),
            ..crate::failover::evidence_tests::pair(0x33, 3, 3)
        };
        held.pairs.push(RecordedPair {
            host: host(earlier),
            attach: paired,
            pair,
            limits: None,
        });
        held.push(EventKind::Detach, host(earlier), ERA);
        held.push(EventKind::Attach, host(earlier), ERA);
        let entry = held.events.last_mut().unwrap();
        (entry.kind, entry.instance) = (kind, Some(own));
        let seq = entry.seq;
        assert_eq!(bound(&held, OWNER), None);
        assert_eq!(bound(&held, third), None);
        assert!(held.latest(host(absent)).is_none());
        assert!(held.records_pair_of(host(earlier)));
        assert!(held.live(host(left)).is_none() && !held.records_pair_of(host(left)));
        (seeded_with(held), seq)
    };
    let exchanged = [peer(OWNER, other), peer(third, own)];
    let alone = [peer(OWNER, other)];
    let held_back = Err(ReconcileError::Conflict);

    let (store, seq) = scene(EventKind::Gone);
    let free = Ok((seq, own));
    let relisted = |rows: &[Peer], stated: &[Peer]| {
        reconciler(&store)
            .relisted(
                ZONE,
                &shard_held(&store),
                active,
                host(earlier),
                rows,
                stated,
                stated,
            )
            .map(|witness| (witness.seq(), witness.instance()))
    };
    assert_eq!(relisted(&exchanged, &[]), held_back);
    assert_eq!(relisted(&exchanged, &[peer(third, other)]), free);
    let both = [peer(OWNER, own), peer(third, other)];
    assert_eq!(relisted(&exchanged, &both), held_back);
    assert_eq!(relisted(&alone, &[]), free);
    assert_eq!(relisted(&alone, &[peer(OWNER, own)]), held_back);
    assert_eq!(relisted(&alone, &[peer(absent, own)]), free);
    assert_eq!(relisted(&alone, &[peer(left, own)]), free);
    assert_eq!(relisted(&alone, &[peer(earlier, own)]), free);
    let split = |rows: &[Peer], fresh: &[Peer], last: &[Peer]| {
        let record = shard_held(&store);
        let witness =
            reconciler(&store).relisted(ZONE, &record, active, host(earlier), rows, fresh, last);
        witness.map(|witness| (witness.seq(), witness.instance()))
    };
    assert_eq!(split(&alone, &[], &[peer(OWNER, own)]), held_back);
    assert_eq!(split(&alone, &[peer(OWNER, own)], &[]), free);
    assert_eq!(split(&exchanged, &[], &[peer(third, other)]), held_back);
    assert_eq!(split(&exchanged, &[peer(third, other)], &[]), free);

    let (store, seq) = scene(EventKind::Ended);
    let free = Ok((seq, own));
    let detachable = |rows: &[Peer], stated: &[Peer]| {
        reconciler(&store)
            .detachable(
                ZONE,
                &shard_held(&store),
                active,
                host(earlier),
                rows,
                stated,
            )
            .map(|witness| (witness.seq(), witness.instance()))
    };
    assert_eq!(detachable(&alone, &[]), free);
    assert_eq!(detachable(&alone, &[peer(OWNER, own)]), held_back);
    assert_eq!(detachable(&alone, &[peer(absent, own)]), free);
    assert_eq!(detachable(&alone, &[peer(left, own)]), free);
    assert_eq!(detachable(&alone, &[peer(earlier, own)]), free);
    assert_eq!(detachable(&exchanged, &[]), held_back);
    assert_eq!(detachable(&exchanged, &[peer(third, other)]), held_back);
    assert_eq!(detachable(&exchanged, &both), held_back);
}
