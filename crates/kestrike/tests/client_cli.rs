//! `kestrike-client` refuses its words before any effect, and at 2 also
//! where its error stream takes no byte, answers `check`
//! with one line, written with no lock held, runs the stop's words
//! whatever the records read and
//! judges the end record behind them, ends a start that cannot run
//! ahead of any stage, one over an end record of a held release among
//! them, with that record left, ends a start, a `check` and refused words whose
//! writes meet the file size limit by their status, refuses a directory named through a process-relative
//! link, and waits for the state directory's lock where
//! another holder has it. These tests spawn
//! the built binary through `CARGO_BIN_EXE_kestrike-client`; a start that
//! comes up needs a device, and runs in the host exercise. One case starts
//! `kestrike-end-to-end`, the crate's other program over a hosted client,
//! through `CARGO_BIN_EXE_kestrike-end-to-end`: a SIGTERM that waited for
//! that program ends its run at 1 ahead of its client's start.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

#[path = "../src/scratch.rs"]
#[allow(
    dead_code,
    reason = "the program admits a private base alone, so this target makes its directories under the base `scratch()` prepares"
)]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
#[allow(
    dead_code,
    reason = "`scratch` reads the file system type only in the base walks, which this target leaves unused"
)]
mod local_fs;

#[path = "support/file_size_limit.rs"]
mod file_size_limit;

use file_size_limit::capped;

#[path = "support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

#[path = "support/format_set_word.rs"]
mod format_set_word;

#[path = "support/format_set_refusal.rs"]
mod format_set_refusal;

#[test]
fn version_answers_with_the_build_s_revision_and_the_client_s_formats_ahead_of_every_step() {
    use kestrike::failover::rollout::Family;
    let formats = [
        version::reads(Family::Mappings),
        version::both(Family::Frame),
    ];
    for words in [
        &["--version"][..],
        &["-V"],
        &["version"],
        &["version", "--bogus"],
        &["serve", "--state", "--version"],
        &["check", "--state", "/nonexistent", "-V"],
        &["bogus", "--version"],
        &["format-set", "--version"],
        &["stop", "-V", "--", "true"],
    ] {
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        version::assert_answer("kestrike-client", &formats, &client(&args), &args);
    }
    for words in [&["check", "version"][..], &["--Version"], &["-v"]] {
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let refused = client(&args);
        assert_eq!(refused.status.code(), Some(2), "{words:?}");
        assert!(refused.stdout.is_empty(), "{words:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("usage: kestrike-client serve|start-fail"),
            "{words:?}: {stderr}"
        );
        assert!(
            stderr.contains("\n       kestrike-client --version\n"),
            "{words:?}: {stderr}"
        );
        assert!(
            stderr.ends_with(
                "; --version or -V ahead of -- prints the build's revision and formats, and a word behind -- belongs to the stop's command\n"
            ),
            "{words:?}: {stderr}"
        );
    }
    // `stop` passes `--version` and `-V` after `--` to the child command and evaluates the records after the child exits.
    let root = scratch("version");
    let (dir, marker) = (root.join("state"), root.join("ran"));
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    for asked in ["--version", "-V"] {
        let stopped = client(&[
            "stop".as_ref(),
            "--state".as_ref(),
            dir.as_os_str(),
            "--".as_ref(),
            "sh".as_ref(),
            "-c".as_ref(),
            "echo \"$2\" > \"$1\"".as_ref(),
            "sh".as_ref(),
            marker.as_os_str(),
            asked.as_ref(),
        ]);
        let stderr = String::from_utf8_lossy(&stopped.stderr);
        assert_eq!(stopped.status.code(), Some(1), "{asked}: {stderr}");
        assert!(stopped.stdout.is_empty(), "{asked}");
        assert!(
            stderr.contains("no whole ready record stood ahead"),
            "{asked}: {stderr}"
        );
        assert_eq!(fs::read_to_string(&marker).unwrap(), format!("{asked}\n"));
        fs::remove_file(&marker).unwrap();
    }
    let _ = fs::remove_dir_all(&root);
}

/// A fresh 0700 directory under a private parent of this user's home: the
/// program admits a state directory and a mappings' directory only where
/// no other user can write them or a directory above them, which a shared
/// temporary directory does not give.
fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-client-cli-tests");
    kestrike::bind::prepare_state_dir(&base, user()).unwrap();
    scratch::own_dir(&base, name, 0o700)
}

const A: &str = "0f8fad5b-d9cb-469f-a165-70867728950a";
const B: &str = "0f8fad5b-d9cb-469f-a165-70867728950b";
const C: &str = "0f8fad5b-d9cb-469f-a165-70867728950c";

/// This process's user.
fn user() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

fn mode(dir: &Path, mode: u32) {
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
}

/// Serializes the cases' child processes with the spans in which a case
/// holds a directory's lock. A child forked by another case while a lock's
/// file is open here holds that file, and with it the lock, until its
/// `exec` closes it: a step started right behind the lock's drop would
/// then find a holder.
static CHILDREN: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    /// Whether this thread runs inside [`alone`], with [`CHILDREN`] in its hands.
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `body` while no other case forks a child: a lock `body` takes and
/// drops has no holder behind `body`.
fn alone<R>(body: impl FnOnce() -> R) -> R {
    let _children = CHILDREN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ALONE.set(true);
    let value = body();
    ALONE.set(false);
    value
}

fn client(args: &[&OsStr]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    ran(command.env_clear().args(args))
}

/// Runs `command` to its end and returns its output, with [`CHILDREN`] in
/// this thread's hands for that time.
fn ran(command: &mut Command) -> Output {
    let _children = (!ALONE.get()).then(|| {
        CHILDREN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    command.output().unwrap()
}

/// Each variant specifies the disposition and mask the child inherits for SIGTERM or SIGCHLD.
#[derive(Debug, Clone, Copy)]
enum Inherited {
    /// The default action, unblocked.
    Default,
    /// The child ignores SIGTERM and leaves it unblocked.
    Ignored,
    /// The child keeps the default action and blocks SIGTERM.
    Blocked,
    /// The child ignores SIGCHLD, so the kernel reaps that child's own children with no wait.
    Reaping,
}

/// A case's child process. Dropping it kills the child and waits for it.
struct Started(Option<Child>);

impl Started {
    /// The guard kills its child by PID. Requiring [`children_stay_until_waited_for`] keeps that PID reserved until the guard waits for the child.
    fn spawn(command: &mut Command) -> Self {
        assert!(
            children_stay_until_waited_for(),
            "a guarded child starts only where SIGCHLD has its default action and SA_NOCLDWAIT is clear: elsewhere a child can be reaped with no wait of its guard's, and its id can name another process where the guard kills it"
        );
        Self(Some(command.spawn().unwrap()))
    }

    /// As [`Child::wait_with_output`].
    fn wait_with_output(mut self) -> std::io::Result<Output> {
        let child = self.0.take().expect("the child stands until this call");
        child.wait_with_output()
    }
}

impl std::ops::Deref for Started {
    type Target = Child;

    fn deref(&self) -> &Child {
        self.0.as_ref().expect("the child stands until its output")
    }
}

impl std::ops::DerefMut for Started {
    fn deref_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("the child stands until its output")
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Starts `program` with `args` and its output streams piped, and
/// returns at once. `inherited` is the child's disposition and mask of
/// SIGTERM, which stand across its `exec`. The caller runs inside
/// [`alone`]: it holds a lock while the child runs.
/// [`Inherited::Reaping`] sets the child's SIGCHLD disposition.
fn spawned_as(program: &OsStr, args: &[&OsStr], inherited: Inherited) -> Started {
    use std::os::unix::process::CommandExt;
    assert!(ALONE.get(), "a child beside a held lock is spawned alone");
    let mut command = Command::new(program);
    command
        .env_clear()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let prepared = move || {
        // SAFETY: `sigemptyset` initializes `one` before `sigaddset` adds the selected signal. `signal` and `sigprocmask` change only that signal's disposition and mask in the calling process. `sigprocmask` accepts a null old-mask pointer.
        let done = unsafe {
            let (signal, action, how) = match inherited {
                Inherited::Default => (libc::SIGTERM, libc::SIG_DFL, libc::SIG_UNBLOCK),
                Inherited::Ignored => (libc::SIGTERM, libc::SIG_IGN, libc::SIG_UNBLOCK),
                Inherited::Blocked => (libc::SIGTERM, libc::SIG_DFL, libc::SIG_BLOCK),
                Inherited::Reaping => (libc::SIGCHLD, libc::SIG_IGN, libc::SIG_UNBLOCK),
            };
            let mut one: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut one);
            libc::sigaddset(&raw mut one, signal);
            libc::signal(signal, action) != libc::SIG_ERR
                && libc::sigprocmask(how, &raw const one, std::ptr::null_mut()) == 0
        };
        done.then_some(()).ok_or_else(std::io::Error::last_os_error)
    };
    // SAFETY: `pre_exec` requires async-signal-safe code in the child when the parent has several threads. Between `fork` and `exec`, the `pre_exec` closure uses only stack-local storage and async-signal-safe operations. `sigemptyset`, `sigaddset`, `signal`, and `sigprocmask` are async-signal-safe; `last_os_error` reads only `errno`.
    unsafe { command.pre_exec(prepared) };
    Started::spawn(&mut command)
}

#[test]
fn a_child_is_given_sigterm_as_asked_whatever_this_process_was_given() {
    const CASE: &str = "a_child_is_given_sigterm_as_asked_whatever_this_process_was_given";
    let listed = |status: &str| {
        ["SigIgn:", "SigBlk:"].map(|field| {
            let mask = status.lines().find_map(|line| line.strip_prefix(field));
            let mask = u64::from_str_radix(mask.expect(field).trim(), 16).unwrap();
            mask & (1 << (libc::SIGTERM - 1)) != 0
        })
    };
    alone(|| {
        for (inherited, given) in [
            (Inherited::Default, [false, false]),
            (Inherited::Ignored, [true, false]),
            (Inherited::Blocked, [false, true]),
        ] {
            let shown = ["/proc/self/status".as_ref()];
            let child = spawned_as("/bin/cat".as_ref(), &shown, inherited);
            let status = child.wait_with_output().unwrap().stdout;
            let status = String::from_utf8_lossy(&status);
            assert_eq!(listed(&status), given, "{inherited:?}: ignored, blocked");
        }
        let own = fs::read_to_string("/proc/thread-self/status").unwrap();
        if listed(&own) != [false, false] {
            return;
        }
        let again = std::env::current_exe().unwrap();
        for inherited in [Inherited::Ignored, Inherited::Blocked] {
            let exact = ["--exact".as_ref(), CASE.as_ref()];
            let child = spawned_as(again.as_os_str(), &exact, inherited);
            let output = child.wait_with_output().unwrap();
            let printed = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && printed.contains("test result: ok. 1 passed"),
                "in a process given SIGTERM {inherited:?}: {printed}"
            );
        }
    });
}

/// The lines of a settings file of `kestrike-end-to-end` but for its four paths, each a name,
/// a space and a value: the values of the settings reader's own cases.
const END_TO_END_SETTINGS: &str = "\
adapter_slots 4
get_wait_us 1000001
put_wait_us 1000002
put_ttl_ms 86400000
pause_us 1003
port_wait_us 1004
start_wait_us 1005
dataplane.pools.packet_receive.count 1024
dataplane.pools.packet_receive.bytes 16384
dataplane.pools.packet_header.count 508
dataplane.pools.packet_header.bytes 4096
dataplane.pools.read_response.count 2
dataplane.pools.read_response.bytes 8192
dataplane.page_bytes 2097152
dataplane.dma.allow_no_iommu 1
dataplane.nodes 0,3
dataplane.reserve 64
dataplane.descriptors 1025
dataplane.batch 32
dataplane.port 9000
dataplane.hugepage_dir /dev/hugepages
dataplane.recovery_ms 1006
dataplane.teardown_ms 5007
dataplane.peers 10.0.0.2:9001
dataplane.engine_bytes 1073741824
principal 7
clients.endpoint 8
clients.caps.slots 65
clients.caps.window 66
clients.fetch.retry_us 3000
clients.fetch.attempts 30
clients.fetch.window 67
clients.fetch.boxes 4097
clients.upload.retry_us 3001
clients.upload.attempts 31
clients.bootstrap_retry_us 100000
clients.bootstrap_attempts 5
clients.batch 33
slots.shard 9
key 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
key_epoch 10
entries 68
metadata_cap 1026
body_cap 4194304
idle_sleep_us 0
backoff_ceiling_us 1000008
silence_floor_us 100009
owner.request_slots 69
owner.peer_share 70
owner.metadata_cap 1027
owner.body_cap 4194305
owner.read_bytes 262144
owner.read_buffer_bytes 262145
";

/// `kestrike-end-to-end` takes its stop signals through the library's guard, which its own
/// `main` installs. A shell that was started with SIGTERM blocked sends itself SIGTERM, which
/// then waits, and becomes the built program, over the plan and the tape of the program's
/// fixture and a mappings path that does not stand. The guard's install opens SIGTERM, the
/// signal reaches the guard's handler there, and the program's read of the record ahead of
/// its starts ends the run at 1 with the sentence of a stop asked ahead of the client's
/// start and the signal's name. No client is started, so the case needs no device. A program
/// whose `main` installed no guard leaves the signal waiting and goes on to its client's
/// start, which the mappings path refuses at 2.
#[test]
fn a_sigterm_that_waited_for_the_end_to_end_program_ends_its_run_at_one_ahead_of_its_client_s_start()
 {
    let root = scratch("end-to-end-stop");
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/benches/end_to_end/fixture");
    let settings = root.join("settings");
    let text = format!(
        "plan {fixture}/plan\ntape {fixture}/tape\nsamples {}\nmappings {}\n{END_TO_END_SETTINGS}",
        root.join("samples").display(),
        root.join("absent/mappings").display(),
    );
    written(&settings, &text);
    let program = env!("CARGO_BIN_EXE_kestrike-end-to-end");
    let becomes = "kill -s TERM \"$$\" && exec \"$@\"";
    let words = ["-c", becomes, "sh", program, "measure"].map(OsStr::new);
    let words = [&words[..], &[settings.as_os_str()]].concat();
    let shell = || spawned_as("/bin/sh".as_ref(), &words, Inherited::Blocked);
    let (ended, output) = alone(|| ended_or_killed(shell()));
    let said = String::from_utf8_lossy(&output.stderr);
    // Under a hard core limit of zero the program first says, on one line, that the limit
    // stays.
    let said = match said.split_once('\n') {
        Some((first, rest)) if first.starts_with("kestrike-end-to-end: the core limit: ") => rest,
        _ => &said[..],
    };
    assert_eq!(ended.and_then(|ended| ended.code()), Some(1), "{said}");
    assert_eq!(
        said,
        "kestrike-end-to-end: the run was asked to stop ahead of the client's start: SIGTERM\n"
    );
    assert!(output.stdout.is_empty());
    let _ = fs::remove_dir_all(&root);
}

/// Pauses the calling case for `span`.
#[expect(
    clippy::disallowed_methods,
    reason = "the cases of the state directory's lock wait on the built program's process, which runs on the host and outside the simulation"
)]
fn pause(span: Duration) {
    std::thread::sleep(span);
}

/// Waits until `met` holds, through thirty thousand pauses of two
/// milliseconds at most: `what` names what did not come.
fn until(what: &str, met: impl Fn() -> bool) {
    for _ in 0..30_000 {
        if met() {
            return;
        }
        pause(Duration::from_millis(2));
    }
    panic!("{what}");
}

/// The program waits up to two seconds for the state directory's lock.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// A start waits two seconds for stalled output, including a blocked flush.
const STREAM_WAIT: Duration = Duration::from_secs(2);

#[expect(
    clippy::disallowed_methods,
    reason = "the cases of the program's bounds time the built program's process, which runs on the host and outside the simulation"
)]
fn now() -> Instant {
    Instant::now()
}

/// `wait` is the sum of the program's waits between the child's spawn and its exit.
/// `waited` is read by the case's process from ahead of the spawn to behind the child's reaping, so it
/// is a discriminator that hangs on the machine's schedule, between one wait and two and between a wait
/// and none, and no proof of a bound of the program's.
fn held_to(wait: Duration, waited: Duration) {
    assert!(
        waited >= wait && waited < 2 * wait,
        "the child ended {waited:?} after its spawn, and the bounds are the program's wait of {wait:?} and twice that wait"
    );
}

/// Returns `None` as the status of a child it killed.
fn ended_or_killed(mut child: Started) -> (Option<std::process::ExitStatus>, Output) {
    let mut ended = None;
    // On polling exhaustion, the requested pauses total thirty seconds.
    for _ in 0..15_000 {
        ended = child.try_wait().unwrap();
        if ended.is_some() {
            break;
        }
        pause(Duration::from_millis(2));
    }
    if ended.is_none() {
        child.kill().unwrap();
    }
    (ended, child.wait_with_output().unwrap())
}

/// The words of `step` for the client `state` addresses, with `mappings`, one routed peer and the client's identity under [`key_file`].
fn start<'a>(step: &'a str, state: &'a Path, mappings: &'a Path) -> Vec<&'a OsStr> {
    let words = [
        "--peer",
        "10.0.2.7:9000",
        "--shard",
        "7",
        "--principal",
        "3089",
        "--endpoint",
        "14745601",
        "--slots",
        "2",
        "--idle-sleep-us",
        "0",
        "--pool",
        "packet-receive:1024x16384",
        "--pool",
        "packet-header:508x4096",
        "--pool",
        "read-response:1x16384",
        "--page",
        "2M",
        "--node",
        "0",
        "--reserve",
        "600",
        "--descriptors",
        "256",
        "--batch",
        "8",
        "--port",
        "9000",
        "--hugepage-dir",
        "/dev/hugepages",
        "--engine-bytes",
        "67108864",
        "--recovery-ms",
        "30000",
        "--teardown-ms",
        "60000",
        "--no-iommu",
        "refused",
    ];
    let head = [
        step.as_ref(),
        "--state".as_ref(),
        state.as_os_str(),
        "--mappings".as_ref(),
        mappings.as_os_str(),
        "--key-file".as_ref(),
        key_file().as_os_str(),
    ];
    head.into_iter()
        .chain(words.into_iter().map(OsStr::new))
        .collect()
}

/// The key file every start of these cases names: the one line of principal 3089, at mode 0600, in a directory of this target's own.
fn key_file() -> &'static Path {
    static KEY_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    KEY_FILE.get_or_init(|| {
        let path = scratch("credential").join("principal.key");
        written(&path, &format!("3089={}\n", "6b".repeat(32)));
        path
    })
}

/// `host_count` formats free hugepage counts for an end record. Any read or parse error makes the entire result `None`.
fn host_count() -> Option<String> {
    let mut sizes = Vec::new();
    for entry in fs::read_dir("/sys/kernel/mm/hugepages").ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        let size: u64 = name
            .strip_prefix("hugepages-")?
            .strip_suffix("kB")?
            .parse()
            .ok()?;
        let count = fs::read_to_string(entry.path().join("free_hugepages")).ok()?;
        sizes.push((size, count.trim().parse::<u64>().ok()?));
    }
    sizes.sort_unstable();
    let pairs = sizes
        .iter()
        .map(|(size, count)| format!("{size}kB:{count}"));
    Some(pairs.collect::<Vec<_>>().join(","))
}

fn less(count: &str, taken: &str) -> String {
    let pages = |count: &str| {
        let pair = |pair: &str| {
            let (size, pages) = pair.split_once("kB:")?;
            Some((size.to_owned(), pages.parse::<u64>().ok()?))
        };
        let pairs = count.split(',').filter(|pair| !pair.is_empty());
        pairs.map(pair).collect::<Option<Vec<_>>>()
    };
    let rest = || {
        let (count, taken) = (pages(count)?, pages(taken)?);
        if count.len() != taken.len() {
            return None;
        }
        let rest = count
            .iter()
            .zip(&taken)
            .map(|((size, pages), (other, taken))| {
                let rest = pages.checked_sub(*taken).filter(|_| size == other)?;
                Some(format!("{size}kB:{rest}"))
            });
        Some(rest.collect::<Option<Vec<_>>>()?.join(","))
    };
    rest().unwrap_or_else(|| "unread".to_owned())
}

