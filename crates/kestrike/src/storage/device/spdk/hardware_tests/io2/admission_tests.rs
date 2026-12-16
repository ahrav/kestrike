//! The admission of the kind word `io2` and the steps behind it.

use std::time::Duration;

use super::super::cell::binding::{BOOT, Binder, Host, INSTANCE, OwnerLock};
use super::super::cell::measure::{Reads, Steps};
use super::admission::{KIND, admitted};
use super::tenure_tests::Dir;

fn unset(_: &str) -> Option<std::ffi::OsString> {
    None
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
    let unreleased = Steps::release(&binder, serial, None, &none);
    assert!(unreleased.is_err(), "premise: no record holds the volume");
    assert_eq!(Steps::release(&steps, serial, None, &none), unreleased);
}
