use super::single_reach_tests::{
    blank, enrolled, held_of, reach_of, restarts, sealing, single_store, standing, sweep_starts,
    sweep_stops,
};
use super::*;
use crate::failover::planned::machine::tests::{Plant, with_plant};

#[path = "duties_refused_fill_tests.rs"]
mod refused_fill_tests;

#[path = "duties_restart_clock_tests.rs"]
mod restart_clock_tests;

/// The volume a rolling tenure starts over, the objects it holds, the seed's choices behind the earlier tenures, the
/// FILL count and how a tenure acquires it.
struct Based {
    volume: (Shared, Media),
    held: Held,
    choices: Choices,
    fills: u64,
    acquire: Start,
    /// The shape of the rolling tenure.
    shape: Shape,
}

/// `Some(attached)` stages a device one host reaches; `None` stages the shared volume.
type Reached = Option<bool>;

fn based(seed: u64, prior: usize, reach: Reached) -> Result<Based, String> {
    match reach {
        Some(attached) => {
            let (volume, held) = enrolled(seed, prior, reach_of(attached))?;
            Ok(Based {
                volume,
                held,
                choices: Choices::of(seed ^ 0x5eed),
                fills: 1 << 20,
                acquire: Start::Single,
                shape: PLAIN,
            })
        }
        None => {
            let mut choices = Choices::of(seed);
            let mut reached = super::super::Reached::default();
            let (mut volume, mut held) = (warm_volume_certified(0), warm_objects());
            for at in 0..prior {
                (volume, _, _) = contained((seed, at), || {
                    cycle(volume, &mut held, &mut choices, &mut reached)
                })?;
            }
            Ok(Based {
                volume,
                held,
                choices,
                fills: reached.fills,
                acquire: Start::Owner,
                shape: PLAIN,
            })
        }
    }
}

fn from(based: &Based) -> (Shared, Media) {
    (copied_store(&based.volume.0), copied_media(&based.volume.1))
}

/// One tenure under [`ROLL`] over `based`, cut at `cut` or run to its exit.
fn rolled(based: &Based, roll: (u64, u64), cut: Option<(u64, u64)>) -> Result<Left, String> {
    rolling(roll, || {
        tenure(
            from(based),
            &based.held,
            &mut Choices(based.choices.0),
            &mut { based.fills },
            based.shape,
            &based.acquire,
            cut,
        )
    })
}

fn reopened(left: &Left, acquire: &Start) -> (Opened, String, usize) {
    match acquire {
        Start::Single => restarts(&left.store, &left.media),
        _ => (restart(&left.store, &left.media), String::new(), 1),
    }
}

/// The restart behind `left`, or the named standby's takeover where the shape asks for it.
fn reopened_as(left: &Left, based: &Based) -> (Opened, String, usize) {
    match based.shape.takeover {
        true => (taken_over(&left.store, &left.media), String::new(), 1),
        false => reopened(left, &based.acquire),
    }
}

/// What a roll sweep counted.
#[derive(Default, Debug)]
struct Rolls {
    lines: Vec<String>,
    /// The cuts and the stops judged.
    cuts: usize,
    marked: usize,
    /// The cuts and the stops that fell behind the withdrawal.
    withdrawn: usize,
    /// The second tenures run behind a restart.
    seconds: usize,
    /// The cuts and the stops inside the restart behind the roll's exit.
    behind: usize,
}

const PLANNED: &str = "Rerun(Planned)";

