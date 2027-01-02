//! The provision's cases: the places it refuses ahead of the lock, the three files it writes each only where
//! absent, and what it reports of a write that failed.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{
    File, Place, Places, Provision, Signs, Unplaced, Unprovisioned, identity, lab_assignment,
    lab_key, line, placed, removed_entry, standing, user,
};
use crate::bind::authority_tests::Setup;
use crate::bind::fixture::{acquired_once_free, make_fifo, once_free, would_block};
use crate::bind::mappings_tests::{eni, sample};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::bind::{
    DeviceKind, HeldDirectory, Host, KeptStaging, Mappings, NvmeBinding, OwnerLock, PROCFS_USER,
    ahead_of, identity_reach,
};
use crate::entropy::EntropyError;
use crate::exact_child::{self, ExactChild, Outcome};
use crate::failover::admission::{AdmissionError, admit};
use crate::failover::assignment::{Assignment, AssignmentError, Content};
use crate::failover::identity::Incarnation;
use crate::failover::records::Reach;
use crate::host::config::Config;
use crate::host::config::tests::{Scratch, VALID, edited};
use crate::host::keys::{KeysError, PrincipalKeys};
use crate::host::recover_reach_tests::mapped;
use crate::net::KeyError;

/// The instance and the volume of the sample mappings.
const INSTANCE: &str = "i-0123456789abcdef0";
const VOLUME: &str = "vol-0123456789abcdef0";

/// What the cases' assignments are signed for: the sample mappings' instance and boot, and a zone.
const HOST: Signs<'static> = Signs {
    instance: INSTANCE,
    boot: "6f2a9a1c-0000-4000-8000-000000000001",
    az: "lab-1a",
};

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

    /// Sets the mode of the state directory's entry `name`.
    fn mode(&self, name: &str, mode: u32) {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(self.state.path(name), mode).expect("the entry's mode");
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
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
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
    // The derivation by known answers, computed outside this crate: SHA-256 over the label and the principal's
    // four little-endian bytes.
    let hex = |key: [u8; 32]| -> String { key.iter().map(|byte| format!("{byte:02x}")).collect() };
    assert_eq!(
        hex(lab_key(11)),
        "d92af7e0dda61d47785784ab4946cfe0e4a51f04ff9d5c54293cb53fbcbe4304"
    );
    assert_eq!(
        hex(lab_key(0x0102_0304)),
        "9eeb6a41c99f04250d1e9a78eae69358246fd25a1f525ac373f6e69c3f8ba74c"
    );
    let verified = lock
        .verified_assignment()
        .expect("the host key verifies the assignment");
    let fields = verified.fields();
    assert_eq!(
        (&*fields.instance, &*fields.volume, &*fields.owner),
        (INSTANCE, VOLUME, INSTANCE)
    );
    // Admission takes the assignment for a shared volume where the zone it is given is the zone the
    // assignment was signed for, and refuses it for another zone.
    let zone = |az: &'static str| move || Ok(az.to_owned());
    let shared = (VOLUME, Reach::Shared);
    assert!(admit(&verified, INSTANCE, zone(HOST.az), shared).is_ok());
    let elsewhere = admit(&verified, INSTANCE, zone("lab-1b"), shared);
    assert_eq!(elsewhere.err(), Some(AdmissionError::Az));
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
    let (kept, reached) = scripted_run(&[], |_| {}, || again.written(&lock, HOST, no_draw));
    assert_eq!(kept, Ok([false; 3]));
    // A kept file is synced in its directory and neither staged nor renamed, which a replacement by the same
    // bytes would be: the run reaches the open and the sync of each kept file's directory and no other step.
    let steps: Vec<RecordStep> = reached.iter().map(|(step, _)| *step).collect();
    let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    assert_eq!(steps, [synced, synced, synced].concat(), "{reached:?}");
    assert_eq!(rig.entries(), before, "a second run changes no byte");
    // A run that finds the host key standing and no assignment draws nothing, signs under the key it reads
    // and writes the assignment alone, which the owner lock verifies under that key.
    fs::remove_file(rig.state.path("assignment")).unwrap();
    let wrote = again.written(&lock, HOST, no_draw);
    assert_eq!(wrote, Ok([false, false, true]));
    lock.verified_assignment()
        .expect("the kept host key verifies the assignment");
    assert_eq!(rig.entries(), before, "the host key stands as drawn");
    let unread = || panic!("a provision that ran to its end reads no file's name behind it");
    assert_eq!(
        line(wrote, unread),
        Ok("the principal key file kept, the host key kept, the assignment written".to_owned())
    );
    assert_eq!(
        line(Ok([true, false, true]), unread),
        Ok("the principal key file written, the host key kept, the assignment written".to_owned())
    );
}

/// ONLY-WHEN-ABSENT and KEPT-LOADS: a key file that stands is kept as it stands. One of other keys that the
/// key source loads for the configuration stays byte for byte, and the two files behind it are written. One
/// the key source refuses ends the provision ahead of its first write: the line names the file and the
/// loader's refusal, and neither directory changes.
#[test]
fn a_key_file_that_stands_is_kept_where_the_key_source_loads_it_and_ends_the_provision_where_not() {
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let other = format!("11={}\n12={}\n", "ab".repeat(32), "cd".repeat(32));
    drop(rig.files.file("principals.1", other.as_bytes(), 0o600));
    let lock = rig.lock();
    assert_eq!(
        provision.written(&lock, HOST, draws()),
        Ok([false, true, true])
    );
    assert_eq!(fs::read(&config.keys).unwrap(), other.as_bytes());

    let rig = Rig::new();
    let (provision, _) = rig.provision();
    drop(rig.files.file("principals.1", b"no key line\n", 0o600));
    let lock = rig.lock();
    let before = rig.entries();
    let ended = provision.written(&lock, HOST, draws());
    assert_eq!(ended, Err(Unprovisioned::KeptKeys(KeysError::Line(1))));
    assert_eq!(rig.entries(), before, "nothing is written");
    assert_eq!(
        line(ended, || provision.stand(&lock)),
        Err(
            "the principal key file that stands is one no start loads (Line(1)); it is kept as it stands \
             and nothing is written; of the three files these stand: the principal key file"
                .to_owned()
        )
    );
}

/// A link at any of the three staging names stops provisioning before the first write and remains in place.
#[test]
fn a_link_under_the_staging_name_of_a_file_to_write_ends_the_provision_with_nothing_written() {
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let lock = rig.lock();
    let target = rig.files.path("kept");
    fs::write(&target, b"an operator's file").unwrap();
    let staged = [
        (File::Keys, config.keys.with_file_name("principals.1.tmp")),
        (File::HostKey, rig.state.path("host.key.tmp")),
        (File::Assignment, rig.state.path("assignment.tmp")),
    ];
    for (file, link) in &staged {
        symlink(&target, link).unwrap();
        let before = rig.entries();
        let ended = provision.written(&lock, HOST, draws());
        assert_eq!(ended, Err(Unprovisioned::Staged(*file)));
        assert_eq!(rig.entries(), before, "nothing is written");
        assert_eq!(fs::read_link(link).unwrap(), target, "the link stands");
        fs::remove_file(link).unwrap();
    }
    let left = &staged[1].1;
    fs::write(left, [7; 32]).unwrap();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    assert!(!left.exists(), "the write removed its staging file");
    assert_eq!(fs::read(&target).unwrap(), b"an operator's file");
}

/// KEPT-LOADS: an assignment that stands and does not verify under the host key that stands ends the
/// provision ahead of its first write, with the three files as they stood, the key file's directory unsynced
/// and no byte changed. So does an assignment that verifies and names another volume than the mappings', and
/// one that names another zone than the host's.
#[test]
fn an_assignment_that_stands_and_does_not_verify_ends_the_provision_with_nothing_written() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let signed = fs::read(rig.state.path("assignment")).unwrap();
    let mut other = signed.clone();
    *other.last_mut().expect("an assignment's last byte") ^= 1;
    fs::write(rig.state.path("assignment"), &other).unwrap();
    let before = rig.entries();
    let (ended, reached) = scripted_run(&[], |_| {}, || provision.written(&lock, HOST, no_draw));
    assert!(
        matches!(
            ended,
            Err(Unprovisioned::KeptAssignment(AdmissionError::Assignment(_)))
        ),
        "{ended:?}"
    );
    assert!(
        reached.is_empty(),
        "no step of a write or a sync: {reached:?}"
    );
    assert_eq!(rig.entries(), before, "nothing is written");
    let text = line(ended, || provision.stand(&lock)).unwrap_err();
    let opening = "the assignment that stands is one no start of this host accepts (Assignment(";
    let closing = "); it is kept as it stands and nothing is written; of the three files these stand: the \
                   principal key file, the host key, the assignment";
    assert!(
        text.starts_with(opening) && text.ends_with(closing),
        "{text}"
    );
    fs::write(rig.state.path("assignment"), &signed).unwrap();
    assert_eq!(provision.written(&lock, HOST, no_draw), Ok([false; 3]));
    // The host's metadata now reports another zone than the assignment that stands was signed for: admission
    // refuses that assignment for its zone, so it is not kept.
    let before = rig.entries();
    let elsewhere = Signs {
        az: "lab-1b",
        ..HOST
    };
    let zone = Unprovisioned::KeptAssignment(AdmissionError::Az);
    assert_eq!(provision.written(&lock, elsewhere, no_draw), Err(zone));
    assert_eq!(rig.entries(), before, "nothing is written");
    // The mappings now record another volume than the assignment that stands was signed for.
    let mut moved = sample(None);
    let bound = moved.nvme.as_mut().expect("the sample's volume");
    bound.volume = "vol-0fedcba9876543210".into();
    moved.write(&rig.state.path("mappings")).unwrap();
    let before = rig.entries();
    let other = Unprovisioned::KeptAssignment(AdmissionError::Binding);
    assert_eq!(provision.written(&lock, HOST, no_draw), Err(other));
    assert_eq!(rig.entries(), before, "nothing is written");
}

/// KEPT-LOADS: an assignment that stands is held to the admission a start runs over it. One signed under the
/// host key that stands for this host's instance, volume and zone, whose deletion observation is absent or
/// reads that the volume is deleted with its instance, verifies and is one no start admits for a shared
/// volume: the provision ends ahead of its first write, with the missing key file unwritten, no step of a
/// write or a sync reached, no byte changed and the line of an assignment no start accepts. The same
/// assignment with the observation a start admits is kept, and over a mapping of instance reach, where
/// admission reads no observation, each of the three is kept.
#[test]
fn an_assignment_that_stands_with_a_deletion_observation_no_start_admits_is_not_kept() {
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let key = fs::read(rig.state.path("host.key")).unwrap();
    let key: [u8; 32] = key.try_into().expect("a host key of 32 bytes");
    let stand = |observed: Option<bool>| {
        let assignment = Assignment {
            delete_on_termination: observed,
            ..lab_assignment(HOST, VOLUME.into(), 1)
        };
        let signed = assignment.sign(&key).expect("the signer takes the fields");
        fs::write(rig.state.path("assignment"), signed).unwrap();
    };
    // The key file is missing, so a run that went on would publish it.
    fs::remove_file(&config.keys).unwrap();
    let bound = sample(None).nvme.expect("the sample's volume");
    let shared = identity_reach(bound.kind, bound.pci);
    assert_eq!(shared, Reach::Shared, "the sample mapping's reach");
    let refused = AdmissionError::DeleteOnTermination;
    for observed in [None, Some(true)] {
        stand(observed);
        let before = rig.entries();
        let written = || provision.written(&lock, HOST, no_draw);
        let (ended, reached) = scripted_run(&[], |_| {}, written);
        assert_eq!(
            ended,
            Err(Unprovisioned::KeptAssignment(refused)),
            "{observed:?}"
        );
        assert!(
            reached.is_empty(),
            "{observed:?}: no step of a write or a sync: {reached:?}"
        );
        assert_eq!(rig.entries(), before, "{observed:?}: nothing is written");
        // The refusal is the start's own: the host key verifies the assignment, and admission refuses it.
        let verified = lock.verified_assignment().expect("the assignment verifies");
        let zone = || Ok(HOST.az.to_owned());
        let start = admit(&verified, INSTANCE, zone, (VOLUME, shared));
        assert_eq!(start.err(), Some(refused), "{observed:?}");
        assert_eq!(
            line(ended, || provision.stand(&lock)),
            Err(
                "the assignment that stands is one no start of this host accepts (DeleteOnTermination); \
                 it is kept as it stands and nothing is written; of the three files these stand: the host \
                 key, the assignment"
                    .to_owned()
            ),
            "{observed:?}"
        );
    }
    stand(Some(false));
    assert_eq!(
        provision.written(&lock, HOST, no_draw),
        Ok([true, false, false]),
        "the observation a start admits"
    );
    // A mapping of instance reach: admission reads no deletion observation for it, and neither does the
    // provision.
    let mut local = sample(None);
    let bound = local.nvme.as_mut().expect("the sample's volume");
    (bound.kind, bound.pci) = (DeviceKind::Nvme, (0x1d0f, 0xcd01));
    assert_eq!(identity_reach(bound.kind, bound.pci), Reach::Instance);
    local.write(&rig.state.path("mappings")).unwrap();
    for observed in [None, Some(true)] {
        stand(observed);
        assert_eq!(
            provision.written(&lock, HOST, no_draw),
            Ok([false; 3]),
            "instance reach, {observed:?}"
        );
    }
}

/// ONLY-WHEN-ABSENT under the lock of the admitted directory, by its identity: a directory that took the
/// admitted one's path behind the admission is another directory, and under its lock the provision writes
/// nothing.
#[test]
fn a_directory_that_took_the_admitted_one_s_path_is_another_directory() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let state = rig.state.path("");
    let state = Path::new(state.to_str().unwrap().trim_end_matches('/'));
    let aside = rig.files.path("aside");
    fs::rename(state, &aside).unwrap();
    fs::DirBuilder::new().mode(0o700).create(state).unwrap();
    sample(None).write(&state.join("mappings")).unwrap();
    let lock = rig.lock();
    let before = rig.entries();
    assert_eq!(
        provision.written(&lock, HOST, draws()),
        Err(Unprovisioned::Lock)
    );
    assert_eq!(rig.entries(), before, "nothing is written");
    drop(lock);
    fs::remove_dir_all(&aside).unwrap();
}

/// The same under a directory made at the admitted one's path behind its removal: the provision holds the
/// admitted directory from its admission on, so the directory's device and inode numbers are given to no
/// later directory, and under the new directory's lock the provision writes nothing. A file system that
/// hands a removed directory's numbers to the next one would otherwise pass the new directory for the
/// admitted one; the case holds the provision to the descriptor itself, whichever file system it runs on.
#[test]
fn a_directory_made_behind_the_admitted_one_s_removal_is_another_directory() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let state = rig.state.path("");
    let state = Path::new(state.to_str().unwrap().trim_end_matches('/'));
    let admitted = fs::metadata(state).map(|state| (state.dev(), state.ino()));
    let admitted = admitted.unwrap();
    fs::remove_dir_all(state).unwrap();
    // The removed directory is still the one the provision holds, and no path names it.
    let held = provision.held.metadata().unwrap();
    assert_eq!(((held.dev(), held.ino()), held.nlink()), (admitted, 0));
    fs::DirBuilder::new().mode(0o700).create(state).unwrap();
    sample(None).write(&state.join("mappings")).unwrap();
    let lock = rig.lock();
    let before = rig.entries();
    assert_eq!(
        provision.written(&lock, HOST, draws()),
        Err(Unprovisioned::Lock)
    );
    // A reset's first step is the same comparison.
    let mut lock = lock;
    assert_eq!(
        provision.reset(&mut lock),
        Err(Unprovisioned::Lock.to_string())
    );
    assert_eq!(rig.entries(), before, "nothing is written");
    let made = fs::metadata(state).map(|state| (state.dev(), state.ino()));
    assert_ne!(
        made.unwrap(),
        admitted,
        "the held directory keeps its numbers"
    );
}

