//! The record's word that no stop is shown for its controller, its two readers, and the release's refusal by it.
//!
//! No case binds a volume, so no process walk runs: a record is laid through the record's own writer (`recorded_on_vfio`), and the case writes the word behind its last line. No bind writes the word and none shows a controller's stop.

use std::fs;
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{new_binder, observed};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{BDF, FakeKernel, Fixture, record_at};
use super::host::Kernel;
use super::identity::ControllerIdentity;
use super::mappings::{Mappings, MappingsError};
use super::{BootMarkRefusal, VFIO};

/// The record's line that says no stop is shown.
const WORD: &str = "nvme.stop=unshown\n";

/// The driver writes `binder`'s kernel saw, as `<file's last two components>=<value>`.
fn driver_writes(binder: &Binder<FakeKernel>) -> Vec<String> {
    let writes = binder.kernel.writes.borrow();
    let tail = |path: &str| {
        let parts: Vec<&str> = path.rsplit('/').take(2).collect();
        format!("{}/{}", parts[1], parts[0])
    };
    (writes.iter())
        .map(|(path, value)| format!("{}={}", tail(path), value.trim()))
        .collect()
}

fn record(fixture: &Fixture) -> PathBuf {
    mappings_path(&fixture.state_dir())
}

fn unshown(result: Result<impl std::fmt::Debug, BindError>) -> Box<super::StopUnshown> {
    match result {
        Err(BindError::StopUnshown(cause)) => cause,
        other => panic!("a stop that is not shown, and not {other:?}"),
    }
}

/// A record of the running boot with the word, over a controller that the three driver writes of a bind moved to `vfio-pci`: a controller that was taken from its kernel driver under a record that says no stop of it is shown.
fn died_behind_the_unbind(fixture: &Fixture) -> Vec<u8> {
    let mut bytes = recorded_on_vfio(fixture, ControllerIdentity::EBS).expect("premise: a record");
    bytes.extend_from_slice(WORD.as_bytes());
    record_at(record(fixture), &bytes).expect("premise: the record with the word");
    bytes
}

/// The record with the word and the controller off its kernel driver, on `vfio-pci` or on no driver, as a bind that ended behind its unbind would stand under such a record. The release refuses by the word, writes no driver file, keeps the record's bytes and lays the mark of the boot; every start's read refuses the record; and no later release heals it. A release that finished such a record would give the controller to `nvme`, whose probe starts it anew.
#[test]
fn a_release_of_a_record_whose_bind_ended_behind_the_unbind_refuses_and_no_later_act_heals_it() {
    for unbound in [false, true] {
        let fixture = Fixture::new(4096);
        let bytes = died_behind_the_unbind(&fixture);
        let binder = new_binder(&fixture);
        if unbound {
            let unbind = fixture.host.unbind_file(VFIO);
            binder
                .kernel
                .write(&unbind, BDF)
                .expect("premise: off vfio-pci");
            binder.kernel.writes.borrow_mut().clear();
        }
        let standing = observed(&fixture, BDF);
        let cause = unshown(binder.release(&[]));
        assert_eq!(cause.bdf, BDF);
        assert!(
            cause
                .refusal
                .starts_with("the record says that no stop of this function is shown")
        );
        assert!(cause.unmarked.is_none(), "{:?}", cause.unmarked);
        assert_eq!(driver_writes(&binder), [] as [String; 0]);
        assert_eq!(observed(&fixture, BDF), standing);
        assert_eq!(fs::read(record(&fixture)).unwrap(), bytes);
        let read = Mappings::read(&record(&fixture));
        assert!(
            matches!(read, Err(MappingsError::Format("nvme.stop"))),
            "{read:?}"
        );
        let next = new_binder(&fixture).release(&[]);
        assert!(
            matches!(next, Err(BindError::Marked(BootMarkRefusal::Current))),
            "{next:?}"
        );
    }
}

