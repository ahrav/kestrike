//! The role's environment file and the longest wait for the role ahead of it, as the lane reads them
//! before it makes the run directory.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::environ::{Environ, first_of_each};
use crate::fis_controller::SystemError;
use crate::fixtures::close;
use crate::hardware_lane::{CHANNEL, OBSERVER_SECONDS, is_environment_name, waits};
use crate::host_stop_controller::os_error_class;
use crate::json::{Object, Value};
use crate::paths;
use crate::python::{hex, iterated};
use crate::text::{Text, newlines, text};
use sha2::{Digest, Sha256};

/// The observer operations a case may wait on, each bounded by [`OBSERVER_SECONDS`]: the readiness
/// poll that overruns its deadline, the acknowledgement, the start, the readiness and the exit events.
pub(super) const OBSERVER_OPERATIONS: u32 = 5;

/// The role a [`role_environment`] file must supply, with the label its refusal names.
#[derive(Clone, Copy, Debug)]
pub(super) struct Supplied<'a> {
    pub(super) role: &'a Object,
    pub(super) label: &'a Text,
}

/// `role_environment` reads the `KESTRIKE_` assignments of the file at `path`, one `NAME=value` per
/// line. Each name keeps its first position and its last value. `role_environment` decodes UTF-8
/// and converts each `\r\n` and lone `\r` to `\n`. It skips lines that Python's `str.strip` leaves
/// empty. Each remaining line must match `ENVIRONMENT_NAME` up to its first `=`. With `supplied`,
/// the file names every input of the role's cases but the two of [`CHANNEL`], and every name of the
/// role's `env`.
///
/// `role_environment` follows links for the first regular-file check, opens the file in nonblocking
/// mode, and checks that the opened file is regular before reading it to its end.
///
/// # Errors
///
/// `role environment <path> ` and then `is not an absolute path`, `is not a regular file`,
/// `is unreadable: <error>`, `line <n> is not an KESTRIKE_ assignment` or
/// `lacks <names> for <label>`; or `UnicodeDecodeError: <text>` for bytes that are no UTF-8.
pub(super) fn role_environment(
    path: &OsStr,
    supplied: Option<Supplied<'_>>,
) -> Result<Vec<(Text, Text)>, Text> {
    let named = text!("role environment ", Text::from_os(path), " ");
    if !path.as_bytes().starts_with(b"/") {
        return Err(text!(named, "is not an absolute path"));
    }
    let irregular = || text!(named, "is not a regular file");
    if !fs::metadata(path).is_ok_and(|status| status.is_file()) {
        return Err(irregular());
    }
    let pure = paths::pure_os(path.as_bytes());
    let pure = Path::new(OsStr::from_bytes(&pure));
    let unreadable = |error: SystemError| text!(named, "is unreadable: ", error.to_string());
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(pure)
        .map_err(|error| unreadable(SystemError::of(&error, &[pure])))?;
    let regular = file
        .metadata()
        .map_err(|error| unreadable(SystemError::of(&error, &[])))?;
    if !regular.is_file() {
        return Err(irregular());
    }
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    let closed = close(file);
    read.and(closed)
        .map_err(|error| unreadable(SystemError::of(&error, &[])))?;
    let decoded = String::from_utf8(bytes).map_err(|error| undecodable(&error))?;
    let mut pairs: Vec<(Text, Text)> = Vec::new();
    let mut places: HashMap<Text, usize> = HashMap::new();
    for (number, line) in newlines(decoded).split('\n').enumerate() {
        let line = Text::from(line);
        if line.strip().is_empty() {
            continue;
        }
        let (name, value) = line.partition(b'=');
        if !line.as_bytes().contains(&b'=') || !is_environment_name(&name) {
            return Err(text!(
                named,
                "line ",
                number + 1,
                " is not an KESTRIKE_ assignment"
            ));
        }
        match places.get(&name) {
            Some(&at) => pairs[at].1 = value,
            None => {
                places.insert(name.clone(), pairs.len());
                pairs.push((name, value));
            }
        }
    }
    if let Some(Supplied { role, label }) = supplied {
        let missing = missing(role, &places)?;
        if !missing.is_empty() {
            let listed: Vec<String> = missing.iter().map(Text::repr).collect();
            return Err(text!(named, "lacks [", listed.join(", "), "] for ", label));
        }
    }
    Ok(pairs)
}

/// `overlaid` keeps the first variable of each name in `environ`; a pair of `pairs` replaces its
/// name's value in place, and `overlaid` appends pairs with new names.
pub(super) fn overlaid(environ: &Environ, pairs: Vec<(Text, Text)>) -> Environ {
    let mut overlaid = first_of_each(environ.clone());
    let mut places: HashMap<OsString, usize> = overlaid
        .iter()
        .enumerate()
        .map(|(at, (name, _))| (name.clone(), at))
        .collect();
    for (name, value) in pairs {
        let os = |text: Text| {
            text.to_os()
                .expect("a pair decoded from UTF-8 holds no surrogate")
        };
        let (name, value) = (os(name), os(value));
        match places.get(&name) {
            Some(&at) => overlaid[at].1 = value,
            None => {
                places.insert(name.clone(), overlaid.len());
                overlaid.push((name, value));
            }
        }
    }
    overlaid
}

