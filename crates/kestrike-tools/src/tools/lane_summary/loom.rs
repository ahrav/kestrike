//! The Loom lane's lines: the preemption bounds the module's source states, with the count of
//! sites at each, beside the selection's counts. The module's source is the one file named for
//! the module under its crate's `src`, or the one inline `mod <module> {` block there.

use std::collections::BTreeMap;
use std::convert::identity;
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::report::{Summary, line, refused, spelled};
use super::suites::count;
use super::values::{members_of, shown};
use crate::json::Value;
use crate::ownership::{ignored, is_dir, status};
use crate::python::{DIGIT, WORD, is_word, isdigit, truthy};
use crate::text::{Text, strip_str, text};
use crate::tools::json_field::document::{Stop, backslashed, join, member, members};

static CONSTANT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("const PREEMPTION_BOUND: usize = ({}+);", *DIGIT)).expect("the pattern")
});

static BOUND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"preemption_bound = Some\(({}+)\)", *WORD)).expect("the pattern")
});

static FUNCTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"fn ({}+)\(([^)]*)\)", *WORD)).expect("the pattern"));

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Leaf,
    Enter,
    Leave,
}

fn step(directory: io::Result<bool>) -> io::Result<Step> {
    match directory {
        Ok(true) => Ok(Step::Enter),
        Ok(false) => Ok(Step::Leaf),
        Err(error) if ignored(&error) => Ok(Step::Leaf),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(Step::Leave),
        Err(error) => Err(error),
    }
}

/// The type a directory's listing gives for an entry. `Unknown` marks an entry whose type the
/// file system leaves to a lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Directory,
    Link,
    Other,
    Unknown,
}

type Entry = (PathBuf, Kind);

fn enters(path: &Path, kind: Kind) -> io::Result<bool> {
    let kind = match kind {
        Kind::Unknown => {
            let found = fs::symlink_metadata(path)?.file_type();
            if found.is_symlink() {
                Kind::Link
            } else if found.is_dir() {
                Kind::Directory
            } else {
                Kind::Other
            }
        }
        known => known,
    };
    match kind {
        Kind::Link => fs::metadata(path).map(|_| false),
        kind => Ok(kind == Kind::Directory),
    }
}

/// `listing` reads the entries of `directory` other than `.` and `..` to the listing's end and
/// closes the stream before the walk descends. It takes each entry's type from the stream's
/// record, preserving `Kind::Unknown` for `enters`. `fs::DirEntry::file_type` resolves an unknown
/// type through the open directory, and that lookup can succeed for an entry whose whole path a
/// lookup refuses. At the turn of an entry of `Kind::Unknown`,
/// `enters` resolves its type by its whole path.
fn listing(directory: &Path, raw: &dyn Fn(u8) -> u8) -> io::Result<Vec<Entry>> {
    let name = CString::new(directory.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    let stream = unsafe { libc::opendir(name.as_ptr()) };
    if stream.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut entries = Vec::new();
    let read = loop {
        // SAFETY: `__errno_location` returns a writable pointer to the calling thread's `errno`.
        // A null from `readdir` with `errno` still 0 is the end of the directory, and any other
        // value is the read's error.
        #[cfg(target_os = "linux")]
        unsafe {
            *libc::__errno_location() = 0;
        }
        // SAFETY: `__error()` returns a writable pointer to the calling thread's `errno`.
        #[cfg(not(target_os = "linux"))]
        unsafe {
            *libc::__error() = 0;
        }
        // SAFETY: `stream` is an open directory stream that this loop alone reads.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            break match error.raw_os_error() {
                Some(0) => Ok(()),
                _ => Err(error),
            };
        }
        // SAFETY: `readdir` returned a live entry whose `d_name` is NUL-terminated. The stream owns
        // those bytes, and the next `readdir` or the `closedir` may overwrite or free them, so
        // the loop copies `name` into the owned path within this iteration. The raw place
        // projection addresses the first byte of `d_name` even when the record holds fewer bytes
        // than the field's declared length.
        let name = unsafe { CStr::from_ptr((&raw const (*entry).d_name).cast::<libc::c_char>()) };
        if name == c"." || name == c".." {
            continue;
        }
        // SAFETY: `entry` is the live entry that this turn's `readdir` returned.
        let kind = match raw(unsafe { (*entry).d_type }) {
            libc::DT_DIR => Kind::Directory,
            libc::DT_LNK => Kind::Link,
            libc::DT_UNKNOWN => Kind::Unknown,
            _ => Kind::Other,
        };
        entries.push((directory.join(OsStr::from_bytes(name.to_bytes())), kind));
    };
    // SAFETY: `stream` is open and closed here once.
    unsafe { libc::closedir(stream) };
    read.map(|()| entries)
}

