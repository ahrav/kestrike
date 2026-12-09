//! The cases hold [`command`] to the rows of `command_recorded.json`, which the script gave for the
//! same arguments over each row's own files, to the runbook rows of the digest, and to the self-test's
//! cases of the four commands. The rows that hold an `edit` the script gave over the committed
//! record; their cases apply that edit to the twin's record and compare the exit, the verdict line
//! and standard error. The rows marked `twin` the script gave for `judge` over the committed record;
//! their case runs them over the judge twin, a committed tree whose head stands for the recorded
//! commit. The row marked `lane` the script gave for `judge` over that commit with one line printed
//! in the lane file's registry check; its case runs it over a judge twin whose lane file prints that
//! line. A row of `pin` or `digest`, and a row of `check` or `judge` that ends ahead of the
//! context, runs over a scratch tree whose `Sources` name a `PATH` of one empty directory, so
//! executable lookups through `PATH` fail.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{
    ACCEPTANCE, HIT_GATE, OWNING, RECORD, command, digests, owning_map, ready_exit, rendered,
    started,
};
use crate::acceptance::{self, QUINT};
use crate::environ::{get, set};
use crate::fixtures::tests::script;
use crate::hardware_lane;
use crate::hit_gate::test_support::top;
use crate::hit_gate::{self, Form, MANIFEST, OBLIGATIONS};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::frame_support::{Tree, written};
use crate::measurement_frame::test_support::{Opens, shell_word};
use crate::measurement_frame::tracked_tree::{commit, starts};
use crate::measurement_frame::{RECORDS_PATH, Sources, checkout_sources};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::readiness::runbooks::tests::{self as runbooks, expected, laid, opened, planted};
use crate::readiness::sources::tests::built;
use crate::readiness::{
    self as rd, CONFIRMS, DEFERRED, GAMEDAY_JUDGES, INPUT_LIMIT, PINS, RECORD_LIMIT, SUBJECT,
    check, pinned_files, record_support,
};
use crate::recovery_packages;
use crate::restart::{rerun, started_again};
use crate::sizing_worksheet::WORKSHEET;
use crate::sizing_worksheet::check_support as recorded_worksheet;
use crate::text::Text;
use crate::tools::gameday_judge;

const RECORDED: &str = include_str!("command_recorded.json");
const BASE_CASE: &str = "the_base_record_lists_every_gate_open_and_reads_not_ready";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object: {other:?}"),
});

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn object_of(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn rows() -> &'static [Value] {
    items(member(&DOCUMENT, "rows"))
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(object_of)
        .find(|row| word(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document holds the row {name}"))
}

/// The exit and both streams of one call of [`command`].
type Ran = (u8, String, String);

fn ran(args: &[&str], sources: &mut Sources) -> Ran {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(&args, sources, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the entry writes UTF-8");
    (code, text(out), text(err))
}

/// `ran_within` builds the argument list, runs [`command`] alone with `limit` as the thread's
/// allocation limit, and decodes the two streams after [`crate::heap::limited`] returns.
fn ran_within(limit: usize, args: &[&str], sources: &mut Sources) -> Ran {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = crate::heap::limited(limit, || command(&args, sources, &mut out, &mut err));
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the entry writes UTF-8");
    (code, text(out), text(err))
}

fn bare(root: &Path, empty: &Path) -> Sources {
    let environ = vec![(OsString::from("PATH"), empty.as_os_str().to_owned())];
    checkout_sources(root, environ).expect("the root resolves")
}

fn refusal(sentence: &str) -> String {
    format!("readiness: refused: {sentence}\n")
}

fn pinned_path(key: &str) -> &'static str {
    let (_, path, _) = PINS.iter().find(|(name, ..)| *name == key).expect("a pin");
    path
}

/// `DIFFERS` holds the entry's own stderr for each recorded row on which it differs from the script;
/// `<cwd>` stands for the process's working directory.
const DIFFERS: [(&str, &str); 17] = [
    (
        "check of an absent record",
        "readiness: refused: readiness record '<scratch>/absent.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "check of a record that is no JSON",
        "readiness: refused: readiness record is not JSON: expected a value at byte 6\n",
    ),
    (
        "check of --record=--",
        "readiness: refused: readiness record '--' is unreadable: No such file or directory\n",
    ),
    (
        "pin of an absent always-pinned file",
        "readiness: refused: verification/measurement/acceptance.json \
         PosixPath('<scratch>/root/verification/measurement/acceptance.json') is unreadable: No such \
         file or directory\n",
    ),
    (
        "pin of a record that is no JSON",
        "readiness: refused: readiness record is not JSON: expected ',' or '}' at byte 608\n",
    ),
    (
        "pin of a record in a directory that refuses the write",
        "readiness: refused: --output '<scratch>/shut/failover.json' is not written: the sibling's \
         create: Permission denied\n",
    ),
    (
        "pin through a link loop",
        "readiness: refused: readiness record '<scratch>/loop.json' is unreadable: Too many levels of \
         symbolic links\n",
    ),
    (
        "pin of an absent record",
        "readiness: refused: readiness record '<scratch>/failover.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "pin of an absent record over an absent always-pinned file",
        "readiness: refused: readiness record '<scratch>/failover.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "pin of a record that is no JSON over an absent always-pinned file",
        "readiness: refused: verification/measurement/acceptance.json \
         PosixPath('<scratch>/root/verification/measurement/acceptance.json') is unreadable: No such \
         file or directory\n",
    ),
    (
        "pin of --record=--",
        "readiness: refused: readiness record '<scratch>/--' is unreadable: No such file or directory\n",
    ),
    (
        "judge of an absent record",
        "readiness: refused: readiness record '<scratch>/failover.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "judge of a record that is no JSON",
        "readiness: refused: readiness record is not JSON: expected a value at byte 6\n",
    ),
    (
        "judge of an absent record and an absent script file",
        "readiness: refused: hardware-lane.py \
         PosixPath('<scratch>/root/scripts/hardware-lane.py') is unreadable: No such file or \
         directory\n",
    ),
    (
        "judge of an absent record with an output",
        "readiness: refused: readiness record '<scratch>/failover.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "judge over an absent always-pinned file",
        "readiness: refused: verification/measurement/acceptance.json \
         PosixPath('<scratch>/root/verification/measurement/acceptance.json') is unreadable: No such \
         file or directory\n",
    ),
    (
        "judge over an absent always-pinned file and no inputs file",
        "readiness: refused: verification/measurement/acceptance.json \
         PosixPath('<scratch>/root/verification/measurement/acceptance.json') is unreadable: No such \
         file or directory\n",
    ),
];

/// One recorded row laid out in its own scratch directory, the row's `<scratch>`, beside an empty
/// directory that its `Sources` name as `PATH`.
struct Laid {
    _scratch: Scratch,
    base: PathBuf,
    empty: PathBuf,
    restricted: Vec<PathBuf>,
}

impl Laid {
    fn new(name: &str, ops: &[Value]) -> Self {
        let scratch = Scratch::new("readiness-command");
        let (base, empty) = (scratch.0.join("row"), scratch.0.join("bin"));
        for directory in [&base, &empty, &base.join("root")] {
            made(directory, 0o700);
        }
        let mut restricted = Vec::new();
        for op in ops {
            let [kind, at, arg] = items(op) else {
                panic!("an op holds three members: {op:?}");
            };
            let at = base.join(word(at));
            match word(kind) {
                "file" => {
                    let text = word(arg);
                    if text.contains("<scratch>") {
                        unescaped(name, &base);
                    }
                    written(&at, placed(text, &base).as_bytes());
                }
                "pad" => written(&at, &padded(pad(name, arg))),
                "dir" => made(&at, mode(arg)),
                "link" => symlink(placed(word(arg), &base), &at).expect("the link is made"),
                "mode" => {
                    set_mode(&at, mode(arg));
                    restricted.push(at);
                }
                other => panic!("the op {other}"),
            }
        }
        Self {
            _scratch: scratch,
            base,
            empty,
            restricted,
        }
    }

    fn shown(&self, text: &str) -> String {
        text.replace(
            self.base.to_str().expect("the scratch path is UTF-8"),
            "<scratch>",
        )
    }
}

impl Drop for Laid {
    fn drop(&mut self) {
        for directory in &self.restricted {
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }
    }
}

fn made(at: &Path, mode: u32) {
    fs::DirBuilder::new()
        .mode(mode)
        .create(at)
        .expect("the directory is made");
    set_mode(at, mode);
}

fn set_mode(at: &Path, mode: u32) {
    fs::set_permissions(at, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

fn padded(length: usize) -> Vec<u8> {
    spaced(br#"{"pins": {}}"#.to_vec(), length)
}

/// `spaced` returns `bytes` with spaces appended up to `length` bytes. Bytes of that length or
/// longer come back unchanged, as the recorder's padding leaves them.
fn spaced(mut bytes: Vec<u8>, length: usize) -> Vec<u8> {
    if bytes.len() < length {
        bytes.resize(length, b' ');
    }
    bytes
}

fn lengthened(bytes: Vec<u8>, length: u64) -> Vec<u8> {
    let length = usize::try_from(length).expect("the length fits usize");
    assert!(
        bytes.len() < length,
        "the text is shorter than {length} bytes"
    );
    spaced(bytes, length)
}

/// A row's file text takes the row's directory path between the quotation marks of a JSON string
/// unescaped.
///
/// # Panics
///
/// `unescaped` panics where `base` holds a quotation mark, a backslash or a control character.
fn unescaped(name: &str, base: &Path) {
    let shown = base.to_str().expect("the scratch path is UTF-8");
    let escaped = |c: char| c == '"' || c == '\\' || c.is_control();
    assert!(
        !shown.chars().any(escaped),
        "{name}: the scratch path {shown:?} holds a quotation mark, a backslash or a control \
         character, which a JSON string escapes and the row's file text does not"
    );
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count fits usize"),
        other => panic!("a count, not {other:?}"),
    }
}

const PAD_MAX: u64 = RECORD_LIMIT + 2;

/// `pad_length` accepts integers from zero through [`PAD_MAX`] inclusive. Every error names the
/// row. For a non-integer, the error shows the supplied value; for an out-of-range integer, it
/// gives the length and [`PAD_MAX`].
fn pad_length(name: &str, value: &Value) -> Result<usize, String> {
    let length = match value {
        Value::Integer(length) => length.to_string(),
        other => {
            return Err(format!(
                "{name}: a pad's length is an integer, not {other:?}"
            ));
        }
    };
    match length.parse::<u64>() {
        Ok(bytes) if bytes <= PAD_MAX => {
            Ok(usize::try_from(bytes).expect("the maximum fits usize"))
        }
        _ => Err(format!(
            "{name}: a pad of {length} bytes lies outside 0 to {PAD_MAX} bytes"
        )),
    }
}

/// # Panics
///
/// `pad` panics if `value` is not an integer in `0..=PAD_MAX`.
fn pad(name: &str, value: &Value) -> usize {
    pad_length(name, value).unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn mode(value: &Value) -> u32 {
    u32::try_from(count(value)).expect("a mode fits u32")
}

fn placed(text: &str, base: &Path) -> String {
    text.replace(
        "<scratch>",
        base.to_str().expect("the scratch path is UTF-8"),
    )
}

/// `listing` maps each entry below `base`, by its path relative to `base`, to its kind, a link's
/// target with `base` as `<scratch>` and a file's SHA-256, as the recorder lists a row's tree.
fn listing(base: &Path) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    let mut pending = vec![base.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let at = entry.expect("the entry reads").path();
            let path = at
                .strip_prefix(base)
                .expect("the entry stands below the base")
                .to_str()
                .expect("a scratch path is UTF-8")
                .to_owned();
            let meta = fs::symlink_metadata(&at).expect("the entry's status reads");
            let shown = if meta.file_type().is_symlink() {
                let target = fs::read_link(&at).expect("the link reads");
                let target = target.to_str().expect("a target is UTF-8");
                vec![
                    "link".to_owned(),
                    target.replace(base.to_str().expect("UTF-8"), "<scratch>"),
                ]
            } else if meta.is_dir() {
                pending.push(at.clone());
                vec!["dir".to_owned()]
            } else {
                let bytes = fs::read(&at).expect("the file reads");
                vec!["file".to_owned(), hexdigest(&bytes)]
            };
            found.push((path, shown));
        }
    }
    found.sort();
    found
}

/// `changed` is the recorder's `changed` member over two listings: each path whose entry differs,
/// with its entry afterwards or null.
fn changed(before: &[(String, Vec<String>)], after: &[(String, Vec<String>)]) -> Value {
    let entry = |list: &[(String, Vec<String>)], path: &str| {
        list.iter()
            .find(|(at, _)| at == path)
            .map(|(_, entry)| entry.clone())
    };
    let mut paths: Vec<&String> = before.iter().chain(after).map(|(path, _)| path).collect();
    paths.sort();
    paths.dedup();
    let mut shown = Object::new();
    for path in paths {
        let (old, new) = (entry(before, path), entry(after, path));
        if old != new {
            let value = new.map_or(Value::Null, |entry| {
                Value::Array(
                    entry
                        .into_iter()
                        .map(|part| Value::String(Text::from(part)))
                        .collect(),
                )
            });
            shown.insert(path.as_str(), value);
        }
    }
    Value::Object(shown)
}

fn program(text: &str) -> String {
    text.replace("readiness.py", "readiness")
}

fn args_of(row: &Object, base: &Path) -> Vec<String> {
    items(member(row, "argv"))
        .iter()
        .map(|arg| placed(word(arg), base))
        .collect()
}

/// `within` runs `call` on a thread whose file system context is its own and whose working directory
/// is `directory`, so a relative path the call names resolves there.
fn within<T: Send>(directory: &Path, call: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(directory).expect("the thread enters its directory");
                call()
            })
            .join()
            .expect("the thread's call returns")
    })
}

/// `writable` tells whether this process creates a file in `directory` whatever its mode says, and
/// removes `.probe` after it creates it.
fn writable(directory: &Path) -> bool {
    let probe = directory.join(".probe");
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if made {
        fs::remove_file(&probe).expect("the probe goes");
    }
    made
}

/// `replayed_at` lays `row` and runs the entry on the row's arguments over `Sources` of the row's root,
/// in the row's own directory, the recorder's working directory. It checks the exit and both streams
/// against the row's, where a matching [`DIFFERS`] entry stands for them as exit 2, an empty `out` and
/// its text on `err`; then the changed entries against the row's `changed`, and, where the row holds
/// `record`, the bytes of the file `record` in the row's directory against the member `record`. A row
/// whose restricted directory this process can write returns before the command runs.
fn replayed_at(row: &Object, record: &str) {
    let name = word(member(row, "name"));
    let laid = Laid::new(name, items(member(row, "lay")));
    if laid.restricted.iter().any(|directory| writable(directory)) {
        eprintln!("{name}: skipped, since this process writes a directory of mode 0500");
        return;
    }
    let mut sources = bare(&laid.base.join("root"), &laid.empty);
    let args = args_of(row, &laid.base);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = listing(&laid.base);
    let (code, out, err) = within(&laid.base, || ran(&args, &mut sources));
    let after = listing(&laid.base);
    let script = (
        u8::try_from(count(member(row, "exit"))).expect("an exit fits u8"),
        program(word(member(row, "stdout"))),
        program(word(member(row, "stderr"))),
    );
    let expected = match DIFFERS.iter().find(|(differing, _)| *differing == name) {
        Some((_, own)) => {
            let own = (2, String::new(), (*own).to_owned());
            assert_ne!(own, script, "{name}: a row of DIFFERS differs");
            own
        }
        None => script,
    };
    assert_eq!(
        (code, laid.shown(&out), laid.shown(&err)),
        expected,
        "{name}"
    );
    assert_eq!(changed(&before, &after), *member(row, "changed"), "{name}");
    if let Some(expected) = row.get("record") {
        let written = fs::read(laid.base.join(record)).expect("the record reads");
        assert_eq!(written, word(expected).as_bytes(), "{name}");
    }
}

fn replayed(row: &Object) {
    replayed_at(row, "failover.json");
}

/// A row that holds one of these members runs over a committed tree; a row that holds none is a
/// scratch row.
const MARKS: [&str; 3] = ["edit", "twin", "lane"];

fn scratch_row(row: &Object) -> bool {
    MARKS.iter().all(|mark| row.get(mark).is_none())
}

#[test]
fn each_recorded_row_gives_the_script_s_exit_streams_and_record_bytes() {
    let recorded = object_of(member(&DOCUMENT, "recorded"));
    assert_eq!(word(member(recorded, "python")), "3.9.25");
    let mut replays = 0;
    for row in rows().iter().map(object_of) {
        if scratch_row(row) {
            replayed(row);
            replays += 1;
        }
    }
    assert_eq!(replays, 68);
    for (name, _) in DIFFERS {
        assert!(scratch_row(row(name)), "{name}");
    }
}

/// `panic_of` returns the `String` panic payload. It panics if `call` returns normally or panics
/// with another payload type.
fn panic_of(call: impl FnOnce()) -> String {
    let panic =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).expect_err("the call panics");
    match panic.downcast::<String>() {
        Ok(text) => *text,
        Err(_) => panic!("the panic holds a formatted text"),
    }
}

