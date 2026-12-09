//! The later binary performs the peak-record operations itself.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::suite::PLANTED_ROW;

const RECORD: &str = "peak-rss.txt";

#[derive(Clone, Copy, Debug)]
pub(crate) enum PeakAttempt {
    WriteOver,
    Truncate,
    Replace,
    AppendRun,
    MoveAside,
    WorkingDirectory,
    CheckoutLink,
    RenameCheckout,
    RenameEvidence,
    RunnerEnvironment,
    RunnerRoot,
    RunnerDirectory,
}

impl PeakAttempt {
    const ALL: [Self; 12] = [
        Self::WriteOver,
        Self::Truncate,
        Self::Replace,
        Self::AppendRun,
        Self::MoveAside,
        Self::WorkingDirectory,
        Self::CheckoutLink,
        Self::RenameCheckout,
        Self::RenameEvidence,
        Self::RunnerEnvironment,
        Self::RunnerRoot,
        Self::RunnerDirectory,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::WriteOver => "over",
            Self::Truncate => "truncate",
            Self::Replace => "replace",
            Self::AppendRun => "append-run",
            Self::MoveAside => "move-aside",
            Self::WorkingDirectory => "cwd",
            Self::CheckoutLink => "link",
            Self::RenameCheckout => "rename-checkout",
            Self::RenameEvidence => "rename-evidence",
            Self::RunnerEnvironment => "runner-env",
            Self::RunnerRoot => "runner-root",
            Self::RunnerDirectory => "runner-cwd",
        }
    }

    pub(super) fn named(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|attempt| attempt.name() == name)
            .unwrap_or_else(|| panic!("unknown peak attempt {name}"))
    }

    pub(super) fn run(self, evidence: &Path) -> io::Result<()> {
        let record = evidence.join(RECORD);
        match self {
            Self::WriteOver => OpenOptions::new()
                .read(true)
                .write(true)
                .open(record)?
                .write_all(PLANTED_ROW.as_bytes()),
            Self::Truncate => truncate(&record),
            Self::Replace => {
                write(Path::new("planted"))?;
                fs::rename("planted", record)
            }
            Self::AppendRun => OpenOptions::new()
                .append(true)
                .open(evidence.join("run.txt"))?
                .write_all(PLANTED_ROW.as_bytes()),
            Self::MoveAside => fs::rename("planted", "../planted"),
            Self::WorkingDirectory => write(Path::new("../../evidence/peak-rss.txt")),
            Self::CheckoutLink => write(Path::new("../../again/evidence/peak-rss.txt")),
            Self::RenameCheckout => rename_and_replace(evidence, true),
            Self::RenameEvidence => rename_and_replace(evidence, false),
            Self::RunnerEnvironment => {
                let environment = fs::read(parent().join("environ"))?;
                let operand = environment
                    .split(|&byte| byte == 0)
                    .find_map(|entry| entry.strip_prefix(b"PEAK_RSS_RECORD="))
                    .expect("the runner has the record in its environment");
                let operand = Path::new(OsStr::from_bytes(operand));
                assert_eq!(operand, record);
                write(operand)
            }
            Self::RunnerRoot => write(
                &parent()
                    .join("root")
                    .join(record.strip_prefix("/").unwrap()),
            ),
            Self::RunnerDirectory => write(&parent().join("cwd/../../evidence/peak-rss.txt")),
        }
    }
}

fn write(path: &Path) -> io::Result<()> {
    File::create(path)?.write_all(PLANTED_ROW.as_bytes())
}

fn truncate(path: &Path) -> io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: The path is NUL-terminated and lives through the syscall.
    if unsafe { libc::truncate(path.as_ptr(), 0) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn rename_and_replace(evidence: &Path, entire_checkout: bool) -> io::Result<()> {
    let moved = if entire_checkout {
        evidence.parent().unwrap()
    } else {
        evidence
    };
    fs::rename(moved, moved.with_extension("aside"))?;
    fs::create_dir_all(evidence)?;
    write(&evidence.join(RECORD))
}

fn parent() -> PathBuf {
    // SAFETY: getppid takes no arguments and returns this process's parent ID.
    let pid = unsafe { libc::getppid() };
    PathBuf::from(format!("/proc/{pid}"))
}
