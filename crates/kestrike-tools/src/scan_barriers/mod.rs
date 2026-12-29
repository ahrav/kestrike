//! The rules govern barrier scans of AArch64 executables. [`judge`] derives each site's verdict solely
//! from the extents record and the declared sites. The rules read the declaration and the selected
//! executable directly. [`git_revision`], also called by [`identity`], and [`tool_version`] and
//! [`demangle`], called by [`scan`], start children. A rule that fails returns a [`Refusal`], a
//! [`Fault`] or, for [`judge`] and [`judge_site`], a [`Malformed`]. [`run`] serves the tool's commands
//! over these rules.

mod artifact;
mod children;
mod command;
mod declaration;
mod elf;
mod extent;
mod identity;
#[cfg(test)]
mod identity_tests;
mod judge;
mod refusal;
mod revision;
#[cfg(test)]
mod rules_tests;
mod scan;
#[cfg(test)]
pub(crate) mod test_support;
mod words;

pub use artifact::{artifact, select};
pub use children::{SUFFIXES, demangle, tool_version};
pub use command::run;
pub use declaration::{
    DECLARATION_REFUSAL, Site, declared, declared_in, load_declaration, read_declaration,
};
pub use elf::{
    EM_AARCH64, ET_DYN, ET_EXEC, Function, Header, SHF_EXECINSTR, SHT_PROGBITS, SHT_SYMTAB,
    STT_FUNC, functions, sections,
};
pub use extent::{hex, site_extent};
pub use identity::{identity, sha256_of};
pub use judge::{
    ADDRESS, CREDITED, Judgment, LIMITS, MISSING, Malformed, REFUSED, SHA256, judge, judge_site,
};
pub use refusal::{Class, End, Fault, Refusal};
pub use revision::git_revision;
pub use scan::{Scanned, scan, write_output};
pub use words::{
    DMB_BASE, DMB_MASK, DMB_OPTIONS, Order, RELEASE, SUFFICIENT, call_offset, decode, sufficient,
    word_value,
};
