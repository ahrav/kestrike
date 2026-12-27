use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kestrike_tools::json::Value;

use super::{BINARY, PASS, REFUSED, check, command, os, refusing, run, text};
use crate::links::support::{REGISTRY, Tree, abstraction_row, object, rows};
use crate::pre_push_checks::file_size::started;

type Args = fn(&OsStr) -> Vec<OsString>;
type Prepared = fn(&Tree);

const UNREADABLE: &str = "model-links: unreadable verification/models/links.json: No such file or \
                          directory (os error 2)\n";

fn passing(label: &str) -> Tree {
    Tree::declared(label)
}

#[test]
fn a_pass_prints_its_line_on_standard_output_and_exits_0() {
    let tree = passing("tool-pass");
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    assert_eq!(text(&output.stderr), "");
}

#[test]
fn each_refusal_goes_to_standard_error_behind_the_prefix_and_exits_2() {
    let tree = Tree::declared("tool-refused");
    refusing(&tree);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(text(&output.stderr), REFUSED.concat());
}

#[test]
fn an_unreadable_registry_ends_the_check_with_one_line_and_exit_2() {
    let tree = Tree::new("tool-unreadable");
    fs::remove_file(tree.path(REGISTRY)).expect("the registry is removed");
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(text(&output.stderr), UNREADABLE);
}

#[test]
fn a_line_break_in_a_registry_name_stays_inside_its_prefixed_line() {
    let (name, shown) = ("Planted\nsecond\rthird", "Planted\\nsecond\\rthird");
    let tree = Tree::declared("tool-framed-refusal");
    let mut registry = tree.registry();
    rows(&mut registry).push(abstraction_row("tla/NotEnrolled.fixture", name));
    tree.write_registry(&registry);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        format!(
            "model-links: tla/NotEnrolled.fixture action {shown}: the row's model is not enrolled\n"
        )
    );

    let tree = Tree::declared("tool-framed-ending");
    let mut registry = tree.registry();
    let at = rows(&mut registry).len();
    let mut row = abstraction_row("tla/NotEnrolled.fixture", name);
    object(&mut row).remove("abstraction");
    object(&mut row).insert("anchors", Value::Array(Vec::new()));
    rows(&mut registry).push(row);
    tree.write_registry(&registry);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stderr),
        format!(
            "model-links: {REGISTRY}: row {at} (tla/NotEnrolled.fixture action {shown}) anchors \
             are not a non-empty list\n"
        )
    );
}

/// A row's name, a cited path and the resolved path of a cited file each hold a line break, an
/// escape character, both, or a line separator. The line that ends the check at the cited file's
/// read prints the label as a refusal of the same row prints it, and each name with those
/// characters escaped, so standard error holds one line and no escape character.
#[test]
fn a_break_or_a_control_character_in_a_label_or_a_path_is_escaped_inside_one_prefixed_line() {
    for (split, shown) in [
        ("\n", "\\n"),
        ("\r", "\\r"),
        ("\u{1b}", "\\x1b"),
        ("\u{1b}\n", "\\x1b\\n"),
        ("\u{2028}", "\\u2028"),
    ] {
        let planted = |tree: &Tree, cited: Option<&str>| {
            let mut row = abstraction_row("tla/Lifecycle.tla", &format!("Planted{split}second"));
            if let Some(cited) = cited {
                let mut anchor = kestrike_tools::json::Object::new();
                anchor.insert("path", Value::String(cited.into()));
                anchor.insert("quote", Value::String("fn x(".into()));
                object(&mut row).remove("abstraction");
                object(&mut row).insert("anchors", Value::Array(vec![Value::Object(anchor)]));
            }
            let mut registry = tree.registry();
            rows(&mut registry).push(row);
            tree.write_registry(&registry);
            let output = check(tree);
            assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
            assert_eq!(text(&output.stdout), "");
            text(&output.stderr).to_owned()
        };
        let label = format!("tla/Lifecycle.tla action Planted{shown}second");

        let tree = Tree::declared("tool-framed-label");
        assert_eq!(
            planted(&tree, None),
            format!("model-links: {label}: the row names no action of tla/Lifecycle.tla\n")
        );

        let tree = Tree::declared("tool-framed-unclosed");
        let cited = format!("docs/unclosed{split}comment.rs");
        fs::File::create_new(tree.path(&cited))
            .and_then(|mut file| file.write_all(b"/*"))
            .expect("the cited file is written");
        assert_eq!(
            planted(&tree, Some(&cited)),
            format!(
                "model-links: {label} anchor 0: docs/unclosed{shown}comment.rs cannot be read: \
                 docs/unclosed{shown}comment.rs:1 opens a block comment that never closes\n"
            )
        );

        let tree = Tree::declared("tool-framed-undecoded");
        let cited = format!("docs/cited{split}line.rs");
        let resolved = tree.path(&format!("docs/resolved{split}line.rs"));
        fs::File::create_new(&resolved)
            .and_then(|mut file| file.write_all(b"\xff"))
            .expect("the cited file is written");
        symlink(&resolved, tree.path(&cited)).expect("the cited link is made");
        // The scratch root is the environment's: its line breaks alone are escaped here, and the
        // planted names above keep their own spellings.
        let root = kestrike_tools::text::Text::from_os(tree.root.as_os_str())
            .to_string()
            .replace('\r', "\\r")
            .replace('\n', "\\n");
        assert_eq!(
            planted(&tree, Some(&cited)),
            format!(
                "model-links: {label} anchor 0: docs/cited{shown}line.rs cannot be read: \
                 {root}/docs/resolved{shown}line.rs is not UTF-8: invalid utf-8 sequence of 1 \
                 bytes from index 0\n"
            )
        );
    }
}

