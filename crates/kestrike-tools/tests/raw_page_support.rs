#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! The lines of a reading of the volume's statistics page that returned a page, for the made files of the
//! case file `measure_raw_pair.rs`, this module's one caller in the `tools` test executable. The module is
//! built on that file's targets alone and holds no case. The function stands in
//! `measure/raw_page_support.rs`, which the library's cases include as well, on every target, from
//! `src/tools/measure_raw_pair/raw_tests.rs`: a made file of either build holds one text for such a reading.

#[path = "measure/raw_page_support.rs"]
mod lines;

pub(crate) use lines::page_lines;
