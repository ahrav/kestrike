use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

use kestrike_tools::fis_controller::entry;
use kestrike_tools::host_stop::{DELIVERED, Signal, install_each};

use crate::restart::{bounded, role_needs_its_token, shell_token, shell_word, started_by_shell};

pub(crate) const ROLE: &str = "FIS_ROLE";
pub(crate) const STARTS: &str = "FIS_ROLE_STARTS";
pub(crate) const FAILED: &str = "role-failed";
const LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
const ARGC: &str = "FIS_ROLE_ARGC";
const ARG: &str = "FIS_ROLE_ARG_";

pub(crate) fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub(crate) fn write(path: &Path, text: &str) {
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn exists(path: &Path) -> bool {
    path.exists()
}

pub(crate) fn append(path: &Path, text: &str) {
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut log| log.write_all(text.as_bytes()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn taken(path: &Path) -> u64 {
    let taken = if path.exists() {
        read(path).trim().parse::<u64>().expect("a count") + 1
    } else {
        1
    };
    write(path, &taken.to_string());
    taken
}

pub(crate) fn wrapper(role: &str, starts: &Path) -> String {
    let exe = std::env::current_exe().expect("the test executable is known");
    format!(
        "#!/bin/sh\ni=0\nfor arg; do\n  i=$((i + 1))\n  export \"{ARG}$i=$arg\"\ndone\n\
         export {ARGC}=$i\n{ROLE}={role}\n{STARTS}={}\nexport {ROLE} {STARTS}\n\
         if [ -e /proc/self/fd/3 ]; then exec 5<&3; fi\n\
         if [ -e /proc/self/fd/4 ]; then exec 6<&4; fi\n\
         {}exec {} --exact {} --nocapture --quiet --test-threads=1 3>&1 4>&2 >/dev/null 2>/dev/null\n",
        shell_word(starts),
        shell_token(STARTS),
        shell_word(&exe),
        crate::case_id(module_path!(), "role"),
    )
}

pub(crate) fn plant(path: &Path, role: &str, starts: &Path) -> PathBuf {
    crate::restart::executable(path, &wrapper(role, starts));
    path.to_path_buf()
}

fn arguments() -> Vec<OsString> {
    let count: usize = std::env::var(ARGC)
        .expect("the wrapper counts its arguments")
        .parse()
        .expect("a count");
    (1..=count)
        .map(|at| std::env::var_os(format!("{ARG}{at}")).expect("the wrapper names each argument"))
        .collect()
}

fn streams() -> (File, File) {
    // SAFETY: The caller must transfer exclusive ownership of open descriptors 3 and 4 to `streams`.
    // A successful `exec` closes descriptors 3 and 4; duplicates retain their own descriptor flags.
    unsafe {
        for fd in [3, 4] {
            assert_eq!(
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC),
                0,
                "the stream closes on exec"
            );
        }
        (File::from_raw_fd(3), File::from_raw_fd(4))
    }
}

#[test]
fn role() {
    let Some(starts) = started_by_shell(STARTS) else {
        return;
    };
    let role = std::env::var(ROLE).expect("the wrapper names its role");
    let args = arguments();
    let failed = starts.join(FAILED);
    let shown = format!("{role} {args:?}");
    std::panic::set_hook(Box::new(move |info| {
        append(&failed, &format!("{shown}: {info}\n"));
    }));
    let (mut out, mut err) = streams();
    let text = || -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_str().expect("a stand-in's word is UTF-8").to_owned())
            .collect()
    };
    let code = match role.as_str() {
        "aws" => super::role_aws::aws(&text(), &mut out),
        "lane" => super::role_lane::lane(&text(), &mut out, &mut err),
        "python3" => python(&starts, &args, &mut out),
        "controller" => controller(&args, &mut out, &mut err),
        other => panic!("no stand-in plays {other}"),
    };
    let _ = out.flush();
    let _ = err.flush();
    std::process::exit(code);
}

fn python(starts: &Path, args: &[OsString], out: &mut dyn Write) -> i32 {
    let mut input = Vec::new();
    std::io::stdin()
        .read_to_end(&mut input)
        .expect("the profiles read");
    let log = std::env::var_os("FAKE_STATE").map_or_else(
        || starts.join("python3.log"),
        |state| PathBuf::from(state).join("python3.log"),
    );
    append(&log, &format!("stand-in {} {}\n", args.len(), input.len()));
    writeln!(out, "{{}}").expect("the answer is written");
    0
}

fn controller(args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    ignore_file_size_signal();
    install_each(&DELIVERED, &[Signal::Terminate, Signal::Interrupt])
        .expect("the handlers are installed");
    let environ: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    i32::from(entry(
        &super::tree(),
        super::image(),
        args,
        &environ,
        out,
        err,
        &DELIVERED,
    ))
}

fn ignore_file_size_signal() {
    // SAFETY: `SIGXFSZ` names a valid signal, and `SIG_IGN` is a valid disposition for it.
    let previous = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR, "SIGXFSZ is ignored");
}

#[test]
fn the_role_variables_start_a_role_only_with_the_token_of_its_start() {
    role_needs_its_token(
        &crate::case_id(module_path!(), "role"),
        &[ROLE, STARTS],
        STARTS,
        "the wrapper counts its arguments",
    );
}

#[test]
fn a_wrapper_in_a_directory_with_an_apostrophe_starts_its_role() {
    let scratch = super::Scratch::new("role-wrapper");
    let starts = scratch.path().join("it's a \\ \"dir");
    fs::create_dir(&starts).expect("the directory is made");
    let started = |role: &str| {
        let file = plant(&starts.join(role), role, &starts);
        let mut command = std::process::Command::new(file);
        command
            .arg("-I")
            .env_clear()
            .env("TMPDIR", std::env::temp_dir())
            .stdin(std::process::Stdio::null());
        bounded(command, LIMIT)
    };
    let output = started("python3");
    assert_eq!(
        (output.status.code(), output.stdout.as_slice()),
        (Some(0), &b"{}\n"[..]),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(read(&starts.join("python3.log")), "stand-in 1 0\n");
    assert_eq!(
        super::listing(&starts),
        ["python3", "python3.log"],
        "the role claimed its token"
    );
    let output = started("nobody");
    assert_eq!(output.status.code(), Some(101));
    assert!(
        read(&starts.join(FAILED)).contains("no stand-in plays nobody"),
        "the wrapper started the test executable in its role"
    );
    assert_eq!(
        super::listing(&starts),
        ["nobody", "python3", "python3.log", FAILED]
    );
}
