//! The configuration names its three paths apart and `config::load` checks each alone. These cases place an input
//! file in the state directory under a name the service writes there, and read what `init` and a tick's publish
//! leave of it.

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::config::{ConfigError, load};
use crate::fixture::Scratch;
use crate::state::State;
use crate::status::{JSON, SEALED, publish};

/// The fixture configuration with its state directory made, mode 0700, and `edit` applied.
fn configured(scratch: &Scratch, edit: impl FnOnce(&mut serde_json::Value, &Path)) -> PathBuf {
    let state = scratch.path().join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    scratch.config(|config| edit(config, &state))
}

/// A directory file at `status.json` and a status key file at `status.sealed` of the state directory pass `load`.
/// The first publish then replaces both, and the next `load` refuses the directory file by its format.
#[test]
fn a_publish_replaces_the_directory_file_and_the_key_file_that_stand_under_its_names() {
    let scratch = Scratch::new("aliased-publish");
    let path = configured(&scratch, |config, state| {
        config["directory"] = json!(state.join(JSON));
        config["status_key"] = json!(state.join(SEALED));
    });
    let state = scratch.path().join("state");
    fs::rename(scratch.path().join("directory.json"), state.join(JSON)).unwrap();
    fs::rename(scratch.path().join("status.key"), state.join(SEALED)).unwrap();
    let inputs = || {
        (
            fs::read(state.join(JSON)).unwrap(),
            fs::read(state.join(SEALED)).unwrap(),
        )
    };
    let before = inputs();
    assert!(load(&path).is_ok(), "the aliased paths pass every check");

    let handle = File::open(&state).unwrap();
    publish(&handle, &json!({ "format": 3 }), Some(b"sealed status")).unwrap();

    let after = inputs();
    assert_ne!(
        after.0, before.0,
        "the directory file is the status document"
    );
    assert_eq!(
        after.1, b"sealed status",
        "the key file is the sealed status"
    );
    assert!(matches!(load(&path), Err(ConfigError::Directory(_))));
}

/// A status key file at `watermark.tmp` of an otherwise empty state directory passes `load`, and `init` records the
/// watermark through that name: `init` returns `Ok` and the key file is gone.
#[test]
fn init_takes_the_key_file_that_stands_under_the_staged_watermark_s_name() {
    let scratch = Scratch::new("aliased-init");
    let path = configured(&scratch, |config, state| {
        config["status_key"] = json!(state.join("watermark.tmp"));
    });
    let state = scratch.path().join("state");
    let key = state.join("watermark.tmp");
    fs::rename(scratch.path().join("status.key"), &key).unwrap();
    let service = load(&path).unwrap();

    State::create(service.state()).unwrap().init().unwrap();

    assert!(!key.exists(), "the key file is gone");
    assert!(matches!(load(&path), Err(ConfigError::StatusKey(_))));
}
