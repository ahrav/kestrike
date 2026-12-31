//! The table of the tree's overlays. A row is a directory of `HEAD` that is also built a second time:
//! laid over an old start commit, with one file exchanged for its start form, so that a baseline is
//! measured by the same test code as a candidate. The one row is the overlay of the device kind
//! `io2` as the tool `baseline-executor` holds it, so this file holds no copy of that kind's
//! constants. `checked` of `check.rs` takes its rows as a value, so a case hands it the rows of a
//! scratch repository.

use crate::tools::baseline_executor::overlay::{IO2, IO2_PACKAGE, Overlay};

/// What a row's build asks of a native install: where the start tree keeps its install records, and
/// the script, at one path in `HEAD` and in the start tree, that takes an install's header digest.
#[derive(Clone, Copy)]
pub(super) struct Install<'a> {
    /// The directory of the start tree's install records.
    pub(super) records: &'a str,
    /// The digest script. `HEAD`'s takes the digest by `HEAD`'s rule, and the start tree's takes
    /// the raw digest that tree's build script compares with its record.
    pub(super) script: &'a str,
}

/// One overlay of the tree. Every path is relative to the checkout's top level.
#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    /// The row's name, which opens each line the tool prints for it.
    pub(super) name: &'a str,
    /// The start commit and what is laid over it.
    pub(super) overlay: Overlay<'a>,
    /// The package whose library test target the row compiles.
    pub(super) package: &'a str,
    /// The native install the build asks for, and `None` for a row whose build asks for none.
    pub(super) install: Option<Install<'a>>,
}

impl Row<'_> {
    /// The path `HEAD` holds a laid file of the start tree at: the start form's for the exchanged
    /// file, and the file's own for every other. `None` for a path of the start tree that is no
    /// laid file.
    pub(super) fn at_head(&self, path: &str) -> Option<String> {
        let overlay = &self.overlay;
        let below = path.strip_prefix(overlay.module)?;
        below.starts_with('/').then_some(())?;
        let [form, start_form] = overlay
            .form
            .map(|name| format!("{}/{name}", overlay.module));
        Some(if path == form {
            start_form
        } else {
            path.to_owned()
        })
    }
}

/// The install of SPDK that the kernel crate's build script asks for through `spdk-sys`.
const SPDK: Install<'static> = Install {
    records: "crates/spdk-sys/src/generated/installs",
    script: "crates/spdk-sys/native/header-digest.sh",
};

/// The module `io2` over the start commit of its device kind.
pub(super) const IO2_ROW: Row<'static> = Row {
    name: "io2",
    overlay: IO2,
    package: IO2_PACKAGE,
    install: Some(SPDK),
};

/// The rows the tool builds, in the order of its lines.
pub(super) const ROWS: [Row<'static>; 1] = [IO2_ROW];
