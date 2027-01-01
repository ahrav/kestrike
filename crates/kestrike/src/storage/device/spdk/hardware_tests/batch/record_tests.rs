//! The record's name in the state directory: what an admitted run retires there, and what a publication leaves.

use std::ffi::OsString;
use std::path::Path;

use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
use super::super::cell::owner::Opened;
use super::super::cell::state;
use super::judged::{SAID, judging};
use super::judged_tests::{given, lines, opened};
use super::record::{self, published, retired};
use super::requests::Row;
use super::run_tests::Scratch;

const RUN: &str = "batch-7";

/// Runs `act` under a script of the record's filesystem steps: `outcomes` fail their steps and `observe` runs as each step is reached. Every scripted outcome must be taken: one that `act` never reached fails the case. Returns what `act` returned and the steps reached.
fn scripted<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    observe: Box<dyn FnMut(RecordStep)>,
    act: impl FnOnce() -> T,
) -> (T, Vec<RecordStep>) {
    let script = Script {
        outcomes,
        reached: Vec::new(),
        observe,
    };
    SCRIPT.with(|slot| *slot.borrow_mut() = Some(script));
    let value = act();
    let script = SCRIPT.with(|slot| slot.borrow_mut().take());
    let script = script.expect("the script this call set");
    let untaken: Vec<RecordStep> = script.outcomes.iter().map(|(at, _)| *at).collect();
    assert!(
        untaken.is_empty(),
        "a scripted outcome was not taken: {untaken:?}"
    );
    (
        value,
        script.reached.into_iter().map(|(at, _)| at).collect(),
    )
}

/// The record's name is `cell-batch.<run>.<cycle>`, the name the usage texts state.
#[test]
fn the_record_is_named_for_its_run_and_cycle() {
    assert_eq!(record::name("batch-7", 4), "cell-batch.batch-7.4");
    assert_eq!(record::name("a.b", 0), "cell-batch.a.b.0");
}

/// What the checker gives for cycle 4 of the run in `dir`: at status 0 the `ok` member of the `RESULT` line it printed, with no reason said, and at any other status the words it said, with no line printed.
fn judged(dir: &Path) -> Result<bool, String> {
    let var = |name: &str| -> Option<OsString> {
        match name {
            "KESTRIKE_CELL_RUN" => Some(RUN.into()),
            "KESTRIKE_CELL_CYCLE" => Some("4".into()),
            "KESTRIKE_CELL_STATE" => Some(dir.into()),
            _ => None,
        }
    };
    SAID.set(None);
    let mut out = Vec::new();
    let status = judging(&var, &mut out);
    let (out, said) = (String::from_utf8(out).unwrap(), SAID.take());
    if status != 0 {
        assert_eq!(out, "", "no line beside the status {status}");
        return Err(said.expect("the checker's words beside its status"));
    }
    assert_eq!(said, None, "no reason beside the status 0");
    let line = out.strip_prefix("\nRESULT ").expect("one RESULT line");
    let result: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
    Ok(result["ok"] == true)
}

/// The words of `judged:cut` for the record `name` where none stands.
fn cut_of(name: &str) -> String {
    format!("judged:cut: no readable {name} stands")
}

/// An admitted run retires the record an earlier run of its run and cycle left, so a run that is cut leaves no record for the checker. A published record is gone behind `retired` and the checker then finds none, another cycle's record stays, an absent name is no refusal, and an entry that is no regular file is refused and stays.
#[test]
fn an_earlier_record_is_retired_and_an_entry_that_is_no_file_is_refused() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let cut = cut_of(&name);
    assert_eq!(retired(dir, &name), Ok(()), "no record stands");
    let whole = given(Row::Hit, dir);
    let (batch, work) = lines(Row::Hit);
    let line = record::line(&whole, &opened(Opened::Warm), (&batch, work), false);
    let other = record::name(RUN, 5);
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(published(dir, &other, &line), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap().as_ref(), Some(&line));
    assert_eq!(judged(dir), Ok(true), "the earlier run's record reads ok");
    assert_eq!(retired(dir, &name), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap(), None, "the record is gone");
    assert_eq!(
        judged(dir),
        Err(cut.clone()),
        "no record of the cycle stands"
    );
    assert_eq!(state::read(dir, &other).unwrap().as_ref(), Some(&line));
    std::fs::create_dir(dir.join(&name)).unwrap();
    let refused = format!("{name}: no regular file");
    assert_eq!(retired(dir, &name), Err(refused));
    assert!(dir.join(&name).is_dir(), "the entry stays");
}