/// Writes at `path` an end record of the start `run` of `word` with the
/// three counts `counts`, in order, `held` as the release's outcome and
/// `ok` as its verdict, which a reader takes only where the record's other
/// pairs give the same. The start's words name 2 MiB pages and back the
/// arena with one: the count behind the arena's stage is `first` less that
/// page, `unread` where `first` holds no free page of that size, and the
/// environment's stage takes none, so `share` records zero pages for each
/// page size of that count, or `unread` with it.
fn end_record(path: &Path, (word, run): (&str, &str), counts: [&str; 3], held: &str, ok: bool) {
    let [first, second, third] = counts;
    let ready = word == "serve";
    let failed = if ready { "none" } else { "Stations" };
    let arena = lowered(first).unwrap_or_else(|| "unread".to_owned());
    let (share, stayed) = (less(&arena, &arena), less(first, third));
    let text = format!(
        "format=1\nword={word}\nrun={run}\nready={ready}\nfailed={failed}\nheld={held}\npage=2048kB\nbacking=1\nfirst={first}\narena={arena}\nenvironment={arena}\nshare={share}\nsecond={second}\nthird={third}\nstayed={stayed}\nok={ok}\n"
    );
    written(path, &text);
}

/// The `serve` ready-record fixture preserves both count fields even when `first` and `second` match.
fn ready_text(run: &str, first: &str, second: &str) -> String {
    format!(
        "format=1\nword=serve\nrun={run}\nfirst={first}\nsecond={second}\nstart_us=1500\nus.Arena=700\nus.Burst=40\n"
    )
}

/// Writes `text` at `path` as a record the program takes: a file of this
/// user's that no other user can write, whatever the process's umask.
fn written(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    mode(path, 0o600);
}

fn result(ok: bool, reason: &str) -> String {
    format!(
        "RESULT {{\"ok\": {ok}, \"open\": null, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}}\n"
    )
}

fn entries(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).unwrap();
    let mut names: Vec<_> = names
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The regular files of `dir`, each by its name with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let whole = |name: String| {
        let path = dir.join(&name);
        path.is_file().then(|| (name, fs::read(path).unwrap()))
    };
    entries(dir).into_iter().filter_map(whole).collect()
}

