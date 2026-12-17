//! The cases hold a tenure under FILL load while its suffix log refuses `History`, and read the pool's slots.
//!
//! A FILL whose publication the log refuses has written its payload, and its slot retires. Each case runs its
//! tenure under a storage whose volume carries watermarks, where the owner's maintenance returns a retired slot, and
//! the first case runs it again under the fixture's storage, whose volume names none and whose `maintain` refuses
//! `NotConfigured`. The states that hold a refusal are [`Refusing`]'s. The cut sweeps judge each restart by the
//! ledger's oracle of the roll sweeps.

use super::*;

/// The fixture's storage under watermarks: a headroom of eight units, four free slots and a retired allowance of
/// two units, the charge of two of the fixture's objects.
fn serviced() -> Storage<TestPlatform> {
    changed(|config| {
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: 8,
            min_free_slots: 4,
            retired_units: 2,
        });
    })
}

/// [`serviced`] with a retired allowance of sixteen units, over the headroom an owner of two PUTs then starts at.
fn allowing() -> Storage<TestPlatform> {
    changed(|config| {
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: 22,
            min_free_slots: 4,
            retired_units: 16,
        });
    })
}

/// What holds a tenure's suffix log at a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusing {
    /// A warm single-reach tenure whose roll requires a standby stands at its log's bound.
    Bound,
    /// A tenure that opened cold loses a Publish for each checkpoint slot, so its log is required and never opens.
    Cold,
    /// A rolling tenure whose store requests meet the fault schedule of its seed.
    Faults,
    /// A rolling tenure, which refuses from its roll's due round to its drain.
    Rolling,
    /// A rolling tenure whose duties' store requests go unanswered from its serving round of the first number for
    /// as many rounds as the second.
    Outage(u64, u64),
}

/// The capture ceiling with no time trigger: a tenure reaches its log's bound with checkpoint slots free.
const NEVER: u64 = 1 << 60;

/// The volume a tenure in `state` starts over. Each earlier tenure runs under the storage `make` builds.
fn before(
    state: Refusing,
    seed: u64,
    prior: usize,
    reach: Reached,
    make: Make,
) -> Result<Based, String> {
    let cold = |volume, acquire| Based {
        volume,
        held: Held::new(),
        choices: Choices::of(seed),
        fills: 0,
        acquire,
        shape: PLAIN,
    };
    match (state, reach) {
        (Refusing::Cold, Some(attached)) => Ok(cold(
            (single_store(reach_of(attached)), blank()),
            Start::Single,
        )),
        (Refusing::Cold, None) => {
            let (store, media, _) = crate::host::serve::tests::warm_volume_with(true);
            let refused = restart(&store, &media);
            let answer = fallen(&store, &media);
            if !matches!(refused, Opened::Short { .. }) || !answer.starts_with("Dropped") {
                return Err(format!("the damaged volume: {refused:?}, then {answer}"));
            }
            Ok(cold((store, media), Start::Owner))
        }
        (Refusing::Faults, _) => {
            let mut based = made(make, || based(seed, prior, reach))?;
            based.shape.faults = Some(seed);
            Ok(based)
        }
        (Refusing::Bound | Refusing::Rolling | Refusing::Outage(..), _) => {
            made(make, || based(seed, prior, reach))
        }
    }
}

/// One tenure in `state` over `based` under the storage `make` builds, which mutates until its log refused
/// `refusals` FILL publications and INVALIDATEs or it exits, cut at `cut` where one is given.
fn refusing(
    state: Refusing,
    based: &Based,
    make: Make,
    (refusals, ceiling): (u64, u64),
    cut: Option<(u64, u64)>,
) -> Result<Left, String> {
    let run = || made(make, || rolled(based, (refusals, ceiling), cut));
    match state {
        Refusing::Bound => with_plant(Plant::StandbyRequired, run),
        Refusing::Cold => standing(layout().slots, refusals, run),
        Refusing::Outage(from, rounds) => unanswered((from, rounds), run),
        Refusing::Faults | Refusing::Rolling => run(),
    }
}

/// One line of what the pool's ledger showed over `left`'s tenure.
fn pooled(left: &Left) -> String {
    let pool = &left.pool;
    let (first, last) = (pool.span.0.unwrap_or(left.rounds), pool.span.1);
    format!(
        "rounds {}..={} ledger {} ended {} History {} fills refused {} of {} bytes from round {first} to {last}; retired most {} last {} free least {:?} returned {} waited sum {} longest {}; reserves {:?}; resumed {}",
        left.first,
        left.rounds,
        left.acked.len(),
        left.ended,
        left.refused,
        pool.refused.0,
        pool.refused.1,
        pool.retired.0,
        pool.retired.1,
        pool.free,
        pool.returned,
        pool.waited.0,
        pool.waited.1,
        pool.reserves,
        pool.resumed,
    )
}

