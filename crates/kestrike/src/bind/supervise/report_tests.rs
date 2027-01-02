//! The cases of the report file's writer: what a reader of the file's name finds behind each install, at
//! what mode, and what a failed install leaves.

use std::fs;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::super::OwnerLock;
use super::super::authority_tests::names_in;
use super::super::fixture::temp_base;
use super::super::held_directory::HeldDirectory;
use super::super::held_directory_tests::DEFAULT_ACL;
use super::super::mappings::STAGING_SUFFIX;
use super::report::{REPORT_NAME, install};
use super::tests::file_size_limit;
use crate::exact_child;

/// Bounds the fresh process of a case that changes its process's limits from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// How long the writer of the concurrent case replaces the file for its reader's reads.
const REPLACED: Duration = Duration::from_secs(30);

/// A private directory of the case's own, which stands for a state directory, and its descriptor.
fn state(tag: &str) -> (PathBuf, HeldDirectory) {
    let dir = crate::scratch::own_dir(&temp_base(), tag, 0o700);
    let held = HeldDirectory::open(&dir).expect("the directory's descriptor");
    (dir, held)
}

/// The bytes and the permission bits of the file `report` of `dir`, the name a reader outside the
/// supervisor's process opens.
fn report(dir: &Path) -> (Vec<u8>, u32) {
    let path = dir.join("report");
    let mode = fs::symlink_metadata(&path).unwrap().mode() & 0o7777;
    (fs::read(&path).unwrap(), mode)
}

/// Takes the default access list off `dir`, where it carries one: a file made there then takes its mode
/// from the process's mask. A directory whose file system keeps no such list carries none.
fn no_default_acl(dir: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).unwrap();
    // SAFETY: `path` and the attribute's name are NUL-terminated strings that outlive the call.
    let removed = unsafe { libc::removexattr(path.as_ptr(), DEFAULT_ACL.as_ptr()) };
    let refused = std::io::Error::last_os_error().raw_os_error();
    let none = [Some(libc::ENODATA), Some(libc::EOPNOTSUPP)];
    assert!(
        removed == 0 || none.contains(&refused),
        "the default access list of the case's directory: {refused:?}"
    );
}

/// Each install leaves the report file holding that seal's bytes alone, at mode `0o600`, and no other entry:
/// a longer seal over a shorter one and a shorter over a longer, over a staging entry an earlier install
/// left, over bytes of another writer at the report's name, over a link there and over a link at the staging
/// name, each of whose targets keeps its bytes. An acquisition of the owner lock leaves the report file and
/// an entry at its staging name as they stood. A writer that wrote into the standing file would keep the
/// longer seal's tail and write through the link, and one that opened its staging name without an exclusive
/// create would write through a link that stands there and publish it.
#[test]
fn each_install_leaves_the_report_file_holding_one_seal_alone_at_mode_0600() {
    let (dir, held) = state("report-install");
    let staging = dir.join(format!("{REPORT_NAME}{STAGING_SUFFIX}"));
    let (short, long) = (vec![0x5A; 300], vec![0xA5; 61_000]);
    install(&held, &short).unwrap();
    assert_eq!(report(&dir), (short.clone(), 0o600));
    install(&held, &long).unwrap();
    assert_eq!(report(&dir), (long.clone(), 0o600));
    fs::write(&staging, b"an install that was cut short").unwrap();
    install(&held, &short).unwrap();
    assert_eq!(report(&dir), (short.clone(), 0o600));
    assert_eq!(names_in(&dir), [REPORT_NAME]);
    fs::write(
        dir.join(REPORT_NAME),
        b"bytes of another writer, longer than a short seal",
    )
    .unwrap();
    fs::set_permissions(
        dir.join(REPORT_NAME),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    install(&held, &short).unwrap();
    assert_eq!(report(&dir), (short.clone(), 0o600));
    let target = dir.join("elsewhere");
    fs::write(&target, b"the link's target").unwrap();
    fs::remove_file(dir.join(REPORT_NAME)).unwrap();
    symlink(&target, dir.join(REPORT_NAME)).unwrap();
    install(&held, &long).unwrap();
    assert_eq!(report(&dir), (long, 0o600));
    assert_eq!(fs::read(&target).unwrap(), b"the link's target");
    symlink(&target, &staging).unwrap();
    install(&held, &short).unwrap();
    assert_eq!(report(&dir), (short.clone(), 0o600));
    assert_eq!(fs::read(&target).unwrap(), b"the link's target");
    assert_eq!(names_in(&dir), ["elsewhere", REPORT_NAME]);
    fs::remove_file(&target).unwrap();
    fs::write(&staging, b"an install that was cut short").unwrap();
    drop(OwnerLock::acquire(&dir).expect("the owner lock of the directory"));
    assert_eq!(report(&dir), (short, 0o600));
    assert_eq!(
        fs::read(&staging).unwrap(),
        b"an install that was cut short"
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// A reader that opens the report file's name while it is replaced reads one seal whole at each read: its
/// bytes are those of one of the two seals the writer alternates, a long one and a short one, and of no
/// part or mix of them, and the name links a file at each open. The writer replaces the file until the
/// reader has read another seal than at its read before 200 times, each of which has a replacement between
/// two of its reads. A writer that removed the standing file ahead of its rename would leave a reader no
/// file, and one that truncated the standing file and wrote into it would hand a reader an empty file, a
/// part of a seal, or the head of one seal before the tail of the other.
#[test]
fn a_reader_finds_one_seal_whole_at_each_read_while_the_report_file_is_replaced() {
    const CHANGES: usize = 200;
    let (dir, held) = state("report-read");
    let seals = [vec![0xA5; 61_000], vec![0x5A; 300]];
    install(&held, &seals[0]).unwrap();
    let changes = AtomicUsize::new(0);
    let done = AtomicBool::new(false);
    /// Tells the reader to stop when it is dropped.
    struct Told<'d>(&'d AtomicBool);
    impl Drop for Told<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let path = dir.join("report");
    // The guard tells the reader to stop on every way out of the writer's loop, a panic of an install
    // among them, so the scope's join of the reader ends and the panic is the case's.
    let (installs, installed) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut last = None;
            while !done.load(Ordering::Acquire) {
                let bytes = fs::read(&path).expect("the report file's read");
                let Some(seal) = seals.iter().position(|seal| *seal == bytes) else {
                    panic!(
                        "a read of {} bytes that begin {:?} is no seal whole",
                        bytes.len(),
                        &bytes[..bytes.len().min(4)]
                    );
                };
                if last.replace(seal).is_some_and(|before| before != seal) {
                    changes.fetch_add(1, Ordering::AcqRel);
                }
            }
        });
        let bound = Instant::now() + REPLACED;
        let told = Told(&done);
        let (mut installs, mut installed) = (0_usize, Ok(()));
        while changes.load(Ordering::Acquire) < CHANGES
            && installed.is_ok()
            && !reader.is_finished()
            && Instant::now() < bound
        {
            installs += 1;
            installed = install(&held, &seals[installs % 2]);
        }
        drop(told);
        reader.join().expect("the reader's thread");
        (installs, installed)
    });
    installed.expect("an install");
    assert!(
        changes.load(Ordering::Acquire) >= CHANGES,
        "the reader read a changed seal {} times in {REPLACED:?}, of {CHANGES}",
        changes.load(Ordering::Acquire)
    );
    assert_eq!(report(&dir), (seals[installs % 2].clone(), 0o600));
    assert_eq!(names_in(&dir), [REPORT_NAME]);
    fs::remove_dir_all(&dir).unwrap();
}

