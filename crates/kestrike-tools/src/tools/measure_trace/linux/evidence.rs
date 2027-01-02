//! `record` requires exactly one `RECORD` line matching the checkout commit and the SHA-256 digests of `run.exe` and `run.tools`.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

use super::{Fault, Run};
use crate::json::{self, Integer, Value, parse_strict};

pub(super) struct Identity {
    pub(super) commit: String,
    pub(super) exe: String,
    pub(super) tools: String,
}

const COMMIT: &str = "KESTRIKE_CELL_COMMIT";

/// `REASON` limits how many leading bytes of Git's standard error `head` decodes for an error.
const REASON: usize = 1024;

/// `HOST_BYTES` limits the accepted size of the files `host_class` and `boot_id` read; `bounded` reads one extra byte to detect a longer file.
const HOST_BYTES: u64 = 256;

/// `host_class` returns the DMI product name when `path` contains 1 to 64 printable ASCII bytes followed by a single line feed, and an error for any other content and for a failed read.
pub(super) fn host_class(path: &Path) -> Result<String, Fault> {
    let text = bounded(path)?;
    let class = text
        .strip_suffix('\n')
        .filter(|class| (1..=64).contains(&class.len()))
        .filter(|class| class.bytes().all(|byte| (b' '..=b'~').contains(&byte)))
        .ok_or_else(|| format!("{path:?} holds no host class line"))?;
    Ok(class.to_owned())
}

/// `boot_id` returns the boot ID when `path` contains five groups of 8, 4, 4, 4 and 12 lower-case hexadecimal digits joined by hyphens, followed by a single line feed, and an error for any other content and for a failed read.
pub(super) fn boot_id(path: &Path) -> Result<String, Fault> {
    let text = bounded(path)?;
    let shaped = text.strip_suffix('\n').filter(|id| {
        let groups: Vec<&str> = id.split('-').collect();
        let lengths = groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12]);
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        lengths && groups.iter().all(|group| group.bytes().all(hex))
    });
    let id = shaped.ok_or_else(|| format!("{path:?} holds no boot ID line"))?;
    Ok(id.to_owned())
}

fn bounded(path: &Path) -> Result<String, Fault> {
    let mut text = String::new();
    File::open(path)?
        .take(HOST_BYTES + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > HOST_BYTES {
        return Err(format!("{path:?} exceeds {HOST_BYTES} bytes").into());
    }
    Ok(text)
}

impl Identity {
    /// `Identity::read` refuses a commit word that is not the checkout's `HEAD`, since a run under it gives a record that [`record`] refuses. It records the host class and boot ID in `identity.txt` alongside the commit and digests it returns.
    pub(super) fn read(
        run: &Run,
        environ: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<Self, Fault> {
        let environ: Vec<(OsString, OsString)> = environ.into_iter().collect();
        let word = environ.iter().find(|(name, _)| name == COMMIT);
        let word = word.map(|(_, word)| word.clone()).unwrap_or_default();
        let commit = head(Path::new("/usr/bin/git"), &run.checkout, environ)?;
        if word != *commit {
            return Err(
                format!("{COMMIT} reads {word:?}, not the checkout's HEAD {commit}").into(),
            );
        }
        let (exe, tools) = (digest_file(&run.exe)?, digest_file(&run.tools)?);
        let class = host_class(Path::new("/sys/devices/virtual/dmi/id/product_name"))?;
        let boot = boot_id(Path::new("/proc/sys/kernel/random/boot_id"))?;
        write(
            &run.out.join("identity.txt"),
            format!(
                "commit {commit}\nexecutable {exe}\ntools {tools}\nhost_class {class}\nboot {boot}\n"
            ),
        )?;
        Ok(Self { commit, exe, tools })
    }
}

/// `OWNER` stands in the place of Git's advice to name the checkout in the global configuration, which this tool's Git has no home to read from. As root, Git takes the owner that `SUDO_UID` names.
const OWNER: &str = "this tool gives Git no home, so start it with `sudo` from the login of the \
                     checkout's owner, or set `SUDO_UID` to that owner";

pub(super) fn head(
    git: &Path,
    checkout: &Path,
    environ: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<String, Fault> {
    let sudo_uid = environ.into_iter().find(|(name, _)| name == "SUDO_UID");
    let output = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "15s"])
        .arg(git)
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(checkout)
        .env_clear()
        .envs(sudo_uid)
        .stdin(Stdio::null())
        .output()?;
    if !output.status.success() {
        let reason = &output.stderr[..output.stderr.len().min(REASON)];
        let reason = String::from_utf8_lossy(reason);
        let mut lines = reason.lines();
        if let Some(line) = lines.find(|line| line.contains("dubious ownership")) {
            return Err(format!("git rev-parse: {}: {line}: {OWNER}", output.status).into());
        }
        return Err(format!("git rev-parse: {}: {}", output.status, reason.trim()).into());
    }
    let output = std::str::from_utf8(&output.stdout)?;
    let commit = output
        .strip_suffix('\n')
        .filter(|s| s.len() == 40 && crate::git::is_object_id(s))
        .ok_or("git returned no commit id")?;
    Ok(commit.to_owned())
}

pub(super) fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub(super) fn write(path: &Path, text: impl AsRef<[u8]>) -> io::Result<()> {
    create(path)?.write_all(text.as_ref())
}

pub(super) fn text(path: &Path) -> Result<String, Fault> {
    const LIMIT: u64 = 64 << 20;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(format!("{path:?} must be a regular file").into());
    }
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(format!("{path:?} exceeds {LIMIT} bytes").into());
    }
    Ok(text)
}

