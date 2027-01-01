//! Each case builds one `write_recorded.json` row's tree in its own scratch directory, sets each
//! directory, file and FIFO mode, and calls `write_receipt` in a thread that uses the row's umask and
//! working directory in a private file system context. The case compares the full refusal sentence,
//! fault sentence, or written mode against the row's expected value, and the tree after the call against
//! the row's tree, with `{dir}` standing for the scratch directory.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{
    DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink,
};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{sibling, staged, write_at_mode, write_receipt};
use crate::fixtures::fits;
use crate::hit_gate::Refusal;
use crate::hit_gate::run_support::as_object as object;
use crate::hit_gate::test_support::plain;
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::{Scratch, names_in};
use crate::plants::umask;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("write_recorded.json")).expect("the recorded file is JSON")
});

fn row(name: &str) -> &'static Object {
    crate::hit_gate::test_support::replay_support::used("write", name);
    let rows = object(&RECORDED).get("rows").expect("the file holds rows");
    object(
        object(rows)
            .get(name)
            .unwrap_or_else(|| panic!("the row {name} is recorded")),
    )
}

fn member<'r>(row: &'r Object, key: &str) -> &'r Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds {key}"))
}

fn text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        Value::Null => None,
        other => panic!("a string or null, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn number(value: &Value) -> Option<u32> {
    match value {
        Value::Integer(number) => Some(number.to_string().parse().expect("a 32-bit number")),
        Value::Null => None,
        other => panic!("an integer or null, not {other:?}"),
    }
}

/// `placed` replaces each `{dir}` in `recorded`'s bytes with `top`'s path bytes.
fn placed(recorded: &Text, top: &Path) -> Text {
    recorded.replace(&Text::from("{dir}"), &Text::from_os(top.as_os_str()))
}

fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is made");
    fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the directory takes its mode");
}

fn file(path: &Path, text: &[u8], mode: u32) {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    made.write_all(text).expect("the file is written");
    made.set_permissions(Permissions::from_mode(mode))
        .expect("the file takes its mode");
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `name` is a NUL-terminated path that lives across the call, which reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "the FIFO is made: {}", io::Error::last_os_error());
    fs::set_permissions(path, Permissions::from_mode(0o600)).expect("the FIFO takes its mode");
}

/// `build` processes `steps` in array order. Each step creates, below `top`, a directory, a file with
/// its text and mode, a symbolic link with its target, or a FIFO. Only a link's target has `{dir}`
/// replaced, as in the recorder.
fn build(top: &Path, steps: &Value) {
    for step in array(steps) {
        let step = array(step);
        let field = |index: usize| text(&step[index]).expect("a text");
        let path = top.join(field(1).to_os().expect("the name encodes"));
        match (field(0).to_string().as_str(), step.len()) {
            ("dir", 2) => directory(&path),
            ("file", 3 | 4) => {
                let mode = step
                    .get(3)
                    .map_or(0o600, |mode| number(mode).expect("a mode"));
                let written = field(2).to_str().expect("the text is UTF-8");
                file(&path, written.as_bytes(), mode);
            }
            ("link", 3) => {
                let target = placed(field(2), top).to_os().expect("the target encodes");
                symlink(target, &path).expect("the link is made");
            }
            ("fifo", 2) => fifo(&path),
            (other, length) => panic!("a step of kind {other} with {length} fields"),
        }
    }
}

/// `Entry` holds a scratch-relative path, the entry kind, and a file's text or a link's target.
type Entry = (Text, &'static str, Option<Text>);

/// `tree` returns sorted entries below `top`, recording symlinks by target and descending only into
/// directories.
fn tree(top: &Path) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(below) = pending.pop() {
        for entry in fs::read_dir(top.join(&below)).expect("the directory lists") {
            let name = below.join(entry.expect("the entry lists").file_name());
            let path = top.join(&name);
            let kind = fs::symlink_metadata(&path)
                .expect("the entry stats")
                .file_type();
            let (kind, detail) = if kind.is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                ("link", Some(Text::from_os(target.as_os_str())))
            } else if kind.is_dir() {
                pending.push(name.clone());
                ("dir", None)
            } else if kind.is_fifo() {
                ("fifo", None)
            } else {
                let bytes = fs::read(&path).expect("the file reads");
                ("file", Some(Text::from_os(OsStr::from_bytes(&bytes))))
            };
            found.push((Text::from_os(name.as_os_str()), kind, detail));
        }
    }
    found.sort();
    found
}

