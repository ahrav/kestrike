use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use serde_json::{Value, json};

use super::{Installed, Name, Order, Placing, Real, Step, Stopped, install};
use crate::base::Unbased;
use crate::base::tests::refusing;
use crate::check::{Change, Prior, Refused, Words};
use crate::fixture::{DIRECTORY, Scratch};
use crate::state::LockedState;
use crate::state::tests::Unforked;

type Hook = Box<dyn FnMut(&str) -> io::Result<()>>;

struct Recorded {
    calls: Vec<String>,
    files: Vec<(u64, u64)>,
    hook: Hook,
}

impl Recorded {
    fn new() -> Self {
        Self::hooked(|_| Ok(()))
    }

    fn hooked(hook: impl FnMut(&str) -> io::Result<()> + 'static) -> Self {
        let (calls, files, hook) = (Vec::new(), Vec::new(), Box::new(hook));
        Self { calls, files, hook }
    }

    fn failing(at: &'static str) -> Self {
        Self::hooked(move |call| match call == at {
            true => Err(io::Error::other("planted")),
            false => Ok(()),
        })
    }

    fn note(&mut self, call: String, file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        self.files.push((meta.dev(), meta.ino()));
        let noted = (self.hook)(&call);
        self.calls.push(call);
        noted
    }
}

impl Placing for Recorded {
    fn sync(&mut self, file: &File, step: Step) -> io::Result<()> {
        self.note(format!("sync {step:?}"), file)?;
        Real.sync(file, step)
    }

    fn sync_named(&mut self, file: &File, step: Step) -> io::Result<()> {
        self.note(format!("named {step:?}"), file)?;
        Real.sync_named(file, step)
    }

    fn link(&mut self, file: &File, directory: &File, name: &OsStr, kind: Name) -> io::Result<()> {
        self.note(format!("link {kind:?}"), file)?;
        Real.link(file, directory, name, kind)
    }

    fn rename(&mut self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.note("rename".to_owned(), directory)?;
        Real.rename(directory, from, to)
    }
}

const ORDER: [&str; 9] = [
    "sync Kept",
    "link Kept",
    "sync New",
    "sync Entries",
    "named Entries",
    "link Stage",
    "rename",
    "sync Placed",
    "named Placed",
];

fn sha256sum(path: &Path) -> String {
    let output = crate::state::tests::spawned(Command::new("sha256sum").arg(path)).unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text.split(' ').next().unwrap().to_owned()
}

fn place(path: &Path) -> (u64, u64) {
    let meta = fs::metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

struct Site {
    scratch: Scratch,
    config: PathBuf,
    configured: PathBuf,
    lock: PathBuf,
}

impl Site {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let config = scratch.config(|_| {});
        let configured = scratch.path().join("directory.json");
        let lock = scratch.write("lock", "");
        Self {
            scratch,
            config,
            configured,
            lock,
        }
    }

    fn written(&self, name: &str, edit: impl FnOnce(&mut Value)) -> PathBuf {
        let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
        edit(&mut directory);
        self.scratch.write(name, &directory.to_string())
    }

    fn candidate(&self, edit: impl FnOnce(&mut Value)) -> (PathBuf, String) {
        let path = self.written("directory.json.new", edit);
        let digest = sha256sum(&path);
        (path, digest)
    }

    fn order<'a>(&'a self, candidate: &'a Path, sha256: &'a str, words: &'a Words) -> Order<'a> {
        Order {
            config: &self.config,
            candidate,
            sha256,
            lock: &self.lock,
            directory: &self.configured,
            words,
        }
    }

    fn install(
        &self,
        candidate: &Path,
        sha256: &str,
        words: &Words,
        placing: &mut impl Placing,
    ) -> Result<Installed, Stopped> {
        let _unforked = Unforked::new();
        self.install_held(candidate, sha256, words, placing)
    }

    fn install_held(
        &self,
        candidate: &Path,
        sha256: &str,
        words: &Words,
        placing: &mut impl Placing,
    ) -> Result<Installed, Stopped> {
        install(&self.order(candidate, sha256, words), placing)
    }

    fn kept(&self, former: &Path, attempt: u32) -> PathBuf {
        let digest = sha256sum(former);
        let numbered = match attempt {
            0 => String::new(),
            _ => format!(".{attempt}"),
        };
        let name = format!("directory.json.kept.{}{numbered}", &digest[..8]);
        self.scratch.path().join(name)
    }

    fn entries(&self) -> Vec<(std::ffi::OsString, u64, Vec<u8>)> {
        let listed = fs::read_dir(self.scratch.path()).unwrap();
        let names = listed.map(|entry| entry.unwrap().file_name());
        let mut files: Vec<_> = names
            .map(|name| {
                let path = self.scratch.path().join(&name);
                let meta = fs::symlink_metadata(&path).unwrap();
                let bytes = match meta.is_file() {
                    true => fs::read(&path).unwrap(),
                    false => Vec::new(),
                };
                (name, meta.ino(), bytes)
            })
            .collect();
        files.sort();
        files
    }
}

