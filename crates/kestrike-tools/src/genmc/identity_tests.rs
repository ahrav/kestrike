use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Host, check_identity};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::command::command;
use crate::genmc::refusal::{Error, parse_json};
use crate::json::{self, Object, Value};
use crate::paths::tests::{Scratch, private_dir};
use crate::red_green::tree::blob_id;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("identity_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const CASES: [&str; 5] = [
    "test_the_declared_toolchain_is_admitted_and_each_drift_is_refused",
    "test_a_shared_llvm_replaced_after_the_build_is_refused",
    "test_a_rustc_that_reports_another_identity_is_refused",
    "test_a_libllvm_bound_elsewhere_at_run_time_is_refused",
    "composed",
];

pub(crate) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(crate) fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

pub(crate) fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

pub(crate) fn count(value: &Value) -> u32 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a u32"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

/// `Places` holds what the recorded placeholders stand for in one row's run: `{top}` is the row's
/// scratch top and `{cwd}` the test process's working directory, each as its path's own bytes and as
/// the text a JSON writer gives that path inside a string.
pub(crate) struct Places {
    top: Vec<u8>,
    cwd: Vec<u8>,
    json_top: Vec<u8>,
    json_cwd: Vec<u8>,
}

impl Places {
    pub(crate) fn new(top: &Path) -> Self {
        let cwd = std::env::current_dir().expect("the working directory reads");
        let planted = fs::symlink_metadata(cwd.join("not found"))
            .is_ok_and(|status| status.file_type().is_symlink());
        assert!(
            !planted,
            "a link named 'not found' stands in the working directory {}, which the row ldd-not-found \
             resolves; remove it or run the cases from another directory",
            cwd.display()
        );
        let escaped = |path: &Path| {
            let line = json::line(&Value::String(Text::from_os(path.as_os_str())));
            line.as_bytes()[1..line.len() - 1].to_vec()
        };
        Self {
            top: top.as_os_str().as_bytes().to_vec(),
            cwd: cwd.as_os_str().as_bytes().to_vec(),
            json_top: escaped(top),
            json_cwd: escaped(&cwd),
        }
    }

    pub(crate) fn top(&self) -> &Path {
        Path::new(std::ffi::OsStr::from_bytes(&self.top))
    }

    /// `expand` replaces each `{top}` and `{cwd}` of `text` with its path, in its JSON string form where
    /// `json` holds. Outside JSON, a quoted path `'{top}...'` takes the quoting Python's `repr` gives
    /// the expanded path, which the sentences of a refusal write.
    pub(crate) fn expand(&self, text: &[u8], json: bool) -> Vec<u8> {
        if !json {
            let mut out = Vec::new();
            let mut rest = text;
            while let Some(at) = rest.windows(6).position(|window| window == b"'{top}") {
                out.extend_from_slice(&self.plain(&rest[..at], false));
                let quoted = &rest[at + 1..];
                let Some(end) = quoted.iter().position(|&byte| byte == b'\'') else {
                    out.extend_from_slice(&self.plain(&rest[at..], false));
                    return out;
                };
                let path = self.plain(&quoted[..end], false);
                let path = Text::from_os(std::ffi::OsStr::from_bytes(&path));
                out.extend_from_slice(path.repr().as_bytes());
                rest = &quoted[end + 1..];
            }
            out.extend_from_slice(&self.plain(rest, false));
            return out;
        }
        self.plain(text, json)
    }

    fn plain(&self, text: &[u8], json: bool) -> Vec<u8> {
        let (top, cwd) = if json {
            (&self.json_top, &self.json_cwd)
        } else {
            (&self.top, &self.cwd)
        };
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.iter().position(|&byte| byte == b'{') {
            out.extend_from_slice(&rest[..at]);
            rest = &rest[at..];
            if let Some(after) = rest.strip_prefix(b"{top}") {
                out.extend_from_slice(top);
                rest = after;
            } else if let Some(after) = rest.strip_prefix(b"{cwd}") {
                out.extend_from_slice(cwd);
                rest = after;
            } else {
                out.push(b'{');
                rest = &rest[1..];
            }
        }
        out.extend_from_slice(rest);
        out
    }
}

/// `bytes` is the content of a recorded file or stream: a text's UTF-8 bytes with its placeholders
/// expanded, in their JSON string form where `json` holds, or decoded `hex` bytes. For objects, `bytes`
/// decodes `hex` when present and otherwise recursively decodes `text`.
pub(crate) fn bytes(spec: &Value, places: &Places, json: bool) -> Vec<u8> {
    match spec {
        Value::String(_) => places.expand(utf8(spec).as_bytes(), json),
        Value::Object(form) if form.get("hex").is_some() => {
            let hex = utf8(at(form, "hex")).as_bytes();
            hex.chunks(2)
                .map(|pair| {
                    let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
                    u8::from_str_radix(pair, 16).expect("a pair of hex digits")
                })
                .collect()
        }
        Value::Object(form) => bytes(at(form, "text"), places, json),
        other => panic!("a file's content, not {other:?}"),
    }
}

