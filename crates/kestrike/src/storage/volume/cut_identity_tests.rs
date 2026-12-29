use super::super::sim_tests::{fill, range_records, regioned};
use super::*;
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::delta::{Identity, identity_of};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;

const REGION: u64 = 120;
const RESERVED: u64 = 56;
const HISTORIES: u64 = 40;

struct Taken {
    cut: u64,
    entries: Vec<CaptureEntry>,
}

#[derive(Debug, Default)]
struct Reach {
    behind_the_start: usize,
    between_batches: usize,
    left_behind_the_cut: usize,
    refilled_behind_the_cut: usize,
    restored: usize,
    twice: [Vec<Identity>; 2],
}

fn serviced(storage: &Storage<TestPlatform>) {
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
            .unwrap();
    }
}

fn filled<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut super::super::super::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    n: u8,
) -> bool {
    (0..2).any(|_| {
        let filled = fill(storage, volume, control, &key(n), &[n; 40], u64::MAX);
        if filled.is_err() {
            settle(storage, volume, control);
            storage
                .with_suffix(|log| log.certified(log.durable()))
                .unwrap();
            serve(storage);
            serviced(storage);
        }
        filled.is_ok()
    })
}

fn changed<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut super::super::super::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    rng: &mut SplitMix64,
) -> bool {
    let n = 1 + rng.below(9) as u8;
    if rng.below(3) != 0 {
        return filled(storage, (volume, control), n);
    }
    let done = storage.invalidate(&key(n), 4, &mut WorkBudget::new(1 << 20));
    serviced(storage);
    done.is_ok_and(|done| done.removed.is_some())
}

fn pass<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    (volume, control): (
        &mut super::super::super::Volume<'s, '_, TestPlatform, D>,
        &SimControl,
    ),
    (records, possible): (&Shared, &mut PossiblyNamed),
    (rng, reach, planted): (&mut SplitMix64, &mut Reach, bool),
) -> Taken {
    let session = volume.authority.session().get();
    for _ in 0..2 + rng.below(3) {
        changed(storage, (volume, control), rng);
    }
    let n = 1 + rng.below(9) as u8;
    assert!(
        filled(storage, (volume, control), n),
        "a fill right ahead of the start"
    );
    assert_eq!(
        storage.with_suffix(|log| log.idle()),
        Ok(false),
        "the start seals the INSERT's open block"
    );
    let counter = storage.start_capture(1024, true, 1024).unwrap();
    let n = 1 + rng.below(9) as u8;
    assert!(
        filled(storage, (volume, control), n),
        "a fill right behind the start"
    );
    reach.behind_the_start += 1;
    if planted {
        storage.step_read_again();
    }
    let mut entries = Vec::new();
    for _ in 0..storage.pool().records().len() {
        if rng.below(10) == 0 {
            reach.between_batches += usize::from(changed(storage, (volume, control), rng));
        }
        storage
            .capture_visit(counter, 1, |entry| entries.push(entry.clone()))
            .unwrap();
    }
    entries.extend(storage.capture_saved(counter).unwrap());
    settle(storage, volume, control);
    let mut host = client(records);
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let known = read.value().checkpoint;
    let published = entry_cap::publish_entries_on(
        storage,
        (volume, control),
        (&mut host, possible),
        (&read, Own::of(read.value()), known),
        (session, counter, &entries),
    );
    let cut = published.value().cut;
    Taken { cut, entries }
}

fn judged(
    media: &super::super::super::super::device::sim::Media,
    (session, start, end): (u64, u64, u64),
    taken: &[Taken],
    reach: &mut Reach,
) -> Vec<Identity> {
    let mut twice = Vec::new();
    for Taken { cut, entries } in taken {
        assert!((start..=end).contains(cut), "{start} <= {cut} <= {end}");
        let held: Vec<Identity> = entries.iter().map(identity_of).collect();
        for record in range_records(&media.borrow(), session, *cut..end) {
            let (removed, inserted) = match record {
                Record::Insert(new) => (None, Some(new)),
                Record::Remove { identity, .. } => (Some(identity), None),
                Record::Replace { old, new, .. } => (Some(old), Some(new)),
                Record::Move(_) => (None, None),
            };
            reach.left_behind_the_cut +=
                usize::from(removed.is_some_and(|old| held.contains(&old)));
            let Some(new) = inserted else {
                continue;
            };
            assert_eq!(
                new.session, session,
                "a tenure's suffix names an INSERT of its own alone"
            );
            let known = held.iter().any(|entry| entry.key == new.key);
            reach.refilled_behind_the_cut += usize::from(known);
            twice.extend(Some(identity_of(&new)).filter(|new| held.contains(new)));
        }
    }
    twice
}

