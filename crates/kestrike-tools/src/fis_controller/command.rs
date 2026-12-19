use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::arguments::{positive_seconds, spelled_seconds};
use super::constants::{DEFAULT_BUDGET_SECONDS, KILL_GRACE_SECONDS};
use crate::args::{
    Check, Kind, Opt, Parsed, Prefixes, Reader, Reads, Values, any, integer, integer_check,
    unrecognized,
};
use crate::environ::{self, Environ};
use crate::hardware_lane::{CUSTODY_DIR, Error, episode_name, manifest_path};
use crate::json::Integer;
use crate::shell;
use crate::text::Text;

pub const TOOL: &str = "fis-controller";

const USAGE: &str = "usage: fis-controller [-h] {episode,campaign} ...";

/// The help text [`read`] gives for a help option ahead of the command's word.
pub const HELP: &str = "usage: fis-controller [-h] {episode,campaign} ...\n\n\
Qualify the SPDK driver under one AWS FIS fault.\n\n\
positional arguments:\n  {episode,campaign}\n\n\
optional arguments:\n  -h, --help          show this help message and exit\n\n\
episode runs one profile of the FIS profiles file. campaign runs the profiles\n\
it is given and lists the file's other profiles as unrun. The help of each\n\
word names its options and their defaults. docs/agents/ci.md, \"An FIS host\",\n\
states the operator contract, the calls made in the account, the exit\n\
statuses and the endings that hold a host.\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Episode,
    Campaign,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub(super) word: Word,
    pub(super) operator: OsString,
    pub(super) manifest: OsString,
    pub(super) artifacts: OsString,
    pub(super) episode: Option<Text>,
    pub(super) observer: OsString,
    pub(super) aws: Text,
    pub(super) lane: Text,
    pub(super) hardware_manifest: OsString,
    pub(super) poll: f64,
    pub(super) custody: OsString,
    pub(super) kill_grace_seconds: f64,
    pub(super) aws_seconds: f64,
    pub(super) profile: Text,
    pub(super) profiles: Text,
    pub(super) budget_seconds: Integer,
}

impl Command {
    pub fn word(&self) -> Word {
        self.word
    }

    pub fn lane(&self) -> &Text {
        &self.lane
    }
}

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};

const fn value(names: &'static [&'static str], required: bool, check: Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

const EPISODE: [Opt; 14] = [
    HELP_ROW,
    value(&["--operator"], true, any),
    value(&["--manifest"], false, any),
    value(&["--artifacts"], false, any),
    value(&["--episode"], false, episode_check),
    value(&["--observer"], false, any),
    value(&["--aws"], false, any),
    value(&["--lane"], false, any),
    value(&["--hardware-manifest"], false, any),
    value(&["--poll"], false, poll_check),
    value(&["--custody"], false, any),
    value(&["--kill-grace-seconds"], false, seconds_check),
    value(&["--aws-seconds"], false, seconds_check),
    value(&["--profile"], true, any),
];

const CAMPAIGN: [Opt; 15] = [
    HELP_ROW,
    value(&["--operator"], true, any),
    value(&["--manifest"], false, any),
    value(&["--artifacts"], false, any),
    value(&["--episode"], false, episode_check),
    value(&["--observer"], false, any),
    value(&["--aws"], false, any),
    value(&["--lane"], false, any),
    value(&["--hardware-manifest"], false, any),
    value(&["--poll"], false, poll_check),
    value(&["--custody"], false, any),
    value(&["--kill-grace-seconds"], false, seconds_check),
    value(&["--aws-seconds"], false, seconds_check),
    value(&["--profiles"], false, any),
    value(&["--budget-seconds"], false, integer_check),
];

const EPISODE_USAGE: &str = "usage: fis-controller episode [-h] --operator OPERATOR [--manifest MANIFEST] \
[--artifacts ARTIFACTS] [--episode EPISODE] [--observer OBSERVER] [--aws AWS] [--lane LANE] \
[--hardware-manifest HARDWARE_MANIFEST] [--poll POLL] [--custody CUSTODY] \
[--kill-grace-seconds KILL_GRACE_SECONDS] [--aws-seconds AWS_SECONDS] --profile PROFILE";

const CAMPAIGN_USAGE: &str = "usage: fis-controller campaign [-h] --operator OPERATOR [--manifest MANIFEST] \
[--artifacts ARTIFACTS] [--episode EPISODE] [--observer OBSERVER] [--aws AWS] [--lane LANE] \
[--hardware-manifest HARDWARE_MANIFEST] [--poll POLL] [--custody CUSTODY] \
[--kill-grace-seconds KILL_GRACE_SECONDS] [--aws-seconds AWS_SECONDS] [--profiles PROFILES] \
[--budget-seconds BUDGET_SECONDS]";

