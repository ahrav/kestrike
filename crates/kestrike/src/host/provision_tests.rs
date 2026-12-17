//! The provision's cases: the places it refuses ahead of the lock, the three files it writes each only where
//! absent, and what it reports of a write that failed.

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::{File, Place, Provision, Unplaced, Unprovisioned, lab_key, standing};
use crate::bind::mappings_tests::sample;
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::bind::{Host, Mappings, OwnerLock};
use crate::entropy::EntropyError;
use crate::failover::assignment::AssignmentError;
use crate::host::config::Config;
use crate::host::config::tests::{Scratch, VALID, edited};
use crate::host::keys::{KeysError, PrincipalKeys};
use crate::net::KeyError;

/// The instance and the volume of the sample mappings.
const INSTANCE: &str = "i-0123456789abcdef0";
const VOLUME: &str = "vol-0123456789abcdef0";

/// One host's files: a directory that holds the configuration and, by the configuration's `keys` line, the key
/// file, and a state directory of mode 0700 beside it.
struct Rig {
    files: Scratch,
    state: Scratch,
}

/// A source of entropy whose first draw is sixteen bytes of 1 and whose second is sixteen of 2.
fn draws() -> impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError> {
    let mut drawn = 0;
    move |bytes| {
        drawn += 1;
        bytes.fill(drawn);
        Ok(())
    }
}

/// A source of entropy for a run that draws nothing.
fn no_draw(_: &mut [u8; 16]) -> Result<(), EntropyError> {
    panic!("a run that keeps the host key draws nothing")
}

/// The regular files of `dir` by name, mode and bytes, in name order; a directory or a link among the entries
/// is listed by its name with no bytes.
fn listed(dir: &Path) -> Vec<(OsString, u32, Vec<u8>)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            let bytes = match meta.is_file() {
                true => fs::read(entry.path()).unwrap(),
                false => Vec::new(),
            };
            (entry.file_name(), meta.mode(), bytes)
        })
        .collect();
    entries.sort();
    entries
}

impl Rig {
    /// A rig whose state directory holds the sample mappings.
    fn new() -> Self {
        let rig = Self {
            files: Scratch::new("provision-files"),
            state: Scratch::new("provision-state"),
        };
        sample(None).write(&rig.state.path("mappings")).unwrap();
        rig
    }

    /// The valid configuration with this rig's state directory, `keys` as its key file and each further line
    /// of `lines` in place of the line of its key.
    fn text(&self, keys: &Path, lines: &[(&str, &str)]) -> String {
        let state = self.state.path("");
        let state = state.to_str().unwrap().trim_end_matches('/');
        let mut text = edited(VALID, "state", Some(state));
        text = edited(&text, "keys", Some(keys.to_str().unwrap()));
        for (key, value) in lines {
            text = edited(&text, key, Some(value));
        }
        text
    }

    /// The configuration file `name` of the files directory, loaded, with `keys` as its key file.
    fn configured(&self, name: &str, keys: &Path, lines: &[(&str, &str)]) -> (PathBuf, Config) {
        let path = (self.files).file(name, self.text(keys, lines).as_bytes(), 0o600);
        let config = Config::load(&path).expect("the loader accepts the rig's configuration");
        (path, config)
    }

    /// The provision of the rig's own configuration, whose key file is `principals.1` of the files directory.
    fn provision(&self) -> (Provision, Config) {
        let keys = self.files.path("principals.1");
        let (path, config) = match fs::exists(self.files.path("owner.conf")).unwrap() {
            true => {
                let path = self.files.path("owner.conf");
                let config = Config::load(&path).unwrap();
                (path, config)
            }
            false => self.configured("owner.conf", &keys, &[]),
        };
        let provision = Provision::admitted(&path, &config, &Host::system());
        (provision.expect("the rig's places"), config)
    }

    /// Both directories' entries, as [`listed`] lists them.
    fn entries(&self) -> [Vec<(OsString, u32, Vec<u8>)>; 2] {
        [self.files.path(""), self.state.path("")].map(|dir| listed(&dir))
    }

    fn lock(&self) -> OwnerLock {
        OwnerLock::acquire(&self.state.path("")).expect("the state directory's lock")
    }
}