/// The line of a whole run's record over the state directory `dir`.
fn line_of(dir: &Path) -> String {
    let (batch, work) = lines(Row::Hit);
    let given = given(Row::Hit, dir);
    record::line(&given, &opened(Opened::Warm), (&batch, work), false)
}

/// The inode of the entry at `path`, read with no link followed.
fn inode(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).unwrap().ino()
}

/// A publication replaces the record at the name, and one that is refused ahead of its rename removes no entry, since it installed none. Where the publication's staging name holds another entry, the earlier record at the name stays as the file it was, and the checker still reads it. Over a directory at the name `published` returns the publication's refusal alone, with no staging entry left over that could refuse it in the name's place, and the directory stays.
#[test]
fn a_publication_refused_ahead_of_its_rename_removes_no_entry() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    assert_eq!(published(dir, &name, "{}\n"), Ok(()));
    assert_eq!(published(dir, &name, "[]\n"), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap().as_deref(), Some("[]\n"));
    let line = line_of(dir);
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(judged(dir), Ok(true));
    let earlier = inode(&dir.join(&name));
    std::fs::create_dir(dir.join(format!("{name}.tmp"))).unwrap();
    let refused = published(dir, &name, &line).unwrap_err();
    assert_eq!(refused, "AlreadyExists", "a foreign staging entry");
    let stands = state::read(dir, &name).unwrap();
    assert_eq!(stands.as_ref(), Some(&line), "the earlier record stays");
    assert_eq!(inode(&dir.join(&name)), earlier, "as the file it was");
    assert_eq!(judged(dir), Ok(true));
    let other = record::name(RUN, 5);
    std::fs::create_dir(dir.join(&other)).unwrap();
    assert!(!state::staged(dir, &other), "no staging entry is left over");
    let refused = published(dir, &other, &line).unwrap_err();
    assert_eq!(refused, "AlreadyExists", "a directory at the name");
    assert!(dir.join(&other).is_dir(), "the entry stays");
    assert!(!state::staged(dir, &other), "the refusal is the name's own");
}

/// A symbolic link at the record's name refuses the publication, which writes nothing through it, and the checker reads nothing through it. The link names a file that holds the whole record of another row, which would read ok, and the publication carries another line. `published` returns the publication's refusal alone, with no staging entry left over; the link stays, its target keeps its bytes, and the checker finds no readable record of the cycle.
#[test]
fn a_link_at_the_record_s_name_is_written_and_read_through_by_no_step() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let cut = cut_of(&name);
    let line = line_of(dir);
    let (batch, work) = lines(Row::Fill);
    let fill = given(Row::Fill, dir);
    let theirs = record::line(&fill, &opened(Opened::Cold), (&batch, work), false);
    assert_ne!(theirs, line, "another line than the publication carries");
    let aside = dir.join("aside");
    std::fs::write(&aside, &theirs).unwrap();
    std::fs::write(dir.join(&name), &theirs).unwrap();
    assert_eq!(judged(dir), Ok(true), "premise: the target's bytes read ok");
    std::fs::remove_file(dir.join(&name)).unwrap();
    std::os::unix::fs::symlink(&aside, dir.join(&name)).unwrap();
    let refused = published(dir, &name, &line).unwrap_err();
    assert_eq!(refused, "AlreadyExists", "a link at the name");
    assert!(!state::staged(dir, &name), "no staging entry is left over");
    let entry = std::fs::symlink_metadata(dir.join(&name)).unwrap();
    assert!(entry.file_type().is_symlink(), "the link stays");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), theirs);
    assert_eq!(
        judged(dir),
        Err(format!("{cut}: FilesystemLoop")),
        "the checker reads nothing through the link, and says the read's error"
    );
}

