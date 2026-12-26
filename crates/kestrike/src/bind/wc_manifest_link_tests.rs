//! `WcManifest::read` refuses a path whose final component is a symbolic link.
//!
//! Each test writes the well-formed manifest of a fixture host to a regular file, gives the file a
//! mode, and names it three ways: by its own path, by a symbolic link with an absolute target and by a
//! symbolic link with a relative target. Both links resolve to the file, so an open that followed them
//! would reach its owner and mode. The file named by its own path answers by what it is. At mode 0o644
//! its owner decides: a file of the test's user is refused as `owner`, and a file of root, who owns it
//! when root runs the test, is read. At mode 0o666 the file is refused as `mode` under either owner,
//! since the mode is checked first. Opening either symbolic link returns `ManifestFile`. The read of the file's own path is the
//! sibling: the same file and the same steps without the link.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use super::fixture::Fixture;
use super::wc::{ManifestStep, WcError, WcManifest};

/// What `WcManifest::read` answered for one manifest file under each of its names, with the premises
/// the answers rest on, read while the fixture's tree existed.
#[derive(Debug)]
struct Answers {
    /// Premises that failed to form, one line each; empty when the test's setup stands.
    premises: Vec<String>,
    /// The answer the owner check gives the file: `owner` for an owner other than root, and the parsed
    /// manifest for root, who owns the file when root runs the test.
    by_owner: Result<WcManifest, WcError>,
    /// The answer for the file's own path.
    file: Result<WcManifest, WcError>,
    /// The answer for a symbolic link whose target is the file's absolute path.
    absolute_link: Result<WcManifest, WcError>,
    /// The answer for a symbolic link in the file's directory whose target is the file's name.
    relative_link: Result<WcManifest, WcError>,
}

/// Writes the fixture host's manifest to a file of `mode`, links it both ways and reads all three
/// names. The fixture's tree is removed before the answers return.
fn answers_at(mode: u32) -> Answers {
    let fixture = Fixture::new(4096);
    let manifest = Fixture::manifest_of(&fixture.host);
    let modules: String = manifest
        .modules
        .iter()
        .map(|module| format!("module={}\n", module.format()))
        .collect();
    let text = format!(
        "kernel={}\nconfig_sha256={}\npatch={}\n{modules}",
        manifest.kernel, manifest.config_sha256, manifest.patch
    );
    let mut premises = Vec::new();
    if WcManifest::parse(&text).as_ref() != Ok(&manifest) {
        premises.push(format!(
            "the manifest text does not parse to the manifest: {text:?}"
        ));
    }

    fixture.file("etc/wc/manifest", &text);
    let file = fixture.root.join("etc/wc/manifest");
    fs::set_permissions(&file, fs::Permissions::from_mode(mode)).expect("the test owns the file");
    let absolute_link = fixture.root.join("etc/wc/absolute-link");
    symlink(&file, &absolute_link).expect("a link in the fixture's tree");
    let relative_link = fixture.root.join("etc/wc/relative-link");
    symlink("manifest", &relative_link).expect("a link in the fixture's tree");

    let meta = fs::metadata(&file).expect("the file exists");
    if !meta.file_type().is_file() || meta.mode() & 0o7777 != mode {
        premises.push(format!(
            "the manifest is not a regular file of mode {mode:#o}: mode {:#o}",
            meta.mode()
        ));
    }
    let by_owner = if meta.uid() == 0 {
        Ok(manifest)
    } else {
        Err(WcError::Manifest("owner"))
    };
    for link in [&absolute_link, &relative_link] {
        let is_link = fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink());
        let resolves = fs::read_to_string(link).is_ok_and(|read| read == text);
        if !is_link || !resolves {
            premises.push(format!(
                "{} is not a symbolic link that resolves to the manifest: link {is_link}, resolves {resolves}",
                link.display()
            ));
        }
    }

    Answers {
        premises,
        by_owner,
        file: WcManifest::read(&file),
        absolute_link: WcManifest::read(&absolute_link),
        relative_link: WcManifest::read(&relative_link),
    }
}

/// The refusal of a path whose final component is a symbolic link.
fn refused_as_a_link() -> Result<WcManifest, WcError> {
    Err(WcError::ManifestFile {
        step: ManifestStep::Open,
        kind: std::io::Error::from_raw_os_error(libc::ELOOP).kind(),
        os_error: Some(libc::ELOOP),
    })
}