/// Every refused command line exits 2 with the usage line, prints nothing
/// on standard output and leaves the state directory it names as it was,
/// the records an earlier start left there byte for byte: no
/// first word, an unknown step, a start without one of its words, with an
/// unknown word, with a word outside its grammar, with a deadline word of
/// zero or with words behind `--`,
/// a stop without its words, and a check with a word it does not take or
/// with a state directory that is no absolute path.
#[test]
fn every_refused_command_line_exits_two_with_the_usage_before_any_effect() {
    let dir = scratch("refused");
    fs::write(
        dir.join("ready"),
        "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\n",
    )
    .unwrap();
    let ten = "2048kB:10";
    end_record(
        &dir.join("end"),
        ("serve", A),
        [ten, "2048kB:6", ten],
        "none",
        true,
    );
    let stood = files(&dir);
    let mappings = dir.join("mappings");
    let good = start("serve", &dir, &mappings);
    let state = dir.as_os_str();
    let mut lines: Vec<Vec<&OsStr>> = vec![
        vec![],
        vec!["run".as_ref(), "--state".as_ref(), state],
        vec!["serve".as_ref(), "--state".as_ref(), state],
        vec!["stop".as_ref(), "--state".as_ref(), state],
        vec!["stop".as_ref(), "--state".as_ref(), state, "--".as_ref()],
        vec!["stop".as_ref(), "--".as_ref(), "true".as_ref()],
        vec!["check".as_ref()],
        vec!["check".as_ref(), "--state".as_ref(), "state".as_ref()],
        vec!["format-set".as_ref(), "--state".as_ref(), state],
        vec![
            "check".as_ref(),
            "--state".as_ref(),
            state,
            "--fast".as_ref(),
        ],
    ];
    // A request word without one of its words, with a word of another step, with a value outside its range, with fewer gets than threads or with a state directory that is no absolute path, and a `check requests` without its seed, with a count of threads or of gets the threaded word refuses, or with an arm of another name than the three.
    let requests: [&[&str]; 15] = [
        &["fill", "--limit-ms", "1000"],
        &["fill", "--seed", "7", "--limit-ms", "0"],
        &["miss", "--seed", "7", "--limit-ms", "1000", "--cycle", "1"],
        &[
            "put",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--place",
            "155",
            "--limit-ms",
            "1000",
        ],
        &[
            "concurrent-gets",
            "--seed",
            "7",
            "--threads",
            "9",
            "--gets",
            "100",
            "--limit-ms",
            "1000",
        ],
        &[
            "loaded-stop",
            "--seed",
            "7",
            "--gets",
            "8",
            "--limit-ms",
            "1000",
        ],
        &["status", "--seed", "7"],
        &[
            "check",
            "requests",
            "--cycle",
            "1",
            "--threads",
            "4",
            "--gets",
            "100",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "4",
        ],
        &[
            "concurrent-gets",
            "--seed",
            "7",
            "--threads",
            "4",
            "--gets",
            "3",
            "--limit-ms",
            "1000",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "0",
            "--gets",
            "100",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "9",
            "--gets",
            "100",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "4",
            "--gets",
            "0",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "4",
            "--gets",
            "3",
        ],
        &[
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "1",
            "--threads",
            "4",
            "--gets",
            "100",
            "--arm",
            "restarted",
        ],
    ];
    for words in requests {
        let step = words.iter().take_while(|word| !word.starts_with("--"));
        let mut line: Vec<&OsStr> = step.map(OsStr::new).collect();
        let rest = words[line.len()..].iter().map(OsStr::new);
        line.extend(["--state".as_ref(), state].into_iter().chain(rest));
        lines.push(line);
    }
    lines.push(vec![
        "status".as_ref(),
        "--state".as_ref(),
        "state".as_ref(),
    ]);
    let mut without_page = good.clone();
    let at = good.iter().position(|word| *word == "--page").unwrap();
    without_page.drain(at..at + 2);
    lines.push(without_page);
    let mut unknown = good.clone();
    unknown.extend(["--verbose", "1"].map(OsStr::new));
    lines.push(unknown);
    let mut malformed = good.clone();
    malformed[at + 1] = "4K".as_ref();
    lines.push(malformed);
    // A start whose recovery or teardown deadline is zero: the word is refused where it is read, ahead of the locks and of the earlier start's records.
    for deadline in ["--recovery-ms", "--teardown-ms"] {
        let mut zero = good.clone();
        let word = good.iter().position(|word| *word == deadline).unwrap();
        zero[word + 1] = "0".as_ref();
        lines.push(zero);
    }
    let mut behind = start("start-fail", &dir, &mappings);
    behind.extend(["--", "true"].map(OsStr::new));
    lines.push(behind);
    for line in lines {
        let output = client(&line);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{line:?}: {stderr}");
        assert!(
            stderr.contains("usage: kestrike-client serve|start-fail"),
            "{line:?}: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{line:?}");
        assert_eq!(entries(&dir), ["end", "ready"], "{line:?}");
        assert_eq!(files(&dir), stood, "{line:?}");
    }
    // `--recovery-ms` and `--teardown-ms` accept 1000 through 86400000 milliseconds inclusive. A leading `+`
    // or a leading zero makes `--port` invalid; a leading `+` also makes the port in `--peer` invalid.
    let outside = [
        ("--recovery-ms", "0"),
        ("--recovery-ms", "999"),
        ("--recovery-ms", "86400001"),
        ("--teardown-ms", "0"),
        ("--teardown-ms", "999"),
        ("--teardown-ms", "86400001"),
        ("--port", "+9000"),
        ("--port", "09000"),
        ("--peer", "10.0.2.7:+9000"),
    ];
    for step in ["serve", "start-fail"] {
        for (name, value) in outside {
            let mut line = start(step, &dir, &mappings);
            let at = line.iter().position(|word| *word == name).unwrap();
            line[at + 1] = value.as_ref();
            let output = client(&line);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let row = format!("{step} {name} {value}: {stderr}");
            assert_eq!(output.status.code(), Some(2), "{row}");
            let named = format!(
                "kestrike-client: {name} does not take \"{value}\"\nusage: kestrike-client serve|start-fail"
            );
            assert!(stderr.starts_with(&named), "{row}");
            assert!(output.stdout.is_empty(), "{row}");
            assert_eq!(entries(&dir), ["end", "ready"], "{row}");
            assert_eq!(files(&dir), stood, "{row}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `kestrike-client format-set` prints the set the program's build declares, under the SHA-256 of its own
/// file, and exits 0, and the inspector's `format-compare` reads the set. The word addresses no client: the
/// run is given no state directory and no mappings file, so it reads none and takes no lock. A copy that may
/// not read its own file prints no set and ends 2. A word behind `format-set` other than `--version` and
/// `-V`, which answer the version, ends 2 where the refusal's line cannot be written, on a device that takes
/// no byte and at the process's file size limit. The word `build` names no step: status 2, the refusal of
/// the first word and no set, where a client that answered it with its set would print one. The runs start
/// while no other case of the target forks a child, as each start of the program here does, so no child of
/// theirs inherits a sibling case's lock descriptor.
#[test]
fn format_set_prints_the_client_s_set_and_addresses_no_client() {
    alone(|| {
        let client: &Path = env!("CARGO_BIN_EXE_kestrike-client").as_ref();
        let set = format_set_word::printed_set(client, "kestrike-client");
        format_set_word::read_by_format_compare(
            env!("CARGO_BIN_EXE_kestrike-inspect").as_ref(),
            &set,
        );
        format_set_word::an_unread_executable_prints_no_set(client, "kestrike-client");
        format_set_refusal::ends_2_where_standard_error_takes_no_byte(client);
        let unknown = self::client(&["build".as_ref()]);
        assert_eq!(unknown.status.code(), Some(2));
        assert_eq!(unknown.stdout, b"");
        assert!(
            String::from_utf8_lossy(&unknown.stderr).starts_with(
                "kestrike-client: the first word is serve, stop, start-fail, check, fill, put, get, miss, concurrent-gets, status, loaded-stop or format-set\n"
            ),
            "{unknown:?}"
        );
    });
}

/// `count` with one page fewer of the 2048 kB size, the pages an end
/// record of [`end_record`] backs its arena with; `None` for a count that
/// holds no free page of that size.
fn lowered(count: &str) -> Option<String> {
    let mut lowered = None;
    let pairs = count
        .split(',')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let pages = pair.strip_prefix("2048kB:");
            match pages.and_then(|pages| pages.parse::<u64>().ok()) {
                Some(pages) if pages > 0 => {
                    lowered = Some(());
                    format!("2048kB:{}", pages - 1)
                }
                _ => pair.to_owned(),
            }
        });
    let pairs = pairs.collect::<Vec<_>>().join(",");
    lowered.map(|()| pairs)
}

/// `check` exits 0 with one `RESULT` line. Over a state directory with no
/// end record `ok` is false. Over the record of a served start whose first
/// count is the host's, whose arena's stage took the one page its words
/// back, whose second count is lower and whose release ran to its end it
/// is true; where this host has no free hugepage of 2 MiB, so that no
/// arena's stage can have taken one, the same record reads a start that
/// did not meet its rule. A first count that differs from the host's makes it false with
/// its reason, and the record that lost its last line feed alone is no
/// record. A host that shows no readable count answers every record
/// with `check:count`, and a state directory that is absent or that
/// another user can write answers `check:state`.
#[test]
fn check_prints_one_result_line_and_exits_zero() {
    let root = scratch("check");
    // The state directory stands inside the case's private root, which keeps its mode: where the case lets another user write the state directory, no other user can reach it.
    let dir = root.join("state");
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    let end = dir.join("end");
    let check_of = |state: &Path| {
        let output = client(&["check".as_ref(), "--state".as_ref(), state.as_os_str()]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        String::from_utf8(output.stdout).unwrap()
    };
    let check = || check_of(&dir);
    let state = result(false, "\"check:state\"");
    assert_eq!(check_of(&root.join("absent")), state);
    mode(&dir, 0o707);
    assert_eq!(check(), state, "a directory another user can write");
    mode(&dir, 0o700);
    let Some(host) = host_count() else {
        assert_eq!(check(), result(false, "\"check:count\""));
        let _ = fs::remove_dir_all(&root);
        return;
    };
    assert_eq!(check(), result(false, "\"check:record\""));
    // Another holder has the state directory's lock, as a start has until its process exits: the step takes no record and no count for that start's.
    alone(|| {
        let _running = kestrike::bind::OwnerLock::acquire(&dir).unwrap();
        assert_eq!(check(), result(false, "\"check:running\""));
    });
    assert_eq!(check(), result(false, "\"check:record\""));
    // A page size of 1 kB, which no host has, ahead of the host's own.
    let other = format!("1kB:1,{host}");
    let other = other.trim_end_matches(',');
    let served = ("serve", A);
    end_record(&end, served, [other, other, other], "none", false);
    assert_eq!(check(), result(false, "\"check:unequal\""));
    // The child reads the host's count itself, and another process of the
    // host can take or return a hugepage between this read and the child's:
    // the child then answers, rightly, that the counts differ.
    let (second, expected) = match lowered(&host) {
        Some(second) => (second, result(true, "null")),
        None => (host.clone(), result(false, "\"check:start\"")),
    };
    let met = second != host;
    end_record(&end, served, [&host, &second, &host], "none", met);
    let line = check();
    let moved = result(false, "\"check:unequal\"");
    assert!(line == expected || line == moved, "{line}");
    // The same record without its last line feed is no record, whatever the host's count reads.
    let cut = fs::read_to_string(&end).unwrap();
    written(&end, cut.strip_suffix('\n').unwrap());
    let unended = check();
    assert_eq!(unended, result(false, "\"check:record\""), "cut: {cut:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_names_the_start_it_judges_on_the_error_stream() {
    let root = scratch("check-cause");
    let dir = root.join("state");
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    let (ready, end) = (dir.join("ready"), dir.join("end"));
    let check_of = |state: &Path| {
        let output = client(&["check".as_ref(), "--state".as_ref(), state.as_os_str()]);
        let said = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{said}");
        (String::from_utf8(output.stdout).unwrap(), said)
    };
    let none = "no end record and no ready record stand";
    let Some(host) = host_count() else {
        let (line, said) = check_of(&dir);
        assert_eq!(line, result(false, "\"check:count\""));
        let unread = "the host's free hugepages under /sys/kernel/mm/hugepages could not be read";
        assert_eq!(
            said,
            format!("kestrike-client: check:count: {unread}; {none}\n")
        );
        let _ = fs::remove_dir_all(&root);
        return;
    };
    let (line, said) = check_of(&dir);
    assert_eq!(line, result(false, "\"check:record\""));
    assert_eq!(said, format!("kestrike-client: check:record: {none}\n"));
    alone(|| {
        let _running = kestrike::bind::OwnerLock::acquire(&dir).unwrap();
        let (line, said) = check_of(&dir);
        assert_eq!(line, result(false, "\"check:running\""));
        let holder = "kestrike-client: check:running: --state: another holder has the lock, and this step cannot tell which: it can be a start that names this directory and has not exited, another check, a kestrike-bind bind or release where kestrike-bind wrote this directory, or another program that locks it; no record was read\n";
        assert_eq!(said, holder);
    });
    let came_up = "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nfirst=2048kB:10\nsecond=2048kB:6\nstart_us=1500\nus.Arena=700\nus.Burst=40\n";
    written(&ready, came_up);
    let (line, said) = check_of(&dir);
    assert_eq!(line, result(false, "\"check:record\""));
    let killed = "kestrike-client: check:record: no end record stands, and the ready record names run=0f8fad5b-d9cb-469f-a165-70867728950a\n";
    assert_eq!(said, killed);
    let other = format!("1kB:1,{host}");
    let other = other.trim_end_matches(',');
    end_record(&end, ("serve", A), [other, other, other], "none", false);
    let (line, said) = check_of(&dir);
    assert_eq!(line, result(false, "\"check:unequal\""));
    let judged = "kestrike-client: check:unequal: the end record names run=0f8fad5b-d9cb-469f-a165-70867728950a word=serve ok=false (";
    let counts = format!(", and the record holds first={other}\n");
    assert!(
        said.starts_with(judged) && said.ends_with(&counts),
        "{said}"
    );
    assert!(said.contains("): the host's count reads "), "{said}");
    // If the host's free hugepage count changes between `host_count()` and the child's read, `check` reports `check:unequal`.
    let moved = result(false, "\"check:unequal\"");
    let second = lowered(&host).unwrap_or_else(|| host.clone());
    end_record(
        &end,
        ("serve", B),
        [&host, &second, &host],
        "PortStop",
        false,
    );
    let (line, said) = check_of(&dir);
    let release = "kestrike-client: check:release: the end record names run=0f8fad5b-d9cb-469f-a165-70867728950b word=serve ok=false (the release held): the release held at PortStop\n";
    match line == result(false, "\"check:release\"") {
        true => assert_eq!(said, release),
        false => assert_eq!(line, moved, "{said}"),
    }
    // A start refused before it takes its locks preserves the end record, so `check` names `run=0f8fad5b-d9cb-469f-a165-70867728950c` on stderr.
    let met = second != host;
    end_record(&end, ("serve", C), [&host, &second, &host], "none", met);
    let stood = files(&dir);
    let unbound = root.join("unbound/mappings");
    let refused = client(&start("serve", &dir, &unbound));
    let unsaid = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{unsaid}");
    assert!(
        refused.stdout.is_empty() && !unsaid.contains("run="),
        "{unsaid}"
    );
    assert_eq!(files(&dir), stood, "the refused start left the records");
    let (line, said) = check_of(&dir);
    let earlier = match met {
        true => format!(
            "kestrike-client: check: ok: the end record names run=0f8fad5b-d9cb-469f-a165-70867728950c word=serve ok=true: the host's count, {host}, equals its first count\n"
        ),
        false => format!(
            "kestrike-client: check:start: the end record names run=0f8fad5b-d9cb-469f-a165-70867728950c word=serve ok=false (a count is unread): a count is unread, with the host's count, {host}, as its third count\n"
        ),
    };
    let expected = match met {
        true => result(true, "null"),
        false => result(false, "\"check:start\""),
    };
    match line == expected {
        true => assert_eq!(said, earlier),
        false => assert_eq!(line, moved, "{said}"),
    }
    assert!(
        said.contains(
            ": the end record names run=0f8fad5b-d9cb-469f-a165-70867728950c word=serve "
        ),
        "{said}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_line_on_the_error_stream_goes_out_in_one_write() {
    let root = scratch("one-write");
    let absent = root.join("absent");
    let (ours, theirs) = std::os::unix::net::UnixDatagram::pair().unwrap();
    let mut check = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    check
        .env_clear()
        .args(["check".as_ref(), "--state".as_ref(), absent.as_os_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::os::fd::OwnedFd::from(theirs));
    let output = ran(&mut check);
    drop(check);
    assert_eq!(output.status.code(), Some(0));
    ours.set_nonblocking(true).unwrap();
    let mut taken = [0_u8; 4096];
    let first = ours.recv(&mut taken).unwrap();
    let line = format!(
        "kestrike-client: check:state: --state: {absent:?} names no entry; no record was read\n"
    );
    assert_eq!(String::from_utf8_lossy(&taken[..first]), line);
    let second = ours.recv(&mut taken);
    let more = second.as_ref().is_ok_and(|bytes| *bytes > 0);
    assert!(!more, "a second write: {second:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_refused_state_directory_names_the_check_its_path_failed() {
    let root = scratch("state-slips");
    let [shared, bound, locked] = ["shared", "bound", "locked"].map(|name| root.join(name));
    for made in [&shared, &bound, &locked] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    mode(&shared, 0o707);
    let (absent, looped) = (root.join("absent"), root.join("looped"));
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let linked = Path::new("/proc/self/cwd");
    let mut slips = vec![
        (absent.clone(), format!("{absent:?} names no entry")),
        (
            shared.clone(),
            format!(
                "{shared:?} is to be writable by root and this user alone: its mode reads 0707"
            ),
        ),
        (
            looped.clone(),
            format!(
                "{looped:?} could not be resolved: its canonical form, the current directory or a link's target is unreadable, or the path passes more links than the kernel follows: {}",
                std::io::Error::from_raw_os_error(libc::ELOOP)
            ),
        ),
        (
            linked.to_owned(),
            format!(
                "{linked:?} is an entry of a proc file system, which names another directory to another process"
            ),
        ),
    ];
    let sysfs = Path::new("/sys/kernel");
    if sysfs.is_dir() {
        let local = "is to stand on a local file system type: its file system's type reads";
        slips.push((sysfs.to_owned(), format!("{sysfs:?} {local} 0x62656572")));
    }
    for (state, slip) in &slips {
        let checked = client(&["check".as_ref(), "--state".as_ref(), state.as_os_str()]);
        let said = String::from_utf8_lossy(&checked.stderr);
        assert_eq!(checked.status.code(), Some(0), "{said}");
        let line = String::from_utf8_lossy(&checked.stdout);
        assert_eq!(line, result(false, "\"check:state\""), "{said}");
        let unread = format!("kestrike-client: check:state: --state: {slip}; no record was read\n");
        assert_eq!(said, unread);
        let stop: [&OsStr; 5] = [
            "stop".as_ref(),
            "--state".as_ref(),
            state.as_os_str(),
            "--".as_ref(),
            "true".as_ref(),
        ];
        let stopped = client(&stop);
        let said = String::from_utf8_lossy(&stopped.stderr);
        assert_eq!(stopped.status.code(), Some(1), "{said}");
        assert_eq!(said, format!("kestrike-client: --state: {slip}\n"));
    }
    let mappings = bound.join("mappings");
    for (state, slip) in &slips[..3] {
        refused("serve", state, &mappings, &format!("--state: {slip}\n"));
    }
    fs::create_dir(locked.join("bind.lock")).unwrap();
    let checked = client(&["check".as_ref(), "--state".as_ref(), locked.as_os_str()]);
    let said = String::from_utf8_lossy(&checked.stderr);
    assert_eq!(checked.stdout, result(false, "\"check:state\"").as_bytes());
    let lock = "kestrike-client: check:state: --state: taking the lock `bind.lock`: ";
    assert!(said.starts_with(lock), "{said}");
    let lock = "kestrike-client: the state directory: taking the lock `bind.lock`: ";
    refused("serve", &locked, &mappings, lock);
    mode(&shared, 0o700);
    let _ = fs::remove_dir_all(&root);
}

/// A `bind.lock` entry that is a second name of the state directory's `end` record, left at mode 0666, is no
/// lock file: `check` answers `check:state`, with the refusal on the error stream, and the record keeps its
/// mode and both its names, so the step sets no record another user could have written to a mode it then
/// admits. The control, the same record with no second name, is refused as a record: `check:record`, or
/// `check:count` on a host that shows no readable count.
#[test]
fn check_refuses_a_lock_file_that_is_a_second_name_of_the_end_record_and_leaves_its_mode() {
    let root = scratch("second-name");
    let dir = root.join("state");
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    let (end, lock) = (dir.join("end"), dir.join("bind.lock"));
    let counts = ["2048kB:10", "2048kB:6", "2048kB:10"];
    end_record(&end, ("serve", A), counts, "none", true);
    mode(&end, 0o666);
    let check = || {
        let output = client(&["check".as_ref(), "--state".as_ref(), dir.as_os_str()]);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let found = fs::metadata(&end).unwrap();
        let stood = (found.mode() & 0o7777, found.nlink());
        (String::from_utf8(output.stdout).unwrap(), stderr, stood)
    };
    let control = check();
    fs::remove_file(&lock).unwrap();
    fs::hard_link(&end, &lock).unwrap();
    let linked = check();
    let _ = fs::remove_dir_all(&root);
    let unread = match host_count() {
        Some(_) => "\"check:record\"",
        None => "\"check:count\"",
    };
    let (line, _, stood) = control;
    assert_eq!(line, result(false, unread), "the control");
    assert_eq!(stood, (0o666, 1), "the control: the record stands");
    let (line, said, stood) = linked;
    assert_eq!(line, result(false, "\"check:state\""), "{said}");
    assert!(said.contains("has 2 names"), "{said}");
    assert_eq!(stood, (0o666, 2), "the record's mode as it stood");
}

/// `stop` runs the words behind `--` whatever the records read, so a unit
/// that is still coming up, with no ready record yet, gets its stop. It
/// exits 0 only where the words ended at 0, a whole ready record stood
/// ahead of them and no end record did, and the end record they left reads
/// a served start whose release ran to its end, whose third count equals
/// the first and whose second is lower, of the run that ready record
/// named. No ready record ahead of the words, or one the program cannot
/// have written, a ready record cut behind its run, one cut inside the
/// digits of its `start_us` or behind them, one cut at the end of a pair
/// ahead of the last stage's time, one without its last line
/// feed and another record in
/// its place among them, an end record
/// that stands ahead of the words, another run's end record, words that
/// end otherwise or cannot run, no end record behind them, an end record
/// without its last line feed, one whose backing passes the largest
/// extent an arena's configuration is admitted with, a failed
/// start's record, a start that reported no ready, a held release, counts
/// that did not return, an end entry the step cannot look up and a state
/// directory another user can write each end it at 1.
#[test]
fn stop_runs_its_words_and_reads_the_end_record_they_left() {
    let root = scratch("stop");
    // The state directory stands inside the case's private root, which keeps its mode and holds the record the words copy: where the case lets another user write the state directory, no other user can reach it.
    let dir = root.join("state");
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    let (ready, end, planted) = (dir.join("ready"), dir.join("end"), root.join("planted"));
    let stop = |words: &[&OsStr]| {
        let head = [
            "stop".as_ref(),
            "--state".as_ref(),
            dir.as_os_str(),
            "--".as_ref(),
        ];
        let line: Vec<&OsStr> = head.into_iter().chain(words.iter().copied()).collect();
        let output = client(&line);
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), stderr)
    };
    // The words a unit's stop stands for here: they leave the planted end record.
    let ended: [&OsStr; 3] = ["cp".as_ref(), planted.as_os_str(), end.as_os_str()];
    let (ten, six, nine) = (
        "2048kB:10,1048576kB:0",
        "2048kB:6,1048576kB:0",
        "2048kB:9,1048576kB:0",
    );
    let good = [ten, six, ten];
    let plant = |run: &str| end_record(&planted, ("serve", run), good, "none", true);
    // A ready record as a `serve` publishes it: its word, its run, both counts, its start's time and the stages' times, the last stage's last.
    let whole = |run: &str| ready_text(run, ten, six);
    let is_ready = |run: &str| written(&ready, &whole(run));
    let ready_with = |first: &str, second: &str| written(&ready, &ready_text(A, first, second));
    plant(A);
    // No ready record: the unit is still coming up and its stop reaches it, and the end record the words leave is bound to no start.
    let unbound = |what: &str| {
        let (status, said) = stop(&ended);
        assert_eq!(status, Some(1), "{what}");
        assert!(
            said.contains("no whole ready record stood ahead"),
            "{what}: {said}"
        );
        assert!(end.exists(), "{what}: the words ran");
        fs::remove_file(&end).unwrap();
    };
    unbound("no ready record");
    // A ready record the program cannot have written names no run either: each row changes the whole record in one place, or stands in its place.
    let other = |from: &str, to: &str| {
        let changed = whole(A).replacen(from, to, 1);
        assert_ne!(changed, whole(A), "{from}");
        changed
    };
    for unmade in [
        other("format=1", "format=2"),
        whole(A) + "run=0f8fad5b-d9cb-469f-a165-70867728950a\n",
        other("run=0f8fad5b-d9cb-469f-a165-70867728950a\n", ""),
        other("run=0f8fad5b-d9cb-469f-a165-70867728950a\n", "run=\n"),
        other("run=0f8fad5b-d9cb-469f-a165-70867728950a\n", "run=a\n"),
        other(
            "run=0f8fad5b-d9cb-469f-a165-70867728950a",
            "run=0F8FAD5B-D9CB-469F-A165-70867728950A",
        ),
        // Cut behind its run.
        "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\n".to_owned(),
        // Cut inside the digits of `start_us`, and behind them: each ends without the writer's line feed.
        format!(
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nfirst={ten}\nsecond={six}\nstart_us=15"
        ),
        format!(
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nfirst={ten}\nsecond={six}\nstart_us=1500"
        ),
        // The whole record without its last line feed.
        whole(A).strip_suffix('\n').unwrap().to_owned(),
        // Cut at the end of a pair ahead of its last: behind `start_us` with its line feed, and behind a stage's time ahead of the last stage's.
        format!(
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nfirst={ten}\nsecond={six}\nstart_us=1500\n"
        ),
        other("us.Burst=40\n", ""),
        other("word=serve", "word=start-fail"),
        other(&format!("first={ten}\n"), ""),
        other(&format!("second={six}\n"), "second=some\n"),
        other("start_us=1500\n", ""),
        other("start_us=1500", "start_us=01500"),
        // Another record that holds a run: the end record of that start.
        fs::read_to_string(&planted).unwrap(),
    ] {
        written(&ready, &unmade);
        unbound(&unmade);
    }
    is_ready(A);
    mode(&ready, 0o602);
    unbound("a ready record another user can write");
    mode(&ready, 0o600);
    assert_eq!(stop(&ended).0, Some(0));
    // An end record stands: the words run all the same, and the step ends at 1.
    plant(B);
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "an end record stood ahead of the words");
    assert!(said.contains("an end record stood ahead"), "{said}");
    let left = fs::read(&end).unwrap();
    assert_eq!(left, fs::read(&planted).unwrap(), "the words ran");
    fs::remove_file(&end).unwrap();
    // The ready record names run `a`; the words leave the end record of run `b`.
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "another start's end record");
    let other = "the end record is another start's than the one that was up: it names run=0f8fad5b-d9cb-469f-a165-70867728950b, and the ready record named run=0f8fad5b-d9cb-469f-a165-70867728950a";
    assert!(said.contains(other), "{said}");
    fs::remove_file(&end).unwrap();
    plant(A);
    // Words that leave the same end record and end at 1.
    let failing = "cp \"$1\" \"$2\"; exit 1";
    let failed: [&OsStr; 5] = [
        "sh".as_ref(),
        "-c".as_ref(),
        failing.as_ref(),
        "sh".as_ref(),
        planted.as_os_str(),
    ];
    let failed: Vec<&OsStr> = failed.into_iter().chain([end.as_os_str()]).collect();
    assert_eq!(stop(&failed).0, Some(1), "the words ended at 1");
    assert!(end.exists(), "the failing words left the record");
    fs::remove_file(&end).unwrap();
    let absent = root.join("no-such-program");
    let cannot = stop(&[absent.as_os_str()]).0;
    assert_eq!(cannot, Some(1), "the words cannot run");
    let (nothing, said) = stop(&["true".as_ref()]);
    assert_eq!(nothing, Some(1), "no end record behind the words");
    let none = "the state directory holds no whole end record: none stands";
    assert!(said.contains(none), "{said}");
    let freed = "the end record reads no stop that freed: ";
    let zero = "2048kB:0,1048576kB:0";
    let level = "the first less the environment's share";
    for (word, counts, held, ok, fact) in [
        (
            "start-fail",
            good,
            "none",
            true,
            format!(
                "{freed}it is the record of a start-fail: END format=1 word=start-fail run=0f8fad5b-d9cb-469f-a165-70867728950a "
            ),
        ),
        (
            "serve",
            good,
            "PortStop",
            false,
            format!(
                "kestrike-client: {freed}the release held: END format=1 word=serve run=0f8fad5b-d9cb-469f-a165-70867728950a ready=true failed=none held=PortStop page=2048kB backing=1 first={ten} arena={nine} environment={nine} share={zero} second={six} view=unasked third={ten} stayed={zero} ok=false\n"
            ),
        ),
        (
            "serve",
            [ten, six, nine],
            "none",
            false,
            format!("{freed}the third count is lower than {level}: END format=1 "),
        ),
        (
            "serve",
            [ten, ten, ten],
            "none",
            false,
            format!("{freed}the second count is not lower than {level}: END format=1 "),
        ),
        (
            "serve",
            ["unread", six, ten],
            "none",
            false,
            format!("{freed}a count is unread: END format=1 "),
        ),
        (
            "serve",
            [ten, "unasked", ten],
            "none",
            false,
            format!(
                "the ready and end records of run={A} disagree on their counts: the end record holds first={ten} second=unasked, and the ready record held first={ten} second={six}\n"
            ),
        ),
        // A verdict the record's own counts do not give.
        (
            "serve",
            [ten, six, nine],
            "none",
            true,
            format!(
                "no whole end record: the end record holds ok=true, where its other pairs give: the third count is lower than {level}"
            ),
        ),
    ] {
        let second = if counts[1] == "unasked" {
            six
        } else {
            counts[1]
        };
        ready_with(counts[0], second);
        end_record(&planted, (word, A), counts, held, ok);
        let (status, said) = stop(&ended);
        assert_eq!(status, Some(1), "{word} {counts:?} {held}");
        assert!(said.contains(&fact), "{word} {counts:?} {held}: {said}");
        assert!(!said.contains("End {"), "{word} {counts:?} {held}: {said}");
        fs::remove_file(&end).unwrap();
    }
    // The held record with a reading between its second and its third count: the line holds the pair as the record holds it.
    end_record(&planted, ("serve", A), good, "PortStop", false);
    let unread = fs::read_to_string(&planted).unwrap();
    let second = format!("second={six}\n");
    let read = unread.replacen(&second, &format!("{second}view={nine}\n"), 1);
    assert_ne!(read, unread, "the record holds its second count");
    fs::write(&planted, read).unwrap();
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "a held record with a reading");
    let pair = format!(" second={six} view={nine} third={ten} ");
    assert!(said.contains(&pair), "{said}");
    fs::remove_file(&end).unwrap();
    let sizes: String = (3..153).map(|size| format!("{size}kB:0,")).collect();
    let many = [ten, six, ten].map(|count| format!("{sizes}{count}"));
    let many = [many[0].as_str(), many[1].as_str(), many[2].as_str()];
    ready_with(many[0], many[1]);
    end_record(&planted, ("serve", A), many, "PortStop", false);
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "a record of 152 page sizes");
    let uncut = format!("{freed}the release held: END format=1 word=serve run={A} ");
    let cut = said.strip_prefix("kestrike-client: ");
    let cut = cut.and_then(|line| line.strip_suffix("...\n"));
    assert!(
        cut.is_some_and(|line| line.len() == 1024 && line.starts_with(&uncut)),
        "{said}"
    );
    fs::remove_file(&end).unwrap();
    is_ready(A);
    plant(A);
    let unready = fs::read_to_string(&planted)
        .unwrap()
        .replace("ready=true", "ready=false")
        .replace("ok=true", "ok=false");
    fs::write(&planted, unready).unwrap();
    let unreported = stop(&ended).0;
    assert_eq!(unreported, Some(1), "a start that reported no ready");
    fs::remove_file(&end).unwrap();
    plant(A);
    // The end record without its last line feed, and with nothing else lost, is no record the writer ended. The control: the same record whole.
    assert_eq!(stop(&ended).0, Some(0), "the control: the whole end record");
    fs::remove_file(&end).unwrap();
    let cut = fs::read_to_string(&planted).unwrap();
    fs::write(&planted, cut.strip_suffix('\n').unwrap()).unwrap();
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "an end record without its last line feed");
    let cut_short = "no whole end record: the end record does not end with a line feed: it is cut inside its last pair";
    assert!(said.contains(cut_short), "{said}");
    fs::remove_file(&end).unwrap();
    plant(A);
    // A backing no arena's configuration holds: 2 to the 33rd pages of 1 GiB are 2 to the 63rd bytes, one byte past the largest extent the arena's validator takes. Each record's counts give its backing, so its verdict agrees with its facts. The control backs the arena with one page fewer.
    let backed = |pages: u64| {
        let first = format!("2048kB:10,1048576kB:{}", pages + 1);
        let held = "2048kB:10,1048576kB:1";
        let none = "2048kB:0,1048576kB:0";
        format!(
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\nready=true\nfailed=none\nheld=none\npage=1048576kB\nbacking={pages}\nfirst={first}\narena={held}\nenvironment={held}\nshare={none}\nsecond={held}\nthird={first}\nstayed={none}\nok=true\n"
        )
    };
    let largest = (1_u64 << 33) - 1;
    ready_with(
        &format!("2048kB:10,1048576kB:{}", largest + 1),
        "2048kB:10,1048576kB:1",
    );
    written(&planted, &backed(largest));
    let fits = stop(&ended);
    assert_eq!(fits.0, Some(0), "the control: 2^33 - 1 pages: {}", fits.1);
    fs::remove_file(&end).unwrap();
    written(&planted, &backed(largest + 1));
    let (status, said) = stop(&ended);
    assert_eq!(status, Some(1), "a backing of 2 to the 63rd bytes");
    assert!(said.contains("no whole end record"), "{said}");
    fs::remove_file(&end).unwrap();
    is_ready(A);
    plant(A);
    // A pair behind the verdict, which the writer puts last: no record the program wrote.
    let behind = fs::read_to_string(&planted).unwrap() + "us.Arena=5\n";
    fs::write(&planted, behind).unwrap();
    assert_eq!(stop(&ended).0, Some(1), "a pair behind the verdict");
    fs::remove_file(&end).unwrap();
    plant(A);
    // A state directory another user can write: the words run, ahead of the step's own line on the error stream, and nothing in the directory is trusted.
    mode(&dir, 0o707);
    let marked = "cp \"$1\" \"$2\"; echo the words ran >&2";
    let marked: [&OsStr; 6] = [
        "sh".as_ref(),
        "-c".as_ref(),
        marked.as_ref(),
        "sh".as_ref(),
        planted.as_os_str(),
        end.as_os_str(),
    ];
    let (status, said) = stop(&marked);
    assert_eq!(status, Some(1), "a directory another user can write");
    let (ran, refused) = (said.find("the words ran"), said.find("--state: "));
    assert!(ran.is_some() && refused.is_some(), "{said}");
    assert!(
        ran < refused,
        "the words ran ahead of the step's line: {said}"
    );
    assert!(end.exists(), "the words ran");
    fs::remove_file(&end).unwrap();
    // An end entry the step cannot look up is not an absent one. Root looks up through any mode.
    if user() != 0 {
        mode(&dir, 0o600);
        let (status, said) = stop(&["true".as_ref()]);
        mode(&dir, 0o700);
        assert_eq!(status, Some(1), "an end entry that cannot be looked up");
        assert!(said.contains("could not be looked up"), "{said}");
    }
    mode(&dir, 0o700);
    let _ = fs::remove_dir_all(&root);
}