/// A reset empties the store directory the places were admitted against and no other: under a store
/// directory that took the store's name behind the admission, the reset ends ahead of its first removal, with
/// its own line, and the file of the new directory stands. A store directory made where none stood at the
/// admission, the admitted one, and none where the admitted one is removed, pass the comparison.
#[test]
fn a_reset_refuses_a_store_directory_that_took_the_name_behind_the_admission() {
    let rig = Rig::new();
    let store = rig.state.path("soak-store");
    let private = || {
        let mut private = fs::DirBuilder::new();
        private.mode(0o700);
        private
    };
    private().create(&store).unwrap();
    let (provision, _) = rig.provision();
    // The admitted store directory is moved out of the state directory, and another stands under its name.
    fs::rename(&store, rig.files.path("moved")).unwrap();
    private().create(&store).unwrap();
    fs::write(store.join("watermark"), b"kept").unwrap();
    let mut lock = rig.lock();
    let before = rig.entries();
    assert_eq!(provision.stored(&lock), Err(Unprovisioned::Store));
    let refused = "the store directory under the owner lock is another than the one the places were \
                   admitted against, or it cannot be read, and nothing is removed";
    assert_eq!(provision.reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(rig.entries(), before, "nothing is removed");
    assert_eq!(fs::read(store.join("watermark")).unwrap(), b"kept");
    drop(lock);

    // No store directory stood at this admission, and one is made since: no place was judged against one.
    let rig = Rig::new();
    let store = rig.state.path("soak-store");
    let (unstored, _) = rig.provision();
    private().create(&store).unwrap();
    let lock = rig.lock();
    assert_eq!(unstored.stored(&lock), Ok(()));
    // The admitted store directory itself, and then none.
    let (provision, _) = rig.provision();
    assert_eq!(provision.stored(&lock), Ok(()));
    fs::remove_dir(&store).unwrap();
    assert_eq!(provision.stored(&lock), Ok(()));
}

/// The same under a store directory made at the store's name behind the admitted one's removal: the
/// provision holds the admitted store directory from its admission on, as it holds the state directory, so
/// that directory's device and inode numbers are given to no later one, and the reset ends ahead of its
/// first removal with the store's line and the new directory's file standing. A file system that hands a
/// removed directory's numbers to the next one would otherwise pass the new store directory for the admitted
/// one; the case holds the provision to the descriptor itself, whichever file system it runs on.
#[test]
fn a_store_directory_made_behind_the_admitted_one_s_removal_is_another_directory() {
    let rig = Rig::new();
    let store = rig.state.path("soak-store");
    let private = || {
        let mut private = fs::DirBuilder::new();
        private.mode(0o700);
        private
    };
    private().create(&store).unwrap();
    let admitted = identity(&store).unwrap();
    let (provision, _) = rig.provision();
    fs::remove_dir(&store).unwrap();
    // The removed directory is still the one the provision holds, and no path names it.
    let held = (provision.store.as_ref())
        .expect("the provision holds the admitted store directory")
        .metadata()
        .unwrap();
    assert_eq!(((held.dev(), held.ino()), held.nlink()), (admitted, 0));
    private().create(&store).unwrap();
    fs::write(store.join("watermark"), b"kept").unwrap();
    let mut lock = rig.lock();
    let before = rig.entries();
    assert_eq!(provision.stored(&lock), Err(Unprovisioned::Store));
    assert_eq!(
        provision.reset(&mut lock),
        Err(Unprovisioned::Store.to_string())
    );
    assert_eq!(rig.entries(), before, "nothing is removed");
    assert_eq!(fs::read(store.join("watermark")).unwrap(), b"kept");
    assert_ne!(
        identity(&store).unwrap(),
        admitted,
        "the held directory keeps its numbers"
    );
}

/// A reset removes no entry that is the key file or the configuration under another name. A hard link stands
/// in for a second name a file system gives a file: a local record that is the key file's own file, and an
/// entry of a store directory made behind an admission that read none that is the key file's, or the
/// configuration's, each end the reset ahead of its first removal with a line that names the entry and the
/// file. With a file of its own under the same name the reset goes on and removes it.
#[test]
fn a_reset_removes_no_entry_that_is_the_key_file_or_the_configuration_under_another_name() {
    let rig = Rig::new();
    let keys = rig.files.path("principals.1");
    fs::write(&keys, b"a key file").unwrap();
    let (provision, _) = rig.provision();
    let config = rig.files.path("owner.conf");
    // The admission read no store directory; one is made behind it, as an owner's open makes it.
    let store = rig.state.path("soak-store");
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    let mut lock = rig.lock();
    let reset = |lock: &mut OwnerLock| provision.reset(lock);

    // The configuration is held by one descriptor and the key file by two, as its path names it and
    // under its name in the directory the admission judged, each with the numbers the descriptor reads,
    // which are the paths' numbers. The answer holds the files and not their names: a file that takes the
    // key file's name behind it is another file, and the held one reads as it did.
    let numbers = |path: &Path| identity(path).unwrap();
    crate::bind::CALLS.set(0);
    let held = provision.kept().unwrap();
    let opens = crate::bind::CALLS.replace(0);
    let pins = [&config, &keys].map(|path| {
        let flags = crate::bind::fixture::flags_at(path);
        flags
            .iter()
            .map(|flags| flags & libc::O_PATH != 0)
            .collect()
    });
    assert_eq!(
        (opens, pins),
        (3, [vec![true], vec![true, true]]),
        "(the bind module's bounded opens the answer made, whether each descriptor that names [the \
         configuration, the key file] holds `O_PATH`): an open through the standard library's options counts \
         nothing there"
    );
    let named: Vec<_> = (held.iter())
        .map(|(_, numbers, what)| (*numbers, *what))
        .collect();
    assert_eq!(
        named,
        [
            (numbers(&config), "the configuration"),
            (numbers(&keys), "the principal key file"),
            (numbers(&keys), "the principal key file")
        ]
    );
    let aside = rig.files.path("aside");
    fs::rename(&keys, &aside).unwrap();
    fs::write(&keys, b"another file").unwrap();
    let through = held[1].0.metadata().unwrap();
    let through = (through.dev(), through.ino());
    assert_eq!(
        (
            through == held[1].1,
            through == numbers(&aside),
            through == numbers(&keys)
        ),
        (true, true, false)
    );
    fs::rename(&aside, &keys).unwrap();
    drop(held);

    // A local record's name that links the key file's own file.
    let record = rig.state.path("authority-refused-0a1b");
    fs::hard_link(&keys, &record).unwrap();
    let before = rig.entries();
    let refused = "local records: the entry \"authority-refused-0a1b\" of the state directory is the \
                   principal key file under another name, which a reset keeps; nothing is removed";
    assert_eq!(reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(rig.entries(), before, "nothing is removed");
    // Two files of two inodes under the same names: the reset removes the record, as it did.
    fs::remove_file(&record).unwrap();
    fs::write(&record, b"a retained refusal").unwrap();
    assert_eq!(reset(&mut lock), Ok(1));
    assert!(!fs::exists(&record).unwrap(), "the record is removed");

    // The store directory made behind the admission, with a second name of the key file and then of the
    // configuration.
    for (file, what) in [
        (&keys, "the principal key file"),
        (&config, "the configuration"),
    ] {
        let entry = store.join("watermark");
        fs::hard_link(file, &entry).unwrap();
        let before = (rig.entries(), fs::read(&entry).unwrap());
        let refused = format!(
            "soak store: the entry \"watermark\" of the store directory is {what} under another name, \
             which a reset keeps; nothing is removed"
        );
        assert_eq!(reset(&mut lock), Err(refused), "{what}");
        assert_eq!((rig.entries(), fs::read(&entry).unwrap()), before, "{what}");
        fs::remove_file(&entry).unwrap();
    }
    // A file of its own in that store directory goes.
    fs::write(store.join("watermark"), b"a record").unwrap();
    assert_eq!(reset(&mut lock), Ok(1));
    assert_eq!(fs::read(&keys).unwrap(), b"a key file");
    for (file, what) in [
        (&config, "the configuration"),
        (&keys, "the principal key file"),
    ] {
        fs::write(&record, b"a retained refusal").unwrap();
        let before = rig.entries();
        let at = file.display().to_string();
        crate::bind::STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
            (asked == "fstat" && opened.to_string() == at).then_some(libc::ENOENT)
        })));
        let ended = reset(&mut lock);
        crate::bind::STAND_IN_READ.set(None);
        let absent = io::Error::from_raw_os_error(libc::ENOENT);
        let unread = format!(
            "{what} cannot be read, and nothing is removed: fstat of {} behind its open: {absent}",
            file.display()
        );
        assert_eq!(ended, Err(unread), "{what}");
        assert_eq!(rig.entries(), before, "{what}: nothing is removed");
    }
    assert_eq!(reset(&mut lock), Ok(1));
    // The key file's name as a link, made behind the admission, to an entry of the store directory: the reset
    // holds the file the link names, so the entry is the key file under another name and stays.
    let entry = store.join("watermark");
    fs::write(&entry, b"a key file behind a link").unwrap();
    fs::remove_file(&keys).unwrap();
    std::os::unix::fs::symlink(&entry, &keys).unwrap();
    let before = rig.entries();
    let refused = "soak store: the entry \"watermark\" of the store directory is the principal key file \
                   under another name, which a reset keeps; nothing is removed";
    assert_eq!(reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(rig.entries(), before, "nothing is removed");
    fs::remove_file(&entry).unwrap();
    // A key file that does not stand is not compared, and the reset goes on.
    fs::remove_file(&keys).unwrap();
    assert_eq!(provision.kept().map(|held| held.len()), Ok(1));
    assert_eq!(reset(&mut lock), Ok(0));
}

/// A reset empties the supervisor's record and the open file in place and counts neither as removed: each
/// keeps its name and its inode, so a supervisor that holds the record appends on from its new end, and a
/// state directory that holds neither gains neither. Ahead of the first removal each of the two names is held
/// to a regular file with one link that is no kept file: under the key file's own file at the open file's
/// name, under a record that has a second name, and under a directory at the record's name, the reset ends
/// with its line, the store's entry stands and no file is emptied, the file behind the second name among
/// them. A reset that removed the two files would leave the supervisor's later lines in a file no name
/// links, and one that emptied a file with a second name would lose the bytes that name holds.
#[test]
fn a_reset_empties_the_supervisor_s_two_record_files_in_place_and_refuses_a_kept_or_linked_file_under_either_name()
 {
    use std::io::Write;
    let rig = Rig::new();
    let keys = rig.files.path("principals.1");
    fs::write(&keys, b"a key file").unwrap();
    let (provision, _) = rig.provision();
    let store = rig.state.path("soak-store");
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    let (record, open) = (rig.state.path("supervisor"), rig.state.path("open"));
    let mut lock = rig.lock();
    assert_eq!(provision.reset(&mut lock), Ok(0));
    let stand = |path: &Path| fs::exists(path).unwrap();
    assert_eq!((stand(&record), stand(&open)), (false, false));

    let mut supervisor = fs::OpenOptions::new();
    let mut supervisor = supervisor.append(true).create(true).open(&record).unwrap();
    supervisor.write_all(b"start volume=vol-0a\n").unwrap();
    fs::write(&open, b"open volume=vol-0a\n").unwrap();
    fs::write(store.join("watermark"), b"a record").unwrap();
    let numbers = [identity(&record).unwrap(), identity(&open).unwrap()];
    assert_eq!(
        provision.reset(&mut lock),
        Ok(1),
        "the store's entry alone is removed"
    );
    assert_eq!(fs::read(&record).unwrap(), b"");
    assert_eq!(fs::read(&open).unwrap(), b"");
    assert_eq!(
        [identity(&record).unwrap(), identity(&open).unwrap()],
        numbers
    );
    supervisor.write_all(b"end volume=vol-0a\n").unwrap();
    assert_eq!(fs::read(&record).unwrap(), b"end volume=vol-0a\n");

    fs::write(store.join("watermark"), b"a record").unwrap();
    fs::remove_file(&open).unwrap();
    fs::hard_link(&keys, &open).unwrap();
    let before = rig.entries();
    let refused = "supervisor's records: the entry \"open\" of the state directory is the principal key \
                   file under another name, which a reset keeps; nothing is removed";
    assert_eq!(provision.reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(rig.entries(), before, "nothing is removed or emptied");
    assert_eq!(fs::read(store.join("watermark")).unwrap(), b"a record");

    fs::remove_file(&open).unwrap();
    let copy = rig.files.path("supervisor.kept");
    fs::hard_link(&record, &copy).unwrap();
    let before = rig.entries();
    let refused = "supervisor's records: the entry \"supervisor\" of the state directory has more than one \
                   link, and a reset empties it in place; nothing is removed";
    assert_eq!(provision.reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(rig.entries(), before, "nothing is removed or emptied");
    assert_eq!(fs::read(&copy).unwrap(), b"end volume=vol-0a\n");
    fs::remove_file(&copy).unwrap();

    fs::remove_file(&record).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&record).unwrap();
    let refused = "supervisor's records: the entry \"supervisor\" of the state directory is no regular \
                   file, and a reset empties records alone; nothing is removed";
    assert_eq!(provision.reset(&mut lock), Err(refused.to_owned()));
    assert_eq!(fs::read(store.join("watermark")).unwrap(), b"a record");
}

/// A reset refuses where the configuration no longer stands at its path. The loader read it there ahead of
/// the admission, so a path that links nothing is a configuration moved since, and one moved under a local
/// record's name is a file the reset would remove with no numbers to tell it by. The reset ends ahead of its
/// first removal with a line that names the configuration, and the moved file, the store's entry and both
/// directories stand byte for byte. With the configuration back at its path the reset removes the store's
/// entry and a record of its own under that name, and the configuration stands. The key file never stood in
/// this case, which a reset still passes.
#[test]
fn a_reset_refuses_where_the_configuration_no_longer_stands_at_its_path() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let config = rig.files.path("owner.conf");
    let store = rig.state.path("soak-store");
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    fs::write(store.join("watermark"), b"a record").unwrap();
    let mut lock = rig.lock();
    // The configuration is moved under a local record's name behind the admission.
    let moved = rig.state.path("authority-refused-0a1b");
    let text = fs::read(&config).unwrap();
    fs::rename(&config, &moved).unwrap();
    let before = rig.entries();
    let ended = provision.reset(&mut lock);
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        ended,
        Err(format!(
            "the configuration cannot be read, and nothing is removed: {absent}"
        ))
    );
    assert_eq!(rig.entries(), before, "nothing is removed");
    assert_eq!(fs::read(&moved).unwrap(), text, "the moved configuration");
    assert_eq!(fs::read(store.join("watermark")).unwrap(), b"a record");
    fs::rename(&moved, &config).unwrap();
    fs::write(&moved, b"a retained refusal").unwrap();
    assert_eq!(provision.reset(&mut lock), Ok(2));
    assert_eq!(fs::read(&config).unwrap(), text, "the configuration stands");
    assert!(!fs::exists(&moved).unwrap(), "the record is removed");
}

/// ONLY-WHEN-ABSENT under the lock of the admitted state directory alone: under another directory's owner
/// lock the provision ends ahead of its first write, and both hosts' directories stand as they stood.
#[test]
fn a_provision_under_another_directory_s_lock_writes_nothing() {
    let (rig, other) = (Rig::new(), Rig::new());
    let (provision, _) = rig.provision();
    let lock = other.lock();
    let before = [rig.entries(), other.entries()];
    let ended = provision.written(&lock, HOST, draws());
    assert_eq!(ended, Err(Unprovisioned::Lock));
    assert_eq!([rig.entries(), other.entries()], before);
    // The line reads no file's name: the two files of the state directory are read through the lock.
    let unread = || panic!("the lock is another directory's");
    assert_eq!(
        line(ended, unread),
        Err(
            "the owner lock is of another directory than the state directory whose places were admitted, \
             or its directory cannot be read"
                .to_owned()
        )
    );
}

/// ONE-WRITER: each file is staged under its name with the staging suffix, a regular file closed to group and
/// others: each `.tmp` name appears after the write step, and at the rename it identifies a regular file with
/// mode `0o600` and the complete destination contents, the key file first, then the host key, then the
/// assignment. A
/// stale staging file that a cut write left, open to others and with bytes, is unlinked and never written
/// through: the staging file is a new one.
#[test]
fn each_file_is_staged_closed_and_empty_ahead_of_its_first_byte_the_key_file_first() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    drop(rig.state.file("host.key.tmp", &[9; 32], 0o644));
    let named = Rc::new(RefCell::new(Vec::new()));
    let staged = Rc::new(RefCell::new(Vec::new()));
    let dirs = [rig.files.path(""), rig.state.path("")];
    let (seen_named, seen_staged) = (Rc::clone(&named), Rc::clone(&staged));
    let observe = move |at| {
        let seen = match at {
            RecordStep::Write => &seen_named,
            RecordStep::Rename => &seen_staged,
            _ => return,
        };
        for (name, mode, bytes) in dirs.iter().flat_map(|dir| listed(dir)) {
            if name.to_str().is_some_and(|name| name.ends_with(".tmp")) {
                seen.borrow_mut().push((name, mode, bytes));
            }
        }
    };
    let (wrote, _) = scripted_run(&[], observe, || provision.written(&lock, HOST, draws()));
    assert_eq!(wrote, Ok([true; 3]));
    assert_eq!(
        *named.borrow(),
        Vec::new(),
        "the file under write has no name"
    );
    let regular = libc::S_IFREG | 0o600;
    let places = [
        ("principals.1.tmp", rig.files.path("principals.1")),
        ("host.key.tmp", rig.state.path("host.key")),
        ("assignment.tmp", rig.state.path("assignment")),
    ];
    let expected: Vec<(OsString, u32, Vec<u8>)> = places
        .map(|(name, place)| (OsString::from(name), regular, fs::read(place).unwrap()))
        .into();
    assert_eq!(*staged.borrow(), expected);
}

/// `CUT_CASE` must match the full test name because `ExactChild` passes it to `--exact`.
const CUT_CASE: &str = "host::provision::tests::a_provision_that_exits_behind_a_staging_link_under_a_mask_that_clears_the_owner_s_read_bit_leaves_mode_0600_and_the_next_provision_completes";
const CUT_CONF: &str = "KESTRIKE_PROVISION_CUT_CONF";
const CUT_STATE: &str = "KESTRIKE_PROVISION_CUT_STATE";
/// `CUT_AT` selects the rename where the child exits, counting from 1.
const CUT_AT: &str = "KESTRIKE_PROVISION_CUT_AT";
/// A child that reaches its cut exits with this status. A child whose case fails exits with libtest's 101.
const CUT_STATUS: i32 = 86;

/// If the child exits after linking the staging file and before renaming it, umask 0400 still leaves a
/// regular file with mode 0600 and a link count of 1.
#[test]
fn a_provision_that_exits_behind_a_staging_link_under_a_mask_that_clears_the_owner_s_read_bit_leaves_mode_0600_and_the_next_provision_completes()
 {
    if exact_child::is_child(CUT_CASE) {
        exact_child::report(&exact_child::entered(CUT_CASE));
        let env = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("{key} is set"));
        let conf = PathBuf::from(env(CUT_CONF));
        let at: usize = env(CUT_AT).parse().expect("the rename's number");
        let config = Config::load(&conf).expect("the parent's configuration");
        let provision = Provision::admitted(&conf, &config, &Host::system()).expect("the places");
        let lock = OwnerLock::acquire(Path::new(&env(CUT_STATE))).expect("the state lock");
        // SAFETY: `umask` reads no memory, and this child runs this one case.
        unsafe { libc::umask(0o400) };
        let witness = Path::new(&env(CUT_STATE)).join("mask-witness");
        let mut create = fs::OpenOptions::new();
        create.write(true).create_new(true).mode(0o600);
        let made = create.open(&witness).expect("the witness is created");
        let narrowed = made.metadata().expect("the witness's mode").mode() & 0o7777;
        fs::remove_file(&witness).expect("the witness is removed");
        assert_eq!(
            narrowed, 0o200,
            "a create at mode 0600 in the state directory under the mask, with no change of mode behind it"
        );
        let mut renames = 0;
        let observe = move |step| {
            renames += usize::from(step == RecordStep::Rename);
            if step == RecordStep::Rename && renames == at {
                // SAFETY: `_exit` bypasses the writer's cleanup, leaving the staging file linked.
                unsafe { libc::_exit(CUT_STATUS) }
            }
        };
        let (ended, _) = scripted_run(&[], observe, || provision.written(&lock, HOST, draws()));
        panic!("the provision passed rename {at}: {ended:?}");
    }
    let cuts = [
        ("host.key.tmp", "2", [false, true, true]),
        ("assignment.tmp", "3", [false, false, true]),
    ];
    for (staged, at, wrote) in cuts {
        let rig = Rig::new();
        let (provision, _) = rig.provision();
        let (conf, state) = (rig.files.path("owner.conf"), rig.state.path(""));
        let env = [
            (CUT_CONF, conf.as_os_str()),
            (CUT_STATE, state.as_os_str()),
            (CUT_AT, std::ffi::OsStr::new(at)),
        ];
        let child = ExactChild::spawn(CUT_CASE, &env).expect("the child starts");
        let outcome = child.finish(Instant::now() + Duration::from_secs(60));
        let cut = |outcome: &Outcome| match outcome {
            Outcome::Failed { status, .. } => status.code() == Some(CUT_STATUS),
            _ => false,
        };
        assert!(
            cut(&outcome),
            "{staged}: the child exits at its cut: {outcome:?}"
        );
        let left = fs::symlink_metadata(rig.state.path(staged))
            .map(|meta| (meta.is_file(), meta.mode() & 0o7777, meta.nlink()))
            .map_err(|error| error.kind());
        let lock = rig.lock();
        let again = provision.written(&lock, HOST, draws());
        let mut stages: Vec<OsString> = fs::read_dir(&state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_str().is_some_and(|name| name.ends_with(".tmp")))
            .collect();
        stages.sort();
        assert_eq!(
            (left, again, stages),
            (Ok((true, 0o600, 1)), Ok(wrote), Vec::new()),
            "{staged}: the staging file the cut left, the next provision, the staging files behind it"
        );
        lock.verified_assignment()
            .expect("the host key verifies the assignment");
    }
}

