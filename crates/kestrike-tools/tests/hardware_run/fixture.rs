//! The scratch state of one row: a directory of its own with the stand-ins' wrappers, the scratch
//! `proc` and `sys` roots, the package directory, the row's manifest and replay, and a Git checkout
//! `tree` in which the role runs. Dropping the state removes the directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use crate::pre_push_checks::push::fresh;
use crate::restart::{bounded, executable, shell_token, shell_word};
use crate::scratch_support::scratch_root;

pub const STATE: &str = "HARDWARE_RUN_STATE";
pub const STARTS: &str = "HARDWARE_RUN_STARTS";
pub const STANDIN_STARTS: &str = "HARDWARE_RUN_STANDIN_STARTS";
pub const STANDIN: &str = "HARDWARE_RUN_STANDIN";
pub const HELD: &str = "HARDWARE_RUN_HELD";
pub const RAISE: &str = "HARDWARE_RUN_RAISE";
pub const NUL: &str = "HARDWARE_RUN_NUL";
pub const NUL_MANIFEST: &str = "HARDWARE_RUN_NUL_MANIFEST";
pub const PENDING: &str = "HARDWARE_RUN_PENDING";
pub const STALE: &str = "HARDWARE_RUN_STALE";
pub const ROLE_TEST: &str = "hardware_run::roles::role";
pub const STANDIN_TEST: &str = "hardware_run::roles::standin";
const GIT_LIMIT: Duration = Duration::from_secs(60);
/// The longest run of one role, its stand-ins included.
pub const ROLE_LIMIT: Duration = Duration::from_secs(120);

static COMMITTED: LazyLock<Value> = LazyLock::new(|| {
    let manifest = fs::read(top().join("scripts/hardware-profiles.json"))
        .expect("the committed manifest reads");
    let recorded =
        match json::parse(include_str!("run_recorded.json")).expect("the document is JSON") {
            Value::Object(document) => document,
            other => panic!("the document is an object, not {other:?}"),
        };
    assert_eq!(
        kestrike_tools::python::hexdigest(&manifest),
        string(object(recorded.get("recorded")).get("manifest_sha256")),
        "the committed manifest moved since the recording; run the recorder that the document's member `recorded` names against a checkout that holds the moved manifest"
    );
    json::parse(std::str::from_utf8(&manifest).expect("the committed manifest is UTF-8"))
        .expect("the committed manifest is JSON")
});

pub static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    LazyLock::force(&COMMITTED);
    match json::parse(include_str!("run_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

pub fn object(value: Option<&Value>) -> &Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub fn string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

/// Each entry pairs a path under the state directory (`proc`, `sys` or `pkg`) with the file's text.
const HOST_FILES: [(&str, &str); 9] = [
    (
        "proc/cpuinfo",
        "processor\t: 0\nBogoMIPS\t: 2000.00\nFeatures\t: fp asimd sve\nCPU implementer\t: 0x41\n\
         CPU architecture: 8\nCPU variant\t: 0x0\nCPU part\t: 0xd4f\nCPU revision\t: 1\n\n",
    ),
    (
        "proc/meminfo",
        "MemTotal:        1024 kB\nHugePages_Total:       0\nHugepagesize:       2048 kB\n",
    ),
    ("proc/cmdline", "console=ttyS0\n"),
    ("sys/devices/virtual/dmi/id/product_name", "test.large\n"),
    ("sys/devices/virtual/dmi/id/bios_version", "1.0\n"),
    ("sys/devices/system/node/online", "0\n"),
    ("sys/bus/pci/devices/0000:00:1f.0/vendor", "0x1d0f\n"),
    ("sys/bus/pci/devices/0000:00:1f.0/device", "0x8061\n"),
    ("pkg/kestrike-fake", "#!/bin/sh\nexit 0\n"),
];

pub struct State {
    pub path: PathBuf,
    pub revision: String,
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn committed() -> Value {
    COMMITTED.clone()
}

fn step<'a>(target: &'a mut Value, key: &Value) -> &'a mut Value {
    match (target, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_mut(&key.to_string())
            .unwrap_or_else(|| panic!("the edit's path names {key}")),
        (Value::Array(items), Value::Integer(at)) => {
            &mut items[at.to_string().parse::<usize>().expect("an index")]
        }
        (target, key) => panic!("no step {key:?} into {target:?}"),
    }
}

fn at<'a>(document: &'a mut Value, path: &[Value]) -> &'a mut Value {
    path.iter().fold(document, |target, key| step(target, key))
}