fn raised(directory: &mut Value) {
    directory["version"] = json!(2);
    directory["zone_hold"] = json!(true);
}

fn recorded(path: &Path) -> Prior {
    Prior {
        path: path.to_owned(),
        sha256: sha256sum(path),
    }
}

fn held_elsewhere(path: &Path) -> bool {
    let probe = File::open(path).unwrap();
    matches!(probe.try_lock(), Err(fs::TryLockError::WouldBlock))
}

#[test]
fn an_install_writes_and_syncs_the_kept_copy_and_the_new_file_ahead_of_the_rename_under_both_locks()
{
    let site = Site::new("install-order");
    let (candidate, digest) = site.candidate(raised);
    let (former, next) = (
        fs::read(&site.configured).unwrap(),
        fs::read(&candidate).unwrap(),
    );
    let (kept, was) = (site.kept(&site.configured, 0), sha256sum(&site.configured));
    let before = (place(&candidate), place(&site.configured));
    let (lock, parent) = (site.lock.clone(), site.scratch.path().to_owned());
    let mut placing = Recorded::hooked(move |call| {
        assert!(
            held_elsewhere(&lock),
            "{call}: the lock file's lock is free"
        );
        assert!(
            held_elsewhere(&parent),
            "{call}: the directory's lock is free"
        );
        Ok(())
    });
    let installed = site
        .install(&candidate, &digest, &Words::default(), &mut placing)
        .unwrap();
    assert_eq!(placing.calls, ORDER);
    let (new, directory) = (place(&site.configured), place(site.scratch.path()));
    let copy = place(&kept);
    assert_eq!(
        placing.files,
        [
            copy, copy, new, directory, copy, new, directory, directory, new
        ],
        "the file each call reached, read from the entries behind the install"
    );
    assert!(
        new != before.0 && new != before.1,
        "the new file is one install wrote"
    );
    assert_eq!(fs::read(&site.configured).unwrap(), next);
    assert_eq!(fs::read(&candidate).unwrap(), next);
    assert_eq!(place(&candidate), before.0, "the candidate stays as it was");
    assert_eq!(fs::read(&kept).unwrap(), former);
    for path in [&kept, &site.configured] {
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600, "{}", path.display());
    }
    let named = installed.kept.as_ref().unwrap();
    assert_eq!(
        (named.path.as_path(), named.digest.as_str()),
        (kept.as_path(), was.as_str())
    );
    let phrases = [
        "version 1 -> 2",
        "zone_hold false -> true",
        "2 of at most 4096 hosts listed",
    ];
    assert_eq!(
        installed.checked.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    assert_eq!(
        installed.to_string(),
        format!(
            "installed as directory file {}, SHA-256 of its bytes {digest}; the former file stands as {}, \
             SHA-256 of its bytes {was}",
            site.configured.display(),
            kept.display()
        )
    );
    let unforked = Unforked::new();
    assert!(!held_elsewhere(&site.lock) && !held_elsewhere(site.scratch.path()));
    drop(unforked);
    let names: Vec<_> = site.entries().into_iter().map(|(name, ..)| name).collect();
    let kept_name = kept.file_name().unwrap().to_owned();
    let mut expected: Vec<std::ffi::OsString> = [
        "config.json",
        "directory.json",
        "directory.json.new",
        "lock",
        "status.key",
    ]
    .map(Into::into)
    .to_vec();
    expected.push(kept_name);
    expected.sort();
    assert_eq!(names, expected, "no staging name stays behind");
}

