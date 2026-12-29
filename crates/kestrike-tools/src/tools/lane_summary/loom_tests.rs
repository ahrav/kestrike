//! Each case fills the source tree of the recorded row `loom: no source` and asserts the ending
//! of `lane-summary report loom evidence word_model` over that tree.

use std::ffi::{CString, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::tests::ended;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::with_row;

const HEADING: &str = "### Loom word_model: selection credited\n\
                       - revision 0123456789abcdef0123456789abcdef01234567; census baseline b\n";

const MODEL: &str = "builder.preemption_bound = Some(2);\n";

fn credited() -> String {
    format!(
        "{HEADING}- loom 0.7.2, LOOM_* cleared, preemption bounds: 2 at 1 sites\n\
         - 9 listed, 7 executed, 2 ignored\n\
         - excluded fence controls: none\n\
         - covers the shimmed model only\n"
    )
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

/// `arrange` must return every directory whose permissions need restoring for row cleanup.
fn summarized(arrange: impl FnOnce(&Path) -> Vec<PathBuf>) -> Result<String, Stop> {
    with_row(
        include_str!("report_recorded.json"),
        "loom: no source",
        |row| {
            let closed = arrange(&row.dir.join("crates/kestrike/src"));
            let ended = ended(row);
            for directory in closed {
                mode(&directory, 0o700);
            }
            ended
        },
    )
}

fn root() -> bool {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let root = unsafe { libc::geteuid() } == 0;
    if root {
        println!("skipped: root passes a closed directory");
    }
    root
}

fn refused(ended: Result<String, Stop>) -> String {
    let stop = ended.expect_err("the summary ends with a refusal");
    assert_eq!(
        (stop.code, stop.stdout.as_str(), stop.named),
        (1, HEADING, true)
    );
    stop.stderr
}

#[test]
fn a_link_whose_target_cannot_be_looked_up_ends_the_summary_behind_its_heading() {
    let mut given = None;
    let ended = summarized(|src| {
        fs::write(src.join("word_model.rs"), MODEL).expect("the model is written");
        let link = src.join("long");
        symlink("a".repeat(300), &link).expect("the link is made");
        given = fs::metadata(&link)
            .err()
            .and_then(|error| error.raw_os_error());
        Vec::new()
    });
    if given != Some(libc::ENAMETOOLONG) {
        println!("skipped: the lookup of a name of 300 bytes gives {given:?}");
        return;
    }
    let reason = refused(ended);
    assert!(reason.contains("/long: "), "{reason}");
}

#[test]
fn the_module_s_file_is_read_from_a_directory_that_is_searched_and_not_listed() {
    if root() {
        return;
    }
    let ended = summarized(|src| {
        let closed = src.join("closed");
        fs::create_dir(&closed).expect("the directory is made");
        fs::write(closed.join("word_model.rs"), MODEL).expect("the model is written");
        mode(&closed, 0o311);
        let denied = fs::read_dir(&closed)
            .map(drop)
            .map_err(|error| error.kind());
        assert_eq!(denied, Err(std::io::ErrorKind::PermissionDenied));
        assert_eq!(
            fs::read_to_string(closed.join("word_model.rs"))
                .ok()
                .as_deref(),
            Some(MODEL)
        );
        vec![closed]
    });
    assert_eq!(ended, Ok(credited()));
}

#[test]
fn a_link_whose_lookup_is_denied_ends_the_walk_of_its_directory() {
    if root() {
        return;
    }
    let ended = summarized(|src| {
        let closed = src.join("closed");
        fs::create_dir(&closed).expect("the directory is made");
        fs::write(closed.join("target"), "").expect("the target is written");
        for attempt in 0..16 {
            let parent = src.join(format!("parent{attempt}"));
            fs::create_dir(&parent).expect("the directory is made");
            let link = parent.join(format!("link{attempt}"));
            let model = parent.join(format!("model{attempt}"));
            if attempt % 2 == 0 {
                symlink(closed.join("target"), &link).expect("the link is made");
                fs::create_dir(&model).expect("the directory is made");
            } else {
                fs::create_dir(&model).expect("the directory is made");
                symlink(closed.join("target"), &link).expect("the link is made");
            }
            let first = fs::read_dir(&parent).expect("the directory lists").next();
            if first.and_then(Result::ok).map(|entry| entry.path()) == Some(link) {
                fs::write(model.join("word_model.rs"), MODEL).expect("the model is written");
                mode(&closed, 0);
                return vec![closed];
            }
        }
        panic!("no listing gives a link ahead of the directory made beside it");
    });
    let reason = refused(ended);
    assert!(reason.ends_with("found 0"), "{reason}");
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
}

#[test]
fn a_source_that_is_no_utf8_ends_the_summary_ahead_of_a_fifo_in_a_later_directory() {
    let made = Arc::new(Mutex::new(None));
    let (sender, receiver) = mpsc::channel();
    let shared = Arc::clone(&made);
    std::thread::spawn(move || {
        let ended = summarized(|src| {
            for name in ["a", "b"] {
                fs::create_dir(src.join(name)).expect("the directory is made");
            }
            let listed: Vec<PathBuf> = fs::read_dir(src)
                .expect("the tree lists")
                .map(|entry| entry.expect("the tree lists").path())
                .filter(|path| path.is_dir())
                .collect();
            fs::write(listed[0].join("bad.rs"), b"\xff").expect("the source is written");
            let pipe = listed[1].join(OsString::from_vec(b"\xff.rs".to_vec()));
            fifo(&pipe);
            *shared.lock().expect("the path is kept") = Some(pipe);
            Vec::new()
        });
        let _ = sender.send(ended);
    });
    let Ok(ended) = receiver.recv_timeout(Duration::from_secs(60)) else {
        let pipe = made.lock().expect("the path is kept").clone();
        let writer = pipe.map(|pipe| {
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(pipe)
        });
        panic!("the summary did not end in 60 seconds; the FIFO's writer: {writer:?}");
    };
    let reason = refused(ended);
    assert!(reason.contains("/bad.rs: "), "{reason}");
}

#[test]
fn a_fifo_at_a_source_s_name_ends_the_summary_with_no_wait_for_a_writer() {
    let made = Arc::new(Mutex::new(None));
    let (sender, receiver) = mpsc::channel();
    let shared = Arc::clone(&made);
    std::thread::spawn(move || {
        let ended = summarized(|src| {
            let pipe = src.join("pipe.rs");
            fifo(&pipe);
            *shared.lock().expect("the path is kept") = Some(pipe);
            Vec::new()
        });
        let _ = sender.send(ended);
    });
    let Ok(ended) = receiver.recv_timeout(Duration::from_secs(20)) else {
        let pipe = made.lock().expect("the path is kept").clone();
        let writer = pipe.map(|pipe| {
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(pipe)
        });
        panic!("the summary did not end in 20 seconds; the FIFO's writer: {writer:?}");
    };
    let stop = ended.expect_err("the summary ends with a refusal");
    assert_eq!(
        (stop.code, stop.stdout.as_str(), stop.named),
        (1, "", true),
        "{stop:?}"
    );
    assert!(
        stop.stderr.ends_with("/pipe.rs: it is no regular file"),
        "{stop:?}"
    );
}

#[test]
fn a_directory_989_directories_below_the_tree_ends_the_summary_behind_its_heading() {
    let nested = |depth: usize| {
        summarized(|src| {
            fs::write(src.join("word_model.rs"), MODEL).expect("the model is written");
            let below: PathBuf = std::iter::repeat_n("d", depth).collect();
            fs::create_dir_all(src.join(below)).expect("the directories are made");
            Vec::new()
        })
    };
    assert_eq!(nested(988), Ok(credited()));
    let reason = refused(nested(989));
    assert!(
        reason.contains("more than 988 directories below"),
        "{reason}"
    );
}

#[cfg(target_os = "linux")]
const FEW: &str = "KESTRIKE_TOOLS_FEW_DESCRIPTORS";

#[cfg(target_os = "linux")]
const LIMIT: libc::rlim_t = 128;

#[cfg(target_os = "linux")]
const DEEP: usize = 300;

/// A file system chooses the order of a directory's listing, and a level counts toward the
/// descriptors a walk holds only where a later entry follows it. Each level therefore continues
/// in the directory that its own listing gives first.
#[cfg(target_os = "linux")]
fn chain(src: &Path) -> Vec<[PathBuf; 2]> {
    let mut levels = Vec::with_capacity(DEEP);
    let mut at = src.to_path_buf();
    for _ in 0..DEEP {
        let mut pair = ["d", "e"].map(|name| at.join(name));
        for directory in &pair {
            fs::create_dir(directory).expect("the directory is made");
        }
        let first = fs::read_dir(&at)
            .expect("the directory lists")
            .map(|entry| entry.expect("the directory lists").path())
            .find(|path| pair.contains(path))
            .expect("the listing holds the two directories");
        if first == pair[1] {
            pair.swap(0, 1);
        }
        at.clone_from(&pair[0]);
        levels.push(pair);
    }
    levels
}

#[cfg(target_os = "linux")]
fn followed(level: &Path) -> bool {
    let parent = level.parent().expect("a level stands in a directory");
    let last = fs::read_dir(parent).expect("the directory lists").last();
    let last = last.expect("the listing holds the level");
    last.expect("the directory lists").path() != level
}

#[cfg(target_os = "linux")]
#[test]
fn a_chain_of_directories_with_later_siblings_is_summarized() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit` that the call fills.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) };
    assert_eq!(read, 0, "the descriptor limit is read");
    if crate::restart::started_again(FEW).is_some() {
        assert_eq!(limit.rlim_cur, LIMIT, "the marked run's descriptor limit");
    }
    let ended = with_row(
        include_str!("report_recorded.json"),
        "loom: no source",
        |row| {
            let src = row.dir.join("crates/kestrike/src");
            let levels = chain(&src);
            let model = levels.last().expect("a level")[0].join("word_model.rs");
            fs::write(&model, MODEL).expect("the model is written");
            let held = levels.iter().filter(|[level, _]| followed(level)).count();
            let ended = ended(row);
            fs::remove_file(&model).expect("the model is removed");
            for pair in levels.iter().rev() {
                for directory in pair {
                    fs::remove_dir(directory).expect("the directory is removed");
                }
            }
            assert!(
                libc::rlim_t::try_from(held).is_ok_and(|held| held > LIMIT),
                "{held} of {DEEP} directories have a later sibling"
            );
            ended
        },
    );
    assert_eq!(ended, Ok(credited()));
}

#[cfg(target_os = "linux")]
#[test]
fn the_summary_walks_a_tree_deeper_than_the_descriptor_limit() {
    let mut limited = std::process::Command::new("/bin/sh");
    limited
        .args(["-c", &format!("ulimit -n {LIMIT} && exec \"$@\""), "sh"])
        .arg(std::env::current_exe().expect("the test executable's path"));
    crate::restart::rerun(
        limited,
        module_path!(),
        "a_chain_of_directories_with_later_siblings_is_summarized",
        FEW,
    );
}