/// `edited` is the committed manifest with each op of `ops` applied in order: `set` of an object's
/// key and `del` of one.
pub fn edited(ops: &[Value]) -> Value {
    let mut document = committed();
    for op in ops {
        let op = array(Some(op));
        let name = string(op.first());
        let path = array(op.get(1));
        let (last, parents) = path.split_last().expect("an edit names a key");
        let Value::String(key) = last else {
            panic!("an object's key is a text");
        };
        match (name.as_str(), at(&mut document, parents)) {
            ("set", Value::Object(object)) => {
                object.insert(
                    key.clone(),
                    op.get(2).cloned().expect("the edit holds a value"),
                );
            }
            ("del", Value::Object(object)) => {
                object
                    .remove(&key.to_string())
                    .expect("the deleted key stands");
            }
            (name, target) => panic!("no op {name} on {target:?}"),
        }
    }
    document
}

/// `repository` makes a Git checkout at `tree` with one commit of `tracked.txt`, then changes that
/// file for `dirty` or adds an untracked `build-input.toml` for `untracked`, and returns the
/// revision of the commit.
fn repository(tree: &Path, kind: &str) -> String {
    fs::create_dir(tree).expect("the tree is made");
    fs::write(tree.join("tracked.txt"), "one\n").expect("the tracked file is written");
    git(tree, &["init", "-q", "--template="]);
    git(tree, &["add", "tracked.txt"]);
    git(tree, &["commit", "-q", "-m", "init"]);
    let head = git(tree, &["rev-parse", "HEAD"]);
    match kind {
        "dirty" => fs::write(tree.join("tracked.txt"), "two\n").expect("the tracked file changes"),
        "untracked" => {
            fs::write(tree.join("build-input.toml"), "stray\n").expect("the file is written")
        }
        "clean" => {}
        other => panic!("no tree {other}"),
    }
    String::from_utf8(head)
        .expect("a revision is UTF-8")
        .trim()
        .to_owned()
}

fn git(tree: &Path, args: &[&str]) -> Vec<u8> {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
        ])
        .arg(tree)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", tree.parent().expect("the tree has a parent"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .stdin(Stdio::null());
    let output = bounded(command, GIT_LIMIT);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

