//! The cases that call [`command`] over the twin run it in a scratch tree containing the committed
//! documents read in place, the committed acceptance record and, untracked at its root, the stand-in
//! image `tools`. The tests commit the tree so the scratch tree's `HEAD` identifies the
//! input revision. Each case passes [`command`] the stand-in as its image, so each lane starts the
//! stand-in, which logs each start and
//! prints the recorded report under the tree's revision. The sizing case runs [`command`] over the
//! worksheet's one tree, whose stand-ins replay the worksheet's recorded replies, with the committed
//! documents written over it. The stream case runs [`command`] through
//! [`Unbuffered`] over a bare scratch directory. The other cases call `exit`, `refused`,
//! `unresolved`, `digests`, `adapter` and `LANE` directly.
//!
//! `command_recorded.json` holds the script's exit status, stdout and stderr for each usage fault and
//! refusal row, plus the usage and help texts. A row's `changed` is whether the script's run changed
//! the listing of the row's scratch tree, and `report` is the first line the verifier printed for the
//! credit of a lane whose receipt is `{}`, written again as JSON with each refusal that names a
//! record dropped and the commit as `{revision}`.

use std::ffi::{CString, OsString};
use std::fs::{self, Permissions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{
    CHECK_HELP, CHECK_USAGE, HELP, JUDGE_HELP, JUDGE_USAGE, LANE, QUINT, RECORD, UNITS, USAGE,
    adapter, command, digests, exit, refused,
};
use crate::acceptance::context_support::Listed;
use crate::acceptance::lane_support::{IMAGE, directory, judge as lane_judge, verifier};
use crate::acceptance::{Context, LANE_TIMEOUT, check, context};
use crate::environ::{remove, set};
use crate::fixtures::tests::script;
use crate::hardware_lane::{ENVELOPE, judge_profile, profile_lane};
use crate::heap::{asked, limited};
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded, repeated, top};
use crate::hit_gate::{self, MANIFEST, OBLIGATIONS, ObligationIds, Refusal, render};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::frame_support::{Tree, edited, written as added};
use crate::measurement_frame::records_support::committed as committed_records;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::commit;
use crate::measurement_frame::{
    self as mf, COLUMNS, HEADER, NO_PATCH, RECORDS_PATH, RecordKind, Records, Sources, campaign_id,
    canonical, unresolved,
};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::recovery_packages as rp;
use crate::sizing_worksheet::check_support::command_support::one_tree_for;
use crate::sizing_worksheet::check_support::word;
use crate::sizing_worksheet::{COUNTS, WORKSHEET};
use crate::stream::Unbuffered;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const TOKEN: &str = "{dir}";
const DOCUMENTS: [&str; 9] = [
    MANIFEST,
    OBLIGATIONS,
    QUINT,
    WORKSHEET,
    "verification/measurement/frame.json",
    "verification/measurement/statistics.json",
    "verification/measurement/policy.json",
    "verification/measurement/revisions.json",
    RECORD,
];

fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn recorded_text(name: &str) -> String {
    edited_text(word(
        members(recorded("texts"))
            .get(name)
            .unwrap_or_else(|| panic!("the recorded texts hold {name}")),
    ))
}

fn edited_text(text: &str) -> String {
    items(recorded("edits"))
        .iter()
        .fold(text.to_owned(), |text, edit| {
            let pair = items(edit);
            text.replace(word(&pair[0]), word(&pair[1]))
        })
}

fn row(name: &str) -> &'static Object {
    items(recorded("rows"))
        .iter()
        .map(members)
        .find(|row| row.get("name").map(word) == Some(name))
        .unwrap_or_else(|| panic!("the document holds the row {name:?}"))
}

fn differs(name: &str) -> bool {
    members(
        members(recorded("recorded"))
            .get("differs")
            .expect("the recording names its differences"),
    )
    .get(name)
    .is_some()
}

/// The stand-in verifier sources `act` after printing its report. `act` appends the value of
/// `KESTRIKE_TWIN_MARKER` to the log, then `summary=x` where `GITHUB_STEP_SUMMARY` is set in the
/// child's environment, empty or not, and `summary=` where it is unset; it appends `summary` to the
/// file named by `GITHUB_STEP_SUMMARY` when the variable is nonempty.
const ACT: &str = concat!(
    "printf 'marker=%s\\n' \"$KESTRIKE_TWIN_MARKER\" >> log\n",
    "printf 'summary=%s\\n' \"${GITHUB_STEP_SUMMARY+x}\" >> log\n",
    "[ -z \"$GITHUB_STEP_SUMMARY\" ] || echo summary >> \"$GITHUB_STEP_SUMMARY\"\nexit 0\n",
);

