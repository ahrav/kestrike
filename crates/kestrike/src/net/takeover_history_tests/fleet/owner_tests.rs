//! The bring-ups in progress of a host scenario (`owners::Rise`). One pass of the host loop over them accounts for
//! every rise whose session is active when the pass ends, and a takeover load counts beside a second takeover load
//! of its member, or beside a GET its member serves, only while it is in progress (`Fleet::loads_beside`). The end
//! of a bring-up ends the logged incarnation that returned its tenure, and no other of its cell
//! (`Fleet::restart_risen`). A failed role read is named by the regression its client raised its alarm for
//! (`owners::unread`).

use super::owners::Then;
use super::restarting::Ending;
use super::volumes::Restarted;
use super::*;
use crate::net::client::SessionState;

/// `config`'s seeded fleet with its hosts started, and its recording draws.
fn hosted(config: &Config) -> (Fleet<'_>, Draws) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    (fleet, draws)
}

fn take(member: usize) -> Then {
    Then::TakeOver {
        member,
        lost_at: 0,
        lineage: false,
    }
}

fn restart(member: usize) -> Then {
    Then::Restart {
        member,
        lost_at: 0,
        after_loss: true,
        lineage: false,
        from: 0,
        returned: false,
    }
}

/// Queues a rise of cell `at` by `member` on `fleet`, whose `n`th rise it is. The caller of `Fleet::queue_rise` sets
/// the cell's holder first, as `Fleet::take_over` and `Fleet::restart_by` do.
fn queue(fleet: &mut Fleet<'_>, n: u64, (at, member, then): (usize, usize, Then)) {
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    fleet.cells[at].holder = member;
    let tenure = Tenure { g: 1, a: 10 + n };
    let queued = fleet.queue_rise(&mut live, at, Some(tenure), then);
    queued.expect("a queued rise");
}

/// A takeover's `Fenced` step stands pending on its cell until the takeover's bring-up starts and takes it
/// (`Fleet::rise`). A second step for a cell that still holds one pending is refused by name.
#[test]
#[should_panic(expected = "one pending takeover fence at a time")]
fn a_second_takeover_fence_on_a_cell_that_holds_one_pending_is_refused() {
    let config = Config::host_loss(1);
    let (mut fleet, _draws) = hosted(&config);
    let at = 3;
    let member = fleet.cells[at].placement.owner;
    fleet.fence_committed(at, member);
    fleet.fence_committed(at, member);
}

/// A rise whose session becomes active inside the sweep of a rise behind it in the list is accounted in the same
/// pass. Two owners restart one cell each, the second one turn after the first, and the second's rise stands first
/// in the list. At the look that finds the first restart's session active, the second's session is open and
/// pending; it becomes active in the turns of the first restart's sweep. That one call of `Fleet::step_rises`
/// leaves no rise listed, and each cell holds its restart's recovery.
#[test]
fn a_rise_that_becomes_active_in_the_sweep_of_a_rise_behind_it_is_accounted_in_the_same_pass() {
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let early = 3;
    let first = fleet.cells[early].placement.owner;
    let other = |at: &usize| fleet.cells[*at].placement.owner != first;
    let late = (0..fleet.cells.len()).find(other);
    let late = late.expect("a cell of another owner");
    let second = fleet.cells[late].placement.owner;
    let members = [first, second];
    let grounds = members.map(|member| Grounds::shared(fleet.share_on(member)));
    let pools = [Pools::new(&grounds[0]), Pools::new(&grounds[1])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: members.to_vec(),
        used: vec![false; 2],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let recovered = |fleet: &Fleet<'_>| [early, late].map(|at| fleet.cells[at].recoveries.len());
    let before = recovered(&fleet);

    let restarted = fleet.restart_by(&mut live, &mut slots, (early, false, false), first);
    assert!(matches!(restarted, Ok(Restarted::Rising)));
    fleet.step_rises(&mut live).expect("a rise inside its wait");
    fleet.turn(&mut live);
    let restarted = fleet.restart_by(&mut live, &mut slots, (late, false, false), second);
    assert!(matches!(restarted, Ok(Restarted::Rising)));
    fleet.rises.swap(0, 1);
    let listed: Vec<usize> = fleet.rises.iter().map(|rise| rise.at).collect();
    assert_eq!(listed, [late, early]);

    let active = |live: &Live<'_>, at: usize| {
        let serving = live[at].as_ref().expect("a rising tenure");
        serving.client.state() == SessionState::Active
    };
    // Each pass looks at the rises and takes one fleet turn, as the host loop does.
    while !active(&live, early) {
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        assert_eq!(fleet.rises.len(), 2, "no session is active yet");
        fleet.turn(&mut live);
    }
    assert!(fleet.rises[0].opened, "the late restart's session is open");
    assert!(
        !active(&live, late),
        "the late restart's session is pending"
    );

    fleet.step_rises(&mut live).expect("a rise inside its wait");
    let listed: Vec<usize> = fleet.rises.iter().map(|rise| rise.at).collect();
    assert_eq!(listed, Vec::<usize>::new(), "the pass left a rise listed");
    assert!(active(&live, late), "the late restart's session is active");
    assert_eq!(recovered(&fleet), before.map(|rows| rows + 1));
}

