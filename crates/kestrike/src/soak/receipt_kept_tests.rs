//! `kestrike-bind --move-kept` keeps a staging entry of a state directory under a `.legacy` name. `open` refuses
//! a receipt at such a name even when the entry is absent. If the entry exists, `open` also refuses a receipt
//! that names the same file.

use std::os::unix::fs::symlink;

use super::*;

const KEPT: &[u8] = b"a record that a move kept";

fn kept_refusal(record: &str, receipt: &Path) -> String {
    format!(
        "KESTRIKE_SOAK_RECEIPT names the {record} record: kestrike-bind --move-kept keeps a staging entry under that name; give the receipt at {receipt:?} another path"
    )
}

fn kept_names() -> Vec<String> {
    let mut names: Vec<String> = [
        "mappings.tmp.legacy",
        "authority.tmp.2.legacy",
        "host.key.tmp.99.legacy",
        "assignment.tmp.legacy",
        "ready.tmp.legacy",
        "end.tmp.7.legacy",
        "MAPPINGS.TMP.LEGACY",
        "Authority.Tmp.42.Legacy",
        "mappings.tmp\u{e9}.legacy",
        "assignment.TMP..2.legacy",
    ]
    .map(str::to_owned)
    .to_vec();
    names.push(format!("{REFUSAL}.tmp.3.legacy"));
    names
}

#[test]
fn a_receipt_at_a_legacy_name_of_a_staging_entry_is_refused_with_its_path_and_the_act_and_the_entry_keeps_its_bytes()
 {
    let state = state("receipt-kept-name");
    let mut results = Vec::new();
    for name in kept_names() {
        let kept = state.join(&name);
        fs::write(&kept, KEPT).unwrap();
        let refusal = open(&kept, &state).err();
        results.push((name, kept.clone(), refusal, fs::read(&kept).unwrap()));
        fs::remove_file(&kept).unwrap();
    }
    remove(&state);
    for (name, kept, refusal, bytes) in results {
        assert_eq!(
            (refusal, bytes.as_slice()),
            (Some(kept_refusal(&name, &kept)), KEPT),
            "a receipt at {name} is refused with the entry's name, the receipt's path and the act, and the entry keeps its bytes"
        );
    }
}

#[test]
fn a_receipt_that_is_another_name_of_a_kept_entry_s_file_is_refused_and_a_file_of_its_own_under_the_same_name_opens()
 {
    let state = state("receipt-kept-link");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let kept = state.join("mappings.tmp.2.legacy");
    fs::write(&kept, KEPT).unwrap();
    let (linked, own) = (
        outside.join("receipt"),
        outside.join("mappings.tmp.2.legacy"),
    );
    fs::hard_link(&kept, &linked).unwrap();
    let refusal = open(&linked, &state).err();
    let bytes = fs::read(&kept).unwrap();
    let beside = open(&own, &state).map(drop);
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        (refusal, bytes.as_slice()),
        (Some(kept_refusal("mappings.tmp.2.legacy", &linked)), KEPT),
        "a receipt outside the state directory that links the kept entry's file is refused, and the entry keeps its bytes"
    );
    assert_eq!(
        beside,
        Ok(()),
        "a file of its own under the kept entry's name in another directory opens"
    );
}

#[test]
fn a_receipt_at_an_absent_legacy_name_is_refused_and_creates_no_file_and_a_name_no_move_gives_opens()
 {
    let state = state("receipt-kept-absent");
    let absent = state.join("mappings.tmp.2.legacy");
    let (refusal, stages) = staging(|| open(&absent, &state).err());
    let entries = records(&state);
    let others = [
        "mappings.tmp.1.legacy",
        "mappings.tmp.100.legacy",
        "mappings.tmp.02.legacy",
        "mappings.legacy",
        "notes.tmp.legacy",
        "mappings.tmp.legacy.bak",
    ];
    let mut opened = Vec::new();
    for name in others {
        let receipt = state.join(name);
        opened.push((name, open(&receipt, &state).map(drop)));
        let _removed = fs::remove_file(&receipt);
    }
    remove(&state);
    assert_eq!(
        (refusal, stages, entries),
        (Some(kept_refusal("mappings.tmp.2.legacy", &absent)), 0, 0),
        "(the refusal of a receipt at an absent .legacy name, the files it staged, the entries it left)"
    );
    for (name, opened) in opened {
        assert_eq!(
            opened,
            Ok(()),
            "{name} is no name a move gives a state record's staging entry, and a receipt there opens"
        );
    }
}

#[test]
fn a_link_kept_under_a_legacy_name_is_compared_as_the_link_it_is() {
    let state = state("receipt-kept-symlink");
    let outside = state.with_extension("receipts");
    fs::create_dir(&outside).unwrap();
    let (dangling, live) = (
        state.join("host.key.tmp.legacy"),
        state.join("assignment.tmp.legacy"),
    );
    let (gone, target) = (state.join("gone"), outside.join("target"));
    symlink(&gone, &dangling).unwrap();
    fs::write(&target, KEPT).unwrap();
    symlink(&target, &live).unwrap();
    let beside = open(&outside.join("receipt"), &state).map(drop);
    let pointed = open(&target, &state).map(drop);
    let (through, stages) = staging(|| open(&dangling, &state).err());
    let made = gone.exists();
    let links = [&dangling, &live]
        .map(|link| fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink()));
    fs::remove_dir_all(&outside).unwrap();
    remove(&state);
    assert_eq!(
        (beside, pointed),
        (Ok(()), Ok(())),
        "(a receipt beside a dangling kept link, a receipt that a kept link points at): the kept entry is the link"
    );
    assert_eq!(
        (through, stages, made, links),
        (
            Some(kept_refusal("host.key.tmp.legacy", &dangling)),
            0,
            false,
            [true, true]
        ),
        "(a receipt addressed by the kept link's own name, the files it staged, its target made, both links standing)"
    );
}

#[test]
fn a_receipt_at_the_name_a_move_gave_a_staging_entry_is_refused_and_the_entry_keeps_its_bytes() {
    let state = state("receipt-kept-moved");
    let stage = state.join("mappings.tmp");
    fs::write(&stage, b"abc").unwrap();
    drop(Held::acquire(&state).unwrap());
    let moved = {
        let _live = crate::bind::fixture::Live::enter();
        crate::bind::fixture::kept_moved_once_free(&state).0
    };
    let kept = state.join("mappings.tmp.legacy");
    let refusal = open(&kept, &state).err();
    let bytes = fs::read(&kept).ok();
    let stood = stage.exists();
    let _removed = fs::remove_file(&kept);
    let _removed = fs::remove_file(&stage);
    remove(&state);
    assert_eq!(
        (moved, stood),
        (Ok(1), false),
        "premise: the move renamed the staging entry the lock's sweep kept"
    );
    assert_eq!(
        (refusal, bytes),
        (
            Some(kept_refusal("mappings.tmp.legacy", &kept)),
            Some(b"abc".to_vec())
        ),
        "a receipt at the name the move gave the entry is refused, and the entry keeps its bytes"
    );
}