#[test]
fn the_root_is_read_from_root_its_prefix_and_its_equals_form_and_is_the_top_without_it() {
    let forms: [(&str, Args); 3] = [
        ("tool-root", |root| {
            vec![os("check"), os("--root"), root.to_owned()]
        }),
        ("tool-root-equals", |root| {
            let mut equals = os("--root=");
            equals.push(root);
            vec![os("check"), equals]
        }),
        ("tool-root-prefix", |root| {
            vec![os("check"), os("--ro"), root.to_owned()]
        }),
    ];
    for (label, form) in forms {
        let tree = passing(label);
        let args = form(tree.root.as_os_str());
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        let output = run(&tree.scratch.0, &args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: {}",
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout), PASS, "{label}");
    }
    let tree = passing("tool-top");
    let output = run(&tree.root, &["check".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    let control = passing("tool-top-control");
    let output = run(&control.scratch.0, &["check".as_ref()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).starts_with("model-links: unreadable verification/models/links.json"),
        "{}",
        text(&output.stderr)
    );
}

/// An empty `--root`, as an unset shell variable leaves it, is refused in both of its forms. The working
/// directory is a tree that passes, which the control shows with the root named `.`: a tool that took
/// the empty value for a path would resolve it to that directory, print the pass line and exit 0.
#[test]
fn an_empty_root_is_refused_where_the_working_directory_is_a_tree_that_passes() {
    let tree = passing("tool-root-empty");
    let start = |args: &[&str]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        command(&tree.scratch.0, &args)
            .current_dir(&tree.root)
            .output()
            .expect("the binary starts")
    };
    for args in [&["check", "--root", ""][..], &["check", "--root="][..]] {
        let output = start(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "", "{args:?}");
        assert_eq!(
            text(&output.stderr),
            "usage: model-links check [-h] [--root ROOT]\n\
             model-links check: error: argument --root: an empty value names no root\n",
            "{args:?}"
        );
    }
    let control = start(&["check", "--root", "."]);
    assert_eq!(control.status.code(), Some(0), "{}", text(&control.stderr));
    assert_eq!(text(&control.stdout), PASS);
}

