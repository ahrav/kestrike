mod count;
#[cfg(test)]
mod count_tests;
mod judge;
#[cfg(test)]
mod judge_tests;
#[cfg(test)]
mod owners;
#[cfg(test)]
mod owners_tests;
mod pairs;
#[cfg(test)]
mod pairs_tests;
#[cfg(test)]
mod record;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod refusals_tests;
#[cfg(test)]
mod window;
#[cfg(test)]
mod window_tests;

pub(super) use judge::entered;
#[cfg(not(test))]
pub(super) use judge::main;
