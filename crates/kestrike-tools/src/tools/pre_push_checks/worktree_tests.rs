use std::io::Cursor;

use super::{
    Entries, Exposure, Gap, Kernel, Mapping, Reading, Root, Status, Taken, Unusable, VALIDATOR,
    Walk, advice, barred, exposed, letters, mapping, placed, planted, predates_validator, remapped,
    taken, unrunnable, walked, writable,
};
#[cfg(target_os = "linux")]
use super::{cleared, removals, swept};
use crate::hook::{Check, ORDER};

type Held = <Kernel as Entries>::Held;

pub(crate) fn foreign_entry(
    trusted: Option<&std::path::Path>,
    path: &std::path::Path,
    user: u32,
    mapping: Mapping,
    mounts: Option<&[u8]>,
) -> Result<Walk, Unusable> {
    super::foreign_entry(trusted, path, user, mapping, || mounts.map(<[u8]>::to_vec))
}

pub(crate) fn judged(
    trusted: Option<&std::path::Path>,
    chosen: &std::ffi::OsStr,
    user: u32,
    mapping: Mapping,
    mounts: Option<&[u8]>,
) -> Result<std::path::PathBuf, Unusable> {
    super::judged(trusted, chosen, user, mapping, || {
        mounts.map(<[u8]>::to_vec)
    })
}

pub(crate) fn held(path: &std::path::Path) -> std::io::Result<Held> {
    assert!(path.is_absolute());
    Kernel.open(None, path.as_os_str())
}

#[cfg(target_os = "linux")]
fn held_at(path: &std::path::Path) -> Held {
    held(path).expect("the entry opens")
}

fn status_of(path: &std::path::Path) -> Status {
    let held = held(path).expect("the entry opens");
    Kernel.status(&held).expect("the status reads")
}

pub(crate) fn mount_of(entry: &std::path::Path) -> Option<u64> {
    let held = held(entry).expect("the entry opens");
    Kernel.mount(&held).expect("the mount reads")
}

fn link_filesystems(
    holder: &std::path::Path,
    link: &std::path::Path,
) -> [std::io::Result<bool>; 2] {
    [holder, link].map(|path| held(path).and_then(|entry| Kernel.procfs(&entry)))
}

type Mount<'a> = &'a dyn Fn(&Held) -> Option<std::io::Result<Option<u64>>>;
type Probe<'a> = &'a dyn Fn(&Held) -> Option<std::io::Result<bool>>;
type Owner<'a> = &'a dyn Fn(Status) -> u32;

/// `Stubbed` reads through [`Kernel`]. Where `mount` or `probe` returns `Some`, that value
/// replaces the kernel's mount id or the kernel's answer about an entry's filesystem.
struct Stubbed<'a> {
    mount: Mount<'a>,
    probe: Probe<'a>,
    owner: Owner<'a>,
}

impl Entries for Stubbed<'_> {
    type Held = Held;

    fn open(&self, above: Option<&Held>, name: &std::ffi::OsStr) -> std::io::Result<Held> {
        Kernel.open(above, name)
    }

    fn status(&self, held: &Held) -> std::io::Result<Status> {
        let mut found = Kernel.status(held)?;
        found.owner = (self.owner)(found);
        Ok(found)
    }

    fn mount(&self, held: &Held) -> std::io::Result<Option<u64>> {
        (self.mount)(held).unwrap_or_else(|| Kernel.mount(held))
    }

    fn procfs(&self, entry: &Held) -> std::io::Result<bool> {
        (self.probe)(entry).unwrap_or_else(|| Kernel.procfs(entry))
    }

    fn target(&self, link: &Held) -> std::io::Result<std::path::PathBuf> {
        Kernel.target(link)
    }
}

fn holds(held: &Held, path: &std::path::Path) -> bool {
    Kernel.status(held).expect("the status reads") == status_of(path)
}

/// `Counted` reads through [`Kernel`]. `held` is the number of entries it opened that the walk
/// has not dropped, `opened` the number of entries it opened, and `statuses` the number of
/// entries whose status the walk asked for.
#[derive(Default)]
pub(crate) struct Counted {
    pub(crate) held: std::cell::Cell<usize>,
    pub(crate) opened: std::cell::Cell<usize>,
    pub(crate) statuses: std::cell::Cell<usize>,
    /// The opens by name that confirm a recorded mount.
    pub(crate) named: std::cell::Cell<usize>,
    fail_status: Option<Status>,
    fail_open: Option<(Status, &'static str, i32)>,
    fail_mount: Option<Status>,
    fail_target: Option<Status>,
    fixed_mount: Option<u64>,
    /// Entries that report a mount id of their own, each with that id.
    own_mounts: Vec<(Status, u64)>,
}

impl Counted {
    fn scripted_mount(&self, found: std::io::Result<Status>) -> Option<u64> {
        let found = found.ok()?;
        let own = self.own_mounts.iter().find(|(entry, _)| *entry == found);
        own.map(|(_, id)| *id).or(self.fixed_mount)
    }
}

pub(crate) struct Count<'a>(Held, &'a std::cell::Cell<usize>);

impl Drop for Count<'_> {
    fn drop(&mut self) {
        self.1.set(self.1.get() - 1);
    }
}

impl<'a> Entries for &'a Counted {
    type Held = Count<'a>;

    fn open(
        &self,
        above: Option<&Count<'a>>,
        name: &std::ffi::OsStr,
    ) -> std::io::Result<Count<'a>> {
        if let Some((parent, leaf, errno)) = self.fail_open
            && name == leaf
            && above.is_some_and(|entry| Kernel.status(&entry.0).ok() == Some(parent))
        {
            return Err(std::io::Error::from_raw_os_error(errno));
        }
        let held = Kernel.open(above.map(|above| &above.0), name)?;
        self.held.set(self.held.get() + 1);
        self.opened.set(self.opened.get() + 1);
        Ok(Count(held, &self.held))
    }

    fn status(&self, held: &Count<'a>) -> std::io::Result<Status> {
        self.statuses.set(self.statuses.get() + 1);
        let found = Kernel.status(&held.0)?;
        if Some(found) == self.fail_status {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        Ok(found)
    }

    fn mount(&self, held: &Count<'a>) -> std::io::Result<Option<u64>> {
        if self
            .fail_mount
            .is_some_and(|failed| Kernel.status(&held.0).ok() == Some(failed))
        {
            return Err(std::io::Error::from_raw_os_error(libc::EPERM));
        }
        if self.fixed_mount.is_some() {
            return Ok(self.scripted_mount(Kernel.status(&held.0)));
        }
        Kernel.mount(&held.0)
    }

    fn procfs(&self, entry: &Count<'a>) -> std::io::Result<bool> {
        Kernel.procfs(&entry.0)
    }

    fn target(&self, link: &Count<'a>) -> std::io::Result<std::path::PathBuf> {
        if self
            .fail_target
            .is_some_and(|failed| Kernel.status(&link.0).ok() == Some(failed))
        {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        Kernel.target(&link.0)
    }

    /// The open by name is no entry of the walk, so `named` alone counts it.
    fn mount_at(&self, path: &std::path::Path) -> std::io::Result<Option<u64>> {
        self.named.set(self.named.get() + 1);
        if self.fixed_mount.is_some() {
            let found = std::fs::symlink_metadata(path).map(|found| Status::of(&found));
            return Ok(self.scripted_mount(found));
        }
        Kernel.mount_at(path)
    }
}

fn read(file: impl Fn(&str, u64) -> Option<(Vec<u8>, u32)>, user: u32) -> Mapping {
    super::reading(file, user).mapping
}

/// `apart` selects a mapping that treats every ID as mapped and classifies `maker` as foreign to
/// each other user.
pub(crate) fn apart(maker: u32) -> Mapping {
    if maker == 0 {
        Mapping::Unverified
    } else {
        Mapping::Whole
    }
}

/// A directory another user than the real user and root owns is refused whatever its mode, the sticky
/// bit included; a directory the real user or root owns is refused with a group or other write bit and no
/// sticky bit, and passes with the sticky bit or with neither write bit. A directory above it is judged
/// by those bits alone.
#[test]
fn a_scratch_parent_is_judged_by_its_owner_and_then_its_write_and_sticky_bits() {
    let user = 1000;
    for (owner, mode, expected) in [
        (1000, 0o040_700, None),
        (1000, 0o040_755, None),
        (1000, 0o040_750, None),
        (1000, 0o041_777, None),
        (1000, 0o041_770, None),
        (1000, 0o040_777, Some(Exposure::Writable)),
        (1000, 0o040_770, Some(Exposure::Writable)),
        (1000, 0o040_702, Some(Exposure::Writable)),
        (0, 0o041_777, None),
        (0, 0o040_755, None),
        (0, 0o040_777, Some(Exposure::Writable)),
        (0, 0o040_775, Some(Exposure::Writable)),
        (1001, 0o040_700, Some(Exposure::Owned(1001))),
        (1001, 0o040_755, Some(Exposure::Owned(1001))),
        (1001, 0o041_777, Some(Exposure::Owned(1001))),
        (1001, 0o040_777, Some(Exposure::Owned(1001))),
        (65_534, 0o041_777, Some(Exposure::Owned(65_534))),
    ] {
        assert_eq!(
            exposed(owner, mode, user, Mapping::Whole),
            expected,
            "{owner} {mode:o}"
        );
    }
    assert_eq!(
        exposed(1000, 0o040_700, 0, Mapping::Whole),
        Some(Exposure::Owned(1000))
    );
    assert_eq!(exposed(0, 0o041_777, 0, Mapping::Whole), None);
    for (owner, mapping) in [
        (0, Mapping::Indistinct { overflow: Some(0) }),
        (
            1000,
            Mapping::Indistinct {
                overflow: Some(1000),
            },
        ),
        (1000, Mapping::Indistinct { overflow: None }),
        (0, Mapping::Indistinct { overflow: None }),
        (
            65_534,
            Mapping::Partial {
                overflow: 65_534,
                root: Root::Overflow,
            },
        ),
    ] {
        assert_eq!(
            exposed(owner, 0o040_700, user, mapping),
            Some(Exposure::Owned(owner)),
            "{mapping:?}"
        );
    }
    assert_eq!(
        exposed(
            1000,
            0o040_700,
            user,
            Mapping::Indistinct { overflow: Some(0) }
        ),
        None
    );
    for (mode, expected) in [
        (0o040_755, false),
        (0o040_555, false),
        (0o041_777, false),
        (0o041_775, false),
        (0o040_777, true),
        (0o040_775, true),
        (0o040_757, true),
    ] {
        assert_eq!(writable(mode), expected, "{mode:o}");
    }
}

/// A link is refused by its owner and its directory's mode together: one that another user than the
/// real user and root owns, in a directory whose group or every user can write. The user's own link
/// and root's pass there, and a link in a directory that only its owner can write passes whoever owns
/// it: root's link beside a root-owned name, as `/tmp` is on macOS, and the same link where root reads
/// as another id, as in a user namespace that maps the real user alone.
#[test]
fn a_link_is_judged_by_its_owner_where_others_can_write_its_directory() {
    let user = 1000;
    for (shape, owner, holder, expected) in [
        (
            "another user's link in a sticky shared directory",
            1001,
            0o041_777,
            true,
        ),
        ("the user's own link there", 1000, 0o041_777, false),
        ("root's link there", 0, 0o041_777, false),
        (
            "another user's link where the group alone can write",
            1001,
            0o041_770,
            true,
        ),
        (
            "root's link in a directory nobody else can write",
            0,
            0o040_755,
            false,
        ),
        (
            "that link where root reads as another id",
            65_534,
            0o040_755,
            false,
        ),
        (
            "another user's link in that user's own directory",
            1001,
            0o040_700,
            false,
        ),
        (
            "root read as another id in a sticky shared directory",
            65_534,
            0o041_777,
            true,
        ),
    ] {
        assert_eq!(
            planted(owner, holder, user, Mapping::Whole),
            expected,
            "{shape}"
        );
    }
    assert!(
        planted(1000, 0o041_777, 0, Mapping::Whole),
        "root trusts no other user's link"
    );
    assert!(!planted(0, 0o041_777, 0, Mapping::Whole));
    for (owner, overflow) in [(0, Some(0)), (1000, Some(1000)), (1000, None), (0, None)] {
        let mapping = Mapping::Indistinct { overflow };
        assert!(planted(owner, 0o041_777, user, mapping), "{mapping:?}");
        assert!(!planted(owner, 0o040_755, user, mapping), "{mapping:?}");
    }
}

/// The walk reads the path's own name and each name on the way, through each link's target: read for a
/// user other than the one who made them, the test's own links are another user's. With the maker's id
/// as the unmapped overflow id, the maker's directories read as root's do in a user namespace that
/// maps the reader alone. A link in a sticky
/// directory that others can write is returned as the path's last name, as a name on the way, after
/// `..`, and behind a link that stands in a private directory.
/// Off Linux the walk reads no mount id, so the maker's own links end at the refusal of the directory
/// they lead to, which stands directly below the sticky one.
/// Read for another user with no unmapped id, every path is refused at the first directory
/// below the layout's root.
#[test]
fn the_walk_returns_the_first_entry_another_user_owns_in_a_shared_directory() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("foreign-link");
    let (shared, closed) = (scratch.0.join("shared"), scratch.0.join("closed"));
    for (directory, mode) in [(&shared, 0o1777), (&closed, 0o700)] {
        std::fs::create_dir(directory).expect("the directory is made");
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    std::fs::create_dir_all(shared.join("private/inner")).expect("the directories are made");
    for made in ["private", "private/inner"] {
        std::fs::set_permissions(shared.join(made), std::fs::Permissions::from_mode(0o755))
            .expect("the mode is set");
    }
    symlink("private", shared.join("own")).expect("the link is made");
    symlink("own", shared.join("chain")).expect("the link is made");
    symlink(shared.join("private"), closed.join("direct")).expect("the link is made");
    symlink(shared.join("own"), closed.join("through")).expect("the link is made");
    symlink("loop", closed.join("loop")).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let other = me + 1;
    let root = Mapping::Partial {
        overflow: me,
        root: Root::Overflow,
    };
    let linked = |path: std::path::PathBuf| Walk::Foreign(path, Exposure::Linked);
    let private = || Walk::Foreign(shared.join("private"), Exposure::Planted);
    let owned = || Walk::Foreign(shared.join("private"), Exposure::Owned(me));
    let absent = |path: std::path::PathBuf| Walk::Missing(path, Gap::Absent);
    let looped = |path: std::path::PathBuf| Walk::Missing(path, Gap::Looped);
    let rows = [
        (shared.join("own"), linked(shared.join("own")), "private"),
        (
            shared.join("own/inner"),
            linked(shared.join("own")),
            "private/inner",
        ),
        (
            shared.join("chain"),
            linked(shared.join("chain")),
            "private",
        ),
        (shared.join("private/../own"), private(), "private"),
        (
            closed.join("../shared/own"),
            linked(shared.join("own")),
            "private",
        ),
        (
            closed.join("through/inner"),
            linked(shared.join("own")),
            "private/inner",
        ),
        (closed.join("direct/inner"), private(), "private/inner"),
        (closed.join("direct"), owned(), "private"),
        (shared.join("private/inner"), private(), "private/inner"),
        (shared.join("private"), owned(), "private"),
        (
            shared.join("../closed/loop"),
            looped(closed.join("loop")),
            "",
        ),
        (closed.join("absent"), absent(closed.join("absent")), ""),
        (
            shared.join("absent/inner"),
            absent(shared.join("absent")),
            "",
        ),
        (closed.join("loop/inner"), looped(closed.join("loop")), ""),
    ];
    for (path, expected, named) in rows {
        let own = if named.is_empty() {
            expected.clone()
        } else {
            beneath_sticky(&shared.join("private"), reached(&shared.join(named)))
        };
        assert_eq!(
            foreign_entry(Some(&scratch.0), &path, me, Mapping::Whole, mounts),
            Ok(own),
            "{}",
            path.display()
        );
        assert_eq!(
            foreign_entry(Some(&scratch.0), &path, other, root, mounts),
            Ok(expected),
            "{}",
            path.display()
        );
        let first = if path.starts_with(&shared) {
            &shared
        } else {
            &closed
        };
        assert_eq!(
            foreign_entry(Some(&scratch.0), &path, other, apart(me), mounts),
            Ok(Walk::Foreign(first.clone(), Exposure::Planted)),
            "{}",
            path.display()
        );
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    assert_eq!(
        foreign_entry(
            Some(&scratch.0),
            &shared.join("own/inner"),
            other,
            root,
            mounts
        ),
        Ok(reached(&shared.join("private/inner")))
    );
}

pub(crate) fn host_mapping(user: u32) -> Mapping {
    use std::os::unix::fs::MetadataExt;

    let top = std::fs::symlink_metadata("/")
        .expect("the root's status reads")
        .uid();
    if [0, user].contains(&top) {
        Mapping::Whole
    } else {
        Mapping::Partial {
            overflow: top,
            root: Root::Overflow,
        }
    }
}

pub(crate) fn usr_is_plain() -> bool {
    use std::os::unix::fs::MetadataExt;

    std::fs::symlink_metadata("/usr")
        .is_ok_and(|found| found.is_dir() && found.uid() == 0 && found.mode() & 0o022 == 0)
}

pub(crate) fn reached(directory: &std::path::Path) -> Walk {
    use std::os::unix::fs::MetadataExt;

    let found = std::fs::symlink_metadata(directory).expect("the directory's status reads");
    assert!(found.is_dir(), "{}", directory.display());
    Walk::Reached {
        device: found.dev(),
        inode: found.ino(),
        owner: found.uid(),
        mode: found.mode(),
    }
}

/// `beneath_sticky` is the walk's answer for a path through `level`, a directory on the mount of the
/// sticky directory above it that others can write: `walk` on Linux, and the refusal of `level`
/// elsewhere, where the walk reads no mount id.
pub(crate) fn beneath_sticky(level: &std::path::Path, walk: Walk) -> Walk {
    if cfg!(target_os = "linux") {
        walk
    } else {
        Walk::Foreign(level.to_path_buf(), Exposure::Crossed)
    }
}

pub(crate) fn mount_line(id: u64, options: &str) -> String {
    format!("{id} 1 0:1 / / {options} shared:1 - none none rw,idmapped\n")
}

pub(crate) fn listing(path: &std::path::Path) -> String {
    listings(&[path])
}

pub(crate) fn listings(paths: &[&std::path::Path]) -> String {
    let mut ids = Vec::new();
    for entry in paths.iter().flat_map(|path| path.ancestors()) {
        if let Some(id) = mount_of(entry).filter(|id| !ids.contains(id)) {
            ids.push(id);
        }
    }
    ids.iter()
        .map(|id| mount_line(*id, "rw,relatime"))
        .collect()
}

pub(crate) fn fuse_listing(path: &std::path::Path, id: u64, maker: &str) -> String {
    let ordinary = listing(path);
    let line = format!("{id} 1 0:1 / / rw,relatime - fuse.liar liar rw{maker}\n");
    let listed = ordinary.replace(&mount_line(id, "rw,relatime"), &line);
    assert_ne!(listed, ordinary);
    listed
}

#[cfg(target_os = "linux")]
fn on_procfs(path: &str) -> Option<(String, u32)> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    let file = std::fs::File::open(path).ok()?;
    let mut found = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `found` is writable for one `statfs`, and `file` is open across the call.
    let read = unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) };
    // SAFETY: a `fstatfs` that returned 0 wrote the whole `statfs`.
    if read != 0 || i128::from(unsafe { found.assume_init() }.f_type) != 0x9fa0 {
        return None;
    }
    let owner = file.metadata().ok()?.uid();
    std::io::read_to_string(file).ok().map(|text| (text, owner))
}

#[cfg(not(target_os = "linux"))]
fn on_procfs(_: &str) -> Option<(String, u32)> {
    None
}

fn raw(path: &std::path::Path, limit: u64) -> Option<(Vec<u8>, u32)> {
    match crate::ownership::open_regular(path) {
        Ok(crate::ownership::Opened::File(file)) => super::content(file, limit),
        _ => None,
    }
}

fn text(read: Option<(Vec<u8>, u32)>) -> Option<(String, u32)> {
    let (bytes, owner) = read?;
    Some((String::from_utf8(bytes).ok()?, owner))
}

fn plain(path: &std::path::Path, limit: u64) -> Option<(String, u32)> {
    text(raw(path, limit))
}

#[test]
fn letters_pass_over_each_byte_at_or_above_222_and_draw_across_reads() {
    let mut first = vec![222, 255, 221, 0, 1, 2, 3, 4, 5, 6];
    first.resize(32, 222);
    assert_eq!(&letters(&mut Cursor::new(first)).unwrap(), b"_abcdefg");
    let mut split = vec![222; 29];
    split.extend([0, 1, 2]);
    split.extend([3, 4, 5, 6, 7]);
    split.resize(64, 255);
    assert_eq!(&letters(&mut Cursor::new(split)).unwrap(), b"abcdefgh");
    let mut short = vec![255; 32];
    short.extend([0; 8]);
    assert!(letters(&mut Cursor::new(short)).is_err());
}

#[test]
fn off_linux_each_linux_only_row_is_skipped_with_its_line() {
    for row in ORDER {
        assert_eq!(unrunnable(row.check, true), None, "{:?}", row.check);
        let skipped = unrunnable(row.check, false);
        assert_eq!(
            skipped.is_some(),
            row.check != Check::Contract,
            "{:?}",
            row.check
        );
    }
    let line = unrunnable(Check::Judges, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the chaos judges' cases run on Linux alone, so this host runs none of them"
    );
    let line = unrunnable(Check::Admit, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the admission runs on Linux alone, so this host does not run it; run the announced admission command at the same tip on Linux, keeping its base argument"
    );
    let line = unrunnable(Check::HostStop, false).expect("the row is skipped off Linux");
    assert!(line.contains("run on Linux alone"), "{line}");
    assert!(line.contains("the workspace job runs them"), "{line}");
    let line = unrunnable(Check::Gameday, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the game-day judge's cases run on Linux alone, so this host runs none of them; the workspace job \
         runs them with every case of the crate once its workflow is enabled, and no CI job runs them \
         until then"
    );
    let line = unrunnable(Check::Suite, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the suite tool's cases run on Linux alone, so this host runs none of them"
    );
    let line = unrunnable(Check::TlaCheck, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the hook runs the TLC runner library's cases on Linux alone, so this host runs none of them"
    );
    let line = unrunnable(Check::CellStarts, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the hook runs the cell start scan's cases on Linux alone, so this host runs none of them"
    );
    let line = unrunnable(Check::Reconcile, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the Verus reconciliation runs on Linux alone, so this host does not run it"
    );
    let line = unrunnable(Check::Replay, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the chaos receipt replay runs on Linux alone, so this host does not run it"
    );
    let line = unrunnable(Check::Links, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the links check runs on Linux alone, so this host does not run it"
    );
    let line = unrunnable(Check::LinksSelfTest, false).expect("the row is skipped off Linux");
    assert_eq!(
        line,
        "the links check's cases run on Linux alone, so this host runs none of them; the workspace \
         job runs them with every case of the crate once its workflow is enabled, and no CI job runs \
         them until then"
    );
}

/// The row of the TLC runner library's cases alone carries a sentence for its failure.
#[test]
fn the_tlc_library_s_row_alone_carries_advice_for_its_failure() {
    for row in ORDER {
        assert_eq!(
            advice(row.check).is_some(),
            row.check == Check::TlaCheck,
            "{:?}",
            row.check
        );
    }
    let line = advice(Check::TlaCheck).expect("the row carries advice");
    assert_eq!(
        line,
        "check the TLC registry, model inputs and recorded answers against the runner and judge"
    );
}

/// The texts of the two files in the initial user namespace, in one that maps the pushing user alone,
/// and in one whose second range covers the overflow id.
const OVERFLOW: &str = "65534\n";
const FULL: &str = "         0          0 4294967295\n";
const ALONE: &str = "      1000       1000          1\n";
const RANGES: &str = "         0       1000          1\n         1     100000      65536\n";
const ROOTED: &str = "0 0 1\n1000 1000 1\n";

