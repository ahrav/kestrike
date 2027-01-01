use std::ffi::OsString;

use super::run::{OUTPUT_BYTES, Run, decoded, exited, read};
use super::{REJECTED, Stop};
use crate::json::{self, Value};
use crate::text::{Text, text};

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: Text,
    pub version: Text,
    pub manifest_path: Text,
    pub source: Option<Value>,
    /// Cargo's identifier of the package, where the output states one as a text: the text by which
    /// the artifact messages of a build name the package.
    pub id: Option<Text>,
}

/// `metadata` runs `<cargo> metadata --format-version 1` through [`supervise`](super::supervise) into
/// `metadata.stdout` and `metadata.stderr` of the run directory and returns the packages of its output.
///
/// # Errors
///
/// A nonzero status yields `cargo metadata exited <status>`. At status 0, a `packages` error yields
/// `cargo metadata exited 0: <reason>`. Both refusals use [`REJECTED`]. A required member with a
/// non-string value gives the reason `a package lacks a name, version or manifest_path`. A Cargo that
/// cannot start, a run before [`Run::open`] and an unreadable output file are faults; an output
/// that is no regular file, and one longer than [`OUTPUT_BYTES`], is such a file.
pub fn metadata(run: &Run<'_>) -> Result<Vec<Package>, Stop> {
    let mut argv = vec![
        run.request().cargo.clone(),
        OsString::from("metadata"),
        OsString::from("--format-version"),
        OsString::from("1"),
    ];
    if run.is_locked() {
        argv.push(OsString::from("--locked"));
    }
    let (status, out) = exited(run, "metadata", &argv)?;
    if status != 0 {
        return Err(Stop::refused(
            REJECTED,
            text!("cargo metadata exited ", status),
        ));
    }
    let output = decoded(&read("metadata", &out, OUTPUT_BYTES)?);
    packages(&output).map_err(|reason| {
        Stop::refused(
            REJECTED,
            text!("cargo metadata exited ", status, ": ", reason),
        )
    })
}

/// `packages` checks each package's `name`, `version` and `manifest_path` in that order and stops at the
/// first that is absent or no text. An `id` that is absent or no text is no error: the package then
/// holds none. An empty object or text under `packages` holds no package, and any
/// other object or text yields the error `a package is no object`.
fn packages(output: &Text) -> Result<Vec<Package>, Text> {
    let parsed = output
        .to_str()
        .map(json::parse)
        .expect("a decoded output holds no surrogate")
        .map_err(|error| text!("the output is no JSON: ", error.to_string()))?;
    let Value::Object(mut top) = parsed else {
        return Err(text!("the output is no JSON object"));
    };
    let listed = match top.remove("packages") {
        Some(Value::Array(listed)) => listed,
        Some(Value::Object(object)) if object.is_empty() => Vec::new(),
        Some(Value::String(text)) if text.is_empty() => Vec::new(),
        Some(Value::Object(_) | Value::String(_)) => return Err(text!("a package is no object")),
        Some(_) => return Err(text!("the member packages is no list")),
        None => return Err(text!("the output has no member packages")),
    };
    let mut packages = Vec::with_capacity(listed.len());
    for package in listed {
        let Value::Object(mut package) = package else {
            return Err(text!("a package is no object"));
        };
        let mut member = |key: &str| match package.remove(key) {
            Some(Value::String(member)) => Ok(member),
            Some(_) => Err(text!("a package lacks a name, version or manifest_path")),
            None => Err(text!("a package has no member ", key)),
        };
        let name = member("name")?;
        let version = member("version")?;
        let manifest_path = member("manifest_path")?;
        let id = match package.remove("id") {
            Some(Value::String(id)) => Some(id),
            _ => None,
        };
        packages.push(Package {
            name,
            version,
            manifest_path,
            source: package.remove("source"),
            id,
        });
    }
    Ok(packages)
}
