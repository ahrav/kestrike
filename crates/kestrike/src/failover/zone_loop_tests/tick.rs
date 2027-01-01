use crate::failover::loss::{Health, Receipt};
use crate::failover::reconcile::{OperatorRelease, Reconciler, StandbyGate};
use crate::failover::records::{ERA, EventKind, ShardRecord, VolumeRecord};
use crate::failover::report::status::tests::{key_of, writer};
use crate::failover::report::status::{CLASSES, Class, Standby, StatusReader, ZonePart};
use crate::failover::sim::{host, layout};
use crate::failover::standbys::Population;
use crate::failover::standbys::tests::roomy;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::evidence::VolumeCondition;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::Shard;
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};

use super::world::Recording;
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::storage::store::{Client, Item, Key};
use crate::storage::store_tests::record;

use super::config::config_of;
use super::observe::{Fixture, S, START, ZONE, entry, volume};
use super::survey::{designate_all, designate_unenrolled, roomy_fixture, warm};
use super::world::Event;
use crate::failover::report::VolumeEntry;

fn class(part: &ZonePart, class: Class) -> u32 {
    let at = CLASSES.iter().position(|listed| *listed == class).unwrap();
    part.classes[at]
}

/// The part's four source flags: reports, instances, volumes, store.
fn sources(part: &ZonePart) -> [bool; 4] {
    let flags = part.flags;
    [flags.reports, flags.instances, flags.volumes, flags.store]
}

fn tick(fixture: &mut Fixture, now_us: u64) -> Tick {
    for number in 1..=fixture.hosts {
        fixture.publish(number, &[]);
    }
    fixture
        .zone
        .tick(Ok(fixture.directory()), &mut fixture.world, now_us)
}

