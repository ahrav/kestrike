//! The decoder CLI prints each record kind's format line and fields under its key, exits 1 on a refused value and
//! exits 2 on a usage fault.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[path = "../src/scratch.rs"]
#[allow(
    dead_code,
    reason = "this target makes its one scratch directory under the private base `scratch()` prepares"
)]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
#[allow(
    dead_code,
    reason = "`scratch` reads the file system type only in the base walks, which this target leaves unused"
)]
mod local_fs;

use kestrike::failover::attachments::InstanceId;
use kestrike::failover::evidence::Pair;
use kestrike::failover::identity::{Exhid, Incarnation, Key};
use kestrike::failover::loss::{Phase, Receipt, Request};
use kestrike::failover::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, EventKind, Execution, Host, LABEL_ID,
    Label, LabelState, Layout, Lineage, NamedCheckpoint, Namespace, Reach, Record, RecordedPair,
    SHARD_MAX, ShardRecord, Suffix, TenureBinding, VolumeId, VolumeRecord, VolumeState,
};
use kestrike::failover::standbys::{Census, Zone};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::ITEM_LIMIT;

const USAGE: &str = "usage: kestrike-record <key> < value, where <key> is shard#<shard>";
const NAMESPACE: &str = "07070707070707070707070707070707";

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-record"));
    command
        .env_clear()
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn decode(args: &[&str], input: &[u8]) -> Output {
    let mut child = command(args).stdin(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn shard() -> Shard {
    Shard::new(7).unwrap()
}

fn volume(name: &str) -> VolumeId {
    VolumeId::new(name).unwrap()
}

fn host(number: u64) -> Host {
    Host::new(number).unwrap()
}

fn instance() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

fn layout() -> Layout {
    Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    }
}

fn shard_record() -> ShardRecord {
    ShardRecord {
        shard: shard(),
        generation: ShardGeneration::new(3).unwrap(),
        active: volume("vol-0a"),
        owner: host(11),
        attempts: 4,
        spare: Some((volume("vol-0b"), host(12))),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(2).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: Namespace::new([7; 16]).unwrap(),
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

fn standby_record() -> ShardRecord {
    let session = |epoch: u64| (3 << 32) | epoch;
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: session(6),
            capture: 2,
            units: 5,
        }),
        cut: 100,
        ancestry: Ancestry::new(&[Suffix {
            session: session(8),
            start: 100,
            certified: 150,
            end: 200,
        }])
        .unwrap(),
        standby: Some(host(13)),
        ..shard_record()
    }
}

const FORMAT_ID: [u8; 16] = [
    0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xf0, 0x01,
];

fn single_reach_value() -> Vec<u8> {
    let record = ShardRecord {
        spare: None,
        reach: Reach::Instance,
        binding: Some(TenureBinding {
            instance: instance(),
            execution: Execution::new([1, 2, 3, 4, 5, 6, 7, 8]),
        }),
        ..shard_record()
    };
    let mut value = record.encode();
    let label = SHARD_MAX + 1;
    value[label] = 1;
    value[label + 1..label + 1 + LABEL_ID].copy_from_slice(&FORMAT_ID);
    let decoded = ShardRecord::decode(&value).unwrap();
    let id = decoded
        .label
        .map(|label: Label| (label.state, label.id.bytes()));
    assert_eq!(id, Some((LabelState::Pending, FORMAT_ID)));
    assert_eq!(decoded.binding, record.binding);
    value
}

fn volume_record() -> VolumeRecord {
    let event = |seq, kind, number, instance| AttachmentEvent {
        seq,
        kind,
        host: host(number),
        era: 2,
        instance,
    };
    VolumeRecord {
        volume: volume("vol-0a"),
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 3,
        forced: false,
        fence: 0,
        pairs: vec![
            RecordedPair {
                host: host(11),
                pair: Pair {
                    exhid: Exhid::new([0xab; 16]).unwrap(),
                    key: Key::attachment(Incarnation::new(2).unwrap()),
                },
                attach: 1,
            },
            RecordedPair {
                host: host(12),
                pair: Pair {
                    exhid: Exhid::new([0xcd; 16]).unwrap(),
                    key: Key::attachment(Incarnation::new(3).unwrap()),
                },
                attach: 2,
            },
        ],
        events: vec![
            event(1, EventKind::Attach, 11, Some(instance())),
            event(2, EventKind::Ended, 12, InstanceId::new("i-0a1b2c3d")),
        ],
        shard: Some(shard()),
    }
}

