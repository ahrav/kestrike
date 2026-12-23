//! The constants of a device kind whose baseline's executor is built from a start commit with the kind's
//! module laid over it. Each constant of a kind stands in this file once, and `executor::built` takes
//! a kind as a value, so a case hands it the constants of a scratch repository.

use std::ffi::OsStr;

/// One kind's constants. Every path is relative to the checkout's top level and holds no `..`.
pub(super) struct Kind<'a> {
    /// The commit whose tree the baseline's executor is built from.
    pub(super) start: &'a str,
    /// The directory of the kind's module. The overlay lays each file `head` holds under it over the
    /// start tree. The start commit holds nothing at this path: the module is new behind it, so the
    /// overlay makes the directory itself and refuses a start tree in which an entry stands there.
    pub(super) module: &'a str,
    /// Two file names of the module: the file whose calls of the cell differ between the two trees,
    /// and the file that holds its form for the start commit's cell. The overlay copies the second
    /// over the first inside the start tree.
    pub(super) form: [&'a str; 2],
    /// The file that declares the test modules beside the kind's.
    pub(super) tests: &'a str,
    /// The whole line of `tests` that the overlay adds `added` behind.
    pub(super) behind: &'a str,
    /// The one line the overlay adds to `tests`, which declares the kind's module.
    pub(super) added: &'a str,
    /// The package whose library test target the build compiles, which is also the crate's name on
    /// the compiler's line.
    pub(super) package: &'a str,
    /// The ignored case of the start tree's own cell that passes only on an executable built at the
    /// shipped install tick.
    pub(super) probe: &'a str,
    /// The ignored case a measured run of the baseline starts.
    pub(super) measure: &'a str,
    /// The opening of the copy's name; the start commit, a hyphen and `head` follow it.
    pub(super) copy: &'a str,
    /// The opening of a staged file's name; eight drawn letters follow it.
    pub(super) staged: &'a str,
}

/// The constants of the kind `io2`.
pub(super) const IO2: Kind<'static> = Kind {
    start: "430275f9df4520fac3c0244232bde336efae994f",
    module: "crates/kestrike/src/storage/device/spdk/hardware_tests/io2",
    form: ["cell_form.rs", "cell_form.start.rs"],
    tests: "crates/kestrike/src/storage/device/spdk/hardware_tests.rs",
    behind: "mod gated;",
    added: "mod io2;",
    package: "kestrike",
    probe: "storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick",
    measure: "storage::device::spdk::hardware_tests::io2::measure::measure",
    copy: "measure-io2-",
    staged: ".measure-io2.",
};

/// `named` returns the constants of the kind that `word` names, and `None` for every other word.
pub(super) fn named(word: &OsStr) -> Option<&'static Kind<'static>> {
    (word == "io2").then_some(&IO2)
}
