//! The reference check of the agent guides. [`unresolved`] reads a Markdown document's lines outside fenced
//! blocks and returns each link, reference definition and backticked repository path that a clean clone of
//! the root cannot follow. [`unheld`] returns each name that those lines cite in a Rust file which does not
//! hold it. [`heading_anchors`] returns the anchors GitHub gives a document's ATX headings.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::classes::{SPACE, compiled};
use kestrike_tools::ownership::{self, Opened};
use kestrike_tools::text::{Text, newlines, strip_str};
use regex::Regex;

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

/// A digit of Unicode 13.0, the version of Python 3.9's character tables.
const DIGIT: &str = r"[\d&&\p{Age=V13_0}]";

/// A letter, a number or `_` of Unicode 13.0, the version of Python 3.9's character tables.
pub const WORD: &str = r"[[\p{L}\p{N}_]&&\p{Age=V13_0}]";

static FENCE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A{SPACE}{{0,3}}(`{{3,}}|~{{3,}})(.*)")));
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"\]\({SPACE}*{}(?:{SPACE}+(?:"[^"]*"|'[^']*'))?{SPACE}*\)"#,
        destination()
    ))
});
/// The first class of the label refuses `^`, so a footnote's `[^label]:` line is prose.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}{{0,3}}\[[^\]^][^\]]*\]:{SPACE}*{}",
        destination()
    ))
});
static SCHEME: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A(?:[A-Za-z][A-Za-z0-9+.-]*:|//)"));
/// The directories of the root that a backticked repository path opens with.
const TOPS: &str = r"chaos|crates|docs|scripts|verification|tla|quint|\.github|\.githooks";
static CODE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"`((?:{TOPS})/[^`*<>{{}}{SPACE}]*|REVIEW\.md|AGENTS\.md|\.gitignore|Cargo\.toml)`"
    ))
});
/// A name cited in a Rust file: a code span of one identifier, with `()` or `!` behind it or neither, then
/// `of` or `in` between white space, then a code span of a path that opens with a directory of [`TOPS`]
/// and ends in `.rs`, with a position behind it or none.
static CITED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"`([A-Za-z_][A-Za-z0-9_]*)(?:\(\)|!)?`{SPACE}+(?:of|in){SPACE}+`((?:{TOPS})/[^`*<>{{}}{SPACE}]*\.rs)(?::{DIGIT}+(?::{DIGIT}+)?)?`"
    ))
});
static POSITION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r":{DIGIT}+(?::{DIGIT}+)?\z")));
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}{{0,3}}#{{1,6}}{SPACE}+(.*?)(?:{SPACE}+#+)?{SPACE}*\z"
    ))
});
static HEADING_LINK: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"!?\[([^\[\]]*)\]\([^()]*(?:\([^()]*\)[^()]*)*\)"));
static DROPPED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"[^{WORD}\- ]")));
/// A code point unassigned in Unicode 13.0, or U+0295, U+1734 or U+1171E: the code points whose Cased or
/// Case_Ignorable property can differ from Unicode 13.0's. Lowercasing reads those two properties of the
/// code points beside a capital sigma to choose its final or medial form.
static CASED_APART: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"[^\p{Age=V13_0}]|[\x{295}\x{1734}\x{1171e}]"));
static UNASSIGNED: LazyLock<Regex> = LazyLock::new(|| compiled(r"[^\p{Age=V13_0}]"));

fn destination() -> String {
    format!(r"(?:<([^>]*)>|([^)>{SPACE}]+))")
}