/// `content` is the recorded form of a file's bytes: a text where they are UTF-8, else their hex.
pub(crate) fn content(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::String(text.into()),
        Err(error) => {
            let mut form = Object::new();
            form.insert(
                "hex",
                Value::String(crate::python::hex(error.as_bytes()).into()),
            );
            Value::Object(form)
        }
    }
}

/// `expected` is the recorded evidence `after` with its placeholders expanded: the text of a file
/// named `*.json` takes the JSON string form of each path, since the writer escapes what it writes there.
fn expected(after: &Value, places: &Places) -> Value {
    match after {
        Value::Null => Value::Null,
        Value::Object(names) => Value::Object(expected_entries(names, places)),
        file => content(bytes(file, places, false)),
    }
}

fn expected_entries(names: &Object, places: &Places) -> Object {
    let mut found = Object::new();
    for (name, entry) in names.iter() {
        let value = match entry {
            Value::Object(form) if form.get("link").is_some() => {
                let mut link = Object::new();
                link.insert("link", content(bytes(at(form, "link"), places, false)));
                Value::Object(link)
            }
            Value::Object(form) if form.get("directory").is_some() => {
                let mut directory = Object::new();
                let inner = expected_entries(members(at(form, "directory")), places);
                directory.insert("directory", Value::Object(inner));
                Value::Object(directory)
            }
            file => {
                let json = name.to_str().is_some_and(|name| name.ends_with(".json"));
                content(bytes(file, places, json))
            }
        };
        found.insert(name.clone(), value);
    }
    found
}

/// `place` makes each missing parent of `path` with mode 0700, then the file, directory or link that
/// `spec` records, with the placeholders expanded in a text and a link's target, in their JSON string
/// form in a file named `*.json`. A file takes mode 0600,
/// or the spec's own mode of 0, 0600 or 0644, set through its open handle after the write; a file of
/// mode 0755 goes through [`script`], so the test process holds no descriptor of it open for writing
/// when a row starts it. A directory takes mode 0700, or the spec's own mode of 0500 or 0700.
///
/// # Panics
///
/// `place` panics on a link whose target is neither one component nor a path under the top, and on
/// another mode.
pub(crate) fn place(path: &Path, spec: &Value, places: &Places) {
    let parent = path.parent().expect("a placed file has a parent");
    let mut missing: Vec<&Path> = parent
        .ancestors()
        .take_while(|ancestor| fs::symlink_metadata(ancestor).is_err())
        .collect();
    missing.reverse();
    for ancestor in missing {
        private_dir(ancestor).expect("the parents are made");
    }
    if let Value::Object(form) = spec {
        if let Some(target) = form.get("link") {
            let target = PathBuf::from(OsString::from_vec(bytes(target, places, false)));
            let under = target
                .strip_prefix(places.top())
                .is_ok_and(|below| relative(below).is_some());
            assert!(
                under || (relative(&target).is_some() && target.components().count() == 1),
                "a recorded link leads to one name or under the top, not {target:?}"
            );
            symlink(target, path).expect("the link is made");
            return;
        }
        if form.get("directory").is_some() {
            private_dir(path).expect("the directory is made");
            if let Some(mode) = form.get("mode") {
                let mode = count(mode);
                assert!(
                    [0o300, 0o500, 0o700].contains(&mode),
                    "a recorded directory's mode is 0300, 0500 or 0700, not {mode:o}"
                );
                fs::set_permissions(path, Permissions::from_mode(mode))
                    .expect("the directory's mode is set");
            }
            return;
        }
    }
    let mode = match spec {
        Value::Object(form) if form.get("mode").is_some() => count(at(form, "mode")),
        _ => 0o600,
    };
    let json = path
        .extension()
        .is_some_and(|extension| extension == "json");
    let content = bytes(spec, places, json);
    if mode == 0o755 {
        script(
            path,
            std::str::from_utf8(&content).expect("a stand-in is UTF-8"),
        );
        return;
    }
    assert!(
        [0, 0o600, 0o644].contains(&mode),
        "a recorded mode is 0, 0600, 0644 or 0755, not {mode:o}"
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&content).expect("the file is written");
    file.set_permissions(Permissions::from_mode(mode))
        .expect("the mode is set");
}

/// `relative` returns `path` where each of its components is a normal name, and `None` for an empty
/// path, an absolute path, or a path with a leading `.` or any `..` component. `Path::components`
/// skips interior and trailing `.` segments, so `relative` accepts `a/./b` and returns it unchanged.
pub(crate) fn relative(path: &Path) -> Option<&Path> {
    let normal = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (normal && path.components().next().is_some()).then_some(path)
}

