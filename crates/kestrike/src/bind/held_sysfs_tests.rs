//! A missed controller lookup answers `NotFound` only for the listing of the
//! sysfs base it holds open.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use super::fixture::{Fixture, VOLUME, make_fifo, release};
use super::identity::IdentityError;
use super::kind::DeviceRequest;

const TABLE: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
const ABSENT: &str = "vol-0fedcba9876543210";
const CALLS: usize = 2000;

fn missed(fixture: &Fixture) -> Result<(), IdentityError> {
    (fixture.host.resolve(&DeviceRequest::ebs(ABSENT))).map(drop)
}

#[test]
fn a_held_base_that_is_not_the_selected_mount_s_root_certifies_no_miss() {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::NotFound),
        "premise: the planted mount ID of sys is the sysfs record's"
    );
    fixture.file("sys/.mount-id", "99\n");
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::Unverifiable("controllers")),
        "a clean end with no match, the held base on another mount"
    );
    fs::remove_dir_all(fixture.host.sys.join("class/nvme")).unwrap();
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::Unverifiable("controllers")),
        "a missing listing, the held base on another mount"
    );
    fixture.mounts(TABLE);
    assert_eq!(
        missed(&fixture),
        Err(IdentityError::NotFound),
        "the missing listing under the held root of the selected mount"
    );
}

fn missed_after(fixture: &Fixture, change: impl FnOnce() + Send) -> Result<(), IdentityError> {
    let planted = fixture.host.sys.join(".mount-id");
    let id = fs::read(&planted).unwrap();
    make_fifo(&planted);
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut sink = fs::OpenOptions::new().write(true).open(&planted).unwrap();
            change();
            let _sent = sink.write_all(&id);
        });
        let answered = missed(fixture);
        let _reader = release(&planted);
        writer.join().unwrap();
        fs::remove_file(&planted).unwrap();
        fs::write(&planted, &id).unwrap();
        answered
    })
}

#[test]
fn a_listing_replaced_behind_the_scan_is_not_the_held_base_s_listing() {
    let fixture = Fixture::new(4096);
    fixture.mounts(TABLE);
    assert_eq!(
        missed_after(&fixture, || ()),
        Err(IdentityError::NotFound),
        "premise: the scanned listing is the held base's, with the planted ID read from a FIFO"
    );
    let listing = fixture.host.sys.join("class/nvme");
    let replaced = missed_after(&fixture, || {
        fs::rename(&listing, fixture.host.sys.join("class/moved")).unwrap();
        fs::create_dir(&listing).unwrap();
    });
    assert_eq!(
        replaced,
        Err(IdentityError::Unverifiable("controllers")),
        "another directory stands at class/nvme beneath the held base"
    );
}

fn false_misses(decoy_has_listing: bool) -> usize {
    let mut fixture = Fixture::new(4096);
    let decoy = fixture.root.join("decoy");
    let made = if decoy_has_listing {
        decoy.join("class/nvme")
    } else {
        decoy
    };
    fs::create_dir_all(made).unwrap();
    let link = fixture.root.join("sysalias");
    symlink("sys", &link).unwrap();
    fixture.host.sys = link.clone();
    fixture.mounts(TABLE);
    let found = fixture.host.resolve(&DeviceRequest::ebs(VOLUME));
    assert!(found.is_ok(), "premise: the stable link finds the serial");
    let staged = fixture.root.join("staged");
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut target = "decoy";
            while !done.load(Ordering::Relaxed) {
                symlink(target, &staged).unwrap();
                fs::rename(&staged, &link).unwrap();
                target = if target == "decoy" { "sys" } else { "decoy" };
            }
        });
        let answers = (0..CALLS).map(|_| fixture.host.resolve(&DeviceRequest::ebs(VOLUME)));
        let missed = answers
            .filter(|answer| matches!(answer, Err(IdentityError::NotFound)))
            .count();
        done.store(true, Ordering::Relaxed);
        missed
    })
}

#[test]
fn a_linked_base_redirected_during_the_lookup_certifies_no_miss() {
    assert_eq!(
        false_misses(false),
        0,
        "of {CALLS} lookups of a listed serial, with the link flipping to a tree with no \
         listing, those that answered NotFound"
    );
    assert_eq!(
        false_misses(true),
        0,
        "of {CALLS} lookups of a listed serial, with the link flipping to a tree with an \
         empty listing, those that answered NotFound"
    );
}