/// From its kept copy on, an install over a standing file holds four descriptors at most: its two locks, the kept copy
/// and the new file. The candidate's goes ahead of them. The limit takes hold at the copy's sync and leaves room for
/// four, so an install that keeps the candidate open beside both files ends at the new one with `EMFILE`.
///
/// `RLIMIT_NOFILE` belongs to the process, so the case runs alone in a process of this test binary.
#[test]
fn an_install_over_a_standing_file_holds_four_descriptors_at_most_from_its_kept_copy_on() {
    const ID: &str = "install::tests::an_install_over_a_standing_file_holds_four_descriptors_at_most_from_its_kept_copy_on";
    if !crate::state::tests::alone(ID) {
        return;
    }
    let site = Site::new("install-descriptors");
    let (candidate, digest) = site.candidate(raised);
    let (former, next) = (
        fs::read(&site.configured).unwrap(),
        fs::read(&candidate).unwrap(),
    );
    let kept = site.kept(&site.configured, 0);
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is writable for one `rlimit`.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    let free = [(); 4].map(|()| File::open(&site.lock).unwrap());
    let four = libc::rlimit {
        rlim_cur: libc::rlim_t::try_from(free[3].as_raw_fd()).unwrap() + 1,
        ..limit
    };
    drop(free);
    let mut placing = Recorded::hooked(move |call| {
        if call == ORDER[0] {
            // SAFETY: `four` is one initialized `rlimit`, and the lowered limit stays inside this one-case process.
            assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &four) }, 0);
        }
        Ok(())
    });
    let installed = site.install(&candidate, &digest, &Words::default(), &mut placing);
    // SAFETY: `limit` is one initialized `rlimit`.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
    assert_eq!(
        installed.map(drop).map_err(|error| error.to_string()),
        Ok(())
    );
    assert_eq!(fs::read(&site.configured).unwrap(), next);
    assert_eq!(fs::read(&kept).unwrap(), former);
}

#[test]
fn a_digest_other_than_the_candidate_s_bytes_stops_the_install_ahead_of_every_write() {
    let site = Site::new("install-digest");
    let (candidate, digest) = site.candidate(raised);
    let last = if digest.ends_with('0') { '1' } else { '0' };
    let other = format!("{}{last}", &digest[..63]);
    let before = site.entries();
    let refused = |sha256: &str, read: &str| {
        let mut placing = Recorded::new();
        let stopped = site
            .install(&candidate, sha256, &Words::default(), &mut placing)
            .unwrap_err();
        assert!(placing.calls.is_empty(), "{:?}", placing.calls);
        assert_eq!(stopped.code(), 7, "{stopped}");
        assert_eq!(
            stopped.to_string(),
            format!(
                "its bytes have SHA-256 {read}, and `--sha256` names {sha256}; nothing was put in place, so {} \
                 holds what it held",
                site.configured.display()
            )
        );
    };
    refused(&other, &digest);
    assert!(site.entries() == before, "an entry changed");
    let (changed, later) = site.candidate(|directory| {
        raised(directory);
        directory["hosts"][0]["state"] = json!("draining");
    });
    assert_eq!(changed, candidate);
    refused(&digest, &later);
}

#[test]
fn a_candidate_rewritten_behind_its_read_leaves_the_approved_bytes_at_the_configured_name() {
    let site = Site::new("install-rewritten");
    let (candidate, digest) = site.candidate(raised);
    let inode = place(&candidate);
    let rewritten = candidate.clone();
    let mut placing = Recorded::hooked(move |call| match call {
        "sync Entries" => fs::write(&rewritten, "other bytes"),
        _ => Ok(()),
    });
    let installed = site.install(&candidate, &digest, &Words::default(), &mut placing);
    assert!(installed.is_ok(), "{:?}", installed.err());
    assert_eq!(
        place(&candidate),
        inode,
        "the candidate's inode was rewritten in place"
    );
    assert_eq!(fs::read(&candidate).unwrap(), b"other bytes");
    assert_eq!(sha256sum(&site.configured), digest);
}

#[test]
fn a_configured_file_replaced_behind_the_check_is_refused_by_succession_and_stays() {
    let site = Site::new("install-replaced");
    let (candidate, digest) = site.candidate(raised);
    let words = Words::default();
    assert!(crate::check::check(&site.config, &candidate, &words).is_ok());
    site.scratch.directory(|directory| {
        directory["version"] = json!(2);
        directory["host_roles_max"] = json!(11);
    });
    let before = site.entries();
    let mut placing = Recorded::new();
    let stopped = site
        .install(&candidate, &digest, &words, &mut placing)
        .unwrap_err();
    assert!(
        matches!(
            &stopped,
            Stopped::Refused(Some(_), Refused::Succession(_, SuccessionRefusal::Version))
        ),
        "{stopped}"
    );
    assert_eq!(stopped.code(), 2);
    let text = stopped.to_string();
    let ends = format!(
        "; nothing was put in place, so {} holds what it held",
        site.configured.display()
    );
    assert!(
        text.starts_with("refused by succession (Version) over directory file ")
            && text.ends_with(&ends),
        "{text}"
    );
    assert!(placing.calls.is_empty(), "{:?}", placing.calls);
    assert!(site.entries() == before, "an entry changed");
}

