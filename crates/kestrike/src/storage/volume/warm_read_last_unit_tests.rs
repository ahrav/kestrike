use super::*;

#[test]
fn a_unit_0_that_lands_last_under_a_narrow_input_bound_opens_with_every_stored_window_decoded() {
    use crate::storage::device::sim::SimConfig;
    use crate::storage::volume::helpers::OUTPUT_PER_BYTE;
    use crate::storage::volume_fixture::pools_maintained;
    let (store, named, suffix, removed) = wide_tenure();
    let kept = (1..=WIDE as u16).filter(|&n| !removed.contains(&wide_key(n)));
    let kept: Vec<u16> = kept.collect();
    let storage = wide(|limits| {
        limits.input_bytes = 4 * IO_UNIT;
        limits.output_bytes = 20 * IO_UNIT * OUTPUT_PER_BYTE;
    });
    let heap = TestPlatform::heap(4096);
    let buffers = pools_maintained(heap, (4, BUFFER), (9, BUFFER), (12, 4096), 2);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let record = manifest(named, 0, &[suffix], authority.session.generation().get());
    let source = WarmSource::new(&record, WIDE_LAYOUT, &authority.session, &fenced(&[]));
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
    let (mut held_back, mut released, mut stored) = (None, false, false);
    for _ in 0..4096u32 {
        if !volume.readiness().initializing() {
            break;
        }
        super::super::tests::tick(&mut volume, &control);
        let submitted = slot_submitted(&control);
        let of_slot = (submitted.iter()).filter(|(_, start)| (first..end).contains(start));
        let unit_0 = of_slot.clone().find(|(_, start)| *start == first);
        if let (None, Some(&(token, _))) = (held_back, unit_0) {
            control.hold(token);
            held_back = Some(token);
        }
        let landed = of_slot.count() == named.units as usize && control.outstanding() == 1;
        if let Some(token) = held_back.filter(|_| landed && !released) {
            control.release(token);
            released = true;
        }
        let reading = volume.metadata.reading.as_ref();
        stored |= released && reading.is_some_and(|reading| reading.reader.waits());
    }
    PARK.with(|park| park.set(false));
    assert!(
        released,
        "premise: unit 0's read lands behind every other unit"
    );
    assert!(
        stored,
        "premise: a stored window waits past unit 0's landing"
    );
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let report = volume.recovery_report();
    assert_eq!(report.warm.installed as usize, kept.len());
    live(&storage, &mut volume);
    let mut reader = storage.register().unwrap();
    let found = |n: &u16| read_or_miss(&mut reader, &mut volume, &control, &wide_key(*n)).is_some();
    let served: Vec<u16> = (1..=WIDE as u16).filter(found).collect();
    assert_eq!(served, kept);
}