/// ONLY-WHEN-ABSENT at the publication itself, for `file`, whose publication is the provision's rename
/// number `at`, counted from the key file's: another party's file takes the name as that rename is reached,
/// behind the look that found the name absent. The file stays byte for byte, the provision ends there with
/// the name reported as taken and the file as kept, no staging file is left, nothing is written behind it,
/// `stand` is what stands and `standing` the files the line names.
fn taken_in_the_window(file: File, at: usize, stand: [Option<bool>; 3], standing: &str) {
    const OTHER: &[u8] = b"another party's file";
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let lock = rig.lock();
    let taken = match file {
        File::Keys => config.keys.clone(),
        _ => rig.state.path("host.key"),
    };
    let (plant, mut renames) = (taken.clone(), 0);
    // Another party's write, by the name alone: it takes no lock and runs no step of the record writer.
    let observe = move |step| {
        renames += usize::from(step == RecordStep::Rename);
        if step == RecordStep::Rename && renames == at {
            fs::write(&plant, OTHER).unwrap();
        }
    };
    let written = || provision.written(&lock, HOST, draws());
    let (ended, reached) = scripted_run(&[], observe, written);
    assert_eq!(ended, Err(Unprovisioned::Taken(file)));
    assert_eq!(fs::read(&taken).unwrap(), OTHER, "byte for byte");
    assert_eq!(provision.stand(&lock), stand);
    let staged = |(name, _, _): &(OsString, u32, Vec<u8>)| {
        name.to_str().is_some_and(|name| name.ends_with(".tmp"))
    };
    let left = rig.entries();
    assert!(
        !left.iter().flatten().any(staged),
        "no staging file is left: {left:?}"
    );
    assert_eq!(
        reached.last(),
        Some(&(RecordStep::Rename, None)),
        "nothing is written behind the taken name"
    );
    assert_eq!(
        line(ended, || provision.stand(&lock)),
        Err(format!(
            "{file} is not written: a file took its name during the run and is kept as it stands; \
             nothing replaced it and nothing is written behind it; of the three files these stand: \
             {standing}"
        ))
    );
}

/// A file that takes the key file's name between the look and the key file's publication is kept, and the
/// provision writes neither file of the state directory.
#[test]
fn a_file_that_takes_the_key_file_s_name_behind_the_look_is_kept_and_ends_the_provision() {
    let stand = [Some(true), Some(false), Some(false)];
    taken_in_the_window(File::Keys, 1, stand, "the principal key file");
}

/// A file that takes the host key's name in the state directory between the look and the host key's
/// publication is kept: the key file written ahead of it stands, and no assignment is signed under another
/// party's key.
#[test]
fn a_file_that_takes_the_host_key_s_name_behind_the_look_is_kept_and_ends_the_provision() {
    let stand = [Some(true), Some(true), Some(false)];
    let standing = "the principal key file, the host key";
    taken_in_the_window(File::HostKey, 2, stand, standing);
}

/// WHAT-STANDS for a write that failed ahead of its rename over another writer's file: that writer's file
/// takes the key file's name as this run's file sync is reached, and the sync fails, so the run reaches no
/// rename and publishes nothing. The file under the name is the other writer's, byte for byte, and the line
/// says that a file stands behind a failed write of this run, that the write may have published nothing and
/// that the file is compared before any removal: it names the file neither as this run's publication nor as
/// one to remove, and nothing is written behind it.
#[test]
fn a_failed_write_over_another_writer_s_file_is_not_reported_as_this_run_s_publication() {
    const OTHER: &[u8] = b"another writer's file";
    let rig = Rig::new();
    let (provision, config) = rig.provision();
    let lock = rig.lock();
    let plant = config.keys.clone();
    // Another writer's write, by the name alone: it takes no lock and runs no step of the record writer.
    let observe = move |step| {
        if step == RecordStep::FileSync {
            fs::write(&plant, OTHER).unwrap();
        }
    };
    let outcomes = [(RecordStep::FileSync, Scripted::Errno(libc::EIO))];
    let written = || provision.written(&lock, HOST, draws());
    let (ended, reached) = scripted_run(&outcomes, observe, written);
    let eio = io::Error::from_raw_os_error(libc::EIO).to_string();
    assert_eq!(
        ended,
        Err(Unprovisioned::Unconfirmed(File::Keys, eio.clone()))
    );
    assert!(
        !reached.iter().any(|(step, _)| *step == RecordStep::Rename),
        "the failed write reached no rename: {reached:?}"
    );
    assert_eq!(fs::read(&config.keys).unwrap(), OTHER, "byte for byte");
    assert_eq!(
        provision.stand(&lock),
        [Some(true), Some(false), Some(false)],
        "nothing is written behind the failed write"
    );
    let text = line(ended, || provision.stand(&lock)).unwrap_err();
    assert_eq!(
        text,
        format!(
            "the principal key file stands under its name behind a write of this run that failed: {eio}; \
             the write may have published nothing, so the file may be another writer's: it is reported \
             neither as absent nor as this run's publication, a later run's sync of its directory does \
             not prove it, and it is compared with what its writer holds before any removal; of the \
             three files these stand: the principal key file"
        )
    );
    for advice in ["remove it", "run init again", "publication is unconfirmed"] {
        assert!(!text.contains(advice), "{advice:?} in: {text}");
    }
}

/// WHAT-STANDS: a staging file that cannot be created, a file sync that fails and a rename that fails each
/// leave the key file's name linking nothing and are reported as not written. A directory sync that fails
/// behind the key file's rename leaves the file standing and is reported as a file that stands behind a
/// failed write, with nothing written
/// behind it; a run whose sync of the kept file's directory fails reports the file as kept; the next run keeps the
/// file, syncs its directory first and writes the two files behind it. On a second host, a failure at the
/// host key and at the assignment, of its staging file and of the sync behind its rename, stops the provision
/// with the files ahead of it standing, and the run behind the last of them writes nothing and leaves an
/// assignment the host key verifies. Each line says why the provision ended and which files stand.
#[test]
fn a_write_that_failed_is_reported_by_what_its_name_links_and_stops_the_provision() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let run = |outcomes: &[(RecordStep, Scripted)]| {
        scripted_run(outcomes, |_| {}, || provision.written(&lock, HOST, draws()))
    };
    let text = |errno| io::Error::from_raw_os_error(errno).to_string();
    let (eio, denied) = (text(libc::EIO), text(libc::EACCES));
    let (ended, _) = run(&[(RecordStep::Create, Scripted::Errno(libc::EACCES))]);
    let unwritten = Unprovisioned::Unwritten(File::Keys, denied.clone());
    assert_eq!(ended, Err(unwritten));
    assert_eq!(provision.stand(&lock), [Some(false); 3]);
    assert_eq!(
        line(ended, || provision.stand(&lock)),
        Err(format!(
            "the principal key file is not written: {denied}; none of the three files stands"
        ))
    );
    for step in [RecordStep::FileSync, RecordStep::Rename] {
        let (ended, _) = run(&[(step, Scripted::Errno(libc::EIO))]);
        let unwritten = Unprovisioned::Unwritten(File::Keys, eio.clone());
        assert_eq!(ended, Err(unwritten), "{step:?}");
        assert_eq!(provision.stand(&lock), [Some(false); 3], "{step:?}");
    }
    let unconfirmed = Unprovisioned::Unconfirmed(File::Keys, eio.clone());
    let stands = [Some(true), Some(false), Some(false)];
    let files = fs::metadata(rig.files.path("")).unwrap();
    let on_files = Scripted::ErrnoOn {
        errno: libc::EIO,
        device: files.dev(),
        inode: files.ino(),
    };
    // The sync behind the rename fails, and then the sync of the kept file's directory: each is the sync of
    // the key file's own directory and not of the state directory. The first is a file under the name behind
    // a failed write, whose line tells no one to remove it, since the write's error does not say that its
    // rename completed; the second is a file this run only kept, and its line tells no one to remove it.
    let (ended, _) = run(&[(RecordStep::DirectorySync, on_files)]);
    assert_eq!(ended, Err(unconfirmed.clone()), "written");
    assert_eq!(provision.stand(&lock), stands, "written");
    assert_eq!(
        line(ended, || provision.stand(&lock)),
        Err(format!(
            "the principal key file stands under its name behind a write of this run that failed: {eio}; \
             the write may have published nothing, so the file may be another writer's: it is reported \
             neither as absent nor as this run's publication, a later run's sync of its directory does \
             not prove it, and it is compared with what its writer holds before any removal; of the \
             three files these stand: the principal key file"
        )),
        "written"
    );
    let (ended, _) = run(&[(RecordStep::DirectorySync, on_files)]);
    let unsynced = Unprovisioned::Unsynced(File::Keys, eio.clone());
    assert_eq!(ended, Err(unsynced), "kept");
    assert_eq!(provision.stand(&lock), stands, "kept");
    assert_eq!(
        line(ended, || provision.stand(&lock)),
        Err(format!(
            "the principal key file stands and is kept as it stood, and this run's sync of its directory \
             failed: {eio}; this failure is no ground to remove it, since init writes no kept file again as \
             it was, and where an earlier run reported a failed write under this file's name, that \
             run's line stands; the next run syncs its directory again, and nothing is written behind it \
             in this run; of the three files these stand: the principal key file"
        )),
        "kept"
    );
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
    let run = |outcomes: &[(RecordStep, Scripted)]| {
        let written = || provision.written(&lock, HOST, draws());
        let (ended, _) = scripted_run(outcomes, |_| {}, written);
        (ended, provision.stand(&lock))
    };
    let (pass, refuse) = (Scripted::Pass, Scripted::Errno(libc::EACCES));
    let (create, sync) = (RecordStep::Create, RecordStep::DirectorySync);
    let two = [Some(true), Some(true), Some(false)];
    // Each row: the outcomes scripted for one run, how that run ends and what stands behind it.
    type Row<'r> = (
        &'r [(RecordStep, Scripted)],
        Unprovisioned,
        [Option<bool>; 3],
    );
    let rows: [Row<'_>; 4] = [
        (
            &[(create, pass), (create, refuse)],
            Unprovisioned::Unwritten(File::HostKey, denied.clone()),
            stands,
        ),
        (
            &[(sync, pass), (sync, on_state)],
            Unprovisioned::Unconfirmed(File::HostKey, eio.clone()),
            two,
        ),
        (
            &[(create, refuse)],
            Unprovisioned::Unwritten(File::Assignment, denied),
            two,
        ),
        (
            &[(sync, pass), (sync, pass), (sync, on_state)],
            Unprovisioned::Unconfirmed(File::Assignment, eio.clone()),
            [Some(true); 3],
        ),
    ];
    for (outcomes, ended, stand) in rows {
        assert_eq!(run(outcomes), (Err(ended.clone()), stand), "{ended:?}");
    }
    // The three files stand. A kept host key whose directory's sync fails is reported as kept, apart from the
    // host key this host's second run wrote, and its bytes stay.
    let host_key = fs::read(rig.state.path("host.key")).unwrap();
    assert_eq!(
        run(&[(sync, pass), (sync, on_state)]),
        (
            Err(Unprovisioned::Unsynced(File::HostKey, eio.clone())),
            [Some(true); 3]
        )
    );
    assert_eq!(fs::read(rig.state.path("host.key")).unwrap(), host_key);
    assert_eq!(
        line(
            Err(Unprovisioned::Unconfirmed(File::HostKey, eio.clone())),
            || two
        ),
        Err(format!(
            "the host key stands under its name behind a write of this run that failed: {eio}; the write \
             may have published nothing, so the file may be another writer's: it is reported neither as \
             absent nor as this run's publication, a later run's sync of its directory does not prove \
             it, and it is compared with what its writer holds before any removal; of the three files \
             these stand: the principal key file, the host key"
        ))
    );
    assert_eq!(provision.written(&lock, HOST, no_draw), Ok([false; 3]));
    lock.verified_assignment()
        .expect("the host key verifies the assignment signed behind the failures");
    assert_eq!(
        standing([Some(true), Some(true), Some(false)]),
        "of the three files these stand: the principal key file, the host key"
    );
    assert_eq!(standing([Some(false); 3]), "none of the three files stands");
    assert_eq!(
        standing([None, Some(true), Some(false)]),
        "of the three files these stand: the host key; the names of these cannot be read: the principal \
         key file"
    );
}

/// WHAT-STANDS for a name that cannot be read. A key file whose look fails otherwise than by finding nothing
/// ends the provision ahead of its first write. A key file whose write fails and whose look behind the
/// failure fails too is reported as unread, and neither as written nor as absent. The look is the
/// provision's own, by the key file's name through the descriptor it holds of the key file's directory, so
/// the case fails the read behind that look by the script: over a key file that stands, and behind a write
/// whose sync of the directory failed with the file under its name.
#[test]
fn a_key_file_whose_name_cannot_be_read_is_reported_as_unread_and_never_as_absent() {
    // From its call on, the read behind a look at the key file's name fails with `EIO`.
    let unread = || {
        crate::bind::STAND_IN_READ.set(Some(Box::new(|asked, opened| {
            (asked == "fstat" && opened.to_string() == "principals.1").then_some(libc::EIO)
        })));
    };
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    drop(rig.files.file("principals.1", b"a key file", 0o600));
    let lock = rig.lock();
    let before = rig.entries();
    unread();
    let ended = provision.written(&lock, HOST, draws());
    crate::bind::STAND_IN_READ.set(None);
    assert_eq!(ended, Err(Unprovisioned::Look(File::Keys)));
    assert_eq!(rig.entries(), before);

    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let files = fs::metadata(rig.files.path("")).unwrap();
    let on_files = Scripted::ErrnoOn {
        errno: libc::EIO,
        device: files.dev(),
        inode: files.ino(),
    };
    let once = Cell::new(false);
    let observe = move |at| {
        if at == RecordStep::DirectorySync && !once.replace(true) {
            unread();
        }
    };
    let outcomes = [(RecordStep::DirectorySync, on_files)];
    let written = || provision.written(&lock, HOST, draws());
    let (ended, _) = scripted_run(&outcomes, observe, written);
    let failed = io::Error::from_raw_os_error(libc::EIO).to_string();
    assert_eq!(
        ended,
        Err(Unprovisioned::Unread(
            File::Keys,
            failed.clone(),
            failed.clone()
        ))
    );
    let stood = line(ended, || provision.stand(&lock));
    crate::bind::STAND_IN_READ.set(None);
    assert_eq!(
        stood,
        Err(format!(
            "the write or the sync of the principal key file failed ({failed}) and its name cannot be read \
             behind it ({failed}), so whether it stands is unknown; it is not reported as absent; \
             none of the three files is read as standing; the names of these cannot be read: the principal \
             key file"
        ))
    );
}

/// A provision that ends ahead of its first write leaves both directories as they stood: a state directory
/// whose mode the owner lock's check refuses, mappings that are
/// absent, that group or others can write or that are of another instance, an assignment with no host key, a
/// host key that is no 32 bytes, entropy that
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
        let ended = provision.written(&lock, Signs { instance, ..HOST }, entropy);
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
    // Mappings that another user can write, by the group's bit and then by the others': the volume they name
    // is no word to sign for, and the file the binder wrote closed to both is the control.
    for mode in [0o620, 0o602, 0o622] {
        let writable: fn(&Rig) = match mode {
            0o620 => |rig: &Rig| rig.mode("mappings", 0o620),
            0o602 => |rig: &Rig| rig.mode("mappings", 0o602),
            _ => |rig: &Rig| rig.mode("mappings", 0o622),
        };
        assert_eq!(
            refused(writable, INSTANCE, drawn),
            Err(Unprovisioned::Mappings),
            "{mode:o}"
        );
    }
    let closed = Rig::new();
    closed.mode("mappings", 0o600);
    let (provision, _) = closed.provision();
    let wrote = provision.written(&closed.lock(), HOST, draws());
    assert_eq!(wrote, Ok([true; 3]), "mappings closed to group and others");
    let grouped = |rig: &Rig| {
        let group = fs::Permissions::from_mode(0o750);
        fs::set_permissions(rig.state.path(""), group).unwrap();
    };
    assert_eq!(
        refused(grouped, INSTANCE, drawn),
        Err(Unprovisioned::Directory(AdmissionError::StateDirectory))
    );
    let other = "i-0fffffffffffffff0";
    assert_eq!(refused(none, other, drawn), Err(Unprovisioned::Instance));
    // Mappings of an earlier boot than the host's: nothing is drawn, signed or written from them.
    let earlier = |rig: &Rig| {
        let mappings = Mappings {
            boot: "6f2a9a1c-0000-4000-8000-000000000000".into(),
            ..sample(None)
        };
        mappings.write(&rig.state.path("mappings")).unwrap();
    };
    assert_eq!(
        refused(earlier, INSTANCE, no_draw),
        Err(Unprovisioned::Boot)
    );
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

