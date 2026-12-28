//! An ordinary week of a state directory, over the soak's store of a device that one host reaches.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;
use crate::soak::bound::COMPLAINED;
use crate::soak::shared_store_tests::week::{Ballast, Ended, remount, row, week};

fn start(state: &Path, device: &Media) -> Ended {
    COMPLAINED.set(Some(Vec::new()));
    let ran = OwnerLock::acquire(state)
        .map_err(|error| format!("owner lock: {error}"))
        .and_then(|mut lock| run_over(&mut lock, device, WIDE, soak_for(600)));
    let ended = ran.map(|run| {
        let reason = run.line.split("\"reason_code\": \"").nth(1);
        let reason = reason
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("no reason");
        let word = format!(
            "{reason} at epoch {}, {} device writes, label {:?}",
            2 * run.attempts.1,
            run.writes,
            run.label.map(|label| label.state)
        );
        (run.failure, word)
    });
    Ended::of(ended, Reach::Instance)
}

fn healthy(name: &str, runs: usize) -> (std::path::PathBuf, Media) {
    let state = state(name);
    let device = media(MEDIA);
    for _ in 0..runs {
        let ran = start(&state, &device);
        assert_eq!(ran.status, 0, "premise: a healthy run: {ran:?}");
    }
    (state, device)
}

fn store_copy(state: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    fs::read_dir(state.join("soak-store"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

fn put_store(state: &Path, copy: &[(std::path::PathBuf, Vec<u8>)]) {
    let store = state.join("soak-store");
    fs::remove_dir_all(&store).unwrap();
    fs::create_dir(&store).unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    for (path, bytes) in copy {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn week_put_back() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for (taken, later) in [(1, 0), (1, 1), (1, 2), (1, 3), (2, 1), (3, 2)] {
        let (state, device) = healthy(&format!("week-reach-{taken}-{later}"), taken);
        let copy = store_copy(&state);
        for _ in 0..later {
            assert_eq!(start(&state, &device).status, 0);
        }
        put_store(&state, &copy);
        let what = format!("single reach, copy of run {taken} put back behind {later} later runs");
        for at in 1..=later + 3 {
            let ended = start(&state, &device);
            row(&what, &format!("start {at}"), &ended);
        }
        remove(&state);
    }
}

#[test]
fn week_full() {
    let Some(root) = week() else { return };
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for earlier in [0, 1, 2] {
        for free in 0..=8 {
            let (state, device) = healthy(&format!("week-full-{earlier}-{free}"), earlier);
            let what = format!("single reach, full, {earlier} earlier runs");
            let ballast = Ballast::leaving(&root, free);
            let ended = start(&state, &device);
            drop(ballast);
            row(&what, &format!("{free} blocks free"), &ended);
            for again in 1..=2 {
                let ended = start(&state, &device);
                row(
                    &what,
                    &format!("{free} blocks free, room again, start {again}"),
                    &ended,
                );
            }
            remove(&state);
        }
    }
}

#[test]
fn week_read_only() {
    let Some(root) = week() else { return };
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    for earlier in [0, 1] {
        let (state, device) = healthy(&format!("week-ro-{earlier}"), earlier);
        let what = format!("single reach, read-only, {earlier} earlier runs");
        remount(&root, true);
        let ended = start(&state, &device);
        remount(&root, false);
        row(&what, "read-only", &ended);
        for again in 1..=2 {
            let ended = start(&state, &device);
            row(&what, &format!("writable again, start {again}"), &ended);
        }
        remove(&state);
    }
}

/// The act of `StaleSession` says that a further run under the store is no remedy, and a store of shared reach is
/// refused at every later run. An older copy of a single-reach store is refused at every run as well.
#[test]
fn an_older_copy_of_a_single_reach_store_is_refused_at_every_run_as_its_act_says() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let (state, device) = healthy("finding-reach-copy", 1);
    let copy = store_copy(&state);
    assert_eq!(start(&state, &device).status, 0);
    put_store(&state, &copy);
    let ends: Vec<_> = (0..3).map(|_| start(&state, &device)).collect();
    remove(&state);
    assert!(
        ends[0]
            .lines
            .iter()
            .any(|line| line.contains("A further run under this store is no remedy")),
        "premise: {:?}",
        ends[0]
    );
    let taken: Vec<_> = ends
        .iter()
        .map(|end| (end.status, end.word.clone()))
        .collect();
    assert!(taken.iter().all(|(status, _)| *status == 1), "{taken:#?}");
}
