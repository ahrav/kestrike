//! The score's write: through a new staging file beside the target, renamed over it, with mode 0666
//! less the umask; a write that fails leaves no staging file.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use std::io::Write;

use super::{
    Creation, Staging, UNANNOUNCED, conclude, mask_of, publish, publish_staged, publish_with,
    staging_with, umask as read_umask,
};
use crate::paths::tests::{Scratch, names_in};
use crate::text::Text;

/// `umask` reads the calling thread's mask from its status file as bytes, since the `Name:` line
/// holds the thread's name as the kernel keeps it, which need be no UTF-8.
fn umask() -> u32 {
    let status = fs::read("/proc/thread-self/status").expect("the status reads");
    let value = status
        .split(|byte| *byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Umask:"))
        .expect("a Umask line");
    let value = std::str::from_utf8(value).expect("an octal umask");
    u32::from_str_radix(value.trim(), 8).expect("an octal umask")
}

/// The mask is read from a status whose `Name:` line holds a byte that is no UTF-8; a status without
/// a `Umask:` line, and one whose value is no octal number, name no umask.
#[test]
fn the_umask_line_is_read_from_a_status_whose_name_is_no_utf_8() {
    let status = b"Name:\tkestrike-tools\xc3\nUmask:\t0027\nState:\tR (running)\n";
    assert_eq!(mask_of(status).expect("the mask reads"), 0o027);
    for status in [
        &b"Name:\tkestrike-tools\xff\nState:\tR (running)\n"[..],
        b"Name:\tx\nUmask:\t00\xff7\n",
        b"Name:\tx\nUmask:\t0089\n",
    ] {
        assert_eq!(
            mask_of(status).expect_err("no umask").to_string(),
            "it names no umask"
        );
    }
}

fn staged(dir: &std::path::Path) -> usize {
    fs::read_dir(dir)
        .expect("lists")
        .filter(|entry| {
            entry
                .as_ref()
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .starts_with(".score.json.")
        })
        .count()
}

/// A link at the score's path is replaced and its target stays; the score takes mode 0666 less the
/// umask, and no staging file stays.
#[test]
fn a_score_replaces_a_link_and_takes_its_mode() {
    let scratch = Scratch::new("publish");
    let (target, elsewhere) = (scratch.0.join("score.json"), scratch.0.join("elsewhere"));
    fs::write(&elsewhere, "kept\n").expect("written");
    symlink(&elsewhere, &target).expect("linked");
    publish(&target, "{}\n", read_umask().expect("the mask reads")).expect("the score is written");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "{}\n");
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept\n");
    let mode = fs::symlink_metadata(&target)
        .expect("stats")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o666 & !umask());
    assert_eq!(staged(&scratch.0), 0);
}

/// A file published with a creation mode takes the permission bits of any file created there with that
/// mode, as `elsewhere` and `beside` are, whether the kernel applies the umask or the directory's default
/// ACL, and replaces a link at its path while the link's target stays.
#[test]
fn a_file_published_with_a_creation_mode_takes_the_bits_of_a_file_created_beside_it() {
    let scratch = Scratch::new("publish-mode");
    let (target, elsewhere) = (scratch.0.join("report.json"), scratch.0.join("elsewhere"));
    fs::write(&elsewhere, "kept\n").expect("written");
    symlink(&elsewhere, &target).expect("linked");
    publish_with(&target, "{}\n", Creation::Mode(0o666)).expect("the report is written");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "{}\n");
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept\n");
    let status = fs::symlink_metadata(&target).expect("stats");
    assert!(status.is_file());
    let control = fs::metadata(&elsewhere)
        .expect("stats")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(status.permissions().mode() & 0o777, control);
    let leftover = fs::read_dir(&scratch.0)
        .expect("lists")
        .filter(|entry| {
            let name = entry.as_ref().expect("an entry").file_name();
            name.to_string_lossy().starts_with(".report.json.")
        })
        .count();
    assert_eq!(leftover, 0);
    let (narrow, beside) = (scratch.0.join("narrow.json"), scratch.0.join("beside"));
    {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o640)
            .open(&beside)
            .expect("the control is made");
    }
    publish_with(&narrow, "{}\n", Creation::Mode(0o640)).expect("the file is written");
    let mode =
        |path: &std::path::Path| fs::metadata(path).expect("stats").permissions().mode() & 0o777;
    assert_eq!(
        mode(&narrow),
        mode(&beside),
        "the mode, not 0666, is created"
    );
}

