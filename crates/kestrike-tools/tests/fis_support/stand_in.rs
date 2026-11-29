//! [`StandIn`], a shell script that stands in for `aws`. It logs each call's service and verb, its
//! words, `AWS_MAX_ATTEMPTS` and `PATH`, then acts as the verb names: `stdin` replies with the first
//! line of its standard input, and `ignored` with the mask of the signals it was started ignoring.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Text;
use kestrike_tools::shell;

use super::Scratch;

const SHELL: &str = "/bin/sh";

const SLEEP: &str = "/usr/bin/sleep";

const HEAD: &str = "/usr/bin/head";

const SED: &str = "/usr/bin/sed";

const SCRIPT: &str = r#"state="${0%/*}"
if [ "$2" = hang ]; then printf '%s\n' "$$" > "$state/pid"; fi
printf '%s\n' "$1 $2" >> "$state/calls.log"
for word in "$@"; do printf '%s\n' "$word" >> "$state/requests.log"; done
printf '\n' >> "$state/requests.log"
printf '%s\n' "${AWS_MAX_ATTEMPTS--}" >> "$state/attempts.log"
printf '%s\n' "$PATH" >> "$state/path.log"
case "$2" in
hang) exec /usr/bin/sleep 30 ;;
slow) /usr/bin/sleep "$3"; printf '{"ok": 1}' ;;
late) printf '{"ok": 1}'; exec /usr/bin/sleep "$3" ;;
fail) printf '{"ok": 1}'; exit 3 ;;
text) printf 'no json' ;;
bytes) printf '\377' ;;
null) printf 'null' ;;
stdin) /usr/bin/head -n 1 ;;
ignored) /usr/bin/sed -n 's/^SigIgn:[[:space:]]*\(.*\)$/{"ignored": "\1"}/p' "/proc/$$/status" ;;
*) printf '{"ok": 1}' ;;
esac
"#;

pub(crate) struct StandIn {
    pub(crate) scratch: Scratch,
    script: PathBuf,
}

impl StandIn {
    pub(crate) fn new(label: &str) -> Self {
        for program in [SHELL, SLEEP, HEAD, SED] {
            assert!(
                fs::metadata(program).is_ok(),
                "{program} stands on this host"
            );
        }
        let scratch = Scratch::new(label);
        let script = scratch.file("aws.sh", SCRIPT.as_bytes());
        Self { scratch, script }
    }

    /// The `--aws` text that splits into `/bin/sh` and the script's path, byte for byte.
    pub(crate) fn aws(&self) -> Text {
        shell::join(&[Text::from(SHELL), Text::from_os(self.script.as_os_str())])
    }

    /// The `--aws` text of a program that does not exist under the stand-in's scratch directory.
    pub(crate) fn absent(&self) -> Text {
        shell::join(&[Text::from_os(
            self.scratch.path().join("absent").as_os_str(),
        )])
    }

    /// The process ID the stand-in wrote, read once the file holds one whole line.
    pub(crate) fn pid(&self) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(20);
        let path = self.scratch.path().join("pid");
        loop {
            match fs::read(&path) {
                Ok(bytes) if bytes.ends_with(b"\n") => return canonical(&bytes),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => panic!("{}: {error}", path.display()),
            }
            assert!(
                Instant::now() < deadline,
                "the stand-in wrote no process ID within 20 s"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn logged(&self, name: &str) -> Vec<String> {
        let path = self.scratch.path().join(name);
        match fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }
}

/// `canonical` reads one line of a positive decimal process ID with no sign and no leading zero.
fn canonical(bytes: &[u8]) -> u32 {
    let line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let canonical = !line.is_empty() && line[0] != b'0' && line.iter().all(u8::is_ascii_digit);
    assert!(canonical, "the stand-in wrote no process ID: {bytes:?}");
    std::str::from_utf8(line)
        .ok()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or_else(|| panic!("the process ID overflows: {bytes:?}"))
}

/// `gone` holds once no process `pid` is left, a zombie included, since a zombie keeps `/proc/<pid>`.
/// It first requires `/proc` to show this process under its own ID, so a missing procfs or one of
/// another PID namespace fails the case.
pub(crate) fn gone(pid: u32) -> bool {
    let own = fs::read_link("/proc/self").expect("/proc/self names this process");
    assert_eq!(
        own,
        Path::new(&std::process::id().to_string()),
        "/proc shows this process under its own ID"
    );
    match fs::symlink_metadata(Path::new("/proc").join(pid.to_string())) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("/proc/{pid}: {error}"),
    }
}