fn reconciler(store: &Shared) -> Reconciler<AsReconciler<Shared>, MemLog> {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

fn bounds_with(
    change: impl FnOnce(&mut crate::failover::zone_loop::config::ZoneConfig),
) -> ZoneBounds {
    let mut config = config_of(8);
    change(&mut config);
    config.validate().unwrap()
}

/// Each tick's part equals what that tick's survey rows give: a shard that needs a standby is counted by its
/// state, its need and an exception row, and after its designation the next tick counts it under a named standby,
/// its row reading `named` and the class it keeps with no owner entry. The class counts add up to the survey's shards
/// and the rows list exactly its shards outside the served class, and the tick keeps one class for each survey row,
/// which tally to the part's class counts. The test feeds the builder only through
/// `ZoneLoop::tick`.
#[test]
fn each_tick_builds_its_part_from_its_own_survey_rows() {
    let mut fixture = roomy_fixture(4, 1);
    warm(&mut fixture, 12);
    let first = tick(&mut fixture, START + 200 * S);
    let row = first.survey.status().shards[0];
    assert!(matches!(row.state, ShardState::Enrolling { .. }), "{row:?}");
    let part = &first.part;
    assert_eq!((part.zone, part.tick), (ZONE, first.survey.status().tick));
    assert_eq!(part.needs, [1, 0]);
    assert_eq!(part.standby, [0, 1, 0, 0, 0]);
    assert_eq!(part.hosts.verdicts, [4, 0, 0, 0]);
    let cap = fixture.zone.bounds.config().population_cap as u64;
    assert_eq!(
        part.census,
        crate::failover::report::Members::Known {
            used: 0,
            limit: cap
        }
    );
    assert_eq!(part.rows.len(), 1);
    assert_eq!(
        (part.rows[0].shard, part.rows[0].standby),
        (row.shard, Standby::Enrolling)
    );
    assert_eq!(
        class(part, Class::Silent),
        1,
        "no owner entry at the record's tenure"
    );
    designate_all(&mut fixture);
    let second = tick(&mut fixture, START + 210 * S);
    assert_eq!(
        second.survey.status().shards[0].state,
        ShardState::Protected
    );
    assert_eq!(second.part.needs, [0, 0]);
    assert_eq!(second.part.standby, [1, 0, 0, 0, 0]);
    assert_eq!(second.part.tick, first.part.tick + 1);
    for tick in [&first, &second] {
        let shards = tick.survey.status().shards.len() as u32;
        assert_eq!(tick.part.classes.iter().sum::<u32>(), shards);
        let rows: Vec<_> = tick.part.rows.iter().map(|row| row.shard).collect();
        let survey: Vec<_> = tick
            .survey
            .status()
            .shards
            .iter()
            .map(|row| row.shard)
            .collect();
        assert_eq!(rows, survey, "no shard of this zone reads served");
        let mut kept = [0; CLASSES.len()];
        for kept_class in &tick.classes {
            let at = CLASSES.iter().position(|listed| listed == kept_class);
            kept[at.unwrap()] += 1;
        }
        assert_eq!(tick.classes.len(), survey.len(), "one class a row");
        assert_eq!(kept, tick.part.classes, "the classes the part counted");
    }
    assert_eq!(second.part.rows[0].standby, Standby::Named);
}

/// Issues, through a reconciler of the fixture's store, a replacement of `shard`'s active volume as lost: the shard
/// then holds a replacement and reads `Cold`.
fn replace_lost(fixture: &Fixture, shard: u32) {
    let lost = (volume(shard), Health::Lost);
    reconciler(&fixture.store)
        .replacement(
            &StandbyGate::qualified(),
            Shard::new(shard).unwrap(),
            lost,
            1,
            layout(),
        )
        .unwrap();
}

/// Three hosts and two shards, warmed: shard 1 holds a replacement of its lost active volume and reads `Cold`, and
/// shard 2, with no owner entry, reads `Silent`.
fn cold_and_silent() -> Fixture {
    let mut fixture = Fixture::new(3, 2);
    replace_lost(&fixture, 1);
    warm(&mut fixture, 12);
    fixture
}

/// The tick keeps its classes in the survey rows' order. Of two shards, the first holds a replacement of its lost
/// active volume and reads `Cold`, and the second, with no owner entry, reads `Silent`: the classes' own order would
/// put `Silent` first. The asserted tick stands behind a tick on which both shards read `Silent` and behind the
/// replacement, so the part lists shard 2's older exception row ahead of shard 1's: the survey's rows read 1, 2 and
/// the part's rows 2, 1, and the kept classes follow the survey's. Each kept class is also the class of the part's
/// exception row for the same shard.
#[test]
fn a_tick_keeps_its_classes_in_the_order_of_its_survey_rows() {
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    let before = tick(&mut fixture, START + 200 * S);
    assert_eq!(before.classes, [Class::Silent, Class::Silent]);
    replace_lost(&fixture, 1);
    let tick = tick(&mut fixture, START + 210 * S);
    let rows = &tick.survey.status().shards;
    let shards: Vec<u32> = rows.iter().map(|row| row.shard.get()).collect();
    assert_eq!(shards, [1, 2]);
    assert_eq!(tick.classes, [Class::Cold, Class::Silent]);
    let listed: Vec<u32> = (tick.part.rows.iter()).map(|row| row.shard.get()).collect();
    assert_eq!(listed, [2, 1], "the part lists its older row first");
    for (row, kept) in rows.iter().zip(&tick.classes) {
        let listed = tick
            .part
            .rows
            .iter()
            .find(|listed| listed.shard == row.shard);
        assert_eq!(listed.map(|listed| listed.class), Some(*kept), "{row:?}");
    }
}

/// A tick keeps one class for each row of its own survey and none of the tick before's. A loop whose first tick
/// keeps `Cold` and `Silent` reads no directory on its next tick, which leaves both shards unread: that tick keeps
/// `Silent` twice. The second tick's list holds a class for each of two rows of one class and for a row the tick
/// read no records for, and shard 1's class is the unread tick's own, not the `Cold` the loop kept for it before.
#[test]
fn a_tick_keeps_a_class_for_each_row_of_its_own_survey_and_none_of_the_tick_before() {
    use crate::failover::zone_loop::sources::Unreachable;
    let mut fixture = cold_and_silent();
    let first = tick(&mut fixture, START + 200 * S);
    assert_eq!(first.classes, [Class::Cold, Class::Silent]);
    let second = (fixture.zone).tick(Err(Unreachable), &mut fixture.world, START + 210 * S);
    let rows = &second.survey.status().shards;
    let unread: Vec<bool> = (rows.iter())
        .map(|row| matches!(row.state, ShardState::Unobserved(_)))
        .collect();
    assert_eq!(unread, [true, true], "{rows:?}");
    assert_eq!(second.classes, [Class::Silent, Class::Silent]);
    assert_eq!(class(&second.part, Class::Silent), 2);
}

/// A tick keeps a class for every row of its survey, also for a shard whose exception row the part leaves out, and
/// the class it keeps is that shard's own. Of two shards more than a part has rows for, none with an owner entry, the
/// last holds a replacement of its lost active volume and reads `Cold`, and every other reads `Silent`. The rows are
/// of one age, so the part lists them by shard: it keeps the rows it has room for, each `Silent`, and counts two
/// omitted, the `Cold` shard among them, whose class no kept row has. The tick keeps `Silent` for every shard but the
/// last and `Cold` for the last: a list drawn from the part's rows would hold no class of the tick's for the two
/// shards the rows leave out, and one that filled their places from a kept row, or with the class of a shard with no
/// owner entry, would not read `Cold`.
#[test]
fn a_tick_keeps_a_class_for_a_shard_whose_exception_row_the_part_leaves_out() {
    use crate::failover::report::status::MAX_ROWS;
    let shards = MAX_ROWS + 2;
    let last = shards as u32;
    let mut fixture = Fixture::new(3, last);
    replace_lost(&fixture, last);
    warm(&mut fixture, 12);
    let tick = tick(&mut fixture, START + 200 * S);
    assert_eq!(tick.survey.status().shards.len(), shards);
    assert_eq!((tick.part.rows.len(), tick.part.omitted), (MAX_ROWS, 2));
    let kept: Vec<(u32, Class)> = (tick.part.rows.iter())
        .map(|row| (row.shard.get(), row.class))
        .collect();
    let silent: Vec<(u32, Class)> = (1..=MAX_ROWS as u32)
        .map(|shard| (shard, Class::Silent))
        .collect();
    assert_eq!(kept, silent, "the part keeps the first rows by shard");
    assert_eq!(class(&tick.part, Class::Cold), 1, "counted with no row");
    let mut classes = vec![Class::Silent; shards];
    classes[shards - 1] = Class::Cold;
    assert_eq!(tick.classes, classes);
}

/// The tick passes the plan's reservation of each shard to the builder. On a warmed, roomy zone a shard whose
/// enrollment would open an attach reads `enrolling` when the plan reserves its candidate, and under the operator's
/// zone hold, where the plan leaves it `Enrolling` in phase `Unreserved` and issues no `Reserve`, it reads by its
/// exposure, `within`, with an exception row of that reading. The reading is each shard's own: of two such shards
/// under no hold, with a start window that admits one attach start, the plan reserves a candidate for shard 1 alone,
/// so shard 1 reads `enrolling` and shard 2 reads `within`.
#[test]
fn an_enrollment_the_plan_withholds_reads_by_its_exposure() {
    use crate::failover::zone_loop::plan::Step;
    use crate::failover::zone_loop::status::EnrollPhase;
    let part = |held: bool| {
        let mut fixture = roomy_fixture(4, 1);
        warm(&mut fixture, 12);
        if held {
            let mut listing = fixture.listing.clone().unwrap();
            listing.version += 1;
            listing.zone_hold = true;
            fixture.listing = Some(listing);
        }
        let tick = tick(&mut fixture, START + 200 * S);
        assert_eq!(tick.survey.plan().holds.operator, held);
        let state = tick.survey.status().shards[0].state;
        let unreserved = matches!(
            state,
            ShardState::Enrolling {
                phase: EnrollPhase::Unreserved,
                ..
            }
        );
        assert!(unreserved, "{state:?}");
        let reserves =
            (tick.survey.plan().steps.iter()).any(|step| matches!(step, Step::Reserve { .. }));
        let rows: Vec<_> = tick.part.rows.iter().map(|row| row.standby).collect();
        (reserves, tick.part.standby, rows)
    };
    assert_eq!(
        part(false),
        (true, [0, 1, 0, 0, 0], vec![Standby::Enrolling])
    );
    assert_eq!(part(true), (false, [0, 0, 1, 0, 0], vec![Standby::Within]));
    let mut fixture = roomy_fixture(4, 2);
    fixture.zone.bounds = bounds_with(|config| config.attach_starts_per_window = 1);
    warm(&mut fixture, 12);
    let tick = tick(&mut fixture, START + 200 * S);
    assert!(!tick.survey.plan().holds.operator);
    let phases: Vec<_> = (tick.survey.status().shards.iter())
        .map(|row| match row.state {
            ShardState::Enrolling { phase, .. } => (row.shard.get(), Some(phase)),
            _ => (row.shard.get(), None),
        })
        .collect();
    let unreserved = Some(EnrollPhase::Unreserved);
    assert_eq!(phases, [(1, unreserved), (2, unreserved)]);
    let reserved: Vec<_> = (tick.survey.plan().steps.iter())
        .filter_map(|step| match step {
            Step::Reserve { shard, .. } => Some(shard.get()),
            _ => None,
        })
        .collect();
    assert_eq!(reserved, [1], "the start window admits one attach start");
    assert_eq!(tick.part.standby, [0, 1, 1, 0, 0]);
    let mut rows: Vec<_> = (tick.part.rows.iter())
        .map(|row| (row.shard.get(), row.standby))
        .collect();
    rows.sort_by_key(|row| row.0);
    assert_eq!(rows, [(1, Standby::Enrolling), (2, Standby::Within)]);
}

/// A shard with no candidate reads `within` while its exposure is inside the standby target and `past` beyond it.
#[test]
fn a_shard_without_a_standby_past_its_target_reads_past() {
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let within = tick(&mut fixture, START + 200 * S).part;
    assert_eq!(within.standby, [0, 0, 1, 0, 0]);
    assert_eq!(within.blockers.iter().sum::<u32>(), 1);
    let target = fixture.zone.bounds.config().standby_target_us;
    let past = tick(&mut fixture, START + 100 * S + target + 10 * S).part;
    assert_eq!(past.standby, [0, 0, 0, 1, 0]);
    assert_eq!(past.rows[0].standby, Standby::Past);
    let at = 3;
    assert_eq!(
        Twin {
            fault: past.standby[at],
            clean: within.standby[at]
        },
        controls::no_standby_past_target(),
        "no-standby-past-target"
    );
}

/// Three expected hosts, one of which stops reporting, read one silent of three; a forged tag delivered once raises
/// `refused.tag` by one, and the genuine report after it raises nothing.
#[test]
fn a_silent_host_and_a_forged_tag_count_once() {
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let quiet = tick(&mut fixture, START + 200 * S).part;
    assert_eq!(
        quiet.hosts.silent,
        crate::failover::report::Members::Known { used: 0, limit: 3 }
    );
    let tag = crate::failover::report::status::REFUSED
        .iter()
        .position(|kind| format!("{kind:?}") == "Tag")
        .unwrap();
    assert_eq!(quiet.events.refused[tag], 0);
    let mut forged = fixture.sealed(2, &[]);
    let last = forged.len() - 1;
    forged[last] ^= 1;
    fixture.publish(1, &[]);
    fixture.publish(3, &[]);
    fixture.world.reports.insert(host(2), forged);
    let refused = fixture
        .zone
        .tick(Ok(fixture.directory()), &mut fixture.world, START + 210 * S)
        .part;
    assert_eq!(refused.events.refused[tag], 1);
    assert_eq!(
        refused.events.refused.iter().sum::<u32>(),
        1,
        "only the tag refusal counts"
    );
    let after = tick(&mut fixture, START + 220 * S).part;
    assert_eq!(after.events.refused[tag], 1);
    let mut now = START + 230 * S;
    let mut part = after;
    for _ in 0..6 {
        fixture.publish(1, &[]);
        fixture.publish(2, &[]);
        part = fixture
            .zone
            .tick(Ok(fixture.directory()), &mut fixture.world, now)
            .part;
        now += 10 * S;
    }
    assert_eq!(
        part.hosts.silent,
        crate::failover::report::Members::Known { used: 1, limit: 3 }
    );
    let silent = Twin {
        fault: part.hosts.silent,
        clean: quiet.hosts.silent,
    };
    assert_eq!(silent, controls::host_silent(), "host-silent");
    let tags = [quiet.events.refused[tag], refused.events.refused[tag]];
    assert_eq!(
        Twin {
            fault: tags,
            clean: genuine(crate::failover::report::status::Refused::Tag)
        },
        controls::report_forged(),
        "report-forged"
    );
}

/// The contract's sealed schema-2 report, delivered as host 2's latest report for one tick, raises `refused.schema`
/// by one through the loop's intake and raises no other refusal; the genuine report on the next tick raises nothing.
#[test]
fn a_schema_2_report_counts_one_schema_refusal() {
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let quiet = tick(&mut fixture, START + 200 * S).part;
    let schema = crate::failover::report::status::REFUSED
        .iter()
        .position(|kind| *kind == crate::failover::report::status::Refused::Schema)
        .unwrap();
    let refusal = &crate::failover::report::alarm_tests::report_contract()["refusals"]["schema-2"];
    let bytes = crate::failover::report::tests::unhex(refusal["bytes"].as_str().unwrap());
    fixture.publish(1, &[]);
    fixture.publish(3, &[]);
    fixture.world.reports.insert(host(2), bytes);
    let refused = fixture
        .zone
        .tick(Ok(fixture.directory()), &mut fixture.world, START + 210 * S)
        .part;
    assert_eq!(
        refused.events.refused.iter().sum::<u32>(),
        1,
        "only the schema refusal counts"
    );
    let after = tick(&mut fixture, START + 220 * S).part;
    assert_eq!(after.events.refused, refused.events.refused);
    let counts = [quiet.events.refused[schema], refused.events.refused[schema]];
    assert_eq!(
        Twin {
            fault: counts,
            clean: genuine(crate::failover::report::status::Refused::Schema)
        },
        controls::report_schema(),
        "report-schema"
    );
}

/// Host 2's sealed report with a clock label one code above the reader's table, delivered as its latest report for
/// one tick, raises `refused.flag` by one through the loop's intake and raises no other refusal; the genuine report
/// on the next tick raises nothing.
#[test]
fn a_report_with_a_label_above_the_reader_s_table_counts_one_flag_refusal() {
    use crate::failover::report::status::{REFUSED, Refused};
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let quiet = tick(&mut fixture, START + 200 * S).part;
    let flag = REFUSED.iter().position(|kind| *kind == Refused::Flag);
    let flag = flag.unwrap();
    let genuine_bytes = fixture.sealed(2, &[]);
    let key = super::directory::host_key(2);
    let bytes = crate::failover::report::tests::mislabelled(genuine_bytes, &key);
    fixture.publish(1, &[]);
    fixture.publish(3, &[]);
    fixture.world.reports.insert(host(2), bytes);
    let refused = fixture
        .zone
        .tick(Ok(fixture.directory()), &mut fixture.world, START + 210 * S)
        .part;
    assert_eq!(refused.events.refused[flag], 1);
    assert_eq!(
        refused.events.refused.iter().sum::<u32>(),
        1,
        "only the flag refusal counts"
    );
    let after = tick(&mut fixture, START + 220 * S).part;
    assert_eq!(after.events.refused, refused.events.refused);
    let counts = [quiet.events.refused[flag], refused.events.refused[flag]];
    assert_eq!(
        Twin {
            fault: counts,
            clean: genuine(Refused::Flag)
        },
        controls::report_label(),
        "report-label"
    );
}

fn genuine(kind: crate::failover::report::status::Refused) -> [u32; 2] {
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let at = crate::failover::report::status::REFUSED
        .iter()
        .position(|listed| *listed == kind)
        .unwrap();
    let mut counts = [0; 2];
    let mut sequences = [0; 2];
    for (slot, now) in [200, 210].into_iter().enumerate() {
        let tick = tick(&mut fixture, START + now * S);
        assert_eq!(tick.part.events.refused.iter().sum::<u32>(), 0);
        counts[slot] = tick.part.events.refused[at];
        let zone = tick.survey.observation().zone.as_ref().unwrap();
        let view = zone.hosts.iter().find(|view| view.entry.host == host(2));
        sequences[slot] = view.unwrap().report.as_ref().unwrap().sequence;
    }
    assert!(
        sequences[1] > sequences[0],
        "host 2's genuine report is accepted"
    );
    counts
}

/// A census that lists `cap` shards and a shard that needs a slot read a full census, one `census-full` blocker
/// and a cap below the zone's shard count; the clean twin, one free slot, plans a reservation, counts no blocker
/// and reads its cap at the shard count.
#[test]
fn a_full_census_reads_full_and_one_free_slot_reserves() {
    let part = |cap: usize| {
        let mut fixture = roomy_fixture(4, 2);
        fixture.zone.bounds = bounds_with(|config| config.population_cap = cap);
        let gate = StandbyGate::qualified();
        let mut reconciler = reconciler(&fixture.store);
        let shard = Shard::new(1).unwrap();
        let candidate = roomy(host(4));
        let population = Population { cap };
        let bounds = *fixture.zone.bounds.bounds();
        reconciler
            .reserve(
                &gate,
                &population,
                &bounds,
                ZONE,
                shard,
                crate::storage::store_tests::target_now(&fixture.store, shard),
                &candidate,
                |_| None,
                |_, _, _| false,
            )
            .unwrap();
        warm(&mut fixture, 12);
        let tick = tick(&mut fixture, START + 200 * S);
        let reserved = tick.survey.plan().steps.iter().any(|step| {
            matches!(step, crate::failover::zone_loop::plan::Step::Reserve { shard, .. } if shard.get() == 2)
        });
        (tick.part, reserved)
    };
    let (full, reserved) = part(1);
    assert_eq!(
        full.census,
        crate::failover::report::Members::Known { used: 1, limit: 1 }
    );
    assert_eq!(full.blockers[Blocker::CensusFull.position()], 1);
    assert!(!reserved && full.flags.cap_below);
    let (free, reserved) = part(2);
    assert_eq!(
        free.census,
        crate::failover::report::Members::Known { used: 1, limit: 2 }
    );
    assert_eq!(free.blockers.iter().sum::<u32>(), 0);
    assert!(reserved);
    let at = Blocker::CensusFull.position();
    let refused = Twin {
        fault: full.blockers[at],
        clean: free.blockers[at],
    };
    assert_eq!(
        refused,
        controls::census_refused_full(),
        "census-refused-full"
    );
    let below = Twin {
        fault: full.flags.cap_below,
        clean: free.flags.cap_below,
    };
    assert_eq!(
        below,
        controls::census_cap_below_shards(),
        "census-cap-below-shards"
    );
}

/// One tick of a two-host, one-shard fixture whose active volume record the owner first rewrites with `edit`: the
/// shard's state, the part's attach counts and its `attach-closed` blocker count.
fn closed_tick(
    edit: impl FnOnce(&mut VolumeRecord),
) -> (ShardState, crate::failover::report::status::Attaches, u32) {
    let mut fixture = roomy_fixture(2, 1);
    let mut owner = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = owner.read::<VolumeRecord>(Key::Volume(volume(1))).unwrap();
    let mut next = read.value().clone();
    edit(&mut next);
    owner.replace(&read, next).unwrap();
    warm(&mut fixture, 12);
    let tick = tick(&mut fixture, START + 200 * S);
    let blockers = tick.part.blockers[Blocker::AttachClosed.position()];
    (
        tick.survey.status().shards[0].state,
        tick.part.attaches,
        blockers,
    )
}

/// The owner and two hosts outside the directory hold the active volume's three live attaches, so the one
/// unattached candidate finds it closed at the live cap; the clean twin, two live attaches, counts no closed shard.
#[test]
fn a_volume_at_its_live_attach_cap_counts_one_closed_shard() {
    let closed = |outside: &[u64]| {
        closed_tick(|next| {
            for &number in outside {
                next.push(EventKind::Attach, host(number), ERA).unwrap();
            }
        })
    };
    let (state, attaches, blockers) = closed(&[50, 51]);
    assert_eq!(
        (state, attaches.closed, attaches.live, blockers),
        (ShardState::Closed, [1, 0, 0, 0, 0], 3, 1)
    );
    let (state, attaches, blockers) = closed(&[50]);
    assert_ne!(state, ShardState::Closed);
    assert_eq!((attaches.closed, attaches.live, blockers), ([0; 5], 2, 0));
}

/// The tick counts the cause the survey names for the one unattached candidate, host 1: its latest event on the
/// active volume is a detach, which closes the shard under `own-entry` while the record's one live attach and its
/// pairs stay below every cap. The clean twin, with no entry of host 1, counts no closed shard and no blocker.
#[test]
fn a_candidate_s_latest_detach_counts_one_own_entry_shard() {
    let (state, attaches, blockers) = closed_tick(|next| {
        next.push(EventKind::Attach, host(1), ERA).unwrap();
        next.push(EventKind::Detach, host(1), ERA).unwrap();
    });
    assert_eq!(
        (state, attaches.closed, blockers),
        (ShardState::Closed, [0, 0, 0, 1, 0], 1)
    );
    let (state, attaches, blockers) = closed_tick(|_| {});
    assert_ne!(state, ShardState::Closed);
    assert_eq!((attaches.closed, blockers), ([0; 5], 0));
}

fn receipt(store: &Shared, shard: Shard) -> Receipt {
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    client
        .read::<Receipt>(Key::Replacement(shard))
        .unwrap()
        .into_value()
}

/// A held replacement receipt reads `held` 1; sealing and accepting the status, then another tick, leave the stored
/// receipt held and the part reading 1, and only the operator's release under `OperatorRelease` makes the next tick
/// read 0. Control: a sealing step that also releases the hold leaves the stored receipt released and the next tick
/// reading `held` 0, each checked on its own.
#[test]
fn a_held_receipt_stays_held_through_sealing_until_the_operator_releases_it() {
    let held_at = |seal: &dyn Fn(&ZonePart, &Shared)| {
        let mut fixture = Fixture::new(3, 2);
        let shard = Shard::new(1).unwrap();
        let mut reconciler = reconciler(&fixture.store);
        let lost = (volume(1), Health::Lost);
        reconciler
            .replacement(&StandbyGate::qualified(), shard, lost, 1, layout())
            .unwrap();
        warm(&mut fixture, 12);
        let part = tick(&mut fixture, START + 200 * S).part;
        assert_eq!(part.receipts, [0, 0, 0, 1]);
        assert_eq!(class(&part, Class::Cold), 1);
        seal(&part, &fixture.store);
        let again = tick(&mut fixture, START + 205 * S).part;
        let held = receipt(&fixture.store, shard).held;
        (held, again.receipts, fixture, reconciler)
    };
    let sealing = |part: &ZonePart, _: &Shared| {
        let bytes = writer().seal(std::slice::from_ref(part), 1, 0).unwrap();
        let accepted = StatusReader::default().accept(&bytes, key_of).unwrap();
        assert_eq!(accepted.zones, std::slice::from_ref(part));
    };
    let (held, receipts, mut fixture, mut operator) = held_at(&sealing);
    assert!(held, "sealing leaves the stored receipt held");
    assert_eq!(receipts, [0, 0, 0, 1], "the next tick reads it held");
    let count = receipts[3];
    let request = receipt(&fixture.store, Shard::new(1).unwrap()).request;
    operator
        .release_hold(&OperatorRelease::diagnosed(), request)
        .unwrap();
    let released = tick(&mut fixture, START + 215 * S).part;
    assert_eq!(released.receipts, [1, 0, 0, 0]);
    let held = Twin {
        fault: count,
        clean: released.receipts[3],
    };
    assert_eq!(held, controls::replacement_held(), "replacement-held");
    let planted = |part: &ZonePart, store: &Shared| {
        sealing(part, store);
        let request = receipt(store, Shard::new(1).unwrap()).request;
        reconciler(store)
            .release_hold(&OperatorRelease::diagnosed(), request)
            .unwrap();
    };
    let (held, receipts, ..) = held_at(&planted);
    assert!(
        !held,
        "the stored receipt shows a seal that releases the hold"
    );
    assert_eq!(
        receipts,
        [1, 0, 0, 0],
        "the next tick's count shows a seal that releases the hold"
    );
}

type Keys = Vec<(Key, usize, Option<Item>)>;

/// Every key the store double has committed, in key order, with its commit count and its current item.
fn store_state(fixture: &Fixture) -> Keys {
    let held = fixture.store.0.borrow();
    (held.keys())
        .map(|key| (*key, held.commit_count(key), held.current(key).cloned()))
        .collect()
}

/// How one history's ticks run: the survey alone, the tick with its status sealed and accepted, the tick with one
/// planted store write through the loop's request log, as a status step that wrote would issue it, or the tick with
/// one commit straight to the store double, outside that log, of a key no tick reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arm {
    Survey,
    Sealed,
    Planted,
    Raw,
}