/// The endings a restart cell's log holds once H3's restart of s3, logged unopened while its tenure's bring-up is in
/// progress, has opened its session, with that restart's ending as the log holds it for a served tenure. Before the
/// bring-up's first pass, cell s3 ends one more bring-up at once with no tenure, as `Fleet::queue_rise` ends one
/// that stopped before its first poll: with `logged` the bring-up of a second incarnation of H3's owner process,
/// logged unopened as `Fleet::restart_by` logs it, and without it the bring-up of a fresh activation, which logs no
/// incarnation.
fn endings_after_a_bring_up_that_ended_at_once(logged: bool) -> (Vec<Ending>, Ending) {
    let config = Config::restart(1, restarting::Cell::Outage);
    let _inline = Inline::set();
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let at = hosts::FAULTED;
    let member = fleet.cells[at].placement.owner;
    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), member);
    assert!(matches!(restarted, Ok(Restarted::Rising)));
    let tenure = fleet.rises[0].tenure;
    let then = match logged {
        true => {
            let start = fleet.restart_start((at, member), false);
            let closed = fleet.restart_close(at, start);
            fleet.restart_rising(at, closed, (0, 0));
            restart(member)
        }
        false => Then::Fresh { lost_at: 0 },
    };
    let ended = fleet.queue_rise(&mut live, at, None, then);
    ended.expect("a bring-up that ended before its first poll");
    let endings = |fleet: &Fleet<'_>| -> Vec<Ending> {
        let incarnations = fleet.degraded.restarts.incarnations.iter();
        incarnations.map(|of| of.ending.clone()).collect()
    };
    let unopened = vec![Ending::Unopened; 1 + usize::from(logged)];
    assert_eq!(endings(&fleet), unopened);
    for _ in 0..WAIT_ROUNDS {
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        if fleet.rises.is_empty() {
            break;
        }
        fleet.turn(&mut live);
    }
    assert!(fleet.rises.is_empty(), "the restart's bring-up ended");
    let serving = live[at].as_ref().expect("the restart's tenure");
    assert_eq!(
        (serving.tenure, serving.client.state()),
        (tenure, SessionState::Active)
    );
    let served = Ending::Tenure {
        tenure,
        charged: 0,
        deferred: 0,
    };
    (endings(&fleet), served)
}

/// A bring-up that logged no incarnation ends none. The bring-up of a fresh activation of s3 ends before its first
/// poll while the bring-up of H3's restart of s3 is in progress, and that restart's session then opens: the log
/// ends the restart with its tenure.
#[test]
fn a_bring_up_that_logged_no_incarnation_ends_no_incarnation_of_its_cell() {
    let (endings, served) = endings_after_a_bring_up_that_ended_at_once(false);
    assert_eq!(endings, [served]);
}

/// The end of a bring-up ends the incarnation that returned its tenure. A second incarnation of H3's owner process
/// is logged for s3 and its bring-up ends before its first poll while the bring-up of H3's restart of s3 is in
/// progress, and that restart's session then opens: the log ends the restart with its tenure and leaves the second
/// incarnation unopened.
#[test]
fn a_bring_up_ends_the_incarnation_that_returned_its_tenure_and_no_other_of_its_cell() {
    let (endings, served) = endings_after_a_bring_up_that_ended_at_once(true);
    assert_eq!(endings, [served, Ending::Unopened]);
}

