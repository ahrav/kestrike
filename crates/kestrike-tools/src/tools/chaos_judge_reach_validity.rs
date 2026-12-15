//! `run` judges one scenario row of the reach family on a run's evidence.

pub const NAME: &str = "chaos-judge-reach-validity";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::reach::Validity;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Validity)
}
