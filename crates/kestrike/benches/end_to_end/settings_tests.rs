//! The settings reader's cases: each value reaches its field and each whole number the members,
//! and a file that lacks a name, holds another or holds a value out of its form is refused.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::Path;

use kestrike::storage::{HugepageSize, NodeMask, PoolKind};

use super::settings::Settings;

/// The lines of a settings file, each number another than every other's, so that two values
/// read in each other's place show.
pub(super) const LINES: [(&str, &str); 57] = [
    ("plan", "/run/plan"),
    ("tape", "/run/tape"),
    ("samples", "/run/samples"),
    ("adapter_slots", "4"),
    ("get_wait_us", "1000001"),
    ("put_wait_us", "1000002"),
    ("put_ttl_ms", "86400000"),
    ("pause_us", "1003"),
    ("port_wait_us", "1004"),
    ("start_wait_us", "1005"),
    ("dataplane.pools.packet_receive.count", "1024"),
    ("dataplane.pools.packet_receive.bytes", "16384"),
    ("dataplane.pools.packet_header.count", "508"),
    ("dataplane.pools.packet_header.bytes", "4096"),
    ("dataplane.pools.read_response.count", "2"),
    ("dataplane.pools.read_response.bytes", "8192"),
    ("dataplane.page_bytes", "2097152"),
    ("dataplane.dma.allow_no_iommu", "1"),
    ("dataplane.nodes", "0,3"),
    ("dataplane.reserve", "64"),
    ("dataplane.descriptors", "1025"),
    ("dataplane.batch", "32"),
    ("dataplane.port", "9000"),
    ("dataplane.hugepage_dir", "/dev/hugepages"),
    ("dataplane.recovery_ms", "1006"),
    ("dataplane.teardown_ms", "5007"),
    ("dataplane.peers", "10.0.0.2:9001"),
    ("dataplane.engine_bytes", "1073741824"),
    ("principal", "7"),
    ("clients.endpoint", "8"),
    ("clients.caps.slots", "65"),
    ("clients.caps.window", "66"),
    ("clients.fetch.retry_us", "3000"),
    ("clients.fetch.attempts", "30"),
    ("clients.fetch.window", "67"),
    ("clients.fetch.boxes", "4097"),
    ("clients.upload.retry_us", "3001"),
    ("clients.upload.attempts", "31"),
    ("clients.bootstrap_retry_us", "100000"),
    ("clients.bootstrap_attempts", "5"),
    ("clients.batch", "33"),
    ("slots.shard", "9"),
    ("mappings", "/var/lib/kestrike/bind/mappings"),
    (
        "key",
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
    ),
    ("key_epoch", "10"),
    ("entries", "68"),
    ("metadata_cap", "1026"),
    ("body_cap", "4194304"),
    ("idle_sleep_us", "0"),
    ("backoff_ceiling_us", "1000008"),
    ("silence_floor_us", "100009"),
    ("owner.request_slots", "69"),
    ("owner.peer_share", "70"),
    ("owner.metadata_cap", "1027"),
    ("owner.body_cap", "4194305"),
    ("owner.read_bytes", "262144"),
    ("owner.read_buffer_bytes", "262145"),
];

/// The text of a settings file of `lines`.
pub(super) fn text(lines: &[(&str, &str)]) -> String {
    let lines = lines
        .iter()
        .map(|(name, value)| format!("{name} {value}\n"));
    lines.collect()
}