fn listed(directory: &Path, raw: &dyn Fn(u8) -> u8) -> Result<Vec<Entry>, Stop> {
    match listing(directory, raw) {
        Ok(entries) => Ok(entries),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(Vec::new()),
        Err(error) => Err(refused(directory, &error)),
    }
}

const DEEPEST: usize = 988;

fn walk(
    tree: &Path,
    raw: &dyn Fn(u8) -> u8,
    visit: &mut dyn FnMut(&Path) -> Result<(), Stop>,
) -> Result<(), Stop> {
    if !is_dir(tree).map_err(|failed| refused(tree, failed.error()))? {
        return Ok(());
    }
    visit(tree)?;
    let mut open = vec![listed(tree, raw)?.into_iter()];
    while let Some(entries) = open.last_mut() {
        let Some((path, kind)) = entries.next() else {
            open.pop();
            continue;
        };
        match step(enters(&path, kind)).map_err(|error| refused(&path, &error))? {
            Step::Leaf => {}
            Step::Leave => {
                open.pop();
            }
            Step::Enter if open.len() > DEEPEST => {
                return Err(Stop::refused(format!(
                    "{}: more than {DEEPEST} directories below {}",
                    path.display(),
                    tree.display()
                )));
            }
            Step::Enter => {
                visit(&path)?;
                open.push(listed(&path, raw)?.into_iter());
            }
        }
    }
    Ok(())
}

fn sources(summary: &Summary<'_>, tree: &Path, module: &str) -> Result<Vec<String>, Stop> {
    let file = format!("{module}.rs");
    let mut sources = Vec::new();
    walk(tree, &identity, &mut |directory| {
        let path = directory.join(&file);
        match status(&path) {
            Ok(Some(_)) => sources.push(summary.source(&path)?),
            Ok(None) => {}
            Err(denied) if denied.error().kind() == ErrorKind::PermissionDenied => {}
            Err(failed) => return Err(refused(&path, failed.error())),
        }
        Ok(())
    })?;
    walk(tree, &identity, &mut |directory| {
        for (path, _) in listed(directory, &identity)? {
            let name = path.file_name().unwrap_or_default();
            if name.as_bytes().ends_with(b".rs") {
                let text = summary.source(&path)?;
                sources.extend(blocks(&text, module).into_iter().map(str::to_owned));
            }
        }
        Ok(())
    })?;
    Ok(sources)
}

/// Each inline block of the module `name` in `text`: from a line that holds, behind spaces and
/// tabs alone, `mod <name> {`, to the first later line that opens with the same indent and `}`.
fn blocks<'t>(text: &'t str, name: &str) -> Vec<&'t str> {
    let opening = format!("mod {name} {{\n");
    let mut found = Vec::new();
    let mut at = 0;
    loop {
        let rest = &text[at..];
        let indent = &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()];
        let end = rest[indent.len()..]
            .starts_with(opening.as_str())
            .then(|| closed(text, at + indent.len() + opening.len(), indent))
            .flatten();
        let next = match end {
            Some(end) => {
                found.push(&text[at..end]);
                end
            }
            None => at,
        };
        match text[next..].find('\n') {
            Some(feed) => at = next + feed + 1,
            None => return found,
        }
    }
}

/// The end of the first line start at or behind `body` at which `indent` and `}` stand.
fn closed(text: &str, body: usize, indent: &str) -> Option<usize> {
    let closing = format!("{indent}}}");
    let mut line_at = body;
    loop {
        if text[line_at..].starts_with(&closing) {
            return Some(line_at + closing.len());
        }
        line_at += text[line_at..].find('\n')? + 1;
    }
}