/// One history of ticks over the zone double under `arm`: the store's items and commit counts, and every request
/// the loop logged, reads included.
fn history(arm: Arm) -> (Keys, Vec<Event>) {
    let mut fixture = roomy_fixture(4, 3);
    for at in 0..30 {
        let now = START + at * 10 * S;
        for number in 1..=fixture.hosts {
            fixture.publish(number, &[]);
        }
        let directory = Ok(fixture.directory());
        if arm == Arm::Survey {
            fixture.zone.survey(directory, &mut fixture.world, now);
        } else {
            let part = fixture.zone.tick(directory, &mut fixture.world, now).part;
            let bytes = writer().seal(std::slice::from_ref(&part), 1, 0).unwrap();
            StatusReader::default().accept(&bytes, key_of).unwrap();
            if arm == Arm::Planted && at == 25 {
                let recording = Recording {
                    inner: AsReconciler(fixture.store.clone()),
                    log: fixture.world.log.clone(),
                };
                let mut client = Client::open(recording, MemLog::default()).unwrap();
                let shard = Shard::new(1).unwrap();
                let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
                client.replace(&read, *read.value()).unwrap();
            }
            if arm == Arm::Raw && at == 25 {
                use crate::storage::store::{Outcome, Store, Write};
                let key = Key::Page(Shard::new(1).unwrap(), record().pages.get());
                let mut store = fixture.store.clone();
                let outcome = store.write(&key, &Write::Create(vec![0]));
                assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
            }
        }
        if at == 20 {
            designate_all(&mut fixture);
        }
    }
    (store_state(&fixture), fixture.world.events())
}

/// REPORTS-CONFER-NO-AUTHORITY: one history run twice, once surveying alone and once building, sealing and
/// accepting each tick's status, leaves byte-equal store items, commit counts and request logs, reads included, with
/// no write in either. Controls, each leg on its own: a status step that issues one store write changes the store's
/// state and logs one write, and one commit outside the loop's request log, to a key no tick reads, changes the
/// store's state and leaves the log equal.
#[test]
fn sealing_the_status_changes_no_store_commit() {
    let surveyed = history(Arm::Survey);
    let sealed = history(Arm::Sealed);
    assert_eq!(sealed, surveyed);
    let writes = |events: &[Event]| {
        events
            .iter()
            .filter(|e| matches!(e, Event::Write(_)))
            .count()
    };
    assert_eq!(writes(&sealed.1), 0);
    let planted = history(Arm::Planted);
    assert_ne!(planted.0, surveyed.0, "the state sees a logged store write");
    assert_eq!(
        writes(&planted.1),
        1,
        "the log records the logged store write"
    );
    let raw = history(Arm::Raw);
    assert_eq!(raw.1, surveyed.1, "the log misses a commit outside it");
    assert_ne!(raw.0, surveyed.0, "the state sees a commit outside the log");
}

/// The loop's own store client carries its tally and alarm into the part: a clean tick reads a clear alarm and no
/// outcome, a tick whose census read finds the store unavailable counts one unavailable outcome and reads the store
/// incomplete, and a shard record of another store instance withdraws the client under the namespace alarm.
#[test]
fn the_loop_s_store_alarm_and_tally_reach_its_part() {
    use crate::failover::report::status::StoreAlarm;
    use crate::storage::store::sim::Arm as StoreArm;
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let clean = tick(&mut fixture, START + 200 * S).part;
    assert_eq!(
        (clean.store.alarm, clean.store.outcomes),
        (StoreAlarm::Clear, [0; 4])
    );
    fixture.store.schedule(StoreArm::Unavailable);
    let unavailable = tick(&mut fixture, START + 210 * S).part;
    assert_eq!(unavailable.store.alarm, StoreAlarm::Clear);
    assert_eq!(unavailable.store.outcomes, [0, 1, 0, 0]);
    assert!(!unavailable.flags.store);
    let mut owner = Client::open(
        fixture.store.clone(),
        crate::storage::store::sim::MemLog::default(),
    )
    .unwrap();
    let key = Key::Shard(Shard::new(1).unwrap());
    let read = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&read).unwrap();
    fixture.store.0.borrow_mut().namespace = crate::storage::store_tests::other_namespace();
    let withdrawn = tick(&mut fixture, START + 220 * S).part;
    assert_eq!(withdrawn.store.alarm, StoreAlarm::Namespace);
    assert_eq!(withdrawn.store.outcomes, [0, 1, 0, 0]);
}

/// The two ways a tick leaves every shard unread, as the status contract's `zones.flags.store` and `zones.hosts`
/// state them. A tick whose census read finds the store unavailable reads each shard silent with its standby unknown
/// and one store-unavailable blocker, and still lists the zone's hosts. A tick whose directory read fails reads every
/// source flag false, no census and no host, and each shard of the directory the loop last admitted silent with its
/// standby unknown and no blocker.
#[test]
fn a_tick_without_its_directory_reads_each_shard_silent_with_no_blocker() {
    use crate::failover::report::Members;
    use crate::failover::report::status::{BLOCKERS, Flags, Hosts};
    use crate::failover::zone_loop::sources::Unreachable;
    use crate::storage::store::sim::Arm as StoreArm;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    let unknown = [0, 0, 0, 0, 2];
    fixture.store.schedule(StoreArm::Unavailable);
    let unavailable = tick(&mut fixture, START + 200 * S).part;
    assert!(!unavailable.flags.store && unavailable.flags.reports);
    assert_eq!(class(&unavailable, Class::Silent), 2);
    assert_eq!(unavailable.standby, unknown);
    assert_eq!(unavailable.blockers.iter().sum::<u32>(), 2);
    assert_eq!(
        unavailable.blockers[Blocker::StoreUnavailable.position()],
        2
    );
    assert_eq!(unavailable.census, Members::Unavailable);
    assert_eq!(
        unavailable.hosts.silent,
        Members::Known { used: 0, limit: 3 }
    );
    let part = (fixture.zone)
        .tick(Err(Unreachable), &mut fixture.world, START + 210 * S)
        .part;
    assert_eq!(part.flags, Flags::default());
    assert_eq!(class(&part, Class::Silent), 2);
    assert_eq!(part.standby, unknown);
    assert_eq!(part.blockers, [0; BLOCKERS]);
    assert_eq!(part.census, Members::Unavailable);
    let unlisted = Hosts {
        verdicts: [0; 4],
        silent: Members::Unavailable,
        self_suspect: 0,
    };
    assert_eq!(part.hosts, unlisted);
}

/// `sources-unread`: a loop that has admitted no directory and whose directory read fails reads its four source
/// flags false on every tick, with warm-up held, no shard in any class and no blocker; a loop whose directory read
/// succeeds reads all four true on its first tick.
#[test]
fn a_loop_that_starts_without_its_directory_reads_no_source() {
    use crate::failover::report::status::BLOCKERS;
    use crate::failover::zone_loop::sources::Unreachable;
    let mut unread = Fixture::new(3, 2);
    let mut read = Fixture::new(3, 2);
    let listed = tick(&mut read, START).part;
    for at in 0..8 {
        let part = (unread.zone)
            .tick(Err(Unreachable), &mut unread.world, START + at * 10 * S)
            .part;
        assert!(part.flags.warm_up, "tick {at}");
        assert_eq!(part.classes, [0; CLASSES.len()], "tick {at}");
        assert_eq!(part.blockers, [0; BLOCKERS], "tick {at}");
        let twin = Twin {
            fault: sources(&part),
            clean: sources(&listed),
        };
        assert_eq!(twin, controls::sources_unread(), "tick {at}");
    }
}

/// `instances-unread`: a tick whose instance listing fails while its reports, volumes and store read gives the zone
/// part's instance flag false and its other three source flags true, and the same tick of a loop whose listing
/// answers gives the instance flag true. Over the row's window of statuses the row fires once on the parts of the
/// failed listing and stays silent on the others.
#[test]
fn a_failed_instance_listing_reads_the_instance_flag_alone_false() {
    use crate::failover::report::alarm_tests::{fired_on_parts, window_of};
    let mut unread = Fixture::new(3, 2);
    let mut read = Fixture::new(3, 2);
    warm(&mut unread, 12);
    warm(&mut read, 12);
    unread.world.faults.instances = true;
    let (mut failed, mut listed) = (Vec::new(), Vec::new());
    for at in 0..window_of("instances-unread") as u64 {
        let now_us = START + (200 + at * 10) * S;
        let fault = tick(&mut unread, now_us).part;
        let clean = tick(&mut read, now_us).part;
        let twin = Twin {
            fault: fault.flags.instances,
            clean: clean.flags.instances,
        };
        assert_eq!(twin, controls::instances_unread(), "tick {at}");
        assert_eq!(sources(&fault), [true, false, true, true], "tick {at}");
        failed.push(fault);
        listed.push(clean);
    }
    assert_eq!(fired_on_parts("instances-unread", &failed), 1);
    assert_eq!(fired_on_parts("instances-unread", &listed), 0);
}

