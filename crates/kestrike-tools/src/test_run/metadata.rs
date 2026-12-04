use std::ffi::OsString;

use super::run::{Run, decoded, read};
use super::supervise::{Supervised, supervise};
use super::{REJECTED, Stop};
use crate::json::{self, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The members of a package that [`metadata`] requires as texts, in the order it checks them.
const MEMBERS: [&str; 3] = ["name", "version", "manifest_path"];

/// `metadata` runs `<cargo> metadata --format-version 1` through [`supervise`] into `metadata.stdout` and
/// `metadata.stderr` of the run directory and returns the packages of its output, each an object whose
/// `name`, `version` and `manifest_path` are texts.
///
/// # Errors
///
/// A nonzero status yields `cargo metadata exited <status>`. At status 0, a `packages` error yields
/// `cargo metadata exited 0: <reason>`. Both refusals use [`REJECTED`]. A required member with a
/// non-string value gives the reason `a package lacks a name, version or manifest_path`. A Cargo that
/// cannot start, a run before [`Run::open`] and an unreadable output file are faults.
pub fn metadata(run: &Run<'_>) -> Result<Vec<Object>, Stop> {
    let dir = run.dir_or_fault("metadata")?;
    let cargo = &run.request().cargo;
    let argv = [
        cargo.clone(),
        OsString::from("metadata"),
        OsString::from("--format-version"),
        OsString::from("1"),
    ];
    let out = dir.join("metadata.stdout");
    let err = dir.join("metadata.stderr");
    let status = match supervise(run.interrupt(), &argv, &out, &err, None, run.environ())? {
        Supervised::Exited(status) => status,
        Supervised::Unstarted(error) => {
            return Err(Stop::Fault(text!(
                "metadata: ",
                cargo.as_os_str(),
                " cannot start: ",
                error.to_string()
            )));
        }
    };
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
fn packages(output: &Text) -> Result<Vec<Object>, Text> {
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
        let Value::Object(package) = package else {
            return Err(text!("a package is no object"));
        };
        for key in MEMBERS {
            match package.get(key) {
                Some(Value::String(_)) => {}
                Some(_) => return Err(text!("a package lacks a name, version or manifest_path")),
                None => return Err(text!("a package has no member ", key)),
            }
        }
        packages.push(package);
    }
    Ok(packages)
}
