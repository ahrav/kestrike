//! The reference check of the agent guides. [`unresolved`] reads a Markdown document's lines outside fenced
//! blocks and returns each link, reference definition and backticked repository path that a clean clone of
//! the root cannot follow. [`heading_anchors`] returns the anchors GitHub gives a document's ATX headings.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use kestrike_tools::classes::{SPACE, WORD, compiled};
use kestrike_tools::text::{newlines, strip_str};

use super::workflow::{lines, read};

/// Paths that `.gitignore` keeps out of every clone; a guide may name them as local working records.
pub const LOCAL_ONLY: [&str; 4] = [
    "docs/lessons/",
    "docs/policies/",
    "docs/specs/",
    "docs/superpowers/",
];
pub const LOCAL_ONLY_MARK: &str = "local-only: ";
pub const OUTSIDE_MARK: &str = "outside the repository: ";

/// `guidance_length` counts `text` in UTF-16 code units.
pub fn guidance_length(text: &str) -> usize {
    text.chars().count().max(text.encode_utf16().count())
}

/// `prose_lines` returns the lines of `text` that lie outside fenced code blocks. A block opens on a line
/// of at most three white space characters and a run of three or more backticks or tildes, and closes
/// only on a run of its opening character at least as long as the opening run with white space alone
/// behind it. `prose_lines` treats both fence lines as part of the block.
pub fn prose_lines(text: &str) -> Vec<String> {
    let fence_line = compiled(&format!(r"\A{SPACE}{{0,3}}(`{{3,}}|~{{3,}})(.*)"));
    let mut fence: Option<String> = None;
    let mut prose = Vec::new();
    for line in lines(text) {
        let marker = fence_line.captures(&line);
        match (&fence, marker) {
            (None, Some(marker)) => fence = Some(marker[1].to_owned()),
            (None, None) => prose.push(line),
            (Some(open), Some(marker)) => {
                let run = &marker[1];
                if run.chars().next() == open.chars().next()
                    && run.chars().count() >= open.chars().count()
                    && strip_str(&marker[2]).is_empty()
                {
                    fence = None;
                }
            }
            (Some(_), None) => {}
        }
    }
    prose
}

pub fn local_only(relative: &str) -> bool {
    LOCAL_ONLY.iter().any(|prefix| relative.starts_with(prefix))
}

fn destination() -> String {
    format!(r"(?:<([^>]*)>|([^)>{SPACE}]+))")
}

/// One reference of a document: its text as the document writes it, the resolved path it names, its
/// heading anchor and whether its path ends in `/`.
struct Found {
    text: String,
    path: PathBuf,
    anchor: String,
    directory: bool,
}

/// `unresolved` returns the references in `doc` that a clean clone of `root` cannot follow, in order: the
/// links and reference definitions of every prose line first, then its backticked repository paths. A
/// link resolves from `doc`'s directory, or from `root` where it starts with `/`; a backticked path
/// resolves from `root`. An entry is `OUTSIDE_MARK` and the reference's text where its target lies
/// outside `root`; `LOCAL_ONLY_MARK` and the target's path from `root` where that path starts with a
/// [`LOCAL_ONLY`] prefix, whether or not a local copy exists; and the reference's text where its file or
/// its heading anchor is missing or a reference that ends in `/` names something other than a directory.
/// `unresolved` skips a backticked path that names a [`LOCAL_ONLY`] directory as a whole.
///
/// # Panics
///
/// `unresolved` panics if reading `doc` as UTF-8 or resolving a path fails, or if a status read fails
/// with an error other than `ENOENT`, `ENOTDIR`, `EBADF` or `ELOOP`.
pub fn unresolved(doc: &Path, root: &Path) -> Vec<String> {
    let root = resolved(root);
    let prose = prose_lines(&read(doc));
    let link = compiled(&format!(
        r#"\]\({SPACE}*{}(?:{SPACE}+(?:"[^"]*"|'[^']*'))?{SPACE}*\)"#,
        destination()
    ));
    let reference = compiled(&format!(
        r"\A{SPACE}{{0,3}}\[[^\]^][^\]]*\]:{SPACE}*{}",
        destination()
    ));
    let scheme = compiled(r"\A(?:[A-Za-z][A-Za-z0-9+.-]*:|//)");
    let code_path = compiled(&format!(
        r"`((?:chaos|crates|docs|scripts|verification|tla|quint|\.github|\.githooks)/[^`*<>{{}}{SPACE}]*|REVIEW\.md|AGENTS\.md|\.gitignore|Cargo\.toml)`"
    ));
    let position = compiled(r":\d+(?::\d+)?\z");
    let parent = doc.parent().expect("a document stands in a directory");
    let mut found = Vec::new();
    for line in &prose {
        let matches = link
            .captures_iter(line)
            .chain(reference.captures_iter(line));
        for target in matches.map(|named| {
            let form = |group| named.get(group).map_or("", |text| text.as_str());
            if form(1).is_empty() { form(2) } else { form(1) }.to_owned()
        }) {
            if scheme.is_match(&target) {
                continue;
            }
            let (path, anchor) = target.split_once('#').unwrap_or((&target, ""));
            let path = path.split_once('?').map_or(path, |(before, _)| before);
            let named = if path.starts_with('/') {
                resolved(&joined(&root, path.trim_start_matches('/')))
            } else if path.is_empty() {
                resolved(doc)
            } else {
                resolved(&joined(parent, path))
            };
            found.push(Found {
                text: target.clone(),
                path: named,
                anchor: anchor.to_owned(),
                directory: path.ends_with('/'),
            });
        }
    }
    for line in &prose {
        for named in code_path.captures_iter(line) {
            let text = position.replace_all(&named[1], "").into_owned();
            let (path, anchor) = text.split_once('#').unwrap_or((&text, ""));
            if !(path.ends_with('/') && local_only(path)) {
                found.push(Found {
                    path: resolved(&joined(&root, path)),
                    anchor: anchor.to_owned(),
                    directory: path.ends_with('/'),
                    text: text.clone(),
                });
            }
        }
    }
    let mut missing = Vec::new();
    for reference in found {
        let Ok(relative) = reference.path.strip_prefix(&root) else {
            missing.push(format!("{OUTSIDE_MARK}{}", reference.text));
            continue;
        };
        let relative = relative.to_str().expect("a resolved path reads as UTF-8");
        if local_only(relative) {
            missing.push(format!("{LOCAL_ONLY_MARK}{relative}"));
        } else if status(&reference.path).is_none()
            || reference.directory && !status(&reference.path).is_some_and(|found| found.is_dir())
            || !reference.anchor.is_empty()
                && !heading_anchors(&reference.path).contains(&reference.anchor)
        {
            missing.push(reference.text);
        }
    }
    missing
}

