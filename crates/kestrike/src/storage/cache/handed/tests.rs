use super::*;
use crate::storage::page_coverage::key_on;

const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();

/// Pages 1 and 3 of four.
fn saturated() -> Saturated {
    Saturated::of([false, true, false, true]).expect("two pages are saturated")
}

fn member(page: u16, nth: usize) -> Identity {
    Identity {
        key: key_on(page, PAGES, nth),
        allocation: 7 << 32 | nth as u64,
        session: 3 << 32 | 4,
        version: 90 + nth as u64,
    }
}

fn digest(pages: &Saturated, members: &[Identity]) -> Handed {
    let sum = (members.iter()).fold(0u128, |sum, member| sum.wrapping_add(pages.term(member)));
    pages.handed(sum)
}

#[test]
fn one_set_has_one_digest_in_every_order_of_its_members() {
    let pages = saturated();
    let [a, b, c] = [member(1, 0), member(1, 1), member(3, 0)];
    let one = digest(&pages, &[a, b, c]);
    for order in [[a, c, b], [b, a, c], [b, c, a], [c, a, b], [c, b, a]] {
        assert_eq!(digest(&pages, &order), one);
    }
}

/// SAME-SET: a member more, a member less and a change of any one field of one member each give another digest.
#[test]
fn a_set_that_differs_in_one_member_or_in_one_field_has_another_digest() {
    let pages = saturated();
    let (held, lone) = (member(1, 0), member(3, 0));
    let one = digest(&pages, &[held, lone]);
    let changed = [
        ("no member", vec![]),
        ("a member less", vec![held]),
        ("a member more", vec![held, lone, member(3, 1)]),
        (
            "another key",
            vec![
                Identity {
                    key: key_on(1, PAGES, 5),
                    ..held
                },
                lone,
            ],
        ),
        (
            "another allocation",
            vec![
                Identity {
                    allocation: held.allocation + 1,
                    ..held
                },
                lone,
            ],
        ),
        (
            "another session",
            vec![
                Identity {
                    session: held.session + 2,
                    ..held
                },
                lone,
            ],
        ),
        (
            "another version",
            vec![
                Identity {
                    version: held.version + 1,
                    ..held
                },
                lone,
            ],
        ),
    ];
    for (what, members) in changed {
        assert_ne!(digest(&pages, &members), one, "{what}");
    }
}

#[test]
fn a_member_on_a_page_that_is_not_saturated_adds_nothing() {
    let pages = saturated();
    for page in [0, 2] {
        assert_eq!(pages.term(&member(page, 0)), 0, "page {page}");
    }
    for page in [1, 3] {
        assert_ne!(pages.term(&member(page, 0)), 0, "page {page}");
    }
}

/// The digest also names the pages: one page more or less, or another shard size, changes it with no member on any.
#[test]
fn another_set_of_saturated_pages_has_another_digest_with_no_member_on_them() {
    let sets = [
        vec![false, true, false, true],
        vec![false, true, false, false],
        vec![false, true, true, true],
        vec![false, true, false, true, false],
    ];
    let digests: Vec<Handed> = (sets.iter())
        .map(|set| digest(&Saturated::of(set.iter().copied()).unwrap(), &[]))
        .collect();
    for (at, one) in digests.iter().enumerate() {
        assert_ne!(one.bytes(), [0; 16]);
        assert!(!digests[at + 1..].contains(one), "set {at} shares a digest");
    }
}

#[test]
fn no_saturated_page_hands_nothing() {
    assert_eq!(Saturated::of([]), None);
    assert_eq!(Saturated::of([false; 4]), None);
}

/// The outgoing owner and the next one compute the digest in two builds, so its function is part of the record's
/// format.
#[test]
fn the_digest_is_one_fixed_function_of_the_set() {
    let pages = saturated();
    let empty = digest(&pages, &[]).bytes();
    let held = digest(&pages, &[member(1, 0), member(3, 0)]).bytes();
    assert_eq!(
        (empty, held),
        (
            [
                12, 118, 98, 40, 7, 157, 27, 71, 126, 175, 187, 172, 225, 64, 152, 57
            ],
            [
                65, 22, 203, 102, 238, 215, 19, 25, 20, 72, 230, 235, 111, 38, 99, 1
            ],
        )
    );
}
