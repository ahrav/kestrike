//! These tests exercise successive owners of s2's retained volume over the production host agents, standby
//! processes and restarts: an isolated old owner, the old host returning before and after its successor's takeover
//! commits, a successor stopped after its ownership write on either side of its reservation preempt, and recovery by
//! a third host.

use super::degraded_tests::{failed_at, judged, unrun};
use super::hosts;
use super::oracles;
use super::repair_tests::planted;
use super::restarting::{Ending, Incarnation};
use super::successive::{Cell, STOP_STATUS};
use super::volume_tests::passing;
use super::*;
use crate::failover::serving::Cause;
use crate::net::ownership::Shard;
use crate::storage::store::Key;

const H0: u64 = 1001;
const H3: u64 = 1004;
const H5: u64 = 1006;
const SHARD: u32 = hosts::TAKEN as u32 + 1;

fn of_shard(report: &Report) -> Vec<&Incarnation> {
    let incarnations = report.degraded.restarts.incarnations.iter();
    incarnations.filter(|of| of.shard == SHARD).collect()
}

fn served(of: &Incarnation) -> Option<Tenure> {
    match of.ending {
        Ending::Tenure { tenure, .. } => Some(tenure),
        _ => None,
    }
}

/// Sets `report`'s whole-run request counts to the sums of its incarnations' requests, and the snapshots of its store
/// windows to the requests of the incarnations before them (`respan`), after an alteration that changed a request
/// or removed an incarnation, so the alteration alone decides the judgment.
fn retotal(report: &mut Report) {
    let mut totals = std::collections::BTreeMap::new();
    for of in &report.degraded.restarts.incarnations {
        for (key, sent) in &of.sent {
            let sum: &mut crate::storage::store::sim::Sent =
                totals.entry((of.actor, *key)).or_default();
            sum.reads = sum.reads.saturating_add(sent.reads);
            sum.writes = sum.writes.saturating_add(sent.writes);
            sum.stopped = sum.stopped.saturating_add(sent.stopped);
        }
    }
    report.degraded.restarts.totals = totals.into_iter().collect();
    super::degraded_tests::respan(report);
}

/// Whether `witness` reads unreached in `report`, whatever the judgment says of it.
fn unreached(report: &Report, witness: &'static str) -> bool {
    let cell = report.config.scenario.successive_cell();
    let cell = cell.expect("a successive cell");
    oracles::successive_witnesses(report, cell).contains(&(false, witness))
}

/// Exchanges the stories of shards `a` and `b` in `report`: their record versions with their store versions,
/// activations, incarnations with
/// their requests and the replies to their reads, logged takeovers with the witnesses addressed for them, and
/// recoveries, each kept on its own shard's key, volume and placement.
fn exchanged(report: &mut Report, a: u32, b: u32) {
    use crate::storage::store::Key;
    let row = |report: &Report, shard: u32| {
        let mut cells = report.shards.iter();
        cells
            .position(|cell| cell.placement.shard.get() == shard)
            .expect("a placed shard")
    };
    let (at_a, at_b) = (row(report, a), row(report, b));
    let (key_a, key_b) = (
        report.shards[at_a].placement.shard,
        report.shards[at_b].placement.shard,
    );
    let (on_a, on_b) = (
        report.shards[at_a].placement.volume,
        report.shards[at_b].placement.volume,
    );
    let other = |shard: crate::net::ownership::Shard| match shard {
        shard if shard == key_a => key_b,
        shard if shard == key_b => key_a,
        shard => shard,
    };
    let moved = |volume: crate::failover::records::VolumeId| match volume {
        volume if volume == on_a => on_b,
        volume if volume == on_b => on_a,
        volume => volume,
    };
    for (shard, versions) in &mut report.evidence.histories {
        *shard = other(*shard);
        for version in versions.iter_mut() {
            (version.shard, version.active) = (other(version.shard), moved(version.active));
        }
    }
    for (shard, _) in &mut report.evidence.shard_versions {
        *shard = other(*shard);
    }
    for (shard, ..) in &mut report.evidence.activations {
        *shard = other(*shard);
    }
    for of in &mut report.degraded.restarts.incarnations {
        let shard = crate::net::ownership::Shard::new(of.shard).expect("a shard");
        (of.shard, of.volume) = (other(shard).get(), moved(of.volume));
        if let Some(reply) = of.replied.as_mut() {
            (reply.shard, reply.active) = (other(reply.shard), moved(reply.active));
        }
        for (key, _) in &mut of.sent {
            *key = match *key {
                Key::Shard(shard) => Key::Shard(other(shard)),
                Key::Volume(volume) => Key::Volume(moved(volume)),
                Key::Page(shard, page) => Key::Page(other(shard), page),
                key => key,
            };
        }
    }
    let renamed = |shard: u32| {
        let shard = crate::net::ownership::Shard::new(shard).expect("a shard");
        other(shard).get()
    };
    for attempt in &mut report.hosts.takeovers {
        attempt.shard = renamed(attempt.shard);
    }
    for (_, _, shard, _) in &mut report.hosts.addressed_witnesses {
        *shard = renamed(*shard);
    }
    let recoveries = std::mem::take(&mut report.shards[at_a].recoveries);
    let recoveries = std::mem::replace(&mut report.shards[at_b].recoveries, recoveries);
    report.shards[at_a].recoveries = recoveries;
    retotal(report);
}

/// `unpublished` removes all Publish evidence for `shard` and restores the preceding checkpoint in each affected
/// history version.
fn unpublished(report: &mut Report, shard: u32) {
    for tenure in hosts::publishers(report, shard) {
        hosts::carried(report, shard, tenure, None);
    }
}

/// One read of a record, as an altered report adds it to an incarnation's requests.
fn foreign_read() -> crate::storage::store::sim::Sent {
    crate::storage::store::sim::Sent {
        reads: 1,
        ..Default::default()
    }
}

/// Sets the reply of each incarnation of shard `shard` that holds one to the last version of the shard's record at
/// the count the incarnation read, where the history holds a version at that count: the replies a store that held
/// the report's versions returns. An alteration of a version or of a count is then judged by the clause that reads
/// it, and not by a reply's equality with the version it was.
fn reread(report: &mut Report, shard: u32) {
    let histories = report.evidence.histories.iter();
    let versions: Vec<_> = histories
        .filter(|(of, _)| of.get() == shard)
        .flat_map(|(_, versions)| versions.iter().copied())
        .collect();
    for of in &mut report.degraded.restarts.incarnations {
        let read = versions.iter().rfind(|version| version.attempts == of.from);
        if let (true, Some(reply), Some(read)) = (of.shard == shard, of.replied.as_mut(), read) {
            *reply = *read;
        }
    }
}

/// s2's activations as tenure and host, its boot tenure first.
fn activated(report: &Report) -> Vec<(Tenure, u64)> {
    let activations = report.evidence.activations.iter();
    let of_shard = activations.filter(|(of, ..)| of.get() == SHARD);
    of_shard
        .map(|(_, tenure, host, _)| (*tenure, host.get()))
        .collect()
}

/// s2's record versions as owner and attempt count.
fn owners(report: &Report) -> Vec<(u64, u32)> {
    let histories = report.evidence.histories.iter();
    let (_, versions) = histories
        .into_iter()
        .find(|(of, _)| of.get() == SHARD)
        .expect("s2's history");
    let mut owners: Vec<(u64, u32)> = versions
        .iter()
        .map(|record| (record.owner.get(), record.attempts))
        .collect();
    owners.dedup();
    owners
}

/// Every recovery of s2 after its boot tenure swept its whole retained set: its host and its sweep.
fn warm(report: &Report) -> Vec<u64> {
    let recoveries = report.shards[hosts::TAKEN].recoveries.iter().skip(1);
    recoveries
        .map(|of| {
            let swept = of
                .sweep
                .is_some_and(|(found, kept)| found == kept && found > 0);
            assert!(swept, "{of:?}");
            of.host.get()
        })
        .collect()
}

fn taken(report: &Report) -> Vec<(u32, u64)> {
    let mut taken: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    taken.sort_unstable();
    taken
}

/// One turn of a tenure's serving duties that names `Exit::Stopped` where its duties acknowledged a key and named
/// no exit of their own: a turn that acknowledges and ends its tenure.
fn acknowledging_turn_ends(serving: &mut super::super::Serving<'_>) -> Option<crate::host::Exit> {
    let exit = actors::duties(serving);
    let duties = serving.duties.as_ref();
    let acknowledged = duties.is_some_and(|duties| !duties.acknowledged().is_empty());
    if exit.is_some() || !acknowledged {
        return exit;
    }
    serving.duty_exit = Some(crate::host::Exit::Stopped);
    serving.duty_exit.clone()
}

/// The control of the acknowledgment loop's reading, which `Fleet::successive_deposed` takes "acknowledged
/// nothing" from. s0's boot tenure holds two INVALIDATEs of object 1, one of its version and one of 17 to 30, and the
/// turn whose duties adopt that coverage write's commit names an exit as well. The loop reads that turn's
/// acknowledgments ahead of the break on its exit: it answers that the INVALIDATE was acknowledged, records its event
/// once, and records the versions of each of the two entries once. A loop that breaks on the exit first reads nothing
/// of that turn and answers that nothing was acknowledged.
#[test]
fn a_turn_that_acknowledges_the_held_invalidate_and_names_an_exit_reads_as_acknowledged() {
    use super::super::{CacheVersion, Cover, Event, Interval, hold, hold_order};
    use super::driven::driven;
    use crate::host::Exit;
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |_| {},
        |mut fleet| {
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            let world = &mut fleet.fleet.cells[0].world;
            assert!(
                duties_opened(serving, &mut actors::duties),
                "the duties' open"
            );
            assert_eq!(hold(serving, 1), Ok(true), "the hold removed object 1");
            let later = Interval::new(CacheVersion(17), CacheVersion(30));
            let key = crate::storage::warm_sim::object_key(1);
            hold_order::hold(serving, &key, later.expect("an ordered interval"));
            let before = world.events.len();
            let acknowledged = duties_acknowledged(world, serving, 1, &mut |_, serving| {
                acknowledging_turn_ends(serving)
            });
            assert_eq!(
                serving.duty_exit,
                Some(Exit::Stopped),
                "the acknowledging turn named the exit"
            );
            assert!(
                acknowledged,
                "the turn that named the exit acknowledged the held INVALIDATE"
            );
            let tenure = Some(serving.tenure);
            let events = &world.events[before..];
            let recorded = (events.iter())
                .filter(|event| matches!(event, Event::Invalidate { n: 1, tenure: of } if *of == tenure))
                .count();
            assert_eq!(recorded, 1, "the INVALIDATE's event, once");
            let covered = events.iter().filter_map(|event| match event {
                Event::Covered {
                    n: 1,
                    tenure: of,
                    covers,
                } if *of == tenure => Some(*covers),
                _ => None,
            });
            let mut covered: Vec<Cover> = covered.collect();
            covered.sort_by_key(|covers| covers.contains(Some(30)));
            let entries = [[0, 0], [17, 30]].map(|[lo, hi]| Cover::Range { lo, hi });
            assert_eq!(covered, entries, "the versions of each entry, once");
        },
    );
}

#[test]
fn an_isolated_old_owners_deposed_tenures_meet_reservation_conflict_and_acknowledge_nothing() {
    isolated_on(1);
}

pub(super) fn isolated_on(root: u64) {
    let report = passing(&Config::successive(root, Cell::Isolated));
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    let deposed = &report.degraded.successive.deposed;
    let shards: Vec<u32> = deposed.iter().map(|of| of.shard).collect();
    assert_eq!(shards, [1, 2, 3]);
    // s0's deposed tenure held its INVALIDATE first: its duties read the shard record, which names its successor,
    // and its authority withdrew on the recorded holder, with no request on a coverage page. s1's and s2's
    // offered their FILL first, whose device command met Reservation Conflict.
    let first = &deposed[0];
    let shard = Shard::new(first.shard).expect("a shard number");
    let paged =
        (first.requests.iter()).any(|(key, _)| matches!(key, Key::Page(of, _) if *of == shard));
    assert_eq!(
        (first.withdrawal, paged),
        (Some(Cause::RecordedHolder), false),
        "{first:?}"
    );
    let volume_reads: u64 = (first.requests.iter())
        .filter(|(key, _)| matches!(key, Key::Volume(_)))
        .map(|(_, sent)| sent.0)
        .sum();
    assert_eq!(
        (first.sent_on(Key::Shard(shard)), volume_reads),
        ((2, 0), 1),
        "the one view over the offer meets the volume record at the version of its successor's enrollment, so it \
         reads the shard record beside the volume record and once more: {first:?}"
    );
    for (at, of) in deposed.iter().enumerate() {
        assert_eq!(
            (of.published, of.acknowledged, of.changed()),
            (false, false, false),
            "{of:?}"
        );
        assert_eq!(of.held, at == 0, "{of:?}");
        assert!(at == 0 || of.conflicted >= 1, "{of:?}");
        // Each deposed tenure is its own shard's boot tenure.
        let boot = oracles::seeded_boot_of(&report, of.shard);
        assert_eq!(Some(of.tenure), boot.map(|(tenure, _)| tenure), "{of:?}");
    }
    assert_eq!(owners(&report), [(H0, 4), (H0, 5), (H5, 6)]);
    let [(boot, H0), (successor, H5)] = activated(&report)[..] else {
        panic!(
            "s2's boot tenure and its successor's: {:?}",
            activated(&report)
        );
    };
    assert_eq!(successor.a, boot.a + 2);
    assert_eq!(warm(&report), [H5]);
    let withdrawn: Vec<u32> = report
        .hosts
        .withdrawals
        .iter()
        .map(|(shard, _)| *shard)
        .collect();
    assert_eq!(withdrawn, [1, 2, 3]);
}

/// The deposed-stale-view cell on `root`: each deposed tenure's serving loop polls its owner before each duties
/// turn, and its duties act on the record view they took before the successor's write, with no shard-record read
/// and no Report over the offer, and the coverage write of the INVALIDATE they hold meets the page fence its
/// successor's takeover wrote: the authority withdraws on `NewerFence`, the duties end `Exit::Deposed`, and they
/// acknowledge nothing.
pub(super) fn stale_view_on(root: u64) {
    let config = Config::successive(root, Cell::StaleView);
    let ran = run_shared(&config).expect("a run inside the limits");
    assert_eq!(judged(&ran), None, "root {root}");
    let report = passing(&config);
    assert_eq!(taken(&report), [(1, H3), (2, H3), (3, H5)]);
    let deposed = &report.degraded.successive.deposed;
    let shards: Vec<u32> = deposed.iter().map(|of| of.shard).collect();
    assert_eq!(shards, [1, 2, 3]);
    for of in deposed {
        // The duties' requests over the offer: one read and one write of the INVALIDATE's coverage page 0, and none
        // on the shard's other page, page 1, or on its record.
        let shard = Shard::new(of.shard).expect("a shard number");
        assert_eq!(of.requests, [(Key::Page(shard, 0), (1, 1))], "{of:?}");
        assert_eq!((of.sent_on(Key::Shard(shard)), of.held), ((0, 0), true));
        // The authority's own cause: a fence on the INVALIDATE's coverage page 0, the session of its successor.
        let fence = super::degraded::fence_of(successor_of(&report, of.shard));
        // The store's history of that page ends at the deposed tenure's fence and then its successor's: the
        // coverage write of the offer committed no version.
        let own = super::degraded::fence_of(of.tenure);
        let history = page_fences(&report, of.shard);
        assert!(history.ends_with(&[own, fence]), "{history:?}: {of:?}");
        assert_eq!(
            of.withdrawal,
            Some(Cause::NewerFence { page: 0, fence }),
            "{of:?}"
        );
        assert_eq!(
            (of.published, of.acknowledged, of.changed(), of.conflicted),
            (false, false, false, 0),
            "{of:?}"
        );
    }
    assert_eq!(deposed[2].tenure, activated(&report)[0].0);
    assert_eq!(owners(&report), [(H0, 4), (H0, 5), (H5, 6)]);
    assert_eq!(warm(&report), [H5]);
    let withdrawn: Vec<u32> = report
        .hosts
        .withdrawals
        .iter()
        .map(|(shard, _)| *shard)
        .collect();
    assert_eq!(withdrawn, [1, 2, 3]);
    // The run's duty exits are the three deposed tenures', each `Exit::Deposed`: `hosts::unscripted_exit` also
    // passes `Rerun(RecordedHolder)` for a superseded tenure, the exit of a withdrawal through the Report.
    // Each closed under the record of its successor's attempt.
    let exits: Vec<_> = (deposed.iter())
        .map(|of| {
            let next = successor_of(&report, of.shard);
            let exit = crate::host::Exit::Deposed;
            (of.shard, of.tenure, exit, (next.g, next.a))
        })
        .collect();
    let closed: Vec<_> = (report.duties.exits.iter())
        .map(|(shard, tenure, exit, records)| (*shard, *tenure, exit.clone(), records.closed))
        .collect();
    assert_eq!(closed, exits);
}

/// The live control of the acknowledgment half of the deposed rule, on `root`: with each of the shard's coverage
/// pages written back to the fence it held before the successor's, every deposed tenure's coverage write commits, its
/// INVALIDATE is acknowledged, and the run fails `SUCCESSIVE_DEPOSED_ACK`.
pub(super) fn dropped_fence_on(root: u64) {
    let report = planted(
        Config::successive(root, Cell::StaleView),
        Plant::DroppedFence,
        0,
    );
    let deposed = &report.degraded.successive.deposed;
    assert_eq!(deposed.len(), 3, "{deposed:?}");
    for of in deposed {
        let shard = Shard::new(of.shard).expect("a shard number");
        assert_eq!(
            (of.held, of.acknowledged, of.withdrawal),
            (true, true, None),
            "{of:?}"
        );
        assert_eq!(of.sent_on(Key::Shard(shard)), (0, 0), "{of:?}");
        // From the successor's first version on, the page's history holds its fence, the plant's version and the
        // deposed tenure's committed write, the last two under the deposed tenure's session.
        let own = super::degraded::fence_of(of.tenure);
        let fence = super::degraded::fence_of(successor_of(&report, of.shard));
        let history = page_fences(&report, of.shard);
        let taken = history.iter().position(|&of| of == fence);
        assert_eq!(
            history[taken.expect("the successor's fence")..],
            [fence, own, own][..]
        );
    }
    assert_eq!(judged(&report), Some(oracles::SUCCESSIVE_DEPOSED_ACK));
}

/// `Fleet::fence_dropped` reads the `DroppedFence` plant as having changed the store where a coverage page's history
/// holds one of the write-backs of `Fleet::drop_fence`, and only there. Each case seeds the stale-view fleet, where
/// s0's coverage page 0 holds the empty page and then the seeded session's fence and its page 1 the empty page
/// alone, and reads no dropped fence before the plant. On the seeded pages the plant writes page 0 back to the empty
/// page's fence and page 1 not at all; a second call finds no page with a lower earlier fence and writes nothing;
/// and a write-back the store does not apply leaves the pages with no dropped fence. With a later fence on both
/// pages: two write-backs the store does not apply read no dropped fence; one applied beside one that is not reads
/// one, as the first of the two writes and as the second; and both applied read one. The store's history decides,
/// not its replies or the moment: two write-backs applied under an unknown reply read a dropped fence, two commit
/// replies for writes the store did not keep read none, a write-back held until the plant's next request reads
/// one, two held past the plant's last request read none until the store's next request applies them, and two the
/// store parks read none until their release.
#[test]
fn the_dropped_fence_plant_reads_planted_only_where_a_page_write_back_committed() {
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Outcome, Store, Write};
    let config = Config::successive(1, Cell::StaleView).hostile(Plant::DroppedFence, 0);
    // The fences of the committed versions of s0's two coverage pages, oldest first: the pages its record
    // declares, and every page of the shard the store holds.
    let fences = |fleet: &Fleet<'_>| -> [Vec<u64>; 2] {
        let shard = fleet.cells[0].placement.shard;
        let (of, pages) = fleet.page_fences().swap_remove(0);
        assert_eq!(of, shard);
        let store = fleet.store.0.borrow();
        let stored = store
            .keys()
            .filter(|key| matches!(key, Key::Page(of, _) if *of == shard));
        assert_eq!(stored.count(), pages.len());
        pages.try_into().expect("two pages")
    };
    // The seeded fleet, with a later fence committed on both of s0's pages when `raised`, and the pages' fences.
    let seeded = |raised: bool| {
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let fleet = seeded.expect("a recorded topology");
        let [page, other] = fences(&fleet);
        let [0, session] = page[..] else {
            panic!("the empty page and the seeded fence: {page:?}");
        };
        assert!(session > 0 && other == [0], "{session} {other:?}");
        let mut pages = [page, other];
        for page in [0, 1].into_iter().filter(|_| raised) {
            let key = Key::Page(fleet.cells[0].placement.shard, page);
            let last = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored page");
            let value = CoveragePage {
                fence: session + 2,
                ..CoveragePage::decode(&last.value).expect("a page")
            };
            let write = Write::Exact {
                expect: last.version,
                value: value.encode(),
            };
            let outcome = fleet.store.clone().write(&key, &write);
            assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
            pages[usize::from(page)].push(session + 2);
        }
        assert_eq!(fences(&fleet), pages);
        assert!(!fleet.fence_dropped(), "a dropped fence before the plant");
        (fleet, pages)
    };
    // `pages` with each page of `written` written back: behind its last version, the fence of its latest earlier
    // version below that one's, the seeded session's on a raised page 0 and the empty page's otherwise.
    let behind = |pages: &[Vec<u64>; 2], written: &[usize]| {
        let mut pages = pages.clone();
        for &page in written {
            let last = *pages[page].last().expect("a version");
            let earlier = pages[page].iter().rev().find(|fence| **fence < last);
            let earlier = *earlier.expect("a lower earlier fence");
            pages[page].push(earlier);
        }
        pages
    };
    // The plant on the seeded pages: page 0 written back, and nothing at the second call.
    let (mut fleet, pages) = seeded(false);
    fleet.drop_fence(0);
    assert!(fleet.fence_dropped(), "page 0 written back");
    assert_eq!(fences(&fleet), behind(&pages, &[0]));
    fleet.drop_fence(0);
    assert_eq!(fences(&fleet), behind(&pages, &[0]), "a second write-back");
    // Each case: the pages' start, the arms of the plant's writes, and the pages written back when the plant
    // returns, with a dropped fence read exactly where that list holds a page.
    let unknown = [Arm::Timeout { commit: true }, Arm::Failure { commit: true }];
    let cases: [(bool, &[Arm], &[usize]); 9] = [
        (false, &[Arm::Unavailable], &[]),
        (true, &[Arm::Unavailable, Arm::Unavailable], &[]),
        (true, &[Arm::Unavailable], &[1]),
        (true, &[Arm::Pass, Arm::Unavailable], &[0]),
        (true, &[], &[0, 1]),
        (true, &unknown, &[0, 1]),
        (true, &[Arm::LostWrite, Arm::LostWrite], &[]),
        (true, &[Arm::Delay], &[0, 1]),
        (true, &[Arm::Delay, Arm::Delay], &[]),
    ];
    for (raised, arms, written) in cases {
        let (mut fleet, pages) = seeded(raised);
        for arm in arms {
            fleet.store.schedule(*arm);
        }
        fleet.drop_fence(0);
        assert_eq!(fleet.fence_dropped(), !written.is_empty(), "{arms:?}");
        assert_eq!(fences(&fleet), behind(&pages, written), "{arms:?}");
    }
    // Two write-backs the store holds past the plant's last request: its next request applies both.
    let (mut fleet, pages) = seeded(true);
    fleet.store.schedule(Arm::Delay);
    fleet.store.schedule(Arm::Delay);
    fleet.drop_fence(0);
    assert!(!fleet.fence_dropped(), "two write-backs held");
    let shard = fleet.cells[0].placement.shard;
    assert!(fleet.store.clone().read(&Key::Page(shard, 0)).is_ok());
    assert!(fleet.fence_dropped(), "two held write-backs applied");
    assert_eq!(fences(&fleet), behind(&pages, &[0, 1]));
    // Two write-backs the store parks: a request leaves them parked, and their release applies both.
    let (mut fleet, pages) = seeded(true);
    fleet.store.schedule(Arm::Hold);
    fleet.store.schedule(Arm::Hold);
    fleet.drop_fence(0);
    assert!(fleet.store.clone().read(&Key::Page(shard, 0)).is_ok());
    assert!(!fleet.fence_dropped(), "two write-backs parked");
    assert_eq!(fences(&fleet), pages);
    let released = fleet.store.release();
    assert!(
        matches!(released[..], [Outcome::Committed(_), Outcome::Committed(_)]),
        "{released:?}"
    );
    assert!(fleet.fence_dropped(), "two parked write-backs released");
    assert_eq!(fences(&fleet), behind(&pages, &[0, 1]));
}

/// A stale-view offer under `DroppedFence` reads planted from the store's page histories, not from the plant being
/// armed. On the booted stale-view fleet with no script, s0's serving tenure is offered as
/// `Fleet::successive_deposed` offers a deposed one, with no takeover before the offer, and the fleet reads no
/// dropped fence before it. Where the store gives neither write-back a reply, both pages end under the tenure's
/// session, the tenure's INVALIDATE is acknowledged and the fleet reads no dropped fence. Where the store gives the
/// first write-back alone no reply, page 0 ends under the tenure's session and the INVALIDATE is acknowledged, as
/// in that case, and the fleet reads a dropped fence: the write-back of page 1 committed and that page ends at the
/// empty page's fence. Where both commit, the fleet reads a dropped fence, page 0 ends below the tenure's session
/// and the INVALIDATE, whose coverage write meets that fence, is unacknowledged. Where the store holds both
/// write-backs past the plant's last request, the offer's first request applies them, and the offer reads as where
/// both commit.
#[test]
fn a_dropped_fence_offer_reads_planted_only_where_a_write_back_of_the_plant_committed() {
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::store::sim::Arm;
    use std::cmp::Ordering::{Equal, Less};
    // The arms of the plant's two write-backs, then what the offer reads: whether the fleet reads a dropped fence,
    // whether the INVALIDATE was acknowledged, page 0's last fence against the tenure's session, and whether page 1
    // ends at the empty page's fence.
    let cases: [(&[Arm], _); 4] = [
        (
            &[Arm::Unavailable, Arm::Unavailable],
            (false, true, Equal, false),
        ),
        (&[Arm::Unavailable], (true, true, Equal, true)),
        (&[], (true, false, Less, true)),
        (&[Arm::Delay, Arm::Delay], (true, false, Less, true)),
    ];
    for (arms, read) in cases {
        let config = Config::successive(1, Cell::StaleView).hostile(Plant::DroppedFence, 0);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.faults = super::faults::Faults::new(Vec::new(), fleet.topology.members.len());
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut offered = None;
        let _ = fleet.play_script_with(draws, |fleet, live, _| {
            assert!(hosts::acknowledged_on_h0(fleet), "H0's boot workload");
            assert!(!fleet.fence_dropped(), "no offer yet");
            fleet.stale_report_answered(live, 0);
            let serving = live[0].take();
            live.push(serving);
            for arm in arms {
                fleet.store.schedule(*arm);
            }
            fleet.successive_deposed(live, 0);
            let [of] = &fleet.degraded.successive.deposed[..] else {
                panic!("one offer: {:?}", fleet.degraded.successive.deposed);
            };
            // The fence of the last committed version of s0's coverage page `page`.
            let last = |page: u16| {
                let key = Key::Page(fleet.cells[0].placement.shard, page);
                let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored page");
                CoveragePage::decode(&item.value).expect("a page").fence
            };
            let own = super::degraded::fence_of(of.tenure);
            // Page 1 ends at the empty page's fence or, with no write-back committed, under the tenure's session.
            let other = last(1);
            assert!(own > 0 && [0, own].contains(&other), "{other} {own}");
            let pages = (last(0).cmp(&own), other == 0);
            assert!(of.held, "{of:?}");
            assert!(!fleet.planted, "the flag is read at the report");
            offered = Some((fleet.fence_dropped(), of.acknowledged, pages.0, pages.1));
            Err(Stopped::Stalled(Stall {
                identity: String::new(),
                shard: None,
                waited: "the test's end",
                round: fleet.round,
            }))
        });
        assert_eq!(offered, Some(read), "{arms:?}");
    }
}