/// The publishing thread holds a mask of its own under which a score takes another mode than under
/// the mask of the thread that starts it, whatever that mask is.
#[test]
fn a_score_takes_the_publishing_thread_s_mask() {
    let scratch = Scratch::new("publish");
    let target = scratch.0.join("score.json");
    let starting = 0o666 & !umask();
    let own: u32 = if starting == 0o600 { 0o027 } else { 0o077 };
    let mode = std::thread::spawn(move || {
        // SAFETY: on success, `unshare(CLONE_FS)` gives the calling thread a private filesystem
        // context.
        let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
        assert_eq!(
            unshared, 0,
            "the thread takes a filesystem context of its own"
        );
        // SAFETY: `umask` sets the mask of the private context unshared above.
        unsafe { libc::umask(own) };
        publish(&target, "{}\n", read_umask().expect("the mask reads"))
            .expect("the score is written");
        fs::symlink_metadata(&target)
            .expect("stats")
            .permissions()
            .mode()
            & 0o777
    })
    .join()
    .expect("the thread ends");
    assert_eq!(mode, 0o666 & !own);
    assert_ne!(
        mode, starting,
        "the starting thread's mask gives another mode"
    );
}

/// A thread whose name ends in the first byte of a two-byte character has a status file that is no
/// UTF-8, and the mask is read from it: the reader's value is the one the test's own byte reader
/// gives. The case names a thread of its own and no thread of the test harness.
#[test]
fn the_umask_is_read_on_a_thread_whose_name_is_no_utf_8() {
    std::thread::spawn(|| {
        let name = b"kestrike-tool\xc3\0";
        // SAFETY: `PR_SET_NAME` reads a NUL-terminated name of at most 16 bytes through the pointer,
        // which refers to a live array, and names the calling thread alone.
        let named = unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
        assert_eq!(named, 0, "{}", std::io::Error::last_os_error());
        let status = fs::read("/proc/thread-self/status").expect("the status reads");
        assert!(
            std::str::from_utf8(&status).is_err(),
            "the status holds the name's bytes"
        );
        assert_eq!(read_umask().expect("the mask reads"), umask());
    })
    .join()
    .expect("the thread ends");
}

/// A staging name that is taken, by a regular file or by a link, is left as it is, and the next name
/// drawn takes the staging file.
#[test]
fn a_taken_staging_name_is_left_as_it_is() {
    let scratch = Scratch::new("publish-taken");
    let target = scratch.0.join("score.json");
    let elsewhere = scratch.0.join("elsewhere");
    fs::write(&elsewhere, "outside\n").expect("written");
    fs::write(scratch.0.join(".score.json.aaaaaaaa"), "taken\n").expect("written");
    symlink(&elsewhere, scratch.0.join(".score.json.bbbbbbbb")).expect("linked");
    let mut names = b"abc".iter().copied();
    let (path, mut file) = staging_with(&target, 0o600, "", |letters| {
        letters.fill(names.next().expect("three names are drawn at most"));
        Ok(())
    })
    .expect("a free name is found");
    assert_eq!(path, scratch.0.join(".score.json.cccccccc"));
    file.write_all(b"staged\n").expect("written");
    assert_eq!(
        fs::read_to_string(scratch.0.join(".score.json.aaaaaaaa")).expect("reads"),
        "taken\n"
    );
    let link = scratch.0.join(".score.json.bbbbbbbb");
    assert!(
        fs::symlink_metadata(&link)
            .expect("stats")
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "outside\n");
    assert_eq!(fs::read_to_string(&path).expect("reads"), "staged\n");
}

