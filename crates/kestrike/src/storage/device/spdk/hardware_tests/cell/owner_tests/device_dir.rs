//! A warm open reads authorization from the directory held by admission even after the device path names `impostor`.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::*;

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
    assert_eq!(named(&rig.device_path), [""; 0], "premise: the impostor");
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
    assert_eq!(named(&exchange.aside), [""; 0], "the admitted directory");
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
    assert_eq!(named(&exchange.aside), [""; 0], "the held directory");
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
    let hits = drive(&mut rig, dir, &mut tenure, &all(Op::Get));
    assert_eq!(hits, [Outcome::Hit; KEYS as usize]);
    let standing = named(&rig.device_path);
    assert_eq!(standing, std::slice::from_ref(&name), "premise: it stands");
    state::publish(&exchange.impostor, &name, b"the impostor's\n").unwrap();
    exchange.armed.set(true);
    let file = clean_stop(&mut rig, tenure).unwrap();
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    let kept = state::read(&rig.device_path, &name).unwrap();
    assert_eq!(kept.as_deref(), Some("the impostor's\n"), "the impostor");
    let written = state::read(&exchange.aside, &name).unwrap();
    assert_eq!(written, Some(authorization(&file)));
    std::fs::remove_file(rig.device_path.join(&name)).unwrap();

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
    assert_eq!(named(&rig.device_path), [""; 0], "the impostor at the path");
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
        let scope = state::read(dir, state::SCOPE).unwrap();
        assert!(scope.is_some(), "premise: a scope line stands");
        let cut = clean_stop(&mut rig, tenure).unwrap_err();
        assert_eq!(cut.what, "device-directory moved", "{replaced}");
        assert_eq!(state::read(dir, state::SCOPE).unwrap(), scope, "{replaced}");
        assert!(!rig.attached(), "{replaced}: the stop shuts its volume");
        assert!(rig.media.borrow()[..] == whole[..], "{replaced}: no write");
        let owner = state::read(dir, state::OWNER).unwrap();
        assert_eq!(owner, Some(file.line()), "{replaced}: the owner file");
        let moved = state::read(&aside, &name).unwrap();
        assert_eq!(moved, Some(authorization(&file)), "{replaced}");
        match replaced {
            true => assert_eq!(named(&rig.device_path), [""; 0]),
            false => assert!(std::fs::symlink_metadata(&rig.device_path).is_err()),
        }
    }
}

#[test]
fn the_hold_refuses_a_spelling_that_continues_past_the_directory_s_name() {
    use super::super::binding::DeviceDir;
    use std::io::ErrorKind;
    let scratch = Scratch::new();
    let target = scratch.path().join("target");
    private(&target);
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let held = |path: &Path| match DeviceDir::open(path) {
        Ok(held) => Ok(held.is_some()),
        Err(error) => Err(error.kind()),
    };
    assert_eq!(held(&target), Ok(true));
    assert_eq!(held(&scratch.path().join("absent")), Ok(false));
    assert_eq!(held(&link), Err(ErrorKind::NotADirectory));
    for spelled in ["link/", "link/.", "target/", "absent/", "target/.."] {
        let path = format!("{}/{spelled}", scratch.path().display());
        let refused = held(Path::new(&path));
        assert_eq!(refused, Err(ErrorKind::InvalidInput), "{spelled}");
    }
}

#[test]
fn a_held_directory_whose_mode_changes_behind_the_open_refuses_the_first_invalidation() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let mode = |bits| std::fs::set_permissions(&device, std::fs::Permissions::from_mode(bits));
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    mode(0o755).unwrap();
    let invalidation = [request(Op::Invalidate, KEYS + 5)];
    let refused = drive(&mut rig, dir, &mut tenure, &invalidation);
    mode(0o700).unwrap();
    assert_eq!(refused, [Outcome::Error]);
    let standing = state::read(&device, &name).unwrap();
    assert_eq!(standing, Some(authorization(&file)), "the authorization");
    let owner = state::read(dir, state::OWNER).unwrap();
    assert_eq!(owner, Some(file.line()), "the owner file");
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_held_directory_whose_mode_changes_behind_the_stop_s_admission_takes_no_authorization() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let mode = |bits| std::fs::set_permissions(&device, std::fs::Permissions::from_mode(bits));
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let scope = state::read(dir, state::SCOPE).unwrap();
    let mut gates = 0;
    let mut gate = || {
        gates += 1;
        if gates == 2 {
            mode(0o755).unwrap();
        }
        Ok(())
    };
    let cut = owner::clean_stop(&mut rig, tenure, &mut gate).unwrap_err();
    mode(0o700).unwrap();
    assert!(gates >= 2, "premise: the gate of the unit writes ran");
    assert_eq!(cut.what, "owner-authorization InvalidData");
    assert_eq!(named(&device), [""; 0], "no authorization");
    assert_eq!(state::read(&device, &name).unwrap(), None);
    assert_eq!(
        state::read(dir, state::OWNER).unwrap(),
        None,
        "no owner file"
    );
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), scope, "the scope");
}

#[test]
fn a_clean_stop_whose_sync_of_the_standing_directory_s_parent_fails_publishes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    stopped_clean_in(&mut rig, dir);
    let (device, name) = (rig.device_path.clone(), owner::entry(rig.serial()));
    let parent = device.parent().unwrap().to_owned();
    let mode = |bits| std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(bits));
    mode(0o300).unwrap();
    let unreadable = std::fs::File::open(&parent).is_err();
    mode(0o700).unwrap();
    if !unreadable {
        eprintln!("skipped: this user opens a directory whose mode grants no read");
        return;
    }
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert_eq!((record.open, record.fallback), (Opened::Warm, false));
    let scope = state::read(dir, state::SCOPE).unwrap();
    let mut gates = 0;
    let mut gate = || {
        gates += 1;
        if gates == 2 {
            mode(0o300).unwrap();
        }
        Ok(())
    };
    let cut = owner::clean_stop(&mut rig, tenure, &mut gate).unwrap_err();
    mode(0o700).unwrap();
    assert!(gates >= 2, "premise: the gate of the unit writes ran");
    assert_eq!(cut.what, "owner-authorization PermissionDenied");
    assert_eq!(named(&device), [""; 0], "no authorization");
    assert_eq!(state::read(&device, &name).unwrap(), None);
    assert_eq!(
        state::read(dir, state::OWNER).unwrap(),
        None,
        "no owner file"
    );
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), scope, "the scope");
}

#[test]
fn a_cold_open_removes_the_authorization_of_the_directory_it_admitted_and_leaves_the_impostor_s() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let file = stopped_clean_in(&mut rig, dir);
    let (name, line) = (owner::entry(rig.serial()), authorization(&file));
    state::remove(dir, state::OWNER).unwrap();
    let exchange = exchange(&mut rig);
    state::publish(&exchange.impostor, &name, line.as_bytes()).unwrap();
    exchange.armed.set(true);
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, dir, &storages);
    assert!(!exchange.armed.get(), "premise: the exchange ran");
    assert_eq!((record.open, record.fallback), (Opened::Cold, false));
    assert_eq!(named(&exchange.aside), [""; 0], "the admitted directory");
    let kept = state::read(&rig.device_path, &name).unwrap();
    assert_eq!(kept, Some(line), "the impostor at the path");
    stop(&mut rig, tenure).unwrap();
}