/// Another writer's regular file at the record's name stays where a directory stands at the staging name. The publication is refused ahead of any rename, at its staging name, so it installed nothing: `published` returns that refusal alone and reaches no unlink, and the other writer's file stays as the inode it was with its bytes, whether those are another text or the line the publication would write.
#[test]
fn another_writer_s_file_at_the_name_stays_where_a_directory_stands_at_the_staging_name() {
    for own_bytes in [false, true] {
        let scratch = Scratch::new();
        let (dir, name) = (scratch.path(), record::name(RUN, 4));
        let line = line_of(dir);
        let stood = match own_bytes {
            true => line.as_str(),
            false => "another writer's\n",
        };
        std::fs::write(dir.join(&name), stood).unwrap();
        let file = inode(&dir.join(&name));
        let staging = dir.join(format!("{name}.tmp"));
        std::fs::create_dir(&staging).unwrap();
        let observe = Box::new(|_: RecordStep| {});
        let (refused, reached) = scripted(Vec::new(), observe, || published(dir, &name, &line));
        assert_eq!(refused, Err("AlreadyExists".to_owned()), "{own_bytes}");
        assert!(
            !reached.contains(&RecordStep::Rename) && !reached.contains(&RecordStep::Unlink),
            "{own_bytes}: {reached:?}"
        );
        let stands = state::read(dir, &name).unwrap();
        assert_eq!(
            stands.as_deref(),
            Some(stood),
            "{own_bytes}: the file stays"
        );
        assert_eq!(inode(&dir.join(&name)), file, "{own_bytes}: as it was");
        assert!(staging.is_dir(), "{own_bytes}: the staging entry stays");
    }
}

/// A regular file that stands at the name stays where the publication fails ahead of its rename, at the staging file's creation, write or sync or at the rename itself: the publication installed nothing and hands no file back, so nothing is rolled back and no unlink is reached. The file stays as the inode it was with its bytes, whether those are another text or the very line the publication would write. The staging name is left vacant.
#[test]
fn a_file_at_the_name_stays_where_the_publication_fails_ahead_of_its_rename() {
    let ahead = [
        RecordStep::Create,
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Rename,
    ];
    for at in ahead {
        let scratch = Scratch::new();
        let (dir, name) = (scratch.path(), record::name(RUN, 4));
        let line = line_of(dir);
        for stood in ["another writer's\n", line.as_str()] {
            std::fs::write(dir.join(&name), stood).unwrap();
            let file = inode(&dir.join(&name));
            let failing = vec![(at, Scripted::Errno(libc::EIO))];
            let observe = Box::new(|_: RecordStep| {});
            let (refused, reached) = scripted(failing, observe, || published(dir, &name, &line));
            let refused = refused.unwrap_err();
            assert!(reached.contains(&at), "{at:?}: {reached:?}");
            assert!(
                !reached.contains(&RecordStep::Unlink),
                "{at:?}: {reached:?}"
            );
            assert!(
                !refused.contains("the entry's removal"),
                "{at:?}: {refused}"
            );
            let stands = state::read(dir, &name).unwrap();
            assert_eq!(stands.as_deref(), Some(stood), "{at:?}: the file stays");
            assert_eq!(inode(&dir.join(&name)), file, "{at:?}: as the file it was");
            assert!(!state::staged(dir, &name), "{at:?}: the staging name");
        }
    }
}

/// Another writer's file that the publication finds at the name behind its rename stays: `published` returns the publication's refusal with no removal, and the checker reads that writer's bytes.
#[test]
fn another_writer_s_file_at_the_name_stays_behind_a_refused_publication() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
    let whole = given(Row::Hit, &dir);
    let (batch, work) = lines(Row::Hit);
    let line = record::line(&whole, &opened(Opened::Warm), (&batch, work), false);
    let staged = dir.join(format!("{name}.tmp"));
    let observe = Box::new(move |at: RecordStep| {
        if at == RecordStep::Rename {
            std::fs::remove_file(&staged).unwrap();
            std::fs::write(&staged, "another writer's\n").unwrap();
        }
    });
    let (refused, reached) = scripted(Vec::new(), observe, || published(&dir, &name, &line));
    assert!(reached.contains(&RecordStep::Rename), "{reached:?}");
    let said = "a look behind the rename found another file at the record's name";
    assert_eq!(refused, Err(said.to_owned()), "no removal");
    let stands = state::read(&dir, &name).unwrap();
    assert_eq!(stands.as_deref(), Some("another writer's\n"));
}

