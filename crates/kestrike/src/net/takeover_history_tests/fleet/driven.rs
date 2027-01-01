use super::oracles::{Judged, Watched};
use super::*;
use crate::failover::evidence::NotSole;
use crate::failover::fresh::tests::registrant;
use crate::failover::restart::Check;
use crate::failover::route::FrameKind;
use crate::failover::takeover::tests::Card;
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{client_config, configured_client};
use crate::storage::RefusalReason;

/// A fleet a case steps itself, with its live tenures: `driven` boots it, and a sibling module's case reads the
/// fleet and the tenures through it.
pub(super) struct Driven<'c, 'w> {
    pub(super) fleet: Fleet<'c>,
    pub(super) live: Live<'w>,
    draws: Draws,
    spare: Vec<(&'w Grounds, &'w Pools<'w>)>,
}

impl Driven<'_, '_> {
    fn crash(&mut self, at: usize) {
        let ground = self.spare.remove(0);
        let recovered = (self.fleet).recover(&mut self.live, ground, (at, true), &mut self.draws);
        recovered.expect("a crash episode that stops on no wait");
    }

    /// The steps of [`Fleet::recover`] for a crash of s0 in a fleet that serves no other shard, so that the episode
    /// draws no GET. `loaded` runs between the tenure's load and its sweep.
    fn crash_by_steps(&mut self, loaded: impl FnOnce(&mut Serving<'_>)) {
        let ground = self.spare.remove(0);
        let Self {
            fleet, live, draws, ..
        } = self;
        let episode = fleet.crash(live, 0, draws);
        let episode = episode.expect("a crash that draws no GET");
        assert!(episode.due.is_empty() && episode.before.is_empty());
        let crashed = fleet.round;
        for _ in 0..DOWN_ROUNDS {
            fleet.turn(live);
        }
        let restarted = fleet.restart(live, ground, (0, true));
        let restarted = restarted.expect("a restart that stops on no wait");
        let tenure = restarted.expect("premise: the third tenure rose");
        let rounds = fleet.round - crashed;
        (fleet.window, fleet.recovering) = (false, None);
        fleet.drain(live).expect("a drain that stops on no wait");
        loaded(live[0].as_mut().expect("the third tenure"));
        let recovered = fleet.recovered(live, 0, tenure, rounds, (true, episode.dropped));
        recovered.expect("a sweep that stops on no wait");
    }

    fn turns(&mut self, rounds: u64) {
        for _ in 0..rounds {
            self.fleet.turn(&mut self.live);
        }
    }

    fn shard(&self, at: usize) -> String {
        format!("shard {}", self.fleet.cells[at].placement.shard.get())
    }

    fn held_by_another_volume(&self, at: usize) -> Vec<crate::failover::evidence::Registrant> {
        let foreign = self.fleet.cells[(at + 1) % self.fleet.cells.len()].pair;
        vec![
            registrant(foreign, 1, true),
            registrant(self.fleet.cells[at].pair, 2, false),
        ]
    }

    fn raise_route(&self, at: usize, kind: FrameKind) {
        self.fleet.cells[at].world.raise_route(kind);
    }

    fn record_later_attempt(&self, at: usize) {
        let cell = &self.fleet.cells[at];
        let key = Key::Shard(cell.placement.shard);
        let stored = self.fleet.store.0.borrow().current(&key).cloned();
        let item = stored.expect("a stored shard record");
        let later = ShardRecord {
            attempts: cell.decoded(&item).attempts + 1,
            ..cell.decoded(&item)
        };
        let write = Write::Exact {
            expect: item.version,
            value: later.encode(),
        };
        let committed = Store::write(&mut self.fleet.store.clone(), &key, &write);
        assert!(matches!(committed, Outcome::Committed(_)));
    }

    fn conditions(&self, at: usize) -> [bool; 5] {
        let serving = self.live[at].as_ref().expect("a live tenure");
        let authority = serving.owner.authority_report();
        let cell = &self.fleet.cells[at];
        let route = cell.world.routes.route(cell.placement.shard);
        [
            authority.state == State::Serving,
            authority.report_age_us.is_some_and(|age| age < WINDOW),
            serving.owner.readiness() == Readiness::Live,
            serving.client.state() == SessionState::Active,
            matches!(route, Some(HighWater::Bound(_))),
        ]
    }

    fn lose_device(&mut self, at: usize) {
        let serving = self.live[at].as_ref().expect("a live tenure");
        serving.registry.borrow_mut().refuse = Some(RefusalReason::DeviceGone);
        self.turns(1);
    }

    fn replace_client(&mut self, at: usize) {
        let (grounds, pools) = self.spare.remove(0);
        let routes = Arc::clone(&self.fleet.cells[at].world.routes);
        let (client_end, _, _) = network(64, 8400, 21, [Faults::default(); 2]);
        let nonce = |nonce: &mut [u8; 16]| {
            nonce[..2].copy_from_slice(&[u8::MAX, 2]);
            Ok(())
        };
        let client = configured_client(
            0,
            client_config(0),
            &pools.client,
            &grounds.releases,
            client_end,
            Box::default(),
            nonce,
            routes,
        );
        self.live[at].as_mut().expect("a live tenure").client = client;
        self.turns(1);
    }

    fn assert_serves(&self, at: usize) {
        let serving = self.live[at].as_ref().expect("a live tenure");
        assert_eq!(serving.owner.authority_report().state, State::Serving);
        assert_eq!(serving.owner.readiness(), Readiness::Live);
        assert_eq!(serving.client.state(), SessionState::Active);
    }

    pub(super) fn judged(mut self) -> Report {
        for (cell, serving) in self.fleet.cells.iter_mut().zip(&self.live) {
            if let Some(serving) = serving {
                cell.close(serving, true);
            }
        }
        let decisions = self.draws.decisions();
        let tape = self.draws.finish().expect("a recorded tape");
        self.fleet.report(&self.live, decisions, tape)
    }
}

pub(super) fn driven<R>(
    config: &Config,
    (boot, again): (&[usize], &[usize]),
    prepare: impl FnOnce(&mut Fleet<'_>),
    body: impl for<'w> FnOnce(Driven<'_, 'w>) -> R,
) -> R {
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    prepare(&mut fleet);
    let slots = boot.iter().chain(again);
    let grounds: Vec<Grounds> = slots.map(|&at| Grounds::shared(fleet.share(at))).collect();
    let pools: Vec<Pools<'_>> = grounds.iter().map(Pools::new).collect();
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _inline = Inline::set();
    for (slot, &at) in boot.iter().enumerate() {
        let ground = (&grounds[slot], &pools[slot]);
        let booted = fleet.recover(&mut live, ground, (at, false), &mut draws);
        booted.expect("a boot that stops on no wait");
    }
    let spare = (boot.len()..grounds.len())
        .map(|slot| (&grounds[slot], &pools[slot]))
        .collect();
    body(Driven {
        fleet,
        live,
        draws,
        spare,
    })
}

const ALL: [usize; 6] = [0, 1, 2, 3, 4, 5];

fn six() -> Config {
    Config::six(1)
}

/// The six-host run driven through the round loop's own steps, every shard booted and crashed once, earns credit
/// with six crashes and no takeover. Each shard's Report tally counts exactly the Reports its table logged while
/// one of its tenures served: every shard restarts on its own host, so its table holds the Reports its pair issued
/// over the whole run, of which each incarnation's fence (a restart's two Reports) precedes its tenure, and one
/// Report a foreign pair logs on s3's table while its restarted tenure serves counts once more there. The account
/// takes no tenure's start mark, so a tally that summed the table's count at each close, or that started a tenure's
/// count before its fence, differs from it.
#[test]
fn the_same_steps_with_no_fault_earn_credit() {
    const FOREIGN: usize = 3;
    let fence = restart_tests::FULL
        .iter()
        .filter(|c| **c == "report")
        .count();
    let (report, logged) = driven(
        &six(),
        (&ALL, &ALL),
        |_| {},
        |mut fleet| {
            for at in ALL {
                fleet.crash(at);
            }
            let foreign = fleet.fleet.cells[(FOREIGN + 1) % ALL.len()].pair;
            {
                let mut table = fleet.fleet.cells[FOREIGN].world.reservation.borrow_mut();
                let report = crate::storage::ReservationCommand::Report { not_before: 0 };
                table.log.push(report);
                table.issuers.push(foreign);
            }
            fleet.turns(4);
            let logged: Vec<(usize, usize)> = (fleet.fleet.cells.iter())
                .map(|cell| {
                    let table = cell.world.reservation.borrow();
                    let others = (table.issuers.iter())
                        .filter(|by| **by != cell.pair)
                        .count();
                    (table.reports_by(cell.pair), others)
                })
                .collect();
            (fleet.judged(), logged)
        },
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!((report.crashes, report.takeovers), (6, 0));
    for (at, shard) in report.shards.iter().enumerate() {
        let (own, others) = logged[at];
        let name = format!("shard {}", shard.placement.shard.get());
        assert_eq!(shard.recoveries.len(), 2, "{name}");
        assert_eq!(others, usize::from(at == FOREIGN), "{name}");
        assert_eq!(
            shard.reports,
            own - fence * shard.recoveries.len() + others,
            "{name}: {own} own Reports, {others} foreign"
        );
    }
}

#[test]
fn a_refused_restart_reports_its_blocker_and_its_flip_request_fails_the_volume_check() {
    let report = driven(
        &six(),
        (&ALL, &[3]),
        |_| {},
        |mut fleet| {
            let held = fleet.held_by_another_volume(3);
            fleet.fleet.cells[3].world.reservation.borrow_mut().entries = held;
            fleet.crash(3);
            assert!(fleet.live[3].is_none());
            // The incarnation's refusal reads as the class `NotHolding`, which covers several causes, and the
            // assertions after the run check that class and the flip request. This replay checks the planted
            // table: `Restart::run` over a card on the cell's records and reservation table, with `restart_of`'s
            // empty peers and fixture bounds, reads `ForeignHolder`. The fencer reads the same table shape in the
            // row `unrecorded holder` of `host::fencer_tests::the_restart_rows_agree_between_the_card_and_the_fencer`.
            let cell = &fleet.fleet.cells[3];
            let member = fleet.fleet.topology.members[cell.placement.owner];
            let holder = holder_on(cell.placement.volume, cell.owner, member.instance);
            let mut card = Card::new(cell.pair, &cell.world.reservation);
            let mut client = crate::storage::store_tests::client(&fleet.fleet.store);
            let restart = restart_tests::restart_of(cell.placement.shard, holder);
            let refused = restart.run(&mut client, &cell.local, &mut card);
            let cause = refused.err().map(|refused| refused.check);
            assert_eq!(cause, Some(Check::NotHolding(NotSole::ForeignHolder)));
            fleet.judged()
        },
    );
    let shard = &report.shards[3];
    assert_eq!(shard.blockers, ["NotHolding"]);
    assert_eq!(shard.recoveries.len(), 1, "the boot alone recovered");
    let flip = Verdict::Fail(
        "a recovery requested a flip with no volume lost",
        "1 requests".into(),
    );
    assert_eq!(report.verdicts.keeps_volume, flip);
    assert_eq!(report.verdicts.settles, Verdict::Pass, "a blocker settles");
    assert_eq!(report.credit(), flip);
}

#[test]
fn a_tenure_whose_report_shows_a_foreign_holder_withdraws_and_requests_a_flip() {
    let (report, shard) = driven(
        &six(),
        (&ALL, &[0]),
        |_| {},
        |mut fleet| {
            fleet.crash(0);
            let held = fleet.held_by_another_volume(1);
            let serving = fleet.live[1].as_ref().expect("a live tenure");
            serving.registry.borrow_mut().entries = held;
            fleet.turns(WINDOW / ROUND_US + 2);
            let serving = fleet.live[1].as_ref().expect("a live tenure");
            let authority = serving.owner.authority_report();
            assert_eq!(authority.state, State::Withdrawn);
            assert!(authority.flip.is_some());
            let shard = fleet.shard(1);
            (fleet.judged(), shard)
        },
    );
    let flip = Verdict::Fail(
        "a recovery requested a flip with no volume lost",
        "1 requests".into(),
    );
    assert_eq!(report.verdicts.keeps_volume, flip);
    // The tenure's duties named `Retire`, so its close counts no withdrawal, as the close at a restart run's end
    // counts none: its listed exit fails the credit's first rule, and the settle check reads the shard, which no
    // owner serves and no blocker names, silent.
    let retired: Vec<u32> = (report.duties.exits.iter())
        .filter(|(.., exit, _)| matches!(exit, crate::host::Exit::Retire(_)))
        .map(|(of, ..)| *of)
        .collect();
    assert_eq!(retired, [2]);
    assert_eq!(report.evidence.settle[1].withdrawals, 0);
    assert_eq!(
        hosts::unscripted_exit(&report).and_then(|failed| failed.rule()),
        Some(hosts::DUTY_EXIT)
    );
    let silent = Verdict::Fail(oracles::SILENT, shard);
    assert_eq!(report.verdicts.settles, silent);
}

type Fault = fn(&mut Driven<'_, '_>);

#[test]
fn a_shard_that_lacks_one_condition_of_a_served_shard_is_not_served() {
    let every = [true; 5];
    let without = |at: usize| {
        let mut held = every;
        held[at] = false;
        held
    };
    let faults: [(&str, Fault, [bool; 5]); 8] = [
        (
            "an expired Report window",
            |fleet| {
                let serving = fleet.live[2].as_mut().expect("a live tenure");
                serving.pause(WINDOW / ROUND_US + 1);
            },
            without(1),
        ),
        (
            "a device that is gone",
            |fleet| fleet.lose_device(2),
            without(2),
        ),
        (
            "a client with no session",
            |fleet| fleet.replace_client(2),
            without(3),
        ),
        (
            "a route raised past the tenure",
            |fleet| {
                fleet.raise_route(2, FrameKind::Candidate);
                fleet.turns(2);
            },
            without(4),
        ),
        (
            "a record at a later attempt",
            |fleet| fleet.record_later_attempt(2),
            every,
        ),
        (
            "a record and a route at a later tenure",
            |fleet| {
                fleet.record_later_attempt(2);
                fleet.raise_route(2, FrameKind::Ready);
            },
            every,
        ),
        (
            "a route bound to a later tenure",
            |fleet| fleet.raise_route(2, FrameKind::Ready),
            every,
        ),
        (
            "a record with no standby",
            |fleet| {
                let record = ShardRecord {
                    standby: None,
                    ..fleet.fleet.cells[2].record_read()
                };
                super::tests::commit_shard(&fleet.fleet, &record);
            },
            every,
        ),
    ];
    let settled = |fault: Option<Fault>| {
        driven(
            &six(),
            (&ALL, &[0, 2]),
            |_| {},
            |mut fleet| {
                fleet.crash(0);
                if let Some(fault) = fault {
                    fault(&mut fleet);
                }
                let (held, shard) = (fleet.conditions(2), fleet.shard(2));
                (fleet.judged().verdicts.settles, held, shard)
            },
        )
    };
    for (name, fault, expected) in faults {
        let (settles, held, shard) = settled(Some(fault));
        assert_eq!(held, expected, "{name}");
        assert_eq!(
            settles,
            Verdict::Fail(
                "a shard neither serves with a standby nor reports a blocker",
                shard
            ),
            "{name}"
        );
    }
    let (settles, held, _) = settled(None);
    assert_eq!((settles, held), (Verdict::Pass, every));
}

#[test]
fn a_recovery_takes_longer_the_more_owners_its_hosts_share_divides_over() {
    let recovered = |owners: u32| {
        let config = six();
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        let share = HostShare {
            bytes: 24_576,
            owners,
            ..fleet.share(0)
        };
        let grounds = Grounds::shared(share);
        let pools = Pools::new(&grounds);
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let _inline = Inline::set();
        let booted = fleet.recover(&mut live, (&grounds, &pools), (0, false), &mut draws);
        assert_eq!(booted, Ok(()));
        let recovery = fleet.cells[0].recoveries[0];
        assert_eq!(recovery.share, share);
        assert_eq!(recovery.sweep, Some((8, 8)));
        let owner = &live[0].as_ref().expect("the recovered tenure").owner;
        let saturated = owner.recovery_report().io_saturated_windows;
        let bound = saturated > 0;
        assert_eq!(
            bound,
            owners > 1,
            "{owners} owners: a divided share bounds the load"
        );
        recovery.rounds
    };
    let rounds = [1, 2, 3].map(recovered);
    assert!(rounds[0] < rounds[1] && rounds[1] < rounds[2], "{rounds:?}");
}

#[test]
fn a_get_the_client_refuses_for_its_route_settles_unserved_and_fails_the_untouched_check() {
    let (report, shard) = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            fleet.raise_route(2, FrameKind::Candidate);
            fleet.fleet.send(&mut fleet.live, 2, 1, Purpose::Neighbour);
            assert!(fleet.fleet.flights.is_empty(), "the client sent nothing");
            let settled: Vec<(usize, bool)> = (fleet.fleet.neighbours.iter())
                .map(|settled| (settled.at, settled.served))
                .collect();
            assert_eq!(settled, [(2, false)]);
            let shard = fleet.shard(2);
            (fleet.judged(), shard)
        },
    );
    let refused = Verdict::Fail(
        "an untouched shard did not serve a request its object's bytes",
        shard,
    );
    assert_eq!(report.verdicts.untouched, refused);
}

#[test]
fn a_store_request_a_tenure_that_stops_or_a_moved_route_on_an_untouched_shard_fails_the_run() {
    let quiet = (false, false);
    let faults: [(&str, Fault, (bool, bool), &str); 4] = [
        (
            "a store read of a coverage page",
            |fleet| {
                let key = Key::Page(fleet.fleet.cells[2].placement.shard, 0);
                let read = Store::read(&mut fleet.fleet.store.clone(), &key);
                assert!(read.is_ok());
            },
            (true, false),
            "an untouched shard's records took a store request other than its own record views",
        ),
        (
            "a tenure that ended",
            |fleet| {
                let ended = fleet.live[2].take().expect("a live tenure");
                fleet.fleet.cells[2].close(&ended, true);
            },
            (false, true),
            "an untouched shard changed its tenure",
        ),
        (
            "a tenure that lost its reservation",
            |fleet| {
                let reservation = &fleet.fleet.cells[2].world.reservation;
                reservation.borrow_mut().entries.clear();
                fleet.turns(WINDOW / ROUND_US + 2);
                let serving = fleet.live[2].as_ref().expect("a live tenure");
                let state = serving.owner.authority_report().state;
                assert_eq!(state, State::Withdrawn);
            },
            (false, true),
            "an untouched shard changed its tenure",
        ),
        (
            "a raised route",
            |fleet| {
                fleet.raise_route(2, FrameKind::Candidate);
                fleet.turns(2);
                fleet.assert_serves(2);
            },
            (false, true),
            "an untouched shard changed its tenure",
        ),
    ];
    let watched = |fault: Option<Fault>| {
        driven(
            &six(),
            (&ALL, &[]),
            |_| {},
            |mut fleet| {
                let crashed = fleet.fleet.crash(&mut fleet.live, 0, &mut fleet.draws);
                let episode = crashed.expect("a recorded episode");
                assert!(episode.dropped);
                if let Some(fault) = fault {
                    fault(&mut fleet);
                }
                fleet.fleet.watch(&fleet.live, &episode);
                let rows: Vec<Watched> = (fleet.fleet.watched.iter())
                    .map(|&(watch, _)| watch)
                    .collect();
                let shard = fleet.shard(2);
                (rows, shard, fleet.judged().verdicts.untouched)
            },
        )
    };
    for (name, fault, changed, rule) in faults {
        let (rows, shard, untouched) = watched(Some(fault));
        let flags: Vec<(bool, bool)> = (rows.iter())
            .map(|watch| (watch.requested, watch.moved))
            .collect();
        assert_eq!(flags, [quiet, changed, quiet, quiet, quiet], "{name}");
        assert_eq!(untouched, Verdict::Fail(rule, shard), "{name}");
    }
    let (rows, _, untouched) = watched(None);
    assert_eq!(rows.len(), 5, "every shard that served at the crash");
    assert!(rows.iter().all(|watch| !watch.requested && !watch.moved));
    assert_eq!(
        untouched,
        Verdict::Unrun("no request reached an untouched shard during a recovery")
    );
}

/// A tenure that serves through another shard's crash and whose serving duties take no turn for one view period
/// fails the untouched check by the reads rule: its records took no view where the period holds one. The same
/// rounds with every tenure's duties running fail no rule.
#[test]
fn an_untouched_tenure_whose_duties_take_no_turn_for_a_view_period_fails_the_reads_rule() {
    let watched = |stopped: bool| {
        driven(
            &six(),
            (&ALL, &[]),
            |_| {},
            |mut fleet| {
                let crashed = fleet.fleet.crash(&mut fleet.live, 0, &mut fleet.draws);
                let episode = crashed.expect("a recorded episode");
                if stopped {
                    let serving = fleet.live[2].as_mut().expect("a live tenure");
                    assert!(serving.duties.take().is_some(), "the tenure ran duties");
                }
                fleet.turns(oracles::VIEW_ROUNDS);
                fleet.assert_serves(2);
                fleet.fleet.watch(&fleet.live, &episode);
                let views: Vec<u64> = (fleet.fleet.watched.iter())
                    .map(|(watch, _)| watch.views.shard)
                    .collect();
                let shard = fleet.shard(2);
                (views, shard, fleet.judged().verdicts.untouched)
            },
        )
    };
    let (views, shard, untouched) = watched(true);
    assert_eq!(views, [1, 0, 1, 1, 1]);
    let rounds = oracles::VIEW_ROUNDS;
    let at = format!("{shard} reads volume 0 shard 0 other 0 over {rounds} rounds");
    let reads = "an untouched shard's reads were other than one volume-record and one shard-record read a view period and one shard-record read more behind each new version of the volume record";
    assert_eq!(untouched, Verdict::Fail(reads, at));
    let (views, _, untouched) = watched(false);
    assert_eq!(views, [1; 5]);
    assert_eq!(
        untouched,
        Verdict::Unrun("no request reached an untouched shard during a recovery")
    );
}

/// The workload's FILL steps the tenure with its serving duties, one duty turn after each owner poll: a record view
/// that falls due at the fill's first poll is submitted on that poll, and one more each view period the fill spans.
#[test]
fn the_workload_s_fill_takes_a_duty_turn_after_each_owner_poll() {
    let (polls, views) = driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |_| {},
        |mut fleet| {
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            assert!(
                duties_opened(serving, &mut actors::duties),
                "the duties' open"
            );
            let viewed = |fleet: &Fleet<'_>| fleet.duty_views(0).volume;
            // Turns up to the one that submits a view, then the turns before the next view falls due.
            let mut before = viewed(&fleet.fleet);
            for _ in 0..=oracles::VIEW_ROUNDS {
                assert_eq!(actors::duties(serving), None);
                if viewed(&fleet.fleet) > before {
                    break;
                }
                before = viewed(&fleet.fleet);
            }
            assert_eq!(viewed(&fleet.fleet), before + 1, "a view was submitted");
            for _ in 1..oracles::VIEW_ROUNDS {
                assert_eq!(actors::duties(serving), None);
            }
            let (turn, before) = (serving.turn, viewed(&fleet.fleet));
            let n = fleet.fleet.config.shape.objects + 1;
            assert!(filled(
                &mut fleet.fleet.cells[0].world,
                serving,
                n,
                &mut actors::duties_alone
            ));
            (serving.turn - turn, viewed(&fleet.fleet) - before)
        },
    );
    assert!(polls >= 1, "the fill polled the owner");
    assert_eq!(
        views,
        polls.div_ceil(oracles::VIEW_ROUNDS),
        "record views over the fill's {polls} owner polls"
    );
}

#[test]
fn a_get_counts_inside_the_window_until_the_recovering_session_is_active() {
    let inside = driven(
        &six(),
        (&[0], &[]),
        |_| {},
        |mut fleet| {
            for recovering in [None, Some(0)] {
                (fleet.fleet.window, fleet.fleet.recovering) = (true, recovering);
                fleet.fleet.send(&mut fleet.live, 0, 1, Purpose::Neighbour);
                fleet.fleet.drain(&mut fleet.live).expect("a served GET");
            }
            let rows = fleet.fleet.neighbours.iter();
            rows.map(|settled| (settled.served, settled.inside))
                .collect::<Vec<_>>()
        },
    );
    assert_eq!(inside, [(true, true), (true, false)]);
}

#[test]
fn a_complete_read_of_other_bytes_is_not_served_and_violates_the_history() {
    let swap = |fleet: &mut Fleet<'_>| {
        let cell = &mut fleet.cells[0];
        let named = cell.world.a.named;
        let other = crate::oracle::Label(99);
        cell.world.a = tenure_a_on(cell.placement.shard, 8, |n| {
            content(n, if n == 1 { other } else { first(n) })
        });
        assert_eq!(cell.world.a.named, named, "the record names the capture");
    };
    let (judged, report) = driven(&six(), (&ALL, &[]), swap, |fleet| {
        (fleet.fleet.cells[0].judged(), fleet.judged())
    });
    let rule = "a complete read returned bytes other than the label's content";
    assert_eq!(judged, Judged::Violated(rule));
    assert_eq!(report.shards[0].recoveries[0].sweep, Some((8, 7)));
    let unserved = Verdict::Fail(
        "a retained entry was not served its exact bytes at the recovered tenure",
        "shard 1 served 7 of 8".into(),
    );
    assert_eq!(report.verdicts.retained, unserved);
}