fn committed(path: &str) -> Vec<u8> {
    fs::read(top().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `Summary` represents `GITHUB_STEP_SUMMARY` in a twin's `Sources`.
enum Summary<'p> {
    Unset,
    Empty,
    At(&'p Path),
}

/// `Twin` holds the tree and the revision of the tree's one commit.
struct Twin {
    tree: Tree,
    revision: String,
}

impl Twin {
    fn new() -> Self {
        let documents: Vec<(&str, Vec<u8>)> = DOCUMENTS
            .iter()
            .map(|path| (*path, committed(path)))
            .collect();
        let files: Vec<(&str, &[u8])> = documents
            .iter()
            .map(|(path, bytes)| (*path, bytes.as_slice()))
            .collect();
        let tree = Tree::committed(&[], &files);
        let revision = commit(tree.root(), "twin");
        let report = word(recorded("report")).replace("{revision}", &revision);
        for (name, text) in [("stdout", format!("{report}\n")), ("stderr", String::new())] {
            added(&tree.root().join(name), text.as_bytes());
        }
        added(&tree.root().join("act"), ACT.as_bytes());
        script(&tree.root().join(IMAGE), verifier());
        Self { tree, revision }
    }

    fn root(&self) -> &Path {
        self.tree.root()
    }

    fn sources(&self, summary: Summary<'_>) -> Sources {
        let base = self.tree.sources();
        let mut environ = base.environ().clone();
        match summary {
            Summary::Unset => remove(&mut environ, "GITHUB_STEP_SUMMARY"),
            Summary::Empty => set(&mut environ, "GITHUB_STEP_SUMMARY", OsString::new()),
            Summary::At(path) => set(&mut environ, "GITHUB_STEP_SUMMARY", path.into()),
        }
        set(&mut environ, "KESTRIKE_TWIN_MARKER", "twin".into());
        let root = self.root().to_path_buf();
        Sources::new(root.clone(), root, environ).with_cargo(base.cargo().to_owned())
    }

    /// `starts` holds one list for each start the stand-in verifier logged: its working directory, its
    /// own path, its arguments, and the `marker=` and `summary=` lines that `act` appends.
    fn starts(&self) -> Vec<Vec<String>> {
        let log = match fs::read_to_string(self.root().join("log")) {
            Ok(log) => log,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => panic!("the log is read: {error}"),
        };
        let mut starts: Vec<Vec<String>> = Vec::new();
        for line in log.lines() {
            match starts.last_mut() {
                _ if line == "start" => starts.push(Vec::new()),
                Some(start) => start.push(line.to_owned()),
                None => panic!("the log opens with a start"),
            }
        }
        starts
    }

    fn context(&self, sources: &mut Sources) -> Result<(Context, Value), Refusal> {
        let root = self.root();
        context(
            sources,
            &root.join(MANIFEST),
            &root.join(OBLIGATIONS),
            &root.join(RECORDS_PATH),
            &root.join(QUINT),
            &root.join(WORKSHEET),
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
}

/// `ran` runs `command` with the thread's limit lifted, so a case that needs a limit calls
/// [`ran_within`].
fn ran(top: &Path, args: &[String], sources: &mut Sources) -> Ran {
    ran_within(usize::MAX, top, args, sources)
}

/// `ran_within` runs `command` alone with `limit` as the thread's limit and decodes the two
/// streams after `limited` returns. The image is the entry [`IMAGE`] of `top`.
fn ran_within(limit: usize, top: &Path, args: &[String], sources: &mut Sources) -> Ran {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let image = top.join(IMAGE);
    let exit = limited(limit, || {
        command(top, &image, &args, sources, &mut out, &mut err)
    });
    Ran {
        exit,
        out: String::from_utf8(out).expect("the output is UTF-8"),
        err: String::from_utf8(err).expect("the error stream is UTF-8"),
    }
}

fn expect(exit: u8, out: impl Into<String>, err: impl Into<String>) -> Ran {
    Ran {
        exit,
        out: out.into(),
        err: err.into(),
    }
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn edited_record() -> Vec<u8> {
    let mut record = json::parse(std::str::from_utf8(&committed(RECORD)).expect("UTF-8"))
        .expect("the committed record is JSON");
    let edits = json::parse(r#"[["remove", ["retention", "never"], "all entries evicted"]]"#)
        .expect("the edit is JSON");
    edited(&mut record, &edits);
    json::line(&record).into_bytes()
}

fn laid_out() -> Scratch {
    let scratch = Scratch::new("acceptance-row");
    for name in ["directory", "records", "records/frame.json"] {
        directory(&scratch.0.join(name));
    }
    std::os::unix::fs::symlink("directory", scratch.0.join("linked")).expect("the link is made");
    let inputs = format!("{{\"revision\": \"{}\"}}", "a".repeat(40));
    added(&scratch.0.join("in.json"), inputs.as_bytes());
    added(&scratch.0.join("head.json"), b"{\"revision\": \"HEAD\"}");
    added(&scratch.0.join("record.json"), &edited_record());
    added(&scratch.0.join("malformed.json"), b"{");
    scratch
}

fn path_text(path: &Path) -> &str {
    let text = path.to_str().expect("a scratch path is UTF-8");
    assert!(
        text.bytes()
            .all(|byte| (byte == b' ' || byte.is_ascii_graphic()) && !b"\"\\'{}".contains(&byte)),
        "the scratch path {text} stands in a sentence as it is"
    );
    text
}

/// `arguments` gives the arguments of the recorded `row` with each `{dir}` replaced by `at`.
fn arguments(row: &Object, at: &str) -> Vec<String> {
    items(row.get("args").expect("a row holds its arguments"))
        .iter()
        .map(|arg| word(arg).replace(TOKEN, at))
        .collect()
}

/// `listing` holds each entry under `root`, links unfollowed, by its path relative to `root`, its kind
/// and a link's target or a regular file's bytes. It opens regular files alone and holds an entry of
/// any other kind by that kind's name.
fn listing(root: &Path) -> Vec<(PathBuf, &'static str, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("the entry reads").path();
            let kind = fs::symlink_metadata(&path)
                .expect("the entry's status")
                .file_type();
            let relative = path
                .strip_prefix(root)
                .expect("under the root")
                .to_path_buf();
            if kind.is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                found.push((relative, "link", target.into_os_string().into_vec()));
            } else if kind.is_dir() {
                found.push((relative, "dir", Vec::new()));
                pending.push(path);
            } else if kind.is_file() {
                found.push((relative, "file", fs::read(&path).expect("the file reads")));
            } else {
                let special = if kind.is_fifo() {
                    "fifo"
                } else if kind.is_socket() {
                    "socket"
                } else if kind.is_block_device() {
                    "block device"
                } else {
                    "character device"
                };
                found.push((relative, special, Vec::new()));
            }
        }
    }
    found.sort();
    found
}

/// `held` runs the recorded `row` through [`command`] over a fresh layout, whose path stands for each
/// `{dir}` of the row's arguments and is the call's working directory where `inside` is true. It lists
/// the layout before and after the call and asserts that the row's recorded `changed` indicates whether
/// the two listings differ. It returns the run and the layout's path.
fn held(twin: &Twin, sources: &mut Sources, row: &Object, inside: bool) -> (Ran, String) {
    let name = word(row.get("name").expect("a row holds its name"));
    let scratch = laid_out();
    let at = path_text(&scratch.0).to_owned();
    let args = arguments(row, &at);
    let before = listing(&scratch.0);
    let found = if inside {
        within(&scratch.0, || ran(twin.root(), &args, sources))
    } else {
        ran(twin.root(), &args, sources)
    };
    let changed = listing(&scratch.0) != before;
    assert_eq!(row.get("changed"), Some(&Value::Bool(changed)), "{name}");
    (found, at)
}

fn recorded_exit(row: &Object) -> u8 {
    match row.get("exit") {
        Some(Value::Integer(exit)) => exit.to_string().parse().expect("an exit fits a byte"),
        other => panic!("a row holds its exit, not {other:?}"),
    }
}

#[test]
fn each_recorded_row_gives_the_script_s_exit_and_streams() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let mut compared = 0;
    for row in items(recorded("rows")).iter().map(members) {
        let name = word(row.get("name").expect("a row holds its name"));
        if differs(name) {
            continue;
        }
        let (found, at) = held(&twin, &mut sources, row, false);
        let placed = |member: &str| {
            edited_text(word(row.get(member).expect("a row holds its streams"))).replace(TOKEN, &at)
        };
        let expected = expect(recorded_exit(row), placed("stdout"), placed("stderr"));
        assert_eq!(found, expected, "{name}");
        compared += 1;
    }
    assert_eq!(compared, items(recorded("rows")).len() - 8);
    let written = row("an output written beside the inputs file");
    assert_eq!(written.get("changed"), Some(&Value::Bool(true)));
}

#[test]
fn the_usage_and_help_texts_are_the_recorded_ones_under_the_edit() {
    for (name, text) in [
        ("usage", USAGE),
        ("help", HELP),
        ("check usage", CHECK_USAGE),
        ("check help", CHECK_HELP),
        ("judge usage", JUDGE_USAGE),
        ("judge help", JUDGE_HELP),
    ] {
        assert_eq!(recorded_text(name), text, "{name}");
    }
}

/// The script's parser under Python 3.9 takes an attached `--` as no value, so its rows refuse the read
/// of an empty list; the entry reads `--` as the path, relative to the working directory, which is each
/// row's fresh layout.
#[test]
fn an_attached_value_of_two_dashes_is_the_path_of_two_dashes() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    for (name, what) in [
        ("an inputs path of two dashes attached", "inputs file"),
        ("a record path of two dashes attached", "acceptance record"),
    ] {
        assert!(differs(name), "{name}");
        let row = row(name);
        let (found, _) = held(&twin, &mut sources, row, true);
        let line =
            format!("acceptance: refused: {what} '--' is unreadable: No such file or directory\n");
        assert_eq!(
            found,
            expect(recorded_exit(row), String::new(), line),
            "{name}"
        );
        assert_ne!(
            found.err,
            word(row.get("stderr").expect("a row holds stderr"))
        );
    }
}

/// `within` runs `call` on a thread whose working directory is `directory`, which leaves the test
/// process's own working directory as it is.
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

#[test]
fn a_record_or_inputs_file_that_is_no_json_gives_the_reader_s_refusal_under_its_subject() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let parsed = |what: &str| {
        let refusal = hit_gate::parse(b"{", &Text::from(what)).expect_err("`{` is no JSON");
        format!("acceptance: refused: {refusal}\n")
    };
    for (name, what) in [
        ("a record that is no JSON", "acceptance record"),
        (
            "a record that is no JSON ahead of a refused inputs file",
            "acceptance record",
        ),
        ("an inputs file that is no JSON", "inputs file"),
        (
            "a record off its check ahead of an inputs file that is no JSON",
            "inputs file",
        ),
    ] {
        assert!(differs(name), "{name}");
        let row = row(name);
        let line = parsed(what);
        let (found, _) = held(&twin, &mut sources, row, false);
        assert_eq!(
            found,
            expect(recorded_exit(row), "", line.clone()),
            "{name}"
        );
        let subject = format!("acceptance: refused: {what} is not JSON: ");
        let script = word(row.get("stderr").expect("a row holds stderr"));
        assert!(
            line.starts_with(&subject) && script.starts_with(&subject),
            "{name}"
        );
        assert_ne!(line, script, "{name}");
    }
    let scratch = laid_out();
    let at = path_text(&scratch.0);
    let control = owned(&[
        "judge",
        "--inputs",
        &format!("{at}/in.json"),
        "--record",
        &format!("{at}/malformed.json"),
    ]);
    assert_eq!(
        ran(twin.root(), &control, &mut sources).err,
        parsed("acceptance record")
    );
}

