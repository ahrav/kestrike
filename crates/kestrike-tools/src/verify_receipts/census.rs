//! [`census_judgment`] asks the tool `classify-atomics check` for the atomic-site census's
//! judgment of the catalog's shape-valid records against the declared inventory.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::fault::Fault;
use super::records::records_of;
use super::report::Refusal;
use super::shapes::check_shape;
use super::values::{member, said};
use crate::json::{self, Object, Text, Value};
use crate::python;
use crate::temp_dir::make_temp_dir;
use crate::text::text;

const TOOL: &str = "classify-atomics";

fn crash(reason: String) -> Fault {
    Fault::new("Crash", reason)
}

/// `admitted` is the catalog `classify-atomics` reads: each record [`check_shape`] passes, with
/// its `id`, `job`, `tests` and the `test` of each of its controls.
fn admitted(catalog: &Value, fuzz: &[Text]) -> Result<Value, Fault> {
    let mut records = Vec::new();
    for record in records_of(catalog)? {
        if check_shape(record, fuzz).is_some() {
            continue;
        }
        let mut kept = Object::new();
        for name in ["id", "job", "tests"] {
            kept.insert(name, member(record, name)?.clone());
        }
        let controls = super::values::items(member(record, "controls")?, "controls")?
            .iter()
            .map(|control| {
                let mut test = Object::new();
                test.insert("test", member(control, "test")?.clone());
                Ok(Value::Object(test))
            })
            .collect::<Result<_, Fault>>()?;
        kept.insert("controls", Value::Array(controls));
        records.push(Value::Object(kept));
    }
    let mut catalog = Object::new();
    catalog.insert("records", Value::Array(records));
    Ok(Value::Object(catalog))
}

fn refusals_match(document: &Object, code: i32) -> bool {
    let lists = ["refusals", "reported"]
        .iter()
        .all(|key| matches!(document.get(key), Some(Value::Array(_))));
    let refused =
        matches!(document.get("refusals"), Some(Value::Array(items)) if !items.is_empty());
    (code == 0 || code == 1) && lists && (code == 1) == refused
}

/// `document` starts `bash scripts/tool.sh classify-atomics check --catalog FILE --inventory
/// FILE`, each FILE a file of a new private directory that holds its value as JSON, with standard
/// input from the null device. `document` attempts to remove the directory and its files before
/// it validates the output, and ignores the removal's error.
fn document(top: &Path, catalog: Value, inventory: &Value) -> Result<Object, Fault> {
    let shown = format!("bash scripts/tool.sh {TOOL} check");
    let directory = make_temp_dir(&format!("{TOOL}-"), &std::env::temp_dir())
        .map_err(|error| crash(format!("{shown} cannot start: {error}")))?;
    let ran = (|| {
        let mut command = Command::new("bash");
        command
            .arg(top.join("scripts/tool.sh"))
            .args([TOOL, "check"]);
        for (name, value) in [("catalog", &catalog), ("inventory", inventory)] {
            let path = directory.join(format!("{name}.json"));
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| Fault::system(&path, &error))?;
            file.write_all(json::line(value).as_bytes())
                .map_err(|error| Fault::system(&path, &error))?;
            command.arg(format!("--{name}")).arg(OsString::from(path));
        }
        command
            .stdin(Stdio::null())
            .output()
            .map_err(|error| crash(format!("{shown} cannot start: {error}")))
    })();
    let _ = fs::remove_dir_all(&directory);
    let run = ran?;
    let code = python::returncode(run.status);
    let parsed = std::str::from_utf8(&run.stdout)
        .ok()
        .and_then(|out| json::parse(out).ok());
    let errors = String::from_utf8_lossy(&run.stderr);
    let last = errors.lines().last().unwrap_or_default();
    match parsed {
        Some(Value::Object(document)) if refusals_match(&document, code) => Ok(document),
        Some(Value::Object(document)) if code == 2 => match document.get("error") {
            Some(Value::String(error)) => Err(crash(format!("{shown} exited 2: {error}"))),
            _ => Err(crash(format!("{shown} exited {code}: {last}"))),
        },
        _ => Err(crash(format!("{shown} exited {code}: {last}"))),
    }
}

/// `census_judgment` returns each census refusal under the code `census`, recorded by its
/// surface with the reason `<code>: <reason>`, and the needs-kernel obligations the census
/// reports.
///
/// # Errors
///
/// `census_judgment` returns a `Crash` fault if the command fails to run, exits outside 0 or 1,
/// or prints anything but a JSON object whose `refusals` and `reported` are arrays, `refusals`
/// nonempty exactly at exit 1. It returns a `KeyError` fault for a refusal that lacks `surface`,
/// `code` or `reason`.
pub(super) fn census_judgment(
    top: &Path,
    catalog: &Value,
    inventory: &Value,
    fuzz: &[Text],
) -> Result<(Vec<Refusal>, Value), Fault> {
    let document = document(top, admitted(catalog, fuzz)?, inventory)?;
    let mut refusals = Vec::new();
    if let Some(Value::Array(found)) = document.get("refusals") {
        for refusal in found {
            let reason = text!(
                said(member(refusal, "code")?),
                ": ",
                said(member(refusal, "reason")?)
            );
            refusals.push(Refusal {
                code: "census",
                record: member(refusal, "surface")?.clone(),
                reason,
            });
        }
    }
    let reported = document.get("reported").cloned().unwrap_or(Value::Null);
    Ok((refusals, reported))
}