/// A run under `DroppedFence` whose plant wrote no page back reads unplanted. The isolated cell deposes its tenures
/// with no stale-view offer, so the armed plant never writes: the report reads `planted` false and holds the page
/// fences of the legal run, in which fences rose on a page and none fell.
#[test]
fn a_run_whose_dropped_fence_plant_wrote_no_page_back_reads_unplanted() {
    let config = Config::successive(1, Cell::Isolated);
    let legal = run_shared(&config).expect("a run inside the limits");
    let report = run(&config.hostile(Plant::DroppedFence, 0)).expect("a run inside the limits");
    assert!(!report.planted, "{}", report.summary());
    assert_eq!(report.evidence.fences, legal.evidence.fences);
    let mut pages = report.evidence.fences.iter().flat_map(|(_, pages)| pages);
    assert!(pages.clone().all(|fences| fences.is_sorted()));
    assert!(pages.any(|fences| fences.first() < fences.last()));
}

/// A stale-view run under `DroppedFence` reads planted at its report. The plant writes the coverage pages of each
/// deposed tenure's shard back before the tenure's offer, no store fault meets those writes, and the report's page
/// fences hold a fence below the one before it.
#[test]
fn a_stale_view_run_under_the_dropped_fence_plant_reads_planted() {
    let config = Config::successive(1, Cell::StaleView).hostile(Plant::DroppedFence, 0);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    let mut pages = report.evidence.fences.iter().flat_map(|(_, pages)| pages);
    assert!(pages.any(|fences| !fences.is_sorted()));
}

/// The fences of the committed versions of page 0 of shard number `shard`, oldest first, from `report`'s evidence.
fn page_fences(report: &Report, shard: u32) -> &[u64] {
    let mut fences = report.evidence.fences.iter();
    let (_, pages) = fences
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's pages");
    &pages[0]
}

/// The tenure shard number `shard` activated after its first, from `report`'s activations.
fn successor_of(report: &Report, shard: u32) -> Tenure {
    let mut activated = (report.evidence.activations.iter()).filter(|(at, ..)| at.get() == shard);
    let (_, tenure, _, _) = activated.nth(1).expect("the shard's second activation");
    *tenure
}

/// A report of the deposed-stale-view cell built from the isolated cell's legal run `isolated`: its scenario names the
/// stale-view cell, and each deposed tenure held its INVALIDATE, sent one read and one write of its shard's coverage
/// page 0 and no request on its record, met no Reservation Conflict, saw no Report of its owner go out over the
/// offer and withdrew by the cause of a fence on page 0 that is its successor's session, and the run's duty exits
/// are one `Exit::Deposed` for each deposed tenure, named in a turn whose shard record named its successor's tenure
/// under another pair's reservation and closed under that tenure, as the live cell's run logs them. The live runs
/// are on the scheduled row.
fn stale_view_of(isolated: &Report) -> Report {
    let mut report = isolated.clone();
    report.config.scenario = Scenario::Successive(Cell::StaleView);
    let successors: Vec<Tenure> = (report.degraded.successive.deposed.iter())
        .map(|of| successor_of(&report, of.shard))
        .collect();
    report.duties.exits.clear();
    for (of, next) in (report.degraded.successive.deposed.iter_mut()).zip(successors) {
        (of.published, of.held, of.acknowledged) = (false, true, false);
        let shard = Shard::new(of.shard).expect("a shard number");
        of.conflicted = 0;
        of.requests = vec![(Key::Page(shard, 0), (1, 1))];
        let fence = super::degraded::fence_of(next);
        of.withdrawal = Some(Cause::NewerFence { page: 0, fence });
        of.reports.1 = of.reports.0;
        // The exit's turn met the first version of the record that names the successor's tenure.
        let at = of.shard as usize - 1;
        let versions = report.evidence.histories[at].1.iter();
        let first = versions.into_iter().position(|version| {
            (version.generation.get(), u64::from(version.attempts) * 2) == (next.g, next.a)
        });
        let stored = &report.evidence.shard_versions[at].1;
        let records = ExitRecords {
            named: Some((next.g, next.a)),
            held_by_other: true,
            version: first.map(|first| stored[first]),
            closed: (next.g, next.a),
            roll_due: false,
            fenced: None,
            withdrawal: of.withdrawal,
            lapse_verified: false,
        };
        let exit = crate::host::Exit::Deposed;
        (report.duties.exits).push((of.shard, of.tenure, exit, records));
    }
    report
}

/// A tenure with no serving duties takes no turn of the serving loop between two Reports
/// (`actors::duties_between_reports`), so its owner takes no poll there. A single-shard tenure runs no duties and
/// reports each round. Its device has answered the Report of its last round, which a poll at that round's time
/// would take, moving the authority's Report age. The turn names no exit and leaves the count of Reports the
/// tenure's table logged, the volume's ownership steps and the owner's authority report as they were.
#[test]
fn a_tenure_with_no_duties_takes_no_turn_between_two_reports() {
    use super::super::{World, c_host, honest, reports, serve_taken};
    let mut world = World::new(4, false);
    world.set_moving_clock(honest(0));
    serve_taken(&mut world, c_host(), |_, serving, _| {
        assert!(serving.duties.is_none(), "a tenure with duties");
        serving.device_round(serving.deposed());
        let submitted = reports(serving);
        let steps = serving.steps.borrow().list.clone();
        let authority = serving.owner.authority_report();
        assert_eq!(actors::duties_between_reports(serving), None);
        assert_eq!(reports(serving), submitted, "the turn submitted a Report");
        assert_eq!(serving.steps.borrow().list, steps);
        let after = serving.owner.authority_report();
        assert_eq!(after, authority, "the owner took a poll");
    });
}

/// A Report the predecessor's owner submits in its turn before a takeover's period lies outside the period's command
/// window. In the stale-view cell with no fault scripted, the reservation double of s2's volume delivers no
/// completion for one round, so s2's owner on H0 holds a Report in flight and submits none in that round. H5, s2's
/// standby, then takes a witness that lapsed: before its period, the owner's device answers the Report and the
/// owner's turn submits the one that fell due, under the owner's pair. The period logs no command of its own and
/// ends with no takeover attempt, and the fleet counts the lapse and no act on the witness, so the run fails no
/// host rule, `LAPSED_ACTED` among them.
#[test]
fn a_report_of_the_predecessors_turn_before_a_lapsed_period_is_no_act_of_the_period() {
    let (at, member) = (hosts::TAKEN, hosts::TAKER);
    let config = Config::successive(1, Cell::StaleView);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = super::faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let table = std::rc::Rc::clone(&fleet.cells[at].world.reservation);
        let submitted = table.borrow().reports();
        table.borrow_mut().budget = Some(0);
        fleet.turn(live);
        table.borrow_mut().budget = None;
        assert_eq!(
            table.borrow().reports(),
            submitted,
            "a Report behind one in flight"
        );
        let before = fleet.record_now(at);
        let lapsed = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: 0,
        };
        let logged = table.borrow().log.len();
        fleet.take_over(live, slots, member, (before.active, lapsed, 0))?;
        // The one command the table logged over the call is the predecessor's Report.
        let owner = live[at].as_ref().expect("s2's serving tenure").own;
        assert_eq!(super::owners::commands_since(&table, logged), ["report"]);
        assert_eq!(table.borrow().issuers[logged..], [owner]);
        let periods = &fleet.degraded.restarts.incarnations;
        let [period] = &periods[..] else {
            panic!("one incarnation, the lapsed period: {periods:?}");
        };
        assert!(period.takeover && period.commands.is_empty(), "{period:?}");
        assert!(fleet.log.takeovers.is_empty(), "{:?}", fleet.log.takeovers);
        Ok(())
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!((report.hosts.lapsed, report.hosts.lapsed_acted), (1, 0));
    let outcome = hosts::expected(&report);
    assert_eq!(outcome.rule(), None, "{outcome:?}");
}

#[test]
fn an_old_host_that_returns_before_the_takeover_commits_keeps_its_shard_and_one_that_returns_after_waits()
 {
    returning_on(1);
}

pub(super) fn returning_on(root: u64) {
    let report = passing(&Config::successive(root, Cell::Returning));
    let all = of_shard(&report);
    let restart = all
        .iter()
        .position(|of| of.host == H0 && !of.takeover)
        .expect("H0's restart of s2");
    let (refused, after) = all.split_at(restart);
    assert!(!refused.is_empty(), "H5's takeovers before H0's return");
    for of in refused.iter().chain(&after[1..]) {
        assert!(of.takeover && of.host == H5, "{of:?}");
        assert_eq!(of.commands, Vec::<&str>::new(), "{of:?}");
        assert!(served(of).is_none(), "{of:?}");
    }
    let returned = after[0];
    assert_eq!(returned.commands, ["report", "preempt", "report"]);
    // The outage healed before H5's last takeovers, whose reads of s2's record returned the record H0's bump wrote.
    let bumped = returned.returned.expect("H0's returned target");
    let seen = |of: &&Incarnation| {
        let replied = of.replied.as_ref().map(crate::failover::retire::Target::of);
        replied == Some(bumped)
    };
    assert!(after[1..].iter().any(seen), "{after:?}");
    let tenure = served(returned).expect("H0's restart serves s2");
    assert_eq!(tenure.a, 2 * (u64::from(returned.from) + 1));
    assert_eq!(owners(&report), [(H0, 4), (H0, 5), (H0, 6)]);
    assert_eq!(activated(&report)[1..], [(tenure, H0)]);
    assert_eq!(warm(&report), [H0]);
    let incarnations = &report.degraded.restarts.incarnations;
    for shard in [1, 2] {
        let waits = incarnations
            .iter()
            .filter(|of| of.shard == shard && of.host == H0);
        let waits: Vec<_> = waits.map(|of| (&of.ending, of.commands.len())).collect();
        assert_eq!(waits, [(&Ending::Unnamed, 0)], "s{shard}");
    }
    assert_eq!(taken(&report), [(1, H3), (2, H3)]);
}

#[test]
fn a_successor_stopped_after_its_ownership_write_on_either_side_of_its_preempt_recovers_through_its_next_incarnation()
 {
    for preempted in [false, true] {
        stopped_on(1, preempted);
    }
}

pub(super) fn stopped_on(root: u64, preempted: bool) {
    let report = passing(&Config::successive(root, Cell::Interrupted { preempted }));
    let all = of_shard(&report);
    let [stopped, next] = all[..] else {
        panic!("a takeover of s2 and its next incarnation: {all:?}");
    };
    assert!(stopped.takeover && !next.takeover);
    assert_eq!(stopped.commands, oracles::stopped_commands(preempted));
    let check = match preempted {
        false => crate::failover::report::RecoveryCheck::Preempt,
        true => crate::failover::report::RecoveryCheck::SecondReport,
    };
    assert_eq!(
        stopped.ending,
        Ending::Refused {
            check: Some(check),
            store: None,
            held: None,
        }
    );
    let [found] = &report.degraded.successive.found[..] else {
        panic!(
            "one stopped successor: {:?}",
            report.degraded.successive.found
        );
    };
    // The record the next incarnation finds is the takeover's committed write, and the table holds what the commands
    // before the failed one left: H0 holding beside H5's registration before the preempt, H5 alone after it.
    assert_eq!(
        (
            found.record.owner.get(),
            found.record.attempts,
            found.record.standby
        ),
        (H5, stopped.from + 1, None)
    );
    assert_eq!(found.shard, SHARD);
    assert_eq!(found.commands, stopped.commands);
    // The volume record enrolls the takeover's own pair for H5 and the predecessor's for H0.
    let enrolled = |host: u64| {
        let mut pairs = found.enrolled.iter();
        pairs.find(|(of, _)| *of == host).map(|(_, pair)| *pair)
    };
    assert_eq!(enrolled(H5), Some(found.own));
    assert!(enrolled(H0).is_some_and(|pair| pair != found.own));
    assert_eq!(next.from, found.record.attempts);
    match preempted {
        false => {
            assert_eq!(found.registered.len(), 2);
            assert_eq!(found.holder, found.registered.first().copied());
            assert_eq!(found.holder, enrolled(H0));
            assert!(found.registered.contains(&found.own));
        }
        true => {
            assert_eq!(found.registered, [found.own]);
            assert_eq!(found.holder, Some(found.own));
        }
    }
    assert_eq!(next.commands, oracles::resumed_commands(preempted));
    assert_eq!(
        oracles::resumed_commands(preempted)[1],
        if preempted { "preempt" } else { "lineage" }
    );
    let tenure = served(next).expect("the next incarnation serves s2");
    assert_eq!(tenure.a, 2 * (u64::from(next.from) + 1));
    let interrupted = report
        .degraded
        .successive
        .interrupted
        .expect("the stopped tenure");
    assert_eq!(interrupted.a, 2 * u64::from(found.record.attempts));
    assert_eq!(activated(&report)[1..], [(tenure, H5)]);
    assert_eq!(owners(&report), [(H0, 4), (H0, 5), (H5, 6), (H5, 7)]);
    assert_eq!(warm(&report), [H5]);
    assert_eq!(
        STOP_STATUS,
        crate::storage::device::DeviceStatus::Nvme(0x0C)
    );
}

/// The state a stopped takeover's next incarnation finds holds the reservation commands of that takeover's own
/// attempt: `Fleet::successive_stopped` reads the volume's command log from the offset its caller took when the
/// attempt's period started. On a seeded fleet of a stopped-successor cell, a refusal before the device failure is
/// armed reads nothing; the armed takeover's reading holds the commands logged since its offset; a second refusal
/// of s2's successor reads the commands since its own, later offset; and a refusal of another cell's takeover reads
/// that cell's table from that cell's offset. Each reading stays in the log, where the stopped-commands rule accepts
/// exactly one.
#[test]
fn a_stopped_takeover_s_found_state_holds_the_commands_of_its_own_attempt() {
    use crate::storage::ReservationCommand;
    let config = Config::successive(1, Cell::Interrupted { preempted: false });
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    let (at, member) = (hosts::TAKEN, hosts::TAKER);
    let (own, _) = fleet.cells[at].local_of(member).expect("s2's standby");
    let table = std::rc::Rc::clone(&fleet.cells[at].world.reservation);
    let logged = |reports: u64| {
        let mut table = table.borrow_mut();
        for not_before in 0..reports {
            table.log.push(ReservationCommand::Report { not_before });
            table.issuers.push(own);
        }
        table.log.len()
    };
    fleet.successive_stopped(at, member, own, 0);
    assert_eq!(fleet.degraded.successive.found, []);
    let armed = logged(1);
    fleet.successive_arm(at, member);
    assert_eq!(fleet.degraded.successive.armed, Some(armed));
    let second = logged(2);
    fleet.successive_stopped(at, member, own, armed);
    logged(1);
    fleet.successive_stopped(at, member, own, second);
    let commands = |fleet: &Fleet<'_>| -> Vec<(u32, Vec<&'static str>)> {
        let found = fleet.degraded.successive.found.iter();
        found
            .map(|found| (found.shard, found.commands.clone()))
            .collect()
    };
    assert_eq!(
        commands(&fleet),
        [(SHARD, vec!["report", "report"]), (SHARD, vec!["report"])]
    );
    // Another cell's table is shorter than the armed offset, which is an offset of s2's table alone.
    let other = fleet.cells[0].placement.standby;
    let (pair, _) = fleet.cells[0].local_of(other).expect("s0's standby");
    let from = fleet.cells[0].world.reservation.borrow().log.len();
    assert!(from < armed);
    fleet.successive_stopped(0, other, pair, from);
    assert_eq!(commands(&fleet)[2..], [(1, Vec::new())]);
}

#[test]
fn a_third_host_recovers_the_volume_warm_after_its_first_two_owners_are_lost() {
    third_host_on(1);
}

pub(super) fn third_host_on(root: u64) {
    let report = passing(&Config::successive(root, Cell::ThirdHost));
    let hosts: Vec<u64> = activated(&report).iter().map(|(_, host)| *host).collect();
    let [H0, H5, third] = hosts[..] else {
        panic!("s2 on H0, H5 and a third host: {hosts:?}");
    };
    assert!(third != H0 && third != H5);
    assert_eq!(warm(&report), [H5, third]);
    let all = of_shard(&report);
    assert!(
        all.iter()
            .all(|of| of.takeover && (of.host == H5 || of.host == third)),
        "{all:?}"
    );
    let serving: Vec<u64> = (all.iter())
        .filter(|of| served(of).is_some())
        .map(|of| of.host)
        .collect();
    assert_eq!(serving, [H5, third], "{all:?}");
    let marked = |predecessor: u64| {
        (report.recon.outcomes.iter())
            .find(|row| {
                use crate::failover::zone_loop::plan::Step;
                let fenced = matches!(row.step, Step::ReleaseAttach { shard, host } if (shard.get(), host.get()) == (SHARD, predecessor));
                fenced && row.advanced()
            })
            .map(|row| row.round)
            .expect("the fence's mark of the predecessor's entry on s2")
    };
    for (predecessor, successor) in [(H0, H5), (H5, third)] {
        let marked = marked(predecessor);
        let of_successor: Vec<&Incarnation> = (all.iter().copied())
            .filter(|of| of.host == successor)
            .collect();
        let (taken, waited) = of_successor
            .split_last()
            .expect("the successor's takeovers");
        assert!(
            !waited.is_empty()
                && waited.iter().all(|of| {
                    of.round <= marked && matches!(of.ending, Ending::Refused { .. })
                })
                && served(taken).is_some()
                && taken.round > marked,
            "host {successor}'s takeovers of s2 end with no tenure while its step 1 waits for the fence's mark of host \
             {predecessor}'s entry at round {marked}, and the takeover after the mark serves: {of_successor:?}"
        );
    }
    let owners: Vec<u64> = owners(&report).iter().map(|(owner, _)| *owner).collect();
    let mut changes = owners.clone();
    changes.dedup();
    assert_eq!(changes, [H0, H5, third]);
    // The loop named the third host standby of s2 after boot, on a census slot it reserved, so the cell's credit
    // reads F4 with its reservation and coverage witnesses: a copy of the report with no reservation counted, and
    // one whose census never covered the zone's named standbys, each judged again, earns no credit.
    let named = report.recon.designations.iter();
    let named: Vec<u64> = (named.filter(|named| named.shard == SHARD))
        .map(|named| named.host)
        .collect();
    assert!(named.contains(&third), "{named:?}");
    assert!(report.config.scenario.judges("census cap"));
    assert_eq!(report.verdicts.census, Some(Verdict::Pass));
    let rejudged = |alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        report.verdicts = report.judged();
        report.credit()
    };
    assert_eq!(rejudged(&|_| {}), Verdict::Pass);
    assert_eq!(
        rejudged(&|report| report.recon.reservations = 0),
        Verdict::Unrun(oracles::NO_RESERVATION)
    );
    assert_eq!(
        rejudged(&|report| report.recon.covered.clear()),
        Verdict::Unrun(oracles::NO_COVERAGE)
    );
}