/// The outcome of one start that cannot run: status 1, nothing on standard
/// output, and `reason` on the error stream.
fn refused(step: &str, state: &Path, mappings: &Path, reason: &str) -> String {
    let output = client(&start(step, state, mappings));
    let stderr = said(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
    assert!(stderr.contains(reason), "{step}: {stderr}");
    assert!(output.stdout.is_empty(), "{step}");
    stderr
}

#[test]
fn a_start_whose_principal_is_not_its_key_file_s_names_both_principals_on_its_line() {
    let dir = scratch("other-principal");
    let [bound, state] = ["bound", "state"].map(|name| dir.join(name));
    for made in [&bound, &state] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let mappings = bound.join("mappings");
    for step in ["serve", "start-fail"] {
        let mut words = start(step, &state, &mappings);
        let principal = words.iter().position(|word| *word == "--principal");
        words[principal.expect("a start names its principal") + 1] = "3090".as_ref();
        let output = client(&words);
        let line = "kestrike-client: --key-file: Ring(Unknown { principal: 3089 }): the file holds a line of principal 3089, and --principal names 3090\n";
        assert_eq!(said(&output.stderr), line, "{step}");
        assert_eq!(output.status.code(), Some(1), "{step}");
        assert!(output.stdout.is_empty(), "{step}");
        assert!(entries(&state).is_empty(), "{step}: no lock was taken");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A start whose state directory holds a whole end record of a held
/// release ends at 1 on that record, for `serve` and for `start-fail`
/// alike, with the one line that names the record's run and the stage and
/// nothing on standard output, and leaves the `end` and the `ready` record
/// byte for byte. A `check` behind the two starts still judges that
/// record: it answers `check:release` where the host's count is the
/// record's first. The mappings' directory holds no `mappings` file, so a
/// start that removes the records unread ends on its mappings, as the case
/// below has it, and leaves the lock's entry alone.
#[test]
fn a_start_over_a_held_end_record_ends_at_one_and_leaves_the_records() {
    let dir = scratch("held-start");
    let [bound, state] = ["bound", "state"].map(|name| dir.join(name));
    for made in [&bound, &state] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    // The record's first count is the host's where the host shows one, so the `check` behind the starts reaches the release.
    let host = host_count();
    let first = host.clone().unwrap_or_else(|| "2048kB:10".to_owned());
    let second = lowered(&first).unwrap_or_else(|| first.clone());
    let counts = [&first[..], &second, &first];
    end_record(&state.join("end"), ("serve", A), counts, "PortStop", false);
    let came_up = format!(
        "format=1\nword=serve\nrun={A}\nfirst=2048kB:10\nsecond=2048kB:6\nstart_us=1500\nus.Arena=700\nus.Burst=40\n"
    );
    written(&state.join("ready"), &came_up);
    // Each record by its name with its text, so a failure names the record that went or changed.
    let records = || -> Vec<(String, String)> {
        let kept = files(&state)
            .into_iter()
            .filter(|(name, _)| name != "bind.lock");
        kept.map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
            .collect()
    };
    let stood = records();
    let held = format!(
        "kestrike-client: the state directory: its end record names run={A}, whose release held at PortStop: that stop is unresolved, and a start begins here only once that record is gone\n"
    );
    for step in ["serve", "start-fail"] {
        let said = refused(step, &state, &bound.join("mappings"), &held);
        assert_eq!(said, held, "{step}");
        assert_eq!(records(), stood, "{step}: both records stand");
    }
    let checked = client(&["check".as_ref(), "--state".as_ref(), state.as_os_str()]);
    let line = String::from_utf8(checked.stdout).unwrap();
    let said = String::from_utf8(checked.stderr).unwrap();
    assert_eq!(checked.status.code(), Some(0), "{said}");
    let judged = format!("the end record names run={A} word=serve ok=false (the release held)");
    match host {
        None => {
            assert_eq!(line, result(false, "\"check:count\""), "{said}");
            assert!(said.ends_with(&format!("; {judged}\n")), "{said}");
        }
        Some(_) if line == result(false, "\"check:release\"") => {
            let release =
                format!("kestrike-client: check:release: {judged}: the release held at PortStop\n");
            assert_eq!(said, release);
        }
        // Another process of the host took or returned a hugepage between this case's read of the count and the child's: the child then answers, rightly, that the counts differ, of the same record.
        Some(_) => {
            assert_eq!(line, result(false, "\"check:unequal\""), "{said}");
            let unequal = format!("kestrike-client: check:unequal: {judged}: ");
            assert!(said.starts_with(&unequal), "{said}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A start that cannot run ends at 1 ahead of any stage and prints nothing
/// on standard output, for `serve` and for `start-fail` alike. One whose
/// mappings' directory holds no `mappings` file removes, under the two
/// locks it took, the records an earlier start left, and publishes none;
/// its state directory then holds the lock's entry alone. A line of two
/// owners, a second `--peer` with its `--endpoint`, is a start's line as a
/// line of one is, and ends there on the same line. One refused
/// ahead of its locks, or by a lock another holder has, leaves the records
/// byte for byte: an absent state directory or mappings' directory, either
/// directory where another user can write it, the mappings' lock in
/// another holder's hands. The state directory's lock in another holder's
/// hands is waited for; the cases behind this one hold the wait, and the
/// library's cases the refusal behind its bound. One whose end record
/// cannot be removed leaves the ready record too, so no end record ever
/// stands alone behind a removal cut short.
#[test]
fn a_start_that_cannot_run_ends_at_one_ahead_of_any_stage() {
    let dir = scratch("unbound");
    let [bound, other, state] = ["bound", "other", "state"].map(|name| dir.join(name));
    for made in [&bound, &other, &state] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let counts = ["2048kB:10", "2048kB:6", "2048kB:10"];
    let plant = || {
        end_record(&state.join("end"), ("serve", A), counts, "none", true);
        fs::write(
            state.join("ready"),
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\n",
        )
        .unwrap();
        files(&state)
    };
    for step in ["serve", "start-fail"] {
        // The locks are taken and the records removed; the mappings then cannot be read.
        let record = bound.join("mappings");
        let absent_file = format!(
            "kestrike-client: the mappings: {record:?}: the file cannot be read: {}\n",
            std::io::Error::from_raw_os_error(libc::ENOENT)
        );
        for planted in [true, false] {
            if planted {
                plant();
            }
            let said = refused(step, &state, &record, &absent_file);
            assert_eq!(said, absent_file, "{step}");
            assert_eq!(entries(&state), ["bind.lock"], "{step}");
        }
        // Two owners: the words' reader takes the line, so the start ends where one owner's does.
        let mut two = start(step, &state, &record);
        two.extend(["--peer", "10.0.2.8:9000", "--endpoint", "14745602"].map(OsStr::new));
        let output = client(&two);
        let stderr = said(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
        assert_eq!(stderr, absent_file, "{step}: two owners");
        assert!(output.stdout.is_empty(), "{step}: two owners");
        // The state directory is the mappings' own: one lock, which the start does not refuse itself.
        let said = refused(step, &bound, &record, &absent_file);
        assert_eq!(said, absent_file, "{step}");
        assert_eq!(entries(&bound), ["bind.lock"], "{step}");
        // A mappings file another user can write is refused by its mode, ahead of its read; the same file with that bit clear is read, and here refused as no record.
        written(&record, "no record\n");
        mode(&record, 0o606);
        let rule = format!(
            "kestrike-client: the mappings file {record:?} is to be a regular file that root or this user owns and no other user can write: it is user {}'s, with mode 0606\n",
            user()
        );
        refused(step, &state, &record, &rule);
        mode(&record, 0o644);
        let unversioned = format!(
            "kestrike-client: the mappings: {record:?}: the file holds no line of a format this build reads\n"
        );
        refused(step, &state, &record, &unversioned);
        written(&record, "format=3\nan earlier build's record\n");
        let other_build = format!(
            "kestrike-client: the mappings: {record:?}: the file holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; step 9 of RB-wave states the crossing, in which the build that wrote the record releases it\n"
        );
        refused(step, &state, &record, &other_build);
        let unformed = format!(
            "kestrike-client: the mappings: {record:?}: the file is no regular file, is longer than a mappings file may be, was read short of its first length, or holds bytes that are no UTF-8\n"
        );
        fs::write(&record, [b'f', 0xff, b'\n']).unwrap();
        refused(step, &state, &record, &unformed);
        fs::remove_file(&record).unwrap();
        fs::create_dir(&record).unwrap();
        refused(step, &state, &record, &unformed);
        fs::remove_dir(&record).unwrap();
        let stood = plant();
        let left = |what: &str| assert_eq!(files(&state), stood, "{step}: {what}");
        let absent = dir.join("absent/mappings");
        let unbound = format!(
            "kestrike-client: the mappings' directory: {:?} names no entry\n",
            dir.join("absent")
        );
        let said = refused(step, &state, &absent, &unbound);
        assert_eq!(said, unbound, "{step}");
        left("an absent mappings' directory");
        let no_state = dir.join("no-state");
        let mappings = bound.join("mappings");
        let absent_state = format!("--state: {no_state:?} names no entry\n");
        refused(step, &no_state, &mappings, &absent_state);
        assert!(!no_state.exists(), "{step}");
        let file = dir.join("file");
        written(&file, "no directory\n");
        refused(step, &file, &mappings, "--state names no directory");
        fs::remove_file(&file).unwrap();
        // Either directory where another user can write it.
        mode(&other, 0o770);
        let shared = other.join("mappings");
        refused(step, &state, &shared, "the mappings' directory: ");
        assert_eq!(
            entries(&other),
            Vec::<String>::new(),
            "{step}: no lock taken"
        );
        left("a mappings' directory another user can write");
        mode(&other, 0o700);
        mode(&state, 0o707);
        refused(step, &state, &mappings, "--state: ");
        mode(&state, 0o700);
        left("a state directory another user can write");
        // Another holder, here this process, has the lock of the mappings' directory.
        alone(|| {
            let _held = kestrike::bind::OwnerLock::acquire(&bound).unwrap();
            let reason = "the lock of the mappings' directory";
            refused(step, &state, &mappings, reason);
            left("the mappings' lock held");
        });
        // The end record's entry cannot be removed: the ready record stays.
        fs::remove_file(state.join("end")).unwrap();
        fs::create_dir(state.join("end")).unwrap();
        refused(step, &state, &mappings, "the end record: ");
        assert!(
            state.join("ready").is_file(),
            "{step}: the ready record stays"
        );
        fs::remove_dir(state.join("end")).unwrap();
        fs::remove_file(state.join("ready")).unwrap();
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Writes at `path` the mappings of an instance no host is, with one
/// dataplane ENI: a start reads them whole, finds an inventory that is not
/// this host's and ends ahead of every stage, with its end record.
fn foreign_mappings(path: &Path) {
    use kestrike::bind::{Eni, EniBinding, Mappings, NetState, WcManifest};
    let eni = Eni {
        id: "eni-0123".into(),
        mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
        ipv4: [10, 0, 1, 5].into(),
        subnet: "subnet-0123".into(),
        cidr: ([10, 0, 1, 0].into(), 24),
        device_number: 1,
        network_card: 0,
        netdev: "ens6".into(),
        bdf: "0000:00:06.0".into(),
    };
    let net = NetState {
        mtu: std::num::NonZeroU32::new(9001).unwrap(),
        up: true,
        addresses: vec!["10.0.1.5/24".into()],
        routes: Vec::new(),
    };
    let mappings = Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: "boot".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".into(),
            patch: "wc-1".into(),
            modules: Vec::new(),
        },
        nvme: None,
        eni: Some(EniBinding {
            eni,
            original_driver: "ena".into(),
            original_override: None,
            net,
            next_hops: vec![([10, 0, 2, 7].into(), [0x0a, 0, 0, 0, 1, 1])],
        }),
        marks: kestrike::bind::Marks::default(),
    };
    mappings.write(path).unwrap();
}

#[test]
fn a_start_over_a_record_of_format_5_ends_as_over_the_same_record_of_format_4_and_refuses_one_with_no_mark()
 {
    let root = scratch("format-5");
    let [state, bound] = ["state", "bound"].map(|name| root.join(name));
    for made in [&state, &bound] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let mappings = bound.join("mappings");
    foreign_mappings(&mappings);
    let failed = || {
        let output = client(&start("start-fail", &state, &mappings));
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let line = stderr
            .lines()
            .find(|line| line.contains("the start failed: "));
        (output.status.code(), line.map(str::to_owned))
    };
    let four = failed();
    assert!(matches!(four, (Some(1), Some(_))), "{four:?}");
    let text = fs::read_to_string(&mappings).unwrap();
    let rest = text
        .strip_prefix("format=4\n")
        .expect("the writer's format line");
    fs::write(&mappings, format!("format=5\n{rest}eni.mark=4712\n")).unwrap();
    assert_eq!(failed(), four, "the same record in format 5");
    fs::write(&mappings, format!("format=5\n{rest}")).unwrap();
    let output = client(&start("start-fail", &state, &mappings));
    let stderr = said(&output.stderr);
    assert_ne!(output.status.code(), Some(0), "{stderr}");
    let unmarked = format!(
        "kestrike-client: the mappings: {mappings:?}: the file's `eni.mark` is missing, repeated, unknown \
         or malformed, or holds a value this read refuses\n"
    );
    assert_eq!(stderr, unmarked);
    let _ = fs::remove_dir_all(&root);
}

/// A start whose output streams are regular files and whose process stands
/// at its file size limit ends by its status, not by SIGXFSZ, for `serve`
/// and for `start-fail` alike. The start is one over another instance's
/// mappings, which ends ahead of every stage and publishes its end record:
/// with no limit it exits 1 with that record and its `END` line. Under a
/// limit of zero the end record's write and both streams' lines each fail
/// as a write: the start exits 1 all the same, publishes no end record and
/// leaves both streams' files empty.
#[test]
fn a_start_at_the_file_size_limit_ends_by_its_status_and_not_by_the_signal() {
    let root = scratch("limit");
    let [state, bound] = ["state", "bound"].map(|name| root.join(name));
    for made in [&state, &bound] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let mappings = bound.join("mappings");
    foreign_mappings(&mappings);
    let taken = |name: &str| fs::File::create(root.join(name)).unwrap();
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", "echo line >&2"])
        .env_clear()
        .stderr(taken("shell"));
    let premise = ran(capped(&mut shell, 0));
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "the premise: under the limit, a write to a regular file ends a process that keeps the default disposition: {premise:?}"
    );
    for step in ["serve", "start-fail"] {
        // The control: with no limit, the start writes its end record and its lines.
        let output = client(&start(step, &state, &mappings));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
        assert!(stderr.contains("the start failed: "), "{step}: {stderr}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.starts_with("END format=1 "), "{step}: {stdout}");
        let end = fs::read_to_string(state.join("end")).unwrap();
        assert!(end.contains("\nfailed=unstarted\n"), "{step}: {end}");

        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command
            .env_clear()
            .args(start(step, &state, &mappings))
            .stdin(Stdio::null())
            .stdout(taken("out"))
            .stderr(taken("err"));
        let output = ran(capped(&mut command, 0));
        assert_eq!(output.status.signal(), None, "{step}: {output:?}");
        assert_eq!(output.status.code(), Some(1), "{step}: {output:?}");
        // The start removed the control's end record under its locks, and its own met the limit.
        assert!(!state.join("end").exists(), "{step}: no end record");
        for stream in ["out", "err"] {
            let took = fs::read(root.join(stream)).unwrap();
            assert_eq!(took, b"", "{step}: the limit refused the lines of {stream}");
        }
    }
    let _ = fs::remove_dir_all(&root);
}

/// A `check` whose standard output is a regular file, and a command line whose words the program refuses and
/// a `stop` with no start up whose error stream is one, end by their status at the process's file size limit,
/// not by SIGXFSZ. The controls, with no limit: the `check` exits 0 with its `RESULT` line in the file, `serve`
/// with no further word exits 2 with the usage in the file, and the `stop` exits 1 with its reason in the file.
/// Under a limit of zero the line's write, the usage's write and the reason's write each fail as a write: the
/// `check` exits 1, the refused words exit 2, the `stop` exits 1, and each file stays empty.
#[test]
fn a_check_refused_words_and_a_stop_at_the_file_size_limit_end_by_their_status_and_not_by_the_signal()
 {
    let root = scratch("limit-check");
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    mode(&state, 0o700);
    let taken = |name: &str| fs::File::create(root.join(name)).unwrap();
    let mut shell = Command::new("/bin/sh");
    shell
        .args(["-c", "echo line >&2"])
        .env_clear()
        .stderr(taken("shell"));
    let premise = ran(capped(&mut shell, 0));
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "the premise: under the limit, a write to a regular file ends a process that keeps the default disposition: {premise:?}"
    );
    let check: [&OsStr; 3] = ["check".as_ref(), "--state".as_ref(), state.as_os_str()];
    let refused: [&OsStr; 1] = ["serve".as_ref()];
    let stop: [&OsStr; 5] = [
        "stop".as_ref(),
        "--state".as_ref(),
        state.as_os_str(),
        "--".as_ref(),
        "true".as_ref(),
    ];
    for (words, status, stream, said) in [
        (&check[..], [0, 1], "out", "RESULT {"),
        (&refused[..], [2, 2], "err", "usage: kestrike-client "),
        (
            &stop[..],
            [1, 1],
            "err",
            "kestrike-client: no whole ready record stood ahead of the stop's words",
        ),
    ] {
        let step = |under_limit: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(words)
                .stdin(Stdio::null())
                .stdout(taken("out"))
                .stderr(taken("err"));
            let output = match under_limit {
                true => ran(capped(&mut command, 0)),
                false => ran(&mut command),
            };
            (
                output.status,
                fs::read_to_string(root.join(stream)).unwrap(),
            )
        };
        let (free, limit) = (step(false), step(true));
        assert_eq!(free.0.code(), Some(status[0]), "{words:?}: the control");
        assert!(free.1.contains(said), "{words:?}: the control: {}", free.1);
        assert_eq!(limit.0.signal(), None, "{words:?}: {:?}", limit.0);
        assert_eq!(limit.0.code(), Some(status[1]), "{words:?}: {:?}", limit.0);
        assert_eq!(limit.1, "", "{words:?}: the limit refused the line");
    }
    let _ = fs::remove_dir_all(&root);
}

/// One client's directories for the cases of the state directory's lock:
/// a state directory with the records an earlier start left, and a
/// mappings' directory of its own that holds no `mappings` file, so a
/// start that took both locks removes the records and ends at its
/// mappings.
struct Locked {
    root: PathBuf,
    state: PathBuf,
    bound: PathBuf,
}

impl Locked {
    fn new(name: &str) -> Self {
        let root = scratch(name);
        let [state, bound] = ["state", "bound"].map(|name| root.join(name));
        for made in [&state, &bound] {
            fs::create_dir(made).unwrap();
            mode(made, 0o700);
        }
        Self { root, state, bound }
    }

    /// Writes the records an earlier start left.
    fn plant(&self) {
        let counts = ["2048kB:10", "2048kB:6", "2048kB:10"];
        let end = self.state.join("end");
        end_record(&end, ("serve", A), counts, "none", true);
        written(
            &self.state.join("ready"),
            "format=1\nword=serve\nrun=0f8fad5b-d9cb-469f-a165-70867728950a\n",
        );
    }

    fn mappings(&self, one: bool) -> PathBuf {
        let directory = if one { &self.state } else { &self.bound };
        directory.join("mappings")
    }

    /// Starts `step` while this process holds the state directory's lock,
    /// and returns the child that waits for that lock.
    fn waiting(&self, step: &str) -> Started {
        self.waiting_as(step, false, Inherited::Default)
    }

    /// [`waiting`](Self::waiting) for a child started with `inherited`.
    fn waiting_as(&self, step: &str, one: bool, inherited: Inherited) -> Started {
        let stood = files(&self.state);
        let mappings = self.mappings(one);
        let lock = self.state.join("bind.lock");
        mode(&lock, 0o640);
        let program: &OsStr = env!("CARGO_BIN_EXE_kestrike-client").as_ref();
        let mut child = spawned_as(program, &start(step, &self.state, &mappings), inherited);
        until(
            "the start tries the held lock, and that try sets the lock file's mode to 0600",
            || fs::metadata(&lock).unwrap().mode() & 0o777 == 0o600,
        );
        pause(Duration::from_millis(50));
        let ended = child.try_wait().unwrap();
        assert_eq!(ended, None, "{step}: the start waits for the held lock");
        assert_eq!(files(&self.state), stood, "{step}: the records stand");
        child
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// The program waits for the state directory's lock, with its own bound.
/// A start that begins while another holder has that lock, as a `check`
/// beside it has for one read, does not end there: it stands at the lock
/// with the records untouched, takes the lock once the holder lets go
/// inside the bound, and goes on as the same start does with no holder: it
/// removes the records an earlier start left and ends at its mappings, at
/// 1 with nothing on standard output. `serve` and `start-fail` alike.
#[test]
fn a_start_waits_for_the_state_directory_s_lock_and_goes_on_once_its_holder_lets_go() {
    let client = Locked::new("waited");
    let mappings = client.bound.join("mappings");
    for step in ["serve", "start-fail"] {
        // The control: no holder has the lock.
        client.plant();
        refused(step, &client.state, &mappings, "the mappings: ");
        assert_eq!(entries(&client.state), ["bind.lock"], "{step}");
        fs::remove_file(client.bound.join("bind.lock")).unwrap();

        client.plant();
        let output = alone(|| {
            let held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
            let child = client.waiting(step);
            drop(held);
            child.wait_with_output().unwrap()
        });
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{step}: {stderr}");
        assert!(stderr.contains("the mappings: "), "{step}: {stderr}");
        assert!(!stderr.contains("another holder"), "{step}: {stderr}");
        assert!(output.stdout.is_empty(), "{step}");
        assert_eq!(entries(&client.state), ["bind.lock"], "{step}");
        fs::remove_file(client.bound.join("bind.lock")).unwrap();
    }
}

/// The program waits up to two seconds for the state directory's lock.
#[test]
fn a_start_is_refused_once_a_holder_has_kept_the_state_directory_s_lock_for_two_seconds() {
    let client = Locked::new("kept");
    client.plant();
    let (ended, output, waited, stood) = alone(|| {
        let _held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
        let stood = files(&client.state);
        let began = now();
        let (ended, output) = ended_or_killed(client.waiting("serve"));
        let waited = began.elapsed();
        let back = kestrike::bind::OwnerLock::acquire(&client.bound).map(drop);
        assert!(back.is_ok(), "the mappings' lock has no holder");
        (ended, output, waited, stood)
    });
    let stderr = said(&output.stderr);
    assert_eq!(ended.and_then(|ended| ended.code()), Some(1), "{stderr}");
    let line = "kestrike-client: another holder has the lock of the state directory\n";
    assert_eq!(stderr, line);
    assert!(output.stdout.is_empty(), "standard output");
    assert_eq!(files(&client.state), stood, "the records stand");
    held_to(LOCK_WAIT, waited);
}

fn stays(action: libc::sighandler_t, flags: libc::c_int) -> bool {
    action == libc::SIG_DFL && flags & libc::SA_NOCLDWAIT == 0
}

#[test]
fn only_the_default_action_of_sigchld_keeps_a_child_until_its_parent_waits() {
    extern "C" fn handled(_: libc::c_int) {}
    assert!(stays(libc::SIG_DFL, 0), "the default action");
    assert!(!stays(libc::SIG_DFL, libc::SA_NOCLDWAIT), "SA_NOCLDWAIT");
    assert!(!stays(libc::SIG_IGN, 0), "the signal ignored");
    let handler = handled as extern "C" fn(libc::c_int) as libc::sighandler_t;
    assert!(
        !stays(handler, 0),
        "a handler, which can wait for the child"
    );
}

/// A start writes this line first when its hard core limit stays at zero.
const CORE_AT_ZERO: &str = "kestrike-client: the core limit: the hard limit of 0 bytes stays, since this process may \
                            not raise it: where the core pattern pipes to a collector, the kernel still hands \
                            it this process's memory\n";

fn hard_core_limit() -> libc::rlim_t {
    let mut held = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `held` is a valid `rlimit`, which `getrlimit` fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut held) },
        0
    );
    held.rlim_max
}

/// When this process's hard core limit is zero, a child inherits that limit, and the text returned begins
/// after a leading [`CORE_AT_ZERO`].
fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    match text.strip_prefix(CORE_AT_ZERO) {
        Some(rest) if hard_core_limit() == 0 => rest.to_owned(),
        _ => text.into_owned(),
    }
}

/// Sets this process's soft core limit to the lesser of `soft` and its hard limit, and returns the limit it
/// replaced.
fn soft_core_limit(soft: libc::rlim_t) -> libc::rlimit {
    let mut held = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `held` is a valid `rlimit`, which `getrlimit` fills, and `setrlimit` reads `lowered` on this stack.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_CORE, &raw mut held), 0);
        let lowered = libc::rlimit {
            rlim_cur: soft.min(held.rlim_max),
            rlim_max: held.rlim_max,
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_CORE, &raw const lowered), 0);
    }
    held
}

