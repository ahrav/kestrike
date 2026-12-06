//! An environment held as a value: the variables a child process is given, in order, which [`get`] reads
//! and [`set`] and [`remove`] change without touching the process's own environment.

use std::ffi::{OsStr, OsString};
use std::io;
use std::process::Command;

/// The variables of an environment as name and value pairs. After [`set`] a name appears once.
pub type Environ = Vec<(OsString, OsString)>;

/// `get` returns the value of the first variable named `name`.
pub fn get<'a>(environ: &'a Environ, name: &str) -> Option<&'a OsString> {
    environ
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// `set` removes every variable named `name` and appends `name` with `value`.
pub fn set(environ: &mut Environ, name: &str, value: OsString) {
    environ.retain(|(key, _)| key != name);
    environ.push((OsString::from(name), value));
}

/// The refusal of a start whose settings changed the `PATH` that its search or its kept
/// environment rests on.
pub(crate) const PATH_CHANGED: &str = "the command's PATH was changed in the start's settings";

/// `named` rejects a name containing `=` after the first byte because environment entries use `=`
/// to separate the name from the value.
pub(crate) fn named(name: &OsStr) -> io::Result<()> {
    if name
        .as_encoded_bytes()
        .iter()
        .skip(1)
        .any(|&byte| byte == b'=')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "illegal environment variable name",
        ));
    }
    Ok(())
}

/// `check` rejects each name of `environ` that holds `=` after its first byte, the rule of `named`.
pub fn check(environ: &[(OsString, OsString)]) -> io::Result<()> {
    environ.iter().try_for_each(|(name, _)| named(name))
}

/// For duplicate names in `environ`, the child receives the first entry's value.
pub fn give(command: &mut Command, environ: &[(OsString, OsString)]) {
    for (name, value) in environ.iter().rev() {
        command.env(name, value);
    }
}

/// `first_of_each` keeps the first variable of each name, the one a lookup of the name reads, the others
/// in order.
pub fn first_of_each(environ: Environ) -> Environ {
    let mut kept: Environ = Vec::with_capacity(environ.len());
    for (name, value) in environ {
        if !kept.iter().any(|(seen, _)| *seen == name) {
            kept.push((name, value));
        }
    }
    kept
}

/// `remove` removes every variable named `name`, keeping the others in order.
pub fn remove(environ: &mut Environ, name: &str) {
    environ.retain(|(key, _)| key != name);
}

#[cfg(test)]
#[path = "environ_tests.rs"]
mod tests;
