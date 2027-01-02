//! The closed-gates rule over the workspace's sources: no default build compiles a constructor of a gate type,
//! no file the rule reads sets the lab cfg or the lab guard's marker but the lane script, in its lab step, and the
//! kernel crate's lab guard stands. The rule is judged over a map of files, as the closed-clients
//! guard is (`clients_closed_tests`), so a test can plant a constructor or a setter in a copy of the map.
//!
//! The gate types are `HostGate`, `StandbyGate` and `OperatorRelease`. Each has one private field, so only its
//! own module constructs it: the unit, and for `HostGate` in a test build the value that records which of its two
//! test constructors made the gate ([`FIELDS`]). The lab cfg is the build cfg under which `HostGate::lab` and
//! `StandbyGate::lab`
//! compile; each takes a `LabQualification`, which is built from an `AuthenticatedAssignment` alone, the value
//! `failover::assignment::verify` returns. The rule reads those five names, its subjects.
//!
//! The rule's six clauses, each named in the findings it produces:
//!
//! 1. Every construction of a gate type stands in `host/gate.rs` or `failover/reconcile.rs`, in one of the six
//!    gate constructors [`ADMITTED`] lists by the type that owns each, so a function of the same short name
//!    outside that type's inherent `impl` is none of them, under that function's one `cfg` attribute,
//!    `#[cfg(test)]` or the lab
//!    cfg alone, with its listed parameters and no generic parameter, which could carry the name of the type
//!    a parameter spells. Each gate type is declared once, in its file, with the field list [`FIELDS`] gives it
//!    and no `Default` among its attributes.
//! 2. `LabQualification` has one construction site, the function [`ADMITTED`] lists, whose two parameters are the
//!    authenticated assignment and the evidence that the host built the program (`BuiltHere`),
//!    and `AuthenticatedAssignment` has one, in `verify`. Each is declared once, with a
//!    field list that holds a field and no public one, since a type with no field is constructed wherever it is
//!    named, and no `Default`; the qualification is declared under the lab cfg alone. The `impl` blocks of the
//!    two types hold the functions [`METHODS`] lists and no other, none with `mut` in its signature, so no
//!    method of either type changes a value behind its construction.
//! 3. Among the Rust sources the rule reads, the lab cfg's name stands only in those [`LAB_SOURCES`] lists by
//!    path: library files of `crates/kestrike`, and in `crates/kestrike-aws` sources of the owner binary alone. A
//!    listed file that does not name the cfg, or that is neither, fails the clause. Each source that a manifest
//!    of the two packages gives a target by a `path` key is a file the rule reads. A Rust file that can set a cfg
//!    for a build ([`sets_cfgs`]) is clause 4's.
//! 4. No file the rule reads sets the cfg. The two manifests [`DECLARING`] lists hold the name once each, in the
//!    `check-cfg` list of their `[lints.rust]` table, which declares the name to the compiler and sets nothing. The
//!    lane script ([`LANE`]) holds the name once, where it assigns the flags of its lab step. No
//!    other manifest, no Cargo configuration file, workflow, hook, script, unit file or build script of the two
//!    packages, and no
//!    source or test of `crates/sim-host`, which builds simulation workers, holds the name. No test of
//!    `crates/kestrike-c`, whose cases build that crate and the kernel crate it depends on, holds it. No test of
//!    `crates/kestrike-tools`, whose cases start builds, holds it but those [`TEXT_CASES`] lists, which hold it
//!    as text their cases compare, in the lines the list states: a line of a listed test that holds the name
//!    and has no row is refused for the clause by row T1 of the table below, and so is a row's line that the
//!    test holds another count of times than the list has rows of it. The workspace's
//!    manifest and each crate's, a build script of the two packages, at `build.rs` or wherever its manifest names it,
//!    and a Cargo configuration file each stand inside the closed form of their kind, which the table below
//!    states: the manifest's line-by-line readers follow each line, the script's one
//!    file is its whole source, and no configuration names another
//!    file to read. A build script spells the name of each cfg it emits: behind each `rustc-cfg=` of its
//!    text stands an identifier, which the clause then reads by its letters.
//! 5. No `unsafe` block, function or implementation names a subject, by its name or as `Self` inside an `impl`
//!    of it. The scope of an `unsafe` keyword runs from the keyword to the close of its own body, the first
//!    `{` behind its header; an `unsafe` of an attribute, of a function
//!    pointer type or of a declaration with no body opens none. An `unsafe` block can make a value whose type
//!    it does not spell, a zeroed or transmuted one, so where no such scope of a source names a subject the
//!    clause also finds: an `unsafe` keyword in a file that declares a subject; one in a binary source that
//!    names a subject; and, in every other source, a function whose signature names a subject and whose body
//!    holds `unsafe`.
//! 6. The lab guard stands in `host/gate.rs` with the text [`GUARD`] holds, once: one `const` item at the file's
//!    top level, with the lab cfg's attribute alone above it, which reads the guard's marker ([`MARKER`]) through
//!    `env!` and asserts that the value is not empty. The marker is the environment variable in which a setter
//!    of the cfg names itself, so a build that compiles the gate's file under the cfg, from an environment
//!    without the marker, fails there. The marker's name is
//!    held as the cfg's is. Among the Rust sources the rule reads, it stands in the gate's file and in this file
//!    ([`MARKER_SOURCES`]) and in the tests of the tools crate that [`TEXT_CASES`] lists, which hold it as
//!    text their cases compare, alone; row T1 holds a listed test to the lines the list states for the
//!    marker's name, for this clause, as to those of the cfg's for clause 4. No other file that
//!    can set a cfg, each of which can also set a variable of a build's
//!    environment, holds it but the lane script, which holds it once, where its lab step assigns the marker its
//!    commands carry ([`LANE_MARKER`]). A build script of the two packages spells the name of each variable it
//!    sets for the compiler's environment: behind each `rustc-env=` of its text stands an identifier, which the
//!    clause then reads by its letters.
//!    The name of the variable in which a lab build names the instance that builds it ([`BUILDER`]) is held as the
//!    marker's is, but that no script sets it: the lane's lab step names none. It stands in `host/built_here.rs`, in the
//!    one item that takes it into the binary where the crate is compiled ([`WORD`]), and in the files that
//!    [`BUILDER_SOURCES`] lists beside it.
//!
//! A seventh clause stands beside the six, named in the findings it produces as each of them is:
//!
//! 7. Each lab item [`LAB_ITEMS`] lists, an item the owner binary reaches beside the gates' lab constructors,
//!    is left out of what a build without the lab cfg compiles of the file that declares it, so no default
//!    build can name it. Among the Rust sources the rule reads, an item's name stands in its declaring file, in
//!    the lab door (`host/lab.rs`), in this file and in sources of the owner binary alone. The door holds
//!    `pub use` items alone and re-exports each listed name but the two the binary never names ([`UNEXPORTED`]:
//!    the lab clock's private provider and the value the provision returns) and no other, each under its own
//!    name, so an item that reaches the binary through it is
//!    one the clause reads. In the tree as it stands the door is the one path to an item of a crate-private
//!    module: the client, the stop guard, the lab clock, the provision and the withheld attach with its three
//!    types. The clause reads spelled names and
//!    the door's contents, and it does not hold that: a public glob re-export of `soak::store`, of
//!    `net::serving`, of the fixture's module or of the door itself, which spells no item's name, and a wider
//!    visibility of `soak::store`, of `net::serving` or of the withheld attach's module, each give an item a
//!    second public path and pass. The
//!    listing stands in the public module `host::config`, where a lab build
//!    can name it beside the door, and its constructor is a method of the configuration, which no door
//!    re-exports; the clause holds the listing's cfg wherever it is named from. Each declaration
//!    [`LAB_DECLARED`] lists, the items and the `impl` blocks and the method a lab build takes with them, stands
//!    under the lab cfg as its one `cfg` attribute, with no `cfg_attr`, and such an `impl` holds no `cfg`
//!    attribute, so its methods stand under the block's alone, and the body of no listed declaration holds
//!    an inner `cfg` or `cfg_attr`, which stands on the item whose body it opens as an outer one ahead of that
//!    item does: no `cfg` of a declaration's own takes it out
//!    of a lab build that compiles its module. A declaring file holds no `macro_rules!`, and no listed
//!    declaration stands inside a macro's input: an attribute there is a token of the input, which the macro
//!    applies or drops, so a `cfg` there shows nothing of what a build compiles. The reading still leaves out
//!    a range under a stripped `cfg` inside the input of a macro another file defines, so a module or a
//!    provider there passes. `host/mod.rs` declares the
//!    door once, out of line, under the lab cfg as its one attribute, and `storage/portable/mod.rs` declares
//!    the fixture clock's module once, out of line, under
//!    `cfg(any(test, feature = "measure", kestrike_lab))` as its one attribute, and `bind/mod.rs` declares the
//!    supervisor's shell once, out of line, under `cfg(any(test, kestrike_lab))` as its one attribute, so a build
//!    with neither `test` nor the lab cfg compiles no supervisor of an owner process. What a build with neither
//!    `test` nor the feature `measure` compiles of the fixture's file holds neither name of
//!    [`FIXTURE`], no module and no `include!`, by that name, under one an import gives the macro, or as the
//!    word `include` inside a macro's input, where a macro can take the name and call it, one
//!    provider, the lab clock's, and the functions [`PROVIDED`] lists alone, in any order, with `lab_clock`
//!    its one public item. The clause counts
//!    spellings there and no construction: the provider's name stands four times, at its declaration, in its
//!    two implementations and where `lab_clock` constructs it, and `Self`, which makes a value of a unit type
//!    inside its `impl`, stands nowhere, so a further mention of the name, a type annotation among them,
//!    fails the clause. `lab_clock` stands once, at its declaration, so no constant, closure, function or
//!    import of that file forwards to it. The lab clock is the one provider of that module a lab build has,
//!    `lab_clock` is the one item that hands it out, and a default build has none. The assignment's signer
//!    ([`SIGNER`]), which the provision
//!    calls, is left out of what a build with neither `test` nor the lab cfg compiles of its file, so no
//!    default build signs an assignment, and each `fn sign` of that file is declared `pub(crate) fn sign`, with
//!    no word between, so a lab build's binary signs through the provision alone.
//!
//! The rule reads [`tree`]: the manifests and `src/` trees the closed-clients guard reads, and beside them the
//! build scripts of the two packages and the Rust files under their `tests`, `examples` and `benches`
//! directories, the kernel crate's fuzz package, the Rust files under the tests of `crates/sim-host`, of
//! `crates/kestrike-tools` and of `crates/kestrike-c`, each file
//! of a `.cargo` directory at the root, in `crates` or in
//! a crate, each file under `.github`, under `.githooks` and under `scripts`, and each systemd unit file
//! directly in a crate's directory. The list is
//! closed on purpose: the rule is the tree's reading of its own files. It reads no unit file below a crate's
//! directory and no drop-in of one, no Cargo configuration below the directories named, and nothing outside
//! the tree, where a host's configuration or a build's environment can set the cfg; the rule holds none of
//! those setters. The guard of clause 6 fails a build that compiles the gate's file under the cfg, from an
//! environment that hands the compiler no marker; an environment that carries both passes the guard, and the
//! rule reads none. The
//! lane script
//! sets the cfg in the flags of its lab step: the rule holds the script to one occurrence of
//! the name, in the assignment of those flags, and
//! cases of the tools crate hold the step's text and the text of the lane case behind it, whose commands alone
//! take the flags.
//! The lab step's commands are three: the owner binary's lint, the owner binary's tests and the kernel crate's
//! documentation cases of the lab items.
//!
//! The rule judges names in source text. A construction is a subject's name, or `Self` inside an `impl` of it,
//! directly followed by `(` or `{`, outside an item header and a return type; a pattern of the same shape counts
//! as one. In the file that declares the subject, where the name of a tuple struct is also its constructor
//! function, the name counts as well where it stands as a bare value, alone or at the end of a path, behind
//! one `&` and one `mut` or not, and with an empty generic argument list behind it or not. It counts between
//! `(`, `,`, `=`, `{`, `;`, `=>`, `return` or `break`, with a label or not, and `)`, `,`, `;` or `}`; behind
//! `&` it is none there in two places, where it is a type or a bound: where the innermost group around it is
//! the parameter list of an `fn` pointer type, and in the signature of a named function, from its `fn` to the
//! `{` that opens its body or to the `;` that ends a declaration with none, outside the length expression of
//! an array type, behind the `;` of a bracketed group that holds the name, which is a value. Inside a
//! function's body it counts directly behind `[`, whatever follows it, and behind `,` directly ahead of `]`,
//! where an element of a bracketed list stands, and directly behind `:` and ahead of `,` or `}`, where a
//! field's value stands, outside the parameter list of a closure: the tokens between a `|` that stands
//! directly behind `(`, `[`, `{`, `,`, `;`, `=`, `:`, `=>`, `&`, `mut`, `move`, `async` or `return`, with no
//! `=` directly behind it, and the next `|`
//! of the same group; a `|` directly ahead of `=` is the bar of a compound assignment, as in
//! `*return |= 1`, and is read behind each of those tokens as a `|` that none of them leads; a `|` directly
//! behind `,` opens none where a `|` that none of those tokens leads
//! stands ahead of it in the group, since it can close the list that one opened. And it counts directly
//! ahead of `as`. `Self` inside an
//! `impl` of the subject counts there in those places of a function's body as the name does, and beside them
//! wherever it stands outside an item header and a return type, which a walk back over a path, a reference,
//! a pointer, a lifetime, a generic list and a bound reads up to `impl`, `struct` or `->`, the place
//! directly behind `:`, where a type annotation stands, and a path. In every file the rule
//! reads, a subject's name counts as well where the text can give the type another name, under which the
//! declaring file could construct it: between `type` and the `;` of an alias or of an associated type, in
//! every position but one, and ahead of the `as` of an import. An inherent `impl` of another name whose
//! header names a subject is read as an `impl` of that subject, so `Self` in it counts. A function declared
//! inside another function or in a trait is none of the listed constructors, whatever its name. In a
//! declaring file every
//! module stands under `#[cfg(test)]`, so no module below it
//! makes the type in a default build.
//!
//! The rule reads text it does not write, so it states one closed form for each kind of text it reads. A text
//! outside its kind's form is refused ahead of that kind's readers by a finding that names the row, the
//! file, the line and the construct, and the rule then returns the forms' findings alone
//! ([`form_findings`]); the walk's rows end the read with such a finding, which names the entry. Rows R3 and
//! R4 are readings: the text they count is a construction, which clause 1 or clause 2 finds by its function.
//! Rows R5, for a gate type, and S4 are the comparisons clauses 1 and 4 make. A declaring file is one of the
//! three that declare a subject.
//!
//! Row T1 gives a finding to each distinct line outside its form, where the rows of the other kinds give one to a
//! file's first text. Its finding names, behind the row, the clause that holds the name of the line, clause 4
//! for the cfg's and clause 6 for the marker's. A row's line that a listed test holds less often than the
//! list has rows of it has no line of the test to name, so its finding names the row, the file, the two
//! counts and the line's text. The planted case holds T1 by five rows: a line with no row, for each of the
//! two names; a row's line taken out; a row's line a second time; and a row's line with a comment behind it
//! on the same line, which is a line with no row, so a row's line is compared whole and not as a part. A case
//! of its own holds a row's line behind `//` in the line's own place, which draws two findings, and another a
//! listed test outside its form beside a manifest outside its own, which draws both, and ahead of a clause's
//! finding, which it leaves undrawn. A third holds the count of a line's rows, over a table of its own that
//! states one line twice: a text that holds the line twice stands inside the form, and a text that holds it 0
//! times, once or three times stands outside it.
//!
//! | Row | Kind of text | Closed form |
//! | --- | --- | --- |
//! | R1 | Rust source that names a subject | Between an item-level `impl`, a named `fn` or an `unsafe` and the first `{` or the `;` that ends the header, no `{` stands inside parentheses, brackets or a generic list, and no `!` but directly behind `->`. The first `{` outside every group is the body. |
//! | R2 | Declaring file | No item stands inside a function's body. |
//! | R3 | Rust source that names a subject | `enum` and `union` are header words only directly ahead of a subject's name. |
//! | R4 | Rust source that names a subject | A subject's name between `type` and the `;` that ends that item counts in every position but one: directly behind `&` in the parameter list of an `fn` pointer type. |
//! | R5 | Declaring file | No `#` stands inside the field list of the qualification or of the verified assignment. A gate type's field list is the text [`FIELDS`] lists, token for token. |
//! | R6 | Declaring file | The words `macro_rules`, `include`, `include_str` and `include_bytes` stand nowhere, and no macro is invoked but `assert_eq`, `matches` and `debug_assert`, and `assert` and `env` directly behind a `::core::` that opens the path. |
//! | R7 | Declaring file | The tokens `0 :` stand behind no `{`, `,` or attribute, under any name. |
//! | R8 | Rust source that names a subject | No raw identifier stands: the readers' tokens drop its `r#`, so a raw word reads as the keyword it spells. |
//! | R9 | Rust source that names a subject | No byte order mark stands at the file's start, and no first line opens with `#!` unless `[` follows directly, so `#!` with a blank or a comment ahead of `[` is refused too: the compiler drops the mark and a `#!` line that is no attribute, and the readers' tokens keep them. |
//! | S1 | Build script | The word `macro_rules` stands nowhere. |
//! | S2 | Build script | The words `include`, `include_str` and `include_bytes` stand only behind a method call's dot. |
//! | S3 | Build script | The word `mod` stands nowhere. |
//! | S4 | Build script | Behind each `rustc-cfg=` stands an identifier. |
//! | S5 | Build script | The file's start stands as row R9 has a source's. |
//! | K1 | Cargo configuration | No line but a whole-line comment holds the letters `include`: the key, the quoted key and the table form. |
//! | K2 | Cargo configuration | No such line holds a backslash, and no byte order mark stands at the file's start. |
//! | K3 | Cargo configuration | No such line holds a triple quote, so a line that opens with `#` is a comment for Cargo as well. |
//! | M1 | Manifest | One scan of each line, with a state for strings and comments, counts brackets and braces outside strings and ahead of a `#`. A line is blank, a comment, a header that is the whole line outside a trailing comment, or a key with its value. |
//! | M2 | Manifest | No value leaves a bracket, a brace or a string open at its line's end, and no line but a whole-line comment holds a triple quote. |
//! | M3 | Manifest | No line but a whole-line comment holds a backslash, and no byte order mark stands at the file's start. |
//! | M4 | Manifest | The package's `build` key and a target's `path` key each stand as a bare key with a one-line string under their plain header. A `members` key stands nowhere but as a bare key with double-quoted strings under `[workspace]`, and a target's `name` is no single-quoted string, which a reader of lines drops. |
//! | W1 | Walk | No entry of a directory the rule reads has a name that is no UTF-8 text. |
//! | W2 | Walk | No merge meets a key twice. |
//! | W3 | Walk | No root is written with a `/` at its end, and each component between the checkout and a root is checked: none is a link. |
//! | T1 | Test [`TEXT_CASES`] lists | Each line that holds the lab cfg's name or the marker's is, whole, a line the list states for that name, and each line the list states stands as many times as the list has rows of it. |
//!
//! The forms have limits, which stand as they are. The rows give the closed form of what clauses 1 to 5 read,
//! and row T1 that of a listed test for clause 6 as well; beyond it
//! clauses 6 and 7 read by the spellings their own text above lists. The workflows, hooks, scripts and unit
//! files are read by the letters of the cfg's name and of the marker's alone, so a file that spells one
//! through an escape of its own format is outside every row. The fuzz package's manifest is read by those
//! letters as well, and so is a test of `crates/sim-host`, of `crates/kestrike-tools` or of `crates/kestrike-c`:
//! a name that its text
//! assembles, or takes from another file, is outside every row. A test [`TEXT_CASES`] lists is read by its
//! lines (row T1): the rule holds which lines of the test hold the two names and how often, and neither where
//! a line stands or runs nor what a case does with a value that a listed line gives it. A listed line counts
//! wherever it stands whole: inside a block comment or a string whose ends stand on other lines, under a
//! `cfg` that no build meets and in a function that no case calls, as in a case that runs, so a row does not
//! show that its comparison is made. The closure `named` of the listed test gives both names on to what
//! calls it, so a build that one of its cases starts with a name that it got there, or from another listed
//! line, and does not spell is not found. Of the
//! tools crate the rule reads the sources, the manifest and the Rust files under its tests: its build script,
//! which writes the list of the tests' modules, and a test target that its manifest places outside `tests` are
//! not read. Of `crates/kestrike-c` the rule reads the same three, and neither its build script nor a file
//! under its tests that is no Rust file. A build script that assembles the text of a
//! directive when it runs, or prints one from a file it opens, a build dependency, and the fuzz package's
//! build script are not read. The rows read tokens and expand no macro: a macro of another file, which a
//! declaring file can invoke only under a name R6 admits, a name that an import or a generic parameter gives
//! to another
//! type, and a helper trait that projects a subject out of the one position R4 leaves are outside them, and
//! so is an `unsafe` block that names no subject, in a library file that declares none and in a function
//! whose signature names none. A function of a declaring file outside the `impl` blocks of the
//! qualification and of the verified assignment that writes a field of one is outside clause 2, which lists
//! those blocks' functions alone. The readers count a construction in the positions the paragraph above names
//! and in no other: a
//! construction behind text that reads as an item header or a return type is outside them. A module's
//! file that a `#[path]` attribute names outside the files the
//! rule reads is not read: in a declaring file such a module stands under `#[cfg(test)]`, as every module
//! there does, and elsewhere it is no descendant of a declaring file's module, so it constructs no subject,
//! whose fields are private to that module, and it compiles its lab code only where the cfg is set.
//! In a declaring file some text that constructs nothing stands between the tokens the paragraph above
//! names and counts as a construction, so such code fails the rule until the rule names it: `Self` in a
//! type or a bound where the walk back reads no item header and no return type, behind `&`, inside a
//! generic list or inside a parenthesized or bracketed group, as `&Self`, `Option<Self>`, `[Self; 2]`,
//! `Fn(&Self)` and `-> (&Self,)` hold it; a subject's name with no `&` ahead of it between the tokens listed
//! there in a type, as a tuple's type, the parameter list of a function pointer or of an `Fn` bound, the
//! middle of a generic list and a generic parameter's default ahead of a comma hold it; a subject's name
//! directly behind one `&`, with one `mut` or not, between the same tokens
//! outside a function's signature and where the innermost group around it is no `fn` pointer's parameter
//! list, as the `Fn` bound of a
//! struct's header, of a field's declared type or of a local's type holds it; a subject's name directly
//! ahead of the `as` of a qualified path; inside a function's body a
//! subject's name or `Self`, directly or behind one `&` and one `mut`, directly behind `[`, as an array's or
//! a slice's type and an index hold it; and there a closure's typed parameter ahead of a comma where the
//! closure's `|` stands behind another token than those the paragraph above lists, or behind a comma where
//! a `|` that none of those tokens leads stands ahead of it in the group, as in
//! `call(low | high, |gate: &HostGate, more: u8| more)`. The `compile_fail` doctests on the gate
//! types and in the three libraries' documentation hold the default build from outside the crate, and
//! [`STANDING`] and [`LAB_BLOCKS`] hold those doctests to their text, and [`HOST_VALUE`] and [`HOST_LAB`] hold the
//! host gate's value type and its lab constructor to theirs. The pinned stable toolchain's doc-test run
//! shows that each block fails to compile; the error code a block states is checked by a nightly toolchain's run
//! alone. A `cfg` attribute on an enclosing `impl` or module only narrows the builds that compile a function, so
//! the rule reads the function's own.
//!
//! Each case that plants in a copy of [`tree`] holds `ONE_TREE` of the closed-clients guard from its first
//! statement to its end: it holds a copy of the workspace's sources of its own, and the lock bounds how many of
//! those copies stand at once in the test process, whose peak resident memory the workspace lane holds to
//! `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`, to the copies of one case. A case that reads [`tree`] and copies
//! nothing takes no lock. A new case that holds such a copy takes it.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::clients_closed_tests::{
    Files, ONE_TREE, binary_sources, edited, members, string_fields, workspace,
};
use crate::failover::assignment::Assignment;
use crate::failover::assignment_tests::{HOST_KEY, sample};
use crate::oracle::guard_tests::{is_identifier, sources, tokens};
use crate::sim::chaos_guard_tests::{
    closing, enclosing, excludes_non_test, functions, implemented, item_end,
};

/// The lab cfg's name.
const LAB: &str = "kestrike_lab";
const GATE: &str = "crates/kestrike/src/host/gate.rs";
const RECONCILE: &str = "crates/kestrike/src/failover/reconcile.rs";
const ASSIGNMENT: &str = "crates/kestrike/src/failover/assignment.rs";
const OWNER: &str = "crates/kestrike-aws/src/bin/kestrike-owner/";
const GATES: [&str; 3] = ["HostGate", "StandbyGate", "OperatorRelease"];
const QUALIFICATION: &str = "LabQualification";
const VERIFIED: &str = "AuthenticatedAssignment";
/// The names whose constructions the rule reads: the gate types, the qualification and the verified assignment.
const SUBJECTS: [&str; 5] = [
    "HostGate",
    "StandbyGate",
    "OperatorRelease",
    QUALIFICATION,
    VERIFIED,
];
/// The packages whose manifests declare the lab cfg and whose tests and build scripts the rule reads: the owner
/// binary's package and the kernel crate it calls.
const PACKAGES: [&str; 2] = ["crates/kestrike", "crates/kestrike-aws"];

/// A construction site the rule admits: its file, the type it constructs, the function that holds it, named
/// with the type whose inherent `impl` holds it (`verify` is a function of its module), the
/// predicates of that function's `cfg` attributes and the tokens of its parameter list, joined by single spaces.
type Admitted = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

/// The parameter list of a gate type's lab constructor and of the qualification's constructor, as tokens.
const BY_QUALIFICATION: &str = "_qualification : & LabQualification";
const BY_ASSIGNMENT: &str = "assignment : & AuthenticatedAssignment , _here : BuiltHere";

/// The six constructors of the gate types and the one construction site of the qualification and of the verified
/// assignment. A subject's first row names the file that declares it.
const ADMITTED: [Admitted; 8] = [
    (GATE, "HostGate", "HostGate::qualified", &["test"], ""),
    (GATE, "HostGate", "HostGate::serving", &["test"], ""),
    (GATE, "HostGate", "HostGate::lab", &[LAB], BY_QUALIFICATION),
    (
        RECONCILE,
        "StandbyGate",
        "StandbyGate::qualified",
        &["test"],
        "",
    ),
    (
        RECONCILE,
        "StandbyGate",
        "StandbyGate::lab",
        &[LAB],
        BY_QUALIFICATION,
    ),
    (
        RECONCILE,
        "OperatorRelease",
        "OperatorRelease::diagnosed",
        &["test"],
        "",
    ),
    (
        GATE,
        QUALIFICATION,
        "LabQualification::new",
        &[],
        BY_ASSIGNMENT,
    ),
    (
        ASSIGNMENT,
        VERIFIED,
        "verify",
        &[],
        "bytes : & [ u8 ] , key : & [ u8 ; 32 ]",
    ),
];

/// The field list each gate type is declared with, as its text from the opening parenthesis to the `;`. The host
/// gate holds the unit in a build without `test`, and in a test build the private value that records which of
/// its two test constructors made it, which `HostGate::admit` reads; the other two hold the unit in every build.
const FIELDS: [(&str, &str); 3] = [
    ("HostGate", "(#[cfg(not(test))] (), #[cfg(test)] Held);"),
    ("StandbyGate", "(());"),
    ("OperatorRelease", "(());"),
];

/// The methods of the qualification and of the verified assignment: each type's file and the functions of its
/// `impl` blocks, named as [`ADMITTED`] names a function. The fields of both types are private, so only a
/// function of the declaring file changes a value behind its construction, and none of these takes `mut`.
const METHODS: [(&str, &str, &[&str]); 2] = [
    (
        GATE,
        QUALIFICATION,
        &[
            "LabQualification::new",
            "LabQualification::instance",
            "LabQualification::volume",
        ],
    ),
    (ASSIGNMENT, VERIFIED, &["AuthenticatedAssignment::fields"]),
];

/// The Rust sources that may hold the lab cfg's name: library files of `crates/kestrike` and sources of the owner
/// binary. This file and the reach guard's cases hold the name as text. A test [`TEXT_CASES`] lists holds it
/// as well and is clause 4's.
const LAB_SOURCES: [&str; 36] = [
    "crates/kestrike-aws/src/bin/kestrike-owner/main.rs",
    BIND_MOD,
    "crates/kestrike/src/bind/binder.rs",
    "crates/kestrike/src/bind/boot_mark.rs",
    "crates/kestrike/src/bind/held_memory.rs",
    "crates/kestrike/src/bind/owners_root.rs",
    ASSIGNMENT,
    RECONCILE,
    RULE,
    CONFIG,
    GATE,
    BUILT,
    HOST_MOD,
    PROVISION,
    SERVING,
    "crates/kestrike/src/native/device_file.rs",
    "crates/kestrike/src/native/mod.rs",
    "crates/kestrike/src/native/pci.rs",
    "crates/kestrike/src/oracle/reach_guard_tests.rs",
    STORE,
    "crates/kestrike/src/storage/store/mod.rs",
    "crates/kestrike/src/storage/store/watermark.rs",
    ACCEPTANCE,
    DEVICE_MOD,
    PORTABLE,
    SCRIPTED,
    DISK,
    "crates/kestrike/src/storage/device/spdk/connect.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/counted.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/loads.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/mod.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/gated/authority.rs",
    HELD,
    SPDK_MOD,
    WITHHELD,
];

/// This file.
const RULE: &str = "crates/kestrike/src/gates_closed_tests.rs";
const ACCEPTANCE: &str = "crates/kestrike/src/storage/device/acceptance.rs";
const BIND_MOD: &str = "crates/kestrike/src/bind/mod.rs";
const CONFIG: &str = "crates/kestrike/src/host/config.rs";
const HOST_MOD: &str = "crates/kestrike/src/host/mod.rs";
const PROVISION: &str = "crates/kestrike/src/host/provision.rs";
const SERVING: &str = "crates/kestrike/src/net/serving.rs";
const STORE: &str = "crates/kestrike/src/soak/store.rs";
const PORTABLE: &str = "crates/kestrike/src/storage/portable/mod.rs";
const SCRIPTED: &str = "crates/kestrike/src/storage/portable/scripted.rs";
/// The storage driver's files that name the lab cfg: the module that declares the withheld attach's lab items,
/// the two module files that declare it and give the door its path, and the driver's file, which holds the
/// attach and the install of an authority on it for tests and under the lab cfg alone.
const WITHHELD: &str = "crates/kestrike/src/storage/device/spdk/withheld.rs";
const HELD: &str = "crates/kestrike/src/storage/device/spdk/held.rs";
const SPDK_MOD: &str = "crates/kestrike/src/storage/device/spdk/mod.rs";
const DEVICE_MOD: &str = "crates/kestrike/src/storage/device/mod.rs";
const DISK: &str = "crates/kestrike/src/storage/device/spdk/disk.rs";

/// The lab items the owner binary reaches beside the gates' lab constructors, each by its name and the library
/// file that declares it under the lab cfg: the file store's client, the
/// configured listing, the provision with the value it admits, whose methods are the provision's writes and
/// the reset of a cycle's start, the guard of the process's SIGTERM, the lab
/// clock with its provider, and the withheld attach of the storage controller with the handle it returns, what
/// an end hands back for its stop and the stopped controller. A file's items stand in the order the clause
/// reports them: the first one a build
/// without the cfg compiles. The lab clock stands ahead of its provider because its body names the provider,
/// and the provision ahead of the value it returns for the same reason, so an opened `lab_clock` or
/// `lab_provision` is reported as itself and the planted rows keep one finding each; the withheld attach stands
/// ahead of its handle for the same reason.
const LAB_ITEMS: [(&str, &str); 13] = [
    ("lab_client", STORE),
    ("LabListing", CONFIG),
    ("lab_provision", PROVISION),
    ("LabProvision", PROVISION),
    ("LabStop", SERVING),
    ("lab_clock", SCRIPTED),
    (PROVIDER, SCRIPTED),
    ("lab_withheld_attach", WITHHELD),
    ("LabPending", WITHHELD),
    ("LabHanded", WITHHELD),
    ("LabStopped", WITHHELD),
    ("LabHeldDrive", HELD),
    ("LabRangesStore", STORE),
];

/// The lab clock's provider, which is private to its file.
const PROVIDER: &str = "LabClock";

/// The lab items the door does not re-export: the lab clock's provider, and the value the provision returns,
/// which the binary holds and never names.
const UNEXPORTED: [&str; 2] = [PROVIDER, "LabProvision"];

/// The declarations a lab build takes of the lab items, each by its file, its keyword and its name: the items
/// of [`LAB_ITEMS`], the configuration's method that makes the listing, and each item-level `impl` block of
/// the listing, of the stop guard, of the provider and of the value the provision returns, named by the type
/// it implements or implements a trait
/// for. Each stands under the lab cfg as its one `cfg` attribute, so no second `cfg` of its own, as
/// `cfg(debug_assertions)` would be, ahead of it or as an inner attribute of its body, takes one out of a lab
/// build.
/// The withheld attach's three types are
/// aliases of types its module compiles for tests as well, so they take a row each as a `type` and no `impl`
/// is theirs alone.
const LAB_DECLARED: [(&str, &str, &str); 18] = [
    (STORE, "fn", "lab_client"),
    (CONFIG, "struct", "LabListing"),
    (CONFIG, "fn", "listing"),
    (CONFIG, "impl", "LabListing"),
    (PROVISION, "fn", "lab_provision"),
    (PROVISION, "struct", "LabProvision"),
    (PROVISION, "impl", "LabProvision"),
    (SERVING, "struct", "LabStop"),
    (SERVING, "impl", "LabStop"),
    (SCRIPTED, "fn", "lab_clock"),
    (SCRIPTED, "struct", PROVIDER),
    (SCRIPTED, "impl", PROVIDER),
    (WITHHELD, "fn", "lab_withheld_attach"),
    (WITHHELD, "type", "LabPending"),
    (WITHHELD, "type", "LabHanded"),
    (WITHHELD, "type", "LabStopped"),
    (HELD, "type", "LabHeldDrive"),
    (STORE, "type", "LabRangesStore"),
];

/// The lab door, the one library file beside the declaring files that names a lab item, and its declaration in
/// [`HOST_MOD`]. It re-exports every lab item but those of [`UNEXPORTED`].
const DOOR: &str = "crates/kestrike/src/host/lab.rs";
const DOOR_DECLARED: &str = "#[cfg(kestrike_lab)]\npub mod lab;";

/// The assignment's signer, which the provision calls: its attribute in [`ASSIGNMENT`], under which a build
/// with neither `test` nor the lab cfg compiles no signer.
const SIGNER: &str = "#[cfg(any(test, kestrike_lab))]\nimpl Assignment {\n";

/// The declaration of the fixture clock's module in [`PORTABLE`], the names of the scripted fixture, which
/// the test build and a build under the feature `measure` compile, and the functions a build with neither
/// `test` nor the feature `measure` compiles of the fixture's file, sorted by name: the lab clock's
/// constructor and the two methods of the provider's clock implementation.
const FIXTURE_DECLARED: &str =
    "#[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) mod scripted;";
const FIXTURE: [&str; 2] = ["ScriptedClock", "ClockScript"];
const PROVIDED: [&str; 3] = ["lab_clock", "read", "scale"];

/// The declaration of the supervisor's shell in [`BIND_MOD`]: the module compiles for tests and under the lab
/// cfg alone.
const SHELL_DECLARED: &str = "#[cfg(any(test, kestrike_lab))]\npub mod supervise;";

/// The manifests that declare the lab cfg to the compiler's cfg check.
const DECLARING: [&str; 2] = [
    "crates/kestrike-aws/Cargo.toml",
    "crates/kestrike/Cargo.toml",
];

/// The lane script, the one file of the tree that sets the lab cfg, and the text that opens the assignment of
/// its lab step's flags, where the script holds the cfg's name.
const LANE: &str = "scripts/rust-lane.sh";
const LANE_FLAGS: &str = "\n  lab_flags=\"--cfg kestrike_lab ";

/// The lab guard's marker: the environment variable in which a setter of the lab cfg names itself, which the
/// guard reads.
const MARKER: &str = "KESTRIKE_LAB_SETTER";

/// The environment variable in which a lab build names the instance that builds it.
const BUILDER: &str = "KESTRIKE_LAB_INSTANCE";

/// The sources that hold [`BUILDER`]: the file whose one item reads it ([`WORD`]), this file, and the owner binary's
/// cases, of which one gives it to a child to show that a running program does not read it.
const BUILDER_SOURCES: [&str; 3] = [
    BUILT,
    RULE,
    "crates/kestrike-aws/src/bin/kestrike-owner/run/tests.rs",
];