/// `overlaid` is a recorded document's shared `top` with a row's `edits`: an edit replaces a file's
/// spec, and `null` removes the file; the files stand in the order of their names.
pub(crate) fn overlaid<'a>(top: &'a Object, edits: &'a Object) -> Vec<(&'a Text, &'a Value)> {
    let mut files: Vec<(&Text, &Value)> = top.iter().map(|(name, spec)| (name, spec)).collect();
    for (name, spec) in edits.iter() {
        files.retain(|(kept, _)| *kept != name);
        if !matches!(spec, Value::Null) {
            files.push((name, spec));
        }
    }
    files.sort_unstable_by(|left, right| left.0.cmp(right.0));
    files
}

/// `environ_of` is the row's `env` with each value's placeholders expanded in their plain form.
pub(crate) fn environ_of(row: &Object, places: &Places) -> Environ {
    members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            (
                OsString::from(name.to_str().expect("a name is UTF-8")),
                OsString::from_vec(places.expand(utf8(value).as_bytes(), false)),
            )
        })
        .collect()
}

/// `listing` returns the recorded value for `path`: `null` for a missing path, a file's contents, or a
/// directory's entries by name. `listing` follows a directory symlink at `path` itself, which must lead
/// under `top`, and panics on a special file ahead of any open.
fn listing(path: &Path, top: &Path) -> Value {
    let status = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Value::Null,
        Err(error) => panic!("{}: {error}", path.display()),
        Ok(status) => status,
    };
    if status.file_type().is_symlink() {
        let target = fs::canonicalize(path).expect("the evidence link resolves");
        assert!(
            target.starts_with(top),
            "the evidence link {} leads to {}, outside the top",
            path.display(),
            target.display()
        );
    }
    let followed = fs::metadata(path).expect("the evidence has a status");
    if followed.is_dir() {
        Value::Object(entries(path))
    } else {
        assert!(followed.is_file(), "{} is a special file", path.display());
        content(fs::read(path).expect("the file reads"))
    }
}

fn entries(directory: &Path) -> Object {
    let mut names: Vec<OsString> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("the directory lists").file_name())
        .collect();
    names.sort_unstable();
    let mut found = Object::new();
    for name in names {
        let path = directory.join(&name);
        let kind = fs::symlink_metadata(&path).expect("the entry has a status");
        let value = if kind.file_type().is_symlink() {
            let target = fs::read_link(&path).expect("the link reads");
            let mut form = Object::new();
            form.insert("link", content(target.into_os_string().into_vec()));
            Value::Object(form)
        } else if kind.is_dir() {
            let mut form = Object::new();
            form.insert("directory", Value::Object(entries(&path)));
            Value::Object(form)
        } else {
            assert!(kind.is_file(), "{} is a special file", path.display());
            content(fs::read(&path).expect("the file reads"))
        };
        found.insert(name.to_str().expect("a recorded name is UTF-8"), value);
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) exit: u8,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// `Run` is the entry's outcome on a row beside the recorded one, both under the row's own top.
struct Run {
    entry: Ended,
    recorded: Ended,
    after: Value,
    overwritten: Vec<PathBuf>,
    places: Places,
    _scratch: Scratch,
}

/// `argument` is a recorded argument's bytes: a text with its placeholders expanded, or a `prefix` text
/// with its placeholders expanded, followed by the decoded `hex` bytes. The suffix may contain
/// non-UTF-8 bytes.
pub(crate) fn argument(arg: &Value, places: &Places) -> Vec<u8> {
    match arg {
        Value::Object(form) => {
            let mut bytes = places.expand(utf8(at(form, "prefix")).as_bytes(), false);
            bytes.extend(self::bytes(
                &Value::Object(form.without("prefix")),
                places,
                false,
            ));
            bytes
        }
        _ => places.expand(utf8(arg).as_bytes(), false),
    }
}

/// `denies` returns `true` by default. For mode 0, it returns `true` if `File::open(path)` fails. For a
/// directory spec with mode 0300, it returns `true` if the listing fails. For a directory spec with mode
/// 0500, `denies` returns `true` if exclusive creation of `.probe` fails, and removes a `.probe` it made.
pub(crate) fn denies(path: &Path, spec: &Value) -> bool {
    let Value::Object(form) = spec else {
        return true;
    };
    match form.get("mode").map(count) {
        Some(0) => File::open(path).is_err(),
        Some(0o300) if form.get("directory").is_some() => fs::read_dir(path).is_err(),
        Some(0o500) if form.get("directory").is_some() => {
            let probe = path.join(".probe");
            let made = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&probe);
            if made.is_ok() {
                fs::remove_file(&probe).expect("the probe is removed");
            }
            made.is_err()
        }
        _ => true,
    }
}

