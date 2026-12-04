use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::hardware_lane::{Error, episode_name, finite_seconds, manifest_path};
use crate::python::ascii_digits;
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
    "tool, a failed build or an unwritable receipt, and 5 when interrupted. The\n",
    "receipt's `credited` flag follows the exit status. The checkout tracks\n",
    "`Cargo.lock`, so the dependency versions the receipt records are the ones\n",
    "that lock pins.\n\n",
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

/// `seconds` accepts the spellings Python's `float` reads for `--controller-seconds`: each Unicode
/// 13.0 decimal digit as its ASCII digit and an underscore between two digits, then a finite value
/// of zero or more. Both refusals quote `text` as given.
fn seconds(text: &Text) -> Result<(), String> {
    let unspelled = || format!("invalid finite_seconds value: {}", text.repr());
    let digits = ascii_digits(text.to_str().ok_or_else(unspelled)?);
    let bytes = digits.as_bytes();
    let digit = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_digit)
    };
    let joined = (0..bytes.len())
        .filter(|&at| bytes[at] == b'_')
        .all(|at| digit(at.checked_sub(1)) && digit(Some(at + 1)));
    if !joined {
        return Err(unspelled());
    }
    match finite_seconds(&Text::from(digits.replace('_', ""))) {
        Ok(_) => Ok(()),
        Err(Error::Refused(_)) => Err(format!(
            "{} is not a finite duration of zero or more seconds",
            text.repr()
        )),
        Err(_) => Err(unspelled()),
    }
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

/// The options of one `run` with their defaults filled in. An empty `--environment` reads as none,
/// and `--platform` falls back to `KESTRIKE_HARDWARE_PLATFORM`; `--custody` and
/// `--controller-seconds` affect argument validation only.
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

/// `parsed` reads `args` into [`Parsed::Run`] with the options, [`Parsed::Help`] with the help text,
/// or [`Parsed::Refused`] with the usage fault's code and text. The default `--episode` reads the
/// process id and the wall clock.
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
