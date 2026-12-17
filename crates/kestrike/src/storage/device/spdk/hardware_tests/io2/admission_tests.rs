//! The admission of the kind word `io2` and the steps behind it.

use std::time::Duration;

use super::super::cell::binding::{BOOT, Binder, Host, INSTANCE, OwnerLock, mappings_path};
use super::super::cell::measure::{Reads, Steps, device};
use super::admission::{KIND, admitted};
use super::measure::entered;
use super::measure_tests::inputs;
use super::tenure_tests::Dir;

fn unset(_: &str) -> Option<std::ffi::OsString> {
    None
}

/// `release`'s answer, asked again for up to ten seconds while it reads the owner lock as held by another. A child process that another case of this test process starts holds a copy of each of the process's descriptors until its `exec`, the descriptor of an owner lock this case released among them, and the lock reads as held until then.
fn released_once_free<T>(release: impl Fn() -> Result<T, String>) -> Result<T, String> {
    let asked = std::time::Instant::now();
    loop {
        match release() {
            Err(held)
                if held == "release: the owner lock: WouldBlock"
                    && asked.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            answered => return answered,
        }
    }
}

/// The kind admits the word `io2` and refuses every other word, the binder's `ebs` among them, by its own reason; a variable that names an ENI is refused ahead of the word. No refusal writes an entry.
#[test]
fn the_kind_admits_the_word_io2_and_refuses_each_other_word() {
    let dir = Dir::new();
    assert_eq!(KIND, "io2");
    let steps = admitted(&unset, Host::system(), dir.path(), "io2");
    let steps = steps.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(Steps::state_dir(&steps), dir.path());
    for word in [
        "ebs",
        "nvme",
        "hdd",
        "made",
        "",
        "IO2",
        "io2 ",
        "io",
        "io2-capture",
    ] {
        let refused = admitted(&unset, Host::system(), dir.path(), word).err();
        let alone = format!("kind {word}: this entry measures io2 alone");
        assert_eq!(refused, Some(alone), "{word}");
    }
    let eni = |name: &str| (name == "KESTRIKE_CELL_ENI").then(|| "eni-0".into());
    for word in ["io2", "ebs"] {
        let refused = admitted(&eni, Host::system(), dir.path(), word).err();
        let named = "KESTRIKE_CELL_ENI: the measure command binds no ENI";
        assert_eq!(refused.as_deref(), Some(named), "{word}");
    }
    let entries = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(entries, 0, "an admission and a refusal write nothing");
}

/// Over one host and one state directory, each step of the kind answers as the binder's own step does: the host's roots, the state directory, the read of the held record, the controller of a serial and the release of a volume that no record holds.
#[test]
fn the_kind_s_steps_answer_as_the_binder_s_own() {
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let binder = Binder::new(host.clone(), state.path().to_owned());
    let steps = admitted(&unset, host, state.path(), "io2");
    let steps = steps.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(Reads::host(&steps).sys(), Reads::host(&binder).sys());
    assert_eq!(Steps::state_dir(&steps), Steps::state_dir(&binder));
    let serial = "vol0123456789abcdef";
    let unresolved = Reads::resolved(&binder, serial);
    assert!(unresolved.is_err(), "premise: the host lists no controller");
    assert_eq!(Reads::resolved(&steps, serial), unresolved);
    {
        let lock = OwnerLock::acquire(state.path()).unwrap();
        let pair = (INSTANCE, BOOT);
        assert_eq!(
            Reads::held(&steps, &lock, pair),
            Reads::held(&binder, &lock, pair)
        );
        assert_eq!(Reads::held(&steps, &lock, pair), Ok(None));
    }
    let none = || Duration::ZERO;
    let unreleased = released_once_free(|| Steps::release(&binder, serial, None, &none));
    // Matching owner-lock refusals would otherwise satisfy the comparison of the two releases.
    assert_eq!(
        unreleased,
        Err("release: the mappings file: mappings".to_owned()),
        "premise: the owner lock is free and no record holds the volume"
    );
    let kind_s = released_once_free(|| Steps::release(&steps, serial, None, &none));
    assert_eq!(kind_s, unreleased);
}

/// Under the cell's mark of an unproven stop the measure case of the kind is refused at its admission and binds nothing. The case `characterize` of this module leaves that mark, the entry `cell-unstopped` with the boot's id, where the end of its writer is not proven. With it in the state directory, the entry of the measure case, by the kind's steps and the cell's probe as the case's driver calls them, is refused in the cell's words on an unproven stop: the mark stays, and no record of a binding is written.
#[test]
fn a_mark_of_an_unproven_stop_refuses_the_kind_s_measure_at_its_admission() {
    use std::os::unix::fs::MetadataExt;
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let steps = admitted(&unset, host, state.path(), "io2");
    let steps = steps.unwrap_or_else(|refused| panic!("{refused}"));
    let mark = state.path().join("cell-unstopped");
    std::fs::write(&mark, BOOT).unwrap();
    let base = inputs(state.path(), false).base();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let entry = || entered(&base, owner, |lock| device(&base, &steps, lock)).map(drop);
    // An attempt that another case's child process holds off for a moment, by its copy of a descriptor of the owner lock, is made again.
    let asked = std::time::Instant::now();
    let refused = loop {
        match entry() {
            Err(held)
                if held.contains("the owner lock") && asked.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            answered => break answered.expect_err("the mark refuses the entry"),
        }
    };
    assert!(
        refused.ends_with(
            "a driver's stop was unproven in this boot: reboot the host before the next bind"
        ),
        "{refused}"
    );
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), BOOT);
    assert!(!mappings_path(state.path()).exists(), "nothing was bound");
}
