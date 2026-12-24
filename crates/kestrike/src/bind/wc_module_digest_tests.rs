//! An approved module's file must hash to the SHA-256 the manifest approves for it.
//!
//! `Host::check_wc` passes only when every approved module's file hashes to the SHA-256 the manifest
//! approves for it, and refuses `WcError::Module` naming the module whose file is unreadable or hashes to
//! another digest, the first such module in manifest order.
//!
//! Every case builds its own fixture host, whose manifest approves `vfio_pci`, `vfio` and `vfio_pci_core`, all
//! three loaded, each file declaring the approved `srcversion` and hashing to its approved digest. The file of
//! `vfio_pci_core`, the last module of the manifest, spans three reads of `CHUNK` bytes, so the check hashes it
//! first and reads the results in another order than it produced them. One edit is applied, the check runs, and
//! the fixture is dropped before the test asserts on the returned value.
//!
//! - `files_that_hash_to_their_approved_digests_pass`: the sibling, no edit, and each changed file of the next
//!   test once the manifest approves its new digest. A refusal elsewhere comes from the disagreement alone.
//! - `a_file_changed_outside_its_srcversion_entry_is_refused_module`: one bit changed in a byte before the
//!   entry, in a byte of every later read and in the last byte. The entry stays as it was, so the digest alone
//!   tells the file from the approved one.
//! - `another_digest_in_the_manifest_is_refused_module`: the approved digest with one digit changed, and the
//!   digest the manifest approves for another module's file.
//! - `an_unreadable_file_is_refused_module`: the file is absent, and a directory lies in its place.
//! - `the_refusal_names_the_first_failing_module_of_the_manifest`: two files are at fault, for every pair of
//!   modules and both orders of the two kinds of fault, and the refusal names the one the manifest lists first.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::fixture::{Fixture, SRCVERSION};
use super::host::CHUNK;
use super::wc::{WcError, WcManifest, WcModule, sha256};

/// The approved modules, in manifest order.
const MODULES: [&str; 3] = ["vfio_pci", "vfio", "vfio_pci_core"];

/// The key of the entry that declares a module file's `srcversion`.
const KEY: &str = "srcversion=";

/// A short module file: the entry lies between other bytes of its one read.
fn short_module() -> Vec<u8> {
    format!("\x7fELF vfio\0{KEY}{SRCVERSION}\0depends=\0").into_bytes()
}

/// A module file of three reads whose entry lies in the first.
fn long_module() -> Vec<u8> {
    // High-bit filler never forms the ASCII key.
    let filler = |len: usize| (0..len).map(|i| (i % 251) as u8 | 0x80);
    let mut bytes: Vec<u8> = filler(100).collect();
    bytes.extend_from_slice(format!("{KEY}{SRCVERSION}\0").as_bytes());
    bytes.extend(filler(2 * CHUNK + 1000));
    bytes
}

/// A fixture host and the manifest that approves its three modules.
struct Approved {
    fixture: Fixture,
    manifest: WcManifest,
}

impl Approved {
    /// The host with every module loaded and every file hashing to its approved digest.
    fn new() -> Self {
        let fixture = Fixture::new(512);
        let mut manifest = Fixture::manifest_of(&fixture.host);
        for (name, file, bytes) in [
            (MODULES[1], "/lib/vfio.ko", short_module()),
            (MODULES[2], "/lib/vfio-pci-core.ko", long_module()),
        ] {
            fixture.file(
                &format!("sys/module/{name}/srcversion"),
                &format!("{SRCVERSION}\n"),
            );
            fixture.file(&format!("sys/module/{name}/initstate"), "live\n");
            place(&fixture, Path::new(file), &bytes);
            manifest.modules.push(WcModule {
                name: name.to_owned(),
                file: file.into(),
                sha256: sha256(&bytes),
                srcversion: SRCVERSION.to_owned(),
            });
        }
        Self { fixture, manifest }
    }

    /// Where the file of module `index` lies in the fixture's tree.
    fn path(&self, index: usize) -> PathBuf {
        under(&self.fixture, &self.manifest.modules[index].file)
    }

    /// Replaces the file of module `index` with `bytes`.
    fn write(&self, index: usize, bytes: &[u8]) {
        place(&self.fixture, &self.manifest.modules[index].file, bytes);
    }

    /// Removes the file of module `index`.
    fn remove(&self, index: usize) {
        fs::remove_file(self.path(index)).unwrap();
    }

    /// `check_wc`'s answer for the host and the manifest as they are now. The fixture is dropped before the answer returns.
    fn check(self) -> Result<(), WcError> {
        let outcome = self.fixture.host.check_wc(&self.manifest);
        drop(self.fixture);
        outcome
    }
}

/// Where the host's absolute path `file` lies in the fixture's tree.
fn under(fixture: &Fixture, file: &Path) -> PathBuf {
    fixture.root.join(file.strip_prefix("/").unwrap())
}

