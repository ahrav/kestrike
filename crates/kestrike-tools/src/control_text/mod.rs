//! Test ids select module scopes by the declarations reachable from one root: a
//! package's library root, its binary root, the root of one integration
//! target, or the root of a target at another file of `src`. The tools crate's
//! build script declares that crate's tool modules and cases, and `generated` reads them by the
//! script's rule.
//!
//! A lookup reads one target through one selected root. It holds a closed list of forms
//! that it reads as the build reads them, and it refuses a form outside the list: a file or a
//! module on the way that it cannot read with the file's path, and a declaration that it
//! cannot read by refusing the cited name for its target. It takes no neighbouring file, no
//! other spelling and no other declaration in its place.
//!
//! The receipt verifier reads every
//! citation by such a lookup: a holder from the one root of its target, a
//! target that a committed list or the entry of the citing lane places, and the library of a
//! lane that runs one crate's library. A
//! holder's root is the library file that its crate's manifest selects for a holder at its
//! crate's library, and the target's own root for a holder at another target: a binary's
//! root, the root of an integration target, or a file directly in `src`. A cited name of a
//! checker's job that no holder and no list places is a case of the checker's declaration,
//! which lists it: it has no root to be read from, no test function is asked for it, and a
//! `kani` control alone is read from the library of the package that declaration
//! names. A citation of any other job that none of them places is refused. The census of the
//! atomic sites, whose refusals the admission takes, reads a surface's witness by the same
//! placement and lookup, and the check of an inventory's required tests asks a lookup
//! from the library whether a build of the lane declares each.
//!
//! A lookup reads each file without its interpreter line, which the compiler discards
//! ahead of its lexer: the line is blank ahead of every mask, so it opens no comment and no
//! literal and holds no attribute.
//!
//! What a lookup refuses, by the two ways of the paragraph above. With the file's
//! path: a source with a carriage return and no line feed behind it; a source in which the
//! compiler reads an `r` ahead of a quote into the token ahead of it, as into the suffix of a
//! literal, and the reader's mask does not, also where the file's own `cfg` leaves it out of the
//! build; a root and a module file that resolve outside the checkout, by a `#[path]`
//! attribute or by a link at the file's own place; a module with no path
//! attribute for which both of its default files stand; a module on the way that the
//! lookup's build declares twice, and the last module of an id that it declares twice where one
//! declaration gives no scope, for an absent file or for a header that the walk counts and
//! does not read; a module or a scope on the way
//! whose attributes the lookup's build cannot weigh; a module on the way that opens with an inner
//! `path` attribute; a walk past its bounds of depth, of
//! states or of bytes, and a lookup that takes its reader past the bound on the source it
//! retains over its walks; an including file of a tools package whose package holds no
//! regular file `build.rs` at its top, or that a root of another package reaches; such a file
//! whose include names its macros with no path, as the list of `src/tools` does and the
//! list of `tests` does not, where its code holds one of those names at another place than a
//! call of the list, or `macro_use` or `macro_escape`, or a glob in a `use` of its own scope;
//! the including file of a list by `::core` that another root declares as a module;
//! a sibling file that a root includes at a scope the lookup takes
//! and that the reader cannot take as the build does, which is one it cannot read,
//! one whose delimiters do not close within it, one that opens with an inner attribute,
//! one that ends in a line comment with no
//! line feed, and one with such an `r`; and, with the root's path, an include by another path
//! than `::core::include!`, by a file name that holds a backslash, or in a root that gives the name
//! `core` to another crate, and an include of a sibling file that stands under an outer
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
//! A lookup leaves an include as written, and reads no item through it, where the
//! include stands in a module's file or in the root of an integration target, which no
//! splice reads, where it stands inside an inline module and the masked code of its sibling
//! file holds the token `mod`, where it stands inside another delimiter than the brace of
//! an inline module, where its sibling leaves a block comment open at its end, where it stands in
//! the place of an expression, which gives
//! the scope no item, and where it is written otherwise than `include!("<name>");` at its
//! line's start behind an optional `::`, `core::` or `std::`, with no `/` in the file name. A test
//! that such a file alone declares is refused as one that its target does not declare. Where one
//! build of a lane declares the test and another holds such an include in the scope where the test
//! or a module on its way is missing, no text of the one answers for the lane. A build that gets the
//! test from any other macro call counts as one that lacks it. An
//! include inside an inline module is read only where the lookup's walk selects that
//! module: in a module that the build leaves out, or that the cited name's way does not
//! enter, the sibling is not opened and refuses nothing.
//!
//! A lookup reads a crate of the edition 2021 or a later one, in whose build no dependency and no
//! library of the package has the name `core`, and checks neither: an earlier edition reads `cr"` as
//! a name and a plain string and `::core` as a module of the root, and such a crate takes the name
//! `::core`. A case of the receipt verifier's rooting holds the packages of this checkout to it.

#[cfg(test)]
pub(crate) mod built_tests;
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
pub(crate) use generated::{attributed, spliced, starts_item};
#[cfg(target_os = "linux")]
pub(crate) use items::live_text;
pub(crate) use items::{body_opens_inner, listed_name};
pub use reader::Reader;
pub(crate) use roots::{Root, Siblings, lexed, placed_root, root_in_checkout, source_root};
pub(crate) use walk::{Declared, Input, gated_listing_walk};
pub use walk::{Gate, Start};

pub(crate) fn name_of(written: &str) -> String {
    cfg::name_of(written)
}

pub(crate) fn word_of(name: &str) -> &str {
    cfg::word_of(name)
}
