//! The named standby takes over during an owner restart subject to one [`Fault`]. The composed agents fixture runs
//! the standby wait and tenure against the same store, media and reservation table as the owner, and the owner's
//! agent turns at each standby period. The owner's incarnation then continues and its supervisor starts it again.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;
use crate::failover::evidence::Registrant;
use crate::host::agent_composed_tests::succeed_beside;
use crate::storage::IO_UNIT;

const AFTER_US: u64 = 2 * BACKOFF_CAP_US;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Request(u64),
    Reading(u32),
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Try {
    /// One takeover at the laid step, once the standby's agent has sent a nomination, over every standby period
    /// the fixture gives it.
    #[default]
    Once,
    /// A takeover of one standby period at the laid step of each start, once the standby's agent has sent a
    /// nomination, until one runs.
    EachStart,
    /// [`Try::EachStart`] from the run's first start.
    Forced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Took {
    Served {
        periods: u64,
        exit: Exit,
        served: Vec<(u8, Option<Vec<u8>>)>,
    },
    Unwound(String, u64),
}

#[derive(Clone, PartialEq, Eq)]
struct Stood {
    media: Vec<u8>,
    table: (Vec<Registrant>, u8),
    issuers: Vec<Pair>,
    shard: ShardRecord,
    commits: Vec<(String, usize)>,
}

fn stored_shard(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let item = (store.current(&Key::Shard(shard()))).expect("the store holds the shard record");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

fn stood(store: &Shared, media: &Media, registry: &Control) -> Stood {
    let shard = stored_shard(store);
    let registry = registry.borrow();
    let store = store.0.borrow();
    let commits = (store.keys())
        .map(|key| (format!("{key:?}"), store.commit_count(key)))
        .collect();
    Stood {
        media: media.borrow().clone(),
        table: (registry.entries.clone(), registry.rtype),
        issuers: registry.issuers.clone(),
        shard,
        commits,
    }
}

fn region_of(unit: u64) -> String {
    use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT, ROOT_UNITS};
    let layout = crate::storage::warm_sim::layout();
    let (slots, slot_units) = (u64::from(layout.slots), u64::from(layout.slot_units));
    let slots_end = FIRST_SLOT_UNIT + slots * slot_units;
    if unit < ROOT_UNITS {
        format!("root:{unit}")
    } else if unit == ACTIVATION_UNIT {
        "activation".to_owned()
    } else if unit < slots_end {
        let at = unit - FIRST_SLOT_UNIT;
        format!("slot{}.unit{}", at / slot_units, at % slot_units)
    } else if unit < layout.units {
        format!("delta:{}", unit - slots_end)
    } else {
        format!("payload:{}", unit - layout.units)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Differed {
    units: Vec<String>,
    table: Option<String>,
    /// The reservation commands issued, and those of the old owner among them.
    commands: (usize, usize),
    shard: Option<String>,
    commits: Vec<String>,
}

fn differences(before: &Stood, after: &Stood, own: Pair) -> Differed {
    let units: Vec<String> = (before.media.chunks(IO_UNIT))
        .zip(after.media.chunks(IO_UNIT))
        .zip(0_u64..)
        .filter(|((old, new), _)| old != new)
        .map(|(_, unit)| region_of(unit))
        .collect();
    let table = (before.table != after.table).then(|| {
        format!(
            "{} -> {}",
            table_of(&before.table, own),
            table_of(&after.table, own)
        )
    });
    let issued = &after.issuers[before.issuers.len()..];
    let by_owner = issued.iter().filter(|pair| **pair == own).count();
    let shard = (before.shard != after.shard).then(|| {
        format!(
            "owner {} E {} -> owner {} E {}",
            named(before.shard.owner),
            { before.shard.attempts },
            named(after.shard.owner),
            { after.shard.attempts }
        )
    });
    let mut commits = Vec::new();
    for (key, count) in &after.commits {
        let earlier = (before.commits.iter()).find(|(at, _)| at == key);
        let earlier = earlier.map_or(0, |(_, count)| *count);
        if earlier != *count {
            commits.push(format!("{key}: {earlier} -> {count}"));
        }
    }
    Differed {
        units,
        table,
        commands: (issued.len(), by_owner),
        shard,
        commits,
    }
}

fn table_of((entries, rtype): &(Vec<Registrant>, u8), own: Pair) -> String {
    let rows: Vec<String> = (entries.iter())
        .map(|entry| {
            let who = if entry.pair == own {
                "owner"
            } else if entry.pair == c_pair() {
                "standby"
            } else {
                "another"
            };
            format!("{who}{}", if entry.holder { "*" } else { "" })
        })
        .collect();
    format!("[{}] type {rtype}", rows.join(" "))
}

fn named(host: Host) -> &'static str {
    if host == c_host() {
        "standby"
    } else if host == crate::failover::restart::tests::host() {
        "owner"
    } else {
        "another"
    }
}

fn message_of(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else {
        "an unwind with another payload".to_owned()
    }
}

#[derive(Default)]
struct Laying {
    took: Option<Took>,
    /// The zero-based start the takeover ran in.
    laid: Option<usize>,
    ahead: Option<Stood>,
    behind: Option<Stood>,
    /// The old owner's store reads and writes behind the takeover.
    asked: (u64, u64),
    /// The owner agent's turns and unhealthy turns at the takeover.
    turned: (u64, u64),
    mode: Try,
    tries: u64,
}

struct Taken {
    run: Looped,
    took: Option<Took>,
    laid: Option<usize>,
    /// The differences the takeover made, and the differences between its end and the run's end.
    by_takeover: Differed,
    behind: Differed,
    asked: (u64, u64),
    /// The owner agent's turns behind the takeover and the unhealthy ones among them.
    turned: (u64, u64),
    end: ShardRecord,
    tries: u64,
}

/// `taker` returns the step that runs the standby's takeover as the run's [`Try`] states.
fn taker(
    world: &World,
    hosting: &Rc<RefCell<Hosting>>,
    state: &Rc<RefCell<Laying>>,
) -> Rc<dyn Fn(usize)> {
    let (store, registry) = (world.store.clone(), world.registry.clone());
    let media = world.media.clone().expect("the warm volume's media");
    let (hosting, state) = (Rc::clone(hosting), Rc::clone(state));
    Rc::new(move |start| {
        if state.borrow().took.is_some() {
            return;
        }
        let mut hosting = hosting.borrow_mut();
        let mode = state.borrow().mode;
        if mode != Try::Forced && hosting.standby.nominations.get() == 0 {
            return;
        }
        let one_period = mode != Try::Once;
        let ahead = stood(&store, &media, &registry);
        let Hosting {
            agent,
            standby,
            now,
            record,
            ..
        } = &mut *hosting;
        let placement = composed::placement();
        let periods = Cell::new(0_u64);
        let mut beside = |at: u64, standby: &mut Standby| {
            periods.set(periods.get() + 1);
            if one_period && periods.get() > 1 {
                std::panic::panic_any("no witness in one period");
            }
            let stored = stored_shard(&store);
            if stored != *record {
                composed::resync(&mut standby.agent, &store, at);
                *record = stored;
            }
            let records = [stored_shard(&store)];
            let synced = Synced {
                records: &records,
                placement: &placement,
            };
            let inputs = Turn {
                sync: Some(synced),
                clock: clock(at),
                ..Turn::NONE
            };
            let out = agent.turn(at, inputs);
            let beats = composed::beats_to(&out, c_host());
            standby.inbound.borrow_mut().extend(beats);
            *now = at;
        };
        let succeeded = catch_unwind(AssertUnwindSafe(|| {
            succeed_beside(&store, &media, &registry, standby, &mut beside)
        }));
        let took = match succeeded {
            Ok(succeeded) => Took::Served {
                exit: succeeded.exit,
                served: succeeded.served,
                periods: periods.get(),
            },
            Err(payload) => Took::Unwound(message_of(&*payload), periods.get()),
        };
        if one_period && matches!(took, Took::Unwound(..)) {
            hosting.standby.waiting.set(false);
            state.borrow_mut().tries += 1;
            return;
        }
        hosting.until_us = hosting.now + AFTER_US;
        let mut state = state.borrow_mut();
        state.took = Some(took);
        state.laid = Some(start);
        state.ahead = Some(ahead);
        state.behind = Some(stood(&store, &media, &registry));
        state.turned = (hosting.read.turns, hosting.read.unhealthy_turns);
    })
}

fn taking(fault: Fault, at: At) -> Taken {
    taking_under(
        fault,
        at,
        (own_terms(), GRACES * RESTART_GRACE_US),
        Try::Once,
    )
}

fn taking_under(fault: Fault, at: At, (policy, span_us): (Policy, u64), mode: Try) -> Taken {
    let state = Rc::new(RefCell::new(Laying::default()));
    state.borrow_mut().mode = mode;
    let laying = Rc::clone(&state);
    let mut lay = move |world: &World, hosting: &Rc<RefCell<Hosting>>, start: usize| {
        if start == 0 {
            hosting.borrow_mut().until_us = span_us;
        }
        let take = taker(world, hosting, &laying);
        let (on_request, on_reading) = (Rc::clone(&take), take);
        let requested = Rc::clone(&laying);
        Laid {
            requesting: Some(Box::new(move |count, request| {
                let mut state = requested.borrow_mut();
                if state.took.is_some() {
                    match request {
                        Request::Write(..) => state.asked.1 += 1,
                        Request::Read(_) | Request::Device(_) => state.asked.0 += 1,
                    }
                }
                drop(state);
                if at == At::Request(count) {
                    on_request(start);
                }
            })),
            reading: Some(Box::new(move |count| {
                if at == At::Reading(count) {
                    on_reading(start);
                }
            })),
            ..Laid::default()
        }
    };
    let (run, (end, read)) = looping_under(fault, policy, DECLARED, &mut lay, |world, hosting| {
        let media = world.media.as_ref().expect("the warm volume's media");
        (
            stood(&world.store, media, &world.registry),
            hosting.read.clone(),
        )
    });
    let mut state = state.borrow_mut();
    let (ahead, behind) = (state.ahead.take(), state.behind.take());
    let by_takeover = match (&ahead, &behind) {
        (Some(ahead), Some(behind)) => differences(ahead, behind, own()),
        _ => Differed::default(),
    };
    let behind = behind.map_or_else(Differed::default, |behind| {
        differences(&behind, &end, own())
    });
    let (turns, unhealthy) = state.turned;
    Taken {
        run,
        took: state.took.take(),
        laid: state.laid.take(),
        by_takeover,
        behind,
        asked: state.asked,
        turned: (read.turns - turns, read.unhealthy_turns - unhealthy),
        end: end.shard,
        tries: state.tries,
    }
}

fn retained_set() -> Vec<(u8, Option<Vec<u8>>)> {
    (1..=4).map(|n| (n, Some(retained(n)))).collect()
}

/// The spans between two rises of the attempt count in a row, in detector windows.
#[derive(Debug, Default, PartialEq, Eq)]
struct Gaps {
    bumps: usize,
    shortest: u64,
    longest: u64,
    /// The gaps in which the standby's agent sent a nomination.
    nominated: usize,
    /// The count of such gaps by the window behind the bump of the gap's first nomination.
    firsts: BTreeMap<u64, usize>,
}

fn gaps_of(read: &Read) -> Gaps {
    let mut gaps = Gaps {
        bumps: read.bumps_us.len(),
        shortest: u64::MAX,
        ..Gaps::default()
    };
    let mut sent = read.nominations_us.iter().peekable();
    for pair in read.bumps_us.windows(2) {
        let (bump, next) = (pair[0], pair[1]);
        let length = (next - bump) / H;
        gaps.shortest = gaps.shortest.min(length);
        gaps.longest = gaps.longest.max(length);
        while sent.next_if(|at| **at < bump).is_some() {}
        if let Some(first) = sent.peek().filter(|at| ***at < next) {
            gaps.nominated += 1;
            *gaps.firsts.entry((**first - bump) / H).or_default() += 1;
        }
    }
    gaps
}

/// Asserts that the takeover of `taken` served the retained set, that the record names the standby owner with no
/// standby, that the media, the reservation table and the store stand at the run's end as the takeover left them,
/// and that the old owner's start ended deposed, held or `own_exit` and its next start waits unnamed.
fn opened(name: &str, taken: &Taken, own_exit: Option<&Exit>) {
    let Some(Took::Served {
        exit,
        served,
        periods,
    }) = &taken.took
    else {
        panic!("{name}: the takeover ended {:?}", taken.took);
    };
    assert_eq!((exit, served), (&Exit::Stopped, &retained_set()), "{name}");
    assert!((1..=5).contains(periods), "{name}: {periods} periods");
    assert_eq!(
        (taken.end.owner, taken.end.standby),
        (c_host(), None),
        "{name}"
    );
    assert_eq!(
        taken.by_takeover.shard.is_some(),
        taken.by_takeover.table.is_some(),
        "{name}"
    );
    let behind = &taken.behind;
    let unwritten = Differed {
        commands: behind.commands,
        ..Differed::default()
    };
    assert_eq!(*behind, unwritten, "{name}");
    assert!(
        behind.commands.0 <= 1 && behind.commands.0 == behind.commands.1,
        "{name}: {behind:?}"
    );
    assert!(taken.asked.1 <= 1, "{name}: {:?}", taken.asked);
    let laid = taken.laid.expect(name);
    let later = &taken.run.starts[laid..];
    assert!(later.len() <= 1, "{name}: {later:?}");
    for start in later {
        let ended = matches!(start.exit, Exit::Deposed | Exit::Held { .. });
        assert!(ended || Some(&start.exit) == own_exit, "{name}: {start:?}");
    }
    assert_eq!(taken.run.waits, Some(Role::Unnamed), "{name}");
    assert_eq!(taken.turned.1, 0, "{name}: {:?}", taken.turned);
}

fn opens_at_each_step(fault: Fault, requests: u64, readings: u32) {
    let own_exit = (loops().into_iter())
        .find(|(of, ..)| *of == fault)
        .map(|(_, exit, _)| exit);
    let steps = (1..=requests)
        .map(At::Request)
        .chain((1..=readings).map(At::Reading));
    for at in steps {
        let taken = taking(fault, at);
        opened(&format!("{fault:?} {at:?}"), &taken, own_exit.as_ref());
    }
}

#[test]
fn the_standby_opens_the_volume_at_each_step_of_a_looping_start_that_ends_behind_its_bump() {
    opens_at_each_step(Fault::VolumeAttachRefuses, 11, 1);
    opens_at_each_step(Fault::TurnUnwinds, 11, 3);
}

#[test]
fn the_standby_opens_the_volume_at_each_step_of_a_looping_start_whose_store_lane_fails() {
    opens_at_each_step(Fault::LaneFailsToStart, 11, 17);
}

#[test]
fn the_standby_opens_the_volume_at_each_step_of_a_looping_start_that_ends_ahead_of_its_bump() {
    opens_at_each_step(Fault::VetRefuses, 2, 1);
}

#[test]
fn the_standby_opens_the_volume_at_each_step_of_a_start_that_ends_held() {
    opens_at_each_step(Fault::DriverAttachRefuses, 4, 1);
    opens_at_each_step(Fault::ClockUntrusted, 11, 11);
}

#[test]
fn the_comparison_reads_a_media_unit_a_table_row_a_command_the_record_and_a_commit() {
    let world = World::warm(false);
    let media = world.media.as_ref().expect("the warm volume's media");
    let before = stood(&world.store, media, &world.registry);
    assert_eq!(differences(&before, &before, own()), Differed::default());
    let payload = usize::try_from(crate::storage::warm_sim::layout().units).expect("a unit count");
    media.borrow_mut()[payload * IO_UNIT] ^= 1;
    let mut registry = world.registry.borrow_mut();
    registry.entries.push(registrant(c_pair(), 9, false));
    registry.issuers.push(own());
    drop(registry);
    rewrite(&world.store, |record| ShardRecord {
        standby: None,
        ..record
    });
    let after = stood(&world.store, media, &world.registry);
    let differed = differences(&before, &after, own());
    assert_eq!(differed.units, ["payload:0"]);
    assert!(differed.table.is_some(), "{differed:?}");
    assert_eq!(differed.commands, (1, 1));
    assert!(differed.shard.is_some(), "{differed:?}");
    assert_eq!(differed.commits.len(), 1, "{differed:?}");
}

/// The fifth start of an owner whose fault clears behind four starts would serve. The standby takes the volume
/// from it at a step inside the windows in which the host reads unhealthy, and leaves it at a later step.
#[test]
fn a_fifth_start_that_would_serve_is_taken_over_inside_its_unhealthy_windows_alone() {
    let fault = Fault::Clears(4);
    for reading in [6, 12, 18] {
        let taken = taking(fault, At::Reading(reading));
        opened(&format!("reading {reading}"), &taken, None);
        let laid = taken.laid.expect("a laid takeover");
        assert_eq!(
            (laid, &taken.run.starts[laid].exit),
            (4, &Exit::Deposed),
            "reading {reading}"
        );
    }
    for reading in [19, 60] {
        let taken = taking(fault, At::Reading(reading));
        let Some(Took::Unwound(message, periods)) = &taken.took else {
            panic!("reading {reading}: the takeover ended {:?}", taken.took);
        };
        assert!(
            message.contains("no takeover"),
            "reading {reading}: {message}"
        );
        assert_eq!(*periods, 49, "reading {reading}");
        assert_eq!(taken.by_takeover, Differed::default(), "reading {reading}");
        assert_eq!(
            (taken.end.owner, taken.end.standby),
            (crate::failover::restart::tests::host(), Some(c_host())),
            "reading {reading}"
        );
        let served = taken.run.starts.iter().skip(4);
        assert!(served.clone().count() > 1, "reading {reading}");
        assert!(
            served.clone().all(|start| start.exit == Exit::Stopped),
            "reading {reading}"
        );
        assert_eq!(taken.run.waits, None, "reading {reading}");
    }
}

/// A policy whose every backoff is `windows` detector windows, with the run's span of 4,000 windows.
fn backing_off(windows: u64) -> (Policy, u64) {
    let terms = Terms {
        backoff_us: windows * H,
        ..terms(windows * H)
    };
    let policy = Policy::new(terms, None).expect("terms inside the grace");
    (policy, 4_000 * H)
}

/// Each start of the refused volume attach commits its bump and ends inside one detector window, so a backoff of
/// `n` windows leaves `n + 1` windows between two bumps. The standby's agent sends its first nomination four
/// windows behind a bump. Under a backoff of three windows it sends none in 1,000 bumps while the owner's host
/// reads unhealthy. A takeover tried at each start takes one window itself, so it runs under a backoff of two
/// windows and finds no witness. Under a backoff of four windows the agent sends a nomination in each gap, and
/// the takeover tried at the next start opens the volume.
#[test]
fn a_loop_whose_bumps_fall_closer_than_five_detector_windows_is_never_nominated() {
    let fault = Fault::VolumeAttachRefuses;
    let close = taking_under(fault, At::Never, backing_off(3), Try::Once);
    let gaps = gaps_of(&close.run.read);
    assert_eq!((gaps.shortest, gaps.longest), (4, 4), "{gaps:?}");
    assert_eq!((gaps.bumps, gaps.nominated), (1_000, 0), "{gaps:?}");
    let read = &close.run.read;
    assert!(read.nominations_us.is_empty(), "no nomination");
    assert!(read.unhealthy_turns > 3_900, "{}", read.unhealthy_turns);
    assert_eq!(close.end.attempts, 4 + 1_000);

    let tried = taking_under(fault, At::Request(1), backing_off(2), Try::Forced);
    assert_eq!(tried.took, None);
    assert_eq!(tried.tries, tried.run.starts.len() as u64);
    assert!(tried.tries > 900, "{}", tried.tries);
    assert_eq!(tried.end.owner, crate::failover::restart::tests::host());

    let apart = taking_under(fault, At::Never, backing_off(4), Try::Once);
    let gaps = gaps_of(&apart.run.read);
    assert_eq!((gaps.shortest, gaps.longest), (5, 5), "{gaps:?}");
    // The first four starts stand below the loop rule's count.
    assert_eq!(gaps.nominated, gaps.bumps - 5, "{gaps:?}");
    assert_eq!(gaps.firsts, BTreeMap::from([(4, gaps.nominated)]));

    let taken = taking_under(fault, At::Request(1), backing_off(4), Try::EachStart);
    assert_eq!(taken.tries, 0);
    opened("a backoff of four windows", &taken, None);
}

#[path = "incarnation_long_recovery_tests.rs"]
mod long;