#[test]
fn a_tenure_that_reads_nothing_leaves_its_retained_set_never_served() {
    let rest = [1, 2, 3, 4, 5];
    let (judged, report) = driven(
        &six(),
        (&rest, &[0]),
        |_| {},
        |mut fleet| {
            let ground = fleet.spare.remove(0);
            let restarted = fleet.fleet.restart(&mut fleet.live, ground, (0, false));
            assert!(matches!(restarted, Ok(Some(_))), "{restarted:?}");
            let ended = fleet.live[0].take().expect("the restarted tenure");
            fleet.fleet.cells[0].close(&ended, true);
            drop(ended);
            (fleet.fleet.cells[0].judged(), fleet.judged())
        },
    );
    assert_eq!(judged, Judged::Unserved(NEVER_SERVED));
    assert_eq!(
        report.verdicts.retained,
        Verdict::Unrun("the retained-set sweep did not run")
    );
}

/// A booted shard whose history passes fails F3 by `ACCOUNT` through `Cell::judged` once its swept recovery's record
/// counts one more object eligible, and served, than the history oracle's account of that tenure holds. The sweep
/// stays whole, so the account rule alone decides the verdict.
#[test]
fn a_swept_tenure_whose_account_holds_fewer_objects_than_its_sweep_fails_the_history_check() {
    let (passed, edited, report) = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let passed = fleet.fleet.cells[0].judged();
            let recovered =
                (fleet.fleet.cells[0].recoveries.last_mut()).expect("the boot recovery");
            let (eligible, served) = recovered.sweep.expect("the boot's sweep");
            assert_eq!(eligible, served, "a whole sweep");
            recovered.sweep = Some((eligible + 1, served + 1));
            (passed, fleet.fleet.cells[0].judged(), fleet.judged())
        },
    );
    assert_eq!(passed, Judged::Passed);
    let account =
        "the history oracle's account of a swept tenure does not hold every object served";
    assert_eq!(account, oracles::ACCOUNT);
    assert_eq!(edited, Judged::Violated(account));
    let short = Verdict::Fail(account, "shard 1".into());
    assert_eq!(report.verdicts.retained, short);
}

/// `ACCOUNT` rejects `Some((1, 1))` for a multi-object sweep even though the recorded counts match.
#[test]
fn a_sweep_the_fence_cut_fails_the_account_with_its_partial_count_and_passes_with_none() {
    let (passed, partial, none) = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let passed = fleet.fleet.cells[0].judged();
            let cell = &mut fleet.fleet.cells[0];
            let recovered = cell.recoveries.last_mut().expect("the boot recovery");
            let (eligible, served) = recovered.sweep.expect("the boot's sweep");
            assert!(
                eligible > 1 && eligible == served,
                "a whole sweep of several objects"
            );
            recovered.sweep = Some((1, 1));
            let partial = cell.judged();
            let recovered = cell.recoveries.last_mut().expect("the boot recovery");
            recovered.sweep = None;
            (passed, partial, cell.judged())
        },
    );
    assert_eq!(passed, Judged::Passed);
    assert_eq!(partial, Judged::Violated(oracles::ACCOUNT));
    assert_eq!(none, Judged::Passed);
}

