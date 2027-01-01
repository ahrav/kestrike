//! What one full member of a block volume keeps on its device range: the space it occupies, the words that its pages are made of, and the word that checks each payload block. Map pages are read and replaced through their owner's store; none of these operations grants a right to use a device. Beside them stand the transport between members, `link`, and the schedule of a member's turns, `slots`.
//!
//! The local port shapes requests for an admitted attachment and encodes the member's terminal replies.

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod format;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod format_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod images;
mod layout;
#[cfg(test)]
mod layout_tests;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod link;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod map;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod serve_port;
pub mod slots;
#[cfg(test)]
mod slots_tests;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod word;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod word_tests;

pub use layout::{LayoutError, MemberLayout, Part, Step};
