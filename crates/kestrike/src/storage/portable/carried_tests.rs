use super::carried::Carried;
use super::pair::PortableExpiry;
use super::recovery::malformed;

fn pair(deadline_ns: u64, lifetime_ms: u32) -> Carried {
    Carried::Pair(PortableExpiry {
        deadline_ns,
        lifetime_ms,
    })
}

#[test]
fn the_twelve_bytes_read_as_a_pair_a_live_second_or_neither() {
    assert_eq!(Carried::of((0, 0)), Carried::Neither);
    assert_eq!(Carried::of((0, 5)), Carried::Live(5));
    assert_eq!(Carried::of((0, u32::MAX)), Carried::Live(u32::MAX));
    assert_eq!(Carried::of((9, 0)), pair(9, 0));
    assert_eq!(Carried::of((9_000_000, 5)), pair(9_000_000, 5));
    assert_eq!(Carried::of((u64::MAX, u32::MAX)), pair(u64::MAX, u32::MAX));
}

#[test]
fn a_device_entry_s_pair_and_second_fold_into_one_reading() {
    for (stored, live_s, carried) in [
        ((0, 0), 0, Carried::Neither),
        ((0, 0), 7, Carried::Live(7)),
        ((9_000_000, 5), 0, pair(9_000_000, 5)),
        ((9_000_000, 5), 7, pair(9_000_000, 5)),
        ((0, 5), 0, pair(1, 5)),
        ((0, 5), 7, pair(1, 5)),
        ((9, 0), 7, pair(9, 0)),
    ] {
        let bytes = Carried::stored(stored, live_s);
        assert_eq!(Carried::of(bytes), carried, "{stored:?} beside {live_s}");
    }
    assert!(malformed(Carried::stored((0, 5), 7)));
    assert!(malformed(Carried::stored((9, 0), 7)));
}

#[test]
fn a_live_second_and_neither_leave_a_slot_the_absent_pair() {
    assert_eq!(Carried::Live(7).pair(), PortableExpiry::ABSENT);
    assert_eq!(Carried::Neither.pair(), PortableExpiry::ABSENT);
    let held = PortableExpiry {
        deadline_ns: 9_000_000,
        lifetime_ms: 5,
    };
    assert_eq!(Carried::Pair(held).pair(), held);
}