/// The fleet records `None` when a sweep encounters a fenced tenure. `Cell::fenced_tenure` recognizes the fence when
/// the owner's latest event has kind `Ended` in the volume record named by `record.active`.
#[test]
fn a_sweep_that_meets_its_tenure_fenced_records_no_counts() {
    let (whole, fenced, judged) = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let tenure = fleet.live[0].as_ref().expect("s0's boot tenure").tenure;
            let sweep = |fleet: &mut Driven<'_, '_>| {
                let swept = fleet
                    .fleet
                    .recovered(&mut fleet.live, 0, tenure, 0, (false, false));
                swept.expect("a sweep that stops on no wait");
                let recovered = fleet.fleet.cells[0].recoveries.last();
                recovered.expect("the sweep's recovery").sweep
            };
            let whole = sweep(&mut fleet);
            let record = fleet.fleet.cells[0].record_read();
            assert!(!fleet.fleet.cells[0].fenced_tenure(tenure, &record));
            fleet.fleet.end_owner_entry(0);
            assert!(fleet.fleet.cells[0].fenced_tenure(tenure, &record));
            let fenced = sweep(&mut fleet);
            (whole, fenced, fleet.fleet.cells[0].judged())
        },
    );
    let (eligible, served) = whole.expect("a whole sweep");
    assert!(eligible > 0 && eligible == served, "{whole:?}");
    assert_eq!(fenced, None);
    assert_eq!(judged, Judged::Passed);
}

#[test]
fn a_sweep_the_fence_meets_at_a_get_leaves_no_counts_and_no_unserved_object() {
    let config = six();
    for met in [2, config.shape.objects] {
        let report = driven(
            &config,
            (&ALL, &[]),
            |fleet| fleet.fence_sweep = Some((0, met)),
            |fleet| fleet.judged(),
        );
        let shard = &report.shards[0];
        let [boot] = shard.recoveries[..] else {
            panic!("one recovery: {:?}", shard.recoveries);
        };
        let retained = report.verdicts.retained.clone();
        assert_eq!(
            (boot.sweep, &shard.unserved[..], retained),
            (None, &[][..], Verdict::Unrun(oracles::UNSWEPT)),
            "the fence at the GET of object {met}"
        );
    }
}

#[test]
fn a_fence_at_a_sweep_s_last_get_leaves_no_counts_where_every_counted_object_was_served() {
    let config = six();
    let (objects, fill) = (config.shape.objects, config.shape.objects + 1);
    let (whole, fenced) = driven(
        &config,
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let Driven { fleet, live, .. } = &mut fleet;
            let serving = live[0].as_mut().expect("s0's boot tenure");
            let tenure = serving.tenure;
            let mut turn = super::cell_turn(&mut fleet.flights, 0);
            let world = &mut fleet.cells[0].world;
            assert!(super::filled(world, serving, fill, &mut turn));
            let last = world.objects.last().map(|object| object.n);
            assert_eq!(
                last,
                Some(fill),
                "premise: the sweep asks for the fill last"
            );
            drop(turn);
            let mut sweep = |fence: Option<(usize, u8)>| {
                fleet.fence_sweep = fence;
                let swept = fleet.recovered(live, 0, tenure, 0, (false, false));
                swept.expect("a sweep that stops on no wait");
                let recovered = fleet.cells[0].recoveries.last();
                (recovered.expect("the sweep's recovery").sweep, fleet.swept)
            };
            (sweep(None), sweep(Some((0, fill))))
        },
    );
    let served = u32::from(objects);
    assert_eq!(whole, (Some((served, served)), served));
    assert_eq!(fenced, (None, served), "the fence at the GET of the fill");
}

#[test]
fn a_recovery_reports_its_rounds_from_the_crash_its_owners_peak_and_its_storages_share() {
    let config = six();
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let odd = HostShare {
        owners: 7,
        ..fleet.share(1)
    };
    assert_ne!(odd, fleet.share(1));
    let grounds = [fleet.share(0), odd].map(Grounds::shared);
    let pools = [Pools::new(&grounds[0]), Pools::new(&grounds[1])];
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _inline = Inline::set();

    let restarted = fleet.restart(&mut live, (&grounds[0], &pools[0]), (0, false));
    assert!(matches!(restarted, Ok(Some(_))), "{restarted:?}");
    let restart_rounds = fleet.round;
    let recovered = fleet.recover(&mut live, (&grounds[1], &pools[1]), (1, false), &mut draws);
    assert_eq!(recovered, Ok(()));
    let recovery = fleet.cells[1].recoveries[0];
    assert_eq!(recovery.rounds, restart_rounds + DOWN_ROUNDS);
    for serving in live.iter().flatten() {
        assert_eq!(serving.turn, fleet.round, "one round clock");
    }
    let owner = &live[1].as_ref().expect("the recovered tenure").owner;
    let peak = owner.recovery_report().io_peak_bytes;
    assert!(peak > 0);
    assert_eq!(recovery.peak_bytes, peak);
    assert_eq!(recovery.share, odd);
}

/// Across one tenure's FILL and acknowledged INVALIDATE, the requests on its shard's records are those of its
/// serving duties alone, and `Cell::page_key`, which keys the coverage page of a held INVALIDATE, sends none: it
/// reads the cell's seeded page count and returns the key the stored shard record gives. The request count the
/// untouched-shard rule samples stays equal across both. The test calls `Cell::page_key` itself; the acknowledged
/// INVALIDATE takes the branch of `Fleet::acknowledge` that keys no page.
#[test]
fn an_acknowledged_invalidate_takes_no_store_request_beyond_its_duties() {
    driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let fill = fleet.fleet.config.shape.objects + 1;
            let before = fleet.fleet.hosts_requests(2);
            let acknowledged = fleet.fleet.acknowledge(&mut fleet.live, 2, (fill, 1));
            assert!(acknowledged, "the FILL and the INVALIDATE");
            let page = fleet.fleet.cells[2].page_key(1);
            assert_eq!(fleet.fleet.hosts_requests(2), before);
            // The world's key reads the stored shard record through a store client, one counted request.
            assert_eq!(page, fleet.fleet.cells[2].world.page_key(1));
            assert_eq!(fleet.fleet.hosts_requests(2), before + 1);
        },
    );
}

/// A drawn span's background workload leaves the store's request counts on its shards' records as they were. Across
/// one `Fleet::background` call of span 0 on the `large` layout, the count the untouched-shard rule samples
/// (`Fleet::hosts_requests`) stays equal on every cell whose tenure held an INVALIDATE: the workload keys the held
/// INVALIDATE's coverage page with `Cell::page_key`, from the cell's seeded page count. The serving duties take
/// their turns outside the call, so a rise of the count across it is the workload's own request.
#[test]
fn a_spans_background_hold_takes_no_store_request_beyond_its_duties() {
    use super::cycles::{FIRST_ROUND, WORK_ROUND};
    let config = Config::large(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let mut rises = Vec::new();
    let _ = fleet.play_script_with(draws, |fleet, live, _| {
        // Span 0's workload runs at its work round once boundary 0 is sampled.
        fleet.round = fleet.host_start + FIRST_ROUND + WORK_ROUND;
        fleet.cycles.sampled = 1;
        let cells = 0..fleet.cells.len();
        let before: Vec<u64> = cells.map(|at| fleet.hosts_requests(at)).collect();
        fleet.background(live);
        assert_eq!(fleet.cycles.work.held as usize, fleet.cycles.holds.len());
        let held = fleet.cycles.holds.iter().map(|hold| hold.0);
        rises = held
            .map(|at| (at, fleet.hosts_requests(at) - before[at]))
            .collect();
        // The run ends here: its report would judge a workload the test ran out of turn.
        Err(Stopped::Stalled(Stall {
            identity: String::new(),
            shard: None,
            waited: "the test's end",
            round: fleet.round,
        }))
    });
    assert!(!rises.is_empty(), "span 0 holds an INVALIDATE");
    let none: Vec<(usize, u64)> = rises.iter().map(|&(at, _)| (at, 0)).collect();
    assert_eq!(rises, none, "each holding cell and its requests' rise");
}

/// A torn-down tenure's device is sampled once its drain ends. The tenure is torn down with a GET's medium read on
/// its device, which the drain executes: the tenure's last `Commands` step then counts every command the device
/// accepted, and a capture that passed its bound during the drain marks the shard's step list overflowed, which the
/// ownership verdict reads as truncated evidence.
#[test]
fn a_teardown_samples_the_tenures_device_after_its_drain() {
    use crate::oracle::ownership::Step;
    use crate::storage::Operation;
    driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let mut serving = fleet.live[2].take().expect("a live tenure");
            let _get = serving.send(object_key(1));
            let mut rounds = 0;
            while serving.control.outstanding() == 0 {
                assert!(rounds < 16, "the GET reads the medium");
                serving.step();
                rounds += 1;
            }
            let (control, tenure) = (serving.control.clone(), serving.tenure);
            let steps = std::rc::Rc::clone(&fleet.fleet.cells[2].world.steps);
            fleet.fleet.cells[2].close(&serving, true);
            assert!(
                !steps.borrow().overflowed,
                "no capture overflow before the drain"
            );
            // The capture holds its bound from here, so the drain's first captured event overflows it.
            control.set_capture_bound(control.capture().events.len());
            let listed = steps.borrow().list.len();
            assert!(serving.tear_down(TEARDOWN_ROUNDS), "the owner shut down");
            assert_eq!(control.outstanding(), 0, "the drain executed the read");
            let accepted = control.accepted(Operation::Read) + control.accepted(Operation::Write);
            let steps = steps.borrow();
            assert_eq!(steps.list.len(), listed + 1, "one step for the drain");
            let sampled = matches!(
                steps.list.last(),
                Some(Step::Commands { tenure: of, accepted: count, succeeded })
                    if *of == tenure && *count == accepted as u64 && succeeded.is_empty()
            );
            assert!(sampled, "{:?}", steps.list.last());
            assert!(steps.overflowed, "the drain's capture overflow");
        },
    );
}

/// The cell's close counts a withdrawal for a tenure that a caller counts, whose authority left `Serving` and whose
/// duties named no exit, and for no other. `Fleet::crash` closes each tenure it drops counted. s0's tenure withdrew
/// and named no exit: its crash counts one. s1's withdrew and named `Rerun(Withdrawn)`: its crash counts none, as
/// its exit judges it. s2's serves: its crash counts none. s3's withdrew, named no exit and closes uncounted: none.
/// The report's settle verdict fails by the withdrawn rule for s0 alone, and its duty exits list s1's.
#[test]
fn a_crash_counts_a_withdrawal_only_for_a_tenure_that_withdrew_and_named_no_exit() {
    use crate::failover::serving::{Cause, Event};
    let (counts, report) = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            for at in [0, 1, 3] {
                let serving = fleet.live[at].as_mut().expect("a live tenure");
                let now = serving.turn * ROUND_US;
                (serving.owner).authority_event(Event::Withdraw(Cause::Unheld), now);
                assert_eq!(serving.owner.authority_report().state, State::Withdrawn);
            }
            let named = fleet.live[1].as_mut().expect("a live tenure");
            named.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
            for at in [0, 1, 2] {
                let crashed = fleet.fleet.crash(&mut fleet.live, at, &mut fleet.draws);
                assert!(crashed.expect("a recorded episode").dropped, "s{at}");
            }
            let uncounted = fleet.live[3].take().expect("a live tenure");
            fleet.fleet.cells[3].close(&uncounted, false);
            let cells = fleet.fleet.cells.iter();
            let counts: Vec<usize> = cells.map(|cell| cell.withdrawals).collect();
            (counts, fleet.judged())
        },
    );
    assert_eq!(counts, [1, 0, 0, 0, 0, 0]);
    let withdrawn = Verdict::Fail(
        "a tenure that no fault deposed stopped serving",
        "shard 1 1 tenures".into(),
    );
    assert_eq!(report.verdicts.settles, withdrawn);
    let exits: Vec<u32> = (report.duties.exits.iter())
        .map(|(shard, ..)| *shard)
        .collect();
    assert_eq!(exits, [2]);
}

/// A turn whose duties withdrew the tenure gives the ownership monitor the count at the withdrawal. The duties read
/// a record that names a later tenure and withdraw the authority after the turn's `Commands` step: that turn emits a
/// second `Commands` step and the tenure's `Withdrawn` step, and the teardown of its `Deposed` exit adds the drain's
/// `Commands` step, which the monitor judges against the count at the withdrawal. `Fleet::tear_down` lists the
/// tenure torn down and counts no withdrawal for it.
#[test]
fn a_turn_whose_duties_withdrew_the_tenure_notes_the_withdrawal_before_the_teardowns_drain() {
    use crate::oracle::ownership::Step;
    driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            fleet.record_later_attempt(2);
            let mut serving = fleet.live[2].take().expect("a live tenure");
            let steps = std::rc::Rc::clone(&fleet.fleet.cells[2].world.steps);
            let (mut rounds, mut listed) = (0, 0);
            while serving.duty_exit.is_none() {
                assert!(rounds < 64, "the duties read the later tenure");
                listed = steps.borrow().list.len();
                let _ = super::actors::duties(&mut serving);
                rounds += 1;
            }
            assert_eq!(serving.duty_exit, Some(crate::host::Exit::Deposed));
            let tenure = serving.tenure;
            assert!(fleet.fleet.tear_down(2, serving), "the owner shut down");
            let shard = fleet.fleet.cells[2].placement.shard.get();
            assert_eq!(fleet.fleet.torn, [(shard, tenure, true)]);
            assert_eq!(
                fleet.fleet.cells[2].withdrawals, 0,
                "its exit judges a torn-down tenure"
            );
            let steps = steps.borrow();
            let [
                Step::Commands { tenure: polled, .. },
                Step::Commands {
                    tenure: sampled,
                    accepted: before,
                    ..
                },
                Step::Withdrawn { tenure: withdrawn },
                Step::Commands {
                    tenure: drained,
                    accepted: after,
                    ..
                },
            ] = &steps.list[listed..]
            else {
                panic!("{:?}", &steps.list[listed..]);
            };
            assert_eq!([*polled, *sampled, *withdrawn, *drained], [tenure; 4]);
            assert_eq!(before, after, "the drain accepted no command");
        },
    );
}