/// ONLY-WHEN-ABSENT and PROVISION-LOADS: the three files are written closed to group and others, the key source
/// loads the key file into each client's lab key, the owner lock verifies the assignment under the drawn host
/// key for this host's instance and the volume of the mappings, and a second run draws nothing, writes nothing
/// and changes no byte of either directory.
#[test]
fn a_provision_writes_three_files_the_loaders_accept_and_a_second_run_changes_no_byte() {
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, INSTANCE, draws()), Ok([true; 3]));
    let principals: Vec<u32> = config
        .clients
        .iter()
        .map(|client| client.principal)
        .collect();
    let keys = PrincipalKeys::load(&config.keys, &principals, &config.put)
        .expect("the key source accepts the key file");
    let loaded: Vec<(u32, Vec<u8>)> = keys.with_view(|view| {
        let entry = |entry: &crate::net::KeyEntry<'_>| (entry.principal, entry.key.to_vec());
        view.entries.iter().map(entry).collect()
    });
    let lab: Vec<(u32, Vec<u8>)> = (principals.iter())
        .map(|principal| (*principal, lab_key(*principal).to_vec()))
        .collect();
    assert_eq!(loaded, lab);
    let verified = lock
        .verified_assignment()
        .expect("the host key verifies the assignment");
    let fields = verified.fields();
    assert_eq!(
        (&*fields.instance, &*fields.volume, &*fields.owner),
        (INSTANCE, VOLUME, INSTANCE)
    );
    let host_key = fs::read(rig.state.path("host.key")).unwrap();
    assert_eq!(host_key, [[1; 16], [2; 16]].concat(), "the two draws");
    let written = [
        config.keys.clone(),
        rig.state.path("host.key"),
        rig.state.path("assignment"),
    ];
    for path in &written {
        let mode = fs::metadata(path).unwrap().mode() & 0o7777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
    let before = rig.entries();
    let (again, _) = rig.provision();
    assert_eq!(again.written(&lock, INSTANCE, no_draw), Ok([false; 3]));
    assert_eq!(rig.entries(), before, "a second run changes no byte");
}

/// ONE-WRITER: each file is staged under its name with the staging suffix, a regular file closed to group and
/// others and empty ahead of its first byte, the key file first, then the host key, then the assignment. A
/// stale staging entry that links another file is unlinked and never written through.
#[test]
fn each_file_is_staged_closed_and_empty_ahead_of_its_first_byte_the_key_file_first() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let kept = rig.files.file("kept", b"another file", 0o600);
    symlink(&kept, rig.files.path("principals.1.tmp")).unwrap();
    let staged = Rc::new(RefCell::new(Vec::new()));
    let dirs = [rig.files.path(""), rig.state.path("")];
    let seen = Rc::clone(&staged);
    let observe = move |at| {
        if at != RecordStep::Write {
            return;
        }
        for (name, mode, bytes) in dirs.iter().flat_map(|dir| listed(dir)) {
            if name.to_str().is_some_and(|name| name.ends_with(".tmp")) {
                seen.borrow_mut().push((name, mode, bytes));
            }
        }
    };
    let (wrote, _) = scripted_run(&[], observe, || provision.written(&lock, INSTANCE, draws()));
    assert_eq!(wrote, Ok([true; 3]));
    let regular = libc::S_IFREG | 0o600;
    let expected: Vec<(OsString, u32, Vec<u8>)> =
        ["principals.1.tmp", "host.key.tmp", "assignment.tmp"]
            .map(|name| (OsString::from(name), regular, Vec::new()))
            .into();
    assert_eq!(*staged.borrow(), expected);
    assert_eq!(fs::read(&kept).unwrap(), b"another file");
}

/// WHAT-STANDS: a staging file that cannot be created leaves the key file's name linking nothing and is
/// reported as not written. A directory sync that fails behind the key file's rename leaves the file standing
/// and is reported as unconfirmed, with nothing written behind it; the next run keeps the file, syncs its
/// directory first and writes the two files behind it. A failed sync of the state directory behind the host
/// key's rename stops the provision with the key file and the host key standing.
#[test]
fn a_write_that_failed_is_reported_by_what_its_name_links_and_stops_the_provision() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let run = |outcomes: &[(RecordStep, Scripted)]| {
        scripted_run(
            outcomes,
            |_| {},
            || provision.written(&lock, INSTANCE, draws()),
        )
    };
    let eio = io::Error::from_raw_os_error(libc::EIO).kind();
    let (ended, _) = run(&[(RecordStep::Create, Scripted::Errno(libc::EACCES))]);
    let denied = io::ErrorKind::PermissionDenied;
    assert_eq!(ended, Err(Unprovisioned::Unwritten(File::Keys, denied)));
    assert_eq!(provision.stand(&lock), [false; 3]);
    let (ended, _) = run(&[(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))]);
    assert_eq!(ended, Err(Unprovisioned::Unconfirmed(File::Keys, eio)));
    assert_eq!(provision.stand(&lock), [true, false, false]);
    let (wrote, reached) = run(&[]);
    assert_eq!(wrote, Ok([false, true, true]));
    let first = |step| reached.iter().position(|(at, _)| *at == step);
    let (Some(synced), Some(created)) =
        (first(RecordStep::DirectorySync), first(RecordStep::Create))
    else {
        panic!("the run synced a directory and staged a file: {reached:?}");
    };
    assert!(
        synced < created,
        "the kept file's directory is synced first: {reached:?}"
    );

    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let state = fs::metadata(rig.state.path("")).unwrap();
    let on_state = Scripted::ErrnoOn {
        errno: libc::EIO,
        device: state.dev(),
        inode: state.ino(),
    };
    let outcomes = [
        (RecordStep::DirectorySync, Scripted::Pass),
        (RecordStep::DirectorySync, on_state),
    ];
    let (ended, _) = scripted_run(
        &outcomes,
        |_| {},
        || provision.written(&lock, INSTANCE, draws()),
    );
    assert_eq!(ended, Err(Unprovisioned::Unconfirmed(File::HostKey, eio)));
    assert_eq!(provision.stand(&lock), [true, true, false]);
    assert_eq!(
        standing([true, true, false]),
        "of the three files these stand: the principal key file, the host key"
    );
    assert_eq!(standing([false; 3]), "none of the three files stands");
}

