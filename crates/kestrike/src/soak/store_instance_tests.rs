//! A read of one store directory written through a client of another. Two state directories each hold the
//! store's one shard key at one version, and a client refuses the other directory's read as a value of another
//! store instance, with its own record file left as it stood. A later store value over a read's own directory is
//! the same instance.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::tests::{Held, remove, state};
use super::*;
use crate::storage::store::{Alarm, Read};

/// A bump's result, the client's alarm behind it, and whether the shard record file kept every byte.
type Seen = (Result<(), StoreError>, Alarm, bool);

/// What a bump leaves where the client refused its read as a value of another store instance.
const REFUSED: Seen = (Err(StoreError::Namespace), Alarm::Namespace, true);

/// A new state directory whose store one run opened for `volume`, with the store's client and its read of the
/// shard record, which the run's create and bump left at version 2.
fn opened(name: &str, volume: &str) -> (PathBuf, Held, SoakClient, Read<ShardRecord>) {
    let state = state(name);
    let mut lock = Held::acquire(&state).unwrap();
    let Opened { mut client, .. } = volume_open(&mut lock, volume, Reach::Shared).unwrap();
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let read = client.read::<ShardRecord>(key).unwrap();
    (state, lock, client, read)
}

/// Bumps `read` through `client` and reads the shard record file of `state` before and behind the bump.
fn bump_seen<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    read: &Read<ShardRecord>,
    state: &Path,
) -> Seen {
    let record = state.join(STORE_DIR).join("shard-1");
    let held = fs::read(&record).unwrap();
    let bumped = client.bump(read).map(drop);
    (bumped, client.alarm(), fs::read(&record).unwrap() == held)
}

/// Two store directories hold shard 1 at one version, each behind its own run, under records that name two
/// volumes. The second directory's client refuses the first directory's read, withdraws, and leaves the second
/// directory's record file with every byte it held. The first directory's own client then commits the same read.
#[test]
fn a_read_of_one_store_directory_is_refused_through_a_client_of_another_with_nothing_written() {
    let (first, first_lock, mut own, read) = opened("instance-first", "vol-0a");
    let (second, second_lock, mut other, held) = opened("instance-second", "vol-0b");
    let versions = (read.version(), held.version());
    let volumes = (read.value().active, held.value().active);
    let crossed = bump_seen(&mut other, &read, &second);
    let through_own = bump_seen(&mut own, &read, &first);
    drop((own, other, first_lock, second_lock));
    remove(&first);
    remove(&second);
    assert_eq!(
        (versions.0, volumes.0 == volumes.1),
        (versions.1, false),
        "premise: both directories hold the shard key at one version, under records of two volumes"
    );
    assert_eq!(
        crossed, REFUSED,
        "the second directory's client on the first directory's read: the bump, the client's alarm behind it, \
         and whether the second directory's record file kept every byte"
    );
    assert_eq!(
        through_own,
        (Ok(()), Alarm::Clear, false),
        "the first directory's own client on the same read"
    );
}

fn crossed<S: Store, L: WatermarkLog>(
    (mut own, first): (Client<S, L>, &Path),
    (mut other, second): (Client<S, L>, &Path),
) -> [Seen; 2] {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let read = own.read::<ShardRecord>(key).unwrap();
    let held = other.read::<ShardRecord>(key).unwrap();
    assert_eq!(
        (read.version(), read.value().active == held.value().active),
        (held.version(), false),
        "premise: both directories hold the shard key at one version, under records of two volumes"
    );
    [
        bump_seen(&mut other, &read, second),
        bump_seen(&mut own, &read, first),
    ]
}

