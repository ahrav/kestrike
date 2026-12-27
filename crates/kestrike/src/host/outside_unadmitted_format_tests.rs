//! The tests start a host under a different plan between writes of two shard records to the same volume.

use super::*;

const BETWEEN: u8 = 0xC3;
const MIDDLE_VERSION: u64 = 3;
const MIDDLE_KEYS: [u8; 3] = [51, 52, 53];
const MIDDLE_ROUNDS: u64 = 4_000;
const FEWER: u64 = 100;
const MORE: u64 = 2_048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    One,
    Two,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Middle {
    None,
    Own(u64),
    Third(u64),
    Late(u64),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    own: usize,
    earlier: usize,
    between: usize,
    replaced: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Held,
    Served(Tally),
}

#[derive(Debug, Default)]
struct Mid {
    end: String,
    formatted: bool,
    cleared_at_bring_up: usize,
    changed_at_end: usize,
}

fn words(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default()
}

fn held(words: &str) -> bool {
    words.starts_with("the bring-up ended Held")
}

fn named_slot(words: &str) -> bool {
    words.starts_with("the bring-up ended Fault(\"volume attach: NamedSlot")
}

fn sized(keys_max: u64) -> Plan {
    let config = Config { keys_max, ..lab() };
    planned(&config).expect("the sizing plans")
}

fn region(plan: &Plan) -> std::ops::Range<usize> {
    let layout = plan.layout();
    let at = |unit: u64| usize::try_from(unit).expect("the unit fits") * IO_UNIT;
    at(layout.units - delta_blocks(&layout))..at(layout.units)
}

fn differing(volume: &Volume, range: std::ops::Range<usize>, before: &[u8]) -> usize {
    let media = volume.media.borrow();
    let pairs = media[range].iter().zip(before);
    pairs.filter(|(now, then)| now != then).count()
}

fn between(
    other: &Plan,
    bytes: u64,
    role: Role,
    volume: &Volume,
    watched: std::ops::Range<usize>,
) -> (Mid, Volume) {
    let before = volume.media.borrow()[watched.clone()].to_vec();
    let roots = volume.media.borrow()[..2 * IO_UNIT].to_vec();
    let (mut upload, mut done, mut rounds) = (None, 0_usize, 0_u64);
    let (mut cleared, mut cut) = (0_usize, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        rounds += 1;
        if rounds == 1 {
            cleared = differing(volume, watched.clone(), &before);
        }
        if let Some(&key) = MIDDLE_KEYS.get(done) {
            let object = (object_key(key), MIDDLE_VERSION);
            let bytes = body(BETWEEN, key, MIDDLE_VERSION);
            let client = &mut round.clients[0];
            if put(client, &mut upload, object, &bytes, round.now)
                .0
                .is_some()
            {
                done += 1;
            }
        }
        if rounds == MIDDLE_ROUNDS {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let held = (role, volume);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        tenure(other, bytes, held, (1, true), script)
    }));
    let end = match ran {
        Ok((exit, warm)) => format!("{exit:?} warm={warm} rounds={rounds}"),
        Err(panic) => words(panic),
    };
    let mid = Mid {
        end,
        formatted: volume.media.borrow()[..2 * IO_UNIT] != roots[..],
        cleared_at_bring_up: cleared,
        changed_at_end: differing(volume, watched, &before),
    };
    (mid, cut.unwrap_or_else(|| volume.copied()))
}

fn start(
    plan: &Plan,
    bytes: u64,
    role: Role,
    volume: &Volume,
    second: &[u8],
) -> Result<Volume, String> {
    let filling = || {
        filled(
            plan,
            bytes,
            (role, volume),
            (SECOND, LATER),
            (second, false),
        )
    };
    catch_unwind(AssertUnwindSafe(filling)).map_err(words)
}