/// The script words an absent manifest and an output under an absent parent by the interpreter's text
/// of the operating system's error; the entry gives its readers' and its writer's own sentences.
#[test]
fn an_absent_manifest_or_output_parent_gives_the_entry_s_own_refusal() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    for (name, line, script) in [
        (
            "an absent manifest",
            "acceptance: refused: manifest '{dir}/absent.json' is unreadable: No such file or directory\n",
            "acceptance: refused: manifest '{dir}/absent.json' is unreadable: [Errno 2] No such file or directory: '{dir}/absent.json'\n",
        ),
        (
            "an output under an absent parent",
            "acceptance: refused: --output '{dir}/absent/out.json' is not written: the sibling's create: No such file or directory\n",
            "acceptance: refused: [Errno 2] No such file or directory: '{dir}/absent/.out.json.{sibling}'\n",
        ),
    ] {
        assert!(differs(name), "{name}");
        let row = row(name);
        let (found, at) = held(&twin, &mut sources, row, false);
        assert_eq!(found, expect(2, "", line.replace(TOKEN, &at)), "{name}");
        assert_eq!(recorded_exit(row), 2, "{name}");
        let recorded = word(row.get("stderr").expect("a row holds stderr"));
        assert_eq!(recorded, script, "{name}");
    }
    let scratch = laid_out();
    let at = path_text(&scratch.0);
    let before = listing(&scratch.0);
    let (inputs, output) = (format!("{at}/in.json"), format!("{at}/out.json"));
    let control = owned(&["judge", "--inputs", &inputs, "--output", &output]);
    assert_eq!(ran(twin.root(), &control, &mut sources).exit, 1);
    assert_ne!(listing(&scratch.0), before);
    let written = listing(&scratch.0);
    let inputs = fs::read(scratch.0.join("in.json")).expect("the inputs file is read");
    let turned = inputs
        .iter()
        .map(|&byte| if byte == b'a' { b'b' } else { byte });
    let turned: Vec<u8> = turned.collect();
    assert!(turned.len() == inputs.len() && turned != inputs);
    fs::write(scratch.0.join("in.json"), turned).expect("the inputs file is rewritten");
    let rewritten = listing(&scratch.0);
    assert_ne!(rewritten, written);
    let pipe = CString::new(scratch.0.join("pipe").into_os_string().into_vec())
        .expect("a path without NUL");
    // SAFETY: `pipe` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let (sender, receiver) = std::sync::mpsc::channel();
    let root = scratch.0.clone();
    std::thread::spawn(move || sender.send(listing(&root)));
    let piped = receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the listing ends without opening the FIFO");
    assert_ne!(piped, rewritten);
    assert!(piped.contains(&(PathBuf::from("pipe"), "fifo", Vec::new())));
}

#[test]
fn the_exit_is_0_for_an_accepted_true_and_1_otherwise() {
    let receipt = |accepted: Option<Value>| {
        let mut members = Object::new();
        members.insert("verdict", Value::String(Text::from("pass")));
        if let Some(accepted) = accepted {
            members.insert("accepted", accepted);
        }
        Value::Object(members)
    };
    assert_eq!(exit(&receipt(Some(Value::Bool(true)))), 0);
    for accepted in [Some(Value::Bool(false)), None, Some(Value::Null)] {
        assert_eq!(exit(&receipt(accepted.clone())), 1, "{accepted:?}");
    }
    assert_eq!(exit(&Value::Null), 1);
}

struct Failing;

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EIO))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `Unflushed` accepts every write and sets its flag to true. `flush` succeeds when the flag is
/// false and returns `EIO` when the flag is true.
struct Unflushed(bool);

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = true;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.0 {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        Ok(())
    }
}

struct Partial(bool);

impl Write for Partial {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if std::mem::replace(&mut self.0, true) || bytes.is_empty() {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        Ok(1)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Untouched;

impl Write for Untouched {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        panic!("the stream takes no write");
    }

    fn flush(&mut self) -> io::Result<()> {
        panic!("the stream takes no flush");
    }
}

fn through(
    top: &Path,
    args: &[&str],
    sources: &mut Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    command(top, &top.join(IMAGE), &args, sources, out, err)
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let scratch = laid_out();
    let at = path_text(&scratch.0).to_owned();
    let (manifest, inputs) = (format!("{at}/directory"), format!("{at}/in.json"));
    let rows: [(&[&str], &str, u8); 5] = [
        (&["-h"], "out", 0),
        (&["check"], "out", 0),
        (&["judge", "--inputs", &inputs], "out", 1),
        (&["frob"], "err", 2),
        (&["check", "--manifest", &manifest], "err", 2),
    ];
    let error = io::Error::from_raw_os_error(libc::EIO);
    for (args, stream, exit) in rows {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            through(twin.root(), args, &mut sources, &mut out, &mut err),
            exit,
            "{args:?}"
        );
        let doubles: [Box<dyn Write>; 3] = [
            Box::new(Failing),
            Box::new(Unflushed(false)),
            Box::new(Partial(false)),
        ];
        for (double, mut failing) in doubles.into_iter().enumerate() {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let failed = if stream == "out" {
                through(twin.root(), args, &mut sources, &mut *failing, &mut err)
            } else {
                through(twin.root(), args, &mut sources, &mut out, &mut *failing)
            };
            assert_eq!(failed, 120, "{args:?} {double}");
            if stream == "out" {
                assert_eq!(
                    String::from_utf8(err).expect("UTF-8"),
                    format!("acceptance: standard output: {error}\n"),
                    "{args:?} {double}"
                );
            } else {
                assert!(out.is_empty(), "{args:?} {double}");
            }
        }
    }
    let output = scratch.0.join("out.json");
    let named = ["judge", "--inputs", &inputs, "--output", path_text(&output)];
    let mut err = Vec::new();
    assert_eq!(
        through(twin.root(), &named, &mut sources, &mut Untouched, &mut err),
        1
    );
    assert!(err.is_empty());
    assert!(output.is_file());
}

