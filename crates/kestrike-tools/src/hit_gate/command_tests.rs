use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{
    DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink,
};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use super::{
    CHECK_HELP, HELP, JUDGE_HELP, Reads, SCHEDULE_HELP, Unbuffered, command, files_judged,
    judge_using, lane, obligation_ids_using, parse_command, parse_command_unique,
    read_document_using, read_file, reads, render, usage, verdict_exit, write_receipt,
};
use crate::hardware_lane::ENVELOPE;
use crate::heap::{asked, limited};
use crate::hit_gate::run_support::{
    Arranged as Campaign, EPISODE, as_object as members, as_object_mut, at_mut, client_named,
    counts, integer_value as integer, text,
};
use crate::hit_gate::test_support::{
    CANDIDATE, DIGEST, MAIN, REQUESTS, SEED, UNFIT_BUFFER, UNFIT_LIMIT, file, fitting, padded,
    placed_again, repeated, top,
};
use crate::hit_gate::{
    Form, Kind, MANIFEST, OBLIGATIONS, Refusal, admit, campaign_id, campaign_seed, obligation_ids,
    schedule,
};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::{Scratch, names_in};
use crate::python;
use crate::text::Text;

#[path = "command_credit_tests.rs"]
mod credit;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> String {
    string(value)
        .to_str()
        .expect("a recorded text is UTF-8")
        .to_owned()
}

fn row(name: &str) -> &'static Object {
    let row = members(at(members(at(&RECORDED, "rows")), name));
    crate::hit_gate::test_support::replay_support::used("command", name);
    row
}

fn input(name: &str) -> String {
    utf8(at(members(at(&RECORDED, "inputs")), name))
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage and refusal
/// texts.
fn edited(text: &str) -> String {
    items(at(&RECORDED, "edits"))
        .iter()
        .fold(text.to_owned(), |text, edit| {
            let pair = items(edit);
            text.replace(&utf8(&pair[0]), &utf8(&pair[1]))
        })
}

/// `document_text` is the recorded manifest under the steps of the document `name`, written as
/// `json.dumps` writes it; its SHA-256 equals the recorded one.
fn document_text(name: &str) -> String {
    let document = members(at(members(at(&RECORDED, "documents")), name));
    let mut value = json::parse_unique(&input("manifest")).expect("the recorded manifest is JSON");
    edit_document(&mut value, items(at(document, "steps")));
    let text = json::line(&value);
    assert_eq!(
        python::hexdigest(text.as_bytes()),
        utf8(at(document, "sha256")),
        "the document {name} is written as the recorder wrote it"
    );
    text
}

fn edit_document(value: &mut Value, edits: &[Value]) {
    let index = |number: &crate::json::Integer| {
        number
            .to_string()
            .parse::<usize>()
            .expect("an index fits a usize")
    };
    for step in edits {
        let step = items(step);
        let (last, above) = items(&step[1]).split_last().expect("a step names a member");
        let mut place = &mut *value;
        for key in above {
            place = match (place, key) {
                (Value::Object(members), Value::String(key)) => members
                    .get_mut(
                        key.to_str()
                            .expect("a step's path above its member is UTF-8"),
                    )
                    .expect("the step's path stands"),
                (Value::Array(entries), Value::Integer(at)) => {
                    entries.get_mut(index(at)).expect("the step's index stands")
                }
                (other, key) => panic!("a step's path crosses {other:?} at {key:?}"),
            };
        }
        match (utf8(&step[0]).as_str(), place, last) {
            ("set", Value::Object(object), Value::String(key)) => {
                object.insert(key.clone(), step[2].clone())
            }
            ("set", Value::Array(values), Value::Integer(at)) => {
                values[index(at)] = step[2].clone()
            }
            ("delete", Value::Object(object), Value::String(key)) => drop(
                object
                    .remove(key.to_str().expect("a deleted member's key is UTF-8"))
                    .expect("the deleted member stands"),
            ),
            (op, _, key) => panic!("unsupported operation {op} at {key:?}"),
        }
    }
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    let made = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let kind = made
        .metadata()
        .expect("the FIFO's status reads")
        .file_type();
    assert!(kind.is_fifo(), "{}", path.display());
    made.set_permissions(Permissions::from_mode(0o600))
        .expect("the FIFO's mode is set");
}

/// `alone` gives the calling thread a file system context of its own, which holds the thread's umask,
/// working directory and root directory, and sets that context's umask to `mask`.
fn alone(mask: u32) {
    // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its own umask.
    let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
    assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
    // SAFETY: `umask` takes no pointer and sets the mask of the context that `unshare` gave this thread.
    unsafe { libc::umask(mask) };
}

/// `masked` runs `work` on a thread of its own under [`alone`] with `mask` and returns what `work`
/// returns: `work` starts with `mask` as its thread's umask, independent of the test process's umask.
/// A panic of `work` resumes on the caller.
fn masked<T: Send>(mask: u32, work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                alone(mask);
                work()
            })
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// `scratch` makes a scratch directory of mode 0700.
fn scratch(label: &str) -> Scratch {
    masked(0o022, || Scratch::new(label))
}

fn mask_of(row: &Object) -> u32 {
    let mask = match at(row, "mask") {
        Value::Integer(mask) => mask.to_string().parse().expect("a mask fits a u32"),
        other => panic!("a mask, not {other:?}"),
    };
    assert!(mask <= 0o777, "a mask of permission bits, not {mask:o}");
    mask
}

/// `Arranged` holds a row's scratch directory, built from the row's steps under the umask 022, the
/// recorder's own, the
/// name and bytes of each file that a `document`, `catalog`, `repeated` or `utf-16` step wrote, the
/// row's arguments with `{dir}` naming the scratch directory, the row's umask and whether the row runs
/// with the scratch directory as its working directory. `laid` holds the name and bytes of each
/// file a builder laid in the scratch directory beside the receipts of a run it lays whole, and
/// `_holder` is the directory that holds the scratch directory of such an arrangement, with the
/// observer's logs in `observer` beside it, and is none where the scratch directory stands by
/// itself.
struct Arranged {
    scratch: Scratch,
    written: Vec<(String, Vec<u8>)>,
    laid: Vec<(String, Vec<u8>)>,
    args: Vec<OsString>,
    mask: u32,
    cwd: bool,
    _holder: Option<Scratch>,
}

impl Arranged {
    fn of(row: &Object) -> Self {
        let mask = mask_of(row);
        let (scratch, written) = masked(0o022, || Self::built(row));
        let (marker, dir) = (
            Text::from("{dir}"),
            Text::from(scratch.0.to_str().expect("the scratch path is UTF-8")),
        );
        let args = items(at(row, "args"))
            .iter()
            .map(|arg| {
                string(arg)
                    .replace(&marker, &dir)
                    .to_os()
                    .expect("an argument encodes")
            })
            .collect();
        Self {
            scratch,
            written,
            laid: Vec::new(),
            args,
            mask,
            cwd: match row.get("cwd") {
                None => false,
                Some(Value::Bool(cwd)) => *cwd,
                Some(other) => panic!("a row's cwd is a boolean, not {other:?}"),
            },
            _holder: None,
        }
    }

    fn built(row: &Object) -> (Scratch, Vec<(String, Vec<u8>)>) {
        let scratch = Scratch::new("hit-gate-command");
        let dir = scratch.0.to_str().expect("the scratch path is UTF-8");
        assert!(
            !dir.contains('"') && Text::from(dir).repr() == format!("'{dir}'"),
            "the recorded sentences quote the scratch path as it stands"
        );
        let mut written = Vec::new();
        for step in items(at(row, "steps")) {
            let step = items(step);
            let name = utf8(&step[1]);
            assert!(
                matches!(
                    Path::new(&name).components().collect::<Vec<_>>()[..],
                    [Component::Normal(_)]
                ),
                "the step's name {name:?} is one entry of the scratch directory"
            );
            let path = scratch.0.join(&name);
            let kind = utf8(&step[0]);
            let bytes = match kind.as_str() {
                "file" => Some(utf8(&step[2]).into_bytes()),
                "document" => {
                    let source = document_text(&utf8(&step[2]));
                    let source = if let Some(edits) = step.get(3) {
                        let mut document = json::parse_unique(&source).expect("manifest JSON");
                        edit_document(&mut document, items(edits));
                        json::line(&document)
                    } else {
                        source
                    };
                    Some(source.into_bytes())
                }
                "catalog" => Some(input("catalog").into_bytes()),
                "utf-16" => {
                    let mut bytes = vec![0xff, 0xfe];
                    for unit in utf8(&step[2]).encode_utf16() {
                        bytes.extend(unit.to_le_bytes());
                    }
                    Some(bytes)
                }
                "repeated" => {
                    let Value::Integer(times) = &step[3] else {
                        panic!("a repeated step holds a count");
                    };
                    let times: usize = times.to_string().parse().expect("a count fits a usize");
                    let piece = utf8(&step[2]);
                    let length = piece
                        .len()
                        .checked_mul(times)
                        .expect("a length fits a usize");
                    fitting(&path, length);
                    Some(piece.repeat(times).into_bytes())
                }
                "link" => {
                    symlink(utf8(&step[2]).replace("{dir}", dir), &path).expect("the link is made");
                    None
                }
                "fifo" => {
                    fifo(&path);
                    None
                }
                other => panic!("a step of kind {other}"),
            };
            if let Some(bytes) = bytes {
                file(&path, &bytes);
                if kind != "file" {
                    written.push((name, bytes));
                }
            }
        }
        (scratch, written)
    }

    fn dir(&self) -> &str {
        self.scratch.0.to_str().expect("the scratch path is UTF-8")
    }

    /// `under` runs `work` over the row's arguments on a thread under [`alone`] with the row's umask;
    /// for a row with `cwd` the thread's working directory is the scratch directory.
    fn under<T: Send>(&self, work: impl FnOnce(&[OsString]) -> T + Send) -> T {
        masked(self.mask, || {
            if self.cwd {
                std::env::set_current_dir(&self.scratch.0)
                    .expect("the thread enters the scratch directory");
            }
            work(&self.args)
        })
    }

    fn ran(&self, top: &Path) -> Ran {
        self.under(|args| ran_under(top, args, self.dir()))
    }

    /// `after` lists the scratch tree in the recorder's form: each entry's path, kind and detail, and for
    /// a file outside `written` its text in place of the detail's null, then its mode. A file of
    /// `written` stands as `[name, "file", null]` once it holds the bytes and the mode 0600 its step gave.
    /// A file of `laid`, which no recording held, is left out of the list once it holds the bytes
    /// and the mode 0600 it was laid with.
    fn after(&self) -> Value {
        let mut found = Vec::new();
        let mut pending = vec![PathBuf::new()];
        while let Some(below) = pending.pop() {
            for entry in fs::read_dir(self.scratch.0.join(&below)).expect("the directory lists") {
                let name = below.join(entry.expect("the entry lists").file_name());
                let path = self.scratch.0.join(&name);
                let shown = name.to_str().expect("a name is UTF-8").to_owned();
                let status = fs::symlink_metadata(&path).expect("the entry's status reads");
                let kind = status.file_type();
                let mode = status.permissions().mode() & 0o7777;
                let mut entry = vec![Value::String(Text::from(shown.as_str()))];
                if kind.is_symlink() {
                    let target = fs::read_link(&path).expect("the link reads");
                    let target = target
                        .to_str()
                        .expect("a target is UTF-8")
                        .replace(self.dir(), "{dir}");
                    entry.extend([text("link"), text(&target)]);
                } else if kind.is_dir() {
                    pending.push(name.clone());
                    entry.extend([text("dir"), Value::Null]);
                } else if kind.is_fifo() {
                    entry.extend([text("fifo"), Value::Null]);
                } else if let Some((_, bytes)) = self.laid.iter().find(|(name, _)| *name == shown) {
                    assert_eq!(fs::read(&path).expect("the file reads"), *bytes, "{shown}");
                    assert_eq!(mode, 0o600, "{shown}");
                    continue;
                } else if let Some((_, bytes)) =
                    self.written.iter().find(|(name, _)| *name == shown)
                {
                    assert_eq!(fs::read(&path).expect("the file reads"), *bytes, "{shown}");
                    assert_eq!(mode, 0o600, "{shown}");
                    entry.extend([text("file"), Value::Null]);
                } else {
                    let bytes = fs::read(&path).expect("the file reads");
                    let read = Text::from_os(OsStr::from_bytes(&bytes)).to_string();
                    entry.extend([
                        text("file"),
                        text(&read.replace(self.dir(), "{dir}")),
                        integer(u64::from(mode)),
                    ]);
                }
                found.push(entry);
            }
        }
        found.sort_by(|left, right| string(&left[0]).cmp(string(&right[0])));
        Value::Array(found.into_iter().map(Value::Array).collect())
    }
}

fn judge_sha256() -> &'static str {
    judges::digest("hit_gate").expect("the build holds the hit gate's digest")
}

/// `expected` writes the hit gate's build-time digest in place of each `{judge_sha256}` of a recorded
/// text.
fn expected(recorded: &str) -> String {
    recorded.replace("{judge_sha256}", judge_sha256())
}

#[derive(Debug, PartialEq, Eq)]
struct Ran {
    exit: u8,
    out: String,
    err: String,
}

/// `ran_under` runs `command` over `args` with the top `top`, and writes `{dir}` for the scratch path
/// `dir` in its streams. It runs `command` with the thread's limit lifted, so a case that needs a
/// limit calls [`ran_within`].
fn ran_under(top: &Path, args: &[OsString], dir: &str) -> Ran {
    ran_within(usize::MAX, top, args, dir)
}

/// `ran_within` runs `command` alone with `limit` as the thread's limit and reads the streams after
/// `limited` returns.
fn ran_within(limit: usize, top: &Path, args: &[OsString], dir: &str) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = limited(limit, || command(top, args, &mut out, &mut err));
    let shown = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .expect("a stream's text is UTF-8")
            .replace(dir, "{dir}")
    };
    Ran {
        exit,
        out: shown(out),
        err: shown(err),
    }
}

fn recorded_ran(row: &Object) -> Ran {
    let Value::Integer(exit) = at(row, "exit") else {
        panic!("a row records its exit");
    };
    Ran {
        exit: exit.to_string().parse().expect("an exit fits a u8"),
        out: expected(&edited(&utf8(at(row, "stdout")))),
        err: expected(&edited(&utf8(at(row, "stderr")))),
    }
}

fn recorded_after(row: &Object) -> Value {
    let entries = items(at(row, "after")).iter().map(|entry| {
        let mut entry = items(entry).to_vec();
        if let [_, Value::String(kind), Value::String(read), ..] = &mut entry[..]
            && kind.to_str() == Some("file")
        {
            *read = Text::from(expected(&read.to_string()));
        }
        Value::Array(entry)
    });
    Value::Array(entries.collect())
}

fn arranged_ran(row: &Object) -> (Arranged, Ran) {
    let arranged = Arranged::of(row);
    let found = arranged.ran(&top());
    (arranged, found)
}

fn compare_replay(found: &Ran, after: &Value, row: &Object) -> Result<(), String> {
    let expected = recorded_ran(row);
    if *found != expected {
        return Err(format!(
            "command outcome: expected {expected:?}, found {found:?}"
        ));
    }
    let expected = recorded_after(row);
    if *after != expected {
        return Err(format!(
            "scratch after command: expected {expected:?}, found {after:?}"
        ));
    }
    Ok(())
}

fn held(name: &str) -> Ran {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    compare_replay(&found, &arranged.after(), row)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    found
}

