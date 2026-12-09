//! The harness's two tools give the frozen scripts' results where a write passes the soft file
//! size limit and where SIGCHLD is ignored. Each case starts the built binary and compares its
//! exit, standard output and standard error with what the script gave in the same start.
//!
//! The recorded results come from `chaos/harness/reach.py` and `chaos/harness/run_scenario.py` at
//! `7592e8ab22ec` under Python 3.9.25, started as `python3 -I -B` through the same shell words:
//! `ulimit -f 0` ahead of the program for the limit, and `env --ignore-signal=CHLD` for the
//! ignored signal. The stand-ins of `id`, `gh` and `aws` are the recorder's.
#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::{chaos_reach_probe, chaos_run_scenario};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ANSWER: &str = "unix user tsw; aws role campaign; github login octo\n";
const ARN: &str = "arn:aws:sts::123456789012:assumed-role/campaign/i-0123456789abcdef0";
const LIMITED: &str = r#"ulimit -f 0; exec "$@""#;
const LEDGER: &str = r#"{"invariants": [], "scenarios": [{"id": "ks-a",
 "judge": "chaos-judge-validity ks-a",
 "load": {"reference": "upload; none", "workers": 1, "batch_s": 1, "for_s": 1},
 "deadline_s": 10, "invariants": []}]}"#;

/// `executable` writes the stand-in at `path` through a child, the one process that holds the
/// file open for writing, so a fork of this process holds no descriptor that makes its `execve`
/// fail with `ETXTBSY`.
fn executable(path: &Path, body: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the stand-in's writer starts");
    let text = format!("#!/bin/sh\n{body}\n");
    std::io::Write::write_all(
        &mut writer.stdin.take().expect("the writer's input is a pipe"),
        text.as_bytes(),
    )
    .expect("the stand-in's text reaches the writer");
    let status = writer.wait().expect("the stand-in's writer is reaped");
    assert!(status.success(), "the stand-in is written: {status}");
}

/// A scratch tree: `bin` with the three stand-ins, and `top` with a ledger of one scenario.
struct Tree(PathBuf);

impl Tree {
    fn new(id: &str) -> Self {
        let scratch = crate::scratch_support::scratch_root();
        let tree = make_temp_dir("chaos-harness-limits-", scratch).expect("the scratch is made");
        for directory in ["bin", "top", "top/chaos"] {
            fs::create_dir(tree.join(directory)).expect("the directory is new");
        }
        fs::write(tree.join("top/chaos/ledger.json"), LEDGER).expect("the ledger");
        executable(&tree.join("bin/id"), id);
        executable(&tree.join("bin/gh"), "echo octo");
        executable(&tree.join("bin/aws"), &format!("echo {ARN}"));
        Self(tree)
    }

    fn tool(&self, leading: &[&str], words: &[&str]) -> Command {
        let (first, rest) = leading.split_first().expect("a leading program");
        let mut command = Command::new(first);
        command.args(rest).arg(BINARY).arg(self.0.join("top"));
        command.args(words).env_clear().stdin(Stdio::null());
        command.env("LC_ALL", "C.UTF-8").env("STAND", &self.0);
        command.env("PATH", self.0.join("bin"));
        command
    }

    fn limited(&self, words: &[&str]) -> Command {
        self.tool(&["/bin/sh", "-c", LIMITED, "sh"], words)
    }

    fn file(&self, name: &str) -> File {
        File::create(self.0.join(name)).expect("the stream's file is made")
    }