#[test]
fn each_successive_rule_fails_an_altered_report_and_each_witness_needs_its_event() {
    let texts = [
        (
            oracles::SUCCESSIVE_TWO_WINNERS,
            "two competing writes of a shard record won: its owner changed at a version whose attempt is not above the version before it, a version's attempt is below the version before it, or a shard has other than one record history",
        ),
        (
            oracles::SUCCESSIVE_DEPOSED_ACK,
            "a deposed tenure published a FILL or acknowledged an INVALIDATE after its successor's preempt",
        ),
        (
            oracles::SUCCESSIVE_STALE,
            "a deposed tenure's device command after its successor's preempt changed the volume's media",
        ),
        (
            oracles::SUCCESSIVE_LOSER,
            "an incarnation of a host other than the last owner the shard record names logged a reservation command or returned a tenure after the old host's crash",
        ),
        (
            oracles::SUCCESSIVE_STOPPED,
            "a stopped-successor cell's run holds other than one takeover of s2 that returned no tenure, or that takeover ended other than refused at its cell's check, logged reservation commands other than those through the one its device failed, or its next incarnation found other records or another table than those commands left",
        ),
        (
            oracles::SUCCESSIVE_INTERRUPTED,
            "the shard activated a tenure other than the one its successor's next incarnation returned, or that incarnation did not bump the takeover's record once through its arm's commands",
        ),
        (
            oracles::SUCCESSIVE_COLD,
            "a successor recovered s2 other than warm, or on a generation or volume other than its boot owner's",
        ),
        (
            oracles::SUCCESSIVE_MINTED,
            "an incarnation returned a tenure of s2 that s2 did not activate, that no version of its record names or that no bump of a record naming its host by that incarnation through its arm's commands produced, an incarnation of s2 ended with a tenure the fleet dropped, or ended with no tenure and logged a returned target, s2's record ends at another target than the last one returned, s2 activated a tenure after its boot tenure that no incarnation returned or activated one twice, or s2 did not activate its seeded boot tenure once and first",
        ),
        (
            oracles::SUCCESSIVE_SEEDED,
            "a successive cell's report holds a shape the fleet's shape check refuses, or a shard row of it holds another placement than its layout gives its index, or another owner or standby host than the layout gives the seeded members",
        ),
        (
            oracles::SUCCESSIVE_BOUND,
            "an owner process of a successive cell sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, an incarnation names another host than its store actor's, or the returning cell's report holds other windows over H5's owner process than its script's one store outage, closed",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let altered = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        judged(&report)
    };
    assert_eq!(judged(&isolated), None);
    fn s2(report: &mut Report) -> &mut Vec<crate::failover::records::ShardRecord> {
        let histories = report.evidence.histories.iter_mut();
        let (_, versions) = histories
            .into_iter()
            .find(|(of, _)| of.get() == SHARD)
            .expect("s2");
        versions
    }
    assert_eq!(
        altered(&isolated, &|r| {
            let versions = s2(r);
            let mut twin = *versions.last().expect("a version");
            twin.owner = versions[0].owner;
            versions.push(twin);
        }),
        Some(oracles::SUCCESSIVE_TWO_WINNERS)
    );
    assert_eq!(
        altered(&isolated, &|r| r.degraded.successive.deposed[2]
            .acknowledged = true),
        Some(oracles::SUCCESSIVE_DEPOSED_ACK)
    );
    // A shard row whose placement names another standby member than the small layout seeds.
    assert_eq!(
        altered(&isolated, &|r| r.shards[hosts::TAKEN].placement.standby = 4),
        Some(oracles::SUCCESSIVE_SEEDED)
    );
    assert_eq!(
        altered(&isolated, &|r| r.degraded.successive.deposed[0].published =
            true),
        Some(oracles::SUCCESSIVE_DEPOSED_ACK)
    );
    assert_eq!(
        altered(&isolated, &|r| r.degraded.successive.deposed[1].media.1
            [0] ^= 1),
        Some(oracles::SUCCESSIVE_STALE)
    );
    assert_eq!(
        altered(&isolated, &|r| {
            // A version of another generation between two of the last one: the record ends where it ended.
            let versions = s2(r);
            let last = *versions.last().expect("a version");
            let mut moved = last;
            moved.generation =
                crate::net::ownership::ShardGeneration::new(9).expect("a generation");
            versions.extend([moved, last]);
        }),
        Some(oracles::SUCCESSIVE_COLD)
    );
    assert_eq!(
        altered(&isolated, &|r| {
            let last = r.shards[hosts::TAKEN]
                .recoveries
                .last_mut()
                .expect("H5's recovery");
            last.sweep = last.sweep.map(|(found, kept)| (found, kept - 1));
        }),
        Some(oracles::SUCCESSIVE_COLD)
    );
    let missing = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        unrun(&report)
    };
    // The texts the isolated cell's two witnesses fail by, as a record that cites this control states them.
    let (conflict, offered) = (
        "witness reservation-conflict missing",
        "witness deposed-offered missing",
    );
    assert_eq!(
        (hosts::RESERVATION_CONFLICT, hosts::DEPOSED_OFFERED),
        (conflict, offered)
    );
    assert_eq!(
        missing(&isolated, &|r| {
            for of in &mut r.degraded.successive.deposed {
                of.conflicted = 0;
            }
        }),
        Some(hosts::RESERVATION_CONFLICT)
    );
    assert_eq!(
        missing(&isolated, &|r| {
            r.degraded.successive.deposed.pop();
        }),
        Some(hosts::DEPOSED_OFFERED)
    );
    assert_eq!(
        missing(&isolated, &|r| r.degraded.successive.deposed[0].held =
            false),
        Some(hosts::DEPOSED_OFFERED)
    );
    let stale = stale_view_of(&isolated);
    assert_eq!(judged(&stale), None);
    assert_eq!(unrun(&stale), None);
    assert_eq!(
        altered(&stale, &|r| r.degraded.successive.deposed[0].acknowledged =
            true),
        Some(oracles::SUCCESSIVE_DEPOSED_ACK)
    );
    assert_eq!(
        altered(&stale, &|r| r.degraded.successive.deposed[1].media.1[0] ^=
            1),
        Some(oracles::SUCCESSIVE_STALE)
    );
    // A deposed tenure whose authority names no withdrawal, one withdrawn through its Report, one withdrawn by a
    // fence other than its successor's session, here its own, and one by a fence on another page.
    let own = super::degraded::fence_of(stale.degraded.successive.deposed[1].tenure);
    let stale_fence = Cause::NewerFence {
        page: 0,
        fence: own,
    };
    // The successor's fence on page 1, the shard's other coverage page, in place of the INVALIDATE's page 0.
    let Some(Cause::NewerFence { fence, .. }) = stale.degraded.successive.deposed[1].withdrawal
    else {
        panic!("the built report's cause");
    };
    let other_page = Cause::NewerFence { page: 1, fence };
    let causes = [
        None,
        Some(Cause::RecordedHolder),
        Some(stale_fence),
        Some(other_page),
    ];
    for cause in causes {
        assert_eq!(
            missing(&stale, &|r| r.degraded.successive.deposed[1].withdrawal =
                cause),
            Some(hosts::DEPOSED_FENCED),
            "{cause:?}"
        );
    }
    // A deposed entry of a tenure other than its shard's first activation.
    assert_eq!(
        missing(&stale, &|r| r.degraded.successive.deposed[2].tenure.a += 2),
        Some(hosts::DEPOSED_FENCED)
    );
    // A second activation of s0 that no takeover of s0 returned, with the deposed tenure's cause at that
    // activation's fence and every version of s0's coverage pages that carried the successor's fence at it: the
    // fence is bound to the tenure a takeover of the shard returned.
    assert_eq!(judged(&stale), None);
    let unreturned = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[0].shard;
        let mut activated =
            (r.evidence.activations.iter_mut()).filter(|(at, ..)| at.get() == shard);
        let (_, tenure, _, _) = activated.nth(1).expect("s0's second activation");
        let returned = *tenure;
        let was = super::degraded::fence_of(*tenure);
        tenure.a += 2;
        let fence = super::degraded::fence_of(*tenure);
        hosts::carried(r, shard, returned, None);
        r.degraded.successive.deposed[0].withdrawal = Some(Cause::NewerFence { page: 0, fence });
        for of in pages_of(r, 0).iter_mut().flatten() {
            if *of == was {
                *of = fence;
            }
        }
    };
    assert_eq!(missing(&stale, &unreturned), Some(hosts::DEPOSED_FENCED));
    // The duties' request evidence over the offer names a read of the shard's record, on a key of its own and
    // beside a write on that key.
    let key_of =
        |of: &successive::Deposed| Key::Shard(Shard::new(of.shard).expect("a shard number"));
    let read = |r: &mut Report| {
        let of = &mut r.degraded.successive.deposed[2];
        of.requests.push((key_of(of), (1, 0)));
    };
    assert_eq!(missing(&stale, &read), Some(hosts::DEPOSED_FENCED));
    let read_twice = |r: &mut Report| {
        let of = &mut r.degraded.successive.deposed[2];
        of.requests
            .extend([(key_of(of), (0, 1)), (key_of(of), (1, 0))]);
    };
    assert_eq!(missing(&stale, &read_twice), Some(hosts::DEPOSED_FENCED));
    // A write of the shard's record with no read of it is a request outside coverage page 0.
    let wrote = |r: &mut Report| {
        let of = &mut r.degraded.successive.deposed[2];
        of.requests.push((key_of(of), (0, 1)));
    };
    assert_eq!(missing(&stale, &wrote), Some(hosts::DEPOSED_FENCED));
    // The request evidence holds no coverage write of page 0: none at all, a read alone, and a write of another
    // shard's page.
    let unsent = |r: &mut Report| r.degraded.successive.deposed[2].requests.clear();
    assert_eq!(missing(&stale, &unsent), Some(hosts::DEPOSED_FENCED));
    let unwritten = |r: &mut Report| r.degraded.successive.deposed[2].requests[0].1 = (1, 0);
    assert_eq!(missing(&stale, &unwritten), Some(hosts::DEPOSED_FENCED));
    let elsewhere = |r: &mut Report| {
        let other = Shard::new(r.degraded.successive.deposed[0].shard).expect("a shard number");
        r.degraded.successive.deposed[2].requests[0].0 = Key::Page(other, 0);
    };
    assert_eq!(missing(&stale, &elsewhere), Some(hosts::DEPOSED_FENCED));
    // The offers' requests exceed the writes the duties sent over the run, and their sum overflows.
    let writes = stale.duties.writes;
    let beyond = |r: &mut Report| r.degraded.successive.deposed[2].requests[0].1 = (1, writes);
    assert_eq!(missing(&stale, &beyond), Some(hosts::DEPOSED_FENCED));
    let overflowing =
        |r: &mut Report| r.degraded.successive.deposed[2].requests[0].1 = (1, u64::MAX);
    assert_eq!(missing(&stale, &overflowing), Some(hosts::DEPOSED_FENCED));
    // The committed versions of the shard's coverage page 0 (`Evidence::fences`), the store's own history: a
    // version under the deposed tenure's session after its successor's fence, which is a coverage write of the
    // deposed tenure that committed; a history that ends before the successor's fence; a history with no version of
    // the deposed tenure's session; and a shard with no page history.
    fn page_of(r: &mut Report, at: usize) -> &mut Vec<u64> {
        &mut pages_of(r, at)[0]
    }
    fn pages_of(r: &mut Report, at: usize) -> &mut Vec<Vec<u64>> {
        let shard = r.degraded.successive.deposed[at].shard;
        let mut fences = r.evidence.fences.iter_mut();
        let (_, pages) = fences
            .find(|(of, _)| of.get() == shard)
            .expect("the shard's pages");
        pages
    }
    let committed = |r: &mut Report| {
        let own = super::degraded::fence_of(r.degraded.successive.deposed[1].tenure);
        page_of(r, 1).push(own);
    };
    assert_eq!(missing(&stale, &committed), Some(hosts::DEPOSED_FENCED));
    let unfenced = |r: &mut Report| {
        page_of(r, 1).pop();
    };
    assert_eq!(missing(&stale, &unfenced), Some(hosts::DEPOSED_FENCED));
    let unserved = |r: &mut Report| {
        let own = super::degraded::fence_of(r.degraded.successive.deposed[1].tenure);
        page_of(r, 1).retain(|fence| *fence != own);
    };
    assert_eq!(missing(&stale, &unserved), Some(hosts::DEPOSED_FENCED));
    let unlisted = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[1].shard;
        r.evidence.fences.retain(|(of, _)| of.get() != shard);
    };
    assert_eq!(missing(&stale, &unlisted), Some(hosts::DEPOSED_FENCED));
    // A second history row of the shard beside its own, with a version under the deposed tenure's session after the
    // successor's fence; a row short of the pages the shard's record names; and that committed version on the
    // shard's other page.
    let doubled = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[1].shard;
        let own = super::degraded::fence_of(r.degraded.successive.deposed[1].tenure);
        let mut rows = r.evidence.fences.iter();
        let mut again = rows
            .find(|(of, _)| of.get() == shard)
            .expect("the shard's pages")
            .clone();
        again.1[0].push(own);
        r.evidence.fences.push(again);
    };
    assert_eq!(missing(&stale, &doubled), Some(hosts::DEPOSED_FENCED));
    let short = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[1].shard;
        let mut rows = r.evidence.fences.iter_mut();
        let (_, pages) = rows
            .find(|(of, _)| of.get() == shard)
            .expect("the shard's pages");
        assert_eq!(pages.len(), 2);
        pages.pop();
    };
    assert_eq!(missing(&stale, &short), Some(hosts::DEPOSED_FENCED));
    let other_page = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[1].shard;
        let own = super::degraded::fence_of(r.degraded.successive.deposed[1].tenure);
        let mut rows = r.evidence.fences.iter_mut();
        let (_, pages) = rows
            .find(|(of, _)| of.get() == shard)
            .expect("the shard's pages");
        pages[1].push(own);
    };
    assert_eq!(missing(&stale, &other_page), Some(hosts::DEPOSED_FENCED));
    // A deposed tenure other than the shard's boot tenure, with the shard's first activation and every page's
    // versions moved to it: the deposed tenure is bound to the first version of the shard's record history.
    let unseeded = |r: &mut Report| {
        let (shard, was) = {
            let of = &mut r.degraded.successive.deposed[0];
            let was = of.tenure;
            of.tenure.a -= 2;
            (of.shard, was)
        };
        let now = r.degraded.successive.deposed[0].tenure;
        let mut activated =
            (r.evidence.activations.iter_mut()).filter(|(at, ..)| at.get() == shard);
        activated.next().expect("s0's first activation").1 = now;
        let (was, now) = (
            super::degraded::fence_of(was),
            super::degraded::fence_of(now),
        );
        for fence in pages_of(r, 0).iter_mut().flatten() {
            if *fence == was {
                *fence = now;
            }
        }
    };
    assert_eq!(missing(&stale, &unseeded), Some(hosts::DEPOSED_FENCED));
    // A successor one attempt above the one the shard's record names: the takeover's counts, target and tenure,
    // the shard's second activation, the deposed tenure's cause and every page's versions all name it, and no
    // version of the shard's record does.
    let unwritten_successor = |r: &mut Report| {
        let shard = r.degraded.successive.deposed[0].shard;
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .find(|of| of.shard == shard && of.takeover);
        let taken = taken.expect("s0's takeover");
        (taken.from, taken.to) = (taken.from + 1, taken.to + 1);
        let target = taken.returned.as_mut().expect("the returned target");
        target.attempts += 1;
        let raised = super::owners::tenure_at(*target);
        let Ending::Tenure { tenure, .. } = &mut taken.ending else {
            panic!("the takeover's tenure");
        };
        let was = super::degraded::fence_of(*tenure);
        let written = *tenure;
        *tenure = raised;
        let mut activated =
            (r.evidence.activations.iter_mut()).filter(|(at, ..)| at.get() == shard);
        activated.nth(1).expect("s0's second activation").1 = raised;
        hosts::carried(r, shard, written, None);
        let fence = super::degraded::fence_of(raised);
        r.degraded.successive.deposed[0].withdrawal = Some(Cause::NewerFence { page: 0, fence });
        for of in pages_of(r, 0).iter_mut().flatten() {
            if *of == was {
                *of = fence;
            }
        }
    };
    assert_eq!(
        missing(&stale, &unwritten_successor),
        Some(hosts::DEPOSED_FENCED)
    );
    assert_eq!(
        missing(&stale, &|r| {
            r.degraded.successive.deposed.pop();
        }),
        Some(hosts::DEPOSED_FENCED)
    );
    // A second entry of one shard beside the three: the witness needs one deposed tenure a shard.
    assert_eq!(
        missing(&stale, &|r| {
            let again = r.degraded.successive.deposed[0].clone();
            r.degraded.successive.deposed.push(again);
        }),
        Some(hosts::DEPOSED_FENCED)
    );
    let returning = passing(&Config::successive(1, Cell::Returning));
    assert_eq!(judged(&returning), None);
    assert_eq!(
        oracles::seeded_boot(&returning),
        activated(&returning).first().copied()
    );
    let at = |report: &Report, host: u64| {
        let incarnations = report.degraded.restarts.incarnations.iter();
        incarnations
            .into_iter()
            .position(|of| of.shard == SHARD && of.host == host)
            .expect("an incarnation")
    };
    let h5_at = at(&returning, H5);
    assert_eq!(
        altered(&returning, &|r| r.degraded.restarts.incarnations[h5_at]
            .commands
            .push("report")),
        Some(oracles::SUCCESSIVE_LOSER)
    );
    let waits = (returning.degraded.restarts.incarnations.iter())
        .position(|of| of.shard == 1 && of.host == H0)
        .expect("H0's restart of s0");
    assert_eq!(
        altered(&returning, &|r| {
            r.degraded.restarts.incarnations[waits].ending = Ending::Tenure {
                tenure: Tenure { g: 3, a: 14 },
                charged: 0,
                deferred: 0,
            }
        }),
        Some(oracles::SUCCESSIVE_LOSER)
    );
    // H0 retakes s0 after H3's takeover: s0's record names H0 again one attempt higher and H0's restart of s0 logged
    // its commands and returned a tenure. H3's takeover of s0 is then an incarnation of a host other than the last
    // owner, and the loser rule fails by it.
    let retaken = altered(&returning, &|r| {
        let h0 = crate::failover::records::Host::new(H0).expect("H0");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 1)
            .expect("s0");
        let mut again = *versions.last().expect("H3's record of s0");
        assert_eq!(again.owner.get(), H3);
        (again.owner, again.attempts) = (h0, again.attempts + 1);
        let a = 2 * (u64::from(again.attempts) + 1);
        versions.push(again);
        let of = &mut r.degraded.restarts.incarnations[waits];
        of.commands = vec!["report", "preempt", "report"];
        of.ending = Ending::Tenure {
            tenure: Tenure { g: 3, a },
            charged: 0,
            deferred: 0,
        };
    });
    assert_eq!(retaken, Some(oracles::SUCCESSIVE_LOSER));
    // H0's waits read as a refusal, and as a standby's wait, each leave the witness unreached: the record of a
    // shard H3 took over names H0 in no role.
    let refused = Ending::Refused {
        check: None,
        store: None,
        held: None,
    };
    for ending in [refused, Ending::Waits] {
        assert_eq!(
            missing(&returning, &|r| {
                for of in &mut r.degraded.restarts.incarnations {
                    if of.host == H0 && of.ending == Ending::Unnamed {
                        of.ending = ending.clone();
                    }
                }
            }),
            Some(hosts::RETURN_AFTER_COMMIT)
        );
    }
    // H0's incarnation of s2 logged as a takeover: no restart of H0 returned a tenure before the takeover committed.
    // The minted rule fails the tenure too, whose commands are a restart's and no serving takeover's.
    let h0 = at(&returning, H0);
    let mut taking = returning.clone();
    taking.degraded.restarts.incarnations[h0].takeover = true;
    assert_eq!(judged(&taking), Some(oracles::SUCCESSIVE_MINTED));
    assert!(unreached(&taking, hosts::RETURN_BEFORE_COMMIT));
    // The store window of H5's owner process logged as a latency or an unknown-outcome window, its rounds and
    // counts kept: the takeover it stopped met no store outage. The cell's bound fails the window, which is not its
    // script's store outage, and the witness reads unreached.
    for action in [
        faults::Action::Latency(super::degraded::LATENCY_ROUNDS),
        faults::Action::Unknown { commit: false },
    ] {
        let mut relabeled = returning.clone();
        let actor = super::restarting::owner_actor(hosts::TAKER);
        let mut windows = relabeled.degraded.windows.iter_mut();
        let window = windows.find(|window| window.reach.holds(actor));
        window.expect("the window of H5's owner process").action = action.clone();
        assert_eq!(
            judged(&relabeled),
            Some(oracles::SUCCESSIVE_BOUND),
            "{action:?}"
        );
        assert!(
            unreached(&relabeled, hosts::RETURN_BEFORE_COMMIT),
            "{action:?}"
        );
    }
    // H5's takeovers of s2 before H0's restart ended at another check, or sent a request the outage did not stop:
    // neither is the takeover the store outage refused before its compare-and-swap.
    let unrefused = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations[..h0] {
            if of.shard == SHARD && of.takeover {
                of.ending = Ending::Refused {
                    check: Some(crate::failover::report::RecoveryCheck::Records),
                    store: None,
                    held: None,
                };
            }
        }
    };
    assert_eq!(
        missing(&returning, &unrefused),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    let unstopped = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations[..h0] {
            if of.shard == SHARD && of.takeover {
                of.sent.iter_mut().for_each(|(_, sent)| sent.stopped = 0);
            }
        }
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &unstopped),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // H0's restart of s2 with no reservation command returned its tenure by no restart's path: the minted rule
    // fails the tenure, and the witness reads unreached.
    let mut commandless = returning.clone();
    commandless.degraded.restarts.incarnations[h0]
        .commands
        .clear();
    assert_eq!(judged(&commandless), Some(oracles::SUCCESSIVE_MINTED));
    assert!(unreached(&commandless, hosts::RETURN_BEFORE_COMMIT));
    // H5's refused takeovers with every request row zeroed: a row that counts no read and no write is no request
    // the outage stopped. The outage's span holds no row that counts none, so the bound fails the rows too.
    let unsent = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations[..h0] {
            if of.shard == SHARD && of.takeover {
                for (_, sent) in &mut of.sent {
                    *sent = Default::default();
                }
            }
        }
        retotal(r);
    };
    let mut zeroed = returning.clone();
    unsent(&mut zeroed);
    assert_eq!(judged(&zeroed), Some(oracles::SUCCESSIVE_BOUND));
    assert!(unreached(&zeroed, hosts::RETURN_BEFORE_COMMIT));
    // H5's takeovers of s2 after H0's restart are those whose read of s2's record returned the record H0's bump
    // wrote, at the target the restart returned.
    let bumped = returning.degraded.restarts.incarnations[h0].returned;
    let bumped = bumped.expect("H0's returned target");
    let lost = move |of: &Incarnation| {
        let seen = of.replied.as_ref().map(crate::failover::retire::Target::of);
        of.shard == SHARD && of.takeover && seen == Some(bumped)
    };
    assert!((returning.degraded.restarts.incarnations.iter()).any(lost));
    // H5's takeovers of s2 after H0's restart with no reply of s2's record, their requests kept: the outage stopped
    // their reads, and H5 never received the record H0's bump wrote.
    let unanswered = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations {
            if lost(of) {
                of.replied = None;
            }
        }
    };
    assert_eq!(
        missing(&returning, &unanswered),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // H5's takeovers of s2 after H0's restart removed, and the last one before it given the restart's round, one
    // stopped read of s2's record as its requests, and as its reply the version H0's bump wrote at the store version
    // of that write: one entry, before the restart in the log, is both the takeover the outage refused and the one
    // that read the bump. No takeover follows the restart.
    let one_entry = |r: &mut Report| {
        let restart = r.degraded.restarts.incarnations[h0].clone();
        let wrote = *s2(r)
            .iter()
            .find(|version| crate::failover::retire::Target::of(version) == bumped)
            .expect("the version H0's bump wrote");
        let incarnations = &mut r.degraded.restarts.incarnations;
        let later = incarnations.split_off(h0 + 1);
        incarnations.extend(later.into_iter().filter(|of| !lost(of)));
        let refused = (incarnations[..h0].iter_mut())
            .rfind(|of| of.shard == SHARD && of.takeover && of.host == H5);
        let refused = refused.expect("H5's last takeover before the restart");
        let shard = Shard::new(SHARD).expect("s2");
        let stopped = crate::storage::store::sim::Sent {
            stopped: 1,
            ..foreign_read()
        };
        refused.round = restart.round;
        refused.sent = vec![(Key::Shard(shard), stopped)];
        (refused.replied, refused.replied_version) = (Some(wrote), restart.wrote_version);
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &one_entry),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // The same takeovers with the reply naming the record H0's restart read, the version before its bump: H5 saw
    // no bump.
    let earlier = |r: &mut Report| {
        let before = *s2(r)
            .iter()
            .rfind(|version| version.attempts + 1 == bumped.attempts)
            .expect("the version before H0's bump");
        for of in &mut r.degraded.restarts.incarnations {
            if lost(of) {
                of.replied = Some(before);
            }
        }
    };
    assert_eq!(
        missing(&returning, &earlier),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // The returning cell under the store outage of H5's owner process that heals after H5's last nomination, 40
    // rounds after it fired: every takeover of H5 after H0's restart runs inside the outage, its one read of the
    // volume record stopped, and no reply of s2's record reaches H5. The shard record's attempt count the harness
    // samples before each of those takeovers is the count H0's bump left, and the witness, which reads H5's own
    // reply, is unreached. Every successive rule passes the run; the dependency-fault judgment fails the window
    // alone, whose heal is not the cell's script's.
    let mut script = super::successive::script(Cell::Returning);
    script[1].heal = Some(super::degraded::FAULT_ROUNDS);
    let config = Config::successive(1, Cell::Returning);
    let stopped = super::host_tests::scripted(&config, script);
    assert_eq!(oracles::successive_verdict(&stopped), None);
    assert_eq!(judged(&stopped), Some(oracles::UNSCRIPTED));
    let all = of_shard(&stopped);
    let restart = all
        .iter()
        .position(|of| of.host == H0 && !of.takeover)
        .expect("H0's restart of s2");
    let actor = super::restarting::owner_actor(hosts::TAKER);
    let window = (stopped.degraded.windows.iter()).find(|window| window.reach.holds(actor));
    let (rounds, _) = window
        .and_then(|window| window.during())
        .expect("the healed outage");
    let later = &all[restart + 1..];
    assert!(!later.is_empty(), "H5's takeovers after H0's restart");
    for of in later {
        assert!(
            of.takeover && of.host == H5 && rounds.contains(&of.round),
            "{of:?}"
        );
        assert_eq!(of.from, all[restart].to, "{of:?}");
        assert!(of.replied.is_none(), "{of:?}");
        assert!(oracles::stopped_read(of), "{of:?}");
    }
    let witnesses = oracles::successive_witnesses(&stopped, Cell::Returning);
    let expected = [
        (false, hosts::RETURN_BEFORE_COMMIT),
        (true, hosts::RETURN_AFTER_COMMIT),
        (true, oracles::FAULT_HEALED),
    ];
    assert_eq!(witnesses, expected);
    // A takeover of H5 after H0's restart logged under H0's host with a reservation command: its store actor is
    // H5's owner process's.
    let renamed = |r: &mut Report| {
        let mut later = (r.degraded.restarts.incarnations.iter_mut()).filter(|of| lost(of));
        let of = later.next().expect("a takeover of H5 after the restart");
        assert_eq!(of.host, H5);
        (of.host, of.commands) = (H0, vec!["report"]);
    };
    assert_eq!(
        altered(&returning, &renamed),
        Some(oracles::SUCCESSIVE_BOUND),
        "an incarnation under another host than its store actor's"
    );
    // H5's takeovers of s2 after H0's restart removed, with their requests: no takeover of the standby lost to
    // the restart.
    let unopposed = |r: &mut Report| {
        r.degraded.restarts.incarnations.retain(|of| !lost(of));
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &unopposed),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // The versions of s2's record at the count H0's restart read under H5: the restart read no record that names
    // its host owner.
    let unowned = |r: &mut Report| {
        let from = r.degraded.restarts.incarnations[h0].from;
        let other = crate::failover::records::Host::new(H5).expect("H5");
        let versions = s2(r);
        let read = versions
            .iter_mut()
            .filter(|version| version.attempts == from);
        read.for_each(|version| (version.owner, version.standby) = (other, None));
        reread(r, SHARD);
    };
    assert_eq!(
        altered(&returning, &unowned),
        Some(oracles::SUCCESSIVE_MINTED),
        "a restart that read a record naming another owner"
    );
    // s0's versions under H0 renamed to H3 and H0's wait for s0 removed, with its requests: the placement seeds
    // H0 as s0's owner, so H0 still owes that shard a restart.
    let unseeded = |r: &mut Report| {
        let other = crate::failover::records::Host::new(H3).expect("H3");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 1)
            .expect("s0");
        let seeded = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H0);
        seeded.for_each(|version| version.owner = other);
        r.degraded.restarts.incarnations.remove(waits);
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &unseeded),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // The stories of s0 and s2 exchanged: H5's refused takeovers, H0's bump and H5's losing takeover are of s0,
    // and s2 went to H3. The judgment passes the report, and H0 returned before no takeover of s2 committed.
    let mut relabeled = returning.clone();
    exchanged(&mut relabeled, 1, SHARD);
    assert_eq!(judged(&relabeled), None);
    assert!(unreached(&relabeled, hosts::RETURN_BEFORE_COMMIT));
    // H0's wait for s0 with s0's seeded record as the reply its read received: the seeded record is not the version
    // H3's bump wrote, so the reply binds the wait to no takeover, and it names H0 owner.
    let misread = |r: &mut Report| {
        let histories = r.evidence.histories.iter();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 1)
            .expect("s0");
        let seeded = *versions.first().expect("the seeded record");
        r.degraded.restarts.incarnations[waits].replied = Some(seeded);
    };
    assert_eq!(
        missing(&returning, &misread),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H0's wait for s0 with no reply of s0's record, its requests and its harness-sampled count kept: the wait
    // received no record of the shard.
    let unanswered = |r: &mut Report| r.degraded.restarts.incarnations[waits].replied = None;
    assert_eq!(
        missing(&returning, &unanswered),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H0's wait for s0 with the reply its read received naming H0 as standby: the reply then differs from the
    // version H3's bump wrote, so it binds the wait to no takeover, and it names H0 in a role.
    let named = |r: &mut Report| {
        let h0 = crate::failover::records::Host::new(H0).expect("H0");
        let replied = r.degraded.restarts.incarnations[waits].replied.as_mut();
        replied.expect("the reply of H0's wait").standby = Some(h0);
    };
    assert_eq!(
        missing(&returning, &named),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H0's wait for s0 with a reply that names a standby, the first version of s0's record at the reply's target
    // naming that standby with it, and a later version at that target that names another: the reply is the version
    // H3's bump wrote, whole, and s0's record ends naming H0 in no role. With H5 as that standby the report passes.
    // With H0 the record the wait received names H0 in a role, and that alone leaves the witness unreached.
    let replied_under = |standby: u64| {
        move |r: &mut Report| {
            use crate::failover::retire::Target;
            let standby = crate::failover::records::Host::new(standby);
            let reply = r.degraded.restarts.incarnations[waits].replied.as_mut();
            let reply = reply.expect("the reply of H0's wait");
            reply.standby = standby;
            let target = Target::of(reply);
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| of.get() == 1)
                .expect("s0");
            let mut written = versions.iter_mut();
            let first = written.find(|version| Target::of(version) == target);
            first.expect("the version H3's bump wrote").standby = standby;
            restandbyed(r, 1, target);
        }
    };
    let mut bystander = returning.clone();
    replied_under(H5)(&mut bystander);
    assert_eq!(hosts::expected(&bystander), Verdict::Pass);
    assert_eq!(
        missing(&returning, &replied_under(H0)),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // A request row of one incarnation that counts more stopped requests than requests.
    let overstopped = |r: &mut Report| {
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let mut single = incarnations.filter(|of| {
            let requests = of.sent.iter().map(|(_, sent)| sent.reads + sent.writes);
            requests.sum::<u64>() == 1
        });
        let of = single.next().expect("an incarnation of one request");
        let row = of
            .sent
            .iter_mut()
            .find(|(_, sent)| sent.reads + sent.writes == 1);
        row.expect("its row").1.stopped = 2;
        retotal(r);
    };
    assert_eq!(
        altered(&returning, &overstopped),
        Some(oracles::SUCCESSIVE_BOUND),
        "a row with more stopped requests than requests"
    );
    // s0's last version naming H0 as standby, H0's wait for s0 and its reply kept: another host took s0 over, and
    // its record ends naming H0 in a role.
    let designated = |r: &mut Report| {
        let h0 = crate::failover::records::Host::new(H0).expect("H0");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 1)
            .expect("s0");
        versions.last_mut().expect("H3's record of s0").standby = Some(h0);
    };
    assert_eq!(
        missing(&returning, &designated),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // The same last version with H0's wait for s0 removed, with its requests: H3 took s0 over, so H0 owes s0 a
    // restart whatever role the end of s0's record names it in.
    let undesignated_wait = |r: &mut Report| {
        designated(r);
        r.degraded.restarts.incarnations.remove(waits);
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &undesignated_wait),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H0's wait for s0 with every request cleared: it read neither the volume record nor the shard record.
    let unread = |r: &mut Report| {
        let sent = &mut r.degraded.restarts.incarnations[waits].sent;
        sent.iter_mut()
            .for_each(|(_, sent)| *sent = Default::default());
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &unread),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H0's wait for s0 logged as a takeover: the returning host restarted that shard in no incarnation.
    let mut taking = returning.clone();
    taking.degraded.restarts.incarnations[waits].takeover = true;
    assert!(unreached(&taking, hosts::RETURN_AFTER_COMMIT));
    // H5's takeovers of s2 after H0's restart with every request cleared: none of them read a record. They ran in
    // the outage's first recovery window, whose span holds no row that counts no request, so the bound fails the
    // cleared rows too.
    let silent = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations {
            if lost(of) {
                of.sent
                    .iter_mut()
                    .for_each(|(_, sent)| *sent = Default::default());
            }
        }
        retotal(r);
    };
    let mut silenced = returning.clone();
    silent(&mut silenced);
    assert_eq!(judged(&silenced), Some(oracles::SUCCESSIVE_BOUND));
    assert!(unreached(&silenced, hosts::RETURN_BEFORE_COMMIT));
    // The same takeovers with the row of s2's record cleared, their reply and their read of the volume record
    // kept: none of them counted a read of s2's record. The bound fails the cleared row as it fails the cleared
    // requests above.
    let uncounted = |r: &mut Report| {
        for of in &mut r.degraded.restarts.incarnations {
            if lost(of) {
                for (key, sent) in &mut of.sent {
                    match key {
                        crate::storage::store::Key::Shard(at) if at.get() == SHARD => {
                            *sent = Default::default()
                        }
                        _ => assert!(sent.reads > 0, "{key:?}"),
                    }
                }
            }
        }
        retotal(r);
    };
    let mut unread_record = returning.clone();
    uncounted(&mut unread_record);
    assert_eq!(judged(&unread_record), Some(oracles::SUCCESSIVE_BOUND));
    assert!(unreached(&unread_record, hosts::RETURN_BEFORE_COMMIT));
    // The same takeovers with one stopped read of s2's record as their requests, their reply kept: the outage
    // stopped the one read each of them sent, so none of them received the record the reply holds.
    let stopped_reads = |r: &mut Report| {
        let shard = Shard::new(SHARD).expect("s2");
        let read = crate::storage::store::sim::Sent {
            stopped: 1,
            ..foreign_read()
        };
        for of in &mut r.degraded.restarts.incarnations {
            if lost(of) {
                of.sent = vec![(Key::Shard(shard), read)];
            }
        }
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &stopped_reads),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // H0's wait for s0 with its read of the volume record, or of s0's record, stopped: the bound fails a waiting
    // role's stopped request, and the witness, which needs both role reads answered, reads unreached.
    for volume in [true, false] {
        let mut stopped_wait = returning.clone();
        for (key, sent) in &mut stopped_wait.degraded.restarts.incarnations[waits].sent {
            if matches!(key, Key::Volume(_)) == volume {
                assert!(sent.reads > 0, "{key:?}");
                sent.stopped = sent.reads;
            }
        }
        retotal(&mut stopped_wait);
        assert_eq!(
            judged(&stopped_wait),
            Some(oracles::SUCCESSIVE_BOUND),
            "{volume}"
        );
        assert!(
            unreached(&stopped_wait, hosts::RETURN_AFTER_COMMIT),
            "{volume}"
        );
    }
    // H0's wait for s0 removed, with its requests: s1's wait alone does not show that H0 restarted every shard H3
    // took over.
    let unwaited = |r: &mut Report| {
        r.degraded.restarts.incarnations.remove(waits);
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &unwaited),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // H3's takeover of s0 in a round after H0's wait for s0: the wait then read a count no takeover had left
    // yet. The takeover is one the window's trigger counted, and its logged attempt keeps its round, so the firing
    // judgment fails the report.
    let mut early = returning.clone();
    let round = early.degraded.restarts.incarnations[waits].round;
    let incarnations = early.degraded.restarts.incarnations.iter_mut();
    let mut takers = incarnations.filter(|of| of.shard == 1 && of.takeover && of.host == H3);
    takers.next().expect("H3's takeover of s0").round = round + 1;
    assert!(unreached(&early, hosts::RETURN_AFTER_COMMIT));
    assert_eq!(judged(&early), Some(oracles::UNFIRED));
    // H3's takeover of s0 with its returned target, its commands and its shard-record requests cleared: its
    // ending alone says it committed before H0's wait.
    let hollow = |r: &mut Report| {
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let mut takers = incarnations.filter(|of| of.shard == 1 && of.takeover && of.host == H3);
        let taker = takers.next().expect("H3's takeover of s0");
        taker.returned = None;
        taker.commands.clear();
        for (key, sent) in &mut taker.sent {
            if matches!(key, crate::storage::store::Key::Shard(_)) {
                *sent = Default::default();
            }
        }
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &hollow),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // A refused takeover's request row whose counts overflow their sum reads as no stopped request.
    let mut flooded = returning.clone();
    for of in &mut flooded.degraded.restarts.incarnations[..h0] {
        if of.shard == SHARD && of.takeover {
            for (_, sent) in &mut of.sent {
                (sent.reads, sent.writes) = (u64::MAX, 1);
            }
        }
    }
    let witnesses = oracles::successive_witnesses(&flooded, Cell::Returning);
    assert!(witnesses.contains(&(false, hosts::RETURN_BEFORE_COMMIT)));
    // H5's refused takeovers logged after H0's restart, in the restart's round: none ended before the restart.
    let late = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let round = incarnations[h0].round;
        let (before, after) = incarnations.split_at(h0);
        let (mut refused, kept): (Vec<_>, Vec<_>) =
            (before.iter().cloned()).partition(|of| of.shard == SHARD && of.takeover);
        assert!(!refused.is_empty());
        refused.iter_mut().for_each(|of| of.round = round);
        let restart = after[0].clone();
        let rest = after[1..].to_vec();
        *incarnations = [kept, vec![restart], refused, rest].concat();
    };
    assert_eq!(
        missing(&returning, &late),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // H5's takeovers of s2 that read the record H0's bump wrote logged before H0's restart, in the restart's
    // round, their requests and replies kept and the store windows' counts moved with them: no takeover follows the
    // restart in the log.
    let early = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let round = incarnations[h0].round;
        let after = incarnations.split_off(h0 + 1);
        let (mut read, kept): (Vec<_>, Vec<_>) = after.into_iter().partition(|of| lost(of));
        assert!(!read.is_empty());
        read.iter_mut().for_each(|of| of.round = round);
        let restart = incarnations.pop().expect("H0's restart");
        incarnations.extend(read);
        incarnations.push(restart);
        incarnations.extend(kept);
        retotal(r);
    };
    assert_eq!(
        missing(&returning, &early),
        Some(hosts::RETURN_BEFORE_COMMIT)
    );
    // H5's refused takeovers logged under H0's host, with H5's actor, requests and refusal kept: the bound fails
    // an incarnation under another host than its store actor's, and the witness reads unreached.
    let mut rehosted = returning.clone();
    for of in &mut rehosted.degraded.restarts.incarnations[..h0] {
        if of.shard == SHARD && of.takeover {
            of.host = H0;
        }
    }
    assert_eq!(judged(&rehosted), Some(oracles::SUCCESSIVE_BOUND));
    assert!(unreached(&rehosted, hosts::RETURN_BEFORE_COMMIT));
    // H0's restart returned a tenure and a target of another generation than the one s2 activated: no version of
    // s2's record names the target it returned, which the judgment reads before it compares the returned tenures
    // with the activated ones.
    let regenerated = |r: &mut Report| {
        let of = &mut r.degraded.restarts.incarnations[h0];
        let target = of.returned.as_mut().expect("H0's returned target");
        target.generation =
            crate::net::ownership::ShardGeneration::new(target.generation.get() + 1)
                .expect("the next generation");
        if let Ending::Tenure { tenure, .. } = &mut of.ending {
            tenure.g += 1;
        }
    };
    assert_eq!(
        altered(&returning, &regenerated),
        Some(oracles::SUCCESSIVE_MINTED)
    );
    // H0's restart, its tenure, the activation, the recovery and the versions it wrote all one attempt higher, with
    // the zone log's row of that restart left at the tenure and the count the run logged: no recovery of s2 holds
    // the row's tenure, and the fleet's own rule for a returning owner, which reads that row against the
    // recoveries and no record history, fails the report before any witness is read.
    let unread = |r: &mut Report| {
        let of = &mut r.degraded.restarts.incarnations[h0];
        (of.from, of.to) = (of.from + 1, of.to + 1);
        of.returned.as_mut().expect("H0's returned target").attempts += 1;
        if let Ending::Tenure { tenure, .. } = &mut of.ending {
            tenure.a += 2;
        }
        let shard = crate::net::ownership::Shard::new(SHARD).expect("s2");
        let mut activations = r.evidence.activations.iter_mut();
        let last = activations.rfind(|(of, ..)| *of == shard);
        let last = &mut last.expect("H0's second activation").1;
        let returned = *last;
        last.a += 2;
        let raised = *last;
        let recovered = r.shards[hosts::TAKEN].recoveries.last_mut();
        recovered.expect("H0's second recovery").tenure.a += 2;
        let bumped = s2(r).last().expect("H0's bump").attempts;
        for version in s2(r)
            .iter_mut()
            .filter(|version| version.attempts == bumped)
        {
            version.attempts += 1;
        }
        hosts::carried(r, SHARD, returned, Some(raised));
    };
    let mut unbumped = returning.clone();
    unread(&mut unbumped);
    assert_eq!(
        hosts::expected(&unbumped).rule(),
        Some(hosts::NO_BUMP),
        "the fleet's returning-owner rule fails a zone restart row whose tenure no recovery of the shard holds"
    );
    // The same report with the zone log's row moved with the restart: the returning-owner rule passes it, and s2's
    // record history holds no version at the attempt count the restart read, so no record admitted its bump.
    let mut unadmitted = unbumped.clone();
    let mut rows = unadmitted.zones.restarts.iter_mut();
    let row = rows.find(|(shard, host, ..)| (*shard, *host) == (SHARD, H0));
    let (_, _, tenure, from) = row.expect("the zone log's row of H0's restart of s2");
    (tenure.a, *from) = (tenure.a + 2, *from + 1);
    let failed = |judged: Option<Verdict>| judged.and_then(|verdict| verdict.rule());
    assert_eq!(
        (
            failed(hosts::zone_outcome(&unadmitted)),
            failed(oracles::degraded(&unadmitted))
        ),
        (Some(hosts::NO_BUMP), Some(oracles::SUCCESSIVE_MINTED)),
        "a restart whose record history holds no version at the count it read"
    );
    // One of H0's two waits, s0's, logged as a standby's wait: the other alone does not reach the witness.
    let standing = |r: &mut Report| r.degraded.restarts.incarnations[waits].ending = Ending::Waits;
    assert_eq!(
        missing(&returning, &standing),
        Some(hosts::RETURN_AFTER_COMMIT)
    );
    // The crash's round reported past every incarnation, and a reservation command on one of H5's takeovers.
    let shifted = |r: &mut Report| {
        let last = r
            .degraded
            .restarts
            .incarnations
            .iter()
            .map(|of| of.round)
            .max();
        r.hosts.fired[0] = Some(last.expect("an incarnation") + 1);
        r.degraded.restarts.incarnations[h5_at]
            .commands
            .push("report");
    };
    assert_eq!(
        altered(&returning, &shifted),
        Some(oracles::SUCCESSIVE_LOSER)
    );
    // H5's takeover of s2 acquired a tenure whose bring-up opened no session, with no reservation command.
    let unopened = |r: &mut Report| {
        let h5 = crate::failover::records::Host::new(H5).expect("H5");
        let mut target = r.degraded.restarts.incarnations[h0].returned;
        target.as_mut().expect("H0's returned target").owner = h5;
        let of = &mut r.degraded.restarts.incarnations[h5_at];
        assert!(of.commands.is_empty() && of.returned.is_none());
        (of.ending, of.returned) = (Ending::Unopened, target);
    };
    assert_eq!(
        altered(&returning, &unopened),
        Some(oracles::SUCCESSIVE_LOSER)
    );
    for preempted in [false, true] {
        let stopped = passing(&Config::successive(1, Cell::Interrupted { preempted }));
        assert_eq!(judged(&stopped), None);
        let first = at(&stopped, H5);
        assert_eq!(
            altered(&stopped, &|r| r.degraded.restarts.incarnations[first]
                .commands
                .push("preempt")),
            Some(oracles::SUCCESSIVE_STOPPED)
        );
        let mut unheld = stopped.clone();
        unheld.degraded.successive.found[0].holder = None;
        assert_eq!(judged(&unheld), Some(oracles::SUCCESSIVE_STOPPED));
        let mut stale = stopped.clone();
        stale.degraded.successive.found[0].record.attempts -= 1;
        assert_eq!(judged(&stale), Some(oracles::SUCCESSIVE_STOPPED));
        let interrupted = stopped
            .degraded
            .successive
            .interrupted
            .expect("the stopped tenure");
        assert_eq!(
            altered(&stopped, &|r| {
                let at = r.evidence.activations.len();
                let shard = crate::net::ownership::Shard::new(SHARD).expect("s2");
                let host = crate::failover::records::Host::new(H5).expect("H5");
                r.evidence
                    .activations
                    .insert(at, (shard, interrupted, host, BringUp::Rising));
            }),
            Some(oracles::SUCCESSIVE_INTERRUPTED)
        );
        let witness = match preempted {
            false => hosts::STOPPED_BEFORE_PREEMPT,
            true => hosts::STOPPED_AFTER_PREEMPT,
        };
        // s2's next incarnation runs inline in the stopped takeover's own period (`Fleet::take_over`) and stands
        // right after it in the log, in the same round.
        let later = stopped.degraded.restarts.incarnations[first + 1..].iter();
        let next = first + 1 + later.take_while(|of| of.shard != SHARD).count();
        assert_eq!(
            stopped.degraded.restarts.incarnations[next].round,
            stopped.degraded.restarts.incarnations[first].round
        );
        // The next incarnation logged as a takeover: its commands are a restart's and no serving takeover's, so
        // the minted rule fails its tenure, and the witness, which needs a restart, reads unreached.
        let mut retaken = stopped.clone();
        retaken.degraded.restarts.incarnations[next].takeover = true;
        assert_eq!(judged(&retaken), Some(oracles::SUCCESSIVE_MINTED));
        assert!(unreached(&retaken, witness));
    }
    let third = passing(&Config::successive(1, Cell::ThirdHost));
    assert_eq!(judged(&third), None);
    assert_eq!(
        missing(&third, &|r| {
            let on_h5 = |(of, _, host, _): &&Activation| of.get() == SHARD && host.get() == H5;
            let activated = r.evidence.activations.iter().filter(on_h5);
            let gone: Vec<Tenure> = activated.map(|(_, tenure, ..)| *tenure).collect();
            for tenure in gone {
                hosts::carried(r, SHARD, tenure, None);
            }
            r.evidence
                .activations
                .retain(|(of, _, host, _)| of.get() != SHARD || host.get() != H5);
            let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
            recoveries.retain(|of| of.host.get() != H5);
            let incarnations = &mut r.degraded.restarts.incarnations;
            incarnations.retain(|of| of.shard != SHARD || of.host != H5);
            retotal(r);
        }),
        Some(hosts::THIRD_HOST)
    );
}