/// The state directory lock keeps the child alive while the test reads `/proc/<pid>/limits`. The child
/// inherits a soft core limit of zero.
#[test]
fn a_start_bounds_its_core_at_one_byte_under_a_soft_limit_of_zero() {
    let client = Locked::new("core-bound");
    client.plant();
    let (hard, limits, output) = alone(|| {
        let held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
        let inherited = soft_core_limit(0);
        let child = client.waiting("serve");
        soft_core_limit(inherited.rlim_cur);
        let limits = fs::read_to_string(format!("/proc/{}/limits", child.id())).unwrap();
        drop(held);
        (
            inherited.rlim_max,
            limits,
            child.wait_with_output().unwrap(),
        )
    });
    let line = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max core file size"))
        .unwrap();
    if hard == 0 {
        println!(
            "skipped: the hard core limit of this process is zero, the state of the hard-zero case"
        );
        return;
    }
    let read: Vec<&str> = line.split_whitespace().take(2).collect();
    assert_eq!(read, ["1", "1"], "{line}");
    assert_eq!(output.status.code(), Some(1));
}

fn core_limited(command: &mut Command, soft: libc::rlim_t, hard: libc::rlim_t) {
    use std::os::unix::process::CommandExt;
    let limited = move || {
        let limit = libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: `setrlimit` reads `limit`, which lives on this stack through the call.
        match unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const limit) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    };
    // SAFETY: between `fork` and `exec` the closure calls `setrlimit`, which changes the child's core limit alone.
    unsafe { command.pre_exec(limited) };
}

fn keeps_a_hard_core_limit_of_zero() -> bool {
    let mut probe = Command::new("/bin/true");
    core_limited(&mut probe, 0, 0);
    core_limited(&mut probe, 1, 1);
    let raised = alone(|| probe.status());
    match raised {
        Ok(status) => {
            assert!(status.success(), "{status}");
            println!("skipped: a child of this process may raise a hard core limit of zero");
            false
        }
        Err(refused) => {
            assert_eq!(refused.raw_os_error(), Some(libc::EPERM), "{refused}");
            true
        }
    }
}

/// Another instance's mappings trigger a startup failure after the core-limit warning. The client records
/// `failed=unstarted` in `end` and exits with status 1.
#[test]
fn a_start_says_that_a_hard_core_limit_of_zero_stays_and_goes_on() {
    if !keeps_a_hard_core_limit_of_zero() {
        return;
    }
    let root = scratch("core-zero");
    let [state, bound] = ["state", "bound"].map(|name| root.join(name));
    for made in [&state, &bound] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let mappings = bound.join("mappings");
    foreign_mappings(&mappings);
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    command
        .env_clear()
        .args(start("serve", &state, &mappings))
        .stdin(Stdio::null());
    core_limited(&mut command, 0, 0);
    let output = ran(&mut command);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with(CORE_AT_ZERO), "{stderr}");
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("the start failed: "), "{stderr}");
    let end = fs::read_to_string(state.join("end")).unwrap();
    assert!(end.contains("\nfailed=unstarted\n"), "{end}");
    let mut limited = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    limited
        .env_clear()
        .args(start("serve", &state, &mappings))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(root.join("err")).unwrap());
    core_limited(&mut limited, 0, 0);
    let limited = ran(capped(&mut limited, 0));
    assert_eq!(
        (limited.status.signal(), limited.status.code()),
        (None, Some(1)),
        "the line's write at the file size limit fails as a write"
    );
    assert_eq!(fs::read(root.join("err")).unwrap(), b"");
    let _ = fs::remove_dir_all(&root);
}

/// Whether a child of this process stays, as a zombie once it has exited,
/// until this process waits for it: SIGCHLD has its default action and
/// the `SA_NOCLDWAIT` flag is clear. The kernel reaps the child of a
/// process that ignores SIGCHLD or set `SA_NOCLDWAIT`, and a handler can
/// reap it by calling `wait`. The kernel can then reuse the PID while a
/// case still holds it as a number.
fn children_stay_until_waited_for() -> bool {
    let mut standing = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: With a null new-action pointer, `sigaction` queries the `SIGCHLD` disposition. `standing` provides zeroed, writable `libc::sigaction` storage. A return value of 0 guarantees that `sa_sigaction` and `sa_flags` are initialized for the raw field reads.
    let (action, flags) = unsafe {
        let read = libc::sigaction(libc::SIGCHLD, std::ptr::null(), standing.as_mut_ptr());
        assert_eq!(read, 0, "the action of SIGCHLD reads");
        let standing = standing.as_ptr();
        (
            (&raw const (*standing).sa_sigaction).read(),
            (&raw const (*standing).sa_flags).read(),
        )
    };
    stays(action, flags)
}

/// With SIGCHLD ignored, `/dev/null/none` distinguishes the [`Started::spawn`] precondition panic from the error a spawn attempt would produce.
#[test]
fn a_process_that_ignores_sigchld_starts_no_guarded_child() {
    const CASE: &str = "a_process_that_ignores_sigchld_starts_no_guarded_child";
    if children_stay_until_waited_for() {
        let again = std::env::current_exe().unwrap();
        let exact = ["--exact".as_ref(), CASE.as_ref()];
        let output = alone(|| {
            let child = spawned_as(again.as_os_str(), &exact, Inherited::Reaping);
            child.wait_with_output().unwrap()
        });
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && printed.contains("test result: ok. 1 passed"),
            "in a process that ignores SIGCHLD: {printed}"
        );
        return;
    }
    let refused = std::panic::catch_unwind(|| Started::spawn(&mut Command::new("/dev/null/none")));
    let Err(refused) = refused else {
        panic!("a guarded child started in a process that reaps its children with no wait");
    };
    let said = refused.downcast_ref::<&str>().copied();
    let said = said.or_else(|| refused.downcast_ref::<String>().map(String::as_str));
    let premise = "a guarded child starts only where SIGCHLD has its default action and SA_NOCLDWAIT is clear: elsewhere a child can be reaped with no wait of its guard's, and its id can name another process where the guard kills it";
    assert_eq!(said, Some(premise), "the constructor's panic");
}

/// A stop that arrives while a start waits for the state directory's lock
/// ends the process by the signal. The start has not reached the guard
/// that holds SIGTERM, which stands behind its locks: it removes no
/// record, writes no line on either stream, and the lock of its mappings'
/// directory has no holder once it is gone. A start sets SIGTERM to its
/// default action and opens it ahead of its first lock, so this holds for
/// a start that was given SIGTERM at its default, ignored or blocked. The
/// case signals its child by the child's id, so it runs only in a process
/// whose children stay until it waits for them.
#[test]
fn a_stop_inside_the_wait_for_the_state_directory_s_lock_ends_the_start_by_the_signal() {
    assert!(
        children_stay_until_waited_for(),
        "this case requires SIGCHLD at its default action with SA_NOCLDWAIT clear: otherwise a child can be reaped ahead of the case's own wait, and its id can name another process where the case signals it"
    );
    let client = Locked::new("stopped");
    let given = [Inherited::Default, Inherited::Ignored, Inherited::Blocked];
    let starts = ["serve", "start-fail"].map(|word| given.map(|given| (word, given)));
    let starts =
        [false, true].map(|one| starts.map(|of| of.map(|(word, given)| (one, word, given))));
    for (one, word, inherited) in starts.into_iter().flatten().flatten() {
        let held = if one { "first and only" } else { "second" };
        let step = format!("{word} given SIGTERM {inherited:?}, at its {held} lock");
        client.plant();
        let (output, stood) = alone(|| {
            let _held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
            let stood = files(&client.state);
            let child = client.waiting_as(word, one, inherited);
            let id = libc::pid_t::try_from(child.id()).unwrap();
            // SAFETY: `kill` takes a process id and a valid signal number, and reads no memory. The id names the child: this process reaps a child only by a wait of its own, as the case read at its start, and no wait has reaped this child, so the kernel keeps the id for it whether it runs or has exited.
            assert_eq!(unsafe { libc::kill(id, libc::SIGTERM) }, 0);
            let output = child.wait_with_output().unwrap();
            if !one {
                let back = kestrike::bind::OwnerLock::acquire(&client.bound).map(drop);
                assert!(back.is_ok(), "{step}: the mappings' lock has no holder");
            }
            (output, stood)
        });
        assert_eq!(output.status.signal(), Some(libc::SIGTERM), "{step}");
        assert!(output.stdout.is_empty(), "{step}");
        assert!(said(&output.stderr).is_empty(), "{step}");
        assert_eq!(files(&client.state), stood, "{step}: the records stand");
        if !one {
            fs::remove_file(client.bound.join("bind.lock")).unwrap();
        }
    }
}

/// The guard's drop kills the child: the unwind ends inside the two seconds that the child, left alone, waits for the lock.
#[test]
fn a_child_of_a_case_that_unwinds_is_killed_and_waited_for() {
    let client = Locked::new("unwound");
    client.plant();
    let (id, unwound_in) = alone(|| {
        let _held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
        let began = now();
        let unwound = std::panic::catch_unwind(|| {
            let child = client.waiting("serve");
            std::panic::resume_unwind(Box::new(child.id()));
        });
        let id = *unwound.unwrap_err().downcast::<u32>().unwrap();
        (id, began.elapsed())
    });
    let left = Path::new("/proc").join(id.to_string()).exists();
    assert!(!left, "the child {id} runs on, or stands unwaited");
    assert!(
        unwound_in < LOCK_WAIT,
        "the unwind took {unwound_in:?}, and a child that is waited for and not killed ends its own lock wait of {LOCK_WAIT:?}"
    );
}

/// A pipe with room for no byte: its read end, and its write end, which
/// waits on a write until the read end is read.
fn full_pipe() -> (fs::File, fs::File) {
    use std::io::Write;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    let (reader, writer) = std::io::pipe().unwrap();
    let (reader, writer) = (OwnedFd::from(reader), OwnedFd::from(writer));
    let (reader, writer) = (fs::File::from(reader), fs::File::from(writer));
    // Another opening of the write end, one that never waits: the fill ends at the first write the pipe refuses, and the end a child gets waits as the program's own output does.
    let path = format!("/proc/self/fd/{}", writer.as_raw_fd());
    let mut filler = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap();
    for piece in [&[b'.'; 4096][..], b"."] {
        while filler.write(piece).is_ok() {}
    }
    let refused = filler.write(b".").map_err(|error| error.kind());
    assert_eq!(refused, Err(std::io::ErrorKind::WouldBlock));
    (reader, writer)
}

/// `/proc/<id>/syscall` identifies the process's current system call by number.
fn stands_in_a_write(id: u32) -> bool {
    let call = fs::read_to_string(format!("/proc/{id}/syscall")).unwrap_or_default();
    call.split(' ').next() == Some(libc::SYS_write.to_string().as_str())
}

/// A `check` whose standard output takes no byte holds no lock. It renders
/// its line under the state directory's lock, gives the lock back and only
/// then writes, so a start that begins while the check stands at its write
/// takes the lock inside its bound and goes on as with no holder: it ends
/// at its mappings, at 1, and names no other holder. Once the output is
/// read the check's line arrives whole and the check exits 0.
#[test]
fn a_check_whose_output_takes_no_byte_holds_no_lock_against_a_start() {
    use std::io::Read;
    let client = Locked::new("unread");
    let mappings = client.bound.join("mappings");
    let (mut reader, writer) = full_pipe();
    let (mut check, started) = alone(|| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        let state = client.state.as_os_str();
        command
            .env_clear()
            .args(["check".as_ref(), "--state".as_ref(), state])
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::piped());
        let check = Started::spawn(&mut command);
        // The command's own handle of the write end goes here, so the pipe ends with the child.
        drop(command);
        let id = check.id();
        until("the check stands in its write to the full pipe", || {
            stands_in_a_write(id)
        });
        let free = kestrike::bind::OwnerLock::acquire(&client.state).map(drop);
        assert!(free.is_ok(), "the check holds no lock at its write");
        let started = self::client(&start("serve", &client.state, &mappings));
        (check, started)
    });
    let stderr = String::from_utf8_lossy(&started.stderr);
    assert_eq!(started.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("the mappings: "), "{stderr}");
    assert!(!stderr.contains("another holder"), "{stderr}");
    let mut taken = Vec::new();
    reader.read_to_end(&mut taken).unwrap();
    let line = match host_count() {
        Some(_) => result(false, "\"check:record\""),
        None => result(false, "\"check:count\""),
    };
    let filled = taken.len().checked_sub(line.len()).expect("the line");
    let fill = &taken[..filled];
    assert!(fill.iter().all(|byte| *byte == b'.'), "the fill");
    assert_eq!(String::from_utf8_lossy(&taken[filled..]), line);
    assert_eq!(check.wait().unwrap().code(), Some(0));
}

/// Usage output has a two-second timeout independent of `--recovery-ms`.
/// When a full pipe blocks usage output, `serve` with `--recovery-ms 0` exits with status 2, leaves stdout empty, and preserves its state directory's contents.
/// The pipe ends with the process and holds its fill alone: no byte of the
/// line went in.
#[test]
fn a_refused_command_line_whose_error_stream_takes_no_byte_still_exits_two() {
    use std::io::Read;
    let dir = scratch("unheard");
    let mappings = dir.join("mappings");
    let mut line = start("serve", &dir, &mappings);
    let word = line.iter().position(|word| *word == "--recovery-ms");
    line[word.unwrap() + 1] = "0".as_ref();
    let (mut reader, writer) = full_pipe();
    let (ended, output, waited) = alone(|| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command
            .env_clear()
            .args(&line)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(writer);
        let began = now();
        let refused = Started::spawn(&mut command);
        // The command's own handle of the write end goes here, so the pipe ends with the child.
        drop(command);
        let (ended, output) = ended_or_killed(refused);
        (ended, output, began.elapsed())
    });
    let status = ended.and_then(|ended| ended.code());
    assert_eq!(status, Some(2), "the refused line inside the bound");
    held_to(STREAM_WAIT, waited);
    assert!(output.stdout.is_empty(), "standard output");
    assert!(entries(&dir).is_empty(), "the state directory");
    let mut taken = Vec::new();
    reader.read_to_end(&mut taken).unwrap();
    assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_start_whose_error_stream_takes_no_byte_ends_at_one_two_seconds_behind_its_spawn() {
    use std::io::Read;
    let root = scratch("unsaid");
    let [state, bound] = ["state", "bound"].map(|name| root.join(name));
    for made in [&state, &bound] {
        fs::create_dir(made).unwrap();
        mode(made, 0o700);
    }
    let mappings = bound.join("mappings");
    foreign_mappings(&mappings);
    let (mut reader, writer) = full_pipe();
    let (ended, output, waited) = alone(|| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command
            .env_clear()
            .args(start("serve", &state, &mappings))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(writer);
        let began = now();
        let child = Started::spawn(&mut command);
        // Dropping `command` closes the parent's pipe writer, so `reader.read_to_end` can reach EOF after the child exits.
        drop(command);
        let (ended, output) = ended_or_killed(child);
        (ended, output, began.elapsed())
    });
    let status = ended.and_then(|ended| ended.code());
    assert_eq!(status, Some(1), "the start inside the case's bound");
    let end = fs::read_to_string(state.join("end")).unwrap();
    assert!(end.contains("\nfailed=unstarted\n"), "{end}");
    let twice = hard_core_limit() == 0 && keeps_a_hard_core_limit_of_zero();
    held_to(STREAM_WAIT * (1 + u32::from(twice)), waited);
    let printed = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        printed, "",
        "the end line waits behind the error stream's lines"
    );
    let mut taken = Vec::new();
    reader.read_to_end(&mut taken).unwrap();
    assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
    let _ = fs::remove_dir_all(&root);
}

/// The control inherits the parent's core limit. The second start holds a hard limit of zero that it may not
/// raise, so it attempts to write the core-limit warning to the full stderr pipe.
#[test]
fn a_start_under_a_hard_core_limit_of_zero_whose_error_stream_takes_no_byte_goes_on() {
    use std::io::Read;
    if !keeps_a_hard_core_limit_of_zero() {
        return;
    }
    let client = Locked::new("core-unheard");
    let mappings = client.bound.join("mappings");
    foreign_mappings(&mappings);
    for zero in [false, true] {
        let (mut reader, writer) = full_pipe();
        let ended = alone(|| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(start("serve", &client.state, &mappings))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(writer);
            if zero {
                core_limited(&mut command, 0, 0);
            }
            let started = Started::spawn(&mut command);
            // Dropping `command` closes the parent's writer so `reader` can reach EOF after the child exits.
            drop(command);
            ended_or_killed(started).0
        });
        let status = ended.and_then(|ended| ended.code());
        assert_eq!(status, Some(1), "a hard limit of zero: {zero}");
        let end = fs::read_to_string(client.state.join("end")).unwrap();
        assert!(end.contains("\nfailed=unstarted\n"), "{zero}: {end}");
        fs::remove_file(client.state.join("end")).unwrap();
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
    }
}