/// Cuts one tenure in `state` at every `stride`th round from the round of its first refused FILL publication to
/// its last round, `draws` landings a round, and judges each restart by [`marks_of`] under the storage `make`
/// builds. Returns the uncut tenure with the sweep's counts.
fn sweep_refusing(
    state: Refusing,
    (seed, prior): (u64, usize),
    reach: Reached,
    make: Make,
    roll: (u64, u64),
    (draws, stride): (u64, usize),
) -> Result<(Left, Rolls), String> {
    let based = before(state, seed, prior, reach, make)?;
    let whole = refusing(state, &based, make, roll, None)?;
    let mut rolls = Rolls::default();
    let Some(from) = whole.pool.span.0 else {
        return Ok((whole, rolls));
    };
    if draws == 0 {
        return Ok((whole, rolls));
    }
    for round in (from..=whole.rounds).step_by(stride) {
        let mut seen = Vec::new();
        for cut_seed in 0..draws {
            let cut = Some((round - whole.first, cut_seed));
            let left = refusing(state, &based, make, roll, cut)
                .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            let landing = (left.image.clone(), commits(&left.store));
            if seen.contains(&landing) {
                continue;
            }
            seen.push(landing);
            rolls.cuts += 1;
            let (line, marks) = made(make, || marks_of(&left, &based, cut_seed == 0, &mut rolls));
            let mut line = format!(
                "round {round} seed {cut_seed} waiting [{}] ledger {} durable {} History {} retired {} -> {line}",
                regions(&left.waiting),
                left.acked.len(),
                left.durable,
                left.refused,
                left.pool.retired.1,
            );
            if !marks.is_empty() {
                rolls.marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            rolls.lines.push(line);
        }
    }
    Ok((whole, rolls))
}

/// The `History` refusals a tenure of a committed case is held through.
const THROUGH: u64 = 60;

/// The most rounds a returned slot stood retired in a tenure whose owner is not draining: the owner's maintenance
/// rests ten rounds of this stage behind a call that found no work.
const REST: u64 = 12;

#[test]
fn under_watermarks_service_returns_each_slot_a_refused_fill_retired_and_with_none_the_pool_runs_out()
 {
    for (state, reach) in [
        (Refusing::Bound, Some(false)),
        (Refusing::Cold, Some(false)),
        (Refusing::Cold, None),
    ] {
        let name = format!("{state:?} {reach:?}");
        let based = before(state, 1, 1, reach, serviced).expect("the volume");
        let left = refusing(state, &based, serviced, (REFUSALS, SLOTS), None).expect("the tenure");
        assert_eq!(
            (left.ended.as_str(), left.refused),
            ("Stopped", REFUSALS),
            "{name}"
        );
        let pool = &left.pool;
        assert!(pool.refused.0 > 20, "{name}: {}", pooled(&left));
        assert!(
            pool.returned + pool.retired.1 >= pool.refused.0,
            "{name}: a refused FILL's slot stands neither returned nor retired: {}",
            pooled(&left)
        );
        assert!(
            pool.retired.0 <= 6 && pool.free >= Some(48),
            "{name}: {}",
            pooled(&left)
        );
        assert!(pool.waited.1 <= REST, "{name}: {}", pooled(&left));
        assert!(
            pool.reserves
                .get("RetiredPressure")
                .is_some_and(|refused| *refused > 0),
            "{name}: {}",
            pooled(&left)
        );
        assert!(
            !pool.reserves.contains_key("CleanReserve"),
            "{name}: {}",
            pooled(&left)
        );

        let narrow = pool.refused.0;

        let based = before(state, 1, 1, reach, allowing).expect("the volume");
        let left = refusing(state, &based, allowing, (REFUSALS, SLOTS), None).expect("the tenure");
        let pool = &left.pool;
        assert!(pool.reserves.is_empty(), "{name}: {}", pooled(&left));
        assert!(
            pool.refused.0 > narrow && pool.waited.1 <= REST,
            "{name}: {}",
            pooled(&left)
        );
        assert!(
            pool.returned + pool.retired.1 >= pool.refused.0,
            "{name}: {}",
            pooled(&left)
        );

        let based = before(state, 1, 1, reach, plain_storage).expect("the volume");
        let left =
            refusing(state, &based, plain_storage, (REFUSALS, SLOTS), None).expect("the tenure");
        assert_eq!(
            (left.ended.as_str(), left.refused),
            ("Stopped", REFUSALS),
            "{name}"
        );
        let pool = &left.pool;
        assert_eq!(pool.returned, 0, "{name}: {}", pooled(&left));
        assert!(
            pool.retired.1 >= 50 && pool.free == Some(0),
            "{name}: {}",
            pooled(&left)
        );
        assert!(
            pool.reserves
                .get("CleanReserve")
                .is_some_and(|refused| *refused > 0),
            "{name}: {}",
            pooled(&left)
        );
    }
}

#[test]
fn a_tenure_under_store_faults_that_runs_out_of_slots_with_no_watermarks_rolls_under_them() {
    let (state, seed) = (Refusing::Faults, 162);
    let based = before(state, seed, 0, None, plain_storage).expect("the volume");
    let stalled = refusing(state, &based, plain_storage, (REFUSALS, NEVER), None);
    let Err(failure) = stalled else {
        panic!("the tenure with no watermarks ran to its end")
    };
    assert!(failure.contains("the tenure stalled past"), "{failure}");
    let based = before(state, seed, 0, None, serviced).expect("the volume");
    let left = refusing(state, &based, serviced, (REFUSALS, NEVER), None).expect("the tenure");
    assert_eq!(left.ended, PLANNED, "{}", pooled(&left));
    assert!(
        left.pool.refused.0 > 0 && left.pool.returned > 0,
        "{}",
        pooled(&left)
    );
}

#[test]
fn behind_a_store_outage_a_tenure_under_watermarks_acknowledges_fills_again_and_one_with_none_stalls()
 {
    let state = Refusing::Outage(60, 400);
    let based = before(state, 1, 1, None, serviced).expect("the volume");
    let left = refusing(state, &based, serviced, (u64::MAX, NEVER), None).expect("the tenure");
    assert_eq!(left.ended, PLANNED, "{}", pooled(&left));
    let pool = &left.pool;
    assert!(pool.refused.0 > 20 && pool.resumed > 0, "{}", pooled(&left));
    assert!(
        pool.retired.0 <= 6 && pool.waited.1 <= REST,
        "{}",
        pooled(&left)
    );
    let based = before(state, 1, 1, None, plain_storage).expect("the volume");
    let stalled = refusing(state, &based, plain_storage, (u64::MAX, NEVER), None);
    let Err(failure) = stalled else {
        panic!("the tenure with no watermarks ran to its end")
    };
    assert!(failure.contains("the tenure stalled past"), "{failure}");
}

#[test]
fn a_cut_at_every_round_of_a_long_refusal_under_watermarks_restarts_on_a_durable_prefix_of_the_ledger()
 {
    for (state, reach, prior, ceiling, stride) in [
        (Refusing::Bound, Some(false), 1, SLOTS, 1),
        (Refusing::Bound, Some(true), 1, NEVER, 1),
        (Refusing::Cold, None, 0, SLOTS, 1),
        (Refusing::Cold, Some(false), 0, SLOTS, 1),
        (Refusing::Faults, None, 1, NEVER, 1),
        (Refusing::Rolling, None, 1, NEVER, 1),
        (Refusing::Outage(60, 100), None, 1, NEVER, 2),
    ] {
        let name = format!("{state:?} {reach:?}");
        let roll = match state {
            Refusing::Outage(..) => (u64::MAX, ceiling),
            _ => (THROUGH, ceiling),
        };
        let (whole, rolls) = sweep_refusing(state, (1, prior), reach, serviced, roll, (4, stride))
            .unwrap_or_else(|failure| panic!("{name}: {failure}"));
        let marked: Vec<&String> = (rolls.lines.iter())
            .filter(|line| line.contains("MARKS"))
            .collect();
        assert_eq!(rolls.marked, 0, "{name}: {marked:#?}");
        assert!(rolls.cuts > 40 && rolls.seconds > 10, "{name}: {rolls:?}");
        assert!(
            whole.pool.refused.0 > 0 && whole.pool.returned > 0,
            "{name}: {}",
            pooled(&whole)
        );
    }
}

#[test]
fn control_each_planted_defect_behind_a_cut_inside_a_long_refusal_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let plants = [
        Planted::Payload,
        Planted::Replay(ReplayPlant::DropInserts),
        Planted::Replay(ReplayPlant::DropIntact),
        Planted::Replay(ReplayPlant::NoExclusion),
    ];
    for plant in plants {
        let (_, rolls) = planted(plant, || {
            sweep_refusing(
                Refusing::Bound,
                (1, 1),
                Some(false),
                serviced,
                (THROUGH, SLOTS),
                (2, 3),
            )
        })
        .unwrap_or_else(|failure| panic!("{plant:?}: {failure}"));
        assert!(
            rolls.cuts > 20 && rolls.marked * 2 > rolls.cuts,
            "{plant:?}: {} of {} cuts are marked",
            rolls.marked,
            rolls.cuts
        );
    }
}