fn receipt() -> Receipt {
    Receipt {
        request: Request {
            namespace: Namespace::new([7; 16]).unwrap(),
            shard: shard(),
            generation: ShardGeneration::new(4).unwrap(),
        },
        layout: layout(),
        attempt: 2,
        phase: Phase::Created(volume("vol-0c")),
        held: true,
        released: false,
    }
}

fn page() -> CoveragePage {
    CoveragePage {
        fence: 9,
        saturated: false,
        entries: (0..40).collect(),
    }
}

fn census_value() -> Vec<u8> {
    let (version, zone, count) = (1u16, 3u16, 2u16);
    let mut value = b"STBY".to_vec();
    for half in [version, zone, count] {
        value.extend(half.to_be_bytes());
    }
    for (shard, generation, owner, attempts, host) in
        [(7u32, 3u32, 11u64, 4u32, 12u64), (9, 5, 21, 2, 22)]
    {
        value.extend(shard.to_be_bytes());
        value.extend(generation.to_be_bytes());
        value.extend(owner.to_be_bytes());
        value.extend(attempts.to_be_bytes());
        value.extend(host.to_be_bytes());
    }
    let census = Census::decode(&value).unwrap();
    assert_eq!(census.zone(), Zone(3));
    assert_eq!(census.len(), 2);
    value
}

fn shard_lines(format: u16, middle: &str, tail: &str) -> String {
    format!(
        "key: shard#7\nformat: {format}\nshard: 7\ngeneration: 3\nactive: vol-0a\nowner: 11\nattempts: 4\n\
         {middle}pages: 2\npage_cap: 4096\nnamespace: {NAMESPACE}\n{tail}"
    )
}

fn assert_prints(key: &str, value: &[u8], printed: &str) {
    let output = decode(&[key], value);
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{key}: {stderr}");
    assert_eq!(text(&output.stdout), printed, "{key}");
    assert!(stderr.is_empty(), "{key}: {stderr}");
}

fn assert_refused(key: &str, output: &Output, expected: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{key}: {stderr}");
    assert_eq!(stderr, expected, "{key}");
    assert!(output.stdout.is_empty(), "{key}: {}", text(&output.stdout));
}

#[test]
fn each_record_kind_prints_under_its_key_with_its_format_line() {
    let spare = "spare: vol-0b host 12\ncheckpoint: none\ncut: 0\n";
    let shared = "ancestry: 0\nstandby: none\nreach: shared\nlabel: none\nbinding: none\n";
    let shard = shard_lines(2, spare, shared);
    assert_prints("shard#7", &shard_record().encode(), &shard);
    let (exhid, other) = ("ab".repeat(16), "cd".repeat(16));
    let volume_lines = format!(
        "key: volume#vol-0a\nformat: 4\nvolume: vol-0a\nstate: active\nsource: provisioned\nlineage: none\n\
         modification: none\nlayout: units 64 slots 3 slot_units 3 entries 64\nnext: 3\nforced: false\n\
         fence: 0\nshard: 7\npairs: 2\npair: host 11 exhid {exhid} key epoch 1 incarnation 2 attach 1\n\
         pair: host 12 exhid {other} key epoch 1 incarnation 3 attach 2\n\
         events: 2\nevent: seq 1 attach host 11 era 2 instance i-0123456789abcdef0\n\
         event: seq 2 ended host 12 era 2 instance i-0a1b2c3d\n"
    );
    assert_prints("volume#vol-0a", &volume_record().encode(), &volume_lines);
    let page_lines = "key: page#7#1\nformat: 1\nfence: 9\nsaturated: false\nentries: 40 bytes\n\
         bytes: 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n\
         bytes: 2021222324252627\n";
    assert_prints("page#7#1", &page().encode(), page_lines);
    let census_lines = "key: standbys#3\nformat: 1\nzone: 3\nslots: 2\n\
         slot: shard 7 generation 3 owner 11 attempts 4 host 12\n\
         slot: shard 9 generation 5 owner 21 attempts 2 host 22\n";
    assert_prints("standbys#3", &census_value(), census_lines);
    let receipt_lines = format!(
        "key: replacement#7\nformat: 1\nshard: 7\ngeneration: 4\nnamespace: {NAMESPACE}\n\
         layout: units 64 slots 3 slot_units 3 entries 64\nattempt: 2\nphase: created vol-0c\n\
         held: true\nreleased: false\ntoken: {}\n",
        receipt().token()
    );
    assert_prints("replacement#7", &receipt().encode(), &receipt_lines);
}

