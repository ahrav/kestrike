use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::hardware_lane::{Error, episode_name, finite_seconds, manifest_path};
use crate::text::{Text, text};

const TOOL: &str = "hardware-lane.py run";

const USAGE: &str = concat!(
    "usage: hardware-lane.py run [-h] [--manifest MANIFEST] [--artifacts ARTIFACTS]\n",
    "                            [--custody CUSTODY] [--cargo CARGO]\n",
    "                            [--platform PLATFORM] --profile PROFILE --role\n",
    "                            ROLE [--episode EPISODE] [--observer OBSERVER]\n",
    "                            [--controller CONTROLLER]\n",
    "                            [--environment ENVIRONMENT]\n",
    "                            [--controller-seconds CONTROLLER_SECONDS]\n",
    "                            [--run-id RUN_ID]",
);

const HELP: &str = concat!(
    "usage: hardware-lane.py run [-h] [--manifest MANIFEST] [--artifacts ARTIFACTS]\n",
    "                            [--custody CUSTODY] [--cargo CARGO]\n",
    "                            [--platform PLATFORM] --profile PROFILE --role\n",
    "                            ROLE [--episode EPISODE] [--observer OBSERVER]\n",
    "                            [--controller CONTROLLER]\n",
    "                            [--environment ENVIRONMENT]\n",
    "                            [--controller-seconds CONTROLLER_SECONDS]\n",
    "                            [--run-id RUN_ID]\n\n",
    "Carries one role of a hardware profile as far as its build. The role ends\n",
    "uncredited there with exit 1; it exits 2 for rejected input, an unusable\n",
    "tool, a failed build, an unwritable receipt or an end event the observer log\n",
    "would not take, and 5 when interrupted. The receipt's `credited` flag follows\n",
    "the exit status. The checkout tracks `Cargo.lock`, so the dependency versions\n",
    "the receipt records are the ones that lock pins.\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --artifacts ARTIFACTS\n",
    "  --custody CUSTODY\n",
    "  --cargo CARGO\n",
    "  --platform PLATFORM\n",
    "  --profile PROFILE\n",
    "  --role ROLE\n",
    "  --episode EPISODE\n",
    "  --observer OBSERVER\n",
    "  --controller CONTROLLER\n",
    "  --environment ENVIRONMENT\n",
    "  --controller-seconds CONTROLLER_SECONDS\n",
    "  --run-id RUN_ID\n",
);

const fn valued(names: &'static [&'static str], required: bool, check: crate::args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

fn episode(text: &Text) -> Result<(), String> {
    episode_name(text)
        .map(drop)
        .map_err(|error| error.to_string())
}

fn seconds(text: &Text) -> Result<(), String> {
    finite_seconds(text).map(drop).map_err(|error| match error {
        Error::Refused(sentence) => sentence.to_string(),
        _ => format!("invalid finite_seconds value: {}", text.repr()),
    })
}

const OPTIONS: [Opt; 14] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    valued(&["--manifest"], false, any),
    valued(&["--artifacts"], false, any),
    valued(&["--custody"], false, any),
    valued(&["--cargo"], false, any),
    valued(&["--platform"], false, any),
    valued(&["--profile"], true, any),
    valued(&["--role"], true, any),
    valued(&["--episode"], false, episode),
    valued(&["--observer"], false, any),
    valued(&["--controller"], false, any),
    valued(&["--environment"], false, any),
    valued(&["--controller-seconds"], false, seconds),
    valued(&["--run-id"], false, any),
];

#[derive(Clone, Debug)]
pub(super) struct Options {
    pub(super) manifest: PathBuf,
    pub(super) artifacts: OsString,
    pub(super) cargo: OsString,
    pub(super) platform: Option<Text>,
    pub(super) profile: Text,
    pub(super) role: Text,
    pub(super) episode: OsString,
    pub(super) observer: OsString,
    pub(super) controller: Option<Text>,
    pub(super) environment: Option<OsString>,
    pub(super) run_id: Option<Text>,
}

pub(super) fn parsed(top: &Path, args: &[OsString]) -> Parsed<Options> {
    let reader = Reader::new(TOOL, USAGE, HELP, Prefixes::Select, &OPTIONS);
    reader.parse(args).map(|values| {
        let given = |name: &str| values.get(name).map(OsStr::to_os_string);
        let platform = match values.get("--platform") {
            Some(name) => Some(Text::from_os(name)),
            None => std::env::var_os("KESTRIKE_HARDWARE_PLATFORM").map(|name| Text::from_os(&name)),
        };
        let episode = given("--episode").unwrap_or_else(|| {
            let wall = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            OsString::from(format!("local-{}-{wall}", std::process::id()))
        });
        let required =
            |name: &str| Text::from_os(values.get(name).expect("the reader requires the option"));
        Options {
            manifest: given("--manifest").map_or_else(|| manifest_path(top), PathBuf::from),
            artifacts: given("--artifacts").unwrap_or_else(|| OsString::from("target/hardware")),
            cargo: given("--cargo").unwrap_or_else(|| OsString::from("cargo")),
            platform,
            profile: required("--profile"),
            role: required("--role"),
            episode,
            observer: given("--observer").unwrap_or_default(),
            controller: values.get("--controller").map(Text::from_os),
            environment: given("--environment").filter(|path| !path.is_empty()),
            run_id: values.get("--run-id").map(Text::from_os),
        }
    })
}

impl Options {
    pub(super) fn label(&self) -> Text {
        text!(self.profile, "/", self.role)
    }
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
