//! Assignment values and the receipt digest describe the same open regular file.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::entry::{cases, object};
use crate::fixtures::close;
use crate::hardware_lane::{CHANNEL, is_environment_name};
use crate::json::{Object, Value};
use crate::python::{hexdigest, iterated};
use crate::text::{Text, is_space, newlines, text};

pub(super) struct Assignments {
    pub pairs: BTreeMap<String, String>,
    pub digest: Text,
}

/// The role's checked case objects supply iterable input names. Only the file can satisfy them.
pub(super) fn assignments(path: &Path, role: &Object, label: &Text) -> Result<Assignments, Text> {
    let at = text!("role environment ", Text::from_os(path.as_os_str()));
    if !path.is_absolute() {
        return Err(text!(&at, " is not an absolute path"));
    }
    let irregular = || text!(&at, " is not a regular file");
    let unreadable = |e: io::Error| text!(&at, " is unreadable: ", e.to_string());
    let mut file = OpenOptions::new()
        .read(true)
        // Open a writerless FIFO promptly for the type check and preserve the caller's controlling terminal.
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| {
            if path.is_file() {
                unreadable(e)
            } else {
                irregular()
            }
        })?;
    if !file.metadata().map_err(unreadable)?.is_file() {
        return Err(irregular());
    }
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    close(file).map_err(unreadable)?;
    read.map_err(unreadable)?;
    let digest = Text::from(hexdigest(&bytes));
    let lines = String::from_utf8(bytes)
        .map_err(|e| text!(&at, " is not UTF-8: ", e.utf8_error().to_string()))?;
    let mut pairs = BTreeMap::new();
    for (i, line) in newlines(lines).split('\n').enumerate() {
        if line.chars().all(|c| is_space(u32::from(c))) {
            continue;
        }
        let Some((name, value)) = line
            .split_once('=')
            .filter(|(k, _)| is_environment_name(&Text::from(*k)))
        else {
            return Err(text!(
                &at,
                " line ",
                i + 1,
                " is not an KESTRIKE_ assignment"
            ));
        };
        pairs.insert(name.to_owned(), value.to_owned());
    }
    let mut required = BTreeSet::new();
    for case in cases(role) {
        let inputs = object(case).get("inputs").expect("checked inputs");
        for name in iterated(inputs).expect("checked iterable inputs").iter() {
            let Value::String(name) = name else {
                unreachable!("checked input name")
            };
            if !CHANNEL.iter().any(|channel| name == channel) {
                required.insert(name.clone());
            }
        }
    }
    if let Some(Value::Object(pinned)) = role.get("env") {
        required.extend(pinned.iter().map(|(k, _)| k.clone()));
    }
    let missing: Vec<_> = required
        .into_iter()
        .filter(|k| !k.to_str().is_some_and(|k| pairs.contains_key(k)))
        .map(|k| k.repr())
        .collect();
    if !missing.is_empty() {
        return Err(text!(&at, " lacks [", missing.join(", "), "] for ", label));
    }
    Ok(Assignments { pairs, digest })
}
