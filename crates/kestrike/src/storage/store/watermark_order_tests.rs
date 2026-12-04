//! A watermark's marks stand in entry order, one mark an entry, in whatever order results arrive and in whatever
//! order a file's slots hold them: every lookup searches that order, and the encoding writes it.

use super::{ENTRY, SLOT, Watermark, sealed};
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Version};

/// The keys the cases mark: four shard records and three pages, in key order.
fn keys() -> Vec<Key> {
    let shard = |n| Shard::new(n).unwrap();
    let mut keys: Vec<Key> = (1..=4).map(|n| Key::Shard(shard(n))).collect();
    keys.extend([
        Key::Page(shard(1), 0),
        Key::Page(shard(1), 7),
        Key::Page(shard(3), 2),
    ]);
    keys
}

/// The version and value the cases observe for the key at `index`, distinct for each key.
fn result(index: usize) -> (Version, (u64, u32)) {
    let n = index as u64 + 1;
    (Version::new(10 + n).unwrap(), (100 + n, n as u32))
}

/// A watermark that observed each key of [`keys`] once, taking them in `order`.
fn observed(order: &[usize]) -> Watermark {
    let keys = keys();
    let mut mark = Watermark::default();
    for &index in order {
        assert_eq!(mark.observe(keys[index], result(index)), Ok(true));
    }
    mark
}

/// Results that arrive in descending key order, and in an order that lands marks ahead of, between and behind the
/// marks held, leave the watermark that ascending arrival leaves, with the same encoding, and every key's mark is
/// found where the search looks for it.
#[test]
fn marks_observed_in_any_order_stand_in_entry_order() {
    let ascending = observed(&[0, 1, 2, 3, 4, 5, 6]);
    assert!(
        ascending
            .marks
            .is_sorted_by(|(low, _), (high, _)| low < high)
    );
    for order in [[6, 5, 4, 3, 2, 1, 0], [3, 0, 6, 1, 5, 2, 4]] {
        let mark = observed(&order);
        assert_eq!(mark, ascending, "arrival order {order:?}");
        assert_eq!(mark.encode(), ascending.encode(), "arrival order {order:?}");
        for (index, key) in keys().into_iter().enumerate() {
            assert_eq!(mark.held(&key), Some(result(index).0), "{key:?}");
            assert_eq!(mark.check(key, result(index)), Ok(()), "{key:?}");
            assert!(mark.absent(key).is_err(), "{key:?}");
        }
    }
}

/// A second result of a held key replaces that key's mark where it stands and adds none.
#[test]
fn a_held_keys_result_raises_its_own_mark_and_adds_none() {
    let mut mark = observed(&[3, 0, 6, 1, 5, 2, 4]);
    let before = mark.clone();
    let raised = (Version::new(40).unwrap(), (400, 9));
    assert_eq!(mark.observe(keys()[5], raised), Ok(true));
    assert_eq!(mark.marks.len(), before.marks.len());
    for (index, key) in keys().into_iter().enumerate() {
        let expected = if index == 5 {
            raised.0
        } else {
            result(index).0
        };
        assert_eq!(mark.held(&key), Some(expected), "{key:?}");
    }
    assert_eq!(mark.observe(keys()[5], raised), Ok(false));
}

/// A file whose slots hold the marks in descending key order, each sealed at its own index, decodes to the
/// watermark that holds them in entry order: the one the same marks in ascending slots decode to.
#[test]
fn a_file_with_its_marks_in_descending_slots_decodes_to_the_marks_in_entry_order() {
    let ascending = observed(&[0, 1, 2, 3, 4, 5, 6]);
    let file = ascending.encode();
    let marks = ascending.marks.len();
    let entry = |index: usize| file[SLOT * (1 + index)..][..ENTRY].to_vec();
    let mut reversed = file.clone();
    for index in 0..marks {
        let slot = sealed(index, entry(marks - 1 - index));
        reversed[SLOT * (1 + index)..][..SLOT].copy_from_slice(&slot);
    }
    assert_ne!(reversed, file);
    let decoded =
        Watermark::decode(&reversed).expect("each key once, each slot sealed at its index");
    assert_eq!(decoded, ascending);
    for (index, key) in keys().into_iter().enumerate() {
        assert_eq!(decoded.held(&key), Some(result(index).0), "{key:?}");
    }
    assert_eq!(decoded.encode(), file);
}