/// `recorded_tree` returns `row`'s sorted `after` entries and replaces each `{dir}` in link targets
/// with `top`'s path bytes.
fn recorded_tree(row: &Object, top: &Path) -> Vec<Entry> {
    let mut found: Vec<Entry> = array(member(row, "after"))
        .iter()
        .map(|entry| {
            let entry = array(entry);
            assert_eq!(entry.len(), 3, "an entry of three fields: {entry:?}");
            let name = text(&entry[0]).expect("a name").clone();
            let (kind, detail) = match text(&entry[1]).expect("a kind").to_string().as_str() {
                "link" => (
                    "link",
                    Some(placed(text(&entry[2]).expect("a target"), top)),
                ),
                "file" => (
                    "file",
                    Some(text(&entry[2]).expect("a file's text").clone()),
                ),
                "dir" if entry[2] == Value::Null => ("dir", None),
                "fifo" if entry[2] == Value::Null => ("fifo", None),
                other => panic!("an entry of kind {other}: {entry:?}"),
            };
            (name, kind, detail)
        })
        .collect();
    found.sort();
    found
}

/// `alone` gives the calling thread a file system context of its own, sets that context's umask to
/// `mask` and, where `cwd` names a directory, its working directory, so the process's umask and working
/// directory stay as they are.
fn alone(mask: u32, cwd: Option<&Path>) {
    // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its own umask
    // and working directory.
    let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
    assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
    // SAFETY: `umask` takes no pointer and sets the mask of the context that `unshare` gave this thread.
    unsafe { libc::umask(mask) };
    if let Some(cwd) = cwd {
        std::env::set_current_dir(cwd).expect("the thread enters its directory");
    }
}

/// `Called::before` and `Called::after` record the scratch tree before `write_receipt` and after its
/// thread ends. On success, `Called::mode` holds the receipt's mode masked with `0o7777`.
struct Called {
    scratch: Scratch,
    argument: OsString,
    before: Vec<Entry>,
    after: Vec<Entry>,
    outcome: Result<(), Refusal>,
    mode: Option<u32>,
    opened: Vec<String>,
}

/// `printable` returns `top` as a text once each of its bytes is printable ASCII other than a quote
/// and a backslash, so the text between quotes is its `repr`.
fn printable(top: &Path) -> &str {
    let found = top.to_str().filter(|top| plain(top));
    found.unwrap_or_else(|| {
        panic!(
            "the scratch root {} writes as itself between quotes",
            top.display()
        )
    })
}