/// PLACES-BEFORE-LOCK: a key file named as an entry the owner uses in its state directory, in any ASCII case
/// and under any spelling of that directory, as a file of the store directory,
/// or as a staging name anywhere, a record's own staging name among them, is refused, and so is a
/// configuration at such a place or at a relative path. Another name in the state directory is admitted, and
/// so is an entry's name in another directory. A path that runs through a link whose name `init` or `reset`
/// removes is refused, and the link stands. A
/// key file reached through a directory another user can write, or through a process's own view, by its path
/// or through a link into it, is refused at that directory or at the path below the `proc` file system. A state directory that is absent and clients whose keys the ring refuses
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
        "supervisor",
        "open",
        "report",
        "kill",
        "page-requests",
        "cell-unstopped",
        "CELL-UNSTOPPED.4242.aside",
        "Cell-UnstoppedBackup",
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
    // The state directory reached under another spelling is the state directory still.
    let alias = rig.files.path("alias");
    symlink(&state, &alias).unwrap();
    assert_eq!(
        with_keys(alias.join("host.key")),
        Some(Unplaced::Entry(Place::Keys))
    );
    fs::remove_file(&alias).unwrap();
    assert_eq!(with_keys(rig.files.path("mappings")), None);
    // A file at or below the store directory, which a reset empties; a directory beside it whose name the
    // store directory's opens is another directory.
    let store = state.join("soak-store");
    let (below, beside) = (store.join("below"), state.join("soak-store-2"));
    for dir in [&store, &below, &beside] {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    for dir in [&store, &below] {
        assert_eq!(
            with_keys(dir.join("principals.1")),
            Some(Unplaced::Store(Place::Keys)),
            "{dir:?}"
        );
    }
    assert_eq!(with_keys(beside.join("principals.1")), None);
    for dir in [&below, &beside] {
        fs::remove_dir(dir).unwrap();
    }
    // A name of the state directory that is not plain ASCII, or that ends in a period or a space, which a
    // directory that folds names could resolve to an entry of the owner's; the same name elsewhere is a name.
    for spelled in ["ho\u{17f}t.key", "principals.1.", "principals.1 "] {
        assert_eq!(
            with_keys(state.join(spelled)),
            Some(Unplaced::Spelling(Place::Keys)),
            "{spelled:?}"
        );
    }
    assert_eq!(with_keys(rig.files.path("ho\u{17f}t.key")), None);
    // A store directory whose identity cannot be read refuses the configuration: it is not taken for no
    // store, behind which a file inside it would be admitted.
    fs::remove_dir(&store).unwrap();
    symlink("soak-store", &store).unwrap();
    assert!(
        matches!(with_keys(own.clone()), Some(Unplaced::State(at)) if at.ends_with("soak-store")),
        "a store directory that cannot be read"
    );
    fs::remove_file(&store).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    // A path that runs through an entry of the state directory under a name the commands remove: a link
    // under a local record's name and one under a staging name. A link under a name that opens with the
    // mark of the boot's, which the commands reserve and keep, is refused the same way. The same link
    // under another name there, and
    // a link under a staging name in another directory, which no command removes, are paths like any other,
    // and each link stands as it was.
    let files = rig.files.path("");
    let record = state.join("authority-refused-0a1b");
    let staged = state.join("earlier.tmp");
    let marked = state.join("Cell-Unstopped.d");
    let plain = state.join("earlier");
    let apart = rig.files.path("earlier.tmp");
    for link in [&record, &staged, &marked, &plain, &apart] {
        symlink(&files, link).unwrap();
    }
    for link in [&record, &staged, &marked] {
        assert_eq!(
            with_keys(link.join("principals.1")),
            Some(Unplaced::Through(Place::Keys, link.clone()))
        );
    }
    for link in [&plain, &apart] {
        assert_eq!(with_keys(link.join("principals.1")), None);
    }
    for link in [&record, &staged, &marked, &plain, &apart] {
        assert_eq!(fs::read_link(link).unwrap(), files, "the link stands");
        fs::remove_file(link).unwrap();
    }
    // A link's text that names its own directory and the one above it runs through no entry of either.
    let (sub, near) = (state.join("sub"), state.join("near"));
    fs::DirBuilder::new().mode(0o700).create(&sub).unwrap();
    let named = state.file_name().unwrap().to_str().unwrap();
    symlink(format!("./../{named}/sub"), &near).unwrap();
    assert_eq!(with_keys(near.join("principals.1")), None);
    fs::remove_file(&near).unwrap();
    fs::remove_dir(&sub).unwrap();
    // A last link under a name no command removes, which names a regular file that a reset removes: a
    // retained record of the state directory, and a file of the store directory. The walk reads the
    // entries of the link's target.
    let leaf = rig.files.path("leaf");
    let removes = [
        (state.join("authority-unconfirmed-0c0c"), None),
        (store.join("principals.1"), Some(store.clone())),
        // The key file's own staging name beside it, which the key file's write removes first.
        (rig.files.path("leaf.tmp"), None),
    ];
    for (removed, through) in removes {
        fs::write(&removed, b"a file a reset removes").unwrap();
        symlink(&removed, &leaf).unwrap();
        let through = through.unwrap_or_else(|| removed.clone());
        assert_eq!(
            with_keys(leaf.clone()),
            Some(Unplaced::Through(Place::Keys, through))
        );
        fs::remove_file(&leaf).unwrap();
        fs::remove_file(&removed).unwrap();
    }
    // A directory another user can write.
    let open = rig.files.path("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let refused = with_keys(open.join("principals.1"));
    let at_open = matches!(
        &refused,
        Some(Unplaced::Above(Place::Keys, at)) if at.ends_with("open")
    );
    assert!(at_open, "{refused:?}");
    fs::remove_dir(&open).unwrap();
    let at = |path: &Path| Provision::admitted(path, &config, &host).err();
    assert_eq!(
        at(&store.join("owner.conf")),
        Some(Unplaced::Store(Place::Configuration))
    );
    fs::remove_dir(&store).unwrap();
    assert_eq!(
        at(&state.join("mappings")),
        Some(Unplaced::Entry(Place::Configuration))
    );
    assert_eq!(
        at(&state.join("Cell-UnstoppedBackup")),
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
    // A key path that continues past its file's name, which the record writer refuses, and one whose
    // directory is a file: neither command runs over such a configuration.
    let files = fs::canonicalize(rig.files.path("")).unwrap();
    for past in ["principals.1/", "principals.1/."] {
        let keys = PathBuf::from(format!("{}/{past}", files.display()));
        assert_eq!(with_keys(keys), Some(Unplaced::Path(Place::Keys)), "{past}");
    }
    drop(rig.files.file("plain", b"a file", 0o600));
    assert_eq!(
        with_keys(files.join("plain/principals.1")),
        Some(Unplaced::Above(Place::Keys, files.join("plain")))
    );
    fs::remove_file(files.join("plain")).unwrap();
    // A process's view mounted at the key file's own name: the mount table names the file's path itself,
    // which no walk of the directories above it reads.
    let places = Places {
        state: identity(&state).unwrap(),
        store: None,
        staged: None,
        locks: PathBuf::new(),
    };
    let user = user().unwrap();
    let leaf = files.join("principals.1");
    assert_eq!(
        placed(
            Place::Keys,
            &own,
            &places,
            user,
            std::slice::from_ref(&leaf)
        )
        .map(drop),
        Err(Unplaced::Above(Place::Keys, leaf.clone()))
    );
    assert_eq!(
        placed(Place::Keys, &own, &places, user, &[]).map(drop),
        Ok(())
    );
    // The same for the configuration's own name.
    let mounted = files.join("owner.conf");
    assert_eq!(
        placed(
            Place::Configuration,
            &path,
            &places,
            user,
            std::slice::from_ref(&mounted)
        )
        .map(drop),
        Err(Unplaced::Above(Place::Configuration, mounted.clone()))
    );
    // The admission itself, on a host whose mount table names a `proc` file system at the key file's own
    // name and then at the configuration's: each ends the admission there, ahead of the lock.
    let table = Scratch::new("provision-proc");
    let mut private = fs::DirBuilder::new();
    private.mode(0o700);
    private.create(table.path("thread-self")).unwrap();
    let mounted_at = |at: &Path| {
        let lines = format!(
            "20 20 0:20 / / rw - xfs /dev/root rw\n21 21 0:21 / {} rw - proc proc rw\n",
            at.display()
        );
        fs::write(table.path("thread-self/mountinfo"), lines).unwrap();
        Host {
            proc: table.path(""),
            ..Host::system()
        }
    };
    assert_eq!(
        Provision::admitted(&path, &config, &mounted_at(&leaf)).err(),
        Some(Unplaced::Above(Place::Keys, leaf.clone()))
    );
    assert_eq!(
        Provision::admitted(&path, &config, &mounted_at(&mounted)).err(),
        Some(Unplaced::Above(Place::Configuration, mounted.clone()))
    );
    // The same file named through a link to its directory: the mount table names the file's own path, and
    // the admission holds the path as the walk resolved it.
    let alias = rig.files.path("alias");
    symlink(&files, &alias).unwrap();
    let through = Config {
        keys: alias.join("principals.1"),
        ..config.clone()
    };
    assert_eq!(
        Provision::admitted(&path, &through, &mounted_at(&leaf)).err(),
        Some(Unplaced::Above(Place::Keys, leaf.clone()))
    );
    fs::remove_file(&alias).unwrap();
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

/// A key file under an owner's name in another configuration's state directory is refused. With a second
/// private directory that holds the owner lock's file, a `keys` path at its `report`, its `open` and its
/// `supervisor`, the three names that directory's supervisor replaces or appends to, is refused as
/// standing in another owner's state directory, and the file that stands there keeps its bytes; so is a
/// name there that ends in a period, and a plain name no owner uses is admitted there. The same names in a
/// directory that holds no lock file are admitted. A path that runs through a link under `report` there is
/// refused as running through an entry, as it is through the own state directory, the link stands, and the
/// same link in the directory with no lock file is a path like any other. A path through a directory
/// there whose name ends in the record writer's displaced suffix, which no owner uses there and no command
/// removes, is refused the same way, since the name is reserved as a staging name is, and is admitted in
/// the directory with no lock file.
/// A path at or below that directory's store directory,
/// under the store's name in either ASCII case, is refused the same way, since that configuration's reset
/// removes the store's files, and the same path below a directory with no lock file is admitted. The
/// configuration's own state directory is not taken for another's: a path through a directory there under
/// the store's name in another case is refused as running through an entry of the own state directory,
/// by the fixture's own path, with and without the own lock's file. An
/// admission that held a name to the configuration's
/// own state directory alone would admit each of them, and the other directory's supervisor would write
/// over the key file; one that looked for the lock's file in the key file's own directory alone would admit
/// a file below the store directory; one that read a path's entries against the own state directory alone
/// would admit the path through the link, which the other supervisor's next install replaces; and one that
/// read no entry of the own state directory in that walk would admit the path through the cased directory,
/// with the lock's file as without it.
#[test]
fn a_key_file_under_an_owner_s_name_in_another_state_directory_is_refused() {
    let rig = Rig::new();
    let host = Host::system();
    let own = rig.files.path("principals.1");
    let (path, config) = rig.configured("owner.conf", &own, &[]);
    let with_keys = |keys: PathBuf| {
        let config = Config {
            keys,
            ..config.clone()
        };
        Provision::admitted(&path, &config, &host).err()
    };
    let other = Scratch::new("provision-other-state");
    let apart = Scratch::new("provision-no-state");
    fs::write(other.path("bind.lock"), b"").unwrap();
    for name in ["report", "open", "supervisor"] {
        let stands = other.path(name);
        fs::write(&stands, b"another configuration's key file").unwrap();
        let refused = with_keys(stands.clone());
        assert_eq!(refused, Some(Unplaced::Elsewhere(Place::Keys)), "{name}");
        let kept = fs::read(&stands).unwrap();
        assert_eq!(kept, b"another configuration's key file", "{name}");
        assert_eq!(with_keys(apart.path(name)), None, "{name}");
    }
    let spelled = with_keys(other.path("principals.1."));
    assert_eq!(spelled, Some(Unplaced::Elsewhere(Place::Keys)));
    assert_eq!(with_keys(other.path("principals.1")), None);
    // A path that runs through an entry under an owner's name there, a link to a private directory, is
    // refused as it is through the own state directory. The same link in the directory with no lock file
    // is a path like any other, and each link stands.
    let files = rig.files.path("");
    fs::remove_file(other.path("report")).unwrap();
    for held in [&other, &apart] {
        symlink(&files, held.path("report")).unwrap();
    }
    let through = fs::canonicalize(other.path("")).unwrap().join("report");
    assert_eq!(
        with_keys(other.path("report").join("principals.1")),
        Some(Unplaced::Through(Place::Keys, through))
    );
    assert_eq!(with_keys(apart.path("report").join("principals.1")), None);
    for held in [&other, &apart] {
        let linked = fs::read_link(held.path("report")).unwrap();
        assert_eq!(linked, files, "the link stands");
    }
    // A directory under a displaced name of the record writer, with no record of that name beside it.
    for held in [&other, &apart] {
        let displaced = held.path("archive.displaced");
        fs::DirBuilder::new().mode(0o700).create(displaced).unwrap();
    }
    let through = fs::canonicalize(other.path("")).unwrap();
    assert_eq!(
        with_keys(other.path("archive.displaced").join("principals.1")),
        Some(Unplaced::Through(
            Place::Keys,
            through.join("archive.displaced")
        ))
    );
    let admitted = with_keys(apart.path("archive.displaced").join("principals.1"));
    assert_eq!(admitted, None, "a displaced name beside no lock file");
    for store in ["soak-store", "Soak-Store"] {
        for held in [&other, &apart] {
            for dir in [held.path(store), held.path(store).join("below")] {
                fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
            }
        }
        for below in ["principals.1", "below/principals.1"] {
            let refused = with_keys(other.path(store).join(below));
            let elsewhere = Some(Unplaced::Elsewhere(Place::Keys));
            assert_eq!(refused, elsewhere, "{store}/{below}");
            let admitted = with_keys(apart.path(store).join(below));
            assert_eq!(admitted, None, "{store}/{below}");
        }
    }
    // The configuration's own state directory is no other configuration's: a directory there under the
    // store's name in another case is no store directory where the scratch directory folds no case, which
    // the absent lowercase name shows, and a path through it runs through an entry under an owner's name
    // of the own state directory, with the own lock's file beside it as without it.
    let cased = rig.state.path("Soak-Store");
    fs::DirBuilder::new().mode(0o700).create(&cased).unwrap();
    let folds = fs::exists(rig.state.path("soak-store")).unwrap();
    assert!(!folds, "the scratch directory folds no case");
    let own = fs::canonicalize(rig.state.path("")).unwrap();
    let through = Some(Unplaced::Through(Place::Keys, own.join("Soak-Store")));
    assert_eq!(
        with_keys(cased.join("principals.1")),
        through,
        "no lock file"
    );
    fs::write(rig.state.path("bind.lock"), b"").unwrap();
    assert_eq!(
        with_keys(cased.join("principals.1")),
        through,
        "a lock file"
    );
}

/// PLACES-BEFORE-LOCK: another configuration's lock file is looked up through a descriptor of its directory,
/// so a state directory whose own path fits a path's limit is told whatever the lock's name adds to that
/// path. Under a directory of 4,086 bytes the path of `report` fits, and the path of the lock's file, 4,096
/// bytes, does not: a look by that path ends in `ENAMETOOLONG`. An admission that took that error for no
/// lock file would admit a key file and a configuration at `report`, which that directory's supervisor
/// replaces, and a path through a link at `open`, which its next open replaces. With no lock file in the
/// directory each of the three is admitted, and with one a plain name there stays admitted. The file at
/// `report` keeps its bytes and the link stands.
#[test]
fn a_lock_file_whose_path_passes_a_path_s_limit_still_tells_another_state_directory() {
    let rig = Rig::new();
    let host = Host::system();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    let other = Scratch::new("provision-long-state");
    let mut long = fs::canonicalize(other.path("")).unwrap();
    while long.as_os_str().len() < 4_086 {
        // Each directory costs its name and one separator, and none is left a separator alone.
        let left = 4_086 - long.as_os_str().len();
        let name = match left - 1 {
            256 => 254,
            name => name.min(255),
        };
        long.push("d".repeat(name));
    }
    (fs::DirBuilder::new().recursive(true).mode(0o700))
        .create(&long)
        .unwrap();
    assert_eq!(long.as_os_str().len(), 4_086);
    let (report, link, plain) = (long.join("report"), long.join("open"), long.join("k"));
    fs::write(&report, b"another configuration's file").unwrap();
    let files = rig.files.path("");
    symlink(&files, &link).unwrap();
    let through = link.join("k");
    let keys_at = |keys: &Path| {
        let config = Config {
            keys: keys.to_path_buf(),
            ..config.clone()
        };
        Provision::admitted(&path, &config, &host).err()
    };
    let configured_at = |at: &Path| Provision::admitted(at, &config, &host).err();
    for keys in [&report, &through, &plain] {
        assert_eq!(keys_at(keys), None, "no lock file: {}", keys.display());
    }
    assert_eq!(configured_at(&report), None, "no lock file");
    // The lock's file is made through a descriptor of its directory, as an owner makes it: its path is one
    // byte past a path's limit, and a look by that path says so.
    let held = HeldDirectory::open(&long).unwrap();
    let made = libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY;
    drop(held.entry(OsStr::new("bind.lock"), made, 0o600).unwrap());
    let by_path = fs::symlink_metadata(long.join("bind.lock")).unwrap_err();
    assert_eq!(by_path.raw_os_error(), Some(libc::ENAMETOOLONG));
    assert_eq!(keys_at(&report), Some(Unplaced::Elsewhere(Place::Keys)));
    assert_eq!(
        configured_at(&report),
        Some(Unplaced::Elsewhere(Place::Configuration))
    );
    assert_eq!(
        keys_at(&through),
        Some(Unplaced::Through(Place::Keys, link.clone()))
    );
    assert_eq!(keys_at(&plain), None, "a plain name beside the lock file");
    let kept = fs::read(&report).unwrap();
    assert_eq!(kept, b"another configuration's file");
    assert_eq!(fs::read_link(&link).unwrap(), files, "the link stands");
}

/// PLACES-BEFORE-LOCK: a look for another configuration's lock file that fails otherwise than by finding
/// nothing refuses the place. A directory holds a regular lock file, and the read of that file's metadata
/// behind its open is scripted to fail with `EIO`, which is the look the admission itself makes: through
/// a descriptor of the directory, by the lock's name. A key file at `report` is refused at its directory,
/// a key path through a link at `open` at the whole path, and a key file below `soak-store` at the
/// directory that holds the store, each behind at least one scripted read. A plain name in the same
/// directory needs no look: it is admitted under the same script, which is asked for no read. An
/// admission that took a failed look for no lock file would admit all three places.
#[test]
fn a_look_for_another_configuration_s_lock_file_that_fails_refuses_the_place() {
    let rig = Rig::new();
    let host = Host::system();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    let other = Scratch::new("provision-unread-lock");
    let dir = fs::canonicalize(other.path("")).unwrap();
    fs::write(dir.join("bind.lock"), b"").unwrap();
    symlink(rig.files.path(""), dir.join("open")).unwrap();
    let store = dir.join("soak-store");
    fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
    // The refusal of a key file at `keys`, and the count of the reads of the lock file's metadata that
    // the script failed meanwhile. The script is taken off ahead of every assertion.
    let keys_at = |keys: &Path| {
        let config = Config {
            keys: keys.to_path_buf(),
            ..config.clone()
        };
        let failed = Rc::new(Cell::new(0));
        let counted = Rc::clone(&failed);
        crate::bind::STAND_IN_READ.set(Some(Box::new(move |asked, opened| {
            let lock = asked == "fstat" && opened.to_string() == "bind.lock";
            lock.then(|| {
                counted.set(counted.get() + 1);
                libc::EIO
            })
        })));
        let refused = Provision::admitted(&path, &config, &host).err();
        crate::bind::STAND_IN_READ.set(None);
        (refused, failed.get())
    };
    let through = dir.join("open").join("principals.1");
    let places = [
        (dir.join("report"), dir.clone()),
        (through.clone(), through),
        (store.join("principals.1"), dir.clone()),
    ];
    for (keys, at) in places {
        let (refused, failed) = keys_at(&keys);
        let above = Some(Unplaced::Above(Place::Keys, at));
        assert_eq!(refused, above, "{}", keys.display());
        assert!(failed > 0, "{}: no read was scripted", keys.display());
    }
    assert_eq!(keys_at(&dir.join("k")), (None, 0), "a plain name");
}

/// PLACES-BEFORE-LOCK: the owner lock's name is no name of a configuration's file outside its own state
/// directory. An entry under that name tells a state directory, so a key file admitted under it would,
/// once `init` wrote it, make its own directory read as another configuration's: an admission that looked
/// for an entry there alone admits the name while nothing stands under it and refuses the unchanged
/// configuration at every later command. The name is refused for the key file and for the configuration, in
/// any ASCII case, where nothing stands under it and where a file does, in words of its own, with nothing
/// written and no lock taken. And an entry of any kind tells a state directory: beside a regular file, a
/// directory or a link that names nothing under the lock's name, an owner's name, a path through a link
/// under one and a path below a directory named as the store are refused, and with nothing under the lock's
/// name each is a place like any other. An admission that took a regular file alone for the lock's file
/// would admit each beside the directory and beside the link, where that directory's supervisor, which
/// writes its record without the owner lock, appends to a key file named `supervisor`; one whose look
/// followed the link, which names nothing, would find no entry beside it and admit each as well.
#[test]
fn the_lock_s_name_is_no_file_s_name_and_an_entry_of_any_kind_under_it_tells_a_state_directory() {
    let rig = Rig::new();
    let host = Host::system();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    let keys_at = |keys: &Path| {
        let config = Config {
            keys: keys.to_path_buf(),
            ..config.clone()
        };
        let refused = Provision::admitted(&path, &config, &host).err();
        refused.map(|refused| refused.to_string())
    };
    let configured_at = |at: &Path| {
        let refused = Provision::admitted(at, &config, &host).err();
        refused.map(|refused| refused.to_string())
    };
    let words = |place: &str| {
        Some(format!(
            "the name of {place} is the owner lock's name, \"bind.lock\", which tells a state directory \
             wherever an entry stands under it, so no file of a configuration carries it"
        ))
    };
    let apart = Scratch::new("provision-no-state");
    let files = rig.files.path("");
    for under in ["file", "directory", "link", "nothing"] {
        let dir = Scratch::new("provision-lock-name");
        let lock = dir.path("bind.lock");
        match under {
            "file" => fs::write(&lock, b"").unwrap(),
            "directory" => fs::create_dir(&lock).unwrap(),
            "link" => symlink("names-nothing", &lock).unwrap(),
            _ => {}
        }
        symlink(&files, dir.path("open")).unwrap();
        let store = dir.path("soak-store");
        fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        for keys in [
            dir.path("report"),
            dir.path("supervisor"),
            dir.path("open").join("principals.1"),
            store.join("principals.1"),
        ] {
            let refused = keys_at(&keys).is_some();
            assert_eq!(refused, under != "nothing", "{under}: {}", keys.display());
        }
    }
    let before = rig.entries();
    for name in ["bind.lock", "Bind.Lock"] {
        let named = apart.path(name);
        assert_eq!(keys_at(&named), words("the principal key file"), "{name}");
        assert_eq!(configured_at(&named), words("the configuration"), "{name}");
        fs::write(&named, b"a key file that stands").unwrap();
        assert_eq!(keys_at(&named), words("the principal key file"), "{name}");
        assert_eq!(
            fs::read(&named).unwrap(),
            b"a key file that stands",
            "{name}"
        );
        fs::remove_file(&named).unwrap();
    }
    assert_eq!(rig.entries(), before, "a refusal writes nothing");
    assert!(!fs::exists(rig.state.path("bind.lock")).unwrap(), "no lock");
}

/// PLACES-BEFORE-LOCK: a key path whose last component is a link is refused by the admission both commands
/// take, whatever the link names: a file under a directory another user can write, whose directory no walk
/// of the link's own directory judged, a file of this user beside the link, and nothing. The refusal names
/// the link, the link stands, and nothing is written and no lock taken. The same path with nothing under its
/// name, and with a regular file there, is admitted.
#[test]
fn a_key_path_whose_last_component_is_a_link_is_refused_ahead_of_the_lock() {
    let rig = Rig::new();
    let host = Host::system();
    let own = rig.files.path("principals.1");
    let (path, config) = rig.configured("owner.conf", &own, &[]);
    let admitted = || Provision::admitted(&path, &config, &host).map(drop);
    assert_eq!(admitted(), Ok(()), "a name that links nothing");
    let open = rig.files.path("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).unwrap();
    let exposed = open.join("keys");
    fs::write(&exposed, b"a file another user can replace").unwrap();
    let beside = rig.files.path("beside");
    fs::write(&beside, b"a file of this user").unwrap();
    let before = rig.entries();
    let files = fs::canonicalize(rig.files.path("")).unwrap();
    let refused = Unplaced::Link(Place::Keys, files.join("principals.1"));
    for target in [exposed.clone(), beside.clone(), rig.files.path("nothing")] {
        symlink(&target, &own).unwrap();
        assert_eq!(admitted(), Err(refused.clone()), "{target:?}");
        assert_eq!(fs::read_link(&own).unwrap(), target, "the link stands");
        fs::remove_file(&own).unwrap();
    }
    assert_eq!(
        refused.to_string(),
        format!(
            "the path of the principal key file ends in a link at {}, which no start follows",
            files.join("principals.1").display()
        )
    );
    assert_eq!(rig.entries(), before, "a refusal writes nothing");
    let lock = rig.state.path("bind.lock");
    assert!(!fs::exists(lock).unwrap(), "no lock");
    fs::write(&own, b"a regular file").unwrap();
    assert_eq!(admitted(), Ok(()), "a regular file under the name");
    fs::remove_file(&exposed).unwrap();
    fs::remove_dir(&open).unwrap();
}

/// PLACES-BEFORE-LOCK: a component that is not found ends the walk of a path only as the last one left to
/// resolve. The walk answers nothing for a path whose last name links nothing, which is the file to write.
/// For a path through a reserved name of the state directory whose entry is gone, with a component behind
/// it, it returns that entry, as it does while the entry stands. For a path through a plain name that
/// links nothing, with a component behind it, it ends with the look's error. The admission reaches the
/// same walk through a key file's last link: a link whose text runs through the gone entry is refused as
/// running through it, one whose text runs through the missing plain name is refused at the key file's
/// path, and one whose text names a file that does not stand is refused as a last link, as before. A walk
/// that ended at the first name it did not find answers nothing for the first two paths, and the admission
/// then refuses both links as a last link alone, where its order says that the first path runs through a
/// name a record write removes.
#[test]
fn a_component_that_is_not_found_ends_the_walk_only_as_the_last_one_left() {
    let rig = Rig::new();
    let host = Host::system();
    let state = fs::canonicalize(rig.state.path("")).unwrap();
    let files = fs::canonicalize(rig.files.path("")).unwrap();
    let own = rig.files.path("principals.1");
    let (path, config) = rig.configured("owner.conf", &own, &[]);
    let places = Places {
        state: identity(&state).unwrap(),
        store: None,
        staged: None,
        locks: PathBuf::new(),
    };
    let gone = state.join("authority.tmp");
    let walked = |path: &Path| removed_entry(path, &places).map_err(|error| error.kind());
    assert_eq!(walked(&files.join("principals.2")), Ok(None));
    assert_eq!(walked(&gone.join("keys")), Ok(Some(gone.clone())));
    assert_eq!(
        walked(&files.join("absent/keys")),
        Err(io::ErrorKind::NotFound)
    );
    let admitted = || Provision::admitted(&path, &config, &host).map(drop);
    let rows = [
        (
            gone.join("keys"),
            Unplaced::Through(Place::Keys, gone.clone()),
        ),
        (
            files.join("absent/keys"),
            Unplaced::Above(Place::Keys, own.clone()),
        ),
        (
            files.join("nothing"),
            Unplaced::Link(Place::Keys, files.join("principals.1")),
        ),
    ];
    for (target, refused) in rows {
        symlink(&target, &own).unwrap();
        assert_eq!(admitted(), Err(refused), "{target:?}");
        fs::remove_file(&own).unwrap();
    }
}

/// PLACES-BEFORE-LOCK: in the device lock directory a configuration's own path and its key file are refused
/// under a name that the owners' budget table takes for an entry or for a file beside one, since the
/// table's scan unlinks such an entry once it reads its owner as ended. Over a host whose root holds a
/// device lock directory, a key file named `budgets.7`, `budgets.7.held` or `budgets.7.checks` there is
/// refused in the refusal's own words, and so is a configuration that stands under the first. A key file
/// named `budgets.x`, `budgets.07` or `budgets.lock` there, none of which the scan takes for an entry, is
/// admitted, and so is one under each of the three refused names in another directory. An admission with
/// no rule for that directory admits all three names there, and one that refused the spelling wherever it
/// stood would refuse them in the other directory as well.
#[test]
fn a_name_of_the_budget_table_is_refused_for_a_configuration_s_files_in_the_device_lock_directory()
{
    let rig = Rig::new();
    let root = Scratch::new("provision-locks-root");
    let host = Host {
        root: root.path(""),
        ..Host::system()
    };
    let locks = root.path("run/kestrike-bind");
    let mut private = fs::DirBuilder::new();
    private.recursive(true).mode(0o700).create(&locks).unwrap();
    let own = rig.files.path("principals.1");
    let (path, config) = rig.configured("owner.conf", &own, &[]);
    let refused = |path: &Path, config: &Config| {
        let refused = Provision::admitted(path, config, &host).err();
        refused.map(|refused| refused.to_string())
    };
    let with_keys = |keys: PathBuf| {
        let config = Config {
            keys,
            ..config.clone()
        };
        refused(&path, &config)
    };
    let line = |place: &str| {
        Some(format!(
            "the name of {place} in the device lock directory is one the owners' budget table takes for an \
             entry or for a file beside one, and the table's scan removes such an entry once its owner has \
             ended"
        ))
    };
    for name in ["budgets.7", "budgets.7.held", "budgets.7.checks"] {
        let keys = line("the principal key file");
        assert_eq!(with_keys(locks.join(name)), keys, "{name}");
        assert_eq!(with_keys(rig.files.path(name)), None, "{name} elsewhere");
    }
    for name in ["budgets.x", "budgets.07", "budgets.lock"] {
        assert_eq!(with_keys(locks.join(name)), None, "{name}");
    }
    let conf = locks.join("budgets.7");
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    let mut file = options.open(&conf).unwrap();
    io::Write::write_all(&mut file, rig.text(&own, &[]).as_bytes()).unwrap();
    let loaded = Config::load(&conf).expect("the loader accepts the configuration there");
    assert_eq!(refused(&conf, &loaded), line("the configuration"));
}

/// PLACES-BEFORE-LOCK: the directory the admission judged for the key file is the directory the key file is
/// staged, looked up, created, loaded and synced in. The configuration names its key file through a link
/// to a directory; behind the admission the link names another directory. The provision's write puts the
/// key file into the directory the admission judged and nothing into the other, a second run over the
/// same admission keeps that file, and a reset holds it as the key file. A provision that kept the path
/// and resolved it again at each look would write the key file into the directory the link names by then,
/// which no check judged.
#[test]
fn the_key_file_is_written_and_kept_in_the_directory_the_admission_judged() {
    let rig = Rig::new();
    let (judged, other) = (rig.files.path("judged"), rig.files.path("other"));
    for dir in [&judged, &other] {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    let through = rig.files.path("through");
    symlink(&judged, &through).unwrap();
    let keys = through.join("principals.1");
    let (path, config) = rig.configured("owner.conf", &keys, &[]);
    let provision = Provision::admitted(&path, &config, &Host::system()).expect("the places");
    fs::remove_file(&through).unwrap();
    symlink(&other, &through).unwrap();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let names = |dir: &Path| -> Vec<OsString> {
        (listed(dir).into_iter().map(|(name, ..)| name)).collect()
    };
    assert_eq!(names(&judged), ["principals.1"], "the judged directory");
    assert_eq!(names(&other), [""; 0], "the directory the link names now");
    assert_eq!(
        provision.written(&lock, HOST, no_draw),
        Ok([false; 3]),
        "a second run keeps the three files"
    );
    let kept = provision.kept().expect("the files a reset keeps");
    let numbers: Vec<_> = kept.iter().map(|(_, numbers, _)| *numbers).collect();
    let written = identity(&judged.join("principals.1")).unwrap();
    assert!(numbers.contains(&written), "{numbers:?} lack {written:?}");
}

/// A reset keeps the key file that the `keys` path names at the moment it holds its files, beside the one
/// under the file's name in the directory the admission judged. The configuration names its key file
/// through a link to a directory. In the first row the link names a second directory behind the admission,
/// and that directory's key file has a second name among the entries of the store directory: the reset
/// ends ahead of its first removal with the line of an entry that is the key file under another name, and
/// the entry stands. In the second row a regular file stands in the link's place, so the `keys` path
/// cannot be opened and does not read as a path that names nothing: the reset ends with the line of a key
/// file that cannot be read, and the store's entry stands. A reset that held the file of the judged
/// directory alone would remove the entry in both rows: in the first it is the file a later start reads
/// as its key file.
#[test]
fn a_reset_keeps_the_key_file_the_keys_path_names_and_refuses_a_keys_path_it_cannot_open() {
    let denied = io::Error::from_raw_os_error(libc::ENOTDIR).to_string();
    let rows = [
        (
            "another directory",
            "soak store: the entry \"watermark\" of the store directory is the principal key file \
             under another name, which a reset keeps; nothing is removed"
                .to_owned(),
        ),
        (
            "a file in the link's place",
            format!("the principal key file cannot be read, and nothing is removed: {denied}"),
        ),
    ];
    let ended = rows.clone().map(|(row, _)| {
        let rig = Rig::new();
        let (judged, other) = (rig.files.path("judged"), rig.files.path("other"));
        for dir in [&judged, &other] {
            fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
            fs::write(dir.join("principals.1"), b"a key file").unwrap();
        }
        let through = rig.files.path("through");
        symlink(&judged, &through).unwrap();
        let keys = through.join("principals.1");
        let (path, config) = rig.configured("owner.conf", &keys, &[]);
        let provision = Provision::admitted(&path, &config, &Host::system()).expect("the places");
        // The store directory is made behind the admission, as an owner's open makes it.
        let store = rig.state.path("soak-store");
        fs::DirBuilder::new().mode(0o700).create(&store).unwrap();
        let entry = store.join("watermark");
        fs::remove_file(&through).unwrap();
        match row {
            "another directory" => {
                symlink(&other, &through).unwrap();
                fs::hard_link(other.join("principals.1"), &entry).unwrap();
            }
            _ => {
                fs::write(&through, b"a file").unwrap();
                fs::write(&entry, b"a record").unwrap();
            }
        }
        let stands = fs::read(&entry).unwrap();
        let mut lock = rig.lock();
        let reset = provision.reset(&mut lock);
        (row, reset, fs::read(&entry).ok() == Some(stands))
    });
    // Each row's reset with whether the store's entry stands behind it as it stood.
    assert_eq!(ended, rows.map(|(row, refused)| (row, Err(refused), true)));
}

/// PLACES-BEFORE-LOCK: a `keys` path whose own spelling no path call reads is refused for both commands,
/// with the read's error. A start opens the key file by the path as the configuration spells it, so a
/// spelling that passes the limit of a path by separators it repeats, whose components a walk still reads
/// one by one, names a key file that no start can open: the admission refuses it as a path under which no
/// record write stages a file, with nothing written and no lock taken. An admission that walked the
/// path's components and opened its directory by no path would admit it, and `init` would write a key file
/// that every start refuses.
#[test]
fn a_keys_path_whose_spelling_no_path_call_reads_is_refused_ahead_of_the_lock() {
    use std::os::unix::ffi::OsStringExt;
    let rig = Rig::new();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    let above = rig.files.path("above");
    fs::DirBuilder::new().mode(0o700).create(&above).unwrap();
    // The files directory, 4,096 separators and the directory's name: each component is a name the walk
    // reads, and the path is longer than any path call takes.
    let mut spelled = rig.files.path("").into_os_string().into_vec();
    spelled.extend_from_slice(&[b'/'; 4_096]);
    spelled.extend_from_slice(b"above/principals.1");
    let keys = PathBuf::from(OsString::from_vec(spelled));
    assert_eq!(
        fs::symlink_metadata(&keys)
            .map(drop)
            .map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENAMETOOLONG)),
        "the case needs a spelling that no path call takes"
    );
    let config = Config { keys, ..config };
    // The rig's two directories and the key file's own, the one the walk judges.
    let before = (rig.entries(), listed(&above));
    let too_long = io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string();
    assert_eq!(
        Provision::admitted(&path, &config, &Host::system()).err(),
        Some(Unplaced::Unstaged(Place::Keys, too_long))
    );
    let behind = (rig.entries(), listed(&above));
    assert_eq!(behind, before, "a refusal writes nothing");
    assert!(!fs::exists(rig.state.path("bind.lock")).unwrap(), "no lock");
}

/// PLACES-BEFORE-LOCK: the admission both commands take holds the key file's name to the staging name the
/// record writer stages the file under, looked up through a descriptor of the key file's directory as the
/// write creates it. A name of 252 to 255 bytes, which the directory holds and whose staging name it does
/// not, is refused with the look's error, whether a key file stands under it or not, with nothing written and
/// no lock taken. A name of 251 bytes, whose staging name is the longest the directory holds, is admitted,
/// and the provision publishes the key file under it. So is a key path that passes the limit of a path only
/// with the suffix written behind it: the write names its staging file by the directory's descriptor and the
/// name, the look ahead of the first write does the same, and the provision publishes that key file too.
#[test]
fn a_key_name_whose_staging_name_its_directory_cannot_hold_is_refused_ahead_of_the_lock() {
    let rig = Rig::new();
    let host = Host::system();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    // The premise: the directory holds a name of 255 bytes and none of 256.
    let longest = rig.files.path(&"n".repeat(255));
    fs::write(&longest, b"").expect("a name of 255 bytes");
    fs::remove_file(&longest).unwrap();
    assert!(
        fs::write(rig.files.path(&"n".repeat(256)), b"").is_err(),
        "the case needs a directory whose names end at 255 bytes"
    );
    let with_keys = |keys: &Path| {
        let config = Config {
            keys: keys.to_path_buf(),
            ..config.clone()
        };
        Provision::admitted(&path, &config, &host)
    };
    let too_long = io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string();
    let refused = Unplaced::Unstaged(Place::Keys, too_long.clone());
    let before = rig.entries();
    for length in 252..=255 {
        let keys = rig.files.path(&"k".repeat(length));
        assert_eq!(
            with_keys(&keys).err(),
            Some(refused.clone()),
            "{length} bytes"
        );
        fs::write(&keys, b"a key file").unwrap();
        assert_eq!(
            with_keys(&keys).err(),
            Some(refused.clone()),
            "{length} bytes, with a key file under the name"
        );
        fs::remove_file(&keys).unwrap();
    }
    assert_eq!(
        refused.to_string(),
        format!(
            "the staging name of the principal key file, its name with \".tmp\" behind it, cannot be looked \
             up in its directory ({too_long}), so no record write stages a file under it"
        )
    );
    assert_eq!(rig.entries(), before, "a refusal writes nothing");
    let lock = rig.state.path("bind.lock");
    assert!(!fs::exists(lock).unwrap(), "no lock");
    let keys = rig.files.path(&"k".repeat(251));
    let provision = with_keys(&keys).expect("a name of 251 bytes");
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    assert!(fs::exists(&keys).unwrap(), "the key file of 251 bytes");
    drop(lock);

    // A key path of 4,093 bytes whose file's name is one byte: the path passes the limit of a path, 4,095
    // bytes, and the path with the staging suffix behind it does not.
    let rig = Rig::new();
    let (path, config) = rig.configured("owner.conf", &rig.files.path("principals.1"), &[]);
    let mut above = fs::canonicalize(rig.files.path("")).unwrap();
    let target = 4_093 - "/k".len();
    while above.as_os_str().len() < target {
        // Each directory costs its name and one separator, and none is left a separator alone.
        let left = target - above.as_os_str().len();
        let name = match left - 1 {
            256 => 254,
            name => name.min(255),
        };
        above.push("d".repeat(name));
    }
    (fs::DirBuilder::new().recursive(true).mode(0o700))
        .create(&above)
        .unwrap();
    let keys = above.join("k");
    assert_eq!(keys.as_os_str().len(), 4_093);
    let config = Config {
        keys: keys.clone(),
        ..config
    };
    let provision = Provision::admitted(&path, &config, &host).expect("a path of 4,093 bytes");
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    assert!(fs::exists(&keys).unwrap(), "the key file of the long path");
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
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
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

/// REMOVES-RECORDS-ALONE: a regular file with a second name under the staging name of a file the provision is
/// about to write ends it ahead of its first write. Both names keep the file, and no file is written.
#[test]
fn a_staging_file_with_a_second_name_ends_the_provision_with_nothing_written() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let second = rig.files.path("second");
    let staged = rig.state.path("host.key.tmp");
    fs::write(&staged, [7; 32]).unwrap();
    fs::hard_link(&staged, &second).unwrap();
    let before = rig.entries();
    let ended = provision.written(&lock, HOST, draws());
    assert_eq!(ended, Err(Unprovisioned::Staged(File::HostKey)));
    assert_eq!(rig.entries(), before, "nothing is written");
    assert_eq!(fs::read(&second).unwrap(), [7; 32]);
}

/// REMOVES-RECORDS-ALONE: a failed sync of the state directory behind the removal of a stale staging file ends
/// the provision with `Unremoved`, the staging file unlinked and none of the three files written.
#[test]
fn a_failed_sync_behind_a_stale_staging_file_s_removal_ends_the_provision_unremoved() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let staged = rig.state.path("host.key.tmp");
    fs::write(&staged, [7; 32]).unwrap();
    let outcomes = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let written = || provision.written(&lock, HOST, draws());
    let (ended, _) = scripted_run(&outcomes, |_| {}, written);
    assert!(
        matches!(ended, Err(Unprovisioned::Unremoved(File::HostKey, _))),
        "{ended:?}"
    );
    assert!(!staged.exists(), "the staging file is unlinked");
    assert_eq!(
        provision.stand(&lock),
        [Some(false); 3],
        "no file is written"
    );
}

#[test]
fn a_failed_unlink_of_a_stale_staging_file_ends_the_provision_unremoved_with_the_file_standing() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let staged = rig.state.path("host.key.tmp");
    fs::write(&staged, [7; 32]).unwrap();
    let before = rig.entries();
    let outcomes = [(RecordStep::Unlink, Scripted::Errno(libc::EIO))];
    let written = || provision.written(&lock, HOST, draws());
    let (ended, reached) = scripted_run(&outcomes, |_| {}, written);
    let Err(Unprovisioned::Unremoved(File::HostKey, why)) = &ended else {
        panic!("{ended:?}");
    };
    assert!(why.contains("its unlink failed"), "{why}");
    assert_eq!(rig.entries(), before, "the staging file stands");
    let failed = (RecordStep::Unlink, Some(Scripted::Errno(libc::EIO)));
    assert_eq!(reached, [failed], "no step follows the failed unlink");
}

#[test]
fn a_staging_file_of_another_user_than_the_calling_thread_s_ends_the_provision_staged() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let staged = rig.state.path("host.key.tmp");
    fs::write(&staged, [7; 32]).unwrap();
    let before = rig.entries();
    let other = user().unwrap().checked_add(1).unwrap();
    PROCFS_USER.set(Some(("/proc/thread-self", other)));
    let ended = provision.written(&lock, HOST, draws());
    PROCFS_USER.set(None);
    assert_eq!(ended, Err(Unprovisioned::Staged(File::HostKey)));
    assert_eq!(rig.entries(), before, "the staging file stands");
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    assert!(!staged.exists(), "the thread's own staging file is removed");
}

