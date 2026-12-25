use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::chaos_checks::{GAMEDAY_RUN, HOST_STOP_CASES, HOST_STOP_RUN};
use super::push::{
    Fixture, LIMIT, ROW_LOCK, Tool, alive, directory, filled, finished, group_ended, masked,
    process_id, signal, waited,
};
use super::row_place::{INPUT, entries, own, real, row};
use crate::restart::{executable, shell_token, shell_word, started_by_shell};

const WAITING: &str = "waiting for the lock";

struct Errors {
    bytes: Arc<Mutex<Vec<u8>>>,
    reader: std::thread::JoinHandle<()>,
}

impl Errors {
    fn text(&self) -> String {
        decoded(&self.bytes.lock().expect("the reader holds no lock"))
    }

    fn whole(&self) -> String {
        assert!(
            waited(|| self.reader.is_finished()),
            "the tool's standard error ends: {}",
            self.text()
        );
        self.text()
    }
}

fn decoded(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn the_tool_s_error_text_joins_a_character_that_two_reads_split() {
    let whole = "/tmp/caf\u{e9}: waiting".as_bytes();
    let at = whole
        .iter()
        .position(|byte| *byte == 0xc3)
        .expect("the text holds the character")
        + 1;
    let mut gathered = whole[..at].to_vec();
    assert!(
        decoded(&gathered).contains('\u{fffd}'),
        "the first read alone ends inside the character"
    );
    gathered.extend_from_slice(&whole[at..]);
    assert_eq!(decoded(&gathered), "/tmp/caf\u{e9}: waiting");
}

fn start(fx: &Fixture, top: &Path, input: &str) -> (Tool, Errors) {
    start_in(fx, &fx.repo, top, input)
}

fn start_in(fx: &Fixture, repository: &Path, top: &Path, input: &str) -> (Tool, Errors) {
    started(fx, repository, top, input, Stdio::null())
}

fn started(
    fx: &Fixture,
    repository: &Path,
    top: &Path,
    input: &str,
    output: impl Into<Stdio>,
) -> (Tool, Errors) {
    let mut command = fx.tool_at(top);
    command.current_dir(repository);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(output)
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    let mut stdin = child.stdin.take().expect("standard input is piped");
    let mut stderr = child.stderr.take().expect("standard error is piped");
    let tool = Tool::from(child);
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&bytes);
    let reader = std::thread::spawn(move || {
        let mut read = [0u8; 4096];
        loop {
            match stderr.read(&mut read) {
                Ok(0) | Err(_) => break,
                Ok(count) => shared
                    .lock()
                    .expect("the case holds no lock")
                    .extend_from_slice(&read[..count]),
            }
        }
    });
    stdin
        .write_all(input.as_bytes())
        .expect("the ref lines are written");
    (tool, Errors { bytes, reader })
}

fn locked(file: &File) -> bool {
    // SAFETY: `flock` takes an open descriptor and integer flags and touches no memory of the caller.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn released(file: File) -> File {
    // SAFETY: `flock` takes an open descriptor and integer flags and touches no memory of the caller.
    assert_eq!(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) }, 0);
    file
}

fn lock(fx: &Fixture) -> PathBuf {
    fx.top.join(ROW_LOCK)
}

fn opened(fx: &Fixture) -> File {
    directory(
        lock(fx).parent().expect("the lock stands in a directory"),
        0o755,
    );
    File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(lock(fx))
        .expect("the lock file opens")
}

fn running(pid: libc::pid_t) -> bool {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let state = stat
        .rsplit_once(") ")
        .and_then(|(_, rest)| rest.chars().next());
    alive(pid) && state.is_some_and(|state| state != 'Z')
}

fn marks(fx: &Fixture) -> usize {
    entries(&fx.temp)
        .iter()
        .filter(|name| name.starts_with("stub.log.unit."))
        .count()
}

