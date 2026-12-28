//! A warm open reads authorization from the directory held by admission even after the device path names `impostor`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::*;

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

fn authorization(file: &OwnerFile) -> String {
    let record = owner::Authorization {
        serial: super::super::sim::SERIAL.to_owned(),
        owner_sha256: super::super::tools::sha256_of(file.line().as_bytes()),
    };
    record.line()
}

/// `aside` receives the directory an admission held, and `impostor` takes its path.
struct Exchange {
    armed: Rc<Cell<bool>>,
    aside: PathBuf,
    impostor: PathBuf,
}

impl Exchange {
    fn run(&self, device: &Path) {
        std::fs::rename(device, &self.aside).unwrap();
        std::fs::rename(&self.impostor, device).unwrap();
    }

    fn undo(&self, device: &Path) {
        std::fs::rename(device, &self.impostor).unwrap();
        std::fs::rename(&self.aside, device).unwrap();
    }
}

fn exchange(rig: &mut Sim<'_>) -> Exchange {
    let beside = |name: &str| rig.device_path.with_file_name(name);
    let exchange = Exchange {
        armed: Rc::new(Cell::new(false)),
        aside: beside("aside"),
        impostor: beside("impostor"),
    };
    private(&exchange.impostor);
    let behind = Exchange {
        armed: Rc::clone(&exchange.armed),
        aside: exchange.aside.clone(),
        impostor: exchange.impostor.clone(),
    };
    rig.admission = Some(Box::new(move |device: &Path| {
        let held = owner::held_device(device)?;
        if held.is_some() && behind.armed.replace(false) {
            behind.run(device);
        }
        Ok(held)
    }));
    exchange
}

#[test]
fn an_open_reads_the_authorization_of_the_directory_it_admitted_behind_an_exchange_at_the_path() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let exchange = exchange(&mut rig);
    exchange.armed.set(true);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    assert_eq!(names(&rig.device_path), [""; 0], "premise: the impostor");
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Warm, "Open", false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_zeroing_removes_the_authorization_of_the_directory_it_admitted_and_leaves_the_impostor_s() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (name, line) = (owner::entry(rig.serial()), authorization(&file));
    let exchange = exchange(&mut rig);
    state::publish(&exchange.impostor, &name, line.as_bytes()).unwrap();
    exchange.armed.set(true);
    zero(&mut rig, dir, &shape()).unwrap();
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    assert_eq!(names(&exchange.aside), [""; 0], "the admitted directory");
    let kept = state::read(&rig.device_path, &name).unwrap();
    assert_eq!(kept, Some(line), "the impostor at the path");
}

#[test]
fn a_warm_tenure_s_first_invalidation_removes_the_authorization_of_the_directory_its_open_held() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (name, line) = (owner::entry(rig.serial()), authorization(&file));
    let exchange = exchange(&mut rig);
    state::publish(&exchange.impostor, &name, line.as_bytes()).unwrap();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    exchange.run(&rig.device_path);
    let standing = state::read(&exchange.aside, &name).unwrap();
    assert_eq!(standing, Some(line.clone()), "premise: no removal yet");
    let invalidated = drive(
        &mut rig,
        dir,
        &mut tenure,
        &[request(Op::Invalidate, KEYS + 5)],
    );
    assert_eq!(invalidated, [Outcome::Acked]);
    assert_eq!(names(&exchange.aside), [""; 0], "the held directory");
    let kept = state::read(&rig.device_path, &name).unwrap();
    assert_eq!(kept, Some(line), "the impostor at the path");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_writes_the_authorization_into_the_directory_it_admitted_and_none_into_the_impostor()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let name = owner::entry(rig.serial());
    let exchange = exchange(&mut rig);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    drive(
        &mut rig,
        dir,
        &mut tenure,
        &[request(Op::Invalidate, KEYS + 5)],
    );
    assert_eq!(names(&rig.device_path), [""; 0], "premise: revoked");
    exchange.armed.set(true);
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    assert_eq!(names(&rig.device_path), [""; 0], "the impostor at the path");
    let written = state::read(&exchange.aside, &name).unwrap();
    assert_eq!(written, Some(authorization(&file)));

    exchange.undo(&rig.device_path);
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Warm, "Open", false));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_behind_an_open_that_found_no_directory_makes_one_and_writes_through_its_hold() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let name = owner::entry(rig.serial());
    let exchange = exchange(&mut rig);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    let absent = std::fs::symlink_metadata(&rig.device_path).is_err();
    assert!(absent, "premise: no directory at the open or behind it");
    exchange.armed.set(true);
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    assert_eq!(names(&rig.device_path), [""; 0], "the impostor at the path");
    let written = state::read(&exchange.aside, &name).unwrap();
    assert_eq!(written, Some(authorization(&file)));

    exchange.undo(&rig.device_path);
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Warm, "Open", false));
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_clean_stop_behind_an_open_that_found_no_directory_writes_into_one_made_meanwhile() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let name = owner::entry(rig.serial());
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    private(&rig.device_path);
    let sibling = owner::entry("vol0another");
    state::publish(&rig.device_path, &sibling, b"kept\n").unwrap();
    let file = clean_stop(&mut rig, tenure).unwrap();
    let written = state::read(&rig.device_path, &name).unwrap();
    assert_eq!(written, Some(authorization(&file)));
    let kept = state::read(&rig.device_path, &sibling).unwrap();
    assert_eq!(kept.as_deref(), Some("kept\n"));
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_directory_moved_away_behind_a_clean_stop_takes_its_authorization_along_and_the_open_is_cold() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let name = owner::entry(rig.serial());
    let aside = rig.device_path.with_file_name("aside");
    std::fs::rename(&rig.device_path, &aside).unwrap();
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    let read = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(read, (Opened::Cold, "Unauthorized", true));
    let moved = state::read(&aside, &name).unwrap();
    assert_eq!(moved, Some(authorization(&file)), "the entry moved along");
    let absent = std::fs::symlink_metadata(&rig.device_path).is_err();
    assert!(absent, "the open makes no directory");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_directory_moved_away_between_the_open_and_the_clean_stop_cuts_the_stop_ahead_of_every_write() {
    for replaced in [false, true] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let file = stopped_clean_in(&mut rig, dir);
        let name = owner::entry(rig.serial());
        let storages = Storages::default();
        let (record, mut tenure) = opened(&mut rig, dir, &storages);
        assert_eq!((record.open, record.fallback), (Opened::Warm, false));
        let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
        assert_eq!(hits, [Outcome::Hit; KEYS as usize], "{replaced}");
        let aside = rig.device_path.with_file_name("aside");
        std::fs::rename(&rig.device_path, &aside).unwrap();
        if replaced {
            private(&rig.device_path);
        }
        let whole = rig.media.borrow().to_vec();
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        assert_eq!(cut.what, "device-directory moved", "{replaced}");
        assert!(!rig.attached(), "{replaced}: the stop shuts its volume");
        assert!(rig.media.borrow()[..] == whole[..], "{replaced}: no write");
        let owner = state::read(dir, state::OWNER).unwrap();
        assert_eq!(owner, Some(file.line()), "{replaced}: the owner file");
        let moved = state::read(&aside, &name).unwrap();
        assert_eq!(moved, Some(authorization(&file)), "{replaced}");
        match replaced {
            true => assert_eq!(names(&rig.device_path), [""; 0]),
            false => assert!(std::fs::symlink_metadata(&rig.device_path).is_err()),
        }
    }
}