/// One restart of cell `at` by its owner on `fleet`, by hand: the owner's incarnation, its rise, and the host loop's
/// looks at the rises, one fleet turn apart, until the rise is accounted. Returns what `read` reads of the fleet and
/// its live tenures behind that.
fn restarted<R>(
    fleet: &mut Fleet<'_>,
    at: usize,
    read: impl FnOnce(&mut Fleet<'_>, &mut Live<'_>) -> R,
) -> R {
    let owner = fleet.cells[at].placement.owner;
    let grounds = [Grounds::shared(fleet.share_on(owner))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![owner],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (at, false, false), owner);
    assert!(matches!(restarted, Ok(Restarted::Rising)));
    while !fleet.rises.is_empty() {
        fleet.step_rises(&mut live).expect("a rise inside its wait");
        fleet.turn(&mut live);
    }
    read(fleet, &mut live)
}

/// The sweep of the recovery of one restart of cell `at` by its owner on `fleet` ([`restarted`]).
fn restarted_sweep(fleet: &mut Fleet<'_>, at: usize) -> Option<(u32, u32)> {
    restarted(fleet, at, |fleet, _| {
        let recovered = fleet.cells[at].recoveries.last();
        recovered.expect("the restart's recovery").sweep
    })
}

/// A rise's source is the one its tenure carries, and a tenure that carries none over a volume that holds a
/// retained set is failed by a rule, with no stop of the run. s3's seeded record names its boot checkpoint: its
/// owner's restart builds a warm source, loads from it and sweeps its eight objects. With the checkpoint's name
/// taken from the record, the restart builds no warm source (`WarmSource::new`): its tenure attaches cold, rewrites
/// the roots and serves an empty index, and its rise is accounted with a sweep that served none of the eight
/// objects the fleet counts as retained on a seeded volume. The retained-set verdict fails that sweep `UNSERVED`.
#[test]
fn a_restart_whose_record_names_no_checkpoint_rises_cold_and_its_sweep_fails_the_retained_rule() {
    use super::oracles::{self, Judged, Retention};
    let config = Config::host_loss(1);
    let _inline = Inline::set();
    let at = 3;
    let (mut warm, draws) = hosted(&config);
    warm.draws = Some(draws);
    assert_eq!(restarted_sweep(&mut warm, at), Some((8, 8)));

    let (mut cold, draws) = hosted(&config);
    cold.draws = Some(draws);
    let mut record = cold.record_now(at);
    let named = record.checkpoint.take();
    assert!(named.is_some(), "the seeded record names its checkpoint");
    // A record that names no checkpoint names no cut and no suffix.
    (record.cut, record.ancestry) = (0, crate::failover::records::Ancestry::default());
    super::host_tests::commit_shard(&cold, &record);
    super::host_tests::unobserve(&cold, cold.cells[at].placement.owner);
    let sweep = restarted_sweep(&mut cold, at);
    assert_eq!(sweep, Some((8, 0)));
    let retention = Retention {
        shard: cold.cells[at].placement.shard,
        activations: 1,
        sweeps: vec![sweep],
        judged: Judged::Passed,
    };
    let unserved = "a retained entry was not served its exact bytes at the recovered tenure";
    assert_eq!(oracles::retained(&[retention]).rule(), Some(unserved));
}

