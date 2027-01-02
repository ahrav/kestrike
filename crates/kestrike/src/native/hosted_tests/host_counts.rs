//! `free_hugepages` requires a sysfs pools directory and returns `None` if any pool directory or count file is a symbolic link, has an unverified or different mount ID, or has a count file exceeding 21 bytes.

use std::os::fd::BorrowedFd;
use std::os::unix::fs::symlink;

use super::super::hosted::{Free, Reads, free_hugepages, kernel_counts};
use super::*;
use crate::bind::local_fs::Magic;
use crate::bind::{PINNED, STAND_IN_TYPE, UNREAD, UNREPORTED};

/// Fixtures use `sysfs` to report `SYSFS_MAGIC` for local descriptors.
pub(super) fn sysfs(_: BorrowedFd<'_>) -> std::io::Result<Magic> {
    Ok(libc::SYSFS_MAGIC)
}

fn unread(_: BorrowedFd<'_>) -> std::io::Result<Magic> {
    Err(std::io::Error::from_raw_os_error(libc::EIO))
}

fn pools(name: &str, count: &str) -> PathBuf {
    let root = scratch(name);
    std::fs::create_dir(root.join("hugepages-2048kB")).unwrap();
    std::fs::write(root.join("hugepages-2048kB/free_hugepages"), count).unwrap();
    root
}

