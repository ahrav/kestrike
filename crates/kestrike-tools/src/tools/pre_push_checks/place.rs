//! The directories a row that runs Cargo trusts for its worktree and its build.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ownership::{PathError, SHARED, TOOLCHAIN_FILES, traversed};
use crate::text::Text;

use super::shown;

#[cfg(test)]
#[path = "place_tests.rs"]
mod tests;

const OTHERS: u32 = 0o002;
const GROUP: u32 = 0o020;

/// Why [`Place::faults`] names a path. Each variant has its own clause in [`sentence`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// [`Stand::Outside`] or [`Stand::Own`]: another user owns the path, or its mode has a [`SHARED`]
    /// bit. Root may own a directory at [`Stand::Outside`].
    Foreign,
    /// At or below the checkout's top: another user, root included, owns the path.
    Owned,
    /// The checkout's top has the write bit for other users.
    Others,
    /// Below the checkout's top: the path has a [`SHARED`] bit that the top's mode lacks.
    Wider,
    /// Below the checkout's top: a directory whose group differs from the top's, or an entry with the
    /// group write bit whose group differs from the top's.
    Grouped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    pub(super) owner: u32,
    pub(super) group: u32,
    pub(super) mode: u32,
}

impl From<&fs::Metadata> for Facts {
    fn from(found: &fs::Metadata) -> Self {
        Self {
            owner: found.uid(),
            group: found.gid(),
            mode: found.mode(),
        }
    }
}

/// Where a judged directory stands relative to the checkout's resolved top, which selects its rule in
/// [`directory`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stand {
    Top,
    /// The worktree's parent, below the top. The tool makes it with mode 0700.
    Own,
    /// Any other directory below the top, `target` and the build directory among them.
    Below,
    /// A directory above the top, or one that a link leads to outside the checkout.
    Outside,
}

pub(super) fn directory(stand: Stand, found: Facts, top: Facts, user: u32) -> Option<Fault> {
    match stand {
        Stand::Top if found.owner != user => Some(Fault::Owned),
        Stand::Top => (found.mode & OTHERS != 0).then_some(Fault::Others),
        Stand::Own => (found.owner != user || found.mode & SHARED != 0).then_some(Fault::Foreign),
        Stand::Below if found.owner != user => Some(Fault::Owned),
        Stand::Below if found.mode & SHARED & !top.mode != 0 => Some(Fault::Wider),
        Stand::Below => (found.group != top.group).then_some(Fault::Grouped),
        Stand::Outside => (![user, 0].contains(&found.owner) || found.mode & SHARED != 0)
            .then_some(Fault::Foreign),
    }
}

/// `link` holds the facts of the entry's `lstat` and `target` those of its `stat`; `stand` classifies
/// the entry's parent directory. At [`Stand::Outside`], the pushing user must own both the link and its
/// target, and the target's [`SHARED`] bits must be clear. At or below the top, the target's [`SHARED`]
/// bits must be a subset of the top's.
pub(super) fn entry(
    stand: Stand,
    link: Facts,
    target: Facts,
    top: Facts,
    user: u32,
) -> Option<Fault> {
    let owned = link.owner == user && target.owner == user;
    if stand == Stand::Outside {
        return (!owned || target.mode & SHARED != 0).then_some(Fault::Foreign);
    }
    if !owned {
        Some(Fault::Owned)
    } else if target.mode & SHARED & !top.mode != 0 {
        Some(Fault::Wider)
    } else {
        (target.mode & GROUP != 0 && target.group != top.group).then_some(Fault::Grouped)
    }
}

fn absent(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}

pub(super) struct Place {
    top: PathBuf,
    parent: PathBuf,
    build: PathBuf,
    tree: PathBuf,
    target: PathBuf,
}

impl Place {
    /// # Errors
    ///
    /// `read` returns a `PathError` identifying the first path whose resolution fails: `top`,
    /// `tree.parent().unwrap_or(tree)`, or `target`, in that order.
    pub(super) fn read(top: &Path, tree: &Path, target: &Path) -> Result<Self, PathError> {
        let resolved =
            |path: &Path| crate::paths::resolve(path).map_err(|error| PathError::new(path, error));
        Ok(Self {
            top: resolved(top)?,
            parent: resolved(tree.parent().unwrap_or(tree))?,
            build: resolved(target)?,
            tree: tree.to_path_buf(),
            target: target.to_path_buf(),
        })
    }

    pub(super) fn top(&self) -> &Path {
        &self.top
    }