/// A forged report left in place counts once however many ticks poll it, and a different forged report of the same
/// host counts again.
#[test]
fn an_unchanged_refused_report_counts_once() {
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let tag = crate::failover::report::status::REFUSED
        .iter()
        .position(|kind| format!("{kind:?}") == "Tag")
        .unwrap();
    let mut forged = fixture.sealed(2, &[]);
    let last = forged.len() - 1;
    forged[last] ^= 1;
    fixture.world.reports.insert(host(2), forged);
    let mut counts = Vec::new();
    for at in 0..3 {
        fixture.publish(1, &[]);
        fixture.publish(3, &[]);
        let part = (fixture.zone)
            .tick(
                Ok(fixture.directory()),
                &mut fixture.world,
                START + (200 + 10 * at) * S,
            )
            .part;
        counts.push(part.events.refused[tag]);
    }
    let mut again = fixture.world.reports[&host(2)].clone();
    let middle = again.len() / 2;
    again[middle] ^= 1;
    fixture.world.reports.insert(host(2), again.clone());
    let part = (fixture.zone)
        .tick(Ok(fixture.directory()), &mut fixture.world, START + 230 * S)
        .part;
    counts.push(part.events.refused[tag]);
    fixture.publish(2, &[]);
    tick(&mut fixture, START + 240 * S);
    fixture.world.reports.insert(host(2), again);
    fixture.publish(1, &[]);
    fixture.publish(3, &[]);
    let part = (fixture.zone)
        .tick(Ok(fixture.directory()), &mut fixture.world, START + 250 * S)
        .part;
    counts.push(part.events.refused[tag]);
    assert_eq!(
        counts,
        [1, 1, 1, 2, 3],
        "a body edit under the old tag counts, and an accepted report clears the digest"
    );
}

/// An instance listing with two differing rows for one tracked instance, and a volume listing with two differing
/// rows for one volume, each read as incomplete in the part, as the memories that drop them read them; a listing
/// with an identical repeated row reads complete.
#[test]
fn a_listing_the_memory_drops_reads_incomplete() {
    use crate::failover::zone_loop::evidence::{InstanceState, ListedVolumeState};
    let flags = |change: fn(&mut Fixture)| {
        let mut fixture = Fixture::new(3, 1);
        warm(&mut fixture, 12);
        change(&mut fixture);
        tick(&mut fixture, START + 200 * S).part.flags
    };
    let repeated = flags(|fixture| {
        let row = fixture.world.instances[0];
        fixture.world.instances.push(row);
    });
    assert!(repeated.instances && repeated.volumes);
    let instances = flags(|fixture| {
        let mut row = fixture.world.instances[0];
        row.state = InstanceState::Stopped;
        fixture.world.instances.push(row);
    });
    assert!(!instances.instances && instances.volumes);
    let volumes = flags(|fixture| {
        let mut row = fixture.world.volumes[0].clone();
        row.condition.state = ListedVolumeState::Error;
        fixture.world.volumes.push(row);
    });
    assert!(volumes.instances && !volumes.volumes);
    let attachments = flags(|fixture| {
        let mut row = fixture.world.volumes[0].clone();
        row.attachments.push("i-0000000000000fff".to_owned());
        fixture.world.volumes.push(row);
    });
    assert!(
        attachments.instances && !attachments.volumes,
        "rows that list other attachments conflict"
    );
    let reordered = flags(|fixture| {
        let mut row = fixture.world.volumes[0].clone();
        row.attachments.reverse();
        fixture.world.volumes.push(row);
    });
    assert!(
        reordered.volumes,
        "attachment order aside, a repeated row is the same row"
    );
}

/// The owner's serving entry decides its shard's class only on the shard's active volume: on the active volume
/// the shard reads served with no row, and the same entry naming another volume leaves it silent with a row.
#[test]
fn an_owner_entry_decides_only_on_the_active_volume() {
    use super::observe::{entry, owner_of};
    use crate::failover::serving::State;
    let class = |name: &str| {
        let mut fixture = Fixture::new(3, 1);
        warm(&mut fixture, 12);
        let owner = owner_of(1, 3).get();
        let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
        let read = client
            .read::<ShardRecord>(Key::Shard(Shard::new(1).unwrap()))
            .unwrap();
        let serving = crate::failover::report::VolumeEntry {
            serving: Some(State::Serving),
            ..entry(
                name,
                1,
                read.value().generation.get(),
                read.value().attempts,
            )
        };
        let mut part = None;
        for at in 0..2 {
            for number in (1..=3).filter(|&n| n != owner) {
                fixture.publish(number, &[]);
            }
            fixture.publish(owner, &[serving]);
            let now = START + (200 + 10 * at) * S;
            part = Some(
                (fixture.zone)
                    .tick(Ok(fixture.directory()), &mut fixture.world, now)
                    .part,
            );
        }
        let part = part.unwrap();
        (
            class(&part, Class::Served),
            class(&part, Class::Silent),
            part.rows.len(),
        )
    };
    assert_eq!(class(volume(1).as_str()), (1, 0, 0));
    assert_eq!(class("vol-0a"), (0, 1, 1));
}

/// The status counts its store client's outcomes from the loop's construction: a client that tallied an
/// unavailable read before the loop took it reads no outcome on the loop's first ticks.
#[test]
fn store_outcomes_count_from_the_loop_s_construction() {
    use super::world::Recording;
    use crate::storage::store::sim::Arm as StoreArm;
    let mut fixture = Fixture::new(3, 1);
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let mut prior = Reconciler::new(Client::open(recording, MemLog::default()).unwrap());
    fixture.store.schedule(StoreArm::Unavailable);
    assert!(
        prior
            .read::<ShardRecord>(Key::Shard(Shard::new(1).unwrap()))
            .is_err()
    );
    assert_eq!(
        prior
            .store_state()
            .1
            .total(crate::storage::store::Tallied::Unavailable),
        1
    );
    fixture.zone = crate::failover::zone_loop::ZoneLoop::new(prior, fixture.zone.bounds.clone());
    let part = tick(&mut fixture, START).part;
    assert_eq!(part.store.outcomes, [0; 4]);
}

/// The survey's warm-up hold reaches the part's flags: the first tick reads warm-up, and a tick after warm-up reads
/// every source complete and every hold clear.
#[test]
fn the_warm_up_hold_reaches_the_part_flags() {
    use crate::failover::report::status::Flags;
    let mut fixture = Fixture::new(3, 1);
    let first = tick(&mut fixture, START).part.flags;
    warm(&mut fixture, 12);
    let after = tick(&mut fixture, START + 200 * S).part.flags;
    let complete = Flags {
        reports: true,
        instances: true,
        volumes: true,
        store: true,
        ..Flags::default()
    };
    assert_eq!(after, complete);
    assert!(first.warm_up, "the first tick holds for warm-up");
    assert_eq!(first.store, complete.store);
}

/// STALE-SERVING through the tick: after a takeover raises the shard record's tenure, the predecessor's last serving
/// report, held unchanged, ages out before it counts, so every tick reads no stale entry; the same entry in reports
/// that keep advancing counts once it has been observed stale for longer than the fresh window.
/// A failed directory read preserves the preceding tick's stale count and oldest dwell. Subsequent ticks match the
/// uninterrupted run on both metrics.
#[test]
fn a_predecessor_s_last_serving_report_ages_out_before_it_counts() {
    use super::observe::{entry, owner_of};
    use crate::failover::serving::State;
    use crate::failover::zone_loop::sources::Unreachable;
    let stale = |advancing: bool, outage: Option<usize>| {
        let mut fixture = Fixture::new(3, 1);
        warm(&mut fixture, 12);
        let owner = owner_of(1, 3).get();
        let key = Key::Shard(Shard::new(1).unwrap());
        let mut client = Client::open(
            fixture.store.clone(),
            crate::storage::store::sim::MemLog::default(),
        )
        .unwrap();
        let read = client.read::<ShardRecord>(key).unwrap();
        let generation = read.value().generation.get();
        let serving = crate::failover::report::VolumeEntry {
            serving: Some(State::Serving),
            ..entry(volume(1).as_str(), 1, generation, read.value().attempts)
        };
        tick(&mut fixture, START + 200 * S);
        fixture.publish(owner, &[serving]);
        let mut counts = Vec::new();
        let mut now = START + 210 * S;
        let _ = (fixture.zone).tick(Ok(fixture.directory()), &mut fixture.world, now);
        let read = client.read::<ShardRecord>(key).unwrap();
        client.bump(&read).unwrap();
        for tick in 0..8 {
            now += 10 * S;
            for number in (1..=3).filter(|&n| n != owner) {
                fixture.publish(number, &[]);
            }
            if advancing {
                fixture.publish(owner, &[serving]);
            }
            let directory = match outage == Some(tick) {
                true => Err(Unreachable),
                false => Ok(fixture.directory()),
            };
            let part = (fixture.zone).tick(directory, &mut fixture.world, now).part;
            counts.push((part.stale_serving, part.stale_oldest_us));
        }
        counts
    };
    assert_eq!(stale(false, None), [(0, None); 8], "a held report ages out");
    let fresh = Fixture::new(3, 1).zone.bounds.fresh_us();
    assert_eq!(
        fresh,
        30 * S,
        "the dwell passes the fresh window on the fifth tick"
    );
    let dwelled = |tick: u64| (1, Some(tick * 10 * S));
    let mut advancing = vec![(0, None); 4];
    advancing.extend((4..8).map(dwelled));
    assert_eq!(
        stale(true, None),
        advancing,
        "a report that keeps claiming the lower tenure counts once its dwell passes the fresh window"
    );
    for outage in [2, 4, 6] {
        let mut expected = advancing.clone();
        expected[outage] = advancing[outage - 1];
        assert_eq!(
            stale(true, Some(outage)),
            expected,
            "a tick without its directory reads the count and the dwell of the tick ahead of it (tick {outage})"
        );
    }
}

/// The silent gauge at its bounds. A host reads silent while its one accepted report sets its baseline, and not
/// silent from the report after it. A host whose last report advance lies exactly the fresh window back still
/// reads fresh, and one microsecond later it reads silent.
#[test]
fn a_host_reads_silent_before_its_second_report_and_past_the_fresh_window() {
    use crate::failover::report::Members;
    let mut fixture = Fixture::new(3, 1);
    let silent = |fixture: &mut Fixture, publishing: &[u64], now_us: u64| {
        for &number in publishing {
            fixture.publish(number, &[]);
        }
        let directory = Ok(fixture.directory());
        let part = fixture
            .zone
            .tick(directory, &mut fixture.world, now_us)
            .part;
        part.hosts.silent
    };
    let of_three = |used| Members::Known { used, limit: 3 };
    assert_eq!(
        silent(&mut fixture, &[1, 2, 3], START),
        of_three(3),
        "each host's first report is its baseline"
    );
    assert_eq!(
        silent(&mut fixture, &[1, 2, 3], START + 10 * S),
        of_three(0)
    );
    let fresh = fixture.zone.bounds.fresh_us();
    let last = START + 10 * S;
    assert_eq!(
        silent(&mut fixture, &[1, 3], last + fresh),
        of_three(0),
        "an advance exactly the fresh window back is fresh"
    );
    assert_eq!(silent(&mut fixture, &[1, 3], last + fresh + 1), of_three(1));
}