fn read_as(kind: fn(BorrowedFd<'_>) -> std::io::Result<Magic>, root: &Path) -> Option<Free> {
    STAND_IN_TYPE.set(Some(kind));
    let free = free_hugepages(root);
    STAND_IN_TYPE.set(None);
    free
}

/// A count file holds at most 21 bytes: the 20 digits of the largest 64-bit count and the kernel's line feed.
#[test]
fn a_count_file_of_more_than_twenty_one_bytes_reads_as_no_count() {
    let largest = "18446744073709551615\n";
    let root = pools("count-bytes", largest);
    let count = root.join("hugepages-2048kB/free_hugepages");
    let fits = read_as(sysfs, &root);
    std::fs::write(&count, format!("{largest}\n")).unwrap();
    let longer = read_as(sysfs, &root);
    std::fs::write(&count, format!("7{}", "\n".repeat(21))).unwrap();
    let padded = read_as(sysfs, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(fits, Some(Free::from([(2048, u64::MAX)])), "21 bytes");
    assert_eq!(longer, None, "22 bytes: the largest count and a line feed");
    assert_eq!(padded, None, "22 bytes: one digit and 21 line feeds");
}

#[test]
fn a_pool_or_a_count_that_is_a_symbolic_link_reads_as_no_count() {
    let root = pools("count-links", "12\n");
    let aside = scratch("count-links-aside");
    std::fs::write(aside.join("free_hugepages"), "3\n").unwrap();
    let large = root.join("hugepages-1048576kB");
    symlink(&aside, &large).unwrap();
    let linked_pool = read_as(sysfs, &root);
    std::fs::remove_file(&large).unwrap();
    std::fs::create_dir(&large).unwrap();
    symlink(aside.join("free_hugepages"), large.join("free_hugepages")).unwrap();
    let linked_count = read_as(sysfs, &root);
    std::fs::remove_file(large.join("free_hugepages")).unwrap();
    std::fs::write(large.join("free_hugepages"), "3\n").unwrap();
    let plain = read_as(sysfs, &root);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&aside);
    assert_eq!(linked_pool, None, "a pool that is a link to a directory");
    assert_eq!(linked_count, None, "a count that is a link to a file");
    let both = Free::from([(2048, 12), (1_048_576, 3)]);
    assert_eq!(plain, Some(both), "the control: the same count in a file");
}

#[test]
fn the_counts_are_read_only_from_a_directory_on_sysfs() {
    let root = pools("count-type", "12\n");
    let local = free_hugepages(&root);
    let untyped = read_as(unread, &root);
    let shown = read_as(sysfs, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(local, None, "a directory of a local file system");
    assert_eq!(untyped, None, "a file system type that cannot be read");
    assert_eq!(shown, Some(Free::from([(2048, 12)])), "the control");
}

#[test]
fn a_pool_and_its_count_are_each_held_to_the_mount_of_the_directory_above() {
    let root = pools("count-mount", "12\n");
    UNREPORTED.set(libc::STATX_MNT_ID);
    let unreported = read_as(sysfs, &root);
    UNREPORTED.set(0);
    // The pool's pin arms the hook for the count's pin. If that hook remains armed, `read_as` returned before pinning the count.
    UNREAD.set(Some(libc::EIO));
    PINNED.set(Some(Box::new(|| PINNED.set(Some(Box::new(|| ()))))));
    let pool = (
        read_as(sysfs, &root),
        UNREAD.take(),
        PINNED.take().is_some(),
    );
    let at_second_pin = || PINNED.set(Some(Box::new(|| UNREAD.set(Some(libc::EIO)))));
    PINNED.set(Some(Box::new(at_second_pin)));
    let count = (read_as(sysfs, &root), UNREAD.take());
    let armed = PINNED.take().is_some();
    let control = read_as(sysfs, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(unreported, None, "a kernel that reports no mount ID");
    assert_eq!(
        pool,
        (None, None, true),
        "the pool's mount is compared, ahead of the count's pin"
    );
    assert_eq!((count, armed), ((None, None), false), "the count's is");
    assert_eq!(control, Some(Free::from([(2048, 12)])));
}

/// The program's count ahead of the arena's release reads again the count file of each page size that the count ahead of it kept open: it gives what those files hold at that moment, for the page sizes of that earlier count, and spends what was kept. It reads nothing where no count stands ahead of it, where it was made once already, where a kept file holds no count or more than 21 bytes by then, and where the count ahead of it read nothing.
///
/// The case rejects a later count that gives the earlier count's numbers, one that lists the directory again and so names a page size the earlier count did not hold, and one that reads from what an earlier count kept behind a count that read nothing.
#[test]
fn the_count_ahead_of_the_arena_s_release_reads_each_kept_count_file_again() {
    let root = pools("count-again", "12\n");
    let small = root.join("hugepages-2048kB/free_hugepages");
    let large = root.join("hugepages-1048576kB");
    std::fs::create_dir(&large).unwrap();
    std::fs::write(large.join("free_hugepages"), "3\n").unwrap();
    STAND_IN_TYPE.set(Some(sysfs));
    let counts = kernel_counts(&root);
    let listed = || counts.lock().unwrap().count();
    let again = || counts.lock().unwrap().again();
    assert_eq!(again(), None, "no count stands ahead");
    assert_eq!(listed(), Some(Free::from([(2048, 12), (1_048_576, 3)])));
    // The pools change behind the count: one count falls, and a third page size appears.
    std::fs::write(&small, "7\n").unwrap();
    std::fs::create_dir(root.join("hugepages-64kB")).unwrap();
    std::fs::write(root.join("hugepages-64kB/free_hugepages"), "5\n").unwrap();
    let kept = Free::from([(2048, 7), (1_048_576, 3)]);
    assert_eq!(again(), Some(kept), "the kept files, read again");
    assert_eq!(again(), None, "the count spent what was kept");
    let three = Free::from([(64, 5), (2048, 7), (1_048_576, 3)]);
    assert_eq!(listed(), Some(three.clone()), "a count lists the pools");
    std::fs::write(&small, "many\n").unwrap();
    assert_eq!(again(), None, "a kept file that holds no count");
    std::fs::write(&small, "7\n").unwrap();
    assert_eq!(listed(), Some(three.clone()), "the control: the pools read");
    std::fs::write(&small, "18446744073709551615\n\n").unwrap();
    assert_eq!(again(), None, "a kept file of 22 bytes");
    std::fs::write(&small, "7\n").unwrap();
    assert_eq!(listed(), Some(three), "the control: a count that keeps");
    std::fs::create_dir(root.join("other")).unwrap();
    assert_eq!(listed(), None, "an entry that is no pool");
    assert_eq!(again(), None, "the count ahead read nothing");
    STAND_IN_TYPE.set(None);
    let _ = std::fs::remove_dir_all(&root);
}