#[test]
fn changing_the_recorded_verdict_fails_command_replay() {
    let expected = row("a receipt on standard output");
    let (arranged, found) = arranged_ran(expected);
    let after = arranged.after();
    assert_eq!(compare_replay(&found, &after, expected), Ok(()));
    let mut altered = expected.clone();
    let output = utf8(at(expected, "stdout"));
    let verdict = r#""verdict": "handoff""#;
    assert_eq!(output.matches(verdict).count(), 1);
    altered.insert(
        "stdout",
        text(&output.replace(verdict, r#""verdict": "pass""#)),
    );
    let error =
        compare_replay(&found, &after, &altered).expect_err("the changed verdict must fail");
    assert!(error.starts_with("command outcome:"), "{error}");
}

/// `held_to` runs the row `name` and holds its exit, standard output and scratch tree to the recorded
/// ones, its standard error to the recorded one up to the first `split`, and its standard error whole
/// to `own`, the entry's line with `{dir}` for the scratch path.
fn held_to(name: &str, split: &str, own: &str) {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    let recorded = recorded_ran(row);
    assert_eq!(
        (found.exit, &found.out),
        (recorded.exit, &recorded.out),
        "{name}"
    );
    let head = |err: &str| {
        err.split_once(split)
            .unwrap_or_else(|| panic!("{name}: {err:?} holds {split:?}"))
            .0
            .to_owned()
    };
    assert_eq!(head(&found.err), head(&recorded.err), "{name}");
    assert_eq!(found.err, own, "{name}");
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
}

/// `apart` runs the row `name`, whose outcome is a stated difference, holds its scratch tree to the
/// recorded one and returns the entry's outcome beside the recorded script's.
fn apart(name: &str) -> (Ran, Ran) {
    let row = row(name);
    let (arranged, found) = arranged_ran(row);
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
    (found, recorded_ran(row))
}

/// The road by which a recorded row of a campaign is judged. On `Library` the recording's own
/// inputs, whose receipts stand alone, go to the library's judgment of the decoded receipts
/// with the command's decoder, where the recording's rule still stands. On `Entry` the
/// arrangement goes to the tool's entry, which holds each run to its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Road {
    Library,
    Entry,
}

const ROADS: [Road; 2] = [Road::Library, Road::Entry];

impl Road {
    fn ran(self, arranged: &Arranged) -> Ran {
        match self {
            Self::Library => library_ran(arranged),
            Self::Entry => ran_at_tool_entry(arranged),
        }
    }
}

/// `library_ran` judges the campaign of `arranged`, whose arguments are those of the command
/// `judge`, as that command does but for the files of a run: it reads the manifest, the catalog
/// and the campaign with the command's decoder and judges through [`judge_using`] with the
/// command's lane and [`Reads::decoded`], the library's judgment of the decoded receipts. It
/// gives the command's exit for the receipt's verdict and the receipt's text on standard output,
/// or, where the arguments name an `--output`, writes the text there; a refusal is the command's
/// line and the exit 2.
fn library_ran(arranged: &Arranged) -> Ran {
    let named = |args: &[OsString], option: &str| {
        let at = args.iter().position(|arg| arg == option);
        at.map(|at| PathBuf::from(&args[at + 1]))
    };
    let judged = |args: &[OsString]| -> Result<(String, u8), Refusal> {
        let file = |option: &str| named(args, option).expect("the arrangement names the file");
        let (document, digest) =
            read_document_using(&file("--manifest"), Form::Text, parse_command)?;
        let ids = obligation_ids_using(&file("--obligations"), Form::Text, parse_command)?;
        let path = file("--campaign");
        let data = read_file(&path, Form::Text, &Text::from("campaign"), None)?;
        let what = crate::text::text!("campaign ", path.as_path());
        let campaign = parse_command_unique(&data, &what)?;
        let receipt = judge_using(
            &document,
            &Text::from(digest),
            &ids,
            &campaign,
            (&lane, Reads::decoded(parse_command)),
            Some(&Text::from(python::hexdigest(&data))),
            &Text::from(judge_sha256()),
        )?;
        let (text, exit) = (render(&receipt)?, verdict_exit(&receipt));
        match named(args, "--output") {
            Some(output) => {
                write_receipt(&output, &text)?;
                Ok((String::new(), exit))
            }
            None => Ok((text, exit)),
        }
    };
    let (exit, out, err) = match arranged.under(judged) {
        Ok((out, exit)) => (exit, out, String::new()),
        Err(refusal) => (2, String::new(), format!("hit-gate: refused: {refusal}\n")),
    };
    let shown = |text: String| text.replace(arranged.dir(), "{dir}");
    Ran {
        exit,
        out: shown(out),
        err: shown(err),
    }
}

const ENTRY_DIR: &str = "KESTRIKE_HIT_GATE_ENTRY_DIR";
const ENTRY_ARGS: [&str; 3] = [
    "--exact",
    "hit_gate::command::tests::role_at_the_tool_entry",
    "--nocapture",
];

fn ran_at_tool_entry(arranged: &Arranged) -> Ran {
    let streams = scratch("hit-gate-entry-streams");
    let mut child = Command::new(std::env::current_exe().expect("the test executable is named"));
    child.args(ENTRY_ARGS).env(ENTRY_DIR, &streams.0).env(
        "KESTRIKE_HIT_GATE_ARG_COUNT",
        arranged.args.len().to_string(),
    );
    for (index, arg) in arranged.args.iter().enumerate() {
        child.env(format!("KESTRIKE_HIT_GATE_ARG_{index}"), arg);
    }
    if arranged.cwd {
        child.current_dir(&arranged.scratch.0);
    }
    let output = masked(arranged.mask, || {
        crate::restart::bounded(child, Duration::from_secs(300))
    });
    let exit = output
        .status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or_else(|| panic!("tool had no exit code: {output:?}"));
    let read = |name| {
        fs::read_to_string(streams.0.join(name))
            .unwrap_or_else(|error| {
                panic!("{name} was not captured: {error}; child reported {output:?}")
            })
            .replace(arranged.dir(), "{dir}")
    };
    Ran {
        exit,
        out: read("stdout"),
        err: read("stderr"),
    }
}

#[test]
fn role_at_the_tool_entry() {
    if std::env::args().skip(1).ne(ENTRY_ARGS) {
        return;
    }
    let Some(dir) = std::env::var_os(ENTRY_DIR) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let count: usize = std::env::var("KESTRIKE_HIT_GATE_ARG_COUNT")
        .expect("the count is set")
        .parse()
        .expect("the count is numeric");
    assert!(count <= 64, "the test's argument list is bounded");
    let args: Vec<OsString> = (0..count)
        .map(|index| {
            std::env::var_os(format!("KESTRIKE_HIT_GATE_ARG_{index}"))
                .expect("each argument is set")
        })
        .collect();
    for (name, descriptor) in [
        ("stdout", libc::STDOUT_FILENO),
        ("stderr", libc::STDERR_FILENO),
    ] {
        let capture = File::create_new(dir.join(name)).expect("the capture is created");
        // SAFETY: The capture is open across dup2. Only this child's test writes the descriptors.
        assert_eq!(
            unsafe { libc::dup2(capture.as_raw_fd(), descriptor) },
            descriptor
        );
    }
    let entry = crate::tools::entry("hit-gate").expect("the tool is registered");
    std::process::exit(i32::from(entry(&top(), &args)));
}

#[test]
fn the_registered_command_replays_a_receipt_write_and_a_refusal() {
    for name in [
        "a receipt over an earlier one under the mask 022",
        "equal revisions",
    ] {
        let expected = row(name);
        let arranged = Arranged::of(expected);
        let found = ran_at_tool_entry(&arranged);
        assert_eq!(
            compare_replay(&found, &arranged.after(), expected),
            Ok(()),
            "{name}"
        );
    }
}

#[test]
fn qualification_refusals_reach_the_registered_check_command() {
    let fixture = json::parse_unique(include_str!("command_qualification_recorded.json"))
        .expect("the qualification command recording has unique keys");
    let fixture = members(&fixture);
    let rows = members(at(fixture, "rows"));
    assert_eq!(
        rows.iter().count(),
        49,
        "one passing row and 48 refusal rows"
    );
    let base = json::parse_unique(&document_text("filled")).expect("the base manifest is JSON");
    assert_eq!(
        python::hexdigest(json::text(&base).as_bytes()),
        utf8(at(members(at(fixture, "recorded")), "manifest_sha256"))
    );
    let template = row("check over the filled manifest");
    for (name, expected) in rows.iter() {
        let name = name.to_str().expect("a row name is UTF-8");
        let expected = members(expected);
        let mut manifest = base.clone();
        edit_document(&mut manifest, items(at(expected, "edits")));
        let mut setup = template.clone();
        let mut steps = items(at(template, "steps")).to_vec();
        let [manifest_step, catalog_step] = &mut steps[..] else {
            panic!("a check row writes its manifest and catalog");
        };
        assert_eq!(items(manifest_step)[1], text("manifest.json"));
        assert_eq!(items(catalog_step)[1], text("catalog.json"));
        *manifest_step = Value::Array(vec![
            text("file"),
            text("manifest.json"),
            text(&json::text(&manifest)),
        ]);
        setup.insert("steps", Value::Array(steps));
        let arrange = Arranged::of(&setup);
        let before = arrange.after();
        let found = ran_at_tool_entry(&arrange);
        assert_eq!(found, recorded_ran(expected), "{name}");
        assert_eq!(
            arrange.after(),
            before,
            "{name}: the input tree stays unchanged"
        );
        assert_eq!(found.exit, if name == "clean" { 0 } else { 2 }, "{name}");
        crate::hit_gate::test_support::replay_support::used("qualification through command", name);
    }
}

#[test]
fn each_safety_gap_through_the_command_adds_one_campaign_reason() {
    let fixture = json::parse_unique(include_str!("command_safety_recorded.json"))
        .expect("the safety command recording has unique keys");
    let rows = members(at(members(&fixture), "rows"));
    let template = row("a receipt on standard output");
    let clean = at(members(at(rows, "clean")), "reasons");
    assert_eq!(items(clean), [text("no predeclared protocol")]);
    for name in [
        "clean",
        "no resources",
        "manifest",
        "tag",
        "owner",
        "budget",
        "deadline",
        "teardown on failure",
        "id record",
        "resource tags",
        "preexisting",
        "standing",
        "teardown set",
        "residue",
    ] {
        let expected = members(at(rows, name));
        let campaign = at(expected, "campaign");
        let mut setup = template.clone();
        let mut steps = items(at(template, "steps")).to_vec();
        let [manifest, catalog, campaign_step] = &mut steps[..] else {
            panic!("a judge row writes its manifest, catalog and campaign");
        };
        assert_eq!(items(manifest)[1], text("manifest.json"));
        *manifest = Value::Array(vec![
            text("file"),
            text("manifest.json"),
            text(&input("manifest")),
        ]);
        assert_eq!(items(catalog)[1], text("catalog.json"));
        assert_eq!(items(campaign_step)[1], text("campaign.json"));
        *campaign_step = Value::Array(vec![text("file"), text("campaign.json"), campaign.clone()]);
        setup.insert("steps", Value::Array(steps));
        let arranged = Arranged::of(&setup);
        let before = arranged.after();
        let found = ran_at_tool_entry(&arranged);
        assert_eq!(
            integer(u64::from(found.exit)),
            *at(expected, "exit"),
            "{name}"
        );
        assert_eq!(found.err, utf8(at(expected, "stderr")), "{name}");
        assert_eq!(
            arranged.after(),
            before,
            "{name}: the input tree stays unchanged"
        );
        let receipt = json::parse_unique(&found.out).expect("judge prints a receipt");
        let actual = members(&receipt);
        assert_eq!(at(actual, "judge_sha256"), &text(judge_sha256()), "{name}");
        assert_eq!(at(actual, "reasons"), at(expected, "reasons"), "{name}");
        let reasons = items(at(actual, "reasons"));
        let allowed = matches!(name, "clean" | "no resources");
        assert_eq!(reasons.len(), if allowed { 1 } else { 2 }, "{name}");
        assert_eq!(&reasons[..1], items(clean), "{name}");
        let normalized = found.out.replace(
            &format!(r#""judge_sha256": "{}""#, judge_sha256()),
            r#""judge_sha256": "{judge_sha256}""#,
        );
        assert_eq!(
            python::hexdigest(normalized.as_bytes()),
            utf8(at(expected, "stdout_sha256")),
            "{name}"
        );
        crate::hit_gate::test_support::replay_support::used("safety through command", name);
    }
}

fn object_of(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// The recorded document's header names the SHA-256 of three scripts the recorder read at
/// `recorded.commit`: `scripts/hit-gate.py`, `scripts/hardware-lane.py` and
/// `scripts/reproduce-test.py`. The rows record the whole `scripts/hit-gate.py` of that commit, and the
/// case holds that script's recorded digest to `recorded.judge_sha256`, each digest to 64 lowercase
/// hexadecimal digits and `recorded.checked` to list each script, all from the recorded document.
/// A change of `scripts/hardware-lane.py` reaches each row that reads a manifest, through the manifest
/// check, and each judge row whose campaign names lane receipts, through the lane's judgment; a change
/// of `scripts/reproduce-test.py` reaches the rows that read a manifest, through the machine identity
/// lines the manifest check reads. Where the Rust port follows such a change and a row moves, the
/// same change regenerates the rows in a checkout of commit
/// `03158855b88a152aed10f333d5d8ad9be557997f`, the last to hold the whole `scripts/hit-gate.py`,
/// with the changed script committed on top: from that checkout's root, with Python 3.9.25 and a
/// `TMPDIR` outside the checkout, run `python3 -I -B -c "$RECORDER" "$RECORDER"`, where `RECORDER`
/// holds the text of `recorded.command`, save stdout to a separate file and replace the document with
/// that file once the program exits 0. A regenerated header's `recorded.commit` names a commit of that
/// scratch checkout, made from `03158855b` and the changed script's blob. The recorder takes
/// `inputs.catalog` from `verification/obligations.json` of that checkout.
#[test]
fn the_recorded_document_names_its_three_scripts_by_digest_and_its_judge_is_the_gates_script() {
    let recorded = members(at(&RECORDED, "recorded"));
    let checked: Vec<String> = items(at(recorded, "checked")).iter().map(utf8).collect();
    let held = members(at(recorded, "scripts"));
    let names: Vec<String> = held.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        names,
        [
            "scripts/hardware-lane.py",
            "scripts/hit-gate.py",
            "scripts/reproduce-test.py"
        ]
    );
    assert!(!utf8(at(recorded, "command")).is_empty());
    for (name, digest) in held.iter() {
        let name = name.to_string();
        assert!(checked.contains(&name), "{checked:?}");
        assert!(crate::hit_gate::DIGEST.fullmatch(string(digest)), "{name}");
    }
    assert_eq!(
        at(held, "scripts/hit-gate.py"),
        at(recorded, "judge_sha256")
    );
}

/// The profiles the committed manifest gained since the rows were recorded, each by its id. The
/// recorded rows hold the manifest as it stood at their recording: they replay none of these
/// profiles, whose own evidence is the hardware lane's comparison of the registry's rows with the
/// profiles' cases. A profile enters this list with the change that adds it to the manifest, and
/// leaves it when the rows are recorded again over a manifest that holds it. One recorded value
/// follows the committed manifest and not the recorded one: the receipt's `manifest_sha256` in the
/// `stdout` of the row `judge over the committed manifest in place`, which runs over the committed
/// file. The change that adds a profile here also writes that file's SHA-256 there, and so does the
/// change that adds [`INPUT_ADDED_SINCE_THE_RECORDING`] to a case.
const ADDED_SINCE_THE_RECORDING: [&str; 7] = [
    "ena-failed-start",
    "spdk-grant-shape",
    "page-pin",
    "owner-supervised",
    "owner-supervised-sigkill",
    "hosted-client-containment",
    "end-to-end",
];

/// The input that cases of the committed manifest gained since the rows were recorded: the name
/// under which the fault controller hands a fault case its volume. The recorded rows replay none of
/// the cases that gained it.
const INPUT_ADDED_SINCE_THE_RECORDING: &str = "KESTRIKE_FIS_EXPECTED_VOLUME";

/// The cases that gained [`INPUT_ADDED_SINCE_THE_RECORDING`], each by its id: the one case of the
/// profile `fis-read`, of `fis-write` and of `fis-stop`.
const CASES_OF_THE_ADDED_INPUT: [&str; 3] = [
    "storage::device::spdk::hardware_tests::a_read_under_an_injected_fault_reports_its_timeout_and_ends_exact_at_its_late_terminal",
    "storage::device::spdk::hardware_tests::a_write_under_an_injected_fault_reports_its_timeout_and_reads_back_exact",
    "storage::device::spdk::hardware_tests::a_stop_under_an_injected_fault_with_a_read_outstanding_is_proven_or_holds_custody",
];

/// The platform row whose envelope the committed manifest declares where the recorded manifest
/// holds every field of it `null`, by its name. The recorded rows replay over the recorded
/// manifest, and the rows over the committed manifest in place read no envelope, so none of
/// them reads a declared value. The change that writes a value of the envelope also writes the
/// committed file's SHA-256 into the `stdout` that [`ADDED_SINCE_THE_RECORDING`] names.
const ROW_DECLARED_SINCE_THE_RECORDING: &str = "x86_64-nitro-ebs";

/// The profile that the committed manifest reads `pending` on
/// [`ROW_DECLARED_SINCE_THE_RECORDING`] where the recorded manifest reads it `runs`. No recorded
/// row runs the profile or lists its disposition.
const PENDING_SINCE_THE_RECORDING: &str = "prerequisites";

/// `manifest` with its one line that starts with `opening` replaced by `cut` of that line.
///
/// # Panics
///
/// Where no line of `manifest` starts with `opening`, or more than one does.
fn with_line(manifest: &str, opening: &str, cut: impl FnOnce(&str) -> String) -> String {
    let lines: Vec<&str> = manifest.split_inclusive('\n').collect();
    let opened: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].starts_with(opening))
        .collect();
    assert_eq!(
        opened.len(),
        1,
        "the manifest holds one line that starts with {opening}"
    );
    let cut = cut(lines[opened[0]]);
    let ahead = lines[..opened[0]].iter().copied();
    let behind = lines[opened[0] + 1..].iter().copied();
    ahead.chain([cut.as_str()]).chain(behind).collect()
}

