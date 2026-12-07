use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Host, check_identity};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::command::command;
use crate::genmc::refusal::{Error, parse_json};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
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

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn count(value: &Value) -> u32 {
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
struct Places {
    top: Vec<u8>,
    cwd: Vec<u8>,
    json_top: Vec<u8>,
    json_cwd: Vec<u8>,
}

impl Places {
    fn new(top: &Path) -> Self {
        let cwd = std::env::current_dir().expect("the working directory reads");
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

    fn top(&self) -> &Path {
        Path::new(std::ffi::OsStr::from_bytes(&self.top))
    }

    /// `expand` replaces each `{top}` and `{cwd}` of `text` with its path, in its JSON string form where
    /// `json` holds. Outside JSON, a quoted path `'{top}...'` takes the quoting Python's `repr` gives
    /// the expanded path, which the sentences of a refusal write.
    fn expand(&self, text: &[u8], json: bool) -> Vec<u8> {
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
fn bytes(spec: &Value, places: &Places, json: bool) -> Vec<u8> {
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
fn content(bytes: Vec<u8>) -> Value {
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
fn place(path: &Path, spec: &Value, places: &Places) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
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
            DirBuilder::new()
                .mode(0o700)
                .create(path)
                .expect("the directory is made");
            if let Some(mode) = form.get("mode") {
                let mode = count(mode);
                assert!(
                    [0o500, 0o700].contains(&mode),
                    "a recorded directory's mode is 0500 or 0700, not {mode:o}"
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
fn relative(path: &Path) -> Option<&Path> {
    let normal = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (normal && path.components().next().is_some()).then_some(path)
}

/// `listing` returns the recorded value for `path`: `null` for a missing path, a file's contents, or a
/// directory's entries by name. `listing` follows a directory symlink at `path` itself.
fn listing(path: &Path) -> Value {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Value::Null,
        Err(error) => panic!("{}: {error}", path.display()),
        Ok(_) => {}
    }
    if fs::metadata(path).is_ok_and(|found| found.is_dir()) {
        Value::Object(entries(path))
    } else {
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
            content(fs::read(&path).expect("the file reads"))
        };
        found.insert(name.to_str().expect("a recorded name is UTF-8"), value);
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    exit: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// `Run` is the entry's outcome on a row beside the recorded one, both under the row's own top.
struct Run {
    entry: Ended,
    recorded: Ended,
    after: Value,
    places: Places,
    _scratch: Scratch,
}

/// `argument` is a recorded argument's bytes: a text with its placeholders expanded, or a `prefix` text
/// with its placeholders expanded, followed by the decoded `hex` bytes. The suffix may contain
/// non-UTF-8 bytes.
fn argument(arg: &Value, places: &Places) -> Vec<u8> {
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
/// directory spec with mode 0500, `denies` returns `true` if exclusive creation of `.probe` fails, and
/// removes a `.probe` it made.
fn denies(path: &Path, spec: &Value) -> bool {
    let Value::Object(form) = spec else {
        return true;
    };
    match form.get("mode").map(count) {
        Some(0) => File::open(path).is_err(),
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

/// `entered` places the row's files under a scratch top, calls the entry on the row's arguments and
/// environment, and lists the row's evidence path once the entry returns. It returns `None` if any
/// mode-0 read probe or mode-0500 directory creation probe of [`denies`] succeeds.
fn entered(row: &Object) -> Option<Run> {
    let scratch = Scratch::new("genmc-identity");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let mut files: Vec<(&str, &Value)> = members(at(row, "files"))
        .iter()
        .map(|(name, spec)| (name.to_str().expect("a file name is UTF-8"), spec))
        .collect();
    files.sort_unstable_by_key(|(name, _)| *name);
    let mut denied = true;
    for (name, spec) in files {
        let path = top.join(relative(Path::new(name)).expect("a recorded file name is relative"));
        place(&path, spec, &places);
        denied &= denies(&path, spec);
    }
    if !denied {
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
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
    let after = listing(&top.join(evidence));
    let recorded = ended(row, &places);
    Some(Run {
        entry: Ended {
            exit,
            stdout,
            stderr,
        },
        recorded,
        after,
        places,
        _scratch: scratch,
    })
}

/// `ended` reads the recorded exit and streams of `outcome`, and requests JSON path escaping for
/// `stdout` when the recorded `stdout` is a string starting with `{`.
fn ended(outcome: &Object, places: &Places) -> Ended {
    let stdout = at(outcome, "stdout");
    let json = matches!(stdout, Value::String(text) if text.to_str().is_some_and(|text| text.starts_with('{')));
    Ended {
        exit: u8::try_from(count(at(outcome, "exit"))).expect("an exit fits a u8"),
        stdout: bytes(stdout, places, json),
        stderr: bytes(at(outcome, "stderr"), places, false),
    }
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage text.
fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(members(at(&RECORDED, "recorded")), "edits")) {
        let pair = items(edit);
        text = text.replace(utf8(&pair[0]), utf8(&pair[1]));
    }
    text.into_bytes()
}

fn one_line(stderr: &[u8], kept: &[u8]) -> bool {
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

/// `replay` holds the entry's streams and exit to the recorded ones outside the row's stated difference,
/// its standard error to the row's `line` where it records one, and the evidence it leaves to the
/// recorded `after`, unless `differs` is `"v"` and `entry.after` exists; then `replay` uses
/// `entry.after`.
fn replay(row: &Object) -> Outcome {
    let name = utf8(at(row, "name"));
    let Some(Run {
        entry,
        recorded,
        after,
        places,
        _scratch,
    }) = entered(row)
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
            let kept = places.expand(utf8(at(row, "kept")).as_bytes(), false);
            let errno = String::from_utf8_lossy(&recorded.stderr)
                .split_once("[Errno ")
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(number, _)| format!("(os error {number})\n"));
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
            entry == stated && entry != recorded
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let line = row
        .get("line")
        .is_none_or(|line| entry.stderr == places.expand(utf8(line).as_bytes(), false));
    let kept = after == expected(stated_after, &places);
    if held && line && kept {
        Outcome::Held
    } else {
        Outcome::Failed(format!(
            "{name}: exit {}, stdout {:?}, stderr {:?}, leaves {}",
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
        match replay(row) {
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
    ("-", 61),
    ("o", 1),
    ("p", 4),
    ("t", 5),
    ("u", 7),
    ("v", 7),
    ("w", 8),
];

#[test]
fn the_document_names_its_recording_and_each_row_its_case_and_defect() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    let scripts = members(at(head, "scripts"));
    for script in [
        "scripts/judge-genmc.py",
        "scripts/judge-rc11.py",
        "scripts/hit-gate.py",
    ] {
        assert_eq!(utf8(at(scripts, script)).len(), 40, "{script}");
    }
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

/// Each of the three scripts must hash to the SHA-1 blob ID that `recorded.scripts` names for it; with
/// `scripts/judge-genmc.py` absent the case returns before it compares an ID.
#[test]
fn the_document_names_the_blob_of_each_script_the_tree_holds() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scripts = members(at(members(at(&RECORDED, "recorded")), "scripts"));
    for script in [
        "scripts/judge-genmc.py",
        "scripts/judge-rc11.py",
        "scripts/hit-gate.py",
    ] {
        let bytes = match fs::read(top.join(script)) {
            Ok(bytes) => bytes,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && script == "scripts/judge-genmc.py" =>
            {
                return;
            }
            Err(error) => panic!("{script}: {error}"),
        };
        assert_eq!(
            utf8(at(scripts, script)),
            blob_id::<Sha1>(&bytes),
            "{script} differs from the blob its rows were recorded from"
        );
    }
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
    let equal = record.clone();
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