#[test]
fn a_read_of_one_store_directory_is_refused_through_a_shared_and_a_gated_client_of_another() {
    let shared = |lock: &OwnerLock| {
        let (dir, own) = store_dir(lock).unwrap();
        let (store, _) = Shared::over(dir, own).map_err(Unopened::text).unwrap();
        Client::open(store.clone(), store).unwrap()
    };
    let mut seen = Vec::new();
    for gated in [false, true] {
        let (first, first_lock, own, _) = opened(&format!("instance-own-{gated}"), "vol-0a");
        let (second, second_lock, other, _) = opened(&format!("instance-other-{gated}"), "vol-0b");
        drop((own, other));
        seen.push(match gated {
            false => crossed(
                (shared(&first_lock), &first),
                (shared(&second_lock), &second),
            ),
            true => crossed(
                (gated_client(&first_lock).unwrap().0, &first),
                (gated_client(&second_lock).unwrap().0, &second),
            ),
        });
        drop((first_lock, second_lock));
        remove(&first);
        remove(&second);
    }
    assert_eq!(
        seen,
        [[REFUSED, (Ok(()), Alarm::Clear, false)]; 2],
        "the shared constructor and the gated one: the second directory's client on the first directory's read, \
         then the first directory's own client on the same read"
    );
}

/// Negative control: a write the client accepts fails the case's comparison. The read is the client's own, so
/// the bump commits, the client stays admitted and the record file's bytes change.
#[test]
#[should_panic(expected = "left: (Ok(()), Clear, false)")]
fn negative_control_a_read_written_through_its_own_client_commits_and_changes_its_record() {
    let (state, lock, mut client, read) = opened("instance-control", "vol-0a");
    let through_own = bump_seen(&mut client, &read, &state);
    drop((client, lock));
    remove(&state);
    assert_eq!(
        through_own, REFUSED,
        "the client on its own read: the bump, the client's alarm behind it, and whether its record file kept \
         every byte"
    );
}

/// The file store reports its directory's device and inode, as the file system gives them for the store
/// directory's name.
#[test]
fn a_file_store_s_instance_is_its_directory_s_device_and_inode() {
    let state = state("instance-directory");
    let lock = Held::acquire(&state).unwrap();
    let (dir, owner) = store_dir(&lock).unwrap();
    let store = LocalStore::over(dir, owner).unwrap();
    let named = fs::metadata(state.join(STORE_DIR)).unwrap();
    let reported = store.instance();
    drop((store, lock));
    remove(&state);
    assert_eq!(reported, Instance::directory(named.dev(), named.ino()));
}

/// A client compares the instance ahead of each call. The one of a shared store is its directory's, and a client
/// reads it while another client of the directory is inside the store.
#[test]
fn a_shared_store_reports_its_directory_s_instance_while_another_client_holds_the_store() {
    let state = state("instance-held");
    let lock = Held::acquire(&state).unwrap();
    let (dir, owner) = store_dir(&lock).unwrap();
    let named = fs::metadata(state.join(STORE_DIR)).unwrap();
    let [held, other] = [dir.clone(), dir].map(|dir| {
        let (store, _) = Shared::over(dir, owner).map_err(Unopened::text).unwrap();
        store
    });
    let (tell, told) = mpsc::channel();
    let (asked, reported) = held.with(|_| {
        let asked = thread::spawn(move || tell.send(other.instance()));
        (asked, told.recv_timeout(Duration::from_secs(5)))
    });
    drop(asked.join());
    drop((held, lock));
    remove(&state);
    assert_eq!(reported, Ok(Instance::directory(named.dev(), named.ino())));
}

/// The instance is the directory's and not the store value's. A read made through one store value is sent
/// through the client of a later store value over the same directory: the later run moved the record to another
/// version, so the store refuses the write on its condition, the client stays admitted and the record file keeps
/// every byte.
#[test]
fn a_read_of_a_directory_is_sent_through_a_later_store_value_of_that_directory() {
    let (state, mut lock, client, read) = opened("instance-later", "vol-0a");
    drop(client);
    let Opened {
        client: mut later, ..
    } = volume_open(&mut lock, "vol-0a", Reach::Shared).unwrap();
    let through_later = bump_seen(&mut later, &read, &state);
    drop((later, lock));
    remove(&state);
    assert_eq!(
        through_later,
        (
            Err(StoreError::Refused(Refusal::Condition)),
            Alarm::Clear,
            true
        ),
        "the later store value's client on the earlier one's read: the bump, the client's alarm behind it, \
         and whether the record file kept every byte"
    );
}
