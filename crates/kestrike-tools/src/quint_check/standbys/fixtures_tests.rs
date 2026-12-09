//! The recorded writer and family inputs agree on the source of their shared tables.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::LazyLock;

use crate::quint_check::recorded_tests::blobs;
use crate::red_green::tree::blob_id;

const RECORD: &str = include_str!("writer_recorded.json");

static BLOBS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| blobs(RECORD).unwrap());

fn recorded_blob(name: &str) -> String {
    BLOBS
        .iter()
        .find_map(|(path, blob)| (path == name).then(|| blob.clone()))
        .unwrap_or_else(|| panic!("the writer recording names {name}"))
}

pub(in crate::quint_check) fn recorded_family_blob() -> String {
    recorded_blob("quint/standbys_check.py")
}

pub(super) fn recorded_runner_blob() -> String {
    recorded_blob("quint/check.py")
}

#[test]
fn the_writer_recording_names_the_frozen_blobs_and_checks_present_sources() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, expected) in &*BLOBS {
        match std::fs::read(top.join(name)) {
            Ok(bytes) => assert_eq!(blob_id::<sha1::Sha1>(&bytes), *expected, "{name}"),
            Err(error) if name.ends_with(".py") && error.kind() == ErrorKind::NotFound => {}
            Err(error) => panic!("{name}: {error}"),
        }
    }
    assert_eq!(
        recorded_family_blob(),
        "d2058c622258a25b280daa90a234e10b947a906a"
    );
    assert_eq!(
        recorded_blob("quint/standbys_fixtures.py"),
        "afe2dd30bec6d7e35e05b71e070a6e8145b364c5"
    );
    assert_eq!(
        recorded_runner_blob(),
        "8747df080ea10438b2836b802fe1524cc37038d0"
    );
}