/// An install that fails ahead of its rename leaves the report file as it stood. Under a limit on the size
/// of a file the process writes, with `SIGXFSZ` ignored, a seal longer than the limit is refused: the report
/// file still holds the earlier seal whole at mode `0o600`, and no staging entry stands. With the limit
/// lifted the same seal installs. Under a umask that takes the owner's write bit from a created file, an
/// install still leaves the file at mode `0o600`. A default access list on the directory would stand in
/// the mask's place at each create, and the case's directory inherits one where its base carries one, so
/// the case takes the list off its own directory and holds its premise: a file it makes there under the
/// mask, at the mode an install's create asks, reads `0o400`. A writer that wrote into the standing file would leave it
/// cut at the limit, and one that kept the mode its create left would leave it at `0o400`.
#[test]
fn a_failed_install_leaves_the_earlier_report_whole_and_no_staging_entry() {
    exact_child::run(
        "bind::supervise::report_tests::a_failed_install_leaves_the_earlier_report_whole_and_no_staging_entry",
        CHILD_DEADLINE,
        || {
            // SAFETY: `signal` takes its arguments by value and changes this process's action for `SIGXFSZ`.
            let ignored = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
            assert_ne!(ignored, libc::SIG_ERR);
            let (dir, held) = state("report-failed");
            let (earlier, later) = (vec![0x5A; 300], vec![0xA5; 61_000]);
            install(&held, &earlier).unwrap();
            file_size_limit(Some(4096));
            let refused = install(&held, &later).expect_err("a seal longer than the limit");
            assert_eq!(refused.raw_os_error(), Some(libc::EFBIG), "{refused}");
            assert_eq!(report(&dir), (earlier, 0o600));
            assert_eq!(names_in(&dir), [REPORT_NAME]);
            file_size_limit(None);
            install(&held, &later).unwrap();
            assert_eq!(report(&dir), (later.clone(), 0o600));
            no_default_acl(&dir);
            // SAFETY: `umask` takes its argument by value and changes this process's file mode mask.
            unsafe { libc::umask(0o277) };
            let probe = dir.join("probe");
            let mut made = fs::OpenOptions::new();
            made.write(true).create_new(true).mode(0o600);
            drop(made.open(&probe).unwrap());
            assert_eq!(
                fs::symlink_metadata(&probe).unwrap().mode() & 0o7777,
                0o400,
                "premise: a create in the case's directory leaves what the mask leaves"
            );
            fs::remove_file(&probe).unwrap();
            install(&held, &later).unwrap();
            assert_eq!(report(&dir), (later, 0o600));
            assert_eq!(names_in(&dir), [REPORT_NAME]);
            fs::remove_dir_all(&dir).unwrap();
        },
    );
}
