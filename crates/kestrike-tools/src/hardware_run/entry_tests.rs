//! Each preflight gets a private artifact directory and observer log. Only a child changes SIGXFSZ.
//!
//! The replay cases hold the tool to the rows of `inputs_recorded.json`, which a recorder took
//! from the script at the recorded commit. The document's head holds the recorder's program, the
//! blob of each file it loaded and, under `in_source`, each value this file holds in the place of
//! a recorded one. A later change that departs from a rule of that script by intent retires the
//! rows the rule decides in the same change, names each with the reason, lowers the pin of the
//! rows' family, and leaves the earlier rows to the history.

use super::super::case::tests::{Family, admitted, each_alteration_is_refused, mark};
use super::*;
use crate::hardware_lane::recorded::MANIFEST_SHA256;
use crate::hardware_run::recorded::{MANIFEST, SCRIPTS};
use crate::paths::tests::Scratch;
use crate::restart::{rerun, started_again};
use crate::{environ, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const DATA: &str = include_str!("inputs_recorded.json");
const PLATFORM: &str = "x86_64-nitro-ebs";
/// The answer of the stand-in registry, which the recorder's stand-in gives in the same words.
const REFUSED: &str = "the registry was refused: a fixed answer";
const TOKEN: &str = "KESTRIKE_TOOLS_ROLE_PREFLIGHT";

const RUN: &[&str] = &["args", "result", "log", "written"];
const STREAM: &[&str] = &["code", "stdout_hex", "error", "log", "written"];
const fn family(name: &'static str, rows: usize, outputs: &'static [&'static str]) -> Family {
    Family {
        name,
        rows,
        outputs,
    }
}
const FAMILIES: [Family; 14] = [
    family("usage", 26, RUN),
    family("help", 1, RUN),
    family("refusal", 15, RUN),
    family(
        "manifest",
        32,
        &["edits", "args", "result", "log", "written"],
    ),
    family(
        "environment",
        9,
        &["path", "content", "result", "log", "written"],
    ),
    family(
        "verdict",
        3,
        &["args", "result", "log", "written", "platform_variable"],
    ),
    family("options", 3, &["args", "platform_variable", "parsed"]),
    family("assignments", 2, &["role", "content", "said"]),
    family("wait", 3, &["profile", "role", "seconds"]),
    family("runtime", 3, RUN),
    family("encoding", 3, STREAM),
    family("nul", 3, RUN),
    family("locale", 2, STREAM),
    family(
        "depth",
        1,
        &["depth", "exit", "stdout", "error", "unchanged", "written"],
    ),
];

/// The marks of the head's `in_source`, one for each value this file holds in the place of a
/// recorded one.
const MARKS: [&str; 17] = [
    "1_0",
    "depth",
    "encoding",
    "episode",
    "limit",
    "locale",
    "loop",
    "missing",
    "nesting",
    "nul",
    "options",
    "prepared",
    "private",
    "repr",
    "undecodable",
    "usage",
    "writer",
];

fn blobs() -> [(&'static str, &'static str); 4] {
    [SCRIPTS[0], SCRIPTS[1], SCRIPTS[2], MANIFEST]
}

/// The recorded document, admitted: its head names the recorded commit and blobs, each family holds
/// its pinned count of rows, and each row holds its outputs.
fn document() -> Value {
    match admitted(DATA, &blobs(), &FAMILIES, &MARKS) {
        Ok(document) => Value::Object(document),
        Err(error) => panic!("{error}"),
    }
}

/// `stated` holds the head to the mark `name`, under which the source states the value that
/// follows the call in the place of a recorded one.
fn stated(name: &str) {
    let Value::Object(document) = document() else {
        unreachable!("an admitted document")
    };
    assert!(!mark(&document, name).is_empty());
}

#[test]
fn the_document_of_another_provenance_or_short_of_a_row_or_an_output_is_refused() {
    each_alteration_is_refused(DATA, &blobs(), &FAMILIES, &MARKS);
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn parsed(s: &str) -> Value {
    json::parse(s).unwrap()
}
fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).get(k).unwrap()
}
fn list(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected array")
    };
    a
}
fn string(v: &Value) -> &str {
    let Value::String(s) = v else {
        panic!("expected text")
    };
    s.to_str().unwrap()
}
fn manifest() -> Value {
    parsed(&fs::read_to_string(hl::manifest_path(&top())).unwrap())
}
fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}
fn role_args(profile: &str, role: &str) -> Vec<OsString> {
    words(&["--profile", profile, "--role", role, "--platform", PLATFORM])
}
fn given(args: &[OsString]) -> Options {
    let Parsed::Run(args) = read(&top(), args, || {
        (std::time::UNIX_EPOCH + Duration::new(7, 13), 41)
    }) else {
        panic!("expected valid options")
    };
    args
}

fn xfsz_handler() -> libc::sighandler_t {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action queries SIGXFSZ. A successful call initializes `action` before the read.
    unsafe {
        assert_eq!(
            libc::sigaction(libc::SIGXFSZ, std::ptr::null(), action.as_mut_ptr()),
            0
        );
        action.assume_init().sa_sigaction
    }
}

fn in_role(name: &str, run_case: impl FnOnce()) {
    let case = format!("{}::{name}", module_path!().split_once("::").unwrap().1);
    if std::env::args_os()
        .skip(1)
        .eq(words(&["--exact", "--test-threads=1", &case]))
        && started_again(TOKEN).is_some()
    {
        assert_eq!(std::env::var("KESTRIKE_MAPPINGS").unwrap(), "ambient");
        crate::process::ignore_file_size_signal().unwrap();
        assert_eq!(xfsz_handler(), libc::SIG_IGN);
        run_case();
    } else {
        let work = Scratch::new("input-child");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .current_dir(&work.0)
            .env("TMPDIR", work.0.parent().unwrap())
            .env_remove("KESTRIKE_EMPTY")
            .env("KESTRIKE_X", "pinned")
            .env("KESTRIKE_B", "ambient-b")
            .env("KESTRIKE_Z", "ambient-z");
        command
            .env_remove("KESTRIKE_HARDWARE_PLATFORM")
            .env("KESTRIKE_MAPPINGS", "ambient");
        if name == "an_empty_platform_variable_names_the_empty_row" {
            command.env("KESTRIKE_HARDWARE_PLATFORM", "");
        } else if name == "a_prepared_role_ends_before_opening_its_run" {
            command.env("KESTRIKE_HARDWARE_PLATFORM", PLATFORM);
        }
        rerun(command, module_path!(), name, TOKEN);
        println!(
            "launcher has default SIGXFSZ: {}",
            xfsz_handler() == libc::SIG_DFL
        );
    }
}

struct Place(Scratch);

