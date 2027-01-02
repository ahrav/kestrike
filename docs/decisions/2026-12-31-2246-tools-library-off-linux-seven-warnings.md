# 2026-12-31. The tools library's check off Linux ends with seven warnings, each in a frozen file

`cargo check -p kestrike-tools --lib --target aarch64-apple-darwin` ends
with no error and seven warnings: the five uses of the deprecated
`libc::iconv` family in `crates/kestrike-tools/src/chaos_contract/locale.rs`,
the unused `Object::without` of `crates/kestrike-tools/src/json.rs` and
the unused `Recorded` of `crates/kestrike-tools/src/fixtures/quint.rs`.
The chaos contract freezes each of the three files. This replaces the
count of the entry of 2026-12-15 on `writable_and_searchable` in
[the decisions page](../DECISIONS.md), whose last sentence names six;
its other statements stand.

Beside the word `evidence` of `lane-read`, which did so before, five starts
refuse on a system that is not Linux, each with one line on
standard error. The word `exact-names` of `lane-read` exits 1 with
`lane-read: the word exact-names needs Linux`, and its words
`quint-archives` and `quint-prefix` exit 1 with
`lane-read: the words quint-archives and quint-prefix need Linux`. The tools
`clock-daemon-build` and `suffix_fixtures` exit 2 with
`<tool>: error: the tool needs Linux`. Each needs a library module that
is built for Linux alone: the Kani judge's rule for a name, the Quint
judge's choice of a host's archives, the process controls, and the maker
of a temporary directory.

Reason: the entry of 2026-12-02 keeps the tools crate compiling for a
target that is not Linux, since a developer's machine builds the
launcher's binary too. The check had come to end in ten errors, at five
places that named a module of Linux alone from code built for every
target, and then at a sixth, the read of a host's archives. An item that
Linux code alone calls is built for Linux alone, so each warning of that
check names a frozen file or a new fault.
