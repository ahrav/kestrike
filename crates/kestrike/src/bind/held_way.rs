//! [`Way`] is an entry of one of the kernel's own file systems, held with every object that its lookup passes
//! below its base.
//!
//! - HELD-WAY: [`Host::way`] looks each name up in a directory it holds, through a descriptor opened
//!   `O_PATH | O_NOFOLLOW`, and a [`Way`] keeps each object so reached for its own life: every directory, every
//!   link and the end. A link is read through the link's own descriptor, and its text is walked from the held
//!   directory the link stands in. The walk never stands above its base: a `..` that would step there and an
//!   absolute text end it with an error. Each object of a way was therefore reached from the held base by names
//!   looked up in held directories, and the mount ID read from an object's descriptor stays that mount's while
//!   the way lives, since an open descriptor keeps its mount.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use super::held_directory::{Place, entry_of, link_target};
use super::host::Host;
use super::identity::{LINKS_FOLLOWED, opened_by, place_link};

/// Where the walk of a [`Way`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// At the object the entry names.
    Object,
    /// At a name of the entry's own path that the held directory above it lacks. Every object down to that
    /// directory is part of the way, so a caller that holds the way to a mount holds the directory that lacks
    /// the name.
    Absent,
    /// At a name of a link's text that the held directory above it lacks, or at a link with an empty text: the
    /// entry's lookup ended at no object, as under a link with no target.
    Dangling,
}

/// One object of a [`Way`] and the ID of the mount it stands on, read from its descriptor. `None` stands for an
/// object of a test's fixture that its case states no mount for: a fixture makes no mount.
struct Kept {
    object: File,
    mount: Option<u64>,
}

/// An entry held from its base down (HELD-WAY).
pub(super) struct Way {
    base: Kept,
    /// The device and the inode of the held base.
    directory: (u64, u64),
    below: Vec<Kept>,
    /// The index in `below` of the object the walk stood at when it ended, and `None` for the base.
    at: Option<usize>,
    /// The names that lead from the base to the object the walk stood at when it ended, each link on the way
    /// taken by its text.
    place: PathBuf,
    end: End,
}

impl Way {
    /// The device and the inode of the held base, and the ID of the mount it stands on.
    pub(super) fn base(&self) -> ((u64, u64), Option<u64>) {
        (self.directory, self.base.mount)
    }

    /// The ID of the mount of each object the way holds below its base, in the order the walk reached them.
    pub(super) fn below(&self) -> impl Iterator<Item = Option<u64>> + '_ {
        self.below.iter().map(|kept| kept.mount)
    }

    pub(super) fn end(&self) -> End {
        self.end
    }

    /// The object the walk stood at when it ended, as the ID of the mount it stands on and the names that lead
    /// to it from the base, each link on the way taken by its text. For a way that ended at an
    /// [absent name](End::Absent) that object is the held directory that lacks the name.
    pub(super) fn stood_at(&self) -> (Option<u64>, &Path) {
        let mount = self.at.map_or(self.base.mount, |at| self.below[at].mount);
        (mount, &self.place)
    }

    /// The object the walk stood at when it ended: the object the entry names, for a way that ended at
    /// [one](End::Object). The way's other objects are let go.
    pub(super) fn into_object(mut self) -> File {
        match self.at {
            Some(at) => self.below.swap_remove(at).object,
            None => self.base.object,
        }
    }
}

/// One step of a walk that is still to take.
enum Step {
    /// A `..`.
    Up,
    Down(OsString),
}

/// The ID of the mount that `held` stands on, by the `statx` of the descriptor.
fn stood(held: &File) -> io::Result<Option<u64>> {
    Ok(Some(Place::of(held)?.mount))
}

