//! A store put back to an earlier state of its own, records and pages together, under the volume as it stands.

use super::*;

fn epoch(store: &Shared) -> u32 {
    stored_record(store).attempts
}

fn stale(opened: &Opened, covered: &[u8]) -> (String, Vec<u8>) {
    match opened {
        Opened::Live {
            reason,
            warm,
            served,
            ..
        } => {
            let stale = (covered.iter().copied())
                .filter(|n| matches!(served.get(n), Some(Got::Bytes(_))))
                .collect();
            (
                format!("live, {reason}, warm {warm}, {} hits", hits(served)),
                stale,
            )
        }
        Opened::Short { exit, outcome } => (format!("short of live: {exit} {outcome}"), Vec::new()),
        Opened::Panicked(text) => (format!("panicked: {text}"), Vec::new()),
    }
}

fn case(what: &str, at: &str, copy: &Shared, left: &Left) -> Vec<u8> {
    let (before, last) = (epoch(copy), epoch(&left.store));
    let store = copied_store(copy);
    let opened = restart_over(&store, &copied_media(&left.media), false, &Start::Owner);
    let (word, stale) = stale(&opened, &left.covers_acked);
    println!(
        "ROW|{what}|{at}|the copy holds E={before}, the last tenure E={last}, the start took E={}|{word}|keys of acknowledged INVALIDATEs {:?}|served {stale:?}",
        epoch(&store),
        left.covers_acked
    );
    stale
}

/// The copy is taken with the owner at rest ahead of the last tenure, or inside it at round `round`.
#[test]
fn week_store_put_back() {
    let shape = Shape {
        cover: true,
        ..PLAIN
    };
    let ran = |seed: u64, cut: Option<(u64, u64)>| {
        let (mut choices, mut fills) = (Choices::of(seed), 0);
        let volume = warm_volume_certified(0);
        let copy = copied_store(&volume.0);
        let held = warm_objects();
        let left = tenure(
            volume,
            &held,
            &mut choices,
            &mut fills,
            shape,
            &Start::Owner,
            cut,
        );
        (
            copy,
            left.unwrap_or_else(|failure| panic!("seed {seed}: {failure}")),
        )
    };
    let mut served = Vec::new();
    for seed in 0..6 {
        let (copy, left) = ran(seed, None);
        assert!(
            !left.covers_acked.is_empty(),
            "premise: the tenure acknowledged an INVALIDATE"
        );
        let own = case(
            "the store as it stands",
            &format!("seed {seed}"),
            &left.store,
            &left,
        );
        assert_eq!(
            own,
            Vec::<u8>::new(),
            "premise: a start over the store as it stands serves none"
        );
        let stale = case(
            "the store put back to ahead of the last tenure",
            &format!("seed {seed}"),
            &copy,
            &left,
        );
        served.push((seed, u64::MAX, stale));
        let span = left.rounds - left.first;
        for part in 1..8 {
            let round = span * part / 8;
            let (_, at) = ran(seed, Some((round, 2)));
            let stale = case(
                "the store put back to a moment inside the last tenure",
                &format!(
                    "seed {seed}, round {round} of {span}, {} acknowledged by then",
                    at.covers_acked.len()
                ),
                &at.store,
                &left,
            );
            served.push((seed, round, stale));
        }
    }
    served.retain(|(_, _, stale)| !stale.is_empty());
    assert_eq!(
        served,
        [],
        "a start over a store put back serves bytes that an acknowledged INVALIDATE took away"
    );
}

type History = Vec<(Key, Vec<Vec<u8>>)>;

/// The versions of each record of `store`, with the shard record under the file store's namespace.
fn filed(store: &Shared) -> History {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let keys: Vec<Key> = store.keys().copied().collect();
    let renamed = |key: &Key, value: &[u8]| match key {
        Key::Shard(_) => {
            let mut record = ShardRecord::decode(value).unwrap();
            record.namespace = crate::soak::WEEK_NAMESPACE;
            record.encode()
        }
        _ => value.to_vec(),
    };
    (keys.iter())
        .map(|key| {
            let versions = store.versions(key).iter();
            (
                *key,
                versions.map(|item| renamed(key, &item.value)).collect(),
            )
        })
        .collect()
}