#[test]
fn a_staging_file_is_removed_only_where_it_is_empty_or_its_file_s_proof_accepts_it() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let signed = fs::read(rig.state.path("assignment")).unwrap();
    let mut forged = signed.clone();
    *forged.last_mut().unwrap() ^= 1;
    let (key, assignment) = ("host.key.tmp", "assignment.tmp");
    let rows: [(File, &str, Vec<u8>, bool); 8] = [
        (File::HostKey, key, vec![7; 31], true),
        (File::HostKey, key, vec![7; 33], true),
        (File::HostKey, key, vec![7; 32], false),
        (File::HostKey, key, Vec::new(), false),
        (File::Assignment, assignment, forged, true),
        (File::Assignment, assignment, signed[1..].to_vec(), true),
        (File::Assignment, assignment, signed.clone(), false),
        (File::Assignment, assignment, Vec::new(), false),
    ];
    for (file, name, bytes, kept) in rows {
        let both = [rig.state.path("host.key"), rig.state.path("assignment")];
        let absent = match file {
            File::HostKey => &both[..],
            _ => &both[1..],
        };
        for path in absent {
            fs::remove_file(path).unwrap();
        }
        drop(rig.state.file(name, &bytes, 0o600));
        let ended = provision.written(&lock, HOST, draws());
        let left = fs::read(rig.state.path(name)).ok();
        let row = format!("{name}, {} bytes", bytes.len());
        if kept {
            assert_eq!(ended, Err(Unprovisioned::Staged(file)), "{row}");
            assert_eq!(left, Some(bytes), "{row}");
            fs::remove_file(rig.state.path(name)).unwrap();
            let stands = provision.stand(&lock);
            let expected = [Some(true), Some(absent.len() == 1), Some(false)];
            assert_eq!(stands, expected, "{row}");
            assert_eq!(
                provision.written(&lock, HOST, draws()),
                Ok([false, absent.len() == 2, true]),
                "{row}"
            );
        } else {
            assert_eq!(ended, Ok([false, absent.len() == 2, true]), "{row}");
            assert_eq!(left, None, "{row}");
        }
        assert_eq!(fs::read(rig.state.path("assignment")).unwrap(), signed);
    }
}