/// The drain of a teardown lands the removal record of an INVALIDATE that the tenure still held at its close, and the
/// shard's next load reads it. So `Fleet::tear_down` settles the INVALIDATE by the media behind the drain: a read at
/// the close finds no record and leaves the object retained.
#[test]
fn a_teardown_settles_a_held_invalidate_by_the_removal_record_that_its_drain_lands() {
    const AT: usize = 2;
    driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let Driven { fleet, live, .. } = &mut fleet;
            let fill = fleet.config.shape.objects + 1;
            let acknowledged = fleet.acknowledge(live, AT, (fill, BOOT_INVALIDATE));
            assert!(acknowledged, "premise: the tenure opened its suffix");
            let mut serving = live[AT].take().expect("a live tenure");
            let (n, tenure) = (BOOT_INVALIDATE + 1, serving.tenure);
            assert_eq!(super::super::hold(&mut serving, n), Ok(true));
            let page = fleet.cells[AT].page_key(n);
            fleet.cells[AT].unsettled.push((n, page, tenure));
            let landed = |fleet: &Fleet<'_>| removal(&fleet.cells[AT].world, tenure, n).is_some();
            assert!(!landed(fleet), "premise: no record at the close");
            assert!(fleet.tear_down(AT, serving), "the owner shut down");
            assert!(landed(fleet), "premise: the drain landed the record");
            assert!(fleet.cells[AT].invalidated.contains(&n));
        },
    );
}

/// A deposition's exit is judged by the records the duties met when they named it. A tenure whose exit names
/// `Rerun(RecordedHolder)` while its own pair holds the shard's reservation, and whose record a later write moves
/// past it before its close, ends at an exit the scenario does not script: a write after the exit excuses nothing,
/// whether the exit came from no duties turn or from a turn that met the tenure's own reservation. A `Deposed` the
/// duties named under a record that already named a later tenure is the scenario's.
#[test]
fn a_write_after_a_duty_exit_excuses_no_deposition_the_exits_turn_did_not_meet() {
    let unscripted = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, unscripted);
    use crate::host::{Exit, Rerun};
    let judged = |seen: bool| {
        driven(
            &six(),
            (&ALL, &[]),
            |_| {},
            |mut fleet| {
                let mut serving = fleet.live[2].take().expect("a live tenure");
                serving.duty_exit = Some(Exit::Rerun(Rerun::RecordedHolder));
                let key = Key::Shard(fleet.fleet.cells[2].placement.shard);
                let stored = |fleet: &Fleet<'_>| {
                    let store = fleet.store.0.borrow();
                    store.current(&key).map(|item| item.version.get())
                };
                let at_exit = stored(&fleet.fleet);
                if seen {
                    serving.exit_seen = Some(serving.records_seen());
                    assert_eq!(serving.exit_seen.map(|(_, other, ..)| other), Some(false));
                }
                fleet.record_later_attempt(2);
                assert!(stored(&fleet.fleet) > at_exit, "a write behind the exit");
                let _ = fleet.fleet.tear_down(2, serving);
                let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
                // The exit's row keeps the store version of the exit's turn, and none for an exit no turn named:
                // the close, which follows the later write, samples no version of its own.
                let (.., records) = report.duties.exits.last().expect("the exit's row");
                assert_eq!(records.version, at_exit.filter(|_| seen));
                hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
            },
        )
    };
    assert_eq!(judged(false), Some(hosts::DUTY_EXIT));
    assert_eq!(judged(true), Some(hosts::DUTY_EXIT));
    let deposed = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            fleet.record_later_attempt(2);
            let mut serving = fleet.live[2].take().expect("a live tenure");
            for _ in 0..64 {
                if serving.duty_exit.is_some() {
                    break;
                }
                let _ = super::actors::duties(&mut serving);
            }
            assert_eq!(serving.duty_exit, Some(Exit::Deposed));
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            hosts::unscripted_exit(&report)
        },
    );
    assert_eq!(deposed, None);
}

fn exit_judged(
    named: (crate::host::Exit, Option<crate::failover::serving::Cause>),
    ended_first: bool,
    moved: bool,
) -> Option<&'static str> {
    exit_judged_at(named, ended_first, moved, None)
}

/// [`exit_judged`] with the fence's mark behind the owner's ended entry: `Some(true)` writes it ahead of the
/// exit's turn, and `Some(false)` behind it.
fn exit_judged_at(
    (exit, cause): (crate::host::Exit, Option<crate::failover::serving::Cause>),
    ended_first: bool,
    moved: bool,
    mark: Option<bool>,
) -> Option<&'static str> {
    driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let mut serving = fleet.live[2].take().expect("a live tenure");
            if ended_first {
                fleet.fleet.end_owner_entry(2);
            }
            if mark == Some(true) {
                mark_ended_entry(&fleet.fleet, 2);
            }
            if let Some(cause) = cause {
                let now = serving.turn * ROUND_US;
                let event = crate::failover::serving::Event::Withdraw(cause);
                serving.owner.authority_event(event, now);
            }
            assert_eq!(serving.owner.authority_report().withdrawal, cause);
            serving.duty_exit = Some(exit);
            serving.exit_seen = Some(serving.records_seen());
            if mark == Some(false) {
                mark_ended_entry(&fleet.fleet, 2);
            }
            if !ended_first {
                fleet.fleet.end_owner_entry(2);
            }
            if moved {
                fleet.record_later_attempt(2);
            }
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
        },
    )
}

#[test]
fn a_recorded_holder_exit_is_the_fence_s_only_where_its_turn_met_the_owner_s_attach_ended() {
    let unscripted = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, unscripted);
    let holder = crate::host::Exit::Rerun(crate::host::Rerun::RecordedHolder);
    assert_eq!(exit_judged((holder.clone(), None), true, false), None);
    assert_eq!(
        exit_judged((holder.clone(), None), false, false),
        Some(hosts::DUTY_EXIT),
        "an end of the attach behind the exit's turn"
    );
    assert_eq!(
        exit_judged((holder, None), true, true),
        None,
        "a later attempt ahead of the close"
    );
}

#[test]
fn a_withdrawn_exit_of_a_tenure_whose_attach_ended_is_no_exit_of_the_fence() {
    let unscripted = "a tenure's serving duties ended at an exit its scenario does not script";
    assert_eq!(hosts::DUTY_EXIT, unscripted);
    use crate::failover::serving::{Cause, Deposing};
    use crate::host::{Exit, Rerun};
    let withdrawn = || Exit::Rerun(Rerun::Withdrawn);
    assert_eq!(
        exit_judged((withdrawn(), None), true, false),
        Some(hosts::DUTY_EXIT),
        "a withdrawal behind the end of the attach"
    );
    assert_eq!(
        exit_judged((withdrawn(), None), false, false),
        Some(hosts::DUTY_EXIT),
        "an end of the attach behind the exit's turn"
    );
    assert_eq!(
        exit_judged((Exit::Rerun(Rerun::Unwound), None), true, false),
        Some(hosts::DUTY_EXIT),
        "an exit the fence does not cause"
    );
    let conflict = Cause::Status(Deposing::Conflict);
    for cause in [
        Cause::Regression,
        Cause::Unheld,
        Cause::RecordedHolder,
        Cause::Planned,
        Cause::Status(Deposing::PreemptAborted),
    ] {
        assert_eq!(
            exit_judged((withdrawn(), Some(cause)), true, false),
            Some(hosts::DUTY_EXIT),
            "{cause:?}: a withdrawal the fence does not bring about"
        );
    }
    for cause in [Cause::Unverified, conflict] {
        assert_eq!(
            exit_judged((withdrawn(), Some(cause)), false, false),
            Some(hosts::DUTY_EXIT),
            "{cause:?}: an end of the attach behind the exit's turn"
        );
        assert_eq!(
            exit_judged((Exit::Rerun(Rerun::Unwound), Some(cause)), true, false),
            Some(hosts::DUTY_EXIT),
            "{cause:?}: an exit the fence does not cause"
        );
        assert_eq!(
            exit_judged((withdrawn(), Some(cause)), true, false),
            Some(hosts::DUTY_EXIT),
            "{cause:?}: an end the fence has not marked, and a lapse no turn read verified"
        );
    }
    let marked = |cause: Cause, ahead: bool| {
        exit_judged_at((withdrawn(), Some(cause)), true, false, Some(ahead))
    };
    assert_eq!(
        marked(conflict, true),
        None,
        "a conflict behind the fence's mark"
    );
    assert_eq!(
        marked(conflict, false),
        Some(hosts::DUTY_EXIT),
        "a conflict ahead of the fence's mark"
    );
    assert_eq!(
        marked(Cause::Unverified, true),
        Some(hosts::DUTY_EXIT),
        "a lapse no turn read verified, behind the fence's mark"
    );
}

/// A store regression behind a lapse withdraws nothing anew: the authority keeps the lapse's cause, and the duties
/// name the exit for the store's error. No turn read that lapse verified, so the exit is none of the fence's,
/// whatever the volume record holds of the owner's attach.
#[test]
fn a_regression_behind_a_lapse_is_no_exit_of_the_fence() {
    use crate::failover::serving::{Cause, Event};
    use crate::host::{Exit, Rerun};
    let judged = driven(
        &six(),
        (&ALL, &[]),
        |_| {},
        |mut fleet| {
            let mut serving = fleet.live[2].take().expect("a live tenure");
            fleet.fleet.end_owner_entry(2);
            mark_ended_entry(&fleet.fleet, 2);
            let now = serving.turn * ROUND_US;
            for cause in [Cause::Unverified, Cause::Regression] {
                serving.owner.authority_event(Event::Withdraw(cause), now);
            }
            let withdrawal = serving.owner.authority_report().withdrawal;
            assert_eq!(withdrawal, Some(Cause::Unverified), "the first cause stays");
            assert!(!serving.owner.lapse_verified());
            serving.duty_exit = Some(Exit::Rerun(Rerun::Withdrawn));
            serving.exit_seen = Some(serving.records_seen());
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            hosts::unscripted_exit(&report).and_then(|verdict| verdict.rule())
        },
    );
    assert_eq!(judged, Some(hosts::DUTY_EXIT));
}

/// Writes the takeover fence's mark behind the ended entry of the owner of the shard at `at`, and returns the
/// volume record's store version.
fn mark_ended_entry(fleet: &Fleet<'_>, at: usize) -> u64 {
    use crate::failover::records::EventKind;
    rewrite_volume(fleet, at, |held, owner| {
        let (_, entry) = held.latest(owner).expect("the owner's ended entry");
        let era = entry.era;
        let mark = held.push(EventKind::Detach, owner, era);
        mark.expect("a number for the mark");
    })
}

fn rewrite_volume(
    fleet: &Fleet<'_>,
    at: usize,
    change: impl FnOnce(&mut VolumeRecord, Host),
) -> u64 {
    let record = fleet.cells[at].record_read();
    let key = Key::Volume(record.active);
    let item = fleet.store.0.borrow().current(&key).cloned();
    let item = item.expect("the shard's volume record");
    let mut held = VolumeRecord::decode(&item.value).expect("a volume record");
    change(&mut held, record.owner);
    let write = Write::Exact {
        expect: item.version,
        value: held.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)), "{committed:?}");
    volume_version(fleet, at)
}

fn volume_version(fleet: &Fleet<'_>, at: usize) -> u64 {
    let key = Key::Volume(fleet.cells[at].record_read().active);
    let store = fleet.store.0.borrow();
    let stored = store.current(&key).map(|item| item.version.get());
    stored.expect("the shard's volume record")
}

fn restarted(fleet: &mut Driven<'_, '_>, at: usize) {
    fleet.crash(at);
    let serving = fleet.live[at].as_ref().expect("a restarted tenure");
    assert!(serving.duties.is_some(), "the restarted tenure runs duties");
    assert_eq!(serving.owner.authority_report().state, State::Serving);
    let record = fleet.fleet.cells[at].record_read();
    assert!(record.attempts > 0);
    assert_eq!(record.reach, crate::failover::records::Reach::Shared);
}

#[test]
fn a_withdrawal_on_a_conflict_behind_the_fence_s_mark_is_an_exit_of_the_fence() {
    use crate::failover::serving::{Cause, Deposing};
    use crate::host::{Exit, Rerun};
    driven(
        &six(),
        (&ALL, &[2]),
        |_| {},
        |mut fleet| {
            restarted(&mut fleet, 2);
            let mut serving = fleet.live[2].take().expect("a live tenure");
            assert!(
                duties_opened(&mut serving, &mut actors::duties),
                "the duties' open"
            );
            fleet.fleet.end_owner_entry(2);
            let marked = mark_ended_entry(&fleet.fleet, 2);
            assert!(serving.detached(), "the device reads the fence's mark");
            let n = fleet.fleet.config.shape.objects + 1;
            let world = &mut fleet.fleet.cells[2].world;
            let published = filled(world, &mut serving, n, &mut actors::duties_alone);
            assert!(!published, "the fenced device completes no write");
            assert!(!serving.conflicted.is_empty(), "a command met the conflict");
            let exit = Exit::Rerun(Rerun::Withdrawn);
            assert_eq!(serving.duty_exit, Some(exit));
            let conflict = Some(Cause::Status(Deposing::Conflict));
            assert_eq!(serving.owner.authority_report().withdrawal, conflict);
            let fenced = serving.exit_seen.and_then(|(_, _, _, fenced, ..)| fenced);
            assert_eq!(fenced, Some(marked));
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            let (.., records) = report.duties.exits.last().expect("the exit's row");
            assert_eq!(records.withdrawal, conflict);
            assert_eq!(hosts::unscripted_exit(&report), None);
        },
    );
}

/// Writes the takeover of the shard at `at` by `successor` behind the record's own tenure: the next attempt under
/// the new owner, with no standby named.
fn take_over_record(fleet: &Fleet<'_>, at: usize, successor: Host) {
    let cell = &fleet.cells[at];
    let key = Key::Shard(cell.placement.shard);
    let stored = fleet.store.0.borrow().current(&key).cloned();
    let item = stored.expect("a stored shard record");
    let read = cell.decoded(&item);
    let taken = ShardRecord {
        owner: successor,
        attempts: read.attempts + 1,
        standby: None,
        ..read
    };
    let write = Write::Exact {
        expect: item.version,
        value: taken.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)), "{committed:?}");
}