    pub(super) fn lineage(&self) -> impl Iterator<Item = &Path> {
        self.parent.ancestors()
    }

    pub(super) fn build(&self) -> &Path {
        &self.build
    }

    pub(super) fn nested(&self) -> bool {
        self.parent.starts_with(&self.build)
    }

    fn stand(&self, at: &Path) -> Stand {
        if at == self.top {
            Stand::Top
        } else if !at.starts_with(&self.top) {
            Stand::Outside
        } else if at == self.parent {
            Stand::Own
        } else {
            Stand::Below
        }
    }

    pub(super) fn faults(&self, user: u32) -> Result<Vec<(PathBuf, Fault)>, PathError> {
        let top = fs::metadata(&self.top).map_err(|error| PathError::new(&self.top, error))?;
        let top = Facts::from(&top);
        let mut directories: Vec<PathBuf> = Vec::new();
        let routes = [
            traversed(&self.tree)?,
            traversed(&self.target.join("entry"))?,
        ];
        let named = routes.iter().flatten().map(PathBuf::as_path);
        for at in self.lineage().chain(self.build.ancestors()).chain(named) {
            if !directories.iter().any(|seen| seen == at) {
                directories.push(at.to_path_buf());
            }
        }
        let mut found = Vec::new();
        for at in directories {
            if let Some(fault) = self.judged(&at, top, user)? {
                found.push((at, fault));
            }
        }
        for at in self.lineage() {
            for name in TOOLCHAIN_FILES {
                let entry = at.join(name);
                let link = match fs::symlink_metadata(&entry) {
                    Ok(link) => Facts::from(&link),
                    Err(error) if absent(&error) => continue,
                    Err(error) => return Err(PathError::new(&entry, error)),
                };
                let fault = match fs::metadata(&entry) {
                    Err(_) => Some(Fault::Foreign),
                    Ok(target) => {
                        match self::entry(self.stand(at), link, (&target).into(), top, user) {
                            Some(fault) => Some(fault),
                            None => self.reached(&entry, top, user)?,
                        }
                    }
                };
                if let Some(fault) = fault {
                    found.push((entry, fault));
                }
            }
        }
        Ok(found)
    }

    fn judged(&self, at: &Path, top: Facts, user: u32) -> Result<Option<Fault>, PathError> {
        match fs::metadata(at) {
            Ok(found) => Ok(directory(self.stand(at), (&found).into(), top, user)),
            Err(error) if absent(&error) => Ok(None),
            Err(error) => Err(PathError::new(at, error)),
        }
    }

    fn reached(&self, entry: &Path, top: Facts, user: u32) -> Result<Option<Fault>, PathError> {
        for at in traversed(entry)? {
            if let Some(fault) = self.judged(&at, top, user)? {
                return Ok(Some(fault));
            }
        }
        Ok(None)
    }
}

pub(super) fn sentence(top: &Path, faults: &[(PathBuf, Fault)]) -> Option<String> {
    let top = shown(top);
    let named = |kind: Fault| {
        let paths: Vec<Text> = faults
            .iter()
            .filter(|(_, fault)| *fault == kind)
            .map(|(path, _)| shown(path))
            .collect();
        (!paths.is_empty()).then(|| Text::join(", ", &paths))
    };
    let clauses = [
        named(Fault::Foreign).map(|paths| {
            format!(
                "another user owns or can write {paths}, and so can configure Cargo or rustup in \
                 the tip's worktree or replace its build; clear the group and other write bits of \
                 each named path that you own, or push from a checkout below directories that only \
                 you can write"
            )
        }),
        named(Fault::Owned).map(|paths| {
            format!(
                "another user owns {paths}, each the checkout's top {top} or an entry below it; \
                 push from a checkout whose top, target directories and Cargo and rustup entries \
                 are your own"
            )
        }),
        named(Fault::Others).map(|paths| {
            format!(
                "every user can write the checkout's top {paths}; clear its write bit for other \
                 users"
            )
        }),
        named(Fault::Wider).map(|paths| {
            format!(
                "its group or other users can write {paths}, and the checkout's top {top} gives \
                 them no such access; clear the write bits that the top lacks from each named path"
            )
        }),
        named(Fault::Grouped).map(|paths| {
            format!(
                "another group than that of the checkout's top {top} holds {paths}; give each \
                 named path the top's group"
            )
        }),
    ];
    let clauses: Vec<String> = clauses.into_iter().flatten().collect();
    (!clauses.is_empty()).then(|| clauses.join("; also, "))
}