/// When `check` receives an unresolved root, it classifies every model and anchor as outside the tree.
#[test]
fn a_relative_root_and_a_root_behind_a_link_pass_once_resolved() {
    let tree = passing("tool-relative");
    let output = command(
        &tree.root.join("docs"),
        &["check".as_ref(), "--root".as_ref(), "root".as_ref()],
    )
    .current_dir(&tree.scratch.0)
    .output()
    .expect("the binary starts");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    let tree = passing("tool-linked");
    let linked = tree.scratch.0.join("linked");
    symlink(&tree.root, &linked).expect("the link to the root is made");
    let named = linked.clone().into_os_string();
    let output = run(
        &tree.scratch.0,
        &["check".as_ref(), "--root".as_ref(), &named],
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    let tree = passing("tool-linked-top");
    let linked = tree.scratch.0.join("linked");
    symlink(&tree.root, &linked).expect("the link to the root is made");
    let output = run(&linked, &["check".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
}

/// `via/../root` simplifies lexically to `root`, but the walk follows `via` before processing `..`. It
/// fails when `via` points to itself and succeeds when `via` points to `tree.root`.
#[test]
fn a_root_whose_walk_stops_at_a_looping_link_is_refused() {
    for looping in [true, false] {
        let tree = passing("tool-root-loop");
        let target: &OsStr = if looping {
            "via".as_ref()
        } else {
            tree.root.as_os_str()
        };
        symlink(target, tree.scratch.0.join("via")).expect("the link is made");
        let args: [&OsStr; 3] = ["check".as_ref(), "--root".as_ref(), "via/../root".as_ref()];
        let output = command(&tree.scratch.0, &args)
            .current_dir(&tree.scratch.0)
            .output()
            .expect("the binary starts");
        if looping {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(text(&output.stdout), "");
            assert_eq!(
                text(&output.stderr),
                "model-links: the walk of the root via/../root stops at a looping link\n"
            );
        } else {
            assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
            assert_eq!(text(&output.stdout), PASS);
        }
    }
}

#[test]
fn a_missing_and_an_unknown_command_word_exit_2_with_the_usage() {
    let tree = Tree::new("tool-words");
    for (args, error) in [
        (
            &[][..],
            "model-links: error: the following arguments are required: command\n",
        ),
        (
            &["nope"][..],
            "model-links: error: argument command: invalid choice: 'nope' (choose from 'check')\n",
        ),
    ] {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let output = run(&tree.root, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "", "{args:?}");
        assert_eq!(
            text(&output.stderr),
            format!("usage: model-links [-h] {{check}} ...\n{error}"),
            "{args:?}"
        );
    }
}

#[test]
fn help_prints_the_usage_and_the_help_text_on_standard_output() {
    let tree = Tree::new("tool-help");
    let output = run(&tree.root, &["-h".as_ref()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stderr), "");
    let help = text(&output.stdout);
    let file = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/tools/model_links/help.md"
    ));
    assert_eq!(
        help,
        format!(
            "usage: model-links [-h] {{check}} ...\n\n{file}\npositional arguments:\n  {{check}}\n    \
             check     check the registry against the models, the runner and the code\n\noptional \
             arguments:\n  -h, --help  show this help message and exit\n"
        )
    );
    let spaced = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in [
        "Check that each action of an enrolled TLA+ model names its code site or a declared \
         abstraction.",
        "`check` refuses, with exit 2 and one line per breach naming the row or the action:",
        "- an action without a row, a row for a name that is no action,",
        "- an anchor whose path is other than a tree-relative path spelled without",
        "- a digest other than the item digest, printed beside the row and the anchor.",
        "These end the check with exit 2 and one line: a root that cannot be resolved or whose \
         walk stops at a looping link; a registry that cannot be read",
        "a model the runner refuses to parse or a case with an unknown outcome.",
        "A pass shows that at the checked tree",
    ] {
        assert!(spaced.contains(part), "{part:?} in {help}");
    }
    let output = run(&tree.root, &["check".as_ref(), "-h".as_ref()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output.stdout),
        "usage: model-links check [-h] [--root ROOT]\n\noptional arguments:\n  -h, --help   show \
         this help message and exit\n  --root ROOT\n"
    );
}

/// When `--root` resolves through a link loop, the tool writes one line to standard error and exits 2.
#[test]
fn cyclic_root() {
    let tree = Tree::new("tool-cycle");
    symlink("cycle2", tree.path("cycle")).expect("the first link is made");
    symlink("cycle", tree.path("cycle2")).expect("the second link is made");
    let cycle = tree.path("cycle").into_os_string();
    let output = run(
        &tree.scratch.0,
        &["check".as_ref(), "--root".as_ref(), &cycle],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("model-links: the root cannot be resolved: symlink loop from "),
        "{lines:?}"
    );
}

#[derive(Clone, Copy, Debug)]
enum Sink {
    Full,
    Closed,
    ReadOnly,
    Null,
}

impl Sink {
    /// For `Sink::Closed`, [`unread`] includes `label` in its timeout and poll-error panics.
    fn stdio(self, label: &str) -> Stdio {
        let device = |path: &str| {
            Stdio::from(
                fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .expect("the device opens"),
            )
        };
        match self {
            Self::Full => device("/dev/full"),
            Self::Null => device("/dev/null"),
            Self::ReadOnly => Stdio::from(
                fs::OpenOptions::new()
                    .read(true)
                    .open("/dev/null")
                    .expect("the device opens"),
            ),
            Self::Closed => {
                let pipe = io::pipe().expect("the pipe is made");
                Stdio::from(unread(pipe, label, UNREAD_WITHIN))
            }
        }
    }
}

/// The bound that a caller gives [`unread`] for the last reader of its pipe to close.
pub(crate) const UNREAD_WITHIN: Duration = Duration::from_secs(120);

/// `unread` closes the reading end it is given and returns the writing end once no open file reads
/// the pipe, so a write to it fails with `EPIPE`.
///
/// Dropping the reading end closes this process's descriptor alone. A child that another test
/// thread starts while both ends are open inherits a copy of the reading end and holds it until its
/// `execve`, and a read of this process's descriptors under `/proc` can keep the open file
/// referenced after the drop. A write to the pipe succeeds while either stands, so `unread` returns
/// the writing end only after [`readerless`] confirms that the pipe has no readers.
///
/// # Panics
///
/// `unread` panics if no poll shows the pipe without a reader within `within`, or `poll` fails with
/// an error other than `EINTR`.
pub(crate) fn unread(
    (reader, writer): (io::PipeReader, io::PipeWriter),
    label: &str,
    within: Duration,
) -> io::PipeWriter {
    drop(reader);
    readerless(&writer, label, within);
    writer
}

/// `readerless` returns once every reading end of `writer`'s pipe is closed. `poll` reports
/// `POLLERR` for the writing end of a pipe in that state, the state in which a write fails, and
/// `readerless` waits for that report. It polls once before it tests `within`, so a bound of zero
/// returns for a pipe without a reader. From then on a reader exists again only where a process
/// opens the writing end's entry under `/proc` for reading.
///
/// # Panics
///
/// `readerless` panics with `label` when no poll has reported that state after `within`, an
/// interrupted poll reporting nothing, and when `poll` fails other than by an interrupting signal.
fn readerless(writer: &io::PipeWriter, label: &str, within: Duration) {
    let begun = Instant::now();
    loop {
        let left = within.saturating_sub(begun.elapsed());
        let timeout = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
        let mut state = libc::pollfd {
            fd: writer.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `state` is one initialized `pollfd` that outlives the call, and the count is 1.
        let polled = unsafe { libc::poll(&mut state, 1, timeout) };
        if polled < 0 {
            let error = io::Error::last_os_error();
            assert_eq!(
                error.kind(),
                io::ErrorKind::Interrupted,
                "{label} on Closed: the pipe is polled: {error}"
            );
        } else if state.revents & libc::POLLERR != 0 {
            return;
        }
        assert!(
            !left.is_zero(),
            "{label} on Closed: no poll shows the pipe without a reader within {within:?}"
        );
    }
}

/// A duplicate of the reading end stands in for the copy that a child of another test thread holds
/// until its `execve`. The second wait takes [`UNREAD_WITHIN`]: such a child can hold a copy of
/// either reading end of this case. The closing thread sets `closed` before it drops the last
/// copy, so a wait that returns while the copy is open can read `closed` unset.
#[test]
fn a_pipe_with_a_copy_of_its_reading_end_left_is_not_unread() {
    let (reader, writer) = io::pipe().expect("the pipe is made");
    let copy = reader.try_clone().expect("the reading end is duplicated");
    let mut kept = writer.try_clone().expect("the writing end is duplicated");
    let held =
        std::panic::catch_unwind(move || unread((reader, writer), "tool-held", Duration::ZERO));
    let message = held.expect_err("a pipe with a reader is refused");
    assert_eq!(
        message.downcast_ref::<String>().map(String::as_str),
        Some("tool-held on Closed: no poll shows the pipe without a reader within 0ns")
    );
    kept.write_all(b"x")
        .expect("a pipe with a reader takes a write");
    let closed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let closed = &closed;
        scope.spawn(move || {
            closed.store(true, Ordering::SeqCst);
            drop(copy);
        });
        readerless(&kept, "tool-held", UNREAD_WITHIN);
        assert!(
            closed.load(Ordering::SeqCst),
            "the wait returned ahead of the last copy's close"
        );
    });
    let unwritten = kept.write_all(b"x").map_err(|error| error.kind());
    assert_eq!(unwritten, Err(io::ErrorKind::BrokenPipe));
}

