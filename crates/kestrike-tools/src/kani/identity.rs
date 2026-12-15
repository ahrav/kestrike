//! The Kani identity: the version `cargo kani --version` prints, the toolchain Kani compiles with, the
//! digest of `cargo-kani`, and the install digests of the bundle tree under the Kani home and of the
//! toolchain tree behind its `toolchain` link. [`identity`] writes the record and its pin lines into
//! the evidence directory; [`check_identity`] holds a record to the declaration and, on the lane's
//! host, to the provisioned paths and to the files as they stand.
//!
//! `identity` trusts the Kani home and the `cargo-kani` path its starter names, which it starts,
//! hashes and walks by name, and the evidence directory, which it makes and writes.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::declaration::Declaration;
use super::output::{cbmc_versions, listed};
use super::{compared, declaration};
use crate::genmc::identity::recorded_gap;
use crate::genmc::refusal::{Error, lookup, member, tool_failure};
use crate::hit_gate::write_receipt;
use crate::install_digest::install_digest;
use crate::json::{self, Object, Value};
use crate::ownership::PathError;
use crate::paths::pure_os;
use crate::python::{hexdigest, repr, str_of};
use crate::text::{Text, newlines, strip_str};

/// `identity` takes `cargo-kani` from its caller and requires the other three under the bundle.
pub const BINARIES: [&str; 4] = [
    "bin/cargo-kani",
    "bin/kani-compiler",
    "bin/kani-driver",
    "bin/cbmc",
];

pub fn bundle(home: &Path, version: &str) -> PathBuf {
    pure(&home.join(format!("kani-{version}")))
}

fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_os(path.as_os_str().as_bytes())))
}

/// `sha256` reads the file at `path` whole.
///
/// # Errors
///
/// [`Error::Os`] for a failed open or read.
pub fn sha256(path: &Path) -> Result<String, Error> {
    let bytes = fs::read(path).map_err(|error| os(path, error))?;
    Ok(hexdigest(&bytes))
}

fn digest(root: &Path) -> Result<(String, usize), Error> {
    let found = install_digest(root).map_err(|error| tool_failure(error.to_string()))?;
    Ok((found.sha256().to_owned(), found.files()))
}

