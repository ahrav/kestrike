use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use crate::environ::{self, Environ};
use crate::fixtures::tests::script;
use crate::install_digest::install_digest;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::restart::{Start, runs_its_own_rows, started_again};
use crate::text::Text;
use crate::verus::check::tests::{at, head, items, members, named, rows, text, utf8};
use crate::verus::command::tests::{CUT, committed_blob, script_blob};
use crate::verus::command::{WORDS, command};
use crate::verus::declaration::read_within;

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "ae046691fcc2cc6f92bfa35e0c4aa0830c8c1bc8";

const SCRIPTS: [&str; 3] = [
    "scripts/judge-verus.py",
    "scripts/judge-rc11.py",
    "scripts/hit-gate.py",
];

const FILES: [&str; 2] = ["identity.json", "pins.txt"];

/// The recorded usage choices in `entry` text, which `expected` replaces with the entry's current
/// [`WORDS`].
const ANNOTATED_WORDS: &str = "{command,identity,reconcile}";

const SIGCHLD_IGNORED: &str =
    "judge-verus: SIGCHLD is ignored, so the child's exit cannot be read\n";

/// `shown` writes recorded bytes as the recorder does: `{root}` in place of `root`, then the text
/// where the bytes are UTF-8 and an object of one member `hex` otherwise.
fn shown(bytes: &[u8], root: &str) -> Value {
    match String::from_utf8(replaced(bytes, root.as_bytes(), b"{root}")) {
        Ok(text) => Value::String(crate::text::Text::from(text)),
        Err(error) => {
            let mut hex = Object::new();
            hex.insert("hex", text(&crate::python::hex(error.as_bytes())));
            Value::Object(hex)
        }
    }
}

fn hex_bytes(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2),
        "a hex spec holds pairs of digits"
    );
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("a pair of hex digits"))
        .collect()
}

fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        if rest.starts_with(from) {
            out.extend_from_slice(to);
            rest = &rest[from.len()..];
        } else {
            out.push(rest[0]);
            rest = &rest[1..];
        }
    }
    out
}

fn filled(value: &Value, root: &str) -> OsString {
    let bytes = match value {
        Value::String(_) => utf8(value).as_bytes().to_vec(),
        other => hex_bytes(utf8(at(members(other), "hex"))),
    };
    OsString::from_vec(replaced(&bytes, b"{root}", root.as_bytes()))
}

fn directory(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn confined(name: &str) -> &Path {
    let path = Path::new(name);
    assert!(
        !name.is_empty()
            && !name.contains('\0')
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
        "a recorded name stands under the row's root: {name:?}"
    );
    path
}

/// `within` is `root` joined with `name` where each existing link of that path, followed, stands
/// under `root`.
fn within(root: &Path, name: &Path) -> PathBuf {
    crate::paths::confined(root, name)
        .unwrap_or_else(|outside| panic!("a recorded path stands under the row's root: {outside}"))
}

fn absent(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == ErrorKind::NotFound)
}

fn written_new(path: &Path, bytes: &[u8], mode: u32) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the file is written");
    drop(file);
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

/// `place` creates the entry `spec` at `name` under `root`, behind a check that the entry's parent,
/// with its links followed, stands under `root`; a file or a link takes a name where no entry stands.
fn place(root: &Path, name: &Path, spec: &Value) {
    let path = root.join(name);
    let parent = within(root, name.parent().expect("a placed entry has a parent"));
    directory(&parent);
    let spec = members(spec);
    let shown_root = root.to_str().expect("the scratch path is UTF-8");
    if let Some(target) = spec.get("link") {
        symlink(filled(target, shown_root), &path).expect("the link is placed");
    } else if spec.get("x") == Some(&Value::Bool(true)) {
        assert!(absent(&path), "no entry stands at {}", path.display());
        script(&path, utf8(at(spec, "text")));
    } else {
        let bytes = spec.get("text").map_or_else(
            || hex_bytes(utf8(at(spec, "hex"))),
            |text| utf8(text).as_bytes().to_vec(),
        );
        let mode = spec.get("mode").map_or(0o644, |mode| {
            u32::try_from(count(mode)).expect("a mode fits a u32")
        });
        written_new(&path, &bytes, mode);
    }
}

struct Placed {
    scratch: Scratch,
}

impl Placed {
    fn new(row: &Object) -> Self {
        let scratch = Scratch::new("verus-identity");
        placed_in(&scratch.0, row);
        Self { scratch }
    }

    fn path(&self) -> &Path {
        &self.scratch.0
    }
}

fn placed_in(root: &Path, row: &Object) {
    let declaration = root.join("top/verification/verus/expected.json");
    directory(declaration.parent().expect("a parent"));
    written_new(&declaration, utf8(at(row, "expected")).as_bytes(), 0o644);
    for (name, spec) in members(at(row, "tree")).iter() {
        let name = name.to_str().expect("a tree's names are UTF-8");
        place(root, &Path::new("install").join(confined(name)), spec);
    }
    if let Some(before) = row.get("before") {
        for (name, spec) in members(before).iter() {
            let name = name.to_str().expect("UTF-8");
            let named: PathBuf = confined(name)
                .components()
                .filter(|part| matches!(part, Component::Normal(_)))
                .collect();
            assert!(
                !["started", "outcome.json"]
                    .iter()
                    .any(|own| named == Path::new(own)),
                "{name} is the harness's own entry"
            );
            place(root, confined(name), spec);
        }
    }
}