fn call(row: &Object, watch: &[&str]) -> Called {
    let written = text(member(row, "text"))
        .expect("a text")
        .to_str()
        .expect("the text is UTF-8")
        .to_owned();
    let mask = number(member(row, "mask")).expect("a mask");
    assert!(mask <= 0o777, "a mask of permission bits: {mask:o}");
    let scratch = Scratch::new("write");
    let top = scratch.0.clone();
    printable(&top);
    build(&top, member(row, "steps"));
    let before = tree(&top);
    let mut watches: Vec<_> = watch.iter().map(|dir| Opens::own(&top.join(dir))).collect();
    let argument = placed(text(member(row, "argument")).expect("an argument"), &top)
        .to_os()
        .expect("the argument encodes");
    let cwd =
        text(member(row, "cwd")).map(|cwd| top.join(cwd.to_os().expect("the directory encodes")));
    let given = argument.clone();
    let mask_before = umask().expect("the caller's mask reads");
    let cwd_before = std::env::current_dir().expect("the caller's directory reads");
    let (outcome, mode) = std::thread::spawn(move || {
        alone(mask, cwd.as_deref());
        let here = std::env::current_dir().expect("the thread's directory reads");
        let outcome = write_receipt(Path::new(&given), &written);
        assert_eq!(umask().expect("the thread's mask reads"), mask);
        assert_eq!(
            std::env::current_dir().expect("the thread's directory reads"),
            here
        );
        let mode = outcome.is_ok().then(|| {
            let folded: PathBuf = Path::new(&given).components().collect();
            let found = fs::symlink_metadata(folded).expect("the receipt stats");
            found.permissions().mode() & 0o7777
        });
        (outcome, mode)
    })
    .join()
    .expect("the thread ends");
    assert_eq!(umask().expect("the caller's mask reads"), mask_before);
    assert_eq!(
        std::env::current_dir().expect("the caller's directory reads"),
        cwd_before
    );
    let opened = watches.iter_mut().flat_map(Opens::present).collect();
    let after = tree(&top);
    Called {
        scratch,
        argument,
        before,
        after,
        outcome,
        mode,
        opened,
    }
}

fn faulted(argument: &OsStr, step: &str, error: &str) -> String {
    let given = Text::from_os(argument).repr();
    format!("--output {given} is not written: {step}: {error}")
}

fn fault(sentence: String) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

/// `RAISED` holds each `errno` name a recorded fault names, with its number and the class of the
/// exception the interpreter raises for it.
const RAISED: [(&str, i32, &str); 4] = [
    ("ENOENT", libc::ENOENT, "FileNotFoundError"),
    ("ENOTDIR", libc::ENOTDIR, "NotADirectoryError"),
    ("ELOOP", libc::ELOOP, "OSError"),
    ("ENAMETOOLONG", libc::ENAMETOOLONG, "OSError"),
];

/// `system_text` returns the text of a recorded fault, `[class, errno name, text]`, once the class
/// and the text are the ones [`RAISED`] and the system give for that `errno` name.
fn system_text(raised: &[Value]) -> String {
    let [class, name, message] = raised else {
        panic!("a fault of three fields: {raised:?}");
    };
    let field = |value: &Value| text(value).expect("a text").to_string();
    let (class, name, message) = (field(class), field(name), field(message));
    let (_, code, expected) = RAISED
        .iter()
        .find(|(known, _, _)| *known == name)
        .unwrap_or_else(|| panic!("a known errno name, not {name}"));
    assert_eq!(&class, expected, "the class of {name}");
    assert_eq!(
        io::Error::from_raw_os_error(*code).to_string(),
        format!("{message} (os error {code})"),
        "the text of {name}"
    );
    message
}

/// `agrees` calls the row `name` and asserts the row's outcome: the refusal's whole sentence with the
/// tree as it stood before the call, the sentence of a fault at `step` with the row's system text, or
/// the recorded mode; and in each case the row's tree after the call.
fn agrees(name: &str, step: Option<&str>) -> Called {
    let called = call(row(name), &[]);
    assert_recorded(name, step, &called);
    called
}

fn assert_recorded(name: &str, step: Option<&str>, called: &Called) {
    let row = row(name);
    let sentence = text(member(row, "sentence"));
    let raised = member(row, "raised");
    let error = match raised {
        Value::Array(raised) => Some(system_text(raised)),
        _ => None,
    };
    let top = &called.scratch.0;
    match (sentence, error, raised, number(member(row, "mode"))) {
        (Some(sentence), None, Value::Null, None) => {
            assert_eq!(step, None, "{name}: a refusal names no step");
            let expected = placed(sentence, top);
            assert_eq!(called.outcome, Err(Refusal::refused(expected)), "{name}");
            assert_eq!(
                called.after, called.before,
                "{name}: the refusal leaves the tree"
            );
        }
        (None, Some(error), _, None) => {
            let step = step.expect("a fault's step");
            let expected = faulted(&called.argument, step, &error);
            assert_eq!(called.outcome, Err(fault(expected)), "{name}");
        }
        (None, None, Value::Null, Some(mode)) => {
            assert_eq!(step, None, "{name}: a write names no step");
            assert_eq!(called.outcome, Ok(()), "{name}");
            assert_eq!(called.mode, Some(mode), "{name}");
        }
        other => panic!("the row {name} records one outcome, not {other:?}"),
    }
    assert_eq!(
        called.after,
        recorded_tree(row, top),
        "{name}: the tree after"
    );
}