#[test]
fn an_entry_at_the_key_file_s_staging_name_ends_the_provision_and_stands() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    for bytes in [&b""[..], &provision.text] {
        let staged = rig.files.file("principals.1.tmp", bytes, 0o600);
        let before = rig.entries();
        let ended = provision.written(&lock, HOST, draws());
        assert_eq!(ended, Err(Unprovisioned::Staged(File::Keys)));
        assert_eq!(
            rig.entries(),
            before,
            "the entry stands and nothing is written"
        );
        fs::remove_file(staged).unwrap();
    }
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
}

#[test]
fn a_whole_host_key_under_another_spelling_of_its_staging_name_alone_ends_the_provision_staged_and_stands()
 {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let spelled = rig.state.file("host.key.TMP", &[7; 32], 0o600);
    let before = rig.entries();
    let ended = provision.written(&lock, HOST, draws());
    assert_eq!(ended, Err(Unprovisioned::Staged(File::HostKey)));
    let line = Unprovisioned::Staged(File::HostKey).to_string();
    assert!(
        line.starts_with("the staging name of the host key")
            && line.contains("another spelling of that name links an entry")
            && !line.contains("host.key.TMP"),
        "the refusal names the file's role and no entry: {line}"
    );
    assert_eq!(
        rig.entries(),
        before,
        "the entry stands and nothing is written"
    );
    assert_eq!(fs::read(&spelled).unwrap(), [7; 32], "the entry's bytes");
    fs::remove_file(spelled).unwrap();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
}

#[test]
fn a_staging_entry_of_a_file_that_stands_is_left_as_it_is_and_ends_no_provision() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let rows: [(&str, Vec<u8>); 4] = [
        ("host.key.tmp", vec![7; 31]),
        ("host.key.tmp", Vec::new()),
        ("assignment.tmp", vec![7; 5]),
        ("assignment.tmp", Vec::new()),
    ];
    for (name, bytes) in rows {
        drop(rig.state.file(name, &bytes, 0o600));
        let before = rig.entries();
        let row = format!("{name}, {} bytes", bytes.len());
        assert_eq!(
            provision.written(&lock, HOST, no_draw),
            Ok([false; 3]),
            "{row}"
        );
        assert_eq!(rig.entries(), before, "{row}: the staging entry stands");
        fs::remove_file(rig.state.path(name)).unwrap();
    }
}

#[test]
fn a_staging_file_whose_open_fails_ends_the_provision_unremoved_with_the_file_standing() {
    if crate::bind::fixture::euid() == 0 {
        return crate::bind::fixture::not_run("root opens a file whatever its mode");
    }
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    drop(rig.state.file("host.key.tmp", &[7; 32], 0o600));
    let before = rig.entries();
    rig.mode("host.key.tmp", 0o000);
    let ended = provision.written(&lock, HOST, draws());
    rig.mode("host.key.tmp", 0o600);
    let Err(Unprovisioned::Unremoved(File::HostKey, why)) = &ended else {
        panic!("{ended:?}");
    };
    assert!(why.contains("its open failed"), "{why}");
    assert_eq!(
        rig.entries(),
        before,
        "the staging file stands and nothing is written"
    );
}

/// The test sets the key file's name after admission so `written` exercises the staging-name lookup, in the
/// directory the admission holds. The name holds 252 bytes and its staging name 256, so that lookup fails with
/// `ENAMETOOLONG`.
#[test]
fn a_failed_look_at_the_key_file_s_staging_name_ends_the_provision_with_nothing_written() {
    let rig = Rig::new();
    let (mut provision, _) = rig.provision();
    provision.name = OsString::from("k".repeat(252));
    let lock = rig.lock();
    let before = rig.entries();
    let ended = provision.written(&lock, HOST, draws());
    assert_eq!(
        ended,
        Err(Unprovisioned::Look(File::Keys)),
        "the staging name holds 256 bytes, one more than a directory entry's, so its look fails"
    );
    assert_eq!(rig.entries(), before, "nothing is written");
}

#[test]
fn a_failed_sync_behind_a_removal_ends_the_provision_unremoved_beside_a_kept_spelling() {
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    let staged = rig.state.path("host.key.tmp");
    fs::write(&staged, [7; 32]).unwrap();
    let spelled = rig.state.file("host.key.TMP", &[7; 27], 0o600);
    let outcomes = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let written = || provision.written(&lock, HOST, draws());
    let (ended, _) = scripted_run(&outcomes, |_| {}, written);
    let Err(Unprovisioned::Unremoved(File::HostKey, why)) = &ended else {
        panic!("{ended:?}");
    };
    assert!(why.contains("Input/output error"), "{why}");
    assert_eq!(
        (staged.exists(), spelled.exists()),
        (false, true),
        "(the whole staging file, the kept spelling)"
    );
}

#[test]
fn a_host_key_that_fails_to_read_ends_the_provision_unremoved_over_a_staged_assignment() {
    if crate::bind::fixture::euid() == 0 {
        return crate::bind::fixture::not_run("root opens a file whatever its mode");
    }
    let rig = Rig::new();
    let (provision, _) = rig.provision();
    let lock = rig.lock();
    assert_eq!(provision.written(&lock, HOST, draws()), Ok([true; 3]));
    let assignment = rig.state.path("assignment");
    fs::rename(&assignment, rig.state.path("assignment.tmp")).unwrap();
    let before = rig.entries();
    rig.mode("host.key", 0o000);
    let ended = provision.written(&lock, HOST, draws());
    rig.mode("host.key", 0o600);
    let Err(Unprovisioned::Unremoved(File::Assignment, why)) = &ended else {
        panic!("{ended:?}");
    };
    assert!(
        why.contains("the host key beside it does not read"),
        "{why}"
    );
    assert_eq!(rig.entries(), before, "every entry stands");
    assert_eq!(
        provision.written(&lock, HOST, draws()),
        Ok([false, false, true]),
        "control: with the host key readable the whole staged assignment is removed and written again"
    );
}

/// REMOVES-RECORDS-ALONE: the provision does nothing of its own at a record's displaced name. A whole host
/// key of the calling thread's user with one link stands under `host.key.displaced`, the name an exchanging
/// write of the host key would leave a displaced entry under, in a state directory that holds no staged
/// entry. The provision writes its three files, as it does in a state directory that holds no such file. A
/// watch on the file, read ahead of the case's own read, shows that the provision opens it for no data. The
/// file holds its bytes, and its name links the file laid there, by a descriptor the case holds across the
/// provision, with its one name.
#[test]
fn a_provision_leaves_a_whole_file_at_the_host_key_s_displaced_name_and_ends_as_without_it() {
    use crate::bind::fixture::{data_opened, laid};
    let [beside, plain] = [Rig::new(), Rig::new()];
    let displaced = beside.state.file("host.key.displaced", &[7; 32], 0o600);
    let held = fs::File::open(&displaced).unwrap();
    let provisioned = |rig: &Rig| {
        let (provision, _) = rig.provision();
        provision.written(&rig.lock(), HOST, draws())
    };
    let mut ended = None;
    let opened = data_opened(&displaced, || ended = Some(provisioned(&beside)));
    let control = provisioned(&plain);
    assert_eq!(
        (ended, control),
        (Some(Ok([true; 3])), Ok([true; 3])),
        "(beside the file, without it): the three files are written"
    );
    assert_eq!(
        (fs::read(&displaced).ok(), laid(&displaced, &held)),
        (Some(vec![7; 32]), Some((true, 1))),
        "the displaced name's file: its bytes, and whether its name links the file laid there with its \
         one name"
    );
    let watched = data_opened(&displaced, || drop(fs::read(&displaced)));
    assert_eq!(
        (opened, watched),
        (false, true),
        "(whether the provision opened the displaced name's file for data, control: whether the watch \
         reports a read of the file)"
    );
}

/// The drive that the owners' cases divide, and the names of its two ranges.
const DRIVE: &str = "vol-0123456789abcd";
const RANGES: [&str; 2] = ["vol-0123456789abcd20", "vol-0123456789abcd21"];

/// The metadata of the host that the owners' cases sign for.
struct Metadata;

impl crate::bind::Metadata for Metadata {
    fn get(&self, path: &str) -> io::Result<String> {
        Ok(match path {
            "instance-id" => INSTANCE.to_owned(),
            "placement/availability-zone" => HOST.az.to_owned(),
            _ => panic!("the admission reads no {path}"),
        })
    }
}

/// The entry of the drive or of a range of it, under `volume`.
fn drive(volume: &str) -> NvmeBinding {
    NvmeBinding {
        volume: volume.to_owned(),
        ..mapped(DeviceKind::Nvme)
    }
}

fn private_dir(path: &Path) {
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
}

/// An entry as a listing holds it: its path below the listed directory, its device and inode, its mode and its
/// bytes. A directory, a link and every other entry that is no regular file is held with no bytes.
type Held = (PathBuf, u64, u64, u32, Vec<u8>);

/// The entries of `dir` and of each directory below it but those of `apart`, which are held as entries with
/// nothing below them, in the order of their paths below `dir`. Each entry is read with no link followed and is
/// returned with a pin of it, which opens nothing of the entry, so a FIFO keeps no listing waiting.
fn held(dir: &Path, apart: &[PathBuf]) -> Vec<(Held, fs::File)> {
    let mut entries = Vec::new();
    let mut below = vec![PathBuf::new()];
    while let Some(at) = below.pop() {
        for entry in fs::read_dir(dir.join(&at)).unwrap() {
            let (name, path) = entry
                .map(|entry| (entry.file_name(), entry.path()))
                .unwrap();
            let pin = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
                .open(&path);
            let pin = pin.expect("the pin of a listed entry");
            let entry = pin.metadata().expect("the pinned entry's metadata");
            let bytes = match entry.is_file() {
                true => fs::read(&path).unwrap(),
                false => Vec::new(),
            };
            let name = at.join(name);
            if entry.is_dir() && !apart.contains(&path) {
                below.push(name.clone());
            }
            let entry = (name, entry.dev(), entry.ino(), entry.mode(), bytes);
            entries.push((entry, pin));
        }
    }
    entries.sort_by(|(one, _), (other, _)| one.cmp(other));
    entries
}

/// The entry under the lock's name as a listing holds it: its device and inode, and the mode and bytes that
/// [`held`] read.
type LockEntry = (u64, u64, u32, Vec<u8>);

/// What [`Rig::all`] lists. Two listings are equal where each directory holds the same entries and the same entry
/// under the lock's name, or none in both.
struct Stood {
    /// The entries of each directory and of the directories below it but the one under the lock's name, as
    /// [`held`] holds them.
    entries: Vec<Vec<Held>>,
    /// The entry under the lock's name in each directory, where one stands. The entry is read with no link
    /// followed, so a link or a FIFO under the name is held as what it is.
    locks: Vec<Option<LockEntry>>,
    /// A pin of each such entry, with no link followed: while the listing lives, no file made behind it takes the
    /// entry's device and inode, so a lock file that was removed and made again reads as another.
    pins: Vec<Option<fs::File>>,
    /// A pin of every other entry, which keeps that entry's device and inode from another file the same way.
    others: Vec<fs::File>,
}

impl PartialEq for Stood {
    fn eq(&self, other: &Self) -> bool {
        (&self.entries, &self.locks) == (&other.entries, &other.locks)
    }
}

impl std::fmt::Debug for Stood {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { entries, locks, .. } = self;
        write!(f, "entries {entries:?}, lock files {locks:?}")
    }
}

impl Stood {
    /// The root's place in a listing, behind the files directory's.
    const ROOT: usize = 1;
    /// The owners' places in a listing.
    const OWNERS: [usize; 2] = [2, 3];

    /// This listing with no lock file in each directory of `first` where `before` lists none and this listing
    /// holds what a first lock makes, an empty regular file of mode 0600: the directories whose lock the compared
    /// step takes, since the first lock of a directory makes its file. Every other entry under the lock's name
    /// stays an entry. A lock file that `before` lists stays held to the same entry, and so does every directory
    /// outside `first`: the files directory, which no step locks, is never among them.
    fn since(mut self, before: &Self, first: &[usize]) -> Self {
        let made = |lock: &LockEntry| lock.2 == (libc::S_IFREG | 0o600) && lock.3.is_empty();
        for &dir in first {
            assert_ne!(dir, 0, "no step locks the files directory");
            if before.locks[dir].is_none() && self.locks[dir].as_ref().is_some_and(made) {
                self.locks[dir] = None;
            }
        }
        self
    }
}

