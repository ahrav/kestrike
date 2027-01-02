//! One path, resolved and held to the entry the kernel found at its spelling.

use std::io;
use std::path::{Path, PathBuf};

/// Why [`bound`] gives no path.
#[derive(Debug)]
pub(crate) enum Unbound {
    /// The lookup of the path as spelled failed with this error, or the resolution behind it
    /// did.
    Unresolved(io::Error),
    /// The resolution gave this path, whose lookup failed with this error.
    Unseen(PathBuf, io::Error),
    /// The resolution gave this path, which names another entry than the lookup of the spelling
    /// found.
    Another(PathBuf),
}

/// `bound` looks `spelled` up with `look`, resolves it with `canonicalize`, looks the resolved
/// path up and holds the two entries to one identity, the first member `look` gives. It returns
/// the resolved path with the second member of that path's look.
///
/// `look` asks the kernel, which walks every component of the spelled path, so `file/../empty`
/// fails the first lookup with `ENOTDIR` before `canonicalize` runs. Where `canonicalize`
/// simplifies `file/../empty` lexically, it looks up the sibling `empty` alone. `canonicalize`
/// resolves link text, but the kernel follows `/proc/<pid>/root` into the named process's
/// filesystem view, and a link can move between the lookup and the resolution, so a spelling
/// can name another entry than the resolved path.
///
/// The close-out calls it for the hardware manifest's path, with the device and the inode as
/// the identity, and the word `prefix` of the tool `native-install` for PREFIX, with the mount
/// ID beside them.
pub(crate) fn bound<I: PartialEq, T>(
    spelled: &Path,
    look: impl Fn(&Path) -> io::Result<(I, T)>,
    canonicalize: impl FnOnce(&Path) -> io::Result<PathBuf>,
) -> Result<(PathBuf, T), Unbound> {
    let (found, _) = look(spelled).map_err(Unbound::Unresolved)?;
    let real = canonicalize(spelled).map_err(Unbound::Unresolved)?;
    match look(&real) {
        Ok((identity, seen)) if identity == found => Ok((real, seen)),
        Ok(_) => Err(Unbound::Another(real)),
        Err(error) => Err(Unbound::Unseen(real, error)),
    }
}