fn history(first: First, middle: Middle, (ahead, behind): (bool, bool)) -> (Mid, Vec<String>, End) {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let (cold, later, second): (Vec<u8>, Vec<u8>, Vec<u8>) = match first {
        First::One => ((1..=40).collect(), Vec::new(), (31..=40).rev().collect()),
        First::Two => (
            (1..=10).collect(),
            (11..=20).collect(),
            (11..=74).rev().collect(),
        ),
    };
    let fresh = Volume::fresh(&plan, bytes);
    let opening = (Role::Fresh, &fresh);
    let mut written = filled(&plan, bytes, opening, (FIRST, 0), (&cold, false));
    if !later.is_empty() {
        let restart = (Role::Restart, &written);
        written = filled(&plan, bytes, restart, (FIRST, 0), (&later, true));
    }
    if ahead {
        zero(&written, 0..ROOT_UNITS);
    }
    let record = || Volume {
        media: Rc::clone(&written.media),
        ..Volume::fresh(&plan, bytes)
    };
    let mut again = record();
    let mut role = Role::Fresh;
    let mid = match middle {
        Middle::None => Mid::default(),
        Middle::Own(keys) => {
            let other = sized(keys);
            let (mid, after) = between(&other, bytes, Role::Fresh, &again, region(&plan));
            again = after;
            role = Role::Restart;
            mid
        }
        Middle::Third(keys) => {
            let third = record();
            between(&sized(keys), bytes, Role::Fresh, &third, region(&plan)).0
        }
        Middle::Late(_) => Mid::default(),
    };
    if behind {
        zero(&again, 0..ROOT_UNITS);
    }
    let prefix = region(&plan).end;
    let (mut starts, mut cut) = (Vec::new(), None);
    for role in [role, Role::Restart] {
        let before = again.media.borrow()[..prefix].to_vec();
        match start(&plan, bytes, role, &again, &second) {
            Ok(volume) => {
                starts.push("served".to_owned());
                cut = Some(volume);
                break;
            }
            Err(words) => {
                assert!(held(&words), "{words}");
                assert!(
                    again.media.borrow()[..prefix] == before[..],
                    "the held start wrote the prefix"
                );
                starts.push(words);
            }
        }
    }
    let Some(cut) = cut else {
        return (mid, starts, End::Held);
    };
    let (mid, cut) = match middle {
        Middle::Late(keys) => between(&sized(keys), bytes, Role::Restart, &cut, 0..prefix),
        _ => (mid, cut),
    };
    let keys: Vec<u8> = (1..=74).collect();
    let served = read_back(&plan, bytes, &cut, &keys);
    assert_eq!(served.len(), keys.len());
    let mut tally = Tally::default();
    for (&key, (outcome, bytes)) in keys.iter().zip(&served) {
        let stored = second.contains(&key);
        let earlier = *bytes == body(FIRST, key, 0);
        let between = *bytes == body(BETWEEN, key, MIDDLE_VERSION);
        match outcome {
            Fetched::Complete if stored && *bytes == body(SECOND, key, LATER) => tally.own += 1,
            Fetched::Complete if stored && earlier => tally.replaced += 1,
            Fetched::Complete if earlier => tally.earlier += 1,
            Fetched::Complete if between => tally.between += 1,
            Fetched::Missing if !stored => {}
            other => panic!("the GET of key {key} ended {other:?}"),
        }
    }
    (mid, starts, End::Served(tally))
}

fn model(first: First, middle: Middle, (ahead, behind): (bool, bool)) -> End {
    let formats = matches!(middle, Middle::Own(_) | Middle::Third(_)) && ahead;
    if formats && !behind {
        return End::Held;
    }
    let own = match first {
        First::One => 10,
        First::Two => 64,
    };
    End::Served(Tally {
        own,
        ..Tally::default()
    })
}

