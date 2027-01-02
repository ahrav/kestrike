//! `snapshot` accepts the descriptor maps only if checks before and after collection find the child in state `t` with the same parent PID and identical trace log contents.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use super::{Fault, MEASURE, Run, both, evidence};

#[derive(Debug)]
pub(super) struct Census {
    pub(super) child: BTreeMap<u32, PathBuf>,
    pub(super) parent: BTreeMap<u32, PathBuf>,
}

pub(super) type Stops = BTreeMap<u32, Census>;

fn traces(out: &Path) -> Result<Vec<(u32, PathBuf)>, Fault> {
    let mut found = Vec::new();
    for entry in fs::read_dir(out)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.as_encoded_bytes().starts_with(b"trace.") {
            continue;
        }
        let text = name.to_str().and_then(|name| name.strip_prefix("trace."));
        let pid = text.and_then(|text| {
            text.parse::<u32>()
                .ok()
                .filter(|pid| pid.to_string() == text)
        });
        let Some(pid) = pid.filter(|pid| *pid >= 2) else {
            return Err(format!("invalid or excess trace file {:?}", entry.path()).into());
        };
        if !entry.file_type()?.is_file() || found.len() >= 4096 {
            return Err(format!("invalid or excess trace file {:?}", entry.path()).into());
        }
        found.push((pid, entry.path()));
    }
    found.sort_unstable();
    Ok(found)
}

fn stopped_parent(proc: &Path) -> Option<u32> {
    let status = fs::read_to_string(proc.join("status")).ok()?;
    let state = status
        .lines()
        .find_map(|line| line.strip_prefix("State:"))?;
    if state.split_whitespace().next()? != "t" {
        return None;
    }
    let pid: u32 = status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))?
        .trim()
        .parse()
        .ok()?;
    (pid > 1).then_some(pid)
}

fn fds(proc: &Path) -> io::Result<BTreeMap<u32, PathBuf>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(proc.join("fd"))? {
        let entry = entry?;
        let fd = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
            .ok_or_else(|| io::Error::other("invalid descriptor name"))?;
        found.insert(fd, fs::read_link(entry.path())?);
    }
    Ok(found)
}

fn snapshot(pid: u32, exe: &Path, log: &Path) -> Option<Census> {
    let child = Path::new("/proc").join(pid.to_string());
    let image = Path::new("/memfd:cell-tools (deleted)");
    if fs::read_link(child.join("exe")).ok()? != image {
        return None;
    }
    let owner = stopped_parent(&child)?;
    let parent = Path::new("/proc").join(owner.to_string());
    if fs::read_link(parent.join("exe")).ok()? != exe {
        return None;
    }
    let record = evidence::text(log).ok()?;
    let call = record.lines().last()?;
    if verb(call).is_none() || !call.ends_with(" = 0 (DELAYED)") {
        return None;
    }
    let census = Census {
        child: fds(&child).ok()?,
        parent: fds(&parent).ok()?,
    };
    (stopped_parent(&child) == Some(owner) && evidence::text(log).ok()? == record).then_some(census)
}

fn write_census(out: &Path, pid: u32, census: &Census) -> io::Result<()> {
    for (kind, set) in [("child", &census.child), ("parent", &census.parent)] {
        let report: String = set
            .iter()
            .map(|(fd, name)| format!("{fd} {name:?}\n"))
            .collect();
        evidence::write(&out.join(format!("{kind}.{pid}")), report)?;
    }
    Ok(())
}

/// The `-e trace=` set includes `rseq` and `set_robust_list` to catch glibc thread startup. After a new thread's first matching syscall, `--seccomp-bpf` limits that thread's syscall stops to the trace set.
pub(super) const TRACER: [&str; 11] = [
    "/usr/bin/strace",
    "--kill-on-exit",
    "--seccomp-bpf",
    "-ff",
    "-s",
    "4096",
    "-e",
    "trace=socket,socketpair,execve,execveat,close_range,rseq,set_robust_list",
    "-e",
    "inject=execve:delay_exit=2s",
    "-o",
];