/// A publication that fails behind its rename leaves no record: where the directory's sync fails, the record the rename installed is rolled back and the checker finds none, also where that sync's error is of the kind that a staging conflict has. A retirement whose removal fails is refused with the record standing.
#[test]
fn a_publication_that_fails_behind_its_rename_leaves_no_record() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let cut = cut_of(&name);
    let whole = given(Row::Hit, dir);
    let (batch, work) = lines(Row::Hit);
    let line = record::line(&whole, &opened(Opened::Warm), (&batch, work), false);
    for errno in [libc::EIO, libc::EEXIST] {
        let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(errno))];
        let observe = Box::new(|_: RecordStep| {});
        let (refused, reached) = scripted(unsynced, observe, || published(dir, &name, &line));
        let renamed = reached.iter().position(|at| *at == RecordStep::Rename);
        let synced = reached
            .iter()
            .position(|at| *at == RecordStep::DirectorySync);
        assert!(renamed.is_some() && renamed < synced, "{reached:?}");
        let behind = &reached[synced.expect("the sync that failed") + 1..];
        let unlinked = behind.iter().position(|at| *at == RecordStep::Unlink);
        let synced_again = behind
            .iter()
            .rposition(|at| *at == RecordStep::DirectorySync);
        assert!(
            unlinked.is_some() && unlinked < synced_again,
            "the rollback's unlink and the sync behind it: {reached:?}"
        );
        let refused = refused.unwrap_err();
        assert!(!refused.contains("the entry's removal"), "{refused}");
        assert_eq!(state::read(dir, &name).unwrap(), None, "no record stands");
        assert_eq!(judged(dir), Err(cut.clone()));
    }
    assert_eq!(published(dir, &name, &line), Ok(()));
    let kept = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let unmoved = Box::new(|_: RecordStep| {});
    let (refused, reached) = scripted(kept, unmoved, || retired(dir, &name));
    assert!(reached.contains(&RecordStep::Unlink), "{reached:?}");
    assert_eq!(refused, Err(format!("{name}: PermissionDenied")));
    assert_eq!(state::read(dir, &name).unwrap().as_ref(), Some(&line));
}

/// A retirement that fails behind its unlink leaves no record. The earlier record stands and reads ok; the retirement's unlink runs and the directory's sync behind it fails. `retired` hands that error on, which the command returns with exit 2, and the record is gone: the checker finds none. A retirement whose unlink fails is refused with the record standing, and the checker still reads it.
#[test]
fn a_retirement_that_fails_behind_its_unlink_leaves_no_record() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let cut = cut_of(&name);
    let line = line_of(dir);
    let observe = || Box::new(|_: RecordStep| {});
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(judged(dir), Ok(true), "the earlier record reads ok");
    let kept = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let (refused, reached) = scripted(kept, observe(), || retired(dir, &name));
    assert!(!reached.contains(&RecordStep::DirectorySync), "{reached:?}");
    assert_eq!(refused, Err(format!("{name}: PermissionDenied")));
    assert_eq!(
        judged(dir),
        Ok(true),
        "refused ahead of the unlink: it stands"
    );
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (refused, reached) = scripted(unsynced, observe(), || retired(dir, &name));
    let unlinked = reached.iter().position(|at| *at == RecordStep::Unlink);
    let synced = reached
        .iter()
        .position(|at| *at == RecordStep::DirectorySync);
    assert!(unlinked.is_some() && unlinked < synced, "{reached:?}");
    let failed = std::io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(refused, Err(format!("{name}: {failed:?}")));
    assert_eq!(state::read(dir, &name).unwrap(), None, "the record is gone");
    assert_eq!(judged(dir), Err(cut.clone()), "the checker reads no record");
}

/// A retirement refuses beside an entry at the record's name aside of its own process, whatever its kind, and names it: a removal that did not return can have left another writer's only link there. The entry and the earlier record stay as the files they were, and the checker still reads that record. Once the entry has left, the retirement removes the record, and the rollback of a publication that fails behind its rename passes.
#[test]
fn a_retirement_refuses_beside_an_entry_at_the_name_aside_and_removes_nothing() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let (aside, line) = (state::aside_name(&name), line_of(dir));
    assert_eq!(published(dir, &name, &line), Ok(()));
    let refused = format!(
        "{aside}: an entry stands at this name, which a removal of this process would use; it is left as it is"
    );
    let recorded = inode(&dir.join(&name));
    for directory in [true, false] {
        match directory {
            true => std::fs::create_dir(dir.join(&aside)).unwrap(),
            false => std::fs::write(dir.join(&aside), "another writer's\n").unwrap(),
        }
        let stood = inode(&dir.join(&aside));
        assert_eq!(retired(dir, &name), Err(refused.clone()), "{directory}");
        assert_eq!(inode(&dir.join(&aside)), stood, "{directory}: it stays");
        assert_eq!(inode(&dir.join(&name)), recorded, "{directory}: the record");
        assert_eq!(judged(dir), Ok(true), "{directory}: the record reads ok");
        match directory {
            true => std::fs::remove_dir(dir.join(&aside)).unwrap(),
            false => std::fs::remove_file(dir.join(&aside)).unwrap(),
        }
    }
    assert_eq!(retired(dir, &name), Ok(()));
    assert_eq!(judged(dir), Err(cut_of(&name)), "no record stands");
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let publish = || published(dir, &name, &line);
    let (failed, reached) = scripted(unsynced, Box::new(|_| {}), publish);
    assert!(reached.contains(&RecordStep::Rename), "{reached:?}");
    let kind = std::io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(failed, Err(format!("{kind:?}")), "no failed rollback");
    assert_eq!(judged(dir), Err(cut_of(&name)), "no record stands");
    assert!(!dir.join(&aside).exists(), "the name aside");
}

