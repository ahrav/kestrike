//! An ordinary week of the supervisor's two files, over the record it opens and writes.

use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::soak::week::{Ballast, week};

fn say(what: &str, at: &str, text: impl std::fmt::Debug) {
    println!("ROW|{what}|{at}|{text:?}");
}

/// One opening of the record at `state`, one line into it and one open line, each with its answer.
fn wrote(what: &str, at: &str, state: &Path) {
    let volume = VolumeId::new("vol-0a").unwrap();
    let first = Incarnation::new(1).unwrap();
    match Record::open(state, volume) {
        Ok(Some(mut record)) => {
            let line = record.line(first, 5, b"a line of the child");
            let open = record.opened(b"open volume=vol-0a incarnation=1");
            say(
                what,
                at,
                ("opened; its line, then the open file:", line, open),
            );
        }
        Ok(None) => say(what, at, "another supervisor holds it"),
        Err(error) => say(what, at, ("refused", error)),
    }
}

#[test]
fn week_supervisor_files() {
    for name in [RECORD_NAME, OPEN_NAME] {
        for damage in ["absent", "empty", "cut", "mode 0000", "mode 0644"] {
            let stage = Stage::new("week-supervisor");
            wrote(name, "a first supervisor", &stage.state);
            let path = stage.state.join(name);
            let bytes = fs::read(&path).unwrap();
            let mode = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            match damage {
                "absent" => fs::remove_file(&path).unwrap(),
                "empty" => fs::write(&path, b"").unwrap(),
                "cut" => fs::write(&path, &bytes[..bytes.len() / 2]).unwrap(),
                "mode 0000" => mode(0),
                _ => mode(0o644),
            }
            wrote(
                name,
                &format!("{damage}, the next supervisor"),
                &stage.state,
            );
        }
    }
}

#[test]
fn week_supervisor_full() {
    let Some(root) = week() else { return };
    for earlier in [false, true] {
        let state = root.join(format!("supervisor-{earlier}"));
        DirBuilder::new().mode(0o700).create(&state).unwrap();
        let what = format!("supervisor, full, an earlier one ran: {earlier}");
        if earlier {
            wrote(&what, "ahead", &state);
        }
        let ballast = Ballast::leaving(&root, 0);
        wrote(&what, "0 blocks free", &state);
        drop(ballast);
        wrote(&what, "room again", &state);
        crate::soak::week::remount(&root, true);
        wrote(&what, "read-only", &state);
        crate::soak::week::remount(&root, false);
        wrote(&what, "writable again", &state);
    }
}