/// The marks of a restart over what `left` holds: the ledger's oracle, EXACT where the tenure had withdrawn or
/// exited by its roll, OPENS where a start ended short of `Live`, and SECOND where `second` is set and the next
/// tenure acknowledges no mutation or its restart serves another set than its ledger's.
fn marks_of(left: &Left, based: &Based, second: bool, rolls: &mut Rolls) -> (String, Vec<String>) {
    damage(left);
    let (opened, history, incarnations) = reopened_as(left, based);
    let second = second && !based.shape.takeover && !based.shape.cover;
    let mut marks = Vec::new();
    if incarnations > 1 {
        marks.push(format!(
            "OPENS: {} starts ended short of Live",
            incarnations - 1
        ));
    }
    let whole = left.rolled[2].is_some() || left.ended == PLANNED;
    if whole {
        rolls.withdrawn += 1;
    }
    let line = match opened {
        Opened::Live { reason, served, .. } => {
            let (prefix, found) = judged(left, &based.held, &served);
            marks.extend(found);
            if whole && prefix != Some(left.acked.len()) {
                marks.push(format!(
                    "EXACT: the restart behind the withdrawal serves prefix {prefix:?} of {}",
                    left.acked.len()
                ));
            }
            if second {
                rolls.seconds += 1;
                let held = held_of(&served);
                let next = tenure(
                    (copied_store(&left.store), copied_media(&left.media)),
                    &held,
                    &mut Choices::of(left.rounds ^ 0xa11),
                    &mut { based.fills + 4096 },
                    PLAIN,
                    &based.acquire,
                    None,
                );
                match next {
                    Ok(next) if next.acked.is_empty() => {
                        marks.push("SECOND: the next tenure acknowledged no mutation".to_owned());
                    }
                    Ok(next) => match reopened(&next, &based.acquire).0 {
                        Opened::Live { served, .. } => {
                            let (prefix, found) = judged(&next, &held, &served);
                            if prefix != Some(next.acked.len()) || !found.is_empty() {
                                marks.push(format!(
                                    "SECOND: behind the next tenure the restart serves prefix {prefix:?} of {} {found:?}",
                                    next.acked.len()
                                ));
                            }
                        }
                        other => {
                            marks.push(format!("SECOND: the next tenure's restart ended {other:?}"))
                        }
                    },
                    Err(failure) => {
                        marks.push(format!("SECOND: the next tenure failed: {failure}"))
                    }
                }
            }
            format!(
                "Live {reason} prefix {prefix:?} of {}{history}",
                left.acked.len()
            )
        }
        Opened::Short { exit, outcome } => {
            marks.push("HELD: the starts ended short of Live".to_owned());
            format!("Short {exit} {outcome}{history}")
        }
        Opened::Panicked(panic) => {
            marks.push("PANIC: the restart panicked".to_owned());
            format!("panicked at {panic}{history}")
        }
    };
    (line, marks)
}

/// Cuts one rolling tenure at every round from `back` rounds ahead of the round its roll read due to its exit,
/// `draws` landings a round with a held store write applied and lost, and stops its process at each store write
/// from the roll's due turn on, ahead of the write and behind its commit. Each restart is judged by [`marks_of`].
fn sweep_roll(
    seed: u64,
    prior: usize,
    reach: Reached,
    (draws, back): (u64, u64),
    roll: (u64, u64),
    shape: Shape,
) -> Result<Rolls, String> {
    let based = Based {
        shape,
        ..based(seed, prior, reach)?
    };
    let whole = rolled(&based, roll, None)?;
    let mut rolls = Rolls::default();
    rolls.lines.push(format!(
        "roll seed {seed} prior {prior}: rounds {}..={} ledger {} History {} publications {} ended {} due, draining, withdrawn {:?} store writes {:?}",
        whole.first,
        whole.rounds,
        whole.acked.len(),
        whole.refused,
        whole.publications,
        whole.ended,
        whole.rolled,
        whole.stores,
    ));
    if whole.ended != PLANNED {
        return Err(format!(
            "the tenure ended {} with no roll: {}",
            whole.ended, rolls.lines[0]
        ));
    }
    let judge = |name: String, left: &Left, second: bool, rolls: &mut Rolls| {
        rolls.cuts += 1;
        let (line, marks) = marks_of(left, &based, second, rolls);
        let mut line = format!(
            "{name}: phases {:?} ledger {} durable {} named {:?} cut {} -> {line}",
            left.rolled,
            left.acked.len(),
            left.durable,
            left.record
                .checkpoint
                .map(|named| (named.capture, named.slot)),
            { left.record.cut },
        );
        if !marks.is_empty() {
            rolls.marked += 1;
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        rolls.lines.push(line);
    };
    judge("exit".to_owned(), &whole, true, &mut rolls);
    let due = whole.rolled[0].unwrap_or(whole.rounds);
    for round in due.saturating_sub(back).max(whole.first)..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..draws {
            let cut = Some((round - whole.first, cut_seed));
            let left = rolled(&based, roll, cut)
                .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            let landing = (left.image.clone(), commits(&left.store));
            if seen.contains(&landing) {
                continue;
            }
            seen.push(landing);
            let name = format!(
                "round {round} seed {cut_seed} waiting [{}]",
                regions(&left.waiting)
            );
            judge(name, &left, cut_seed == 0, &mut rolls);
        }
    }
    let end = (copied_store(&whole.store), copied_media(&whole.media));
    let expected = state_after(&based.held, &whole.acked, whole.acked.len());
    let behind = match (&based.acquire, based.shape.takeover) {
        (_, true) => Vec::new(),
        (Start::Single, _) => vec![
            sweep_starts("behind the roll", &end, &expected, draws, false),
            sweep_stops("behind the roll", &end, &expected, false),
        ],
        _ => vec![sweep_open("behind the roll", &end, &expected, draws)],
    };
    for swept in behind {
        rolls.cuts += swept.cuts;
        rolls.marked += swept.marked;
        rolls.behind += swept.cuts;
        rolls.lines.extend(swept.lines);
    }
    let (from, to) = (whole.stores.0.unwrap_or(0), whole.stores.1);
    for nth in from..to {
        for commits in [false, true] {
            let left = halting((nth, commits), || rolled(&based, roll, None))
                .map_err(|failure| format!("store write {nth} commit {commits}: {failure}"))?;
            if !left.cut {
                return Err(format!(
                    "store write {nth} commit {commits}: the tenure ran on to {}",
                    left.ended
                ));
            }
            judge(
                format!("stop at store write {nth} commit {commits}"),
                &left,
                true,
                &mut rolls,
            );
        }
    }
    Ok(rolls)
}

