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

/// `components` yields the components of `path` between slashes in order, without the empty ones
/// and without `.`. It reads `path` as far as the component it yields.
pub(super) fn components(path: &Text) -> impl Iterator<Item = Text> + '_ {
    let mut codes = path.code_points();
    std::iter::from_fn(move || {
        loop {
            let mut name = Vec::new();
            let mut ended = true;
            for code in codes.by_ref() {
                if code == SLASH {
                    ended = false;
                    break;
                }
                name.push(code);
            }
            let part = Text::from_code_points(name)
                .expect("each code point of a text is at most U+10FFFF");
            if !part.is_empty() && part != "." {
                return Some(part);
            }
            if ended {
                return None;
            }
        }
    })
}

fn absolute(path: &Text) -> bool {
    path.as_bytes().starts_with(b"/")
}

/// The components the walk has resolved so far, below `/` when `rooted` and below the working
/// directory otherwise. A prefix that is not rooted can start with `..` components.
#[derive(Clone)]
struct Prefix {
    rooted: bool,
    parts: Vec<Text>,
}

impl Prefix {
    fn text(&self) -> Text {
        let names = Text::join("/", &self.parts);
        if self.rooted {
            text!("/", names)
        } else {
            names
        }
    }

    fn named(&self, name: &Text) -> Text {
        if self.parts.is_empty() {
            let mut named = self.text();
            named.push_text(name);
            named
        } else {
            text!(self.text(), "/", name)
        }
    }

    /// `parent` drops the last component. At `/` it changes nothing, and a prefix below the working
    /// directory that is empty or ends in `..` gains one `..`.
    fn parent(&mut self) {
        if !self.rooted && self.parts.last().is_none_or(|last| *last == "..") {
            self.parts.push(Text::from(".."));
        } else {
            self.parts.pop();
        }
    }
}

/// The components of a link's target that the walk has yet to read, and the text that named the
/// link.
struct Pending {
    names: std::vec::IntoIter<Text>,
    link: Text,
}

/// `resolved` returns the text of `path` joined to `root` with each link followed: an absolute `path`
/// stands alone. The walk reads the joined path one component a step, left to right, skips empty
/// components and `.`, and looks a relative path up from the working directory. At `..` the walk
/// stays at `/`, appends `..` to an empty relative prefix or one ending in `..`, and otherwise drops
/// the last component. It calls `lstat` on each other component under the resolved prefix, replaces
/// a link by its target, a relative target from the link's directory and an absolute one from `/`,
/// and appends a component that is no link as written. A link met again under the same text takes
/// the text its first resolution gave. For a relative result, `resolved` prepends the working
/// directory and applies each remaining `..` lexically.
///
/// # Errors
///
/// `resolved` returns the error of `lstat` for a component, `readlink`'s for a link, and the working
/// directory's when the result is relative. It returns an error of kind `InvalidInput` for a
/// component that holds a surrogate outside U+DC80 to U+DCFF, and an error without an OS code for a
/// link whose target leads back to it and for links that nest more than [`DEPTH`] deep.
pub(super) fn resolved(root: &Path, path: &Text) -> io::Result<Text> {
    let steps = Steps {
        status: &|file| std::fs::symlink_metadata(file),
        target: &|file| std::fs::read_link(file),
    };
    walked(root, path, &steps)
}

/// `below` returns the text of `path` joined to `root`: the root's text, a slash unless that text
/// ends in one, and `path`. `path` is relative.
pub fn below(root: &Path, path: &Text) -> Text {
    let root = Text::from_os(root.as_os_str());
    if root.as_bytes().ends_with(b"/") {
        text!(root, path)
    } else {
        text!(root, "/", path)
    }
}

/// The two file-system calls of the walk: `status` is the `lstat` of a component and `target` the
/// `readlink` of a link.
struct Steps<'s> {
    status: &'s dyn Fn(&Path) -> io::Result<std::fs::Metadata>,
    target: &'s dyn Fn(&Path) -> io::Result<std::path::PathBuf>,
}

/// `walked` is [`resolved`] over `steps`. A `..` component updates the prefix directly. For each
/// other component whose text encodes to a path, `walked` calls `steps.status` before it looks for
/// a link's first resolution, so it reuses that resolution only for a name that the status still
/// reports as a link, and it calls `steps.target` only for a link without one.
fn walked(root: &Path, path: &Text, steps: &Steps<'_>) -> io::Result<Text> {
    let joined = if absolute(path) || root.as_os_str().is_empty() {
        path.clone()
    } else {
        below(root, path)
    };
    let mut found = Prefix {
        rooted: absolute(&joined),
        parts: Vec::new(),
    };
    let mut cited = components(&joined);
    let mut links: Vec<Pending> = Vec::new();
    let mut seen: HashMap<Text, Option<Prefix>> = HashMap::new();
    loop {
        let name = match links.last_mut() {
            Some(link) => match link.names.next() {
                Some(name) => name,
                None => {
                    if let Some(done) = links.pop() {
                        seen.insert(done.link, Some(found.clone()));
                    }
                    continue;
                }
            },
            None => match cited.next() {
                Some(name) => name,
                None => break,
            },
        };
        if name == ".." {
            found.parent();
            continue;
        }
        let next = found.named(&name);
        let file = next
            .to_os()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "surrogates not allowed"))?;
        if !(steps.status)(Path::new(&file))?.file_type().is_symlink() {
            found.parts.push(name);
            continue;
        }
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
        if links.len() >= DEPTH {
            return Err(io::Error::other(format!(
                "links nest more than {DEPTH} deep at {}",
                shown()
            )));
        }
        let target = Text::from_os((steps.target)(Path::new(&file))?.as_os_str());
        if absolute(&target) {
            found = Prefix {
                rooted: true,
                parts: Vec::new(),
            };
        }
        seen.insert(next.clone(), None);
        links.push(Pending {
            names: components(&target).collect::<Vec<_>>().into_iter(),
            link: next,
        });
    }
    if found.rooted {
        return Ok(found.text());
    }
    let directory = Text::from_os(std::env::current_dir()?.as_os_str());
    let mut parts: Vec<Text> = components(&directory).collect();
    for part in found.parts {
        if part == ".." {
            parts.pop();
        } else {
            parts.push(part);
        }
    }
    Ok(text!("/", Text::join("/", &parts)))
}

#[cfg(test)]
#[path = "spelled_tests.rs"]
mod tests;