/// The file whose one item reads [`BUILDER`].
const BUILT: &str = "crates/kestrike/src/host/built_here.rs";

/// The one item that reads [`BUILDER`], as it stands in [`BUILT`]. `option_env!` reads the variable where the
/// crate is compiled, so the running host's environment gives the program no other name.
const WORD: &str = concat!(
    "#[cfg(kestrike_lab)]\n",
    "const BUILT_ON: Option<&str> = ::core::option_env!(\"KESTRIKE_LAB_INSTANCE\");\n",
);

/// The Rust sources that hold the marker's name: this file, which holds it as text, and the gate's file, whose
/// guard reads it. A test [`TEXT_CASES`] lists holds it beside them.
const MARKER_SOURCES: [&str; 2] = ["crates/kestrike/src/gates_closed_tests.rs", GATE];

/// The text of the lane script's lab step that assigns the marker its commands carry, where the script holds
/// the marker's name.
const LANE_MARKER: &str = "\n  lab_marker=\"KESTRIKE_LAB_SETTER=workspace-lane\"\n";

/// The tests of the tools crate that hold the lab cfg's name and the marker's name as text their cases compare:
/// the cases that hold the lane script's lab step and the lane case behind it, the owner binary's lab line and
/// the gate's guard to the texts they state. A test of that crate can start a build, so [`sets_cfgs`] names
/// each Rust file under its tests, and the rule does not tell a text that a case compares from one that a case
/// hands to a build. So the list names lines and passes no file: for each test it holds, in the file's order,
/// the name and the whole text of each line that holds that name, and a line that stands twice has two rows.
/// Row T1 of the module's table refuses, for the cfg's name, which clause 4 holds, and for the marker's, which
/// clause 6 holds, a line of a listed test that holds the name and has no row, and a row's line that the test
/// holds another count of times than the list has rows of it ([`line_findings`]).
const TEXT_CASES: [(&str, &[(&str, &str)]); 1] = [(
    "crates/kestrike-tools/tests/rust_lane_text.rs",
    &[
        (LAB, r#"        "\"--cfg kestrike_lab -D warnings\"\n","#),
        (
            MARKER,
            r#"        "  lab_marker=\"KESTRIKE_LAB_SETTER=workspace-lane\"\n","#,
        ),
        (
            LAB,
            r#"    assert_eq!(script.matches("kestrike_lab").count(), 1);"#,
        ),
        (
            MARKER,
            r#"    assert_eq!(script.matches("KESTRIKE_LAB_SETTER").count(), 1);"#,
        ),
        (
            LAB,
            r##"        main.contains("#[cfg(all(test, kestrike_lab))]\nmod lab_tests;\n"),"##,
        ),
        (LAB, r#"        text.replace("$lab_cfg", "kestrike_lab")"#),
        (
            MARKER,
            r#"            .replace("${lab_marker%%=*}", "KESTRIKE_LAB_SETTER")"#,
        ),
        (
            LAB,
            r##"            "#[cfg(kestrike_lab)]\nconst LAB: &str = \"{line}\";\n""##,
        ),
        (LAB, r#"        "    #[cfg(kestrike_lab)]\n","#),
        (LAB, r#"        "    #[cfg(not(kestrike_lab))]\n","#),
        (
            LAB,
            r#"        .split_once("\n#[cfg(kestrike_lab)]\nconst _: () = ::core::assert!(\n")"#,
        ),
    ],
)];

/// The lab guard with its attribute, as it stands in the gate's file: one `const` item under the lab cfg alone.
/// `env!` refuses an unset marker and the assertion an empty one, each with the guard's message.
const GUARD: &str = concat!(
    "#[cfg(kestrike_lab)]\n",
    "const _: () = ::core::assert!(\n",
    "    !::core::env!(\n",
    "        \"KESTRIKE_LAB_SETTER\",\n",
    "        \"kestrike lab guard: the cfg kestrike_lab reached this build with no setter named in KESTRIKE_LAB_SETTER\"\n",
    "    )\n",
    "    .is_empty(),\n",
    "    \"kestrike lab guard: the cfg kestrike_lab reached this build with no setter named in KESTRIKE_LAB_SETTER\"\n",
    ");\n",
);

const SELECTED: &str = r#"#[cfg(any(test, all(feature = "measure", kestrike_lab)))]
pub(super) fn serving_selected(kind: DeviceKind) -> bool {
    assumed(kind)
}

#[cfg(not(any(test, all(feature = "measure", kestrike_lab))))]
pub(super) const fn serving_selected(_: DeviceKind) -> bool {
    false
}

#[cfg(not(any(test, all(feature = "measure", kestrike_lab))))]
const _: () = assert!(
    !serving_selected(DeviceKind::Ebs)
        && !serving_selected(DeviceKind::Nvme)
        && !serving_selected(DeviceKind::Hdd),
    "only the crate's tests and a lab build of the measuring program select a single-reach kind that a serving admission accepts"
);
"#;

const JOINED: [&str; 2] = [
    r#"all(feature="measure",kestrike_lab"#,
    r#"all(kestrike_lab,feature="measure""#,
];

const MEASURING: [&str; 3] = ["assume_label", "assume_supplies", "device::measure"];

const LAB_COMMANDS: [&str; 2] = ["\"${lab[@]}\"", "\"${lab_rustdoc[@]}\""];

const WIDER: [&str; 5] = ["--all-features", "--features", "-F", "--workspace", "--all"];

/// The text that opens a build script's directive for a cfg, in either spelling of Cargo's prefix.
const EMITS: &str = "rustc-cfg=";

/// The text that opens a build script's directive for a variable of the compiler's environment, which `env!`
/// reads, in either spelling of Cargo's prefix.
const SETS: &str = "rustc-env=";

/// The owner binary's root file.
const OWNER_MAIN: &str = "crates/kestrike-aws/src/bin/kestrike-owner/main.rs";

/// What a build of the owner binary without the lab cfg compiles: two imports, the refusal's constant and a
/// `main` that sets the three signals a write can be answered with ignored through the C library, returns
/// status 2 where one cannot be set, writes the refusal to standard error and returns status 2. The
/// comparison is by tokens, in which every string literal reads as an empty one; the case of `owner_cli`
/// holds the refusal's text.
const REFUSING: &str = r#"
use std::io::Write;
use std::process::ExitCode;
const REFUSAL: &str = "";
fn main() -> ExitCode {
    #[cfg(not(kestrike_lab))]
    for signal in [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU] {
        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
            return ExitCode::from(2);
        }
    }
    let _ = writeln!(std::io::stderr().lock(), "");
    ExitCode::from(2)
}
"#;

/// The file name extensions of systemd unit files.
const UNITS: [&str; 11] = [
    ".service",
    ".socket",
    ".device",
    ".mount",
    ".automount",
    ".swap",
    ".target",
    ".path",
    ".timer",
    ".slice",
    ".scope",
];

/// The longest file the rule reads, in bytes.
const TEXT_MAX: u64 = 4 << 20;

/// Linux's `O_NONBLOCK`, so an open of a FIFO that took a file's name returns at once.
const NONBLOCK: i32 = 0o4000;

/// Whether `dir` is a directory of the checkout at `root`. A path that does not exist, or that lies below a
/// regular file, is none.
///
/// # Panics
///
/// If `dir` is written with a `/` at its end, behind which the system reads a link as the directory it names;
/// if `dir` does not lie below `root` by named components alone; if a component of `dir` above its last is a
/// symbolic link (row W3 of the module's table, each); if `dir` itself is a symbolic link, whose target could
/// stand outside the checkout, the checkout among them where `dir` is `root`; or if a component cannot be
/// inspected for another reason than its absence,
/// which would pass a directory the walk cannot read as one the checkout does not hold.
fn directory(root: &Path, dir: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component::Normal;
    let shown = dir.display();
    assert!(
        !dir.as_os_str().as_bytes().ends_with(b"/"),
        "form W3: {shown}: a root that ends in `/`"
    );
    let below = dir.strip_prefix(root).ok();
    let below = below.filter(|below| below.components().all(|part| matches!(part, Normal(_))));
    let below = below.unwrap_or_else(|| panic!("form W3: {shown}: a root outside the checkout"));
    let named = |part: &&Path| !part.as_os_str().is_empty();
    let mut paths: Vec<_> = (below.ancestors().filter(named))
        .map(|part| root.join(part))
        .collect();
    paths.reverse();
    if paths.is_empty() {
        paths.push(dir.to_path_buf());
    }
    let mut held = true;
    for (at, path) in paths.iter().enumerate() {
        let seen = match fs::symlink_metadata(path) {
            Ok(seen) => seen,
            Err(error) if matches!(error.kind(), NotFound | NotADirectory) => return false,
            Err(error) => panic!("{}: {error}", path.display()),
        };
        let linked = seen.file_type().is_symlink();
        assert!(
            !linked || at + 1 == paths.len(),
            "form W3: {}: a symbolic link above a root",
            path.display()
        );
        assert!(!linked, "{}: a symbolic link", path.display());
        held = seen.is_dir();
    }
    held
}

/// Adds each regular file under `dir` whose path relative to `root` passes `keep`, as that path and its text,
/// descending into subdirectories where `deep` is set. A `dir` that does not exist adds nothing. The walk
/// follows no symbolic link, so every text it adds is a file of the checkout: a link that the walk neither
/// keeps nor would descend into is passed over.
///
/// # Panics
///
/// If `dir` is a symbolic link, or an entry under it is one that `keep` passes or that a deep walk meets; if a
/// kept entry is no regular file, is replaced between the read of its type and its open, or is longer than
/// [`TEXT_MAX`] bytes; if a listing or a read fails; if an entry's name is no UTF-8 text, which the map's key
/// could not tell from another entry's (row W1 of the module's table); if the map holds a kept file's key
/// already (row W2); or if a kept file's path lies outside `root`.
fn texts(root: &Path, dir: &Path, deep: bool, keep: &dyn Fn(&str) -> bool, found: &mut Files) {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    if !directory(root, dir) {
        return;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap_or_else(|| panic!("form W1: {}: a name that is no UTF-8 text", path.display()))
            .to_owned();
        let seen = fs::symlink_metadata(&path).unwrap();
        let kind = seen.file_type();
        if kind.is_dir() {
            if deep {
                texts(root, &path, deep, keep, found);
            }
            continue;
        }
        let kept = keep(&name);
        assert!(
            !kind.is_symlink() || !(deep || kept),
            "{name}: a symbolic link"
        );
        if !kept || kind.is_symlink() {
            continue;
        }
        assert!(kind.is_file(), "{name}: no regular file");
        let mut opened = fs::OpenOptions::new();
        let file = opened
            .read(true)
            .custom_flags(NONBLOCK)
            .open(&path)
            .unwrap();
        let meta = file.metadata().unwrap();
        assert!(
            meta.is_file() && (meta.dev(), meta.ino()) == (seen.dev(), seen.ino()),
            "{name}: replaced behind its type"
        );
        let mut bytes = Vec::new();
        let read = file.take(TEXT_MAX + 1).read_to_end(&mut bytes).unwrap();
        assert!(read as u64 <= TEXT_MAX, "{name}: above {TEXT_MAX} bytes");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        entered(found, name, text);
    }
}

/// Puts `text` into `files` under the key `name`.
///
/// # Panics
///
/// If the map holds the key already (row W2 of the module's table): a second file under one key would take
/// the first one's place, and the first would go unjudged.
fn entered(files: &mut Files, name: String, text: String) {
    assert!(
        !files.contains_key(&name),
        "form W2: {name}: a key met twice"
    );
    files.insert(name, text);
}

/// Adds to `found` each Rust file under `dir`, as the shared walker of the oracle's guard reads them, behind
/// the rule's own walk of the same directories, which keeps no file. That walker keys a file by a lossy text
/// of its name, under which two names that are no UTF-8 text can be one key; the walk ahead of it refuses
/// such a name (row W1 of the module's table). A `dir` that is no directory adds nothing.
///
/// # Panics
///
/// As [`texts`] and the shared walker do.
fn sourced(root: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
    if directory(root, dir) {
        texts(root, dir, true, &|_| false, &mut Files::new());
        sources(root, dir, found);
    }
}

/// The files the rule reads, keyed as [`workspace`] keys them: its manifests and `src/` trees; each build script
/// and each Rust file under `tests`, `examples` and `benches` of [`PACKAGES`]; the manifest, the Cargo
/// configuration and the targets of the kernel crate's fuzz package; each Rust file under the tests of
/// `crates/sim-host`, of `crates/kestrike-tools` and of `crates/kestrike-c`; each file of a `.cargo` directory at the
/// root, in `crates` or in a crate; each file under `.github`, under `.githooks` and under `scripts`; and each
/// unit file directly in a crate's
/// directory. The first call of a test process reads the files, and every call returns that one read.
///
/// # Panics
///
/// If a directory or file the rule reads cannot be read.
fn tree() -> &'static Files {
    static TREE: OnceLock<Files> = OnceLock::new();
    TREE.get_or_init(read)
}

fn read() -> Files {
    let root = checkout(Path::new(env!("CARGO_MANIFEST_DIR")));
    named(root);
    let mut files = workspace();
    beside(root, &mut files);
    files
}

/// One reader's results from the tree's texts ([`tree`]), keyed by `(row, path)`. [`holders`] keys a result
/// over the whole tree by `(name, "")`.
struct Kept<T>(Mutex<BTreeMap<(String, String), T>>);

impl<T: Clone> Kept<T> {
    const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    /// Concurrent misses for the same `(row, path)` each run `reader`; the last insertion determines the
    /// cached value.
    fn read(&self, row: &str, path: &str, reader: impl FnOnce() -> T) -> T {
        let key = (row.to_owned(), path.to_owned());
        let held = self.0.lock().unwrap().get(&key).cloned();
        held.unwrap_or_else(|| {
            let read = reader();
            self.0.lock().unwrap().insert(key, read.clone());
            read
        })
    }
}

/// The paths of the tree's files whose text holds `name`, in path order.
fn holders(name: &str) -> Vec<&'static str> {
    static HOLDERS: Kept<Vec<&'static str>> = Kept::new();
    let holds = |(_, text): &(&String, &String)| text.contains(name);
    let paths = || tree().iter().filter(holds).map(|(path, _)| path.as_str());
    HOLDERS.read(name, "", || paths().collect())
}

/// A map of files for one pass of the rule's readers. `changed` lists the paths in `files`, in path order,
/// whose entries are new or differ from [`tree`]. A reader's result over one file is a function of the file's
/// path and text, so `Reading::kept` can reuse tree results for unchanged entries.
struct Reading<'f> {
    files: &'f Files,
    changed: Vec<&'f str>,
}

impl<'f> Reading<'f> {
    fn of(files: &'f Files) -> Self {
        let tree = tree();
        let changed = |(path, text): (&'f String, &'f String)| {
            (tree.get(path) != Some(text)).then_some(path.as_str())
        };
        let changed = files.iter().filter_map(changed).collect();
        Self { files, changed }
    }

    /// Returns `kept`'s result for `(row, path)` where `text` is the map's own entry for `path` and equals
    /// the tree's text. `reader` reads every other text.
    fn kept<T: Clone>(
        &self,
        kept: &Kept<T>,
        row: &str,
        path: &str,
        text: &str,
        reader: impl FnOnce() -> T,
    ) -> T {
        let own = |held: &String| std::ptr::eq(held.as_str(), text);
        let changed = self.changed.binary_search(&path).is_ok();
        if changed || !self.files.get(path).is_some_and(own) {
            return reader();
        }
        kept.read(row, path, reader)
    }

    /// The entries of the map whose text holds `name`, in path order.
    fn holding(&self, name: &str) -> Vec<(&'f String, &'f String)> {
        let files = self.files;
        let unchanged = |path: &&str| self.changed.binary_search(path).is_err();
        let kept = holders(name).into_iter().filter(unchanged);
        let mut found: Vec<_> = kept.filter_map(|path| files.get_key_value(path)).collect();
        let changed = (self.changed.iter()).filter_map(|path| files.get_key_value(*path));
        found.extend(changed.filter(|(_, text)| text.contains(name)));
        found.sort_unstable_by_key(|(path, _)| *path);
        found
    }
}

/// The checkout that holds the package directory `package`: that directory's grandparent by its written
/// components. A root written through `..` is one the system resolves behind a linked package directory or
/// a linked `crates`, in the link's target, where the walk would inspect another tree and never meet the
/// link (row W3 of the module's table).
fn checkout(package: &Path) -> &Path {
    let root = package.ancestors().nth(2);
    root.expect("a package stands two directories below its checkout")
}

/// Walks the directories of the checkout at `root` that the closed-clients guard's read ([`workspace`]) takes
/// its sources from, `crates` and each `crates/*/src` tree, and keeps no file. That read keys a source by a
/// lossy text of its name and merges by a plain extend; behind this walk each of its keys is the exact path
/// of one file, so its merge meets no key twice.
///
/// # Panics
///
/// If an entry's name is no UTF-8 text (row W1 of the module's table), if `root` holds no `crates`
/// directory, or as [`texts`] does.
fn named(root: &Path) {
    let none = |_: &str| false;
    let crates = root.join("crates");
    texts(root, &crates, false, &none, &mut Files::new());
    for entry in fs::read_dir(&crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        texts(root, &src, true, &none, &mut Files::new());
    }
}

/// Adds to `files` each file of the checkout at `root` that the rule reads beside the closed-clients guard's
/// manifests and `src/` trees, as [`tree`] lists them.
///
/// # Panics
///
/// If `root` holds no `crates` directory, if a directory or file the walk reads cannot be read, or if a walk
/// meets a key that `files` holds already (row W2 of the module's table).
fn beside(root: &Path, files: &mut Files) {
    let mut found = Vec::new();
    let all = |_: &str| true;
    for package in PACKAGES {
        let dir = root.join(package);
        let script = |name: &str| name.ends_with("/build.rs");
        texts(root, &dir, false, &script, files);
        for targets in ["tests", "examples", "benches", "fuzz/fuzz_targets"] {
            sourced(root, &dir.join(targets), &mut found);
        }
        let manifest = |name: &str| name.ends_with("/Cargo.toml");
        texts(root, &dir.join("fuzz"), false, &manifest, files);
        texts(root, &dir.join("fuzz/.cargo"), false, &all, files);
    }
    sourced(root, &root.join("crates/sim-host/tests"), &mut found);
    sourced(root, &root.join("crates/kestrike-tools/tests"), &mut found);
    sourced(root, &root.join("crates/kestrike-c/tests"), &mut found);
    for (name, text) in found {
        entered(files, name, text);
    }
    texts(root, &root.join(".cargo"), false, &all, files);
    texts(root, &root.join("crates/.cargo"), false, &all, files);
    texts(root, &root.join(".github"), true, &all, files);
    texts(root, &root.join(".githooks"), true, &all, files);
    texts(root, &root.join("scripts"), true, &all, files);
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let dir = entry.unwrap().path();
        texts(root, &dir.join(".cargo"), false, &all, files);
        let unit = |name: &str| UNITS.iter().any(|kind| name.ends_with(kind));
        texts(root, &dir, false, &unit, files);
    }
}

/// A function that holds a construction: its name behind the type whose inherent `impl` holds it, as
/// `Function::qualified` writes it, with ` (nested)` behind it where the function has no such type and stands
/// inside braces, as a function declared inside another, in a trait or in an `impl` whose owner the reader
/// lost does,
/// the predicate of each `cfg` attribute on it in source order, a
/// `cfg_attr` standing as `cfg_attr(...)`, the tokens of its generic parameter list and the tokens of its
/// parameter list, each joined by single spaces.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Holder {
    name: String,
    cfgs: Vec<String>,
    generics: String,
    parameters: String,
}

/// One construction of `subject`, with the innermost function that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Site {
    subject: &'static str,
    holder: Option<Holder>,
}

/// The index of the token that opens the group `tokens[close]` closes.
fn open_of(tokens: &[&str], close: usize) -> Option<usize> {
    let opener = match tokens[close] {
        ")" => "(",
        "]" => "[",
        _ => "{",
    };
    let mut level = 0usize;
    for at in (0..=close).rev() {
        if tokens[at] == tokens[close] {
            level += 1;
        } else if tokens[at] == opener {
            level -= 1;
            if level == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// The attributes on the item whose keyword stands at `item`, nearest first: the tokens inside each attribute's
/// brackets. The walk passes the item's visibility and qualifiers, which stand between its attributes and its
/// keyword.
fn attributes<'t, 's>(tokens: &'t [&'s str], item: usize) -> Vec<&'t [&'s str]> {
    let mut at = item;
    while at > 0 {
        match tokens[at - 1] {
            "pub" | "const" | "async" | "unsafe" | "default" | "extern" | "\"\"" => at -= 1,
            ")" => match open_of(tokens, at - 1) {
                Some(open) if open > 0 && tokens[open - 1] == "pub" => at = open - 1,
                _ => break,
            },
            _ => break,
        }
    }
    let mut found = Vec::new();
    while at > 1 && tokens[at - 1] == "]" {
        match open_of(tokens, at - 1) {
            Some(open) if open > 0 && tokens[open - 1] == "#" => {
                found.push(&tokens[open + 1..at - 1]);
                at = open - 1;
            }
            _ => break,
        }
    }
    found
}

/// The predicate of each `cfg` attribute among `attributes`, in source order and without blanks. A `cfg_attr`
/// stands as `cfg_attr(...)`, since it can apply a `cfg`.
fn predicates(attributes: &[&[&str]]) -> Vec<String> {
    let predicate = |attribute: &&[&str]| match attribute.split_first() {
        Some((&"cfg", rest)) if rest.len() >= 2 => Some(rest[1..rest.len() - 1].concat()),
        Some((&"cfg_attr", rest)) => Some(format!("cfg_attr{}", rest.concat())),
        _ => None,
    };
    attributes.iter().rev().filter_map(predicate).collect()
}

/// The place of the `(` that opens the parameter list of the function whose `fn` stands at `start`: the first
/// `(` behind the function's name and its generic parameter list, where it has one. The `>` of `->` and of `=>`
/// closes no list.
fn listed(tokens: &[&str], start: usize) -> usize {
    let mut open = start + 2;
    let mut level = 0usize;
    while tokens
        .get(open)
        .is_some_and(|token| *token != "(" || level > 0)
    {
        match tokens[open] {
            "<" => level += 1,
            ">" if !matches!(tokens[open - 1], "-" | "=") => level = level.saturating_sub(1),
            _ => {}
        }
        open += 1;
    }
    open.min(tokens.len())
}

/// The tokens of the generic parameter list of the function whose `fn` stands at `start`, from its `<` to its
/// `>` and joined by single spaces, or no text for a function that declares none. A generic parameter can carry
/// the name of a type the parameter list spells.
fn generics(tokens: &[&str], start: usize) -> String {
    let open = listed(tokens, start);
    tokens.get(start + 2..open).unwrap_or_default().join(" ")
}

/// The tokens of the parameter list of the function whose `fn` stands at `start`, joined by single spaces: the
/// group behind the function's name and its generic parameter list, where it has one.
fn parameters(tokens: &[&str], start: usize) -> String {
    let open = listed(tokens, start);
    let close = closing(tokens, open);
    tokens.get(open + 1..close).unwrap_or_default().join(" ")
}

/// Whether the name at `at` stands in an item header or a return type, where a `(` or `{` behind it opens a field
/// list or a body: walking back over the tokens of a path, a reference, a pointer, a lifetime, a generic list and
/// a bound reaches `impl`, `struct` or `->` before any other token, or the name stands directly behind `enum`
/// or `union`. Either word further ahead is a name of the path, and so is either one as a label's name and
/// ahead of `Self`, which no declaration names (row R3 of the module's table).
fn signature(tokens: &[&str], at: usize) -> bool {
    let labeled = |before: usize| before > 0 && tokens[before - 1] == "'";
    for before in (0..at).rev() {
        match tokens[before] {
            "impl" | "struct" => return true,
            "enum" | "union" if before + 1 == at && tokens[at] != "Self" && !labeled(before) => {
                return true;
            }
            ">" if before > 0 && tokens[before - 1] == "-" => return true,
            "&" | "*" | "::" | "'" | "<" | ">" | "," | "+" | "!" => {}
            word if is_identifier(word) => {}
            _ => return false,
        }
    }
    false
}

/// The place of the `{` that opens the body behind an item header whose tokens start at `from`: the first `{`
/// outside parentheses, brackets and generic argument lists. A parenthesized or bracketed group is passed
/// whole, so a comparison inside one opens no list, and a braced group inside a generic list is passed with
/// its list, as the readers of clause 7 take a header that row R1 does not read. A `;` outside every group
/// ends a header that has no body ([`header_end`]).
/// The header's closed form (row R1 of the module's table, [`header_refusal`]) holds no `{` inside a group.
fn body_of(tokens: &[&str], from: usize) -> Option<usize> {
    let end = header_end(tokens, from);
    (tokens.get(end) == Some(&"{")).then_some(end)
}

/// The place where the item header whose tokens start at `from` ends: of the `{` that opens its body or of
/// the `;` that ends a header with none, the first of either outside every group, as [`body_of`] passes
/// one; the count of the tokens where neither stands.
fn header_end(tokens: &[&str], from: usize) -> usize {
    let mut level = 0usize;
    let mut open = from;
    while open < tokens.len() {
        match tokens[open] {
            "(" | "[" => open = closing(tokens, open),
            "<" => level += 1,
            ">" if !matches!(tokens[open - 1], "-" | "=") => level = level.saturating_sub(1),
            "{" | ";" if level == 0 => return open,
            "{" => open = closing(tokens, open),
            _ => {}
        }
        open += 1;
    }
    tokens.len()
}

/// Whether the token at `at` stands in the signature of a named function: behind the nearest named `fn` ahead
/// of it and ahead of that header's end ([`header_end`]), the `{` that opens the function's body or the `;`
/// of a declaration with none. A name behind `&` there is a type or a bound, which takes a reference to the
/// subject and holds no value of it, but in the length expression of an array type ([`in_length`]).
fn in_signature(tokens: &[&str], at: usize) -> bool {
    let header = |start: usize| header_from(tokens, start).filter(|_| tokens[start] == "fn");
    let from = (0..at).rev().find_map(header);
    from.is_some_and(|from| at < header_end(tokens, from))
}

/// Whether the token at `at` stands in the length expression of an array type: a bracketed group holds it,
/// directly or inside further groups, and a `;` of that group's own stands ahead of it. The text behind that
/// `;` is a value, in a signature as elsewhere.
fn in_length(tokens: &[&str], at: usize) -> bool {
    let mut place = at;
    while let Some(open) = holder(tokens, place) {
        let own = |split: usize| tokens[split] == ";" && holder(tokens, split) == Some(open);
        if tokens[open] == "[" && (open + 1..place).any(own) {
            return true;
        }
        place = open;
    }
    false
}

/// Whether the token at `at` stands in the parameter list of a closure, where a `:` opens a parameter's type
/// and no field's value: among the tokens of the innermost group around it, a `|` directly behind `(`, `[`,
/// `{`, `,`, `;`, `=`, `:`, `=>`, `&`, `mut`, `move`, `async` or `return`, with no `=` directly behind it,
/// opens such a list, where no operand ends ahead of it, and the next `|` of that group closes it. A `|`
/// directly ahead of `=` is the bar of a compound assignment, which the readers' tokens split into `|` and
/// `=`, and an operand can end in `return`, as in `*return |= 1`: behind each of those tokens it is read as
/// a `|` behind any other token. A `|` behind any other token opens none, so a `|` between two operands
/// hides no field behind it. Such a `|` can also open a list that the scan does not read, and that list's
/// closing `|` can stand directly behind a comma: a `|` directly behind `,` with such a one ahead of it in
/// the group closes that list and opens none.
fn in_closure_parameters(tokens: &[&str], at: usize) -> bool {
    let mut listed = false;
    let mut unread = false;
    let mut place = holder(tokens, at).map_or(0, |open| open + 1);
    while place < at {
        let ahead = |back: usize| place.checked_sub(back).map_or("", |before| tokens[before]);
        match tokens[place] {
            "(" | "[" | "{" => place = closing(tokens, place),
            "|" if listed => listed = false,
            "|" => {
                let opens = matches!(
                    ahead(1),
                    "(" | "["
                        | "{"
                        | ","
                        | ";"
                        | "="
                        | ":"
                        | "&"
                        | "mut"
                        | "move"
                        | "async"
                        | "return"
                );
                let led =
                    tokens[place + 1] != "=" && (opens || (ahead(1) == ">" && ahead(2) == "="));
                let closes = led && unread && ahead(1) == ",";
                listed = led && !closes;
                unread = !led || (unread && !closes);
            }
            _ => {}
        }
        place += 1;
    }
    listed
}

/// The place from which the header of the item that the keyword at `at` opens is read: behind an item-level
/// `impl`, behind the `fn` of a named function, and where the header of an `unsafe` with a body of its own
/// starts ([`unsafe_header`]).
fn header_from(tokens: &[&str], at: usize) -> Option<usize> {
    let named = || tokens.get(at + 1).is_some_and(|name| is_identifier(name));
    match tokens[at] {
        "impl" => item_level(tokens, at).then_some(at + 1),
        "fn" => named().then_some(at + 1),
        "unsafe" => unsafe_header(tokens, at),
        _ => None,
    }
}

/// Whether the `impl` at `at` opens an item: it stands at the file's start or behind a closed item, an
/// attribute, an opening brace or `unsafe`. An `impl Trait` of a signature is none.
fn item_level(tokens: &[&str], at: usize) -> bool {
    at == 0 || matches!(tokens[at - 1], "}" | ";" | "]" | "{" | "unsafe")
}

/// The place of the first token that row R1 of the module's table refuses in the header read from `from`: a
/// `{` inside parentheses, brackets or a generic list, or a `!` other than directly behind `->`. The header
/// ends at its first `{` outside every group, which is its body, or at a `;` there. Behind such a header
/// [`body_of`] and the shared reader of functions take the same `{` for the body.
fn header_refusal(tokens: &[&str], from: usize) -> Option<usize> {
    let (mut nested, mut angle) = (0usize, 0usize);
    for at in from..tokens.len() {
        let grouped = nested + angle > 0;
        match tokens[at] {
            "(" | "[" => nested += 1,
            ")" | "]" => nested = nested.saturating_sub(1),
            "<" if nested == 0 => angle += 1,
            ">" if nested == 0 && !matches!(tokens[at - 1], "-" | "=") => {
                angle = angle.saturating_sub(1);
            }
            "{" if grouped => return Some(at),
            "!" if tokens.get(at.wrapping_sub(2)..at) != Some(&["-", ">"][..]) => return Some(at),
            "{" | ";" if !grouped => return None,
            _ => {}
        }
    }
    None
}

/// Each item-level `impl` block of `tokens`: the place of its `impl`, its body from the opening brace to the
/// closing one, and the subject the block implements or implements a trait for. The body opens at the first `{`
/// behind `impl` that stands outside parentheses, brackets and generic argument lists ([`body_of`]), and the
/// subject is read from the header ahead of it. An
/// `impl` of another name that names a subject, in an inherent `impl`'s header or in the type a trait is
/// implemented for, as an alias with the subject as its argument does, is an `impl` of that subject.
fn implementations(tokens: &[&str]) -> Vec<(usize, Range<usize>, Option<&'static str>)> {
    let item = |at: usize| tokens[at] == "impl" && item_level(tokens, at);
    let body = |at: usize| body_of(tokens, at + 1).map(|open| open..closing(tokens, open));
    let subject = |at: usize, body: &Range<usize>| {
        let header = &tokens[at..body.start];
        let (owner, via_trait) = implemented(header, 0);
        let target = (0..header.len())
            .find(|at| via_trait && header[*at] == "for" && header.get(at + 1) != Some(&"<"));
        let implementer = match target {
            Some(at) => {
                let rest = &header[at + 1..];
                let end = rest.iter().position(|token| *token == "where");
                &rest[..end.unwrap_or(rest.len())]
            }
            None => header,
        };
        let named = |subject: &&str| *subject == owner || implementer.contains(subject);
        SUBJECTS.iter().copied().find(named)
    };
    (0..tokens.len())
        .filter(|at| item(*at))
        .filter_map(|at| {
            let body = body(at)?;
            let subject = subject(at, &body);
            Some((at, body, subject))
        })
        .collect()
}

/// Whether the name at `at`, the end of a path that opens at `first`, stands where the text can give the type
/// another name (row R4 of the module's table): between a `type` and the `;` that ends that item, an alias
/// or an associated type, in every position but one. A name directly behind `&` in the parameter list of an
/// `fn` pointer type is none: such a type takes a reference to the subject and holds no value of it. The item
/// ends at the first `;` outside every bracket behind its `type`, or where the group that holds it closes.
fn aliased(tokens: &[&str], first: usize, at: usize) -> bool {
    let holds = |open: usize| {
        let mut level = 0usize;
        let end = |place: &usize| match tokens[*place] {
            "(" | "[" | "{" => {
                level += 1;
                false
            }
            ")" | "]" | "}" if level > 0 => {
                level -= 1;
                false
            }
            ")" | "]" | "}" => true,
            ";" => level == 0,
            _ => false,
        };
        tokens[open] == "type" && (open..tokens.len()).find(end).is_none_or(|end| end > at)
    };
    if !(0..at).any(holds) {
        return false;
    }
    let listed = holder(tokens, first)
        .is_some_and(|open| open > 0 && tokens[open] == "(" && tokens[open - 1] == "fn");
    !(listed && tokens[first - 1] == "&")
}

/// The place of the bracket that opens the innermost group around the token at `first`.
fn holder(tokens: &[&str], first: usize) -> Option<usize> {
    let mut level = 0usize;
    (0..first).rev().find(|place| match tokens[*place] {
        ")" | "]" | "}" => {
            level += 1;
            false
        }
        "(" | "[" | "{" if level > 0 => {
            level -= 1;
            false
        }
        "(" | "[" | "{" => true,
        _ => false,
    })
}

/// The body of each named function of `tokens`, from its opening brace to its closing one, each header read
/// as row R1 of the module's table reads one.
fn bodies(tokens: &[&str]) -> Vec<Range<usize>> {
    let named = |at: &usize| tokens[*at] == "fn" && header_from(tokens, *at).is_some();
    (0..tokens.len())
        .filter(named)
        .filter_map(|at| body_of(tokens, at))
        .map(|open| open..closing(tokens, open))
        .collect()
}

/// Whether the subject's name, or `Self`, at `at` stands where the text makes a value of the type: directly ahead
/// of `(` or `{`, with an empty generic argument list between or not, outside an item header and a return type
/// ([`signature`]); or, in the file that declares the
/// subject (`home`), where a tuple struct's name is its constructor function, as a bare value between `(`, `,`,
/// `=`, `{`, `;`, `=>`, `return` or `break`, with a label or not, and `)`, `,`, `;` or `}`, or ahead of `as`,
/// which gives the name another. The token
/// ahead of a bare value is the one ahead of the path that ends in it, read through one `&` and one `mut`, so
/// a reference to the constructor function is a value as the function is, and the token behind it is read
/// past an empty generic argument list. Behind such a reference the name between those tokens is none in two
/// places, where it is a type or a bound: where the innermost group around it is the parameter list of an
/// `fn` pointer type, and in the signature of a named function ([`in_signature`]) outside the length
/// expression of an array type ([`in_length`]). Inside a function's body of that file
/// (`inside`) the name also counts, behind such a reference or not, directly behind `[`, whatever follows
/// it, and behind `,` directly ahead of `]`, where an element of a bracketed list stands, and directly
/// behind `:` where `,` or `}` follows it, where a field's value stands, outside the parameter list of a
/// closure ([`in_closure_parameters`]). `Self` in that file counts in those places of a function's body as
/// the name does, and beside them wherever it
/// stands outside an item header and a return type, as [`signature`] reads them, the place directly behind
/// `:`, where a type annotation stands, and a path ahead of `::`.
/// In every file the name counts where the text can give the
/// type another name: inside a `type` alias or an associated type, in every position but one ([`aliased`]),
/// and ahead of
/// the `as` of an import, which a `;`, a `,` or a `}` closes behind the new name.
fn constructs(tokens: &[&str], at: usize, home: bool, inside: bool) -> bool {
    let mut first = at;
    while first > 1 && tokens[first - 1] == "::" && is_identifier(tokens[first - 2]) {
        first -= 2;
    }
    if first > 0 && tokens[first - 1] == "::" {
        first -= 1;
    }
    if aliased(tokens, first, at) {
        return true;
    }
    let referenced = |at: usize| at > 0 && tokens[at - 1] == "&";
    let mutable = first > 1 && tokens[first - 1] == "mut" && referenced(first - 1);
    let through = if mutable {
        2
    } else {
        usize::from(referenced(first))
    };
    let ahead = first - through;
    let before = if ahead == 0 { "" } else { tokens[ahead - 1] };
    let mut next = at + 1;
    if tokens.get(next..next + 3) == Some(&["::", "<", ">"][..]) {
        next += 3;
    }
    let behind = tokens.get(next).copied().unwrap_or("");
    let element = before == "[" || (before == "," && behind == "]");
    let field =
        before == ":" && matches!(behind, "," | "}") && !in_closure_parameters(tokens, first);
    match behind {
        "(" | "{" => !signature(tokens, at),
        "::" => false,
        _ if inside && (element || field) => true,
        _ if home && tokens[at] == "Self" => {
            (ahead < first || before != ":") && !signature(tokens, at)
        }
        ")" | "," | ";" | "}" => {
            let listed = |open: usize| open > 0 && tokens[open] == "(" && tokens[open - 1] == "fn";
            let pointed = || holder(tokens, first).is_some_and(listed);
            let signed = || in_signature(tokens, at) && !in_length(tokens, first);
            let typed = ahead < first && (pointed() || signed());
            let arm = before == ">" && ahead > 1 && tokens[ahead - 2] == "=";
            let labeled = ahead > 2 && tokens[ahead - 2] == "'" && tokens[ahead - 3] == "break";
            let valued = matches!(before, "(" | "," | "=" | "{" | ";" | "return" | "break");
            home && !typed && (arm || labeled || valued)
        }
        "as" => home || matches!(tokens.get(next + 2).copied(), Some(";" | "," | "}")),
        _ => false,
    }
}

/// The file that declares `subject`: the file of its first row of [`ADMITTED`].
fn home(subject: &str) -> &'static str {
    let row = ADMITTED.iter().find(|row| row.1 == subject);
    row.expect("each subject has a row").0
}

