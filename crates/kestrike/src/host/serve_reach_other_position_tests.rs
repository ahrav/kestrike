use super::*;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::Captured;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Failed,
    Short,
    Changed,
    Other,
}

const KINDS: [Kind; 4] = [Kind::Failed, Kind::Short, Kind::Changed, Kind::Other];

#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    class: String,
    fell: Option<String>,
    live: Option<(usize, Vec<Option<u64>>)>,
    writes: usize,
    reads: Vec<(u64, u64)>,
    applied: u64,
}

#[derive(Default)]
struct Seen {
    reads: Vec<(u64, u64)>,
    applied: u64,
}

fn observe(
    control: &crate::storage::device::sim::SimControl,
    plant: Option<(usize, Kind)>,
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
        let number = seen.reads.len();
        seen.reads.push((unit, units));
        let Some((_, kind)) = plant.filter(|(at, _)| *at == number) else {
            continue;
        };
        let source = match unit % 2 {
            0 => unit + units,
            _ => unit - units.min(unit),
        };
        let fault = match kind {
            Kind::Failed => Fault::Status(DeviceStatus::Kernel(-5)),
            Kind::Short => Fault::Short { units: 0 },
            Kind::Changed => Fault::CorruptSuccess,
            Kind::Other => Fault::MisdirectedRead {
                source: source * unit_len,
            },
        };
        seen.applied += u64::from(control.try_fault(token, fault).is_ok());
    }
    control.clear_capture();
}

fn names_a_checkpoint(world: &World) -> bool {
    shard_now(&world.store).1.checkpoint.is_some()
}

fn one(world: &World, media: &Media, plant: Option<(usize, Kind)>) -> End {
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

fn history(damage: bool) {
    let (world, media) = ground(false, None);
    let plain = one(&world, &media, None);
    assert!(
        plain.live.is_some(),
        "premise: the plain ground serves: {plain:?}"
    );
    let behind = (plain.reads.iter()).find(|read| read.0 >= crate::failover::records::ROOT_UNITS);
    let behind = behind.expect("premise: the plain start reads behind the root area");
    let suffix = damage.then_some(behind.0);
    if damage {
        let (world, media) = ground(false, suffix);
        let own = one(&world, &media, None);
        assert_eq!(
            (own.fell.as_deref(), names_a_checkpoint(&world)),
            (Some("Dropped"), false),
            "premise: with no other root the damaged block ends in a drop of the checkpoint: {own:?}"
        );
    }
    let (world, media) = ground(true, suffix);
    let clean = one(&world, &media, None);
    assert!(
        clean.class.contains("FormatMismatch")
            && clean.live.is_none()
            && clean.writes == 0
            && names_a_checkpoint(&world),
        "premise: the clean start holds format-mismatch and the record keeps its checkpoint: {clean:?}"
    );
    let (mut met, mut held, mut breaks) = (0, 0, Vec::new());
    for number in 0..clean.reads.len() + 8 {
        for kind in KINDS {
            let (world, media) = ground(true, suffix);
            let before = media.borrow().clone();
            let wrong = one(&world, &media, Some((number, kind)));
            let kept = names_a_checkpoint(&world);
            let unchanged = *media.borrow() == before;
            let after = one(&world, &media, None);
            if wrong.applied == 0 {
                continue;
            }
            met += 1;
            let other_root =
                (clean.reads.get(number)).is_some_and(|read| read.0 == 2 || read.0 == 3);
            let lie = matches!(kind, Kind::Changed | Kind::Other);
            held += usize::from(other_root && lie && wrong.class.contains("SlotUnreadable"));
            let serves = wrong.live.is_some();
            let again = after.class == clean.class && after.live.is_none();
            if serves || !kept || wrong.writes != 0 || !unchanged || !again {
                breaks.push(format!(
                    "read {number} {kind:?}: serves {serves}, checkpoint named {kept}, unchanged {unchanged}, the next start as the clean one {again}: {wrong:?}"
                ));
            }
        }
    }
    assert!(
        breaks.is_empty(),
        "{} wrong reads end against the rule, the first: {}",
        breaks.len(),
        breaks[0]
    );
    assert_eq!(
        (met >= 4 * clean.reads.len(), held),
        (true, 4),
        "{met} wrong reads met a read of the start, and each of the four reads of unit 2 or 3 that returned other bytes with success ended slot-unreadable"
    );
}

#[test]
fn one_wrong_read_of_another_root_position_at_a_host_s_start_serves_nothing() {
    history(false);
}

#[test]
fn one_wrong_read_of_another_root_position_at_a_host_s_start_keeps_the_checkpoint_named() {
    history(true);
}

fn lost_slot_b() -> (World, Media) {
    let (world, media) = ground(false, None);
    media.borrow_mut()[IO_UNIT..2 * IO_UNIT].fill(0);
    (world, media)
}

#[test]
fn one_read_of_the_label_s_root_that_returns_the_zeroed_slot_beside_it_holds_a_host_s_start_and_refuses_no_device()
 {
    let (world, media) = lost_slot_b();
    let clean = one(&world, &media, None);
    assert!(
        clean.live.is_some() && clean.reads.first() == Some(&(0, 1)),
        "premise: the clean start reads slot A first and serves beside the lost root: {clean:?}"
    );
    let (world, media) = lost_slot_b();
    let before = media.borrow().clone();
    let wrong = one(&world, &media, Some((0, Kind::Other)));
    assert_eq!(wrong.applied, 1, "premise: the plant met slot A's read");
    assert!(
        wrong.class.starts_with("Held SlotUnreadable { slot: A }"),
        "one read of slot A that returns the zeroed slot B holds the start: {wrong:?}"
    );
    assert_eq!(
        (
            wrong.live.is_some(),
            wrong.writes,
            names_a_checkpoint(&world),
            *media.borrow() == before
        ),
        (false, 0, true, true),
        "the held start serves nothing, writes nothing and keeps the checkpoint named: {wrong:?}"
    );
    assert_eq!(
        wrong.reads.last(),
        Some(&(0, 1)),
        "the start's root reads end at slot A's second read"
    );
    let after = one(&world, &media, None);
    assert!(
        after.live.is_some(),
        "the start behind it serves: {after:?}"
    );
}