/// A state directory or a mappings' directory named through a
/// process-relative link of a proc file system is refused by every step:
/// `/proc/self/cwd/state` is an absolute path that names another directory
/// to each process. With the case's root as the child's working directory,
/// `check` answers `check:state`, `stop` runs its words and exits 1, and a
/// start exits 1 ahead of every lock, for the state directory and for the
/// mappings' directory alike; each names the entry of the proc file system
/// on the error stream. The state directory by its own path is admitted.
#[test]
fn a_directory_named_through_a_process_relative_link_is_refused() {
    let client = Locked::new("linked");
    client.plant();
    let run = |words: &[&OsStr]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command.env_clear().args(words).current_dir(&client.root);
        let output = ran(&mut command);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let stdout = String::from_utf8(output.stdout).unwrap();
        (output.status.code(), stdout, stderr)
    };
    let linked = Path::new("/proc/self/cwd");
    let (state, bound) = (linked.join("state"), linked.join("bound"));
    let proc = "is an entry of a proc file system";
    let check = |state: &Path| run(&["check".as_ref(), "--state".as_ref(), state.as_os_str()]);

    // The control: the state directory by its own path is admitted, and its end record read.
    let (status, line, said) = check(&client.state);
    assert_eq!(status, Some(0), "{said}");
    assert!(!line.contains("check:state"), "{line}");
    let judged = format!("the end record names run={A} word=serve ok=true");
    let coded = said.starts_with("kestrike-client: check:") && said.contains(&judged);
    assert!(coded && said.lines().count() == 1, "{said}");
    let stood = files(&client.state);

    let (status, line, said) = check(&state);
    assert_eq!(status, Some(0), "{said}");
    assert_eq!(line, result(false, "\"check:state\""));
    assert!(said.contains("--state: ") && said.contains(proc), "{said}");

    let stop: [&OsStr; 5] = [
        "stop".as_ref(),
        "--state".as_ref(),
        state.as_os_str(),
        "--".as_ref(),
        "true".as_ref(),
    ];
    let (status, _, said) = run(&stop);
    assert_eq!(status, Some(1), "{said}");
    assert!(said.contains("--state: ") && said.contains(proc), "{said}");

    let (mappings, linked_mappings) = (client.bound.join("mappings"), bound.join("mappings"));
    for (state, mappings, refusal) in [
        (&state, &mappings, "--state: "),
        (&client.state, &linked_mappings, "the mappings' directory: "),
    ] {
        let (status, line, said) = run(&start("serve", state, mappings));
        assert_eq!(status, Some(1), "{refusal}{said}");
        assert!(said.contains(refusal) && said.contains(proc), "{said}");
        assert!(line.is_empty(), "{refusal}");
    }
    // No refused step took a lock or touched a record.
    assert_eq!(files(&client.state), stood, "the records stand");
    assert_eq!(entries(&client.bound), Vec::<String>::new(), "no lock");
}

/// A `check` whose standard output refuses the line exits 1 and says so on
/// the error stream, where it would otherwise exit 0 with no line: here
/// descriptor 1 is open for reading alone, and a write to it fails as a
/// write to a bad descriptor.
#[test]
fn a_check_whose_standard_output_takes_no_write_exits_one() {
    let client = Locked::new("unwritten");
    let mut check = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    let state = client.state.as_os_str();
    check
        .env_clear()
        .args(["check".as_ref(), "--state".as_ref(), state])
        .stdin(Stdio::null())
        .stdout(fs::File::open("/dev/null").unwrap());
    let output = ran(&mut check);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("standard output: "), "{stderr}");
}

/// With the state directory locked and standard error full, the start waits two seconds for the lock and two more to write the refusal. It exits with status 1 at least four but less than eight seconds after spawn.
#[test]
fn a_start_refused_at_a_held_lock_whose_error_stream_takes_no_byte_still_exits_one() {
    use std::io::Read;
    let client = Locked::new("unheard-refusal");
    let mappings = client.bound.join("mappings");
    for step in ["serve", "start-fail"] {
        client.plant();
        let (mut reader, writer) = full_pipe();
        let (ended, output, waited, stood) = alone(|| {
            let _held = kestrike::bind::OwnerLock::acquire(&client.state).unwrap();
            let stood = files(&client.state);
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(start(step, &client.state, &mappings))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(writer);
            let began = now();
            let refused = Started::spawn(&mut command);
            // Dropping `command` closes this process's pipe writer, so `reader` sees the end of the pipe when the child exits.
            drop(command);
            let (ended, output) = ended_or_killed(refused);
            let waited = began.elapsed();
            let back = kestrike::bind::OwnerLock::acquire(&client.bound).map(drop);
            assert!(back.is_ok(), "{step}: the mappings' lock has no holder");
            (ended, output, waited, stood)
        });
        let status = ended.and_then(|ended| ended.code());
        assert_eq!(status, Some(1), "{step}: the refusal inside the bound");
        held_to(LOCK_WAIT + STREAM_WAIT, waited);
        assert!(output.stdout.is_empty(), "{step}: standard output");
        assert_eq!(files(&client.state), stood, "{step}: the records stand");
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        assert!(taken.iter().all(|byte| *byte == b'.'), "{step}: the fill");
        fs::remove_file(client.bound.join("bind.lock")).unwrap();
    }
}

/// The request words of a served start and the checker beside them, each against a scripted service.
mod words {
    use super::*;

    /// A scripted service and its caller's hold on [`CHILDREN`], kept from the service's start to its join where the caller did not stand inside [`alone`] already: the caller's words start at once, so the count of the accept's pauses runs only while they are free to.
    struct Scripted {
        lines: Option<std::thread::JoinHandle<Vec<String>>>,
        children: Option<std::sync::MutexGuard<'static, ()>>,
    }

    impl Scripted {
        /// The lines the service read, or its thread's panic.
        fn join(mut self) -> std::thread::Result<Vec<String>> {
            self.lines.take().expect("a service is joined once").join()
        }
    }

    impl Drop for Scripted {
        fn drop(&mut self) {
            if self.children.take().is_some() {
                ALONE.set(false);
            }
        }
    }