fn at<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, key| {
        members(value)
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {path:?}"))
    })
}

fn column<'v>(receipt: &'v Value, class: &str, name: &str) -> &'v Value {
    at(receipt, &["classes", class, "columns", name])
}

fn keys(value: &Value) -> Vec<String> {
    members(value)
        .iter()
        .map(|(key, _)| key.to_str().expect("a key is UTF-8").to_owned())
        .collect()
}

fn reasons(citation: &Value) -> Vec<String> {
    items(at(citation, &["reasons"]))
        .iter()
        .map(|reason| word(reason).to_owned())
        .collect()
}

fn first<'v>(kinds: &'v Value, kind: &str) -> &'v Value {
    &items(at(kinds, &[kind, "citations"]))[0]
}

fn read_receipt(path: &Path) -> Value {
    let text = fs::read_to_string(path).expect("the receipt reads");
    json::parse(&text).expect("the receipt is JSON")
}

/// `checked` compares `check` stdout with expected JSON built using the library's `check` results for
/// the same context. Copying `assumptions` and `excluded` from the record carries their key order into
/// the expected JSON, so the literal sequences provide an independent order check.
fn checked(twin: &Twin, sources: &mut Sources) {
    let found = ran(twin.root(), &owned(&["check"]), sources);
    let (ctx, _) = twin
        .context(sources)
        .expect("the twin's documents give a context");
    let record = json::parse(std::str::from_utf8(&committed(RECORD)).expect("UTF-8"))
        .expect("the record is JSON");
    let (gates, unrun) = check(&record, &ctx).expect("the committed record passes its check");
    Listed::asserted(&gates, &unrun);
    let mut object = Object::new();
    for (key, list) in [("gates", gates), ("unrun", unrun)] {
        object.insert(
            key,
            Value::Array(list.into_iter().map(Value::String).collect()),
        );
    }
    for key in ["assumptions", "excluded"] {
        object.insert(key, at(&record, &[key]).clone());
    }
    let expected = format!(
        "{}\n",
        json::indented_in_order_by(&Value::Object(object), 1)
    );
    assert_eq!(found, expect(0, expected, String::new()));
    assert!(found.out.ends_with("}\n") && !found.out.ends_with("\n\n"));
    let printed = json::parse(&found.out).expect("the text is JSON");
    assert_eq!(
        keys(&printed),
        ["gates", "unrun", "assumptions", "excluded"]
    );
    let assumptions = [
        "model",
        "simulation",
        "proxy",
        "hardware",
        "store",
        "sizing",
    ];
    let excluded = [
        "host-failure",
        "planned-handoff",
        "physical-hot-removal",
        "fis",
        "exclusion-and-successor",
        "staging",
    ];
    for (key, order) in [("assumptions", &assumptions), ("excluded", &excluded)] {
        assert_eq!(keys(at(&printed, &[key])), order, "{key}");
        let mut sorted = order.to_vec();
        sorted.sort_unstable();
        assert_ne!(&sorted, order, "sorting reorders {key}");
    }
}

struct Restored<'p>(&'p Path);

impl Drop for Restored<'_> {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, Permissions::from_mode(0o700));
    }
}

/// `Bench` is the scratch directory of the judge's inputs, with the lane's evidence under `lane`.
struct Bench {
    scratch: Scratch,
}

fn sizing_inputs(receipt: &str) -> String {
    format!(
        "{{\"receipt\": {{\"path\": \"{receipt}\", \"sha256\": \"{}\"}}, \"values\": {{}}}}",
        "0".repeat(64)
    )
}

impl Bench {
    fn new(twin: &Twin) -> Self {
        let bench = Self {
            scratch: Scratch::new("acceptance-judge"),
        };
        let at = bench.at().to_owned();
        directory(&bench.path("lane"));
        let sizing = sizing_inputs("no-such-receipt.json");
        let inputs = format!(
            "{{\"revision\": \"{rev}\", \"lanes\": [{{\"job\": \"workspace\", \"module\": null, \"evidence\": \"{at}/lane\"}}], \"sizing\": \"{at}/sizing.json\", \"packages\": {{\"CR-1\": \"{at}/pkg.json\"}}, \"comparisons\": {{\"host-loss\": \"{at}/cmp.json\"}}}}",
            rev = twin.revision
        );
        for (name, text) in [
            ("lane/receipt.json", "{}".to_owned()),
            ("lane/credit.json", "kept".to_owned()),
            ("cmp.json", "{\"campaign\": \"measure-0\"}".to_owned()),
            (
                "pkg.json",
                "{\"campaign\": \"x\", \"package\": \"CR-1\", \"runs\": []}".to_owned(),
            ),
            ("sizing.json", sizing),
            ("in.json", inputs),
            ("summary.md", String::new()),
        ] {
            added(&bench.path(name), text.as_bytes());
        }
        bench
    }