/// A directory at the score's path fails the write, which leaves the directory and no staging file.
#[test]
fn a_score_that_cannot_be_renamed_leaves_no_staging_file() {
    let scratch = Scratch::new("publish-blocked");
    let target = scratch.0.join("score.json");
    fs::create_dir(&target).expect("made");
    let error = publish(&target, "{}\n", 0o022).expect_err("a directory takes no score");
    assert!(error.to_string().contains("score.json"), "{error}");
    assert!(target.is_dir());
    assert_eq!(staged(&scratch.0), 0);
}

/// `publish` creates `target` and `target/plants` as the kernel creates a directory of mode 0777 there:
/// each takes the mode bits of a control directory that `create_dir_all` makes at the same depth of a
/// second scratch directory, on a thread whose own umask is 027. `publish` stages the score in
/// `target/plants` and replaces the score there on a second call. `publish_with` returns an error when
/// the parent directory is missing.
#[test]
fn a_score_s_missing_directories_are_made_at_the_publish() {
    let (scratch, control) = (
        Scratch::new("publish-made"),
        Scratch::new("publish-control"),
    );
    let plants = scratch.0.join("target/plants");
    let target = plants.join("score.json");
    let beside = control.0.join("target/plants");
    let (published, made) = (target.clone(), beside.clone());
    std::thread::spawn(move || {
        // SAFETY: on success, `unshare(CLONE_FS)` gives the calling thread a private filesystem
        // context.
        let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
        assert_eq!(
            unshared, 0,
            "the thread takes a filesystem context of its own"
        );
        // SAFETY: `umask` sets the mask of the private context unshared above.
        unsafe { libc::umask(0o027) };
        publish(&published, "{}\n", 0o022).expect("the score is written");
        fs::create_dir_all(&made).expect("the control directories are made");
    })
    .join()
    .expect("the thread ends");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "{}\n");
    assert_eq!(names_in(&plants), ["score.json"]);
    assert_eq!(names_in(&scratch.0), ["target"]);
    let mode = |path: &std::path::Path| {
        let status = fs::symlink_metadata(path).expect("stats");
        assert!(status.is_dir(), "{}", path.display());
        status.permissions().mode() & 0o7777
    };
    assert_eq!(
        mode(&scratch.0.join("target")),
        mode(&control.0.join("target"))
    );
    assert_eq!(mode(&plants), mode(&beside));
    publish(&target, "[]\n", 0o022).expect("the score is replaced");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "[]\n");
    assert_eq!(names_in(&plants), ["score.json"]);
    let absent = scratch.0.join("absent/report.json");
    publish_with(&absent, "{}\n", Creation::Mode(0o666)).expect_err("no directory stands");
    assert_eq!(names_in(&scratch.0), ["target"]);
}

/// If a regular file occupies `target` or `target/plants`, `publish` reports the score's parent
/// directory with the operating system's error, and the file keeps its bytes.
#[test]
fn a_file_where_a_directory_of_the_score_belongs_fails_the_publish() {
    let scratch = Scratch::new("publish-file");
    let rows = [
        ("target", "Not a directory (os error 20)"),
        ("target/plants", "File exists (os error 17)"),
    ];
    for (taken, why) in rows {
        let taken = scratch.0.join(taken);
        fs::create_dir_all(taken.parent().expect("a directory")).expect("made");
        fs::write(&taken, "a file\n").expect("written");
        let plants = scratch.0.join("target/plants");
        let error =
            publish(&plants.join("score.json"), "{}\n", 0o022).expect_err("a file is no directory");
        assert_eq!(
            error.to_string(),
            format!("{}: {why}", Text::from_os(plants.as_os_str()))
        );
        assert_eq!(fs::read_to_string(&taken).expect("reads"), "a file\n");
        fs::remove_file(&taken).expect("removed");
    }
    assert_eq!(names_in(&scratch.0), ["target"]);
    assert!(names_in(&scratch.0.join("target")).is_empty());
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(libc::EPIPE))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `publish` renames the staging file over the target before `conclude` writes the score lines to
/// standard output.
#[test]
fn a_refused_write_of_the_score_s_lines_exits_120_and_keeps_the_score() {
    let scratch = Scratch::new("announce");
    let target = scratch.0.join("score.json");
    let mut err = Vec::new();
    let code = conclude(
        "h",
        &target,
        &[],
        "{}\n",
        |target, bytes| publish(target, bytes, 0o022),
        &mut Refusing,
        &mut err,
    );
    assert_eq!(code, UNANNOUNCED);
    assert_eq!(fs::read_to_string(&target).expect("reads"), "{}\n");
    assert!(err.is_empty());
}