/// Writes `bytes` as the host's file `file`.
fn place(fixture: &Fixture, file: &Path, bytes: &[u8]) {
    let path = under(fixture, file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// The approved bytes of each module's file, in manifest order, read from a host that is dropped before they return.
fn approved_files() -> [Vec<u8>; 3] {
    let approved = Approved::new();
    let names: Vec<String> = approved
        .manifest
        .modules
        .iter()
        .map(|module| module.name.clone())
        .collect();
    let files = [0, 1, 2].map(|index| fs::read(approved.path(index)).unwrap());
    drop(approved);
    assert_eq!(
        names, MODULES,
        "premise: the manifest lists the three modules in this order"
    );
    assert!(
        files[2].len() > 2 * CHUNK,
        "premise: the last module's file spans three reads"
    );
    files
}

/// The bytes of the first `srcversion=` entry of `bytes`: its key, its value and its NUL.
fn entry(bytes: &[u8]) -> Option<Range<usize>> {
    let key = KEY.as_bytes();
    let start = bytes.windows(key.len()).position(|window| window == key)?;
    Some(start..start + key.len() + SRCVERSION.len() + 1)
}

/// `bytes` with one bit of byte `at` changed. `at` lies outside the entry, and the entry stays the first one.
fn changed(bytes: &[u8], at: usize) -> Vec<u8> {
    let before = entry(bytes).expect("premise: the approved file declares a srcversion");
    assert!(
        !before.contains(&at),
        "premise: byte {at} lies outside the entry {before:?}"
    );
    let mut bytes = bytes.to_vec();
    bytes[at] ^= 1;
    assert_eq!(
        entry(&bytes),
        Some(before),
        "premise: the change leaves the entry where it was"
    );
    bytes
}

/// One byte of each read of a file of `len` bytes: the first byte, a byte of every later read, and the last byte.
fn places(len: usize) -> Vec<usize> {
    let mut places = vec![0];
    places.extend(
        (1..)
            .map(|read| read * CHUNK + 7)
            .take_while(|&at| at < len - 1),
    );
    places.push(len - 1);
    places
}

fn refused(index: usize) -> Result<(), WcError> {
    Err(WcError::Module(MODULES[index].to_owned()))
}

#[test]
fn files_that_hash_to_their_approved_digests_pass() {
    let files = approved_files();
    let untouched = Approved::new().check();
    let mut wrong = Vec::new();
    for (index, bytes) in files.iter().enumerate() {
        for at in places(bytes.len()) {
            let bytes = changed(bytes, at);
            let mut approved = Approved::new();
            approved.write(index, &bytes);
            approved.manifest.modules[index].sha256 = sha256(&bytes);
            let outcome = approved.check();
            if outcome != Ok(()) {
                wrong.push(format!(
                    "{} changed at byte {at} and approved so: {outcome:?}",
                    MODULES[index]
                ));
            }
        }
    }
    assert_eq!(
        untouched,
        Ok(()),
        "the approved files under their approved digests"
    );
    assert!(
        wrong.is_empty(),
        "a file that hashes to its approved digest passes: {wrong:?}"
    );
}

#[test]
fn a_file_changed_outside_its_srcversion_entry_is_refused_module() {
    let files = approved_files();
    let mut wrong = Vec::new();
    let mut reads = Vec::new();
    for (index, bytes) in files.iter().enumerate() {
        let places = places(bytes.len());
        reads.push(places.len());
        for at in places {
            let approved = Approved::new();
            approved.write(index, &changed(bytes, at));
            let outcome = approved.check();
            if outcome != refused(index) {
                wrong.push(format!(
                    "{} changed at byte {at} of {}: {outcome:?}",
                    MODULES[index],
                    bytes.len()
                ));
            }
        }
    }
    assert_eq!(
        reads,
        [2, 2, 4],
        "premise: the long file is changed once in each of its three reads and at its end"
    );
    assert!(
        wrong.is_empty(),
        "a file whose digest differs refuses Module naming it: {wrong:?}"
    );
}

#[test]
fn another_digest_in_the_manifest_is_refused_module() {
    let mut wrong = Vec::new();
    for (index, name) in MODULES.iter().enumerate() {
        let mut digit = Approved::new();
        let approved = digit.manifest.modules[index].sha256.clone();
        let first = if approved.starts_with('0') { "1" } else { "0" };
        let other = format!("{first}{}", &approved[1..]);
        digit.manifest.modules[index].sha256 = other.clone();
        let outcome = digit.check();
        if other.len() != 64 || other == approved || outcome != refused(index) {
            wrong.push(format!(
                "{} approved as {other}, not {approved}: {outcome:?}",
                name
            ));
        }

        let mut swapped = Approved::new();
        let neighbour = swapped.manifest.modules[(index + 1) % MODULES.len()]
            .sha256
            .clone();
        swapped.manifest.modules[index].sha256 = neighbour.clone();
        let outcome = swapped.check();
        if neighbour == approved || outcome != refused(index) {
            wrong.push(format!(
                "{} approved under another file's digest: {outcome:?}",
                name
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "a digest that differs from the file's refuses Module naming it: {wrong:?}"
    );
}

#[test]
fn an_unreadable_file_is_refused_module() {
    let mut wrong = Vec::new();
    for (index, name) in MODULES.iter().enumerate() {
        let absent = Approved::new();
        absent.remove(index);
        let outcome = absent.check();
        if outcome != refused(index) {
            wrong.push(format!("{} absent: {outcome:?}", name));
        }

        let directory = Approved::new();
        directory.remove(index);
        fs::create_dir(directory.path(index)).unwrap();
        let outcome = directory.check();
        if outcome != refused(index) {
            wrong.push(format!("{} a directory: {outcome:?}", name));
        }
    }
    assert!(
        wrong.is_empty(),
        "an unreadable file refuses Module naming it: {wrong:?}"
    );
}

#[test]
fn the_refusal_names_the_first_failing_module_of_the_manifest() {
    let files = approved_files();
    let mut wrong = Vec::new();
    for (first, later) in [(0, 1), (0, 2), (1, 2)] {
        let differs_then_absent = Approved::new();
        differs_then_absent.write(first, &changed(&files[first], 0));
        differs_then_absent.remove(later);
        let outcome = differs_then_absent.check();
        if outcome != refused(first) {
            wrong.push(format!(
                "{} differs and {} is absent: {outcome:?}",
                MODULES[first], MODULES[later]
            ));
        }

        let absent_then_differs = Approved::new();
        absent_then_differs.remove(first);
        absent_then_differs.write(later, &changed(&files[later], files[later].len() - 1));
        let outcome = absent_then_differs.check();
        if outcome != refused(first) {
            wrong.push(format!(
                "{} is absent and {} differs: {outcome:?}",
                MODULES[first], MODULES[later]
            ));
        }

        let both_differ = Approved::new();
        both_differ.write(first, &changed(&files[first], 0));
        both_differ.write(later, &changed(&files[later], 0));
        let outcome = both_differ.check();
        if outcome != refused(first) {
            wrong.push(format!(
                "{} and {} both differ: {outcome:?}",
                MODULES[first], MODULES[later]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "the first failing file in manifest order is named: {wrong:?}"
    );
}

fn beside_a_watcher<T>(fifo: &Path, check: impl FnOnce() -> T) -> (T, bool) {
    use std::sync::mpsc;
    let (ended, wait) = mpsc::channel::<()>();
    let path = fifo.to_owned();
    let watcher = std::thread::spawn(move || {
        let mut late = false;
        while let Err(mpsc::RecvTimeoutError::Timeout) =
            wait.recv_timeout(std::time::Duration::from_secs(10))
        {
            late = true;
            drop(fs::OpenOptions::new().read(true).write(true).open(&path));
        }
        late
    });
    let outcome = check();
    let _ = ended.send(());
    (outcome, watcher.join().expect("premise: the watcher ends"))
}

#[test]
fn a_fifo_at_a_module_s_path_is_refused_module_with_no_wait_for_a_writer() {
    for index in [0, 2] {
        let approved = Approved::new();
        let fifo = approved.path(index);
        super::fixture::make_fifo(&fifo);
        let (outcome, late) = beside_a_watcher(&fifo, || approved.check());
        assert!(
            !late,
            "{}: the check had not ended within ten seconds",
            MODULES[index]
        );
        assert_eq!(outcome, refused(index), "{}", MODULES[index]);
    }
}

#[test]
fn a_fifo_at_the_kernel_configuration_or_at_the_manifest_is_refused_with_no_wait_for_a_writer() {
    use super::wc::{KernelFault, ManifestStep};
    let approved = Approved::new();
    let config = under(
        &approved.fixture,
        Path::new(&format!("/boot/config-{}", approved.manifest.kernel)),
    );
    assert!(
        config.is_file(),
        "premise: the fixture holds the configuration"
    );
    super::fixture::make_fifo(&config);
    let (outcome, late) = beside_a_watcher(&config, || approved.check());
    assert!(!late, "the kernel check had not ended within ten seconds");
    assert!(
        matches!(
            outcome,
            Err(WcError::Kernel(KernelFault::ConfigUnread { .. }))
        ),
        "{outcome:?}"
    );

    let fixture = Fixture::new(512);
    let manifest = fixture.root.join("wc.manifest");
    super::fixture::make_fifo(&manifest);
    let (outcome, late) = beside_a_watcher(&manifest, || WcManifest::read(&manifest));
    assert!(
        !late,
        "the manifest's read had not ended within ten seconds"
    );
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let expected = match unsafe { libc::geteuid() } {
        0 => WcError::ManifestFile {
            step: ManifestStep::Read,
            kind: std::io::ErrorKind::InvalidInput,
        },
        _ => WcError::Manifest("owner"),
    };
    assert_eq!(outcome, Err(expected));
}
