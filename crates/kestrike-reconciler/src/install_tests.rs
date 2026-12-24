use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use serde_json::{Value, json};

use super::{Disk, Order, Real, Step, Stopped, install};
use crate::check::{Change, Refused, Words};
use crate::fixture::{DIRECTORY, Scratch};

type Hook = Box<dyn FnMut(&str) -> io::Result<()>>;

struct Recorded {
    calls: Vec<String>,
    hook: Hook,
}

impl Recorded {
    fn new() -> Self {
        Self::hooked(|_| Ok(()))
    }

    fn hooked(hook: impl FnMut(&str) -> io::Result<()> + 'static) -> Self {
        let (calls, hook) = (Vec::new(), Box::new(hook));
        Self { calls, hook }
    }

    fn failing(at: &'static str) -> Self {
        Self::hooked(move |call| match call == at {
            true => Err(io::Error::other("planted")),
            false => Ok(()),
        })
    }

    fn note(&mut self, call: String) -> io::Result<()> {
        let noted = (self.hook)(&call);
        self.calls.push(call);
        noted
    }
}

impl Disk for Recorded {
    fn sync(&mut self, file: &File, step: Step) -> io::Result<()> {
        self.note(format!("sync {step:?}"))?;
        Real.sync(file, step)
    }

    fn rename(&mut self, from: &Path, to: &Path, replace: bool) -> io::Result<()> {
        self.note(format!("rename replace={replace}"))?;
        Real.rename(from, to, replace)
    }
}

const ORDER: [&str; 5] = [
    "sync Kept",
    "sync Candidate",
    "sync Entries",
    "rename replace=true",
    "sync Renamed",
];

