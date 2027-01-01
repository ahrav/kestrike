//! The kind of a refused mappings path on the public start's own path, over the scripted stages: each state a start refuses its mappings in is matched as a value, beside the sentence that states it.
//!
//! The cases make each state in a directory of their own or over the scripted host, and write each kind and each sentence out here.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::Ordering;

use super::super::config::{ConfigError, MappingsKind, MappingsRefusal};
use super::super::runtime::{Runtime, StartError};
use super::{BIND_WRITES, Bound, Scripted};
use crate::bind::fixture::Live;

/// The refusal of a start that was refused as the configuration's own under its mappings: the kind and the sentence a caller holds.
fn refusal(started: Result<Runtime, StartError>) -> MappingsRefusal {
    match started.err() {
        Some(StartError::Config(ConfigError::Mappings(refusal))) => refusal,
        other => panic!("refused as the mappings': {other:?}"),
    }
}

/// A directory that holds no `mappings` file and a file of other text are two states of a refused path, and each is refused under a kind of its own: the first as `Unread`, a file that cannot be read, and the second as `Format`, a file that reads and is no inventory of a format this build reads. Both sentences end with the program that writes the file, so a caller that holds the sentence alone tells the two apart by its words.
///
/// The case rejects a start that names one kind for both states, and one that names either state by the other's kind.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_directory_with_no_file_and_a_file_of_other_text_are_refused_under_two_kinds() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("kinds-read");
    let scene = Scripted::new();
    let empty = bound.root.join("empty");
    // The rule of owner judges the directory's mode and the file's ahead of the file's text, so the case sets each behind its creation, where the process's umask no longer applies.
    std::fs::create_dir(&empty).expect("the case's own directory");
    let private = std::fs::set_permissions(&empty, Permissions::from_mode(0o700));
    private.expect("the case's own directory");
    let file = empty.join("mappings");
    let mut config = bound.config();
    config.mappings = file.clone();
    // The system's own words for a file that is not there, read by the case's own open of it.
    let no_file = std::fs::File::open(&file).expect_err("the directory holds no file");
    let absent = refusal(scene.public(config.clone()).0);
    assert_eq!(
        absent.kind(),
        MappingsKind::Unread,
        "a directory with no file"
    );
    assert_eq!(
        absent.sentence(),
        format!("{file:?}: the file cannot be read: {no_file}; {BIND_WRITES}")
    );
    std::fs::write(&file, "no inventory\n").expect("the case's own file");
    let closed = std::fs::set_permissions(&file, Permissions::from_mode(0o600));
    closed.expect("the case's own file");
    let other_text = refusal(scene.public(config).0);
    assert_eq!(
        other_text.kind(),
        MappingsKind::Format,
        "a file of other text"
    );
    assert_eq!(
        other_text.sentence(),
        format!("{file:?}: the file holds no line of a format this build reads; {BIND_WRITES}")
    );
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
}