    /// A scripted service in the state directory `state`: it binds the socket a served start listens at and, for each of `replies` in order, takes one connection, reads its one line and answers with the reply and a line feed. What is bounded: the accept, by thirty thousand pauses of two milliseconds, and each read and write, by a minute of silence; a whole line is not. A word that reached no service so fails its case and leaves no thread waiting. Joined, it gives the lines it read.
    #[expect(
        clippy::disallowed_methods,
        reason = "the scripted service stands in for a served start of the built program, whose socket and whose thread are the host's and outside the simulation"
    )]
    fn service(state: &Path, replies: &[&str]) -> Scripted {
        use std::io::{BufRead, Write};
        use std::os::fd::AsRawFd;
        let children = (!ALONE.get()).then(|| {
            CHILDREN
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        ALONE.set(true);
        // The bind goes through the open directory, so its path fits a socket address whatever the scratch root's length.
        let held = fs::File::open(state).unwrap();
        let through = Path::new("/proc/self/fd").join(held.as_raw_fd().to_string());
        let listener = std::os::unix::net::UnixListener::bind(through.join("requests")).unwrap();
        drop(held);
        // As a served start sets it: a word reaches no socket that its group or others can write.
        mode(&state.join("requests"), 0o600);
        // A word that connects to nothing fails its case here, behind the accept's pauses, and one that goes silent behind a minute.
        listener.set_nonblocking(true).unwrap();
        let accepted = move || {
            for _ in 0..30_000 {
                match listener.accept() {
                    Ok((stream, _)) => return stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        pause(Duration::from_millis(2));
                    }
                    Err(error) => panic!("the scripted service's accept: {error}"),
                }
            }
            panic!("no word connected to the scripted service");
        };
        let replies: Vec<String> = replies.iter().map(|reply| (*reply).to_owned()).collect();
        let lines = std::thread::spawn(move || {
            let mut lines = Vec::new();
            for reply in replies {
                let stream = accepted();
                let minute = Some(Duration::from_secs(60));
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(minute).unwrap();
                stream.set_write_timeout(minute).unwrap();
                let mut line = String::new();
                std::io::BufReader::new(&stream)
                    .read_line(&mut line)
                    .unwrap();
                lines.push(line);
                (&stream)
                    .write_all(format!("{reply}\n").as_bytes())
                    .unwrap();
            }
            lines
        });
        Scripted {
            lines: Some(lines),
            children,
        }
    }

    /// The program's word with `words` for the service in `state`.
    fn word(state: &Path, words: &[&str]) -> Output {
        let step = words.iter().take_while(|word| !word.starts_with("--"));
        let mut line: Vec<&OsStr> = step.map(OsStr::new).collect();
        let rest = words[line.len()..].iter().map(OsStr::new);
        line.extend(
            ["--state".as_ref(), state.as_os_str()]
                .into_iter()
                .chain(rest),
        );
        client(&line)
    }

    /// Record `b-program-words`, the word table: each request word sends one line, its step and its own words as given, to the service that listens in its state directory, prints the reply's line and exits by it, at 0 for a reply that reads `ok` and at 1 for one that reads `failed`, the loaded stop's word among them. A word whose state directory holds no service, or one another user can write, ends at 1 with its reason on the error stream and nothing printed.
    #[test]
    fn each_request_word_sends_its_line_and_exits_by_its_reply() {
        let dir = scratch("words");
        let table: [(&[&str], &str); 7] = [
            (
                &["fill", "--seed", "7", "--limit-ms", "5000"],
                "fill --seed 7 --limit-ms 5000",
            ),
            (
                &[
                    "put",
                    "--seed",
                    "7",
                    "--cycle",
                    "2",
                    "--place",
                    "1",
                    "--limit-ms",
                    "5000",
                ],
                "put --seed 7 --cycle 2 --place 1 --limit-ms 5000",
            ),
            (
                &["get", "--limit-ms", "5000", "--seed", "7"],
                "get --limit-ms 5000 --seed 7",
            ),
            (
                &["miss", "--seed", "7", "--limit-ms", "5000"],
                "miss --seed 7 --limit-ms 5000",
            ),
            (
                &[
                    "concurrent-gets",
                    "--seed",
                    "7",
                    "--threads",
                    "4",
                    "--gets",
                    "100",
                    "--limit-ms",
                    "5000",
                ],
                "concurrent-gets --seed 7 --threads 4 --gets 100 --limit-ms 5000",
            ),
            (
                &[
                    "loaded-stop",
                    "--seed",
                    "7",
                    "--gets",
                    "3",
                    "--limit-ms",
                    "5000",
                ],
                "loaded-stop --seed 7 --gets 3 --limit-ms 5000",
            ),
            (&["status"], "status"),
        ];
        let stopped = "prepared=Published put=Stopped:admitted gets=Stopped:admitted first=2048kB:8 second=2048kB:3 third=2048kB:8";
        let passed = format!("ok {stopped}");
        // The control of the loaded stop's word: a reply whose put never started ends the word at 1.
        let unstarted = "failed code=check:put prepared=Published put=NotStarted:unadmitted gets=Stopped:unadmitted first=2048kB:8 second=2048kB:3 third=2048kB:8";
        for (reply, status) in [
            (passed.as_str(), 0),
            (unstarted, 1),
            ("failed code=check:miss miss=Expired us=0", 1),
            // A reply's first word is read whole: `ok` alone passes, and a longer word that begins with it does not.
            ("ok", 0),
            ("okay", 1),
        ] {
            let scripted = service(&dir, &[reply; 7]);
            for (words, line) in table {
                let output = word(&dir, words);
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert_eq!(output.status.code(), Some(status), "{line}: {stderr}");
                assert_eq!(output.stdout, format!("{reply}\n").as_bytes(), "{line}");
            }
            let sent: Vec<String> = table.iter().map(|(_, line)| format!("{line}\n")).collect();
            assert_eq!(scripted.join().unwrap(), sent);
            fs::remove_file(dir.join("requests")).unwrap();
        }
        let unserved = word(&dir, &["status"]);
        assert_eq!(unserved.status.code(), Some(1));
        assert!(unserved.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&unserved.stderr);
        assert!(stderr.contains("requests"), "{stderr}");
        mode(&dir, 0o777);
        let open = word(&dir, &["status"]);
        let stderr = String::from_utf8_lossy(&open.stderr);
        assert_eq!(open.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains("--state: ") && open.stdout.is_empty(),
            "{stderr}"
        );
        mode(&dir, 0o700);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The fact of a complete get of the object the content generator gives for `number` and `generation` with `body` bytes of body: its name, `Complete`, and the SHA-256 of its metadata's length, 48, and its bytes behind the key's 32.
    fn reading(number: u8, generation: u32, body: usize) -> String {
        use sha2::Digest;
        let bytes = kestrike::soak::content(number, generation, 32 + 48 + body);
        let mut hash = sha2::Sha256::new();
        hash.update(48_u32.to_be_bytes());
        hash.update(&bytes[32..]);
        let digits: String = (hash.finalize().iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{number}.{generation}:Complete:{digits}")
    }

    /// Record `b-program-words`, the checker over a scripted status: `check requests` asks the service for its status and prints one `RESULT` line, `ok` true where every fact is the one its own seed gives, with `open` as the fill set's gets read, `warm` where each returned its bytes and null where one read other bytes or the status was not read, and every other key null. A wrong digest, a missing put and a short thread count each print `ok` false with the code of their fact, and so does a state directory in which no service answers. A call that names the arm `control` prints the line of one that names no arm. The status is formed here, from the content generator and SHA-256, for seed 7, one put of cycle 2 and 100 gets from 4 threads.
    #[test]
    fn check_requests_prints_ok_only_for_a_status_its_own_seed_gives() {
        let dir = scratch("checked");
        // The line over a status whose fill set read whole.
        let opened = |ok: bool, reason: &str| stated(ok, "\"warm\"", reason, "null");
        let fill: Vec<String> = [8_192, 15_743, 200_000, 241_011]
            .iter()
            .zip(1_u8..)
            .map(|(body, number)| reading(number, 7, *body))
            .collect();
        let put = reading(100, 9, 30_000);
        let counted: Vec<String> = fill.iter().map(|read| format!("{read}:25")).collect();
        let status = |get: &str, put: &str, concurrent: &str| {
            format!(
                "ok concurrent={concurrent} fill=1.7:Published,2.7:Published,3.7:Published,4.7:Published get={get} miss=255.7:Missing{put}"
            )
        };
        let get = format!("{},{put}", fill.join(","));
        let published = " put=100.9:Published";
        let concurrent = format!("4/100;{}", counted.join(","));
        // The last digit of the first object's digest, changed: another byte was read.
        let last = if fill[0].ends_with('0') { '1' } else { '0' };
        let flipped = format!("{}{last}", &fill[0][..fill[0].len() - 1]);
        let wrong = get.replacen(&fill[0], &flipped, 1);
        let short = concurrent.replacen("4/100;", "3/100;", 1);
        // Four statuses the check does not read, each written as a line: a first word that only begins with `ok`, a word that is no pair, a pair with no key, and a key given twice, a wrong value first and the right one last.
        let good = status(&get, published, &concurrent);
        let tagged = good.replacen("ok", "okay", 1);
        let stray = good.replacen(" miss=", " stray miss=", 1);
        let keyless = good.replacen(" miss=", " =x miss=", 1);
        let twice = good.replacen(" miss=", " miss=255.7:Expired miss=", 1);
        let cases = [
            (status(&get, published, &concurrent), opened(true, "null")),
            (tagged, result(false, "\"check:status\"")),
            (stray, result(false, "\"check:status\"")),
            (keyless, result(false, "\"check:status\"")),
            (twice, result(false, "\"check:status\"")),
            (
                status(&wrong, published, &concurrent),
                result(false, "\"check:get\""),
            ),
            (
                status(&get, "", &concurrent),
                opened(false, "\"check:put\""),
            ),
            (
                status(&get, published, &short),
                opened(false, "\"check:concurrent\""),
            ),
        ];
        let words = [
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "2",
            "--threads",
            "4",
            "--gets",
            "100",
        ];
        for (status, line) in &cases {
            let scripted = service(&dir, &[status.as_str()]);
            let output = word(&dir, &words);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{stderr}");
            assert_eq!(String::from_utf8_lossy(&output.stdout), *line, "{status}");
            assert_eq!(scripted.join().unwrap(), ["status\n"]);
            fs::remove_file(dir.join("requests")).unwrap();
        }
        // The arm `control`, named, reads the line of a call that names no arm.
        let (status, line) = &cases[0];
        let scripted = service(&dir, &[status.as_str()]);
        let named: Vec<&str> = words.into_iter().chain(["--arm", "control"]).collect();
        let output = word(&dir, &named);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&output.stdout), *line);
        assert_eq!(scripted.join().unwrap(), ["status\n"]);
        fs::remove_file(dir.join("requests")).unwrap();
        let unserved = word(&dir, &words);
        assert_eq!(unserved.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&unserved.stdout),
            result(false, "\"check:status\"")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The `RESULT` line of `check requests` with `open` and `first_hit_ms` as written: each a JSON value, `null` among them.
    fn stated(ok: bool, open: &str, reason: &str, first_hit_ms: &str) -> String {
        format!(
            "RESULT {{\"ok\": {ok}, \"open\": {open}, \"reason_code\": {reason}, \"format_version\": null, \"first_hit_ms\": {first_hit_ms}, \"refill_s\": null}}\n"
        )
    }

    /// Record `b-program-words`, the arms of `check requests` over scripted statuses: under `restart` and `takeover` the line reads `ok` true only where the status states the owners of the start's last two puts as the arm asks them, the later tenure above the earlier one, and the last put's object read whole; `open` reads the fill set's gets and `first_hit_ms` the status's `first_hit_us`, in whole milliseconds, rounded up. Each status is formed here for seed 7 and cycle 2, with digests from the content generator and SHA-256 and with owner boot nonces, endpoints and tenures written out.
    ///
    /// The rows that pass: a restart over a cold owner, which misses every object but the last put's; a restart over a warm one; a takeover by endpoint 1, and one by an endpoint whose session bears the boot nonce of before the act; a restart from tenure 1.8 to 1.10 and one to 2.2, which stand above 1.8 as numbers and of which the first stands below it as text; a restart whose two puts are of one place, read whole at both places of the walk; and four controls, over one put with no owner stated, with a call that names no arm, over two puts of one owner, and over two puts of one endpoint whose sessions were not read. The rows that fail name the fact: `check:session` for a restart whose later put bears the boot nonce of before the act, every byte exact, for a restart that another endpoint decided, for a takeover that the same endpoint decided, for an event arm over a status that states no owner or the owners of other puts, for a control over two owners that differ, every byte exact, for one over two owners that differ in their tenure alone, and for a control over two endpoints that differ with a session, or both, not read; `check:tenure` for a restart and for a takeover at an equal and at a lower tenure; `check:put` for an event arm over one put; `check:get` for a last put that read `Missing`, for an older object one digit of whose digest differs, for a place put twice that read `Missing` and then whole, and for a control over a missed and over a refused fill set; and `check:status` for a first hit that is no number.
    #[test]
    fn check_requests_under_an_arm_holds_the_owners_of_the_last_two_puts_and_their_tenures() {
        let dir = scratch("armed");
        let fill: Vec<String> = [8_192, 15_743, 200_000, 241_011]
            .iter()
            .zip(1_u8..)
            .map(|(body, number)| reading(number, 7, *body))
            .collect();
        let (first, second) = (reading(100, 9, 30_000), reading(101, 9, 30_000));
        let counted: Vec<String> = fill.iter().map(|read| format!("{read}:25")).collect();
        let concurrent = format!("4/100;{}", counted.join(","));
        // A status of two puts: the get fact, and the pairs behind the five facts.
        let status = |get: &str, puts: &str, more: &str| {
            format!(
                "ok concurrent={concurrent} fill=1.7:Published,2.7:Published,3.7:Published,4.7:Published get={get} miss=255.7:Missing put={puts}{more}"
            )
        };
        let two = "100.9:Published,101.9:Published";
        let warm = format!("{},{first},{second}", fill.join(","));
        let missed = "1.7:Missing:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-";
        let cold = format!("{missed},100.9:Missing:-,{second}");
        // The owners of the two puts: endpoint, boot nonce, tenure.
        let (was, new) = ("a0".repeat(16), "a1".repeat(16));
        let session = |before: (u32, &str, &str), later: (u32, &str, &str)| {
            format!(
                " session=100.9:{}:{}:{},101.9:{}:{}:{}",
                before.0, before.1, before.2, later.0, later.1, later.2
            )
        };
        let restarted = session((0, &was, "1.2"), (0, &new, "2.2"));
        let taken = session((0, &was, "1.2"), (1, &new, "2.2"));
        let same = session((0, &was, "1.2"), (0, &was, "1.2"));
        // One digit of the first put's digest, changed: another byte was read.
        let last = if first.ends_with('0') { '1' } else { '0' };
        let flipped = format!("{}{last}", &first[..first.len() - 1]);
        let refused = "1.7:OwnerUnavailable:-,2.7:OwnerUnavailable:-,3.7:OwnerUnavailable:-,4.7:OwnerUnavailable:-,100.9:OwnerUnavailable:-";
        let (cold_open, warm_open) = ("\"cold\"", "\"warm\"");
        let rows: Vec<(Option<&str>, String, String)> = vec![
            (
                Some("restart"),
                status(&cold, two, &format!(" first_hit_us=1500{restarted}")),
                stated(true, cold_open, "null", "2"),
            ),
            (
                Some("restart"),
                status(&warm, two, &restarted),
                stated(true, warm_open, "null", "null"),
            ),
            (
                Some("takeover"),
                status(&cold, two, &format!(" first_hit_us=2001{taken}")),
                stated(true, cold_open, "null", "3"),
            ),
            (
                Some("restart"),
                status(&warm, two, &session((0, &was, "1.8"), (0, &new, "1.10"))),
                stated(true, warm_open, "null", "null"),
            ),
            (
                Some("restart"),
                status(&warm, two, &session((0, &was, "1.8"), (0, &new, "2.2"))),
                stated(true, warm_open, "null", "null"),
            ),
            (
                Some("control"),
                status(
                    &format!("{},{first}", fill.join(",")),
                    "100.9:Published",
                    "",
                ),
                stated(true, warm_open, "null", "null"),
            ),
            (
                None,
                status(
                    &format!("{},{first}", fill.join(",")),
                    "100.9:Published",
                    "",
                ),
                stated(true, warm_open, "null", "null"),
            ),
            // A control states no first hit, whatever the status holds.
            (
                Some("control"),
                status(&warm, two, &format!(" first_hit_us=1500{same}")),
                stated(true, warm_open, "null", "null"),
            ),
            (
                Some("control"),
                status(&warm, two, &restarted),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                None,
                status(&warm, two, &taken),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("restart"),
                status(&warm, two, &same),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("takeover"),
                status(&warm, two, &restarted),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("restart"),
                status(&warm, two, ""),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("takeover"),
                status(&warm, two, &taken.replace("101.9:", "102.9:")),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("restart"),
                status(&warm, two, &session((0, &was, "1.2"), (0, &new, "1.2"))),
                stated(false, warm_open, "\"check:tenure\"", "null"),
            ),
            (
                Some("restart"),
                status(&warm, two, &session((0, &was, "1.4"), (0, &new, "1.2"))),
                stated(false, warm_open, "\"check:tenure\"", "null"),
            ),
            (
                Some("takeover"),
                status(&warm, two, &session((0, &was, "1.2"), (1, &new, "1.2"))),
                stated(false, warm_open, "\"check:tenure\"", "null"),
            ),
            (
                Some("takeover"),
                status(&warm, two, &session((0, &was, "2.2"), (1, &new, "1.4"))),
                stated(false, warm_open, "\"check:tenure\"", "null"),
            ),
            (
                Some("restart"),
                status(
                    &format!("{},{first}", fill.join(",")),
                    "100.9:Published",
                    "",
                ),
                stated(false, warm_open, "\"check:put\"", "null"),
            ),
            (
                Some("restart"),
                status(
                    &format!("{missed},100.9:Missing:-,101.9:Missing:-"),
                    two,
                    &restarted,
                ),
                stated(false, cold_open, "\"check:get\"", "null"),
            ),
            (
                Some("restart"),
                status(&warm.replacen(&first, &flipped, 1), two, &restarted),
                stated(false, warm_open, "\"check:get\"", "null"),
            ),
            (
                Some("control"),
                status(
                    &format!("{missed},{first}").replacen("1.7:Missing:-", &fill[0], 1),
                    "100.9:Published",
                    "",
                ),
                stated(false, cold_open, "\"check:get\"", "null"),
            ),
            (
                Some("control"),
                status(refused, "100.9:Published", ""),
                stated(false, "\"refused\"", "\"check:get\"", "null"),
            ),
            (
                Some("restart"),
                status(&cold, two, &format!(" first_hit_us=soon{restarted}")),
                stated(false, "null", "\"check:status\"", "null"),
            ),
            // One place put ahead of the change and again behind it stands twice in the walk: its object reads whole at both places, or the check fails.
            (
                Some("restart"),
                status(
                    &format!("{},{first},{first}", fill.join(",")),
                    "100.9:Published,100.9:Published",
                    &restarted.replace("101.9:", "100.9:"),
                ),
                stated(true, warm_open, "null", "null"),
            ),
            (
                Some("restart"),
                status(
                    &format!("{},100.9:Missing:-,{first}", fill.join(",")),
                    "100.9:Published,100.9:Published",
                    &restarted.replace("101.9:", "100.9:"),
                ),
                stated(false, warm_open, "\"check:get\"", "null"),
            ),
            // A control over two endpoints that were read and differ, whatever was read of their sessions; and over one endpoint with no session read.
            (
                Some("control"),
                status(&warm, two, &session((0, "-", "-"), (1, "-", "-"))),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("control"),
                status(&warm, two, &session((0, &was, "1.2"), (1, "-", "-"))),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("control"),
                status(&warm, two, &session((0, "-", "-"), (0, "-", "-"))),
                stated(true, warm_open, "null", "null"),
            ),
            // A restart that another endpoint decided; a control over two owners that differ in their tenure alone; and a takeover by an endpoint whose session bears the boot nonce of before the act.
            (
                Some("restart"),
                status(&warm, two, &taken),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("control"),
                status(&warm, two, &session((0, &was, "1.2"), (0, &was, "2.2"))),
                stated(false, warm_open, "\"check:session\"", "null"),
            ),
            (
                Some("takeover"),
                status(&warm, two, &session((0, &was, "1.2"), (1, &was, "2.2"))),
                stated(true, warm_open, "null", "null"),
            ),
        ];
        let words = [
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "2",
            "--threads",
            "4",
            "--gets",
            "100",
        ];
        for (arm, status, line) in &rows {
            let scripted = service(&dir, &[status.as_str()]);
            let armed: Vec<&str> = (words.into_iter())
                .chain(arm.iter().flat_map(|arm| ["--arm", *arm]))
                .collect();
            let output = word(&dir, &armed);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{arm:?}: {stderr}");
            let printed = String::from_utf8_lossy(&output.stdout);
            assert_eq!(printed, *line, "{arm:?} over {status}");
            assert_eq!(scripted.join().unwrap(), ["status\n"]);
            fs::remove_file(dir.join("requests")).unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// A word and `check requests` reach no listener through a link at `requests`: the entry is held to the rule of owner and no link is followed, so the word exits 1 with a line that names the entry, the check prints `check:status`, and the listener behind the link receives the one line of the word that names its own directory.
    ///
    /// The case rejects a connect by the entry's name, which hands the word's line, a `loaded-stop` among them, to whatever listens behind the link, and the check's verdict to that listener's reply.
    #[test]
    fn a_word_and_a_check_of_requests_reach_no_listener_through_a_link_at_requests() {
        let (dir, other) = (scratch("linked-words"), scratch("linked-words-other"));
        let scripted = service(&other, &["ok"]);
        std::os::unix::fs::symlink(other.join("requests"), dir.join("requests")).unwrap();
        let linked = word(&dir, &["status"]);
        let stderr = String::from_utf8_lossy(&linked.stderr);
        assert_eq!(linked.status.code(), Some(1), "{stderr}");
        assert!(linked.stdout.is_empty());
        assert!(
            stderr.contains("requests") && stderr.contains("no socket"),
            "{stderr}"
        );
        let check = [
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "2",
            "--threads",
            "4",
            "--gets",
            "100",
        ];
        let checked = word(&dir, &check);
        assert_eq!(checked.status.code(), Some(0));
        let line = String::from_utf8_lossy(&checked.stdout);
        assert!(line.contains("\"check:status\""), "{line}");
        // The arm `control`, named, reaches as little and prints the same line.
        let named: Vec<&str> = check.into_iter().chain(["--arm", "control"]).collect();
        let named = word(&dir, &named);
        assert_eq!(named.status.code(), Some(0));
        assert_eq!(named.stdout, checked.stdout);
        // The listener's one reply goes to the word that names its directory: neither call above reached it.
        let own = word(&other, &["status"]);
        assert_eq!(own.status.code(), Some(0));
        assert_eq!(own.stdout, b"ok\n");
        assert_eq!(scripted.join().unwrap(), ["status\n"]);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other);
    }

    /// A request word and `check requests` whose standard output refuses their line exit 1 and say so on the error stream, as `check` does: descriptor 1 is open for reading alone, and a write to it fails as a write to a bad descriptor. The case rejects a step that takes such a write as done and exits 0 with no line.
    #[test]
    fn a_word_and_a_check_of_requests_whose_standard_output_takes_no_write_exit_one() {
        let dir = scratch("unwritten-words");
        let check = [
            "check",
            "requests",
            "--seed",
            "7",
            "--cycle",
            "2",
            "--threads",
            "4",
            "--gets",
            "100",
        ];
        // The arm `control`, named, ends as the check that names no arm.
        let named: Vec<&str> = check.into_iter().chain(["--arm", "control"]).collect();
        for words in [&["status"][..], &check[..], &named[..]] {
            let scripted = service(&dir, &["ok"]);
            let step = words.iter().take_while(|word| !word.starts_with("--"));
            let mut line: Vec<&OsStr> = step.map(OsStr::new).collect();
            let rest = words[line.len()..].iter().map(OsStr::new);
            line.extend(
                ["--state".as_ref(), dir.as_os_str()]
                    .into_iter()
                    .chain(rest),
            );
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(&line)
                .stdin(Stdio::null())
                .stdout(fs::File::open("/dev/null").unwrap());
            let output = ran(&mut command);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{words:?}: {stderr}");
            assert!(stderr.contains("standard output: "), "{words:?}: {stderr}");
            assert_eq!(scripted.join().unwrap(), ["status\n"]);
            fs::remove_file(dir.join("requests")).unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

/// `stop` exits 0 only if `first` and `second` in `end` match the values
/// in the `ready` record read before the stop command ran.
#[test]
fn stop_holds_the_end_record_to_the_two_counts_of_the_ready_record_it_found() {
    let root = scratch("stop-counts");
    let dir = root.join("state");
    fs::create_dir(&dir).unwrap();
    mode(&dir, 0o700);
    let (ready, end, planted) = (dir.join("ready"), dir.join("end"), root.join("planted"));
    let (ten, six) = ("2048kB:10,1048576kB:0", "2048kB:6,1048576kB:0");
    let (seven, five) = ("2048kB:7,1048576kB:0", "2048kB:5,1048576kB:0");
    end_record(&planted, ("serve", A), [ten, six, ten], "none", true);
    let stop = |words: &[&OsStr]| {
        let head = [
            "stop".as_ref(),
            "--state".as_ref(),
            dir.as_os_str(),
            "--".as_ref(),
        ];
        let line: Vec<&OsStr> = head.into_iter().chain(words.iter().copied()).collect();
        let output = client(&line);
        assert!(output.stdout.is_empty());
        assert!(end.exists(), "the stop command ran");
        fs::remove_file(&end).unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), said)
    };
    let stopped = |first: &str, second: &str| {
        written(&ready, &ready_text(A, first, second));
        stop(&["cp".as_ref(), planted.as_os_str(), end.as_os_str()])
    };
    let (status, said) = stopped(ten, six);
    assert_eq!(status, Some(0), "the control: {said}");
    for (first, second) in [(seven, six), (ten, five), ("unread", six)] {
        let (status, said) = stopped(first, second);
        assert_eq!(status, Some(1), "first={first} second={second}: {said}");
        let other = format!(
            "kestrike-client: the ready and end records of run={A} disagree on their counts: the end record holds first={ten} second={six}, and the ready record held first={first} second={second}\n"
        );
        assert_eq!(said, other, "first={first} second={second}");
    }
    let shell = |script: &'static str, files: &[&Path]| {
        let words = ["sh", "-c", script, "sh"].into_iter().map(OsStr::new);
        let files = files.iter().map(|file| file.as_os_str());
        stop(&words.chain(files).collect::<Vec<_>>())
    };
    // `stop` reports the original `first` mismatch even though the same-run replacement matches `end`.
    let (replacement, replaced) = (root.join("replacement"), ready_text(A, ten, six));
    written(&replacement, &replaced);
    written(&ready, &ready_text(A, seven, six));
    let replace = "cp \"$1\" \"$2\" && cp \"$3\" \"$4\"";
    let (status, said) = shell(replace, &[&replacement, &ready, &planted, &end]);
    assert_eq!(fs::read_to_string(&ready).unwrap(), replaced);
    assert_eq!(status, Some(1), "a replaced ready record: {said}");
    let original = format!(
        "kestrike-client: the ready and end records of run={A} disagree on their counts: the end record holds first={ten} second={six}, and the ready record held first={seven} second={six}\n"
    );
    assert_eq!(said, original, "a replaced ready record");
    // `stop` exits 0 for an `end` that matches the `ready` record its command removed.
    written(&ready, &replaced);
    let remove = "rm \"$1\" && cp \"$2\" \"$3\"";
    let (status, said) = shell(remove, &[&ready, &planted, &end]);
    assert!(!ready.exists(), "the stop command removed the ready record");
    assert_eq!(status, Some(0), "a removed ready record: {said}");
    let _ = fs::remove_dir_all(&root);
}

/// `check` exits 0 after writing `RESULT` to standard output even when
/// standard error is full. It waits two seconds for the diagnostic write
/// and exits at least two but less than four seconds after spawn.
/// When standard output also rejects `RESULT`, `check` exits 1 and both diagnostics share that one wait.
#[test]
fn a_check_whose_error_stream_takes_no_byte_still_ends_by_its_line() {
    use std::io::Read;
    let root = scratch("check-unheard");
    let (absent, empty) = (root.join("absent"), root.join("state"));
    fs::create_dir(&empty).unwrap();
    mode(&empty, 0o700);
    let unjudged = match host_count() {
        Some(_) => result(false, "\"check:record\""),
        None => result(false, "\"check:count\""),
    };
    let unwritable = || Stdio::from(fs::File::open("/dev/null").unwrap());
    let mut control = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
    control
        .env_clear()
        .args(["check".as_ref(), "--state".as_ref(), absent.as_os_str()])
        .stdin(Stdio::null())
        .stdout(unwritable());
    let control = ran(&mut control);
    let said = String::from_utf8_lossy(&control.stderr);
    assert_eq!(control.status.code(), Some(1), "the control: {said}");
    let refused = format!(
        "kestrike-client: check:state: --state: {absent:?} names no entry; no record was read\n"
    );
    let unwritten = said.strip_prefix(&refused).unwrap_or_default();
    assert!(
        unwritten.starts_with("kestrike-client: standard output: ")
            && unwritten.lines().count() == 1,
        "the control's two diagnostics: {said}"
    );
    for (state, piped, line) in [
        (&absent, true, result(false, "\"check:state\"")),
        (&empty, true, unjudged),
        (&absent, false, String::new()),
    ] {
        let (mut reader, writer) = full_pipe();
        let (ended, output, waited) = alone(|| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(["check".as_ref(), "--state".as_ref(), state.as_os_str()])
                .stdin(Stdio::null())
                .stdout(if piped { Stdio::piped() } else { unwritable() })
                .stderr(writer);
            let began = now();
            let check = Started::spawn(&mut command);
            // The command holds a copy of the pipe's write end. Dropping it leaves the child as the only writer, so the read below ends when the child exits.
            drop(command);
            let (ended, output) = ended_or_killed(check);
            (ended, output, began.elapsed())
        });
        let status = ended.and_then(|ended| ended.code());
        let expected = i32::from(!piped);
        assert_eq!(
            status,
            Some(expected),
            "{state:?}: the check inside the bound"
        );
        held_to(STREAM_WAIT, waited);
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{state:?}");
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
    }
    let _ = fs::remove_dir_all(&root);
}

/// The words of a `stop` for the state directory `state`, with `program` as the words behind `--`.
fn stop_words<'a>(state: &'a OsStr, program: &[&'a OsStr]) -> Vec<&'a OsStr> {
    let head = ["stop".as_ref(), "--state".as_ref(), state, "--".as_ref()];
    head.into_iter().chain(program.iter().copied()).collect()
}

/// The words of `step`, a request word or `check requests`, for the state directory `state`, with `rest` behind them.
fn asking_words<'a>(step: &[&'a str], state: &'a OsStr, rest: &[&'a str]) -> Vec<&'a OsStr> {
    let step = step.iter().copied().map(OsStr::new);
    let rest = rest.iter().copied().map(OsStr::new);
    step.chain(["--state".as_ref(), state])
        .chain(rest)
        .collect()
}

/// The words of a `check requests` behind its state directory.
const CHECKED_REQUESTS: [&str; 8] = [
    "--seed",
    "7",
    "--cycle",
    "2",
    "--threads",
    "4",
    "--gets",
    "100",
];

/// The `RESULT` line of a `check requests` that read no status.
const NO_STATUS: &str = "RESULT {\"ok\": false, \"open\": null, \"reason_code\": \"check:status\", \"format_version\": null, \"first_hit_ms\": null, \"refill_s\": null}\n";

/// `stop`, a request word and `check requests` end by their status over an
/// error stream that takes no byte. Each hands the lines of its end over
/// once and waits two seconds for them, so it exits at least two but less
/// than four seconds after its spawn, at the status its work decided, and
/// no byte of a line enters the pipe. The rows: a `stop` with no start up,
/// whose words run and which ends at 1; a `stop` whose state directory is
/// refused and whose words end at 1, whose two lines share the one wait;
/// the word `status` with no service, at 1 with no line on standard
/// output; a `check requests` with no service, at 0 with its `RESULT`
/// line; and a `check requests` with no service whose standard output is
/// open for reading alone, at 1, whose two lines share the one wait.
///
/// The case rejects a step that writes a line on the thread that decides
/// its status, which this case's own kill ends with no status, and a
/// `stop` or a `check requests` that waits once for each of its two
/// lines, which exits four seconds or more after its spawn. The time is
/// the case's own reading around the child ([`held_to`]): a discriminator
/// that hangs on the machine's schedule, and no proof of a bound. The
/// mark of the first row shows that the words of that `stop` ran, and not
/// where they ran against its wait: the built program gives no seam at
/// the hand-over of its lines.
#[test]
fn a_stop_a_word_and_a_check_of_requests_whose_error_stream_takes_no_byte_end_by_their_status() {
    use std::io::Read;
    let root = scratch("steps-unheard");
    let (absent, state, ran) = (root.join("absent"), root.join("state"), root.join("ran"));
    fs::create_dir(&state).unwrap();
    mode(&state, 0o700);
    let (absent, state) = (absent.as_os_str(), state.as_os_str());
    let check = || asking_words(&["check", "requests"], state, &CHECKED_REQUESTS);
    for (step, piped, status, line) in [
        (
            stop_words(state, &["touch".as_ref(), ran.as_os_str()]),
            true,
            1,
            "",
        ),
        (stop_words(absent, &["false".as_ref()]), true, 1, ""),
        (asking_words(&["status"], state, &[]), true, 1, ""),
        (check(), true, 0, NO_STATUS),
        (check(), false, 1, ""),
    ] {
        let (mut reader, writer) = full_pipe();
        let (ended, output, waited) = alone(|| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(&step)
                .stdin(Stdio::null())
                .stdout(match piped {
                    true => Stdio::piped(),
                    false => Stdio::from(fs::File::open("/dev/null").unwrap()),
                })
                .stderr(writer);
            let began = now();
            let child = Started::spawn(&mut command);
            // The command holds a copy of the pipe's write end. Dropping it leaves the child as the only writer, so the read below ends when the child exits.
            drop(command);
            let (ended, output) = ended_or_killed(child);
            (ended, output, began.elapsed())
        });
        let code = ended.and_then(|ended| ended.code());
        assert_eq!(code, Some(status), "{step:?}: the step inside the bound");
        held_to(STREAM_WAIT, waited);
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{step:?}");
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        assert!(
            taken.iter().all(|byte| *byte == b'.'),
            "{step:?}: the pipe's fill"
        );
    }
    assert!(ran.exists(), "the stop's words ran");
    let _ = fs::remove_dir_all(&root);
}