/// Puts the steps of `path`, which is not absolute, ahead of every step in `pending`, which holds the steps to
/// take last first. `own` marks the names of the entry's own path, as against those of a link's text.
fn ahead(pending: &mut Vec<(Step, bool)>, path: &Path, own: bool) {
    for component in path.components().rev() {
        match component {
            Component::ParentDir => pending.push((Step::Up, own)),
            Component::Normal(name) => pending.push((Step::Down(name.to_owned()), own)),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
}

impl Host {
    /// Walks `below`, the path of an entry below `base`, from a descriptor of `base` as spelled, and holds every
    /// object on the way (HELD-WAY). `base` is opened with its links followed, but for a link of `proc` that
    /// leads to a held place and not along its text, as a process's `root` does: the open refuses one. With
    /// `tasks`, for a base that is a `proc`, a [task's place link](place_link) below the base is refused where
    /// the walk meets it, ahead of its text.
    ///
    /// The walk ends at the first name its held directory lacks, and says whether that name was the entry's
    /// own. It follows at most [`LINKS_FOLLOWED`] links.
    ///
    /// # Errors
    ///
    /// The error of an open, of a `statx` or of a link's read. An error of kind `Other` where a step would put
    /// the walk above `base`, where a link's text is absolute and where the walk meets a task's place link.
    /// `ELOOP` at one link more than [`LINKS_FOLLOWED`], and `ENOTDIR` for a name or a `..` behind an object
    /// that is no directory. A name the held directory lacks is no error: the way [ends](End) there.
    pub(super) fn way(&self, base: &Path, below: &Path, tasks: bool) -> io::Result<Way> {
        let left = || io::Error::other("the entry's lookup leaves its base");
        let held = opened_by(None, base, libc::RESOLVE_NO_MAGICLINKS)?;
        let found = held.metadata()?;
        #[cfg(not(test))]
        let mount = stood(&held)?;
        #[cfg(test)]
        let mount = self.stated(base, &held)?;
        let mut way = Way {
            base: Kept {
                object: held,
                mount,
            },
            directory: (found.dev(), found.ino()),
            below: Vec::new(),
            at: None,
            place: PathBuf::new(),
            end: End::Object,
        };
        // The held directories the walk stands below, as indices of `way.below` from the base down. `way.place`
        // holds the names that lead to the one it stands in.
        let mut above = Vec::new();
        // Whether the walk stands at an object that is no directory.
        let mut ended = false;
        let (mut pending, mut links) = (Vec::new(), 0);
        ahead(&mut pending, below, true);
        while let Some((step, own)) = pending.pop() {
            if ended {
                return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
            }
            let name = match step {
                Step::Up => {
                    // A parent step leads to the directory held above, and never above the base.
                    if above.pop().is_none() {
                        return Err(left());
                    }
                    way.place.pop();
                    way.at = above.last().copied();
                    continue;
                }
                Step::Down(name) => name,
            };
            let directory = way.at.map_or(&way.base.object, |at| &way.below[at].object);
            let pin = match entry_of(directory, &name, libc::O_PATH | libc::O_NOFOLLOW) {
                Ok(pin) => pin,
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
                    way.end = if own { End::Absent } else { End::Dangling };
                    return Ok(way);
                }
                Err(unread) => return Err(unread),
            };
            way.place.push(&name);
            let kind = pin.metadata()?.file_type();
            #[cfg(not(test))]
            let mount = stood(&pin)?;
            #[cfg(test)]
            let mount = self.kept(&base.join(&way.place), &pin)?;
            way.below.push(Kept { object: pin, mount });
            let kept = way.below.len() - 1;
            if kind.is_dir() {
                above.push(kept);
                way.at = Some(kept);
                continue;
            }
            if !kind.is_symlink() {
                (way.at, ended) = (Some(kept), true);
                continue;
            }
            if tasks && place_link(&way.place) {
                return Err(left());
            }
            links += 1;
            if links > LINKS_FOLLOWED {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            let text = link_target(&way.below[kept].object)?;
            // The link's names start in the directory the link stands in.
            way.place.pop();
            if text.as_os_str().is_empty() {
                way.end = End::Dangling;
                return Ok(way);
            }
            if text.is_absolute() {
                // The kernel writes no absolute text into `sysfs`, and a link of `proc` with one leads to a
                // held place and not along its text.
                #[cfg(test)]
                let from_base = self.fixture_text(base, &text);
                #[cfg(not(test))]
                let from_base: Option<PathBuf> = None;
                let from_base = from_base.ok_or_else(left)?;
                above.clear();
                way.place.clear();
                way.at = None;
                ahead(&mut pending, &from_base, false);
            } else {
                ahead(&mut pending, &text, false);
            }
        }
        Ok(way)
    }
}

#[cfg(test)]
type Stated = Box<dyn FnMut(&Path) -> Option<u64>>;

#[cfg(test)]
type Act = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    /// What a case states of the mounts under a fixture, for the ways taken on its thread: the ID of the mount
    /// that the object at a path stands on, and `None` for an object it states nothing for. The path is the
    /// base as the host spells it, or that base joined with the names that lead to the object below it.
    pub(super) static STOOD: std::cell::RefCell<Option<Stated>> = const { std::cell::RefCell::new(None) };
    /// Runs on the calling thread behind each object a way holds below its base, on any host, with the
    /// object's path as [`STOOD`] names it.
    pub(super) static KEPT: std::cell::RefCell<Option<Act>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
impl Host {
    /// Whether this is a test host over a fixture, whose tree stands on no mount of its own.
    fn over_fixture(&self) -> bool {
        self.file_nodes || self.root != Path::new("/")
    }

    /// The mount of the object `held` holds at `path`: the ID its descriptor gives on the running host, and
    /// what the case [states](STOOD) of the path on a test host over a fixture, where no mount is read.
    fn stated(&self, path: &Path, held: &File) -> io::Result<Option<u64>> {
        if !self.over_fixture() {
            return stood(held);
        }
        Ok(STOOD.with_borrow_mut(|stated| stated.as_mut().and_then(|stated| stated(path))))
    }

    /// [`stated`](Self::stated) for an object the walk has just taken hold of, behind the case's
    /// [act](KEPT) at that hold.
    fn kept(&self, path: &Path, held: &File) -> io::Result<Option<u64>> {
        KEPT.with_borrow_mut(|act| act.iter_mut().for_each(|act| act(path)));
        self.stated(path, held)
    }

    /// The names below `base` that `text`, a link's absolute text, spells, on a test host over a fixture:
    /// a fixture writes a link of its `sysfs` with the absolute path of its target, which lies below the
    /// fixture's own base, where the kernel writes a relative text. `None` on the running host and for a
    /// text that spells no place below `base`, under its spelling or its canonical name.
    fn fixture_text(&self, base: &Path, text: &Path) -> Option<PathBuf> {
        if !self.over_fixture() {
            return None;
        }
        let canonical = std::fs::canonicalize(base).ok();
        let below = (text.strip_prefix(base).ok())
            .or_else(|| text.strip_prefix(canonical.as_deref()?).ok())?;
        Some(below.to_owned())
    }
}