impl Rig {
    /// The root of [`DRIVE`] for the count of owners that `owners` states, with two owners' directories below it,
    /// each bound to an interface alone.
    fn shared(owners: u8) -> Self {
        let rig = Self::new();
        let root = Mappings {
            nvme: Some(drive(DRIVE)),
            ..sample(None)
        };
        root.write(&rig.state.path("mappings")).unwrap();
        for owner in 0..RANGES.len() {
            private_dir(&rig.owner(owner, ""));
            let own = Mappings {
                nvme: None,
                eni: Some(eni(0)),
                ..sample(None)
            };
            own.write(&rig.owner(owner, "mappings")).unwrap();
        }
        let text = rig.text(&rig.files.path("principals.1"), &[]);
        let text = format!("{text}owners={owners}\n");
        drop(rig.files.file("owner.conf", text.as_bytes(), 0o600));
        rig
    }

    /// The entry `name` of an owner's directory.
    fn owner(&self, owner: usize, name: &str) -> PathBuf {
        self.state.path(&format!("owner.{owner}")).join(name)
    }

    /// The entries of the files directory, of the root and of both owners' directories, in that order, each with
    /// what stands below it, and every entry held to the entry it is, by its device and inode: a step that leaves
    /// this listing as it stood removed, replaced and made no entry, a lock file among them. An owner's directory
    /// is listed in its own place, and the root's listing holds it as an entry with nothing below it.
    fn all(&self) -> Stood {
        let owners: Vec<PathBuf> = (0..RANGES.len())
            .map(|owner| self.state.path(&format!("owner.{owner}")))
            .collect();
        let mut dirs = vec![self.files.path(""), self.state.path("")];
        dirs.extend(owners.iter().cloned());
        let mut stood = Stood {
            entries: Vec::new(),
            locks: Vec::new(),
            pins: Vec::new(),
            others: Vec::new(),
        };
        for dir in &dirs {
            let mut entries = held(dir, &owners);
            let lock = (entries.iter()).position(|((name, ..), _)| name == Path::new("bind.lock"));
            let (lock, pin) = match lock.map(|at| entries.remove(at)) {
                Some(((_, device, inode, mode, bytes), pin)) => {
                    (Some((device, inode, mode, bytes)), Some(pin))
                }
                None => (None, None),
            };
            let (entries, pins): (Vec<Held>, Vec<fs::File>) = entries.into_iter().unzip();
            stood.entries.push(entries);
            stood.others.extend(pins);
            stood.locks.push(lock);
            stood.pins.push(pin);
        }
        stood
    }

    /// Waits until the lock of the root's directory `below` reads as free, for [`once_free`]'s ten seconds at the
    /// most. An owner lock's lock of its file ends when the last descriptor of its open file closes, and a child
    /// that another case of this process forked holds a copy of the open file until its exec: the wait covers
    /// that end. It asks for the lock on an open file of its own and ends its take by an unlock, where a close
    /// would leave the lock to a child forked during the take. A directory with no lock file had no lock, and an
    /// entry under the name that is no regular file is refused with no open for data.
    fn unheld(&self, below: &str) {
        let entry = self.state.path(below).join("bind.lock");
        let lock = match HeldDirectory::regular_at(&entry, false) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return,
            lock => lock.expect("the lock file opens"),
        };
        let asked = once_free(|| lock.try_lock().map_err(io::Error::from), would_block);
        asked.expect("the lock, once no copy of an earlier open file holds it");
        lock.unlock().expect("the unlock of the wait's own file");
    }

    /// One provision of the root and of each owner, with the line of its end. The provision is asked once, behind
    /// a wait for each owner's lock: one that refused with a held lock at one ask and answered as expected at the
    /// next would pass a case that asked it again. The wait hides a provision whose earlier run left an owner's
    /// lock held for less than the wait's ten seconds: the ask that such a lock would refuse is made only once the
    /// lock reads as free.
    fn each<E>(&self, entropy: fn() -> E) -> Result<String, String>
    where
        E: FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    {
        for owner in 0..RANGES.len() {
            self.unheld(&format!("owner.{owner}"));
        }
        self.each_once(entropy())
    }

    fn each_once(
        &self,
        entropy: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<String, String> {
        let lock = self.free("");
        self.provision().0.each(&lock, HOST, entropy).0
    }

    /// The lock of the root or of the directory `below` it, once no copy of an earlier one stands.
    fn free(&self, below: &str) -> OwnerLock {
        acquired_once_free(&self.state.path(below)).expect("the directory's lock")
    }

    /// What the start of the range `volume` reads in the directory of `owner`: the volume that its binding names.
    fn read(&self, owner: usize, volume: &str) -> Result<String, AdmissionError> {
        let setup = Setup::new();
        let lock = self.free(&format!("owner.{owner}"));
        lock.lend_entry(drive(volume))
            .expect("the lock takes the range's entry");
        let admitted = lock.admitted_binding(setup.host(), &Metadata);
        admitted.map(|(_, binding)| binding.volume)
    }

    /// Signs `assignment` under the root's host key over the assignment of owner 1.
    fn signed_over(&self, assignment: Assignment) {
        let key = fs::read(self.state.path("host.key")).unwrap();
        let key: [u8; 32] = key.try_into().unwrap();
        fs::write(self.owner(1, "assignment"), assignment.sign(&key).unwrap()).unwrap();
    }

    fn named(&self, owner: usize) -> String {
        let dir = self.owner(owner, "");
        let dir = dir.to_str().unwrap().trim_end_matches('/').to_owned();
        format!("owner {owner} of {} in {dir}", RANGES[owner])
    }
}

/// The listing that the cases of two owners compare holds the entry under the lock's name in each directory to the
/// entry that stood: its device and inode, its type and mode, and its bytes. A lock file that a first lock made is an
/// entry, which [`Stood::since`] leaves out only in a directory that the compared step is to lock, and never in the
/// files directory. One that was written to, moved aside behind a link, removed or made again under its name is
/// another listing, and the listing keeps the entry that stood open. Rejects a listing that leaves every lock file
/// out, one that follows a link under the name, one that allows a first lock in every directory, and one that lets
/// go of the entries it listed.
#[test]
fn the_listing_of_a_root_of_two_owners_holds_each_lock_file_and_allows_the_one_a_first_lock_makes()
{
    let rig = Rig::shared(2);
    let aside = rig.owner(0, "aside");
    private_dir(&aside);
    let unlocked = rig.all();
    let [first, second] = Stood::OWNERS;
    drop(rig.free("owner.0"));
    let locked = rig.all();
    assert_ne!(locked, unlocked, "a first lock's file is an entry");
    let allowed = rig.all().since(&unlocked, &[first]);
    assert_eq!(allowed, unlocked, "and is allowed where the step locks");
    let elsewhere = rig.all().since(&unlocked, &[Stood::ROOT, second]);
    assert_ne!(elsewhere, unlocked, "and in no other directory");
    let stays = rig.all().since(&locked, &[first]);
    assert_eq!(stays, locked, "a lock file that stays");
    let lock = rig.owner(0, "bind.lock");
    fs::write(&lock, b"written").unwrap();
    assert_ne!(rig.all(), locked, "a lock file written to");
    fs::write(&lock, b"").unwrap();
    assert_eq!(rig.all(), locked, "premise: the lock file as it stood");
    // The file that stood leaves every listed directory and stands behind a link under its name.
    fs::rename(&lock, aside.join("bind.lock")).unwrap();
    symlink(aside.join("bind.lock"), &lock).unwrap();
    assert_ne!(rig.all(), locked, "a link to the lock file that stood");
    fs::remove_file(aside.join("bind.lock")).unwrap();
    let dangling = rig.all().since(&unlocked, &[]);
    assert_ne!(dangling, unlocked, "a link that leads nowhere is an entry");
    fs::remove_file(&lock).unwrap();
    let removed = rig.all().since(&locked, &[first]);
    assert_ne!(removed, locked, "a lock file removed");
    let pin = locked.pins[first]
        .as_ref()
        .expect("the pin of owner 0's lock file");
    let pinned = pin.metadata().unwrap();
    let numbers = locked.locks[first].as_ref().map(|lock| (lock.0, lock.1));
    assert_eq!(
        (Some((pinned.dev(), pinned.ino())), pinned.nlink()),
        (numbers, 0),
        "the listing keeps the removed file open, so its numbers go to no other file"
    );
    drop(fs::File::create_new(&lock).unwrap());
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).unwrap();
    assert_ne!(rig.all(), locked, "a lock file made again");
    let again = rig.all().since(&locked, &[first]);
    assert_ne!(again, locked, "a lock file made again");
    let before = rig.all();
    drop(fs::File::create_new(rig.files.path("bind.lock")).unwrap());
    let misplaced = rig.all().since(&before, &[Stood::ROOT, first, second]);
    assert_ne!(misplaced, before, "a lock file in the files directory");
}

/// The listing holds every entry to the file it is and lists what stands below a directory: a file replaced by the
/// same bytes under its name and mode is another listing, and so is an entry made below the store directory.
/// Rejects a listing that holds an entry by its name, mode and bytes alone, and one that lists a directory by its
/// name alone.
#[test]
fn the_listing_of_a_root_of_two_owners_holds_each_entry_to_its_file_and_lists_what_stands_below_a_directory()
 {
    let rig = Rig::shared(2);
    let before = rig.all();
    let (mappings, aside) = (rig.owner(0, "mappings"), rig.owner(0, "aside"));
    fs::copy(&mappings, &aside).unwrap();
    fs::rename(&aside, &mappings).unwrap();
    assert_ne!(rig.all(), before, "an entry replaced by the same bytes");
    let store = rig.state.path("soak-store");
    private_dir(&store);
    let stored = rig.all();
    fs::write(store.join("shard-1"), b"").unwrap();
    assert_ne!(rig.all(), stored, "an entry made below a directory");
    fs::remove_file(store.join("shard-1")).unwrap();
    assert_eq!(rig.all(), stored, "premise: the directory as it stood");
}

/// Where no lock file stood, [`Stood::since`] leaves out an empty regular file of mode 0600 under the lock's name
/// in a directory that the compared step is to lock, and no other entry there. Rejects a listing that leaves out
/// whatever a step leaves under the lock's name: a link, a FIFO, a file that others may write and a file with
/// bytes.
#[test]
fn the_listing_of_a_root_of_two_owners_allows_under_the_lock_s_name_a_first_lock_s_empty_file_alone()
 {
    let rig = Rig::shared(2);
    let unlocked = rig.all();
    let [first, _] = Stood::OWNERS;
    let lock = rig.owner(0, "bind.lock");
    let moded = |mode: u32, bytes: &[u8]| {
        fs::write(&lock, bytes).unwrap();
        fs::set_permissions(&lock, fs::Permissions::from_mode(mode)).unwrap();
    };
    let left = |plant: &dyn Fn()| {
        plant();
        let listing = rig.all().since(&unlocked, &[first]);
        fs::remove_file(&lock).unwrap();
        listing
    };
    let made = left(&|| moded(0o600, b""));
    assert_eq!(made, unlocked, "what a first lock makes");
    let link = left(&|| symlink("mappings", &lock).unwrap());
    assert_ne!(link, unlocked, "a link under the lock's name");
    let fifo = left(&|| make_fifo(&lock));
    assert_ne!(fifo, unlocked, "a FIFO under the lock's name");
    let open = left(&|| moded(0o666, b""));
    assert_ne!(open, unlocked, "a file that others may write");
    let written = left(&|| moded(0o600, b"held"));
    assert_ne!(written, unlocked, "a file with bytes");
}

/// EACH-OWNER: behind one provision the start of each range admits the assignment in its owner's directory over the
/// entry of its own range, and the root keeps the drive's. Rejects a provision that signs for the root alone and one
/// that signs for the drive in each directory. A second one changes no byte.
#[test]
fn a_root_of_two_owners_gets_an_assignment_for_each_range_and_a_second_run_changes_no_byte() {
    let rig = Rig::shared(2);
    let [first, second] = [rig.named(0), rig.named(1)];
    assert_eq!(
        rig.each(draws),
        Ok(format!(
            "the principal key file written, the host key written, the assignment written; \
             {first}: the host key written, the assignment written; \
             {second}: the host key written, the assignment written; no shipped build starts several owners"
        ))
    );
    for (owner, range) in RANGES.iter().enumerate() {
        assert_eq!(rig.read(owner, range).as_deref(), Ok(*range));
        let lock = rig.free(&format!("owner.{owner}"));
        let assignment = lock.verified_assignment().unwrap();
        let fields = assignment.fields();
        let shard = ["shard-1", "shard-2"][owner];
        assert_eq!((&*fields.shard, fields.content), (shard, Content::Format));
        assert_eq!(fields.incarnation, Incarnation::new(1).unwrap());
        for name in ["host.key", "assignment"] {
            let mode = fs::metadata(rig.owner(owner, name)).unwrap().mode() & 0o7777;
            assert_eq!(mode, 0o600, "{name} of owner {owner}");
        }
        let key = fs::read(rig.owner(owner, "host.key")).unwrap();
        assert_eq!(key, [[1; 16], [2; 16]].concat(), "the host's one key");
    }
    let root = rig.free("").verified_assignment().unwrap();
    assert_eq!(&*root.fields().volume, DRIVE);
    let before = rig.all();
    assert_eq!(
        rig.each(|| no_draw),
        Ok(format!(
            "the principal key file kept, the host key kept, the assignment kept; \
             {first}: the host key kept, the assignment kept; \
             {second}: the host key kept, the assignment kept; no shipped build starts several owners"
        ))
    );
    assert_eq!(rig.all(), before);
}

/// The start of a range refuses the files of its neighbour, which verify under the host's one key.
#[test]
fn the_start_of_a_range_refuses_the_assignment_of_its_neighbour() {
    let rig = Rig::shared(2);
    rig.each(draws).unwrap();
    fs::copy(rig.owner(0, "assignment"), rig.owner(1, "assignment")).unwrap();
    assert_eq!(rig.read(1, RANGES[1]), Err(AdmissionError::Volume));
    assert_eq!(rig.read(0, RANGES[0]).as_deref(), Ok(RANGES[0]));
}

const OWNERS_CUT_CASE: &str = "host::provision::tests::a_provision_that_ends_between_two_owners_leaves_no_wrong_assignment_and_the_next_one_finishes_it";

/// A process that dies at a rename of owner 1's files leaves owner 0's assignment whole and none for owner 1. The next
/// provision writes what is absent and changes no byte of what stands. Rejects a write of owner 1's assignment ahead
/// of its bytes, and a second run that refuses the half.
#[test]
fn a_provision_that_ends_between_two_owners_leaves_no_wrong_assignment_and_the_next_one_finishes_it()
 {
    if exact_child::is_child(OWNERS_CUT_CASE) {
        exact_child::report(&exact_child::entered(OWNERS_CUT_CASE));
        let env = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("{key} is set"));
        let conf = PathBuf::from(env(CUT_CONF));
        let at: usize = env(CUT_AT).parse().expect("the rename's number");
        let config = Config::load(&conf).expect("the parent's configuration");
        let provision = Provision::admitted(&conf, &config, &Host::system()).expect("the places");
        let lock = OwnerLock::acquire(&config.state).expect("the root's lock");
        let mut renames = 0;
        let observe = move |step| {
            renames += usize::from(step == RecordStep::Rename);
            if step == RecordStep::Rename && renames == at {
                // SAFETY: `_exit` ends this child, which runs this one case, with no cleanup of the writer.
                unsafe { libc::_exit(CUT_STATUS) }
            }
        };
        let (ended, _) = scripted_run(&[], observe, || provision.each(&lock, HOST, draws()));
        panic!("the provision passed rename {at}: {:?}", ended.0);
    }
    // Ahead of rename 6 stand the key file, the root's two files and owner 0's two.
    for (at, second) in [
        ("6", "the host key written, the assignment written"),
        ("7", "the host key kept, the assignment written"),
    ] {
        let rig = Rig::shared(2);
        let conf = rig.files.path("owner.conf");
        let env = [
            (CUT_CONF, conf.as_os_str()),
            (CUT_AT, std::ffi::OsStr::new(at)),
        ];
        let child = ExactChild::spawn(OWNERS_CUT_CASE, &env).expect("the child starts");
        let outcome = child.finish(Instant::now() + Duration::from_secs(60));
        let cut =
            matches!(&outcome, Outcome::Failed { status, .. } if status.code() == Some(CUT_STATUS));
        assert!(cut, "the child exits at rename {at}: {outcome:?}");
        assert_eq!(rig.read(0, RANGES[0]).as_deref(), Ok(RANGES[0]), "{at}");
        assert!(!rig.owner(1, "assignment").exists(), "{at}");
        let stood = fs::read(rig.owner(0, "assignment")).unwrap();
        let again = rig.each(|| no_draw).expect("the next provision finishes");
        let ends = format!(
            "; {}: {second}; no shipped build starts several owners",
            rig.named(1)
        );
        assert!(again.ends_with(&ends), "{at}: {again}");
        assert_eq!(rig.read(1, RANGES[1]).as_deref(), Ok(RANGES[1]), "{at}");
        assert_eq!(fs::read(rig.owner(0, "assignment")).unwrap(), stood, "{at}");
    }
}

/// A write that fails for owner 1 names the owner whose assignment stands and the one whose does not.
#[test]
fn a_failed_write_of_one_owner_says_which_owners_assignments_stand() {
    let rig = Rig::shared(2);
    let creates = [Scripted::Pass; 5].map(|pass| (RecordStep::Create, pass));
    let denied = (RecordStep::Create, Scripted::Errno(libc::EACCES));
    let outcomes = [&creates[..], &[denied]].concat();
    let (ended, _) = scripted_run(&outcomes, |_| {}, || rig.each(draws));
    let error = io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        ended,
        Err(format!(
            "{}: the host key is not written: {error}; of the three files these stand: the principal key \
             file, the host key, the assignment; owners whose assignment stands: 0; owners with none: 1",
            rig.named(1)
        ))
    );
    rig.each(|| no_draw).expect("a second provision finishes");
    assert_eq!(rig.read(1, RANGES[1]).as_deref(), Ok(RANGES[1]));
}

