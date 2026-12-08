//! `scan` derives the digest, the section headers, the function symbols and each site's words from one
//! read of the executable. `scan` builds the report's head before that read, so a refused executable
//! still has a report.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::children::{demangle, os_error, tool_version};
use super::declaration::Site;
use super::elf::{EM_AARCH64, Function, functions, sections};
use super::extent::site_extent;
use super::judge::{LIMITS, REFUSED, judge};
use super::refusal::{End, Refusal};
use crate::environ::{self, Environ};
use crate::fixtures;
use crate::json::{Object, Value};
use crate::paths::pure_bytes;
use crate::python;
use crate::text::{Text, text};

/// The exit code, the report and, where the scan reached the executable's sites, the extents record of
/// one scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Scanned {
    code: u8,
    report: Value,
    extents: Option<Value>,
}

impl Scanned {
    pub fn code(&self) -> u8 {
        self.code
    }

    pub fn report(&self) -> &Value {
        &self.report
    }

    pub fn extents(&self) -> Option<&Value> {
        self.extents.as_ref()
    }
}

fn texts(items: &[Text]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

pub(super) fn ci(environ: &Environ) -> Value {
    let mut ci = Object::new();
    for key in ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"] {
        let value =
            environ::get(environ, key).map_or(Value::Null, |v| Value::String(Text::from_os(v)));
        ci.insert(key, value);
    }
    Value::Object(ci)
}

/// `read_pure` opens the file `path` names with its empty and `.` components dropped, reads it to EOF
/// through that descriptor and calls `close` once, also after a failed read.
///
/// # Errors
///
/// `read_pure` returns [`os_error`]'s statement for an open, read or close error. A close error takes
/// precedence over a read error. The statement names the path as opened.
pub(super) fn read_pure(
    path: &OsStr,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Vec<u8>, Text> {
    let pure = PathBuf::from(OsString::from_vec(pure_bytes(path.as_bytes())));
    let stated = |error: io::Error| os_error(&error, &Text::from_os(pure.as_os_str()));
    let mut file = File::open(&pure).map_err(stated)?;
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    close(file).map_err(stated)?;
    read.map_err(stated)?;
    Ok(bytes)
}

/// `scan` asks the demangler's first word for its version, builds the report's head, then reads
/// `executable` through [`read_pure`]. It refuses, with code [`REFUSED`] and no extents record, an
/// executable whose read returns an error, one whose digest differs from the `sha256` member of an
/// `identity` object, whatever that member's type, one that [`sections`] or [`functions`] refuses, and
/// one whose names the demangler fails on. Otherwise the extents record holds [`site_extent`] for each
/// declared site, matched by the demangled name, the report takes its `sites` and `credited` from
/// [`judge`] over that record, and [`Scanned::code`] is that judgment's code. Where several function
/// symbols share an address, a call to that address takes the last one's name.
///
/// # Errors
///
/// `scan` propagates errors from [`tool_version`] and outer errors from [`demangle`].
pub fn scan(
    executable: &OsStr,
    sites: &[Site],
    demangler: &[Text],
    identity: Option<&Value>,
    environ: &Environ,
) -> Result<Scanned, End> {
    let mut named = Object::new();
    named.insert("command", texts(demangler));
    named.insert(
        "version",
        tool_version(demangler, environ)?.map_or(Value::Null, |lines| texts(&lines)),
    );
    let mut report = Object::new();
    report.insert("executable", Value::String(Text::from_os(executable)));
    report.insert(
        "declaration",
        Value::Array(
            sites
                .iter()
                .map(|site| Value::Object(site.object().clone()))
                .collect(),
        ),
    );
    report.insert("ci", ci(environ));
    report.insert("demangler", Value::Object(named));
    report.insert("identity", identity.cloned().unwrap_or(Value::Null));
    report.insert(
        "limits",
        Value::Array(
            LIMITS
                .iter()
                .map(|limit| Value::String(Text::from(*limit)))
                .collect(),
        ),
    );
    report.insert("credited", Value::Bool(false));
    let refused = |mut report: Object, reason: Text| {
        report.insert("reason", Value::String(reason));
        Ok(Scanned {
            code: REFUSED,
            report: Value::Object(report),
            extents: None,
        })
    };
    let image = match read_pure(executable, fixtures::close) {
        Ok(image) => image,
        Err(statement) => {
            return refused(report, text!("unreadable executable: ", statement));
        }
    };
    let digest = Text::from(python::hexdigest(&image));
    report.insert("sha256", Value::String(digest.clone()));
    if let Some(Value::Object(identity)) = identity
        && let Some(hashed) = identity.get("sha256")
        && *hashed != Value::String(digest.clone())
    {
        let reason = text!(
            "the build identity hashed ",
            python::str_of(hashed),
            ", the scanned executable is ",
            digest
        );
        return refused(report, reason);
    }
    let headers = match sections(&image, &[EM_AARCH64]) {
        Ok(headers) => headers,
        Err(refusal) => return refused(report, refusal.sentence().clone()),
    };
    let symbols = match functions(&image, &headers) {
        Ok(symbols) => symbols,
        Err(refusal) => return refused(report, refusal.sentence().clone()),
    };
    let mangled: Vec<&str> = symbols.iter().map(Function::name).collect();
    let names = match demangle(&mangled, demangler, environ)? {
        Ok(names) => names,
        Err(refusal) => return refused(report, refusal.sentence().clone()),
    };
    report.insert("machine", Value::String(Text::from("aarch64")));
    let mut by_name: HashMap<Text, Vec<&Function>> = sites
        .iter()
        .map(|site| (site.symbol().clone(), Vec::new()))
        .collect();
    let mut addresses = HashMap::new();
    for (symbol, name) in symbols.iter().zip(names) {
        if let Some(matches) = by_name.get_mut(&name) {
            matches.push(symbol);
        }
        addresses.insert(symbol.value(), name);
    }
    let mut by_site = Object::new();
    for site in sites {
        let matches = by_name.get(site.symbol()).map_or(&[][..], Vec::as_slice);
        let extent = site_extent(&image, &headers, site, matches, &addresses);
        by_site.insert(site.site().clone(), extent);
    }
    let mut extents = Object::new();
    extents.insert("machine", Value::String(Text::from("aarch64")));
    extents.insert("sha256", Value::String(digest));
    extents.insert("sites", Value::Object(by_site));
    let extents = Value::Object(extents);
    let judgment = judge(&extents, sites).map_err(super::Malformed::end)?;
    report.insert("sites", Value::Array(judgment.entries().to_vec()));
    report.insert("credited", Value::Bool(judgment.credited()));
    Ok(Scanned {
        code: judgment.code(),
        report: Value::Object(report),
        extents: Some(extents),
    })
}

/// `write_output` replaces or creates the regular file at `path` with `text` through
/// [`write_receipt`](crate::hit_gate::write_receipt). The caller trusts the directory of `path` and
/// each directory above it.
///
/// # Errors
///
/// On error, `write_output` returns [`End::Refused`] with the writer's sentence, which opens with
/// `--output` whatever option named `path`.
pub fn write_output(path: &Path, text: &str) -> Result<(), End> {
    crate::hit_gate::write_receipt(path, text)
        .map_err(|refusal| End::Refused(Refusal::new(refusal.sentence().clone())))
}
