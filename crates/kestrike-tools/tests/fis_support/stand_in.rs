//! [`StandIn`], a shell script that stands in for `aws`. It logs each call's service and verb, its
//! words, `AWS_MAX_ATTEMPTS` and `PATH`, then acts as the verb names.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Text;

use super::Scratch;

const SHELL: &str = "/bin/sh";

const SLEEP: &str = "/usr/bin/sleep";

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
*) printf '{"ok": 1}' ;;
esac
"#;

pub(crate) struct StandIn {
    pub(crate) scratch: Scratch,
    script: PathBuf,
}

impl StandIn {
    pub(crate) fn new(label: &str) -> Self {
        for program in [SHELL, SLEEP] {
            assert!(
                fs::metadata(program).is_ok(),
                "{program} stands on this host"
            );
        }
        let scratch = Scratch::new(label);
        let script = scratch.file("aws.sh", SCRIPT.as_bytes());
        Self { scratch, script }
    }

    pub(crate) fn aws(&self) -> Text {
        Text::from(format!("{SHELL} '{}'", self.script.display()))
    }

    pub(crate) fn pid(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(pid) = self.logged("pid").first().filter(|pid| !pid.is_empty()) {
                return pid.clone();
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

/// `gone` holds once no process `pid` is left, a zombie included, since a zombie keeps `/proc/<pid>`.
pub(crate) fn gone(pid: &str) -> bool {
    let pid: u32 = pid.parse().expect("the stand-in wrote its process ID");
    match fs::symlink_metadata(Path::new("/proc").join(pid.to_string())) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("/proc/{pid}: {error}"),
    }
}