/// `creates` asserts the row's recorded outcome and that the tree after the call differs from the tree
/// before it: the control arm of a refusal's unchanged tree.
fn creates(name: &str) {
    let called = agrees(name, None);
    assert_ne!(
        called.after, called.before,
        "{name}: the call writes a file"
    );
}

/// The case watches every directory of a row's tree for an open by the test process. A refused row
/// opens no file, so a sibling that the writer staged and removed ahead of the refusal fails the
/// case, which the comparison of the tree before and after the call misses. The control row isolates
/// the `..` step as the cause of each refusal: the same tree accepts the receipt at a path without
/// the step, and the writer opens the one sibling it stages.
#[test]
fn a_receipt_whose_path_holds_a_parent_step_is_refused_before_anything_is_created() {
    let watch = [
        ".",
        "tree",
        "tree/actual",
        "tree/actual/child",
        "tree/actual/reports",
        "tree/reports",
    ];
    for name in [
        "parent_step_absolute_through_link",
        "parent_step_relative_through_link",
        "parent_step_absolute",
        "parent_step_from_the_child",
    ] {
        let called = call(row(name), &watch);
        assert_recorded(name, None, &called);
        assert!(
            called.opened.is_empty(),
            "{name}: opened {:?}",
            called.opened
        );
    }
    let name = "parent_step_control";
    let called = call(row(name), &watch);
    assert_recorded(name, None, &called);
    assert_ne!(
        called.after, called.before,
        "{name}: the call writes a file"
    );
    let [sibling] = called.opened.as_slice() else {
        panic!(
            "{name}: expected the sibling's open, got {:?}",
            called.opened
        );
    };
    drawn(sibling.as_bytes(), b".report.json.");
}

/// `drawn` asserts that `name` is `prefix` followed by eight bytes of `a` to `z`, `0` to `9` and `_`.
fn drawn(name: &[u8], prefix: &[u8]) {
    let letters = name
        .strip_prefix(prefix)
        .unwrap_or_else(|| panic!("{name:?} starts with {prefix:?}"));
    assert_eq!(letters.len(), 8, "{name:?}");
    assert!(
        letters
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_'),
        "{name:?}"
    );
}

/// `beside` asserts that `names` holds the receipt and one sibling under the receipt's prefix, the
/// listing that shows the sibling stood when a later step failed.
fn beside(names: &[String]) {
    let [first, second] = names else {
        panic!("the receipt and one sibling: {names:?}");
    };
    drawn(first.as_bytes(), b".report.json.");
    assert_eq!(second, "report.json");
}

fn raw_names(directory: &Path) -> Vec<Vec<u8>> {
    let mut names: Vec<Vec<u8>> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("the entry lists")
                .file_name()
                .as_bytes()
                .to_vec()
        })
        .collect();
    names.sort();
    names
}

/// `read_staged` opens `sibling` with `O_NOFOLLOW` and `O_NONBLOCK`, asserts that the open file is
/// `held` by device and inode, and reads at most `limit` bytes.
fn read_staged(held: &File, sibling: &Path, limit: u64) -> Vec<u8> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(sibling)
        .expect("the sibling opens");
    let held = held.metadata().expect("the held file stats");
    let found = opened.metadata().expect("the sibling stats");
    assert_eq!(
        (found.dev(), found.ino()),
        (held.dev(), held.ino()),
        "the sync receives the sibling's file"
    );
    let mut bytes = Vec::new();
    opened
        .take(limit)
        .read_to_end(&mut bytes)
        .expect("the sibling reads");
    bytes
}