/// A manifest of mode 0o644 answers by its own path for its owner: refused as `owner` when the test's
/// user owns it, and read when root does. For either owner, opening an absolute or relative symbolic
/// link to it returns `ManifestFile` before the owner check.
#[test]
fn a_link_to_a_manifest_refused_for_its_owner_is_refused_as_a_link() {
    let answers = answers_at(0o644);
    assert!(answers.premises.is_empty(), "premises: {answers:#?}");
    assert_eq!(
        answers.file, answers.by_owner,
        "the manifest named by its own path answers by its owner"
    );
    assert_eq!(
        answers.absolute_link,
        refused_as_a_link(),
        "a link with an absolute target is not read"
    );
    assert_eq!(
        answers.relative_link,
        refused_as_a_link(),
        "a link with a relative target is not read"
    );
}

/// The mode check rejects a manifest opened directly with mode 0o666. Opening an absolute or relative
/// symbolic link to it returns `ManifestFile` before the mode check.
#[test]
fn a_link_to_a_manifest_refused_for_its_mode_is_refused_as_a_link() {
    let answers = answers_at(0o666);
    assert!(answers.premises.is_empty(), "premises: {answers:#?}");
    assert_eq!(
        answers.file,
        Err(WcError::Manifest("mode")),
        "the manifest named by its own path answers by its mode"
    );
    assert_eq!(
        answers.absolute_link,
        refused_as_a_link(),
        "a link with an absolute target is not read"
    );
    assert_eq!(
        answers.relative_link,
        refused_as_a_link(),
        "a link with a relative target is not read"
    );
}

