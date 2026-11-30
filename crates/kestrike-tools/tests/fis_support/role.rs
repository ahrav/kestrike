use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

use kestrike_tools::fis_controller::entry;
use kestrike_tools::host_stop::{DELIVERED, Signal, install_each};

use crate::restart::{shell_token, shell_word, started_by_shell};

pub(crate) const ROLE: &str = "FIS_ROLE";
pub(crate) const STARTS: &str = "FIS_ROLE_STARTS";
pub(crate) const FAILED: &str = "role-failed";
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
    let mut writer = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            r#"set -C; umask 077; cat > "$1" && chmod 700 "$1""#,
            "sh",
        ])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the writer starts");
    writer
        .stdin
        .take()
        .expect("the writer's input is piped")
        .write_all(wrapper(role, starts).as_bytes())
        .expect("the wrapper reaches the writer");
    let written = writer.wait_with_output().expect("the writer ends");
    assert!(
        written.status.success(),
        "{} is written: {}",
        path.display(),
        String::from_utf8_lossy(&written.stderr)
    );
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
        .expect("the receipt reads");
    let log = std::env::var_os("FAKE_STATE").map_or_else(
        || starts.join("python3.log"),
        |state| PathBuf::from(state).join("python3.log"),
    );
    append(&log, &format!("stand-in {} {}\n", args.len(), input.len()));
    write!(out, "[]").expect("the answer is written");
    0
}

fn controller(args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    ignore_file_size_signal();
    install_each(&DELIVERED, &[Signal::Terminate, Signal::Interrupt])
        .expect("the handlers are installed");
    let environ: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    i32::from(entry(&super::tree(), args, &environ, out, err, &DELIVERED))
}

fn ignore_file_size_signal() {
    // SAFETY: `SIGXFSZ` names a valid signal, and `SIG_IGN` is a valid disposition for it.
    let previous = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR, "SIGXFSZ is ignored");
}