    fn held(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("the stream's file reads")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn said(output: &Output) -> (Option<i32>, String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

#[test]
fn the_probe_prints_the_interpreters_lines_for_an_answer_past_the_file_size_limit() {
    let tree = Tree::new("echo tsw");
    let mut probe = tree.limited(&[chaos_reach_probe::NAME, "identity"]);
    let output = probe.stdout(tree.file("out")).output().expect("the probe");
    let lines = "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' \
                 encoding='utf-8'>\nOSError: [Errno 27] File too large\n";
    assert_eq!(said(&output), (Some(120), String::new(), lines.to_owned()));
    assert_eq!(tree.held("out"), "");
}

#[test]
fn a_command_of_the_probe_starts_with_the_file_size_signal_at_its_default_action() {
    let writes = "/usr/bin/dd if=/dev/zero of=\"$STAND/written\" bs=1 count=1 2>/dev/null\n\
                  [ \"$?\" -eq 153 ] && exec /usr/bin/echo tsw\nexit 9";
    let tree = Tree::new(writes);
    let mut probe = tree.limited(&[chaos_reach_probe::NAME, "identity"]);
    let output = probe.output().expect("the probe");
    assert_eq!(said(&output), (Some(0), ANSWER.to_owned(), String::new()));
    assert_eq!(tree.held("written"), "");
}

#[test]
fn the_harness_keeps_its_exit_where_a_line_passes_the_file_size_limit() {
    let tree = Tree::new("echo tsw");
    let harness = chaos_run_scenario::NAME;
    let mut dry = tree.tool(&["/usr/bin/env"], &[harness, "ks-a", "run-1", "--dry-run"]);
    let line = "ks-a: would sweep upload into chaos/runs/run-1\n";
    let output = dry.output().expect("the harness");
    assert_eq!(said(&output), (Some(0), line.to_owned(), String::new()));
    let mut dry = tree.limited(&[harness, "ks-a", "run-1", "--dry-run"]);
    let output = dry.stdout(tree.file("out")).output().expect("the harness");
    assert_eq!(said(&output), (Some(0), String::new(), String::new()));
    assert_eq!(tree.held("out"), "");
    let mut refused = tree.limited(&[harness, "ks-zz", "run-1", "--dry-run"]);
    let output = refused.stderr(tree.file("err")).output();
    let output = output.expect("the harness");
    assert_eq!(said(&output), (Some(2), String::new(), String::new()));
    assert_eq!(tree.held("err"), "");
}

/// With descriptor 1 or 2 open read-only on a regular file, the frozen scripts gave exit 120 for
/// an answer, a help text, a cause line and a usage error, with the interpreter's two lines on
/// standard error when standard output was read-only, and kept exit 0 for a dry run's
/// line and exit 2 for a refusal.
#[test]
fn a_read_only_standard_stream_gives_the_scripts_exits() {
    let tree = Tree::new("echo tsw");
    drop(tree.file("ro"));
    let read_only = || File::open(tree.0.join("ro")).expect("the file opens for reading");
    let unflushed = "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' \
                     encoding='utf-8'>\nOSError: [Errno 9] Bad file descriptor\n";
    let (probe, harness) = (chaos_reach_probe::NAME, chaos_run_scenario::NAME);
    let plain = ["/usr/bin/env"];
    let output: [(&[&str], Option<i32>, &str); 3] = [
        (&[probe, "identity"], Some(120), unflushed),
        (&[harness, "--help"], Some(120), unflushed),
        (&[harness, "ks-a", "run-1", "--dry-run"], Some(0), ""),
    ];
    for (words, exit, err) in output {
        let mut tool = tree.tool(&plain, words);
        let ran = tool.stdout(read_only()).output().expect("the tool");
        assert_eq!(
            said(&ran),
            (exit, String::new(), err.to_owned()),
            "{words:?}"
        );
    }
    let error: [(&[&str], Option<i32>); 3] = [
        (&[probe, "aws", "nothing"], Some(120)),
        (&[harness], Some(120)),
        (&[harness, "ks-zz", "run-1", "--dry-run"], Some(2)),
    ];
    for (words, exit) in error {
        let mut tool = tree.tool(&plain, words);
        let ran = tool.stderr(read_only()).output().expect("the tool");
        assert_eq!(
            said(&ran),
            (exit, String::new(), String::new()),
            "{words:?}"
        );
    }
    assert_eq!(tree.held("ro"), "");
}

#[test]
fn the_probe_reads_each_exit_as_0_under_an_ignored_sigchld() {
    let tree = Tree::new("echo tsw; exit 7");
    executable(&tree.0.join("bin/gh"), "echo octo; exit 3");
    executable(&tree.0.join("bin/aws"), &format!("echo {ARN}; exit 5"));
    let words = [chaos_reach_probe::NAME, "identity"];
    let ignored = ["/usr/bin/env", "--ignore-signal=CHLD"];
    let output = tree.tool(&ignored, &words).output().expect("the probe");
    assert_eq!(said(&output), (Some(0), ANSWER.to_owned(), String::new()));
    let default = ["/usr/bin/env", "--default-signal=CHLD"];
    let output = tree.tool(&default, &words).output().expect("the probe");
    let cause = "reach: cannot read the Unix user from id -un\n";
    assert_eq!(said(&output), (Some(2), String::new(), cause.to_owned()));
}

/// Under `env --ignore-signal=CHLD` with `PATH=/nonexistent`, the frozen script's `identity`
/// gave exit 2 and `reach: cannot run id: FileNotFoundError` under `python3 -I -B`.
#[test]
fn a_start_that_fails_under_an_ignored_sigchld_is_the_scripts_refusal() {
    let tree = Tree::new("echo tsw");
    let words = [chaos_reach_probe::NAME, "identity"];
    let ignored = ["/usr/bin/env", "--ignore-signal=CHLD"];
    let mut probe = tree.tool(&ignored, &words);
    let output = probe
        .env("PATH", "/nonexistent")
        .output()
        .expect("the probe");
    let cause = "reach: cannot run id: FileNotFoundError\n";
    assert_eq!(said(&output), (Some(2), String::new(), cause.to_owned()));
}

/// `installed` holds where the C library builds a locale object for `name`.
fn installed(name: &str) -> bool {
    let name = std::ffi::CString::new(name).expect("a locale name holds no NUL");
    // SAFETY: `newlocale` reads the NUL-terminated `name`, which lives through the call, and takes
    // a null base. A locale object it returns is freed once, here, and used nowhere else.
    unsafe {
        let locale = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return false;
        }
        libc::freelocale(locale);
        true
    }
}

/// Each row holds a locale, the codec's name in the first line of a failed flush, and the bytes
/// in the answer for each role: `campaña`, then `campж`, `None` where the frozen script gave
/// exit 2 and `reach: stopped by UnicodeEncodeError`. The script ran under `python3 -I -B` with
/// `LC_ALL` set to the locale: `identity` with the role's UTF-8 bytes in the caller's ARN,
/// `identity` with standard output on `/dev/full`, and the harness's `--help` with standard
/// output on `/dev/full`. The test requires every listed locale on the host and fails with the
/// locale's name where one is absent.
#[test]
fn the_answer_and_a_failed_flush_take_the_codec_of_the_locale() {
    type Role = Option<&'static [u8]>;
    let rows: [(&str, &str, Role, Role); 6] = [
        ("en_US.iso88591", "iso8859-1", Some(b"campa\xf1a"), None),
        ("ru_RU.koi8r", "koi8-r", None, Some(b"camp\xd6")),
        ("zh_CN.gb2312", "gb2312", None, Some(b"camp\xa7\xd8")),
        ("C", "utf-8", Some(b"campa\xc3\xb1a"), Some(b"camp\xd0\xb6")),
        (
            "POSIX",
            "utf-8",
            Some(b"campa\xc3\xb1a"),
            Some(b"camp\xd0\xb6"),
        ),
        (
            "en_US.utf8",
            "utf-8",
            Some(b"campa\xc3\xb1a"),
            Some(b"camp\xd0\xb6"),
        ),
    ];
    let (probe, harness) = (chaos_reach_probe::NAME, chaos_run_scenario::NAME);
    let plain = ["/usr/bin/env"];
    let full = || {
        let mut options = fs::OpenOptions::new();
        options
            .write(true)
            .open("/dev/full")
            .expect("the full device opens")
    };
    for (locale, codec, tilde, zhe) in rows {
        assert!(installed(locale), "the case needs the locale {locale}");
        let unflushed = format!(
            "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' \
             encoding='{codec}'>\nOSError: [Errno 28] No space left on device\n"
        );
        let raised = "reach: stopped by UnicodeEncodeError\n";
        for (octal, role) in [(r"campa\303\261a", tilde), (r"camp\320\266", zhe)] {
            let tree = Tree::new("echo tsw");
            let arn = format!("arn:aws:sts::123456789012:assumed-role/{octal}/i-0123456789abcdef0");
            executable(&tree.0.join("bin/aws"), &format!("printf '{arn}\\n'"));
            let mut tool = tree.tool(&plain, &[probe, "identity"]);
            let ran = tool.env("LC_ALL", locale).output().expect("the probe");
            let answer = role.map(|role| {
                let (head, tail) = (b"unix user tsw; aws role ", b"; github login octo\n");
                [&head[..], role, &tail[..]].concat()
            });
            let expected = match answer {
                Some(answer) => (Some(0), answer, Vec::new()),
                None => (Some(2), Vec::new(), raised.as_bytes().to_vec()),
            };
            assert_eq!(
                (ran.status.code(), ran.stdout, ran.stderr),
                expected,
                "{locale} {octal}"
            );
            let mut tool = tree.tool(&plain, &[probe, "identity"]);
            let ran = tool.env("LC_ALL", locale).stdout(full()).output();
            let flushed = match role {
                Some(_) => (Some(120), String::new(), unflushed.clone()),
                None => (Some(2), String::new(), raised.to_owned()),
            };
            assert_eq!(said(&ran.expect("the probe")), flushed, "{locale} {octal}");
        }
        let tree = Tree::new("echo tsw");
        let mut tool = tree.tool(&plain, &[harness, "--help"]);
        let ran = tool.env("LC_ALL", locale).stdout(full()).output();
        assert_eq!(
            said(&ran.expect("the harness")),
            (Some(120), String::new(), unflushed),
            "{locale}"
        );
    }
}

/// Each row holds a locale and the UTF-8 bytes the frozen script wrote on standard error for the
/// byte 0xE9 in an argument under `python3 -I -B` with `LC_ALL` set to the locale: a run id
/// `r\xE9`, a scenario `\xE9`, a defect `d\xE9`, and an archive `a\xE9` in the working
/// directory, which the script names by its resolved path. Each
/// start exited with 2 and wrote nothing on standard output.
#[test]
fn a_refusal_names_an_argument_as_the_codec_of_the_locale_decodes_it() {
    use std::os::unix::ffi::OsStrExt as _;

    let rows: [(&str, &[u8]); 5] = [
        ("en_US.iso88591", b"\xc3\xa9"),
        ("ru_RU.koi8r", b"\xd0\x98"),
        ("zh_CN.gb2312", br"\udce9"),
        ("C", br"\udce9"),
        ("en_US.utf8", br"\udce9"),
    ];
    let harness = chaos_run_scenario::NAME;
    let rule = b": lowercase letters and digits joined by single hyphens\n";
    let word = |bytes: &'static [u8]| std::ffi::OsStr::from_bytes(bytes);
    for (locale, shown) in rows {
        assert!(installed(locale), "the case needs the locale {locale}");
        let tree = Tree::new("echo tsw");
        let refused = |words: &[&std::ffi::OsStr], line: Vec<u8>| {
            let mut tool = tree.tool(&["/usr/bin/env"], &[harness]);
            let ran = tool.args(words).env("LC_ALL", locale).current_dir(&tree.0);
            let ran = ran.output().expect("the harness");
            assert_eq!(
                (ran.status.code(), ran.stdout, ran.stderr),
                (Some(2), Vec::new(), line),
                "{locale} {words:?}"
            );
        };
        let dry = word(b"--dry-run");
        let line = [b"run_scenario: run id 'r", shown, b"' is no id", &rule[..]].concat();
        refused(&[word(b"ks-a"), word(b"r\xe9"), dry], line);
        let line = [
            b"run_scenario: no scenario '",
            shown,
            b"' in chaos/ledger.json\n",
        ]
        .concat();
        refused(&[word(b"\xe9"), word(b"run-1"), dry], line);
        let label = b"' is no profile name or label";
        let line = [b"run_scenario: defect 'd", shown, label, &rule[..]].concat();
        let control = [word(b"--control"), word(b"d\xe9")];
        refused(
            &[word(b"ks-a"), word(b"run-1"), dry, control[0], control[1]],
            line,
        );
        let resolved = fs::canonicalize(&tree.0).expect("the tree resolves");
        let record = b" holds no build record: --archive names what campaign sim archive wrote\n";
        let head = [b"run_scenario: ", resolved.as_os_str().as_bytes(), b"/a"].concat();
        let line = [&head[..], shown, &record[..]].concat();
        let archive = [word(b"--archive"), word(b"a\xe9")];
        let rest = [
            word(b"--campaign"),
            word(b"c"),
            word(b"--roots"),
            word(b"r"),
        ];
        let run = [word(b"ks-a"), word(b"run-1"), archive[0], archive[1]];
        refused(&[&run[..], &rest[..]].concat(), line);
    }
}