/// A census slot that the plan counts in flight reads by its exposure while a later survey state, here the owner
/// read unknown, withholds its step: past the standby target, with the owner's fresh report serving the shard, the
/// part counts it `past` and lists its served row, as it does for the twin with no census slot, so the
/// no-standby-past-target alarm sees both.
#[test]
fn a_held_census_slot_under_a_later_state_reads_by_its_exposure() {
    let part = |slot: bool| {
        let mut fixture = roomy_fixture(4, 1);
        let shard = Shard::new(1).unwrap();
        if slot {
            let bounds = *fixture.zone.bounds.bounds();
            let population = Population {
                cap: fixture.zone.bounds.config().population_cap,
            };
            reconciler(&fixture.store)
                .reserve(
                    &StandbyGate::qualified(),
                    &population,
                    &bounds,
                    ZONE,
                    shard,
                    crate::storage::store_tests::target_now(&fixture.store, shard),
                    &roomy(host(4)),
                    |_| None,
                    |_, _, _| false,
                )
                .unwrap();
        }
        let target = fixture.zone.bounds.config().standby_target_us;
        warm(&mut fixture, target / (10 * S) + 2);
        let read = Client::open(fixture.store.clone(), MemLog::default())
            .unwrap()
            .read::<ShardRecord>(Key::Shard(shard))
            .unwrap();
        let record = *read.value();
        let owner = record.owner.get();
        let serving = VolumeEntry {
            serving: Some(crate::failover::serving::State::Serving),
            phase: Some(crate::failover::report::Phase::Serving),
            ..entry(
                volume(1).as_str(),
                1,
                record.generation.get(),
                record.attempts,
            )
        };
        for number in 1..=fixture.hosts {
            let entries = if number == owner { &[serving][..] } else { &[] };
            fixture.publish(number, entries);
        }
        let at = fixture
            .world
            .instances
            .iter()
            .position(|listed| listed.instance == crate::failover::sim::instance(owner));
        fixture.world.instances.remove(at.unwrap());
        let now_us = START + target + 30 * S;
        let tick = fixture
            .zone
            .tick(Ok(fixture.directory()), &mut fixture.world, now_us);
        let row = tick.survey.status().shards[0];
        assert_eq!(row.state, ShardState::OwnerUnknown, "slot {slot}");
        assert!(row.overdue, "slot {slot}");
        assert_eq!(tick.survey.plan().inflight, 0, "slot {slot}");
        tick.part
    };
    for slot in [true, false] {
        let part = part(slot);
        assert_eq!(class(&part, Class::Served), 1, "slot {slot}");
        assert_eq!(part.standby, [0, 0, 0, 1, 0], "slot {slot}");
        let rows: Vec<_> = part
            .rows
            .iter()
            .map(|row| (row.class, row.standby))
            .collect();
        assert_eq!(rows, [(Class::Served, Standby::Past)], "slot {slot}");
    }
}

/// Every store read of a tick can answer while a shard stays unread: a listed shard with a census slot and no shard
/// record reads silent, its standby unknown and one store-unavailable blocker beside a store flag that reads true. Its
/// twin with no census slot reads fresh and needs no standby: the part's standby counts hold shard 1's enrollment and
/// nothing else.
#[test]
fn a_census_slot_with_no_record_reads_unread_beside_a_whole_store_read() {
    let part = |slot: bool| {
        let mut fixture = roomy_fixture(4, 1);
        let mut listing = fixture.listing.clone().unwrap();
        listing.shards = super::directory::listing(4, 2).shards;
        fixture.listing = Some(listing);
        if slot {
            let source = roomy_fixture(4, 2);
            let bounds = *source.zone.bounds.bounds();
            let population = Population {
                cap: source.zone.bounds.config().population_cap,
            };
            reconciler(&source.store)
                .reserve(
                    &StandbyGate::qualified(),
                    &population,
                    &bounds,
                    ZONE,
                    Shard::new(2).unwrap(),
                    crate::storage::store_tests::target_now(&source.store, Shard::new(2).unwrap()),
                    &roomy(host(4)),
                    |_| None,
                    |_, _, _| false,
                )
                .unwrap();
            let key = Key::Standbys(ZONE);
            let census = Client::open(source.store.clone(), MemLog::default())
                .unwrap()
                .read_census(key, &None)
                .unwrap();
            let mut owner = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
            owner.create(key, census.value().clone()).unwrap();
        }
        warm(&mut fixture, 12);
        let tick = tick(&mut fixture, START + 200 * S);
        (tick.survey.status().shards[1], tick.part)
    };
    let (row, unread) = part(true);
    assert_eq!(
        (row.state, row.blocker),
        (
            ShardState::Unobserved(crate::failover::zone_loop::observe::Source::Store(
                crate::storage::store::StoreError::Absent
            )),
            Some(Blocker::StoreUnavailable)
        )
    );
    assert!(unread.flags.store, "every store read answered");
    assert_eq!(unread.blockers[Blocker::StoreUnavailable.position()], 1);
    assert_eq!(
        unread.standby[4], 1,
        "the unread shard's standby reads unknown"
    );
    assert_eq!(class(&unread, Class::Silent), 2);
    let (row, initial) = part(false);
    assert_eq!(row.state, ShardState::Initial);
    assert!(initial.flags.store);
    assert_eq!(initial.blockers.iter().sum::<u32>(), 0);
    assert_eq!(initial.standby, [0, 1, 0, 0, 0]);
    assert_eq!(class(&initial, Class::Fresh), 1);
}

/// The catalog row that counts a shard whose enrollment has stood past the stuck bound.
const ENROLLING_PAST: &str = "enrolling-past-stuck-bound";

/// The loop time of the first status tick of the enrollment tests, after the fixture's warm-up surveys. No status is
/// built before it, so a shard that reads `enrolling` on it starts its enrollment run there.
const ENROLLING_FROM: u64 = START + 200 * S;

/// The count `enrolling-past-stuck-bound` reads from `part`, sealed and accepted as one status.
fn enrolling_past(part: &ZonePart) -> u64 {
    let signal = crate::failover::report::alarm_tests::signal_on_part(ENROLLING_PAST, part);
    signal.as_u64().expect("a count")
}

/// A warmed roomy zone of four hosts whose store holds `shards` shards and whose directory lists shard 1 alone,
/// with the loop's `attach_stuck_us`. Shard 1's record names host 3 standby, with a live attach of the active
/// volume, no enrolled pair and no census entry, so the standby is the one host the shard reserves. Its exposure
/// clock opens at `START`, the first survey. No tick's plan is actuated here: each tick's plan admits the standby's
/// reservation again, and no enrollment lands unless the test writes it.
fn unenrolled_named(shards: u32) -> (Fixture, u64) {
    let mut fixture = roomy_fixture(4, shards);
    designate_unenrolled(&fixture, 1, host(3));
    let mut listing = fixture.listing.clone().unwrap();
    listing.shards.truncate(1);
    fixture.listing = Some(listing);
    warm(&mut fixture, 12);
    let stuck_us = fixture.zone.bounds.config().attach_stuck_us;
    (fixture, stuck_us)
}

/// The exposure of shard `number`'s row in `tick` when the row reads `Enrolling` for a standby need; the row
/// otherwise.
fn enrolling_exposure(tick: &Tick, number: u32) -> Result<u64, String> {
    let rows = &tick.survey.status().shards;
    let row = rows.iter().find(|row| row.shard.get() == number);
    let row = row.ok_or_else(|| format!("no row of shard {number}: {rows:?}"))?;
    let enrolling = matches!(
        row.state,
        ShardState::Enrolling {
            need: crate::failover::standbys::Need::Standby,
            ..
        }
    );
    match (enrolling, row.exposure_us) {
        (true, Some(exposure_us)) => Ok(exposure_us),
        _ => Err(format!("{row:?}")),
    }
}

/// A shard with no census entry whose named standby holds a stuck unenrolled attach reads `enrolling` from the
/// reservation each tick's plan admits for that standby. Once it has read so for longer than `attach_stuck_us` the
/// part counts it among the shards enrolling past the stuck bound and `enrolling-past-stuck-bound` fires on that
/// status, while `no-standby-past-target`, which counts a shard that reads `past`, stays silent on it.
#[test]
fn a_named_standby_s_enrollment_past_the_stuck_bound_fires_its_row() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::zone_loop::plan::Step;
    use crate::failover::zone_loop::status::EnrollPhase;
    let (mut fixture, stuck_us) = unenrolled_named(1);
    let first = tick(&mut fixture, ENROLLING_FROM).part;
    assert_eq!(first.standby, [0, 1, 0, 0, 0]);
    assert_eq!(enrolling_past(&first), 0);
    let now_us = ENROLLING_FROM + stuck_us + 10 * S;
    let past = tick(&mut fixture, now_us);
    let row = past.survey.status().shards[0];
    let reserved = ShardState::Enrolling {
        need: crate::failover::standbys::Need::Standby,
        phase: EnrollPhase::Unreserved,
        host: host(3),
    };
    assert_eq!(row.state, reserved);
    let reserves =
        |step: &Step| matches!(step, Step::Reserve { host: named, .. } if *named == host(3));
    assert!(past.survey.plan().steps.iter().any(reserves));
    let entry = Client::open(fixture.store.clone(), MemLog::default())
        .unwrap()
        .read::<VolumeRecord>(Key::Volume(volume(1)))
        .unwrap();
    let entry = (volume(1), entry.value().live(host(3)).unwrap());
    let stuck = fixture.zone.stuck(past.survey.observation(), now_us);
    assert!(stuck.contains(&entry), "the standby's entry: {stuck:?}");
    assert!(row.overdue, "past the standby target too");
    assert_eq!(past.part.standby, [0, 1, 0, 0, 0]);
    assert_eq!(enrolling_past(&past.part), 1);
    let parts = [first, past.part.clone()];
    assert_eq!(fired_on_parts(ENROLLING_PAST, &parts), 1);
    assert_eq!(fired_on_parts("no-standby-past-target", &parts), 0);
}

/// Up to the stuck bound the same enrollment counts nothing: on its first tick, past the standby target, and on
/// the tick `attach_stuck_us` after the first, each part reads the shard `enrolling`, counts no shard enrolling
/// past the bound, and `enrolling-past-stuck-bound` stays silent over them, also where the shard's exposure, which
/// opened before the enrollment, is already past the bound. The next tick counts one and fires the row once; the
/// two counts are the row's clean and control values.
#[test]
fn an_enrollment_up_to_the_stuck_bound_counts_nothing_and_fires_no_row() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    let (mut fixture, stuck_us) = unenrolled_named(1);
    let target_us = fixture.zone.bounds.config().standby_target_us;
    assert!(target_us + 10 * S < stuck_us);
    let mut parts = Vec::new();
    for stood_us in [0, target_us + 10 * S, stuck_us] {
        let tick = tick(&mut fixture, ENROLLING_FROM + stood_us);
        let exposure_us = ENROLLING_FROM + stood_us - START;
        assert_eq!(enrolling_exposure(&tick, 1), Ok(exposure_us));
        assert_eq!(tick.part.standby, [0, 1, 0, 0, 0]);
        assert_eq!(enrolling_past(&tick.part), 0, "after {stood_us}");
        parts.push(tick.part);
    }
    assert!(ENROLLING_FROM + stuck_us - START > stuck_us);
    assert_eq!(fired_on_parts(ENROLLING_PAST, &parts), 0);
    let past = tick(&mut fixture, ENROLLING_FROM + stuck_us + 10 * S).part;
    let counts = Twin {
        fault: enrolling_past(&past) as u32,
        clean: enrolling_past(&parts[2]) as u32,
    };
    assert_eq!(counts, controls::enrolling_past_stuck_bound());
    parts.push(past);
    assert_eq!(fired_on_parts(ENROLLING_PAST, &parts), 1);
}

#[test]
fn a_named_standby_s_attachment_missing_past_the_stuck_bound_fires_the_enrolling_row() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::zone_loop::status::EnrollPhase;
    let mut fixture = roomy_fixture(4, 1);
    fixture.waiting = true;
    warm(&mut fixture, 12);
    designate_all(&mut fixture);
    let stuck_us = fixture.zone.bounds.config().attach_stuck_us;
    let listed = tick(&mut fixture, ENROLLING_FROM);
    let row = listed.survey.status().shards[0];
    assert_eq!((row.state, row.exposure_us), (ShardState::Protected, None));
    assert_eq!(listed.part.standby, [1, 0, 0, 0, 0]);
    fixture
        .world
        .detach(volume(1), super::directory::instance(3));
    let from = ENROLLING_FROM + 10 * S;
    let omitted = tick(&mut fixture, from).part;
    assert_eq!(omitted.standby, [0, 1, 0, 0, 0]);
    assert_eq!(enrolling_past(&omitted), 0);
    let past = tick(&mut fixture, from + stuck_us + 10 * S);
    let requesting = ShardState::Enrolling {
        need: crate::failover::standbys::Need::Standby,
        phase: EnrollPhase::Recorded,
        host: host(3),
    };
    let row = past.survey.status().shards[0];
    assert_eq!(row.state, requesting);
    assert_eq!(row.exposure_us, Some(stuck_us + 10 * S));
    assert_eq!(enrolling_past(&past.part), 1);
    let parts = [listed.part, omitted, past.part];
    assert_eq!(fired_on_parts(ENROLLING_PAST, &parts), 1);
}

