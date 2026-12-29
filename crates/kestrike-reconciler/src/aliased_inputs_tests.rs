use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::config::{GuardError, load, load_unguarded};
use crate::fixture::Scratch;
use crate::state::{LockedState, StateError};
use crate::status::{JSON, SEALED};

fn configured(scratch: &Scratch, edit: impl FnOnce(&mut serde_json::Value, &Path)) -> PathBuf {
    let state = scratch.path().join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    scratch.config(|config| edit(config, &state))
}

fn refusal(field: &str, state: &Path) -> String {
    format!(
        "configuration field {field:?}: its file stands in the state directory {} or is reached through it, which \
         the service writes",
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
    let service = load(&path).expect("each input passes its own checks");
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("directory", &state));
}

/// One load passes the guard once. A link that named a key file in the state directory at the load names one
/// outside it at the first comparison, which refuses it by the load's walk. A second comparison of the same
/// service has no walk of the load left, and a service that `verdict`'s loader made never had one: each is
/// refused, where a comparison of the paths as they stand would pass. A new load of the same paths passes.
#[test]
fn a_service_with_no_walk_of_its_load_left_does_not_pass_the_guard() {
    const SPENT: &str =
        "the service holds no walk of its inputs from its load: load the configuration again";
    let scratch = Scratch::new("aliased-spent");
    let link = scratch.path().join("key.link");
    let path = configured(&scratch, |config, _| config["status_key"] = json!(link));
    let state = scratch.path().join("state");
    let outside = scratch.path().join("status.key");
    fs::copy(&outside, state.join(SEALED)).unwrap();
    symlink(state.join(SEALED), &link).unwrap();
    let service = load(&path).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&outside, &link).unwrap();
    let locked = LockedState::open(&state).unwrap();
    let first = service.outside(&locked).unwrap_err();
    assert_eq!(first.to_string(), refusal("status_key", &state));
    assert_eq!(service.outside(&locked).unwrap_err().to_string(), SPENT);
    let unguarded = load_unguarded(&path).unwrap();
    assert_eq!(unguarded.outside(&locked).unwrap_err().to_string(), SPENT);
    load(&path).unwrap().outside(&locked).unwrap();
}

/// A bind mount of a name the service writes puts that entry's file at the input's path, and a hard link does
/// the same with no mount: the walk of the path passes no state directory, and the first publish replaces the
/// entry. The guard compares each input's file with the entry at each written name. The key file's other name
/// is replaced by a file of its own behind the load, so only the load's file is the entry there.
#[test]
fn an_input_that_is_the_file_at_a_name_the_service_writes_is_refused() {
    let scratch = Scratch::new("aliased-file");
    let path = configured(&scratch, |_, _| {});
    let state = scratch.path().join("state");
    let locked = LockedState::open(&state).unwrap();
    load(&path).unwrap().outside(&locked).unwrap();

    fs::hard_link(scratch.path().join("directory.json"), state.join(JSON)).unwrap();
    let refused = load(&path).unwrap().outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("directory", &state));
    fs::remove_file(state.join(JSON)).unwrap();

    let key = scratch.path().join("status.key");
    fs::hard_link(&key, state.join(".status.sealed.staged")).unwrap();
    let service = load(&path).unwrap();
    let bytes = fs::read(&key).unwrap();
    fs::remove_file(&key).unwrap();
    fs::write(&key, bytes).unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));
}

/// A conversion of the watermark moves its file to `watermark.displaced` and exchanges that name with
/// `watermark`, so the entry at that name is one the service writes. An input that is a hard link to the
/// entry there is refused with the line of an input in the state directory, and the same inputs pass once
/// the name holds no entry.
#[test]
fn an_input_that_is_the_file_at_the_watermark_s_displaced_name_is_refused() {
    let scratch = Scratch::new("aliased-displaced");
    let path = configured(&scratch, |_, _| {});
    let state = scratch.path().join("state");
    let locked = LockedState::open(&state).unwrap();
    let displaced = state.join("watermark.displaced");
    fs::hard_link(scratch.path().join("directory.json"), &displaced).unwrap();
    let guarded = || {
        let service = load(&path).expect("each input passes its own checks");
        service.outside(&locked).map_err(|error| error.to_string())
    };
    assert_eq!(guarded(), Err(refusal("directory", &state)));
    fs::remove_file(&displaced).unwrap();
    assert_eq!(guarded(), Ok(()), "control: no entry at the displaced name");
}

