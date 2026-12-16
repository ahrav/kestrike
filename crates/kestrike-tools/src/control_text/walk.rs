//! A lookup follows every direct declaration, so one test id can reach the same file twice.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::ownership::{self, PathError};
use crate::paths::pure;
use crate::text::Text;

use super::declarations::{Declaration, Scan, declarations};
use super::roots::{LIMIT, crate_roots, open_source_with, source_text};

/// The root distinguishes scopes from a package's library and binary even when their text agrees.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    /// The directory name under `crates`, including its original OS bytes.
    pub crate_name: OsString,
    pub root: &'static str,
    pub text: String,
}

fn packages(top: &Path, crate_name: &OsStr) -> Result<Vec<PathBuf>, PathError> {
    let crates = top.join("crates");
    if !ownership::is_dir(top)? {
        return Ok(Vec::new());
    }
    if crate_name == "*" {
        let entries = match fs::read_dir(&crates) {
            Ok(entries) => entries,
            Err(e) if ownership::ignored(&e) || e.kind() == io::ErrorKind::PermissionDenied => {
                return Ok(vec![]);
            }
            Err(e) => return Err(PathError::new(&crates, e)),
        };
        let entries = match entries.collect::<io::Result<Vec<_>>>() {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(vec![]),
            Err(e) => return Err(PathError::new(&crates, e)),
        };
        select_packages(
            &crates,
            entries.into_iter().map(|entry| {
                let name = entry.file_name();
                // A listed file type can classify an entry even when its joined path is too long
                // for a status lookup. At `PATH_MAX` bytes or more, `select_packages` checks the
                // joined path so the caller receives the lookup error.
                let listed = crates.join(&name).as_os_str().len() < libc::PATH_MAX as usize;
                let directory = entry
                    .file_type()
                    .ok()
                    .filter(|ty| listed && !ty.is_symlink())
                    .map(|ty| ty.is_dir());
                (name, directory)
            }),
        )
    } else if Path::new(crate_name)
        .file_name()
        .is_some_and(|n| n == crate_name)
    {
        match ownership::is_dir(&crates) {
            Ok(true) => select_packages(&crates, [(crate_name.into(), None)]),
            Ok(false) => Ok(vec![]),
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => Ok(vec![]),
            Err(e) => Err(e),
        }
    } else {
        Err(PathError::new(
            &crates,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one crate directory name",
            ),
        ))
    }
}

pub(super) fn select_packages(
    crates: &Path,
    entries: impl IntoIterator<Item = (OsString, Option<bool>)>,
) -> Result<Vec<PathBuf>, PathError> {
    let mut packages = Vec::new();
    for (name, directory) in entries {
        let package = crates.join(name);
        match directory.map_or_else(|| ownership::is_dir(&package), Ok) {
            Ok(true) => (),
            Ok(false) => continue,
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => break,
            Err(e) => return Err(e),
        }
        match ownership::status(&package.join("src")) {
            Ok(Some(_)) => packages.push(package),
            Ok(None) => (),
            Err(e) if e.error().kind() == io::ErrorKind::PermissionDenied => (),
            Err(e) => return Err(e),
        }
    }
    packages.sort_by_cached_key(|p| Text::from_os(p.as_os_str()));
    Ok(packages)
}

const DEPTH_LIMIT: usize = 128;

pub(crate) enum Input {
    Body(String, PathBuf, PathBuf),
    Override(PathBuf),
    Conventional { flat: PathBuf, directory: PathBuf },
    Unknown,
}

/// Follows the components before the last `::` in a trusted checkout whose paths stay stable
/// during the call. Each reached declaration contributes its own scope, in root and source order.
/// An unrecognized path override contributes empty text even with components left, also on a
/// block that never closes. A missing declaration or target, an unclosed module or
/// `cfg(any())` contributes no scope.
/// Each scope owns its text; a new lookup reads the tree again.
///
/// `*` searches all packages in name order; any other selector names one directory literally
/// under a `crates` directory, and an absent or denied `crates` yields no packages.
/// A denied listing yields no packages, a denied package classification retains the prefix
/// already found, and a denied `src` lookup skips that package.
///
/// # Errors
///
/// Reaching module depth 128 returns `InvalidData` with the file containing that scope; an
/// unrecognized path override reached as component 128 contributes its empty text.
/// One root's walk counts the text of each module file it reads, once for each declaration that
/// names the file, and returns `FileTooLarge` with the file whose text takes the count past
/// 8 MiB.
/// If a listed entry's joined path exceeds 4,095 bytes, `module_scopes` returns the status
/// lookup error for that path.
/// A directory `top` requires `*` or one literal name; other selectors yield `InvalidInput`.
/// The lookup treats a name containing a NUL as absent. A missing or non-directory `top`
/// yields no scopes before selector validation. Discovery faults other than the absences
/// and denials above, and faults checking or reading a root or module file, report their path.
pub fn module_scopes(top: &Path, test: &str, crate_name: &OsStr) -> Result<Vec<Scope>, PathError> {
    scopes_with(top, test, crate_name, &mut Declared::default())
}

pub(super) fn scopes_with(
    top: &Path,
    test: &str,
    crate_name: &OsStr,
    declared: &mut Declared,
) -> Result<Vec<Scope>, PathError> {
    let mut names: Vec<_> = test.split("::").collect();
    names.pop();
    let mut scopes = Vec::new();
    for package in packages(top, crate_name)? {
        let source = package.join("src");
        for (root, body) in crate_roots(&package)? {
            let first = Input::Body(body, source.clone(), source.join(root));
            for text in walk(first, &names, declared)? {
                scopes.push(Scope {
                    crate_name: package
                        .file_name()
                        .expect("a package has a directory name")
                        .into(),
                    root,
                    text,
                });
            }
        }
    }
    Ok(scopes)
}