fn environ_of(row: &Object, root: &str) -> Environ {
    members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            let name = name.to_str().expect("a variable's name is UTF-8");
            (OsString::from(name), filled(value, root))
        })
        .collect()
}

fn found(path: &Path, root: &str) -> Value {
    let status = match fs::symlink_metadata(path) {
        Ok(status) => status,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {
            return Value::Null;
        }
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let mut entry = Object::new();
    if status.file_type().is_symlink() {
        let target = fs::read_link(path).expect("the link reads");
        entry.insert("link", shown(target.as_os_str().as_bytes(), root));
    } else if status.is_dir() {
        let mut names: Vec<String> = fs::read_dir(path)
            .expect("the directory lists")
            .map(|entry| {
                let name = entry.expect("an entry").file_name();
                name.to_str().expect("a listed name is UTF-8").to_owned()
            })
            .collect();
        names.sort();
        entry.insert(
            "directory",
            Value::Array(names.iter().map(|name| text(name)).collect()),
        );
    } else {
        entry.insert(
            "bytes",
            shown(&fs::read(path).expect("the file reads"), root),
        );
    }
    Value::Object(entry)
}

/// `marks` is the text the stand-ins appended to `started`, empty where no stand-in ran and so no
/// entry stands there.
fn marks(root: &Path) -> String {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("started"));
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return String::new(),
        Err(error) => panic!("started: {error}"),
    };
    assert!(
        file.metadata().expect("a status").is_file(),
        "started is a file"
    );
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("the marks read");
    String::from_utf8(bytes).expect("the marks are UTF-8")
}

fn outcome(row: &Object, root: &Path, exit: u8, out: &[u8], err: &[u8]) -> Value {
    let shown_root = root.to_str().expect("UTF-8");
    let evidence = within(root, confined(row.get("evidence").map_or("evidence", utf8)));
    let mut outcome = Object::new();
    outcome.insert("exit", Value::Integer(Integer::from(u64::from(exit))));
    outcome.insert("stdout", shown(out, shown_root));
    outcome.insert("stderr", shown(err, shown_root));
    outcome.insert("evidence", found(&evidence, shown_root));
    for name in FILES {
        outcome.insert(name, found(&evidence.join(name), shown_root));
    }
    outcome.insert("started", text(&marks(root)));
    Value::Object(outcome)
}

/// `option_values` are the values `args` gives the options `--evidence` and `--verus`, each spelled
/// whole or by a prefix, with its value behind `=` or in the next argument, each beside whether it
/// is a value of `--verus`.
fn option_values(args: &[OsString]) -> Vec<(bool, &OsStr)> {
    let mut values = Vec::new();
    let mut given = args.iter();
    while let Some(arg) = given.next() {
        let Some(option) = arg.as_bytes().strip_prefix(b"--") else {
            continue;
        };
        let (name, value) = match option.iter().position(|&byte| byte == b'=') {
            Some(at) => (&option[..at], Some(OsStr::from_bytes(&option[at + 1..]))),
            None => (option, None),
        };
        let verus = b"verus".starts_with(name);
        if !name.is_empty() && (b"evidence".starts_with(name) || verus) {
            let value = value.or_else(|| given.next().map(OsString::as_os_str));
            values.extend(value.map(|value| (verus, value)));
        }
    }
    values
}

fn plain_os(bytes: &[u8]) -> &Path {
    let path = Path::new(OsStr::from_bytes(bytes));
    assert!(
        !bytes.contains(&0)
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
        "a recorded path stands under the row's root: {path:?}"
    );
    path
}