/// The option rows both words share, in the order of the options' tables and laid out for 80
/// columns: a row's help text starts at column 24 or on the line below a longer option.
const SHARED_OPTIONS: &str = "optional arguments:\n  \
-h, --help            show this help message and exit\n  \
--operator OPERATOR   the operator contract: a JSON object of the keys\n                        \
account, region, role_arn, volumes, attachments,\n                        \
effect_timeout_seconds and stop_alarms\n  \
--manifest MANIFEST   the FIS profiles file (default: the checkout's\n                        \
scripts/fis-profiles.json)\n  \
--artifacts ARTIFACTS\n                        \
the directory of the receipts and the case's log\n                        \
(default: evidence/fis)\n  \
--episode EPISODE     the episode's name; a campaign appends each profile's\n                        \
name (default: fis-<process ID>-<nanoseconds>)\n  \
--observer OBSERVER   the directory of the observer log (default:\n                        \
evidence/fis/observer)\n  \
--aws AWS             the AWS CLI's command, split as a shell splits it\n                        \
(default: aws)\n  \
--lane LANE           the hardware lane's command, split the same way\n                        \
(default: bash scripts/tool.sh hardware-lane of the\n                        \
checkout)\n  \
--hardware-manifest HARDWARE_MANIFEST\n                        \
the hardware manifest the case runs under and its\n                        \
receipt is judged against (default: the checkout's\n                        \
scripts/hardware-profiles.json)\n  \
--poll POLL           seconds between the calls of a poll (default: 2)\n  \
--custody CUSTODY     the directory of the host's reservation and its\n                        \
custody markers (default:\n                        \
/var/tmp/kestrike-hardware-custody)\n  \
--kill-grace-seconds KILL_GRACE_SECONDS\n                        \
the caller's kill grace after a signal, which the\n                        \
cleanup of every admitted contract fits (default:\n                        \
900)\n  \
--aws-seconds AWS_SECONDS\n                        \
seconds one AWS CLI call may take; each cleanup window\n                        \
allows one such call (default: 60)\n";

const EPISODE_OPTIONS: &str =
    "  --profile PROFILE     the profile of the FIS profiles file to run\n";

const CAMPAIGN_OPTIONS: &str = "  --profiles PROFILES   the profiles to run, separated by white space\n                        \
(default: the value of KESTRIKE_FIS_PROFILES)\n  \
--budget-seconds BUDGET_SECONDS\n                        \
seconds the chosen profiles may need together, by\n                        \
their bounds (default: 13000)\n";

const WORDS: [(&str, Word, &[Opt], &str, &str); 2] = [
    (
        "episode",
        Word::Episode,
        &EPISODE,
        EPISODE_USAGE,
        EPISODE_OPTIONS,
    ),
    (
        "campaign",
        Word::Campaign,
        &CAMPAIGN,
        CAMPAIGN_USAGE,
        CAMPAIGN_OPTIONS,
    ),
];

fn refused(error: Error, kind: &str, text: &Text) -> String {
    match error {
        Error::NoNumber => format!("invalid {kind} value: {}", text.repr()),
        other => other.to_string(),
    }
}

fn episode_check(text: &Text) -> Result<(), String> {
    episode_name(text)
        .map(drop)
        .map_err(|error| refused(error, "episode_name", text))
}

fn poll_check(text: &Text) -> Result<(), String> {
    positive_seconds(text)
        .map(drop)
        .map_err(|error| refused(error, "positive_seconds", text))
}

fn seconds_check(text: &Text) -> Result<(), String> {
    spelled_seconds(text)
        .map(drop)
        .map_err(|error| refused(error, "finite_seconds", text))
}

/// A help option ahead of the command's word gives [`HELP`]; one behind it gives that word's
/// usage and option rows. `read` rejects both levels' leftover arguments together under the top
/// usage.
pub fn read(top: &Path, environ: &Environ, args: &[OsString]) -> Parsed<Command> {
    read_with_lane(top, environ, args, None)
}

