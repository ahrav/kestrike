use std::ffi::OsString;
use std::fs;
use std::path::Path;

use kestrike_tools::fis_controller::entry;
use kestrike_tools::hardware_lane::episode_name;
use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::python::repr_float;

use super::process::{Fixture, LIMIT};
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
        self.err.lines().find_map(|line| line.split_once(": error: ").map(|(_, words)| words))
    }
}

pub(crate) fn enter(args: &[OsString], environ: &[(OsString, OsString)]) -> Entered {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = entry(&tree(), args, &environ.to_vec(), &mut out, &mut err, delivered());
    Entered {
        code: Some(i32::from(code)),
        out: String::from_utf8(out).expect("the lines are UTF-8"),
        err: String::from_utf8(err).expect("the lines are UTF-8"),
    }
}

pub(crate) fn script(
    fixture: &mut Fixture,
    args: &[OsString],
    environ: &[(OsString, OsString)],
) -> Entered {
    let python = OsString::from("/usr/bin/python3");
    let program = tree().join("scripts/fis-controller.py").into_os_string();
    fixture.program = Some(vec![python, program]);
    let (status, out, err) = fixture.start(args, environ).wait(LIMIT);
    fixture.program = None;
    Entered {
        code: status.code(),
        out,
        err,
    }
}

fn os(text: &Text) -> OsString {
    text.to_os().expect("an argument")
}

pub(crate) fn table_args(fixture: &Fixture, inputs: &Inputs) -> Vec<OsString> {
    fs::write(fixture.at("operator.json"), json::line(&inputs.operator)).expect("the contract");
    fs::write(fixture.at("fis-profiles.json"), json::line(&inputs.profiles)).expect("the profiles");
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
        fixture.aws.clone().into_os_string(),
        "--lane".into(),
        fixture.lane.clone().into_os_string(),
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
    let poll = row.changes.iter().any(|(input, _, _)| *input == super::Input::Poll);
    if poll {
        return Err(format!("argument --poll: {}", row.sentence));
    }
    if let Err(refusal) = episode_name(&inputs.episode) {
        return Err(format!("argument --episode: {refusal}"));
    }
    Ok(format!("rejected input: Rejected: {}\n", row.sentence))
}

pub(crate) fn shown(fixture: &Fixture, text: &str) -> String {
    fixture.scratch.norm(text)
}

pub(crate) fn value_of(path: &Path) -> Value {
    super::value(&fs::read_to_string(path).expect("the file reads"))
}