/// What one tenure of a chain left.
#[derive(Debug)]
struct Link {
    /// The mutations the tenure acknowledged.
    acked: usize,
    ended: String,
    rounds: u64,
    /// The marks of the restart behind the tenure.
    marks: Vec<String>,
    publications: u64,
    /// The FILL publications and INVALIDATEs the suffix log refused `History`.
    refused: u64,
    /// Whether the record named a checkpoint at the tenure's end.
    named: bool,
    /// Whether a checkpoint slot stood free at the tenure's last turn.
    free: bool,
    rolled: [Option<u64>; 3],
}

/// How a chain starts and what its first tenure meets: the Publishes the first tenure loses, whether it opens cold
/// (on a blank single-reach device, or on the shared volume behind a dropped checkpoint), and whether every tenure
/// runs under store faults.
#[derive(Clone, Copy, Default)]
struct Chain {
    lost: Option<u32>,
    cold: bool,
    faults: bool,
}

/// A chain of at most `tenures` rolling tenures, each over what the one before left. The chain ends at the first
/// tenure that exits otherwise than by its roll.
fn chain_rolls(
    seed: u64,
    tenures: usize,
    reach: Reached,
    roll: (u64, u64),
    chain: Chain,
) -> Result<Vec<Link>, String> {
    let cold = |volume, acquire| Based {
        volume,
        held: Held::new(),
        choices: Choices::of(seed),
        fills: 0,
        acquire,
        shape: PLAIN,
    };
    let mut based = match (chain.cold, reach) {
        (true, Some(attached)) => cold((single_store(reach_of(attached)), blank()), Start::Single),
        (true, None) => {
            let (store, media, _) = crate::host::serve::tests::warm_volume_with(true);
            let refused = restart(&store, &media);
            let answer = fallen(&store, &media);
            if !matches!(refused, Opened::Short { .. }) || !answer.starts_with("Dropped") {
                return Err(format!("the damaged volume: {refused:?}, then {answer}"));
            }
            cold((store, media), Start::Owner)
        }
        (false, _) => based(seed, 0, reach)?,
    };
    based.shape.faults = chain.faults.then_some(seed);
    let mut links = Vec::new();
    let mut rolls = Rolls::default();
    for at in 0..tenures {
        let left = match chain.lost.filter(|_| at == 0) {
            Some(lost) => standing(lost, roll.0, || rolled(&based, roll, None)),
            None => rolled(&based, roll, None),
        }
        .map_err(|failure| format!("tenure {at}: {failure}"))?;
        let (_, marks) = marks_of(&left, &based, false, &mut rolls);
        links.push(Link {
            acked: left.acked.len(),
            ended: left.ended.clone(),
            rounds: left.rounds - left.first,
            marks,
            publications: left.publications,
            refused: left.refused,
            named: left.record.checkpoint.is_some(),
            free: left.stuck.1,
            rolled: left.rolled,
        });
        if left.ended != PLANNED {
            break;
        }
        based = Based {
            held: state_after(&based.held, &left.acked, left.acked.len()),
            volume: (left.store, left.media),
            choices: Choices(based.choices.0 ^ (at as u64 + 1).wrapping_mul(0x9e37_79b9)),
            fills: based.fills + 4096,
            acquire: based.acquire,
            shape: based.shape,
        };
    }
    Ok(links)
}