/// `masked` runs `body` on a thread whose file system context has the umask 022, so the sibling's
/// expected mode, 0644, differs from its create mode, 0600.
fn masked<T: Send>(body: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                alone(0o022, None);
                body()
            })
            .join()
            .expect("the thread ends")
    })
}

/// When `staged` attempts the rename, the sibling stands beside the receipt under a name that starts
/// with `.report.json.`, so the listing after each failed step shows that its removal ran.
#[test]
fn a_failed_sync_or_rename_leaves_the_earlier_receipt_and_no_staged_file() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    write_receipt(&path, "first\n").expect("the first receipt is written");
    let failed = |what: &str| io::Error::other(format!("the {what} failed"));
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    let mut at_sync = Vec::new();
    let sync = masked(|| {
        staged(
            &path,
            &path,
            "second\n",
            None,
            fits,
            |held: &File| {
                at_sync = names_in(&scratch.0);
                let sibling = scratch.0.join(at_sync.first().expect("the sibling stands"));
                let bytes = read_staged(held, &sibling, 8);
                assert_eq!(bytes, b"second\n", "the text is written ahead of the sync");
                let found = held.metadata().expect("the sibling stats");
                assert_eq!(found.permissions().mode() & 0o7777, 0o644);
                Err(failed("sync"))
            },
            rename,
        )
    });
    let expected = faulted(path.as_os_str(), "the sync", "the sync failed");
    assert_eq!(sync, Err(fault(expected)));
    beside(&at_sync);
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "first\n");
    let mut seen = Vec::new();
    let refuse = |from: &Path, _: &Path| {
        let source = from
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        seen.push((names_in(&scratch.0), source));
        Err(failed("rename"))
    };
    let renamed = staged(&path, &path, "second\n", None, fits, File::sync_all, refuse);
    let expected = faulted(path.as_os_str(), "the rename", "the rename failed");
    assert_eq!(renamed, Err(fault(expected)));
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "first\n");
    let [(staged_names, source)] = &seen[..] else {
        panic!("one rename is attempted: {seen:?}");
    };
    let mut expected = vec![source.clone(), "report.json".to_owned()];
    expected.sort();
    assert_eq!(staged_names, &expected);
    drawn(source.as_bytes(), b".report.json.");
    write_receipt(&path, "third\n").expect("the third receipt is written");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "third\n");
}

/// When the path contains both a `..` step and a link at the receipt's directory, the parent-step
/// check determines the refusal; a link above the directory is part of the location the caller names.
#[test]
fn a_link_at_the_outputs_directory_is_refused_and_a_link_above_it_is_followed() {
    agrees("link_at_the_directory", None);
    agrees("link_at_the_directory_parent_step", None);
    creates("link_above_the_directory");
}

/// When a path triggers all three checks or just the last two, the writer returns the earliest
/// refusal's sentence. Bypassing the link on the same tree isolates the third refusal.
#[test]
fn each_refusal_fires_ahead_of_the_later_ones() {
    agrees("order_first_of_three", None);
    agrees("order_second_beside_the_third", None);
    agrees("order_third_alone", None);
}

/// The directory check tests the link itself, so the target's existence does not affect the refusal.
#[test]
fn a_link_or_a_dangling_link_at_the_directory_is_refused() {
    agrees("parent_link", None);
    agrees("parent_dangling_link", None);
    agrees("parent_link_with_a_dot_step", None);
    creates("parent_link_control");
}

/// The status check inspects the entry itself, so the writer refuses a link to a regular file and its
/// target keeps its text. The writer replaces the control row's regular file. A trailing slash leaves
/// the link's name as the entry.
#[test]
fn an_entry_other_than_a_regular_file_is_refused_and_left_as_it_is() {
    for name in [
        "entry_link_to_a_file",
        "entry_dangling_link",
        "entry_directory",
        "entry_fifo",
        "entry_link_with_a_trailing_slash",
    ] {
        agrees(name, None);
    }
    creates("entry_regular_control");
}

