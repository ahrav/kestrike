use std::cell::Cell;
use std::collections::VecDeque;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::binding::{
    BOOT, Check, Host, OwnerLock, Record, RecordStep, Recorded, Scripted, admitted_volume,
    controller_of, eio_on, moved,
};
use super::commands::within;
use super::commands_tests::{euid, listed};
use super::device::{
    Bound, QUEUE_SHORT, Sessions, Spdk, allows_no_iommu, arena, attachable, authorities, drawn,
    granted, held_dir, held_dir_with, initialized, limits, pooled, queued, refused_draw, started,
    taken_authorities, unmarked,
};
use super::measure::{
    Advance, Device, Standing, Untenured, advanced, as_admitted, held_to, marked, retired,
};
use super::measure_steps_tests::{freed, made_host};
use super::owner::{
    CLEARED, CellRig, Cut, ENGINE_BUDGET, KEEPING, KEPT, MARKED, Opened, RECORDS_REFUSED, RETIRING,
    Refused, Repeating, STAGED, Shape, Storages, UNANSWERED, admit_store, clean_stop,
    condemned_at_draw, cpus_of, drawn_behind_zero, identity, keep_store, open, recover_store,
    remove_store, remove_store_with, settle_store, store_absent, zero,
};
use super::owner_tests::{Scratch, own_uid, put, refreshed, scripted, shape};
use super::phases::{Bench, Plan, Runner, Stretch, five_phases};
use super::phases_tests::{TAPE, form, plan};
use super::record::Binding;
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use crate::failover::evidence::Pair;
use crate::native::EnvConfig;
use crate::storage::test_platform::TestPlatform;
use crate::storage::test_platform::{Fail, Op};
use crate::storage::{BufferArena, CpuSet, ServingAuthority};

/// `BuildScratch` holds its directory descriptor until drop and uses it for cleanup.
///
/// `held` admits only empty directories with UID `owner` whose nine permission bits read 0700, so cleanup removes only entries added after `held` opened the directory.
pub(crate) struct BuildScratch {
    path: PathBuf,
    canonical: PathBuf,
    root: std::fs::File,
    device: u64,
    inode: u64,
    mount: u64,
}

type Mounted<'m> = &'m dyn Fn(&std::fs::File) -> std::io::Result<bool>;

/// `root` holds the fixture-root clone that `BuildScratch::own_root` admitted. `below` records directories in descent order, each with its descriptor, its name in its parent, and its device and inode at admission. `kept`, when set, is the device and inode that `entered` compares with each directory it is given.
struct Chain<'w> {
    root: std::fs::File,
    own: (u64, u64),
    mount: u64,
    device: u64,
    mounted: Mounted<'w>,
    below: Vec<(std::ffi::OsString, std::fs::File, (u64, u64))>,
    moved: bool,
    kept: Option<(u64, u64)>,
}

impl Chain<'_> {
    const KEEPS: &'static str = "the walk keeps this directory";

    fn last(&self) -> &std::fs::File {
        self.below.last().map_or(&self.root, |(_, dir, _)| dir)
    }

    /// For `kept = Some(id)`, `keeping` refuses a root with identity `id`; otherwise `entered` refuses a directory with that identity. Both report `Self::KEEPS`.
    fn keeping(mut self, kept: Option<(u64, u64)>) -> Result<Self, String> {
        if kept == Some(self.own) {
            return Err(Self::KEEPS.to_owned());
        }
        self.kept = kept;
        Ok(self)
    }

    /// If a reader rebinds both `dir` and `held` to the same replacement directory, they still agree. `linked` checks `dir` against `admitted` to detect the replacement.
    ///
    /// A bind mount of `dir` at its vacated name preserves its device and inode. `linked` detects the bind mount when `held` resolves to a mount ID different from `self.mount`. `linked` returns an error when `dir`'s own mount ID differs from `self.mount`, as it does for a descriptor rebound to the admitted directory through another mount.
    fn linked(&self, held: &Path, dir: &std::fs::File, admitted: (u64, u64)) -> Result<(), String> {
        if BuildScratch::identity(dir)? != admitted {
            return Err("the descriptor names another directory than the one admitted".to_owned());
        }
        let named = BuildScratch::located(held).map_err(|error| error.to_string())?;
        let unread = |error: std::io::Error| format!("the entry at the name is unread: {error}");
        let (device, inode, mount) = super::device::identified(&named).map_err(unread)?;
        if (device, inode) != admitted {
            return Err("the name holds another entry than the opened directory".to_owned());
        }
        if mount != self.mount {
            return Err("the name reaches the directory across a mount".to_owned());
        }
        let unread =
            |error: std::io::Error| format!("the descriptor's mount ID is unread: {error}");
        if super::device::mount_id(dir).map_err(unread)? != self.mount {
            return Err("the descriptor reaches the directory across a mount".to_owned());
        }
        Ok(())
    }

    /// A bind mount of an entered directory at its vacated name keeps the name's device and inode, and the descriptor opened ahead of that mount keeps reading as no mount root. `unbound` reads the mount state through a descriptor it opens at `held`.
    fn unbound(held: &Path, admitted: (u64, u64), mounted: Mounted<'_>) -> Result<(), String> {
        let named = BuildScratch::located(held).map_err(|error| error.to_string())?;
        if BuildScratch::identity(&named)? != admitted {
            return Err("the name holds another entry than the opened directory".to_owned());
        }
        BuildScratch::unmounted(&named, mounted)
    }

    /// `stands` requires `root` to match `own`. For each `below` entry, the descriptor and parent-relative name must match the admitted device and inode, and the name must resolve on `self.mount`. After all mount-state reads succeed, `stands` rechecks the root and every link. Any error sets `moved`; later successes preserve it.
    ///
    /// `linked` checks the mount ID on its descriptor. A change at `held` can make `unbound` open a descriptor on a different mount.
    fn stands(&mut self) -> Result<(), String> {
        let read = |named: bool| {
            BuildScratch::rooted(&self.root, self.own, self.mount)?;
            let mut parent = &self.root;
            for (name, dir, admitted) in &self.below {
                let held = within(parent).join(name);
                let link = self
                    .linked(&held, dir, *admitted)
                    .and_then(|()| match named {
                        true => Self::unbound(&held, *admitted, self.mounted),
                        false => Ok(()),
                    });
                link.map_err(|why| format!("the admitted directory {name:?}: {why}"))?;
                parent = dir;
            }
            Ok(())
        };
        let stands = read(true).and_then(|()| read(false));
        self.moved |= stands.is_err();
        stands
    }

    /// `entered` calls `stands` after the boundary check, even when the boundary check fails. A `stands` error takes precedence. Admission requires both checks to succeed and `Chain::linked` to hold for `name` in the last directory and `dir`.
    ///
    /// `plain_name` restricts each call to a single normal component, so `boundary` checks one directory per walk step.
    fn entered(&mut self, name: &std::ffi::OsStr, dir: std::fs::File) -> Result<(), String> {
        plain_name(name)?;
        let admitted = BuildScratch::identity(&dir);
        if admitted
            .as_ref()
            .is_ok_and(|found| Some(*found) == self.kept)
        {
            return Err(Self::KEEPS.to_owned());
        }
        let inside = BuildScratch::boundary(&dir, self.device, self.mounted);
        self.stands()?;
        inside?;
        let admitted = admitted?;
        self.linked(&within(self.last()).join(name), &dir, admitted)?;
        self.below.push((name.to_owned(), dir, admitted));
        Ok(())
    }

    /// `left` removes the last directory from the chain even when `Chain::linked` returns `Err`.
    fn left(&mut self) -> Result<(), String> {
        match self.below.pop() {
            Some((name, dir, admitted)) => {
                let held = within(self.last()).join(name);
                self.linked(&held, &dir, admitted)
            }
            None => Err("the chain holds its root alone".to_owned()),
        }
    }
}

impl BuildScratch {
    pub(crate) fn new() -> Self {
        let executable = std::env::current_exe().unwrap();
        Self::made(executable.parent().unwrap(), "cell-store")
    }

    /// `made` requests mode 0700 under `base` and holds the directory it opens at that name until drop. If an empty directory with the same UID and permission bits 0700 replaces the new directory before the open, the fixture adopts the replacement.
    ///
    /// # Panics
    ///
    /// `made` panics with the directory's path where its open fails or the owner, mode, emptiness or mount check refuses it. A directory that the mount check refuses stays where the cleanup's own mount check refuses it too.
    pub(crate) fn made(base: &Path, prefix: &str) -> Self {
        let made = Self::under(base, prefix, &super::owner::mount_root);
        made.unwrap_or_else(|why| panic!("{why}"))
    }

    /// `under` requires `mounted` to return `Ok(false)` for the held directory's descriptor. A mount refusal drops the fixture, whose cleanup removes the empty directory where `owner::mount_root` admits it and leaves it with a diagnostic where that reader refuses it.
    fn under(base: &Path, prefix: &str, mounted: Mounted<'_>) -> Result<Self, String> {
        let path = crate::scratch::own_dir(base, prefix, 0o700);
        Self::held(path, mounted, euid())
    }

    /// `held` requires `path` to name an empty directory directly, with UID `owner` and `(mode & 0o777) == 0o700`. The mask admits directories that inherit set-group-ID from their parent. If the open or a UID, mode, or emptiness check fails, `held` returns an error naming `path` before constructing the fixture.
    fn held(path: PathBuf, mounted: Mounted<'_>, owner: u32) -> Result<Self, String> {
        let refused = |why: String| format!("{}: {why}", path.display());
        let failed = |error: std::io::Error| refused(error.to_string());
        let root = Self::directory(&path).map_err(failed)?;
        let meta = root.metadata().map_err(failed)?;
        if meta.uid() != owner {
            let uid = meta.uid();
            return Err(refused(format!(
                "owned by uid {uid}, and the fixture admits uid {owner}"
            )));
        }
        let mode = meta.mode() & 0o777;
        if mode != 0o700 {
            return Err(refused(format!(
                "mode {mode:o}, and the fixture admits mode 700"
            )));
        }
        match std::fs::read_dir(within(&root)).map_err(failed)?.next() {
            None => {}
            Some(Ok(entry)) => return Err(refused(format!("holds {:?}", entry.file_name()))),
            Some(Err(error)) => return Err(failed(error)),
        }
        let (device, inode) = (meta.dev(), meta.ino());
        let mount = Self::root_mount(&root).map_err(refused)?;
        let canonical = std::fs::canonicalize(within(&root)).map_err(failed)?;
        let scratch = Self {
            path,
            canonical,
            root,
            device,
            inode,
            mount,
        };
        let admitted = scratch.own_root(mounted);
        admitted.map_err(|why| format!("{}: {why}", scratch.path.display()))?;
        Ok(scratch)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Paths beneath `anchored()` resolve through the held descriptor even where `path` names another entry. The path is valid while the fixture lives, on threads that share its descriptor table.
    pub(crate) fn anchored(&self) -> PathBuf {
        within(&self.root)
    }

    /// `renewed` returns the depth line alone, before any open or mount read, when `path` lies more than `Walk::LEVELS` names below the fixture root and `made` is true, or more than `Walk::LEVELS + 1` names and `made` is false; a removal therefore enters at most `Walk::LEVELS` parents. Otherwise `renewed` removes the tree at `path` and, when `made` is true and the removal returns zero lines, creates a directory at `path` with its missing parents. `renewed` returns one line for each blocked path: the fixture root, a mount point, a device boundary, or a path where removal or creation fails.
    pub(crate) fn renewed(&self, path: &Path, made: bool) -> Vec<String> {
        self.renewed_under(path, made, &super::owner::mount_root)
    }

    fn renewed_under(&self, path: &Path, made: bool, mounted: Mounted<'_>) -> Vec<String> {
        self.reset(path, made, mounted, None)
    }

    /// `renewed_keeping` resets `path` as `renewed` does. It compares `kept` by device and inode with the fixture root and each directory the reset opens, including parents of `path`. On a match, the reset preserves that directory's entries and returns the line `<matching directory's path>: the walk keeps this directory`.
    pub(crate) fn renewed_keeping(
        &self,
        path: &Path,
        made: bool,
        kept: &std::fs::File,
    ) -> Vec<String> {
        match Self::identity(kept) {
            Ok(kept) => self.reset(path, made, &super::owner::mount_root, Some(kept)),
            Err(why) => vec![format!(
                "{}: the kept directory is unread: {why}",
                path.display()
            )],
        }
    }

    fn reset(
        &self,
        path: &Path,
        made: bool,
        mounted: Mounted<'_>,
        kept: Option<(u64, u64)>,
    ) -> Vec<String> {
        let deepest = Walk::LEVELS + usize::from(!made);
        if self.below(path).iter().count() > deepest {
            let deep = "below the cleanup's greatest depth";
            return vec![format!("{}: {deep}", path.display())];
        }
        let (mut chain, rest) = match self.descended(path, mounted, kept) {
            Ok(reached) => reached,
            Err(why) => return vec![why],
        };
        let (held, at) = (within(chain.last()).join(&rest), path);
        let mut walk = Walk::new();
        let removed = match rest.iter().nth(1) {
            Some(_) => Ok(()),
            None => match std::fs::symlink_metadata(&held) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.to_string()),
                Ok(meta) if meta.is_dir() => {
                    walk.removed(&mut chain, rest.as_os_str(), at, Walk::LEVELS)
                }
                Ok(_) => std::fs::remove_file(&held).map_err(|error| error.to_string()),
            },
        };
        let at_name = at.display();
        walk.left
            .extend(removed.err().map(|why| format!("{at_name}: {why}")));
        if made && walk.left.is_empty() {
            let created = Self::made_anew(&mut chain, &rest);
            walk.left
                .extend(created.err().map(|why| format!("{at_name}: {why}")));
        }
        walk.left
    }

    fn chain<'w>(&self, device: u64, mounted: Mounted<'w>) -> Result<Chain<'w>, String> {
        Ok(Chain {
            own: (self.device, self.inode),
            mount: self.mount,
            root: self.own_root(mounted)?,
            device,
            mounted,
            below: Vec::new(),
            moved: false,
            kept: None,
        })
    }

    /// `descended` returns a chain covering the existing parents below the fixture root. The remaining path starts at the first missing parent, or at the final name if every parent exists. Errors name the fixture root when `path` denotes it or `chain` fails; otherwise they name the parent whose open or `Chain::entered` call failed.
    fn descended<'w>(
        &self,
        path: &Path,
        mounted: Mounted<'w>,
        kept: Option<(u64, u64)>,
    ) -> Result<(Chain<'w>, PathBuf), String> {
        let below = self.below(path);
        let names: Vec<&std::ffi::OsStr> = below.iter().collect();
        let Some(parents) = names.len().checked_sub(1) else {
            let root = path.display();
            return Err(format!(
                "{root}: a reset takes a path below the fixture's root"
            ));
        };
        let mut at = self.path.clone();
        let admitted = self.chain(self.device, mounted);
        let admitted = admitted.and_then(|chain| chain.keeping(kept));
        let mut chain = admitted.map_err(|why| format!("{}: {why}", at.display()))?;
        for (index, name) in names[..parents].iter().enumerate() {
            at.push(name);
            let next = match Self::directory(&within(chain.last()).join(name)) {
                Ok(next) => next,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok((chain, names[index..].iter().collect()));
                }
                Err(error) => return Err(format!("{}: {error}", at.display())),
            };
            let entered = chain.entered(name, next);
            entered.map_err(|why| format!("{}: {why}", at.display()))?;
        }
        Ok((chain, PathBuf::from(names[parents])))
    }

    /// On the first error, `made_anew` leaves all directories it created, including the failing component if creation succeeded.
    ///
    /// Once `chain.moved` is set, a check of the chain has failed and the chain's last directory may stand outside the fixture, so `made_anew` returns an error ahead of its next creation.
    fn made_anew(chain: &mut Chain<'_>, rest: &Path) -> std::io::Result<()> {
        for name in rest {
            let refused = |why: String| format!("the new directory {name:?}: {why}");
            if chain.moved {
                let moved = "an earlier check of the walk's admitted directories failed";
                return Err(std::io::Error::other(refused(moved.to_owned())));
            }
            let failed = |error: std::io::Error| {
                std::io::Error::new(error.kind(), refused(error.to_string()))
            };
            let held = within(chain.last()).join(name);
            std::fs::create_dir(&held).map_err(failed)?;
            let next = Self::directory(&held).map_err(failed)?;
            let entered = chain.entered(name, next);
            entered.map_err(|why| std::io::Error::other(refused(why)))?;
        }
        Ok(())
    }

    /// `mounted` receives a clone so a reader can rebind its descriptor while `self.root` still refers to the held directory. After `mounted` returns `Ok(false)`, `own_root` uses `rooted` to verify that the clone still identifies the held root before returning it.
    fn own_root(&self, mounted: Mounted<'_>) -> Result<std::fs::File, String> {
        let root = self.root.try_clone().map_err(|error| error.to_string())?;
        Self::unmounted(&root, mounted)?;
        Self::rooted(&root, (self.device, self.inode), self.mount)?;
        Ok(root)
    }

    fn rooted(root: &std::fs::File, own: (u64, u64), mount: u64) -> Result<(), String> {
        if Self::identity(root)? != own {
            return Err("the root's descriptor names another directory".to_owned());
        }
        if Self::root_mount(root)? != mount {
            let across = "the root's descriptor reaches its directory across a mount";
            return Err(across.to_owned());
        }
        Ok(())
    }

    fn root_mount(root: &std::fs::File) -> Result<u64, String> {
        let unread = |error: std::io::Error| format!("the root's mount ID is unread: {error}");
        super::device::mount_id(root).map_err(unread)
    }

    fn identity(dir: &std::fs::File) -> Result<(u64, u64), String> {
        let found = dir.metadata().map_err(|error| error.to_string())?;
        Ok((found.dev(), found.ino()))
    }

    /// # Panics
    ///
    /// `below` panics if `path` lies outside the fixture or a component below the fixture root is not a plain name.
    fn below<'p>(&self, path: &'p Path) -> &'p Path {
        let below = (path
            .strip_prefix(&self.path)
            .or_else(|_| path.strip_prefix(&self.canonical)))
        .ok();
        let Some(below) = below.filter(|below| plain_names(below)) else {
            panic!(
                "{} stands outside the fixture {}",
                path.display(),
                self.path.display()
            );
        };
        below
    }

    /// `held_at` returns `path`, a path at or below the fixture's root, spelled through the held root descriptor. Each use of the returned path resolves the names below the root at that time.
    ///
    /// # Panics
    ///
    /// `held_at` requires `path` to be at or below the fixture root and each component below the root to be a plain name. A violation of either requirement causes a panic.
    pub(crate) fn held_at(&self, path: &Path) -> PathBuf {
        let below = self.below(path);
        if below.as_os_str().is_empty() {
            return self.anchored();
        }
        self.anchored().join(below)
    }

    /// During `write`, the supplied path resolves to the held `state` directory on threads that share the caller's descriptor table, even if another directory replaces the root path.
    /// `with_state` compares the device and inode of the opened `state`'s parent with the root's, so a calling thread whose table holds another directory at the root's number gets an error and `write` does not run.
    pub(crate) fn with_state<T>(&self, write: impl FnOnce(&Path) -> T) -> std::io::Result<T> {
        let state = self.state_held()?;
        Ok(write(&within(&state)))
    }

    /// `state_held` returns the opened `state` descriptor only when the parent's device and inode match `(self.device, self.inode)`, the opened directory's device matches `self.device`, and `owner::mount_root` returns `Ok(false)` for the opened directory.
    pub(crate) fn state_held(&self) -> std::io::Result<std::fs::File> {
        self.state_held_under(&super::owner::mount_root)
    }

    fn state_held_under(&self, mounted: Mounted<'_>) -> std::io::Result<std::fs::File> {
        let state = Self::directory(&within(&self.root).join("state"))?;
        Self::boundary(&state, self.device, mounted).map_err(std::io::Error::other)?;
        let parent = std::fs::metadata(within(&state).join(".."))?;
        let found = (parent.dev(), parent.ino());
        let own = (self.device, self.inode);
        if found != own {
            return Err(std::io::Error::other(format!(
                "the opened state directory's parent is device {} inode {}, and the fixture holds device {} inode {}",
                found.0, found.1, own.0, own.1
            )));
        }
        Ok(state)
    }

    /// `cleared` returns one line for each path where the walk stops, among them a directory deeper than `Walk::LEVELS` and a directory whose listing exceeds the remaining `Walk::ENTRIES` budget. The entry budget applies to the root too. The walk leaves an over-budget listing intact.
    fn cleared(&self) -> Vec<String> {
        self.walked(self.device, &super::owner::mount_root, Walk::new())
    }

    fn walked(&self, device: u64, mounted: Mounted<'_>, mut walk: Walk) -> Vec<String> {
        match self.chain(device, mounted) {
            Ok(mut chain) => walk.emptied(&mut chain, &self.path, walk.levels),
            Err(why) => walk.left.push(format!("{}: {why}", self.path.display())),
        }
        let mut left = walk.left;
        if !left.is_empty() {
            return left;
        }
        let own = (self.device, self.inode);
        let holder = Self::located(&within(&self.root).join(".."));
        let removed = holder.and_then(|holder| {
            let name = self.path.file_name().unwrap_or_default();
            let named = within(&holder).join(name);
            let meta = std::fs::symlink_metadata(&named)?;
            match (meta.dev(), meta.ino()) == own {
                true => std::fs::remove_dir(&named),
                false => Err(std::io::Error::other(
                    "the name holds another entry, which stays",
                )),
            }
        });
        let removed = removed.map_err(|error| error.to_string());
        let at = self.path.display();
        left.extend(removed.err().map(|why| format!("{at}: {why}")));
        left
    }

    /// `removed` propagates a `boundary` error before descending into `dir`. `boundary` refuses `dir` where its device differs from `device`, and where `mounted` answers `Ok(true)` or an error for it.
    /// `mounted` receives `dir`, so `boundary` reads `dir`'s device and inode on both sides of that call and requires the two reads to agree.
    fn boundary(dir: &std::fs::File, device: u64, mounted: Mounted<'_>) -> Result<(), String> {
        let before = Self::identity(dir)?;
        let found = before.0;
        if found != device {
            return Err(format!(
                "a file system boundary, device {found} below device {device}"
            ));
        }
        Self::unmounted(dir, mounted)?;
        if Self::identity(dir)? != before {
            return Err("the descriptor names another directory behind its mount read".to_owned());
        }
        Ok(())
    }

    fn unmounted(dir: &std::fs::File, mounted: Mounted<'_>) -> Result<(), String> {
        match mounted(dir) {
            Ok(false) => Ok(()),
            Ok(true) => Err("a file system boundary, a mount point".to_owned()),
            Err(error) => Err(format!("the mount state is unread: {error}")),
        }
    }

    fn directory(path: &Path) -> std::io::Result<std::fs::File> {
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).custom_flags(flags).open(path)
    }

    fn located(path: &Path) -> std::io::Result<std::fs::File> {
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).custom_flags(flags).open(path)
    }

    /// `told` ignores write and flush errors so `BuildScratch::drop` can finish even when stderr rejects cleanup diagnostics.
    fn told(left: &[String], mut to: impl std::io::Write) {
        for left in left {
            let _ = writeln!(to, "the build scratch cleanup left {left}");
        }
        let _ = to.flush();
    }
}

impl Drop for BuildScratch {
    fn drop(&mut self) {
        let mut lines = Vec::new();
        Self::told(&self.cleared(), &mut lines);
        if !super::said::kept(format_args!("{}", String::from_utf8_lossy(&lines))) {
            let _ = std::io::Write::write_all(&mut std::io::stderr().lock(), &lines);
        }
    }
}

struct Walk {
    entries: usize,
    levels: usize,
    spent: bool,
    left: Vec<String>,
}

impl Walk {
    /// `ENTRIES` bounds the total names listed across the walk. The fourfold margin lets cleanup handle test fixtures that exceed `SCAN_ENTRIES`.
    const ENTRIES: usize = 4 * super::exercise::SCAN_ENTRIES;
    /// `LEVELS` bounds the depth of the walk below the root: `removed` returns an error for a directory below that depth and leaves it.
    const LEVELS: usize = 16;

    fn new() -> Self {
        Self {
            entries: Self::ENTRIES,
            levels: Self::LEVELS,
            spent: false,
            left: Vec::new(),
        }
    }

    fn listed(
        &mut self,
        dir: &std::fs::File,
    ) -> Result<Vec<(std::ffi::OsString, std::io::Result<std::fs::FileType>)>, String> {
        let mut entries = Vec::new();
        let listing = std::fs::read_dir(within(dir));
        for entry in listing.map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let Some(rest) = self.entries.checked_sub(1) else {
                self.spent = true;
                return Err("the cleanup's entry budget is spent".to_owned());
            };
            self.entries = rest;
            entries.push((entry.file_name(), entry.file_type()));
        }
        Ok(entries)
    }

    /// `at` identifies `chain.last()` in diagnostics recorded in `left`.
    fn emptied(&mut self, chain: &mut Chain<'_>, at: &Path, levels: usize) {
        let entries = match self.listed(chain.last()) {
            Ok(entries) => entries,
            Err(why) => return self.left.push(format!("{}: {why}", at.display())),
        };
        let inside = within(chain.last());
        for (name, kind) in entries {
            if self.spent || chain.moved {
                return;
            }
            let held = inside.join(&name);
            let removed = match kind {
                Ok(kind) if kind.is_dir() => self.removed(chain, &name, &at.join(&name), levels),
                Ok(_) => std::fs::remove_file(&held).map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let at = at.join(&name);
            let stopped = removed.err().map(|why| format!("{}: {why}", at.display()));
            self.left.extend(stopped);
        }
    }

    /// `plain_name` restricts `name` to one normal component, so the open and removal use a direct child path of `within(chain.last())`.
    fn removed(
        &mut self,
        chain: &mut Chain<'_>,
        name: &std::ffi::OsStr,
        at: &Path,
        levels: usize,
    ) -> Result<(), String> {
        plain_name(name)?;
        let Some(levels) = levels.checked_sub(1) else {
            return Err("below the cleanup's greatest depth".to_owned());
        };
        let held = within(chain.last()).join(name);
        let dir = BuildScratch::directory(&held).map_err(|error| error.to_string())?;
        chain.entered(name, dir)?;
        let before = self.left.len();
        self.emptied(chain, at, levels);
        if self.left.len() != before {
            chain.below.pop();
            return Ok(());
        }
        chain.left()?;
        std::fs::remove_dir(&held).map_err(|error| error.to_string())
    }
}

/// `found` returns `Ok` where `path` names an entry, counting a symlink at the final component as that entry, and the kind of the lookup's error otherwise.
fn found(path: &Path) -> Result<(), std::io::ErrorKind> {
    let entry = std::fs::symlink_metadata(path).map(drop);
    entry.map_err(|error| error.kind())
}

fn absent(path: &Path) -> bool {
    found(path) == Err(std::io::ErrorKind::NotFound)
}

/// `unlinked` requires `dropped` to remove `root` with zero opens or listings of the symlink target. Reading `kept` afterward verifies that the watch detects access.
pub(crate) fn unlinked(root: &Path, dropped: impl FnOnce()) {
    let outside = BuildScratch::new();
    put(&outside.path().join("kept"), b"kept").unwrap();
    std::fs::create_dir_all(root.join("tree/soak-store")).unwrap();
    put(&root.join("tree/soak-store/watermark"), b"made").unwrap();
    put(&root.join("tree/bind.lock"), b"").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
    let mut target = Opens::of(&[outside.path()]);
    dropped();
    assert!(absent(root), "the fixture's name behind the drop");
    assert_eq!(target.taken(), 0, "the link's target, opened or listed");
    let kept = std::fs::read_to_string(outside.path().join("kept"));
    assert_eq!(kept.ok().as_deref(), Some("kept"), "the link's target");
    assert_ne!(target.taken(), 0, "premise: the watch sees an open");
}

#[test]
fn a_dropped_scratch_removes_its_tree_and_its_own_name_and_neither_opens_nor_lists_a_link_s_target()
{
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    unlinked(&root, || drop(scratch));
    let bound = super::binding_tests::Bound::on("nvme");
    let root = bound.state.parent().unwrap().to_owned();
    unlinked(&root, || drop(bound));
}

#[test]
fn a_dropped_scratch_whose_parent_took_another_name_is_removed_there_and_no_entry_at_its_old_path()
{
    let outer = BuildScratch::new();
    let (first, second) = (outer.path().join("first"), outer.path().join("second"));
    std::fs::create_dir(&first).unwrap();
    let scratch = BuildScratch::made(&first, "cell-store");
    let old = scratch.path().to_owned();
    std::fs::rename(&first, &second).unwrap();
    std::fs::create_dir_all(&old).unwrap();
    drop(scratch);
    assert!(old.is_dir(), "the entry at the root's old path stays");
    let none = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&second), none, "the root is removed where it stands");
}

/// Running this test alone in the child isolates its descriptor allocations from other tests.
#[test]
fn a_build_scratch_walk_holds_one_descriptor_a_level_of_its_tree() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::cell::device_tests::a_build_scratch_walk_holds_one_descriptor_a_level_of_its_tree",
        std::time::Duration::from_secs(60),
        walked_with_one_descriptor_a_level,
    );
}

fn walked_with_one_descriptor_a_level() {
    const DEPTH: usize = 6;
    let scratch = BuildScratch::new();
    let mut depths = std::collections::HashMap::new();
    depths.insert(scratch.inode, 0);
    let mut deepest = scratch.path().to_owned();
    for level in 1..=DEPTH {
        let side = deepest.join(format!("side-{level}"));
        std::fs::create_dir(&side).unwrap();
        put(&side.join("leaf"), b"made").unwrap();
        depths.insert(std::fs::metadata(&side).unwrap().ino(), level);
        deepest.push(format!("level-{level}"));
        std::fs::create_dir(&deepest).unwrap();
        depths.insert(std::fs::metadata(&deepest).unwrap().ino(), level);
    }
    put(&deepest.join("leaf"), b"made").unwrap();
    let open = || {
        let listing = std::fs::read_dir("/proc/self/fd").unwrap();
        let names: std::io::Result<Vec<_>> = listing.collect();
        names.unwrap().len()
    };
    let counts = std::cell::RefCell::new(Vec::new());
    let mounted = |dir: &std::fs::File| {
        let inode = dir.metadata()?.ino();
        counts.borrow_mut().push((inode, depths[&inode], open()));
        super::owner::mount_root(dir)
    };
    let before = open();
    let left = scratch.walked(scratch.device, &mounted, Walk::new());
    assert!(left.is_empty(), "{left:?}");
    assert!(absent(scratch.path()), "the walk removes the tree");
    assert_eq!(
        open(),
        before,
        "the walk holds no descriptor behind its return"
    );
    let counts = counts.into_inner();
    let visited = 2 * DEPTH + 1;
    let (mut admitted, mut entered) = (std::collections::HashSet::new(), None);
    let rooted = before + 1;
    for &(inode, depth, count) in &counts {
        if admitted.insert(inode) {
            let at = "the walk's root and one descriptor a level at an admission";
            assert_eq!(count, rooted + depth, "{at}: {counts:?}");
            entered = Some(depth);
            continue;
        }
        let entered = entered.expect("an admission ahead of each name's read");
        let named = "a name's read of an ancestor of the entered directory";
        assert!(depth < entered, "{named}: {counts:?}");
        let held = "the walk's root, one descriptor a level and the name's own";
        assert_eq!(count, rooted + entered + 1, "{held}: {counts:?}");
    }
    assert_eq!(
        admitted.len(),
        visited,
        "the root and each directory: {counts:?}"
    );
    assert_eq!(counts[0].1, 0, "the root first: {counts:?}");
    std::mem::forget(scratch);
}

/// `moves` counts the completed setup moves that `restored` has yet to undo. Where a destination holds an entry, `state::aside` refuses the move and keeps both entries.
pub(super) struct Substituted<'p> {
    root: &'p Path,
    aside: &'p Path,
    with: &'p Path,
    moves: u8,
}

impl<'p> Substituted<'p> {
    pub(super) fn new(root: &'p Path, aside: &'p Path, with: &'p Path) -> Self {
        state::aside(root, aside).unwrap();
        let mut substituted = Self {
            root,
            aside,
            with,
            moves: 1,
        };
        state::aside(with, root).unwrap();
        substituted.moves = 2;
        substituted
    }

    /// `restored` undoes the setup moves in reverse order: `root` back to `with`, then `aside` back to `root`. On an error, the moves it undid stay undone and the next call retries the failed move.
    pub(super) fn restored(&mut self) -> std::io::Result<()> {
        if self.moves == 2 {
            state::aside(self.root, self.with)?;
            self.moves = 1;
        }
        if self.moves == 1 {
            state::aside(self.aside, self.root)?;
            self.moves = 0;
        }
        Ok(())
    }
}

/// Drop, including during unwinding, calls `restored` and ignores its error.
impl Drop for Substituted<'_> {
    fn drop(&mut self) {
        let _ = self.restored();
    }
}

/// `beside_a_substitute` moves `root` aside and runs `write` with a substitute at `root` containing `below/sentinel`. It restores the original `root` and returns the listing of `below` from that directory.
pub(crate) fn beside_a_substitute(
    root: &Path,
    below: &Path,
    write: impl FnOnce(),
) -> Vec<std::ffi::OsString> {
    plain_below(below).unwrap_or_else(|why| panic!("{why}"));
    let substitute = BuildScratch::made(root.parent().unwrap(), "cell-substitute");
    kept_below(&substitute, below).unwrap_or_else(|why| panic!("{why}"));
    let name = root.file_name().unwrap().to_str().unwrap();
    let aside = root.with_file_name(format!("{name}.aside"));
    let mut substituted = Substituted::new(root, &aside, substitute.path());
    write();
    let listing = |top: &Path| listed_below(top, below).unwrap_or_else(|why| panic!("{why}"));
    let (stood, held) = (listing(root), listing(&aside));
    substituted.restored().unwrap();
    state::installed(substitute.path(), &substitute.root)
        .expect("the substitute, back at its own name");
    let sentinel = [std::ffi::OsString::from("sentinel")];
    assert_eq!(stood, sentinel, "the directory at the fixture's name");
    held
}

fn plain_names(path: &Path) -> bool {
    let named = |part: std::path::Component<'_>| matches!(part, std::path::Component::Normal(_));
    path.components().all(named)
}

/// Each walk step requires `name` to match the exact spelling of a single `Component::Normal`.
fn plain_name(name: &std::ffi::OsStr) -> Result<(), String> {
    let first = Path::new(name).components().next();
    match matches!(first, Some(std::path::Component::Normal(part)) if part == name) {
        true => Ok(()),
        false => Err("a walk takes one plain name at a time".to_owned()),
    }
}

fn plain_below(below: &Path) -> Result<(), String> {
    let row = below.display();
    if !plain_names(below) {
        let plain = "a substitute takes a path of plain names below its root";
        return Err(format!("{row}: {plain}"));
    }
    if below.iter().count() > Walk::LEVELS {
        return Err(format!("{row}: below the cleanup's greatest depth"));
    }
    Ok(())
}

fn kept_below(substitute: &BuildScratch, below: &Path) -> Result<(), String> {
    kept_below_under(substitute, below, &super::owner::mount_root)
}

fn kept_below_under(
    substitute: &BuildScratch,
    below: &Path,
    mounted: Mounted<'_>,
) -> Result<(), String> {
    plain_below(below)?;
    let inside = substitute.path().join(below);
    let admitted = substitute.chain(substitute.device, mounted);
    let mut chain = admitted.map_err(|why| format!("{}: {why}", substitute.path().display()))?;
    let made = BuildScratch::made_anew(&mut chain, below);
    made.map_err(|error| format!("{}: {error}", inside.display()))?;
    let written = put(&within(chain.last()).join("sentinel"), b"kept");
    written.map_err(|error| format!("{}: {error}", inside.join("sentinel").display()))
}

fn listed_below(top: &Path, below: &Path) -> Result<Vec<std::ffi::OsString>, String> {
    plain_below(below)?;
    let entered = BuildScratch::located;
    let mut at = top.to_owned();
    let mut dir = entered(top).map_err(|error| format!("{}: {error}", at.display()))?;
    for name in below {
        at.push(name);
        let opened = entered(&within(&dir).join(name));
        dir = opened.map_err(|error| format!("{}: {error}", at.display()))?;
    }
    let named = |error: std::io::Error| format!("{}: {error}", at.display());
    let mut names = Vec::new();
    for entry in std::fs::read_dir(within(&dir)).map_err(named)? {
        names.push(entry.map_err(named)?.file_name());
    }
    names.sort();
    Ok(names)
}

fn panic_line<T>(run: impl FnOnce() -> T + std::panic::UnwindSafe) -> Result<T, Option<String>> {
    let unwound = std::panic::catch_unwind(run);
    unwound.map_err(|panic| panic.downcast::<String>().ok().map(|text| *text))
}

#[test]
fn a_substitute_s_sentinel_stands_in_the_directory_it_holds_and_takes_no_name_that_holds_a_link() {
    let (aside, outside, stand_in) = (
        BuildScratch::new(),
        BuildScratch::new(),
        BuildScratch::new(),
    );
    let substitute = BuildScratch::made(aside.path(), "cell-substitute");
    let linked = substitute.path().join("linked");
    std::os::unix::fs::symlink(outside.path(), substitute.held_at(&linked)).unwrap();
    let taken = std::io::Error::from_raw_os_error(libc::EEXIST);
    let nothing = Vec::<std::ffi::OsString>::new();
    for below in ["linked", "linked/deeper"] {
        let inside = substitute.path().join(below);
        let refused = kept_below(&substitute, Path::new(below));
        let taken = format!(
            "{}: the new directory \"linked\": {taken}",
            inside.display()
        );
        assert_eq!(refused, Err(taken), "{below}");
        let target = listed(outside.path());
        assert_eq!(target, nothing, "the link's target, {below}");
        let held = listed(&substitute.anchored());
        assert_eq!(held, ["linked"], "the held root, {below}");
    }
    let deep: PathBuf = (0..=Walk::LEVELS).map(|level| level.to_string()).collect();
    let refusals = [
        (
            PathBuf::from(".."),
            "a substitute takes a path of plain names below its root",
        ),
        (deep, "below the cleanup's greatest depth"),
    ];
    for (below, why) in refusals {
        let row = below.display();
        let refusal = Err(format!("{row}: {why}"));
        assert_eq!(
            kept_below(&substitute, &below),
            refusal,
            "the sentinel, {row}"
        );
        let listing = listed_below(substitute.path(), &below);
        assert_eq!(listing.map(drop), refusal, "the listing, {row}");
        let held = listed(&substitute.anchored());
        assert_eq!(held, ["linked"], "the held root, {row}");
    }
    let mount = format!(
        "{}: a file system boundary, a mount point",
        substitute.path().display()
    );
    for below in ["state", ""] {
        let refused = kept_below_under(&substitute, Path::new(below), &|_| Ok(true));
        assert_eq!(refused.as_ref(), Err(&mount), "the refused root, {below:?}");
        let held = listed(&substitute.anchored());
        assert_eq!(held, ["linked"], "the held root, {below:?}");
    }
    let moved = aside.path().join("moved");
    let mut substituted = Substituted::new(substitute.path(), &moved, stand_in.path());
    for below in ["state/deeper", ""] {
        let made = kept_below(&substitute, Path::new(below));
        assert_eq!(made, Ok(()), "{below:?}");
        let sentinel = substitute.anchored().join(below).join("sentinel");
        let kept = std::fs::read_to_string(sentinel);
        assert_eq!(kept.ok().as_deref(), Some("kept"), "{below:?}");
    }
    let held = listed(&substitute.anchored());
    assert_eq!(held, ["linked", "sentinel", "state"], "the held directory");
    let named = listed(&stand_in.anchored());
    assert_eq!(named, nothing, "the directory at the substitute's name");
    assert_eq!(listed(outside.path()), nothing, "the link's target");
    substituted.restored().unwrap();
    state::installed(substitute.path(), &substitute.root)
        .expect("the held directory, back at its name");
    state::installed(stand_in.path(), &stand_in.root).expect("the stand-in, back at its own name");
}

#[test]
fn a_substitute_refuses_a_path_with_a_parent_step_or_an_absolute_part_and_makes_no_entry_outside_its_held_root()
 {
    let (aside, outside) = (BuildScratch::new(), BuildScratch::new());
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let root = scratch.path().to_owned();
    let beside = [root.file_name().unwrap().to_owned()];
    let nothing = Vec::<std::ffi::OsString>::new();
    let rows = [
        PathBuf::from(".."),
        PathBuf::from("../escaped"),
        PathBuf::from("state/../../escaped"),
        outside.path().to_owned(),
        outside.path().join("escaped"),
    ];
    let mut made = Opens::with(&[aside.path()], libc::IN_CREATE);
    for below in rows {
        let ran = Cell::new(false);
        let substituted = || beside_a_substitute(&root, &below, || ran.set(true));
        let told = panic_line(std::panic::AssertUnwindSafe(substituted));
        let row = below.display();
        assert_eq!(made.taken(), 0, "the entries made beside the root, {row}");
        let plain = format!("{row}: a substitute takes a path of plain names below its root");
        assert_eq!(told, Err(Some(plain)), "{row}");
        assert!(!ran.get(), "the write behind the refusal, {row}");
        let entries = listed(aside.path());
        assert_eq!(entries, beside, "the entries beside the root, {row}");
        let entries = listed(outside.path());
        assert_eq!(entries, nothing, "the absolute path's directory, {row}");
        assert_eq!(listed(&root), nothing, "the held directory, {row}");
        state::installed(&root, &scratch.root)
            .unwrap_or_else(|why| panic!("the held directory at its name, {row}: {why}"));
    }
    drop(BuildScratch::made(aside.path(), "cell-substitute"));
    assert_ne!(
        made.taken(),
        0,
        "premise: the watch sees a substitute made beside the root and removed"
    );
}

#[test]
fn a_substitute_takes_a_path_at_the_cleanup_s_greatest_depth_and_refuses_one_below_it() {
    let aside = BuildScratch::new();
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let root = scratch.path().to_owned();
    let beside = [root.file_name().unwrap().to_owned()];
    let levels: PathBuf = (0..Walk::LEVELS).map(|level| level.to_string()).collect();
    let deeper = levels.join("deeper");
    let ran = Cell::new(false);
    let mut made = Opens::with(&[aside.path()], libc::IN_CREATE);
    let substituted = || beside_a_substitute(&root, &deeper, || ran.set(true));
    let told = panic_line(std::panic::AssertUnwindSafe(substituted));
    assert_eq!(made.taken(), 0, "the entries made beside the root");
    let deep = format!("{}: below the cleanup's greatest depth", deeper.display());
    assert_eq!(told, Err(Some(deep)), "a path below the greatest depth");
    assert!(!ran.get(), "the write behind the refusal");
    let entries = listed(aside.path());
    assert_eq!(entries, beside, "the entries beside the root");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&root), nothing, "the held directory");

    assert_eq!(
        scratch.renewed(&root.join(&levels), true),
        Vec::<String>::new()
    );
    let held = beside_a_substitute(&root, &levels, || ran.set(true));
    assert!(ran.get(), "the write beside a path at the greatest depth");
    assert_ne!(
        made.taken(),
        0,
        "premise: the watch sees the substitute made beside the root"
    );
    assert_eq!(held, nothing, "the held directory at the greatest depth");
    let entries = listed(aside.path());
    assert_eq!(
        entries, beside,
        "the entries beside the root behind the substitute's drop"
    );
    state::installed(&root, &scratch.root).expect("the held directory, back at its name");
}

#[test]
fn a_substitute_lists_no_directory_behind_a_link_at_a_name_of_its_path_in_either_root() {
    for (below, in_substitute) in [("state", false), ("state/deeper", false), ("state", true)] {
        let row = format!("{below}, in the substitute {in_substitute}");
        let (aside, outside) = (BuildScratch::new(), BuildScratch::new());
        let scratch = BuildScratch::made(aside.path(), "cell-store");
        let root = scratch.path().to_owned();
        let target = outside.path().to_owned();
        let state = scratch.anchored().join("state");
        let entries = match in_substitute {
            true => {
                std::fs::create_dir(&state).unwrap();
                put(&target.join("sentinel"), b"kept").unwrap();
                ["sentinel"]
            }
            false => {
                std::os::unix::fs::symlink(&target, &state).unwrap();
                std::fs::create_dir(target.join("deeper")).unwrap();
                put(&target.join("deeper/kept"), b"kept").unwrap();
                ["deeper"]
            }
        };
        let relinked = || {
            if in_substitute {
                let stood = root.join("state");
                std::fs::remove_file(stood.join("sentinel")).unwrap();
                std::fs::remove_dir(&stood).unwrap();
                std::os::unix::fs::symlink(&target, &stood).unwrap();
            }
        };
        let told = panic_line(|| beside_a_substitute(&root, Path::new(below), relinked));
        let name = root.file_name().unwrap().to_str().unwrap();
        let linked = match in_substitute {
            true => root.join("state"),
            false => root.with_file_name(format!("{name}.aside")).join("state"),
        };
        let link = std::io::Error::from_raw_os_error(libc::ENOTDIR);
        let link = format!("{}: {link}", linked.display());
        assert_eq!(told, Err(Some(link)), "the listing behind the link, {row}");
        state::installed(&root, &scratch.root)
            .unwrap_or_else(|why| panic!("the held directory at its name, {row}: {why}"));
        let beside = [root.file_name().unwrap().to_owned()];
        let stand = listed(aside.path());
        assert_eq!(stand, beside, "the entries beside the root, {row}");
        assert_eq!(listed(&target), entries, "the link's target, {row}");
    }
}

#[test]
fn a_substitute_lists_below_a_directory_that_admits_a_search_and_refuses_a_read() {
    for restricted in ["", "state", "state/deeper"] {
        let aside = BuildScratch::new();
        let scratch = BuildScratch::made(aside.path(), "cell-store");
        let root = scratch.path().to_owned();
        for name in ["state", "state/deeper"] {
            std::fs::create_dir(scratch.anchored().join(name)).unwrap();
        }
        put(&scratch.anchored().join("state/deeper/kept"), b"kept").unwrap();
        let at = scratch.anchored().join(restricted);
        let mode = |bits: u32| {
            let bits = std::fs::Permissions::from_mode(bits);
            std::fs::set_permissions(&at, bits).unwrap();
        };
        mode(0o300);
        let unread = std::fs::read_dir(&at).map(drop);
        let held = panic_line(|| beside_a_substitute(&root, Path::new("state/deeper"), || {}));
        mode(0o700);
        state::installed(&root, &scratch.root).expect("the held directory, back at its name");
        let refuses = match unread.map_err(|error| error.kind()) {
            Err(std::io::ErrorKind::PermissionDenied) => true,
            Ok(()) => {
                eprintln!(
                    "not run: the refusal of {restricted:?}; these credentials list a directory of mode 0300"
                );
                false
            }
            Err(kind) => {
                panic!("the listing of the directory of mode 0300, {restricted:?}: {kind:?}")
            }
        };
        let name = root.file_name().unwrap().to_str().unwrap();
        let leaf = root.with_file_name(format!("{name}.aside"));
        let leaf = leaf.join("state/deeper");
        let denied = std::io::Error::from_raw_os_error(libc::EACCES);
        let listing = match (restricted, refuses) {
            ("state/deeper", true) => Err(Some(format!("{}: {denied}", leaf.display()))),
            _ => Ok(vec![std::ffi::OsString::from("kept")]),
        };
        assert_eq!(
            held, listing,
            "the listing with mode 0300 at {restricted:?}"
        );
    }
}

#[test]
fn a_substitution_whose_vacated_name_holds_a_new_directory_refuses_its_restore_and_keeps_each_directory()
 {
    let aside = BuildScratch::new();
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let other = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    let mut substituted = Substituted::new(&root, &moved, other.path());
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(other.path())
        .unwrap();
    let taken = BuildScratch::directory(other.path()).unwrap();
    let refused = substituted.restored().map_err(|error| error.kind());
    let exists = Err(std::io::ErrorKind::AlreadyExists);
    assert_eq!(refused, exists, "the restore onto the taken name");
    let stands = [
        (other.path(), &taken, "the directory at the vacated name"),
        (&root, &other.root, "the substitute at the fixture's name"),
        (&moved, &scratch.root, "the held directory, aside"),
    ];
    for (path, held, what) in stands {
        state::installed(path, held).unwrap_or_else(|why| panic!("{what}: {why}"));
    }
    std::fs::remove_dir(other.path()).unwrap();
    substituted.restored().unwrap();
    state::installed(&root, &scratch.root).expect("the held directory, back at its name");
    state::installed(other.path(), &other.root).expect("the substitute, back at its own name");
}

#[test]
fn a_build_scratch_whose_name_holds_another_directory_empties_the_directory_it_holds_and_leaves_the_name()
 {
    for holding in [false, true] {
        let (aside, other) = (BuildScratch::new(), BuildScratch::new());
        let scratch = BuildScratch::made(aside.path(), "cell-store");
        let root = scratch.path().to_owned();
        std::fs::create_dir(root.join("below")).unwrap();
        put(&root.join("below/made"), b"made").unwrap();
        put(&root.join("made"), b"made").unwrap();
        if holding {
            put(&other.path().join("sentinel"), b"kept").unwrap();
        }
        let moved = aside.path().join("moved");
        let substituted = Substituted::new(&root, &moved, other.path());
        let left = scratch.cleared();
        let stays = format!(
            "{}: the name holds another entry, which stays",
            root.display()
        );
        assert_eq!(left, [stays], "the substitute, {holding}");
        put(&moved.join("later"), b"made").unwrap();
        let own = Some((scratch.device, scratch.inode));
        drop(scratch);
        let kept = root.join("sentinel").is_file();
        assert_eq!(kept, holding, "the substitute's file");
        let named = || std::fs::symlink_metadata(&root).map(|meta| (meta.dev(), meta.ino()));
        let substitute = Some((other.device, other.inode));
        assert_eq!(named().ok(), substitute, "the substitute, {holding}");
        let held = std::fs::read_dir(&moved).map(|entries| entries.count());
        assert_eq!(held.ok(), Some(0), "the entries of the held directory");
        drop(substituted);
        assert_eq!(named().ok(), own, "the held directory, back at its name");
        std::fs::remove_dir(&root).unwrap();
    }
}

#[derive(Debug)]
enum Changed {
    Filled,
    Substituted,
    Gone,
}

/// The mount check for `below` triggers each mutation after the walk lists `root` and before cleanup checks the entry at `root`.
#[test]
fn a_build_scratch_whose_name_changes_while_its_walk_stands_in_a_child_directory_leaves_the_name_and_reports_it()
 {
    let failed = |errno: i32| std::io::Error::from_raw_os_error(errno).to_string();
    for change in [Changed::Filled, Changed::Substituted, Changed::Gone] {
        let (aside, other) = (BuildScratch::new(), BuildScratch::new());
        let scratch = BuildScratch::made(aside.path(), "cell-store");
        let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
        let held = scratch.anchored();
        let below = held.join("below");
        std::fs::create_dir(&below).unwrap();
        put(&below.join("made"), b"made").unwrap();
        let inode = std::fs::metadata(&below).unwrap().ino();
        let substituted = std::cell::RefCell::new(None);
        let changing = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            if !mounted && dir.metadata()?.ino() == inode {
                let substitute = || Substituted::new(&root, &moved, other.path());
                match change {
                    Changed::Filled => put(&held.join("late"), b"made")?,
                    Changed::Substituted => *substituted.borrow_mut() = Some(substitute()),
                    Changed::Gone => state::aside(&root, &moved)?,
                }
            }
            Ok(mounted)
        };
        let left = scratch.walked(scratch.device, &changing, Walk::new());
        let (own, substitute) = ((scratch.device, scratch.inode), (other.device, other.inode));
        let stays = "the name holds another entry, which stays".to_owned();
        let (why, at_name, entries): (_, _, &[&str]) = match change {
            Changed::Filled => (failed(libc::ENOTEMPTY), Ok(own), &["late"]),
            Changed::Substituted => (stays, Ok(substitute), &[]),
            Changed::Gone => (failed(libc::ENOENT), Err(std::io::ErrorKind::NotFound), &[]),
        };
        assert_eq!(left, [format!("{}: {why}", root.display())], "{change:?}");
        let named = |path: &Path| {
            let named = std::fs::symlink_metadata(path).map(|meta| (meta.dev(), meta.ino()));
            named.map_err(|error| error.kind())
        };
        assert_eq!(named(&root), at_name, "the name, {change:?}");
        assert_eq!(listed(&held), entries, "the held directory, {change:?}");
        if let Some(mut substituted) = substituted.into_inner() {
            substituted.restored().unwrap();
        }
        if matches!(change, Changed::Gone) {
            state::aside(&moved, &root).unwrap();
        }
        let home = "the held directory, back at its name";
        state::installed(&root, &scratch.root)
            .unwrap_or_else(|why| panic!("{home}, {change:?}: {why}"));
        let back = "the substitute, back at its own name";
        state::installed(other.path(), &other.root)
            .unwrap_or_else(|why| panic!("{back}, {change:?}: {why}"));
        drop(scratch);
        assert!(absent(&root), "the fixture's name behind the drop");
    }
}

#[test]
fn a_link_planted_at_state_is_refused_and_its_target_receives_no_byte() {
    let (scratch, outside) = (Scratch::new(), Scratch::new());
    let link = scratch.path().join("state");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    assert!(link.is_dir(), "premise: the link resolves");
    let written = scratch.with_state(|dir| Record::sample().write(dir));
    let refused = written.map_err(|error| error.raw_os_error());
    assert_eq!(
        refused,
        Err(Some(libc::ENOTDIR)),
        "the link at the state name"
    );
    let entries = std::fs::read_dir(outside.path()).map(|entries| entries.count());
    assert_eq!(entries.ok(), Some(0), "the link's target");
}

/// Running this test alone in the child isolates its descriptor allocations from other tests.
#[test]
fn a_writer_through_with_state_on_each_side_of_a_split_descriptor_table_reaches_the_state_child() {
    super::tools_tests::on_a_table_of_its_own_in_a_child(
        "storage::device::spdk::hardware_tests::cell::device_tests::a_writer_through_with_state_on_each_side_of_a_split_descriptor_table_reaches_the_state_child",
        &[],
        written_on_each_side_of_a_split_descriptor_table,
    );
}

fn written_on_each_side_of_a_split_descriptor_table() -> bool {
    use std::os::fd::{AsRawFd, FromRawFd};
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let written = |name: &str| {
        let put = |dir: &Path| put(&dir.join(name), b"made").map(|()| dir.to_owned());
        let put = scratch.with_state(put).and_then(|put| put);
        put.map_err(|error| error.kind())
    };
    let unshared = || {
        let mut quiet = super::binding::spawn_quiet();
        // SAFETY: `unshare` takes a single integer flag mask by value. On success, `CLONE_FILES` gives the calling thread a private file descriptor table. The roots of `scratch` and `other` cross the split: the thread reads through its table's copy of `scratch.root`, and the leader, which owns both roots, closes them in its own table. `local` and each state descriptor the thread opens are used and closed in the thread's table.
        let alone = unsafe { super::binding::unshared(&mut quiet, libc::CLONE_FILES) } == 0;
        alone.then(|| {
            let in_leader = |slot: &std::ffi::OsStr| found(&Path::new("/proc/self/fd").join(slot));
            let slot = |held: &std::fs::File| held.as_raw_fd().to_string();
            let seen = "premise: the leader's table lists a descriptor opened ahead of the split";
            assert_eq!(in_leader(slot(&scratch.root).as_ref()), Ok(()), "{seen}");
            let local = BuildScratch::new();
            let apart = Err(std::io::ErrorKind::NotFound);
            let own = "a root opened in the thread, listed in the leader's table";
            assert_eq!(in_leader(slot(&local.root).as_ref()), apart, "{own}");
            let child = local.anchored().join("state");
            std::fs::create_dir(&child).unwrap();
            let put = |dir: &Path| {
                let own = "a state descriptor opened in the thread, listed in the leader's table";
                assert_eq!(in_leader(dir.file_name().unwrap()), apart, "{own}");
                put(&dir.join("local"), b"made")
            };
            local.with_state(put).unwrap().unwrap();
            assert_eq!(listed(&child), ["local"], "the thread's own state child");
            written("split")
        })
    };
    let Some(split) = std::thread::scope(|scope| scope.spawn(unshared).join().unwrap()) else {
        return false;
    };
    let split = split.unwrap();
    let number = split.file_name().and_then(|number| number.to_str());
    let number: libc::c_int = number.unwrap().parse().unwrap();
    // SAFETY: `fcntl` takes the descriptor, command, and `number` by value. On success, `F_DUPFD_CLOEXEC` allocates the lowest free descriptor at or above `number` in the leader's table.
    let placed = unsafe { libc::fcntl(other.root.as_raw_fd(), libc::F_DUPFD_CLOEXEC, number) };
    assert!(placed >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `placed` is the open descriptor `fcntl` allocated, and `_leader` is the one owner of that descriptor.
    let _leader = unsafe { std::fs::File::from_raw_fd(placed) };
    let free = "premise: the split writer's number is free in the leader's table";
    assert_eq!(placed, number, "{free}");
    let leader = written("leader").unwrap();
    assert_ne!(leader, split, "the leader's own descriptor");
    assert_eq!(listed(&state), ["leader", "split"], "the state child");
    drop(scratch);
    let named = std::fs::metadata(format!("/proc/self/fd/{number}"));
    let named = named.map(|meta| (meta.dev(), meta.ino())).ok();
    let kept = "the leader's descriptor of the thread's number";
    assert_eq!(named, Some((other.device, other.inode)), "{kept}");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(other.path()), nothing, "the leader's directory");
    true
}

#[test]
fn a_writer_through_with_state_whose_root_number_names_another_directory_writes_nothing() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::cell::device_tests::a_writer_through_with_state_whose_root_number_names_another_directory_writes_nothing",
        std::time::Duration::from_secs(60),
        written_where_another_directory_holds_the_roots_number,
    );
}

fn written_where_another_directory_holds_the_roots_number() {
    use std::os::fd::AsRawFd;
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    for held in [&scratch, &other] {
        std::fs::create_dir(held.path().join("state")).unwrap();
    }
    put(&other.path().join("state/kept"), b"kept").unwrap();
    let made = |name: &'static str| move |dir: &Path| put(&dir.join(name), b"made");
    let replaced = || {
        let mut quiet = super::binding::spawn_quiet();
        // SAFETY: `unshare` takes a single integer flag mask by value. On success, `CLONE_FILES` gives the calling thread a private file descriptor table.
        let alone = unsafe { super::binding::unshared(&mut quiet, libc::CLONE_FILES) };
        let refused = std::io::Error::last_os_error();
        assert_eq!(
            alone, 0,
            "premise: the thread unshares its descriptor table: {refused}"
        );
        let own = scratch.with_state(made("own"));
        assert!(
            matches!(own, Ok(Ok(()))),
            "the thread's write through the held root: {own:?}"
        );
        let number = scratch.root.as_raw_fd();
        // SAFETY: `dup3` takes both descriptors and its flags by value. On success, `number` in the thread's private table names the other fixture's root, and the leader's table keeps the held root at `number`.
        let placed = unsafe { libc::dup3(other.root.as_raw_fd(), number, libc::O_CLOEXEC) };
        let refused = std::io::Error::last_os_error();
        assert_eq!(
            placed, number,
            "premise: the thread places the other root: {refused}"
        );
        let named = std::fs::metadata(within(&scratch.root));
        let named = named.map(|meta| (meta.dev(), meta.ino())).ok();
        let elsewhere =
            "premise: the root's number names the other directory in the thread's table";
        assert_eq!(named, Some((other.device, other.inode)), "{elsewhere}");
        let written = scratch.with_state(made("elsewhere"));
        let reset = scratch.renewed(&scratch.path().join("state"), true);
        (
            written.map_err(|error| error.kind()),
            reset,
            scratch.cleared(),
        )
    };
    let (written, reset, cleared) =
        std::thread::scope(|scope| scope.spawn(replaced).join().unwrap());
    let refused = matches!(written, Err(std::io::ErrorKind::Other));
    assert!(
        refused,
        "a write through another directory at the root's number: {written:?}"
    );
    let another = format!(
        "{}: the root's descriptor names another directory",
        scratch.path().display()
    );
    let another = [another];
    assert_eq!(reset, another, "a reset through that number");
    assert_eq!(cleared, another, "a cleanup through that number");
    assert_eq!(
        listed(&other.path().join("state")),
        ["kept"],
        "the other directory's state"
    );
    assert_eq!(
        listed(&scratch.path().join("state")),
        ["own"],
        "the held directory's state"
    );
}

#[test]
fn a_writer_through_with_state_reaches_the_state_beneath_a_root_whose_mode_refuses_reads() {
    let scratch = BuildScratch::new();
    std::fs::create_dir(scratch.anchored().join("state")).unwrap();
    let mode = |bits: u32| {
        let bits = std::fs::Permissions::from_mode(bits);
        scratch.root.set_permissions(bits).unwrap();
    };
    mode(0o300);
    let listing = std::fs::read_dir(scratch.anchored()).map(drop);
    let written = scratch.with_state(|dir: &Path| put(&dir.join("own"), b"made"));
    mode(0o700);
    let listing = listing.map_err(|error| error.kind());
    assert!(
        matches!(listing, Ok(()) | Err(std::io::ErrorKind::PermissionDenied)),
        "the listing of the root of mode 0300: {listing:?}"
    );
    assert!(
        matches!(written, Ok(Ok(()))),
        "a write through with_state beneath a root of mode 0300: {written:?}"
    );
    assert_eq!(
        listed(&scratch.path().join("state")),
        ["own"],
        "the held directory's state"
    );
}

#[test]
fn the_fixture_writers_on_the_anchored_path_reach_the_held_directory_and_leave_the_substitute_empty()
 {
    let (scratch, aside, other) = (Scratch::new(), Scratch::new(), Scratch::new());
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    let moved = aside.path().join("moved");
    let substituted = Substituted::new(&root, &moved, other.path());
    std::fs::create_dir(held.join("state")).unwrap();
    let write = |dir: &Path| {
        Record::sample().write(dir);
        state::publish(dir, state::OWNER, b"an owner file\n").unwrap();
    };
    write(&held);
    scratch.with_state(write).unwrap();
    let staging = moved.join(format!("{}.tmp", state::OWNER));
    let staged = Rc::new(Cell::new(false));
    let seen = staged.clone();
    let observe =
        move |step| seen.set(seen.get() || step == RecordStep::Rename && staging.is_file());
    let failed = (RecordStep::Rename, Scripted::Errno(libc::EIO));
    let (published, reached) = scripted(vec![failed], Box::new(observe), || {
        state::publish(&held, state::OWNER, b"another owner file\n")
    });
    let scripted = reached.contains(&(failed.0, Some(failed.1)));
    assert!(published.is_err() && scripted, "{reached:?}");
    assert!(staged.get(), "the staging file of the held directory");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&root), nothing, "the substitute");
    let mappings = super::binding::mappings_path(Path::new("")).into_os_string();
    let mut written = vec![state::OWNER.into(), mappings];
    written.sort();
    assert_eq!(
        listed(&moved.join("state")),
        written,
        "the held state directory"
    );
    written.push("state".into());
    written.sort();
    assert_eq!(listed(&moved), written, "the held directory");
    let owner = state::read(&moved, state::OWNER).unwrap();
    assert_eq!(
        owner.as_deref(),
        Some("an owner file\n"),
        "the owner record"
    );
    drop(substituted);
}

#[test]
fn a_build_scratch_whose_root_reads_as_a_mount_point_leaves_its_tree_and_names_the_root() {
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    put(&root.join("made"), b"made").unwrap();
    let mut listed = Opens::with(&[&root], libc::IN_ACCESS);
    let left = scratch.walked(scratch.device, &|_| Ok(true), Walk::new());
    assert_eq!(listed.taken(), 0, "the refused root, listed");
    let mount = "a file system boundary, a mount point";
    assert_eq!(left, [format!("{}: {mount}", root.display())]);
    assert!(root.join("made").is_file(), "the file below the root");
    let entries = std::fs::read_dir(&root).unwrap().count();
    assert!(
        entries == 1 && listed.taken() != 0,
        "premise: the watch sees a listing"
    );
    drop(scratch);
    assert!(absent(&root), "the fixture's name behind the drop");
}

#[test]
fn a_build_scratch_holds_an_empty_private_directory_of_its_user_opened_with_no_link_followed() {
    let real: Mounted<'_> = &super::owner::mount_root;
    let aside = BuildScratch::new();
    let made = |name: &str, mode: u32| {
        let path = aside.path().join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    };
    let (empty, holding) = (made("empty", 0o700), made("holding", 0o700));
    let masked = (0..6).map(|bit| 0o700 | 1 << bit);
    let masked = masked.chain([0o750, 0o500, 0o600, 0o677]);
    let masked: Vec<_> = (masked.map(|mode| (made(&format!("{mode:o}"), mode), mode))).collect();
    let above = [
        ("sticky", 0o1000),
        ("set-group-ID", 0o2000),
        ("set-user-ID", 0o4000),
    ];
    let above = above.map(|(name, bit)| {
        let path = made(name, 0o700 | bit);
        let kept = std::fs::metadata(&path).unwrap().mode() & 0o7000 == bit;
        if !kept {
            eprintln!("not run: the {name} row; this host clears the bit of a new directory");
        }
        kept.then_some(path)
    });
    put(&holding.join("entry"), b"kept").unwrap();
    let link = aside.path().join("link");
    std::os::unix::fs::symlink(&empty, &link).unwrap();
    let mut rows = vec![
        (&link, euid(), "Not a directory".to_owned()),
        (
            &empty,
            euid().wrapping_add(1),
            format!("owned by uid {}", euid()),
        ),
        (&holding, euid(), "holds \"entry\"".to_owned()),
    ];
    rows.extend(
        masked
            .iter()
            .map(|(path, mode)| (path, euid(), format!("mode {mode:o}"))),
    );
    for (path, owner, why) in rows {
        let refused = BuildScratch::held(path.clone(), real, owner).err();
        let refused = refused.unwrap_or_default();
        let named = refused.strip_prefix(&format!("{}: ", path.display()));
        assert!(
            named.is_some_and(|named| named.contains(&why)),
            "{why}: {refused:?}"
        );
    }
    let kept = holding.join("entry").is_file() && empty.is_dir();
    let kept = kept && masked.iter().all(|(path, _)| path.is_dir());
    assert!(kept && link.is_symlink(), "the refused entries");
    for admitted in std::iter::once(&empty).chain(above.iter().flatten()) {
        let held = BuildScratch::held(admitted.clone(), real, euid()).map(drop);
        assert_eq!(held, Ok(()), "{admitted:?}");
        assert!(absent(admitted), "the admitted directory behind its drop");
    }
}

#[test]
fn a_build_scratch_leaves_a_directory_on_another_device_and_a_mount_point_whole_and_reports_each() {
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    let (below, beyond) = (root.join("below"), root.join("beyond"));
    for dir in [&below, &beyond] {
        std::fs::create_dir(dir).unwrap();
        put(&dir.join("kept"), b"kept").unwrap();
    }
    put(&root.join("made"), b"made").unwrap();
    let kept = || std::fs::read_to_string(below.join("kept")).ok();
    let device = scratch.device;
    let real: Mounted<'_> = &super::owner::mount_root;
    let mut listed = Opens::with(&[&below, &beyond], libc::IN_ACCESS);
    let mut left = scratch.walked(device ^ 1, real, Walk::new());
    assert_eq!(listed.taken(), 0, "a directory on another device, listed");
    left.sort();
    let whole = "the file below the boundary";
    assert!(kept().is_some() && beyond.join("kept").is_file(), "{whole}");
    let other = device ^ 1;
    let boundary = format!("a file system boundary, device {device} below device {other}");
    let lines = [&below, &beyond].map(|dir| format!("{}: {boundary}", dir.display()));
    assert_eq!(left, lines);
    assert!(absent(&root.join("made")), "the file beside the boundary");
    let held = BuildScratch::directory(&below).unwrap();
    let inode = held.metadata().unwrap().ino();
    let of_below = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() == inode);
    let unread = |dir: &std::fs::File| match of_below(dir)? {
        true => Err(std::io::Error::other("scripted")),
        false => Ok(false),
    };
    let mount = "a file system boundary, a mount point";
    let rows: [(Mounted<'_>, &str); 2] = [
        (&of_below, mount),
        (&unread, "the mount state is unread: scripted"),
    ];
    let mut listed = Opens::with(&[&below], libc::IN_ACCESS);
    for (mounted, why) in rows {
        listed.taken();
        let left = scratch.walked(device, mounted, Walk::new());
        assert_eq!(listed.taken(), 0, "the refused directory, listed, {why}");
        assert_eq!(kept().as_deref(), Some("kept"), "{whole}, {why}");
        assert_eq!(left, [format!("{}: {why}", below.display())]);
    }
    listed.taken();
    let entries = std::fs::read_dir(&below).unwrap().count();
    assert!(
        entries == 1 && listed.taken() != 0,
        "premise: the watch sees a listing"
    );
    assert_eq!(BuildScratch::boundary(&held, device, real), Ok(()));
    let mounted = BuildScratch::directory(Path::new("/proc")).unwrap();
    let on = mounted.metadata().unwrap().dev();
    let refused = BuildScratch::boundary(&mounted, on, real);
    assert_eq!(refused, Err(mount.to_owned()));
    drop((held, scratch));
    assert!(absent(&root), "the fixture's name behind the drop");
}

#[test]
fn a_build_scratch_refuses_the_directory_it_made_where_it_reads_as_a_mount_point_or_its_mount_state_is_unread()
 {
    let mount = |_: &std::fs::File| Ok(true);
    let unread = |_: &std::fs::File| Err(std::io::Error::other("scripted"));
    let rows: [(Mounted<'_>, &str); 2] = [
        (&mount, "a file system boundary, a mount point"),
        (&unread, "the mount state is unread: scripted"),
    ];
    let executable = std::env::current_exe().unwrap();
    let beside = executable.parent().unwrap();
    for (mounted, why) in rows {
        let refused = BuildScratch::under(beside, "cell-store", mounted)
            .err()
            .unwrap();
        let made = refused.strip_suffix(&format!(": {why}"));
        let removed = |made: &str| made.contains("cell-store-") && absent(Path::new(made));
        assert!(made.is_some_and(removed), "{refused}");
    }
    let admitted = BuildScratch::under(beside, "cell-store", &|_| Ok(false));
    assert_eq!(admitted.map(|scratch| scratch.path().is_dir()), Ok(true));
}

#[test]
fn a_build_scratch_s_cleanup_stops_at_its_entry_budget_and_leaves_a_directory_below_its_greatest_depth()
 {
    let real: Mounted<'_> = &super::owner::mount_root;
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    for dir in ["one", "two"] {
        std::fs::create_dir(root.join(dir)).unwrap();
        for leaf in ["first", "second"] {
            put(&root.join(dir).join(leaf), b"made").unwrap();
        }
    }
    let budget = Walk {
        entries: 5,
        ..Walk::new()
    };
    let left = scratch.walked(scratch.device, real, budget);
    let (emptied, stopped) = match absent(&root.join("one")) {
        true => ("one", "two"),
        false => ("two", "one"),
    };
    let stopped = root.join(stopped);
    let whole = ["first", "second"].map(|leaf| stopped.join(leaf).is_file());
    assert!(
        absent(&root.join(emptied)) && whole == [true; 2],
        "{left:?}"
    );
    let spent = "the cleanup's entry budget is spent";
    assert_eq!(left, [format!("{}: {spent}", stopped.display())]);

    let deeper = stopped.join("deep/deeper");
    std::fs::create_dir(stopped.join("deep")).unwrap();
    std::fs::create_dir(&deeper).unwrap();
    put(&deeper.join("leaf"), b"made").unwrap();
    let shallow = Walk {
        levels: 2,
        ..Walk::new()
    };
    let left = scratch.walked(scratch.device, real, shallow);
    let beside = absent(&stopped.join("first")) && absent(&stopped.join("second"));
    assert!(deeper.join("leaf").is_file() && beside, "{left:?}");
    let depth = "below the cleanup's greatest depth";
    assert_eq!(left, [format!("{}: {depth}", deeper.display())]);
    drop(scratch);
    assert!(absent(&root), "the fixture's name behind the drop");
}

/// The child runs this test alone, so the descriptor table the thread copies and the table `dup3` changes belong to this test's process.
#[test]
fn a_build_scratch_dropped_on_a_thread_with_a_descriptor_table_of_its_own_removes_its_tree_and_leaves_the_leader_s_directory()
 {
    super::tools_tests::on_a_table_of_its_own_in_a_child(
        "storage::device::spdk::hardware_tests::cell::device_tests::a_build_scratch_dropped_on_a_thread_with_a_descriptor_table_of_its_own_removes_its_tree_and_leaves_the_leader_s_directory",
        &[],
        dropped_on_a_thread_with_a_descriptor_table_of_its_own,
    );
}

fn dropped_on_a_thread_with_a_descriptor_table_of_its_own() -> bool {
    use std::os::fd::{AsRawFd, FromRawFd};
    let other = BuildScratch::new();
    put(&other.path().join("sentinel"), b"kept").unwrap();
    let (number, numbered) = std::sync::mpsc::channel();
    let (place, placed) = std::sync::mpsc::channel::<()>();
    let unshared = move || {
        let mut quiet = super::binding::spawn_quiet();
        let scratch = BuildScratch::new();
        // SAFETY: On success, the calling thread uses and drops `scratch.root` in its private descriptor table. In the leader's table, `dup3` replaces the entry at the same number, and the leader closes the replacement.
        if unsafe { super::binding::unshared(&mut quiet, libc::CLONE_FILES) } != 0 {
            return None;
        }
        number.send(scratch.root.as_raw_fd()).unwrap();
        placed.recv().unwrap();
        let root = scratch.path().to_owned();
        put(&root.join("made"), b"made").unwrap();
        drop(scratch);
        Some(root)
    };
    let thread = std::thread::spawn(unshared);
    let Ok(held) = numbered.recv() else {
        assert_eq!(thread.join().unwrap(), None);
        return false;
    };
    // SAFETY: After `unshare`, the thread's `File` owns `held` in its private table. This function owns the leader's copy, which `dup3` replaces.
    let leader = unsafe { libc::dup3(other.root.as_raw_fd(), held, libc::O_CLOEXEC) };
    assert_eq!(leader, held);
    // SAFETY: `dup3` returned `held`, an open descriptor of the leader's table, and `leader` is the one owner of that descriptor.
    let leader = unsafe { std::fs::File::from_raw_fd(leader) };
    let named = std::fs::metadata(format!("/proc/self/fd/{held}"));
    let named = named.map(|meta| (meta.dev(), meta.ino())).ok();
    let premise = "premise: the leader's descriptor of the thread's number";
    assert_eq!(named, Some((other.device, other.inode)), "{premise}");
    place.send(()).unwrap();
    let root = thread.join().unwrap().unwrap();
    let sentinel = std::fs::read_to_string(other.path().join("sentinel"));
    assert_eq!(sentinel.ok().as_deref(), Some("kept"), "the leader's file");
    assert!(absent(&root), "the thread's fixture behind the drop");
    drop(leader);
    true
}

#[test]
fn the_build_scratch_s_lines_reach_their_stream_and_a_stream_that_refuses_them_stops_no_caller() {
    let left = ["one".to_owned(), "two".to_owned()];
    let mut written = Vec::new();
    BuildScratch::told(&left, &mut written);
    let lines = "the build scratch cleanup left one\nthe build scratch cleanup left two\n";
    assert_eq!(String::from_utf8(written).ok().as_deref(), Some(lines));
    let mut full = std::fs::OpenOptions::new();
    let mut full = full.write(true).open("/dev/full").unwrap();
    let refused = std::io::Write::write(&mut full, b"one").map_err(|error| error.kind());
    let premise = "premise: the stream refuses a write";
    assert_eq!(refused, Err(std::io::ErrorKind::StorageFull), "{premise}");
    BuildScratch::told(&left, full);
}

#[test]
fn a_mappings_file_with_an_eni_no_volume_or_another_instance_is_refused() {
    let mappings = Record::sample();
    let (nvme, current) = mappings.standing(Check::Current).unwrap();
    assert!(current);
    assert_eq!(mappings.standing(Check::Boot), Ok((nvme, false)));
    assert!(mappings.standing(Check::Instance).is_err());
    assert!(mappings.standing(Check::Version).is_err());
    let with_eni = mappings.with_eni().standing(Check::Current);
    assert_eq!(with_eni, Err("the mappings file records an ENI".to_owned()));
    assert!(mappings.without_volume().standing(Check::Current).is_err());
    if let Some(local) = mappings.of_another_kind() {
        assert!(local.standing(Check::Current).is_err());
    }
    let unnamed = mappings.swapped("volume", "0000:00:1e.0");
    let unnamed = unnamed.standing(Check::Current);
    assert!(
        unnamed.is_err() || unnamed.is_ok_and(|(nvme, _)| nvme.serial() == "volume"),
        "a record whose volume ID gives no serial stands under a serial it does not record"
    );
}

#[test]
fn the_rig_attaches_the_admitted_volume_of_this_boot_alone() {
    let scratch = Scratch::new();
    let mappings = Record::sample();
    mappings.write(&scratch.anchored());
    let path = super::binding::mappings_path(scratch.path());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let host = mappings.pair();
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let admitted = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&held));
    assert_eq!(admitted.as_ref(), Ok(&held));
    let replaced = admitted_volume(&lock, host, "vol0123456789abcdef1", None);
    assert_eq!(replaced, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&held, "0000:00:1e.0");
    let elsewhere = admitted_volume(&lock, host, "vol0123456789abcdef0", Some(&elsewhere));
    assert_eq!(elsewhere, Err(Refused::new("mappings-volume")));
    let by_serial = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(by_serial.as_ref(), Ok(&held));
    let controller = controller_of(&held, (held.nsid(), held.capacity()));
    assert!(controller.same_namespace(&held));
    let second = controller_of(&held, (held.nsid() + 1, held.capacity()));
    assert!(!second.same_namespace(&held));
    let resized = controller_of(&held, (held.nsid(), held.capacity() + 4096));
    assert!(!resized.same_namespace(&held));
    let rebooted = (host.0, "another boot");
    let stale = admitted_volume(&lock, rebooted, "vol0123456789abcdef0", None);
    assert_eq!(stale, Err(Refused::new("mappings")));
    std::fs::remove_file(&path).unwrap();
    let absent = admitted_volume(&lock, host, "vol0123456789abcdef0", None);
    assert_eq!(absent, Err(Refused::new("mappings")));
}

fn attached(host: &Host, state: &Path, binding: &Recorded) -> Result<Recorded, String> {
    freed(|| match attachable(host, state, binding) {
        Ok((_lock, nvme)) => Ok(nvme),
        Err(refused) if refused.code == "lock" => Err("the owner lock".to_owned()),
        Err(refused) => Err(refused.code),
    })
}

#[test]
fn the_check_ahead_of_the_tenures_holds_the_mappings_file_to_the_admitted_binding_under_the_lock() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    assert_eq!(attached(&host, &state, &held).as_ref(), Ok(&held));
    let elsewhere = moved(&held, "0000:00:1e.0");
    let rehomed = attached(&host, &state, &elsewhere);
    assert_eq!(rehomed, Err("mappings-volume".to_owned()));
    let rebooted = made_host(&scratch.path().join("later"), instance, BOOT);
    assert_ne!(boot, BOOT);
    let stale = attached(&rebooted, &state, &held);
    assert_eq!(stale, Err("mappings".to_owned()));
    let unnamed = made_host(&scratch.path().join("unnamed"), "no instance", boot);
    assert_eq!(attached(&unnamed, &state, &held), Err("host".to_owned()));

    let taken = freed(|| match attachable(&host, &state, &held) {
        Ok(taken) => Ok(taken),
        Err(_) => Err("the owner lock".to_owned()),
    });
    let (lock, nvme) = taken.unwrap();
    assert_eq!(nvme, held);
    assert!(OwnerLock::acquire(&state).is_err());
    let second = attachable(&host, &state, &held).map(|(_, nvme)| nvme);
    assert_eq!(second, Err(Refused::new("lock")));
    drop(lock);
}

#[test]
fn a_stop_mark_planted_behind_the_admission_refuses_the_tenure_under_its_lock_with_no_environment_started()
 {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let marker = state.join("cell-unstopped");
    let starts = Cell::new(0u32);
    let start = |nvme: &Recorded| {
        starts.set(starts.get() + 1);
        Ok(nvme.clone())
    };
    let reads = Cell::new(0u32);
    let read = |state: &std::path::Path, boot: &str| {
        reads.set(reads.get() + 1);
        let outside = OwnerLock::acquire(state);
        assert!(
            outside.is_err(),
            "the mark is read outside the tenure's lock"
        );
        marked(state, boot)
    };
    let tenure = |boot: &str| {
        let began = freed(
            || match unmarked(&host, (&state, boot), &held, read, start) {
                Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
                began => Ok(began),
            },
        );
        began.unwrap()
    };
    let locked = || freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));

    assert_ne!(boot, BOOT);
    let rows = [
        (boot, boot, "unproven in this boot"),
        ("a mark of no boot", boot, "holds no boot's id"),
        (BOOT, "a host of no boot id", "boot id is malformed"),
    ];
    for (mark, boot, text) in rows {
        assert_eq!(retired(&state, boot), Ok(()));
        assert_eq!(marked(&state, boot), Ok(()));
        assert!(!marker.exists());
        std::fs::write(&marker, mark).unwrap();
        let given = marked(&state, boot).unwrap_err();
        assert!(given.contains(text), "{given}");

        let before = reads.get();
        let refused = tenure(boot).map(drop);
        let blocked = Err(Untenured::marked(given));
        assert_eq!(refused, blocked, "the tenure of the mark {mark:?}");
        assert_eq!(reads.get(), before + 1, "the reads of the mark {mark:?}");
        assert_eq!(starts.get(), 0, "an environment started under {mark:?}");
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());

        let other = locked().unwrap();
        let second = unmarked(&host, (&state, boot), &held, read, start).map(drop);
        assert_eq!(second, Err(Untenured::refused("lock".to_owned())));
        assert_eq!((reads.get(), starts.get()), (before + 1, 0));
        assert_eq!(std::fs::read(&marker).unwrap(), mark.as_bytes());
        drop(other);
        std::fs::remove_file(&marker).unwrap();
    }

    let before = reads.get();
    let (lock, nvme) = tenure(boot).unwrap();
    assert_eq!((nvme, starts.get()), (held.clone(), 1));
    assert_eq!(reads.get(), before + 1);
    assert!(OwnerLock::acquire(&state).is_err());
    drop(lock);
    std::fs::write(&marker, BOOT).unwrap();
    drop(tenure(boot).unwrap());
    assert_eq!(starts.get(), 2);
    assert_eq!(std::fs::read(&marker).unwrap(), BOOT.as_bytes());
}

/// When the shape lacks a CPU pair, `unmarked` returns `recovery-cpus` before environment startup and leaves the owner lock available.
#[test]
fn a_tenure_of_a_shape_with_no_cpu_pair_is_refused_ahead_of_the_environment() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let refused = unmarked(&host, (&state, boot), &held, marked, started(None)).map(drop);
    assert_eq!(refused, Err(Untenured::refused("recovery-cpus".to_owned())));
    let free = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    assert!(free.is_ok());
}

#[test]
fn an_attach_whose_lock_holds_another_directory_than_the_state_path_reads_no_mark_and_starts_no_environment()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form's state_held compares no directory");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let linked = scratch.path().join("linked");
    std::os::unix::fs::symlink(&state, &linked).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let (reads, starts) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let read = |_: &std::path::Path, _: &str| -> Result<(), String> {
        reads.set(reads.get() + 1);
        Ok(())
    };
    let start = |_: &Recorded| -> Result<(), Refused> {
        starts.set(starts.get() + 1);
        Ok(())
    };
    let refused = unmarked(&host, (&linked, boot), &held, read, start).map(drop);
    assert_eq!(refused, Err(Untenured::refused("lock".to_owned())));
    assert_eq!(
        (reads.get(), starts.get()),
        (0, 0),
        "the refusal comes ahead of the mark and the environment"
    );
    let free = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    assert!(free.is_ok());
}

#[test]
fn a_tenure_whose_owner_cpu_the_environment_refuses_ends_under_environment() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    let beyond = spdk_sys::RTE_MAX_LCORE;
    let pair = cpus_of(Ok(CpuSet::from_cpus(&[5]).unwrap()), Ok(beyond)).unwrap();
    let refused = unmarked(&host, (&state, boot), &held, marked, started(Some(pair))).map(drop);
    assert_eq!(refused, Err(Untenured::refused("environment".to_owned())));
    let free = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    assert!(free.is_ok());
}

#[test]
fn the_environment_s_initializer_receives_the_owner_cpu_of_its_pair() {
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let set = CpuSet::from_cpus(&[3, 5, 9]).unwrap();
    for owner in [5, 9] {
        let pair = cpus_of(Ok(set), Ok(owner)).unwrap();
        let record = |config: &EnvConfig<'_>| Ok::<_, ()>(config.core);
        let handed = initialized(Some(pair), record)(&held);
        assert_eq!(handed, Ok(owner), "the pair of owner {owner}");
    }
}

#[test]
fn the_value_1_alone_allows_a_host_with_no_iommu() {
    assert!(allows_no_iommu(Some("1")));
    for other in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some("1 "),
        Some("11"),
    ] {
        assert!(!allows_no_iommu(other), "{other:?}");
    }
}

#[test]
fn a_refused_session_draw_and_a_refused_arena_are_values() {
    let scratch = Scratch::new();
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let drawn = authorities(&mut lock, 3);
    assert_eq!(drawn.len(), 3);
    for draw in drawn {
        assert_eq!(draw.err(), Some(Refused::new("store")));
    }
    let oversized = Shape {
        concurrency: u32::MAX - 4,
        ..shape()
    };
    let refused = arena(&oversized, TestPlatform::heap(4096)).err();
    let named = Refused::new("arena concurrency: the buffer pools");
    assert_eq!(refused, Some(named));
    let platform = TestPlatform::heap(4096);
    let log = platform.log();
    let op = Op::MapHuge(crate::storage::os::HugepageSize::TwoMiB);
    platform.fail_at(Fail {
        op,
        ordinal: 1,
        code: crate::storage::os::OsCode(libc::ENOMEM),
        region: None,
    });
    let unmapped = arena(&shape(), platform).err().unwrap();
    assert!(unmapped.code.starts_with("arena "), "{}", unmapped.code);
    assert_eq!(log.calls(op).len(), 1);
    assert!(arena(&shape(), TestPlatform::heap(4096)).is_ok());
}

const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;
const MARKER: u8 = 0xA5;

fn numbers(drawn: &VecDeque<Result<ServingAuthority, Refused>>) -> Vec<u64> {
    (drawn.iter())
        .map(|drawn| {
            drawn
                .as_ref()
                .map_or(0, |authority| authority.session().get())
        })
        .collect()
}

fn refusals(drawn: &VecDeque<Result<ServingAuthority, Refused>>) -> Vec<Option<Refused>> {
    let refusal = |drawn: &Result<ServingAuthority, Refused>| drawn.as_ref().err().cloned();
    drawn.iter().map(refusal).collect()
}

/// The clock advances `now` by `STEP_US` on each successful reading. `left == Some(0)` makes the clock return `None` before advancing `now`.
fn ticking<'c>(
    now: &'c Cell<u64>,
    left: &'c Cell<Option<u32>>,
) -> impl FnMut() -> Option<u64> + 'c {
    move || {
        match left.get() {
            Some(0) => return None,
            Some(readings) => left.set(Some(readings - 1)),
            None => {}
        }
        now.set(now.get() + STEP_US);
        Some(now.get())
    }
}

/// `Draw` holds the state `Stored::draw` reads before `damage` runs and the session numbers held after `Sessions::draw` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Draw {
    opens: usize,
    /// The state directory held no soak store.
    store_absent: bool,
    /// Every byte of the metadata prefix read zero and the state directory held no owner file.
    zeroed: bool,
    /// The rig held no attached driver.
    idle: bool,
    /// The clock's last reading.
    at_us: u64,
    sessions: Vec<u64>,
}

type Damage = fn(&Path);

/// `Stored` draws from the soak store of the state directory through [`Sessions`] and hands the simulated rig the sessions of the last draw for each stretch.
struct Stored<'a, 'b> {
    sim: Sim<'a>,
    sessions: Sessions<'b>,
    /// The authorities of the last draw's sessions, taken under the lock as the draw ends; `over` lends them to the simulated rig.
    taken: VecDeque<Result<ServingAuthority, Refused>>,
    dir: &'b Path,
    prefix: usize,
    stretches: Vec<Stretch>,
    draws: Vec<Draw>,
    /// `damage.1` runs over the state directory in the draw of ordinal `damage.0`, before `Sessions::draw`.
    damage: Option<(usize, Damage)>,
    /// `over` sets `left` to `interrupt.1` readings before it runs the stretch of ordinal `interrupt.0`.
    interrupt: Option<(usize, u32)>,
    retarget: Option<(usize, &'b dyn Fn())>,
    left: &'b Cell<Option<u32>>,
    now: &'b Cell<u64>,
}

impl<'a, 'b> Stored<'a, 'b> {
    fn new(
        arena: &'a BufferArena<crate::storage::test_platform::TestPlatform>,
        plan: &Plan,
        lock: &'b mut OwnerLock,
        dir: &'b Path,
        (now, left): (&'b Cell<u64>, &'b Cell<Option<u32>>),
    ) -> Self {
        Self {
            sim: Sim::new(arena, plan.shape.bytes),
            sessions: Sessions::new(lock),
            taken: VecDeque::new(),
            dir,
            prefix: usize::try_from(plan.shape.prefix().unwrap()).unwrap(),
            stretches: Vec::new(),
            draws: Vec::new(),
            damage: None,
            interrupt: None,
            retarget: None,
            left,
            now,
        }
    }

    fn zeroed(&self) -> bool {
        let owner = state::read(self.dir, state::OWNER).unwrap();
        let prefix = &self.sim.media.borrow()[..self.prefix];
        owner.is_none() && prefix.iter().all(|&byte| byte == 0)
    }
}

impl<'a> Bench<'a> for Stored<'a, '_> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        if let Some((_, readings)) = (self.interrupt).filter(|(at, _)| *at == self.stretches.len())
        {
            self.left.set(Some(readings));
        }
        if let Some((_, retarget)) = (self.retarget).filter(|(at, _)| *at == self.stretches.len()) {
            retarget();
        }
        self.stretches.push(stretch);
        self.sim.drawn = Some(std::mem::take(&mut self.taken));
        let ended = run.stretch(&mut self.sim, stretch);
        self.taken = self.sim.drawn.take().unwrap_or_default();
        ended
    }

    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
    }

    fn held(&self) -> Option<PathBuf> {
        self.sessions.held()
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        let standing = Draw {
            opens,
            store_absent: store_absent(self.dir).unwrap(),
            zeroed: self.zeroed(),
            idle: !self.sim.attached(),
            at_us: self.now.get(),
            sessions: Vec::new(),
        };
        if let Some((_, damage)) = (self.damage).filter(|(at, _)| *at == self.draws.len()) {
            damage(self.dir);
        }
        let drawn = self.sessions.draw(opens);
        self.taken = self.sessions.take();
        self.draws.push(Draw {
            sessions: numbers(&self.taken),
            ..standing
        });
        drawn
    }
}

fn behind_zero(opens: usize, sessions: &[u64]) -> Draw {
    Draw {
        opens,
        store_absent: true,
        zeroed: true,
        idle: true,
        at_us: 0,
        sessions: sessions.to_vec(),
    }
}

fn standings(draws: &[Draw]) -> Vec<Draw> {
    let untimed = |draw: &Draw| Draw {
        at_us: 0,
        ..draw.clone()
    };
    draws.iter().map(untimed).collect()
}

fn leftovers(dir: &Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut left: Vec<String> = (names.filter(|name| name.starts_with("soak-store"))).collect();
    left.sort();
    left
}

/// `stored` uses `scratch.path()` for the owner lock, the draw and the soak store. It writes the mappings and the owner file through `scratch.anchored()`.
fn stored(scratch: &BuildScratch) -> (OwnerLock, Vec<u64>) {
    stored_at(scratch.path(), &scratch.anchored())
}

/// `stored_at` acquires the owner lock at `dir`, uses the soak store there, and writes mappings through `held`. The draw reads mappings through `dir`. If the paths resolve to different directories, `dir` must contain a mappings record when the draw runs. `stored_at` publishes the owner file through `held` after the draw succeeds.
fn stored_at(dir: &Path, held: &Path) -> (OwnerLock, Vec<u64>) {
    Record::sample().write(held);
    let mut lock = OwnerLock::acquire(dir).unwrap();
    let earlier = numbers(&taken_authorities(&mut lock, 3));
    assert!(earlier[0] > 0 && earlier.windows(2).all(|pair| pair[0] < pair[1]));
    state::publish(held, state::OWNER, b"an earlier owner file\n").unwrap();
    (lock, earlier)
}

/// `stored` locks the directory at the fixture's name and reads the mappings file beside that lock, so the substitute holds a mappings record before the call.
#[test]
fn a_stored_fixture_whose_name_holds_another_directory_writes_its_records_into_the_directory_it_holds()
 {
    let (aside, other) = (BuildScratch::new(), BuildScratch::new());
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    let mappings = super::binding::mappings_path(Path::new(""));
    let held = scratch.anchored();
    Record::sample().write(&other.anchored());
    let planted = std::fs::File::open(other.anchored().join(&mappings)).unwrap();
    let mut substituted = Substituted::new(&root, &moved, other.path());
    let (lock, _) = stored(&scratch);
    drop(lock);
    let by_name = ["bind.lock", "mappings", "soak-store"];
    assert_eq!(listed(&root), by_name, "the substitute behind `stored`");
    state::installed(&root.join(&mappings), &planted).expect("the substitute's mappings file");
    let mut written = vec![state::OWNER.into(), mappings.into_os_string()];
    written.sort();
    assert_eq!(listed(&held), written, "the held directory behind `stored`");
    let owner = state::read(&held, state::OWNER).unwrap();
    let text = Some("an earlier owner file\n");
    assert_eq!(owner.as_deref(), text, "the owner record of `stored`");
    substituted.restored().unwrap();
    state::installed(&root, &scratch.root).expect("the held directory, back at its name");
    state::installed(other.path(), &other.root).expect("the substitute, back at its own name");
}

/// A run draws twice, each time with no store standing, the metadata prefix and the owner file gone and no driver attached: directly behind a zeroing that ran to its end. Each draw starts the sessions of a fresh store, the load's and the restart's opens take sessions of the first draw, the refill's open takes one of the second, and the store that stands behind the run gives the session that follows the second draw's.
#[test]
fn each_draw_stands_behind_a_zeroing_that_ran_to_its_end_and_each_open_takes_its_session() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
    assert!(!bench.zeroed() && !store_absent(dir).unwrap());
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(ran.cut, None);
    let order = [
        Stretch::Zero,
        Stretch::Serve,
        Stretch::Zero,
        Stretch::Refill,
    ];
    assert_eq!(bench.stretches, order);
    let first = &bench.draws[0].sessions;
    assert_eq!((first.len(), &first[..3]), (4, &earlier[..]));
    assert!(first[2] < first[3]);
    let expected = [behind_zero(2, first), behind_zero(1, &first[..2])];
    assert_eq!(standings(&bench.draws), expected);
    let (_, _, phases) = form(ran.samples.text());
    let names: Vec<&str> = phases.iter().map(|phase| phase.name.as_str()).collect();
    assert_eq!(names, ["load", "steady", "saturation", "restart", "refill"]);
    let (load, restart, refill) = (&phases[0], &phases[3], &phases[4]);
    assert!(bench.draws[0].at_us < load.begin_us);
    assert!(
        restart
            .end_us
            .is_some_and(|end_us| end_us < bench.draws[1].at_us)
    );
    assert!(bench.draws[1].at_us < refill.begin_us);
    let taken: Vec<u64> = (ran.opens.iter())
        .map(|open| open.session.unwrap())
        .collect();
    assert_eq!(taken.len(), 3);
    assert_eq!((taken[0], taken[2]), (first[0], first[0]));
    assert!(taken[0] < taken[1] && first.contains(&taken[1]));
    let draws = bench.draws.clone();
    drop(bench);
    assert_eq!(
        numbers(&taken_authorities(&mut lock, 1)),
        [draws[0].sessions[2]]
    );
    assert_eq!(leftovers(dir), ["soak-store"]);
}

/// A second zeroing that the clock cuts behind its first write keeps the store, which still gives a session above every session of the run's opens. The next run over the same medium and state directory zeroes first, draws from a fresh store behind that zeroing, and opens cold with no owner file under the first session of that draw.
#[test]
fn a_zeroing_cut_before_its_end_keeps_the_store_and_the_next_run_draws_behind_its_own_zeroing() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.interrupt = Some((2, 4));
    let cut = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(cut.cut, Some(Cut::new("clock")));
    let order = [Stretch::Zero, Stretch::Serve, Stretch::Zero];
    assert_eq!((&bench.stretches[..], bench.draws.len()), (&order[..], 1));
    let first = bench.draws[0].sessions.clone();
    assert_eq!(standings(&bench.draws), [behind_zero(2, &first)]);
    let span = super::owner::BUFFER_BYTES as usize;
    assert!(span < bench.prefix);
    let written = bench.sim.media.borrow()[..bench.prefix].to_vec();
    assert!(written[..span].iter().all(|&byte| byte == 0));
    assert!(written[span..].iter().any(|&byte| byte != 0));
    assert!(!bench.sim.attached() && !store_absent(dir).unwrap());
    let media = Rc::clone(&bench.sim.media);
    drop(bench);
    let last = (cut.opens.iter()).filter_map(|open| open.session).max();
    let next = numbers(&taken_authorities(&mut lock, 1));
    assert!(last.is_some_and(|last| first.contains(&last) && last < next[0]));
    assert!(first[3] < next[0]);

    left.set(None);
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.sim.media = media;
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    assert_eq!(ran.cut, None);
    assert_eq!(&first[..3], &earlier[..]);
    let expected = [behind_zero(2, &first), behind_zero(1, &first[..2])];
    assert_eq!(standings(&bench.draws), expected);
    let load = &ran.opens[0];
    assert_eq!(
        (load.open, load.owner_file, load.fallback),
        (Opened::Cold, false, false)
    );
    assert_eq!(load.session, Some(first[0]));
    assert_eq!(leftovers(dir), ["soak-store"]);
}

fn unreadable_watermark(dir: &Path) {
    let store = dir.join("soak-store");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&store)
        .unwrap();
    let watermark = store.join("watermark");
    std::fs::write(&watermark, b"no watermark\n").unwrap();
    std::fs::set_permissions(watermark, PermissionsExt::from_mode(0o600)).unwrap();
}

fn no_mappings(dir: &Path) {
    std::fs::remove_file(super::binding::mappings_path(dir)).unwrap();
}

/// After the second zeroing, a refused draw triggers store removal and one retry from a fresh store. A successful retry opens the refill under the fresh store's first session. An unanswered draw cuts the run with `UNANSWERED` before the refill opens.
#[test]
fn a_refused_draw_behind_a_zeroing_is_drawn_again_from_a_fresh_store_and_an_unanswered_one_cuts_the_run()
 {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.damage = Some((1, unreadable_watermark));
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        assert_eq!(ran.cut, Some(Cut::new(UNANSWERED)));
        assert_eq!(leftovers(dir), ["soak-store"]);
        return;
    }
    assert_eq!(ran.cut, None);
    let expected = [
        behind_zero(2, &bench.draws[0].sessions),
        behind_zero(1, &earlier[..2]),
    ];
    assert_eq!(standings(&bench.draws), expected);
    assert_eq!(ran.opens[2].session, Some(earlier[0]));
    assert!(!dir.join(KEPT).exists());
    assert_eq!(leftovers(dir), ["soak-store"]);
    drop(bench);
    assert_eq!(numbers(&taken_authorities(&mut lock, 1)), [earlier[2]]);

    let mut bench = Stored::new(&arena, &plan, &mut lock, dir, (&now, &left));
    bench.damage = Some((1, no_mappings));
    let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
    let refused = Cut::new(UNANSWERED);
    assert_eq!(ran.cut, Some(refused));
    let order = [Stretch::Zero, Stretch::Serve, Stretch::Zero];
    assert_eq!((&bench.stretches[..], ran.opens.len()), (&order[..], 2));
    assert_eq!(standings(&bench.draws)[1], behind_zero(1, &[]));
    assert!(bench.zeroed() && store_absent(dir).unwrap());
    assert_eq!(leftovers(dir), Vec::<String>::new());
}

type Entries = Vec<(PathBuf, Option<Vec<u8>>)>;

fn entries(dir: &Path) -> Entries {
    let mut found = Vec::new();
    let names = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<PathBuf> = names.map(|entry| entry.unwrap().path()).collect();
    names.sort();
    for path in names {
        if path.is_dir() {
            found.push((path.clone(), None));
            found.extend(entries(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            found.push((path, Some(bytes)));
        }
    }
    found
}

/// A refused draw retires the store in the lock's state directory, the one the draw read, and draws again from a fresh store there: the refusing store's watermark does not read, so the sessions the second draw gives come from a store made behind the removal. They are given whether the fresh store reads its own identity or repeats the removed store's. A second state directory keeps its store's identity and every byte.
#[test]
fn a_refused_draw_retires_the_store_of_the_lock_s_directory_and_no_store_of_another() {
    for repeats in [false, true] {
        let (ours, other) = (BuildScratch::new(), BuildScratch::new());
        let (_held, _) = stored(&other);
        let store = other.path().join("soak-store");
        let standing = || {
            let root = std::fs::File::open(&store).ok();
            let born = root.map(|root| identity(&root).unwrap().1);
            (born, entries(other.path()))
        };
        let before = standing();
        Record::sample().write(&ours.anchored());
        let mut lock = OwnerLock::acquire(ours.path()).unwrap();
        unreadable_watermark(ours.path());
        let refusing = identity_of(&ours.path().join("soak-store"));
        let mut sessions = Sessions::new(&mut lock);
        let repeating = repeats.then(|| Repeating::of(&refusing));
        let drawn = sessions.draw(1);
        let taken = numbers(&sessions.take());
        drop(repeating);
        assert_eq!(standing(), before, "the other directory's store: {repeats}");
        if include_str!("binding.rs") == include_str!("binding_start.rs") {
            assert_eq!(drawn, Err(Cut::new(UNANSWERED)), "{repeats}");
            assert!(taken.is_empty(), "{repeats}: {taken:?}");
            let stands = identity_of(&ours.path().join("soak-store"));
            assert_eq!(stands, refusing, "{repeats}");
            continue;
        }
        assert_eq!(drawn, Ok(()), "{repeats}");
        assert!(
            taken.len() == 2 && 0 < taken[0] && taken[0] < taken[1],
            "{repeats}: {taken:?}"
        );
        assert_eq!(leftovers(ours.path()), ["soak-store"], "{repeats}");
    }
}

/// For a mismatched, missing, relative, or final-symlink state path, `five_phases` returns the same `Cut` as `admits` before the first open, stretch, draw, or zeroing. The media prefix and both state directories stay unchanged. When an ancestor symlink leads to the lock's directory, `admits` returns its canonical path.
#[test]
fn a_run_over_another_directory_than_the_lock_s_is_cut_ahead_of_its_first_zeroing() {
    let (plan, ours, other) = (plan(), BuildScratch::new(), BuildScratch::new());
    let (mut lock, _) = stored(&ours);
    let (_held, _) = stored(&other);
    let standing = |scratch: &BuildScratch| {
        let store = identity_of(&scratch.path().join("soak-store"));
        (store, entries(scratch.path()))
    };
    let before = (standing(&ours), standing(&other));
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let links = BuildScratch::new();
    let (linked, missing) = (links.path().join("ours"), links.path().join("missing"));
    std::os::unix::fs::symlink(ours.path(), &linked).unwrap();
    let above = links.path().join("above");
    std::os::unix::fs::symlink(ours.path().parent().unwrap(), &above).unwrap();
    let through = above.join(ours.path().file_name().unwrap());
    let held = std::fs::canonicalize(ours.path()).unwrap();
    let upward = std::env::current_dir().unwrap();
    let upward = upward.components().skip(1).map(|_| "..");
    let relative = upward.collect::<PathBuf>();
    let relative = relative.join(held.strip_prefix("/").unwrap());
    assert_eq!(std::fs::canonicalize(&relative).unwrap(), held);
    let another = Cut::new("state-directory: the owner lock holds another");
    let unresolved = Cut::new("state-directory NotFound");
    let rows = [
        (other.path(), another),
        (missing.as_path(), unresolved),
        (relative.as_path(), Cut::new("state-directory")),
        (linked.as_path(), private()),
    ];
    let mut bench = Stored::new(&arena, &plan, &mut lock, other.path(), (&now, &left));
    bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
    for (dir, cut) in rows.clone() {
        let ran = five_phases(&mut bench, dir, &plan, &tape, ticking(&now, &left));
        assert_eq!(ran.cut.as_ref(), Some(&cut), "{dir:?}");
        assert!(bench.stretches.is_empty() && bench.draws.is_empty() && ran.opens.is_empty());
        let medium = bench.sim.media.borrow()[..bench.prefix].to_vec();
        assert!(medium.iter().all(|&byte| byte == MARKER));
        assert_eq!((standing(&ours), standing(&other)), before, "{dir:?}");
        assert_eq!(bench.admits(dir), Err(cut), "{dir:?}");
    }
    assert_eq!(bench.admits(ours.path()).as_ref(), Ok(&held));
    assert_eq!(bench.admits(&through).as_ref(), Ok(&held));
    let env = crate::native::Environment::detached();
    let mut device = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: String::new(),
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        tick: plan.shape.tick(),
        bounded: plan.shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    for (dir, cut) in rows {
        assert_eq!(admitted(&device, dir), Err(cut.clone()), "{dir:?}");
        let ran = five_phases(&mut device, dir, &plan, &tape, ticking(&now, &left));
        assert_eq!((ran.cut, ran.opens.len()), (Some(cut), 0), "{dir:?}");
        assert_eq!((standing(&ours), standing(&other)), before, "{dir:?}");
    }
    assert_eq!(admitted(&device, ours.path()).as_ref(), Ok(&held));
    assert_eq!(admitted(&device, &through).as_ref(), Ok(&held));
}

fn admitted<'a, B: Bench<'a>>(bench: &B, dir: &Path) -> Result<PathBuf, Cut> {
    bench.admits(dir)
}

fn private() -> Cut {
    Cut::new("the state directory is no private directory")
}

#[test]
fn a_state_directory_replaced_behind_the_load_s_open_takes_no_owner_or_scope_line_of_its_clean_stop()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let (plan, ours) = (plan(), BuildScratch::new());
    let (locked, aside) = (ours.path().join("state"), ours.path().join("aside"));
    let private = || std::fs::DirBuilder::new().mode(0o700).create(&locked);
    private().unwrap();
    let stored = ours.with_state(|held| stored_at(&locked, held));
    let (mut lock, _) = stored.unwrap();
    let (armed, swapped) = (Cell::new(false), Cell::new(false));
    let arm = || armed.set(true);
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, &locked, (&now, &left));
    bench.retarget = Some((1, &arm));
    bench.interrupt = Some((2, 0));
    let (media, prefix) = (Rc::clone(&bench.sim.media), bench.prefix);
    let published = std::cell::RefCell::new(None);
    let mut tick = ticking(&now, &left);
    let clock = || {
        let formatted = || media.borrow()[..prefix].iter().any(|&byte| byte != 0);
        if armed.get() && !swapped.get() && formatted() {
            let unpublished = state::read(&locked, state::OWNER).unwrap();
            assert_eq!(unpublished, None, "the swap stands ahead of the clean stop");
            std::fs::rename(&locked, &aside).unwrap();
            private().unwrap();
            swapped.set(true);
        }
        if swapped.get() && published.borrow().is_none() {
            *published.borrow_mut() = state::read(&aside, state::OWNER).unwrap();
        }
        tick()
    };
    let ran = five_phases(&mut bench, &locked, &plan, &tape, clock);
    assert!(swapped.get(), "the swap stands behind the load's format");
    assert_eq!(ran.cut, Some(Cut::new("clock")), "the second zeroing");
    let order = [Stretch::Zero, Stretch::Serve, Stretch::Zero];
    assert_eq!(bench.stretches, order);
    let none = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&locked), none, "the substitute");
    let opens: Vec<_> = (ran.opens.iter())
        .map(|open| (open.open, open.owner_file, open.fallback))
        .collect();
    let read = [(Opened::Cold, false, false), (Opened::Cold, true, true)];
    assert_eq!(opens, read, "the restart finds the owner file");
    let retired = state::read(&aside, state::OWNER).unwrap();
    assert_eq!(retired, None, "the restart retires the held owner file");
    let owner: Option<String> = published.into_inner();
    let owner = owner.expect("the held directory's owner line");
    let scope = state::read(&aside, state::SCOPE).unwrap();
    let scope = scope.expect("the held directory's scope line");
    let scope = super::owner::OwnerScope::parse(&scope);
    let digest = super::tools::sha256_of(owner.as_bytes());
    assert_eq!(scope.map(|scope| scope.owner_sha256), Some(digest));
}

/// If an ancestor symlink changes target after admission, the run continues in the lock's directory. Each draw finds that directory zeroed with its store removed, and the symlink's new target keeps its owner file, its store's identity and every byte of its records.
#[test]
fn a_linked_ancestor_retargeted_behind_the_admission_leaves_the_run_in_the_lock_s_directory() {
    for at in [0, 2] {
        let (plan, links) = (plan(), BuildScratch::new());
        let (ours, other) = (BuildScratch::new(), BuildScratch::new());
        let (locked, elsewhere) = (ours.path().join("state"), other.path().join("state"));
        for dir in [&locked, &elsewhere] {
            std::fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let alias = links.path().join("alias");
        std::os::unix::fs::symlink(ours.path(), &alias).unwrap();
        let given = alias.join("state");
        let stored = other.with_state(|held| stored_at(&elsewhere, held));
        let (_held, _) = stored.unwrap();
        let stored = ours.with_state(|held| stored_at(&given, held));
        let (mut lock, earlier) = stored.unwrap();
        let standing = || {
            let root = std::fs::File::open(elsewhere.join("soak-store")).ok();
            let born = root.map(|root| identity(&root).unwrap().1);
            let owner = state::read(&elsewhere, state::OWNER).unwrap();
            (born, owner, entries(&elsewhere))
        };
        let before = standing();
        assert!(before.0.is_some() && before.1.is_some());
        let retarget = || {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        };
        let tape = Tape::parse(TAPE).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
        let mut bench = Stored::new(&arena, &plan, &mut lock, &locked, (&now, &left));
        bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
        bench.retarget = Some((at, &retarget));
        let ran = five_phases(&mut bench, &given, &plan, &tape, ticking(&now, &left));
        let resolved = std::fs::canonicalize(&given).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&elsewhere).unwrap());
        let after = standing();
        assert_eq!(
            after.1, before.1,
            "the other owner file, retargeted at {at}"
        );
        assert_eq!(after.0, before.0, "the other store, retargeted at {at}");
        assert!(after.2 == before.2, "the other records, retargeted at {at}");
        assert_eq!(ran.cut, None, "retargeted at {at}");
        let order = [
            Stretch::Zero,
            Stretch::Serve,
            Stretch::Zero,
            Stretch::Refill,
        ];
        assert_eq!(bench.stretches, order);
        let first = &bench.draws[0].sessions;
        assert_eq!((first.len(), &first[..3]), (4, &earlier[..]));
        let expected = [behind_zero(2, first), behind_zero(1, &first[..2])];
        assert_eq!(standings(&bench.draws), expected, "retargeted at {at}");
        let taken: Vec<Option<u64>> = ran.opens.iter().map(|open| open.session).collect();
        assert_eq!(taken.len(), 3);
        assert_eq!((taken[0], taken[2]), (Some(first[0]), Some(first[0])));
        let restart = &ran.opens[1];
        assert_eq!(
            (restart.owner_file, restart.session),
            (true, Some(first[2])),
            "{restart:?}"
        );
        assert_eq!(leftovers(&locked), ["soak-store"]);
    }
}

#[test]
fn a_directory_that_takes_the_state_path_behind_the_admission_keeps_its_owner_file_through_the_opens()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    for swap in [
        "ahead of the load's open",
        "behind the load's open",
        "ahead of the refill",
    ] {
        let (plan, ours) = (plan(), BuildScratch::new());
        let (locked, aside) = (ours.path().join("state"), ours.path().join("aside"));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&locked)
            .unwrap();
        let stored = ours.with_state(|held| stored_at(&locked, held));
        let (mut lock, _) = stored.unwrap();
        let held = super::binding::held_state(&lock);
        let theirs = locked.join(state::OWNER);
        let (armed, swapped) = (Cell::new(false), Cell::new(false));
        let retarget = || {
            std::fs::rename(&locked, &aside).unwrap();
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&locked)
                .unwrap();
            std::fs::write(&theirs, "another owner file\n").unwrap();
            swapped.set(true);
        };
        let arm = || armed.set(true);
        let tape = Tape::parse(TAPE).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
        let mut bench = Stored::new(&arena, &plan, &mut lock, &held, (&now, &left));
        bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
        let (media, prefix) = (Rc::clone(&bench.sim.media), bench.prefix);
        bench.retarget = Some(match swap {
            "ahead of the load's open" => (1, &retarget),
            "behind the load's open" => (1, &arm),
            _ => (3, &retarget),
        });
        let mut tick = ticking(&now, &left);
        let formatted = || {
            let read = media.try_borrow().ok();
            read.is_some_and(|media| media[..prefix].iter().any(|&byte| byte != 0))
        };
        let clock = || {
            if armed.get() && !swapped.get() && formatted() {
                retarget();
            }
            tick()
        };
        let ran = five_phases(&mut bench, &locked, &plan, &tape, clock);
        assert!(swapped.get(), "premise: the path was re-pointed {swap}");
        let kept = std::fs::read_to_string(&theirs).ok();
        let other = Some("another owner file\n");
        assert_eq!(kept.as_deref(), other, "re-pointed {swap}");
        let names = [state::OWNER];
        assert_eq!(listed(&locked), names, "the directory at the path, {swap}");
        let read: Vec<bool> = ran.opens.iter().map(|open| open.owner_file).collect();
        let expected: &[bool] = match swap {
            "ahead of the refill" => &[false, true, false],
            _ => &[false, true],
        };
        assert_eq!(read, expected, "each open reads the held directory, {swap}");
    }
}

#[test]
fn the_tenure_reads_its_stop_mark_in_the_directory_its_lock_holds() {
    let _quiet = super::binding::spawn_quiet();
    let (scratch, links) = (Scratch::new(), Scratch::new());
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o750)).unwrap();
    let alias = links.path().join("alias");
    std::os::unix::fs::symlink(scratch.path(), &alias).unwrap();
    let given = alias.join("state");
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (held, _) = mappings.standing(Check::Current).unwrap();
    std::fs::write(state.join("probe"), b"held").unwrap();
    let (aside, at) = (scratch.path().join("aside"), state.clone());
    let read_in = std::cell::RefCell::new(None);
    // Only the locked directory contains `probe`, so reading `held` during the swap confirms the reader's path still reaches that directory.
    let read = |state: &Path, _: &str| {
        std::fs::rename(&at, &aside).unwrap();
        std::fs::create_dir(&at).unwrap();
        let reached = std::fs::read(state.join("probe")).ok();
        std::fs::remove_dir(&at).unwrap();
        std::fs::rename(&aside, &at).unwrap();
        read_in.replace(Some((state.to_owned(), reached)));
        Ok(())
    };
    let start = |nvme: &Recorded| Ok(nvme.clone());
    let began = freed(
        || match unmarked(&host, (&given, boot), &held, read, start) {
            Err(refused) if refused.why() == "lock" => Err("the owner lock".to_owned()),
            began => Ok(began),
        },
    );
    let (lock, _) = began.unwrap().unwrap();
    let locked = std::fs::canonicalize(&state).unwrap();
    assert_ne!(given, locked);
    let (read, reached) = read_in.take().unwrap();
    assert_eq!(std::fs::canonicalize(read).unwrap(), locked);
    if include_str!("binding.rs") != include_str!("binding_start.rs") {
        let held = Some(b"held".to_vec());
        assert_eq!(
            reached, held,
            "the reader's path reaches the locked directory"
        );
    }
    assert_eq!(held_dir(&lock, &given), Err(private()));
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(held_dir(&lock, &given), Ok(locked));
}

#[test]
fn the_admission_reads_the_owner_and_the_mode_of_the_directory_it_returns() {
    for (locked_mode, other_mode) in [(0o700, 0o750), (0o750, 0o700)] {
        let (ours, other, links) = (Scratch::new(), Scratch::new(), Scratch::new());
        let (locked, elsewhere) = (ours.path().join("state"), other.path().join("state"));
        for (dir, mode) in [(&locked, locked_mode), (&elsewhere, other_mode)] {
            std::fs::create_dir(dir).unwrap();
            std::fs::set_permissions(dir, PermissionsExt::from_mode(mode)).unwrap();
        }
        let alias = links.path().join("alias");
        std::os::unix::fs::symlink(ours.path(), &alias).unwrap();
        let given = alias.join("state");
        let lock = freed(|| OwnerLock::acquire(&given).map_err(|_| "the owner lock".to_owned()));
        let lock = lock.unwrap();
        let held = std::fs::canonicalize(&locked).unwrap();
        let switched = || {
            std::fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        };
        let admitted = held_dir_with(&lock, &given, switched);
        let through = std::fs::canonicalize(&given).unwrap();
        assert_eq!(through, std::fs::canonicalize(&elsewhere).unwrap());
        let expected = match locked_mode {
            0o700 => Ok(held),
            _ => Err(private()),
        };
        assert_eq!(admitted, expected, "{locked_mode:o} {other_mode:o}");
    }
}

fn identity_of(root: &Path) -> String {
    identity(&std::fs::File::open(root).unwrap()).unwrap().1
}

/// Store removal publishes the retirement marker, syncs the directory after renaming the store to staging, syncs it again after removing staging, then unlinks the marker and syncs the directory.
fn retirement() -> [RecordStep; 14] {
    let [first, second, third, fourth] =
        match include_str!("binding.rs") == include_str!("binding_start.rs") {
            true => [
                super::owner_tests::writer_step("TemporaryUnlink"),
                RecordStep::Create,
                RecordStep::Write,
                RecordStep::FileSync,
            ],
            false => [
                RecordStep::Create,
                RecordStep::Write,
                RecordStep::FileSync,
                super::owner_tests::link_step(),
            ],
        };
    [
        first,
        second,
        third,
        fourth,
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ]
}

fn marker_create() -> usize {
    usize::from(include_str!("binding.rs") == include_str!("binding_start.rs"))
}

fn marker_file_sync() -> usize {
    marker_create() + 2
}

const MARKER_LINK: usize = 3;
const MARKER_RENAME: usize = 4;
const SYNC_BEHIND_MARKER: usize = 6;
const SYNC_BEHIND_STAGING: usize = 8;
const SYNC_BEHIND_REMOVAL: usize = 10;
const MARKER_UNLINK: usize = 11;
const SYNC_BEHIND_UNLINK: usize = 13;

fn retirement_steps() -> Vec<RecordStep> {
    let scratch = BuildScratch::new();
    unreadable_watermark(scratch.path());
    let removal = || remove_store(scratch.path());
    let (removed, reached) = scripted(Vec::new(), Box::new(|_| {}), removal);
    assert_eq!(removed, Ok(()));
    assert_eq!(leftovers(scratch.path()), Vec::<String>::new());
    steps_of(reached)
}

/// `refusing_behind_zero` returns the owner lock, the first sessions from the store used before zeroing, and the identity of the store installed at `soak-store` with an unreadable watermark after zeroing.
fn refusing_behind_zero(
    scratch: &BuildScratch,
    rig: &mut Sim<'_>,
) -> (OwnerLock, Vec<u64>, String) {
    let dir = scratch.path();
    let (lock, earlier) = stored(scratch);
    assert_eq!(zero(rig, dir, &shape(), &mut || Ok(())), Ok(()));
    assert_eq!(leftovers(dir), Vec::<String>::new());
    unreadable_watermark(dir);
    let refusing = identity_of(&dir.join("soak-store"));
    (lock, earlier, refusing)
}

fn opened_under(
    rig: &mut Sim<'_>,
    dir: &Path,
    taken: VecDeque<Result<ServingAuthority, Refused>>,
) -> (Opened, Option<u64>) {
    rig.drawn = Some(taken);
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &shape(), &storages, &mut || Ok(()));
    let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    clean_stop(rig, tenure, &mut || Ok(())).unwrap();
    assert!(!record.fallback, "{record:?}");
    (record.open, record.session)
}

/// Settlement and recovery, recovery first where `cut` is set, must each preserve `created` at `soak-store` and allow the device to reopen warm with a session greater than its last open's session (`roots`).
fn settled_and_recovered_under(
    rig: &mut Sim<'_>,
    (dir, lock): (&Path, &mut OwnerLock),
    (created, cut): (&str, bool),
    mut roots: u64,
) {
    type Step<'s> = (&'s str, &'s dyn Fn() -> Result<(), Cut>);
    let mut steps: [Step<'_>; 2] = [
        ("the settlement", &|| settle_store(dir, true)),
        ("the next start", &|| recover_store(dir)),
    ];
    if cut {
        steps.reverse();
    }
    for (step, run) in steps {
        assert_eq!(run(), Ok(()), "{step}");
        assert_eq!(identity_of(&dir.join("soak-store")), created, "{step}");
        assert!(!dir.join(KEPT).exists() && !dir.join(KEEPING).exists());
        let next = taken_authorities(lock, 2);
        let session = numbers(&next)[0];
        assert!(session > roots, "{step}: {session} {roots}");
        let warm = opened_under(rig, dir, next);
        assert_eq!(warm, (Opened::Warm, Some(session)), "{step}");
        roots = session;
    }
}

struct Batched {
    batch: usize,
    position: usize,
    drawn: Option<super::device::Queued>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    Eager,
    Deferred,
    Refused,
}

/// After a refused draw, one removal completes through its last `DirectorySync` before the retry, and the retry finds the list of store entries empty. An eager retry creates the replacement store; a deferred retry leaves creation to the next take. The replacement gives the first sessions of a store, whether it reads its own identity or repeats the removed store's. It retains the `soak-store` name through settlement and recovery, and the device reopens warm under its sessions. A second refusal ends the run after two draws; the next take creates a fresh store.
#[test]
fn a_store_refused_behind_a_zeroing_is_removed_before_the_second_draw_and_no_later_step_installs_it()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    assert_eq!(retirement_steps(), retirement());
    let seconds = [Second::Eager, Second::Deferred, Second::Refused];
    for ((second, refused), repeats) in seconds
        .into_iter()
        .flat_map(|second| (0..3).map(move |at| (second, at)))
        .flat_map(|row| [false, true].map(|repeats| (row, repeats)))
    {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (mut lock, earlier, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let noted = Rc::clone(&seen);
        let (mut calls, mut ahead, mut found) = (0, 0, None);
        let draw = || {
            calls += 1;
            let batch = calls;
            let of = |position, drawn| Batched {
                batch,
                position,
                drawn,
            };
            if calls == 1 {
                let mut first: VecDeque<_> = (0..3).map(|at| Ok(of(at, None))).collect();
                first[refused] = authorities(&mut lock, 1)
                    .pop_front()
                    .unwrap()
                    .map(|drawn| of(refused, Some(drawn)));
                ahead = seen.borrow().len();
                return first;
            }
            found = Some((leftovers(dir), seen.borrow()[ahead..].to_vec()));
            match second {
                Second::Eager => {
                    let drawn = authorities(&mut lock, 2).into_iter().enumerate();
                    drawn
                        .map(|(at, drawn)| drawn.map(|drawn| of(at, Some(drawn))))
                        .collect()
                }
                Second::Deferred => VecDeque::from([Ok(of(0, None))]),
                Second::Refused => VecDeque::from([Ok(of(0, None)), Err(Refused::new("store"))]),
            }
        };
        let observe = Box::new(move |step| noted.borrow_mut().push(step));
        let repeating = repeats.then(|| Repeating::of(&refusing));
        let (drawn, _) = scripted(Vec::new(), observe, || drawn_behind_zero(dir, draw));
        let case = format!("{second:?}, the first batch's refusal at {refused}, {repeats}");
        assert_eq!(calls, 2, "{case}");
        let at_redraw = (Vec::<String>::new(), retirement().to_vec());
        assert_eq!(found, Some(at_redraw), "{case}");
        if second == Second::Refused {
            let twice = Cut::new("the soak store refuses a session");
            assert_eq!(drawn.err(), Some(twice), "{case}");
            assert_eq!(recover_store(dir), Ok(()));
            assert_eq!(leftovers(dir), Vec::<String>::new());
            let fresh = numbers(&taken_authorities(&mut lock, 1));
            drop(repeating);
            assert_eq!(
                (fresh, leftovers(dir)),
                (vec![earlier[0]], vec!["soak-store".to_owned()])
            );
            continue;
        }
        let drawn: Vec<Batched> = drawn.unwrap().into_iter().map(Result::unwrap).collect();
        let places: Vec<(usize, usize)> = drawn
            .iter()
            .map(|drawn| (drawn.batch, drawn.position))
            .collect();
        let of_the_second = if second == Second::Eager {
            vec![(2, 0), (2, 1)]
        } else {
            vec![(2, 0)]
        };
        assert_eq!(places, of_the_second, "{case}");
        let mut taken = VecDeque::new();
        for drawn in drawn.into_iter().filter_map(|drawn| drawn.drawn) {
            taken.push_back(Ok(drawn.take(&lock).unwrap().authority));
        }
        if second == Second::Deferred {
            assert_eq!(leftovers(dir), Vec::<String>::new());
            taken = taken_authorities(&mut lock, 2);
        }
        drop(repeating);
        assert_eq!(numbers(&taken), &earlier[..2], "{case}");
        let created = identity_of(&dir.join("soak-store"));
        let cold = opened_under(&mut rig, dir, taken);
        assert_eq!(cold, (Opened::Cold, Some(earlier[0])), "{case}");
        settled_and_recovered_under(&mut rig, (dir, &mut lock), (&created, false), earlier[0]);
        assert_eq!(leftovers(dir), ["soak-store"], "{case}");
    }
}

#[test]
fn a_removal_cut_behind_a_refused_draw_makes_one_draw_and_no_later_step_installs_a_store() {
    assert_eq!(retirement_steps(), retirement());
    let marked = ["soak-store", RETIRING];
    let staged = ["soak-store.removed", RETIRING];
    let cuts: [(&str, usize, &[&str]); 7] = [
        ("the marker's file sync", marker_file_sync(), &marked[..1]),
        ("the marker's rename", MARKER_RENAME, &marked[..1]),
        (
            "the sync behind the marker's rename",
            SYNC_BEHIND_MARKER,
            &marked,
        ),
        (
            "the sync behind the store's rename",
            SYNC_BEHIND_STAGING,
            &staged,
        ),
        (
            "the sync behind the staging directory's removal",
            SYNC_BEHIND_REMOVAL,
            &staged[1..],
        ),
        ("the marker's unlink", MARKER_UNLINK, &staged[1..]),
        (
            "the sync behind the marker's unlink",
            SYNC_BEHIND_UNLINK,
            &[],
        ),
    ];
    let batches = [
        vec![true],
        vec![true, false, false],
        vec![false, true, false],
        vec![false, false, true],
    ];
    for ((cut, place, left), batch) in cuts
        .into_iter()
        .flat_map(|cut| batches.iter().map(move |batch| (cut, batch)))
    {
        let case = format!("{cut}, a first batch refused at {batch:?}");
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (mut lock, earlier, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let failed = (retirement()[place], Scripted::Errno(libc::EIO));
        let script = cut_script(place);
        let mut calls = 0;
        let draw = || {
            calls += 1;
            let drawn = |refused: &bool| {
                if *refused {
                    Err(Refused::store(RECORDS_REFUSED))
                } else {
                    Ok(())
                }
            };
            batch.iter().map(drawn).collect::<VecDeque<_>>()
        };
        let (drawn, reached) = scripted(script, Box::new(|_| {}), || drawn_behind_zero(dir, draw));
        let outcome = |at: usize| match (retirement()[at] == failed.0, at == place) {
            (true, true) => Some(failed.1),
            (true, false) => Some(Scripted::Pass),
            (false, _) => None,
        };
        let through: Vec<_> = (0..=place)
            .map(|at| (retirement()[at], outcome(at)))
            .collect();
        assert_eq!(reached, through, "{case}");
        assert_eq!(
            drawn,
            Err(Cut::new("soak-store InputOutputError")),
            "{case}"
        );
        assert_eq!(calls, 1, "{case}");
        assert!(!dir.join(KEPT).exists() && !dir.join(KEEPING).exists());
        assert_eq!(leftovers(dir), left, "{case}");
        if place <= SYNC_BEHIND_MARKER {
            let standing = || (identity_of(&live), leftovers(dir));
            let stands = standing();
            assert_eq!(stands.0, refusing, "{case}");
            assert_eq!(numbers(&taken_authorities(&mut lock, 1)), [0]);
            assert_eq!(recover_store(dir), Ok(()));
            assert_eq!(standing(), stands, "{case}");
            assert_eq!(zero(&mut rig, dir, &shape(), &mut || Ok(())), Ok(()));
            assert_eq!(leftovers(dir), Vec::<String>::new());
            continue;
        }
        assert!(!live.exists(), "{case}");
        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{case}");
        let created = identity_of(&live);
        let cold = opened_under(&mut rig, dir, taken);
        assert_eq!(cold, (Opened::Cold, Some(earlier[0])), "{case}");
        settled_and_recovered_under(&mut rig, (dir, &mut lock), (&created, true), earlier[0]);
        assert_eq!(remove_store(dir), Ok(()), "{case}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{case}");
    }
}

/// `cut_script` fails the step at `place` of [`retirement`] with `EIO` and passes each earlier occurrence of that step's kind. Steps of every other kind make their calls unscripted.
fn cut_script(place: usize) -> Vec<(RecordStep, Scripted)> {
    cut_with(place, Scripted::Errno(libc::EIO))
}

fn cut_with(place: usize, outcome: Scripted) -> Vec<(RecordStep, Scripted)> {
    let steps = retirement();
    let failed = steps[place];
    let ahead = steps[..place].iter();
    let mut script = vec![(failed, Scripted::Pass); ahead.filter(|step| **step == failed).count()];
    script.push((failed, outcome));
    script
}

fn cut_at<T>(place: usize, observe: Box<dyn FnMut(RecordStep)>, act: impl FnOnce() -> T) -> T {
    cut_by(place, Scripted::Errno(libc::EIO), observe, act)
}

fn cut_by<T>(
    place: usize,
    outcome: Scripted,
    observe: Box<dyn FnMut(RecordStep)>,
    act: impl FnOnce() -> T,
) -> T {
    let (done, reached) = scripted(cut_with(place, outcome), observe, act);
    let (steps, outcomes): (Vec<_>, Vec<_>) = reached.into_iter().unzip();
    assert_eq!(steps, retirement()[..=place], "the record steps of the cut");
    let failed = Some(outcome);
    assert_eq!(outcomes.last(), Some(&failed), "the cut at step {place}");
    done
}

fn cut_removal(dir: &Path, place: usize) -> Result<(), Cut> {
    cut_at(place, Box::new(|_| {}), || remove_store(dir))
}

fn at_steps(
    places: std::ops::RangeInclusive<usize>,
    mut act: impl FnMut() + 'static,
) -> Box<dyn FnMut(RecordStep)> {
    let mut reached = 0;
    Box::new(move |_| {
        if places.contains(&reached) {
            act();
        }
        reached += 1;
    })
}

fn steps_of(reached: Vec<(RecordStep, Option<Scripted>)>) -> Vec<RecordStep> {
    reached.into_iter().map(|(step, _)| step).collect()
}

pub(crate) fn descriptors_on(dir: &Path) -> Vec<std::ffi::OsString> {
    let held = std::fs::metadata(dir).unwrap();
    let on = |meta: std::fs::Metadata| (meta.dev(), meta.ino()) == (held.dev(), held.ino());
    let open = std::fs::read_dir("/proc/thread-self/fd").unwrap();
    let open = open.filter_map(Result::ok);
    open.filter(|entry| std::fs::metadata(entry.path()).is_ok_and(on))
        .map(|entry| entry.file_name())
        .collect()
}

/// A `Repeating` puts back the line that stood when it was made: the outer guard's line behind a guard that a panic unwinds, and each directory's own identity behind the outer guard.
#[test]
fn a_repeating_guard_puts_back_the_line_that_stood_before_it_on_return_and_on_unwind() {
    let scratch = BuildScratch::new();
    let own = identity_of(scratch.path());
    let outer = Repeating::of("1 2\n");
    assert_eq!(identity_of(scratch.path()), "1 2\n");
    let unwound = std::panic::catch_unwind(|| {
        let _inner = Repeating::of("3 4\n");
        assert_eq!(identity_of(scratch.path()), "3 4\n");
        panic!("the guarded call panics");
    });
    assert!(unwound.is_err());
    assert_eq!(identity_of(scratch.path()), "1 2\n", "behind the unwind");
    let spawned = std::thread::scope(|scope| {
        let read = scope.spawn(|| identity_of(scratch.path()));
        read.join().unwrap()
    });
    assert_eq!(spawned, own, "a thread the guarded call spawns");
    drop(outer);
    assert_eq!(identity_of(scratch.path()), own, "behind the outer guard");
}

/// A removal that ends between the staging directory's removal and the marker's unlink leaves a marker that names no directory. The next draw makes a store, which here repeats the removed store's identity. The draw removes the marker ahead of the store's making, so it gives both sessions of the new store and the store stays drawable. With the marker put back beside the new store, a draw is refused as `store` while the identity repeats and is given once the store reads its own: the removed directory is held open, so the new one has another inode number.
#[test]
fn a_store_made_behind_a_cut_removal_gives_its_sessions_though_it_repeats_the_removed_store_s_identity()
 {
    assert_eq!(retirement_steps(), retirement());
    for place in [SYNC_BEHIND_REMOVAL, MARKER_UNLINK] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier) = stored(&scratch);
        let removed = identity_of(&live);
        let held = std::fs::File::open(&live).unwrap();
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(dir, place), Err(cut), "{place}");
        assert_eq!(leftovers(dir), [RETIRING], "{place}");
        let marker = state::read(dir, RETIRING).unwrap();
        assert_eq!(
            marker.as_deref(),
            Some(removed.as_str()),
            "premise: the marker names the removed store"
        );

        let repeating = Repeating::of(&removed);
        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{place}");
        assert_eq!(leftovers(dir), ["soak-store"], "{place}");
        let next = numbers(&taken_authorities(&mut lock, 1));
        assert!(next[0] > earlier[1], "{place}: {next:?}");

        let mut refusal = || authorities(&mut lock, 1).pop_front().unwrap().err();
        state::publish(&scratch.anchored(), RETIRING, removed.as_bytes()).unwrap();
        assert_eq!(
            refusal(),
            Some(Refused::store(MARKED)),
            "premise: a draw reads the new store as the one the marker names: {place}"
        );
        drop(repeating);
        assert_eq!(
            refusal(),
            None,
            "premise: the new store's own identity differs from the held one's: {place}"
        );
        state::remove(dir, RETIRING).unwrap();
        drop(held);
        assert_eq!(remove_store(dir), Ok(()), "{place}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{place}");
    }
}

/// If `RETIRING` identifies the staged or kept store, a draw that creates a replacement preserves `RETIRING`. Retirement removes the staged store and its marker. If `RETIRING` identifies the kept store, `drawn_behind_zero` returns a `Cut` before the first record step and preserves all directory entries. `recover_store` retires the kept store and preserves the replacement.
#[test]
fn a_draw_that_makes_a_store_leaves_a_marker_that_names_the_staged_or_the_kept_store() {
    assert_eq!(retirement_steps(), retirement());
    for kept in [false, true] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier) = stored(&scratch);
        let marked = identity_of(&live);
        let cut = Cut::new("soak-store InputOutputError");
        let aside = if kept {
            assert_eq!(keep_store(dir), Ok(()));
            let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
            let settled = || settle_store(dir, true);
            let (settled, _) = scripted(vec![sync], Box::new(|_| {}), settled);
            assert_eq!(settled, Err(cut));
            vec![KEEPING, KEPT, RETIRING]
        } else {
            assert_eq!(cut_removal(dir, SYNC_BEHIND_STAGING), Err(cut));
            vec!["soak-store.removed", RETIRING]
        };
        assert_eq!(leftovers(dir), aside, "{kept}");
        let marker = || state::read(dir, RETIRING).unwrap();
        assert_eq!(
            marker().as_deref(),
            Some(marked.as_str()),
            "premise: the marker names the store set aside: {kept}"
        );

        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{kept}");
        let created = identity_of(&live);
        assert_ne!(created, marked, "{kept}");
        assert_eq!(marker().as_deref(), Some(marked.as_str()), "{kept}");
        let beside: Vec<&str> = std::iter::once("soak-store").chain(aside).collect();
        assert_eq!(leftovers(dir), beside, "{kept}");

        if kept {
            let stands = entries(dir);
            let refused = || VecDeque::from([Err::<(), _>(Refused::store(RECORDS_REFUSED))]);
            let draw = || drawn_behind_zero(dir, refused);
            let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), draw);
            let named = "the retirement marker names the kept soak-store, and the soak-store stands until that removal ends";
            let behind = "the removal behind a refused first draw beside the kept store";
            assert_eq!(drawn, Err(Cut::new(named)), "{behind}");
            assert_eq!(reached, [], "the draw's removal reached a record step");
            assert_eq!(
                entries(dir),
                stands,
                "the draw's removal wrote the state directory"
            );
            assert_eq!(identity_of(&live), created);
            assert_eq!(recover_store(dir), Ok(()));
            assert_eq!(leftovers(dir), ["soak-store"]);
            assert_eq!(identity_of(&live), created);
        }
        assert_eq!(remove_store(dir), Ok(()), "{kept}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{kept}");
    }
}

/// A draw compares the marker with the identity of the directory at the kept and at the staging name, so a directory there that the marker does not name keeps no marker. Beside a kept store, or a directory at the staging name, that stood while the removed store stood, a marker left by that store's cut removal names no directory: the draw removes it, gives the first sessions of a new store, and leaves the other directory, its records and the keep marker as they stood.
#[test]
fn a_draw_removes_a_marker_that_names_no_directory_beside_a_kept_or_a_staged_directory_it_does_not_name()
 {
    for side in [KEPT, "soak-store.removed"] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (mut lock, earlier) = stored(&scratch);
        let aside = dir.join("held-aside");
        if side == KEPT {
            assert_eq!(keep_store(dir), Ok(()));
            assert_eq!(numbers(&taken_authorities(&mut lock, 1)), [earlier[0]]);
        } else {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&aside)
                .unwrap();
        }
        let removed = identity_of(&dir.join("soak-store"));
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(dir, MARKER_UNLINK), Err(cut), "{side}");
        if side != KEPT {
            std::fs::rename(&aside, dir.join(side)).unwrap();
        }
        let beside = || {
            let keeping = state::read(dir, KEEPING).unwrap();
            (
                identity_of(&dir.join(side)),
                entries(&dir.join(side)),
                keeping,
            )
        };
        let stands = beside();
        assert_ne!(
            stands.0, removed,
            "premise: the marker names another: {side}"
        );
        assert_eq!(
            state::read(dir, RETIRING).unwrap(),
            Some(removed),
            "premise: the marker names the removed store: {side}"
        );
        assert!(!dir.join("soak-store").exists(), "{side}");

        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{side}");
        assert_eq!(state::read(dir, RETIRING).unwrap(), None, "{side}");
        assert_eq!(beside(), stands, "{side}");
        let mut left = vec!["soak-store", side];
        left.extend((side == KEPT).then_some(KEEPING));
        left.sort_unstable();
        assert_eq!(leftovers(dir), left, "{side}");
    }
}

/// A draw with no live store reads the entries at the kept and the staging name before it reads the marker as naming either. Beside a kept store the marker names, an entry at the staging name that is no directory refuses the draw as `store`, and the marker, both entries and the absent live name stay.
#[test]
fn a_draw_beside_a_kept_store_the_marker_names_is_refused_where_the_staging_name_holds_no_directory()
 {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, _) = stored(&scratch);
    let marked = identity_of(&dir.join("soak-store"));
    assert_eq!(keep_store(dir), Ok(()));
    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let (settled, _) = scripted(vec![sync], Box::new(|_| {}), || settle_store(dir, true));
    assert_eq!(settled, Err(Cut::new("soak-store InputOutputError")));
    assert_eq!(leftovers(dir), [KEEPING, KEPT, RETIRING]);
    assert_eq!(
        state::read(dir, RETIRING).unwrap(),
        Some(marked),
        "premise: the marker names the kept store"
    );
    put(&dir.join("soak-store.removed"), b"no directory\n").unwrap();
    let stands = entries(dir);

    let read = condemned_at_draw(dir);
    let no_directory = Cut::new("the removed soak-store is no directory");
    assert_eq!(read, Err(no_directory));
    let refused = Some(Refused::new("store"));
    let taken = taken_authorities(&mut lock, 2);
    assert_eq!(refusals(&taken), [refused.clone(), refused]);
    assert_eq!(entries(dir), stands, "a refused draw wrote the directory");
}

/// A draw removes a marker that names no directory by a sync of the state directory, the marker's unlink and a second sync. The first sync runs ahead of the unlink, so a crash between the two leaves no staging directory without its marker; a step that fails ahead of the unlink leaves the marker, and one that fails behind it leaves none. A draw that any of the five steps fails is refused as `store` and makes no store: with the marker's removal unknown, a store made there could repeat the identity the marker holds. The next draw removes what stands of the marker and gives the sessions of a new store.
#[test]
fn a_draw_whose_removal_of_a_marker_that_names_no_directory_fails_is_refused_and_makes_no_store() {
    use RecordStep::{DirectoryOpen, DirectorySync, Unlink};
    let eio = Scripted::Errno(libc::EIO);
    let pass = Scripted::Pass;
    type Row<'r> = (
        &'r [(RecordStep, Scripted)],
        &'r [RecordStep],
        &'r [&'r str],
    );
    let rows: [Row<'_>; 5] = [
        (&[(DirectoryOpen, eio)], &[DirectoryOpen], &[RETIRING]),
        (
            &[(DirectorySync, eio)],
            &[DirectoryOpen, DirectorySync],
            &[RETIRING],
        ),
        (
            &[(Unlink, eio)],
            &[DirectoryOpen, DirectorySync, Unlink],
            &[RETIRING],
        ),
        (
            &[(DirectoryOpen, pass), (DirectoryOpen, eio)],
            &[DirectoryOpen, DirectorySync, Unlink, DirectoryOpen],
            &[],
        ),
        (
            &[(DirectorySync, pass), (DirectorySync, eio)],
            &[
                DirectoryOpen,
                DirectorySync,
                Unlink,
                DirectoryOpen,
                DirectorySync,
            ],
            &[],
        ),
    ];
    for ((script, steps, left), place) in rows
        .into_iter()
        .flat_map(|row| [SYNC_BEHIND_REMOVAL, MARKER_UNLINK].map(|place| (row, place)))
    {
        let case = format!("{script:?} behind a removal cut at {place}");
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (mut lock, earlier) = stored(&scratch);
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(dir, place), Err(cut), "{case}");
        assert_eq!(leftovers(dir), [RETIRING], "{case}");

        let draw = || taken_authorities(&mut lock, 2);
        let (taken, reached) = scripted(script.to_vec(), Box::new(|_| {}), draw);
        let (reached, outcomes): (Vec<_>, Vec<_>) = reached.into_iter().unzip();
        assert_eq!(reached, steps, "{case}");
        let landed: Vec<Scripted> = outcomes.into_iter().flatten().collect();
        let scripted: Vec<Scripted> = script.iter().map(|(_, outcome)| *outcome).collect();
        assert_eq!(landed, scripted, "{case}");
        let refused = Some(Refused::new("store"));
        assert_eq!(refusals(&taken), [refused.clone(), refused], "{case}");
        assert_eq!(leftovers(dir), left, "{case}");

        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{case}");
        assert_eq!(leftovers(dir), ["soak-store"], "{case}");
    }
}

/// A draw removes a marker that names no directory from a private directory of its user alone. With the state directory's mode widened behind the lock's acquisition, the draw is refused as `store` ahead of the marker's removal, and the marker stands with no store made. With the mode back at 0700 the next draw removes the marker and gives the sessions of a new store.
#[test]
fn a_draw_in_a_state_directory_that_is_no_private_directory_leaves_a_marker_that_names_no_directory()
 {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(dir, MARKER_UNLINK), Err(cut));
    let marker = state::read(dir, RETIRING).unwrap();
    assert!(marker.is_some(), "premise: the marker stands");
    let mode = |mode| std::fs::set_permissions(dir, PermissionsExt::from_mode(mode)).unwrap();

    mode(0o750);
    let widened = Cut::new("the state directory is no private directory");
    assert_eq!(condemned_at_draw(dir), Err(widened));
    let (taken, reached) = scripted(Vec::new(), Box::new(|_| {}), || {
        taken_authorities(&mut lock, 2)
    });
    mode(0o700);
    let refused = Some(Refused::new("store"));
    assert_eq!(refusals(&taken), [refused.clone(), refused]);
    assert_eq!(reached, [], "a refused draw reached a record step");
    assert_eq!(state::read(dir, RETIRING).unwrap(), marker);
    assert_eq!(leftovers(dir), [RETIRING]);

    let taken = taken_authorities(&mut lock, 2);
    assert_eq!(numbers(&taken), &earlier[..2]);
    assert_eq!(leftovers(dir), ["soak-store"]);
}

/// A draw reads the retirement marker, and removes one that names no directory, in the directory its lock holds. Another directory that takes the lock's state path keeps its own marker and receives no store, whether it takes the path ahead of the draw or between the draw's read of the names and the marker's unlink. The marker of the held directory is removed, and with the path back at that directory the next draw gives the sessions of a new store.
#[test]
fn a_draw_removes_the_marker_of_the_directory_its_lock_holds_and_none_of_a_directory_at_the_lock_s_path()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    for inside in [false, true] {
        let (aside, other) = (BuildScratch::new(), BuildScratch::new());
        let scratch = BuildScratch::made(aside.path(), "cell-store");
        let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
        let (mut lock, earlier) = stored(&scratch);
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(&root, MARKER_UNLINK), Err(cut), "{inside}");
        assert_eq!(leftovers(&root), [RETIRING], "{inside}");
        state::publish(&other.anchored(), RETIRING, b"7 11\n").unwrap();
        let substitute = entries(other.path());
        let names = (root.clone(), moved.clone(), other.path().to_owned());
        let substituted = move || {
            state::aside(&names.0, &names.1).unwrap();
            state::aside(&names.2, &names.0).unwrap();
        };
        let mut pending = Some(substituted);
        if !inside {
            pending.take().unwrap()();
        }
        let at_first_step = move |_| {
            if let Some(substituted) = pending.take() {
                substituted();
            }
        };
        let draw = || taken_authorities(&mut lock, 2);
        let (taken, reached) = scripted(Vec::new(), Box::new(at_first_step), draw);
        let refused = Some(Refused::new("store"));
        assert_eq!(refusals(&taken), [refused.clone(), refused], "{inside}");
        let removal = [
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync,
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync,
        ];
        let reached = steps_of(reached);
        assert_eq!(reached, removal, "the held marker's removal: {inside}");
        let renamed: Vec<_> = (substitute.iter())
            .map(|(path, bytes)| (root.join(path.file_name().unwrap()), bytes.clone()))
            .collect();
        assert_eq!(entries(&root), renamed, "the substitute: {inside}");
        assert_eq!(leftovers(&moved), Vec::<String>::new(), "{inside}");

        state::aside(&root, other.path()).unwrap();
        state::aside(&moved, &root).unwrap();
        let taken = taken_authorities(&mut lock, 2);
        assert_eq!(numbers(&taken), &earlier[..2], "{inside}");
        assert_eq!(leftovers(&root), ["soak-store"], "{inside}");
    }
}

/// The identity of the live store in `dir` and every entry of `dir` by its path under it, with each file's bytes.
fn standing(dir: &Path) -> (String, Entries) {
    let found = entries(dir).into_iter();
    let found = found.map(|(path, bytes)| (path.strip_prefix(dir).unwrap().to_owned(), bytes));
    (identity_of(&dir.join("soak-store")), found.collect())
}

/// `Sessions::draw` holds the lock's state path to the directory the lock holds ahead of its first draw. With another directory at the path, whose marker names its live store, the draw is cut ahead of its first draw, and that directory keeps its store, its marker and every byte.
#[test]
fn a_sessions_draw_under_a_lock_whose_path_names_another_directory_is_cut_and_removes_no_store() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let (aside, other) = (BuildScratch::new(), BuildScratch::new());
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    let (mut lock, _) = stored(&scratch);
    let (_held, _) = stored(&other);
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(other.path(), SYNC_BEHIND_MARKER), Err(cut));
    assert_eq!(leftovers(other.path()), ["soak-store", RETIRING]);
    let (ours, theirs) = (standing(&root), standing(other.path()));

    let mut substituted = Substituted::new(&root, &moved, other.path());
    let mut sessions = Sessions::new(&mut lock);
    let drawn = sessions.draw(1);
    let another = "the state directory's path names another directory than the locked one";
    assert_eq!(drawn, Err(Cut::new(another)));
    assert!(sessions.take().is_empty(), "a cut draw left a session");
    assert_eq!(standing(&root), theirs, "the directory at the lock's path");
    assert_eq!(standing(&moved), ours, "the directory the lock holds");
    substituted.restored().unwrap();
}

/// The removal behind a refused draw stays in the directory the lock holds. Another directory, whose marker names its live store, takes the lock's path at the removal's first record step, the start of its marker's publish, behind the draw's read of that path and the removal's admission of the store. The refused store leaves the held directory, and the directory at the path keeps its store, its marker and every byte. The second draw's opener refuses a path that names another directory, so the draw is cut with that refusal.
#[test]
fn a_refused_draw_removes_the_store_of_the_held_directory_when_another_takes_the_lock_s_path_behind_its_read()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let (aside, other) = (BuildScratch::new(), BuildScratch::new());
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    Record::sample().write(&scratch.anchored());
    let mut lock = OwnerLock::acquire(&root).unwrap();
    unreadable_watermark(&root);
    let (_held, _) = stored(&other);
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(other.path(), SYNC_BEHIND_MARKER), Err(cut));
    assert_eq!(leftovers(other.path()), ["soak-store", RETIRING]);
    let theirs = standing(other.path());
    let names = (root.clone(), moved.clone(), other.path().to_owned());
    let mut pending = Some(move || {
        state::aside(&names.0, &names.1).unwrap();
        state::aside(&names.2, &names.0).unwrap();
    });
    let at_the_marker = move |step| {
        if step == retirement()[0]
            && let Some(substituted) = pending.take()
        {
            substituted();
        }
    };

    let mut sessions = Sessions::new(&mut lock);
    let draw = || sessions.draw(1);
    let (drawn, reached) = scripted(Vec::new(), Box::new(at_the_marker), draw);
    let reached = steps_of(reached);
    assert!(
        reached.ends_with(&retirement()),
        "the refused store's removal ran whole: {reached:?}"
    );
    assert_eq!(drawn, Err(Cut::new(super::owner::STATE_REFUSED)));
    assert_eq!(standing(&root), theirs, "the directory at the lock's path");
    assert_eq!(leftovers(&moved), Vec::<String>::new());

    state::aside(&root, other.path()).unwrap();
    state::aside(&moved, &root).unwrap();
}

/// If another directory takes the lock's state path at the directory sync before zeroing unlinks `RETIRING`, zeroing removes `RETIRING` from the held directory. The replacement retains its original entries and bytes. The path mismatch cuts the run before the next draw.
#[test]
fn a_zeroing_removes_the_marker_of_the_held_directory_when_another_takes_the_lock_s_path_at_the_sync_ahead_of_the_unlink()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let (plan, aside, other) = (plan(), BuildScratch::new(), BuildScratch::new());
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    let (mut lock, _) = stored(&scratch);
    state::publish(&other.anchored(), RETIRING, b"7 11\n").unwrap();
    let substitute = entries(other.path());
    let names = (root.clone(), moved.clone(), other.path().to_owned());
    let mut pending = Some(move || {
        state::aside(&names.0, &names.1).unwrap();
        state::aside(&names.2, &names.0).unwrap();
    });
    let held = scratch.anchored();
    let at_the_sync = move |step| {
        let ahead = step == RecordStep::DirectorySync && leftovers(&held) == [RETIRING];
        if ahead && let Some(substituted) = pending.take() {
            substituted();
        }
    };
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (now, left) = (Cell::new(FIRST_US), Cell::new(None));
    let mut bench = Stored::new(&arena, &plan, &mut lock, &root, (&now, &left));
    bench.sim.media.borrow_mut()[..bench.prefix].fill(MARKER);
    let run = || five_phases(&mut bench, &root, &plan, &tape, ticking(&now, &left));
    let (ran, _) = scripted(Vec::new(), Box::new(at_the_sync), run);
    let stretches = std::mem::take(&mut bench.stretches);
    drop(bench);
    assert!(moved.exists(), "premise: the substitution ran");
    let (at_path, in_held) = (entries(&root), leftovers(&moved));
    state::aside(&root, other.path()).unwrap();
    state::aside(&moved, &root).unwrap();

    let renamed: Vec<_> = (substitute.iter())
        .map(|(path, bytes)| (root.join(path.file_name().unwrap()), bytes.clone()))
        .collect();
    assert_eq!(at_path, renamed, "the directory at the lock's path");
    assert_eq!(in_held, Vec::<String>::new(), "the held directory");
    let another = "the state directory's path names another directory than the locked one";
    assert_eq!(ran.cut, Some(Cut::new(another)));
    assert_eq!(stretches, [Stretch::Zero]);
}

/// `drawn_behind_zero` holds a named state directory to the owner's rule on the entry itself. A link at the path to a private directory of this user is refused behind the first refused draw, with no second draw, and the directory behind the link keeps its store and every byte.
#[test]
fn a_refused_draw_removes_no_store_through_a_link_at_the_state_directory_s_path() {
    let (scratch, aside) = (BuildScratch::new(), BuildScratch::new());
    let (_lock, _) = stored(&scratch);
    let link = aside.path().join("linked");
    std::os::unix::fs::symlink(scratch.path(), &link).unwrap();
    let stands = standing(scratch.path());
    let mut calls = 0;
    let refused = || {
        calls += 1;
        VecDeque::from([Err::<(), _>(Refused::store(RECORDS_REFUSED))])
    };
    let drawn = drawn_behind_zero(&link, refused);
    std::fs::remove_file(&link).unwrap();
    let no_directory = Cut::new("the state directory is no private directory");
    assert_eq!(drawn, Err(no_directory));
    assert_eq!(calls, 1, "a refused removal was followed by a draw");
    assert_eq!(standing(scratch.path()), stands);
}

/// `Sessions::draw` reads the entry at the lock's state path itself. With the locked directory moved aside and a link to it at the path, the store's opener refuses the path, and a refused draw would send the removal to the held directory's store. The draw is cut ahead of its first draw, and the store keeps its identity and every byte.
#[test]
fn a_sessions_draw_under_a_lock_whose_path_holds_a_link_to_the_locked_directory_removes_no_store() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let aside = BuildScratch::new();
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (root, moved) = (scratch.path().to_owned(), aside.path().join("moved"));
    let (mut lock, _) = stored(&scratch);
    let stands = standing(&root);
    state::aside(&root, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &root).unwrap();
    let mut sessions = Sessions::new(&mut lock);
    let drawn = sessions.draw(1);
    let queued = sessions.take().len();
    std::fs::remove_file(&root).unwrap();
    state::aside(&moved, &root).unwrap();
    let another = "the state directory's path names another directory than the locked one";
    assert_eq!(drawn, Err(Cut::new(another)));
    assert_eq!(queued, 0, "a cut draw left a session");
    assert_eq!(standing(&root), stands);
}

/// A draw by the state directory's own path removes a leftover marker behind the owner's rule on the entry itself. Through a link at the path to a private directory that holds a marker and no store, the read is refused ahead of the marker's sync and unlink, and the marker keeps its bytes.
#[test]
fn a_named_draw_removes_no_marker_through_a_link_at_the_state_directory_s_path() {
    let (scratch, aside) = (BuildScratch::new(), BuildScratch::new());
    state::publish(&scratch.anchored(), RETIRING, b"7 11\n").unwrap();
    let link = aside.path().join("linked");
    std::os::unix::fs::symlink(scratch.path(), &link).unwrap();
    let read = || super::owner::condemned_at_named_draw(&link);
    let (read, reached) = scripted(Vec::new(), Box::new(|_| {}), read);
    std::fs::remove_file(&link).unwrap();
    let no_directory = Cut::new("the state directory is no private directory");
    assert_eq!(read, Err(no_directory));
    assert_eq!(reached, [], "a refused read reached a record step");
    let marker = state::read(scratch.path(), RETIRING).unwrap();
    assert_eq!(marker.as_deref(), Some("7 11\n"));
    assert_eq!(
        super::owner::condemned_at_named_draw(scratch.path()),
        Ok(false)
    );
    assert_eq!(leftovers(scratch.path()), Vec::<String>::new());
}

/// The store's opener refuses a state directory that fails its rule, and `Sessions::draw` returns that refusal as a `Cut` ahead of the removal behind a refused draw. With an ancestor of the state directory made writable by every user behind the lock's acquisition, the path still names the locked directory and the directory is private, so the removal would pass its own checks. The draw is cut, reaches no record step, and the healthy store keeps its identity and every byte. With the ancestor's mode back, the next draw gives the same store's next sessions.
#[test]
fn a_draw_whose_state_directory_the_store_s_opener_refuses_is_cut_and_removes_no_store() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let aside = BuildScratch::new();
    let scratch = BuildScratch::made(aside.path(), "cell-store");
    let (mut lock, earlier) = stored(&scratch);
    let stands = standing(scratch.path());
    let mode = |mode| {
        std::fs::set_permissions(aside.path(), PermissionsExt::from_mode(mode)).unwrap();
    };
    let mut sessions = Sessions::new(&mut lock);
    mode(0o777);
    let draw = || sessions.draw(1);
    let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), draw);
    mode(0o700);
    let queued = sessions.take().len();
    assert_eq!(drawn, Err(Cut::new(super::owner::STATE_REFUSED)));
    assert_eq!(reached, [], "a cut draw reached a record step");
    assert_eq!(queued, 0, "a cut draw left a session");
    assert_eq!(standing(scratch.path()), stands);

    assert_eq!(sessions.draw(1), Ok(()));
    let taken = numbers(&sessions.take());
    assert!(
        taken.len() == 2 && earlier[2] < taken[0] && taken[0] < taken[1],
        "{taken:?} behind {earlier:?}"
    );
}

/// `redrawn` names the state directory's refusal in either draw. In the first draw it returns ahead of the reset; in the second draw, behind a reset that a plain store refusal earned, it returns the same reason in place of the plain store's.
#[test]
fn a_redraw_names_a_state_directory_refusal_of_its_first_and_of_its_second_draw() {
    let plain = || Err::<(), _>(Refused::store(RECORDS_REFUSED));
    let state = || {
        let mut refused = Refused::new("store");
        refused.reason = Some(super::owner::STATE_REFUSED.to_owned());
        Err::<(), _>(refused)
    };
    type Batch = fn() -> Result<(), Refused>;
    let rows: [(Batch, Batch, usize, usize, &str); 3] = [
        (state, plain, 1, 0, super::owner::STATE_REFUSED),
        (plain, state, 2, 1, super::owner::STATE_REFUSED),
        (plain, plain, 2, 1, "the soak store refuses a session"),
    ];
    for (first, second, draws, resets, why) in rows {
        let (mut drawn, mut reset) = (0, 0);
        let draw = || {
            drawn += 1;
            let batch = if drawn == 1 { first } else { second };
            VecDeque::from([Ok(()), batch()])
        };
        let redrawn = super::owner::redrawn(draw, || {
            reset += 1;
            Ok(())
        });
        assert_eq!(redrawn, Err(why.to_owned()));
        assert_eq!((drawn, reset), (draws, resets), "{why}");
    }
}

/// A draw of no session makes no store, so it leaves a marker that names no directory to the draw that makes one. `authorities`, `taken_authorities` and `Sessions::draw` of a count of zero give an empty queue, reach no record step and leave every entry of the state directory as it stood, and `Sessions::draw` drops the sessions of the draw before it. The next draw of two sessions removes the marker and gives the first sessions of a new store.
#[test]
fn a_draw_of_no_session_leaves_a_marker_that_names_no_directory_and_reaches_no_record_step() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(dir, MARKER_UNLINK), Err(cut));
    assert_eq!(leftovers(dir), [RETIRING]);
    let stands = entries(dir);

    let draws = || {
        let drawn = authorities(&mut lock, 0).len();
        let taken = taken_authorities(&mut lock, 0).len();
        let mut sessions = Sessions::new(&mut lock);
        sessions.drawn.push_back(Err(Refused::new("store")));
        let cleared = sessions.draw(0);
        (drawn, taken, cleared, sessions.drawn.len())
    };
    let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), draws);
    assert_eq!(drawn, (0, 0, Ok(()), 0));
    assert_eq!(reached, [], "a draw of no session reached a record step");
    assert_eq!(entries(dir), stands);

    let taken = taken_authorities(&mut lock, 2);
    assert_eq!(numbers(&taken), &earlier[..2]);
    assert_eq!(leftovers(dir), ["soak-store"]);
}

/// A removal that finds a marker with no store behind it at any name removes the marker as a draw does: behind a sync of the state directory. Where that sync fails the removal is cut with the marker in place, and the next removal ends with no entry of the store.
#[test]
fn a_removal_syncs_the_state_directory_ahead_of_a_leftover_marker_s_unlink() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (_lock, _) = stored(&scratch);
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(dir, SYNC_BEHIND_REMOVAL), Err(cut.clone()));
    assert_eq!(leftovers(dir), [RETIRING]);
    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let (removed, reached) = scripted(vec![sync], Box::new(|_| {}), || remove_store(dir));
    assert_eq!(removed, Err(cut));
    let ahead = [(RecordStep::DirectoryOpen, None), (sync.0, Some(sync.1))];
    assert_eq!(reached, ahead);
    assert_eq!(leftovers(dir), [RETIRING]);
    assert_eq!(remove_store(dir), Ok(()));
    assert_eq!(leftovers(dir), Vec::<String>::new());
}

#[test]
fn a_store_whose_removal_ended_behind_its_marker_gives_no_session_until_a_draw_behind_a_zeroing_finishes_it()
 {
    let cuts = (marker_create()..=SYNC_BEHIND_STAGING).map(|place| (Some(place), false));
    for (retry, repeats) in [(None, false), (None, true)].into_iter().chain(cuts) {
        let fails = format!("{retry:?}");
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier, marked) = marked_store(&scratch);

        let standing = || (identity_of(&live), entries(dir));
        let stands = standing();
        for draw in authorities(&mut lock, 2) {
            assert_eq!(draw.err(), Some(Refused::store(MARKED)), "{fails}");
        }
        assert_eq!(drawn(&mut lock), Err(Refused::new("store")), "{fails}");
        assert_eq!(numbers(&taken_authorities(&mut lock, 2)), [0, 0]);
        assert_eq!(recover_store(dir), Ok(()), "{fails}");
        assert_eq!(
            standing(),
            stands,
            "a draw or the recovery wrote the state directory: {fails}"
        );
        let held = dir.join("held-marker");
        std::fs::rename(dir.join(RETIRING), &held).unwrap();
        let next = numbers(&taken_authorities(&mut lock, 1));
        std::fs::rename(&held, dir.join(RETIRING)).unwrap();
        assert!(
            next[0] > earlier[2],
            "premise: with the marker held aside the same store gives its next session: {next:?}"
        );
        assert_eq!(identity_of(&live), marked, "{fails}");

        let mut sessions = Sessions::new(&mut lock);
        let staged = retry.is_some_and(|place| place > SYNC_BEHIND_MARKER);
        if let Some(place) = retry {
            cut_retry(dir, &mut sessions, place, staged, &marked);
        }
        let repeating = repeats.then(|| Repeating::of(&marked));
        assert_eq!(sessions.draw(1), Ok(()), "{fails} {repeats}");
        let taken = numbers(&sessions.take());
        drop(repeating);
        let fresh = "a fresh store's sessions";
        assert_eq!(taken, &earlier[..2], "{fresh}: {fails} {repeats}");
        let left: &[&str] = match staged {
            true => &["soak-store", "soak-store.removed", RETIRING],
            false => &["soak-store"],
        };
        assert_eq!(leftovers(dir), left, "{fails}");
        assert!(
            !staged || identity_of(&live) != marked,
            "the store beside the staged one: {fails}"
        );
        drop(sessions);
        assert_eq!(
            numbers(&taken_authorities(&mut lock, 1)),
            [earlier[2]],
            "the live store, which no marker names, gives its next session: {fails}"
        );
        assert_eq!(remove_store(dir), Ok(()), "{fails}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{fails}");
    }
}

fn cut_retry(dir: &Path, sessions: &mut Sessions<'_>, place: usize, staged: bool, marked: &str) {
    let fails = format!("a retry cut at step {place}");
    let (live, aside) = (dir.join("soak-store"), dir.join("soak-store.removed"));
    let inode = || std::fs::symlink_metadata(dir.join(RETIRING)).unwrap().ino();
    let published = inode();
    let before = (identity_of(&live), entries(dir));
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (state, notes) = (dir.to_owned(), Rc::clone(&seen));
    let observe = at_steps(place.saturating_sub(1)..=place, move || {
        let found = |name: &str| {
            let path = state.join(name);
            path.exists().then(|| identity_of(&path))
        };
        let names = (found("soak-store"), found("soak-store.removed"));
        notes.borrow_mut().push((names, descriptors_on(&state)));
    });
    let outcome = match retirement()[place] {
        RecordStep::DirectorySync => eio_on(dir),
        _ => Scripted::Errno(libc::EIO),
    };
    let again = cut_by(place, outcome, observe, || sessions.draw(1));
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(again, Err(cut), "{fails}");
    let seen = seen.take();
    let (Some((_, ahead)), Some((names, held))) = (seen.first(), seen.last()) else {
        panic!("the observer read no step: {fails}");
    };
    assert_eq!(
        seen.len(),
        place.min(1) + 1,
        "the observer's reads: {fails}"
    );
    let stored = Some(marked.to_owned());
    let expected = match staged {
        true => (None, stored),
        false => (stored, None),
    };
    assert_eq!(
        *names, expected,
        "the live and the staging name as the failed step began: {fails}"
    );
    if retirement()[place] == RecordStep::DirectorySync {
        let opened = held.iter().filter(|number| !ahead.contains(number));
        assert_eq!(
            opened.count(),
            1,
            "the descriptors the failed sync's open added on the state directory: {fails}"
        );
    }
    let marker = state::read(dir, RETIRING).unwrap();
    assert_eq!(
        marker.as_deref(),
        Some(marked),
        "the marker stands behind the retry that failed: {fails}"
    );
    if staged {
        assert_eq!(leftovers(dir), ["soak-store.removed", RETIRING], "{fails}");
        assert_eq!(identity_of(&aside), marked, "the staged store: {fails}");
        let renamed = |(path, bytes): (PathBuf, _)| match path.strip_prefix(&live) {
            Ok(rest) => (aside.join(rest), bytes),
            Err(_) => (path, bytes),
        };
        let renamed: Entries = before.1.into_iter().map(renamed).collect();
        assert_eq!(entries(dir), renamed, "the staged store's records: {fails}");
        return;
    }
    assert_eq!(leftovers(dir), ["soak-store", RETIRING], "{fails}");
    assert_eq!(
        (identity_of(&live), entries(dir)),
        before,
        "the live store's records and the marker's bytes: {fails}"
    );
    assert_eq!(
        inode() != published,
        place > MARKER_RENAME,
        "the marker's file is a new one behind its rename alone: {fails}"
    );
    assert_eq!(
        condemned_at_draw(dir),
        Ok(true),
        "draws stay refused: {fails}"
    );
}

/// At the `SYNC_BEHIND_MARKER` cut, `soak-store` retains its live name and `RETIRING` holds its identity. The returned session numbers belong to that store.
fn marked_store(scratch: &BuildScratch) -> (OwnerLock, Vec<u64>, String) {
    let dir = scratch.path();
    let (lock, earlier) = stored(scratch);
    let marked = identity_of(&dir.join("soak-store"));
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(dir, SYNC_BEHIND_MARKER), Err(cut));
    assert_eq!(leftovers(dir), ["soak-store", RETIRING]);
    let marker = state::read(dir, RETIRING).unwrap();
    assert_eq!(
        marker.as_deref(),
        Some(marked.as_str()),
        "premise: the marker names the live store"
    );
    (lock, earlier, marked)
}

/// If `RETIRING` matches exactly one identity field (inode number or birth time), `condemned_at_draw` returns `Ok(false)` and the live store issues its next session. On a refused draw, removal unlinks the leftover marker and publishes the live identity before renaming the store. At the `SYNC_BEHIND_STAGING` cut, `RETIRING` therefore identifies the staged store.
#[test]
fn a_marker_that_holds_one_field_of_the_live_store_s_identity_leaves_the_store_drawable_and_its_removal_publishes_the_store_s_own_line()
 {
    assert_eq!(retirement_steps(), retirement());
    for shared in ["the inode number", "the birth time"] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier) = stored(&scratch);
        let own = identity_of(&live);
        let (inode, born) = own.trim_end().split_once(' ').unwrap();
        let (inode, born): (u64, u128) = (inode.parse().unwrap(), born.parse().unwrap());
        let partial = match shared {
            "the inode number" => format!("{inode} {}\n", born + 1),
            _ => format!("{} {born}\n", inode + 1),
        };
        state::publish(&scratch.anchored(), RETIRING, partial.as_bytes()).unwrap();
        let marker = || state::read(dir, RETIRING).unwrap();

        assert_eq!(condemned_at_draw(dir), Ok(false), "{shared}");
        let next = numbers(&taken_authorities(&mut lock, 1));
        assert!(
            next[0] > earlier[2],
            "the store gives its next session: {shared}: {next:?}"
        );
        assert_eq!(identity_of(&live), own, "{shared}");
        assert_eq!(marker().as_deref(), Some(partial.as_str()), "{shared}");

        let sync = RecordStep::DirectorySync;
        let mut script = vec![(sync, Scripted::Pass); 3];
        script.push((sync, Scripted::Errno(libc::EIO)));
        let mixed = || VecDeque::from([Ok(()), Err(Refused::store(RECORDS_REFUSED))]);
        let draw = || drawn_behind_zero(dir, mixed);
        let (drawn, reached) = scripted(script, Box::new(|_| {}), draw);
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(drawn, Err(cut), "{shared}");
        let steps = steps_of(reached);
        let leftover = &retirement()[SYNC_BEHIND_STAGING + 1..];
        let own_removal = &retirement()[..=SYNC_BEHIND_STAGING];
        assert_eq!(
            steps,
            [leftover, own_removal].concat(),
            "the leftover marker's removal, then the store's removal to its cut: {shared}"
        );
        let staged = dir.join("soak-store.removed");
        assert_eq!(leftovers(dir), ["soak-store.removed", RETIRING], "{shared}");
        assert_eq!(identity_of(&staged), own, "{shared}");
        assert_eq!(
            marker().as_deref(),
            Some(own.as_str()),
            "the marker holds the staged store's identity: {shared}"
        );
        assert_eq!(remove_store(dir), Ok(()), "{shared}");
        assert_eq!(leftovers(dir), Vec::<String>::new(), "{shared}");
    }
}

#[test]
fn a_retry_refuses_a_file_a_link_or_a_directory_at_the_marker_s_staging_name_and_republishes_once_it_is_removed()
 {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Staging {
        File,
        Directory,
        Link,
    }
    assert_eq!(retirement_steps(), retirement());
    let start_form = include_str!("binding.rs") == include_str!("binding_start.rs");
    for staging in [Staging::File, Staging::Directory, Staging::Link] {
        if start_form && staging == Staging::File {
            continue;
        }
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier, marked) = marked_store(&scratch);
        let name = dir.join(format!("{RETIRING}.tmp"));
        match staging {
            Staging::File => put(&name, b"a cut publish's file\n").unwrap(),
            Staging::Directory => std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&name)
                .unwrap(),
            Staging::Link => std::os::unix::fs::symlink(RETIRING, &name).unwrap(),
        }
        let mut sessions = Sessions::new(&mut lock);
        let stands = entries(dir);
        let link = std::fs::symlink_metadata(&name).unwrap();
        for draw in 0..2 {
            let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), || sessions.draw(1));
            let refused =
                "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
            let steps: &[RecordStep] = &[];
            assert_eq!(drawn, Err(Cut::new(refused)), "{staging:?} {draw}");
            assert_eq!(steps_of(reached), steps, "{staging:?} {draw}");
            assert_eq!(entries(dir), stands, "{staging:?} {draw}");
            assert_eq!(identity_of(&live), marked, "{staging:?} {draw}");
            let found = std::fs::symlink_metadata(&name).unwrap();
            assert_eq!(
                (found.file_type(), found.ino()),
                (link.file_type(), link.ino()),
                "the entry at the staging name: {staging:?} {draw}"
            );
            match staging {
                Staging::Link => {
                    let target = std::fs::read_link(&name).unwrap();
                    assert_eq!(target, Path::new(RETIRING), "the link: {draw}");
                }
                Staging::File => {
                    let bytes = std::fs::read(&name).unwrap();
                    assert_eq!(bytes, b"a cut publish's file\n", "the file: {draw}");
                }
                Staging::Directory => {}
            }
        }
        match staging {
            Staging::Directory => std::fs::remove_dir(&name).unwrap(),
            _ => std::fs::remove_file(&name).unwrap(),
        }
        let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), || sessions.draw(1));
        assert_eq!(drawn, Ok(()), "{staging:?}");
        let steps = steps_of(reached);
        assert!(
            steps.starts_with(&retirement()),
            "the retry's republish and removal: {staging:?}: {steps:?}"
        );
        let taken = numbers(&sessions.take());
        assert_eq!(
            taken,
            &earlier[..2],
            "a fresh store's sessions: {staging:?}"
        );
        assert_eq!(leftovers(dir), ["soak-store"], "{staging:?}");
    }
}

#[test]
fn a_retry_whose_republish_meets_another_writer_s_file_leaves_the_store_at_its_live_name_with_its_records()
 {
    assert_eq!(retirement_steps(), retirement());
    let rows: [(usize, &'static [u8], &str); 3] = [
        (
            MARKER_LINK,
            b"another writer's file\n",
            "soak-store AlreadyExists",
        ),
        (
            MARKER_RENAME,
            b"another writer's file\n",
            "soak-store Other",
        ),
        (MARKER_RENAME, b"7 11\n", "soak-store Other"),
    ];
    for (place, foreign, refused) in rows {
        if place == MARKER_LINK && include_str!("binding.rs") == include_str!("binding_start.rs") {
            continue;
        }
        let case = format!("step {place}, {:?}", String::from_utf8_lossy(foreign));
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let live = dir.join("soak-store");
        let (mut lock, earlier, marked) = marked_store(&scratch);
        let records = under(&live);
        let staging = dir.join(format!("{RETIRING}.tmp"));
        let inode = || std::fs::symlink_metadata(dir.join(RETIRING)).unwrap().ino();
        let published = inode();
        let at = staging.clone();
        let observe = at_steps(place..=place, move || {
            if place == MARKER_RENAME {
                std::fs::remove_file(&at).unwrap();
            }
            put(&at, foreign).unwrap();
        });
        let mut sessions = Sessions::new(&mut lock);
        let (again, reached) = scripted(Vec::new(), observe, || sessions.draw(1));
        assert_eq!(again, Err(Cut::new(refused)), "{case}");
        let steps = steps_of(reached);
        let installed = place == MARKER_RENAME;
        let through = match installed {
            true => SYNC_BEHIND_MARKER,
            false => MARKER_LINK,
        };
        assert_eq!(steps, retirement()[..=through], "{case}");
        assert_eq!(identity_of(&live), marked, "{case}");
        assert_eq!(under(&live), records, "the marked store's records: {case}");
        let marker = || std::fs::read(dir.join(RETIRING)).unwrap();
        if installed {
            assert_eq!(leftovers(dir), ["soak-store", RETIRING], "{case}");
            assert_eq!(marker(), foreign, "the installed entry: {case}");
        } else {
            let left = ["soak-store", RETIRING, "soak-store.retiring.tmp"];
            assert_eq!(leftovers(dir), left, "{case}");
            assert_eq!(marker(), marked.as_bytes(), "{case}");
            assert_eq!(inode(), published, "the marker's file: {case}");
            let staged = std::fs::read(&staging).unwrap();
            assert_eq!(staged, foreign, "the other writer's file: {case}");
            let (kept, _) = scripted(Vec::new(), Box::new(|_| {}), || sessions.draw(1));
            let standing =
                "soak-store.retiring.tmp, the retirement marker's staging name, holds an entry";
            assert_eq!(kept, Err(Cut::new(standing)), "{case}");
            assert_eq!(std::fs::read(&staging).unwrap(), foreign, "{case}");
            std::fs::remove_file(&staging).unwrap();
        }

        let (next, reached) = scripted(Vec::new(), Box::new(|_| {}), || sessions.draw(1));
        let taken = numbers(&sessions.take());
        let steps = steps_of(reached);
        match (installed, foreign == b"7 11\n") {
            (false, _) => {
                assert_eq!(next, Ok(()), "{case}");
                assert!(steps.starts_with(&retirement()), "{case}: {steps:?}");
                assert_eq!(taken, &earlier[..2], "a fresh store's sessions: {case}");
                assert_eq!(leftovers(dir), ["soak-store"], "{case}");
            }
            (true, false) => {
                let unread = Cut::new("the retirement marker is not one identity line");
                assert_eq!(next, Err(unread), "{case}");
                assert_eq!(steps, [], "a refused draw reached a record step: {case}");
                assert_eq!(identity_of(&live), marked, "{case}");
                assert_eq!(under(&live), records, "{case}");
                assert_eq!(leftovers(dir), ["soak-store", RETIRING], "{case}");
                assert_eq!(marker(), foreign, "{case}");
            }
            (true, true) => {
                assert_eq!(next, Ok(()), "{case}");
                assert!(
                    taken.len() == 2 && earlier[2] < taken[0] && taken[0] < taken[1],
                    "the same store's next sessions: {case}: {taken:?} behind {earlier:?}"
                );
                assert_eq!(identity_of(&live), marked, "{case}");
                assert_eq!(leftovers(dir), ["soak-store", RETIRING], "{case}");
                assert_eq!(marker(), foreign, "{case}");
            }
        }
    }
}

type Plant = fn(&Path);

fn staging_taken(dir: &Path) {
    let taken = dir.join("soak-store.removed");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(taken)
        .unwrap();
}

fn record_gone(dir: &Path) {
    std::fs::remove_file(dir.join("soak-store.removed/watermark")).unwrap();
}

fn staging_filled(dir: &Path) {
    std::fs::write(dir.join("soak-store.removed/left"), b"left\n").unwrap();
}

/// At the record step preceding the store rename, watermark unlink, or staging directory removal, the observer changes the directory so the filesystem call fails. `drawn_behind_zero` returns the corresponding `Cut` after exactly one draw. The refused store retains its identity at `soak-store` if the rename fails and at `soak-store.removed` if either later call fails.
#[test]
fn a_removal_that_fails_between_two_record_steps_makes_one_draw() {
    let marked = ["soak-store", "soak-store.removed", RETIRING];
    let plants: [(&str, usize, Plant, &str, &[&str]); 3] = [
        (
            "the store's rename to the staging name",
            SYNC_BEHIND_MARKER,
            staging_taken,
            "soak-store AlreadyExists",
            &marked,
        ),
        (
            "a record's unlink",
            SYNC_BEHIND_STAGING,
            record_gone,
            "soak-store NotFound",
            &marked[1..],
        ),
        (
            "the staging directory's removal",
            SYNC_BEHIND_STAGING,
            staging_filled,
            "soak-store DirectoryNotEmpty",
            &marked[1..],
        ),
    ];
    for (call, place, plant, cut, left) in plants {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let (_lock, _, refusing) = refusing_behind_zero(&scratch, &mut rig);
        let state = dir.to_owned();
        let observe = at_steps(place..=place, move || plant(&state));
        let mut calls = 0;
        let draw = || {
            calls += 1;
            VecDeque::from([Ok(()), Err(Refused::store(RECORDS_REFUSED))])
        };
        let (drawn, reached) = scripted(Vec::new(), observe, || drawn_behind_zero(dir, draw));
        let steps = steps_of(reached);
        assert_eq!(steps, retirement()[..=place], "{call}");
        assert_eq!((drawn, calls), (Err(Cut::new(cut)), 1), "{call}");
        assert_eq!(leftovers(dir), left, "{call}");
        let moved = if place == SYNC_BEHIND_MARKER {
            "soak-store"
        } else {
            "soak-store.removed"
        };
        assert_eq!(identity_of(&dir.join(moved)), refusing, "{call}");
    }
}

fn under(root: &Path) -> Entries {
    let found = entries(root).into_iter();
    found
        .map(|(path, bytes)| (path.strip_prefix(root).unwrap().to_owned(), bytes))
        .collect()
}

/// If a substitute directory takes the live name at `marker_file_sync()` or the staging name at `SYNC_BEHIND_STAGING`, `drawn_behind_zero` returns a `Cut` naming the entry the substitute took, regardless of whether `RETIRING` already existed. Both directories retain their contents, and `RETIRING` identifies the moved store.
#[test]
fn a_directory_that_takes_the_store_s_name_during_its_retirement_is_refused_and_both_keep_their_records()
 {
    let rows: [(Option<usize>, usize, &'static str, &[RecordStep]); 4] = [
        (
            None,
            marker_file_sync(),
            "soak-store",
            &retirement()[..=SYNC_BEHIND_MARKER],
        ),
        (
            Some(SYNC_BEHIND_MARKER),
            marker_file_sync(),
            "soak-store",
            &retirement()[..=SYNC_BEHIND_MARKER],
        ),
        (
            None,
            SYNC_BEHIND_STAGING,
            "soak-store.removed",
            &retirement()[..=SYNC_BEHIND_STAGING],
        ),
        (
            Some(SYNC_BEHIND_MARKER),
            SYNC_BEHIND_STAGING,
            "soak-store.removed",
            &retirement()[..=SYNC_BEHIND_STAGING],
        ),
    ];
    for (first, place, taken, through) in rows {
        substituted_retirement(first, place, taken, through);
    }
}

#[test]
fn a_directory_that_takes_the_staging_name_ahead_of_a_staged_store_s_emptying_is_refused_and_both_keep_their_records()
 {
    let resumed = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    let staged = "soak-store.removed";
    substituted_retirement(Some(SYNC_BEHIND_STAGING), 1, staged, &resumed);
}

fn substituted_retirement(
    first: Option<usize>,
    place: usize,
    taken: &'static str,
    through: &[RecordStep],
) {
    let case = format!("{taken} at step {place} behind a first cut at {first:?}");
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let live = dir.join("soak-store");
    let (mut lock, earlier) = stored(&scratch);
    let marked = identity_of(&live);
    let mut start = live.clone();
    if let Some(cut) = first {
        let failed = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(dir, cut), Err(failed), "{case}");
        if first == Some(SYNC_BEHIND_STAGING) {
            start = dir.join("soak-store.removed");
        }
        let name = start.file_name().unwrap().to_str().unwrap();
        assert_eq!(leftovers(dir), [name, RETIRING], "{case}");
    }
    let records = under(&start);
    assert!(
        !records.is_empty(),
        "premise: the store holds records: {case}"
    );
    let (other, moved) = (dir.join("other-store"), dir.join("moved-store"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&other)
        .unwrap();
    std::fs::write(other.join("left"), b"left\n").unwrap();
    let substitute = identity_of(&other);
    let state = dir.to_owned();
    let observe = at_steps(place..=place, move || {
        std::fs::rename(state.join(taken), state.join("moved-store")).unwrap();
        std::fs::rename(state.join("other-store"), state.join(taken)).unwrap();
    });
    let mixed = || VecDeque::from([Ok(()), Err(Refused::store(RECORDS_REFUSED))]);
    let (drawn, reached) = scripted(Vec::new(), observe, || drawn_behind_zero(dir, mixed));
    assert_eq!(steps_of(reached), through, "{case}");
    let refused = format!("{taken} is another directory than the admitted store");
    assert_eq!(drawn, Err(Cut::new(refused)), "{case}");
    assert_eq!(leftovers(dir), [taken, RETIRING], "{case}");
    assert_eq!(identity_of(&dir.join(taken)), substitute, "{case}");
    assert_eq!(
        under(&dir.join(taken)),
        [(PathBuf::from("left"), Some(b"left\n".to_vec()))],
        "{case}"
    );
    assert_eq!(identity_of(&moved), marked, "{case}");
    assert_eq!(under(&moved), records, "the marked store's records: {case}");
    let marker = state::read(dir, RETIRING).unwrap();
    assert_eq!(marker.as_deref(), Some(marked.as_str()), "{case}");

    let stands = entries(dir);
    let next = || drawn_behind_zero(dir, mixed);
    let (next, reached) = scripted(Vec::new(), Box::new(|_| {}), next);
    let unlisted = "soak-store holds left, which is no record of the store";
    assert_eq!(next, Err(Cut::new(unlisted)), "the next draw: {case}");
    assert_eq!(reached, [], "the next draw reached a record step: {case}");
    assert_eq!(entries(dir), stands, "the next draw: {case}");
    let admission = admit_store(dir);
    assert_eq!(admission, Err(Cut::new(unlisted)), "{case}");

    let mut sessions = Sessions::new(&mut lock);
    let (next, _) = scripted(Vec::new(), Box::new(|_| {}), || sessions.draw(1));
    assert_eq!(next, Ok(()), "a draw behind no zeroing: {case}");
    let took = numbers(&sessions.take());
    assert_eq!(took, &earlier[..2], "a store's first sessions: {case}");
    let (left, marker): (&[&str], _) = match taken == "soak-store.removed" {
        true => (&["soak-store", "soak-store.removed"], None),
        false => (&["soak-store", RETIRING], Some(marked.as_str())),
    };
    assert_eq!(leftovers(dir), left, "{case}");
    let stands = state::read(dir, RETIRING).unwrap();
    assert_eq!(stands.as_deref(), marker, "{case}");
    assert_eq!(identity_of(&dir.join(taken)), substitute, "{case}");
    let held = under(&dir.join(taken));
    let foreign = (PathBuf::from("left"), Some(b"left\n".to_vec()));
    assert!(held.contains(&foreign), "{case}: {held:?}");
    assert_eq!(identity_of(&moved), marked, "{case}");
    assert_eq!(under(&moved), records, "the marked store's records: {case}");
    let admission = admit_store(dir);
    assert_eq!(
        admission,
        Err(Cut::new(unlisted)),
        "behind the draw: {case}"
    );
}

#[test]
fn a_directory_that_takes_the_staging_name_behind_the_rename_or_behind_the_records_unlink_is_refused()
 {
    #[derive(Debug, Clone, Copy)]
    enum Left {
        Directory,
        File,
        Link,
        Nothing,
    }
    let lefts = [Left::Directory, Left::File, Left::Link, Left::Nothing];
    let rows = [false, true].into_iter();
    let rows = rows.flat_map(|cleared| lefts.map(|left| (cleared, left, false)));
    for (cleared, left, unsynced) in rows.chain([(false, Left::Directory, true)]) {
        let case = format!(
            "{left:?} at the staging name, behind the unlinks: {cleared}, a failed sync: {unsynced}"
        );
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (_lock, _) = stored(&scratch);
        let marked = identity_of(&dir.join("soak-store"));
        let records = under(&dir.join("soak-store"));
        assert!(!records.is_empty(), "premise: the store holds records");
        let (staged, moved) = (dir.join("soak-store.removed"), dir.join("moved-store"));
        let planted = Rc::new(std::cell::RefCell::new(None));
        let (from, aside, noted) = (staged.clone(), moved.clone(), Rc::clone(&planted));
        let substitute: Box<dyn FnOnce()> = Box::new(move || {
            std::fs::rename(&from, &aside).unwrap();
            match left {
                Left::Directory => {
                    std::fs::DirBuilder::new()
                        .mode(0o700)
                        .create(&from)
                        .unwrap();
                    if !cleared {
                        std::fs::write(from.join("left"), b"left\n").unwrap();
                    }
                    *noted.borrow_mut() = Some(identity_of(&from));
                }
                Left::File => put(&from, b"left\n").unwrap(),
                Left::Link => std::os::unix::fs::symlink(&aside, &from).unwrap(),
                Left::Nothing => {}
            }
        });
        match cleared {
            true => CLEARED.set(Some(substitute)),
            false => STAGED.set(Some(substitute)),
        }
        let mixed = || VecDeque::from([Ok(()), Err(Refused::store(RECORDS_REFUSED))]);
        let draw = || drawn_behind_zero(dir, mixed);
        let script = match unsynced {
            true => cut_with(SYNC_BEHIND_STAGING, eio_on(dir)),
            false => Vec::new(),
        };
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let (state, notes) = (dir.to_owned(), Rc::clone(&opened));
        let observe = at_steps(SYNC_BEHIND_STAGING - 1..=SYNC_BEHIND_STAGING, move || {
            notes.borrow_mut().push(descriptors_on(&state));
        });
        let (drawn, reached) = scripted(script, observe, draw);
        let unrun = STAGED.take().is_some() || CLEARED.take().is_some();
        assert!(!unrun, "premise: the substitution ran: {case}");
        let failed = reached.last().and_then(|(_, outcome)| *outcome);
        let cut = unsynced.then(|| eio_on(dir));
        assert_eq!(failed, cut, "the outcome of the last step: {case}");
        let opened = opened.take();
        let [ahead, held] = &opened[..] else {
            panic!("the observer read {} steps: {case}", opened.len());
        };
        let added = held.iter().filter(|number| !ahead.contains(number));
        assert_eq!(
            added.count(),
            1,
            "the descriptors the sync's open added on the state directory: {case}"
        );
        let steps = steps_of(reached);
        assert_eq!(steps, retirement()[..=SYNC_BEHIND_STAGING], "{case}");
        let (refused, stands): (&str, &[&str]) = match left {
            Left::Directory => (
                "soak-store.removed is another directory than the admitted store",
                &["soak-store.removed", RETIRING],
            ),
            Left::File | Left::Link => (
                "soak-store.removed is no directory",
                &["soak-store.removed", RETIRING],
            ),
            Left::Nothing => ("soak-store.removed NotFound", &[RETIRING]),
        };
        let refused = match unsynced {
            true => format!("{refused}; soak-store InputOutputError"),
            false => refused.to_owned(),
        };
        assert_eq!(drawn, Err(Cut::new(refused)), "{case}");
        assert_eq!(leftovers(dir), stands, "{case}");
        match left {
            Left::Directory => {
                assert_eq!(Some(identity_of(&staged)), planted.take(), "{case}");
                let held: Entries = match cleared {
                    true => Vec::new(),
                    false => vec![(PathBuf::from("left"), Some(b"left\n".to_vec()))],
                };
                assert_eq!(under(&staged), held, "the substitute's entries: {case}");
            }
            Left::File => assert_eq!(std::fs::read(&staged).unwrap(), b"left\n", "{case}"),
            Left::Link => {
                let link = std::fs::symlink_metadata(&staged).unwrap();
                assert!(link.file_type().is_symlink(), "{case}");
                assert_eq!(std::fs::read_link(&staged).unwrap(), moved, "{case}");
            }
            Left::Nothing => {}
        }
        assert_eq!(identity_of(&moved), marked, "{case}");
        let held = if cleared { Vec::new() } else { records };
        assert_eq!(under(&moved), held, "the moved store's records: {case}");
        let marker = state::read(dir, RETIRING).unwrap();
        assert_eq!(marker.as_deref(), Some(marked.as_str()), "{case}");
    }
}

#[test]
fn a_store_that_reads_as_a_mount_point_behind_its_admission_is_refused_at_the_next_check_of_its_name()
 {
    #[derive(Debug, Clone, Copy)]
    enum Covered {
        At(usize),
        Staged,
        Cleared,
    }
    let rows = [
        (
            Covered::At(marker_file_sync()),
            "soak-store",
            SYNC_BEHIND_MARKER,
        ),
        (Covered::Staged, "soak-store.removed", SYNC_BEHIND_STAGING),
        (
            Covered::At(SYNC_BEHIND_STAGING),
            "soak-store.removed",
            SYNC_BEHIND_STAGING,
        ),
        (Covered::Cleared, "soak-store.removed", SYNC_BEHIND_STAGING),
    ];
    for (from, name, through) in rows {
        let case = format!("{from:?}");
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (_lock, _) = stored(&scratch);
        let marked = identity_of(&dir.join("soak-store"));
        let records = under(&dir.join("soak-store"));
        assert!(!records.is_empty(), "premise: the store holds records");
        let covered = Rc::new(Cell::new(false));
        let reports = Cell::new(0);
        let seen = std::cell::RefCell::new(Vec::new());
        let mounted = |root: &std::fs::File| -> std::io::Result<bool> {
            let fresh = refreshed(&seen, root)?;
            let reported = covered.get() && fresh;
            reports.set(reports.get() + usize::from(reported));
            Ok(reported)
        };
        let (at, seam) = (Rc::clone(&covered), Rc::clone(&covered));
        let sync_open = SYNC_BEHIND_STAGING - 1;
        let observe: Box<dyn FnMut(RecordStep)> = match from {
            Covered::At(place) => at_steps(place..=place, move || at.set(true)),
            // The `Staged` cover ends when the directory sync behind the rename opens the state directory, so only the check between the rename and that sync reads it.
            Covered::Staged => at_steps(sync_open..=sync_open, move || at.set(false)),
            Covered::Cleared => Box::new(|_| {}),
        };
        let cover: Box<dyn FnOnce()> = Box::new(move || seam.set(true));
        match from {
            Covered::Staged => STAGED.set(Some(cover)),
            Covered::Cleared => CLEARED.set(Some(cover)),
            Covered::At(_) => {}
        }
        let removal = || remove_store_with(dir, &mounted);
        let (removed, reached) = scripted(Vec::new(), observe, removal);
        let unrun = STAGED.take().is_some() || CLEARED.take().is_some();
        assert!(!unrun, "premise: the seam ran: {case}");
        assert_eq!(reports.get(), 1, "the mounts the reader reported: {case}");
        let steps = steps_of(reached);
        assert_eq!(steps, retirement()[..=through], "{case}");
        let refused = format!("{name} is a mount point");
        assert_eq!(removed, Err(Cut::new(refused)), "{case}");
        assert_eq!(leftovers(dir), [name, RETIRING], "{case}");
        assert_eq!(identity_of(&dir.join(name)), marked, "{case}");
        let held = match from {
            Covered::Cleared => Vec::new(),
            _ => records,
        };
        assert_eq!(under(&dir.join(name)), held, "the store's records: {case}");
        let marker = state::read(dir, RETIRING).unwrap();
        assert_eq!(marker.as_deref(), Some(marked.as_str()), "{case}");
    }
}

/// `Opens` owns an inotify descriptor. `of` watches opens and reads on `dirs` and their immediate entries. Inotify can coalesce identical unread events.
struct Opens(std::fs::File);

impl Opens {
    fn of(dirs: &[&Path]) -> Self {
        Self::with(dirs, libc::IN_OPEN | libc::IN_ACCESS)
    }

    fn with(paths: &[&Path], mask: u32) -> Self {
        use std::os::fd::FromRawFd;
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: `inotify_init1` takes flags alone and returns a new descriptor or -1.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `fd` is an open descriptor that this function alone owns.
        let watch = unsafe { std::fs::File::from_raw_fd(fd) };
        for path in paths {
            let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            // SAFETY: `path` owns its NUL-terminated string for the duration of the call.
            let added = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
            assert!(added >= 0, "{}", std::io::Error::last_os_error());
        }
        Self(watch)
    }

    /// `taken` drains the queue and returns the number of events it held.
    fn taken(&mut self) -> usize {
        use std::io::Read;
        const HEADER: usize = 16;
        let (mut events, mut buffer) = (0, [0_u8; 4096]);
        loop {
            let read = match self.0.read(&mut buffer) {
                Ok(0) => return events,
                Ok(read) => read,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return events,
                Err(error) => panic!("{error}"),
            };
            let mut at = 0;
            while at < read {
                let name = buffer[at + HEADER - 4..at + HEADER].try_into().unwrap();
                at += HEADER + u32::from_ne_bytes(name) as usize;
                events += 1;
            }
        }
    }
}

/// When every session accepts, `drawn_behind_zero` calls `draw` once, executes zero state-directory record steps, and preserves the directory entries and store identity.
#[test]
fn a_draw_that_every_session_accepts_is_made_once_and_reaches_no_file_of_the_state_directory() {
    for marked in [false, true] {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (_lock, _) = stored(&scratch);
        if marked {
            state::publish(&scratch.anchored(), RETIRING, b"an earlier retirement\n").unwrap();
        }
        let standing = || {
            let names = std::fs::read_dir(dir).unwrap();
            let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            (names, identity_of(&dir.join("soak-store")))
        };
        let before = standing();
        let mut calls = 0;
        let draw = || {
            calls += 1;
            VecDeque::from([Ok::<_, Refused>(()), Ok(())])
        };
        let mut opens = Opens::of(&[dir, &dir.join("soak-store")]);
        let (drawn, reached) = scripted(Vec::new(), Box::new(|_| {}), || {
            drawn_behind_zero(dir, draw)
        });
        let opened = opens.taken();
        assert_eq!(drawn.map(|drawn| drawn.len()), Ok(2));
        assert_eq!((calls, reached, opened), (1, Vec::new(), 0), "{marked}");
        let (read, steps) = scripted(Vec::new(), Box::new(|_| {}), || match marked {
            true => state::read(dir, RETIRING).is_ok_and(|marker| marker.is_some()),
            false => admit_store(dir).is_ok(),
        });
        assert!(read && steps.is_empty(), "{marked}");
        assert_ne!(opens.taken(), 0, "{marked}");
        assert_eq!(standing(), before, "{marked}");
    }
}

#[test]
fn the_soak_store_draws_rising_sessions_and_the_advance_passes_the_last_one_behind_a_zeroing() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = BuildScratch::new();
    let state = scratch.path();
    Record::sample().write(&scratch.anchored());
    let locked = || freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
    let mut lock = locked().unwrap();
    assert_eq!(recover_store(state), Ok(()));
    let sessions = |lock: &mut OwnerLock, count: usize| -> Vec<u64> {
        authorities(lock, count)
            .into_iter()
            .map(|draw| draw.unwrap().take(lock).unwrap().authority.session().get())
            .collect()
    };
    let ahead = sessions(&mut lock, 6);
    assert!(ahead.windows(2).all(|pair| pair[0] < pair[1]), "{ahead:?}");
    let last = ahead[5];

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    let fresh = drawn(&mut lock).unwrap();
    assert!(fresh <= last, "{fresh} {last}");
    assert_eq!(recover_store(state), Ok(()));
    let resumed = drawn(&mut lock).unwrap();
    assert!(resumed > last, "{resumed} {last}");

    assert_eq!(keep_store(state), Ok(()));
    assert_eq!(recover_store(state), Ok(()));
    let recovered = drawn(&mut lock).unwrap();
    assert!(recovered > resumed, "{recovered} {resumed}");

    let step = ahead[1] - ahead[0];
    let needed = usize::try_from((recovered - ahead[0]) / step).unwrap() + 2;
    let tries = usize::try_from(recovered).unwrap().saturating_add(2);
    assert!(needed <= tries, "{needed} {tries}");
    assert_eq!(remove_store(state), Ok(()));
    assert_eq!(store_absent(state), Ok(true));
    assert_eq!(settle_store(state, false), Ok(()));
    let short = advanced(|| drawn(&mut lock), || true, recovered, needed - 1);
    assert_eq!(short, Advance::Behind);
    assert_eq!(remove_store(state), Ok(()));
    let mut draws = 0;
    let counted = |lock: &mut OwnerLock, draws: &mut usize| {
        *draws += 1;
        drawn(lock)
    };
    let passed = advanced(|| counted(&mut lock, &mut draws), || true, recovered, tries);
    assert_eq!(passed, Advance::Passed);
    assert_eq!(draws, needed);
    let next = drawn(&mut lock).unwrap();
    assert!(next > recovered, "{next} {recovered}");
    drop(lock);

    let mut lock = locked().unwrap();
    let reopened = drawn(&mut lock).unwrap();
    assert!(reopened > next, "{reopened} {next}");
}

#[test]
fn a_fresh_bind_is_held_to_the_admitted_serial_controller_and_namespace() {
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let whole = controller_of(&held, (held.nsid(), held.capacity()));
    let admitted = Device {
        serial: held.serial().to_owned(),
        namespace: whole.namespace().to_owned(),
        size: held.capacity(),
        step: Binding::Bind,
        bound: None,
        resolved: Some(whole),
        boot: super::binding::BOOT.to_owned(),
    };
    assert_eq!(as_admitted(&admitted, held.clone()), Ok(held.clone()));

    let why = "bind: the bound volume is not the admitted controller and namespace";
    let refusal =
        |wrote: &Recorded| Err((why.to_owned(), Standing::Misbound(Box::new(wrote.clone()))));
    let elsewhere = moved(&held, "0000:00:1e.0");
    assert_eq!(
        as_admitted(&admitted, elsewhere.clone()),
        refusal(&elsewhere)
    );
    let renumbered = (held.nsid() + 1, held.capacity());
    let resized = (held.nsid(), held.capacity() + 4096);
    for (nsid, capacity) in [renumbered, resized] {
        let other = Device {
            resolved: Some(controller_of(&held, (nsid, capacity))),
            ..admitted.clone()
        };
        assert_eq!(as_admitted(&other, held.clone()), refusal(&held));
    }
    let renamed = Device {
        serial: "vol0123456789abcdef1".to_owned(),
        ..admitted.clone()
    };
    assert_eq!(as_admitted(&renamed, held.clone()), refusal(&held));
    let unresolved = Device {
        resolved: None,
        ..admitted
    };
    assert_eq!(as_admitted(&unresolved, held.clone()), refusal(&held));
}

#[test]
fn a_release_behind_a_refused_bind_is_held_to_the_stale_record_for_a_reuse_alone() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    scratch.with_state(|dir| mappings.write(dir)).unwrap();
    let pair = mappings.pair();
    let _host = made_host(scratch.path(), pair.0, pair.1);
    let lock = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let (published, _) = mappings.standing(Check::Current).unwrap();
    let stale = moved(&published, "0000:00:1e.0");
    let serial = published.serial();

    assert_eq!(held_to(Binding::Reuse, Some(&stale), None), Some(&stale));
    assert_eq!(held_to(Binding::Reuse, None, None), None);
    for step in [Binding::Bind, Binding::RemoveThenBind, Binding::Refuse] {
        assert_eq!(held_to(step, Some(&stale), None), None, "{step:?}");
        let wrote = held_to(step, Some(&stale), Some(&published));
        assert_eq!(wrote, Some(&published), "{step:?}");
    }
    let admitted = |whole| admitted_volume(&lock, pair, serial, whole);
    let refusal = Err(Refused::new("mappings-volume"));
    assert_eq!(admitted(Some(&stale)), refusal);
    assert_eq!(
        admitted(held_to(Binding::Reuse, Some(&stale), None)),
        refusal
    );
    let behind_removal = held_to(Binding::RemoveThenBind, Some(&stale), None);
    assert_eq!(admitted(behind_removal), Ok(published.clone()));

    let source = include_str!("measure.rs");
    assert!(
        source.contains(
            "let Some(whole) = held_to(device.step, device.bound.as_ref(), wrote) else {"
        )
    );
    assert!(!source.contains("release(&device.serial, device.bound.as_ref()"));
}

fn refusal(reason: &str) -> Result<&'static Path, Refused> {
    Err(Refused {
        reason: Some(reason.to_owned()),
        ..Refused::new("device-directory")
    })
}

#[test]
fn the_real_reader_reads_one_mount_id_inside_a_mount_and_another_across_mounts() {
    use super::device::viewed;
    let scratch = Scratch::new();
    let inside = scratch.path().join("inside");
    std::fs::create_dir(&inside).unwrap();
    let (outer, inner) = (viewed(scratch.path()).unwrap(), viewed(&inside).unwrap());
    assert_eq!(outer.2, inner.2);
    assert_ne!((outer.0, outer.1), (inner.0, inner.1));
    let (root, proc) = (
        viewed(Path::new("/")).unwrap(),
        viewed(Path::new("/proc")).unwrap(),
    );
    assert_ne!(root.2, proc.2);
    let table = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let mut mounted = table.lines().filter_map(|line| {
        let mut fields = line.split(' ');
        let id = fields.next()?.parse::<u64>().ok()?;
        (fields.nth(3)? == "/proc").then_some(id)
    });
    assert_eq!(mounted.next_back(), Some(proc.2), "the mount id of /proc");
}

#[repr(C)]
struct MarkedStatx {
    aligned: [libc::statx; 0],
    bytes: [u8; size_of::<libc::statx>()],
}

#[inline(never)]
fn stained() {
    std::hint::black_box([u64::MAX; 1024]);
}

/// For the calling thread's lifetime, the filter answers `statx` with `SECCOMP_RET_ERRNO` (errno 0) and allows every other system call.
fn answer_statx_with_no_record() {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: code as u16,
        jt,
        jf: 0,
        k,
    };
    // The system call's number is the first word of `seccomp_data`.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            libc::SYS_statx as u32,
        ),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ERRNO),
    ];
    super::binding::filtered(&filter);
}

/// When `statx` returns 0 and leaves the record unchanged, `identified` and `viewed` return `InvalidData` even though `fdinfo` still reports the mount ID that `identified` read before filtering.
#[test]
fn a_statx_answer_that_writes_no_record_reads_invalid_data_through_the_real_reader() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_statx_answer_that_writes_no_record_reads_invalid_data_through_the_real_reader",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(
        id,
        std::time::Duration::from_secs(60),
        a_filtered_statx_is_refused,
    );
}

fn a_filtered_statx_is_refused() {
    use super::device::{identified, mount_id, viewed};
    use std::io::ErrorKind;
    use std::os::unix::io::AsRawFd;
    type View = std::io::Result<(u64, u64, u64)>;
    let scratch = Scratch::new();
    let dir = std::fs::File::open(scratch.path()).unwrap();
    let real = identified(&dir).unwrap();
    assert_eq!(viewed(scratch.path()).unwrap(), real, "premise: one view");
    assert_eq!(mount_id(&dir).unwrap(), real.2, "premise: one mount ID");
    let alone: fn(&std::fs::File) -> std::io::Result<u64> = std::hint::black_box(mount_id);
    let direct: fn(&std::fs::File) -> View = std::hint::black_box(identified);
    let through: fn(&Path) -> View = std::hint::black_box(viewed);
    let (answer, read, table) = std::thread::scope(|scope| {
        let filtered = scope.spawn(|| {
            answer_statx_with_no_record();
            let mut marked = MarkedStatx {
                aligned: [],
                bytes: [0xa5; size_of::<libc::statx>()],
            };
            let (fd, flags) = (dir.as_raw_fd(), libc::AT_EMPTY_PATH);
            let record = (&raw mut marked).cast::<libc::statx>();
            // SAFETY: the path is a NUL-terminated empty string, `dir` keeps its descriptor open across the call, and `marked` is writable storage with the size and alignment of one `statx` record.
            let answer =
                unsafe { libc::statx(fd, c"".as_ptr(), flags, libc::STATX_MNT_ID, record) };
            let untouched = marked.bytes == [0xa5; size_of::<libc::statx>()];
            stained();
            let alone = alone(&dir).map_err(|error| error.kind());
            stained();
            let direct = direct(&dir).map_err(|error| error.kind());
            stained();
            let through = through(scratch.path()).map_err(|error| error.kind());
            let table = std::fs::read_to_string(format!("/proc/thread-self/fdinfo/{fd}"));
            (
                (answer, untouched),
                (alone, direct, through),
                table.unwrap(),
            )
        });
        filtered.join().expect("the filtered thread returns")
    });
    assert_eq!(
        answer,
        (0, true),
        "premise: the filter answers `statx` with 0 and nothing is written"
    );
    let listed = format!("mnt_id:\t{}\n", real.2);
    assert_eq!(table.matches(&listed).count(), 1, "premise: {table}");
    let (alone, direct, through) = read;
    assert_eq!(alone, Err(ErrorKind::InvalidData));
    assert_eq!(direct, Err(ErrorKind::InvalidData));
    assert_eq!(through, Err(ErrorKind::InvalidData));
}

#[test]
fn a_not_found_behind_a_successful_open_reads_invalid_data_and_an_absent_path_reads_not_found() {
    use super::device::viewed_by;
    use std::io::ErrorKind;
    let scratch = Scratch::new();
    let failing = |kind: ErrorKind| move |_: &std::fs::File| Err(kind.into());
    let lost = viewed_by(scratch.path(), &failing(ErrorKind::NotFound)).unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::InvalidData);
    let denied = viewed_by(scratch.path(), &failing(ErrorKind::PermissionDenied)).unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::PermissionDenied);
    let unread = |_: &std::fs::File| -> std::io::Result<(u64, u64, u64)> {
        panic!("an absent path gives no descriptor to read")
    };
    let missing = viewed_by(&scratch.path().join("missing"), &unread).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert_eq!(
        viewed_by(scratch.path(), &|_| Ok((1, 2, 3))).unwrap(),
        (1, 2, 3)
    );
}

#[test]
fn a_link_at_the_device_directory_s_name_and_a_directory_inside_it_are_refused() {
    use super::device::{admitted_device_dir, viewed};
    let scratch = super::commands_tests::private_scratch();
    use super::owner_tests::private as made;
    let target = scratch.path().join("target");
    made(&target);
    let same = |_: &Path| Ok((7, 11, 1));
    let fed = scratch.path().join("fed");
    std::os::unix::fs::symlink(&target, &fed).unwrap();
    let admitted = admitted_device_dir(&fed, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(admitted, refusal("view InvalidData"), "fed views");
    let slashed = PathBuf::from(format!("{}/", fed.display()));
    let spelled = admitted_device_dir(&slashed, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(spelled, refusal("parent"), "a trailing separator");
    let direct = admitted_device_dir(&target, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(direct.map(Path::to_owned), Ok(target.clone()));
    let rows = [
        ("dangling", scratch.path().join("missing"), "view NotFound"),
        ("linked", target.clone(), "view InvalidData"),
    ];
    for (name, to, reason) in rows {
        let link = scratch.path().join(name);
        std::os::unix::fs::symlink(&to, &link).unwrap();
        let admitted = admitted_device_dir(&link, own_uid(), &viewed).map(|(dir, _)| dir);
        assert_eq!(admitted, refusal(reason), "{name}");
        assert_eq!(std::fs::read_link(&link).unwrap(), to, "{name}");
    }

    let device = scratch.path().join("device");
    made(&device);
    std::fs::write(device.join("entry"), b"kept\n").unwrap();
    let admitted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
    std::os::unix::fs::symlink(&target, device.join("linked")).unwrap();
    let holding = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(holding.map(Path::to_owned), Ok(device.clone()), "a link");
    made(&device.join("inner"));
    let held = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(held, refusal("entry directory"));
    assert!(device.join("inner").is_dir());
    std::fs::remove_dir(device.join("inner")).unwrap();
    std::fs::set_permissions(&device, std::fs::Permissions::from_mode(0o300)).unwrap();
    let unlisted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    let reason = format!("owner {} mode 300", own_uid());
    assert_eq!(unlisted, refusal(&reason));
    std::fs::set_permissions(&device, std::fs::Permissions::from_mode(0o700)).unwrap();
    let admitted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
    assert_eq!(std::fs::read(device.join("entry")).unwrap(), b"kept\n");
}

#[test]
fn a_device_directory_with_no_absolute_parent_or_no_name_is_refused_ahead_of_any_reading() {
    use super::device::admitted_device_dir;
    let unread = |path: &Path| -> std::io::Result<(u64, u64, u64)> {
        panic!("an unexpected reading of {path:?}")
    };
    let spellings = [
        "relative/device",
        "device",
        "/",
        "/parent/..",
        "/parent/device/",
        "/parent/device/.",
        "/parent//device",
    ];
    for dir in spellings {
        let admitted = admitted_device_dir(Path::new(dir), own_uid(), &unread).map(|(dir, _)| dir);
        assert_eq!(admitted, refusal("parent"), "{dir}");
    }
}

/// If `parent` or `above` has a group or other write bit, `admitted_device_dir` refuses with `parent <path>` for the writable directory before reading any view. Restoring mode 0700 permits admission whether `device` exists or is absent.
#[test]
fn a_write_bit_for_group_or_others_above_the_device_directory_refuses_it_by_the_writable_directory_s_path()
 {
    use super::device::admitted_device_dir;
    use super::owner_tests::private as made;
    let scratch = super::commands_tests::private_scratch();
    let above = scratch.path().join("above");
    let (parent, device) = (above.join("parent"), above.join("parent/device"));
    made(&above);
    made(&parent);
    let views = Cell::new(0);
    let same = |path: &Path| {
        views.set(views.get() + 1);
        match path.ends_with("device") && !device.is_dir() {
            true => Err(std::io::ErrorKind::NotFound.into()),
            false => Ok((7, 11, 1)),
        }
    };
    let mode = |dir: &Path, bits: u32| {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    for stands in [false, true] {
        if stands {
            made(&device);
        }
        for shared in [&parent, &above] {
            let private = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
            assert_eq!(private.map(Path::to_owned), Ok(device.clone()), "{stands}");
            for bits in [0o720, 0o702, 0o722] {
                mode(shared, bits);
                views.set(0);
                let admitted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
                let reason = format!("parent {}", shared.display());
                assert_eq!(admitted, refusal(&reason), "{bits:o} {stands}");
                assert_eq!(views.get(), 0, "{bits:o} {stands}: no view is read");
            }
            mode(shared, 0o700);
        }
        assert_eq!(device.is_dir(), stands, "the admission makes no directory");
    }
    let admitted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    assert_eq!(admitted.map(Path::to_owned), Ok(device.clone()));
}

/// `admitted_device_dir` admits matching caller and process 1 views whether `device` exists in both or is absent from both. It returns `mount view` if a device number, inode number or mount ID differs, or if only one view contains `device`. For other read failures, it returns `host view <kind>` for process 1 and `view <kind>` for the caller.
#[test]
fn a_view_of_process_one_that_differs_from_the_caller_s_or_cannot_be_read_refuses_the_device_directory()
 {
    use super::device::admitted_device_dir;
    use super::owner_tests::private as made;
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    type View = Result<(u64, u64, u64), std::io::ErrorKind>;
    let scratch = super::commands_tests::private_scratch();
    let parent = scratch.path().join("parent");
    made(&parent);
    let device = parent.join("device");
    let hosted = |path: &Path| Path::new("/proc/1/root").join(path.strip_prefix("/").unwrap());
    let own = (
        PathBuf::from("/proc/thread-self/ns/mnt"),
        PathBuf::from("/proc/thread-self/root"),
    );
    let host = (
        PathBuf::from("/proc/1/ns/mnt"),
        PathBuf::from("/proc/1/root"),
    );
    let (host_parent, host_device) = (hosted(&parent), hosted(&device));
    let agreed = |path: &Path, stands: bool| -> View {
        let names = |pair: (&Path, &Path)| path == pair.0 || path == pair.1;
        if names((&own.0, &host.0)) {
            Ok((4, 1, 3))
        } else if names((&own.1, &host.1)) {
            Ok((8, 2, 20))
        } else if names((&parent, &host_parent)) {
            Ok((8, 30, 20))
        } else if names((&device, &host_device)) {
            stands.then_some((8, 31, 20)).ok_or(NotFound)
        } else {
            panic!("an unexpected reading of {path:?}")
        }
    };
    let rows: [(bool, &Path, View, Option<&str>); 18] = [
        (false, &device, Err(NotFound), None),
        (true, &device, Ok((8, 31, 20)), None),
        (false, &host.0, Ok((4, 9, 3)), Some("mount view")),
        (false, &host.1, Ok((8, 2, 21)), Some("mount view")),
        (false, &host_parent, Ok((8, 30, 21)), Some("mount view")),
        (false, &host_parent, Ok((8, 33, 20)), Some("mount view")),
        (false, &host_parent, Ok((9, 30, 20)), Some("mount view")),
        (true, &host_device, Ok((8, 31, 21)), Some("mount view")),
        (true, &host_device, Ok((8, 34, 20)), Some("mount view")),
        (true, &host_device, Err(NotFound), Some("mount view")),
        (false, &host_device, Ok((8, 31, 20)), Some("mount view")),
        (
            false,
            &host.0,
            Err(PermissionDenied),
            Some("host view PermissionDenied"),
        ),
        (
            false,
            &host.1,
            Err(PermissionDenied),
            Some("host view PermissionDenied"),
        ),
        (
            false,
            &host_parent,
            Err(NotFound),
            Some("host view NotFound"),
        ),
        (
            true,
            &host_device,
            Err(PermissionDenied),
            Some("host view PermissionDenied"),
        ),
        (
            false,
            &own.0,
            Err(PermissionDenied),
            Some("view PermissionDenied"),
        ),
        (false, &parent, Err(NotFound), Some("view NotFound")),
        (
            true,
            &device,
            Err(PermissionDenied),
            Some("view PermissionDenied"),
        ),
    ];
    for (row, (stands, changed, read, reason)) in rows.into_iter().enumerate() {
        if stands && !device.is_dir() {
            made(&device);
        }
        if !stands && device.is_dir() {
            std::fs::remove_dir(&device).unwrap();
        }
        let viewed = |path: &Path| {
            let held = path.starts_with("/proc/thread-self/fd");
            let path = if held { device.as_path() } else { path };
            match path == changed {
                true => read.map_err(std::io::Error::from),
                false => agreed(path, stands).map_err(std::io::Error::from),
            }
        };
        let admitted = admitted_device_dir(&device, own_uid(), &viewed).map(|(dir, _)| dir);
        match reason {
            Some(reason) => assert_eq!(admitted, refusal(reason), "row {row}"),
            None => assert_eq!(admitted, Ok(device.as_path()), "row {row}"),
        }
        assert_eq!(device.is_dir(), stands, "row {row}");
    }
}

#[test]
fn the_admission_lists_and_returns_the_directory_it_held_behind_an_exchange_at_its_name() {
    use super::device::admitted_device_dir;
    use super::owner_tests::private as made;
    use std::os::unix::fs::MetadataExt;
    for inner_in_held in [true, false] {
        let scratch = super::commands_tests::private_scratch();
        let device = scratch.path().join("device");
        let (aside, impostor) = (
            scratch.path().join("aside"),
            scratch.path().join("impostor"),
        );
        made(&device);
        made(&impostor);
        let held = std::fs::metadata(&device).unwrap().ino();
        made(&match inner_in_held {
            true => device.join("inner"),
            false => impostor.join("inner"),
        });
        let (exchanged, named) = (Cell::new(false), Cell::new(0));
        let viewed = |path: &Path| {
            if path.starts_with("/proc/thread-self/fd") && !exchanged.replace(true) {
                std::fs::rename(&device, &aside).unwrap();
                std::fs::rename(&impostor, &device).unwrap();
            }
            if path == device {
                named.set(named.get() + 1);
            }
            Ok((7, 11, 1))
        };
        let admitted = admitted_device_dir(&device, own_uid(), &viewed);
        assert!(exchanged.get(), "premise: the exchange ran");
        assert_eq!(named.get(), 0, "no view of the name on the caller's side");
        match (inner_in_held, admitted) {
            (true, Err(refused)) => assert_eq!(Err(refused), refusal("entry directory")),
            (false, Ok((_, Some(hold)))) => assert_eq!(hold.metadata().unwrap().ino(), held),
            (_, other) => panic!("{inner_in_held}: {other:?}"),
        }
    }
}

#[test]
fn a_differing_view_of_process_one_refuses_ahead_of_the_directory_s_owner_and_mode() {
    use super::device::admitted_device_dir;
    use super::owner_tests::private as made;
    let scratch = super::commands_tests::private_scratch();
    let device = scratch.path().join("device");
    made(&device);
    std::fs::set_permissions(&device, std::fs::Permissions::from_mode(0o755)).unwrap();
    let apart = |path: &Path| match path == Path::new("/proc/1/ns/mnt") {
        true => Ok((4, 9, 3)),
        false => Ok((7, 11, 1)),
    };
    let admitted = admitted_device_dir(&device, own_uid(), &apart).map(|(dir, _)| dir);
    assert_eq!(admitted, refusal("mount view"));
    let same = |_: &Path| Ok((7, 11, 1));
    let admitted = admitted_device_dir(&device, own_uid(), &same).map(|(dir, _)| dir);
    let reason = format!("owner {} mode 755", own_uid());
    assert_eq!(admitted, refusal(&reason));
}

/// `Spdk::device_dir` checks `/var/lib/kestrike-cell` with `admitted_device_dir`, UID 0 and `device::viewed`. The rig returns `/var/lib/kestrike-cell` when `/proc/1/ns/mnt` and `/proc/thread-self/ns/mnt` have matching link text, `mount view` when their text differs, and `host view <kind>` when reading `/proc/1/ns/mnt` fails.
#[test]
fn the_bound_rig_holds_var_lib_kestrike_cell_to_root_s_rule_and_admits_it_where_the_real_reader_sees_process_one_s_views()
 {
    let fixed = Path::new("/var/lib/kestrike-cell");
    assert_eq!(Path::new(super::device::DEVICE_DIR), fixed);
    let held = super::binding::private_state_dir(fixed.parent().unwrap(), 0);
    assert_eq!(held, Ok(()), "premise: /var/lib passes root's rule");

    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
    let admitted = rig.device_dir().map(|(dir, _)| dir);
    let namespace = std::fs::read_link("/proc/thread-self/ns/mnt").unwrap();
    match std::fs::read_link("/proc/1/ns/mnt") {
        Ok(host) if host == namespace => assert_eq!(admitted, Ok(fixed)),
        Ok(_) => assert_eq!(admitted, refusal("mount view")),
        Err(error) => {
            let reason = format!("host view {:?}", error.kind());
            assert_eq!(admitted, refusal(&reason));
        }
    }
    let wired = "admitted_device_dir(Path::new(DEVICE_DIR), 0, &viewed)";
    assert_eq!(include_str!("device.rs").matches(wired).count(), 1);
}

#[test]
fn each_rig_closes_the_volume_in_the_arm_that_latches_a_read_step_failure_ahead_of_its_poll() {
    let latch = "Some(format!(\"{failure:?}\"));\n            let _ = volume.close();\n        }\n";
    let rigs = [
        (
            include_str!("device.rs"),
            "        let _ = volume.poll_storage(now_us, out);\n",
        ),
        (
            include_str!("sim.rs"),
            "        let control = self.control.as_ref().expect(\"an attached disk\");\n",
        ),
    ];
    for (source, poll) in rigs {
        let arm = format!("{latch}{poll}");
        assert_eq!(source.matches(&arm).count(), 1, "{poll}");
        assert_eq!(source.matches("volume.close()").count(), 1, "{poll}");
    }
}

#[test]
fn the_measure_rig_and_the_fixture_owner_s_rig_attach_under_the_fixture_pair() {
    fn body<'s>(source: &'s str, from: &str, end: &str) -> Vec<&'s str> {
        let text = &source[source.find(from).unwrap()..];
        crate::oracle::guard_tests::tokens(&text[..text.find(end).unwrap()])
    }
    let own = crate::storage::gate_fixture::own();
    assert_eq!(own.exhid.bytes(), [1; 16]);
    assert_eq!(own.key.encode(), (1 << 32) | 1);
    let device = include_str!("device.rs");
    let commands = include_str!("commands.rs");
    let over = body(
        device,
        "\n    fn over<C: FnMut() -> Option<u64>>(",
        "\n    }\n",
    );
    let tenure = body(commands, "\nfn tenure(", "\n}\n");
    let header =
        "\n    fn start(&mut self, pair: Pair) -> Result<Capped<SpdkDisk<'l>>, Refused> {\n";
    assert_eq!(device.matches(header).count(), 1);
    let opened = device.find(header).unwrap() + header.len() - 1;
    let start = body(&device[opened..], "\n", "\n    }\n");
    let forward = "self.start_by((pair,Medium::Canary),ArenaRegistration::register,attach)";
    assert_eq!(start.concat(), forward, "{start:?}");
    let started = body(device, "\n    pub(super) fn start_by(", "\n    }\n");
    let admitted = body(device, "\n    pub(super) fn admitted(", "\n    }\n").concat();
    let tried = body(device, "\n    fn try_attach_under<'s>(", "\n    }\n").concat();
    let under = body(device, "\n    pub(super) fn start_under(", "\n    }\n").concat();
    let driven = body(device, "\n    fn driver(&mut self)", "\n    }\n").concat();
    let gate = body(
        device,
        "\n    pub(crate) fn start_gated(&mut self)",
        "\n    }\n",
    )
    .concat();
    let forwarded = "{self.start_by((self.pair,Medium::Gate),ArenaRegistration::register,attach,)";
    assert!(gate.ends_with(forwarded), "{gate}");
    for (rig, indent) in [(device, "        "), (commands, "    ")] {
        let opened = format!("\n{indent}let mut rig = Spdk {{\n");
        let literal = &rig[rig.find(&opened).unwrap()..];
        let literal = body(literal, "\n", &format!("\n{indent}}};\n")).concat();
        assert_eq!(literal.matches(",pair:").count(), 1, "{literal}");
        let field = ",pair:crate::storage::gate_fixture::own(),";
        assert_eq!(literal.matches(field).count(), 1, "{literal}");
    }
    let attach = "letattached=attach_or_hold(&mutregistration,|registration|{bind(&self.host,self.lock,registration,config,pair,limits)});";
    assert_eq!(started.concat().matches(attach).count(), 1, "{started:?}");
    let asked = "letconfig=asked(self.depth,self.lock);";
    assert_eq!(started.concat().matches(asked).count(), 1, "{started:?}");
    assert!(!started.contains(&"gate_fixture"), "{started:?}");
    for body in [&start, &started] {
        assert_eq!(body.concat().matches("self.pair").count(), 0, "{body:?}");
    }
    let compared = "letpair=self.pair;ifsuper::binding::authority_pair(authority)!=Some(pair){\
                    returnErr(Refused::new(\"\"));}Ok(pair)";
    assert_eq!(admitted.matches(compared).count(), 1, "{admitted}");
    assert_eq!(admitted.matches("pair").count(), 5, "{admitted}");
    let handed = "letdisk=self.start_under(&authority,ArenaRegistration::register,attach)?;";
    assert_eq!(tried.matches(handed).count(), 1, "{tried}");
    let first = tried.split_once('{').map(|(_, statements)| statements);
    assert!(
        first.is_some_and(|statements| statements.starts_with(handed)),
        "{tried}"
    );
    assert_eq!(tried.matches("pair").count(), 0, "{tried}");
    let admitting =
        "{letpair=self.admitted(authority)?;self.start_by((pair,Medium::Gate),register,bind)";
    let gated = concat!(
        ".and_then(|()|{ifmedium==Medium::Gate{returnOk(());}",
        "letcanary=(self.arena.acquire(PoolKind::ReadResponse))",
    );
    let read = started.concat();
    assert_eq!(read.matches(gated).count(), 1, "{read}");
    assert_eq!(read.matches("disk.canary(").count(), 1, "{read}");
    assert_eq!(read.matches("submit_").count(), 0, "{read}");
    assert!(under.ends_with(admitting), "{under}");
    assert_eq!(under.matches("pair").count(), 2, "{under}");
    assert!(driven.ends_with("{self.start(self.pair)"), "{driven}");
    let starts = crate::oracle::guard_tests::tokens(device).concat();
    assert_eq!(starts.matches(".start(").count(), 1, "{starts}");
    assert_eq!(starts.matches(".start_by(").count(), 4, "{starts}");
    assert_eq!(starts.matches(".start_under(").count(), 1, "{starts}");
    assert_eq!(starts.matches(".admitted(").count(), 1, "{starts}");
    for named in [&over, &tenure, &start] {
        let pairs = named.iter().filter(|token| **token == "pair").count();
        assert_eq!(pairs, 1, "{named:?}");
    }
    let drawn = body(device, "\nfn authorities_of(", "\n}\n").concat();
    let arms =
        "letdraw=matchbounded{true=>super::binding::draw_bounded,false=>super::binding::draw,};";
    assert_eq!(drawn.matches(arms).count(), 1, "{drawn}");
    let draw = "letpair=crate::storage::gate_fixture::own();\
                catch_unwind(AssertUnwindSafe(||draw(&mutlock.0,pair)))";
    assert_eq!(drawn.matches(draw).count(), 1, "{drawn}");
    assert_eq!(drawn.matches("pair").count(), 2, "{drawn}");
    let unbounded = body(device, "\npub(crate) fn authorities(", "\n}\n").concat();
    assert!(
        unbounded.ends_with("{authorities_of(lock,count,false)"),
        "{unbounded}"
    );
}

#[test]
fn the_bound_rig_plans_under_the_budget_its_bench_holds() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
    let depth = plan.shape.values().table_depth;
    let planned = |rig: &Spdk<'_, '_>| (rig.planner().table_depth, rig.planner().budget);
    assert_eq!(planned(&rig), (depth, ENGINE_BUDGET));
    let wider = Spdk {
        budget: 1 << 30,
        ..rig
    };
    assert_eq!(planned(&wider), (depth, 1 << 30));
    drop(wider);
    let mut bench = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: String::new(),
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: plan.shape.bytes,
        depth,
        tick: plan.shape.tick(),
        bounded: plan.shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    assert_eq!(bench.under(1 << 30).budget, 1 << 30);
    assert_eq!(bench.budget, 1 << 30);
}

fn registration_refused(retained: bool) -> crate::native::RegistrationError {
    crate::native::RegistrationError {
        step: crate::native::RegistrationStep::SpdkRegister,
        code: Some(libc::ENOMEM),
        page: None,
        retained,
    }
}

pub(crate) fn rig_under<'a, 'l>(
    lock: &'l OwnerLock,
    env: &'a crate::native::Environment,
    arena: &'a BufferArena<TestPlatform>,
    plan: &Plan,
    pair: Pair,
    authorities: VecDeque<Result<super::device::Queued, Refused>>,
) -> Spdk<'a, 'l> {
    Spdk {
        lock,
        host: Host::system(),
        env,
        arena,
        registration: None,
        authorities,
        pair,
        records: None,
        failed: None,
        closed: 0,
        serial: String::new(),
        run: super::sim::RUN.to_owned(),
        cycle: super::sim::CYCLE,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        tick: plan.shape.tick(),
        bounded: plan.shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: None,
    }
}

#[test]
fn a_rig_whose_pair_differs_from_its_authority_s_is_refused_with_no_driver_made_and_one_whose_pair_equals_it_reaches_the_registration()
 {
    #[derive(Debug)]
    enum Made {
        Drawn,
        Under(Pair),
        Tokenless,
    }
    let (plan, scratch) = (plan(), BuildScratch::new());
    let (mut lock, _) = stored(&scratch);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let storage = plan.shape.storage(false).unwrap();
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let pair_of = |exhid: Pair, key: Pair| Pair {
        exhid: exhid.exhid,
        key: key.key,
    };
    let rows = [
        (foreign, Made::Drawn, Some(own)),
        (own, Made::Drawn, Some(own)),
        (own, Made::Under(foreign), Some(foreign)),
        (foreign, Made::Under(foreign), Some(foreign)),
        (pair_of(foreign, own), Made::Drawn, Some(own)),
        (pair_of(own, foreign), Made::Drawn, Some(own)),
        (own, Made::Tokenless, None),
    ];
    for (pair, made, carried) in rows {
        let authorities = match made {
            Made::Drawn => authorities(&mut lock, 1),
            Made::Under(_) | Made::Tokenless => VecDeque::new(),
        };
        let mut rig = rig_under(&lock, &env, &arena, &plan, pair, authorities);
        let authority = match made {
            Made::Under(under) => {
                let session = crate::storage::recovery::session_at(3, 0);
                ServingAuthority::fixture_pair_under(limits().unwrap(), session, under)
            }
            Made::Drawn => rig.authority().unwrap(),
            Made::Tokenless => ServingAuthority::fixture_standby(),
        };
        let carried = if head { carried } else { Some(own) };
        assert_eq!(super::binding::authority_pair(&authority), carried);
        let (expected, calls) = if carried == Some(pair) {
            ("registration", 1)
        } else {
            ("pair", 0)
        };
        let registers = Cell::new(0);
        let refused = rig.start_under(
            &authority,
            |_, _, _| {
                registers.set(registers.get() + 1);
                Err(registration_refused(false))
            },
            |_, _, _, _, _, _| panic!("the bind step runs behind a refused registration"),
        );
        assert_eq!(registers.get(), calls, "{pair:?} {made:?}");
        let refused = refused.err().map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some(expected), "{pair:?} {made:?}");
        let attached = rig.try_attach(&storage, authority).err();
        let attached = attached.map(|refused| refused.code);
        assert_eq!(attached.as_deref(), Some(expected), "{pair:?} {made:?}");
        let driverless = rig.registration.is_none() && rig.io.is_none() && !rig.unstopped;
        assert!(
            driverless && rig.started.is_empty(),
            "a driver stands behind {expected}, the only place of a Register or an Acquire"
        );
    }
}

/// The device rig's `authority` passes the draw's marker check ahead of each take. Sessions queued ahead of a removal that ended behind its marker are refused as `store`, with the rig's records, its count of closed reads and every entry of the state directory as they stood. Behind the finished removal the rig takes the first session of a new store and resets the count.
#[test]
fn the_device_rig_takes_no_queued_session_of_a_store_whose_removal_ended_behind_its_marker() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let queued = authorities(&mut lock, 2);
    assert!(
        queued.iter().all(Result::is_ok),
        "premise: the draw ahead of the removal gives its sessions"
    );
    let cut = Cut::new("soak-store InputOutputError");
    assert_eq!(cut_removal(dir, SYNC_BEHIND_MARKER), Err(cut));
    assert_eq!(leftovers(dir), ["soak-store", RETIRING]);
    let stands = entries(dir);

    let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
    rig.closed = 3;
    for _ in 0..2 {
        assert_eq!(rig.authority().err(), Some(Refused::new("store")));
        assert!(rig.records.is_none() && rig.closed == 3);
    }
    assert!(rig.authorities.is_empty());
    drop(rig);
    assert_eq!(entries(dir), stands, "a refused take wrote the directory");

    assert_eq!(remove_store(dir), Ok(()));
    let queued = authorities(&mut lock, 1);
    let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
    rig.closed = 3;
    let taken = VecDeque::from([rig.authority()]);
    assert_eq!(numbers(&taken), [earlier[0]]);
    assert_eq!(rig.closed, 0);
    assert_eq!(leftovers(dir), ["soak-store"]);
}

/// Once removal renames `soak-store` to staging, `rig.authority()` returns `Err(Refused::new("store"))` for each session queued before the rename. `left` lists the directory entries after the cut; `behind` lists them after both refusals.
#[test]
fn the_device_rig_takes_no_queued_session_of_a_store_that_left_the_live_name() {
    let rows: [(usize, &[&str], &[&str]); 4] = [
        (
            SYNC_BEHIND_STAGING,
            &["soak-store.removed", RETIRING],
            &["soak-store.removed", RETIRING],
        ),
        (SYNC_BEHIND_REMOVAL, &[RETIRING], &[]),
        (MARKER_UNLINK, &[RETIRING], &[]),
        (SYNC_BEHIND_UNLINK, &[], &[]),
    ];
    for (place, left, behind) in rows {
        let (plan, scratch) = (plan(), BuildScratch::new());
        let dir = scratch.path();
        let (mut lock, earlier) = stored(&scratch);
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = crate::native::Environment::detached();
        let own = crate::storage::gate_fixture::own();
        let queued = authorities(&mut lock, 2);
        assert!(
            queued.iter().all(Result::is_ok),
            "premise: the draw ahead of the removal gives its sessions: {place}"
        );
        let cut = Cut::new("soak-store InputOutputError");
        assert_eq!(cut_removal(dir, place), Err(cut), "{place}");
        assert_eq!(leftovers(dir), left, "{place}");

        let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
        rig.closed = 3;
        for _ in 0..2 {
            let taken = rig.authority().map(|authority| authority.session().get());
            assert_eq!(taken, Err(Refused::new("store")), "{place}");
            assert!(rig.records.is_none() && rig.closed == 3, "{place}");
        }
        assert!(rig.authorities.is_empty());
        drop(rig);
        assert_eq!(leftovers(dir), behind, "{place}");

        assert_eq!(remove_store(dir), Ok(()), "{place}");
        let queued = authorities(&mut lock, 1);
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
        let taken = VecDeque::from([rig.authority()]);
        assert_eq!(numbers(&taken), [earlier[0]], "{place}");
        assert_eq!(leftovers(dir), ["soak-store"], "{place}");
    }
}

#[test]
fn a_later_draw_under_the_lock_ends_the_sessions_an_earlier_draw_queued() {
    for cut in [true, false] {
        let (plan, scratch) = (plan(), BuildScratch::new());
        let dir = scratch.path();
        let (mut lock, earlier) = stored(&scratch);
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = crate::native::Environment::detached();
        let own = crate::storage::gate_fixture::own();
        let queued = authorities(&mut lock, 2);
        assert!(
            queued.iter().all(Result::is_ok),
            "premise: the earlier draw gives its sessions: {cut}"
        );
        if cut {
            let failed = Cut::new("soak-store InputOutputError");
            assert_eq!(cut_removal(dir, SYNC_BEHIND_STAGING), Err(failed));
        }
        let later = numbers(&taken_authorities(&mut lock, 1));
        let standing = if cut {
            assert_eq!(later, [earlier[0]], "the later draw made a store");
            vec!["soak-store", "soak-store.removed", RETIRING]
        } else {
            assert!(later[0] > earlier[2], "{later:?} behind {earlier:?}");
            vec!["soak-store"]
        };
        assert_eq!(leftovers(dir), standing, "{cut}");

        let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
        for _ in 0..2 {
            let taken = rig.authority().map(|authority| authority.session().get());
            assert_eq!(taken, Err(Refused::new("store")), "{cut}");
        }
        assert!(rig.authorities.is_empty());
        drop(rig);
        assert_eq!(leftovers(dir), standing, "{cut}");

        let queued = authorities(&mut lock, 1);
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, queued);
        let taken = numbers(&VecDeque::from([rig.authority()]));
        assert!(taken[0] > later[0], "{cut}: {taken:?} behind {later:?}");
    }
}

#[test]
fn a_draw_whose_opener_fails_a_directory_sync_is_cut_and_leaves_the_store_in_place() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let standing = identity_of(&dir.join("soak-store"));
    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let mut calls = 0;
    let draw = || {
        calls += 1;
        authorities(&mut lock, 2)
    };
    let behind = || drawn_behind_zero(dir, draw);
    let (drawn, reached) = scripted(vec![sync], Box::new(|_| {}), behind);
    let faulted = (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)));
    assert!(
        reached.contains(&faulted),
        "premise: the opener's sync took the fault: {reached:?}"
    );
    assert_eq!(drawn.err(), Some(Cut::new(UNANSWERED)));
    assert_eq!(calls, 1, "a draw followed the cut");
    assert_eq!(identity_of(&dir.join("soak-store")), standing);
    assert_eq!(leftovers(dir), ["soak-store"]);
    let next = numbers(&taken_authorities(&mut lock, 1));
    assert!(next[0] > earlier[2], "{next:?} behind {earlier:?}");
}

#[test]
fn a_draw_whose_watermark_reload_fails_a_directory_sync_is_cut_and_leaves_the_store_in_place() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let standing = identity_of(&dir.join("soak-store"));
    let sync = RecordStep::DirectorySync;
    let script = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let mut calls = 0;
    let draw = || {
        calls += 1;
        authorities(&mut lock, 2)
    };
    let behind = || drawn_behind_zero(dir, draw);
    let (drawn, reached) = scripted(script, Box::new(|_| {}), behind);
    let syncs: Vec<_> = reached.iter().filter(|(step, _)| *step == sync).collect();
    assert_eq!(
        syncs[..2],
        [
            &(sync, Some(Scripted::Pass)),
            &(sync, Some(Scripted::Errno(libc::EIO)))
        ],
        "premise: the opener's second directory sync took the fault: {reached:?}"
    );
    assert_eq!(drawn.err(), Some(Cut::new(UNANSWERED)));
    assert_eq!(calls, 1, "a draw followed the cut");
    assert_eq!(identity_of(&dir.join("soak-store")), standing);
    assert_eq!(leftovers(dir), ["soak-store"]);
    let next = numbers(&taken_authorities(&mut lock, 1));
    assert!(next[0] > earlier[2], "{next:?} behind {earlier:?}");
}

#[test]
fn a_draw_whose_read_of_the_marker_fails_is_cut_and_leaves_the_store_in_place() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let (mut lock, earlier) = stored(&scratch);
    let standing = identity_of(&dir.join("soak-store"));
    let marker = dir.join(RETIRING);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&marker)
        .unwrap();
    let mut calls = 0;
    let draw = || {
        calls += 1;
        let drawn = authorities(&mut lock, 2);
        if calls == 1 {
            std::fs::remove_dir(&marker).unwrap();
        }
        drawn
    };
    let drawn = drawn_behind_zero(dir, draw);
    assert_eq!(drawn.err(), Some(Cut::new("soak-store InvalidData")));
    assert_eq!(calls, 1, "a draw followed the cut");
    assert_eq!(identity_of(&dir.join("soak-store")), standing);
    assert_eq!(leftovers(dir), ["soak-store"]);
    let next = numbers(&taken_authorities(&mut lock, 1));
    assert!(next[0] > earlier[2], "{next:?} behind {earlier:?}");
}

const RECORD_DAMAGES: [(&str, Damage); 5] = [
    ("a shard record that holds no item", |dir| {
        std::fs::write(dir.join("soak-store/shard-1"), b"no record\n").unwrap();
    }),
    ("a shard record gone beside its mark", |dir| {
        std::fs::remove_file(dir.join("soak-store/shard-1")).unwrap();
    }),
    ("a watermark that does not decode", |dir| {
        std::fs::write(dir.join("soak-store/watermark"), b"no watermark\n").unwrap();
    }),
    ("a lost watermark log", |dir| {
        std::fs::remove_file(dir.join("soak-store/watermark")).unwrap();
    }),
    (
        "no shard record and a watermark that does not decode",
        |dir| {
            std::fs::remove_file(dir.join("soak-store/shard-1")).unwrap();
            std::fs::write(dir.join("soak-store/watermark"), b"no watermark\n").unwrap();
        },
    ),
];

fn reasons(drawn: &VecDeque<Result<super::device::Queued, Refused>>) -> Vec<Option<String>> {
    let reason = |drawn: &Result<super::device::Queued, Refused>| match drawn {
        Ok(_) => Some("drawn".to_owned()),
        Err(refused) => refused.reason.clone(),
    };
    drawn.iter().map(reason).collect()
}

#[test]
fn a_draw_carries_the_records_reason_for_the_opener_s_typed_refusal_and_none_for_its_i_o_fault() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let of_records = Some(RECORDS_REFUSED.to_owned());
    for (row, damage) in RECORD_DAMAGES {
        let scratch = BuildScratch::new();
        let (mut lock, _) = stored(&scratch);
        damage(scratch.path());
        let drawn = authorities(&mut lock, 2);
        assert_eq!(
            reasons(&drawn),
            [of_records.clone(), of_records.clone()],
            "{row}"
        );
    }
    let sync = RecordStep::DirectorySync;
    for passed in 0..2 {
        let scratch = BuildScratch::new();
        let (mut lock, _) = stored(&scratch);
        let mut script = vec![(sync, Scripted::Pass); passed];
        script.push((sync, Scripted::Errno(libc::EIO)));
        let draw = || authorities(&mut lock, 1);
        let (drawn, reached) = scripted(script, Box::new(|_| {}), draw);
        let faulted = (sync, Some(Scripted::Errno(libc::EIO)));
        assert_eq!(reached.last(), Some(&faulted), "{passed}: {reached:?}");
        assert_eq!(reasons(&drawn), [None], "{passed}");
    }
}

#[test]
fn a_draw_s_panic_that_holds_the_opener_s_words_as_text_carries_no_reason_and_cuts_the_draw() {
    let texts = [
        "called `Result::unwrap()` on an `Err` value: \"soak watermark: invalid data\"",
        "soak store: invalid data",
        "soak store: shard 1 is absent while the watermark holds its mark; restore the soak store that last attached this volume, or bind a replacement volume into a new state directory",
        "soak store: shard 1 does not decode; if another format version wrote the record, run the binary that wrote it; otherwise bind a replacement volume into a new state directory",
        RECORDS_REFUSED,
    ];
    let plain = Refused::new("store");
    for text in texts {
        let owned: Box<dyn std::any::Any + Send> = Box::new(text.to_owned());
        let borrowed: Box<dyn std::any::Any + Send> = Box::new(text);
        for payload in [owned, borrowed] {
            let refused = refused_draw(payload.as_ref());
            assert_eq!(refused, plain, "{text}");
            let cut = super::owner::redrawn(
                || VecDeque::from([Err::<(), _>(refused.clone())]),
                || panic!("a store was removed behind the text {text}"),
            );
            assert_eq!(cut, Err(UNANSWERED.to_owned()), "{text}");
        }
    }
    let number: Box<dyn std::any::Any + Send> = Box::new(5_u8);
    assert_eq!(refused_draw(number.as_ref()), plain);
    let rule = "soak store: the state directory must be private: the opened directory differs";
    let rule: Box<dyn std::any::Any + Send> = Box::new(rule.to_owned());
    let state = Refused::store(super::owner::STATE_REFUSED);
    assert_eq!(refused_draw(rule.as_ref()), state);
}

#[test]
fn a_store_whose_records_give_no_session_is_removed_behind_its_draw_and_drawn_again() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    for (row, damage) in RECORD_DAMAGES {
        let scratch = BuildScratch::new();
        let dir = scratch.path();
        let (mut lock, earlier) = stored(&scratch);
        damage(dir);
        let mut calls = 0;
        let draw = || {
            calls += 1;
            authorities(&mut lock, 2)
        };
        let drawn = drawn_behind_zero(dir, draw).unwrap_or_else(|cut| panic!("{row}: {cut:?}"));
        assert_eq!(calls, 2, "{row}");
        let taken: VecDeque<_> = drawn
            .into_iter()
            .map(|drawn| drawn.map(|drawn| drawn.take(&lock).unwrap().authority))
            .collect();
        assert_eq!(numbers(&taken), &earlier[..2], "{row}");
        assert_eq!(leftovers(dir), ["soak-store"], "{row}");
    }
}

fn handoff<'a, 'l>(rig: &mut Spdk<'a, 'l>, accepted: Pair) -> (Option<Pair>, Option<String>) {
    let handed = Cell::new(None);
    let refused = rig.start_by(
        (accepted, super::device::Medium::Canary),
        |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
        |_, _, _, _, pair, reserved| {
            handed.set(Some((pair, reserved)));
            Err(crate::storage::SpdkAttachError::Config)
        },
    );
    let (pair, reserved) = handed.get().unzip();
    assert_eq!(reserved, limits().ok(), "the bind step's limits");
    (pair, refused.err().map(|refused| refused.code))
}

#[test]
fn an_admitted_authority_s_pair_and_the_device_limits_reach_the_bind_step_through_start_under() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let session = crate::storage::recovery::session_at(3, 0);
    let authority = ServingAuthority::fixture_pair_under(limits().unwrap(), session, own);
    let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
    let admitted = rig.admitted(&authority);
    assert_eq!(admitted, Ok(own));
    let (registers, handed) = (Cell::new(0), Cell::new(None));
    let refused = rig.start_under(
        &authority,
        |env, arena, _| {
            registers.set(registers.get() + 1);
            Ok(crate::native::registration_tests::registered(env, arena))
        },
        |_, _, _, _, pair, reserved| {
            handed.set(Some((pair, reserved)));
            Err(crate::storage::SpdkAttachError::Config)
        },
    );
    assert_eq!(registers.get(), 1);
    let (pair, reserved) = handed.get().unzip();
    assert_eq!(
        pair.ok_or(Refused::new("pair")),
        admitted,
        "the bind step's pair, against the pair the admission returns"
    );
    assert_eq!(reserved, limits().ok(), "the bind step's limits");
    let refused = refused.err().map(|refused| refused.code);
    assert_eq!(refused.as_deref(), Some("Config"));
    assert!(rig.registration.is_none() && rig.io.is_none() && !rig.unstopped);
    assert!(rig.started.is_empty());
    drop(rig);
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn the_bind_step_is_asked_the_queue_pairs_of_the_recorded_entry_s_kind_and_one_with_no_entry() {
    let sample = Record::sample();
    let of_kind = [
        ("nvme", sample.of_another_kind(), 2),
        ("ebs", Some(sample.clone()), 1),
        ("hdd", sample.of_one_host(), 1),
    ];
    // The first row with no entry runs at a table of 8, under the config's floor of 10, and is handed that floor. Every other row runs at 12, above it, the second row with no entry among them: a depth of 12 there is the table's own, which a bind step asked the config as it stands would not be handed.
    let mut rows = vec![
        ("no entry", None, 1, (8, 10)),
        ("no entry above the floor", None, 1, (12, 12)),
    ];
    for (kind, record, pairs) in of_kind {
        rows.extend(record.map(|record| (kind, Some(record), pairs, (12, 12))));
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    if head_form {
        assert_eq!(rows.len(), 5, "the head form writes a record of each kind");
    }
    for (kind, record, pairs, (table, depth)) in rows {
        let (plan, scratch) = (plan(), BuildScratch::new());
        if let Some(record) = &record {
            record.write(&scratch.anchored());
        }
        let lock = OwnerLock::acquire(&scratch.anchored().join(".")).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = crate::native::Environment::detached();
        let own = crate::storage::gate_fixture::own();
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
        rig.depth = table;
        let (handed, stated) = (Cell::new(None), Cell::new(None::<u32>));
        let refused = rig.start_by(
            (own, super::device::Medium::Gate),
            |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
            |_, _, _, config, _, _| {
                handed.set(Some(config.queue_depth));
                super::binding::head_form! {
                    stated.set(Some(config.queue_pairs));
                }
                Err(crate::storage::SpdkAttachError::Config)
            },
        );
        let refused = refused.err().map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some("Config"), "{kind}");
        assert_eq!(
            handed.get(),
            Some(depth),
            "{kind}: the depth the bind step is asked"
        );
        assert_eq!(
            stated.get(),
            head_form.then_some(pairs),
            "{kind}: the pairs the bind step is asked"
        );
        drop(rig);
        let released = arena.release().map_err(|blocked| blocked.registrations);
        assert!(released.is_ok(), "{kind}: {released:?}");
    }
}

#[test]
fn a_volume_attach_states_its_queue_grant_and_is_short_under_the_pairs_its_row_asks() {
    use serde_json::json;
    let unstated_short = Cell::new(false);
    super::binding::head_form! {
        use crate::storage::QueueGrant;
        let grant = |pairs| QueueGrant {
            entries: 128,
            commands: 96,
            pairs,
            part: 131_072,
        };
        let rows = [
            (2, 2, false),
            (2, 1, true),
            (2, 3, false),
            (1, 1, false),
            (1, 2, false),
        ];
        for (requested, pairs, short) in rows {
            let stated = json!({
                "table_depth": 8,
                "queue": {"pairs_requested": requested, "pairs": pairs, "entries": 128, "commands": 96},
            });
            let read = queued(json!({"table_depth": 8}), Some((requested, grant(pairs))));
            assert_eq!(read, (stated, short), "{pairs} pairs of {requested}");
        }
        unstated_short.set(true);
    }
    let unstated = (
        json!({"table_depth": 8, "queue": null}),
        unstated_short.get(),
    );
    assert_eq!(queued(json!({"table_depth": 8}), None), unstated);
    // The fixture's facts state no grant, and neither form answers one for them. The start form answers none for all facts, and no value of its grant can be made.
    let facts = crate::storage::volume_fixture::facts_for(1 << 22, 16_384);
    assert!(granted(Some(&facts)).is_none(), "facts that state no grant");
    super::binding::head_form! {
        let mut facts = facts;
        facts.identify.grant(grant(1));
        let of_ebs = Some((1, grant(1)));
        assert_eq!(granted(Some(&facts)), of_ebs, "the fixture's kind is ebs");
    }
    assert!(granted(None).is_none());
    assert_eq!(QUEUE_SHORT, "queue-pairs");
}

/// A start under the no-IOMMU allowance reaches its environment only where the host shows that its kernel moves no huge page by itself, in both forms of the binding file. Each row is one state of a host rooted in a scratch directory and reached through that directory's held descriptor. Its expectation is the kernel's meaning of the two files: a contiguous area stands where `CmaTotal` reads above 0, soft offlining is on where `vm.enable_soft_offline` reads 1 or is absent beside `vm.memory_failure_recovery`, and a file or a value that does not read shows no closed road. A refusing row calls the environment's start zero times, in words that open `registration: Frames:` and name its roads alone; a safe row calls it once. A form that refuses no host fails each refusing row. The start form leaves the roads unread under a guest IOMMU alone, and such a start hands no allowance to a registration; the head form's admission rules as the crate does. Ten rows of the case's array the two forms answer apart, and such a row states that the crate's rule does not admit its posture: the head form refuses it in words that open `registration: Mode:` and calls the start zero times. With no guest IOMMU the start form reads the roads whatever VFIO's mode reads, off, absent or unread, since the start commit's registration reads the posture again and holds no check of the roads; under a guest IOMMU it leaves the roads unread and calls the start once. Under a clear allowance the start form reads and refuses nothing, and the head form refuses a posture that the rule does not admit. Both forms refuse a link at a file's name, and a link at the name of `vm` that leads to a directory of another mount; one that leads to a directory of the host's own mount the start form refuses and the head form's reader follows. A row whose setup cannot remove an entry fails ahead of its start.
#[test]
fn a_start_with_no_iommu_reaches_its_environment_only_where_no_road_moves_a_huge_page() {
    use std::io::ErrorKind::NotFound;
    use std::os::unix::fs::symlink;
    const AREA: &str = "CmaTotal";
    const SWITCH: &str = "vm.enable_soft_offline";
    /// What stands at a file's name: nothing, a regular file of a text, or a link to a regular file of that text.
    #[derive(Clone, Copy)]
    enum Stood<'t> {
        Absent,
        Text(&'t str),
        Link(&'t str),
    }
    /// The IOMMU class: absent, a directory of one unit, or a regular file, which neither form lists.
    #[derive(Clone, Copy)]
    enum Class {
        Absent,
        Unit,
        Unread,
    }
    /// One state of the host: the files of the two roads, the two inputs of the posture, the roads the refusal names, and whether the crate's rule admits the posture under the allowance, which is no guest IOMMU with VFIO's mode on, or a guest IOMMU with that mode off.
    #[derive(Clone, Copy)]
    struct Row<'r> {
        stood: &'r str,
        meminfo: Stood<'r>,
        switch: Stood<'r>,
        recovery: Stood<'r>,
        class: Class,
        mode: Stood<'r>,
        roads: &'r [&'r str],
        admitted: bool,
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let scratch = Scratch::new();
    let mappings = Record::sample();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.anchored().join("now"), instance, boot);
    host.mounts("/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    let (held, _) = mappings.standing(Check::Current).unwrap();
    // The head form's `pooled` claims the recorded function ahead of its checks, so the host shows that function with the record's PCI pair.
    super::binding::head_form! {
        let function = host.0.pci(held.bdf());
        std::fs::create_dir_all(&function).unwrap();
        std::fs::write(function.join("vendor"), "0x1d0f\n").unwrap();
        std::fs::write(function.join("device"), "0x8061\n").unwrap();
    }
    let aside = scratch.anchored().join("aside");
    std::fs::create_dir(&aside).unwrap();
    let module = host.sys().join("module");
    let parameters = module.join("vfio/parameters");
    std::fs::create_dir_all(&parameters).unwrap();
    let mode = parameters.join("enable_unsafe_noiommu_mode");
    let (meminfo, vm) = (host.proc().join("meminfo"), host.proc().join("sys/vm"));
    let (switch, recovery) = (
        vm.join("enable_soft_offline"),
        vm.join("memory_failure_recovery"),
    );
    let iommu = host.sys().join("class/iommu");
    let text =
        |areas: &str| format!("MemTotal:       259244576 kB\n{areas}Hugepagesize:       2048 kB\n");
    let unlisted = text("");
    let none = text("CmaTotal:              0 kB\nCmaFree:               0 kB\n");
    let area = text("CmaTotal:          65536 kB\nCmaFree:               0 kB\n");
    // 18014398509481984 is 2^54: that many kibibytes are 2^64 bytes, one past a `u64`.
    let vast = "MemTotal:       259244576 kB\nHugepagesize: 18014398509481984 kB\n";
    let open = Row {
        stood: "both roads open",
        meminfo: Stood::Text(&area),
        switch: Stood::Text("1\n"),
        recovery: Stood::Text("1\n"),
        class: Class::Absent,
        mode: Stood::Text("Y\n"),
        roads: &[AREA, SWITCH],
        admitted: true,
    };
    let closed = Row {
        stood: "both roads closed",
        meminfo: Stood::Text(&none),
        switch: Stood::Text("0\n"),
        roads: &[],
        ..open
    };
    let rows = [
        closed,
        Row {
            stood: "no line of the areas and neither switch file",
            meminfo: Stood::Text(&unlisted),
            switch: Stood::Absent,
            recovery: Stood::Absent,
            ..closed
        },
        Row {
            stood: "a contiguous area",
            meminfo: Stood::Text(&area),
            roads: &[AREA],
            ..closed
        },
        Row {
            stood: "soft offlining on",
            switch: Stood::Text("1\n"),
            roads: &[SWITCH],
            ..closed
        },
        open,
        Row {
            stood: "meminfo absent",
            meminfo: Stood::Absent,
            roads: &[AREA],
            ..closed
        },
        Row {
            stood: "a switch that reads neither 0 nor 1",
            switch: Stood::Text("2\n"),
            roads: &[SWITCH],
            ..closed
        },
        Row {
            stood: "no switch beside the handling of memory failures",
            switch: Stood::Absent,
            roads: &[SWITCH],
            ..closed
        },
        // A guest IOMMU beside VFIO's mode on: the rule admits a guest IOMMU with that mode off alone.
        Row {
            stood: "both roads open under a guest IOMMU",
            class: Class::Unit,
            roads: &[],
            admitted: false,
            ..open
        },
        // No guest IOMMU and VFIO's mode off: the rule admits no guest IOMMU with that mode on alone. The start form reads the roads there all the same, since the start commit's registration reads the mode again.
        Row {
            stood: "both roads open with VFIO's mode off",
            mode: Stood::Text("N\n"),
            admitted: false,
            ..open
        },
        // An absent parameter is the mode off, so the posture is the row's above.
        Row {
            stood: "both roads open with no parameter of VFIO's mode",
            mode: Stood::Absent,
            admitted: false,
            ..open
        },
        // With both roads closed the start form starts under a mode that reads off: the start commit's registration then refuses the posture at its own mode step.
        Row {
            stood: "both roads closed with VFIO's mode off",
            mode: Stood::Text("N\n"),
            admitted: false,
            ..closed
        },
        // The mode gives no reading, and the rule admits no posture whose mode did not read.
        Row {
            stood: "VFIO's parameter gives no byte, both roads open",
            mode: Stood::Text(""),
            admitted: false,
            ..open
        },
        Row {
            stood: "VFIO's parameter gives no byte, both roads closed",
            mode: Stood::Text(""),
            admitted: false,
            ..closed
        },
        // The class gives no reading, and the rule admits nothing under a class that did not read.
        Row {
            stood: "the IOMMU class does not read, both roads open",
            class: Class::Unread,
            admitted: false,
            ..open
        },
        Row {
            stood: "the IOMMU class does not read, both roads closed",
            class: Class::Unread,
            admitted: false,
            ..closed
        },
        // Neither input reads, so the two rows above each rule the posture out.
        Row {
            stood: "neither input of the posture reads, both roads open",
            class: Class::Unread,
            mode: Stood::Text(""),
            admitted: false,
            ..open
        },
        Row {
            stood: "neither input of the posture reads, both roads closed",
            class: Class::Unread,
            mode: Stood::Text(""),
            admitted: false,
            ..closed
        },
        Row {
            stood: "a page size whose bytes pass a u64 and no line of the areas",
            meminfo: Stood::Text(vast),
            roads: &[AREA],
            ..closed
        },
        Row {
            stood: "meminfo a link to a regular file that reads closed",
            meminfo: Stood::Link(&none),
            roads: &[AREA],
            ..closed
        },
        Row {
            stood: "the switch a link to a regular file that reads 0",
            switch: Stood::Link("0\n"),
            roads: &[SWITCH],
            ..closed
        },
    ];
    let calls = Cell::new(0u32);
    // One start, under the allowance or under a clear one: the refusal's words, where it is refused, and the calls of the environment's start.
    let begun = |allowed: bool| {
        let before = calls.get();
        let start = |nvme: &Recorded| {
            calls.set(calls.get() + 1);
            Ok(nvme.clone())
        };
        let began = freed(|| {
            pooled(&host, allowed, start)(&held)
                .map(drop)
                .map_err(|refused| refused.code)
        });
        (began.err(), calls.get() - before)
    };
    // A removal answers for success and for an absent entry alone, and the entry is then looked up once more.
    let removed = |path: &Path, removal: std::io::Result<()>| match removal {
        Err(error) if error.kind() != NotFound => Err(error),
        _ => match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Err(std::io::Error::other("the entry stands behind its removal")),
        },
    };
    let set = |path: &Path, stood: Stood<'_>| -> std::io::Result<()> {
        removed(path, std::fs::remove_file(path))?;
        match stood {
            Stood::Absent => Ok(()),
            Stood::Text(text) => std::fs::write(path, text),
            Stood::Link(text) => {
                let target = aside.join(path.file_name().expect("a file's name"));
                std::fs::write(&target, text)?;
                symlink(&target, path)
            }
        }
    };
    let classed = |class: Class| -> std::io::Result<()> {
        let unit = iommu.join("dmar0");
        match std::fs::symlink_metadata(&iommu) {
            Ok(entry) if entry.is_dir() => {
                removed(&unit, std::fs::remove_dir(&unit))?;
                removed(&iommu, std::fs::remove_dir(&iommu))?;
            }
            _ => removed(&iommu, std::fs::remove_file(&iommu))?,
        }
        match class {
            Class::Absent => Ok(()),
            Class::Unit => std::fs::create_dir_all(&unit),
            Class::Unread => std::fs::write(&iommu, ""),
        }
    };
    // A row's setup and, behind it alone, its start.
    let ran = |files: &[(&Path, Stood<'_>)], class: Class| {
        for &(path, stood) in files {
            set(path, stood)?;
        }
        classed(class)?;
        std::io::Result::Ok(begun(true))
    };
    // The head form refuses a posture that the crate's rule does not admit, ahead of the roads, in words that open `registration: Mode:`.
    let unadmitted = |(words, starts): (Option<String>, u32), stood: &str| {
        let words = words.unwrap_or_default();
        assert_eq!(starts, 0, "{stood}: {words}");
        assert!(words.starts_with("registration: Mode:"), "{stood}: {words}");
    };
    for row in rows {
        let stood = row.stood;
        let files = [
            (&*meminfo, row.meminfo),
            (&*switch, row.switch),
            (&*recovery, row.recovery),
            (&*mode, row.mode),
        ];
        let began = ran(&files, row.class);
        let (words, starts) = began.unwrap_or_else(|error| panic!("{stood}: its setup: {error}"));
        if head_form && !row.admitted {
            unadmitted((words, starts), stood);
            continue;
        }
        let roads = row.roads;
        if roads.is_empty() {
            assert_eq!((words, starts), (None, 1), "{stood}");
            continue;
        }
        let words = words.unwrap_or_default();
        assert_eq!(starts, 0, "{stood}: {words}");
        assert!(
            words.starts_with("registration: Frames:"),
            "{stood}: {words}"
        );
        for road in [AREA, SWITCH] {
            assert_eq!(
                words.contains(road),
                roads.contains(&road),
                "{stood}: {words}"
            );
        }
    }
    // A setup that is handed a directory as the file to remove reports the removal's error, and no start is made behind it.
    let before = calls.get();
    let refused = ran(&[(&*vm, Stood::Absent)], closed.class).map_err(|error| error.kind());
    assert!(
        matches!(refused, Err(kind) if kind != NotFound),
        "a directory handed as a file to remove: {refused:?}"
    );
    assert_eq!(calls.get(), before, "a setup that failed starts nothing");
    // With no `vfio` under `module` the kernel holds no such module and its mode is off: the start form reads the roads there too and refuses over the open ones, and the head form refuses the posture.
    let open_roads = [
        (&*meminfo, open.meminfo),
        (&*switch, open.switch),
        (&*recovery, open.recovery),
    ];
    // Both roads named and no start, in the start form's words.
    let both_named = |(words, starts): (Option<String>, u32), stood: &str| {
        let words = words.unwrap_or_default();
        assert_eq!(starts, 0, "{stood}: {words}");
        assert!(
            words.starts_with("registration: Frames:")
                && words.contains(AREA)
                && words.contains(SWITCH),
            "{stood}: {words}"
        );
    };
    set(&mode, Stood::Absent).unwrap();
    std::fs::remove_dir(&parameters).unwrap();
    std::fs::remove_dir(module.join("vfio")).unwrap();
    let began = ran(&open_roads, Class::Absent).unwrap();
    match head_form {
        true => unadmitted(began, "both roads open with no module of VFIO"),
        false => both_named(began, "both roads open with no module of VFIO"),
    }
    // `module` a link to the kernel's own directory of modules: the start form reads no entry below `module`, so what the name leads to decides nothing, and it reads the roads. The head form's answer there is the parameter of the kernel that the case runs on, and the row does not run it.
    std::fs::remove_dir(&module).unwrap();
    symlink("/sys/module", &module).unwrap();
    if !head_form {
        let began = ran(&open_roads, Class::Absent).unwrap();
        both_named(
            began,
            "both roads open with a link at the directory of the modules",
        );
    }
    std::fs::remove_file(&module).unwrap();
    std::fs::create_dir_all(&parameters).unwrap();
    // The rows of `vm` ask the check itself: through `pooled` the count of the pool refuses first, since it reads its own setting under `vm`. The host stands as the closed row left it, so a road named is the switch's alone. Neither switch file stands under `/sys/kernel`, a directory of another mount. Both forms refuse a link at the name of `vm` to that directory. The forms answer apart in the other two states. Where `vm` is a link to a directory of the host's own mount that holds the closed row's switch, the start form refuses, since it follows no link at a directory's name, and the head form's standing reader follows the link and reads the road closed, as a lookup that follows the link does. Where no `vm` stands, the start form holds `vm` itself and takes its absence for no reading, and the head form's standing rule ends both lookups at no entry and reads the road closed.
    let closed_files = [
        (&*meminfo, closed.meminfo),
        (&*switch, closed.switch),
        (&*recovery, closed.recovery),
        (&*mode, closed.mode),
    ];
    let began = ran(&closed_files, closed.class);
    assert_eq!(began.unwrap(), (None, 1), "both roads closed, once more");
    let kernel = Path::new("/sys/kernel");
    let neither = ["enable_soft_offline", "memory_failure_recovery"]
        .iter()
        .all(|name| !kernel.join(name).exists());
    assert!(
        kernel.is_dir() && neither,
        "premise: {kernel:?} holds neither switch file"
    );
    let kept = host.proc().join("sys/vm-kept");
    std::fs::rename(&vm, &kept).unwrap();
    let unread = "vm.enable_soft_offline gives no reading";
    // What stands at the name of `vm`, the link's target where it is one, and whether the head form refuses there.
    for (stood, target, head_refuses) in [
        ("no `vm` at all", None, false),
        (
            "`vm` a link to a directory of another mount",
            Some(kernel),
            true,
        ),
        (
            "`vm` a link to a directory of its own mount that holds a closed switch",
            Some(kept.as_path()),
            false,
        ),
    ] {
        if let Some(target) = target {
            let removed = std::fs::remove_file(&vm).map_err(|error| error.kind());
            assert!(
                matches!(removed, Ok(()) | Err(NotFound)),
                "{stood}: {removed:?}"
            );
            symlink(target, &vm).unwrap();
        }
        let words = super::binding::posture_refused(&host, true);
        if head_form && !head_refuses {
            assert_eq!(words, None, "{stood}");
            continue;
        }
        let words = words.unwrap_or_default();
        assert!(
            words.starts_with("registration: Frames:"),
            "{stood}: {words}"
        );
        assert!(
            words.contains(unread) && !words.contains(AREA),
            "{stood}: {words}"
        );
    }
    std::fs::remove_file(&vm).unwrap();
    std::fs::rename(&kept, &vm).unwrap();
    // Under a clear allowance the start form reads no road and refuses nothing, over open roads too: the start commit's registration refuses a posture it does not admit at its own mode step, behind the environment's start. The head form refuses ahead of its environment: the host stands with no guest IOMMU and VFIO's mode on, as the closed row left them, a posture that the crate's rule admits under the allowance alone.
    for (path, stood) in open_roads {
        set(path, stood).unwrap();
    }
    let unallowed = begun(false);
    let stood = "both roads open under a clear allowance";
    match head_form {
        true => unadmitted(unallowed, stood),
        false => assert_eq!(unallowed, (None, 1), "{stood}"),
    }
}

/// The policy a registration gets under the no-IOMMU allowance, in both forms of the binding file. Each row is one start through `pooled` on a host rooted in a scratch directory, with the guest IOMMU as the start's own look finds it and as the registration's look behind the environment's start finds it, and behind the start the policy that `posture_policy` gives under the allowance, from which `Spdk::start_by` takes a registration's. The expectation of the registration is the crate's rule, `DmaMode::select`: with no guest IOMMU at its own look and VFIO's mode on it takes physical addresses under a policy that allows it and refuses at its mode step under one that does not, and it reads no road. In the start form a start that saw a guest IOMMU and left the roads unread hands no allowance on, so a registration that finds no guest IOMMU refuses; a start that read both roads closed and got its environment hands the allowance on; each start makes the answer anew, so a start under a guest IOMMU, a start that an open road refuses and a start whose environment's start is refused each leave none, behind a start that handed the allowance on too; and a thread that made no start has none. The head form hands the caller's allowance on as given and refuses a guest IOMMU beside VFIO's mode on ahead of its environment. A form whose policy is the caller's allowance alone fails the first row in the start form.
#[test]
fn a_registration_is_allowed_no_iommu_only_where_its_start_read_both_roads_closed() {
    use crate::native::{DmaMode, DmaPolicy, IovaMode};
    const AREA: &str = "CmaTotal";
    const SWITCH: &str = "vm.enable_soft_offline";
    /// One start: the guest IOMMU at the start's look and at the registration's, VFIO's mode, whether each road stands open, whether the start form hands the allowance on, and the mode the registration selects.
    #[derive(Clone, Copy)]
    struct Row<'r> {
        stood: &'r str,
        units: (bool, bool),
        mode: &'r str,
        area: bool,
        switch: bool,
        handed: bool,
        selected: Option<DmaMode>,
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let scratch = Scratch::new();
    let mappings = Record::sample();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.anchored().join("now"), instance, boot);
    host.mounts("/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    let (held, _) = mappings.standing(Check::Current).unwrap();
    // The head form's `pooled` claims the recorded function ahead of its checks, so the host shows that function with the record's PCI pair.
    super::binding::head_form! {
        let function = host.0.pci(held.bdf());
        std::fs::create_dir_all(&function).unwrap();
        std::fs::write(function.join("vendor"), "0x1d0f\n").unwrap();
        std::fs::write(function.join("device"), "0x8061\n").unwrap();
    }
    let parameters = host.sys().join("module/vfio/parameters");
    std::fs::create_dir_all(&parameters).unwrap();
    let mode = parameters.join("enable_unsafe_noiommu_mode");
    let (meminfo, vm) = (host.proc().join("meminfo"), host.proc().join("sys/vm"));
    std::fs::create_dir_all(&vm).unwrap();
    let switch = vm.join("enable_soft_offline");
    std::fs::write(vm.join("memory_failure_recovery"), "1\n").unwrap();
    let unit = host.sys().join("class/iommu/dmar0");
    let text =
        |areas: &str| format!("MemTotal:       259244576 kB\n{areas}Hugepagesize:       2048 kB\n");
    let none = text("CmaTotal:              0 kB\nCmaFree:               0 kB\n");
    let area = text("CmaTotal:          65536 kB\nCmaFree:               0 kB\n");
    let without = DmaPolicy {
        allow_no_iommu: false,
    };
    let under = DmaPolicy {
        allow_no_iommu: true,
    };
    // The rule of the registration's own look: no guest IOMMU and VFIO's mode on.
    let physical = |policy| DmaMode::select(IovaMode::Pa, false, Some(true), policy);
    assert_eq!(physical(under), Some(DmaMode::NoIommu), "premise");
    assert_eq!(physical(without), None, "premise");
    let unread = Row {
        stood: "a guest IOMMU at the start's look and none at the registration's, both roads open",
        units: (true, false),
        mode: "Y\n",
        area: true,
        switch: true,
        handed: false,
        selected: None,
    };
    let isolated = Row {
        stood: "a guest IOMMU at both looks, both roads open",
        units: (true, true),
        mode: "N\n",
        selected: Some(DmaMode::Iommu),
        ..unread
    };
    let closed = Row {
        stood: "no guest IOMMU and both roads closed",
        units: (false, false),
        area: false,
        switch: false,
        handed: true,
        selected: Some(DmaMode::NoIommu),
        ..unread
    };
    let open = Row {
        stood: "no guest IOMMU and a contiguous area",
        area: true,
        ..closed
    };
    let set = |row: &Row<'_>| {
        std::fs::write(&mode, row.mode).unwrap();
        std::fs::write(&meminfo, if row.area { &area } else { &none }).unwrap();
        std::fs::write(&switch, if row.switch { "1\n" } else { "0\n" }).unwrap();
        match (row.units.0, std::fs::remove_dir(&unit)) {
            (true, _) => std::fs::create_dir_all(&unit).unwrap(),
            (false, Ok(())) => {}
            (false, Err(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{}", row.stood);
            }
        }
    };
    let calls = Cell::new(0u32);
    // One start under the allowance, whose environment's start answers `made`: the refusal's words, where it is refused, and the calls of the environment's start.
    let begun = |made: bool| {
        let before = calls.get();
        let start = |nvme: &Recorded| {
            calls.set(calls.get() + 1);
            match made {
                true => Ok(nvme.clone()),
                false => Err(Refused::new("environment")),
            }
        };
        let began = freed(|| {
            pooled(&host, true, start)(&held)
                .map(drop)
                .map_err(|refused| refused.code)
        });
        (began.err(), calls.get() - before)
    };
    let policy = || super::binding::posture_policy(true);
    // Each start makes its own answer: the closed row hands the allowance on behind a start that handed none, and a start under a guest IOMMU behind it hands none again.
    for row in [unread, closed, isolated, closed] {
        let stood = row.stood;
        set(&row);
        let (words, starts) = begun(true);
        if head_form && row.units.0 && row.mode == "Y\n" {
            let words = words.unwrap_or_default();
            assert_eq!(starts, 0, "{stood}: {words}");
            assert!(words.starts_with("registration: Mode:"), "{stood}: {words}");
            continue;
        }
        assert_eq!((words, starts), (None, 1), "{stood}");
        let policy = policy();
        assert_eq!(policy.allow_no_iommu, head_form || row.handed, "{stood}");
        let selected = match row.units.1 {
            true => DmaMode::select(IovaMode::Va, true, Some(false), policy),
            false => physical(policy),
        };
        assert_eq!(selected, row.selected, "{stood}");
    }
    // The caller's clear allowance is no allowance, behind a start that read both roads closed too.
    assert_eq!(super::binding::posture_policy(false), without);
    // A road that stands open refuses the start ahead of its environment, and names that road alone. The refused start hands nothing on, behind the closed row's start.
    assert_eq!(policy(), under, "{}", closed.stood);
    set(&open);
    let (words, starts) = begun(true);
    let words = words.unwrap_or_default();
    assert_eq!(starts, 0, "{}: {words}", open.stood);
    assert!(
        words.starts_with("registration: Frames:")
            && words.contains(AREA)
            && !words.contains(SWITCH),
        "{}: {words}",
        open.stood
    );
    assert_eq!(policy().allow_no_iommu, head_form, "{}", open.stood);
    // A start that read both roads closed and whose environment's start is refused hands nothing on either, behind a start that handed the allowance on.
    set(&closed);
    assert_eq!(begun(true), (None, 1), "{}", closed.stood);
    assert_eq!(policy(), under, "{}", closed.stood);
    let refused = (Some("environment".to_owned()), 1);
    assert_eq!(begun(false), refused, "an environment that does not start");
    assert_eq!(
        policy().allow_no_iommu,
        head_form,
        "an environment that does not start"
    );
    // A thread that made no start has no answer: the start form allows nothing there.
    let fresh = std::thread::spawn(|| super::binding::posture_policy(true));
    assert_eq!(fresh.join().unwrap().allow_no_iommu, head_form);
    // `start_by` states no allowance of its own: the registration's policy is the one read here.
    let device = include_str!("device.rs");
    let made = "let policy = posture_policy(no_iommu_allowed());";
    assert_eq!(device.matches(made).count(), 1);
    assert_eq!(device.matches("allow_no_iommu").count(), 0);
}

/// Under the no-IOMMU allowance the start form tells an entry of the `vm` it holds from a name that `vm` does not hold where the descriptor alias does not resolve, since it looks each name up through the held directory's descriptor. Each row is one state of the two entries of soft offlining, read once under the alias's own root and once under a root that does not stand. A recovery file with no switch refuses in the words of a kernel that offlines softly under both roots. Neither entry names no switch under either root. A switch of `0` reads closed under the alias's own root, and under the root that does not stand it gives no reading, since its pin does not open again: a pin that fails to open is an error and no absence. Under that root `meminfo` gives no reading for the same reason, so each of its answers names the area. A lookup by the alias's path fails the first two rows: under the root that does not stand it takes `vm` itself for absent and gives no reading of the switch in each. The head form reads no alias of the cell's, and its twin answers as `posture_refused` under the allowance in every row.
#[test]
fn a_start_with_no_iommu_tells_an_entry_under_its_held_directory_from_an_absent_one_where_the_alias_does_not_resolve()
 {
    const AREA: &str = "CmaTotal";
    const SWITCH: &str = "vm.enable_soft_offline";
    const SOFTLY: &str = "a kernel that offlines pages softly and has no vm.enable_soft_offline";
    const UNREAD: &str = "vm.enable_soft_offline gives no reading";
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let scratch = Scratch::new();
    let mappings = Record::sample();
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.anchored().join("now"), instance, boot);
    host.mounts("/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n");
    let parameters = host.sys().join("module/vfio/parameters");
    std::fs::create_dir_all(&parameters).unwrap();
    std::fs::write(parameters.join("enable_unsafe_noiommu_mode"), "Y\n").unwrap();
    let vm = host.proc().join("sys/vm");
    std::fs::create_dir_all(&vm).unwrap();
    let closed = "MemTotal:       259244576 kB\nCmaTotal:              0 kB\nCmaFree:               0 kB\nHugepagesize:       2048 kB\n";
    std::fs::write(host.proc().join("meminfo"), closed).unwrap();
    let (switch, recovery) = (
        vm.join("enable_soft_offline"),
        vm.join("memory_failure_recovery"),
    );
    let stands = Path::new(super::state::ALIAS);
    let absent = scratch.anchored().join("no-alias");
    assert!(
        stands.is_dir() && !absent.exists(),
        "premise: the two roots"
    );
    let set = |path: &Path, text: Option<&str>| {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                panic!("{path:?}: {error}")
            }
            _ => {}
        }
        if let Some(text) = text {
            std::fs::write(path, text).unwrap();
        }
    };
    // The switch and the recovery file of a row, then the start form's words of the road of soft offlining under the alias's own root and under the one that does not stand: none where it reads closed.
    let rows = [
        (None, Some("1\n"), Some(SOFTLY), Some(SOFTLY)),
        (None, None, None, None),
        (Some("0\n"), None, None, Some(UNREAD)),
    ];
    for (stated, handled, under_own, under_absent) in rows {
        set(&switch, stated);
        set(&recovery, handled);
        let stood = format!("a switch of {stated:?} beside a recovery file of {handled:?}");
        if head_form {
            let allowed = super::binding::posture_refused(&host, true);
            for alias in [stands, absent.as_path()] {
                let through = super::binding::posture_through(&host, alias);
                assert_eq!(through, allowed, "{stood}");
            }
            continue;
        }
        let own = super::binding::posture_through(&host, stands);
        assert_eq!(own, super::binding::posture_refused(&host, true), "{stood}");
        let own = own.unwrap_or_default();
        assert!(!own.contains(AREA), "{stood}: {own}");
        let other = super::binding::posture_through(&host, &absent).unwrap_or_default();
        for (words, road) in [(&own, under_own), (&other, under_absent)] {
            match road {
                Some(road) => assert!(words.contains(road), "{stood}: {words}"),
                None => assert!(!words.contains(SWITCH), "{stood}: {words}"),
            }
        }
        assert!(
            other.starts_with("registration: Frames:") && other.contains(AREA),
            "{stood}: the area's file does not open again: {other}"
        );
    }
}

const FRAMES_CHILD: std::time::Duration = std::time::Duration::from_secs(60);
const FRAMES_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A start under the no-IOMMU allowance waits on no FIFO at a file of its roads, in both forms of the binding file. Each row puts a FIFO with no writer at one file's name and starts on a thread of its own. The refusal arrives inside the bound, with no call of the environment's start, and names the road of that file. Behind the bound the case opens the FIFO for writing with no wait, which succeeds only where a reader waits in an open and then lets that reader end; the open answers that no reader waits. A form that opens the name for reading and asks its type behind that open waits there. The FIFO stands at the switch in two rows, once where the file of the handling of memory failures holds 1 and once with no entry of that file, where a form that takes the switch's failed read for an absent switch reads the road closed and starts. The row of VFIO's parameter runs in the start form alone, which reads no parameter of VFIO's and names both open roads with the FIFO unopened; the head form reads that parameter through the crate's standing reader, outside the cell. The case runs alone in a child.
#[test]
fn a_start_with_no_iommu_waits_on_no_fifo_at_a_file_of_its_roads() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_start_with_no_iommu_waits_on_no_fifo_at_a_file_of_its_roads",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(id, FRAMES_CHILD, || {
        const AREA: &str = "CmaTotal";
        const SWITCH: &str = "vm.enable_soft_offline";
        let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
        let scratch = Scratch::new();
        let mappings = Record::sample();
        let (instance, boot) = mappings.pair();
        let host = made_host(&scratch.anchored().join("now"), instance, boot);
        host.mounts("/dev/root / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        let host = std::sync::Arc::new(host);
        let (held, _) = mappings.standing(Check::Current).unwrap();
        // The head form's `pooled` claims the recorded function ahead of its checks, so the host shows that function with the record's PCI pair.
        super::binding::head_form! {
            let function = host.0.pci(held.bdf());
            std::fs::create_dir_all(&function).unwrap();
            std::fs::write(function.join("vendor"), "0x1d0f\n").unwrap();
            std::fs::write(function.join("device"), "0x8061\n").unwrap();
        }
        let parameters = host.sys().join("module/vfio/parameters");
        std::fs::create_dir_all(&parameters).unwrap();
        let mode = parameters.join("enable_unsafe_noiommu_mode");
        let (meminfo, vm) = (host.proc().join("meminfo"), host.proc().join("sys/vm"));
        let (switch, recovery) = (
            vm.join("enable_soft_offline"),
            vm.join("memory_failure_recovery"),
        );
        let none = "MemTotal:       259244576 kB\nCmaTotal:              0 kB\nHugepagesize:       2048 kB\n";
        let area = "MemTotal:       259244576 kB\nCmaTotal:          65536 kB\nHugepagesize:       2048 kB\n";
        let files = [&meminfo, &switch, &recovery, &mode];
        // The file a FIFO stands at, the texts of the four files in the order of `files` with none at the FIFO's, the roads the refusal names, and whether the head form runs the row.
        type Row<'r> = (&'r str, &'r Path, [Option<&'r str>; 4], &'r [&'r str], bool);
        let rows: [Row<'_>; 5] = [
            (
                "a FIFO at meminfo",
                &meminfo,
                [None, Some("0\n"), Some("1\n"), Some("Y\n")],
                &[AREA],
                true,
            ),
            (
                "a FIFO at the switch",
                &switch,
                [Some(none), None, Some("1\n"), Some("Y\n")],
                &[SWITCH],
                true,
            ),
            (
                "a FIFO at the switch, with no entry of the handling of memory failures",
                &switch,
                [Some(none), None, None, Some("Y\n")],
                &[SWITCH],
                true,
            ),
            (
                "a FIFO at the handling of memory failures, with no switch",
                &recovery,
                [Some(none), None, None, Some("Y\n")],
                &[SWITCH],
                true,
            ),
            (
                "a FIFO at VFIO's parameter, both roads open",
                &mode,
                [Some(area), Some("1\n"), Some("1\n"), None],
                &[AREA, SWITCH],
                false,
            ),
        ];
        for (stood, fifo, texts, roads, head_runs) in rows {
            if head_form && !head_runs {
                continue;
            }
            for (path, text) in files.into_iter().zip(texts) {
                let removed = std::fs::remove_file(path).map_err(|error| error.kind());
                let gone = matches!(removed, Ok(()) | Err(std::io::ErrorKind::NotFound));
                assert!(gone, "{stood}: {removed:?}");
                if let Some(text) = text {
                    std::fs::write(path, text).unwrap();
                }
            }
            super::inputs_tests::fifo(fifo);
            let (told, heard) = std::sync::mpsc::channel();
            let starting = {
                let (host, held) = (host.clone(), held.clone());
                std::thread::spawn(move || {
                    let calls = Cell::new(0u32);
                    let start = |nvme: &Recorded| {
                        calls.set(calls.get() + 1);
                        Ok(nvme.clone())
                    };
                    let began = pooled(&host, true, start)(&held);
                    told.send((began.err().map(|refused| refused.code), calls.get()))
                })
            };
            let read = heard.recv_timeout(FRAMES_WAIT);
            let writing = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo);
            let waited = writing.map(drop).map_err(|error| error.raw_os_error());
            let told = starting.join().expect("the start's thread");
            assert!(told.is_ok(), "{stood}: the start's answer was sent");
            assert_eq!(
                waited,
                Err(Some(libc::ENXIO)),
                "{stood}: no reader waits on the FIFO"
            );
            let (words, starts) = read.expect("the start's answer inside the bound");
            let words = words.unwrap_or_default();
            assert_eq!(starts, 0, "{stood}: {words}");
            assert!(
                words.starts_with("registration: Frames:"),
                "{stood}: {words}"
            );
            for road in [AREA, SWITCH] {
                assert_eq!(
                    words.contains(road),
                    roads.contains(&road),
                    "{stood}: {words}"
                );
            }
            std::fs::remove_file(fifo).unwrap();
        }
    });
}

#[test]
fn a_bind_step_that_refuses_parks_the_start_only_where_it_kept_its_controller() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::cell::device_tests::a_bind_step_that_refuses_parks_the_start_only_where_it_kept_its_controller",
        std::time::Duration::from_secs(60),
        a_refused_bind_step_with_and_without_a_kept_controller,
    );
}

fn a_refused_bind_step_with_and_without_a_kept_controller() {
    let started = |kept: bool| {
        std::thread::spawn(move || {
            let (plan, scratch) = (plan(), BuildScratch::new());
            let lock = OwnerLock::acquire(scratch.path()).unwrap();
            let arena = plan.shape.arena(TestPlatform::heap(4096));
            let env = crate::native::Environment::detached();
            let own = crate::storage::gate_fixture::own();
            let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
            let refused = rig.start_by(
                (own, super::device::Medium::Canary),
                |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
                |_, _, registration, _, _, _| {
                    if kept {
                        std::mem::forget(registration.device_attached());
                    }
                    Err(crate::storage::SpdkAttachError::Connect)
                },
            );
            let code = refused.err().map(|refused| refused.code);
            (code, rig.registration.is_none(), rig.unstopped)
        })
    };
    let clean = started(false).join().expect("a clean refusal returns");
    assert_eq!(clean, (Some("Connect".to_owned()), true, false));
    let kept = started(true);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(
        !kept.is_finished(),
        "the start returned behind a bind step that kept its controller"
    );
}

#[test]
fn a_rig_s_own_limits_reach_the_bind_step_in_place_of_the_device_limits() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let gated = crate::storage::ReservationLimits::new(2, 2, 1_000_000, 1_000_000).unwrap();
    assert_ne!(
        Ok(gated),
        limits(),
        "premise: the gated rig's limits differ"
    );
    let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
    rig.limits = Some(gated);
    let handed = Cell::new(None);
    let refused = rig.start_by(
        (own, super::device::Medium::Canary),
        |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
        |_, _, _, _, _, reserved| {
            handed.set(Some(reserved));
            Err(crate::storage::SpdkAttachError::Config)
        },
    );
    assert_eq!(handed.get(), Some(gated), "the bind step's limits");
    assert_eq!(
        refused.err().map(|refused| refused.code).as_deref(),
        Some("Config")
    );
    drop(rig);
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn the_binding_receives_the_pair_the_admission_accepted_when_the_rig_s_field_changes_behind_it() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let (mut lock, _) = stored(&scratch);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let foreign = crate::storage::gate_fixture::foreign();
    for serial in ["", "vol0123456789abcdef0"] {
        let authorities = authorities(&mut lock, 1);
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, authorities);
        rig.serial = serial.to_owned();
        let authority = rig.authority().unwrap();
        let accepted = rig.admitted(&authority);
        assert_eq!(accepted, Ok(own), "{serial:?}");
        rig.pair = foreign;
        assert_eq!(rig.admitted(&authority), Err(Refused::new("pair")));
        let (handed, refused) = handoff(&mut rig, accepted.unwrap());
        assert_eq!(
            handed,
            Some(own),
            "the binding's pair, against the pair the admission accepted, serial {serial:?}"
        );
        assert_eq!(refused.as_deref(), Some("Config"), "{serial:?}");
        assert!(rig.registration.is_none() && rig.io.is_none() && !rig.unstopped);
    }
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn the_binding_receives_the_foreign_pair_the_admission_accepted_when_the_rig_s_field_changes_to_the_own_pair()
 {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let foreign = crate::storage::gate_fixture::foreign();
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let session = crate::storage::recovery::session_at(3, 0);
    let authority = ServingAuthority::fixture_pair_under(limits().unwrap(), session, foreign);
    for serial in ["", "vol0123456789abcdef0"] {
        let mut rig = rig_under(&lock, &env, &arena, &plan, foreign, VecDeque::new());
        rig.serial = serial.to_owned();
        let accepted = rig.admitted(&authority);
        if !head {
            assert_eq!(super::binding::authority_pair(&authority), Some(own));
            assert_eq!(accepted, Err(Refused::new("pair")), "{serial:?}");
            continue;
        }
        assert_eq!(super::binding::authority_pair(&authority), Some(foreign));
        assert_eq!(accepted, Ok(foreign), "{serial:?}");
        let gated = Cell::new(None);
        let refused = rig.start_under(
            &authority,
            |env, arena, _| Ok(crate::native::registration_tests::registered(env, arena)),
            |_, _, _, _, pair, _| {
                gated.set(Some(pair));
                Err(crate::storage::SpdkAttachError::Config)
            },
        );
        assert_eq!(
            gated.get(),
            Some(foreign),
            "the bind step's pair through start_under, serial {serial:?}"
        );
        let refused = refused.err().map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some("Config"), "{serial:?}");
        assert!(rig.registration.is_none() && !rig.unstopped, "{serial:?}");
        rig.pair = own;
        assert_eq!(rig.admitted(&authority), Err(Refused::new("pair")));
        let (handed, refused) = handoff(&mut rig, accepted.unwrap());
        assert_eq!(
            handed,
            Some(foreign),
            "the binding's pair, against the foreign pair the admission accepted, serial {serial:?}"
        );
        assert_eq!(refused.as_deref(), Some("Config"), "{serial:?}");
        assert!(rig.registration.is_none() && rig.io.is_none() && !rig.unstopped);
    }
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");
}

#[test]
fn a_retained_registration_error_latches_the_rig_s_unstopped_state_and_an_unretained_one_keeps_the_latch_as_it_stood()
 {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let session = crate::storage::recovery::session_at(3, 0);
    let authority = ServingAuthority::fixture_pair_under(limits().unwrap(), session, own);
    for (retained, latched, unstopped) in [
        (true, false, true),
        (true, true, true),
        (false, false, false),
        (false, true, true),
    ] {
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
        rig.unstopped = latched;
        let registers = Cell::new(0);
        let refused = rig.start_under(
            &authority,
            |_, _, _| {
                registers.set(registers.get() + 1);
                Err(registration_refused(retained))
            },
            |_, _, _, _, _, _| panic!("the bind step runs behind a refused registration"),
        );
        let row = format!("retained {retained}, latched {latched}");
        assert_eq!(registers.get(), 1, "{row}");
        let refused = refused.err().map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some("registration"), "{row}");
        assert!(
            rig.registration.is_none() && rig.io.is_none() && rig.started.is_empty(),
            "{row}"
        );
        assert_eq!(rig.unstopped, unstopped, "the rig's unstopped state, {row}");
    }
}

#[test]
fn a_driver_start_clears_the_event_the_rig_kept_at_its_last_halt() {
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let session = crate::storage::recovery::session_at(3, 0);
    let authority = ServingAuthority::fixture_pair_under(limits().unwrap(), session, own);
    super::binding::head_form! {
        use crate::storage::device::spdk::disk_tests::{SCRIPT, Scripted, refuse_submit_as_gone};
        SCRIPT.take();
        let limits = crate::storage::device::spdk::disk_tests::limits(4);
        let mut gone = crate::storage::device::spdk::disk::SpdkDisk::<Scripted>::scripted(
            "scripted:kept-event",
            limits,
        );
        refuse_submit_as_gone(&mut gone);
        super::device::held(&gone);
        let kept = super::device::halted_event();
        assert_eq!(kept, Some(crate::storage::ControllerEvent::Reset), "premise");
    }
    let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
    let refused = rig.start_under(
        &authority,
        |_, _, _| Err(registration_refused(false)),
        |_, _, _, _, _, _| panic!("the bind step runs behind a refused registration"),
    );
    let refused = refused.err().map(|refused| refused.code);
    assert_eq!(refused.as_deref(), Some("registration"));
    assert_eq!(super::device::halted_event(), None);
}

#[test]
fn a_rig_is_idle_with_no_registration_standing_and_no_stop_unproven_and_the_owner_s_stop_reads_it()
{
    let (plan, scratch) = (plan(), BuildScratch::new());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    for (registered, unstopped) in [(false, false), (false, true), (true, false), (true, true)] {
        let row = format!("registered {registered}, unstopped {unstopped}");
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
        rig.unstopped = unstopped;
        if registered {
            let registration = crate::native::registration_tests::registered(&env, &arena);
            rig.registration = Some(registration);
        }
        assert_eq!(rig.idle(), !registered && !unstopped, "{row}");
        if let Some(registration) = rig.registration.take() {
            let _ = crate::native::registration_tests::undone(registration);
            assert_eq!(rig.idle(), !unstopped, "behind the undo, {row}");
        }
    }
    let released = arena.release().map_err(|blocked| blocked.registrations);
    assert!(released.is_ok(), "{released:?}");

    let commands = include_str!("commands.rs");
    let body = &commands[commands.find("\nfn tenure(").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let stop = concat!(
        "    let idle = rig.idle();\n",
        "    drop(rig);\n",
        "    drop(unwound);\n",
        "    drop(guard);\n",
        "    let stopped = tenure_stopped_by(idle, (env, arena), |(env, arena)| finish(env, arena));\n",
    );
    assert_eq!(body.matches(stop).count(), 1, "{body}");
    for (call, count) in [("finish(", 1), ("tenure_stopped_by(", 1), ("forget(", 0)] {
        assert_eq!(body.matches(call).count(), count, "{call}");
    }
}

#[test]
fn the_owner_s_stop_under_a_retained_registration_error_s_latch_keeps_the_environment_the_arena_and_the_lock()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::cell::device_tests::the_owner_s_stop_under_a_retained_registration_error_s_latch_keeps_the_environment_the_arena_and_the_lock",
        std::time::Duration::from_secs(60),
        the_owner_s_stop_with_and_without_the_latch,
    );
}

fn the_owner_s_stop_with_and_without_the_latch() {
    use super::commands::{tenure_stopped_by, yielded};
    use super::device::finish_by;
    use super::measure::Stopped;
    use crate::storage::test_platform::Op;
    let (plan, scratch) = (plan(), BuildScratch::new());
    let dir = scratch.path();
    let own = crate::storage::gate_fixture::own();
    let session = crate::storage::recovery::session_at(3, 0);
    let authority = ServingAuthority::fixture_pair_under(limits().unwrap(), session, own);
    for retained in [false, true] {
        let lock = OwnerLock::acquire(dir).unwrap();
        let platform = TestPlatform::heap(4096);
        let log = platform.log();
        let arena = plan.shape.arena(platform);
        let env = crate::native::Environment::detached();
        let mut rig = rig_under(&lock, &env, &arena, &plan, own, VecDeque::new());
        let refused = rig.start_under(
            &authority,
            |_, _, _| Err(registration_refused(retained)),
            |_, _, _, _, _, _| panic!("the bind step runs behind a refused registration"),
        );
        let refused = refused.err().map(|refused| refused.code);
        assert_eq!(refused.as_deref(), Some("registration"), "{retained}");
        assert!(rig.registration.is_none(), "{retained}");
        let idle = rig.idle();
        drop(rig);
        let ranges = log.mapped();
        assert!(!ranges.is_empty(), "the arena's mappings");
        let mut finished = 0;
        let stopped = tenure_stopped_by(idle, (env, arena), |pair| {
            finish_by(pair, |env| {
                finished += 1;
                drop(env);
                Ok(())
            })
        });
        let unmapped = log.calls(Op::Unmap);
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let spans: Vec<(usize, usize)> = (maps.lines())
            .filter_map(|line| line.split(' ').next()?.split_once('-'))
            .map(|(from, to)| {
                let address = |text| usize::from_str_radix(text, 16).unwrap();
                (address(from), address(to))
            })
            .collect();
        let mapped = |&(base, len): &(usize, usize)| {
            let within = |&(from, to): &(usize, usize)| from <= base && base + len <= to;
            spans.iter().any(within)
        };
        match retained {
            true => {
                assert!(matches!(stopped, Stopped::Unproven(_)), "{stopped:?}");
                assert!(unmapped.is_empty(), "the kept arena stays mapped");
                assert!(ranges.iter().all(mapped), "the kept arena's ranges stand");
                assert_eq!(finished, 0, "the kept environment is not finished");
            }
            false => {
                assert_eq!(stopped, Stopped::Clean, "the idle rig's stop finishes both");
                assert!(!unmapped.is_empty(), "the released arena unmaps");
                assert_eq!(finished, 1, "the idle rig's pair is finished once");
            }
        }
        let custody = (0, Some(BOOT.to_owned()), false);
        let release = |_: OwnerLock| -> Result<(), String> { panic!("no release runs") };
        assert!(!yielded(dir, custody, stopped, lock, release, |_| {}));
        let again = OwnerLock::acquire(dir)
            .map(drop)
            .map_err(|error| error.kind());
        let held = Err(std::io::ErrorKind::WouldBlock);
        match retained {
            true => assert_eq!(again, held, "the lock stays held behind the latch"),
            false => assert_eq!(again, Ok(()), "the lock is free behind the idle rig's stop"),
        }
    }
}

#[test]
fn finish_ends_the_environment_ahead_of_the_arena_s_release_and_names_each_end_that_fails() {
    use super::device::finish_by;
    use crate::storage::PoolKind;
    let plan = plan();
    let unfinished = || Err("the environment stayed unfinished".to_owned());
    let held = || Err("the arena stayed held".to_owned());
    let rows = [
        ("both end", Ok(()), Ok(()), true),
        (
            "the environment's end fails",
            unfinished(),
            unfinished(),
            false,
        ),
        ("a buffer stays held", Ok(()), held(), false),
        ("the kernel refuses the unmap", Ok(()), held(), true),
    ];
    for (row, end, finished, unmaps) in rows {
        let platform = TestPlatform::heap(4096);
        let log = platform.log();
        if row == "the kernel refuses the unmap" {
            platform.fail_at(Fail {
                op: Op::Unmap,
                ordinal: 1,
                code: crate::storage::os::OsCode(libc::EBUSY),
                region: None,
            });
        }
        let arena = plan.shape.arena(platform);
        if row == "a buffer stays held" {
            std::mem::forget(arena.acquire(PoolKind::ReceiveWrite).unwrap());
        }
        let mut ends = Vec::new();
        let pair = (crate::native::Environment::detached(), arena);
        let found = finish_by(pair, |env| {
            ends.push(log.calls(Op::Unmap).len());
            drop(env);
            end
        });
        let unmapped = !log.calls(Op::Unmap).is_empty();
        assert_eq!(
            (found, ends, unmapped),
            (finished, vec![0], unmaps),
            "(the finish, the unmap calls at each end of the environment, an unmap call behind it), {row}"
        );
    }
    let device = include_str!("device.rs");
    let finish = &device[device.find("pub(crate) fn finish(").unwrap()..];
    let finish = &finish[..finish.find("\n}\n").unwrap()];
    let body = finish.split_once(" {\n").map(|(_, body)| body);
    assert_eq!(
        body,
        Some("    finish_by((env, arena), unbound)"),
        "{finish}"
    );
}

/// Each source module of `mod.rs` is `pub(super)` and each test module private but `measure_tests`, which is open to
/// the parent module for the helpers the batch's cases call, and each item a sibling owner names
/// stands `pub(crate)` once: the rig and every field of it, `Shape` and its four sizing methods, the command entry
/// points with `Var`, `Owner` and `Kind`, and the `measure` and `ops` items a sibling's steps call.
#[test]
fn the_cell_opens_each_source_module_and_each_item_a_sibling_owner_reads() {
    let modules = include_str!("mod.rs");
    let mut sources = 0;
    let lines = modules.lines().map(str::trim_start);
    for line in lines.filter(|line| line.contains("mod ")) {
        let name = line.rsplit(' ').next().unwrap().trim_end_matches(';');
        if name == "measure_tests" {
            assert_eq!(line, "pub(super) mod measure_tests;", "{line}");
        } else if name.ends_with("_tests") {
            assert_eq!(line, format!("mod {name};"), "{line}");
        } else {
            assert_eq!(line, format!("pub(super) mod {name};"), "{line}");
            sources += 1;
        }
    }
    assert!(sources > 0, "{modules}");
    let device = include_str!("device.rs");
    let rig = &device[device.find("\npub(crate) struct Spdk<'a, 'l> {\n").unwrap()..];
    let rig = &rig[..rig.find("\n}\n").unwrap()];
    let fields = rig
        .lines()
        .skip(2)
        .filter(|line| !line.trim_start().starts_with("///"));
    let mut named = 0;
    for field in fields {
        assert!(field.starts_with("    pub(crate) "), "{field}");
        named += 1;
    }
    assert!(named > 0, "{rig}");
    let opened = [
        (include_str!("owner.rs"), "\npub(crate) struct Shape {\n"),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn largest(&self) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn payload(&self, layout: &Layout) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn roots(&self) -> ",
        ),
        (
            include_str!("owner.rs"),
            "    pub(crate) fn guard(&self) -> ",
        ),
        (device, "\npub(crate) struct Spdk<'a, 'l> {\n"),
        (device, "    pub(crate) pair: Pair,\n"),
        (include_str!("commands.rs"), "\npub(crate) type Var<'v> = "),
        (
            include_str!("commands.rs"),
            "\npub(crate) trait Owner: Steps {\n",
        ),
        (include_str!("commands.rs"), "\npub(crate) type Kind<'k> = "),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn start_of(var: Var<'_>, kind: Kind<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn fill_command(var: Var<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn check_command(var: Var<'_>) -> i32 {",
        ),
        (
            include_str!("commands.rs"),
            "\npub(crate) fn run(command: fn(Var<'_>) -> i32) -> ! {",
        ),
        (include_str!("measure.rs"), "\npub(crate) trait Reads {\n"),
        (
            include_str!("measure.rs"),
            "\npub(crate) trait Steps: Reads {\n",
        ),
        (
            include_str!("measure.rs"),
            "\npub(crate) fn mark(state: &Path, boot: &str) -> ",
        ),
        (
            include_str!("measure.rs"),
            "\npub(crate) fn marked(state: &Path, boot: &str) -> ",
        ),
        (include_str!("measure.rs"), "\npub(crate) fn custody_begun("),
        (include_str!("measure.rs"), "\npub(crate) fn custody_ended<"),
        (include_str!("measure.rs"), "\npub(crate) fn admit(\n"),
        (include_str!("measure.rs"), "\npub(crate) fn admit_by(\n"),
        (include_str!("ops.rs"), "\npub(crate) trait Ops {\n"),
        (include_str!("ops.rs"), "\npub(crate) struct Request {\n"),
        (include_str!("ops.rs"), "\npub(crate) enum Outcome {\n"),
        (
            include_str!("ops.rs"),
            "\npub(crate) fn key_bytes(key: u64) -> ",
        ),
        (
            include_str!("ops.rs"),
            "\npub(crate) fn content(seed: u64, key: u64, version: u64, len: usize) -> ",
        ),
        (include_str!("ops.rs"), "\npub(crate) struct Pattern {\n"),
    ];
    for (source, item) in opened {
        assert_eq!(source.matches(item).count(), 1, "{item}");
    }
}

#[test]
fn a_reset_through_the_held_root_leaves_a_substitute_s_tree_and_makes_the_directory_anew() {
    let scratch = BuildScratch::new();
    let into = scratch.path().join("into");
    std::fs::create_dir_all(into.join("deeper")).unwrap();
    put(&into.join("deeper/made"), b"made").unwrap();
    let below = Path::new("into");
    let held = beside_a_substitute(scratch.path(), below, || {
        assert_eq!(scratch.renewed(&into, true), Vec::<String>::new());
    });
    assert_eq!(
        held,
        Vec::<std::ffi::OsString>::new(),
        "the held directory's, made anew"
    );
    assert_eq!(scratch.renewed(&into, false), Vec::<String>::new());
    assert!(absent(&into), "the removal");
}

#[test]
fn a_reset_refuses_and_reports_a_mount_below_its_directory_and_leaves_that_tree() {
    use std::os::unix::fs::MetadataExt;
    let scratch = BuildScratch::new();
    let deeper = scratch.path().join("into/deeper");
    std::fs::create_dir_all(&deeper).unwrap();
    put(&deeper.join("made"), b"made").unwrap();
    let mounted_at = std::fs::metadata(&deeper).unwrap().ino();
    let mounted = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() == mounted_at);
    let left = scratch.renewed_under(&scratch.path().join("into"), true, &mounted);
    let boundary = "a file system boundary, a mount point";
    assert_eq!(left, [format!("{}: {boundary}", deeper.display())]);
    assert!(deeper.join("made").is_file(), "the tree below the boundary");
}

#[test]
fn a_held_path_names_an_entry_below_its_fixture_and_refuses_a_path_outside_it_or_above_a_name() {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let root = scratch.path();
    assert_eq!(scratch.held_at(root), scratch.anchored());
    let below = scratch.held_at(&root.join("into/deeper"));
    assert_eq!(below, scratch.anchored().join("into/deeper"));
    let outside = [
        root.join(".."),
        root.join("into/../.."),
        root.join("into/../other"),
        root.parent().unwrap().to_owned(),
        other.path().to_owned(),
    ];
    for path in outside {
        let told = panic_line(|| scratch.held_at(&path));
        let stands = format!(
            "{} stands outside the fixture {}",
            path.display(),
            root.display()
        );
        assert_eq!(told, Err(Some(stands)), "{}", path.display());
    }
}

#[test]
fn a_reset_refuses_a_mount_or_a_link_between_its_root_and_its_directory_and_leaves_each_tree() {
    use std::os::unix::fs::MetadataExt;
    let (scratch, outside) = (BuildScratch::new(), BuildScratch::new());
    let into = scratch.path().join("into");
    let deeper = into.join("deeper");
    std::fs::create_dir_all(&deeper).unwrap();
    put(&deeper.join("made"), b"made").unwrap();
    let mounted_at = std::fs::metadata(&into).unwrap().ino();
    let mounted = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() == mounted_at);
    let left = scratch.renewed_under(&deeper, true, &mounted);
    let boundary = "a file system boundary, a mount point";
    assert_eq!(left, [format!("{}: {boundary}", into.display())]);
    assert!(deeper.join("made").is_file(), "the tree below the mount");
    let rooted_at = std::fs::metadata(scratch.path()).unwrap().ino();
    let mounted = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() == rooted_at);
    let left = scratch.renewed_under(&deeper, true, &mounted);
    assert_eq!(left, [format!("{}: {boundary}", scratch.path().display())]);
    assert!(
        deeper.join("made").is_file(),
        "the tree below a mounted root"
    );

    std::fs::create_dir(outside.path().join("deeper")).unwrap();
    put(&outside.path().join("deeper/kept"), b"kept").unwrap();
    let linked = scratch.path().join("linked");
    std::os::unix::fs::symlink(outside.path(), &linked).unwrap();
    let left = scratch.renewed(&linked.join("deeper"), true);
    let named = format!("{}: ", linked.display());
    assert!(left.len() == 1 && left[0].starts_with(&named), "{left:?}");
    let kept = outside.path().join("deeper/kept");
    assert!(kept.is_file(), "the tree behind the link");

    let root = format!(
        "{}: a reset takes a path below the fixture's root",
        scratch.path().display()
    );
    assert_eq!(scratch.renewed(scratch.path(), true), [root]);
    let fresh = scratch.path().join("absent/below");
    assert_eq!(scratch.renewed(&fresh, true), Vec::<String>::new());
    assert!(fresh.is_dir(), "a directory made with its absent parent");
}

#[test]
fn a_reset_makes_no_directory_at_a_name_that_holds_an_entry() {
    let real: Mounted<'_> = &super::owner::mount_root;
    let scratch = BuildScratch::new();
    let device = scratch.device;
    let taken = scratch.path().join("taken");
    std::fs::create_dir(&taken).unwrap();
    let made = |rest: &str| {
        let admitted = scratch.chain(device, real);
        let mut chain = admitted.map_err(std::io::Error::other)?;
        BuildScratch::made_anew(&mut chain, Path::new(rest))?;
        state::installed(&scratch.path().join(rest), chain.last())
    };
    let exists = Err(std::io::ErrorKind::AlreadyExists);
    let refused = made("taken").map_err(|error| (error.kind(), error.to_string()));
    let named = std::io::Error::from_raw_os_error(libc::EEXIST);
    let named = format!("the new directory \"taken\": {named}");
    let taken_name = Err((std::io::ErrorKind::AlreadyExists, named));
    assert_eq!(refused, taken_name, "a taken name");
    let refused = made("taken/below");
    let refused = refused.map_err(|error| error.kind());
    assert_eq!(refused, exists, "a taken parent");
    let below = scratch.path().join("absent/below");
    let made = made("absent/below");
    assert_eq!(made.map_err(|error| error.kind()), Ok(()));
    assert!(below.is_dir(), "a directory made with its absent parent");

    let below = scratch.path().join("fresh/below");
    let kept = scratch.anchored().join("fresh/below/kept");
    let planting = |dir: &std::fs::File| -> std::io::Result<bool> {
        if dir.metadata()?.ino() != scratch.inode && absent(&kept) {
            std::fs::create_dir_all(&kept)?;
        }
        Ok(false)
    };
    let left = scratch.renewed_under(&below, true, &planting);
    let exists = std::io::Error::from_raw_os_error(libc::EEXIST);
    let exists = format!("the new directory \"below\": {exists}");
    assert_eq!(left, [format!("{}: {exists}", below.display())]);
    assert!(kept.is_dir(), "the entry a reset found at its last name");
}

#[test]
fn a_reset_makes_no_directory_below_a_new_directory_that_reads_as_a_mount_point() {
    let scratch = BuildScratch::new();
    let below_root = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() != scratch.inode);
    let unread = |dir: &std::fs::File| match below_root(dir)? {
        true => Err(std::io::Error::other("scripted")),
        false => Ok(false),
    };
    let rows: [(Mounted<'_>, &str, &str); 2] = [
        (
            &below_root,
            "mounted",
            "a file system boundary, a mount point",
        ),
        (&unread, "unread", "the mount state is unread: scripted"),
    ];
    for (mounted, parent, why) in rows {
        let below = scratch.path().join(parent).join("below");
        let left = scratch.renewed_under(&below, true, mounted);
        let refused = format!("the new directory {parent:?}: {why}");
        assert_eq!(left, [format!("{}: {refused}", below.display())]);
        assert!(scratch.path().join(parent).is_dir(), "the refused parent");
        assert!(absent(&below), "the name below the refused parent, {why}");
        let last = scratch.path().join(format!("{parent}-last"));
        let left = scratch.renewed_under(&last, true, mounted);
        let refused = format!("the new directory \"{parent}-last\": {why}");
        assert_eq!(left, [format!("{}: {refused}", last.display())]);
    }
    let first = scratch.anchored().join("later");
    let below_first = |dir: &std::fs::File| -> std::io::Result<bool> {
        let inode = dir.metadata()?.ino();
        let first = std::fs::metadata(&first).map(|first| first.ino());
        Ok(inode != scratch.inode && first.ok() != Some(inode))
    };
    let third = scratch.path().join("later/second/third");
    let left = scratch.renewed_under(&third, true, &below_first);
    let refused = "the new directory \"second\": a file system boundary, a mount point";
    assert_eq!(left, [format!("{}: {refused}", third.display())]);
    let second = scratch.path().join("later/second");
    assert!(second.is_dir(), "the refused second directory");
    assert!(
        absent(&third),
        "the name below the refused second directory"
    );
    let below = scratch.path().join("admitted/below");
    let none = Vec::<String>::new();
    assert_eq!(scratch.renewed_under(&below, true, &|_| Ok(false)), none);
    assert!(below.is_dir(), "a directory made with its absent parent");
}

#[test]
fn a_reset_makes_a_directory_at_the_cleanup_s_greatest_depth_and_none_below_it() {
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    let levels: PathBuf = (0..Walk::LEVELS).map(|level| level.to_string()).collect();
    let (deepest, deeper) = (root.join(&levels), root.join(&levels).join("deeper"));
    let left = scratch.renewed(&deeper, true);
    let deep = "below the cleanup's greatest depth";
    assert_eq!(left, [format!("{}: {deep}", deeper.display())]);
    assert!(absent(&root.join("0")), "the refused path's first name");
    assert_eq!(scratch.renewed(&deepest, true), Vec::<String>::new());
    assert!(deepest.is_dir(), "a directory at the greatest depth");
    std::fs::create_dir(scratch.held_at(&deeper)).unwrap();
    put(&scratch.held_at(&deeper).join("kept"), b"kept").unwrap();
    let reads = Cell::new(0);
    let mount = |_: &std::fs::File| {
        reads.set(reads.get() + 1);
        Ok(true)
    };
    let left = scratch.renewed_under(&deeper, true, &mount);
    assert_eq!(left, [format!("{}: {deep}", deeper.display())]);
    assert_eq!(
        reads.get(),
        0,
        "the mount reads of a reset refused for its depth"
    );
    let left = scratch.renewed(&deeper, true);
    assert_eq!(left, [format!("{}: {deep}", deeper.display())]);
    let kept = std::fs::read_to_string(deeper.join("kept"));
    assert_eq!(
        kept.ok().as_deref(),
        Some("kept"),
        "a standing target below the greatest depth"
    );
    assert_eq!(scratch.renewed(&deeper, false), Vec::<String>::new());
    assert!(absent(&deeper), "the removal below the greatest depth");
    drop(scratch);
    assert!(absent(&root), "the fixture's name behind the drop");
}

/// The admitted removal triggers the mount reader and the watch, so their zero counts at the deeper path show a refusal ahead of the first open.
#[test]
fn a_removal_only_reset_takes_a_path_one_name_below_the_cleanup_s_greatest_depth_and_refuses_a_deeper_one_ahead_of_its_first_open()
 {
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    let parents: PathBuf = (0..Walk::LEVELS).map(|level| level.to_string()).collect();
    let deepest = root.join(&parents).join("deepest");
    let deeper = deepest.join("deeper");
    std::fs::create_dir_all(scratch.held_at(&deeper)).unwrap();
    put(&scratch.held_at(&deeper).join("kept"), b"kept").unwrap();
    let reads = Cell::new(0);
    let counting = |dir: &std::fs::File| {
        reads.set(reads.get() + 1);
        super::owner::mount_root(dir)
    };
    let mut opened = Opens::with(&[&scratch.anchored()], libc::IN_OPEN);
    let left = scratch.renewed_under(&deeper, false, &counting);
    let deep = "below the cleanup's greatest depth";
    assert_eq!(left, [format!("{}: {deep}", deeper.display())]);
    assert_eq!(
        (reads.get(), opened.taken()),
        (0, 0),
        "the mount reads and the directory opens of a removal refused for its depth"
    );
    let kept = std::fs::read_to_string(scratch.held_at(&deeper).join("kept"));
    assert_eq!(
        kept.ok().as_deref(),
        Some("kept"),
        "the tree at the refused path"
    );
    let left = scratch.renewed_under(&deepest, false, &counting);
    assert_eq!(
        left,
        Vec::<String>::new(),
        "a removal one name below the greatest depth"
    );
    assert!(absent(&deepest), "the removed tree");
    assert!(
        reads.get() != 0 && opened.taken() != 0,
        "premise: the reader and the watch see an admitted removal"
    );
    drop(scratch);
    assert!(absent(&root), "the fixture's name behind the drop");
}

/// # Safety
///
/// After `mount_root(dir)` succeeds, the reader that `swapping` returns increments `calls`. If the previous value equals `at` and `dup3` succeeds, `dir`'s descriptor refers to `to`'s directory. The caller must ensure every holder can use the descriptor with its new target and must close or rebind the descriptor before any use outside the call that received the reader.
unsafe fn swapping<'s>(
    to: &'s std::fs::File,
    at: u32,
    calls: &'s Cell<u32>,
) -> impl Fn(&std::fs::File) -> std::io::Result<bool> + 's {
    use std::os::fd::AsRawFd;
    move |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        if calls.replace(calls.get() + 1) == at {
            let number = dir.as_raw_fd();
            // SAFETY: `dup3` takes both descriptors and its flags by value, and both are open across the call. On success, `number` names `to`'s directory and the `File` that `dir` borrows still owns `number`.
            let placed = unsafe { libc::dup3(to.as_raw_fd(), number, libc::O_CLOEXEC) };
            if placed != number {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(mounted)
    }
}

#[test]
fn a_reset_whose_walked_descriptor_names_another_directory_is_refused_and_removes_nothing_from_either_tree()
 {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    for held in [&scratch, &other] {
        for name in ["state", "state/deeper"] {
            std::fs::create_dir(held.anchored().join(name)).unwrap();
        }
        put(&held.anchored().join("state/deeper/kept"), b"kept").unwrap();
    }
    let root = scratch.path().to_owned();
    let kept = |held: &BuildScratch| {
        let kept = std::fs::read_to_string(held.anchored().join("state/deeper/kept"));
        (listed(&held.anchored()), kept.ok())
    };
    let whole = (
        vec![std::ffi::OsString::from("state")],
        Some("kept".to_owned()),
    );
    let elsewhere = BuildScratch::directory(&other.anchored().join("state")).unwrap();
    let rebound = "the descriptor names another directory behind its mount read";
    let another = format!(
        "{}: the root's descriptor names another directory",
        root.display()
    );
    let below_root = format!("{}: {rebound}", root.join("state").display());
    let rows = [
        ("state", true, 0, &other.root, &another),
        ("state", false, 0, &other.root, &another),
        ("state/deeper", true, 0, &other.root, &another),
        ("state/deeper/kept", false, 0, &other.root, &another),
        ("absent/below", true, 0, &other.root, &another),
        ("state", true, 1, &elsewhere, &below_root),
        ("state", false, 1, &elsewhere, &below_root),
        ("state/deeper", true, 1, &elsewhere, &below_root),
        ("state/deeper/kept", false, 1, &elsewhere, &below_root),
    ];
    for (below, made, at, to, line) in rows {
        let calls = Cell::new(0);
        // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `to`'s directory.
        let swapped = unsafe { swapping(to, at, &calls) };
        let left = scratch.renewed_under(&root.join(below), made, &swapped);
        let row = format!("{below}, made {made}, rebound at read {at}");
        let own = scratch.root.metadata().map(|meta| (meta.dev(), meta.ino()));
        let stands = "premise: the root's own descriptor names the held directory";
        assert_eq!(
            own.ok(),
            Some((scratch.device, scratch.inode)),
            "{stands}, {row}"
        );
        assert_eq!(kept(&other), whole, "the other directory's tree, {row}");
        assert_eq!(kept(&scratch), whole, "the held directory's tree, {row}");
        assert_eq!(left, std::slice::from_ref(line), "{row}");
        let reads = calls.get();
        assert_eq!(reads, at + 1, "the mount reads of a refused reset, {row}");
    }
    let calls = Cell::new(0);
    // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `other`'s root.
    let swapped = unsafe { swapping(&other.root, 1, &calls) };
    let fresh = root.join("fresh/below");
    let left = scratch.renewed_under(&fresh, true, &swapped);
    let made = format!(
        "{}: the new directory \"fresh\": {rebound}",
        fresh.display()
    );
    assert_eq!(left, [made], "a directory rebound behind its making");
    assert_eq!(kept(&other), whole, "the other directory's tree");
    let fresh = listed(&scratch.anchored().join("fresh"));
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(fresh, nothing, "the directory made ahead of its refusal");
}

#[test]
fn a_reset_that_keeps_a_directory_refuses_it_at_its_target_s_name_and_below_its_target() {
    let scratch = BuildScratch::new();
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    for dir in ["kept", "state"] {
        std::fs::create_dir(held.join(dir)).unwrap();
        put(&held.join(dir).join("record"), b"made").unwrap();
    }
    let kept = BuildScratch::directory(&held.join("kept")).unwrap();
    let identity = BuildScratch::identity(&kept).unwrap();
    let records = || listed(&within(&kept));
    let calls = Cell::new(0);
    let swapping_in = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        if calls.replace(calls.get() + 1) == 0 {
            state::aside(&held.join("state"), &held.join("aside"))?;
            state::aside(&held.join("kept"), &held.join("state"))?;
        }
        Ok(mounted)
    };
    let left = scratch.reset(&root.join("state"), false, &swapping_in, Some(identity));
    let keeps = "the walk keeps this directory";
    let line = format!("{}: {keeps}", root.join("state").display());
    assert_eq!(left, [line], "the kept directory at the target's name");
    assert_eq!(records(), ["record"], "the kept directory's entries");
    state::aside(&held.join("state"), &held.join("aside/inner")).unwrap();
    let real: Mounted<'_> = &super::owner::mount_root;
    let left = scratch.reset(&root.join("aside"), false, real, Some(identity));
    let line = format!("{}: {keeps}", root.join("aside/inner").display());
    assert_eq!(left, [line], "the kept directory below the target");
    assert_eq!(records(), ["record"], "the kept directory's entries");
    let left = scratch.reset(&root.join("aside"), false, real, None);
    let none = Vec::<String>::new();
    assert_eq!(left, none, "the same reset with no kept directory");
    let gone = absent(&root.join("aside"));
    assert!(gone, "premise: the reset reaches the directory");
}

/// When the kept directory is the reset's target, a parent of the target, or the fixture's root, `renewed_keeping` returns the single line `<kept path>: the walk keeps this directory` and preserves every fixture entry.
#[test]
fn a_reset_whose_path_runs_through_the_kept_directory_names_it_and_changes_no_entry_of_the_fixture()
{
    let scratch = BuildScratch::new();
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    for dir in ["kept", "kept/record", "outer", "outer/kept"] {
        std::fs::create_dir(held.join(dir)).unwrap();
    }
    for file in ["kept/record/made", "kept/file", "outer/kept/file"] {
        put(&held.join(file), b"made").unwrap();
    }
    let top = BuildScratch::directory(&held.join("kept")).unwrap();
    let nested = BuildScratch::directory(&held.join("outer/kept")).unwrap();
    let whole = entries(&held);
    assert_eq!(whole.len(), 7, "premise: the fixture's seven entries");
    let rows: [(&str, bool, &std::fs::File, Option<&str>); 10] = [
        ("kept/record", false, &top, Some("kept")),
        ("kept/file", false, &top, Some("kept")),
        ("kept/fresh/below", true, &top, Some("kept")),
        ("kept/record", true, &top, Some("kept")),
        ("kept", false, &top, Some("kept")),
        ("kept", true, &top, Some("kept")),
        ("outer/kept/file", false, &nested, Some("outer/kept")),
        ("outer/kept/fresh", true, &nested, Some("outer/kept")),
        ("kept/record", false, &scratch.root, None),
        ("fresh", true, &scratch.root, None),
    ];
    let mut unheld = Vec::new();
    for (below, made, kept, named) in rows {
        let left = scratch.renewed_keeping(&root.join(below), made, kept);
        let named = named.map_or_else(|| root.clone(), |named| root.join(named));
        let line = format!("{}: the walk keeps this directory", named.display());
        let found = (left, entries(&held));
        if found != (vec![line.clone()], whole.clone()) {
            let (left, tree) = found;
            let names = |tree: &Entries| -> Vec<PathBuf> {
                let below = |(path, _): &(PathBuf, _)| path.strip_prefix(&held).unwrap().to_owned();
                tree.iter().map(below).collect()
            };
            unheld.push(format!(
                "a reset of {below:?}, made {made}: the lines {left:?} for {line:?}, and the fixture's entries {:?} for {:?}",
                names(&tree),
                names(&whole)
            ));
        }
    }
    let none = Vec::<String>::new();
    assert_eq!(unheld, none, "the rows that do not hold");
    let left = scratch.renewed_keeping(&root.join("outer/kept/file"), false, &top);
    assert_eq!(left, none, "a reset whose path meets no kept directory");
    let gone = absent(&held.join("outer/kept/file"));
    assert!(
        gone,
        "premise: a reset beside the kept directory removes its target"
    );
}

/// On drop, including during unwinding, `Rebound` attempts to restore `number` from `own`.
struct Rebound {
    number: std::os::fd::RawFd,
    own: std::fs::File,
}

impl Drop for Rebound {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: `dup3` takes both descriptors and its flags by value, and `own` is open across the call. On success, `number` names `own`'s directory and its holder still owns `number`.
        let _ = unsafe { libc::dup3(self.own.as_raw_fd(), self.number, libc::O_CLOEXEC) };
    }
}

#[test]
fn a_reset_whose_stored_root_names_another_directory_behind_the_walk_s_clone_resets_the_held_directory()
 {
    use std::os::fd::AsRawFd;
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    for held in [&scratch, &other] {
        std::fs::create_dir(held.path().join("state")).unwrap();
        put(&held.path().join("state/kept"), b"kept").unwrap();
    }
    let whole = entries(other.path());
    let number = scratch.root.as_raw_fd();
    let restored = Rebound {
        number,
        own: scratch.root.try_clone().unwrap(),
    };
    let calls = Cell::new(0);
    let stored = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        if calls.replace(calls.get() + 1) == 0 {
            // SAFETY: `dup3` takes both descriptors and its flags by value, and both are open across the call. On success, `number` names `other`'s root and `scratch.root` still owns `number`.
            let placed = unsafe { libc::dup3(other.root.as_raw_fd(), number, libc::O_CLOEXEC) };
            if placed != number {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(mounted)
    };
    let left = scratch.renewed_under(&scratch.path().join("state"), true, &stored);
    let during = BuildScratch::identity(&scratch.root);
    drop(restored);
    let after = BuildScratch::identity(&scratch.root);
    assert_eq!(
        during,
        Ok((other.device, other.inode)),
        "premise: the stored root named the other directory until the reset returned"
    );
    assert_eq!(
        after,
        Ok((scratch.device, scratch.inode)),
        "the held directory, back at the root's number"
    );
    let none = Vec::<String>::new();
    assert_eq!(left, none, "the reset through the walk's clone");
    assert_eq!(entries(other.path()), whole, "the other directory's tree");
    let state = scratch.path().join("state");
    let made = vec![(state, None)];
    assert_eq!(
        entries(scratch.path()),
        made,
        "the held directory's state, made anew"
    );
}

#[derive(Debug, Clone, Copy)]
enum Walked {
    Removal,
    Creation,
    Cleanup,
}

#[test]
fn a_walk_whose_directory_moves_below_another_root_behind_its_mount_read_is_refused_and_keeps_both_directories()
 {
    let walks = [Walked::Removal, Walked::Creation, Walked::Cleanup];
    let rows = walks
        .into_iter()
        .flat_map(|walk| [(walk, false), (walk, true)]);
    for (walked, linked) in rows {
        let row = format!("{walked:?}, a link to the moved directory at its old name: {linked}");
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let root = scratch.path().to_owned();
        let name = match walked {
            Walked::Creation => "fresh",
            Walked::Removal | Walked::Cleanup => {
                std::fs::create_dir(scratch.anchored().join("state")).unwrap();
                put(&scratch.anchored().join("state/kept"), b"kept").unwrap();
                "state"
            }
        };
        let from = scratch.anchored().join(name);
        let to = other.anchored().join("moved");
        let calls = Cell::new(0);
        let moving = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            if calls.replace(calls.get() + 1) == 1 {
                state::aside(&from, &to)?;
                match linked {
                    true => std::os::unix::fs::symlink(other.path().join("moved"), &from)?,
                    false => std::fs::create_dir(&from)?,
                }
            }
            Ok(mounted)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join("state"), false, &moving),
            Walked::Creation => scratch.renewed_under(&root.join("fresh/below"), true, &moving),
            Walked::Cleanup => scratch.walked(scratch.device, &moving, Walk::new()),
        };
        let another = match linked {
            true => std::io::Error::from_raw_os_error(libc::ENOTDIR).to_string(),
            false => "the name holds another entry than the opened directory".to_owned(),
        };
        let (line, moved): (_, &[&str]) = match walked {
            Walked::Creation => {
                let below = root.join("fresh/below");
                let made = format!(
                    "{}: the new directory \"fresh\": {another}",
                    below.display()
                );
                (made, &[])
            }
            Walked::Removal | Walked::Cleanup => {
                let state = root.join("state");
                (format!("{}: {another}", state.display()), &["kept"])
            }
        };
        assert_eq!(left, [line], "{row}");
        assert_eq!(listed(&to), moved, "the moved directory, {row}");
        let beside = listed(&other.anchored());
        assert_eq!(beside, ["moved"], "the other root, {row}");
        let old = std::fs::symlink_metadata(&from).map(|entry| entry.file_type());
        let old = old.map(|kind| (kind.is_symlink(), kind.is_dir()));
        assert_eq!(
            old.ok(),
            Some((linked, !linked)),
            "the entry at the old name, {row}"
        );
        if !linked {
            let nothing = Vec::<std::ffi::OsString>::new();
            assert_eq!(
                listed(&from),
                nothing,
                "the directory at the old name, {row}"
            );
        }
        assert_eq!(calls.get(), 2, "the mount reads, {row}");
    }
}

#[test]
fn a_reset_whose_directory_leaves_its_name_empty_behind_its_mount_read_reports_the_lookup_error_and_keeps_the_directory()
 {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let root = scratch.path().to_owned();
    std::fs::create_dir(scratch.anchored().join("state")).unwrap();
    put(&scratch.anchored().join("state/kept"), b"kept").unwrap();
    let from = scratch.anchored().join("state");
    let to = other.anchored().join("moved");
    let calls = Cell::new(0);
    let moving = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        if calls.replace(calls.get() + 1) == 1 {
            state::aside(&from, &to)?;
        }
        Ok(mounted)
    };
    let left = scratch.renewed_under(&root.join("state"), false, &moving);
    let lookup = std::io::Error::from_raw_os_error(libc::ENOENT);
    let line = format!("{}: {lookup}", root.join("state").display());
    assert_eq!(left, [line], "the lookup of the name the directory left");
    assert_eq!(listed(&to), ["kept"], "the moved directory");
    assert_eq!(listed(&other.anchored()), ["moved"], "the other root");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&scratch.anchored()), nothing, "the held root");
    assert_eq!(calls.get(), 2, "the mount reads");
}

#[test]
fn a_walk_whose_admitted_directory_moves_below_another_root_behind_a_deeper_mount_read_is_refused_and_keeps_both_trees()
 {
    let rows: [(Walked, &str, usize, &str, Option<&str>); 8] = [
        (
            Walked::Removal,
            "state/deeper/target",
            2,
            "state",
            Some("state/deeper"),
        ),
        (Walked::Removal, "state", 2, "state", None),
        (
            Walked::Creation,
            "fresh/below/last",
            2,
            "fresh",
            Some("fresh/below"),
        ),
        (Walked::Cleanup, "", 2, "state", None),
        (
            Walked::Removal,
            "state/deeper/target",
            3,
            "state/deeper",
            Some("state/deeper/target"),
        ),
        (
            Walked::Removal,
            "state/deeper/target",
            3,
            "state",
            Some("state/deeper/target"),
        ),
        (
            Walked::Creation,
            "fresh/below/last",
            3,
            "fresh/below",
            Some("fresh/below/last"),
        ),
        (
            Walked::Creation,
            "fresh/below/last",
            3,
            "fresh",
            Some("fresh/below/last"),
        ),
    ];
    let rows = rows.into_iter().flat_map(|row| [(row, false), (row, true)]);
    for ((walked, below, at, link, read), refused) in rows {
        let row = format!(
            "{walked:?} of {below:?}, {link:?} moved at the read of directory {at}, which reads as a mount point: {refused}"
        );
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let (root, held) = (scratch.path().to_owned(), scratch.anchored());
        if !matches!(walked, Walked::Creation) {
            let dirs = [
                "state",
                "state/beside",
                "state/deeper",
                "state/deeper/target",
            ];
            for dir in dirs {
                std::fs::create_dir(held.join(dir)).unwrap();
                put(&held.join(dir).join("kept"), b"kept").unwrap();
            }
        }
        let (from, to) = (held.join(link), other.anchored().join("moved"));
        let reads: u32 = match (at, link) {
            (2, _) => 3,
            (_, "state" | "fresh") => 5,
            _ => 6,
        };
        let calls = Cell::new(0);
        let seen = std::cell::RefCell::new(Vec::new());
        let stood = std::cell::RefCell::new((Entries::new(), Entries::new()));
        let moving = |dir: &std::fs::File| {
            calls.set(calls.get() + 1);
            let mounted = super::owner::mount_root(dir)?;
            let inode = dir.metadata()?.ino();
            let mut seen = seen.borrow_mut();
            if seen.contains(&inode) {
                return Ok(mounted);
            }
            seen.push(inode);
            if seen.len() != at + 1 {
                return Ok(mounted);
            }
            *stood.borrow_mut() = (entries(&from), entries(&held));
            state::aside(&from, &to)?;
            std::fs::create_dir(&from)?;
            Ok(mounted || refused)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join(below), false, &moving),
            Walked::Creation => scratch.renewed_under(&root.join(below), true, &moving),
            Walked::Cleanup => scratch.walked(scratch.device, &moving, Walk::new()),
        };
        let seen = seen.into_inner();
        let (stood, whole) = stood.into_inner();
        let at_move = |read: &&str| {
            let placed = to.join(Path::new(read).strip_prefix(link).unwrap());
            let found = std::fs::metadata(placed).map(|found| found.ino());
            found.is_ok_and(|found| seen.get(at) == Some(&found))
        };
        let read = match read {
            Some(read) => read,
            None => {
                let entered = ["state/beside", "state/deeper"].into_iter().find(at_move);
                entered.unwrap_or_else(|| panic!("the directory read at the move, {row}"))
            }
        };
        let another = "the name holds another entry than the opened directory";
        let name = |path: &str| Path::new(path).file_name().unwrap().to_owned();
        let moved = format!("the admitted directory {:?}: {another}", name(link));
        let line = match walked {
            Walked::Creation => format!(
                "{}: the new directory {:?}: {moved}",
                root.join(below).display(),
                name(read)
            ),
            Walked::Removal | Walked::Cleanup => {
                format!("{}: {moved}", root.join(read).display())
            }
        };
        assert_eq!(left, [line], "{row}");
        assert!(at_move(&read), "the directory read at the move, {row}");
        assert_eq!(seen.len(), at + 1, "the directories read, {row}");
        assert_eq!(calls.get(), reads, "the mount reads, {row}");
        let stood = stood.into_iter().map(|(path, bytes)| {
            let path = to.join(path.strip_prefix(&from).unwrap());
            (path, bytes)
        });
        let stood: Entries = stood.collect();
        assert!(!stood.is_empty(), "premise: the tree at its move, {row}");
        assert_eq!(entries(&to), stood, "the moved tree, {row}");
        let beside = listed(&other.anchored());
        assert_eq!(beside, ["moved"], "the other root, {row}");
        let outside =
            |(path, _): &(PathBuf, Option<Vec<u8>>)| *path == from || !path.starts_with(&from);
        let stands: Entries = whole.into_iter().filter(outside).collect();
        assert_eq!(entries(&held), stands, "the held tree, {row}");
    }
}

/// After rebinding, the same name resolves to the same entered directory under `other.root`, but the root identity check distinguishes `other.root` from the original root.
#[test]
fn a_walk_whose_root_descriptor_names_another_root_behind_a_deeper_mount_read_is_refused_and_keeps_the_moved_tree()
 {
    use std::os::fd::AsRawFd;
    for walked in [Walked::Removal, Walked::Creation, Walked::Cleanup] {
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let (root, held) = (scratch.path().to_owned(), scratch.anchored());
        let name = match walked {
            Walked::Creation => "fresh",
            Walked::Removal | Walked::Cleanup => {
                std::fs::create_dir(held.join("state")).unwrap();
                put(&held.join("state/kept"), b"kept").unwrap();
                "state"
            }
        };
        let (from, to) = (held.join(name), other.path().join(name));
        let (calls, rooted) = (Cell::new(0), Cell::new(None));
        let stood = std::cell::RefCell::new(Entries::new());
        let rebinding = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            match calls.replace(calls.get() + 1) {
                0 => rooted.set(Some(dir.as_raw_fd())),
                1 => {
                    let number: std::os::fd::RawFd = rooted.get().unwrap();
                    let numbered = Path::new("/proc/thread-self/fd").join(number.to_string());
                    if std::fs::metadata(numbered)?.ino() != scratch.inode {
                        let premise = "premise: the walk holds the root of its first read";
                        return Err(std::io::Error::other(premise));
                    }
                    *stood.borrow_mut() = entries(&from);
                    state::aside(&from, &to)?;
                    // SAFETY: `dup3` takes both descriptors and its flags by value. `other.root` is open across the call, and `number` is the descriptor of the walk's first mount read, which the premise above found open on the fixture's root. On success, `number` names `other`'s root and the walk's `File` still owns `number`.
                    let placed =
                        unsafe { libc::dup3(other.root.as_raw_fd(), number, libc::O_CLOEXEC) };
                    if placed != number {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                _ => {}
            }
            Ok(mounted)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join("state"), false, &rebinding),
            Walked::Creation => scratch.renewed_under(&root.join("fresh/below"), true, &rebinding),
            Walked::Cleanup => scratch.walked(scratch.device, &rebinding, Walk::new()),
        };
        let another = "the root's descriptor names another directory";
        let line = match walked {
            Walked::Creation => format!(
                "{}: the new directory \"fresh\": {another}",
                root.join("fresh/below").display()
            ),
            Walked::Removal | Walked::Cleanup => {
                format!("{}: {another}", root.join("state").display())
            }
        };
        assert_eq!(left, [line], "{walked:?}");
        assert_eq!(calls.get(), 2, "the mount reads, {walked:?}");
        let stood = stood.into_inner().into_iter().map(|(path, bytes)| {
            let path = to.join(path.strip_prefix(&from).unwrap());
            (path, bytes)
        });
        let stood: Entries = stood.collect();
        assert_eq!(entries(&to), stood, "the moved tree, {walked:?}");
        assert_eq!(listed(other.path()), [name], "the other root, {walked:?}");
        let nothing = Vec::<std::ffi::OsString>::new();
        assert_eq!(listed(scratch.path()), nothing, "the held root, {walked:?}");
    }
}

#[test]
fn a_cleanup_whose_admitted_directory_moves_leaves_the_other_directory_of_its_root_whole() {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    let tops = ["first", "second"];
    for top in tops {
        for dir in ["", "deeper"] {
            std::fs::create_dir(held.join(top).join(dir)).unwrap();
            put(&held.join(top).join(dir).join("kept"), b"kept").unwrap();
        }
    }
    let to = other.anchored().join("moved");
    let seen = std::cell::RefCell::new(Vec::new());
    let moved = Cell::new(None);
    let moving = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        let inode = dir.metadata()?.ino();
        let mut seen = seen.borrow_mut();
        if seen.contains(&inode) {
            return Ok(mounted);
        }
        seen.push(inode);
        if seen.len() == 3 {
            let entered = |top: &&str| {
                std::fs::metadata(held.join(top)).is_ok_and(|found| found.ino() == seen[1])
            };
            let Some(top) = tops.into_iter().find(entered) else {
                let premise = "premise: the second directory read stands at the root";
                return Err(std::io::Error::other(premise));
            };
            state::aside(&held.join(top), &to)?;
            std::fs::create_dir(held.join(top))?;
            moved.set(Some(top));
        }
        Ok(mounted)
    };
    let left = scratch.walked(scratch.device, &moving, Walk::new());
    let top = moved
        .get()
        .expect("premise: the reader moved a directory of the root");
    let another = "the name holds another entry than the opened directory";
    let line = format!(
        "{}: the admitted directory {top:?}: {another}",
        root.join(top).join("deeper").display()
    );
    assert_eq!(left, [line]);
    let sibling = held.join(if top == "first" { "second" } else { "first" });
    let whole = vec![
        (sibling.join("deeper"), None),
        (sibling.join("deeper/kept"), Some(b"kept".to_vec())),
        (sibling.join("kept"), Some(b"kept".to_vec())),
    ];
    let found = sibling.is_dir().then(|| entries(&sibling));
    assert_eq!(found, Some(whole), "the other directory of the root");
    assert_eq!(listed(&other.anchored()), ["moved"], "the other root");
}

#[test]
fn a_cleanup_goes_on_from_its_root_behind_a_directory_whose_walk_left_a_line() {
    let real: Mounted<'_> = &super::owner::mount_root;
    let scratch = BuildScratch::new();
    let root = scratch.path().to_owned();
    let tops = ["first", "second"];
    for top in tops {
        std::fs::create_dir_all(root.join(top).join("deep")).unwrap();
        put(&root.join(top).join("made"), b"made").unwrap();
    }
    let shallow = Walk {
        levels: 1,
        ..Walk::new()
    };
    let mut left = scratch.walked(scratch.device, real, shallow);
    left.sort();
    let depth = "below the cleanup's greatest depth";
    let lines = tops.map(|top| format!("{}: {depth}", root.join(top).join("deep").display()));
    assert_eq!(left, lines, "one line for each directory below the depth");
    for top in tops {
        let beside = absent(&root.join(top).join("made"));
        assert!(beside, "the file beside the refused directory of {top}");
        let refused = root.join(top).join("deep").is_dir();
        assert!(refused, "the refused directory of {top}");
    }
}

#[test]
fn a_walk_whose_admitted_directory_s_name_and_descriptor_take_another_directory_behind_a_deeper_mount_read_is_refused_and_keeps_both_trees()
 {
    use std::os::fd::AsRawFd;
    let rows = [
        (Walked::Removal, "state/deeper/target", Some("deeper")),
        (Walked::Removal, "state", None),
        (Walked::Creation, "fresh/below/last", Some("below")),
        (Walked::Cleanup, "", None),
    ];
    for (walked, below, third) in rows {
        let row = format!("{walked:?} of {below:?}");
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let (root, held) = (scratch.path().to_owned(), scratch.anchored());
        let tree = |top: &Path| {
            for dir in ["", "beside", "deeper", "deeper/target"] {
                std::fs::create_dir(top.join(dir)).unwrap();
                put(&top.join(dir).join("kept"), b"kept").unwrap();
            }
        };
        let name = match walked {
            Walked::Creation => "fresh",
            Walked::Removal | Walked::Cleanup => {
                tree(&held.join("state"));
                "state"
            }
        };
        let (from, to) = (held.join(name), other.anchored().join("moved"));
        let decoy = other.anchored().join("decoy");
        tree(&decoy);
        let placed = |(path, bytes): (PathBuf, Option<Vec<u8>>)| {
            (from.join(path.strip_prefix(&decoy).unwrap()), bytes)
        };
        let whole: Entries = entries(&decoy).into_iter().map(placed).collect();
        let another = BuildScratch::directory(&decoy).unwrap();
        let calls = Cell::new(0);
        let admitted = Cell::new(None);
        let stood = std::cell::RefCell::new((Entries::new(), 0));
        let trading = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            match calls.replace(calls.get() + 1) {
                1 => admitted.set(Some((dir.as_raw_fd(), dir.metadata()?.ino()))),
                2 => {
                    let (number, inode) = admitted.get().unwrap();
                    let numbered = Path::new("/proc/thread-self/fd").join(number.to_string());
                    if std::fs::metadata(numbered)?.ino() != inode {
                        let premise = "premise: the walk holds the directory of its second read";
                        return Err(std::io::Error::other(premise));
                    }
                    *stood.borrow_mut() = (entries(&from), dir.metadata()?.ino());
                    state::aside(&from, &to)?;
                    state::aside(&decoy, &from)?;
                    // SAFETY: `dup3` takes both descriptors and its flags by value. `another` is open across the call, and `number` is the descriptor of the walk's second mount read, which the premise above found open on that read's directory. On success, `number` names the decoy and the walk's `File` still owns `number`.
                    let placed =
                        unsafe { libc::dup3(another.as_raw_fd(), number, libc::O_CLOEXEC) };
                    if placed != number {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                _ => {}
            }
            Ok(mounted)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join(below), false, &trading),
            Walked::Creation => scratch.renewed_under(&root.join(below), true, &trading),
            Walked::Cleanup => scratch.walked(scratch.device, &trading, Walk::new()),
        };
        assert_eq!(calls.get(), 3, "the mount reads, {row}");
        let (stood, read) = stood.into_inner();
        let read = |entered: &&str| {
            let entered = std::fs::metadata(to.join(entered));
            entered.is_ok_and(|entered| entered.ino() == read)
        };
        let entered = ["beside", "deeper", "below"].into_iter().find(read);
        let entered = entered.unwrap_or_else(|| panic!("the directory of the third read, {row}"));
        let named = third.is_none_or(|third| third == entered);
        assert!(named, "the third read is of {entered:?}, {row}");
        let another = "the descriptor names another directory than the one admitted";
        let traded = format!("the admitted directory {name:?}: {another}");
        let line = match walked {
            Walked::Creation => format!(
                "{}: the new directory {entered:?}: {traded}",
                root.join(below).display()
            ),
            Walked::Removal | Walked::Cleanup => {
                format!("{}: {traded}", root.join(name).join(entered).display())
            }
        };
        assert_eq!(left, [line], "{row}");
        assert!(!whole.is_empty(), "premise: the decoy's tree, {row}");
        assert_eq!(entries(&from), whole, "the decoy at the name, {row}");
        let stood = stood.into_iter().map(|(path, bytes)| {
            let path = to.join(path.strip_prefix(&from).unwrap());
            (path, bytes)
        });
        let stood: Entries = stood.collect();
        assert_eq!(entries(&to), stood, "the moved tree, {row}");
        let beside = listed(&other.anchored());
        assert_eq!(beside, ["moved"], "the other root, {row}");
        assert_eq!(listed(&held), [name], "the held root, {row}");
    }
}

#[test]
fn a_walk_whose_admitted_directory_s_name_reads_as_a_mount_point_or_moves_behind_a_deeper_mount_read_is_refused_and_keeps_its_tree()
 {
    use std::os::fd::AsRawFd;
    let walks = [
        (Walked::Removal, "state/deeper/target", Some("deeper")),
        (Walked::Removal, "state", None),
        (Walked::Creation, "fresh/below/last", Some("below")),
        (Walked::Cleanup, "", None),
    ];
    let rows = walks
        .into_iter()
        .flat_map(|walk| [(walk, true), (walk, false)]);
    for ((walked, below, third), bound) in rows {
        let row = format!("{walked:?} of {below:?}, a mount at the name: {bound}");
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let (root, held) = (scratch.path().to_owned(), scratch.anchored());
        let name = match walked {
            Walked::Creation => "fresh",
            Walked::Removal | Walked::Cleanup => {
                for dir in ["", "beside", "deeper", "deeper/target"] {
                    std::fs::create_dir(held.join("state").join(dir)).unwrap();
                    put(&held.join("state").join(dir).join("kept"), b"kept").unwrap();
                }
                "state"
            }
        };
        let (from, to) = (held.join(name), other.anchored().join("moved"));
        let calls = Cell::new(0);
        let (admitted, entered) = (Cell::new(None), Cell::new(0));
        let stood = std::cell::RefCell::new(Entries::new());
        let flags = |dir: &std::fs::File, set: Option<libc::c_int>| {
            let number = dir.as_raw_fd();
            // SAFETY: `fcntl` takes the descriptor, the command and the flags by value. `F_GETFL` reads and `F_SETFL` sets the status flags of the open file description that `number` refers to.
            let flags = unsafe {
                match set {
                    Some(flags) => libc::fcntl(number, libc::F_SETFL, flags),
                    None => libc::fcntl(number, libc::F_GETFL),
                }
            };
            match flags {
                -1 => Err(std::io::Error::last_os_error()),
                flags => Ok(flags),
            }
        };
        let later = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            let read = calls.replace(calls.get() + 1);
            let inode = dir.metadata()?.ino();
            match read {
                1 => {
                    // `O_NONBLOCK` marks the admitted open file description. Duplicates share the marker. When `bound` and `read >= 2`, the reader simulates a bind mount for an unmarked descriptor with the admitted inode, representing a fresh open by name.
                    flags(dir, Some(flags(dir, None)? | libc::O_NONBLOCK))?;
                    admitted.set(Some(inode));
                }
                2 => entered.set(inode),
                _ => {}
            }
            if read == if bound { 2 } else { 3 } {
                *stood.borrow_mut() = entries(&from);
            }
            if read == 3 && !bound {
                state::aside(&from, &to)?;
                std::fs::create_dir(&from)?;
            }
            let anew = flags(dir, None)? & libc::O_NONBLOCK == 0;
            let named = admitted.get() == Some(inode) && anew;
            Ok(mounted || bound && read >= 2 && named)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join(below), false, &later),
            Walked::Creation => scratch.renewed_under(&root.join(below), true, &later),
            Walked::Cleanup => scratch.walked(scratch.device, &later, Walk::new()),
        };
        assert_eq!(calls.get(), 4, "the mount reads, {row}");
        let stands = if bound { &from } else { &to };
        let read = |entered_at: &&str| {
            let found = std::fs::metadata(stands.join(entered_at));
            found.is_ok_and(|found| found.ino() == entered.get())
        };
        let entered = ["beside", "deeper", "below"].into_iter().find(read);
        let entered = entered.unwrap_or_else(|| panic!("the directory of the third read, {row}"));
        let named = third.is_none_or(|third| third == entered);
        assert!(named, "the third read is of {entered:?}, {row}");
        let why = match bound {
            true => "a file system boundary, a mount point",
            false => "the name holds another entry than the opened directory",
        };
        let refused = format!("the admitted directory {name:?}: {why}");
        let line = match walked {
            Walked::Creation => format!(
                "{}: the new directory {entered:?}: {refused}",
                root.join(below).display()
            ),
            Walked::Removal | Walked::Cleanup => {
                format!("{}: {refused}", root.join(name).join(entered).display())
            }
        };
        assert_eq!(left, [line], "{row}");
        let stood = stood.into_inner().into_iter().map(|(path, bytes)| {
            let path = stands.join(path.strip_prefix(&from).unwrap());
            (path, bytes)
        });
        let stood: Entries = stood.collect();
        assert!(!stood.is_empty(), "premise: the tree at the read, {row}");
        assert_eq!(entries(stands), stood, "the admitted tree, {row}");
        let (beside, at_name): (&[&str], _) = match bound {
            true => (&[], stood),
            false => (&["moved"], Entries::new()),
        };
        assert_eq!(listed(&other.anchored()), beside, "the other root, {row}");
        assert_eq!(listed(&held), [name], "the held root, {row}");
        assert_eq!(entries(&from), at_name, "the tree at the name, {row}");
    }
}

#[test]
fn a_creation_on_a_chain_whose_admitted_directory_moved_is_refused_ahead_of_its_first_directory() {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let held = scratch.anchored();
    for dir in ["state", "state/deeper"] {
        std::fs::create_dir(held.join(dir)).unwrap();
    }
    let (from, to) = (held.join("state"), other.anchored().join("moved"));
    let calls = Cell::new(0);
    let moving = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        if calls.replace(calls.get() + 1) == 2 {
            state::aside(&from, &to)?;
            std::fs::create_dir(&from)?;
        }
        Ok(mounted)
    };
    let admitted = scratch.chain(scratch.device, &moving);
    let mut chain = admitted.unwrap();
    let state = BuildScratch::directory(&from).unwrap();
    let entered = chain.entered(std::ffi::OsStr::new("state"), state);
    assert_eq!(entered, Ok(()), "premise: the chain enters `state`");
    let deeper = BuildScratch::directory(&from.join("deeper")).unwrap();
    let entered = chain.entered(std::ffi::OsStr::new("deeper"), deeper);
    let another = "the name holds another entry than the opened directory";
    let moved = format!("the admitted directory \"state\": {another}");
    assert_eq!(entered, Err(moved), "premise: the third read moves `state`");
    assert!(chain.moved, "premise: the chain holds the move");
    assert_eq!(
        calls.get(),
        3,
        "premise: the mount reads ahead of the creation"
    );

    let beside = other.anchored();
    let watched = [
        to.as_path(),
        from.as_path(),
        held.as_path(),
        beside.as_path(),
    ];
    let mut created = Opens::with(&watched, libc::IN_CREATE);
    let made = BuildScratch::made_anew(&mut chain, Path::new("fresh/below"));
    assert_eq!(created.taken(), 0, "the entries made behind the refusal");
    let made = made.map_err(|error| (error.kind(), error.to_string()));
    let earlier = "an earlier check of the walk's admitted directories failed";
    let refused = format!("the new directory \"fresh\": {earlier}");
    assert_eq!(listed(&to), ["deeper"], "the moved directory");
    assert_eq!(listed(&other.anchored()), ["moved"], "the other root");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&from), nothing, "the directory at the old name");
    assert_eq!(listed(&held), ["state"], "the held root");
    assert_eq!(made, Err((std::io::ErrorKind::Other, refused)));
    assert_eq!(calls.get(), 3, "the mount reads behind the refusal");
    std::fs::create_dir(to.join("fresh")).unwrap();
    assert_ne!(
        created.taken(),
        0,
        "premise: the watch sees a directory made at the name the creation would take"
    );
}

#[test]
fn a_walk_s_removal_and_its_admission_take_one_plain_name_and_refuse_a_path_with_no_entry_opened_or_removed()
 {
    let real: Mounted<'_> = &super::owner::mount_root;
    let outer = BuildScratch::new();
    let inner = || BuildScratch::made(outer.path(), "cell-store");
    let (scratch, other) = (inner(), inner());
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    for top in [&held, &other.anchored()] {
        for dir in ["state", "state/deeper"] {
            std::fs::create_dir(top.join(dir)).unwrap();
            put(&top.join(dir).join("kept"), b"kept").unwrap();
        }
    }
    let trees = || {
        let fixtures = listed(&outer.anchored());
        (entries(&held), entries(&other.anchored()), fixtures)
    };
    let whole = trees();
    assert_eq!(whole.2.len(), 2, "premise: the case's two fixtures");
    let beside = Path::new("..").join(other.path().file_name().unwrap());
    let names = [
        PathBuf::from("state/deeper"),
        PathBuf::from("absent/below"),
        PathBuf::from(".."),
        beside.join("state"),
        beside,
        other.path().join("state"),
        PathBuf::new(),
        PathBuf::from("."),
        PathBuf::from("state/"),
    ];
    let one = Err("a walk takes one plain name at a time".to_owned());
    let beside_root = other.anchored();
    let around = outer.anchored();
    let watched = [
        held.clone(),
        held.join("state"),
        held.join("state/deeper"),
        beside_root.clone(),
        beside_root.join("state"),
        beside_root.join("state/deeper"),
        around,
    ];
    let watched: Vec<&Path> = watched.iter().map(PathBuf::as_path).collect();
    let mut touched = Opens::with(&watched, libc::IN_OPEN | libc::IN_DELETE);
    for name in &names {
        let name = name.as_os_str();
        let calls = Cell::new(0);
        let counting = |dir: &std::fs::File| {
            calls.set(calls.get() + 1);
            real(dir)
        };
        let admitted = scratch.chain(scratch.device, &counting);
        let mut chain = admitted.unwrap();
        let mut walk = Walk::new();
        touched.taken();
        let removed = walk.removed(&mut chain, name, &root.join("named"), Walk::LEVELS);
        assert_eq!(
            touched.taken(),
            0,
            "the directory opens and the removals of a removal of {name:?}"
        );
        assert_eq!(removed, one, "a removal of {name:?}");
        let lines = Vec::<String>::new();
        assert_eq!(walk.left, lines, "the lines of a removal of {name:?}");
        let named = BuildScratch::directory(&held.join(name));
        let named = named.or_else(|_| scratch.root.try_clone()).unwrap();
        touched.taken();
        assert_eq!(chain.entered(name, named), one, "an admission of {name:?}");
        assert_eq!(
            touched.taken(),
            0,
            "the directory opens of an admission of {name:?}"
        );
        let stands = (chain.below.len(), chain.moved, calls.get());
        assert_eq!(stands, (0, false, 1), "the chain and its reads, {name:?}");
        assert_eq!(trees(), whole, "both trees behind {name:?}");
    }

    let admitted = scratch.chain(scratch.device, real);
    let mut chain = admitted.unwrap();
    let state = BuildScratch::directory(&held.join("state")).unwrap();
    let plain = std::ffi::OsStr::new("state");
    assert_eq!(
        chain.entered(plain, state),
        Ok(()),
        "a plain name, admitted"
    );
    let entered: Vec<_> = chain.below.iter().map(|(name, ..)| name.clone()).collect();
    assert_eq!(entered, ["state"], "the chain behind a plain name");
    let admitted = scratch.chain(scratch.device, real);
    let (mut chain, mut walk) = (admitted.unwrap(), Walk::new());
    touched.taken();
    let removed = walk.removed(&mut chain, plain, &root.join("state"), Walk::LEVELS);
    assert_ne!(
        touched.taken(),
        0,
        "premise: the watch sees the directory opens and the removals of a plain name's removal"
    );
    assert_eq!((removed, walk.left), (Ok(()), Vec::new()), "a plain name");
    let nothing = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&held), nothing, "the held root behind a plain name");
    assert_eq!(entries(&other.anchored()), whole.1, "the other tree");
}

#[test]
fn a_walk_whose_pending_directory_s_name_and_descriptor_take_another_directory_behind_an_ancestor_s_mount_read_is_refused_and_keeps_both_directories()
 {
    use std::os::fd::AsRawFd;
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let (root, held) = (scratch.path().to_owned(), scratch.anchored());
    let (from, to) = (held.join("state/deeper"), other.anchored().join("moved"));
    let decoy = other.anchored().join("decoy");
    for dir in [&held.join("state"), &from, &decoy] {
        std::fs::create_dir(dir).unwrap();
        put(&dir.join("kept"), b"kept").unwrap();
    }
    let another = BuildScratch::directory(&decoy).unwrap();
    let calls = Cell::new(0);
    let (ancestor, pending) = (Cell::new(0), Cell::new(None));
    let trading = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        let inode = dir.metadata()?.ino();
        match calls.replace(calls.get() + 1) {
            1 => ancestor.set(inode),
            2 => pending.set(Some((dir.as_raw_fd(), inode))),
            3 => {
                let (number, child) = pending.get().unwrap();
                let numbered = Path::new("/proc/thread-self/fd").join(number.to_string());
                if inode != ancestor.get() || std::fs::metadata(numbered)?.ino() != child {
                    let premise = "premise: the fourth read is of the ancestor, and the walk holds the pending directory";
                    return Err(std::io::Error::other(premise));
                }
                state::aside(&from, &to)?;
                state::aside(&decoy, &from)?;
                // SAFETY: `another` holds the decoy open. The inode check confirms that `number` still names the pending directory. On success, `dup3` atomically replaces that descriptor with one for the decoy; the walk's `File` retains ownership of `number`.
                let placed = unsafe { libc::dup3(another.as_raw_fd(), number, libc::O_CLOEXEC) };
                if placed != number {
                    return Err(std::io::Error::last_os_error());
                }
            }
            _ => {}
        }
        Ok(mounted)
    };
    let left = scratch.renewed_under(&root.join("state/deeper"), false, &trading);
    assert_eq!(listed(&from), ["kept"], "the decoy at the pending name");
    assert_eq!(listed(&to), ["kept"], "the moved directory");
    let traded = "the descriptor names another directory than the one admitted";
    let line = format!("{}: {traded}", root.join("state/deeper").display());
    assert_eq!(left, [line]);
    assert_eq!(calls.get(), 4, "the mount reads");
    let state = listed(&held.join("state"));
    assert_eq!(state, ["deeper", "kept"], "the admitted directory");
    assert_eq!(listed(&other.anchored()), ["moved"], "the other root");
}

#[test]
fn a_walk_whose_root_or_admitted_descriptor_reaches_its_directory_through_another_mount_is_refused_and_keeps_its_tree()
 {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_walk_whose_root_or_admitted_descriptor_reaches_its_directory_through_another_mount_is_refused_and_keeps_its_tree",
    );
    let what = "a bind view of a walked directory";
    super::binding_tests::in_namespaces(id, what, viewed_through_another_mount);
}

#[derive(Debug, Clone, Copy)]
enum Rebind {
    Read(u32),
    Held { of: u32, at: u32 },
    Stored,
}

fn viewed_through_another_mount() -> Result<(), String> {
    use std::os::fd::AsRawFd;
    bind_admitted()?;
    let of_root = "the root's descriptor reaches its directory across a mount";
    let below_root = "the descriptor reaches the directory across a mount";
    let of_admitted = format!("the admitted directory \"state\": {below_root}");
    let (first, second) = (Rebind::Held { of: 0, at: 1 }, Rebind::Held { of: 1, at: 2 });
    let rows: [(Entry, Rebind, &str, &str, &str); 12] = [
        (Entry::Reset, Rebind::Read(0), "state", "", of_root),
        (Entry::Cleanup, Rebind::Read(0), "", "", of_root),
        (Entry::Sentinel, Rebind::Read(0), "fresh", "", of_root),
        (Entry::Reset, Rebind::Read(1), "state", "state", below_root),
        (Entry::Cleanup, Rebind::Read(1), "", "state", below_root),
        (Entry::Reset, Rebind::Stored, "state", "", of_root),
        (Entry::Cleanup, Rebind::Stored, "", "", of_root),
        (Entry::Sentinel, Rebind::Stored, "fresh", "", of_root),
        (Entry::Reset, first, "state", "state", of_root),
        (Entry::Cleanup, first, "", "state", of_root),
        (
            Entry::Reset,
            second,
            "state/deeper",
            "state/deeper",
            &of_admitted,
        ),
        (Entry::Cleanup, second, "", "state/deeper", &of_admitted),
    ];
    let mut unheld = Vec::new();
    for (entry, rebind, below, named, why) in rows {
        let outer = BuildScratch::new();
        let scratch = BuildScratch::made(outer.path(), "cell-store");
        let (other, root) = (BuildScratch::new(), scratch.path().to_owned());
        std::fs::create_dir_all(root.join("state/deeper")).unwrap();
        put(&root.join("state/deeper/kept"), b"kept").unwrap();
        let (rooted, at) = match rebind {
            Rebind::Read(at) => (at == 0, at),
            Rebind::Held { of, at } => (of == 0, at),
            Rebind::Stored => (true, 0),
        };
        let source = match rooted {
            true => root.clone(),
            false => root.join("state"),
        };
        let view = other.path().join("view");
        std::fs::create_dir(&view).unwrap();
        let view = View::at(&view);
        let bound = view.bind(outer.path());
        bound.unwrap_or_else(|error| panic!("the view's bind mount: {error}"));
        let viewed = (view.over).join(source.strip_prefix(outer.path()).unwrap());
        let through = BuildScratch::directory(&viewed).unwrap();
        let named_at = BuildScratch::located(&source).unwrap();
        let mount = |dir: &std::fs::File| super::device::mount_id(dir).ok();
        let same = BuildScratch::identity(&through) == BuildScratch::identity(&named_at);
        let apart = mount(&through).is_some() && mount(&through) != mount(&scratch.root);
        let inside = super::owner::mount_root(&through).ok() == Some(false);
        let premise = same && apart && inside && mount(&named_at) == mount(&scratch.root);
        let whole = Some(entries(&root));
        let rebound = |number: std::os::fd::RawFd| {
            let numbered = Path::new("/proc/thread-self/fd").join(number.to_string());
            let held = std::fs::metadata(numbered)?;
            if Ok((held.dev(), held.ino())) != BuildScratch::identity(&through) {
                let premise = "premise: the number names the directory that the view shows";
                return Err(std::io::Error::other(premise));
            }
            // SAFETY: `dup3` takes both descriptors and its flags by value, and `through` is open across the call. The check above found `number` open on the directory that `through` views. On success, `number` names that directory through the view's mount, and the `File` of the walk or of the fixture that held `number` still owns it.
            match unsafe { libc::dup3(through.as_raw_fd(), number, libc::O_CLOEXEC) } {
                placed if placed == number => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        };
        let (calls, handed) = (Cell::new(0), Cell::new(None));
        let rebinding = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            let read = calls.replace(calls.get() + 1);
            match rebind {
                Rebind::Read(at) if read == at => rebound(dir.as_raw_fd())?,
                Rebind::Held { of, .. } if read == of => handed.set(Some(dir.as_raw_fd())),
                Rebind::Held { at, .. } if read == at => rebound(handed.get().unwrap())?,
                _ => {}
            }
            Ok(mounted)
        };
        let restored = matches!(rebind, Rebind::Stored).then(|| {
            let number = scratch.root.as_raw_fd();
            let own = scratch.root.try_clone().unwrap();
            rebound(number).unwrap_or_else(|error| panic!("the stored root's rebind: {error}"));
            Rebound { number, own }
        });
        let left = match entry {
            Entry::Reset => scratch.renewed_under(&root.join(below), false, &rebinding),
            Entry::Cleanup => scratch.walked(scratch.device, &rebinding, Walk::new()),
            Entry::Sentinel => {
                let kept = kept_below_under(&scratch, Path::new(below), &rebinding);
                kept.err().into_iter().collect()
            }
        };
        drop(restored);
        let named = match named {
            "" => root.clone(),
            named => root.join(named),
        };
        let line = format!("{}: {why}", named.display());
        let tree = root.is_dir().then(|| entries(&root));
        let found = (premise, left, calls.get(), tree);
        let stood = (true, vec![line], at + 1, whole);
        let unbound = view.unbind();
        unbound.unwrap_or_else(|error| panic!("the view's unmount: {error}"));
        if found != stood {
            unheld.push(format!(
                "{entry:?} of {below:?}, {rebind:?}: the premise, the lines, the mount reads and the tree {found:?} for {stood:?}"
            ));
        }
    }
    let none = Vec::<String>::new();
    assert_eq!(unheld, none, "the rows that do not hold");
    let held = Cell::new(None);
    let failing = std::panic::AssertUnwindSafe(|| {
        let (source, other) = (BuildScratch::new(), BuildScratch::new());
        let over = other.path().join("view");
        std::fs::create_dir(&over).unwrap();
        let view = View::at(&over);
        view.bind(source.path()).unwrap();
        held.set(Some(other.path().to_owned()));
        panic!("premise: the case fails while its view is bound");
    });
    let failed = std::panic::catch_unwind(failing).is_err();
    let held = held.take().filter(|_| failed);
    let held = held.expect("premise: the panic stands behind the view's bind mount");
    assert!(
        absent(&held),
        "the fixture that holds the view's mount point, behind the panic"
    );
    let (source, other) = (BuildScratch::new(), BuildScratch::new());
    let (under, aside) = (other.path().join("under"), other.path().join("aside"));
    let over = under.join("view");
    std::fs::create_dir_all(&over).unwrap();
    let mounted = || {
        let over = BuildScratch::directory(&over);
        let mounted = over.and_then(|over| super::owner::mount_root(&over));
        mounted.map_err(|error| error.kind())
    };
    let view = View::at(&over);
    view.bind(source.path()).unwrap();
    let twice = view.bind(source.path()).map_err(|error| error.to_string());
    let holds = Err("the view holds a bind mount".to_owned());
    assert_eq!(twice, holds, "a second bind of a bound view");
    std::fs::rename(&under, &aside).unwrap();
    let unnamed = view.unbind().map_err(|error| error.kind());
    std::fs::rename(&aside, &under).unwrap();
    let lost = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        (unnamed, mounted()),
        (lost, Ok(true)),
        "premise: an unmount fails while the view's path names no entry, and the mount stands"
    );
    let again = view.unbind().map_err(|error| error.kind());
    assert_eq!(
        (again, mounted()),
        (Ok(()), Ok(false)),
        "the unmount behind the failed one, and the mounts left at the view's path"
    );
    Ok(())
}

/// If `bound` is true, `View` attempts to unmount `over` before the earlier-declared fixture drops, including during unwinding.
struct View<'p> {
    over: &'p Path,
    bound: Cell<bool>,
}

impl<'p> View<'p> {
    fn at(over: &'p Path) -> Self {
        let bound = Cell::new(false);
        Self { over, bound }
    }

    fn bind(&self, source: &Path) -> std::io::Result<()> {
        if self.bound.get() {
            return Err(std::io::Error::other("the view holds a bind mount"));
        }
        bind(source, self.over)?;
        self.bound.set(true);
        Ok(())
    }

    fn unbind(&self) -> std::io::Result<()> {
        if self.bound.get() {
            unbind(self.over)?;
            self.bound.set(false);
        }
        Ok(())
    }
}

impl Drop for View<'_> {
    fn drop(&mut self) {
        let _ = self.unbind();
    }
}

#[test]
fn a_walk_whose_directory_is_bound_at_its_vacated_name_behind_a_mount_read_is_refused_and_keeps_the_moved_tree()
 {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_walk_whose_directory_is_bound_at_its_vacated_name_behind_a_mount_read_is_refused_and_keeps_the_moved_tree",
    );
    let what = "a bind mount at a vacated name";
    super::binding_tests::in_namespaces(id, what, bound_at_the_vacated_name);
}

pub(super) fn bind(source: &Path, over: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    let (source, over) = (path(source), path(over));
    let (kind, data) = (std::ptr::null(), std::ptr::null());
    // SAFETY: `source` and `over` are NUL-terminated and outlive the call, and a bind mount accepts null type and data pointers.
    match unsafe { libc::mount(source.as_ptr(), over.as_ptr(), kind, libc::MS_BIND, data) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

pub(super) fn unbind(over: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let over = std::ffi::CString::new(over.as_os_str().as_bytes()).unwrap();
    // SAFETY: `over` is NUL-terminated and outlives the call.
    match unsafe { libc::umount2(over.as_ptr(), libc::MNT_DETACH) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

pub(super) fn bind_admitted() -> Result<(), String> {
    let probe = BuildScratch::new();
    let (source, over) = (
        probe.anchored().join("source"),
        probe.anchored().join("over"),
    );
    for dir in [&source, &over] {
        std::fs::create_dir(dir).unwrap();
    }
    match bind(&source, &over) {
        Ok(()) => unbind(&over).unwrap_or_else(|error| panic!("the probe's unmount: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err("the namespace refuses a bind mount".to_owned());
        }
        Err(error) => panic!("the probe's bind mount failed: {error}"),
    }
    Ok(())
}

/// The store admission reads each record through the real mount reader, `mount_root`, which answers for a regular file as it does for a directory. A zeroing over a store that a draw made, whose records are regular files that no mount covers, passes that reader and runs to its end.
#[test]
fn a_zeroing_over_a_drawn_store_runs_to_its_end_through_the_real_mount_reader() {
    let scratch = BuildScratch::new();
    let dir = scratch.path();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let (_lock, _) = stored(&scratch);
    let store = dir.join("soak-store");
    let records = listed(&store);
    assert!(!records.is_empty(), "premise: the draw made records");
    for record in &records {
        let name = record.to_str().expect("a record's name");
        let entry = state::unfollowed(&store, name)
            .unwrap()
            .expect("the record");
        let read = super::owner::mount_root(&entry).map_err(|error| error.kind());
        let regular = entry.metadata().unwrap().is_file();
        assert_eq!((regular, read), (true, Ok(false)), "the record {name}");
    }
    assert_eq!(zero(&mut rig, dir, &shape(), &mut || Ok(())), Ok(()));
    assert_eq!(leftovers(dir), Vec::<String>::new());
}

#[test]
fn a_file_bound_over_a_record_reads_as_a_mount_point_and_refuses_the_store_s_removal_until_it_is_unbound()
 {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::device_tests::",
        "a_file_bound_over_a_record_reads_as_a_mount_point_and_refuses_the_store_s_removal_until_it_is_unbound",
    );
    let what = "a file bound over a record of the store";
    super::binding_tests::in_namespaces(id, what, bound_over_a_record);
}

/// A regular file bound over a record stands on the record's device with the mode and the owner of a record, so the listing's reading of its metadata passes it, and an unlink of it fails. `mount_root` reads the bound record as a mount point and the record beside it as none, and the store's removal refuses with every entry standing until the file is unbound.
fn bound_over_a_record() -> Result<(), String> {
    bind_admitted()?;
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    let dir = scratch.path();
    let store = dir.join("soak-store");
    super::owner_tests::private(&store);
    for name in ["watermark", "label"] {
        put(&store.join(name), b"kept").unwrap();
    }
    let source = other.path().join("source");
    put(&source, b"another file").unwrap();
    let covered = store.join("watermark");
    let view = View::at(&covered);
    let bound = view.bind(&source);
    bound.unwrap_or_else(|error| panic!("the bind mount over the record: {error}"));
    let read = |name: &str| {
        let entry = state::unfollowed(&store, name)
            .unwrap()
            .expect("the record");
        let regular = entry.metadata().unwrap().is_file();
        (
            regular,
            super::owner::mount_root(&entry).map_err(|error| error.kind()),
        )
    };
    let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
    assert_eq!(
        (std::fs::read(&covered).unwrap(), device(&covered)),
        (b"another file".to_vec(), device(&store)),
        "premise: the record's name shows the bound file, on the store's device"
    );
    assert_eq!(read("watermark"), (true, Ok(true)), "the bound record");
    assert_eq!(read("label"), (true, Ok(false)), "the record beside it");
    let stands = entries(dir);
    let refused = Cut::new("soak-store's record watermark is a mount point");
    assert_eq!(
        remove_store(dir),
        Err(refused),
        "the removal over the mount"
    );
    assert_eq!(entries(dir), stands, "every entry behind the refusal");
    let unbound = view.unbind();
    unbound.unwrap_or_else(|error| panic!("the record's unmount: {error}"));
    assert_eq!(read("watermark"), (true, Ok(false)), "the unbound record");
    assert_eq!(remove_store(dir), Ok(()), "the removal behind the unmount");
    assert_eq!(leftovers(dir), Vec::<String>::new());
    Ok(())
}

fn bound_at_the_vacated_name() -> Result<(), String> {
    use std::os::fd::AsRawFd;
    bind_admitted()?;

    let across = "the name reaches the directory across a mount";
    let first = |name: &str| format!("{name}: {across}");
    let under = |at: &str, name: &str| format!("{at}: the admitted directory {name:?}: {across}");
    let made = "fresh/below/last";
    let new = |name: &str, why: &str| format!("{made}: the new directory {name:?}: {why}");
    let deep: &[&str] = &[
        "state/kept",
        "state/deeper/kept",
        "state/deeper/target/kept",
    ];
    let (flat, three): (&[&str], &[&str]) = (&["state/kept"], &["first/second/third/kept"]);
    let below_fresh = format!("the admitted directory \"fresh\": {across}");
    let rows: [(Walked, &str, &[&str], u32, String); 15] = [
        (
            Walked::Removal,
            "state/deeper/target",
            deep,
            1,
            first("state"),
        ),
        (
            Walked::Removal,
            "state/deeper/target",
            deep,
            2,
            under("state/deeper", "state"),
        ),
        (
            Walked::Removal,
            "state/deeper/target",
            deep,
            3,
            under("state/deeper", "state"),
        ),
        (Walked::Removal, "state", deep, 1, first("state")),
        (
            Walked::Removal,
            "state",
            deep,
            2,
            under("state/deeper", "state"),
        ),
        (
            Walked::Removal,
            "state",
            deep,
            3,
            under("state/deeper", "state"),
        ),
        (Walked::Creation, made, &[], 1, new("fresh", across)),
        (Walked::Creation, made, &[], 2, new("below", &below_fresh)),
        (Walked::Creation, made, &[], 3, new("below", &below_fresh)),
        (Walked::Cleanup, "", deep, 1, first("state")),
        (Walked::Cleanup, "", deep, 2, under("state/deeper", "state")),
        (Walked::Cleanup, "", deep, 3, under("state/deeper", "state")),
        (Walked::Removal, "state", flat, 1, first("state")),
        (Walked::Cleanup, "", flat, 1, first("state")),
        (
            Walked::Removal,
            "first/second/third",
            three,
            6,
            under("first/second/third", "first"),
        ),
    ];
    let viewed = (Walked::Removal, "state", flat, 1, first("state"));
    let rows = rows.into_iter().map(|row| (row, false));
    let mut unheld = Vec::new();
    for ((walked, below, files, at, tail), rebinds) in rows.chain([(viewed, true)]) {
        let row = format!(
            "{walked:?} of {below:?} over {files:?}, bound at read {at}, the read's descriptor rebound through the mount: {rebinds}"
        );
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        let (root, held) = (scratch.path().to_owned(), scratch.anchored());
        for file in files {
            std::fs::create_dir_all(held.join(file).parent().unwrap()).unwrap();
            put(&held.join(file), b"kept").unwrap();
        }
        let name = match files.first() {
            Some(file) => Path::new(file).iter().next().unwrap().to_str().unwrap(),
            None => "fresh",
        };
        let (from, to) = (held.join(name), other.anchored().join("moved"));
        let (calls, view) = (Cell::new(0), View::at(&from));
        let stood = std::cell::RefCell::new(Entries::new());
        let binding = |dir: &std::fs::File| {
            let mounted = super::owner::mount_root(dir)?;
            if calls.replace(calls.get() + 1) == at {
                *stood.borrow_mut() = entries(&from);
                state::aside(&from, &to)?;
                std::fs::create_dir(&from)?;
                view.bind(&to)?;
                if rebinds {
                    let (through, number) = (BuildScratch::directory(&from)?, dir.as_raw_fd());
                    // SAFETY: `through` holds the bound directory open through the mount. On success, `dup3` atomically replaces `dir`'s descriptor with that view; the walk's `File` retains ownership of `number`.
                    let placed =
                        unsafe { libc::dup3(through.as_raw_fd(), number, libc::O_CLOEXEC) };
                    if placed != number {
                        return Err(std::io::Error::last_os_error());
                    }
                }
            }
            Ok(mounted)
        };
        let left = match walked {
            Walked::Removal => scratch.renewed_under(&root.join(below), false, &binding),
            Walked::Creation => scratch.renewed_under(&root.join(below), true, &binding),
            Walked::Cleanup => scratch.walked(scratch.device, &binding, Walk::new()),
        };
        assert!(
            view.bound.get(),
            "premise: the reader bound the directory, {row}: {left:?}"
        );
        let unbound = view.unbind();
        unbound.unwrap_or_else(|error| panic!("the unmount, {row}: {error}"));
        let line = format!("{}/{tail}", root.display());
        let stood = stood.into_inner().into_iter().map(|(path, bytes)| {
            let path = to.join(path.strip_prefix(&from).unwrap());
            (path, bytes)
        });
        let stood: Entries = stood.collect();
        let names = |names: &[&str]| -> Vec<std::ffi::OsString> {
            names.iter().map(std::ffi::OsString::from).collect()
        };
        let found = (entries(&to), left, calls.get());
        let around = (listed(&from), listed(&other.anchored()), listed(&held));
        let whole = (names(&[]), names(&["moved"]), names(&[name]));
        if found != (stood.clone(), vec![line.clone()], at + 1) || around != whole {
            let named = |tree: &Entries| -> Vec<PathBuf> {
                let below = |(path, _): &(PathBuf, _)| path.strip_prefix(&to).unwrap().to_owned();
                tree.iter().map(below).collect()
            };
            let (tree, left, reads) = found;
            unheld.push(format!(
                "{row}: the moved tree {:?} for {:?}, the lines {left:?} for {line:?}, {reads} mount reads for {}, and around it {around:?} for {whole:?}",
                named(&tree),
                named(&stood),
                at + 1
            ));
        }
    }
    let none = Vec::<String>::new();
    assert_eq!(unheld, none, "the rows that do not hold");
    Ok(())
}

#[test]
fn a_cleanup_whose_descriptor_names_another_directory_behind_its_mount_read_is_refused_and_empties_neither_tree()
 {
    let rebound = "the descriptor names another directory behind its mount read";
    for at in [0, 1] {
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        for held in [&scratch, &other] {
            std::fs::create_dir(held.anchored().join("below")).unwrap();
            put(&held.anchored().join("below/kept"), b"kept").unwrap();
        }
        let root = scratch.path().to_owned();
        let kept = |held: &BuildScratch| {
            let kept = std::fs::read_to_string(held.anchored().join("below/kept"));
            (listed(&held.anchored()), kept.ok())
        };
        let whole = (
            vec![std::ffi::OsString::from("below")],
            Some("kept".to_owned()),
        );
        let elsewhere = BuildScratch::directory(&other.anchored().join("below")).unwrap();
        let (to, line) = match at {
            0 => (
                &other.root,
                format!(
                    "{}: the root's descriptor names another directory",
                    root.display()
                ),
            ),
            _ => (
                &elsewhere,
                format!("{}: {rebound}", root.join("below").display()),
            ),
        };
        let calls = Cell::new(0);
        // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `to`'s directory.
        let swapped = unsafe { swapping(to, at, &calls) };
        let left = scratch.walked(scratch.device, &swapped, Walk::new());
        assert_eq!(kept(&other), whole, "the other directory's tree, read {at}");
        assert_eq!(
            kept(&scratch),
            whole,
            "the held directory's tree, read {at}"
        );
        assert_eq!(left, [line], "read {at}");
        let reads = calls.get();
        assert_eq!(
            reads,
            at + 1,
            "the mount reads of a refused cleanup, read {at}"
        );
        drop(scratch);
        assert!(
            absent(&root),
            "the fixture's name behind the drop, read {at}"
        );
        let behind = kept(&other);
        assert_eq!(
            behind, whole,
            "the other directory's tree behind the drop, read {at}"
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    Reset,
    Cleanup,
    Sentinel,
}

/// When the reader rebinds its descriptor to `other.root` during the root's mount read, `scratch.root` must still name `scratch`'s original directory.
#[test]
fn a_reader_that_rebinds_the_root_it_is_handed_leaves_the_stored_root_of_each_entry_point_on_the_held_directory()
 {
    let mut unheld = Vec::new();
    for entry in [Entry::Reset, Entry::Cleanup, Entry::Sentinel] {
        let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
        for held in [&scratch, &other] {
            std::fs::create_dir(held.path().join("state")).unwrap();
            put(&held.path().join("state/kept"), b"kept").unwrap();
        }
        let root = scratch.path().to_owned();
        let trees = || (entries(scratch.path()), entries(other.path()));
        let whole = trees();
        let calls = Cell::new(0);
        // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `other`'s root.
        let swapped = unsafe { swapping(&other.root, 0, &calls) };
        let left = match entry {
            Entry::Reset => scratch.renewed_under(&root.join("state"), false, &swapped),
            Entry::Cleanup => scratch.walked(scratch.device, &swapped, Walk::new()),
            Entry::Sentinel => {
                let kept = kept_below_under(&scratch, Path::new("fresh"), &swapped);
                kept.err().into_iter().collect()
            }
        };
        let stored = BuildScratch::identity(&scratch.root);
        let another = format!(
            "{}: the root's descriptor names another directory",
            root.display()
        );
        let found = (stored, left, calls.get(), trees());
        let held = (Ok((scratch.device, scratch.inode)), vec![another], 1, whole);
        if found != held {
            unheld.push(format!(
                "{entry:?}: the stored root's directory, the lines, the mount reads and both trees {found:?} for {held:?}"
            ));
        }
    }
    let none = Vec::<String>::new();
    assert_eq!(unheld, none, "the entry points that do not hold");
}

#[test]
fn a_build_scratch_whose_descriptor_names_another_directory_behind_its_first_mount_read_is_refused()
{
    let (aside, other) = (BuildScratch::new(), BuildScratch::new());
    put(&other.anchored().join("kept"), b"kept").unwrap();
    let calls = Cell::new(0);
    // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `other`'s root.
    let swapped = unsafe { swapping(&other.root, 0, &calls) };
    let refused = BuildScratch::under(aside.path(), "cell-store", &swapped).map(drop);
    let refused = refused.err().unwrap_or_default();
    let made = format!("{}/cell-store-", aside.path().display());
    let another = ": the root's descriptor names another directory";
    assert!(
        refused.starts_with(&made) && refused.ends_with(another),
        "the refusal of the rebound root: {refused:?}"
    );
    assert_eq!(listed(other.path()), ["kept"], "the other directory's tree");
    let nothing = Vec::<std::ffi::OsString>::new();
    let beside = listed(aside.path());
    assert_eq!(beside, nothing, "the directory the refused fixture made");
    assert_eq!(calls.get(), 1, "the mount reads of a refused fixture");
}

#[test]
fn a_state_directory_that_reads_as_a_mount_point_or_whose_mount_state_is_unread_is_refused() {
    let scratch = BuildScratch::new();
    let state = scratch.anchored().join("state");
    std::fs::create_dir(&state).unwrap();
    let state_at = std::fs::metadata(&state).unwrap().ino();
    let of_state = |dir: &std::fs::File| dir.metadata().map(|meta| meta.ino() == state_at);
    let unread = |dir: &std::fs::File| match of_state(dir)? {
        true => Err(std::io::Error::other("scripted")),
        false => Ok(false),
    };
    let rows: [(Mounted<'_>, &str); 2] = [
        (&of_state, "a file system boundary, a mount point"),
        (&unread, "the mount state is unread: scripted"),
    ];
    for (mounted, why) in rows {
        let held = scratch.state_held_under(mounted);
        let refused = held.map(drop).map_err(|error| error.to_string());
        assert_eq!(refused, Err(why.to_owned()), "the opened state directory");
    }
    let held = scratch.state_held_under(&|_| Ok(false)).unwrap();
    assert_eq!(
        held.metadata().unwrap().ino(),
        state_at,
        "an admitted state"
    );
    let written = scratch.with_state(|dir| put(&dir.join("own"), b"made"));
    assert!(matches!(written, Ok(Ok(()))), "{written:?}");
    assert_eq!(listed(&state), ["own"], "the write under the real reader");
}

#[test]
fn a_state_directory_whose_descriptor_names_another_directory_behind_its_mount_read_is_refused() {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    for name in ["state", "sibling"] {
        std::fs::create_dir(scratch.anchored().join(name)).unwrap();
    }
    std::fs::create_dir(other.anchored().join("state")).unwrap();
    let rows = [
        ("another fixture's state", other.anchored().join("state")),
        ("a sibling of the state", scratch.anchored().join("sibling")),
    ];
    for (what, path) in rows {
        let to = BuildScratch::directory(&path).unwrap();
        let calls = Cell::new(0);
        // SAFETY: The case permits subsequent uses of any descriptor rebound by `swapping` to access `to`'s directory.
        let swapped = unsafe { swapping(&to, 0, &calls) };
        let held = scratch.state_held_under(&swapped);
        let refused = held.map(drop).map_err(|error| error.to_string());
        let behind = "the descriptor names another directory behind its mount read";
        assert_eq!(refused, Err(behind.to_owned()), "{what}");
        let reads = calls.get();
        assert_eq!(
            reads, 1,
            "the mount reads of a refused state directory, {what}"
        );
    }
}

#[test]
fn a_state_directory_renamed_below_another_root_behind_its_mount_read_is_refused() {
    let (scratch, other) = (BuildScratch::new(), BuildScratch::new());
    std::fs::create_dir(scratch.anchored().join("state")).unwrap();
    let moved = other.anchored().join("moved");
    let renamed = |dir: &std::fs::File| {
        let mounted = super::owner::mount_root(dir)?;
        state::aside(&scratch.anchored().join("state"), &moved)?;
        Ok(mounted)
    };
    let held = scratch.state_held_under(&renamed);
    let refused = held.map(drop).map_err(|error| error.to_string());
    let parent = format!(
        "the opened state directory's parent is device {} inode {}, and the fixture holds device {} inode {}",
        other.device, other.inode, scratch.device, scratch.inode
    );
    assert_eq!(
        refused,
        Err(parent),
        "the state directory below another root"
    );
    assert_eq!(listed(&other.anchored()), ["moved"], "the other root");
}

#[test]
fn a_held_path_admits_the_canonical_spelling_its_fixture_read_at_its_making() {
    use std::os::unix::fs::symlink;
    let aside = BuildScratch::new();
    let (real, other) = (aside.path().join("real"), aside.path().join("other"));
    let linked = aside.path().join("linked");
    std::fs::create_dir(aside.held_at(&real)).unwrap();
    std::fs::create_dir(aside.held_at(&other)).unwrap();
    symlink(&real, aside.held_at(&linked)).unwrap();
    let scratch = BuildScratch::made(&linked, "cell-store");
    let name = scratch.path().file_name().unwrap();
    let canonical = std::fs::canonicalize(&real).unwrap().join(name);
    assert_ne!(canonical, scratch.path(), "premise: the two spellings");
    let into = scratch.anchored().join("into");
    assert_eq!(scratch.held_at(&canonical.join("into")), into);
    assert_eq!(scratch.held_at(&scratch.path().join("into")), into);
    std::fs::remove_file(aside.held_at(&linked)).unwrap();
    symlink(&other, aside.held_at(&linked)).unwrap();
    assert!(absent(scratch.path()), "premise: the name leads elsewhere");
    assert_eq!(scratch.held_at(&canonical.join("into")), into);
    std::fs::remove_file(aside.held_at(&linked)).unwrap();
    symlink(&real, aside.held_at(&linked)).unwrap();
}