/// `checked_paths` checks each nonempty value of `option_values(args)`, each absolute argument and
/// each nonempty `PATH` entry: an absolute one lies under `root`, and a relative one requires the
/// row's `cwd` and lies under it. A nonempty `--verus` value without a slash requires a `PATH` in
/// `environ`.
fn checked_paths(row: &Object, root: &Path, args: &[OsString], environ: &Environ) {
    let name = utf8(at(row, "name"));
    let cwd = row.get("cwd").map(|cwd| within(root, confined(utf8(cwd))));
    let path = environ::get(environ, "PATH");
    let entries = path.map_or_else(Vec::new, |path| {
        path.as_bytes()
            .split(|&byte| byte == b':')
            .map(OsStr::from_bytes)
            .collect()
    });
    let absolute = args
        .iter()
        .map(OsString::as_os_str)
        .filter(|arg| arg.as_bytes().starts_with(b"/"));
    for value in option_values(args)
        .into_iter()
        .map(|(_, value)| value)
        .chain(absolute)
        .chain(entries)
    {
        let bytes = value.as_bytes();
        if bytes.is_empty() {
            continue;
        }
        if let Some(rest) = bytes.strip_prefix(root.as_os_str().as_bytes()) {
            let rest = if rest.is_empty() {
                rest
            } else {
                rest.strip_prefix(b"/")
                    .unwrap_or_else(|| panic!("{name}: {value:?} stands under the row's root"))
            };
            let start = rest
                .iter()
                .position(|&byte| byte != b'/')
                .unwrap_or(rest.len());
            within(root, plain_os(&rest[start..]));
        } else {
            let cwd = cwd
                .as_deref()
                .unwrap_or_else(|| panic!("{name}: {value:?} stands under the row's root"));
            within(cwd, plain_os(bytes));
        }
    }
    for (verus, value) in option_values(args) {
        let below = match value.as_bytes().strip_prefix(root.as_os_str().as_bytes()) {
            Some(rest) => plain_os(&rest[rest.iter().take_while(|&&byte| byte == b'/').count()..])
                .components()
                .any(|part| matches!(part, Component::Normal(_))),
            None => true,
        };
        assert!(
            !verus || value.is_empty() || below,
            "{name}: the directory of {value:?} stands under the row's root"
        );
        if verus && !value.is_empty() && !value.as_bytes().contains(&b'/') {
            assert!(
                path.is_some(),
                "{name}: a bare {value:?} is searched along the row's PATH"
            );
        }
    }
}

fn performed(row: &Object, root: &Path) -> Vec<Value> {
    let shown_root = root.to_str().expect("UTF-8");
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| filled(arg, shown_root))
        .collect();
    let environ = environ_of(row, shown_root);
    checked_paths(row, root, &args, &environ);
    (0..items(at(row, "runs")).len())
        .map(|_| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = command(&root.join("top"), &args, &environ, &mut out, &mut err);
            outcome(row, root, exit, &out, &err)
        })
        .collect()
}

fn expected(row: &Object) -> Vec<Value> {
    let entry = row.get("entry").map(members);
    items(at(row, "runs"))
        .iter()
        .map(|run| {
            let run = members(run);
            let mut expected = Object::new();
            for key in [
                "exit", "stdout", "stderr", "evidence", FILES[0], FILES[1], "started",
            ] {
                let value = entry
                    .and_then(|entry| entry.get(key))
                    .unwrap_or_else(|| at(run, key));
                let value = match value {
                    Value::String(text) if entry.is_some() => Value::String(Text::from(
                        utf8(&Value::String(text.clone()))
                            .replace(ANNOTATED_WORDS, &format!("{{{}}}", WORDS.join(",")))
                            .as_str(),
                    )),
                    other => other.clone(),
                };
                expected.insert(key, value);
            }
            Value::Object(expected)
        })
        .collect()
}

fn in_process(row: &Object) -> bool {
    row.get("cwd").is_none() && row.get("sigchld").is_none()
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a u64"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn reason<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.split_once(prefix).map(|(_, reason)| reason)
}

fn one_line(text: &str) -> bool {
    text.starts_with("judge-verus: ") && text.ends_with('\n') && text.matches('\n').count() == 1
}

/// `shares` checks `entry` against `runs[0]` by `differs`: `g` and `b` fix every member of `entry`,
/// and each other letter admits its own `stderr` and, for `n` and `r`, its own `exit`, with the
/// run's `stdout`.
fn shares(row: &Object) {
    let name = utf8(at(row, "name"));
    let Some(letter) = row.get("differs").map(utf8) else {
        assert!(
            row.get("entry").is_none(),
            "{name}: an entry member stands beside no letter"
        );
        return;
    };
    let recorded = members(&items(at(row, "runs"))[0]);
    let entry = members(at(row, "entry"));
    let (script, arm) = (utf8(at(recorded, "stderr")), utf8(at(entry, "stderr")));
    let exits = (count(at(recorded, "exit")), count(at(entry, "exit")));
    let keys: Vec<&str> = entry
        .iter()
        .map(|(key, _)| key.to_str().expect("UTF-8"))
        .collect();
    let streams =
        keys == ["exit", "stdout", "stderr"] && at(entry, "stdout") == at(recorded, "stdout");
    let unwritten = |started: &str| {
        utf8(at(entry, "stdout")).is_empty()
            && ["evidence", FILES[0], FILES[1]]
                .iter()
                .all(|key| at(entry, key) == &Value::Null)
            && utf8(at(entry, "started")) == started
    };
    let held = match letter {
        "u" => {
            streams
                && exits == (2, 2)
                && reason(script, "\njudge-verus.py: error: ").is_some()
                && reason(script, "\njudge-verus.py: error: ")
                    == reason(arm, "\njudge-verus: error: ")
        }
        "o" => {
            streams
                && exits == (2, 2)
                && one_line(arm)
                && script.rsplit_once(": '").map(|(_, path)| path)
                    == arm.rsplit_once(": '").map(|(_, path)| path)
        }
        "w" => {
            let kept = |text: &str| {
                text.find("version.json: ")
                    .map(|end| text[..end + 14].to_owned())
            };
            streams
                && exits == (2, 2)
                && one_line(arm)
                && kept(script).is_some()
                && kept(script) == kept(arm)
        }
        "t" => {
            streams
                && exits == (1, 1)
                && script.starts_with("Traceback (most recent call last):\n")
                && one_line(arm)
        }
        "l" => {
            streams && exits == (2, 2) && script.replace("PosixPath(", "").replace("')", "'") == arm
        }
        "n" => streams && exits == (2, 1) && script.contains("PosixPath(") && one_line(arm),
        "r" => {
            streams
                && exits == (1, 2)
                && script.starts_with("Traceback (most recent call last):\n")
                && script.contains("\nRecursionError: ")
                && one_line(arm)
                && arm.starts_with("judge-verus: unreadable ")
        }
        "g" => exits == (0, 2) && arm == SIGCHLD_IGNORED && unwritten(""),
        "b" => {
            let started = if name.starts_with("declaration-") {
                ""
            } else {
                "verus\nz3\n"
            };
            exits == (0, 1)
                && one_line(arm)
                && arm.ends_with(" nests deeper than 256 levels\n")
                && unwritten(started)
        }
        other => panic!("{name}: no stated difference has the letter {other}"),
    };
    assert!(
        held,
        "{name}: the script's {exits:?} and {script:?} and the entry's {arm:?} share what {letter} names"
    );
}

