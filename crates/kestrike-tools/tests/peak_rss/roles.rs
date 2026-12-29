//! Only a process that claims the wrapper's token uses descriptor 3 as its saved stdout.

use super::PLACE;
use crate::restart::{role_needs_its_token, started_by_shell};
use kestrike_tools::peak_rss::{self, Step, Tried, try_create};
use std::{
    env,
    ffi::{CStr, OsString},
    fs,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    process,
};

fn arguments(role: &str) -> Option<(PathBuf, Vec<OsString>)> {
    let place = started_by_shell(PLACE)?;
    let bytes =
        fs::read(place.join(format!("{role}.args"))).expect("wrapper supplied argument bytes");
    let args = bytes
        .split_inclusive(|&b| b == 0)
        .map(|arg| OsString::from_vec(arg.strip_suffix(&[0]).unwrap().to_vec()))
        .collect();
    // SAFETY: dup2 and close take descriptor numbers by value. Descriptor 3 belongs to the wrapper's process.
    unsafe {
        assert_eq!(libc::dup2(3, 1), 1);
        assert_eq!(libc::close(3), 0);
    }
    Some((place, args))
}

fn child_reaping(mode: &str) {
    extern "C" fn caught(_: libc::c_int) {}
    let action = match mode {
        "auto" => return crate::fis_support::window::nocldwait(),
        "default" => libc::SIG_DFL,
        "ignore" => libc::SIG_IGN,
        "caught" => caught as extern "C" fn(_) as libc::sighandler_t,
        _ => panic!("unknown child mode"),
    };
    // SAFETY: the empty handler is async-signal-safe; the disposition belongs to the runner.
    let old = unsafe { libc::signal(libc::SIGCHLD, action) };
    assert_ne!(old, libc::SIG_ERR);
}

#[test]
fn runner() {
    let Some((place, words)) = arguments("runner") else {
        return;
    };
    if let Ok(mode) = env::var("CHILD_REAP_MODE") {
        child_reaping(&mode);
    }
    if env::var_os("CHECK_CLOSED_STDOUT").is_some() {
        // SAFETY: descriptor 1 belongs to this dedicated runner. The case observes its exit through wait.
        assert_eq!(unsafe { libc::close(1) }, 0);
    }
    if env::var_os("CHECK_BROKEN_PIPE").is_some() {
        use std::os::fd::AsRawFd;
        let (read, write) = std::io::pipe().unwrap();
        drop(read);
        // SAFETY: the pipe writer stays open across dup2. The runner owns its stdout descriptor.
        assert_eq!(unsafe { libc::dup2(write.as_raw_fd(), 1) }, 1);
    }
    if env::var_os("SNAPSHOT").is_some() {
        let vars: Vec<_> = env::vars_os()
            .map(|(k, v)| [k.as_bytes(), b"=", v.as_bytes(), b"\0"].concat())
            .collect();
        fs::write(place.join("variables"), vars.concat()).unwrap();
    }
    if env::var_os("KEEP_DISPOSITION").is_none() {
        kestrike_tools::stream::catch_file_size_signal().unwrap();
    }
    if env::var_os("FILL_LANDLOCK").is_some() {
        fill_landlock_layers();
    }
    let sibling = env::var_os("PEAK_CASE_SIBLING").map(|_| waitable_sibling(&place));
    let code = kestrike_tools::peak_rss::entry(&words);
    if let Some(mut child) = sibling {
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
    process::exit(i32::from(code));
}

fn waitable_sibling(place: &std::path::Path) -> process::Child {
    use process::{Command, Stdio};
    let start = |path| {
        let mut cmd = Command::new(path);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd
    };
    assert!(start(place.join("memory")).status().unwrap().success());
    let child = start(PathBuf::from("/bin/false")).spawn().unwrap();
    // SAFETY: a null info pointer is accepted on Linux. WNOWAIT leaves the child's status for its owner.
    assert_eq!(
        unsafe {
            libc::waitid(
                libc::P_PID,
                child.id(),
                std::ptr::null_mut(),
                libc::WEXITED | libc::WNOWAIT,
            )
        },
        0
    );
    child
}

#[test]
fn memory() {
    let Some((place, args)) = arguments("memory") else {
        return;
    };
    let resident = vec![1u8; 64 << 20];
    std::hint::black_box(&resident);
    let end = match args.as_slice() {
        [] => 0,
        [arg] if arg == "--test-threads=4" => {
            println!("['--test-threads=4']");
            3
        }
        [arg] if arg == "sample" => {
            let status = fs::read_to_string("/proc/self/status").unwrap();
            println!(
                "{}",
                status
                    .lines()
                    .find_map(|s| s.strip_prefix("VmHWM:"))
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap()
            );
            3
        }
        [arg] if arg == "length" => {
            println!("{}", resident.len());
            0
        }
        [arg] if arg == "own" => {
            super::leave_own();
            0
        }
        [arg] if arg == "wait" => {
            fs::write(place.join("ready"), b"ready").unwrap();
            use std::io::Read;
            assert_eq!(std::io::stdin().read(&mut [0u8]).unwrap(), 0);
            4
        }
        _ => panic!("unexpected memory role arguments: {args:?}"),
    };
    std::hint::black_box(resident);
    process::exit(end);
}

#[test]
fn only_a_claimed_wrapper_start_reads_its_arguments() {
    for role in ["runner", "memory", "prober", "changer"] {
        role_needs_its_token(
            &format!("peak_rss::roles::{role}"),
            &[PLACE],
            PLACE,
            "wrapper supplied argument bytes",
        );
    }
}

/// `fill_landlock_layers` adds Landlock domains to this role's process, each handling only
/// block-device creation, up to the kernel's limit of sixteen, which counts the domains the role
/// started in.
fn fill_landlock_layers() {
    let make_block = 1u64 << 11;
    let zero: libc::c_ulong = 0;
    // SAFETY: `prctl` takes integer arguments by value. This role's process is the caller's own.
    assert_eq!(
        unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                zero,
                zero,
                zero,
            )
        },
        0
    );
    for _ in 0..16 {
        // SAFETY: `make_block` is the 8-byte attribute the kernel reads during the call.
        let ruleset = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                (&raw const make_block) as libc::c_long,
                8 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            )
        };
        assert!(ruleset >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `ruleset` is the descriptor made above, closed once behind its use.
        unsafe {
            let restricted = libc::syscall(
                libc::SYS_landlock_restrict_self,
                ruleset,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            );
            let error = std::io::Error::last_os_error();
            assert_eq!(libc::close(ruleset as libc::c_int), 0);
            if restricted != 0 {
                assert_eq!(error.raw_os_error(), Some(libc::E2BIG), "{error}");
                return;
            }
        }
    }
}