/// A staging with a suffix, an exact mode and a time writes a new file under a name that ends in the
/// suffix, gives the published file the mode as it stands, its group and other write bits included
/// whatever the umask, and its set-user-id bit, which a write by a user without `CAP_FSETID` clears, and
/// gives the time as its modification and access time; it replaces a link at the target while the link's
/// target stays.
#[test]
fn a_staged_file_takes_its_suffix_its_exact_mode_and_its_time() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("publish-staged");
    let (target, elsewhere) = (scratch.0.join("f.rs"), scratch.0.join("elsewhere"));
    fs::write(&elsewhere, "kept\n").expect("written");
    symlink(&elsewhere, &target).expect("linked");
    let later: i128 = 1_900_000_000_123_456_789;
    let published = target.clone();
    std::thread::spawn(move || {
        // SAFETY: on success, `unshare(CLONE_FS)` gives the calling thread a private filesystem
        // context.
        let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
        assert_eq!(
            unshared, 0,
            "the thread takes a filesystem context of its own"
        );
        // SAFETY: `umask` sets the mask of the private context unshared above.
        unsafe { libc::umask(0o077) };
        let staging = Staging::new(Creation::Exact(0o4766))
            .suffix(".weaken")
            .modified(later);
        publish_staged(&published, b"planted\n", staging).expect("the file is written");
    })
    .join()
    .expect("the thread ends");
    let status = fs::symlink_metadata(&target).expect("stats");
    assert!(status.is_file());
    assert_eq!(status.permissions().mode() & 0o7777, 0o4766);
    let at = |seconds: i64, nanoseconds: i64| {
        i128::from(seconds) * 1_000_000_000 + i128::from(nanoseconds)
    };
    assert_eq!(at(status.mtime(), status.mtime_nsec()), later);
    assert_eq!(at(status.atime(), status.atime_nsec()), later);
    assert_eq!(fs::read_to_string(&target).expect("reads"), "planted\n");
    assert_eq!(fs::read_to_string(&elsewhere).expect("reads"), "kept\n");
    let mut names = b"ab".iter().copied();
    fs::write(scratch.0.join(".g.rs.aaaaaaaa.weaken"), "taken\n").expect("written");
    let (path, _) = staging_with(&scratch.0.join("g.rs"), 0o600, ".weaken", |letters| {
        letters.fill(names.next().expect("two names are drawn at most"));
        Ok(())
    })
    .expect("a free name is found");
    assert_eq!(path, scratch.0.join(".g.rs.bbbbbbbb.weaken"));
    let left: Vec<String> = fs::read_dir(&scratch.0)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with(".f.rs."))
        .collect();
    assert_eq!(
        left,
        Vec::<String>::new(),
        "no staging file of the write stays"
    );
}