/// A cold tenure of the drawn cycles, in a cell of neither `Fleet::plain` nor `Fleet::capturing`, takes one
/// capture pass, at its open, and none by time.
/// With the checkpoint's name taken from s3's record on the cycles' layout, its owner's restart
/// attaches cold, and the open of its duties makes its first pass due (`Duties::settle`): the record names
/// capture 1 of the tenure once its rise is accounted. The tenure then publishes one FILL and holds the
/// INVALIDATE of its object, as the cycles' background workload does in a span that fills, and the fleet steps on
/// for twice the rounds the run had run by then, past twice the time of the tenure's open. Under the standing
/// policy, which [`Fleet::duties_of`] gives such a tenure, the record names that one capture and no second, and
/// the tenure serves on, by the fleet's own reading of a serving tenure (`serves`) and with its duties' open
/// ended `Opened`, with that pass the last its storage started. A pass by time would name capture 2, as
/// under a policy whose time ceiling is the time of the tenure's open, where the product's rule
/// `CeilingNeedsChange` lets that ceiling start a pass; where another zone's outage covers such a pass, its
/// Publish commits the shard record of a healthy zone inside the outage, which the zone check fails.
#[test]
fn a_cold_tenure_of_the_drawn_cycles_names_one_checkpoint_and_takes_no_pass_by_time() {
    let config = Config::large(1);
    let _inline = Inline::set();
    let at = 3;
    let (mut fleet, draws) = hosted(&config);
    fleet.draws = Some(draws);
    let mut record = fleet.record_now(at);
    let named = record.checkpoint.take();
    assert!(named.is_some(), "the seeded record names its checkpoint");
    (record.cut, record.ancestry) = (0, crate::failover::records::Ancestry::default());
    super::host_tests::commit_shard(&fleet, &record);
    super::host_tests::unobserve(&fleet, fleet.cells[at].placement.owner);
    let captures = restarted(&mut fleet, at, |fleet, live| {
        let serving = live[at].as_mut().expect("the restart's tenure");
        assert_eq!(serving.restores, None, "the tenure attached cold");
        let tenure = serving.tenure;
        // The captures of the tenure that the versions of the shard's record name, in order.
        let named = |fleet: &Fleet<'_>| -> Vec<u32> {
            let versions = fleet.cells[at].history(&fleet.store);
            let checkpoints = versions.iter().filter_map(|version| version.checkpoint);
            let mut captures: Vec<u32> = checkpoints
                .filter(|named| tenure_of(named.session) == tenure)
                .map(|named| named.capture)
                .collect();
            captures.dedup();
            captures
        };
        assert_eq!(named(fleet), [1], "the first pass is due at the open");
        let (fill, _) = super::cycles::background_objects(0);
        let world = &mut fleet.cells[at].world;
        let filled = serving.try_fill(world, fill, |serving, _| {
            serving.step();
        });
        assert!(filled, "the tenure's storage grants the fill");
        let removed = super::super::hold(serving, fill);
        assert_eq!(removed, Ok(true), "the INVALIDATE removes the filled entry");
        for _ in 0..2 * fleet.round {
            fleet.turn(live);
        }
        let serving = live[at].as_ref().expect("the cold tenure serves on");
        assert_eq!(serving.tenure, tenure, "the tenure the restart started");
        let cell = &fleet.cells[at];
        assert!(
            serves(cell, serving, &cell.record_read()),
            "the tenure serves its shard behind its last turn"
        );
        // An idle capture side is the policy's only where the duties stand and their open did not stop.
        let open = serving.duties.as_ref().map(|duties| duties.open());
        assert_eq!(
            open,
            Some(crate::host::duties::Open::Opened),
            "the tenure's duties and their open"
        );
        // The storage's last started pass is the first, and it ended: a pass started behind it reads
        // `Superseded` here whether or not its Publish committed.
        let first = serving.storage.capture_side_len(1);
        assert_eq!(
            first,
            Err(crate::storage::CaptureError::Idle),
            "a pass started behind the first"
        );
        named(fleet)
    });
    assert_eq!(
        captures,
        [1],
        "a pass by time published a second checkpoint"
    );
}