#[test]
fn each_letter_is_a_stated_difference_of_the_head() {
    let mut letters: Vec<&str> = rows()
        .filter_map(|row| row.get("differs").map(utf8))
        .collect();
    letters.sort_unstable();
    letters.dedup();
    let mut named: Vec<&str> = members(at(head(), "differs"))
        .iter()
        .map(|(letter, _)| letter.to_str().expect("UTF-8"))
        .collect();
    named.sort_unstable();
    assert_eq!(letters, named, "each stated difference names a row");
}

/// `denies_reads` returns true where `runs[0].stderr` lacks `Permission denied` or the process fails
/// to open every tree file whose recorded mode lacks `0o400`.
fn denies_reads(root: &Path, row: &Object) -> bool {
    let run = members(&items(at(row, "runs"))[0]);
    !utf8(at(run, "stderr")).contains("Permission denied")
        || members(at(row, "tree"))
            .iter()
            .filter(|(_, spec)| {
                members(spec)
                    .get("mode")
                    .is_some_and(|mode| count(mode) & 0o400 == 0)
            })
            .all(|(name, _)| {
                let name = name.to_str().expect("UTF-8");
                fs::File::open(root.join("install").join(name)).is_err()
            })
}

/// `held` places an in-process row and returns false where [`denies_reads`] is false; otherwise it
/// checks the row against its record and returns true.
fn held(row: &Object) -> bool {
    let name = utf8(at(row, "name"));
    assert!(in_process(row), "{name} runs in a process of its own");
    let placed = Placed::new(row);
    if !denies_reads(placed.path(), row) {
        return false;
    }
    let performed = Value::Array(performed(row, placed.path()));
    assert_eq!(
        json::line(&performed),
        json::line(&Value::Array(expected(row))),
        "{name}"
    );
    shares(row);
    true
}

fn hold(names: &[&str]) {
    for name in names {
        held(named(rows(), name));
    }
}

const USAGE: [(&str, &str); 5] = [
    ("usage-no-option", "--evidence"),
    ("usage-verus-without-evidence", "--evidence"),
    ("usage-evidence-empty", "--evidence"),
    ("usage-evidence-without-verus", "--verus"),
    ("usage-verus-empty", "--verus"),
];

const DECLARATIONS: [&str; 7] = [
    "declaration-refused-beside-an-unreadable-install-file",
    "declaration-command-a-string",
    "declaration-a-list",
    "declaration-sources-null",
    "declaration-verified-zero",
    "declaration-command-a-lone-surrogate",
    "declaration-verus-null",
];

const OFF_THE_PIN: [&str; 4] = [
    "identity-off-the-checkout-pin",
    "identity-off-pin-one-file-changed",
    "identity-off-pin-an-executable-bit",
    "identity-off-pin-names-nothing",
];

const RECORD: [&str; 4] = [
    "identity-declared",
    "identity-solver-path-elsewhere",
    "identity-solver-path-absent",
    "identity-off-pin-names-nothing",
];

const FIELDS: [&str; 8] = [
    "version-no-field",
    "version-a-repeated-field",
    "version-crlf-line-ends",
    "version-a-toolchain-without-a-space",
    "solver-padded",
    "version-fields-behind-unicode-spaces",
    "version-text-on-standard-error",
    "version-and-solver-exit-nonzero",
];

const UNWRITTEN: [&str; 11] = [
    "identity-an-unreadable-install-file",
    "version-cannot-start",
    "solver-cannot-start",
    "version-not-utf8",
    "version-stderr-not-utf8",
    "solver-not-utf8",
    "version-json-absent",
    "version-json-no-json",
    "version-json-without-verus",
    "version-json-verus-no-object",
    "version-json-a-list",
];