/// `publish_staged` calls the gate after writing all staged bytes. If the gate fails before calling
/// `rename`, `publish_staged` preserves the target, removes the staging file, and returns the gate's
/// error. If the gate returns `Ok(())` before calling `rename`, `publish_staged` preserves the target,
/// removes the staging file, and returns its own error. The gate's `rename` replaces the target before
/// the gate returns. If the gate fails after `rename`, `publish_staged` returns the gate's error and the
/// target holds the new bytes. `renamed()` is `true` for that last error alone.
#[test]
fn a_gate_runs_the_rename_once_the_staging_file_is_whole() {
    let scratch = Scratch::new("publish-gate");
    let target = scratch.0.join("report.json");
    fs::write(&target, "before\n").expect("written");
    let staged_text = || -> Vec<String> {
        names_in(&scratch.0)
            .into_iter()
            .filter(|name| name.ends_with(".weaken"))
            .map(|name| fs::read_to_string(scratch.0.join(name)).expect("reads"))
            .collect()
    };
    let refused = |_: &mut dyn FnMut() -> std::io::Result<()>| {
        assert_eq!(staged_text(), ["after\n"], "the staging file is whole");
        Err(std::io::Error::other("signal 15"))
    };
    let staging = Staging::new(Creation::Masked(0o022))
        .suffix(".weaken")
        .gate(&refused);
    let error = publish_staged(&target, b"after\n", staging).expect_err("the gate refuses");
    assert!(error.to_string().contains("signal 15"), "{error}");
    assert!(!error.renamed());
    assert_eq!(fs::read_to_string(&target).expect("reads"), "before\n");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    let skipped = |_: &mut dyn FnMut() -> std::io::Result<()>| Ok(());
    let staging = Staging::new(Creation::Masked(0o022))
        .suffix(".weaken")
        .gate(&skipped);
    let error = publish_staged(&target, b"after\n", staging).expect_err("the rename never ran");
    assert!(
        error
            .to_string()
            .contains("the gate returned success without a successful rename"),
        "{error}"
    );
    assert!(!error.renamed());
    assert_eq!(fs::read_to_string(&target).expect("reads"), "before\n");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    let passed = |rename: &mut dyn FnMut() -> std::io::Result<()>| {
        assert_eq!(staged_text(), ["after\n"], "the staging file is whole");
        assert_eq!(fs::read_to_string(&target).expect("reads"), "before\n");
        rename()?;
        assert_eq!(fs::read_to_string(&target).expect("reads"), "after\n");
        assert_eq!(names_in(&scratch.0), ["report.json"]);
        Ok(())
    };
    let staging = Staging::new(Creation::Masked(0o022))
        .suffix(".weaken")
        .gate(&passed);
    publish_staged(&target, b"after\n", staging).expect("the gate passes");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "after\n");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    let late = |rename: &mut dyn FnMut() -> std::io::Result<()>| {
        rename()?;
        assert_eq!(fs::read_to_string(&target).expect("reads"), "later\n");
        Err(std::io::Error::other("after the rename"))
    };
    let staging = Staging::new(Creation::Masked(0o022))
        .suffix(".weaken")
        .gate(&late);
    let error = publish_staged(&target, b"later\n", staging).expect_err("the gate fails late");
    assert!(error.to_string().contains("after the rename"), "{error}");
    assert!(error.renamed());
    assert_eq!(fs::read_to_string(&target).expect("reads"), "later\n");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    let blocked = Scratch::new("publish-gate-blocked");
    let taken = blocked.0.join("report.json");
    fs::create_dir(&taken).expect("made");
    for swallows in [false, true] {
        let tried = std::cell::Cell::new(false);
        let failing = |rename: &mut dyn FnMut() -> std::io::Result<()>| {
            let renamed = rename();
            tried.set(renamed.is_err());
            if swallows { Ok(()) } else { renamed }
        };
        let staging = Staging::new(Creation::Masked(0o022))
            .suffix(".weaken")
            .gate(&failing);
        let error = publish_staged(&taken, b"blocked\n", staging).expect_err("a directory stands");
        assert!(tried.get(), "the gate's rename ran and failed");
        assert!(!error.renamed(), "{swallows}: {error}");
        assert_eq!(
            error
                .to_string()
                .contains("the gate returned success without a successful rename"),
            swallows,
            "{error}"
        );
        assert!(taken.is_dir());
        assert_eq!(names_in(&blocked.0), ["report.json"]);
    }
}