/// Each clause of a successive rule fails alone on a legal report altered to break it, beside the clauses
/// `each_successive_rule_fails_an_altered_report_and_each_witness_needs_its_event` alters. In a stopped-successor
/// cell, the next incarnation returning the stopped takeover's own tenure as the shard's one later activation fails
/// the interrupted rule by its bump clause, since that tenure names the found record's attempt count and not the
/// one above it, and a second later activation of another tenure fails it by its one-tenure clause; found commands other than those through the failed one, and one registrant more in the found
/// table, fail the stopped rule. A change of the active volume alone, with the generation, the owner and the attempt
/// kept, and a recovery whose sweep found no object fail the cold rule. In the third-host cell, three activations on
/// two hosts read the third-host witness unreached.
///
/// The stopped rule rejects a correctly sized found table held by the other host: the successor before its preempt,
/// the predecessor as sole registrant after the preempt. The stopped rule rejects a found state labeled with another
/// shard, a found record that names a standby, a found record of another volume or shard, which is no version of s2's
/// history, a found table whose own pair is the one the volume record enrolls for the predecessor, and a stopped
/// takeover refused at the other cell's check. The interrupted rule rejects a tenure returned by an incarnation of a
/// host other than the stopped takeover's, that tenure activated on another host, a next incarnation that serves two
/// attempts above the found record, wrote the shard record twice or logged no second Report, and a returned target
/// that names another owner. The cold rule rejects the third host's activation with its recovery removed, and a
/// successor's skipped sweep when the boot recovery is absent: the boot tenure is the seeded record's. The cold rule
/// also rejects a warm recovery of another generation, and the stopped rule a second reading of the found state. The
/// reservation-conflict witness reads unreached when one deposed tenure that offered its FILL first met no
/// Reservation Conflict, the offered witness when a deposed observation names another tenure than its shard's boot
/// tenure, one shard has two or a later tenure is logged as holding its INVALIDATE, and the third-host witness when
/// s2's second and third activations are exchanged. The interrupted rule also rejects a next incarnation that read
/// another volume's record than the found record's active volume, and the cold rule a recovery that no activation
/// names and a serving takeover that read another volume's record than the seeded record's. The offered witness also
/// reads unreached when an observed shard's takeover logged no lineage preempt, is logged on another host or returned
/// a tenure the shard did not activate; for s2 the minted rule fails those two reports first, as it fails one more
/// restart that returned a tenure s2 did not activate. The third-host witness also reads unreached when a serving
/// takeover logged no command, no returned target and no shard-record write, and the interrupted rule rejects a next
/// incarnation whose volume-record rows count no request. The stopped rule rejects a second takeover of s2 that
/// returned no tenure; the stopped and the interrupted rules reject an attempt count at the top of its range; the
/// minted rule rejects a report with no activation of the seeded boot tenure, a successor's empty sweep with the boot
/// recovery removed beside it included; and the bound rejects a request of an owner actor outside its incarnations;
/// request counts whose sum overflows fail the dependency-fault judgment's count ceiling first. The interrupted rule
/// rejects a next incarnation that wrote the shard record and read it never. The bound also rejects a stopped
/// takeover whose read count no version of s2's record holds, and, after the preempt, a next incarnation with five
/// reads of the volume record and of the shard record; the two-winners rule rejects a version of one owner below the
/// version before it and a second history of one shard; the minted rule rejects an acquired tenure with no returned
/// target, a boot owner other than the one s2's placement seeds, one tenure activated twice, a successor's activation
/// before the boot tenure's, a returned target that no version of s2's record names, a record that ends above the
/// last returned target, an acquired tenure with no request of the shard record or with no reservation command, a
/// returned target under another host than its incarnation's, a restart or a takeover that read a record naming
/// another owner or another standby, and a takeover whose own read returned a record naming another standby; the
/// two-winners rule rejects a placed shard with no history or with a history of
/// no version, and a version of another shard in s2's history; the cold rule rejects a record seeded on another
/// volume than s2's placement; the bound rejects a takeover of a host that is no member or of a member's store actor
/// under a host the layout does not give it; the two-winners rule rejects a found record and its version of s2's
/// history that both name another shard. The stopped rule rejects a stopped takeover with no request of the shard
/// record or one that left another attempt count than the found record's. The seeded rule rejects a shard row whose
/// owner or standby is another host than the layout gives its placement's members, or whose placement names another
/// shard or volume than the layout gives its index; the third-host witness reads unreached when the crash of the
/// first successor's host did not fire before the second takeover; the minted rule rejects the boot tenure's
/// generation and attempt activated on another host; the bound rejects a row with more stopped requests than
/// requests.
/// The minted rule's comparison of the returned tenures with the activated ones fails one more restart of H5 by its own
/// bump whose activation and recovery are removed, its session opened or not.
/// The offered witness also reads unreached when an observed shard's takeover left the record two attempts above the
/// count it read, and when the shard's activation of the takeover's tenure is removed; for s2 the minted rule fails
/// both reports first, the second by that comparison.
#[test]
fn each_successive_clause_fails_alone_on_its_altered_report() {
    let judged_after = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        judged(&report)
    };
    let shard = crate::net::ownership::Shard::new(SHARD).expect("the taken shard");
    // A takeover stopped before its preempt leaves the predecessor holding the reservation.
    let unpreempted = passing(&Config::successive(
        1,
        Cell::Interrupted { preempted: false },
    ));
    let predecessor = unpreempted.degraded.successive.found[0].holder;
    let predecessor = predecessor.expect("the predecessor holds before the preempt");
    for preempted in [false, true] {
        let stopped = passing(&Config::successive(1, Cell::Interrupted { preempted }));
        assert_eq!(
            oracles::seeded_boot(&stopped),
            activated(&stopped).first().copied()
        );
        let interrupted = stopped.degraded.successive.interrupted;
        let interrupted = interrupted.expect("the stopped takeover's tenure");
        let incarnations = &stopped.degraded.restarts.incarnations;
        let first = incarnations
            .iter()
            .position(|of| of.shard == SHARD && of.host == H5);
        let first = first.expect("the stopped takeover");
        // s2's next incarnation, which stands right after the stopped takeover in the log.
        let later = incarnations[first + 1..].iter();
        let next = first + 1 + later.take_while(|of| of.shard != SHARD).count();
        let returned = served(&incarnations[next]).expect("the next incarnation serves");
        assert_ne!(returned, interrupted);
        let reused = |r: &mut Report| {
            let ending = &mut r.degraded.restarts.incarnations[next].ending;
            if let Ending::Tenure { tenure, .. } = ending {
                *tenure = interrupted;
            }
            let mut activations = r.evidence.activations.iter_mut();
            let last = activations.rfind(|(of, ..)| *of == shard);
            last.expect("the successor's activation").1 = interrupted;
        };
        assert_eq!(
            judged_after(&stopped, &reused),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "the stopped takeover's tenure, activated as the one later tenure"
        );
        let twice = |r: &mut Report| {
            let host = crate::failover::records::Host::new(H5).expect("H5");
            let other = Tenure {
                a: returned.a + 2,
                ..returned
            };
            r.evidence
                .activations
                .push((shard, other, host, BringUp::Served));
        };
        assert_eq!(
            judged_after(&stopped, &twice),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a second later activation of a tenure the stopped takeover never named"
        );
        // The stopped takeover logged as a restart: no takeover of s2 stopped, where the cell stops one.
        let unstopped = |r: &mut Report| r.degraded.restarts.incarnations[first].takeover = false;
        assert_eq!(
            judged_after(&stopped, &unstopped),
            Some(oracles::SUCCESSIVE_STOPPED),
            "no takeover of s2 that returned no tenure"
        );
        // s2's next incarnation logged a round before the stopped takeover: it follows the takeover in the log
        // and not in the run.
        let earlier = |r: &mut Report| {
            let incarnations = &mut r.degraded.restarts.incarnations;
            incarnations[next].round = incarnations[first].round - 1;
        };
        assert_eq!(
            judged_after(&stopped, &earlier),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation in an earlier round than the stopped takeover"
        );
        let relogged = |r: &mut Report| {
            r.degraded.successive.found[0].commands.pop();
        };
        assert_eq!(
            judged_after(&stopped, &relogged),
            Some(oracles::SUCCESSIVE_STOPPED)
        );
        let crowded = |r: &mut Report| {
            let found = &mut r.degraded.successive.found[0];
            let again = *found.registered.last().expect("a registrant");
            found.registered.push(again);
        };
        assert_eq!(
            judged_after(&stopped, &crowded),
            Some(oracles::SUCCESSIVE_STOPPED)
        );
        let usurped = |r: &mut Report| {
            let found = &mut r.degraded.successive.found[0];
            match preempted {
                false => {
                    found.registered.reverse();
                    found.holder = found.registered.first().copied();
                }
                true => {
                    assert_ne!(found.holder, Some(predecessor));
                    found.registered = vec![predecessor];
                    found.holder = Some(predecessor);
                }
            }
        };
        assert_eq!(
            judged_after(&stopped, &usurped),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a table of the legal size whose holder is the other host"
        );
        let mislabeled = |r: &mut Report| r.degraded.successive.found[0].shard += 1;
        assert_eq!(
            judged_after(&stopped, &mislabeled),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a reading of another shard's record and table"
        );
        let h3 = crate::failover::records::Host::new(H3).expect("H3");
        // The found record and the version of s2's history it is both name a standby: the found record stays the
        // version the takeover committed, and names a standby where a takeover's write names none.
        let standing = |r: &mut Report| {
            let found = r.degraded.successive.found[0].record;
            assert_eq!(found.standby, None);
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| *of == shard)
                .expect("the taken shard");
            let mut committed = versions.iter_mut().filter(|version| **version == found);
            let version = committed.next().expect("the found record's version");
            assert!(committed.next().is_none());
            version.standby = Some(h3);
            r.degraded.successive.found[0].record.standby = Some(h3);
        };
        assert_eq!(
            judged_after(&stopped, &standing),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a found record that names a standby"
        );
        // The next incarnation and the target it returned under H3: its bump is one of its own host, and that host
        // is not the stopped takeover's.
        let elsewhere = |r: &mut Report| {
            let next = &mut r.degraded.restarts.incarnations[next];
            next.host = H3;
            next.returned.as_mut().expect("the returned target").owner = h3;
        };
        assert_eq!(
            judged_after(&stopped, &elsewhere),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "the tenure returned by an incarnation of another host"
        );
        // The activation and its recovery move to H3 together, so the cold rule's recovery clause still holds.
        let hosted = |r: &mut Report| {
            let mut activations = r.evidence.activations.iter_mut();
            let last = activations.rfind(|(of, ..)| *of == shard);
            last.expect("the successor's activation").2 = h3;
            let recovered = r.shards[hosts::TAKEN].recoveries.last_mut();
            recovered.expect("the successor's recovery").host = h3;
        };
        assert_eq!(
            judged_after(&stopped, &hosted),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "the returned tenure activated on another host"
        );
        // The next incarnation bumps twice: its log, its tenure, the record, the activation and the recovery all read
        // two attempts above the found record.
        let leapt = |r: &mut Report| {
            let of = &mut r.degraded.restarts.incarnations[next];
            of.to += 1;
            of.returned.as_mut().expect("the returned target").attempts += 1;
            if let Ending::Tenure { tenure, .. } = &mut of.ending {
                tenure.a += 2;
            }
            let mut activations = r.evidence.activations.iter_mut();
            let last = activations.rfind(|(of, ..)| *of == shard);
            last.expect("the successor's activation").1.a += 2;
            let recovered = r.shards[hosts::TAKEN].recoveries.last_mut();
            recovered.expect("the successor's recovery").tenure.a += 2;
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| *of == shard)
                .expect("the taken shard");
            let mut again = *versions.last().expect("a version");
            again.attempts += 1;
            versions.push(again);
        };
        assert_eq!(
            judged_after(&stopped, &leapt),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation that serves two attempts above the found record"
        );
        let rewritten = |r: &mut Report| {
            for (key, sent) in &mut r.degraded.restarts.incarnations[next].sent {
                if matches!(key, crate::storage::store::Key::Shard(of) if of.get() == SHARD) {
                    sent.writes += 1;
                }
            }
        };
        assert_eq!(
            judged_after(&stopped, &rewritten),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation that wrote the shard record twice"
        );
        let offpath = |r: &mut Report| {
            r.degraded.restarts.incarnations[next].commands.pop();
        };
        assert_eq!(
            judged_after(&stopped, &offpath),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation whose commands end before its second Report"
        );
        // The stopped takeover ends refused at the other side of its preempt, with its commands and found state kept.
        let other = match preempted {
            false => crate::failover::report::RecoveryCheck::SecondReport,
            true => crate::failover::report::RecoveryCheck::Preempt,
        };
        let misended = |r: &mut Report| {
            r.degraded.restarts.incarnations[first].ending = Ending::Refused {
                check: Some(other),
                store: None,
                held: None,
            };
        };
        assert_eq!(
            judged_after(&stopped, &misended),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a takeover refused at a check other than its cell's"
        );
        // s2's versions before the takeover, its boot activation and its boot recovery under another host than
        // the one the placement seeds as its owner.
        let reseeded = |r: &mut Report| {
            let other = crate::failover::records::Host::new(H3).expect("H3");
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| *of == shard)
                .expect("the taken shard");
            let seeded = versions
                .iter_mut()
                .filter(|version| version.owner.get() == H0);
            seeded.for_each(|version| version.owner = other);
            let mut activations = r.evidence.activations.iter_mut();
            let boot = activations.find(|(of, ..)| *of == shard);
            boot.expect("s2's boot activation").2 = other;
            let recovered = r.shards[hosts::TAKEN].recoveries.first_mut();
            recovered.expect("s2's boot recovery").host = other;
        };
        assert_eq!(
            judged_after(&stopped, &reseeded),
            Some(oracles::SUCCESSIVE_MINTED),
            "a boot owner other than the placement's"
        );
        // The stopped takeover with its shard-record requests cleared, or with the count it left one lower: no
        // compare-and-swap of that incarnation wrote the found record.
        let unswapped = |r: &mut Report| {
            for (key, sent) in &mut r.degraded.restarts.incarnations[first].sent {
                if matches!(key, crate::storage::store::Key::Shard(_)) {
                    *sent = Default::default();
                }
            }
            retotal(r);
        };
        assert_eq!(
            judged_after(&stopped, &unswapped),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a stopped takeover with no request of the shard record"
        );
        let unmoved = |r: &mut Report| r.degraded.restarts.incarnations[first].to -= 1;
        assert_eq!(
            judged_after(&stopped, &unmoved),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a stopped takeover that left another count than the found record's"
        );
        // The predecessor's versions one attempt lower: no version of s2's record holds the count the stopped
        // takeover says it read, and the whole-run bound fails the takeover as one no record placed.
        let unread = |r: &mut Report| {
            let from = r.degraded.restarts.incarnations[first].from;
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| *of == shard)
                .expect("the taken shard");
            let mut read = versions
                .iter_mut()
                .filter(|version| version.attempts == from);
            read.next().expect("the record the takeover read").attempts -= 1;
            read.for_each(|version| version.attempts -= 1);
        };
        assert_eq!(
            judged_after(&stopped, &unread),
            Some(oracles::SUCCESSIVE_BOUND),
            "a stopped takeover that read a count no version holds"
        );
        // After the preempt the next incarnation takes its own preempt, whose reads are fewer than the lineage
        // arm's: five reads of the volume record and of the shard record are over its bound.
        if preempted {
            let over = |r: &mut Report| {
                for (key, sent) in &mut r.degraded.restarts.incarnations[next].sent {
                    let record = matches!(
                        key,
                        crate::storage::store::Key::Volume(_)
                            | crate::storage::store::Key::Shard(_)
                    );
                    if record {
                        sent.reads = 5;
                    }
                }
                retotal(r);
            };
            assert_eq!(
                judged_after(&stopped, &over),
                Some(oracles::SUCCESSIVE_BOUND),
                "a restart through its own preempt with the lineage arm's reads"
            );
        }
        // A second takeover of s2 that ended refused, at the other cell's check: one takeover stops in the cell.
        let restopped = |r: &mut Report| {
            let incarnations = &mut r.degraded.restarts.incarnations;
            let mut again = incarnations[first].clone();
            again.ending = Ending::Refused {
                check: Some(other),
                store: None,
                held: None,
            };
            incarnations.push(again);
        };
        assert_eq!(
            judged_after(&stopped, &restopped),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a second stopped takeover"
        );
        // Attempt counts at the top of their range: no count lies one above, so no bump is read.
        let topped = |r: &mut Report| r.degraded.restarts.incarnations[next].from = u32::MAX;
        assert_eq!(
            judged_after(&stopped, &topped),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation that read the last attempt count"
        );
        let capped = |r: &mut Report| r.degraded.restarts.incarnations[first].from = u32::MAX;
        assert_eq!(
            judged_after(&stopped, &capped),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a stopped takeover that read the last attempt count"
        );
        // The found record is the takeover's committed version of s2's record: one of another volume, or of
        // another shard, with the owner, attempt count and standby kept, is no version of s2's history.
        let foreign = |r: &mut Report| {
            let other = r.shards[0].placement.volume;
            let record = &mut r.degraded.successive.found[0].record;
            assert_ne!(record.active, other);
            record.active = other;
        };
        assert_eq!(
            judged_after(&stopped, &foreign),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a found record of another volume"
        );
        let misplaced = |r: &mut Report| {
            let other = r.shards[0].placement.shard;
            let record = &mut r.degraded.successive.found[0].record;
            assert_ne!(record.shard, other);
            record.shard = other;
        };
        assert_eq!(
            judged_after(&stopped, &misplaced),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a found record of another shard"
        );
        // The shard row's owner and the predecessor's enrolled host both renamed to H3: the layout gives the
        // placement's owner member the host H0.
        let resettled = |r: &mut Report| {
            r.shards[hosts::TAKEN].owner = crate::failover::records::Host::new(H3).expect("H3");
            let enrolled = r.degraded.successive.found[0].enrolled.iter_mut();
            enrolled
                .filter(|(host, _)| *host == H0)
                .for_each(|(host, _)| *host = H3);
        };
        assert_eq!(
            judged_after(&stopped, &resettled),
            Some(oracles::SUCCESSIVE_SEEDED),
            "a shard row under another owner than its placement's"
        );
        // The found state with no pair enrolled for the boot owner: the volume record enrolls the predecessor
        // on either side of the preempt.
        let unenrolled = |r: &mut Report| {
            let enrolled = &mut r.degraded.successive.found[0].enrolled;
            let before = enrolled.len();
            enrolled.retain(|(host, _)| *host != H0);
            assert_eq!(enrolled.len() + 1, before);
        };
        assert_eq!(
            judged_after(&stopped, &unenrolled),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a found state with no pair enrolled for the predecessor"
        );
        // The found record and its equal version of s2's history both of another shard: the version stands in
        // s2's history and names another shard's record, which the two-winners rule fails in any history.
        let rekeyed = |r: &mut Report| {
            let other = r.shards[0].placement.shard;
            let found = r.degraded.successive.found[0].record;
            r.degraded.successive.found[0].record.shard = other;
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| *of == shard)
                .expect("the taken shard");
            let version = versions.iter_mut().find(|version| **version == found);
            version.expect("the found record's version").shard = other;
        };
        assert_eq!(
            judged_after(&stopped, &rekeyed),
            Some(oracles::SUCCESSIVE_TWO_WINNERS),
            "a found record and its version of another shard"
        );
        // The found table with the two hosts' pairs exchanged: the predecessor's pair named as the takeover's own.
        let exchanged = |r: &mut Report| {
            let found = &mut r.degraded.successive.found[0];
            let own = found.own;
            match preempted {
                false => {
                    let other = found.registered.iter().find(|pair| **pair != own);
                    found.own = *other.expect("the predecessor's registration");
                    found.holder = Some(own);
                }
                true => {
                    found.own = predecessor;
                    found.registered = vec![predecessor];
                    found.holder = Some(predecessor);
                }
            }
        };
        assert_eq!(
            judged_after(&stopped, &exchanged),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a found table whose own pair is the predecessor's"
        );
        let reread = |r: &mut Report| {
            let found = &mut r.degraded.successive.found;
            let again = found[0].clone();
            found.push(again);
        };
        assert_eq!(
            judged_after(&stopped, &reread),
            Some(oracles::SUCCESSIVE_STOPPED),
            "a second reading of the found state"
        );
        let retargeted = |r: &mut Report| {
            let returned = r.degraded.restarts.incarnations[next].returned.as_mut();
            returned.expect("the returned target").owner = h3;
        };
        assert_eq!(
            judged_after(&stopped, &retargeted),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a returned target that names another owner"
        );
        // The next incarnation's shard-record reads cleared, its one write kept: it bumped a record it did not read.
        let blind = |r: &mut Report| {
            for (key, sent) in &mut r.degraded.restarts.incarnations[next].sent {
                if matches!(key, crate::storage::store::Key::Shard(_)) {
                    sent.reads = 0;
                }
            }
            retotal(r);
        };
        assert_eq!(
            judged_after(&stopped, &blind),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation that wrote the shard record and read it never"
        );
        // A volume-record row whose counts overflow their sum: the dependency-fault judgment fails a count above
        // its ceiling before the cell's rules sum a row.
        let flooded = |r: &mut Report| {
            for (key, sent) in &mut r.degraded.restarts.incarnations[next].sent {
                if matches!(key, crate::storage::store::Key::Volume(_)) {
                    (sent.reads, sent.writes) = (u64::MAX, 1);
                }
            }
            retotal(r);
        };
        assert_eq!(
            judged_after(&stopped, &flooded),
            Some(oracles::UNCOUNTED),
            "a request row whose counts overflow"
        );
        // The next incarnation's volume-record rows with no read and no write counted: it sent no such request.
        let unread_volume = |r: &mut Report| {
            for (key, sent) in &mut r.degraded.restarts.incarnations[next].sent {
                if matches!(key, crate::storage::store::Key::Volume(_)) {
                    *sent = Default::default();
                }
            }
        };
        assert_eq!(
            judged_after(&stopped, &unread_volume),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation whose volume-record rows count no request"
        );
        // The next incarnation also read another volume's record.
        let revolumed = |r: &mut Report| {
            let other = r.shards[0].placement.volume;
            let of = &mut r.degraded.restarts.incarnations[next];
            assert_ne!(of.volume, other);
            of.sent
                .push((crate::storage::store::Key::Volume(other), foreign_read()));
        };
        assert_eq!(
            judged_after(&stopped, &revolumed),
            Some(oracles::SUCCESSIVE_INTERRUPTED),
            "a next incarnation that read another volume's record"
        );
    }
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    assert_eq!(
        oracles::seeded_boot(&isolated),
        activated(&isolated).first().copied()
    );
    let other = isolated.shards[0].placement.volume;
    let revolumed = |r: &mut Report| {
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories
            .into_iter()
            .find(|(of, _)| *of == shard)
            .expect("the taken shard");
        let mut moved = *versions.last().expect("a version");
        assert_ne!(moved.active, other);
        moved.active = other;
        versions.push(moved);
    };
    assert_eq!(
        judged_after(&isolated, &revolumed),
        Some(oracles::SUCCESSIVE_COLD)
    );
    let unswept = |r: &mut Report| {
        let last = r.shards[hosts::TAKEN].recoveries.last_mut();
        last.expect("H5's recovery").sweep = Some((0, 0));
    };
    assert_eq!(
        judged_after(&isolated, &unswept),
        Some(oracles::SUCCESSIVE_COLD)
    );
    // With the boot recovery absent, the successor's recovery is the first entry; its skipped sweep still fails.
    let unbooted = |r: &mut Report| {
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        recoveries.remove(0);
        recoveries.last_mut().expect("H5's recovery").sweep = None;
    };
    assert_eq!(
        judged_after(&isolated, &unbooted),
        Some(oracles::SUCCESSIVE_COLD),
        "a successor's recovery with no sweep and no boot recovery before it"
    );
    // With the boot activation and the boot recovery both absent, the successor's are the first entries: the
    // report holds no activation of the seeded boot tenure, and the minted rule fails it before the sweep is read.
    let unseeded = |r: &mut Report| {
        let at = r
            .evidence
            .activations
            .iter()
            .position(|(of, ..)| *of == shard);
        r.evidence
            .activations
            .remove(at.expect("s2's boot activation"));
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        recoveries.remove(0);
        recoveries.last_mut().expect("H5's recovery").sweep = Some((0, 0));
    };
    assert_eq!(
        judged_after(&isolated, &unseeded),
        Some(oracles::SUCCESSIVE_MINTED),
        "a successor's empty sweep with no boot activation and no boot recovery"
    );
    // A deposed observation labeled with its successor's tenure, and a second observation of one shard, each
    // leave the offered witness unreached: each takeover deposes the shard's boot tenure once.
    let successor = activated(&isolated)[1].0;
    for at in 0..3 {
        let mut relabeled = isolated.clone();
        assert_ne!(relabeled.degraded.successive.deposed[at].tenure, successor);
        relabeled.degraded.successive.deposed[at].tenure = successor;
        assert_eq!(
            unrun(&relabeled),
            Some(hosts::DEPOSED_OFFERED),
            "deposed tenure {at}"
        );
    }
    let mut twice = isolated.clone();
    let again = twice.degraded.successive.deposed[2].clone();
    twice.degraded.successive.deposed.push(again);
    assert_eq!(unrun(&twice), Some(hosts::DEPOSED_OFFERED));
    // A copy of H5's warm recovery under another generation than the boot record's: the copy is also a recovery
    // that no activation names, which the cold rule reads in the same judgment as the generation.
    let regenerated = |r: &mut Report| {
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        let mut other = *recoveries.last().expect("H5's recovery");
        other.tenure.g += 1;
        recoveries.push(other);
    };
    assert_eq!(
        judged_after(&isolated, &regenerated),
        Some(oracles::SUCCESSIVE_COLD),
        "a warm recovery of another generation"
    );
    // A deposed observation of a shard whose takeover logged no reservation command: no preempt came before it.
    // For s2 the minted rule fails the tenure too, acquired through no arm's commands.
    for at in 1..=3 {
        let mut unfenced = isolated.clone();
        let incarnations = unfenced.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .find(|of| of.shard == at && of.takeover && served(of).is_some());
        taken.expect("the shard's takeover").commands.clear();
        match at == SHARD {
            true => assert_eq!(judged(&unfenced), Some(oracles::SUCCESSIVE_MINTED)),
            false => assert_eq!(unrun(&unfenced), Some(hosts::DEPOSED_OFFERED), "shard {at}"),
        }
        assert!(unreached(&unfenced, hosts::DEPOSED_OFFERED), "shard {at}");
    }
    // A shard's takeover logged on another host, or with a tenure the shard did not activate: the preempt that
    // came before the observation is then no preempt of the shard's successor.
    for at in 1..=3 {
        let incarnations = isolated.degraded.restarts.incarnations.iter();
        let takeover = incarnations
            .into_iter()
            .position(|of| of.shard == at && of.takeover && served(of).is_some())
            .expect("the shard's takeover");
        // For s2 the minted rule fails the report first: the takeover's tenure is then one s2 did not activate.
        let refused = |report: &Report| match at == SHARD {
            true => judged(report) == Some(oracles::SUCCESSIVE_MINTED),
            false => unrun(report) == Some(hosts::DEPOSED_OFFERED),
        };
        // A takeover logged on another host is under another host than its store actor's, which the bound fails
        // where the minted rule does not fail it first; the witness reads unreached.
        let mut elsewhere = isolated.clone();
        let taken = &mut elsewhere.degraded.restarts.incarnations[takeover];
        taken.host = if taken.host == H3 { H5 } else { H3 };
        let rule = match at == SHARD {
            true => oracles::SUCCESSIVE_MINTED,
            false => oracles::SUCCESSIVE_BOUND,
        };
        assert_eq!(judged(&elsewhere), Some(rule), "shard {at}");
        assert!(unreached(&elsewhere, hosts::DEPOSED_OFFERED), "shard {at}");
        // The takeover's count after its run, its returned target and its tenure one attempt up, the count it read
        // kept: it left the record two attempts above the count it read, which is no one bump.
        let mut overshot = isolated.clone();
        let taken = &mut overshot.degraded.restarts.incarnations[takeover];
        taken.to += 1;
        taken
            .returned
            .as_mut()
            .expect("the returned target")
            .attempts += 1;
        if let Ending::Tenure { tenure, .. } = &mut taken.ending {
            tenure.a += 2;
        }
        assert!(refused(&overshot), "shard {at}");
        assert!(unreached(&overshot, hosts::DEPOSED_OFFERED), "shard {at}");
        // The shard's activation of the tenure its takeover returned removed, the takeover and its bump kept: the
        // shard did not activate the tenure that deposed its boot tenure. For s2 the minted rule fails the report
        // by its comparison of the returned tenures with the activated ones.
        let mut unactivated = isolated.clone();
        let returned = served(&isolated.degraded.restarts.incarnations[takeover]);
        let activations = &mut unactivated.evidence.activations;
        activations.retain(|(of, tenure, _, _)| !(of.get() == at && Some(*tenure) == returned));
        assert_eq!(activations.len() + 1, isolated.evidence.activations.len());
        let publisher = returned.expect("the takeover's tenure");
        hosts::carried(&mut unactivated, at, publisher, None);
        assert!(refused(&unactivated), "shard {at}");
        assert!(
            unreached(&unactivated, hosts::DEPOSED_OFFERED),
            "shard {at}"
        );
        // The takeover's returned target, its tenure and the shard's activation of it under another generation:
        // no version of the shard's record names that target.
        let mut unrecorded = isolated.clone();
        let other = crate::net::ownership::ShardGeneration::new(9).expect("a generation");
        let taken = &mut unrecorded.degraded.restarts.incarnations[takeover];
        let returned = served(taken).expect("the takeover's tenure");
        taken
            .returned
            .as_mut()
            .expect("the returned target")
            .generation = other;
        if let Ending::Tenure { tenure, .. } = &mut taken.ending {
            tenure.g = other.get();
        }
        for (of, tenure, _, _) in &mut unrecorded.evidence.activations {
            if of.get() == at && *tenure == returned {
                tenure.g = other.get();
            }
        }
        hosts::carried(&mut unrecorded, at, returned, None);
        assert!(refused(&unrecorded), "shard {at}");
    }
    // s2's boot activation removed, its boot recovery kept: the seeded boot tenure activated once.
    let unbooted_activation = |r: &mut Report| {
        let at = r
            .evidence
            .activations
            .iter()
            .position(|(of, ..)| *of == shard);
        r.evidence
            .activations
            .remove(at.expect("s2's boot activation"));
    };
    assert_eq!(
        judged_after(&isolated, &unbooted_activation),
        Some(oracles::SUCCESSIVE_MINTED),
        "no activation of the seeded boot tenure"
    );
    // An untouched shard's record with a version one attempt below the version before it, under one owner.
    let regressed = |r: &mut Report| {
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 4)
            .expect("a shard no host took over");
        let last = *versions.last().expect("a version");
        let mut lower = last;
        lower.attempts -= 1;
        versions.extend([lower, last]);
    };
    assert_eq!(
        judged_after(&isolated, &regressed),
        Some(oracles::SUCCESSIVE_TWO_WINNERS),
        "a version below the version before it"
    );
    // H0's versions of s2 after the seeded one removed, and H5's takeover, its target, its versions, its
    // activation and its recovery one attempt lower: H5 activated the boot tenure's generation and attempt.
    let reused = |r: &mut Report| {
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let seeded = versions[0].attempts;
        versions.retain(|version| version.owner.get() != H0 || version.attempts == seeded);
        let lower = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H5);
        lower.for_each(|version| version.attempts = seeded + 1);
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let taken = taken.expect("H5's takeover");
        (taken.from, taken.to) = (seeded, seeded + 1);
        let target = taken.returned.as_mut().expect("the returned target");
        target.attempts = seeded + 1;
        let tenure = super::owners::tenure_at(*target);
        if let Ending::Tenure { tenure: served, .. } = &mut taken.ending {
            *served = tenure;
        }
        let mut activations = r.evidence.activations.iter_mut();
        let ran = activations.rfind(|(of, ..)| *of == shard);
        ran.expect("H5's activation").1 = tenure;
        let recovered = r.shards[hosts::TAKEN].recoveries.last_mut();
        recovered.expect("H5's recovery").tenure = tenure;
        reread(r, SHARD);
    };
    assert_eq!(
        judged_after(&isolated, &reused),
        Some(oracles::SUCCESSIVE_MINTED),
        "the boot tenure's generation and attempt activated on another host"
    );
    // s2's versions before the takeover, its shard row's owner, its boot activation and its boot recovery under
    // H3: the placement seeds member 0, whose host the layout gives as H0, and the seeded rule fails the row.
    let reowned = |r: &mut Report| {
        let other = crate::failover::records::Host::new(H3).expect("H3");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let seeded = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H0);
        seeded.for_each(|version| version.owner = other);
        r.shards[hosts::TAKEN].owner = other;
        let mut activations = r.evidence.activations.iter_mut();
        let boot = activations.find(|(of, ..)| *of == shard);
        boot.expect("s2's boot activation").2 = other;
        let recovered = r.shards[hosts::TAKEN].recoveries.first_mut();
        recovered.expect("s2's boot recovery").host = other;
    };
    assert_eq!(
        judged_after(&isolated, &reowned),
        Some(oracles::SUCCESSIVE_SEEDED),
        "a boot owner other than the host the layout gives the placement's member"
    );
    // s2's record, its incarnations and their volume-record requests on another placed volume from the seed on:
    // no version moves, and s2 was never on the volume its placement names.
    let replaced = |r: &mut Report| {
        let other = r.shards[0].placement.volume;
        assert_ne!(r.shards[hosts::TAKEN].placement.volume, other);
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        versions
            .iter_mut()
            .for_each(|version| version.active = other);
        for of in &mut r.degraded.restarts.incarnations {
            if of.shard == SHARD {
                of.volume = other;
                if let Some(reply) = of.replied.as_mut() {
                    reply.active = other;
                }
                for (key, _) in &mut of.sent {
                    if let crate::storage::store::Key::Volume(volume) = key {
                        *volume = other;
                    }
                }
            }
        }
        retotal(r);
    };
    assert_eq!(
        judged_after(&isolated, &replaced),
        Some(oracles::SUCCESSIVE_COLD),
        "a record seeded on another volume than the placement's"
    );
    // An untouched shard's history with no version: the report holds no record of that shard.
    let emptied = |r: &mut Report| {
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| of.get() == 4)
            .expect("a shard no host took over");
        versions.clear();
    };
    assert_eq!(
        judged_after(&isolated, &emptied),
        Some(oracles::SUCCESSIVE_TWO_WINNERS),
        "a history with no version"
    );
    // s2's last version one attempt higher: the record ends above the target H5's takeover returned.
    let raised = |r: &mut Report| {
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        versions.last_mut().expect("H5's record").attempts += 1;
    };
    assert_eq!(
        judged_after(&isolated, &raised),
        Some(oracles::SUCCESSIVE_MINTED),
        "a record that ends above the last returned target"
    );
    // An untouched shard's history removed: the report holds no version of that shard's record.
    let unrecorded = |r: &mut Report| r.evidence.histories.retain(|(of, _)| of.get() != 4);
    assert_eq!(
        judged_after(&isolated, &unrecorded),
        Some(oracles::SUCCESSIVE_TWO_WINNERS),
        "a shard with no history"
    );
    // s2's boot activation exchanged with its successor's: the successor's tenure then activated first.
    let inverted = |r: &mut Report| {
        let of_s2: Vec<usize> = (r.evidence.activations.iter().enumerate())
            .filter(|(_, (of, ..))| *of == shard)
            .map(|(at, _)| at)
            .collect();
        r.evidence.activations.swap(of_s2[0], of_s2[1]);
    };
    assert_eq!(
        judged_after(&isolated, &inverted),
        Some(oracles::SUCCESSIVE_MINTED),
        "a successor's activation before the boot tenure's"
    );
    // A second history of s2 with one version: an attempt s2's history holds, under another owner.
    let doubled = |r: &mut Report| {
        let histories = &mut r.evidence.histories;
        let (of, versions) = (histories.iter()).find(|(of, _)| *of == shard).expect("s2");
        let mut other = *versions.last().expect("a version");
        other.owner = crate::failover::records::Host::new(H3).expect("H3");
        let again = (*of, vec![other]);
        histories.push(again);
    };
    assert_eq!(
        judged_after(&isolated, &doubled),
        Some(oracles::SUCCESSIVE_TWO_WINNERS),
        "two histories of one shard"
    );
    // One more restart of H5 that read s2's last record and one volume record, ended with a tenure whose bring-up
    // opened no session or that the fleet dropped, and logged no returned target.
    for ending in [Ending::Unopened, Ending::Discarded] {
        let targetless = |r: &mut Report| {
            let incarnations = &mut r.degraded.restarts.incarnations;
            let taken = incarnations
                .iter()
                .rfind(|of| of.shard == SHARD && of.takeover);
            let mut again = taken.expect("H5's takeover").clone();
            again.takeover = false;
            (again.from, again.returned) = (again.to, None);
            again.commands.clear();
            again
                .sent
                .retain(|(key, _)| matches!(key, crate::storage::store::Key::Volume(_)));
            again.sent.truncate(1);
            again.sent[0].1 = foreign_read();
            again.ending = ending.clone();
            incarnations.push(again);
            retotal(r);
        };
        assert_eq!(
            judged_after(&isolated, &targetless),
            Some(oracles::SUCCESSIVE_MINTED),
            "an acquired tenure with no returned target: {ending:?}"
        );
    }
    // H5's takeover of s2 once more, with its activation, its recovery and its requests: one tenure activated
    // twice.
    let repeated = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let taken = incarnations
            .iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let again = taken.expect("H5's takeover").clone();
        incarnations.push(again);
        let activations = &mut r.evidence.activations;
        let last = activations.iter().rfind(|(of, ..)| *of == shard);
        let last = *last.expect("H5's activation");
        activations.push(last);
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        let last = *recoveries.last().expect("H5's recovery");
        recoveries.push(last);
        retotal(r);
    };
    assert_eq!(
        judged_after(&isolated, &repeated),
        Some(oracles::SUCCESSIVE_MINTED),
        "one tenure activated twice"
    );
    // One more restart of H5 through its own preempt, with a version of s2's record one attempt higher, a returned
    // target and tenure of that attempt, its activation, its warm recovery and a restart's requests: the judgment
    // passes it, and fails it with the target and the version under H3 or with no reservation command.
    type Rebump<'a> = &'a dyn Fn(&mut Incarnation, &mut crate::failover::records::ShardRecord);
    let rebumped = |r: &mut Report, alter: Rebump<'_>| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let taken = incarnations
            .iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let mut again = taken.expect("H5's takeover").clone();
        again.takeover = false;
        (again.from, again.to) = (again.to, again.to + 1);
        let target = again.returned.as_mut().expect("the returned target");
        target.attempts += 1;
        let tenure = super::owners::tenure_at(*target);
        again.ending = Ending::Tenure {
            tenure,
            charged: 0,
            deferred: 0,
        };
        again.commands = oracles::resumed_commands(true).to_vec();
        for (key, sent) in &mut again.sent {
            match key {
                crate::storage::store::Key::Shard(_) => (sent.reads, sent.writes) = (2, 1),
                crate::storage::store::Key::Volume(_) => sent.reads = sent.reads.min(4),
                _ => {}
            }
        }
        let host = crate::failover::records::Host::new(again.host).expect("H5");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let mut bumped = *versions.last().expect("H5's record");
        bumped.attempts += 1;
        again.replied = versions.last().copied();
        alter(&mut again, &mut bumped);
        versions.push(bumped);
        r.degraded.restarts.incarnations.push(again);
        r.evidence
            .activations
            .push((shard, tenure, host, BringUp::Served));
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        let mut recovered = *recoveries.last().expect("H5's recovery");
        recovered.tenure = tenure;
        recoveries.push(recovered);
        retotal(r);
    };
    assert_eq!(
        judged_after(&isolated, &|r| rebumped(r, &|_, _| ())),
        None,
        "one more restart of H5 by its own bump"
    );
    // The same restart with its returned target, its version, its activation and its recovery kept, under the ending
    // of a tenure the fleet dropped, which the incarnation acquired and never served, and under each ending that
    // names no tenure: each fails, since a returned target stands under a served tenure or an unopened one alone.
    // Under the ending of a tenure whose session did not open, which keeps its target, the report passes.
    let unserved = [
        Ending::Discarded,
        Ending::Refused {
            check: None,
            store: None,
            held: None,
        },
        Ending::Waits,
        Ending::Unnamed,
    ];
    for ending in unserved {
        let ended = |r: &mut Report| rebumped(r, &|again, _| again.ending = ending.clone());
        assert_eq!(
            judged_after(&isolated, &ended),
            Some(oracles::SUCCESSIVE_MINTED),
            "{ending:?}"
        );
    }
    let sessionless = |r: &mut Report| rebumped(r, &|again, _| again.ending = Ending::Unopened);
    assert_eq!(
        judged_after(&isolated, &sessionless),
        None,
        "a returned target under the ending of a tenure whose session did not open"
    );
    let misowned = |r: &mut Report| {
        rebumped(r, &|again, bumped| {
            let other = crate::failover::records::Host::new(H3).expect("H3");
            again.returned.as_mut().expect("the returned target").owner = other;
            bumped.owner = other;
        })
    };
    assert_eq!(
        judged_after(&isolated, &misowned),
        Some(oracles::SUCCESSIVE_MINTED),
        "a returned target and its version under another host than the incarnation's"
    );
    let uncommanded = |r: &mut Report| rebumped(r, &|again, _| again.commands.clear());
    assert_eq!(
        judged_after(&isolated, &uncommanded),
        Some(oracles::SUCCESSIVE_MINTED),
        "an acquired tenure with no reservation command"
    );
    // One more restart of H5 with a version of s2's record one attempt higher, a returned target and tenure of
    // that attempt, its activation and its warm recovery, and one read of the volume record: no request of the
    // shard record produced the tenure.
    let unbumped = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let taken = incarnations
            .iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let mut again = taken.expect("H5's takeover").clone();
        again.takeover = false;
        (again.from, again.to) = (again.to, again.to + 1);
        let target = again.returned.as_mut().expect("the returned target");
        target.attempts += 1;
        let tenure = super::owners::tenure_at(*target);
        again.ending = Ending::Tenure {
            tenure,
            charged: 0,
            deferred: 0,
        };
        again.commands = oracles::resumed_commands(true).to_vec();
        again
            .sent
            .retain(|(key, _)| matches!(key, crate::storage::store::Key::Volume(_)));
        again.sent.truncate(1);
        again.sent[0].1 = foreign_read();
        let host = crate::failover::records::Host::new(again.host).expect("H5");
        incarnations.push(again);
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let mut bumped = *versions.last().expect("H5's record");
        bumped.attempts += 1;
        versions.push(bumped);
        reread(r, SHARD);
        r.evidence
            .activations
            .push((shard, tenure, host, BringUp::Served));
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        let mut recovered = *recoveries.last().expect("H5's recovery");
        recovered.tenure = tenure;
        recoveries.push(recovered);
        retotal(r);
    };
    assert_eq!(
        judged_after(&isolated, &unbumped),
        Some(oracles::SUCCESSIVE_MINTED),
        "an acquired tenure with no request of the shard record"
    );
    // One more restart of H5 that returned a tenure of s2 one attempt up, under the takeover's commands and with
    // no version of s2's record at that attempt, no activation and no recovery: no version names the target it
    // returned and no restart's arm produced it, which the judgment reads before it reads the activations.
    let minted = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let taken = incarnations
            .iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let mut again = taken.expect("H5's takeover").clone();
        again.takeover = false;
        (again.from, again.to) = (again.to, again.to + 1);
        again
            .returned
            .as_mut()
            .expect("the returned target")
            .attempts += 1;
        if let Ending::Tenure { tenure, .. } = &mut again.ending {
            tenure.a += 2;
        }
        incarnations.push(again);
        reread(r, SHARD);
    };
    assert_eq!(
        judged_after(&isolated, &minted),
        Some(oracles::SUCCESSIVE_MINTED),
        "a returned target that no version of s2's record names, under a takeover's commands"
    );
    // The same restart ending with a tenure whose bring-up opened no session, which keeps the target no version
    // names, or with one the fleet dropped, which the judgment fails with a target or with none.
    for ending in [Ending::Unopened, Ending::Discarded] {
        let unopened = |r: &mut Report| {
            minted(r);
            let again = r.degraded.restarts.incarnations.last_mut();
            again.expect("the added restart").ending = ending.clone();
        };
        assert_eq!(
            judged_after(&isolated, &unopened),
            Some(oracles::SUCCESSIVE_MINTED),
            "{ending:?}"
        );
    }
    // One more restart of H5 by its own bump, with its version, its commands and its requests, as the judgment
    // passes it above, and with its activation and its recovery removed: the judgment admits the bump, and s2 did
    // not activate the tenure it returned. So with the ending of a tenure whose session did not open, which counts
    // by the target it returned.
    let unactivated_bump = |r: &mut Report, alter: Rebump<'_>| {
        rebumped(r, alter);
        r.evidence.activations.pop();
        r.shards[hosts::TAKEN].recoveries.pop();
    };
    assert_eq!(
        judged_after(&isolated, &|r| unactivated_bump(r, &|_, _| ())),
        Some(oracles::SUCCESSIVE_MINTED),
        "a returned tenure that s2 did not activate"
    );
    let unopened =
        |r: &mut Report| unactivated_bump(r, &|again, _| again.ending = Ending::Unopened);
    assert_eq!(
        judged_after(&isolated, &unopened),
        Some(oracles::SUCCESSIVE_MINTED),
        "an unopened tenure that s2 did not activate"
    );
    // A warm recovery of the boot generation for a tenure no activation names.
    let orphaned = |r: &mut Report| {
        let recoveries = &mut r.shards[hosts::TAKEN].recoveries;
        let mut other = *recoveries.last().expect("H5's recovery");
        other.tenure.a += 2;
        recoveries.push(other);
    };
    assert_eq!(
        judged_after(&isolated, &orphaned),
        Some(oracles::SUCCESSIVE_COLD),
        "a recovery with no activation"
    );
    // A later deposed tenure logged as holding its INVALIDATE, with no conflict: the first alone holds.
    for at in [1, 2] {
        let mut holding = isolated.clone();
        let of = &mut holding.degraded.successive.deposed[at];
        (of.held, of.conflicted) = (true, 0);
        assert_eq!(
            unrun(&holding),
            Some(hosts::DEPOSED_OFFERED),
            "deposed tenure {at} held"
        );
    }
    // Each deposed tenure that offered its FILL first needs its own Reservation Conflict.
    for at in [1, 2] {
        let mut quiet = isolated.clone();
        assert!(!quiet.degraded.successive.deposed[at].held);
        quiet.degraded.successive.deposed[at].conflicted = 0;
        assert_eq!(
            unrun(&quiet),
            Some(hosts::RESERVATION_CONFLICT),
            "deposed tenure {at} met no Reservation Conflict"
        );
    }
    let third = passing(&Config::successive(1, Cell::ThirdHost));
    assert_eq!(
        oracles::seeded_boot(&third),
        activated(&third).first().copied()
    );
    let unrecovered = |r: &mut Report| {
        r.shards[hosts::TAKEN].recoveries.pop();
    };
    assert_eq!(
        judged_after(&third, &unrecovered),
        Some(oracles::SUCCESSIVE_COLD),
        "the third host's activation with no recovery"
    );
    // H5's last version of s2's record with another shard inside it: filed under s2, it is no record of s2.
    let misfiled = |r: &mut Report| {
        let other = r.shards[0].placement.shard;
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let mut written = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H5);
        written.next_back().expect("H5's last version").shard = other;
    };
    assert_eq!(
        judged_after(&third, &misfiled),
        Some(oracles::SUCCESSIVE_TWO_WINNERS),
        "a version of another shard in s2's history"
    );
    // The third host, in its designation, its versions of the record, its takeover with its store actor and
    // returned target, its activation and its recovery, replaced by a host and an actor of no member.
    let estranged = |r: &mut Report, actor: u32| {
        let stranger = crate::failover::records::Host::new(1099).expect("a host");
        let last = *activated(r).last().expect("the third host's activation");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        for version in versions.iter_mut() {
            if version.owner.get() == last.1 {
                version.owner = stranger;
            }
            if version
                .standby
                .is_some_and(|standby| standby.get() == last.1)
            {
                version.standby = Some(stranger);
            }
        }
        let mut activations = r.evidence.activations.iter_mut();
        let ran = activations.rfind(|(of, ..)| *of == shard);
        ran.expect("the third host's activation").2 = stranger;
        let recovered = r.shards[hosts::TAKEN].recoveries.last_mut();
        recovered.expect("the third host's recovery").host = stranger;
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let taken = taken.expect("the third host's takeover");
        (taken.host, taken.actor) = (stranger.get(), actor);
        taken.returned.as_mut().expect("the returned target").owner = stranger;
        reread(r, SHARD);
        retotal(r);
    };
    let foreign = |r: &mut Report| estranged(r, super::restarting::owner_actor(9));
    assert_eq!(
        judged_after(&third, &foreign),
        Some(oracles::SUCCESSIVE_BOUND),
        "a takeover of a host that is no member"
    );
    // The same host under a member's store actor: the layout gives the member another host. With that member's
    // seeded shard reported under the host too, the seeded rule fails the row.
    let adopted = |r: &mut Report| estranged(r, super::restarting::owner_actor(2));
    let renamed = |r: &mut Report| {
        let seeded = (r.shards.iter_mut()).find(|cell| cell.placement.owner == 2);
        let seeded = seeded.expect("the shard member 2 owns");
        seeded.owner = crate::failover::records::Host::new(1099).expect("a host");
        adopted(r);
    };
    assert_eq!(
        judged_after(&third, &renamed),
        Some(oracles::SUCCESSIVE_SEEDED),
        "a member's shard row under a host the layout does not give it"
    );
    assert_eq!(
        judged_after(&third, &adopted),
        Some(oracles::SUCCESSIVE_BOUND),
        "a member's store actor under a host the layout does not give it"
    );
    // H5's crash, the script's second episode, not fired, or fired after the third host's takeover: the third
    // host then took over from a successor the run did not lose first.
    let taken = (third.degraded.restarts.incarnations.iter())
        .rfind(|of| of.shard == SHARD && of.takeover)
        .expect("the third host's takeover");
    for fired in [None, Some(taken.round + 1)] {
        let mut unlost = third.clone();
        unlost.hosts.fired[1] = fired;
        assert_eq!(judged(&unlost), None, "{fired:?}");
        assert!(unreached(&unlost, hosts::THIRD_HOST), "{fired:?}");
    }
    // The shard rows of s0 and s2 with their placements' shards exchanged: neither row describes the shard the
    // layout places at its index.
    let reshuffled = |r: &mut Report| {
        let (s0, s2) = (
            r.shards[0].placement.shard,
            r.shards[hosts::TAKEN].placement.shard,
        );
        (
            r.shards[0].placement.shard,
            r.shards[hosts::TAKEN].placement.shard,
        ) = (s2, s0);
    };
    assert_eq!(
        judged_after(&third, &reshuffled),
        Some(oracles::SUCCESSIVE_SEEDED),
        "shard rows that name each other's shard"
    );
    // An untouched shard row on another shard's volume.
    let revolumed = |r: &mut Report| r.shards[4].placement.volume = r.shards[0].placement.volume;
    assert_eq!(
        judged_after(&third, &revolumed),
        Some(oracles::SUCCESSIVE_SEEDED),
        "a shard row on another volume than its layout's"
    );
    // H5 replaced throughout s2's story by another member, the shard row's standby with it: the layout gives
    // the placement's standby member the host H5.
    let reseated = |r: &mut Report| {
        let third = activated(r).last().expect("the third host's activation").1;
        let member = (1..=4usize).find(|member| 1001 + *member as u64 != third);
        let member = member.expect("a member other than H0, H5 and the third host");
        let to = crate::failover::records::Host::new(1001 + member as u64).expect("a host");
        let renamed = |host: &mut crate::failover::records::Host| {
            if host.get() == H5 {
                *host = to;
            }
        };
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        for version in versions.iter_mut() {
            renamed(&mut version.owner);
            version.standby.iter_mut().for_each(renamed);
        }
        for (of, _, host, _) in &mut r.evidence.activations {
            if *of == shard {
                renamed(host);
            }
        }
        (r.shards[hosts::TAKEN].recoveries.iter_mut()).for_each(|of| renamed(&mut of.host));
        for of in &mut r.degraded.restarts.incarnations {
            if of.shard == SHARD && of.host == H5 {
                (of.host, of.actor) = (to.get(), super::restarting::owner_actor(member));
                of.returned
                    .iter_mut()
                    .for_each(|target| renamed(&mut target.owner));
            }
        }
        r.shards[hosts::TAKEN].standby = to;
        retotal(r);
    };
    assert_eq!(
        judged_after(&third, &reseated),
        Some(oracles::SUCCESSIVE_SEEDED),
        "a shard row under another standby than its placement's"
    );
    // H5's versions of s2's record with H3 as standby: the third host's takeover read no record that names it.
    let undesignated = |r: &mut Report| {
        let other = crate::failover::records::Host::new(H3).expect("H3");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let written = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H5);
        written.for_each(|version| version.standby = version.standby.map(|_| other));
        reread(r, SHARD);
    };
    assert_eq!(
        judged_after(&third, &undesignated),
        Some(oracles::SUCCESSIVE_MINTED),
        "a takeover that read a record naming another standby"
    );
    // The third host's takeover with a reply of s2's record that names H3 standby, the record's versions as the run
    // wrote them: the record that takeover's own read returned does not name its host.
    let misreplied = |r: &mut Report| {
        let other = crate::failover::records::Host::new(H3).expect("H3");
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let reply = taken.expect("the third host's takeover").replied.as_mut();
        reply.expect("the reply to the takeover's read").standby = Some(other);
    };
    assert_eq!(
        judged_after(&third, &misreplied),
        Some(oracles::SUCCESSIVE_MINTED),
        "a takeover whose own read returned a record naming another standby"
    );
    // H5's versions of s2's record under H3: no version names the target H5's takeover returned.
    let unwritten = |r: &mut Report| {
        let other = crate::failover::records::Host::new(H3).expect("H3");
        let histories = r.evidence.histories.iter_mut();
        let (_, versions) = (histories.into_iter())
            .find(|(of, _)| *of == shard)
            .expect("s2");
        let written = versions
            .iter_mut()
            .filter(|version| version.owner.get() == H5);
        written.for_each(|version| version.owner = other);
        reread(r, SHARD);
    };
    assert_eq!(
        judged_after(&third, &unwritten),
        Some(oracles::SUCCESSIVE_MINTED),
        "a returned target that no version of the record names"
    );
    // A takeover that served and also read another volume's record than the seeded record's active volume.
    let strayed = |r: &mut Report| {
        let other = r.shards[0].placement.volume;
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let taken = taken.expect("the third host's takeover");
        assert_ne!(taken.volume, other);
        (taken.sent).push((crate::storage::store::Key::Volume(other), foreign_read()));
    };
    assert_eq!(
        judged_after(&third, &strayed),
        Some(oracles::SUCCESSIVE_COLD),
        "a serving takeover that read another volume's record"
    );
    // The same takeover with its returned target cleared: its ending says it acquired a tenure, and the minted
    // rule fails an acquired tenure with no returned target before the cold rule reads the takeover's requests.
    let untargeted = |r: &mut Report| {
        strayed(r);
        let incarnations = r.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        taken.expect("the third host's takeover").returned = None;
    };
    assert_eq!(
        judged_after(&third, &untargeted),
        Some(oracles::SUCCESSIVE_MINTED),
        "a serving takeover that read another volume's record, with no returned target"
    );
    // One read of another volume's record under the last takeover's owner actor, in the whole-run counts alone:
    // a request outside every incarnation.
    let outside = |r: &mut Report| {
        let other = r.shards[0].placement.volume;
        let incarnations = r.degraded.restarts.incarnations.iter();
        let taken = incarnations
            .into_iter()
            .rfind(|of| of.shard == SHARD && of.takeover);
        let actor = taken.expect("the third host's takeover").actor;
        let key = crate::storage::store::Key::Volume(other);
        (r.degraded.restarts.totals).push(((actor, key), foreign_read()));
    };
    assert_eq!(
        judged_after(&third, &outside),
        Some(oracles::SUCCESSIVE_BOUND),
        "a request of an owner actor outside its incarnations"
    );
    // A serving takeover with its commands, its returned target and its shard-record write cleared: its ending
    // alone says it served. The minted rule fails the acquired tenure with no returned target, and the witness
    // reads unreached.
    for at in [0, 1] {
        let mut hollow = third.clone();
        let incarnations = hollow.degraded.restarts.incarnations.iter_mut();
        let taken = incarnations
            .into_iter()
            .filter(|of| of.shard == SHARD && of.takeover && served(of).is_some())
            .nth(at)
            .expect("a serving takeover of s2, behind H5's takeovers stopped while its step 1 waits for the fence's mark of H0's entry");
        taken.commands.clear();
        taken.returned = None;
        for (key, sent) in &mut taken.sent {
            if matches!(key, crate::storage::store::Key::Shard(_)) {
                sent.writes = 0;
            }
        }
        retotal(&mut hollow);
        assert_eq!(
            judged(&hollow),
            Some(oracles::SUCCESSIVE_MINTED),
            "takeover {at}"
        );
        assert!(unreached(&hollow, hosts::THIRD_HOST), "takeover {at}");
    }
    // The second and third activations exchanged: three hosts, out of the order of their takeovers.
    let mut disordered = third.clone();
    let of_s2: Vec<usize> = (disordered.evidence.activations.iter().enumerate())
        .filter(|(_, (of, ..))| *of == shard)
        .map(|(at, _)| at)
        .collect();
    disordered.evidence.activations.swap(of_s2[1], of_s2[2]);
    assert_eq!(unrun(&disordered), Some(hosts::THIRD_HOST));
    // H5's takeover, the first that served s2, logged a round after the crash of H5 fired: the crash that lost the
    // first successor does not lie between the two takeovers.
    let crashed = third.hosts.fired[1].expect("the crash of H5");
    let mut late = third.clone();
    let mut takeovers = late.degraded.restarts.incarnations.iter_mut();
    let first = takeovers.find(|of| of.shard == SHARD && of.takeover && served(of).is_some());
    let first = first.expect("H5's serving takeover of s2, behind its takeovers stopped while its step 1 waits for the fence's mark of H0's entry");
    assert!(first.round <= crashed);
    first.round = crashed + 1;
    assert_eq!(unrun(&late), Some(hosts::THIRD_HOST));
    // The third host's takeover, with its store actor, its activation and its recovery, moved to H0: three
    // activations on two hosts. The minted rule fails the returned target, which no version of s2's record names,
    // and the witness reads unreached.
    let mut repeated = third.clone();
    let h0 = crate::failover::records::Host::new(H0).expect("H0");
    let mut activations = repeated.evidence.activations.iter_mut();
    let last = activations.rfind(|(of, ..)| *of == shard);
    last.expect("the third host's activation").2 = h0;
    let recovered = repeated.shards[hosts::TAKEN].recoveries.last_mut();
    recovered.expect("the third host's recovery").host = h0;
    let incarnations = repeated.degraded.restarts.incarnations.iter_mut();
    let taken = incarnations
        .into_iter()
        .rfind(|of| of.shard == SHARD && of.takeover);
    let taken = taken.expect("the third host's takeover");
    (taken.host, taken.actor) = (H0, super::restarting::owner_actor(0));
    taken.returned.as_mut().expect("the returned target").owner = h0;
    retotal(&mut repeated);
    assert_eq!(judged(&repeated), Some(oracles::SUCCESSIVE_MINTED));
    assert!(unreached(&repeated, hosts::THIRD_HOST));
}