    fn at(&self) -> &str {
        path_text(&self.scratch.0)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn named(&self, name: &str) -> String {
        format!("{}/{name}", self.at())
    }
}

fn judged(twin: &Twin, bench: &Bench, sources: &mut Sources, extra: &[&str]) -> (Ran, Value) {
    let output = bench.path("out.json");
    let _ = fs::remove_file(&output);
    let mut args = owned(&[
        "judge",
        "--inputs",
        &bench.named("in.json"),
        "--output",
        &bench.named("out.json"),
    ]);
    args.extend(owned(extra));
    let found = ran(twin.root(), &args, sources);
    let receipt = read_receipt(&output);
    (found, receipt)
}

fn assert_first_receipt(twin: &Twin, receipt: &Value) {
    assert_eq!(
        at(receipt, &["verdict"]),
        &Value::String(Text::from("inconclusive"))
    );
    let lane = at(receipt, &["evidence", "lanes", "[\"workspace\", null]"]);
    assert_eq!(at(lane, &["credited"]), &Value::Bool(false));
    let simulation = first(
        at(
            column(receipt, "host-loss", "safety"),
            &["structural", "kinds"],
        ),
        "simulation",
    );
    assert_eq!(
        at(simulation, &["verdict"]),
        &Value::String(Text::from("inconclusive"))
    );
    assert!(reasons(simulation).contains(&"unbound-input: the imported receipt differs from the receipt derived from the evidence".to_owned()));
    let package = word(at(receipt, &["evidence", "packages", "CR-1"]));
    assert!(
        package.contains("the campaign names no 40-hex revision"),
        "{package}"
    );
    let hardware = first(
        at(
            column(receipt, "host-loss", "retention"),
            &["structural", "kinds"],
        ),
        "hardware",
    );
    assert_eq!(
        reasons(hardware),
        [
            "the comparison reads exploratory: the campaign names no policy version, so it counts for nothing"
        ]
    );
    assert_eq!(
        word(at(receipt, &["record_sha256"])),
        hexdigest(&committed(RECORD))
    );
    assert_eq!(word(at(lane, &["receipt_sha256"])), hexdigest(b"{}"));
    assert_eq!(at(lane, &["judge_sha256"]), &Value::String(lane_judge()));
    assert_eq!(
        Some(word(at(receipt, &["judge_sha256"]))),
        judges::digest("acceptance")
    );
    assert_eq!(word(at(receipt, &["revision"])), twin.revision);
}

#[test]
fn the_cli_checks_and_judges_through_the_real_judges_and_refuses_with_exit_2() {
    let twin = Twin::new();
    let bench = Bench::new(&twin);
    let summary = bench.path("summary.md");
    let mut sources = twin.sources(Summary::At(&summary));
    checked(&twin, &mut sources);
    let lane = bench.path("lane");
    fs::set_permissions(&lane, Permissions::from_mode(0o500)).expect("the lane's mode is set");
    let restored = Restored(&lane);
    let mut receipts = Vec::new();
    for summary_value in [Summary::At(&summary), Summary::Unset, Summary::Empty] {
        let mut sources = twin.sources(summary_value);
        let (found, receipt) = judged(&twin, &bench, &mut sources, &[]);
        assert_eq!(found, expect(1, String::new(), String::new()));
        receipts.push(receipt);
    }
    drop(restored);
    assert_eq!(
        crate::paths::tests::names_in(&lane),
        ["credit.json", "receipt.json"]
    );
    assert_eq!(
        fs::read_to_string(lane.join("credit.json")).expect("reads"),
        "kept"
    );
    assert_eq!(fs::read_to_string(&summary).expect("reads"), "");
    assert!(receipts.iter().all(|receipt| *receipt == receipts[0]));
    assert_first_receipt(&twin, &receipts[0]);
    let inputs = word(at(&receipts[0], &["inputs_sha256"]));
    let bytes = fs::read(bench.path("in.json")).expect("the inputs file reads");
    assert_eq!(inputs, hexdigest(&bytes));
    assert_ne!(inputs, word(at(&receipts[0], &["record_sha256"])));
    let sizing = "refused: Refusal: malformed sizing worksheet: structural input io_unit: path \
                  crates/kestrike/src/storage/layout.rs does not resolve: No such file or directory";
    assert_eq!(word(at(&receipts[0], &["evidence", "sizing"])), sizing);
    for class in ["host-loss", "actual-volume-loss"] {
        assert_eq!(
            items(at(&receipts[0], &["classes", class, "sizing"])),
            &[] as &[Value]
        );
    }
    let evidence = fs::canonicalize(&lane).expect("the lane resolves");
    let start = owned(&[
        path_text(twin.root()),
        &format!("{}/{IMAGE}", path_text(twin.root())),
        path_text(twin.root()),
        "verify-receipts",
        "credit",
        "--job",
        "workspace",
        "--evidence",
        path_text(&evidence),
        "--revision",
        &twin.revision,
        "--receipt",
        &format!("{}/receipt.json", path_text(&evidence)),
        "--read-only",
        "marker=twin",
        "summary=",
    ]);
    assert_eq!(twin.starts(), [start.clone(), start.clone(), start]);
    for (value, written) in [("", ""), (path_text(&summary), "summary\n")] {
        let control = std::process::Command::new(twin.root().join(IMAGE))
            .current_dir(twin.root())
            .env("GITHUB_STEP_SUMMARY", value)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("the stand-in starts");
        assert!(control.success());
        assert_eq!(fs::read_to_string(&summary).expect("reads"), written);
        let starts = twin.starts();
        let last = starts.last().expect("the control logs its start");
        assert_eq!(last.last().map(String::as_str), Some("summary=x"));
    }
    judged_again(&twin, &bench, &mut sources);
}

#[test]
fn judge_over_the_worksheet_s_tree_gives_both_classes_their_sizing_scenarios() {
    let worksheet = String::from_utf8(committed(WORKSHEET)).expect("the worksheet is UTF-8");
    let worksheet = json::parse(&worksheet).expect("the committed worksheet is JSON");
    let tree = one_tree_for(
        committed_records().0.get(RecordKind::Frame).document(),
        &worksheet,
    );
    for path in DOCUMENTS {
        added(&tree.root.join(path), &committed(path));
    }
    let replied = tree.unread();
    assert!(!tree.framed.is_empty() && tree.framed.iter().all(|digest| replied.contains(digest)));
    let mut sources = tree.sources();
    let scratch = Scratch::new("acceptance-sizing");
    let dir = path_text(&scratch.0);
    let sizing = sizing_inputs(&format!("{dir}/no-such-receipt.json"));
    let inputs = format!(
        "{{\"revision\": \"{}\", \"sizing\": \"{dir}/sizing.json\"}}",
        "a".repeat(40)
    );
    added(&scratch.0.join("sizing.json"), sizing.as_bytes());
    added(&scratch.0.join("in.json"), inputs.as_bytes());
    let args = owned(&[
        "judge",
        "--inputs",
        &format!("{dir}/in.json"),
        "--output",
        &format!("{dir}/out.json"),
    ]);
    assert_eq!(
        ran(&tree.root, &args, &mut sources),
        expect(1, String::new(), String::new())
    );
    assert_eq!(tree.unread(), Vec::<String>::new());
    let receipt = read_receipt(&scratch.0.join("out.json"));
    let evaluation = at(&receipt, &["evidence", "sizing"]);
    assert!(
        matches!(evaluation, Value::String(digest) if hit_gate::DIGEST.fullmatch(digest)),
        "{evaluation:?}"
    );
    let scenarios = items(at(&receipt, &["classes", "host-loss", "sizing"]));
    assert!(!scenarios.is_empty());
    for entry in scenarios {
        assert!(
            matches!(members(entry).get("scenario"), Some(Value::String(_))),
            "{entry:?}"
        );
        assert!(
            matches!(members(entry).get("label"), Some(Value::String(label)) if !label.is_empty()),
            "{entry:?}"
        );
    }
    assert!(!items(at(&receipt, &["classes", "actual-volume-loss", "sizing"])).is_empty());
}

fn campaign_of(twin: &Twin, records: &Records) -> String {
    let mut campaign = Object::new();
    let mut pins = Vec::new();
    for kind in RecordKind::ALL {
        let pinned = mf::pin(records, kind).expect("the record pins");
        pins.push(Text::from(word(at(&pinned, &["sha256"]))));
        campaign.insert(kind.name(), pinned);
    }
    let mut header = Object::new();
    for key in keys(&HEADER) {
        header.insert(key, Value::Null);
    }
    campaign.insert("header", Value::Object(header));
    let (commit, patch) = (Text::from(twin.revision.as_str()), Text::from(NO_PATCH));
    let mut revision = Object::new();
    revision.insert("commit", Value::String(commit.clone()));
    revision.insert("patch_sha256", Value::String(patch.clone()));
    campaign.insert("revision", Value::Object(revision));
    let id =
        campaign_id([&pins[0], &pins[1], &pins[2]], &commit, &patch, None, None).expect("an id");
    campaign.insert("campaign", Value::String(id));
    json::line(&Value::Object(campaign))
}

fn judged_again(twin: &Twin, bench: &Bench, sources: &mut Sources) {
    let (ctx, log) = twin
        .context(sources)
        .expect("the twin's documents give a context");
    let cmp = campaign_of(twin, &ctx.records);
    let pkg = format!(
        "{{\"campaign\": \"x\", \"package\": \"CR-1\", \"revision\": \"{}\", \"runs\": []}}",
        twin.revision
    );
    let inputs = format!(
        "{{\"revision\": \"{}\", \"packages\": {{\"CR-1\": \"{}\"}}, \"comparisons\": {{\"host-loss\": \"{}\"}}}}",
        twin.revision,
        bench.named("pkg2.json"),
        bench.named("cmp2.json")
    );
    for (name, text) in [
        ("cmp2.json", &cmp),
        ("pkg2.json", &pkg),
        ("in2.json", &inputs),
    ] {
        added(&bench.path(name), text.as_bytes());
    }
    let output = bench.named("out.json");
    let args = owned(&[
        "judge",
        "--inputs",
        &bench.named("in2.json"),
        "--output",
        &output,
    ]);
    assert_eq!(
        ran(twin.root(), &args, sources),
        expect(1, String::new(), String::new())
    );
    let real = read_receipt(&bench.path("out.json"));
    let package = first(
        at(
            column(&real, "controller-reset", "safety"),
            &["structural", "kinds"],
        ),
        "hardware",
    );
    assert_eq!(
        at(package, &["verdict"]),
        &Value::String(Text::from("inconclusive"))
    );
    assert!(
        reasons(package)
            .iter()
            .any(|reason| reason.starts_with("the package is uncredited"))
    );
    let progress = column(&real, "host-loss", "progress");
    let hardware_row = first(at(progress, &["structural", "kinds"]), "hardware");
    assert_eq!(
        at(hardware_row, &["verdict"]),
        &Value::String(Text::from("inconclusive"))
    );
    let hardware = COLUMNS
        .iter()
        .find(|(kind, _)| *kind == "hardware")
        .expect("a hardware column")
        .1;
    assert!(reasons(hardware_row).contains(&hardware.to_owned()));
    assert!(reasons(hardware_row).contains(&"control always-miss is unrun".to_owned()));
    let members_of = at(progress, &["quantitative", "members"]);
    assert_eq!(
        at(members_of, &["rto", "verdict"]),
        &Value::String(Text::from("inconclusive"))
    );
    assert_eq!(
        at(members_of, &["hit_latency", "hit_gate", "receipt_sha256"]),
        &Value::Null
    );
    owned_digests(sources, &ctx, &log, &real, (&cmp, &pkg));
    let starts = twin.starts().len();
    let catalog = bench.path("catalog.json");
    let mut copy = committed(OBLIGATIONS);
    copy.push(b'\n');
    added(&catalog, &copy);
    let mut sources_again = twin.sources(Summary::Unset);
    let (found, receipt) = judged(
        twin,
        bench,
        &mut sources_again,
        &["--obligations", path_text(&catalog)],
    );
    assert_eq!(found, expect(1, String::new(), String::new()));
    let lane = word(at(
        &receipt,
        &["evidence", "lanes", "[\"workspace\", null]"],
    ));
    assert!(
        lane.contains("credits against the committed catalog"),
        "{lane}"
    );
    assert_eq!(twin.starts().len(), starts);
    added(&bench.path("bad.json"), b"{\"revision\": \"HEAD\"}");
    let args = owned(&["judge", "--inputs", &bench.named("bad.json")]);
    let refused = "acceptance: refused: malformed inputs file: no 40-hex revision\n";
    assert_eq!(
        ran(twin.root(), &args, sources),
        expect(2, String::new(), refused.to_owned())
    );
    added(&bench.path("record.json"), &edited_record());
    let found = ran(
        twin.root(),
        &owned(&["check", "--record", &bench.named("record.json")]),
        sources,
    );
    let recorded = row("a record with one never entry removed");
    assert_eq!(
        found,
        expect(
            2,
            "",
            word(recorded.get("stderr").expect("a row holds stderr"))
        )
    );
}

/// `owned_digests` checks that the package and comparison receipt hashes in `real` match the hashes
/// of the receipts their owning judges write under each build-time digest; a receipt under another
/// digest has another hash.
fn owned_digests(
    sources: &mut Sources,
    ctx: &Context,
    log: &Value,
    real: &Value,
    (cmp, pkg): (&str, &str),
) {
    let manifest = Text::from(ctx.manifest_sha256.as_str());
    let other = Text::from("0".repeat(64));
    let digest = |name: &str| Text::from(judges::digest(name).expect("a judge's digest"));
    let campaign = json::parse(pkg).expect("the package campaign is JSON");
    let packaged = |judge_sha256: &Text| {
        let receipt = rp::judge(
            &ctx.document,
            &manifest,
            &campaign,
            &profile_lane,
            Some(&Text::from(hexdigest(pkg.as_bytes()))),
            judge_sha256,
        )
        .expect("the packages' judge gives a receipt");
        canonical(&receipt)
    };
    let found = word(at(
        real,
        &["evidence", "packages", "CR-1", "receipt_sha256"],
    ));
    assert_eq!(found, packaged(&digest("recovery_packages")));
    assert_ne!(found, packaged(&other));
    let ids: Vec<Value> = ctx
        .catalog
        .iter()
        .map(|(id, _)| Value::String(id.clone()))
        .collect();
    let ids = ObligationIds::of(&ids).expect("the catalog's ids");
    let campaign = json::parse(cmp).expect("the comparison campaign is JSON");
    let found = word(at(
        real,
        &["evidence", "comparisons", "host-loss", "receipt_sha256"],
    ));
    let (frame, gate) = (digest("measurement_frame"), digest("hit_gate"));
    let mut identities = Vec::new();
    for (judge_sha256, hit_gate) in [(&frame, &gate), (&other, &gate)] {
        let receipt = mf::report(
            sources,
            &ctx.records,
            log,
            &campaign,
            &Text::from(hexdigest(cmp.as_bytes())),
            &ctx.document,
            &manifest,
            &ids,
            &profile_lane,
            mf::Judges {
                frame: judge_sha256,
                hit_gate,
            },
        )
        .expect("the frame's report gives a receipt");
        assert_eq!(
            word(at(&receipt, &["judge_sha256"])),
            judge_sha256.to_str().expect("hex")
        );
        assert!(members(at(&receipt, &["hit_gate"])).get("gate").is_none());
        identities.push(canonical(&receipt));
    }
    assert_eq!(found, identities[0]);
    assert_ne!(found, identities[1]);
}

#[test]
fn judge_prints_for_an_absent_empty_or_dashed_output_and_writes_a_named_one() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let scratch = laid_out();
    let (inputs, output) = (
        format!("{}/in.json", path_text(&scratch.0)),
        scratch.0.join("out.json"),
    );
    let named = owned(&["judge", "--inputs", &inputs, "--output", path_text(&output)]);
    let listed = crate::paths::tests::names_in(&scratch.0);
    assert_eq!(
        ran(twin.root(), &named, &mut sources),
        expect(1, String::new(), String::new())
    );
    let text = fs::read_to_string(&output).expect("the receipt is written");
    assert_eq!(
        text,
        render(&json::parse(&text).expect("the receipt is JSON")).expect("the text fits")
    );
    fs::remove_file(&output).expect("the receipt is removed");
    let private = Scratch::new("acceptance-output");
    for extra in [&[][..], &["--output", ""][..], &["--output=--"][..]] {
        let mut args = owned(&["judge", "--inputs", &inputs]);
        args.extend(owned(extra));
        assert_eq!(
            within(&private.0, || ran(twin.root(), &args, &mut sources)),
            expect(1, text.clone(), String::new()),
            "{extra:?}"
        );
        assert_eq!(
            crate::paths::tests::names_in(&scratch.0),
            listed,
            "{extra:?}"
        );
        assert!(
            crate::paths::tests::names_in(&private.0).is_empty(),
            "{extra:?}"
        );
    }
    let named = owned(&["judge", "--inputs", &inputs, "--output=./--"]);
    assert_eq!(
        within(&private.0, || ran(twin.root(), &named, &mut sources)),
        expect(1, "", "")
    );
    assert_eq!(
        fs::read_to_string(private.0.join("--")).expect("the receipt is written"),
        text
    );
}

