//! The covering rule on real mounts, for layouts that a table fixture
//! cannot make: a link of `proc` that leads to a held file, a base held
//! on the lower of two mounts stacked at one place, a parent step that
//! enters a mount on the thread's root directory, and a base spelled from
//! a working directory that a mount covers.
//!
//! Each layout runs in a forked copy that enters user, process and mount
//! namespaces of its own and forks the first process of its PID
//! namespace. That process mounts a `tmpfs` as its root directory with a
//! fresh `proc` below it, changes root into it and judges over its own
//! mount table, through [`Host::system`] or a host whose `proc` base a
//! layout spells. The kernel's answer for each refused spelling is held
//! beside the rule's. Three layouts mount a file over a boot ID: there a
//! plain read by the refused spelling gives that file's text, where the
//! boot ID by its own path reads as the kernel's. The layout of the
//! covered working directory mounts no such file: a plain read by its
//! refused spelling gives the boot ID itself, and the texts of two links
//! show that the directory the thread holds and the directory at its
//! printed name lead to `proc` by different routes. The error's text
//! tells a refusal of the cover rules from a refusal of the probe, and
//! each layout holds the one it expects; every check of the cover rules
//! gives the same text.

use std::ffi::CString;
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace,
};
use super::fixture::{euid, not_run, run_body};
use super::host::Host;
use crate::scratch::own_dir;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// How long behind its own start a layout's copies may run: the copy
/// that mounts and judges, and the copy that unshares and waits for it.
/// Each layout takes its start anew, so a layout that ran long leaves the
/// next its whole time. The first cutoff stands ahead of the second by
/// more than the bound of the wait behind a kill, so the copy that waits
/// kills and reaps the copy that mounts, the first process of its PID
/// namespace, which a kill of its parent would leave running. A case
/// runs two layouts at most, one behind the other, and twice the second
/// cutoff with that bound stands ahead of [`CHILD_DEADLINE`], which counts
/// from the child's spawn.
const LAYOUT_CUTOFF: Duration = Duration::from_secs(15);
const COPY_CUTOFF: Duration = Duration::from_secs(22);

/// The boot ID's path under the copy's `proc`, and that path below a base.
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";
const BELOW: &str = "sys/kernel/random/boot_id";
/// The text of a file that a layout mounts over a boot ID. The layout of
/// the covered working directory mounts none.
const COVER: &str = "the text of a file mounted over the boot ID";

/// Exit codes of the copies, beside [`NO_MOUNT`] and [`MOUNT_FAILED`].
const NO_NAMESPACE: i32 = 30;
const NO_LAYOUT: i32 = 31;
const NO_COVER: i32 = 32;
const OWN_PATH_UNREAD: i32 = 33;
const READ_COVER: i32 = 34;
const READ_OTHER: i32 = 35;
const CONTROL_UNREAD: i32 = 36;
const REFUSED_OTHERWISE: i32 = 37;
const NO_ROUTE: i32 = 38;
const LATER_MOUNT_REFUSED: i32 = 39;

/// The refusal of an entry that a mount covers, and of one for which the
/// rule's open, with no link to a held place followed, answers `ELOOP`.
const COVERED: &str = "a mount covers the entry";
const HELD: &str = "the entry's lookup, with no link to a held place followed, answered ELOOP";

/// Makes `root` the calling process's root directory: a `tmpfs` mounted
/// there, with a fresh `proc` at `/proc` and the file `/cover` that holds
/// [`COVER`]. Returns the boot ID that `proc` shows ahead of every other
/// mount of a layout.
fn rooted(root: &Path) -> Result<String, i32> {
    mount_code(Path::new("none"), root, c"tmpfs", 0)?;
    let made =
        fs::create_dir(root.join("proc")).is_ok() && fs::write(root.join("cover"), COVER).is_ok();
    if !made {
        return Err(NO_LAYOUT);
    }
    mount_code(Path::new("proc"), &root.join("proc"), c"proc", 0)?;
    let path = CString::new(root.as_os_str().as_bytes()).map_err(|_| NO_LAYOUT)?;
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return Err(NO_LAYOUT);
    }
    plain(BOOT_ID)
        .filter(|boot| !boot.is_empty() && boot != COVER)
        .ok_or(NO_LAYOUT)
}