/// `manifest` with every field of the envelope of the platform row `row` written as `null`: the
/// row's line up to its envelope, the envelope's keys in their order, and the line's end. The
/// comparison with the recorded manifest then holds the row's other members and the envelope's
/// keys.
///
/// # Panics
///
/// Where `manifest` holds no line of such a row, or two, or the line does not end with the row's
/// envelope, a JSON object, ahead of a further row.
fn without_envelope_values(manifest: &str, row: &str) -> String {
    with_line(manifest, &format!("    \"{row}\": {{"), |line| {
        let (ahead, envelope) = line
            .split_once(", \"envelope\": ")
            .unwrap_or_else(|| panic!("the platform row {row} holds an envelope"));
        let envelope = envelope.strip_suffix("},\n").unwrap_or_else(|| {
            panic!("the envelope of {row} ends the row's line, ahead of a further row")
        });
        let envelope = json::parse_unique(envelope).expect("the row's envelope is JSON");
        let fields: Vec<String> = members(&envelope)
            .iter()
            .map(|(field, _)| format!("\"{field}\": null"))
            .collect();
        format!("{ahead}, \"envelope\": {{{}}}}},\n", fields.join(", "))
    })
}

/// `manifest` with the disposition `pending` of the profile `profile` on the platform row `row`
/// written as `runs`, on the line that opens the profile, where that row's disposition stands
/// first.
///
/// # Panics
///
/// Where `manifest` holds no line that opens such a profile with that row first, or two, or the
/// row's disposition there is not `pending`.
fn with_pending_as_runs(manifest: &str, profile: &str, row: &str) -> String {
    let opening = format!("    \"{profile}\": {{\"platforms\": {{\"{row}\": ");
    with_line(manifest, &opening, |line| {
        let pending = format!("{opening}\"pending\", ");
        assert!(
            line.starts_with(&pending),
            "the profile {profile} reads pending on the row {row}"
        );
        line.replacen(&pending, &format!("{opening}\"runs\", "), 1)
    })
}

/// `manifest` with [`INPUT_ADDED_SINCE_THE_RECORDING`] taken out of the line of the case `id`,
/// where it stands once: as the member that follows `KESTRIKE_FIS_DEADLINE_SECONDS` and ends a
/// list, which the comparison with the recorded manifest then holds to the case's `inputs`.
///
/// # Panics
///
/// Where `manifest` holds no line of such a case, or two, or the line holds the name otherwise than
/// once in that place.
fn without_added_input(manifest: &str, id: &str) -> String {
    let opening = format!("        {{\"id\": \"{id}\", ");
    let last = "\"KESTRIKE_FIS_DEADLINE_SECONDS\"";
    let added = format!("{last}, \"{INPUT_ADDED_SINCE_THE_RECORDING}\"]");
    let lines: Vec<&str> = manifest.split_inclusive('\n').collect();
    let declared: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].starts_with(&opening))
        .collect();
    assert_eq!(declared.len(), 1, "the manifest holds the case {id} once");
    let line = lines[declared[0]];
    assert_eq!(
        (
            line.matches(&added).count(),
            line.matches(INPUT_ADDED_SINCE_THE_RECORDING).count()
        ),
        (1, 1),
        "the case {id} names {INPUT_ADDED_SINCE_THE_RECORDING} once, as the last of a list"
    );
    let cut = line.replacen(&added, &format!("{last}]"), 1);
    let ahead = lines[..declared[0]].iter().copied();
    let behind = lines[declared[0] + 1..].iter().copied();
    ahead.chain([cut.as_str()]).chain(behind).collect()
}

/// `manifest` with the lines of the profile `id` taken out: the line that opens it at the profiles'
/// indent, the lines of its roles below, and the line that closes it.
///
/// # Panics
///
/// Where `manifest` holds no such profile, or holds it twice, or no line `    }},` follows the line
/// that opens it.
fn without_profile(manifest: &str, id: &str) -> String {
    let opening = format!("    \"{id}\": {{");
    let lines: Vec<&str> = manifest.split_inclusive('\n').collect();
    let opened: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].starts_with(&opening))
        .collect();
    assert_eq!(opened.len(), 1, "the manifest holds the profile {id} once");
    let closed = (opened[0] + 1..lines.len())
        .find(|&at| lines[at] == "    }},\n")
        .unwrap_or_else(|| panic!("the profile {id} is closed ahead of another profile"));
    let kept = lines[..opened[0]].iter().chain(&lines[closed + 1..]);
    kept.copied().collect()
}

/// The cases a profile of the recording gained since the rows were recorded, each by its id. The
/// recorded rows run none of them: their evidence is the hardware lane's comparison of the
/// registry's rows with the profiles' cases. A case enters this list with the change that adds
/// it to a profile the recording holds, and leaves it when the rows are recorded again over a
/// manifest that holds it. Such a change also writes the committed manifest's SHA-256 into the
/// row that the list of profiles above names.
const CASES_ADDED_SINCE_THE_RECORDING: [&str; 2] = [
    "storage::device::arena_tests::native_hugepage_arena_is_absent_from_a_forked_copy_and_keeps_its_frames",
    "storage::device::arena_tests::native_hugepage_refused_fork_advice_returns_every_page_to_the_pool",
];

/// `manifest` with the one line of the case `id` taken out: the line that opens at the cases'
/// indent with the case's `id` member and holds that one case whole, with at most the comma that
/// parts it from the next case behind it. A line with no such comma ends its role's list, and the
/// comma that ends the line above leaves with it, so what remains is the list as it stood without
/// the case.
///
/// # Panics
///
/// Where `manifest` holds no such line, or holds it twice, or the line holds anything beside that
/// one case and its comma: a second case on the line would leave with it and reach no comparison
/// with the recorded manifest. Where the case ends a list and the line above ends with no comma,
/// as the line that opens a role does: a role's one case leaves no list that stood without it.
fn without_case(manifest: &str, id: &str) -> String {
    let opening = format!("        {{\"id\": \"{id}\", ");
    let lines: Vec<&str> = manifest.split_inclusive('\n').collect();
    let declared: Vec<usize> = (0..lines.len())
        .filter(|&place| lines[place].starts_with(&opening))
        .collect();
    assert_eq!(
        declared.len(),
        1,
        "the manifest holds the case {id} on one line"
    );
    let place = declared[0];
    let line = lines[place].trim_end_matches('\n');
    let (case, ends_its_list) = match line.strip_suffix(',') {
        Some(case) => (case, false),
        None => (line, true),
    };
    assert!(
        matches!(json::parse_unique(case), Ok(Value::Object(_))),
        "the line of the case {id} holds that one case and no more: {line}"
    );
    let ahead = lines[..place].concat();
    let behind = lines[place + 1..].concat();
    if !ends_its_list {
        return ahead + &behind;
    }
    let ahead = ahead.strip_suffix(",\n").unwrap_or_else(|| {
        panic!("the case {id} ends a list behind another case, whose line ends with a comma")
    });
    format!("{ahead}\n{behind}")
}

/// [`without_case`] gives back a role's list byte for byte as it stood without the case: the
/// case's line alone where another case follows it, and with it the comma of the line above where
/// the case ends the list. Two cases added one behind the other leave in either order.
#[test]
fn a_case_taken_out_leaves_its_roles_list_as_it_stood() {
    let role = |ids: &[&str]| {
        let cases: Vec<String> = ids
            .iter()
            .map(|id| format!("        {{\"id\": \"{id}\", \"expected\": 1}}"))
            .collect();
        format!(
            "      \"host\": {{\"cases\": [\n{}\n      ]}}\n",
            cases.join(",\n")
        )
    };
    let stood = role(&["first", "second"]);
    let between = role(&["first", "added", "second"]);
    assert_eq!(without_case(&between, "added"), stood);
    let behind = role(&["first", "second", "added"]);
    assert_eq!(without_case(&behind, "added"), stood);
    let two = role(&["first", "second", "added", "last"]);
    assert_eq!(without_case(&without_case(&two, "added"), "last"), stood);
    assert_eq!(without_case(&without_case(&two, "last"), "added"), stood);
}

/// A line that holds a listed case and a second case behind it fails [`without_case`]. Taken out
/// whole, the line would carry the second case past the comparison with the recorded manifest,
/// also where another role names that case on a line of its own.
#[test]
#[should_panic(expected = "holds that one case and no more")]
fn a_second_case_on_the_line_of_a_listed_case_is_refused() {
    let manifest = concat!(
        "      \"host\": {\"cases\": [\n",
        "        {\"id\": \"listed\", \"expected\": 1}, {\"id\": \"other\", \"expected\": 1},\n",
        "        {\"id\": \"kept\", \"expected\": 1}\n",
        "      ]},\n",
        "      \"owner\": {\"cases\": [\n",
        "        {\"id\": \"other\", \"expected\": 1}\n",
        "      ]}\n",
    );
    without_case(manifest, "listed");
}

