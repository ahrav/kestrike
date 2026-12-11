//! `run` judges the ordering figure's invariant row on a run's evidence.

pub const NAME: &str = "chaos-judge-figure";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use crate::chaos_judges::ordering::Figure;
    crate::chaos_judges::tool::run(NAME, top, args, &mut Figure::default())
}
