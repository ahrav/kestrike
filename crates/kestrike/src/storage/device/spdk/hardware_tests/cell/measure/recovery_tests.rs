//! `driven` recovers a kept soak store in the directory its owner lock holds, whatever state path its caller hands it and, in the binding file's head form, whatever directory the lock's saved path names by then.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::binding::{Binder, Check, Record, RecordStep, Recorded, spawn_quiet};
use super::super::device::unmarked;
use super::super::measure_steps_tests::{freed, made_host};
use super::super::owner::{Cut, KEEPING, KEPT, keep_store, recover_store};
use super::super::owner_tests::{Scratch, scripted, shape};
use super::{Stopped, Tenures, Untenured, driven};
use crate::native::Environment;

#[unit_fixture]
fn stored(dir: &Path, watermark: &str) {
    let store = dir.join(crate::soak::STORE_DIR);
    std::fs::create_dir(&store).unwrap();
    std::fs::write(store.join("watermark"), watermark).unwrap();
    for (path, mode) in [(store.clone(), 0o700), (store.join("watermark"), 0o600)] {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    }
}

fn standing(dir: &Path) -> (Vec<String>, Option<String>, Option<String>) {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let watermark = |store: &str| std::fs::read_to_string(dir.join(store).join("watermark")).ok();
    (names, watermark(crate::soak::STORE_DIR), watermark(KEPT))
}

#[unit_fixture]
fn private(dir: &Path) {
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700)).unwrap();
}

type Driven = Result<((), Stopped), Untenured>;

#[unit_fixture]
/// `arena` prefixes each `try_arena` error with `"arena "` when constructing a `Refused`.
fn recovered(ended: &Driven) -> bool {
    match ended {
        Ok(_) => true,
        Err(refused) => refused.why().starts_with("arena "),
    }
}

#[unit_fixture]
fn stores(dir: &Path) -> (Vec<String>, Option<String>, Option<String>) {
    let (mut names, live, kept) = standing(dir);
    names.retain(|name| name.starts_with(crate::soak::STORE_DIR));
    (names, live, kept)
}

#[unit_fixture]
fn driven_behind(root: &Path, locked: &Path, given: &Path, rebound: impl FnOnce()) -> Driven {
    driven_under(root, locked, given, rebound, Box::new(|_| {}))
}