#[test]
fn the_committed_manifest_checks_and_judges_no_pass() {
    let committed = fs::read_to_string(top().join(MANIFEST)).expect("the committed manifest reads");
    assert_eq!(
        committed.matches(INPUT_ADDED_SINCE_THE_RECORDING).count(),
        CASES_OF_THE_ADDED_INPUT.len(),
        "the committed manifest names {INPUT_ADDED_SINCE_THE_RECORDING} on the cases of \
         CASES_OF_THE_ADDED_INPUT and nowhere else"
    );
    let recorded = CASES_OF_THE_ADDED_INPUT
        .iter()
        .fold(committed.clone(), |text, id| without_added_input(&text, id));
    let recorded = ADDED_SINCE_THE_RECORDING
        .iter()
        .fold(recorded, |text, id| without_profile(&text, id));
    let recorded = without_envelope_values(&recorded, ROW_DECLARED_SINCE_THE_RECORDING);
    let recorded = with_pending_as_runs(
        &recorded,
        PENDING_SINCE_THE_RECORDING,
        ROW_DECLARED_SINCE_THE_RECORDING,
    );
    let recorded = CASES_ADDED_SINCE_THE_RECORDING
        .iter()
        .fold(recorded, |text, id| without_case(&text, id));
    assert!(
        recorded == input("manifest"),
        "the committed manifest, with exactly the profiles of ADDED_SINCE_THE_RECORDING, the input \
         KESTRIKE_FIS_EXPECTED_VOLUME of the cases of CASES_OF_THE_ADDED_INPUT and the cases of \
         CASES_ADDED_SINCE_THE_RECORDING taken out, with every envelope field of the row of \
         ROW_DECLARED_SINCE_THE_RECORDING written as null and with the profile of \
         PENDING_SINCE_THE_RECORDING read runs on that row, is the recorded one; where it changes \
         otherwise, the rows are recorded again in a checkout of \
         commit 03158855b88a152aed10f333d5d8ad9be557997f, the last to hold the whole \
         scripts/hit-gate.py, with the changed manifest committed on top. The recorded rows replay \
         none of the listed profiles and run none of the listed cases, and read no value of that \
         envelope and not that disposition"
    );
    let manifest = json::parse_unique(&committed).expect("the committed manifest is JSON");
    // The lines taken out end at a line's spelling, so the profiles' names are held as well: a
    // profile that the list does not name fails here though the cut above took its lines too.
    let names = |document: &Value| -> Vec<String> {
        let profiles = members(at(members(document), "profiles"));
        profiles.iter().map(|(name, _)| name.to_string()).collect()
    };
    let kept: Vec<String> = names(&manifest)
        .into_iter()
        .filter(|name| !ADDED_SINCE_THE_RECORDING.contains(&name.as_str()))
        .collect();
    let recording = json::parse_unique(&input("manifest")).expect("the recorded manifest is JSON");
    assert_eq!(
        kept,
        names(&recording),
        "the committed profiles, less those of ADDED_SINCE_THE_RECORDING, are the recorded \
         profiles in order"
    );
    let catalog = scratch("hit-gate-catalog");
    file(&catalog.0.join("catalog.json"), input("catalog").as_bytes());
    let qualification = members(at(members(&manifest), "qualification"));
    let obligation = at(members(at(qualification, "preservation")), "obligation");
    for path in [catalog.0.join("catalog.json"), top().join(OBLIGATIONS)] {
        let ids = obligation_ids(&path, Form::Text).expect("the catalog gives its ids");
        assert!(
            ids.contains(obligation).expect("the obligation is a text"),
            "{}: the catalog holds the preservation's obligation",
            path.display()
        );
    }
    let checked = held("check over the committed manifest in place");
    let open = json::parse_unique(&checked.out).expect("check prints JSON");
    let open = members(&open);
    assert!(
        items(at(open, "open")).contains(&text("the workload manifest declares no offered_rate"))
    );
    let judged = row("judge over the committed manifest in place");
    let over = Arranged::of(judged);
    assert_eq!(
        ran_at_tool_entry(&over),
        number_refusal("campaign {dir}/campaign.json")
    );
    assert_eq!(over.after(), recorded_after(judged));
    let campaign = utf8(&items(&items(at(judged, "steps"))[0])[2]);
    let long_budget = format!(r#""budget_usd": 1{},"#, "0".repeat(400));
    let bounded_budget = format!(r#""budget_usd": 1{},"#, "0".repeat(63));
    assert_eq!(campaign.matches(&long_budget).count(), 1);
    let control = campaign.replacen(&long_budget, &bounded_budget, 1);
    let arranged = replaced_inputs(judged, &[("campaign.json", &control)]);
    let before = arranged.after();
    let found = ran_at_tool_entry(&arranged);
    assert_eq!(arranged.after(), before);
    let mut reference = recorded_ran(judged);
    assert_eq!(reference.exit, 1);
    let long_hash = python::hexdigest(campaign.as_bytes());
    let bounded_hash = python::hexdigest(control.as_bytes());
    let field = format!(r#""campaign_sha256": "{long_hash}""#);
    assert_eq!(reference.out.matches(&field).count(), 1);
    reference.out = reference.out.replacen(
        &field,
        &format!(r#""campaign_sha256": "{bounded_hash}""#),
        1,
    );
    assert_eq!(found, reference);
    let receipt = json::parse_unique(&found.out).expect("the receipt is JSON");
    assert_eq!(*at(members(&receipt), "verdict"), text("handoff"));
    for name in [
        "a campaign of an empty list over the committed manifest in place",
        "a campaign of a run whose block is true over the committed manifest in place",
    ] {
        assert_eq!(held(name).exit, 2, "{name}");
    }
    held_to(
        "a campaign of an open brace over the committed manifest in place",
        "is not JSON: ",
        "hit-gate: refused: campaign {dir}/campaign.json is not JSON: expected a key at byte 1\n",
    );
    held_to(
        "a campaign of 100000 open brackets over the committed manifest in place",
        "is not JSON: ",
        "hit-gate: refused: campaign {dir}/campaign.json is not JSON: nesting deeper than 900 levels\n",
    );
    let scheduled = held("schedule over the committed manifest in place");
    assert_eq!(scheduled.exit, 2, "an undeclared protocol has no schedule");
}

/// `printed_schedule` is the text `schedule` prints for the cell request-weighted, idle, 0 of the
/// document `filled` under the revisions `main` and [`CANDIDATE`]: the campaign line and one line per
/// position, built from the judge's own seed, id and order.
fn printed_schedule(main: &str) -> String {
    let filled = document_text("filled");
    let digest = Text::from(python::hexdigest(filled.as_bytes()));
    let seed = campaign_seed(&digest, &Text::from(main), &Text::from(CANDIDATE))
        .expect("the seed's key is UTF-8");
    let head = object_of(vec![
        ("campaign", text(&campaign_id(seed))),
        ("seed", integer(seed)),
    ]);
    let filled = json::parse_unique(&filled).expect("the document is JSON");
    let counts = counts(members(at(members(&filled), "qualification")));
    let cell = [
        &Text::from("request-weighted"),
        &Text::from("idle"),
        &Text::from("0"),
    ];
    let positions =
        schedule(&Text::from(seed.to_string()), cell, counts).expect("the key is UTF-8");
    assert_eq!(positions.len(), 16);
    let mut expected = vec![head];
    expected.extend(positions.iter().map(|position| {
        object_of(vec![
            ("block", integer(position.block)),
            ("slot", integer(u64::from(position.slot))),
            ("repeat", integer(u64::from(position.repeat))),
            ("arm", text(position.arm.name())),
            ("null", Value::Bool(position.null)),
        ])
    }));
    expected
        .iter()
        .map(|line| json::line(line) + "\n")
        .collect()
}

#[test]
fn the_schedule_command_prints_the_judges_campaign_seed_and_order() {
    let found = held("the schedule of the filled manifest");
    assert_eq!(
        found.out,
        printed_schedule(MAIN),
        "each line's keys stand in the printed order"
    );
    for name in ["equal revisions", "an undeclared cell"] {
        let refused = held(name);
        assert_eq!((refused.exit, refused.out.as_str()), (2, ""), "{name}");
    }
}

const ROLE: &str = "KESTRIKE_HIT_GATE_ROLE";
const HELD: &str = "hit-gate role: the FIFO row is held";
const ROLE_ARGS: [&str; 4] = [
    "--exact",
    "hit_gate::command::tests::role_over_a_fifo",
    "--test-threads=1",
    "--nocapture",
];

/// The role holds the FIFO row in a process of its own, whose temporary directory is this case's scratch
/// directory. `bounded` kills and reaps a role that runs past 60 seconds and then panics, and the scratch
/// directory's drop removes the role's files.
#[test]
fn a_special_file_is_refused_instead_of_read() {
    let scratch = scratch("hit-gate-role");
    let mut role = Command::new(std::env::current_exe().expect("the test executable is named"));
    role.args(ROLE_ARGS)
        .env(ROLE, "fifo")
        .env("TMPDIR", &scratch.0);
    let output = crate::restart::bounded(role, Duration::from_secs(60));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && err.lines().any(|line| line == HELD),
        "{}{err}",
        String::from_utf8_lossy(&output.stdout)
    );
    crate::hit_gate::test_support::replay_support::used("command", "a campaign that is a FIFO");
}

#[test]
fn role_over_a_fifo() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != ROLE_ARGS || std::env::var_os(ROLE).as_deref() != Some(OsStr::new("fifo")) {
        return;
    }
    // SAFETY: `umask` takes no pointer. The mask takes the owner's read for this role's process alone,
    // which runs the row behind the guard above.
    unsafe { libc::umask(0o400) };
    let found = held("a campaign that is a FIFO");
    assert_eq!(found.exit, 2);
    assert!(found.err.contains("not a regular file"), "{}", found.err);
    eprintln!("{HELD}");
}

#[test]
fn a_manifest_the_lane_refuses_is_refused() {
    let found = held("a manifest the lane refuses");
    assert_eq!(found.exit, 2);
    assert!(found.err.contains("top-level keys"), "{}", found.err);
}

#[test]
fn the_receipt_replaces_only_a_regular_file_at_the_output_path() {
    for (name, mode) in [
        ("a receipt over an earlier one under the mask 022", 0o644),
        ("a receipt over an earlier one under the mask 002", 0o664),
    ] {
        assert_eq!(0o666 & !mask_of(row(name)), mode, "{name}");
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (1, ""), "{name}");
        let after = items(at(row(name), "after"));
        let receipt = after
            .iter()
            .map(items)
            .find(|entry| utf8(&entry[0]) == "receipt.json")
            .expect("the receipt stands");
        assert_eq!(receipt[3], integer(u64::from(mode)), "{name}");
    }
    let linked = held("an output that is a link");
    assert_eq!(linked.exit, 2);
    let raised = items(at(row("an output under an absent directory"), "raised"));
    assert_eq!(
        raised.iter().map(utf8).collect::<Vec<_>>()[..2],
        ["FileNotFoundError", "ENOENT"]
    );
    held_to(
        "an output under an absent directory",
        "refused: ",
        &format!(
            "hit-gate: refused: --output '{{dir}}/no/r' is not written: the sibling's create: {}\n",
            utf8(&raised[2])
        ),
    );
    let parent = held("an output with a parent step");
    assert!(parent.err.contains("holds a `..` step"), "{}", parent.err);
}

/// `credited_run` writes run 0's receipts under the profile `hit-gate`, the hardware lane's envelope and
/// `manifest_sha256`, and returns the arrangement with the run named `r`.
fn credited_run(manifest_sha256: &str) -> (Campaign, Object) {
    masked(0o022, || credited(manifest_sha256))
}

fn credited(manifest_sha256: &str) -> (Campaign, Object) {
    let arranged = Campaign::new();
    let samples = arranged.samples_text(200, text("none"), None, &[]);
    let mut run = arranged.write_run(EPISODE, MAIN, &samples, REQUESTS, 1);
    for role in ["owner", "client"] {
        arranged.edit_receipt(EPISODE, role, |hardware| {
            let Value::Object(hardware) = hardware else {
                panic!("a receipt's hardware section is an object");
            };
            hardware.insert("profile", text("hit-gate"));
            hardware.insert("manifest_sha256", text(manifest_sha256));
        });
        let path = arranged.receipt_path(EPISODE, role);
        let mut receipt =
            json::parse_unique(&fs::read_to_string(&path).expect("the receipt reads"))
                .expect("the receipt is JSON");
        let Value::Object(members) = &mut receipt else {
            panic!("a receipt is an object");
        };
        members.insert("envelope", ENVELOPE.clone());
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    }
    run.insert("id", text("r"));
    (arranged, run)
}

fn lane_reasons(revision: &str) -> Vec<String> {
    let (arranged, _) = credited_run(DIGEST);
    let receipts: Vec<Value> = ["owner", "client"]
        .iter()
        .map(|role| {
            let path = arranged.receipt_path(EPISODE, role);
            json::parse_unique(&fs::read_to_string(path).expect("the receipt reads"))
                .expect("the receipt is JSON")
        })
        .collect();
    let document = members(&arranged.document);
    let name = string(at(members(at(document, "qualification")), "profile"));
    let profile = at(
        members(at(document, "profiles")),
        name.to_str().expect("a profile's name is UTF-8"),
    );
    lane(
        at(document, "platforms"),
        name,
        profile,
        &receipts,
        &Text::from(DIGEST),
        &Text::from(revision),
    )
    .expect("the lane judges the receipts")
    .iter()
    .map(Text::to_string)
    .collect()
}

#[test]
fn the_real_lane_refuses_receipts_of_another_manifest() {
    let (arranged, run) = credited_run(&"e".repeat(64));
    let refusal = admit(
        &lane,
        &arranged.document,
        &Text::from(DIGEST),
        &run,
        &Text::from("r"),
        &Text::from(MAIN),
        SEED,
    )
    .expect_err("receipts of another manifest credit no run");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    let sentence = refusal.sentence().to_string();
    let reason = format!(
        "ran under manifest_sha256 '{}', not the current manifest's {DIGEST}",
        "e".repeat(64)
    );
    assert!(
        sentence.starts_with("run r is uncredited: role ") && sentence.ends_with(&reason),
        "{sentence}"
    );
}

#[test]
fn the_lane_judges_receipts_under_the_revision_the_gate_names() {
    let named = lane_reasons(CANDIDATE);
    let reason = format!("the receipts name revision ['{MAIN}'], not {CANDIDATE}");
    assert!(named.contains(&reason), "{named:?}");
    let control = lane_reasons(MAIN);
    assert!(
        control.iter().all(|reason| !reason.contains("revision")),
        "{control:?}"
    );
}

static LANE_RUN: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("lane_recorded.json")).expect("the recorded run is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded run is an object, not {other:?}"),
    }
});

/// `lane_receipts` writes both recorded receipts into `dir`, with `hardware.host.instance` set to
/// `instances[0]` for the owner and `instances[1]` for the client and each `@scratch@` of the text
/// written as `dir` in JSON, and returns their paths. Where `doubled` holds, the client's receipt
/// lists its one case twice.
fn lane_receipts(dir: &Path, label: &str, instances: [&str; 2], doubled: bool) -> Value {
    let quoted = json::line(&text(dir.to_str().expect("the scratch path is UTF-8")));
    let place = &quoted[1..quoted.len() - 1];
    let [owner, client] = items(at(&LANE_RUN, "receipts")) else {
        panic!("the recorded run holds the owner's and the client's receipts");
    };
    let mut paths = Vec::new();
    for ((role, receipt), instance) in [("owner", owner), ("client", client)]
        .into_iter()
        .zip(instances)
    {
        let mut receipt = receipt.clone();
        let hardware = at_mut(&mut receipt, "hardware");
        as_object_mut(at_mut(hardware, "host")).insert("instance", text(instance));
        if doubled && role == "client" {
            let Value::Array(cases) = at_mut(hardware, "cases") else {
                panic!("the client's cases are a list");
            };
            cases.push(cases[0].clone());
        }
        let path = dir.join(format!("{label}-{role}.json"));
        let placed = json::line(&receipt).replace("@scratch@", place);
        file(&path, placed.as_bytes());
        paths.push(text(path.to_str().expect("the scratch path is UTF-8")));
    }
    Value::Array(paths)
}

/// The lane's directory is named with a double quote and a backslash, so each receipt holds its path
/// in the escaped JSON form. The doubled arm lists the client's one case twice, and the real lane
/// leaves that run uncredited.
#[test]
fn the_real_lane_admits_two_receipts_the_hardware_lane_wrote_once_its_roles_name_two_hosts() {
    let recorded_text = include_str!("lane_recorded.json");
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            recorded_text.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    let manifest = utf8(at(&LANE_RUN, "manifest"));
    let digest = python::hexdigest(manifest.as_bytes());
    let receipts = items(at(&LANE_RUN, "receipts"));
    for receipt in receipts {
        let hardware = members(at(members(receipt), "hardware"));
        assert_eq!(utf8(at(hardware, "manifest_sha256")), digest);
    }
    let document = json::parse_unique(&manifest).expect("the recorded manifest is JSON");
    let row = string(at(
        members(at(
            members(at(members(&receipts[0]), "hardware")),
            "platform",
        )),
        "row",
    ));
    let devices = members(at(
        members(at(
            members(at(
                members(at(members(&document), "platforms")),
                &row.to_string(),
            )),
            "envelope",
        )),
        "devices",
    ));
    let [(function, _)] = devices.iter().collect::<Vec<_>>()[..] else {
        panic!("the recorded row's envelope names one device");
    };
    let functions = Value::Array(vec![Value::Array(vec![Value::String(function.clone())])]);
    let scratch = Scratch::new("hit-gate-lane");
    let dir = scratch.0.join("lane \"q\" \\ dir");
    DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("the lane's directory is made");
    let samples = utf8(at(&LANE_RUN, "samples"));
    file(&dir.join("run.samples"), samples.as_bytes());
    let revision = string(at(&LANE_RUN, "revision"));
    let (digest, id) = (Text::from(digest.as_str()), Text::from("gate-1"));
    let run_of = |label: &str, instances: [&str; 2], doubled: bool| {
        object_of(vec![
            ("receipts", lane_receipts(&dir, label, instances, doubled)),
            ("workload", text("request-weighted")),
        ])
    };
    let refused = |run: &Value| {
        let refusal = admit(&lane, &document, &digest, members(run), &id, revision, 7)
            .expect_err("the lane's run is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
        refusal.sentence().to_string()
    };
    let sentence = refused(&run_of("shared", ["i-one", "i-one"], false));
    assert!(
        sentence.contains("roles share the host 'i-one'"),
        "{sentence}"
    );
    let sentence = refused(&run_of("doubled", ["i-owner", "i-client"], true));
    assert!(
        sentence.starts_with("run gate-1 is uncredited: role client ran ["),
        "{sentence}"
    );
    let apart = run_of("apart", ["i-owner", "i-client"], false);
    let run = admit(&lane, &document, &digest, members(&apart), &id, revision, 7)
        .expect("the lane's run is admitted");
    assert_eq!(
        run.file(),
        &Text::from(python::hexdigest(samples.as_bytes()))
    );
    assert_eq!(run.samples().len(), 5);
    for (role, instance, volumes, address) in [
        ("owner", "i-owner", text("vol-0abc"), "10.0.1.5"),
        ("client", "i-client", Value::Null, "10.0.1.7"),
    ] {
        let expected = object_of(vec![
            ("instance", text(instance)),
            ("functions", functions.clone()),
            ("volumes", Value::Array(vec![volumes])),
            ("address", text(address)),
        ]);
        assert_eq!(run.identity_of(&text(role)), Some(&expected), "{role}");
    }
}

/// `value` with each member `key` of each object in it replaced by what `tell` gives for it.
fn retold(value: &Value, key: &str, tell: &dyn Fn(&Value) -> Value) -> Value {
    match value {
        Value::Object(found) => {
            let mut told = Object::new();
            for (name, member) in found.iter() {
                let member = if name.to_str() == Some(key) {
                    tell(member)
                } else {
                    retold(member, key, tell)
                };
                told.insert(name.clone(), member);
            }
            Value::Object(told)
        }
        Value::Array(found) => {
            Value::Array(found.iter().map(|item| retold(item, key, tell)).collect())
        }
        other => other.clone(),
    }
}

/// The place in the log of an event that holds an `ordinal`.
fn ordinal(event: &Value) -> u64 {
    match at(members(event), "ordinal") {
        Value::Integer(ordinal) => ordinal.to_string().parse().expect("an ordinal"),
        other => panic!("an ordinal, not {other:?}"),
    }
}

/// The lines of a run's log, each with its place: an event's ordinal, and behind an exit event
/// of that ordinal the `end` event of its role.
type Logged = Vec<((u64, u8), String)>;

/// `run_files` lays in `directory` what a lane's run leaves beside `receipt` for each case the
/// receipt records: the case's two transcripts, unless they stand there, which print the
/// case's summary on standard output and each witness on standard error as often as the
/// receipt counts it. A witness that ends with a space opens a longer line of the case, and a
/// hyphen stands for the rest of that line, since the judge reads a transcript without the
/// white space at its ends. It adds to `logged` the line of each event a case records, its start,
/// its readiness, its observations and its exit event, and, behind the last exit event, the
/// role's `end` event of the status 0, which names that exit event. A receipt that is no
/// object of a `hardware` with `cases` gets no file and no line.
fn run_files(directory: &Path, receipt: &Value, logged: &mut Logged) {
    let section = match receipt {
        Value::Object(receipt) => receipt.get("hardware"),
        _ => None,
    };
    let Some(Value::Object(section)) = section else {
        return;
    };
    let Some(Value::Array(cases)) = section.get("cases") else {
        return;
    };
    let mut last = None;
    for case in cases {
        let Value::Object(case) = case else {
            continue;
        };
        let Some(Value::String(id)) = case.get("id") else {
            continue;
        };
        let stem = crate::hardware_lane::artifact_name(id);
        let stem = stem.to_str().expect("a case's stem is UTF-8");
        let summary: String = match case.get("summary") {
            Some(Value::Array(lines)) => lines.iter().map(|line| utf8(line) + "\n").collect(),
            _ => String::new(),
        };
        let witnesses: String = match case.get("witness_counts") {
            Some(Value::Object(counts)) => counts
                .iter()
                .map(|(witness, count)| {
                    let count: usize = json::text(count).parse().expect("a witness's count");
                    let rest = if witness.to_string().ends_with(' ') {
                        "-"
                    } else {
                        ""
                    };
                    format!("{witness}{rest}\n").repeat(count)
                })
                .collect(),
            _ => String::new(),
        };
        for (extension, printed) in [("stdout", summary), ("stderr", witnesses)] {
            let transcript = directory.join(format!("{stem}.{extension}"));
            if !transcript.exists() {
                file(&transcript, printed.as_bytes());
            }
        }
        let mut recorded: Vec<&Value> = ["start", "ready", "end"]
            .iter()
            .filter_map(|key| case.get(key))
            .collect();
        if let Some(Value::Array(observed)) = case.get("observed") {
            recorded.extend(observed);
        }
        for event in recorded {
            if matches!(event, Value::Object(_)) {
                logged.push(((ordinal(event), 0), json::line_sorted(event)));
            }
        }
        if let Some(end @ Value::Object(_)) = case.get("end") {
            last = Some(ordinal(end));
        }
    }
    if let Some(last) = last {
        let named = |key: &str| section.get(key).cloned().unwrap_or(Value::Null);
        let end = object_of(vec![
            ("kind", text("end")),
            ("episode", named("episode")),
            ("profile", named("profile")),
            ("role", named("role")),
            ("status", integer(0)),
            ("last_exit", integer(last)),
        ]);
        logged.push(((last, 1), json::line_sorted(&end)));
    }
}

/// `observer_log` writes `logged`, in the order of its places, as the log of `episode` in the
/// directory `observer`, where a judge of a receipt in a directory beside it reads it.
fn observer_log(observer: &Path, episode: &str, mut logged: Logged) {
    logged.sort();
    let log: String = logged.iter().map(|(_, line)| format!("{line}\n")).collect();
    file(&observer.join(format!("{episode}.jsonl")), log.as_bytes());
}

/// `whole_run` lays the recorded run under `dir/<label>` as a lane leaves a run of the episode
/// `episode`, `by` nanoseconds later than the recording, which every `episode` and every
/// `monotonic_ns` of the receipts then says: the samples file `run.samples`; each role's receipt
/// as `receipt.json` of a directory of the role's name, with its run's files as [`run_files`]
/// lays them; and in `observer/<episode>.jsonl` beside those directories the lines of both
/// receipts as [`observer_log`] writes them. Each exit event holds, as `mappings_unchanged`,
/// the digest its case records ahead of the case, the member today's lane writes where both of
/// its reads gave one digest and the recording's lane did not write. `change` then edits a
/// role's case before the files are laid. It returns the paths of the owner's and the client's
/// receipt.
fn whole_run(
    dir: &Path,
    label: &str,
    (episode, by): (&str, u64),
    change: &dyn Fn(&str, &mut Object),
) -> [Value; 2] {
    let run = dir.join(label);
    let made = |path: &Path| {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .expect("a directory of the run is made");
    };
    made(&run);
    made(&run.join("observer"));
    file(
        &run.join("run.samples"),
        utf8(at(&LANE_RUN, "samples")).as_bytes(),
    );
    let quoted = json::line(&text(run.to_str().expect("the scratch path is UTF-8")));
    let place = &quoted[1..quoted.len() - 1];
    let [owner, client] = items(at(&LANE_RUN, "receipts")) else {
        panic!("the recorded run holds the owner's and the client's receipts");
    };
    let mut logged = Logged::new();
    let mut paths = Vec::new();
    for (role, receipt) in [("owner", owner), ("client", client)] {
        let placed = json::line(receipt).replace("@scratch@", place);
        let receipt = json::parse_unique(&placed).expect("the receipt is JSON");
        let receipt = retold(&receipt, "monotonic_ns", &|reading| {
            let reading: u64 = json::text(reading).parse().expect("a clock reading");
            integer(reading + by)
        });
        let mut receipt = retold(&receipt, "episode", &|_| text(episode));
        let hardware = at_mut(&mut receipt, "hardware");
        as_object_mut(at_mut(hardware, "host")).insert("instance", text(&format!("i-{role}")));
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("the role's cases are a list");
        };
        let [case] = &mut cases[..] else {
            panic!("the recorded role ran one case");
        };
        let case = as_object_mut(case);
        let digest = at(members(at(case, "mappings")), "sha256").clone();
        as_object_mut(
            case.get_mut("end")
                .expect("the case records its exit event"),
        )
        .insert("mappings_unchanged", digest);
        change(role, case);
        let directory = run.join(role);
        made(&directory);
        run_files(&directory, &receipt, &mut logged);
        let path = directory.join("receipt.json");
        file(&path, json::line(&receipt).as_bytes());
        paths.push(text(path.to_str().expect("the scratch path is UTF-8")));
    }
    observer_log(&run.join("observer"), episode, logged);
    let [owner, client] = &paths[..] else {
        panic!("two receipts are laid");
    };
    [owner.clone(), client.clone()]
}