/// `identity` starts `<cargo_kani> kani --version`, records the identity of the bundle of the
/// declared release under `kani_home`, writes `identity.json` and `pins.txt` into `evidence`, which
/// it makes with its parents, and returns the line that names the written record.
///
/// # Errors
///
/// A tool failure for a bundle that lacks its toolchain file or a file of `BINARIES[1..]`, or whose
/// `toolchain` entry is no link to a directory; [`Error::Os`] for a failed start, read or directory
/// creation; and the refusal of a write.
pub fn identity(
    top: &Path,
    kani_home: &Path,
    cargo_kani: &Path,
    evidence: &Path,
) -> Result<Vec<u8>, Error> {
    let expected = declaration(top)?;
    let home = bundle(kani_home, &expected.kani);
    let environ = std::env::vars_os().collect();
    crate::process::refuse_ignored_sigchld().map_err(tool_failure)?;
    let child = crate::git::spawned(&environ, cargo_kani, |command| {
        command
            .args(["kani", "--version"])
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| os(cargo_kani, error))?;
    let reported = super::bounded(child, "cargo-kani kani --version")?;
    let decoded = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .map(|text| newlines(text.to_owned()))
            .map_err(|error| Error::Value(super::judge::decode_error(bytes, &error)))
    };
    decoded(&reported.stderr)?;
    let reported = decoded(&reported.stdout)?;
    let shown = home.display();
    let toolchain = home.join("rust-toolchain-version");
    if !toolchain.is_file() {
        return Err(tool_failure(format!(
            "{shown} holds no Kani {} bundle",
            expected.kani
        )));
    }
    for name in &BINARIES[1..] {
        if !home.join(name).is_file() {
            return Err(tool_failure(format!("{shown} holds no {name}")));
        }
    }
    let link = home.join("toolchain");
    let compiler = fs::canonicalize(&link).unwrap_or_else(|_| link.clone());
    if !link.is_symlink() || !compiler.is_dir() {
        return Err(tool_failure(format!(
            "{shown}/toolchain is no link to an installed toolchain"
        )));
    }
    let named = fs::read(&toolchain).map_err(|error| os(&toolchain, error))?;
    let named = decoded(&named)?;
    let (bundle_sha, bundle_files) = digest(&home)?;
    let (compiler_sha, compiler_files) = digest(&compiler)?;
    let record = object([
        ("version", text(strip_str(&reported))),
        ("toolchain", text(strip_str(&named))),
        (
            "cargo_kani",
            object([
                ("path", Value::String(Text::from_os(cargo_kani.as_os_str()))),
                ("sha256", text(&sha256(cargo_kani)?)),
            ]),
        ),
        ("bundle", installed(&home, bundle_sha, bundle_files)),
        (
            "compiler",
            installed(&compiler, compiler_sha, compiler_files),
        ),
    ]);
    DirBuilder::new()
        .recursive(true)
        .create(evidence)
        .map_err(Error::Os)?;
    let written = pure(&evidence.join("identity.json"));
    write(
        &written,
        &format!("{}\n", json::indented_by_nonfinite(&record, 2)),
    )?;
    write(
        &evidence.join("pins.txt"),
        &format!("{}\n", pin_lines(&record)?.join("\n")),
    )?;
    let line = object([(
        "identity",
        Value::String(Text::from_os(written.as_os_str())),
    )]);
    Ok(format!("{}\n", json::line_sorted(&line)).into_bytes())
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn installed(path: &Path, sha256: String, files: usize) -> Value {
    object([
        ("path", Value::String(Text::from_os(path.as_os_str()))),
        ("sha256", Value::String(Text::from(sha256))),
        ("files", Value::Integer(files.into())),
    ])
}

fn os(path: &Path, error: io::Error) -> Error {
    Error::Os(io::Error::new(error.kind(), PathError::new(path, error)))
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

/// `pin_lines` gives the provenance lines `pins.txt` holds for the identity `record`. The first line
/// pairs the `cargo-kani` digest with the first line of `version` where it is truthy, or with `Kani`;
/// the others name the toolchain, the bundle tree and the compiler tree, in that order.
///
/// # Errors
///
/// `pin_lines` returns [`Error::Key`] for a missing member and [`Error::Type`] where `version` is
/// truthy and no string.
pub fn pin_lines(record: &Value) -> Result<Vec<String>, Error> {
    let field = |name: &str, key: &str| -> Result<Text, Error> {
        Ok(str_of(member(member(record, name)?, key)?))
    };
    let version = member(record, "version")?;
    let first = if crate::python::truthy(version) {
        let Value::String(version) = version else {
            return Err(Error::Type(
                "the identity's version is no string".to_owned(),
            ));
        };
        version.splitlines().into_iter().next().unwrap_or_default()
    } else {
        Text::from("Kani")
    };
    Ok(vec![
        format!(
            "- {first}; cargo-kani sha256 {}",
            field("cargo_kani", "sha256")?
        ),
        format!("- toolchain {}", str_of(member(record, "toolchain")?)),
        format!(
            "- bundle tree sha256 {} over {} files at {}",
            field("bundle", "sha256")?,
            field("bundle", "files")?,
            field("bundle", "path")?
        ),
        format!(
            "- toolchain tree sha256 {} over {} files at {}",
            field("compiler", "sha256")?,
            field("compiler", "files")?,
            field("compiler", "path")?
        ),
    ])
}

/// `Host` says where a record is checked: on the lane's host, with the `--kani-home` and
/// `--cargo-kani` the lane provisioned, or away from it, where the record alone is read.
pub enum Host<'a> {
    Lane {
        kani_home: &'a Path,
        cargo_kani: &'a Path,
    },
    Away,
}

/// `check_identity` refuses a record of another Kani release or CBMC than the declared one, and a
/// record whose `cargo_kani`, `bundle` or `compiler` names no path or no SHA-256. On the lane's host
/// it compares the recorded `cargo_kani` and bundle paths, as written, with the provisioned pair
/// before it hashes or walks any file, then runs [`check_installed`].
///
/// # Errors
///
/// `check_identity` returns a tool failure for a release, CBMC or provisioned-path mismatch and for
/// a missing path or SHA-256, and [`Error::Type`] where `record` is no object or its `version` is no
/// string.
pub fn check_identity(expected: &Declaration, record: &Value, host: &Host) -> Result<(), Error> {
    let version = lookup(record, "version")?;
    let kani = &expected.kani;
    let prefix = format!("Kani Rust Verifier {kani} ");
    let leads = match version {
        None => false,
        Some(Value::String(version)) => version.starts_with(&Text::from(prefix.as_str())),
        Some(_) => {
            return Err(Error::Type(
                "the identity's version is no string".to_owned(),
            ));
        }
    };
    if !leads {
        let shown = version.map_or_else(|| "None".to_owned(), repr);
        return Err(tool_failure(format!(
            "Kani reports {shown}, declared {kani}"
        )));
    }
    for name in ["cargo_kani", "bundle", "compiler"] {
        if let Some(gap) = recorded_gap(record, name, "sha256", "path")? {
            return Err(tool_failure(format!("the Kani identity {gap}")));
        }
    }
    if let Host::Lane {
        kani_home,
        cargo_kani,
    } = host
    {
        let recorded = (
            str_of(member(member(record, "cargo_kani")?, "path")?),
            str_of(member(member(record, "bundle")?, "path")?),
        );
        let matches = !kani_home.as_os_str().is_empty()
            && !cargo_kani.as_os_str().is_empty()
            && recorded.0 == Text::from_os(cargo_kani.as_os_str())
            && recorded.1 == Text::from_os(bundle(kani_home, kani).as_os_str());
        if !matches {
            return Err(tool_failure(format!(
                "the Kani identity names {} and {}, not the provisioned {} and {}",
                recorded.0,
                recorded.1,
                cargo_kani.display(),
                kani_home.display()
            )));
        }
        check_installed(record)?;
    }
    let Some(Value::String(version)) = version else {
        unreachable!("the version led with the declared release");
    };
    let lines: Vec<String> = version
        .splitlines()
        .iter()
        .map(|line| line.to_string())
        .collect();
    let cbmc = cbmc_versions(lines.iter().map(String::as_str));
    let Some((bundled, _)) = compared(kani) else {
        return Err(Error::Key(Text::from(kani.as_str()).repr()));
    };
    if cbmc != [bundled] {
        return Err(tool_failure(format!(
            "the identified Kani reports CBMC {}; the cbmc arguments were compared under Kani {kani} \
             with CBMC {bundled}",
            listed(cbmc.iter().map(String::as_str))
        )));
    }
    Ok(())
}

/// `check_installed` refuses a record whose `cargo-kani`, bundle or toolchain on this host changed
/// since the identity was taken: the digest of `cargo-kani`, the install digest of the bundle, and
/// the resolved `toolchain` link of the bundle with the install digest of the tree it names.
///
/// # Errors
///
/// `check_installed` returns a tool failure at the first mismatch and the error of a failed read or
/// walk.
pub fn check_installed(record: &Value) -> Result<(), Error> {
    let path = |name: &str| -> Result<(PathBuf, Option<Value>), Error> {
        let entry = lookup(record, name)?.cloned().unwrap_or(Value::Null);
        let path = match lookup(&entry, "path")? {
            Some(Value::String(path)) => PathBuf::from(path.to_os().unwrap_or_default()),
            _ => PathBuf::new(),
        };
        Ok((path, lookup(&entry, "sha256")?.cloned()))
    };
    let same = |found: &str, recorded: &Option<Value>| matches!(recorded, Some(Value::String(recorded)) if *recorded == found);
    let (tool, recorded) = path("cargo_kani")?;
    if !tool.is_file() || !same(&sha256(&tool)?, &recorded) {
        return Err(tool_failure(
            "cargo-kani changed since the identity was taken".to_owned(),
        ));
    }
    let (home, recorded) = path("bundle")?;
    if !home.is_dir() || !same(&digest(&home)?.0, &recorded) {
        return Err(tool_failure(format!(
            "the Kani bundle at {} changed since the identity was taken",
            home.display()
        )));
    }
    let (compiler, recorded) = path("compiler")?;
    let link = home.join("toolchain");
    let resolved = fs::canonicalize(&link).unwrap_or(link);
    if resolved != compiler || !compiler.is_dir() || !same(&digest(&compiler)?.0, &recorded) {
        return Err(tool_failure(format!(
            "the toolchain behind {}/toolchain changed since the identity was taken",
            home.display()
        )));
    }
    Ok(())
}