#[test]
fn the_lane_and_the_count_units_are_the_profile_judgment_under_the_revision_and_the_worksheet_s() {
    assert_eq!(UNITS, COUNTS);
    let manifest = json::parse(std::str::from_utf8(&committed(MANIFEST)).expect("UTF-8"))
        .expect("the manifest is JSON");
    let platforms = at(&manifest, &["platforms"]);
    let (name, profile) = members(at(&manifest, &["profiles"]))
        .iter()
        .next()
        .expect("the manifest holds a profile");
    let receipt = json::parse(&format!(
        r#"{{"envelope": {}, "hardware": {{"profile": {}, "role": "stray", "episode": "e", "revision": "v0"}}}}"#,
        json::line(&ENVELOPE),
        json::line(&Value::String(name.clone()))
    ))
    .expect("the receipt is JSON");
    let receipts = [receipt];
    let digest = Text::from("0".repeat(64));
    let named = "the receipts name revision ['v0'], not w1";
    for (revision, holds) in [("v0", false), ("w1", true)] {
        let revision = Text::from(revision);
        let found = LANE(platforms, name, profile, &receipts, &digest, &revision)
            .expect("the receipts are judged");
        let direct = judge_profile(
            platforms,
            name,
            profile,
            &receipts,
            &digest,
            Some(&revision),
        );
        assert_eq!(Ok(found.clone()), direct);
        assert_eq!(
            found.iter().any(|reason| reason.to_str() == Some(named)),
            holds,
            "{found:?}"
        );
    }
    let unnamed = judge_profile(platforms, name, profile, &receipts, &digest, None)
        .expect("the receipts are judged");
    assert!(
        !unnamed.iter().any(|reason| reason.to_str() == Some(named)),
        "{unnamed:?}"
    );
}

