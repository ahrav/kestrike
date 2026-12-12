//! The pre-push hook's self-test includes cases that call its
//! functions alone, rows that each assert one value of a ref line's plan, a guard sentence, a Git read or
//! the scan's entry, each named by the hook case whose input it reuses, and the hook's cases that start the
//! tool `pre-push-checks` over the self-test's repository.

mod admit_base;
mod cancelled;
pub(crate) mod chaos_checks;
mod comparisons;
mod exits;
pub(crate) mod file_size;
mod functions;
mod guard;
mod guarded;
mod lines;
mod main_ref;
pub(crate) mod push;
mod reads;
mod ref_lines;
#[cfg(target_os = "linux")]
mod replayed;
mod repository;
#[cfg(target_os = "linux")]
pub(crate) mod row_place;
#[cfg(target_os = "linux")]
mod row_unit;
mod scanned;
mod selected;
mod selection;
mod sent;
mod starts;
mod unread;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) mod validated;