/// RANGE-BY-NAME: a file of owner 1 that is not this host's for this range is refused by what it names, ahead of the
/// first write of any directory: owner 0's files are absent and stay so. Rejects a provision that checks an owner's
/// directory behind the writes of the one ahead of it.
#[test]
fn an_owner_s_file_of_another_host_drive_or_count_is_refused_by_name_and_nothing_is_written() {
    let range = |volume: &str| lab_assignment(HOST, volume.to_owned(), 2);
    let elsewhere = Signs {
        instance: "i-0fffffffffffffff0",
        ..HOST
    };
    let own = RANGES[1];
    let rows = [
        (
            lab_assignment(elsewhere, own.to_owned(), 2),
            format!("another host's: it names {own} on i-0fffffffffffffff0"),
        ),
        (
            range("vol-fedcba987654321"),
            format!("another drive's: it names vol-fedcba987654321 on {INSTANCE}"),
        ),
        (
            range("vol-fedcba9876543221"),
            format!("another drive's: it names vol-fedcba9876543221 on {INSTANCE}"),
        ),
        (
            range("vol-0123456789abcd41"),
            format!("of another count of owners: it names vol-0123456789abcd41 on {INSTANCE}"),
        ),
        (
            range(DRIVE),
            format!("the whole drive's: it names {DRIVE} on {INSTANCE}"),
        ),
        (
            range(RANGES[0]),
            format!("another owner's: it names {} on {INSTANCE}", RANGES[0]),
        ),
    ];
    let behind = "it is kept as it stands and nothing is written; of the three files these stand: the \
                  principal key file, the host key, the assignment; owners whose assignment stands: 1; \
                  owners with none: 0";
    let refused = |plant: &dyn Fn(&Rig), why: &str| {
        let rig = Rig::shared(2);
        rig.each(draws).unwrap();
        for name in ["host.key", "assignment"] {
            fs::remove_file(rig.owner(0, name)).unwrap();
        }
        plant(&rig);
        let before = rig.all();
        let line = format!("{}: {why}; {behind}", rig.named(1));
        assert_eq!(rig.each(|| no_draw), Err(line));
        assert_eq!(rig.all(), before, "{why}");
    };
    for (assignment, whose) in rows {
        let plant = |rig: &Rig| rig.signed_over(assignment.clone());
        let why = format!(
            "the assignment that stands is {whose}, and this run signs for {own} on {INSTANCE}"
        );
        refused(&plant, &why);
    }
    // A host key of another host, with an assignment for this range under it.
    let other_key = |rig: &Rig| {
        let signed = range(own).sign(&[9; 32]).unwrap();
        fs::write(rig.owner(1, "assignment"), signed).unwrap();
        fs::write(rig.owner(1, "host.key"), [9; 32]).unwrap();
    };
    let why = "the host key that stands is another than the one in the drive's state directory";
    refused(&other_key, why);
}

/// A reset that the lock of a later owner refuses has swept no owner's directory: a staged file of an earlier owner
/// stands as it stood, the reset reports no sweep, and its line says that nothing is removed. So does a reset
/// that holds every lock and finds a record file of the supervisor that is no regular file. The reset that goes
/// on sweeps the staged file and reports it. Rejects a reset that sweeps each owner's directory as it takes that
/// owner's lock, one that sweeps behind the last lock and ahead of its look at the record files, and one that
/// sweeps none.
#[test]
fn a_refused_reset_of_a_root_of_two_owners_sweeps_no_staged_file_of_an_owner() {
    let rig = Rig::shared(2);
    rig.each(draws).unwrap();
    let staged = rig.owner(0, "mappings.tmp");
    fs::write(&staged, b"").unwrap();
    let before = rig.all();
    let holder = rig.free("owner.1");
    // Each reset is asked once, behind a wait for the owners' locks that it is to find free.
    let reset = |free: &[&str]| {
        free.iter().for_each(|below| rig.unheld(below));
        let mut swept = Vec::new();
        let ended = (rig.provision().0).reset_swept(&mut rig.free(""), &mut swept);
        (ended, swept)
    };
    let (ended, swept) = reset(&["owner.0"]);
    let dir = rig.state.path("owner.1");
    let refused = format!(
        "owner 1 in {}: the state directory's lock is held; nothing is removed",
        dir.display()
    );
    assert_eq!(ended, Err(refused));
    assert!(swept.is_empty(), "a sweep behind a held lock: {swept:?}");
    assert_eq!(rig.all(), before, "the staged file and each lock file");
    drop(holder);
    let record = rig.state.path("supervisor");
    private_dir(&record);
    let before = rig.all();
    let (ended, swept) = reset(&["owner.0", "owner.1"]);
    let refused = "supervisor's records: the entry \"supervisor\" of the state directory is no regular \
                   file, and a reset empties records alone; nothing is removed";
    assert_eq!(ended, Err(refused.to_owned()));
    assert!(swept.is_empty(), "a sweep behind a refusal: {swept:?}");
    assert_eq!(rig.all(), before, "the staged file and each lock file");
    fs::remove_dir(&record).unwrap();
    let (ended, swept) = reset(&["owner.0", "owner.1"]);
    assert_eq!(ended, Ok(0), "no local record stands");
    let swept: Vec<(&Path, Vec<bool>)> = (swept.iter())
        .map(|(dir, report)| {
            let removed = report.iter().map(KeptStaging::removed);
            (dir.as_path(), removed.collect())
        })
        .collect();
    let [first, second] = [0, 1].map(|owner| rig.state.path(&format!("owner.{owner}")));
    assert_eq!(
        swept,
        [(first.as_path(), vec![true]), (second.as_path(), vec![])],
        "the sweep of each owner's directory, in the owners' order"
    );
    assert!(!fs::exists(&staged).unwrap(), "the staged file is swept");
}

/// A reset that a local record of an owner's directory refuses has swept no owner's directory: the staged file
/// of an earlier owner stands as it stood, the reset reports no sweep, and its line says that nothing is removed.
/// Rejects a reset that looks at an owner's local records only behind its sweeps of the owners' directories.
#[test]
fn a_reset_that_an_owner_s_local_record_refuses_sweeps_no_staged_file_of_an_owner() {
    let rig = Rig::shared(2);
    rig.each(draws).unwrap();
    fs::write(rig.owner(0, "mappings.tmp"), b"").unwrap();
    symlink("assignment", rig.owner(1, "authority")).unwrap();
    let before = rig.all();
    for below in ["owner.0", "owner.1"] {
        rig.unheld(below);
    }
    let mut swept = Vec::new();
    let ended = (rig.provision().0).reset_swept(&mut rig.free(""), &mut swept);
    let refused = "owner 1: local records: the entry \"authority\" of the state directory is no regular file, \
                   and a reset removes records alone; nothing is removed";
    assert_eq!(ended, Err(refused.to_owned()));
    assert!(swept.is_empty(), "a sweep behind a refusal: {swept:?}");
    assert_eq!(rig.all(), before, "the staged file and each entry");
}

/// A refusal of the reset behind its sweeps is a line written to what was done: where a sweep removed a staged
/// file, the line says that no record is removed behind the sweeps, and where no sweep removed an entry it says
/// that nothing is removed. Every record stands behind either. A local record that the reset's look ahead of its
/// sweeps took is no regular file by its second look: the entry changes through the seam ahead of the first
/// sweep, as only a change from outside the reset can change it. An entry of the store directory, which the reset
/// looks at behind its sweeps alone, changes the same way; that one row stands for each refusal of the store
/// directory and of the plan, which close with the same words. Rejects a reset whose line says that nothing is
/// removed behind a sweep that removed a staged file, and one that names a sweep which removed none.
#[test]
fn an_entry_that_changes_ahead_of_a_reset_s_sweeps_refuses_it_with_a_line_that_names_the_sweeps() {
    let rig = Rig::shared(2);
    rig.each(draws).unwrap();
    let records = [rig.state.path("authority"), rig.owner(0, "authority")];
    for record in &records {
        fs::write(record, b"a local record").unwrap();
    }
    let staged = rig.owner(0, "mappings.tmp");
    // One reset over a regular file at `changed`, which a link replaces ahead of the first sweep.
    let reset = |changed: &Path| {
        fs::write(changed, b"a local record").unwrap();
        for below in ["owner.0", "owner.1"] {
            rig.unheld(below);
        }
        let mut lock = rig.free("");
        let replaced = changed.to_owned();
        let ahead = ahead_of("ownerLockSweep", move || {
            fs::remove_file(&replaced).unwrap();
            symlink("assignment", &replaced).unwrap();
        });
        let mut swept = Vec::new();
        let ended = (rig.provision().0).reset_swept(&mut lock, &mut swept);
        drop(ahead);
        let link = fs::symlink_metadata(changed).unwrap().is_symlink();
        assert!(link, "premise: the entry changed behind the first look");
        fs::remove_file(changed).unwrap();
        let swept: Vec<Vec<bool>> = (swept.iter())
            .map(|(_, report)| report.iter().map(KeptStaging::removed).collect())
            .collect();
        (ended, swept)
    };
    let behind = "no record is removed behind the sweeps of the owners' directories, which removed a staged file";
    let local = |stands: &str| {
        Err(format!(
            "owner 1: local records: the entry \"authority\" of the state directory is no regular file, \
             and a reset removes records alone; {stands}"
        ))
    };
    let record = rig.owner(1, "authority");
    fs::write(&staged, b"").unwrap();
    let (ended, swept) = reset(&record);
    assert_eq!(ended, local(behind));
    assert_eq!(swept, [vec![true], vec![]], "each owner's sweep");
    assert!(!fs::exists(&staged).unwrap(), "the staged file is swept");
    let (ended, swept) = reset(&record);
    assert_eq!(ended, local("nothing is removed"));
    let none: [Vec<bool>; 2] = [vec![], vec![]];
    assert_eq!(swept, none, "no sweep removed an entry");
    let store = rig.state.path("soak-store");
    assert!(fs::exists(&store).unwrap(), "premise: a store directory");
    let stored = |stands: &str| {
        Err(format!(
            "soak store: the entry \"stray\" of the store directory is no regular file, and a reset removes \
             records alone; {stands}"
        ))
    };
    fs::write(&staged, b"").unwrap();
    let (ended, swept) = reset(&store.join("stray"));
    assert_eq!(ended, stored(behind));
    assert_eq!(swept, [vec![true], vec![]], "each owner's sweep");
    let (ended, swept) = reset(&store.join("stray"));
    assert_eq!(ended, stored("nothing is removed"));
    assert_eq!(swept, none, "no sweep removed an entry");
    for record in &records {
        let stands = fs::read(record).unwrap();
        assert_eq!(stands, b"a local record", "{}", record.display());
    }
}

/// A reset over a root whose owners' directories no lock has taken makes each owner's lock file and sweeps each
/// directory's own staged files, which it reports by the directory, in the owners' order. Rejects a reset whose take
/// of an owner's lock needs the lock's file to stand, and one that reports a directory's sweep under another's path.
#[test]
fn a_reset_of_a_root_whose_owners_no_lock_has_taken_makes_each_lock_file_and_sweeps_each_directory()
{
    let rig = Rig::shared(2);
    let staged = [
        &["mappings.tmp"][..],
        &["authority.tmp", "mappings.tmp"][..],
    ];
    for (owner, names) in staged.iter().enumerate() {
        let lock = rig.owner(owner, "bind.lock");
        assert!(!fs::exists(lock).unwrap(), "premise: no lock file");
        for name in *names {
            fs::write(rig.owner(owner, name), b"").unwrap();
        }
    }
    let mut swept = Vec::new();
    let ended = (rig.provision().0).reset_swept(&mut rig.free(""), &mut swept);
    assert_eq!(ended, Ok(0), "no local record stands behind the sweeps");
    let swept: Vec<(PathBuf, Vec<bool>)> = (swept.iter())
        .map(|(dir, report)| {
            let removed = report.iter().map(KeptStaging::removed);
            (dir.clone(), removed.collect())
        })
        .collect();
    let expected: Vec<(PathBuf, Vec<bool>)> = (staged.iter().enumerate())
        .map(|(owner, names)| (rig.owner(owner, ""), vec![true; names.len()]))
        .collect();
    assert_eq!(swept, expected, "each directory's own sweep");
    for (owner, names) in staged.iter().enumerate() {
        let lock = rig.owner(owner, "bind.lock");
        assert!(fs::exists(lock).unwrap(), "the take makes the lock file");
        for name in *names {
            let stage = rig.owner(owner, name);
            assert!(!fs::exists(stage).unwrap(), "{name} of owner {owner}");
        }
    }
}

/// A root that is not bound for the count of owners that the configuration names gets no file: an owner's directory
/// that is absent, held or not bound, one that records a volume, a count above the kind's and a drive whose name
/// takes no range.
#[test]
fn a_root_that_is_not_bound_for_each_owner_gets_no_file() {
    let refused = |owners: u8, plant: &dyn Fn(&Rig) -> Option<OwnerLock>, why: &str| {
        let rig = Rig::shared(owners);
        let held = plant(&rig);
        let before = rig.all();
        let ended = match held {
            Some(_) => rig.each_once(draws()),
            None => rig.each(draws),
        };
        let ended = ended.unwrap_err();
        assert!(
            ended.starts_with(&why.replace("@", &rig.named(1))),
            "{ended}"
        );
        assert!(
            ended.ends_with(
                "; none of the three files stands; owners whose assignment stands: none; owners with none: 0, 1"
            ),
            "{ended}"
        );
        // A row whose refusal names an owner has taken the owners' locks ahead of it, and each first lock made its
        // file. A row that the values of owners refuse has taken the root's lock alone.
        let [first, second] = Stood::OWNERS;
        let locked: &[usize] = match why.starts_with('@') {
            true => &[Stood::ROOT, first, second],
            false => &[Stood::ROOT],
        };
        assert_eq!(rig.all().since(&before, locked), before, "{why}");
        drop(held);
    };
    let moved = |rig: &Rig| {
        fs::remove_file(rig.owner(1, "mappings")).unwrap();
        None
    };
    refused(
        2,
        &moved,
        "@: the mappings cannot be read, are a file another user owns",
    );
    let taken = |rig: &Rig| Some(rig.free("owner.1"));
    refused(2, &taken, "@: the state directory's lock is held; ");
    let whole = |rig: &Rig| {
        let own = Mappings {
            nvme: Some(drive(DRIVE)),
            ..sample(None)
        };
        own.write(&rig.owner(1, "mappings")).unwrap();
        None
    };
    refused(2, &whole, "@: the mappings record a volume");
    let long = |rig: &Rig| {
        let root = Mappings {
            nvme: Some(drive("vol-0123456789abcdef0")),
            ..sample(None)
        };
        root.write(&rig.state.path("mappings")).unwrap();
        None
    };
    let split = "the values of owners are refused: the mapped entry names no drive that splits into 2 ranges";
    refused(2, &long, split);
    let shared = |rig: &Rig| {
        sample(None).write(&rig.state.path("mappings")).unwrap();
        None
    };
    let most =
        "the values of owners are refused: 2 owners pass the 1 that share one device of kind `ebs`";
    refused(2, &shared, most);

    let rig = Rig::shared(4);
    let ended = rig.each(draws).unwrap_err();
    let absent = format!(
        "owner 2 of vol-0123456789abcd42 in {}: the state directory's lock: ",
        rig.state.path("owner.2").display()
    );
    assert!(ended.starts_with(&absent), "{ended}");
    assert!(
        ended.ends_with("stands: none; owners with none: 0, 1, 2, 3"),
        "{ended}"
    );
}

/// A reset over the root of two owners removes the local records of the root and of each `owner.<k>` and keeps every
/// identity. One that meets an owner's lock held names the first such owner in the owners' order and removes nothing.
/// Rejects a reset that empties the store alone, behind which each owner's record names a tenure of the ended cycle,
/// and one that names the last owner whichever lock is held.
#[test]
fn a_reset_of_a_root_of_two_owners_removes_each_owner_s_local_records_or_nothing() {
    let rig = Rig::shared(2);
    rig.each(draws).unwrap();
    let identities = rig.all();
    let retained = "authority-refused-0a1b";
    let records = [
        rig.state.path("authority"),
        rig.owner(0, "authority"),
        rig.owner(1, "authority"),
        rig.owner(1, retained),
    ];
    for record in &records {
        fs::write(record, b"a local record").unwrap();
    }
    let before = rig.all();
    let holder = rig.free("owner.1");
    let refused = |owner: usize| {
        let dir = rig.state.path(&format!("owner.{owner}"));
        let dir = dir.display();
        format!("owner {owner} in {dir}: the state directory's lock is held; nothing is removed")
    };
    let reset = || rig.provision().0.reset(&mut rig.free(""));
    // Each reset of the case is asked once, where the module's takes ask again while a lock reads as held: a reset
    // that named another owner's lock, or refused with no lock held, at one ask and gave the expected answer at the
    // next would pass a case that asked it again. So the case itself sees to the locks a reset is to find free. The
    // provision above took owner 0's lock and closed it, and a child that another case of this process forked
    // meanwhile holds a copy of that open file, and the lock with it, until its exec. Ahead of a reset the case
    // asks for such a lock on an open file of its own until the lock is free, for `once_free`'s ten seconds at the
    // most, and ends its take by an unlock, which frees the lock in every copy of that file, where a close would
    // leave it held by a child forked during the take. A membership of the fixture's `LIVE` would keep off only a
    // child that starts through `spawn_quiet`; the wait holds for a child of any start.
    let taken = |owner: usize| {
        let lock = fs::File::open(rig.owner(owner, "bind.lock")).unwrap();
        let asked = once_free(|| lock.try_lock().map_err(io::Error::from), would_block);
        asked.expect("an owner's lock, once no copy of an earlier open file holds it");
        lock
    };
    let first = taken(0);
    // Both owners' locks are held, owner 0's by the case's own file: the reset names the first it asks for.
    assert_eq!(reset(), Err(refused(0)));
    assert_eq!(rig.all(), before);
    first.unlock().unwrap();
    assert_eq!(reset(), Err(refused(1)));
    assert_eq!(rig.all(), before);
    drop(holder);
    // The reset that named owner 1 took and closed owner 0's lock, and the holder's file is closed: a copy may hold
    // either lock.
    for owner in 0..2 {
        taken(owner).unlock().unwrap();
    }
    assert_eq!(reset(), Ok(records.len()));
    fs::remove_dir(rig.state.path("soak-store")).unwrap();
    assert_eq!(rig.all(), identities);
}

/// One provision of the root that `lock` holds and of each owner of `config`, on the sample's host in its zone, with the
/// configuration and the principal key file in `files`.
pub(crate) fn init(config: &Config, files: &Path, host: &Host, lock: &OwnerLock) -> String {
    let path = files.join("owner.conf");
    crate::bind::authority_tests::private(&path, b"the configuration's place");
    let mappings = lock.mappings().unwrap();
    let az = crate::failover::assignment_tests::sample().az;
    let signs = Signs {
        instance: &mappings.instance,
        boot: &mappings.boot,
        az: &az,
    };
    let provision = Provision::admitted(&path, config, host);
    let provision = provision.unwrap_or_else(|refused| panic!("the places: {refused}"));
    let (ended, _) = provision.each(lock, signs, draws());
    ended.unwrap_or_else(|refused| panic!("init: {refused}"))
}

pub(crate) fn reset(config: &Config, files: &Path, host: &Host, lock: &mut OwnerLock) {
    let provision = Provision::admitted(&files.join("owner.conf"), config, host);
    let provision = provision.unwrap_or_else(|refused| panic!("the places: {refused}"));
    let removed = provision.reset(lock);
    removed.unwrap_or_else(|refused| panic!("reset: {refused}"));
}