#[test]
fn the_reading_names_the_overflow_id_and_whether_root_reads_as_it() {
    let user = 1000;
    let partial = |overflow: u32, root: Root| Mapping::Partial { overflow, root };
    let indistinct = |overflow: u32| Mapping::Indistinct {
        overflow: Some(overflow),
    };
    for (shape, overflow, map, owner, expected) in [
        ("the initial namespace", OVERFLOW, FULL, 0, Mapping::Whole),
        (
            "the pushing user alone",
            OVERFLOW,
            ALONE,
            65_534,
            partial(65_534, Root::Overflow),
        ),
        (
            "the pushing user alone, the file's owner reading 0",
            OVERFLOW,
            ALONE,
            0,
            partial(65_534, Root::Zero),
        ),
        (
            "root and the user, the file's owner reading 0",
            OVERFLOW,
            ROOTED,
            0,
            partial(65_534, Root::Zero),
        ),
        (
            "a range that ends below the id, the file's owner reading 0",
            OVERFLOW,
            "0 0 65534\n",
            0,
            partial(65_534, Root::Zero),
        ),
        (
            "a second range that covers the id",
            OVERFLOW,
            RANGES,
            65_534,
            partial(65_534, Root::Other),
        ),
        (
            "a range that ends at the id",
            OVERFLOW,
            "0 0 65535\n",
            65_534,
            partial(65_534, Root::Other),
        ),
        (
            "a range that starts at the id",
            OVERFLOW,
            "65534 100 1\n1000 1000 1\n",
            65_534,
            partial(65_534, Root::Other),
        ),
        (
            "a range that starts above the id",
            OVERFLOW,
            "65535 100 1\n1000 1000 1\n",
            65_534,
            partial(65_534, Root::Overflow),
        ),
        (
            "another overflow id",
            "4242\n",
            ALONE,
            4242,
            partial(4242, Root::Overflow),
        ),
        (
            "an overflow id of 0, the user alone",
            "0\n",
            ALONE,
            0,
            indistinct(0),
        ),
        (
            "an overflow id of 0, root and the user",
            "0\n",
            ROOTED,
            0,
            indistinct(0),
        ),
        (
            "an overflow id equal to the user's, the user alone",
            "1000\n",
            ALONE,
            65_534,
            indistinct(1000),
        ),
        (
            "an overflow id equal to the user's, root and the user",
            "1000\n",
            ROOTED,
            0,
            indistinct(1000),
        ),
        (
            "a map with no line",
            OVERFLOW,
            "",
            65_534,
            indistinct(65_534),
        ),
        (
            "a map that leaves the user out",
            OVERFLOW,
            "0 0 1\n",
            0,
            indistinct(65_534),
        ),
        (
            "the overflow id one past a range's end, the file's owner reading as it",
            OVERFLOW,
            "1000 1000 64534\n",
            65_534,
            partial(65_534, Root::Overflow),
        ),
        (
            "that range one id longer",
            OVERFLOW,
            "1000 1000 64535\n",
            65_534,
            partial(65_534, Root::Other),
        ),
        (
            "the user's id one past a range's end",
            OVERFLOW,
            "0 0 1000\n",
            0,
            indistinct(65_534),
        ),
        (
            "that range one id longer",
            OVERFLOW,
            "0 0 1001\n",
            0,
            partial(65_534, Root::Zero),
        ),
        (
            "root and the user, the file's owner reading as the overflow id",
            OVERFLOW,
            ROOTED,
            65_534,
            partial(65_534, Root::Overflow),
        ),
        (
            "the full map, the file's owner reading another id than 0",
            OVERFLOW,
            FULL,
            65_534,
            partial(65_534, Root::Other),
        ),
        (
            "a map that gives id 0 to another account, the file's owner reading as the overflow id",
            OVERFLOW,
            "0 4242 1\n1000 1000 1\n",
            65_534,
            partial(65_534, Root::Overflow),
        ),
        (
            "a map one id short of every id",
            OVERFLOW,
            "0 0 4294967294\n",
            0,
            partial(65_534, Root::Zero),
        ),
        (
            "an overflow id of 0 with the full map",
            "0\n",
            FULL,
            0,
            indistinct(0),
        ),
        (
            "an overflow id equal to the user's with the full map",
            "1000\n",
            FULL,
            0,
            indistinct(1000),
        ),
        (
            "an overflow id of 0 and a map of another form",
            "0\n",
            "x\n",
            0,
            indistinct(0),
        ),
        (
            "an overflow id equal to the user's and a map of another form",
            "1000\n",
            "1000 1000 0\n",
            0,
            indistinct(1000),
        ),
        (
            "two ranges that cover every id",
            OVERFLOW,
            "0 0 1000\n1000 1000 4294966295\n",
            0,
            Mapping::Covering,
        ),
        (
            "four ranges that cover every id and exchange two",
            OVERFLOW,
            EXCHANGED,
            0,
            Mapping::Covering,
        ),
    ] {
        assert_eq!(
            mapping(overflow, Some(map), owner, user),
            expected,
            "{shape}"
        );
    }
    let unread = Mapping::Indistinct { overflow: None };
    for (shape, overflow, map, expected) in [
        ("no overflow id and no map line", "", "", unread),
        (
            "no overflow id and a map without the user",
            "",
            "0 0 1\n",
            unread,
        ),
        ("an overflow id of another form", "x\n", "0 0 1\n", unread),
        ("no overflow id and a map with the user", "", ALONE, unread),
        ("no overflow id and the full map", "", FULL, Mapping::Whole),
        (
            "no overflow id and a full map that gives id 0 another id",
            "",
            "0 4242 1\n1 1 4241\n4242 0 1\n4243 4243 4294963052\n",
            unread,
        ),
        (
            "no overflow id and a full map in four lines that gives id 0 itself",
            "",
            "0 0 1\n1 2 1\n2 1 1\n3 3 4294967292\n",
            unread,
        ),
        (
            "no overflow id and a full map of four lines that gives each id itself",
            "",
            "0 0 1\n1 1 4241\n4242 4242 1\n4243 4243 4294963052\n",
            unread,
        ),
        (
            "no overflow id and the one line without its padding",
            "",
            "0 0 4294967295\n",
            Mapping::Whole,
        ),
        (
            "no overflow id and a full map of two lines with the line for id 0 last",
            "",
            "1 1 4294967294\n0 0 1\n",
            unread,
        ),
        (
            "an overflow id and no map of the form",
            OVERFLOW,
            "x\n",
            Mapping::Unread,
        ),
    ] {
        assert_eq!(mapping(overflow, Some(map), 0, user), expected, "{shape}");
    }
}

#[test]
fn a_text_of_another_form_reads_as_no_mapping() {
    for (shape, overflow, map) in [
        ("an overflow id with no line feed", "65534", FULL),
        ("an overflow id of two lines", "65534\n65534\n", FULL),
    ] {
        assert_eq!(
            mapping(overflow, Some(map), 65_534, 1000),
            Mapping::Whole,
            "{shape}"
        );
    }
    for (shape, overflow, map) in [
        ("an overflow id with no line feed", "65534", ALONE),
        ("an empty overflow id", "", ALONE),
        ("an overflow id with a sign", "+65534\n", ALONE),
        ("an overflow id past 32 bits", "4294967296\n", ALONE),
        ("an overflow id above the largest id", "4294967295\n", ALONE),
        ("an overflow id of two lines", "65534\n65534\n", ALONE),
        ("an overflow id behind a space", " 65534\n", ALONE),
        ("an overflow id with a leading zero", "065534\n", ALONE),
        ("an overflow id of two zeros", "00\n", ALONE),
    ] {
        assert_eq!(
            mapping(overflow, Some(map), 65_534, 1000),
            Mapping::Indistinct { overflow: None },
            "{shape}"
        );
    }
    for (shape, overflow, map) in [
        ("a line of two numbers", OVERFLOW, "1000 1000\n"),
        ("a line of four numbers", OVERFLOW, "1000 1000 1 1\n"),
        ("a line with a letter", OVERFLOW, "1000 1000 x\n"),
        ("a line with a sign", OVERFLOW, "1000 1000 +1\n"),
        ("a first id with a leading zero", OVERFLOW, "01000 1000 1\n"),
        ("a length with a leading zero", OVERFLOW, "1000 1000 01\n"),
        ("a line with a tab", OVERFLOW, "1000\t1000 1\n"),
        ("a line with a carriage return", OVERFLOW, "1000 1000 1\r\n"),
        ("an empty line", OVERFLOW, "1000 1000 1\n\n"),
        ("a range of length 0", OVERFLOW, "1000 1000 0\n"),
        ("a last line with no line feed", OVERFLOW, "1000 1000 1"),
        (
            "two ranges that overlap inside the namespace",
            OVERFLOW,
            "1000 1000 2\n1001 2000 1\n",
        ),
        (
            "two ranges that overlap outside the namespace",
            OVERFLOW,
            "1000 1000 2\n2000 1001 1\n",
        ),
        ("one range twice", OVERFLOW, "1000 1000 1\n1000 1000 1\n"),
        (
            "a range that wraps past the largest id",
            OVERFLOW,
            "1 0 4294967295\n",
        ),
        (
            "a range that wraps outside the namespace",
            OVERFLOW,
            "1000 4294967294 2\n",
        ),
        (
            "a first id above the largest id",
            OVERFLOW,
            "4294967295 0 1\n1000 1000 1\n",
        ),
        ("a number past 32 bits", OVERFLOW, "1000 4294967296 1\n"),
    ] {
        assert_eq!(
            mapping(overflow, Some(map), 65_534, 1000),
            Mapping::Unread,
            "{shape}"
        );
    }
}

/// A directory on the way passes for its owner where the pushing user or root owns it. Another owner
/// is refused in a directory of any mode. The one exception is the unmapped overflow id in a
/// directory that its group and other users cannot write: root's directory as a user namespace that
/// maps the pushing user alone reads it.
#[test]
fn a_directory_on_the_way_is_refused_for_an_owner_that_is_neither_the_user_nor_root() {
    use std::os::unix::fs::PermissionsExt;

    let user = 1000;
    for (shape, owner, holder, map, file, expected) in [
        (
            "row 1: another user's directory in a sticky directory everyone can write",
            1001,
            0o041_777,
            FULL,
            0,
            true,
        ),
        (
            "row 2: root's directory read as the unmapped overflow id, in a directory no other \
             account can write",
            65_534,
            0o040_555,
            ALONE,
            65_534,
            false,
        ),
        (
            "row 3: a directory of another account that is no root, in a directory only root can \
             write",
            1001,
            0o040_755,
            FULL,
            0,
            true,
        ),
        (
            "row 4: the pushing user's own directory in a sticky directory everyone can write",
            1000,
            0o041_777,
            FULL,
            0,
            false,
        ),
        (
            "row 5: the account whose id equals the overflow id, with the initial namespace's map",
            65_534,
            0o040_755,
            FULL,
            0,
            true,
        ),
        (
            "row 6: that owner where a range of the map covers the overflow id",
            65_534,
            0o040_755,
            RANGES,
            65_534,
            true,
        ),
        (
            "the unmapped overflow id in a sticky directory everyone can write",
            65_534,
            0o041_777,
            ALONE,
            65_534,
            true,
        ),
        (
            "the unmapped overflow id in a sticky directory its group can write",
            65_534,
            0o041_770,
            ALONE,
            65_534,
            true,
        ),
        (
            "another account beside the unmapped overflow id",
            1001,
            0o040_755,
            ALONE,
            65_534,
            true,
        ),
        ("root's directory", 0, 0o041_777, FULL, 0, false),
        (
            "the overflow id where the map holds root and the user and the file's owner reads 0",
            65_534,
            0o040_755,
            ROOTED,
            0,
            true,
        ),
        (
            "root's directory under that map",
            0,
            0o040_755,
            ROOTED,
            0,
            false,
        ),
        (
            "the overflow id where the map is 0 0 65534 and the file's owner reads 0",
            65_534,
            0o040_755,
            "0 0 65534\n",
            0,
            true,
        ),
        (
            "the overflow id where the user alone is mapped and the file's owner reads 0",
            65_534,
            0o040_755,
            ALONE,
            0,
            true,
        ),
        (
            "an owner of 0 in a sticky directory where the map gives id 0 to another account",
            0,
            0o041_777,
            "0 4242 1\n1000 1000 1\n",
            65_534,
            true,
        ),
        (
            "that owner in a directory no other account can write",
            0,
            0o040_755,
            "0 4242 1\n1000 1000 1\n",
            65_534,
            true,
        ),
        (
            "the overflow id above it, by the exception",
            65_534,
            0o040_755,
            "0 4242 1\n1000 1000 1\n",
            65_534,
            false,
        ),
        (
            "an owner of 0 under the full map where the file's owner reads another id",
            0,
            0o040_755,
            FULL,
            65_534,
            true,
        ),
        (
            "a root directory of another account",
            1001,
            0,
            FULL,
            0,
            true,
        ),
        (
            "a root directory that reads as the unmapped overflow id",
            65_534,
            0,
            ALONE,
            65_534,
            false,
        ),
        (
            "a root directory that reads as the overflow id where root is mapped",
            65_534,
            0,
            ROOTED,
            0,
            true,
        ),
    ] {
        assert_eq!(
            barred(
                owner,
                holder,
                user,
                mapping(OVERFLOW, Some(map), file, user)
            ),
            expected,
            "{shape}"
        );
    }
    let remapped = mapping(OVERFLOW, Some("0 4242 1\n1000 1000 1\n"), 65_534, user);
    let initial = mapping(OVERFLOW, Some(FULL), 0, user);
    assert!(planted(0, 0o041_777, user, remapped), "a link of id 0");
    assert!(!planted(0, 0o041_777, user, initial), "root's link");
    assert_eq!(
        exposed(0, 0o040_700, user, remapped),
        Some(Exposure::Owned(0))
    );
    assert_eq!(exposed(0, 0o040_700, user, initial), None);
    assert_eq!(exposed(1000, 0o040_700, user, remapped), None);
    assert!(
        !barred(0, 0o040_755, 0, remapped),
        "the pusher's own id 0 passes"
    );
    let other = mapping("4242\n", Some(ALONE), 4242, user);
    assert!(
        barred(65_534, 0o040_755, user, other),
        "the exception follows the file's id"
    );
    assert!(!barred(4242, 0o040_755, user, other));
    assert!(
        barred(65_534, 0o040_755, user, Mapping::Unread),
        "a file that cannot be read leaves no exception"
    );
    assert!(
        barred(1000, 0o040_755, 0, Mapping::Whole),
        "root trusts no other user"
    );
    for (owner, overflow) in [(0, Some(0)), (1000, Some(1000)), (1000, None), (0, None)] {
        let mapping = Mapping::Indistinct { overflow };
        assert!(barred(owner, 0o040_755, user, mapping), "{mapping:?}");
        assert!(barred(owner, 0, user, mapping), "{mapping:?}");
    }

    let scratch = crate::paths::tests::Scratch::new("foreign-entry");
    let layout = &scratch.0;
    for (directory, mode) in [
        ("shared", 0o1777),
        ("shared/made", 0o755),
        ("shared/made/parent", 0o700),
        ("closed", 0o755),
        ("closed/tmp", 0o1777),
        ("closed/tmp/parent", 0o700),
        ("home", 0o755),
        ("home/account", 0o755),
        ("home/account/scratch", 0o700),
        ("home/account/scratch/parent", 0o700),
    ] {
        let path = layout.join(directory);
        std::fs::create_dir(&path).expect("the directory is made");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    std::fs::write(layout.join("home/file"), "").expect("the file is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(layout);
    let mounts = Some(mounts.as_bytes());
    let other = me + 1;
    let partial = |root: Root| Mapping::Partial { overflow: me, root };
    let refused = |directory: &str| Walk::Foreign(layout.join(directory), Exposure::Planted);
    let missing = |entry: &str, gap: Gap| Walk::Missing(layout.join(entry), gap);
    for (shape, parent, reader, mapping, expected) in [
        (
            "another user's directory in a sticky directory",
            "shared/made/parent",
            other,
            partial(Root::Overflow),
            refused("shared/made"),
        ),
        (
            "the unmapped id's directories to an absent name",
            "closed/tmp/absent",
            other,
            partial(Root::Overflow),
            missing("closed/tmp/absent", Gap::Absent),
        ),
        (
            "the unmapped id's directories in directories no one else can write",
            "home/account/scratch/parent",
            other,
            partial(Root::Overflow),
            reached(&layout.join("home/account/scratch/parent")),
        ),
        (
            "those directories where root is no unmapped account",
            "home/account/scratch/parent",
            other,
            partial(Root::Other),
            refused("home"),
        ),
        (
            "another account's directories with no unmapped id",
            "home/account/scratch/parent",
            other,
            apart(me),
            refused("home"),
        ),
        (
            "another account's directory above a sticky one",
            "closed/tmp/absent",
            other,
            apart(me),
            refused("closed"),
        ),
        (
            "the pushing user's own directories",
            "shared/made/parent",
            me,
            Mapping::Whole,
            beneath_sticky(
                &layout.join("shared/made"),
                reached(&layout.join("shared/made/parent")),
            ),
        ),
        (
            "an absent name on the way",
            "home/absent/scratch/parent",
            me,
            Mapping::Whole,
            missing("home/absent", Gap::Absent),
        ),
        (
            "a file as the last entry",
            "home/file",
            me,
            Mapping::Whole,
            missing("home/file", Gap::Other),
        ),
        (
            "a file on the way",
            "home/file/parent",
            me,
            Mapping::Whole,
            missing("home/file", Gap::Other),
        ),
    ] {
        assert_eq!(
            foreign_entry(Some(layout), &layout.join(parent), reader, mapping, mounts),
            Ok(expected),
            "{shape}: {parent}"
        );
    }
}

/// The rows read the host's `/` with its own owner as the overflow id: `/` is refused where root is
/// mapped, passes where root is unmapped, and passes as a trusted prefix.
#[test]
fn the_filesystem_root_is_judged_unless_a_trusted_prefix_holds_it() {
    use std::os::unix::fs::MetadataExt;

    let top = std::path::Path::new("/");
    let found = std::fs::symlink_metadata(top).expect("the root's status reads");
    let me = crate::ownership::real_uid();
    let mounts = listing(top);
    let mounts = Some(mounts.as_bytes());
    let partial = |root: Root| Mapping::Partial {
        overflow: found.uid(),
        root,
    };
    assert_eq!(
        foreign_entry(None, top, me, partial(Root::Other), mounts),
        Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
    );
    let below = top.join("kestrike-absent-below-the-root/scratch");
    assert_eq!(
        foreign_entry(None, &below, me, partial(Root::Other), mounts),
        Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
    );
    assert_eq!(
        foreign_entry(None, top, me, partial(Root::Overflow), mounts),
        Ok(reached(top))
    );
    assert_eq!(
        foreign_entry(Some(top), top, me, partial(Root::Other), mounts),
        Ok(reached(top))
    );
    if found.uid() == 0 && me != 0 {
        let remapped = Mapping::Partial {
            overflow: 65_534,
            root: Root::Overflow,
        };
        assert_eq!(
            foreign_entry(None, &below, me, remapped, mounts),
            Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
        );
        let initial = Mapping::Partial {
            overflow: 65_534,
            root: Root::Zero,
        };
        assert_eq!(
            foreign_entry(None, top, me, initial, mounts),
            Ok(reached(top))
        );
    }
    if ![me, 0].contains(&found.uid()) {
        assert_eq!(
            foreign_entry(None, top, me, Mapping::Whole, mounts),
            Ok(Walk::Foreign(top.to_path_buf(), Exposure::Planted))
        );
    }
}

fn files(
    scratch: &std::path::Path,
    name: &str,
    overflow: Option<&str>,
    map: Option<&str>,
) -> std::path::PathBuf {
    let proc = scratch.join(name);
    for (file, text) in [("sys/kernel/overflowuid", overflow), ("self/uid_map", map)] {
        let path = proc.join(file);
        std::fs::create_dir_all(path.parent().expect("the file has a directory"))
            .expect("the directory is made");
        if let Some(text) = text {
            std::fs::write(&path, text).expect("the file is written");
        }
    }
    proc
}

#[test]
fn the_reader_gives_the_mapping_of_the_two_files_it_is_handed() {
    let scratch = crate::paths::tests::Scratch::new("user-ids");
    let me = crate::ownership::real_uid();
    let mut ids = [1000, 1001, 1002].into_iter().filter(|id| *id != me);
    let (user, free) = (
        ids.next()
            .expect("two of three ids are no id of the runner"),
        ids.next()
            .expect("two of three ids are no id of the runner"),
    );
    let alone = format!("{user} {user} 1\n");
    let (own, other) = (format!("{me}\n"), format!("{free}\n"));
    let read = |name: &str, overflow: Option<&str>, map: Option<&str>| {
        let proc = files(&scratch.0, name, overflow, map);
        read(|file, limit| raw(&proc.join(file), limit), user)
    };
    let partial = |overflow: u32, root: Root| Mapping::Partial { overflow, root };
    let colliding = format!("{user}\n");
    let collided = Mapping::Indistinct {
        overflow: Some(user),
    };
    let other_root = if me == 0 { Root::Zero } else { Root::Other };
    let rooted = if me == 0 {
        Mapping::Indistinct { overflow: Some(0) }
    } else {
        partial(me, Root::Overflow)
    };
    for (name, overflow, map, expected) in [
        ("root", Some(&own), Some(alone.as_str()), rooted),
        (
            "mapped",
            Some(&other),
            Some(&alone),
            partial(free, other_root),
        ),
        (
            "whole",
            Some(&other),
            Some(FULL),
            if me == 0 {
                Mapping::Whole
            } else {
                partial(free, Root::Other)
            },
        ),
        (
            "empty",
            Some(&other),
            Some(""),
            Mapping::Indistinct {
                overflow: Some(free),
            },
        ),
        (
            "no-overflow-empty",
            None,
            Some(""),
            Mapping::Indistinct { overflow: None },
        ),
        (
            "no-overflow-other",
            None,
            Some("0 0 1\n"),
            Mapping::Indistinct { overflow: None },
        ),
        (
            "no-overflow",
            None,
            Some(&alone),
            Mapping::Indistinct { overflow: None },
        ),
        ("no-overflow-whole", None, Some(FULL), Mapping::Whole),
        ("no-map", Some(&other), None, Mapping::Unread),
        ("no-map-colliding", Some(&colliding), None, collided),
        (
            "other-map-colliding",
            Some(&colliding),
            Some("x\n"),
            collided,
        ),
        ("whole-colliding", Some(&colliding), Some(FULL), collided),
        ("neither", None, None, Mapping::Unread),
    ] {
        assert_eq!(
            read(name, overflow.map(String::as_str), map),
            expected,
            "{name}"
        );
    }
}

#[test]
fn the_reader_takes_the_owner_of_the_overflow_file_and_each_file_s_own_limit() {
    let files = |overflow: u32, map: u32| {
        move |name: &str, limit: u64| match (name, limit) {
            ("sys/kernel/overflowuid", 16) => Some((OVERFLOW.as_bytes().to_vec(), overflow)),
            ("self/uid_map", 11_220) => Some((ALONE.as_bytes().to_vec(), map)),
            _ => None,
        }
    };
    let partial = |root: Root| Mapping::Partial {
        overflow: 65_534,
        root,
    };
    assert_eq!(read(files(65_534, 1000), 1000), partial(Root::Overflow));
    assert_eq!(read(files(1000, 65_534), 1000), partial(Root::Other));
    assert_eq!(super::reading(files(65_534, 1000), 1000).root, Some(65_534));
    let overflow_alone = |owner: u32| {
        move |name: &str, _: u64| {
            (name == "sys/kernel/overflowuid").then(|| (OVERFLOW.as_bytes().to_vec(), owner))
        }
    };
    for (root, shape) in [
        (Some(0), "an overflow file whose owner reads as 0"),
        (Some(4242), "an overflow file of another owner"),
    ] {
        let owner = root.expect("the row names an owner");
        let expected = Reading {
            mapping: Mapping::Unread,
            root,
            group: None,
        };
        assert_eq!(
            super::reading(overflow_alone(owner), 1000),
            expected,
            "{shape}"
        );
    }
    let neither = Reading {
        mapping: Mapping::Unread,
        root: None,
        group: None,
    };
    assert_eq!(super::reading(|_, _| None, 1000), neither);
    let invalid = |name: &str, _: u64| (name == "sys/kernel/overflowuid").then(|| (vec![0xff], 0));
    assert_eq!(super::reading(invalid, 1000), neither);
    for text in ["x\n", "", "65534", "065534\n", "4294967295\n"] {
        let other = move |name: &str, _: u64| {
            (name == "sys/kernel/overflowuid").then(|| (text.as_bytes().to_vec(), 0))
        };
        assert_eq!(super::reading(other, 1000), neither, "{text:?}");
    }
    let row = |uid: Option<&'static str>, gid: Option<&'static str>| {
        let file = move |name: &str, limit: u64| {
            let text = match (name, limit) {
                ("sys/kernel/overflowuid", 16) => uid,
                ("sys/kernel/overflowgid", 16) => gid,
                ("self/uid_map", 11_220) => Some(FULL),
                _ => None,
            };
            text.map(|text| (text.as_bytes().to_vec(), 0))
        };
        (
            super::row_reading(file, 1000).group,
            super::reading(file, 1000).group,
        )
    };
    assert_eq!(row(Some(OVERFLOW), Some("4242\n")), (Some(4242), None));
    assert_eq!(row(None, Some("4242\n")), (Some(4242), None));
    for gid in [
        None,
        Some("x\n"),
        Some("4242"),
        Some("04242\n"),
        Some("4294967295\n"),
        Some(""),
    ] {
        assert_eq!(row(Some("4242\n"), gid), (None, None), "{gid:?}");
    }
    assert_eq!(
        super::row_reading(|_, _| None, 1000),
        super::reading(|_, _| None, 1000)
    );
}

#[test]
fn a_map_of_340_lines_and_11220_bytes_is_read_and_one_line_or_one_byte_more_is_not() {
    let scratch = crate::paths::tests::Scratch::new("user-id-bounds");
    let lines = |count: u32, width: usize| {
        (0..count)
            .map(|id| format!("{id:>width$} {id:>width$} {:>width$}\n", 1))
            .collect::<String>()
    };
    let read = |name: &str, map: &str| {
        let path = scratch.0.join(name);
        std::fs::write(&path, map).expect("the map is written");
        let file = |file: &str, limit: u64| match file {
            "self/uid_map" => raw(&path, limit),
            _ => Some((OVERFLOW.as_bytes().to_vec(), 65_534)),
        };
        read(file, 5)
    };
    let partial = Mapping::Partial {
        overflow: 65_534,
        root: Root::Overflow,
    };
    let padded = lines(340, 10);
    assert_eq!(padded.len(), 11_220);
    assert_eq!(read("padded", &padded), partial);
    assert_eq!(read("byte", &format!(" {padded}")), Mapping::Unread);
    let compact = lines(341, 1);
    assert!(compact.len() < 11_220, "{}", compact.len());
    assert_eq!(read("lines", &lines(340, 1)), partial);
    assert_eq!(read("line", &compact), Mapping::Unread);
}

/// The test derives the expected mapping from independent reads of the two host files.
#[test]
fn the_host_s_two_files_read_as_the_mapping_of_their_text_and_owner() {
    let me = crate::ownership::real_uid();
    let overflow = on_procfs("/proc/sys/kernel/overflowuid");
    let map = on_procfs("/proc/self/uid_map");
    let kernel = super::kernel(super::under(super::pinned(std::path::Path::new("/proc"))));
    assert_eq!(text(kernel("sys/kernel/overflowuid", 16)), overflow);
    assert_eq!(text(kernel("self/uid_map", 11_220)), map);
    let (text, owner) = overflow.unwrap_or_default();
    let map = map.map(|(map, _)| map);
    let expected = mapping(&text, map.as_deref(), owner, me);
    let collides = [format!("{me}\n"), "0\n".to_owned()].contains(&text);
    if map.as_deref() == Some(FULL) && owner == 0 && !collides {
        assert_eq!(expected, Mapping::Whole);
    }
    assert!(
        cfg!(target_os = "linux") || expected == Mapping::Unread,
        "{expected:?}"
    );
    assert_eq!(read(kernel, me), expected);
}

#[test]
fn the_two_files_come_from_procfs_through_the_descriptor_the_opener_returns() {
    let scratch = crate::paths::tests::Scratch::new("user-id-opener");
    let me = crate::ownership::real_uid();
    let forged = scratch.0.join("forged");
    std::fs::write(&forged, "65534\n").expect("the file is written");
    let asked = std::cell::RefCell::new(Vec::new());
    let handing = |file: &std::path::Path| {
        let file = file.to_path_buf();
        let asked = &asked;
        super::kernel(move |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            std::fs::File::open(&file).ok()
        })
    };
    let names = ["sys/kernel/overflowuid", "self/uid_map", "self/mountinfo"];
    for name in names {
        assert_eq!(handing(&forged)(name, 11_220), None, "{name}");
    }
    assert_eq!(asked.take(), names);
    assert_eq!(plain(&forged, 16), Some(("65534\n".to_owned(), me)));
    let stable = "/proc/self/comm";
    let held = on_procfs(stable);
    let mounted = super::pinned(std::path::Path::new("/proc")).is_some();
    assert_eq!(held.is_some(), mounted);
    assert!(mounted || !cfg!(target_os = "linux"));
    for name in names {
        let read = handing(std::path::Path::new(stable))(name, 11_220);
        assert_eq!(text(read), held, "{name}");
    }
    assert_eq!(asked.take(), names);
    let directory = std::fs::File::open(&scratch.0).expect("the directory opens");
    assert_eq!(super::content(directory, 16), None);
    let device = std::fs::File::open("/dev/null").expect("the device opens");
    assert_eq!(super::content(device, 16), None);
}

#[cfg(target_os = "linux")]
#[test]
fn a_root_is_pinned_only_as_the_root_directory_of_a_procfs_and_not_through_a_link() {
    let scratch = crate::paths::tests::Scratch::new("procfs-root");
    let link = scratch.0.join("proc");
    std::os::unix::fs::symlink("/proc", &link).expect("the link is made");
    let own = std::fs::read_link("/proc/self").expect("the link reads");
    let task = std::path::Path::new("/proc").join(&own).join("task");
    for other in [
        scratch.0.as_path(),
        link.as_path(),
        "/proc/sys".as_ref(),
        "/sys".as_ref(),
        task.as_path(),
    ] {
        assert!(super::pinned(other).is_none(), "{}", other.display());
    }
    let proc = std::path::Path::new("/proc");
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;

        let top = super::pinned(proc).expect("the root is pinned");
        let status = |file: &std::fs::File| {
            // SAFETY: `F_GETFL` reads the status flags of a descriptor that is open for the borrow.
            unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) }
        };
        let path = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open("/proc")
            .expect("the directory opens");
        assert_eq!(status(&path) & libc::O_PATH, libc::O_PATH);
        assert!(status(&top) >= 0, "{}", status(&top));
        assert_eq!(status(&top) & libc::O_PATH, 0);
        let own = super::link_at(&top, "self").expect("the link reads");
        let named = std::fs::read_link("/proc/self").expect("the link reads");
        assert_eq!(named.to_str(), Some(own.as_str()));
    }
    let names = ["sys/kernel/overflowuid", "self/uid_map", "self/mountinfo"];
    let read = |top: Option<std::fs::File>| {
        let opener = super::under(top);
        names.map(|name| opener(name).is_some())
    };
    let overflow = on_procfs("/proc/sys/kernel/overflowuid").is_some();
    assert_eq!(read(super::pinned(proc)), [overflow, true, true]);
    assert_eq!(read(None), [false; 3]);
    let directory = std::fs::File::open(&task).expect("the task directory opens");
    assert_eq!(read(Some(directory)), [false; 3]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_link_s_text_is_read_in_the_directory_handed_in_and_only_below_32_bytes() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let scratch = crate::paths::tests::Scratch::new("procfs-self");
    let at = |name: &str| scratch.0.join(name);
    symlink("1234", at("self")).expect("the link is made");
    symlink("1".repeat(31), at("long")).expect("the link is made");
    symlink("1".repeat(32), at("longer")).expect("the link is made");
    symlink(std::ffi::OsStr::from_bytes(b"12\xff"), at("bytes")).expect("the link is made");
    std::fs::write(at("file"), "1234").expect("the file is written");
    let top = std::fs::File::open(&scratch.0).expect("the directory opens");
    let read = |name: &str| super::link_at(&top, name);
    assert_eq!(read("self").as_deref(), Some("1234"));
    assert_eq!(read("long"), Some("1".repeat(31)));
    for name in ["longer", "bytes", "file", "absent"] {
        assert_eq!(read(name), None, "{name}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn each_name_below_the_root_is_opened_with_no_link_followed() {
    use std::os::unix::fs::symlink;

    let scratch = crate::paths::tests::Scratch::new("procfs-names");
    let at = |name: &str| scratch.0.join(name);
    for directory in ["sys/kernel", "1234", "elsewhere"] {
        std::fs::create_dir_all(at(directory)).expect("the directory is made");
    }
    for file in [
        "sys/kernel/overflowuid",
        "1234/uid_map",
        "elsewhere/overflowuid",
        "elsewhere/uid_map",
    ] {
        std::fs::write(at(file), "65534\n").expect("the file is written");
    }
    symlink("1234", at("self")).expect("the link is made");
    symlink("overflowuid", at("sys/kernel/linked")).expect("the link is made");
    symlink(at("elsewhere/overflowuid"), at("sys/kernel/absolute")).expect("the link is made");
    symlink("elsewhere", at("through")).expect("the link is made");
    let fifo = std::ffi::CString::new(at("sys/kernel/fifo").as_os_str().as_encoded_bytes())
        .expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let top = std::fs::File::open(&scratch.0).expect("the directory opens");
    let me = crate::ownership::real_uid();
    let regular = |file: &std::fs::File| file.metadata().is_ok_and(|found| found.is_file());
    let read = |name: &str, own: Option<&str>| {
        super::below(&top, name, own, regular).and_then(|file| super::content(file, 16))
    };
    let text = Some((b"65534\n".to_vec(), me));
    assert_eq!(read("sys/kernel/overflowuid", None), text);
    assert_eq!(read("elsewhere/overflowuid", None), text);
    assert_eq!(read("self/uid_map", Some("1234")), text);
    for (name, own) in [
        ("sys/kernel/linked", None),
        ("sys/kernel/absolute", None),
        ("sys/kernel/fifo", None),
        ("through/overflowuid", None),
        ("self/uid_map", None),
        ("self/uid_map", Some("self")),
        ("self/uid_map", Some("4321")),
        ("self/uid_map", Some("elsewhere")),
        ("sys/kernel/absent", None),
        ("sys/kernel", None),
    ] {
        assert_eq!(read(name, own), None, "{name} {own:?}");
    }
    let opener = super::under(std::fs::File::open(&scratch.0).ok());
    for name in [
        "sys/kernel/overflowuid",
        "self/uid_map",
        "elsewhere/overflowuid",
    ] {
        assert!(opener(name).is_none(), "{name}");
    }
    let paths = std::cell::RefCell::new(Vec::new());
    let probed = |name: &str, kept: bool| {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;

        paths.borrow_mut().clear();
        let opened = super::below(&top, name, None, |file: &std::fs::File| {
            // SAFETY: `F_GETFL` reads the status flags of a descriptor that is open for the borrow.
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
            assert!(flags >= 0, "{}", std::io::Error::last_os_error());
            let unread = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(at("sys/kernel/fifo"))
                .is_err_and(|error| error.raw_os_error() == Some(libc::ENXIO));
            paths.borrow_mut().push((flags & libc::O_PATH != 0, unread));
            kept && regular(file)
        });
        (opened.is_some(), paths.borrow().clone())
    };
    assert_eq!(probed("sys/kernel/fifo", true), (false, vec![(true, true)]));
    assert_eq!(
        probed("sys/kernel/overflowuid", true),
        (true, vec![(true, true), (false, true)])
    );
    assert_eq!(
        probed("sys/kernel/overflowuid", false),
        (false, vec![(true, true)])
    );
    let links = std::cell::RefCell::new(Vec::new());
    let path_alone = |file: &std::fs::File| {
        use std::os::fd::AsRawFd;

        let link = file
            .metadata()
            .expect("the status of the opened entry reads")
            .is_symlink();
        links.borrow_mut().push(link);
        // SAFETY: `F_GETFL` reads the status flags of a descriptor that is open for the borrow.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0, "{}", std::io::Error::last_os_error());
        flags & libc::O_PATH != 0
    };
    for (name, asked) in [
        ("sys/kernel/overflowuid", vec![false, false]),
        ("sys/kernel/linked", vec![true]),
    ] {
        links.borrow_mut().clear();
        assert!(
            super::below(&top, name, None, path_alone).is_none(),
            "{name}"
        );
        assert_eq!(
            *links.borrow(),
            asked,
            "{name}: each open's descriptor, and whether it names a link itself"
        );
    }
}

#[test]
fn a_file_is_read_only_as_a_regular_file_within_its_limit() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let scratch = crate::paths::tests::Scratch::new("user-id-file");
    let me = crate::ownership::real_uid();
    let at = |name: &str| scratch.0.join(name);
    for (name, bytes, limit, expected) in [
        ("short", b"65534\n".to_vec(), 16, true),
        ("empty", Vec::new(), 16, true),
        ("full", vec![b'1'; 16], 16, true),
        ("long", vec![b'1'; 17], 16, false),
        ("map", vec![b' '; 11_220], 11_220, true),
        ("long-map", vec![b' '; 11_221], 11_220, false),
        ("bytes", b"65534\xff\n".to_vec(), 16, true),
    ] {
        std::fs::write(at(name), &bytes).expect("the file is written");
        assert_eq!(
            raw(&at(name), limit),
            expected.then_some((bytes, me)),
            "{name}"
        );
    }
    assert_eq!(plain(&at("bytes"), 16), None);
    symlink("short", at("link")).expect("the link is made");
    assert_eq!(plain(&at("link"), 16), Some(("65534\n".to_owned(), me)));
    std::fs::create_dir(at("directory")).expect("the directory is made");
    let fifo =
        std::ffi::CString::new(at("fifo").as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for name in ["directory", "fifo", "absent"] {
        assert_eq!(plain(&at(name), 16), None, "{name}");
    }
}

#[test]
fn the_owner_and_the_text_come_from_the_opened_file_once_its_name_is_gone() {
    let scratch = crate::paths::tests::Scratch::new("user-id-open");
    let me = crate::ownership::real_uid();
    let path = scratch.0.join("file");
    std::fs::write(&path, "65534\n").expect("the file is written");
    let file = std::fs::File::open(&path).expect("the file opens");
    std::fs::remove_file(&path).expect("the name is removed");
    std::fs::create_dir(&path).expect("a directory takes the name");
    assert_eq!(super::content(file, 16), Some((b"65534\n".to_vec(), me)));
}

#[test]
fn files_outside_procfs_grant_no_exception_to_the_account_that_wrote_them() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("user-id-forged");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let user = if me == 1000 { 1001 } else { 1000 };
    let home = scratch.0.join("home");
    std::fs::create_dir(&home).expect("the directory is made");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o755))
        .expect("the mode is set");
    let proc = files(
        &scratch.0,
        "proc",
        Some(&format!("{me}\n")),
        Some(&format!("{user} {user} 1\n")),
    );
    let read = |procfs: bool| {
        if procfs {
            let open = |name: &str| std::fs::File::open(proc.join(name)).ok();
            read(super::kernel(open), user)
        } else {
            read(|file, limit| raw(&proc.join(file), limit), user)
        }
    };
    let walk = |mapping: Mapping| foreign_entry(Some(&scratch.0), &home, user, mapping, mounts);
    assert_eq!(read(true), Mapping::Unread);
    if me == 0 {
        eprintln!(
            "skipped: run as id 0, whose directory passes under every reading, so the walk's \
             two results are not compared"
        );
        return;
    }
    assert_eq!(
        walk(read(true)),
        Ok(Walk::Foreign(home.clone(), Exposure::Owned(me)))
    );
    assert_eq!(
        read(false),
        Mapping::Partial {
            overflow: me,
            root: Root::Overflow,
        }
    );
    assert_eq!(walk(read(false)), Ok(reached(&home)));
}

