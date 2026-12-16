//! `destinations` checks for environment settings that can redirect installation away from
//! `PREFIX`.

use std::ffi::OsString;

use crate::tools::json_field::document::Stop;

pub const REFUSED_WITH_A_VALUE: [&str; 7] = [
    "DESTDIR",
    "MAKEFLAGS",
    "GNUMAKEFLAGS",
    "MAKEFILES",
    "PIP_ROOT",
    "PIP_CONFIG_FILE",
    "prefix",
];

pub const REFUSED_WHEN_SET: [&str; 5] = [
    "CONFIG_PREFIX",
    "CONFIG_LIBDIR",
    "bindir",
    "libdir",
    "includedir",
];

pub fn first_refused(value: impl Fn(&str) -> Option<OsString>) -> Option<&'static str> {
    let valued = |name: &&str| value(name).is_some_and(|value| !value.is_empty());
    let set = |name: &&str| value(name).is_some();
    let found = REFUSED_WITH_A_VALUE.into_iter().find(valued);
    found.or_else(|| REFUSED_WHEN_SET.into_iter().find(set))
}

pub fn destinations() -> Result<String, Stop> {
    match first_refused(|name| std::env::var_os(name)) {
        None => Ok(String::new()),
        Some(name) => Err(Stop::refused(format!(
            "the environment sets {name}, which can move the installation away from PREFIX; \
             unset it"
        ))),
    }
}

#[cfg(test)]
#[path = "destinations_tests.rs"]
mod tests;
