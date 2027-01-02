//! A clone of the checkout for the cases of `weaken-orderings run`, with `cargo`, `rustc` and the GenMC
//! lane replaced by stand-ins, and readers of the report the run leaves.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Debug;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::genmc::read_decoded;
use kestrike_tools::git::REPOSITORY_VARIABLES;
use kestrike_tools::json::{self, Object, Text, Value};
use kestrike_tools::orderings::check::CATALOG;
use kestrike_tools::orderings::sources::loom_site;
use kestrike_tools::plants::{Creation, Staging, publish_staged};

use super::standins::{recorded, suffixed, wrapper};
use super::{BINARY, scratch, top};
use crate::paths::tests::Scratch;
use crate::restart::shell_word;

/// The time [`Fixture::wait_for`] waits for a marker of a run that still runs.
pub const MARKER_CEILING: Duration = Duration::from_secs(600);

pub const FILL_MODEL: &str = "storage::fill_model::";
pub const RUN_FENCE: &str = "fill-run-fence";
pub const RUN_FAILURE: &str = "a departed record whose owner had not ended";
pub const DEPART_ROW: &str = "fill-depart-release";
pub const JOIN_ROW: &str = "row-detach";
pub const JOIN_FREED: &str = "a follower's record was freed or reissued under it";
pub const CREDIT_ROW: &str = "credit-add";
pub const CREDIT_CASES: [&str; 4] = [
    "credit-seq-empty",
    "credit-seq-pool1",
    "credit-seq-stale",
    "credit-seq-two",
];
pub const CREDIT_FLAGGED: &str = "a record holding credits is flagged";
pub const GRACE_ROW: &str = "grace-pin-store";
pub const ANCHOR_RELEASED: &str = "protection violated: anchor released under a pinned reader";
pub const RETAIN: &str = "protection violated: a pinned reader's retain refused";
pub const CUTOFF: &str =
    "protection violated: a scan after the close missed an admitted interval's live pin";
pub const REVISION: &str = "0000000000000000000000000000000000000000";

pub fn run_tests() -> [String; 2] {
    [
        format!("{FILL_MODEL}two_owners_on_one_key_and_a_servicer_observing_the_run"),
        format!("{FILL_MODEL}three_participants_over_two_keys_observing_the_run"),
    ]
}

pub fn depart_tests() -> Vec<String> {
    let mut tests = vec![
        format!("{FILL_MODEL}two_owners_on_one_key_and_a_servicer"),
        format!("{FILL_MODEL}three_participants_over_two_keys_reach_the_serial_maximum"),
    ];
    tests.extend(run_tests());
    tests
}

pub fn run_site() -> (String, usize) {
    let top = top();
    let read = |path: &str| read_decoded(&top, path);
    loom_site(&run_tests()[0], RUN_FAILURE, &top, &read)
        .expect("the model source stands in the checkout")
        .expect("the failure has one site")
}

pub fn run_at() -> String {
    let (path, line) = run_site();
    format!("{path}:{line}")
}

pub fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

