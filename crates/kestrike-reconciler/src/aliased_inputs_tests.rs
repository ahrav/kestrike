use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::config::load;
use crate::fixture::Scratch;
use crate::state::LockedState;
use crate::status::{JSON, SEALED};

fn configured(scratch: &Scratch, edit: impl FnOnce(&mut serde_json::Value, &Path)) -> PathBuf {
    let state = scratch.path().join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    scratch.config(|config| edit(config, &state))
}

fn refusal(field: &str, state: &Path) -> String {
    format!(
        "configuration field {field:?}: its file stands in the state directory {}, which the service writes",
        state.display()
    )
}

#[test]
fn a_directory_file_and_a_key_file_under_the_names_a_publish_replaces_are_refused() {
    let scratch = Scratch::new("aliased-publish");
    let link = scratch.path().join("link.json");
    let path = configured(&scratch, |config, state| {
        config["directory"] = json!(link);
        config["status_key"] = json!(state.join(SEALED));
    });
    let state = scratch.path().join("state");
    let outside = scratch.path().join("directory.json");
    symlink(&outside, &link).unwrap();
    fs::rename(scratch.path().join("status.key"), state.join(SEALED)).unwrap();
    let service = load(&path).expect("each input passes its own checks");
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));

    fs::rename(&outside, state.join(JSON)).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(state.join(JSON), &link).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("directory", &state));
}

#[test]
fn a_link_in_the_state_directory_to_a_file_outside_it_is_refused_and_stands() {
    let scratch = Scratch::new("aliased-link");
    let path = configured(&scratch, |config, state| {
        config["directory"] = json!(state.join(JSON));
    });
    let state = scratch.path().join("state");
    let outside = scratch.path().join("directory.json");
    symlink(&outside, state.join(JSON)).unwrap();
    let service = load(&path).expect("the link resolves to a valid directory file");
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("directory", &state));
    assert_eq!(fs::read_link(state.join(JSON)).unwrap(), outside);
}

#[test]
fn an_input_whose_path_passes_a_link_that_stands_in_the_state_directory_is_refused() {
    let scratch = Scratch::new("aliased-component");
    let path = configured(&scratch, |config, state| {
        config["directory"] = json!(state.join(JSON).join("directory.json"));
    });
    let state = scratch.path().join("state");
    symlink(scratch.path(), state.join(JSON)).unwrap();
    let service = load(&path).expect("the path resolves to the directory file");
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("directory", &state));
}

#[test]
fn an_input_whose_path_reaches_the_state_directory_s_link_through_a_link_outside_it_is_refused() {
    let scratch = Scratch::new("aliased-hop");
    let hop = scratch.path().join("hop");
    let path = configured(&scratch, |config, _| {
        config["status_key"] = json!(hop.join("status.key"));
    });
    let state = scratch.path().join("state");
    symlink(scratch.path(), state.join(SEALED)).unwrap();
    symlink(state.join(SEALED), &hop).unwrap();
    let service = load(&path).expect("the path resolves to the key file");
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));
}

#[test]
fn a_link_that_named_a_file_in_the_state_directory_at_the_load_is_refused_behind_its_new_target() {
    let scratch = Scratch::new("aliased-load");
    let link = scratch.path().join("key.link");
    let path = configured(&scratch, |config, _| {
        config["status_key"] = json!(link);
    });
    let state = scratch.path().join("state");
    let outside = scratch.path().join("status.key");
    fs::copy(&outside, state.join(SEALED)).unwrap();
    symlink(state.join(SEALED), &link).unwrap();
    let service = load(&path).expect("the link resolves to a key file");
    fs::remove_file(&link).unwrap();
    symlink(&outside, &link).unwrap();
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));
}

/// A file system can give a removed directory's inode number to the state directory that `init` makes behind
/// the load. The load holds each directory its walks passed open until the guard has compared it, and the
/// guard closes them: the process's descriptor table names the inputs' directory more often between the two
/// than the fixture's own handle does, and as often as that handle behind the guard.
#[test]
fn the_load_holds_the_directories_its_walks_passed_until_the_guard_has_compared_them() {
    let scratch = Scratch::new("aliased-held");
    let path = configured(&scratch, |_, _| {});
    let held = || {
        let table = fs::read_dir("/proc/self/fd").unwrap().flatten();
        let targets = table.filter_map(|descriptor| fs::read_link(descriptor.path()).ok());
        targets.filter(|target| target == scratch.path()).count()
    };
    let own = held();
    let service = load(&path).unwrap();
    assert!(held() > own, "the load holds the inputs' directory");
    let locked = LockedState::open(&scratch.path().join("state")).unwrap();
    service.outside(&locked).unwrap();
    assert_eq!(held(), own, "the guard closed the load's directories");
}

/// An input removed between the load and the lock fails the walk behind the lock. `init` and `run` print the
/// guard's refusal as it displays, so it reads as the binary prints the load's refusal of the same file: the
/// configuration file's path, the input's name in the load's words and the kernel's error.
#[test]
fn a_walk_that_fails_behind_the_lock_reads_as_the_load_s_refusal_behind_the_configuration_s_path() {
    for (name, words) in [
        ("config.json", "configuration file"),
        ("directory.json", "directory file"),
        ("status.key", "status key file"),
    ] {
        let scratch = Scratch::new("aliased-lookup");
        let path = configured(&scratch, |_, _| {});
        let service = load(&path).unwrap();
        fs::remove_file(scratch.path().join(name)).unwrap();
        let locked = LockedState::open(&scratch.path().join("state")).unwrap();
        let refused = service.outside(&locked).unwrap_err();
        let line = format!(
            "{}: {words}: No such file or directory (os error 2)",
            path.display()
        );
        assert_eq!(refused.to_string(), line, "{name}");
    }
}

#[test]
fn a_key_file_under_the_staged_watermark_s_name_is_refused_ahead_of_the_sweep_and_stays() {
    let scratch = Scratch::new("aliased-init");
    let path = configured(&scratch, |config, state| {
        config["status_key"] = json!(state.join("watermark.tmp"));
    });
    let state = scratch.path().join("state");
    let key = state.join("watermark.tmp");
    fs::rename(scratch.path().join("status.key"), &key).unwrap();
    let before = fs::read(&key).unwrap();
    let service = load(&path).unwrap();
    let locked = LockedState::create(service.state()).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));
    assert_eq!(fs::read(&key).unwrap(), before);
}