/// Each construction of a subject in `source`, the text of the file `path`, in file order ([`constructs`]). `Self`
/// stands for the subject of the innermost `impl` block that holds it, and a name in the header of an `impl`
/// block, between its `impl` and its body, is no construction.
fn constructions(path: &str, source: &str) -> Vec<Site> {
    let tokens = tokens(source);
    let functions = functions(source, &tokens);
    let bodies = bodies(&tokens);
    let impls = implementations(&tokens);
    let header = |at: usize| {
        let heads =
            |(start, body, _): &(usize, Range<usize>, _)| (*start..body.start).contains(&at);
        impls.iter().any(heads)
    };
    let mut sites = Vec::new();
    for (at, &token) in tokens.iter().enumerate() {
        let subject = match token {
            "Self" => implementer(&impls, at),
            name => SUBJECTS.iter().copied().find(|subject| *subject == name),
        };
        let Some(subject) = subject else { continue };
        let home = home(subject) == path;
        let inside = home && bodies.iter().any(|body| body.start < at && at < body.end);
        if !header(at) && constructs(&tokens, at, home, inside) {
            let holder = enclosing(&functions, at).map(|function| {
                let depth = |brace: &str| {
                    let ahead = tokens[..function.start].iter();
                    ahead.filter(|token| **token == brace).count()
                };
                let name = function.qualified();
                let nested = !name.contains("::") && depth("{") > depth("}");
                Holder {
                    name: if nested {
                        format!("{name} (nested)")
                    } else {
                        name
                    },
                    cfgs: predicates(&attributes(&tokens, function.start)),
                    generics: generics(&tokens, function.start),
                    parameters: parameters(&tokens, function.start),
                }
            });
            sites.push(Site { subject, holder });
        }
    }
    sites
}

/// The subject of the innermost `impl` block of `impls` whose body holds the token at `at`, which is the type
/// `Self` names there.
fn implementer(
    impls: &[(usize, Range<usize>, Option<&'static str>)],
    at: usize,
) -> Option<&'static str> {
    impls
        .iter()
        .filter(|(_, body, _)| body.contains(&at))
        .max_by_key(|(_, body, _)| body.start)
        .and_then(|(_, _, subject)| *subject)
}

/// The place from which the header behind the `unsafe` keyword at `at` is read up to its body: of its block,
/// or of the function, `impl`, trait or `extern` block it qualifies. An `unsafe` of an attribute
/// (`#[unsafe(no_mangle)]`) and of a function pointer type (`unsafe fn()`) has no body of its own and none.
fn unsafe_header(tokens: &[&str], at: usize) -> Option<usize> {
    let mut open = at + 1;
    if tokens.get(open) == Some(&"(") {
        return None;
    }
    while matches!(tokens.get(open), Some(&"extern") | Some(&"\"\"")) {
        open += 1;
    }
    if tokens.get(open) == Some(&"fn") && tokens.get(open + 1) == Some(&"(") {
        return None;
    }
    Some(open)
}

/// The `{` that opens the body of the `unsafe` keyword at `at`, found behind its header ([`unsafe_header`]) as
/// [`body_of`] finds an item's. An `unsafe` with no header has none, nor has a declaration that a `;` ends
/// ahead of any body.
fn unsafe_body(tokens: &[&str], at: usize) -> Option<usize> {
    body_of(tokens, unsafe_header(tokens, at)?)
}

/// Each subject that `source` names between an `unsafe` keyword and the close of that keyword's body
/// ([`unsafe_body`]), once for each such keyword, by its name or, inside an `impl` of it, as `Self`.
fn unsafe_subjects(source: &str) -> Vec<&'static str> {
    let tokens = tokens(source);
    let impls = implementations(&tokens);
    let mut found = Vec::new();
    for (at, _) in tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| **token == "unsafe")
    {
        let Some(open) = unsafe_body(&tokens, at) else {
            continue;
        };
        let close = closing(&tokens, open).min(tokens.len() - 1);
        let own: Vec<&str> = (at..=close)
            .filter(|place| tokens[*place] == "Self")
            .filter_map(|place| implementer(&impls, place))
            .collect();
        let named = |subject: &&str| tokens[at..=close].contains(subject) || own.contains(subject);
        found.extend(SUBJECTS.iter().copied().filter(|subject| named(subject)));
    }
    found
}

/// The files that declare a subject, the declaring files of rows R2, R5, R6 and R7 of the module's table.
const DECLARING_FILES: [&str; 3] = [GATE, RECONCILE, ASSIGNMENT];

/// The macros a declaring file may invoke under any path (row R6 of the module's table), and the two it may
/// invoke only directly behind `::core::`, as the lab guard spells them ([`GUARD`]). Each shows its whole
/// argument in the file's text, and an import of the file gives the rooted path to no other macro.
const MACROS: [&str; 3] = ["assert_eq", "matches", "debug_assert"];
const ROOTED_MACROS: [&str; 2] = ["assert", "env"];

/// Whether the word at `at` opens an item (row R2 of the module's table): one of the item keywords, `fn`
/// ahead of a name, `union` ahead of a name and its body, its generic list or its `where` clause, or `const`
/// ahead of a name and its `:`. The name of a lifetime is none.
fn item_word(tokens: &[&str], at: usize) -> bool {
    let next = |ahead: usize| tokens.get(at + ahead).copied().unwrap_or("");
    let keyword = match tokens[at] {
        "impl" | "struct" | "enum" | "trait" | "mod" | "static" | "use" | "extern" | "type" => true,
        "fn" => is_identifier(next(1)),
        "union" => is_identifier(next(1)) && matches!(next(2), "{" | "<" | "where"),
        "const" => next(2) == ":",
        _ => false,
    };
    keyword && (at == 0 || tokens[at - 1] != "'")
}

/// Whether the word `token`, a slice of `source`, is spelled there as a raw identifier (row R8 of the module's
/// table). The tokens drop the `r#`, so the source text directly ahead of the word tells.
fn raw(source: &str, token: &str) -> bool {
    is_identifier(token)
        && source[..token.as_ptr() as usize - source.as_ptr() as usize].ends_with("r#")
}

/// Whether the word at `at` names a macro that the text invokes outside row R6 of the module's table: it
/// stands directly ahead of `!` and a group, and is neither a name of [`MACROS`] nor one of [`ROOTED_MACROS`]
/// directly behind a `::core::` that opens its path. A keyword ahead of a negated group, as in `if !(..)`,
/// names no macro.
fn invoked_outside(tokens: &[&str], at: usize) -> bool {
    let word = tokens[at];
    let group = matches!(tokens.get(at + 2), Some(&"(" | &"[" | &"{"));
    let negated = ["if", "while", "match", "return", "break", "in"].contains(&word);
    if !(is_identifier(word) && tokens.get(at + 1) == Some(&"!") && group) || negated {
        return false;
    }
    let rooted = at >= 3
        && tokens[at - 3..at] == ["::", "core", "::"]
        && !(at >= 4 && (is_identifier(tokens[at - 4]) || tokens[at - 4] == ">"));
    !(MACROS.contains(&word) || (rooted && ROOTED_MACROS.contains(&word)))
}

/// The finding of `row` for a start of the Rust file `path` that the compiler drops and the readers' tokens
/// keep (rows R9 and S5 of the module's table), or `None`: a byte order mark, behind which the file's first
/// `impl` reads as no item, and a first line that opens with `#!` and no inner attribute's `#![`, behind which
/// the tokens can open a comment over code the compiler reads.
fn dropped_head(path: &str, row: &str, text: &str) -> Option<String> {
    let construct = if text.starts_with('\u{feff}') {
        "a byte order mark"
    } else if text.starts_with("#!") && !text.starts_with("#![") {
        "a `#!` line that is no attribute"
    } else {
        return None;
    };
    Some(format!("form {row}: {path}:1: {construct}"))
}

/// The first text of the Rust source `path` that stands outside the closed form of a source that names a
/// subject (rows R1, R2 and R5 to R9 of the module's table), as a finding with its line, or `None`. The
/// file's start is read first (R9, [`dropped_head`]); the other
/// rows are read in the file's order, and at one token in the table's order behind R8. No such source holds
/// a raw identifier, which the readers would take for the keyword it spells (R8, [`raw`]), and the header
/// of an item-level `impl`, of a named `fn` and of an `unsafe` holds no `{` inside a group and no `!` but
/// that of `-> !` (R1, [`header_refusal`]). In a declaring file ([`DECLARING_FILES`]) no item stands inside a
/// function's body, whatever the function's name (R2); no `#` stands in the field list of the qualification
/// or of the verified assignment,
/// whose lists the rule holds to no text as it holds a gate type's ([`FIELDS`]), so no attribute takes a
/// field out of a build (R5); the words `macro_rules`, `include`, `include_str` and `include_bytes` stand
/// nowhere, and no macro is invoked but the listed ones (R6, [`invoked_outside`]); and the tokens `0 :` stand
/// behind no `{`, `,` or attribute, so no brace form names a tuple struct's field under any name (R7). Rows
/// R3 and R4 are the readings of [`signature`] and [`aliased`].
fn source_form(path: &str, source: &str) -> Option<String> {
    if let Some(refused) = dropped_head(path, "R9", source) {
        return Some(refused);
    }
    let tokens = tokens(source);
    let declaring = DECLARING_FILES.contains(&path);
    let bodies = if declaring {
        bodies(&tokens)
    } else {
        Vec::new()
    };
    let unlisted = [QUALIFICATION, VERIFIED].map(|subject| {
        let declared = |at: &usize| {
            matches!(tokens[*at], "struct" | "enum" | "union")
                && tokens.get(at + 1) == Some(&subject)
                && matches!(tokens.get(at + 2), Some(&"(" | &"{"))
        };
        let list = (0..tokens.len()).find(declared);
        (subject, list.map(|at| at + 2..closing(&tokens, at + 2)))
    });
    let refused = |row: &str, at: usize, construct: &str| {
        let line = line_of(source, tokens[at]);
        Some(format!("form {row}: {path}:{line}: {construct}"))
    };
    for (at, &token) in tokens.iter().enumerate() {
        if raw(source, token) {
            return refused("R8", at, &format!("the raw identifier `r#{token}`"));
        }
        let header = header_from(&tokens, at);
        if let Some(place) = header.and_then(|from| header_refusal(&tokens, from)) {
            let construct = match tokens[place] {
                "!" => "a `!` in an item's header",
                _ => "a `{` inside a group of an item's header",
            };
            return refused("R1", place, construct);
        }
        if !declaring {
            continue;
        }
        let inside = |body: &Range<usize>| body.start < at && at < body.end;
        if bodies.iter().any(inside) && item_word(&tokens, at) {
            return refused("R2", at, &format!("`{token}` inside a function's body"));
        }
        let listed = |(_, list): &&(&str, Option<Range<usize>>)| {
            list.as_ref().is_some_and(|list| list.contains(&at))
        };
        if let Some((subject, _)) = unlisted.iter().find(listed).filter(|_| token == "#") {
            let construct = format!("a `#` inside the field list of {subject}");
            return refused("R5", at, &construct);
        }
        if ["macro_rules", "include", "include_str", "include_bytes"].contains(&token) {
            return refused("R6", at, &format!("the word `{token}`"));
        }
        if invoked_outside(&tokens, at) {
            return refused("R6", at, &format!("the macro invocation `{token}!`"));
        }
        let field = token == "0" && tokens.get(at + 1) == Some(&":");
        if field && at > 0 && matches!(tokens[at - 1], "{" | "," | "]") {
            return refused("R7", at, "the tokens `0 :` in a brace form");
        }
    }
    None
}

/// How a finding names a function's `cfg` attributes.
fn stated<S: AsRef<str>>(cfgs: &[S]) -> String {
    match cfgs {
        [] => "no cfg attribute".to_owned(),
        cfgs => cfgs
            .iter()
            .map(|cfg| format!("cfg({})", cfg.as_ref()))
            .collect::<Vec<_>>()
            .join(" and "),
    }
}

/// The clause that holds `subject`: 1 for a gate type, 2 for the qualification and the verified assignment.
fn clause(subject: &str) -> u8 {
    if GATES.contains(&subject) { 1 } else { 2 }
}

/// The Rust sources of `files` that hold `name`, in path order.
fn holding<'f>(
    files: &Reading<'f>,
    name: &str,
) -> impl Iterator<Item = (&'f String, &'f String)> + use<'f> {
    let sources = files.holding(name).into_iter();
    sources.filter(|(path, _)| path.ends_with(".rs"))
}

/// The findings of clauses 1 and 2 over the constructions in `files`: a site outside the functions [`ADMITTED`]
/// lists, a listed function under other `cfg` attributes, with a generic parameter list or with other
/// parameters, and a listed function that holds another count of sites than one.
fn site_findings(files: &Reading) -> Vec<String> {
    static SITES: Kept<Vec<Site>> = Kept::new();
    let mut found = Vec::new();
    let mut counts = [0usize; ADMITTED.len()];
    let sources = SUBJECTS.iter().flat_map(|subject| holding(files, subject));
    let sources: BTreeMap<_, _> = sources.collect();
    for (path, source) in sources {
        let sites = files.kept(&SITES, "", path, source, || constructions(path, source));
        for Site { subject, holder } in sites {
            let clause = clause(subject);
            let Some(holder) = holder else {
                found.push(format!(
                    "clause {clause}: {path} constructs {subject} outside a function"
                ));
                continue;
            };
            let name = &holder.name;
            let listed = ADMITTED
                .iter()
                .position(|row| (row.0, row.1, row.2) == (path.as_str(), subject, name.as_str()));
            let Some(row) = listed else {
                found.push(format!(
                    "clause {clause}: {path} constructs {subject} in {name}, which is no listed constructor"
                ));
                continue;
            };
            counts[row] += 1;
            let (_, _, _, cfgs, parameters) = ADMITTED[row];
            if holder.cfgs != cfgs {
                found.push(format!(
                    "clause {clause}: {path}: {name} stands under {}, where the rule lists {}",
                    stated(&holder.cfgs),
                    stated(cfgs)
                ));
            }
            if !holder.generics.is_empty() {
                found.push(format!(
                    "clause {clause}: {path}: {name} declares the generic parameters {}, where the rule lists none",
                    holder.generics
                ));
            }
            if holder.parameters != parameters {
                found.push(format!(
                    "clause {clause}: {path}: {name} takes ({}), where the rule lists ({parameters})",
                    holder.parameters
                ));
            }
        }
    }
    for ((path, subject, function, _, _), count) in ADMITTED.iter().zip(counts) {
        if count != 1 {
            found.push(format!(
                "clause {}: {path} holds {count} constructions of {subject} in {function}, where the rule lists one",
                clause(subject)
            ));
        }
    }
    found
}

/// The findings of clauses 1 and 2 over the declarations in `files`: a subject declared elsewhere than in its
/// file, or more or less than once; a declaration whose attributes name `Default`; a gate type whose field list
/// is not the one [`FIELDS`] gives it; a qualification or a verified assignment with a public field, with no
/// field list or
/// with an empty one, or declared as another kind of type than a struct, whose variants would be public; a
/// qualification declared under other `cfg` attributes than the lab cfg alone; and, in a declaring file, a module
/// outside `#[cfg(test)]`, which could make the type in a default build;
/// and a function of an `impl` block of the qualification or of the verified assignment that [`METHODS`] does
/// not list or whose signature holds `mut`, other than a function that holds a construction, which the sites'
/// findings name.
fn declaration_findings(files: &Reading) -> Vec<String> {
    static DECLARED: Kept<(usize, Vec<String>)> = Kept::new();
    static MODULES: Kept<Vec<String>> = Kept::new();
    static UNLISTED: Kept<Vec<String>> = Kept::new();
    let mut found = Vec::new();
    for subject in SUBJECTS {
        let clause = clause(subject);
        let mut declared = 0;
        for (path, source) in holding(files, subject) {
            let declarations = || {
                let (mut declared, mut found) = (0, Vec::new());
                let tokens = tokens(source);
                let keyword = |at: &usize| {
                    matches!(tokens[*at], "struct" | "enum" | "union" | "type" | "trait")
                        && tokens.get(at + 1) == Some(&subject)
                };
                for at in (0..tokens.len()).filter(keyword) {
                    declared += 1;
                    if path != home(subject) {
                        found.push(format!(
                            "clause {clause}: {path} declares {subject} outside its own file"
                        ));
                        continue;
                    }
                    let attributes = attributes(&tokens, at);
                    if attributes
                        .iter()
                        .any(|attribute| attribute.contains(&"Default"))
                    {
                        found.push(format!(
                            "clause {clause}: {path} derives Default for {subject}"
                        ));
                    }
                    let fields = &tokens[at + 2..closing(&tokens, at + 2).min(tokens.len())];
                    let listed = FIELDS.iter().find(|(gate, _)| *gate == subject);
                    let listed = listed.map(|(_, text)| crate::oracle::guard_tests::tokens(text));
                    let ends = tokens[at + 2..].iter().position(|token| *token == ";");
                    let stands = ends.map(|ends| &tokens[at + 2..=at + 2 + ends]);
                    if clause == 1 && listed.as_deref() != stands {
                        found.push(format!(
                        "clause 1: {path} declares {subject} with another field list than the rule lists"
                    ));
                    }
                    if clause == 2
                        && (tokens[at] != "struct"
                            || !matches!(fields.first(), Some(&"(") | Some(&"{"))
                            || fields.len() < 2
                            || fields.contains(&"pub"))
                    {
                        found.push(format!(
                        "clause 2: {path} declares {subject} with a public field or with no field list"
                    ));
                    }
                    let cfgs = predicates(&attributes);
                    if subject == QUALIFICATION && cfgs != [LAB] {
                        found.push(format!(
                        "clause 2: {path} declares {subject} under {}, where the rule lists cfg({LAB})",
                        stated(&cfgs)
                    ));
                    }
                }
                (declared, found)
            };
            let (count, refused) = files.kept(&DECLARED, subject, path, source, declarations);
            declared += count;
            found.extend(refused);
        }
        if declared != 1 {
            found.push(format!(
                "clause {clause}: the sources hold {declared} declarations of {subject}, where the rule reads one"
            ));
        }
    }
    for (path, clause) in [(GATE, 1), (RECONCILE, 1), (ASSIGNMENT, 2)] {
        let source = files
            .files
            .get(path)
            .map(String::as_str)
            .unwrap_or_default();
        let modules = || {
            let tokens = tokens(source);
            let mut found = Vec::new();
            for (at, pair) in tokens.windows(2).enumerate() {
                let module = pair[0] == "mod" && is_identifier(pair[1]);
                if module && predicates(&attributes(&tokens, at)) != ["test"] {
                    found.push(format!(
                        "clause {clause}: {path} declares the module {} outside #[cfg(test)]",
                        pair[1]
                    ));
                }
            }
            found
        };
        found.extend(files.kept(&MODULES, "", path, source, modules));
    }
    for (path, subject, listed) in METHODS {
        let source = files
            .files
            .get(path)
            .map(String::as_str)
            .unwrap_or_default();
        let methods = || {
            let mut found = Vec::new();
            let tokens = tokens(source);
            let sites = constructions(path, source);
            let constructs = |name: &str| {
                let holds =
                    |site: &Site| site.holder.as_ref().is_some_and(|held| held.name == name);
                sites.iter().any(holds)
            };
            for function in functions(source, &tokens) {
                let name = function.qualified();
                if !name.starts_with(&format!("{subject}::")) || constructs(&name) {
                    continue;
                }
                let open = body_of(&tokens, function.start).unwrap_or(tokens.len());
                let changes = tokens[function.start..open].contains(&"mut");
                if changes || !listed.contains(&name.as_str()) {
                    found.push(format!(
                    "clause 2: {path}: {name} is a method of {subject} the rule does not list, or one that takes `mut`"
                ));
                }
            }
            found
        };
        found.extend(files.kept(&UNLISTED, subject, path, source, methods));
    }
    found
}

/// Whether `path` names a file that can set a cfg for a build: a file that is no Rust source (a manifest, a Cargo
/// configuration file, a workflow, a hook, a script or a unit file), a build script of [`PACKAGES`], a source
/// or a test of `crates/sim-host`, or a test of `crates/kestrike-tools` or of `crates/kestrike-c`.
fn sets_cfgs(path: &str) -> bool {
    let script = |package: &&str| path.strip_prefix(package) == Some("/build.rs");
    !path.ends_with(".rs")
        || PACKAGES.iter().any(script)
        || path.starts_with("crates/sim-host/")
        || path.starts_with("crates/kestrike-tools/tests/")
        || path.starts_with("crates/kestrike-c/tests/")
}

/// Whether `manifest` names the lab cfg in the `check-cfg` list of the `unexpected_cfgs` row of its
/// `[lints.rust]` table.
fn declares(manifest: &str) -> bool {
    let mut inside = false;
    let declaration = format!("\"cfg({LAB})\"");
    manifest.lines().map(str::trim).any(|line| {
        if line.starts_with('[') {
            inside = line == "[lints.rust]";
        }
        let list = line.split_once("check-cfg").map(|(_, list)| list);
        inside
            && line.starts_with("unexpected_cfgs")
            && list.is_some_and(|list| list.contains(&declaration))
    })
}

/// The tables of a manifest that give a target a source by a `path` key.
const TARGETS: [&str; 5] = ["[lib]", "[[bin]]", "[[test]]", "[[example]]", "[[bench]]"];

/// The names of the tables of [`TARGETS`], under which a key ahead of a manifest's first header gives a
/// target its source: the dotted `lib.path` and an inline `test = [...]` among them.
const TARGET_TABLES: [&str; 5] = ["lib", "bin", "test", "example", "bench"];

/// The first line of the manifest `path` that stands outside a manifest's closed form (rows M1 to M4 of the
/// module's table), as a finding with its line, or `None`. No byte order mark stands at the file's start,
/// behind which Cargo reads the first line's key and the scan a longer word (M3). Each line is read by one
/// scan with a state for
/// strings and comments: a line that is no whole-line comment holds no backslash (M3) and no triple quote,
/// inside a string and a trailing comment as well (M2); brackets and braces
/// count outside strings and ahead of a `#`, each closed by its own kind, and no value leaves one or a string
/// open at its line's end (M2); a line is blank, a comment, a header that is the whole line outside a
/// trailing comment, or a key with its value (M1); and the package's `build` key and a target's `path` key
/// each stand as a bare key with a one-line string under their plain header, a `members` key stands nowhere
/// but as a bare key with double-quoted strings under `[workspace]`, and a target's `name` is no
/// single-quoted string, which a reader of lines drops (M4). Behind such a manifest
/// [`string_fields`] reads each build script and each target's source that Cargo takes from it, and the
/// closed-clients guard's reader of the workspace's members reads each member.
fn manifest_form(path: &str, manifest: &str) -> Option<String> {
    const NEITHER: &str = "a line that is neither a header nor a key with its value";
    if manifest.starts_with('\u{feff}') {
        return Some(format!("form M3: {path}:1: a byte order mark"));
    }
    let bare = |text: &str| text.replace([' ', '\t', '"', '\''], "");
    let (mut top, mut plain, mut table) = (true, true, String::new());
    for (at, line) in manifest.lines().map(str::trim).enumerate() {
        let refused = |row: &str, construct: &str| {
            let line = at + 1;
            Some(format!("form {row}: {path}:{line}: {construct}"))
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.contains('\\') {
            return refused("M3", "a backslash");
        }
        if line.contains("\"\"\"") || line.contains("'''") {
            return refused("M2", "a triple quote");
        }
        let (mut quote, mut closers) = (None, Vec::new());
        let (mut code, mut assigned, mut closed) = (line, None, None);
        for (place, c) in line.char_indices() {
            match (quote, c) {
                (Some(open), c) if c == open => quote = None,
                (Some(_), _) => {}
                (None, '#') => {
                    code = line[..place].trim_end();
                    break;
                }
                (None, '"' | '\'') => quote = Some(c),
                (None, '[') => closers.push(']'),
                (None, '{') => closers.push('}'),
                (None, ']' | '}') if closers.is_empty() => return refused("M1", NEITHER),
                (None, ']' | '}') if closers.last() == Some(&c) => {
                    closers.pop();
                    closed = closed.or(closers.is_empty().then_some(place));
                }
                (None, '=') if closers.is_empty() => assigned = assigned.or(Some(place)),
                _ => {}
            }
        }
        if quote.is_some() || !closers.is_empty() {
            return refused("M2", "a value open at its line's end");
        }
        if code.starts_with('[') {
            if closed != Some(code.len() - 1) {
                return refused("M1", NEITHER);
            }
            (top, plain, table) = (false, bare(code) == code, bare(code));
            continue;
        }
        let pair = assigned.map(|at| (code[..at].trim(), code[at + 1..].trim()));
        let Some((key, value)) = pair.filter(|(key, value)| !key.is_empty() && !value.is_empty())
        else {
            return refused("M1", NEITHER);
        };
        let named = bare(key);
        let first = named.split('.').next().unwrap_or("");
        let string = value.len() > 1
            && value.starts_with('"')
            && value[1..].find('"') == Some(value.len() - 2);
        let formed = |word: &str| plain && key == word && string;
        let builds = (table == "[package]" && named == "build") || (top && first == "package");
        if builds && !formed("build") {
            return refused(
                "M4",
                "a `build` key in another form than a bare key with a one-line string under `[package]`",
            );
        }
        let sourced = (TARGETS.contains(&table.as_str()) && named == "path")
            || (top && TARGET_TABLES.contains(&first));
        if sourced && !formed("path") {
            return refused(
                "M4",
                "a target's `path` key in another form than a bare key with a one-line string under its plain header",
            );
        }
        let listed = named == "members" || (top && first == "workspace");
        let whole = plain && table == "[workspace]" && key == "members" && !value.contains('\'');
        if listed && !whole {
            return refused(
                "M4",
                "a `members` key in another form than a bare key with double-quoted strings under `[workspace]`",
            );
        }
        if TARGETS.contains(&table.as_str()) && named == "name" && value.contains('\'') {
            return refused("M4", "a single-quoted string as a target's `name`");
        }
    }
    None
}

/// The findings of clause 3 over `files`: a Rust source outside [`LAB_SOURCES`] that holds the lab cfg's name, and
/// a listed source that does not hold it or that is neither a library file of `crates/kestrike` nor a source of
/// the owner binary; and a source that a manifest of [`PACKAGES`] gives a target by a `path` key outside the
/// files the rule reads. A file
/// [`sets_cfgs`] names is clause 4's.
fn naming_findings(files: &Reading) -> Vec<String> {
    let map = files.files;
    let reached = match members(map) {
        Ok(members) => binary_sources(map, &members).0,
        Err(finding) => return vec![format!("clause 3: {finding}")],
    };
    let mut found = Vec::new();
    for package in PACKAGES {
        let manifest = format!("{package}/Cargo.toml");
        let paths = |table: &&str| string_fields(&map[&manifest], table, "path");
        let paths: Vec<&str> = TARGETS.iter().flat_map(paths).collect();
        for path in paths {
            let path = format!("{package}/{}", path.trim_start_matches("./"));
            if !map.contains_key(&path) || !path.ends_with(".rs") {
                found.push(format!(
                    "clause 3: {manifest}: target source {path}, which the rule does not read"
                ));
            }
        }
    }
    for (path, _) in holding(files, LAB).filter(|(path, _)| !sets_cfgs(path)) {
        if !LAB_SOURCES.contains(&path.as_str()) {
            found.push(format!(
                "clause 3: {path} names {LAB}, and LAB_SOURCES does not list the file"
            ));
        }
    }
    for path in LAB_SOURCES {
        if !map.get(path).is_some_and(|text| text.contains(LAB)) {
            found.push(format!(
                "clause 3: LAB_SOURCES lists {path}, which does not name {LAB}"
            ));
        }
        let binary = reached.contains(path);
        let library = path.starts_with("crates/kestrike/src/") && !binary;
        if !library && !(path.starts_with(OWNER) && binary) {
            found.push(format!(
                "clause 3: LAB_SOURCES lists {path}, which is neither a library file of crates/kestrike nor a source of the owner binary"
            ));
        }
    }
    found
}

/// The first text of the build script `path` that stands outside a build script's closed form (rows S1 to S3
/// and S5 of the module's table), as a finding with its line, or `None`: a start of the file that the
/// compiler drops (S5, [`dropped_head`]); `macro_rules`, whose expansion can declare a
/// module or call an include macro under no word the text holds (S1); `include`, `include_str` or
/// `include_bytes` anywhere but behind the one dot of a method call and ahead of no `!`, so also where an
/// import gives the macro another name and behind the second dot of a range (S2); and `mod` (S3). Behind such
/// a script its one file is its whole source.
fn script_form(path: &str, script: &str) -> Option<String> {
    let tokens = tokens(script);
    let outside = |at: usize| {
        let called = at > 1 && tokens[at - 1] == "." && tokens[at - 2] != ".";
        let called = called && tokens.get(at + 1) != Some(&"!");
        let row = match tokens[at] {
            "macro_rules" => "S1",
            "include" | "include_str" | "include_bytes" if !called => "S2",
            "mod" => "S3",
            _ => return None,
        };
        let (word, line) = (tokens[at], line_of(script, tokens[at]));
        Some(format!("form {row}: {path}:{line}: the word `{word}`"))
    };
    dropped_head(path, "S5", script).or_else(|| (0..tokens.len()).find_map(outside))
}

/// The first text of the Cargo configuration file `path` that stands outside a configuration's closed form
/// (rows K1 to K3 of the module's table), as a finding with its line, or `None`: a byte order mark at the
/// file's start, behind which a key reads as another word (K2); and, on a line that is no whole-line comment,
/// a triple quote, whose string can hold a line that opens with `#` and is no comment (K3),
/// the letters `include`, which name another file to read as a key, as a quoted key and as a table (K1), and a
/// backslash, which can spell those letters (K2).
fn config_form(path: &str, text: &str) -> Option<String> {
    if text.starts_with('\u{feff}') {
        return Some(format!("form K2: {path}:1: a byte order mark"));
    }
    let outside = |(at, line): (usize, &str)| {
        let (included, escaped) = (line.find("include"), line.find('\\'));
        let (row, construct) = match (included, escaped) {
            _ if line.trim_start().starts_with('#') => return None,
            _ if line.contains("\"\"\"") || line.contains("'''") => ("K3", "a triple quote"),
            (None, None) => return None,
            (Some(included), Some(escaped)) if escaped < included => ("K2", "a backslash"),
            (Some(_), _) => ("K1", "the letters `include`"),
            (None, Some(_)) => ("K2", "a backslash"),
        };
        let line = at + 1;
        Some(format!("form {row}: {path}:{line}: {construct}"))
    };
    text.lines().enumerate().find_map(outside)
}

/// The line of `text`, counted from 1, on which `token` starts. `token` is a slice of `text`, as each word and
/// each punctuation token of [`tokens`] is; a literal's token is none.
fn line_of(text: &str, token: &str) -> usize {
    let at = token.as_ptr() as usize - text.as_ptr() as usize;
    1 + text[..at].matches('\n').count()
}

/// The findings of the closed forms over `files`: for each file whose kind the module's table gives a form,
/// the first text that stands outside it ([`source_form`], [`manifest_form`], [`script_form`],
/// [`config_form`]), and for each test [`TEXT_CASES`] lists each line that stands outside the list's rows
/// ([`line_findings`]). The kinds are the Rust sources that name a subject, the workspace's manifest and each
/// crate's, which the rule and the closed-clients guard's readers read by lines, the build scripts of
/// [`PACKAGES`], which a manifest inside its form names, the files of a `.cargo` directory and the listed
/// tests, which row T1 holds for the lab cfg's name, clause 4's, and for the marker's, clause 6's. The walk's
/// form is held where the files are read ([`texts`], [`directory`], [`entered`]).
fn form_findings(files: &Reading) -> Vec<String> {
    static FORMS: Kept<Option<String>> = Kept::new();
    static SCRIPTS: Kept<Option<String>> = Kept::new();
    let map = files.files;
    let sources = SUBJECTS.iter().flat_map(|subject| holding(files, subject));
    let sources: BTreeMap<_, _> = sources.collect();
    let form = |(path, source): (&&String, &&String)| {
        files.kept(&FORMS, "", path, source, || source_form(path, source))
    };
    let mut found: Vec<String> = sources.iter().filter_map(form).collect();
    let member = |path: &str| {
        let below = path.strip_prefix("crates/");
        let name = below.and_then(|below| below.strip_suffix("/Cargo.toml"));
        path == "Cargo.toml" || name.is_some_and(|name| !name.contains('/'))
    };
    let refused: BTreeMap<&str, String> = (map.iter())
        .filter(|(path, _)| member(path))
        .filter_map(|(path, text)| Some((path.as_str(), manifest_form(path, text)?)))
        .collect();
    for package in PACKAGES {
        if refused.contains_key(format!("{package}/Cargo.toml").as_str()) {
            continue;
        }
        let text = |script: &String| map.get(script).map(String::as_str).unwrap_or_default();
        let scripts = build_scripts(map, package);
        let form = |script: &String| {
            let text = text(script);
            files.kept(&SCRIPTS, "", script, text, || script_form(script, text))
        };
        found.extend(scripts.iter().filter_map(form));
    }
    found.extend(refused.into_values());
    let configured = map.iter().filter(|(path, _)| path.contains(".cargo/"));
    found.extend(configured.filter_map(|(path, text)| config_form(path, text)));
    found.extend(line_findings(&TEXT_CASES, map, 4, LAB));
    found.extend(line_findings(&TEXT_CASES, map, 6, MARKER));
    found
}

/// Whether [`TEXT_CASES`] lists the test at `path`.
fn text_case(path: &str) -> bool {
    TEXT_CASES.iter().any(|(listed, _)| *listed == path)
}

/// The findings of row T1 of the module's table over the tests `cases` lists, for the name `name`,
/// which clause `clause` holds: a line of a listed test that holds the name and has no row, and a row's line
/// that the test holds another count of times than the list has rows of it for the name, 0 among them. Each
/// finding opens with the row and the clause and names the file and the line's text. A line with no row is
/// named by the number of the first line that holds that text, and a row's line that stands more often than
/// the list has rows of it by the number of the first line beyond the rows' count; a row's line that stands
/// less often has no line of the test to name, and its finding names the two counts. A line is compared
/// whole, and a listed test that `files` lacks holds none. The rule gives [`TEXT_CASES`] as `cases`, and a
/// finding names the list by that name.
fn line_findings(
    cases: &[(&str, &[(&str, &str)])],
    files: &Files,
    clause: u8,
    name: &str,
) -> Vec<String> {
    let mut found = Vec::new();
    for &(path, rows) in cases {
        let text = files.get(path).map(String::as_str).unwrap_or_default();
        let held = text
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(name));
        let held: Vec<(usize, &str)> = held.map(|(at, line)| (at + 1, line)).collect();
        let listed = rows.iter().filter(|(of, _)| *of == name);
        let listed: Vec<&str> = listed.map(|(_, line)| *line).collect();
        let mut judged: Vec<&str> = Vec::new();
        for line in held
            .iter()
            .map(|(_, line)| *line)
            .chain(listed.iter().copied())
        {
            if judged.contains(&line) {
                continue;
            }
            judged.push(line);
            let stands = held.iter().filter(|(_, one)| *one == line);
            let stands: Vec<usize> = stands.map(|(number, _)| *number).collect();
            let lists = listed.iter().filter(|one| **one == line).count();
            if lists == 0 {
                found.push(format!(
                    "form T1, clause {clause}: {path}:{}: holds {name} in a line TEXT_CASES does not list: {line}",
                    stands[0]
                ));
            } else if stands.len() != lists {
                let beyond = stands.get(lists).map(|number| format!(":{number}"));
                found.push(format!(
                    "form T1, clause {clause}: {path}{}: holds {} times a line TEXT_CASES lists {lists} times for {name}: {line}",
                    beyond.unwrap_or_default(),
                    stands.len()
                ));
            }
        }
    }
    found
}