thread_local! {
    static REGULAR_FILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn regular(held: std::os::fd::BorrowedFd<'_>) -> std::io::Result<bool> {
    let file = fs::File::from(held.try_clone_to_owned()?);
    let regular = file.metadata()?.is_file();
    if regular {
        REGULAR_FILES.set(REGULAR_FILES.get() + 1);
    }
    Ok(regular)
}

fn served(held: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    match regular(held)? {
        true => Ok(libc::FUSE_SUPER_MAGIC),
        false => super::local_fs::type_of(held),
    }
}

fn unread(held: std::os::fd::BorrowedFd<'_>) -> std::io::Result<super::local_fs::Magic> {
    match regular(held)? {
        true => Err(std::io::Error::from_raw_os_error(libc::EIO)),
        false => super::local_fs::type_of(held),
    }
}

/// Dropping `StandInType` clears the calling thread's stand-in type reader.
#[must_use]
struct StandInType(std::marker::PhantomData<*const ()>);

impl StandInType {
    fn set(reader: super::binder::TypeReader) -> Self {
        assert!(
            super::binder::STAND_IN_TYPE.get().is_none(),
            "a thread holds one stand-in type reader at a time"
        );
        super::binder::STAND_IN_TYPE.set(Some(reader));
        Self(std::marker::PhantomData)
    }
}

impl Drop for StandInType {
    fn drop(&mut self) {
        let _cleared = super::binder::STAND_IN_TYPE.try_with(|reader| reader.set(None));
    }
}

#[test]
fn a_manifest_whose_descriptor_reads_a_served_type_or_no_type_is_refused_ahead_of_its_owner_and_mode()
 {
    let unread_kind = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let unread_step = WcError::ManifestFile {
        step: ManifestStep::Fstatfs,
        kind: unread_kind,
        os_error: Some(libc::EIO),
    };
    let readers: [(&str, super::binder::TypeReader, WcError); 2] = [
        ("a served type", served, WcError::Manifest("file system")),
        ("a failed type read", unread, unread_step),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, reader, refusal) in readers {
        for mode in [0o644, 0o666] {
            let control = answers_at(mode);
            let by_mode = match mode {
                0o644 => control.by_owner.clone(),
                _ => Err(WcError::Manifest("mode")),
            };
            REGULAR_FILES.set(0);
            let stand_in = StandInType::set(reader);
            let answers = answers_at(mode);
            drop(stand_in);
            seen.push((
                (row, mode),
                (
                    control.premises.is_empty() && answers.premises.is_empty(),
                    control.file == by_mode,
                    REGULAR_FILES.get(),
                ),
                [answers.file, answers.absolute_link, answers.relative_link],
            ));
            wanted.push((
                (row, mode),
                (true, true, 1),
                [
                    Err(refusal.clone()),
                    refused_as_a_link(),
                    refused_as_a_link(),
                ],
            ));
        }
    }
    assert_eq!(
        seen, wanted,
        "((the stand-in's answer for a regular file, the manifest's mode), premise (the set-up stands, the \
         manifest with no stand-in answers by its owner or mode, the regular files whose type was read), \
         the answers under the stand-in for [the manifest's own path, an absolute link, a relative link])"
    );
}

/// A blocking open of a FIFO waits for a writer, so the read must refuse a FIFO from its type before any data
/// open.
#[test]
fn a_manifest_path_that_names_a_fifo_a_directory_or_a_device_is_refused_as_file_without_a_wait() {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new(4096);
    fixture.file("etc/wc/manifest", "");
    let fifo = fixture.root.join("etc/wc/fifo");
    super::fixture::make_fifo(&fifo);
    let directory = fixture.root.join("etc/wc/directory");
    fs::create_dir(&directory).expect("a directory in the fixture's tree");
    let (sent, received) = std::sync::mpsc::channel();
    let reader = fifo.clone();
    let reading = std::thread::spawn(move || {
        let _ = sent.send(WcManifest::read(&reader));
    });
    let from_fifo = received.recv_timeout(Duration::from_secs(10)).ok();
    let released = Instant::now();
    while !reading.is_finished() && released.elapsed() < Duration::from_secs(10) {
        drop(
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&fifo),
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let returned = reading.is_finished() && reading.join().is_ok();
    let from_directory = WcManifest::read(&directory);
    let device = fs::metadata("/dev/null").map(|found| found.file_type().is_char_device());
    let from_device = WcManifest::read(std::path::Path::new("/dev/null"));
    drop(fixture);
    assert!(
        matches!(device, Ok(true)),
        "the premise: `/dev/null` is a character device: {device:?}"
    );
    let no_regular_file = || {
        Err(WcError::ManifestFile {
            step: ManifestStep::Open,
            kind: std::io::ErrorKind::InvalidData,
            os_error: None,
        })
    };
    assert_eq!(
        (from_fifo, from_directory, from_device, returned),
        (
            Some(no_regular_file()),
            no_regular_file(),
            no_regular_file(),
            true
        ),
        "(the answer for a FIFO with no writer within ten seconds, for a directory, for `/dev/null`, the \
         reader's thread returned within ten seconds of a writer's first open of the FIFO)"
    );
}

#[test]
fn a_manifest_replaced_behind_its_pin_is_judged_and_read_as_the_pinned_file() {
    use super::held_directory::PINNED;
    let fixture = Fixture::new(4096);
    fixture.file(
        "etc/wc/manifest",
        "kernel=pinned\nconfig_sha256=c\npatch=p\n",
    );
    fixture.file("etc/wc/other", "kernel=other\nconfig_sha256=c\npatch=p\n");
    let (file, other) = (
        fixture.root.join("etc/wc/manifest"),
        fixture.root.join("etc/wc/other"),
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).expect("the test owns the file");
    fs::set_permissions(&other, fs::Permissions::from_mode(0o666)).expect("the test owns the file");
    let owner = fs::metadata(&file).expect("the file exists").uid();
    let (from, to) = (other.clone(), file.clone());
    PINNED.set(Some(Box::new(move || {
        fs::rename(&from, &to).expect("a rename in the fixture's tree");
    })));
    let read = WcManifest::read(&file).map(|manifest| manifest.kernel);
    let renamed = PINNED.take().is_none();
    let named = WcManifest::read(&file).map(|manifest| manifest.kernel);
    drop(fixture);
    let pinned = match owner {
        0 => Ok("pinned".to_owned()),
        _ => Err(WcError::Manifest("owner")),
    };
    assert_eq!(
        (read, renamed, named),
        (pinned, true, Err(WcError::Manifest("mode"))),
        "(the read under which a manifest of mode 0o666 was renamed onto the path behind the pin, the rename ran, \
         a read of the path behind it): a read that judged the path's file a second time would answer `mode`, \
         and under root one that read it a second time would answer the other kernel"
    );
}
