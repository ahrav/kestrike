use super::*;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::Captured;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Failed,
    Short,
    Lying,
    Other,
    Unlike,
}

const KINDS: [Kind; 4] = [Kind::Failed, Kind::Short, Kind::Lying, Kind::Other];

#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    class: String,
    fell: Option<String>,
    live: Option<(usize, Vec<Option<u64>>)>,
    writes: usize,
    reads: Vec<(u64, u64)>,
    applied: u64,
    missed: u64,
    lied: Vec<(u64, Option<u64>)>,
}

#[derive(Default)]
struct Seen {
    reads: Vec<(u64, u64)>,
    applied: u64,
    missed: u64,
    lied: Vec<(u64, Option<u64>)>,
}

fn observe(
    control: &crate::storage::device::sim::SimControl,
    plant: Option<Plant>,
    seen: &mut Seen,
) {
    let unit_len = IO_UNIT as u64;
    let capture = control.capture();
    assert!(!capture.overflow, "the capture held every command");
    for event in &capture.events {
        let Captured::Submitted {
            token,
            operation: Operation::Read,
            device,
            ..
        } = *event
        else {
            continue;
        };
        let unit = device.start() / unit_len;
        let units = (device.end() - device.start()).div_ceil(unit_len);
        let number = seen.reads.len() as u64;
        seen.reads.push((unit, units));
        let Some(kind) = plant.and_then(|plant| plant.kind(number)) else {
            continue;
        };
        let source = match unit % 2 {
            0 => unit + units,
            _ => unit - units.min(unit),
        };
        let told = seen.lied.iter().any(|(earlier, _)| *earlier == unit);
        let kind = match kind {
            Kind::Unlike if told => Kind::Other,
            Kind::Unlike => Kind::Lying,
            kind => kind,
        };
        let fault = match kind {
            Kind::Failed => Fault::Status(DeviceStatus::Kernel(-5)),
            Kind::Short => Fault::Short { units: 0 },
            Kind::Lying | Kind::Unlike => Fault::CorruptSuccess,
            Kind::Other => Fault::MisdirectedRead {
                source: source * unit_len,
            },
        };
        match control.try_fault(token, fault) {
            Ok(()) => {
                seen.applied += 1;
                for place in 0..units {
                    match kind {
                        Kind::Lying => seen.lied.push((unit + place, None)),
                        Kind::Other => seen.lied.push((unit + place, Some(source + place))),
                        _ => {}
                    }
                }
            }
            Err(_) => seen.missed += 1,
        }
    }
    control.clear_capture();
}

fn named(world: &World) -> (Option<NamedCheckpoint>, u64, Ancestry, Option<Label>) {
    let record = shard_now(&world.store).1;
    (record.checkpoint, record.cut, record.ancestry, record.label)
}

