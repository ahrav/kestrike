//! [`resolved`] returns the absolute text a path resolves to and preserves the spelling of each
//! component that survives the walk and names no link.
//!
//! A text holds a byte that is no UTF-8 as the surrogate U+DC00 plus the byte, so two texts can name
//! one file: `é` and `\udcc3\udca9` encode to the same bytes. The walk takes a component's bytes for
//! the file system alone. It resolves each link's target from the text that [`Text::from_os`]
//! decodes from the target's bytes.

use std::collections::HashMap;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::paths::DEPTH;
use crate::text::{Text, text};

const SLASH: u32 = '/' as u32;

/// `names` returns the components of `path` between slashes in order, without the empty ones and
/// without `.`.
pub(super) fn names(path: &Text) -> Vec<Text> {
    let mut names = Vec::new();
    let mut name = Vec::new();
    for code in path.code_points().chain([SLASH]) {
        if code != SLASH {
            name.push(code);
            continue;
        }
        let part = Text::from_code_points(name.drain(..))
            .expect("each code point of a text is at most U+10FFFF");
        if !part.is_empty() && part != "." {
            names.push(part);
        }
    }
    names
}

fn absolute(path: &Text) -> bool {
    path.as_bytes().starts_with(b"/")
}

/// The components of a path or of a link's target that the walk has yet to read, and the link whose
/// target they are.
struct Pending {
    names: std::vec::IntoIter<Text>,
    link: Option<Text>,
}

/// `resolved` returns the text of `path` joined to `root` with each link followed: an absolute `path`
/// stands alone, and the walk starts in the working directory when the joined path is relative. The
/// walk reads components left to right. It drops the last component of the text so far at `..`,
/// replaces a link by its target, a relative target from the link's directory and an absolute one
/// from `/`, and appends each remaining name as written after [`names`] filters out empty components
/// and `.`. A link met again under the same text takes the text its first resolution gave.
///
/// # Errors
///
/// `resolved` returns the error of `lstat` for a component, `readlink`'s for a link, and the working
/// directory's when the joined path is relative. It returns an error of kind `InvalidInput` for a
/// component that holds a surrogate outside U+DC80 to U+DCFF, and an error without an OS code for a
/// link whose target leads back to it and for links that nest more than [`DEPTH`] deep.
pub(super) fn resolved(root: &Path, path: &Text) -> io::Result<Text> {
    let root = Text::from_os(root.as_os_str());
    let joined = if absolute(path) || root.is_empty() {
        path.clone()
    } else {
        text!(root, "/", path)
    };
    let mut found = if absolute(&joined) {
        Text::new()
    } else {
        Text::from_os(std::env::current_dir()?.as_os_str())
    };
    let mut seen: HashMap<Text, Option<Text>> = HashMap::new();
    let mut pending = vec![Pending {
        names: names(&joined).into_iter(),
        link: None,
    }];
    while let Some(read) = pending.last_mut() {
        let Some(name) = read.names.next() else {
            if let Some(Pending {
                link: Some(link), ..
            }) = pending.pop()
            {
                seen.insert(link, Some(found.clone()));
            }
            continue;
        };
        if name == ".." {
            found = found.rpartition(b'/').0;
            continue;
        }
        let next = if found.as_bytes().ends_with(b"/") {
            text!(found, name)
        } else {
            text!(found, "/", name)
        };
        let file = next
            .to_os()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "surrogates not allowed"))?;
        let shown = || String::from_utf8_lossy(file.as_bytes()).into_owned();
        match seen.get(&next) {
            Some(Some(target)) => {
                found = target.clone();
                continue;
            }
            Some(None) => {
                return Err(io::Error::other(format!("symlink loop from {}", shown())));
            }
            None => {}
        }
        if !std::fs::symlink_metadata(&file)?.file_type().is_symlink() {
            found = next;
            continue;
        }
        if pending.len() > DEPTH {
            return Err(io::Error::other(format!(
                "links nest more than {DEPTH} deep at {}",
                shown()
            )));
        }
        let target = Text::from_os(std::fs::read_link(&file)?.as_os_str());
        if absolute(&target) {
            found = Text::new();
        }
        seen.insert(next.clone(), None);
        pending.push(Pending {
            names: names(&target).into_iter(),
            link: Some(next),
        });
    }
    Ok(if found.is_empty() {
        Text::from("/")
    } else {
        found
    })
}

#[cfg(test)]
#[path = "spelled_tests.rs"]
mod tests;
