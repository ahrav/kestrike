//! A role's options choose the manifest and input paths. Usage faults precede its observer.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::{Check, Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::hardware_lane as hl;
use crate::text::Text;

const TOOL: &str = "hardware-lane run";
const USAGE: &str = "usage: hardware-lane run --profile PROFILE --role ROLE [options]";
const HELP: &str = "usage: hardware-lane run --profile PROFILE --role ROLE [options]\n\n\
Check the inputs for one hardware role, build its test executable, run the role's cases\n\
and write the role's receipt.\n\n\
Options: -h, --help; --manifest PATH; --artifacts DIR; --custody DIR; --cargo PROGRAM;\n\
         --platform ROW; --episode NAME; --observer DIR; --controller COMMAND;\n\
         --environment FILE; --controller-seconds SECONDS; --run-id ID\n";

pub(super) const fn option(names: &'static [&'static str], required: bool, check: Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

fn episode(name: &Text) -> Result<(), String> {
    hl::episode_name(name).map(drop).map_err(|e| e.to_string())
}

pub(super) fn seconds(text: &Text) -> Result<f64, String> {
    hl::finite_seconds(text).map_err(|error| match error {
        hl::Error::NoNumber => format!("invalid finite_seconds value: {}", text.repr()),
        other => other.to_string(),
    })
}

const OPTIONS: &[Opt] = &[
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    option(&["--manifest"], false, any),
    option(&["--artifacts"], false, any),
    option(&["--custody"], false, any),
    option(&["--cargo"], false, any),
    option(&["--platform"], false, any),
    option(&["--profile"], true, any),
    option(&["--role"], true, any),
    option(&["--episode"], false, episode),
    option(&["--observer"], false, any),
    option(&["--controller"], false, any),
    option(&["--environment"], false, any),
    option(&["--controller-seconds"], false, |t| seconds(t).map(drop)),
    option(&["--run-id"], false, any),
];

pub(super) struct Options {
    pub manifest: PathBuf,
    pub artifacts: PathBuf,
    pub custody: PathBuf,
    pub cargo: OsString,
    pub platform: Option<Text>,
    pub profile: Text,
    pub role: Text,
    pub episode: OsString,
    pub observer: OsString,
    pub controller: Option<Text>,
    pub environment: Option<PathBuf>,
    pub controller_seconds: f64,
    pub run_id: Option<Text>,
    /// The name of the run this role is a part of, as its starter handed it over in the
    /// variable [`RUN`], and none where the variable is unset or empty.
    pub run: Option<Text>,
}

/// The variable in which a starter hands a role the name of the run it starts the role for: the
/// sweep sets it for each role it starts.
pub(super) const RUN: &str = "KESTRIKE_HARDWARE_RUN";

pub(super) fn local_episode(now: SystemTime, pid: u32) -> OsString {
    let ns = now.duration_since(UNIX_EPOCH).map_or_else(
        |before| format!("-{}", before.duration().as_nanos()),
        |after| after.as_nanos().to_string(),
    );
    format!("local-{pid}-{ns}").into()
}

pub(super) fn read(
    top: &Path,
    arguments: &[OsString],
    identity: impl FnOnce() -> (SystemTime, u32),
) -> Parsed<Options> {
    Reader::new(TOOL, USAGE, HELP, Prefixes::Select, OPTIONS)
        .parse(arguments)
        .map(|v| {
            let text = |name| v.get(name).map(Text::from_os);
            let path = |name| v.get(name).map(PathBuf::from);
            Options {
                manifest: path("--manifest").unwrap_or_else(|| hl::manifest_path(top)),
                artifacts: path("--artifacts").unwrap_or_else(|| "target/hardware".into()),
                custody: path("--custody").unwrap_or_else(|| hl::CUSTODY_DIR.into()),
                cargo: v.get("--cargo").unwrap_or(OsStr::new("cargo")).into(),
                platform: text("--platform").or_else(|| {
                    std::env::var_os("KESTRIKE_HARDWARE_PLATFORM")
                        .as_deref()
                        .map(Text::from_os)
                }),
                profile: text("--profile").expect("required profile"),
                role: text("--role").expect("required role"),
                episode: v.get("--episode").map_or_else(
                    || {
                        let (now, pid) = identity();
                        local_episode(now, pid)
                    },
                    OsStr::to_owned,
                ),
                observer: v.get("--observer").unwrap_or_default().into(),
                controller: text("--controller"),
                environment: path("--environment").filter(|p| !p.as_os_str().is_empty()),
                controller_seconds: text("--controller-seconds")
                    .map_or(hl::CONTROLLER_SECONDS, |t| {
                        seconds(&t).expect("validated seconds")
                    }),
                run_id: text("--run-id"),
                run: std::env::var_os(RUN)
                    .filter(|name| !name.is_empty())
                    .as_deref()
                    .map(Text::from_os),
            }
        })
}
