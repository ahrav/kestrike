//! One selected root supplies the cursor, the written count and every mapping read from the head.

use super::pages_tests::{Kept, entry};
use super::{Edit, Error, Map, Mapping, Op, PageId, Place, Refused, Stored};

pub(super) fn no_alloc<T>(call: impl FnOnce() -> T) -> T {
    let before = crate::instrument::allocations();
    let value = call();
    assert_eq!(crate::instrument::allocations(), before);
    value
}

#[test]
fn an_entry_without_blocks_moves_the_cursor_alone() {
    let mut pages = Kept(Vec::with_capacity(2));
    let mut map = Map::open(8, Op(0), None, 0).unwrap();
    let data = [3, 4].map(|p| Stored {
        place: Place(p * 4096),
        word: 17,
    });
    for (op, edit) in [
        (1, Edit::Pass),
        (2, Edit::Write(0, 0, &data[..1])),
        (3, Edit::Pass),
    ] {
        let applied = no_alloc(|| map.apply(&mut pages, Op(op), edit)).unwrap();
        assert!(applied.retired.is_empty());
        assert_eq!(applied.page_changes().len(), usize::from(op == 2));
    }
    let mut map = Map::open(8, Op(3), map.map_root(), map.written()).unwrap();
    assert_eq!(map.read(&mut pages, 0).unwrap().unwrap().birth, Op(2));
    assert_eq!(
        map.apply(&mut pages, Op(3), Edit::Write(0, 0, &data[1..])),
        Err(Error::Refused(Refused::Order)),
        "the reopened head already passed op 3"
    );
    let applied = map
        .apply(&mut pages, Op(4), Edit::Write(0, 0, &data[1..]))
        .unwrap();
    assert_eq!(applied.retired, &[Place(3 * 4096)]);
    assert_eq!(
        map.read(&mut pages, 0).unwrap(),
        Some(Mapping {
            stored: data[1],
            birth: Op(4),
            view: 0
        })
    );
}

#[test]
fn a_checked_single_head_moves_without_rebooking() {
    let mut pages = Kept(Vec::with_capacity(4));
    let [old, new, other] = [(4, 17), (5, 29), (6, 41)].map(|(p, word)| Stored {
        place: Place(p * 4096),
        word,
    });
    let mut map = Map::open(8, Op(2), None, 0).unwrap();
    map.apply(&mut pages, Op(3), Edit::Write(0, 1, &[old]))
        .unwrap();
    let mut donor = Map::open(8, Op(6), None, 0).unwrap();
    donor
        .apply(&mut pages, Op(7), Edit::Write(0, 2, &[new, other]))
        .unwrap();
    let root = donor.map_root();
    no_alloc(|| map.rebind(Op(7), root, 2)).unwrap();
    assert_eq!(map.written(), 2);
    for (root, count) in [(None, 1), (root, 0), (root, 9)] {
        assert_eq!(
            no_alloc(|| map.rebind(Op(9), root, count)),
            Err(Refused::Limits)
        );
        assert_eq!(
            Map::open(8, Op(9), root, count).err(),
            Some(Refused::Limits)
        );
    }
    assert_eq!(map.map_root(), root);
    for (at, stored) in [(0, new), (1, other)] {
        assert_eq!(
            map.read(&mut pages, at),
            Ok(Some(Mapping {
                stored,
                birth: Op(7),
                view: 2
            }))
        );
    }
    for op in [4, 9] {
        assert_eq!(
            map.apply(&mut pages, Op(op), Edit::Pass),
            Err(Error::Refused(Refused::Order)),
            "op 8 is the next entry"
        );
    }
    no_alloc(|| map.apply(&mut pages, Op(8), Edit::Pass)).unwrap();
    no_alloc(|| map.rebind(Op(3), None, 0)).unwrap();
    assert_eq!(map.read(&mut pages, 0), Ok(None));
    no_alloc(|| map.apply(&mut pages, Op(4), Edit::Pass)).unwrap();
    assert_eq!(Map::open(0, Op(0), None, 0).err(), Some(Refused::Limits));
    assert_eq!(
        Map::open(54_760_833_025, Op(0), None, 0).err(),
        Some(Refused::Limits)
    );
}

