use super::*;

fn members(count: usize) -> Vec<CaptureEntry> {
    (0..count)
        .map(|at| entry(at + 300, 2, 64 * (at as u64 + 300)))
        .collect()
}

fn leafed(entries: &[CaptureEntry], sizes: &[usize]) -> Vec<Box<[u8; UNIT_LEN]>> {
    assert_eq!(
        sizes.iter().sum::<usize>(),
        entries.len(),
        "every member has its leaf"
    );
    let packed = encode(Crc32c::detect(), checkpoint(CAPTURE), entries, u32::MAX).unwrap();
    let start = layout().1.header_bytes();
    let row = |at: usize| {
        let from = start + 8 + (at % ROWS) * ROW_LEN;
        &packed[1 + at / ROWS][from..from + ROW_LEN]
    };
    let mut units = vec![packed[0].clone()];
    let count = sizes.len() as u32 + 1;
    units[0][start + 16..start + 20].copy_from_slice(&count.to_le_bytes());
    reseal(&mut units[0], 0);
    let mut at = 0;
    for (leaf, &size) in sizes.iter().enumerate() {
        let mut unit = Box::new([0u8; UNIT_LEN]);
        unit[start..start + 4].copy_from_slice(&(size as u32).to_le_bytes());
        for place in 0..size {
            let from = start + 8 + place * ROW_LEN;
            unit[from..from + ROW_LEN].copy_from_slice(row(at));
            at += 1;
        }
        reseal(&mut unit, leaf + 1);
        units.push(unit);
    }
    units
}

#[test]
fn outside_probe_leaf_units_through_the_slot_decode() {
    if std::env::var("OUTSIDE_LEAF").is_err() {
        return;
    }
    let loose = std::env::var_os("OUTSIDE_LOOSE_UNITS").is_some();
    let sizes = [30usize, 41, 25, 41, 17, 1, 40];
    let entries = members(sizes.iter().sum());
    let packed = encode(Crc32c::detect(), checkpoint(CAPTURE), &entries, u32::MAX).unwrap();
    let twin = whole(decode(&packed, 0..packed.len()).finish());
    assert_eq!(
        twin,
        crate::storage::recovery::GuardedLoad::Warm(entries.clone()),
        "the packed twin loads"
    );
    let units = leafed(&entries, &sizes);
    println!(
        "L loose {loose} members {} packed units {} leaf units {}",
        entries.len(),
        packed.len(),
        units.len()
    );
    let slot = decode(&units, 0..units.len()).finish();
    println!(
        "L whole slot: damage {:?}",
        slot.damage.as_ref().map(|damage| damage.first)
    );
    let load = slot.load();
    match &load {
        crate::storage::recovery::GuardedLoad::Warm(found) => {
            println!("L whole slot: warm, {} entries", found.len())
        }
        crate::storage::recovery::GuardedLoad::Cold { entries, refusal } => {
            println!("L whole slot: cold {refusal:?}, {} entries", entries.len());
        }
    }
    if loose {
        assert_eq!(load, twin, "leaf units load to the packed twin's entries");
        let backward = whole(decode(&units, (0..units.len()).rev()).finish());
        assert_eq!(backward, twin, "in any arrival order");
    } else {
        assert!(
            matches!(load, crate::storage::recovery::GuardedLoad::Cold { .. }),
            "the reader's rule refuses them"
        );
    }
    let lost = 3;
    let mut fed = decode(&units, (0..units.len()).filter(|&at| at != lost));
    fed.land(lost, &[]);
    let (damage, load) = damaged(fed.finish());
    let kept: usize = sizes
        .iter()
        .enumerate()
        .filter(|&(leaf, _)| leaf + 1 != lost)
        .map(|(_, &size)| size)
        .sum();
    match &load {
        crate::storage::recovery::GuardedLoad::Warm(found) => {
            println!(
                "L one leaf unread: damage {:?} warm, {} entries of {kept} on the other leaves",
                damage.first,
                found.len()
            );
        }
        crate::storage::recovery::GuardedLoad::Cold { entries, refusal } => {
            println!(
                "L one leaf unread: damage {:?} cold {refusal:?}, {} entries",
                damage.first,
                entries.len()
            );
        }
    }
    if loose {
        let crate::storage::recovery::GuardedLoad::Warm(found) = load else {
            panic!("a lost leaf costs its own members alone");
        };
        assert_eq!(found.len(), kept);
    }
}
