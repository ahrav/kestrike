//! With an unbound authority, or one bound to a layout of another unit count, a format and a cold RESET write the two root slots alone. The next start under an admitted layout clears that layout's delta region ahead of its roots.

use super::*;

const SOAK_UNITS: u64 = 40;
const PLAN_AT: u64 = 872_448;
const ROOT_AREA: usize = 32_768;

fn roots_of(store: &Media, units: u64) -> [Option<u64>; 2] {
    let roots = super::super::super::recovery::Layout {
        unit: 4096,
        metadata_units: units,
    };
    decoded_roots(store, roots).map(|root| root.map(|(_, root)| root.generation))
}

fn used_behind_the_roots(store: &Media) -> bool {
    store.borrow()[2 * 4096..].iter().all(|&byte| byte == USED)
}

fn cold(
    store: &Media,
    storage: Layout,
    authority: ServingAuthority,
) -> (MetadataOutcome, Vec<(u64, u32)>, u64) {
    let (storage, arena) = (storage_under(storage), arena_maintaining(1, 16_384));
    let (disk, control) = device(store, 262_144);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    if run(&mut volume, &control, 64) == MetadataOutcome::Unformatted {
        assert_eq!(written(&control), [], "the probe writes nothing");
        volume
            .format_from(fixture_format)
            .expect("two invalid roots");
    }
    let outcome = run(&mut volume, &control, 600);
    (outcome, written(&control), volume.session())
}

fn unbound() -> ServingAuthority {
    ServingAuthority::fixture()
}

fn under(layout: Layout) -> ServingAuthority {
    ServingAuthority::fixture().laid_out(layout)
}

fn small_clear() -> Vec<(u64, u32)> {
    let mut expected = runs(SMALL_AT, 7, (16_384, 4_096));
    expected.extend(ROOTS);
    expected
}

fn plan_clear() -> Vec<(u64, u32)> {
    let mut expected = runs(PLAN_AT, 257, (16_384, 12_288));
    expected.extend(ROOTS);
    expected
}

#[test]
fn an_unbound_attach_formats_and_resets_used_media_with_two_root_writes_alone() {
    assert_eq!({ SMALL.units }, SOAK_UNITS);
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let store = used_media(1 << 22);
        let (outcome, writes, formatted) = cold(&store, SMALL, unbound());
        assert_eq!(outcome, MetadataOutcome::Open, "{write:?}");
        assert_eq!(writes, ROOTS, "{write:?}: the format");
        assert!(used_behind_the_roots(&store), "{write:?}: the format");
        assert_eq!(roots_of(&store, SOAK_UNITS), [Some(formatted); 2]);
        let (outcome, writes, reset) = cold(&store, SMALL, unbound());
        assert_eq!(outcome, MetadataOutcome::Open, "{write:?}");
        assert_eq!(writes, ROOTS, "{write:?}: the cold RESET");
        assert!(used_behind_the_roots(&store), "{write:?}: the cold RESET");
        assert!(reset > formatted);
        assert_eq!(roots_of(&store, SOAK_UNITS), [Some(reset); 2]);
    }
}

#[test]
fn an_attach_under_a_layout_of_another_unit_count_formats_and_resets_with_two_root_writes_alone() {
    for (storage, layout) in [(SMALL, PLAN), (PLAN, SMALL)] {
        let store = used_media(1 << 24);
        let (outcome, writes, formatted) = cold(&store, storage, under(layout));
        assert_eq!(outcome, MetadataOutcome::Open);
        assert_eq!(writes, ROOTS, "{layout:?}: the format");
        assert!(used_behind_the_roots(&store), "{layout:?}: the format");
        assert_eq!(roots_of(&store, storage.units), [Some(formatted); 2]);
        let (outcome, writes, reset) = cold(&store, storage, under(layout));
        assert_eq!(outcome, MetadataOutcome::Open);
        assert_eq!(writes, ROOTS, "{layout:?}: the cold RESET");
        assert!(used_behind_the_roots(&store), "{layout:?}: the cold RESET");
        assert_eq!(roots_of(&store, storage.units), [Some(reset); 2]);
    }
}

