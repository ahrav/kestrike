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

#[test]
fn the_single_reach_ground_states_its_reads() {
    let (world, media) = single();
    let clean = one(&world, &media, None);
    println!("REACHSETS-GROUND {clean:?}");
    assert!(clean.live.is_some(), "{clean:?}");
    let again = one(&world, &media, None);
    assert_eq!(clean, again);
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

    fn mixed(mut code: u64, numbers: &[usize]) -> Self {
        let mut reads = [0; READS];
        for &number in numbers {
            reads[number] = (code % 5) as u8;
            code /= 5;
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

    fn size(&self) -> usize {
        self.0.iter().filter(|code| **code > 0).count()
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

fn changed(media: &Media, lie: &[(u64, Option<u64>)]) {
    let len = IO_UNIT;
    let was = media.borrow().clone();
    let mut bytes = media.borrow_mut();
    for &(unit, source) in lie {
        let at = usize::try_from(unit).unwrap() * len;
        match source {
            Some(source) => {
                let from = usize::try_from(source).unwrap() * len;
                bytes[at..at + len].copy_from_slice(&was[from..from + len]);
            }
            None => bytes[at..at + len]
                .iter_mut()
                .for_each(|byte| *byte ^= 0x5a),
        }
    }
}

fn told(end: &End) -> String {
    format!("{} {}", end.class, end.fell.as_deref().unwrap_or("-"))
}

struct Told {
    planted: End,
    classes: Vec<String>,
    breaks: Vec<String>,
    alike: bool,
}

fn series(plant: Plant, clean: &End) -> Told {
    let (world, media) = single();
    let (mut classes, mut breaks) = (Vec::new(), Vec::new());
    let before = named(&world);
    let planted = one(&world, &media, Some(plant));
    let after = named(&world);
    classes.push(told(&planted));
    let mut lie: Vec<(u64, Option<u64>)> = Vec::new();
    for (nth, said) in planted.lied.iter().enumerate() {
        if planted.lied[..nth].contains(said) && !lie.iter().any(|(unit, _)| *unit == said.0) {
            lie.push(*said);
        }
    }
    let alike = !lie.is_empty();
    if alike {
        let (world, media) = single();
        changed(&media, &lie);
        let reference = one(&world, &media, None);
        let dropped = planted.fell.as_deref() == Some("Dropped");
        let unlike = match (&planted.live, dropped) {
            (Some(_), _) => reference.live != planted.live,
            (None, true) => told(&reference) != told(&planted),
            (None, false) => false,
        };
        if unlike {
            breaks.push(format!(
                "A: the planted start ends {} {:?} where a clean start over the medium its two equal reads show ends {} {:?}; reads {:?}",
                told(&planted),
                planted.live,
                told(&reference),
                reference.live,
                planted.reads
            ));
        }
        let moved = after != before || planted.writes != 0;
        if !dropped && planted.live.is_none() && moved {
            breaks.push("3: the planted start ends short and moved the record".to_owned());
        }
        return Told {
            planted,
            classes,
            breaks,
            alike,
        };
    }
    match (&planted.live, planted.fell.as_deref()) {
        (Some(live), _) => {
            if Some(live) != clean.live.as_ref() {
                breaks.push(format!("2: the planted start serves {live:?}"));
            }
        }
        (None, Some("Dropped")) => breaks.push(format!(
            "1: the planted start drops the checkpoint; reads {:?}",
            planted.reads
        )),
        (None, _) => {
            if after != before || planted.writes != 0 {
                breaks.push(format!(
                    "3: the planted start ends short, record equal {}, {} writes",
                    after == before,
                    planted.writes
                ));
            }
        }
    }
    for at in 1..3 {
        let end = one(&world, &media, None);
        classes.push(told(&end));
        if end.live != clean.live {
            breaks.push(format!(
                "4: clean start {at} ends {} {:?}",
                end.class, end.live
            ));
        }
    }
    Told {
        planted,
        classes,
        breaks,
        alike,
    }
}

fn swept(name: &str, plants: impl Iterator<Item = Plant>) -> (u64, Vec<String>) {
    use std::collections::BTreeMap;
    let (world, media) = single();
    let clean = one(&world, &media, None);
    assert!(clean.live.is_some(), "{clean:?}");
    let mut ends: BTreeMap<(usize, String), (u64, String)> = BTreeMap::new();
    let (mut count, mut applied, mut missed, mut broken) = (0_u64, 0_u64, 0_u64, Vec::new());
    let (mut starts, mut alike) = (0_u64, 0_u64);
    for plant in plants {
        let Told {
            planted,
            mut classes,
            breaks,
            alike: lied_alike,
        } = series(plant, &clean);
        count += 1;
        starts += classes.len() as u64 + u64::from(lied_alike);
        alike += u64::from(lied_alike);
        applied += planted.applied;
        missed += planted.missed;
        if lied_alike {
            classes.push("alike".to_owned());
        }
        let end = ends
            .entry((plant.size(), classes.join(" / ")))
            .or_insert_with(|| (0, plant.told()));
        end.0 += 1;
        for broke in breaks {
            broken.push(format!("{name} [{}] {classes:?}: {broke}", plant.told()));
        }
    }
    for ((size, class), (series, least)) in &ends {
        println!("REACHSETS-ENDS|{name}|size={size}|{series}|{class}|first=[{least}]");
    }
    println!(
        "REACHSETS-TOTAL|{name}|series={count}|starts={starts}|alike={alike}|applied={applied}|missed={missed}|breaks={}",
        broken.len()
    );
    broken.sort_by_key(String::len);
    for what in broken.iter().take(24) {
        println!("REACHSETS-BREAK|{what}");
    }
    (count, broken)
}

fn clean_reads() -> usize {
    let (world, media) = single();
    one(&world, &media, None).reads.len()
}

const SHARDS: u64 = 13;

const ALL: [Kind; 5] = [
    Kind::Failed,
    Kind::Short,
    Kind::Lying,
    Kind::Other,
    Kind::Unlike,
];

fn every(shard: u64) {
    let reads = clean_reads();
    assert!(reads < 20, "{reads} reads");
    let masks = (1..1_u64 << reads).filter(|mask| mask % SHARDS == shard);
    let plants = masks.flat_map(|mask| ALL.map(|kind| Plant::of(mask, kind)));
    let (count, broken) = swept(&format!("every shard={shard:02}"), plants);
    assert!(count > 0);
    assert_eq!(broken, Vec::<String>::new());
}

#[test]
fn few_wrong_reads_of_one_single_reach_start() {
    let numbers = (clean_reads() + 5) as u64;
    let mut masks = Vec::new();
    for a in 0..numbers {
        masks.push(1_u64 << a);
        for b in a + 1..numbers {
            masks.push(1 << a | 1 << b);
            for c in b + 1..numbers {
                masks.push(1 << a | 1 << b | 1 << c);
            }
        }
    }
    masks.sort_by_key(|mask| mask.count_ones());
    let plants = (masks.into_iter()).flat_map(|mask| ALL.map(|kind| Plant::of(mask, kind)));
    let (count, broken) = swept("few", plants);
    assert!(count > 0);
    assert_eq!(broken, Vec::<String>::new());
}

fn roots_and_scan(lead: usize) {
    let (world, media) = single();
    let clean = one(&world, &media, None);
    let first = clean.reads.iter().position(|read| read.0 > 7);
    let ahead = first.unwrap_or(clean.reads.len()).min(8);
    let numbers: Vec<usize> = (0..ahead).collect();
    let codes = 5_u64.pow(ahead as u32);
    let plants = (1..codes)
        .filter(|code| (code % 5) as usize == lead)
        .map(|code| Plant::mixed(code, &numbers));
    let (count, broken) = swept(&format!("roots lead={lead} ahead={ahead}"), plants);
    assert!(count > 0);
    assert_eq!(broken, Vec::<String>::new());
}

macro_rules! shards {
    ($run:ident: $($name:ident: $shard:expr,)*) => {
        $(
            #[test]
            fn $name() {
                $run($shard);
            }
        )*
    };
}

shards! {
    every:
    every_subset_of_single_reach_reads_00: 0, every_subset_of_single_reach_reads_01: 1,
    every_subset_of_single_reach_reads_02: 2, every_subset_of_single_reach_reads_03: 3,
    every_subset_of_single_reach_reads_04: 4, every_subset_of_single_reach_reads_05: 5,
    every_subset_of_single_reach_reads_06: 6, every_subset_of_single_reach_reads_07: 7,
    every_subset_of_single_reach_reads_08: 8, every_subset_of_single_reach_reads_09: 9,
    every_subset_of_single_reach_reads_10: 10, every_subset_of_single_reach_reads_11: 11,
    every_subset_of_single_reach_reads_12: 12,
}

shards! {
    roots_and_scan:
    the_root_pair_and_its_scan_in_every_kind_lead_true: 0,
    the_root_pair_and_its_scan_in_every_kind_lead_failed: 1,
    the_root_pair_and_its_scan_in_every_kind_lead_short: 2,
    the_root_pair_and_its_scan_in_every_kind_lead_lying: 3,
    the_root_pair_and_its_scan_in_every_kind_lead_other: 4,
}