/// `read_with_lane` reads as [`read`]. When the arguments omit `--lane`, the command's lane is
/// `lane`, and `bash <top>/scripts/tool.sh hardware-lane` for `None`.
pub fn read_with_lane(
    top: &Path,
    environ: &Environ,
    args: &[OsString],
    lane: Option<Text>,
) -> Parsed<Command> {
    let head = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &[HELP_ROW]);
    let mut leftover = Vec::new();
    let mut word = None;
    for (at, arg) in args.iter().enumerate() {
        match head.reads(arg) {
            Ok(Reads::End) => {
                if at + 1 < args.len() {
                    word = Some(at);
                }
                break;
            }
            Ok(Reads::Value) => {
                word = Some(at);
                break;
            }
            Ok(Reads::Option) => {
                return head
                    .parse(std::slice::from_ref(arg))
                    .map(|_| unreachable!("an argument that reads as the help row is help"));
            }
            Ok(Reads::Unknown) => leftover.push(arg.clone()),
            Err(message) => return head.refuse(message),
        }
    }
    let Some(at) = word else {
        return head.refuse("the following arguments are required: command".to_owned());
    };
    let name = args[at].as_bytes();
    let Some(&(spelled, chosen, table, usage, options)) = WORDS
        .iter()
        .find(|(spelled, ..)| spelled.as_bytes() == name)
    else {
        let shown = Text::from_os(&args[at]).repr();
        return head.refuse(format!(
            "argument command: invalid choice: {shown} (choose from 'episode', 'campaign')"
        ));
    };
    let tool = format!("{TOOL} {spelled}");
    let help = format!("{usage}\n\n{SHARED_OPTIONS}{options}");
    let reader = Reader::new(&tool, usage, &help, Prefixes::Select, table);
    let (values, extras) = match reader.parse_known(&args[at + 1..]) {
        Parsed::Run(read) => read,
        Parsed::Help(help) => return Parsed::Help(help),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    leftover.extend(extras);
    if !leftover.is_empty() {
        return head.refuse(unrecognized(&leftover));
    }
    Parsed::Run(command(top, environ, chosen, &values, lane))
}

fn command(
    top: &Path,
    environ: &Environ,
    word: Word,
    values: &Values,
    lane: Option<Text>,
) -> Command {
    let given = |name: &str| values.get(name).map(OsStr::to_owned);
    let text = |name: &str| values.get(name).map(Text::from_os);
    let scripts = top.join("scripts");
    let lane = lane.unwrap_or_else(|| {
        shell::join(&[
            Text::from("bash"),
            Text::from_os(scripts.join("tool.sh").as_os_str()),
            Text::from("hardware-lane"),
        ])
    });
    let seconds = |name: &str, default: f64| {
        text(name).map_or(default, |given| {
            spelled_seconds(&given).expect("the reader admitted the seconds")
        })
    };
    Command {
        word,
        operator: given("--operator").expect("the reader refuses a missing --operator"),
        manifest: given("--manifest")
            .unwrap_or_else(|| scripts.join("fis-profiles.json").into_os_string()),
        artifacts: given("--artifacts").unwrap_or_else(|| OsString::from("evidence/fis")),
        episode: text("--episode"),
        observer: given("--observer").unwrap_or_else(|| OsString::from("evidence/fis/observer")),
        aws: text("--aws").unwrap_or_else(|| Text::from("aws")),
        lane: text("--lane").unwrap_or(lane),
        hardware_manifest: given("--hardware-manifest")
            .unwrap_or_else(|| manifest_path(top).into_os_string()),
        poll: text("--poll").map_or(2.0, |given| {
            positive_seconds(&given).expect("the reader admitted the poll")
        }),
        custody: given("--custody").unwrap_or_else(|| OsString::from(CUSTODY_DIR)),
        kill_grace_seconds: seconds("--kill-grace-seconds", f64::from(KILL_GRACE_SECONDS)),
        aws_seconds: seconds("--aws-seconds", 60.0),
        profile: match word {
            Word::Episode => text("--profile").unwrap_or_default(),
            Word::Campaign => Text::new(),
        },
        profiles: match word {
            Word::Episode => Text::new(),
            Word::Campaign => text("--profiles").unwrap_or_else(|| {
                environ::get(environ, "KESTRIKE_FIS_PROFILES")
                    .map(|value| Text::from_os(value))
                    .unwrap_or_default()
            }),
        },
        budget_seconds: match word {
            Word::Episode => Integer::from(u64::from(DEFAULT_BUDGET_SECONDS)),
            Word::Campaign => text("--budget-seconds").map_or_else(
                || Integer::from(u64::from(DEFAULT_BUDGET_SECONDS)),
                |given| integer(&given).expect("the reader admitted the budget"),
            ),
        },
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