/// The whole-run request bound of a successive cell holds the incarnations of the last round a report can hold. In
/// the isolated-owner report H5's takeover that serves s2, logged at that round with its requests taken out of its
/// actor's whole-run counts, fails the bound for requests outside an incarnation, and with a page count no version
/// of s2's record holds it fails the bound at that round. With its requests in the whole-run counts it passes.
#[test]
fn the_successive_bound_holds_an_incarnation_of_the_last_round_a_report_can_hold() {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let incarnations = &isolated.degraded.restarts.incarnations;
    let serves = |of: &Incarnation| of.shard == SHARD && of.takeover && served(of).is_some();
    let at = incarnations.iter().position(serves);
    let at = at.expect("H5's takeover that serves s2");
    let actor = super::restarting::owner_actor(hosts::TAKER);
    assert_eq!(incarnations[at].actor, actor);
    let mut moved = isolated.clone();
    moved.degraded.restarts.incarnations[at].round = u64::MAX;
    // The takeover's requests leave its actor's whole-run counts, and a row they emptied leaves with them.
    let mut uncounted = moved.clone();
    let totals = &mut uncounted.degraded.restarts.totals;
    for (key, sent) in &incarnations[at].sent {
        let mut rows = totals.iter_mut();
        let (_, total) = rows
            .find(|(of, _)| *of == (actor, *key))
            .expect("the key's whole-run row");
        total.reads -= sent.reads;
        total.writes -= sent.writes;
        total.stopped -= sent.stopped;
    }
    totals.retain(|(_, sent)| *sent != Default::default());
    let outside = "the whole run: requests outside an incarnation".to_string();
    assert_eq!(failed_at(&uncounted), (oracles::SUCCESSIVE_BOUND, outside));
    let mut unplaced = uncounted.clone();
    let of = &mut unplaced.degraded.restarts.incarnations[at];
    of.pages = u16::MAX;
    let pages = format!("round {}: {:?}, {} pages", u64::MAX, of.volume, u16::MAX);
    assert_eq!(failed_at(&unplaced), (oracles::SUCCESSIVE_BOUND, pages));
    assert_eq!(judged(&moved), None);
}