struct Pair {
    tips: [String; 2],
    units: Vec<String>,
    errors: [String; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tops {
    One,
    Two,
    Shared,
}

fn pair(tops: Tops) -> Pair {
    let mut fx = Fixture::new();
    fx.set("STUB_BUILT", fx.temp.join("built"));
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let first = fx.commit(&[(INPUT, "{\"tip\": 1}\n")]);
    fx.git(&["checkout", "-q", "--detach", &held]);
    let second = fx.commit(&[(INPUT, "{\"tip\": 2}\n")]);
    let other = fx.temp.join("other");
    directory(&other, 0o700);
    if tops == Tops::Shared {
        let build = fx.temp.join("build");
        directory(&build, 0o755);
        for top in [&fx.top, &other] {
            directory(&top.join("target"), 0o755);
            symlink(&build, top.join("target/tools")).expect("the link is made");
        }
    }
    let one_lock = tops != Tops::Two;
    let tops = [
        fx.top.clone(),
        if tops == Tops::One {
            fx.top.clone()
        } else {
            other
        },
    ];
    let clone = fx.temp.join("clone");
    let repositories = if tops[0] != tops[1] && one_lock {
        fx.git(&["branch", "first", &first]);
        fx.git(&["branch", "second", &second]);
        let cloned = fx
            .command("git")
            .args(["clone", "-q", "--no-checkout", "--template="])
            .arg(&fx.repo)
            .arg(&clone)
            .stdin(Stdio::null())
            .output()
            .expect("git starts");
        assert!(
            cloned.status.success(),
            "{}",
            String::from_utf8_lossy(&cloned.stderr)
        );
        [fx.repo.clone(), clone.clone()]
    } else {
        [fx.repo.clone(), fx.repo.clone()]
    };
    let listed = |repository: &Path| {
        let listed = fx
            .command("git")
            .args(["worktree", "list", "--porcelain"])
            .current_dir(repository)
            .stdin(Stdio::null())
            .output()
            .expect("git starts");
        assert!(listed.status.success(), "git worktree list: {listed:?}");
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count()
    };
    let (a, first_errors) = start_in(
        &fx,
        &repositories[0],
        &tops[0],
        &Fixture::input(&[(&first, &held)]),
    );
    assert!(waited(|| marks(&fx) == 1), "the first push's cargo starts");
    let (b, second_errors) = start_in(
        &fx,
        &repositories[1],
        &tops[1],
        &Fixture::input(&[(&second, &held)]),
    );
    if one_lock {
        assert!(
            waited(|| second_errors.text().contains(WAITING)),
            "the second push waits for the lock: {}",
            second_errors.text()
        );
        assert_eq!(marks(&fx), 1, "one cargo runs while the lock is held");
        assert_eq!(
            fx.worktrees(),
            2,
            "the waiting push has added no worktree beside the first push's"
        );
        let standing = entries(&own(&fx));
        assert_eq!(standing.len(), 1, "{standing:?}");
        if tops[1] != tops[0] {
            let waiting = entries(&tops[1].join("target/pre-push.d"));
            assert_eq!(waiting, Vec::<String>::new());
            assert_eq!(
                listed(&repositories[1]),
                1,
                "the waiting push has added no worktree to its own repository"
            );
        }
        fs::write(fx.logged(".release"), "").expect("the first push's cargo is released");
    }
    let codes = [finished(a).code, finished(b).code];
    let errors = [first_errors.whole(), second_errors.whole()];
    assert_eq!(codes, [Some(0), Some(0)], "{errors:?}");
    assert_eq!(fx.worktrees(), 1);
    let units = fs::read_to_string(fx.logged(".units")).expect("the stand-in logs each unit");
    Pair {
        tips: [first, second],
        units: units.lines().map(str::to_owned).collect(),
        errors,
    }
}

#[test]
fn two_pushes_of_one_checkout_each_run_what_their_own_tip_built() {
    let Pair {
        tips: [first, second],
        units,
        errors,
    } = pair(Tops::One);
    assert_eq!(
        units,
        [format!("{first} {first}"), format!("{second} {second}")]
    );
    assert!(!errors[0].contains(WAITING), "{}", errors[0]);
    assert_eq!(errors[1].matches(WAITING).count(), 1, "{}", errors[1]);
    let Pair {
        tips,
        units,
        errors,
    } = pair(Tops::Two);
    assert_eq!(units.len(), 2, "{units:?}");
    let mixed: Vec<&String> = units
        .iter()
        .filter(|unit| {
            let (own, built) = unit.split_once(' ').expect("a unit names two tips");
            assert!(tips.iter().any(|tip| tip == built), "{unit}");
            own != built
        })
        .collect();
    assert_eq!(mixed.len(), 1, "{units:?}");
    assert!(
        !errors.iter().any(|text| text.contains(WAITING)),
        "{errors:?}"
    );
}

#[test]
fn two_checkouts_that_share_a_build_directory_take_one_lock() {
    let Pair {
        tips: [first, second],
        units,
        errors,
    } = pair(Tops::Shared);
    assert_eq!(
        units,
        [format!("{first} {first}"), format!("{second} {second}")]
    );
    assert!(!errors[0].contains(WAITING), "{}", errors[0]);
    assert_eq!(errors[1].matches(WAITING).count(), 1, "{}", errors[1]);
}

#[test]
fn a_push_that_waits_for_the_lock_ends_on_a_signal_or_runs_the_row_once_the_lock_is_free() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let taken = opened(&fx);
    assert!(locked(&taken), "the case takes the lock");
    let (tool, errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| errors.text().contains(WAITING)),
        "{}",
        errors.text()
    );
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", errors.text());
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
    let (tool, errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| errors.text().contains(WAITING)),
        "{}",
        errors.text()
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1, "the waiting push has added no worktree");
    assert_eq!(
        entries(&own(&fx)),
        Vec::<String>::new(),
        "the waiting push has made no worktree directory"
    );
    drop(released(taken));
    let run = finished(tool);
    assert_eq!(run.code, Some(0), "{}", errors.text());
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert!(
        errors.whole().contains(&format!(
            "pre-push: {}: waiting for the lock {}, which another push that builds into its \
             directory, or a process such a push started, holds\n",
            &head[..12],
            lock(&fx).display()
        )),
        "{}",
        errors.whole()
    );
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

#[test]
fn a_build_directory_that_changes_under_a_waiting_push_fails_the_row() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let (first, second) = (fx.temp.join("first"), fx.temp.join("second"));
    directory(&first, 0o755);
    directory(&second, 0o755);
    let unheld = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(second.join("pre-push.lock"))
        .expect("the second directory's own lock file is made");
    let target = fx.top.join("target");
    directory(&target, 0o755);
    let tools = target.join("tools");
    symlink(&first, &tools).expect("the link is made");
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree remove' ] && [ ! -e \"$STUB_LOG.git\" ]; then\n\
         \x20 printf 'remove\\n' >> \"$STUB_LOG.git\"\n\
         \x20 n=0\n\
         \x20 while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done\n\
         fi",
    );
    let taken = opened(&fx);
    assert!(locked(&taken), "the case takes the lock");
    let (tool, errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| errors.text().contains(WAITING)),
        "{}",
        errors.text()
    );
    fs::remove_file(&tools).expect("the link is removed");
    symlink(&second, &tools).expect("the link is made");
    drop(released(taken));
    assert!(
        waited(|| fx.logged(".git").exists()),
        "the push reaches its worktree's removal: {}",
        errors.text()
    );
    let holds_first = !locked(
        &File::options()
            .write(true)
            .open(first.join("pre-push.lock"))
            .expect("the first directory's lock file opens"),
    );
    let untaken = locked(&unheld);
    fs::write(fx.logged(".release"), "").expect("the push's removal is released");
    let run = finished(tool);
    let printed = errors.whole();
    assert_eq!(run.code, Some(1), "{printed}");
    assert!(
        holds_first,
        "the push holds the lock of the first directory while it runs"
    );
    assert!(
        untaken,
        "the push holds no lock in the second directory while it runs"
    );
    let physical = fs::canonicalize(&second).expect("the second directory resolves");
    assert!(
        printed.ends_with(&format!(
            "pre-push: failed: {HOST_STOP_RUN}: the lock this push holds is no longer the file {} \
             of the build directory, which changed while the push waited or ran; push again\n",
            physical.join("pre-push.lock").display()
        )),
        "{printed}"
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(entries(&second), ["pre-push.lock"]);
    let inodes = [first.join("pre-push.lock"), second.join("pre-push.lock")]
        .map(|path| fs::metadata(path).expect("the lock file reads").ino());
    assert_ne!(
        inodes[0], inodes[1],
        "the second directory holds a lock file of its own"
    );
    drop(released(unheld));
    assert_eq!(fx.worktrees(), 1);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    let physical = physical.display().to_string();
    assert_eq!(fx.targets(), [physical.as_str()]);
    assert_eq!(fx.builds(), [format!("{physical} 0 checkout")]);
}