#[test]
fn laying_a_mark_keeps_the_place_but_replacing_the_place_retires_it() {
    let mut pages = Kept(Vec::with_capacity(5));
    let mut map = Map::open(3, Op(2), None, 0).unwrap();
    let old = entry(0, 0);
    let marked = entry(0, 1 << 63);
    for value in [old, entry(0, 1 << 62), marked] {
        assert!(
            no_alloc(|| map.lay(&mut pages, 0, &[Some(value)]))
                .unwrap()
                .retired
                .is_empty(),
            "changing only marks gives no place back"
        );
    }
    let root = map.map_root();
    for (value, why) in [
        (
            Mapping {
                birth: Op(3),
                ..old
            },
            Refused::Order,
        ),
        (entry(1 << 36, 0), Refused::Entry),
    ] {
        assert_eq!(
            map.lay(&mut pages, 0, &[Some(value)]),
            Err(Error::Refused(why))
        );
        assert_eq!(map.map_root(), root);
    }
    assert_eq!(no_alloc(|| map.read(&mut pages, 0)), Ok(Some(marked)));
    map.apply(&mut pages, Op(3), Edit::Pass).unwrap();
    let other = Mapping {
        stored: Stored {
            place: Place(4096),
            ..old.stored
        },
        ..old
    };
    assert_eq!(
        map.lay(&mut pages, 0, &[Some(other)]).unwrap().retired,
        &[marked.stored.place]
    );
    assert_eq!(map.written(), 1);
    assert_eq!(
        map.lay(&mut pages, 0, &[None]).unwrap().retired,
        &[other.stored.place]
    );
    assert_eq!((map.map_root(), map.written()), (None, 0));
}

#[test]
fn the_last_block_needs_four_directories_and_one_leaf() {
    let last = 54_760_833_023;
    let mut map = Map::open(last + 1, Op(0), None, 0).unwrap();
    let mut pages = Kept(Vec::with_capacity(5));
    let stored = Stored {
        place: Place(0),
        word: 0,
    };
    let applied =
        no_alloc(|| map.apply(&mut pages, Op(1), Edit::Write(last, 0, &[stored]))).unwrap();
    assert_eq!(applied.page_changes().len(), 5);
    assert_eq!(map.map_root(), PageId::new(5));
    assert_eq!(
        map.read(&mut pages, last),
        Ok(Some(Mapping {
            stored,
            birth: Op(1),
            view: 0
        }))
    );
    assert_eq!(
        map.read(&mut pages, last + 1),
        Err(Error::Refused(Refused::Span))
    );
}

#[cfg(debug_assertions)]
#[test]
fn a_failed_retirement_reservation_refuses_the_open() {
    let before = crate::instrument::refusals();
    crate::instrument::refuse_next();
    let failed = Map::open(8, Op(0), None, 0).err();
    assert_eq!(crate::instrument::refusals(), before + 1);
    assert_eq!(failed, Some(Refused::Memory));
}

#[test]
fn every_prefix_of_the_hand_tape_replays_to_the_same_head() {
    let mut history = Vec::new();
    let mut expected = vec![[None; 8]];
    let mut released = Vec::new();
    let mut places = 0;
    let tape = include_str!("fixtures/one-head.txt");
    let mut lines = tape.lines().skip(1);
    while let Some(action) = lines.next() {
        let mut fields = action.split_ascii_whitespace();
        let kind = fields.next().unwrap();
        let range = fields.nth(1).unwrap();
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let (first, last) = (
            first.parse::<usize>().unwrap(),
            last.parse::<usize>().unwrap(),
        );
        let mut push = |at: usize, n: usize, data: Option<Stored>| {
            let mut image = *expected.last().unwrap();
            let slots = &mut image[at..at + n];
            released.push(
                slots
                    .iter()
                    .flatten()
                    .map(|e: &Mapping| e.stored.place)
                    .collect::<Vec<_>>(),
            );
            history.push((at as u64, n as u8, data));
            slots.fill(data.map(|stored| Mapping {
                stored,
                birth: Op(history.len() as u64),
                view: 0,
            }));
            expected.push(image);
        };
        match kind {
            "discard" => push(first, last + 1 - first, None),
            "write" | "zeros" => {
                for at in first..=last {
                    let stored = Stored {
                        place: Place(4096 * places),
                        word: 0x1fad_0000 | places as u32,
                    };
                    push(at, 1, Some(stored));
                    places += 1;
                }
            }
            _ => panic!("unknown operation {kind}"),
        }
        let written = expected.last().unwrap().iter().flatten().count();
        assert_eq!(
            lines.next().unwrap(),
            format!("= A written={written} held=0 uses={written}")
        );
    }
    assert_eq!(history.len(), 11);
    let mut roots = vec![None];
    let mut pages = Kept(Vec::with_capacity(80));
    for start in 0..=history.len() {
        let written = expected[start].iter().flatten().count() as u64;
        let mut map = Map::open(8, Op(start as u64), roots[start], written).unwrap();
        for i in start..=history.len() {
            if i > start {
                let (at, len, data) = &history[i - 1];
                let edit = match data {
                    Some(stored) => Edit::Write(*at, 0, std::slice::from_ref(stored)),
                    None => Edit::Discard(*at, *len),
                };
                let applied = no_alloc(|| map.apply(&mut pages, Op(i as u64), edit)).unwrap();
                assert_eq!(applied.retired, released[i - 1]);
                if start == 0 {
                    roots.push(map.map_root());
                }
            }
            assert_eq!(map.written(), expected[i].iter().flatten().count() as u64);
            for (at, want) in expected[i].into_iter().enumerate() {
                assert_eq!(
                    no_alloc(|| map.read(&mut pages, at as u64)),
                    Ok(want),
                    "prefix {start}, op {i}, block {at}"
                );
            }
        }
    }
}
