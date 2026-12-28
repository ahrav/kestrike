//! Lists the declarations of one Rust source file for the library
//! `kestrike_tools::measurement_frame`, which resolves a frame source's
//! `{path, symbol}` anchor against them, and for the library
//! `kestrike_tools::sizing_worksheet`, which evaluates a structural input's
//! constant from them.
//!
//! The file arrives on standard input. Each output line is
//! `<build>\t<kind>\t<text>`:
//!
//! - `build` is `production` when the declaration exists in a build without
//!   `test`, and `gated` when one of its attributes, or one of an enclosing
//!   item's, removes it from every such build ([`gating`]).
//! - `kind` is `item`, `field`, `variant`, `module` for a `mod name;` line
//!   among the file's own items that takes its module from the file of its
//!   own name in every build without `test`, `path` for the file a
//!   `path = "file"` attribute gives the `mod name;` line listed before it,
//!   or `value` for the initializer of the `const` listed on the line
//!   before. A `mod name;` line with a `path` attribute that can hold in a
//!   build without `test`, and a gated one with any `path` attribute, is an
//!   `item`. A `path` line is `production` when its attribute holds in every
//!   such build and its line is in production, and `gated` when its line is
//!   gated or its attribute stands under a `cfg_attr` whose predicate is
//!   false without `test`. A line with a `path` attribute that another
//!   option decides, or with one that holds without `test` and names no
//!   file the lister reads, has no `path` line at all.
//! - `text` is the declaration's visibility, keyword and name
//!   (`pub(crate) fn moved`), a named field's visibility and name
//!   (`pub held_units`), a variant's name, a `module`'s text, ` = ` and the
//!   attribute's file (`mod capture = duties_capture.rs`), or a `const`'s
//!   text, ` = ` and its initializer rendered as integer arithmetic
//!   (`pub const IO_UNIT = 4096`). A `value` line exists only for a `const`
//!   whose initializer renders as integer arithmetic ([`value`]), and a
//!   `path` line only for an attribute whose value is a string literal
//!   without a control character or a line separator.
//!
//! Exit 0 lists the file. Exit 2 reports, on standard error, a file that is
//! unreadable or that does not parse as Rust, and lists nothing.
//! If `print` returns an error, `source-anchors` attempts to write
//! `source-anchors: standard output: <error>` to standard error, then exits
//! with status 2. `complain` ignores a write that standard error refuses, so
//! the exit status remains 2.
//! `main` sets `SIGXFSZ` to ignored before its first read, so a write that
//! the process's file size limit refuses returns `EFBIG` to `print` or to
//! `complain`. If that disposition cannot be set, `source-anchors` exits
//! with status 2 and writes nothing.

mod gating;
mod listing;
mod value;

use std::fmt;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::process::ExitCode;

fn main() -> ExitCode {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of
    // `SIGXFSZ` alone.
    if unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } == libc::SIG_ERR {
        return ExitCode::from(2);
    }
    let mut source = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut source) {
        complain(format_args!("standard input is unreadable: {error}"));
        return ExitCode::from(2);
    }
    let declarations = match listing::declarations(&source) {
        Ok(declarations) => declarations,
        Err(error) => {
            complain(format_args!("the source does not parse as Rust: {error}"));
            return ExitCode::from(2);
        }
    };
    let listing: String = declarations
        .iter()
        .map(|declaration| format!("{declaration}\n"))
        .collect();
    match print(listing.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            complain(format_args!("standard output: {error}"));
            ExitCode::from(2)
        }
    }
}

fn complain(message: fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr().lock(), "source-anchors: {message}");
}

/// `print` propagates descriptor duplication failures and errors returned by `File::write_all`.
fn print(text: &[u8]) -> std::io::Result<()> {
    let duplicate = std::io::stdout().as_fd().try_clone_to_owned()?;
    File::from(duplicate).write_all(text)
}