#[test]
fn a_link_on_procfs_is_refused_and_a_link_elsewhere_to_the_same_directory_passes() {
    use std::os::fd::AsRawFd;

    if !cfg!(target_os = "linux") {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("procfs-link");
    let (private, plain) = (scratch.0.join("private"), scratch.0.join("plain"));
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(
        &private,
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
    )
    .expect("the mode is set");
    std::os::unix::fs::symlink(&private, &plain).expect("the link is made");
    let open = std::fs::File::open(&private).expect("the directory opens");
    let own = std::fs::read_link("/proc/self").expect("the link reads");
    let held = std::path::Path::new("/proc").join(own).join("fd");
    let through = held.join(open.as_raw_fd().to_string());
    let own = std::path::Path::new("/proc/self/fd").join(open.as_raw_fd().to_string());
    for link in [&through, &own] {
        let named = std::fs::read_link(link).expect("the link reads");
        assert_eq!(named, private, "{}", link.display());
    }
    let me = crate::ownership::real_uid();
    let mounts = listings(&[&scratch.0, &through]);
    let walk = |trusted: &std::path::Path, path: &std::path::Path| {
        foreign_entry(
            Some(trusted),
            path,
            me,
            Mapping::Whole,
            Some(mounts.as_bytes()),
        )
    };
    for path in [&private, &plain] {
        assert_eq!(walk(&scratch.0, path), Ok(reached(&private)));
    }
    for (path, link) in [(&through, through.as_path()), (&own, "/proc/self".as_ref())] {
        assert_eq!(
            walk(&held, path),
            Ok(Walk::Foreign(link.to_path_buf(), Exposure::Procfs)),
            "{}",
            path.display()
        );
    }
    let known = |holder: &std::path::Path, link: &std::path::Path| {
        link_filesystems(holder, link).map(|read| read.map_err(|error| error.kind()))
    };
    assert_eq!(known(&held, &through), [Ok(true), Ok(true)]);
    assert_eq!(known(&scratch.0, &plain), [Ok(false), Ok(false)]);
    let task = held.parent().expect("the directory has a parent");
    let root = task.join("root");
    assert_eq!(
        walk(task, &root.join("usr")),
        Ok(Walk::Foreign(root, Exposure::Procfs))
    );
    let leading = scratch.0.join("leading");
    std::os::unix::fs::symlink(&through, &leading).expect("the link is made");
    let mounts = listings(&[&scratch.0, &through]);
    let host = host_mapping(me);
    let led = foreign_entry(
        Some(&scratch.0),
        &leading,
        me,
        host,
        Some(mounts.as_bytes()),
    );
    assert_eq!(led, Ok(Walk::Foreign(through, Exposure::Procfs)));
}

#[test]
fn the_mount_id_is_of_the_held_entry_itself() {
    let scratch = crate::paths::tests::Scratch::new("mount-id");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink("/proc", &link).expect("the link is made");
    let id = mount_of;
    assert_eq!(status_of(&link).kind, super::Kind::Link);
    if cfg!(target_os = "linux") {
        let mut name = std::mem::MaybeUninit::<libc::utsname>::zeroed();
        // SAFETY: `name` is writable for one `utsname`.
        assert_eq!(unsafe { libc::uname(name.as_mut_ptr()) }, 0);
        // SAFETY: the zeroed bytes are a valid `utsname`, which `uname` has filled.
        let release = unsafe { name.assume_init() }.release;
        let release = release.map(|byte| byte.to_ne_bytes()[0]);
        let release = std::ffi::CStr::from_bytes_until_nul(&release).expect("the release ends");
        let release = release.to_str().expect("the release is UTF-8");
        let mut parts = release.split(['.', '-']).map(str::parse::<u32>);
        let (major, minor) = (parts.next(), parts.next());
        let (Some(Ok(major)), Some(Ok(minor))) = (major, minor) else {
            panic!("{release}");
        };
        if (major, minor) >= (5, 8) {
            assert!(id(&scratch.0).is_some(), "{release}");
        }
    }
    let Some(own) = id(&scratch.0) else {
        assert_eq!(id(&link), None);
        return;
    };
    assert_eq!(id(&link), Some(own));
    let proc = std::path::Path::new("/proc");
    if on_procfs("/proc/self/mountinfo").is_some() {
        assert_ne!(id(proc), Some(own));
    }
    if let Some((mounts, _)) = on_procfs("/proc/self/mountinfo") {
        assert_ne!(
            remapped(Some(mounts.as_bytes()), own, 1000, Mapping::Whole),
            Some(Exposure::Unlisted)
        );
    }
}

#[test]
fn a_mount_is_ordinary_only_where_the_listing_holds_its_one_line_without_the_option() {
    let lines = [
        mount_line(21, "rw,relatime"),
        mount_line(22, "rw,idmapped"),
        mount_line(230, "idmapped"),
        mount_line(24, "rw,idmappedx,xidmapped"),
        "25 1 0:1 / /\n".to_owned(),
        "026 1 0:1 / / rw - none none rw\n".to_owned(),
        mount_line(27, "rw"),
        mount_line(27, "rw"),
        "28 1 0:1 / / rw,relatime\n".to_owned(),
        "29 1 0:1 / / rw,relatime shared:1 - none none\n".to_owned(),
        "31 1 0:1 / / rw,relatime - none none rw\n".to_owned(),
        "32 1 0:1 / / rw,relatime shared:1 -\n".to_owned(),
        "33 1 0:1 / / rw,relatime - \n".to_owned(),
        "34 1 0:1 / / rw,relatime - cifs //host/sh\nare rw,vers=3.0\n".to_owned(),
        "35 1 0:1 / / rw,idmapped - cifs \n//host/share rw\n".to_owned(),
        "36 1 0:1 / / rw - cifs //host/a\n37 1 0:1 / / rw - x y z\n".to_owned(),
        "38 1 0:1 / / rw - cifs //host/a\n21 1 0:1 / / rw - x y z\n".to_owned(),
    ];
    let text = lines.concat();
    for (id, expected) in [
        (24, None),
        (31, None),
        (29, None),
        (34, None),
        (36, None),
        (37, None),
        (38, None),
        (35, Some(Exposure::Mapped)),
        (21, Some(Exposure::Unlisted)),
        (32, Some(Exposure::Unlisted)),
        (33, Some(Exposure::Unlisted)),
        (28, Some(Exposure::Unlisted)),
        (22, Some(Exposure::Mapped)),
        (230, Some(Exposure::Mapped)),
        (23, Some(Exposure::Unlisted)),
        (2, Some(Exposure::Unlisted)),
        (25, Some(Exposure::Unlisted)),
        (26, Some(Exposure::Unlisted)),
        (27, Some(Exposure::Unlisted)),
    ] {
        assert_eq!(
            remapped(Some(text.as_bytes()), id, 1000, Mapping::Whole),
            expected,
            "{id}"
        );
    }
    assert_eq!(
        remapped(None, 21, 1000, Mapping::Whole),
        Some(Exposure::Unlisted)
    );
    let cut = text
        .strip_suffix('\n')
        .expect("the text ends with a line feed");
    assert_eq!(
        remapped(Some(cut.as_bytes()), 24, 1000, Mapping::Whole),
        Some(Exposure::Unlisted)
    );
    assert_eq!(
        remapped(Some(lines[0].as_bytes()), 21, 1000, Mapping::Whole),
        None
    );
    let named = |options: &str| {
        let mut bytes = b"40 1 0:1 / /mnt/\xff rw - tmpfs none rw\n".to_vec();
        bytes.extend(mount_line(21, options).bytes());
        bytes
    };
    assert_eq!(
        remapped(Some(&named("rw,relatime")), 21, 1000, Mapping::Whole),
        None
    );
    assert_eq!(
        remapped(Some(&named("rw,idmapped")), 21, 1000, Mapping::Whole),
        Some(Exposure::Mapped)
    );
    assert_eq!(remapped(Some(&named("rw")), 40, 1000, Mapping::Whole), None);
}

const EXCHANGED: &str = "0 0 1000\n1000 1001 1\n1001 1000 1\n1002 1002 4294966293\n";

#[test]
fn a_fuse_mount_s_maker_is_compared_only_under_the_one_line_of_the_initial_map() {
    let line = |maker: u32| {
        format!(
            "31 44 0:58 / /tmp/mnt rw,nosuid,nodev,relatime - fuse.liar liar \
             rw,user_id={maker},group_id=1000,allow_other\n"
        )
    };
    let judged = |map: &str, owner: u32, maker: u32| {
        let read = mapping(OVERFLOW, Some(map), owner, 1000);
        remapped(Some(line(maker).as_bytes()), 31, 1000, read)
    };
    for (shape, map, owner) in [
        ("two ids exchanged", EXCHANGED, 0),
        (
            "each id itself in two lines",
            "0 0 1000\n1000 1000 4294966295\n",
            0,
        ),
        (
            "two ranges that give id 0 another id",
            "0 1000 4294966295\n4294966295 0 1000\n",
            4_294_966_295,
        ),
    ] {
        for maker in [1000, 0] {
            assert_eq!(
                judged(map, owner, maker),
                Some(Exposure::Unplaced { mount: 31 }),
                "{shape}, {maker}"
            );
        }
    }
    assert_eq!(judged(FULL, 0, 1000), None);
    assert_eq!(judged(FULL, 0, 0), None);
    assert_eq!(
        judged(FULL, 0, 1001),
        Some(Exposure::Served {
            mount: 31,
            maker: Some(1001)
        })
    );
}

#[test]
fn a_map_that_covers_every_id_in_other_lines_judges_owners_as_the_one_line_does() {
    let read = mapping(OVERFLOW, Some(EXCHANGED), 0, 1000);
    assert_eq!(read, Mapping::Covering);
    for owner in [0, 1000, 1001, 65_534] {
        for (mode, holder) in [(0o040_700, 0o040_755), (0o040_777, 0o041_777)] {
            assert_eq!(
                exposed(owner, mode, 1000, read),
                exposed(owner, mode, 1000, Mapping::Whole),
                "{owner} {mode:o}"
            );
            assert_eq!(
                planted(owner, holder, 1000, read),
                planted(owner, holder, 1000, Mapping::Whole),
                "{owner} {holder:o}"
            );
            assert_eq!(
                barred(owner, holder, 1000, read),
                barred(owner, holder, 1000, Mapping::Whole),
                "{owner} {holder:o}"
            );
        }
    }
    assert_eq!(
        exposed(1001, 0o040_700, 1000, read),
        Some(Exposure::Owned(1001))
    );
    assert_eq!(exposed(0, 0o040_755, 1000, read), None);
}

#[test]
fn a_fuse_mount_is_taken_only_where_the_pusher_or_root_made_it() {
    let line = |id: u64, kind: &str, rest: &str| {
        format!("{id} 44 0:58 / /tmp/mnt rw,nosuid,nodev,relatime - {kind} liar {rest}\n")
    };
    let text = [
        line(31, "fuse.liar", "rw,user_id=1000,group_id=1002,allow_other"),
        line(32, "fuse.liar", "rw,user_id=0,group_id=0,allow_other"),
        line(33, "fuse.liar", "rw,user_id=1002,group_id=1000,allow_other"),
        line(34, "fuse", "rw,group_id=1000,allow_other"),
        line(35, "fuseblk", "rw,user_id=1002,group_id=1000"),
        line(36, "fuse.liar", "rw,user_id=1000,user_id=1002"),
        line(37, "fuse.liar", "rw,user_id=01000,xuser_id=1000"),
        line(38, "fuse.liar", "rw,user_id=1000,idmapped"),
        "39 44 0:58 / /tmp/mnt rw,relatime - fuse.liar liar\n".to_owned(),
        "40 44 0:58 / /tmp/mnt rw,idmapped - fuse.liar liar rw,user_id=1002\n".to_owned(),
        line(41, "tmpfs", "rw,user_id=1002"),
        line(42, "xfuse", "rw,user_id=1002"),
        line(43, "fusectl", "rw"),
        line(44, "fuseblk.ntfs", "rw,user_id=1002"),
        line(45, "fuse.fuse-overlayfs", "rw,user_id=0"),
        line(46, "fusex", "rw,user_id=1002"),
        "47 44 0:58 / /tmp/mnt  - tmpfs none rw\n".to_owned(),
        "48 44 0:58 / /tmp/mnt rw - tmpfs none rw\n".to_owned(),
    ]
    .concat();
    let served = |mount: u64, maker: Option<u32>| Some(Exposure::Served { mount, maker });
    for (id, expected) in [
        (31, None),
        (32, None),
        (33, served(33, Some(1002))),
        (34, served(34, None)),
        (35, served(35, Some(1002))),
        (36, served(36, None)),
        (37, served(37, None)),
        (38, None),
        (39, served(39, None)),
        (40, Some(Exposure::Mapped)),
        (41, None),
        (42, None),
        (43, None),
        (44, served(44, Some(1002))),
        (45, None),
        (46, None),
        (47, Some(Exposure::Unlisted)),
        (48, None),
    ] {
        assert_eq!(
            remapped(Some(text.as_bytes()), id, 1000, Mapping::Whole),
            expected,
            "{id}"
        );
    }
    let alone = Mapping::Partial {
        overflow: 65_534,
        root: Root::Overflow,
    };
    for mapping in [
        alone,
        Mapping::Unread,
        Mapping::Unverified,
        Mapping::Covering,
    ] {
        let hidden = matches!(mapping, Mapping::Unread | Mapping::Unverified);
        for id in [31, 32, 33, 34, 45] {
            assert_eq!(
                remapped(Some(text.as_bytes()), id, 1000, mapping),
                Some(if hidden {
                    Exposure::Unmapped { mount: id }
                } else {
                    Exposure::Unplaced { mount: id }
                }),
                "{id} {mapping:?}"
            );
        }
        assert_eq!(
            remapped(Some(text.as_bytes()), 40, 1000, mapping),
            Some(Exposure::Mapped)
        );
        for id in [41, 43] {
            assert_eq!(remapped(Some(text.as_bytes()), id, 1000, mapping), None);
        }
    }
    assert_eq!(
        remapped(Some(text.as_bytes()), 33, 1002, Mapping::Whole),
        None
    );
    assert_eq!(
        remapped(Some(text.as_bytes()), 31, 0, Mapping::Whole),
        served(31, Some(1000))
    );
    assert_eq!(remapped(Some(text.as_bytes()), 32, 0, Mapping::Whole), None);
    let line = |exposure| {
        let refused = Unusable::Exposed {
            parent: "/tmp/mnt/work".into(),
            at: "/tmp/mnt".into(),
            exposure,
        };
        refused.line().expect("the refusal has a line")
    };
    let reason = "the server of a FUSE mount chooses the owners it reports, so the tool takes one \
                  only where you or root made it; set TMPDIR to a directory on another file system";
    assert_eq!(
        line(Exposure::Served {
            mount: 231,
            maker: Some(1002)
        }),
        (
            format!(
                "pre-push: the scratch directory /tmp/mnt/work is reached through /tmp/mnt, \
                 which stands on the FUSE mount 231 of /proc/self/mountinfo, which the user id \
                 1002 made; {reason}"
            ),
            2
        )
    );
    let own = Unusable::Exposed {
        parent: "/tmp/mnt".into(),
        at: "/tmp/mnt".into(),
        exposure: Exposure::Served {
            mount: 231,
            maker: None,
        },
    };
    assert_eq!(
        own.line().expect("the refusal has a line"),
        (
            format!(
                "pre-push: the scratch directory /tmp/mnt stands on the FUSE mount 231 of \
                 /proc/self/mountinfo, whose line there names no user id that made it; {reason}"
            ),
            2
        )
    );
    let unplaced = "stands on the FUSE mount 231 of /proc/self/mountinfo; the listing gives the id \
                    of the mount's maker in the user namespace of the mount, and outside the \
                    initial user namespace the tool cannot tell which account that id names";
    assert_eq!(
        line(Exposure::Unplaced { mount: 231 }),
        (
            format!(
                "pre-push: the scratch directory /tmp/mnt/work is reached through /tmp/mnt, \
                 which {unplaced}; set TMPDIR to a directory on another file system, or push \
                 from the host's initial user namespace"
            ),
            2
        )
    );
    let unmapped = "stands on the FUSE mount 231 of /proc/self/mountinfo; the listing gives the id \
                    of the mount's maker in the user namespace of the mount, and the tool cannot \
                    read /proc/self/uid_map as a map of user ids, so it cannot tell which account \
                    that id names";
    let shown = "push with a view of /proc that shows /proc/self/uid_map";
    assert_eq!(
        line(Exposure::Unmapped { mount: 231 }),
        (
            format!(
                "pre-push: the scratch directory /tmp/mnt/work is reached through /tmp/mnt, \
                 which {unmapped}; set TMPDIR to a directory on another file system, or {shown}"
            ),
            2
        )
    );
    let hidden = Unusable::Exposed {
        parent: "/tmp/mnt/work".into(),
        at: "/".into(),
        exposure: Exposure::Unmapped { mount: 231 },
    };
    let (hidden, _) = hidden.line().expect("the refusal has a line");
    assert_eq!(
        hidden,
        format!(
            "pre-push: the scratch directory /tmp/mnt/work is reached through /, which \
             {unmapped}; every path passes through /, so {shown}, or from a host whose root \
             directory stands on another file system"
        )
    );
    assert!(
        !hidden.contains("initial user namespace"),
        "a pusher whose map is unread may stand in the initial user namespace: {hidden}"
    );
    let top = "every path passes through /, so push outside this container, or from a host whose \
               root directory stands on another file system";
    let made = [
        (Some(1002), "which the user id 1002 made"),
        (None, "whose line there names no user id that made it"),
    ];
    for (maker, named) in made {
        let root = Unusable::Exposed {
            parent: "/tmp/mnt/work".into(),
            at: "/".into(),
            exposure: Exposure::Served { mount: 231, maker },
        };
        assert_eq!(
            root.line().expect("the refusal has a line"),
            (
                format!(
                    "pre-push: the scratch directory /tmp/mnt/work is reached through /, which \
                     stands on the FUSE mount 231 of /proc/self/mountinfo, {named}; the server \
                     of a FUSE mount chooses the owners it reports, so the tool takes one only \
                     where you or root made it; {top}"
                ),
                2
            )
        );
    }
    let root = Unusable::Exposed {
        parent: "/tmp/mnt/work".into(),
        at: "/".into(),
        exposure: Exposure::Unplaced { mount: 231 },
    };
    assert_eq!(
        root.line().expect("the refusal has a line"),
        (
            format!(
                "pre-push: the scratch directory /tmp/mnt/work is reached through /, which \
                 {unplaced}; {top}"
            ),
            2
        )
    );
}

#[test]
fn a_link_is_refused_where_a_filesystem_is_procfs_or_its_query_fails() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

    use super::linked;
    let failed = || Err(std::io::Error::other("a failed query"));
    for (queries, expected) in [
        ([Ok(false), Ok(false)], None),
        ([Ok(true), Ok(false)], Some(Exposure::Procfs)),
        ([Ok(false), Ok(true)], Some(Exposure::Procfs)),
        ([failed(), Ok(true)], Some(Exposure::Procfs)),
        ([failed(), Ok(false)], Some(Exposure::Unprobed)),
        ([Ok(false), failed()], Some(Exposure::Unprobed)),
        ([failed(), failed()], Some(Exposure::Unprobed)),
    ] {
        assert_eq!(linked(&queries), expected, "{queries:?}");
    }
    if !cfg!(target_os = "linux") {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("link-filesystem");
    let (holder, target) = (scratch.0.join("holder"), scratch.0.join("target"));
    for directory in [&holder, &target] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    symlink(&target, holder.join("link")).expect("the link is made");
    let known = |holder: &std::path::Path, link: &std::path::Path| {
        link_filesystems(holder, link).map(|read| read.map_err(|error| error.kind()))
    };
    assert_eq!(known(&holder, &holder.join("link")), [Ok(false), Ok(false)]);
    let absent = known(&holder, &holder.join("absent"));
    assert_eq!(absent, [Ok(false), Err(std::io::ErrorKind::NotFound)]);
    let proc = std::path::Path::new("/proc");
    let mounted = super::pinned(proc).is_some();
    assert!(mounted || !cfg!(target_os = "linux"));
    if mounted {
        assert_eq!(known(proc, &proc.join("self")), [Ok(true), Ok(true)]);
        assert_eq!(known(&holder, &proc.join("self")), [Ok(false), Ok(true)]);
        assert_eq!(known(proc, &holder.join("link")), [Ok(true), Ok(false)]);
    }
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let walk = || {
        let path = holder.join("link");
        foreign_entry(
            Some(&scratch.0),
            &path,
            me,
            Mapping::Whole,
            Some(mounts.as_bytes()),
        )
    };
    std::fs::set_permissions(&holder, std::fs::Permissions::from_mode(0o100))
        .expect("the mode is set");
    let searched = walk();
    std::fs::set_permissions(&holder, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is restored");
    assert_eq!(searched, Ok(reached(&target)));
}

#[test]
fn the_walk_refuses_the_first_entry_whose_mount_the_listing_marks_or_lacks() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("mapped-mount");
    let (private, link) = (scratch.0.join("private"), scratch.0.join("link"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&private)
        .expect("the directory is made");
    std::os::unix::fs::symlink("private", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let top = std::path::Path::new("/");
    let walk = |trusted: &std::path::Path, path: &std::path::Path, mounts: Option<&[u8]>| {
        foreign_entry(Some(trusted), path, me, Mapping::Whole, mounts)
    };
    let Some(id) = mount_of(&private) else {
        assert_eq!(walk(&scratch.0, &private, None), Ok(reached(&private)));
        return;
    };
    let ordinary = listing(&scratch.0);
    let mapped = ordinary.replace(
        &mount_line(id, "rw,relatime"),
        &mount_line(id, "rw,relatime,idmapped"),
    );
    let lacking = ordinary.replace(&mount_line(id, "rw,relatime"), "");
    let refused =
        |path: &std::path::Path, exposure| Ok(Walk::Foreign(path.to_path_buf(), exposure));
    for path in [&private, &link] {
        assert_eq!(
            walk(&scratch.0, path, Some(ordinary.as_bytes())),
            Ok(reached(&private))
        );
        assert_eq!(
            walk(&scratch.0, path, Some(mapped.as_bytes())),
            refused(path, Exposure::Mapped)
        );
        for mounts in [Some(lacking.as_bytes()), None] {
            assert_eq!(
                walk(&scratch.0, path, mounts),
                refused(path, Exposure::Unlisted)
            );
        }
    }
    assert_eq!(
        foreign_entry(None, &private, me, Mapping::Whole, None),
        refused(top, Exposure::Unlisted)
    );
}

#[test]
fn the_walk_tests_the_mount_of_a_directory_on_the_way_and_of_a_link_itself() {
    let mounted = super::pinned(std::path::Path::new("/proc")).is_some();
    assert!(mounted || !cfg!(target_os = "linux"));
    if !mounted {
        return;
    }
    let scratch = crate::paths::tests::Scratch::new("mount-on-the-way");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink("/proc", &link).expect("the link is made");
    let (top, proc) = (std::path::Path::new("/"), std::path::Path::new("/proc"));
    let task = proc.join(std::fs::read_link("/proc/self").expect("the link reads"));
    let me = crate::ownership::real_uid();
    let host = host_mapping(me);
    let unnumbered = Stubbed {
        mount: &|_| Some(Ok(None)),
        probe: &|_| None,
        owner: &|found| found.owner,
    };
    for (trusted, path, target) in [(top, &task, task.as_path()), (&scratch.0, &link, proc)] {
        assert_eq!(
            walked(Some(trusted), path, me, host, &unnumbered, || None),
            Ok(reached(target)),
            "{}",
            path.display()
        );
    }
    if mount_of(proc).is_none() {
        eprintln!("skipped: this kernel reports no mount id, so the listing is not consulted");
        return;
    }
    let id = |path: &std::path::Path| {
        mount_of(path).expect("a kernel that reports the mount of procfs reports each entry's")
    };
    let (own, other) = (id(&link), id(proc));
    assert_eq!(own, id(&scratch.0));
    assert_ne!(own, other);
    let ordinary = listings(&[&scratch.0, &task]);
    let marking = |id: u64| {
        ordinary.replace(
            &mount_line(id, "rw,relatime"),
            &mount_line(id, "rw,relatime,idmapped"),
        )
    };
    let lacking = ordinary.replace(&mount_line(other, "rw,relatime"), "");
    let walk = |trusted: &std::path::Path, path: &std::path::Path, mounts: &str| {
        foreign_entry(Some(trusted), path, me, host, Some(mounts.as_bytes()))
    };
    let refused =
        |path: &std::path::Path, exposure| Ok(Walk::Foreign(path.to_path_buf(), exposure));
    assert_eq!(walk(top, &task, &ordinary), Ok(reached(&task)));
    assert_eq!(
        walk(top, &task, &marking(other)),
        refused(proc, Exposure::Mapped)
    );
    assert_eq!(
        walk(top, &task, &lacking),
        refused(proc, Exposure::Unlisted)
    );
    assert_eq!(walk(&scratch.0, &link, &ordinary), Ok(reached(proc)));
    assert_eq!(
        walk(&scratch.0, &link, &marking(other)),
        refused(proc, Exposure::Mapped)
    );
    assert_eq!(
        walk(&scratch.0, &link, &marking(own)),
        refused(&link, Exposure::Mapped)
    );
}

#[test]
fn the_listing_must_name_the_mount_of_an_opened_ancestor() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("held-mount");
    let ancestor = scratch.0.join("ancestor");
    let leaf = ancestor.join("leaf");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&leaf)
        .expect("the directories are made");
    let me = crate::ownership::real_uid();
    let entries = Stubbed {
        mount: &|entry| Some(Ok(Some(if holds(entry, &ancestor) { 7 } else { 8 }))),
        probe: &|_| None,
        owner: &|found| found.owner,
    };
    let walk = |line: &str| {
        walked(
            Some(&scratch.0),
            &leaf,
            me,
            Mapping::Whole,
            &entries,
            || Some(format!("{}{line}", mount_line(8, "rw")).into_bytes()),
        )
    };
    assert_eq!(walk(&mount_line(7, "rw")), Ok(reached(&leaf)));
    assert_eq!(
        walk(""),
        Ok(Walk::Foreign(ancestor.clone(), Exposure::Unlisted))
    );
    let maker = if me == 1000 { 1001 } else { 1000 };
    let fuse = format!("7 1 0:1 / / rw - fuse.test none rw,user_id={maker}\n");
    assert_eq!(
        walk(&fuse),
        Ok(Walk::Foreign(
            ancestor,
            Exposure::Served {
                mount: 7,
                maker: Some(maker)
            }
        ))
    );
}

#[test]
fn a_path_follows_40_links_and_stops_at_the_41st() {
    use std::os::unix::fs::symlink;

    let scratch = crate::paths::tests::Scratch::new("link-chain");
    let at = |name: &str| scratch.0.join(name);
    std::fs::create_dir(at("directory")).expect("the directory is made");
    std::fs::set_permissions(
        at("directory"),
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .expect("the mode is set");
    symlink("directory", at("link-1")).expect("the link is made");
    for link in 2..=41 {
        symlink(format!("link-{}", link - 1), at(&format!("link-{link}")))
            .expect("the link is made");
    }
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let walk = |name: &str| foreign_entry(Some(&scratch.0), &at(name), me, Mapping::Whole, mounts);
    assert_eq!(walk("link-40"), Ok(reached(&at("directory"))));
    assert_eq!(
        walk("link-40/absent"),
        Ok(Walk::Missing(at("directory/absent"), Gap::Absent))
    );
    assert_eq!(
        walk("link-41"),
        Ok(Walk::Missing(at("link-1"), Gap::Looped))
    );
}

/// The walk stops at an absent name before it reads a directory the path names behind it; with the
/// name present, the same spelling is refused for the directory others can write.
#[test]
fn a_directory_others_can_write_is_refused_only_where_the_walk_looks_a_name_up_in_it() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let scratch = crate::paths::tests::Scratch::new("writable-holder");
    let at = |name: &str| scratch.0.join(name);
    for (directory, mode) in [("open", 0o777), ("open/leaf", 0o700), ("sticky", 0o1777)] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let only_mine = |directory: &str| {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(at(directory))
            .expect("the directory is made");
    };
    only_mine("sticky/leaf");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let walk = |path: &str| foreign_entry(Some(&scratch.0), &at(path), me, Mapping::Whole, mounts);
    let open = |path: &str| Ok(Walk::Foreign(at(path), Exposure::Writable));
    let by = |level: &str, walk: Walk| Ok(beneath_sticky(&at(level), walk));
    assert_eq!(walk("open"), Ok(reached(&at("open"))));
    assert_eq!(walk("open/leaf"), open("open"));
    assert_eq!(walk("open/absent"), open("open"));
    assert_eq!(walk("open/.."), Ok(reached(&scratch.0)));
    assert_eq!(
        walk("sticky/leaf"),
        by("sticky/leaf", reached(&at("sticky/leaf")))
    );
    assert_eq!(
        walk("absent/../open/leaf"),
        Ok(Walk::Missing(at("absent"), Gap::Absent))
    );
    only_mine("absent");
    assert_eq!(walk("absent/../open/leaf"), open("open"));
    for (directory, mode) in [("open/leaf/deep", 0o700), ("sticky/leaf/open", 0o777)] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    only_mine("sticky/leaf/open/last");
    std::fs::set_permissions(at("sticky/leaf"), std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    std::os::unix::fs::symlink("open/leaf", at("via")).expect("the link is made");
    std::os::unix::fs::symlink(at("sticky/leaf/open"), at("open/leaf/deep/far"))
        .expect("the link is made");
    assert_eq!(walk("open/leaf/deep"), open("open"));
    assert_eq!(walk("via/deep"), open("open"));
    assert_eq!(walk("via"), open("open"));
    let last = || Walk::Foreign(at("sticky/leaf/open"), Exposure::Writable);
    assert_eq!(
        walk("sticky/leaf/open"),
        by("sticky/leaf", reached(&at("sticky/leaf/open")))
    );
    assert_eq!(walk("sticky/leaf/open/last"), by("sticky/leaf", last()));
    std::fs::set_permissions(at("open"), std::fs::Permissions::from_mode(0o1777))
        .expect("the mode is set");
    assert_eq!(
        walk("via/deep"),
        by("open/leaf", reached(&at("open/leaf/deep")))
    );
    assert_eq!(walk("via/deep/far/last"), by("open/leaf", last()));
}

/// A private directory looked up in a sticky directory that its group or others can write is refused
/// where the two read two mount ids, and where the kernel reports none for either or for both. The ids
/// are planted, each listed as an ordinary mount, and no mount is made. A walk that judges each level's
/// own mount and compares no two reaches the directory in each row, and one that compares only where
/// both ids are read reaches it in the rows with `None`. One that refuses only a greater id below, asks
/// for the write bit of others or compares the path's last directory alone reaches it in the row of mode
/// 1770.
#[test]
fn a_directory_on_another_mount_below_a_sticky_directory_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("crossing");
    let sticky = scratch.0.join("sticky");
    let leaf = sticky.join("leaf");
    let deep = leaf.join("deep");
    std::fs::create_dir_all(&deep).expect("the directories are made");
    std::fs::set_permissions(&leaf, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let listed = [1, 7, 8].map(|id| mount_line(id, "rw")).concat();
    for (path, mode, above, level) in [
        (&leaf, 0o1777, Some(7), Some(8)),
        (&deep, 0o1770, Some(8), Some(7)),
        (&leaf, 0o1777, None, Some(7)),
        (&leaf, 0o1777, Some(7), None),
        (&leaf, 0o1777, None, None),
    ] {
        std::fs::set_permissions(&sticky, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
        let entries = Stubbed {
            mount: &|held| {
                Some(Ok(match held {
                    held if holds(held, &sticky) => above,
                    held if holds(held, &leaf) => level,
                    _ => Some(1),
                }))
            },
            probe: &|_| None,
            owner: &|found| found.owner,
        };
        let walk = walked(
            Some(&scratch.0),
            path,
            crate::ownership::real_uid(),
            Mapping::Whole,
            &entries,
            || Some(listed.clone().into_bytes()),
        );
        let refused = Ok(Walk::Foreign(leaf.clone(), Exposure::Crossed));
        assert_eq!(walk, refused, "{above:?} {level:?}");
    }
}

#[test]
fn a_link_is_judged_before_the_directories_its_target_names() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("link-order");
    let at = |name: &str| scratch.0.join(name);
    for (directory, mode) in [
        ("shared", 0o1777),
        ("open", 0o777),
        ("open/leaf", 0o700),
        ("barred", 0o700),
        ("barred/leaf", 0o700),
    ] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    symlink(at("open/leaf"), at("shared/open")).expect("the link is made");
    symlink(at("barred/leaf"), at("shared/barred")).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let root = Mapping::Partial {
        overflow: me,
        root: Root::Overflow,
    };
    let walk = |name: &str, user: u32, mapping: Mapping| {
        foreign_entry(Some(&scratch.0), &at(name), user, mapping, mounts)
    };
    std::fs::set_permissions(at("barred"), std::fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    let results = ["shared/open", "shared/barred"].map(|name| {
        (
            name,
            walk(name, me, Mapping::Whole),
            walk(name, me + 1, root),
        )
    });
    std::fs::set_permissions(at("barred"), std::fs::Permissions::from_mode(0o700))
        .expect("the mode is restored");
    // SAFETY: `geteuid` takes no argument and touches no memory.
    let searches = unsafe { libc::geteuid() } == 0;
    for (name, own, other) in results {
        assert_eq!(
            other,
            Ok(Walk::Foreign(at(name), Exposure::Linked)),
            "{name}"
        );
        match name {
            "shared/open" => {
                assert_eq!(own, Ok(Walk::Foreign(at("open"), Exposure::Writable)));
            }
            _ if searches => eprintln!(
                "skipped: id 0 searches a directory of mode 0000, so the status behind it reads"
            ),
            _ => assert!(matches!(own, Err(Unusable::Fault(_))), "{own:?}"),
        }
    }
}

#[test]
fn a_link_and_its_target_are_each_judged_by_their_own_owner() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("link-owners");
    let (holder, target) = (scratch.0.join("holder"), std::path::Path::new("/usr"));
    std::fs::create_dir(&holder).expect("the directory is made");
    std::fs::set_permissions(&holder, std::fs::Permissions::from_mode(0o1777))
        .expect("the mode is set");
    let link = holder.join("link");
    symlink(target, &link).expect("the link is made");
    if !usr_is_plain() {
        eprintln!(
            "skipped: /usr does not read as a directory of id 0 that only its owner can write"
        );
        return;
    }
    let me = crate::ownership::real_uid();
    let maker = if me == 0 {
        match std::os::unix::fs::lchown(&link, Some(4242), None) {
            Ok(()) => 4242,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EPERM | libc::EINVAL)) => {
                eprintln!("skipped: id 0 cannot give the link to the user id 4242 here: {error}");
                return;
            }
            Err(error) => panic!("the link changes its owner: {error}"),
        }
    } else {
        me
    };
    let owner = |path: &std::path::Path| {
        let found = std::fs::symlink_metadata(path).expect("the status reads");
        found.uid()
    };
    assert_eq!((owner(&link), owner(target)), (maker, 0));
    let mounts = listings(&[&scratch.0, target]);
    let walk = |user: u32, mapping: Mapping| {
        foreign_entry(Some(&holder), &link, user, mapping, Some(mounts.as_bytes()))
    };
    assert_eq!(walk(maker, Mapping::Whole), Ok(reached(target)));
    assert_eq!(
        walk(maker + 1, Mapping::Whole),
        Ok(Walk::Foreign(link.clone(), Exposure::Linked))
    );
    assert_eq!(
        walk(maker, Mapping::Unverified),
        Ok(Walk::Foreign(target.to_path_buf(), Exposure::Owned(0)))
    );
}