/// The `History` refusals after which a tenure that started no roll stops mutating.
const REFUSALS: u64 = 200;

/// The capture ceiling under which a tenure spends its checkpoint slots ahead of its log's bound, so its roll
/// runs with no Publish.
const SLOTS: u64 = 1_000_000;

/// The landings a round and the rounds ahead of the roll's due round that a committed sweep cuts.
const DRAWS: (u64, u64) = (4, 3);

fn unmarked(name: &str, rolls: &Rolls) {
    let marked: Vec<&String> = (rolls.lines.iter())
        .filter(|line| line.contains("MARKS"))
        .collect();
    assert_eq!(rolls.marked, 0, "{name}: {marked:#?}");
    assert!(rolls.cuts > 20, "{name}: {} cuts and stops", rolls.cuts);
    assert!(
        rolls.withdrawn >= 2,
        "{name}: {} behind the withdrawal",
        rolls.withdrawn
    );
}

#[test]
fn a_cut_or_a_stop_at_every_step_of_a_roll_restarts_on_a_durable_prefix_and_behind_the_withdrawal_on_the_whole_ledger()
 {
    let shapes = [
        ("plain", PLAIN, [SLOTS, NEVER].as_slice()),
        (
            "covered",
            Shape {
                cover: true,
                ..PLAIN
            },
            [SLOTS].as_slice(),
        ),
        (
            "store faults",
            Shape {
                faults: Some(1),
                ..PLAIN
            },
            [SLOTS, NEVER].as_slice(),
        ),
        (
            "takeover",
            Shape {
                takeover: true,
                ..PLAIN
            },
            [SLOTS, NEVER].as_slice(),
        ),
    ];
    for (name, shape, ceilings) in shapes {
        for &ceiling in ceilings {
            let name = format!("{name}, ceiling {ceiling}");
            let rolls = sweep_roll(1, 1, None, DRAWS, (REFUSALS, ceiling), shape)
                .unwrap_or_else(|failure| panic!("{name}: {failure}"));
            unmarked(&name, &rolls);
            assert_eq!(rolls.behind > 0, !shape.takeover, "{name}");
        }
    }
}

#[test]
fn a_single_reach_tenure_at_its_bound_rolls_and_each_cut_or_stop_of_the_roll_restarts_as_on_a_shared_volume()
 {
    for (attached, sealed) in [(false, true), (false, false), (true, false)] {
        let _sealed = sealing(sealed);
        for ceiling in [SLOTS, NEVER] {
            let name = format!("attached {attached} sealed {sealed} ceiling {ceiling}");
            let rolls = sweep_roll(1, 1, Some(attached), DRAWS, (REFUSALS, ceiling), PLAIN)
                .unwrap_or_else(|failure| panic!("{name}: {failure}"));
            unmarked(&name, &rolls);
            assert!(rolls.behind > 0 && rolls.seconds > 0, "{name}: {rolls:?}");
        }
    }
}

#[test]
fn a_chain_of_single_reach_tenures_rolls_at_each_bound_and_each_restart_serves_every_acknowledged_mutation()
 {
    for attached in [false, true] {
        for ceiling in [SLOTS, NEVER] {
            let links = chain_rolls(1, 5, Some(attached), (REFUSALS, ceiling), Chain::default())
                .unwrap_or_else(|failure| panic!("attached {attached}: {failure}"));
            assert_eq!(links.len(), 5, "{links:#?}");
            for link in &links {
                assert_eq!(link.ended, PLANNED, "{link:?}");
                assert!(link.marks.is_empty() && link.acked >= 20, "{link:?}");
                assert!(link.rounds < 400, "{link:?}");
            }
        }
    }
}

#[test]
fn control_a_single_reach_roll_that_requires_a_standby_leaves_the_tenure_standing_at_its_bound() {
    for attached in [false, true] {
        let based = based(1, 1, Some(attached)).expect("the enrolled volume");
        let left = with_plant(Plant::StandbyRequired, || {
            rolled(&based, (REFUSALS, SLOTS), None)
        })
        .expect("the tenure");
        assert_eq!(left.ended, "Stopped", "attached {attached}");
        assert_eq!(left.refused, REFUSALS, "attached {attached}");
        assert!(
            matches!(left.rolled, [Some(_), None, None]),
            "attached {attached}: {:?}",
            left.rolled
        );
        let rolling = rolled(&based, (REFUSALS, SLOTS), None).expect("the tenure");
        assert_eq!(rolling.ended, PLANNED, "attached {attached}");
        assert!(rolling.refused < REFUSALS, "attached {attached}");
    }
}