/// Both row readers lay a pad of [`PAD_MAX`] bytes whole and refuse a pad one byte longer with
/// the row's name and the range. An integer above `u64::MAX` and a negative integer produce the
/// same diagnostic. For a non-integer, the error gives the row name and the supplied value. A pad
/// shorter than the text leaves the text whole.
#[test]
fn a_pad_past_the_limit_and_two_bytes_is_refused_by_the_row_s_name_and_the_maximum() {
    let length = |bytes: u64| Value::Integer(bytes.into());
    let laying = |bytes: u64| {
        Value::Array(vec![
            text_value("pad"),
            text_value("failover.json"),
            length(bytes),
        ])
    };
    let editing = |bytes: u64| [text_value("pad"), length(bytes)];
    let laid_bytes = |name: &str, bytes: u64| {
        let laid = Laid::new(name, &[laying(bytes)]);
        fs::read(laid.base.join("failover.json")).expect("the padded record reads")
    };
    let longest = usize::try_from(PAD_MAX).expect("the maximum fits usize");
    let at = "at the maximum";
    assert_eq!(pad_length(at, &length(PAD_MAX)), Ok(longest));
    assert_eq!(laid_bytes(at, PAD_MAX).len(), longest);
    assert_eq!(edited(at, b"{}", &editing(PAD_MAX)).len(), longest);
    let above = "above the maximum";
    let refused =
        |shown: &str| format!("{above}: a pad of {shown} bytes lies outside 0 to 1048578 bytes");
    assert_eq!(
        pad_length(above, &length(PAD_MAX + 1)),
        Err(refused("1048579"))
    );
    let through_lay = panic_of(|| drop(Laid::new(above, &[laying(PAD_MAX + 1)])));
    assert_eq!(through_lay, refused("1048579"));
    let through_edit = panic_of(|| drop(edited(above, b"{}", &editing(PAD_MAX + 1))));
    assert_eq!(through_edit, refused("1048579"));
    let digits = "9".repeat(30);
    let long = json::parse(&digits).expect("an integer parses");
    assert_eq!(pad_length(above, &long), Err(refused(&digits)));
    let negative = json::parse("-1").expect("an integer parses");
    assert_eq!(pad_length(above, &negative), Err(refused("-1")));
    assert_eq!(
        pad_length("no integer", &text_value("7")),
        Err("no integer: a pad's length is an integer, not String('7')".to_owned())
    );
    assert_eq!(laid_bytes("a short pad", 4), br#"{"pins": {}}"#);
    let text = br#"{"record": 1}"#;
    assert_eq!(edited("a short pad", text, &editing(4)), text);
    assert_eq!(edited("a short pad", text, &editing(0)), text);
}

/// The role's start names its token directory in this variable.
const DASHES_START: &str = "KESTRIKE_READINESS_DASHES_START";
const STALE: &[u8] = b"stale";
const DASHED: [&str; 2] = ["check of --record=--", "pin of --record=--"];

/// Each pair holds the name of a recorded row that uses `failover.json` and the command of
/// the row [`dashed`] builds from it.
const DONORS: [(&str, &str); 2] = [
    ("check of a repeated key", "check"),
    ("pin of one wrong pin", "pin"),
];

/// `dashed` copies the recorded row `donor`, replacing `failover.json` with `--` in `lay` paths
/// and existing `changed` keys, and gives it the arguments `command` and `--record=--`.
fn dashed(donor: &str, command: &str) -> Object {
    let renamed = |path: &str| match path {
        "failover.json" => "--".to_owned(),
        other => other.to_owned(),
    };
    let mut built = row(donor).clone();
    let lay = items(member(&built, "lay"))
        .iter()
        .map(|op| match items(op) {
            [kind, at, arg] => Value::Array(vec![
                kind.clone(),
                text_value(&renamed(word(at))),
                arg.clone(),
            ]),
            other => panic!("an op holds three members: {other:?}"),
        });
    let lay = Value::Array(lay.collect());
    let mut changed = Object::new();
    for (path, entry) in object_of(member(&built, "changed")).iter() {
        changed.insert(renamed(&path.to_string()).as_str(), entry.clone());
    }
    let argv = vec![text_value(command), text_value("--record=--")];
    built.insert("argv", Value::Array(argv));
    built.insert("lay", lay);
    built.insert("changed", Value::Object(changed));
    built
}

/// The role starts in a directory where `--` contains [`STALE`]. Each row of [`DASHED`] gives
/// the outcome it gives with no such file, and each row of [`DONORS`] with its record laid as `--`
/// in the row's own directory gives the donor's outcome over that record. The watch on the
/// starting directory reports an open of `--` for the role's last read and none for the replays.
fn dashes_role() {
    let start = std::env::current_dir().expect("the working directory reads");
    assert_eq!(fs::read("--").expect("the stale file reads"), STALE);
    let mut opens = Opens::own(&start);
    for name in DASHED {
        assert!(scratch_row(row(name)), "{name}");
        replayed(row(name));
    }
    for (donor, command) in DONORS {
        let hand = dashed(donor, command);
        assert_ne!(&hand, row(donor), "{donor}");
        replayed_at(&hand, "--");
    }
    let stale = |names: &[String]| names.iter().any(|name| name == "--");
    let during = opens.present();
    assert!(!stale(&during), "{during:?}");
    assert_eq!(fs::read("--").expect("the stale file reads"), STALE);
    let behind = opens.present();
    assert!(stale(&behind), "{behind:?}");
}

/// The case starts this executable on itself in a scratch directory that holds a stale `--` and
/// that is the role's temporary directory, so a lookup in the role's starting directory is
/// distinguishable from a lookup in a row's directory. The stale file keeps its bytes.
#[test]
fn a_stale_file_named_two_dashes_in_the_starting_directory_is_not_opened() {
    const NAME: &str = "a_stale_file_named_two_dashes_in_the_starting_directory_is_not_opened";
    if started_again(DASHES_START).is_some() {
        return dashes_role();
    }
    let scratch = Scratch::new("readiness-dashes");
    let stale = scratch.0.join("--");
    written(&stale, STALE);
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut launcher = std::process::Command::new(executable);
    launcher.current_dir(&scratch.0).env("TMPDIR", &scratch.0);
    rerun(launcher, module_path!(), NAME, DASHES_START);
    assert_eq!(fs::read(&stale).expect("the stale file reads"), STALE);
}

/// `twin` writes these documents for each path the row's pinned files leave empty: the worksheet and
/// the four measurement records from the texts of the worksheet's `check_recorded.json`, whose frame,
/// statistics, policy and worksheet the row's recorded acceptance record pins, and
/// `verification/obligations.json` and `verification/quint/expected.json` from the checkout. The
/// row's pinned files write `scripts/hardware-profiles.json` from the recorded pins. The row's
/// acceptance record comes from `context_recorded.json`, so a recording of `check_recorded.json` over
/// other frame, statistics, policy or worksheet texts makes the twin's acceptance check refuse the
/// record's pins until `context_recorded.json` is recorded over the same texts.
const ACCEPTANCE_DOCUMENTS: [&str; 8] = [
    MANIFEST,
    OBLIGATIONS,
    QUINT,
    WORKSHEET,
    "verification/measurement/frame.json",
    "verification/measurement/statistics.json",
    "verification/measurement/policy.json",
    "verification/measurement/revisions.json",
];

/// `recorded_document` returns the text the worksheet's `check_recorded.json` holds for `path`, the
/// worksheet or one of the four measurement records.
fn recorded_document(path: &str) -> Option<&'static str> {
    if path == WORKSHEET {
        return Some(recorded_worksheet::worksheet_text());
    }
    let name = path.strip_prefix("verification/measurement/")?;
    let records = object_of(recorded_worksheet::recorded("records"));
    Some(word(member(records, name)))
}

/// The tree of the whole check's base row and the `Sources` of its stand-ins, with the row's record
/// as the entry's `pin` left it.
struct Twin {
    tree: Tree,
    sources: Sources,
    record: Vec<u8>,
}

/// `twin` builds the tree of the frame that the worksheet's `check_recorded.json` holds, with each
/// pinned file of the [`BASE_CASE`] row's context at its path in [`PINS`], the game-day catalog that
/// the row's context parses in place of its pinned bytes, each document of [`ACCEPTANCE_DOCUMENTS`]
/// that the pinned files leave unwritten, and the row's record at [`RECORD`], which the entry's `pin`
/// then pins to the catalog's bytes. The catalog file holds the row's `gamedays` member because the
/// entry reads the catalog from its file, where the row hands the check the member.
fn twin() -> Twin {
    let rows = check::tests::rows();
    let row = rows
        .iter()
        .find(|row| row.case == Some(BASE_CASE))
        .expect("the check's rows hold the base record's row");
    let (record, committed) = check::tests::world(row, Path::new("/"));
    let mut files: Vec<(&str, Vec<u8>)> = Vec::new();
    for (key, data) in &committed.context.files {
        let path = pinned_path(key);
        let data = match (*key, &committed.context.gamedays) {
            ("gamedays_sha256", Some(catalog)) => Some(json::dump(catalog).into_bytes()),
            _ => data.clone(),
        };
        files.extend(data.map(|data| (path, data)));
    }
    for path in ACCEPTANCE_DOCUMENTS {
        if !files.iter().any(|(written, _)| *written == path) {
            let data = match recorded_document(path) {
                Some(text) => text.as_bytes().to_vec(),
                None => fs::read(top().join(path)).expect("the committed document reads"),
            };
            files.push((path, data));
        }
    }
    files.push((RECORD, json::line(&record).into_bytes()));
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(path, data)| (*path, &data[..]))
        .collect();
    let frame = recorded_document("verification/measurement/frame.json").expect("a recorded frame");
    let frame = json::parse_unique(frame).expect("the recorded frame is JSON");
    let tree = Tree::new(&frame, &[], &files);
    let mut sources = tree.sources();
    let (code, out, err) = ran(&["pin"], &mut sources);
    assert_eq!((code, err.as_str()), (0, ""), "the twin's pin");
    assert!(out.starts_with("wrote pin gamedays_sha256: "), "{out}");
    let record = fs::read(tree.root().join(RECORD)).expect("the twin's record reads");
    Twin {
        tree,
        sources,
        record,
    }
}

/// `edited` applies the `edit` of the committed row `name` to the twin's record text.
fn edited(name: &str, record: &[u8], edit: &[Value]) -> Vec<u8> {
    let text = std::str::from_utf8(record).expect("the record is UTF-8");
    let parsed = || json::parse(text).expect("the twin's record parses");
    match edit {
        [kind] if word(kind) == "none" => record.to_vec(),
        [kind] if word(kind) == "dump" => json::line(&parsed()).into_bytes(),
        [kind, length] if word(kind) == "pad" => spaced(record.to_vec(), pad(name, length)),
        [kind, gates, gate] if word(kind) == "pop" => {
            let mut record = parsed();
            let Value::Object(members) = &mut record else {
                panic!("the record is an object");
            };
            let Some(Value::Object(gates)) = members.get_mut(word(gates)) else {
                panic!("the record holds its gates");
            };
            assert!(
                gates.remove(word(gate)).is_some(),
                "the gates hold the gate"
            );
            json::line(&record).into_bytes()
        }
        [kind, old, new] if word(kind) == "replace" => {
            let dumped = json::line(&parsed());
            assert_eq!(dumped.matches(word(old)).count(), 1, "{}", word(old));
            dumped.replace(word(old), word(new)).into_bytes()
        }
        other => panic!("the edit {other:?}"),
    }
}

/// `committed_row` runs `check` over the twin on the named row's edit of the twin's record, written to
/// a file of its own, and returns the entry's exit, last line of `out` and `err` beside the script's
/// recorded ones. It also holds a refusal's `out` empty and an accepted row's whole `out` to the
/// library's text over the twin, which the edits of padding and dumping leave as they parse.
fn committed_row(twin: &mut Twin, name: &str) -> [(u8, String, String); 2] {
    let recorded = row(name);
    let scratch = Scratch::new("readiness-twin");
    let path = scratch.0.join("failover.json");
    written(
        &path,
        &edited(name, &twin.record, items(member(recorded, "edit"))),
    );
    let given = path.to_str().expect("the scratch path is UTF-8");
    let (code, out, err) = ran(&["check", "--record", given], &mut twin.sources);
    if code == 0 {
        assert_eq!(out, library(twin), "{name}");
    } else {
        assert_eq!(out, "", "{name}");
    }
    let verdict = out.trim_end_matches('\n').rsplit('\n').next().unwrap_or("");
    let shown = scratch.0.to_str().expect("the scratch path is UTF-8");
    let script = (
        u8::try_from(count(member(recorded, "exit"))).expect("an exit fits u8"),
        word(member(recorded, "verdict")).to_owned(),
        word(member(recorded, "stderr")).to_owned(),
    );
    [
        (code, verdict.to_owned(), err.replace(shown, "<scratch>")),
        script,
    ]
}

fn committed_rows(names: &[&str]) {
    let mut twin = twin();
    for name in names {
        let [entry, script] = committed_row(&mut twin, name);
        assert_eq!(entry, script, "{name}");
    }
}

/// The members of `open` that the base row's report takes from the recorded context's acceptance
/// gates, the Quint manifest's blocked cases and the hit gate's items, which the entry computes from
/// the tree's own documents.
const COMPUTED: [&str; 3] = ["end-contract", "acceptance", "real-path"];

/// `library` formats the report and verdict of [`check`](crate::readiness::check) for the twin's
/// record and a context that the library's own functions build over the twin's tree and `Sources`.
fn library(twin: &mut Twin) -> String {
    let root = twin.sources.root().to_path_buf();
    let record = recovery_packages::parse(&twin.record, &Text::from(SUBJECT)).expect("it parses");
    let sources = &mut twin.sources;
    let committed = rd::context(
        &root,
        || pinned_files(&root, &PINS, INPUT_LIMIT),
        || {
            acceptance::context(
                sources,
                &root.join(MANIFEST),
                &root.join(OBLIGATIONS),
                &root.join(RECORDS_PATH),
                &root.join(QUINT),
                &root.join(WORKSHEET),
            )
        },
        || {
            hit_gate::read_file(
                &root.join(QUINT),
                Form::Path,
                &Text::from("Quint manifest"),
                None,
            )
        },
        acceptance::check,
        hit_gate::check,
    )
    .expect("the context builds");
    let report = rd::check(&record, &committed, sources, &DEFERRED, &GAMEDAY_JUDGES)
        .expect("the record checks");
    let verdict = word(member(&report, "verdict")).to_owned();
    format!(
        "{}\n{verdict}\n",
        json::indented_in_order_by(&Value::Object(report), 1)
    )
}

/// `check` prints the report with an indent of one and its members in the base row's order, then
/// `NOT READY`. The report matches the base row's recorded values, each member of `open` as
/// [`check::tests::spoken`] words it, outside the three members of `open` in [`COMPUTED`], and the
/// whole text equals the library's over the same tree.
#[test]
fn check_prints_the_open_gates_and_the_line_not_ready() {
    let mut twin = twin();
    let (code, out, err) = ran(&["check"], &mut twin.sources);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, library(&mut twin));
    let (body, verdict) = out
        .strip_suffix('\n')
        .and_then(|text| text.rsplit_once('\n'))
        .expect("the report stands ahead of the verdict line");
    assert_eq!(verdict, "NOT READY");
    let report = json::parse(body).expect("the report is JSON");
    assert_eq!(json::indented_in_order_by(&report, 1), body);
    let report = object_of(&report);
    let record = json::parse(std::str::from_utf8(&twin.record).expect("UTF-8")).expect("JSON");
    let gates = object_of(member(object_of(&record), "gates"));
    let unlifted: Vec<Value> = gates
        .iter()
        .filter(|(_, gate)| member(object_of(gate), "lifted") == &Value::Bool(false))
        .map(|(name, _)| Value::String(name.clone()))
        .collect();
    assert!(!unlifted.is_empty());
    assert_eq!(member(report, "gates"), &Value::Array(unlifted));
    assert_eq!(word(member(report, "verdict")), "NOT READY");
    let rows = check::tests::rows();
    let base = rows
        .iter()
        .find(|row| row.case == Some(BASE_CASE))
        .expect("the base row");
    let recorded = object_of(member(object_of(member(base.value, "result")), "value"));
    let keys = |object: &Object| {
        object
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(report), keys(recorded));
    for (key, value) in recorded.iter() {
        if *key != "open" {
            assert_eq!(member(report, &key.to_string()), value, "{key}");
        }
    }
    let (open, opened) = (
        object_of(member(report, "open")),
        object_of(member(recorded, "open")),
    );
    assert_eq!(keys(open), keys(opened));
    for (key, value) in opened.iter() {
        let name = key.to_string();
        if !COMPUTED.contains(&name.as_str()) {
            assert_eq!(member(open, &name), &check::tests::spoken(value), "{name}");
        }
    }
}

/// `check` refuses a repeated key or an unreadable record before it builds the context, so the
/// replaying stand-ins keep every reply unread. Where the record parses, `check` builds the context
/// and the frame check reads replies.
#[test]
fn check_refuses_a_repeated_key_or_an_unreadable_record_before_it_builds_the_context() {
    let mut twin = twin();
    let unread = twin.tree.unread();
    assert!(!unread.is_empty());
    let record = json::parse(std::str::from_utf8(&twin.record).expect("UTF-8")).expect("JSON");
    let text = json::indented_in_order_by(&record, 1);
    let repeated = [
        text.replacen(
            "\"lifted\": false",
            "\"lifted\": true, \"lifted\": false",
            1,
        ),
        text.replacen("\"gates\": {", "\"gates\": {\n  \"models\": {}, ", 1),
    ];
    let scratch = Scratch::new("readiness-before");
    for (at, body) in repeated.iter().enumerate() {
        assert_ne!(body, &text);
        let path = scratch.0.join(format!("repeated-{at}.json"));
        written(&path, body.as_bytes());
        let given = path.to_str().expect("UTF-8");
        let (code, out, err) = ran(&["check", "--record", given], &mut twin.sources);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(
            err.contains("readiness record repeats an object key"),
            "{err}"
        );
    }
    let absent = scratch.0.join("absent.json");
    let given = absent.to_str().expect("UTF-8");
    let (code, out, err) = ran(&["check", "--record", given], &mut twin.sources);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.contains("readiness record") && err.contains("is unreadable"),
        "{err}"
    );
    assert_eq!(twin.tree.unread(), unread);
    let parsed = scratch.0.join("parsed.json");
    written(&parsed, b"{}");
    let given = parsed.to_str().expect("UTF-8");
    let (code, _, err) = ran(&["check", "--record", given], &mut twin.sources);
    assert_eq!(code, 2, "{err}");
    assert_ne!(twin.tree.unread(), unread);
}

#[test]
fn a_command_line_without_its_command_or_inputs_is_a_usage_error() {
    let scratch = Scratch::new("readiness-usage");
    let mut sources = bare(&scratch.0, &scratch.0);
    for args in [&[][..], &["judge"], &["verdict"]] {
        let (code, out, err) = ran(args, &mut sources);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}");
        assert!(err.starts_with("usage:"), "{args:?}: {err}");
    }
}

