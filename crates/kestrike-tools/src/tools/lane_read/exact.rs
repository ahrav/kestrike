//! `exact-names TOP` finds an entry of a checkout whose name Cargo's dependency record cannot
//! state, by the rule [`inexact`] that the Kani judge holds the tracked names to.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::artifact::UNRESOLVED;
use crate::kani::surface::inexact;
use crate::text::Text;
use crate::tools::json_field::document::Stop;

/// The entries of `TOP` that builds and Git change while a lane runs. Git tracks no path in them.
const LEFT_OUT: [&str; 2] = ["target", ".git"];

/// `exact_names` returns an empty answer when [`inexact`] flags no entry below `top` outside
/// `LEFT_OUT`. It follows no symbolic link.
///
/// # Errors
///
/// For a flagged entry, `exact_names` returns a `Stop` with code 1 and one sentence in `stdout`.
/// When a directory cannot be listed, it returns a `Stop` with code [`UNRESOLVED`] and reports
/// the path and cause in `stderr`.
pub fn exact_names(top: &Path) -> Result<String, Stop> {
    let mut open = vec![PathBuf::new()];
    while let Some(under) = open.pop() {
        let listed = entries(&top.join(&under)).map_err(|error| Stop {
            code: UNRESOLVED,
            ..Stop::refused(format!("{}: {error}", top.join(&under).display()))
        })?;
        for (name, directory) in listed {
            if under.as_os_str().is_empty() && LEFT_OUT.iter().any(|out| *name == **out) {
                continue;
            }
            let at = under.join(&name);
            let text = at.to_string_lossy();
            if inexact(&text) {
                let sentence = format!(
                    "the checkout holds the name {}, which Cargo's dependency record cannot \
                     state: it holds white space other than a space, ends in a space, or has a \
                     step that ends in a backslash\n",
                    Text::from(&*text).repr()
                );
                return Err(Stop::exit(1, "").after(sentence));
            }
            if directory {
                open.push(at);
            }
        }
    }
    Ok(String::new())
}

fn entries(directory: &Path) -> io::Result<Vec<(std::ffi::OsString, bool)>> {
    let mut listed = fs::read_dir(directory)?
        .map(|entry| {
            let entry = entry?;
            Ok((entry.file_name(), entry.file_type()?.is_dir()))
        })
        .collect::<io::Result<Vec<_>>>()?;
    listed.sort();
    Ok(listed)
}

#[cfg(test)]
#[path = "exact_tests.rs"]
mod tests;