/// The records `read` from the file store as a store of the simulation, under that store's own namespace.
fn loaded(read: Vec<(Key, Vec<u8>)>, like: &Shared) -> Shared {
    use crate::failover::records::Record;
    use crate::storage::store::Store;
    use crate::storage::store::sim::SimStore;
    let mut store = SimStore::new();
    store.namespace = like.0.borrow().namespace;
    for (key, value) in read {
        let value = match key {
            Key::Shard(_) => {
                let mut record = ShardRecord::decode(&value).unwrap();
                record.namespace = store.namespace;
                record.encode()
            }
            _ => value,
        };
        let _ = store.write(&key, &crate::storage::store::Write::Create(value));
    }
    Shared(Rc::new(RefCell::new(store)))
}

type Files = Vec<(std::path::PathBuf, Vec<u8>)>;

fn files(dir: &std::path::Path) -> Files {
    let entries = std::fs::read_dir(dir).unwrap();
    let files = entries.map(|entry| {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    });
    files.collect()
}

/// A tenure over a warm volume acknowledges its INVALIDATEs and stops clean. Its host's state directory holds the
/// store's files, and a copy of that directory from ahead of the tenure is put back whole. A start over the store
/// that directory then holds, by the store client's own open and reads, serves no byte that an acknowledged
/// INVALIDATE took away: it is refused, or it answers each such key missing.
#[test]
fn a_state_directory_put_back_serves_no_byte_that_an_acknowledged_invalidate_took_away() {
    use std::os::unix::fs::PermissionsExt;
    let (mut choices, mut fills) = (Choices::of(0), 0);
    let volume = warm_volume_certified(0);
    let earlier = copied_store(&volume.0);
    let held = warm_objects();
    let shape = Shape {
        cover: true,
        ..PLAIN
    };
    let start = Start::Owner;
    let left = tenure(volume, &held, &mut choices, &mut fills, shape, &start, None).unwrap();

    let state = crate::bind::authority_tests::scratch_state();
    let lock = || crate::bind::OwnerLock::acquire(&state).unwrap();
    let store = state.join("soak-store");
    let keys: Vec<Key> = filed(&left.store).into_iter().map(|(key, _)| key).collect();
    crate::soak::week_laid(&lock(), &filed(&earlier)).unwrap();
    let copy = files(&store);
    crate::soak::week_laid(&lock(), &filed(&left.store)).unwrap();
    let stands = crate::soak::week_read(&lock(), keys.clone()).unwrap();
    for (path, _) in files(&store) {
        std::fs::remove_file(path).unwrap();
    }
    for (path, bytes) in &copy {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let back = crate::soak::week_read(&lock(), keys);
    std::fs::remove_dir_all(state.parent().unwrap()).unwrap();

    let took = |n: &u8, bytes: &Vec<u8>| {
        let filled = |mutation: &Mutation| *mutation == Mutation::Fill(*n, bytes.clone());
        held.get(n) == Some(bytes) || left.acked.iter().any(filled)
    };
    let gone = |read: Vec<(Key, Vec<u8>)>| {
        let store = loaded(read, &left.store);
        let media = copied_media(&left.media);
        match restart_over(&store, &media, false, &start) {
            Opened::Live { served, reason, .. } => {
                println!(
                    "ROW|a state directory put back|the start took E={}|{reason}",
                    epoch(&store)
                );
                let covered = left.covers_acked.iter().copied();
                let served = covered.filter(|n| match served.get(n) {
                    Some(Got::Bytes(bytes)) => {
                        assert!(
                            took(n, bytes),
                            "the bytes are a FILL's of ahead of the INVALIDATE"
                        );
                        true
                    }
                    _ => false,
                });
                served.collect::<Vec<u8>>()
            }
            _ => Vec::new(),
        }
    };
    assert_eq!(
        gone(stands),
        [0; 0],
        "the control: the directory as it stands"
    );
    let Ok(back) = back else { return };
    let served = gone(back);
    assert_eq!(
        served,
        [0; 0],
        "of the keys {:?}, whose INVALIDATEs the tenure at E={} acknowledged, the start behind the copy serves these",
        left.covers_acked,
        epoch(&left.store)
    );
}