/// The recorded run's manifest, its digest and its revision, and the answer for the run `id` of
/// `receipts` under them: the importer's as the command `judge` asks it, with the command's
/// [`reads`] over that manifest written as a file, or, where `library` holds, that of [`admit`],
/// the library's entry, which reads no file of a run.
fn imported_by(
    library: bool,
    id: &str,
    receipts: [Value; 2],
) -> Result<crate::hit_gate::Admitted, Refusal> {
    let manifest = utf8(at(&LANE_RUN, "manifest"));
    let digest = Text::from(python::hexdigest(manifest.as_bytes()));
    let document = json::parse_unique(&manifest).expect("the recorded manifest is JSON");
    let run = object_of(vec![
        ("receipts", Value::Array(receipts.to_vec())),
        ("workload", text("request-weighted")),
    ]);
    let (run, id) = (members(&run), Text::from(id));
    let revision = string(at(&LANE_RUN, "revision"));
    if library {
        return admit(&lane, &document, &digest, run, &id, revision, 7);
    }
    let written = scratch("hit-gate-manifest");
    let path = written.0.join("manifest.json");
    file(&path, manifest.as_bytes());
    imported_over(
        &path,
        &|| {},
        id.to_str().expect("the id is UTF-8"),
        receipts,
    )
}

/// The importer's answer, as the command `judge` asks it, for the run `id` of `receipts` under
/// the recorded run's manifest, which the importer holds decoded, where the hardware lane's
/// judge is given the manifest at `manifest` and `ahead` runs ahead of that judge's reads.
fn imported_over(
    manifest: &Path,
    ahead: &dyn Fn(),
    id: &str,
    receipts: [Value; 2],
) -> Result<crate::hit_gate::Admitted, Refusal> {
    let recorded = utf8(at(&LANE_RUN, "manifest"));
    let digest = Text::from(python::hexdigest(recorded.as_bytes()));
    let document = json::parse_unique(&recorded).expect("the recorded manifest is JSON");
    let run = object_of(vec![
        ("receipts", Value::Array(receipts.to_vec())),
        ("workload", text("request-weighted")),
    ]);
    let held = |profile: &Text, revision: &Text, receipts: &[Value]| {
        ahead();
        files_judged(manifest, profile, revision, receipts)
    };
    crate::hit_gate::admission::admit_using(
        &lane,
        &document,
        &digest,
        members(&run),
        &Text::from(id),
        (string(at(&LANE_RUN, "revision")), 7),
        reads(&held),
    )
}

/// The importer's answer for the run `id` of `receipts`, as the command `judge` asks it.
fn imported(id: &str, receipts: [Value; 2]) -> Result<crate::hit_gate::Admitted, Refusal> {
    imported_by(false, id, receipts)
}

const OWNER_CASE: &str = "net::host_pair_tests::the_owner_serves_the_volume";
const CLIENT_CASE: &str =
    "net::host_pair_tests::hit_gate::the_client_drives_the_open_loop_hit_gate";

/// Two whole runs of the recorded profile under one episode, the second a second later: the
/// roles' hosts, volumes, addresses and peers are the same in both, and the client's
/// acknowledgement names the ordinal of the owner's readiness in both, so nothing in the
/// receipts tells the runs apart but the clock readings of their events. Each run's own pair is
/// admitted with its samples. The client's receipt and samples of one run beside the owner's
/// receipt of the other are refused, the first's client beside the second's owner and the
/// second's client beside the first's owner alike, by the lane's judge, whose two reasons are
/// the refusal: the log beside each receipt does not hold the exit event the other receipt
/// records. An importer that takes each receipt by its own
/// members admits both mixed pairs, and so does the library's [`admit`], through which the
/// measurement frame and the acceptance judge reach the gate: it reads no file of a run, and
/// the case holds that limit as it stands.
#[test]
fn a_client_s_receipt_and_samples_of_one_run_beside_an_owner_s_of_another_are_refused() {
    let scratch = scratch("hit-gate-two-runs");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let unchanged = |_: &str, _: &mut Object| {};
    let first = whole_run(&dir, "first", ("gate-1", 0), &unchanged);
    let second = whole_run(&dir, "second", ("gate-1", 1_000_000_000), &unchanged);
    let samples = utf8(at(&LANE_RUN, "samples"));
    for pair in [&first, &second] {
        let run = imported("gate-1", pair.clone()).expect("a whole run's own pair is admitted");
        assert_eq!(
            run.file(),
            &Text::from(python::hexdigest(samples.as_bytes()))
        );
        assert_eq!(run.samples().len(), 5);
    }
    for (owner, client, owner_run, client_run) in [
        (&second, &first, "second", "first"),
        (&first, &second, "first", "second"),
    ] {
        let refusal = imported("gate-1", [owner[0].clone(), client[1].clone()])
            .expect_err("two roles of two runs credit no run");
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
        let log = |run: &str, role: &str| {
            let log = dir.join(format!("{run}/{role}/../observer/gate-1.jsonl"));
            Text::from(log.to_str().expect("the scratch path is UTF-8")).repr()
        };
        assert_eq!(
            refusal.sentence().to_string(),
            format!(
                "run gate-1 is uncredited: role client uncredited by its run's files: the \
                 observer's log {} does not hold the exit event the receipt of role owner \
                 records for {OWNER_CASE}; role owner uncredited by its run's files: the \
                 observer's log {} does not hold the exit event the receipt of role client \
                 records for {CLIENT_CASE}",
                log(client_run, "client"),
                log(owner_run, "owner")
            ),
            "the client of the {client_run} run"
        );
        imported_by(true, "gate-1", [owner[0].clone(), client[1].clone()])
            .expect("the library's entry takes the lane's word for the decoded receipts");
    }
}

/// Two whole runs of the recorded profile, one of the episode `gate-1` and one of the episode
/// `gate-2`, each with its own files beside its receipts: each is admitted as the run of its
/// own id. Given as the run of the other id, each is refused by the episode rule, whose
/// sentence is the whole refusal: the lane credits the receipts and their run's files leave no
/// reason, so the rule of the files stands beside the episode rule and not in its place. An
/// importer that admits a whole run under any id admits both.
#[test]
fn a_whole_run_of_another_episode_is_refused_by_the_episode_rule() {
    let scratch = scratch("hit-gate-two-episodes");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let unchanged = |_: &str, _: &mut Object| {};
    let runs =
        ["gate-1", "gate-2"].map(|episode| whole_run(&dir, episode, (episode, 0), &unchanged));
    for (id, receipts) in ["gate-1", "gate-2"].into_iter().zip(&runs) {
        imported(id, receipts.clone()).expect("a whole run under its own id is admitted");
    }
    for (id, receipts) in ["gate-2", "gate-1"].into_iter().zip(&runs) {
        let refusal = imported(id, receipts.clone())
            .expect_err("a whole run of another episode credits no run");
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
        assert_eq!(
            refusal.sentence().to_string(),
            format!("run {id} ran in another episode")
        );
    }
}

/// The importer reads the client's receipt of a whole run, and another receipt stands at its
/// path by the time the hardware lane's judge reads it. The importer reads a receipt that
/// names another host instance; ahead of the judge's read the run's true receipt stands at
/// the path again, so the judge credits bytes that the importer did not decode. The importer
/// refuses the run: the file it reads behind the judge's answer is not the file it read ahead
/// of it. With the true receipt at both reads the run is admitted. An importer that takes the
/// judge's credit for the bytes it read itself admits the run under the other instance.
#[test]
fn a_receipt_that_changes_between_the_importer_s_read_and_the_judge_s_credits_no_run() {
    let scratch = scratch("hit-gate-second-read");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let [owner, client] = whole_run(&dir, "run", ("gate-1", 0), &|_, _| {});
    let manifest = dir.join("manifest.json");
    file(&manifest, utf8(at(&LANE_RUN, "manifest")).as_bytes());
    let path = PathBuf::from(utf8(&client));
    let judged = fs::read(&path).expect("the client's receipt reads");
    let receipts = [owner, client];
    let kept = imported_over(&manifest, &|| {}, "gate-1", receipts.clone())
        .expect("the run whose receipt stands at both reads is admitted");
    let instance = |run: &crate::hit_gate::Admitted| {
        let client = run
            .identity_of(&text("client"))
            .expect("the client's identity");
        at(members(client), "instance").clone()
    };
    assert_eq!(instance(&kept), text("i-client"));
    let mut other = json::parse_unique(&String::from_utf8_lossy(&judged)).expect("a receipt");
    as_object_mut(at_mut(at_mut(&mut other, "hardware"), "host"))
        .insert("instance", text("i-other"));
    placed_again(&path, json::line(&other).as_bytes());
    let refusal = imported_over(
        &manifest,
        &|| placed_again(&path, &judged),
        "gate-1",
        receipts,
    )
    .expect_err("a credit of the judge for other bytes than the importer read credits no run");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        format!(
            "run gate-1 is uncredited: receipt {} changed between the gate's read and the \
             hardware lane's judgment of the run's files",
            Text::from(path.to_str().expect("the scratch path is UTF-8")).repr()
        )
    );
}

/// A link stands at the path the run names for its client's receipt. At the importer's read it
/// points at the client's receipt of one whole run, which names another host instance; ahead
/// of the judge's read it is pointed at the client's receipt of a second whole run, the run of
/// the owner's receipt, so the judge credits the second run's pair and never reads the bytes
/// the importer decoded. The importer refuses the run by the receipt at the link's path, which
/// changed between its two reads. With the link at the second run's receipt at every read the
/// run is admitted under that run's instance. An importer that takes the judge's credit for
/// the bytes it read through the link admits the run under the other instance.
#[test]
fn a_link_at_a_receipt_s_path_that_is_pointed_elsewhere_between_the_two_reads_credits_no_run() {
    let scratch = scratch("hit-gate-link");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let manifest = dir.join("manifest.json");
    file(&manifest, utf8(at(&LANE_RUN, "manifest")).as_bytes());
    let [_, read] = whole_run(&dir, "one", ("gate-1", 0), &|_, _| {});
    let [owner, judged] = whole_run(&dir, "two", ("gate-1", 0), &|_, _| {});
    let (read, judged) = (PathBuf::from(utf8(&read)), PathBuf::from(utf8(&judged)));
    let text_of = fs::read_to_string(&read).expect("the first run's receipt reads");
    let mut other = json::parse_unique(&text_of).expect("a receipt");
    as_object_mut(at_mut(at_mut(&mut other, "hardware"), "host"))
        .insert("instance", text("i-other"));
    placed_again(&read, json::line(&other).as_bytes());
    let link = dir.join("client.json");
    symlink(&read, &link).expect("the link is made");
    let receipts = [
        owner,
        text(link.to_str().expect("the scratch path is UTF-8")),
    ];
    let repointed = || {
        fs::remove_file(&link).expect("the link stood");
        symlink(&judged, &link).expect("the link is made again");
    };
    let refusal = imported_over(&manifest, &repointed, "gate-1", receipts.clone())
        .expect_err("a credit of the judge for another file than the importer read credits no run");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        format!(
            "run gate-1 is uncredited: receipt {} changed between the gate's read and the \
             hardware lane's judgment of the run's files",
            Text::from(link.to_str().expect("the scratch path is UTF-8")).repr()
        )
    );
    let kept = imported_over(&manifest, &|| {}, "gate-1", receipts)
        .expect("the run whose link stands at one receipt at every read is admitted");
    let client = kept
        .identity_of(&text("client"))
        .expect("the client's identity");
    assert_eq!(at(members(client), "instance"), &text("i-client"));
}