/// The findings of clause 4 over `files`: a file [`sets_cfgs`] names that holds the lab cfg's name, other than
/// the one `check-cfg` declaration of each manifest [`DECLARING`] lists, the one assignment of the lab
/// step's flags in the lane script ([`LANE`]) and the tests [`TEXT_CASES`] lists, whose lines row T1 of the
/// module's table holds; a build script of [`PACKAGES`], at
/// `build.rs` or where its manifest names it, that holds the lab cfg's name or emits a cfg under a name its
/// text does not spell ([`EMITS`], row S4 of the module's table); and a build
/// script that a manifest of [`PACKAGES`] names outside the files the rule reads. The manifests, the build
/// scripts, the Cargo configuration files and the listed tests stand inside their closed forms
/// ([`form_findings`]).
fn setting_findings(files: &Reading) -> Vec<String> {
    static COUNTS: Kept<usize> = Kept::new();
    let map = files.files;
    let mut found = Vec::new();
    for (path, text) in map.iter().filter(|(path, _)| sets_cfgs(path)) {
        let held = files.kept(&COUNTS, "", path, text, || text.matches(LAB).count());
        if DECLARING.contains(&path.as_str()) {
            if held != 1 || !declares(text) {
                found.push(format!(
                    "clause 4: {path} holds {LAB} outside its one check-cfg declaration"
                ));
            }
        } else if path == LANE {
            if held != 1 || !text.contains(LANE_FLAGS) {
                found.push(format!(
                    "clause 4: {path} holds {LAB} outside the flags of its lab step"
                ));
            }
        } else if held > 0 && !text_case(path) {
            found.push(format!(
                "clause 4: {path} holds {LAB}, and the file can set a cfg"
            ));
        }
    }
    for package in PACKAGES {
        let manifest = format!("{package}/Cargo.toml");
        for script in named_scripts(map, package) {
            match map.get(&script) {
                None => found.push(format!(
                    "clause 4: {manifest}: build script {script}, which the rule does not read"
                )),
                Some(text) if text.contains(LAB) && !sets_cfgs(&script) => found.push(format!(
                    "clause 4: {script} holds {LAB}, and the file can set a cfg"
                )),
                Some(_) => {}
            }
        }
        for script in build_scripts(map, package) {
            let text = map.get(&script).map(String::as_str).unwrap_or_default();
            for _ in 0..unspelled(text, EMITS, &['"', '=']) {
                found.push(format!(
                    "clause 4: {script} emits a cfg whose name its text does not spell"
                ));
            }
        }
    }
    found
}

/// The build scripts the manifest of `package` names, as the paths that key the rule's files, in the manifest's
/// order.
fn named_scripts(files: &Files, package: &str) -> Vec<String> {
    let manifest = &files[&format!("{package}/Cargo.toml")];
    let keyed = |script: &str| format!("{package}/{}", script.trim_start_matches("./"));
    string_fields(manifest, "[package]", "build")
        .into_iter()
        .map(keyed)
        .collect()
}

/// The build scripts of `package`, as the paths that key the rule's files, each once: `build.rs` at the
/// package's root and each script its manifest names.
fn build_scripts(files: &Files, package: &str) -> Vec<String> {
    let mut scripts = vec![format!("{package}/build.rs")];
    for script in named_scripts(files, package) {
        if !scripts.contains(&script) {
            scripts.push(script);
        }
    }
    scripts
}

/// The count of directives in the text `script` that open with `directive` and name what they set in a form the
/// text does not spell: behind the directive's `=` stands no identifier up to the first character of `ends`.
fn unspelled(script: &str, directive: &str, ends: &[char]) -> usize {
    let named = |(at, _): &(usize, &str)| {
        let name = script[at + directive.len()..].split(ends).next();
        name.is_some_and(is_identifier)
    };
    script
        .match_indices(directive)
        .filter(|found| !named(found))
        .count()
}

/// Whether the one text `item` of `file`, an item with its attributes, is code that stands at the file's top
/// level with no further attribute above it. The tokens of the text ahead of `item`, of `item` and of the text
/// behind it, joined, are the file's tokens only where those bytes are code: a comment or a string that holds
/// them gives the file none of the item's tokens. Ahead of the item no bracket of any kind stands open, and the
/// token ahead of it closes no attribute. So an item of the same tokens elsewhere in the file, which reads
/// another variable or states another message, stands in for no copy of the text that is no code.
fn stands_alone(file: &str, item: &str) -> bool {
    let Some((ahead, behind)) = file.split_once(item) else {
        return false;
    };
    let (ahead, behind) = (tokens(ahead), tokens(behind));
    let joined = [ahead.as_slice(), &tokens(item), &behind].concat();
    let count = |brackets: [&str; 3]| {
        ahead
            .iter()
            .filter(|token| brackets.contains(token))
            .count()
    };
    joined == tokens(file)
        && ahead.last() != Some(&"]")
        && count(["(", "[", "{"]) == count([")", "]", "}"])
}

/// The findings of clause 6 over `files`: a file that holds the marker's name ([`MARKER`]) and is neither the
/// lane script nor a source [`MARKER_SOURCES`] lists nor a test [`TEXT_CASES`] lists, whose lines row T1 of the
/// module's table holds, named as a file that can set a build's environment where
/// [`sets_cfgs`] names it and as a Rust source otherwise; a build
/// script of [`PACKAGES`] that sets a variable of
/// the compiler's environment under a name its text does not spell ([`SETS`]); a lane script ([`LANE`]) that
/// holds the name another count of times than once or elsewhere than in the assignment of its lab step's marker
/// ([`LANE_MARKER`]); a gate's file that holds the lab guard another count of times than once with the text
/// [`GUARD`] holds; and a guard whose one text does not stand alone in the file ([`stands_alone`]): under a
/// further attribute, inside another item, or as text of a comment or a string, whatever item of the same tokens
/// stands beside it.
fn marker_findings(files: &Reading) -> Vec<String> {
    static ALONE: Kept<bool> = Kept::new();
    let map = files.files;
    let mut found = Vec::new();
    for (path, _) in files.holding(MARKER) {
        let listed = MARKER_SOURCES.contains(&path.as_str()) || text_case(path);
        if path == LANE || listed {
            continue;
        }
        found.push(if sets_cfgs(path) {
            format!("clause 6: {path} holds {MARKER}, and the file can set a build's environment")
        } else {
            format!("clause 6: {path} names {MARKER}, and MARKER_SOURCES does not list the file")
        });
    }
    let text = |path: &str| map.get(path).map(String::as_str).unwrap_or_default();
    for script in PACKAGES
        .iter()
        .flat_map(|package| build_scripts(map, package))
    {
        for _ in 0..unspelled(text(&script), SETS, &['=']) {
            found.push(format!(
                "clause 6: {script} sets a variable of the compiler's environment whose name its text does not spell"
            ));
        }
    }
    if text(LANE).matches(MARKER).count() != 1 || !text(LANE).contains(LANE_MARKER) {
        found.push(format!(
            "clause 6: {LANE} holds {MARKER} outside the one assignment of its lab step's marker"
        ));
    }
    for (path, _) in files.holding(BUILDER) {
        if !BUILDER_SOURCES.contains(&path.as_str()) {
            found.push(format!(
                "clause 6: {path} holds {BUILDER}, and BUILDER_SOURCES does not list the file"
            ));
        }
    }
    let quoted = format!("\"{BUILDER}\"");
    let words = [quoted.as_str(), WORD].map(|held| text(BUILT).matches(held).count());
    if words != [1, 1] {
        found.push(format!(
            "clause 6: {BUILT} holds {BUILDER} {} times and its one item {} times, where the rule lists one of each",
            words[0], words[1]
        ));
    }
    let guards = text(GATE).matches(GUARD).count();
    if guards != 1 {
        found.push(format!(
            "clause 6: {GATE} holds the lab guard {guards} times with the text the rule lists, where the rule lists one"
        ));
    } else if !files.kept(&ALONE, "", GATE, text(GATE), || {
        stands_alone(text(GATE), GUARD)
    }) {
        found.push(format!(
            "clause 6: {GATE} holds the lab guard under a further attribute, inside another item or as text that is no code, where the rule lists one item at the file's top level under cfg({LAB}) alone"
        ));
    }
    found
}

/// The findings of clause 5 over `files`: a Rust source that names a subject inside an `unsafe` block, function
/// or implementation. Where no `unsafe` scope of a source names a subject, an `unsafe` can still make a value
/// whose type its block does not spell, so the clause also finds an `unsafe` keyword in a file that declares a
/// subject and in a binary source that names one, and elsewhere a function whose signature names a subject and
/// whose body holds `unsafe`.
fn unsafe_findings(files: &Reading) -> Vec<String> {
    static NAMED: Kept<bool> = Kept::new();
    static INSIDE: Kept<(Vec<&'static str>, bool)> = Kept::new();
    static SIGNATURES: Kept<Vec<String>> = Kept::new();
    let map = files.files;
    let mut found = Vec::new();
    let reached = members(map)
        .map(|members| binary_sources(map, &members).0)
        .unwrap_or_default();
    for (path, source) in holding(files, "unsafe") {
        let names = || SUBJECTS.iter().any(|subject| source.contains(subject));
        if !files.kept(&NAMED, "", path, source, names) {
            continue;
        }
        let scopes = || (unsafe_subjects(source), tokens(source).contains(&"unsafe"));
        let (inside, keyword) = files.kept(&INSIDE, "", path, source, scopes);
        for subject in &inside {
            found.push(format!(
                "clause 5: {path} names {subject} inside an unsafe block"
            ));
        }
        if !inside.is_empty() || !keyword {
            continue;
        }
        if DECLARING_FILES.contains(&path.as_str()) {
            found.push(format!(
                "clause 5: {path} holds `unsafe`, in a file that declares a subject"
            ));
        } else if reached.contains(path) {
            found.push(format!(
                "clause 5: {path} holds `unsafe`, in a binary source that names a subject"
            ));
        } else {
            let signatures = || unsafe_signatures(path, source, &tokens(source));
            found.extend(files.kept(&SIGNATURES, "", path, source, signatures));
        }
    }
    found
}

/// A finding for each function of `source`, the text of the file `path`, whose signature names a subject, by
/// its name or as `Self` inside an `impl` of it, and whose body holds an `unsafe` keyword: such a function can
/// return or take a value that its `unsafe` block made without spelling the type.
fn unsafe_signatures(path: &str, source: &str, tokens: &[&str]) -> Vec<String> {
    let impls = implementations(tokens);
    let mut found = Vec::new();
    for function in functions(source, tokens) {
        let Some(open) = body_of(tokens, function.start) else {
            continue;
        };
        let close = closing(tokens, open).min(tokens.len() - 1);
        if !tokens[open..=close].contains(&"unsafe") {
            continue;
        }
        let signature = &tokens[function.start..open];
        let own = signature
            .contains(&"Self")
            .then(|| implementer(&impls, function.start))
            .flatten();
        for subject in SUBJECTS {
            if signature.contains(&subject) || own == Some(subject) {
                found.push(format!(
                    "clause 5: {path}: {} names {subject} in its signature and holds `unsafe`",
                    function.qualified()
                ));
            }
        }
    }
    found
}

/// Whether the predicate of a `cfg` attribute, as tokens, holds only under the lab cfg: the cfg's name alone, or
/// an `all(...)` with the name among its operands.
fn lab_only(predicate: &[&str]) -> bool {
    match predicate {
        [name] => *name == LAB,
        ["all", "(", operands @ .., ")"] => {
            let mut level = 0usize;
            let ends = |token: &&str| {
                match *token {
                    "(" => level += 1,
                    ")" => level = level.saturating_sub(1),
                    _ => {}
                }
                *token == "," && level == 0
            };
            operands.split(ends).any(|operand| operand == [LAB])
        }
        _ => false,
    }
}

/// The tokens of `source` that a build without the lab cfg compiles: each item or statement under a `cfg`
/// attribute that holds only under the lab cfg ([`lab_only`]) is left out, as [`without`] leaves it out.
fn default_build(source: &str) -> Vec<&str> {
    without(source, |_, predicate| lab_only(predicate))
}

/// The tokens of `source` without each item, statement, field, variant, arm or parameter under a `cfg`
/// attribute whose predicate `strips` accepts: it is left out from its first attribute to its end
/// ([`stripped_end`]), with a `;` directly behind a braced group. A range that reader gives no end is kept
/// whole, its attributes included: the reading errs toward a finding. `strips` takes `source` ahead of the
/// predicate's tokens, which are slices of it, as the chaos guard's reader of a predicate does.
fn without(source: &str, strips: fn(&str, &[&str]) -> bool) -> Vec<&str> {
    let tokens = tokens(source);
    let mut kept = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let mut next = at;
        let mut stripped = false;
        while tokens.get(next..next + 2) == Some(&["#", "["][..]) {
            let close = closing(&tokens, next + 1);
            stripped |= matches!(
                tokens.get(next + 2..close),
                Some(["cfg", "(", predicate @ .., ")"]) if strips(source, predicate)
            );
            next = close + 1;
        }
        let end = stripped.then(|| stripped_end(source, &tokens, next));
        let Some(end) = end.flatten() else {
            kept.push(tokens[at]);
            at += 1;
            continue;
        };
        at = end;
        if tokens.get(at - 1) == Some(&"}") && tokens.get(at) == Some(&";") {
            at += 1;
        }
    }
    kept
}

/// The end, exclusive, of the range that a stripped attribute ahead of `tokens[from]` leaves out, as the chaos
/// guard reads one ([`item_end`]): the range ends inside the list or block that holds the attribute, so a
/// stripped field or arm takes no item behind its list with it. That reader ends an item at the first comma of
/// its `where` clause, which rustfmt writes behind a single bound as well; such an item ends here at the close
/// of its body, so a stripped function, `impl` or type with a `where` clause is left out whole. The clause is
/// read by its keyword alone: the tokens drop the `r#` of a raw identifier, so the source text directly ahead
/// of a `where` token says whether it is the keyword, and a field or a binding named `r#where` ends at its own
/// comma. Five ranges have no end and are kept: one that reader flags, which reaches its block's end past an
/// open `<`; one that meets its first braced group outside brackets while a `<` that reader counts as the
/// opener of a generic list stands open, since that reader ends the range behind the group whatever it
/// counted, and such a `<` can be a comparison ahead of a later field's or element's block, which every build
/// compiles; one whose tokens outside its own brackets hold a `>` that closes no `<` of the range and is no
/// part of `->` or `=>`, since that reader passes such a `>` behind a blank as a comparison, and it can
/// close the generic list that holds the attribute, behind which stands the type's field list; an item
/// whose `where` clause holds a comma and whose body does not follow inside the list or
/// block that holds the attribute, where the search for it meets a `;` or a closing bracket of that list or
/// block first; and one that passes a `|` outside its own brackets. Such a `|` can close a closure's
/// parameter list, and the range of a closure's last parameter would then hold the closure's body, which
/// every build compiles. A stripped statement or constant that holds a closure, an alternative of a pattern,
/// a bitwise or, a greater-than comparison or a right shift outside brackets is kept by the same reading.
fn stripped_end(source: &str, tokens: &[&str], from: usize) -> Option<usize> {
    let (end, false) = item_end(source, tokens, from) else {
        return None;
    };
    let mut level = 0usize;
    let outside = |token: &&&str| {
        match **token {
            "(" | "[" | "{" => level += 1,
            ")" | "]" | "}" => level = level.saturating_sub(1),
            _ => {}
        }
        level == 0
    };
    let outer: Vec<&str> = (tokens[from..end].iter().filter(outside))
        .copied()
        .collect();
    if outer.contains(&"|") {
        return None;
    }
    // The count of open generic lists as that reader keeps it, up to the range's first braced group outside
    // brackets: a `<` against a name or `::` opens one ahead of an arm's `=>`, and a `>` that is no part of
    // `->` closes one.
    let glued = |token: &str| {
        let at = token.as_ptr() as usize - source.as_ptr() as usize;
        let before = source[..at].chars().next_back();
        before.is_some_and(|before| before.is_alphanumeric() || matches!(before, '_' | ':'))
    };
    let (mut nested, mut angle, mut arm) = (0usize, 0usize, false);
    for at in from..end {
        match tokens[at] {
            "{" if nested == 0 && angle > 0 => return None,
            "{" if nested == 0 => break,
            "(" | "[" | "{" => nested += 1,
            ")" | "]" | "}" => nested = nested.saturating_sub(1),
            "<" if nested == 0 && !arm && glued(tokens[at]) => angle += 1,
            ">" if nested == 0 && tokens[at - 1] == "=" => (angle, arm) = (0, true),
            ">" if nested == 0 && tokens[at - 1] != "-" => angle = angle.saturating_sub(1),
            _ => {}
        }
    }
    let mut open = 0usize;
    let stray = outer.iter().enumerate().any(|(at, token)| match *token {
        "<" => {
            open += 1;
            false
        }
        ">" if at > 0 && matches!(outer[at - 1], "-" | "=") => false,
        ">" if open > 0 => {
            open -= 1;
            false
        }
        ">" => true,
        _ => false,
    });
    if stray {
        return None;
    }
    // A `where` token is a slice of `source`, where a raw identifier's `r#` stands directly ahead of it.
    let keyword = |token: &&str| {
        *token == "where" && {
            let at = token.as_ptr() as usize - source.as_ptr() as usize;
            !source[..at].ends_with("r#")
        }
    };
    if outer.iter().any(keyword) && tokens[end - 1] == "," {
        let open = body_of(tokens, end)?;
        // A closing bracket ahead of the body that closes no group opened behind `end` closes the list or
        // block that holds the attribute, and the body behind it is another item's.
        let mut depth = 0usize;
        let leaves = tokens[end..open].iter().any(|token| match *token {
            "(" | "[" | "{" => {
                depth += 1;
                false
            }
            ")" | "]" | "}" => {
                let unmatched = depth == 0;
                depth = depth.saturating_sub(1);
                unmatched
            }
            _ => false,
        });
        return (!leaves).then(|| closing(tokens, open) + 1);
    }
    Some(end)
}

/// Whether `tokens[at]` stands inside a macro's input: inside a group that opens directly behind a `!`. An
/// identifier there can reach the macro as a name, which the macro can call or declare, and an attribute
/// there is a token the macro applies or drops. The parenthesis of a negated expression reads the same, so
/// the reading errs toward a finding.
fn in_macro(tokens: &[&str], at: usize) -> bool {
    (1..at).any(|open| {
        matches!(tokens[open], "(" | "[" | "{")
            && tokens[open - 1] == "!"
            && closing(tokens, open) > at
    })
}

/// The findings of clause 7 over `files`: for each declaring file, the first lab item of [`LAB_ITEMS`] that a
/// build without the lab cfg compiles there, and a `macro_rules!`, whose expansion the rule does not read; in
/// a file with no such item, a declaration of [`LAB_DECLARED`]
/// that is absent, that stands inside a macro's input ([`in_macro`]), where the macro applies or drops the
/// attributes ahead of it, that stands under other `cfg` and `cfg_attr` attributes than the lab cfg alone, or
/// whose body holds one in the inner spelling, `#![cfg(..)]` or `#![cfg_attr(..)]`, or,
/// for an
/// `impl`, in the outer one as well; an item's name in another Rust source than its declaring file, the
/// door, this file and the owner binary's; a door that holds another item than a `pub use` or that re-exports
/// another set of names than the listed items without those of [`UNEXPORTED`], or one under another name; a door or a
/// fixture module that its file declares otherwise than once, out of line, under the one attribute the rule
/// lists, read by tokens, so a declaration inside a comment is none; a name of [`FIXTURE`] in what a build
/// with neither `test` nor the feature `measure` compiles of the fixture's file, the first such name, where
/// that build leaves out each range under a `cfg` that holds in no such build, as the chaos guard reads one
/// ([`excludes_non_test`]), `all(test, unix)` and `any(test, feature = "measure")` among them and
/// `any(test, kestrike_lab)` not; a module there,
/// or an `include!`, read as the word `include` directly ahead of `!` or of the `as` of an import that gives
/// the macro another name, or anywhere inside a macro's input ([`in_macro`]), where a macro can take the
/// name and call it, whose
/// source the clause would not read; an implementation of the clock trait there, by any path or bound, for
/// another type than the lab clock's provider; another set of functions there than [`PROVIDED`] lists, a
/// second public item, a fifth place that names the provider beside its declaration, its two implementations
/// and its construction in `lab_clock`, a `Self`, which constructs the provider inside its `impl` under no
/// name, or a second place that names `lab_clock`, as a constant that holds the function or a closure that
/// calls it does without a function of its own; and the assignment's signer in what a build with neither
/// `test` nor the lab cfg compiles of its file, or declared otherwise than `pub(crate) fn sign` anywhere in
/// it.
fn item_findings(files: &Reading) -> Vec<String> {
    static COMPILED: Kept<bool> = Kept::new();
    static NAMES: Kept<bool> = Kept::new();
    static DEFINES: Kept<bool> = Kept::new();
    static DECLARATIONS: Kept<Vec<String>> = Kept::new();
    static DOOR_ITEMS: Kept<bool> = Kept::new();
    static ONCE: Kept<bool> = Kept::new();
    static FIXTURES: Kept<Vec<String>> = Kept::new();
    static SIGNERS: Kept<Vec<String>> = Kept::new();
    let map = files.files;
    let mut found = Vec::new();
    let mut compiled = Vec::new();
    for (name, declaring) in LAB_ITEMS {
        let text = &map[declaring];
        let compiles = || default_build(text).contains(&name);
        if !compiled.contains(&declaring) && files.kept(&COMPILED, name, declaring, text, compiles)
        {
            compiled.push(declaring);
            found.push(format!(
                "clause 7: {declaring}: a build without {LAB} compiles {name}"
            ));
        }
        let admitted = [declaring, DOOR, RULE];
        for (path, text) in holding(files, name) {
            if !admitted.contains(&path.as_str())
                && !path.starts_with(OWNER)
                && files.kept(&NAMES, name, path, text, || tokens(text).contains(&name))
            {
                found.push(format!(
                    "clause 7: {path} names the lab item {name}, outside its file, the lab door and the owner binary"
                ));
            }
        }
    }
    let mut declaring: Vec<&str> = LAB_ITEMS.iter().map(|(_, file)| *file).collect();
    declaring.dedup();
    for path in declaring {
        let defines = |pair: &[&str]| pair == ["macro_rules", "!"];
        let defined = || tokens(&map[path]).windows(2).any(defines);
        if files.kept(&DEFINES, "", path, &map[path], defined) {
            found.push(format!(
                "clause 7: {path} holds `macro_rules!`, whose expansion the rule does not read"
            ));
        }
    }
    for (path, keyword, name) in LAB_DECLARED {
        if compiled.contains(&path) {
            continue;
        }
        let declaration = || {
            let mut found = Vec::new();
            let text = tokens(&map[path]);
            let declares = |at: &usize| match keyword {
                "impl" => {
                    let item =
                        *at == 0 || matches!(text[*at - 1], "}" | ";" | "]" | "{" | "unsafe");
                    text[*at] == "impl" && item && implemented(&text, *at).0 == name
                }
                _ => text[*at] == keyword && text.get(*at + 1) == Some(&name),
            };
            let places: Vec<usize> = (0..text.len()).filter(declares).collect();
            if places.is_empty() {
                found.push(format!("clause 7: {path} declares no {keyword} {name}"));
            }
            for at in places {
                if in_macro(&text, at) {
                    found.push(format!(
                    "clause 7: {path}: {keyword} {name} stands inside a macro's input, where no attribute is read as applied"
                ));
                    continue;
                }
                let cfgs = predicates(&attributes(&text, at));
                let body = body_of(&text, at + 1).map(|open| &text[open..closing(&text, open)]);
                let outer = |held: &[&str]| {
                    held[..2] == ["#", "["] && matches!(held[2], "cfg" | "cfg_attr")
                };
                let inner = |held: &[&str]| {
                    held[..3] == ["#", "!", "["] && matches!(held[3], "cfg" | "cfg_attr")
                };
                let inside = body.is_some_and(|body| body.windows(4).any(inner));
                if cfgs != [LAB] {
                    found.push(format!(
                    "clause 7: {path}: {keyword} {name} stands under {}, where the rule lists cfg({LAB}) alone",
                    stated(&cfgs)
                ));
                } else if keyword == "impl"
                    && (inside || body.is_some_and(|body| body.windows(3).any(outer)))
                {
                    found.push(format!(
                    "clause 7: {path}: impl {name} holds a cfg attribute, where its methods stand under the block's alone"
                ));
                } else if inside {
                    found.push(format!(
                    "clause 7: {path}: {keyword} {name} holds an inner cfg attribute, where the rule lists cfg({LAB}) alone"
                ));
                }
            }
            found
        };
        let row = format!("{keyword} {name}");
        found.extend(files.kept(&DECLARATIONS, &row, path, &map[path], declaration));
    }
    let door = || {
        let door = tokens(&map[DOOR]);
        let items: Vec<&[&str]> = door
            .split(|token| *token == ";")
            .filter(|item| !item.is_empty())
            .collect();
        let mut exported: Vec<&str> = items
            .iter()
            .filter_map(|item| item.last().copied())
            .collect();
        exported.sort_unstable();
        let mut listed: Vec<&str> = (LAB_ITEMS.iter().map(|(name, _)| *name))
            .filter(|name| !UNEXPORTED.contains(name))
            .collect();
        listed.sort_unstable();
        let reexports = |item: &&[&str]| item.starts_with(&["pub", "use"]) && !item.contains(&"as");
        exported != listed || !items.iter().all(reexports)
    };
    if files.kept(&DOOR_ITEMS, "", DOOR, &map[DOOR], door) {
        found.push(format!(
            "clause 7: {DOOR} holds another item than the re-exports the rule lists"
        ));
    }
    let once = |path: &str, declared: &str, name: &str| {
        let (text, declared) = (tokens(&map[path]), tokens(declared));
        let named: Vec<usize> = (0..text.len())
            .filter(|at| text[*at] == "mod" && text.get(at + 1) == Some(&name))
            .collect();
        let stands = (text.windows(declared.len()))
            .filter(|at| *at == declared)
            .count();
        matches!(named[..], [at] if stands == 1 && attributes(&text, at).len() == 1)
    };
    let once = |path: &str, declared: &str, name: &str| {
        let stands = || once(path, declared, name);
        files.kept(&ONCE, name, path, &map[path], stands)
    };
    if !once(HOST_MOD, DOOR_DECLARED, "lab") {
        found.push(format!(
            "clause 7: {HOST_MOD} declares the lab door otherwise than once, out of line, under cfg({LAB}) as its one attribute"
        ));
    }
    if !once(PORTABLE, FIXTURE_DECLARED, "scripted") {
        found.push(format!(
            "clause 7: {PORTABLE} declares the fixture clock's module otherwise than once, out of line, under cfg(any(test, feature = \"measure\", {LAB})) as its one attribute"
        ));
    }
    if !once(BIND_MOD, SHELL_DECLARED, "supervise") {
        found.push(format!(
            "clause 7: {BIND_MOD} declares the supervisor's shell otherwise than once, out of line, under cfg(any(test, {LAB})) as its one attribute"
        ));
    }
    let fixture = || {
        let mut found = Vec::new();
        let untested = without(&map[SCRIPTED], excludes_non_test);
        if let Some(name) = FIXTURE.iter().find(|name| untested.contains(*name)) {
            found.push(format!(
            "clause 7: {SCRIPTED}: a build with neither test nor the feature measure compiles the fixture's {name}"
        ));
        }
        let included = |at: usize| {
            untested[at] == "include"
                && (matches!(untested.get(at + 1), Some(&"!" | &"as")) || in_macro(&untested, at))
        };
        if untested.contains(&"mod") || (0..untested.len()).any(included) {
            found.push(format!(
            "clause 7: {SCRIPTED}: a build with neither test nor the feature measure compiles a module or an include of the fixture's file"
        ));
        }
        let provided = |window: &&[&str]| window[..2] == ["PhysicalClock", "for"];
        let providers: Vec<&str> = (untested.windows(3).filter(provided))
            .map(|window| window[2])
            .collect();
        if providers != [PROVIDER] {
            found.push(format!(
            "clause 7: {SCRIPTED}: a build with neither test nor the feature measure compiles another provider than the lab clock's"
        ));
        }
        let behind = |keyword: &str| {
            let named = untested.windows(2).filter(move |pair| pair[0] == keyword);
            named.map(|pair| pair[1]).collect::<Vec<&str>>()
        };
        let mut held = behind("fn");
        held.sort_unstable();
        let public = behind("pub").iter().filter(|next| **next != "(").count();
        let count = |name: &str| untested.iter().filter(|token| **token == name).count();
        let spelled = count(PROVIDER) != 4 || count("Self") != 0 || count("lab_clock") != 1;
        if held != PROVIDED || public != 1 || spelled {
            found.push(format!(
            "clause 7: {SCRIPTED}: a build with neither test nor the feature measure compiles another constructor of the lab clock than lab_clock"
        ));
        }
        found
    };
    found.extend(files.kept(&FIXTURES, "", SCRIPTED, &map[SCRIPTED], fixture));
    let signer = || {
        let mut found = Vec::new();
        let neither = |_: &str, predicate: &[&str]| {
            predicate == ["test"]
                || lab_only(predicate)
                || predicate == ["any", "(", "test", ",", LAB, ")"]
        };
        let unsigned = without(&map[ASSIGNMENT], neither);
        if unsigned.windows(2).any(|window| window == ["fn", "sign"]) {
            found.push(format!(
            "clause 7: {ASSIGNMENT}: a build with neither test nor {LAB} compiles the assignment's signer"
        ));
        }
        let signer = tokens(&map[ASSIGNMENT]);
        let crate_s_own = |at: usize| at >= 4 && signer[at - 4..at] == ["pub", "(", "crate", ")"];
        let mut signs = (0..signer.len()).filter(|at| signer[*at..].starts_with(&["fn", "sign"]));
        if !signs.all(crate_s_own) {
            found.push(format!(
            "clause 7: {ASSIGNMENT}: the assignment's signer is declared otherwise than pub(crate) fn sign"
        ));
        }
        found
    };
    found.extend(files.kept(&SIGNERS, "", ASSIGNMENT, &map[ASSIGNMENT], signer));
    found
}

fn selection_findings(files: &Reading) -> Vec<String> {
    static ALONE: Kept<bool> = Kept::new();
    static JOINS: Kept<usize> = Kept::new();
    let map = files.files;
    let text = |path: &str| map.get(path).map(String::as_str).unwrap_or_default();
    let mut found = Vec::new();
    let held = text(ACCEPTANCE).matches(SELECTED).count() == 1
        && files.kept(&ALONE, "", ACCEPTANCE, text(ACCEPTANCE), || {
            stands_alone(text(ACCEPTANCE), SELECTED)
        });
    if !held {
        found.push(format!(
            "clause 8: {ACCEPTANCE} holds the serving selection otherwise than once, at the file's top level, with the text the rule lists"
        ));
    }
    for (path, source) in files.holding(LAB) {
        let joins = || {
            let packed: String = source.split_whitespace().collect();
            JOINED.iter().map(|join| packed.matches(join).count()).sum()
        };
        let listed = if path == ACCEPTANCE { 3 } else { 0 };
        if path != RULE && files.kept(&JOINS, "", path, source, joins) > listed {
            found.push(format!(
                "clause 8: {path} joins the feature measure and {LAB} in a further predicate"
            ));
        }
    }
    for name in MEASURING {
        for (path, _) in files.holding(name) {
            if path.starts_with("crates/kestrike-aws/") {
                found.push(format!("clause 8: {path} names {name}"));
            }
        }
    }
    for (path, manifest) in map.iter().filter(|(path, _)| path.ends_with("Cargo.toml")) {
        if path != "crates/kestrike/Cargo.toml" && manifest.contains("\"measure\"") {
            found.push(format!("clause 8: {path} turns on the feature measure"));
        }
    }
    let measures = |line: &str| {
        let lab = LAB_COMMANDS.iter().any(|command| line.contains(command));
        lab && (line.contains("measure")
            || line.split_whitespace().any(|word| WIDER.contains(&word)))
    };
    if text(LANE).lines().any(measures) {
        found.push(format!(
            "clause 8: {LANE} can turn on the feature measure in a command of its lab step"
        ));
    }
    found
}

/// Each finding of the rule over `files`. Where a text stands outside its kind's closed form, the findings are
/// those of the forms alone, each opening with the row of the module's table that refuses the text
/// ([`form_findings`]): the readers behind the forms read no such text as the compiler or Cargo does.
/// Otherwise they are the readers' findings, each opening with the clause it fails.
fn findings(files: &Files) -> Vec<String> {
    let files = &Reading::of(files);
    let refused = form_findings(files);
    if !refused.is_empty() {
        return refused;
    }
    let mut found = site_findings(files);
    found.extend(declaration_findings(files));
    found.extend(naming_findings(files));
    found.extend(setting_findings(files));
    found.extend(marker_findings(files));
    found.extend(unsafe_findings(files));
    found.extend(item_findings(files));
    found.extend(selection_findings(files));
    found
}

/// At the head the rule finds nothing, over a tree that holds a test and a fuzz target of the kernel crate
/// beside the guard's manifests and `src/` trees. The planted case below fails where the tree lacks a build
/// script, a Cargo configuration file, the fuzz package's manifest, a workflow, a hook, the lane script, a unit
/// file, a test of the
/// owner binary's package, a test of the tools crate or a test of the C crate, since it plants in one of each;
/// the walk's case holds
/// the kinds of file the head has none of.
#[test]
fn no_default_build_compiles_a_gate_constructor_and_nothing_sets_the_lab_cfg() {
    let files = tree();
    assert_eq!(findings(files), [""; 0]);
    for held in [
        "crates/kestrike/tests/soak_cli.rs",
        "crates/kestrike/fuzz/fuzz_targets/frame.rs",
    ] {
        assert!(files.contains_key(held), "{held}");
    }
}

/// The walk beside the guard's sources reads one file of each kind it names and no other: a root, `crates`,
/// crate and fuzz-package Cargo configuration, a workflow, a hook, a unit file, a build script, a test, an
/// example, a benchmark, the fuzz package's manifest, a fuzz target, a test of the simulation host, a test of
/// the tools crate, a test of the C crate, a script and
/// a file below the scripts' directory, each with its
/// text. A walk without one
/// of its directories lacks that file here.
#[test]
fn the_walk_reads_each_kind_of_file_beside_the_guards_sources() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "gates-walk", 0o700);
    let kinds = [
        ".cargo/config.toml",
        ".github/workflows/lane.yml",
        ".githooks/pre-push",
        "crates/.cargo/config.toml",
        "crates/kestrike-aws/.cargo/config.toml",
        "crates/kestrike-aws/build.rs",
        "crates/kestrike-aws/owner.service",
        "crates/kestrike-c/tests/shipped/mod.rs",
        "crates/kestrike-tools/tests/lane/text.rs",
        "crates/kestrike/benches/timed.rs",
        "crates/kestrike/examples/shown.rs",
        "crates/kestrike/fuzz/.cargo/config.toml",
        "crates/kestrike/fuzz/Cargo.toml",
        "crates/kestrike/fuzz/fuzz_targets/frame.rs",
        "crates/kestrike/tests/cli.rs",
        "crates/sim-host/tests/host/main.rs",
        "scripts/fixtures/held.json",
        "scripts/lane.sh",
    ];
    let passed = [
        "crates/kestrike-aws/notes.txt",
        "crates/kestrike/fuzz/frame.dict",
        "crates/kestrike/tests/recorded.json",
    ];
    for name in kinds.iter().chain(&passed) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        placed(&path, name);
    }
    let mut files = Files::new();
    beside(&root, &mut files);
    let read: Files = kinds
        .iter()
        .map(|name| ((*name).to_owned(), (*name).to_owned()))
        .collect();
    assert_eq!(files, read);
    let made: Vec<&str> = kinds.iter().chain(&passed).copied().collect();
    cleared(&root, &made).unwrap();
}

