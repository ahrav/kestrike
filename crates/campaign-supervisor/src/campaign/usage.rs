use std::ffi::OsString;

pub const COMMANDS: [&str; 17] = [
    "admit",
    "calibrate",
    "collect",
    "configure",
    "confirm",
    "corpus",
    "dispatch",
    "dispose",
    "findings",
    "fuzz",
    "fuzz-status",
    "report",
    "show",
    "status",
    "sweep",
    "sweep-status",
    "triage",
];

pub(super) const FLAGS: [&str; 3] = ["--explore", "--dry-run", "--summary"];

const CORPUS: &str = "usage: campaign corpus add --state DIR --archive DIR --bundle FILE --milestone NAME [--cgroup-root DIR]\n       campaign corpus remove --state DIR --asset DIGEST\nConfigure corpus_count and corpus_bytes before registration. Registration requires a verified one-suffix probe under custody. A probe's attempt_output holds two bundle copies, four 1 MiB stream bounds and controller-record bytes; its attempt_inodes hold two bundle files, the fixed branch files and controller inodes. Every probe directory stays in probes/ and the census charges it the running-attempt charge against artifact_bytes and artifact_inodes. Retirement keeps probe bytes counted toward corpus_bytes and frees one corpus_count slot. The cgroup root defaults to CAMPAIGN_CGROUP_ROOT.";

const ADMIT: &str = "usage: campaign admit --state DIR --archive DIR --campaign NAME --profile NAME [--run N] [--attempts N] [--set KEY=COUNT] [--watchdog SECONDS] [--cgroup-root DIR]\n       campaign admit --state DIR --archive DIR --campaign NAME --target ASSET (--suffixes N [--siblings M] | --explore) [--run N] [--attempts N] [--watchdog SECONDS] [--cgroup-root DIR]\nTargeted admission freezes an active corpus asset and the corpus version current at admission. Branch suffixes range from 1 to 16 and siblings from 1 to 4. Exploration uses the asset's manifest bounds. Retired assets exit 2 before a probe or job write. Admitted jobs keep their own replay inputs through retirement. The cgroup root defaults to CAMPAIGN_CGROUP_ROOT; --cgroup-root supplies an explicit root.";

const TRIAGE: &str = "usage: campaign triage --state DIR --from-run FINDING_ID --step replay|rerun|reduce [--archive DIR] [--cgroup-root DIR]\nTargeted findings support explicit replay. Child finding IDs append a child label to the parent attempt. Explicit commands may repeat a bounded step under the triage reserve. Each repeat creates a new step and preserves earlier records. A reduced or unreducible result ends automatic reduction for the finding; explicit reduce may repeat. Triage preserves the finding's disposition. A drain exits 0 and prints its drained or interrupted state. The cgroup root defaults to CAMPAIGN_CGROUP_ROOT. The archive option validates the recorded build; execution uses the recorded archive.";

pub(super) fn keys(command: &str) -> Option<&'static [&'static str]> {
    Some(match command {
        "corpus-add" => &[
            "--state",
            "--archive",
            "--bundle",
            "--milestone",
            "--cgroup-root",
        ],
        "corpus-remove" => &["--state", "--asset"],
        "calibrate" => &[
            "--state",
            "--archive",
            "--profile",
            "--run",
            "--watchdog",
            "--cgroup-root",
            "--set",
        ],
        "admit" => &[
            "--target",
            "--suffixes",
            "--siblings",
            "--explore",
            "--state",
            "--archive",
            "--profile",
            "--campaign",
            "--run",
            "--attempts",
            "--watchdog",
            "--cgroup-root",
            "--set",
        ],
        "dispatch" => &[
            "--state",
            "--archive",
            "--cgroup-root",
            "--for",
            "--max-attempts",
            "--poll",
            "--kill-wait",
        ],
        "triage" => &[
            "--state",
            "--from-run",
            "--step",
            "--archive",
            "--cgroup-root",
        ],
        "sweep" => &[
            "--root",
            "--archive",
            "--campaign",
            "--profiles",
            "--workers",
            "--batch",
            "--wall",
            "--for",
            "--memory",
            "--processes",
            "--cgroup-root",
            "--scope",
            "--verdict",
            "--set",
        ],
        "sweep-status" => &["--root", "--summary"],
        "fuzz" => &[
            "--root",
            "--archive",
            "--for",
            "--workers",
            "--memory",
            "--processes",
            "--cgroup-root",
            "--scope",
            "--verdict",
        ],
        "fuzz-status" => &["--root"],
        "confirm" => &["--root", "--archive", "--slots", "--cgroup-root", "--scope"],
        "configure" => &["--state", "--set"],
        "collect" => &["--state", "--dry-run"],
        "show" | "findings" | "status" | "report" => &["--state"],
        "dispose" => &["--state", "--finding", "--disposition", "--evidence"],
        _ => return None,
    })
}

pub(super) fn help(command: &str, args: &[OsString]) -> Option<String> {
    let asked = |args: &[OsString]| args.len() == 1 && args[0] == "--help";
    match command {
        "corpus" if asked(args) => Some(CORPUS.to_owned()),
        "corpus"
            if args.len() == 2
                && (args[0] == "add" || args[0] == "remove")
                && asked(&args[1..]) =>
        {
            Some(CORPUS.to_owned())
        }
        "admit" if asked(args) => Some(ADMIT.to_owned()),
        "triage" if asked(args) => Some(TRIAGE.to_owned()),
        "corpus" | "admit" | "triage" => None,
        command if asked(args) && COMMANDS.contains(&command) => {
            let mut line = format!("usage: campaign {command}");
            for key in keys(command)? {
                line.push(' ');
                line.push_str(key);
                if *key == "--set" {
                    line.push_str(" KEY=COUNT");
                } else if !FLAGS.contains(key) {
                    line.push_str(" VALUE");
                }
            }
            Some(line)
        }
        _ => None,
    }
}

pub fn commands() -> String {
    format!(
        "usage: campaign <command> [<option> <value>]...\n\
         commands: {}\n\
         `campaign <command> --help` prints the options of one of these commands.",
        COMMANDS.join(" ")
    )
}