/// `entered` places the row's files under a scratch top in `parent`, or in the temporary directory for
/// `None`, calls the entry on the row's arguments and environment, and lists the row's evidence path once
/// the entry returns. It returns `None` if any mode-0 read probe, mode-0300 listing probe or mode-0500
/// file creation probe of [`denies`] succeeds.
///
/// # Panics
///
/// `entered` panics on a top whose path holds a `:`, which splits the `PATH` entries a row builds from
/// it, and on two recorded names that normalize to one path.
fn entered(row: &Object, parent: Option<&Path>) -> Option<Run> {
    let scratch = parent.map_or_else(
        || Scratch::new("genmc-identity"),
        |parent| Scratch::under(parent, "genmc-identity"),
    );
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    assert!(
        separable(&top),
        "the scratch top {} holds a ':', which splits a PATH entry; set TMPDIR to a directory whose path \
         holds none",
        top.display()
    );
    let places = Places::new(&top);
    let mut files: Vec<(&str, &Value)> = members(at(row, "files"))
        .iter()
        .map(|(name, spec)| (name.to_str().expect("a file name is UTF-8"), spec))
        .collect();
    files.sort_unstable_by_key(|(name, _)| *name);
    let mut normalized: Vec<Vec<Component<'_>>> = files
        .iter()
        .map(|(name, _)| Path::new(name).components().collect())
        .collect();
    normalized.sort_unstable();
    let count = normalized.len();
    normalized.dedup();
    assert_eq!(normalized.len(), count, "two recorded names name one path");
    let mut denied = true;
    for (name, spec) in &files {
        let path = top.join(relative(Path::new(name)).expect("a recorded file name is relative"));
        place(&path, spec, &places);
        denied &= denies(&path, spec);
    }
    if !denied {
        restore(&top, &files);
        return None;
    }
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(argument(arg, &places)))
        .collect();
    let environ: Environ = members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            (
                OsString::from(name.to_str().expect("a name is UTF-8")),
                OsString::from_vec(places.expand(utf8(value).as_bytes(), false)),
            )
        })
        .collect();
    let evidence = utf8(at(row, "evidence"));
    let evidence = relative(Path::new(evidence)).expect("a recorded evidence path is relative");
    let seeded = held_open(&top.join(evidence));
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
    let after = listing(&top.join(evidence), &top);
    let overwritten = overwritten(seeded);
    restore(&top, &files);
    unnest(&top, &files);
    let recorded = ended(row, &places);
    Some(Run {
        entry: Ended {
            exit,
            stdout,
            stderr,
        },
        recorded,
        after,
        overwritten,
        places,
        _scratch: scratch,
    })
}

/// `separable` holds where `path` can stand as one entry of a `PATH`.
pub(crate) fn separable(path: &Path) -> bool {
    !path.as_os_str().as_bytes().contains(&b':')
}

/// `held_open` returns the path, the open file and the bytes read through it for each regular file it can
/// open directly under `evidence`, the file rewound to its start.
fn held_open(evidence: &Path) -> Vec<(PathBuf, File, Vec<u8>)> {
    let Ok(listed) = fs::read_dir(evidence) else {
        return Vec::new();
    };
    let mut held = Vec::new();
    for entry in listed {
        let path = entry.expect("the evidence lists").path();
        let regular = fs::symlink_metadata(&path).is_ok_and(|status| status.is_file());
        if regular && let Ok(mut file) = File::open(&path) {
            let mut bytes = Vec::new();
            io::Read::read_to_end(&mut file, &mut bytes).expect("a seeded evidence file reads");
            io::Seek::rewind(&mut file).expect("the held descriptor rewinds");
            held.push((path, file, bytes));
        }
    }
    held
}

/// `overwritten` returns each seeded path whose held descriptor now reads bytes other than the seed's;
/// the comparison follows the original file across renames and detects changes to its final contents.
fn overwritten(seeded: Vec<(PathBuf, File, Vec<u8>)>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (path, mut file, bytes) in seeded {
        let mut now = Vec::new();
        io::Read::read_to_end(&mut file, &mut now).expect("the held descriptor reads");
        if now != bytes {
            found.push(path);
        }
    }
    found
}

/// `restore` sets the mode 0700 on each directory spec of `files` that records a mode.
fn restore(top: &Path, files: &[(&str, &Value)]) {
    for (name, spec) in files {
        if let Value::Object(form) = spec
            && form.get("directory").is_some()
            && form.get("mode").is_some()
        {
            fs::set_permissions(top.join(name), Permissions::from_mode(0o700))
                .expect("the directory's mode is restored");
        }
    }
}

/// `unnest` removes each planted file more than 64 components deep during the scan. It collects the
/// planted directories and the ancestors deeper than 64 components in one list, sorts the list deepest
/// first and by path, drops the duplicates, and calls `remove_dir` in that order, so the directory at
/// depth 64 stays for the scratch cleanup.
fn unnest(top: &Path, files: &[(&str, &Value)]) {
    let mut directories: Vec<PathBuf> = Vec::new();
    for (name, _) in files {
        let parts = Path::new(name).components().count();
        if parts <= 64 {
            continue;
        }
        let path = top.join(name);
        let status = fs::symlink_metadata(&path).expect("the deep entry has a status");
        if status.is_dir() {
            directories.push(path.clone());
        } else {
            fs::remove_file(&path).expect("the deep file is removed");
        }
        let mut ancestor = path;
        for _ in 64..parts - 1 {
            ancestor.pop();
            directories.push(ancestor.clone());
        }
    }
    directories.sort_unstable_by(|left, right| {
        let depth = |path: &PathBuf| path.components().count();
        depth(right).cmp(&depth(left)).then_with(|| left.cmp(right))
    });
    directories.dedup();
    for directory in directories {
        fs::remove_dir(&directory).expect("a level of the deep chain is removed");
    }
}