/// `/` and the empty path, read as `.`, name directories, which the third check refuses.
#[test]
fn the_root_and_the_empty_path_are_refused_as_directories() {
    agrees("entry_root", None);
    agrees("entry_empty", None);
}

#[test]
fn a_receipt_takes_0666_less_the_threads_mask_whatever_it_replaces() {
    for mask in ["022", "002"] {
        for kind in ["created", "replaced", "bare_name"] {
            let name = format!("{kind}_under_{mask}");
            let called = agrees(&name, None);
            let mask = u32::from_str_radix(mask, 8).expect("an octal mask");
            assert_eq!(called.mode, Some(0o666 & !mask), "{name}");
        }
    }
}

#[test]
fn an_absent_directory_is_a_fault_of_the_siblings_create() {
    agrees("parent_absent", Some("the sibling's create"));
}

/// The row's parent is longer than the kernel's path limit of 4,096 bytes, so its status read fails
/// with `ENAMETOOLONG` whatever the file system's name limit.
#[test]
fn a_parent_name_over_the_limit_is_a_fault_of_the_directorys_status() {
    agrees("parent_name_too_long", Some("the directory's status"));
}

#[test]
fn a_parent_step_is_refused_ahead_of_a_status_read_that_fails() {
    agrees("parent_step_before_status_fault", None);
    agrees("parent_name_too_long", Some("the directory's status"));
}

#[test]
fn a_faults_sentence_writes_the_path_as_given() {
    let scratch = Scratch::new("write");
    let root = printable(&scratch.0);
    let path = scratch.0.join("no//report.json");
    let expected = format!(
        "--output '{root}/no//report.json' is not written: the sibling's create: No such file or \
         directory"
    );
    assert_eq!(write_receipt(&path, "text\n"), Err(fault(expected)));
    assert_eq!(tree(&scratch.0), Vec::new());
}

/// `directory` sets the mode by `chmod`, which clears the set-group-ID bit that a directory below a
/// set-group-ID parent takes at its create.
#[test]
fn a_built_directory_takes_mode_0700_below_a_set_group_id_parent() {
    let scratch = Scratch::new("write");
    let parent = scratch.0.join("shared");
    directory(&parent);
    fs::set_permissions(&parent, Permissions::from_mode(0o2700))
        .expect("the parent takes its mode");
    let mode = |path: &Path| {
        fs::symlink_metadata(path)
            .expect("the directory stats")
            .permissions()
            .mode()
            & 0o7777
    };
    let inherited = parent.join("inherited");
    DirBuilder::new()
        .mode(0o700)
        .create(&inherited)
        .expect("the directory is made");
    assert_eq!(
        mode(&inherited),
        0o2700,
        "a created directory takes the bit"
    );
    let built = parent.join("built");
    directory(&built);
    assert_eq!(mode(&built), 0o700);
}

#[test]
fn a_nul_byte_in_the_parent_is_a_fault_of_the_entrys_status() {
    let scratch = Scratch::new("write");
    directory(&scratch.0.join("ab"));
    let before = tree(&scratch.0);
    let mut bytes = scratch.0.as_os_str().as_bytes().to_vec();
    bytes.extend_from_slice(b"/a\0b/r");
    let path = PathBuf::from(OsStr::from_bytes(&bytes));
    let error = "file name contained an unexpected NUL byte";
    let expected = faulted(path.as_os_str(), "the entry's status", error);
    assert_eq!(write_receipt(&path, "text\n"), Err(fault(expected)));
    assert_eq!(tree(&scratch.0), before);
    write_receipt(&scratch.0.join("ab/r"), "text\n").expect("the receipt is written");
    let mut written = before;
    written.push((Text::from("ab/r"), "file", Some(Text::from("text\n"))));
    written.sort();
    assert_eq!(tree(&scratch.0), written);
}