/// The hardware lane's judge decides, and the importer only asks: a whole run is admitted
/// where the judge, given the manifest the gate read, answers with its credit. Where the judge
/// cannot answer, the same whole run is refused with the judge's sentence: given a manifest
/// path that holds no file, and given a manifest that declares no profile of the
/// qualification's name. An importer that credits a run for which the judge gave no credit
/// admits both.
#[test]
fn a_run_the_hardware_lane_s_judge_cannot_answer_for_is_refused_with_its_sentence() {
    let scratch = scratch("hit-gate-no-answer");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let receipts = whole_run(&dir, "run", ("gate-1", 0), &|_, _| {});
    let recorded = utf8(at(&LANE_RUN, "manifest"));
    let manifest = dir.join("manifest.json");
    file(&manifest, recorded.as_bytes());
    imported_over(&manifest, &|| {}, "gate-1", receipts.clone())
        .expect("the judge's credit admits the run");
    let refused = |manifest: &Path| {
        let refusal = imported_over(manifest, &|| {}, "gate-1", receipts.clone())
            .expect_err("a run the judge gives no credit is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
        refusal.sentence().to_string()
    };
    let absent = dir.join("absent.json");
    assert_eq!(
        refused(&absent),
        format!(
            "run gate-1 is uncredited: the hardware lane's judge rejects the run: the hardware \
             manifest {} cannot be read: No such file or directory (os error 2)",
            Text::from(absent.to_str().expect("the scratch path is UTF-8")).repr()
        )
    );
    let mut other = json::parse_unique(&recorded).expect("the recorded manifest is JSON");
    let profiles = as_object_mut(at_mut(&mut other, "profiles"));
    profiles
        .remove("hit-gate")
        .expect("the manifest declares the gate's profile");
    let unknown = dir.join("unknown.json");
    file(&unknown, json::text(&other).as_bytes());
    assert_eq!(
        refused(&unknown),
        "run gate-1 is uncredited: the hardware lane's judge rejects the run: KeyError: \
         'hit-gate'"
    );
}

/// The owner's exit event of the recorded run holds `mappings_changed`, the digest the lane
/// read behind the case where it is another than the one ahead of it, and the owner's receipt
/// records as its ending digest the starting one: the ending digest was set back in the
/// receipt. The importer refuses the run by the exit event. The same run whose exit event holds
/// the one digest of both reads is admitted. An importer that compares the receipt's two
/// digests with each other admits the run that was set back, and so does the library's
/// [`admit`], which reads no file of a run: the case holds that limit as it stands.
#[test]
fn an_ending_mappings_digest_set_back_to_the_starting_one_is_refused_by_the_exit_event() {
    let scratch = scratch("hit-gate-set-back");
    let dir = fs::canonicalize(&scratch.0).expect("the scratch path resolves");
    let other = "0".repeat(64);
    let set_back = |role: &str, case: &mut Object| {
        if role == "owner" {
            assert_eq!(
                at(case, "mappings_after"),
                at(members(at(case, "mappings")), "sha256")
            );
            let end = as_object_mut(case.get_mut("end").expect("the case's exit event"));
            end.remove("mappings_unchanged").expect("the laid member");
            end.insert("mappings_changed", text(&other));
        }
    };
    imported("gate-1", whole_run(&dir, "kept", ("gate-1", 0), &|_, _| {}))
        .expect("the run that kept its digest");
    let changed = whole_run(&dir, "changed", ("gate-1", 0), &set_back);
    let refusal = imported("gate-1", changed.clone())
        .expect_err("a run that ended on another digest credits nothing");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        format!(
            "run gate-1 is uncredited: role owner uncredited by its run's files: {OWNER_CASE} \
             ended on another mappings digest than it started on: its exit event holds '{other}'"
        )
    );
    imported_by(true, "gate-1", changed)
        .expect("the library's entry takes the lane's word for the decoded receipts");
}

/// The declared publish cell of the same manifest is the control.
#[test]
fn an_undeclared_cell_is_refused_beside_a_declared_one() {
    let refused = held("an undeclared cell");
    assert_eq!(
        refused.err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'publish', 30)\n"
    );
    let phase = held("a declared share under another phase");
    assert_eq!(
        phase.err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'idle', 100)\n"
    );
    let declared = held("a declared publish cell");
    assert_eq!((declared.exit, declared.out.lines().count()), (0, 17));
}

#[test]
fn revisions_that_are_not_distinct_are_refused_beside_distinct_ones() {
    for name in ["equal revisions", "an empty candidate"] {
        let refused = held(name);
        assert_eq!(
            (refused.exit, refused.out.as_str(), refused.err.as_str()),
            (
                2,
                "",
                "hit-gate: refused: the schedule needs distinct main and candidate revisions\n"
            ),
            "{name}"
        );
    }
    assert_eq!(held("the schedule of the filled manifest").exit, 0);
}

/// The committed manifest passes the check and declares no counts; the control declares its three
/// counts.
#[test]
fn a_protocol_without_counts_is_refused_beside_declared_counts() {
    for name in [
        "undeclared counts",
        "one undeclared count",
        "undeclared null blocks alone",
        "undeclared repeats alone",
    ] {
        let refused = held(name);
        assert_eq!(
            (refused.exit, refused.out.as_str(), refused.err.as_str()),
            (
                2,
                "",
                "hit-gate: refused: the protocol declares no block or repeat counts\n"
            ),
            "{name}"
        );
    }
    let declared = held("declared counts");
    assert_eq!((declared.exit, declared.out.lines().count()), (0, 57));
}

/// Each row meets two or three refusals, and its recorded line names the first of the order check,
/// cell, revisions, counts.
#[test]
fn the_schedule_refusals_come_in_the_scripts_order() {
    for name in [
        "a refused check ahead of an undeclared cell",
        "an undeclared cell ahead of equal revisions and undeclared counts",
        "equal revisions ahead of undeclared counts",
    ] {
        assert_eq!(held(name).exit, 2, "{name}");
    }
    let campaign = held("a refused campaign ahead of a refused check");
    assert!(
        campaign.err.contains("the campaign is not an object"),
        "{}",
        campaign.err
    );
    let checked = held("a refused check ahead of a well-shaped campaign");
    assert!(checked.err.contains("p90_ms over 1.0"), "{}", checked.err);
    let cell = held("an undeclared cell over the committed manifest");
    assert!(cell.err.contains("declares no cell"), "{}", cell.err);
}

#[test]
fn a_share_is_read_as_python_3_9_reads_an_integer_text() {
    for name in [
        "a share of 4300 digits",
        "a negative share",
        "a share of 30 digits",
    ] {
        let found = held(name);
        assert!(
            found
                .err
                .starts_with("hit-gate: refused: the qualification declares no cell"),
            "{name}: {}",
            found.err
        );
    }
    assert!(
        held("a share of 4300 digits")
            .err
            .contains(&format!(", {})\n", "1".repeat(4300)))
    );
    let over = held("a share of 4301 digits");
    assert!(over.err.starts_with(usage(SCHEDULE_HELP)), "{}", over.err);
    for name in [
        "a share with a sign, an underscore and spaces",
        "a share with leading zeros",
        "a share of minus zero",
        "a share of Arabic-Indic digits",
    ] {
        assert_eq!(held(name).exit, 0, "{name}");
    }
}

/// The reader reads `-` and a non-ASCII decimal digit as a value, as the script's parser does: the
/// entry refuses the cell of the share -5 and schedules the main revision `-٥` with the recorded text.
#[test]
fn a_hyphen_and_a_non_ascii_digit_is_the_value_the_script_reads() {
    assert_eq!(
        held("a negative share of an Arabic-Indic digit").err,
        "hit-gate: refused: the qualification declares no cell ('request-weighted', 'publish', -5)\n"
    );
    let main = held("a main revision of minus an Arabic-Indic digit");
    assert_eq!((main.exit, main.out.lines().count()), (0, 17));
}

#[test]
fn help_at_both_levels_prints_the_recorded_text() {
    for name in [
        "help",
        "long help",
        "help of check",
        "help of schedule",
        "help of judge",
        "help ahead of a refused manifest",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.err.as_str()), (0, ""), "{name}");
    }
    let refused = held("check over a manifest that is a directory");
    assert!(
        refused.err.contains("is not a regular file"),
        "{}",
        refused.err
    );
}

/// The top holds no manifest, so a read of the manifest refuses with exit 2: the control arm drops
/// `-h` and shows that refusal. The help arm exits 0 with the judge's help, and the file at
/// `--output` keeps its older bytes in both arms.
#[test]
fn help_under_judge_with_an_output_keeps_the_older_file_and_reads_no_manifest() {
    let scratch = scratch("hit-gate-help-output");
    let output = scratch.0.join("receipt.json");
    file(&output, b"older\n");
    let dir = scratch.0.to_str().expect("the scratch path is UTF-8");
    let words = |help: bool| {
        let mut words: Vec<OsString> = ["judge", "--campaign", "campaign.json", "--output"]
            .into_iter()
            .map(OsString::from)
            .collect();
        words.push(output.clone().into_os_string());
        if help {
            words.push(OsString::from("-h"));
        }
        words
    };
    let helped = ran_under(&scratch.0, &words(true), dir);
    assert_eq!(
        helped,
        Ran {
            exit: 0,
            out: JUDGE_HELP.to_owned(),
            err: String::new(),
        }
    );
    assert_eq!(fs::read(&output).expect("the output reads"), b"older\n");
    let refused = ran_under(&scratch.0, &words(false), dir);
    assert_eq!((refused.exit, refused.out.as_str()), (2, ""));
    assert!(
        refused.err.starts_with("hit-gate: refused: manifest "),
        "{}",
        refused.err
    );
    assert_eq!(fs::read(&output).expect("the output reads"), b"older\n");
    let name = "a receipt over an earlier one under the mask 022";
    let row = row(name);
    let arranged = Arranged::of(row);
    let mut opens = Opens::own(&arranged.scratch.0);
    let helped = arranged.under(|args| {
        let mut args = args.to_vec();
        args.push(OsString::from("-h"));
        ran_under(&top(), &args, arranged.dir())
    });
    assert_eq!(
        helped,
        Ran {
            exit: 0,
            out: JUDGE_HELP.to_owned(),
            err: String::new(),
        }
    );
    assert_eq!(opens.present(), [""; 0], "the help request opened a file");
    let receipt = arranged.scratch.0.join("receipt.json");
    assert_eq!(
        fs::read(&receipt).expect("the receipt reads"),
        b"an earlier receipt\n"
    );
    let judged = arranged.ran(&top());
    assert_eq!(judged, recorded_ran(row), "{name}");
    let opened = opens.present();
    assert!(
        opened.iter().any(|file| file == "manifest.json"),
        "{opened:?}"
    );
    assert_eq!(arranged.after(), recorded_after(row), "{name}");
}

#[test]
fn the_usage_and_help_texts_are_the_recorded_ones() {
    for (name, usage, help) in [
        (
            "help",
            "usage: hit-gate [-h] {check,schedule,judge} ...",
            HELP,
        ),
        (
            "help of check",
            "usage: hit-gate check [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS]",
            CHECK_HELP,
        ),
        (
            "help of schedule",
            "usage: hit-gate schedule [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS] --main MAIN \
             --candidate CANDIDATE --workload WORKLOAD --phase PHASE [--permille PERMILLE]",
            SCHEDULE_HELP,
        ),
        (
            "help of judge",
            "usage: hit-gate judge [-h] [--manifest MANIFEST] [--obligations OBLIGATIONS] --campaign \
             CAMPAIGN [--output OUTPUT]",
            JUDGE_HELP,
        ),
    ] {
        assert_eq!(help, recorded_ran(row(name)).out, "{name}");
        assert_eq!(super::usage(help), usage, "{name}");
    }
}

#[test]
fn a_usage_fault_is_the_readers_and_comes_ahead_of_every_read() {
    for name in [
        "no command word",
        "an unknown command word",
        "a missing required option of schedule",
        "a missing campaign",
        "schedule with no options",
        "an unrecognized option",
        "an ambiguous prefix",
        "a share that is no integer over a refused manifest",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{name}");
        assert!(found.err.starts_with("usage: hit-gate "), "{name}");
    }
    assert_eq!(held("unique prefixes").exit, 0);
    let manifest = held("a share of zero over a refused manifest");
    assert!(
        manifest.err.contains("is not a regular file"),
        "{}",
        manifest.err
    );
}

#[test]
fn a_refused_manifest_catalog_or_campaign_is_the_refusal_line_alone() {
    for name in [
        "a manifest that is a directory, with a catalog that is one",
        "a catalog that is a directory",
        "a refused catalog in judge",
        "a refused catalog ahead of an absent campaign",
    ] {
        let found = held(name);
        assert_eq!((found.exit, found.out.as_str()), (2, ""), "{name}");
    }
    held_to(
        "an absent manifest",
        "is unreadable: ",
        "hit-gate: refused: manifest '{dir}/absent' is unreadable: No such file or directory\n",
    );
    held_to(
        "a catalog that is no JSON",
        "is not JSON: ",
        "hit-gate: refused: catalog {dir}/catalog.json is not JSON: expected a key at byte 1\n",
    );
    held_to(
        "an absent campaign",
        "is unreadable: ",
        "hit-gate: refused: campaign '{dir}/campaign.json' is unreadable: No such file or directory\n",
    );
    assert_eq!(held("check over the filled manifest").exit, 0);
}

#[test]
fn an_empty_output_prints_the_receipt_and_creates_no_file() {
    let empty = held("an empty output");
    let printed = held("a receipt on standard output");
    assert_eq!((empty.exit, &empty.out), (1, &printed.out));
    let row = row("an empty output");
    assert!(
        items(at(row, "after"))
            .iter()
            .all(|entry| utf8(&items(entry)[0]) != "receipt.json")
    );
    let arranged = Arranged::of(row);
    let named = arranged.under(|args| {
        let mut args = args.to_vec();
        *args.last_mut().expect("the row names an output") =
            OsString::from(format!("{}/receipt.json", arranged.dir()));
        ran_under(&top(), &args, arranged.dir())
    });
    assert_eq!((named.exit, named.out.as_str()), (1, ""));
    let written =
        fs::read_to_string(arranged.scratch.0.join("receipt.json")).expect("the receipt stands");
    assert_eq!(written, printed.out);
}

/// The control shows the output path refused alone, so the campaign's refusal comes first.
#[test]
fn a_refused_campaign_comes_ahead_of_a_refused_output() {
    let found = held("a refused campaign ahead of a refused output");
    assert!(
        found.err.contains("the campaign is not an object"),
        "{}",
        found.err
    );
    let control = held("an output with a parent step");
    assert!(control.err.contains("--output"), "{}", control.err);
}

#[test]
fn a_revision_that_is_no_utf8_is_a_fault_the_entry_words() {
    held_to(
        "a main revision that is no UTF-8",
        "refused: ",
        "hit-gate: refused: the campaign seed's key holds a lone surrogate, which has no UTF-8 form\n",
    );
}

#[test]
fn the_verdict_pass_exits_0_and_every_other_verdict_exits_1() {
    for (verdict, exit) in [
        ("pass", 0),
        ("handoff", 1),
        ("inconclusive", 1),
        ("fail", 1),
    ] {
        let receipt = object_of(vec![("verdict", text(verdict))]);
        assert_eq!(verdict_exit(&receipt), exit, "{verdict}");
    }
}

/// `Failing` returns its error from each write, or from each flush where `at_flush` holds.
struct Failing {
    at_flush: bool,
}