/// `ended` reads the recorded exit and streams of `outcome`, and requests JSON path escaping for
/// `stdout` when the recorded `stdout` is a string starting with `{`.
pub(crate) fn ended(outcome: &Object, places: &Places) -> Ended {
    let stdout = at(outcome, "stdout");
    let json = matches!(stdout, Value::String(text) if text.to_str().is_some_and(|text| text.starts_with('{')));
    Ended {
        exit: u8::try_from(count(at(outcome, "exit"))).expect("an exit fits a u8"),
        stdout: bytes(stdout, places, json),
        stderr: bytes(at(outcome, "stderr"), places, false),
    }
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage text.
pub(crate) fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(members(at(&RECORDED, "recorded")), "edits")) {
        let pair = items(edit);
        text = text.replace(utf8(&pair[0]), utf8(&pair[1]));
    }
    crate::genmc::command::tests::seven(text.as_bytes())
}

/// `errno_at` is the number of an `[Errno N]` that opens `rest`, the script's words behind a row's kept
/// text.
fn errno_at(rest: &str) -> Option<&str> {
    let (number, _) = rest.strip_prefix("[Errno ")?.split_once(']')?;
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(number)
}

pub(crate) fn one_line(stderr: &[u8], kept: &[u8]) -> bool {
    stderr.starts_with(kept)
        && stderr.len() > kept.len() + 1
        && stderr.ends_with(b"\n")
        && stderr.iter().filter(|&&byte| byte == b'\n').count() == 1
}

/// `Outcome` is a row's replay: held, failed with what the entry gave, or not replayed under this
/// process's credentials.
enum Outcome {
    Held,
    Failed(String),
    Unreplayed(String),
}