/// The fence marks the owner's ended entry, another host's takeover commits, and a command of the old owner then
/// meets the conflict: the exit's turn samples a shard record that names the successor, and the exit is the
/// fence's. A judge that asks the sampled record to name the tenure itself fails the run for an unscripted exit.
#[test]
fn a_withdrawal_on_a_conflict_behind_the_successor_s_write_is_an_exit_of_the_fence() {
    use crate::failover::serving::{Cause, Deposing};
    use crate::host::{Exit, Rerun};
    driven(
        &six(),
        (&ALL, &[2]),
        |_| {},
        |mut fleet| {
            restarted(&mut fleet, 2);
            let mut serving = fleet.live[2].take().expect("a live tenure");
            assert!(
                duties_opened(&mut serving, &mut actors::duties),
                "the duties' open"
            );
            let own = fleet.fleet.cells[2].record_read();
            fleet.fleet.end_owner_entry(2);
            let marked = mark_ended_entry(&fleet.fleet, 2);
            let successor = fleet.fleet.cells[3].record_read().owner;
            assert_ne!(successor, own.owner);
            take_over_record(&fleet.fleet, 2, successor);
            assert!(serving.detached(), "the device reads the fence's mark");
            let n = fleet.fleet.config.shape.objects + 1;
            let world = &mut fleet.fleet.cells[2].world;
            let published = filled(world, &mut serving, n, &mut actors::duties_alone);
            assert!(!published, "the fenced device completes no write");
            assert!(!serving.conflicted.is_empty(), "a command met the conflict");
            let exit = Exit::Rerun(Rerun::Withdrawn);
            assert_eq!(serving.duty_exit, Some(exit));
            let conflict = Some(Cause::Status(Deposing::Conflict));
            assert_eq!(serving.owner.authority_report().withdrawal, conflict);
            let seen = serving.exit_seen.expect("the exit's sample");
            let later = (own.generation.get(), u64::from(own.attempts + 1) * 2);
            assert_eq!((seen.0, seen.3), (later, Some(marked)));
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            assert_eq!(hosts::unscripted_exit(&report), None);
        },
    );
}

#[test]
fn a_withdrawal_of_a_lapse_verified_behind_the_fence_s_end_is_an_exit_of_the_fence() {
    use crate::failover::identity::Exhid;
    use crate::failover::records::{AttachmentEvent, EventKind};
    use crate::failover::serving::Cause;
    use crate::failover::takeover::tests::{d_host, instance_of};
    use crate::host::{Exit, Rerun};
    driven(
        &six(),
        (&ALL, &[2]),
        |_| {},
        |mut fleet| {
            restarted(&mut fleet, 2);
            let mut serving = fleet.live[2].take().expect("a live tenure");
            {
                let mut faults = fleet.fleet.faults.store.borrow_mut();
                faults.set_now(1);
                faults.outage(Some(duty_actor(2)), 1, 2);
            }
            let mut standby = None;
            rewrite_volume(&fleet.fleet, 2, |held, owner| {
                let (_, entry) = held.latest(owner).expect("the owner's attach");
                let (era, host) = (entry.era, d_host());
                let seq = held.next;
                held.next += 1;
                held.events.push(AttachmentEvent {
                    seq,
                    kind: EventKind::Attach,
                    host,
                    era,
                    instance: Some(instance_of(host)),
                });
                let pair = Pair {
                    exhid: Exhid::new([0x5e; 16]).expect("a host ID"),
                    key: held.attach_key(host).expect("the attach derives a key"),
                };
                let enrolled = held.enroll(host, pair, &reconcile::bounds());
                let enrolled = enrolled.expect("the checked enrollment");
                *held = enrolled.expect("a pair the attach has not enrolled");
                standby = Some(pair);
            });
            let standby = standby.expect("the enrolled pair");
            let mut table = serving.registry.borrow_mut();
            table.entries.push(registrant(standby, 30, false));
            drop(table);
            let lapsed = |serving: &super::super::Serving<'_>| {
                let authority = serving.owner.authority_report();
                (authority.state, authority.withdrawal)
                    == (State::Withdrawn, Some(Cause::Unverified))
            };
            let mut rounds = 0;
            while !lapsed(&serving) {
                let authority = serving.owner.authority_report();
                assert!(
                    rounds < 8 * WINDOW / ROUND_US,
                    "the deferral lapses while the reads fail: {:?} {:?}",
                    authority.state,
                    authority.withdrawal
                );
                let exit = super::actors::duties(&mut serving);
                assert_eq!(exit, None, "round {rounds}: no exit ahead of the lapse");
                rounds += 1;
            }
            for round in 0..2 * DUTY_VIEW_US / ROUND_US {
                let exit = super::actors::duties(&mut serving);
                assert_eq!(exit, None, "round {round}: no exit while the reads fail");
            }
            fleet.fleet.end_owner_entry(2);
            let ended = volume_version(&fleet.fleet, 2);
            fleet.fleet.faults.store.borrow_mut().set_now(2);
            let mut rounds = 0;
            while serving.duty_exit.is_none() {
                assert!(rounds < 64, "a turn behind the outage names the exit");
                let _ = super::actors::duties(&mut serving);
                rounds += 1;
            }
            let exit = Exit::Rerun(Rerun::Withdrawn);
            assert_eq!(serving.duty_exit, Some(exit));
            let withdrawal = serving.owner.authority_report().withdrawal;
            assert_eq!(withdrawal, Some(Cause::Unverified));
            let fenced = serving.exit_seen.and_then(|(_, _, _, fenced, ..)| fenced);
            assert_eq!(fenced, Some(ended));
            // A turn whose duties named an exit of their own, as for a store error, is not read as the lapse's.
            serving.duties_named = true;
            let (.., lapse) = serving.records_seen();
            assert!(
                !lapse,
                "an exit the duties named in the turn that verified the lapse"
            );
            serving.duties_named = false;
            let _ = fleet.fleet.tear_down(2, serving);
            let report = fleet.fleet.report(&fleet.live, 0, Vec::new());
            let (.., records) = report.duties.exits.last().expect("the exit's row");
            assert_eq!(records.withdrawal, Some(Cause::Unverified));
            assert!(
                records.lapse_verified,
                "the exit's turn read the lapse verified"
            );
            assert_eq!(hosts::unscripted_exit(&report), None);
        },
    );
}

/// A tenure's serving duties are built as a deployed owner's are, under a capture policy, and the duties of a cell
/// of [`Fleet::plain`] hold none. s0 and s1 boot on the host-loss layout with s1 named plain. s0's duties report
/// their capture counts, as duties with a policy do, and s1's report none. s0's boot tenure loaded the seeded
/// checkpoint, so its policy's time ceiling is not reached: over four times the rounds an open takes, neither
/// tenure names another checkpoint than the seeded one, and neither reads its roll due. The report lists s1, shard
/// 2, as the one plain shard.
#[test]
fn a_default_tenure_holds_a_capture_policy_and_a_plain_cell_s_tenure_holds_none() {
    driven(
        &Config::host_loss(1),
        (&[0, 1], &[]),
        |fleet| fleet.plain = vec![1],
        |mut fleet| {
            let seeded: Vec<_> = (0..2)
                .map(|at| fleet.fleet.cells[at].world.checkpoint_named())
                .collect();
            for (at, seeded) in seeded.iter().enumerate() {
                let serving = fleet.live[at].as_mut().expect("a live tenure");
                assert!(
                    duties_opened(serving, &mut actors::duties),
                    "the duties' open"
                );
                for _ in 0..4 * OPEN_ROUNDS {
                    assert_eq!(actors::duties(serving), None);
                }
                let duties = serving.duties.as_ref().expect("the tenure's duties");
                let counts = duties.captures();
                let held = match at {
                    0 => Some(0),
                    _ => None,
                };
                assert_eq!(
                    (counts.refused, counts.abandoned),
                    (held, held),
                    "cell {at}"
                );
                assert!(!duties.roll_due(), "cell {at}");
                let named = fleet.fleet.cells[at].world.checkpoint_named();
                assert_eq!(named, *seeded, "cell {at} keeps the seeded checkpoint");
            }
            let report = fleet.judged();
            assert_eq!(report.duties.plain, [2]);
        },
    );
}

/// A published capture's `Captured` rows name the entries its checkpoint holds, whatever the tenure's resident set
/// is when the World observes the publication. s0's boot tenure runs its duties under a capture policy, with no
/// observation after its turns, until the shard record names a checkpoint the history holds no capture of. An
/// INVALIDATE's hold then removes object 1 from the resident set, and the observation that follows records the
/// checkpoint's members, object 1 among them, each under its first label on its own payload unit: no object has a
/// later label at the observation. Before the observation the history names two other checkpoints and reads the
/// record's cut as a successor's fence reads it, and the observation's rows carry the cut of that read, which is
/// neither the next cut after the captures the history holds nor the next after the checkpoints it has named.
#[test]
fn a_published_capture_records_its_checkpoints_entries_after_the_resident_set_changed() {
    use super::super::{CUT, Event, first, hold};
    use crate::oracle::Label;
    use crate::storage::warm_sim::row_unit;
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            let world = &mut fleet.fleet.cells[0].world;
            assert!(
                duties_opened(serving, &mut actors::duties),
                "the duties' open"
            );
            owe_publication(serving);
            for _ in 0..4 * OPEN_ROUNDS {
                if unobserved(world).is_some() {
                    break;
                }
                assert_eq!(actors::duties(serving), None);
            }
            let named = unobserved(world).expect("the duties published a checkpoint");
            // The members before the hold, read from the tenure's slots and not through the checkpoint's decode.
            let members: Vec<(u8, (u32, u32))> = (serving.resident().into_iter().enumerate())
                .map(|(index, (fingerprint, unit))| {
                    let n = world.resident_object(serving, fingerprint).n;
                    (n, (row_unit(named, index), unit as u32))
                })
                .collect();
            let mut objects: Vec<u8> = members.iter().map(|&(n, _)| n).collect();
            objects.sort_unstable();
            assert_eq!(objects, [1, 2, 3, 4, 5, 6, 7, 8], "the seeded objects");
            assert_eq!(hold(serving, 1), Ok(true), "the hold removed object 1");
            for ahead in 1..=2 {
                let other = crate::failover::records::NamedCheckpoint {
                    capture: named.capture.wrapping_add(ahead),
                    ..named
                };
                assert_ne!(world.cut_of(other), CUT, "another checkpoint's cut");
            }
            let cut = world.cut_named().expect("the record names a checkpoint");
            let before = world.events.len();
            note_capture(world, serving);
            assert_eq!(
                world.cut_named(),
                Some(cut),
                "the observation keeps the cut"
            );
            assert_ne!(cut, CUT, "the published checkpoint has a cut of its own");
            let captured: Vec<(u8, Label, (u32, u32))> = (world.events[before..].iter())
                .filter_map(|event| match event {
                    Event::Captured {
                        n,
                        label,
                        units,
                        cut: of,
                        ..
                    } if *of == cut => Some((*n, *label, *units)),
                    _ => None,
                })
                .collect();
            let labelled: Vec<(u8, Label, (u32, u32))> = (members.iter())
                .map(|&(n, units)| (n, first(n), units))
                .collect();
            assert_eq!(captured, labelled, "checkpoint {named:?}");
        },
    );
}

/// A run whose capture lands behind its Publish fails the checkpoint rule. s0's boot tenure runs its duties under a
/// capture policy, with no observation after its turns, until the shard record names a checkpoint the history
/// holds no capture of. In the first run the observation follows at once: the capture's last unit landed in a turn
/// ahead of the one that committed the Publish, the report holds its landing below the store version of the
/// version that names the checkpoint, and the rule passes. In the second run the device's media loses the slot's
/// last unit behind the Publish and takes it again one duties turn on, before the observation, which then finds
/// the checkpoint whole: the unit landed with the record at the Publish's version or past it, so the history
/// holds no capture that stands ahead of the Publish and the rule fails the shard.
#[test]
fn a_capture_whose_last_unit_lands_behind_its_publish_fails_the_checkpoint_rule() {
    use crate::failover::records::FIRST_SLOT_UNIT;
    let rule = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(hosts::CHECKPOINT, rule);
    let run = |late: bool| {
        driven(
            &Config::host_loss(1),
            (&[0], &[]),
            |fleet| fleet.capturing = vec![0],
            |mut fleet| {
                let serving = fleet.live[0].as_mut().expect("a live tenure");
                let world = &mut fleet.fleet.cells[0].world;
                publish_unobserved(world, serving);
                let named = unobserved(world).expect("the duties published a checkpoint");
                if late {
                    let slot = named.slot * crate::storage::warm_sim::layout().slot_units;
                    let last = FIRST_SLOT_UNIT as u32 + slot + named.units - 1;
                    world.flip(last);
                    assert_eq!(actors::duties(serving), None);
                    world.flip(last);
                }
                note_capture(world, serving);
                let report = fleet.judged();
                let versions = &report.evidence.histories[0].1;
                let first = versions
                    .iter()
                    .position(|version| version.checkpoint == Some(named));
                let published = first.map(|first| report.evidence.shard_versions[0].1[first]);
                let row = report.evidence.captures[0].iter();
                let row = row.into_iter().find(|(of, ..)| *of == named);
                let landed = row.and_then(|&(.., landed)| landed);
                (hosts::checkpoint_outcome(&report), landed, published)
            },
        )
    };
    let (verdict, landed, published) = run(false);
    assert!(landed.is_some() && landed < published, "{landed:?}");
    assert_eq!(verdict, None);
    let (verdict, landed, published) = run(true);
    assert!(published.is_some() && landed >= published, "{landed:?}");
    assert_eq!(verdict, Some(Verdict::Fail(rule, "shard 1".into())));
}

/// A sample gives its version to the checkpoint slots whose bytes changed since the sample before it, and to no
/// other: a slot whose bytes stand keeps the version of its last change, and a slot no sample found changed reads
/// zero.
#[test]
fn a_sample_lands_the_slots_whose_bytes_changed_and_no_other() {
    use super::super::Landed;
    let media = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
    let mut landed = Landed::over(&media);
    let slots = Landed::slots();
    let slot = slots.len() / landed.at.len();
    landed.sample(3);
    assert_eq!(landed.at, [0, 0, 0], "no byte changed");
    media.borrow_mut()[slots.start + slot] ^= 1;
    landed.sample(5);
    assert_eq!(landed.at, [0, 5, 0], "the second slot's first byte");
    landed.sample(7);
    assert_eq!(landed.at, [0, 5, 0], "no byte changed since");
    media.borrow_mut()[slots.start] ^= 1;
    media.borrow_mut()[slots.end - 1] ^= 1;
    media.borrow_mut()[slots.end] ^= 1;
    landed.sample(9);
    assert_eq!(
        landed.at,
        [9, 5, 9],
        "the first slot's first byte and the third's last"
    );
    media.borrow_mut()[slots.start - 1] ^= 1;
    landed.sample(11);
    assert_eq!(landed.at, [9, 5, 9], "bytes beside the slots");
}