impl Place {
    fn new() -> Self {
        let p = Self(Scratch::new("role-input"));
        fs::create_dir(p.at("artifacts")).unwrap();
        p
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }
    fn root(&self) -> &str {
        self.0.0.to_str().unwrap()
    }
    fn expand(&self, s: &str) -> String {
        s.replace("{root}", self.root())
    }
    fn args(&self, row: &Value) -> Vec<OsString> {
        list(field(row, "args"))
            .iter()
            .map(|v| self.expand(string(v)).into())
            .collect()
    }
    fn artifacts(&self) -> Vec<PathBuf> {
        fn visit(root: &Path, rel: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(root.join(rel)).unwrap() {
                let entry = entry.unwrap();
                let path = rel.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    visit(root, &path, found);
                }
                found.push(path);
            }
        }
        let mut found = Vec::new();
        visit(&self.at("artifacts"), Path::new(""), &mut found);
        found.sort();
        found
    }
    /// The control in `a_prepared_role_ends_before_opening_its_run` plants both a run directory and a receipt.
    fn unchanged<T>(&self, operation: impl FnOnce() -> T) -> Result<T, Vec<PathBuf>> {
        let before = self.artifacts();
        let result = operation();
        let after = self.artifacts();
        if before == after {
            Ok(result)
        } else {
            Err(after)
        }
    }
    fn arguments(&self, arguments: &[OsString], observed: bool) -> Vec<OsString> {
        let mut args = words(&["--episode", "sample", "--artifacts"]);
        args.push(self.at("artifacts").into());
        if observed {
            args.extend(["--observer".into(), self.at("obs").into()]);
        }
        args.extend_from_slice(arguments);
        args
    }
    fn invoke(
        &self,
        args: &[OsString],
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> io::Result<u8> {
        let kernel = Kernel::new(std::array::from_fn(|_| Text::new()), Text::new(), 0, [0, 0]);
        let host = RoleHost {
            proc_root: &self.at("proc"),
            sys_root: &self.at("sys"),
            boot: &self.at("boot"),
            kernel: &kernel,
        };
        self.unchanged(|| {
            run(
                &top(),
                args,
                &host,
                |_| -> Result<Object, String> { Err(REFUSED.to_owned()) },
                out,
                err,
            )
        })
        .expect("preflight changed the artifact tree")
    }
    fn call(&self, arguments: &[OsString]) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self
            .invoke(&self.arguments(arguments, true), &mut out, &mut err)
            .unwrap();
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }
    fn log(&self) -> Option<String> {
        match fs::read_to_string(self.at("obs/sample.jsonl")) {
            Ok(s) => Some(s),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => panic!("observer read failed: {e}"),
        }
    }
    /// `end` holds the log to one `end` event of status 2 for the role, the event of a refusal
    /// whose words no row holds.
    fn end(&self, profile: &str, role: &str) {
        let log = self.log().expect("observer log");
        assert_eq!(log.lines().count(), 1);
        assert!(log.ends_with('\n'));
        let event = parsed(&log);
        assert_eq!(object(&event).len(), 9);
        for k in ["host", "monotonic_ns", "wall_diagnostic"] {
            field(&event, k);
        }
        for (k, v) in [
            ("episode", "sample"),
            ("profile", profile),
            ("role", role),
            ("kind", "end"),
        ] {
            assert_eq!(string(field(&event, k)), v, "{k}");
        }
        assert_eq!(field(&event, "ordinal"), &parsed("1"));
        assert_eq!(field(&event, "status"), &parsed("2"));
    }
    /// `written` holds the entries under the artifact directory to the row's recorded `written`.
    fn written(&self, row: &Value) {
        let entries = self.artifacts();
        let names = entries
            .iter()
            .map(|path| Value::String(Text::from_os(path.as_os_str())));
        assert_eq!(&Value::Array(names.collect()), field(row, "written"));
    }
    /// `left` holds the observer log's events and the artifact directory's entries to the row's
    /// recorded `log` and `written`. Each event's host name and two clock readings are the call's
    /// own, and the row records null for them.
    fn left(&self, row: &Value) {
        let mut events = Vec::new();
        for line in self.log().unwrap_or_default().lines() {
            let Value::Object(mut event) = parsed(line) else {
                panic!("an event is an object")
            };
            for incidental in ["host", "monotonic_ns", "wall_diagnostic"] {
                let read = event.get(incidental);
                assert!(
                    read.is_some_and(|read| *read != Value::Null),
                    "{incidental}"
                );
                event.insert(incidental, Value::Null);
            }
            events.push(Value::Object(event));
        }
        assert_eq!(
            json::text_sorted(&Value::Array(events)),
            json::text_sorted(field(row, "log"))
        );
        self.written(row);
    }
    /// `agreed` calls the tool with `args` and holds its status, its two streams, the log and the
    /// artifact directory to the row.
    fn agreed(&self, args: &[OsString], row: &Value) {
        let [code, out, err] = list(field(row, "result")) else {
            panic!("exit and two streams")
        };
        let said = self.call(args);
        assert_eq!(parsed(&said.0.to_string()), *code);
        assert_eq!(said.1, self.expand(string(out)));
        assert_eq!(said.2, self.expand(string(err)));
        self.left(row);
    }
    /// `rejected` is [`Place::agreed`] for a refusal, with the tool's own sentence in the place of
    /// a recorded line that holds an exception's text or an escape.
    fn rejected(&self, args: &[OsString], row: &Value) {
        let [code, line, error] = list(field(row, "result")) else {
            panic!("exit and two streams")
        };
        let recorded = string(line);
        let want = if recorded.starts_with("rejected input: FileNotFoundError: ") {
            stated("missing");
            format!(
                "rejected input: the hardware manifest {} cannot be read: No such file or directory (os error 2)\n",
                Text::from_os(self.at("missing").as_os_str()).repr()
            )
        } else if recorded.starts_with("rejected input: UnicodeDecodeError: ") {
            stated("undecodable");
            self.expand("rejected input: role environment {root}/undecodable is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0\n")
        } else if recorded.contains(" is unreadable: [Errno 13] ") {
            stated("private");
            self.expand("rejected input: role environment {root}/private is unreadable: Permission denied (os error 13)\n")
        } else if recorded.contains(r"\u0378") {
            stated("repr");
            self.expand(&recorded.replace(r"\u0378", "\u{378}"))
        } else {
            self.expand(recorded)
        };
        let (actual, out, err) = self.call(args);
        assert_eq!(parsed(&actual.to_string()), *code);
        assert_eq!(out, want);
        assert_eq!(err, string(error));
        self.left(row);
    }
}

/// Removing the help or unknown option lets the same observer record the missing platform refusal.
#[test]
fn usage_faults_and_help_end_at_the_option_reader() {
    in_role("usage_faults_and_help_end_at_the_option_reader", || {
        let rows = document();
        let usage = list(field(&rows, "usage"));
        stated("usage");
        let p = Place::new();
        for row in usage {
            let args = p.args(row);
            let (code, out, err) = p.call(&args);
            let expected = list(field(row, "result"));
            assert_eq!(parsed(&code.to_string()), expected[0], "{args:?}");
            assert_eq!(out, string(&expected[1]));
            let (_, sentence) = string(&expected[2]).split_once(": error: ").unwrap();
            let want = if object(row).get("stderr_encoding").is_some() {
                stated("repr");
                assert_eq!(string(field(row, "stderr_encoding")), "ascii");
                assert!(sentence.contains(r"caf\xe9"));
                sentence.replace(r"\xe9", "é")
            } else {
                sentence.replace(r"\u0378", "\u{378}")
            };
            assert_eq!(
                err.split_once(": error: ").unwrap().1.as_bytes(),
                want.as_bytes(),
                "{args:?}"
            );
            p.left(row);
        }
        let [row] = list(field(&rows, "help")) else {
            panic!("one help row")
        };
        let help = p.args(row);
        let (code, out, err) = p.call(&help);
        let expected = list(field(row, "result"));
        assert_eq!(parsed(&code.to_string()), expected[0]);
        assert_eq!(err, string(&expected[2]));
        for word in string(&expected[1])
            .split_whitespace()
            .filter(|s| s.starts_with("--"))
        {
            assert!(out.contains(word.trim_end_matches(']')), "missing {word}");
        }
        p.left(row);
        let args = &help[..help.len() - 1];
        assert_eq!(help.last().unwrap(), "-h");
        assert_eq!(p.call(args).0, 2);
        p.end("spdk-volume", "owner");
    });
}