#[test]
fn each_refusal_s_line_names_the_directory_and_the_entry_it_is_refused_for() {
    let line = |unusable: Unusable| unusable.line().expect("the refusal has a line");
    let advice = "set TMPDIR to a directory that you own and only you can write";
    let exposed = |at: &str, exposure| Unusable::Exposed {
        parent: "/tmp/build/tmp".into(),
        at: at.into(),
        exposure,
    };
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Planted)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through the directory \
             /tmp/build, which another user owns; set TMPDIR to a directory outside /tmp/build \
             that you own and only you can write"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Linked)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through the link \
             /tmp/build, which another user owns; set TMPDIR to a directory that you own and \
             only you can write, by a path that passes through no such link"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Writable)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through /tmp/build, which \
             is writable by its group or by other users and has no sticky bit; clear those write \
             bits of /tmp/build or give it the sticky bit, or set TMPDIR to a private directory \
             that is not reached through it"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build/tmp", Exposure::Writable)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is writable by its group or by \
                 other users and has no sticky bit; {advice}"
            ),
            2
        )
    );
    let private = "set TMPDIR to a private directory, one that you own and only you can write";
    let crossed = |open: &str| {
        format!(
            "is not shown to stand on the mount of {open}, the sticky directory above it that its \
             group or other users can write, where a mount can cover an entry of another user"
        )
    };
    for (at, named, remedy) in [
        (
            "/tmp/build",
            format!("is reached through /tmp/build, which {}", crossed("/tmp")),
            "set TMPDIR to a directory outside /tmp that you own and only you can write",
        ),
        (
            "/tmp/build/tmp",
            crossed("/tmp/build"),
            "set TMPDIR to a directory outside /tmp/build that you own and only you can write",
        ),
        (
            "/tmp",
            format!("is reached through /tmp, which {}", crossed("/")),
            "every path passes through /, so clear its group and other write bits, or push from a \
             host or a user namespace where only its owner can write /",
        ),
    ] {
        assert_eq!(
            line(exposed(at, Exposure::Crossed)),
            (
                format!("pre-push: the scratch directory /tmp/build/tmp {named}; {remedy}"),
                2
            )
        );
    }
    let owned = |id: u32| {
        format!(
            "reads as owned by the user id {id}, which is neither your id nor one the tool takes \
             for root's; {private}"
        )
    };
    assert_eq!(
        line(exposed("/tmp/build/tmp", Exposure::Owned(65_534))),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp {}",
                owned(65_534)
            ),
            2
        )
    );
    assert_eq!(
        line(exposed("/data/tmp", Exposure::Owned(0))),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through /data/tmp, \
                 which {}",
                owned(0)
            ),
            2
        )
    );
    for (code, named) in [
        (libc::EPERM, "Operation not permitted (os error 1)"),
        (libc::EACCES, "Permission denied (os error 13)"),
    ] {
        assert_eq!(
            line(exposed("/tmp", Exposure::Denied(code))),
            (
                format!(
                    "pre-push: the scratch directory /tmp/build/tmp is refused: the kernel \
                     refused the statx call that reads the mount of /tmp ({named}), as a \
                     system-call filter does and as a file system does that admits another \
                     account alone, so the tool cannot tell whether that mount maps user ids; \
                     push from a sandbox that allows statx, or set TMPDIR to a directory on \
                     another file system"
                ),
                2
            )
        );
        let (top, _) = line(exposed("/", Exposure::Denied(code)));
        assert!(
            top.ends_with(
                "; every path passes through /, so push from a sandbox that allows statx"
            ),
            "{top}"
        );
    }
    let blind = Unusable::Blind {
        parent: "/tmp/build/tmp".into(),
    };
    assert_eq!(
        line(blind),
        (
            "pre-push: the scratch directory /tmp/build/tmp is refused: the tool can read \
             neither /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so it cannot tell \
             whether a directory that reads as owned by 0 is root's; mount procfs at /proc, or \
             push from a sandbox that lets the tool read one of the two files"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Procfs)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through the link \
             /tmp/build, which stands on procfs, where the kernel can follow a link to a place \
             its text does not name; set TMPDIR to the directory's own path"
                .to_owned(),
            2
        )
    );
    assert_eq!(
        line(exposed("/tmp/build", Exposure::Unprobed)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through the link \
             /tmp/build, whose filesystem cannot be read, so the tool cannot tell whether the \
             link stands on procfs; set TMPDIR to the directory's own path"
                .to_owned(),
            2
        )
    );
    let mapped = "stands on an ID-mapped mount, where a directory of another account can read as \
                  yours or root's; set TMPDIR to a private directory reached only through mounts \
                  that are not ID-mapped, or push outside this container if / is one";
    let unlisted = "stands on a mount that /proc/self/mountinfo does not list once, so the tool \
                    cannot tell whether the mount maps user ids; push with a view of /proc whose \
                    mountinfo lists that mount";
    assert_eq!(
        line(exposed("/", Exposure::Unlisted)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through /, which \
                 {unlisted}; inside a chroot, make its directory a mount first (mount --bind DIR \
                 DIR), or push outside it"
            ),
            2
        )
    );
    for (exposure, cause) in [(Exposure::Mapped, mapped), (Exposure::Unlisted, unlisted)] {
        assert_eq!(
            line(exposed("/tmp", exposure)),
            (
                format!(
                    "pre-push: the scratch directory /tmp/build/tmp is reached through /tmp, \
                     which {cause}"
                ),
                2
            )
        );
        assert_eq!(
            line(exposed("/tmp/build/tmp", exposure)),
            (
                format!("pre-push: the scratch directory /tmp/build/tmp {cause}"),
                2
            )
        );
    }
    let top = "every path passes through /, so push outside this container, or from a host or a \
               user namespace whose root directory you or the initial namespace's root owns";
    assert_eq!(
        line(exposed("/", Exposure::Planted)),
        (
            format!(
                "pre-push: the scratch directory /tmp/build/tmp is reached through the directory \
                 /, which another user owns; {top}"
            ),
            2
        )
    );
    let root = |exposure| Unusable::Exposed {
        parent: "/".into(),
        at: "/".into(),
        exposure,
    };
    assert_eq!(
        line(root(Exposure::Planted)),
        (
            format!(
                "pre-push: the scratch directory / is reached through the directory /, which \
                 another user owns; {top}"
            ),
            2
        )
    );
    assert_eq!(
        line(root(Exposure::Owned(4242))),
        (
            format!("pre-push: the scratch directory / {}", owned(4242)),
            2
        )
    );
    assert_eq!(
        line(exposed("/", Exposure::Writable)),
        (
            "pre-push: the scratch directory /tmp/build/tmp is reached through /, which is \
             writable by its group or by other users and has no sticky bit; every path passes \
             through /, so clear its group and other write bits, or push from a host or a user \
             namespace where only its owner can write /"
                .to_owned(),
            2
        )
    );
    let named = |id: u32| {
        format!(
            "kernel.overflowuid is {id}, and an account that a user namespace or a mount leaves \
             unmapped reads as that id, as root or you do; push as an account whose id differs \
             from it, have the administrator set kernel.overflowuid to another value, or push \
             from a host or a user namespace that maps your user id and where the two differ"
        )
    };
    for (overflow, cause) in [
        (Some(0), named(0)),
        (Some(1000), named(1000)),
        (
            None,
            "this user namespace's map of user ids is not the initial namespace's one line, and \
             /proc/sys/kernel/overflowuid cannot be read, so the tool cannot tell which owner \
             root or an unmapped account reads as; push with a view of /proc that shows that \
             file, or outside this sandbox"
                .to_owned(),
        ),
    ] {
        let indistinct = Unusable::Indistinct {
            parent: "/tmp/build/tmp".into(),
            overflow,
        };
        assert_eq!(
            line(indistinct),
            (
                format!("pre-push: the scratch directory /tmp/build/tmp is refused: {cause}"),
                2
            )
        );
    }
    let unmounted = Unusable::Unmounted {
        parent: "/tmp/build/tmp".into(),
        root: "/proc".into(),
    };
    assert_eq!(
        line(unmounted),
        (
            "pre-push: the scratch directory /tmp/build/tmp is refused: /proc stands and is no \
             root directory of a procfs, so the tool cannot read how user ids and mounts are \
             mapped here; mount procfs at /proc"
                .to_owned(),
            2
        )
    );
    for (at, gap, found) in [
        ("/tmp/build", Gap::Absent, "/tmp/build does not exist"),
        (
            "/tmp/build/tmp",
            Gap::Other,
            "/tmp/build/tmp is no directory",
        ),
        (
            "/tmp/link",
            Gap::Looped,
            "the path follows more than 40 links, the last read /tmp/link",
        ),
    ] {
        let missing = Unusable::Missing {
            parent: "/tmp/build/tmp".into(),
            at: at.into(),
            gap,
        };
        assert_eq!(
            line(missing),
            (
                format!(
                    "pre-push-checks: the scratch directory /tmp/build/tmp names no directory: \
                     {found}"
                ),
                1
            )
        );
    }
    for (state, words) in [
        (Taken::Link, "is a link"),
        (Taken::Other, "is no directory"),
        (Taken::Owned, "is owned by another user"),
        (
            Taken::Writable,
            "is writable by its group or by other users",
        ),
    ] {
        let taken = Unusable::Taken {
            at: "/work/target/pre-push.d".into(),
            state,
        };
        assert_eq!(
            line(taken),
            (
                format!(
                    "pre-push: the worktree directory /work/target/pre-push.d {words}; remove \
                     it with no push of this checkout running, and the next push makes it"
                ),
                2
            )
        );
    }
    assert_eq!(Unusable::Cancelled(143).line(), Err(143));
    assert_eq!(
        Unusable::Fault("x: y".to_owned()).line(),
        Ok(("pre-push-checks: x: y".to_owned(), 1))
    );
}