#[test]
fn a_second_push_waits_until_the_first_push_s_worktree_is_removed() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree remove' ] && [ ! -e \"$STUB_LOG.git\" ]; then\n\
         \x20 printf 'remove\\n' >> \"$STUB_LOG.git\"\n\
         \x20 n=0\n\
         \x20 while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done\n\
         fi",
    );
    let (first, first_errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| fx.logged(".git").exists()),
        "the first push's removal starts: {}",
        first_errors.text()
    );
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    let (second, second_errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| second_errors.text().contains(WAITING)),
        "the second push waits while the first push's removal runs: {}",
        second_errors.text()
    );
    let standing = entries(&own(&fx));
    assert_eq!(
        standing.len(),
        1,
        "the first push's worktree alone: {standing:?}"
    );
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    fs::write(fx.logged(".release"), "").expect("the first push's removal is released");
    let codes = [finished(first).code, finished(second).code];
    assert_eq!(
        codes,
        [Some(0), Some(0)],
        "{} {}",
        first_errors.whole(),
        second_errors.whole()
    );
    assert_eq!(fx.ran(), [HOST_STOP_RUN, HOST_STOP_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

fn reaped(pid: libc::pid_t) -> Option<libc::c_int> {
    let mut status = 0;
    let done = waited(|| {
        // SAFETY: `waitpid` writes the status into `status`, which outlives the call.
        unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) == pid }
    });
    done.then_some(status)
}

fn outside(fx: &Fixture) -> libc::pid_t {
    let path = fx.logged(".outside");
    assert!(
        waited(|| path.exists()),
        "the process outside the group starts"
    );
    let text = fs::read_to_string(&path).expect("the mark reads");
    let (pid, holds) = text
        .trim()
        .split_once(' ')
        .expect("the mark holds an id and a word");
    assert_eq!(
        holds, "yes",
        "the process outside the group holds the lock's descriptor"
    );
    pid.parse().expect("the mark holds a process id")
}

/// With `STUB_HOLD=fifo`, the stand-in `cargo` opens the FIFO for reading. A writer's nonblocking open
/// succeeds only beside a reader, so its success shows that the stand-in has reached that open.
fn at_fifo(fx: &Fixture) -> File {
    let path = fx.logged(".fifo");
    let mut writer = None;
    let opened = waited(|| {
        writer = File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .ok();
        writer.is_some()
    });
    assert!(opened, "the stand-in cargo reads its fifo");
    writer.expect("the fifo is open")
}

fn parent(pid: libc::pid_t) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(") ")?;
    rest.split(' ').nth(1)?.parse().ok()
}