fn one(world: &World, media: &Media, plant: Option<Plant>) -> End {
    let gate = HostGate::qualified();
    let arena = arena_with(16, 9);
    let (recovery, control) = recovered(&world.store, (media, true), &arena);
    let tenure = tenure(recovery);
    let given = tenure.warm().map(WarmSource::named);
    let mut records = world.client();
    let mut renewal = Renewal::new(&mut records);
    let storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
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
    let mut seen = Seen::default();
    let mut ticks = turns(&control);
    let mut now = || {
        observe(&control, plant, &mut seen);
        ticks()
    };
    let rising = inline(|| {
        loop {
            match turn_up(&gate, &mut owner, Some(&mut renewal), &mut now) {
                Rising::Initializing => {}
                rising => break rising,
            }
        }
    });
    let writes = control.accepted(Operation::Write);
    let (class, fell, live) = match rising {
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
            (class, Some(fell), None)
        }
        _ => {
            let bound = (1..=4)
                .map(|n| bound_unit(&storage, &object_key(n)))
                .collect();
            ("Live".to_owned(), None, Some((residents(&storage), bound)))
        }
    };
    End {
        class,
        fell,
        live,
        writes,
        reads: seen.reads,
        applied: seen.applied,
        missed: seen.missed,
        lied: seen.lied,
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

const READS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plant([u8; READS]);

impl Plant {
    fn of(mask: u64, kind: Kind) -> Self {
        let code = match kind {
            Kind::Unlike => 5,
            kind => 1 + KINDS.iter().position(|one| *one == kind).unwrap() as u8,
        };
        let mut reads = [0; READS];
        for (number, read) in reads.iter_mut().enumerate() {
            if mask >> number & 1 == 1 {
                *read = code;
            }
        }
        Self(reads)
    }

    fn kind(&self, number: u64) -> Option<Kind> {
        let code = *self.0.get(usize::try_from(number).ok()?)?;
        match code {
            0 => None,
            5 => Some(Kind::Unlike),
            code => Some(KINDS[usize::from(code) - 1]),
        }
    }

    fn told(&self) -> String {
        let mut told = String::new();
        for (number, code) in self.0.iter().enumerate().filter(|(_, code)| **code > 0) {
            let kind = ['F', 'S', 'L', 'O', 'U'][usize::from(*code) - 1];
            told.push_str(&format!("{number}{kind} "));
        }
        told.trim_end().to_owned()
    }
}
fn told(end: &End) -> String {
    format!("{} {}", end.class, end.fell.as_deref().unwrap_or("-"))
}

fn strict() -> bool {
    std::env::var("OAR12_STRICT").is_ok_and(|strict| strict == "1")
}

fn ground(other: bool, suffix: Option<u64>) -> (World, Media) {
    use crate::storage::volume_fixture::root_of_unit;
    let (world, media) = single();
    if other {
        let root = root_of_unit(8192, FormatId([0x5a; 16]), 3, crate::storage::Slot::B);
        media.borrow_mut()[8192..16_384].copy_from_slice(&root);
    }
    if let Some(unit) = suffix {
        let at = usize::try_from(unit).unwrap() * IO_UNIT;
        let mut bytes = media.borrow_mut();
        bytes[at..at + IO_UNIT]
            .iter_mut()
            .for_each(|byte| *byte ^= 0x5a);
    }
    (world, media)
}

fn history(name: &str, damage: bool) {
    let (world, media) = ground(false, None);
    let plain = one(&world, &media, None);
    println!(
        "OAR12 H {name} plain {} reads {:?}",
        told(&plain),
        plain.reads
    );
    assert!(
        plain.live.is_some(),
        "premise: the plain ground serves: {plain:?}"
    );
    let suffix = damage.then(|| plain.reads[8].0);
    if damage {
        let (world, media) = ground(false, suffix);
        let own = one(&world, &media, None);
        let kept = named(&world).0.is_some();
        println!(
            "OAR12 H {name} own-damaged {} checkpoint named {kept}",
            told(&own)
        );
    }
    let (world, media) = ground(true, suffix);
    let clean = one(&world, &media, None);
    let kept = named(&world).0.is_some();
    println!(
        "OAR12 H {name} clean {} checkpoint named {kept} writes {} reads {:?}",
        told(&clean),
        clean.writes,
        clean.reads
    );
    assert!(
        clean.class.contains("OtherDevice") && clean.live.is_none() && clean.writes == 0 && kept,
        "premise: the clean start holds other-device and the record keeps its checkpoint: {clean:?}"
    );
    let (mut rows, mut breaks) = (std::collections::BTreeMap::<String, u64>::new(), 0);
    for number in 0..clean.reads.len() + 2 {
        for kind in KINDS {
            let (world, media) = ground(true, suffix);
            let before = media.borrow().clone();
            let plant = Plant::of(1 << number, kind);
            let wrong = one(&world, &media, Some(plant));
            let kept = named(&world).0.is_some();
            let unchanged = *media.borrow() == before;
            let after = one(&world, &media, None);
            let row = format!(
                "{kind:?} applied {} missed {} -> {} | checkpoint named {kept} | writes {} unchanged {unchanged} | next {}",
                wrong.applied,
                wrong.missed,
                told(&wrong),
                wrong.writes,
                told(&after)
            );
            if wrong.applied == 1 && (wrong.live.is_some() || !kept) {
                breaks += 1;
                println!(
                    "OAR12 H {name} BREAK plant {} unit {:?} {row}",
                    plant.told(),
                    wrong.reads.get(number)
                );
            }
            *rows.entry(row).or_default() += 1;
        }
    }
    for (row, count) in &rows {
        println!("OAR12 H {name} row {count} {row}");
    }
    println!("OAR12 H {name} done breaks {breaks}");
    assert!(breaks == 0 || !strict(), "{name}: {breaks} breaks");
}

#[test]
fn oar12_h_one_wrong_read_of_another_root_position_at_a_host_s_start_serves() {
    history("open", false);
}

#[test]
fn oar12_h_one_wrong_read_of_another_root_position_at_a_host_s_start_drops_the_checkpoint() {
    history("drop", true);
}