/// A file in the directory's place passes the link check and fails the entry's status.
#[test]
fn a_file_in_the_directorys_place_is_a_fault_of_the_entrys_status() {
    agrees("parent_a_file", Some("the entry's status"));
    agrees("parent_below_a_loop", Some("the entry's status"));
}

#[test]
fn a_sibling_an_earlier_run_left_stays() {
    creates("sibling_left_by_an_earlier_run");
}

#[test]
fn an_empty_text_writes_an_empty_file() {
    creates("empty_text");
}

#[test]
fn a_doubled_slash_a_dot_step_and_a_trailing_slash_name_the_same_receipt() {
    creates("doubled_slash");
    creates("dot_step");
    creates("trailing_slash_on_a_free_name");
}

/// A byte outside a UTF-8 sequence names the receipt as it is and stands as `\udcXX` in a sentence.
#[test]
fn an_argument_that_is_no_utf_8_is_written_and_escaped_in_a_sentence() {
    creates("no_utf_8");
    agrees("parent_step_no_utf_8", None);
}

#[test]
fn the_judge_commands_output_over_an_earlier_receipt_takes_the_masked_mode() {
    agrees("judge_output_replaced", None);
}

#[test]
fn the_judge_commands_output_at_a_link_is_refused_and_the_link_kept() {
    agrees("judge_output_link", None);
}

#[test]
fn the_judge_commands_output_in_an_absent_directory_is_a_fault() {
    agrees(
        "judge_output_absent_directory",
        Some("the sibling's create"),
    );
}

#[test]
fn the_judge_commands_output_with_a_parent_step_is_refused() {
    agrees("judge_output_parent_step", None);
}

#[test]
fn the_siblings_name_holds_the_receipts_bytes() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join(OsStr::from_bytes(b"r\xff.json"));
    let mut at_sync = Vec::new();
    let sync = |held: &File| {
        at_sync = raw_names(&scratch.0);
        held.sync_all()
    };
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    staged(&path, &path, "text\n", None, fits, sync, rename).expect("the receipt is written");
    let [name] = &at_sync[..] else {
        panic!("one sibling: {at_sync:?}");
    };
    drawn(name, b".r\xff.json.");
    assert_eq!(raw_names(&scratch.0), [b"r\xff.json".to_vec()]);
}

/// A name of 255 bytes, the most that a name can hold, is one that a receipt can be written to: the
/// sibling repeats as much of it as leaves room for its own dots and letters.
#[test]
fn a_name_of_the_most_bytes_is_written_through_a_sibling_of_no_more() {
    let scratch = Scratch::new("write");
    let name = "r".repeat(255);
    let path = scratch.0.join(&name);
    let mut at_sync = Vec::new();
    let sync = |held: &File| {
        at_sync = raw_names(&scratch.0);
        held.sync_all()
    };
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    staged(&path, &path, "text\n", None, fits, sync, rename).expect("the receipt is written");
    let [sibling] = &at_sync[..] else {
        panic!("one sibling: {at_sync:?}");
    };
    assert_eq!(sibling.len(), 255);
    drawn(sibling, format!(".{}.", "r".repeat(245)).as_bytes());
    assert_eq!(names_in(&scratch.0), [name]);
}

/// A name of 247 dots and eight letters is what its own sibling is drawn as where the draw gives these
/// letters. That draw is passed over while no entry stands at the name, and the next one is taken.
#[test]
fn a_drawn_name_that_is_the_target_s_own_is_drawn_again() {
    let scratch = Scratch::new("write");
    let dots = ".".repeat(247);
    let target = scratch.0.join(format!("{dots}absentee"));
    let mut draws = [b"absentee", b"followup"].into_iter();
    let letters = |drawn: &mut [u8]| {
        drawn.copy_from_slice(draws.next().expect("two draws"));
        Ok(())
    };
    let (made, _) = sibling(&target, letters).expect("the second draw is free");
    assert_eq!(made, scratch.0.join(format!("{dots}followup")));
    assert_eq!(names_in(&scratch.0), [format!("{dots}followup")]);
}