/// `missing` lists, sorted, each name that `role` asks of an environment file and `places` lacks.
fn missing(role: &Object, places: &HashMap<Text, usize>) -> Result<Vec<Text>, Text> {
    let unread = |member: &str| text!("the role's ", member, " cannot be read by item");
    let mut required = BTreeSet::new();
    let cases = role
        .get("cases")
        .and_then(iterated)
        .ok_or_else(|| unread("cases"))?;
    for case in cases.iter() {
        let inputs = match case {
            Value::Object(case) => case.get("inputs").and_then(iterated),
            _ => None,
        };
        for name in inputs.ok_or_else(|| unread("inputs"))?.iter() {
            let Value::String(name) = name else {
                return Err(unread("inputs"));
            };
            if !CHANNEL.iter().any(|end| name == end) {
                required.insert(name.clone());
            }
        }
    }
    if let Some(env) = role.get("env") {
        let Value::Object(env) = env else {
            return Err(unread("env"));
        };
        required.extend(env.iter().map(|(name, _)| name.clone()));
    }
    Ok(required
        .into_iter()
        .filter(|name| !places.contains_key(name))
        .collect())
}

/// `undecodable` formats the first UTF-8 error of `error`'s bytes as a Python `UnicodeDecodeError`.
/// The message gives a single invalid byte in hex with its zero-based offset, or an inclusive offset
/// range for several bytes.
pub(super) fn undecodable(error: &std::string::FromUtf8Error) -> Text {
    let bytes = error.as_bytes();
    let fault = error.utf8_error();
    let start = fault.valid_up_to();
    let (end, reason) = match fault.error_len() {
        None => (bytes.len(), "unexpected end of data"),
        Some(1) if matches!(bytes[start], 0x80..=0xc1 | 0xf5..=0xff) => {
            (start + 1, "invalid start byte")
        }
        Some(length) => (start + length, "invalid continuation byte"),
    };
    let place = if end - start == 1 {
        format!("byte 0x{:02x} in position {start}", bytes[start])
    } else {
        format!("bytes in position {start}-{}", end - 1)
    };
    text!(
        "UnicodeDecodeError: 'utf-8' codec can't decode ",
        place,
        ": ",
        reason
    )
}

/// `os_fault` writes `error` as Python writes an `OSError` behind its class name, with `names` as the
/// files the failed call named.
pub(super) fn os_fault(error: &std::io::Error, names: &[&Path]) -> Text {
    let class = os_error_class(error.raw_os_error().unwrap_or(0));
    text!(class, ": ", SystemError::of(error, names).to_string())
}

/// `environment_digest` is the SHA-256 of the file at `path`, as 64 lowercase hexadecimal digits.
/// Each call opens the file independently.
///
/// # Errors
///
/// If opening, reading or closing the file fails, `environment_digest` returns `<class>: <error>`
/// with the corresponding Python `OSError` class.
pub(super) fn environment_digest(path: &OsStr) -> Result<Text, Text> {
    let pure = paths::pure_os(path.as_bytes());
    let pure = Path::new(OsStr::from_bytes(&pure));
    let mut file = File::open(pure).map_err(|error| os_fault(&error, &[pure]))?;
    let mut digest = Sha256::new();
    let mut block = vec![0_u8; 1 << 20];
    let read = loop {
        match file.read(&mut block) {
            Ok(0) => break Ok(()),
            Ok(count) => digest.update(&block[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => break Err(error),
        }
    };
    let closed = close(file);
    read.and(closed).map_err(|error| os_fault(&error, &[]))?;
    Ok(Text::from(hex(&digest.finalize())))
}

/// `readiness_wait` returns the maximum readiness wait for the role `name` of `profile`: for each
/// role in its `after` chain, the sum of each case's `deadline` and [`OBSERVER_OPERATIONS`] waits of
/// [`OBSERVER_SECONDS`], added role by role in chain order.
///
/// # Errors
///
/// `readiness_wait` formats a `waits` fault as `role <role>: <sentence>` and returns
/// `role <name> waits on itself` when `waits` returns `None`. It also returns an error if `roles` is
/// not an object, a chain step lacks a string `after`, the role it names lacks a `cases` array, or a
/// case lacks a `deadline` that `seconds_of` accepts.
pub(super) fn readiness_wait(profile: &Object, name: &Text) -> Result<f64, Text> {
    let Some(Value::Object(roles)) = profile.get("roles") else {
        return Err(Text::from("the profile's roles are no object"));
    };
    let count = waits(roles, name)
        .map_err(|fault| text!("role ", fault.role, ": ", fault.sentence))?
        .ok_or_else(|| text!("role ", name, " waits on itself"))?;
    let allowance = f64::from(OBSERVER_OPERATIONS) * OBSERVER_SECONDS;
    let mut seconds = 0.0;
    let mut at = name;
    for _ in 0..count {
        let after = match roles.get_text(at) {
            Some(Value::Object(role)) => role.get("after"),
            _ => None,
        };
        let Some(Value::String(after)) = after else {
            return Err(text!("role ", at, " names no role after it"));
        };
        at = after;
        let cases = match roles.get_text(at) {
            Some(Value::Object(role)) => role.get("cases"),
            _ => None,
        };
        let Some(Value::Array(cases)) = cases else {
            return Err(text!("role ", at, " holds no array of cases"));
        };
        let mut role_seconds = 0.0;
        for case in cases {
            let deadline = match case {
                Value::Object(case) => case.get("deadline").and_then(seconds_of),
                _ => None,
            };
            let deadline =
                deadline.ok_or_else(|| text!("role ", at, " holds a case with no deadline"))?;
            role_seconds += deadline + allowance;
        }
        seconds += role_seconds;
    }
    Ok(seconds)
}

/// `seconds_of` is a JSON number as a double, an integer as the double nearest it.
fn seconds_of(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(integer) => integer.to_string().parse().ok(),
        Value::Float(float) => Some(*float),
        _ => None,
    }
}

#[cfg(test)]
#[path = "making_tests.rs"]
mod tests;