/// The record with the word and the controller on its kernel driver, as a bind that ended ahead of its unbind would stand under such a record. Nothing was taken, so the release finishes it as a release of any record does.
#[test]
fn a_release_of_a_record_with_the_word_finishes_where_the_controller_stands_on_its_kernel_driver() {
    let fixture = Fixture::new(4096);
    let mut bytes = recorded_on_vfio(&fixture, ControllerIdentity::EBS).expect("premise: a record");
    new_binder(&fixture)
        .release(&[])
        .expect("premise: the controller back on nvme");
    bytes.extend_from_slice(WORD.as_bytes());
    record_at(record(&fixture), &bytes).expect("premise: the record with the word");
    let binder = new_binder(&fixture);
    assert_eq!(
        binder.release(&[]).map_err(|error| error.to_string()),
        Ok(())
    );
    assert_eq!(observed(&fixture, BDF).0.as_deref(), Some("nvme"));
    assert!(!record(&fixture).exists());
    assert!(
        !fixture
            .state_dir()
            .join(crate::bind::BOOT_MARK_NAME)
            .exists()
    );
}
/// The word in a record: every read through the record's parser refuses it, at any place in the text; the binder's own read admits it as the record's last line alone; and the digest that read returns is of every byte, the word among them.
#[test]
fn every_read_refuses_the_word_and_the_binder_s_own_read_admits_it_as_the_last_line_alone() {
    let fixture = Fixture::new(4096);
    let whole = recorded_on_vfio(&fixture, ControllerIdentity::EBS).expect("premise: a record");
    let whole = String::from_utf8(whole).unwrap();
    let strict = |text: &str| Mappings::decoded(text.as_bytes().to_vec()).map(|(record, _)| record);
    let held = super::HeldDirectory::open(&fixture.state_dir()).unwrap();
    let name = std::ffi::OsStr::new(super::mappings::MAPPINGS_NAME);
    let own = |text: &str| {
        record_at(record(&fixture), text).unwrap();
        let pin = held.pinned(name).unwrap();
        Mappings::read_recorded_pinned(name, &pin, |_| true)
    };
    let record_of = strict(&whole).expect("premise: the whole record reads");
    let worded = format!("{whole}{WORD}");
    assert!(matches!(
        strict(&worded),
        Err(MappingsError::Format("nvme.stop"))
    ));
    let (admitted, digest, says) = own(&worded).expect("the binder's read admits the word");
    assert_eq!((admitted, says), (record_of, true));

    let (_, whole_digest, says) = own(&whole).expect("the binder's read of a whole record");
    assert!(!says);
    assert_ne!(digest, whole_digest, "the digest is of every byte read");
    // The word ahead of the record's last line, and twice, is refused by both reads.
    let (head, tail) = whole.split_once('\n').unwrap();
    let inside = format!("{head}\n{WORD}{tail}");
    assert!(matches!(
        strict(&inside),
        Err(MappingsError::Format("nvme.stop"))
    ));
    assert!(matches!(
        own(&inside),
        Err(MappingsError::Format("nvme.stop"))
    ));
    let twice = format!("{whole}{WORD}{WORD}");
    assert!(matches!(
        own(&twice),
        Err(MappingsError::Format("nvme.stop"))
    ));
    // Another value of the key is no word: it is an unknown key to every read.
    let other = format!("{whole}nvme.stop=shown\n");
    assert!(matches!(strict(&other), Err(MappingsError::Format("key"))));
    assert!(matches!(own(&other), Err(MappingsError::Format("key"))));
}

/// The keys of formats 4 and 5 as the builds ahead of the word wrote and read them. A record's parser of such a build refuses each line whose key stands in none of its lists, so it refuses a record with the word, which is what keeps a host with an older program safe with no new format number: the word's key is in none of these lists, and the lists of this build are these.
#[test]
fn the_word_s_key_stands_in_no_key_list_so_an_earlier_build_refuses_a_record_that_holds_it() {
    const EARLIER: [&str; 35] = [
        "format",
        "instance",
        "boot",
        "wc.kernel",
        "wc.config_sha256",
        "wc.patch",
        "wc.modules",
        "nvme.volume",
        "nvme.bdf",
        "nvme.nsid",
        "nvme.sector_size",
        "nvme.capacity",
        "nvme.original_driver",
        "nvme.original_override",
        "nvme.kind",
        "nvme.serial",
        "nvme.pci",
        "nvme.mark",
        "eni.id",
        "eni.mac",
        "eni.ipv4",
        "eni.subnet",
        "eni.cidr",
        "eni.device_number",
        "eni.network_card",
        "eni.netdev",
        "eni.bdf",
        "eni.original_driver",
        "eni.original_override",
        "eni.mtu",
        "eni.up",
        "eni.addresses",
        "eni.routes",
        "eni.next_hops",
        "eni.mark",
    ];
    let key = WORD.split_once('=').unwrap().0;
    assert!(!EARLIER.contains(&key));
    assert_eq!(super::mappings::keys(), EARLIER);
}

/// The two reads that admit the word are the binder's read of its own record and its consult of another owner's record, and no third caller reaches the admitting read: the sources of the crate name it at those two places and at its definition.
#[test]
fn no_third_reader_admits_the_word() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut callers = Vec::new();
    let mut pending = vec![sources.clone()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let source = path.extension().is_some_and(|kind| kind == "rs");
            if !source || path.ends_with("stop_shown_tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let file = path
                .strip_prefix(&sources)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            for (name, call) in [
                ("read", "read_recorded_pinned("),
                ("own", "mappings_digested_of("),
            ] {
                let calls = text.lines().filter(|line| {
                    let line = line.trim_start();
                    line.contains(call) && !line.starts_with("//") && !line.contains("fn ")
                });
                callers.extend(calls.map(|_| (name, file.clone())));
            }
        }
    }
    callers.sort();
    assert_eq!(
        callers,
        [
            ("own", "bind/binder.rs".to_owned()),
            ("read", "bind/binder.rs".to_owned()),
            ("read", "bind/lock.rs".to_owned()),
        ]
    );
}