pub fn object(members: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

pub fn entry(lane: &str, tests: &[&str], failure: &str) -> Value {
    object(&[
        ("lane", text(lane)),
        ("tests", texts(tests)),
        ("failure", text(failure)),
    ])
}

pub fn seeded() -> Vec<(&'static str, Vec<Value>)> {
    let run = run_tests();
    let run: Vec<&str> = run.iter().map(String::as_str).collect();
    let depart = depart_tests();
    let depart: Vec<&str> = depart.iter().map(String::as_str).collect();
    vec![
        (RUN_FENCE, vec![entry("loom", &run, RUN_FAILURE)]),
        (DEPART_ROW, vec![entry("loom", &depart, RUN_FAILURE)]),
        (
            JOIN_ROW,
            vec![entry("genmc", &["join-production"], JOIN_FREED)],
        ),
        (
            CREDIT_ROW,
            vec![entry("genmc", &CREDIT_CASES, CREDIT_FLAGGED)],
        ),
        (
            GRACE_ROW,
            vec![
                entry("genmc", &["grace1-seq"], ANCHOR_RELEASED),
                entry("genmc", &["grace1-seq"], RETAIN),
                entry("genmc", &["cutoff-pinfirst"], CUTOFF),
            ],
        ),
    ]
}

pub fn row<'c>(catalog: &'c mut Value, id: &str) -> &'c mut Object {
    let Value::Object(catalog) = catalog else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(rows)) = catalog.get_mut("rows") else {
        panic!("the catalog lists rows");
    };
    rows.iter_mut()
        .find_map(|row| match row {
            Value::Object(row) if row.get("id") == Some(&text(id)) => Some(row),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row {id}"))
}

pub fn decided(catalog: &mut Value, id: &str, kind: &str, value: Value) {
    let planted = row(catalog, id);
    for key in ["kill", "survives", "unrun"] {
        planted.remove(key);
    }
    planted.insert("revision", text(REVISION));
    planted.insert(kind, value);
}

pub fn needing(catalog: &mut Value, id: &str, needs: Vec<Value>) {
    let planted = row(catalog, id);
    for key in ["kill", "survives", "unrun", "revision"] {
        planted.remove(key);
    }
    planted.insert("unrun", object(&[("needs", Value::Array(needs))]));
}

pub fn row_ids(catalog: &Value) -> Vec<String> {
    match get(catalog, "rows") {
        Value::Array(rows) => rows.iter().map(|row| string(get(row, "id"))).collect(),
        _ => panic!("the catalog lists rows"),
    }
}

pub fn get<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("no member {key:?} in {value:?}")),
        _ => panic!("{value:?} is no object"),
    }
}

pub fn has(value: &Value, key: &str) -> bool {
    matches!(value, Value::Object(object) if object.get(key).is_some())
}

pub fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        _ => panic!("{value:?} is no string"),
    }
}

pub fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => panic!("{value:?} is no list"),
    }
}

pub fn strings_of(value: &Value) -> Vec<String> {
    items(value).iter().map(string).collect()
}

pub fn number(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        _ => panic!("{value:?} is no integer"),
    }
}

pub fn results(report: &Value, id: &str) -> Vec<String> {
    row_results(report, id)
        .iter()
        .map(|result| string(get(result, "result")))
        .collect()
}

pub fn row_results<'r>(report: &'r Value, id: &str) -> &'r [Value] {
    items(get(get(get(report, "rows"), id), "results"))
}