/// The checkpoint the shard record names when `world` holds no capture of it: a Publish the World has yet to
/// observe. A checkpoint has its cut from its first naming, so the cut does not tell an observed capture from an
/// unobserved one.
fn unobserved(world: &super::super::World) -> Option<crate::failover::records::NamedCheckpoint> {
    let named = world.checkpoint_named();
    named.filter(|named| world.cuts.iter().all(|(of, _)| of != named))
}

fn owe_publication(serving: &mut super::super::Serving<'_>) {
    let duties = serving.duties.as_mut().expect("the tenure's duties");
    duties.owe_publication();
}

/// Turns `serving`'s duties, with no observation after a turn, until the shard record names a checkpoint `world`
/// holds no capture of: a Publish the World has yet to observe.
fn publish_unobserved(world: &super::super::World, serving: &mut super::super::Serving<'_>) {
    assert!(
        duties_opened(serving, &mut actors::duties),
        "the duties' open"
    );
    owe_publication(serving);
    for _ in 0..4 * OPEN_ROUNDS {
        if unobserved(world).is_some() {
            return;
        }
        assert_eq!(actors::duties(serving), None);
    }
    panic!("the duties published no checkpoint");
}

/// `Fleet::acknowledge` leaves no Publish of its tenure unobserved, whatever its hold returned. s0's boot tenure
/// runs its duties under a capture policy, with no observation after its turns, until the shard record names a
/// checkpoint the history holds no capture of. The tenure then runs the workload's step with an INVALIDATE of an
/// object it never held: the FILL publishes, the hold removes no entry, and no acknowledgement turn runs. When the
/// step returns, the history holds the capture of the record's checkpoint under a cut of its own, so a successor
/// that loads it activates a cut whose capture is recorded.
#[test]
fn a_workload_step_whose_hold_removes_no_entry_still_records_a_published_capture() {
    use super::super::CUT;
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            publish_unobserved(&fleet.fleet.cells[0].world, serving);
            let fill = fleet.fleet.config.shape.objects + 1;
            let absent = fill + 1;
            let acknowledged = fleet.fleet.acknowledge(&mut fleet.live, 0, (fill, absent));
            assert!(!acknowledged, "an INVALIDATE of an object never held");
            let cell = &fleet.fleet.cells[0];
            let published = (cell.world.objects.iter()).any(|object| object.n == fill);
            assert!(published, "the FILL published");
            assert!(
                cell.invalidated.is_empty() && cell.unsettled.is_empty(),
                "the hold removed no entry, so no acknowledgement turn ran"
            );
            let world = &cell.world;
            let cut = world.cut_named().expect("the record names a checkpoint");
            assert_eq!(
                unobserved(world),
                None,
                "the step observed the published checkpoint"
            );
            assert_ne!(cut, CUT, "the published checkpoint has a cut of its own");
        },
    );
}

/// s0's boot tenure under a capture policy, deposed after a Publish the World has not observed. Its duties run with
/// no observation after their turns until the shard record names a checkpoint the history holds no capture of. The
/// record then gains a later attempt, which the duties' next view of it reads as a later tenure, and the duties
/// take `turns` more turns, or with `None` as many as name their exit, again unobserved. `then` takes the cell's
/// World and the tenure as those turns left them. Returns the turns taken after the later attempt.
fn deposed_after_an_unobserved_publish(
    turns: Option<u32>,
    then: impl FnOnce(&mut super::super::World, &mut super::super::Serving<'_>),
) -> u32 {
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            publish_unobserved(&fleet.fleet.cells[0].world, serving);
            fleet.record_later_attempt(0);
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            let world = &mut fleet.fleet.cells[0].world;
            let mut taken = 0;
            while turns.map_or(serving.duty_exit.is_none(), |turns| taken < turns) {
                assert!(taken < 4 * OPEN_ROUNDS, "the duties named no exit");
                let _ = actors::duties(serving);
                taken += 1;
            }
            assert!(unobserved(world).is_some(), "no turn was observed");
            then(world, serving);
            taken
        },
    )
}

/// The acknowledgement loop observes a published capture when the tenure's duties named their exit before the loop
/// started. The loop takes no turn and acknowledges nothing, and the history holds the capture of the record's
/// checkpoint, under a cut of its own, when it returns.
#[test]
fn an_acknowledgement_loop_entered_after_an_exit_still_records_a_published_capture() {
    use super::super::CUT;
    use crate::host::Exit;
    deposed_after_an_unobserved_publish(None, |world, serving| {
        assert_eq!(serving.duty_exit, Some(Exit::Deposed));
        let round = serving.turn;
        assert!(!duties_acknowledged(
            world,
            serving,
            1,
            &mut actors::duties_alone
        ));
        assert_eq!(serving.turn, round, "an ended tenure takes no turn");
        let cut = world.cut_named().expect("the record names a checkpoint");
        assert_eq!(
            unobserved(world),
            None,
            "the loop observed the published checkpoint"
        );
        assert_ne!(cut, CUT, "the published checkpoint has a cut of its own");
    });
}

/// The acknowledgement loop observes a published capture in the round whose turn names the exit. The fleet is a
/// function of its configuration, so a second tenure driven one turn short of the first one's exit names that exit
/// in the loop's first turn. The loop acknowledges nothing, and the history holds the capture of the record's
/// checkpoint, under a cut of its own, when it returns.
#[test]
fn an_acknowledgement_turn_that_names_an_exit_still_records_a_published_capture() {
    use super::super::CUT;
    use crate::host::Exit;
    let exit = deposed_after_an_unobserved_publish(None, |_, serving| {
        assert_eq!(serving.duty_exit, Some(Exit::Deposed));
    });
    assert!(exit > 0, "the later attempt ended the duties");
    deposed_after_an_unobserved_publish(Some(exit - 1), |world, serving| {
        assert_eq!(serving.duty_exit, None, "one turn short of the exit");
        let round = serving.turn;
        assert!(!duties_acknowledged(
            world,
            serving,
            1,
            &mut actors::duties_alone
        ));
        assert_eq!(serving.duty_exit, Some(Exit::Deposed));
        assert_eq!(serving.turn, round + 1, "the loop's first turn ended it");
        let cut = world.cut_named().expect("the record names a checkpoint");
        assert_eq!(
            unobserved(world),
            None,
            "the loop observed the published checkpoint"
        );
        assert_ne!(cut, CUT, "the published checkpoint has a cut of its own");
    });
}

/// A takeover from a checkpoint the duties published after the workload's FILL sweeps the filled object. On the
/// host-loss layout s0's duties run under a capture policy, and H0 is lost at the first round that finds a capture
/// of the filled object in s0's World: a pass that walked after the FILL has published. H3's takeover activates
/// that checkpoint's cut and restores its members, the seven seeded objects outside the INVALIDATE and the filled
/// one. Its sweep counts those eight eligible and receives all of them, the history oracle's account of the
/// activation holds the same eight, and the run's retention passes.
#[test]
fn a_takeover_from_a_checkpoint_published_after_the_fill_sweeps_the_filled_object() {
    use super::super::Event;
    use super::faults::{Action, Episode, Faults, Trigger};
    const CAPTURING: usize = 0;
    const H3: u64 = 1004;
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.capturing = vec![CAPTURING];
    let lost = Episode {
        trigger: Trigger::When(|fleet| {
            let fill = fleet.config.shape.objects + 1;
            let captured = |event: &Event| matches!(event, Event::Captured { n, .. } if *n == fill);
            fleet.cells[CAPTURING].world.events.iter().any(captured)
        }),
        scope: vec![0],
        action: Action::Crash,
        heal: None,
    };
    fleet.faults = Faults::new(vec![lost], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _agent = super::AgentPlant::set(&config);
    let _inline = Inline::set();
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let recoveries = &report.shards[CAPTURING].recoveries;
    let (boot, last) = (recoveries[0], recoveries.last().expect("a takeover"));
    let (_, versions) = &report.evidence.histories[CAPTURING];
    let h3 = Host::new(H3).unwrap();
    let taken = versions.iter().find(|version| version.owner == h3);
    let named = taken.expect("H3's takeover").checkpoint;
    let session = named.expect("a named checkpoint").session;
    assert_eq!(
        tenure_of(session),
        boot.tenure,
        "H3 took over a checkpoint of the boot tenure"
    );
    assert_eq!(
        (last.host, last.sweep),
        (h3, Some((8, 8))),
        "the sweep counts the filled object: {}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
}

#[test]
fn a_restart_sweeps_an_object_filled_at_a_later_version_behind_its_invalidate() {
    use super::super::{Event, readmitted};
    const AT: usize = 0;
    const LATER: crate::oracle::Label = crate::oracle::Label(101);
    let config = Config::fallback(1, hosts::Fallback::Intact);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.capturing = vec![AT];
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        let recaptured = |fleet: &Fleet<'_>| {
            fleet.cells[AT].world.events.iter().any(|event| {
                matches!(
                    event,
                    Event::Captured {
                        n: BOOT_INVALIDATE,
                        label: LATER,
                        version: 1,
                        ..
                    }
                )
            })
        };
        assert!(fleet.cells[AT].invalidated.contains(&BOOT_INVALIDATE));
        let serving = live[AT].as_mut().expect("the boot tenure");
        let world = &mut fleet.cells[AT].world;
        assert!(readmitted::fill_as(
            world,
            serving,
            BOOT_INVALIDATE,
            1,
            LATER
        ));
        let mut rounds = 0;
        while !recaptured(fleet) {
            assert!(rounds < 2_000, "no capture of the later version");
            fleet.turn(live);
            rounds += 1;
        }
        let serving = live[AT].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    let shard = &report.shards[AT];
    let sweeps: Vec<_> = shard.recoveries.iter().map(|r| r.sweep).collect();
    assert_eq!(
        (sweeps, report.hosts.stale_hits, shard.judged),
        (vec![Some((8, 8)), Some((9, 9))], 0, Judged::Passed),
        "{}",
        report.summary()
    );
}

/// The objects cut `cut`'s `Captured` rows name in `world`, in ascending order.
fn rows_of(world: &super::super::World, cut: crate::oracle::CutId) -> Vec<u8> {
    use super::super::Event;
    let rows = world.events.iter().filter_map(|event| match event {
        Event::Captured { n, cut: of, .. } if *of == cut => Some(*n),
        _ => None,
    });
    let mut rows: Vec<u8> = rows.collect();
    rows.sort_unstable();
    rows
}

/// What a shard's World holds, read from its events: the tenure of its last activation and the cut that activation
/// named, the objects that cut's `Captured` rows name, the objects the seeded cut's rows name, and every object the
/// history knows, each list in ascending order.
pub(super) struct Loaded {
    tenure: Tenure,
    cut: Option<crate::oracle::CutId>,
    rows: Vec<u8>,
    seeded: Vec<u8>,
    known: Vec<u8>,
}

impl Loaded {
    fn of(world: &super::super::World) -> Self {
        use super::super::{CUT, Event};
        let activated = world.events.iter().rev().find_map(|event| match event {
            Event::Activate { tenure, cut } => Some((*tenure, *cut)),
            _ => None,
        });
        let (tenure, cut) = activated.expect("an activation");
        let mut known: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
        known.sort_unstable();
        Self {
            tenure,
            cut,
            rows: cut.map(|cut| rows_of(world, cut)).unwrap_or_default(),
            seeded: rows_of(world, CUT),
            known,
        }
    }
}

/// The host-loss layout with s0's duties under a capture policy and `prepare`'s further INVALIDATEs in s0's boot
/// workload ([`Fleet::also_invalidated`]). H0 is lost at the first round that finds every INVALIDATE of that
/// workload acknowledged and the shard record naming a checkpoint, other than the seeded one, whose recorded
/// capture holds none of the invalidated objects: a pass that walked after the INVALIDATEs has published. When
/// the host loop ends, `then` takes s0's World before the report judges it. Returns the report and what `then`
/// returned.
fn lost_after_a_capture_of_the_invalidated_set<R>(
    prepare: impl FnOnce(&mut Fleet<'_>),
    then: impl FnOnce(&mut super::super::World) -> R,
) -> (Report, R) {
    use super::super::{CUT, Event};
    use super::faults::{Action, Episode, Faults, Trigger};
    const CAPTURING: usize = 0;
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.capturing = vec![CAPTURING];
    prepare(&mut fleet);
    let lost = Episode {
        trigger: Trigger::When(|fleet| {
            let cell = &fleet.cells[CAPTURING];
            let world = &cell.world;
            let gone = |n: &u8| *n == BOOT_INVALIDATE || fleet.also_invalidated.contains(n);
            let recorded = (world.checkpoint_named())
                .and_then(|named| world.cuts.iter().find(|(of, _)| *of == named))
                .map(|&(_, cut)| cut);
            let holds = |cut| {
                let row = |event: &Event| matches!(event, Event::Captured { n, cut: of, .. } if *of == cut && gone(n));
                world.events.iter().any(row)
            };
            cell.invalidated.contains(&BOOT_INVALIDATE)
                && (fleet.also_invalidated.iter()).all(|n| cell.invalidated.contains(n))
                && recorded.is_some_and(|cut| cut != CUT && !holds(cut))
        }),
        scope: vec![0],
        action: Action::Crash,
        heal: None,
    };
    fleet.faults = Faults::new(vec![lost], fleet.topology.members.len());
    fleet.alarms.scripted = true;
    let _agent = super::AgentPlant::set(&config);
    let _inline = Inline::set();
    let mut read = None;
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        read = Some(then(&mut fleet.cells[CAPTURING].world));
        Ok(())
    });
    let report = played.expect("a run inside the limits");
    (report, read.expect("the host loop ended"))
}

/// The objects of the group the history oracle judges s0's first checkpoint object in, read from the seeded World:
/// the objects stand in the seeded checkpoint's entry order, and each group holds `MAX_KEYS` of them.
fn boot_group(fleet: &Fleet<'_>) -> Vec<u8> {
    let objects = &fleet.cells[0].world.objects;
    let numbers: Vec<u8> = objects.iter().map(|object| object.n).collect();
    let mut groups = numbers.chunks(crate::oracle::MAX_KEYS);
    let group = groups.find(|group| group.contains(&BOOT_INVALIDATE));
    group
        .expect("the group of the first checkpoint object")
        .to_vec()
}