/// STATED SETTINGS: each value of the file reaches the field its name states, and the members
/// are the file's whole numbers, each under its name: every line of [`LINES`] whose value is
/// digits alone, which leaves out the five paths, the nodes, the peer and the key. A reader
/// that read two numbers in each other's place, or that kept a number out of the members,
/// fails.
#[test]
fn the_reader_gives_each_value_its_field_and_each_whole_number_its_member() {
    let settings = Settings::read(&text(&LINES)).expect("the lines are a settings file");
    let paths = [&settings.plan, &settings.tape, &settings.samples];
    let named = ["/run/plan", "/run/tape", "/run/samples"];
    assert_eq!(paths.map(|path| path.as_path()), named.map(Path::new));
    assert_eq!(settings.page_command, None);
    let tuning = settings.tuning;
    let waits = (tuning.get_wait_us, tuning.put_wait_us, tuning.pause_us);
    assert_eq!((tuning.slots, waits), (4, (1_000_001, 1_000_002, 1_003)));
    let stated = (
        tuning.put_ttl_ms,
        tuning.port_wait_us,
        settings.start_wait_us,
    );
    assert_eq!(stated, (86_400_000, 1_004, 1_005));
    let (config, plane) = (&settings.config, &settings.config.dataplane);
    let pools = plane.pools.iter();
    let pools: Vec<_> = pools
        .map(|pool| (pool.kind, pool.count, pool.buffer_len))
        .collect();
    let kinds = [
        (PoolKind::PacketReceive, 1_024, 16_384),
        (PoolKind::PacketHeader, 508, 4_096),
        (PoolKind::ReadResponse, 2, 8_192),
    ];
    assert_eq!(pools, kinds);
    assert_eq!(plane.page, HugepageSize::TwoMiB);
    assert_eq!(Some(plane.nodes), NodeMask::from_nodes(&[0, 3]));
    assert!(plane.dma.allow_no_iommu);
    let counts = (plane.reserve, plane.descriptors, plane.batch, plane.port);
    assert_eq!(counts, (64, 1_025, 32, 9_000));
    assert_eq!(plane.hugepage_dir, Path::new("/dev/hugepages"));
    let deadlines = [plane.recovery, plane.teardown].map(|deadline| deadline.as_millis());
    assert_eq!(deadlines, [1_006, 5_007]);
    assert_eq!(plane.peers, [(Ipv4Addr::new(10, 0, 0, 2), 9_001)]);
    assert_eq!(plane.engine_bytes, 1 << 30);
    assert_eq!(
        config.mappings,
        Path::new("/var/lib/kestrike/bind/mappings")
    );
    assert_eq!((config.principal, config.key_epoch), (7, 10));
    let [client] = config.clients.as_slice() else {
        panic!("the runtime takes one client");
    };
    let caps = (client.caps.slots, client.caps.window);
    assert_eq!((client.endpoint, client.principal, caps), (8, 7, (65, 66)));
    let fetch = client.fetch;
    let fetched = (fetch.retry_us, fetch.attempts, fetch.window, fetch.boxes);
    assert_eq!(fetched, (3_000, 30, 67, 4_097));
    assert_eq!(
        (client.upload.retry_us, client.upload.attempts),
        (3_001, 31)
    );
    let opening = (
        client.bootstrap_retry_us,
        client.bootstrap_attempts,
        client.batch,
    );
    assert_eq!(opening, (100_000, 5, 33));
    let slots: Vec<_> = config
        .slots
        .iter()
        .map(|slot| (slot.shard, &slot.endpoints[..]))
        .collect();
    assert_eq!(slots, [(9, &[0][..])]);
    let table = (config.entries, config.metadata_cap, config.body_cap);
    assert_eq!(table, (68, 1_026, 4_194_304));
    let policy = (
        config.idle_sleep_us,
        config.backoff_ceiling_us,
        config.silence_floor_us,
    );
    assert_eq!(policy, (0, 1_000_008, 100_009));
    // The credential prints no byte, so its place in the configuration is its only reading:
    // a file that lacks it is refused in the case below.
    let digits = |(_, value): &&(&str, &str)| value.bytes().all(|byte| byte.is_ascii_digit());
    let whole = LINES.iter().filter(digits);
    let members: BTreeMap<String, u64> = whole
        .map(|(name, value)| ((*name).to_owned(), value.parse().expect("digits")))
        .collect();
    assert_eq!(members.len(), 49);
    assert_eq!(settings.members, members);
}

/// A file that lacks one name of the reader, holds a name the reader does not know, holds a
/// name twice or holds a line with no value is refused: with no default, a run reads no
/// setting its file does not state. NO BYTE OF THE FILE IN A SENTENCE: a missing name is
/// named as the reader names it, and a line is named by its number, the credential's among
/// them where it stands in a name or on a line with no space. A reader that filled in a
/// missing name, passed one it does not know, or answered with a line's own text, fails.
#[test]
fn a_missing_an_unknown_and_a_repeated_name_are_each_refused() {
    let above = "line 58 names a setting that a line above it names";
    for (at, (name, _)) in LINES.iter().enumerate() {
        let mut lines = LINES.to_vec();
        lines.remove(at);
        let refused = Settings::read(&text(&lines)).err();
        assert_eq!(refused, Some(format!("the settings file names no {name}")));
        let twice = format!("{}{name} 1\n", text(&LINES));
        assert_eq!(Settings::read(&twice).err().as_deref(), Some(above));
    }
    let key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let unknown = format!("{}key={key} 1\n", text(&LINES));
    let refused = Settings::read(&unknown).err();
    assert_eq!(refused, Some("line 58 names no setting".to_owned()));
    let bare = format!("{}key={key}\n", text(&LINES[..56]));
    let refused = Settings::read(&bare).err();
    assert_eq!(refused, Some("line 57 holds no value".to_owned()));
}