/// Each of the three `check` cases below runs a contiguous slice of `COMMITTED`, whose first row the
/// `check` command accepts and whose remaining rows it rejects.
const COMMITTED: [&str; 7] = [
    "check of the committed record",
    "check of the committed record less gate authority",
    "check of the dumped committed record",
    "check of the dumped committed record with a class repeated",
    "check of the dumped committed record with a kind repeated",
    "check of the committed record padded to its limit",
    "check of the committed record padded past its limit",
];

#[test]
fn check_exits_2_on_a_refused_record() {
    committed_rows(&COMMITTED[..2]);
}

#[test]
fn check_exits_2_on_a_repeated_key() {
    committed_rows(&COMMITTED[2..5]);
}

#[test]
fn check_exits_2_on_a_record_over_its_byte_limit() {
    committed_rows(&COMMITTED[5..]);
}

#[test]
fn each_committed_row_is_held_by_a_case() {
    let mut edited: Vec<&str> = rows()
        .iter()
        .map(object_of)
        .filter(|row| row.get("edit").is_some())
        .map(|row| word(member(row, "name")))
        .collect();
    let mut held = COMMITTED.to_vec();
    edited.sort_unstable();
    held.sort_unstable();
    assert_eq!(edited, held);
}

const ANCHORED: &str = "a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form";

/// The entry's refusal of a decimal reference of 4,301 digits, where the script raises `ValueError`.
const TOO_LONG: &str = "a decimal character reference of 4301 digits passes the 4300 digits that an integer's text holds";

fn digested(keep: impl Fn(&runbooks::Row) -> bool) -> usize {
    let planted = planted();
    let root = planted
        .root
        .to_str()
        .expect("the tree's path is UTF-8")
        .to_owned();
    let mut held = 0;
    for row in runbooks::rows()
        .iter()
        .filter(|row| row.used == "entry_digest" && keep(row))
    {
        held += 1;
        laid(&planted, row);
        let mut sources = built(&planted.root, &planted.tools);
        let path = word(member(row.args, "path"));
        let (code, out, err) = ran(&["digest", path], &mut sources);
        if opened(row, Some(&planted)) {
            eprintln!(
                "{}: skipped, since this process opens a file of mode 0",
                row.name
            );
            continue;
        }
        let err = err.replace(&root, "<root>");
        match expected(row) {
            ("value", value) => {
                let digest = word(value);
                let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
                assert!(
                    digest.len() == 64 && digest.bytes().all(hex),
                    "{}",
                    row.name
                );
                assert_eq!((code, out, err), (0, format!("{digest}\n"), String::new()));
            }
            ("refused", sentence) => {
                assert_eq!(
                    (code, out, err),
                    (2, String::new(), refusal(word(sentence)))
                );
            }
            (_, raised) => {
                assert_eq!(word(raised), "ValueError", "{}", row.name);
                assert_eq!((code, out, err), (2, String::new(), refusal(TOO_LONG)));
            }
        }
    }
    held
}

#[test]
fn the_digest_command_prints_the_digest_check_accepts_for_a_runbook() {
    let held = digested(|row| row.case != Some(ANCHORED));
    assert_eq!(held, 47);
}

#[test]
fn a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form() {
    let held = digested(|row| row.case == Some(ANCHORED));
    assert_eq!(held, 137);
}

/// For both runbooks, one with a link to a README section and one with none, the `digest` command
/// prints the row's recorded digest, 64 lowercase hexadecimal digits, and a line feed with exit 0.
#[test]
fn the_digest_command_reads_every_committed_runbook() {
    let names = [
        "a runbook that cites no anchor gives the digest of its bytes",
        "a runbook that links a README section gives the digest over both",
    ];
    let rows = runbooks::rows();
    for name in names {
        assert_eq!(expected(runbooks::named(&rows, name)).0, "value", "{name}");
    }
    assert_eq!(digested(|row| names.contains(&row.name)), 2);
}

/// `checkout_sources` resolves a link to the tree, so the entry digests the runbook under the tree's
/// own path.
#[test]
fn digest_reads_the_tree_that_a_linked_top_resolves_to() {
    let planted = planted();
    let rows = runbooks::rows();
    let row = runbooks::named(
        &rows,
        "a runbook that cites no anchor gives the digest of its bytes",
    );
    laid(&planted, row);
    let link = planted.scratch.0.join("linked");
    symlink(&planted.root, &link).expect("the link is made");
    let empty = planted.scratch.0.join("bin");
    made(&empty, 0o700);
    let mut sources = bare(&link, &empty);
    assert_eq!(
        sources.root(),
        planted.root.canonicalize().expect("it resolves")
    );
    assert_ne!(sources.root(), link);
    let (code, out, err) = ran(&["digest", word(member(row.args, "path"))], &mut sources);
    let (_, value) = expected(row);
    assert_eq!(
        (code, out, err),
        (0, format!("{}\n", word(value)), String::new())
    );
}

/// `Pinning` keeps the six committed pinned files under `root`, the committed record's bytes in
/// `committed`, and `records`, which holds only the case's record at `path`.
struct Pinning {
    _scratch: Scratch,
    root: PathBuf,
    records: PathBuf,
    path: PathBuf,
    empty: PathBuf,
    committed: Vec<u8>,
    pins: Object,
}

/// `pinning` copies the six pinned files and the committed record from the checkout. The cases rest on
/// the committed record's pins being right for the committed files, the premise of the script's own
/// cases of `pin`; a commit whose record and files disagree fails these cases with those.
fn pinning() -> Pinning {
    let scratch = Scratch::new("readiness-pin");
    let (root, records, empty) = (
        scratch.0.join("root"),
        scratch.0.join("records"),
        scratch.0.join("bin"),
    );
    for directory in [&root, &records, &empty] {
        made(directory, 0o700);
    }
    for (_, path, _) in PINS {
        let data = fs::read(top().join(path)).expect("the committed pinned file reads");
        written(&root.join(path), &data);
    }
    let committed = fs::read(top().join(RECORD)).expect("the committed record reads");
    let record = json::parse(std::str::from_utf8(&committed).expect("UTF-8")).expect("JSON");
    let pins = object_of(member(object_of(&record), "pins")).clone();
    let keys: Vec<String> = pins.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, PINS.map(|(key, ..)| key.to_owned()));
    Pinning {
        path: records.join("failover.json"),
        _scratch: scratch,
        root,
        records,
        empty,
        committed,
        pins,
    }
}

impl Pinning {
    /// `pin_at` writes `data` to `path` and passes `record` to `pin --record`; the two paths can
    /// differ.
    fn pin_at(&self, data: &[u8], record: &Path) -> (u8, String, String, Vec<u8>) {
        fs::write(&self.path, data).expect("the record is written");
        let mut sources = bare(&self.root, &self.empty);
        let given = record.to_str().expect("the record's path is UTF-8");
        let (code, out, err) = ran(&["pin", "--record", given], &mut sources);
        (
            code,
            out,
            err,
            fs::read(&self.path).expect("the record reads"),
        )
    }

    fn pin(&self, data: &[u8]) -> (u8, String, String, Vec<u8>) {
        self.pin_at(data, &self.path)
    }

    fn file(&self, key: &str) -> PathBuf {
        self.root.join(pinned_path(key))
    }

    fn digest(&self, key: &str) -> String {
        hexdigest(&fs::read(self.file(key)).expect("the pinned file reads"))
    }

    fn off(&self, key: &str, value: &str, data: &[u8]) -> Vec<u8> {
        let text = std::str::from_utf8(data).expect("the record is UTF-8");
        let old = format!("\"{key}\": {}", json::line(member(&self.pins, key)));
        assert_eq!(text.matches(&old).count(), 1, "{key}");
        text.replace(&old, &format!("\"{key}\": {value}"))
            .into_bytes()
    }

    fn zero(&self, key: &str) -> Vec<u8> {
        self.off(key, &format!("\"{}\"", "0".repeat(64)), &self.committed)
    }

    fn right(&self, key: &str, data: &[u8]) -> Vec<u8> {
        self.off(key, &format!("\"{}\"", self.digest(key)), data)
    }

    fn line(&self, key: &str) -> String {
        let path = pinned_path(key);
        format!("wrote pin {key}: {} of {path}\n", self.digest(key))
    }

    fn refused(&self, data: &[u8], messages: &[&str]) {
        let (code, out, err, after) = self.pin(data);
        assert_eq!(
            (code, out.as_str(), after.as_slice()),
            (2, "", data),
            "{err}"
        );
        assert!(err.starts_with("readiness: refused: "), "{err}");
        for message in messages {
            assert!(err.contains(message), "{message}: {err}");
        }
    }

    fn context(&self) -> rd::Context {
        let mut context = record_support::context(self.root.clone());
        context.files = pinned_files(&self.root, &PINS, INPUT_LIMIT).expect("the files read");
        context
    }

    fn check_pins(&self, data: &[u8]) -> Result<(), hit_gate::Refusal> {
        let record = json::parse(std::str::from_utf8(data).expect("UTF-8")).expect("JSON");
        rd::check_pins(object_of(&record), &self.context())
    }
}

#[test]
fn a_wrong_pin_fails_check_and_the_pin_the_command_writes_passes() {
    let pinning = pinning();
    for (key, path, _) in PINS {
        let wrong = pinning.zero(key);
        let refused = pinning
            .check_pins(&wrong)
            .expect_err("a wrong pin is refused");
        assert_eq!(
            refused.to_string(),
            format!("malformed readiness record: pin {key} is not the SHA-256 of {path}")
        );
        let (code, out, err, written) = pinning.pin(&wrong);
        assert_eq!(
            (code, out, err),
            (0, pinning.line(key), String::new()),
            "{key}"
        );
        assert_eq!(written, pinning.right(key, &pinning.committed), "{key}");
        if member(&pinning.pins, key) != &Value::Null {
            assert_eq!(written, pinning.committed, "{key}");
        }
        pinning.check_pins(&written).expect("the written pins pass");
    }
}

/// `pin` keeps the record's inode when every pin matches; when a pin differs, `pin` replaces the
/// record with a new file.
#[test]
fn pin_changes_no_byte_of_a_record_whose_pins_are_right() {
    let pinning = pinning();
    let committed = &pinning.committed;
    let unchanged = (0, String::new(), String::new(), committed.clone());
    assert_eq!(pinning.pin(committed), unchanged);
    assert!(pinning.file("alarms_sha256").is_file());
    for data in [
        pinning.off("alarms_sha256", "null", committed),
        pinning.right("alarms_sha256", committed),
    ] {
        assert_eq!(
            pinning.pin(&data),
            (0, String::new(), String::new(), data.clone())
        );
    }
    let inode = |pinning: &Pinning| fs::metadata(&pinning.path).expect("status").ino();
    let modified = |pinning: &Pinning| {
        fs::metadata(&pinning.path)
            .and_then(|meta| meta.modified())
            .expect("the modification time reads")
    };
    fs::write(&pinning.path, committed).expect("the record is written");
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 20);
    fs::File::options()
        .write(true)
        .open(&pinning.path)
        .and_then(|file| file.set_modified(old))
        .expect("the modification time is set");
    let before = inode(&pinning);
    let mut sources = bare(&pinning.root, &pinning.empty);
    let given = pinning.path.to_str().expect("UTF-8");
    assert_eq!(ran(&["pin", "--record", given], &mut sources).0, 0);
    assert_eq!((inode(&pinning), modified(&pinning)), (before, old));
    fs::write(&pinning.path, pinning.zero("gamedays_sha256")).expect("the record is written");
    let before = inode(&pinning);
    assert_eq!(ran(&["pin", "--record", given], &mut sources).0, 0);
    assert_ne!(inode(&pinning), before);
}

/// Every pin takes a wrong JSON value of a distinct byte length, which shows a skipped pin and a
/// write at another pin's place.
#[test]
fn pin_writes_every_pin_check_reads() {
    let pinning = pinning();
    let values = [
        "\"\"".to_owned(),
        "7".to_owned(),
        "false".to_owned(),
        r#"[1, {"a": "}"}]"#.to_owned(),
        r#"{"sha256": null}"#.to_owned(),
        format!("\"{}\"", "f".repeat(64)),
    ];
    let mut wrong = pinning.committed.clone();
    for ((key, ..), value) in PINS.iter().zip(&values) {
        wrong = pinning.off(key, value, &wrong);
    }
    assert!(pinning.check_pins(&wrong).is_err());
    let (code, out, err, written) = pinning.pin(&wrong);
    let lines: String = PINS.iter().map(|(key, ..)| pinning.line(key)).collect();
    assert_eq!((code, out, err), (0, lines, String::new()));
    assert_eq!(written, pinning.right("alarms_sha256", &pinning.committed));
    let record = json::parse(std::str::from_utf8(&written).expect("UTF-8")).expect("JSON");
    for (key, ..) in PINS {
        let pin = member(object_of(member(object_of(&record), "pins")), key);
        assert_eq!(word(pin), pinning.digest(key), "{key}");
    }
    pinning.check_pins(&written).expect("the written pins pass");
}

/// One file changed after every pin was right: the command writes that file's pin alone, at the
/// digest of the bytes the file holds.
#[test]
fn each_pin_is_written_from_the_bytes_its_own_file_holds() {
    let pinning = pinning();
    let every = pinning.right("alarms_sha256", &pinning.committed);
    assert_eq!(
        pinning.pin(&every),
        (0, String::new(), String::new(), every.clone())
    );
    for (key, ..) in PINS {
        let file = pinning.file(key);
        let original = fs::read(&file).expect("the file reads");
        let digest = hexdigest(&original);
        let mut merged = original.clone();
        merged.push(b'\n');
        fs::write(&file, &merged).expect("the file is written");
        let (code, out, err, written) = pinning.pin(&every);
        assert_eq!(
            (code, out, err),
            (0, pinning.line(key), String::new()),
            "{key}"
        );
        let text = std::str::from_utf8(&every).expect("UTF-8");
        assert_eq!(text.matches(&digest).count(), 1, "{key}");
        assert_eq!(
            written,
            text.replace(&digest, &hexdigest(&merged)).into_bytes()
        );
        fs::write(&file, &original).expect("the file is restored");
    }
}

#[test]
fn an_absent_file_is_refused_unless_its_pin_reads_null_and_the_record_stays_as_it_was() {
    let pinning = pinning();
    let wrong = pinning.zero("gamedays_sha256");
    let index = pinning.file("runbooks_sha256");
    let saved = fs::read(&index).expect("the index reads");
    fs::remove_file(&index).expect("the index goes");
    pinning.refused(
        &wrong,
        &["malformed readiness record: pin runbooks_sha256 names \
           docs/runbooks/failover/index.json, which is absent\n"],
    );
    let unpinned = pinning.off("runbooks_sha256", "null", &wrong);
    let fixed = pinning.off("runbooks_sha256", "null", &pinning.committed);
    let line = pinning.line("gamedays_sha256");
    assert_eq!(pinning.pin(&unpinned), (0, line, String::new(), fixed));
    written(&index, &saved);
    let acceptance = pinning.file("acceptance_sha256");
    let saved = fs::read(&acceptance).expect("the acceptance record reads");
    fs::remove_file(&acceptance).expect("the acceptance record goes");
    pinning.refused(
        &wrong,
        &["verification/measurement/acceptance.json", "is unreadable"],
    );
    written(&acceptance, &saved);
    pinning.refused(
        &pinning.off("acceptance_sha256", "null", &wrong),
        &[
            "malformed readiness record: pin acceptance_sha256 is null: \
           verification/measurement/acceptance.json is always pinned\n",
        ],
    );
}

#[test]
fn pin_refuses_a_malformed_or_unwritable_record_and_leaves_it_as_it_was() {
    let pinning = pinning();
    let wrong = pinning.zero("gamedays_sha256");
    let text = std::str::from_utf8(&wrong).expect("UTF-8");
    let replaced = |old: &str, new: &str| {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text.replace(old, new).into_bytes()
    };
    let pins_are_not = "malformed readiness record: pins are not";
    pinning.refused(
        &replaced("\"pins\": {", "\"pins\": {\"extra_sha256\": null,"),
        &[pins_are_not],
    );
    pinning.refused(b"[]\n", &[pins_are_not]);
    pinning.refused(
        &replaced("\"pins\": {", "\"pins\": {}, \"pins\": {"),
        &["readiness record repeats an object key"],
    );
    pinning.refused(&wrong[..wrong.len() - 2], &["readiness record is not JSON"]);
    pinning.refused(
        &replaced(
            "\"record\": \"failover-readiness\"",
            "\"record\": \"failover-readiness\", \"\u{e9}\": 1",
        ),
        &["malformed readiness record: the record holds a byte outside ASCII"],
    );
    let mut padded = wrong.clone();
    padded.resize(1 << 20 | 1, b' ');
    pinning.refused(&padded, &["exceeds 1048576 bytes"]);
    fs::write(&pinning.path, &wrong).expect("the record is written");
    set_mode(&pinning.records, 0o500);
    let mut sources = bare(&pinning.root, &pinning.empty);
    let given = pinning.path.to_str().expect("UTF-8");
    if writable(&pinning.records) {
        eprintln!("the refused write: skipped, since this process writes a directory of mode 0500");
    } else {
        let (code, out, err) = ran(&["pin", "--record", given], &mut sources);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        assert!(err.contains("is not written"), "{err}");
        assert_eq!(fs::read(&pinning.path).expect("the record reads"), wrong);
    }
    set_mode(&pinning.records, 0o700);
    fs::remove_file(&pinning.path).expect("the record goes");
    let (code, out, err) = ran(&["pin", "--record", given], &mut sources);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("is unreadable"), "{err}");
}

#[test]
fn pin_replaces_the_record_at_the_path_its_links_and_parent_steps_resolve_to() {
    let pinning = pinning();
    let wrong = pinning.zero("runbooks_sha256");
    let folder = pinning.records.join("folder");
    made(&folder, 0o700);
    let link = folder.join("link.json");
    symlink(&pinning.path, &link).expect("the link is made");
    let line = pinning.line("runbooks_sha256");
    for record in [folder.join("../failover.json"), link.clone()] {
        let done = (0, line.clone(), String::new(), pinning.committed.clone());
        assert_eq!(
            pinning.pin_at(&wrong, &record),
            done,
            "{}",
            record.display()
        );
    }
    let kind = |at: &Path| fs::symlink_metadata(at).expect("status").file_type();
    assert!(kind(&link).is_symlink() && !kind(&pinning.path).is_symlink());
    let mut names: Vec<OsString> = fs::read_dir(&pinning.records)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["failover.json", "folder"].map(OsString::from));
}

