//! The rules govern barrier scans of AArch64 executables. [`judge`] derives each site's verdict solely
//! from the extents record and the declared sites. The declaration is the rules' only file input, and
//! the rules run in the calling process. On failure, a rule returns a [`Refusal`] naming the input, a
//! [`Fault`] with the tool's statement, or, for [`judge`], a [`Malformed`].

mod declaration;
mod elf;
mod extent;
mod judge;
mod refusal;
#[cfg(test)]
mod rules_tests;
#[cfg(test)]
pub(crate) mod test_support;
mod words;

pub use declaration::{DECLARATION_REFUSAL, Site, declared, load_declaration};
pub use elf::{
    EM_AARCH64, ET_DYN, ET_EXEC, Function, Header, SHF_EXECINSTR, SHT_PROGBITS, SHT_SYMTAB,
    STT_FUNC, functions, sections,
};
pub use extent::{hex, site_extent};
pub use judge::{
    ADDRESS, CREDITED, Class, Judgment, LIMITS, MISSING, Malformed, REFUSED, SHA256, judge,
    judge_site,
};
pub use refusal::{End, Fault, Refusal};
pub use words::{
    DMB_BASE, DMB_MASK, DMB_OPTIONS, Order, RELEASE, SUFFICIENT, call_offset, decode, sufficient,
    word_value,
};