#[test]
fn the_tool_s_directory_is_used_only_as_the_user_s_own_directory_that_no_one_else_can_write() {
    let user = 1000;
    for (link, directory, owner, mode, expected) in [
        (false, true, 1000, 0o040_700, None),
        (false, true, 1000, 0o040_755, None),
        (false, true, 1000, 0o040_770, Some(Taken::Writable)),
        (false, true, 1000, 0o041_777, Some(Taken::Writable)),
        (false, true, 1000, 0o040_702, Some(Taken::Writable)),
        (false, true, 1001, 0o040_700, Some(Taken::Owned)),
        (false, true, 1001, 0o040_770, Some(Taken::Owned)),
        (false, true, 0, 0o040_700, Some(Taken::Owned)),
        (false, false, 1000, 0o100_600, Some(Taken::Other)),
        (false, false, 1001, 0o100_666, Some(Taken::Other)),
        (true, false, 1000, 0o120_777, Some(Taken::Link)),
        (true, true, 1001, 0o120_777, Some(Taken::Link)),
    ] {
        assert_eq!(
            taken(link, directory, owner, mode, user),
            expected,
            "{link} {directory} {owner} {mode:o}"
        );
    }
    assert_eq!(taken(false, true, 0, 0o040_700, 0), None);
}

#[test]
fn a_tip_takes_the_shared_lock_only_for_a_shared_target_row_that_runs_on_this_host() {
    for row in ORDER {
        let cargo = matches!(
            row.check,
            Check::HostStop
                | Check::Gameday
                | Check::Suite
                | Check::LinksSelfTest
                | Check::TlaCheck
                | Check::CellStarts
                | Check::Judges
        );
        assert_eq!(placed(row.check, true), cargo, "{:?}", row.check);
        assert!(!placed(row.check, false), "{:?}", row.check);
    }
}

#[test]
fn a_reading_that_cannot_tell_root_from_an_unmapped_account_refuses_the_row() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::place::Place;
    use super::refusal;

    let scratch = crate::paths::tests::Scratch::new("row-indistinct");
    let top = scratch.0.join("top");
    let tree = top.join("target/pre-push.d/tree");
    let target = top.join("target/tools");
    for (path, mode) in [
        (&top, 0o700),
        (&top.join("target"), 0o755),
        (&target, 0o755),
        (&top.join("target/pre-push.d"), 0o700),
        (&tree, 0o700),
    ] {
        std::fs::create_dir(path).expect("the directory is made");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    std::fs::write(tree.join("Cargo.toml"), "[workspace]\n").expect("the manifest is written");
    let place = Place::read(&top, &tree, &target).expect("the layout resolves");
    let refused = |reading: Reading| match refusal(&place, &tree, &target, reading) {
        Ok(reason) => reason,
        Err(_) => panic!("the layout reads"),
    };
    let read = |mapping| {
        refused(Reading {
            mapping,
            root: Some(0),
            group: None,
        })
    };
    let cannot = "the row cannot tell which owner root or an unmapped account reads as";
    for (overflow, named) in [
        (
            Some(0),
            "kernel.overflowuid is 0, the id root or you read as",
        ),
        (None, "/proc/sys/kernel/overflowuid cannot be read"),
    ] {
        let reason = read(Mapping::Indistinct { overflow }).expect("the reading refuses the row");
        assert!(reason.starts_with(cannot), "{reason}");
        assert!(reason.contains(named), "{reason}");
    }
    for distinct in [
        Mapping::Whole,
        Mapping::Unread,
        Mapping::Partial {
            overflow: 65_534,
            root: Root::Zero,
        },
    ] {
        let reason = read(distinct);
        assert!(
            !reason.is_some_and(|reason| reason.starts_with(cannot)),
            "{distinct:?}"
        );
    }
    let blind = "the row can read neither /proc/self/uid_map nor /proc/sys/kernel/overflowuid, so \
                 it cannot tell whether a directory above the tip's worktree that reads as owned \
                 by 0 is root's; push from a sandbox that lets the tool read one of the two files";
    let unread = |root: Option<u32>| {
        refused(Reading {
            mapping: Mapping::Unread,
            root,
            group: None,
        })
    };
    let expected = cfg!(target_os = "linux").then(|| blind.to_owned());
    assert_eq!(unread(None).filter(|reason| reason == blind), expected);
    let passes = read(Mapping::Whole);
    if let Some(reason) = &passes {
        eprintln!(
            "skipped: the layout's own lineage fails the row here, so the control arms compare \
             the refusal of a read map and no pass: {reason}"
        );
    }
    for (reading, shape) in [
        (unread(Some(0)), "an overflow file whose owner reads as 0"),
        (
            refused(Reading {
                mapping: Mapping::Whole,
                root: None,
                group: None,
            }),
            "a map that is read beside an overflow file that is not",
        ),
    ] {
        assert_eq!(reading, passes, "{shape}");
    }
}

#[test]
fn the_walk_refuses_an_entry_whose_mount_or_link_the_kernel_leaves_unread() {
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    let scratch = crate::paths::tests::Scratch::new("walk-answers");
    let (private, link) = (scratch.0.join("private"), scratch.0.join("link"));
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    std::os::unix::fs::symlink("private", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let listed = listing(&scratch.0);
    let walk = |path: &Path, mounts: Option<&str>, mount: Mount<'_>, probe: Probe<'_>| {
        let entries = Stubbed {
            mount,
            probe,
            owner: &|found| found.owner,
        };
        let listing = || mounts.map(|mounts| mounts.as_bytes().to_vec());
        walked(
            Some(&scratch.0),
            path,
            me,
            Mapping::Whole,
            &entries,
            listing,
        )
    };
    let (real, probes): (Mount<'_>, Probe<'_>) = (&|_| None, &|_| None);
    let top = Path::new("/");
    let refused = |path: &Path, exposure| Ok(Walk::Foreign(path.to_path_buf(), exposure));
    assert_eq!(
        walk(&link, Some(&listed), real, probes),
        Ok(reached(&private))
    );
    for code in [libc::EPERM, libc::EACCES] {
        let denied: Mount<'_> = &|_| Some(Err(io::Error::from_raw_os_error(code)));
        assert_eq!(
            walk(&link, Some(&listed), denied, probes),
            refused(top, Exposure::Denied(code))
        );
        let below: Mount<'_> =
            &|held| holds(held, &private).then(|| Err(io::Error::from_raw_os_error(code)));
        assert_eq!(
            walk(&link, Some(&listed), below, probes),
            refused(&private, Exposure::Denied(code))
        );
    }
    let failed: Mount<'_> = &|_| Some(Err(io::Error::from_raw_os_error(libc::EIO)));
    let fault = walk(&link, Some(&listed), failed, probes);
    let Err(Unusable::Fault(text)) = &fault else {
        panic!("{fault:?}");
    };
    assert!(text.starts_with("/: "), "{text}");
    if mount_of(&private).is_some() {
        assert_eq!(
            walk(&private, None, real, probes),
            refused(&private, Exposure::Unlisted)
        );
    }
    let unnumbered: Mount<'_> = &|held| holds(held, &private).then_some(Ok(None));
    assert_eq!(
        walk(&private, None, unnumbered, probes),
        Ok(reached(&private))
    );
    let unprobed: Probe<'_> =
        &|entry| holds(entry, &link).then(|| Err(io::Error::other("a failed query")));
    assert_eq!(
        walk(&link, Some(&listed), real, unprobed),
        refused(&link, Exposure::Unprobed)
    );
    let seen = std::cell::RefCell::new(Vec::new());
    let on_procfs: Probe<'_> = &|entry| {
        let status = Kernel.status(entry).expect("the status reads");
        seen.borrow_mut().push(status.identity());
        Some(Ok(holds(entry, &scratch.0)))
    };
    assert_eq!(
        walk(&link, Some(&listed), real, on_procfs),
        refused(&link, Exposure::Procfs)
    );
    assert_eq!(
        seen.into_inner(),
        [
            status_of(&scratch.0).identity(),
            status_of(&link).identity()
        ]
    );
}

#[test]
fn a_parent_step_drops_the_last_name_of_the_path_the_walk_holds() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("parent-steps");
    let at = |name: &str| scratch.0.join(name);
    for directory in ["p", "private", "private/inner", "closed"] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(0o700))
            .expect("the mode is set");
    }
    let steps = "p/../".repeat(100);
    for link in 0..10 {
        let target = if link == 9 {
            format!("{steps}private")
        } else {
            format!("{steps}link-{}", link + 1)
        };
        symlink(target, at(&format!("link-{link}"))).expect("the link is made");
    }
    symlink("../private", at("closed/aside")).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let mounts = Some(mounts.as_bytes());
    let walk =
        |path: &std::path::Path| foreign_entry(Some(&scratch.0), path, me, Mapping::Whole, mounts);
    assert_eq!(
        walk(&at("closed/aside/inner")),
        Ok(reached(&at("private/inner")))
    );
    assert_eq!(
        walk(&at("p/../closed/../absent/inner")),
        Ok(Walk::Missing(at("absent"), Gap::Absent))
    );
    let top = std::path::Path::new("/");
    assert_eq!(
        foreign_entry(Some(top), "/../..".as_ref(), me, Mapping::Whole, None),
        Ok(reached(top))
    );
    let chained = at("link-0/inner");
    assert_eq!(
        std::fs::canonicalize(&chained).expect("the kernel resolves the chain"),
        std::fs::canonicalize(at("private/inner")).expect("the directory resolves")
    );
    assert_eq!(walk(&chained), Ok(reached(&at("private/inner"))));
}

#[test]
fn the_walk_takes_an_absolute_path_alone() {
    let me = crate::ownership::real_uid();
    for path in ["relative/path", "", "."] {
        assert_eq!(
            foreign_entry(None, path.as_ref(), me, Mapping::Whole, None),
            Err(Unusable::Fault(format!(
                "{path}: the walk takes an absolute path"
            ))),
            "{path}"
        );
    }
}

#[test]
fn the_walk_takes_a_fuse_mount_by_its_maker_and_the_user_it_is_given() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("fuse-walk");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let Some(id) = mount_of(&private) else {
        eprintln!("skipped: this kernel reports no mount id, so the listing is not consulted");
        return;
    };
    let me = crate::ownership::real_uid();
    let mut others = [4242, 4243, 4244].into_iter().filter(|id| *id != me);
    let (other, third) = (
        others
            .next()
            .expect("two of three ids differ from the runner's"),
        others
            .next()
            .expect("two of three ids differ from the runner's"),
    );
    let walk = |user: u32, mapping: Mapping, maker: &str| {
        let listed = fuse_listing(&scratch.0, id, maker);
        foreign_entry(
            Some(&scratch.0),
            &private,
            user,
            mapping,
            Some(listed.as_bytes()),
        )
    };
    let made = |id: u32| format!(",user_id={id},allow_other");
    let served = |maker: Option<u32>| {
        Ok(Walk::Foreign(
            private.clone(),
            Exposure::Served { mount: id, maker },
        ))
    };
    assert_eq!(walk(me, Mapping::Whole, &made(me)), Ok(reached(&private)));
    assert_eq!(walk(me, Mapping::Whole, &made(0)), Ok(reached(&private)));
    assert_eq!(walk(me, Mapping::Whole, &made(other)), served(Some(other)));
    assert_eq!(walk(me, Mapping::Whole, ""), served(None));
    let rooted = if me == 0 {
        Ok(reached(&private))
    } else {
        served(Some(me))
    };
    assert_eq!(walk(other, Mapping::Whole, &made(me)), rooted);
    if me == 0 {
        assert_eq!(
            walk(other, Mapping::Whole, &made(other)),
            Ok(reached(&private)),
            "the walk takes the mount that the user it is given made"
        );
        assert_eq!(
            walk(other, Mapping::Whole, &made(third)),
            served(Some(third)),
            "the walk compares the maker with the user it is given"
        );
    } else {
        eprintln!(
            "skipped: the arms for a user that differs from 0 and from the mount's maker beside \
             directories of id 0 need a runner whose id is 0; for this runner the arms above \
             show the comparison with the user"
        );
    }
    assert_eq!(
        walk(other, apart(me), &made(other)),
        Ok(Walk::Foreign(
            private.clone(),
            if apart(me) == Mapping::Whole {
                Exposure::Owned(me)
            } else {
                Exposure::Unmapped { mount: id }
            }
        ))
    );
    let alone = Mapping::Partial {
        overflow: 65_534,
        root: Root::Overflow,
    };
    for mapping in [alone, Mapping::Covering] {
        assert_eq!(
            walk(me, mapping, &made(me)),
            Ok(Walk::Foreign(
                private.clone(),
                Exposure::Unplaced { mount: id }
            )),
            "{mapping:?}"
        );
    }
}

/// The directory `above` stands between the trusted directory and the scratch directory, and the stub
/// gives it a mount id of its own, which the listing names as a FUSE mount. A mount that another id
/// made refuses the walk at `above`; the control is the same listing with the runner as the maker,
/// under which the walk reaches the scratch directory.
#[test]
fn the_walk_refuses_a_fuse_mount_of_another_id_on_a_directory_above_the_scratch_directory() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("fuse-above");
    let above = scratch.0.join("above");
    let private = above.join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&private)
        .expect("the directories are made");
    if mount_of(&private).is_none() {
        eprintln!("skipped: this kernel reports no mount id, so the listing is not consulted");
        return;
    }
    let me = crate::ownership::real_uid();
    let other = if me == 4242 { 4243 } else { 4242 };
    let served: u64 = 4_000_000_001;
    let stub = Stubbed {
        mount: &|held| holds(held, &above).then_some(Ok(Some(served))),
        probe: &|_| None,
        owner: &|found| found.owner,
    };
    let walk = |maker: u32| {
        let listed = format!(
            "{}{served} 1 0:1 / / rw,relatime - fuse.liar liar rw,user_id={maker},allow_other\n",
            listing(&scratch.0)
        );
        walked(
            Some(&scratch.0),
            &private,
            me,
            Mapping::Whole,
            &stub,
            || Some(listed.clone().into_bytes()),
        )
    };
    assert_eq!(
        walk(other),
        Ok(Walk::Foreign(
            above.clone(),
            Exposure::Served {
                mount: served,
                maker: Some(other)
            }
        ))
    );
    assert_eq!(walk(me), Ok(reached(&private)));
}

/// `Named` reads through `stub`, and answers [`Entries::mount_at`] for the path `at` with `named`.
struct Named<'a> {
    stub: Stubbed<'a>,
    at: &'a std::path::Path,
    named: std::io::Result<Option<u64>>,
}

impl Entries for Named<'_> {
    type Held = Held;

    fn open(&self, above: Option<&Held>, name: &std::ffi::OsStr) -> std::io::Result<Held> {
        self.stub.open(above, name)
    }

    fn status(&self, held: &Held) -> std::io::Result<Status> {
        self.stub.status(held)
    }

    fn mount(&self, held: &Held) -> std::io::Result<Option<u64>> {
        self.stub.mount(held)
    }

    fn procfs(&self, entry: &Held) -> std::io::Result<bool> {
        self.stub.procfs(entry)
    }

    fn target(&self, link: &Held) -> std::io::Result<std::path::PathBuf> {
        self.stub.target(link)
    }

    fn mount_at(&self, path: &std::path::Path) -> std::io::Result<Option<u64>> {
        if path == self.at {
            return match &self.named {
                Ok(id) => Ok(*id),
                Err(error) => Err(std::io::Error::from_raw_os_error(
                    error
                        .raw_os_error()
                        .expect("the stand-in is a system error"),
                )),
            };
        }
        self.stub.mount_at(path)
    }
}

/// The walk's links can lead to a recorded mount's path of the kernel's path limit or more, which the
/// kernel refuses as one name: the control is a status read of that path. The mount's id is then read
/// name by name from `/`, and equals the id read through the directory's own descriptor. The file
/// `leaf` stands in the deepest directory alone, so a read that passed over a name above it fails,
/// as does one that asks for a directory at the last name. A name that no entry has ends the read
/// with `ENOENT`, which a read that stopped at the directory would answer with its mount. A long
/// spelling of `/proc` through `..` ends on another mount than the name before it, where the host
/// gives the two different ids.
#[cfg(target_os = "linux")]
#[test]
fn the_mount_of_a_path_at_the_kernel_s_path_limit_is_read_name_by_name() {
    use std::os::fd::{AsFd, AsRawFd};

    let scratch = crate::paths::tests::Scratch::new("long-mount-path");
    let mut path = scratch.0.clone();
    let mut held = std::fs::File::open(&scratch.0).expect("the directory opens");
    // SAFETY: all-zero bytes are a valid `statvfs`, a local that `fstatvfs` fills for the
    // descriptor `held` keeps open.
    let limit = unsafe {
        let mut found: libc::statvfs = std::mem::zeroed();
        (libc::fstatvfs(held.as_raw_fd(), &raw mut found) == 0).then_some(found.f_namemax)
    };
    let shorter = limit.and_then(|limit| usize::try_from(limit).ok());
    let name = "d".repeat(
        shorter
            .filter(|limit| (1..200).contains(limit))
            .unwrap_or(200),
    );
    let entry = std::ffi::CString::new(name.as_str()).expect("the name holds no NUL");
    while path.as_os_str().len() < super::PATH_LIMIT + 200 {
        // SAFETY: `entry` is a NUL-terminated name that outlives the call, and `held` is open.
        assert_eq!(
            unsafe { libc::mkdirat(held.as_raw_fd(), entry.as_ptr(), 0o700) },
            0
        );
        let below = super::opened(Some(held.as_fd()), &entry, super::Open::Directory);
        held = std::fs::File::from(below.expect("the directory opens"));
        path.push(&name);
    }
    let through = super::mount_id(held.as_fd()).expect("the mount reads");
    let leaf = format!("/proc/self/fd/{}/leaf", held.as_raw_fd());
    std::fs::File::create_new(leaf).expect("the file is made in the deepest directory");
    assert_eq!(
        std::fs::symlink_metadata(&path)
            .err()
            .and_then(|error| error.raw_os_error()),
        Some(libc::ENAMETOOLONG),
        "the kernel refuses the path as one name"
    );
    let read = |path: &std::path::Path| {
        let found = Kernel.mount_at(path);
        found.map_err(|error| error.raw_os_error())
    };
    assert_eq!(read(&path), Ok(through));
    assert_eq!(
        read(&path.join("leaf")),
        Ok(through),
        "the read opens every name, the last one as the file it is"
    );
    assert_eq!(
        read(&path.join("absent")),
        Err(Some(libc::ENOENT)),
        "the read opens the path's last name"
    );
    assert_eq!(
        read(&scratch.0),
        Ok(mount_of(&scratch.0)),
        "a path below the limit is read as one name"
    );
    let spelled = format!("/{}proc", "proc/../".repeat(super::PATH_LIMIT / 8 + 1));
    let [last, above] = ["/proc", "/"].map(|entry| mount_of(std::path::Path::new(entry)));
    if last == above {
        eprintln!("skipped: /proc and / report one mount id, so no last name stands on its own");
        return;
    }
    assert_eq!(
        read(std::path::Path::new(&spelled)),
        Ok(last),
        "the id is that of the last name's own mount"
    );
}

/// The walk holds `mnt` on a mount whose id the listing carries only behind a line feed inside
/// another mount's line, as text a filesystem supplies can. Where the path of `mnt` names an entry
/// on another mount, or on none the kernel reports, or cannot be opened, the held mount is no
/// longer attached there and the walk is a fault. The control is the same listing where the path
/// names the held mount, as for a mount listed behind a line that holds a raw line feed: the walk
/// reaches the directory below it.
#[test]
fn a_mount_whose_record_stands_behind_a_line_feed_passes_only_where_its_path_still_names_it() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("named-mount");
    let mnt = scratch.0.join("mnt");
    let leaf = mnt.join("leaf");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&leaf)
        .expect("the directories are made");
    let Some(below) = mount_of(&leaf) else {
        eprintln!("skipped: this kernel reports no mount id, so the listing is not consulted");
        return;
    };
    let me = crate::ownership::real_uid();
    let held: u64 = 4_000_000_002;
    let listed = format!(
        "{}4000000000 1 0:1 / /mnt rw - cifs //host/a\n{held} 1 0:1 / / rw - x y z\n",
        listing(&scratch.0)
    );
    assert_eq!(
        remapped(Some(listed.as_bytes()), held, me, Mapping::Whole),
        None,
        "the listing's reader takes the text behind the line feed as the mount's line"
    );
    let walk = |named: std::io::Result<Option<u64>>| {
        let entries = Named {
            stub: Stubbed {
                mount: &|entry| holds(entry, &mnt).then_some(Ok(Some(held))),
                probe: &|_| None,
                owner: &|found| found.owner,
            },
            at: &mnt,
            named,
        };
        walked(
            Some(&scratch.0),
            &leaf,
            me,
            Mapping::Whole,
            &entries,
            || Some(listed.clone().into_bytes()),
        )
    };
    let moved = |error: Option<&str>| {
        let reason = error.map_or_else(
            || {
                "the path names an entry on another mount than the one the walk read it on, as \
                 where a mount was placed or detached on the path while it was read"
                    .to_owned()
            },
            str::to_owned,
        );
        Err(Unusable::Fault(format!("{}: {reason}", mnt.display())))
    };
    assert_eq!(walk(Ok(Some(held))), Ok(reached(&leaf)));
    assert_eq!(walk(Ok(Some(below))), moved(None));
    assert_eq!(walk(Ok(None)), moved(None));
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        walk(Err(std::io::Error::from_raw_os_error(libc::ENOENT))),
        moved(Some(&absent.to_string()))
    );
}

#[cfg(target_os = "linux")]
struct Swapped<'a> {
    original: Status,
    swap: &'a dyn Fn(),
    done: std::cell::Cell<bool>,
}

#[cfg(target_os = "linux")]
impl Entries for Swapped<'_> {
    type Held = Held;

    fn open(&self, above: Option<&Held>, name: &std::ffi::OsStr) -> std::io::Result<Held> {
        let held = Kernel.open(above, name)?;
        if !self.done.get() && Kernel.status(&held)?.identity() == self.original.identity() {
            self.done.set(true);
            (self.swap)();
        }
        Ok(held)
    }

    fn status(&self, held: &Held) -> std::io::Result<Status> {
        Kernel.status(held)
    }

    fn mount(&self, held: &Held) -> std::io::Result<Option<u64>> {
        Kernel.mount(held)
    }

    fn procfs(&self, entry: &Held) -> std::io::Result<bool> {
        Kernel.procfs(entry)
    }

    fn target(&self, link: &Held) -> std::io::Result<std::path::PathBuf> {
        Kernel.target(link)
    }
}

/// Each arm renames another directory to the path `private` after the walk opens `private`. The
/// walk's result follows the mode of the directory it opened: the 0700 directory reaches its
/// `inner` while the path names the 0777 one, and the 0777 directory is refused while the path
/// names the 0700 one. A walk of the same path with the directories at rest gives the other
/// result in each arm.
#[cfg(target_os = "linux")]
#[test]
fn an_entry_renamed_away_after_its_open_is_judged_by_the_status_of_the_entry_the_walk_holds() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("held-status");
    let at = |name: &str| scratch.0.join(name);
    for (directory, mode) in [
        ("private", 0o700),
        ("private/inner", 0o700),
        ("open", 0o777),
        ("open/inner", 0o700),
    ] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let path = at("private/inner");
    let rename = |from: &str, to: &str| {
        std::fs::rename(at(from), at(to)).expect("the directory is renamed");
    };
    let walk = |swap: &dyn Fn()| {
        let entries = Swapped {
            original: status_of(&at("private")),
            swap,
            done: std::cell::Cell::new(false),
        };
        let listing = || Some(mounts.clone().into_bytes());
        walked(
            Some(&scratch.0),
            &path,
            me,
            Mapping::Whole,
            &entries,
            listing,
        )
    };
    let (kept, writable) = (
        reached(&path),
        Ok(Walk::Foreign(at("private"), Exposure::Writable)),
    );
    let held = walk(&|| {
        rename("private", "aside");
        rename("open", "private");
    });
    assert_eq!(held, Ok(kept.clone()));
    assert_eq!(walk(&|| ()), writable);
    let held = walk(&|| {
        rename("private", "open");
        rename("aside", "private");
    });
    assert_eq!(held, writable);
    assert_eq!(walk(&|| ()), Ok(kept));
}