/// `Sources` restrict `PATH` to one empty directory. `pin` exits 0 with the pins written or already
/// right, or 2 with the refusal and the record as it was.
#[test]
fn the_script_run_as_a_command_writes_the_pins_with_no_rust_toolchain_and_exits_0_or_2() {
    let pinning = pinning();
    let listed = fs::read_dir(&pinning.empty)
        .expect("the directory lists")
        .count();
    assert_eq!(listed, 0);
    let committed = pinning.committed.clone();
    let line = pinning.line("runbooks_sha256");
    let done = (0, line, String::new(), committed.clone());
    assert_eq!(pinning.pin(&pinning.zero("runbooks_sha256")), done);
    let unchanged = (0, String::new(), String::new(), committed.clone());
    assert_eq!(pinning.pin(&committed), unchanged);
    let unpinned = pinning.off("acceptance_sha256", "null", &committed);
    let refused = refusal(
        "malformed readiness record: pin acceptance_sha256 is null: \
         verification/measurement/acceptance.json is always pinned",
    );
    assert_eq!(
        pinning.pin(&unpinned),
        (2, String::new(), refused, unpinned.clone())
    );
}

const GROWN: &str = "gamedays_sha256";

fn over_limit(pinning: &Pinning) -> String {
    let path = Text::from(pinning.path.to_str().expect("UTF-8")).repr();
    refusal(&format!(
        "readiness record {path} exceeds {RECORD_LIMIT} bytes"
    ))
}

fn at_record(pinning: &Pinning, command: &str) -> Ran {
    let mut sources = bare(&pinning.root, &pinning.empty);
    let given = pinning.path.to_str().expect("UTF-8");
    ran(&[command, "--record", given], &mut sources)
}

fn on_disk(pinning: &Pinning) -> Vec<u8> {
    fs::read(&pinning.path).expect("the record reads")
}

/// A length mismatch reports both lengths. For equal-length records, a byte mismatch reports the
/// first differing offset.
fn same(actual: &[u8], expected: &[u8], what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what}: the lengths");
    let differing = actual
        .iter()
        .zip(expected)
        .position(|(left, right)| left != right);
    assert_eq!(differing, None, "{what}: the first differing offset");
}

/// `pin` applies the length limit when reading the record. When the input is 60 bytes short of
/// [`RECORD_LIMIT`], replacing the empty pin with its digest adds 64 bytes. `pin` writes the
/// record 4 bytes past the limit with exit 0 and the pin's line, and `pin` and `check` then refuse
/// that record for its length and leave its bytes.
#[test]
fn kept_behavior_pin_writes_a_record_past_its_limit_that_pin_and_check_then_refuse() {
    let pinning = pinning();
    let empty = pinning.off(GROWN, "\"\"", &pinning.committed);
    let near = lengthened(empty, RECORD_LIMIT - 60);
    let right = pinning.right(GROWN, &pinning.committed);
    let past = lengthened(right, RECORD_LIMIT + 4);
    fs::write(&pinning.path, &near).expect("the record is written");
    let wrote = (0, pinning.line(GROWN), String::new());
    assert_eq!(at_record(&pinning, "pin"), wrote);
    same(&on_disk(&pinning), &past, "the record the first pin wrote");
    let refused = (2, String::new(), over_limit(&pinning));
    assert_eq!(at_record(&pinning, "pin"), refused);
    assert_eq!(at_record(&pinning, "check"), refused);
    same(&on_disk(&pinning), &past, "the record behind the refusals");
}

/// At exactly [`RECORD_LIMIT`], a second `pin` reads the record the first one wrote and keeps its
/// bytes, its inode and its modification time. `check` accepts the record length, then exits with
/// code 2 for the catalog, which the tree of the pinned files lacks.
#[test]
fn kept_behavior_control_pin_writes_a_record_at_its_limit_that_pin_and_check_then_read() {
    let pinning = pinning();
    let empty = pinning.off(GROWN, "\"\"", &pinning.committed);
    let near = lengthened(empty, RECORD_LIMIT - 64);
    let right = pinning.right(GROWN, &pinning.committed);
    let whole = lengthened(right, RECORD_LIMIT);
    fs::write(&pinning.path, &near).expect("the record is written");
    let wrote = (0, pinning.line(GROWN), String::new());
    assert_eq!(at_record(&pinning, "pin"), wrote);
    same(&on_disk(&pinning), &whole, "the record the first pin wrote");
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 20);
    fs::File::options()
        .write(true)
        .open(&pinning.path)
        .and_then(|file| file.set_modified(old))
        .expect("the modification time is set");
    let stamp = |pinning: &Pinning| {
        let status = fs::metadata(&pinning.path).expect("the record's status reads");
        let modified = status.modified().expect("the modification time reads");
        (status.ino(), modified)
    };
    let before = stamp(&pinning);
    assert_eq!(before.1, old);
    let unchanged = (0, String::new(), String::new());
    assert_eq!(at_record(&pinning, "pin"), unchanged);
    assert_eq!(stamp(&pinning), before);
    same(
        &on_disk(&pinning),
        &whole,
        "the record behind the second pin",
    );
    let catalog = pinning.root.join(OBLIGATIONS);
    let catalog = Text::from(catalog.to_str().expect("UTF-8")).repr();
    let absent = format!("catalog {catalog} is unreadable: No such file or directory");
    let refused = (2, String::new(), refusal(&absent));
    assert_eq!(at_record(&pinning, "check"), refused);
    same(&on_disk(&pinning), &whole, "the record behind the check");
}

/// A record behind a chain of one link more than [`crate::paths::DEPTH`] does not resolve, so `pin`
/// refuses it with the path and the resolver's reason and leaves the record's bytes. Behind the chain
/// one link shorter, `pin` writes the record at the chain's end with an empty standard error and
/// leaves every link. The
/// resolver walks one level a link, so the case runs on a stack of the main thread's size.
#[test]
fn a_record_behind_links_past_the_resolver_s_depth_is_refused() {
    crate::paths::tests::on_main_thread_stack(|| {
        let pinning = pinning();
        let mut previous = pinning.path.clone();
        let mut chain = Vec::new();
        for at in 0..=crate::paths::DEPTH {
            let link = pinning.records.join(format!("l{at}"));
            symlink(&previous, &link).expect("the link is made");
            chain.push(link.clone());
            previous = link;
        }
        let (deepest, shorter) = (&chain[crate::paths::DEPTH], &chain[crate::paths::DEPTH - 1]);
        let wrong = pinning.zero("runbooks_sha256");
        let (code, out, err, after) = pinning.pin_at(&wrong, deepest);
        assert_eq!((code, out.as_str(), after.as_slice()), (2, "", &wrong[..]));
        let shown = deepest.to_str().expect("UTF-8");
        let first = chain[0].to_str().expect("UTF-8");
        let reason = format!(
            "links nest more than {} deep at {first}",
            crate::paths::DEPTH
        );
        let sentence = format!("readiness record '{shown}' does not resolve: {reason}");
        assert_eq!(err, refusal(&sentence));
        let after = pinning.pin_at(&wrong, shorter);
        let line = pinning.line("runbooks_sha256");
        assert_eq!(after, (0, line, String::new(), pinning.committed.clone()));
        let kind = |at: &Path| fs::symlink_metadata(at).expect("status").file_type();
        assert!(chain.iter().all(|link| kind(link).is_symlink()));
        assert!(kind(&pinning.path).is_file());
    });
}

/// `pin` reports `embedded null byte` and leaves the record unchanged where the record path holds a
/// NUL byte; the control path replaces the component `a\0b` with `a`, so `a/../failover.json`
/// resolves.
#[test]
fn a_record_path_with_a_nul_byte_is_refused() {
    let pinning = pinning();
    made(&pinning.records.join("a"), 0o700);
    let wrong = pinning.zero("runbooks_sha256");
    let records = pinning.records.to_str().expect("UTF-8");
    let nul = format!("{records}/a\0b/../failover.json");
    let (code, out, err, after) = pinning.pin_at(&wrong, Path::new(&nul));
    assert_eq!((code, out.as_str(), after.as_slice()), (2, "", &wrong[..]));
    assert!(
        err.starts_with("readiness: refused: readiness record '"),
        "{err}"
    );
    assert!(
        err.ends_with(" does not resolve: embedded null byte\n"),
        "{err}"
    );
    let plain = format!("{records}/a/../failover.json");
    let (code, out, _, after) = pinning.pin_at(&wrong, Path::new(&plain));
    assert_eq!((code, out), (0, pinning.line("runbooks_sha256")));
    assert_eq!(after, pinning.committed);
}

/// A relative record path cannot resolve from a removed working directory, so `pin` refuses it with
/// the resolver's reason.
#[test]
fn a_relative_record_under_a_removed_working_directory_is_refused() {
    let pinning = pinning();
    let gone = pinning.records.join("gone");
    made(&gone, 0o700);
    let mut sources = bare(&pinning.root, &pinning.empty);
    let ran = within(&gone, || {
        fs::remove_dir(&gone).expect("the working directory goes");
        ran(&["pin", "--record", "failover.json"], &mut sources)
    });
    let sentence = "readiness record 'failover.json' does not resolve: No such file or directory";
    assert_eq!(ran, (2, String::new(), refusal(sentence)));
}

const OFF_THE_KEYS: &str = "an owning judge of a game-day package is not a key of the receipt's \
                            owning judges: a package names its owning judge by that key";
const OTHER_PACKAGES: &str = "GAMEDAY_JUDGES and GAMEDAY_CONFIRMS name different packages: a \
                              package has an owning judge exactly where a function confirms its \
                              run record by that judge's rerun";

fn loaded(judges: &[(&str, &str)], confirms: &[&str]) -> Result<(), &'static str> {
    let keys: Vec<&str> = OWNING
        .judges
        .iter()
        .map(|(key, _)| *key)
        .chain(OWNING.scripts)
        .chain([OWNING.tool])
        .collect();
    if !judges.iter().all(|(_, judge)| keys.contains(judge)) {
        return Err(OFF_THE_KEYS);
    }
    let mut packages: Vec<&str> = judges.iter().map(|(package, _)| *package).collect();
    let mut confirmed = confirms.to_vec();
    for list in [&mut packages, &mut confirmed] {
        list.sort_unstable();
        list.dedup();
    }
    if packages == confirmed {
        Ok(())
    } else {
        Err(OTHER_PACKAGES)
    }
}

#[test]
fn an_owning_judge_off_the_receipts_keys_ends_the_import() {
    let confirms: Vec<&str> = CONFIRMS.iter().map(|(package, _)| *package).collect();
    assert_eq!(loaded(&GAMEDAY_JUDGES, &confirms), Ok(()));
    let [(package, _)] = GAMEDAY_JUDGES;
    for (judge, ends) in [
        (gameday_judge::NAME, None),
        (HIT_GATE, None),
        ("hit-gate.py", Some(OFF_THE_KEYS)),
        ("tool.sh", Some(OFF_THE_KEYS)),
    ] {
        assert_eq!(
            loaded(&[(package, judge)], &confirms).err(),
            ends,
            "{judge}"
        );
    }
    assert_eq!(loaded(&GAMEDAY_JUDGES, &[]), Err(OTHER_PACKAGES));
}

/// `UNOWNED` lists the judge modules of the build that are exempt from a key in `OWNING.judges`.
const UNOWNED: [&str; 3] = ["readiness", "scan_barriers", "scan_tag_compare"];

/// Each judge module of the build outside [`UNOWNED`] stands in [`OWNING`] under its tool's name, the
/// module's name with each `_` as `-`, the selector's being `select-tests`; a new judge owes a key in
/// `OWNING.judges` or a place in [`UNOWNED`].
#[test]
fn the_owning_judges_are_the_build_s_judges_but_readiness() {
    let modules: Vec<&str> = OWNING.judges.iter().map(|(_, module)| *module).collect();
    for name in judges::NAMES
        .into_iter()
        .filter(|name| !UNOWNED.contains(name))
    {
        assert!(
            modules.contains(&name),
            "the judge {name} owes a key in OWNING.judges or a place in UNOWNED"
        );
    }
    assert!(modules.iter().all(|module| judges::NAMES.contains(module)));
    assert_eq!(modules.len(), judges::NAMES.len() - UNOWNED.len());
    for (key, module) in OWNING.judges {
        let tool = match module {
            "selector" => "select-tests".to_owned(),
            module => module.replace('_', "-"),
        };
        assert_eq!(key, tool, "{module}");
    }
    assert_eq!(OWNING.judges[0], (ACCEPTANCE, "acceptance"));
    assert_eq!(OWNING.judges[3], (HIT_GATE, "hit_gate"));
    for module in acceptance::LANE_JUDGES {
        assert!(modules.contains(&module), "{module}");
    }
    for script in OWNING.scripts {
        assert!(top().join("scripts").join(script).is_file(), "{script}");
    }
    assert_eq!(
        OWNING.scripts,
        ["hardware-lane.py", "reproduce-test.py", "select-tests.py"]
    );
    assert_eq!(OWNING.tool, gameday_judge::NAME);
}

/// A writer whose every write fails with `EBADF`.
struct Failing;

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A writer that takes every byte and whose flush fails with `EIO`.
struct Unflushed;

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EIO))
    }
}

fn streamed(args: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let scratch = Scratch::new("readiness-streams");
    let mut sources = bare(&scratch.0, &scratch.0);
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    command(&args, &mut sources, out, err)
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let mut err = Vec::new();
    assert_eq!(streamed(&["-h"], &mut Failing, &mut err), 120);
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "readiness: standard output: Bad file descriptor (os error 9)\n"
    );
    let mut err = Vec::new();
    assert_eq!(streamed(&["digest", "-h"], &mut Unflushed, &mut err), 120);
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "readiness: standard output: Input/output error (os error 5)\n"
    );
    let mut out = Vec::new();
    assert_eq!(streamed(&["verdict"], &mut out, &mut Unflushed), 120);
    assert!(out.is_empty());
    assert_eq!(streamed(&["-h"], &mut Vec::new(), &mut Vec::new()), 0);
    for args in [&["verdict"][..], &["judge", "--inputs", "x"]] {
        assert_eq!(
            streamed(args, &mut Vec::new(), &mut Failing),
            120,
            "{args:?}"
        );
        assert_eq!(
            streamed(args, &mut Vec::new(), &mut Vec::new()),
            2,
            "{args:?}"
        );
    }
}

/// The entry resolves the checkout before it parses `-h`, so a top that does not resolve makes even
/// help exit 2.
#[test]
fn a_top_that_does_not_resolve_is_refused_ahead_of_the_parse() {
    let scratch = Scratch::new("readiness-top");
    let help = [OsString::from("-h")];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let absent = scratch.0.join("loop");
    symlink(&absent, &absent).expect("the loop is made");
    assert_eq!(started(&absent, &help, Vec::new(), &mut out, &mut err), 2);
    let err = String::from_utf8(err).expect("UTF-8");
    assert!(out.is_empty());
    assert!(
        err.starts_with("readiness: refused: the checkout '"),
        "{err}"
    );
    assert!(
        err.contains(" does not resolve: ") && err.ends_with('\n'),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        started(&scratch.0, &help, Vec::new(), &mut out, &mut err),
        0
    );
    assert!(err.is_empty());
    assert!(out.starts_with(b"usage: readiness [-h]"));
}

/// `TWIN_SCRIPTS` holds the three owning scripts and the six scripts whose judges are build modules.
const TWIN_SCRIPTS: [&str; 9] = [
    "hardware-lane.py",
    "reproduce-test.py",
    "select-tests.py",
    "acceptance.py",
    "hit-gate.py",
    "measurement-frame.py",
    "recovery-packages.py",
    "sizing-worksheet.py",
    "readiness.py",
];

/// A twin row edits this tracked file after `judging` commits it.
const TOUCHED: &str = "docs/agents/writing.md";

/// The `judge` fixture commits every file of the check's twin, [`TWIN_SCRIPTS`] under `scripts/`
/// and [`TOUCHED`] among them. Its `git` is the stand-in of [`git_stand_in`]. Its Python command
/// recognizes the registry's child by its five arguments and runs `registry` for it.
struct Judging {
    twin: Twin,
    head: String,
    bin: PathBuf,
    sources: Sources,
    _scratch: Scratch,
}

/// `executable` holds if this process may execute the file at `path` by its effective user and
/// groups.
fn executable(path: &Path) -> bool {
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `faccessat` takes its
    // other arguments by value.
    unsafe { libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS) == 0 }
}

/// `git_among` is the first `git` in `directories` that is a regular file this process may
/// execute, made absolute against the test run's working directory.
fn git_among(directories: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let runs =
        |git: &PathBuf| fs::metadata(git).is_ok_and(|status| status.is_file()) && executable(git);
    let git = directories
        .into_iter()
        .map(|directory| directory.join("git"))
        .find(runs)?;
    Some(std::path::absolute(git).expect("the path is made absolute"))
}

fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("the test run has a PATH");
    git_among(std::env::split_paths(&path)).expect("git stands on the PATH")
}

/// `git_among` skips a directory named `git` and returns the executable regular file behind it.
/// Mode 0601 grants execute permission to others only. Where a launch of such a file that this
/// process owns fails with `EACCES`, `git_among` skips the file; where the launch succeeds,
/// `git_among` returns it.
#[test]
fn the_test_run_s_git_is_a_file_this_process_may_execute() {
    let scratch = Scratch::new("readiness-git");
    let [shut, folder, open] = ["shut", "folder", "open"].map(|name| scratch.0.join(name));
    for directory in [&shut, &folder, &open] {
        made(directory, 0o700);
    }
    script(&shut.join("git"), "#!/bin/sh\nexit 0\n");
    set_mode(&shut.join("git"), 0o601);
    made(&folder.join("git"), 0o700);
    script(&open.join("git"), "#!/bin/sh\nexit 0\n");
    let found = |directories: &[&PathBuf]| git_among(directories.iter().map(|at| (*at).clone()));
    assert_eq!(found(&[&folder, &open]), Some(open.join("git")));
    assert_eq!(found(&[&folder]), None);
    let status = fs::metadata(shut.join("git")).expect("the status reads");
    assert!(status.is_file() && status.mode() & 0o111 != 0);
    match std::process::Command::new(shut.join("git")).status() {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            assert_eq!(found(&[&shut, &folder, &open]), Some(open.join("git")));
            assert_eq!(found(&[&shut, &folder]), None);
        }
        Ok(status) if status.success() => {
            assert_eq!(found(&[&shut, &open]), Some(shut.join("git")));
        }
        other => panic!("the launch of a file of mode 0601 that this process owns: {other:?}"),
    }
}