/// An enrollment that lands clears the count: once the standby's own host enrolls its pair for the live attach, the
/// next tick reads the shard `Protected` with its exposure clock closed and a named standby, counts no shard
/// enrolling past the bound, and `enrolling-past-stuck-bound`, which fired on the status before the enrollment,
/// does not fire on the status after it.
#[test]
fn an_enrollment_that_lands_clears_the_count_past_the_stuck_bound() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    let (mut fixture, stuck_us) = unenrolled_named(1);
    let first = tick(&mut fixture, ENROLLING_FROM).part;
    let past = tick(&mut fixture, ENROLLING_FROM + stuck_us + 10 * S).part;
    assert_eq!(enrolling_past(&past), 1);
    super::deploy::enroll_standbys(&mut fixture);
    let landed = tick(&mut fixture, ENROLLING_FROM + stuck_us + 20 * S);
    let row = landed.survey.status().shards[0];
    assert_eq!((row.state, row.exposure_us), (ShardState::Protected, None));
    assert_eq!(landed.part.standby, [1, 0, 0, 0, 0]);
    assert_eq!(enrolling_past(&landed.part), 0);
    let parts = [first, past, landed.part.clone()];
    assert_eq!(
        fired_on_parts(ENROLLING_PAST, &parts),
        1,
        "the status before the enrollment fires alone"
    );
    assert_eq!(fired_on_parts(ENROLLING_PAST, &[landed.part]), 0);
}

/// A shard that reads `enrolling` for another reason inside the bound is not counted beside one past it. Shard 2,
/// whose record names no standby, enters the directory 300 s after shard 1's first status, so its start reserves a
/// candidate from then on. On the tick that counts shard 1 both shards read `enrolling` and the part counts shard 1
/// alone; once shard 2's own enrollment has stood past the bound the part counts both.
#[test]
fn a_shard_enrolling_inside_the_stuck_bound_is_not_counted_beside_one_past_it() {
    let (mut fixture, stuck_us) = unenrolled_named(2);
    assert_eq!(enrolling_past(&tick(&mut fixture, ENROLLING_FROM).part), 0);
    let mut listing = fixture.listing.clone().unwrap();
    listing.version += 1;
    listing.shards = super::directory::listing(4, 2).shards;
    fixture.listing = Some(listing);
    let listed_us = ENROLLING_FROM + 300 * S;
    let listed = tick(&mut fixture, listed_us);
    assert_eq!(enrolling_exposure(&listed, 2), Ok(0));
    assert_eq!(listed.part.standby, [0, 2, 0, 0, 0]);
    let past = tick(&mut fixture, ENROLLING_FROM + stuck_us + 10 * S);
    assert!(enrolling_exposure(&past, 1).is_ok() && enrolling_exposure(&past, 2).is_ok());
    assert_eq!(past.part.standby, [0, 2, 0, 0, 0]);
    assert_eq!(enrolling_past(&past.part), 1, "shard 1 alone");
    let both = tick(&mut fixture, listed_us + stuck_us + 10 * S);
    assert_eq!(both.part.standby, [0, 2, 0, 0, 0]);
    assert_eq!(enrolling_past(&both.part), 2);
}

/// An enrollment that starts late in a long exposure counts from its own start. Under the operator's zone hold the
/// plan reserves no candidate for a shard whose record names no standby, so the shard reads by its exposure,
/// `within` and then `past`, and counts nothing past the stuck bound, where `no-standby-past-target` fires. Once
/// the hold ends the plan reserves a candidate and the shard reads `enrolling` with an exposure past the bound: it
/// counts nothing on that tick or `attach_stuck_us` after it, and counts on the tick after that.
#[test]
fn an_enrollment_that_starts_late_in_a_long_exposure_counts_from_its_own_start() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    let mut fixture = roomy_fixture(4, 1);
    warm(&mut fixture, 12);
    let stuck_us = fixture.zone.bounds.config().attach_stuck_us;
    let hold = |fixture: &mut Fixture, on: bool| {
        let mut listing = fixture.listing.clone().unwrap();
        listing.version += 1;
        listing.zone_hold = on;
        fixture.listing = Some(listing);
    };
    hold(&mut fixture, true);
    let within = tick(&mut fixture, ENROLLING_FROM).part;
    assert_eq!(within.standby, [0, 0, 1, 0, 0]);
    let held = tick(&mut fixture, START + stuck_us + 100 * S).part;
    assert_eq!(held.standby, [0, 0, 0, 1, 0]);
    assert_eq!(enrolling_past(&held), 0, "a shard that reads past");
    let held = [within, held];
    assert_eq!(fired_on_parts("no-standby-past-target", &held), 1);
    assert_eq!(fired_on_parts(ENROLLING_PAST, &held), 0);
    hold(&mut fixture, false);
    let started_us = START + stuck_us + 110 * S;
    let mut parts = Vec::new();
    for stood_us in [0, stuck_us] {
        let tick = tick(&mut fixture, started_us + stood_us);
        let exposure_us = started_us + stood_us - START;
        assert_eq!(enrolling_exposure(&tick, 1), Ok(exposure_us));
        assert!(exposure_us > stuck_us);
        assert_eq!(tick.part.standby, [0, 1, 0, 0, 0]);
        assert_eq!(enrolling_past(&tick.part), 0, "after {stood_us}");
        parts.push(tick.part);
    }
    let past = tick(&mut fixture, started_us + stuck_us + 10 * S).part;
    assert_eq!(enrolling_past(&past), 1);
    parts.push(past);
    assert_eq!(fired_on_parts(ENROLLING_PAST, &parts), 1);
}

#[test]
fn a_single_reach_owner_past_its_window_reads_recovering_with_its_row_through_the_tick() {
    use super::observe::{entry, owner_of};
    use crate::failover::report::status::ExceptionRow;
    let mut fixture = Fixture::new(3, 1);
    warm(&mut fixture, 12);
    let key = Key::Shard(Shard::new(1).unwrap());
    let reach = crate::storage::store_tests::instance_reach;
    crate::host::duties::tests::rewrite::<ShardRecord>(&fixture.store, key, reach);
    let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    let read = *client.read::<ShardRecord>(key).unwrap().value();
    let named = entry(volume(1).as_str(), 1, read.generation.get(), read.attempts);
    let owner = owner_of(1, 3).get();
    let (mut ticked, mut read_at) = (Vec::new(), Vec::new());
    crate::host::serve::record_tests::entries_across_an_expiry(|at_us, real| {
        let published = VolumeEntry {
            volume: named.volume,
            shard: named.shard,
            tenure: named.tenure,
            ..real
        };
        for number in (1..=3).filter(|&n| n != owner) {
            fixture.publish(number, &[]);
        }
        fixture.publish(owner, &[published]);
        let now_us = START + 200 * S + at_us;
        let directory = Ok(fixture.directory());
        let part = fixture
            .zone
            .tick(directory, &mut fixture.world, now_us)
            .part;
        let classes = (class(&part, Class::Served), class(&part, Class::Recovering));
        ticked.push(at_us);
        read_at.push((classes, part.rows));
    });
    let row = |age_us| ExceptionRow {
        shard: Shard::new(1).unwrap(),
        class: Class::Recovering,
        standby: Standby::Unneeded,
        age_us,
    };
    assert!(ticked[1] < ticked[2], "the second refused tick is later");
    let expected = [
        ((1, 0), vec![]),
        ((0, 1), vec![row(0)]),
        ((0, 1), vec![row(ticked[2] - ticked[1])]),
        ((1, 0), vec![]),
    ];
    assert_eq!(read_at, expected);
}

/// The store fails shard 2's volume read by its request index in `answered`, an earlier tick's read log.
/// The returned keys are the tick's reads behind the failed one. The schedule counts every store request and the
/// log counts reads, so the index names the failed read only while the tick's reads are all the store received.
fn tick_failing_volume_2(fixture: &mut Fixture, answered: &[Key], now_us: u64) -> (Tick, Vec<Key>) {
    use crate::storage::store::sim::Arm;
    let companion = Key::Volume(volume(2));
    let at = answered.iter().position(|key| *key == companion);
    let at = at.expect("the earlier tick read shard 2's volume record");
    for _ in 0..at {
        fixture.store.schedule(Arm::Pass);
    }
    fixture.store.schedule(Arm::Unavailable);
    let before = super::loss::reads(&fixture.world).len();
    let asked = fixture.store.0.borrow().asked();
    let failed = tick(fixture, now_us);
    let reads = super::loss::reads(&fixture.world)[before..].to_vec();
    let asked = fixture.store.0.borrow().asked() - asked;
    assert_eq!(
        u64::try_from(reads.len()),
        Ok(asked),
        "the tick's logged reads are every request the store received"
    );
    assert_eq!(
        reads.get(at),
        Some(&companion),
        "the request that failed is shard 2's volume read: {reads:?}"
    );
    assert!(
        reads[..at].contains(&Key::Shard(Shard::new(2).unwrap())),
        "shard 2's record read stands ahead of the failed read: {reads:?}"
    );
    (failed, reads[at + 1..].to_vec())
}

#[test]
fn the_budgets_read_the_directory_s_shards_and_leave_out_a_shard_whose_volume_read_fails() {
    use crate::failover::records::ATTEMPTS_MAX;
    use crate::failover::report::Members;
    use crate::failover::zone_loop::observe::Source;
    use crate::storage::store::StoreError;
    let bumped = |fixture: &Fixture, shard: u32, times: u32| {
        let mut owner = super::observe::owner(&fixture.store);
        for _ in 0..times {
            let read = owner.read::<ShardRecord>(Key::Shard(Shard::new(shard).unwrap()));
            owner.bump(&read.unwrap()).unwrap();
        }
    };
    let attempts = |fixture: &Fixture, shard: u32| {
        let key = Key::Shard(Shard::new(shard).unwrap());
        let read = super::observe::owner(&fixture.store).read::<ShardRecord>(key);
        u64::from(read.unwrap().value().attempts)
    };
    let known = |used: u64| Members::Known {
        used,
        limit: u64::from(ATTEMPTS_MAX),
    };
    let made = |listed: u32| {
        let mut fixture = Fixture::new(3, 3);
        bumped(&fixture, 2, 2);
        bumped(&fixture, 3, 5);
        fixture.listing = Some(super::directory::listing(3, listed));
        warm(&mut fixture, 12);
        fixture
    };
    let mut every = made(3);
    let (one, two, three) = (
        attempts(&every, 1),
        attempts(&every, 2),
        attempts(&every, 3),
    );
    assert!(one < two && two < three, "premise: {one}, {two}, {three}");
    let before = super::loss::reads(&every.world).len();
    let whole = tick(&mut every, START + 200 * S).part;
    assert_eq!(
        whole.budgets.attempts,
        known(three),
        "every shard listed: the highest attempt counter of the three records"
    );
    let reads = super::loss::reads(&every.world)[before..].to_vec();
    tick(&mut every, START + 210 * S);
    tick(&mut every, START + 220 * S);
    bumped(&every, 3, 1);
    let raised = attempts(&every, 3);
    assert_eq!(raised, three + 1, "premise");
    let (holed, behind) = tick_failing_volume_2(&mut every, &reads, START + 230 * S);
    assert!(!holed.part.flags.store, "the store flag reads false");
    assert_eq!(
        holed.part.budgets.attempts,
        known(raised),
        "shard 3, listed behind the shard whose read failed, still reaches the budget"
    );
    let third = [
        Key::Volume(volume(3)),
        Key::Replacement(Shard::new(3).unwrap()),
    ];
    assert!(
        third.iter().all(|key| behind.contains(key)),
        "shard 3's volume record and receipt are read behind the failed read: {behind:?}"
    );
    let mut fixture = made(2);
    let before = super::loss::reads(&fixture.world).len();
    let listed = tick(&mut fixture, START + 210 * S).part;
    assert!(listed.flags.store, "every store read answered");
    assert_eq!(
        listed.budgets.attempts,
        known(two),
        "shard 3 unlisted: its record, the store's highest, reaches no budget"
    );
    let reads = super::loss::reads(&fixture.world)[before..].to_vec();
    let record = reads
        .iter()
        .position(|key| *key == Key::Shard(Shard::new(2).unwrap()));
    let companion = reads.iter().position(|key| *key == Key::Volume(volume(2)));
    let (record, companion) = (record.unwrap(), companion.unwrap());
    assert!(
        record < companion,
        "the volume read follows its shard record's"
    );
    assert!(!reads.contains(&Key::Shard(Shard::new(3).unwrap())));
    tick(&mut fixture, START + 220 * S);
    let (failed, _) = tick_failing_volume_2(&mut fixture, &reads, START + 230 * S);
    let row = failed.survey.status().shards[1];
    assert_eq!(
        (row.state, row.blocker),
        (
            ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
            Some(Blocker::StoreUnavailable)
        ),
        "shard 2's volume read failed behind its shard record's"
    );
    assert!(!failed.part.flags.store, "the store flag reads false");
    assert_eq!(
        failed.part.budgets.attempts,
        known(one),
        "the shard whose companion read failed is left out of the budgets for the tick"
    );
    assert_eq!(
        (failed.part.budgets.generation, failed.part.budgets.lsn),
        (listed.budgets.generation, listed.budgets.lsn),
        "the other two budgets stay known beside it"
    );
    let again = tick(&mut fixture, START + 240 * S).part;
    assert!(again.flags.store);
    assert_eq!(
        again.budgets.attempts,
        known(two),
        "a complete tick counts the record again"
    );
}