#[test]
fn a_warm_single_reach_tenure_that_loses_a_publish_for_each_free_slot_rolls_and_the_next_tenure_publishes()
 {
    let lost = Chain {
        lost: Some(2),
        ..Chain::default()
    };
    let links = chain_rolls(1, 2, Some(false), (REFUSALS, SLOTS), lost).expect("the chain");
    assert_eq!(links.len(), 2, "{links:#?}");
    assert_eq!(
        (
            links[0].publications,
            links[0].free,
            links[0].ended.as_str()
        ),
        (0, false, PLANNED),
        "{links:#?}"
    );
    assert!(
        links[0].marks.is_empty() && links[0].acked > 0,
        "{links:#?}"
    );
    assert_eq!(
        (links[1].ended.as_str(), links[1].publications > 0),
        (PLANNED, true),
        "{links:#?}"
    );
    let standing = with_plant(Plant::StandbyRequired, || {
        chain_rolls(1, 2, Some(false), (REFUSALS, SLOTS), lost)
    })
    .expect("the chain");
    assert_eq!(standing.len(), 1, "{standing:#?}");
    assert_eq!(
        (
            standing[0].ended.as_str(),
            standing[0].refused,
            standing[0].publications
        ),
        ("Stopped", REFUSALS, 0),
        "{standing:#?}"
    );
}

#[test]
fn a_cold_tenure_that_loses_a_publish_for_each_checkpoint_slot_starts_no_roll_on_a_shared_or_a_single_reach_volume()
 {
    for reach in [None, Some(false), Some(true)] {
        let cold = |lost| Chain {
            lost: Some(lost),
            cold: true,
            faults: false,
        };
        let links = chain_rolls(1, 2, reach, (REFUSALS, SLOTS), cold(3)).expect("the chain");
        assert_eq!(links.len(), 1, "{reach:?}: {links:#?}");
        let link = &links[0];
        assert_eq!(
            (link.ended.as_str(), link.refused, link.publications),
            ("Stopped", REFUSALS, 0),
            "{reach:?}: {link:?}"
        );
        assert!(
            !link.named && !link.free && link.acked > 0,
            "{reach:?}: {link:?}"
        );
        assert!(
            matches!(link.rolled, [Some(_), None, None]),
            "{reach:?}: {link:?}"
        );
        let links = chain_rolls(1, 2, reach, (REFUSALS, SLOTS), cold(2)).expect("the chain");
        assert_eq!(links.len(), 2, "{reach:?}: {links:#?}");
        assert!(
            links
                .iter()
                .all(|link| link.ended == PLANNED && link.marks.is_empty()),
            "{reach:?}: {links:#?}"
        );
    }
}

#[test]
fn control_a_roll_that_withdraws_ahead_of_its_seal_is_marked_behind_its_exit() {
    struct Calm;
    impl Drop for Calm {
        fn drop(&mut self) {
            ABRUPT.set(false);
        }
    }
    let _calm = Calm;
    ABRUPT.set(true);
    let exact = |reach| {
        (1..=3)
            .map(|seed| {
                let rolls = sweep_roll(seed, 1, reach, (1, 0), (REFUSALS, NEVER), PLAIN)
                    .unwrap_or_else(|failure| panic!("seed {seed}: {failure}"));
                let marked = |line: &&String| line.starts_with("exit") && line.contains("EXACT");
                rolls.lines.iter().filter(marked).count()
            })
            .sum::<usize>()
    };
    assert!(exact(None) > 0, "a shared volume");
    assert!(exact(Some(false)) > 0, "a single-reach device");
}

#[test]
fn control_each_planted_defect_behind_a_cut_inside_a_roll_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let plants = [
        Planted::Replay(ReplayPlant::DropInserts),
        Planted::Replay(ReplayPlant::NoExclusion),
        Planted::Replay(ReplayPlant::DropIntact),
        Planted::DurableBlock,
        Planted::Payload,
    ];
    for reach in [None, Some(false)] {
        for plant in plants {
            let rolls = planted(plant, || {
                sweep_roll(1, 1, reach, (2, 3), (REFUSALS, SLOTS), PLAIN)
            })
            .unwrap_or_else(|failure| panic!("{reach:?} {plant:?}: {failure}"));
            assert!(
                rolls.marked > 0,
                "{reach:?} {plant:?}: no cut of {} is marked",
                rolls.cuts
            );
        }
    }
}