pub fn guidance_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `prose_lines` returns the lines of `text` that lie outside fenced code blocks. A block opens on a line
/// of at most three white space characters and a run of three or more backticks or tildes, and closes
/// only on a run of its opening character at least as long as the opening run with white space alone
/// behind it. `prose_lines` treats both fence lines as part of the block.
pub fn prose_lines(text: &str) -> Vec<String> {
    let mut fence: Option<String> = None;
    let mut prose = Vec::new();
    for line in lines(text) {
        let marker = FENCE.captures(&line);
        match (&fence, marker) {
            (None, Some(marker)) => fence = Some(marker[1].to_owned()),
            (None, None) => prose.push(line),
            (Some(open), Some(marker)) => {
                let run = &marker[1];
                // FENCE's first group holds ASCII backticks or tildes alone, so a byte length counts
                // the run.
                if run.as_bytes()[0] == open.as_bytes()[0]
                    && run.len() >= open.len()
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

pub fn local_only(relative: &[u8]) -> bool {
    LOCAL_ONLY
        .iter()
        .any(|prefix| relative.starts_with(prefix.as_bytes()))
}

/// `directory` holds where the path in the document ends in `/`.
struct Found {
    path: PathBuf,
    anchor: String,
    directory: bool,
    text: String,
}

/// `unresolved` returns each link and reference definition of every prose line of `doc`, then each
/// backticked repository path, that `root` cannot follow, duplicates included. A destination with an
/// empty path resolves to `doc`; a nonempty path resolves from `root` if it starts with `/` and from
/// `doc`'s directory otherwise. `unresolved` strips the position suffix of a backticked path and
/// resolves it from `root`; it skips the path if the path ends in `/` and matches a local-only prefix.
/// A resolved target outside `root` yields [`OUTSIDE_MARK`] and the reference's text; one under a
/// local-only prefix yields [`LOCAL_ONLY_MARK`] and its path from `root`; one that is missing, is no
/// directory where the reference's path ends in `/`, or lacks the named heading anchor yields the
/// reference's text.
///
/// # Panics
///
/// `unresolved` panics if reading `doc` as UTF-8 or resolving a path fails, or where [`status`] or
/// [`heading_anchors`] panics.
pub fn unresolved(doc: &Path, root: &Path) -> Vec<Text> {
    let root = resolved(root);
    let prose = prose_lines(&read(doc));
    let parent = doc.parent().expect("a document stands in a directory");
    let mut found = Vec::new();
    for line in &prose {
        for named in LINK
            .captures_iter(line)
            .chain(REFERENCE.captures_iter(line))
        {
            let form = |group| named.get(group).map_or("", |text| text.as_str());
            let target = if form(1).is_empty() { form(2) } else { form(1) };
            if SCHEME.is_match(target) {
                continue;
            }
            let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
            let path = path.split_once('?').map_or(path, |(before, _)| before);
            let named = if path.starts_with('/') {
                resolved(&root.join(path.trim_start_matches('/')))
            } else if path.is_empty() {
                resolved(doc)
            } else {
                resolved(&parent.join(path))
            };
            found.push(Found {
                path: named,
                anchor: anchor.to_owned(),
                directory: path.ends_with('/'),
                text: target.to_owned(),
            });
        }
    }
    for line in &prose {
        for named in CODE_PATH.captures_iter(line) {
            let text = POSITION.replace_all(&named[1], "").into_owned();
            let (path, anchor) = text.split_once('#').unwrap_or((&text, ""));
            if !(path.ends_with('/') && local_only(path.as_bytes())) {
                found.push(Found {
                    path: resolved(&root.join(path)),
                    anchor: anchor.to_owned(),
                    directory: path.ends_with('/'),
                    text,
                });
            }
        }
    }
    let mut missing = Vec::new();
    for reference in found {
        let Ok(relative) = reference.path.strip_prefix(&root) else {
            missing.push(Text::from(format!("{OUTSIDE_MARK}{}", reference.text)));
            continue;
        };
        if local_only(relative.as_os_str().as_bytes()) {
            let mut shown = Text::from(LOCAL_ONLY_MARK);
            shown.push_text(&Text::from_os(relative.as_os_str()));
            missing.push(shown);
        } else if status(&reference.path).is_none_or(|found| reference.directory && !found.is_dir())
            || !reference.anchor.is_empty()
                && !heading_anchors(&reference.path).contains(&reference.anchor)
        {
            missing.push(Text::from(reference.text));
        }
    }
    missing
}

/// `unheld` returns each name that the prose of `doc` cites in a Rust file of `root`, duplicates included,
/// where the file does not hold the name as a word: with no character of [`WORD`] directly ahead of it or
/// behind it. A citation is a code span of one identifier, `of` or `in`, and a code span of a path from
/// `root` that ends in `.rs`, as [`CITED`] reads it; `unheld` reads the prose lines joined by one space
/// each, so a line break may part the three. It reads the cited file as it stands, its comments with its
/// code. Each text it returns is the name, ` of ` and the path.
///
/// `unheld` leaves three citations unread. A name that holds `::` can name a module whose file does not
/// hold the module's own name. A path that names no regular file is [`unresolved`]'s to report. A path
/// written from below `root`, as the runbooks write the tail of one, opens with no directory of [`TOPS`].
///
/// # Panics
///
/// `unheld` panics if reading `doc` or a cited file as UTF-8 fails, if resolving a path fails, or where
/// [`status`] panics.
pub fn unheld(doc: &Path, root: &Path) -> Vec<Text> {
    let root = resolved(root);
    let prose = prose_lines(&read(doc)).join(" ");
    let mut missing = Vec::new();
    for cited in CITED.captures_iter(&prose) {
        let (name, path) = (&cited[1], &cited[2]);
        let file = resolved(&root.join(path));
        if !status(&file).is_some_and(|found| found.is_file()) {
            continue;
        }
        let word = compiled(&format!(
            r"(?:\A|[^{WORD}]){}(?:\z|[^{WORD}])",
            regex::escape(name)
        ));
        if !word.is_match(&read(&file)) {
            missing.push(Text::from(format!("{name} of {path}")));
        }
    }
    missing
}

/// `resolved` walks `path` with [`kestrike_tools::paths::resolve`]. A path that holds a NUL byte goes to
/// `resolve_spelled` with each NUL spelled as U+D800. The walk fails when it needs filesystem bytes for
/// that surrogate: where it looks a component holding the NUL up, or keeps it in the final path. It
/// passes where a `..` drops that component unread.
///
/// # Panics
///
/// `resolved` panics if the walk returns an error.
fn resolved(path: &Path) -> PathBuf {
    let walked = if path.as_os_str().as_bytes().contains(&0) {
        let spelled = Text::from_code_points(
            Text::from_os(path.as_os_str())
                .code_points()
                .map(|code| if code == 0 { 0xd800 } else { code }),
        );
        let spelled = spelled.expect("each code point of a path is at most U+10FFFF");
        kestrike_tools::paths::resolve_spelled(&spelled)
    } else {
        kestrike_tools::paths::resolve(path)
    };
    walked.unwrap_or_else(|error| panic!("{} resolves: {error}", path.display()))
}

/// `status` follows links and returns `None` for a path that `ownership::status` reads as absent.
///
/// # Panics
///
/// `status` panics on any other error of the read.
fn status(path: &Path) -> Option<std::fs::Metadata> {
    ownership::status(path).unwrap_or_else(|error| panic!("{error}"))
}

/// `heading_anchors` returns slugs for the ATX headings in a Markdown file's prose lines, and the empty
/// set where the file's name lacks the extension `md` or `path` names no regular file. A repeated slug
/// takes the suffix `-N`; `heading_anchors` increments `N` until the anchor is unique.
///
/// # Panics
///
/// `heading_anchors` panics where `ownership::open_regular` returns an error, or if it fails to read the
/// regular file as UTF-8. It panics with the file and the heading where a title holds a capital sigma
/// (U+03A3) and a code point of [`CASED_APART`], or a code point unassigned in Unicode 13.0 whose
/// lowercase is another text than the code point.
pub fn heading_anchors(path: &Path) -> HashSet<String> {
    if path.extension() != Some(OsStr::new("md")) {
        return HashSet::new();
    }
    let opened = ownership::open_regular(path).unwrap_or_else(|error| panic!("{error}"));
    let Opened::File(mut file) = opened else {
        return HashSet::new();
    };
    let mut text = String::new();
    file.read_to_string(&mut text)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut seen: HashMap<String, u64> = HashMap::new();
    for line in prose_lines(&newlines(text)) {
        let Some(heading) = HEADING.captures(&line) else {
            continue;
        };
        let title = HEADING_LINK.replace_all(&heading[1], "${1}");
        assert!(
            !(title.contains('\u{3a3}') && CASED_APART.is_match(&title)),
            "{}: the heading {:?} holds a capital sigma beside a code point whose casing this check does \
             not read as the guides' check did",
            path.display(),
            &heading[1],
        );
        let later_capital = UNASSIGNED
            .find_iter(&title)
            .find(|code| code.as_str().to_lowercase() != code.as_str());
        if let Some(code) = later_capital {
            panic!(
                "{}: the heading {:?} holds {:?}, a code point that Unicode 13.0 leaves unassigned and \
                 that this check lowercases where the guides' check did not",
                path.display(),
                &heading[1],
                code.as_str(),
            );
        }
        let title = title.to_lowercase();
        let slug = DROPPED.replace_all(&title, "").replace(' ', "-");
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