#[unit_fixture]
fn driven_under(
    root: &Path,
    locked: &Path,
    given: &Path,
    rebound: impl FnOnce(),
    observe: Box<dyn FnMut(RecordStep)>,
) -> Driven {
    let mappings = Record::sample();
    mappings.write(locked);
    let (instance, boot) = mappings.pair();
    let host = made_host(&root.join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let began = freed(|| {
        let read = |_: &Path, _: &str| Ok(());
        let start = |_: &Recorded| Ok(Environment::detached());
        match unmarked(&host, (given, boot), &held, read, start) {
            Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
            began => Ok(began),
        }
    });
    let (lock, env) = began.unwrap().unwrap();
    env.registered();
    let admitted = super::super::device::state_of(&lock).unwrap();
    rebound();

    let shape = shape();
    let binder = Binder::new(host, given.to_owned());
    let of = Tenures {
        binder: &binder,
        state: given,
        admitted,
        binding: &held,
        shape: &shape,
        scope: (super::super::sim::RUN, super::super::sim::CYCLE),
        limit_us: u64::MAX,
        boot,
    };
    let (mut io, mut custody) = (None, None);
    let drive = || driven(&of, &mut io, (lock, env), &mut custody, |_| (), |_| None);
    let ((lock, ended), _) = scripted(Vec::new(), observe, drive);
    assert!(lock.is_some());
    ended
}

#[test]
fn a_retargeted_ancestor_alias_leaves_the_recovery_in_the_directory_the_lock_holds() {
    let _quiet = spawn_quiet();
    let (ours, other, links) = (Scratch::new(), Scratch::new(), Scratch::new());
    let (locked, elsewhere) = (ours.path().join("state"), other.path().join("state"));
    private(&locked);
    private(&elsewhere);
    stored(&locked, "the locked run\n");
    assert_eq!(keep_store(&locked), Ok(()));
    stored(&elsewhere, "the other volume\n");
    assert_eq!(keep_store(&elsewhere), Ok(()));
    stored(&elsewhere, "the other run\n");
    let before = standing(&elsewhere);
    let marks = (before.1.as_deref(), before.2.as_deref());
    assert_eq!(marks, (Some("the other run\n"), Some("the other volume\n")));

    let alias = links.path().join("alias");
    std::os::unix::fs::symlink(ours.path(), &alias).unwrap();
    let given = alias.join("state");
    let ended = driven_behind(ours.path(), &locked, &given, || {
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        let through = std::fs::canonicalize(&given).unwrap();
        assert_eq!(through, std::fs::canonicalize(&elsewhere).unwrap());
    });
    assert!(recovered(&ended), "{ended:?}");

    let (names, live, kept) = standing(&locked);
    assert_eq!((live.as_deref(), kept), (Some("the locked run\n"), None));
    assert!(!names.iter().any(|name| name == KEEPING), "{names:?}");
    assert_eq!(standing(&elsewhere), before);
}

#[test]
fn a_directory_that_takes_the_lock_s_saved_path_keeps_its_stores_while_the_held_directory_is_recovered()
 {
    if include_str!("../binding.rs") == include_str!("../binding_start.rs") {
        return;
    }
    let _quiet = spawn_quiet();
    let ours = Scratch::new();
    let root = ours.path();
    let (locked, elsewhere, moved) = (root.join("state"), root.join("other"), root.join("moved"));
    private(&locked);
    private(&elsewhere);
    stored(&locked, "the locked run\n");
    assert_eq!(keep_store(&locked), Ok(()));
    stored(&elsewhere, "the other volume\n");
    assert_eq!(keep_store(&elsewhere), Ok(()));
    stored(&elsewhere, "the other run\n");
    let before = standing(&elsewhere);
    let marks = (before.1.as_deref(), before.2.as_deref());
    assert_eq!(marks, (Some("the other run\n"), Some("the other volume\n")));

    let ended = driven_behind(root, &locked, &locked, || {
        std::fs::rename(&locked, &moved).unwrap();
        std::fs::rename(&elsewhere, &locked).unwrap();
    });
    assert!(recovered(&ended), "{ended:?}");

    let (names, live, kept) = standing(&moved);
    let held = "the directory the lock holds";
    assert_eq!(
        (live.as_deref(), kept),
        (Some("the locked run\n"), None),
        "{held}"
    );
    assert!(
        !names.iter().any(|name| name == KEEPING),
        "{held}: {names:?}"
    );
    assert_eq!(standing(&locked), before, "the directory at the saved path");
}

#[test]
fn directories_that_move_at_the_first_directory_open_of_a_kept_only_install_leave_the_recovery_in_the_held_directory()
 {
    if include_str!("../binding.rs") == include_str!("../binding_start.rs") {
        return;
    }
    let _quiet = spawn_quiet();
    let ours = Scratch::new();
    let root = ours.path();
    let (locked, elsewhere, moved) = (root.join("state"), root.join("other"), root.join("moved"));
    private(&locked);
    private(&elsewhere);
    stored(&locked, "the locked run\n");
    assert_eq!(keep_store(&locked), Ok(()));
    stored(&elsewhere, "the other volume\n");
    assert_eq!(keep_store(&elsewhere), Ok(()));
    stored(&elsewhere, "the other run\n");
    let before = standing(&elsewhere);

    let installed = std::rc::Rc::new(std::cell::Cell::new(None));
    let (seen, from, to, other) = (installed.clone(), locked.clone(), moved.clone(), elsewhere);
    let mut opens = 0;
    let observe = Box::new(move |step| {
        opens += usize::from(step == RecordStep::DirectoryOpen);
        if step == RecordStep::DirectoryOpen && opens == 1 {
            let live = from.join(crate::soak::STORE_DIR).join("watermark");
            seen.set(Some(std::fs::read_to_string(live).ok()));
            std::fs::rename(&from, &to).unwrap();
            std::fs::rename(&other, &from).unwrap();
        }
    });
    let ended = driven_under(root, &locked, &locked, || {}, observe);
    assert!(recovered(&ended), "{ended:?}");

    let renamed = Some(Some("the locked run\n".to_owned()));
    let premise = "premise: the move ran behind the install's rename";
    assert_eq!(installed.take(), renamed, "{premise}");
    let (names, live, kept) = standing(&moved);
    let held = "the directory the lock holds";
    assert_eq!(
        (live.as_deref(), kept),
        (Some("the locked run\n"), None),
        "{held}"
    );
    assert!(
        !names.iter().any(|name| name == KEEPING),
        "{held}: {names:?}"
    );
    assert_eq!(standing(&locked), before, "the directory at the saved path");
}

/// Held recovery installs the kept store through the lock's directory descriptor. Named recovery refuses the symlink at the saved path, preserving the kept store and its keep marker.
#[test]
fn a_link_at_the_lock_s_saved_path_is_refused_by_the_named_recovery_and_passed_by_the_held_one() {
    let _quiet = spawn_quiet();
    let ours = Scratch::new();
    let root = ours.path();
    let (locked, moved) = (root.join("state"), root.join("moved"));
    private(&locked);
    stored(&locked, "the locked run\n");
    assert_eq!(keep_store(&locked), Ok(()));
    let before = stores(&locked);
    assert_eq!(before.2.as_deref(), Some("the locked run\n"));

    let named = std::cell::RefCell::new(None);
    let ended = driven_behind(root, &locked, &locked, || {
        std::fs::rename(&locked, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &locked).unwrap();
        named.replace(Some((recover_store(&locked), stores(&moved))));
    });

    let link = std::fs::symlink_metadata(&locked).unwrap();
    assert!(link.file_type().is_symlink(), "premise: the link stands");
    let refused = Err(Cut::new("the state directory is no private directory"));
    let at_the_link = Some((refused, before.clone()));
    assert_eq!(named.take(), at_the_link, "the named recovery at the link");
    if include_str!("../binding.rs") == include_str!("../binding_start.rs") {
        let refused = ended.expect_err("the named recovery passed a link");
        assert_eq!(refused.why(), "the state directory is no private directory");
        assert_eq!(stores(&moved), before, "the directory behind the link");
        return;
    }
    assert!(recovered(&ended), "{ended:?}");
    let (names, live, kept) = standing(&moved);
    assert_eq!((live.as_deref(), kept), (Some("the locked run\n"), None));
    assert!(!names.iter().any(|name| name == KEEPING), "{names:?}");
}

/// When the held directory's kept store lacks `KEEPING`, `driven` propagates the recovery refusal and leaves both the held directory and the directory at the saved path unchanged.
#[test]
fn a_recovery_refused_in_the_held_directory_is_driven_s_refusal_and_the_directory_at_the_saved_path_keeps_its_stores()
 {
    if include_str!("../binding.rs") == include_str!("../binding_start.rs") {
        return;
    }
    let _quiet = spawn_quiet();
    let ours = Scratch::new();
    let root = ours.path();
    let (locked, elsewhere, moved) = (root.join("state"), root.join("other"), root.join("moved"));
    private(&locked);
    private(&elsewhere);
    stored(&locked, "the locked run\n");
    assert_eq!(keep_store(&locked), Ok(()));
    std::fs::remove_file(locked.join(KEEPING)).unwrap();
    stored(&elsewhere, "the other volume\n");
    assert_eq!(keep_store(&elsewhere), Ok(()));
    stored(&elsewhere, "the other run\n");
    let (held, other) = (stores(&locked), standing(&elsewhere));
    assert_eq!(held.2.as_deref(), Some("the locked run\n"));
    assert_eq!(other.2.as_deref(), Some("the other volume\n"));

    let ended = driven_behind(root, &locked, &locked, || {
        std::fs::rename(&locked, &moved).unwrap();
        std::fs::rename(&elsewhere, &locked).unwrap();
    });

    let refused = ended.expect_err("the recovery of a kept store with no keep marker");
    let unmarked = "the kept soak-store is refused, and it and the soak-store stand as they were: no keep marker stands, so no keep moved it aside";
    assert_eq!(refused.why(), unmarked);
    assert_eq!(stores(&moved), held, "the directory the lock holds");
    assert_eq!(standing(&locked), other, "the directory at the saved path");
}