/// The tool's stream that an arm gives its sink. The arm pipes the other stream.
#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

impl Stream {
    fn given(self, sink: Stdio) -> (Stdio, Stdio) {
        match self {
            Self::Out => (sink, Stdio::piped()),
            Self::Err => (Stdio::piped(), sink),
        }
    }

    fn other(self, output: &std::process::Output) -> &[u8] {
        match self {
            Self::Out => &output.stderr,
            Self::Err => &output.stdout,
        }
    }
}

fn kept(_: &Tree) {}

fn unregistered(tree: &Tree) {
    fs::remove_file(tree.path(REGISTRY)).expect("the registry is removed");
}

/// When `model-links` writes to `/dev/full`, a pipe with no reader or a descriptor opened read-only, it
/// exits with status 120 for checks, usage errors and help. Writing to `/dev/null` keeps status 0 for a
/// passing check or help and 2 for a failed check or usage error.
#[test]
fn a_line_that_cannot_be_written_exits_120() {
    let check = |root: &OsStr| vec![os("check"), os("--root"), root.to_owned()];
    let runs: [(&str, Stream, Prepared, Args, u8); 7] = [
        ("tool-unwritten-pass", Stream::Out, kept, check, 0),
        ("tool-unwritten-ended", Stream::Err, unregistered, check, 2),
        ("tool-unwritten-refused", Stream::Err, refusing, check, 2),
        ("tool-unwritten-missing", Stream::Err, kept, |_| vec![], 2),
        (
            "tool-unwritten-unknown",
            Stream::Err,
            kept,
            |_| vec![os("nope")],
            2,
        ),
        (
            "tool-unwritten-help",
            Stream::Out,
            kept,
            |_| vec![os("-h")],
            0,
        ),
        (
            "tool-unwritten-check-help",
            Stream::Out,
            kept,
            |_| vec![os("check"), os("-h")],
            0,
        ),
    ];
    for (label, stream, prepared, args, code) in runs {
        for (sink, expected) in [
            (Sink::Full, 120),
            (Sink::Closed, 120),
            (Sink::ReadOnly, 120),
            (Sink::Null, code),
        ] {
            let tree = passing(label);
            prepared(&tree);
            let args = args(tree.root.as_os_str());
            let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
            let mut started = command(&tree.scratch.0, &args);
            let (out, err) = stream.given(sink.stdio(label));
            let output = started
                .stdout(out)
                .stderr(err)
                .output()
                .unwrap_or_else(|error| panic!("{BINARY}: {error}"));
            assert_eq!(
                output.status.code(),
                Some(i32::from(expected)),
                "{label} on {sink:?}"
            );
            assert_eq!(
                text(stream.other(&output)),
                "",
                "{label} on {sink:?}: the other stream"
            );
        }
    }
}

