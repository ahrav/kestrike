use std::ffi::OsString;
use std::fs;

use kestrike_tools::args::Parsed;
use kestrike_tools::fis_controller::{Real, entry, read, run};
use kestrike_tools::hardware_lane::episode_name;
use kestrike_tools::host_stop::Files;
use kestrike_tools::json::{self, Text};
use kestrike_tools::python::repr_float;

use super::process::Fixture;
use super::rejections::Row;
use super::{Inputs, delivered, tree};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entered {
    pub(crate) code: Option<i32>,
    pub(crate) out: String,
    pub(crate) err: String,
}

impl Entered {
    pub(crate) fn error_line(&self) -> Option<&str> {
        self.err
            .lines()
            .find_map(|line| line.split_once(": error: ").map(|(_, words)| words))
    }
}

/// The entry's exit code and the bytes it wrote to standard output and standard error.
pub(crate) fn enter_bytes(
    args: &[OsString],
    environ: &[(OsString, OsString)],
) -> (u8, Vec<u8>, Vec<u8>) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = entry(
        &tree(),
        args,
        &environ.to_vec(),
        &mut out,
        &mut err,
        delivered(),
    );
    (code, out, err)
}

pub(crate) fn enter(args: &[OsString], environ: &[(OsString, OsString)]) -> Entered {
    let (code, out, err) = enter_bytes(args, environ);
    Entered {
        code: Some(i32::from(code)),
        out: String::from_utf8(out).expect("the lines are UTF-8"),
        err: String::from_utf8(err).expect("the lines are UTF-8"),
    }
}

/// The entry runs `args` against `files` and uses `aws` as the seam command.
pub(crate) fn enter_over(
    args: &[OsString],
    environ: &[(OsString, OsString)],
    aws: &str,
    files: &impl Files,
) -> Entered {
    let environ = environ.to_vec();
    let command = match read(&tree(), &environ, args) {
        Parsed::Run(command) => command,
        other => panic!("the command's words are read, not {other:?}"),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut seam = Real::new(&Text::from(aws));
    let code = run(
        &mut seam,
        files,
        &tree(),
        &command,
        &environ,
        &mut out,
        &mut err,
        delivered(),
    );
    Entered {
        code: Some(i32::from(code)),
        out: String::from_utf8(out).expect("the lines are UTF-8"),
        err: String::from_utf8(err).expect("the lines are UTF-8"),
    }
}

fn os(text: &Text) -> OsString {
    text.to_os().expect("an argument")
}

pub(crate) fn table_args(fixture: &Fixture, inputs: &Inputs) -> Vec<OsString> {
    fs::write(fixture.at("operator.json"), json::line(&inputs.operator)).expect("the contract");
    fs::write(
        fixture.at("fis-profiles.json"),
        json::line(&inputs.profiles),
    )
    .expect("the profiles");
    let campaign = inputs.names.len() > 1;
    let path = |name: &str| fixture.at(name).into_os_string();
    let mut args: Vec<OsString> = vec![
        OsString::from(if campaign { "campaign" } else { "episode" }),
        "--operator".into(),
        path("operator.json"),
        "--manifest".into(),
        path("fis-profiles.json"),
        "--artifacts".into(),
        path("artifacts"),
        "--observer".into(),
        path("observer"),
        "--custody".into(),
        path("custody"),
        "--hardware-manifest".into(),
        fixture.hardware_manifest.clone().into_os_string(),
        "--aws".into(),
        fixture.aws_word().into(),
        "--lane".into(),
        fixture.lane_word().into(),
        "--episode".into(),
        os(&inputs.episode),
        "--poll".into(),
        os(&inputs.poll),
        "--kill-grace-seconds".into(),
        repr_float(inputs.grace).into(),
        "--aws-seconds".into(),
        repr_float(inputs.aws_seconds).into(),
    ];
    if campaign {
        let names: Vec<String> = inputs.names.iter().map(Text::to_string).collect();
        args.extend(["--profiles".into(), names.join(" ").into()]);
        args.extend(["--budget-seconds".into(), "1000000000".into()]);
    } else {
        args.extend(["--profile".into(), os(&inputs.names[0])]);
    }
    args
}

pub(crate) fn table_expected(row: &Row, inputs: &Inputs) -> Result<String, String> {
    let poll = row
        .changes
        .iter()
        .any(|(input, _, _)| *input == super::Input::Poll);
    if poll {
        return Err(format!("argument --poll: {}", row.sentence));
    }
    if let Err(refusal) = episode_name(&inputs.episode) {
        return Err(format!("argument --episode: {refusal}"));
    }
    Ok(format!("rejected input: Rejected: {}\n", row.sentence))
}

pub(crate) const UNREADABLE: &str = r#"{"profile": "fis-read", "role": "owner", "episode": "x"}"#;

pub(crate) fn spelled(args: &mut [OsString], option: &str, given: OsString) {
    let at = args
        .iter()
        .position(|arg| arg == option)
        .expect("the words name the option");
    args[at + 1] = given;
}
