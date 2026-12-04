use std::ffi::OsString;

use super::run::{Run, decoded, exited, read};
use super::{REJECTED, Stop};
use crate::json::{self, Value};
use crate::python;
use crate::text::{Text, text};

/// The members of a package that [`metadata`] requires as texts, in the order it checks them.
const MEMBERS: [&str; 3] = ["name", "version", "manifest_path"];

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: Text,
    pub version: Text,
    pub manifest_path: Text,
    pub source: Option<Value>,
}

/// `metadata` runs `<cargo> metadata --format-version 1` through [`supervise`](super::supervise) into
/// `metadata.stdout` and `metadata.stderr` of the run directory and returns the packages of its output.
///
/// # Errors
///
/// A nonzero status yields `cargo metadata exited <status>`. At status 0, a `packages` error yields
/// `cargo metadata exited 0: <reason>`. Both refusals use [`REJECTED`]. A required member with a
/// non-string value gives the reason `a package lacks a name, version or manifest_path`. A Cargo that
/// cannot start, a run before [`Run::open`] and an unreadable output file are faults.
pub fn metadata(run: &Run<'_>) -> Result<Vec<Package>, Stop> {
    let argv = [
        run.request().cargo.clone(),
        OsString::from("metadata"),
        OsString::from("--format-version"),
        OsString::from("1"),
    ];
    let (status, out) = exited(run, "metadata", &argv)?;
    if status != 0 {
        return Err(Stop::refused(
            REJECTED,
            text!("cargo metadata exited ", status),
        ));
    }
    let output = decoded(&read("metadata", &out)?);
    packages(&output).map_err(|reason| {
        Stop::refused(
            REJECTED,
            text!("cargo metadata exited ", status, ": ", reason),
        )
    })
}

/// `packages` checks each package's members in the order of [`MEMBERS`] and stops at the first that
/// is absent or no text.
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
        Some(listed) => python::iterated(&listed)
            .ok_or_else(|| text!("the member packages is no list"))?
            .into_owned(),
        None => return Err(text!("the output has no member packages")),
    };
    let mut packages = Vec::with_capacity(listed.len());
    for package in listed {
        let Value::Object(mut package) = package else {
            return Err(text!("a package is no object"));
        };
        let mut texts = Vec::with_capacity(MEMBERS.len());
        for key in MEMBERS {
            match package.remove(key) {
                Some(Value::String(member)) => texts.push(member),
                Some(_) => return Err(text!("a package lacks a name, version or manifest_path")),
                None => return Err(text!("a package has no member ", key)),
            }
        }
        let [name, version, manifest_path] =
            <[Text; 3]>::try_from(texts).expect("one text for each member");
        packages.push(Package {
            name,
            version,
            manifest_path,
            source: package.remove("source"),
        });
    }
    Ok(packages)
}