impl Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.at_flush {
            Ok(bytes.len())
        } else {
            Err(io::Error::other("the stream refuses"))
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.at_flush {
            Err(io::Error::other("the stream refuses"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let name = "check over the filled manifest";
    let arranged = Arranged::of(row(name));
    let args = &arranged.args;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(command(&top(), args, &mut out, &mut err), 0);
    for at_flush in [false, true] {
        let mut err = Vec::new();
        let exit = command(&top(), args, &mut Failing { at_flush }, &mut err);
        assert_eq!(
            (exit, String::from_utf8(err).expect("UTF-8")),
            (
                120,
                "hit-gate: standard output: the stream refuses\n".to_owned()
            ),
            "{at_flush}"
        );
        let help = [OsString::from("-h")];
        assert_eq!(
            command(&top(), &help, &mut Failing { at_flush }, &mut Vec::new()),
            120
        );
        let unknown = [OsString::from("report")];
        assert_eq!(
            command(&top(), &unknown, &mut Vec::new(), &mut Failing { at_flush }),
            120
        );
        let refused = Arranged::of(row("equal revisions"));
        let mut out = Vec::new();
        let exit = command(&top(), &refused.args, &mut out, &mut Failing { at_flush });
        assert_eq!((exit, out.len()), (120, 0), "{at_flush}");
    }
}

/// Under a limit that refuses every request of the allocator, `refused` writes the line of a marked
/// refusal and returns 2, returns 120 where the write fails, here on a descriptor opened for
/// reading, and asks for no byte.
#[test]
fn the_refusal_line_for_no_room_asks_nothing_of_the_allocator() {
    let mark = Refusal::unfit();
    let mut err = Vec::with_capacity(64);
    let read_only = File::open("/dev/null").expect("the null device opens for reading");
    let mut unwritable = Unbuffered(read_only.as_fd());
    let ((taken, failed), bytes) = limited(0, || {
        asked(|| {
            (
                super::refused(&mut err, &mark),
                super::refused(&mut unwritable, &mark),
            )
        })
    });
    assert_eq!(taken, 2, "the written line's exit");
    assert_eq!(std::str::from_utf8(&err), Ok("hit-gate: refused: \n"));
    assert_eq!(failed, 120, "the failed write's exit");
    assert_eq!(bytes, 0, "bytes asked");
}

/// The script prints the campaign line and then faults where the cell's key holds a lone surrogate;
/// the entry builds every position first, so its fault leaves standard output empty.
#[test]
fn a_fault_in_the_schedule_prints_no_line() {
    let (found, recorded) = apart("a declared workload that is a lone surrogate");
    assert!(recorded.out.starts_with("{\"campaign\": \"hit-gate-"));
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: the schedule's key of the cell holds a lone surrogate, which has no UTF-8 form\n".to_owned(),
        }
    );
}

/// `Text::repr` writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9
/// writes its escape.
#[test]
fn an_unassigned_code_point_is_written_as_it_is() {
    held_to(
        "a workload of an unassigned code point",
        "cell (",
        "hit-gate: refused: the qualification declares no cell ('\u{378}', 'idle', 0)\n",
    );
    held_to(
        "a share of an unassigned code point",
        "invalid int value: ",
        &format!(
            "{}\nhit-gate schedule: error: argument --permille: invalid int value: '\u{378}'\n",
            usage(SCHEDULE_HELP)
        ),
    );
    held_to(
        "an unknown command word of an unassigned code point",
        "invalid choice: ",
        &format!(
            "{}\nhit-gate: error: argument command: invalid choice: '\u{378}' (choose from 'check', 'schedule', 'judge')\n",
            usage(HELP)
        ),
    );
    for (name, help, tool) in [
        (
            "an attachment to -h of an unassigned code point",
            HELP,
            "hit-gate",
        ),
        (
            "an attachment to -h of an unassigned code point after a word",
            CHECK_HELP,
            "hit-gate check",
        ),
    ] {
        held_to(
            name,
            "explicit argument ",
            &format!(
                "{}\n{tool}: error: argument -h/--help: ignored explicit argument '\u{378}'\n",
                usage(help)
            ),
        );
    }
}

#[test]
fn a_utf16_campaign_is_refused_by_the_command() {
    let (found, recorded) = apart("a campaign in UTF-16");
    assert_eq!(recorded.exit, 1);
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: campaign {dir}/campaign.json is not JSON: the bytes are not UTF-8 from byte 0\n".to_owned(),
        }
    );
}

#[test]
fn campaign_depth_is_bounded_at_the_tool_entry() {
    let name = "a campaign nested 995 levels";
    let template = row(name);
    let arranged = Arranged::of(template);
    assert_eq!(recorded_ran(template).exit, 2);
    assert!(
        recorded_ran(template)
            .err
            .contains("maximum recursion depth exceeded")
    );
    assert_eq!(
        ran_at_tool_entry(&arranged),
        depth_refusal("campaign {dir}/campaign.json")
    );
    assert_eq!(arranged.after(), recorded_after(template));

    let recording = json::parse_unique(include_str!("command_depth_recorded.json"))
        .expect("the depth recording has unique keys");
    let rows = members(at(members(&recording), "rows"));
    for (name, depth, reference_exit) in [("900", 900, 1), ("950", 950, 1), ("995", 995, 2)] {
        let expected = at(rows, name);
        let campaign = format!(
            "{{\"campaign\": \"c1\", \"runs\": [], \"note\": {}}}",
            nested_arrays(depth - 1)
        );
        let command = replaced_inputs(
            template,
            &[
                ("manifest.json", &input("manifest")),
                ("campaign.json", &campaign),
            ],
        );
        let before = command.after();
        let found = ran_at_tool_entry(&command);
        assert_eq!(before, command.after(), "{name}: file effects");
        let reference = members(expected);
        assert_eq!(*at(reference, "exit"), integer(reference_exit), "{name}");
        let digest = utf8(at(reference, "stdout_sha256"));
        let stderr = utf8(at(reference, "stderr"));
        if depth == 900 {
            assert_eq!(found.exit, 1);
            assert_eq!(found.err, stderr);
            let receipt = json::parse_unique(&found.out).expect("a receipt was judged");
            assert_eq!(*at(members(&receipt), "judge_sha256"), text(judge_sha256()));
            let normalized = found.out.replace(
                &format!(r#""judge_sha256": "{}""#, judge_sha256()),
                r#""judge_sha256": "{judge_sha256}""#,
            );
            assert_eq!(python::hexdigest(normalized.as_bytes()), digest);
        } else {
            assert_eq!(
                found,
                depth_refusal("campaign {dir}/campaign.json"),
                "{name}"
            );
            if reference_exit == 2 {
                assert_eq!(digest, python::hexdigest(b""));
                assert!(stderr.contains("maximum recursion depth exceeded"));
            } else {
                assert_ne!(digest, python::hexdigest(b""));
                assert!(stderr.is_empty());
            }
        }
        crate::hit_gate::test_support::replay_support::used("depth through command", name);
    }
}

fn nested_arrays(depth: usize) -> String {
    format!("{}0{}", "[".repeat(depth), "]".repeat(depth))
}

fn depth_refusal(input: &str) -> Ran {
    Ran {
        exit: 2,
        out: String::new(),
        err: format!("hit-gate: refused: {input} is not JSON: nesting deeper than 900 levels\n"),
    }
}

fn number_refusal(input: &str) -> Ran {
    Ran {
        exit: 2,
        out: String::new(),
        err: format!(
            "hit-gate: refused: {input} is not JSON: a number token longer than 64 bytes\n"
        ),
    }
}

fn replaced_inputs(template: &Object, replacements: &[(&str, &str)]) -> Arranged {
    let mut setup = template.clone();
    let mut steps = items(at(template, "steps")).to_vec();
    for &(filename, bytes) in replacements {
        let at = steps
            .iter()
            .position(|step| items(step)[1] == text(filename))
            .expect("the template writes the input");
        steps[at] = Value::Array(vec![text("file"), text(filename), text(bytes)]);
    }
    setup.insert("steps", Value::Array(steps));
    Arranged::of(&setup)
}

fn with_earlier_output(mut command: Arranged) -> Arranged {
    let path = command.scratch.0.join("receipt.json");
    let name = if command.cwd {
        OsString::from("receipt.json")
    } else {
        path.clone().into_os_string()
    };
    command.args.extend(["--output".into(), name]);
    file(&path, b"earlier receipt");
    command
}

#[test]
fn over_nested_documents_refuse_without_replacing_the_output() {
    let template = row("a campaign nested 995 levels");
    for (filename, subject) in [
        ("manifest.json", "manifest"),
        ("catalog.json", "catalog"),
        ("campaign.json", "campaign"),
    ] {
        let command = with_earlier_output(replaced_inputs(
            template,
            &[(filename, &nested_arrays(901))],
        ));
        let before = command.after();
        assert_eq!(
            ran_at_tool_entry(&command),
            depth_refusal(&format!("{subject} {{dir}}/{filename}"))
        );
        assert_eq!(before, command.after());
    }
}

#[test]
fn oversized_numbers_in_the_manifest_or_catalog_refuse_the_command() {
    let template = row("a campaign nested 995 levels");
    let token = "1".repeat(65);
    for (filename, subject) in [("manifest.json", "manifest"), ("catalog.json", "catalog")] {
        let command = with_earlier_output(replaced_inputs(template, &[(filename, &token)]));
        let before = command.after();
        assert_eq!(
            ran_at_tool_entry(&command),
            number_refusal(&format!("{subject} {{dir}}/{filename}"))
        );
        assert_eq!(command.after(), before);
    }
}

#[test]
fn the_number_bound_refuses_campaigns_the_reference_judges() {
    let fixture =
        json::parse_unique(include_str!("command_number_recorded.json")).expect("number corpus");
    let rows = members(at(members(&fixture), "rows"));
    assert_eq!(rows.len(), 2);
    let template = row("a campaign nested 995 levels");
    let manifest = input("manifest");
    let campaign = |token: &str| format!(r#"{{"campaign": "c1", "runs": [], "note": {token}}}"#);
    let arrange = |body: &str| {
        replaced_inputs(
            template,
            &[("manifest.json", &manifest), ("campaign.json", body)],
        )
    };
    for (name, short) in [
        ("long-integer", "1".repeat(64)),
        ("long-fraction-exponent", "1e1000000001".into()),
    ] {
        let reference = members(at(rows, name));
        let token = utf8(at(reference, "token"));
        let body = campaign(&token);
        let reference_campaign = utf8(at(reference, "input_sha256"));
        assert_eq!(
            python::hexdigest(body.as_bytes()),
            reference_campaign,
            "{name}"
        );
        let command = with_earlier_output(arrange(&body));
        let before = command.after();
        assert_eq!(
            ran_at_tool_entry(&command),
            number_refusal("campaign {dir}/campaign.json"),
            "{name}"
        );
        assert_eq!(command.after(), before, "{name}");

        assert_eq!(*at(reference, "exit"), integer(1), "{name}");
        assert_eq!(utf8(at(reference, "stdout")), "", "{name}");
        assert_eq!(utf8(at(reference, "stderr")), "", "{name}");
        let short_body = campaign(&short);
        let control = arrange(&short_body);
        let control_before = control.after();
        let found = ran_at_tool_entry(&control);
        assert_eq!((found.exit, found.err.as_str()), (1, ""), "{name}");
        assert_eq!(control.after(), control_before, "{name}");
        let receipt = json::parse_unique(&found.out).expect("the control publishes a receipt");
        let receipt = members(&receipt);
        let digest = python::hexdigest(short_body.as_bytes());
        assert_eq!(*at(receipt, "campaign_sha256"), text(&digest), "{name}");
        assert_eq!(*at(receipt, "judge_sha256"), text(judge_sha256()), "{name}");
        let identity = format!(r#""judge_sha256": "{}""#, judge_sha256());
        let campaign_hash = format!(r#""campaign_sha256": "{digest}""#);
        assert_eq!(found.out.matches(&identity).count(), 1, "{name}");
        assert_eq!(found.out.matches(&campaign_hash).count(), 1, "{name}");
        let normalized = found
            .out
            .replacen(&identity, r#""judge_sha256": "{judge_sha256}""#, 1)
            .replacen(
                &campaign_hash,
                &format!(r#""campaign_sha256": "{reference_campaign}""#),
                1,
            );
        assert_eq!(
            python::hexdigest(normalized.as_bytes()),
            utf8(at(reference, "receipt_sha256")),
            "{name}"
        );
        crate::hit_gate::test_support::replay_support::used("number through command", name);
    }
}

#[test]
fn an_end_marker_is_refused_as_a_schedule_revision_at_the_tool_entry() {
    let name = "a main revision that is the end marker";
    let expected = row(name);
    let arranged = Arranged::of(expected);
    let found = ran_at_tool_entry(&arranged);
    compare_replay(&found, &arranged.after(), expected)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!((found.exit, found.out.as_str()), (2, ""));
}

fn replay_argument_rows(names: &[&str]) {
    let recording = json::parse_unique(include_str!("command_args_recorded.json"))
        .expect("the argument recording has unique keys");
    let rows = members(at(members(&recording), "rows"));
    for name in names {
        let expected = members(at(rows, name));
        let arranged = Arranged::of(expected);
        let found = ran_at_tool_entry(&arranged);
        compare_replay(&found, &arranged.after(), expected)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        crate::hit_gate::test_support::replay_support::used("arguments through command", name);
    }
}

#[test]
fn an_attached_end_marker_cannot_name_an_input_file() {
    replay_argument_rows(&[
        "an attached end marker as manifest",
        "an attached end marker as catalog",
        "an attached end marker as campaign",
    ]);
}

#[test]
fn an_attached_end_marker_is_refused_as_candidate() {
    replay_argument_rows(&["an attached end marker as candidate"]);
}

#[test]
fn an_attached_end_marker_cannot_name_a_schedule_cell() {
    replay_argument_rows(&[
        "an attached end marker as workload",
        "an attached end marker as phase",
        "an attached end marker as permille",
    ]);
}

#[test]
fn arguments_the_shared_reader_reads_otherwise_give_the_entrys_outcome() {
    for (name, help, tool) in [
        ("an empty attachment to -h", HELP, "hit-gate"),
        (
            "an empty attachment to -h after a word",
            CHECK_HELP,
            "hit-gate check",
        ),
    ] {
        let (found, recorded) = apart(name);
        assert_eq!(at(row(name), "uncaught"), &text("IndexError"), "{name}");
        assert_eq!(recorded.exit, 1, "{name}");
        assert_eq!(
            found,
            Ran {
                exit: 2,
                out: String::new(),
                err: format!(
                    "{}\n{tool}: error: argument -h/--help: ignored explicit argument ''\n",
                    usage(help)
                ),
            },
            "{name}"
        );
    }
    assert_eq!(held("an empty attachment to --help").exit, 2);
}

#[test]
fn the_witness_dictionary_is_accepted_by_the_reference_and_refused_by_the_tool() {
    let expected = row("check over a witness object");
    let accepted = recorded_ran(row("check over the committed manifest in place"));
    assert_eq!((accepted.exit, accepted.err.as_str()), (0, ""));
    assert!(!accepted.out.is_empty());
    assert_eq!(recorded_ran(expected), accepted);
    let arranged = Arranged::of(expected);
    let found = ran_at_tool_entry(&arranged);
    assert_eq!(arranged.after(), recorded_after(expected));
    assert_eq!(
        found,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: profile.roles[1].cases[0].witnesses is no list: dict\n"
                .to_owned(),
        }
    );
}

#[test]
fn rules_the_library_holds_otherwise_give_the_entrys_outcome() {
    let (found, recorded) = apart("a run identity with a format specification");
    assert_eq!(recorded.exit, 1);
    assert_eq!((found.exit, found.out.as_str()), (2, ""));
    assert!(
        found.err.starts_with(
            "hit-gate: refused: qualification.interface.run_identity holds a format specification"
        ),
        "{}",
        found.err
    );
}

#[test]
fn a_scheduled_campaign_reaches_the_real_lane_through_the_entry() {
    let found = held("a scheduled campaign without receipts");
    assert_eq!(found.exit, 1);
    assert!(
        found.out.contains("role owner has 0 receipts"),
        "{}",
        found.out
    );
}

/// The schedule's first run targets main. Receipts naming the candidate satisfy every real-lane rule
/// except the revision check, which leaves the run uncredited. The control's receipts name main and
/// pass the lane's judgment of the decoded receipts, with no reason of a revision. They stand in
/// the row's scratch directory with no file of their run, so the entry leaves the run uncredited
/// by the owner's transcript that is not there; the script, which read no file of a run, passed
/// them on to the episode check, which refused them as the row records.
#[test]
fn receipts_of_another_revision_are_uncredited_through_the_entry() {
    let named = held("a scheduled campaign whose first run's receipts name the candidate");
    let reason = format!("is uncredited: the receipts name revision ['{CANDIDATE}'], not {MAIN}");
    assert_eq!(named.exit, 1);
    assert!(named.out.contains(&reason), "{}", named.out);
    let (control, script) = apart("a scheduled campaign whose first run's receipts name main");
    assert_eq!((control.exit, script.exit), (1, 1));
    assert!(
        script.out.contains("-r0 ran in another episode") && !script.out.contains("uncredited"),
        "{}",
        script.out
    );
    let unheld = "-r0 is uncredited: role owner uncredited by its run's files: \
                  net::host_pair_tests::the_owner_serves_the_volume has no standard output \
                  transcript at ";
    assert!(
        control.out.contains(unheld) && !control.out.contains("the receipts name revision"),
        "{}",
        control.out
    );
    assert_eq!(control.err, script.err);
}

/// The script's refusal holds the missing key's name alone; the entry's sentence names the member.
#[test]
fn a_manifest_without_a_qualification_has_no_schedule() {
    held_to(
        "schedule over a manifest without a qualification",
        "refused: ",
        "hit-gate: refused: manifest.qualification is missing\n",
    );
}

#[test]
fn each_command_refuses_a_client_role_named_toolchain_or_dependencies_and_takes_another_name() {
    let scratch = scratch("hit-gate-role-names");
    let dir = scratch.0.to_str().expect("the scratch path is UTF-8");
    let filled = json::parse_unique(&document_text("filled")).expect("the document is JSON");
    let campaign = format!("{dir}/campaign.json");
    file(Path::new(&campaign), br#"{"campaign": "c", "runs": []}"#);
    let commands: [&[&str]; 3] = [
        &["check"],
        &[
            "schedule",
            "--main",
            MAIN,
            "--candidate",
            CANDIDATE,
            "--workload",
            "request-weighted",
            "--phase",
            "idle",
        ],
        &["judge", "--campaign", &campaign],
    ];
    let ran = |name: &str| {
        let mut manifest = filled.clone();
        client_named(&mut manifest, name);
        let path = format!("{dir}/{name}.json");
        file(Path::new(&path), json::line(&manifest).as_bytes());
        commands.map(|command| {
            let args: Vec<OsString> = command
                .iter()
                .chain(&["--manifest", &path])
                .map(OsString::from)
                .collect();
            ran_under(&top(), &args, dir)
        })
    };
    for name in ["toolchain", "dependencies"] {
        for (found, command) in ran(name).into_iter().zip(commands) {
            assert_eq!(
                found,
                Ran {
                    exit: 2,
                    out: String::new(),
                    err: format!(
                        "hit-gate: refused: malformed qualification: role {name} has the name of \
                         the gate's own record in a cell's identity\n"
                    ),
                },
                "{name}: {command:?}"
            );
        }
    }
    let [checked, scheduled, judged] = ran("driver");
    assert_eq!((checked.exit, checked.err.as_str()), (0, ""));
    assert_eq!((scheduled.exit, scheduled.err.as_str()), (0, ""));
    assert_eq!(scheduled.out.lines().count(), 17);
    assert_eq!((judged.exit, judged.err.as_str()), (1, ""));
    let receipt = json::parse_unique(&judged.out).expect("the receipt is JSON");
    assert_eq!(*at(members(&receipt), "campaign"), text("c"));
}

/// `Untouched` panics on every write and every flush.
struct Untouched;

impl Write for Untouched {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        panic!("the stream takes no write");
    }

    fn flush(&mut self) -> io::Result<()> {
        panic!("the stream takes no flush");
    }
}

#[test]
fn a_receipt_written_to_its_output_writes_nothing_to_standard_output() {
    let name = "a receipt over an earlier one under the mask 022";
    let row = row(name);
    let arranged = Arranged::of(row);
    let (exit, err) = arranged.under(|args| {
        let mut err = Vec::new();
        let exit = command(&top(), args, &mut Untouched, &mut err);
        (exit, err)
    });
    assert_eq!((exit, err.len()), (1, 0));
    let written =
        fs::read_to_string(arranged.scratch.0.join("receipt.json")).expect("the receipt stands");
    assert!(written.contains("\"verdict\": \"handoff\""), "{written}");
}

/// `top` and the thread's working directory are distinct directories: the bare names resolve in the
/// working directory, and `top` stays empty.
#[test]
fn bare_names_are_read_and_written_in_the_working_directory() {
    let name = "bare names in the working directory";
    let row = row(name);
    assert_eq!(*at(row, "cwd"), Value::Bool(true));
    let arranged = Arranged::of(row);
    let empty = scratch("hit-gate-top");
    let found = arranged.ran(&empty.0);
    assert_eq!(found, recorded_ran(row));
    assert_eq!(arranged.after(), recorded_after(row));
    assert_eq!(
        fs::read_dir(&empty.0).expect("the top lists").count(),
        0,
        "the top stays empty"
    );
}

/// `--output=--` prints the receipt to standard output and leaves the working directory unchanged, a
/// path named ahead of it included. The controls `--output=receipt.json` and `--output=--/` write the
/// receipt in the working directory, as `receipt.json` and as `--`. `top` is an empty directory apart
/// from the working directory and stays empty.
#[test]
fn an_output_of_the_end_marker_prints_the_receipt() {
    for (name, file) in [
        ("an output of the end marker", None),
        ("an output of the end marker behind a path", None),
        ("an output of a plain name", Some("receipt.json")),
        ("an output of the end marker and a slash", Some("--")),
    ] {
        let row = row(name);
        assert_eq!(*at(row, "cwd"), Value::Bool(true), "{name}");
        let arranged = Arranged::of(row);
        let empty = scratch("hit-gate-top");
        let found = arranged.ran(&empty.0);
        assert_eq!(found, recorded_ran(row), "{name}");
        assert_eq!(arranged.after(), recorded_after(row), "{name}");
        for written in ["--", "receipt.json"] {
            assert_eq!(
                arranged.scratch.0.join(written).exists(),
                file == Some(written),
                "{name}: {written}"
            );
        }
        assert_eq!(found.out.is_empty(), file.is_some(), "{name}");
        assert_eq!(
            fs::read_dir(&empty.0).expect("the top lists").count(),
            0,
            "{name}: the top stays empty"
        );
    }
}

#[test]
fn a_standard_stream_opened_for_reading_fails_its_write_with_120() {
    let read_only = fs::File::open("/dev/null").expect("the null device opens for reading");
    let writable = OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens for writing");
    let help = [OsString::from("-h")];
    let mut err = Vec::new();
    let exit = command(&top(), &help, &mut Unbuffered(read_only.as_fd()), &mut err);
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8")),
        (
            120,
            "hit-gate: standard output: Bad file descriptor (os error 9)\n".to_owned()
        )
    );
    let mut err = Vec::new();
    assert_eq!(
        command(&top(), &help, &mut Unbuffered(writable.as_fd()), &mut err),
        0
    );
    assert!(err.is_empty());
    let unknown = [OsString::from("report")];
    let mut out = Vec::new();
    assert_eq!(
        command(
            &top(),
            &unknown,
            &mut out,
            &mut Unbuffered(read_only.as_fd())
        ),
        120
    );
    assert_eq!(
        command(
            &top(),
            &unknown,
            &mut out,
            &mut Unbuffered(writable.as_fd())
        ),
        2
    );
    assert!(out.is_empty());
}

/// The recorded script run uses the arguments from `a schedule of 96 positions` with standard output on
/// the full device: the script exits 0 and leaves standard error empty. The 96-position schedule's output
/// is longer than the recorded block size of that device and shorter than 8,192 bytes. `command`, with
/// the full device as its standard output, returns 120 and names the failed write on standard error.
#[test]
fn a_schedule_on_a_standard_output_that_refuses_the_write_exits_120() {
    let printed = row("a schedule of 96 positions");
    let row = row("a schedule on a standard output that refuses the write");
    for member in ["args", "steps", "mask", "cwd"] {
        assert_eq!(row.get(member), printed.get(member), "{member}");
    }
    assert_eq!(*at(row, "refusing"), text("/dev/full"));
    let legend = members(at(members(at(&RECORDED, "recorded")), "differs"));
    assert!(legend.get(&utf8(at(row, "differs"))).is_some());
    assert_eq!(
        recorded_ran(row),
        Ran {
            exit: 0,
            out: String::new(),
            err: String::new(),
        }
    );
    let Value::Integer(block) = at(row, "block") else {
        panic!("the row records the device's block size");
    };
    let block: usize = block
        .to_string()
        .parse()
        .expect("a block size fits a usize");
    let length = held("a schedule of 96 positions").out.len();
    assert!(block < length && length < 8192, "{block} {length}");
    let full = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open("/dev/full")
        .expect("the full device opens for writing");
    let device = full.metadata().expect("the opened device has a status");
    assert!(device.file_type().is_char_device(), "a character device");
    assert_eq!(
        (libc::major(device.rdev()), libc::minor(device.rdev())),
        (1, 7),
        "the full device"
    );
    let arranged = Arranged::of(row);
    let (exit, err) = arranged.under(|args| {
        let mut err = Vec::new();
        let exit = command(&top(), args, &mut Unbuffered(full.as_fd()), &mut err);
        (exit, err)
    });
    drop(full);
    assert_eq!(
        (exit, String::from_utf8(err).expect("UTF-8")),
        (
            120,
            "hit-gate: standard output: No space left on device (os error 28)\n".to_owned()
        )
    );
    assert_eq!(arranged.after(), recorded_after(row));
}

fn judged_to(dir: &Path, campaign: &str) -> (Vec<OsString>, PathBuf) {
    file(&dir.join("campaign.json"), campaign.as_bytes());
    let output = dir.join("receipt.json");
    file(&output, b"earlier\n");
    let args = [
        "judge",
        "--campaign",
        "campaign.json",
        "--output",
        "receipt.json",
    ];
    let args = args.map(|arg| match arg.strip_suffix(".json") {
        Some(_) => dir.join(arg).into_os_string(),
        None => OsString::from(arg),
    });
    (args.to_vec(), output)
}

#[test]
fn a_campaign_that_repeats_a_key_is_refused_by_the_key_s_name_and_no_receipt_is_written() {
    let arranged = Arranged::of(row("a scheduled campaign without receipts"));
    let campaign = arranged.scratch.0.join("campaign.json");
    let receipt = arranged.scratch.0.join("receipt.json");
    let sound = fs::read_to_string(&campaign).expect("the campaign reads");
    let judged = |text: &str| {
        placed_again(&campaign, text.as_bytes());
        arranged.under(|args| {
            let mut args = args.to_vec();
            args.extend([OsString::from("--output"), receipt.clone().into_os_string()]);
            ran_under(&top(), &args, arranged.dir())
        })
    };
    let parsed = json::parse_unique(&sound).expect("the sound campaign holds each key once");
    for (text, key) in repeated(&parsed) {
        let refusal = format!(
            "hit-gate: refused: campaign {{dir}}/campaign.json repeats the object key {key}\n"
        );
        assert_eq!(
            judged(&text),
            Ran {
                exit: 2,
                out: String::new(),
                err: refusal,
            },
            "{text}"
        );
        assert!(!receipt.exists(), "{text}");
    }
    let found = judged(&sound);
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (1, "", "")
    );
    let written = fs::read_to_string(&receipt).expect("the receipt reads");
    let written = json::parse_unique(&written).expect("the receipt is JSON");
    let digest = python::hexdigest(sound.as_bytes());
    assert_eq!(*at(members(&written), "campaign_sha256"), text(&digest));
}

#[test]
fn a_campaign_whose_value_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let scratch = scratch("hit-gate-unfit-read");
    let dir = scratch.0.to_str().expect("UTF-8").to_owned();
    let plain = r#"{"campaign": "c", "runs": []}"#;
    let campaign = padded(plain, "runs");
    let (args, output) = judged_to(&scratch.0, plain);
    let fitting = ran_within(UNFIT_LIMIT, &top(), &args, &dir);
    assert_eq!(
        (fitting.exit, fitting.out.as_str(), fitting.err.as_str()),
        (1, "", ""),
        "the campaign without its padding is judged under the limit"
    );
    placed_again(&scratch.0.join("campaign.json"), campaign.as_bytes());
    placed_again(&output, b"earlier\n");
    let refused = ran_within(UNFIT_LIMIT, &top(), &args, &dir);
    assert_eq!(
        refused,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: \n".to_owned(),
        }
    );
    assert_eq!(fs::read(&output).expect("the receipt reads"), b"earlier\n");
    assert_eq!(names_in(&scratch.0), ["campaign.json", "receipt.json"]);
    let whole = ran_under(&top(), &args, &dir);
    assert_eq!(
        whole,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: campaign {dir}/campaign.json repeats the object key 'runs'\n"
                .to_owned(),
        },
        "with room the reader reaches the end of the padded text, whose padding repeats a key"
    );
    assert_eq!(fs::read(&output).expect("the receipt reads"), b"earlier\n");
    assert_eq!(names_in(&scratch.0), ["campaign.json", "receipt.json"]);
}