/// The path reaches the directory file by `..` from the state directory, so the only lookup the walk makes in
/// that directory is of `..`. The load reads the file, and the guard refuses the path.
#[test]
fn an_input_whose_path_takes_the_parent_of_the_state_directory_from_inside_it_is_refused() {
    let scratch = Scratch::new("aliased-parent");
    let path = configured(&scratch, |config, state| {
        config["directory"] = json!(state.join("..").join("directory.json"));
    });
    let state = scratch.path().join("state");
    let service = load(&path).expect("the path resolves to the directory file");
    let locked = LockedState::open(&state).unwrap();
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

/// Each of the three inputs is reached through a link that names a file in the state directory at the load
/// and a file outside it behind the load. The guard refuses it by the load's walk.
#[test]
fn a_link_that_named_a_file_in_the_state_directory_at_the_load_is_refused_behind_its_new_target() {
    for (field, name) in [
        (None, "config.json"),
        (Some("directory"), "directory.json"),
        (Some("status_key"), "status.key"),
    ] {
        let scratch = Scratch::new("aliased-load");
        let link = scratch.path().join("moved.link");
        let written = configured(&scratch, |config, _| {
            if let Some(field) = field {
                config[field] = json!(link);
            }
        });
        let state = scratch.path().join("state");
        let outside = scratch.path().join(name);
        fs::copy(&outside, state.join(SEALED)).unwrap();
        symlink(state.join(SEALED), &link).unwrap();
        let path = if field.is_some() { &written } else { &link };
        let service = load(path).expect("the link resolves to the input");
        fs::remove_file(&link).unwrap();
        symlink(&outside, &link).unwrap();
        let locked = LockedState::open(&state).unwrap();
        let refused = service.outside(&locked).unwrap_err();
        let line = match field {
            Some(field) => refusal(field, &state),
            None => format!(
                "configuration file: it stands in the state directory {} or is reached through it, which the \
                 service writes",
                state.display()
            ),
        };
        assert_eq!(refused.to_string(), line, "{name}");
    }
}

#[test]
fn a_link_that_names_a_file_in_the_state_directory_behind_the_load_is_refused_by_the_guard_s_walk()
{
    for (field, name) in [
        (None, "config.json"),
        (Some("directory"), "directory.json"),
        (Some("status_key"), "status.key"),
    ] {
        let scratch = Scratch::new("aliased-guard");
        let link = scratch.path().join("moved.link");
        let written = configured(&scratch, |config, _| {
            if let Some(field) = field {
                config[field] = json!(link);
            }
        });
        let state = scratch.path().join("state");
        let outside = scratch.path().join(name);
        symlink(&outside, &link).unwrap();
        let path = if field.is_some() { &written } else { &link };
        let service = load(path).expect("the link resolves to the input");
        fs::copy(&outside, state.join(SEALED)).unwrap();
        fs::remove_file(&link).unwrap();
        symlink(state.join(SEALED), &link).unwrap();
        let locked = LockedState::open(&state).unwrap();
        let refused = service.outside(&locked).unwrap_err();
        let line = match field {
            Some(field) => refusal(field, &state),
            None => format!(
                "configuration file: it stands in the state directory {} or is reached through it, which the \
                 service writes",
                state.display()
            ),
        };
        assert_eq!(refused.to_string(), line, "{name}");
    }
}

/// The load found the status key file in the state directory, and the directory file is removed behind the
/// load, so the guard's own walk of that path fails. The guard compares the load's walks first and refuses
/// the key file as an input in the state directory.
#[test]
fn an_input_the_load_found_in_the_state_directory_is_refused_as_such_where_a_later_walk_fails() {
    let scratch = Scratch::new("aliased-first");
    let path = configured(&scratch, |config, state| {
        config["status_key"] = json!(state.join(SEALED));
    });
    let state = scratch.path().join("state");
    fs::rename(scratch.path().join("status.key"), state.join(SEALED)).unwrap();
    let service = load(&path).unwrap();
    fs::remove_file(scratch.path().join("directory.json")).unwrap();
    let locked = LockedState::open(&state).unwrap();
    let refused = service.outside(&locked).unwrap_err();
    assert_eq!(refused.to_string(), refusal("status_key", &state));
}

/// `/proc/self/root` names the process's root, so the path reaches the configuration file through two links
/// of procfs. Such a link can name an object and no path, which no walk can compare with the state directory,
/// so the load of `init` and `run` refuses the path by name.
#[test]
fn the_load_of_init_and_run_refuses_a_path_that_passes_a_link_of_procfs() {
    let scratch = Scratch::new("aliased-procfs");
    let path = configured(&scratch, |_, _| {});
    let through = Path::new("/proc/self/root").join(path.strip_prefix("/").unwrap());
    assert_eq!(fs::read(&through).unwrap(), fs::read(&path).unwrap());
    let refused = load(&through).err().expect("the load refuses the path");
    assert_eq!(
        refused.to_string(),
        "configuration file: the path passes a symbolic link of procfs, which can name an object and no path"
    );
}

#[test]
fn the_load_of_init_and_run_refuses_a_directory_or_a_status_key_path_through_a_link_of_procfs_by_that_path()
 {
    let inputs = [
        ("directory", "directory.json", "directory file"),
        ("status_key", "status.key", "status key file"),
    ];
    for (field, name, label) in inputs {
        let scratch = Scratch::new("aliased-procfs-input");
        let file = scratch.path().join(name);
        let through = Path::new("/proc/self/root").join(file.strip_prefix("/").unwrap());
        let path = configured(&scratch, |config, _| config[field] = json!(through));
        assert_eq!(fs::read(&through).unwrap(), fs::read(&file).unwrap());
        let refused = load(&path).err().expect("the load refuses the input");
        assert_eq!(
            refused.to_string(),
            format!(
                "{label}: {}: the path passes a symbolic link of procfs, which can name an object and no path",
                through.display()
            ),
            "{field}"
        );
        assert!(load_unguarded(&path).is_ok(), "{field}");
    }
}

/// `verdict` opens no state directory, so its load opens each input as the kernel resolves the path: a path
/// through `/proc/self/root`, and an unlinked configuration file that only a descriptor's link under
/// `/proc/self/fd` still names.
#[test]
fn the_load_of_verdict_opens_an_input_behind_a_link_of_procfs_as_the_kernel_does() {
    let scratch = Scratch::new("aliased-unguarded");
    let path = configured(&scratch, |_, _| {});
    let through = Path::new("/proc/self/root").join(path.strip_prefix("/").unwrap());
    assert!(load_unguarded(&through).is_ok());
    let held = fs::File::open(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let named = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    assert!(load_unguarded(&named).is_ok());
    assert!(load_unguarded(&path).is_err());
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
/// configuration path, the load's input label, the input path for directory and status key files, and the
/// kernel's error.
#[test]
fn a_walk_that_fails_behind_the_lock_reads_as_the_load_s_refusal_behind_the_configuration_s_path() {
    for (name, words, named) in [
        ("config.json", "configuration file", false),
        ("directory.json", "directory file", true),
        ("status.key", "status key file", true),
    ] {
        let scratch = Scratch::new("aliased-lookup");
        let path = configured(&scratch, |_, _| {});
        let service = load(&path).unwrap();
        let file = scratch.path().join(name);
        fs::remove_file(&file).unwrap();
        let locked = LockedState::open(&scratch.path().join("state")).unwrap();
        let refused = service.outside(&locked).unwrap_err();
        let label = match named {
            true => format!("{words}: {}", file.display()),
            false => words.to_owned(),
        };
        let line = format!(
            "{}: {label}: No such file or directory (os error 2)",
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

#[test]
fn an_input_that_a_link_at_a_name_the_service_writes_resolves_to_is_refused_and_the_link_stands() {
    let names = [
        "watermark",
        "watermark.tmp",
        JSON,
        SEALED,
        ".status.json.staged",
        ".status.sealed.staged",
    ];
    let inputs = [
        (None, "config.json"),
        (Some("directory"), "directory.json"),
        (Some("status_key"), "status.key"),
    ];
    for name in names {
        for (field, input) in inputs {
            for relative in [false, true] {
                let scratch = Scratch::new("aliased-link");
                let path = configured(&scratch, |_, _| {});
                let state = scratch.path().join("state");
                let target = match relative {
                    true => Path::new("..").join(input),
                    false => scratch.path().join(input),
                };
                symlink(&target, state.join(name)).unwrap();
                let locked = LockedState::open(&state).unwrap();
                let refused = load(&path).unwrap().outside(&locked).unwrap_err();
                let line = match field {
                    Some(field) => refusal(field, &state),
                    None => format!(
                        "configuration file: it stands in the state directory {} or is reached through it, \
                         which the service writes",
                        state.display()
                    ),
                };
                assert_eq!(refused.to_string(), line, "{name} -> {target:?}");
                assert_eq!(fs::read_link(state.join(name)).unwrap(), target, "{name}");
            }
        }
    }
}

#[test]
fn a_link_at_a_written_name_with_no_target_passes_and_a_loop_of_links_is_a_state_error_that_names_the_entry()
 {
    let scratch = Scratch::new("aliased-loop");
    let path = configured(&scratch, |_, _| {});
    let state = scratch.path().join("state");
    symlink(scratch.path().join("absent"), state.join(JSON)).unwrap();
    let locked = LockedState::open(&state).unwrap();
    load(&path).unwrap().outside(&locked).unwrap();
    fs::remove_file(state.join(JSON)).unwrap();
    symlink(SEALED, state.join(JSON)).unwrap();
    symlink(JSON, state.join(SEALED)).unwrap();
    let refused = load(&path).unwrap().outside(&locked).unwrap_err();
    let GuardError::State(StateError::Entry(name, error)) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        (name.as_str(), error.raw_os_error()),
        ("status.json", Some(libc::ELOOP))
    );
    assert_eq!(
        refused.to_string(),
        "the entry `status.json` could not be compared with the input files: Too many levels of symbolic links \
         (os error 40)"
    );
    for name in [JSON, SEALED] {
        let entry = fs::symlink_metadata(state.join(name)).unwrap();
        assert!(entry.file_type().is_symlink(), "{name}");
    }
}