fn sha256sum(path: &Path) -> String {
    let output = crate::state::tests::spawned(Command::new("sha256sum").arg(path)).unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    text.split(' ').next().unwrap().to_owned()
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

    fn install(
        &self,
        candidate: &Path,
        sha256: &str,
        words: &Words,
        disk: &mut impl Disk,
    ) -> Result<super::Installed, Stopped> {
        let order = Order {
            config: &self.config,
            candidate,
            sha256,
            lock: &self.lock,
            words,
        };
        install(&order, disk)
    }

    fn kept(&self, former: &Path) -> PathBuf {
        let digest = sha256sum(former);
        let name = format!("directory.json.kept.{}", &digest[..8]);
        self.scratch.path().join(name)
    }

    fn entries(&self) -> Vec<(std::ffi::OsString, Vec<u8>)> {
        let listed = fs::read_dir(self.scratch.path()).unwrap();
        let names = listed.map(|entry| entry.unwrap().file_name());
        let mut files: Vec<_> = names
            .map(|name| {
                let bytes = fs::read(self.scratch.path().join(&name)).unwrap();
                (name, bytes)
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

#[test]
fn an_install_keeps_the_former_file_and_syncs_both_files_ahead_of_the_rename_and_the_directory_behind_it()
 {
    let site = Site::new("install-order");
    let (candidate, digest) = site.candidate(raised);
    let (former, next) = (
        fs::read(&site.configured).unwrap(),
        fs::read(&candidate).unwrap(),
    );
    let kept = site.kept(&site.configured);
    let mut disk = Recorded::new();
    let installed = site
        .install(&candidate, &digest, &Words::default(), &mut disk)
        .unwrap();
    assert_eq!(disk.calls, ORDER);
    assert_eq!(fs::read(&site.configured).unwrap(), next);
    assert!(!candidate.exists(), "the candidate's name stands");
    assert_eq!(fs::read(&kept).unwrap(), former);
    let meta = fs::metadata(&kept).unwrap();
    assert_eq!(meta.permissions().mode() & 0o7777, 0o600);
    assert_eq!(installed.kept.as_deref(), Some(kept.as_path()));
    let phrases = ["version 1 -> 2", "zone_hold false -> true"];
    assert_eq!(
        installed.checked.change,
        Change::Succeeds(phrases.map(str::to_owned).to_vec())
    );
    assert_eq!(
        installed.to_string(),
        format!(
            "installed as directory file {}, SHA-256 of its bytes {digest}; the former file stands as {}",
            site.configured.display(),
            kept.display()
        )
    );
    let stray = site.scratch.path().join(format!(
        "{}.staged",
        kept.file_name().unwrap().to_string_lossy()
    ));
    assert!(!stray.exists());
}

#[test]
fn a_digest_other_than_the_candidate_s_bytes_stops_the_install_ahead_of_every_write() {
    let site = Site::new("install-digest");
    let (candidate, digest) = site.candidate(raised);
    let other = format!(
        "{}{}",
        &digest[..63],
        if digest.ends_with('0') { '1' } else { '0' }
    );
    let before = site.entries();
    let refused = |sha256: &str, read: &str| {
        let mut disk = Recorded::new();
        let stopped = site
            .install(&candidate, sha256, &Words::default(), &mut disk)
            .unwrap_err();
        assert!(disk.calls.is_empty(), "{:?}", disk.calls);
        assert_eq!(stopped.code(), 7, "{stopped}");
        assert_eq!(
            stopped.to_string(),
            format!(
                "its bytes have SHA-256 {read}, and `--sha256` names {sha256}; nothing was renamed, so {} holds \
                 what it held",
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
    assert_eq!(
        fs::read(&site.configured).unwrap(),
        before
            .iter()
            .find(|(name, _)| name == "directory.json")
            .unwrap()
            .1
    );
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
    let mut disk = Recorded::new();
    let stopped = site
        .install(&candidate, &digest, &words, &mut disk)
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
        "; nothing was renamed, so {} holds what it held",
        site.configured.display()
    );
    assert!(
        text.starts_with("refused by succession (Version) over directory file ")
            && text.ends_with(&ends),
        "{text}"
    );
    assert!(disk.calls.is_empty(), "{:?}", disk.calls);
    assert!(site.entries() == before, "an entry changed");
}

#[test]
fn a_lock_that_another_open_holds_stops_the_install_and_its_release_lets_it_through() {
    let site = Site::new("install-lock");
    let (candidate, digest) = site.candidate(raised);
    let words = Words::default();
    let before = site.entries();
    let holder = File::open(&site.lock).unwrap();
    holder.try_lock().unwrap();
    let mut disk = Recorded::new();
    let stopped = site
        .install(&candidate, &digest, &words, &mut disk)
        .unwrap_err();
    assert_eq!(stopped.code(), 6, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "another process holds the lock on {}; nothing was renamed, so {} holds what it held",
            site.lock.display(),
            site.configured.display()
        )
    );
    assert!(disk.calls.is_empty(), "{:?}", disk.calls);
    assert!(site.entries() == before, "an entry changed");
    drop(holder);
    let installed = site.install(&candidate, &digest, &words, &mut Recorded::new());
    assert!(installed.is_ok(), "{:?}", installed.err());
}

#[test]
fn a_lock_path_that_holds_no_regular_file_stops_the_install() {
    let site = Site::new("install-lock-file");
    let (candidate, digest) = site.candidate(raised);
    let before = site.entries();
    let refused = |lock: &Path, cause: &str| {
        let order = Order {
            config: &site.config,
            candidate: &candidate,
            sha256: &digest,
            lock,
            words: &Words::default(),
        };
        let stopped = install(&order, &mut Real).unwrap_err();
        assert_eq!(stopped.code(), 2, "{stopped}");
        assert_eq!(
            stopped.to_string(),
            format!(
                "the lock file {}: {cause}; nothing was renamed",
                lock.display()
            )
        );
    };
    let absent = site.scratch.path().join("absent.lock");
    refused(&absent, "No such file or directory (os error 2)");
    refused(site.scratch.path(), "not a regular file");
    assert!(site.entries() == before, "an entry changed");
}

#[test]
fn a_step_that_fails_ahead_of_the_rename_leaves_the_former_file_and_a_second_run_goes_through() {
    for at in &ORDER[..4] {
        let site = Site::new("install-unplaced");
        let (candidate, digest) = site.candidate(raised);
        let former = fs::read(&site.configured).unwrap();
        let words = Words::default();
        let mut disk = Recorded::failing(at);
        let stopped = site
            .install(&candidate, &digest, &words, &mut disk)
            .unwrap_err();
        assert!(
            matches!(stopped, Stopped::Unplaced { .. }),
            "{at}: {stopped}"
        );
        assert_eq!(stopped.code(), 9, "{at}");
        let ends = format!(
            " failed: planted; nothing was renamed, so {} holds what it held",
            site.configured.display()
        );
        assert!(stopped.to_string().ends_with(&ends), "{at}: {stopped}");
        assert_eq!(disk.calls.last().map(String::as_str), Some(*at));
        assert_eq!(fs::read(&site.configured).unwrap(), former, "{at}");
        assert_eq!(sha256sum(&candidate), digest, "{at}");
        let mut disk = Recorded::new();
        let installed = site.install(&candidate, &digest, &words, &mut disk);
        assert!(installed.is_ok(), "{at}: {:?}", installed.err());
        assert_eq!(disk.calls, ORDER, "{at}");
        assert_eq!(sha256sum(&site.configured), digest, "{at}");
        assert_eq!(fs::read(installed.unwrap().kept.unwrap()).unwrap(), former);
    }
}

#[test]
fn a_sync_that_fails_behind_the_rename_reports_the_new_file_in_place_and_the_former_one_kept() {
    let site = Site::new("install-unsynced");
    let (candidate, digest) = site.candidate(raised);
    let kept = site.kept(&site.configured);
    let former = fs::read(&site.configured).unwrap();
    let mut disk = Recorded::failing("sync Renamed");
    let stopped = site
        .install(&candidate, &digest, &Words::default(), &mut disk)
        .unwrap_err();
    assert_eq!(stopped.code(), 10, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "the rename put it at {} and the sync of that directory failed: planted; the new file stands there, \
             and a crash can still leave the former one, which stands as {}",
            site.configured.display(),
            kept.display()
        )
    );
    assert_eq!(disk.calls, ORDER);
    assert_eq!(sha256sum(&site.configured), digest);
    assert_eq!(fs::read(&kept).unwrap(), former);
}

#[test]
fn a_first_file_goes_in_place_only_where_no_entry_stands_at_the_configured_name() {
    let site = Site::new("install-first");
    let (candidate, digest) = site.candidate(|_| {});
    fs::remove_file(&site.configured).unwrap();
    let words = Words::default();
    let configured = site.configured.clone();
    let mut disk = Recorded::hooked(move |call| {
        if call.starts_with("rename") {
            fs::write(&configured, "arrived")?;
        }
        Ok(())
    });
    let stopped = site
        .install(&candidate, &digest, &words, &mut disk)
        .unwrap_err();
    assert_eq!(stopped.code(), 9, "{stopped}");
    assert_eq!(
        disk.calls,
        ["sync Candidate", "sync Entries", "rename replace=false"]
    );
    assert_eq!(fs::read(&site.configured).unwrap(), b"arrived");
    assert_eq!(sha256sum(&candidate), digest);
    fs::remove_file(&site.configured).unwrap();
    let installed = site.install(&candidate, &digest, &words, &mut Recorded::new());
    let installed = installed.unwrap();
    assert!(matches!(installed.checked.change, Change::First(_)));
    assert_eq!(installed.kept, None);
    assert_eq!(sha256sum(&site.configured), digest);
    assert!(
        installed
            .to_string()
            .ends_with("; no file stood there before")
    );
    let listed = fs::read_dir(site.scratch.path()).unwrap();
    let kept = listed.filter(|entry| {
        let name = entry.as_ref().unwrap().file_name();
        name.to_string_lossy().contains(".kept.")
    });
    assert_eq!(kept.count(), 0);
}

#[test]
fn a_candidate_whose_name_holds_another_file_at_the_rename_is_left_where_it_is() {
    let site = Site::new("install-swapped");
    let (candidate, digest) = site.candidate(raised);
    let former = fs::read(&site.configured).unwrap();
    let other = site.written("other.json", |directory| {
        directory["version"] = json!(2);
        directory["hosts"][0]["state"] = json!("draining");
    });
    let swapped = candidate.clone();
    let mut disk = Recorded::hooked(move |call| match call {
        "sync Entries" => fs::rename(&other, &swapped),
        _ => Ok(()),
    });
    let stopped = site
        .install(&candidate, &digest, &Words::default(), &mut disk)
        .unwrap_err();
    assert_eq!(stopped.code(), 9, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "the rename failed: its path names another file than the one read; nothing was renamed, so {} holds \
             what it held",
            site.configured.display()
        )
    );
    assert_eq!(disk.calls, ORDER[..3]);
    assert_eq!(fs::read(&site.configured).unwrap(), former);
}

#[test]
fn a_kept_name_that_holds_other_bytes_stops_the_install_and_one_that_holds_the_former_bytes_is_used()
 {
    let site = Site::new("install-kept");
    let (candidate, digest) = site.candidate(raised);
    let kept = site.kept(&site.configured);
    let name = kept.file_name().unwrap().to_str().unwrap().to_owned();
    let former = fs::read(&site.configured).unwrap();
    let words = Words::default();
    site.scratch.write(&name, "other bytes");
    let stopped = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap_err();
    assert_eq!(stopped.code(), 9, "{stopped}");
    let opens = format!(
        "the copy of the former file failed: {} holds other bytes; ",
        kept.display()
    );
    assert!(stopped.to_string().starts_with(&opens), "{stopped}");
    assert_eq!(fs::read(&site.configured).unwrap(), former);
    assert_eq!(fs::read(&kept).unwrap(), b"other bytes");
    fs::write(&kept, &former).unwrap();
    let inode = fs::metadata(&kept).unwrap().ino();
    let installed = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert_eq!(installed.kept.as_deref(), Some(kept.as_path()));
    assert_eq!(fs::metadata(&kept).unwrap().ino(), inode);
    assert_eq!(fs::read(&kept).unwrap(), former);
}

#[test]
fn a_repair_goes_in_over_the_refused_file_under_prior_and_both_earlier_files_stay() {
    let site = Site::new("install-repair");
    let admitted = site.written("directory.json.kept.admitted", |d| d["version"] = json!(4));
    site.scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    let refused = fs::read(&site.configured).unwrap();
    let kept = site.kept(&site.configured);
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
        prior: Some(admitted.clone()),
        ..Words::default()
    };
    let before = fs::read(&admitted).unwrap();
    let installed = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert_eq!(installed.checked.compared, admitted);
    assert_eq!(
        installed.checked.change,
        Change::Succeeds(vec!["version 4 -> 6".to_owned()])
    );
    assert_eq!(sha256sum(&site.configured), digest);
    assert_eq!(fs::read(&kept).unwrap(), refused);
    assert_eq!(fs::read(&admitted).unwrap(), before);
}

#[test]
fn a_candidate_goes_in_over_a_configured_file_that_fails_a_check_only_under_the_word_uncompared() {
    let site = Site::new("install-uncompared");
    site.scratch.write("directory.json", "{}");
    let kept = site.kept(&site.configured);
    let (candidate, digest) = site.candidate(|d| d["version"] = json!(2));
    let plain = site
        .install(&candidate, &digest, &Words::default(), &mut Recorded::new())
        .unwrap_err();
    assert!(
        matches!(&plain, Stopped::Refused(Some(_), Refused::Uncompared(..))),
        "{plain}"
    );
    assert_eq!(fs::read(&site.configured).unwrap(), b"{}");
    let words = Words {
        uncompared: true,
        ..Words::default()
    };
    let installed = site
        .install(&candidate, &digest, &words, &mut Recorded::new())
        .unwrap();
    assert!(matches!(
        installed.checked.change,
        Change::Uncompared { .. }
    ));
    assert_eq!(sha256sum(&site.configured), digest);
    assert_eq!(fs::read(&kept).unwrap(), b"{}");
}

#[test]
fn an_install_that_retires_a_host_needs_the_word_that_names_it() {
    let site = Site::new("install-retire");
    let (candidate, digest) = site.candidate(|directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
    });
    let former = fs::read(&site.configured).unwrap();
    let stopped = site
        .install(&candidate, &digest, &Words::default(), &mut Recorded::new())
        .unwrap_err();
    assert!(
        matches!(&stopped, Stopped::Refused(Some(_), Refused::Retire { .. })),
        "{stopped}"
    );
    assert_eq!(stopped.code(), 2);
    assert_eq!(fs::read(&site.configured).unwrap(), former);
    let words = Words {
        retire: vec![Host::new(12).unwrap()],
        ..Words::default()
    };
    let installed = site.install(&candidate, &digest, &words, &mut Recorded::new());
    assert!(installed.is_ok(), "{:?}", installed.err());
}

#[test]
fn a_candidate_on_another_file_system_is_refused_ahead_of_every_write() {
    let site = Site::new("install-device");
    let shared = Path::new("/dev/shm");
    let device = |path: &Path| fs::metadata(path).map(|meta| meta.dev()).ok();
    if device(shared).is_none() || device(shared) == device(site.scratch.path()) {
        println!("not run: /dev/shm is no second file system on this host");
        return;
    }
    let elsewhere = crate::scratch::own_dir(shared, "kestrike-reconciler-install-device", 0o700);
    let candidate = elsewhere.join("directory.json.new");
    let (source, digest) = site.candidate(raised);
    fs::copy(&source, &candidate).unwrap();
    fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&source).unwrap();
    let before = site.entries();
    let mut disk = Recorded::new();
    let stopped = site.install(&candidate, &digest, &Words::default(), &mut disk);
    let entries = site.entries();
    let stands = candidate.exists();
    fs::remove_file(&candidate).unwrap();
    fs::remove_dir(&elsewhere).unwrap();
    let stopped = stopped.unwrap_err();
    assert_eq!(stopped.code(), 8, "{stopped}");
    assert_eq!(
        stopped.to_string(),
        format!(
            "it stands on another file system than the directory of {configured}, so no rename puts it there; \
             nothing was renamed, so {configured} holds what it held",
            configured = site.configured.display()
        )
    );
    assert!(disk.calls.is_empty(), "{:?}", disk.calls);
    assert!(entries == before && stands, "an entry changed");
}