/// The words the `git` stand-in logs for the three probes of the checkout: `rev-parse HEAD`,
/// `status --porcelain --untracked-files=no` and `ls-files -v -z`.
const COMMIT_PROBE: &str = "commit";
const STATUS_PROBE: &str = "status";
const HIDDEN_PROBE: &str = "hidden";

/// `git_stand_in` writes `git` in `bin`. The stand-in appends its arguments as one line to
/// `git.log` and skips the options ahead of the subcommand, `-C` and `-c` with their values. It
/// appends a probe's word to `probes.log` when the subcommand and its arguments exactly match the
/// probe's argument sequence. It appends the word to `attempts.log` for any `status` subcommand,
/// any `rev-parse` with the argument `HEAD` and any `ls-files` with a `-v` or shell-pattern
/// `-[!-]*v*` argument. At the status probe it runs the shell text `at_status`, and then runs the
/// test run's `git` on the arguments.
fn git_stand_in(bin: &Path, at_status: &str) {
    let text = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> {log}
tag=
attempt=
probe() {{
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -C|-c) shift; if [ "$#" -gt 0 ]; then shift; fi ;;
      -*) shift ;;
      *) break ;;
    esac
  done
  case "$1" in
    rev-parse)
      for word in "$@"; do
        if [ "$word" = HEAD ]; then attempt={COMMIT_PROBE}; fi
      done
      if [ "$#" -eq 2 ] && [ "$2" = HEAD ]; then tag={COMMIT_PROBE}; fi ;;
    status)
      attempt={STATUS_PROBE}
      if [ "$#" -eq 3 ] && [ "$2" = --porcelain ] && [ "$3" = --untracked-files=no ]; then
        tag={STATUS_PROBE}
      fi ;;
    ls-files)
      for word in "$@"; do
        case "$word" in -v|-[!-]*v*) attempt={HIDDEN_PROBE} ;; esac
      done
      if [ "$#" -eq 3 ] && [ "$2" = -v ] && [ "$3" = -z ]; then tag={HIDDEN_PROBE}; fi ;;
  esac
}}
probe "$@"
if [ -n "$attempt" ]; then printf '%s\n' "$attempt" >> {attempts}; fi
if [ -n "$tag" ]; then printf '%s\n' "$tag" >> {probes}; fi
if [ "$tag" = {STATUS_PROBE} ]; then
  {at_status}
fi
exec {git} "$@"
"#,
        log = shell_word(bin.join("git.log")),
        attempts = shell_word(bin.join("attempts.log")),
        probes = shell_word(bin.join("probes.log")),
        git = shell_word(real_git()),
    );
    script(&bin.join("git"), &text);
}

fn judging(lane: &str, registry: &str) -> Judging {
    let twin = twin();
    let root = twin.tree.root().to_path_buf();
    for name in TWIN_SCRIPTS {
        let path = root.join("scripts").join(name);
        match name {
            "hardware-lane.py" => fs::write(&path, lane).expect("the lane file is written"),
            _ if path.exists() => {}
            name => written(&path, format!("# {name}\n").as_bytes()),
        }
    }
    written(&root.join(TOUCHED), b"# writing\n");
    written(&root.join("scripts/judge-kani.py"), b"# judge-kani\n");
    let head = commit(&root, "twin");
    let scratch = Scratch::new("readiness-judging");
    let bin = scratch.0.join("bin");
    made(&bin, 0o700);
    git_stand_in(&bin, ":");
    script(
        &bin.join("python3"),
        &format!(
            "#!/bin/sh\nif [ \"$#\" -eq 5 ]; then\n  printf '%s %s %s %s\\n' \"$1\" \"$2\" \"$3\" \"$5\" >> {}\n\
             {registry}\nfi\nexec {} \"$@\"\n",
            shell_word(bin.join("registry.log")),
            shell_word(twin.sources.python())
        ),
    );
    let mut environ = twin.sources.environ().clone();
    let path = get(&environ, "PATH").cloned().unwrap_or_default();
    let mut joined = bin.clone().into_os_string();
    joined.push(":");
    joined.push(path);
    set(&mut environ, "PATH", joined);
    let sources = Sources::new(root.clone(), root, environ)
        .with_cargo(twin.sources.cargo().to_owned())
        .with_python(bin.join("python3").into_os_string());
    Judging {
        twin,
        head,
        bin,
        sources,
        _scratch: scratch,
    }
}

const IDLE_LANE: &str = "# hardware-lane.py\n";
const ADMITS: &str = "cat > /dev/null\n  printf '{}\\n'\n  exit 0";

impl Judging {
    fn root(&self) -> PathBuf {
        self.twin.tree.root().to_path_buf()
    }

    /// `logged` returns the lines of the stand-ins' log `name`, and none for a missing log.
    fn logged(&self, name: &str) -> Vec<String> {
        starts(&self.bin.join(name))
    }

    fn probed(&self, tag: &str) -> bool {
        self.logged("probes.log").iter().any(|line| line == tag)
    }

    fn attempted(&self, tag: &str) -> bool {
        self.logged("attempts.log").iter().any(|line| line == tag)
    }

    /// `unlogged` ignores missing logs and panics on any other removal error.
    fn unlogged(&self) {
        for name in ["git.log", "probes.log", "attempts.log"] {
            match fs::remove_file(self.bin.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("{name}: {error}"),
            }
        }
    }

    fn judge(&mut self, args: &[&str]) -> Ran {
        ran(args, &mut self.sources)
    }

    fn fresh(&mut self) {
        let sources = Sources::new(self.root(), self.root(), self.sources.environ().clone())
            .with_cargo(self.sources.cargo().to_owned())
            .with_python(self.sources.python().to_owned());
        self.sources = sources;
    }

    fn shown(&self, text: &str, base: &Path) -> String {
        let root = self.root();
        text.replace(base.to_str().expect("UTF-8"), "<scratch>")
            .replace(root.to_str().expect("UTF-8"), "<root>")
            .replace(&self.head, "<head>")
    }

    /// `touched(true)` edits the working copy of [`TOUCHED`]; `touched(false)` restores its
    /// committed bytes.
    fn touched(&self, edited: bool) {
        let path = self.root().join(TOUCHED);
        let bytes: &[u8] = if edited {
            b"# writing\nedited\n"
        } else {
            b"# writing\n"
        };
        fs::write(path, bytes).expect("the tracked file is written");
    }
}

/// The twin rows the recorder ran with [`TOUCHED`] edited.
const EDITED: [&str; 2] = [
    "judge of a tracked file edited behind the commit",
    "judge of another revision and an edited tracked file",
];

/// `TWIN_DIFFERS` holds the entry's own exit and standard error for each twin row on which it
/// differs from the script.
const TWIN_DIFFERS: [(&str, u8, &str); 6] = [
    (
        "judge of an absent inputs file",
        2,
        "readiness: refused: inputs file '<scratch>/inputs.json' is unreadable: No such file or \
         directory\n",
    ),
    (
        "judge of an inputs file that is no JSON",
        2,
        "readiness: refused: inputs file is not JSON: expected a value at byte 13\n",
    ),
    (
        "judge to an owning script",
        2,
        "readiness: refused: --output '<root>/scripts/acceptance.py' names an existing entry: the \
         judge creates its receipt and replaces no file\n",
    ),
    (
        "judge to a link loop",
        2,
        "readiness: refused: --output '<scratch>/loop.json' does not resolve: symlink loop from \
         <scratch>/loop.json\n",
    ),
    (
        "judge to a regular file behind a slash",
        2,
        "readiness: refused: --output '<scratch>/receipt.json/' names an existing entry: the judge \
         creates its receipt and replaces no file\n",
    ),
    (
        "judge to a dangling link behind a slash",
        2,
        "readiness: refused: --output '<scratch>/receipt.json/' names an existing entry: the judge \
         creates its receipt and replaces no file\n",
    ),
];

fn headed(op: &Value, head: &str) -> Value {
    let parts = items(op)
        .iter()
        .map(|part| match part {
            Value::String(_) => {
                Value::String(Text::from(word(part).replace("<head>", head).as_str()))
            }
            other => other.clone(),
        })
        .collect();
    Value::Array(parts)
}

/// `summary` holds the members of a receipt text that a twin row records: the sorted keys, `ready`
/// and `recommended_verdict`. It also holds the text to the sorted layout of its own parse at an
/// indent of one and a line feed.
fn summary(text: &str) -> Value {
    let receipt = json::parse(text).expect("the receipt is JSON");
    assert_eq!(rendered(&receipt).expect("the receipt has a layout"), text);
    let members = object_of(&receipt);
    let mut keys: Vec<Value> = members
        .iter()
        .map(|(key, _)| Value::String(key.clone()))
        .collect();
    let written = keys.clone();
    keys.sort_by(|left, right| word(left).cmp(word(right)));
    assert_eq!(written, keys, "the receipt's text holds its keys sorted");
    let mut shown = Object::new();
    shown.insert("keys", Value::Array(keys));
    shown.insert("ready", member(members, "ready").clone());
    let verdict = member(members, "recommended_verdict").clone();
    shown.insert("recommended_verdict", verdict);
    Value::Object(shown)
}

/// `laid_run` lays `row` in a scratch directory of its own with the twin's record at
/// `failover.json` and runs the entry on the row's arguments over the judge twin, in that directory,
/// with [`TOUCHED`] edited for a row of [`EDITED`]. It returns the directory, the entry's exit and
/// streams, and the entries the run changed.
fn laid_run(judging: &mut Judging, row: &Object) -> (Laid, Ran, Value) {
    let name = word(member(row, "name"));
    let ops: Vec<Value> = items(member(row, "lay"))
        .iter()
        .map(|op| headed(op, &judging.head))
        .collect();
    let laid = Laid::new(name, &ops);
    written(&laid.base.join("failover.json"), &judging.twin.record);
    let root = judging.root();
    let args: Vec<String> = args_of(row, &laid.base)
        .iter()
        .map(|arg| arg.replace("<root>", root.to_str().expect("UTF-8")))
        .collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let edited = EDITED.contains(&name);
    if edited {
        judging.touched(true);
    }
    let before = listing(&laid.base);
    let ran = within(&laid.base, || judging.judge(&args));
    if edited {
        judging.touched(false);
    }
    let after = listing(&laid.base);
    (laid, ran, changed(&before, &after))
}

/// `twin_row` uses [`laid_run`] to check the exit code, the last line of standard output and
/// standard error against `row`, and the changed entries and the receipt's summary where the row
/// records them. For a row named in [`TWIN_DIFFERS`] it expects that entry's exit code and standard
/// error with an empty standard output.
fn twin_row(judging: &mut Judging, row: &Object) {
    let name = word(member(row, "name"));
    let (laid, (code, out, err), entries) = laid_run(judging, row);
    let verdict = out.trim_end_matches('\n').rsplit('\n').next().unwrap_or("");
    let script = (
        u8::try_from(count(member(row, "exit"))).expect("an exit fits u8"),
        word(member(row, "verdict")).to_owned(),
        word(member(row, "stderr")).to_owned(),
    );
    let differs = TWIN_DIFFERS
        .iter()
        .find(|(differing, ..)| *differing == name);
    let expected = match differs {
        Some((_, exit, own)) => {
            let own = (*exit, String::new(), (*own).to_owned());
            assert_ne!(own, script, "{name}: a row of TWIN_DIFFERS differs");
            own
        }
        None => script,
    };
    let shown = judging.shown(&err, &laid.base);
    assert_eq!((code, verdict.to_owned(), shown), expected, "{name}");
    if expected.1.is_empty() {
        assert_eq!(out, "", "{name}");
    }
    let kinds = |changed: &Value| {
        object_of(changed)
            .iter()
            .map(|(path, entry)| {
                let kind = match entry {
                    Value::Array(entry) => word(&entry[0]).to_owned(),
                    _ => "gone".to_owned(),
                };
                (path.to_string(), kind)
            })
            .collect::<Vec<_>>()
    };
    let recorded = match differs {
        Some(_) => Vec::new(),
        None => kinds(member(row, "changed")),
    };
    assert_eq!(kinds(&entries), recorded, "{name}");
    let receipt = match (differs, member(row, "receipt")) {
        (Some(_), _) | (None, Value::Null) => return,
        (None, receipt) => receipt,
    };
    let text = if out.is_empty() {
        fs::read_to_string(laid.base.join("receipt.json")).expect("the receipt reads")
    } else {
        out
    };
    assert_eq!(&summary(&text), receipt, "{name}");
}

#[test]
fn each_twin_row_gives_the_script_s_exit_streams_and_receipt() {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let mut held = 0;
    for row in rows().iter().map(object_of) {
        if row.get("twin").is_some() {
            twin_row(&mut judging, row);
            held += 1;
        }
    }
    assert_eq!(held, 23);
    for (name, ..) in TWIN_DIFFERS {
        assert!(row(name).get("twin").is_some(), "{name}");
    }
}

/// An existing-entry refusal appends `EXISTING` after `--output <path>`. The refusals from both
/// the literal and the folded path checks use the same suffix.
const EXISTING: &str =
    " names an existing entry: the judge creates its receipt and replaces no file";

fn existing(output: &str) -> String {
    refusal(&format!("--output {}{EXISTING}", Text::from(output).repr()))
}

const PROFILE: &str = "fis-read-latency";

/// `Case` holds a scratch directory for one case's inputs and output.
struct Case {
    scratch: Scratch,
}

impl Case {
    fn new() -> Self {
        Self {
            scratch: Scratch::new("readiness-judge"),
        }
    }

    fn path(&self, name: &str) -> String {
        self.scratch
            .0
            .join(name)
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }

    fn file(&self, name: &str, value: &Value) -> String {
        let path = self.path(name);
        written(Path::new(&path), json::line(value).as_bytes());
        path
    }

    /// `inputs` writes the inputs file of `revision`, with `PROFILE`'s episode receipt and a lane
    /// receipt bound to it under `fis` where `fis` is true.
    fn inputs(&self, revision: &str, fis: bool) -> String {
        let mut inputs = Object::new();
        inputs.insert("revision", Value::String(Text::from(revision)));
        if fis {
            let parsed = |text: &str| json::parse(text).expect("the fixture is JSON");
            let episode = self.file(
                "episode.json",
                &parsed(&format!(
                    r#"{{"envelope": {{"version": 1, "section": "fis"}}, "fis": {{"profile": "{PROFILE}", "episode": "E1", "status": "completed", "verdict": "HELD"}}}}"#
                )),
            );
            let mut hardware = Object::new();
            for (key, value) in [
                ("episode", "E1"),
                ("profile", "fis-read"),
                ("role", "owner"),
            ] {
                hardware.insert(key, Value::String(Text::from(value)));
            }
            let mut lane = Object::new();
            lane.insert("envelope", hardware_lane::ENVELOPE.clone());
            lane.insert("hardware", Value::Object(hardware));
            let lane = self.file("lane.json", &Value::Object(lane));
            let mut files = Object::new();
            files.insert("episode", Value::String(Text::from(episode)));
            files.insert("lane", Value::String(Text::from(lane)));
            let mut fis = Object::new();
            fis.insert(PROFILE, Value::Object(files));
            inputs.insert("fis", Value::Object(fis));
        }
        self.file("inputs.json", &Value::Object(inputs))
    }

    /// `read` maps the path of the episode receipt and of the lane receipt that `inputs` wrote,
    /// in that order, to the SHA-256 of the file's bytes.
    fn read(&self) -> Value {
        let mut read = Object::new();
        for name in ["episode.json", "lane.json"] {
            let path = self.path(name);
            let bytes = fs::read(&path).expect("the evidence file reads");
            read.insert(path.as_str(), text_value(&hexdigest(&bytes)));
        }
        Value::Object(read)
    }
}

fn receipt(text: &str) -> Object {
    object_of(&json::parse(text).expect("the receipt is JSON")).clone()
}

fn fis_evidence(lane: &str, registry: &str) -> (Value, Vec<String>) {
    let mut judging = judging(lane, registry);
    let evidence = fis_judged(&mut judging);
    (evidence, judging.logged("registry.log"))
}

/// `fis_judged` runs `judge` over the fault-injection inputs on `judging` and returns the
/// evidence of [`PROFILE`], the one profile of the receipt's `fis`. It requires exit 1 and an
/// empty standard error, and compares the `read` member of a refusal with [`Case::read`].
fn fis_judged(judging: &mut Judging) -> Value {
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), true);
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs]);
    assert_eq!((code, err.as_str()), (1, ""), "{out}");
    let receipt = receipt(&out);
    let fis = object_of(member(object_of(member(&receipt, "evidence")), "fis"));
    let profiles: Vec<String> = fis.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(profiles, [PROFILE]);
    let profile = member(fis, PROFILE);
    if object_of(profile).get("refused").is_some() {
        assert_eq!(member(object_of(profile), "read"), &case.read());
    }
    profile.clone()
}

/// `refused_by` checks that `evidence` records a refusal of the registry's check of `kind` with the
/// library's sentence and `sentence`, whole where `exact` is true and as its start otherwise, and
/// that its keys are `read` and `refused`.
fn refused_by(evidence: &Value, kind: &str, sentence: &str, exact: bool) {
    let evidence = object_of(evidence);
    let refused = word(member(evidence, "refused"));
    let lead = match kind {
        "Refusal" => "refused: Refusal: the hardware lane refuses its manifest: ".to_owned(),
        _ => "refused: Fault: the hardware lane's check of its registry failed: ".to_owned(),
    };
    let whole = format!("{lead}{sentence}");
    if exact {
        assert_eq!(refused, whole);
    } else {
        assert!(refused.starts_with(&whole), "{refused}");
    }
    let keys: Vec<String> = evidence.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["read", "refused"], "{refused}");
}

