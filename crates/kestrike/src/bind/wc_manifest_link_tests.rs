//! `WcManifest::read` refuses a path whose final component is a symbolic link.
//!
//! The manifest at `path` is read and parsed through one descriptor opened with `O_NOFOLLOW`, so the bytes
//! parsed are the bytes of the file whose owner and mode were checked. A path whose final component is a
//! symbolic link makes `WcManifest::read` return `WcError::ManifestFile` at open time regardless of the
//! link's target.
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