pub(super) fn traced(run: &Run) -> Command {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .arg("--kill-after=10s")
        .arg(format!("{}s", run.seconds))
        .args(TRACER)
        .arg(run.out.join("trace"))
        .arg("--")
        .arg(&run.exe)
        .arg(MEASURE)
        .current_dir(&run.checkout)
        .env("LC_ALL", "C")
        .env("KESTRIKE_CELL_TOP", &run.top)
        .env("KESTRIKE_CELL_TOOLS", &run.tools)
        .env_remove("LD_PRELOAD")
        .env_remove("LD_AUDIT")
        .stdin(Stdio::null())
        .process_group(0);
    command
}

pub(super) fn run(run: &Run) -> Result<Stops, Fault> {
    let mut child = traced(run)
        .stdout(evidence::create(&run.out.join("stdout"))?)
        .stderr(evidence::create(&run.out.join("stderr"))?)
        .spawn()?;
    observe(run, &mut child)
}

/// `RESET` follows each end that leaves no proof that the owner's driver stopped: a killed owner's drive can still write to memory on a host with no IOMMU.
const RESET: &str = ", so reboot the host, by a platform reset and no kexec, before you bind its \
                     drive again";
const CUT: &str = ": a signal or the bound ended the run";

/// `timeout` exits 124 where its bound struck. It and the tracer pass a signal on as their own end, or exit at 128 plus its number.
fn cut(status: ExitStatus) -> bool {
    status.signal().is_some() || matches!(status.code(), Some(124 | 128..))
}

/// `unowned` holds where the evidence shows that a run with an end other than 0 left no owner. Either no process was traced: no trace file stands, and the status is one that the tracer (1) or `timeout` (125 to 127) gives ahead of a start, since the tracer makes a process's file ahead of its first exec. Or the measure's own record shows its drive given back.
fn unowned(out: &Path, status: ExitStatus) -> bool {
    let untraced = matches!(status.code(), Some(1 | 125..=127))
        && traces(out).is_ok_and(|found| found.is_empty());
    untraced || evidence::text(&out.join("stdout")).is_ok_and(|text| evidence::returned(&text))
}

/// `said` names an end of the run, the same for each look at it, and asks for the reset behind each end other than 0 that `unowned` does not hold for. Behind a signal or the bound it asks whatever the evidence shows.
fn said(out: &Path, status: ExitStatus) -> String {
    let asked = if status.success() {
        None
    } else if cut(status) {
        Some(CUT)
    } else if unowned(out, status) {
        None
    } else {
        Some(": this run does not show that its owner stopped and gave its drive back")
    };
    let asked = asked.map_or_else(String::new, |why| format!("{why}{RESET}"));
    format!("measure or tracer exited {status}{asked}")
}

fn stored(out: &Path, status: ExitStatus) -> Result<(), Fault> {
    Ok(evidence::write(&out.join("exit"), format!("{status}\n"))?)
}

pub(super) fn observe(run: &Run, child: &mut Child) -> Result<Stops, Fault> {
    let mut stops = BTreeMap::new();
    let observed = (|| -> Result<ExitStatus, Fault> {
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            for (pid, log) in traces(&run.out)? {
                if let std::collections::btree_map::Entry::Vacant(slot) = stops.entry(pid)
                    && let Some(census) = snapshot(pid, &run.exe, &log)
                {
                    write_census(&run.out, pid, &census)?;
                    slot.insert(census);
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    })();
    let status = match observed {
        Ok(status) => status,
        Err(why) => return both(Err(why), behind(run, child)),
    };
    let ended = if status.success() {
        Ok(stops)
    } else {
        Err(said(&run.out, status).into())
    };
    both(ended, stored(&run.out, status))
}

/// `behind` looks at the child a second time, behind a fault of this tool's own, and kills a run that still stands. Its error holds the end of the run, an end at 0 among them, or why that end is unknown.
pub(super) fn behind(run: &Run, child: &mut Child) -> Result<(), Fault> {
    let status = match child.try_wait() {
        Ok(Some(status)) => status,
        // SAFETY: the unreaped timeout child leads the private process group this command created.
        _ if unsafe { libc::kill(-child.id().cast_signed(), libc::SIGKILL) } == 0 => {
            child.wait().map_err(|error| {
                format!("no wait read the killed run's end: {error}{CUT}{RESET}")
            })?
        }
        _ => {
            let error = io::Error::last_os_error();
            let alive = "its owner can still be alive";
            return Err(format!("the run took no kill: {error}: {alive}{RESET}").into());
        }
    };
    both(Err(said(&run.out, status).into()), stored(&run.out, status))
}

/// `text` starts immediately after a strace field's opening quote. `quoted` splits it at the
/// first `"` that follows an even run of backslashes.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let mut escaped = false;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return Some((&text[..at], &text[at + 1..])),
            _ => {}
        }
    }
    None
}

