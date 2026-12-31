//! The table of the tree's overlays. A row is a directory of `HEAD` that is also built a second time:
//! laid over an old start commit, with one file exchanged for its start form, so that a baseline is
//! measured by the same test code as a candidate. Each constant of the row `cell` stands in this
//! file once, beside the recipe that states it, `cell/start-commit-recipe.md`; the row `io2` is the
//! overlay of the device kind `io2` as the tool `baseline-executor` holds it, so this file holds no
//! copy of that kind's constants. `checked` of `check.rs` takes its rows as a value, so a case hands
//! it the rows of a scratch repository.

use crate::tools::baseline_executor::overlay::{IO2, IO2_PACKAGE, Overlay, Patch};

/// Where a row's start tree takes the `Cargo.lock` its build is held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lock {
    /// The start commit tracks a lock, and the build takes it as it stands.
    Tracked,
    /// The start commit tracks none. The start tree takes `HEAD`'s, Cargo adapts it once to the
    /// start tree's manifests, and a package that the adapted lock adds or moves refuses the row.
    Head,
}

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
    pub(super) lock: Lock,
    /// The native install the build asks for, and `None` for a row whose build asks for none.
    pub(super) install: Option<Install<'a>>,
}

impl Row<'_> {
    /// The path `HEAD` holds a laid file of the start tree at: the start form's for the exchanged
    /// file, and the file's own for every other. `None` for a path of the start tree that is no
    /// laid file.
    pub(super) fn at_head(&self, path: &str) -> Option<String> {
        let overlay = &self.overlay;
        let under = |laid: &&str| {
            path.strip_prefix(*laid)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        overlay.laid.iter().any(under).then_some(())?;
        let [form, start_form] = overlay
            .form
            .map(|name| format!("{}/{name}", overlay.module()));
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

/// The measuring cell over its start commit, as `cell/start-commit-recipe.md` states the harness.
pub(super) const CELL: Row<'static> = Row {
    name: "cell",
    overlay: Overlay {
        start: "a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3",
        laid: &[
            "crates/kestrike/src/storage/device/spdk/hardware_tests/cell",
            "crates/kestrike-tools/tests/measure/tape.jsonl",
            "crates/kestrike-tools/tests/measure/samples.jsonl",
            "crates/kestrike-tools/tests/measure/workload.json",
        ],
        form: ["binding.rs", "binding_start.rs"],
        tests: "crates/kestrike/src/storage/device/spdk/hardware_tests.rs",
        beside: "mod warm_cycle;",
        added: "mod cell;",
        ahead: true,
        patches: &[
            Patch {
                path: "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/warmed.patch",
                sha256: "ae10efc8b20c43095a038631b847a98eedeadfd9485ec8b0d6042cf7cdfc612d",
                files: &[(
                    "crates/kestrike/src/storage/volume/warm_cycle_tests.rs",
                    "0a1480c551dc05a947804ee15e26cee97081ac7f5f7d9df826cbfadc8c0669da",
                )],
            },
            Patch {
                path: "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/tick.patch",
                sha256: "40ff9a44d548f4b9290b83eb8891a9789558d1501cf20513d6d13fb65891df1f",
                files: &[(
                    "crates/kestrike/src/storage/volume/warm.rs",
                    "bbe11e7d81e091e459bf714ad552aca9cc3a606a28d6d491fd181a29dfa88f2e",
                )],
            },
            Patch {
                path: "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/wait.patch",
                sha256: "06a3091250b6741a2632e5dd92c764d9c0fdb5663897e82606711fb286248ea9",
                files: &[
                    (
                        "crates/kestrike/src/storage/volume/helpers.rs",
                        "3de35c42772bf2f44941e24bb340af1a06beac8672e8bdee38240afb1eb01f88",
                    ),
                    (
                        "crates/kestrike/src/storage/volume/mod.rs",
                        "113d529f6d07efbe0e5aea02c99c9f574d2dd382a5c0f8a2715f4003ebccdb8d",
                    ),
                ],
            },
        ],
    },
    package: "kestrike",
    lock: Lock::Head,
    install: Some(SPDK),
};

/// The module `io2` over the start commit of its device kind.
pub(super) const IO2_ROW: Row<'static> = Row {
    name: "io2",
    overlay: IO2,
    package: IO2_PACKAGE,
    lock: Lock::Tracked,
    install: Some(SPDK),
};

/// The rows the tool builds, in the order of its lines.
pub(super) const ROWS: [Row<'static>; 2] = [CELL, IO2_ROW];