pub fn sha256_of(path: &Path) -> String {
    kestrike_tools::python::hexdigest(
        &fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
}

pub fn read_json(path: &Path) -> Value {
    let read =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    json::parse(&read).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The settings each Git call of the cases runs with: an identity, no signing and no hooks.
pub const GIT_SETTINGS: [&str; 8] = [
    "-c",
    "user.name=t",
    "-c",
    "user.email=t@t",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.hooksPath=/dev/null",
];

/// `own_git` configures `command` so Git skips the system file and reads an
/// empty global file, and removes each variable of [`REPOSITORY_VARIABLES`]. The command inherits
/// the rest of the environment, `GIT_CONFIG_COUNT` and `GIT_CONFIG_PARAMETERS` included, and Git
/// reads the configuration file of the repository it runs in.
pub fn own_git(command: &mut Command) -> &mut Command {
    for name in REPOSITORY_VARIABLES {
        command.env_remove(name);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
}

pub fn git<S: AsRef<OsStr> + Debug>(repo: &Path, args: &[S]) -> String {
    let mut command = Command::new("git");
    crate::git_support::unmaintained(&mut command)
        .arg("-C")
        .arg(repo)
        .args(GIT_SETTINGS)
        .args(args);
    let output = own_git(&mut command).output().expect("git starts");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).expect("UTF-8")
}

/// `head_bytes` is the bytes of the regular file `name` at `repo`'s `HEAD`, read from Git's object.
pub fn head_bytes(repo: &Path, name: &str) -> Vec<u8> {
    let listed = git(repo, &["ls-tree", "HEAD", "--", name]);
    assert!(
        listed.starts_with("100644 ") || listed.starts_with("100755 "),
        "{name} is a regular file at HEAD: {listed}"
    );
    let mut show = Command::new("git");
    show.arg("-C").arg(repo);
    show.args(["show", &format!("HEAD:{name}")]);
    let output = own_git(&mut show).output().expect("git starts");
    assert!(output.status.success(), "git show {name}: {output:?}");
    output.stdout
}

/// `restore_entry` puts back the entry `HEAD` holds at `name` in `repo`'s working tree, leaving the
/// index as it stands; Git writes the entry itself, a link as a link.
pub fn restore_entry(repo: &Path, name: &str) {
    checked_parents(repo, name);
    git(
        repo,
        &["restore", "--source=HEAD", "--worktree", "--", name],
    );
}

/// `checked_parents` fails the case where a directory of `name` under `repo` is no directory of its own,
/// as a link is, and makes a missing one.
pub fn checked_parents(repo: &Path, name: &str) {
    let mut at = repo.to_owned();
    for part in Path::new(name)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(status) => assert!(status.is_dir(), "{} is no directory", at.display()),
            Err(_) => fs::create_dir(&at).expect("made"),
        }
    }
}

pub fn link_entry(repo: &Path, name: &str, target: &Path) {
    checked_parents(repo, name);
    fs::remove_file(repo.join(name)).expect("removed");
    symlink(target, repo.join(name)).expect("linked");
}

/// `writer_of` opens `fifo` for writing once a reader holds it open. It returns `None` if `running`
/// ends first.
///
/// # Panics
///
/// `writer_of` panics if 120 s pass with no reader, or if an open fails for another reason.
pub fn writer_of(fifo: &Path, running: &mut Running) -> Option<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let start = Instant::now();
    loop {
        let probe = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        match probe {
            Ok(writer) => {
                use std::os::fd::AsRawFd;
                // SAFETY: `fcntl` reads and sets the status flags of a descriptor this function holds.
                let cleared = unsafe {
                    let flags = libc::fcntl(writer.as_raw_fd(), libc::F_GETFL);
                    libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK)
                };
                assert_eq!(cleared, 0, "{}", std::io::Error::last_os_error());
                return Some(writer);
            }
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
            Err(error) => panic!("{}: {error}", fifo.display()),
        }
        if running.ended().is_some() {
            return None;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "no reader came");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn fifo_at(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

pub fn status(repo: &Path) -> String {
    git(
        repo,
        &[
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=all",
        ],
    )
}

/// A run's exit, its two streams and the report it left, `None` where it wrote none.
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
    pub report: Option<Value>,
}

impl Ran {
    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }

    pub fn report(&self) -> &Value {
        self.report
            .as_ref()
            .unwrap_or_else(|| panic!("no report.json; stderr: {}", self.stderr))
    }
}

#[derive(Default)]
pub struct Opts {
    pub work: Option<PathBuf>,
    pub plan: Option<Value>,
    pub env: Vec<Setting>,
    pub umask: Option<libc::mode_t>,
    /// Standard output goes to `/dev/full`, which refuses every write.
    pub full_stdout: bool,
}