#[cfg(target_os = "linux")]
struct TestMount<'a>(Option<&'a std::path::Path>);

#[cfg(target_os = "linux")]
impl<'a> TestMount<'a> {
    const TMPFS: &'static str = "tmpfs";
    const BIND: &'static str = "a bind mount";
    /// The test skips the arm when `mount` fails with one of these `errno` values.
    const DENIALS: [i32; 3] = [libc::EPERM, libc::EACCES, libc::ENODEV];

    fn start(path: &'a std::path::Path) -> Option<Self> {
        use std::os::unix::ffi::OsStrExt;
        let name =
            std::ffi::CString::new(path.as_os_str().as_bytes()).expect("mount path is NUL-free");
        // SAFETY: the static strings and the NUL-terminated name live through mount.
        let mounted = unsafe {
            libc::mount(
                c"tmpfs".as_ptr(),
                name.as_ptr(),
                c"tmpfs".as_ptr(),
                0,
                c"mode=0700".as_ptr().cast(),
            )
        };
        Self::granted(Self::TMPFS, Self::answer(mounted), |skip| {
            eprintln!("{skip}")
        })
        .then(|| Self(Some(path)))
    }

    /// `bind` mounts the directory `path` over itself: the mount's root has the directory's
    /// device and inode and a mount id of its own.
    fn bind(path: &'a std::path::Path) -> Option<Self> {
        use std::os::unix::ffi::OsStrExt;
        let name =
            std::ffi::CString::new(path.as_os_str().as_bytes()).expect("mount path is NUL-free");
        // SAFETY: the NUL-terminated name lives through mount, which reads a bind mount's source
        // and target alone.
        let mounted = unsafe {
            libc::mount(
                name.as_ptr(),
                name.as_ptr(),
                std::ptr::null(),
                libc::MS_BIND,
                std::ptr::null(),
            )
        };
        Self::granted(Self::BIND, Self::answer(mounted), |skip| {
            eprintln!("{skip}")
        })
        .then(|| Self(Some(path)))
    }

    /// `answer` reads `errno`, so it takes the result of the mount call that directly
    /// precedes it.
    fn answer(mounted: libc::c_int) -> std::io::Result<()> {
        if mounted == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn denied(kind: &str, error: &std::io::Error) -> String {
        format!("skipped: {kind} is unavailable in the private namespace: {error}")
    }

    /// `granted` returns `true` on `Ok(())`. If the raw OS error code is in
    /// [`Self::DENIALS`], `granted` calls `report` with a skip message naming `kind` and the
    /// error, then returns `false`.
    ///
    /// # Panics
    ///
    /// On every other error.
    fn granted(kind: &str, answer: std::io::Result<()>, report: impl FnOnce(&str)) -> bool {
        let Err(error) = answer else {
            return true;
        };
        let denial = error
            .raw_os_error()
            .is_some_and(|errno| Self::DENIALS.contains(&errno));
        assert!(denial, "{kind} failed: {error}");
        report(&Self::denied(kind, &error));
        false
    }

    fn detach(mut self) {
        let path = self.0.expect("the mount was made");
        assert!(Self::remove(path).is_ok());
        self.0 = None;
    }

    fn remove(path: &std::path::Path) -> std::io::Result<()> {
        use std::os::unix::ffi::OsStrExt;
        let name =
            std::ffi::CString::new(path.as_os_str().as_bytes()).expect("mount path is NUL-free");
        // SAFETY: the NUL-terminated name lives through umount2.
        if unsafe { libc::umount2(name.as_ptr(), libc::MNT_DETACH) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for TestMount<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            let _ = Self::remove(path);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_denied_mount_reports_the_line_of_its_skip_once_and_another_error_panics() {
    let answered = |kind: &str, errno: Option<i32>| {
        let mut lines = Vec::new();
        let answer = errno.map_or(Ok(()), |errno| {
            Err(std::io::Error::from_raw_os_error(errno))
        });
        let granted = TestMount::granted(kind, answer, |skip| lines.push(skip.to_owned()));
        (granted, lines)
    };
    for (kind, errno, skip) in [
        (
            TestMount::BIND,
            libc::EPERM,
            "skipped: a bind mount is unavailable in the private namespace: Operation not \
             permitted (os error 1)",
        ),
        (
            TestMount::BIND,
            libc::EACCES,
            "skipped: a bind mount is unavailable in the private namespace: Permission denied \
             (os error 13)",
        ),
        (
            TestMount::BIND,
            libc::ENODEV,
            "skipped: a bind mount is unavailable in the private namespace: No such device \
             (os error 19)",
        ),
        (
            TestMount::TMPFS,
            libc::EPERM,
            "skipped: tmpfs is unavailable in the private namespace: Operation not permitted \
             (os error 1)",
        ),
    ] {
        assert_eq!(
            answered(kind, Some(errno)),
            (false, vec![skip.to_owned()]),
            "{kind} {errno}"
        );
    }
    for kind in [TestMount::BIND, TestMount::TMPFS] {
        assert_eq!(answered(kind, None), (true, Vec::new()), "{kind}");
    }
    let other = std::panic::catch_unwind(|| answered(TestMount::BIND, Some(libc::EINVAL)))
        .expect_err("an error that is no denial panics");
    let line = other
        .downcast_ref::<String>()
        .expect("the panic has a line");
    assert_eq!(line, "a bind mount failed: Invalid argument (os error 22)");
}

/// One arm of the isolated run of the held-mount case.
#[cfg(target_os = "linux")]
struct Arm {
    /// The line the isolated run prints at the arm's end.
    done: &'static str,
    /// The parent run uses this name in skip messages.
    name: &'static str,
    /// The kind of mount whose denial skips the arm.
    kind: &'static str,
}

#[cfg(target_os = "linux")]
const HELD_ARMS: [Arm; 2] = [
    Arm {
        done: "held tmpfs checks completed",
        name: "a tmpfs placed over the held entry",
        kind: TestMount::TMPFS,
    },
    Arm {
        done: "final bind checks completed",
        name: "a bind mount placed at the final listing",
        kind: TestMount::BIND,
    },
];

/// The isolated run prints this line when it skips both arms.
#[cfg(target_os = "linux")]
const NO_MOUNT_IDS: &str = "skipped: the kernel does not report mount ids";

/// `arms` reads the standard output and the standard error of the isolated run. For each arm
/// of [`HELD_ARMS`], in order, it returns `Ok` with the arm's completion line or `Err` with
/// the skip line and the arm's name. `arms` accepts one skip line from
/// [`TestMount::denied`] for the arm's `kind` and an `errno` in [`TestMount::DENIALS`], or
/// [`NO_MOUNT_IDS`], which skips both arms and must be the only skip line.
///
/// # Errors
///
/// `arms` returns an outer `Err` unless each arm has exactly one matching line (completion or
/// skip). `arms` also returns an outer `Err` for any unrecognized stderr line containing
/// `skipped:`.
#[cfg(target_os = "linux")]
fn arms(output: &str, errors: &str) -> Result<Vec<Result<&'static str, String>>, String> {
    let skips: Vec<&str> = errors
        .lines()
        .filter(|line| line.contains("skipped:"))
        .collect();
    let no_ids = skips.iter().filter(|skip| **skip == NO_MOUNT_IDS).count();
    let mut known = no_ids;
    let mut verdicts = Vec::new();
    for arm in &HELD_ARMS {
        let denials = TestMount::DENIALS
            .map(|errno| TestMount::denied(arm.kind, &std::io::Error::from_raw_os_error(errno)));
        let denied: Vec<&str> = skips
            .iter()
            .copied()
            .filter(|skip| denials.iter().any(|denial| denial == skip))
            .collect();
        known += denied.len();
        let completions = output.lines().filter(|line| *line == arm.done).count();
        let unrun = |skip: &str| Err(format!("{skip}; the arm of {} did not run", arm.name));
        verdicts.push(match (completions, denied.as_slice(), no_ids) {
            (1, [], 0) => Ok(arm.done),
            (0, [skip], 0) => unrun(skip),
            (0, [], 1) => unrun(NO_MOUNT_IDS),
            _ => {
                return Err(format!(
                    "the isolated run must complete the arm of {} or explain its skip, and \
                     either once",
                    arm.name
                ));
            }
        });
    }
    if known != skips.len() {
        return Err("the isolated run printed a skip that is the skip of no arm".to_owned());
    }
    Ok(verdicts)
}

#[cfg(target_os = "linux")]
#[test]
fn the_isolated_run_s_lines_give_each_arm_one_completion_or_one_skip() {
    let (tmpfs_done, bind_done) = ("held tmpfs checks completed", "final bind checks completed");
    let tmpfs_denied =
        "skipped: tmpfs is unavailable in the private namespace: Permission denied (os error 13)";
    let bind_denied = "skipped: a bind mount is unavailable in the private namespace: Operation \
                       not permitted (os error 1)";
    let no_ids = "skipped: the kernel does not report mount ids";
    let tmpfs_arm = "the arm of a tmpfs placed over the held entry did not run";
    let bind_arm = "the arm of a bind mount placed at the final listing did not run";
    let read = |output: &[&str], errors: &[&str]| {
        let output = format!(
            "\nrunning 1 test\ntest case ... \n{}\nok\n\ntest result: ok. 1 passed\n",
            output.join("\n")
        );
        arms(&output, &errors.join("\n"))
    };
    let skipped = |skip: &str, arm: &str| Err(format!("{skip}; {arm}"));
    for (output, errors, expected) in [
        (
            vec![tmpfs_done, bind_done],
            vec![],
            [Ok(tmpfs_done), Ok(bind_done)],
        ),
        (
            vec![tmpfs_done],
            vec![bind_denied],
            [Ok(tmpfs_done), skipped(bind_denied, bind_arm)],
        ),
        (
            vec![bind_done],
            vec![tmpfs_denied],
            [skipped(tmpfs_denied, tmpfs_arm), Ok(bind_done)],
        ),
        (
            vec![],
            vec![tmpfs_denied, bind_denied],
            [
                skipped(tmpfs_denied, tmpfs_arm),
                skipped(bind_denied, bind_arm),
            ],
        ),
        (
            vec![],
            vec![no_ids],
            [skipped(no_ids, tmpfs_arm), skipped(no_ids, bind_arm)],
        ),
    ] {
        assert_eq!(
            read(&output, &errors),
            Ok(expected.to_vec()),
            "{output:?} {errors:?}"
        );
    }
    let unexplained = |arm: &str| {
        Err(format!(
            "the isolated run must complete the arm of {arm} or explain its skip, and either once"
        ))
    };
    let tmpfs = || unexplained("a tmpfs placed over the held entry");
    let bind = || unexplained("a bind mount placed at the final listing");
    let stray = || Err("the isolated run printed a skip that is the skip of no arm".to_owned());
    let other_error = "skipped: a bind mount is unavailable in the private namespace: Invalid \
                       argument (os error 22)";
    for (output, errors, expected) in [
        (vec![tmpfs_done], vec![], bind()),
        (vec![], vec![bind_denied], tmpfs()),
        (vec![tmpfs_done, bind_done], vec![bind_denied], bind()),
        (
            vec![tmpfs_done],
            vec!["skipped: a bind mount is unavailable"],
            bind(),
        ),
        (vec![tmpfs_done], vec![other_error], bind()),
        (vec![tmpfs_done], vec![no_ids], tmpfs()),
        (vec![], vec![no_ids, bind_denied], bind()),
        (vec![], vec![no_ids, no_ids], tmpfs()),
        (vec![tmpfs_done, tmpfs_done, bind_done], vec![], tmpfs()),
        (vec![tmpfs_done], vec![bind_denied, bind_denied], bind()),
        (
            vec![tmpfs_done, bind_done],
            vec!["skipped: another reason"],
            stray(),
        ),
    ] {
        assert_eq!(read(&output, &errors), expected, "{output:?} {errors:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_mount_placed_after_the_open_cannot_supply_the_held_entry_s_mount_id() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::process::Command;

    const CASE: &str = "tools::pre_push_checks::worktree::tests::a_mount_placed_after_the_open_cannot_supply_the_held_entry_s_mount_id";
    const PARENT_NS: &str = "KESTRIKE_TEST_HELD_MOUNT_PARENT_NS";
    // The isolated run keeps its mounts in the namespace that `unshare` made for it. The probe
    // runs this command in such a namespace before the isolated run does.
    const PRIVATE: [&str; 3] = ["mount", "--make-rprivate", "/"];
    let here = std::fs::read_link("/proc/self/ns/mnt").expect("the mount namespace has a link");
    if let Some(parent) = std::env::var_os(PARENT_NS) {
        assert_ne!(
            here.as_os_str(),
            parent,
            "the case runs in a private mount namespace"
        );
    } else {
        let probe = Command::new("timeout")
            .args(["15s", "unshare", "-Urm", "--"])
            .args(PRIVATE)
            .output()
            .expect("the namespace probe starts");
        if !probe.status.success() {
            assert_ne!(
                probe.status.code(),
                Some(124),
                "the namespace probe timed out"
            );
            let unrun: Vec<&str> = HELD_ARMS.iter().map(|arm| arm.name).collect();
            eprintln!(
                "skipped: a private mount namespace whose mounts stay in it is unavailable: {}; \
                 the arms of {} did not run",
                String::from_utf8_lossy(&probe.stderr).trim(),
                unrun.join(" and of ")
            );
            return;
        }
        let run = Command::new("timeout")
            .args(["15s", "unshare", "-Urm", "--"])
            .arg(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", CASE, "--nocapture"])
            .env(PARENT_NS, &here)
            .output()
            .expect("the isolated case starts");
        let output = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && output.contains("1 passed"),
            "{output}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let errors = String::from_utf8_lossy(&run.stderr);
        let verdicts = arms(&output, &errors)
            .unwrap_or_else(|refusal| panic!("{refusal}: {output}\n{errors}"));
        for verdict in verdicts {
            match verdict {
                Ok(done) => println!("{done}"),
                Err(skip) => eprintln!("{skip}"),
            }
        }
        return;
    }

    assert!(
        Command::new(PRIVATE[0])
            .args(&PRIVATE[1..])
            .status()
            .expect("mount starts")
            .success(),
        "the command the probe ran in such a namespace"
    );

    let scratch = crate::paths::tests::Scratch::new("held-overmount");
    let parent = scratch.0.join("parent");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the mount point is made");
    let Some(original) = mount_of(&parent) else {
        eprintln!("{NO_MOUNT_IDS}");
        return;
    };
    let ordinary = listing(&scratch.0);
    'tmpfs: {
        let marked = ordinary.replace(
            &mount_line(original, "rw,relatime"),
            &mount_line(original, "rw,idmapped"),
        );
        assert_ne!(marked, ordinary);
        let me = crate::ownership::real_uid();
        let baseline = reached(&parent);
        let control = |listed: &[u8]| {
            foreign_entry(Some(&scratch.0), &parent, me, Mapping::Whole, Some(listed))
        };
        assert_eq!(control(ordinary.as_bytes()), Ok(baseline));
        let current = std::cell::RefCell::new(None);
        let entries = Swapped {
            original: status_of(&parent),
            done: std::cell::Cell::new(false),
            swap: &|| *current.borrow_mut() = TestMount::start(&parent),
        };
        let walk = walked(
            Some(&scratch.0),
            &parent,
            me,
            Mapping::Whole,
            &entries,
            || Some(marked.as_bytes().to_vec()),
        );
        assert!(
            entries.done.get(),
            "the walk reaches the entry before the mount is placed"
        );
        let Some(placed) = current.take() else {
            break 'tmpfs;
        };
        assert_ne!(
            mount_of(&parent).expect("the new mount has an id"),
            original
        );
        assert_eq!(walk, Ok(Walk::Foreign(parent.clone(), Exposure::Mapped)));
        assert_eq!(
            control(marked.as_bytes()),
            Ok(Walk::Foreign(parent.clone(), Exposure::Unlisted))
        );
        placed.detach();

        let listing = || std::fs::read("/proc/thread-self/mountinfo").expect("mountinfo reads");
        let replaced_behind_the_open = |continued: bool| {
            let before = TestMount::start(&parent)?;
            let id = mount_of(&parent).expect("the first mount has an id");
            assert_eq!(control(&listing()), Ok(reached(&parent)));
            let current = std::cell::RefCell::new(Some(before));
            let entries = Swapped {
                original: status_of(&parent),
                done: std::cell::Cell::new(false),
                swap: &|| {
                    current.take().expect("the first mount was made").detach();
                    *current.borrow_mut() = TestMount::start(&parent);
                },
            };
            let walk = walked(
                Some(&scratch.0),
                &parent,
                me,
                Mapping::Whole,
                &entries,
                || {
                    let mut listing = listing();
                    if current.borrow().is_none() {
                        return Some(listing);
                    }
                    let replacement = mount_of(&parent).expect("the replacement mount has an id");
                    assert_ne!(id, replacement);
                    let has_id = |id: u64| {
                        listing.split(|byte| *byte == b'\n').any(|line| {
                            line.split(|byte| *byte == b' ').next()
                                == Some(id.to_string().as_bytes())
                        })
                    };
                    assert!(!has_id(id));
                    assert!(has_id(replacement));
                    if continued {
                        listing.extend(
                            format!(
                                "4000000000 1 0:1 / /mnt rw - cifs //host/a\n{id} 1 0:1 / / rw - x y z\n"
                            )
                            .into_bytes(),
                        );
                    }
                    Some(listing)
                },
            );
            assert!(entries.done.get(), "the walk reaches the held tmpfs");
            let replaced = current.take()?;
            replaced.detach();
            Some(walk)
        };
        let Some(walk) = replaced_behind_the_open(false) else {
            break 'tmpfs;
        };
        assert_eq!(walk, Ok(Walk::Foreign(parent.clone(), Exposure::Unlisted)));
        let Some(walk) = replaced_behind_the_open(true) else {
            break 'tmpfs;
        };
        assert_eq!(
            walk,
            Err(Unusable::Fault(format!(
                "{}: the path names an entry on another mount than the one the walk read it on, \
                 as where a mount was placed or detached on the path while it was read",
                parent.display()
            ))),
            "text behind a line feed of another mount's line carries the detached mount's id"
        );
        println!("\n{}", HELD_ARMS[0].done);
    }

    let (leaf, shared) = (scratch.0.join("leaf"), scratch.0.join("shared"));
    for (path, mode) in [(&leaf, 0o700), (&shared, 0o775)] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .expect("the directory is made");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let (identity, walked_mount) = (status_of(&leaf).identity(), mount_of(&leaf));
    let bound = std::cell::RefCell::new(None);
    let confirmed = |path: &std::path::Path, at_final_listing: &dyn Fn()| {
        let reads = std::cell::Cell::new(0);
        let file = |name: &str, _: u64| match name {
            "self/uid_map" => Some((b"0 0 4294967295\n".to_vec(), 0)),
            "self/mountinfo" => {
                reads.set(reads.get() + 1);
                if reads.get() == 2 {
                    at_final_listing();
                }
                Some((ordinary.as_bytes().to_vec(), 0))
            }
            _ => None,
        };
        let result = super::checked_with(file, Some(&scratch.0), path.as_os_str());
        assert_eq!(reads.get(), 2);
        result
    };
    assert_eq!(confirmed(&leaf, &|| {}), Ok(leaf.clone()));
    assert_eq!(
        confirmed(&shared, &|| {}),
        Err(Unusable::Exposed {
            parent: shared.clone(),
            at: shared.clone(),
            exposure: Exposure::Writable,
        })
    );
    let moved = confirmed(&leaf, &|| *bound.borrow_mut() = TestMount::bind(&leaf));
    let Some(placed) = bound.take() else {
        assert_eq!(moved, Ok(leaf.clone()));
        return;
    };
    assert_eq!(status_of(&leaf).identity(), identity);
    assert_ne!(mount_of(&leaf), walked_mount);
    assert_eq!(
        moved,
        Err(Unusable::Fault(format!(
            "{}: the path names an entry on another mount than the one the walk read it on, as \
             where a mount was placed or detached on the path while it was read",
            leaf.display()
        )))
    );
    placed.detach();
    assert_eq!(mount_of(&leaf), walked_mount);
    assert_eq!(confirmed(&leaf, &|| {}), Ok(leaf.clone()));
    println!("\n{}", HELD_ARMS[1].done);
}

/// At the read of the listing the walk holds each entry it opened, and after the read it opens only
/// the path of each mount it recorded, by name. The walk records the mount of each entry below the
/// trusted directory, here the link and the directory it names. A walk that ends as a fault stops
/// before it opens those paths. The walk releases every entry before it returns.
#[test]
fn the_listing_is_read_while_the_walk_holds_every_entry_it_opened() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("held-at-listing");
    let (private, link) = (scratch.0.join("private"), scratch.0.join("link"));
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    std::os::unix::fs::symlink("private", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let entries = scratch.0.components().count() + 2;
    let mut below: Vec<u64> = [&link, &private]
        .into_iter()
        .filter_map(|entry| mount_of(entry))
        .collect();
    below.sort_unstable();
    below.dedup();
    let mounts_below = below.len();
    for fail_status in [None, Some(status_of(&private))] {
        let counted = Counted {
            fail_status,
            ..Counted::default()
        };
        let read = std::cell::Cell::new(None);
        let listing = || {
            read.set(Some((counted.held.get(), counted.opened.get())));
            Some(mounts.clone().into_bytes())
        };
        let walk = walked(
            Some(&scratch.0),
            &link,
            me,
            Mapping::Whole,
            &&counted,
            listing,
        );
        let expected = if fail_status.is_some() {
            let error = std::io::Error::from_raw_os_error(libc::EIO);
            Err(Unusable::Fault(format!("{}: {error}", private.display())))
        } else {
            Ok(reached(&private))
        };
        assert_eq!(walk, expected);
        assert_eq!(read.get(), Some((entries, entries)));
        assert_eq!((counted.held.get(), counted.opened.get()), (0, entries));
        let recorded = if fail_status.is_some() {
            0
        } else {
            mounts_below
        };
        assert_eq!(counted.named.get(), recorded, "the opens by name");
    }
}

#[test]
fn the_walk_drops_every_entry_it_opened_whatever_its_result() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("held-results");
    let at = |name: &str| scratch.0.join(name);
    for (directory, mode) in [
        ("private", 0o700),
        ("open", 0o777),
        ("open/leaf", 0o700),
        ("closed", 0o700),
        ("closed/below", 0o700),
    ] {
        std::fs::create_dir(at(directory)).expect("the directory is made");
        std::fs::set_permissions(at(directory), std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    std::fs::write(at("file"), "").expect("the file is written");
    symlink("loop", at("loop")).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = mount_line(7, "rw");
    let walk = |path: &str, listed: bool, mut counted: Counted| {
        counted.fixed_mount = Some(7);
        let label = at(path);
        let calls = std::cell::Cell::new(None);
        let answer = walked(
            Some(&scratch.0),
            &label,
            me,
            Mapping::Whole,
            &&counted,
            || {
                assert_eq!(calls.replace(Some(counted.opened.get())), None);
                assert_eq!(counted.held.get(), counted.opened.get());
                Some(if listed {
                    mounts.as_bytes().to_vec()
                } else {
                    Vec::new()
                })
            },
        );
        assert_eq!(counted.held.get(), 0, "{}", label.display());
        assert_eq!(calls.get(), Some(counted.opened.get()));
        assert!(counted.opened.get() > 0);
        (answer, counted.opened.get())
    };
    let plain = |path, listed| walk(path, listed, Counted::default()).0;
    let mismatch = |path| Ok(Walk::Foreign(at(path), Exposure::Unlisted));
    assert_eq!(plain("private", true), Ok(reached(&at("private"))));
    assert_eq!(plain("private", false), mismatch("private"));
    assert_eq!(
        walk("private/../closed", true, Counted::default()),
        (
            Ok(reached(&at("closed"))),
            scratch.0.components().count() + 3
        )
    );
    for (path, gap) in [
        ("closed/absent", Gap::Absent),
        ("file/below", Gap::Other),
        ("loop", Gap::Looped),
    ] {
        let entry = match gap {
            Gap::Other => "file",
            _ => path,
        };
        assert_eq!(plain(path, true), Ok(Walk::Missing(at(entry), gap)));
        let first = if path == "closed/absent" {
            "closed"
        } else {
            entry
        };
        assert_eq!(plain(path, false), mismatch(first));
    }
    assert_eq!(
        plain("open/leaf", true),
        Ok(Walk::Foreign(at("open"), Exposure::Writable))
    );
    assert_eq!(
        plain("closed/below", true),
        Ok(reached(&at("closed/below")))
    );
    let opened = |errno| Counted {
        fail_open: Some((status_of(&at("closed")), "below", errno)),
        ..Counted::default()
    };
    let fault = |path, errno| {
        let error = std::io::Error::from_raw_os_error(errno);
        Err(Unusable::Fault(format!("{}: {error}", at(path).display())))
    };
    for errno in [libc::EACCES, libc::EMFILE] {
        assert_eq!(
            walk("closed/below", true, opened(errno)).0,
            fault("closed/below", errno)
        );
        assert_eq!(
            walk("closed/below", false, opened(errno)).0,
            mismatch("closed")
        );
    }
    let denied = Counted {
        fail_mount: Some(status_of(&at("closed/below"))),
        ..Counted::default()
    };
    assert_eq!(
        walk("closed/below", true, denied).0,
        Ok(Walk::Foreign(
            at("closed/below"),
            Exposure::Denied(libc::EPERM)
        ))
    );
    symlink("private", at("via")).expect("the link is made");
    let bad_link = Counted {
        fail_target: Some(status_of(&at("via"))),
        ..Counted::default()
    };
    assert_eq!(plain("via", true), Ok(reached(&at("private"))));
    assert_eq!(walk("via", true, bad_link).0, fault("via", libc::EIO));
}

/// `Shifted` reads through [`Kernel`] and adds `device` and `inode` to the status of each entry
/// it opened under the name `..`. `parent_mode` replaces the mode of such an entry, and
/// `link_owner` the owner of each link.
struct Shifted {
    device: u64,
    inode: u64,
    parent_mount: u64,
    parent_mode: Option<u32>,
    link_owner: Option<u32>,
}

impl Entries for Shifted {
    type Held = (Held, bool);

    fn open(
        &self,
        above: Option<&(Held, bool)>,
        name: &std::ffi::OsStr,
    ) -> std::io::Result<(Held, bool)> {
        let held = Kernel.open(above.map(|above| &above.0), name)?;
        Ok((held, name == ".."))
    }

    fn status(&self, held: &(Held, bool)) -> std::io::Result<Status> {
        let mut found = Kernel.status(&held.0)?;
        if held.1 {
            found.device += self.device;
            found.inode += self.inode;
            found.mode = self.parent_mode.unwrap_or(found.mode);
        }
        if found.kind == super::Kind::Link {
            found.owner = self.link_owner.unwrap_or(found.owner);
        }
        Ok(found)
    }

    fn mount(&self, held: &(Held, bool)) -> std::io::Result<Option<u64>> {
        Ok(Some(if held.1 { self.parent_mount } else { 7 }))
    }

    fn procfs(&self, entry: &(Held, bool)) -> std::io::Result<bool> {
        Kernel.procfs(&entry.0)
    }

    fn target(&self, link: &(Held, bool)) -> std::io::Result<std::path::PathBuf> {
        Kernel.target(&link.0)
    }
}

#[test]
fn a_parent_step_is_taken_only_where_its_device_and_inode_are_those_of_the_held_directory() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("parent-tie");
    let private = scratch.0.join("private");
    std::fs::create_dir(&private).expect("the directory is made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let mounts = [mount_line(7, "rw"), mount_line(8, "rw")].concat();
    let path = private.join("../private");
    let walk = |device: u64, inode: u64, parent_mount: u64, parent_mode| {
        let listing = || Some(mounts.clone().into_bytes());
        let entries = Shifted {
            device,
            inode,
            parent_mount,
            parent_mode,
            link_owner: None,
        };
        walked(
            Some(&scratch.0),
            &path,
            me,
            Mapping::Whole,
            &entries,
            listing,
        )
    };
    assert_eq!(walk(0, 0, 7, None), Ok(reached(&private)));
    assert_eq!(
        walk(0, 0, 7, Some(0o777)),
        Ok(Walk::Foreign(scratch.0.clone(), Exposure::Writable))
    );
    let changed = format!(
        "{}: the entry changed while it was read",
        scratch.0.display()
    );
    for (device, inode, mount) in [(1, 0, 7), (0, 1, 7), (0, 0, 8)] {
        assert_eq!(
            walk(device, inode, mount, None),
            Err(Unusable::Fault(changed.clone())),
            "{device} {inode}"
        );
    }
}

/// The path steps into `/proc` and back out by `..`, so the walk through the kernel holds entries on
/// two mounts: the `..` it opens in `/proc` stands on the mount of `/`, which differs from the mount
/// of the directory the step leaves. The step is taken, since the mount of `..` is compared with the
/// mount of the entry the walk holds for `/`. Every entry reads as the pusher's own, so the owners of
/// the runner's directories and of `/proc` decide nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_parent_step_across_a_mount_is_tied_to_the_held_directory_above_by_its_own_mount() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("parent-mounts");
    let private = scratch.0.join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&private)
        .expect("the directory is made");
    let (top, proc) = (std::path::Path::new("/"), std::path::Path::new("/proc"));
    let (Some(above), Some(left)) = (mount_of(top), mount_of(proc)) else {
        eprintln!("skipped: this kernel reports no mount id, so no parent step compares two");
        return;
    };
    if above == left {
        eprintln!("skipped: /proc stands on the mount of /, so the parent step crosses no mount");
        return;
    }
    let me = crate::ownership::real_uid();
    let host = host_mapping(me);
    let below = private
        .strip_prefix(top)
        .expect("the scratch path is absolute");
    let path = proc.join("..").join(below);
    let listed = listings(&[&scratch.0, proc]);
    let stepped = Stubbed {
        mount: &|_| None,
        probe: &|_| None,
        owner: &|_| me,
    };
    let opened = Asked {
        entries: &stepped,
        name: "..",
        asked: std::cell::Cell::new(0),
    };
    let walk = walked(Some(top), &path, me, host, &opened, || {
        Some(listed.clone().into_bytes())
    });
    assert_eq!(walk, Ok(reached(&private)));
    assert_eq!(opened.asked.get(), 1, "the walk opens the parent step");
}

/// The path ends at a `..` step, so the directory it reaches is read three times: at its own
/// open, at the `..` step and at the final confirmation. The first and the last read give mode
/// 0700 in both arms. The arms differ in the mode the `..` step reads.
#[test]
fn a_mode_read_at_a_final_parent_step_reaches_the_judgment_of_the_directory() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let scratch = crate::paths::tests::Scratch::new("parent-leaf");
    let private = scratch.0.join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(private.join("inner"))
        .expect("the directories are made");
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))
        .expect("the mode is set");
    let me = crate::ownership::real_uid();
    let path = private.join("inner/..");
    let judged = |parent_mode| {
        let entries = Shifted {
            device: 0,
            inode: 0,
            parent_mount: 7,
            parent_mode,
            link_owner: None,
        };
        let confirm = |walk, mount| {
            super::judgment(path.clone(), me, Mapping::Whole, walk, mount, |last| {
                let found = status_of(last);
                assert_eq!(found.mode & 0o7777, 0o700);
                Ok(Some((found, Some(7))))
            })
        };
        let listing = || Some(mount_line(7, "rw").into_bytes());
        super::finish_walk(
            Some(&scratch.0),
            &path,
            me,
            Mapping::Whole,
            &entries,
            (|| None, listing, confirm),
        )
    };
    assert_eq!(judged(None), Ok(path.clone()));
    assert_eq!(judged(Some(0o40700)), Ok(path.clone()));
    assert_eq!(judged(Some(0o41777)), Ok(path.clone()));
    assert_eq!(
        judged(Some(0o40777)),
        Err(Unusable::Exposed {
            parent: path.clone(),
            at: path.clone(),
            exposure: Exposure::Writable,
        })
    );
}

/// `Asked` delegates to `entries`. `asked` counts `open` calls for `name`, failed ones
/// included.
struct Asked<'a, E> {
    entries: &'a E,
    name: &'a str,
    asked: std::cell::Cell<usize>,
}