/// The LSN budget through `ZoneLoop::tick`, over stored shard records that each name a checkpoint and hold one
/// suffix. Shard 1's chain ends one LSN below the edge of `budget-lsn`, `ceil(9 * (LSN_LIMIT + 1) / 10)`, shard 2's
/// at the edge and shard 3's at `LSN_LIMIT + 1`, the end of a spent sequence. With every shard listed the budget
/// reads `LSN_LIMIT + 1` of `LSN_LIMIT + 1` and the row fires. With shard 3 unlisted its record reaches no budget:
/// the budget reads the edge and the row fires. On a tick whose read of shard 2's volume record fails, shard 2 is
/// left out: the budget reads shard 1's end, one LSN below the edge, and the row stays silent. The next complete
/// tick reads the edge again, and over the three ticks the row fires once.
/// With every shard listed, a tick reads shard 3's records after shard 2's volume read fails, and the budget still
/// reads `LSN_LIMIT + 1`.
#[test]
fn the_lsn_budget_reads_the_highest_chain_end_of_the_listed_shards_and_its_row_fires_from_the_edge()
{
    use crate::failover::records::{Ancestry, NamedCheckpoint, Record, Suffix};
    use crate::failover::report::Members;
    use crate::failover::report::alarm_tests::fired_on_parts;
    const ROW: &str = "budget-lsn";
    let limit = crate::storage::LSN_LIMIT + 1;
    let edge = (limit * 9).div_ceil(10);
    let chained = |fixture: &Fixture, shard: u32, end: u64| {
        let key = Key::Shard(Shard::new(shard).unwrap());
        let read = super::observe::owner(&fixture.store).read::<ShardRecord>(key);
        let mut record = *read.unwrap().value();
        let generation = u32::try_from(record.generation.get()).unwrap();
        let session = crate::net::ownership::session_of(generation, 2);
        record.checkpoint = Some(NamedCheckpoint {
            slot: 0,
            session,
            capture: 1,
            units: 1,
        });
        record.cut = end - 8;
        let suffix = Suffix {
            session,
            start: end - 8,
            certified: end - 8,
            end,
        };
        record.ancestry = Ancestry::new(&[suffix]).unwrap();
        let stored = record.encode();
        assert_eq!(ShardRecord::decode(&stored), Ok(record), "premise");
        super::loss::overwrite(&fixture.store, key, stored);
    };
    let known = |used: u64| Members::Known { used, limit };
    let made = |listed: u32| {
        let mut fixture = Fixture::new(3, 3);
        chained(&fixture, 1, edge - 1);
        chained(&fixture, 2, edge);
        chained(&fixture, 3, limit);
        fixture.listing = Some(super::directory::listing(3, listed));
        warm(&mut fixture, 12);
        fixture
    };
    let fired = |parts: &[ZonePart]| fired_on_parts(ROW, parts);
    let mut every = made(3);
    let before = super::loss::reads(&every.world).len();
    let whole = tick(&mut every, START + 200 * S).part;
    assert_eq!(whole.budgets.lsn, known(limit), "a spent chain: ratio 1");
    assert_eq!(fired(std::slice::from_ref(&whole)), 1, "at ratio 1");
    let reads = super::loss::reads(&every.world)[before..].to_vec();
    tick(&mut every, START + 210 * S);
    tick(&mut every, START + 220 * S);
    let (holed, behind) = tick_failing_volume_2(&mut every, &reads, START + 230 * S);
    assert!(!holed.part.flags.store, "shard 2's volume read failed");
    assert_eq!(
        holed.part.budgets.lsn,
        known(limit),
        "shard 3, listed behind the shard whose read failed, still reaches the budget"
    );
    let third = [
        Key::Volume(volume(3)),
        Key::Replacement(Shard::new(3).unwrap()),
    ];
    assert!(
        third.iter().all(|key| behind.contains(key)),
        "shard 3's volume record and receipt are read behind the failed read: {behind:?}"
    );
    let mut fixture = made(2);
    let before = super::loss::reads(&fixture.world).len();
    let listed = tick(&mut fixture, START + 210 * S).part;
    assert!(listed.flags.store, "every store read answered");
    assert_eq!(
        listed.budgets.lsn,
        known(edge),
        "shard 3 unlisted: its chain end, the store's highest, reaches no budget"
    );
    assert_eq!(fired(std::slice::from_ref(&listed)), 1, "at the edge");
    let reads = super::loss::reads(&fixture.world)[before..].to_vec();
    tick(&mut fixture, START + 220 * S);
    let (failed, _) = tick_failing_volume_2(&mut fixture, &reads, START + 230 * S);
    let failed = failed.part;
    assert!(!failed.flags.store, "shard 2's volume read failed");
    assert_eq!(
        failed.budgets.lsn,
        known(edge - 1),
        "the shard whose companion read failed is left out: shard 1's end stands"
    );
    assert_eq!(fired(std::slice::from_ref(&failed)), 0, "one LSN below");
    let again = tick(&mut fixture, START + 240 * S).part;
    assert!(again.flags.store);
    assert_eq!(again.budgets.lsn, known(edge), "a complete tick");
    assert_eq!(
        fired(&[listed, failed, again]),
        1,
        "the incomplete tick below the edge neither fires nor ends the run"
    );
}

#[test]
fn a_volume_that_stays_lost_fires_volume_lost_once_through_failed_volume_listings() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let failed = [3, 6, 7, 10, 11, 12];
    let mut parts = Vec::new();
    for step in 0..16 {
        fixture.world.faults.volumes = failed.contains(&step);
        let part = tick(&mut fixture, START + (200 + step * 10) * S).part;
        assert_eq!(part.flags.volumes, !failed.contains(&step), "step {step}");
        parts.push(part);
    }
    let lost: Vec<u32> = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    assert_eq!(lost, [0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
    assert_eq!(fired_on_parts("volume-lost", &parts), 1);
}

#[test]
fn a_failed_volume_listing_reads_the_volume_flag_alone_false() {
    use crate::failover::report::alarm_tests::{fired_on_parts, window_of};
    let mut unread = Fixture::new(3, 2);
    let mut read = Fixture::new(3, 2);
    warm(&mut unread, 12);
    warm(&mut read, 12);
    unread.world.faults.volumes = true;
    let (mut failed, mut listed) = (Vec::new(), Vec::new());
    for at in 0..window_of("volumes-unread") as u64 {
        let now_us = START + (200 + at * 10) * S;
        let fault = tick(&mut unread, now_us).part;
        let clean = tick(&mut read, now_us).part;
        let twin = Twin {
            fault: fault.flags.volumes,
            clean: clean.flags.volumes,
        };
        assert_eq!(twin, controls::volumes_unread(), "tick {at}");
        assert_eq!(sources(&fault), [true, true, false, true], "tick {at}");
        failed.push(fault);
        listed.push(clean);
    }
    assert_eq!(fired_on_parts("volumes-unread", &failed[1..]), 0);
    assert_eq!(fired_on_parts("volumes-unread", &failed), 1);
    assert_eq!(fired_on_parts("volumes-unread", &listed), 0);
    for row in ["sources-unread", "instances-unread", "volume-lost"] {
        assert_eq!(fired_on_parts(row, &failed), 0, "{row}");
    }
}

#[test]
fn a_second_volume_lost_behind_a_failed_listing_fires_volume_lost_again() {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let warning = super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Warning);
    let lost_counts = |recovers: bool| -> (Vec<u32>, usize) {
        let mut fixture = Fixture::new(3, 2);
        warm(&mut fixture, 12);
        fixture.world.volume(volume(1), super::observe::error());
        let mut parts = Vec::new();
        for step in 0..6 {
            fixture.world.faults.volumes = step == 2;
            if step == 3 {
                fixture.world.volume(volume(2), super::observe::error());
                if recovers {
                    fixture.world.volume(volume(1), warning);
                }
            }
            let part = tick(&mut fixture, START + (200 + step * 10) * S).part;
            assert!(part.flags.store, "step {step}: the store reads complete");
            parts.push(part);
        }
        let lost = (parts.iter())
            .map(|part| part.volumes[health_at(Some(Health::Lost))])
            .collect();
        (lost, fired_on_parts("volume-lost", &parts))
    };
    assert_eq!(lost_counts(true), (vec![0, 1, 1, 0, 1, 1], 2));
    assert_eq!(lost_counts(false), (vec![0, 1, 1, 1, 2, 2], 2));
}

/// The restarted `ZoneLoop` confirms the loss again while the volume remains in state `error`.
/// Starts a new loop over the fixture's store and bounds, with an empty memory, as a restarted reconciler does.
fn restart_loop(fixture: &mut Fixture) {
    let recording = Recording {
        inner: AsReconciler(fixture.store.clone()),
        log: fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    let bounds = fixture.zone.bounds.clone();
    fixture.zone = crate::failover::zone_loop::ZoneLoop::new(Reconciler::new(client), bounds);
}

#[test]
fn a_volume_that_stays_lost_across_a_restart_of_the_loop_fires_volume_lost_once_for_each_run() {
    use crate::failover::report::alarm_tests::controls::{Step, sealed};
    use crate::failover::report::alarm_tests::{Deltas, catalog, evaluate, row};
    use crate::failover::report::status::health_at;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let (mut steps, mut lost) = (Vec::new(), Vec::new());
    for run in 0..2 {
        if run == 1 {
            restart_loop(&mut fixture);
            steps.push(Step::StatusBoot(2));
        }
        for step in 0..6 {
            let part = tick(&mut fixture, START + (200 + run * 200 + step * 10) * S).part;
            assert_eq!(part.tick, [13, 1][run as usize] + step, "run {run}");
            assert!(
                part.flags.volumes && part.flags.store,
                "run {run} step {step}"
            );
            lost.push(part.volumes[health_at(Some(Health::Lost))]);
            steps.push(Step::Status(vec![part]));
        }
    }
    assert_eq!(lost, [0, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1]);
    let (inputs, refused) = sealed(&steps);
    assert_eq!((inputs.len(), refused), (12, vec![]));
    let fired = evaluate(&row(&catalog(), "volume-lost"), &inputs, Deltas::ResetAware);
    assert_eq!(fired.len(), 2);
    let mut undelivered = inputs;
    undelivered.remove(6);
    let fired = evaluate(
        &row(&catalog(), "volume-lost"),
        &undelivered,
        Deltas::ResetAware,
    );
    assert_eq!(
        fired.len(),
        1,
        "the evaluator accepted no status of the second run that counts none lost"
    );
}

fn lost_counts_across_refused_directories(
    refused: &[u64],
    succession: bool,
    (before, under): (VolumeCondition, VolumeCondition),
) -> (Vec<u32>, usize) {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    use crate::failover::zone_loop::sources::Unreachable;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), before);
    let mut changed = super::directory::listing(fixture.hosts, fixture.shards);
    changed.zone_hold = !changed.zone_hold;
    let mut parts = Vec::new();
    for step in 0..12 {
        for number in 1..=fixture.hosts {
            fixture.publish(number, &[]);
        }
        let held = refused.contains(&step);
        if refused.first() == Some(&step) {
            fixture.world.volume(volume(1), under);
        }
        fixture.listing = (held && succession).then(|| changed.clone());
        let directory = match held && !succession {
            true => Err(Unreachable),
            false => Ok(fixture.directory()),
        };
        let now_us = START + (200 + step * 10) * S;
        let part = (fixture.zone)
            .tick(directory, &mut fixture.world, now_us)
            .part;
        assert_eq!(part.flags.store, !held, "step {step}");
        parts.push(part);
    }
    let lost = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    (lost, fired_on_parts("volume-lost", &parts))
}