fn pause(_: &CStr) -> Tried {
    loop {
        // SAFETY: `pause` takes no argument and returns only on a caught signal.
        unsafe {
            libc::pause();
        }
    }
}

/// `record` writes the path it tries to standard output, then tries it as `holds` does.
fn record(path: &CStr) -> Tried {
    let line = path.to_bytes_with_nul();
    // SAFETY: `line` is readable for its length, and descriptor 1 is this role's output.
    unsafe {
        libc::write(1, line.as_ptr().cast(), line.len());
    }
    try_create(path)
}

fn made(_: &CStr) -> Tried {
    Tried::Made
}

fn code(_: &CStr) -> Tried {
    // SAFETY: `_exit` takes its code by value and ends this forked child at once.
    unsafe { libc::_exit(7) }
}

fn killed(_: &CStr) -> Tried {
    // SAFETY: `raise` signals the calling process, this forked child, which SIGKILL ends.
    unsafe { libc::raise(libc::SIGKILL) };
    Tried::Refused
}

fn traced(_: &CStr) -> Tried {
    // SAFETY: `ptrace` takes the request and three zero words by value, and `raise` signals this
    // forked child, which stops it with its parent the tracer.
    unsafe {
        libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0);
        libc::raise(libc::SIGSTOP);
    }
    Tried::Refused
}

#[test]
fn prober() {
    let Some((_, args)) = arguments("prober") else {
        return;
    };
    let [directory, seconds, step] = args.as_slice() else {
        panic!("prober takes a directory, a bound and a step: {args:?}")
    };
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let threads: usize = status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        threads >= 2,
        "the probe forks beside a second thread: {threads}"
    );
    let step: Step = match step.to_str() {
        Some("pause") => pause,
        Some("record") => record,
        Some("made") => made,
        Some("code") => code,
        Some("killed") => killed,
        Some("traced") => traced,
        _ => panic!("unknown step {step:?}"),
    };
    let seconds: u64 = seconds.to_str().unwrap().parse().unwrap();
    // SAFETY: `pause` calls `pause`, `record` calls `write` and `try_create` its `open`, `close`
    // and `unlink`, `code` calls `_exit`, `killed` calls `raise` and `traced` calls `ptrace` and
    // `raise`, each async-signal-safe, and none allocates or panics. This role's process starts no
    // other child, and its SIGCHLD keeps the default disposition.
    let code = unsafe { peak_rss::probe(directory, seconds, step) };
    // SAFETY: `waitpid` accepts a null status pointer and returns immediately with `WNOHANG`.
    let left = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
    let error = std::io::Error::last_os_error();
    assert_eq!(
        (left, error.raw_os_error()),
        (-1, Some(libc::ECHILD)),
        "the probe reaps its child"
    );
    process::exit(i32::from(code));
}

#[test]
fn changer() {
    let Some((_, args)) = arguments("changer") else {
        return;
    };
    let [held, beside, standing] = args.as_slice() else {
        panic!("changer takes two directories and a file: {args:?}")
    };
    let path = |dir: &OsString, name: &str| PathBuf::from(dir).join(name);
    let (kept, moved) = (path(held, "kept"), path(held, "moved"));
    let made = |at: PathBuf| fs::File::create_new(at).map(drop);
    let written = |at: &std::path::Path| fs::OpenOptions::new().write(true).open(at).map(drop);
    let renamed = PathBuf::from(held).with_file_name("renamed");
    let results = [
        ("create", made(path(held, "new"))),
        ("write", written(&kept)),
        ("truncate", truncated(&kept)),
        ("link", fs::hard_link(&kept, path(held, "hard"))),
        ("rename", fs::rename(&kept, &moved)),
        ("unlink", fs::remove_file(path(held, "gone"))),
        ("mkdir", fs::create_dir(path(held, "dir"))),
        ("rmdir", fs::remove_dir(path(held, "empty"))),
        (
            "symlink",
            std::os::unix::fs::symlink("kept", path(held, "link")),
        ),
        (
            "rename held",
            fs::rename(held, &renamed).and_then(|()| fs::rename(&renamed, held)),
        ),
        ("beside", made(path(beside, "made"))),
        ("write standing", written(standing.as_ref())),
        ("truncate standing", truncated(standing.as_ref())),
    ];
    for (change, result) in results {
        match result {
            Ok(()) => println!("{change}: ok"),
            Err(error) => println!("{change}: {}", error.kind()),
        }
    }
    process::exit(0);
}

fn truncated(path: &std::path::Path) -> std::io::Result<()> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is NUL-terminated and outlives the call.
    if unsafe { libc::truncate(name.as_ptr(), 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