#[test]
fn a_page_value_prints_under_the_key_of_another_page() {
    let printed = decode(&["page#7#1"], &page().encode()).stdout;
    let elsewhere = decode(&["page#8#0"], &page().encode());
    assert_eq!(elsewhere.status.code(), Some(0));
    let expected = text(&printed).replacen("key: page#7#1", "key: page#8#0", 1);
    assert_eq!(text(&elsewhere.stdout), expected);
}

#[test]
fn shard_formats_2_3_and_4_print_their_format_label_and_binding() {
    let spare = "spare: vol-0b host 12\ncheckpoint: none\ncut: 0\n";
    let shared = "ancestry: 0\nstandby: none\nreach: shared\nlabel: none\nbinding: none\n";
    assert_prints(
        "shard#7",
        &shard_record().encode(),
        &shard_lines(2, spare, shared),
    );
    let three = shard_lines(
        3,
        "spare: vol-0b host 12\ncheckpoint: slot 1 session 12884901894 capture 2 units 5\ncut: 100\n",
        "ancestry: 1\nsuffix: session 12884901896 start 100 certified 150 end 200\nstandby: 13\n\
         reach: shared\nlabel: none\nbinding: none\n",
    );
    assert_prints("shard#7", &standby_record().encode(), &three);
    let four = shard_lines(
        4,
        "spare: none\ncheckpoint: none\ncut: 0\n",
        "ancestry: 0\nstandby: none\nreach: instance\n\
         label: pending format 112233445566778899aabbccddeef001\n\
         binding: i-0123456789abcdef0 execution 0102030405060708\n",
    );
    assert_prints("shard#7", &single_reach_value(), &four);
}

#[test]
fn a_value_of_another_key_exits_1_naming_both_keys() {
    let cases = [
        (
            "shard#8",
            shard_record().encode(),
            "shard#7, not of shard#8",
        ),
        (
            "volume#vol-0b",
            volume_record().encode(),
            "volume#vol-0a, not of volume#vol-0b",
        ),
        (
            "standbys#4",
            census_value(),
            "standbys#3, not of standbys#4",
        ),
        (
            "replacement#8",
            receipt().encode(),
            "replacement#7, not of replacement#8",
        ),
    ];
    for (key, value, names) in cases {
        let expected = format!("kestrike-record: the value is the record of {names}\n");
        assert_refused(key, &decode(&[key], &value), &expected);
    }
}

#[test]
fn a_value_its_decoder_refuses_exits_1_with_the_refusal() {
    let record = shard_record().encode();
    let mut census = census_value();
    census[5] = 2;
    let mut page = page().encode();
    page[3] = b'X';
    let volume = volume_record().encode();
    let mut zero_shard = record.clone();
    zero_shard[6..10].fill(0);
    let cases = [
        ("shard#7", record[..record.len() - 1].to_vec(), "Length"),
        ("shard#7", record[..5].to_vec(), "Length"),
        ("shard#7", vec![0; ITEM_LIMIT], "Length"),
        ("replacement#7", record.clone(), "Length"),
        ("standbys#3", census, "Version"),
        ("page#7#1", page, "Magic"),
        (
            "volume#vol-0a",
            volume[..volume.len() - 1].to_vec(),
            "Length",
        ),
        ("shard#7", zero_shard, "Field"),
    ];
    for (key, value, refusal) in cases {
        let expected = format!(
            "kestrike-record: the {} bytes do not decode as the record of {key}: {refusal}\n",
            value.len()
        );
        assert_refused(key, &decode(&[key], &value), &expected);
    }
}