/// The receipt writes each `é` (U+00E9) of the campaign's name as the six-byte escape `\u00e9`, so a
/// name of as many as pass the limit in that form gives a receipt longer than the limit from a
/// campaign under it. The refusal is the render's: under the same limit the campaign is read and the
/// receipt is built, and that receipt's text is the one that the command prints with room. The command
/// prints each receipt ahead of the run that writes it, so the soft file size limit is asked for the
/// length that the file takes.
#[test]
fn a_receipt_whose_text_finds_no_room_is_refused_and_the_earlier_receipt_stays() {
    let scratch = scratch("hit-gate-unfit-render");
    let dir = scratch.0.to_str().expect("UTF-8").to_owned();
    let named = |length: usize| {
        format!(
            r#"{{"campaign": "{}", "runs": []}}"#,
            "\u{e9}".repeat(length)
        )
    };
    let campaign = named(UNFIT_LIMIT / r"\u00e9".len() + 1);
    let (args, output) = judged_to(&scratch.0, &named(UNFIT_BUFFER / 8));
    let printed = || {
        let text = ran_under(&top(), &args[..3], &dir).out;
        fitting(&output, text.len());
        text
    };
    let short = printed();
    assert!(
        short.len() > UNFIT_BUFFER / 2 && short.len() < UNFIT_BUFFER,
        "{} bytes",
        short.len()
    );
    let fitting = ran_within(UNFIT_LIMIT, &top(), &args, &dir);
    assert_eq!(
        (fitting.exit, fitting.out.as_str(), fitting.err.as_str()),
        (1, "", ""),
        "a shorter campaign is read, judged and rendered under the limit"
    );
    let written = || fs::read(&output).expect("the receipt reads");
    assert!(written() == short.as_bytes(), "the shorter receipt");
    placed_again(&scratch.0.join("campaign.json"), campaign.as_bytes());
    placed_again(&output, b"earlier\n");
    let long = printed();
    assert!(long.len() > UNFIT_LIMIT, "{} bytes", long.len());
    let (document, digest) = read_document_using(&top().join(MANIFEST), Form::Text, parse_command)
        .expect("the manifest");
    let ids = obligation_ids(&top().join(OBLIGATIONS), Form::Text).expect("the catalog");
    let (digest, judge) = (Text::from(digest), Text::from(judge_sha256()));
    let (what, read) = (
        Text::from("the campaign"),
        Text::from(python::hexdigest(campaign.as_bytes())),
    );
    let manifest = top().join(MANIFEST);
    let held = |profile: &Text, revision: &Text, receipts: &[Value]| {
        files_judged(&manifest, profile, revision, receipts)
    };
    let built = limited(UNFIT_LIMIT, || {
        let campaign = parse_command_unique(campaign.as_bytes(), &what)?;
        judge_using(
            &document,
            &digest,
            &ids,
            &campaign,
            (&lane, reads(&held)),
            Some(&read),
            &judge,
        )
    });
    let built = built.expect("the campaign of the full length is read and judged under the limit");
    let unfit = limited(UNFIT_LIMIT, || {
        render(&built).map_err(|refusal| refusal.is_unfit())
    });
    assert_eq!(unfit, Err(true), "the receipt's text finds no room");
    assert!(
        render(&built).expect("with room") == long,
        "the receipt that is built under the limit is the one that the command prints"
    );
    let refused = ran_within(UNFIT_LIMIT, &top(), &args, &dir);
    assert_eq!(
        refused,
        Ran {
            exit: 2,
            out: String::new(),
            err: "hit-gate: refused: \n".to_owned(),
        }
    );
    assert_eq!(written(), b"earlier\n");
    assert_eq!(names_in(&scratch.0), ["campaign.json", "receipt.json"]);
    let passed = ran_under(&top(), &args, &dir);
    assert_eq!(
        (passed.exit, passed.out.as_str(), passed.err.as_str()),
        (1, "", "")
    );
    assert!(written() == long.as_bytes(), "the longer receipt");
    assert!(
        campaign.len() < UNFIT_LIMIT / 2,
        "the campaign's bytes fit twice"
    );
}