pub struct Ended {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

impl State {
    /// `new` defaults `tree` to `clean`, overlays `row`'s `replay` answers on the defaults, applies
    /// the `manifest` edits, and writes `files` under the state directory.
    pub fn new(row: &Object) -> Self {
        let dirs: Vec<String> = match row.get("dirs") {
            Some(Value::Array(dirs)) => dirs.iter().map(|name| string(Some(name))).collect(),
            _ => Vec::new(),
        };
        let files: Vec<(String, String)> = match row.get("files") {
            Some(Value::Object(files)) => files
                .iter()
                .map(|(name, text)| (name.to_string(), string(Some(text))))
                .collect(),
            _ => Vec::new(),
        };
        let links: Vec<(String, String)> = match row.get("links") {
            Some(Value::Object(links)) => links
                .iter()
                .map(|(name, target)| (name.to_string(), string(Some(target))))
                .collect(),
            _ => Vec::new(),
        };
        let names = dirs
            .iter()
            .chain(files.iter().map(|(name, _)| name))
            .chain(links.iter().map(|(name, _)| name));
        for name in names {
            assert!(
                !name.is_empty()
                    && Path::new(name)
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_))),
                "the row's name {name:?} stands inside the state"
            );
            for (link, _) in &links {
                assert!(
                    name == link || !Path::new(name).starts_with(link),
                    "the row's name {name:?} stands under its link {link:?}"
                );
            }
        }
        let path = fresh(scratch_root(), "hardware-run-");
        let path = path.canonicalize().expect("the scratch path resolves");
        let plain = path.to_str().is_some_and(|path| {
            path.bytes().all(|byte| {
                (byte == b' ' || byte.is_ascii_graphic()) && !b"\"'\\:%".contains(&byte)
            })
        });
        assert!(
            plain,
            "the scratch path {} holds a byte outside printable ASCII, a quote, an apostrophe, a backslash, a colon or a percent sign, which the recorded texts and PATH cannot carry",
            path.display()
        );
        for (name, text) in HOST_FILES {
            let file = path.join(name);
            fs::create_dir_all(file.parent().expect("a host file has a parent"))
                .expect("the host directory is made");
            fs::write(&file, text).expect("the host file is written");
        }
        for directory in ["bin", "starts", "standin-starts"] {
            fs::create_dir(path.join(directory)).expect("the directory is made");
        }
        executable(&path.join("cargo"), &wrapper("cargo"));
        executable(&path.join("bin/cargo"), &wrapper("cargo"));
        executable(&path.join("bin/rustc"), &wrapper("rustc"));
        let kind = match row.get("tree") {
            Some(Value::String(kind)) => kind.to_string(),
            _ => "clean".to_owned(),
        };
        let revision = repository(&path.join("tree"), &kind);
        let mut replay = object(DOCUMENT.get("replay")).clone();
        if let Some(Value::Object(answers)) = row.get("replay") {
            for (call, answer) in answers.iter() {
                replay.insert(call.clone(), answer.clone());
            }
        }
        fs::write(path.join("replay.json"), json::text(&Value::Object(replay)))
            .expect("the replay is written");
        if let Some(Value::Array(ops)) = row.get("manifest") {
            fs::write(path.join("manifest.json"), json::line(&edited(ops)))
                .expect("the manifest is written");
        }
        for name in &dirs {
            fs::create_dir_all(path.join(name)).expect("the row's directory is made");
        }
        for (name, text) in &files {
            fs::write(path.join(name), text).expect("the row's file is written");
        }
        let root = path.to_str().expect("the scratch path is UTF-8");
        for (name, target) in &links {
            std::os::unix::fs::symlink(target.replace("<state>", root), path.join(name))
                .expect("the row's link is made");
        }
        Self { path, revision }
    }

    pub fn marked(&self, text: &str) -> String {
        text.replace(
            "<state>",
            self.path.to_str().expect("the scratch path is UTF-8"),
        )
        .replace("<revision>", &self.revision)
    }

    /// `command` configures `/bin/sh` to run the role in `tree` with the marked `arguments`, through
    /// the shell words `via` ahead of the role, with `redirects` on the role's own `exec`. The
    /// role's environment includes `HOME` (the state directory), the state's `PATH` and Git
    /// settings, `RUSTFLAGS`, `KESTRIKE_PEER`, the variables of the stand-ins and each pair of
    /// `extra`.
    pub fn command(
        &self,
        arguments: &[String],
        extra: &[(String, String)],
        via: &str,
        redirects: &str,
    ) -> Command {
        let exe = std::env::current_exe().expect("the test executable is known");
        let state = self.path.to_str().expect("the scratch path is UTF-8");
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!(
                "{}exec {via}\"$0\" \"$@\" 3>&1 4>&2 1>/dev/null 2>/dev/null{redirects}",
                shell_token(STARTS)
            ))
            .arg(&exe)
            .args(["--exact", ROLE_TEST, "--test-threads", "1", "--"])
            .args(arguments.iter().map(|argument| self.marked(argument)))
            .current_dir(self.path.join("tree"))
            .env_clear()
            .env("PATH", format!("{state}/bin:/usr/bin:/bin"))
            .env("HOME", state)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("RUSTFLAGS", "-C debuginfo=1")
            .env("KESTRIKE_PEER", "10.0.1.9")
            .env(STATE, state)
            .env(STARTS, self.path.join("starts"))
            .env(STANDIN_STARTS, self.path.join("standin-starts"))
            .stdin(Stdio::null());
        for (name, value) in extra {
            command.env(name, self.marked(value));
        }
        command
    }

    /// `role` runs the role to its end within [`ROLE_LIMIT`].
    pub fn role(&self, arguments: &[String], extra: &[(String, String)]) -> Ended {
        let output = bounded(self.command(arguments, extra, "", ""), ROLE_LIMIT);
        self.checked();
        Ended {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).expect("the role writes UTF-8"),
            err: String::from_utf8(output.stderr).expect("the role writes UTF-8"),
        }
    }

    /// `events` returns the objects of `observer/<episode>.jsonl` in line order, or none where the
    /// read fails.
    pub fn events(&self, episode: &str) -> Vec<Object> {
        let log = self.path.join("observer").join(format!("{episode}.jsonl"));
        let Ok(text) = fs::read_to_string(log) else {
            return Vec::new();
        };
        text.lines()
            .map(|line| match json::parse(line).expect("an event is JSON") {
                Value::Object(event) => event,
                other => panic!("an event is an object, not {other:?}"),
            })
            .collect()
    }

    pub fn left(&self) -> Vec<String> {
        let wanted = [
            STATE.as_bytes(),
            b"=",
            self.path.as_os_str().as_encoded_bytes(),
        ]
        .concat();
        let mut left = Vec::new();
        for entry in fs::read_dir("/proc").expect("the process table lists") {
            let entry = entry.expect("the process table lists");
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let Ok(environ) = fs::read(entry.path().join("environ")) else {
                continue;
            };
            let state = fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
            let ended = state
                .rsplit_once(')')
                .is_none_or(|(_, rest)| rest.trim_start().starts_with(['Z', 'X']));
            if !ended && environ.split(|&byte| byte == 0).any(|pair| pair == wanted) {
                left.push(name);
            }
        }
        left
    }

    pub fn calls(&self) -> Vec<String> {
        let text = match fs::read_to_string(self.path.join("calls.txt")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("the stand-ins' calls read: {error}"),
        };
        text.lines().map(str::to_owned).collect()
    }

    /// `checked` panics with the text of a panic of the role or of a stand-in.
    pub fn checked(&self) {
        for name in ["role.failed", "standin.failed"] {
            let failed = self.path.join(name);
            assert!(
                !failed.exists(),
                "{name}: {}",
                fs::read_to_string(&failed).unwrap_or_default()
            );
        }
    }

    /// `run_directories` lists each entry of the state's two artifacts directories; a missing
    /// directory contributes zero entries, and any other listing error causes a panic.
    pub fn run_directories(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for root in [
            self.path.join("artifacts"),
            self.path.join("tree/target/hardware"),
        ] {
            let entries = match fs::read_dir(&root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => panic!("{}: {error}", root.display()),
            };
            for entry in entries {
                found.push(entry.expect("the artifacts list").path());
            }
        }
        found
    }

    /// `untouched` asserts that the role called no stand-in, made no run directory and reached no
    /// registry check.
    pub fn untouched(&self) {
        assert_eq!(self.calls(), Vec::<String>::new(), "no stand-in runs");
        assert_eq!(
            self.run_directories(),
            Vec::<PathBuf>::new(),
            "no run directory is made"
        );
        assert!(
            !self.path.join("registry.seen").exists(),
            "the registry check is not called"
        );
    }
}

