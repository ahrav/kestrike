//! The host stop controller's cases reach the [`crate::restart`] helpers `expect_child`,
//! `started_again` and `unclaimed` through this module.

use std::fs;

use super::listing_top;
use crate::host_stop_support::Scratch;
use crate::restart::{TOKEN, claimed};
pub(crate) use crate::restart::{expect_child, started_again, unclaimed};

/// A directory with no token names no child, and neither does a missing one; a directory with the
/// token names a child once, and the token is gone after it. An entry at the token's name that
/// cannot be removed as a file, here a directory, panics.
#[test]
fn a_directory_names_a_child_once_and_only_with_the_parents_token() {
    let scratch = Scratch::new("token");
    let place = scratch.0.clone().into_os_string();
    assert_eq!(claimed(place.clone()), None, "no token stands");
    let missing = scratch.0.join("missing").into_os_string();
    assert_eq!(claimed(missing), None, "no directory stands");
    expect_child(&scratch.0);
    assert!(unclaimed(&scratch.0));
    assert_eq!(claimed(place.clone()), Some(scratch.0.clone()));
    assert!(!unclaimed(&scratch.0));
    assert_eq!(listing_top(&scratch.0), Vec::<String>::new());
    assert_eq!(claimed(place.clone()), None, "the token names one start");
    fs::create_dir(scratch.0.join(TOKEN)).expect("a directory takes the token's name");
    let payload = std::panic::catch_unwind(|| claimed(place)).expect_err("the entry stays");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.contains("stands and cannot be removed"),
        "{message}"
    );
}