/// A row of letter `"v"` passes only where the entry's outcome differs from the script's recorded one in
/// its exit status, stdout, stderr, or the evidence left after execution.
fn replay(row: &Object, parent: Option<&Path>) -> Outcome {
    let name = utf8(at(row, "name"));
    let Some(Run {
        entry,
        recorded,
        after,
        overwritten,
        places,
        _scratch,
    }) = entered(row, parent)
    else {
        return Outcome::Unreplayed(name.to_owned());
    };
    let mut stated_after = at(row, "after");
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some("u") => {
            entry
                == Ended {
                    exit: recorded.exit,
                    stdout: edited(&recorded.stdout),
                    stderr: edited(&recorded.stderr),
                }
        }
        Some("t") => {
            recorded.exit == 1
                && recorded.stderr.starts_with(b"Traceback")
                && entry.exit == 1
                && entry.stdout == recorded.stdout
                && one_line(&entry.stderr, b"judge-genmc: ")
        }
        Some("w" | "o") => {
            let kept_text = utf8(at(row, "kept"));
            let kept = places.expand(kept_text.as_bytes(), false);
            let errno = utf8(at(row, "stderr"))
                .strip_prefix(kept_text)
                .and_then(errno_at)
                .map(|number| format!("(os error {number})\n"));
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(&kept)
                && one_line(&entry.stderr, &kept)
                && errno.is_none_or(|errno| entry.stderr.ends_with(errno.as_bytes()))
        }
        Some("p") => {
            let stated = bytes(at(members(at(row, "entry")), "stderr"), &places, false);
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && entry.stderr == stated
                && recorded.stderr != stated
        }
        Some("v") => {
            let stated = members(at(row, "entry"));
            if let Some(after) = stated.get("after") {
                stated_after = after;
            }
            let stated = ended(stated, &places);
            entry == stated && (entry != recorded || stated_after != at(row, "after"))
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let letter = row.get("differs").map(utf8);
    assert!(
        !matches!(letter, Some("t" | "w" | "o")) || row.get("line").is_some(),
        "{name}: a row of letter t, w or o records the entry's line"
    );
    let line = row
        .get("line")
        .is_none_or(|line| entry.stderr == places.expand(utf8(line).as_bytes(), false));
    let kept = after == expected(stated_after, &places);
    if held && line && kept && overwritten.is_empty() {
        Outcome::Held
    } else {
        Outcome::Failed(format!(
            "{name}: exit {}, stdout {:?}, stderr {:?}, leaves {}, overwrites in place {overwritten:?}",
            entry.exit,
            String::from_utf8_lossy(&entry.stdout),
            String::from_utf8_lossy(&entry.stderr),
            json::line(&after)
        ))
    }
}

/// `replayed` holds the entry to every row the document records for the Python case `case`, and
/// reports by name each row this process's credentials cannot replay.
fn replayed(case: &str) {
    let named: Vec<&Object> = rows().filter(|row| utf8(at(row, "case")) == case).collect();
    assert!(!named.is_empty(), "the document records rows of {case}");
    let mut failed = Vec::new();
    for row in named {
        match replay(row, None) {
            Outcome::Held => {}
            Outcome::Failed(why) => failed.push(why),
            Outcome::Unreplayed(name) => {
                println!(
                    "the row {name} is not replayed: its planted modes do not bind this process"
                );
            }
        }
    }
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn the_declared_toolchain_is_admitted_and_each_drift_is_refused() {
    replayed(CASES[0]);
}

#[test]
fn a_shared_llvm_replaced_after_the_build_is_refused() {
    replayed(CASES[1]);
}

#[test]
fn a_rustc_that_reports_another_identity_is_refused() {
    replayed(CASES[2]);
}

#[test]
fn a_libllvm_bound_elsewhere_at_run_time_is_refused() {
    replayed(CASES[3]);
}

#[test]
fn the_entry_holds_every_composed_row() {
    replayed(CASES[4]);
}

/// `CENSUS` gives the expected row count for each `differs` value; `-` counts rows that omit `differs`.
const CENSUS: [(&str, usize); 7] = [
    ("-", 80),
    ("o", 1),
    ("p", 4),
    ("t", 6),
    ("u", 7),
    ("v", 12),
    ("w", 11),
];

#[test]
fn the_document_names_its_recording_and_each_row_its_case_and_defect() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let differs = members(at(head, "differs"));
    let mut names: Vec<&str> = Vec::new();
    let mut census: Vec<(&str, usize)> = CENSUS.iter().map(|(letter, _)| (*letter, 0)).collect();
    for row in rows() {
        let letter = row.get("differs").map_or("-", utf8);
        if letter != "-" {
            assert!(differs.get(letter).is_some(), "{letter:?}");
        }
        let slot = census
            .iter_mut()
            .find(|(known, _)| *known == letter)
            .unwrap_or_else(|| panic!("a letter of the census, not {letter}"));
        slot.1 += 1;
        assert!(CASES.contains(&utf8(at(row, "case"))), "{row:?}");
        assert!(!utf8(at(row, "defect")).is_empty(), "{row:?}");
        names.push(utf8(at(row, "name")));
    }
    assert_eq!(census, CENSUS);
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
}

/// `recorded.scripts` names [`RECORDED_SCRIPT`] for `scripts/judge-genmc.py` and [`RECORDED_RC11`] for
/// `scripts/judge-rc11.py`; `scripts/hit-gate.py`, which the recorder loaded beside them, must hash in
/// the working tree to the SHA-1 blob ID recorded for that path.
#[test]
fn the_document_names_the_blob_of_each_script_the_tree_holds() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scripts = members(at(members(at(&RECORDED, "recorded")), "scripts"));
    assert_eq!(utf8(at(scripts, "scripts/judge-genmc.py")), RECORDED_SCRIPT);
    assert_eq!(utf8(at(scripts, "scripts/judge-rc11.py")), RECORDED_RC11);
    for script in ["scripts/hit-gate.py"] {
        assert_eq!(
            utf8(at(scripts, script)),
            entry_blob(&top, script),
            "{script} differs from the blob the rows ran beside {RECORDED_SCRIPT}: restore the file, or read \
             the change against the rows it touches and, where they still hold, pin its new blob in this \
             case as a literal, leaving the document's head as recorded"
        );
    }
}

/// `RECORDED_SCRIPT` is the SHA-1 blob ID of the `scripts/judge-genmc.py` whose commands the recorded rows
/// in this module and the judgment ran.
pub(crate) const RECORDED_SCRIPT: &str = "73aa6e1bcc6fd38f194ab46b798737695c099707";

/// `RECORDED_RC11` is the SHA-1 blob ID of the `scripts/judge-rc11.py` that the recorders of this module's
/// documents loaded beside [`RECORDED_SCRIPT`].
pub(crate) const RECORDED_RC11: &str = "760007728e15658de02779c576dee08de4b85a9a";

/// `entry_blob` opens the entry `name` under `top` with `O_NOFOLLOW`, requires the opened descriptor to
/// be a regular file, and returns the SHA-1 blob ID of the bytes it reads through that descriptor.
pub(crate) fn entry_blob(top: &Path, name: &str) -> String {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(top.join(name))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let opened = file
        .metadata()
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert!(opened.is_file(), "{name} is no regular file");
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    blob_id::<Sha1>(&bytes)
}

fn admitted_record(places: &Places) -> Value {
    let row = rows()
        .find(|row| utf8(at(row, "name")) == "admitted")
        .expect("the document records the admitted row");
    let text = bytes(
        at(members(at(row, "files")), "toolchain/identity.json"),
        places,
        true,
    );
    parse_json(&String::from_utf8(text).expect("the admitted record is UTF-8"))
        .expect("the admitted record is JSON")
}