#[test]
fn every_refusal_uses_the_requested_role_for_its_end() {
    in_role("every_refusal_uses_the_requested_role_for_its_end", || {
        let rows = document();
        for row in list(field(&rows, "refusal")) {
            let p = Place::new();
            if object(row).get("loop") == Some(&Value::Bool(true)) {
                std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
            }
            if let Some(hex) = object(row).get("hex") {
                fs::write(
                    p.at("undecodable"),
                    [u8::from_str_radix(string(hex), 16).unwrap()],
                )
                .unwrap();
            }
            p.rejected(&p.args(row), row);
        }
    });
}

fn edit_manifest(m: &mut Value, edit: &Value) {
    let args = list(edit);
    let (key, parents) = list(&args[0]).split_last().unwrap();
    let mut at = m;
    for key in parents {
        at = match at {
            Value::Object(o) => o.get_mut(string(key)).unwrap(),
            Value::Array(a) => &mut a[json::text(key).parse::<usize>().unwrap()],
            _ => panic!("path leaves manifest"),
        };
    }
    if let Value::Array(a) = at {
        a[json::text(key).parse::<usize>().unwrap()] = parsed(string(&args[1]));
        return;
    }
    let Value::Object(obj) = at else {
        panic!("expected object")
    };
    match args.get(1) {
        Some(v) => obj.insert(string(key), parsed(string(v))),
        None => {
            obj.remove(string(key)).unwrap();
        }
    }
}

fn malformed(rows: &[Value]) {
    for row in rows {
        let mut m = manifest();
        for edit in list(field(row, "edits")) {
            edit_manifest(&mut m, edit);
        }
        let p = Place::new();
        fs::write(p.at("manifest"), json::text(&m)).unwrap();
        p.rejected(&p.args(row), row);
    }
}

#[test]
fn a_case_naming_half_a_channel_is_rejected() {
    in_role("a_case_naming_half_a_channel_is_rejected", || {
        let rows = document();
        malformed(&list(field(&rows, "manifest"))[..1]);
    });
}

#[test]
fn a_malformed_manifest_is_rejected() {
    in_role("a_malformed_manifest_is_rejected", || {
        let rows = document();
        malformed(&list(field(&rows, "manifest"))[1..]);
    });
}

/// The lane's start reads the manifest through the shared check, so a case that can receive both
/// selectors of its mappings file ends the role as rejected input ahead of its run: the release
/// case of the committed profile `prerequisites` names `KESTRIKE_RELEASE_STATE_DIR`, and with
/// `KESTRIKE_MAPPINGS` in its role's `env` the role exits 2 with the check's sentence, records its
/// end alone and writes no artifact.
#[test]
fn a_case_with_both_selectors_of_its_mappings_file_is_rejected_ahead_of_the_run() {
    let name = "a_case_with_both_selectors_of_its_mappings_file_is_rejected_ahead_of_the_run";
    in_role(name, || {
        let row = parsed(
            r#"{"edits": [[["profiles", "prerequisites", "roles", "host", "env"],
                           "{\"KESTRIKE_MAPPINGS\": \"/var/lib/kestrike/mappings\"}"]],
                "args": ["--profile", "prerequisites", "--role", "host", "--manifest",
                         "{root}/manifest"],
                "result": [2, "rejected input: malformed hardware manifest: case bind::group_hardware_tests::a_device_only_holder_refuses_release names both KESTRIKE_MAPPINGS and KESTRIKE_RELEASE_STATE_DIR, two selectors of its mappings file\n", ""],
                "log": [{"episode": "sample", "host": null, "kind": "end", "monotonic_ns": null,
                         "ordinal": 1, "profile": "prerequisites", "role": "host", "status": 2,
                         "wall_diagnostic": null}],
                "written": []}"#,
        );
        malformed(std::slice::from_ref(&row));
    });
}

/// The refusal ahead of a role is one line whatever a name in it holds. The manifest declares an
/// empty profile under a name that holds a carriage return and a line feed, U+2028 and the
/// no-break space U+00A0, and the check's refusal names that profile as the manifest does. A `run`
/// that writes the refusal as it stands writes more than one line here. One that replaces a line
/// feed alone leaves the carriage return and U+2028, at each of which a reader of lines ends a
/// line, and one that writes the line through `text::escaped` writes U+00A0 as `\xa0`.
#[test]
fn a_name_that_holds_a_line_feed_leaves_the_refusal_on_one_line() {
    let name = "a_name_that_holds_a_line_feed_leaves_the_refusal_on_one_line";
    in_role(name, || {
        let row = parsed(
            r#"{"edits": [[["profiles", "a\r\nb\u2028c\u00a0d"], "{}"]],
                "args": ["--profile", "spdk-volume", "--role", "owner", "--manifest",
                         "{root}/manifest"],
                "result": [2, "rejected input: malformed hardware manifest: profile a\\r\\nb\\u2028c\u00a0d\n", ""],
                "log": [{"episode": "sample", "host": null, "kind": "end", "monotonic_ns": null,
                         "ordinal": 1, "profile": "spdk-volume", "role": "owner", "status": 2,
                         "wall_diagnostic": null}],
                "written": []}"#,
        );
        malformed(std::slice::from_ref(&row));
    });
}

#[test]
fn the_wait_counts_every_predecessor_case_deadline_and_its_observer_waits() {
    let rows = document();
    let doc = manifest();
    for row in list(field(&rows, "wait")) {
        let [p, r, seconds] = list(row) else {
            panic!("profile, role, seconds")
        };
        let roles = object(field(field(field(&doc, "profiles"), string(p)), "roles"));
        assert_eq!(
            readiness_wait(
                &Text::from(string(p)),
                &Text::from(string(r)),
                roles,
                roles.get(string(r)).unwrap()
            ),
            json::text(seconds).parse::<f64>().unwrap()
        );
    }
    let roles = parsed(
        r#"{"client":{"after":"owner"},"owner":{"cases":[{"deadline":1e308},{"deadline":1e308}]}}"#,
    );
    assert_eq!(
        readiness_wait(
            &Text::from("p"),
            &Text::from("client"),
            object(&roles),
            field(&roles, "client")
        ),
        f64::INFINITY
    );
}

