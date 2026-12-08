//! `run` judges one scenario row of the ordering family on a run's evidence.

pub const NAME: &str = "chaos-judge-ordering-validity";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::ordering::Validity;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Validity)
}