const EVIDENCE: [&str; 11] = [
    "identity-a-second-run",
    "identity-evidence-present",
    "identity-evidence-nested-and-absent",
    "identity-evidence-a-file",
    "identity-a-link-at-identity-json",
    "identity-a-link-at-pins-txt",
    "identity-solver-path-not-utf8",
    "identity-solver-path-not-utf8-and-a-link-at-pins-txt",
    "identity-solver-path-not-utf8-and-a-directory-at-pins-txt",
    "version-json-commit-a-lone-surrogate",
    "version-json-commit-a-lone-surrogate-and-a-link-at-pins-txt",
];

const NESTED: [&str; 9] = [
    "version-json-nested-256-levels",
    "version-json-nested-257-levels",
    "version-json-nested-995-levels",
    "declaration-nested-256-levels",
    "declaration-nested-257-levels",
    "declaration-a-repeated-key-over-257-levels",
    "version-json-a-repeated-key-over-257-levels",
    "version-json-unclosed-past-the-recursion-limit",
    "declaration-unclosed-past-the-recursion-limit",
];

const DRIFTED: [&str; 5] = [
    "version-drift",
    "solver-drift",
    "version-json-without-commit",
    "version-json-commit-a-number",
    "version-json-commit-a-list",
];

const REWRITTEN: &str = "identity-the-verifier-rewrites-version-json";

fn run_of(name: &str) -> &'static Object {
    members(&items(at(named(rows(), name), "runs"))[0])
}

fn at_entry(name: &str) -> &'static Object {
    members(at(named(rows(), name), "entry"))
}

#[test]
fn identity_needs_evidence_then_verus() {
    for (name, option) in USAGE {
        held(named(rows(), name));
        let stderr = utf8(at(at_entry(name), "stderr"));
        assert!(
            stderr.ends_with(&format!("\njudge-verus: error: identity needs {option}\n")),
            "{name}: {stderr}"
        );
        assert_eq!(at(run_of(name), "evidence"), &Value::Null, "{name}");
    }
}

#[test]
fn a_refused_declaration_ends_ahead_of_the_install() {
    hold(&DECLARATIONS);
    for name in DECLARATIONS {
        let run = run_of(name);
        assert_eq!(count(at(run, "exit")), 2, "{name}");
        assert_eq!(at(run, "evidence"), &Value::Null, "{name}");
        assert_eq!(utf8(at(run, "started")), "", "{name}");
    }
}

#[test]
fn only_an_install_on_the_pin_starts_its_programs() {
    hold(&["identity-declared"]);
    assert_eq!(
        utf8(at(run_of("identity-declared"), "started")),
        "verus\nz3\n"
    );
    hold(&OFF_THE_PIN);
    for name in OFF_THE_PIN {
        let run = run_of(name);
        assert_eq!(utf8(at(run, "started")), "", "{name}");
        let pins = utf8(at(members(at(run, "pins.txt")), "bytes"));
        assert!(
            pins.starts_with("- verus None at None; None; toolchain None\n- None at "),
            "{name}: {pins}"
        );
    }
}

#[test]
fn the_record_holds_the_digest_the_verifier_path_and_the_solver_variable() {
    hold(&RECORD);
}

#[test]
fn the_fields_are_read_from_the_verifier_s_lines() {
    hold(&FIELDS);
}

#[test]
fn a_start_or_a_version_json_that_fails_writes_nothing() {
    hold(&UNWRITTEN);
    for name in UNWRITTEN {
        assert_eq!(at(run_of(name), "evidence"), &Value::Null, "{name}");
    }
}

#[test]
fn the_evidence_directory_is_made_and_its_files_replaced() {
    hold(&EVIDENCE);
}

#[test]
fn a_declaration_or_version_json_nested_past_256_levels_is_refused() {
    hold(&NESTED);
}

#[test]
fn the_check_refuses_a_drifted_record_with_both_files_written() {
    hold(&DRIFTED);
    for name in DRIFTED {
        let run = run_of(name);
        assert_eq!(count(at(run, "exit")), 2, "{name}");
        assert!(
            FILES.iter().all(|file| at(run, file) != &Value::Null),
            "{name}"
        );
    }
}

/// The verifier's stand-in rewrites `version.json` when it starts. The arm credits the record with the
/// digest it took ahead of the start and reads the rewritten file, so the record's `sha256` names a
/// tree that no longer stands, and the arm ends with 0.
#[test]
fn a_verifier_that_rewrites_version_json_is_credited_with_the_digest_taken_ahead_of_its_start() {
    let row = named(rows(), REWRITTEN);
    let placed = Placed::new(row);
    let before = install_digest(&placed.path().join("install")).expect("the tree digests");
    let performed = Value::Array(performed(row, placed.path()));
    assert_eq!(
        json::line(&performed),
        json::line(&Value::Array(expected(row)))
    );
    shares(row);
    let after = install_digest(&placed.path().join("install")).expect("the tree digests");
    let record = json::parse_unique(
        &fs::read_to_string(placed.path().join("evidence/identity.json")).expect("read"),
    )
    .expect("the record is JSON");
    let sha256 = at(members(at(members(&record), "install")), "sha256");
    assert_eq!(utf8(sha256), before.sha256());
    assert_ne!(
        after.sha256(),
        before.sha256(),
        "the start rewrote a file of the digested tree"
    );
}