/// STATED SETTINGS, the one name that may be absent: a file that holds `page_command` with an
/// absolute path reads, a space in the path among its bytes, and its members stay the 49 whole
/// numbers, since a path is none. NO BYTE OF THE FILE IN A SENTENCE: a relative path, here the
/// key's own digits alone and under a directory, and an empty value are refused under the
/// setting's name, and a second line of the name by its number. A reader that refused the
/// name, took a relative path, kept the second line or answered with the value fails.
#[test]
fn page_command_may_stand_once_as_an_absolute_path_and_adds_no_member() {
    let key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let with = |value: &str| format!("{}page_command {value}\n", text(&LINES));
    let read = Settings::read(&with("/opt/kestrike/page command"));
    let read = read.expect("a file with the name reads");
    let command = Path::new("/opt/kestrike/page command");
    assert_eq!(read.page_command.as_deref(), Some(command));
    assert_eq!(read.members.len(), 49);
    for value in [key, &format!("bin/{key}"), ""] {
        let refused = Settings::read(&with(value)).err();
        let formed = "page_command is out of its form";
        assert_eq!(refused.as_deref(), Some(formed), "{value:?}");
    }
    let twice = format!("{}page_command /{key}\n", with("/bin/true"));
    let above = "line 59 names a setting that a line above it names";
    assert_eq!(Settings::read(&twice).err().as_deref(), Some(above));
}

/// A value out of its form is refused under its name: a number that is not its own digits or
/// passes its field's width, a page size that is no hugepage size, a switch that is neither 0
/// nor 1, a credential, a peer and a node set out of their forms, and a `mappings` that is no
/// absolute path or whose last component is not `mappings`. NO BYTE OF THE FILE IN A
/// SENTENCE:
/// each refusal names the setting and no byte of the value, so a key that is one digit short,
/// in uppercase or behind a second space reaches no log, and neither does a key whose line is
/// joined to the line of the number ahead of it, nor a key that stands as the value of
/// `mappings`: alone, as a relative directory of a file named `mappings`, or as the last
/// component of an absolute path. A reader that answered with the text it does
/// not take fails each of those rows, and one that took such a `mappings` hands it to the
/// client's start, whose refusal prints the value.
#[test]
fn a_value_out_of_its_form_is_refused_under_its_name() {
    let key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let (whole, formed) = ("entries is no whole number", "key is out of its form");
    let unnamed = "mappings is out of its form";
    for (name, value, refusal) in [
        ("mappings", key, unnamed),
        ("mappings", &format!("{key}/mappings"), unnamed),
        ("mappings", &format!("/{key}"), unnamed),
        ("entries", "-1", whole),
        ("entries", "+1", whole),
        ("entries", "1.5", whole),
        ("entries", " 1", whole),
        (
            "principal",
            &format!("7 key {key}"),
            "principal is no whole number",
        ),
        (
            "dataplane.port",
            "65536",
            "dataplane.port is outside its width",
        ),
        (
            "dataplane.page_bytes",
            "4096",
            "dataplane.page_bytes is no hugepage size",
        ),
        (
            "dataplane.dma.allow_no_iommu",
            "2",
            "dataplane.dma.allow_no_iommu is neither 0 nor 1",
        ),
        ("key", &key[1..], formed),
        ("key", &key.to_uppercase(), formed),
        ("key", &format!(" {key}"), formed),
        (
            "dataplane.peers",
            "owner:9001",
            "dataplane.peers is out of its form",
        ),
        (
            "dataplane.peers",
            "10.0.0.2",
            "dataplane.peers is out of its form",
        ),
        (
            "dataplane.nodes",
            "0,",
            "dataplane.nodes is out of its form",
        ),
    ] {
        let lines = LINES.map(|(line, held)| (line, if line == name { value } else { held }));
        assert_eq!(
            Settings::read(&text(&lines)).err().as_deref(),
            Some(refusal),
            "{name}"
        );
    }
}
