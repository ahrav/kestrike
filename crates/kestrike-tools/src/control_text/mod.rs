//! Test ids select module scopes by the declarations reachable from each crate root, from a
//! package's library root alone, from its binary root alone, from the root of one integration
//! target, or from the root of a target at another file of `src`. The tools crate's
//! build script declares that crate's tool modules and cases, and `generated` reads them by the
//! script's rule.
//!
//! A strict lookup reads one target through one selected root. It holds a closed list of forms
//! that it reads as the build reads them, and it refuses a form outside the list: a file or a
//! module on the way that it cannot read with the file's path, and a declaration that it
//! cannot read by refusing the cited name for its target. It takes no neighbouring file, no
//! other spelling and no other declaration in its place. The lenient walk searches more
//! widely, from each root of a package or of every package, and its answer names no exact
//! target.
//!
//! No admission of the receipt verifier rests on such an answer. The verifier reads every
//! citation by a strict lookup from one root: a holder from the one root of its target, a
//! target that a committed list or the entry of the citing lane places, and the library of a
//! lane that runs one crate's library. A
//! holder's root is the library file that its crate's manifest selects for a holder at its
//! crate's library, and the target's own root for a holder at another target: a binary's
//! root, the root of an integration target, or a file directly in `src`. A cited name of a
//! checker's job that no holder and no list places is a case of the checker's declaration,
//! which lists it: it has no root to be read from, no test function is asked for it, and a
//! `kani` control alone is read, strictly, from the library of the package that declaration
//! names. A citation of any other job that none of them places is refused. The lenient
//! walk answers two reports alone, the tool `classify-atomics` and the verifier's bulk
//! check of witness sources, and neither decides an admission.
//!
//! What a strict lookup refuses, by the two ways of the paragraph above. With the file's
//! path: a source with a carriage return and no line feed behind it; a root or a module file
//! whose interpreter line opens a comment or a literal that ends below it; a root and a
//! module file that resolve outside the checkout, by a `#[path]` attribute or by a link at
//! the file's own place; a module with
//! no path attribute for which both of its default files stand; a module on the way that the
//! lookup's build declares twice; a module or a scope on the way
//! whose attributes the lookup's build cannot weigh; a walk past its bounds of depth, of
//! states or of bytes, and a lookup that takes its reader past the bound on the source it
//! retains over its walks; an including file of a tools package whose text spells a
//! definition or an import of a macro named `include`, or whose package holds no regular
//! file `build.rs` at its top; a
//! sibling file that a root includes at a scope the lookup takes
//! and that the reader cannot take as the build does, which is one it cannot read,
//! one whose delimiters do not close within it, one that ends in a line comment with no
//! line feed, and one whose interpreter line opens a comment or a literal that ends below
//! it; and, with the root's path, an include of a sibling file that stands under an outer
//! attribute. The lookup asks for the sibling
//! of each include it would take ahead of the include's own attributes, so a sibling it
//! cannot read is refused under a `cfg` that leaves its include out of the build as well.
//! By refusing the cited name: a
//! segment that is no identifier; a function below its module's outer depth or inside a
//! macro's input; a header whose run of attributes the reader does not own whole, one
//! behind a qualifier and one above a body that opens with an inner attribute; a module
//! that one build declares twice or that stands behind a path attribute in another form
//! than the one read; and, for a target that runs its own harness, a table of cases in a
//! form the reader does not read, or one that no `main` the build compiles passes to a
//! function of the target's own.
//!
//! A strict lookup leaves an include as written, and reads no item through it, where the
//! include stands in a module's file or in the root of an integration target, which no
//! splice reads, where it stands inside an inline module and the masked code of its sibling
//! file holds the token `mod`, where it stands inside another delimiter than the brace of
//! an inline module, where its sibling leaves a block comment open at its end, where its
//! file name holds a backslash, which the lookup's pattern for an include takes and a
//! strict splice leaves, where the root's own text spells a definition or an import of a
//! macro named `include` and no outer attribute stands on the call, where the call stands
//! behind a token that neither ends an item nor opens a
//! scope, as a path qualifier that ends on the line above does, and where it is written in
//! a form that pattern does not take: a
//! call that does not open its line, a call written otherwise than `include!("<name>");`
//! behind an optional `::`, `core::` or `std::`, and a file name that holds a `/`. A test
//! that such a file alone declares is refused as one that its target does not declare. An
//! include inside an inline module is read only where the lookup's walk selects that
//! module: in a module that the build leaves out, or that the cited name's way does not
//! enter, the sibling is not opened and refuses nothing. An include of a generated module
//! list at which no item may start, as behind such a path qualifier, stays as written on
//! every walk and lists no module.

mod cases;
mod cfg;
#[cfg(test)]
mod cfg_tests;
mod declarations;
mod expected;
#[cfg(test)]
mod expected_tests;
mod generated;
#[cfg(test)]
mod item_tests;
mod items;
mod reader;
#[cfg(test)]
pub(crate) mod recorded_tests;
mod roots;
#[cfg(test)]
pub(crate) mod roots_tests;
mod walk;
#[cfg(test)]
mod walk_tests;

pub use cfg::{Formula, Refusal, cfg_formula, cfg_truth, cfg_weigh};
pub(crate) use declarations::{ATTRIBUTE, nested, outermost};
pub use expected::ExpectedPanic;
pub(crate) use expected::outer_attributes;
pub(crate) use generated::{attributed, item_starts_at, strictly_spliced};
#[cfg(target_os = "linux")]
pub(crate) use items::live_text;
pub(crate) use items::{body_opens_inner, listed_name};
pub use reader::{Reader, control_text, declares_test};
pub(crate) use roots::{Root, Siblings, in_checkout, placed_root, source_root};
pub(crate) use walk::{Declared, Input, gated_listing_walk};
pub use walk::{Gate, Scope, Start, module_scopes};

pub(crate) fn name_of(written: &str) -> String {
    cfg::name_of(written)
}

pub(crate) fn word_of(name: &str) -> &str {
    cfg::word_of(name)
}