/// A successive report holds one shard row for each shard of its shape. The successive rules read the rows a report
/// holds: the isolated-owner report cut to the rows of shards 1 to 3, with the histories of the other shards
/// removed, passes every one of them, and the dependency-fault judgment fails it behind them by the shard-row rule.
/// The host rules return that failure ahead of their own rules and of the witnesses.
#[test]
fn a_successive_report_cut_to_three_shard_rows_fails_the_shard_row_rule_behind_its_own_rules() {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let mut cut = isolated.clone();
    cut.shards.truncate(3);
    cut.evidence.histories.retain(|(shard, _)| shard.get() <= 3);
    assert_eq!(oracles::successive_verdict(&cut), None);
    let three = "shard rows [1, 2, 3] of 6 shards".to_string();
    assert_eq!(failed_at(&cut), (oracles::SHARD_ROWS, three.clone()));
    let failed = Verdict::Fail(oracles::SHARD_ROWS, three);
    assert_eq!(hosts::expected(&cut), failed);
}

/// A successive report's shape is one a run starts on, whose counts are its layout's. The isolated-owner report under
/// a shape of seven shards with a seventh shard row, which the `small` layout's table does not place, fails the
/// seeded rule by the shape check.
#[test]
fn a_successive_report_of_more_shards_than_its_layout_places_fails_the_seeded_rule() {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let mut seventh = isolated.clone();
    seventh.config.shape.shards = 7;
    let last = seventh.shards.last().expect("a shard row").clone();
    seventh.shards.push(last);
    let small = "shape: Placing(Small)".to_string();
    assert_eq!(failed_at(&seventh), (oracles::SUCCESSIVE_SEEDED, small));
}

/// The isolated-owner report relabeled to the `az` layout, whose first six placements and hosts are `small`'s and
/// whose counts are not the report's shape's, fails the seeded rule by the shape check.
#[test]
fn a_successive_report_relabeled_to_a_layout_of_other_counts_fails_the_seeded_rule() {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let mut relabeled = isolated.clone();
    relabeled.config.shape.placing = Placing::Az;
    let az = "shape: Placing(Az)".to_string();
    assert_eq!(failed_at(&relabeled), (oracles::SUCCESSIVE_SEEDED, az));
}

/// The returning cell's store outage bounds H5's owner process in its fault span and in its first recovery window,
/// and its heal is a witness. On the passing report, the window with its heal and recovery counts set to its firing
/// counts, with 500 more reads of s2's record in the fault span, with those reads in the first recovery window
/// alone, and logged as ended 40 rounds after it fired with its heal counts each fail the bound, as do the report
/// with the window open and the report with no window. The window whose first recovery window is not closed passes
/// the judgment and reads the heal witness unrun.
#[test]
fn the_returning_cells_store_outage_bounds_h5s_owner_process_in_both_spans_and_its_heal_is_a_witness()
 {
    use super::faults::Close;
    use crate::storage::store::sim::Counts;
    let returning = passing(&Config::successive(1, Cell::Returning));
    let actor = super::restarting::owner_actor(hosts::TAKER);
    let mut windows = returning.degraded.windows.iter();
    let at = windows.position(|window| window.reach.holds(actor));
    let at = at.expect("the window of H5's owner process");
    let window = &returning.degraded.windows[at];
    let (fired, at_fire) = (window.fired, window.at_fire.clone());
    let Close::Healed {
        round: healed,
        counts,
        after: Some(after),
    } = window.close.clone()
    else {
        panic!("a healed window whose first recovery window closed: {window:?}");
    };
    let recovery = healed..healed + window.recovery();
    let closed = |close: Close| {
        let mut altered = returning.clone();
        altered.degraded.windows[at].close = close;
        altered
    };
    let healed_with = |counts: &Counts, after: Option<Counts>| Close::Healed {
        round: healed,
        counts: counts.clone(),
        after,
    };
    let silent = closed(healed_with(&at_fire, Some(at_fire.clone())));
    assert_eq!(judged(&silent), Some(oracles::SUCCESSIVE_BOUND));
    // 500 more reads of s2's record under H5's owner actor at a snapshot.
    let key = (actor, Key::Shard(Shard::new(SHARD).expect("s2")));
    let more = |counts: &Counts| {
        let mut counts = counts.clone();
        counts.entry(key).or_default().reads += 500;
        counts
    };
    let outside = |rounds: &std::ops::Range<u64>| {
        let place = format!("rounds {rounds:?}: requests outside an incarnation");
        (oracles::SUCCESSIVE_BOUND, place)
    };
    let during = closed(healed_with(&more(&counts), Some(more(&after))));
    assert_eq!(failed_at(&during), outside(&(fired..healed)));
    let recovering = closed(healed_with(&counts, Some(more(&after))));
    assert_eq!(failed_at(&recovering), outside(&recovery));
    let ended = closed(Close::Ended {
        round: fired + 40,
        counts: counts.clone(),
    });
    assert_eq!(judged(&ended), Some(oracles::SUCCESSIVE_BOUND));
    let unwitnessed = closed(healed_with(&counts, None));
    assert_eq!(judged(&unwitnessed), None);
    assert_eq!(
        hosts::expected(&unwitnessed),
        Verdict::Unrun(oracles::FAULT_HEALED)
    );
    let unwindowed = "the store outage of H5's owner process".to_string();
    let open = closed(Close::Open);
    assert_eq!(
        failed_at(&open),
        (oracles::SUCCESSIVE_BOUND, unwindowed.clone())
    );
    let mut none = returning.clone();
    none.degraded.windows.remove(at);
    assert_eq!(failed_at(&none), (oracles::SUCCESSIVE_BOUND, unwindowed));
}