#[test]
fn the_digests_and_the_lane_adapter_are_the_build_time_ones_and_pin_under_the_top() {
    let found = digests().expect("each judge has a digest");
    let digest = |name: &str| Text::from(judges::digest(name).expect("a judge's digest"));
    assert_eq!(found.packages, digest("recovery_packages"));
    assert_eq!(found.frame, digest("measurement_frame"));
    assert_eq!(found.hit_gate, digest("hit_gate"));
    assert_eq!(found.worksheet, digest("sizing_worksheet"));
    let named = [
        &found.packages,
        &found.frame,
        &found.worksheet,
        &found.hit_gate,
        &digest("acceptance"),
    ];
    for (at, one) in named.iter().enumerate() {
        assert!(named[at + 1..].iter().all(|other| other != one));
    }
    let scratch = Scratch::new("acceptance-adapter");
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), Vec::new())
        .with_limit(Duration::from_secs(7));
    let lane = adapter(&scratch.0, Path::new(crate::acceptance::IMAGE), &sources);
    assert_eq!(lane.limit, LANE_TIMEOUT);
    assert_eq!(lane.limit, Duration::from_secs(900));
    assert_eq!(lane.image, PathBuf::from("/proc/self/exe"));
    assert_eq!(lane.catalog, scratch.0.join(OBLIGATIONS));
    assert_eq!(lane.quint, scratch.0.join(QUINT));
    assert_eq!(lane.top, scratch.0);
}

#[test]
fn a_standard_stream_opened_for_reading_fails_its_write_with_exit_120() {
    let scratch = Scratch::new("acceptance-streams");
    let mut sources = Sources::new(scratch.0.clone(), scratch.0.clone(), Vec::new());
    let read = fs::File::open("/dev/null").expect("the null device opens for reading");
    let writable = fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens for writing");
    let mut err = Vec::new();
    let status = through(
        &scratch.0,
        &["--help"],
        &mut sources,
        &mut Unbuffered(read.as_fd()),
        &mut err,
    );
    assert_eq!(status, 120);
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "acceptance: standard output: Bad file descriptor (os error 9)\n"
    );
    let mut err = Vec::new();
    let status = through(
        &scratch.0,
        &["--help"],
        &mut sources,
        &mut Unbuffered(writable.as_fd()),
        &mut err,
    );
    assert_eq!(status, 0);
    assert!(err.is_empty());
    let mut out = Vec::new();
    assert_eq!(
        through(
            &scratch.0,
            &["frob"],
            &mut sources,
            &mut out,
            &mut Unbuffered(read.as_fd())
        ),
        120
    );
    assert_eq!(
        through(
            &scratch.0,
            &["frob"],
            &mut sources,
            &mut out,
            &mut Unbuffered(writable.as_fd())
        ),
        2
    );
    assert!(out.is_empty());
}

#[test]
fn a_top_that_does_not_resolve_is_refused_on_one_line() {
    let mut err = Vec::new();
    let error = io::Error::other("first\nsecond");
    assert_eq!(
        refused(&mut err, &unresolved(Path::new("/a\nb"), &error)),
        2
    );
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "acceptance: refused: the checkout '/a\\nb' does not resolve: first\\nsecond\n"
    );
    assert_eq!(
        refused(&mut Failing, &unresolved(Path::new("/a"), &error)),
        120
    );
}

/// Under a limit that refuses every request of the allocator, `refused` writes the line of a marked
/// refusal and returns 2, returns 120 where the stream refuses the write, and asks for no byte.
#[test]
fn the_refusal_line_for_no_room_asks_nothing_of_the_allocator() {
    let mark = Refusal::unfit();
    let mut err = Vec::with_capacity(64);
    let ((taken, failed), bytes) = limited(0, || {
        asked(|| (refused(&mut err, &mark), refused(&mut Failing, &mark)))
    });
    assert_eq!(taken, 2, "the written line's exit");
    assert_eq!(std::str::from_utf8(&err), Ok("acceptance: refused: \n"));
    assert_eq!(failed, 120, "the failed write's exit");
    assert_eq!(bytes, 0, "bytes asked");
}