#[test]
fn a_signal_while_the_row_s_cargo_runs_ends_its_group_and_unlocks() {
    let mut fx = Fixture::new();
    fx.set("STUB_HOLD", "fifo");
    fx.set("STUB_LEAVE", "session");
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let (tool, errors) = start(&fx, &fx.top, &input);
    let leader = process_id(&fx.logged(".leader"));
    let detached = outside(&fx);
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let apart = unsafe { libc::getpgid(detached) };
    let probe = opened(&fx);
    assert!(
        !locked(&probe),
        "the row holds the lock while its cargo runs"
    );
    let hold = at_fifo(&fx);
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let free = locked(&probe);
    let lived = running(detached);
    fs::write(fx.logged(".release"), "").expect("the processes that still run are released");
    drop(hold);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", errors.text());
    assert_ne!(apart, leader, "the detached process left the row's group");
    assert!(lived, "the process outside the group outlives the tool");
    assert!(
        free,
        "the tool unlocks behind a recorded signal once the row's group is gone, beside a holder \
         outside the group"
    );
    assert!(group_ended(leader), "the row's cargo ends");
    assert!(waited(|| !running(detached)), "the process outside ends");
    let printed = errors.whole();
    assert!(!printed.contains("may still run"), "{printed}");
    assert!(!printed.contains("failed:"), "{printed}");
    drop(released(probe));
    fx.clear();
    fx.set("STUB_LEAVE", "orphan");
    let (tool, errors) = start(&fx, &fx.top, &input);
    let leader = process_id(&fx.logged(".leader"));
    let member = process_id(&fx.logged(".left"));
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let inside = unsafe { libc::getpgid(member) };
    let hold = at_fifo(&fx);
    let adopted = parent(member);
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    drop(hold);
    let unreaped = alive(member) && !running(member);
    let probe = opened(&fx);
    let free = locked(&probe);
    drop(released(probe));
    fx.unset("STUB_HOLD");
    fx.unset("STUB_LEAVE");
    let (second, second_errors) = start(&fx, &fx.top, &input);
    let second = finished(second);
    let status = reaped(member);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", errors.text());
    assert_eq!(inside, leader, "the member stands in the row's group");
    assert_eq!(
        adopted,
        Some(std::process::id()),
        "the member is the test process's child before the signal is sent"
    );
    assert!(
        status.is_some_and(
            |status| libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL
        ),
        "a process that the row's cargo started in its group is killed with the group: {status:?}"
    );
    assert!(
        unreaped,
        "the killed member waits for its reap when the tool has exited"
    );
    assert!(
        free,
        "the lock is free behind the tool's exit: an ended process holds no descriptor"
    );
    let printed = errors.whole();
    assert!(!printed.contains("may still run"), "{printed}");
    assert!(!printed.contains("failed:"), "{printed}");
    let waited_for = second_errors.whole();
    assert_eq!(second.code, Some(0), "{waited_for}");
    assert!(!waited_for.contains(WAITING), "{waited_for}");
    assert!(group_ended(leader), "the row's cargo ends");
    assert_eq!(fx.ran(), [HOST_STOP_RUN, HOST_STOP_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

#[test]
fn a_signal_while_the_row_s_cargo_runs_leaves_the_row_s_output_on_standard_output() {
    let mut fx = Fixture::new();
    fx.set("STUB_HOLD", "1");
    let (held, _) = row(&fx);
    let printed = "running 1 test\ntest host_stop::held has been running for over 60 seconds\n";
    let head = fx.commit(&[("row-output", printed)]);
    let tool = fx.start(&Fixture::input(&[(&head, &held)]));
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stdout, printed, "{}", run.stderr);
    assert!(!masked(&run.stderr).contains(": N s\n"), "{}", run.stderr);
    assert!(group_ended(leader), "the row's cargo ends");
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

#[test]
fn a_row_s_bytes_outside_utf_8_stand_on_standard_output_while_its_cargo_runs() {
    let mut fx = Fixture::new();
    fx.set("STUB_HOLD", "1");
    fx.set("STUB_CARGO", "101");
    let (held, _) = row(&fx);
    let printed = b"running 1 test\ntest host_stop::held\xff ... FAILED\n";
    fs::write(fx.repo.join("row-output"), printed).expect("the row's output is written");
    fx.git(&["add", "--", "row-output"]);
    fx.git(&["commit", "-q", "-m", "change"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    let (mut reader, writer) = std::io::pipe().expect("the pipe is made");
    let input = Fixture::input(&[(&head, &held)]);
    let (tool, errors) = started(&fx, &fx.repo, &fx.top, &input, writer);
    let leader = process_id(&fx.logged(".leader"));
    let mut shown = vec![0; printed.len()];
    reader
        .read_exact(&mut shown)
        .expect("the row's output reaches standard output");
    let held_on = running(leader);
    fs::write(fx.logged(".hold"), "").expect("the stand-in cargo is released");
    let run = finished(tool);
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).expect("standard output ends");
    assert_eq!(shown, printed);
    assert!(held_on, "the row's cargo runs while its output stands");
    assert_eq!(rest, b"");
    let printed = errors.whole();
    assert_eq!(run.code, Some(1), "{printed}");
    let failed = format!(
        "pre-push: failed: {HOST_STOP_RUN}: selected by {INPUT}; its output is no libtest report: "
    );
    assert!(printed.contains(&failed), "{printed}");
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

/// The full pipe blocks the tool from forwarding the row's output, so the tool waits with the row's
/// `cargo` ended and unreaped while a member of that `cargo`'s group runs on. A SIGTERM in that wait
/// ends the push with 143, sends the member the group's SIGKILL and frees the lock.
#[test]
fn a_signal_while_the_row_s_output_waits_for_standard_output_ends_its_group_and_unlocks() {
    let mut fx = Fixture::new();
    fx.set("STUB_LEAVE", "orphan");
    let (held, _) = row(&fx);
    let head = fx.commit(&[("row-output", "running 0 tests\n")]);
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    let filler = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
        .expect("the pipe's writing end opens again");
    let filled = filled(&filler);
    drop(filler);
    let input = Fixture::input(&[(&head, &held)]);
    let (tool, errors) = started(&fx, &fx.repo, &fx.top, &input, writer);
    let member = process_id(&fx.logged(".left"));
    let leader = process_id(&fx.logged(".leaders"));
    let ended = waited(|| alive(leader) && !running(leader));
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let inside = unsafe { libc::getpgid(member) };
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let unreaped = alive(member) && !running(member);
    let probe = opened(&fx);
    let free = locked(&probe);
    drop(released(probe));
    fs::write(fx.logged(".release"), "").expect("a member that still runs is released");
    let status = reaped(member);
    drop(reader);
    assert!(filled > 0, "the case fills the pipe");
    assert!(ended, "the row's cargo ends while its output waits");
    assert_eq!(inside, leader, "the member stands in the row's group");
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", errors.text());
    assert!(
        status.is_some_and(
            |status| libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL
        ),
        "a member of the row's group is killed with the group behind the cargo's own end: {status:?}"
    );
    assert!(
        unreaped,
        "the killed member waits for its reap when the tool has exited"
    );
    assert!(free, "the lock is free behind the tool's exit");
    let printed = errors.whole();
    assert!(!printed.contains("may still run"), "{printed}");
    assert!(!printed.contains("failed:"), "{printed}");
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

#[test]
fn a_killed_push_leaves_the_lock_held_until_its_cargo_ends_and_a_second_push_waits_for_it() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let probe = opened(&fx);
    assert!(
        locked(&probe),
        "the lock of a tool that ended on its own is free"
    );
    drop(released(probe));
    fx.clear();
    fx.set("STUB_HOLD", "1");
    let (tool, errors) = start(&fx, &fx.top, &input);
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGKILL);
    let run = finished(tool);
    assert_eq!(run.code, None, "{}", errors.text());
    assert!(running(leader), "the row's cargo runs on in its own group");
    let probe = opened(&fx);
    assert!(
        !locked(&probe),
        "the lock stays held while the killed tool's cargo runs"
    );
    let left = entries(&own(&fx));
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with("kestrike-pre-push-"), "{left:?}");
    assert_eq!(fx.worktrees(), 2);
    fx.unset("STUB_HOLD");
    let (second, errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| errors.text().contains(WAITING)),
        "the second push waits for the lock: {}",
        errors.text()
    );
    assert_eq!(
        fx.ran(),
        [HOST_STOP_RUN],
        "the second push starts no cargo while the first push's runs"
    );
    assert!(running(leader), "the first push's cargo still runs");
    fs::write(fx.logged(".release"), "").expect("the first push's cargo is released");
    assert!(group_ended(leader), "the first push's cargo ends");
    let run = finished(second);
    assert_eq!(run.code, Some(0), "{}", errors.text());
    assert_eq!(fx.ran(), [HOST_STOP_RUN, HOST_STOP_RUN]);
    assert_eq!(fx.lines(".lock"), ["yes", "yes"]);
    assert!(
        locked(&probe),
        "the lock is free once both pushes have ended"
    );
    assert_eq!(entries(&own(&fx)), left);
    let tree = own(&fx).join(&left[0]);
    fx.git(&[
        "worktree",
        "remove",
        "--force",
        "--force",
        tree.to_str().expect("the scratch path is UTF-8"),
    ]);
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}

fn notice(fx: &Fixture, head: &str, group: libc::pid_t) -> String {
    let build = lock(fx)
        .parent()
        .map(fs::canonicalize)
        .expect("the lock stands in a directory")
        .expect("the build directory resolves");
    format!(
        "pre-push: {}: a process of the row's process group {group} may still run, and the lock {} \
         stays held while it or a process it started holds the lock's descriptor; a later push \
         that builds into that directory waits for it\n",
        &head[..12],
        build.join("pre-push.lock").display()
    )
}

fn holds(pid: libc::pid_t) -> Option<bool> {
    let mut found = false;
    for entry in fs::read_dir(format!("/proc/{pid}/fd")).ok()? {
        let named = fs::read_link(entry.ok()?.path()).ok()?;
        found |= named
            .file_name()
            .is_some_and(|name| name == "pre-push.lock");
    }
    Some(found)
}

#[test]
fn a_tool_that_ends_unlocks_once_the_row_s_group_has_ended_and_not_before() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    let build = fx.temp.join("build");
    directory(&build, 0o755);
    directory(&fx.top.join("target"), 0o755);
    symlink(&build, fx.top.join("target/tools")).expect("the link is made");
    fx.set("STUB_LEAVE", "ended session");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let ended = process_id(&fx.logged(".left"));
    let detached = outside(&fx);
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(ended) };
    let adopted = parent(ended);
    let unreaped = alive(ended) && !running(ended);
    let probe = opened(&fx);
    let taken = locked(&probe);
    let lived = running(detached);
    fs::write(fx.logged(".release"), "").expect("the process outside the group is released");
    let freed = waited(|| locked(&probe));
    drop(released(probe));
    fx.clear();
    fx.unset("STUB_LEAVE");
    let next = fx.push(&[(&head, &held)]);
    assert_eq!(
        adopted,
        Some(std::process::id()),
        "the ended process is the test process's child"
    );
    assert!(
        unreaped,
        "a process of the row's group has ended and waits for its reap"
    );
    assert!(lived, "the process outside the group outlives the tool");
    assert!(
        !taken,
        "the tool closed without an unlock, so the holder outside the group keeps the lock"
    );
    assert!(
        freed,
        "the lock is free once the holder outside the group has ended"
    );
    assert!(
        run.stderr.ends_with(&notice(&fx, &head, group)),
        "{}",
        run.stderr
    );
    assert_eq!(next.code, Some(0), "{}", next.stderr);
    assert!(!next.stderr.contains(WAITING), "{}", next.stderr);
    assert!(!next.stderr.contains("may still run"), "{}", next.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert!(reaped(ended).is_some(), "the ended process is reaped");
    fx.clear();
    fx.set("STUB_LEAVE", "group");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let inside = process_id(&fx.logged(".left"));
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(inside) };
    let probe = opened(&fx);
    let taken = locked(&probe);
    let lived = running(inside);
    let left = notice(&fx, &head, group);
    fx.unset("STUB_LEAVE");
    let (second, errors) = start(&fx, &fx.top, &Fixture::input(&[(&head, &held)]));
    let waits = waited(|| errors.text().contains(WAITING));
    let early = fx.ran();
    fs::write(fx.logged(".release"), "").expect("the process in the group is released");
    let ended = waited(|| !running(inside));
    let second = finished(second);
    assert!(lived, "the process in the row's group outlives the tool");
    assert!(
        !taken,
        "the lock stays held while a process of the row's group runs"
    );
    assert!(run.stderr.ends_with(&left), "{}", run.stderr);
    assert!(
        waits,
        "a second push waits for the process: {}",
        errors.text()
    );
    assert_eq!(early, [HOST_STOP_RUN], "the second push starts no cargo");
    assert!(ended, "the process in the group ends");
    assert_eq!(second.code, Some(0), "{}", errors.whole());
    assert_eq!(fx.ran(), [HOST_STOP_RUN, HOST_STOP_RUN]);
    assert!(
        waited(|| locked(&probe)),
        "the lock is free once the row's group has ended"
    );
    drop(released(probe));
    fx.clear();
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!run.stderr.contains("may still run"), "{}", run.stderr);
    let probe = opened(&fx);
    assert!(
        locked(&probe),
        "the lock of a row whose cargo left no process is free at once"
    );
}