/// Writes `text` into a file the call creates at `path`, and into none that stands there already.
///
/// # Panics
///
/// If an entry stands at `path`, or the file cannot be created or written.
fn placed(path: &Path, text: &str) {
    use std::io::Write;
    let mut created = fs::OpenOptions::new();
    let mut file = created.write(true).create_new(true).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

/// Removes the fixture a case made under `root`, a directory of the case's own: each file of `files`, named by
/// its path under `root`, then each directory that held one, the deepest first, and `root` last. The removal
/// names what the case made and descends into nothing, so an entry the case did not make stays in place and the
/// removal of the directory that holds it fails.
fn cleared(root: &Path, files: &[&str]) -> std::io::Result<()> {
    let mut held = std::collections::BTreeSet::new();
    for file in files {
        fs::remove_file(root.join(file))?;
        let above = Path::new(file).ancestors().skip(1);
        held.extend(above.filter(|dir| !dir.as_os_str().is_empty()));
    }
    for dir in held.into_iter().rev() {
        fs::remove_dir(root.join(dir))?;
    }
    fs::remove_dir(root)
}

/// A fixture's removal takes the files the case names and no other entry: with a file the case did not name
/// beside one it did, the removal takes the named file, fails at their directory and leaves the other file as it
/// was. A removal of the whole tree by its path would take that file too.
#[test]
fn a_fixture_s_removal_takes_the_files_its_case_names_and_leaves_another_entry() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "gates-cleared", 0o700);
    fs::create_dir(root.join("made")).unwrap();
    placed(&root.join("made/named.yml"), "named");
    placed(&root.join("made/other.yml"), "other");
    assert!(cleared(&root, &["made/named.yml"]).is_err());
    assert!(!root.join("made/named.yml").exists());
    let kept = fs::read_to_string(root.join("made/other.yml")).unwrap();
    assert_eq!(kept, "other");
    cleared(&root, &["made/other.yml"]).unwrap();
    assert!(!root.exists());
}

/// A function that takes a listed constructor's short name, cfg and parameters is not that constructor: with
/// the construction of `HostGate::lab` moved into a trait's function of that name, the trait's function's site
/// is no listed one and the constructor holds none. The function has no owning type, and it is marked as
/// nested, so one of a trait beside the module-level `verify` would not take that row either. A function
/// declared inside a function of a declaring file stands outside the file's closed form.
#[test]
fn a_function_under_a_listed_constructors_short_name_is_not_credited_with_its_site() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let nested = concat!(
        "    pub fn lab(_qualification: &LabQualification) -> Self {\n",
        "        <() as Opens>::lab(_qualification)\n",
        "    }\n",
        "}\n",
        "\n",
        "trait Opens {\n",
        "    #[cfg(kestrike_lab)]\n",
        "    fn lab(_qualification: &LabQualification) -> HostGate {\n",
        "        HostGate(())\n",
        "    }\n",
    );
    let moved = |text: &str| {
        let listed = concat!(
            "    pub fn lab(_qualification: &LabQualification) -> Self {\n",
            "        Self(\n",
            "            #[cfg(not(test))]\n",
            "            (),\n",
            "            #[cfg(test)]\n",
            "            Held::Serving,\n",
            "        )\n",
            "    }\n",
        );
        assert!(text.contains(listed), "{GATE}");
        text.replacen(listed, nested, 1)
    };
    let files = edited(tree().clone(), GATE, moved);
    assert_eq!(
        findings(&files),
        [
            "clause 1: crates/kestrike/src/host/gate.rs constructs HostGate in lab (nested), which is no listed constructor",
            "clause 1: crates/kestrike/src/host/gate.rs holds 0 constructions of HostGate in HostGate::lab, where the rule lists one",
        ]
    );
}