#[test]
fn a_destination_other_than_the_approved_one_stops_the_install_ahead_of_the_lock() {
    let site = Site::new("install-destination");
    let (candidate, digest) = site.candidate(raised);
    let words = Words::default();
    assert!(crate::check::check(&site.config, &candidate, &words).is_ok());
    let other = site.written("other.json", |_| {});
    site.scratch
        .config(|config| config["directory"] = json!(other));
    let before = site.entries();
    let _unforked = Unforked::new();
    let holder = File::open(&site.lock).unwrap();
    holder.try_lock().unwrap();
    let mut placing = Recorded::new();
    let stopped = site
        .install_held(&candidate, &digest, &words, &mut placing)
        .unwrap_err();
    assert_eq!(stopped.code(), 2, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "the configuration names directory file {}, and `--directory` names {}; nothing was put in place",
            other.display(),
            site.configured.display()
        )
    );
    assert!(placing.calls.is_empty() && site.entries() == before);
}

#[test]
fn a_lock_that_another_open_holds_stops_the_install_and_its_release_lets_it_through() {
    let site = Site::new("install-lock");
    let (candidate, digest) = site.candidate(raised);
    let words = Words::default();
    let before = site.entries();
    for held in [site.lock.clone(), site.scratch.path().to_owned()] {
        let _unforked = Unforked::new();
        let holder = File::open(&held).unwrap();
        holder.try_lock().unwrap();
        let mut placing = Recorded::new();
        let stopped = site
            .install_held(&candidate, &digest, &words, &mut placing)
            .unwrap_err();
        assert_eq!(stopped.code(), 6, "{stopped}");
        assert_eq!(
            stopped.to_string(),
            format!(
                "another process holds the lock on {}; nothing was put in place, so {} holds what it held",
                held.display(),
                site.configured.display()
            )
        );
        assert!(placing.calls.is_empty(), "{:?}", placing.calls);
        assert!(site.entries() == before, "an entry changed");
    }
    let installed = site.install(&candidate, &digest, &words, &mut Recorded::new());
    assert!(installed.is_ok(), "{:?}", installed.err());
}

#[test]
fn a_lock_path_that_holds_no_lock_file_of_its_own_stops_the_install() {
    let site = Site::new("install-lock-file");
    let (candidate, digest) = site.candidate(raised);
    let link = site.scratch.path().join("lock.link");
    std::os::unix::fs::symlink(&site.configured, &link).unwrap();
    let fifo = site.scratch.path().join("lock.fifo");
    let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (opened, done) = std::sync::mpsc::channel();
    let writer = {
        let fifo = fifo.clone();
        std::thread::spawn(move || {
            let end = fs::OpenOptions::new().write(true).open(fifo).map(drop);
            let _ = opened.send(());
            end
        })
    };
    let before = site.entries();
    let refused = |lock: &Path, cause: &str| {
        let words = Words::default();
        let order = Order {
            lock,
            ..site.order(&candidate, &digest, &words)
        };
        let unforked = Unforked::new();
        let stopped = install(&order, &mut Real).unwrap_err();
        drop(unforked);
        assert_eq!(stopped.code(), 2, "{stopped}");
        assert_eq!(
            stopped.to_string(),
            format!(
                "the lock file {}: {cause}; nothing was put in place",
                lock.display()
            )
        );
    };
    refused(
        &site.scratch.path().join("absent.lock"),
        "No such file or directory (os error 2)",
    );
    refused(site.scratch.path(), "not a regular file");
    refused(&fifo, "not a regular file");
    assert!(
        done.recv_timeout(Duration::from_millis(300)).is_err(),
        "the lock's open took the FIFO's other end"
    );
    let own = "which is no lock file of its own";
    refused(
        &site.configured,
        &format!("it is the directory file, {own}"),
    );
    refused(&link, &format!("it is the directory file, {own}"));
    refused(&candidate, &format!("it is the candidate, {own}"));
    assert!(site.entries() == before, "an entry changed");
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    writer.join().unwrap().unwrap();
    drop(reader);
}