/// The argument at `index` of each call of `name` in `source`, a definition `fn <name>(` aside.
/// A call is `name(` behind a character that is neither a word character nor `:`, and its
/// arguments end at the commas of its own nesting and at its closing bracket.
fn arguments(source: &str, name: &str, index: usize) -> Vec<String> {
    let opened = format!("{name}(");
    let mut values = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find(&opened) {
        let start = from + found;
        let end = start + opened.len();
        from = end;
        let before = source[..start].chars().next_back();
        if before.is_some_and(|c| is_word(c) || c == ':') || source[..start].ends_with("fn ") {
            continue;
        }
        let (mut depth, mut piece, mut args) = (1usize, end, Vec::new());
        for (offset, c) in source[end..].char_indices() {
            let at = end + offset;
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            }
            if (depth == 1 && c == ',') || depth == 0 {
                args.push(strip_str(&source[piece..at]).to_owned());
                piece = at + c.len_utf8();
            }
            if depth == 0 {
                break;
            }
        }
        if let Some(argument) = args.into_iter().nth(index) {
            values.push(argument);
        }
    }
    values
}

/// The count of sites at each preemption bound `source` states: a bound given as digits or as
/// the constant `PREEMPTION_BOUND`, a bound a helper function takes as a parameter, counted at
/// each call of the helper by the argument in the parameter's place, and each `loom::model(`
/// as an unbounded site.
///
/// # Errors
///
/// `bounds` refuses a bound named by a word where no function stands ahead of it or the last
/// function ahead of it has no such parameter.
fn bounds(source: &str) -> Result<BTreeMap<String, usize>, Stop> {
    let constant = CONSTANT.captures(source).map(|found| found[1].to_owned());
    let mut bounds: BTreeMap<String, usize> = BTreeMap::new();
    for found in BOUND.captures_iter(source) {
        let mut value = found[1].to_owned();
        if value == "PREEMPTION_BOUND"
            && let Some(constant) = &constant
        {
            value.clone_from(constant);
        }
        if isdigit(value.chars().map(u32::from)) {
            *bounds.entry(value).or_default() += 1;
            continue;
        }
        let ahead = &source[..found.get(0).expect("the whole match").start()];
        let helper = FUNCTION.captures_iter(ahead).last().ok_or_else(|| {
            Stop::refused(format!("no function stands ahead of the bound {value}"))
        })?;
        let index = helper[2]
            .split(',')
            .position(|parameter| {
                strip_str(parameter.split(':').next().unwrap_or_default()) == value
            })
            .ok_or_else(|| {
                Stop::refused(format!("the function {} takes no {value}", &helper[1]))
            })?;
        for argument in arguments(source, &helper[1], index) {
            *bounds.entry(argument).or_default() += 1;
        }
    }
    let unbounded = source.matches("loom::model(").count();
    if unbounded > 0 {
        bounds.insert("unbounded (loom::model)".to_owned(), unbounded);
    }
    Ok(bounds)
}

/// For an absolute `name`, `tree` returns `<name>/src` with the spelling produced by [`spelled`].
fn tree(top: &Path, name: &OsStr) -> PathBuf {
    top.join(spelled(&Path::new("crates").join(name).join("src")))
}