/// The lines of `stop`, of a request word and of `check requests` on an
/// error stream that is read: each whole, behind the program's name, and
/// two lines of one end in their order. Each text is written out here:
/// the refusal of a state directory that does not stand, the sentence of
/// each end of `stop`, the system's words for an entry that does not stand
/// and for a descriptor that takes no write, and the path of the socket as
/// the program names it.
///
/// The rows: a `stop` with no start up; a `stop` whose state directory is
/// refused, with words that end at 0, with words that end at 1 and with
/// words that do not run, the line of the directory ahead of the line of
/// the words; the word `status` with no service; and a `check requests`
/// with no service, with standard output piped and with standard output
/// open for reading alone, the line of the unread status ahead of the line
/// of the refused write.
///
/// The case rejects a step that writes the two lines of one end in the
/// other order, one that keeps the line of the directory back where the
/// words failed, and one whose line lacks the program's name or its line
/// feed.
#[test]
fn a_stop_a_word_and_a_check_of_requests_write_each_line_whole_and_in_its_order() {
    let root = scratch("steps-heard");
    let (absent, state, none) = (root.join("absent"), root.join("state"), root.join("none"));
    fs::create_dir(&state).unwrap();
    mode(&state, 0o700);
    let unheld = format!("kestrike-client: --state: {absent:?} names no entry\n");
    let unbound = "kestrike-client: no whole ready record stood ahead of the stop's words: the end record behind them is bound to no start\n";
    let ended = "kestrike-client: the stop's words ended at exit status: 1\n";
    let unrun =
        "kestrike-client: the stop's words did not run: No such file or directory (os error 2)\n";
    let socket = state.join("requests");
    let unreached =
        format!("kestrike-client: {socket:?}: No such file or directory (os error 2)\n");
    let unwritten = "kestrike-client: standard output: Bad file descriptor (os error 9)\n";
    let (absent, state) = (absent.as_os_str(), state.as_os_str());
    // Each row: the step's words, whether standard output is piped or open for reading alone, and the status, the standard output and the error stream's lines it ends with.
    let ends = |step: Vec<&OsStr>, piped: bool, status: i32, line: &str, said: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command.env_clear().args(&step).stdin(Stdio::null());
        if !piped {
            command.stdout(fs::File::open("/dev/null").unwrap());
        }
        let output = ran(&mut command);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{step:?}: {stderr}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{step:?}");
        assert_eq!(stderr, said.concat(), "{step:?}");
    };
    let (yes, no): (&OsStr, &OsStr) = ("true".as_ref(), "false".as_ref());
    ends(stop_words(state, &[yes]), true, 1, "", &[unbound]);
    ends(stop_words(absent, &[yes]), true, 1, "", &[&unheld]);
    ends(stop_words(absent, &[no]), true, 1, "", &[&unheld, ended]);
    let absent_program = stop_words(absent, &[none.as_os_str()]);
    ends(absent_program, true, 1, "", &[&unheld, unrun]);
    let status = asking_words(&["status"], state, &[]);
    ends(status, true, 1, "", &[&unreached]);
    let check = || asking_words(&["check", "requests"], state, &CHECKED_REQUESTS);
    ends(check(), true, 0, NO_STATUS, &[&unreached]);
    ends(check(), false, 1, "", &[&unreached, unwritten]);
    let _ = fs::remove_dir_all(&root);
}

/// Has `command`'s child start with SIGXFSZ, SIGPIPE and SIGTTOU each at `action` and each masked by `how`,
/// set between its fork and its exec, so a case knows the start it gives a step.
fn write_signals_as(
    command: &mut Command,
    action: libc::sighandler_t,
    how: libc::c_int,
) -> &mut Command {
    use std::os::unix::process::CommandExt;
    let prepared = move || {
        // SAFETY: `sigemptyset` initializes `three` before `sigaddset` adds each signal. `signal` and `sigprocmask` change only those signals' dispositions and mask in the calling process. `sigprocmask` accepts a null old-mask pointer.
        let done = unsafe {
            let mut three: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut three);
            [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU]
                .into_iter()
                .all(|signal| {
                    libc::sigaddset(&raw mut three, signal) == 0
                        && libc::signal(signal, action) != libc::SIG_ERR
                })
                && libc::sigprocmask(how, &raw const three, std::ptr::null_mut()) == 0
        };
        done.then_some(()).ok_or_else(std::io::Error::last_os_error)
    };
    // SAFETY: `pre_exec` requires async-signal-safe code in the child when the parent has several threads. Between `fork` and `exec`, the closure uses only stack-local storage and async-signal-safe operations. `sigemptyset`, `sigaddset`, `signal`, and `sigprocmask` are async-signal-safe; `last_os_error` reads only `errno`.
    unsafe { command.pre_exec(prepared) }
}

/// What the words of a `stop` start with, read inside them: the words are `cp /proc/self/status FILE`, so the
/// file holds the mask and the ignored signals of the very process `stop` started. The two starts of the
/// `stop` are set between fork and exec: SIGXFSZ, SIGPIPE and SIGTTOU at their default and unblocked, and
/// the three ignored and blocked. The control runs the same `cp` with no `stop` between and reads each start
/// as it was given.
///
/// Inside the words each of the three is blocked exactly where the `stop` was started with it blocked, and
/// SIGXFSZ and SIGTTOU are ignored exactly where it was started with them ignored: `stop` changes neither
/// its thread's mask nor a disposition ahead of its words. SIGPIPE is at its default there from both
/// starts: the standard library's `Command` puts it back for every program it starts.
///
/// The case rejects a `stop` that ignores one of the three for the whole process ahead of its words, whose
/// words read that signal ignored from the first start, and one that blocks one of them on its thread ahead
/// of its words, whose words read it blocked from the first start.
#[test]
fn the_words_of_a_stop_start_with_the_mask_and_the_ignored_signals_of_its_start_and_the_pipe_signal_at_its_default()
 {
    let root = scratch("stop-signals");
    let (state, shown) = (root.join("state"), root.join("shown"));
    fs::create_dir(&state).unwrap();
    mode(&state, 0o700);
    // Whether SIGXFSZ, SIGPIPE and SIGTTOU stand in the mask that `field` of the shown status names.
    let listed = |field: &str| {
        let status = fs::read_to_string(&shown).unwrap();
        let mask = status.lines().find_map(|line| line.strip_prefix(field));
        let mask = u64::from_str_radix(mask.expect(field).trim(), 16).unwrap();
        [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU].map(|signal| mask & (1 << (signal - 1)) != 0)
    };
    let copy: [&OsStr; 3] = [
        "cp".as_ref(),
        "/proc/self/status".as_ref(),
        shown.as_os_str(),
    ];
    let none = [false; 3];
    for (action, how, given, ignored) in [
        (libc::SIG_DFL, libc::SIG_UNBLOCK, none, none),
        (
            libc::SIG_IGN,
            libc::SIG_BLOCK,
            [true; 3],
            [true, false, true],
        ),
    ] {
        let mut control = Command::new(copy[0]);
        control.env_clear().args(&copy[1..]).stdin(Stdio::null());
        let control = ran(write_signals_as(&mut control, action, how));
        assert!(control.status.success(), "the control: {control:?}");
        assert_eq!(
            [listed("SigIgn:"), listed("SigBlk:")],
            [given, given],
            "the control: the start as it was given, ignored and blocked"
        );
        fs::remove_file(&shown).unwrap();
        let mut stop = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        stop.env_clear()
            .args(stop_words(state.as_os_str(), &copy))
            .stdin(Stdio::null());
        let stop = ran(write_signals_as(&mut stop, action, how));
        assert_eq!(stop.status.code(), Some(1), "no start is up: {stop:?}");
        assert_eq!(
            listed("SigBlk:"),
            given,
            "the words' mask, from a start that had the three blocked: {given:?}"
        );
        assert_eq!(
            listed("SigIgn:"),
            ignored,
            "the words' ignored signals, from a start that had the three ignored: {given:?}"
        );
        fs::remove_file(&shown).unwrap();
    }
    let _ = fs::remove_dir_all(&root);
}

/// Has `command`'s child start at the account's limit of processes: a soft limit of zero, set between its
/// fork and its exec. Under it the kernel starts no thread and no child for the process of an account that is
/// not root's and holds no capability over the limit.
fn at_the_process_limit(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    let capped = || {
        // SAFETY: `held` is writable storage for one `rlimit`, which `getrlimit` fills before `setrlimit` reads the changed copy.
        let done = unsafe {
            let mut held: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_NPROC, &raw mut held) == 0 && {
                held.rlim_cur = 0;
                libc::setrlimit(libc::RLIMIT_NPROC, &raw const held) == 0
            }
        };
        done.then_some(()).ok_or_else(std::io::Error::last_os_error)
    };
    // SAFETY: Between fork and exec, `capped` makes system calls on its own stack, takes no lock and allocates nothing: glibc documents `getrlimit` and `setrlimit` as AS-Safe, and `last_os_error` reads `errno` alone.
    unsafe { command.pre_exec(capped) }
}

/// A `stop` at the account's limit of processes can start neither its words nor the helper of its lines: no
/// thread has its line. It writes the line itself, behind one poll of the error stream. Over an error stream
/// that is read, the `stop` ends at 1 with the one line that its words did not run. Over a pipe with room for
/// no byte, it ends at 1 at least two but less than four seconds after its spawn, by the case's own reading
/// around the child ([`held_to`]), and no byte of a line enters the pipe.
///
/// The third and the fourth row hold the one write to `PIPE_BUF` bytes, over a pipe with one page free and no
/// reader. The state directory of the third row's `stop` does not stand, under a path so long that its line
/// and the line on the words pass `PIPE_BUF` bytes together and its own line does not; the control reads
/// that line from a `stop` under no limit whose words end at 0. The `stop` at the limit ends at 1, and the
/// line on the words stands behind the pipe's fill, whole and alone: the line of the directory, which
/// stands ahead of it, goes from the front so that the rest fits. The fourth row runs the word `status`
/// under a longer path, whose one line passes `PIPE_BUF` bytes by itself; the control reads it under no
/// limit. The word at the limit ends at 1, and behind the fill stand the line's first `PIPE_BUF` less one
/// bytes and a line feed.
///
/// The case rejects a `stop` that drops the line where its helper cannot start, which leaves the read stream
/// empty; one that writes it with no poll ahead, which this case's own kill ends with no status over the
/// full pipe; one that cuts its two lines behind the line of the directory, which alone reads as a `stop`
/// whose words ended at 0; one that writes both lines of the third row in one write, which waits on the
/// pipe for what the free page did not take until that kill, and on a host with larger pages leaves both
/// lines in the pipe; and a word that writes nothing of a line that is too long. The system's words for
/// the refused start differ between C libraries, so the line on the words is held to its sentence and not
/// to those words. Root's processes stand under no such limit: for root the body cannot run, and the case
/// says so in the tree's form.
#[test]
fn a_stop_that_cannot_start_the_helper_of_its_lines_writes_its_line_itself_behind_one_poll() {
    use std::io::Read;
    if user() == 0 {
        return format_set_word::not_run(
            "the account's limit of processes holds no process of root's, so a stop of root's starts its helper",
        );
    }
    let root = scratch("stop-unhelped");
    let state = root.join("state");
    fs::create_dir(&state).unwrap();
    mode(&state, 0o700);
    let words = stop_words(state.as_os_str(), &["true".as_ref()]);
    let step = |words: &[&OsStr]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
        command.env_clear().args(words).stdin(Stdio::null());
        command
    };
    let sentence = "kestrike-client: the stop's words did not run: ";
    let heard = ran(at_the_process_limit(&mut step(&words)));
    let said = String::from_utf8_lossy(&heard.stderr);
    assert_eq!(
        heard.status.code(),
        Some(1),
        "a stream that is read: {said}"
    );
    assert!(
        said.starts_with(sentence) && said.ends_with('\n') && said.lines().count() == 1,
        "the one line of a stop whose words the limit refused: {said:?}"
    );
    let (mut reader, writer) = full_pipe();
    let (ended, waited) = alone(|| {
        let mut command = step(&words);
        command.stdout(Stdio::piped()).stderr(writer);
        let began = now();
        let child = Started::spawn(at_the_process_limit(&mut command));
        // The command holds a copy of the pipe's write end. Dropping it leaves the child as the only writer, so the read below ends when the child exits.
        drop(command);
        let (ended, _) = ended_or_killed(child);
        (ended, began.elapsed())
    });
    let code = ended.and_then(|ended| ended.code());
    assert_eq!(code, Some(1), "a full pipe: the stop inside the bound");
    held_to(STREAM_WAIT, waited);
    let mut taken = Vec::new();
    reader.read_to_end(&mut taken).unwrap();
    assert!(taken.iter().all(|byte| *byte == b'.'), "the pipe's fill");
    // A path that does not stand, so long that its line ends within eight bytes of `PIPE_BUF`.
    let line = |far: &Path| format!("kestrike-client: --state: {far:?} names no entry\n");
    let mut far = root.clone();
    while line(&far).len() < libc::PIPE_BUF - 8 {
        let left = libc::PIPE_BUF - 8 - line(&far).len();
        far.push("x".repeat(left.saturating_sub(1).clamp(1, 200)));
    }
    let words = stop_words(far.as_os_str(), &["true".as_ref()]);
    let control = ran(&mut step(&words));
    let unheld = String::from_utf8_lossy(&control.stderr);
    assert_eq!(control.status.code(), Some(1), "the control: {unheld}");
    assert_eq!(unheld, line(&far), "the control: the line of the directory");
    assert!(
        unheld.len() <= libc::PIPE_BUF && unheld.len() + sentence.len() > libc::PIPE_BUF,
        "the premise: the line of the directory fits one write, and the two lines do not: {} bytes",
        unheld.len()
    );
    // The status of a step at the limit over a pipe with one page free and no reader, and what it left behind the pipe's fill.
    let left = |words: &[&OsStr]| {
        let (mut reader, writer) = pipe_with_a_page_free();
        let ended = alone(|| {
            let mut command = step(words);
            command.stdout(Stdio::piped()).stderr(writer);
            let child = Started::spawn(at_the_process_limit(&mut command));
            // The command holds a copy of the pipe's write end. Dropping it leaves the child as the only writer, so the read below ends when the child exits.
            drop(command);
            ended_or_killed(child).0
        });
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        let fill = taken.iter().take_while(|byte| **byte == b'.').count();
        (ended.and_then(|ended| ended.code()), taken.split_off(fill))
    };
    let (code, said) = left(&words);
    let said = String::from_utf8_lossy(&said);
    assert_eq!(code, Some(1), "two lines that pass the bound: the status");
    assert!(
        said.starts_with(sentence) && said.ends_with('\n') && said.lines().count() == 1,
        "two lines that pass the bound: the line on the words, alone behind the pipe's fill: {said:?}"
    );
    // A longer path: the one line of a request word under it passes `PIPE_BUF` bytes by itself.
    far.push("y".repeat(24));
    let words = asking_words(&["status"], far.as_os_str(), &[]);
    let control = ran(&mut step(&words));
    let long = control.stderr;
    assert_eq!(control.status.code(), Some(1), "the control of the word");
    assert!(
        long.len() > libc::PIPE_BUF
            && long.iter().position(|byte| *byte == b'\n') == Some(long.len() - 1),
        "the premise: the word's one line passes the bound: {} bytes",
        long.len()
    );
    let (code, said) = left(&words);
    assert_eq!(code, Some(1), "one line that passes the bound: the status");
    let short = [&long[..libc::PIPE_BUF - 1], b"\n"].concat();
    assert_eq!(
        String::from_utf8_lossy(&said),
        String::from_utf8_lossy(&short),
        "one line that passes the bound: its start, with a line feed as its last byte"
    );
    let _ = fs::remove_dir_all(&root);
}

/// The kernel's page size, which is the size of each buffer of a pipe.
fn page() -> usize {
    // SAFETY: `sysconf` reads one constant of the system.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap()
}

/// A pipe with one page free and every other page full: its read end, and its write end, which waits on a
/// write as [`full_pipe`]'s does. The pipe reads ready for a write, takes one of at most `PIPE_BUF` bytes
/// whole, and takes no byte behind that page until its reader frees another.
fn pipe_with_a_page_free() -> (fs::File, fs::File) {
    use std::io::Read;
    let (mut reader, writer) = full_pipe();
    // The oldest page leaves the pipe whole.
    reader.read_exact(&mut vec![0; page()]).unwrap();
    (reader, writer)
}

/// A pipe with room for `room` bytes in its last page and for no byte more: its read end, and its write end,
/// which waits on a write as [`full_pipe`]'s does. Every page of the pipe is in use, so a write of at most
/// `room` bytes joins the last page, and a longer one of at most a page waits, whole, for a page the reader
/// frees.
fn pipe_with_room(room: usize) -> (fs::File, fs::File) {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let (reader, writer) = pipe_with_a_page_free();
    let page = page();
    assert!(room > 0 && room < page, "{room} bytes of a page of {page}");
    // A write of one piece, which joins no full page, takes the free page.
    let path = format!("/proc/self/fd/{}", writer.as_raw_fd());
    let mut filler = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap();
    let piece = vec![b'.'; page - room];
    assert_eq!(filler.write(&piece).ok(), Some(piece.len()));
    (reader, writer)
}

/// The two lines of a `stop` whose state directory is refused and whose words end at 1 go out together. The
/// control: over a pipe with room for both lines and no byte more, the `stop` ends at 1 and both stand
/// behind the pipe's fill, whole and in their order. Over a pipe with room for the first line and not for
/// the second, the `stop` ends at 1 and no byte of a line enters the pipe.
///
/// The case rejects a `stop` that writes its lines one by one: the line of the directory then stands alone
/// in the second pipe, which reads as the end of a `stop` whose words ended at 0.
#[test]
fn the_two_lines_of_a_stop_enter_a_pipe_together_or_not_at_all() {
    use std::io::Read;
    let root = scratch("stop-together");
    let absent = root.join("absent");
    let unheld = format!("kestrike-client: --state: {absent:?} names no entry\n");
    let both = format!("{unheld}kestrike-client: the stop's words ended at exit status: 1\n");
    let words = stop_words(absent.as_os_str(), &["false".as_ref()]);
    for (room, lines) in [(both.len(), both.as_str()), (unheld.len(), "")] {
        let (mut reader, writer) = pipe_with_room(room);
        let ended = alone(|| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-client"));
            command
                .env_clear()
                .args(&words)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(writer);
            let child = Started::spawn(&mut command);
            // The command holds a copy of the pipe's write end. Dropping it leaves the child as the only writer, so the read below ends when the child exits.
            drop(command);
            ended_or_killed(child).0
        });
        let code = ended.and_then(|ended| ended.code());
        assert_eq!(code, Some(1), "room for {room} bytes: the stop's status");
        let mut taken = Vec::new();
        reader.read_to_end(&mut taken).unwrap();
        let fill = taken.iter().take_while(|byte| **byte == b'.').count();
        assert_eq!(
            String::from_utf8_lossy(&taken[fill..]),
            lines,
            "room for {room} bytes: the lines behind the pipe's fill"
        );
    }
    let _ = fs::remove_dir_all(&root);
}