fn rooted(line: &str) -> bool {
    let Some((program, rest)) = line.strip_prefix("execve(\"").and_then(quoted) else {
        return false;
    };
    let argv = format!(", [\"{program}\", \"{MEASURE}\"], ");
    rest.starts_with(&argv) && line.ends_with(" = 0")
}

fn verb(line: &str) -> Option<&'static str> {
    let (fd, argv) = line
        .strip_prefix("execve(\"/proc/self/fd/")?
        .split_once("\", [\"/proc/self/fd/")?;
    fd.parse::<u32>().ok()?;
    let top = argv.strip_prefix(fd)?.strip_prefix("\", \"")?;
    let rest = quoted(top)?.1.strip_prefix(", \"")?;
    if !line.ends_with(" = 0 (DELAYED)") {
        return None;
    }
    if rest.starts_with("measure-tape\", \"tape\",") {
        Some("measure-tape")
    } else if rest.starts_with("measure-judge\", \"samples\",") {
        Some("measure-judge")
    } else {
        None
    }
}

pub(super) fn judge(out: &Path, stops: &Stops) -> Result<(), Fault> {
    use std::io::Write;
    let mut calls = evidence::create(&out.join("socket-calls"))?;
    let mut opened = false;
    let mut roots = 0;
    let mut tools = BTreeSet::new();
    let mut census_fault = None;
    for (pid, path) in traces(out)? {
        let trace = evidence::text(&path)?;
        if !trace.ends_with("+++ exited with 0 +++\n") {
            return Err(format!("{path:?}: trace lacks a successful end").into());
        }
        let mut census_taken = false;
        for line in trace.lines() {
            if line.starts_with("socket(") || line.starts_with("socketpair(") {
                writeln!(calls, "{pid}: {line}")?;
                opened = true;
            }
            if let Some(name) = verb(line) {
                // Tool execs in the same process share one census.
                if std::mem::replace(&mut census_taken, true) {
                    return Err(format!("{path:?}: two tool execs share one census").into());
                }
                if !tools.insert(name) {
                    return Err(format!("duplicate exec of {name}").into());
                }
                let valid = stops
                    .get(&pid)
                    .ok_or_else(|| format!("no complete census for {name}"))
                    .and_then(|census| {
                        if !census.child.keys().copied().eq([0, 1, 2]) {
                            return Err(format!("{name} inherited extra or missing descriptors"));
                        }
                        if name == "measure-judge"
                            && census.parent.values().any(|link| {
                                link.as_os_str().as_encoded_bytes().starts_with(b"socket:[")
                            })
                        {
                            return Err("the measure process held a socket after attach".into());
                        }
                        Ok(())
                    });
                if let Err(why) = valid {
                    census_fault.get_or_insert(why);
                }
            } else if line.starts_with("execve(") || line.starts_with("execveat(") {
                if rooted(line) {
                    roots += 1;
                } else {
                    return Err(format!("{path:?}: unexpected exec").into());
                }
            }
        }
    }
    if roots != 1 || tools.len() != 2 {
        return Err("expected the measure image and both tool execs".into());
    }
    if opened {
        return Err("observed socket creation attempt; see socket-calls".into());
    }
    if let Some(why) = census_fault {
        return Err(why.into());
    }
    Ok(())
}
