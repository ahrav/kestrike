use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::cell::binding::BOOT;
use super::cell::inputs_tests::fifo;
use super::cell::measure::{Device, Standing, begun};
use super::cell::owner_tests::Scratch;
use super::cell::phases::Plan;
use super::cell::record::Binding;
use super::cell::shape::{Arena, charged};
use super::cell::state;
use super::file::COMPOSED;
use super::input::{Composed, history};
use super::input_tests::{TAPE, WORKLOAD};
use super::measure::{begun_composed, published, retired, tenured};
use super::plan::watermarked;
use super::tape::Taped;

const TEXT: &str = "{\"form\":1}\n";
const OTHER: &str = "another writer's\n";
const STANDING: &str = "cell-composed was not published: an entry stands at its name";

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
    assert_eq!(unpublished(dir), STANDING);
    assert_eq!(
        (inode(&at), std::fs::read_to_string(&at).unwrap().as_str()),
        (placed, OTHER)
    );
    std::fs::remove_file(&at).unwrap();

    std::os::unix::fs::symlink("elsewhere", &at).unwrap();
    let placed = inode(&at);
    assert_eq!(unpublished(dir), STANDING);
    let kept = std::fs::symlink_metadata(&at).unwrap();
    assert!(kept.file_type().is_symlink() && kept.ino() == placed);
    assert!(!dir.join("elsewhere").exists());
    std::fs::remove_file(&at).unwrap();

    fifo(&at);
    let placed = inode(&at);
    assert_eq!(unpublished(dir), STANDING);
    let kept = std::fs::symlink_metadata(&at).unwrap();
    assert!(!kept.is_file() && !kept.is_dir() && kept.ino() == placed);
    std::fs::remove_file(&at).unwrap();

    let arriving = at.clone();
    state::PLACING.set(Some(Box::new(move || {
        std::fs::write(&arriving, OTHER).unwrap()
    })));
    assert_eq!(unpublished(dir), STANDING);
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
fn a_publication_refused_ahead_of_its_link_leaves_the_one_this_process_made_before_it() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let copy = published(dir, TEXT).unwrap();
    let first = inode(&dir.join(COMPOSED));
    state::REFUSED.set(Some(libc::ENOSPC));
    let refused = published(dir, "a second text\n").map(drop).unwrap_err();
    assert!(
        state::REFUSED.take().is_none(),
        "premise: the link was refused"
    );
    assert_eq!(
        refused,
        format!("{COMPOSED} was not published: StorageFull")
    );
    let stands = std::fs::read_to_string(dir.join(COMPOSED)).ok();
    assert_eq!(
        stands.as_deref(),
        Some(TEXT),
        "the first publication's bytes"
    );
    assert_eq!(inode(&dir.join(COMPOSED)), first, "by its inode");
    assert!(
        state::own(dir, COMPOSED).unwrap(),
        "and this process still holds it"
    );
    drop(copy);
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
    assert!(
        unsynced.ends_with("; KESTRIKE_CELL_STATE: cell-composed: no regular file"),
        "the retirement's cause stands behind the beginning's: {unsynced}"
    );
    assert_eq!(standing, Standing::Unrestored);

    let vacant = Scratch::new();
    for step in [
        Binding::Reuse,
        Binding::Bind,
        Binding::RemoveThenBind,
        Binding::Refuse,
    ] {
        let left = Some("its sync".to_owned());
        let of_the_cell = begun(vacant.path(), &device(step), left).unwrap_err().1;
        let of_the_module = begun_composed(dir, &device(step), None).unwrap_err().1;
        assert_eq!(of_the_module, of_the_cell, "{step:?}");
    }
}

#[test]
fn the_plan_that_the_tape_s_new_keys_sized_is_held_to_its_watermarks_and_its_attach_charge_alone() {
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
    let tape = taped(new);
    let sized = tenured(&composed, &plan, &tape).unwrap();
    assert_eq!(sized.shape.keys, population + new);
    let refused = composed.held(&sized).unwrap_err();
    assert!(
        refused.starts_with(
            "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 7008 objects charge "
        ),
        "the population rule is the input check's, over the population's own keys: {refused}"
    );

    let (dry, larger) = (
        charged(&plan.shape, Arena::Cell).unwrap(),
        charged(&sized.shape, Arena::Cell).unwrap(),
    );
    assert!(
        dry < larger,
        "the new keys raise the dry charge: {dry} and {larger}"
    );
    let with = |attach_budget: usize| {
        let mut other = Composed::parse(workload.as_bytes()).unwrap();
        other.member.attach_budget = attach_budget;
        other
    };
    let history = history(population).unwrap();
    assert_eq!(
        tenured(&with(larger + history), &plan, &tape).map(drop),
        Ok(())
    );
    let short = with(larger + history - 1);
    assert_eq!(short.held(&plan), Ok(()), "the population's own plan fits");
    let refused = tenured(&short, &plan, &tape).unwrap_err();
    assert!(refused.ends_with(": Envelope"), "{refused}");

    let placed = |composed: &Composed, plan: &Plan| {
        watermarked(&plan.shape, false, composed.member.retired_units, 0).is_ok()
    };
    let retired = |retired_units: u64| {
        let mut other = Composed::parse(workload.as_bytes()).unwrap();
        other.member.retired_units = retired_units;
        other
    };
    let (mut fits, mut past) = (composed.member.retired_units, u64::from(u32::MAX));
    assert!(placed(&retired(fits), &plan) && !placed(&retired(past), &plan));
    while past - fits > 1 {
        let middle = fits + (past - fits) / 2;
        match placed(&retired(middle), &plan) {
            true => fits = middle,
            false => past = middle,
        }
    }
    let widest = retired(fits);
    assert_eq!(
        widest.held(&plan),
        Ok(()),
        "the widest allowance the population's plan places"
    );
    assert!(
        !placed(&widest, &sized),
        "the sized plan's payload places less"
    );
    let refused = tenured(&widest, &plan, &tape).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{refused}");
    assert!(!refused.contains("population_objects"), "{refused}");
}
