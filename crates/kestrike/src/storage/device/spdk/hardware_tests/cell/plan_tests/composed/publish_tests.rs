use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::cell::binding::BOOT;
use super::cell::inputs_tests::fifo;
use super::cell::measure::{Device, Standing};
use super::cell::owner_tests::Scratch;
use super::cell::record::Binding;
use super::cell::state;
use super::file::COMPOSED;
use super::input::Composed;
use super::input_tests::{TAPE, WORKLOAD};
use super::measure::{begun_composed, published, retired, tenured};
use super::tape::Taped;

const TEXT: &str = "{\"form\":1}\n";
const OTHER: &str = "another writer's\n";

fn inode(at: &Path) -> u64 {
    std::fs::symlink_metadata(at).unwrap().ino()
}

fn unpublished(dir: &Path) -> String {
    let refused = published(dir, TEXT).map(drop).unwrap_err();
    assert!(
        refused.starts_with("cell-composed was not published: "),
        "{refused}"
    );
    refused
}

#[test]
fn publication_installs_at_a_vacant_name_and_leaves_each_entry_that_stands_or_arrives_there() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let at = dir.join(COMPOSED);
    assert_eq!(retired(dir), Ok(()));

    std::fs::write(&at, OTHER).unwrap();
    let placed = inode(&at);
    unpublished(dir);
    assert_eq!(
        (inode(&at), std::fs::read_to_string(&at).unwrap().as_str()),
        (placed, OTHER)
    );
    std::fs::remove_file(&at).unwrap();

    std::os::unix::fs::symlink("elsewhere", &at).unwrap();
    let placed = inode(&at);
    unpublished(dir);
    let kept = std::fs::symlink_metadata(&at).unwrap();
    assert!(kept.file_type().is_symlink() && kept.ino() == placed);
    assert!(!dir.join("elsewhere").exists());
    std::fs::remove_file(&at).unwrap();

    fifo(&at);
    let placed = inode(&at);
    unpublished(dir);
    let kept = std::fs::symlink_metadata(&at).unwrap();
    assert!(!kept.is_file() && !kept.is_dir() && kept.ino() == placed);
    std::fs::remove_file(&at).unwrap();

    let arriving = at.clone();
    state::PLACING.set(Some(Box::new(move || {
        std::fs::write(&arriving, OTHER).unwrap()
    })));
    unpublished(dir);
    assert!(
        state::PLACING.take().is_none(),
        "the arrival ran ahead of the link"
    );
    assert_eq!(std::fs::read_to_string(&at).unwrap(), OTHER);
    std::fs::remove_file(&at).unwrap();

    let copy = published(dir, TEXT).unwrap();
    assert_eq!(std::fs::read_to_string(&at).unwrap(), TEXT);
    assert_eq!(std::fs::read_to_string(copy.path()).unwrap(), TEXT);
    assert_eq!(retired(dir), Ok(()));
    assert!(!at.exists());
}

#[test]
fn retirement_removes_the_regular_file_it_opened_and_leaves_every_other_entry() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let at = dir.join(COMPOSED);
    assert_eq!(retired(dir), Ok(()), "an absent name");

    std::fs::write(&at, TEXT).unwrap();
    let (replacing, side) = (at.clone(), dir.join("side"));
    state::TAKING.set(Some(Box::new(move || {
        std::fs::write(&side, OTHER).unwrap();
        std::fs::rename(&side, &replacing).unwrap();
    })));
    let refused = retired(dir).unwrap_err();
    assert!(
        state::TAKING.take().is_none(),
        "the swap ran inside the removal"
    );
    assert!(refused.starts_with("cell-composed: "), "{refused}");
    assert_eq!(std::fs::read_to_string(&at).unwrap(), OTHER);
    std::fs::remove_file(&at).unwrap();

    std::os::unix::fs::symlink("elsewhere", &at).unwrap();
    let placed = inode(&at);
    let refused = retired(dir).unwrap_err();
    assert!(refused.starts_with("cell-composed: "), "{refused}");
    assert_eq!(inode(&at), placed);
    std::fs::remove_file(&at).unwrap();

    fifo(&at);
    assert_eq!(
        retired(dir),
        Err("cell-composed: no regular file".to_owned())
    );
    assert!(std::fs::symlink_metadata(&at).is_ok());
    std::fs::remove_file(&at).unwrap();

    std::fs::create_dir(&at).unwrap();
    assert_eq!(
        retired(dir),
        Err("cell-composed: no regular file".to_owned())
    );
    assert!(at.is_dir());
}

#[test]
fn a_retirement_that_fails_ends_the_beginning_with_the_admitted_step_s_standing() {
    let device = |step: Binding| Device {
        serial: "vol0abc".to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: 1 << 30,
        step,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(begun_composed(dir, &device(Binding::Reuse), None), Ok(()));
    std::fs::create_dir(dir.join(COMPOSED)).unwrap();
    let why = "KESTRIKE_CELL_STATE: cell-composed: no regular file".to_owned();
    for (step, standing) in [
        (Binding::Reuse, Standing::Unrestored),
        (Binding::Bind, Standing::None),
        (Binding::RemoveThenBind, Standing::Stale),
        (Binding::Refuse, Standing::Stale),
    ] {
        let began = begun_composed(dir, &device(step), None);
        assert_eq!(began, Err((why.clone(), standing)));
    }
    assert!(dir.join(COMPOSED).is_dir());
    let left = Some("its sync".to_owned());
    let (unsynced, standing) = begun_composed(dir, &device(Binding::Reuse), left).unwrap_err();
    assert!(
        unsynced.starts_with("identity-unsynced: its sync"),
        "{unsynced}"
    );
    assert_eq!(standing, Standing::Unrestored);
}

#[test]
fn the_input_check_holds_the_population_again_on_the_plan_that_the_tape_s_new_keys_sized() {
    let (population, rate, new) = (7008u64, 200u64, 512u64);
    let workload = WORKLOAD
        .replace("\"population_objects\": 8", "\"population_objects\": 7008")
        .replace("\"requests_per_second\": 6", "\"requests_per_second\": 200");
    let composed = Composed::parse(workload.as_bytes()).unwrap();
    let taped = |new: u64| {
        let mut text = format!("{}\n", TAPE.lines().next().unwrap());
        text.push_str(&format!("{{\"section\":\"load\",\"rows\":{population}}}\n"));
        for key in 0..population {
            text.push_str(&format!("[null,\"fill\",{key},{},1]\n", key % 2));
        }
        let rows = rate * 3;
        text.push_str(&format!(
            "{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}\n"
        ));
        for at in 0..rows {
            let key = if at < new { population + at } else { 0 };
            text.push_str(&format!("[{},\"get\",{key},0,1]\n", at * 1_000_000 / rate));
        }
        text.push_str(&format!(
            "{{\"section\":\"saturation\",\"rows\":{population}}}\n"
        ));
        for key in 0..population {
            text.push_str(&format!("[null,\"get\",{key},{},1]\n", key % 2));
        }
        Taped::read(&text, Some(composed.workload.tape_rows())).unwrap()
    };
    let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
    assert_eq!(
        composed.held(&plan),
        Ok(()),
        "the population's own keys fit"
    );
    let sized = tenured(&composed, &plan, &taped(0)).unwrap();
    assert_eq!(sized.shape.keys, population);
    let sized = composed.sized(&plan, &taped(new)).unwrap();
    assert_eq!(sized.shape.keys, population + new);
    let refused = tenured(&composed, &plan, &taped(new)).unwrap_err();
    assert!(
        refused.starts_with(
            "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 7008 objects charge "
        ),
        "{refused}"
    );
}