/// A publication whose unlock of the written file fails behind its rename leaves no record: the rollback removes the file that the rename installed, and the checker finds none. The line is a whole record, which would read ok.
#[test]
fn a_publication_whose_unlock_fails_behind_its_rename_leaves_no_record() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let line = line_of(dir);
    crate::bind::UNLOCK_ERRNO.set(Some(libc::EBUSY));
    assert_eq!(
        published(dir, &name, &line),
        Err("ResourceBusy".to_owned()),
        "the unlock's error, and no failed removal"
    );
    assert_eq!(judged(dir), Err(cut_of(&name)), "no record stands");
    assert_eq!(
        std::fs::read_dir(dir).unwrap().count(),
        0,
        "nor an entry aside"
    );
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(
        judged(dir),
        Ok(true),
        "the same line behind an unlock that passes"
    );
}

/// An observer that runs `act` the first time the script reaches `at`, and nothing at any other step.
fn once_at(at: RecordStep, act: impl FnOnce() + 'static) -> Box<dyn FnMut(RecordStep)> {
    let mut act = Some(act);
    Box::new(move |reached: RecordStep| {
        if reached == at
            && let Some(act) = act.take()
        {
            act();
        }
    })
}

/// A file of another writer, with bytes that are not a record's, and its inode.
fn theirs(dir: &Path) -> (std::path::PathBuf, u64) {
    let path = dir.join("theirs");
    std::fs::write(&path, "another writer's\n").unwrap();
    let file = inode(&path);
    (path, file)
}

/// A file that another writer renames to the name at the publication's failed directory sync stays as the inode it was, whether it holds another text or the very bytes of the record's line. The publication reads a replacement by device and inode, and the rollback finds no file of the publication at the name: it reaches no unlink and syncs the directory once. Where that sync fails as well, `published` hands its error on behind the publication's.
#[test]
fn a_file_another_writer_renames_to_the_name_at_the_failed_sync_stays() {
    let failed = format!("{:?}", std::io::Error::from_raw_os_error(libc::EIO).kind());
    for (own_bytes, again) in [(false, false), (true, false), (false, true)] {
        let row = format!("the line's bytes: {own_bytes}, a second failed sync: {again}");
        let scratch = Scratch::new();
        let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
        let line = line_of(&dir);
        let (from, file) = theirs(&dir);
        let mut stood = "another writer's\n";
        if own_bytes {
            std::fs::write(&from, &line).unwrap();
            stood = &line;
        }
        let to = dir.join(&name);
        let renamed = move || std::fs::rename(&from, &to).unwrap();
        let replaced = once_at(RecordStep::DirectorySync, renamed);
        let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        let outcomes = vec![unsynced; 1 + usize::from(again)];
        let (refused, reached) = scripted(outcomes, replaced, || published(&dir, &name, &line));
        assert!(reached.contains(&RecordStep::Rename), "{row}: {reached:?}");
        assert!(!reached.contains(&RecordStep::Unlink), "{row}: {reached:?}");
        let synced = (reached.iter()).filter(|at| **at == RecordStep::DirectorySync);
        assert_eq!(synced.count(), 2, "{row}: one further sync: {reached:?}");
        let said = "a look behind the rename found another file at the record's name";
        let handed = match again {
            false => said.to_owned(),
            true => format!("{said}; the entry's removal: {name}: {failed}"),
        };
        assert_eq!(refused, Err(handed), "{row}");
        let stands = state::read(&dir, &name).unwrap();
        assert_eq!(stands.as_deref(), Some(stood), "{row}");
        assert_eq!(inode(&dir.join(&name)), file, "{row}: the same file");
        if !own_bytes {
            assert_eq!(judged(&dir), Err(cut_of(&name)), "{row}: no record reads");
        }
    }
}

