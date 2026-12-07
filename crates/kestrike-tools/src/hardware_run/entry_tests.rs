//! Each preflight gets a private artifact directory and observer log. Only a child changes SIGXFSZ.

use super::*;
use crate::paths::tests::Scratch;
use crate::restart::{rerun, started_again};
use crate::{environ, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const DATA: &str = include_str!("inputs_recorded.json");
const PLATFORM: &str = "x86_64-nitro-ebs";
const END: &str = "rejected input: this library does not run a role past its lane yet\n";
const TOKEN: &str = "KESTRIKE_TOOLS_ROLE_PREFLIGHT";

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
                |_| -> Result<(), ()> { panic!("preflight called the registry") },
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
    fn rejected(&self, args: &[OsString], result: &Value) -> String {
        let [code, line, error] = list(result) else {
            panic!("exit and two streams")
        };
        let missing = "rejected input: FileNotFoundError: [Errno 2] No such file or directory: '{root}/missing'\n";
        let unread = "rejected input: role environment {root}/private is unreadable: [Errno 13] Permission denied: '{root}/private'\n";
        let want = match string(line) {
            "rejected input: UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte\n" => {
                "rejected input: role environment {root}/undecodable is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0\n"
            }
            s if s == unread => {
                "rejected input: role environment {root}/private is unreadable: Permission denied (os error 13)\n"
            }
            s => s,
        };
        let (actual, out, err) = self.call(args);
        assert_eq!(parsed(&actual.to_string()), *code);
        let want = if string(line) == missing {
            format!(
                "rejected input: the hardware manifest {} cannot be read: No such file or directory (os error 2)\n",
                Text::from_os(self.at("missing").as_os_str()).repr()
            )
        } else {
            self.expand(&want.replace(r"\u0378", "\u{378}"))
        };
        assert_eq!(out, want);
        assert_eq!(err, string(error));
        let value = |k| {
            args.windows(2).rfind(|p| p[0] == k).unwrap()[1]
                .to_str()
                .unwrap()
        };
        self.end(value("--profile"), value("--role"));
        out
    }
}

/// The recorded rows judge one Git blob of `scripts/hardware-lane.py`. While the checkout holds the
/// script, its bytes are that blob.
#[test]
fn the_recorded_document_names_the_blob_of_the_script() {
    let script = match fs::read(top().join("scripts/hardware-lane.py")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("scripts/hardware-lane.py: {error}"),
    };
    let rows = parsed(DATA);
    assert_eq!(
        string(field(field(&rows, "source"), "blob")),
        crate::red_green::tree::blob_id::<sha1::Sha1>(&script)
    );
}

