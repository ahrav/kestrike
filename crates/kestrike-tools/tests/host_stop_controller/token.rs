use std::fs;

use super::listing_top;
use crate::host_stop_support::Scratch;
use crate::restart::{TOKEN, claimed, claimed_by, expect_child, unclaimed};

/// `claimed` returns `None` when the directory or its `TOKEN` entry is missing. When the parent PID
/// matches the token creator's PID, `claimed_by` returns the directory and consumes the token. When
/// the token creator calls `claimed`, the call returns `None` and leaves the token available for
/// its child. `claimed` panics if it cannot read the `TOKEN` entry as a file.
#[test]
fn a_directory_names_a_child_once_and_only_with_the_parents_token() {
    let scratch = Scratch::new("token");
    let place = scratch.0.clone().into_os_string();
    assert_eq!(claimed(place.clone()), None, "no token stands");
    let missing = scratch.0.join("missing").into_os_string();
    assert_eq!(claimed(missing), None, "no directory stands");
    expect_child(&scratch.0);
    assert!(unclaimed(&scratch.0));
    let own = std::process::id();
    assert_eq!(claimed(place.clone()), None, "the starter's own question");
    assert!(unclaimed(&scratch.0));
    assert_eq!(
        claimed_by(place.clone(), own),
        Some(scratch.0.clone()),
        "a child of the starter"
    );
    assert!(!unclaimed(&scratch.0));
    assert_eq!(listing_top(&scratch.0), Vec::<String>::new());
    assert_eq!(
        claimed_by(place.clone(), own),
        None,
        "the token names one start"
    );
    fs::create_dir(scratch.0.join(TOKEN)).expect("a directory takes the token's name");
    let payload = std::panic::catch_unwind(|| claimed(place)).expect_err("the entry stays");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(message.contains("stands and cannot be read"), "{message}");
}