impl<E: Entries> Entries for Asked<'_, E> {
    type Held = E::Held;

    fn open(&self, above: Option<&E::Held>, name: &std::ffi::OsStr) -> std::io::Result<E::Held> {
        if name == self.name {
            self.asked.set(self.asked.get() + 1);
        }
        self.entries.open(above, name)
    }

    fn status(&self, held: &E::Held) -> std::io::Result<Status> {
        self.entries.status(held)
    }

    fn mount(&self, held: &E::Held) -> std::io::Result<Option<u64>> {
        self.entries.mount(held)
    }

    fn procfs(&self, entry: &E::Held) -> std::io::Result<bool> {
        self.entries.procfs(entry)
    }

    fn target(&self, link: &E::Held) -> std::io::Result<std::path::PathBuf> {
        self.entries.target(link)
    }
}

#[test]
fn a_directory_read_as_writable_at_a_parent_step_refuses_a_name_and_opens_a_parent_step() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("parent-writable");
    let private = scratch.0.join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(private.join("inner"))
        .expect("the directories are made");
    let me = crate::ownership::real_uid();
    let walk = |path: &str, parent_mode| {
        let shifted = Shifted {
            device: 0,
            inode: 0,
            parent_mount: 7,
            parent_mode,
            link_owner: None,
        };
        let entries = Asked {
            entries: &shifted,
            name: "absent",
            asked: std::cell::Cell::new(0),
        };
        let listing = || Some(mount_line(7, "rw").into_bytes());
        let walk = walked(
            Some(&scratch.0),
            &private.join(path),
            me,
            Mapping::Whole,
            &entries,
            listing,
        );
        (walk, entries.asked.get())
    };
    let above = status_of(&scratch.0);
    assert_eq!(above.mode & 0o1022, 0, "{:o}", above.mode);
    for mode in [None, Some(0o40700), Some(0o41777)] {
        assert_eq!(
            walk("inner/../inner", mode),
            (Ok(reached(&private.join("inner"))), 0),
            "{mode:?}"
        );
        assert_eq!(
            walk("inner/../absent", mode),
            (Ok(Walk::Missing(private.join("absent"), Gap::Absent)), 1),
            "{mode:?}"
        );
        assert_eq!(
            walk("inner/../..", mode),
            (Ok(reached(&scratch.0)), 0),
            "{mode:?}"
        );
    }
    let refused = || Ok(Walk::Foreign(private.clone(), Exposure::Writable));
    for path in ["inner/../inner", "inner/../absent"] {
        assert_eq!(walk(path, Some(0o40777)), (refused(), 0), "{path}");
    }
    assert_eq!(
        walk("inner/../..", Some(0o40777)).0,
        Ok(Walk::Reached {
            device: above.device,
            inode: above.inode,
            owner: above.owner,
            mode: above.mode | 0o022,
        })
    );
}

/// The holder reads mode 0700 at its own open. A `..` step reads it again ahead of the lookup of
/// a link in it, fresh in the first path and held from an earlier lookup in the second. The
/// refusal needs both a group write bit in that second read and a link of another account.
#[test]
fn a_holder_s_write_bits_read_at_a_parent_step_reach_the_owner_test_of_a_link_in_it() {
    use std::os::unix::fs::{DirBuilderExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("parent-holder");
    let holder = scratch.0.join("holder");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(holder.join("inner"))
        .expect("the directories are made");
    let link = holder.join("link");
    symlink("inner", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let other = if me == 4242 { 4243 } else { 4242 };
    let walk = |path: &str, parent_mode, link_owner| {
        let entries = Shifted {
            device: 0,
            inode: 0,
            parent_mount: 7,
            parent_mode,
            link_owner,
        };
        let listing = || Some(mount_line(7, "rw").into_bytes());
        walked(
            Some(&scratch.0),
            &holder.join(path),
            me,
            Mapping::Whole,
            &entries,
            listing,
        )
    };
    let passed = || Ok(reached(&holder.join("inner")));
    let refused = || Ok(Walk::Foreign(link.clone(), Exposure::Linked));
    for path in ["inner/../link", "link/../link"] {
        assert_eq!(walk(path, Some(0o41770), Some(other)), refused(), "{path}");
        assert_eq!(walk(path, Some(0o40700), Some(other)), passed(), "{path}");
        assert_eq!(walk(path, None, Some(other)), passed(), "{path}");
        assert_eq!(walk(path, Some(0o41770), None), passed(), "{path}");
    }
}

#[test]
fn a_path_through_more_entries_than_the_walk_holds_is_refused_at_the_first_entry_past_them() {
    use std::os::unix::fs::DirBuilderExt;

    let scratch = crate::paths::tests::Scratch::new("held-bound");
    let fits = super::HELD - scratch.0.components().count();
    let mut deep = scratch.0.clone();
    deep.extend(std::iter::repeat_n("d", fits + 1));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&deep)
        .expect("the directories are made");
    let last = deep.parent().expect("the path has a parent");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let walk = |path: &std::path::Path| {
        let counted = Counted::default();
        let listing = || Some(mounts.clone().into_bytes());
        let walk = walked(
            Some(&scratch.0),
            path,
            me,
            Mapping::Whole,
            &&counted,
            listing,
        );
        (walk, counted.held.get(), counted.opened.get())
    };
    assert_eq!(walk(last), (Ok(reached(last)), 0, super::HELD));
    let refused = format!(
        "{}: the scratch path leads through more than 256 entries, the most one walk holds; set TMPDIR to a directory on a shorter path",
        deep.display()
    );
    assert_eq!(walk(&deep), (Err(Unusable::Fault(refused)), 0, super::HELD));
}

#[test]
fn a_name_looked_up_again_in_one_directory_resolves_to_the_entry_the_walk_holds() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = crate::paths::tests::Scratch::new("held-again");
    for directory in ["p", "private"] {
        std::fs::create_dir(scratch.0.join(directory)).expect("the directory is made");
        let only = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(scratch.0.join(directory), only).expect("the mode is set");
    }
    let private = scratch.0.join("private");
    let path = scratch.0.join("p/../".repeat(300)).join("private");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let counted = Counted::default();
    let listing = || Some(mounts.clone().into_bytes());
    let walk = walked(
        Some(&scratch.0),
        &path,
        me,
        Mapping::Whole,
        &&counted,
        listing,
    );
    assert_eq!(walk, Ok(reached(&private)));
    let entries = scratch.0.components().count() + 3;
    assert_eq!((counted.held.get(), counted.opened.get()), (0, entries));
}

#[cfg(target_os = "linux")]
#[test]
fn the_mount_id_request_requires_its_mask_bit_and_probes_syscall_availability() {
    use std::collections::VecDeque;
    use std::io;
    let error = |errno| Err(io::Error::from_raw_os_error(errno));
    let flags = libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC;
    let held = 41;
    let request = (held, Some(c""), flags, libc::STATX_MNT_ID);
    let availability = (libc::AT_FDCWD, None, 0, 0);
    let result = |reads: Vec<_>| {
        let mut reads = VecDeque::from(reads);
        let answer = super::mount_id_with(held, |dir, name, flags, mask| {
            let (next, reply) = reads.pop_front().expect("the call is expected");
            assert_eq!((dir, name, flags, mask), next);
            reply
        });
        assert!(reads.is_empty());
        answer.map_err(|error| error.raw_os_error())
    };
    for (mask, id) in [
        (libc::STATX_MNT_ID, Some(7)),
        (libc::STATX_INO, None),
        (0, None),
    ] {
        // SAFETY: all-zero bytes are valid for the integer fields of statx.
        let mut found: libc::statx = unsafe { std::mem::zeroed() };
        found.stx_mask = mask;
        found.stx_mnt_id = 7;
        assert_eq!(result(vec![(request, Ok(found))]), Ok(id));
    }
    assert_eq!(
        result(vec![
            (request, error(libc::ENOSYS)),
            (availability, error(libc::ENOSYS))
        ]),
        Ok(None)
    );
    assert_eq!(
        result(vec![
            (request, error(libc::ENOSYS)),
            (availability, error(libc::EFAULT))
        ]),
        Err(Some(libc::ENOSYS))
    );
    for errno in [libc::EPERM, libc::EACCES, libc::EIO] {
        assert_eq!(result(vec![(request, error(errno))]), Err(Some(errno)));
    }
    let root = held_at(
        ["/proc", "/"]
            .into_iter()
            .map(std::path::Path::new)
            .find(|path| path.is_dir())
            .expect("the root is a directory"),
    );
    let entry = std::os::fd::AsRawFd::as_raw_fd(&root.file);
    let probe = |dir| {
        super::statx(dir, None, 0, 0)
            .err()
            .and_then(|error| error.raw_os_error())
    };
    let read = super::statx(entry, Some(c""), flags, libc::STATX_MNT_ID);
    let through =
        super::mount_id(std::os::fd::AsFd::as_fd(&root.file)).map_err(|error| error.kind());
    match read {
        Ok(found) => {
            let id = (found.stx_mask & libc::STATX_MNT_ID != 0).then_some(found.stx_mnt_id);
            assert_eq!(
                through,
                Ok(id),
                "the wrapper returns the id of the kernel's answer"
            );
        }
        Err(error) if error.raw_os_error() == Some(libc::ENOSYS) => {
            let expected = match probe(libc::AT_FDCWD) {
                Some(libc::ENOSYS) => Ok(None),
                _ => Err(error.kind()),
            };
            assert_eq!(
                through, expected,
                "the kernel's answer at the working directory decides"
            );
        }
        Err(error) => assert_eq!(
            through,
            Err(error.kind()),
            "the wrapper returns the kernel's refusal"
        ),
    }
}

/// The directory open takes a directory and answers `ENOTDIR` for a regular file and for a link
/// to a directory, which it leaves unfollowed. The probe returns each of the three as itself.
#[cfg(target_os = "linux")]
#[test]
fn the_directory_open_refuses_a_file_and_a_link_that_the_probe_returns_as_themselves() {
    use super::Open::{Directory, Probe};
    use std::os::unix::ffi::OsStrExt;

    let scratch = crate::paths::tests::Scratch::new("open-kinds");
    let at = |name: &str| scratch.0.join(name);
    std::fs::create_dir(at("directory")).expect("the directory is made");
    std::fs::write(at("file"), "").expect("the file is written");
    std::os::unix::fs::symlink("directory", at("link")).expect("the link is made");
    let open = |name: &str, kind| {
        let path = std::ffi::CString::new(at(name).as_os_str().as_bytes()).expect("no NUL");
        super::opened(None, &path, kind)
            .map(|entry| {
                let entry = std::fs::File::from(entry);
                Status::of(&entry.metadata().expect("the status reads"))
            })
            .map_err(|error| error.raw_os_error())
    };
    let found =
        |name: &str| Status::of(&std::fs::symlink_metadata(at(name)).expect("the status reads"));
    let kinds = ["directory", "file", "link"].map(|name| found(name).kind);
    assert_eq!(
        kinds,
        [
            super::Kind::Directory,
            super::Kind::Other,
            super::Kind::Link
        ]
    );
    assert_eq!(open("directory", Directory), Ok(found("directory")));
    for name in ["file", "link"] {
        assert_eq!(open(name, Directory), Err(Some(libc::ENOTDIR)), "{name}");
    }
    for name in ["directory", "file", "link"] {
        assert_eq!(open(name, Probe), Ok(found(name)), "{name}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_entry_open_uses_the_probe_only_after_enotdir() {
    use super::Open::{Directory, Probe};
    let scratch = crate::paths::tests::Scratch::new("entry-open");
    let (directory, file) = (scratch.0.join("directory"), scratch.0.join("file"));
    std::fs::create_dir(&directory).expect("the directory is made");
    std::fs::write(&file, "").expect("the file is written");
    for (errno, probed) in [
        (None, &file),
        (Some(libc::ENOTDIR), &file),
        (Some(libc::ENOTDIR), &directory),
        (Some(libc::EACCES), &file),
        (Some(libc::ENOENT), &file),
    ] {
        let mut calls = Vec::new();
        let answer = super::directory_or_entry(|kind| {
            calls.push(kind);
            match (kind, errno) {
                (Directory, Some(errno)) => Err(std::io::Error::from_raw_os_error(errno)),
                (Directory, None) => held(&directory).map(|entry| entry.file),
                (_, _) => {
                    let path = std::ffi::CString::new(probed.as_os_str().as_encoded_bytes())
                        .expect("the path holds no NUL");
                    super::opened(None, &path, kind).map(std::fs::File::from)
                }
            }
        });
        let (expected, actions) = match (errno, probed == &directory) {
            (None, _) => (Ok((status_of(&directory), Directory)), vec![Directory]),
            (Some(libc::ENOTDIR), false) => (Ok((status_of(&file), Probe)), vec![Directory, Probe]),
            (Some(libc::ENOTDIR), true) => (Err(None), vec![Directory, Probe]),
            (Some(errno), _) => (Err(Some(errno)), vec![Directory]),
        };
        let found = answer
            .and_then(|entry| Kernel.status(&entry).map(|status| (status, entry.opened)))
            .map_err(|error| error.raw_os_error());
        assert_eq!((found, calls), (expected, actions));
    }
}

/// `Untriggered` reads through [`Kernel`]. Its open of the name in the field answers the attempt
/// that asks for a directory with `ENOTDIR`, as a lookup does at an automount point whose mount
/// request ended with that error, and takes the kernel's answer for the fallback.
#[cfg(target_os = "linux")]
struct Untriggered<'a>(&'a str);

#[cfg(target_os = "linux")]
impl Entries for Untriggered<'_> {
    type Held = Held;

    fn open(&self, above: Option<&Held>, name: &std::ffi::OsStr) -> std::io::Result<Held> {
        use std::os::fd::AsFd;
        use std::os::unix::ffi::OsStrExt;
        let text = std::ffi::CString::new(name.as_bytes())?;
        let above = above.map(|above| above.file.as_fd());
        super::directory_or_entry(|kind| match kind {
            super::Open::Directory if name == self.0 => {
                Err(std::io::Error::from_raw_os_error(libc::ENOTDIR))
            }
            kind => super::opened(above, &text, kind).map(std::fs::File::from),
        })
    }

    fn status(&self, held: &Held) -> std::io::Result<Status> {
        Kernel.status(held)
    }

    fn mount(&self, held: &Held) -> std::io::Result<Option<u64>> {
        Kernel.mount(held)
    }

    fn procfs(&self, entry: &Held) -> std::io::Result<bool> {
        Kernel.procfs(entry)
    }

    fn target(&self, link: &Held) -> std::io::Result<std::path::PathBuf> {
        Kernel.target(link)
    }
}

/// Both arms answer the directory attempt on the path's last name with `ENOTDIR`. In the first
/// the fallback returns the directory `leaf`, whose device, inode and mount the final
/// resolution of the path reports too, and the open is a fault. In the control the fallback
/// returns a link, and the walk follows it to `leaf`.
#[cfg(target_os = "linux")]
#[test]
fn a_directory_from_the_fallback_open_is_a_fault_and_a_link_from_it_is_followed() {
    use std::os::unix::fs::{DirBuilderExt, symlink};

    let scratch = crate::paths::tests::Scratch::new("fallback-kind");
    let (leaf, link) = (scratch.0.join("leaf"), scratch.0.join("link"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&leaf)
        .expect("the directory is made");
    symlink("leaf", &link).expect("the link is made");
    let me = crate::ownership::real_uid();
    let mounts = listing(&scratch.0);
    let judged = |path: &std::path::Path, name: &str| {
        let confirm = |walk, mount| {
            super::judgment(
                path.to_path_buf(),
                me,
                Mapping::Whole,
                walk,
                mount,
                super::resolved,
            )
        };
        super::finish_walk(
            Some(&scratch.0),
            path,
            me,
            Mapping::Whole,
            &Untriggered(name),
            (|| None, || Some(mounts.clone().into_bytes()), confirm),
        )
    };
    assert_eq!(judged(&link, "link"), Ok(link.clone()));
    assert_eq!(judged(&leaf, "absent"), Ok(leaf.clone()));
    let (last, mount) = super::resolved(&leaf)
        .expect("the final open succeeds")
        .expect("the directory stands");
    assert_eq!((last, mount), (status_of(&leaf), mount_of(&leaf)));
    assert_eq!(
        judged(&leaf, "leaf"),
        Err(Unusable::Fault(format!(
            "{}: the open that asks for a directory answered ENOTDIR for a directory, as a \
             failed automount does",
            leaf.display()
        )))
    );
}

#[test]
fn the_path_backend_keeps_the_status_of_the_actual_parent_lookup() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
    let scratch = crate::paths::tests::Scratch::new("by-path");
    let at = |name: &str| scratch.0.join(name);
    let private = std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(at("real/dir/leaf"));
    private.expect("the directories are made");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(at("base"))
        .expect("the directory is made");
    symlink("../real/dir", at("base/alias")).expect("the link is made");
    symlink("loop", at("loop")).expect("the loop is made");
    let parent = super::ByPath
        .open(None, at("base/alias").as_os_str())
        .expect("the link is read");
    let actual = super::ByPath
        .open(Some(&parent), "..".as_ref())
        .expect("the parent is read");
    assert_eq!(actual.0, at("base"));
    assert_eq!(actual.1, status_of(&at("real")));
    assert_ne!(actual.1.identity(), status_of(&at("base")).identity());
    let me = crate::ownership::real_uid();
    let walk = |path: &std::path::Path| {
        walked(
            Some(&scratch.0),
            path,
            me,
            Mapping::Whole,
            &super::ByPath,
            || None,
        )
    };
    assert_eq!(
        walk(&at("base/alias/../dir/leaf")),
        Ok(reached(&at("real/dir/leaf")))
    );
    assert_eq!(walk("/..".as_ref()), Ok(reached("/".as_ref())));
    assert_eq!(
        walk(&at("real/missing")),
        Ok(Walk::Missing(at("real/missing"), Gap::Absent))
    );
    std::fs::write(at("file"), "").expect("the file is made");
    assert_eq!(
        walk(&at("file/leaf")),
        Ok(Walk::Missing(at("file"), Gap::Other))
    );
    assert_eq!(
        walk(&at("loop")),
        Ok(Walk::Missing(at("loop"), Gap::Looped))
    );
    std::fs::set_permissions(at("real"), std::fs::Permissions::from_mode(0o777))
        .expect("the mode is set");
    assert_eq!(
        walk(&at("real/dir")),
        Ok(Walk::Foreign(at("real"), Exposure::Writable))
    );
}

#[test]
fn final_confirmation_checks_the_mount_id_and_can_only_veto_a_safe_status() {
    use super::Kind;
    use std::path::PathBuf;
    let parent = PathBuf::from("/parent");
    let walked = Status {
        kind: Kind::Directory,
        owner: 1000,
        mode: 0o700,
        device: 2,
        inode: 3,
    };
    let run = |held: Option<u64>, id: Option<u64>, found: Status| {
        let walk = Ok(Walk::Reached {
            device: 2,
            inode: 3,
            owner: 1000,
            mode: 0o700,
        });
        super::judgment(parent.clone(), 1000, Mapping::Whole, walk, held, |_| {
            Ok(Some((found, id)))
        })
    };
    for id in [None, Some(7)] {
        assert_eq!(run(id, id, walked), Ok(parent.clone()));
    }
    for (first, last) in [(Some(7), Some(8)), (Some(7), None), (None, Some(7))] {
        let error = run(first, last, walked).expect_err("a differing mount is refused");
        assert_eq!(error, Unusable::Fault("/parent: the path resolves to another entry than the directory its names and links give".into()));
    }
    for (metadata, exposure) in [
        (
            Status {
                owner: 1001,
                ..walked
            },
            Exposure::Owned(1001),
        ),
        (
            Status {
                mode: 0o777,
                ..walked
            },
            Exposure::Writable,
        ),
    ] {
        assert_eq!(
            run(Some(7), Some(7), metadata),
            Err(Unusable::Exposed {
                parent: parent.clone(),
                at: parent.clone(),
                exposure,
            })
        );
    }
}