/// One push runs the host stop row and the game-day row, so the tool holds two `cargo` leaders. The
/// stand-in of the row `left` leaves a process in its group and the other leaves none. The notice names
/// the group of the row that left the process, in either order, so the tool probes the group of each
/// leader it started. The tool reaped both leaders: a leader it left unreaped passes to the test
/// process, which is a subreaper, and a wait for its id there would find it. The case's probe of
/// each id takes no status and accepts `ECHILD` alone. The member the stand-in left is the test
/// process's unreaped child until the case reaps it, so its group's id names no other group, and
/// the case sends that group no signal.
#[test]
fn a_push_of_both_cargo_rows_probes_and_reaps_the_leader_of_each() {
    for left in [1, 2] {
        let mut fx = Fixture::new();
        let held = fx.commit(&[
            (HOST_STOP_CASES, ""),
            ("crates/kestrike-tools/tests/gameday_judge.rs", ""),
        ]);
        let head = fx.commit(&[
            (INPUT, "{}\n"),
            ("verification/readiness/gamedays.json", "{}\n"),
        ]);
        fx.set("STUB_LEAVE", "group");
        fx.set("STUB_LEAVE_AT", left.to_string());
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(0), "{left}: {}", run.stderr);
        assert_eq!(fx.ran(), [GAMEDAY_RUN, HOST_STOP_RUN], "{left}");
        let leaders: Vec<libc::pid_t> = fs::read_to_string(fx.logged(".leaders"))
            .expect("each stand-in cargo logs its process id")
            .lines()
            .map(|line| line.parse().expect("a line holds a process id"))
            .collect();
        assert_eq!(leaders.len(), 2, "{left}: {leaders:?}");
        assert_ne!(leaders[0], leaders[1], "{left}");
        let inside = process_id(&fx.logged(".left"));
        // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
        let group = unsafe { libc::getpgid(inside) };
        assert_eq!(
            group,
            leaders[left - 1],
            "{left}: the row's cargo leads the group"
        );
        let probe = opened(&fx);
        let taken = locked(&probe);
        let unreaped: Vec<(libc::pid_t, Option<i32>)> = leaders
            .iter()
            .filter_map(|leader| {
                let id = libc::id_t::try_from(*leader).expect("a process id is positive");
                // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call. `WNOWAIT` leaves
                // a child of that id waitable, so the probe takes no status from another case.
                let probed = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                    libc::waitid(libc::P_PID, id, &mut info, options)
                };
                let error = std::io::Error::last_os_error().raw_os_error();
                let absent = probed == -1 && error == Some(libc::ECHILD);
                (!absent).then_some((*leader, (probed == -1).then_some(error).flatten()))
            })
            .collect();
        fs::write(fx.logged(".release"), "").expect("the process in the group is released");
        let ended = waited(|| !super::push::group_alive(group));
        assert!(
            run.stderr.ends_with(&notice(&fx, &head, group)),
            "{left}: {}",
            run.stderr
        );
        assert_eq!(
            run.stderr.matches("may still run").count(),
            1,
            "{left}: {}",
            run.stderr
        );
        assert!(
            !taken,
            "{left}: the lock stays held while a process of a row's group runs"
        );
        assert_eq!(
            unreaped,
            Vec::new(),
            "{left}: the tool reaped each leader, so the probe of each id answers ECHILD alone"
        );
        assert!(ended, "{left}: the process in the group ends");
        assert!(
            waited(|| locked(&probe)),
            "{left}: the lock is free once the row's group has ended"
        );
        drop(released(probe));
    }
}