/// The exit code of `layout`, run in the first process of user, process
/// and mount namespaces of its own with the root directory [`rooted`]
/// makes of a scratch directory. `layout` takes the boot ID `rooted`
/// returns. A fresh `proc` shows the processes of the namespace its
/// mounter is in, so the copy that unshares forks the process that mounts.
/// The scratch directory serves as a mount point alone, so it stands on
/// the general scratch base, which a `tmpfs` can be.
///
/// A mount that the kernel refuses while [`rooted`] makes the root
/// directory is a host that cannot mount, and the copy exits with
/// [`NO_MOUNT`]. Behind those two mounts the host has shown that it
/// mounts, so a mount of the layout's own that the kernel refuses exits
/// with [`LATER_MOUNT_REFUSED`], which fails the case.
///
/// The layout's start is taken here, at the call. The copy that mounts is
/// waited for until [`LAYOUT_CUTOFF`] behind it
/// and the copy that unshares until [`COPY_CUTOFF`]; a copy that runs past
/// its cutoff is sent `SIGKILL` and waited for within a further bound, and
/// the case fails. The scratch directory is removed where the wait returns
/// and where it panics.
fn outcome_of(layout: impl FnOnce(&str) -> i32) -> i32 {
    let started = Instant::now();
    let root = MountPoint(own_dir(
        &crate::scratch::temp_base(euid()),
        "bind-real-mounts",
        0o700,
    ));
    in_a_copy_by(started + COPY_CUTOFF, || {
        if own_user_namespace(libc::CLONE_NEWPID | libc::CLONE_NEWNS).is_err() {
            return NO_NAMESPACE;
        }
        in_a_copy_by(started + LAYOUT_CUTOFF, || match rooted(&root.0) {
            Ok(boot) => match layout(&boot) {
                NO_MOUNT => LATER_MOUNT_REFUSED,
                code => code,
            },
            Err(code) => code,
        })
    })
}

/// A layout's scratch directory in the parent's mount namespace, removed
/// at the drop: behind the wait for the copies, and at a panic of it. The
/// directory stays empty there, since a copy makes every file of its
/// layout behind the mount it makes on the directory in a mount namespace
/// of its own, so the removal is that of an empty directory.
struct MountPoint(PathBuf);