/// A provision that ends ahead of its first write leaves both directories as they stood: mappings that are
/// absent or of another instance, an assignment with no host key, a host key that is no 32 bytes, entropy that
/// refuses, and an instance the signer refuses.
#[test]
fn a_provision_refused_ahead_of_its_first_write_writes_nothing() {
    let refused = |plant: fn(&Rig),
                   instance: &str,
                   entropy: fn(&mut [u8; 16]) -> Result<(), EntropyError>| {
        let rig = Rig::new();
        let (provision, _) = rig.provision();
        plant(&rig);
        let lock = rig.lock();
        let before = rig.entries();
        let ended = provision.written(&lock, instance, entropy);
        assert_eq!(rig.entries(), before, "{ended:?}");
        ended
    };
    let unavailable = EntropyError::Unavailable { code: 5 };
    let none = |_: &Rig| {};
    let drawn = |bytes: &mut [u8; 16]| {
        bytes.fill(7);
        Ok(())
    };
    let unmapped = |rig: &Rig| fs::remove_file(rig.state.path("mappings")).unwrap();
    assert_eq!(
        refused(unmapped, INSTANCE, drawn),
        Err(Unprovisioned::Mappings)
    );
    let other = "i-0fffffffffffffff0";
    assert_eq!(refused(none, other, drawn), Err(Unprovisioned::Instance));
    let orphan = |rig: &Rig| drop(rig.state.file("assignment", &[0; 658], 0o600));
    assert_eq!(
        refused(orphan, INSTANCE, drawn),
        Err(Unprovisioned::Orphaned)
    );
    let short = |rig: &Rig| drop(rig.state.file("host.key", &[9; 31], 0o600));
    assert_eq!(
        refused(short, INSTANCE, no_draw),
        Err(Unprovisioned::HostKey)
    );
    let open = |rig: &Rig| drop(rig.state.file("host.key", &[9; 32], 0o640));
    assert_eq!(
        refused(open, INSTANCE, no_draw),
        Err(Unprovisioned::HostKey)
    );
    assert_eq!(
        refused(none, INSTANCE, |_| Err(EntropyError::Unavailable {
            code: 5
        })),
        Err(Unprovisioned::Entropy(unavailable))
    );
    let spaced = |rig: &Rig| {
        let mappings = Mappings {
            instance: "i 0123".into(),
            ..sample(None)
        };
        mappings.write(&rig.state.path("mappings")).unwrap();
    };
    assert_eq!(
        refused(spaced, "i 0123", drawn),
        Err(Unprovisioned::Assignment(AssignmentError::Field))
    );
}

