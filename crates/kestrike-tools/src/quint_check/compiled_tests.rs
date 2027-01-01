//! The start of a child whose output file gives no copy of its descriptor.

use std::fs::{self, File};
use std::io;

use super::start;
use crate::paths::tests::Scratch;

/// `touch` leaves a file where it runs, so the file tells whether the child was entered. The second
/// start, with the copy that the command takes, is the control.
#[test]
fn a_child_with_no_copy_of_its_output_file_is_no_start_and_the_line_names_the_file() {
    let scratch = Scratch::new("quint-compiled-start");
    let [printed, entered] = ["printed", "entered"].map(|name| scratch.0.join(name));
    let args = [entered.clone().into_os_string()];
    let refused = |_: &File| Err(io::Error::from_raw_os_error(libc::EMFILE));
    let said = start("touch".as_ref(), &args, &scratch.0, &printed, refused);
    let cause = "Too many open files (os error 24)";
    let wanted = format!("touch did not start: {}: {cause}", printed.display());
    assert_eq!((said, entered.exists()), (Err(wanted), false));

    fs::remove_file(&printed).expect("the output file is made ahead of its copy");
    let started = start(
        "touch".as_ref(),
        &args,
        &scratch.0,
        &printed,
        File::try_clone,
    );
    assert_eq!((started, entered.exists()), (Ok(()), true));
}