#[test]
fn a_refused_role_file_still_records_the_role_s_end() {
    in_role("a_refused_role_file_still_records_the_role_s_end", || {
        let rows = document();
        let row = &list(field(&rows, "environment"))[0];
        assert_eq!(string(field(row, "path")), "relative");
        let p = Place::new();
        let (_, args) = file_args(&p, row);
        p.rejected(&args, row);
    });
}

fn file_args(p: &Place, row: &Value) -> (PathBuf, Vec<OsString>) {
    let path = PathBuf::from(p.expand(string(field(row, "path"))));
    if let Value::String(content) = field(row, "content") {
        fs::write(&path, content.to_str().unwrap()).unwrap();
    }
    if path.ends_with("fifo") {
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` owns the terminated pathname throughout `mkfifo`.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }
    if path.ends_with("directory") {
        fs::create_dir(&path).unwrap();
    }
    if path.ends_with("private") {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    }
    let mut args = role_args("spdk-containment", "owner");
    args.extend(["--environment".into(), path.clone().into()]);
    (path, args)
}

#[test]
fn recorded_role_files_require_their_own_inputs() {
    in_role("recorded_role_files_require_their_own_inputs", || {
        let data = document();
        let rows = list(field(&data, "environment"));
        for row in rows.iter().filter(|r| object(r).get("pairs").is_none()) {
            let p = Place::new();
            let (path, args) = file_args(&p, row);
            if path.ends_with("private") && fs::File::open(&path).is_ok() {
                // This process opens a file of mode 000, as the superuser does, and reads its line.
                let line = format!(
                    "rejected input: role environment {} line 1 is not an KESTRIKE_ assignment\n",
                    path.display()
                );
                assert_eq!(p.call(&args), (2, line, String::new()));
                p.left(row);
            } else {
                let result = field(row, "result");
                assert_eq!(
                    format!("rejected input: {}\n", string(field(row, "reason"))),
                    string(&list(result)[1])
                );
                p.rejected(&args, row);
            }
        }
    });
}

#[test]
fn prepared_inputs_use_the_recorded_pairs_and_digest() {
    in_role("prepared_inputs_use_the_recorded_pairs_and_digest", || {
        let data = document();
        let mut passing = list(field(&data, "environment"))
            .iter()
            .filter(|r| object(r).get("pairs").is_some());
        let row = passing.next().unwrap();
        assert!(passing.next().is_none());
        let p = Place::new();
        let (_, mut args) = file_args(&p, row);
        p.agreed(&args, row);
        args.extend(words(&["--episode", "fixed"]));
        let opts = given(&args);
        let interrupt = Interrupt::new();
        let ambient = OnceCell::new();
        let lane = prepare(&opts, &interrupt, &ambient).unwrap();
        let snapshot = ambient.get().unwrap();
        let mut expected = snapshot.clone();
        for (k, v) in object(field(row, "pairs")).iter() {
            let name = k.to_str().unwrap();
            expected.retain(|(n, _)| n != name);
            expected.push((name.into(), string(v).into()));
        }
        expected.sort();
        let mut actual = lane.environment;
        actual.sort();
        assert_eq!(actual, expected);
        for (name, value) in object(field(row, "run")).iter() {
            assert_eq!(lane.run.record().get_text(name), Some(value), "{name}");
        }
        assert_eq!(object(field(row, "run")).len(), 2);
        // The recorded digest is of the manifest at the recorded commit, and the lane's is of the
        // manifest it read.
        let digest = |bytes: &[u8]| parsed(&format!("{:?}", crate::python::hexdigest(bytes)));
        let Value::Object(mut receipt) = field(row, "receipt").clone() else {
            panic!("a recorded receipt")
        };
        let Some(Value::Object(section)) = receipt.get_mut("hardware") else {
            panic!("a recorded section")
        };
        assert_eq!(
            section.get("manifest_sha256"),
            Some(&parsed(&format!("{MANIFEST_SHA256:?}")))
        );
        section.insert(
            "manifest_sha256",
            digest(&fs::read(&opts.manifest).unwrap()),
        );
        assert_eq!(
            json::text_sorted(&Value::Object(lane.receipt)).replace(p.root(), "{root}"),
            json::text_sorted(&Value::Object(receipt))
        );
        assert_eq!(
            environ::get(snapshot, "KESTRIKE_MAPPINGS").unwrap(),
            "ambient"
        );
    });
}

#[test]
fn a_prepared_role_ends_before_opening_its_run() {
    in_role("a_prepared_role_ends_before_opening_its_run", || {
        let rows = document();
        let verdicts = list(field(&rows, "verdict"));
        for row in verdicts {
            assert_eq!(string(field(row, "platform_variable")), PLATFORM);
            let p = Place::new();
            p.agreed(&p.args(row), row);
        }
        assert_eq!(
            given(&words(&["--profile=p", "--role=r", "--platform=explicit"]))
                .platform
                .unwrap(),
            "explicit"
        );
        stated("writer");
        let owner = &verdicts[1];
        assert_eq!(p_role(owner), "owner");
        check_refusal_writer("owner", string(&list(field(owner, "result"))[1]));
        let p = Place::new();
        let after = p
            .unchanged(|| {
                fs::create_dir(p.at("artifacts/run")).unwrap();
                fs::write(p.at("artifacts/run/receipt.json"), "{}").unwrap();
            })
            .expect_err("the same check detects a run and its receipt");
        assert_eq!(
            after,
            [PathBuf::from("run"), PathBuf::from("run/receipt.json")]
        );
    });
}

#[test]
fn an_empty_platform_variable_names_the_empty_row() {
    in_role("an_empty_platform_variable_names_the_empty_row", || {
        stated("options");
        stated("episode");
        let rows = document();
        for row in list(field(&rows, "options")) {
            assert_eq!(string(field(row, "platform_variable")), "");
            let args: Vec<OsString> = list(field(row, "args"))
                .iter()
                .map(|word| string(word).into())
                .collect();
            let opts = given(&args);
            let read = field(row, "parsed");
            assert_eq!(object(read).len(), 13);
            let word = |name: &str| match field(read, name) {
                Value::Null => None,
                value => Some(string(value).to_owned()),
            };
            let path = |path: &Path| path.to_str().map(str::to_owned);
            let shown = |text: &Text| text.to_string();
            let named = word("manifest").unwrap();
            let manifest = match named.strip_prefix("{scripts}/") {
                Some(name) => top().join("scripts").join(name),
                None => PathBuf::from(&named),
            };
            assert_eq!(opts.manifest, manifest);
            assert_eq!(path(&opts.artifacts), word("artifacts"));
            assert_eq!(path(&opts.custody), word("custody"));
            assert_eq!(opts.cargo.to_str().map(str::to_owned), word("cargo"));
            assert_eq!(opts.platform.as_ref().map(shown), word("platform"));
            assert_eq!(Some(shown(&opts.profile)), word("profile"));
            assert_eq!(Some(shown(&opts.role)), word("role"));
            // The row records no default episode: its name holds the process identifier and the
            // clock, which `given` fixes at 41 and 7 s 13 ns.
            let episode = word("episode").unwrap_or_else(|| "local-41-7000000013".to_owned());
            assert_eq!(opts.episode.to_str(), Some(episode.as_str()));
            let observer = word("observer").unwrap_or_default();
            assert_eq!(opts.observer.to_str(), Some(observer.as_str()));
            assert_eq!(opts.controller.as_ref().map(shown), word("controller"));
            assert_eq!(
                opts.environment.as_deref().and_then(path),
                word("environment")
            );
            assert_eq!(
                &parsed(&format!("{:?}", opts.controller_seconds)),
                field(read, "controller_seconds")
            );
            assert_eq!(opts.run_id.as_ref().map(shown), word("run_id"));
        }
    });
}

/// Removing the duration option or redirecting the loop to the artifacts directory lets the same role record its end.
#[test]
fn runtime_refusals_pin_the_stream_exit_and_end_event() {
    in_role("runtime_refusals_pin_the_stream_exit_and_end_event", || {
        let doc = document();
        for row in list(field(&doc, "runtime")) {
            let p = Place::new();
            let args = p.args(row);
            let expected = list(field(row, "result"));
            if args[0] == "--controller-seconds" {
                stated("1_0");
                let (code, out, err) = p.call(&args);
                assert_eq!(code, 2);
                assert!(out.is_empty());
                assert_eq!(
                    err.split_once(": error: ").unwrap().1,
                    format!(
                        "argument --controller-seconds: invalid finite_seconds value: {}\n",
                        Text::from_os(&args[1]).repr()
                    )
                );
                assert!(p.log().is_none());
                p.rejected(&args[2..], row);
            } else {
                stated("loop");
                assert_eq!(field(row, "loop"), &Value::Bool(true));
                std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
                let (code, out, err) = p.call(&args);
                assert_eq!(parsed(&code.to_string()), expected[0]);
                assert_eq!(out, string(&expected[1]));
                assert_eq!(
                    err,
                    format!(
                        "hardware-lane: symlink loop from {}\n",
                        Text::from_os(p.at("loop").as_os_str()).repr()
                    )
                );
                p.left(row);
                assert!(p.log().is_none());
                fs::remove_file(p.at("loop")).unwrap();
                std::os::unix::fs::symlink("artifacts", p.at("loop")).unwrap();
                let opts = given(&p.arguments(&args, true));
                prepare(&opts, &Interrupt::new(), &OnceCell::new())
                    .expect("repair reaches the prepared role");
                assert_eq!(p.call(&args).0, 2);
                p.end("spdk-volume", "owner");
            }
        }
    });
}

#[test]
fn an_observer_failure_preserves_the_input_refusal() {
    in_role("an_observer_failure_preserves_the_input_refusal", || {
        stated("limit");
        let args = words(&["--profile", "p", "--role", "r"]);
        let p = Place::new();
        let ok = p.call(&args);
        p.end("p", "r");
        fs::remove_file(p.at("obs/sample.jsonl")).unwrap();
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes to `limit`; each setrlimit reads a live initialized rlimit in this child.
        let limited = unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit), 0);
            let zero = libc::rlimit {
                rlim_cur: 0,
                ..limit
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &zero), 0);
            let result = p.call(&args);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
            result
        };
        assert_eq!(limited, ok);
        assert_eq!(p.log().as_deref(), Some(""));
        stated("depth");
        let table = document();
        let [row] = list(field(&table, "depth")) else {
            panic!("one nesting row")
        };
        let depth = json::text(field(row, "depth")).parse::<usize>().unwrap();
        let deep = format!("{}0{}\n", "[".repeat(depth), "]".repeat(depth));
        fs::write(p.at("obs/sample.jsonl"), &deep).unwrap();
        assert_eq!(p.call(&args), ok);
        assert_eq!(
            field(row, "unchanged"),
            &Value::Bool(p.log().unwrap() == deep)
        );
        p.written(row);
        fs::remove_dir_all(p.at("obs")).unwrap();
        fs::write(p.at("obs"), "occupied").unwrap();
        assert_eq!(p.call(&args), ok);
        assert_eq!(fs::read_to_string(p.at("obs")).unwrap(), "occupied");
    });
}

#[test]
fn the_file_supplies_every_declared_name_independently_of_ambient_values() {
    in_role(
        "the_file_supplies_every_declared_name_independently_of_ambient_values",
        || {
            for (k, v) in [
                ("KESTRIKE_X", "pinned"),
                ("KESTRIKE_B", "ambient-b"),
                ("KESTRIKE_Z", "ambient-z"),
            ] {
                assert_eq!(std::env::var(k).unwrap(), v);
            }
            let rows = document();
            for row in list(field(&rows, "assignments")) {
                let p = Place::new();
                let path = p.at("assignments");
                fs::write(&path, string(field(row, "content"))).unwrap();
                let role = object(field(row, "role"));
                let loaded = assignments(&path, role, &Text::from("p/r"));
                let said = field(row, "said");
                match object(said).get("pairs") {
                    Some(pairs) => {
                        let loaded = loaded.expect("the file supplies each name").pairs;
                        assert_eq!(loaded.len(), object(pairs).len());
                        for (name, value) in object(pairs).iter() {
                            assert_eq!(loaded[name.to_str().unwrap()], string(value));
                        }
                    }
                    None => assert_eq!(
                        loaded.err().unwrap(),
                        p.expand(string(field(said, "reason"))).as_str()
                    ),
                }
            }
        },
    );
}

/// The word behind `--role` in a row's `args`.
fn p_role(row: &Value) -> &str {
    let args = list(field(row, "args"));
    let at = args.iter().position(|word| string(word) == "--role");
    string(&args[at.expect("a role") + 1])
}

struct Sink<F>(F);
impl<F: FnMut() -> io::Result<()>> Write for Sink<F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (self.0)()?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("flush failed"))
    }
}

fn check_refusal_writer(role: &str, want: &str) {
    let p = Place::new();
    let args = role_args("host-pair", role);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let contents = crate::paths::tests::names_in(&p.0.0);
    let cwd = std::env::current_dir().unwrap();
    let before = crate::paths::tests::names_in(&cwd);
    assert_eq!(
        p.invoke(&p.arguments(&args, false), &mut out, &mut err)
            .unwrap(),
        2
    );
    assert_eq!(out, want.as_bytes());
    assert!(err.is_empty());
    assert_eq!(crate::paths::tests::names_in(&p.0.0), contents);
    assert_eq!(crate::paths::tests::names_in(&cwd), before);
    let mut called = false;
    let mut refusing = Sink(|| {
        p.end("host-pair", role);
        called = true;
        Err(io::ErrorKind::BrokenPipe.into())
    });
    assert_eq!(
        p.invoke(&p.arguments(&args, true), &mut refusing, &mut err)
            .unwrap_err()
            .kind(),
        io::ErrorKind::BrokenPipe
    );
    assert!(called);
}

#[test]
fn end_precedes_output_and_the_caller_gets_the_stream_error() {
    in_role(
        "end_precedes_output_and_the_caller_gets_the_stream_error",
        || {
            stated("writer");
            let rows = document();
            let row = list(field(&rows, "refusal")).last().unwrap();
            assert_eq!(p_role(row), "absent");
            check_refusal_writer("absent", string(&list(field(row, "result"))[1]));
            let p = Place::new();
            let mut wrote = false;
            let mut flush_fault = Sink(|| {
                wrote = true;
                Ok(())
            });
            let e = p
                .invoke(&[], &mut Vec::new(), &mut flush_fault)
                .unwrap_err();
            assert_eq!(e.to_string(), "flush failed");
            assert!(wrote);
            let p = Place::new();
            let mut wrote = false;
            let mut flush_fault = Sink(|| {
                wrote = true;
                Ok(())
            });
            let refused = p.arguments(&role_args("host-pair", "absent"), true);
            let e = p
                .invoke(&refused, &mut flush_fault, &mut Vec::new())
                .unwrap_err();
            assert_eq!(e.to_string(), "flush failed");
            assert!(wrote);
            p.end("host-pair", "absent");
        },
    );
}

/// `compare_encoding` holds the status and standard output the tool gave an input of `kind`, and
/// the log and artifact directory of `p`, to each recorded row of that kind. The document records
/// a path that is no UTF-8 under the strict handler alone: that stream refuses the path's byte and
/// the tool writes the byte as an escape to any stream, so that row holds the log and the artifact
/// directory alone.
fn compare_encoding(p: &Place, kind: &str, code: u8, out: &[u8]) {
    stated("encoding");
    let table = document();
    let hex = out.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let handlers: &[&str] = if kind == "path" {
        &["strict"]
    } else {
        &["strict", "surrogateescape"]
    };
    for &handler in handlers {
        let mut matching = list(field(&table, "encoding"))
            .iter()
            .filter(|r| string(field(r, "kind")) == kind && string(field(r, "handler")) == handler);
        let row = matching.next().expect("recorded input and handler");
        assert!(matching.next().is_none());
        if kind != "path" {
            assert_eq!(field(row, "code"), &parsed(&code.to_string()));
            assert_eq!(string(field(row, "stdout_hex")), hex);
        }
        p.left(row);
    }
}

#[test]
fn encoding_faults_and_nul_in_artifacts_follow_the_end_attempt() {
    in_role(
        "encoding_faults_and_nul_in_artifacts_follow_the_end_attempt",
        || {
            use std::os::unix::ffi::OsStringExt;
            let p = Place::new();
            let mut args = role_args("host-pair", "owner");
            args.extend(["--environment".into(), OsString::from_vec(vec![255])]);
            let (mut out, mut err) = (Vec::new(), Vec::new());
            assert_eq!(
                p.invoke(&p.arguments(&args, true), &mut out, &mut err)
                    .unwrap(),
                2
            );
            assert_eq!(
                out,
                b"rejected input: role environment \\udcff is not an absolute path\n"
            );
            compare_encoding(&p, "path", 2, &out);
            assert!(err.is_empty());
            let table = document();
            stated("locale");
            for row in list(field(&table, "locale")) {
                let p = Place::new();
                let (code, out, err) = p.call(&role_args("spdk-volume", "café"));
                assert_eq!((code, err.as_str()), (2, ""));
                assert_eq!(
                    out,
                    "rejected input: no role 'café' in profile 'spdk-volume'\n"
                );
                p.left(row);
                // A Latin-1 stream holds each character of the line in one byte, and an ASCII
                // stream refuses the line.
                if string(field(row, "encoding")) == "latin-1" {
                    assert_eq!(field(row, "code"), &parsed("2"));
                    let hex: String = out
                        .chars()
                        .map(|c| format!("{:02x}", u8::try_from(u32::from(c)).unwrap()))
                        .collect();
                    assert_eq!(string(field(row, "stdout_hex")), hex);
                }
            }
            stated("nul");
            for row in list(field(&table, "nul")) {
                let p = Place::new();
                assert_eq!(field(row, "loop"), &Value::Bool(true));
                std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
                let mut args = p.args(row);
                assert!(given(&args).artifacts.as_os_str().as_bytes().contains(&0));
                assert_eq!(
                    p.call(&args),
                    (
                        2,
                        "rejected input: the artifacts path contains NUL\n".into(),
                        String::new()
                    )
                );
                p.end("spdk-volume", "owner");
                p.written(row);
                fs::remove_file(p.at("obs/sample.jsonl")).unwrap();
                args.extend(words(&["--environment", "relative"]));
                assert_eq!(
                    p.call(&args),
                    (
                        2,
                        "rejected input: role environment relative is not an absolute path\n"
                            .into(),
                        String::new()
                    )
                );
                p.end("spdk-volume", "owner");
            }
            let p = Place::new();
            let mut m = manifest();
            edit_manifest(
                &mut m,
                &parsed(r#"[["profiles","spdk-volume","roles","owner","cases",0,"expected"],"0"]"#),
            );
            edit_manifest(
                &mut m,
                &parsed(
                    r#"[["profiles","spdk-volume","roles","owner","cases",0,"id"],"\"\\ud800\""]"#,
                ),
            );
            fs::write(p.at("manifest"), json::text(&m)).unwrap();
            let mut args = words(&["--profile", "spdk-volume", "--role", "owner", "--manifest"]);
            args.push(p.at("manifest").into());
            let (code, out, err) = p.call(&args);
            compare_encoding(&p, "manifest", code, out.as_bytes());
            assert_eq!(
                (code, out, err),
                (
                    1,
                    String::new(),
                    "hardware-lane: the refusal line is not encodable\n".into()
                )
            );
            stated("writer");
            let second = Place::new();
            let mut called = false;
            let mut sink = Sink(|| {
                second.end("spdk-volume", "owner");
                called = true;
                Err(io::ErrorKind::BrokenPipe.into())
            });
            let mut out = Vec::new();
            assert_eq!(
                second
                    .invoke(&second.arguments(&args, true), &mut out, &mut sink)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::BrokenPipe
            );
            assert!(called && out.is_empty());
        },
    );
}

/// What a refused text of a receipt's path holds: the bytes, and the name the refusal gives
/// them. A role announces its receipt as the line `receipt: <path>`, with the path's bytes as
/// they are, and two readers take the path back from that line. Both end a line at the first
/// two rows: the fault controller's scan of its case log at the two bytes, and the sweep, which
/// reads a carriage return as a line feed, at a line feed. The sweep alone ends a line at the
/// eight code points behind them. Both decode the path as UTF-8 with U+FFFD in the place of
/// each ill-formed sequence, so the last row, a byte that is no UTF-8 and has no name, comes
/// back under another name.
const UNREAD: [(&[u8], &str); 11] = [
    (b"\n", "U+000A"),
    (b"\r", "U+000D"),
    (b"\x0b", "U+000B"),
    (b"\x0c", "U+000C"),
    (b"\x1c", "U+001C"),
    (b"\x1d", "U+001D"),
    (b"\x1e", "U+001E"),
    (b"\xc2\x85", "U+0085"),
    (b"\xe2\x80\xa8", "U+2028"),
    (b"\xe2\x80\xa9", "U+2029"),
    (b"\xff", ""),
];

/// The reason by which a role is refused for `input`, which holds what a row of [`UNREAD`] names
/// `held`.
fn unread(input: &str, held: &str) -> String {
    if held.is_empty() {
        format!(
            "{input} holds bytes that are no UTF-8, which a reader of the receipt's line replaces"
        )
    } else {
        format!("{input} holds {held}, at which a reader of the receipt's line ends the line")
    }
}

/// The name of the letter `a`, `held` and the letter `b`.
fn around(held: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec([b"a".as_slice(), held, b"b"].concat())
}

/// A role is refused ahead of its run where a reader of its receipt's line would not get the
/// receipt's path back whole. For each row of [`UNREAD`] the artifacts directory holds the row's
/// bytes in its name: `run` ends with status 2 and the refusal that names what the path holds,
/// records the role's end and leaves the artifacts as they stood. The line feed's directory is
/// refused twice more: as the parent of a plain directory, since the whole path stands in the
/// line, and behind a plain link to it, since the lane saves under the resolved path.
/// Two controls are prepared and end at the stand-in registry's refusal: a plain directory, and
/// one whose name holds a space, a letter of two bytes and the neighbors of the ten code points,
/// a tab among them. A `run` that refuses a line feed alone prepares the role of the carriage
/// return's row, one that reads the path's last name alone prepares the role of the plain
/// directory below, and one that refuses nothing and escapes the path in the announcement
/// prepares the role of every row.
#[test]
fn an_artifacts_path_that_a_reader_of_the_receipt_s_line_cuts_or_replaces_is_refused() {
    let name = "an_artifacts_path_that_a_reader_of_the_receipt_s_line_cuts_or_replaces_is_refused";
    in_role(name, || {
        let role = |artifacts: PathBuf| {
            let mut args = role_args("host-pair", "owner");
            args.extend(["--artifacts".into(), artifacts.into()]);
            args
        };
        let input = "the resolved artifacts path";
        for (held, named) in UNREAD {
            let p = Place::new();
            let directory = p.at("artifacts").join(around(held));
            fs::create_dir(&directory).unwrap();
            let refusal = format!("rejected input: {}\n", unread(input, named));
            assert_eq!(
                p.call(&role(directory.clone())),
                (2, refusal.clone(), String::new()),
                "{named}"
            );
            p.end("host-pair", "owner");
            if named == "U+000A" {
                let below = directory.join("plain");
                fs::create_dir(&below).unwrap();
                std::os::unix::fs::symlink(&directory, p.at("linked")).unwrap();
                for artifacts in [below, p.at("linked")] {
                    fs::remove_file(p.at("obs/sample.jsonl")).unwrap();
                    assert_eq!(
                        p.call(&role(artifacts.clone())),
                        (2, refusal.clone(), String::new()),
                        "{artifacts:?}"
                    );
                    p.end("host-pair", "owner");
                }
            }
        }
        let prepared = "host-pair/owner: not credited: the registry was refused: a fixed answer\n";
        let neighbors = " \u{e9}\t\u{e}\u{1b}\u{1f}\u{84}\u{86}\u{2027}\u{202a}";
        for held in ["", neighbors] {
            let p = Place::new();
            let directory = p.at("artifacts").join(around(held.as_bytes()));
            fs::create_dir(&directory).unwrap();
            assert_eq!(
                p.call(&role(directory)),
                (2, prepared.to_owned(), String::new()),
                "{held:?}"
            );
            p.end("host-pair", "owner");
        }
    });
}

/// Five inputs beside the artifacts path can reach the run directory's path, and each is held
/// to the same rule, whichever of them the run's open then takes: `--run-id`, `GITHUB_RUN_ID`
/// and `GITHUB_RUN_ATTEMPT` of the role's environment, and the names of the profile and the
/// role, which are keys of the manifest. Each is refused under its own name for what it holds:
/// `--run-id` for every row of [`UNREAD`], each other input for one row. `GITHUB_RUN_ID` is
/// refused beside a `--run-id` that names the run as well, and `GITHUB_RUN_ATTEMPT` for a byte
/// that is no UTF-8. A preparation that reads the artifacts path alone refuses none of them.
/// One that reads `GITHUB_RUN_ID` only where no `--run-id` names the run prepares the role of
/// that row, and one that takes a variable that is no UTF-8 for unset prepares the role of the
/// byte's row. The control names its run, holds a plain value in each variable, and is
/// prepared.
#[test]
fn each_further_input_of_the_run_directory_s_path_is_held_to_the_readers_rule() {
    use std::os::unix::ffi::OsStringExt;
    let p = Place::new();
    let mut doc = manifest();
    let Value::Object(top) = &mut doc else {
        panic!("a manifest is an object")
    };
    let mut profiles = Object::new();
    for (name, profile) in object(top.get("profiles").unwrap()).iter() {
        let mut profile = profile.clone();
        if *name == "spdk-volume-attach" {
            let Value::Object(body) = &mut profile else {
                panic!("a profile is an object")
            };
            let Some(Value::Object(roles)) = body.get_mut("roles") else {
                panic!("roles")
            };
            let owner = roles.remove("owner").unwrap();
            roles.insert("own\u{2028}er", owner);
        }
        if *name == "spdk-volume" {
            profiles.insert("spdk\u{85}volume", profile);
        } else {
            profiles.insert(name.clone(), profile);
        }
    }
    top.insert("profiles", Value::Object(profiles));
    fs::write(p.at("manifest"), json::text(&doc)).unwrap();
    let reason = |profile: &str, role: &str, run_id: Option<OsString>, environ: Environ| {
        let mut args = role_args(profile, role);
        args.extend(["--artifacts".into(), p.at("artifacts").into()]);
        args.extend(["--manifest".into(), p.at("manifest").into()]);
        if let Some(id) = run_id {
            args.extend(["--run-id".into(), id]);
        }
        match prepare(&given(&args), &Interrupt::new(), &OnceCell::from(environ)) {
            Ok(_) => None,
            Err(Failure::Refused(reason)) => Some(reason),
            Err(Failure::ResolutionFault(fault)) => panic!("{fault}"),
        }
    };
    let set = |name: &str, value: &[u8]| -> Environ {
        vec![(name.into(), OsString::from_vec(value.to_vec()))]
    };
    let refused = |input: &str, held: &str| Some(Text::from(unread(input, held)));
    let (profile, role) = ("host-pair", "owner");
    for (held, named) in UNREAD {
        assert_eq!(
            reason(profile, role, Some(around(held)), Environ::new()),
            refused("--run-id", named),
            "{named}"
        );
    }
    for run_id in [None, Some(OsString::from("stamp"))] {
        assert_eq!(
            reason(profile, role, run_id.clone(), set("GITHUB_RUN_ID", b"7\n8")),
            refused("GITHUB_RUN_ID", "U+000A"),
            "{run_id:?}"
        );
    }
    assert_eq!(
        reason(profile, role, None, set("GITHUB_RUN_ATTEMPT", b"1\r")),
        refused("GITHUB_RUN_ATTEMPT", "U+000D")
    );
    assert_eq!(
        reason(profile, role, None, set("GITHUB_RUN_ATTEMPT", b"1\xff")),
        refused("GITHUB_RUN_ATTEMPT", "")
    );
    assert_eq!(
        reason("spdk\u{85}volume", "owner", None, Environ::new()),
        refused("the profile's name", "U+0085")
    );
    assert_eq!(
        reason("spdk-volume-attach", "own\u{2028}er", None, Environ::new()),
        refused("the role's name", "U+2028")
    );
    let plain = [set("GITHUB_RUN_ID", b"7"), set("GITHUB_RUN_ATTEMPT", b"2")].concat();
    assert_eq!(reason(profile, role, Some("stamp".into()), plain), None);
}

#[test]
fn each_preflight_process_case_claims_its_own_start() {
    for name in [
        "usage_faults_and_help_end_at_the_option_reader",
        "every_refusal_uses_the_requested_role_for_its_end",
        "a_case_naming_half_a_channel_is_rejected",
        "a_malformed_manifest_is_rejected",
        "a_name_that_holds_a_line_feed_leaves_the_refusal_on_one_line",
        "a_refused_role_file_still_records_the_role_s_end",
        "recorded_role_files_require_their_own_inputs",
        "prepared_inputs_use_the_recorded_pairs_and_digest",
        "a_prepared_role_ends_before_opening_its_run",
        "an_empty_platform_variable_names_the_empty_row",
        "runtime_refusals_pin_the_stream_exit_and_end_event",
        "an_observer_failure_preserves_the_input_refusal",
        "the_file_supplies_every_declared_name_independently_of_ambient_values",
        "end_precedes_output_and_the_caller_gets_the_stream_error",
        "encoding_faults_and_nul_in_artifacts_follow_the_end_attempt",
        "an_artifacts_path_that_a_reader_of_the_receipt_s_line_cuts_or_replaces_is_refused",
        "the_artifact_resolver_identifies_loops_and_its_nesting_limit",
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, TOKEN, &["KESTRIKE_MAPPINGS"], 1);
    }
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--default-signal=XFSZ")
        .arg(std::env::current_exe().unwrap());
    let start = crate::restart::Start::of(&mut command, TOKEN);
    command.env("KESTRIKE_MAPPINGS", "unclaimed").args([
        "--exact",
        "--nocapture",
        "hardware_run::entry::tests::a_refused_role_file_still_records_the_role_s_end",
    ]);
    let result = crate::restart::bounded(command, Duration::from_secs(60));
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("launcher has default SIGXFSZ: true"));
    assert!(!start.taken());
    assert!(
        String::from_utf8_lossy(&result.stdout)
            .contains(&format!("the child claimed the start that {TOKEN} names"))
    );
}

#[test]
fn the_episode_suffix_counts_nanoseconds_from_the_epoch() {
    use std::time::{Duration, UNIX_EPOCH};
    stated("episode");
    let d = Duration::new(3, 17);
    for (t, want) in [
        (UNIX_EPOCH + d, "local-42-3000000017"),
        (UNIX_EPOCH - d, "local-42--3000000017"),
    ] {
        assert_eq!(super::super::options::local_episode(t, 42), want);
    }
}

#[test]
fn a_prepared_client_keeps_the_checked_manifest_and_its_build_inputs() {
    stated("prepared");
    let p = Place::new();
    let mut doc = manifest();
    let mut rows = list(field(
        field(
            field(field(field(&doc, "profiles"), "host-pair"), "roles"),
            "owner",
        ),
        "cases",
    ))
    .to_vec();
    let Value::Object(first) = &mut rows[0] else {
        panic!("case")
    };
    first.insert("deadline", Value::Float(2.5));
    let mut second = first.clone();
    second.insert("id", parsed("\"other\""));
    second.insert("deadline", parsed("6"));
    rows.push(Value::Object(second));
    edit_manifest(
        &mut doc,
        &Value::Array(vec![
            parsed(r#"["profiles","host-pair","roles","owner","cases"]"#),
            Value::String(Text::from(json::text(&Value::Array(rows)))),
        ]),
    );
    let bytes = json::text(&doc);
    fs::write(p.at("manifest"), &bytes).unwrap();
    std::os::unix::fs::symlink("artifacts", p.at("linked")).unwrap();
    let mut args = role_args("host-pair", "client");
    args.extend(words(&[
        "--episode=sample",
        "--cargo=alternate",
        "--run-id=stamp",
        "--artifacts",
    ]));
    args.push(p.at("linked").into());
    args.push("--manifest".into());
    args.push(p.at("manifest").into());
    let opts = given(&args);
    let req = request(&opts).unwrap();
    assert_eq!(req.test, "client");
    assert_eq!(req.package, "kestrike");
    assert_eq!(req.lane, "hardware-host-pair-client");
    assert_eq!(req.artifacts, p.at("artifacts"));
    assert_eq!(req.cargo, "alternate");
    assert_eq!(req.run_id.unwrap(), "stamp");
    let ambient = vec![("EXAMPLE".into(), "retained".into())];
    let interrupt = Interrupt::new();
    let snapshot = OnceCell::from(ambient.clone());
    let state = prepare(&opts, &interrupt, &snapshot).unwrap();
    assert_eq!(state.wait, 58.5);
    assert_eq!(state.environment, ambient);
    let section = object(state.receipt.get("hardware").unwrap());
    assert_eq!(section.get("environment_file"), Some(&Value::Null));
    fs::write(p.at("manifest"), "{}").unwrap();
    assert_eq!(Value::Object(state.manifest), doc);
    assert_eq!(
        string(section.get("manifest_sha256").unwrap()),
        crate::python::hexdigest(bytes.as_bytes())
    );
}

#[test]
fn the_artifact_resolver_identifies_loops_and_its_nesting_limit() {
    in_role(
        "the_artifact_resolver_identifies_loops_and_its_nesting_limit",
        || {
            crate::paths::tests::on_main_thread_stack(|| {
                stated("nesting");
                let p = Place::new();
                for at in 0..paths::DEPTH {
                    std::os::unix::fs::symlink((at + 1).to_string(), p.at(&at.to_string()))
                        .unwrap();
                }
                std::os::unix::fs::symlink("artifacts", p.at(&paths::DEPTH.to_string())).unwrap();
                assert!(matches!(
                    artifact_error(io::Error::from_raw_os_error(libc::ELOOP)),
                    Failure::ResolutionFault(_)
                ));
                for error in [
                    io::Error::other("failed read"),
                    io::Error::new(io::ErrorKind::InvalidInput, "symlink loop from x"),
                ] {
                    assert!(matches!(artifact_error(error), Failure::Refused(_)));
                }
                let mut args = role_args("host-pair", "owner");
                args.extend(["--artifacts".into(), p.at("0").into()]);
                let (code, out, err) = p.call(&args);
                assert_eq!((code, out), (1, String::new()));
                assert_eq!(
                    err,
                    format!(
                        "hardware-lane: links nest more than {} deep at {}\n",
                        paths::DEPTH,
                        p.at(&paths::DEPTH.to_string())
                            .display()
                            .to_string()
                            .escape_debug()
                    )
                );
                assert!(p.log().is_none());
                let mut earlier = args.clone();
                earlier.extend(words(&["--environment", "relative"]));
                assert!(p.call(&earlier).1.ends_with("is not an absolute path\n"));
                p.end("host-pair", "owner");
                *args.last_mut().unwrap() = p.at("1").into();
                let opts = given(&args);
                let prepared = p
                    .unchanged(|| prepare(&opts, &Interrupt::new(), &OnceCell::new()).map(drop))
                    .unwrap();
                prepared.expect("exactly DEPTH links resolve to the watched artifacts directory");
            })
        },
    );
}
