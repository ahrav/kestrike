use std::sync::atomic::Ordering;

use super::{
    Config, Fetched, Role, Round, Upload, UploadOutcome, Volume, configured, get, object_key,
    planned, put, tenure,
};
use crate::host::Exit;
use crate::net::owner_tests::OWNER;
use crate::storage::IO_UNIT;

const STANDS: u8 = 1;
const REMOVED: u8 = 2;
/// An object as long as the two that hold a made page. Its record shows where a body of that length starts.
const PLAIN: u8 = 3;
const MADE_OF_STANDS: u8 = 4;
const MADE_OF_REMOVED: u8 = 5;

/// The payload unit whose page names `key`, and the page.
///
/// # Panics
///
/// Unless one page alone names it.
fn first_page(volume: &Volume, payload: u64, key: u8) -> (u64, Vec<u8>) {
    let (media, named) = (volume.media.borrow(), object_key(key));
    let pages = (media.chunks(IO_UNIT)).enumerate().skip(payload as usize);
    let mut found = pages.filter(|(_, page)| page.windows(32).any(|bytes| bytes == named));
    let (unit, page) = found.next().expect("a stored object's first page names it");
    assert!(found.next().is_none(), "key {key}: one page names it");
    (unit as u64, page.to_vec())
}

/// Three pages of `fill`, with `page` where the record's second page lies: its first holds `ahead` bytes ahead of the
/// body.
fn body_over(ahead: usize, page: &[u8], fill: u8) -> Vec<u8> {
    let mut body = vec![fill; 3 * IO_UNIT];
    body[IO_UNIT - ahead..][..IO_UNIT].copy_from_slice(page);
    body
}

/// What a start behind the volume's last tenure installs, and what each key answers. With `names`, the tenure stands
/// until its shard record names a checkpoint of its own.
fn started_over(volume: &Volume, config: &Config, names: bool) -> (u64, Vec<(Fetched, Vec<u8>)>) {
    let plan = planned(config).expect("the configuration plans");
    let before = volume.shard().checkpoint;
    let (mut fetch, mut read, mut installed) = (None, Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        if read.len() == usize::from(MADE_OF_REMOVED) {
            let waits = names && volume.shard().checkpoint == before;
            round.stop.store(!waits, Ordering::Relaxed);
            return;
        }
        let key = object_key(read.len() as u8 + 1);
        read.extend(get(&mut round.clients[0], &mut fetch, key, round.now));
    };
    let restart = (Role::Restart, volume);
    let (exit, warm) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    (installed, read)
}

/// Two bodies hold a whole first page of another object's record on a page of their own: one of an object that stands,
/// and one of an object that an acknowledged INVALIDATE removed. A start from the journal and one from a checkpoint
/// serve both bodies whole, and take no object from either page.
#[test]
fn a_start_takes_no_object_from_a_body_that_holds_another_object_s_first_page() {
    let config = Config {
        volume_bytes: 1 << 28,
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the configuration plans");
    let payload = plan.layout().units;
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let mut objects = vec![
        vec![0xA1; 1_000],
        vec![0xA2; 1_000],
        vec![0xA3; 3 * IO_UNIT],
    ];
    let mut pages = Vec::new();
    let (mut upload, mut published, mut asked, mut removed): (Upload, _, _, _) =
        (None, 0, false, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        let client = &mut round.clients[0];
        if published == usize::from(PLAIN) && !removed {
            asked = asked || client.invalidate(object_key(REMOVED), 0, 0).is_ok();
            while let Some(done) = client.take_invalidated() {
                removed |= done.key == object_key(REMOVED);
            }
            if removed {
                let plain = first_page(&volume, payload, PLAIN).1;
                let ahead = (plain.windows(64)).position(|bytes| bytes == [0xA3; 64]);
                let ahead = ahead.expect("the body follows the header");
                for (of, fill) in [(STANDS, 0xA4), (REMOVED, 0xA5)] {
                    let page = first_page(&volume, payload, of).1;
                    objects.push(body_over(ahead, &page, fill));
                    pages.push(page);
                }
            }
            return;
        }
        let Some(object) = objects.get(published) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        let named = (object_key(published as u8 + 1), 0);
        if let Some(end) = put(client, &mut upload, named, object, round.now).0 {
            assert_eq!(end, UploadOutcome::Published, "object {}", published + 1);
            published += 1;
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert_eq!(exit, Exit::Stopped);
    for (key, page) in [MADE_OF_STANDS, MADE_OF_REMOVED].into_iter().zip(&pages) {
        let second = first_page(&volume, payload, key).0 as usize + 1;
        let second = &volume.media.borrow()[second * IO_UNIT..][..IO_UNIT];
        assert!(
            second == page,
            "premise: key {key}: the record's second page"
        );
    }
    let served = |key: u8| match key {
        REMOVED => (Fetched::Missing, Vec::new()),
        key => (Fetched::Complete, objects[usize::from(key) - 1].clone()),
    };
    let served: Vec<_> = (STANDS..=MADE_OF_REMOVED).map(served).collect();
    for names in [true, false] {
        let (installed, read) = started_over(&volume, &config, names);
        assert_eq!(installed, 4, "from the journal {names}");
        for (key, (read, served)) in (1..).zip(read.iter().zip(&served)) {
            assert!(read == served, "from the journal {names}: key {key}");
        }
    }
}