fn refusal(checked: Result<(), Error>) -> String {
    match checked {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// The record must equal the one provisioned under the lane's toolchain before any file it names is
/// hashed. A `clang` mismatch triggers the provisioned-record refusal. Matching records reach the `rustc`
/// check, which fails because the scratch top lacks the binary.
#[test]
fn a_record_other_than_the_provisioned_one_is_refused() {
    let scratch = Scratch::new("genmc-identity");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let record = admitted_record(&places);
    let mut other = record.clone();
    if let Value::Object(members) = &mut other {
        members.insert("clang", Value::String("clang version 22.1.9".into()));
    }
    let equal = match &record {
        Value::Object(members) => {
            let mut reversed = Object::new();
            let ordered: Vec<_> = members.iter().collect();
            for (key, value) in ordered.into_iter().rev() {
                reversed.insert(key.clone(), value.clone());
            }
            Value::Object(reversed)
        }
        other => panic!("the admitted record is an object, not {other:?}"),
    };
    assert_ne!(
        equal, record,
        "the distinct record orders its members otherwise"
    );
    assert!(crate::python::equal(&equal, &record));
    let toolchain = "/toolchain".into();
    let environ = Environ::new();
    let lane = |provisioned| Host::Lane {
        toolchain: &toolchain,
        provisioned,
        environ: &environ,
    };
    let expected = json::parse(utf8(at(
        members(at(
            rows().next().expect("the document records rows"),
            "files",
        )),
        "verification/genmc/expected.json",
    )))
    .expect("the declaration is JSON");
    assert_eq!(
        refusal(check_identity(&top, &expected, &record, &lane(&other))),
        "the toolchain record differs from the identity provisioned at /toolchain"
    );
    for provisioned in [&record, &equal] {
        assert_eq!(
            refusal(check_identity(&top, &expected, &record, &lane(provisioned))),
            "the rustc binary changed since the recipe recorded it"
        );
    }
}

#[test]
fn spelled_joins_as_pathlib_joins() {
    for (text, joined) in [
        ("/", "/bin/rustc"),
        ("//", "//bin/rustc"),
        ("///x", "/x/bin/rustc"),
        ("a//./b/", "a/b/bin/rustc"),
        ("", "bin/rustc"),
        ("../x/.", "../x/bin/rustc"),
        ("//a/./b", "//a/b/bin/rustc"),
    ] {
        assert_eq!(
            super::spelled(&Text::from(text), "bin/rustc"),
            Text::from(joined),
            "{text:?}"
        );
    }
}

#[test]
fn digest_of_hashes_every_block_of_a_file() {
    let scratch = Scratch::new("genmc-identity-digest");
    for length in [0, super::BLOCK, 2 * super::BLOCK + 17] {
        let bytes: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
        let path = scratch.0.join(format!("f{length}"));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .expect("the file is made");
        file.set_permissions(Permissions::from_mode(0o600))
            .expect("the file's mode is set");
        file.write_all(&bytes).expect("the file is written");
        let found = super::digest_of(&path, &mut [0; 7]).expect("the file hashes");
        assert_eq!(found, Some(crate::python::hexdigest(&bytes)), "{length}");
        let found = super::digest_of(&path, &mut vec![0; super::BLOCK]).expect("the file hashes");
        assert_eq!(found, Some(crate::python::hexdigest(&bytes)), "{length}");
    }
}

/// A read into an empty block returns 0 for a file that holds bytes, which `streamed` would take as
/// the file's end, so `digest_of` panics on an empty block.
#[test]
fn digest_of_refuses_an_empty_block() {
    let scratch = Scratch::new("genmc-identity-empty-block");
    let path = scratch.0.join("f");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .expect("the file is made");
    file.set_permissions(Permissions::from_mode(0o600))
        .expect("the file's mode is set");
    file.write_all(b"bytes").expect("the file is written");
    let refused = std::panic::catch_unwind(|| super::digest_of(&path, &mut []));
    let message = refused.expect_err("an empty block is refused");
    assert_eq!(
        message.downcast_ref::<&str>(),
        Some(&"a digest reads into a block of at least one byte")
    );
    let found = super::digest_of(&path, &mut [0; 1]).expect("the file hashes");
    assert_eq!(found, Some(crate::python::hexdigest(b"bytes")));
}

#[test]
fn unnest_removes_two_files_of_one_deep_directory_and_a_deep_directory() {
    let scratch = Scratch::new("genmc-identity-unnest");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let deep = vec!["d"; 69].join("/");
    let names = [
        format!("{deep}/a.rs"),
        format!("{deep}/b.rs"),
        format!("{deep}/e"),
    ];
    let file = Value::String("deep\n".into());
    let mut directory = Object::new();
    directory.insert("directory", Value::Bool(true));
    let directory = Value::Object(directory);
    let specs = [&file, &file, &directory];
    for (name, spec) in names.iter().zip(specs) {
        place(&top.join(name), spec, &places);
    }
    let files: Vec<(&str, &Value)> = names.iter().map(String::as_str).zip(specs).collect();
    unnest(&top, &files);
    let kept = top.join(vec!["d"; 64].join("/"));
    let left: Vec<_> = fs::read_dir(&kept)
        .expect("the directory at depth 64 stays")
        .collect();
    assert!(left.is_empty(), "the deep chain is removed: {left:?}");
}

#[test]
fn a_top_with_a_colon_is_refused_and_one_without_is_taken() {
    assert!(!separable(Path::new("/scratch/a:b/top")));
    assert!(separable(Path::new("/scratch/a b'\"\u{e9}/top")));
    let scratch = Scratch::new("genmc-identity-colon");
    let parent = scratch.0.join("a:b");
    private_dir(&parent).expect("the parent is made");
    let row = rows()
        .find(|row| utf8(at(row, "name")) == "admitted")
        .expect("the document records the admitted row");
    let replayed = std::panic::catch_unwind(|| matches!(replay(row, Some(&parent)), Outcome::Held));
    assert!(
        panic_words(replayed).contains("holds a ':', which splits a PATH entry"),
        "a row under a top that holds a ':' is refused before it is entered"
    );
}

/// `panic_words` returns the text of a `String` or `&str` panic payload and an empty string for any
/// other panic payload.
///
/// # Panics
///
/// `panic_words` panics when `caught` is `Ok(_)`.
pub(crate) fn panic_words<T>(caught: std::thread::Result<T>) -> String {
    let Err(payload) = caught else {
        panic!("the call panics");
    };
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|words| (*words).to_owned())
        })
        .unwrap_or_default()
}