fn child_path(base: &Path, child: &str) -> PathBuf {
    let child = pure(child);
    if child == "." {
        base.to_owned()
    } else {
        base.join(child)
    }
}

/// One declaration in a form that holds for every directory its scope text is read under.
enum Child {
    Unknown,
    File(Option<String>),
    Inline(String, Option<String>),
}

struct Scanned {
    scan: Scan,
    names: HashMap<String, Rc<[Child]>>,
}

/// The declarations of each name in each scope text, read once: a text's masked code and inline
/// modules on its first lookup, and a name's declarations in it on that name's first lookup. An
/// entry depends on the text and the name alone, so one value serves every walk of a caller.
#[derive(Default)]
pub(crate) struct Declared(HashMap<String, Scanned>);

impl Declared {
    fn children(&mut self, body: &str, name: &str) -> Rc<[Child]> {
        if !self.0.contains_key(body) {
            let scanned = Scanned {
                scan: Scan::new(body),
                names: HashMap::new(),
            };
            self.0.insert(body.to_owned(), scanned);
        }
        let scanned = self.0.get_mut(body).expect("the text was just inserted");
        if let Some(children) = scanned.names.get(name) {
            return Rc::clone(children);
        }
        let children: Rc<[Child]> = declarations(body, &scanned.scan, name)
            .into_iter()
            .map(|declaration| match declaration {
                Declaration::Unknown => Child::Unknown,
                Declaration::File(path) => Child::File(path.map(str::to_owned)),
                Declaration::Inline(text, path) => {
                    Child::Inline(text.to_owned(), path.map(str::to_owned))
                }
            })
            .collect();
        scanned.names.insert(name.to_owned(), Rc::clone(&children));
        children
    }
}

/// `total` measures the module text one walk has read. A walk reads a target once for each
/// declaration that names it, so each read counts toward the walk's byte limit.
///
/// # Errors
///
/// `module_text` returns the fault of [`source_text`], and `FileTooLarge` with `target` for the
/// text that takes `total` past [`LIMIT`].
fn module_text(file: File, target: &Path, total: &mut u64) -> Result<String, PathError> {
    let text = source_text(file, target)?;
    *total = total.saturating_add(text.len() as u64);
    if *total > LIMIT {
        let words = format!("the walk's module files hold more than {LIMIT} bytes");
        let error = io::Error::new(io::ErrorKind::FileTooLarge, words);
        return Err(PathError::new(target, error));
    }
    Ok(text)
}

pub(crate) fn walk(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
) -> Result<Vec<String>, PathError> {
    walk_with(first, names, declared, &mut |_| {})
}

/// `walk_with` reads each selected module through the descriptor that `open_source_with` returns.
pub(super) fn walk_with(
    first: Input,
    names: &[&str],
    declared: &mut Declared,
    step: &mut dyn FnMut(&Path),
) -> Result<Vec<String>, PathError> {
    let mut opened = |path: &Path| open_source_with(path, || step(path));
    let total = names.len();
    let mut pending = vec![(first, names)];
    let mut found = Vec::new();
    let mut read = 0;
    while let Some((input, names)) = pending.pop() {
        let (body, directory, attr_dir, source) = match input {
            Input::Unknown => {
                found.push(String::new());
                continue;
            }
            Input::Body(text, dir, source) => (text, dir.clone(), dir, source),
            Input::Override(target) => {
                let Some(file) = opened(&target)? else {
                    continue;
                };
                let text = module_text(file, &target, &mut read)?;
                let base = target.parent().expect("a file has a parent").to_owned();
                (text, base.clone(), base, target)
            }
            Input::Conventional { flat, directory } => {
                let nested = directory.join("mod.rs");
                let flat_file = opened(&flat)?;
                // A fault on either candidate takes precedence over the flat file's text.
                let nested_file = opened(&nested)?;
                let (file, target) = match (flat_file, nested_file) {
                    (Some(file), _) => (file, flat),
                    (None, Some(file)) => (file, nested),
                    (None, None) => continue,
                };
                let text = module_text(file, &target, &mut read)?;
                let base = target.parent().expect("a file has a parent").to_owned();
                (text, directory, base, target)
            }
        };
        if total - names.len() >= DEPTH_LIMIT {
            return Err(PathError::new(
                &source,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("module path reaches the depth limit of {DEPTH_LIMIT}"),
                ),
            ));
        }
        let Some((&name, rest)) = names.split_first() else {
            found.push(body);
            continue;
        };
        // Reading each queued file on pop puts its descendants ahead of the next sibling's fault.
        for decl in declared.children(&body, name).iter().rev() {
            let child = match decl {
                Child::Unknown => Input::Unknown,
                Child::Inline(text, path) => {
                    let dir = path.as_deref().map_or_else(
                        || child_path(&directory, name),
                        |p| child_path(&attr_dir, p),
                    );
                    Input::Body(text.clone(), dir, source.clone())
                }
                Child::File(Some(p)) => Input::Override(child_path(&attr_dir, p)),
                Child::File(None) => Input::Conventional {
                    flat: child_path(&directory, &format!("{name}.rs")),
                    directory: child_path(&directory, name),
                },
            };
            pending.push((child, rest));
        }
    }
    Ok(found)
}