/// A clone of the checkout with its tracked changes and untracked files, `cargo` and `rustc` stand-ins in
/// `bin/` and the lane stand-in in place of `scripts/rust-lane.sh`. `base` is the resolved directory that
/// holds them and `given` the path the runs name it by, which reaches `base` through a link where the
/// fixture stands behind one.
pub struct Fixture {
    _scratch: Scratch,
    pub base: PathBuf,
    pub given: PathBuf,
    pub repo: PathBuf,
    pub plan: PathBuf,
    pub catalog: Value,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let scratch = scratch(label);
        let base = scratch.0.canonicalize().expect("the scratch resolves");
        Self::within(scratch, base.clone(), base)
    }

    pub fn behind_link(label: &str) -> Self {
        let scratch = scratch(label);
        let real = scratch.0.join("real");
        fs::create_dir(&real).expect("made");
        let alias = scratch.0.join("alias");
        symlink("real", &alias).expect("linked");
        let base = real.canonicalize().expect("resolves");
        Self::within(scratch, base, alias)
    }

    /// `prepared` is [`Fixture::new`] with `prepare` run on the clone before the fixture writes into it.
    pub fn prepared(label: &str, prepare: impl FnOnce(&Path)) -> Self {
        let scratch = scratch(label);
        let base = scratch.0.canonicalize().expect("the scratch resolves");
        Self::within_prepared(scratch, base.clone(), base, prepare)
    }

    fn within(scratch: Scratch, base: PathBuf, given: PathBuf) -> Self {
        Self::within_prepared(scratch, base, given, |_| {})
    }

    fn within_prepared(
        scratch: Scratch,
        base: PathBuf,
        given: PathBuf,
        prepare: impl FnOnce(&Path),
    ) -> Self {
        let top = top();
        let repo = base.join("repo");
        let mut clone = Command::new("git");
        clone.args(["clone", "-q", "--shared"]).arg(&top).arg(&repo);
        let cloned = own_git(&mut clone).status().expect("git starts");
        assert!(cloned.success());
        prepare(&repo);
        let changed = git(&top, &["diff", "--name-only", "-z", "HEAD"]);
        let untracked = git(&top, &["ls-files", "-z", "--others", "--exclude-standard"]);
        for name in changed.split('\0').chain(untracked.split('\0')) {
            if name.is_empty() {
                continue;
            }
            let (source, target) = (top.join(name), repo.join(name));
            if source.is_file() {
                replace_entry(&repo, name, &fs::read(&source).expect("reads"));
            } else if fs::symlink_metadata(&target).is_ok() {
                checked_parents(&repo, name);
                fs::remove_file(&target).expect("removed");
            }
        }
        let bin = base.join("bin");
        fs::create_dir(&bin).expect("made");
        let stands = [
            ("cargo", wrapper("cargo", &bin)),
            ("rustc", "#!/bin/sh\necho \"rustc $1-stub\"\n".to_owned()),
            ("lane", wrapper("lane", &bin)),
        ];
        for (name, script) in stands {
            executable(&bin.join(name), &script);
        }
        let lane = format!("exec {} \"$@\"\n", shell_word(&bin.join("lane")));
        replace_entry(&repo, "scripts/rust-lane.sh", lane.as_bytes());
        let plan = base.join("plan.json");
        fs::write(&plan, "{}").expect("written");
        let catalog = read_json(&repo.join(CATALOG));
        Self {
            _scratch: scratch,
            base,
            given,
            repo,
            plan,
            catalog,
        }
    }

    /// `commit` writes the catalog with the seeded rows and `change` and commits every change of the clone,
    /// returning the commit.
    pub fn commit_with(&self, change: impl FnOnce(&mut Value)) -> String {
        let mut planted = self.catalog.clone();
        for (id, needs) in seeded() {
            needing(&mut planted, id, needs);
        }
        change(&mut planted);
        replace_entry(&self.repo, CATALOG, json::line(&planted).as_bytes());
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-qm", "planted", "--allow-empty"]);
        git(&self.repo, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    pub fn commit(&self) -> String {
        self.commit_with(|_| {})
    }

    pub fn piped_catalog(&self) -> (PathBuf, Vec<u8>) {
        self.commit();
        let seeded = fs::read(self.repo.join(CATALOG)).expect("reads");
        let fifo = self.base.join("catalog.fifo");
        fifo_at(&fifo);
        link_entry(&self.repo, CATALOG, &fifo);
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["commit", "-qm", "a catalog behind a FIFO"]);
        (fifo, seeded)
    }

    pub fn work(&self, name: &str) -> PathBuf {
        self.given.join(name)
    }

    pub fn resolved(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn command(
        &self,
        rows: &[&str],
        work: &Path,
        plan: Option<&Value>,
        env: &[(&str, Option<String>)],
    ) -> Command {
        let written = plan.map_or_else(|| "{}".to_owned(), json::line);
        fs::write(&self.plan, written).expect("written");
        for suffix in [
            ".seen",
            ".log",
            ".lane",
            ".env",
            ".sleeping",
            ".stopped",
            ".holding",
            ".failed",
        ] {
            let _ = fs::remove_file(suffixed(&self.plan, suffix));
        }
        let mut path = OsString::from(self.base.join("bin"));
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let mut command = Command::new(BINARY);
        // The command clears inherited variables that the `cargo` stand-in records, so the fixture
        // defaults and `env` overrides control the recorded environment.
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(recorded) {
                command.env_remove(&name);
            }
        }
        own_git(&mut command)
            .arg(&self.repo)
            .args(["weaken-orderings", "run", "--work"])
            .arg(work)
            .args(rows.iter().map(|row| format!("--row={row}")))
            .current_dir(&self.base)
            .env("PATH", path)
            .env("STUB_PLAN", &self.plan)
            .env("LOOM_MAX_PREEMPTIONS", "9")
            .env("CARGO_ENCODED_RUSTFLAGS", "--cfg\u{1f}x")
            .env("CARGO_TERM_COLOR", "always")
            .env("CARGO_TERM_QUIET", "true");
        for (name, value) in env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        default_signals(&mut command);
        command
    }

    fn report_of(work: &Path) -> Option<Value> {
        let path = work.join("report.json");
        path.is_file().then(|| read_json(&path))
    }

    fn standins_held(&self) {
        let failed = suffixed(&self.plan, ".failed");
        if let Ok(failed) = fs::read_to_string(failed) {
            panic!("a stand-in failed: {failed}");
        }
    }

    pub fn run_rows(&self, rows: &[&str]) -> Ran {
        self.run_with(rows, Opts::default())
    }

    pub fn run_with(&self, rows: &[&str], opts: Opts) -> Ran {
        let work = opts.work.unwrap_or_else(|| self.work("work"));
        let mut command = self.command(rows, &work, opts.plan.as_ref(), &opts.env);
        if let Some(mask) = opts.umask {
            // SAFETY: the hook runs in the forked child before `exec` and calls only `umask`, which is
            // async-signal-safe.
            unsafe {
                command.pre_exec(move || {
                    libc::umask(mask);
                    Ok(())
                });
            }
        }
        if opts.full_stdout {
            let full = fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .expect("opens");
            command.stdout(full);
        }
        let output = command
            .stdin(Stdio::null())
            .output()
            .expect("the binary starts");
        self.standins_held();
        Ran {
            status: output.status,
            stdout: String::from_utf8(output.stdout).expect("UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8"),
            report: Self::report_of(&work),
        }
    }

    /// `start` starts the run with its standard error in `STUB_PLAN.stderr`.
    pub fn start(&self, rows: &[&str], work: &Path, plan: Value) -> Running {
        self.start_into(rows, work, plan, Stdio::null())
    }

    pub fn start_into(&self, rows: &[&str], work: &Path, plan: Value, stdout: Stdio) -> Running {
        self.started(rows, work, plan, &[], stdout)
    }

    pub fn start_under(&self, rows: &[&str], work: &Path, plan: Value, env: &[Setting]) -> Running {
        self.started(rows, work, plan, env, Stdio::null())
    }

    fn started(
        &self,
        rows: &[&str],
        work: &Path,
        plan: Value,
        env: &[Setting],
        stdout: Stdio,
    ) -> Running {
        let mut command = self.command(rows, work, Some(&plan), env);
        let stderr = fs::File::create(suffixed(&self.plan, ".stderr")).expect("made");
        let child = command
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .expect("the binary starts");
        Running(child)
    }

    /// `halt_line` is the last line the started run wrote to standard error.
    pub fn halt_line(&self) -> String {
        self.lines(".stderr").last().cloned().unwrap_or_default()
    }

    /// `wait_for` waits for the marker file of `suffix`. Each turn reads whether `running` has
    /// ended and then takes the first of four endings that holds:
    ///
    /// 1. The marker stands: the wait returns. The run's end is read ahead of this look, so a
    ///    marker that the run left ahead of its end is found.
    /// 2. A stand-in recorded a failure: the wait panics with that failure's own words.
    /// 3. The run has ended: the wait panics with the run's status and its
    ///    [`Fixture::halt_line`].
    /// 4. [`MARKER_CEILING`] has passed since the wait began: the wait panics and names the
    ///    marker.
    ///
    /// [`MARKER_CEILING`] is the helper's own ceiling and stops a run that hangs. The callers'
    /// waits for `.stopped` and `.holding` stand under bounds of their own.
    pub fn wait_for(&self, suffix: &str, running: &mut Running) {
        let marker = suffixed(&self.plan, suffix);
        let start = Instant::now();
        loop {
            let ended = running.ended();
            if marker.exists() {
                return;
            }
            self.standins_held();
            if let Some(status) = ended {
                let line = self.halt_line();
                panic!("the run ended with {status} and no {suffix} marker: {line}");
            }
            assert!(start.elapsed() < MARKER_CEILING, "no {suffix} marker");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn exists(&self, suffix: &str) -> bool {
        suffixed(&self.plan, suffix).exists()
    }

    pub fn lines(&self, suffix: &str) -> Vec<String> {
        fs::read_to_string(suffixed(&self.plan, suffix))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    pub fn stub_calls(&self) -> Vec<Value> {
        self.lines(".env")
            .iter()
            .map(|line| json::parse(line).expect("a call is JSON"))
            .collect()
    }

    pub fn logged(&self, phase: &str) -> Vec<String> {
        self.lines(".log")
            .iter()
            .filter(|line| line.split(' ').nth(1) == Some(phase))
            .map(|line| line.split(' ').next().unwrap_or_default().to_owned())
            .collect()
    }

    /// Each scoped file of the copy under `work` holds the clone's bytes, and no staging file stands.
    pub fn assert_restored(&self, work: &Path) {
        for name in super::standins::scoped_files(&self.repo) {
            assert_eq!(
                fs::read(work.join("copy").join(&name)).expect("reads"),
                fs::read(self.repo.join(&name)).expect("reads"),
                "{name}"
            );
        }
        assert_eq!(staged(&work.join("copy")), Vec::<PathBuf>::new());
        let listing = |directory: &Path| {
            let mut names: Vec<_> = fs::read_dir(directory)
                .expect("lists")
                .map(|entry| entry.expect("lists").file_name())
                .collect();
            names.sort();
            names
        };
        for name in super::standins::scoped_files(&self.repo) {
            let parent = Path::new(&name).parent().expect("a parent");
            assert_eq!(
                listing(&work.join("copy").join(parent)),
                listing(&self.repo.join(parent)),
                "{}",
                parent.display()
            );
        }
    }
}

/// `replace_entry` puts a new regular file holding `bytes` at `name` under `repo`: created exclusively
/// beside the entry with the entry's permission bits, or 0644 where none stands, and renamed over it, so a
/// link at `name` is replaced and its target keeps its bytes. A parent of `name` under `repo` that is a
/// link fails the case before any write; a missing one is made.
pub fn replace_entry(repo: &Path, name: &str, bytes: &[u8]) {
    checked_parents(repo, name);
    let target = repo.join(name);
    let mode = fs::symlink_metadata(&target)
        .ok()
        .filter(fs::Metadata::is_file)
        .map_or(0o644, |status| status.permissions().mode() & 0o7777);
    let staging = Staging::new(Creation::Exact(mode)).suffix(".fixture");
    publish_staged(&target, bytes, staging).unwrap_or_else(|error| panic!("{error}"));
}

pub(crate) use crate::stand_in::executable;

/// `staged` lists the files under `directory` whose name ends in `.weaken`.
pub fn staged(directory: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at).expect("lists") {
            let entry = entry.expect("lists");
            let kind = entry.file_type().expect("a type");
            if kind.is_dir() {
                pending.push(entry.path());
            } else if entry.file_name().to_string_lossy().ends_with(".weaken") {
                found.push(entry.path());
            }
        }
    }
    found
}

fn default_signals(command: &mut Command) {
    // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, `sigemptyset`,
    // `sigaddset` and `sigprocmask`, which are async-signal-safe, on a local set.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for number in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                libc::signal(number, libc::SIG_DFL);
                libc::sigaddset(&mut set, number);
            }
            libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
}

