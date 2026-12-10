//! `run` judges one scenario row of the core family on a run's evidence.

pub const NAME: &str = "chaos-judge-validity";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::core::Validity;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Validity)
}