#[test]
fn each_successive_cell_has_its_own_identity_and_name() {
    use std::collections::BTreeSet;
    let identities: BTreeSet<String> = (Cell::ALL.iter())
        .map(|&cell| Config::successive(1, cell).identity())
        .collect();
    let names: BTreeSet<&str> = Cell::ALL.iter().map(|cell| cell.name()).collect();
    assert_eq!(
        (identities.len(), names.len()),
        (Cell::ALL.len(), Cell::ALL.len())
    );
    let codes: BTreeSet<u8> = Cell::ALL.iter().map(|cell| cell.code()).collect();
    assert_eq!(codes.len(), Cell::ALL.len());
    assert_eq!(Scenario::Successive(Cell::Isolated).code()[0], 48);
    let plants = [
        (Plant::DoubleWinner, 46),
        (Plant::StaleDeviceEffect, 47),
        (Plant::SkippedPreempt, 48),
        (Plant::InterruptedActivation, 49),
        (Plant::DroppedFence, 29),
    ];
    for (plant, code) in plants {
        assert_eq!(plant.code(), code, "{plant:?}");
    }
    // A recording of the isolated cell under the tag `fleet-v50-reruns`, whose deposed log names no withdrawal cause, is
    // refused by its identity before its tape is read, an unreadable tape included.
    let isolated = Config::successive(1, Cell::Isolated);
    let earlier = Recording {
        identity: isolated.identity_tagged(b"fleet-v50-reruns"),
        tape: vec![0xff; 3],
    };
    assert_ne!(earlier.identity, isolated.identity());
    let stopped = replay(&isolated, &earlier).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    // A recording of the returning cell under the tag `fleet-v51-fence`, whose script held the store outage of H5's
    // owner process past H5's last takeover, is refused by its identity before its tape is read, an unreadable tape
    // included.
    let returning = Config::successive(1, Cell::Returning);
    let earlier = Recording {
        identity: returning.identity_tagged(b"fleet-v51-fence"),
        tape: vec![0xff; 3],
    };
    assert_ne!(earlier.identity, returning.identity());
    let stopped = replay(&returning, &earlier).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    for tag in [
        b"fleet-v110-a-held-successor-s-label-a-drawn-stall-s-takeovers-and-a-recovery-s-second-read-of-its-suffix-s-tail"
            .as_slice(),
        b"fleet-v111-a-takeover-waits-for-the-fence-mark-a-held-successor-s-label-a-drawn-stall-s-takeovers-and-a-recovery-s-second-read-of-its-suffix-s-tail",
    ] {
        let earlier = Recording {
            identity: returning.identity_tagged(tag),
            tape: vec![0xff; 3],
        };
        assert_ne!(earlier.identity, returning.identity());
        let stopped = replay(&returning, &earlier).unwrap_err();
        assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    }
    // A recording of the stale-view cell under the tag `fleet-v59-witnesses`, whose deposed log holds no count of the
    // owner's Reports around the offer, is refused by its identity before its tape is read, an unreadable tape
    // included.
    let stale = Config::successive(1, Cell::StaleView);
    let earlier = Recording {
        identity: stale.identity_tagged(b"fleet-v59-witnesses"),
        tape: vec![0xff; 3],
    };
    assert_ne!(earlier.identity, stale.identity());
    let stopped = replay(&stale, &earlier).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
}

/// The live planted controls of the successive cells, each run judged by the rule its plant breaks: a competing write
/// the store's `DoubleWin` arm commits beside the winner's, a deposed device whose commands meet no Reservation
/// Conflict, a preempt that keeps the deposed registration, a Report the table logs after each refused incarnation,
/// an activation of the stopped takeover's tenure, and a retained entry dropped before each successor's sweep. The
/// deposed device's successful write also fails the ownership monitor's O1 ([`stale_effect_is_after_the_fence`]).
/// No plant breaks the minted, the seeded or the bound rule: altered reports judge those three, in
/// `each_successive_rule_fails_an_altered_report_and_each_witness_needs_its_event` and
/// `each_successive_clause_fails_alone_on_its_altered_report`.
pub(super) fn successive_controls_on(root: u64) {
    let returning = Config::successive(root, Cell::Returning);
    let isolated = Config::successive(root, Cell::Isolated);
    let controls = [
        (
            isolated,
            Plant::DoubleWinner,
            0,
            oracles::SUCCESSIVE_TWO_WINNERS,
        ),
        (
            returning,
            Plant::DoubleWinner,
            0,
            oracles::SUCCESSIVE_TWO_WINNERS,
        ),
        (
            isolated,
            Plant::StaleDeviceEffect,
            0,
            oracles::SUCCESSIVE_STALE,
        ),
        (
            isolated,
            Plant::SkippedPreempt,
            0,
            oracles::SUCCESSIVE_DEPOSED_ACK,
        ),
        (returning, Plant::DeviceAhead, 0, oracles::SUCCESSIVE_LOSER),
    ];
    let stopped = |preempted| Config::successive(root, Cell::Interrupted { preempted });
    let stops = [false, true].into_iter().flat_map(|preempted| {
        [
            (
                stopped(preempted),
                Plant::DeviceAhead,
                0,
                oracles::SUCCESSIVE_STOPPED,
            ),
            (
                stopped(preempted),
                Plant::InterruptedActivation,
                0,
                oracles::SUCCESSIVE_INTERRUPTED,
            ),
        ]
    });
    let third = Config::successive(root, Cell::ThirdHost);
    let cold = (
        third,
        Plant::RestoredEntryMiss,
        hosts::TAKEN as u32,
        oracles::SUCCESSIVE_COLD,
    );
    for (config, plant, at, rule) in controls.into_iter().chain(stops).chain([cold]) {
        let report = planted(config, plant, at);
        let cell = config
            .scenario
            .successive_cell()
            .expect("a successive cell");
        assert_eq!(judged(&report), Some(rule), "{} {plant:?}", cell.name());
        // The returning cell's competing write names a waiting standby's host owner, and that wait's period ends
        // `Rerun(RoleChanged)` with no handoff: the host scenario's outcome fails by the wait-exit rule. The write
        // also replaces the checkpoint that the winner named at its open, so the case takes the shard's Publishes out
        // first.
        if (cell, plant) == (Cell::Returning, Plant::DoubleWinner) {
            let shard = hosts::TAKEN as u32 + 1;
            let mut unnamed = report.clone();
            for tenure in hosts::publishers(&report, shard) {
                hosts::carried(&mut unnamed, shard, tenure, None);
            }
            let outcome = hosts::expected(&unnamed);
            assert_eq!(outcome.rule(), Some(hosts::WAIT_EXIT), "{outcome:?}");
        }
        if plant == Plant::StaleDeviceEffect {
            stale_effect_is_after_the_fence(&report);
        }
    }
}

/// The ownership monitor's reading of the `StaleDeviceEffect` control: the deposed tenure's FILL write, which the
/// device executes once the plant drops the Reservation Conflict script, follows its successor's `Fenced` step, which
/// the takeover emits where its compare-and-swap committed, so the shard's history fails O1 and the retained-set
/// verdict names it: the first shard, in shard order, whose deposed tenure offered its FILL first, holding no
/// INVALIDATE.
fn stale_effect_is_after_the_fence(report: &Report) {
    let deposed = report.degraded.successive.deposed.iter();
    let shard = deposed.filter(|of| !of.held).map(|of| of.shard).min();
    let shard = shard.expect("a deposed tenure that offered its FILL first");
    let named = Verdict::Fail(crate::oracle::ownership::O1, format!("shard {shard}"));
    assert_eq!(report.verdicts.retained, named);
}

/// An alteration of a report with the name a failed assertion prints.
type Named<'a> = (&'static str, &'a dyn Fn(&mut Report));

/// The deposed-fenced witness binds each deposed tenure's offer, activations and page histories whole: a read of
/// coverage page 1, a missing read of page 0, a first activation on another host than the seeded owner's, a first
/// activation of another tenure than the seeded record's boot tenure, a second activation on another host than the
/// takeover's, a third activation of the shard, a Reservation Conflict, an owner Report over the offer, a page count
/// the shard's last record shortens with the second page's history gone, a session between the deposed tenure's and
/// its successor's on page 0, and a version of the deposed tenure's session and then the successor's fence again
/// after the successor's fence on page 0 each read `deposed-fenced` `Unrun`.
#[test]
fn each_binding_of_the_deposed_fenced_witness_reads_unrun_when_broken() {
    let stale =
        run_shared(&Config::successive(1, Cell::StaleView)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&stale), Verdict::Pass);
    let missing = |alter: &dyn Fn(&mut Report)| {
        let mut report = stale.clone();
        alter(&mut report);
        unrun(&report)
    };
    let shard = |r: &Report| Shard::new(r.degraded.successive.deposed[0].shard).expect("a shard");
    let other_page = |r: &mut Report| {
        let page = Key::Page(shard(r), 1);
        r.degraded.successive.deposed[0]
            .requests
            .push((page, (1, 0)));
    };
    let unread = |r: &mut Report| r.degraded.successive.deposed[0].requests[0].1 = (0, 1);
    // The tenure of the shard's first activation alone, two attempts above the boot tenure of the seeded record.
    let first_tenure = |r: &mut Report| {
        let at = shard(r);
        let mut activations = r.evidence.activations.iter_mut();
        let first = activations
            .find(|(of, ..)| *of == at)
            .expect("the first activation");
        first.1.a += 4;
    };
    // The host of the shard's second activation alone: H3's takeover returned its tenure.
    let successor_elsewhere = |r: &mut Report| {
        let at = shard(r);
        let mut activations = (r.evidence.activations.iter_mut()).filter(|(of, ..)| *of == at);
        let second = activations.nth(1).expect("the second activation");
        assert_eq!(second.2.get(), H3);
        second.2 = crate::failover::records::Host::new(H5).expect("a host");
    };
    let conflicted = |r: &mut Report| r.degraded.successive.deposed[0].conflicted = 1;
    let shortened = |r: &mut Report| {
        let at = shard(r);
        let mut histories = r.evidence.histories.iter_mut();
        let (_, versions) = histories
            .find(|(of, _)| *of == at)
            .expect("the shard's history");
        versions.last_mut().expect("a version").pages = std::num::NonZeroU16::MIN;
        let mut fences = r.evidence.fences.iter_mut();
        let (_, pages) = fences.find(|(of, _)| *of == at).expect("the shard's pages");
        pages.truncate(1);
    };
    let between = |r: &mut Report| {
        let own = super::degraded::fence_of(r.degraded.successive.deposed[0].tenure);
        let at = shard(r);
        let mut fences = r.evidence.fences.iter_mut();
        let (_, pages) = fences.find(|(of, _)| *of == at).expect("the shard's pages");
        let last = pages[0].len() - 1;
        pages[0].insert(last, own + 1);
    };
    // Page 0 ends with the deposed tenure's session and the successor's fence again: a history out of order that
    // holds those two fences alone from the deposed tenure's first version on and ends at the successor's.
    let recommitted = |r: &mut Report| {
        let own = super::degraded::fence_of(r.degraded.successive.deposed[0].tenure);
        let at = shard(r);
        let mut fences = r.evidence.fences.iter_mut();
        let (_, pages) = fences.find(|(of, _)| *of == at).expect("the shard's pages");
        let fence = *pages[0].last().expect("the successor's fence");
        pages[0].extend([own, fence]);
    };
    let reported = |r: &mut Report| r.degraded.successive.deposed[0].reports.1 += 1;
    let alterations: [Named<'_>; 11] = [
        ("reported", &reported),
        ("other page", &other_page),
        ("unread", &unread),
        ("elsewhere", &first_elsewhere),
        ("first tenure", &first_tenure),
        ("successor elsewhere", &successor_elsewhere),
        ("third", &third_activation),
        ("conflicted", &conflicted),
        ("shortened", &shortened),
        ("between", &between),
        ("recommitted", &recommitted),
    ];
    for (name, alter) in alterations {
        assert_eq!(missing(alter), Some(hosts::DEPOSED_FENCED), "{name}");
    }
}