#[test]
fn an_errno_is_read_where_it_opens_the_script_words() {
    assert_eq!(
        errno_at("[Errno 2] No such file or directory: 'x'"),
        Some("2")
    );
    assert_eq!(
        errno_at("Command '['/s[Errno 99]/rustc', '-vV']' returned non-zero exit status 1."),
        None
    );
    assert_eq!(errno_at("[Errno ] x"), None);
}

#[test]
fn the_observer_refuses_a_special_file_and_a_root_link_out_of_the_top() {
    let scratch = Scratch::new("genmc-identity-observer");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let evidence = top.join("evidence");
    private_dir(&evidence).expect("the evidence is made");
    assert_eq!(listing(&evidence, &top), Value::Object(Object::new()));
    crate::genmc::case::tests::socket_at(&evidence.join("s"));
    let observed = std::panic::catch_unwind(|| listing(&evidence, &top));
    assert!(
        panic_words(observed).ends_with("is a special file"),
        "a socket in the evidence is refused as a special file"
    );
    let observed = std::panic::catch_unwind(|| listing(&evidence.join("s"), &top));
    assert!(
        panic_words(observed).ends_with("is a special file"),
        "a socket at the observed path is refused as a special file"
    );
    let outside = Scratch::new("genmc-identity-outside");
    symlink(&outside.0, top.join("linked")).expect("the link is made");
    let observed = std::panic::catch_unwind(|| listing(&top.join("linked"), &top));
    assert!(observed.is_err(), "a link out of the top is refused");
    fs::remove_file(evidence.join("s")).expect("the socket is removed");
    symlink(&evidence, top.join("inside")).expect("the link is made");
    assert!(matches!(
        listing(&top.join("inside"), &top),
        Value::Object(_)
    ));
}

#[test]
fn rows_replay_under_a_top_whose_path_needs_quoting() {
    let scratch = Scratch::new("genmc-identity-quoted");
    let parent = scratch.0.join("a b'\"\u{e9}");
    private_dir(&parent).expect("the parent is made");
    for name in ["admitted", "evidence-link-at-identity"] {
        let row = rows()
            .find(|row| utf8(at(row, "name")) == name)
            .unwrap_or_else(|| panic!("the document records the row {name}"));
        match replay(row, Some(&parent)) {
            Outcome::Held => {}
            Outcome::Failed(why) => panic!("{why}"),
            Outcome::Unreplayed(name) => panic!("{name} is not replayed"),
        }
    }
}

/// Python decodes the name of bytes EE 80 80 FE as U+E000 U+DCFE and the name of the byte FF as U+DCFF,
/// so by code points the byte FF's name sorts first, where by bytes the other one does; `tree` refuses
/// the first name outside UTF-8 it reaches, and its error quotes the byte FF's name.
#[test]
fn tree_orders_names_by_their_decoded_code_points() {
    let scratch = Scratch::new("genmc-identity-tree");
    let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let (first, second) = (&b"\xff"[..], &b"\xee\x80\x80\xfe"[..]);
    for name in [first, second] {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.join(OsString::from_vec(name.to_vec())))
            .expect("the file is made");
        file.write_all(b"x\n").expect("the file is written");
    }
    let quoted = |name: &[u8]| Text::from_os(std::ffi::OsStr::from_bytes(name)).repr();
    let refused = match super::tree(&root) {
        Err(Error::Value(refused)) => refused,
        other => panic!("a name outside UTF-8 is refused, not {other:?}"),
    };
    assert!(
        refused.contains(&quoted(first)) && !refused.contains(&quoted(second)),
        "the byte FF's name is refused first: {refused}"
    );
}
