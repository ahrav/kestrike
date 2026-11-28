use std::fs;
use std::path::PathBuf;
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
printf '%s\n' "${AWS_MAX_ATTEMPTS:--}" >> "$state/attempts.log"
printf '%s\n' "$PATH" >> "$state/path.log"
case "$2" in
hang) exec /usr/bin/sleep 30 ;;
slow) /usr/bin/sleep "$3"; printf '{"ok": 1}' ;;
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
        fs::read_to_string(self.scratch.path().join(name))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }
}