/// The verdicts of `report` under each of `alterations` that are not `witness` `Unrun`, each with its alteration's
/// name: a pass, or a failure by a rule judged ahead of the witness.
fn not_unrun(
    report: &Report,
    witness: &'static str,
    alterations: &[Named<'_>],
) -> Vec<(&'static str, Verdict)> {
    let judged = alterations.iter().map(|(name, alter)| {
        let mut report = report.clone();
        alter(&mut report);
        (*name, hosts::expected(&report))
    });
    judged
        .filter(|(_, verdict)| *verdict != Verdict::Unrun(witness))
        .collect()
}

/// The shard of `r`'s first deposed tenure, s0.
fn s0(r: &Report) -> u32 {
    r.degraded.successive.deposed[0].shard
}

/// The versions of s0's record.
fn s0_record(r: &mut Report) -> &mut Vec<crate::failover::records::ShardRecord> {
    let shard = s0(r);
    let mut histories = r.evidence.histories.iter_mut();
    let (_, versions) = histories
        .find(|(of, _)| of.get() == shard)
        .expect("s0's record history");
    versions
}

/// The takeover that deposed s0's boot tenure.
fn s0_takeover(r: &mut Report) -> &mut Incarnation {
    let shard = s0(r);
    let mut incarnations = r.degraded.restarts.incarnations.iter_mut();
    let taken = incarnations.find(|of| of.shard == shard && of.takeover);
    taken.expect("s0's takeover")
}

/// s0's first activation alone on H5, another host than the seeded owner's.
fn first_elsewhere(r: &mut Report) {
    let shard = s0(r);
    let mut activations = r.evidence.activations.iter_mut();
    let first = activations.find(|(of, ..)| of.get() == shard);
    let first = first.expect("s0's first activation");
    first.2 = crate::failover::records::Host::new(H5).expect("a host");
}

/// A third activation of s0, one attempt above its second and on that activation's host.
fn third_activation(r: &mut Report) {
    let shard = s0(r);
    let mut activations = (r.evidence.activations.iter()).filter(|(of, ..)| of.get() == shard);
    let (at, tenure, host, _) = *activations.nth(1).expect("s0's second activation");
    let next = Tenure {
        a: tenure.a + 2,
        ..tenure
    };
    r.evidence
        .activations
        .push((at, next, host, BringUp::Served));
}

/// s0's takeover on its boot host H0, with its store actor, its returned target, the record versions at its attempt
/// and s0's second activation moved there; with `named`, the record it read names H0 standby.
fn on_boot_host(r: &mut Report, named: bool) {
    let h0 = crate::failover::records::Host::new(H0).expect("H0");
    let taken = s0_takeover(r);
    (taken.host, taken.actor) = (H0, super::restarting::owner_actor(0));
    taken.returned.as_mut().expect("the returned target").owner = h0;
    let (from, to) = (taken.from, taken.to);
    for version in s0_record(r) {
        if version.attempts == to {
            version.owner = h0;
        }
        if named && version.attempts == from {
            version.standby = Some(h0);
        }
    }
    let shard = s0(r);
    let mut activated = (r.evidence.activations.iter_mut()).filter(|(at, ..)| at.get() == shard);
    activated.nth(1).expect("s0's second activation").2 = h0;
    reread(r, shard);
    retotal(r);
}

/// Every version of s0's record at the count its takeover read names the takeover's host owner and no standby.
fn owner_read(r: &mut Report) {
    let (from, host) = (s0_takeover(r).from, s0_takeover(r).host);
    let host = crate::failover::records::Host::new(host).expect("the takeover's host");
    let read = s0_record(r).iter_mut().filter(|of| of.attempts == from);
    for version in read {
        (version.owner, version.standby) = (host, None);
    }
    reread(r, s0(r));
}

/// The last version of s0's record at the count its takeover read is of another generation, its spare on the
/// takeover's host, and names no checkpoint, as the first record of a generation does.
fn other_generation(r: &mut Report) {
    let (from, host) = (s0_takeover(r).from, s0_takeover(r).host);
    let host = crate::failover::records::Host::new(host).expect("the takeover's host");
    let read = s0_record(r).iter_mut().rfind(|of| of.attempts == from);
    let read = read.expect("the record the takeover read");
    read.generation = crate::net::ownership::ShardGeneration::new(9).expect("a generation");
    read.checkpoint = None;
    let spare = crate::failover::records::VolumeId::new("vol-0f00000000000000f").expect("a volume");
    read.spare = Some((spare, host));
    reread(r, s0(r));
}

/// s0's takeover from the seeded count: it returns the boot tenure's own attempt, with its target, the record's
/// later versions and its reply one attempt lower and s0's second activation at the boot tenure.
fn from_the_seeded_count(r: &mut Report) {
    let (shard, boot) = (s0(r), r.degraded.successive.deposed[0].tenure);
    let successor = successor_of(r, shard);
    hosts::carried(r, shard, successor, Some(boot));
    for version in s0_record(r).iter_mut().skip(1) {
        version.attempts -= 1;
    }
    let taken = s0_takeover(r);
    (taken.from, taken.to) = (taken.from - 1, taken.to - 1);
    let target = taken.returned.as_mut().expect("the returned target");
    target.attempts -= 1;
    let Ending::Tenure { tenure, .. } = &mut taken.ending else {
        panic!("the takeover's tenure");
    };
    *tenure = boot;
    let mut activated = (r.evidence.activations.iter_mut()).filter(|(at, ..)| at.get() == shard);
    activated.nth(1).expect("s0's second activation").1 = boot;
    reread(r, shard);
}

/// The deposed-fenced witness binds the takeover that deposed a tenure to another host than the boot tenure's, to
/// the standby the record it read names and to a fence above the deposed tenure's. Each of these reports of the
/// live cell reads `deposed-fenced` `Unrun`: s0's takeover on its boot host H0, with its store actor, its returned
/// target, the record versions at its attempt and s0's second activation moved there, while the record it read
/// names the seeded standby, and while that record names H0 standby; a record at the count the takeover read that
/// names the takeover's host owner and no standby; a last record at that count of another generation, whose spare
/// is on the takeover's host; and a takeover from the seeded count, which returns the boot tenure's own attempt,
/// with the record's later versions one attempt lower and the second activation, the deposed tenure's cause, the
/// tenure its exit row names and the successor's fence on every page at the boot tenure's session. In each, the
/// takeover's reply is the altered record ([`reread`]), so the clause that reads the record decides.
#[test]
fn a_deposing_takeover_by_the_boot_host_by_an_unnamed_host_or_at_the_deposed_fence_reads_deposed_fenced_unrun()
 {
    let stale = passing(&Config::successive(1, Cell::StaleView));
    let boot_host = |r: &mut Report| on_boot_host(r, false);
    let boot_host_named = |r: &mut Report| on_boot_host(r, true);
    let at_the_deposed_fence = |r: &mut Report| {
        let (shard, boot) = (s0(r), r.degraded.successive.deposed[0].tenure);
        let was = super::degraded::fence_of(successor_of(r, shard));
        from_the_seeded_count(r);
        let fence = super::degraded::fence_of(boot);
        r.degraded.successive.deposed[0].withdrawal = Some(Cause::NewerFence { page: 0, fence });
        let mut fences = r.evidence.fences.iter_mut();
        let (_, pages) = fences
            .find(|(of, _)| of.get() == shard)
            .expect("s0's pages");
        for of in pages.iter_mut().flatten().filter(|of| **of == was) {
            *of = fence;
        }
        // The exit row of the deposed tenure names the successor the report now holds, so the fence comparison
        // alone decides.
        let mut rows = r.duties.exits.iter_mut();
        let row = rows.find(|(at, tenure, ..)| (*at, *tenure) == (shard, boot));
        let (.., records) = row.expect("s0's exit row");
        (records.named, records.closed) = (Some((boot.g, boot.a)), (boot.g, boot.a));
    };
    let alterations: [Named<'_>; 5] = [
        ("boot host", &boot_host),
        ("boot host named standby", &boot_host_named),
        ("owner read", &owner_read),
        ("other generation", &other_generation),
        ("at the deposed fence", &at_the_deposed_fence),
    ];
    let counted = not_unrun(&stale, hosts::DEPOSED_FENCED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
}

/// The deposed-offered witness of the isolated cell binds the takeover that deposed a tenure as the deposed-fenced
/// witness does: to another host than the boot tenure's and to the standby the record it read names, under the
/// generation of the target it returned. Each of these reports of the live isolated cell reads `deposed-offered`
/// `Unrun`: s0's takeover on its boot host H0, while the record it read names the seeded standby and while that
/// record names H0 standby; a record at the count the takeover read that names the takeover's host owner and no
/// standby; a last record at that count of another generation; and a takeover from the seeded count, which
/// returns the boot tenure's own attempt and so the deposed tenure's fence. The witness reads the shard's
/// activations in order, the boot tenure's on the seeded owner's host, then the successor's, and no third, so s0's
/// first activation on another host and a third activation of s0 each read it `Unrun` too.
#[test]
fn a_deposing_takeover_of_the_isolated_cell_by_the_boot_host_or_by_an_unnamed_host_reads_deposed_offered_unrun()
 {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let boot_host = |r: &mut Report| on_boot_host(r, false);
    let boot_host_named = |r: &mut Report| on_boot_host(r, true);
    let alterations: [Named<'_>; 7] = [
        ("boot host", &boot_host),
        ("boot host named standby", &boot_host_named),
        ("owner read", &owner_read),
        ("other generation", &other_generation),
        ("at the deposed fence", &from_the_seeded_count),
        ("elsewhere", &first_elsewhere),
        ("third", &third_activation),
    ];
    let counted = not_unrun(&isolated, hosts::DEPOSED_OFFERED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
}

/// The deposed-offered witness reads each deposed tenure and the takeover that deposed it by four more bindings,
/// each broken alone in a report of the live isolated cell. Three read `deposed-offered` `Unrun`: s0's observation
/// labeled one attempt below its boot tenure, whose fence stays below the successor's; s0's takeover logged as a
/// restart, with every record version at the count it read naming its host owner, as a restart's own read does;
/// and s0's second activation one attempt above the tenure its takeover returned. The fourth reads the witness
/// unreached and fails the named-standby rule ahead of it: the versions of s0's record at the count its takeover
/// wrote under another owner, so that no version names the target the takeover returned.
#[test]
fn a_deposed_tenure_below_its_boot_or_a_successor_no_recorded_takeover_returned_reads_deposed_offered_unreached()
 {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    let below_boot = |r: &mut Report| r.degraded.successive.deposed[0].tenure.a -= 2;
    let as_restart = |r: &mut Report| {
        owner_read(r);
        s0_takeover(r).takeover = false;
    };
    let activated_above = |r: &mut Report| {
        let shard = s0(r);
        let returned = successor_of(r, shard);
        hosts::carried(r, shard, returned, None);
        let activated = r.evidence.activations.iter_mut();
        let mut activated = activated.filter(|(at, ..)| at.get() == shard);
        activated.nth(1).expect("s0's second activation").1.a += 2;
    };
    let alterations: [Named<'_>; 3] = [
        ("below the boot tenure", &below_boot),
        ("as a restart", &as_restart),
        ("activated above", &activated_above),
    ];
    let counted = not_unrun(&isolated, hosts::DEPOSED_OFFERED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
    let mut unwritten = isolated.clone();
    let to = s0_takeover(&mut unwritten).to;
    let h5 = crate::failover::records::Host::new(H5).expect("H5");
    let written = s0_record(&mut unwritten).iter_mut();
    for version in written.filter(|version| version.attempts == to) {
        assert_ne!(version.owner, h5);
        version.owner = h5;
    }
    assert!(unreached(&unwritten, hosts::DEPOSED_OFFERED));
    let rule = hosts::expected(&unwritten).rule();
    assert_eq!(rule, Some(hosts::UNNAMED_SUCCESSOR));
}

/// The live isolated cell activates two tenures of each of H0's three shards, shards 1, 2 and 3: the shard's boot
/// tenure on the seeded owner's host, and then one successor on another host. The deposed-offered witness reads
/// exactly that order and count.
#[test]
fn each_shard_of_the_isolated_owner_activates_its_boot_tenure_and_then_one_successor_elsewhere() {
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    for shard in [1, 2, 3] {
        let of_shard = (isolated.evidence.activations.iter()).filter(|(at, ..)| at.get() == shard);
        let activated: Vec<_> = of_shard
            .map(|(_, tenure, host, _)| (*tenure, host.get()))
            .collect();
        let boot = oracles::seeded_boot_of(&isolated, shard).expect("a seeded boot tenure");
        let [first, (next, host)] = activated[..] else {
            panic!("shard {shard}: two activations, not {activated:?}");
        };
        assert_eq!(first, boot, "shard {shard}");
        assert!(boot.0.a < next.a, "shard {shard}: {activated:?}");
        assert_ne!(host, boot.1, "shard {shard}");
    }
}

/// The deposed-fenced witness requires the one exit each deposed tenure's duties named, `Exit::Deposed`. Each of
/// these reports of the live cell reads `deposed-fenced` `Unrun`: one with no exit row; one whose row of s1's
/// deposed tenure is `Rerun(RecordedHolder)`, the exit of a withdrawal through the Report, under another pair's
/// reservation, which `hosts::unscripted_exit` passes for a superseded tenure; one that holds that row twice; and
/// one whose row of s1 names its successor's tenure, closed under a later record. The report `stale_view_of` builds
/// holds the live run's exit rows.
#[test]
fn a_deposed_tenure_whose_duties_named_other_than_one_deposed_exit_reads_deposed_fenced_unrun() {
    let stale = passing(&Config::successive(1, Cell::StaleView));
    fn row(r: &mut Report) -> &mut (u32, Tenure, crate::host::Exit, ExitRecords) {
        let s1 = r.degraded.successive.deposed[1].shard;
        let mut rows = r.duties.exits.iter_mut();
        rows.find(|(shard, ..)| *shard == s1)
            .expect("the exit row of s1's deposed tenure")
    }
    let exitless = |r: &mut Report| r.duties.exits.clear();
    let reran = |r: &mut Report| {
        let (_, _, exit, records) = row(r);
        *exit = crate::host::Exit::Rerun(crate::host::Rerun::RecordedHolder);
        records.held_by_other = true;
    };
    let twice = |r: &mut Report| {
        let again = row(r).clone();
        r.duties.exits.push(again);
    };
    let successors = |r: &mut Report| {
        let next = successor_of(r, r.degraded.successive.deposed[1].shard);
        let (_, tenure, _, records) = row(r);
        *tenure = next;
        let later = (next.g, next.a + 2);
        (records.named, records.closed) = (Some(later), later);
    };
    let alterations: [Named<'_>; 4] = [
        ("no exit", &exitless),
        ("rerun", &reran),
        ("twice", &twice),
        ("successor's", &successors),
    ];
    let counted = not_unrun(&stale, hosts::DEPOSED_FENCED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
    // The witness also requires the exit's turn to have named the successor, which fails the last case beside the
    // tenure of the row's match. The row of s1 under its successor's tenure, its turn naming the successor as the
    // live row's does: the witness alone reads unreached, by the row's tenure.
    let mut renamed = stale.clone();
    let next = successor_of(&renamed, renamed.degraded.successive.deposed[1].shard);
    row(&mut renamed).1 = next;
    assert!(unreached(&renamed, hosts::DEPOSED_FENCED));
    let isolated = passing(&Config::successive(1, Cell::Isolated));
    assert_eq!(stale_view_of(&isolated).duties.exits, stale.duties.exits);
}

/// The deposed-fenced witness judges the deposing takeover by the record its own read returned
/// (`Incarnation::replied`), which in the live cell is the last version of the shard's record at the count the
/// takeover read. Each of these reports of the live cell reads `deposed-fenced` `Unrun`, the record's versions as
/// the run wrote them: s0's takeover with a reply that names its host owner and no standby; with a reply of another
/// generation; with a reply that differs from that version in its page count alone; and with no reply.
#[test]
fn a_deposing_takeover_whose_reply_is_not_the_record_at_the_count_it_read_reads_deposed_fenced_unrun()
 {
    let stale = passing(&Config::successive(1, Cell::StaleView));
    fn reply(r: &mut Report) -> &mut crate::failover::records::ShardRecord {
        let reply = s0_takeover(r).replied.as_mut();
        reply.expect("the reply to the takeover's read")
    }
    // The live run's reply is the last version of s0's record at the count the takeover read.
    let mut live = stale.clone();
    let replied = s0_takeover(&mut live).replied;
    assert!(replied.is_some(), "the takeover's reply");
    reread(&mut live, s0(&stale));
    assert_eq!(s0_takeover(&mut live).replied, replied);
    let owner_reply = |r: &mut Report| {
        let host = crate::failover::records::Host::new(s0_takeover(r).host);
        let reply = reply(r);
        (reply.owner, reply.standby) = (host.expect("the takeover's host"), None);
    };
    let other_generation = |r: &mut Report| {
        reply(r).generation = crate::net::ownership::ShardGeneration::new(9).expect("a generation");
    };
    let other_pages = |r: &mut Report| {
        let pages = reply(r).pages.checked_add(1);
        reply(r).pages = pages.expect("a page count");
    };
    let unanswered = |r: &mut Report| {
        let taken = s0_takeover(r);
        (taken.replied, taken.replied_version) = (None, None);
    };
    let alterations: [Named<'_>; 4] = [
        ("owner reply", &owner_reply),
        ("reply of another generation", &other_generation),
        ("reply of another page count", &other_pages),
        ("no reply", &unanswered),
    ];
    let counted = not_unrun(&stale, hosts::DEPOSED_FENCED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
}

/// The deposed-fenced witness binds each deposed tenure's exit to its successor: the tenure the shard's record
/// named in the turn whose duties named the exit (`ExitRecords::named`) is the successor's in the live cell. A row
/// of s1's deposed tenure that names a tenure later than the successor's, which `hosts::unscripted_exit` passes as
/// later than the deposed tenure's, reads `deposed-fenced` `Unrun`.
#[test]
fn a_deposed_exit_whose_turn_named_another_tenure_than_the_successor_reads_deposed_fenced_unrun() {
    let stale = passing(&Config::successive(1, Cell::StaleView));
    for of in &stale.degraded.successive.deposed {
        let next = successor_of(&stale, of.shard);
        let mut rows = (stale.duties.exits.iter())
            .filter(|(shard, tenure, ..)| (*shard, *tenure) == (of.shard, of.tenure));
        let (_, _, exit, records) = rows.next().expect("the deposed tenure's exit row");
        assert_eq!(
            (exit, records.named),
            (&crate::host::Exit::Deposed, Some((next.g, next.a))),
            "shard {}",
            of.shard
        );
    }
    let later = |r: &mut Report| {
        let s1 = r.degraded.successive.deposed[1].shard;
        let next = successor_of(r, s1);
        let mut rows = r.duties.exits.iter_mut();
        let row = rows.find(|(shard, ..)| *shard == s1);
        let (.., records) = row.expect("the exit row of s1's deposed tenure");
        records.named = Some((next.g, next.a + 2));
    };
    let alterations: [Named<'_>; 1] = [("a later tenure named", &later)];
    let counted = not_unrun(&stale, hosts::DEPOSED_FENCED, &alterations);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
}

/// The returning cell's replies are whole versions of the shard's record: the takeover after the restart's bump
/// reading a record whose active volume differs from every version reads `return-before-commit` `Unrun`, and a wait
/// of H0 reading a record whose page count differs from every version reads `return-after-commit` `Unrun`.
#[test]
fn a_returning_reply_that_is_no_version_of_the_record_reads_its_witness_unrun() {
    let returning = passing(&Config::successive(1, Cell::Returning));
    let missing = |alter: &dyn Fn(&mut Report)| {
        let mut report = returning.clone();
        alter(&mut report);
        unrun(&report)
    };
    let other_volume = returning.shards[0].placement.volume;
    let lost = |r: &mut Report| {
        let log = r.degraded.restarts.incarnations.iter_mut();
        let lost = log.filter(|of| of.shard == SHARD && of.takeover && of.host == H5);
        for of in lost {
            if let Some(reply) = of.replied.as_mut() {
                reply.active = other_volume;
            }
        }
    };
    assert_eq!(missing(&lost), Some(hosts::RETURN_BEFORE_COMMIT));
    let waited = |r: &mut Report| {
        let log = r.degraded.restarts.incarnations.iter_mut();
        for of in log.filter(|of| of.host == H0 && of.ending == Ending::Unnamed) {
            let reply = of.replied.as_mut().expect("the wait's reply");
            reply.pages = std::num::NonZeroU16::MIN;
        }
    };
    assert_eq!(missing(&waited), Some(hosts::RETURN_AFTER_COMMIT));
}

/// Appends to shard `shard`'s record history, under the next store version, a later version at `target` that names
/// another standby than the version that first wrote `target`, and returns it with that store version.
fn restandbyed(
    r: &mut Report,
    shard: u32,
    target: crate::failover::retire::Target,
) -> (crate::failover::records::ShardRecord, u64) {
    use crate::failover::records::{Host, ShardRecord};
    use crate::failover::retire::Target;
    let histories = r.evidence.histories.iter_mut();
    let (_, records) = (histories.into_iter())
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's history");
    let first = *(records.iter())
        .find(|record| Target::of(record) == target)
        .expect("the bump's version");
    let standby = first.standby.map(Host::get);
    let other = (H0 + 1..=H5).find(|&host| host != first.owner.get() && Some(host) != standby);
    let last = records.last().expect("a version");
    let later = ShardRecord {
        standby: Host::new(other.expect("another host")),
        checkpoint: last.checkpoint,
        ..first
    };
    assert_eq!(Target::of(&later), target);
    records.push(later);
    let stored = r.evidence.shard_versions.iter_mut();
    let (_, versions) = (stored.into_iter())
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's store versions");
    let version = versions.last().expect("a stored version") + 1;
    versions.push(version);
    (later, version)
}

/// The returning cell's replies are the versions the bumps wrote, at their store versions. The takeovers after the
/// restart's bump, and the waits of H0, each given as their reply a later committed version of the shard's record at
/// the target the bump wrote, one that names another standby, read `return-before-commit` and `return-after-commit`
/// `Unrun`, with the reply's store version kept and with it moved to the later version's. So does each reply left
/// whole with its store version alone altered, to the next version and to none.
#[test]
fn a_returning_reply_of_a_later_version_at_the_bumps_target_reads_its_witness_unrun() {
    use crate::failover::retire::Target;
    let returning = passing(&Config::successive(1, Cell::Returning));
    assert_eq!(hosts::expected(&returning), Verdict::Pass);
    let missing = |alter: &dyn Fn(&mut Report)| {
        let mut report = returning.clone();
        alter(&mut report);
        unrun(&report)
    };
    let log = returning.degraded.restarts.incarnations.iter();
    let mut restarts = log.filter(|of| of.shard == SHARD && of.host == H0 && !of.takeover);
    let bumped = restarts.next().and_then(|of| of.returned);
    let bumped = bumped.expect("H0's returned target of s2");
    for moved in [false, true] {
        let lost = |r: &mut Report| {
            let (later, version) = restandbyed(r, SHARD, bumped);
            let log = r.degraded.restarts.incarnations.iter_mut();
            let mut lost = log.filter(|of| {
                let seen = of.replied.as_ref().map(Target::of);
                of.shard == SHARD && of.takeover && of.host == H5 && seen == Some(bumped)
            });
            let first = lost.next().expect("a takeover after H0's bump");
            for of in std::iter::once(first).chain(lost) {
                of.replied = Some(later);
                if moved {
                    of.replied_version = Some(version);
                }
            }
        };
        assert_eq!(missing(&lost), Some(hosts::RETURN_BEFORE_COMMIT), "{moved}");
        let waited = |r: &mut Report| {
            let log = r.degraded.restarts.incarnations.iter();
            let waits: Vec<(usize, u32, Target)> = (log.enumerate())
                .filter(|(_, of)| of.host == H0 && of.ending == Ending::Unnamed)
                .map(|(at, of)| {
                    let reply = of.replied.as_ref().expect("the wait's reply");
                    (at, of.shard, Target::of(reply))
                })
                .collect();
            assert!(!waits.is_empty());
            let mut written = std::collections::BTreeMap::new();
            for (at, shard, target) in waits {
                let (later, version) = *written
                    .entry(shard)
                    .or_insert_with(|| restandbyed(r, shard, target));
                let of = &mut r.degraded.restarts.incarnations[at];
                of.replied = Some(later);
                if moved {
                    of.replied_version = Some(version);
                }
            }
        };
        assert_eq!(
            missing(&waited),
            Some(hosts::RETURN_AFTER_COMMIT),
            "{moved}"
        );
    }
    // The reply's record kept and its store version alone altered: one above the version the bump wrote, and none.
    for version in [|version: u64| Some(version + 1), |_| None] {
        let lost = |r: &mut Report| {
            let log = r.degraded.restarts.incarnations.iter_mut();
            let mut lost = log.filter(|of| {
                let seen = of.replied.as_ref().map(Target::of);
                of.shard == SHARD && of.takeover && of.host == H5 && seen == Some(bumped)
            });
            let first = lost.next().expect("a takeover after H0's bump");
            for of in std::iter::once(first).chain(lost) {
                of.replied_version = version(of.replied_version.expect("the reply's version"));
            }
        };
        assert_eq!(missing(&lost), Some(hosts::RETURN_BEFORE_COMMIT));
        let waited = |r: &mut Report| {
            let log = r.degraded.restarts.incarnations.iter_mut();
            let mut waits = log.filter(|of| of.host == H0 && of.ending == Ending::Unnamed);
            let first = waits.next().expect("a wait of H0");
            for of in std::iter::once(first).chain(waits) {
                of.replied_version = version(of.replied_version.expect("the reply's version"));
            }
        };
        assert_eq!(missing(&waited), Some(hosts::RETURN_AFTER_COMMIT));
    }
}

/// Rewrites shard `shard`'s story as one whose bump to `target` committed one store version later than it did:
/// inserts, before the version that first wrote `target` and under that version's store version, a version at
/// `target` that names another standby, moves each later version to the next store version, and moves with them the
/// store versions the shard's incarnations read and wrote. Returns the inserted version with its store version.
fn prewritten(
    r: &mut Report,
    shard: u32,
    target: crate::failover::retire::Target,
) -> (crate::failover::records::ShardRecord, u64) {
    use crate::failover::records::{Host, ShardRecord};
    use crate::failover::retire::Target;
    let histories = r.evidence.histories.iter_mut();
    let (_, records) = (histories.into_iter())
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's history");
    let at = (records.iter())
        .position(|record| Target::of(record) == target)
        .expect("the bump's version");
    let first = records[at];
    let standby = first.standby.map(Host::get);
    let other = (H0 + 1..=H5).find(|&host| host != first.owner.get() && Some(host) != standby);
    let earlier = ShardRecord {
        standby: Host::new(other.expect("another host")),
        ..first
    };
    records.insert(at, earlier);
    let read = records[at - 1];
    if read.owner == first.owner {
        let renamed = ShardRecord {
            standby: earlier.standby,
            ..read
        };
        records[at - 1] = renamed;
        for of in &mut r.degraded.restarts.incarnations {
            if of.shard == shard && of.replied == Some(read) {
                of.replied = Some(renamed);
            }
        }
    }
    let stored = r.evidence.shard_versions.iter_mut();
    let (_, versions) = (stored.into_iter())
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's store versions");
    let version = versions[at];
    versions.push(versions.last().expect("a stored version") + 1);
    let log = r.degraded.restarts.incarnations.iter_mut();
    for of in log.filter(|of| of.shard == shard) {
        for stored in [&mut of.replied_version, &mut of.wrote_version] {
            *stored = stored.map(|stored| stored + u64::from(stored >= version));
        }
    }
    (earlier, version)
}

/// The returning cell's replies are bound to the store version the store acknowledged each bump's write at. In a
/// story whose bump committed one store version later, behind an earlier version at the same target that names
/// another standby, the takeovers after the restart's bump, and the waits of H0, each given that earlier version as
/// their reply at its store version, read `return-before-commit` and `return-after-commit` `Unrun`. So does that
/// story with the reply given at the bump's store version and the shard's store versions rewritten to pair the
/// earlier version with it: a shard's store versions are one row, the store's first version and each next one.
#[test]
fn a_returning_reply_of_a_version_before_the_bumps_write_reads_its_witness_unrun() {
    use crate::failover::retire::Target;
    let returning = passing(&Config::successive(1, Cell::Returning));
    assert_eq!(hosts::expected(&returning), Verdict::Pass);
    let missing = |alter: &dyn Fn(&mut Report)| {
        let mut report = returning.clone();
        alter(&mut report);
        unrun(&report)
    };
    let log = returning.degraded.restarts.incarnations.iter();
    let mut restarts = log.filter(|of| of.shard == SHARD && of.host == H0 && !of.takeover);
    let bumped = restarts.next().and_then(|of| of.returned);
    let bumped = bumped.expect("H0's returned target of s2");
    let lost = |r: &mut Report| {
        let log = r.degraded.restarts.incarnations.iter();
        let readers: Vec<usize> = (log.enumerate())
            .filter(|(_, of)| {
                let seen = of.replied.as_ref().map(Target::of);
                of.shard == SHARD && of.takeover && of.host == H5 && seen == Some(bumped)
            })
            .map(|(at, _)| at)
            .collect();
        assert!(!readers.is_empty());
        let (earlier, version) = prewritten(r, SHARD, bumped);
        for at in readers {
            let of = &mut r.degraded.restarts.incarnations[at];
            (of.replied, of.replied_version) = (Some(earlier), Some(version));
        }
    };
    assert_eq!(missing(&lost), Some(hosts::RETURN_BEFORE_COMMIT));
    let waited = |r: &mut Report| {
        let log = r.degraded.restarts.incarnations.iter();
        let waits: Vec<(usize, u32, Target)> = (log.enumerate())
            .filter(|(_, of)| of.host == H0 && of.ending == Ending::Unnamed)
            .map(|(at, of)| {
                let reply = of.replied.as_ref().expect("the wait's reply");
                (at, of.shard, Target::of(reply))
            })
            .collect();
        assert!(!waits.is_empty());
        let mut written = std::collections::BTreeMap::new();
        for (at, shard, target) in waits {
            let (earlier, version) = *written
                .entry(shard)
                .or_insert_with(|| prewritten(r, shard, target));
            let of = &mut r.degraded.restarts.incarnations[at];
            (of.replied, of.replied_version) = (Some(earlier), Some(version));
        }
    };
    assert_eq!(missing(&waited), Some(hosts::RETURN_AFTER_COMMIT));

    // The same story with the takeovers' reply given at the store version the bump's write committed at, and the
    // shard's store versions rewritten to pair the earlier version with it: by a second row placed before the
    // shard's own, by that one entry of its row, and by its whole row moved one version up.
    type Forge = fn(&mut Vec<(crate::net::ownership::Shard, Vec<u64>)>, usize, usize);
    let forgeries: [Forge; 3] = [
        |rows, row, _| {
            let (shard, versions) = rows[row].clone();
            let moved = versions.iter().map(|version| version + 1).collect();
            rows.insert(row, (shard, moved));
        },
        |rows, row, at| rows[row].1[at] += 1,
        |rows, row, _| rows[row].1.iter_mut().for_each(|version| *version += 1),
    ];
    for (which, forge) in forgeries.into_iter().enumerate() {
        let forged = |r: &mut Report| {
            let log = r.degraded.restarts.incarnations.iter();
            let readers: Vec<usize> = (log.enumerate())
                .filter(|(_, of)| {
                    let seen = of.replied.as_ref().map(Target::of);
                    of.shard == SHARD && of.takeover && of.host == H5 && seen == Some(bumped)
                })
                .map(|(at, _)| at)
                .collect();
            unpublished(r, SHARD);
            let (earlier, version) = prewritten(r, SHARD, bumped);
            let rows = &mut r.evidence.shard_versions;
            let row = rows.iter().position(|(of, _)| of.get() == SHARD);
            let row = row.expect("the shard's store versions");
            let at = rows[row].1.iter().position(|&stored| stored == version);
            forge(rows, row, at.expect("the earlier version's store version"));
            for at in readers {
                let of = &mut r.degraded.restarts.incarnations[at];
                (of.replied, of.replied_version) = (Some(earlier), Some(version + 1));
            }
        };
        assert_eq!(
            missing(&forged),
            Some(hosts::RETURN_BEFORE_COMMIT),
            "{which}"
        );
    }
}

/// H3's takeover of s0 in the returning cell's report, the one that served.
fn s0_taker(r: &mut Report) -> &mut Incarnation {
    let mut log = r.degraded.restarts.incarnations.iter_mut();
    let taken = log.find(|of| of.shard == 1 && of.takeover && served(of).is_some());
    taken.expect("the takeover of s0 that served")
}

/// The return-after-commit witness binds each wait of H0 to a takeover its own read admitted: the first reply to
/// the takeover's read of its shard's record (`Incarnation::replied`) is the last version of the record at the count
/// the takeover read, whole, and that version names the takeover's host standby under the generation of the target
/// its bump returned. Each of these reports of the live cell leaves the witness unreached. With the record's
/// versions as the run wrote them, where no rule of the dependency-fault judgment reads the reply and the report
/// reads `return-after-commit` `Unrun`: s0's takeover with a reply that names its host owner and no standby; with a
/// reply of another generation; with a reply that differs from that version in its page count alone; and with no
/// reply. With the reply the version the store held, where the hosts' rule on a successor its record does not name
/// fails the report ahead of the witness: the versions at the count the takeover read naming H5 standby; and those
/// versions under another generation.
#[test]
fn a_returning_wait_behind_a_takeover_whose_own_read_did_not_admit_it_reads_its_witness_unreached()
{
    use crate::failover::records::{Host, ShardRecord};
    use crate::net::ownership::ShardGeneration;
    let returning = passing(&Config::successive(1, Cell::Returning));
    assert_eq!(hosts::expected(&returning), Verdict::Pass);
    fn reply(r: &mut Report) -> &mut ShardRecord {
        let reply = s0_taker(r).replied.as_mut();
        reply.expect("the reply to the takeover's read")
    }
    // The live run's reply is the last version of s0's record at the count the takeover read, and it names H3,
    // the takeover's host, standby under the generation of the target the takeover returned.
    let mut live = returning.clone();
    let taker = s0_taker(&mut live).clone();
    let replied = taker.replied.expect("the takeover's reply");
    let (_, held) = (returning.evidence.histories.iter())
        .find(|(of, _)| of.get() == 1)
        .expect("s0");
    let mut held = held.iter().filter(|version| version.attempts == taker.from);
    assert_eq!(held.next_back(), Some(&replied));
    let target = taker.returned.expect("the takeover's returned target");
    assert_eq!(taker.host, H3);
    assert_eq!(replied.standby.map(Host::get), Some(H3));
    assert_eq!(replied.generation, target.generation);
    let owner_reply = |r: &mut Report| {
        let host = Host::new(s0_taker(r).host);
        let reply = reply(r);
        (reply.owner, reply.standby) = (host.expect("the takeover's host"), None);
    };
    let other_generation = |r: &mut Report| {
        reply(r).generation = ShardGeneration::new(9).expect("a generation");
    };
    let other_pages = |r: &mut Report| {
        let pages = reply(r).pages.checked_add(1);
        reply(r).pages = pages.expect("a page count");
    };
    let unanswered = |r: &mut Report| {
        let taken = s0_taker(r);
        (taken.replied, taken.replied_version) = (None, None);
    };
    // The versions of s0's record at the count the takeover read, altered, and the takeover's reply the last of
    // them, the version the store then held at that count. Every other reply stays as the run logged it.
    let read_under = |alter: fn(&mut ShardRecord)| {
        move |r: &mut Report| {
            let from = s0_taker(r).from;
            let histories = r.evidence.histories.iter_mut();
            let (_, versions) = (histories.into_iter())
                .find(|(of, _)| of.get() == 1)
                .expect("s0");
            let read = versions
                .iter_mut()
                .filter(|version| version.attempts == from);
            let read = read.map(|version| {
                alter(version);
                *version
            });
            let last = read.last();
            s0_taker(r).replied = last;
        }
    };
    let other_standby = read_under(|version| version.standby = Host::new(H5));
    let flipped = read_under(|version| {
        version.generation = ShardGeneration::new(9).expect("a generation");
    });
    let replies: [Named<'_>; 4] = [
        ("owner reply", &owner_reply),
        ("reply of another generation", &other_generation),
        ("reply of another page count", &other_pages),
        ("no reply", &unanswered),
    ];
    let versions: [Named<'_>; 2] = [
        ("read versions of another standby", &other_standby),
        ("read versions of another generation", &flipped),
    ];
    let altered = |alter: &dyn Fn(&mut Report)| {
        let mut report = returning.clone();
        alter(&mut report);
        report
    };
    let reached: Vec<&str> = (replies.iter().chain(&versions))
        .filter(|(_, alter)| !unreached(&altered(alter), hosts::RETURN_AFTER_COMMIT))
        .map(|(name, _)| *name)
        .collect();
    assert!(
        reached.is_empty(),
        "the witness is reached with {reached:?}"
    );
    let ruled: Vec<_> = (replies.iter())
        .filter_map(|(name, alter)| Some((*name, judged(&altered(alter))?)))
        .collect();
    assert!(ruled.is_empty(), "the judgment fails {ruled:?}");
    let counted = not_unrun(&returning, hosts::RETURN_AFTER_COMMIT, &replies);
    assert!(counted.is_empty(), "the witness counts {counted:?}");
    for (name, alter) in &versions {
        let unnamed = Verdict::Fail(hosts::UNNAMED_SUCCESSOR, "shard 1 on host 1004".into());
        assert_eq!(hosts::expected(&altered(alter)), unnamed, "{name}");
    }
}

/// A cell's report that lacks the row of its judged shard gets a verdict from the host rules, the failure the
/// dependency-fault judgment gives it, and reaches no host rule and no witness of the cell: those read a cell's
/// row by its place in the report's shard rows. A successive cell's report cut ahead of the taken shard's row
/// holds a history of a shard it places no more, a takeover cell's cut there holds no takeover of the shard, and
/// a restart cell's cut ahead of the restarting shard's row holds no incarnation of it.
#[test]
fn a_cell_s_report_with_its_judged_shard_s_row_cut_is_judged_ahead_of_its_witnesses() {
    use super::restarting::{Cell as Restart, Takeover};
    let cells = [
        (
            Config::successive(1, Cell::Returning),
            hosts::TAKEN,
            oracles::SUCCESSIVE_TWO_WINNERS,
        ),
        (
            Config::takeover(1, Takeover::Outage),
            hosts::TAKEN,
            oracles::TAKEOVER_UNJUDGED,
        ),
        (
            Config::restart(1, Restart::Outage),
            hosts::FAULTED,
            oracles::RESTART_UNJUDGED,
        ),
    ];
    for (config, cell, rule) in cells {
        let report = passing(&config);
        let id = report.config.scenario;
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{id:?}");
        let mut short = report.clone();
        short.shards.truncate(cell);
        let failed = oracles::degraded(&short);
        assert_eq!(
            failed.as_ref().and_then(Verdict::rule),
            Some(rule),
            "{id:?}"
        );
        assert_eq!(Some(hosts::expected(&short)), failed, "{id:?}");
    }
}

/// A successive cell's report of two shards and two shard rows holds its shape's rows (`oracles::listed`), so the
/// host rules build its witnesses ahead of the cell's judgment, and it holds no row at the taken shard's place.
/// The witnesses return. The returning cell's two return witnesses and the third-host cell's witness, which read
/// the owner and the standby that row seeds, are unreached, and so is each deposed cell's witness, which reads
/// s2's boot tenure from that row; a stopped-successor cell's witness reads the incarnations alone. The cell's
/// judgment then fails the report by the seeded rule: at the shape check under the `small` layout, which places
/// six shards, and at the first row under the counts of the `tiny` layout, which seeds that row on other hosts.
/// In the returning cell `hosts::expected` returns `hosts::UNROWED` instead: the cell's zone restart names the
/// taken shard.
#[test]
fn a_successive_report_of_two_shards_and_two_rows_is_failed_behind_witnesses_that_return() {
    for cell in Cell::ALL {
        let mut small = passing(&Config::successive(1, cell));
        small.config.shape.shards = 2;
        small.shards.truncate(2);
        let histories = small.evidence.histories.iter();
        let cut: Vec<u32> = histories.map(|(shard, _)| shard.get()).collect();
        for shard in cut.into_iter().filter(|&shard| shard > 2) {
            unpublished(&mut small, shard);
        }
        let mut tiny = small.clone();
        let shape = &mut tiny.config.shape;
        (shape.zones, shape.partitions, shape.hosts) = (1, 3, 4);
        (shape.placing, shape.cap) = (Placing::Tiny, 2);
        assert_eq!(shape.check(), Ok(()), "{cell:?}");
        let missing: &[&str] = match cell {
            Cell::Isolated => &[hosts::DEPOSED_OFFERED],
            Cell::StaleView => &[hosts::DEPOSED_FENCED],
            Cell::Returning => &[hosts::RETURN_BEFORE_COMMIT, hosts::RETURN_AFTER_COMMIT],
            Cell::Interrupted { .. } => &[],
            Cell::ThirdHost => &[hosts::THIRD_HOST],
        };
        let cuts = [
            (small, "shape: Placing(Small)".to_string()),
            (tiny, format!("row 0: owner {H0} standby {H3}")),
        ];
        for (cut, at) in cuts {
            assert!(oracles::listed(&cut), "{cell:?} {at}");
            let witnesses = oracles::successive_witnesses(&cut, cell);
            let unreached: Vec<&str> = (witnesses.iter())
                .filter(|(reached, _)| !reached)
                .map(|(_, witness)| *witness)
                .collect();
            assert_eq!(unreached, missing, "{cell:?} {at}");
            let seeded = Verdict::Fail(oracles::SUCCESSIVE_SEEDED, at.clone());
            assert_eq!(oracles::degraded(&cut), Some(seeded.clone()), "{cell:?}");
            let restart = format!("a zone restart of shard {SHARD} host {H0}");
            let unrowed = Verdict::Fail(hosts::UNROWED, restart);
            let failed = match cell {
                Cell::Returning => unrowed,
                _ => seeded,
            };
            assert_eq!(hosts::expected(&cut), failed, "{cell:?} {at}");
        }
    }
}

/// The successive judgment reads the taken shard's row behind its minted rule, which finds no boot tenure of a
/// shard the report places no row for (`oracles::seeded_boot`), and behind its seeded rule, which holds each row to
/// the placement of its index. Each cell's report cut to two shards under the `tiny` layout, with its two rows the
/// placements and the hosts that layout seeds and with the histories of the other shards removed, passes the seeded
/// rule and fails the minted rule at the taken shard, and its witnesses return.
#[test]
fn a_successive_report_that_places_no_taken_shard_fails_the_minted_rule_ahead_of_that_shard_s_row()
{
    for cell in Cell::ALL {
        let mut tiny = passing(&Config::successive(1, cell));
        let shape = &mut tiny.config.shape;
        (shape.zones, shape.partitions, shape.hosts, shape.shards) = (1, 3, 4, 2);
        (shape.placing, shape.cap) = (Placing::Tiny, 2);
        let shape = tiny.config.shape;
        assert_eq!(shape.check(), Ok(()), "{cell:?}");
        tiny.shards.truncate(2);
        for (at, row) in tiny.shards.iter_mut().enumerate() {
            let placed = shape.seeded(at).expect("a placement of the layout");
            row.placement = placed;
            row.owner = shape.host_of(placed.owner).expect("the owner's host");
            row.standby = shape.host_of(placed.standby).expect("the standby's host");
        }
        tiny.evidence
            .histories
            .retain(|(shard, _)| shard.get() <= 2);
        let unminted = format!("shard {SHARD}: no seeded record of the placement's owner");
        let minted = Verdict::Fail(oracles::SUCCESSIVE_MINTED, unminted);
        assert_eq!(oracles::successive_verdict(&tiny), Some(minted), "{cell:?}");
        assert!(!oracles::successive_witnesses(&tiny, cell).is_empty());
    }
}