/// Each plant replaces one text of one file of the tree and fails the rule with one finding, its own clause's
/// or its own row's of the closed forms.
/// The rows differ in their file, the text they replace, its replacement and the finding alone. A row with no
/// text to replace puts its replacement at the file's start. Of the rows that put a second constructor into
/// the fixture's file, one each changes the set of functions, the count of public items, the count of the
/// provider's spellings, `Self` and the count of `lab_clock` and nothing else that condition reads, so each
/// of its operands has a row that it alone finds; the include of that file and a door without one of its
/// re-exports have a row each as well.
#[test]
fn each_planted_opening_fails_its_own_clause() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MAIN: &str = "crates/kestrike-aws/src/bin/kestrike-owner/main.rs";
    const END_TO_END: &str = "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";
    const AWS: &str = "crates/kestrike-aws/Cargo.toml";
    // A test of the tools crate, the cases of the lane's probe: a file whose cases start programs.
    const PROBE_CASES: &str = "crates/kestrike-tools/tests/lane_probe.rs";
    // The test of the tools crate that `TEXT_CASES` lists, which the rule reads by its listed lines.
    const LANE_CASES: &str = "crates/kestrike-tools/tests/rust_lane_text.rs";
    // A test of the C crate, the cases of the shipped library: a file whose cases start a build of that crate.
    const SHIPPED_CASES: &str = "crates/kestrike-c/tests/shipped/mod.rs";
    const ENTERS: &str = "fn main() -> ExitCode {";
    const HOST: &str = "impl HostGate {\n";
    const LAB_CONSTRUCTOR: &str = "    #[cfg(kestrike_lab)]\n    pub fn lab";
    const DIAGNOSED: &str = "    pub fn diagnosed() -> Self {\n        Self(())\n    }\n";
    const DECLARED: &str = "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, PartialEq, Eq)]\npub struct LabQualification {\n    instance: String,";
    const DECLARATION: &str =
        "unexpected_cfgs = { level = \"warn\", check-cfg = [\"cfg(kestrike_lab)\"] }";
    const DOOR_FINDING: &str = "clause 7: crates/kestrike/src/host/mod.rs declares the lab door otherwise than once, out of line, under cfg(kestrike_lab) as its one attribute";
    const FIXTURE_FINDING: &str = r#"clause 7: crates/kestrike/src/storage/portable/mod.rs declares the fixture clock's module otherwise than once, out of line, under cfg(any(test, feature = "measure", kestrike_lab)) as its one attribute"#;
    const PROVIDER_DECLARED: &str = "#[cfg(kestrike_lab)]\nstruct LabClock;";
    const SHELL_FINDING: &str = "clause 7: crates/kestrike/src/bind/mod.rs declares the supervisor's shell otherwise than once, out of line, under cfg(any(test, kestrike_lab)) as its one attribute";
    const PROVIDER_MADE: &str = "    Box::new(LabClock)\n}";
    const CONSTRUCTOR: &str = "#[cfg(kestrike_lab)]\npub fn lab_clock()";
    const MODULE_FINDING: &str = "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles a module or an include of the fixture's file";
    const CONSTRUCTOR_FINDING: &str = "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles another constructor of the lab clock than lab_clock";
    // A row that replaces text in the middle of a tree file takes the line of its finding from the place of
    // that text in the tree's file: the line on which `text` starts in the file `path`, and `down` lines on.
    const PUBLISHED: &str = "publish = false\n";
    let below = |path: &str, text: &str, down: usize| {
        let ahead = tree()[path].split(text).next().unwrap_or_default();
        1 + ahead.matches('\n').count() + down
    };
    let added = below(AWS, PUBLISHED, 1);
    let backslash = format!("form M3: {AWS}:{added}: a backslash");
    let open_value = format!("form M2: {AWS}:{added}: a value open at its line's end");
    let triple_quote = format!("form M2: {AWS}:{added}: a triple quote");
    let build_key = format!(
        "form M4: {AWS}:{added}: a `build` key in another form than a bare key with a one-line string under `[package]`"
    );
    // The rows of the listed test whose plant stands on the line below a row's line take that line's number.
    let trailed = format!(
        "form T1, clause 4: {LANE_CASES}:{}: holds kestrike_lab in a line TEXT_CASES does not list:     assert_eq!(script.matches(\"kestrike_lab\").count(), 1); // once",
        below(
            LANE_CASES,
            "    assert_eq!(script.matches(\"kestrike_lab\").count(), 1);\n",
            1
        )
    );
    let twice = format!(
        "form T1, clause 6: crates/kestrike-tools/tests/rust_lane_text.rs:{}: holds 2 times a line TEXT_CASES lists 1 times for KESTRIKE_LAB_SETTER:     assert_eq!(script.matches(\"KESTRIKE_LAB_SETTER\").count(), 1);",
        below(
            LANE_CASES,
            "    assert_eq!(script.matches(\"KESTRIKE_LAB_SETTER\").count(), 1);\n",
            1
        )
    );
    let plants: [(&str, &str, &str, &str); 174] = [
        (
            STORE,
            "#[cfg(kestrike_lab)]\npub type LabRangesStore<'l> = RangesStore<'l>;",
            "#[cfg(any(test, kestrike_lab))]\npub type LabRangesStore<'l> = RangesStore<'l>;",
            "clause 7: crates/kestrike/src/soak/store.rs: a build without kestrike_lab compiles LabRangesStore",
        ),
        (
            HELD,
            "#[cfg(kestrike_lab)]\npub type LabHeldDrive<'l> = HeldDrive<'l, Spdk>;",
            "#[cfg(any(test, kestrike_lab))]\npub type LabHeldDrive<'l> = HeldDrive<'l, Spdk>;",
            "clause 7: crates/kestrike/src/storage/device/spdk/held.rs: a build without kestrike_lab compiles LabHeldDrive",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub fn lab_withheld_attach<'l>(",
            "pub fn lab_withheld_attach<'l>(",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: a build without kestrike_lab compiles lab_withheld_attach",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub type LabPending<'l> = Pending<'l, Spdk>;",
            "#[cfg(any(test, kestrike_lab))]\npub type LabPending<'l> = Pending<'l, Spdk>;",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: a build without kestrike_lab compiles LabPending",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub type LabHanded<'a, 'l> = Handed<'a, 'l, Spdk>;",
            "pub type LabHanded<'a, 'l> = Handed<'a, 'l, Spdk>;",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: a build without kestrike_lab compiles LabHanded",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub type LabStopped<'l> = Stopped<'l, Spdk>;",
            "pub type LabStopped<'l> = Stopped<'l, Spdk>;",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: a build without kestrike_lab compiles LabStopped",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub fn lab_withheld_attach<'l>(",
            "#[cfg(debug_assertions)]\n#[cfg(kestrike_lab)]\npub fn lab_withheld_attach<'l>(",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: fn lab_withheld_attach stands under cfg(debug_assertions) and cfg(kestrike_lab), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            WITHHELD,
            "#[cfg(kestrike_lab)]\npub type LabStopped<'l> = Stopped<'l, Spdk>;",
            "#[cfg(all(kestrike_lab, debug_assertions))]\npub type LabStopped<'l> = Stopped<'l, Spdk>;",
            "clause 7: crates/kestrike/src/storage/device/spdk/withheld.rs: type LabStopped stands under cfg(all(kestrike_lab,debug_assertions)), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            PROVISION,
            "#[cfg(kestrike_lab)]\npub fn lab_provision(",
            "pub fn lab_provision(",
            "clause 7: crates/kestrike/src/host/provision.rs: a build without kestrike_lab compiles lab_provision",
        ),
        (
            PROVISION,
            "#[cfg(kestrike_lab)]\n#[derive(Debug)]\npub struct LabProvision(Provision);",
            "#[derive(Debug)]\npub struct LabProvision(Provision);",
            "clause 7: crates/kestrike/src/host/provision.rs: a build without kestrike_lab compiles LabProvision",
        ),
        (
            PROVISION,
            "#[cfg(kestrike_lab)]\nimpl LabProvision {",
            "#[cfg(any(test, kestrike_lab))]\nimpl LabProvision {",
            "clause 7: crates/kestrike/src/host/provision.rs: a build without kestrike_lab compiles LabProvision",
        ),
        (
            ASSIGNMENT,
            SIGNER,
            "#[cfg(any(test, kestrike_lab, fuzzing))]\nimpl Assignment {\n",
            "clause 7: crates/kestrike/src/failover/assignment.rs: a build with neither test nor kestrike_lab compiles the assignment's signer",
        ),
        (
            ASSIGNMENT,
            SIGNER,
            "#[cfg(any(test, kestrike_lab))]\nconst _: () = ();\nimpl Assignment {\n",
            "clause 7: crates/kestrike/src/failover/assignment.rs: a build with neither test nor kestrike_lab compiles the assignment's signer",
        ),
        (
            ASSIGNMENT,
            "pub(crate) fn sign(",
            "pub fn sign(",
            "clause 7: crates/kestrike/src/failover/assignment.rs: the assignment's signer is declared otherwise than pub(crate) fn sign",
        ),
        (
            STORE,
            "#[cfg(kestrike_lab)]\npub fn lab_client<'l>(",
            "pub fn lab_client<'l>(",
            "clause 7: crates/kestrike/src/soak/store.rs: a build without kestrike_lab compiles lab_client",
        ),
        (
            STORE,
            "#[cfg(kestrike_lab)]\npub fn lab_client<'l>(",
            "#[cfg(any(test, kestrike_lab))]\npub fn lab_client<'l>(",
            "clause 7: crates/kestrike/src/soak/store.rs: a build without kestrike_lab compiles lab_client",
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "clause 7: crates/kestrike/src/host/config.rs: a build without kestrike_lab compiles LabListing",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\npub struct LabStop {",
            "pub struct LabStop {",
            "clause 7: crates/kestrike/src/net/serving.rs: a build without kestrike_lab compiles LabStop",
        ),
        (
            SCRIPTED,
            "#[cfg(kestrike_lab)]\npub fn lab_clock()",
            "pub fn lab_clock()",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build without kestrike_lab compiles lab_clock",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "struct LabClock;",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build without kestrike_lab compiles LabClock",
        ),
        (
            SCRIPTED,
            "#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
            "pub(crate) struct ScriptedClock(",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles the fixture's ScriptedClock",
        ),
        (
            SCRIPTED,
            "#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
            "#[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) struct ScriptedClock(",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles the fixture's ScriptedClock",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nimpl super::clock::PhysicalClock for Queued {}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles another provider than the lab clock's",
        ),
        (
            PORTABLE,
            FIXTURE_DECLARED,
            "// #[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) mod scripted;",
            FIXTURE_FINDING,
        ),
        (
            DOOR,
            "pub use crate::net::serving::LabStop;",
            "pub use crate::net::serving::LabStop;\npub use super::config::Config;",
            "clause 7: crates/kestrike/src/host/lab.rs holds another item than the re-exports the rule lists",
        ),
        (
            DOOR,
            "pub use crate::net::serving::LabStop;",
            "use crate::net::serving::LabStop;",
            "clause 7: crates/kestrike/src/host/lab.rs holds another item than the re-exports the rule lists",
        ),
        (
            DOOR,
            "pub use crate::net::serving::LabStop;",
            "pub use crate::net::serving::Serving as LabStop;",
            "clause 7: crates/kestrike/src/host/lab.rs holds another item than the re-exports the rule lists",
        ),
        (
            PORTABLE,
            FIXTURE_DECLARED,
            "#[cfg(any(test, feature = \"measure\", kestrike_lab, fuzzing))]\npub(crate) mod scripted;",
            FIXTURE_FINDING,
        ),
        (
            PORTABLE,
            FIXTURE_DECLARED,
            "#[cfg(target_os = \"linux\")]\n#[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) mod scripted;",
            FIXTURE_FINDING,
        ),
        (
            PORTABLE,
            FIXTURE_DECLARED,
            "#[path = \"scripted.rs\"]\n#[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) mod scripted;",
            FIXTURE_FINDING,
        ),
        (
            PORTABLE,
            FIXTURE_DECLARED,
            "#[cfg(any(test, feature = \"measure\", kestrike_lab))]\npub(crate) mod scripted;\n#[cfg(not(any(test, feature = \"measure\", kestrike_lab)))]\nmod scripted {}",
            FIXTURE_FINDING,
        ),
        (HOST_MOD, DOOR_DECLARED, "pub mod lab;", DOOR_FINDING),
        (
            BIND_MOD,
            SHELL_DECLARED,
            "// #[cfg(any(test, kestrike_lab))]\npub mod supervise;",
            SHELL_FINDING,
        ),
        (
            BIND_MOD,
            SHELL_DECLARED,
            "#[cfg(any(test, kestrike_lab, fuzzing))]\npub mod supervise;",
            SHELL_FINDING,
        ),
        (
            BIND_MOD,
            SHELL_DECLARED,
            "#[cfg(any(test, kestrike_lab))]\npub mod supervise;\n#[cfg(not(any(test, kestrike_lab)))]\nmod supervise {}",
            SHELL_FINDING,
        ),
        (
            HOST_MOD,
            DOOR_DECLARED,
            "#[cfg(target_os = \"linux\")]\n#[cfg(kestrike_lab)]\npub mod lab;",
            DOOR_FINDING,
        ),
        (
            HOST_MOD,
            DOOR_DECLARED,
            "#[path = \"lab.rs\"]\n#[cfg(kestrike_lab)]\npub mod lab;",
            DOOR_FINDING,
        ),
        (
            HOST_MOD,
            DOOR_DECLARED,
            "#[cfg(kestrike_lab)]\npub mod lab;\n#[cfg(not(kestrike_lab))]\nmod lab {}",
            DOOR_FINDING,
        ),
        (
            HOST_MOD,
            "pub use gate::HostGate;",
            "pub use gate::HostGate;\npub use config::LabListing;",
            "clause 7: crates/kestrike/src/host/mod.rs names the lab item LabListing, outside its file, the lab door and the owner binary",
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "struct Above {\n    #[cfg(kestrike_lab)]\n    lab: u8,\n}\n\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "clause 7: crates/kestrike/src/host/config.rs: a build without kestrike_lab compiles LabListing",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "struct Above {\n    #[cfg(test)]\n    fixture: u8,\n}\n\n#[cfg(kestrike_lab)]\nimpl super::clock::PhysicalClock for Queued {}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: a build with neither test nor the feature measure compiles another provider than the lab clock's",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nmod second;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(any(test, kestrike_lab))]\nmod second;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\ninclude!(\"second.rs\");\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nuse core::include as second;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\ncall!(include, \"second.txt\");\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\ncall![0, include, \"second.txt\"];\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\ncall! {\n    \"second.txt\", include\n}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\npub fn second() -> Box<dyn PhysicalClock> {\n    Box::new(LabClock)\n}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\npub(crate) fn second() -> Box<dyn PhysicalClock> {\n    lab_clock()\n}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_MADE,
            "    let _spare = |#[cfg(test)] _: ()| {\n        mod second {}\n    };\n    Box::new(LabClock)\n}",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_MADE,
            "    let _spare = |#[cfg(test)] _: ()| Box::new(LabClock);\n    Box::new(LabClock)\n}",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            "    fn read(&mut self) -> Reading {\n        Reading {",
            "    fn read(&mut self) -> Reading {\n        let _spare = Self;\n        Reading {",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\npub(crate) const SECOND: &dyn Fn() -> Box<dyn PhysicalClock> = &lab_clock;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\npub(crate) const SECOND: &dyn Fn() -> Box<dyn PhysicalClock> = &(|| lab_clock());\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nfn second() {}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\npub struct Second;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nstatic SECOND: LabClock = LabClock;\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            CONSTRUCTOR_FINDING,
        ),
        (
            DOOR,
            "pub use crate::net::serving::LabStop;\n",
            "",
            "clause 7: crates/kestrike/src/host/lab.rs holds another item than the re-exports the rule lists",
        ),
        (
            SCRIPTED,
            CONSTRUCTOR,
            "#[cfg(debug_assertions)]\n#[cfg(kestrike_lab)]\npub fn lab_clock()",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: fn lab_clock stands under cfg(debug_assertions) and cfg(kestrike_lab), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            SCRIPTED,
            CONSTRUCTOR,
            "#[cfg(all(kestrike_lab, debug_assertions))]\npub fn lab_clock()",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: fn lab_clock stands under cfg(all(kestrike_lab,debug_assertions)), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            SCRIPTED,
            CONSTRUCTOR,
            "#[cfg_attr(kestrike_lab, cfg(debug_assertions))]\n#[cfg(kestrike_lab)]\npub fn lab_clock()",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: fn lab_clock stands under cfg(cfg_attr(kestrike_lab,cfg(debug_assertions))) and cfg(kestrike_lab), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            SCRIPTED,
            "#[cfg(kestrike_lab)]\nimpl PhysicalClock for LabClock {",
            "#[cfg(all(kestrike_lab, unix))]\nimpl PhysicalClock for LabClock {",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: impl LabClock stands under cfg(all(kestrike_lab,unix)), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\nimpl LabStop {",
            "#[cfg(kestrike_lab)]\n#[cfg(debug_assertions)]\nimpl LabStop {",
            "clause 7: crates/kestrike/src/net/serving.rs: impl LabStop stands under cfg(kestrike_lab) and cfg(debug_assertions), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            SERVING,
            "    pub fn install() -> std::io::Result<Self> {",
            "    #[cfg(debug_assertions)]\n    pub fn install() -> std::io::Result<Self> {",
            "clause 7: crates/kestrike/src/net/serving.rs: impl LabStop holds a cfg attribute, where its methods stand under the block's alone",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\nimpl LabStop {",
            "#[cfg(kestrike_lab)]\nimpl LabStop {\n    #![cfg(debug_assertions)]",
            "clause 7: crates/kestrike/src/net/serving.rs: impl LabStop holds a cfg attribute, where its methods stand under the block's alone",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\nimpl LabStop {",
            "#[cfg(kestrike_lab)]\nimpl LabStop {\n    #![cfg_attr(kestrike_lab, cfg(debug_assertions))]",
            "clause 7: crates/kestrike/src/net/serving.rs: impl LabStop holds a cfg attribute, where its methods stand under the block's alone",
        ),
        (
            SERVING,
            "    pub fn install() -> std::io::Result<Self> {",
            "    pub fn install() -> std::io::Result<Self> {\n        #![cfg(debug_assertions)]",
            "clause 7: crates/kestrike/src/net/serving.rs: impl LabStop holds a cfg attribute, where its methods stand under the block's alone",
        ),
        (
            SCRIPTED,
            "pub fn lab_clock() -> Box<dyn PhysicalClock> {",
            "pub fn lab_clock() -> Box<dyn PhysicalClock> {\n    #![cfg(debug_assertions)]",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: fn lab_clock holds an inner cfg attribute, where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            CONFIG,
            "    pub fn listing(&self, volume: VolumeId) -> LabListing {",
            "    pub fn listing(&self, volume: VolumeId) -> LabListing {\n        #![cfg(debug_assertions)]",
            "clause 7: crates/kestrike/src/host/config.rs: fn listing holds an inner cfg attribute, where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            STORE,
            "    owner_client(lock, nvme, call_us)\n",
            "    #![cfg_attr(kestrike_lab, cfg(debug_assertions))]\n    owner_client(lock, nvme, call_us)\n",
            "clause 7: crates/kestrike/src/soak/store.rs: fn lab_client holds an inner cfg attribute, where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            CONFIG,
            "    #[cfg(kestrike_lab)]\n    pub fn listing(",
            "    #[cfg(all(kestrike_lab, debug_assertions))]\n    pub fn listing(",
            "clause 7: crates/kestrike/src/host/config.rs: fn listing stands under cfg(all(kestrike_lab,debug_assertions)), where the rule lists cfg(kestrike_lab) alone",
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\nimpl ControlPlane for LabListing {",
            "#[cfg(kestrike_lab)]\nimpl ControlPlane for Listing {",
            "clause 7: crates/kestrike/src/host/config.rs declares no impl LabListing",
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "fn above() {\n    let _listing = |#[cfg(kestrike_lab)] _: ()| LabListing::clone;\n}\n\n#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "clause 7: crates/kestrike/src/host/config.rs: a build without kestrike_lab compiles LabListing",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "struct Above {\n    #[cfg(test)]\n    r#where: u8,\n}\n\nmod second {}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_MADE,
            "    let _spare = match 0u8 {\n        #[cfg(test)]\n        r#where => r#where,\n        _ => {\n            mod second {}\n            0\n        }\n    };\n    Box::new(LabClock)\n}",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "spare! {\n    #[cfg(test)]\n    impl<T> Spare for T where T: Send,\n}\n\nmod second {}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "struct Above {\n    #[cfg(kestrike_lab)]\n    r#where: u8,\n}\n\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "clause 7: crates/kestrike/src/host/config.rs: a build without kestrike_lab compiles LabListing",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\nimpl LabStop {",
            "macro_rules! forward {\n    (#[$attribute:meta] $item:item) => {\n        $item\n    };\n}\n\n#[cfg(kestrike_lab)]\nimpl LabStop {",
            "clause 7: crates/kestrike/src/net/serving.rs holds `macro_rules!`, whose expansion the rule does not read",
        ),
        (
            SERVING,
            "#[cfg(kestrike_lab)]\npub struct LabStop {\n    /// The guard's [`StopWord`], which reserves one table entry until drop.\n    word: StopWord,\n    /// Its drop tries to put back the action the install replaced.\n    _serving: Serving,\n}",
            "forward! {\n    #[cfg(kestrike_lab)]\n    pub struct LabStop {\n        word: StopWord,\n        _serving: Serving,\n    }\n}",
            "clause 7: crates/kestrike/src/net/serving.rs: struct LabStop stands inside a macro's input, where no attribute is read as applied",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[cfg(kestrike_lab)]\nmacro_rules! call {\n    ($name:ident, $file:literal) => {\n        $name!($file);\n    };\n}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs holds `macro_rules!`, whose expansion the rule does not read",
        ),
        (
            SCRIPTED,
            "#[cfg(kestrike_lab)]\npub fn lab_clock() -> Box<dyn PhysicalClock> {\n    Box::new(LabClock)\n}",
            "forward! {\n    #[cfg(kestrike_lab)]\n    pub fn lab_clock() -> Box<dyn PhysicalClock> {\n        Box::new(LabClock)\n    }\n}",
            "clause 7: crates/kestrike/src/storage/portable/scripted.rs: fn lab_clock stands inside a macro's input, where no attribute is read as applied",
        ),
        (
            SCRIPTED,
            PROVIDER_MADE,
            "    #[rustfmt::skip]\n    let _spare = Above {\n        #[cfg(test)]\n        a: x<y,\n        b: {\n            mod second {}\n            0\n        },\n    };\n    Box::new(LabClock)\n}",
            MODULE_FINDING,
        ),
        (
            CONFIG,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "#[rustfmt::skip]\nconst ABOVE: Above = Above {\n    #[cfg(kestrike_lab)]\n    a: x<y,\n    b: {\n        LabListing::clone;\n        0\n    },\n};\n\n#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub struct LabListing {",
            "clause 7: crates/kestrike/src/host/config.rs: a build without kestrike_lab compiles LabListing",
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[rustfmt::skip]\nstruct Probe<#[cfg(test)] const N: usize > {\n    bytes: [u8; { mod second {} 0 }],\n}\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            SCRIPTED,
            PROVIDER_DECLARED,
            "#[rustfmt::skip]\nstruct Probe<#[cfg(test)] const N: usize >([u8; { mod second {} 0 }]);\n\n#[cfg(kestrike_lab)]\nstruct LabClock;",
            MODULE_FINDING,
        ),
        (
            GATE,
            "    #[cfg(test)]\n    pub fn qualified",
            "    pub fn qualified",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::qualified stands under no cfg attribute, where the rule lists cfg(test)",
        ),
        (
            GATE,
            "    #[cfg(test)]\n    pub fn serving",
            "    pub fn serving",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::serving stands under no cfg attribute, where the rule lists cfg(test)",
        ),
        (
            RECONCILE,
            "    #[cfg(test)]\n    pub fn qualified",
            "    pub fn qualified",
            "clause 1: crates/kestrike/src/failover/reconcile.rs: StandbyGate::qualified stands under no cfg attribute, where the rule lists cfg(test)",
        ),
        (
            RECONCILE,
            "    #[cfg(test)]\n    pub fn diagnosed",
            "    pub fn diagnosed",
            "clause 1: crates/kestrike/src/failover/reconcile.rs: OperatorRelease::diagnosed stands under no cfg attribute, where the rule lists cfg(test)",
        ),
        (
            GATE,
            "    #[cfg(test)]\n    pub fn qualified",
            "    #[cfg(any(test, kestrike_lab))]\n    pub fn qualified",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::qualified stands under cfg(any(test,kestrike_lab)), where the rule lists cfg(test)",
        ),
        (
            GATE,
            "    #[cfg(test)]\n    pub fn serving",
            "    #[cfg(any(test, kestrike_lab))]\n    pub fn serving",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::serving stands under cfg(any(test,kestrike_lab)), where the rule lists cfg(test)",
        ),
        (
            RECONCILE,
            "    #[cfg(test)]\n    pub fn qualified",
            "    #[cfg(any(test, kestrike_lab))]\n    pub fn qualified",
            "clause 1: crates/kestrike/src/failover/reconcile.rs: StandbyGate::qualified stands under cfg(any(test,kestrike_lab)), where the rule lists cfg(test)",
        ),
        (
            RECONCILE,
            "    #[cfg(test)]\n    pub fn diagnosed",
            "    #[cfg(any(test, kestrike_lab))]\n    pub fn diagnosed",
            "clause 1: crates/kestrike/src/failover/reconcile.rs: OperatorRelease::diagnosed stands under cfg(any(test,kestrike_lab)), where the rule lists cfg(test)",
        ),
        (
            GATE,
            LAB_CONSTRUCTOR,
            "    #[cfg(any(test, kestrike_lab))]\n    pub fn lab",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::lab stands under cfg(any(test,kestrike_lab)), where the rule lists cfg(kestrike_lab)",
        ),
        (
            RECONCILE,
            LAB_CONSTRUCTOR,
            "    pub fn lab",
            "clause 1: crates/kestrike/src/failover/reconcile.rs: StandbyGate::lab stands under no cfg attribute, where the rule lists cfg(kestrike_lab)",
        ),
        (
            GATE,
            "pub fn lab(_qualification: &LabQualification) -> Self {",
            "pub fn lab() -> Self {",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::lab takes (), where the rule lists (_qualification : & LabQualification)",
        ),
        (
            GATE,
            "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);",
            "pub struct HostGate(#[cfg(not(test))] pub (), #[cfg(test)] Held);",
            "clause 1: crates/kestrike/src/host/gate.rs declares HostGate with another field list than the rule lists",
        ),
        (
            GATE,
            "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);",
            "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held, #[cfg(kestrike_lab)] pub ());",
            "clause 1: crates/kestrike/src/host/gate.rs declares HostGate with another field list than the rule lists",
        ),
        (
            GATE,
            "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);",
            "pub struct HostGate(#[cfg(not(test))] bool, #[cfg(test)] Held);",
            "clause 1: crates/kestrike/src/host/gate.rs declares HostGate with another field list than the rule lists",
        ),
        (
            GATE,
            "    pub fn lab(_qualification: &LabQualification) -> Self {\n        Self(\n",
            "    pub fn lab(_qualification: &LabQualification) -> Self {\n        let _ = Self(());\n        Self(\n",
            "clause 1: crates/kestrike/src/host/gate.rs holds 2 constructions of HostGate in HostGate::lab, where the rule lists one",
        ),
        (
            RECONCILE,
            "#[derive(Debug)]\npub struct StandbyGate(());",
            "#[derive(Debug, Default)]\npub struct StandbyGate(());",
            "clause 1: crates/kestrike/src/failover/reconcile.rs derives Default for StandbyGate",
        ),
        (
            RECONCILE,
            DIAGNOSED,
            "    pub fn diagnosed() -> Self {\n        Self(())\n    }\n\n    #[cfg(kestrike_lab)]\n    pub fn lab(_qualification: &LabQualification) -> Self {\n        Self(())\n    }\n",
            "clause 1: crates/kestrike/src/failover/reconcile.rs constructs OperatorRelease in OperatorRelease::lab, which is no listed constructor",
        ),
        (
            GATE,
            HOST,
            "impl HostGate {\n    pub fn admitted() -> Option<Self> {\n        Some(()).map(Self)\n    }\n",
            "clause 1: crates/kestrike/src/host/gate.rs constructs HostGate in HostGate::admitted, which is no listed constructor",
        ),
        (
            GATE,
            HOST,
            "impl HostGate {\n    pub const OPEN: Self = Self(());\n",
            "clause 1: crates/kestrike/src/host/gate.rs constructs HostGate outside a function",
        ),
        (
            GATE,
            "",
            "include!(\"open.rs\");\n",
            "form R6: crates/kestrike/src/host/gate.rs:1: the word `include`",
        ),
        (
            GATE,
            "",
            "macro_rules! open {\n    ($gate:ident) => {\n        $gate(())\n    };\n}\n",
            "form R6: crates/kestrike/src/host/gate.rs:1: the word `macro_rules`",
        ),
        (
            GATE,
            "    pub fn qualified() -> Self {\n        Self(Held::Fixture)\n",
            "    pub fn qualified() -> Self {\n        let _ = Self(Held::Fixture);\n        Self(Held::Fixture)\n",
            "clause 1: crates/kestrike/src/host/gate.rs holds 2 constructions of HostGate in HostGate::qualified, where the rule lists one",
        ),
        (
            GATE,
            "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);",
            "pub struct Gate(#[cfg(not(test))] (), #[cfg(test)] Held);",
            "clause 1: the sources hold 0 declarations of HostGate, where the rule reads one",
        ),
        (
            GATE,
            "#[cfg(test)]\n#[path = \"gate_tests.rs\"]\nmod tests;",
            "#[path = \"gate_tests.rs\"]\nmod tests;",
            "clause 1: crates/kestrike/src/host/gate.rs declares the module tests outside #[cfg(test)]",
        ),
        (
            RECONCILE,
            DIAGNOSED,
            "    pub fn diagnosed() -> Self {\n        Self(())\n    }\n\n    pub fn opened() -> Option<StandbyGate> {\n        Some(()).map(StandbyGate)\n    }\n",
            "clause 1: crates/kestrike/src/failover/reconcile.rs constructs StandbyGate in OperatorRelease::opened, which is no listed constructor",
        ),
        (
            GATE,
            "pub fn new(assignment: &AuthenticatedAssignment, _here: BuiltHere) -> Self {",
            "pub fn new(assignment: &Assignment, _here: BuiltHere) -> Self {",
            "clause 2: crates/kestrike/src/host/gate.rs: LabQualification::new takes (assignment : & Assignment , _here : BuiltHere), where the rule lists (assignment : & AuthenticatedAssignment , _here : BuiltHere)",
        ),
        (
            GATE,
            "pub fn new(assignment: &AuthenticatedAssignment, _here: BuiltHere) -> Self {",
            "pub fn new(assignment: &AuthenticatedAssignment) -> Self {",
            "clause 2: crates/kestrike/src/host/gate.rs: LabQualification::new takes (assignment : & AuthenticatedAssignment), where the rule lists (assignment : & AuthenticatedAssignment , _here : BuiltHere)",
        ),
        (
            GATE,
            "    /// The instance the verified assignment names.\n",
            "    pub fn named(instance: String, volume: String) -> Self {\n        Self { instance, volume }\n    }\n",
            "clause 2: crates/kestrike/src/host/gate.rs constructs LabQualification in LabQualification::named, which is no listed constructor",
        ),
        (
            GATE,
            DECLARED,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, PartialEq, Eq)]\npub struct LabQualification {\n    pub instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs declares LabQualification with a public field or with no field list",
        ),
        (
            GATE,
            DECLARED,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, Default, PartialEq, Eq)]\npub struct LabQualification {\n    instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs derives Default for LabQualification",
        ),
        (
            GATE,
            DECLARED,
            "#[derive(Debug, Clone, PartialEq, Eq)]\npub struct LabQualification {\n    instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs declares LabQualification under no cfg attribute, where the rule lists cfg(kestrike_lab)",
        ),
        (
            ASSIGNMENT,
            "impl AuthenticatedAssignment {\n",
            "impl AuthenticatedAssignment {\n    pub fn assumed(fields: Assignment) -> Self {\n        Self(fields)\n    }\n",
            "clause 2: crates/kestrike/src/failover/assignment.rs constructs AuthenticatedAssignment in AuthenticatedAssignment::assumed, which is no listed constructor",
        ),
        (
            "crates/kestrike-aws/src/lib.rs",
            "",
            "#[cfg(kestrike_lab)]\nmod lab;\n",
            "clause 3: crates/kestrike-aws/src/lib.rs names kestrike_lab, and LAB_SOURCES does not list the file",
        ),
        (
            "crates/kestrike-aws/tests/owner_cli.rs",
            "",
            "#[cfg(kestrike_lab)]\nuse kestrike::host::LabQualification;\n",
            "clause 3: crates/kestrike-aws/tests/owner_cli.rs names kestrike_lab, and LAB_SOURCES does not list the file",
        ),
        (
            "crates/kestrike/src/oracle/reach_guard_tests.rs",
            "    \"kestrike_lab\",\n",
            "    \"kestrike_lib\",\n",
            "clause 3: LAB_SOURCES lists crates/kestrike/src/oracle/reach_guard_tests.rs, which does not name kestrike_lab",
        ),
        (
            "crates/kestrike/Cargo.toml",
            "",
            "[[bin]]\nname = \"opened\"\npath = \"src/host/gate.rs\"\n\n",
            "clause 3: LAB_SOURCES lists crates/kestrike/src/host/gate.rs, which is neither a library file of crates/kestrike nor a source of the owner binary",
        ),
        (
            ".cargo/config.toml",
            "",
            "[build]\nrustflags = [\"--cfg\", \"kestrike_lab\"]\n",
            "clause 4: .cargo/config.toml holds kestrike_lab, and the file can set a cfg",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "fn lab() {\n    println!(\"cargo::rustc-cfg=kestrike_lab\");\n}\n",
            "clause 4: crates/kestrike/build.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            "crates/kestrike/fuzz/Cargo.toml",
            "",
            "[profile.release]\nrustflags = [\"--cfg\", \"kestrike_lab\"]\n",
            "clause 4: crates/kestrike/fuzz/Cargo.toml holds kestrike_lab, and the file can set a cfg",
        ),
        (
            ".github/workflows/agent-checks.yml",
            "",
            "env:\n  RUSTFLAGS: --cfg kestrike_lab\n",
            "clause 4: .github/workflows/agent-checks.yml holds kestrike_lab, and the file can set a cfg",
        ),
        (
            "crates/kestrike-reconciler/kestrike-reconciler.service",
            "",
            "[Service]\nEnvironment=RUSTFLAGS=--cfg=kestrike_lab\n",
            "clause 4: crates/kestrike-reconciler/kestrike-reconciler.service holds kestrike_lab, and the file can set a cfg",
        ),
        (
            "crates/sim-host/src/build.rs",
            "",
            "const FLAGS: &str = \"--cfg kestrike_lab\";\n",
            "clause 4: crates/sim-host/src/build.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            AWS,
            "",
            "[profile.dev]\nrustflags = [\"--cfg\", \"kestrike_lab\"]\n",
            "clause 4: crates/kestrike-aws/Cargo.toml holds kestrike_lab outside its one check-cfg declaration",
        ),
        (
            AWS,
            DECLARATION,
            "rustflags = [\"--cfg\", \"kestrike_lab\"]",
            "clause 4: crates/kestrike-aws/Cargo.toml holds kestrike_lab outside its one check-cfg declaration",
        ),
        (
            AWS,
            "publish = false\n",
            "publish = false\nbuild = \"lab.rs\"\n",
            "clause 4: crates/kestrike-aws/Cargo.toml: build script crates/kestrike-aws/lab.rs, which the rule does not read",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "mod flags;\n",
            "form S3: crates/kestrike/build.rs:1: the word `mod`",
        ),
        (
            AWS,
            "publish = false\n",
            "publish = false\nbuild = 'lab.rs'\n",
            &build_key,
        ),
        (
            RECONCILE,
            "#[cfg(test)]\n#[path = \"reconcile_supersession_tests.rs\"]\nmod supersession_tests;",
            "#[path = \"reconcile_supersession_tests.rs\"]\nmod supersession_tests;",
            "clause 1: crates/kestrike/src/failover/reconcile.rs declares the module supersession_tests outside #[cfg(test)]",
        ),
        (
            GATE,
            DECLARED,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, PartialEq, Eq)]\npub struct LabQualification;\n\n#[cfg(kestrike_lab)]\nstruct Fields {\n    instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs declares LabQualification with a public field or with no field list",
        ),
        (
            ASSIGNMENT,
            "",
            "mod assumed;\n",
            "clause 2: crates/kestrike/src/failover/assignment.rs declares the module assumed outside #[cfg(test)]",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "include!(\"flags.rs\");\n",
            "form S2: crates/kestrike/build.rs:1: the word `include`",
        ),
        (
            GATE,
            "pub fn lab(_qualification: &LabQualification)",
            "pub fn lab<LabQualification>(_qualification: &LabQualification)",
            "clause 1: crates/kestrike/src/host/gate.rs: HostGate::lab declares the generic parameters < LabQualification >, where the rule lists none",
        ),
        (
            GATE,
            "",
            "impl HostGate\nwhere\n    core::array::IntoIter<u8, { 1 }>: Sized,\n{\n    pub fn opened() -> Self {\n        Self(())\n    }\n}\n\n",
            "form R1: crates/kestrike/src/host/gate.rs:3: a `{` inside a group of an item's header",
        ),
        (
            GATE,
            HOST,
            "fn handed() -> fn(()) -> HostGate {\n    return HostGate;\n}\n\nimpl HostGate {\n",
            "clause 1: crates/kestrike/src/host/gate.rs constructs HostGate in handed, which is no listed constructor",
        ),
        (
            MAIN,
            ENTERS,
            "fn main() -> ExitCode {\n    let _gate = unsafe { std::mem::zeroed::<kestrike::host::HostGate>() };",
            "clause 5: crates/kestrike-aws/src/bin/kestrike-owner/main.rs names HostGate inside an unsafe block",
        ),
        (
            "crates/kestrike/src/host/mod.rs",
            "pub use gate::HostGate;",
            "pub use gate::HostGate;\npub type Opened = gate::HostGate;",
            "clause 1: crates/kestrike/src/host/mod.rs constructs HostGate outside a function",
        ),
        (
            "crates/kestrike/src/host/mod.rs",
            "pub use gate::HostGate;",
            "pub use gate::HostGate;\npub(crate) use gate::HostGate as Opened;",
            "clause 1: crates/kestrike/src/host/mod.rs constructs HostGate outside a function",
        ),
        (
            AWS,
            "",
            "[[test]]\nname = \"lab\"\npath = \"lab/main.rs\"\n\n",
            "clause 3: crates/kestrike-aws/Cargo.toml: target source crates/kestrike-aws/lab/main.rs, which the rule does not read",
        ),
        (
            AWS,
            "",
            "[[test]]\nname = \"lab\"\npath = 'lab/main.rs'\n\n",
            "form M4: crates/kestrike-aws/Cargo.toml:3: a target's `path` key in another form than a bare key with a one-line string under its plain header",
        ),
        (
            AWS,
            "",
            "test = [{ name = \"lab\", path = \"lab/main.rs\" }]\n",
            "form M4: crates/kestrike-aws/Cargo.toml:1: a target's `path` key in another form than a bare key with a one-line string under its plain header",
        ),
        (
            "crates/kestrike/Cargo.toml",
            "publish = false\n",
            "publish = false\nbuild = \"src/oracle/reach_guard_tests.rs\"\n",
            "clause 4: crates/kestrike/src/oracle/reach_guard_tests.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            GATE,
            "",
            "impl HostGate {\n    pub fn opened() -> Self {\n        super::Opened { 0: () }\n    }\n}\n\n",
            "form R7: crates/kestrike/src/host/gate.rs:3: the tokens `0 :` in a brace form",
        ),
        (
            GATE,
            "",
            "impl HostGate {\n    pub fn opened() -> Self {\n        super::Opened {\n            #[allow(unused)]\n            0: (),\n        }\n    }\n}\n\n",
            "form R7: crates/kestrike/src/host/gate.rs:5: the tokens `0 :` in a brace form",
        ),
        (
            "crates/sim-host/tests/host/main.rs",
            "",
            "const FLAGS: &str = \"--cfg kestrike_lab\";\n",
            "clause 4: crates/sim-host/tests/host/main.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            PROBE_CASES,
            "",
            "fn lab_build() -> std::process::Command {\n    let mut build = std::process::Command::new(\"cargo\");\n    build.env(\"RUSTFLAGS\", \"--cfg kestrike_lab\");\n    build\n}\n",
            "clause 4: crates/kestrike-tools/tests/lane_probe.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            SHIPPED_CASES,
            "",
            "fn lab_build() -> std::process::Command {\n    let mut build = std::process::Command::new(\"cargo\");\n    build.env(\"RUSTFLAGS\", \"--cfg kestrike_lab\");\n    build\n}\n",
            "clause 4: crates/kestrike-c/tests/shipped/mod.rs holds kestrike_lab, and the file can set a cfg",
        ),
        (
            LANE_CASES,
            "",
            "fn lab_build() -> std::process::Command {\n    let mut build = std::process::Command::new(\"cargo\");\n    build.env(\"RUSTFLAGS\", \"--cfg kestrike_lab\");\n    build\n}\n",
            "form T1, clause 4: crates/kestrike-tools/tests/rust_lane_text.rs:3: holds kestrike_lab in a line TEXT_CASES does not list:     build.env(\"RUSTFLAGS\", \"--cfg kestrike_lab\");",
        ),
        (
            LANE_CASES,
            "    assert_eq!(script.matches(\"kestrike_lab\").count(), 1);\n",
            "",
            "form T1, clause 4: crates/kestrike-tools/tests/rust_lane_text.rs: holds 0 times a line TEXT_CASES lists 1 times for kestrike_lab:     assert_eq!(script.matches(\"kestrike_lab\").count(), 1);",
        ),
        (
            LANE_CASES,
            "    assert_eq!(script.matches(\"kestrike_lab\").count(), 1);\n",
            "    assert_eq!(script.matches(\"kestrike_lab\").count(), 1);\n    assert_eq!(script.matches(\"kestrike_lab\").count(), 1); // once\n",
            &trailed,
        ),
        (
            GATE,
            "",
            "impl super::Opened {\n    pub fn opened() -> Self {\n        Self { 0: () }\n    }\n}\n\n",
            "form R7: crates/kestrike/src/host/gate.rs:3: the tokens `0 :` in a brace form",
        ),
        (
            GATE,
            DECLARED,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, PartialEq, Eq)]\npub enum LabQualification {\n    Named { instance: String, volume: String },\n}\n\n#[cfg(kestrike_lab)]\nstruct Fields {\n    instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs declares LabQualification with a public field or with no field list",
        ),
        (
            ".cargo/config.toml",
            "",
            "include = [\"lab.toml\"]\n",
            "form K1: .cargo/config.toml:1: the letters `include`",
        ),
        (
            GATE,
            DECLARED,
            "#[cfg(kestrike_lab)]\n#[derive(Debug, Clone, PartialEq, Eq)]\npub struct LabQualification {}\n\n#[cfg(kestrike_lab)]\nstruct Fields {\n    instance: String,",
            "clause 2: crates/kestrike/src/host/gate.rs declares LabQualification with a public field or with no field list",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "const FLAGS: &str = include_str!(\"flags.txt\");\n",
            "form S2: crates/kestrike/build.rs:1: the word `include_str`",
        ),
        (
            AWS,
            "publish = false\n",
            "publish = false\n\"b\\u0075ild\" = \"lab.rs\"\n",
            &backslash,
        ),
        (
            AWS,
            "publish = false\n",
            "publish = false\ndescription = \"\"\"\n[lab]\n\"\"\"\nbuild = \"lab.rs\"\n",
            &triple_quote,
        ),
        (
            AWS,
            "publish = false\n",
            "publish = false\nmetadata.note = [\n  [0],\n]\nbuild = \"lab.rs\"\n",
            &open_value,
        ),
        (
            "scripts/tool.sh",
            "",
            "export RUSTFLAGS=\"--cfg kestrike_lab\"\n",
            "clause 4: scripts/tool.sh holds kestrike_lab, and the file can set a cfg",
        ),
        (
            ".githooks/pre-push",
            "",
            "export RUSTFLAGS=\"--cfg kestrike_lab\"\n",
            "clause 4: .githooks/pre-push holds kestrike_lab, and the file can set a cfg",
        ),
        (
            LANE,
            "  step check deadline",
            "  export RUSTFLAGS=\"--cfg kestrike_lab\"\n  step check deadline",
            "clause 4: scripts/rust-lane.sh holds kestrike_lab outside the flags of its lab step",
        ),
        (
            LANE,
            "\n  lab_flags=\"--cfg kestrike_lab ",
            "\n  export RUSTFLAGS=\"--cfg kestrike_lab ",
            "clause 4: scripts/rust-lane.sh holds kestrike_lab outside the flags of its lab step",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "fn lab() {\n    println!(\"cargo::rustc-cfg={}\", std::env::var(\"KESTRIKE_CFG\").unwrap_or_default());\n}\n",
            "clause 4: crates/kestrike/build.rs emits a cfg whose name its text does not spell",
        ),
        (
            GATE,
            HOST,
            "impl HostGate {\n    pub fn opened() -> Self {\n        unsafe { core::mem::zeroed() }\n    }\n",
            "clause 5: crates/kestrike/src/host/gate.rs holds `unsafe`, in a file that declares a subject",
        ),
        (
            MAIN,
            ENTERS,
            "fn main() -> ExitCode {\n    let _gate: kestrike::host::HostGate = unsafe { std::mem::zeroed() };",
            "clause 5: crates/kestrike-aws/src/bin/kestrike-owner/main.rs holds `unsafe`, in a binary source that names a subject",
        ),
        // The end-to-end program's root is a binary source by one bin table of the cache crate's
        // manifest alone, which names it under `benches`: a rule that knew a binary source by
        // its place under `src` would pass this row.
        (
            END_TO_END,
            "fn main() -> std::process::ExitCode {",
            "fn main() -> std::process::ExitCode {\n    let _gate: kestrike::host::HostGate = unsafe { std::mem::zeroed() };",
            "clause 5: crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs holds `unsafe`, in a binary source that names a subject",
        ),
        (
            "crates/kestrike/src/host/mod.rs",
            "pub use gate::HostGate;",
            "pub use gate::HostGate;\npub fn opened() -> HostGate {\n    unsafe { core::mem::zeroed() }\n}",
            "clause 5: crates/kestrike/src/host/mod.rs: opened names HostGate in its signature and holds `unsafe`",
        ),
        (
            GATE,
            "    /// The instance the verified assignment names.\n",
            "    pub fn renamed(mut self, instance: String) -> Self {\n        self.instance = instance;\n        self\n    }\n",
            "clause 2: crates/kestrike/src/host/gate.rs: LabQualification::renamed is a method of LabQualification the rule does not list, or one that takes `mut`",
        ),
        (
            ASSIGNMENT,
            "    pub fn fields(&self) -> &Assignment {\n        &self.0\n",
            "    pub fn fields(&mut self) -> &mut Assignment {\n        &mut self.0\n",
            "clause 2: crates/kestrike/src/failover/assignment.rs: AuthenticatedAssignment::fields is a method of AuthenticatedAssignment the rule does not list, or one that takes `mut`",
        ),
    ];
    // The rows of clause 6, the lab guard's: a Cargo configuration file that sets the marker for every build, a
    // source that names it, a test of the tools crate with a line that sets it in a command that is built, the
    // listed test with such a line, which has no row, and with a row's line a second time, which row T1 of the
    // closed forms refuses for the clause, a build script that
    // sets a variable under a name it does not spell, a second setting
    // in the lane script and the step's one setting moved out of its assignment, the gate's file with the guard
    // removed, and the guard's own text under a second attribute, inside a comment, inside a module and inside a
    // comment beside an item of the guard's tokens that reads another variable.
    const UNDER: &str = "clause 6: crates/kestrike/src/host/gate.rs holds the lab guard under a further attribute, inside another item or as text that is no code, where the rule lists one item at the file's top level under cfg(kestrike_lab) alone";
    let commented = format!("/*\n{GUARD}*/\n");
    let nested = format!("#[cfg(test)]\nmod guarded {{\n{GUARD}}}\n");
    let decoyed = format!("{commented}{}", GUARD.replace(MARKER, "CARGO_PKG_NAME"));
    let marked: [(&str, &str, &str, &str); 15] = [
        (
            LANE,
            "  step check deadline",
            "  export KESTRIKE_LAB_INSTANCE=i-any\n  step check deadline",
            "clause 6: scripts/rust-lane.sh holds KESTRIKE_LAB_INSTANCE, and BUILDER_SOURCES does not list the file",
        ),
        (
            BUILT,
            WORD,
            "#[cfg(kestrike_lab)]\nstatic BUILT_ON: std::sync::LazyLock<Option<String>> =\n    std::sync::LazyLock::new(|| std::env::var(\"KESTRIKE_LAB_INSTANCE\").ok());\n",
            "clause 6: crates/kestrike/src/host/built_here.rs holds KESTRIKE_LAB_INSTANCE 1 times and its one item 0 times, where the rule lists one of each",
        ),
        (
            ".cargo/config.toml",
            "",
            "[env]\nKESTRIKE_LAB_SETTER = \"every-build\"\n",
            "clause 6: .cargo/config.toml holds KESTRIKE_LAB_SETTER, and the file can set a build's environment",
        ),
        (
            MAIN,
            ENTERS,
            "fn main() -> ExitCode {\n    let _setter = option_env!(\"KESTRIKE_LAB_SETTER\");",
            "clause 6: crates/kestrike-aws/src/bin/kestrike-owner/main.rs names KESTRIKE_LAB_SETTER, and MARKER_SOURCES does not list the file",
        ),
        (
            PROBE_CASES,
            "",
            "fn lab_build() -> std::process::Command {\n    let mut build = std::process::Command::new(\"cargo\");\n    build.env(\"KESTRIKE_LAB_SETTER\", \"a-test\");\n    build\n}\n",
            "clause 6: crates/kestrike-tools/tests/lane_probe.rs holds KESTRIKE_LAB_SETTER, and the file can set a build's environment",
        ),
        (
            LANE_CASES,
            "",
            "fn lab_build() -> std::process::Command {\n    let mut build = std::process::Command::new(\"cargo\");\n    build.env(\"KESTRIKE_LAB_SETTER\", \"a-test\");\n    build\n}\n",
            "form T1, clause 6: crates/kestrike-tools/tests/rust_lane_text.rs:3: holds KESTRIKE_LAB_SETTER in a line TEXT_CASES does not list:     build.env(\"KESTRIKE_LAB_SETTER\", \"a-test\");",
        ),
        (
            LANE_CASES,
            "    assert_eq!(script.matches(\"KESTRIKE_LAB_SETTER\").count(), 1);\n",
            "    assert_eq!(script.matches(\"KESTRIKE_LAB_SETTER\").count(), 1);\n    assert_eq!(script.matches(\"KESTRIKE_LAB_SETTER\").count(), 1);\n",
            &twice,
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "fn marker() {\n    println!(\"cargo::rustc-env={}=build-script\", std::env::var(\"KESTRIKE_MARKER\").unwrap_or_default());\n}\n",
            "clause 6: crates/kestrike/build.rs sets a variable of the compiler's environment whose name its text does not spell",
        ),
        (
            LANE,
            "  step check deadline",
            "  export KESTRIKE_LAB_SETTER=workspace-lane\n  step check deadline",
            "clause 6: scripts/rust-lane.sh holds KESTRIKE_LAB_SETTER outside the one assignment of its lab step's marker",
        ),
        (
            LANE,
            LANE_MARKER,
            "\n  export KESTRIKE_LAB_SETTER=workspace-lane\n",
            "clause 6: scripts/rust-lane.sh holds KESTRIKE_LAB_SETTER outside the one assignment of its lab step's marker",
        ),
        (
            GATE,
            GUARD,
            "",
            "clause 6: crates/kestrike/src/host/gate.rs holds the lab guard 0 times with the text the rule lists, where the rule lists one",
        ),
        (
            GATE,
            "#[cfg(kestrike_lab)]\nconst _: () = ::core::assert!(",
            "#[cfg(not(test))]\n#[cfg(kestrike_lab)]\nconst _: () = ::core::assert!(",
            UNDER,
        ),
        (GATE, GUARD, &commented, UNDER),
        (GATE, GUARD, &nested, UNDER),
        (GATE, GUARD, &decoyed, UNDER),
    ];
    const SELECTION: &str = "clause 8: crates/kestrike/src/storage/device/acceptance.rs holds the serving selection otherwise than once, at the file's top level, with the text the rule lists";
    const SWITCHES: &str = "#[cfg(any(test, all(feature = \"measure\", kestrike_lab)))]\npub(super) fn serving_selected(";
    let selected: [(&str, &str, &str, &str); 11] = [
        (
            ACCEPTANCE,
            SWITCHES,
            "#[cfg(any(test, feature = \"measure\"))]\npub(super) fn serving_selected(",
            SELECTION,
        ),
        (
            ACCEPTANCE,
            SWITCHES,
            "#[cfg(any(test, kestrike_lab))]\npub(super) fn serving_selected(",
            SELECTION,
        ),
        (
            ACCEPTANCE,
            "pub(super) fn serving_selected(kind: DeviceKind) -> bool {\n    assumed(kind)\n",
            "pub(super) fn serving_selected(_: DeviceKind) -> bool {\n    true\n",
            SELECTION,
        ),
        (
            SPDK_MOD,
            "#[cfg(any(test, kestrike_lab))]\nmod marked_start;",
            "#[cfg(any(test, all(kestrike_lab, feature = \"measure\")))]\nmod marked_start;",
            "clause 8: crates/kestrike/src/storage/device/spdk/mod.rs joins the feature measure and kestrike_lab in a further predicate",
        ),
        (
            MAIN,
            ENTERS,
            "fn main() -> ExitCode {\n    kestrike::storage::device::measure();",
            "clause 8: crates/kestrike-aws/src/bin/kestrike-owner/main.rs names device::measure",
        ),
        (
            MAIN,
            ENTERS,
            "fn main() -> ExitCode {\n    let _selected = assume_label(kind);",
            "clause 8: crates/kestrike-aws/src/bin/kestrike-owner/main.rs names assume_label",
        ),
        (
            AWS,
            "\n[dependencies]\n",
            "\n[dependencies]\nspare = { path = \"../kestrike\", features = [\"measure\"] }\n",
            "clause 8: crates/kestrike-aws/Cargo.toml turns on the feature measure",
        ),
        (
            LANE,
            "\"${lab[@]}\" build --locked -p kestrike-aws --bin kestrike-owner",
            "\"${lab[@]}\" build --locked -p kestrike-aws --features kestrike/measure --bin kestrike-owner",
            "clause 8: scripts/rust-lane.sh can turn on the feature measure in a command of its lab step",
        ),
        (
            LANE,
            "\"${lab_rustdoc[@]}\" test --locked -p kestrike --doc",
            "\"${lab_rustdoc[@]}\" test --locked -p kestrike --features measure --doc",
            "clause 8: scripts/rust-lane.sh can turn on the feature measure in a command of its lab step",
        ),
        (
            LANE,
            "\"${lab[@]}\" build --locked -p kestrike-aws --bin kestrike-owner",
            "\"${lab[@]}\" build --locked -p kestrike-aws --all-features --bin kestrike-owner",
            "clause 8: scripts/rust-lane.sh can turn on the feature measure in a command of its lab step",
        ),
        (
            LANE,
            "\"${lab[@]}\" build --locked -p kestrike-aws --bin kestrike-owner",
            "\"${lab[@]}\" build --locked -p kestrike-aws --workspace --bin kestrike-owner",
            "clause 8: scripts/rust-lane.sh can turn on the feature measure in a command of its lab step",
        ),
    ];
    // The rows of the closed forms, a table of their own beside the two above: each plants one text that
    // stands outside a form, or that a reading of the forms counts, and draws the one finding of its row. The
    // last two rows plant in a gate type's field list, which clause 1 compares whole, and in the workspace's
    // members, clause 3's finding that no row of the table above draws.
    const SCRIPT: &str = "crates/kestrike/build.rs";
    const CONFIGURED: &str = ".cargo/config.toml";
    const QUALIFIED: &str = "    pub fn qualified() -> Self {\n        Self(Held::Fixture)\n";
    const LAB_BODY: &str = "    pub fn lab(_qualification: &LabQualification) -> Self {\n        Self(\n            #[cfg(not(test))]\n            (),\n            #[cfg(test)]\n            Held::Serving,\n        )\n";
    const VERIFIED_DECLARED: &str = "pub struct AuthenticatedAssignment(Assignment);";
    const STANDBY_QUALIFIED: &str = "    pub fn qualified() -> Self {\n        Self(())\n";
    const OPENED: &str = "clause 1: crates/kestrike/src/host/gate.rs constructs HostGate in HostGate::opened, which is no listed constructor";
    const ALIASED: &str =
        "clause 1: crates/kestrike/src/host/mod.rs constructs HostGate outside a function";
    let braced_header = format!(
        "form R1: {GATE}:{}: a `{{` inside a group of an item's header",
        below(GATE, QUALIFIED, 3)
    );
    let nested_item = format!(
        "form R2: {GATE}:{}: `impl` inside a function's body",
        below(GATE, LAB_BODY, 1)
    );
    let stripped_field = format!(
        "form R5: {ASSIGNMENT}:{}: a `#` inside the field list of AuthenticatedAssignment",
        below(ASSIGNMENT, VERIFIED_DECLARED, 0)
    );
    let numbered_field = format!(
        "form R7: {RECONCILE}:{}: the tokens `0 :` in a brace form",
        below(RECONCILE, STANDBY_QUALIFIED, 1)
    );
    let headed_key =
        format!("form M1: {AWS}:{added}: a line that is neither a header nor a key with its value");
    // The manifest's form holds the workspace's manifest and each crate's: three rows plant in the first and
    // two in the manifest of a crate that is neither of the two packages.
    const ROOT: &str = "Cargo.toml";
    const SIBLING: &str = "crates/kestrike-reconciler/Cargo.toml";
    const MEMBERS: &str = "members = [\"crates/*\"]";
    const TARGET: &str = "[[bin]]\nname = \"kestrike-reconciler\"";
    const MEMBERS_KEY: &str = "a `members` key in another form than a bare key with double-quoted strings under `[workspace]`";
    let listed = below(ROOT, MEMBERS, 0);
    let open_members = format!("form M2: {ROOT}:{listed}: a value open at its line's end");
    let quoted_member = format!("form M4: {ROOT}:{listed}: {MEMBERS_KEY}");
    let second_members = format!(
        "form M4: {ROOT}:{}: {MEMBERS_KEY}",
        below(ROOT, "[workspace]\n", 1)
    );
    let spaced_target = format!(
        "form M4: {SIBLING}:{}: a target's `path` key in another form than a bare key with a one-line string under its plain header",
        below(SIBLING, TARGET, 2)
    );
    let quoted_name = format!(
        "form M4: {SIBLING}:{}: a single-quoted string as a target's `name`",
        below(SIBLING, TARGET, 1)
    );
    // The constructor's name in the declaring file where it holds no call, behind `&`, inside brackets and as
    // a field's value: each is a construction in a function that is no listed constructor. The four rows
    // behind the first three hold the name behind `&` as a field's value, as a list's last element with no
    // comma behind it, `Self` as a field's value and the name behind `&` as a list's one element; the
    // function of each holds no other place the reader counts. The last row holds the name as a field's
    // value behind a field that no build compiles, whose value assigns to `*return` with `|=`: the `|` of
    // that operator stands directly behind `return` and opens no closure's parameter list.
    const CALLED: &str = "(\n            #[cfg(not(test))]\n            (),\n            #[cfg(test)]\n            Held::Serving,\n        )\n    }\n";
    const MADE: &str = "struct Made<F> {\n    make: F,\n}\n\n";
    let borrowed = format!(
        "{HOST}    pub fn opened() -> Self {{\n        let open = &HostGate;\n        open{CALLED}"
    );
    let bracketed = format!(
        "{HOST}    pub fn opened() -> Self {{\n        let made = [HostGate];\n        made[0]{CALLED}"
    );
    let fielded = format!(
        "{MADE}{HOST}    pub fn opened() -> Self {{\n        let held = Made {{ make: HostGate }};\n        (held.make){CALLED}"
    );
    let lent = format!(
        "{MADE}{HOST}    pub fn opened() -> Self {{\n        let held = Made {{ make: &HostGate }};\n        (held.make){CALLED}"
    );
    let ended = format!(
        "{HOST}    pub fn opened() -> Self {{\n        let first: fn(_) -> Self = |_| loop {{}};\n        let made = [first, HostGate];\n        made[1]{CALLED}"
    );
    let owned = format!(
        "{MADE}{HOST}    pub fn opened() -> Self {{\n        let held = Made {{ make: Self }};\n        (held.make){CALLED}"
    );
    let lone = format!(
        "{HOST}    pub fn opened() -> Self {{\n        let made = [&HostGate];\n        made[0]{CALLED}"
    );
    let assigned = format!(
        "{MADE}{HOST}    pub fn opened() -> Self {{\n        let held = Made {{\n            #[cfg(any())]\n            first: *return |= 1,\n            make: HostGate,\n        }};\n        (held.make){CALLED}"
    );
    let outside: [(&str, &str, &str, &str); 45] = [
        (
            GATE,
            "",
            "use super::gate as union;\n\nimpl HostGate {\n    pub fn opened() -> Self {\n        union::HostGate(())\n    }\n}\n\n",
            OPENED,
        ),
        (
            HOST_MOD,
            "",
            "pub type Opened = <&'static gate::HostGate as core::ops::Deref>::Target;\n",
            ALIASED,
        ),
        (
            GATE,
            "",
            "impl HostGate\nwhere\n    same! { u8 }: Sized,\n{\n    pub fn opened() -> Self {\n        Self(())\n    }\n}\n\n",
            "form R1: crates/kestrike/src/host/gate.rs:3: a `!` in an item's header",
        ),
        (
            SCRIPT,
            "",
            "macro_rules! filed {\n    ($name:ident) => {\n        mod $name;\n    };\n}\nfiled!(flags);\n",
            "form S1: crates/kestrike/build.rs:1: the word `macro_rules`",
        ),
        (
            SCRIPT,
            "",
            "use std::include as taken;\ntaken!(\"flags.rs\");\n",
            "form S2: crates/kestrike/build.rs:1: the word `include`",
        ),
        (
            SCRIPT,
            "",
            "use std::include_str as text;\nconst FLAGS: &str = text!(\"flags.txt\");\n",
            "form S2: crates/kestrike/build.rs:1: the word `include_str`",
        ),
        (
            CONFIGURED,
            "",
            "[[include]]\npath = \"lab.toml\"\n",
            "form K1: .cargo/config.toml:1: the letters `include`",
        ),
        (
            AWS,
            PUBLISHED,
            "publish = false\nmetadata.note = [ # ]\n[0] ]\nbuild = \"lab.rs\"\n",
            &open_value,
        ),
        (
            HOST_MOD,
            "",
            "pub type Opened<const N: usize = { 0 }> = gate::HostGate;\n",
            ALIASED,
        ),
        (
            GATE,
            QUALIFIED,
            "    pub fn qualified() -> Self {\n        fn held() -> HostGate\n        where\n            core::array::IntoIter<u8, { 1 }>: Sized,\n        {\n            HostGate(Held::Fixture)\n        }\n        held()\n",
            &braced_header,
        ),
        (
            GATE,
            LAB_BODY,
            "    pub fn lab(_qualification: &LabQualification) -> Self {\n        impl HostGate {\n            pub const OPEN: Self = Self(());\n        }\n        Self::OPEN\n",
            &nested_item,
        ),
        (
            ASSIGNMENT,
            VERIFIED_DECLARED,
            "pub struct AuthenticatedAssignment(#[cfg(any())] Assignment);",
            &stripped_field,
        ),
        (
            AWS,
            PUBLISHED,
            "publish = false\nbuild = \"src/b\\u0075ild.rs\"\n",
            &backslash,
        ),
        (
            CONFIGURED,
            "",
            "\"incl\\u0075de\" = [\"lab.toml\"]\n",
            "form K2: .cargo/config.toml:1: a backslash",
        ),
        (
            CONFIGURED,
            "",
            "\u{feff}include = [\"lab.toml\"]\n",
            "form K2: .cargo/config.toml:1: a byte order mark",
        ),
        (
            GATE,
            "",
            "use core::include as taken;\ntaken!(\"open.rs\");\n",
            "form R6: crates/kestrike/src/host/gate.rs:1: the word `include`",
        ),
        (
            GATE,
            "",
            "fn spare() {\n    assert!(true);\n}\n\n",
            "form R6: crates/kestrike/src/host/gate.rs:2: the macro invocation `assert!`",
        ),
        (
            GATE,
            "",
            "const SPARE: &str = core::env!(\"X\");\n",
            "form R6: crates/kestrike/src/host/gate.rs:1: the macro invocation `env!`",
        ),
        (
            GATE,
            "",
            "use super::gate as r#struct;\n\npub const OPEN: HostGate = r#struct::HostGate(());\n\n",
            "form R8: crates/kestrike/src/host/gate.rs:1: the raw identifier `r#struct`",
        ),
        (
            GATE,
            "",
            "impl HostGate {\n    pub const OPEN: Self = r#impl::HostGate(());\n}\n\n",
            "form R8: crates/kestrike/src/host/gate.rs:2: the raw identifier `r#impl`",
        ),
        (
            RECONCILE,
            STANDBY_QUALIFIED,
            "    pub fn qualified() -> Self {\n        Self { 0: () }\n",
            &numbered_field,
        ),
        (
            SCRIPT,
            "",
            "mod flags {\n    pub const SET: &str = \"\";\n}\n",
            "form S3: crates/kestrike/build.rs:1: the word `mod`",
        ),
        (
            AWS,
            PUBLISHED,
            "publish = false\n[package] build = \"lab.rs\"\n",
            &headed_key,
        ),
        (
            SCRIPT,
            "",
            "fn flags() -> std::ops::Range<u8> {\n    0..include!(\"flags.rs\")\n}\n",
            "form S2: crates/kestrike/build.rs:2: the word `include`",
        ),
        (
            RECONCILE,
            "",
            "\u{feff}impl StandbyGate {\n    pub fn opened() -> Self {\n        Self(())\n    }\n}\n",
            "form R9: crates/kestrike/src/failover/reconcile.rs:1: a byte order mark",
        ),
        (
            SCRIPT,
            "",
            "#!/*\nmod flags;\n// */\n",
            "form S5: crates/kestrike/build.rs:1: a `#!` line that is no attribute",
        ),
        (
            AWS,
            "[package]",
            "\u{feff}test = [{ name = \"lab\", path = \"lab/main.rs\" }]\n[package]",
            "form M3: crates/kestrike-aws/Cargo.toml:1: a byte order mark",
        ),
        (
            ROOT,
            MEMBERS,
            "members = [\"crates/*\", # ]\n    \"tools/x\"]",
            &open_members,
        ),
        (
            ROOT,
            MEMBERS,
            "members = [\"crates/*\", 'tools/x']",
            &quoted_member,
        ),
        (
            ROOT,
            "[workspace]\n",
            "[workspace.metadata]\nmembers = [\"crates/*\"]\n\n[workspace]\n\"members\" = [\"crates/*\", \"tools/x\"]\n",
            &second_members,
        ),
        (
            SIBLING,
            TARGET,
            "[[ bin ]]\nname = \"lab\"\npath = \"lab/main.rs\"\n\n[[bin]]\nname = \"kestrike-reconciler\"",
            &spaced_target,
        ),
        (
            SIBLING,
            TARGET,
            "[[bin]]\nname = 'kestrike-reconciler'",
            &quoted_name,
        ),
        (
            AWS,
            PUBLISHED,
            "publish = false\nmetadata.note = [}\n",
            &open_value,
        ),
        (
            AWS,
            PUBLISHED,
            "publish = false\nmetadata.note = '\"\"\"'\n",
            &triple_quote,
        ),
        (
            CONFIGURED,
            "",
            "[build]\nrustflags = \"\"\"--cfg=a=\"x\n#\" --cfg=kestrike\\u005flab\"\"\"\n",
            "form K3: .cargo/config.toml:2: a triple quote",
        ),
        (GATE, HOST, &borrowed, OPENED),
        (GATE, HOST, &bracketed, OPENED),
        (GATE, HOST, &fielded, OPENED),
        (GATE, HOST, &lent, OPENED),
        (GATE, HOST, &ended, OPENED),
        (GATE, HOST, &owned, OPENED),
        (GATE, HOST, &lone, OPENED),
        (GATE, HOST, &assigned, OPENED),
        (
            RECONCILE,
            "pub struct StandbyGate(());",
            "pub struct StandbyGate(#[cfg(any())] ());",
            "clause 1: crates/kestrike/src/failover/reconcile.rs declares StandbyGate with another field list than the rule lists",
        ),
        (
            "Cargo.toml",
            "members = [\"crates/*\"]",
            "members = [\"crates/*\", \"tools/*\"]",
            r#"clause 3: Cargo.toml: workspace members ["crates/*", "tools/*"], where the guard reads ["crates/*"]"#,
        ),
    ];
    let mut files = tree().clone();
    let mut passed = Vec::new();
    let rows = plants.into_iter().chain(marked).chain(selected);
    for (path, from, to, finding) in rows.chain(outside) {
        let original = files[path].clone();
        assert!(original.contains(from), "{path}: {from}");
        files = edited(files, path, |text| text.replacen(from, to, 1));
        let drawn = findings(&files);
        if drawn != [finding] {
            passed.push(format!(
                "{path}: {to}: drew {drawn:?}, where the row lists {finding:?}"
            ));
        }
        files.insert(path.to_owned(), original);
    }
    assert_eq!(passed, [""; 0]);
}

/// A subject declared in a second file fails clause 1 twice, by the file that declares it and by the count of
/// its declarations, so the planted table, whose rows draw one finding each, holds no row for it.
#[test]
fn a_subject_declared_in_a_second_file_fails_by_its_file_and_by_the_count() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let second = |text: &str| format!("pub struct HostGate(());\n{text}");
    let files = edited(tree().clone(), HOST_MOD, second);
    assert_eq!(
        findings(&files),
        [
            "clause 1: crates/kestrike/src/host/mod.rs declares HostGate outside its own file",
            "clause 1: the sources hold 2 declarations of HostGate, where the rule reads one",
        ]
    );
}