#[test]
fn a_step_that_fails_up_to_the_placing_leaves_the_former_file_and_a_second_run_goes_through() {
    let steps = [
        "the copy of the former file",
        "the copy of the former file",
        "the sync of the new file",
        "the sync of the directory ahead of the placing",
        "the sync of the directory ahead of the placing",
        "the placing of the new file",
        "the placing of the new file",
    ];
    for (at, step) in ORDER[..7].iter().zip(steps) {
        let site = Site::new("install-unplaced");
        let (candidate, digest) = site.candidate(raised);
        let former = fs::read(&site.configured).unwrap();
        let words = Words::default();
        let mut placing = Recorded::failing(at);
        let stopped = site
            .install(&candidate, &digest, &words, &mut placing)
            .unwrap_err();
        assert_eq!(stopped.code(), 9, "{at}: {stopped}");
        let copied = ORDER.iter().position(|step| step == at).unwrap() > 1;
        let copy = match copied {
            true => format!(
                "; this run's copy of it stands as {}.kept.{}",
                site.configured.display(),
                &sha256sum(&site.configured)[..8]
            ),
            false => String::new(),
        };
        assert_eq!(
            stopped.to_string(),
            format!(
                "{step} failed: planted; nothing was put in place, so {} holds what it held{copy}",
                site.configured.display()
            ),
            "{at}"
        );
        assert_eq!(placing.calls.last().map(String::as_str), Some(*at));
        assert_eq!(fs::read(&site.configured).unwrap(), former, "{at}");
        assert_eq!(sha256sum(&candidate), digest, "{at}");
        let staged = site
            .entries()
            .into_iter()
            .any(|(name, ..)| name.to_string_lossy().contains(".install."));
        assert!(!staged, "{at}: a staging name stays behind");
        let mut placing = Recorded::new();
        let installed = site
            .install(&candidate, &digest, &words, &mut placing)
            .unwrap();
        let published = ORDER.iter().position(|step| step == at).unwrap() > 1;
        let mut expected = ORDER.to_vec();
        if published {
            expected.insert(1, "link Kept");
        }
        assert_eq!(placing.calls, expected, "{at}");
        assert_eq!(sha256sum(&site.configured), digest, "{at}");
        let kept = installed.kept.unwrap();
        let numbered = site.kept(&kept.path, u32::from(published));
        assert_eq!(kept.path, numbered, "{at}");
        assert_eq!(fs::read(&kept.path).unwrap(), former, "{at}");
        assert_eq!(
            place(&kept.path),
            placing.files[0],
            "{at}: the copy this run wrote and synced"
        );
    }
}

#[test]
fn a_sync_that_fails_behind_the_placing_reports_the_new_file_in_place_and_a_second_run_syncs_it() {
    for (at, calls) in [("sync Placed", 8), ("named Placed", 9)] {
        an_unconfirmed_placing_stands(at, &ORDER[..calls]);
    }
}

fn an_unconfirmed_placing_stands(at: &'static str, calls: &[&str]) {
    let site = Site::new("install-unconfirmed");
    let (candidate, digest) = site.candidate(raised);
    let kept = site.kept(&site.configured, 0);
    let was = sha256sum(&site.configured);
    let former = fs::read(&site.configured).unwrap();
    let words = Words::default();
    let mut placing = Recorded::failing(at);
    let stopped = site
        .install(&candidate, &digest, &words, &mut placing)
        .unwrap_err();
    assert_eq!(stopped.code(), 10, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "a file of its bytes was put at {} and the sync of its directory failed: planted; a crash can still \
             leave what stood there; the former file stands as {}, SHA-256 of its bytes {was}",
            site.configured.display(),
            kept.display()
        )
    );
    assert_eq!(placing.calls, calls);
    assert_eq!(sha256sum(&site.configured), digest);
    assert_eq!(fs::read(&kept).unwrap(), former);
    let mut placing = Recorded::new();
    let again = site
        .install(&candidate, &digest, &words, &mut placing)
        .unwrap();
    assert_eq!(again.checked.change, Change::Repeats(2));
    assert_eq!(placing.calls, ORDER);
    assert_eq!(sha256sum(&site.configured), digest);
}

struct Displaced {
    other: PathBuf,
    configured: PathBuf,
}

impl Placing for Displaced {
    fn rename(&mut self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        Real.rename(directory, from, to)?;
        fs::rename(&self.other, &self.configured)
    }
}