fn joined(base: &Path, relative: &str) -> PathBuf {
    if relative.is_empty() {
        base.to_path_buf()
    } else {
        base.join(relative)
    }
}

fn resolved(path: &Path) -> PathBuf {
    kestrike_tools::paths::resolve(path)
        .unwrap_or_else(|error| panic!("{} resolves: {error}", path.display()))
}

/// `absent` holds for the errors a status read takes as a missing entry.
fn absent(error: &io::Error) -> bool {
    let codes = [libc::ENOENT, libc::ENOTDIR, libc::EBADF, libc::ELOOP];
    error
        .raw_os_error()
        .is_some_and(|code| codes.contains(&code))
}

/// `status` follows links and returns `None` where [`absent`] holds for the error.
///
/// # Panics
///
/// `status` panics if the read fails with an error outside [`absent`].
fn status(path: &Path) -> Option<Metadata> {
    match fs::metadata(path) {
        Ok(found) => Some(found),
        Err(error) if absent(&error) => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `heading_anchors` returns slugs for the ATX headings in a Markdown file's prose lines, and the empty
/// set where the file's name lacks the suffix `.md` or `path` names no regular file. A repeated slug takes
/// the suffix `-N`; `heading_anchors` increments `N` until the anchor is unique.
///
/// # Panics
///
/// `heading_anchors` panics where [`regular`] panics, or if it fails to read the regular file as UTF-8.
pub fn heading_anchors(path: &Path) -> HashSet<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let suffix = name.rfind('.').filter(|&at| 0 < at && at < name.len() - 1);
    if suffix.map(|at| &name[at..]) != Some(".md") {
        return HashSet::new();
    }
    let Some(mut file) = regular(path) else {
        return HashSet::new();
    };
    let mut text = String::new();
    file.read_to_string(&mut text)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let heading = compiled(&format!(
        r"\A{SPACE}{{0,3}}#{{1,6}}{SPACE}+(.*?)(?:{SPACE}+#+)?{SPACE}*\z"
    ));
    let link = compiled(r"!?\[([^\[\]]*)\]\([^()]*(?:\([^()]*\)[^()]*)*\)");
    let dropped = compiled(&format!(r"[^{WORD}\- ]"));
    let mut seen: HashMap<String, u64> = HashMap::new();
    for line in prose_lines(&newlines(text)) {
        let Some(title) = heading.captures(&line) else {
            continue;
        };
        let title = link.replace_all(&title[1], "${1}").to_lowercase();
        let slug = dropped.replace_all(&title, "").replace(' ', "-");
        let mut anchor = slug.clone();
        while seen.contains_key(&anchor) {
            let count = seen.get_mut(&slug).expect("a slug in use stands in `seen`");
            *count += 1;
            anchor = format!("{slug}-{count}");
        }
        seen.insert(anchor, 0);
    }
    seen.into_keys().collect()
}

/// `regular` opens `path` once without blocking on a FIFO and returns the opened file where its status is
/// a regular file's.
///
/// # Panics
///
/// `regular` panics if opening `path` fails with an error for which [`absent`] is false, or if
/// `file.metadata()` returns any error.
fn regular(path: &Path) -> Option<File> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if absent(&error) => return None,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let kind = file.metadata();
    let kind = kind.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    kind.is_file().then_some(file)
}