/// A file that takes the place of another one at a stated mode has that mode before it has the name:
/// the open sibling holds it ahead of the rename, and the umask takes nothing of it. No later change
/// by the file's name is due, which another entry put there would take.
#[test]
fn a_stated_mode_stands_on_the_sibling_ahead_of_the_rename() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("target.sh");
    file(&path, b"earlier\n", 0o775);
    let mode = || Some(Permissions::from_mode(0o775));
    let mut at_rename = 0;
    let rename = |from: &Path, to: &Path| {
        let found = fs::symlink_metadata(from).expect("the sibling stats");
        at_rename = found.permissions().mode() & 0o7777;
        fs::rename(from, to)
    };
    let written = masked(|| staged(&path, &path, "text\n", mode(), fits, File::sync_all, rename));
    assert_eq!((written, at_rename), (Ok(()), 0o775));
    masked(|| write_at_mode(&path, "later\n", Permissions::from_mode(0o775)))
        .expect("it is written");
    let found = fs::symlink_metadata(&path).expect("the file stats");
    assert_eq!(found.permissions().mode() & 0o7777, 0o775);
    assert_eq!(fs::read(&path).expect("reads"), b"later\n");
}

/// If the length check returns `EFBIG`, `staged` reports a write fault before writing any bytes,
/// removes the sibling and leaves the earlier receipt; the same call with a check that passes writes
/// the receipt. The check receives the UTF-8 byte count (three for `é\n`) while the sibling is empty and
/// the caller's alone.
#[test]
fn a_text_over_the_file_size_limit_fails_the_write_and_leaves_no_sibling() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    file(&path, b"earlier\n", 0o600);
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    let mut at_check = Vec::new();
    let large = |length: usize| {
        assert_eq!(length, 3, "the check reads the text's bytes");
        at_check = names_in(&scratch.0);
        beside(&at_check);
        let found = fs::symlink_metadata(scratch.0.join(&at_check[0])).expect("the sibling stats");
        assert_eq!(found.len(), 0, "the check runs ahead of the first byte");
        assert_eq!(
            found.permissions().mode() & 0o7777,
            0o600,
            "the mode follows the bytes"
        );
        Err(io::Error::from_raw_os_error(libc::EFBIG))
    };
    let refused = masked(|| staged(&path, &path, "é\n", None, large, File::sync_all, rename));
    let expected = faulted(path.as_os_str(), "the write", "File too large");
    assert_eq!(refused, Err(fault(expected)));
    assert_eq!(at_check.len(), 2, "{at_check:?}");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read(&path).expect("reads"), b"earlier\n");
    let within = |length: usize| {
        assert_eq!(length, 3, "the check reads the text's bytes");
        Ok(())
    };
    let written = staged(&path, &path, "é\n", None, within, File::sync_all, rename);
    assert_eq!(written, Ok(()));
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read(&path).expect("reads"), b"\xc3\xa9\n");
}

/// A rename that removes the sibling before it fails makes the removal fail, and the sentence joins
/// that removal's error behind the rename's; the earlier receipt keeps its text.
#[test]
fn a_failed_removal_joins_the_sentence() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    file(&path, b"earlier\n", 0o600);
    let mut sibling = PathBuf::new();
    let removing = |from: &Path, _: &Path| {
        sibling = from.to_path_buf();
        fs::remove_file(from).expect("the sibling is removed");
        Err(io::Error::other("the rename failed"))
    };
    let refused = staged(&path, &path, "text\n", None, fits, File::sync_all, removing);
    let expected = format!(
        "{}; the sibling {} is not removed: No such file or directory",
        faulted(path.as_os_str(), "the rename", "the rename failed"),
        Text::from_os(sibling.as_os_str()).repr(),
    );
    assert_eq!(refused, Err(fault(expected)));
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read(&path).expect("reads"), b"earlier\n");
}