#[test]
fn another_writer_s_file_at_the_name_behind_the_placing_is_not_reported_as_installed() {
    const OTHER: &str = "a file another writer put at the configured name\n";
    let site = Site::new("install-displaced");
    let (candidate, digest) = site.candidate(raised);
    let kept = site.kept(&site.configured, 0);
    let was = sha256sum(&site.configured);
    let former = fs::read(&site.configured).unwrap();
    let mut placing = Displaced {
        other: site.scratch.write("other-writer", OTHER),
        configured: site.configured.clone(),
    };
    let stopped = site
        .install(&candidate, &digest, &Words::default(), &mut placing)
        .unwrap_err();
    assert_eq!(stopped.code(), 10, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "a file of its bytes was put at {} and another file than that one stands at the name now; the \
             former file stands as {}, SHA-256 of its bytes {was}",
            site.configured.display(),
            kept.display()
        )
    );
    assert_eq!(
        fs::read(&site.configured).unwrap(),
        OTHER.as_bytes(),
        "the configured name holds the other writer's bytes"
    );
    assert_eq!(
        fs::read(&kept).unwrap(),
        former,
        "the kept copy holds the former file's bytes"
    );
}

#[test]
fn a_first_file_goes_in_place_only_where_no_entry_stands_at_the_configured_name() {
    let site = Site::new("install-first");
    let (candidate, digest) = site.candidate(|_| {});
    fs::remove_file(&site.configured).unwrap();
    let words = Words::default();
    let configured = site.configured.clone();
    let mut placing = Recorded::hooked(move |call| match call {
        "link First" => fs::write(&configured, "arrived"),
        _ => Ok(()),
    });
    let stopped = site
        .install(&candidate, &digest, &words, &mut placing)
        .unwrap_err();
    assert_eq!(stopped.code(), 9, "{stopped}");
    let first = ["sync New", "sync Entries", "link First"];
    assert_eq!(placing.calls, first);
    assert_eq!(fs::read(&site.configured).unwrap(), b"arrived");
    fs::remove_file(&site.configured).unwrap();
    let mut placing = Recorded::new();
    let installed = site
        .install(&candidate, &digest, &words, &mut placing)
        .unwrap();
    assert_eq!(
        placing.calls,
        [&first[..], &["sync Placed", "named Placed"]].concat()
    );
    assert!(matches!(installed.checked.change, Change::First(_)));
    assert_eq!(installed.kept, None);
    assert_eq!(sha256sum(&site.configured), digest);
    assert!(
        installed
            .to_string()
            .ends_with("; no file stood there before")
    );
    let kept = site
        .entries()
        .into_iter()
        .filter(|(name, ..)| name.to_string_lossy().contains(".kept."));
    assert_eq!(kept.count(), 0);
}

#[test]
fn a_kept_name_that_stands_is_left_as_it_is_and_the_copy_takes_the_next_name() {
    let site = Site::new("install-kept");
    let former = fs::read(&site.configured).unwrap();
    let (kept, next) = (
        site.kept(&site.configured, 0),
        site.kept(&site.configured, 1),
    );
    let words = Words::default();
    std::os::unix::fs::symlink(&site.configured, &kept).unwrap();
    let (candidate, digest) = site.candidate(raised);
    let installed = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert_eq!(
        installed.kept.as_ref().map(|kept| kept.path.as_path()),
        Some(next.as_path())
    );
    assert_eq!(fs::read(&next).unwrap(), former);
    assert!(fs::symlink_metadata(&next).unwrap().is_file());
    assert!(
        fs::symlink_metadata(&kept).unwrap().is_symlink(),
        "the entry that stood stays"
    );
    assert_eq!(sha256sum(&site.configured), digest);

    let site = Site::new("install-kept-candidate");
    let kept = site.kept(&site.configured, 0);
    fs::copy(&site.configured, &kept).unwrap();
    fs::set_permissions(&kept, fs::Permissions::from_mode(0o600)).unwrap();
    let (digest, inode) = (sha256sum(&kept), place(&kept));
    let repeat = site
        .install(&kept, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert_eq!(repeat.checked.change, Change::Repeats(1));
    assert_eq!(place(&kept), inode, "the candidate at the kept name stays");
    assert_eq!(sha256sum(&kept), digest);
    assert_eq!(
        repeat.kept.as_ref().map(|kept| kept.path.clone()),
        Some(site.kept(&site.configured, 1))
    );
}

#[test]
fn a_repair_goes_in_over_the_file_the_loop_s_document_refuses_and_over_no_file_put_there_since() {
    let site = Site::new("install-repair");
    let admitted = site.written("directory.json.kept.admitted", |d| d["version"] = json!(4));
    site.scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    let refused = fs::read(&site.configured).unwrap();
    let kept = site.kept(&site.configured, 0);
    let (candidate, digest) = site.candidate(|d| d["version"] = json!(6));
    let plain = site
        .install(&candidate, &digest, &Words::default(), &mut Recorded::new())
        .unwrap_err();
    assert!(
        matches!(
            &plain,
            Stopped::Refused(
                Some(_),
                Refused::Succession(_, SuccessionRefusal::Reassigned(_))
            )
        ),
        "{plain}"
    );
    let words = Words {
        prior: Some(recorded(&admitted)),
        ..Words::default()
    };
    refusing(&site.scratch, &admitted);
    assert!(crate::check::check(&site.config, &candidate, &words).is_ok());
    let before = fs::read(&admitted).unwrap();
    site.scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][1]["state"] = json!("retired");
    });
    let newer = site.entries();
    let stale = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap_err();
    assert!(
        matches!(
            &stale,
            Stopped::Refused(Some(_), Refused::Base(unbased))
                if matches!(**unbased, Unbased::Standing { .. })
        ),
        "{stale}"
    );
    assert!(site.entries() == newer, "an entry changed");
    fs::write(&site.configured, &refused).unwrap();
    let installed = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert_eq!(installed.checked.compared, admitted);
    assert_eq!(
        installed.checked.change,
        Change::Succeeds(
            ["version 4 -> 6", "2 of at most 4096 hosts listed"]
                .map(str::to_owned)
                .to_vec()
        )
    );
    assert_eq!(sha256sum(&site.configured), digest);
    assert_eq!(fs::read(&kept).unwrap(), refused);
    assert_eq!(fs::read(&admitted).unwrap(), before);
}

