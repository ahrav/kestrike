use super::*;

#[test]
fn a_window_stored_for_want_of_a_charge_at_unit_0_s_landing_is_decoded_by_a_later_read_step() {
    use super::super::super::helpers::{Charge, OUTPUT_PER_BYTE};
    use super::super::Planned;
    use crate::storage::device::sim::SimConfig;
    use crate::storage::volume_fixture::pools_maintained;
    let (store, named, suffix, removed) = wide_tenure();
    let kept = (1..=WIDE as u16).filter(|&n| !removed.contains(&wide_key(n)));
    let kept: Vec<u16> = kept.collect();
    let windows = named.units as usize;
    let window = Charge::decode(IO_UNIT);
    let storage = wide(|limits| {
        limits.input_bytes = windows * window.input;
        limits.output_bytes = 2 * windows * IO_UNIT * OUTPUT_PER_BYTE;
    });
    let heap = TestPlatform::heap(4096);
    let buffers = pools_maintained(heap, (4, BUFFER), (9, BUFFER), (12, 4096), 2);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let record = manifest(named, 0, &[suffix], authority.session.generation().get());
    let source = WarmSource::new(&record, WIDE_LAYOUT, &authority.session, &fenced(&[]));
    let planned = source
        .as_ref()
        .and_then(|source| Planned::on(&storage, (4096, BUFFER), source));
    let (charge, guard) = planned.expect("premise: the read is planned").charges();
    assert!(
        charge == window && (1..=window.input).contains(&guard),
        "premise: one-unit windows of charge {window:?}, and a guard of at most one window's input: {charge:?}, {guard}"
    );
    authority.warm = source.map(Box::new);
    let config = SimConfig {
        queue_depth: u32::from(DEPTH),
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(&store), facts(BUFFER));
    PARK.with(|park| park.set(true));
    let mut volume = attached(&storage, &buffers, disk, authority, DEPTH);
    let slot = u64::from(named.slot) * u64::from(WIDE_LAYOUT.slot_units);
    let first = (crate::failover::records::FIRST_SLOT_UNIT + slot) * IO_UNIT as u64;
    let end = first + u64::from(named.units) * IO_UNIT as u64;
    // Unit 0's outstanding read holds no charge until its terminal is handed over: the replay's guard alone is held.
    let replaying = (
        1,
        Charge {
            input: guard,
            output: 0,
        },
    );
    let (mut held_back, mut alone) = (None, false);
    for _ in 0..4096u32 {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        let submitted = slot_submitted(&control);
        let of_slot = (submitted.iter()).filter(|(_, start)| (first..end).contains(start));
        let unit_0 = of_slot.clone().find(|(_, start)| *start == first);
        if let (None, Some(&(token, _))) = (held_back, unit_0) {
            control.hold(token);
            held_back = Some(token);
        }
        let helpers = volume.metadata.helpers.as_ref();
        alone = of_slot.count() == windows
            && control.outstanding() == 1
            && helpers.map(|helpers| helpers.held()) == Some(replaying);
        if alone {
            break;
        }
    }
    PARK.with(|park| park.set(false));
    assert!(
        alone,
        "premise: every other window is stored, the replay runs under its guard, and unit 0's read alone is out"
    );
    control.release(held_back.expect("premise: unit 0's read was held"));
    control.tick(64);
    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    let reading = volume.metadata.reading.as_ref();
    assert!(
        reading.is_some_and(|reading| reading.reader.waits()),
        "premise: a stored window waits past unit 0's landing, the pool's input bound taken by the replay's guard"
    );
    for _ in 0..4096u32 {
        if !volume.readiness().initializing() {
            break;
        }
        super::super::tests::tick(&mut volume, &control);
    }
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let report = volume.recovery_report();
    assert_eq!(report.warm.installed as usize, kept.len());
    live(&storage, &mut volume);
    let mut reader = storage.register().unwrap();
    let found = |n: &u16| read_or_miss(&mut reader, &mut volume, &control, &wide_key(*n)).is_some();
    let served: Vec<u16> = (1..=WIDE as u16).filter(found).collect();
    assert_eq!(served, kept);
}