#[test]
fn a_volume_that_stays_lost_fires_volume_lost_once_through_ticks_whose_directory_the_loop_refused()
{
    let lost = (super::observe::error(), super::observe::error());
    for succession in [false, true] {
        for refused in [&[4][..], &[4, 5], &[4, 5, 6]] {
            let counted = lost_counts_across_refused_directories(refused, succession, lost);
            let expected: Vec<u32> = (0..12).map(|step| u32::from(step > 0)).collect();
            assert_eq!(
                counted,
                (expected, 1),
                "one volume, lost on every tick, refused on {refused:?} (succession {succession})"
            );
        }
    }
}

#[test]
fn a_volume_that_changes_state_under_a_refused_directory_counts_by_the_listings_behind_it() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let error = super::observe::error();
    let warning = super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Warning);
    for succession in [false, true] {
        let left = lost_counts_across_refused_directories(&[4, 5], succession, (error, warning));
        assert_eq!(
            left,
            (vec![0, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0], 1),
            "a volume that left state `error` under the refusal counts through it and leaves the count on the \
             first listing behind it (succession {succession})"
        );
        let healthy = super::observe::in_use();
        let turned = lost_counts_across_refused_directories(&[4, 5], succession, (healthy, error));
        assert_eq!(
            turned,
            (vec![0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1], 1),
            "a volume that turned lost under the refusal (succession {succession})"
        );
    }
}

#[test]
fn a_volume_a_complete_listing_shows_recovered_under_a_failed_store_read_confirms_its_next_loss_anew()
 {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    use crate::storage::store::sim::Arm;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    let error = super::observe::error();
    let shown = [error, error, super::observe::in_use(), error, error];
    let mut parts = Vec::new();
    for (step, condition) in (0..).zip(shown) {
        fixture.world.volume(volume(1), condition);
        let unread = step == 2;
        if unread {
            fixture.store.schedule(Arm::Unavailable);
        }
        let part = tick(&mut fixture, START + (200 + step * 10) * S).part;
        assert_eq!(
            (part.flags.volumes, part.flags.store),
            (true, !unread),
            "step {step}"
        );
        parts.push(part);
    }
    let lost: Vec<u32> = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    assert_eq!(lost, [0, 1, 0, 0, 1]);
    assert_eq!(fired_on_parts("volume-lost", &parts), 2);
}

#[test]
fn a_volume_a_complete_listing_shows_in_state_error_under_a_failed_store_read_stays_counted_behind_it()
 {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    use crate::storage::store::sim::Arm;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let mut now_us = START + 200 * S;
    let mut parts = Vec::new();
    for step in 0..6 {
        let unread = step == 2;
        if unread {
            fixture.store.schedule(Arm::Unavailable);
        }
        now_us += if step == 3 { 25 * S } else { 10 * S };
        let part = tick(&mut fixture, now_us).part;
        assert_eq!(
            (part.flags.volumes, part.flags.store),
            (true, !unread),
            "step {step}"
        );
        parts.push(part);
    }
    let lost: Vec<u32> = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    assert_eq!(
        lost,
        [0, 1, 1, 1, 1, 1],
        "step 2 reads no shard beside a complete listing that shows the volume in state `error`, and counts the \
         kept volume; step 3 starts 25 s behind it, so its listing starts the error run anew and the shard reads \
         impaired"
    );
    assert_eq!(fired_on_parts("volume-lost", &parts), 1);
}

fn lost_counts_across_late_ticks(late: &[u64]) -> (Vec<u32>, usize) {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let mut now_us = START + 200 * S;
    let mut parts = Vec::new();
    for step in 0..12 {
        now_us += if late.contains(&step) { 25 * S } else { 10 * S };
        parts.push(tick(&mut fixture, now_us).part);
    }
    let lost = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    (lost, fired_on_parts("volume-lost", &parts))
}

#[test]
fn a_volume_that_stays_lost_fires_volume_lost_once_through_ticks_that_start_outside_the_listing_gap()
 {
    let runs: Vec<(Vec<u32>, usize)> = [&[4][..], &[4, 6, 8], &[4, 5, 6]]
        .iter()
        .map(|late| lost_counts_across_late_ticks(late))
        .collect();
    let fired: Vec<usize> = runs.iter().map(|(_, fired)| *fired).collect();
    assert_eq!(
        fired,
        [1, 1, 1],
        "one volume, in state `error` on every tick, with late ticks [4], [4, 6, 8] and [4, 5, 6]: the lost \
         counts and firings read {runs:?}"
    );
}

fn lost_counts_across_unreached_ticks(unreached: &[u64]) -> (Vec<u32>, usize) {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::health_at;
    use crate::storage::store::sim::Arm;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let mut parts = Vec::new();
    for step in 0..12 {
        let down = unreached.contains(&step);
        fixture.world.faults.volumes = down;
        if down {
            fixture.store.schedule(Arm::Unavailable);
        }
        let part = tick(&mut fixture, START + (200 + step * 10) * S).part;
        assert_eq!(part.flags.store, !down, "step {step}");
        assert_eq!(part.flags.volumes, !down, "step {step}");
        parts.push(part);
    }
    let lost = (parts.iter())
        .map(|part| part.volumes[health_at(Some(Health::Lost))])
        .collect();
    (lost, fired_on_parts("volume-lost", &parts))
}

#[test]
fn a_volume_that_stays_lost_fires_volume_lost_once_through_ticks_that_read_neither_the_store_nor_the_volumes()
 {
    let runs: Vec<(Vec<u32>, usize)> = [&[4][..], &[4, 5, 6], &[4, 7]]
        .iter()
        .map(|unreached| lost_counts_across_unreached_ticks(unreached))
        .collect();
    let fired: Vec<usize> = runs.iter().map(|(_, fired)| *fired).collect();
    assert_eq!(
        fired,
        [1, 1, 1],
        "one volume, in state `error` on every tick, with unreached ticks [4], [4, 5, 6] and [4, 7]: the lost \
         counts and firings read {runs:?}"
    );
}

#[test]
fn the_tick_behind_a_standstill_reads_the_shard_volume_impaired_and_plans_no_replacement_on_the_carried_count()
 {
    use crate::failover::report::status::health_at;
    use crate::failover::zone_loop::plan::Step;
    let mut fixture = Fixture::new(3, 2);
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), super::observe::error());
    let mut now_us = START + 200 * S;
    let mut read = Vec::new();
    for step in 0..6 {
        now_us += if step == 4 { 25 * S } else { 10 * S };
        let tick = tick(&mut fixture, now_us);
        let row = &tick.survey.status().shards[0];
        assert_eq!(row.shard, Shard::new(1).unwrap(), "step {step}");
        let replaces = (tick.survey.plan().steps.iter())
            .filter(|step| matches!(step, Step::Replace { .. }))
            .count();
        let counted = tick.part.volumes[health_at(Some(Health::Lost))];
        read.push((row.state == ShardState::VolumeImpaired, replaces, counted));
    }
    assert_eq!(
        read,
        [
            (true, 0, 0),
            (false, 1, 1),
            (false, 1, 1),
            (false, 1, 1),
            (true, 0, 1),
            (false, 1, 1),
        ],
        "(the shard reads `VolumeImpaired`, replacements planned, volumes counted lost) on each tick; tick 4 \
         starts 25 s behind tick 3"
    );
}

/// The catalog row that reads the age of a zone's oldest blocked run.
const BLOCKED_STUCK: &str = "blocked-stuck";

/// BLOCKED-RUN over the loop's own ticks, for a block the survey reads. Shard 1's volume lists impaired, its owner's
/// fresh reports hold a serving entry throughout, and one tick's volume listing fails. That tick leaves the volume's
/// health unjudged and reads the shard `Served` by its owner's entry, and the run stands through it: the age counts
/// from the first tick on every status and `blocked-stuck` fires once, on the first status that fills its window. A
/// builder that ends the run at any served reading starts the age anew there and fires nothing over these statuses.
/// A whole listing that shows the volume sound ends the run.
#[test]
fn an_impaired_volume_s_blocked_age_counts_through_a_failed_listing_and_tickets_once() {
    use crate::failover::report::alarm_tests::{fired_on_parts, window_of};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = super::observe::condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    let mut fixture = Fixture::new(3, 1);
    fixture.owners_serve = true;
    warm(&mut fixture, 12);
    fixture.world.volume(volume(1), impaired);
    let window = window_of(BLOCKED_STUCK);
    let unlisted = window as u64 / 2;
    let mut parts = Vec::new();
    for step in 0..=window as u64 {
        fixture.world.faults.volumes = step == unlisted;
        let part = tick(&mut fixture, START + (200 + step * 10) * S).part;
        let (read, listed) = match step == unlisted {
            true => (Class::Served, false),
            false => (Class::Blocked, true),
        };
        assert_eq!(
            (class(&part, read), part.flags.volumes),
            (1, listed),
            "step {step}"
        );
        assert_eq!(part.blocked_oldest_us, Some(step * 10 * S), "step {step}");
        parts.push(part);
    }
    assert_eq!(fired_on_parts(BLOCKED_STUCK, &parts[..window]), 0);
    assert_eq!(fired_on_parts(BLOCKED_STUCK, &parts), 1);
    fixture.world.volume(volume(1), super::observe::in_use());
    let sound = tick(&mut fixture, START + 2_000 * S).part;
    assert_eq!(class(&sound, Class::Served), 1);
    assert_eq!(sound.blocked_oldest_us, None);
}

/// BLOCKED-RUN over the loop's own ticks, for an owner's hold. The owner's reports hold a held entry, and on three
/// ticks, two inside the row's window and one behind its firing, a rerun shows in one of three ways: as the same
/// hold, as no entry, which reads `Silent`, or as a recovering one. In each the age counts from the hold's first
/// tick and `blocked-stuck` fires once over the standing hold. A builder that restarts the age at a change of class
/// fires nothing over the last two. A restarted loop holds no run: it reads no age until it reads the hold, and then
/// starts at zero.
#[test]
fn a_hold_s_blocked_age_counts_through_its_reruns_and_tickets_once_and_a_new_loop_starts_it_anew() {
    use crate::failover::report::Phase;
    use crate::failover::report::alarm_tests::{fired_on_parts, window_of};
    let window = window_of(BLOCKED_STUCK);
    for rerun in [Class::Blocked, Class::Silent, Class::Recovering] {
        let mut fixture = Fixture::new(3, 1);
        warm(&mut fixture, 12);
        let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
        let key = Key::Shard(Shard::new(1).unwrap());
        let read = *client.read::<ShardRecord>(key).unwrap().value();
        let owner = read.owner.get();
        let in_phase = |phase| VolumeEntry {
            phase: Some(phase),
            ..entry(volume(1).as_str(), 1, read.generation.get(), read.attempts)
        };
        let held = vec![in_phase(Phase::Held)];
        let shown = match rerun {
            Class::Silent => vec![],
            Class::Recovering => vec![in_phase(Phase::Recovering)],
            _ => held.clone(),
        };
        let read_at = |fixture: &mut Fixture, step: u64, entries: &[VolumeEntry]| {
            for number in 1..=3 {
                let own = if number == owner { entries } else { &[] };
                fixture.publish(number, own);
            }
            let now_us = START + (200 + step * 10) * S;
            let directory = Ok(fixture.directory());
            let zone = &mut fixture.zone;
            zone.tick(directory, &mut fixture.world, now_us).part
        };
        let mut parts = Vec::new();
        for step in 0..=window as u64 + 30 {
            let (entries, expected) = match step {
                30 | 60 | 100 => (&shown, rerun),
                _ => (&held, Class::Blocked),
            };
            let part = read_at(&mut fixture, step, entries);
            assert_eq!(class(&part, expected), 1, "{rerun:?}, step {step}");
            let age_us = Some(step * 10 * S);
            assert_eq!(part.blocked_oldest_us, age_us, "{rerun:?}, step {step}");
            parts.push(part);
        }
        assert_eq!(fired_on_parts(BLOCKED_STUCK, &parts[..window]), 0);
        assert_eq!(fired_on_parts(BLOCKED_STUCK, &parts[..=window]), 1);
        assert_eq!(fired_on_parts(BLOCKED_STUCK, &parts), 1, "{rerun:?}");
        restart_loop(&mut fixture);
        let ages = [200, 201, 202].map(|step| {
            let part = read_at(&mut fixture, step, &held);
            (class(&part, Class::Blocked), part.blocked_oldest_us)
        });
        assert_eq!(ages, [(0, None), (1, Some(0)), (1, Some(10 * S))]);
    }
}