#[test]
fn a_former_file_that_others_may_read_is_kept_under_a_repair_word_and_one_they_may_write_stops_it()
{
    let uncompared = Words {
        uncompared: true,
        ..Words::default()
    };
    for (mode, kept_mode) in [(0o640, Some(0o600)), (0o664, None)] {
        for repair in ["--uncompared", "--prior"] {
            let site = Site::new("install-shared");
            let admitted = site.written("admitted.json", |_| {});
            let words = match repair {
                "--prior" => Words {
                    prior: Some(recorded(&admitted)),
                    ..Words::default()
                },
                _ => uncompared.clone(),
            };
            fs::set_permissions(&site.configured, fs::Permissions::from_mode(mode)).unwrap();
            refusing(&site.scratch, &admitted);
            let former = fs::read(&site.configured).unwrap();
            let (candidate, digest) = site.candidate(|d| d["version"] = json!(2));
            let plain = site
                .install(&candidate, &digest, &Words::default(), &mut Recorded::new())
                .unwrap_err();
            assert!(
                matches!(&plain, Stopped::Refused(Some(_), Refused::Uncompared(..))),
                "{mode:o}: {plain}"
            );
            assert!(crate::check::check(&site.config, &candidate, &words).is_ok());
            let before = site.entries();
            let mut placing = Recorded::new();
            let installed = site.install(&candidate, &digest, &words, &mut placing);
            match kept_mode {
                Some(kept_mode) => {
                    let kept = installed.unwrap().kept.unwrap().path;
                    assert_eq!(fs::read(&kept).unwrap(), former, "{mode:o} {repair}");
                    let held = fs::metadata(&kept).unwrap().permissions().mode();
                    assert_eq!(held & 0o7777, kept_mode, "{mode:o} {repair}");
                    assert_eq!(sha256sum(&site.configured), digest);
                    let placed = fs::metadata(&site.configured).unwrap().permissions().mode();
                    assert_eq!(placed & 0o7777, 0o600);
                }
                None => {
                    let stopped = installed.unwrap_err();
                    assert_eq!(stopped.code(), 9, "{repair}: {stopped}");
                    let opens = "the read of the former file for its copy failed: its group or others may \
                                 write it; ";
                    assert!(
                        stopped.to_string().starts_with(opens),
                        "{repair}: {stopped}"
                    );
                    assert!(placing.calls.is_empty(), "{repair}: {:?}", placing.calls);
                    assert!(site.entries() == before, "{repair}: an entry changed");
                }
            }
        }
    }
}