/// The final open returns a file's own status, and the confirmation refuses it by its kind:
/// the walk's result names the file's device, inode and mount in the first arm, so those three
/// match. The control hands the same confirmation two directories whose modes the fixture sets:
/// the confirmation accepts the directory of mode 0700 and rejects the one of mode 0775 as
/// writable.
#[cfg(target_os = "linux")]
#[test]
fn the_final_confirmation_refuses_a_path_whose_last_entry_is_no_directory() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let scratch = crate::paths::tests::Scratch::new("final-kind");
    let (file, directory) = (scratch.0.join("file"), scratch.0.join("directory"));
    let shared = scratch.0.join("shared");
    std::fs::write(&file, "").expect("the file is written");
    for (path, mode) in [(&directory, 0o700), (&shared, 0o775)] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .expect("the directory is made");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let me = crate::ownership::real_uid();
    let confirm = |path: &std::path::Path| {
        let (found, mount) = super::resolved(path)
            .expect("the final open succeeds")
            .expect("the entry stands");
        assert_eq!(found, status_of(path));
        let walk = Ok(Walk::Reached {
            device: found.device,
            inode: found.inode,
            owner: found.owner,
            mode: 0o700,
        });
        let judged = super::judgment(
            path.to_path_buf(),
            me,
            Mapping::Whole,
            walk,
            mount,
            super::resolved,
        );
        (found.kind, judged)
    };
    assert_eq!(
        confirm(&directory),
        (super::Kind::Directory, Ok(directory.clone()))
    );
    let writable = Unusable::Exposed {
        parent: shared.clone(),
        at: shared.clone(),
        exposure: Exposure::Writable,
    };
    assert_eq!(confirm(&shared), (super::Kind::Directory, Err(writable)));
    let refused = Unusable::Fault(format!(
        "{}: the path resolves to another entry than the directory its names and links give",
        file.display()
    ));
    assert_eq!(confirm(&file), (super::Kind::Other, Err(refused)));
}

#[test]
fn the_walk_uses_the_link_s_owner_in_a_sticky_holder_and_the_target_s_owner_afterward() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let scratch = crate::paths::tests::Scratch::new("held-independent-owners");
    let (holder, target) = (scratch.0.join("holder"), scratch.0.join("target"));
    for (path, mode) in [(&holder, 0o1777), (&target, 0o700)] {
        std::fs::create_dir(path).expect("the directory is made");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let link = holder.join("link");
    symlink("../target", &link).expect("the link is made");
    let identities = [&holder, &link, &target].map(|path| status_of(path).identity());
    let run = |user, ids: [u32; 3]| {
        let entries = Stubbed {
            mount: &|_| Some(Ok(None)),
            probe: &|_| Some(Ok(false)),
            owner: &|found| {
                identities
                    .iter()
                    .position(|&key| key == found.identity())
                    .map_or(user, |at| ids[at])
            },
        };
        walked(Some(&holder), &link, user, Mapping::Whole, &entries, || {
            None
        })
    };
    assert_eq!(
        run(1000, [1000, 1001, 0]),
        Ok(Walk::Foreign(link.clone(), Exposure::Linked))
    );
    assert_eq!(
        run(1000, [1001, 1000, 0]),
        Ok({
            let status = status_of(&target);
            Walk::Reached {
                device: status.device,
                inode: status.inode,
                owner: 0,
                mode: status.mode,
            }
        })
    );
    assert_eq!(
        run(1000, [0, 1000, 1001]),
        Ok(Walk::Foreign(target, Exposure::Owned(1001)))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_link_reader_keeps_full_targets_up_to_its_own_byte_bound() {
    let limit = super::LINK_TEXT_LIMIT;
    assert_eq!(limit, 65_536);
    let read = |length: usize| {
        super::walked_link(|scratch| {
            assert_eq!(scratch.len(), limit + 1);
            scratch[..length].fill(0xff);
            Ok(length)
        })
    };
    for length in [super::PATH_LIMIT, limit] {
        assert_eq!(
            read(length).expect("the full target fits"),
            vec![0xff; length]
        );
    }
    assert_eq!(
        read(limit + 1)
            .expect_err("a full buffer is refused")
            .raw_os_error(),
        Some(libc::ENAMETOOLONG)
    );
    let scratch = crate::paths::tests::Scratch::new("link-limit");
    let link = scratch.0.join("link");
    let made = [super::PATH_LIMIT - 1, 1023, 255]
        .into_iter()
        .find(|length| {
            let target = std::ffi::OsString::from("t".repeat(*length));
            std::os::unix::fs::symlink(target, &link).is_ok()
        });
    let length = made.expect("the filesystem takes a link of 255 bytes");
    let through = Kernel
        .target(&held_at(&link))
        .expect("the walk's reader takes the longest link the filesystem makes");
    assert_eq!(
        through.as_os_str().as_encoded_bytes(),
        "t".repeat(length).as_bytes(),
        "{length}"
    );
}

#[test]
fn the_scratch_directory_is_tmpdir_where_it_is_set_and_not_empty_and_tmp_otherwise() {
    use std::ffi::OsString;
    assert_eq!(super::chosen(None), OsString::from("/tmp"));
    assert_eq!(super::chosen(Some(OsString::new())), OsString::from("/tmp"));
    let set = OsString::from("/var/scratch");
    assert_eq!(super::chosen(Some(set.clone())), set);
}

/// The directory `a` stands on the mount 7, and `b` below it with its `leaf` on the mount 8. The walk
/// reads the listing once at each crossing, in the order of the path. A listing at the second crossing
/// that marks the mount 8 or lacks it ends the walk at `b`, with `b` opened, its status unread and
/// `leaf` unopened. The control passes both mounts at both crossings and reaches `leaf`.
#[test]
fn each_mount_the_walk_crosses_to_is_judged_at_its_own_crossing() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = crate::paths::tests::Scratch::new("held-two-crossings");
    let b = scratch.0.join("a").join("b");
    let leaf = b.join("leaf");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&leaf)
        .expect("the directories are made");
    let me = crate::ownership::real_uid();
    let both = [mount_line(7, "rw"), mount_line(8, "rw")].concat();
    let through_a = scratch.0.components().count() + 1;
    let run = |at_second: &str| {
        let counted = Counted {
            fixed_mount: Some(7),
            own_mounts: vec![(status_of(&b), 8), (status_of(&leaf), 8)],
            ..Counted::default()
        };
        let crossings = std::cell::RefCell::new(Vec::new());
        let answer = super::finish_walk(
            Some(&scratch.0),
            &leaf,
            me,
            Mapping::Whole,
            &&counted,
            (
                || {
                    crossings.borrow_mut().push(counted.opened.get());
                    let first = crossings.borrow().len() == 1;
                    let listed = if first { both.as_str() } else { at_second };
                    Some(listed.as_bytes().to_vec())
                },
                || Some(both.clone().into_bytes()),
                |result, _| result,
            ),
        );
        (
            answer,
            crossings.into_inner(),
            (counted.opened.get(), counted.statuses.get()),
        )
    };
    let two = vec![through_a, through_a + 1];
    for (second, exposure) in [
        (
            [mount_line(7, "rw"), mount_line(8, "rw,idmapped")].concat(),
            Exposure::Mapped,
        ),
        (mount_line(7, "rw"), Exposure::Unlisted),
    ] {
        assert_eq!(
            run(&second),
            (
                Ok(Walk::Foreign(b.clone(), exposure)),
                two.clone(),
                (through_a + 1, through_a)
            ),
            "{second:?}"
        );
    }
    assert_eq!(
        run(&both),
        (Ok(reached(&leaf)), two, (through_a + 2, through_a + 2))
    );
}

/// The directory `mnt` and the `leaf` below it stand on the mount 7, which the walk reads first at
/// `mnt`. Each arm gives the walk one listing at that crossing and one after its last open, and
/// counts the opens: the walk has opened `leaf`, the one entry below the mount's first, only where
/// the count passes the entries down to `mnt`. A crossing listing that marks the mount or lacks
/// it ends the walk at `mnt` with no open below it and with the status of `mnt` unread, so the
/// mount's filesystem is asked for nothing. A mount whose line the final listing alone
/// refuses, as one whose line changed behind the crossing, is refused with `leaf` opened. With
/// no listing at the crossing the mount is left to the final listing.
#[test]
fn a_mount_the_crossing_listing_refuses_or_lacks_has_no_entry_opened_below_it() {
    use std::os::unix::fs::DirBuilderExt;
    let scratch = crate::paths::tests::Scratch::new("held-early-refusal");
    let parent = scratch.0.join("mnt");
    let leaf = parent.join("leaf");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&leaf)
        .expect("the directories are made");
    let me = crate::ownership::real_uid();
    let ordinary = mount_line(7, "rw");
    let mapped = mount_line(7, "rw,idmapped");
    let through_parent = scratch.0.components().count() + 1;
    let run = |at_crossing: Option<&str>, last: &str| {
        let counted = Counted {
            fixed_mount: Some(7),
            ..Counted::default()
        };
        let read = std::cell::Cell::new(None);
        let crossings = std::cell::RefCell::new(Vec::new());
        let answer = super::finish_walk(
            Some(&scratch.0),
            &leaf,
            me,
            Mapping::Whole,
            &&counted,
            (
                || {
                    crossings.borrow_mut().push(counted.opened.get());
                    at_crossing.map(|listed| listed.as_bytes().to_vec())
                },
                || {
                    read.set(Some(counted.held.get()));
                    Some(last.as_bytes().to_vec())
                },
                |result, _| result,
            ),
        );
        assert_eq!(read.get(), Some(counted.opened.get()));
        assert_eq!(counted.held.get(), 0);
        let ended_at = usize::from(counted.opened.get() == through_parent);
        assert_eq!(
            counted.statuses.get() + ended_at,
            counted.opened.get(),
            "the walk reads the status of each entry it opened but the one it ended at"
        );
        (answer, counted.opened.get(), crossings.into_inner())
    };
    let at_parent = vec![through_parent];
    let refused = |exposure| Ok(Walk::Foreign(parent.clone(), exposure));
    for (at_crossing, last, exposure) in [
        (mapped.as_str(), ordinary.as_str(), Exposure::Mapped),
        (mapped.as_str(), mapped.as_str(), Exposure::Mapped),
        ("", ordinary.as_str(), Exposure::Unlisted),
        ("", "", Exposure::Unlisted),
    ] {
        assert_eq!(
            run(Some(at_crossing), last),
            (refused(exposure), through_parent, at_parent.clone()),
            "{at_crossing:?} {last:?}: the walk ends at the mount's first entry"
        );
    }
    let passed = || Ok(reached(&leaf));
    assert_eq!(
        run(Some(&ordinary), &ordinary),
        (passed(), through_parent + 1, at_parent.clone())
    );
    assert_eq!(
        run(Some(&ordinary), &mapped),
        (
            refused(Exposure::Mapped),
            through_parent + 1,
            at_parent.clone()
        ),
        "the final listing alone refuses the mount, with the entry below it opened"
    );
    assert_eq!(
        run(Some(&ordinary), ""),
        (
            refused(Exposure::Unlisted),
            through_parent + 1,
            at_parent.clone()
        )
    );
    assert_eq!(
        run(None, &ordinary),
        (passed(), through_parent + 1, at_parent.clone()),
        "no listing at the crossing leaves the mount to the final listing"
    );
    assert_eq!(
        run(None, &mapped),
        (refused(Exposure::Mapped), through_parent + 1, at_parent)
    );
}

/// One record of `git ls-tree -z`: a mode, a kind and a full object id, a tab, the path and a NUL.
fn record(mode: &str, kind: &str, path: &str) -> String {
    format!("{mode} {kind} {}\t{path}\0", "a".repeat(40))
}

const LEDGER: &str = "chaos/ledger.json";

/// The empty base report stands only for a listing of the ledger alone as a regular file. A
/// record at [`VALIDATOR`] of any kind, a ledger of another kind and an empty listing each leave
/// the base's own run to decide.
#[test]
fn only_a_listing_of_the_ledger_alone_as_a_regular_file_predates_the_validator() {
    let regular = record("100644", "blob", LEDGER);
    assert_eq!(predates_validator(&regular, LEDGER), Ok(true));
    assert_eq!(
        predates_validator(&record("100755", "blob", LEDGER), LEDGER),
        Ok(true)
    );
    for root in [
        record("100644", "blob", VALIDATOR),
        record("120000", "blob", VALIDATOR),
        record("040000", "tree", VALIDATOR),
        record("160000", "commit", VALIDATOR),
    ] {
        assert_eq!(
            predates_validator(&format!("{regular}{root}"), LEDGER),
            Ok(false)
        );
        assert_eq!(
            predates_validator(&format!("{root}{regular}"), LEDGER),
            Ok(false)
        );
        assert_eq!(predates_validator(&root, LEDGER), Ok(false));
    }
    for ledger in [
        record("120000", "blob", LEDGER),
        record("040000", "tree", LEDGER),
        record("160000", "commit", LEDGER),
    ] {
        assert_eq!(predates_validator(&ledger, LEDGER), Ok(false));
    }
    assert_eq!(predates_validator("", LEDGER), Ok(false));
}

/// A listing cut short of its last NUL, a record of another form or path, and a path listed
/// twice each refuse the listing, so none of them reads as a tree without the validator.
#[test]
fn a_truncated_malformed_or_repeated_record_refuses_the_listing() {
    let regular = record("100644", "blob", LEDGER);
    let id = "a".repeat(40);
    let cut = "the listing ends short of a record's NUL";
    for listing in [&regular[..regular.len() - 1], "100644 blob", "\n"] {
        assert_eq!(predates_validator(listing, LEDGER), Err(cut.to_owned()));
    }
    for malformed in [
        String::new(),
        LEDGER.to_owned(),
        format!("100644 blob {id} {LEDGER}"),
        format!("100644 blob {}\t{LEDGER}", &id[..39]),
        format!("100644 blob {}\t{LEDGER}", id.to_uppercase()),
        format!("100644 tree {id}\t{LEDGER}"),
        format!("100600 blob {id}\t{LEDGER}"),
        format!("040000 blob {id}\t{LEDGER}"),
        format!("100644  blob {id}\t{LEDGER}"),
        format!("100644 blob {id}\t{LEDGER}/"),
        format!("100644 blob {id}\tchaos"),
        format!("100644 blob {id}\t{LEDGER}\t"),
        format!("100644 blob {id}\t\"{LEDGER}\""),
    ] {
        assert_eq!(
            predates_validator(&format!("{regular}{malformed}\0"), LEDGER),
            Err(format!("unexpected record {malformed:?}")),
        );
    }
    for path in [LEDGER, VALIDATOR] {
        let twice = record("100644", "blob", path).repeat(2);
        assert_eq!(
            predates_validator(&format!("{regular}{twice}"), LEDGER),
            Err(format!("two records of {path}"))
        );
    }
}

/// How a caller of [`removals`] ends a row over a worktree with one failed check: the
/// environment of Git, the worktree as it was added and the writer of its lines.
#[cfg(target_os = "linux")]
type Cleanup = fn(
    &crate::environ::Environ,
    &super::Worktree,
    &dyn Fn(&str) -> Result<(), u8>,
) -> Result<Vec<String>, u8>;

/// `held_to_its_device` lays a repository with a worktree in which a check left a file, and runs
/// `cleanup` on it five times. A mount needs a privilege that the suite does not ask for, so the first
/// two runs state the device of `/proc` in the place of a mounted entry's, of the worktree and of the
/// directory that Git keeps for it: the worktree stays whole
/// and registered, one line names it and the entry, and the check's failure is still the one
/// result, so the exit is the checks'. The others state the directory as it was made. The worktree
/// stays in the same way where it holds an entry whose device cannot be read, and where it was
/// moved and a link left at its name, through which Git's removal would empty it. Behind both the
/// worktree and its registration go, with no line. The worktree's name holds a blank, so the line's
/// command is held to take it as one word.
#[cfg(target_os = "linux")]
fn held_to_its_device(cleanup: Cleanup) {
    use crate::measurement_frame::tracked_tree::{commit, environ, git};
    use std::os::unix::fs::MetadataExt;
    let _unsignalled = super::super::cancel::tests::serial();
    let scratch = crate::paths::tests::Scratch::new("pre-push-devices");
    let [top, tree] = ["top", "a tree"].map(|name| scratch.0.join(name));
    std::fs::create_dir(&top).expect("the repository's directory is made");
    let place = tree.to_str().expect("a scratch path is UTF-8");
    git(&top, &["init", "--quiet"]);
    commit(&top, "a tip");
    git(&top, &["worktree", "add", "--quiet", "--detach", place]);
    let planted = tree.join("planted");
    std::fs::write(&planted, "a file of a check").expect("the check's file is written");
    let mut environ = environ();
    crate::environ::set(&mut environ, "GIT_DIR", top.join(".git").into());
    let device = |path: &std::path::Path| std::fs::metadata(path).expect("a status").dev();
    let registered = || {
        let listed = git(&top, &["worktree", "list", "--porcelain"]).stdout;
        let listed = String::from_utf8_lossy(&listed);
        listed.matches("worktree ").count() == 2
    };
    let ended = |added: &super::Worktree| {
        let lines = std::cell::RefCell::new(Vec::new());
        let say = |line: &str| {
            lines.borrow_mut().push(line.to_owned());
            Ok(())
        };
        let result = cleanup(&environ, added, &say);
        assert_eq!(result, Ok(vec!["a failed check".to_owned()]));
        (planted.is_file(), registered(), lines.into_inner())
    };
    let quoted = crate::shell::join([&crate::text::Text::from(place)]);
    let stays = |since: &str| {
        format!(
            "pre-push: 0123456789ab: the worktree {place} stays, since {since}; once no process of a \
             check runs in it, nothing is mounted in it or in the directory that Git keeps for it, \
             both are the directories that were made, and the worktree's .git and that directory's \
             gitdir lead to each other, remove it with git worktree remove --force --force -- \
             {quoted}"
        )
    };
    let made = super::super::devices::Made::at(tree.clone()).expect("the worktree's status");
    let mut added = super::Worktree::new(made);
    let read = added.registered().map_err(|unread| unread.to_string());
    read.expect("Git names the directory that it keeps");
    let mounted = |entry: &std::path::Path| {
        stays(&format!(
            "{} stands on another file system, whose files the removal would take",
            entry.display()
        ))
    };
    let own = std::mem::replace(&mut added.tree.device, device("/proc".as_ref()));
    assert_eq!(ended(&added), (true, true, vec![mounted(&tree)]));
    added.tree.device = own;
    let kept = added.registration.get_mut().expect("it is read");
    let own = std::mem::replace(&mut kept.device, device("/proc".as_ref()));
    let kept = kept.path.clone();
    assert_eq!(ended(&added), (true, true, vec![mounted(&kept)]));
    assert!(kept.join("gitdir").is_file(), "the removal took a file");
    added.registration.get_mut().expect("it is read").device = own;
    let deep = super::super::devices::tests::unread(&tree);
    let (left, listed, lines) = ended(&added);
    assert_eq!((left, listed, lines.len()), (true, true, 1), "{lines:?}");
    let cut = |line: &str| {
        let (ahead, behind) = line.split_once(&format!("{}/", deep.display()))?;
        let (_, behind) = behind.split_once(" cannot")?;
        Some(format!("{ahead}ENTRY cannot{behind}"))
    };
    let unread = "ENTRY cannot be read: File name too long (os error 36)";
    assert_eq!(cut(&lines[0]), Some(stays(unread)), "{lines:?}");
    std::fs::remove_dir_all(deep).expect("the entry that cannot be read is taken away");
    let aside = scratch.0.join("aside");
    std::fs::rename(&tree, &aside).expect("the worktree moves");
    std::os::unix::fs::symlink(&aside, &tree).expect("a link is left at its name");
    let linked = stays(&format!(
        "another entry stands at {place} than the directory that was made there, and the removal \
         would take what that name leads to"
    ));
    assert_eq!(ended(&added), (true, true, vec![linked]));
    std::fs::remove_file(&tree).expect("the link is taken away");
    std::fs::rename(&aside, &tree).expect("the worktree moves back");
    assert_eq!(ended(&added), (false, false, vec![]));
    assert!(!tree.exists(), "the worktree's directory is removed");
}

/// The worktree of a tip, in which any commit's code ran, is removed on its own file system
/// alone: the end of `run_checks`, by `swept`. The case refuses a cleanup that asks no device
/// and one that asks it behind Git's removal.
#[cfg(target_os = "linux")]
#[test]
fn a_tip_s_worktree_with_an_entry_of_another_device_stays_and_the_checks_decide_the_exit() {
    held_to_its_device(|environ, added, say| {
        let tip = crate::text::Text::from("0123456789abcdef");
        let (remove, clear) = removals(environ, added, &tip);
        let ran = Ok((vec!["a failed check".to_owned()], None));
        swept(ran, &added.tree.path, &tip, say, remove, clear, &|| ())
    });
}

/// The worktree of a base commit, in which a compared row ran, is held to the same rule: the end
/// of `base_results`, by `cleared`.
#[cfg(target_os = "linux")]
#[test]
fn a_base_s_worktree_with_an_entry_of_another_device_stays_and_the_checks_decide_the_exit() {
    held_to_its_device(|environ, added, say| {
        let base = crate::text::Text::from("0123456789abcdef");
        let (remove, clear) = removals(environ, added, &base);
        let ran = Ok(vec!["a failed check".to_owned()]);
        cleared(ran, &added.tree.path, &base, say, remove, clear, || ())
    });
}

/// The one line that says why a worktree stays names an entry of it, and a name can hold a line feed
/// or another control character: each stands in the line as its escape, whatever the reason.
#[test]
fn an_entry_s_name_leaves_the_reason_one_line() {
    use super::super::devices::Stray;
    let named = || std::path::PathBuf::from("tree/a\nb\tc");
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    for stray in [
        Stray::Crossed(named()),
        Stray::Moved(named()),
        Stray::Gone(named()),
        Stray::Parted(named(), named()),
        Stray::Unread(crate::ownership::PathError::new(&named(), denied)),
    ] {
        let reason = super::reason(&stray);
        assert!(!reason.contains(char::is_control), "{reason}");
        assert!(reason.contains("tree/a\\nb\\tc"), "{reason}");
    }
}

/// A worktree whose `.git` leads to another directory than the one that Git keeps for it stays. Its
/// line names the file and the path that it holds, says that the tool asked Git for no removal and
/// made none itself, and names no command: the case refuses a printer that gives such
/// a worktree the line of every other one, whose conditions all hold here. Both worktrees are
/// left whole. With the file as Git wrote it, the same question lets the removal run.
#[cfg(target_os = "linux")]
#[test]
fn a_worktree_whose_file_leads_elsewhere_stays_with_no_command_that_removes_it() {
    use crate::measurement_frame::tracked_tree::{commit, environ, git};
    let scratch = crate::paths::tests::Scratch::new("pre-push-parted-line");
    let [top, tree, other] = ["top", "tree", "other"].map(|name| scratch.0.join(name));
    std::fs::create_dir(&top).expect("the repository's directory is made");
    git(&top, &["init", "--quiet"]);
    commit(&top, "a tip");
    for place in [&tree, &other] {
        let place = place.to_str().expect("a scratch path is UTF-8");
        git(&top, &["worktree", "add", "--quiet", "--detach", place]);
    }
    let mut environ = environ();
    crate::environ::set(&mut environ, "GIT_DIR", top.join(".git").into());
    let made = super::super::devices::Made::at(tree.clone()).expect("the worktree's status");
    let added = super::Worktree::new(made);
    let read = added.registered().map(drop);
    read.map_err(|unread| unread.to_string())
        .expect("Git names the directory that it keeps");
    let tip = crate::text::Text::from("0123456789abcdef");
    let [link, theirs] = [&tree, &other].map(|worktree| worktree.join(".git"));
    let own = std::fs::read(&link).expect("the worktree's file reads");
    let named = std::fs::read_to_string(&theirs).expect("the other worktree's file reads");
    std::fs::write(&link, &named).expect("the file leads to the other worktree's directory");
    let named = tree.join(named.trim_start_matches("gitdir: ").trim_end());
    let (remove, _) = removals(&environ, &added, &tip);
    let (started, line) = remove();
    assert_eq!(
        (started, line),
        (
            true,
            Some(format!(
                "pre-push: 0123456789ab: the worktree {} stays, since {} no longer joins the \
                 worktree to the directory that Git keeps for it and names {}; the tool asked Git \
                 for no removal and made none itself: find out who wrote that file ahead of any \
                 removal by hand",
                tree.display(),
                link.display(),
                named.display()
            ))
        )
    );
    let whole = [&link, &theirs].map(|file| file.is_file());
    assert_eq!(whole, [true, true], "a removal ran");
    std::fs::write(&link, own).expect("the file is as Git wrote it");
    let (remove, _) = removals(&environ, &added, &tip);
    assert_eq!(remove(), (true, None));
    assert_eq!(
        [&tree, &other].map(|worktree| worktree.exists()),
        [false, true]
    );
}

/// The recursive removal of a worktree's directory asks nothing itself, so it takes nothing
/// where the question ahead of Git's removal was not asked: run alone, it leaves the directory
/// with its file.
#[cfg(target_os = "linux")]
#[test]
fn the_recursive_removal_takes_nothing_where_no_question_passed() {
    let scratch = crate::paths::tests::Scratch::new("pre-push-unasked");
    let planted = scratch.0.join("planted");
    std::fs::write(&planted, "a file of a check").expect("the check's file is written");
    let made = super::super::devices::Made::at(scratch.0.clone()).expect("its status");
    let added = super::Worktree::new(made);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let tip = crate::text::Text::from("0123456789abcdef");
    let (_, clear) = removals(&environ, &added, &tip);
    clear().expect("nothing is removed");
    assert!(planted.is_file(), "the removal took a file");
}

/// A look at the worktree's name that fails behind a removal that Git refused shows no removal: it is
/// the second removal's error, which the hook tells, and the directory stands. The way to the name is
/// a link to itself here, which no user passes.
#[cfg(target_os = "linux")]
#[test]
fn a_look_that_fails_behind_git_s_failed_removal_is_told() {
    let scratch = crate::paths::tests::Scratch::new("pre-push-unseen");
    let [way, aside] = ["way", "aside"].map(|name| scratch.0.join(name));
    std::fs::create_dir_all(way.join("tree")).expect("the directory is made");
    let made = super::super::devices::Made::at(way.join("tree")).expect("its status");
    let added = super::Worktree::new(made);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let tip = crate::text::Text::from("0123456789abcdef");
    let (remove, clear) = removals(&environ, &added, &tip);
    assert!(remove().1.is_some(), "the directory is no worktree of Git");
    std::fs::rename(&way, &aside).expect("the way moves");
    std::os::unix::fs::symlink(&way, &way).expect("a link takes its place");
    let looped = clear().map_err(|error| error.raw_os_error());
    assert_eq!(looped, Err(Some(libc::ELOOP)));
    assert!(aside.join("tree").is_dir());
}

/// [`VALIDATOR`] names the root of the tool the contract row starts: the checkout this binary was
/// built from holds a file there, and the file's stem is the tool's name with `_` for each `-`.
#[test]
fn the_validator_s_root_is_the_file_of_the_tool_the_contract_row_starts() {
    let name = Check::Contract.row().argv[2];
    assert_eq!(name, crate::tools::chaos_validate_contract::NAME);
    let root = std::path::Path::new(VALIDATOR);
    assert_eq!(
        root.file_name().and_then(std::ffi::OsStr::to_str),
        Some(format!("{}.rs", name.replace('-', "_")).as_str())
    );
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join(root).is_file(), "{VALIDATOR}");
    assert_eq!(Check::Contract.row().held, Some(LEDGER));
}