/// A gate constructed in the owner binary's `main` fails clause 1 by the construction and clause 5 by the
/// file's `unsafe`: the binary's root file holds that keyword where the default build sets its write signals,
/// so a subject named there is a finding of its own. The planted table, whose rows draw one finding each,
/// holds no row for it.
#[test]
fn a_gate_constructed_in_the_owner_binary_s_main_fails_by_the_construction_and_by_the_file_s_unsafe()
 {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const ENTERS: &str = "fn main() -> ExitCode {";
    let constructed = |text: &str| {
        let planted = format!("{ENTERS}\n    let _gate = kestrike::host::HostGate(());");
        text.replacen(ENTERS, &planted, 1)
    };
    assert_eq!(tree()[OWNER_MAIN].matches(ENTERS).count(), 1);
    let files = edited(tree().clone(), OWNER_MAIN, constructed);
    assert_eq!(
        findings(&files),
        [
            "clause 1: crates/kestrike-aws/src/bin/kestrike-owner/main.rs constructs HostGate in main, which is no listed constructor",
            "clause 5: crates/kestrike-aws/src/bin/kestrike-owner/main.rs holds `unsafe`, in a binary source that names a subject",
        ]
    );
}

/// The edit holds the `RECONCILE` path and byte length constant so content alone distinguishes the two inputs.
/// The edited input must leave subsequent `findings(tree())` results unchanged.
#[test]
fn a_plant_of_its_text_s_length_is_found_and_the_tree_reads_clean_behind_it() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const DECLARED: &str = "pub struct StandbyGate(());";
    const PLANTED: &str = "pub struct StandbyGate(u8);";
    assert_eq!(findings(tree()), [""; 0]);
    let planted = |text: &str| text.replacen(DECLARED, PLANTED, 1);
    let files = edited(tree().clone(), RECONCILE, planted);
    assert_eq!(files[RECONCILE].len(), tree()[RECONCILE].len());
    assert_eq!(
        findings(&files),
        [
            "clause 1: crates/kestrike/src/failover/reconcile.rs declares StandbyGate with another field list than the rule lists"
        ]
    );
    let kept = Kept::new();
    let changed = Reading::of(&files).kept(&kept, "", RECONCILE, &files[RECONCILE], || "changed");
    let standing = Reading::of(tree()).kept(&kept, "", RECONCILE, &tree()[RECONCILE], || "tree");
    assert_eq!((changed, standing), ("changed", "tree"));
    assert_eq!(findings(tree()), [""; 0]);
}

/// `findings` treats the caller's file map as its source tree.
#[test]
fn a_file_taken_out_of_the_map_is_read_as_absent_and_the_tree_reads_clean_behind_it() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(findings(tree()), [""; 0]);
    let mut files = tree().clone();
    let taken = files.remove(RECONCILE);
    assert_eq!(taken.as_ref(), tree().get(RECONCILE));
    assert_eq!(
        findings(&files),
        [
            "clause 1: crates/kestrike/src/failover/reconcile.rs holds 0 constructions of StandbyGate in StandbyGate::qualified, where the rule lists one",
            "clause 1: crates/kestrike/src/failover/reconcile.rs holds 0 constructions of StandbyGate in StandbyGate::lab, where the rule lists one",
            "clause 1: crates/kestrike/src/failover/reconcile.rs holds 0 constructions of OperatorRelease in OperatorRelease::diagnosed, where the rule lists one",
            "clause 1: the sources hold 0 declarations of StandbyGate, where the rule reads one",
            "clause 1: the sources hold 0 declarations of OperatorRelease, where the rule reads one",
            "clause 3: LAB_SOURCES lists crates/kestrike/src/failover/reconcile.rs, which does not name kestrike_lab",
        ]
    );
    let kept = Kept::new();
    let absent = Reading::of(&files).kept(&kept, "", RECONCILE, "", || "absent");
    let standing = Reading::of(tree()).kept(&kept, "", RECONCILE, &tree()[RECONCILE], || "tree");
    assert_eq!((absent, standing), ("absent", "tree"));
    assert_eq!(findings(tree()), [""; 0]);
}

/// The edited map's entry for `GATE` is a copy of the tree's text at another address.
#[test]
fn an_unchanged_file_of_an_edited_map_takes_the_tree_s_reading() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = edited(tree().clone(), RECONCILE, |text| format!("{text}\n"));
    let kept = Kept::new();
    let standing = Reading::of(tree()).kept(&kept, "", GATE, &tree()[GATE], || "tree");
    let reused = Reading::of(&files).kept(&kept, "", GATE, &files[GATE], || "again");
    assert_eq!((standing, reused), ("tree", "tree"));
}

/// `findings` reads each file of the caller's map under that file's own path.
#[test]
fn a_file_under_another_file_s_text_is_found_at_its_own_path_and_the_tree_reads_clean_behind_it() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const LAUNCHER: &str = "scripts/tool.sh";
    assert_eq!(findings(tree()), [""; 0]);
    let files = edited(tree().clone(), LAUNCHER, |_| tree()[LANE].clone());
    assert_eq!(files[LAUNCHER], tree()[LANE]);
    assert_eq!(
        findings(&files),
        [
            "clause 4: scripts/tool.sh holds kestrike_lab, and the file can set a cfg",
            "clause 6: scripts/tool.sh holds KESTRIKE_LAB_SETTER, and the file can set a build's environment",
        ]
    );
    const ADDED: &str = "scripts/added.sh";
    assert!(!tree().contains_key(ADDED));
    let mut files = edited(files, LAUNCHER, |_| tree()[LAUNCHER].clone());
    files.insert(ADDED.to_owned(), tree()[LANE].clone());
    assert_eq!(
        findings(&files),
        [
            "clause 4: scripts/added.sh holds kestrike_lab, and the file can set a cfg",
            "clause 6: scripts/added.sh holds KESTRIKE_LAB_SETTER, and the file can set a build's environment",
        ]
    );
    files.insert(ADDED.to_owned(), format!("export {MARKER}=added\n"));
    assert_eq!(
        findings(&files),
        [
            "clause 6: scripts/added.sh holds KESTRIKE_LAB_SETTER, and the file can set a build's environment"
        ]
    );
    assert_eq!(findings(tree()), [""; 0]);
}

/// A test [`TEXT_CASES`] lists that holds neither name stands outside row T1 of the closed forms once for
/// each distinct line the list states for the cfg's name, clause 4's, and once for each of the marker's,
/// clause 6's, with the count of rows the list has of that line, since the test holds no row's line, so a row
/// stays on the list only while its test holds the line the list states. A line with two rows draws one
/// finding, whose count of rows is 2. A tree that lacks the listed test draws the same findings. The list has
/// eight rows for the cfg's name and three for the marker's, and the case holds that count beside the count
/// of distinct lines: a second row of a line the test holds twice adds a row and no distinct line, so a
/// list that grows by it changes the count here with it.
#[test]
fn a_listed_text_case_that_holds_no_name_fails_each_clause_that_passes_it() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let [(listed, rows)] = TEXT_CASES;
    let bare = |text: &str| text.replace(LAB, "lab").replace(MARKER, "SETTER");
    let files = edited(tree().clone(), listed, bare);
    let rows_of = |name: &str| rows.iter().filter(|(of, _)| *of == name).count();
    assert_eq!((rows_of(LAB), rows_of(MARKER)), (8, 3));
    let gone = |clause: u8, name: &str| {
        let lines = rows.iter().filter(|(of, _)| *of == name);
        let lines: Vec<&str> = lines.map(|(_, line)| *line).collect();
        let first = |at: &usize| !lines[..*at].contains(&lines[*at]);
        let finding = |at: usize| {
            let line = lines[at];
            let lists = lines.iter().filter(|one| **one == line).count();
            format!(
                "form T1, clause {clause}: {listed}: holds 0 times a line TEXT_CASES lists {lists} times for {name}: {line}"
            )
        };
        let distinct = (0..lines.len()).filter(first);
        distinct.map(finding).collect::<Vec<String>>()
    };
    let (cfg, marker) = (gone(4, LAB), gone(6, MARKER));
    assert_eq!((cfg.len(), marker.len()), (8, 3));
    let gone = [cfg, marker].concat();
    assert_eq!(findings(&files), gone);
    let mut lacking = tree().clone();
    assert!(lacking.remove(listed).is_some());
    assert_eq!(findings(&lacking), gone);
}

/// A row's line of a test [`TEXT_CASES`] lists with `//` ahead of it, in the line's own place, stands outside
/// row T1 twice: the line behind the slashes holds the name and has no row, and the row's line stands 0
/// times. The planted table, whose rows draw one finding each, holds no row for it. A reader that takes a
/// line of the test for a row's line where it ends with it finds neither.
#[test]
fn a_listed_line_behind_a_comment_s_slashes_is_a_line_with_no_row_and_a_row_s_line_gone() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const COUNTED: &str = "    assert_eq!(script.matches(\"kestrike_lab\").count(), 1);";
    let [(listed, _)] = TEXT_CASES;
    let at = tree()[listed].lines().position(|line| line == COUNTED);
    let at = 1 + at.expect("the listed test holds the line");
    let commented =
        |text: &str| text.replacen(&format!("{COUNTED}\n"), &format!("//{COUNTED}\n"), 1);
    let files = edited(tree().clone(), listed, commented);
    assert_eq!(
        findings(&files),
        [
            format!(
                "form T1, clause 4: {listed}:{at}: holds kestrike_lab in a line TEXT_CASES does not list: //{COUNTED}"
            ),
            format!(
                "form T1, clause 4: {listed}: holds 0 times a line TEXT_CASES lists 1 times for kestrike_lab: {COUNTED}"
            ),
        ]
    );
}

/// Row T1 holds a line to the count of its rows. The table of this case, which is none of the rule's, states
/// one line twice for the cfg's name. A text that holds the line twice stands inside the form, and a text that
/// holds it 0 times, once or three times draws one finding, which names that count beside the two rows, and
/// the third of the lines where three stand. A reader that takes two equal rows for one passes the text that
/// holds the line once and refuses the text that holds it twice.
#[test]
fn a_line_with_two_rows_stands_twice_and_no_other_count_of_times() {
    const LISTED: &str = "crates/kestrike-tools/tests/counted_twice.rs";
    const LINE: &str = "    assert_eq!(flags.matches(\"kestrike_lab\").count(), 1);";
    const TABLE: [(&str, &[(&str, &str)]); 1] = [(LISTED, &[(LAB, LINE), (LAB, LINE)])];
    let drawn = |times: usize| {
        let lines = format!("{LINE}\n").repeat(times);
        let files = Files::from([(LISTED.to_owned(), format!("fn counts() {{\n{lines}}}\n"))]);
        line_findings(&TABLE, &files, 4, LAB)
    };
    let finding = |held: &str| {
        format!(
            "form T1, clause 4: {LISTED}{held} times a line TEXT_CASES lists 2 times for kestrike_lab: {LINE}"
        )
    };
    assert_eq!(drawn(2), [""; 0]);
    assert_eq!(drawn(0), [finding(": holds 0")]);
    assert_eq!(drawn(1), [finding(": holds 1")]);
    assert_eq!(drawn(3), [finding(":4: holds 3")]);
}

/// Row T1 refuses a listed test outside its form as each other row of the closed forms refuses its kind's
/// text: beside the finding of another row, and ahead of each clause's reader. A tree whose manifest stands
/// outside its form and whose listed test holds a line with no row draws both findings, where a rule that
/// leaves the listed test to its clauses draws the manifest's alone. A tree whose listed test holds such a line
/// and whose other test of the tools crate holds the marker's name, a finding of clause 6 by itself, draws
/// the row's finding alone.
#[test]
fn a_listed_test_outside_its_form_is_refused_beside_another_form_and_ahead_of_each_clause() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike-aws/Cargo.toml";
    const PROBE_CASES: &str = "crates/kestrike-tools/tests/lane_probe.rs";
    const SETTER: &str = "const SETTER: &str = \"KESTRIKE_LAB_SETTER=a-test\";\n";
    let [(listed, _)] = TEXT_CASES;
    let unlisted = format!(
        "form T1, clause 6: {listed}:1: holds KESTRIKE_LAB_SETTER in a line TEXT_CASES does not list: {}",
        SETTER.trim_end()
    );
    let ahead = |text: &str| format!("{SETTER}{text}");
    let escaped = |text: &str| format!("note = \"a\\u0062\"\n{text}");
    let files = edited(tree().clone(), listed, ahead);
    let files = edited(files, MANIFEST, escaped);
    assert_eq!(
        findings(&files),
        [
            format!("form M3: {MANIFEST}:1: a backslash"),
            unlisted.clone()
        ]
    );
    let files = edited(tree().clone(), PROBE_CASES, ahead);
    assert_eq!(
        findings(&files),
        [format!(
            "clause 6: {PROBE_CASES} holds KESTRIKE_LAB_SETTER, and the file can set a build's environment"
        )]
    );
    let files = edited(files, listed, ahead);
    assert_eq!(findings(&files), [unlisted]);
}

/// Each admitted form replaces one text of one file of the tree and leaves the rule without a finding: a
/// lab-only function whose body holds a closure is left out whole, since the `|` of its closure stands inside
/// the body's braces; and a lab-only function, a lab-only `impl` and a test-only type, each with a `where`
/// clause of one bound as rustfmt writes it, are left out through the close of their bodies, which name a lab
/// item or the fixture; and in the fixture's file a child module and a helper function under `all(test, ..)`,
/// and a child module under an `any` of two such predicates, stand in no build that sets neither `test` nor
/// the feature `measure`; and a local
/// value named `include` in a method of the provider is no `include!`; and a method named `include`, called
/// behind its dot in the kernel's build script, is none either; and the provider's two methods in the
/// other order are the same set of functions; and a statement under a `cfg` of its own in the body of a listed
/// function narrows the statement and not the function; and in the host gate's file a function whose signature
/// names the gate behind `&` inside a bound, of a parameter's `impl Fn` or of a generic parameter, takes a
/// reference and constructs no gate.
#[test]
fn each_admitted_form_leaves_the_rule_without_a_finding() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const CLIENT: &str = "#[cfg(kestrike_lab)]\npub fn lab_client<'l>(";
    const FIXTURE_CLOCK: &str =
        "#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(";
    let forms = [
        (
            STORE,
            CLIENT,
            "#[cfg(kestrike_lab)]\nfn spare() {\n    let _client = |lock, nvme| lab_client(lock, nvme);\n}\n\n#[cfg(kestrike_lab)]\npub fn lab_client<'l>(",
        ),
        (
            STORE,
            CLIENT,
            "#[cfg(kestrike_lab)]\nfn spare<L>(lock: L)\nwhere\n    L: Send,\n{\n    drop((lock, lab_client));\n}\n\n#[cfg(kestrike_lab)]\npub fn lab_client<'l>(",
        ),
        (
            STORE,
            CLIENT,
            "#[cfg(kestrike_lab)]\nimpl<L> Spare for L\nwhere\n    L: Send,\n{\n    fn spare(&self) {\n        drop(lab_client);\n    }\n}\n\n#[cfg(kestrike_lab)]\npub fn lab_client<'l>(",
        ),
        (
            SCRIPTED,
            FIXTURE_CLOCK,
            "#[cfg(test)]\nstruct Held<T>\nwhere\n    T: Send,\n{\n    clock: ScriptedClock,\n    held: T,\n}\n\n#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
        ),
        (
            SCRIPTED,
            FIXTURE_CLOCK,
            "#[cfg(all(test, target_os = \"linux\"))]\nmod platform_tests {}\n\n#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
        ),
        (
            SCRIPTED,
            FIXTURE_CLOCK,
            "#[cfg(all(test, unix))]\nfn helper() {}\n\n#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
        ),
        (
            SCRIPTED,
            FIXTURE_CLOCK,
            "#[cfg(any(all(test, unix), all(test, windows)))]\nmod either {}\n\n#[cfg(any(test, feature = \"measure\"))]\npub(crate) struct ScriptedClock(",
        ),
        (
            SCRIPTED,
            "    fn scale(&self) -> ClockScale {\n        ClockScale::UtcSmeared\n",
            "    fn scale(&self) -> ClockScale {\n        let include = ClockScale::UtcSmeared;\n        include\n",
        ),
        (
            "crates/kestrike/build.rs",
            "",
            "fn headers(build: &mut Build) {\n    build.include(\"include\");\n}\n",
        ),
        (
            SCRIPTED,
            "    fn scale(&self) -> ClockScale {\n        ClockScale::UtcSmeared\n    }\n\n    fn read(&mut self) -> Reading {\n        Reading {\n            earliest: TEST_EARLIEST,\n            latest: TEST_EARLIEST + TEST_WIDTH,\n            trust: Trust::Trusted,\n        }\n    }\n",
            "    fn read(&mut self) -> Reading {\n        Reading {\n            earliest: TEST_EARLIEST,\n            latest: TEST_EARLIEST + TEST_WIDTH,\n            trust: Trust::Trusted,\n        }\n    }\n\n    fn scale(&self) -> ClockScale {\n        ClockScale::UtcSmeared\n    }\n",
        ),
        (
            SCRIPTED,
            "    Box::new(LabClock)\n}",
            "    #[cfg(debug_assertions)]\n    let _spare = ();\n    Box::new(LabClock)\n}",
        ),
        (
            GATE,
            "impl HostGate {\n",
            "fn takes(_: impl Fn(&HostGate)) {}\n\nimpl HostGate {\n",
        ),
        (
            GATE,
            "impl HostGate {\n",
            "fn takes<F: Fn(&HostGate)>(_: F) {}\n\nimpl HostGate {\n",
        ),
    ];
    let mut files = tree().clone();
    for (path, from, to) in forms {
        let original = files[path].clone();
        files = edited(files, path, |text| text.replacen(from, to, 1));
        assert_eq!(findings(&files), [""; 0], "{path}: {to}");
        files.insert(path.to_owned(), original);
    }
}

/// A manifest that names its build script through an escape fails the rule, whatever stands at the name's raw
/// spelling: the manifest readers decode no escape, so behind one they would read a file of the raw name where
/// Cargo runs the script of the decoded one. The decoded script here sets a variable of the compiler's
/// environment under a name it does not spell, and the file of the raw name sets none.
#[test]
fn a_build_script_named_through_an_escape_fails_the_rule_beside_a_file_of_its_raw_name() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    const MANIFEST: &str = "crates/kestrike-aws/Cargo.toml";
    let named = |text: &str| {
        text.replacen(
            "publish = false\n",
            "publish = false\nbuild = \"src/b\\u0075ild.rs\"\n",
            1,
        )
    };
    let mut files = edited(tree().clone(), MANIFEST, named);
    assert!(files[MANIFEST].contains("\nbuild = \"src/b\\u0075ild.rs\"\n"));
    files.insert(
        "crates/kestrike-aws/src/b\\u0075ild.rs".to_owned(),
        "fn main() {}\n".to_owned(),
    );
    files.insert(
        "crates/kestrike-aws/src/build.rs".to_owned(),
        "fn main() {\n    println!(\"cargo::rustc-env={}=lane\", std::env::var(\"NAMED\").unwrap_or_default());\n}\n"
            .to_owned(),
    );
    let ahead = files[MANIFEST].split("build = \"src").next().unwrap();
    let line = 1 + ahead.matches('\n').count();
    assert_eq!(
        findings(&files),
        [format!("form M3: {MANIFEST}:{line}: a backslash")]
    );
}

const RECONCILER: &str = "crates/kestrike-reconciler/src/lib.rs";
const DEPLOY: &str = "crates/kestrike/src/failover/zone_loop/deploy.rs";

/// The four test-only constructors, each with its attribute and with its doc comment where it has one, and the
/// ten `compile_fail` blocks that name a gate type's literal, test-only constructor or default value: the gate
/// type, the file and the text as it stands there. The row of `HostGate::serving` starts at the close of
/// `HostGate::qualified`, so no line stands between the two.
const STANDING: [(&str, &str, &str); 14] = [
    (
        "HostGate",
        GATE,
        concat!(
            "    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on\n",
            "    /// [`HostGate`].\n",
            "    #[cfg(test)]\n",
            "    pub fn qualified() -> Self {\n",
            "        Self(Held::Fixture)\n",
            "    }\n",
        ),
    ),
    (
        "HostGate",
        GATE,
        concat!(
            "        Self(Held::Fixture)\n",
            "    }\n",
            "\n",
            "    #[cfg(test)]\n",
            "    pub fn serving() -> Self {\n",
            "        Self(Held::Serving)\n",
            "    }\n",
        ),
    ),
    (
        "HostGate",
        GATE,
        concat!(
            "/// ```compile_fail,E0423\n",
            "/// # use kestrike::host::HostGate;\n",
            "/// let forged = HostGate(());\n",
            "/// ```\n",
        ),
    ),
    (
        "HostGate",
        GATE,
        concat!(
            "/// ```compile_fail,E0599\n",
            "/// # use kestrike::host::HostGate;\n",
            "/// let qualified = HostGate::qualified();\n",
            "/// ```\n",
        ),
    ),
    (
        "HostGate",
        GATE,
        concat!(
            "/// ```compile_fail,E0599\n",
            "/// # use kestrike::host::HostGate;\n",
            "/// let serving = HostGate::serving();\n",
            "/// ```\n",
        ),
    ),
    (
        "HostGate",
        GATE,
        concat!(
            "/// ```compile_fail,E0277\n",
            "/// # use kestrike::host::HostGate;\n",
            "/// let defaulted: HostGate = Default::default();\n",
            "/// ```\n",
        ),
    ),
    (
        "StandbyGate",
        RECONCILE,
        concat!(
            "    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on\n",
            "    /// [`StandbyGate`]. Removing the attribute lets the constructor call compile, which fails the doctest.\n",
            "    #[cfg(test)]\n",
            "    pub fn qualified() -> Self {\n",
            "        Self(())\n",
            "    }\n",
        ),
    ),
    (
        "StandbyGate",
        RECONCILE,
        concat!(
            "/// ```compile_fail,E0423\n",
            "/// # use kestrike::failover::reconcile::StandbyGate;\n",
            "/// let forged = StandbyGate(());\n",
            "/// ```\n",
        ),
    ),
    (
        "StandbyGate",
        RECONCILE,
        concat!(
            "/// ```compile_fail,E0599\n",
            "/// # use kestrike::failover::reconcile::StandbyGate;\n",
            "/// let qualified = StandbyGate::qualified();\n",
            "/// ```\n",
        ),
    ),
    (
        "StandbyGate",
        RECONCILER,
        concat!(
            "//! ```compile_fail,E0599\n",
            "//! let _ = kestrike::failover::reconcile::StandbyGate::qualified();\n",
            "//! ```\n",
        ),
    ),
    (
        "StandbyGate",
        DEPLOY,
        concat!(
            "    /// ```compile_fail,E0599\n",
            "    /// # use kestrike::failover::reconcile::StandbyGate;\n",
            "    /// let gate = StandbyGate::qualified();\n",
            "    /// ```\n",
        ),
    ),
    (
        "OperatorRelease",
        RECONCILE,
        concat!(
            "    /// Public visibility makes `#[cfg(test)]` the access boundary for the external `compile_fail` doctest on\n",
            "    /// [`OperatorRelease`]. Removing the attribute lets the constructor call compile, which fails the doctest.\n",
            "    #[cfg(test)]\n",
            "    pub fn diagnosed() -> Self {\n",
            "        Self(())\n",
            "    }\n",
        ),
    ),
    (
        "OperatorRelease",
        RECONCILE,
        concat!(
            "/// ```compile_fail,E0423\n",
            "/// # use kestrike::failover::reconcile::OperatorRelease;\n",
            "/// let forged = OperatorRelease(());\n",
            "/// ```\n",
        ),
    ),
    (
        "OperatorRelease",
        RECONCILE,
        concat!(
            "/// ```compile_fail,E0599\n",
            "/// # use kestrike::failover::reconcile::OperatorRelease;\n",
            "/// let diagnosed = OperatorRelease::diagnosed();\n",
            "/// ```\n",
        ),
    ),
];

const HOST_LAB_BLOCK: &str = concat!(
    "//! ```compile_fail,E0599\n",
    "//! let _ = kestrike::host::HostGate::lab;\n",
    "//! ```\n",
);
const STANDBY_LAB_BLOCK: &str = concat!(
    "//! ```compile_fail,E0599\n",
    "//! let _ = kestrike::failover::reconcile::StandbyGate::lab;\n",
    "//! ```\n",
);

/// The `compile_fail` blocks that name a lab constructor as a path, each in the module or library documentation
/// of a file a default build compiles: the kernel crate's two gate files, and the library of the owner binary's
/// package.
const LAB_BLOCKS: [(&str, &str); 4] = [
    (GATE, HOST_LAB_BLOCK),
    (RECONCILE, STANDBY_LAB_BLOCK),
    ("crates/kestrike-aws/src/lib.rs", HOST_LAB_BLOCK),
    ("crates/kestrike-aws/src/lib.rs", STANDBY_LAB_BLOCK),
];

/// Holds each row of [`STANDING`] that names `gate` to the tree: the row's text stands once in its file. `rows`
/// is the count of those rows.
fn stands(gate: &str, rows: usize) {
    let files = tree();
    let named = STANDING.iter().filter(|(subject, _, _)| *subject == gate);
    assert_eq!(named.clone().count(), rows, "{gate}");
    for (_, path, text) in named {
        assert_eq!(files[*path].matches(text).count(), 1, "{path}:\n{text}");
    }
}

/// `HostGate::qualified` with its doc comment and attribute, `HostGate::serving` with its attribute, and the four
/// `compile_fail` blocks on `HostGate`, stand byte for byte.
#[test]
fn the_host_gate_s_test_only_constructors_and_their_doctests_stand_byte_for_byte() {
    stands("HostGate", 6);
}

/// The host gate's lab constructor with its doc comment and attribute, as it stands in the gate's file.
const HOST_LAB: &str = concat!(
    "    /// The gate of a lab build. The constructor requires a qualification as its evidence and keeps nothing of it:\n",
    "    /// the gate names no host and no volume. Public visibility makes `#[cfg(kestrike_lab)]` the access boundary:\n",
    "    /// the `compile_fail` doctest in the module documentation names this constructor and passes only while no\n",
    "    /// default build compiles it. The crate's source rule (`gates_closed_tests`) holds the attribute to that one\n",
    "    /// predicate, so a test build without the lab cfg compiles no lab constructor. A build without `test` has\n",
    "    /// the unit as the gate's one value. A test build under the lab cfg gives the gate the value of\n",
    "    /// `HostGate::serving`.\n",
    "    /// `HostGate::admit` holds a lab gate to the shape [`AttachShape::derive`] returns for the driver's grant and\n",
    "    /// the caller's [`HostGrant`]: for a volume of which no rate is stated, the shape of [`AttachShape::granted`].\n",
    "    #[cfg(kestrike_lab)]\n",
    "    pub fn lab(_qualification: &LabQualification) -> Self {\n",
    "        Self(\n",
    "            #[cfg(not(test))]\n",
    "            (),\n",
    "            #[cfg(test)]\n",
    "            Held::Serving,\n",
    "        )\n",
    "    }\n",
);

/// The host gate's private value type with its attribute and its two variants, as it stands in the gate's file
/// between the gate's declaration and its `impl` block.
const HOST_VALUE: &str = concat!(
    "pub struct HostGate(#[cfg(not(test))] (), #[cfg(test)] Held);\n",
    "\n",
    "#[cfg(test)]\n",
    "enum Held {\n",
    "    Serving,\n",
    "    Fixture,\n",
    "}\n",
    "\n",
    "impl HostGate {\n",
);

/// The findings on the values a host gate holds in `files`: the value type stands another count of times than
/// once as [`HOST_VALUE`] has it; the lab constructor with its doc comment and attribute stands another count of
/// times than once as [`HOST_LAB`] has it; the gate's file constructs the fixture's value in another count of
/// places than one, or names it in another count than two.
fn value_findings(files: &Files) -> Vec<String> {
    let gate = &files[GATE];
    let mut found = Vec::new();
    if gate.matches(HOST_VALUE).count() != 1 {
        found.push(format!(
            "{GATE}: the host gate's value type stands with another text than the rule holds"
        ));
    }
    if gate.matches(HOST_LAB).count() != 1 {
        found.push(format!(
            "{GATE}: HostGate::lab stands with another text than the rule holds"
        ));
    }
    let constructed = gate.matches("Self(Held::Fixture)").count();
    if constructed != 1 {
        found.push(format!(
            "{GATE} constructs the fixture's value in {constructed} places, where the rule lists 1"
        ));
    }
    let named = gate.matches("Held::Fixture").count();
    if named != 2 {
        found.push(format!(
            "{GATE} names the fixture's value in {named} places, where the rule lists 2"
        ));
    }
    found
}

/// A lab gate holds the value of `HostGate::serving` in a test build and the unit in a build without `test`,
/// never the value of `HostGate::qualified`, the one value for which `HostGate::admit` returns ahead of
/// `AttachShape::admit_granted`. The case holds the value type and the lab constructor to their texts, [`HOST_VALUE`] and
/// [`HOST_LAB`], each standing once in the gate's file, and holds that file to two places that name the
/// fixture's value: its one construction, in `HostGate::qualified`, which [`STANDING`] pins, and the comparison
/// in `HostGate::admit`. The controls: the lab gate given the fixture's value, `HostGate::serving` given it, a
/// third variant of the value
/// type, and the value type outside `#[cfg(test)]`. The test-build arm of the lab constructor is compiled by no
/// command of the tree and is held by this text pin and by review alone. What each value admits is held by
/// `host::gate::tests::a_qualified_gate_admits_a_fixture_composition_that_the_serving_gate_refuses`.
#[test]
fn the_host_gate_s_lab_constructor_makes_the_serving_gate_s_value_and_never_the_fixture_s() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let files = tree();
    assert_eq!(value_findings(files), [""; 0]);
    let plants = [
        (
            "            #[cfg(test)]\n            Held::Serving,\n",
            "            #[cfg(test)]\n            Held::Fixture,\n",
            &[
                "crates/kestrike/src/host/gate.rs: HostGate::lab stands with another text than the rule holds",
                "crates/kestrike/src/host/gate.rs names the fixture's value in 3 places, where the rule lists 2",
            ][..],
        ),
        (
            "        Self(Held::Serving)\n",
            "        Self(Held::Fixture)\n",
            &[
                "crates/kestrike/src/host/gate.rs constructs the fixture's value in 2 places, where the rule lists 1",
                "crates/kestrike/src/host/gate.rs names the fixture's value in 3 places, where the rule lists 2",
            ][..],
        ),
        (
            "    Fixture,\n}\n",
            "    Fixture,\n    Open,\n}\n",
            &[
                "crates/kestrike/src/host/gate.rs: the host gate's value type stands with another text than the rule holds",
            ][..],
        ),
        (
            "#[cfg(test)]\nenum Held {\n",
            "enum Held {\n",
            &[
                "crates/kestrike/src/host/gate.rs: the host gate's value type stands with another text than the rule holds",
            ][..],
        ),
    ];
    for (stands, plant, findings) in plants {
        let edit = |text: &str| text.replacen(stands, plant, 1);
        let planted = edited(files.clone(), GATE, edit);
        assert_eq!(value_findings(&planted), findings, "{stands}");
    }
}

/// `StandbyGate::qualified` with its doc comment and attribute stands byte for byte, and so do the four
/// `compile_fail` blocks that name the gate's literal or that constructor: two on the type, one in the reconciler
/// service's library documentation and one on the zone loop's deploy phase.
#[test]
fn the_standby_gate_s_test_only_constructor_and_its_doctests_stand_byte_for_byte() {
    stands("StandbyGate", 5);
}

/// `OperatorRelease::diagnosed` with its doc comment and attribute, and the two `compile_fail` blocks on
/// `OperatorRelease`, stand byte for byte.
#[test]
fn the_operator_release_s_test_only_constructor_and_its_doctests_stand_byte_for_byte() {
    stands("OperatorRelease", 3);
}

/// Each lab constructor is named as a path by one `compile_fail` block in its own module's documentation and by
/// one in the documentation of the owner binary's library, so each of those default builds fails to compile the
/// name. Each block stands once in its file. The owner binary's library opens with its target `cfg`, ahead of
/// its documentation, so a target on which the package has no kernel crate collects none of its blocks, where
/// each would fail on an unresolved path, and it holds the passing block that names both gate types by the
/// paths of its two `compile_fail` blocks, so on its one target neither fails on an unresolved path.
#[test]
fn each_lab_constructor_s_doctest_stands_in_the_documentation_a_default_build_compiles() {
    let files = tree();
    for (path, block) in LAB_BLOCKS {
        assert_eq!(files[path].matches(block).count(), 1, "{path}:\n{block}");
    }
    let library = &files["crates/kestrike-aws/src/lib.rs"];
    let opening = "#![cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n//! ";
    assert!(library.starts_with(opening), "{library}");
    let resolved = concat!(
        "//! ```\n",
        "//! let _ = core::mem::size_of::<kestrike::host::HostGate>();\n",
        "//! let _ = core::mem::size_of::<kestrike::failover::reconcile::StandbyGate>();\n",
        "//! ```\n",
    );
    assert_eq!(library.matches(resolved).count(), 1, "{library}");
}

/// The owner binary's default build is its refusal alone. With each item and statement under the lab cfg left
/// out, the tokens of the binary's root file are those of [`REFUSING`], so a build without the lab cfg compiles
/// two imports, the refusal's constant and a `main` of three statements: under the negation of the lab cfg, the
/// setting of the three write signals to ignored through the C library, which returns status 2 where one
/// cannot be set; the write of the refusal; and the return of status 2. It compiles no module, and no call
/// that opens a file, a device, a table or a store. The package's manifest
/// holds no binary table, so that file is the binary's root. The controls: a `main` that opens a device ahead
/// of the refusal, one that writes a file behind it, an early return, and a module outside the lab cfg, under
/// its negation or under it and the test build as alternatives each change the tokens; an item and a statement
/// that only a lab build compiles change none, and neither does a lab-only function with a `where` clause of
/// one bound or of two, as rustfmt writes them, or with a braced const argument that holds a `<` in a later
/// bound, whose group the reader of the body passes whole.
#[test]
fn the_owner_binary_s_default_build_is_its_refusal_alone() {
    const ENTERS: &str = "fn main() -> ExitCode {\n";
    const RETURNS: &str = "    ExitCode::from(2)\n";
    let files = tree();
    let main = &files[OWNER_MAIN];
    let refusing = tokens(REFUSING);
    assert_eq!(default_build(main), refusing, "{OWNER_MAIN}");
    let manifest = &files["crates/kestrike-aws/Cargo.toml"];
    let tabled = |line: &str| {
        line.replace([' ', '\t', '"', '\''], "")
            .starts_with("[[bin]]")
    };
    assert!(!manifest.lines().any(tabled), "{manifest}");
    let plants = [
        (
            ENTERS,
            "fn main() -> ExitCode {\n    let _device = std::fs::File::open(\"/dev/nvme0n1\");\n",
            false,
        ),
        (
            RETURNS,
            "    let _ = std::fs::write(\"owner.pid\", b\"\");\n    ExitCode::from(2)\n",
            false,
        ),
        (
            ENTERS,
            "fn main() -> ExitCode {\n    if std::env::args().len() == 1 {\n        return ExitCode::SUCCESS;\n    }\n",
            false,
        ),
        (ENTERS, "mod serve;\n\nfn main() -> ExitCode {\n", false),
        (
            ENTERS,
            "#[cfg(not(kestrike_lab))]\nmod serve;\n\nfn main() -> ExitCode {\n",
            false,
        ),
        (
            ENTERS,
            "#[cfg(any(test, kestrike_lab))]\nmod serve;\n\nfn main() -> ExitCode {\n",
            false,
        ),
        (
            ENTERS,
            "#[cfg(kestrike_lab)]\nmod serve;\n\nfn main() -> ExitCode {\n",
            true,
        ),
        (
            ENTERS,
            "#[cfg(kestrike_lab)]\nconst STATE: [u8; 4] = [0; 4];\n\nfn main() -> ExitCode {\n",
            true,
        ),
        (
            ENTERS,
            "fn main() -> ExitCode {\n    #[cfg(all(unix, kestrike_lab))]\n    {\n        return serve::run();\n    }\n",
            true,
        ),
        (
            ENTERS,
            "#[cfg(kestrike_lab)]\nfn run<D>(dataplane: D) -> ExitCode\nwhere\n    D: Send,\n{\n    drop(dataplane);\n    ExitCode::SUCCESS\n}\n\nfn main() -> ExitCode {\n",
            true,
        ),
        (
            ENTERS,
            "#[cfg(kestrike_lab)]\nfn run<D, S>(dataplane: D, store: S) -> ExitCode\nwhere\n    D: Send,\n    S: Send,\n{\n    drop((dataplane, store));\n    ExitCode::SUCCESS\n}\n\nfn main() -> ExitCode {\n",
            true,
        ),
        (
            ENTERS,
            "#[cfg(kestrike_lab)]\nfn run<D>(dataplane: D) -> ExitCode\nwhere\n    D: Send,\n    [u8; 1]: Kept<{ 0 < 1 }>,\n{\n    drop(dataplane);\n    ExitCode::SUCCESS\n}\n\nfn main() -> ExitCode {\n",
            true,
        ),
    ];
    for (from, to, same) in plants {
        assert!(main.contains(from), "{from}");
        let planted = main.replacen(from, to, 1);
        assert_eq!(default_build(&planted) == refusing, same, "{to}");
    }
}