#[test]
fn an_install_that_retires_a_host_needs_the_word_that_names_it() {
    let site = Site::new("install-retire");
    let (candidate, digest) = site.candidate(|directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
    });
    let former = fs::read(&site.configured).unwrap();
    let host = Host::new(12).unwrap();
    let named = Words {
        retire: vec![host],
        ..Words::default()
    };
    for (words, lacking) in [
        (Words::default(), "--retire 12"),
        (named.clone(), "--lost 12"),
    ] {
        let stopped = site
            .install(&candidate, &digest, &words, &mut Recorded::new())
            .unwrap_err();
        assert!(
            matches!(&stopped, Stopped::Refused(Some(_), Refused::Retire { .. })),
            "{stopped}"
        );
        let text = stopped.to_string();
        assert!(
            text.contains(&format!("and no `{lacking}` names that host")),
            "{text}"
        );
        assert_eq!(stopped.code(), 2);
        assert_eq!(fs::read(&site.configured).unwrap(), former);
    }
    let words = Words {
        lost: vec![host],
        ..named
    };
    let installed = site.install(&candidate, &digest, &words, &mut Recorded::new());
    assert!(installed.is_ok(), "{:?}", installed.err());
}

#[test]
fn a_directory_file_placed_in_the_state_directory_is_refused_and_one_beside_a_locked_state_goes_in()
{
    let site = Site::new("install-in-state");
    let state = site.scratch.path().join("state");
    let (candidate, digest) = site.candidate(raised);
    let _unforked = Unforked::new();
    crate::state::State::create(&state).unwrap().init().unwrap();
    let holder = LockedState::open(&state).unwrap();
    let words = Words::default();
    let outside = site.install_held(&candidate, &digest, &words, &mut Recorded::new());
    assert!(outside.is_ok(), "{:?}", outside.err());
    let watermark = state.join(crate::state::WATERMARK);
    let marks = fs::read(&watermark).unwrap();
    site.scratch
        .config(|config| config["directory"] = json!(watermark));
    let uncompared = Words {
        uncompared: true,
        ..Words::default()
    };
    let order = Order {
        directory: &watermark,
        ..site.order(&candidate, &digest, &uncompared)
    };
    let mut placing = Recorded::new();
    let stopped = install(&order, &mut placing).unwrap_err();
    assert_eq!(stopped.code(), 2, "{stopped}");
    let opens = format!(
        "configuration field \"directory\": its file stands in the state directory {} or is reached through it, \
         which the service writes; ",
        state.display()
    );
    assert!(stopped.to_string().starts_with(&opens), "{stopped}");
    assert!(placing.calls.is_empty(), "{:?}", placing.calls);
    assert_eq!(fs::read(&watermark).unwrap(), marks);
    let names: Vec<_> = fs::read_dir(&state)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [crate::state::WATERMARK]);
    drop(holder);
}

#[test]
fn a_parent_path_that_comes_to_name_another_directory_is_not_reported_as_installed() {
    let site = Site::new("install-parent");
    let [first, second] = ["first", "second"].map(|name| {
        let path = site.scratch.path().join(name);
        fs::create_dir(&path).unwrap();
        fs::copy(&site.configured, path.join("directory.json")).unwrap();
        let mode = fs::Permissions::from_mode(0o600);
        fs::set_permissions(path.join("directory.json"), mode).unwrap();
        path
    });
    let link = site.scratch.path().join("zone");
    std::os::unix::fs::symlink(&first, &link).unwrap();
    let configured = link.join("directory.json");
    site.scratch
        .config(|config| config["directory"] = json!(configured));
    let (candidate, digest) = site.candidate(raised);
    let untouched = (
        place(&second.join("directory.json")),
        sha256sum(&second.join("directory.json")),
    );
    let (swapped, target) = (link.clone(), second.clone());
    let mut placing = Recorded::hooked(move |call| match call {
        "sync Entries" => {
            fs::remove_file(&swapped)?;
            std::os::unix::fs::symlink(&target, &swapped)
        }
        _ => Ok(()),
    });
    let words = Words::default();
    let order = Order {
        directory: &configured,
        ..site.order(&candidate, &digest, &words)
    };
    let unforked = Unforked::new();
    let stopped = install(&order, &mut placing).unwrap_err();
    drop(unforked);
    assert_eq!(stopped.code(), 10, "{stopped}");
    let names = format!(
        "{} names another directory than at the start, where the file stands",
        link.display()
    );
    assert!(stopped.to_string().contains(&names), "{stopped}");
    let after = (
        place(&second.join("directory.json")),
        sha256sum(&second.join("directory.json")),
    );
    assert_eq!(after, untouched, "the directory the path names now");
    assert_eq!(sha256sum(&first.join("directory.json")), digest);
    let directory = place(&first);
    assert_eq!(placing.files[3], directory, "sync Entries");
    assert_eq!(placing.files[7], directory, "sync Placed");
}