#[test]
fn a_start_under_the_admitted_layout_behind_an_unbound_format_clears_the_region_ahead_of_its_roots()
{
    for first in [unbound as fn() -> ServingAuthority, || under(PLAN)] {
        let store = used_media(1 << 22);
        let (outcome, writes, formatted) = cold(&store, SMALL, first());
        assert_eq!((outcome, &writes[..]), (MetadataOutcome::Open, &ROOTS[..]));
        assert!(used_behind_the_roots(&store));
        let (outcome, writes, reset) = cold(&store, SMALL, under(SMALL));
        assert_eq!(outcome, MetadataOutcome::Open);
        assert_eq!(writes, small_clear());
        holds_zeros_in(&store, SMALL_AT as usize..40 * 4096);
        assert!(reset > formatted);
        assert_eq!(roots_of(&store, SOAK_UNITS), [Some(reset); 2]);
    }
}

#[test]
fn a_start_on_the_plan_s_storage_behind_the_soak_s_format_is_refused_and_formats_behind_a_clear_once_the_roots_are_zeroed()
 {
    let store = used_media(1 << 24);
    let (outcome, writes, _) = cold(&store, SMALL, unbound());
    assert_eq!((outcome, &writes[..]), (MetadataOutcome::Open, &ROOTS[..]));
    let before = store.borrow().clone();
    let (outcome, writes, _) = cold(&store, PLAN, under(PLAN));
    assert_eq!(outcome, MetadataOutcome::FormatMismatch);
    assert_eq!(writes, []);
    assert!(
        *store.borrow() == before,
        "the refused start changed the media"
    );
    store.borrow_mut()[..ROOT_AREA].fill(0);
    let (outcome, writes, session) = cold(&store, PLAN, under(PLAN));
    assert_eq!(outcome, MetadataOutcome::Open);
    assert_eq!(writes, plan_clear());
    assert!(
        store.borrow()[PLAN_AT as usize..1240 * 4096]
            .iter()
            .all(|&byte| byte == 0),
        "the region reads zero"
    );
    assert_eq!(roots_of(&store, PLAN.units), [Some(session); 2]);
}

#[test]
fn a_start_under_the_plan_s_layout_behind_a_format_under_the_small_one_clears_the_plan_s_region() {
    let store = used_media(1 << 24);
    let (outcome, writes, formatted) = cold(&store, PLAN, under(SMALL));
    assert_eq!((outcome, &writes[..]), (MetadataOutcome::Open, &ROOTS[..]));
    assert!(used_behind_the_roots(&store));
    let (outcome, writes, reset) = cold(&store, PLAN, under(PLAN));
    assert_eq!(outcome, MetadataOutcome::Open);
    assert_eq!(writes, plan_clear());
    holds_zeros_in(&store, PLAN_AT as usize..1240 * 4096);
    assert!(reset > formatted);
    assert_eq!(roots_of(&store, PLAN.units), [Some(reset); 2]);
}

#[test]
fn an_adoption_under_an_unbound_authority_writes_both_roots_and_no_byte_of_the_region() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
        let under = |attempts| {
            ServingAuthority::fixture_under(session_at(1, attempts))
                .store_labeled(StoreLabel::Unrecorded)
        };
        let store = used_media(1 << 22);
        {
            let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
            let (disk, control) = device(&store, 16_384);
            let mut volume = attach_with(&storage, &arena, disk, under(2));
            let outcome = run(&mut volume, &control, 64);
            assert_eq!(outcome, MetadataOutcome::Unformatted, "{write:?}");
            volume
                .format_from(fixture_format)
                .expect("two invalid roots");
            assert_eq!(run(&mut volume, &control, 64), MetadataOutcome::Open);
        }
        assert!(used_behind_the_roots(&store), "{write:?}: the format");

        let (storage, arena) = (storage_under(SMALL), arena_maintaining(1, 16_384));
        let (disk, control) = device(&store, 16_384);
        let mut volume = attach_with(&storage, &arena, disk, under(3));
        let outcome = run(&mut volume, &control, 64);
        assert_eq!(outcome, MetadataOutcome::Bootstrapping, "{write:?}");
        assert!(volume.adoption().is_some(), "{write:?}");
        assert_eq!(written(&control), [], "{write:?}: ahead of the adoption");

        volume.adopt();
        let outcome = run(&mut volume, &control, 64);
        assert_eq!(outcome, MetadataOutcome::Open, "{write:?}");
        assert_eq!(written(&control), ROOTS, "{write:?}: the adoption");
        assert!(used_behind_the_roots(&store), "{write:?}: the adoption");
        assert_eq!(roots_of(&store, SOAK_UNITS), [Some(volume.session()); 2]);
    }
}