/// Prints the Loom module's three lines of bounds, counts and excluded fence controls and the
/// line of its coverage.
///
/// # Errors
///
/// `lines` refuses an inventory that declares no target for the module or whose target stands
/// in another count of crates than one, a module whose source is not exactly one file or
/// inline block, what [`bounds`] refuses, an environment without `LOOM`, and a module name
/// that holds `/` or one of `*?[`.
pub(super) fn lines(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let module = &summary.module;
    let counts = members_of(targets, "the targets")?.get_text(module);
    let declared = member(members(inventory, &["loom"])?, module)?;
    let target = members(declared, &["target"])?;
    let mut crates = Vec::new();
    let ordinary = members(inventory, &["ordinary"])?;
    for (name, held) in members_of(ordinary, "the crates")?.iter() {
        let found = crate::genmc::input::contains(
            members(held, &["targets"])?,
            "a crate's targets",
            target,
            "the module's target",
        )
        .map_err(|error| Stop::refused(error.to_string()))?;
        if found {
            crates.push(name);
        }
    }
    let [name] = crates.as_slice() else {
        return Err(Stop::refused(format!(
            "expected one crate for Loom {}'s target {}, found {}",
            backslashed(module),
            backslashed(&shown(Some(target))),
            crates.len()
        )));
    };
    let module_name = module
        .to_str()
        .filter(|name| !name.contains(['/', '*', '?', '[']))
        .ok_or_else(|| {
            Stop::refused(format!(
                "the module name {} names no source",
                backslashed(module)
            ))
        })?;
    let crate_name = name.to_os().ok_or_else(|| {
        Stop::refused(format!(
            "the crate name {} names no directory",
            backslashed(name)
        ))
    })?;
    let tree = tree(summary.host.top, &crate_name);
    let sources = sources(summary, &tree, module_name)?;
    let [source] = sources.as_slice() else {
        return Err(Stop::refused(format!(
            "expected one source for Loom {module_name}, found {}",
            sources.len()
        )));
    };
    let stated: Vec<String> = bounds(source)?
        .into_iter()
        .map(|(bound, count)| format!("{bound} at {count} sites"))
        .collect();
    let fences = members(declared, &["ignored"])?;
    let loom =
        (summary.host.env)("LOOM").ok_or_else(|| Stop::refused("the environment holds no LOOM"))?;
    let loom = Text::from_os(&loom);
    let stated = stated.join(", ");
    line(
        out,
        &text!(
            "- loom ",
            loom,
            ", LOOM_* cleared, preemption bounds: ",
            stated
        ),
    )?;
    let listed = text!(count(counts, "listed")?, " listed, ");
    let executed = text!(count(counts, "executed")?, " executed, ");
    line(
        out,
        &text!(
            "- ",
            listed,
            executed,
            count(counts, "observed_ignored")?,
            " ignored"
        ),
    )?;
    let excluded = if truthy(fences) {
        join(", ", fences, "the fence controls")?
    } else {
        Text::from("none")
    };
    line(out, &text!("- excluded fence controls: ", excluded))?;
    line(out, &Text::from("- covers the shimmed model only"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::*;
    use crate::paths::tests::Scratch;
    use crate::tools::lane_summary::report::Host;

    #[test]
    fn the_tree_of_a_crate_drops_the_dot_components_and_doubled_slashes_of_its_name() {
        let tree = |top: &str, name: &[u8]| tree(Path::new(top), OsStr::from_bytes(name));
        let rows: [(&str, &[u8], &[u8]); 8] = [
            ("", b"kestrike", b"crates/kestrike/src"),
            ("", b"./kestrike", b"crates/kestrike/src"),
            ("", b"kestrike//.", b"crates/kestrike/src"),
            ("", b"a//b/./c", b"crates/a/b/c/src"),
            ("", b"../kestrike", b"crates/../kestrike/src"),
            ("", b"\xff/.", b"crates/\xff/src"),
            ("", b"/abs//crate", b"/abs/crate/src"),
            ("/top", b"./kestrike", b"/top/crates/kestrike/src"),
        ];
        for (top, name, expected) in rows {
            assert_eq!(tree(top, name).as_os_str().as_bytes(), expected, "{name:?}");
        }
    }

    #[test]
    fn a_spelled_path_keeps_its_components_and_two_leading_slashes_and_is_empty_for_a_dot() {
        let spelled = |path: &[u8]| spelled(Path::new(OsStr::from_bytes(path)));
        let rows: [(&[u8], &[u8]); 9] = [
            (b"", b""),
            (b".", b""),
            (b"././/", b""),
            (b"e/./f//g/", b"e/f/g"),
            (b"/e/./f", b"/e/f"),
            (b"//e//f", b"//e/f"),
            (b"///e", b"/e"),
            (b"e/../f", b"e/../f"),
            (b"e/\xff/.", b"e/\xff"),
        ];
        for (path, expected) in rows {
            assert_eq!(spelled(path).as_os_str().as_bytes(), expected, "{path:?}");
        }
    }

    /// A source file is found by the bytes of its name, so one whose name is no UTF-8 is read
    /// for inline modules like any other.
    #[test]
    fn a_source_is_found_by_the_bytes_of_its_name() {
        let scratch = Scratch::new("loom-names");
        let below = scratch.0.join("below");
        fs::create_dir(&below).expect("the directory is made");
        let block = "mod word_model {\n    odd\n}";
        let odd = below.join(OsString::from_vec(b"\xff.rs".to_vec()));
        for (path, text) in [
            (&odd, block),
            (&scratch.0.join("notes.txt"), block),
            (&scratch.0.join("word_model.rs"), "plain"),
        ] {
            fs::write(path, text).expect("the file is written");
        }
        let host = Host {
            top: &scratch.0,
            env: &|_| None,
            run: &|_| panic!("a read of the sources starts no command"),
        };
        let summary = Summary::new(&host, &Text::new(), PathBuf::new(), &Text::new(), None);
        let found = sources(&summary, &scratch.0, "word_model").expect("the tree reads");
        assert_eq!(found, ["plain", block]);
    }

    #[test]
    fn a_denied_lookup_leaves_the_directory_and_a_lookup_of_nothing_is_a_leaf() {
        assert_eq!(step(Ok(true)).ok(), Some(Step::Enter));
        assert_eq!(step(Ok(false)).ok(), Some(Step::Leaf));
        for code in [libc::ENOENT, libc::ENOTDIR, libc::ELOOP, libc::EBADF] {
            let leaf = step(Err(io::Error::from_raw_os_error(code)));
            assert_eq!(leaf.ok(), Some(Step::Leaf), "{code}");
        }
        for code in [libc::EACCES, libc::EPERM] {
            let left = step(Err(io::Error::from_raw_os_error(code)));
            assert_eq!(left.ok(), Some(Step::Leave), "{code}");
        }
        for code in [libc::EIO, libc::ENOMEM, libc::ENAMETOOLONG] {
            let failed = step(Err(io::Error::from_raw_os_error(code)));
            assert_eq!(
                failed.map_err(|error| error.raw_os_error()),
                Err(Some(code))
            );
        }
    }

    fn preorder(directory: &Path, found: &mut Vec<PathBuf>) {
        found.push(directory.to_path_buf());
        for entry in fs::read_dir(directory).expect("the directory lists") {
            let entry = entry.expect("the directory lists");
            if entry.file_type().expect("the entry has a type").is_dir() {
                preorder(&entry.path(), found);
            }
        }
    }

    /// `walk` visits directories in preorder, taking siblings in `fs::read_dir` order.
    #[test]
    fn the_walk_visits_a_directory_ahead_of_those_it_holds_in_the_order_of_its_listing() {
        let scratch = Scratch::new("loom-order");
        for below in ["a/c/e", "a/d", "b/f", "g"] {
            fs::create_dir_all(scratch.0.join(below)).expect("the directories are made");
        }
        std::os::unix::fs::symlink(scratch.0.join("a"), scratch.0.join("b/link"))
            .expect("the link is made");
        fs::write(scratch.0.join("a/file.rs"), "").expect("the file is written");
        let mut expected = Vec::new();
        preorder(&scratch.0, &mut expected);
        let mut visited = Vec::new();
        walk(&scratch.0, &identity, &mut |directory| {
            visited.push(directory.to_path_buf());
            Ok(())
        })
        .expect("the tree is walked");
        assert_eq!(visited, expected);
        assert_eq!(visited.len(), 8);
    }

    /// For `Kind::Unknown`, `enters` uses the entry's own type to decide whether to descend. A
    /// link is a leaf once the lookup of its target succeeds.
    #[test]
    fn an_entry_of_unknown_type_is_entered_where_its_own_lookup_gives_a_directory() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new("loom-untyped");
        for below in ["a/c", "b"] {
            fs::create_dir_all(scratch.0.join(below)).expect("the directories are made");
        }
        symlink(scratch.0.join("a"), scratch.0.join("b/link")).expect("the link is made");
        symlink("missing", scratch.0.join("dangling")).expect("the link is made");
        fs::write(scratch.0.join("a/file.rs"), "").expect("the file is written");
        let unknown = |name: &str| {
            enters(&scratch.0.join(name), Kind::Unknown).map_err(|error| error.raw_os_error())
        };
        assert_eq!(unknown("a"), Ok(true));
        assert_eq!(unknown("b/link"), Ok(false));
        assert_eq!(unknown("a/file.rs"), Ok(false));
        assert_eq!(unknown("dangling"), Err(Some(libc::ENOENT)));
        assert_eq!(unknown("absent"), Err(Some(libc::ENOENT)));
        let visits = |raw: &dyn Fn(u8) -> u8| {
            let mut visited = Vec::new();
            walk(&scratch.0, raw, &mut |directory| {
                visited.push(directory.to_path_buf());
                Ok(())
            })
            .expect("the tree is walked");
            visited
        };
        let typed = visits(&identity);
        assert_eq!(visits(&|_| libc::DT_UNKNOWN), typed);
        assert_eq!(typed.len(), 4, "{typed:?}");
        let long = scratch.0.join("b/long");
        symlink("a".repeat(300), &long).expect("the link is made");
        let given = fs::metadata(&long).expect_err("the target's lookup fails");
        if given.raw_os_error() != Some(libc::ENAMETOOLONG) {
            println!("skipped: the lookup of a name of 300 bytes gives {given}");
            return;
        }
        let stop = walk(&scratch.0, &|_| libc::DT_UNKNOWN, &mut |_| Ok(()))
            .expect_err("the lookup of the link's target fails");
        assert_eq!(
            (stop.code, stop.stderr),
            (1, format!("{}: {given}", long.display()))
        );
    }

    fn below(base: &Path, length: usize) -> PathBuf {
        let mut path = base.to_path_buf();
        loop {
            let left = length - path.as_os_str().len();
            let taken = match left {
                0 => return path,
                257 => 255,
                left => left.min(256),
            };
            path.push("d".repeat(taken - 1));
        }
    }

    /// A lookup by a path of `PATH_MAX` bytes fails with `ENAMETOOLONG`, and an entry whose
    /// type the listing leaves unknown takes that lookup by its whole path. When the listing
    /// supplies an entry's type, `walk` uses that type directly.
    #[test]
    fn an_entry_of_unknown_type_is_looked_up_by_its_whole_path() {
        const LONGER: usize = 100;
        const ENTRY: &str = "entry";
        let most = usize::try_from(libc::PATH_MAX).expect("a length fits");
        let scratch = Scratch::new("loom-unknown");
        let (short, long) = (scratch.0.join("a"), scratch.0.join("a".repeat(1 + LONGER)));
        let made = below(&short, most - LONGER - 1 - ENTRY.len());
        fs::create_dir_all(&made).expect("the directories are made");
        fs::write(made.join(ENTRY), "").expect("the file is written");
        fs::rename(&short, &long).expect("the directory takes its longer name");
        let held = long.join(
            made.strip_prefix(&short)
                .expect("a path below the directory"),
        );
        let entry = held.join(ENTRY);
        assert_eq!(entry.as_os_str().len(), most);
        let given = listed(&held, &identity).expect("the directory lists");
        assert_eq!(given.len(), 1, "{given:?}");
        let untyped = walk(&scratch.0, &|_| libc::DT_UNKNOWN, &mut |_| Ok(()));
        let mut visited = Vec::new();
        let typed = walk(&scratch.0, &identity, &mut |directory| {
            visited.push(directory.to_path_buf());
            Ok(())
        });
        fs::rename(&long, &short).expect("the directory takes its shorter name");
        let stop = untyped.expect_err("the lookup of the entry fails");
        let reason = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
        assert_eq!(
            (stop.code, stop.stderr),
            (1, format!("{}: {reason}", entry.display()))
        );
        if given[0].1 != Kind::Unknown {
            typed.expect("an entry of a listed type is taken by that type");
            assert!(
                visited.contains(&held),
                "the walk visits {}",
                held.display()
            );
        }
    }
}