/// A file that takes the vacant name while the publication fails ahead of its rename stays as the inode it was, also with the very bytes of the record's line: the publication installed nothing and hands no file back, so nothing is rolled back.
#[test]
fn a_file_of_the_line_s_bytes_that_takes_the_vacant_name_ahead_of_the_rename_stays() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
    let line = line_of(&dir);
    let (from, file) = theirs(&dir);
    std::fs::write(&from, &line).unwrap();
    let to = dir.join(&name);
    let arrived = once_at(RecordStep::FileSync, move || {
        std::fs::rename(&from, &to).unwrap();
    });
    let failing = vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))];
    let (refused, reached) = scripted(failing, arrived, || published(&dir, &name, &line));
    let failed = format!("{:?}", std::io::Error::from_raw_os_error(libc::EIO).kind());
    assert_eq!(refused, Err(failed), "{reached:?}");
    assert!(!reached.contains(&RecordStep::Unlink), "{reached:?}");
    let stands = state::read(&dir, &name).unwrap();
    assert_eq!(stands, Some(line), "the other writer's bytes");
    assert_eq!(inode(&dir.join(&name)), file, "the other writer's file");
}

/// An entry that takes the name while the rollback runs stays. The publication's directory sync fails behind its rename, and the rollback takes the record that the rename installed aside; as the rollback's unlink is reached, another writer renames a file of its own to the name. The unlink acts at the name aside, so the other writer's file stays at the record's name as the inode it was, and the publication's file is gone with the name aside.
#[test]
fn an_entry_that_takes_the_name_at_the_rollback_s_unlink_stays() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
    let line = line_of(&dir);
    let (from, file) = theirs(&dir);
    let to = dir.join(&name);
    let renamed = move || std::fs::rename(&from, &to).unwrap();
    let substituted = once_at(RecordStep::Unlink, renamed);
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (refused, reached) = scripted(unsynced, substituted, || published(&dir, &name, &line));
    let refused = refused.unwrap_err();
    assert!(reached.contains(&RecordStep::Unlink), "{reached:?}");
    assert!(!refused.contains("the entry's removal"), "{refused}");
    let stands = state::read(&dir, &name).unwrap();
    assert_eq!(stands.as_deref(), Some("another writer's\n"));
    assert_eq!(inode(&dir.join(&name)), file, "the other writer's file");
    let left = std::fs::read_dir(&dir).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(left, [OsString::from(&name)], "no entry aside");
}

/// Where the record's name is vacant by the time the rollback looks, the rollback syncs the directory once and unlinks nothing. The publication's directory sync fails behind its rename, and as that sync is reached the name is removed. The rollback then reaches one further directory sync and no unlink, and where that sync fails as well, `published` hands its error on behind the publication's.
#[test]
fn a_name_that_is_vacant_at_the_rollback_is_synced_once_and_unlinked_by_no_step() {
    let failed = format!("{:?}", std::io::Error::from_raw_os_error(libc::EIO).kind());
    for again in [false, true] {
        let scratch = Scratch::new();
        let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
        let line = line_of(&dir);
        let at = dir.join(&name);
        let removed = once_at(RecordStep::DirectorySync, move || {
            std::fs::remove_file(&at).unwrap();
        });
        let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        let outcomes = vec![unsynced; 1 + usize::from(again)];
        let (refused, reached) = scripted(outcomes, removed, || published(&dir, &name, &line));
        let synced = (reached.iter()).filter(|at| **at == RecordStep::DirectorySync);
        assert_eq!(synced.count(), 2, "{again}: one further sync: {reached:?}");
        assert!(
            !reached.contains(&RecordStep::Unlink),
            "{again}: {reached:?}"
        );
        let handed = match again {
            false => failed.clone(),
            true => format!("{failed}; the entry's removal: {name}: {failed}"),
        };
        assert_eq!(refused, Err(handed), "{again}");
        assert_eq!(state::read(&dir, &name).unwrap(), None);
    }
}

/// A retirement at a name where no entry stands syncs the directory, which carries an unlink that no sync followed, and reaches no unlink. It hands on the sync's error.
#[test]
fn a_retirement_at_a_vacant_name_syncs_the_directory_and_hands_on_its_error() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let observe = || Box::new(|_: RecordStep| {});
    let (retiring, reached) = scripted(Vec::new(), observe(), || retired(dir, &name));
    assert_eq!(retiring, Ok(()));
    let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    assert_eq!(reached, synced, "one sync and no unlink");
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (retiring, reached) = scripted(unsynced, observe(), || retired(dir, &name));
    let failed = std::io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(retiring, Err(format!("{name}: {failed:?}")));
    assert_eq!(reached, synced, "the sync that failed");
}
