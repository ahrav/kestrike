use super::*;
use crate::storage::Storage;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{PREFIX, storage_changed, storage_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Value {
    Writer,
    Payload(u64),
    Body(usize),
    Slots(usize),
    Keys(usize),
    Budget(usize),
}

impl Value {
    fn storage(self) -> Storage<TestPlatform> {
        match self {
            Self::Writer | Self::Budget(_) => storage(1),
            Self::Payload(units) => storage_changed(|config| {
                let slots = config.volume.slot_count;
                config.volume.raw_bytes = (units + PREFIX) as usize * crate::storage::IO_UNIT;
                config.volume.alloc_search_words = crate::storage::work_bound(units, slots, 1);
            }),
            Self::Body(cap) => storage_changed(|config| config.body_cap = cap),
            Self::Slots(slots) => storage_of(slots, [slots.div_ceil(2), slots / 2]),
            Self::Keys(keys) => storage_of(64, [keys, keys]),
        }
    }

    fn admitted(self) -> bool {
        let made = std::panic::AssertUnwindSafe(move || drop(self.storage()));
        std::panic::catch_unwind(made).is_ok()
    }

    fn budget(self) -> usize {
        match self {
            Self::Budget(bytes) => bytes,
            _ => 1 << 26,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Live {
        residents: usize,
        bound: Vec<Option<u64>>,
        writes: usize,
    },
    Short {
        class: String,
        fell: String,
        writes: usize,
    },
    Start {
        exit: String,
    },
}

impl End {
    fn class(&self) -> String {
        match self {
            Self::Live { residents, .. } => format!("Live residents={residents}"),
            Self::Short { class, fell, .. } => format!("{class} {fell}"),
            Self::Start { exit } => format!("Start {exit}"),
        }
    }
}

fn one(world: &World, media: &Media, value: Value) -> End {
    let gate = HostGate::qualified();
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&world.store, (media, true), &arena);
    let tenure = tenure(recovery);
    let given = tenure.warm().map(WarmSource::named);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = value.storage();
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(value.budget());
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner = match started {
        Ok(owner) => owner,
        Err(unbrought) => {
            return End::Start {
                exit: format!("{:?}", unbrought.exit),
            };
        }
    };
    let mut ticks = turns(&control);
    let rising = inline(|| {
        for _ in 0..200_000 {
            match turn_up(&gate, &mut owner, Some(&mut renewal), &mut ticks) {
                Rising::Initializing => {}
                rising => return rising,
            }
        }
        panic!("the bring-up under {value:?} never ended");
    });
    let writes = control.accepted(Operation::Write);
    match rising {
        Rising::Short(exit) => {
            let shown = format!("{exit:?}");
            let kind = shown.split([' ', '{', '(']).next().unwrap_or("").to_owned();
            let outcome = owner.volume_metadata_outcome();
            let class = format!("{kind} {outcome:?} {}", owner.open_reason());
            let mut store = client(&world.store);
            let fallen = decided_fall_back(&gate, &mut owner, &exit, &mut store, given);
            let fell = match fallen {
                Fallback::Dropped(_) => "Dropped".to_owned(),
                other => format!("{other:?}"),
            };
            End::Short {
                class,
                fell,
                writes,
            }
        }
        _ => End::Live {
            residents: residents(&storage),
            bound: (1..=4)
                .map(|n| bound_unit(&storage, &object_key(n)))
                .collect(),
            writes,
        },
    }
}

fn single() -> (World, Media) {
    let (store, media, _) = warm_volume_with(false);
    let world = World::over(store);
    assert_eq!(shard_now(&world.store).1.reach, Reach::Instance);
    let id = format_of(&world, &media);
    labeled(&world, committed(id));
    (world, media)
}

fn named(world: &World) -> (Option<NamedCheckpoint>, u64, Ancestry) {
    let record = shard_now(&world.store).1;
    (record.checkpoint, record.cut, record.ancestry)
}

fn series(value: Value, clean: &End) -> (Vec<String>, Vec<String>) {
    let (world, media) = single();
    let (mut classes, mut breaks) = (Vec::new(), Vec::new());
    let (mut dropped, mut limit) = (false, false);
    for (at, value) in [value, value, Value::Writer].into_iter().enumerate() {
        let before = named(&world);
        let end = one(&world, &media, value);
        let after = named(&world);
        classes.push(end.class());
        match &end {
            End::Live {
                residents, bound, ..
            } => {
                let warm = matches!(clean, End::Live { residents: all, bound: units, .. }
                    if all == residents && units == bound);
                let cold = *residents == 0 && bound.iter().all(Option::is_none);
                if !((warm && !dropped) || (cold && dropped)) {
                    breaks.push(format!(
                        "1: start {at} is Live with {residents} residents at {bound:?}, dropped {dropped}"
                    ));
                }
            }
            End::Short {
                class,
                fell,
                writes,
            } => {
                limit |= at == 0 && class.contains("cause=Limit");
                if at == 2 {
                    breaks.push(format!(
                        "3: the start under the writer's values ends {class}"
                    ));
                }
                if fell == "Dropped" {
                    dropped = true;
                } else if after != before || *writes != 0 {
                    breaks.push(format!(
                        "3: start {at} ends short with no drop, record equal {}, {writes} writes",
                        after == before
                    ));
                }
            }
            End::Start { exit } => {
                if at == 2 {
                    breaks.push(format!(
                        "3: the start under the writer's values ends {exit}"
                    ));
                }
                if after != before {
                    breaks.push(format!(
                        "3: start {at} ends at its setup and the record moved"
                    ));
                }
            }
        }
    }
    if limit && !classes[1].starts_with("Live") {
        breaks.push("2: a limit at the first start and no service at the second".to_owned());
    }
    (classes, breaks)
}

fn swept(name: &str, values: &[Value]) {
    let (world, media) = single();
    let clean = one(&world, &media, Value::Writer);
    assert!(
        matches!(clean, End::Live { residents, .. } if residents > 0),
        "{clean:?}"
    );
    eprintln!("OAR4R-CLEAN|{name}|{clean:?}");
    let (mut count, mut refused, mut broken) = (0_u64, 0_u64, Vec::new());
    for &value in values {
        if !value.admitted() {
            refused += 1;
            eprintln!("OAR4R-REFUSED|{name}|{value:?}");
            continue;
        }
        let (classes, breaks) = series(value, &clean);
        count += 1;
        eprintln!(
            "OAR4R|{name}|{value:?}|{}|breaks={breaks:?}",
            classes.join(" / ")
        );
        broken.extend(
            breaks
                .into_iter()
                .map(|broke| format!("{name} {value:?}: {broke}")),
        );
    }
    eprintln!(
        "OAR4R-TOTAL|{name}|series={count}|starts={}|refused={refused}|breaks={}",
        3 * count,
        broken.len()
    );
    assert!(broken.is_empty(), "{} breaks: {broken:#?}", broken.len());
}

fn plain(class: String) -> String {
    match class.contains("EngineBudgetExceeded") {
        true => class.chars().filter(|c| !c.is_ascii_digit()).collect(),
        false => class,
    }
}

fn first_class(bytes: usize) -> String {
    let clean = End::Start {
        exit: String::new(),
    };
    let (classes, _) = series(Value::Budget(bytes), &clean);
    let classes: Vec<String> = classes.into_iter().map(plain).collect();
    classes.join(" / ")
}

fn edges(low: (usize, &str), high: (usize, &str), out: &mut Vec<usize>) {
    if low.1 == high.1 {
        return;
    }
    if high.0 - low.0 == 1 {
        out.extend([low.0, high.0]);
        return;
    }
    let middle = low.0 + (high.0 - low.0) / 2;
    let class = first_class(middle);
    edges(low, (middle, &class), out);
    edges((middle, &class), high, out);
}

#[test]
fn on_single_reach_a_start_under_fewer_payload_units_keeps_the_checks() {
    let values: Vec<Value> = [Value::Writer]
        .into_iter()
        .chain((2..=64).rev().map(Value::Payload))
        .collect();
    swept("payload", &values);
}

#[test]
fn on_single_reach_a_start_under_a_lower_body_cap_keeps_the_checks() {
    let caps = [40, 39, 20, 1, 0];
    let values: Vec<Value> = caps.into_iter().map(Value::Body).collect();
    swept("body", &values);
}

#[test]
fn on_single_reach_a_start_under_fewer_slots_keeps_the_checks() {
    let values: Vec<Value> = (2..=63).rev().map(Value::Slots).collect();
    swept("slots", &values);
}

#[test]
fn on_single_reach_a_start_under_fewer_index_keys_keeps_the_checks() {
    let values: Vec<Value> = (1..=31).rev().map(Value::Keys).collect();
    swept("keys", &values);
}

#[test]
fn on_single_reach_a_start_under_a_lower_budget_keeps_the_checks() {
    let powers: Vec<usize> = (10..=26).map(|power| 1 << power).collect();
    let classes: Vec<String> = powers.iter().map(|&bytes| first_class(bytes)).collect();
    let mut found = Vec::new();
    for at in 1..powers.len() {
        let low = (powers[at - 1], &*classes[at - 1]);
        edges(low, (powers[at], &*classes[at]), &mut found);
    }
    eprintln!("OAR4R-EDGES|budget|{found:?}");
    let values: Vec<Value> = (powers.iter().copied())
        .chain(found)
        .map(Value::Budget)
        .collect();
    swept("budget", &values);
}

fn format_of(world: &World, media: &Media) -> FormatId {
    let arena = arena_with(16, 9);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(media), facts(BUFFER));
    let own = role_pair(Role::Restart, &world.store);
    let mut tenure = tenure_over(world, &arena, disk, &control, own, true);
    tenure.authority = tenure.authority.labeled(Labeled::Shared);
    let bumped = client(&world.store).read::<ShardRecord>(key());
    let bumped = bumped.expect("the bumped record");
    tenure.enrolled = Some(crate::host::recover::Enrollment::planted(bumped.clone()));
    tenure.named = Some(bumped);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let gate = HostGate::qualified();
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage),
        endpoint(&wire, &receive),
        &mut budget,
        Some(&mut renewal),
    );
    let mut owner =
        started.unwrap_or_else(|unbrought| panic!("the start ended {:?}", unbrought.exit));
    inline(|| {
        for _ in 0..4_000 {
            if turn(&mut owner, &control, &gate, Some(&mut renewal), world) != Rising::Initializing
            {
                return;
            }
        }
        panic!("the bring-up never ended");
    });
    owner.volume_format_id().expect("the roots' format ID")
}