fn histories(first: First, middle: Middle) {
    let acts: &[(bool, bool)] = match middle {
        Middle::None => &[(false, false), (true, false)],
        Middle::Late(_) => &[(false, false)],
        _ => &[(false, false), (false, true), (true, false), (true, true)],
    };
    let mut wrong = Vec::new();
    for &acts in acts {
        let ran = catch_unwind(AssertUnwindSafe(|| history(first, middle, acts)));
        let (mid, starts, end) = match ran {
            Ok(ran) => ran,
            Err(panic) => {
                let broke: String = words(panic).chars().take(300).collect();
                wrong.push(format!("{first:?} {middle:?} {acts:?} broke: {broke}"));
                continue;
            }
        };
        let heads: Vec<String> = starts
            .iter()
            .map(|s| s.chars().take(140).collect())
            .collect();
        let middle_held = !mid.formatted && mid.changed_at_end == 0 && held(&mid.end);
        let middle_as_modelled = match middle {
            Middle::None => true,
            Middle::Late(_) => !mid.formatted && mid.changed_at_end == 0 && named_slot(&mid.end),
            _ if acts.0 => mid.formatted && mid.cleared_at_bring_up == 0,
            _ => middle_held,
        };
        if end != model(first, middle, acts) || !middle_as_modelled {
            wrong.push(format!(
                "{first:?} {middle:?} {acts:?}: {end:?} {mid:?} {heads:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn behind_a_one_tenure_record_the_second_record_s_restart_on_a_host_of_fewer_keys_is_refused_at_its_attach_and_writes_nothing()
 {
    histories(First::One, Middle::Late(FEWER));
}

#[test]
fn behind_a_two_tenure_record_the_second_record_s_restart_on_a_host_of_fewer_keys_is_refused_at_its_attach_and_writes_nothing()
 {
    histories(First::Two, Middle::Late(FEWER));
}

#[test]
fn behind_a_one_tenure_record_the_second_record_s_restart_on_a_host_of_more_keys_is_refused_at_its_attach_and_writes_nothing()
 {
    histories(First::One, Middle::Late(MORE));
}

#[test]
fn behind_a_two_tenure_record_the_second_record_s_restart_on_a_host_of_more_keys_is_refused_at_its_attach_and_writes_nothing()
 {
    histories(First::Two, Middle::Late(MORE));
}

#[test]
fn behind_a_one_tenure_record_with_no_start_between() {
    histories(First::One, Middle::None);
}

#[test]
fn behind_a_two_tenure_record_with_no_start_between() {
    histories(First::Two, Middle::None);
}

#[test]
fn behind_a_one_tenure_record_and_the_second_record_s_own_start_on_a_host_of_fewer_keys() {
    histories(First::One, Middle::Own(FEWER));
}

#[test]
fn behind_a_two_tenure_record_and_the_second_record_s_own_start_on_a_host_of_fewer_keys() {
    histories(First::Two, Middle::Own(FEWER));
}

#[test]
fn behind_a_one_tenure_record_and_the_second_record_s_own_start_on_a_host_of_more_keys() {
    histories(First::One, Middle::Own(MORE));
}

#[test]
fn behind_a_two_tenure_record_and_the_second_record_s_own_start_on_a_host_of_more_keys() {
    histories(First::Two, Middle::Own(MORE));
}

#[test]
fn behind_a_one_tenure_record_and_a_third_record_s_start_on_a_host_of_fewer_keys() {
    histories(First::One, Middle::Third(FEWER));
}

#[test]
fn behind_a_two_tenure_record_and_a_third_record_s_start_on_a_host_of_fewer_keys() {
    histories(First::Two, Middle::Third(FEWER));
}

#[test]
fn behind_a_one_tenure_record_and_a_third_record_s_start_on_a_host_of_more_keys() {
    histories(First::One, Middle::Third(MORE));
}

#[test]
fn behind_a_two_tenure_record_and_a_third_record_s_start_on_a_host_of_more_keys() {
    histories(First::Two, Middle::Third(MORE));
}

#[test]
fn the_two_other_plans_lay_out_another_unit_count_than_the_lab_s() {
    let lab = planned(&lab()).expect("the lab configuration plans");
    let units = [FEWER, MORE].map(|keys| sized(keys).layout().units);
    assert_eq!({ lab.layout().units }, 1_240);
    assert_eq!(units, [436, 1_440]);
}