/// The registry's child runs once for the profile, on the lane file under the root, and its reply
/// or end decides the profile's evidence: an admission lets the profile's judgment give the two
/// files' digests, and every other end leaves the refusal of its kind.
#[test]
fn each_reply_and_end_of_the_registry_s_child_reaches_the_receipt() {
    let (admitted, log) = fis_evidence(IDLE_LANE, ADMITS);
    assert_eq!(log.len(), 1);
    assert!(log[0].starts_with("-I -B -c "), "{log:?}");
    assert!(
        log[0].ends_with("/tree/scripts/hardware-lane.py"),
        "{log:?}"
    );
    let admitted = object_of(&admitted);
    let keys: Vec<String> = admitted.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["episode_sha256", "lane_sha256"]);
    let replied = |line: &str| format!("cat > /dev/null\n  printf '%s\\n' '{line}'\n  exit 0");
    let ends = [
        (
            replied(r#"{"refused": "the rows differ"}"#),
            "Refusal",
            "the rows differ",
        ),
        (
            replied(r#"{"fault": "KeyError: k"}"#),
            "Fault",
            "the registry's check raised KeyError: k",
        ),
        (
            "cat > /dev/null\n  printf '{}\\n'\n  echo first >&2\n  echo boom >&2\n  exit 4"
                .to_owned(),
            "Fault",
            "the registry's child exited 4: boom",
        ),
        (
            "cat > /dev/null\n  kill -KILL $$".to_owned(),
            "Fault",
            "the registry's child exited -9: ",
        ),
        (
            replied("nonsense"),
            "Fault",
            "the registry's child replied 'nonsense\\n'",
        ),
        (
            replied(r#"{"refused": "a", "fault": "b"}"#),
            "Fault",
            r#"the registry's child replied '{"refused": "a", "fault": "b"}\n'"#,
        ),
    ];
    for (body, kind, sentence) in ends {
        let (evidence, log) = fis_evidence(IDLE_LANE, &body);
        assert_eq!(log.len(), 1, "{sentence}");
        refused_by(&evidence, kind, sentence, true);
    }
}

const INTERPRETER: &str = "exec /usr/bin/python3 \"$@\"";

fn interpreter() {
    assert!(
        Path::new("/usr/bin/python3").is_file(),
        "the named cases run /usr/bin/python3, which this host lacks"
    );
}

fn lane_file(body: &str) -> String {
    format!("class Stop(Exception):\n    pass\n\n\ndef registry_rows(profiles):\n    {body}\n")
}

#[test]
fn the_registry_s_program_reads_the_lane_s_admission_stop_and_faults() {
    interpreter();
    let case = Case::new();
    let kept = case.scratch.0.join("profiles.json");
    let admits = format!(
        "if not isinstance(profiles, dict) or 'fis-read' not in profiles:\n        \
         raise Stop('no profiles object holds fis-read')\n    \
         import json\n    \
         with open({}, 'x') as kept:\n        json.dump(profiles, kept)\n    \
         rows = {{case['id']: {{'class': 'hardware-privileged'}}\n            \
         for role in profiles['fis-read']['roles'].values() for case in role['cases']}}\n    \
         if not rows:\n        raise Stop('the profile fis-read names no case')\n    \
         return rows",
        Text::from(utf8(&kept)).repr()
    );
    let mut judging = judging(&lane_file(&admits), INTERPRETER);
    let evidence = fis_judged(&mut judging);
    assert_eq!(judging.logged("registry.log").len(), 1);
    admitted(&evidence);
    let read = |path: &Path| {
        let text = fs::read_to_string(path).expect("the document reads");
        json::parse(&text).expect("the document is JSON")
    };
    let manifest = read(&judging.root().join(MANIFEST));
    let profiles = member(object_of(&manifest), "profiles");
    assert!(crate::python::equal(&read(&kept), profiles));
    let missing = format!(
        "class Missing(KeyError):\n    def __str__(self):\n        return 'no row k'\n\n\n{}",
        lane_file("raise Missing('k')")
    );
    let unloaded = "import sys\n\n\ndef hook(kind, error, trace):\n    \
                    sys.stderr.write('the lane does not load\\n')\n\n\n\
                    sys.excepthook = hook\nraise LookupError('unloaded')\n";
    let named = [
        (
            lane_file("raise Stop('the rows differ')"),
            "Refusal",
            "the rows differ",
        ),
        (
            lane_file(
                "if isinstance(profiles, dict):\n        \
                 raise Stop('the profiles are an object')\n    return {}",
            ),
            "Refusal",
            "the profiles are an object",
        ),
        (
            missing,
            "Fault",
            "the registry's check raised Missing: no row k",
        ),
        (
            unloaded.to_owned(),
            "Fault",
            "the registry's child exited 1: the lane does not load",
        ),
    ];
    for (lane, kind, sentence) in named {
        let (evidence, log) = fis_evidence(&lane, INTERPRETER);
        assert_eq!(log.len(), 1, "{sentence}");
        refused_by(&evidence, kind, sentence, true);
    }
}

fn utf8(path: &Path) -> &str {
    path.to_str().expect("a scratch path is UTF-8")
}

/// `erring` is a body of the Python stand-in that runs [`INTERPRETER`] for the registry's child
/// with the child's standard error appended to the file `kept`.
fn erring(kept: &Path) -> String {
    format!("{INTERPRETER} 2>> {}", shell_word(kept))
}

fn admitted(evidence: &Value) {
    let keys: Vec<String> = object_of(evidence)
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    assert_eq!(keys, ["episode_sha256", "lane_sha256"]);
}

/// The row marked `lane` holds the script's outcome over a lane file that prints one line in its
/// registry check: the script's standard output holds that line ahead of the receipt. The entry
/// over a twin whose lane file prints the line gives the row's exit, standard error, changed
/// entries, receipt summary and evidence, whose two digests are those of the laid files. The
/// entry's standard output holds the receipt alone, and the line stands on the child's standard
/// error.
#[test]
fn a_lane_file_that_prints_in_its_registry_check_is_admitted_as_the_script_admits_it() {
    interpreter();
    let mut marked = rows()
        .iter()
        .map(object_of)
        .filter(|row| row.get("lane").is_some());
    let (Some(row), None) = (marked.next(), marked.next()) else {
        panic!("the document holds one row marked lane");
    };
    let argv: Vec<&str> = items(member(row, "argv")).iter().map(word).collect();
    let judge = [
        "judge",
        "--record",
        "<scratch>/failover.json",
        "--inputs",
        "<scratch>/inputs.json",
    ];
    assert_eq!(argv, judge);
    let lay: Vec<(&str, &str)> = items(member(row, "lay"))
        .iter()
        .map(|op| match items(op) {
            [kind, at, Value::String(_)] => (word(kind), word(at)),
            other => panic!("an op holds a kind, a path and a text: {other:?}"),
        })
        .collect();
    let files = [
        ("file", "episode.json"),
        ("file", "lane.json"),
        ("file", "inputs.json"),
    ];
    assert_eq!(lay, files);
    let printed = word(member(row, "lane"));
    let case = Case::new();
    let said = case.scratch.0.join("registry.err");
    let prints = format!("print({})\n    return {{}}", Text::from(printed).repr());
    let mut judging = judging(&lane_file(&prints), &erring(&said));
    let (laid, (code, out, err), entries) = laid_run(&mut judging, row);
    assert_eq!(usize::from(code), count(member(row, "exit")));
    assert_eq!(judging.shown(&err, &laid.base), word(member(row, "stderr")));
    assert_eq!(entries, *member(row, "changed"));
    assert_eq!(word(member(row, "stdout")), format!("{printed}\n<receipt>"));
    assert_eq!(&summary(&out), member(row, "receipt"));
    let receipt = receipt(&out);
    let evidence = member(&receipt, "evidence");
    assert_eq!(evidence, member(row, "evidence"));
    let fis = object_of(member(object_of(evidence), "fis"));
    let profile = object_of(member(fis, PROFILE));
    for (key, file) in [
        ("episode_sha256", "episode.json"),
        ("lane_sha256", "lane.json"),
    ] {
        let bytes = fs::read(laid.base.join(file)).expect("the laid file reads");
        assert_eq!(word(member(profile, key)), hexdigest(&bytes), "{key}");
    }
    assert_eq!(profile.len(), 2);
    assert_eq!(judging.logged("registry.log").len(), 1);
    let said = fs::read_to_string(said).expect("the child's standard error reads");
    assert_eq!(said, format!("{printed}\n"));
}

/// Python text of `duplicate()`, which searches descriptors 3 through 255 and returns the number
/// of the sole pipe that closes on exec, raising `Stop` for another count. In the registry's
/// child that pipe is the program's duplicate of its standard output.
const DUPLICATE: &str = "import os, stat\n\n\ndef duplicate():\n    found = []\n    \
    for number in range(3, 256):\n        try:\n            \
    if stat.S_ISFIFO(os.fstat(number).st_mode) and not os.get_inheritable(number):\n                \
    found.append(number)\n        except OSError:\n            pass\n    \
    if len(found) != 1:\n        \
    raise Stop('%d pipes above descriptor 2 close on exec' % len(found))\n    \
    return found[0]\n\n\n";

fn kept(path: &Path) -> String {
    fs::read_to_string(path).expect("the kept file reads")
}

/// A lane file that writes through Python's standard output stream leaves the reply one line. A
/// lane that prints and returns is admitted with its line on the child's standard error, and a
/// lane that prints and raises `Stop` is refused with the exception's message. A lane that prints
/// a lone surrogate is a fault of `UnicodeEncodeError`, since the stream has the error handler of
/// the interpreter's standard output. A lane that writes through `sys.stdout` and
/// `sys.__stdout__` at its load and then raises `LookupError` is a fault of a child that exited
/// 1, and the one line the refusal quotes holds the raised message.
#[test]
fn a_lane_file_s_text_on_python_s_standard_output_leaves_the_reply_and_the_quoted_line_whole() {
    interpreter();
    let prints = "print('registry rows checked')\n    return {}";
    let (printed, log) = fis_evidence(&lane_file(prints), INTERPRETER);
    assert_eq!(log.len(), 1);
    admitted(&printed);
    let case = Case::new();
    let said = case.scratch.0.join("stopped");
    let stops = "print('registry rows checked')\n    raise Stop('the rows differ')";
    let (stopped, log) = fis_evidence(&lane_file(stops), &erring(&said));
    assert_eq!(log.len(), 1);
    refused_by(&stopped, "Refusal", "the rows differ", true);
    assert_eq!(kept(&said), "registry rows checked\n");
    let unencodable = "print('\\ud800')\n    return {}";
    let (unencoded, log) = fis_evidence(&lane_file(unencodable), INTERPRETER);
    assert_eq!(log.len(), 1);
    let raised = "the registry's check raised UnicodeEncodeError: ";
    refused_by(&unencoded, "Fault", raised, false);
    let unloads = "import sys\nprint('loading')\nsys.__stdout__.write('held back')\n\
                   raise LookupError('the lane does not load')\n";
    let (unloaded, log) = fis_evidence(unloads, INTERPRETER);
    assert_eq!(log.len(), 1);
    let exited = "the registry's child exited 1: ";
    refused_by(&unloaded, "Fault", exited, false);
    let refused = word(member(object_of(&unloaded), "refused"));
    let (_, quoted) = refused
        .split_once(exited)
        .expect("the refusal quotes a line");
    assert!(quoted.contains("the lane does not load"), "{refused}");
    assert!(!quoted.contains(['\n', '\r']), "{refused}");
    assert!(!quoted.contains("held back"), "{refused}");
}

/// Descriptor 1 initially routes lane output to the child's standard error. A program the lane
/// starts inherits descriptor 1 with the reply's descriptor closed. After `os.dup2(file, 1)` in
/// the lane, the file receives the printed line and standard error stays empty. Each lane is
/// admitted, as is one that closes descriptor 2 and writes to standard output.
#[test]
fn a_lane_file_s_writes_to_descriptor_1_reach_the_child_s_standard_error_and_no_reply() {
    interpreter();
    let case = Case::new();
    let ran = |name: &str, lane: &str| {
        let said = case.scratch.0.join(name);
        let (evidence, log) = fis_evidence(lane, &erring(&said));
        assert_eq!(log.len(), 1, "{name}");
        admitted(&evidence);
        kept(&said)
    };
    let writes = "os.write(1, b'written in the check\\n')\n    return {}";
    let loads = "import os\nos.write(1, b'written at the load\\n')\n\n\n";
    let said = ran("written", &format!("{loads}{}", lane_file(writes)));
    assert_eq!(said, "written at the load\nwritten in the check\n");
    let starts = "script = \"echo 'written by a started program' || exit 3\\n\" \\\n        \
                  \"( echo '{}' >&%d ) 2>/dev/null && exit 4\\nexit 0\\n\" % duplicate()\n    \
                  code = subprocess.run(['/bin/sh', '-c', script], close_fds=False, timeout=30).returncode\n    \
                  if code != 0:\n        raise Stop('the started program exited %d' % code)\n    \
                  return {}";
    let started = format!("import subprocess\n{DUPLICATE}{}", lane_file(starts));
    assert_eq!(ran("started", &started), "written by a started program\n");
    let captured = case.scratch.0.join("captured.txt");
    let captures = format!(
        "saved = os.dup(1)\n    \
         file = os.open({}, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)\n    \
         os.dup2(file, 1)\n    print('captured by the lane', flush=True)\n    \
         os.dup2(saved, 1)\n    os.close(saved)\n    os.close(file)\n    return {{}}",
        Text::from(utf8(&captured)).repr()
    );
    let said = ran(
        "captured",
        &format!("import os\n\n\n{}", lane_file(&captures)),
    );
    assert_eq!(said, "");
    assert_eq!(kept(&captured), "captured by the lane\n");
    let closes = "os.close(2)\n    sys.stdout.write('short')\n    return {}";
    let closing = format!("import os, sys\n\n\n{}", lane_file(closes));
    let (closed, log) = fis_evidence(&closing, INTERPRETER);
    assert_eq!(log.len(), 1);
    admitted(&closed);
}

/// A lane file that closes the program's duplicate, or puts a file of its own, open for reading
/// and writing, at the duplicate's number, is a fault of a child that exited 1, and the lane's
/// file keeps its bytes. The reply's
/// descriptor closes in a process the lane forks, so the entry returns the admission while that
/// process, with descriptors 0 to 2 closed, waits for its release.
#[test]
fn a_lane_file_that_closes_or_replaces_the_duplicate_is_a_fault_and_a_forked_process_holds_none() {
    interpreter();
    let exited = "the registry's child exited 1: ";
    let closes = format!(
        "import os\n\n\n{}",
        lane_file("os.closerange(3, 256)\n    return {}")
    );
    let (closed, log) = fis_evidence(&closes, INTERPRETER);
    assert_eq!(log.len(), 1);
    refused_by(&closed, "Fault", exited, false);
    let case = Case::new();
    let own = case.scratch.0.join("own.txt");
    written(&own, b"known");
    let replaces = format!(
        "os.dup2(os.open({}, os.O_RDWR), duplicate())\n    return {{}}",
        Text::from(utf8(&own)).repr()
    );
    let (replaced, log) =
        fis_evidence(&format!("{DUPLICATE}{}", lane_file(&replaces)), INTERPRETER);
    assert_eq!(log.len(), 1);
    refused_by(&replaced, "Fault", exited, false);
    let refused = word(member(object_of(&replaced), "refused"));
    assert!(
        refused.contains("the reply's descriptor names another file"),
        "{refused}"
    );
    assert_eq!(kept(&own), "known");
    let (release, done) = (case.scratch.0.join("release"), case.scratch.0.join("done"));
    let forks = format!(
        "release, done = {}, {}\n    \
         if os.fork() == 0:\n        os.closerange(0, 3)\n        \
         end = time.monotonic() + 30\n        \
         while not os.path.exists(release) and time.monotonic() < end:\n            \
         time.sleep(0.02)\n        \
         with open(done, 'x') as said:\n            \
         said.write('released' if os.path.exists(release) else 'expired')\n        \
         os._exit(0)\n    return {{}}",
        Text::from(utf8(&release)).repr(),
        Text::from(utf8(&done)).repr()
    );
    let forking = format!("import os, time\n\n\n{}", lane_file(&forks));
    let (forked, log) = fis_evidence(&forking, INTERPRETER);
    assert!(
        !done.exists(),
        "the forked process ended ahead of the entry"
    );
    assert_eq!(log.len(), 1);
    admitted(&forked);
    written(&release, b"");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while fs::read_to_string(&done).map_or(true, |said| said.is_empty()) {
        assert!(
            std::time::Instant::now() < end,
            "the forked process ends once released"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(kept(&done), "released");
}

/// A registry child that appends to the lane file changes that owning judge's digest between the
/// map's two reads, and one that removes it makes the second read fail; in either case the judge
/// exits 2 without writing a receipt. When the child leaves the file unchanged, the judge writes
/// the receipt and exits 1.
#[test]
fn an_owning_script_changed_or_removed_while_the_judge_runs_is_refused() {
    let ends = [
        (ADMITS.to_owned(), None),
        (
            format!("printf '# changed\\n' >> \"$5\"\n  {ADMITS}"),
            Some("owning judges ['hardware-lane.py'] changed while the judge ran".to_owned()),
        ),
        (
            format!("rm \"$5\"\n  {ADMITS}"),
            Some(
                "hardware-lane.py PosixPath('<root>/scripts/hardware-lane.py') is unreadable: No \
                 such file or directory"
                    .to_owned(),
            ),
        ),
    ];
    for (body, refused) in ends {
        let mut judging = judging(IDLE_LANE, &body);
        let case = Case::new();
        let inputs = case.inputs(&judging.head.clone(), true);
        let output = case.path("receipt.json");
        let ran = judging.judge(&["judge", "--inputs", &inputs, "--output", &output]);
        assert_eq!(judging.logged("registry.log").len(), 1, "{refused:?}");
        let shown = judging.shown(&ran.2, &case.scratch.0);
        match refused {
            None => {
                assert_eq!((ran.0, ran.1.as_str(), shown.as_str()), (1, "", ""));
                assert!(Path::new(&output).is_file());
            }
            Some(sentence) => {
                assert_eq!(
                    (ran.0, ran.1, shown),
                    (2, String::new(), refusal(&sentence))
                );
                assert!(!Path::new(&output).exists());
            }
        }
    }
}

#[test]
fn the_registry_s_child_takes_the_manifest_s_profiles_on_its_standard_input() {
    let kept = "cat > \"$(dirname \"$0\")/registry.stdin\"\n  printf '{}\\n'\n  exit 0";
    let mut judging = judging(IDLE_LANE, kept);
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), true);
    let (code, _, err) = judging.judge(&["judge", "--inputs", &inputs]);
    assert_eq!((code, err.as_str()), (1, ""));
    let manifest = fs::read_to_string(judging.root().join(MANIFEST)).expect("the manifest reads");
    let manifest = json::parse(&manifest).expect("the manifest is JSON");
    let profiles = json::text(member(object_of(&manifest), "profiles"));
    let given = fs::read_to_string(judging.bin.join("registry.stdin")).expect("the input reads");
    assert_eq!(given, profiles);
}

/// `limited` runs `judge` on a judge twin whose `Sources` hold `limit`, the limit of the
/// context's children and of the registry's child, which sleeps for 120 seconds. Git's probes of
/// the checkout run with no limit. The receipt holds the refusal of a child that passed `shown`
/// seconds, a sentence `registry_rows` gives for a started child alone, and the judgment takes
/// `limit` or longer. `registry.log` may contain zero or one entry, depending on whether the
/// shell logs before the timeout.
fn limited(limit: std::time::Duration, shown: &str) {
    let mut judging = judging(IDLE_LANE, "exec /usr/bin/sleep 120");
    let unset = Sources::new(PathBuf::new(), PathBuf::new(), Vec::new());
    judging.sources = std::mem::replace(&mut judging.sources, unset).with_limit(limit);
    let begun = std::time::Instant::now();
    let evidence = fis_judged(&mut judging);
    let elapsed = begun.elapsed();
    assert!(elapsed >= limit, "{shown}: judged in {elapsed:?}");
    assert!(judging.logged("registry.log").len() <= 1, "{shown}");
    let sentence = format!("the registry's child passed its limit of {shown} seconds");
    refused_by(&evidence, "Fault", &sentence, true);
}

#[test]
fn the_registry_s_child_past_the_sources_limit_reaches_the_receipt() {
    std::thread::scope(|scope| {
        let arms = [(10_000, "10"), (12_500, "12.5")].map(|(milliseconds, shown)| {
            let limit = std::time::Duration::from_millis(milliseconds);
            scope.spawn(move || limited(limit, shown))
        });
        for arm in arms {
            arm.join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        }
    });
}

/// The `git` stand-in moves the Python command away at the checkout's `status`, after the context
/// and ahead of the judgment, so the registry's child does not start; the control keeps it.
#[test]
fn a_registry_child_that_does_not_start_reaches_the_receipt() {
    for moved in [false, true] {
        let mut judging = judging(IDLE_LANE, ADMITS);
        if moved {
            let python = judging.bin.join("python3");
            let mut gone = python.clone().into_os_string();
            gone.push(".gone");
            let moves = format!("mv {} {}", shell_word(&python), shell_word(&gone));
            git_stand_in(&judging.bin, &moves);
        }
        let evidence = fis_judged(&mut judging);
        assert!(judging.probed(STATUS_PROBE), "{moved}");
        if moved {
            let sentence =
                "the registry's child does not start: No such file or directory (os error 2)";
            refused_by(&evidence, "Fault", sentence, true);
            assert!(judging.logged("registry.log").is_empty());
        } else {
            admitted(&evidence);
            assert_eq!(judging.logged("registry.log").len(), 1);
        }
    }
}

/// `edited_twin` runs `judge` with fault-injection inputs of `revision` on a judge twin whose
/// `scripts/judge-kani.py` is edited where `edited` is true. It returns the run, whether
/// `receipt.json` exists, the `Judging` twin and the `Case`, in that order.
fn edited_twin(revision: Option<&str>, edited: bool) -> (Ran, bool, Judging, Case) {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let kani = judging.root().join("scripts/judge-kani.py");
    if edited {
        fs::write(&kani, b"# judge-kani, edited\n").expect("the checker is edited");
    }
    let case = Case::new();
    let head = judging.head.clone();
    let inputs = case.inputs(revision.unwrap_or(&head), true);
    let output = case.path("receipt.json");
    let ran = judging.judge(&["judge", "--inputs", &inputs, "--output", &output]);
    let written = Path::new(&output).exists();
    (ran, written, judging, case)
}

#[test]
fn judge_refuses_a_checkout_with_a_tracked_file_that_differs_from_its_commit() {
    let ((code, out, err), written, mut judging, case) = edited_twin(None, true);
    let sentence = format!(
        "tracked files of this checkout differ from commit {} or are hidden from git's \
         comparison: ['scripts/judge-kani.py']: judge reads the revision's own bytes",
        judging.head
    );
    assert_eq!(
        (code, out, err, written),
        (2, String::new(), refusal(&sentence), false)
    );
    assert!(judging.logged("registry.log").is_empty());
    assert!(judging.probed(STATUS_PROBE));
    assert!(judging.probed(HIDDEN_PROBE));
    judging.unlogged();
    judging.fresh();
    let (code, out, err) = judging.judge(&["check"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.ends_with("\nNOT READY\n"), "{out}");
    assert!(!judging.logged("git.log").is_empty());
    assert!(!judging.attempted(STATUS_PROBE));
    assert!(!judging.attempted(HIDDEN_PROBE));
    drop(case);
    let ((code, out, err), written, judging, _case) = edited_twin(None, false);
    assert_eq!(
        (code, out.as_str(), err.as_str(), written),
        (1, "", "", true)
    );
    assert_eq!(judging.logged("registry.log").len(), 1);
}

/// `judge` reads the checkout's commit with `git -C <scripts> rev-parse HEAD`; the frame's
/// `rev-parse --verify` calls of `check` carry other arguments.
#[test]
fn judge_refuses_a_checkout_at_another_commit_than_the_inputs_revision() {
    let other = "d".repeat(40);
    let ((code, out, err), written, mut judging, _case) = edited_twin(Some(&other), false);
    let sentence = format!(
        "the inputs name revision {other} and this checkout is at {}: judge runs in a checkout of \
         the revision it judges",
        judging.head
    );
    assert_eq!(
        (code, out, err, written),
        (2, String::new(), refusal(&sentence), false)
    );
    assert!(judging.logged("registry.log").is_empty());
    let scripts = judging.root().join("scripts");
    let commit = format!("-C {} rev-parse HEAD", scripts.to_str().expect("UTF-8"));
    assert!(judging.probed(COMMIT_PROBE));
    assert!(judging.logged("git.log").contains(&commit));
    assert!(!judging.attempted(STATUS_PROBE));
    assert!(!judging.attempted(HIDDEN_PROBE));
    judging.unlogged();
    judging.fresh();
    let (code, _, err) = judging.judge(&["check"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(!judging.logged("git.log").is_empty());
    assert!(!judging.attempted(COMMIT_PROBE));
    let ((code, ..), _, judging, _case) = edited_twin(None, false);
    assert_eq!(code, 1);
    assert_eq!(judging.logged("registry.log").len(), 1);
    assert!(judging.probed(COMMIT_PROBE));
    assert!(judging.probed(STATUS_PROBE));
    assert!(judging.probed(HIDDEN_PROBE));
}

#[test]
fn judge_exits_1_with_no_evidence_and_writes_its_receipt() {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), false);
    let output = case.path("receipt.json");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &output]);
    assert_eq!((code, out.as_str(), err.as_str()), (1, "", ""));
    let text = fs::read_to_string(&output).expect("the receipt reads");
    let members = receipt(&text);
    assert_eq!(
        rendered(&Value::Object(members.clone())).expect("a layout"),
        text
    );
    assert_eq!(member(&members, "ready"), &Value::Bool(false));
    assert_eq!(word(member(&members, "recommended_verdict")), "NOT READY");
    let digest = |path: &Path| hexdigest(&fs::read(path).expect("the file reads"));
    assert_eq!(
        word(member(&members, "inputs_sha256")),
        digest(Path::new(&inputs))
    );
    let record = judging.root().join(RECORD);
    assert_eq!(word(member(&members, "record_sha256")), digest(&record));
    let before = fs::read(&inputs).expect("the inputs read");
    let (code, _, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &inputs]);
    assert_eq!(code, 2);
    assert!(err.contains("names evidence this run read"), "{err}");
    assert_eq!(fs::read(&inputs).expect("the inputs read"), before);
    let first = fs::read(&output).expect("the receipt reads");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &output]);
    assert_eq!((code, out, err), (2, String::new(), existing(&output)));
    assert_eq!(fs::read(&output).expect("the receipt reads"), first);
    let pinned = judging.root().join(pinned_path("fis_profiles_sha256"));
    let kept = fs::read(&pinned).expect("the pinned file reads");
    let given = pinned.to_str().expect("UTF-8");
    let (code, _, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", given]);
    assert_eq!(code, 2);
    assert!(err.contains("names evidence this run read"), "{err}");
    assert_eq!(fs::read(&pinned).expect("the pinned file reads"), kept);
    let looped = case.path("loop.json");
    symlink(&looped, &looped).expect("the loop is made");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &looped]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with("readiness: refused: "), "{err}");
    let off = case.file(
        "off.json",
        &json::parse(r#"{"revision": "x"}"#).expect("JSON"),
    );
    let probes = [COMMIT_PROBE, STATUS_PROBE, HIDDEN_PROBE];
    for tag in probes {
        assert!(judging.probed(tag), "{tag}");
    }
    judging.unlogged();
    let (code, _, err) = judging.judge(&["judge", "--inputs", &off]);
    assert_eq!(code, 2);
    assert!(err.contains("malformed inputs file"), "{err}");
    for tag in probes {
        assert!(!judging.attempted(tag), "{tag}");
    }
    let plain = case.path("plain");
    written(Path::new(&plain), b"kept\n");
    let stepped = format!("{plain}/../new.json");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &stepped]);
    let sentence = format!("--output '{stepped}' holds a `..` step; name the path without one");
    assert_eq!((code, out, err), (2, String::new(), refusal(&sentence)));
    let below = format!("{plain}/new.json");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &below]);
    let sentence =
        format!("--output '{below}' is not written: the entry's status: Not a directory");
    assert_eq!((code, out, err), (2, String::new(), refusal(&sentence)));
    assert_eq!(fs::read(&plain).expect("the file reads"), b"kept\n");
    assert!(!Path::new(&case.path("new.json")).exists());
}

