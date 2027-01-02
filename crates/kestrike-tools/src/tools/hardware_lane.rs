//! `hardware-lane` runs declared hardware cases by exact ID, once each, and judges their credit:
//! `run` runs one role of a profile, `sweep` runs the roles a host is provisioned for, and `judge`
//! credits a profile from its roles' receipts. `platform` exits 0 where the committed manifest holds
//! the row `KESTRIKE_HARDWARE_PLATFORM` names, and writes the refusal to standard error as one line
//! and exits 1 otherwise.

pub const NAME: &str = "hardware-lane";

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: hardware-lane [-h] {run,judge,sweep,platform} ...\n";

/// `run` ignores SIGXFSZ, so a write of the observer log past the soft file size limit fails as a
/// write, and runs the command named by `args[0]`. `run` writes standard output in one piece
/// at the command's end unless it is a terminal or the command is `sweep`, so a caller that reads
/// both streams through one pipe reads a role's `receipt:` line ahead of its verdict, and a
/// sweep's lines reach its log as each is written. A usage fault writes the usage and
/// one line to standard error and returns 2.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::ffi::OsString;
    use std::io::{self, IsTerminal, Write};
    use std::path::Path;

    use crate::environ::Environ;
    use crate::hardware_host::{BOOT_ID, Kernel, git_revision};
    use crate::hardware_lane::{judge, registry_rows};
    use crate::hardware_run::{self, RoleHost};
    use crate::process::ignore_file_size_signal;

    let refused = |line: String| {
        let _ = io::stderr().write_all(line.as_bytes());
        2
    };
    if let Err(error) = ignore_file_size_signal() {
        return refused(format!("{NAME}: SIGXFSZ is not ignored: {error}\n"));
    }
    let Some((command, rest)) = args.split_first() else {
        return refused(format!(
            "{USAGE}{NAME}: error: the following arguments are required: command\n"
        ));
    };
    let terminal = io::stdout().is_terminal();
    let mut buffered = Vec::new();
    let stdout = io::stdout();
    let mut direct = stdout.lock();
    let mut err = io::stderr();
    let served = {
        let out: &mut dyn Write = if terminal || command == "sweep" {
            &mut direct
        } else {
            &mut buffered
        };
        match command.to_str() {
            Some("run" | "sweep") => Kernel::read().and_then(|kernel| {
                let host = RoleHost {
                    proc_root: Path::new("/proc"),
                    sys_root: Path::new("/sys"),
                    kernel: &kernel,
                    boot: Path::new(BOOT_ID),
                };
                if command == "run" {
                    let registry = |profiles: &_| registry_rows(top, profiles);
                    hardware_run::run(top, rest, &host, registry, out, &mut err)
                } else {
                    let program = std::env::current_exe()?;
                    let words: [OsString; 4] =
                        [program.into(), top.into(), NAME.into(), "run".into()];
                    hardware_run::sweep(top, rest, &words, &host, out, &mut err)
                }
            }),
            Some("judge") => {
                let environ: Environ = std::env::vars_os().collect();
                judge(
                    top,
                    rest,
                    |profiles| registry_rows(top, profiles).map(drop),
                    || git_revision(top, &environ),
                    out,
                    &mut err,
                )
            }
            Some("-h" | "--help") => out.write_all(USAGE.as_bytes()).map(|()| 0),
            Some("platform") => {
                use crate::hardware_lane::{manifest_path, platform_refusal, read_manifest};
                let row = std::env::var_os("KESTRIKE_HARDWARE_PLATFORM")
                    .map(|row| crate::text::Text::from_os(&row));
                let named = read_manifest(&manifest_path(top)).and_then(|platforms| {
                    match row.as_ref().and_then(|row| platforms.get_text(row)) {
                        Some(_) => Ok(()),
                        None => Err(platform_refusal(row.as_ref(), "KESTRIKE_HARDWARE_PLATFORM")),
                    }
                });
                match named {
                    Ok(()) => Ok(0),
                    // The manifest's check names a profile, a role or a case as the manifest does,
                    // and `say` escapes each control character, U+2028 and U+2029 of the refusal,
                    // so it is one line.
                    Err(refusal) => {
                        let line = crate::text::Text::from(refusal.to_string());
                        crate::python::say(&mut err, &line).map(|()| 1)
                    }
                }
            }
            _ => {
                let shown = crate::text::Text::from_os(command).repr();
                return refused(format!(
                    "{USAGE}{NAME}: error: argument command: invalid choice: {shown} (choose \
                     from 'run', 'judge', 'sweep', 'platform')\n"
                ));
            }
        }
    };
    let flushed = direct.write_all(&buffered).and_then(|()| direct.flush());
    let failed = |error: io::Error| {
        let _ = io::stderr().write_all(format!("{NAME}: {error}\n").as_bytes());
    };
    match (served, flushed) {
        (Ok(code), Ok(())) => code,
        // The status of a held host stands behind a flush that failed: another program reads
        // that status as the hold.
        (Ok(code), Err(error)) => {
            failed(error);
            if code == crate::hardware_lane::HELD {
                code
            } else {
                1
            }
        }
        (Err(error), _) => {
            failed(error);
            1
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"hardware-lane: error: the lane needs Linux\n");
    2
}