/// F3 over a takeover from a published cut that holds no key of one group the oracle judges. s0's boot tenure
/// acknowledges an INVALIDATE of both objects of one group, the workload's own and the other object of its group,
/// and a capture pass that walked after them publishes; H0 is then lost and H3 takes s0 over from that checkpoint.
/// The premise is read from the World's events: the cut H3 activated is not the seeded one and holds a `Captured`
/// row of every object the history knows but the two of the group, each of which the seeded cut captured. The
/// retained cut is the cut the store named (`RootNamedByStore`), so the group's history, which holds the
/// activation, the cut's record and no entry of the cut, judges the activation against that cut and not as a cold
/// start: H3's sweep counts and receives the seven other objects, the workload's FILL among them, and the run's
/// retention passes.
#[test]
fn a_takeover_from_a_published_cut_that_holds_no_key_of_a_group_passes_retention() {
    const H3: u64 = 1004;
    let mut group = Vec::new();
    let (report, loaded) = lost_after_a_capture_of_the_invalidated_set(
        |fleet| {
            group = boot_group(fleet);
            let other = |n: &u8| *n != BOOT_INVALIDATE;
            fleet.also_invalidated = group.iter().copied().filter(other).collect();
        },
        |world| Loaded::of(world),
    );
    let shard = &report.shards[0];
    let last = shard.recoveries.last().expect("a takeover");
    assert_eq!(last.tenure, loaded.tenure, "the last activation is H3's");
    assert_eq!(group.len(), crate::oracle::MAX_KEYS, "a whole group");
    assert!(
        group.iter().all(|n| loaded.seeded.contains(n)),
        "the seeded cut captured both objects of {group:?}"
    );
    let published = loaded.cut.filter(|cut| *cut != super::super::CUT);
    assert!(published.is_some(), "a published cut: {:?}", loaded.cut);
    let outside: Vec<u8> = (loaded.known.iter().copied())
        .filter(|n| !group.contains(n))
        .collect();
    assert_eq!(
        loaded.rows, outside,
        "the loaded cut holds every object but those of {group:?}"
    );
    assert_eq!(shard.invalidated, group.iter().copied().collect());
    assert_eq!(
        (last.host, last.sweep),
        (Host::new(H3).unwrap(), Some((7, 7))),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
}

fn invalidate_every_object(fleet: &mut Fleet<'_>) {
    let fill = fleet.config.shape.objects + 1;
    fleet.also_invalidated = (1..=fill).filter(|n| *n != BOOT_INVALIDATE).collect();
}

/// The taker loads a published checkpoint that contains no entry.
pub(super) fn taken_over_from_no_entry() -> &'static (Report, Loaded) {
    static RUN: std::sync::OnceLock<(Report, Loaded)> = std::sync::OnceLock::new();
    refuse_armed_controls();
    RUN.get_or_init(|| {
        lost_after_a_capture_of_the_invalidated_set(invalidate_every_object, |world| {
            Loaded::of(world)
        })
    })
}

/// F3 over a takeover from a published checkpoint of no entry. s0's boot tenure acknowledges an INVALIDATE of every
/// object it holds, the eight seeded ones and its workload's FILL, and a capture pass that walked after them
/// publishes; H0 is then lost and H3 takes s0 over from that checkpoint. The premise is read from the World's
/// events: the cut H3 activated is not the seeded one and holds no `Captured` row, and the seeded cut captured
/// the eight seeded objects. The recovery is warm: H3's activation names that cut, which a cold attach does not.
/// A capture pass publishes whatever its walk found, so a cut of no entry is the cut the store named
/// (`RootNamedByStore`) and no cold start: H3's sweep counts no object eligible, and the run's retention passes.
#[test]
fn a_takeover_from_a_published_checkpoint_of_no_entry_passes_retention() {
    const H3: u64 = 1004;
    let (report, loaded) = taken_over_from_no_entry();
    let shard = &report.shards[0];
    let last = shard.recoveries.last().expect("a takeover");
    assert_eq!(last.tenure, loaded.tenure, "the last activation is H3's");
    let seeded: Vec<u8> = (1..=report.config.shape.objects).collect();
    let fill = report.config.shape.objects + 1;
    assert_eq!(loaded.seeded, seeded, "the seeded cut's entries");
    let published = loaded.cut.filter(|cut| *cut != super::super::CUT);
    assert!(published.is_some(), "a published cut: {:?}", loaded.cut);
    assert!(
        loaded.rows.is_empty(),
        "the loaded cut holds no entry: {:?}",
        loaded.rows
    );
    assert_eq!(shard.invalidated, (1..=fill).collect());
    assert_eq!(
        (last.host, last.sweep),
        (Host::new(H3).unwrap(), Some((0, 0))),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
}

/// The control "the published cut's record removed", over both takeovers above: the one from a published cut that
/// holds no key of a group and the one from a published checkpoint of no entry. Each run reaches its takeover as its
/// case does. When the host loop ends, the cut record of the cut H3 activated is taken out of s0's events, so the
/// report judges an activation of a cut the history does not record after the seeded captures, and retention fails
/// "host loss activated a cut no capture recorded" at shard 1.
#[test]
fn control_a_takeover_from_a_published_cut_the_history_does_not_record_fails_retention() {
    use super::super::{CUT, Event};
    let unrecorded = "host loss activated a cut no capture recorded";
    let a_group: fn(&mut Fleet<'_>) = |fleet| {
        let other = |n: &u8| *n != BOOT_INVALIDATE;
        fleet.also_invalidated = boot_group(fleet).into_iter().filter(other).collect();
    };
    for (case, prepare) in [
        ("a group", a_group),
        ("every object", invalidate_every_object),
    ] {
        let (report, records) = lost_after_a_capture_of_the_invalidated_set(prepare, |world| {
            let activated = Loaded::of(world).cut.filter(|cut| *cut != CUT);
            let before = world.events.len();
            (world.events)
                .retain(|event| !matches!(event, Event::Cut { cut } if Some(*cut) == activated));
            before - world.events.len()
        });
        assert_eq!(records, 1, "{case}: the activated cut's one record");
        assert_eq!(
            report.verdicts.retained,
            Verdict::Fail(unrecorded, "shard 1".into()),
            "{case}: {}",
            report.summary()
        );
    }
}

/// A capture counts for the tenure whose activation named its cut, and for no other tenure of the cell. s0's boot
/// tenure activates the seeded cut, which holds no capture of the workload's FILL. Its duties, under a capture
/// policy, publish a checkpoint that a pass walked after the FILL, and s0's owner then crashes and restarts from
/// that checkpoint. The restart's tenure counts the filled object, and its sweep receives eight of eight; the boot
/// tenure, whose cut the same World still holds, does not count it.
#[test]
fn a_capture_counts_for_the_tenure_whose_activation_named_its_cut() {
    use super::super::Event;
    driven(
        &Config::host_loss(1),
        (&[0], &[0]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let fill = fleet.fleet.config.shape.objects + 1;
            let acknowledged = fleet.fleet.acknowledge(&mut fleet.live, 0, (fill, 1));
            assert!(acknowledged, "the FILL and the INVALIDATE");
            let captured = |fleet: &Fleet<'_>| {
                let row = |event: &Event| matches!(event, Event::Captured { n, .. } if *n == fill);
                fleet.cells[0].world.events.iter().any(row)
            };
            for _ in 0..64 * OPEN_ROUNDS {
                if captured(&fleet.fleet) {
                    break;
                }
                fleet.turns(1);
            }
            assert!(captured(&fleet.fleet), "a pass after the FILL published");
            fleet.crash(0);
            let cell = &fleet.fleet.cells[0];
            let (boot, again) = (cell.recoveries[0], cell.recoveries[1]);
            assert_ne!(boot.tenure, again.tenure);
            assert!(cell.activated_capture(again.tenure, fill));
            assert_eq!(again.sweep, Some((8, 8)), "the restart's sweep");
            assert!(
                !cell.activated_capture(boot.tenure, fill),
                "the boot tenure activated the seeded cut"
            );
        },
    );
}

/// Turns the fleet until s0's shard record names a checkpoint whose capture s0's World recorded as one of its
/// cuts from index `from` on and whose `Captured` rows name exactly `rows`. Returns that cut.
fn turned_until_a_cut_of(
    fleet: &mut Driven<'_, '_>,
    from: usize,
    rows: &[u8],
) -> crate::oracle::CutId {
    let published = |fleet: &Fleet<'_>| {
        let world = &fleet.cells[0].world;
        let named = world.checkpoint_named()?;
        let at = world.cuts.iter().position(|(of, _)| *of == named)?;
        let cut = (at >= from).then(|| world.cuts[at].1)?;
        (rows_of(world, cut) == rows).then_some(cut)
    };
    for _ in 0..64 * OPEN_ROUNDS {
        if published(&fleet.fleet).is_some() {
            break;
        }
        fleet.turns(1);
    }
    published(&fleet.fleet)
        .unwrap_or_else(|| panic!("no pass published a cut of {rows:?} from index {from}"))
}

/// How the third tenure of [`three_tenures`] recovers.
#[derive(Debug, Clone, Copy)]
enum Third {
    /// By the fleet's own crash and recovery ([`Fleet::recover`]).
    Recovered,
    /// By the steps of [`Fleet::recover`], taken one by one.
    Stepped,
    /// By those steps, with the second tenure's FILL leaving the third tenure's index between its load and its
    /// sweep.
    Short,
}

/// s0 of the host-loss layout boots alone, with every tenure's first capture pass due at its open, and runs three
/// tenures. The boot tenure publishes a FILL of object 9 and acknowledges an INVALIDATE of object 1, and is crashed
/// once the shard record names a cut of the seven seeded objects left and object 9. The second tenure does the same
/// with objects 10 and 2. The third tenure recovers as `third` says from the second one's cut, which holds the six
/// seeded objects left and the FILLs of both tenures. Returns the run's report.
///
/// # Panics
///
/// Where a premise of the history fails, by its name: a FILL or an INVALIDATE that was not acknowledged, a cut that no
/// pass published, a tenure that did not rise, or a third tenure on another cut.
fn three_tenures(third: Third) -> Report {
    driven(
        &Config::host_loss(1),
        (&[0], &[0, 0]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let captured_by = |fleet: &mut Driven<'_, '_>, step: (u8, u8), rows: &[u8]| {
                let from = fleet.fleet.cells[0].world.cuts.len();
                let acknowledged = fleet.fleet.acknowledge(&mut fleet.live, 0, step);
                assert!(
                    acknowledged,
                    "premise: the FILL and the INVALIDATE of {step:?}"
                );
                turned_until_a_cut_of(fleet, from, rows)
            };
            captured_by(&mut fleet, (9, 1), &[2, 3, 4, 5, 6, 7, 8, 9]);
            fleet.crash(0);
            assert!(fleet.live[0].is_some(), "premise: the second tenure rose");
            let held = [3, 4, 5, 6, 7, 8, 9, 10];
            let cut = captured_by(&mut fleet, (10, 2), &held);
            match third {
                Third::Recovered => fleet.crash(0),
                Third::Stepped => fleet.crash_by_steps(|_| {}),
                Third::Short => fleet.crash_by_steps(|serving| {
                    let dropped = drop_from_ram(serving, 10, &mut actors::duties);
                    assert!(dropped, "premise: object 10 left the index");
                }),
            }
            let cell = &fleet.fleet.cells[0];
            let last = cell.recoveries.last().expect("premise: a third recovery");
            let loaded = Loaded::of(&cell.world);
            assert_eq!(
                (cell.recoveries.len(), loaded.tenure, loaded.cut),
                (3, last.tenure, Some(cut)),
                "premise: the third tenure rose on the cut of the second one's FILL"
            );
            assert_eq!(loaded.rows, held);
            fleet.judged()
        },
    )
}

/// A recovery's sweep counts every object that the cut its activation names captured, whichever tenure filled it. In
/// [`three_tenures`] each tenure's cut holds eight objects that no acknowledged INVALIDATE removed: the boot tenure's
/// the eight seeded ones, the second one's seven of them and the first FILL, the third one's six and both FILLs. Each
/// sweep counts and receives its eight, and the shard passes. The recovery taken by hand gives the same, so its steps
/// are the fleet's own.
#[test]
fn a_recovery_s_sweep_counts_every_object_its_activated_cut_captured() {
    for third in [Third::Recovered, Third::Stepped] {
        let report = three_tenures(third);
        let shard = &report.shards[0];
        let sweeps: Vec<_> = shard.recoveries.iter().map(|r| r.sweep).collect();
        assert_eq!(
            (sweeps, &shard.unserved, shard.judged),
            (vec![Some((8, 8)); 3], &vec![], Judged::Passed),
            "{third:?}: {}",
            report.summary()
        );
    }
}

/// The control: the third tenure of [`three_tenures`] loses the second tenure's FILL between its load and its sweep.
/// The sweep counts the object and does not receive it, so the retained-set verdict fails by the sweep's own rule.
#[test]
fn control_a_later_tenures_captured_fill_that_is_not_served_fails_the_sweep_s_count() {
    let report = three_tenures(Third::Short);
    let shard = &report.shards[0];
    let last = shard.recoveries.last().expect("a third recovery");
    assert_eq!(
        (last.sweep, &shard.unserved),
        (Some((8, 7)), &vec![(last.tenure, 10)]),
        "{}",
        report.summary()
    );
    assert_ne!(shard.judged, Judged::Passed);
    assert_eq!(
        report.verdicts.retained,
        Verdict::Fail(oracles::UNSERVED, "shard 1 served 7 of 8".into())
    );
}