fn digest_file(path: &Path) -> Result<String, Fault> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let limit = 1 << 30;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > limit {
        return Err(format!("{path:?} must be a regular file of at most {limit} bytes").into());
    }
    let (digest, read) = digest_reader((&mut file).take(limit + 1))?;
    if read != info.len() {
        return Err(format!("{path:?} changed length while being read").into());
    }
    Ok(digest)
}

pub(super) fn trees(run: &Run) -> Result<[String; 2], Fault> {
    Ok([tree(&run.checkout)?, tree(&run.top)?])
}

pub(super) fn tree(root: &Path) -> Result<String, Fault> {
    let mut tar = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "120s", "/usr/bin/tar", "-C"])
        .arg(root)
        .args([
            "--sort=name",
            "--numeric-owner",
            "--atime-preserve=system",
            "--exclude=./.git",
            "--exclude=./target",
            "-cf",
            "-",
            ".",
        ])
        .env_remove("TAR_OPTIONS")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let read = digest_reader(tar.stdout.take().ok_or("tar stdout missing")?);
    let status = tar.wait()?;
    if !status.success() {
        return Err(format!("tar of {root:?} exited {status}").into());
    }
    Ok(read?.0)
}

fn digest_reader(mut reader: impl Read) -> io::Result<(String, u64)> {
    let mut hash = Sha256::new();
    let mut bytes = [0; 65536];
    let mut total = 0_u64;
    loop {
        let len = reader.read(&mut bytes)?;
        if len == 0 {
            break;
        }
        total = total
            .checked_add(len as u64)
            .ok_or_else(|| io::Error::other("digest size overflow"))?;
        hash.update(&bytes[..len]);
    }
    let hex = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((hex, total))
}

pub(super) fn record(output: &str, id: &Identity) -> Result<(), Fault> {
    let mut records = output
        .lines()
        .filter_map(|line| line.strip_prefix("RECORD "));
    let first = records.next().ok_or("measure printed no RECORD")?;
    if records.next().is_some() {
        return Err("measure printed multiple RECORDs".into());
    }
    let Value::Object(record) = parse_strict(first)? else {
        return Err("RECORD is not an object".into());
    };
    let names = [
        ("commit", &*id.commit),
        ("executable_sha256", &id.exe),
        ("tools_sha256", &id.tools),
        ("kernel_read", "ok"),
    ];
    let other = |key: &str, expected: &str| {
        let reads = record.get(key).map_or("nothing".to_owned(), json::text);
        Err(format!("the RECORD's {key} reads {reads}, not {expected}").into())
    };
    for (key, expected) in names {
        if !matches!(record.get(key), Some(Value::String(s)) if *s == expected) {
            return other(key, &format!("{expected:?}"));
        }
    }
    for key in ["cut", "judge", "teardown", "release", "limit", "unstopped"] {
        if record.get(key) != Some(&Value::Null) {
            return other(key, "null");
        }
    }
    let attached = matches!(record.get("opens"), Some(Value::Array(rows)) if rows.iter().any(|row| {
        matches!(row, Value::Object(open) if matches!(open.get("open"), Some(Value::String(s)) if *s == "cold" || *s == "warm") && matches!(open.get("session"), Some(Value::Integer(n)) if *n > Integer::from(0u64) && *n <= Integer::from(u64::MAX)))
    }));
    if !attached {
        return other(
            "opens",
            "a list with a cold or warm open of a session above 0",
        );
    }
    Ok(())
}