fn history(seed: u64, planted: Option<usize>, reach: &mut Reach) {
    let mut rng = SplitMix64::new(seed);
    let _region = regioned(REGION);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, RESERVED);
    let media = dev.control.shared_media();
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: RESERVED,
    };
    let records = shard_store_with(named(), false, 4, (0, &[own]));
    let mut possible = PossiblyNamed::new((shard(), session), layout(), Some(named()));
    let mut taken = Vec::new();
    for _ in 0..2 {
        taken.push(pass(
            &storage,
            (&mut dev.volume, &dev.control),
            (&records, &mut possible),
            (&mut rng, reach, planted == Some(0)),
        ));
        changed(&storage, (&mut dev.volume, &dev.control), &mut rng);
    }
    settle(&storage, &mut dev.volume, &dev.control);
    let durable = storage.with_suffix(|log| log.durable()).unwrap();
    let found = judged(&media, (session, 0, durable), &taken, reach);
    reach.twice[0].extend(found);
    drop(dev);
    if planted == Some(0) {
        return;
    }
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let host = (c_host(), &mut card, &stored_c());
    takeover(&records, &media, host, |storage, volume, control| {
        load(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        live(storage, volume);
        let ends = volume.certified().expect("the load committed");
        let successor = volume.authority.session().get();
        let mut host = client(&records);
        let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let known = read.value().checkpoint;
        let mut possible = PossiblyNamed::new((shard(), successor), layout(), known);
        let target = Own::of(read.value());
        let bounds = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step: RESERVED,
            margin: 1,
        };
        let opened = open_loaded_under_refused_bounds(
            &mut host,
            &mut possible,
            (read, target),
            (storage, &ends),
            bounds,
        );
        assert!(opened.0.expect("the successor's suffix is recorded").1);
        volume.certify_to(u64::MAX);
        let start = storage.with_suffix(|log| log.recorded().start).unwrap();
        assert!(start >= durable, "{start} behind {durable}");
        let mut taken = Vec::new();
        for _ in 0..2 {
            taken.push(pass(
                storage,
                (&mut *volume, control),
                (&records, &mut possible),
                (&mut rng, reach, planted == Some(1)),
            ));
            changed(storage, (&mut *volume, control), &mut rng);
        }
        settle(storage, volume, control);
        let end = storage.with_suffix(|log| log.durable()).unwrap();
        let entries = taken.iter().flat_map(|taken| &taken.entries);
        reach.restored += entries.filter(|entry| entry.session == session).count();
        let found = judged(&media, (successor, start, end), &taken, reach);
        reach.twice[1].extend(found);
    });
}

fn histories(planted: Option<usize>) -> Reach {
    let mut reach = Reach::default();
    (0..HISTORIES).for_each(|seed| history(seed, planted, &mut reach));
    reach
}

#[test]
fn no_checkpoint_of_two_tenures_holds_an_identity_whose_insert_stands_at_or_above_its_cut() {
    let reach = histories(None);
    assert_eq!(reach.twice, [Vec::new(), Vec::new()], "{reach:?}");
    let reached = [
        reach.behind_the_start,
        reach.between_batches,
        reach.left_behind_the_cut,
        reach.refilled_behind_the_cut,
        reach.restored,
    ];
    assert!(reached.iter().all(|&count| count >= 40), "{reached:?}");
}

#[test]
fn control_a_step_read_again_behind_the_seal_puts_an_insert_on_both_sides_of_the_cut_in_either_tenure()
 {
    for tenure in 0..2 {
        let reach = histories(Some(tenure));
        let twice = reach.twice.each_ref().map(Vec::len);
        assert!(
            twice[tenure] >= 40 && twice[1 - tenure] == 0,
            "control: a step read again behind the seal takes an entry whose INSERT lies above the cut into the checkpoint: tenure {tenure}, {twice:?}"
        );
    }
}