/// Removing the help or unknown option lets the same observer record the missing platform refusal.
#[test]
fn usage_faults_and_help_end_at_the_option_reader() {
    in_role("usage_faults_and_help_end_at_the_option_reader", || {
        let rows = parsed(DATA);
        let usage = list(field(&rows, "usage"));
        assert_eq!(usage.len(), 26);
        assert_eq!(string(field(&usage[25], "stderr_encoding")), "ascii");
        let p = Place::new();
        for row in usage {
            let args = p.args(row);
            let (code, out, err) = p.call(&args);
            assert!(p.log().is_none());
            let expected = list(field(row, "result"));
            assert_eq!(parsed(&code.to_string()), expected[0], "{args:?}");
            assert_eq!(out, string(&expected[1]));
            let (_, sentence) = string(&expected[2]).split_once(": error: ").unwrap();
            let want = if args.last().is_some_and(|arg| arg == "café") {
                assert_eq!(field(row, "ends"), &parsed("[]"));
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
        }
        let args = words(&["--profile", "spdk-volume", "--role", "owner"]);
        let mut help = args.clone();
        help.push("-h".into());
        let (code, out, err) = p.call(&help);
        let expected = list(field(&rows, "help"));
        assert_eq!(parsed(&code.to_string()), expected[0]);
        assert_eq!(err, string(&expected[2]));
        for word in string(&expected[1])
            .split_whitespace()
            .filter(|s| s.starts_with("--"))
        {
            assert!(out.contains(word.trim_end_matches(']')), "missing {word}");
        }
        assert!(p.log().is_none());
        assert_eq!(p.call(&args).0, 2);
        p.end("spdk-volume", "owner");
    });
}

#[test]
fn every_refusal_uses_the_requested_role_for_its_end() {
    in_role("every_refusal_uses_the_requested_role_for_its_end", || {
        let rows = parsed(DATA);
        assert_eq!(list(field(&rows, "refusal")).len(), 14);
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
            p.rejected(&p.args(row), field(row, "result"));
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
        p.rejected(&p.args(row), field(row, "result"));
    }
}

#[test]
fn a_case_naming_half_a_channel_is_rejected() {
    in_role("a_case_naming_half_a_channel_is_rejected", || {
        let rows = parsed(DATA);
        malformed(&list(field(&rows, "manifest"))[..1]);
    });
}

#[test]
fn a_malformed_manifest_or_uncovered_registry_row_is_rejected() {
    in_role(
        "a_malformed_manifest_or_uncovered_registry_row_is_rejected",
        || {
            let rows = parsed(DATA);
            let rows = list(field(&rows, "manifest"));
            assert_eq!(rows.len(), 32);
            malformed(&rows[1..]);
        },
    );
}

#[test]
fn the_wait_counts_every_predecessor_case_deadline_and_its_observer_waits() {
    let rows = parsed(DATA);
    let doc = manifest();
    let waits = list(field(&rows, "wait"));
    assert_eq!(waits.len(), 3);
    for row in waits {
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
        let original = Place::new();
        let mut original_args = role_args("host-pair", "owner");
        original_args.extend(words(&["--environment", "owner.env"]));
        assert_eq!(
            original.call(&original_args),
            (
                2,
                "rejected input: role environment owner.env is not an absolute path\n".to_owned(),
                String::new()
            )
        );
        original.end("host-pair", "owner");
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
        let data = parsed(DATA);
        let rows = list(field(&data, "environment"));
        assert_eq!(rows.len(), 9);
        for row in rows.iter().filter(|r| object(r).get("pairs").is_none()) {
            let p = Place::new();
            let (path, args) = file_args(&p, row);
            if path.ends_with("private") && fs::File::open(&path).is_ok() {
                let line = format!(
                    "rejected input: role environment {} line 1 is not an KESTRIKE_ assignment\n",
                    path.display()
                );
                assert_eq!(p.call(&args), (2, line, String::new()));
                p.end("spdk-containment", "owner");
            } else {
                let result = field(row, "result");
                assert_eq!(
                    format!("rejected input: {}\n", string(field(row, "reason"))),
                    string(&list(result)[1])
                );
                p.rejected(&args, result);
            }
        }
    });
}

#[test]
fn prepared_inputs_use_the_recorded_pairs_and_digest() {
    in_role("prepared_inputs_use_the_recorded_pairs_and_digest", || {
        let data = parsed(DATA);
        let mut passing = list(field(&data, "environment"))
            .iter()
            .filter(|r| object(r).get("pairs").is_some());
        let row = passing.next().unwrap();
        assert!(passing.next().is_none());
        let p = Place::new();
        let (path, mut args) = file_args(&p, row);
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
        assert_eq!(
            lane.run.record().get("package"),
            Some(&parsed("\"kestrike\""))
        );
        assert_eq!(lane.run.record().get("test_id"), Some(&parsed("\"owner\"")));
        let manifest_hash = crate::python::hexdigest(&fs::read(&opts.manifest).unwrap());
        let receipt=parsed(r#"{"envelope":{"version":1,"section":"hardware"},"hardware":{"profile":"spdk-containment","role":"owner","episode":"fixed","attempts_allowed":1,"retries":0,"cases":[],"first_failure":null,"credited":false,"manifest_sha256":"HASH","environment_file":{"path":PATH,"sha256":"FILE"}}}"#.replace("HASH",&manifest_hash).replace("FILE",string(field(row,"sha256"))).replace("PATH",&json::text(&Value::String(Text::from_os(path.as_os_str())))).as_str());
        assert_eq!(
            json::text_sorted(&Value::Object(lane.receipt)),
            json::text_sorted(&receipt)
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
        let p = Place::new();
        let args = words(&[
            "--pro",
            "host-pair",
            "--role",
            "client",
            "--controller",
            "'with spaces'",
            "--environment=",
        ]);
        assert_eq!(
            given(&words(&["--profile=p", "--role=r", "--platform=explicit"]))
                .platform
                .unwrap(),
            "explicit"
        );
        assert_eq!(p.call(&args), (2, END.to_owned(), String::new()));
        p.end("host-pair", "client");
        check_refusal_writer("owner", END);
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
        let opts = given(&words(&["--pro", "p", "--role", "r"]));
        assert_eq!(opts.platform.unwrap(), "");
        assert_eq!(opts.manifest, hl::manifest_path(&top()));
        assert_eq!(opts.artifacts, Path::new("target/hardware"));
        assert_eq!(opts.custody, Path::new(hl::CUSTODY_DIR));
        assert_eq!(opts.cargo, "cargo");
        assert_eq!(opts.controller_seconds, 30.0);
        assert!(
            opts.controller.is_none()
                && opts.environment.is_none()
                && opts.run_id.is_none()
                && opts.observer.is_empty()
        );
        assert_eq!(opts.episode, "local-41-7000000013");
        let opts = given(&words(&[
            "--profile=p",
            "--role=r",
            "--episode=id",
            "--plat=selected",
            "--controller-s",
            "2.5",
            "--cargo=program",
            "--art=logs",
            "--cus=custody",
            "--ob=obs",
            "--environment=inputs",
            "--run-id=run",
            "--controller=controller",
            "--man=manifest",
        ]));
        assert_eq!(opts.platform.unwrap(), "selected");
        assert_eq!(opts.episode, "id");
        assert_eq!(opts.controller_seconds, 2.5);
        assert_eq!(opts.cargo, "program");
        assert_eq!(opts.artifacts, Path::new("logs"));
        assert_eq!(opts.custody, Path::new("custody"));
        assert_eq!(opts.observer, "obs");
        assert_eq!(opts.environment.as_deref(), Some(Path::new("inputs")));
        assert_eq!(opts.run_id.unwrap(), "run");
        assert_eq!(opts.controller.unwrap(), "controller");
        assert_eq!(opts.manifest, Path::new("manifest"));
    });
}

/// Removing the duration option or redirecting the loop to the artifacts directory lets the same role record its end.
#[test]
fn runtime_refusals_pin_the_stream_exit_and_end_event() {
    in_role("runtime_refusals_pin_the_stream_exit_and_end_event", || {
        let doc = parsed(DATA);
        let rows = list(field(&doc, "runtime"));
        assert_eq!(rows.len(), 3);
        for row in rows {
            let p = Place::new();
            let args = p.args(row);
            let expected = list(field(row, "result"));
            if args[0] == "--controller-seconds" {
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
                p.rejected(&args[2..], field(row, "result"));
            } else {
                assert_eq!(expected[0], parsed("1"));
                assert_eq!(string(&expected[1]), "");
                assert_eq!(
                    string(&expected[2]),
                    "RuntimeError: Symlink loop from '{root}/loop'\n"
                );
                std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
                assert_eq!(
                    p.call(&args),
                    (
                        1,
                        String::new(),
                        format!(
                            "hardware-lane: symlink loop from {}\n",
                            Text::from_os(p.at("loop").as_os_str()).repr()
                        )
                    )
                );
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
        let table = parsed(DATA);
        let [row] = list(field(&table, "depth")) else {
            panic!("one nesting row")
        };
        assert_eq!(field(row, "depth"), &parsed("1200"));
        assert_eq!(field(row, "exit"), &parsed("1"));
        assert_eq!(string(field(row, "stdout")), "");
        assert!(string(field(row, "error")).starts_with("RecursionError:"));
        assert_eq!(field(row, "unchanged"), &Value::Bool(true));
        let deep = format!("{}0{}\n", "[".repeat(1200), "]".repeat(1200));
        fs::write(p.at("obs/sample.jsonl"), &deep).unwrap();
        assert_eq!(p.call(&args), ok);
        assert_eq!(p.log().unwrap(), deep);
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
            let p = Place::new();
            let path = p.at("assignments");
            fs::write(&path, "KESTRIKE_A=1\n").unwrap();
            let role = parsed(
                r#"{"env":{"KESTRIKE_X":"pinned"},"cases":[{"inputs":["KESTRIKE_A","KESTRIKE_Z"]},{"inputs":{"KESTRIKE_B":0,"KESTRIKE_Z":1}}]}"#,
            );
            let loaded = |role: &Value| assignments(&path, object(role), &Text::from("p/r"));
            assert_eq!(
                loaded(&role).err().unwrap(),
                format!(
                    "role environment {} lacks ['KESTRIKE_B', 'KESTRIKE_X', 'KESTRIKE_Z'] for p/r",
                    path.display()
                )
                .as_str()
            );
            fs::write(
                &path,
                "KESTRIKE_A=1\nKESTRIKE_B=\nKESTRIKE_X=different\nKESTRIKE_Z=last",
            )
            .unwrap();
            assert_eq!(loaded(&role).unwrap().pairs["KESTRIKE_X"], "different");
        },
    );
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
            check_refusal_writer(
                "absent",
                "rejected input: no role 'absent' in profile 'host-pair'\n",
            );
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
        },
    );
}

fn compare_encoding(kind: &str, code: u8, out: &[u8]) {
    let table = parsed(DATA);
    let rows = list(field(&table, "encoding"));
    assert_eq!(rows.len(), 4);
    let hex = out.iter().map(|b| format!("{b:02x}")).collect::<String>();
    for handler in ["strict", "surrogateescape"] {
        let mut matching = rows
            .iter()
            .filter(|r| string(field(r, "kind")) == kind && string(field(r, "handler")) == handler);
        let row = matching.next().expect("recorded input and handler");
        assert!(matching.next().is_none());
        if kind == "path" && handler == "strict" {
            assert_eq!(field(row, "code"), &parsed("1"));
            assert_eq!(string(field(row, "stdout_hex")), "");
        } else {
            assert_eq!(field(row, "code"), &parsed(&code.to_string()));
            assert_eq!(string(field(row, "stdout_hex")), hex);
        }
        if field(row, "code") == &parsed("1") {
            assert!(string(&list(field(row, "error"))[0]).starts_with("UnicodeEncodeError:"));
        }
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
                b"rejected input: role environment \xff is not an absolute path\n"
            );
            compare_encoding("path", 2, &out);
            assert!(err.is_empty());
            p.end("host-pair", "owner");
            let table = parsed(DATA);
            let locale = list(field(&table, "locale"));
            assert_eq!(locale.len(), 2);
            for (row, (enc, exit)) in locale.iter().zip([("ascii", 1), ("latin-1", 2)]) {
                let p = Place::new();
                let (code, out, err) = p.call(&role_args("spdk-volume", "café"));
                assert_eq!((code, err.as_str()), (2, ""));
                assert_eq!(
                    out,
                    "rejected input: no role 'café' in profile 'spdk-volume'\n"
                );
                p.end("spdk-volume", "café");
                assert_eq!(string(field(row, "encoding")), enc);
                assert_eq!(field(row, "ends"), &parsed("[2]"));
                assert_eq!(field(row, "code"), &parsed(&exit.to_string()));
                let hex = if exit == 1 {
                    assert!(
                        string(&list(field(row, "error"))[0]).starts_with("UnicodeEncodeError:")
                    );
                    String::new()
                } else {
                    assert!(list(field(row, "error")).is_empty());
                    out.chars()
                        .map(|c| format!("{:02x}", u8::try_from(u32::from(c)).unwrap()))
                        .collect()
                };
                assert_eq!(string(field(row, "stdout_hex")), hex);
            }
            let rows = list(field(&table, "nul"));
            assert_eq!(rows.len(), 3);
            for (row, (script, ends, suffix)) in rows.iter().zip([
                (
                    r#"[2,"rejected input: ValueError: embedded null byte\n",""]"#,
                    "[2]",
                    "part\0/../dir",
                ),
                (
                    r#"[1,"","RuntimeError: Symlink loop from '{root}/loop'\n"]"#,
                    "[]",
                    "loop/part\0/..",
                ),
                (
                    r#"[1,"spdk-volume/owner: not credited: fixture\n",""]"#,
                    "[1]",
                    "loop/part\0/../../artifacts",
                ),
            ]) {
                let p = Place::new();
                std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
                assert_eq!(field(row, "result"), &parsed(script));
                assert_eq!(field(row, "ends"), &parsed(ends));
                let mut args = p.args(row);
                assert_eq!(given(&args).artifacts.as_os_str(), p.at(suffix).as_os_str());
                assert_eq!(
                    p.call(&args),
                    (
                        2,
                        "rejected input: the artifacts path contains NUL\n".into(),
                        String::new()
                    )
                );
                p.end("spdk-volume", "owner");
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
            compare_encoding("manifest", code, out.as_bytes());
            assert_eq!(
                (code, out, err),
                (
                    1,
                    String::new(),
                    "hardware-lane: the refusal line is not encodable\n".into()
                )
            );
            p.end("spdk-volume", "owner");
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

#[test]
fn each_preflight_process_case_claims_its_own_start() {
    for name in [
        "usage_faults_and_help_end_at_the_option_reader",
        "every_refusal_uses_the_requested_role_for_its_end",
        "a_case_naming_half_a_channel_is_rejected",
        "a_malformed_manifest_or_uncovered_registry_row_is_rejected",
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