/// The soft file size limit that [`a_line_appended_to_a_file_at_the_file_size_limit_exits_120`] sets
/// on the tool.
const FILE_LIMIT: usize = 1 << 20;

#[test]
fn a_line_appended_to_a_file_at_the_file_size_limit_exits_120() {
    let runs: [(&str, Stream, Prepared, u8, &str); 2] = [
        ("tool-limit-pass", Stream::Out, kept, 0, PASS),
        ("tool-limit-ended", Stream::Err, unregistered, 2, UNREADABLE),
    ];
    for (label, stream, prepared, code, line) in runs {
        for limited in [true, false] {
            let tree = passing(label);
            prepared(&tree);
            let file = tree.scratch.0.join("appended");
            fs::write(&file, vec![b'x'; FILE_LIMIT]).expect("the file is written");
            let appended = Stdio::from(
                fs::OpenOptions::new()
                    .append(true)
                    .open(&file)
                    .expect("the file opens"),
            );
            let root = tree.root.clone().into_os_string();
            let args: [&OsStr; 3] = ["check".as_ref(), "--root".as_ref(), &root];
            let mut tool = command(&tree.scratch.0, &args);
            let soft = limited.then(|| u64::try_from(FILE_LIMIT).expect("the limit fits"));
            started(&mut tool, libc::SIG_DFL, soft);
            let (out, err) = stream.given(appended);
            let output = tool
                .stdout(out)
                .stderr(err)
                .output()
                .unwrap_or_else(|error| panic!("{BINARY}: {error}"));
            let (expected, added) = if limited { (120, "") } else { (code, line) };
            assert_eq!(
                output.status.code(),
                Some(i32::from(expected)),
                "{label}, limited {limited}: {}",
                output.status
            );
            let bytes = fs::read(&file).expect("the file reads");
            assert_eq!(
                bytes.len(),
                FILE_LIMIT + added.len(),
                "{label}, limited {limited}: the file's length"
            );
            assert!(
                bytes[..FILE_LIMIT].iter().all(|&byte| byte == b'x'),
                "{label}, limited {limited}: the file keeps its first bytes"
            );
            assert_eq!(
                text(&bytes[FILE_LIMIT..]),
                added,
                "{label}, limited {limited}"
            );
            assert_eq!(
                text(stream.other(&output)),
                "",
                "{label}, limited {limited}"
            );
        }
    }
}

#[test]
fn a_registry_value_of_another_shape_is_one_line() {
    let tree = Tree::new("tool-shape");
    let mut data = tree.registry();
    object(&mut data).insert("rows", Value::Object(kestrike_tools::json::Object::new()));
    tree.write_registry(&data);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(
        text(&output.stderr),
        "model-links: verification/models/links.json: models and rows are not lists\n"
    );
}