/// F3 over a restart from a published cut that leaves out both objects of one group while the history holds them
/// live. Every shard boots, s0 last, and s0's boot tenure runs its duties under a capture policy. The tenure
/// publishes two FILLs, which the history oracle judges in one group of their own, and the duties turn until the
/// shard record names a checkpoint whose recorded capture holds both. Both objects then leave the tenure's index
/// with no INVALIDATE, so the history holds no row of their removal, and the duties turn until the shard record
/// names a later checkpoint whose recorded capture holds neither: a pass that walked after the removals has
/// published. s0's owner crashes and restarts from that checkpoint. The premise is read from the World's events:
/// the two objects are one whole group, no INVALIDATE of either is recorded, an earlier cut holds a `Captured` row
/// of both, and the cut the restart activated holds a row of each seeded object and of neither FILL. The
/// restart's sweep counts the eight seeded objects eligible and receives them, and the history oracle passes the
/// rows: the group's history holds the cut's record, so it judges the restart against a retained set of no
/// entry. A cut that leaves out an entry the history holds live is no retained cut of that history, so the run's
/// retention fails at shard 1 by the rule of a published cut and its walk ([`oracles::OFF_WALK`]): the World
/// observed the earlier cut one look or more after the FILLs, so the later cut's pass walked the tenure's index
/// when the history held both objects in it.
#[test]
fn a_restart_from_a_published_cut_that_leaves_out_a_live_group_fails_retention() {
    use super::super::{CUT, Event};
    use crate::oracle::MAX_KEYS;
    let (report, group) = driven(
        &Config::host_loss(1),
        (&[1, 2, 3, 4, 5, 0], &[0]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let seeded: Vec<u8> = (1..=fleet.fleet.config.shape.objects).collect();
            let group = [seeded.len() as u8 + 1, seeded.len() as u8 + 2];
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            let world = &mut fleet.fleet.cells[0].world;
            assert!(
                duties_opened(serving, &mut actors::duties),
                "the duties' open"
            );
            for n in group {
                assert!(
                    filled(world, serving, n, &mut actors::duties_alone),
                    "the FILL of object {n} published"
                );
            }
            let numbers: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
            let judged = numbers
                .chunks(MAX_KEYS)
                .find(|judged| judged.contains(&group[0]));
            assert_eq!(judged, Some(&group[..]), "the FILLs are one whole group");
            let every: Vec<u8> = seeded.iter().copied().chain(group).collect();
            let earlier = turned_until_a_cut_of(&mut fleet, 1, &every);
            let recorded = fleet.fleet.cells[0].world.cuts.len();
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            for n in group {
                assert!(
                    drop_from_ram(serving, n, &mut actors::duties),
                    "object {n} left the index"
                );
            }
            let cut = turned_until_a_cut_of(&mut fleet, recorded, &seeded);
            assert!(cut != earlier && cut != CUT, "a later published cut");
            fleet.crash(0);
            let cell = &fleet.fleet.cells[0];
            let again = cell.recoveries[1];
            let loaded = Loaded::of(&cell.world);
            assert_eq!((loaded.tenure, loaded.cut), (again.tenure, Some(cut)));
            assert_eq!(again.sweep, Some((8, 8)), "the restart's sweep");
            let removal =
                |event: &Event| matches!(event, Event::Invalidate { n, .. } if group.contains(n));
            let events = &cell.world.events;
            assert!(
                !events.iter().any(removal),
                "the history holds {group:?} live"
            );
            (fleet.judged(), group)
        },
    );
    let off_walk = "a published cut's entries are not the entries live at its walk";
    assert_eq!(
        report.verdicts.retained,
        Verdict::Fail(off_walk, "shard 1".into()),
        "a cut that leaves out {group:?}: {}",
        report.summary()
    );
}

/// A published checkpoint of no entry passes F3 only where its tenure held no entry at its walk. Every shard
/// boots, s0 last, and s0's boot tenure runs its duties under a capture policy. The tenure runs the workload's
/// step, a FILL and an acknowledged INVALIDATE of its first checkpoint object, and acknowledges an INVALIDATE of
/// every other seeded object ([`Fleet::invalidate_each`]). The FILL's object then leaves the tenure's index with
/// no INVALIDATE, and the duties turn until the shard record names a later checkpoint whose recorded capture holds
/// no entry. s0's owner crashes and restarts from that checkpoint. The premise is read from the World's events and
/// the cell: the eight seeded objects are invalidated, no INVALIDATE of the FILL's object is recorded, and the cut
/// the restart activated has no `Captured` row. The restart's load is warm and its sweep counts no object
/// eligible, as in the takeover from a checkpoint of no entry whose tenure invalidated its FILL too
/// ([`a_takeover_from_a_published_checkpoint_of_no_entry_passes_retention`]), and the history oracle passes the
/// rows. The history holds the FILL's object live from its publication on, so the tenure held an entry at every
/// point the pass can have walked, and the run's retention fails at shard 1 by [`oracles::OFF_WALK`].
#[test]
fn control_a_restart_from_a_checkpoint_of_no_entry_fails_retention_where_an_entry_was_live() {
    use super::super::{CUT, Event};
    let report = driven(
        &Config::host_loss(1),
        (&[1, 2, 3, 4, 5, 0], &[0]),
        |fleet| {
            fleet.capturing = vec![0];
            let seeded = 1..=fleet.config.shape.objects;
            fleet.also_invalidated = seeded.filter(|n| *n != BOOT_INVALIDATE).collect();
        },
        |mut fleet| {
            let seeded = 1..=fleet.fleet.config.shape.objects;
            let fill = seeded.end() + 1;
            let step = (fill, BOOT_INVALIDATE);
            let acknowledged = fleet.fleet.acknowledge(&mut fleet.live, 0, step);
            assert!(acknowledged, "the FILL and the INVALIDATE");
            fleet.fleet.invalidate_each(&mut fleet.live, 0);
            assert_eq!(fleet.fleet.cells[0].invalidated, seeded.collect());
            let recorded = fleet.fleet.cells[0].world.cuts.len();
            let serving = fleet.live[0].as_mut().expect("a live tenure");
            assert!(
                drop_from_ram(serving, fill, &mut actors::duties),
                "the FILL left the index"
            );
            let cut = turned_until_a_cut_of(&mut fleet, recorded, &[]);
            assert_ne!(cut, CUT, "a published cut");
            fleet.crash(0);
            let cell = &fleet.fleet.cells[0];
            let again = cell.recoveries[1];
            let loaded = Loaded::of(&cell.world);
            assert_eq!((loaded.tenure, loaded.cut), (again.tenure, Some(cut)));
            assert_eq!(again.sweep, Some((0, 0)), "a warm restart's sweep");
            let removal =
                |event: &Event| matches!(event, Event::Invalidate { n, .. } if *n == fill);
            let events = &cell.world.events;
            assert!(
                !events.iter().any(removal),
                "the history holds the FILL live"
            );
            fleet.judged()
        },
    );
    let off_walk = "a published cut's entries are not the entries live at its walk";
    assert_eq!(
        report.verdicts.retained,
        Verdict::Fail(off_walk, "shard 1".into()),
        "{}",
        report.summary()
    );
}

/// A published cut that holds an entry the history holds removed fails F3. Every shard boots, s0 last, and s0's
/// boot tenure runs its duties under a capture policy. Once the World holds the capture of a checkpoint of that
/// tenure, the first checkpoint object leaves the tenure's entries in the World's record with no hold on the
/// owner, as the hold of an INVALIDATE that removes the entry records it, so the index keeps an entry the history
/// holds removed. The duties turn through two more published checkpoints, each of which captures the eight seeded
/// objects. The first of them passes: the World observes it after the removal, and its pass can have walked
/// before it. The second cannot: its pass started after the first one's Publish, which the World's look before
/// that observation bounds, and that look followed the removal. The World holds no cut off its walk after the
/// boot tenure's first cut and after the first further one, and the second further one alone after it; the
/// run's retention fails at shard 1 by [`oracles::OFF_WALK`].
#[test]
fn control_a_published_cut_that_holds_an_entry_the_history_removed_fails_retention() {
    let report = driven(
        &Config::host_loss(1),
        (&[1, 2, 3, 4, 5, 0], &[]),
        |fleet| fleet.capturing = vec![0],
        |mut fleet| {
            let seeded: Vec<u8> = (1..=fleet.fleet.config.shape.objects).collect();
            let boot = turned_until_a_cut_of(&mut fleet, 1, &seeded);
            let tenure = fleet.live[0].as_ref().expect("a live tenure").tenure;
            let world = &fleet.fleet.cells[0].world;
            (world.members.borrow_mut()).set(tenure, BOOT_INVALIDATE, false);
            assert!(world.off_walk.is_empty(), "the boot tenure's first cut");
            let recorded = world.cuts.len();
            fleet.turns(2);
            owe_publication(fleet.live[0].as_mut().expect("a live tenure"));
            let next = turned_until_a_cut_of(&mut fleet, recorded, &seeded);
            let world = &fleet.fleet.cells[0].world;
            assert!(
                world.off_walk.is_empty(),
                "a pass that can have walked first"
            );
            let recorded = world.cuts.len();
            fleet.turns(2);
            owe_publication(fleet.live[0].as_mut().expect("a live tenure"));
            let last = turned_until_a_cut_of(&mut fleet, recorded, &seeded);
            assert!(boot != next && next != last, "three published cuts");
            assert_eq!(fleet.fleet.cells[0].world.off_walk, [last]);
            fleet.judged()
        },
    );
    let off_walk = "a published cut's entries are not the entries live at its walk";
    assert_eq!(
        report.verdicts.retained,
        Verdict::Fail(off_walk, "shard 1".into()),
        "{}",
        report.summary()
    );
}

/// A hold's attempt count is the volume's count since its host booted, completed recoveries included. s0's owner
/// recovers s0 at boot and serves; its next incarnation holds on a bump whose reply is unknown while the host stays
/// up. The hold then reads two attempts, the boot recovery and the refused restart, and a later incarnation that
/// holds reads three.
#[test]
fn a_hold_after_a_recovery_that_served_counts_both_attempts() {
    use crate::failover::report::RecoveryRefusal;
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |_| {},
        |mut fleet| {
            let fleet = &mut fleet.fleet;
            let member = fleet.cells[0].holder;
            let target = crate::failover::retire::Target::of(&fleet.record_now(0));
            let refusal = RecoveryRefusal::from(&Refused {
                check: Check::Bump(StoreError::Unknown),
                flip: None,
                recovery: Some(target),
            });
            let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
            for attempts in [2, 3] {
                fleet.held(0, member, super::volumes::Held::of_restart(Some(refusal)));
                let (_, held) = fleet.holds(&live, member).next().expect("the hold");
                assert_eq!(held.status().recovery(0).attempts, Some(attempts));
            }
        },
    );
}

/// A host's crash ends its attempt counts on its volumes. s0's owner recovers s0 at boot and serves, and its next
/// incarnation holds on a bump whose reply is unknown: two attempts. The host then crashes, and a hold of its next
/// boot reads one attempt, that boot's own.
#[test]
fn a_hold_after_its_hosts_crash_counts_from_one() {
    use crate::failover::report::RecoveryRefusal;
    use crate::failover::restart::{Check, Refused};
    use crate::storage::store::StoreError;
    driven(
        &Config::host_loss(1),
        (&[0], &[]),
        |_| {},
        |mut fleet| {
            let Driven { fleet, live, .. } = &mut fleet;
            fleet.start_hosts();
            let member = fleet.cells[0].holder;
            let target = crate::failover::retire::Target::of(&fleet.record_now(0));
            let refusal = RecoveryRefusal::from(&Refused {
                check: Check::Bump(StoreError::Unknown),
                flip: None,
                recovery: Some(target),
            });
            let idle: Live<'_> = fleet.cells.iter().map(|_| None).collect();
            let held = |fleet: &mut Fleet<'_>| {
                fleet.held(0, member, super::volumes::Held::of_restart(Some(refusal)));
                let (_, held) = fleet.holds(&idle, member).next().expect("the hold");
                held.status().recovery(0).attempts
            };
            assert_eq!(held(fleet), Some(2), "the boot recovery and the hold");
            let lost = fleet.lose_host(live, member, hosts::Up::Down);
            let lost = lost.expect("a crash that stops on no wait");
            assert!(lost.contains(&0), "the crash took s0's tenure");
            assert_eq!(held(fleet), Some(1), "the crash ended the host's count");
        },
    );
}

/// ONE-ROUTE once a tenure left its cell's slot. On the wave's fleet the tenures of s0 and s1 serve with their
/// duties built, and the sink hands each a restart request addressed to its host. s0's tenure then leaves its slot
/// with the cell's close alone, as a host crash drops it, and s1's slot holds a tenure with no duties, as a tenure
/// in its bring-up does. After the next turn the sink answers an unknown delivery for either shard on the same
/// host and hands nothing: neither cell holds a tenure that takes requests.
#[test]
fn the_sink_hands_no_request_to_a_cell_whose_slot_holds_no_tenure_with_duties() {
    use crate::failover::planned::{Kind, PlannedRequest, RequestKey, Sequence, encode};
    use crate::failover::zone_loop::sources::{Delivery, RequestSink};
    driven(
        &Config::wave(1),
        (&[0, 1], &[]),
        |_| {},
        |mut fleet| {
            let deliver = |fleet: &Fleet<'_>, at: usize, sequence: u32| {
                let record = fleet.record_now(at);
                let request = PlannedRequest {
                    kind: Kind::Restart,
                    operation: crate::failover::report::ExitOperation::new([9; 16]).unwrap(),
                    sequence: Sequence::of(0, sequence),
                    shard: record.shard,
                    generation: record.generation,
                    attempts: record.attempts,
                    owner: record.owner,
                    deadline_us: std::num::NonZeroU32::new(waves::DEADLINE_US).unwrap(),
                };
                let key = RequestKey::derive(&hosts::host_key(record.owner));
                let mut sink = fleet.sink().expect("a wave scenario's sink");
                sink.deliver(record.owner, &encode(&request, &key))
            };
            fleet.turns(1);
            let served = [deliver(&fleet.fleet, 0, 1), deliver(&fleet.fleet, 1, 2)];
            assert_eq!(served, [Delivery::Delivered; 2]);
            let dropped = fleet.live[0].take().expect("a live tenure");
            fleet.fleet.cells[0].close(&dropped, true);
            let unbuilt = fleet.live[1].as_mut().expect("a live tenure");
            assert!(unbuilt.duties.take().is_some(), "the tenure ran duties");
            fleet.turns(1);
            let unserved = [deliver(&fleet.fleet, 0, 3), deliver(&fleet.fleet, 1, 4)];
            assert_eq!(unserved, [Delivery::Unknown; 2]);
            let host = fleet.fleet.record_now(0).owner.get();
            let handed: Vec<(u64, u32, bool)> = (fleet.fleet.waves.log().handed.iter())
                .map(|handed| (handed.host, handed.shard, handed.taken))
                .collect();
            assert_eq!(
                handed,
                [
                    (host, 1, true),
                    (host, 2, true),
                    (host, 1, false),
                    (host, 2, false)
                ]
            );
        },
    );
}