/// `overlapped` counts a takeover load that starts while its member has another takeover load in progress, by the
/// member that started each rise. The first case counts one overlap, and each later case alters it and counts none;
/// all but two alter one condition: the second member's load of the listed load's cell, and the case where member 5
/// holds the listed load's cell and takes another, which refuses a load matched by its cell's holder alone.
#[test]
fn a_takeover_load_lends_an_overlap_only_while_it_is_in_progress_on_its_member() {
    let config = Config::host_loss(1);
    // The overlaps counted over `rises`, queued in turn; `active` marks the first rise's session active before the
    // later ones are queued.
    let queued = |rises: &[(usize, usize, Then)], active: bool| {
        let (mut fleet, _draws) = hosted(&config);
        for (n, &rise) in rises.iter().enumerate() {
            queue(&mut fleet, n as u64, rise);
            if active && n == 0 {
                fleet.rises[0].active_at = Some(fleet.round);
            }
        }
        fleet.log.overlapped
    };
    let two = [(0, 3, take(3)), (1, 3, take(3))];
    assert_eq!(queued(&two, false), 1, "two loads of member 3 in progress");
    assert_eq!(queued(&two, true), 0, "a load whose session is active");
    assert_eq!(
        queued(&[(0, 3, take(3)), (1, 5, take(5))], false),
        0,
        "a takeover load of another member"
    );
    assert_eq!(
        queued(&[(0, 3, take(3)), (0, 3, take(3))], false),
        0,
        "a second load of the listed load's own cell"
    );
    // Member 5 takes cell 0 while member 3's takeover load of it is listed: the one listed load is of the queued
    // cell and of another member.
    assert_eq!(
        queued(&[(0, 3, take(3)), (0, 5, take(5))], false),
        0,
        "a second member's load of the listed load's cell"
    );
    // Member 3 then takes cell 1: the listed load of cell 0 is one it started on a cell that member 5 now holds.
    assert_eq!(
        queued(&[(0, 3, take(3)), (0, 5, take(5)), (1, 3, take(3))], false),
        0,
        "a load of a cell another member has since taken"
    );
    // Member 5 holds cell 0 by a restart while member 3's takeover load of it is listed, and then takes cell 1: the
    // listed takeover load is one member 3 started, whoever holds its cell now.
    assert_eq!(
        queued(
            &[(0, 3, take(3)), (0, 5, restart(5)), (1, 5, take(5))],
            false
        ),
        0,
        "a load another member started on a cell the member now holds"
    );
    assert_eq!(
        queued(&[(0, 3, take(3)), (1, 3, restart(3))], false),
        0,
        "a restart's load that starts beside a takeover load"
    );
    assert_eq!(
        queued(&[(0, 3, restart(3)), (1, 3, take(3))], false),
        0,
        "a takeover load that starts beside a restart's load"
    );
}

/// `served_beside_load` counts a GET that a shard serves while its holder has a takeover load in progress at
/// another cell. Member 3 holds cells 0 and 1 and its rise of cell 0 is listed; the first case settles a served GET
/// of cell 1 and counts it, and each later case alters it and counts none; all but the case where member 5 holds
/// both cells alter one condition, and that case refuses a load matched by its cell's holder alone.
#[test]
fn a_served_get_counts_beside_its_holders_takeover_load_only_while_the_load_is_in_progress() {
    let config = Config::host_loss(1);
    // The count after one neighbour GET settled at cell `at`, beside member 3's rise of cell 0 that ends in `then`,
    // on the fleet as `alter` left it.
    let settled = |then: Then, alter: &dyn Fn(&mut Fleet<'_>), (at, served): (usize, bool)| {
        let (mut fleet, _draws) = hosted(&config);
        queue(&mut fleet, 0, (0, 3, then));
        fleet.cells[1].holder = 3;
        alter(&mut fleet);
        let got = Got {
            served,
            whole: served,
            ..Got::default()
        };
        fleet.settle(at, (Purpose::Neighbour, None), got);
        fleet.log.served_beside_load
    };
    let unaltered = |_: &mut Fleet<'_>| {};
    let beside = (1, true);
    assert_eq!(settled(take(3), &unaltered, beside), 1);
    let active = |fleet: &mut Fleet<'_>| fleet.rises[0].active_at = Some(fleet.round);
    assert_eq!(
        settled(take(3), &active, beside),
        0,
        "a load whose session is active"
    );
    let taken = |fleet: &mut Fleet<'_>| fleet.cells[0].holder = 5;
    assert_eq!(
        settled(take(3), &taken, beside),
        0,
        "a load of a cell another member has since taken"
    );
    // Member 5 holds both cells and started no listed load.
    let both_taken = |fleet: &mut Fleet<'_>| {
        fleet.cells[0].holder = 5;
        fleet.cells[1].holder = 5;
    };
    assert_eq!(
        settled(take(3), &both_taken, beside),
        0,
        "a load another member started on a cell the GET's holder now holds"
    );
    let another = |fleet: &mut Fleet<'_>| fleet.cells[1].holder = 5;
    assert_eq!(
        settled(take(3), &another, beside),
        0,
        "a GET of another member's shard"
    );
    assert_eq!(
        settled(take(3), &unaltered, (0, true)),
        0,
        "a GET of the loading cell itself"
    );
    assert_eq!(
        settled(restart(3), &unaltered, beside),
        0,
        "a restart's load"
    );
    assert_eq!(
        settled(take(3), &unaltered, (1, false)),
        0,
        "a GET the shard did not serve"
    );
}