#[test]
fn each_in_process_row_has_its_rule() {
    let groups: [&[&str]; 10] = [
        &DECLARATIONS,
        &OFF_THE_PIN,
        &RECORD,
        &FIELDS,
        &UNWRITTEN,
        &EVIDENCE,
        &NESTED,
        &DRIFTED,
        &["identity-declared"],
        &[REWRITTEN],
    ];
    let mut ruled: Vec<&str> = USAGE.iter().map(|(name, _)| *name).collect();
    ruled.extend(groups.iter().flat_map(|group| group.iter().copied()));
    ruled.sort_unstable();
    ruled.dedup();
    let mut recorded: Vec<&str> = rows()
        .filter(|row| in_process(row))
        .map(|row| utf8(at(row, "name")))
        .collect();
    recorded.sort_unstable();
    assert_eq!(recorded.len(), 64, "the rows are the reviewed set");
    assert_eq!(ruled, recorded);
}

#[test]
fn each_recorded_script_is_the_checkout_s_script() {
    assert_eq!(utf8(at(head(), "commit")), RECORDED_AT);
    let scripts = members(at(head(), "scripts"));
    let names: Vec<&str> = scripts
        .iter()
        .map(|(name, _)| name.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(names, SCRIPTS);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let commit = utf8(at(head(), "commit"));
    for script in SCRIPTS {
        assert_eq!(
            committed_blob(commit, script),
            utf8(at(scripts, script)),
            "{script}"
        );
    }
    let blob = |script: &str| script_blob(&top, script).unwrap_or_else(|error| panic!("{error}"));
    // Where `scripts/judge-verus.py` is absent, the case skips every comparison of a script's blob.
    if blob(SCRIPTS[0]).is_none() {
        return;
    }
    for script in SCRIPTS.into_iter().filter(|script| *script != CUT) {
        let found = match blob(script) {
            Some(found) => found,
            None if script == "scripts/hit-gate.py" => continue,
            None => panic!("{script} stands beside {}", SCRIPTS[0]),
        };
        assert_eq!(found, utf8(at(scripts, script)), "{script}");
    }
}

const ROLE_STARTED: &str = "KESTRIKE_VERUS_IDENTITY_STARTED";
const ROLE_ROW: &str = "KESTRIKE_VERUS_IDENTITY_ROW";
const ROLE_ROOT: &str = "KESTRIKE_VERUS_IDENTITY_ROOT";
const ROLE: &str =
    "a_row_of_another_working_directory_or_an_ignored_sigchld_runs_in_a_process_of_its_own";

fn role_cwd(root: &Path, row: &Object) -> PathBuf {
    within(root, confined(row.get("cwd").map_or(".", utf8)))
}

/// A row with its own working directory or an ignored SIGCHLD runs in a test process started for it,
/// since the working directory and a signal's disposition belong to the whole process.
#[test]
fn a_row_of_another_working_directory_or_an_ignored_sigchld_runs_in_a_process_of_its_own() {
    if started_again(ROLE_STARTED).is_some() {
        let name = std::env::var(ROLE_ROW).expect("the role is given a row");
        let root = PathBuf::from(std::env::var_os(ROLE_ROOT).expect("the role is given a root"));
        let outcome = Value::Array(performed(named(rows(), &name), &root));
        written_new(
            &root.join("outcome.json"),
            json::line(&outcome).as_bytes(),
            0o644,
        );
        std::process::exit(0);
    }
    let id = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::"
        + ROLE;
    let executable = std::env::current_exe().expect("the test executable");
    let own: Vec<&Object> = rows().filter(|row| !in_process(row)).collect();
    assert_eq!(own.len(), 6);
    for row in own {
        let name = utf8(at(row, "name"));
        let placed = Placed::new(row);
        let mut command = Command::new("/usr/bin/env");
        if row.get("sigchld").is_some() {
            command.arg("--ignore-signal=CHLD");
        }
        command
            .arg(&executable)
            .args([id.as_str(), "--exact", "--test-threads=1"])
            .env(ROLE_ROW, name)
            .env(ROLE_ROOT, placed.path())
            .current_dir(role_cwd(placed.path(), row))
            .stdin(Stdio::null());
        let start = Start::of(&mut command, ROLE_STARTED);
        let output = command.output().expect("the role runs");
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        start.expect_taken();
        if !denies_reads(placed.path(), row) {
            continue;
        }
        let outcome = fs::read_to_string(placed.path().join("outcome.json"))
            .expect("the role wrote its outcome");
        assert_eq!(outcome, json::line(&Value::Array(expected(row))), "{name}");
        shares(row);
    }
}

#[test]
fn the_identity_role_runs_only_with_the_token_of_its_start() {
    runs_its_own_rows(module_path!(), ROLE, ROLE_STARTED, &[], 6);
}

fn file_spec(content: &str) -> Value {
    let mut spec = Object::new();
    spec.insert("text", text(content));
    Value::Object(spec)
}

fn refused(run: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(run)).is_err()
}