/// PLACES-BEFORE-LOCK: a key file named as an entry the owner uses in its state directory, in any ASCII case,
/// or as a staging name anywhere, a record's own staging name among them, is refused, and so is a
/// configuration at such a place or at a relative path. Another name in the state directory is admitted. A
/// key file reached through a process's own view, by its path or through a link into it, is refused at the
/// path below the `proc` file system. A state directory that is absent and clients whose keys the ring refuses
/// are refused. No refusal writes a byte or takes the owner lock.
#[test]
fn a_configuration_whose_path_or_key_file_is_misplaced_is_refused_ahead_of_the_lock() {
    let rig = Rig::new();
    let host = Host::system();
    let state = rig.state.path("");
    let own = rig.files.path("principals.1");
    let (path, config) = rig.configured("owner.conf", &own, &[]);
    let before = rig.entries();
    let with_keys = |keys: PathBuf| {
        let config = Config {
            keys,
            ..config.clone()
        };
        Provision::admitted(&path, &config, &host).err()
    };
    let entries = [
        "bind.lock",
        "host.key",
        "assignment",
        "authority",
        "mappings",
        "soak-store",
        "HOST.KEY",
        "authority-refused-0a1b",
        "authority-unconfirmed-0a1b",
    ];
    for name in entries {
        let refused = with_keys(state.join(name));
        assert_eq!(refused, Some(Unplaced::Entry(Place::Keys)), "{name}");
    }
    for staged in [
        state.join("host.key.tmp"),
        state.join("authority.tmp"),
        rig.files.path("principals.TMP"),
    ] {
        let refused = with_keys(staged.clone());
        assert_eq!(refused, Some(Unplaced::Staging(Place::Keys)), "{staged:?}");
    }
    assert_eq!(with_keys(state.join("principals.1")), None);
    let at = |path: &Path| Provision::admitted(path, &config, &host).err();
    assert_eq!(
        at(&state.join("mappings")),
        Some(Unplaced::Entry(Place::Configuration))
    );
    assert_eq!(
        at(&rig.files.path("owner.conf.tmp")),
        Some(Unplaced::Staging(Place::Configuration))
    );
    assert_eq!(
        at(Path::new("owner.conf")),
        Some(Unplaced::Path(Place::Configuration))
    );
    let view = rig.files.path("view");
    symlink("/proc/self/cwd", &view).unwrap();
    for through in [
        PathBuf::from("/proc/self/cwd/principals.1"),
        view.join("principals.1"),
    ] {
        let refused = with_keys(through.clone());
        let below_proc = matches!(
            &refused,
            Some(Unplaced::Above(Place::Keys, at)) if at.starts_with("/proc")
        );
        assert!(below_proc, "{through:?}: {refused:?}");
    }
    fs::remove_file(&view).unwrap();
    let absent = Config {
        state: rig.files.path("absent"),
        ..config.clone()
    };
    assert_eq!(
        Provision::admitted(&path, &absent, &host).err(),
        Some(Unplaced::State(rig.files.path("absent")))
    );
    let twice = [("client.1", "11@10.0.0.12:4101")];
    let (twice_path, twice) = rig.configured("twice.conf", &own, &twice);
    assert_eq!(
        Provision::admitted(&twice_path, &twice, &host).err(),
        Some(Unplaced::Keys(KeysError::Ring(KeyError::Duplicate {
            principal: 11
        })))
    );
    fs::remove_file(&twice_path).unwrap();
    assert_eq!(rig.entries(), before, "a refusal writes nothing");
    assert!(!fs::exists(state.join("bind.lock")).unwrap(), "no lock");
}

/// The writer's rule for a later change, with the later writer played by the test: it writes a whole new key
/// file under a new name and then replaces the configuration, whose `keys` line names the new file. A start
/// that read the earlier configuration before the replacement still loads the key file that configuration
/// names, a start that reads behind it loads the new pair, and the later configuration does not load the
/// earlier key file.
#[test]
fn an_earlier_configuration_keeps_its_key_file_across_a_later_publication() {
    let rig = Rig::new();
    let (provision, earlier) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, INSTANCE, draws()), Ok([true; 3]));
    let principals = |config: &Config| -> Vec<u32> {
        config
            .clients
            .iter()
            .map(|client| client.principal)
            .collect()
    };
    let later_keys = rig.files.path("principals.2");
    let line = |principal: u32| {
        let digits: String = (lab_key(principal).iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{principal}={digits}\n")
    };
    let lines = [("client.1", "13@10.0.0.13:4101"), ("put", "11;13")];
    let text = rig.text(&later_keys, &lines);
    Mappings::write_bytes(&later_keys, (line(11) + &line(13)).as_bytes()).unwrap();
    Mappings::write_bytes(&rig.files.path("owner.conf"), text.as_bytes()).unwrap();
    let later = Config::load(&rig.files.path("owner.conf")).unwrap();
    assert_eq!(principals(&later), [11, 13]);
    let load = |config: &Config, keys: &Path| {
        PrincipalKeys::load(keys, &principals(config), &config.put).map(drop)
    };
    assert_eq!(load(&earlier, &earlier.keys), Ok(()));
    assert_eq!(load(&later, &later.keys), Ok(()));
    assert_eq!(
        load(&later, &earlier.keys),
        Err(KeysError::Ring(KeyError::Unknown { principal: 12 }))
    );
}
