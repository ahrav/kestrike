//! `run` judges the required-event invariant row on a reach run's evidence.

pub const NAME: &str = "chaos-judge-reach";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::reach::Reach;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Reach)
}
