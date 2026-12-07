//! Only a process that claims the wrapper's token uses descriptor 3 as its saved stdout.

use super::PLACE;
use crate::restart::{role_needs_its_token, started_by_shell};
use std::{
    env,
    ffi::OsString,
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

#[test]
fn runner() {
    let Some((place, words)) = arguments("runner") else {
        return;
    };
    if let Ok(mode) = env::var("CHILD_REAP_MODE") {
        // SAFETY: the runner owns its signal dispositions. Zero initializes the unused action fields.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = if mode == "ignore" {
                libc::SIG_IGN
            } else {
                libc::SIG_DFL
            };
            action.sa_flags = if mode == "auto" {
                libc::SA_NOCLDWAIT
            } else {
                0
            };
            assert_eq!(libc::sigemptyset(&mut action.sa_mask), 0);
            assert_eq!(
                libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut()),
                0
            );
        }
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
    let sibling = env::var_os("PEAK_CASE_SIBLING").map(|_| {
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
    });
    let code = kestrike_tools::peak_rss::entry(&words);
    if let Some(mut child) = sibling {
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
    process::exit(i32::from(code));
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
    for role in ["runner", "memory"] {
        role_needs_its_token(
            &format!("peak_rss::roles::{role}"),
            &[PLACE],
            PLACE,
            "wrapper supplied argument bytes",
        );
    }
}