#[test]
fn the_tool_closes_the_lock_s_descriptor_ahead_of_the_notice() {
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    fx.set("STUB_LEAVE", "ended");
    fx.set("STUB_HOLD", "1");
    let (mut reader, writer) = std::io::pipe().expect("the pipe is made");
    let filler = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
        .expect("the pipe's writing end opens again");
    let tool = {
        let mut command = fx.tool_at(&fx.top);
        command.current_dir(&fx.repo);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(writer)
            .spawn()
            .expect("the tool starts");
        let mut stdin = child.stdin.take().expect("standard input is piped");
        stdin
            .write_all(Fixture::input(&[(&head, &held)]).as_bytes())
            .expect("the ref lines are written");
        Tool::from(child)
    };
    let early = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", reader.as_raw_fd()))
        .expect("the pipe's reading end opens again");
    let command = format!("pre-push: {}: {HOST_STOP_RUN}\n", &head[..12]);
    let ended = process_id(&fx.logged(".left"));
    process_id(&fx.logged(".leader"));
    let (mut started, mut chunk) = (Vec::new(), [0u8; 4096]);
    loop {
        match (&early).read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => started.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => panic!("the tool's standard error reads: {error}"),
        }
    }
    drop(early);
    let id = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    let held_open = holds(id);
    let filled = filled(&filler);
    drop(filler);
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(ended) };
    let adopted = parent(ended);
    fs::write(fx.logged(".hold"), "").expect("the row's cargo is let go");
    let probe = opened(&fx);
    let free = waited(|| locked(&probe));
    let closed = holds(id);
    let writing = running(id);
    let drained = std::thread::spawn(move || {
        let mut rest = Vec::new();
        reader
            .read_to_end(&mut rest)
            .expect("the tool's standard error reads");
        rest
    });
    let run = finished(tool);
    let mut bytes = drained.join().expect("the reading thread ends");
    let read = bytes.len();
    bytes.retain(|byte| *byte != 0);
    let printed = decoded(&bytes);
    assert!(
        decoded(&started).contains(&command),
        "the case reads the tool's standard error from its start to the row's cargo: {}",
        decoded(&started)
    );
    assert_eq!(
        adopted,
        Some(std::process::id()),
        "the ended process is the test process's child"
    );
    assert!(filled > 0, "the case fills the pipe");
    assert_eq!(read - bytes.len(), filled, "the pipe held the case's bytes");
    assert_eq!(
        held_open,
        Some(true),
        "the tool holds the lock's descriptor while the row's cargo runs"
    );
    assert_eq!(
        closed,
        Some(false),
        "the tool holds no descriptor of the lock while its notice waits for the stream"
    );
    assert!(
        free,
        "the lock is free while the tool's standard error takes no write: the tool closed the \
         lock's descriptor ahead of its notice"
    );
    assert!(
        writing,
        "the tool still runs while its standard error takes no write"
    );
    assert_eq!(run.code, Some(0), "{printed}");
    assert_eq!(
        masked(&printed),
        format!(
            "pre-push: {}: {HOST_STOP_RUN}: N s\n{}",
            &head[..12],
            notice(&fx, &head, group)
        )
    );
    assert!(reaped(ended).is_some(), "the ended process is reaped");
}

/// The checkout's `.cargo` is a link to itself, so the row fails before its `cargo` starts and the
/// cleanup writes that fault behind both removals. A `git` wrapper holds `git worktree remove` until
/// the case has filled the tool's standard error, and the tool holds the lock's descriptor then.
/// In the second arm the wrapper then exits 1 with `refused`, so the removal's warning is the line
/// that waits for the stream, ahead of the fault.
#[test]
fn the_tool_ends_its_hold_of_the_lock_ahead_of_a_cleanup_line_that_waits_for_the_stream() {
    for refused in [false, true] {
        cleanup_line_waits(refused);
    }
}