fn assert_usage(case: &str, output: &Output) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{case}: {stderr}");
    assert!(stderr.starts_with("kestrike-record: "), "{case}: {stderr}");
    assert!(stderr.contains(USAGE), "{case}: {stderr}");
    assert!(output.stdout.is_empty(), "{case}: {}", text(&output.stdout));
}

#[test]
fn each_usage_fault_exits_2_with_the_usage() {
    let record = shard_record().encode();
    let long = vec![0; ITEM_LIMIT + 1];
    let cases: [(&[&str], &[u8]); 11] = [
        (&[], &record),
        (&["shard#7", "shard#7"], &record),
        (&["--help", "shard#7"], &record),
        (&["bogus#7"], &record),
        (&["shard#07"], &record),
        (&["shard#0"], &record),
        (&["shard#"], &record),
        (&["page#7"], &record),
        (&["volume#vol-0A"], &record),
        (&["shard#7"], &[]),
        (&["shard#7"], &long),
    ];
    for (args, input) in cases {
        assert_usage(&format!("{args:?}"), &decode(args, input));
    }
    use std::os::unix::ffi::OsStrExt;
    let key = std::ffi::OsStr::from_bytes(b"shard#\xff");
    let output = command(&[]).arg(key).stdin(Stdio::null()).output().unwrap();
    assert_usage("a key that is not UTF-8", &output);
    let directory = File::open(env!("CARGO_MANIFEST_DIR")).unwrap();
    let output = command(&["shard#7"]).stdin(directory).output().unwrap();
    assert_usage("standard input that cannot be read", &output);
    assert!(text(&output.stderr).contains("reading standard input: "));
}

#[test]
fn a_failed_write_of_the_fields_exits_2_with_the_usage() {
    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let mut child = command(&["shard#7"])
        .stdin(Stdio::piped())
        .stdout(full)
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&shard_record().encode())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_usage("standard output on a full device", &output);
    assert!(text(&output.stderr).contains("writing standard output: "));
}

#[test]
fn help_prints_the_help_text_and_exits_0() {
    for flag in ["--help", "-h"] {
        let output = decode(&[flag], &[]);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}: {}", text(&output.stderr));
        assert_eq!(text(&output.stdout), HELP, "{flag}");
    }
}

const HELP: &str = include_str!("../help/kestrike-record.txt");