/// `judge` refuses a `..` step in `--output` before looking up the path.
#[test]
fn an_output_with_a_step_up_to_an_existing_file_is_refused_for_the_step() {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), false);
    let kept = case.path("receipt.json");
    written(Path::new(&kept), b"kept\n");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(case.path("sub"))
        .expect("the directory is made");
    let stepped = format!("{}/../receipt.json/", case.path("sub"));
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &stepped]);
    let sentence = format!("--output '{stepped}' holds a `..` step; name the path without one");
    assert_eq!((code, out, err), (2, String::new(), refusal(&sentence)));
    let plain = format!("{kept}/");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs, "--output", &plain]);
    assert_eq!((code, out, err), (2, String::new(), existing(&plain)));
    assert_eq!(fs::read(&kept).expect("the file reads"), b"kept\n");
}

/// The writer refuses a free name below a link with the link's name, whether the link leads to a
/// file, directory, or missing target. Through a link to its directory, `judge` reports an
/// existing entry for a regular file whose name appears alone or ends the path before a trailing
/// `/` or `/.`, and for a dangling link with a trailing `/`. Each refusal preserves directory
/// entries and file contents. The same free name below the directory itself takes the receipt.
#[test]
fn an_output_below_a_link_is_refused_by_the_writer_with_the_link_s_name() {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), false);
    let (file, folder, absent) = (case.path("file"), case.path("folder"), case.path("absent"));
    written(Path::new(&file), b"kept\n");
    made(Path::new(&folder), 0o700);
    written(Path::new(&format!("{folder}/held.json")), b"kept\n");
    symlink(&absent, format!("{folder}/gone")).expect("the link is made");
    symlink(&file, format!("{folder}/linked")).expect("the link is made");
    let mut refused = |output: &str, expected: String| {
        let before = listing(&case.scratch.0);
        let ran = judging.judge(&["judge", "--inputs", &inputs, "--output", output]);
        assert_eq!(ran, (2, String::new(), expected), "{output}");
        assert_eq!(listing(&case.scratch.0), before, "{output}");
    };
    for (name, target) in [
        ("to-file", &file),
        ("to-folder", &folder),
        ("dangling", &absent),
    ] {
        let link = case.path(name);
        symlink(target, &link).expect("the link is made");
        let output = format!("{link}/new.json");
        let sentence = format!(
            "--output {} lies in {}, a symbolic link",
            Text::from(output.as_str()).repr(),
            Text::from(link.as_str()).repr()
        );
        refused(&output, refusal(&sentence));
    }
    let through = case.path("to-folder");
    let endings = [
        "held.json",
        "held.json/",
        "held.json/.",
        "gone/",
        "gone/.",
        "linked/",
        "linked/.",
    ];
    for ending in endings {
        let output = format!("{through}/{ending}");
        refused(&output, existing(&output));
    }
    let new = format!("{folder}/new.json");
    let ran = judging.judge(&["judge", "--inputs", &inputs, "--output", &new]);
    assert_eq!(ran, (1, String::new(), String::new()));
    assert!(Path::new(&new).is_file());
}

/// `judge` accepts an inputs file one byte longer than [`RECORD_LIMIT`] and gives the digest of
/// those bytes as the receipt's `inputs_sha256`. `judge` refuses the same file as `--record`
/// because its length exceeds [`RECORD_LIMIT`].
#[test]
fn judge_reads_an_inputs_file_longer_than_the_record_s_limit() {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let inputs = case.inputs(&judging.head.clone(), false);
    let bytes = lengthened(
        fs::read(&inputs).expect("the inputs read"),
        RECORD_LIMIT + 1,
    );
    fs::write(&inputs, &bytes).expect("the inputs are written");
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs]);
    assert_eq!((code, err.as_str()), (1, ""));
    let receipt = receipt(&out);
    assert_eq!(word(member(&receipt, "inputs_sha256")), hexdigest(&bytes));
    let ran = judging.judge(&["judge", "--record", &inputs, "--inputs", &inputs]);
    let sentence = format!(
        "readiness record {} exceeds {RECORD_LIMIT} bytes",
        Text::from(inputs.as_str()).repr()
    );
    assert_eq!(ran, (2, String::new(), refusal(&sentence)));
}

/// The exit is the receipt's `ready` by Python's truth, and a receipt without `ready` is a fault.
#[test]
fn the_exit_of_a_receipt_follows_its_ready() {
    let exit = |ready: Option<Value>| {
        let mut receipt = Object::new();
        if let Some(ready) = ready {
            receipt.insert("ready", ready);
        }
        ready_exit(&Value::Object(receipt))
    };
    assert_eq!(exit(Some(Value::Bool(true))), Ok(0));
    assert_eq!(exit(Some(Value::Bool(false))), Ok(1));
    assert_eq!(exit(Some(Value::String(Text::from("yes")))), Ok(0));
    assert_eq!(exit(Some(Value::String(Text::new()))), Ok(1));
    let absent = exit(None).expect_err("a receipt without ready faults");
    assert_eq!(absent.kind(), hit_gate::Kind::Fault);
    assert_eq!(
        absent.sentence().to_string(),
        "the receipt holds no member 'ready'"
    );
}

#[test]
fn a_receipt_holding_a_number_that_is_no_finite_value_is_refused() {
    let with = |number: f64| {
        let mut receipt = Object::new();
        receipt.insert("ready", Value::Bool(false));
        receipt.insert("date", Value::Float(number));
        rendered(&Value::Object(receipt))
    };
    assert_eq!(
        with(1.5).expect("a finite number"),
        "{\n \"date\": 1.5,\n \"ready\": false\n}\n"
    );
    for (number, shown) in [
        (f64::NAN, "nan"),
        (f64::INFINITY, "inf"),
        (f64::NEG_INFINITY, "-inf"),
    ] {
        let refused = with(number).expect_err("a number that is no finite value");
        assert_eq!(
            refused.sentence().to_string(),
            format!("Out of range float values are not JSON compliant: {shown}")
        );
    }
}

fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// The receipt's `judge_sha256` is the build's digest of `readiness`, and its
/// `owning_judges_sha256` holds each key of [`OWNING`]: a module with the build's digest, a file with
/// the SHA-256 of its bytes under the twin's `scripts`, and the game-day tool's key at null.
#[test]
fn the_receipt_names_the_judge_and_its_owning_judges() {
    let (receipt, judging, _case) = judged_with(|_, _| vec![("date", text_value("2026-11-21"))]);
    let readiness = judges::digest("readiness").expect("a judge");
    assert_eq!(word(member(&receipt, "judge_sha256")), readiness);
    let mut owning = Object::new();
    for (key, module) in OWNING.judges {
        owning.insert(key, text_value(judges::digest(module).expect("a judge")));
    }
    for key in OWNING.scripts {
        let bytes = fs::read(judging.root().join("scripts").join(key)).expect("the file reads");
        owning.insert(key, text_value(&hexdigest(&bytes)));
    }
    owning.insert(OWNING.tool, Value::Null);
    let held = object_of(member(&receipt, "owning_judges_sha256"));
    assert_eq!(held.len(), 13);
    assert!(held.get("verify-receipts.py").is_none());
    for (key, digest) in owning.iter() {
        assert_eq!(member(held, &key.to_string()), digest, "{key}");
    }
    let record = json::parse(std::str::from_utf8(&judging.twin.record).expect("UTF-8"));
    let record = record.expect("the record is JSON");
    let pins = member(object_of(&record), "pins");
    assert!(crate::python::equal(member(&receipt, "pins"), pins));
    let envelope = json::parse(r#"{"version": 1, "section": "readiness"}"#).expect("JSON");
    assert!(crate::python::equal(
        member(&receipt, "envelope"),
        &envelope
    ));
    assert_eq!(word(member(&receipt, "revision")), judging.head);
    assert_eq!(word(member(&receipt, "date")), "2026-11-21");
}

/// `judged_with` runs `judge` on a judge twin over the inputs `build` gives for the twin's head and
/// a case directory, and returns the receipt with the twin and the case.
fn judged_with(
    build: impl FnOnce(&str, &Case) -> Vec<(&'static str, Value)>,
) -> (Object, Judging, Case) {
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let mut inputs = Object::new();
    inputs.insert("revision", text_value(&judging.head));
    for (key, value) in build(&judging.head, &case) {
        inputs.insert(key, value);
    }
    let inputs = case.file("inputs.json", &Value::Object(inputs));
    let (code, out, err) = judging.judge(&["judge", "--inputs", &inputs]);
    assert_eq!((code, err.as_str()), (1, ""));
    (receipt(&out), judging, case)
}

/// The acceptance judges read every digest from the owning map under its judge keys.
#[test]
fn the_owning_map_s_hit_gate_digest_is_the_acceptance_judges_digest() {
    let mut owning = Object::new();
    for (key, digest) in [
        ("recovery-packages", "1"),
        ("measurement-frame", "2"),
        (HIT_GATE, "3"),
        ("sizing-worksheet", "4"),
    ] {
        owning.insert(key, text_value(&digest.repeat(64)));
    }
    let given = digests(&owning);
    let shown = [given.packages, given.frame, given.hit_gate, given.worksheet];
    assert_eq!(
        shown.map(|digest| digest.to_string()),
        ["1", "2", "3", "4"].map(|digest| digest.repeat(64))
    );
    let scratch = Scratch::new("readiness-owning");
    for key in OWNING.scripts {
        written(&scratch.0.join("scripts").join(key), key.as_bytes());
    }
    let built = owning_map(&scratch.0).expect("the owning map reads");
    let hit_gate = judges::digest("hit_gate").expect("a judge");
    assert_eq!(digests(&built).hit_gate, hit_gate);
}

/// `owning_map` follows a link at a file key and digests its target's bytes.
#[test]
fn an_owning_file_key_behind_a_link_is_read_through_it() {
    let scratch = Scratch::new("readiness-owning");
    for key in OWNING.scripts {
        written(&scratch.0.join("scripts").join(key), key.as_bytes());
    }
    let plain = owning_map(&scratch.0).expect("the owning map reads");
    let linked = scratch.0.join("scripts/reproduce-test.py");
    fs::remove_file(&linked).expect("the file goes");
    let target = scratch.0.join("target.py");
    written(&target, b"reproduce-test.py");
    symlink(&target, &linked).expect("the link is made");
    let through = owning_map(&scratch.0).expect("the owning map reads");
    assert!(crate::python::equal(
        &Value::Object(through.clone()),
        &Value::Object(plain)
    ));
    let link_text = hexdigest(target.to_str().expect("UTF-8").as_bytes());
    assert_ne!(
        member(&through, "reproduce-test.py"),
        &text_value(&link_text)
    );
}

#[test]
fn a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built() {
    let lanes = |head: &str, case: &Case, at: usize, lanes: Value| {
        let mut inputs = Object::new();
        inputs.insert("revision", text_value(head));
        inputs.insert("lanes", lanes);
        case.file(&format!("acc-{at}.json"), &Value::Object(inputs))
    };
    let lane = |evidence: &str| {
        let mut lane = Object::new();
        lane.insert("job", text_value("workspace"));
        lane.insert("module", Value::Null);
        lane.insert("evidence", text_value(evidence));
        Value::Array(vec![Value::Object(lane)])
    };
    for at in 0..3 {
        let mut given = String::new();
        let mut looped = String::new();
        let (receipt, _judging, _case) = judged_with(|head, case| {
            looped = case.path("loop");
            symlink(&looped, &looped).expect("the loop is made");
            let directory = case.path("lane");
            made(Path::new(&directory), 0o700);
            let value = match at {
                0 => Value::Integer(5_u64.into()),
                1 => lane(&looped),
                _ => lane(&directory),
            };
            given = lanes(head, case, at, value);
            vec![("acceptance", text_value(&given))]
        });
        let evidence = object_of(member(&receipt, "evidence"));
        let refused = object_of(member(evidence, "acceptance"));
        let looping = format!(
            "refused: Refusal: lane evidence '{looped}' does not resolve: symlink loop from {looped}"
        );
        assert_eq!(word(member(&receipt, "recommended_verdict")), "NOT READY");
        let items = object_of(member(&receipt, "items"));
        let grade = member(object_of(member(items, "host-loss-safety")), "grade");
        assert_eq!(word(grade), "UNVERIFIED");
        if at == 2 {
            let held = refused.get("refused").map(word);
            assert_ne!(held, Some(looping.as_str()), "{refused:?}");
            let shown = object_of(member(refused, "evidence"));
            let lanes = object_of(member(shown, "lanes"));
            let directory = Path::new(&given).with_file_name("lane");
            let directory = directory.to_str().expect("UTF-8");
            let unread = format!(
                "refused: Refusal: lane receipt of '{directory}' \
                 PosixPath('{directory}/receipt.json') is unreadable: No such file or directory"
            );
            assert_eq!(word(member(lanes, r#"["workspace", null]"#)), unread);
            continue;
        }
        let sentence = word(member(refused, "refused"));
        assert!(sentence.starts_with("refused: Refusal: "), "{sentence}");
        assert_eq!(sentence == looping, at == 1, "{sentence}");
        let digest = hexdigest(&fs::read(&given).expect("the inputs read"));
        let mut read = Object::new();
        read.insert(given.as_str(), text_value(&digest));
        assert_eq!(member(refused, "read"), &Value::Object(read));
    }
}

#[test]
fn the_real_acceptance_and_hit_gate_judges_grade_a_bare_input() {
    let (mut acceptance, mut hit) = (String::new(), String::new());
    let (receipt, _judging, _case) = judged_with(|head, case| {
        let mut bare = Object::new();
        bare.insert("revision", text_value(head));
        acceptance = case.file("acc.json", &Value::Object(bare));
        let campaign = json::parse(&format!(
            r#"{{"campaign": "hit-gate-x", "main": "{}", "candidate": "{head}", "runs": []}}"#,
            "a".repeat(40)
        ))
        .expect("JSON");
        hit = case.file("hit.json", &campaign);
        vec![
            ("acceptance", text_value(&acceptance)),
            ("hit_gate", text_value(&hit)),
        ]
    });
    let evidence = object_of(member(&receipt, "evidence"));
    let items = object_of(member(&receipt, "items"));
    let item = |name: &str| object_of(member(items, name));
    let grade = |name: &str| word(member(item(name), "grade")).to_owned();
    assert_eq!(grade("host-loss-safety"), "MISSING");
    assert_eq!(grade("hit-latency"), "UNVERIFIED");
    let digest = |path: &str| hexdigest(&fs::read(path).expect("the file reads"));
    let hex = |text: &str| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let accepted = object_of(member(evidence, "acceptance"));
    assert_eq!(word(member(accepted, "inputs_sha256")), digest(&acceptance));
    assert_eq!(member(accepted, "accepted"), &Value::Bool(false));
    assert!(
        hex(word(member(accepted, "receipt_sha256"))),
        "{accepted:?}"
    );
    let gate = object_of(member(evidence, "hit_gate"));
    assert_eq!(word(member(gate, "campaign_sha256")), digest(&hit));
    assert!(hex(word(member(gate, "receipt_sha256"))), "{gate:?}");
    let safety = item("host-loss-safety");
    assert_eq!(
        word(member(safety, "reason")),
        "the acceptance cell reads unrun"
    );
    let identity = object_of(member(safety, "identity"));
    assert_eq!(identity.len(), 3);
    for key in ["accepted", "inputs_sha256", "receipt_sha256"] {
        assert_eq!(member(identity, key), member(accepted, key), "{key}");
    }
    let latency = item("hit-latency");
    let reason = word(member(latency, "reason"));
    assert!(
        reason.starts_with("the hit gate reads inconclusive: the campaign id is not hit-gate-"),
        "{reason}"
    );
    assert_eq!(member(latency, "identity"), &Value::Object(gate.clone()));
    assert_eq!(gate.len(), 2);
}

#[test]
fn a_record_whose_value_finds_no_room_is_refused_with_an_empty_sentence() {
    let scratch = Scratch::new("readiness-unfit");
    let mut sources = bare(&scratch.0, &scratch.0);
    let path = scratch.0.join("failover.json");
    let record = format!("{{\"pad\": [{}]}}", vec!["0"; 500_000].join(","));
    assert!(u64::try_from(record.len()).expect("a length") < RECORD_LIMIT);
    written(&path, record.as_bytes());
    let args = ["check", "--record", path.to_str().expect("UTF-8")];
    let limit = 2 * usize::try_from(RECORD_LIMIT).expect("the limit fits");
    let small = scratch.0.join("small.json");
    written(&small, b"{\"pad\": [0]}");
    let unpadded = ["check", "--record", small.to_str().expect("UTF-8")];
    let fitting = ran_within(limit, &unpadded, &mut sources);
    let refused = ran_within(limit, &args, &mut sources);
    assert_eq!(refused, (2, String::new(), refusal("")));
    let (code, out, err) = ran(&args, &mut sources);
    assert_eq!(
        fitting,
        (code, out.clone(), err.clone()),
        "a record of one item under the limit"
    );
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with(&refusal("").replace('\n', "")), "{err}");
    assert!(err.contains("is unreadable: "), "{err}");
}

/// `admits` panics where a case under `limit` could not reach its writer: the fixture reads the
/// committed catalog in place, a read of the catalog's length and one byte, and a write of the
/// fixture's copy of the catalog or of a file of `longest` bytes past the soft file size limit
/// would end the test process by SIGXFSZ.
fn admits(limit: usize, longest: usize) {
    let catalog = fs::metadata(top().join(OBLIGATIONS))
        .expect("the committed catalog stands")
        .len();
    assert!(
        usize::try_from(catalog).is_ok_and(|catalog| catalog < limit),
        "the committed catalog holds {catalog} bytes, which no longer fit under the limit of \
         {limit} bytes: raise the limit and the texts of the case together"
    );
    let longest = longest.max(usize::try_from(catalog).expect("the catalog's length fits"));
    if let Err(error) = crate::fixtures::fits(longest) {
        panic!("a file of {longest} bytes needs a higher soft file size limit: {error}");
    }
}

/// The report writes each `é` (U+00E9) as the six-byte escape `\u00e9`, so a waiver's reason of
/// 400,000 of them gives a report longer than the limit from a record under it, where the same
/// 800,000 bytes in ASCII give a report that fits.
#[test]
fn a_report_whose_text_finds_no_room_is_refused_with_an_empty_sentence() {
    const WAIVED: &str = "no shard recovers in this scenario, so it has no retained set to keep";
    let limit = crate::hit_gate::test_support::UNFIT_LIMIT;
    admits(
        limit,
        usize::try_from(RECORD_LIMIT).expect("the limit fits"),
    );
    let mut twin = twin();
    let scratch = Scratch::new("readiness-report-unfit");
    let record = String::from_utf8(twin.record.clone()).expect("the twin's record is UTF-8");
    assert_eq!(record.matches(WAIVED).count(), 1, "one waiver's reason");
    let (plain, wide) = ("e".repeat(800_000), "\u{e9}".repeat(400_000));
    let at = |name: &str, reason: &str| {
        let text = record.replace(WAIVED, reason);
        assert!(u64::try_from(text.len()).expect("a length") < RECORD_LIMIT);
        let path = scratch.0.join(name);
        written(&path, text.as_bytes());
        path.to_str().expect("UTF-8").to_owned()
    };
    let paths = [
        at("small.json", WAIVED),
        at("plain.json", &plain),
        at("wide.json", &wide),
    ];
    let [small, plain_path, wide_path] = paths.each_ref().map(|path| ["check", "--record", path]);
    let fitting = ran_within(limit, &small, &mut twin.sources);
    let narrow = ran_within(limit, &plain_path, &mut twin.sources);
    let refused = ran_within(limit, &wide_path, &mut twin.sources);
    let whole = ran(&wide_path, &mut twin.sources);
    assert_eq!(fitting, (0, library(&mut twin), String::new()));
    assert_eq!((narrow.0, narrow.2.as_str()), (0, ""));
    assert!(narrow.1.contains(&plain), "the report holds the reason");
    assert!(narrow.1.len() < limit, "{} bytes", narrow.1.len());
    assert_eq!(refused, (2, String::new(), refusal("")));
    assert_eq!((whole.0, whole.2.as_str()), (0, ""));
    assert!(whole.1.len() > limit, "{} bytes", whole.1.len());
    assert!(whole.1.ends_with("\nNOT READY\n"));
}

/// The receipt names the acceptance inputs' path in each item that reads it and writes each `é`
/// (U+00E9) as the six-byte escape `\u00e9`, so a path of 45,000 of them gives a receipt longer
/// than the limit from an inputs file under it, where the same 90,000 bytes in ASCII give a
/// receipt that fits. A refused `judge` leaves the output directory unchanged, and a file at
/// `--output` keeps its bytes.
#[test]
fn a_receipt_whose_text_finds_no_room_is_refused_and_no_receipt_is_written_or_replaced() {
    let limit = crate::hit_gate::test_support::UNFIT_LIMIT;
    let longest = 2 * limit;
    admits(limit, longest);
    let mut judging = judging(IDLE_LANE, ADMITS);
    let case = Case::new();
    let head = judging.head.clone();
    let named = |name: &str, acceptance: &str| {
        let path = case.path(name);
        let text = format!(r#"{{"revision": "{head}", "acceptance": "{acceptance}"}}"#);
        written(Path::new(&path), text.as_bytes());
        path
    };
    let small = case.inputs(&head, false);
    let plain = named("plain.json", &"e".repeat(90_000));
    let wide = named("wide.json", &"\u{e9}".repeat(45_000));
    let mut judge = |limit: usize, inputs: &str, output: &str| {
        let output = case.path(output);
        let args = ["judge", "--inputs", inputs, "--output", &output];
        let ran = ran_within(limit, &args, &mut judging.sources);
        (ran, fs::read(&output).ok())
    };
    let fitting = judge(limit, &small, "small-receipt.json");
    let lifted = judge(usize::MAX, &small, "lifted-receipt.json");
    let narrow = judge(limit, &plain, "plain-receipt.json");
    let before = listing(&case.scratch.0);
    let refused = judge(limit, &wide, "wide-receipt.json");
    let unwritten = listing(&case.scratch.0);
    written(Path::new(&case.path("stale.json")), STALE);
    let stale = listing(&case.scratch.0);
    let kept = judge(limit, &wide, "stale.json");
    let unreplaced = listing(&case.scratch.0);
    let existing_entry = judge(usize::MAX, &wide, "stale.json");
    let whole = judge(usize::MAX, &wide, "wide-receipt.json");
    let done = (1, String::new(), String::new());
    let refusing = (2, String::new(), refusal(""));
    assert_eq!(fitting.0, done, "the inputs without the path");
    assert!(fitting.1.is_some(), "the receipt is written");
    assert_eq!(
        fitting, lifted,
        "the limit changes no byte of a receipt that fits"
    );
    assert_eq!(narrow.0, done, "the path in ASCII");
    let narrow_receipt = narrow.1.expect("the receipt is written");
    assert!(
        narrow_receipt.len() < limit,
        "{} bytes",
        narrow_receipt.len()
    );
    assert_eq!(refused, (refusing.clone(), None));
    assert_eq!(
        unwritten, before,
        "the refused run leaves the directory as it was"
    );
    assert_eq!(kept, (refusing, Some(STALE.to_vec())));
    assert_eq!(
        unreplaced, stale,
        "the refused run leaves the file as it was"
    );
    let (code, out, err) = existing_entry.0;
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.ends_with(&format!("{EXISTING}\n")), "{err}");
    assert_eq!(whole.0, done, "the limit lifted");
    let text = String::from_utf8(whole.1.expect("the receipt is written")).expect("UTF-8");
    assert!(
        text.len() > limit && text.len() <= longest,
        "{} bytes",
        text.len()
    );
    let members = Value::Object(receipt(&text));
    let unfit = crate::heap::limited(limit, || {
        rendered(&members).map_err(|fault| fault.is_unfit())
    });
    assert_eq!(unfit, Err(true));
    assert_eq!(rendered(&members).expect("a layout"), text);
}

/// `rendered` names the first NaN or infinity in the order of the sorted layout, the float the
/// strict writer refuses, whatever the document order of the members is. The float's fault takes
/// precedence over a reservation failure.
#[test]
fn a_receipt_of_several_numbers_that_are_no_finite_values_names_the_first_by_key() {
    for (text, shown) in [
        (r#"{"b": NaN, "a": Infinity}"#, "inf"),
        (r#"{"b": [1.5, -Infinity, NaN], "c": NaN}"#, "-inf"),
        (
            r#"{"z": {"b": Infinity, "a": 1}, "y": {"d": 2, "c": [[NaN]]}}"#,
            "nan",
        ),
        (
            r#"[{"b": 1, "a": []}, {"b": -Infinity, "a": {"k": Infinity}}]"#,
            "inf",
        ),
        (r#"{"a": {"b": 1.5}, "c": [NaN]}"#, "nan"),
    ] {
        let receipt = json::parse(text).expect("the receipt parses");
        let strict = json::indented_by(&receipt, 1).expect_err("a number that is no finite value");
        assert_eq!(crate::python::repr_float(strict.value()), shown, "{text}");
        let refused = rendered(&receipt).expect_err("a number that is no finite value");
        assert!(!refused.is_unfit(), "{text}");
        assert_eq!(refused.kind(), hit_gate::Kind::Fault, "{text}");
        assert_eq!(
            refused.sentence().to_string(),
            format!("Out of range float values are not JSON compliant: {shown}"),
            "{text}"
        );
    }
    let limit = 1 << 20;
    let mut long = Object::new();
    long.insert("a", text_value(&"\u{e9}".repeat(200_000)));
    let fitting = Value::Object(long.clone());
    long.insert("z", Value::Float(f64::NAN));
    let both = Value::Object(long);
    let sentence = |receipt: &Value| {
        rendered(receipt)
            .map(|text| text.len())
            .map_err(|fault| (fault.is_unfit(), fault.sentence().to_string()))
    };
    let unfit = crate::heap::limited(limit, || sentence(&fitting));
    let float = crate::heap::limited(limit, || sentence(&both));
    assert_eq!(unfit, Err((true, String::new())));
    let named = "Out of range float values are not JSON compliant: nan";
    assert_eq!(float, Err((false, named.to_owned())));
    assert!(sentence(&fitting).is_ok_and(|length| length > limit));
}
