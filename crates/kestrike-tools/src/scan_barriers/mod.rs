//! The rules govern barrier scans of AArch64 executables. [`judge`] derives each site's verdict solely
//! from the extents record and the declared sites. File inputs include the declaration and the
//! selected executable; the build identity queries Git for the revision. A rule returns a [`Refusal`], a
//! [`Fault`] with the tool's statement, or, for [`judge`], a [`Malformed`].

mod artifact;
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
#[cfg(test)]
pub(crate) mod test_support;
mod words;

pub use artifact::{artifact, select};
pub use declaration::{DECLARATION_REFUSAL, Site, declared, load_declaration};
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
pub use words::{
    DMB_BASE, DMB_MASK, DMB_OPTIONS, Order, RELEASE, SUFFICIENT, call_offset, decode, sufficient,
    word_value,
};