fn line_names(printed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in printed.lines().skip(2) {
        let name = line.split_once(':').map_or(line, |(name, _)| name);
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

fn help_names(kind: &str) -> Vec<String> {
    let opening = format!("- {kind}: ");
    let at = HELP
        .find(&opening)
        .unwrap_or_else(|| panic!("the help holds no bullet {opening:?}"));
    let bullet = HELP[at + 2..].split("\n- ").next().unwrap();
    let bullet = bullet.split("\n\n").next().unwrap();
    bullet
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_help_lists_each_kind_s_lines_in_the_order_the_decoder_prints_them() {
    let cases = [
        ("a shard record", "shard#7", standby_record().encode()),
        ("a volume record", "volume#vol-0a", volume_record().encode()),
        ("a coverage page", "page#7#1", page().encode()),
        ("a census", "standbys#3", census_value()),
        ("a replacement receipt", "replacement#7", receipt().encode()),
    ];
    for (kind, key, value) in cases {
        let output = decode(&[key], &value);
        assert_eq!(output.status.code(), Some(0), "{key}");
        assert_eq!(
            help_names(kind),
            line_names(&text(&output.stdout)),
            "{kind}"
        );
    }
    assert!(HELP.contains(&format!(" {ITEM_LIMIT} bytes")), "{HELP}");
}

#[test]
fn each_reach_and_label_state_prints_its_word() {
    let cases = [
        (Reach::Instance, 1, "reach: instance", "pending"),
        (Reach::Attached, 2, "reach: attached", "committed"),
    ];
    for (reach, state, reach_line, word) in cases {
        let record = ShardRecord {
            spare: None,
            reach,
            ..shard_record()
        };
        let mut value = record.encode();
        let label = SHARD_MAX + 1;
        value[label] = state;
        value[label + 1..label + 1 + LABEL_ID].copy_from_slice(&FORMAT_ID);
        let output = decode(&["shard#7"], &value);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{word}: {}",
            text(&output.stderr)
        );
        let printed = text(&output.stdout);
        let label_line = format!("label: {word} format 112233445566778899aabbccddeef001");
        for wanted in [reach_line, label_line.as_str()] {
            assert!(
                printed.lines().any(|line| line == wanted),
                "{wanted} in {printed}"
            );
        }
    }
}

#[test]
fn a_volume_record_of_format_2_prints_its_format_and_no_shard() {
    let record = VolumeRecord {
        pairs: Vec::new(),
        events: Vec::new(),
        shard: None,
        ..volume_record()
    };
    let output = decode(&["volume#vol-0a"], &record.encode());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    for wanted in ["format: 2", "shard: none", "pairs: 0", "events: 0"] {
        assert!(
            printed.lines().any(|line| line == wanted),
            "{wanted} in {printed}"
        );
    }
}

#[test]
fn a_read_only_standard_output_exits_2_with_the_usage() {
    let record = shard_record().encode();
    for (args, input) in [(&["shard#7"][..], &record[..]), (&["--help"][..], &[][..])] {
        let read_only = File::open("/dev/null").unwrap();
        let mut child = command(args)
            .stdin(Stdio::piped())
            .stdout(read_only)
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        assert_usage(&format!("{args:?} to a read-only output"), &output);
        assert!(text(&output.stderr).contains("writing standard output: "));
    }
}

fn scratch(name: &str) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-record-cli-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    kestrike::bind::prepare_state_dir(&base, owner).unwrap();
    scratch::own_dir(&base, name, 0o700)
}

/// Between the fork and the exec, the child sets `SIGXFSZ` to its default action, unblocks it and lowers its soft
/// file size limit to zero. An attempted write past that limit generates `SIGXFSZ`; if the binary ignores
/// `SIGXFSZ`, the write fails with `EFBIG`.
fn capped(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    fn cap() -> std::io::Result<()> {
        let done = |done: bool| match done {
            true => Ok(()),
            false => Err(std::io::Error::last_os_error()),
        };
        // SAFETY: `SIG_DFL` selects the default signal action. `signal` is a zeroed set that `sigemptyset` and
        // `sigaddset` fill before `sigprocmask` reads it, and a null old mask is valid. `limit` is writable storage
        // for one `rlimit`, which `getrlimit` fills before `setrlimit` reads the lowered copy.
        unsafe {
            let mut signal: libc::sigset_t = std::mem::zeroed();
            done(libc::sigemptyset(&mut signal) == 0)?;
            done(libc::sigaddset(&mut signal, libc::SIGXFSZ) == 0)?;
            done(libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR)?;
            done(libc::sigprocmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0)?;
            let mut limit: libc::rlimit = std::mem::zeroed();
            done(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) == 0)?;
            limit.rlim_cur = 0;
            done(libc::setrlimit(libc::RLIMIT_FSIZE, &limit) == 0)
        }
    }
    // SAFETY: Between fork and exec, `cap` uses async-signal-safe calls and stack storage.
    unsafe { command.pre_exec(cap) }
}

