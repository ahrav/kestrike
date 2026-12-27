//! The raw driver of the class `characterization`: a run of fio on the kernel node of a Multi-Attach io2 volume, in a form that a sibling module of the hardware tests can call with its own measure's ids. The driver of the kind `io2` is private to the module `io2`, and a case of `forms_tests` holds each function here to the name and the signature of that driver's.
//!
//! The module calls the cell and the module `io2` through what they show their siblings, and no other sibling. Its files are laid over the tree of the io2 kind's start commit beside `io2`, so they call items that both trees hold with one signature. `cell_form` holds the calls that differ, in this tree's form, and `cell_form.start.rs`, which no `mod` line names, holds the same functions in that commit's form and is laid over it there.

mod admission;
mod admission_tests;
mod cell_form;
mod fio;
mod forms_tests;
mod held;
mod node;
mod reserved;
mod sums;