/// `read_within` counts brackets outside strings alone: brackets behind an escaped quote stay inside
/// the string, and a quote after an escaped backslash closes the string.
#[test]
fn the_nesting_bound_counts_the_brackets_outside_strings() {
    let scratch = Scratch::new("verus-nesting");
    let nested = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let quoted = format!(r#""\" {}{} \\""#, "[".repeat(300), "{".repeat(300));
    let read = |name: &str, document: String| {
        let path = scratch.0.join(name);
        written_new(&path, document.as_bytes(), 0o644);
        read_within(&path)
    };
    let deep = |result| matches!(result, Err(crate::genmc::refusal::Error::Runtime(_)));
    let within_bound = read(
        "quoted-256.json",
        format!(r#"{{"s": {quoted}, "x": {}}}"#, nested(255)),
    );
    assert!(within_bound.is_ok(), "{within_bound:?}");
    assert!(deep(read(
        "quoted-257.json",
        format!(r#"{{"s": {quoted}, "x": {}}}"#, nested(256))
    )));
    assert!(deep(read(
        "backslash-257.json",
        format!(r#"{{"s": "a\\", "x": {}}}"#, nested(256))
    )));
}

/// `install_digest` rejects a non-UTF-8 link target before the arm starts a probe or writes evidence,
/// and stderr holds `judge-verus: ` followed by the digest error and a newline.
#[test]
fn a_name_outside_utf8_in_the_install_ends_with_one_line_and_exit_1() {
    let row = named(rows(), "identity-declared");
    let placed = Placed::new(row);
    let install = placed.path().join("install");
    symlink(OsStr::from_bytes(b"target-\xff"), install.join("linked")).expect("the link is placed");
    let digested = install_digest(&install).expect_err("the manifest line is not UTF-8");
    let root = placed.path().to_str().expect("UTF-8");
    let performed = performed(row, placed.path());
    let outcome = members(&performed[0]);
    assert_eq!(count(at(outcome, "exit")), 1);
    assert_eq!(utf8(at(outcome, "stdout")), "");
    let line = format!("judge-verus: {digested}\n");
    assert_eq!(at(outcome, "stderr"), &shown(line.as_bytes(), root));
    assert_eq!(at(outcome, "evidence"), &Value::Null);
    assert_eq!(utf8(at(outcome, "started")), "");
}

/// `place` rejects a leaf link and a parent link that resolves outside the row's root, and the
/// rejection leaves the link's target unchanged; `place` follows a parent link that resolves inside
/// the root.
#[test]
fn a_placement_through_a_link_out_of_the_row_s_root_is_refused() {
    let scratch = Scratch::new("verus-placement");
    let (root, outside) = (scratch.0.join("row"), scratch.0.join("outside"));
    directory(&root.join("inside"));
    directory(&outside);
    written_new(&outside.join("canary"), b"canary\n", 0o644);
    symlink(&outside, root.join("out")).expect("the link is made");
    symlink(root.join("inside"), root.join("in")).expect("the link is made");
    symlink(outside.join("canary"), root.join("leaf")).expect("the link is made");
    let spec = file_spec("placed\n");
    assert!(refused(|| place(&root, Path::new("out/placed"), &spec)));
    assert!(absent(&outside.join("placed")));
    assert!(refused(|| place(&root, Path::new("leaf"), &spec)));
    assert_eq!(
        fs::read(outside.join("canary")).expect("the canary reads"),
        b"canary\n"
    );
    place(&root, Path::new("in/placed"), &spec);
    assert_eq!(
        fs::read(root.join("inside/placed")).expect("the entry reads"),
        b"placed\n"
    );
}

fn with(row: &Object, key: &str, value: Value) -> Object {
    let mut row = row.clone();
    row.insert(key, value);
    row
}

fn arguments(args: &[&str]) -> Value {
    Value::Array(args.iter().map(|arg| text(arg)).collect())
}

#[test]
fn a_recorded_path_out_of_the_row_s_root_is_refused_before_the_arm_runs() {
    let scratch = Scratch::new("verus-escape");
    let root = scratch.0.join("row");
    directory(&root);
    let row = named(rows(), "identity-declared");
    placed_in(&root, row);
    let verus = ["identity", "--verus", "{root}/install/verus"];
    let escaping: [&[&str]; 4] = [
        &["--evidence", "{root}/../escaped"],
        &["--evidence={root}/../escaped"],
        &["--evid", "{root}/../escaped"],
        &["--evidence", "{root}../escaped"],
    ];
    for tail in escaping {
        let row = with(row, "args", arguments(&[&verus[..], tail].concat()));
        assert!(refused(|| drop(performed(&row, &root))), "{tail:?}");
        assert!(absent(&scratch.0.join("escaped")), "{tail:?}");
        assert!(absent(&scratch.0.join("row../escaped")), "{tail:?}");
    }
    let relative = with(
        row,
        "args",
        arguments(&[&verus[..], &["--evidence", "escaped"]].concat()),
    );
    assert!(refused(|| drop(performed(&relative, &root))));
    assert!(absent(Path::new("escaped")));
    let install_above = with(
        row,
        "args",
        arguments(&[
            "identity",
            "--verus",
            "{root}",
            "--evidence",
            "{root}/above",
        ]),
    );
    assert!(refused(|| drop(performed(&install_above, &root))));
    assert!(absent(&root.join("above")));
    let inside = with(
        row,
        "args",
        arguments(&[&verus[..], &["--evidence", "{root}/evidence"]].concat()),
    );
    drop(performed(&inside, &root));
    assert!(!absent(&root.join("evidence")));
    let at_the_root = with(
        row,
        "args",
        arguments(&[&verus[..], &["--evidence", "{root}"]].concat()),
    );
    drop(performed(&at_the_root, &root));
    assert!(!absent(&root.join("identity.json")));
}

type Placement<'a> = Box<dyn Fn(&Path) + 'a>;

#[test]
fn each_recorded_name_out_of_the_row_s_root_is_refused_where_it_is_used() {
    let scratch = Scratch::new("verus-names");
    let row = named(rows(), "identity-declared");
    let mut tree = members(at(row, "tree")).clone();
    tree.insert("../../outside", file_spec("x\n"));
    let mut before = Object::new();
    before.insert("../outside", file_spec("x\n"));
    let cases: [(&str, Placement); 4] = [
        (
            "tree",
            Box::new(|root| placed_in(root, &with(row, "tree", Value::Object(tree.clone())))),
        ),
        (
            "before",
            Box::new(|root| placed_in(root, &with(row, "before", Value::Object(before.clone())))),
        ),
        (
            "evidence",
            Box::new(|root| {
                drop(outcome(
                    &with(row, "evidence", text("../outside")),
                    root,
                    0,
                    b"",
                    b"",
                ));
            }),
        ),
        (
            "cwd",
            Box::new(|root| drop(role_cwd(root, &with(row, "cwd", text("../outside"))))),
        ),
    ];
    for (name, case) in cases {
        let around = scratch.0.join(name);
        let root = around.join("row");
        directory(&root);
        assert!(refused(|| case(&root)), "{name}");
        let beside: Vec<OsString> = fs::read_dir(&around)
            .expect("the directory lists")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(beside, [OsString::from("row")], "{name}");
    }
    let own = scratch.0.join("own");
    directory(&own);
    let mut started = Object::new();
    started.insert("./started", file_spec("verus\n"));
    assert!(refused(|| placed_in(
        &own,
        &with(row, "before", Value::Object(started))
    )));
    assert!(absent(&own.join("started")));
    let kept = scratch.0.join("kept");
    directory(&kept);
    let mut entry = Object::new();
    entry.insert("./kept", file_spec("verus\n"));
    placed_in(&kept, &with(row, "before", Value::Object(entry)));
    assert!(!absent(&kept.join("kept")));
}

#[test]
fn a_row_altered_beyond_its_letter_fails() {
    let altered = |name: &str, key: &str, value: Value| {
        let row = named(rows(), name);
        let mut entry = members(at(row, "entry")).clone();
        entry.insert(key, value);
        with(row, "entry", Value::Object(entry))
    };
    for name in ["version-json-absent", "declaration-nested-257-levels"] {
        shares(named(rows(), name));
    }
    let rows = [
        altered("version-json-absent", "stdout", text("x\n")),
        altered("declaration-nested-257-levels", "started", text("verus\n")),
        altered(
            "version-json-nested-257-levels",
            "stderr",
            text("judge-verus: x\n"),
        ),
    ];
    for row in rows {
        assert!(refused(|| shares(&row)), "{}", utf8(at(&row, "name")));
    }
}

#[test]
fn a_mark_that_does_not_read_as_text_fails_the_case() {
    let scratch = Scratch::new("verus-marks");
    let started = scratch.0.join("started");
    assert_eq!(marks(&scratch.0), "");
    written_new(&started, b"verus\n", 0o644);
    assert_eq!(marks(&scratch.0), "verus\n");
    fs::remove_file(&started).expect("the mark is removed");
    written_new(&started, b"\xff\n", 0o644);
    assert!(refused(|| drop(marks(&scratch.0))));
    fs::remove_file(&started).expect("the mark is removed");
    directory(&started);
    assert!(refused(|| drop(marks(&scratch.0))));
    fs::remove_dir(&started).expect("the directory is removed");
    written_new(&scratch.0.join("elsewhere"), b"verus\n", 0o644);
    symlink(scratch.0.join("elsewhere"), &started).expect("the link is made");
    assert!(refused(|| drop(marks(&scratch.0))));
}
