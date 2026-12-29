//! [`ceiling`] ends Git's search for a repository at the checkout's top.

use std::path::{Path, PathBuf};

use crate::environ::{self, Environ};
use crate::git;
#[cfg(target_os = "linux")]
pub(crate) use crate::kani::top::{
    CEILING, LEVEL, apart, bounded, ceiling, named, refusal, unredirected,
};
use crate::paths;
#[cfg(not(target_os = "linux"))]
pub(crate) use pinned::{CEILING, LEVEL, apart, bounded, ceiling, named, refusal, unredirected};

/// Git reads objects from each directory this variable lists, beside the repository's own
/// object store.
pub(crate) const ALTERNATES: &str = "GIT_ALTERNATE_OBJECT_DIRECTORIES";

#[cfg(not(target_os = "linux"))]
#[expect(dead_code)]
#[path = "../../kani/top.rs"]
mod pinned;

pub(crate) struct Launch {
    top: PathBuf,
    here: PathBuf,
    held: Option<PathBuf>,
    unbounded: Option<String>,
    orphan: bool,
    environ: Environ,
    given: Environ,
}

impl Launch {
    pub(crate) fn new(top: &Path, environ: Environ) -> Result<Self, String> {
        let here = std::env::current_dir()
            .map_err(|error| format!("the working directory cannot be read: {error}"))?;
        Self::at(top, &here, environ)
    }

    pub(crate) fn at(top: &Path, here: &Path, environ: Environ) -> Result<Self, String> {
        let resolved = |path: &Path| {
            paths::resolve(path)
                .map_err(|error| format!("{} cannot be resolved: {error}", path.display()))
        };
        let (held, from) = (resolved(top)?, resolved(here)?);
        let mut launch = Self {
            top: top.to_owned(),
            here: here.to_owned(),
            held: None,
            unbounded: None,
            orphan: false,
            environ: environ.clone(),
            given: environ,
        };
        if !from.starts_with(&held) {
            return Ok(launch);
        }
        match ceiling(top, &launch.given) {
            Ok(Some(value)) => environ::set(&mut launch.environ, CEILING, value),
            Ok(None) => {}
            Err(sentence) => launch.unbounded = Some(sentence),
        }
        let entry = from
            .ancestors()
            .take_while(|directory| directory.starts_with(&held))
            .any(|directory| directory.join(".git").symlink_metadata().is_ok());
        launch.orphan = !entry && environ::get(&launch.given, "GIT_DIR").is_none();
        launch.held = Some(held);
        Ok(launch)
    }

    pub(crate) fn environ(&self) -> &Environ {
        &self.environ
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn given(&self) -> &Environ {
        &self.given
    }

    fn holds(&self, level: &Path) -> bool {
        let found = level.is_absolute().then(|| paths::resolve(level));
        matches!(
            (found, &self.held),
            (Some(Ok(found)), Some(held)) if found.starts_with(held)
        )
    }

    pub(crate) fn refused(&self, read: impl FnOnce(&Environ) -> Option<Vec<u8>>) -> Option<String> {
        if !self.orphan {
            return None;
        }
        let printed = read(&self.given);
        if let Some(level) = printed.as_deref().map(named)
            && !self.holds(level)
        {
            return Some(refusal(&self.top, level));
        }
        self.unbounded.as_ref().map(|sentence| {
            format!(
                "{sentence}, and no directory from {} up to it holds a .git entry",
                self.here.display()
            )
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn strayed(&self, level: &Path) -> Option<String> {
        (self.held.is_some() && !self.holds(level)).then(|| refusal(&self.top, level))
    }
}

pub(crate) fn level(given: &Environ) -> Option<Vec<u8>> {
    let found = git::output(given, &LEVEL).ok()?;
    found.status.success().then_some(found.stdout)
}

#[cfg(all(test, target_os = "linux"))]
#[path = "top_tests.rs"]
mod tests;