/// A member that serves holds nothing, whichever sequence brought its tenure up (`Fleet::risen`): a takeover's
/// tenure that serves ends its member's hold and its device hold, as a restart's and a fresh activation's do. On
/// the stall layout with no episode scripted, s0's standby H3 holds s0 as a takeover that kept a command, which is
/// a device hold, and a witness then starts its takeover of s0. Once that takeover's tenure serves, s0 holds no
/// entry and no device hold of H3.
#[test]
fn a_takeover_s_tenure_that_serves_ends_its_member_s_hold_and_device_hold() {
    let (at, member) = (0, 3);
    let config = Config::stall(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        assert_eq!(fleet.cells[at].placement.standby, member);
        let holds = |fleet: &Fleet<'_>| {
            let cell = &fleet.cells[at];
            let held = cell.held.iter().any(|(of, _)| *of == member);
            (held, cell.device_holds.contains(&member))
        };
        fleet.held(at, member, volumes::Held::of_takeover(None));
        assert_eq!(holds(fleet), (true, true), "the standby's hold");
        let before = fleet.record_now(at);
        let witness = crate::failover::detect::host::Revalidated {
            shard: before.shard,
            target: crate::failover::retire::Target::of(&before),
            until_us: u64::MAX,
        };
        let host = fleet.topology.members[member].host;
        assert!(super::super::fence_ahead(&fleet.store, before.shard, host));
        let owner = fleet
            .member_of(before.owner)
            .expect("the owner of the layout");
        let instance = fleet.topology.members[owner].instance;
        let zone = fleet.zone_of(at);
        let double = fleet.double(zone).expect("the zone double of the layout");
        double.detach(before.active, instance);
        fleet.publish_listings();
        fleet.take_over(live, slots, member, (before.active, witness, 0))?;
        while !fleet.rises.is_empty() {
            fleet.turn(live);
            fleet.step_rises(live)?;
        }
        let host = fleet.topology.members[member].host;
        assert_eq!(fleet.record_now(at).owner, host, "the takeover's record");
        let serving = live[at].as_ref().expect("the takeover's tenure");
        assert_eq!(serving.client.state(), SessionState::Active);
        assert_eq!(
            fleet.cells[at].recoveries.last().map(|r| r.host),
            Some(host)
        );
        assert_eq!(holds(fleet), (false, false), "the serving member's holds");
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// `owners::unread` names a failed role read by the regression its client raised the alarm for. A shard record
/// below the checkpoint the client adopted reads `Regression::Checkpoint` and raises `Alarm::Checkpoint`; a record
/// the store returns below the client's mark reads `Regression::Value` under the shard's key and raises
/// `Alarm::Regression`. Each rebuilt error equals the one the read returned.
#[test]
fn a_failed_role_read_is_named_by_the_regression_its_alarm_was_raised_for() {
    use crate::failover::records::{NamedCheckpoint, ShardRecord};
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Alarm, Key, Regression, StoreError};
    use crate::storage::store_tests::{client, seeded, shard};
    let key = Key::Shard(shard());
    let store = seeded();
    let (mut adopter, mut stale) = (client(&store), client(&store));
    let read = adopter.read::<ShardRecord>(key).unwrap();
    let held = stale.read::<ShardRecord>(key).unwrap();
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    let adopted = ShardRecord {
        checkpoint: Some(named),
        ..*read.value()
    };
    adopter.replace(&read, adopted).unwrap();
    adopter.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::DoubleWin);
    let _ = stale.replace(&held, *held.value());
    let before = owners::read_state(&adopter);
    assert_eq!(before, (Alarm::Clear, 0));
    let checkpoint = Regression::Checkpoint(shard());
    assert_eq!(
        adopter.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Regression(checkpoint))
    );
    assert_eq!(adopter.alarm(), Alarm::Checkpoint);
    assert_eq!(
        owners::unread(&adopter, before, shard()),
        StoreError::Regression(checkpoint)
    );
    let store = seeded();
    let mut below = client(&store);
    let first = below.read::<ShardRecord>(key).unwrap();
    below.bump(&first).unwrap();
    let before = owners::read_state(&below);
    store.schedule(Arm::StaleCurrentRead);
    let value = Regression::Value(key);
    assert_eq!(
        below.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Regression(value))
    );
    assert_eq!(below.alarm(), Alarm::Regression);
    assert_eq!(
        owners::unread(&below, before, shard()),
        StoreError::Regression(value)
    );
}