impl Drop for MountPoint {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

fn bound(source: &str, over: &str) -> Result<(), i32> {
    mount_code(Path::new(source), Path::new(over), c"", libc::MS_BIND)
}

fn fresh_proc(over: &str) -> Result<(), i32> {
    mount_code(Path::new("proc"), Path::new(over), c"proc", 0)
}

/// The trimmed text a read of `path` gives with no rule asked.
fn plain(path: impl AsRef<Path>) -> Option<String> {
    (fs::read_to_string(path).ok()).map(|text| text.trim().to_owned())
}

/// Judges a copy's exit code for `layout`. A host that refuses the
/// namespaces, or a mount of the root directory in them, makes no layout,
/// and the case is not run. A mount of the layout's own that the kernel
/// refuses behind the root directory's mounts fails the case.
fn settled(outcome: i32, layout: &str) {
    match outcome {
        0 => {}
        NO_NAMESPACE => not_run(
            "this host refuses user, process and mount namespaces of its own, or their ID maps",
        ),
        NO_MOUNT => not_run("this host refuses a mount in namespaces of its own"),
        LATER_MOUNT_REFUSED => panic!(
            "under {layout}, the kernel refused a mount of the layout's own behind the two mounts \
             of its root directory"
        ),
        MOUNT_FAILED => {
            panic!("premise: a mount of {layout} fails with an error other than a refusal")
        }
        NO_LAYOUT => panic!("premise: a step of {layout} other than a mount failed"),
        NO_COVER => panic!(
            "premise: under {layout}, a plain read by the refused spelling gives the text of the \
             file mounted over the boot ID; where the layout reads them, the boot ID by its own \
             path reads as the kernel's and a descriptor's link prints the path it was opened by"
        ),
        OWN_PATH_UNREAD => {
            panic!("under {layout}, the boot ID by its own path did not read as the kernel's")
        }
        NO_ROUTE => panic!(
            "premise: under {layout}, a plain read below the working directory gives the boot \
             ID, the kernel prints /work for that directory, and the link of the held \
             directory and the link at the printed name lead where the layout puts them"
        ),
        CONTROL_UNREAD => {
            panic!("under {layout}, the control's spelling did not read as the kernel's")
        }
        REFUSED_OTHERWISE => {
            panic!("under {layout}, the entry was refused for another reason than the layout's")
        }
        READ_COVER => panic!(
            "under {layout}, the rule passed the entry, whose read gives the text of the file \
             mounted over the boot ID"
        ),
        READ_OTHER => panic!("under {layout}, the rule passed the entry"),
        code => panic!("under {layout}, the copy exited {code}"),
    }
}

/// The code of the rule's answer for `entry`, which a layout expects
/// refused with the error text `why`. A refusal with another text is
/// printed on standard error ahead of its code, which names no text.
fn refused(host: &Host, entry: &Path, why: &str) -> i32 {
    match host.kernel(entry) {
        Err(refusal) if refusal.to_string() == why => 0,
        Err(refusal) => {
            eprintln!(
                "{}: refused with {refusal:?}, where {why:?} is expected",
                entry.display()
            );
            REFUSED_OTHERWISE
        }
        Ok(shown) if plain(shown).as_deref() == Some(COVER) => READ_COVER,
        Ok(_) => READ_OTHER,
    }
}

/// Whether the rule passes `entry` and its read gives `expected`, for an
/// entry a layout expects read. A refusal by the rule and a read that
/// gives another text are printed on standard error, each as what it is:
/// the code a layout returns for either names neither.
fn reads(host: &Host, entry: &Path, expected: &str) -> bool {
    match host.kernel(entry).map(Host::read) {
        Ok(Some(text)) if text == expected => true,
        Ok(read) => {
            eprintln!(
                "{}: passed, and its read gave {read:?}, where {expected:?} is expected",
                entry.display()
            );
            false
        }
        Err(refusal) => {
            eprintln!(
                "{}: refused with {refusal:?}, where a read is expected",
                entry.display()
            );
            false
        }
    }
}

/// The mount that hides the file mount over the boot ID from the table's
/// lookup, while a descriptor opened ahead of it holds that file.
#[derive(Clone, Copy)]
enum Hidden {
    /// The bind of `proc/sys` on itself, the layout the rule admits.
    ByTheBind,
    /// A second whole `proc` mounted on the first.
    ByASecondProc,
}

/// A file mounted over the boot ID, a descriptor opened on it and one on
/// the directory that holds it, then the mount of `hidden`. The entry is
/// the file descriptor's link below `proc/thread-self/fd`, which prints
/// the boot ID's own path and leads to the file mounted over it. Under the
/// second `proc` a second entry has such a link on its way: the boot ID
/// named below the link of the directory's descriptor, which a plain read
/// follows to the same file.
fn through_a_descriptor_link(boot: &str, hidden: Hidden) -> i32 {
    let held = || -> Result<(File, File), i32> {
        bound("/cover", BOOT_ID)?;
        let held = File::open(BOOT_ID).map_err(|_| NO_LAYOUT)?;
        let above = File::open("/proc/sys/kernel/random").map_err(|_| NO_LAYOUT)?;
        match hidden {
            Hidden::ByTheBind => bound("/proc/sys", "/proc/sys")?,
            Hidden::ByASecondProc => fresh_proc("/proc")?,
        }
        Ok((held, above))
    };
    let (held, above) = match held() {
        Ok(held) => held,
        Err(code) => return code,
    };
    let link = PathBuf::from(format!("/proc/thread-self/fd/{}", held.as_raw_fd()));
    let printed = fs::read_link(&link).ok();
    if plain(&link).as_deref() != Some(COVER) || printed.as_deref() != Some(Path::new(BOOT_ID)) {
        return NO_COVER;
    }
    let host = Host::system();
    if !reads(&host, Path::new(BOOT_ID), boot) {
        return OWN_PATH_UNREAD;
    }
    // Under the bind the cover rules refuse the link by its absolute text,
    // ahead of the probe; under the second `proc` they pass it, and the
    // probe alone refuses.
    let why = match hidden {
        Hidden::ByTheBind => COVERED,
        Hidden::ByASecondProc => HELD,
    };
    let answered = refused(&host, &link, why);
    if answered != 0 || !matches!(hidden, Hidden::ByASecondProc) {
        return answered;
    }
    let below = PathBuf::from(format!(
        "/proc/thread-self/fd/{}/boot_id",
        above.as_raw_fd()
    ));
    if plain(&below).as_deref() != Some(COVER) {
        return NO_COVER;
    }
    refused(&host, &below, HELD)
}

/// A lookup through a descriptor link is refused where the link leads to
/// a file that a later mount hides from the table's lookup. The link
/// prints the boot ID's own path, and the kernel follows it to the file
/// the descriptor holds. Under a second `proc` on the first, which hides
/// the lower mount's file mount, the cover rules pass the printed path and
/// the probe refuses the entry on the kernel's word. Under the bind of
/// `proc/sys` on itself, which hides the file mount below it, the cover
/// rules refuse the link by its absolute text. The boot ID by its own
/// path reads under both layouts. A descriptor link on the way of an
/// entry is refused as one at its end is: under the second `proc`, the
/// boot ID named below the link of a descriptor held on its directory
/// reads as the file mounted over it, and the probe refuses it.
#[test]
fn a_lookup_through_a_descriptor_link_to_a_file_a_later_mount_hides_is_refused() {
    run_body(
        "bind::identity_real_mounts_tests::a_lookup_through_a_descriptor_link_to_a_file_a_later_mount_hides_is_refused",
        CHILD_DEADLINE,
        || {
            for (hidden, layout) in [
                (Hidden::ByTheBind, "the bind of proc/sys on itself"),
                (Hidden::ByASecondProc, "a second proc mounted on the first"),
            ] {
                let outcome = outcome_of(|boot| through_a_descriptor_link(boot, hidden));
                settled(outcome, layout);
            }
        },
    );
}

/// How a base is spelled so that it stands on the lower of two `proc`
/// mounts stacked at `/proc`, where its canonical name is `/proc`.
#[derive(Clone, Copy)]
enum Held {
    /// `.`, with the working directory set to the lower mount's root
    /// ahead of the upper mount.
    WorkingDirectory,
    /// The link of a descriptor opened on the lower mount's root ahead of
    /// the upper mount.
    Descriptor,
}

/// A file mounted over the boot ID of the first `proc`, the working
/// directory and a descriptor set on that mount's root, then a second
/// `proc` mounted on the first. The entry is the boot ID below the base
/// that `held` spells, which stands on the lower mount. With the working
/// directory set again, on the upper mount's root, the base `.` reads.
fn below_a_held_lower_base(boot: &str, held: Held) -> i32 {
    let stacked = || -> Result<File, i32> {
        bound("/cover", BOOT_ID)?;
        std::env::set_current_dir("/proc").map_err(|_| NO_LAYOUT)?;
        let root = File::open("/proc").map_err(|_| NO_LAYOUT)?;
        fresh_proc("/proc")?;
        Ok(root)
    };
    let root = match stacked() {
        Ok(root) => root,
        Err(code) => return code,
    };
    let base = match held {
        Held::WorkingDirectory => PathBuf::from("."),
        Held::Descriptor => PathBuf::from(format!("/proc/thread-self/fd/{}", root.as_raw_fd())),
    };
    let entry = base.join(BELOW);
    if plain(&entry).as_deref() != Some(COVER) || plain(BOOT_ID).as_deref() != Some(boot) {
        return NO_COVER;
    }
    if !reads(&Host::system(), Path::new(BOOT_ID), boot) {
        return OWN_PATH_UNREAD;
    }
    let host = Host {
        proc: base,
        ..Host::system()
    };
    let answered = refused(&host, &entry, COVERED);
    if answered != 0 || !matches!(held, Held::WorkingDirectory) {
        return answered;
    }
    if std::env::set_current_dir("/proc").is_err() {
        return NO_LAYOUT;
    }
    if reads(&host, &entry, boot) {
        0
    } else {
        CONTROL_UNREAD
    }
}

/// A base held on the lower of two `proc` mounts stacked at one place
/// answers for no entry. The table names the upper mount on top at the
/// base's canonical name, and hides the lower mount's file mount over the
/// boot ID from its lookup, while a read through a base spelled as the
/// working directory or through a descriptor's link starts on the lower
/// mount and reaches that file. The cover rules refuse each such base,
/// ahead of the probe. The rule holds the base as spelled to the
/// directory of its canonical name by mount ID; other checks of the cover
/// rules refuse these two bases as well, with the same text, so the case
/// holds the refusal and not which check gives it. The fixture case
/// `a_base_link_that_leaves_the_directory_its_table_walks_from_is_covered`
/// holds the first check by itself. The boot ID below `/proc` reads, and
/// so does the boot ID below the working directory once that directory is
/// the upper mount's root. The case holds no such control for the base
/// spelled through a descriptor's link: its one row is the refusal.
#[test]
fn a_base_held_on_the_lower_of_two_stacked_proc_mounts_answers_for_no_entry() {
    run_body(
        "bind::identity_real_mounts_tests::a_base_held_on_the_lower_of_two_stacked_proc_mounts_answers_for_no_entry",
        CHILD_DEADLINE,
        || {
            for (held, layout) in [
                (
                    Held::WorkingDirectory,
                    "two stacked proc mounts, the working directory on the lower",
                ),
                (
                    Held::Descriptor,
                    "two stacked proc mounts, a descriptor on the lower",
                ),
            ] {
                let outcome = outcome_of(|boot| below_a_held_lower_base(boot, held));
                settled(outcome, layout);
            }
        },
    );
}

/// The boot ID spelled through a parent step that reaches the thread's
/// root directory.
const STEPPED: &str = "/proc/../proc/sys/kernel/random/boot_id";

/// A `tmpfs` mounted on the root directory behind the change of root,
/// with a second `proc` inside it and a file mounted over that mount's
/// boot ID. A lookup from the root directory starts below the `tmpfs`,
/// and the step up of [`STEPPED`] to that directory enters it: `/..`
/// names its root, where the layout makes its entries. [`STEPPED`] reads
/// ahead of the `tmpfs`, with no mount on the root directory.
fn through_a_parent_step_to_the_root(boot: &str) -> i32 {
    let host = Host::system();
    if !reads(&host, Path::new(STEPPED), boot) {
        return CONTROL_UNREAD;
    }
    let stacked = || -> Result<(), i32> {
        mount_code(Path::new("none"), Path::new("/"), c"tmpfs", 0)?;
        let made = fs::create_dir("/../proc").is_ok() && fs::write("/../cover", COVER).is_ok();
        if !made {
            return Err(NO_LAYOUT);
        }
        fresh_proc("/../proc")?;
        bound("/../cover", "/../proc/sys/kernel/random/boot_id")
    };
    if let Err(code) = stacked() {
        return code;
    }
    if plain(STEPPED).as_deref() != Some(COVER) || plain(BOOT_ID).as_deref() != Some(boot) {
        return NO_COVER;
    }
    if !reads(&host, Path::new(BOOT_ID), boot) {
        return OWN_PATH_UNREAD;
    }
    refused(&host, Path::new(STEPPED), COVERED)
}

/// An entry that names a parent step is refused where a mount stands on
/// the thread's root directory. The rule steps a `..` back lexically and
/// keeps the mount on the root directory, with every mount attached to
/// it, out of its candidates, while the kernel's step up to that
/// directory enters the mount and reaches the file mounted over the boot
/// ID of the `proc` inside it. The same entry reads with no mount on the
/// root directory, and the boot ID spelled as a descent reads with one.
#[test]
fn an_entry_whose_parent_step_enters_a_mount_on_the_root_directory_is_refused() {
    run_body(
        "bind::identity_real_mounts_tests::an_entry_whose_parent_step_enters_a_mount_on_the_root_directory_is_refused",
        CHILD_DEADLINE,
        || {
            let outcome = outcome_of(through_a_parent_step_to_the_root);
            settled(
                outcome,
                "a tmpfs on the root directory with a second proc inside it",
            );
        },
    );
}

/// The `proc` base spelled below the working directory `/work`.
const VIEW: &str = "view";

/// The working directory `/work` with a link `view` in it, and the boot
/// ID below the base `view`, spelled from that directory. With `covered`
/// unset the link leads straight to `/proc`. With it set, the link of the
/// held directory leads to `/proc` through a link that a `tmpfs` over
/// `/proc/fs` supplies, and a `tmpfs` mounted over `/work` behind that
/// holds a `view` that leads straight to `/proc`. The name the kernel
/// prints for the working directory then names the upper directory, whose
/// link passes no mount below `proc`, while a lookup from the working
/// directory starts at the held one. Both links end at the root of the
/// one `proc`, so a plain read gives the boot ID under both layouts.
/// Behind the refusal the working directory is set to the upper `/work`,
/// by its name, and the same base and entry read under the same mounts.
fn below_a_working_directory(boot: &str, covered: bool) -> i32 {
    let made = || -> Result<(), i32> {
        fs::create_dir("/work").map_err(|_| NO_LAYOUT)?;
        std::env::set_current_dir("/work").map_err(|_| NO_LAYOUT)?;
        if !covered {
            return symlink("/proc", "/work/view").map_err(|_| NO_LAYOUT);
        }
        mount_code(Path::new("none"), Path::new("/proc/fs"), c"tmpfs", 0)?;
        symlink("/proc", "/proc/fs/back").map_err(|_| NO_LAYOUT)?;
        symlink("/proc/fs/back", "/work/view").map_err(|_| NO_LAYOUT)?;
        mount_code(Path::new("none"), Path::new("/work"), c"tmpfs", 0)?;
        symlink("/proc", "/work/view").map_err(|_| NO_LAYOUT)
    };
    if let Err(code) = made() {
        return code;
    }
    let entry = Path::new(VIEW).join(BELOW);
    let held = if covered { "/proc/fs/back" } else { "/proc" };
    let routed = std::env::current_dir().ok().as_deref() == Some(Path::new("/work"))
        && fs::read_link(VIEW).ok().as_deref() == Some(Path::new(held))
        && fs::read_link("/work/view").ok().as_deref() == Some(Path::new("/proc"));
    if !routed || plain(&entry).as_deref() != Some(boot) {
        return NO_ROUTE;
    }
    let host = Host {
        proc: PathBuf::from(VIEW),
        ..Host::system()
    };
    if covered {
        let answered = refused(&host, &entry, COVERED);
        if answered != 0 {
            return answered;
        }
        let upper = std::env::set_current_dir("/work").is_ok()
            && fs::read_link(VIEW).ok().as_deref() == Some(Path::new("/proc"));
        if !upper {
            return NO_ROUTE;
        }
    }
    if reads(&host, &entry, boot) {
        0
    } else {
        CONTROL_UNREAD
    }
}

/// A base that is not absolute answers for no entry where a mount covers
/// the working directory. The rule walks such a base from the name the
/// kernel prints for the working directory, and the kernel looks it up
/// from the directory the thread holds. Under a mount over that directory
/// the printed name is another directory: here its link leads straight to
/// `proc`, while the held directory's link passes a link that a mount
/// below `proc` supplies. The rule holds the printed name to the held
/// directory by mount ID and inode and counts the base as covered where
/// they differ. Both links end at the root of the one `proc`, so the
/// base's tie to its canonical name passes and does not refuse the entry.
/// The same base reads where no mount covers the working directory, and
/// it reads under the refusing layout's own mounts once the working
/// directory is the upper one: the mounts alone refuse nothing.
#[test]
fn a_base_below_a_working_directory_that_a_mount_covers_answers_for_no_entry() {
    run_body(
        "bind::identity_real_mounts_tests::a_base_below_a_working_directory_that_a_mount_covers_answers_for_no_entry",
        CHILD_DEADLINE,
        || {
            for (covered, layout) in [
                (false, "a working directory that no mount covers"),
                (
                    true,
                    "a mount over the working directory, whose held link passes a mount below proc",
                ),
            ] {
                let outcome = outcome_of(|boot| below_a_working_directory(boot, covered));
                settled(outcome, layout);
            }
        },
    );
}
