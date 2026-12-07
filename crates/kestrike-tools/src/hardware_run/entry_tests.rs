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
fn given(args: &[OsString]) -> Options {
    let Parsed::Run(args) = read(&top(), args) else {
        panic!("expected valid options")
    };
    args
}

fn in_role(name: &str, run_case: impl FnOnce()) {
    if started_again(TOKEN).is_some() {
        crate::process::ignore_file_size_signal().unwrap();
        run_case();
    } else {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .env_remove("KESTRIKE_HARDWARE_PLATFORM")
            .env("KESTRIKE_MAPPINGS", "ambient");
        if name == "an_empty_platform_variable_names_the_empty_row" {
            command.env("KESTRIKE_HARDWARE_PLATFORM", "");
        }
        rerun(command, module_path!(), name, TOKEN);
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
    fn call(&self, arguments: &[OsString]) -> (u8, String, String) {
        let mut args = words(&["--episode", "sample", "--observer"]);
        args.extend([
            self.at("obs").into_os_string(),
            "--artifacts".into(),
            self.at("artifacts").into_os_string(),
        ]);
        args.extend_from_slice(arguments);
        let kernel = Kernel::new(std::array::from_fn(|_| Text::new()), Text::new(), 0, [0, 0]);
        let host = RoleHost {
            proc_root: &self.at("proc"),
            sys_root: &self.at("sys"),
            boot: &self.at("boot"),
            kernel: &kernel,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self
            .unchanged(|| {
                run(
                    &top(),
                    &args,
                    &host,
                    |_| -> Result<(), ()> { panic!("preflight called the registry") },
                    &mut out,
                    &mut err,
                )
            })
            .expect("preflight changed the artifact tree")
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
        let event = parsed(&log);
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
    fn rejected(&self, args: &[OsString], result: &Value) {
        let [code, line, error] = list(result) else {
            panic!("exit and two streams")
        };
        let missing = "rejected input: FileNotFoundError: [Errno 2] No such file or directory: '{root}/missing'\n";
        let unread = "rejected input: role environment {root}/private is unreadable: [Errno 13] Permission denied: '{root}/private'\n";
        let want = match string(line) {
            "rejected input: UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte\n" => {
                "rejected input: role environment {root}/undecodable is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0\n"
            }
            s if s == missing => {
                "rejected input: the hardware manifest '{root}/missing' cannot be read: No such file or directory (os error 2)\n"
            }
            s if s == unread => {
                "rejected input: role environment {root}/private is unreadable: Permission denied (os error 13)\n"
            }
            s => s,
        };
        let (actual, out, err) = self.call(args);
        assert_eq!(parsed(&actual.to_string()), *code);
        assert_eq!(out, self.expand(want));
        assert_eq!(err, string(error));
        let value = |k| {
            args.windows(2).rfind(|p| p[0] == k).unwrap()[1]
                .to_str()
                .unwrap()
        };
        self.end(value("--profile"), value("--role"));
    }
}

/// Removing the help or unknown option lets the same observer record the missing platform refusal.
#[test]
fn usage_faults_and_help_end_at_the_option_reader() {
    in_role("usage_faults_and_help_end_at_the_option_reader", || {
        let rows = parsed(DATA);
        assert_eq!(list(field(&rows, "usage")).len(), 24);
        let p = Place::new();
        for row in list(field(&rows, "usage")) {
            let args = p.args(row);
            let (code, out, err) = p.call(&args);
            assert!(p.log().is_none());
            let expected = list(field(row, "result"));
            assert_eq!(parsed(&code.to_string()), expected[0], "{args:?}");
            assert_eq!(out, string(&expected[1]));
            assert_eq!(
                err.split_once(": error: ").unwrap().1,
                string(&expected[2]).split_once(": error: ").unwrap().1,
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
        let mut bad = args.clone();
        bad.push("--unknown".into());
        assert!(
            p.call(&bad)
                .2
                .contains(": error: unrecognized arguments: --unknown")
        );
        assert!(p.log().is_none());
        assert_eq!(p.call(&args).0, 2);
        p.end("spdk-volume", "owner");
    });
}

#[test]
fn every_refusal_uses_the_requested_role_for_its_end() {
    in_role("every_refusal_uses_the_requested_role_for_its_end", || {
        let rows = parsed(DATA);
        assert_eq!(list(field(&rows, "refusal")).len(), 10);
        for row in list(field(&rows, "refusal")) {
            let p = Place::new();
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
        let args = given(&words(&[
            "--profile",
            string(p),
            "--role",
            string(r),
            "--episode",
            "fixed",
        ]));
        let roles = object(field(field(field(&doc, "profiles"), string(p)), "roles"));
        assert_eq!(
            readiness_wait(&args, roles, roles.get(string(r)).unwrap()),
            json::text(seconds).parse::<f64>().unwrap()
        );
    }
}

#[test]
fn a_refused_role_file_still_records_the_role_s_end() {
    in_role("a_refused_role_file_still_records_the_role_s_end", || {
        let original = Place::new();
        let original_args = words(&[
            "--profile",
            "host-pair",
            "--role",
            "owner",
            "--platform",
            PLATFORM,
            "--environment",
            "owner.env",
        ]);
        assert_eq!(
            original.call(&original_args),
            (
                2,
                "rejected input: role environment owner.env is not an absolute path\n".to_owned(),
                String::new()
            )
        );
        original.end("host-pair", "owner");
        let rows = parsed(DATA);
        let docs = manifest();
        let profile = "spdk-containment";
        let role = object(field(
            field(field(field(&docs, "profiles"), profile), "roles"),
            "owner",
        ));
        let rows = list(field(&rows, "environment"));
        assert_eq!(rows.len(), 6);
        for row in rows {
            let p = Place::new();
            let path = p.expand(string(field(row, "path")));
            let path = Path::new(&path);
            if let Value::String(content) = field(row, "content") {
                fs::write(path, content.to_str().unwrap()).unwrap();
            }
            if path.ends_with("directory") {
                fs::create_dir(path).unwrap();
            }
            if path.ends_with("private") {
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            }
            let mut args = words(&[
                "--profile",
                profile,
                "--role",
                "owner",
                "--platform",
                PLATFORM,
                "--environment",
            ]);
            args.push(path.into());
            if path.ends_with("private") && fs::File::open(path).is_ok() {
                let line = format!(
                    "rejected input: role environment {} line 1 is not an KESTRIKE_ assignment\n",
                    path.display()
                );
                assert_eq!(p.call(&args), (2, line, String::new()));
                p.end(profile, "owner");
                continue;
            }
            match assignments(path, role, &Text::from("spdk-containment/owner")) {
                Err(reason) => {
                    let expected = p.expand(string(field(row, "reason")));
                    if path.ends_with("private") {
                        assert_eq!(
                            expected,
                            format!(
                                "role environment {} is unreadable: [Errno 13] Permission denied: '{}'",
                                path.display(),
                                path.display()
                            )
                        );
                        assert_eq!(
                            reason.to_string(),
                            format!(
                                "role environment {} is unreadable: Permission denied (os error 13)",
                                path.display()
                            )
                        );
                    } else {
                        assert_eq!(reason.to_string(), expected);
                    }
                    p.rejected(&args, field(row, "result"));
                }
                Ok(loaded) => {
                    assert_eq!(loaded.digest, string(field(row, "sha256")));
                    let expect = object(field(row, "pairs"));
                    assert_eq!(loaded.pairs.len(), expect.len());
                    for (k, v) in expect.iter() {
                        assert_eq!(loaded.pairs[k.to_str().unwrap()], string(v));
                    }
                    args.extend(words(&["--episode", "fixed"]));
                    let opts = given(&args);
                    let interrupt = Interrupt::new();
                    let mut ambient = Vec::new();
                    let lane = prepare(&opts, &interrupt, &mut ambient).unwrap();
                    assert_eq!(
                        environ::get(&lane._environment, "KESTRIKE_MAPPINGS").unwrap(),
                        " =second= "
                    );
                    assert_eq!(
                        lane._run.record().get("test_id"),
                        Some(&parsed("\"owner\""))
                    );
                    let manifest_hash =
                        crate::python::hexdigest(&fs::read(&opts.manifest).unwrap());
                    let receipt=parsed(r#"{"envelope":{"version":1,"section":"hardware"},"hardware":{"profile":"spdk-containment","role":"owner","episode":"fixed","attempts_allowed":1,"retries":0,"cases":[],"first_failure":null,"credited":false,"manifest_sha256":"HASH","environment_file":{"path":PATH,"sha256":"FILE"}}}"#.replace("HASH",&manifest_hash).replace("FILE",string(field(row,"sha256"))).replace("PATH",&json::text(&Value::String(Text::from_os(path.as_os_str())))).as_str());
                    assert_eq!(
                        json::text_sorted(&Value::Object(lane._receipt)),
                        json::text_sorted(&receipt)
                    );
                    assert_eq!(
                        environ::get(&ambient, "KESTRIKE_MAPPINGS").unwrap(),
                        "ambient"
                    );
                }
            }
        }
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
            "--plat",
            PLATFORM,
            "--controller",
            "'with spaces'",
            "--environment=",
        ]);
        assert_eq!(p.call(&args), (2, END.to_owned(), String::new()));
        p.end("host-pair", "client");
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
        assert_eq!(opts._custody, Path::new(hl::CUSTODY_DIR));
        assert_eq!(opts.cargo, "cargo");
        assert_eq!(opts._controller_seconds, 30.0);
        assert!(
            opts.controller.is_none()
                && opts.environment.is_none()
                && opts.run_id.is_none()
                && opts.observer.is_empty()
        );
        let prefix = format!("local-{}-", std::process::id());
        let ns = opts
            .episode
            .to_str()
            .unwrap()
            .strip_prefix(&prefix)
            .unwrap();
        assert!(ns.parse::<i128>().is_ok());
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
        assert_eq!(opts._controller_seconds, 2.5);
        assert_eq!(opts.cargo, "program");
        assert_eq!(opts.artifacts, Path::new("logs"));
        assert_eq!(opts._custody, Path::new("custody"));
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
                        p.expand("hardware-lane: symlink loop from '{root}/loop'\n")
                    )
                );
                assert!(p.log().is_none());
                fs::remove_file(p.at("loop")).unwrap();
                std::os::unix::fs::symlink("artifacts", p.at("loop")).unwrap();
                assert_eq!(p.call(&args), (2, END.to_owned(), String::new()));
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
        fs::remove_dir_all(p.at("obs")).unwrap();
        fs::write(p.at("obs"), "occupied").unwrap();
        assert_eq!(p.call(&args), ok);
        assert_eq!(fs::read_to_string(p.at("obs")).unwrap(), "occupied");
    });
}

#[test]
fn the_file_supplies_every_declared_name_independently_of_ambient_values() {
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
}

#[test]
fn the_artifact_resolver_identifies_loops_and_its_nesting_limit() {
    crate::paths::tests::on_main_thread_stack(|| {
        let p = Place::new();
        std::os::unix::fs::symlink("loop", p.at("loop")).unwrap();
        for at in 0..=paths::DEPTH {
            std::os::unix::fs::symlink((at + 1).to_string(), p.at(&at.to_string())).unwrap();
        }
        for (name, opening) in [
            ("loop", "symlink loop from "),
            ("0", "links nest more than "),
        ] {
            let e = paths::resolve(&p.at(name)).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::Other);
            assert!(e.to_string().starts_with(opening));
            assert!(
                matches!(artifact_error(e),Failure::ResolutionFault(s) if s.starts_with(opening))
            );
        }
        for error in [
            io::Error::other("failed read"),
            io::Error::new(io::ErrorKind::InvalidInput, "symlink loop from x"),
        ] {
            assert!(matches!(artifact_error(error), Failure::Refused(_)));
        }
    });
}