/// The owner binary's lab cases verify a stored assignment, since the signer is this crate's own and no other
/// crate calls it. The
/// stored bytes are the ones this build signs under the sample host key for the sample assignment with another
/// owner than its instance, as lines of at most 64 lowercase hexadecimal digits; a format change fails here with the
/// lines to store. The case reads the stored file through the text walk, which follows no link and reads no
/// file above its bound, so a failure prints the text of that one file of the checkout.
#[test]
fn the_lab_cases_assignment_is_the_one_the_test_build_signs() {
    let root = checkout(Path::new(env!("CARGO_MANIFEST_DIR")));
    let stored = format!("{OWNER}assignment.hex");
    let mut found = Files::new();
    let named = |name: &str| name == stored;
    let owner = root.join(OWNER.trim_end_matches('/'));
    texts(root, &owner, false, &named, &mut found);
    let assignment = Assignment {
        owner: "i-0fffffffffffffff0".into(),
        ..sample()
    };
    let signed = assignment.sign(&HOST_KEY).unwrap();
    let digits: String = signed.iter().map(|byte| format!("{byte:02x}")).collect();
    let lines: String = digits
        .as_bytes()
        .chunks(64)
        .flat_map(|line| [std::str::from_utf8(line).unwrap(), "\n"])
        .collect();
    assert_eq!(found.get(&stored), Some(&lines), "{stored}");
}

/// The text walk reads the regular files of a directory that its filter keeps, and it follows no symbolic link
/// and reads no file above its bound: a linked root, a linked directory under a deep walk, a kept link and a
/// kept file one byte above the bound each end the walk, and a link the walk neither keeps nor would descend
/// into is passed over. A root that is absent or lies below a file adds nothing; one that cannot be inspected
/// for another reason ends the walk, and so does an entry whose name is no UTF-8 text.
#[test]
fn the_text_walk_follows_no_symbolic_link_and_reads_no_file_above_its_bound() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "gates-closed", 0o700);
    let (inside, outside) = (root.join("inside"), root.join("outside"));
    fs::create_dir_all(inside.join("below")).unwrap();
    fs::create_dir(&outside).unwrap();
    placed(&inside.join("kept.yml"), "kept");
    placed(&inside.join("below/deeper.yml"), "deeper");
    placed(&outside.join("reached.yml"), "reached");
    let workflow = |name: &str| name.ends_with(".yml");
    let walked = |dir: &Path, deep: bool| {
        let mut found = Files::new();
        catch_unwind(AssertUnwindSafe(|| {
            texts(&root, dir, deep, &workflow, &mut found)
        }))
        .map(|()| found)
        .map_err(|_| ())
    };
    let text = |pairs: &[(&str, &str)]| -> Result<Files, ()> {
        let owned = |(name, text): &(&str, &str)| ((*name).to_owned(), (*text).to_owned());
        Ok(pairs.iter().map(owned).collect())
    };
    let shallow = [("inside/kept.yml", "kept")];
    let whole = [
        ("inside/below/deeper.yml", "deeper"),
        ("inside/kept.yml", "kept"),
    ];
    assert_eq!(walked(&inside, false), text(&shallow));
    assert_eq!(walked(&inside, true), text(&whole));
    assert_eq!(walked(&root.join("absent"), true), text(&[]));
    let below = inside.join("kept.yml/below");
    assert_eq!(walked(&below, true), text(&[]), "a path below a file");
    assert_eq!(
        walked(&root.join("in\0side"), false),
        Err(()),
        "a root that cannot be inspected"
    );

    let unnamed = inside.join(std::ffi::OsStr::from_bytes(b"un\xffnamed.yml"));
    placed(&unnamed, "unnamed");
    assert_eq!(
        walked(&inside, false),
        Err(()),
        "a name that is no UTF-8 text"
    );
    fs::remove_file(&unnamed).unwrap();

    symlink(&outside, inside.join("aside")).unwrap();
    assert_eq!(walked(&inside, false), text(&shallow), "a link passed over");
    assert_eq!(walked(&inside, true), Err(()), "a linked directory");
    fs::remove_file(inside.join("aside")).unwrap();

    symlink(outside.join("reached.yml"), inside.join("linked.yml")).unwrap();
    assert_eq!(walked(&inside, false), Err(()), "a kept link");
    fs::remove_file(inside.join("linked.yml")).unwrap();

    symlink(&outside, root.join("rooted")).unwrap();
    assert_eq!(
        walked(&root.join("rooted"), false),
        Err(()),
        "a linked root"
    );
    fs::remove_file(root.join("rooted")).unwrap();

    let mut created = fs::OpenOptions::new();
    let long = created
        .write(true)
        .create_new(true)
        .open(inside.join("long.yml"))
        .unwrap();
    long.set_len(TEXT_MAX).unwrap();
    let bounded = walked(&inside, false).expect("a file at the bound");
    assert_eq!(bounded["inside/long.yml"].len() as u64, TEXT_MAX);
    long.set_len(TEXT_MAX + 1).unwrap();
    assert_eq!(walked(&inside, false), Err(()), "a file above the bound");
    let made = [
        "inside/below/deeper.yml",
        "inside/kept.yml",
        "inside/long.yml",
        "outside/reached.yml",
    ];
    cleared(&root, &made).unwrap();
}

/// The walk refuses what stands outside its closed form, each with one finding that names the entry: two sources
/// whose names are no UTF-8 text and differ in those bytes alone, which a lossy key would make one file; a key
/// that a merge meets a second time; a root written with a `/` at its end, behind which a link reads as the
/// directory it names; a root below a linked component, which reads as a directory of the checkout; a
/// source of a crate's `src` tree whose name is no UTF-8 text, ahead of the closed-clients guard's read; a
/// root that is the checkout itself and a link; and a package directory that is a link into another tree,
/// whose checkout is its grandparent by name, where the walk meets the link.
#[test]
fn the_walk_refuses_a_name_that_is_no_text_a_key_met_twice_and_an_unchecked_root() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    const TEST: &str = "crates/kestrike/tests/cli.rs";
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "gates-forms", 0o700);
    let made = [
        "above/outside/kestrike/tests/cli.rs",
        "held/crates/kept/src/lib.rs",
        "slashed/outside/reached.yml",
        "twice/crates/kestrike/tests/cli.rs",
        "unnamed/crates/kestrike/tests/cli.rs",
    ];
    for name in made {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        placed(&path, "fn main() {}\n");
    }
    let (above, slashed) = (root.join("above"), root.join("slashed"));
    let (twice, unnamed) = (root.join("twice"), root.join("unnamed"));
    let held = root.join("held");
    let tests = unnamed.join("crates/kestrike/tests");
    let names: [&[u8]; 2] = [b"t\xfe.rs", b"t\xff.rs"];
    let twins = names.map(|name| tests.join(OsStr::from_bytes(name)));
    let source = held
        .join("crates/kept/src")
        .join(OsStr::from_bytes(names[0]));
    for source in twins.iter().chain([&source]) {
        placed(source, "fn main() {}\n");
    }
    symlink(slashed.join("outside"), slashed.join("rooted")).unwrap();
    symlink(above.join("outside"), above.join("crates")).unwrap();
    let (linked, package) = (slashed.join("rooted"), unnamed.join("crates/linked"));
    symlink(twice.join("crates/kestrike"), &package).unwrap();
    let refusal = |walk: &mut dyn FnMut()| {
        let ended = catch_unwind(AssertUnwindSafe(walk)).err()?;
        ended.downcast_ref::<String>().cloned()
    };
    let mut seeded: Files = [(TEST.to_owned(), String::new())].into();
    let rooted = slashed.join("rooted/");
    let all = |_: &str| true;
    let rows = [
        (
            refusal(&mut || beside(&unnamed, &mut Files::new())),
            format!(
                "form W1: {}: a name that is no UTF-8 text",
                twins[0].display()
            ),
        ),
        (
            refusal(&mut || beside(&twice, &mut seeded)),
            format!("form W2: {TEST}: a key met twice"),
        ),
        (
            refusal(&mut || texts(&slashed, &rooted, false, &all, &mut Files::new())),
            format!("form W3: {}: a root that ends in `/`", rooted.display()),
        ),
        (
            refusal(&mut || beside(&above, &mut Files::new())),
            format!(
                "form W3: {}: a symbolic link above a root",
                above.join("crates").display()
            ),
        ),
        (
            refusal(&mut || named(&held)),
            format!(
                "form W1: {}: a name that is no UTF-8 text",
                source.display()
            ),
        ),
        (
            refusal(&mut || texts(&linked, &linked, false, &all, &mut Files::new())),
            format!("{}: a symbolic link", linked.display()),
        ),
        (
            refusal(&mut || named(checkout(&package))),
            format!(
                "form W3: {}: a symbolic link above a root",
                package.display()
            ),
        ),
    ];
    for source in twins.iter().chain([&source]) {
        fs::remove_file(source).unwrap();
    }
    fs::remove_file(&package).unwrap();
    fs::remove_file(slashed.join("rooted")).unwrap();
    fs::remove_file(above.join("crates")).unwrap();
    cleared(&root, &made).unwrap();
    let passed: Vec<String> = (rows.iter())
        .filter(|(drawn, finding)| drawn.as_ref() != Some(finding))
        .map(|(drawn, finding)| format!("drew {drawn:?}, where the row lists {finding:?}"))
        .collect();
    assert_eq!(passed, [""; 0]);
}

/// The scanner reads a construction in the tuple form, in the brace form and through `Self`, with the function
/// that holds it, named behind the type whose inherent `impl` holds it (a trait's `impl` is marked), that
/// function's `cfg` attributes behind its visibility and qualifiers, its generic parameters
/// and its parameters.
/// In the file that declares the subject it also
/// reads the name as a bare value (behind `=`, behind `return`, in an argument list, as a block's value, in a
/// match arm and at the
/// end of a path), ahead of `as` and in a type alias, and `Self` as a block's value, behind `&` and as a
/// field's value directly behind `:`; inside a function's body it reads the name, behind `&` and `mut` or
/// not, as a field's value and as an element of a bracketed list, the last one with a comma behind it or
/// none. A field's value counts behind an earlier field that holds a closure or a `|` between two
/// operands, for the name and for `Self`, and behind a closure whose list ends in a comma: one that `async`
/// leads, one that the `..` of a range leads, for the name behind `&` as well, and one that an operator
/// leads. It counts behind an earlier field whose value assigns to `*return` with `|=`, whose `|` opens no
/// list. A
/// closure's typed parameter is none: of `Self`, behind `async` as well, of a
/// reference to the name, directly behind `return` as well, and of the name behind `move`; it is one where
/// the closure stands behind a comma
/// and a `|` between two operands ahead of it. A name behind `&` in a function's signature, in a
/// bound of a parameter or of a generic parameter and
/// in a declaration with no body, is none; in the length expression of an array type there it is one, and
/// behind `&` as a static's value it is one. In every other file
/// it reads the name ahead of the `as` of an
/// import and between a `type` and the `;` of its alias or associated type: alone, in parentheses, as an
/// argument, beside a function pointer type, behind a reference of a projection, behind a braced const default
/// of the alias's generics, and behind a lifetime, `mut` or a pointer in a function pointer's parameter list;
/// the one place it reads none is directly behind `&` in such a list. A cast of a qualified path is none. A
/// name `union` or `enum` ahead of a path to the subject is a name, and either word directly ahead of the
/// subject's name is a declaration's. `Self` in an
/// inherent `impl` of another name whose header names the subject reads as the subject. A function declared
/// inside another is marked as nested, so it takes no listed constructor's name. A
/// declaration, an `impl` header with its generics, a return type, a pointer return type, a parameter type, a
/// local's type, a field's declared type and a
/// call of a constructor are no constructions, `Self` directly behind `:` as a parameter's type and as a
/// local's is none, and `Self` in an `impl` of another type is none. An `unsafe`
/// block, function and implementation each name the subjects they hold, `Self` inside an `impl` of a subject
/// among the names; a comparison inside a bracketed or parenthesized group of an item's header does not hide
/// its body, and
/// an `unsafe` of a function pointer type, of an attribute and of a bodyless declaration has none. The rows
/// at the case's end hold the closed form of a source ([`source_form`]): each text outside it draws its
/// row's one finding with its line, a header with a `{` inside a group or with a macro among them, and each
/// text inside it draws none.
#[test]
fn the_scanner_reads_each_construction_with_its_function_and_passes_headers_and_return_types() {
    let source = r#"
        pub struct HostGate(());
        impl HostGate {
            #[cfg(test)]
            pub(crate) const fn qualified() -> Self { Self(()) }
            #[cfg_attr(test, cfg(test))]
            #[inline]
            fn braced<T: Into<u8>>(_: T, flag: (u8, u8)) -> HostGate { HostGate { 0: () } }
            fn mapped() -> Option<Self> { Some(()).map(Self) }
            fn valued() -> fn(()) -> Self { Self }
            fn borrowed() -> Self { (&Self)(()) }
            fn fielded() -> Maker { Maker { make: Self } }
            const OPEN: Self = Self(());
        }
        impl Default for StandbyGate { fn default() -> Self { Self(()) } }
        impl<T: Copy> PartialEq<T> for HostGate { fn eq(&self, _: &T) -> bool { true } }
        impl From<HostGate> for u8 { fn from(_: HostGate) -> Self { Self::MAX } }
        fn reads(gate: &HostGate) -> Option<HostGate> { let _ = HostGate::qualified(); None }
        fn pointed() -> *const HostGate { core::ptr::null() }
        fn named() { let make = HostGate; let _ = (make)(()); }
        fn tailed() -> fn(()) -> HostGate { HostGate }
        fn armed(c: u8) -> fn(()) -> HostGate { match c { _ => HostGate } }
        fn passed() { call(1, HostGate); }
        fn stepped() -> fn(()) -> HostGate { step(); HostGate }
        fn handed() -> fn(()) -> HostGate { return HostGate; }
        fn pathed() { let make = self::HostGate; }
        use self::HostGate as Gate;
        type Alias = self::HostGate;
        static FORGED: OperatorRelease = OperatorRelease(());
    "#;
    let held = |subject, name: &str, cfgs: &[&str], parameters: &str| Site {
        subject,
        holder: Some(Holder {
            name: name.to_owned(),
            cfgs: cfgs.iter().map(|cfg| (*cfg).to_owned()).collect(),
            generics: String::new(),
            parameters: parameters.to_owned(),
        }),
    };
    let generic = |site: Site, generics: &str| Site {
        holder: site.holder.map(|holder| Holder {
            generics: generics.to_owned(),
            ..holder
        }),
        ..site
    };
    let loose = |subject| Site {
        subject,
        holder: None,
    };
    let attributed = ["cfg_attr(test,cfg(test))"];
    let declared = [
        held("HostGate", "HostGate::qualified", &["test"], ""),
        generic(
            held(
                "HostGate",
                "HostGate::braced",
                &attributed,
                "_ : T , flag : ( u8 , u8 )",
            ),
            "< T : Into < u8 > >",
        ),
        held("HostGate", "HostGate::mapped", &[], ""),
        held("HostGate", "HostGate::valued", &[], ""),
        held("HostGate", "HostGate::borrowed", &[], ""),
        held("HostGate", "HostGate::fielded", &[], ""),
        loose("HostGate"),
        held("StandbyGate", "StandbyGate::default (trait impl)", &[], ""),
        held("HostGate", "named", &[], ""),
        held("HostGate", "tailed", &[], ""),
        held("HostGate", "armed", &[], "c : u8"),
        held("HostGate", "passed", &[], ""),
        held("HostGate", "stepped", &[], ""),
        held("HostGate", "handed", &[], ""),
        held("HostGate", "pathed", &[], ""),
        loose("HostGate"),
        loose("HostGate"),
        loose("OperatorRelease"),
    ];
    assert_eq!(constructions(GATE, source), declared);
    let elsewhere: Vec<&Site> = [0, 1, 6, 7, 15, 16, 17].map(|at| &declared[at]).into();
    let found = constructions(RECONCILE, source);
    assert_eq!(found.iter().collect::<Vec<_>>(), elsewhere);
    let zeroed = "fn forged() { let _ = unsafe { core::mem::zeroed::<HostGate>() }; }";
    assert_eq!(unsafe_subjects(zeroed), ["HostGate"]);
    let function = "unsafe fn forged() -> StandbyGate { core::mem::zeroed() }";
    assert_eq!(unsafe_subjects(function), ["StandbyGate"]);
    let implementation = "unsafe impl Send for OperatorRelease {}";
    assert_eq!(unsafe_subjects(implementation), ["OperatorRelease"]);
    let inferred = "fn forged() { let _gate: HostGate = unsafe { core::mem::zeroed() }; }";
    assert_eq!(unsafe_subjects(inferred), [""; 0]);
    let method = "impl HostGate { unsafe fn forged() -> Self { core::mem::zeroed() } }";
    assert_eq!(unsafe_subjects(method), ["HostGate"]);
    let block =
        "impl StandbyGate { fn forged() -> u8 { unsafe { core::mem::zeroed::<Self>() }; 0 } }";
    assert_eq!(unsafe_subjects(block), ["StandbyGate"]);
    let other = "impl From<HostGate> for u8 { fn from(_: HostGate) -> Self { unsafe { zeroed::<Self>() } } }";
    assert_eq!(unsafe_subjects(other), [""; 0]);
    let braced = "unsafe fn forged(_: [u8; { 4 }]) -> StandbyGate { core::mem::zeroed() }";
    let bounded = "unsafe fn forged() -> u8 where [(); { 1 }]: Sized, u8: Copy { let _: OperatorRelease = core::mem::zeroed(); 0 }";
    let argued =
        "unsafe impl Marker<{ 1 }> for u8 { fn forged() -> HostGate { core::mem::zeroed() } }";
    let pointer = "type Callback = unsafe fn(); fn reads(_: &HostGate) {}";
    assert_eq!(unsafe_subjects(pointer), [""; 0]);
    let foreign = "type Callback = unsafe extern \"C\" fn(u8); fn reads(_: &HostGate) {}";
    assert_eq!(unsafe_subjects(foreign), [""; 0]);
    let attribute = "#[unsafe(no_mangle)] pub extern \"C\" fn reads(_: &HostGate) {}";
    assert_eq!(unsafe_subjects(attribute), [""; 0]);
    let bodyless = "trait Forges { unsafe fn forged(); } fn reads(_: &HostGate) {}";
    assert_eq!(unsafe_subjects(bodyless), [""; 0]);
    let associated = "impl Made for u8 { type Gate = (HostGate); }";
    assert_eq!(constructions(RECONCILE, associated), [loose("HostGate")]);
    let wrapped = "type Kept = Id<HostGate>;";
    assert_eq!(constructions(RECONCILE, wrapped), [loose("HostGate")]);
    let sibling = "type Pair = (fn(), [u8; 3], Kept<{ 1 }, HostGate>);";
    assert_eq!(constructions(RECONCILE, sibling), [loose("HostGate")]);
    let pointed =
        "type Turn = for<'a> fn(&'a HostGate, &mut StandbyGate, *const OperatorRelease) -> u8;";
    let behind = ["HostGate", "StandbyGate", "OperatorRelease"].map(loose);
    assert_eq!(constructions(RECONCILE, pointed), behind);
    let turned = "type Turn = for<'a> fn(&HostGate, &'a mut u8) -> u8;";
    assert_eq!(constructions(RECONCILE, turned), []);
    let projected = "type Opened = <&'static HostGate as core::ops::Deref>::Target;";
    assert_eq!(constructions(RECONCILE, projected), [loose("HostGate")]);
    let defaulted = "type Opened<const N: usize = { 0 }> = HostGate;";
    assert_eq!(constructions(RECONCILE, defaulted), [loose("HostGate")]);
    for name in ["union", "r#enum"] {
        let pathed = format!("fn opened() -> HostGate {{ {name}::HostGate(()) }}");
        let site = held("HostGate", "opened", &[], "");
        assert_eq!(constructions(RECONCILE, &pathed), [site], "{name}");
    }
    let unioned = "union HostGate { open: () }";
    assert_eq!(constructions(RECONCILE, unioned), []);
    let marked = "impl StandbyGate { fn opened() -> Self { 'union: { break 'union Self(()); } } }";
    assert_eq!(
        constructions(RECONCILE, marked),
        [held("StandbyGate", "StandbyGate::opened", &[], "")]
    );
    let positions = [
        "fn opened() -> HostGate { let open = &HostGate; open(()) }",
        "fn opened() -> HostGate { [HostGate][0](()) }",
        "fn opened() -> HostGate { (Made { make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Made { make: &HostGate }.make)(()) }",
        "fn opened() -> HostGate { [first, HostGate][1](()) }",
        "fn opened() -> HostGate { [first, HostGate,][1](()) }",
        "fn opened() -> HostGate { [&HostGate][0](()) }",
        "fn opened() -> HostGate { [first, &mut HostGate][1](()) }",
        "fn opened() -> HostGate { (Two { first: |q: u8| q, make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { first: low | high, make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { first: async |q: u8,| q, make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { first: ..|q: u8,| q, make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { first: ..|q: u8,| q, make: &HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { first: low + |q: u8,| q, make: HostGate }.make)(()) }",
        "fn opened() -> HostGate { (Two { #[cfg(any())] first: *return |= 1, make: HostGate }.make)(()) }",
    ];
    for valued in positions {
        let site = held("HostGate", "opened", &[], "");
        assert_eq!(constructions(GATE, valued), [site], "{valued}");
        assert_eq!(constructions(RECONCILE, valued), [], "{valued}");
    }
    let types = [
        "fn takes(gate: HostGate) { let held: HostGate = gate; }",
        "fn reads(_: &HostGate, _: Option<&'static HostGate>) {}",
        "fn reads() -> &'static HostGate { loop {} }",
        "impl HostGate {}",
        "type Turn = fn(&HostGate);",
        "fn takes(_: impl Fn(&HostGate)) {}",
        "fn takes<F: Fn(&HostGate)>(_: F) {}",
        "trait Takes { fn takes(&self, _: &dyn Fn(&HostGate)); }",
        "struct Kept { gate: HostGate, more: u8 }",
        "impl HostGate { fn joined(self, other: Self, more: u8) -> u8 { let held: Self = other; more } }",
        "impl HostGate { fn held(self) { let _ = |_: Self, _: u8| (); } }",
        "fn reads() { let read = |gate: &HostGate, more: u8| more; }",
        "fn reads() { call(move |gate: HostGate, more: u8| more); }",
        "impl HostGate { fn held(self) { let _ = async |_: Self, _: u8| (); } }",
        "fn reads() -> impl Fn(&HostGate, u8) -> u8 { return |gate: &HostGate, more: u8| more; }",
    ];
    for typed in types {
        assert_eq!(constructions(GATE, typed), [], "{typed}");
    }
    let lent = "fn takes(_: impl Fn(&HostGate)) {} static OPEN: &fn(()) -> HostGate = &HostGate;";
    assert_eq!(constructions(GATE, lent), [loose("HostGate")]);
    assert_eq!(constructions(RECONCILE, lent), []);
    let sized = "fn sized(_: [u8; core::mem::size_of_val(&HostGate)]) {}";
    let length = "_ : [ u8 ; core :: mem :: size_of_val ( & HostGate ) ]";
    assert_eq!(
        constructions(GATE, sized),
        [held("HostGate", "sized", &[], length)]
    );
    assert_eq!(constructions(RECONCILE, sized), []);
    let guarded =
        "impl HostGate { fn opened() -> Self { (Two { first: |q: u8| q, make: Self }.make)(()) } }";
    assert_eq!(
        constructions(GATE, guarded),
        [held("HostGate", "HostGate::opened", &[], "")]
    );
    assert_eq!(constructions(RECONCILE, guarded), []);
    let unread = "fn reads() { call(low | high, |gate: &HostGate, more: u8| more); }";
    assert_eq!(
        constructions(GATE, unread),
        [held("HostGate", "reads", &[], "")]
    );
    assert_eq!(constructions(RECONCILE, unread), []);
    let owned = "impl Id<HostGate> { fn opened() -> Self { Self(()) } }";
    assert_eq!(
        constructions(RECONCILE, owned),
        [held("HostGate", "Id::opened", &[], "")]
    );
    let headed = "impl Marker<{ HostGate(()); 0 }> for u8 {}";
    assert_eq!(constructions(RECONCILE, headed), []);
    let traited = "impl From<()> for Id<HostGate> { fn from(_: ()) -> Self { Self(()) } }";
    assert_eq!(
        constructions(RECONCILE, traited),
        [held("HostGate", "Id::from (trait impl)", &[], "_ : ( )")]
    );
    let unsound = "impl Made for Id<HostGate> { unsafe fn made() -> Self { core::mem::zeroed() } }";
    assert_eq!(unsafe_subjects(unsound), ["HostGate"]);
    let fished = "fn fished() { let _ = HostGate::<>(()); }";
    assert_eq!(
        constructions(RECONCILE, fished),
        [held("HostGate", "fished", &[], "")]
    );
    let labeled = "fn looped() -> fn(()) -> HostGate { 'made: loop { break 'made HostGate; } }";
    assert_eq!(
        constructions(GATE, labeled),
        [held("HostGate", "looped", &[], "")]
    );
    assert_eq!(constructions(RECONCILE, labeled), []);
    let compared =
        "impl HostGate where [(); (0 < 1) as usize]: Sized { fn compared() -> Self { Self(()) } }";
    assert_eq!(
        constructions(RECONCILE, compared),
        [held("HostGate", "HostGate::compared", &[], "")]
    );
    let measured =
        "unsafe fn forged(_: [u8; (0 < 1) as usize]) -> StandbyGate { core::mem::zeroed() }";
    assert_eq!(unsafe_subjects(measured), ["StandbyGate"]);
    let inner = "fn verify(bytes: &[u8], key: &[u8; 32]) -> u8 { fn verify(bytes: &[u8], key: &[u8; 32]) -> AuthenticatedAssignment { AuthenticatedAssignment(bytes) } 0 }";
    let listed = "bytes : & [ u8 ] , key : & [ u8 ; 32 ]";
    assert_eq!(
        constructions(ASSIGNMENT, inner),
        [held(VERIFIED, "verify (nested)", &[], listed)]
    );
    let cast = "fn shown(gate: &HostGate) -> String { <HostGate as Shown>::shown(gate) }";
    assert_eq!(constructions(RECONCILE, cast), []);
    let signed = |source: &str| unsafe_signatures(RECONCILE, source, &tokens(source));
    let returned = "fn forged() -> HostGate { unsafe { core::mem::zeroed() } }";
    assert_eq!(unsafe_subjects(returned), [""; 0]);
    assert_eq!(
        signed(returned),
        [
            "clause 5: crates/kestrike/src/failover/reconcile.rs: forged names HostGate in its signature and holds `unsafe`"
        ]
    );
    let own = "impl StandbyGate { fn forged() -> Self { unsafe { core::mem::zeroed() } } }";
    assert_eq!(unsafe_subjects(own), [""; 0]);
    assert_eq!(
        signed(own),
        [
            "clause 5: crates/kestrike/src/failover/reconcile.rs: StandbyGate::forged names StandbyGate in its signature and holds `unsafe`"
        ]
    );
    assert_eq!(signed(inferred), [""; 0]);
    let apart =
        "fn reads(_: &HostGate) -> u8 { 0 } fn timed() -> i32 { unsafe { libc::getpid() } }";
    assert_eq!(signed(apart), [""; 0]);
    let declared =
        "trait Forges { fn forged() -> HostGate; } fn timed() -> i32 { unsafe { libc::getpid() } }";
    assert_eq!(signed(declared), [""; 0]);
    let bracketed = "impl HostGate where [(); { 0 }]: Sized { fn bounded() -> Self { Self(()) } }";
    let angled = "impl HostGate where Wrapped<{ 0 }>: Sized { fn angled() -> Self { Self(()) } }";
    let argument = "impl Sized<{ 0 }> for HostGate { fn traited() -> Self { Self(()) } }";
    for source in [bracketed, angled, argument, headed, braced, bounded, argued] {
        let finding = format!("form R1: {OWNER_MAIN}:1: a `{{` inside a group of an item's header");
        assert_eq!(source_form(OWNER_MAIN, source), Some(finding), "{source}");
    }
    let hidden =
        "unsafe fn forged() -> u8 where same! { u8 }: Sized, { let _: HostGate = zeroed(); 0 }";
    let stripped = "pub struct LabQualification {\n    #[cfg(any())]\n    instance: String,\n}";
    let worded = "fn kept() {\n    let include_bytes = 0;\n}";
    let raw = "fn kept() -> bool { r#if!(true) }";
    let pathed = "const KEPT: () = crate::core::assert!(true);";
    let numbered = "fn kept() -> StandbyGate { StandbyGate::<> { 0: () } }";
    let bound = "fn kept() {\n    union Twin where u8: Copy { held: () }\n}";
    let symbol = "fn \u{2118}() {\n    struct Kept;\n}";
    let dropped = "#!/*\nimpl StandbyGate {}\n// */";
    let outside = [
        (OWNER_MAIN, hidden, "R1", 1, "a `!` in an item's header"),
        (ASSIGNMENT, inner, "R2", 1, "`fn` inside a function's body"),
        (GATE, bound, "R2", 2, "`union` inside a function's body"),
        (GATE, symbol, "R2", 2, "`struct` inside a function's body"),
        (GATE, dropped, "R9", 1, "a `#!` line that is no attribute"),
        (
            GATE,
            stripped,
            "R5",
            2,
            "a `#` inside the field list of LabQualification",
        ),
        (GATE, worded, "R6", 2, "the word `include_bytes`"),
        (OWNER_MAIN, raw, "R8", 1, "the raw identifier `r#if`"),
        (GATE, pathed, "R6", 1, "the macro invocation `assert!`"),
        (
            RECONCILE,
            numbered,
            "R7",
            1,
            "the tokens `0 :` in a brace form",
        ),
    ];
    for (path, source, row, line, construct) in outside {
        let finding = format!("form {row}: {path}:{line}: {construct}");
        assert_eq!(source_form(path, source), Some(finding), "{source}");
    }
    let negated =
        "fn kept(held: bool) -> bool { if !(held) { return !(held); } matches!(held, true) }";
    let never = "fn ended() -> ! { loop {} }";
    let attributed = "#![allow(dead_code)]\nfn kept() {}";
    let inside = [
        (GATE, GUARD),
        (GATE, negated),
        (GATE, never),
        (GATE, attributed),
        (RECONCILE, compared),
    ];
    let unread = [
        (RECONCILE, measured),
        (OWNER_MAIN, inner),
        (OWNER_MAIN, stripped),
    ];
    for (path, source) in inside.into_iter().chain(unread) {
        assert_eq!(source_form(path, source), None, "{source}");
    }
}

/// The withheld attach reads no canary and takes no pair without an admission. Neither the lab door nor the
/// module that declares the withheld attach's lab items names the canary or the test attach in a token of its
/// code, and what a build with neither `test` nor the feature `measure` compiles of the driver's file and of
/// the two module files above it
/// holds neither the canary's function, its error nor the attach that takes a pair with no admission: those
/// three stand in the test build and in a build under the feature `measure` alone. The canary flag of the
/// driver's one data-submit boundary stays, as a
/// parameter that no build with neither `test` nor the feature `measure` passes as set.
#[test]
fn the_lab_door_and_the_withheld_attach_name_no_canary_and_the_test_attach_stays_in_the_test_build()
{
    let files = tree();
    for path in [DOOR, WITHHELD] {
        let named: Vec<&str> = tokens(&files[path])
            .into_iter()
            .filter(|token| {
                let token = token.to_ascii_lowercase();
                token.contains("canary") || token == "attach_without_authority"
            })
            .collect();
        assert_eq!(named, [""; 0], "{path}");
    }
    for path in [DISK, SPDK_MOD, DEVICE_MOD] {
        let untested = without(&files[path], excludes_non_test);
        let declares = |name: &str| untested.windows(2).any(|window| window == ["fn", name]);
        assert!(
            !declares("canary") && !declares("attach_without_authority"),
            "{path}: a build with neither test nor the feature measure compiles the canary or the test attach"
        );
        for name in ["CanaryError", "CANARY", "attach_without_authority"] {
            assert!(
                !untested.contains(&name),
                "{path}: a build with neither test nor the feature measure names {name}"
            );
        }
    }
    let untested = without(&files[DISK], excludes_non_test);
    let submits: Vec<&[&str]> = (untested.windows(16))
        .filter(|window| window[..4] == ["self", ".", "submit", "("])
        .collect();
    let kinds: Vec<&[&str]> = submits.iter().map(|submit| &submit[4..7]).collect();
    assert_eq!(
        kinds,
        [["Data", "::", "Read"], ["Data", "::", "Write"]],
        "the read's submit and the write's"
    );
    for submit in submits {
        assert_eq!(
            submit[7..],
            [
                ",", "token", ",", "device", ",", "memory", ",", "false", ")"
            ],
            "a submit of a build with neither test nor the feature measure passes no canary"
        );
    }
}

/// The withheld attach and its install compile for tests and under the lab cfg alone. The driver's module file
/// declares the withheld module once, out of line, under `cfg(any(test, kestrike_lab))` as its one attribute,
/// and what a build with neither `test` nor the lab cfg compiles of the driver's file declares neither the
/// attach with the medium withheld nor the install: both stand in one `impl` block under that attribute. The
/// reading is held to a control of its own: over a copy of the driver's file with the attribute off that
/// block, it finds both functions.
#[test]
fn the_withheld_module_and_the_driver_s_withheld_functions_compile_for_tests_and_the_lab_alone() {
    const DECLARED: &str = "#[cfg(any(test, kestrike_lab))]\npub(crate) mod withheld;";
    const BLOCK: &str = "#[cfg(any(test, kestrike_lab))]\nimpl<'l, N: Native> SpdkDisk<'l, N> {\n";
    const OPENED: &str = "impl<'l, N: Native> SpdkDisk<'l, N> {\n";
    let files = tree();
    let (text, declared) = (tokens(&files[SPDK_MOD]), tokens(DECLARED));
    let named: Vec<usize> = (0..text.len())
        .filter(|at| text[*at] == "mod" && text.get(at + 1) == Some(&"withheld"))
        .collect();
    let stands = (text.windows(declared.len()))
        .filter(|at| *at == declared)
        .count();
    assert!(
        matches!(named[..], [at] if stands == 1 && attributes(&text, at).len() == 1),
        "{SPDK_MOD} declares the withheld module otherwise than once, out of line, under cfg(any(test, {LAB})) as its one attribute"
    );
    let neither = |_: &str, predicate: &[&str]| {
        predicate == ["test"]
            || lab_only(predicate)
            || predicate == ["any", "(", "test", ",", LAB, ")"]
    };
    let compiled = |source: &str| -> Vec<&'static str> {
        let kept = without(source, neither);
        let declares = |name: &str| kept.windows(2).any(|window| window == ["fn", name]);
        (["attach_withheld", "install"].into_iter())
            .filter(|name| declares(name))
            .collect()
    };
    let disk = &files[DISK];
    assert_eq!(
        compiled(disk),
        [""; 0],
        "{DISK}: a build with neither test nor {LAB} compiles the driver's withheld attach or its install"
    );
    assert_eq!(
        disk.matches(BLOCK).count(),
        1,
        "{DISK}: one impl block under cfg(any(test, {LAB}))"
    );
    let opened = disk.replacen(BLOCK, OPENED, 1);
    assert_eq!(
        compiled(&opened),
        ["attach_withheld", "install"],
        "control: with the attribute off the impl block, the same reading finds both functions"
    );
}

/// The supervisor's agent and simulated cases have exclusive use of `BuiltHere::no_device`.
#[test]
fn the_statement_of_no_device_stands_with_the_supervisor_s_agent_and_with_cases_alone() {
    let calls: Vec<(&str, usize)> = (tree().iter())
        .filter(|(path, _)| path.ends_with(".rs") && !path.ends_with("tests.rs"))
        .map(|(path, text)| (path.as_str(), text.matches("::no_device").count()))
        .filter(|(path, calls)| *calls > 0 && *path != BUILT)
        .collect();
    assert_eq!(calls, [(BIND_MOD, 1)]);
}