/// `wrapper` returns a shell script that starts this test executable as the stand-in `role` with
/// the caller's arguments after `--`, hands the real standard output and standard error to the
/// stand-in as descriptors 3 and 4, and sends libtest's own lines to `/dev/null`.
fn wrapper(role: &str) -> String {
    let exe = std::env::current_exe().expect("the test executable is known");
    format!(
        "#!/bin/sh\n{STANDIN}={role}\nexport {STANDIN}\n{}exec {} --exact {STANDIN_TEST} --test-threads 1 -- \"$@\" \
         3>&1 4>&2 1>/dev/null 2>/dev/null\n",
        shell_token(STANDIN_STARTS),
        shell_word(&exe)
    )
}

/// `published` returns the text at `path` once it ends in a newline and panics if the wait reaches
/// [`ROLE_LIMIT`].
pub fn published(path: &Path) -> String {
    let begun = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text;
        }
        assert!(
            begun.elapsed() < ROLE_LIMIT,
            "{} is published",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// `waited` reaps `child` within [`ROLE_LIMIT`], or kills it and panics.
pub fn waited(mut child: Child) -> std::process::ExitStatus {
    let begun = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("the role's state reads") {
            return status;
        }
        if begun.elapsed() >= ROLE_LIMIT {
            let reaped = killed(&mut child);
            panic!("the role ran past {ROLE_LIMIT:?}; reaped behind SIGKILL: {reaped}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

const REAP: Duration = Duration::from_secs(10);

pub fn killed(child: &mut Child) -> bool {
    let _ = child.kill();
    let begun = Instant::now();
    loop {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        let Some(left) = REAP.checked_sub(begun.elapsed()) else {
            return false;
        };
        thread::sleep(left.min(Duration::from_millis(10)));
    }
}