/// A started run, killed and reaped when the case ends while it still runs.
pub struct Running(Child);

impl Running {
    pub fn signal(&mut self, number: libc::c_int) {
        assert!(
            matches!(self.0.try_wait(), Ok(None)),
            "the run still runs unreaped"
        );
        let pid = libc::pid_t::try_from(self.0.id()).expect("a pid");
        // SAFETY: `kill` takes two integers; the child is unreaped, so its pid names it.
        assert_eq!(unsafe { libc::kill(pid, number) }, 0);
    }

    pub fn ended(&mut self) -> Option<ExitStatus> {
        self.0.try_wait().expect("the wait succeeds")
    }

    /// `wait` reaps the run within `limit`, or kills it and fails the case.
    pub fn wait(&mut self, limit: Duration) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().expect("the wait succeeds") {
                return status;
            }
            assert!(start.elapsed() < limit, "the run ended within {limit:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub fn ended_by(status: ExitStatus, number: libc::c_int) -> bool {
    status.signal() == Some(number)
}

/// `plan` maps each test or case to its modes, each a `(phase, mode)` pair.
pub fn plan(tests: &[(&str, &[(&str, &str)])]) -> Value {
    let mut plan = Object::new();
    for (test, modes) in tests {
        let modes: Vec<(&str, Value)> = modes
            .iter()
            .map(|(phase, mode)| (*phase, text(mode)))
            .collect();
        plan.insert(*test, object(&modes));
    }
    Value::Object(plan)
}

/// `workflow_pin` is the value of `name` in the `env` block of `repo`'s workflow, its quotes cut.
pub fn workflow_pin(repo: &Path, name: &str) -> String {
    let workflow =
        fs::read_to_string(repo.join(".github/workflows/agent-checks.yml")).expect("reads");
    let block = workflow.split("\njobs:").next().unwrap_or_default();
    let wanted = format!("  {name}:");
    block
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix(&wanted))
        .map(|value| value.trim().trim_matches('"').to_owned())
        .unwrap_or_else(|| panic!("no {name} pin"))
}

pub fn pairs(value: &Value) -> BTreeMap<String, String> {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(name, value)| (name.to_string(), string(value)))
            .collect(),
        _ => panic!("{value:?} is no object"),
    }
}

/// An environment change: a name and its value, or `None` to remove the name.
pub type Setting = (&'static str, Option<String>);

pub fn env(pairs: &[(&'static str, &str)]) -> Vec<Setting> {
    pairs
        .iter()
        .map(|(name, value)| (*name, Some((*value).to_owned())))
        .collect()
}
