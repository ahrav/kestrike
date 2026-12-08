//! `run` judges one invariant row of the core family on a run's evidence.

pub const NAME: &str = "chaos-judge-invariant";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::core::Invariant;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Invariant)
}