fn cleanup_line_waits(refused: bool) {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let cargo = fx.top.join(".cargo");
    symlink(".cargo", &cargo).expect("the link is made");
    fx.clear();
    let refusal = if refused {
        "echo refused >&2; exit 1"
    } else {
        ":"
    };
    fx.wrap_git_around(&format!(
        "if [ \"$1 $2\" = 'worktree remove' ]; then\n\
         \x20 printf 'remove\\n' >> \"$STUB_LOG.git\"\n\
         \x20 n=0\n\
         \x20 while [ ! -e \"$STUB_LOG.hold\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done\n\
         \x20 {refusal}\n\
         fi"
    ));
    let (mut reader, writer) = std::io::pipe().expect("the pipe is made");
    let filler = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
        .expect("the pipe's writing end opens again");
    let tool = {
        let mut command = fx.tool_at(&fx.top);
        command.current_dir(&fx.repo);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(writer)
            .spawn()
            .expect("the tool starts");
        let mut stdin = child.stdin.take().expect("standard input is piped");
        stdin
            .write_all(Fixture::input(&[(&head, &held)]).as_bytes())
            .expect("the ref lines are written");
        Tool::from(child)
    };
    let removing = waited(|| fx.logged(".git").exists());
    let early = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", reader.as_raw_fd()))
        .expect("the pipe's reading end opens again");
    let (mut started, mut chunk) = (Vec::new(), [0u8; 4096]);
    loop {
        match (&early).read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => started.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => panic!("the tool's standard error reads: {error}"),
        }
    }
    drop(early);
    let id = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    let held_open = holds(id);
    let filled = filled(&filler);
    drop(filler);
    let probe = opened(&fx);
    let held_through_removal = !locked(&probe);
    fs::write(fx.logged(".hold"), "").expect("the removal is let go");
    let free = waited(|| locked(&probe));
    let closed = waited(|| holds(id) == Some(false));
    let writing = running(id);
    let (sent, drained) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut rest = Vec::new();
        let read = reader.read_to_end(&mut rest).map(|_| rest);
        let _ = sent.send(read);
    });
    let run = finished(tool);
    let mut bytes = drained
        .recv_timeout(LIMIT)
        .expect("the tool's standard error ends once the tool has exited")
        .expect("the tool's standard error reads");
    let read = bytes.len();
    bytes.retain(|byte| *byte != 0);
    let printed = decoded(&bytes);
    drop(released(probe));
    fs::remove_file(&cargo).expect("the link is removed");
    assert!(removing, "the worktree's removal starts");
    let command = format!("pre-push: {}: {HOST_STOP_RUN}\n", &head[..12]);
    assert!(
        decoded(&started).ends_with(&command),
        "the row's command is the last line ahead of the removal: {}",
        decoded(&started)
    );
    assert!(filled > 0, "the case fills the pipe");
    assert_eq!(read - bytes.len(), filled, "the pipe held the case's bytes");
    assert_eq!(
        (held_open, held_through_removal),
        (Some(true), true),
        "the tool holds the lock while the worktree's removal runs"
    );
    assert!(
        free,
        "the lock is free while the tool's standard error takes no write: the tool ended its \
         hold ahead of the cleanup's line"
    );
    assert!(
        closed,
        "the tool holds no descriptor of the lock while the cleanup's line waits for the stream"
    );
    assert!(
        writing,
        "the tool still runs while its standard error takes no write"
    );
    assert_eq!(run.code, Some(1), "{printed}");
    let fault = format!(
        "pre-push-checks: {}: ",
        real(&fx.top).join(".cargo/config.toml").display()
    );
    let lines: Vec<&str> = printed.lines().collect();
    let warned = refused
        && lines.len() == 2
        && lines[0].starts_with("pre-push: could not remove worktree ")
        && lines[0].ends_with(": refused");
    assert!(
        (warned || !refused && lines.len() == 1) && lines[lines.len() - 1].starts_with(&fault),
        "refused {refused}: {printed}"
    );
}

/// The variable that names the directory of the thread role's start. The row's stub starts the program
/// `role` in that directory, the role claims the token the program left there, and the role's standard
/// error is the file `errors` there.
const THREAD: &str = "STUB_THREAD";

/// `thread_role` writes the program `role` into the new directory `thread` of the fixture, names the
/// directory in [`THREAD`] and returns the file that takes the role's standard error. The program is a
/// POSIX `sh` text that leaves its token and becomes this test executable, started again for the case
/// `case`.
fn thread_role(fx: &mut Fixture, case: &str) -> PathBuf {
    let starts = fx.temp.join("thread");
    directory(&starts, 0o700);
    let exe = std::env::current_exe().expect("the test executable is known");
    executable(
        &starts.join("role"),
        &format!(
            "#!/bin/sh\n{}exec {} --exact {case} --nocapture --test-threads 1 2> \"${{{THREAD}}}/errors\"\n",
            shell_token(THREAD),
            shell_word(&exe)
        ),
    );
    let errors = starts.join("errors");
    fx.set(THREAD, starts);
    errors
}

/// `first_thread_ended` is the role of the thread case. The harness runs a case on a thread of its own
/// while the process's first thread waits for it, so the role spawns no thread. It ends the first thread
/// alone, by a signal sent to that thread whose handler makes the `exit` system call, and `/proc` then
/// gives the process the state of a zombie with two threads. The first thread takes the signal only
/// where the run started with SIGUSR1 unblocked; a blocked signal stays pending, and the case then reads
/// a first thread that still runs. The role's thread waits until `STUB_LOG.release` stands or 60 seconds
/// pass and ends the process. The signal can meet the first thread while it holds a lock of the process,
/// so behind the signal the role makes system calls alone: it takes no lock, allocates nothing and runs
/// no exit handler.
fn first_thread_ended() -> ! {
    extern "C" fn exit_thread(_: libc::c_int) {
        // SAFETY: the `exit` system call takes one integer, ends the calling thread alone and is
        // async-signal-safe.
        unsafe { libc::syscall(libc::SYS_exit, 0) };
    }
    let mut release = std::env::var_os("STUB_LOG").expect("the stub names its log");
    release.push(".release");
    let release = CString::new(release.into_vec()).expect("the log's path holds no NUL");
    // SAFETY: `getpid` and `gettid` take no argument and cannot fail.
    let (process, thread) = unsafe { (libc::getpid(), libc::gettid()) };
    assert_ne!(
        process, thread,
        "the harness runs the role beside the process's first thread"
    );
    // SAFETY: `action` is a zeroed `sigaction` with its handler and an empty mask set, and it outlives
    // the call; the handler makes one system call; `tgkill` takes three integers.
    let sent = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = exit_thread as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()) == 0
            && libc::syscall(libc::SYS_tgkill, process, process, libc::SIGUSR1) == 0
    };
    assert!(
        sent,
        "the first thread takes the signal: {}",
        std::io::Error::last_os_error()
    );
    for _ in 0..6000 {
        // SAFETY: `access` reads the NUL-terminated `release`, which outlives the call.
        if unsafe { libc::access(release.as_ptr(), libc::F_OK) } == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: `_exit` takes one integer and ends the process without a return.
    unsafe { libc::_exit(0) }
}

fn threads(pid: libc::pid_t) -> Option<(char, u32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(") ")?;
    let state = rest.chars().next()?;
    let count = rest.split(' ').nth(17)?.trim_end().parse().ok()?;
    Some((state, count))
}