#[test]
fn a_write_past_the_file_size_limit_exits_2_with_the_usage() {
    let dir = scratch("capped");
    let record = shard_record().encode();
    for (name, args, input) in [
        ("fields", &["shard#7"][..], &record[..]),
        ("help", &["--help"][..], &[][..]),
    ] {
        let path = Path::new(&dir).join(name);
        let out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut child = capped(command(args).stdin(Stdio::piped()).stdout(out))
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        assert_usage(&format!("{args:?} past the file size limit"), &output);
        assert!(text(&output.stderr).contains("writing standard output: "));
        assert_eq!(fs::metadata(&path).unwrap().len(), 0, "{name}");
    }
    let other = shard_record().encode();
    let cut = other[..other.len() - 1].to_vec();
    for (name, args, input, status) in [
        ("usage", &[][..], &other[..], 2),
        ("named", &["shard#8"][..], &other[..], 1),
        ("refused", &["shard#7"][..], &cut[..], 1),
    ] {
        let path = Path::new(&dir).join(name);
        let errors = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut child = capped(command(args).stdin(Stdio::piped()).stderr(errors))
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(status), "{name}");
        assert_eq!(fs::metadata(&path).unwrap().len(), 0, "{name}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

fn example() -> String {
    let lines: Vec<&str> = HELP
        .lines()
        .skip_while(|line| *line != "  pk='shard#7'")
        .collect();
    let end = lines.iter().position(|line| *line == "  )").unwrap();
    lines[..=end]
        .iter()
        .map(|line| line.strip_prefix("  ").unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("<profile>", "read")
        .replace("<region>", "r")
        .replace("<table>", "t")
}

#[test]
fn the_help_s_example_decodes_a_reply_and_stops_on_each_unread_one() {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = scratch("example");
    let bin = Path::new(&dir).join("bin");
    fs::create_dir(&bin).unwrap();
    let record = Path::new(&dir).join("record");
    fs::write(&record, shard_record().encode()).unwrap();
    let decoder = Path::new(env!("CARGO_BIN_EXE_kestrike-record"))
        .parent()
        .unwrap();
    let cases = [
        (
            "printf '5\\t'; base64 -w0 < \"$RECORD\"; echo",
            0,
            "ver: 5\nkey: shard#7\nformat: 2\n",
        ),
        ("echo None", 2, "no item\n"),
        ("echo denied >&2; exit 254", 2, "read failed\n"),
        ("printf '5\\t\\n'", 2, "item unreadable\n"),
        ("printf '5\\tNone\\n'", 2, "item unreadable\n"),
        ("printf '0\\tAAAA\\n'", 2, "item unreadable\n"),
        (
            "printf '18446744073709551616\\tAAAA\\n'",
            2,
            "item unreadable\n",
        ),
        ("printf '5\\t!!!!\\n'", 2, "item unreadable\n"),
        ("printf 'None\\tAAAA\\n'", 2, "item unreadable\n"),
        ("printf 'x5\\tAAAA\\n'", 2, "item unreadable\n"),
        (
            "printf '5\\t'; base64 -w0 < \"$RECORD\"; echo; exit 254",
            2,
            "read failed\n",
        ),
        (
            "printf '5\\t'; base64 -w0 < \"$RECORD\"; printf '!!'; echo",
            2,
            "item unreadable\n",
        ),
    ];
    for (reply, status, printed) in cases {
        let aws = bin.join("aws");
        let _ = fs::remove_file(&aws);
        let mut stub = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&aws)
            .unwrap();
        writeln!(stub, "#!/bin/bash\n{reply}").unwrap();
        drop(stub);
        let output = Command::new("bash")
            .arg("-c")
            .arg(example())
            .env_clear()
            .env(
                "PATH",
                format!("{}:{}:/usr/bin:/bin", bin.display(), decoder.display()),
            )
            .env("RECORD", &record)
            .env("TMPDIR", &dir)
            .current_dir(&dir)
            .output()
            .unwrap();
        let stdout = text(&output.stdout);
        assert_eq!(
            output.status.code(),
            Some(status),
            "{reply}: {stdout} {}",
            text(&output.stderr)
        );
        match status {
            0 => assert!(stdout.starts_with(printed), "{reply}: {stdout}"),
            _ => assert_eq!(stdout, printed, "{reply}"),
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