#[test]
fn a_record_or_an_inputs_file_that_repeats_a_key_is_refused_by_the_key_s_name_with_no_receipt() {
    let twin = Twin::new();
    let bench = Bench::new(&twin);
    let mut sources = twin.sources(Summary::Unset);
    added(&bench.path("record.json"), &committed(RECORD));
    let args = owned(&[
        "judge",
        "--inputs",
        &bench.named("in.json"),
        "--record",
        &bench.named("record.json"),
        "--output",
        &bench.named("out.json"),
    ]);
    let placed = |path: &Path, bytes: &[u8]| {
        fs::remove_file(path).expect("the case's own file is removed");
        added(path, bytes);
    };
    for (file, what) in [
        ("record.json", "acceptance record"),
        ("in.json", "inputs file"),
    ] {
        let path = bench.path(file);
        let sound = fs::read_to_string(&path).expect("the sound file reads");
        let parsed = json::parse_unique(&sound).expect("the sound file holds each key once");
        for (text, key) in repeated(&parsed) {
            placed(&path, text.as_bytes());
            let refusal = format!("acceptance: refused: {what} repeats the object key {key}\n");
            assert_eq!(
                ran(twin.root(), &args, &mut sources),
                expect(2, "", refusal.clone()),
                "{file}: {text}"
            );
            assert!(!bench.path("out.json").exists(), "{file}: {text}");
            if file == "record.json" {
                let check = owned(&["check", "--record", &bench.named("record.json")]);
                assert_eq!(
                    ran(twin.root(), &check, &mut sources),
                    expect(2, "", refusal),
                    "check: {text}"
                );
            }
        }
        placed(&path, sound.as_bytes());
    }
    assert_eq!(ran(twin.root(), &args, &mut sources), expect(1, "", ""));
    let receipt = read_receipt(&bench.path("out.json"));
    for (member, file) in [
        ("inputs_sha256", "in.json"),
        ("record_sha256", "record.json"),
    ] {
        let bytes = fs::read(bench.path(file)).expect("the sound file reads");
        assert_eq!(word(at(&receipt, &[member])), hexdigest(&bytes), "{file}");
    }
}

#[test]
fn an_inputs_file_whose_value_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let scratch = laid_out();
    let dir = path_text(&scratch.0);
    let inputs = fs::read_to_string(scratch.0.join("in.json")).expect("the inputs read");
    let padded = padded(&inputs, "revision");
    added(&scratch.0.join("padded.json"), padded.as_bytes());
    added(&scratch.0.join("out.json"), b"earlier\n");
    let args = owned(&[
        "judge",
        "--inputs",
        &format!("{dir}/padded.json"),
        "--output",
        &format!("{dir}/out.json"),
    ]);
    let unpadded = owned(&[
        "judge",
        "--inputs",
        &format!("{dir}/in.json"),
        "--output",
        &format!("{dir}/fitting.json"),
    ]);
    let fitting = ran_within(UNFIT_LIMIT, twin.root(), &unpadded, &mut sources);
    assert_eq!(
        fitting,
        expect(1, "", ""),
        "the inputs file without its padding is judged under the limit"
    );
    let before = listing(&scratch.0);
    let refused = ran_within(UNFIT_LIMIT, twin.root(), &args, &mut sources);
    assert_eq!(refused, expect(2, "", "acceptance: refused: \n"));
    assert_eq!(listing(&scratch.0), before);
    let whole = ran(twin.root(), &args, &mut sources);
    let refusal = "acceptance: refused: inputs file repeats the object key 'revision'\n";
    assert_eq!(
        whole,
        expect(2, "", refusal),
        "with room the reader reaches the end of the padded text, whose padding repeats a key"
    );
    assert_eq!(listing(&scratch.0), before);
}

/// Under a limit that refuses every request of the allocator, the fault a read has just returned
/// for bytes that found no room goes to `refused`. The read made one request, which was refused;
/// the handler asks for no byte, hands the whole line to the stream in one write, flushes once and
/// returns 2, and where the stream takes the line and fails the flush it returns 120. A read fault
/// that held a sentence would take the formatting arm, whose request cannot fail and ends the test
/// executable.
#[test]
fn a_read_that_finds_no_room_reaches_the_refusal_line_with_no_further_request() {
    let scratch = crate::paths::tests::Scratch::new("acceptance-no-room-line");
    let source = crate::hit_gate::test_support::read_of_64(&scratch.0.join("f"));
    let found = crate::hit_gate::test_support::handled_with_no_room(source, |err, fault| {
        super::refused(err, fault)
    });
    assert!(found.marked, "the read's fault is the marked one");
    assert_eq!(found.refused, 1, "the read's refused requests");
    assert_eq!(found.asked, 0, "bytes the handler asked");
    for (name, (exit, stream), expected) in [
        ("flushed", &found.written, 2),
        ("unflushed", &found.unflushed, 120),
    ] {
        assert_eq!(
            (
                *exit,
                std::str::from_utf8(&stream.bytes),
                stream.writes,
                stream.flushes
            ),
            (expected, Ok("acceptance: refused: \n"), 1, 1),
            "{name}"
        );
    }
}

/// An inputs file within the read limit whose bytes find no room under the thread's limit is
/// refused with the line of a failed reservation, exit 2 and nothing on standard output, and the
/// earlier output stays. The file is sparse and one byte longer than the limit. Under the same
/// limit the inputs file of ordinary size is judged, and a sparse file of 1 MiB is read and refused
/// for what it holds, with a sentence.
#[test]
fn an_inputs_file_whose_bytes_find_no_room_is_refused_and_the_earlier_output_stays() {
    let twin = Twin::new();
    let mut sources = twin.sources(Summary::Unset);
    let scratch = laid_out();
    let dir = path_text(&scratch.0);
    added(&scratch.0.join("out.json"), b"earlier\n");
    let judge = |inputs: &str, output: &str| {
        owned(&[
            "judge",
            "--inputs",
            &format!("{dir}/{inputs}"),
            "--output",
            &format!("{dir}/{output}"),
        ])
    };
    let unpadded = judge("in.json", "fitting.json");
    let fitting = ran_within(UNFIT_LIMIT, twin.root(), &unpadded, &mut sources);
    assert_eq!(
        fitting,
        expect(1, "", ""),
        "the inputs file of ordinary size is judged under the limit"
    );
    for (name, len) in [("small.json", 1 << 20), ("sparse.json", UNFIT_LIMIT + 1)] {
        let made = fs::File::create_new(scratch.0.join(name)).expect("the inputs file is made");
        let len = u64::try_from(len).expect("a length fits a u64");
        crate::hit_gate::test_support::sparse(&made, len);
    }
    let before = listing(&scratch.0);
    let small = judge("small.json", "out.json");
    let read = ran_within(UNFIT_LIMIT, twin.root(), &small, &mut sources);
    assert_eq!((read.exit, read.out.as_str()), (2, ""));
    assert!(
        read.err.starts_with("acceptance: refused: inputs file "),
        "a sparse file that fits is read: {}",
        read.err
    );
    let sparse = judge("sparse.json", "out.json");
    let refused = ran_within(UNFIT_LIMIT, twin.root(), &sparse, &mut sources);
    assert_eq!(refused, expect(2, "", "acceptance: refused: \n"));
    assert_eq!(listing(&scratch.0), before);
}