#[test]
fn a_process_whose_first_thread_has_ended_keeps_the_lock_until_its_last_thread_ends() {
    if started_by_shell(THREAD).is_some() {
        first_thread_ended();
    }
    let mut fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let role_errors = thread_role(
        &mut fx,
        &crate::case_id(
            module_path!(),
            "a_process_whose_first_thread_has_ended_keeps_the_lock_until_its_last_thread_ends",
        ),
    );
    let role_said = || fs::read_to_string(&role_errors).unwrap_or_default();
    fx.set("STUB_LEAVE", "thread");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let inside = process_id(&fx.logged(".left"));
    let state = threads(inside);
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let group = unsafe { libc::getpgid(inside) };
    let probe = opened(&fx);
    let taken = locked(&probe);
    if taken {
        fs::write(fx.logged(".release"), "").expect("the process's last thread is released");
    }
    assert!(
        !taken,
        "the lock stays held while a thread of the row's group runs: {state:?}: {}",
        role_said()
    );
    fx.unset("STUB_LEAVE");
    let (second, errors) = start(&fx, &fx.top, &input);
    let waits = waited(|| errors.text().contains(WAITING));
    let early = fx.ran();
    let held_on = threads(inside);
    fs::write(fx.logged(".release"), "").expect("the process's last thread is released");
    let ended = waited(|| threads(inside).is_none_or(|(_, count)| count <= 1));
    let second = finished(second);
    assert_eq!(
        state,
        Some(('Z', 2)),
        "the role ends its first thread while a second runs: {}",
        role_said()
    );
    assert_eq!(held_on, Some(('Z', 2)), "the second thread still runs");
    assert!(
        run.stderr.ends_with(&notice(&fx, &head, group)),
        "{}",
        run.stderr
    );
    assert!(
        waits,
        "a second push waits for the process: {}",
        errors.text()
    );
    assert_eq!(early, [HOST_STOP_RUN], "the second push starts no cargo");
    assert!(ended, "the process's last thread ends");
    assert_eq!(second.code, Some(0), "{}", errors.whole());
    assert_eq!(fx.ran(), [HOST_STOP_RUN, HOST_STOP_RUN]);
    assert!(
        waited(|| locked(&probe)),
        "the lock is free once the process has ended"
    );
    assert!(reaped(inside).is_some(), "the ended process is reaped");
}

#[test]
fn a_lock_name_that_holds_a_link_or_a_directory_fails_the_row_before_cargo_starts() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    drop(opened(&fx));
    let path = lock(&fx);
    fs::remove_file(&path).expect("the lock file is removed");
    let elsewhere = fx.temp.join("elsewhere");
    type Step = fn(&Path, &Path);
    let states: [(&str, Step, Step); 3] = [
        (
            "is a link",
            |path, elsewhere| symlink(elsewhere, path).expect("the link is made"),
            |path, _| fs::remove_file(path).expect("the link is removed"),
        ),
        (
            "is a link",
            |path, elsewhere| {
                fs::write(elsewhere, "").expect("the link's target is made");
                symlink(elsewhere, path).expect("the link is made");
            },
            |path, _| fs::remove_file(path).expect("the link is removed"),
        ),
        (
            "is no regular file",
            |path, _| directory(path, 0o700),
            |path, _| fs::remove_dir(path).expect("the directory is removed"),
        ),
    ];
    for (at, (state, make, clear)) in states.into_iter().enumerate() {
        make(&path, &elsewhere);
        let run = fx.push(&[(&head, &held)]);
        assert_eq!(run.code, Some(1), "{state}: {}", run.stderr);
        assert!(
            run.stderr.ends_with(&format!(
                "pre-push: failed: {HOST_STOP_RUN}: the lock {} {state}\n",
                path.display()
            )),
            "{state}: {}",
            run.stderr
        );
        assert!(
            !masked(&run.stderr).contains(": N s\n"),
            "{state}: {}",
            run.stderr
        );
        assert_eq!(fx.ran(), Vec::<String>::new(), "{state}");
        assert_eq!(elsewhere.exists(), at > 0, "{state}");
        assert_eq!(fx.worktrees(), 1, "{state}");
        clear(&path, &elsewhere);
    }
    fs::write(&path, "kept\n").expect("the lock file is written");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("the mode is set");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(&format!(
            "pre-push: failed: {HOST_STOP_RUN}: the lock {} is open to its group or to other users; \
             clear those bits of its mode, which keeps the file that a waiting push has open\n",
            path.display()
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(fs::read(&path).expect("the lock file reads"), b"kept\n");
}

#[test]
fn a_configuration_entry_planted_while_the_push_waits_fails_the_row_once_it_holds_the_lock() {
    let fx = Fixture::new();
    let (held, head) = row(&fx);
    let input = Fixture::input(&[(&head, &held)]);
    let taken = opened(&fx);
    assert!(locked(&taken), "the case takes the lock");
    let (tool, errors) = start(&fx, &fx.top, &input);
    assert!(
        waited(|| errors.text().contains(WAITING)),
        "{}",
        errors.text()
    );
    let planted = fx.top.join(".cargo/config.toml");
    directory(&fx.top.join(".cargo"), 0o700);
    fs::write(&planted, "[alias]\nplanted = \"version\"\n").expect("the entry is planted");
    fs::set_permissions(&planted, fs::Permissions::from_mode(0o666)).expect("the mode is set");
    drop(released(taken));
    let run = finished(tool);
    assert_eq!(run.code, Some(1), "{}", errors.text());
    assert!(
        errors.whole().contains(&format!(
            "failed: {HOST_STOP_RUN}: another user owns or can write {}, and so can configure Cargo \
             or rustup in the tip's worktree",
            fs::canonicalize(&planted)
                .expect("the planted entry resolves")
                .display()
        )),
        "{}",
        errors.whole()
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    fs::set_permissions(&planted, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
}

#[test]
fn a_lock_file_that_cannot_be_opened_ends_the_push_with_exit_1_and_its_path() {
    let fx = Fixture::new();
    let owner = fs::metadata(&fx.temp).expect("the fixture's directory reads");
    if owner.uid() == 0 {
        return;
    }
    let (held, head) = row(&fx);
    drop(opened(&fx));
    let path = lock(&fx);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).expect("the mode is set");
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let line = run.stderr.lines().last().expect("the fault has a line");
    assert!(
        line.starts_with(&format!("pre-push-checks: {}: ", path.display())),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
    assert_eq!(entries(&own(&fx)), Vec::<String>::new());
}
