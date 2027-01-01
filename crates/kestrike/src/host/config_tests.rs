//! The configuration loader's table. A valid file loads into the values the constructors accepted. Each refusal
//! carries the key or the line the row names and none of the text the row put into the file, and leaves the
//! file's directory as it stood. The loader under test is a parameter of the table, so the control runs the same
//! rows over a planted loader.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{
    AGREED, CLIENTS_MAX, Client, ClockSource, Config, ConfigError, DEVICE_REPORT_PERIOD_FLOOR_US,
    FIELDS, FILE_BYTES, FileError, Key, PERIODS, admit, agreed, lines_of, mapped, read, user,
};
use crate::bind::fixture::StandInOverflow;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::{Bounds, BoundsError, Parameter};
use crate::failover::records::Host;
use crate::host::duties::{PeriodRefusal, Periods};
use crate::storage::{ReservationLimits, ReservationLimitsError};

/// A directory of one test, removed when the test ends. It stands under the root the owner lock's cases use,
/// which passes the rule for the directories above a file. This `Scratch` stays apart from the tools
/// crate's checked helper: that helper is test-build code of the tools crate, and this crate has no
/// dependency edge to it.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(prefix: &str) -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let base = crate::bind::authority_tests::states(owner);
        Self(crate::scratch::own_dir(&base, prefix, 0o700))
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A new file `name` of exactly `mode`, whatever the umask, holding `bytes`.
    pub(crate) fn file(&self, name: &str, bytes: &[u8], mode: u32) -> PathBuf {
        let path = self.path(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        file.set_permissions(fs::Permissions::from_mode(mode))
            .unwrap();
        path
    }

    /// Each entry's name, mode and bytes, in name order.
    pub(crate) fn entries(&self) -> Vec<(OsString, u32, Vec<u8>)> {
        let mut entries: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let mode = entry.metadata().unwrap().mode();
                (entry.file_name(), mode, fs::read(entry.path()).unwrap())
            })
            .collect();
        entries.sort();
        entries
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The text read as a file's bytes are.
fn parse(text: &str) -> Result<Config, ConfigError> {
    Config::parse(text.as_bytes())
}

pub(crate) const VALID: &str = "\
format=1
state=/var/lib/kestrike/owner-1
keys=/etc/kestrike/owner-1.keys
endpoint=7
port=4000
client.0=11@10.0.0.11:4100
client.1=12@10.0.0.12:4101
put=11;12
hugepages=/dev/hugepages
no_iommu=1
registrant_max=8
retry_max=3
window_us=10000000
report_deadline_us=100000
report_period_us=90000
clock_error_us=1000
preempt_deadline_us=200000
view_us=50000
listing_us=1000000
store_deadline_us=5000
listing_deadline_us=6000
volume_bytes=1073741824
keys_max=1024
object_bytes=1048576
attachment=i-0123456789abcdef0
table=kestrike-lab
region=us-east-1
host=1
store_request_deadline_us=4000
host.1=i-0123456789abcdef0
";

/// `text` with the line of `key` holding `value`, or without that line for no value.
pub(crate) fn edited(text: &str, key: &str, value: Option<&str>) -> String {
    let line = |line: &str| match (line.split_once('='), value) {
        (Some((named, _)), Some(value)) if named == key => format!("{key}={value}\n"),
        (Some((named, _)), None) if named == key => String::new(),
        _ => format!("{line}\n"),
    };
    let edited: String = text.lines().map(line).collect();
    assert_ne!(edited, text, "{key} names a line of the text");
    edited
}

/// [`VALID`] with the line of `key` holding `value`.
fn with(key: &str, value: &str) -> String {
    edited(VALID, key, Some(value))
}

/// [`VALID`] without the line of `key`.
fn without(key: &str) -> String {
    edited(VALID, key, None)
}

/// [`VALID`] with `line` behind it, at line 31.
fn and(line: &str) -> String {
    format!("{VALID}{line}\n")
}

/// One refused text: the refusal, and the text the row put into the file, which the refusal must not hold.
struct Row {
    name: String,
    text: String,
    error: ConfigError,
    planted: &'static str,
}

fn row(name: &str, text: String, error: ConfigError, planted: &'static str) -> Row {
    Row {
        name: name.to_owned(),
        text,
        error,
        planted,
    }
}

/// A value outside the type of its key.
const MISTYPED: [(&str, &str); 37] = [
    ("state", "var/lib/kestrike"),
    ("state", "/run/kestrike/owner-1"),
    ("state", "/var/run/kestrike"),
    ("state", "/var/../run/kestrike"),
    ("state", "/var/lib/kestrike/../owner-1"),
    ("state", "/var/lib/kestrike\0/owner-1"),
    ("keys", "owner-1.keys"),
    ("keys", "/etc/kestrike/owner-1\0.keys"),
    ("endpoint", "4294967296"),
    ("port", "65536"),
    ("port", " 4000"),
    ("port", "4000 "),
    ("put", "11;twelve"),
    ("put", "11;"),
    ("hugepages", "dev/hugepages"),
    ("hugepages", "/dev/huge\0pages"),
    ("no_iommu", "2"),
    ("no_iommu", "true"),
    ("registrant_max", "4294967296"),
    ("retry_max", "-1"),
    ("window_us", "1.5"),
    ("preempt_deadline_us", "18446744073709551616"),
    ("view_us", "50ms"),
    ("volume_bytes", "1GiB"),
    ("attachment", "attach-1"),
    ("attachment", "i-0123456789ABCDEF0"),
    ("attachment", ""),
    ("table", "tb"),
    ("table", "kestrike lab"),
    ("table", "kestrike/lab"),
    ("region", ""),
    ("region", "US-EAST-1"),
    ("region", "us_east_1"),
    ("region", "us-east-1.amazonaws.com"),
    ("host", "0"),
    ("host", "18446744073709551616"),
    ("store_request_deadline_us", "0"),
];

/// The format's numbers, each refused where its value is no number.
const NUMBERS: [&str; 18] = [
    "endpoint",
    "port",
    "registrant_max",
    "retry_max",
    "window_us",
    "report_deadline_us",
    "report_period_us",
    "clock_error_us",
    "preempt_deadline_us",
    "view_us",
    "listing_us",
    "store_deadline_us",
    "listing_deadline_us",
    "volume_bytes",
    "keys_max",
    "object_bytes",
    "host",
    "store_request_deadline_us",
];

fn rows() -> Vec<Row> {
    let field = Key::Field;
    let mut rows = vec![
        row(
            "a line with no `=`",
            and("colorblue"),
            ConfigError::Line(31),
            "colorblue",
        ),
        row(
            "an unknown key",
            and("color=blue"),
            ConfigError::Unknown(31),
            "color",
        ),
        row(
            "a line that begins with `#`",
            and("# a comment"),
            ConfigError::Line(31),
            "comment",
        ),
        row(
            "a key of the format behind a space",
            and(" port=4001"),
            ConfigError::Unknown(31),
            "4001",
        ),
        row(
            "a key of the format ahead of a space",
            and("port =4001"),
            ConfigError::Unknown(31),
            "4001",
        ),
        row(
            "a key of the format in capitals",
            and("PORT=4001"),
            ConfigError::Unknown(31),
            "4001",
        ),
        row(
            "a client key with no number",
            and("client.first=13@10.0.0.13:4100"),
            ConfigError::Unknown(31),
            "first",
        ),
        row(
            "a repeated key",
            and("port=4001"),
            ConfigError::Repeated(field("port")),
            "4001",
        ),
        row(
            "a repeated format",
            and("format=1"),
            ConfigError::Repeated(field("format")),
            "",
        ),
        row(
            "a repeated client",
            and("client.1=13@10.0.0.13:4100"),
            ConfigError::Repeated(Key::Client(1)),
            "10.0.0.13",
        ),
        row(
            "a repeated engine_bytes",
            and("engine_bytes=536870912\nengine_bytes=536870913"),
            ConfigError::Repeated(field("engine_bytes")),
            "536870913",
        ),
        row(
            "an engine_bytes that is no number",
            and("engine_bytes=x7"),
            ConfigError::Value(field("engine_bytes")),
            "x7",
        ),
        row(
            "an engine_bytes above 64 bits",
            and("engine_bytes=18446744073709551616"),
            ConfigError::Value(field("engine_bytes")),
            "18446744073709551616",
        ),
        row(
            "an engine_bytes with no value",
            and("engine_bytes="),
            ConfigError::Value(field("engine_bytes")),
            "",
        ),
        row(
            "an owners of zero",
            and("owners=0"),
            ConfigError::Value(field("owners")),
            "=0",
        ),
        row(
            "an owners above eight bits",
            and("owners=256"),
            ConfigError::Value(field("owners")),
            "256",
        ),
        row(
            "an owners that is no number",
            and("owners=two"),
            ConfigError::Value(field("owners")),
            "two",
        ),
        row(
            "a repeated owners",
            and("owners=2\nowners=3"),
            ConfigError::Repeated(field("owners")),
            "=3",
        ),
        row(
            "owners whose last endpoint number passes 32 bits",
            format!("{}owners=2\n", with("endpoint", "4294967295")),
            ConfigError::Endpoints([field("endpoint"), field("owners")]),
            "4294967295",
        ),
        row(
            "an attachment outside its type and an engine_bytes that is no number",
            format!("{}engine_bytes=x7\n", with("attachment", "attach-1")),
            ConfigError::Value(field("attachment")),
            "x7",
        ),
        row(
            "numbers the bounds refuse and an engine_bytes that is no number",
            format!("{}engine_bytes=x7\n", with("retry_max", "0")),
            ConfigError::Value(field("engine_bytes")),
            "x7",
        ),
        row(
            "a foreign format",
            with("format", "2"),
            ConfigError::Format,
            "",
        ),
        row(
            "this format's number in another spelling",
            with("format", "01"),
            ConfigError::Format,
            "01",
        ),
        // Format 1 requires the `format` value to match `1` exactly.
        row(
            "a format whose number begins with this format's",
            with("format", "10"),
            ConfigError::Format,
            "10",
        ),
        row(
            "this format's number with a fraction",
            with("format", "1.1"),
            ConfigError::Format,
            "1.1",
        ),
        row(
            "this format's number ahead of a space",
            with("format", "1 "),
            ConfigError::Format,
            "1 ",
        ),
        row(
            "a foreign format with its own keys",
            "format=2\nshape=round\n".to_owned(),
            ConfigError::Format,
            "shape",
        ),
        row(
            "a foreign format ahead of this one",
            format!("format=2\n{VALID}"),
            ConfigError::Format,
            "",
        ),
        row(
            "a foreign format behind a key of its own",
            "shape=round\nformat=2\n".to_owned(),
            ConfigError::Missing(field("format")),
            "shape",
        ),
        row(
            "a foreign format behind a line with no `=`",
            "shaperound\nformat=2\n".to_owned(),
            ConfigError::Missing(field("format")),
            "shaperound",
        ),
        row(
            "this format's line behind another line",
            without("format") + "format=1\n",
            ConfigError::Missing(field("format")),
            "",
        ),
        row(
            "an empty file",
            String::new(),
            ConfigError::Missing(field("format")),
            "",
        ),
        row(
            "no client",
            edited(&without("client.0"), "client.1", None),
            ConfigError::Missing(Key::Client(0)),
            "",
        ),
        row(
            "a first client that is not client.0",
            without("client.0"),
            ConfigError::Missing(Key::Client(0)),
            "",
        ),
        row(
            "a gap in the clients",
            and("client.3=13@10.0.0.13:4100"),
            ConfigError::Missing(Key::Client(2)),
            "10.0.0.13",
        ),
        row(
            "a client past the ceiling",
            and("client.862=13@10.0.0.13:4100"),
            ConfigError::Clients(Key::Client(862)),
            "10.0.0.13",
        ),
        row(
            "a host key with no number",
            and("host.first=i-0fedcba9876543210"),
            ConfigError::Unknown(31),
            "first",
        ),
        row(
            "a host key whose number is no host's",
            and("host.0=i-0fedcba9876543210"),
            ConfigError::Unknown(31),
            "0fedcba",
        ),
        // The key of an owner host is `host.<n>` alone: a line of another prefix names no host.
        row(
            "a host's line under the prefix `owner.`",
            and("owner.2=i-0fedcba9876543210"),
            ConfigError::Unknown(31),
            "0fedcba",
        ),
        row(
            "a repeated host key",
            and("host.1=i-0fedcba9876543210"),
            ConfigError::Repeated(Key::Host(1)),
            "0fedcba",
        ),
        row(
            "a host key's value outside its type",
            and("host.2=attach-2"),
            ConfigError::Value(Key::Host(2)),
            "attach-2",
        ),
        row(
            "an own host with no host line",
            with("host", "2"),
            ConfigError::Missing(Key::Host(2)),
            "",
        ),
        row(
            "no host line",
            without("host.1"),
            ConfigError::Missing(Key::Host(1)),
            "",
        ),
        row(
            "an own host whose host line names another instance than the attachment",
            with("host.1", "i-0fedcba9876543210"),
            ConfigError::Own([Key::Host(1), Key::Field("attachment")]),
            "0fedcba",
        ),
        row(
            "a peer's host line that names the own host's instance",
            and("host.2=i-0123456789abcdef0"),
            ConfigError::Twice([Key::Host(1), Key::Host(2)]),
            "0123456",
        ),
        row(
            "two peers' host lines that name one instance",
            and("host.3=i-0fedcba9876543210\nhost.2=i-0fedcba9876543210"),
            ConfigError::Twice([Key::Host(2), Key::Host(3)]),
            "0fedcba",
        ),
        // A file that breaks the own host's rule and the rule of one line an instance is refused by the
        // first of the two in the loader's order, the own host's. A loader that asked the two in the other
        // order would name the two lines.
        row(
            "an own host line of another instance beside a peer's line of that instance",
            format!(
                "{}host.2=i-0fedcba9876543210\n",
                with("host.1", "i-0fedcba9876543210")
            ),
            ConfigError::Own([Key::Host(1), Key::Field("attachment")]),
            "0fedcba",
        ),
        // Leading zeros name the same host number, so a second line of that number is a repeated key.
        row(
            "a host's line beside one of the same number with a leading zero",
            and("host.9=i-0fedcba9876543210\nhost.09=i-0fedcba9876543211"),
            ConfigError::Repeated(Key::Host(9)),
            "0fedcba",
        ),
        // A number past 64 bits is no host's number, and its line names no key of the format.
        row(
            "a host key whose number passes 64 bits",
            and("host.18446744073709551616=i-0fedcba9876543210"),
            ConfigError::Unknown(31),
            "0fedcba",
        ),
    ];
    for client in [
        "11@10.0.0.11",
        "eleven@10.0.0.11:4100",
        "11",
        "11@host:4100",
    ] {
        let text = with("client.0", client);
        rows.push(row(
            "a client outside its type",
            text,
            ConfigError::Value(Key::Client(0)),
            client,
        ));
    }
    // The refusal names the client by its number, not by the place of its line.
    rows.push(row(
        "a second client outside its type on the first line behind the format",
        without("client.1").replacen('\n', "\nclient.1=12@host:4101\n", 1),
        ConfigError::Value(Key::Client(1)),
        "host",
    ));
    for key in FIELDS {
        rows.push(row(
            &format!("a missing {key}"),
            without(key),
            ConfigError::Missing(field(key)),
            "",
        ));
    }
    for (key, value) in MISTYPED {
        let name = format!("{key} outside its type");
        rows.push(row(
            &name,
            with(key, value),
            ConfigError::Value(field(key)),
            value,
        ));
    }
    for key in NUMBERS {
        let name = format!("{key} that is no number");
        rows.push(row(
            &name,
            with(key, "x7"),
            ConfigError::Value(field(key)),
            "x7",
        ));
    }
    // The order of the refusals: a line's ahead of a field's, and the fields' in the table's order with the
    // clients behind `port`.
    rows.push(row(
        "an unknown key in a file that lacks a field",
        format!("{}color=blue\n", without("state")),
        ConfigError::Unknown(30),
        "color",
    ));
    for pair in FIELDS[1..].windows(2) {
        rows.push(row(
            &format!("a missing {} and {}", pair[0], pair[1]),
            edited(&without(pair[0]), pair[1], None),
            ConfigError::Missing(field(pair[0])),
            "",
        ));
    }
    let no_client = edited(&without("client.0"), "client.1", None);
    rows.push(row(
        "a missing port and no client",
        edited(&no_client, "port", None),
        ConfigError::Missing(field("port")),
        "",
    ));
    rows.push(row(
        "no client and a missing put",
        edited(&no_client, "put", None),
        ConfigError::Missing(Key::Client(0)),
        "",
    ));
    // The first field of the table's order decides, absent or outside its type, and a field's refusal precedes a
    // constructor's.
    rows.push(row(
        "an endpoint outside its type and a missing port",
        edited(&with("endpoint", "x7"), "port", None),
        ConfigError::Value(field("endpoint")),
        "x7",
    ));
    rows.push(row(
        "a missing endpoint and a port outside its type",
        edited(&without("endpoint"), "port", Some("x7")),
        ConfigError::Missing(field("endpoint")),
        "x7",
    ));
    rows.push(row(
        "numbers the bounds refuse and an attachment outside its type",
        edited(&with("retry_max", "0"), "attachment", Some("attach-1")),
        ConfigError::Value(field("attachment")),
        "attach-1",
    ));
    rows
}

/// Loads each row's text through `load` from a private file and requires the row's refusal, a refusal that holds
/// none of the row's planted text, and a directory that holds the file alone, as written.
fn refuses_each_row(load: impl Fn(&Path) -> Result<Config, ConfigError>) {
    let scratch = Scratch::new("owner-config");
    for row in rows() {
        let path = scratch.file("owner.conf", row.text.as_bytes(), 0o600);
        let written = scratch.entries();
        let loaded = load(&path);
        assert!(
            loaded == Err(row.error.clone()),
            "{}: loaded {loaded:?}, expected the refusal {:?}",
            row.name,
            row.error
        );
        let shown = format!("{loaded:?}");
        assert!(
            row.planted.is_empty() || !shown.contains(row.planted),
            "{}: {shown} holds the file's text {:?}",
            row.name,
            row.planted
        );
        assert_eq!(scratch.entries(), written, "{}", row.name);
        fs::remove_file(&path).unwrap();
    }
}

#[test]
fn each_refusal_names_its_key_or_line_holds_no_file_text_and_writes_nothing() {
    refuses_each_row(Config::load);
}

/// Control for `each_refusal_names_its_key_or_line_holds_no_file_text_and_writes_nothing`. The planted loader
/// drops each line whose key the format lacks and reads the rest, so it takes an unknown field, and the table
/// fails at its unknown-key row, the first row the plant changes.
#[test]
#[should_panic(expected = "an unknown key: loaded Ok")]
fn negative_control_a_loader_that_takes_an_unknown_field_fails_the_table() {
    refuses_each_row(|path| {
        let text = String::from_utf8(read(path).map_err(ConfigError::File)?).unwrap();
        let known = |line: &&str| {
            line.split_once('=').is_none_or(|(key, _)| {
                FIELDS.contains(&key)
                    || key
                        .strip_prefix("client.")
                        .is_some_and(|peer| peer.parse::<u32>().is_ok())
                    || key
                        .strip_prefix("host.")
                        .is_some_and(|host| host.parse::<u64>().is_ok())
            })
        };
        let kept: Vec<&str> = text.lines().filter(known).collect();
        parse(&kept.join("\n"))
    });
}

#[test]
fn a_valid_file_loads_into_the_values_the_constructors_accepted() {
    let scratch = Scratch::new("owner-config");
    let path = scratch.file("owner.conf", VALID.as_bytes(), 0o600);
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000).unwrap();
    let limits = ReservationLimits::new(8, 2, 100_000, 200_000).unwrap();
    let client = |principal, host, port| Client {
        principal,
        address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, host), port),
    };
    let expected = Config {
        state: "/var/lib/kestrike/owner-1".into(),
        keys: "/etc/kestrike/owner-1.keys".into(),
        endpoint: 7,
        port: 4000,
        clients: vec![client(11, 11, 4100), client(12, 12, 4101)],
        put: vec![11, 12],
        hugepages: "/dev/hugepages".into(),
        no_iommu: true,
        limits,
        bounds,
        clock_error_us: 1_000,
        periods: Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000)).unwrap(),
        volume_bytes: 1 << 30,
        keys_max: 1024,
        object_bytes: 1 << 20,
        engine_bytes: 1 << 28,
        engine_absent: true,
        clock: ClockSource::Fixture,
        store_call_us: 0,
        volume_iops: None,
        volume_bytes_per_sec: None,
        owners: 1,
        attachment: InstanceId::new("i-0123456789abcdef0").unwrap(),
        table: "kestrike-lab".to_owned(),
        region: "us-east-1".to_owned(),
        host: Host::new(1).unwrap(),
        store_request_deadline_us: 4_000,
        hosts: vec![(
            Host::new(1).unwrap(),
            InstanceId::new("i-0123456789abcdef0").unwrap(),
        )],
    };
    assert_eq!(Config::load(&path), Ok(expected.clone()));
    assert!(limits.agrees_with(&bounds));
    // The parser accepts `engine_bytes` after the format line and preserves the values of all other fields.
    let keyed = Config {
        engine_bytes: 536_870_912,
        engine_absent: false,
        ..expected
    };
    assert_eq!(parse(&and("engine_bytes=536870912")), Ok(keyed.clone()));
    let early = VALID.replacen('\n', "\nengine_bytes=536870912\n", 1);
    assert_eq!(parse(&early), Ok(keyed));
    let widest = parse(&and("engine_bytes=18446744073709551615")).unwrap();
    assert_eq!(widest.engine_bytes, u64::MAX);
    // The clients are read by number, whatever the order of their lines and of their principals, and an empty
    // grant names nobody.
    let reordered = edited(&without("client.0"), "put", Some(""));
    let reordered = format!("{reordered}client.0=21@10.0.0.21:4100\n");
    let loaded = parse(&reordered).unwrap();
    assert_eq!(loaded.clients, [client(21, 21, 4100), client(12, 12, 4101)]);
    assert!(loaded.put.is_empty());
    // The file's last line needs no line feed.
    assert_eq!(parse(VALID.trim_end()), parse(VALID));
    // `no_iommu=0` keeps the host off the allowlist and changes no other field.
    let listed = parse(VALID).unwrap();
    let unlisted = parse(&with("no_iommu", "0")).unwrap();
    assert!(listed.no_iommu && !unlisted.no_iommu);
    assert_eq!(
        Config {
            no_iommu: true,
            ..unlisted
        },
        listed
    );
    // A number is read by the language's integer grammar, as the device inventory's are: a sign and leading
    // zeros name the same number, in a value, in a client's key, in a client's principal and in the grant.
    let spelled = edited(&with("port", "+4000"), "endpoint", Some("007"));
    let spelled = edited(&spelled, "put", Some("+11;012"));
    let spelled = edited(&spelled, "client.1", None) + "client.01=012@10.0.0.12:4101\n";
    assert_eq!(parse(&spelled), parse(VALID));
    // A line is cut at its first `=`, so a value keeps each later one.
    let cut = parse(&with("state", "/var/lib/kestrike/owner=1"));
    assert_eq!(
        cut.map(|config| config.state),
        Ok(PathBuf::from("/var/lib/kestrike/owner=1"))
    );
    // The key file's path and the hugepage directory are held to an absolute path alone: the rule on `/run`,
    // on `/var/run` and on a `..` component is the state directory's.
    let keys = "/run/credentials/../keys/owner-1.keys";
    let elsewhere = edited(
        &with("keys", keys),
        "hugepages",
        Some("/var/run/../hugepages"),
    );
    assert_eq!(
        parse(&elsewhere).map(|config| (config.keys, config.hugepages)),
        Ok((PathBuf::from(keys), PathBuf::from("/var/run/../hugepages")))
    );
    // The grant is kept as written, in its order and with a principal listed twice: the refusal of such a
    // grant is the grant's own load's, which the key source runs.
    let listed = parse(&with("put", "12;11;12"));
    assert_eq!(listed.map(|config| config.put), Ok(vec![12, 11, 12]));
    // The owner hosts are read by number, whatever the order of their lines, and a sign and leading zeros
    // name the same host. The lookup of a host's instance answers each listed host with its own instance and
    // no other host: here host 9 stands ahead of host 1 in the file, the own host is 9, and host 2 has no
    // line.
    let second = InstanceId::new("i-0fedcba9876543210").unwrap();
    let paired = without("host.1") + "host.+09=i-0fedcba9876543210\nhost.1=i-0123456789abcdef0\n";
    let paired = edited(&paired, "attachment", Some("i-0fedcba9876543210"));
    let paired = parse(&edited(&paired, "host", Some("9"))).unwrap();
    let (one, nine) = (Host::new(1).unwrap(), Host::new(9).unwrap());
    assert_eq!(paired.host, nine);
    assert_eq!(paired.hosts, [(one, expected_attachment()), (nine, second)]);
    assert_eq!(
        [1, 2, 9].map(|number| paired.instance(Host::new(number).unwrap())),
        [Some(expected_attachment()), None, Some(second)]
    );
    // A table's name and a Region at the ends of their lengths load as written.
    let longest = "t".repeat(255);
    let named = edited(&with("table", &longest), "region", Some(&"r".repeat(32)));
    let named = parse(&named).unwrap();
    assert_eq!((named.table, named.region), (longest, "r".repeat(32)));
    let short = parse(&edited(&with("table", "a.B"), "region", Some("1"))).unwrap();
    assert_eq!((short.table.as_str(), short.region.as_str()), ("a.B", "1"));
    for (key, long) in [("table", "t".repeat(256)), ("region", "r".repeat(33))] {
        let refused = parse(&with(key, &long)).map(drop);
        assert_eq!(refused, Err(ConfigError::Value(Key::Field(key))));
    }
}

/// The instance of the valid file's attachment and of its one owner host.
fn expected_attachment() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

/// REQUEST-WITHIN-CALL, through `parse`: the deadline of one request of the store client loads where it is at
/// most the deadline of one store call, and one microsecond above it is refused by both keys. Under the valid
/// file's store call of 5,000 us a request of 1, of 4,999 and of 5,000 us loads, and one of 5,001 us and of
/// the store class's standing 1,000,000 us is refused; a store call of 4,999 us refuses a request of 5,000
/// us, and one of 7,000 us takes a request of 5,001 us. Under the longest view period, 2,500,000 us, the
/// periods take a store call of 833,333 us at the most: a request of 833,333 us loads there, a request of
/// 1,000,000 us is refused by this rule, and a store call of 833,334 us is the periods' own refusal, which
/// stands ahead of this rule's: the row's request is 833,335 us, one above its call, which this rule refuses
/// too, so a loader that judged the request ahead of the periods names the wrong refusal there. So the two
/// refusals leave values a file can state, and a client built with a request deadline of one second fits
/// under no periods.
fn holds_the_request_within_the_call(parse: impl Fn(&str) -> Result<Config, ConfigError>) {
    let field = Key::Field;
    let refused = ConfigError::Request([
        field("store_request_deadline_us"),
        field("store_deadline_us"),
    ]);
    let periods = ConfigError::Periods(&PERIODS, PeriodRefusal::Deadlines);
    let widest = edited(&with("view_us", "2500000"), "listing_us", Some("2500000"));
    let rows = [
        (VALID, 5_000, 1, None),
        (VALID, 5_000, 4_999, None),
        (VALID, 5_000, 5_000, None),
        (VALID, 5_000, 5_001, Some(refused.clone())),
        (VALID, 5_000, 1_000_000, Some(refused.clone())),
        (VALID, 4_999, 5_000, Some(refused.clone())),
        (VALID, 7_000, 5_001, None),
        (&widest, 833_333, 833_333, None),
        (&widest, 833_333, 1_000_000, Some(refused)),
        (&widest, 833_334, 833_335, Some(periods)),
    ];
    // A row's text holds the row's two deadlines, whether or not that changes a line of it.
    let stated = |text: &str, key: &str, value: u64| -> String {
        let line = |line: &str| match line.split_once('=') {
            Some((named, _)) if named == key => format!("{key}={value}\n"),
            _ => format!("{line}\n"),
        };
        text.lines().map(line).collect()
    };
    for (text, call, request, refusal) in rows {
        let text = stated(text, "store_deadline_us", call);
        let text = stated(&text, "store_request_deadline_us", request);
        let read = parse(&text).map(|config| {
            (
                config.periods.store_deadline_us(),
                config.store_request_deadline_us,
            )
        });
        let expected = refusal.map_or(Ok((call, request)), Err);
        assert!(
            read == expected,
            "a request of {request} us under a store call of {call} us: loaded {read:?}"
        );
    }
}

#[test]
fn a_request_deadline_above_the_store_call_s_deadline_is_refused_by_both_keys() {
    holds_the_request_within_the_call(parse);
}

/// Control for `a_request_deadline_above_the_store_call_s_deadline_is_refused_by_both_keys`. The planted
/// loader compares no request deadline with the store call's: it loads the file with a request of two
/// microseconds in the stated one's place and hands the stated value on. The case fails at its first row
/// above the store call, the request of 5,001 us.
#[test]
#[should_panic(expected = "a request of 5001 us under a store call of 5000 us: loaded Ok")]
fn negative_control_a_loader_that_takes_a_request_deadline_above_the_store_call_s_fails_the_case() {
    holds_the_request_within_the_call(|text| {
        let stated = text
            .lines()
            .find_map(|line| line.strip_prefix("store_request_deadline_us="))
            .and_then(|value| value.parse().ok())
            .expect("the text states a request deadline");
        let loaded = parse(&edited(text, "store_request_deadline_us", Some("2")))?;
        Ok(Config {
            store_request_deadline_us: stated,
            ..loaded
        })
    });
}

#[test]
fn the_key_owners_is_a_count_of_1_to_255_and_a_file_without_it_names_one_owner() {
    let owners = |text: &str| parse(text).map(|config| config.owners);
    let field = Key::Field;
    assert_eq!(owners(VALID), Ok(1));
    assert_eq!(parse(&and("owners=1")), parse(VALID));
    for (value, count) in [("2", 2), ("4", 4), ("255", 255), ("+3", 3), ("004", 4)] {
        let stated = parse(&and(&format!("owners={value}"))).expect("a count of 1 to 255");
        assert_eq!(stated.owners, count, "{value}");
        let one = Config {
            owners: 1,
            ..stated
        };
        assert_eq!(Ok(one), parse(VALID), "{value}");
    }
    for value in ["0", "256", "", "-1", "1.5", "two", " 2", "2 "] {
        let refused = owners(&and(&format!("owners={value}")));
        assert_eq!(refused, Err(ConfigError::Value(field("owners"))), "{value}");
    }
    let twice = owners(&and("owners=2\nowners=2"));
    assert_eq!(twice, Err(ConfigError::Repeated(field("owners"))));
    let last = |endpoint: &str, count: &str| {
        owners(&format!("{}owners={count}\n", with("endpoint", endpoint)))
    };
    let passed = ConfigError::Endpoints([field("endpoint"), field("owners")]);
    assert_eq!(last("4294967295", "1"), Ok(1));
    assert_eq!(last("4294967295", "2"), Err(passed.clone()));
    assert_eq!(last("4294967293", "3"), Ok(3));
    assert_eq!(last("4294967293", "4"), Err(passed.clone()));
    assert_eq!(last("4294967041", "255"), Ok(255));
    assert_eq!(last("4294967042", "255"), Err(passed));
}

#[test]
fn owner_k_of_several_keeps_its_state_under_owner_k_and_answers_at_the_endpoint_plus_k() {
    let one = parse(VALID).unwrap();
    assert_eq!(one.owner(0), Some(one.clone()));
    assert_eq!(one.owner(1), None);
    let three = parse(&and("owners=3")).unwrap();
    let states = [
        "/var/lib/kestrike/owner-1/owner.0",
        "/var/lib/kestrike/owner-1/owner.1",
        "/var/lib/kestrike/owner-1/owner.2",
    ];
    for (index, (state, endpoint)) in (0..3u8).zip(states.into_iter().zip([7, 8, 9])) {
        let own = three.owner(index).expect("an owner of the three");
        assert_eq!(
            (own.state.as_path(), own.endpoint),
            (Path::new(state), endpoint)
        );
        let file = Config {
            state: three.state.clone(),
            endpoint: three.endpoint,
            ..own
        };
        assert_eq!(file, three, "owner {index}");
    }
    assert_eq!(three.owner(3), None);
    let top = Config {
        endpoint: u32::MAX - 1,
        ..three
    };
    let endpoints = [0, 1, 2].map(|index| top.owner(index).map(|own| own.endpoint));
    assert_eq!(endpoints, [Some(u32::MAX - 1), Some(u32::MAX), None]);
}

/// The two rates of the volume are stated together or left out together. A file with neither loads as it did,
/// and one with both loads each as the count it holds, up to the widest value of its type, and changes no
/// other field. One rate without the other is refused by both keys: a loader that took one alone would bind
/// the owner's table by half of what the volume guarantees. A rate of zero, a rate that is no count and a rate
/// stated twice are each refused by the key's name: a loader that read a zero as a rate would hand the plan a
/// volume that completes nothing.
#[test]
fn the_two_rates_of_the_volume_are_stated_together_and_each_is_a_count_above_zero() {
    let rates =
        |text: &str| parse(text).map(|config| (config.volume_iops, config.volume_bytes_per_sec));
    let field = Key::Field;
    assert_eq!(rates(VALID), Ok((None, None)));
    let both = and("volume_iops=16000\nvolume_bytes_per_sec=18446744073709551615");
    assert_eq!(rates(&both), Ok((Some(16_000), Some(u64::MAX))));
    let stated = parse(&both).expect("both rates");
    let unstated = Config {
        volume_iops: None,
        volume_bytes_per_sec: None,
        ..stated
    };
    assert_eq!(Ok(unstated), parse(VALID));
    let alone = ConfigError::Rates([field("volume_iops"), field("volume_bytes_per_sec")]);
    for line in ["volume_iops=16000", "volume_bytes_per_sec=131072000"] {
        assert_eq!(rates(&and(line)), Err(alone.clone()), "{line}");
    }
    for (key, other) in [
        ("volume_iops", "volume_bytes_per_sec"),
        ("volume_bytes_per_sec", "volume_iops"),
    ] {
        for value in ["0", "", "-1", "1.5", "16k", "18446744073709551616"] {
            let refused = rates(&and(&format!("{key}={value}\n{other}=1")));
            assert_eq!(
                refused,
                Err(ConfigError::Value(field(key))),
                "{key}={value}"
            );
        }
        let twice = and(&format!("{key}=1\n{key}=1\n{other}=1"));
        assert_eq!(
            rates(&twice),
            Err(ConfigError::Repeated(field(key))),
            "{key}"
        );
    }
}

/// The key `clock` names the owner's clock provider by one of two words, matched byte for byte. A value that
/// is neither word is refused by the key's name, the fixture's test name, an empty value, a word in another
/// case and a word ahead of a space among them: a loader that read an unknown word as either clock would
/// start an owner under a provider its file does not name. A second line is refused as a repeated key, also
/// where both lines hold the same word. A file with no line of the key loads as the fixture, so a file
/// written ahead of the key keeps the provider its volume was written under. Each word loads as the source it
/// names and changes no other field: the load equals the load of the file without the line, the clock apart.
#[test]
fn the_key_clock_takes_one_of_two_words_and_a_file_without_it_reads_the_fixture() {
    let field = Key::Field;
    let clock = |text: &str| parse(text).map(|config| config.clock);
    for value in ["scripted", "", "Segment", "fixture "] {
        let refused = clock(&and(&format!("clock={value}")));
        assert_eq!(
            refused,
            Err(ConfigError::Value(field("clock"))),
            "clock={value}"
        );
    }
    let twice = clock(&and("clock=segment\nclock=segment"));
    assert_eq!(twice, Err(ConfigError::Repeated(field("clock"))));
    let bare = parse(VALID).expect("the file with no line of the key");
    assert_eq!(bare.clock, ClockSource::Fixture);
    let words = [
        ("segment", ClockSource::Segment),
        ("fixture", ClockSource::Fixture),
    ];
    for (word, source) in words {
        let loaded = parse(&and(&format!("clock={word}"))).expect("a word of the key");
        assert_eq!(loaded.clock, source, "clock={word}");
        let apart = Config {
            clock: bare.clock,
            ..loaded
        };
        assert_eq!(apart, bare, "clock={word} changes no other field");
    }
}

/// A build without the lab cfg opens no store session, so it refuses the key `store_call_us` by its name, at 0 as well,
/// and a file without the key loads with none. A loader that took the key here would let a file that a lab run wrote
/// start under a build that keeps no such pace.
#[test]
fn the_key_store_call_us_is_refused_by_name_outside_a_lab_build() {
    for value in ["0", "5000", "", "x"] {
        assert_eq!(
            parse(&and(&format!("store_call_us={value}"))),
            Err(ConfigError::Value(Key::Field("store_call_us"))),
            "store_call_us={value}"
        );
    }
    let bare = parse(VALID).expect("the file with no line of the key");
    assert_eq!(bare.store_call_us, 0);
}

/// Each number is read into the whole width of its type. The widest value a constructor takes loads, and so
/// does the widest value of the type for the endpoint, the ports, the principals and the three sizing values,
/// which the loader holds to their type alone. The four periods load at the widest values `Periods::new` takes
/// together, each stated here apart from the constants that constructor reads. One microsecond above each of
/// them, and 4,294,967,296 above it, is that constructor's refusal: a read into 32 bits would refuse the second
/// as a value outside its type, or cut it to the value that loads.
#[test]
fn each_number_is_read_into_the_whole_width_of_its_type() {
    const ABOVE_32_BITS: u64 = 1 << 32;
    // The longest view period and the longest listing deadline. Two store calls and the longer deadline stay
    // below the view period, 2 × 749,999 + 1,000,000 = 2,499,998, and the listing period with the deadlines
    // behind it stays below the 120,000,000 a poll may hold a listing, 117,250,000 + 1,000,000 + 1,000,000 +
    // 749,999 = 119,999,999.
    const WIDEST: [(&str, u64, PeriodRefusal); 4] = [
        ("view_us", 2_500_000, PeriodRefusal::View),
        ("listing_us", 117_250_000, PeriodRefusal::Listing),
        ("store_deadline_us", 749_999, PeriodRefusal::Deadlines),
        (
            "listing_deadline_us",
            1_000_000,
            PeriodRefusal::ListingDeadline,
        ),
    ];
    let wide = [
        ("endpoint", "4294967295"),
        ("port", "65535"),
        ("client.1", "4294967295@10.0.0.12:65535"),
        ("put", "4294967295"),
        ("registrant_max", "65535"),
        ("retry_max", "4294967295"),
        ("window_us", "75758564"),
        ("report_deadline_us", "30000000"),
        ("report_period_us", "30000001"),
        ("clock_error_us", "15758562"),
        ("preempt_deadline_us", "18446744073709551615"),
        ("volume_bytes", "18446744073709551615"),
        ("keys_max", "18446744073709551614"),
        ("object_bytes", "18446744073709551613"),
    ];
    let text = wide.iter().fold(VALID.to_owned(), |text, (key, value)| {
        edited(&text, key, Some(value))
    });
    let text = WIDEST.iter().fold(text, |text, (key, widest, _)| {
        edited(&text, key, Some(&widest.to_string()))
    });
    let bounds = Bounds::new(
        65_535,
        u32::MAX,
        75_758_564,
        30_000_000,
        30_000_001,
        15_758_562,
    )
    .unwrap();
    let address = |host, port| SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, host), port);
    let expected = Config {
        endpoint: u32::MAX,
        port: u16::MAX,
        clients: vec![
            Client {
                principal: 11,
                address: address(11, 4100),
            },
            Client {
                principal: u32::MAX,
                address: address(12, u16::MAX),
            },
        ],
        put: vec![u32::MAX],
        limits: ReservationLimits::new(65_535, 2, 30_000_000, u64::MAX).unwrap(),
        bounds,
        clock_error_us: 15_758_562,
        periods: Periods::new(&bounds, 2_500_000, 117_250_000, (749_999, 1_000_000)).unwrap(),
        volume_bytes: u64::MAX,
        keys_max: u64::MAX - 1,
        object_bytes: u64::MAX - 2,
        ..parse(VALID).unwrap()
    };
    assert_eq!(parse(&text), Ok(expected));
    for (key, widest, refusal) in WIDEST {
        for above in [widest + 1, widest + ABOVE_32_BITS] {
            let raised = edited(&text, key, Some(&above.to_string()));
            let refused =
                matches!(parse(&raised), Err(ConfigError::Periods(_, named)) if named == refusal);
            assert!(refused, "{key} at {above}");
        }
    }
    let raised = |key: &str, held: u64| parse(&with(key, &(held + ABOVE_32_BITS).to_string()));
    assert_eq!(
        raised("window_us", 10_000_000),
        Err(ConfigError::WindowSettle(Key::Field("window_us")))
    );
    for (key, held, needed_above) in [
        (
            "report_deadline_us",
            100_000,
            2 * (ABOVE_32_BITS + 100_000) + 1_000,
        ),
        ("report_period_us", 90_000, ABOVE_32_BITS + 90_000 + 101_000),
        ("clock_error_us", 1_000, ABOVE_32_BITS + 1_000 + 200_000),
    ] {
        let short = BoundsError::WindowTooShort {
            window: 10_000_000,
            needed_above,
        };
        let refused = raised(key, held);
        assert!(
            matches!(&refused, Err(ConfigError::Bounds(_, named)) if *named == short),
            "{key}: {refused:?}"
        );
    }
}

/// The loader takes a path and holds no disk, store or port: a load, taken or refused, leaves the paths its
/// file names as they stood. The state directory, the key file and the hugepage directory the file names
/// stand under the case's own directory and do not exist, and no load creates one of them.
#[test]
fn a_load_creates_nothing_at_the_paths_its_file_names() {
    let scratch = Scratch::new("owner-config");
    let names = ["state", "owner.keys", "hugepages"];
    let named = |name: &str| scratch.path(name).into_os_string().into_string().unwrap();
    let text = edited(
        &with("state", &named(names[0])),
        "keys",
        Some(&named(names[1])),
    );
    let text = edited(&text, "hugepages", Some(&named(names[2])));
    // The refusal stands behind the three paths' fields in the table's order.
    let refused = edited(&text, "attachment", Some("attach-1"));
    for (text, taken) in [(text, true), (refused, false)] {
        let path = scratch.file("owner.conf", text.as_bytes(), 0o600);
        let written = scratch.entries();
        let loaded = Config::load(&path);
        for name in names {
            let made = fs::symlink_metadata(scratch.path(name)).map(|entry| entry.file_type());
            assert!(made.is_err(), "{name}: the load left {made:?}");
        }
        assert_eq!(scratch.entries(), written);
        match (loaded, taken) {
            (Ok(config), true) => assert_eq!(
                [config.state, config.keys, config.hugepages],
                names.map(|name| scratch.path(name))
            ),
            (Err(refusal), false) => {
                assert_eq!(refusal, ConfigError::Value(Key::Field("attachment")));
            }
            (loaded, _) => panic!("taken {taken}: loaded {loaded:?}"),
        }
        fs::remove_file(&path).unwrap();
    }
}

/// A configuration names at most the clients one key file holds keys for, whatever their principals, in the
/// spelling [`CLIENTS_MAX`] states: 862 clients of ten-digit principals load, from a text inside the file
/// bound, and a client line at or past that number is refused as `Clients` with its key, at the first such
/// line, whatever its value holds and whatever number of 32 bits its key holds. A `client.<n>` whose number
/// does not fit 32 bits is no key of the format and is refused as `Unknown` by its line.
#[test]
fn a_client_past_the_most_one_key_file_holds_keys_for_is_refused_with_its_key() {
    // The ceiling is 862, stated here apart from the constant the loader reads.
    assert_eq!(CLIENTS_MAX, 862);
    let client = |peer: u16| {
        let principal = u32::MAX - u32::from(peer);
        let host = (peer >> 8, peer & 0xff);
        format!("client.{peer}={principal}@10.0.{}.{}:65535", host.0, host.1)
    };
    let most: String = (2..862).map(|peer| client(peer) + "\n").collect();
    let full = format!("{VALID}{most}");
    assert!(full.len() < usize::try_from(FILE_BYTES).unwrap());
    let loaded = parse(&full).unwrap();
    assert_eq!(loaded.clients.len(), 862);
    assert_eq!(loaded.clients[861].principal, u32::MAX - 861);
    let refused = |text: String, peer| {
        let error = Err(ConfigError::Clients(Key::Client(peer)));
        assert_eq!(parse(&text).map(drop), error, "client.{peer}");
    };
    refused(format!("{full}{}\n", client(862)), 862);
    // The line is refused where it stands: ahead of a later line's refusal and of the gap its number leaves,
    // by its key and not by its value, and the first such line of two decides.
    refused(and(&client(862)) + "color=blue\n", 862);
    refused(and("client.65535=x"), 65_535);
    refused(and("client.900=13@10.0.0.13:4100") + &client(862), 900);
    // A value that is no text changes nothing: the key is judged ahead of the bytes behind its `=`.
    let no_text = [VALID.as_bytes(), b"client.862=\xff\xfe\n"].concat();
    assert_eq!(
        Config::parse(&no_text).map(drop),
        Err(ConfigError::Clients(Key::Client(862)))
    );
    // A client's number is one of 32 bits, the width of a principal: 65,536 and the top of 32 bits are refused
    // by their key, as every number at or past the ceiling is. A number above 32 bits names no client, so
    // the bytes ahead of its `=` are no key of the format and the line is refused by its number.
    refused(and("client.65536=x"), 65_536);
    refused(and("client.4294967295=x"), u32::MAX);
    assert_eq!(
        parse(&and("client.4294967296=x")).map(drop),
        Err(ConfigError::Unknown(31))
    );
    // The last client inside the ceiling is a client like every other: here its number leaves a gap.
    assert_eq!(
        parse(&and("client.861=13@10.0.0.13:4100")).map(drop),
        Err(ConfigError::Missing(Key::Client(2)))
    );
}

/// The numbers the constructors refuse: each refusal is the constructor's own, beside the keys whose values the
/// loader handed that constructor, and the limits are judged ahead of the bounds and the bounds ahead of the
/// periods.
#[test]
fn the_constructors_refuse_the_limits_the_bounds_and_the_periods() {
    const LIMITS: [Key; 3] = [
        Key::Field("registrant_max"),
        Key::Field("report_deadline_us"),
        Key::Field("preempt_deadline_us"),
    ];
    const BOUNDS: [Key; 6] = [
        Key::Field("registrant_max"),
        Key::Field("retry_max"),
        Key::Field("window_us"),
        Key::Field("report_deadline_us"),
        Key::Field("report_period_us"),
        Key::Field("clock_error_us"),
    ];
    const PERIODS: [Key; 10] = [
        Key::Field("view_us"),
        Key::Field("listing_us"),
        Key::Field("store_deadline_us"),
        Key::Field("listing_deadline_us"),
        Key::Field("registrant_max"),
        Key::Field("retry_max"),
        Key::Field("window_us"),
        Key::Field("report_deadline_us"),
        Key::Field("report_period_us"),
        Key::Field("clock_error_us"),
    ];
    let limits = |refusal| ConfigError::Limits(&LIMITS, refusal);
    let bounds = |refusal| ConfigError::Bounds(&BOUNDS, refusal);
    let periods = |refusal| ConfigError::Periods(&PERIODS, refusal);
    let cases: [(&[(&str, &str)], ConfigError); 12] = [
        (
            &[("registrant_max", "65536")],
            limits(ReservationLimitsError::Registrants),
        ),
        (
            &[("preempt_deadline_us", "0")],
            limits(ReservationLimitsError::Deadline),
        ),
        (
            &[("report_deadline_us", "0")],
            limits(ReservationLimitsError::Deadline),
        ),
        (
            &[("retry_max", "0")],
            bounds(BoundsError::Zero(Parameter::RetryMax)),
        ),
        (
            &[("retry_max", "0"), ("view_us", "0")],
            bounds(BoundsError::Zero(Parameter::RetryMax)),
        ),
        (
            &[("window_us", "201000")],
            bounds(BoundsError::WindowTooShort {
                window: 201_000,
                needed_above: 201_000,
            }),
        ),
        (
            &[("clock_error_us", "18446744073709551615")],
            bounds(BoundsError::Overflow),
        ),
        (&[("view_us", "0")], periods(PeriodRefusal::View)),
        (&[("listing_us", "49999")], periods(PeriodRefusal::Listing)),
        (
            &[("listing_deadline_us", "0")],
            periods(PeriodRefusal::ListingDeadline),
        ),
        (
            &[("store_deadline_us", "0")],
            periods(PeriodRefusal::Deadlines),
        ),
        (
            &[("window_us", "300000"), ("view_us", "180000")],
            periods(PeriodRefusal::Window),
        ),
    ];
    for (edits, error) in cases {
        let text = edits.iter().fold(VALID.to_owned(), |text, (key, value)| {
            edited(&text, key, Some(value))
        });
        assert_eq!(parse(&text), Err(error), "{edits:?}");
    }
    // One microsecond of view period below the refused set, the same window loads, and one microsecond of
    // window above the refused one, the bounds load.
    let admitted = edited(&with("window_us", "300000"), "view_us", Some("179999"));
    assert!(parse(&admitted).is_ok());
    assert!(parse(&with("window_us", "201001")).is_ok());
}

/// The loader uses `Bounds::new` to enforce
/// `window_us > max(report_period_us, report_deadline_us) + report_deadline_us + clock_error_us`.
#[test]
fn a_window_at_or_below_the_renewal_bound_is_refused_through_the_owner_file() {
    let loaded = |period: u64, deadline: u64, clock_error: u64, window: u64| {
        let line = |line: &str| match line.split_once('=') {
            Some(("report_period_us", _)) => format!("report_period_us={period}\n"),
            Some(("report_deadline_us", _)) => format!("report_deadline_us={deadline}\n"),
            Some(("clock_error_us", _)) => format!("clock_error_us={clock_error}\n"),
            Some(("window_us", _)) => format!("window_us={window}\n"),
            _ => format!("{line}\n"),
        };
        let text: String = VALID.lines().map(line).collect();
        match parse(&text) {
            Ok(config) => Ok(config.bounds.window()),
            Err(ConfigError::Bounds(_, refusal)) => Err(refusal),
            Err(other) => panic!("the bounds decide this file: {other:?}"),
        }
    };
    let short = |window, needed_above| {
        Err(BoundsError::WindowTooShort {
            window,
            needed_above,
        })
    };
    // The period is the larger: 300,000 + 200,000 + 7.
    assert_eq!(
        loaded(300_000, 200_000, 7, 500_007),
        short(500_007, 500_007)
    );
    assert_eq!(loaded(300_000, 200_000, 7, 500_008), Ok(500_008));
    // The deadline is the larger and counts twice: 300,000 + 300,000 + 7.
    assert_eq!(
        loaded(200_000, 300_000, 7, 500_008),
        short(500_008, 600_007)
    );
    assert_eq!(
        loaded(200_000, 300_000, 7, 600_007),
        short(600_007, 600_007)
    );
    assert_eq!(loaded(200_000, 300_000, 7, 600_008), Ok(600_008));
    // A period of 1 s, a deadline of 2 s and a clock error of 1 ms: 2,000,000 + 2,000,000 + 1,000.
    assert_eq!(
        loaded(1_000_000, 2_000_000, 1_000, 4_001_000),
        short(4_001_000, 4_001_000)
    );
    assert_eq!(
        loaded(1_000_000, 2_000_000, 1_000, 4_001_001),
        Ok(4_001_001)
    );
    // A period of 1 ms, a deadline of 2 ms and a clock error of 1 us: 2,000 + 2,000 + 1.
    assert_eq!(loaded(1_000, 2_000, 1, 3_002), short(3_002, 4_001));
    assert_eq!(loaded(1_000, 2_000, 1, 3_900), short(3_900, 4_001));
    // `2 * report_deadline_us` passes `u64::MAX` while the period plus the deadline fits.
    assert_eq!(loaded(1, 1 << 63, 0, u64::MAX), Err(BoundsError::Overflow));
}

#[test]
fn an_owner_file_that_no_zone_file_could_state_is_refused_by_its_key() {
    let pairs = |value: &str| parse(&with("registrant_max", value)).map(|_| ());
    let pair_cap = Err(ConfigError::PairCap(Key::Field("registrant_max")));
    assert_eq!(pairs("1"), pair_cap);
    assert_eq!(pairs("2"), pair_cap);
    assert_eq!(pairs("3"), Ok(()));
    let window = |value: &str| parse(&with("window_us", value)).map(|_| ());
    let settle = Err(ConfigError::WindowSettle(Key::Field("window_us")));
    // 75,758,564 × 1.226 = 92,879,999.464 and 75,758,565 × 1.226 = 92,880,000.69, against 120,000,000 × 0.774 =
    // 92,880,000.
    assert_eq!(window("75758564"), Ok(()));
    assert_eq!(window("75758565"), settle);
    assert_eq!(window("10000000000"), settle);
}

#[test]
fn a_report_period_of_9_999_microseconds_is_refused_with_its_floor_and_one_of_10_000_loads() {
    let period = |value: &str| {
        parse(&with("report_period_us", value)).map(|config| config.bounds.report_period())
    };
    let below = |value| {
        Err(ConfigError::DeviceReportPeriod {
            key: Key::Field("report_period_us"),
            value,
            floor: 10_000,
        })
    };
    assert_eq!(DEVICE_REPORT_PERIOD_FLOOR_US, 10_000);
    assert_eq!(period("1"), below(1));
    assert_eq!(period("9999"), below(9_999));
    assert_eq!(period("10000"), Ok(10_000));
    assert_eq!(period("1000000"), Ok(1_000_000));
    assert_eq!(
        parse(VALID).map(|config| config.bounds.report_period()),
        Ok(90_000)
    );
    let settle_first = edited(
        &with("report_period_us", "9999"),
        "window_us",
        Some("75758565"),
    );
    assert_eq!(
        parse(&settle_first).map(|_| ()),
        Err(ConfigError::WindowSettle(Key::Field("window_us")))
    );
}

/// The file's limits and bounds come from the same two keys, so the disagreement is reached through the check
/// itself: limits and bounds that differ in the registrant bound or in the Report deadline.
#[test]
fn limits_that_disagree_with_the_bounds_name_the_two_agreed_keys() {
    let limits = ReservationLimits::new(8, 2, 100_000, 200_000).unwrap();
    let bounds = |registrant_max, report_deadline| {
        Bounds::new(
            registrant_max,
            3,
            10_000_000,
            report_deadline,
            100_000,
            1_000,
        )
        .unwrap()
    };
    let disagree = Err(ConfigError::Disagree([
        Key::Field("registrant_max"),
        Key::Field("report_deadline_us"),
    ]));
    assert_eq!(agreed(limits, &bounds(8, 100_000)), Ok(()));
    assert_eq!(agreed(limits, &bounds(9, 100_000)), disagree.clone());
    assert_eq!(agreed(limits, &bounds(8, 100_001)), disagree);
    for key in AGREED {
        let Key::Field(key) = key else {
            panic!("the agreed keys are fields of the table")
        };
        assert!(FIELDS.contains(&key), "{key}");
    }
}

#[test]
fn the_file_rules_refuse_each_with_its_own_error() {
    let scratch = Scratch::new("owner-config");
    let valid = scratch.file("owner.conf", VALID.as_bytes(), 0o600);
    let load = |path: &Path| Config::load(path).map(drop);
    let refused = |error| Err(ConfigError::File(error));
    assert_eq!(load(&valid), Ok(()));
    assert_eq!(load(Path::new("owner.conf")), refused(FileError::Relative));
    let link = scratch.path("link.conf");
    std::os::unix::fs::symlink(&valid, &link).unwrap();
    assert_eq!(load(&link), refused(FileError::Link));
    assert_eq!(load(&scratch.path("absent.conf")), refused(FileError::Open));
    assert_eq!(load(&scratch.path(".")), refused(FileError::Kind));
    let fifo = scratch.path("fifo.conf");
    let named = |path: &Path| std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    let name = named(&fifo);
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(load(&fifo), refused(FileError::Kind));
    // A socket cannot be opened at all, so `Kind` for one is read from the name and from no opened file.
    let socket = scratch.path("socket.conf");
    let name = named(&socket);
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(
        unsafe { libc::mknod(name.as_ptr(), libc::S_IFSOCK | 0o600, 0) },
        0
    );
    assert_eq!(load(&socket), refused(FileError::Kind));
    for (name, mode) in [
        ("group.conf", 0o640),
        ("other.conf", 0o604),
        ("write.conf", 0o620),
    ] {
        let open = scratch.file(name, VALID.as_bytes(), mode);
        assert_eq!(load(&open), refused(FileError::Mode), "{name}");
    }
    // A read-only file of the owner is closed to group and others.
    let read_only = scratch.file("read-only.conf", VALID.as_bytes(), 0o400);
    assert_eq!(load(&read_only), Ok(()));
    // The bound is 64 KiB, stated here apart from the constant the loader reads.
    assert_eq!(FILE_BYTES, 65_536);
    let filler = |bytes: u64| {
        let mut text = VALID.as_bytes().to_vec();
        text.resize(usize::try_from(bytes).unwrap(), b'\n');
        text
    };
    let large = scratch.file("large.conf", &filler(FILE_BYTES + 1), 0o600);
    assert_eq!(load(&large), refused(FileError::Size));
    // A file of exactly the bound is read: the refusal is of its text, an empty line.
    let full = scratch.file("full.conf", &filler(FILE_BYTES), 0o600);
    assert_eq!(load(&full), Err(ConfigError::Line(31)));
}

/// The first line is judged alone and every later line by itself, from the file's bytes: a file of another
/// format is refused as its format whatever bytes follow, and a line that is no text is refused by its key
/// where the bytes ahead of its `=` are a key of the format, and by its line number otherwise.
#[test]
fn a_line_that_is_no_text_is_refused_by_its_key_or_its_line_behind_the_format_line() {
    let cases: [(&[u8], ConfigError); 7] = [
        (b"format=2\n\xff\xfe=\xff\n", ConfigError::Format),
        (b"format=\xff\n", ConfigError::Format),
        (
            b"\xffformat=1\nstate=/srv\n",
            ConfigError::Missing(Key::Field("format")),
        ),
        (
            b"format=1\nstate=/srv/\xff\n",
            ConfigError::Value(Key::Field("state")),
        ),
        (
            b"format=1\nclient.3=11@\xff:1\n",
            ConfigError::Value(Key::Client(3)),
        ),
        (b"format=1\nst\xffte=/srv\n", ConfigError::Unknown(2)),
        (b"format=1\nstate=/srv\n\xff\xfe\n", ConfigError::Line(3)),
    ];
    for (bytes, error) in cases {
        let shown = String::from_utf8_lossy(bytes).into_owned();
        assert_eq!(Config::parse(bytes), Err(error), "{shown}");
    }
    // A carriage return ahead of a line feed is no part of a line, as in a text's lines.
    assert_eq!(parse(&VALID.replace('\n', "\r\n")), parse(VALID));
    // A carriage return that ends the file with no line feed behind it stays in the last line's value.
    let cut = VALID.strip_suffix('\n').unwrap();
    assert_eq!(parse(cut), parse(VALID));
    assert_eq!(
        parse(&format!("{cut}\r")),
        Err(ConfigError::Value(Key::Host(1)))
    );
    // A path value takes the byte as its own: the file names another path than the one a line feed would end.
    let last = format!("{}keys=/etc/kestrike/owner-1.keys\r", without("keys"));
    assert_eq!(
        parse(&last).map(|config| config.keys),
        Ok(PathBuf::from("/etc/kestrike/owner-1.keys\r"))
    );
}

/// The loaders cut a file's bytes into the lines `str::lines` cuts its text into: a carriage return is dropped
/// ahead of a line feed alone, and no empty line stands behind a final line feed.
#[test]
fn the_bytes_are_cut_into_the_lines_of_their_text() {
    let texts = [
        "", "\n", "a", "a\n", "a\r", "a\r\n", "a\n\r", "\r", "\r\n", "a\r\nb\r", "a\n\nb",
        "a\r\r\n", "\n\n",
    ];
    for text in texts {
        let cut: Vec<&[u8]> = lines_of(text.as_bytes()).collect();
        let lines: Vec<&[u8]> = text.lines().map(str::as_bytes).collect();
        assert_eq!(cut, lines, "{text:?}");
    }
}

/// A thread that does not share its descriptors holds the file it named in a table of its own, and the read
/// goes through that table: the load returns the state directory this case's file alone names, whatever the
/// thread-group leader's table holds at the descriptor's number, no descriptor or another file's.
#[test]
fn a_thread_with_a_descriptor_table_of_its_own_reads_the_file_it_named() {
    let scratch = Scratch::new("owner-config");
    let state = scratch.path("state");
    let text = with("state", state.to_str().unwrap());
    let named = scratch.file("owner.conf", text.as_bytes(), 0o600);
    // The case keeps one descriptor across the thread it spawns, of another file than the one the thread
    // loads: a reader that went through the thread-group leader's table would find another file, or none,
    // at the number of the descriptor the thread holds.
    let kept = fs::File::open(scratch.file("kept", b"", 0o600)).unwrap();
    let identity = |meta: fs::Metadata| (meta.dev(), meta.ino());
    let held = identity(kept.metadata().unwrap());
    // A thread keeps the table for its life, and the harness runs a case on its own thread where it can spawn
    // none for the case. The case takes the table on a thread it spawns and joins: a spawn that fails
    // panics here, ahead of the unshare.
    let reader = std::thread::spawn(move || {
        // SAFETY: the call takes no pointer. It gives the calling thread a descriptor table of its own that
        // holds the three standard descriptors alone, in one step, so that this thread never holds a copy of
        // a descriptor another case has open, a lock among them.
        let own = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_UNSHARE,
            )
        };
        assert_eq!(own, 0, "close_range: {}", io::Error::last_os_error());
        Config::load(&named).map(|config| config.state)
    });
    assert_eq!(reader.join().unwrap(), Ok(state));
    // Behind the join the kept descriptor's number still names the kept file: the thread closed the
    // descriptors of a table of its own and none of the table the suite's cases share.
    assert_eq!(kept.metadata().ok().map(identity), Some(held));
}

/// How long a lease's case runs in its child: less than the 45 seconds for which the kernel, by default, keeps
/// an open waiting for a lease's holder.
const LEASE_DEADLINE: Duration = Duration::from_secs(30);

/// Runs `body`, the case `id`, in a supervised child of its own that must pass that one case inside
/// [`LEASE_DEADLINE`]: a reader that waits for a lease's holder fails the case at the deadline, and the
/// signal of a lease's break reaches no process that runs another case. A line the child wrote on what it
/// passed over is written to this process's standard error.
fn within_the_deadline(id: &str, body: impl FnOnce()) {
    use crate::exact_child::{ExactChild, credited, entered, is_child, report};
    if is_child(id) {
        report(&entered(id));
        return body();
    }
    let child = ExactChild::spawn(id, &[]).unwrap_or_else(|error| panic!("spawn {id}: {error}"));
    let (outcome, said) = child.finish_observed(Instant::now() + LEASE_DEADLINE);
    assert!(credited(id, &outcome), "{id} in its child: {outcome:?}");
    for line in said.iter().filter(|line| line.contains("passed over")) {
        let _written = writeln!(io::stderr(), "{line}");
    }
}

/// `F_GETSIG` as Linux's `fcntl.h` defines it; the `libc` crate has no constant for it on this target.
const F_GETSIG: libc::c_int = 11;

/// Whether `file` took a write lease. Granted or not, the signal of a lease's break reads back as `SIGURG`,
/// which a process ignores by default: the helper set it ahead of its request, so a break never sends the
/// `SIGIO` whose default action ends the process that runs the case.
fn leased(file: &fs::File) -> bool {
    let granted = crate::lease::granted(file, libc::F_WRLCK);
    let granted = granted.unwrap_or_else(|refused| panic!("the write lease: {refused}"));
    // SAFETY: `file` keeps the descriptor open, and `F_GETSIG` takes no argument.
    let signal = unsafe { libc::fcntl(file.as_raw_fd(), F_GETSIG) };
    assert_eq!(signal, libc::SIGURG, "the signal of a lease's break");
    granted
}

/// The lease `file` holds: `F_WRLCK` for a write lease that no open has asked its holder for.
fn lease_on(file: &fs::File) -> libc::c_int {
    // SAFETY: `file` keeps the descriptor open, and `F_GETLEASE` takes no argument.
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLEASE) }
}

/// The open that reads a file waits for no holder of a lease on it: under a write lease the file is refused as
/// `Open`, with the lease asked to break and still its holder's to give up, and the same file is read once
/// the holder has given the lease up. A blocking open returns the file's bytes when the kernel has waited the
/// lease out, which the case's child has no time for.
#[test]
fn a_file_under_a_lease_is_refused_with_no_wait_for_its_holder() {
    const ID: &str =
        "host::config::tests::a_file_under_a_lease_is_refused_with_no_wait_for_its_holder";
    within_the_deadline(ID, || {
        let scratch = Scratch::new("owner-config");
        let valid = scratch.file("owner.conf", VALID.as_bytes(), 0o600);
        let holder = fs::File::open(&valid).unwrap();
        if !leased(&holder) {
            eprintln!("the lease is passed over: the file system grants no write lease");
            return;
        }
        let lease = |command: libc::c_int, argument: libc::c_int| {
            // SAFETY: `holder` keeps the descriptor open, and each command takes an integer argument or none.
            unsafe { libc::fcntl(holder.as_raw_fd(), command, argument) }
        };
        assert_eq!(lease(libc::F_GETLEASE, 0), libc::F_WRLCK);
        assert_eq!(read(&valid), Err(FileError::Open));
        // The loader's open reached the lease: the kernel has asked the holder for it.
        assert_ne!(lease(libc::F_GETLEASE, 0), libc::F_WRLCK);
        assert_eq!(lease(libc::F_SETLEASE, libc::F_UNLCK), 0);
        assert_eq!(read(&valid).as_deref(), Ok(VALID.as_bytes()));
    });
}

/// The file rules run on the look at the named file, ahead of the open that reads: a file they refuse is
/// refused by its rule and is never opened, so a write lease on it stays its holder's, unasked. An open of
/// such a file would ask the holder for the lease, and the file would be refused as `Open`. The two refusals
/// are asserted whether or not the file system grants a write lease; that the lease is kept is asserted where
/// it grants one. A file of another user takes a caller that can give one away, which no caller without a
/// capability over a second user can.
#[test]
fn a_file_the_rules_refuse_is_refused_by_its_rule_and_keeps_its_lease() {
    const ID: &str =
        "host::config::tests::a_file_the_rules_refuse_is_refused_by_its_rule_and_keeps_its_lease";
    within_the_deadline(ID, || {
        let scratch = Scratch::new("owner-config");
        let mut large = VALID.as_bytes().to_vec();
        large.resize(usize::try_from(FILE_BYTES).unwrap() + 1, b'\n');
        let refused: [(&str, u32, &[u8], FileError); 2] = [
            ("group.conf", 0o640, VALID.as_bytes(), FileError::Mode),
            ("large.conf", 0o600, &large, FileError::Size),
        ];
        let mut granted = true;
        for (name, mode, bytes, rule) in refused {
            let path = scratch.file(name, bytes, mode);
            let holder = fs::File::open(&path).unwrap();
            let held = leased(&holder);
            // The rule's refusal stands ahead of the guard on the lease, so a host that grants none holds it.
            assert_eq!(read(&path), Err(rule), "{name}");
            if held {
                assert_eq!(lease_on(&holder), libc::F_WRLCK, "{name}");
            }
            granted &= held;
        }
        if !granted {
            eprintln!("the lease is passed over: the file system grants no write lease");
            return;
        }
        // The case creates the stranger's file itself and keeps that descriptor, the file's one open, for the
        // lease and for the change of owner: no second open by the file's name stands between its creation and
        // either, and the path names the file for the reader alone.
        let given = scratch.path("given.conf");
        let mut holder = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&given)
            .unwrap();
        holder.write_all(VALID.as_bytes()).unwrap();
        assert!(leased(&holder));
        let stranger = user().unwrap() + 1;
        if std::os::unix::fs::fchown(&holder, Some(stranger), None).is_err() {
            eprintln!(
                "the owner's rule is passed over: this caller can give no file to another user"
            );
            return;
        }
        assert_eq!(read(&given), Err(FileError::Owner));
        assert_eq!(lease_on(&holder), libc::F_WRLCK);
    });
}

/// The caller's user is one the file rules can tell from a user its namespace leaves unmapped, each of which
/// reads as the overflow user ID: a caller of that ID is refused, whichever number the host sets it to, and
/// every caller where that ID is root's, which the file rules admit as an owner. The loader applies the rule
/// to the setting it reads and returns the rule's refusal: from a stand-in for the setting's file, it admits
/// this thread's user beside another nonzero ID and refuses that user beside its own. `user` returns `Owner`
/// for the rule's refusal and for a setting it cannot read alike, so each stand-in is read back as its number
/// ahead of the judgment, and the unread setting has a judgment of its own: beside a stand-in that names no
/// file the loader refuses the caller and puts no number in the setting's place. No judgment reads the host's
/// own setting, and the stand-ins stand in a directory that no rule of the loader judges.
#[test]
fn a_caller_that_reads_as_an_unmapped_user_is_refused_as_no_owner() {
    const USER: u32 = 1000;
    const OVERFLOW: u32 = 65_534;
    assert_eq!(mapped(USER, OVERFLOW), Ok(USER));
    assert_eq!(mapped(0, OVERFLOW), Ok(0));
    assert_eq!(mapped(OVERFLOW, OVERFLOW), Err(FileError::Owner));
    assert_eq!(mapped(USER, USER), Err(FileError::Owner));
    assert_eq!(mapped(OVERFLOW, USER), Ok(OVERFLOW));
    assert_eq!(mapped(USER, 0), Err(FileError::Owner));
    assert_eq!(mapped(0, 0), Err(FileError::Owner));
    let own = fs::metadata("/proc/thread-self").unwrap().uid();
    // `Scratch::new` holds its base to the state directory's rule, which reads the host's own overflow user ID
    // and judges the home directory. The user rule reads no directory, so this one is made under no such rule,
    // at the case's mode whatever the umask.
    let scratch = Scratch(crate::scratch::own_dir(
        &std::env::temp_dir(),
        "owner-user",
        0o700,
    ));
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o700)).unwrap();
    // An ID that is neither root's nor this thread's own, whichever user runs the case.
    let other = if own == 1 { 2 } else { 1 };
    for (name, overflow, judged) in [
        ("other", other, Ok(own)),
        ("own", own, Err(FileError::Owner)),
    ] {
        // The stand-in is a file of exactly mode 0600, whatever the umask, so the loader can read it.
        let path = scratch.file(name, format!("{overflow}\n").as_bytes(), 0o600);
        // One guard a judgment: a thread reads one stand-in at a time.
        let _overflow = StandInOverflow::reading(&path);
        assert_eq!(crate::bind::overflow_uid().ok(), Some(overflow), "{name}");
        assert_eq!(user(), judged, "beside an overflow user ID of {overflow}");
    }
    let _unread = StandInOverflow::reading(&scratch.path("absent"));
    assert!(crate::bind::overflow_uid().is_err());
    assert_eq!(user(), Err(FileError::Owner), "beside an unread setting");
}

/// How many lines of `source` hold `text` in their code, the part of a line ahead of a line comment.
fn code_lines(source: &str, text: &str) -> usize {
    let code = |line: &str| {
        line.split("//")
            .next()
            .is_some_and(|code| code.contains(text))
    };
    source.lines().filter(|line| code(line)).count()
}

/// Two rules of the reader that no case of this file can hold on every host are held in its source. No case
/// can give a thread another user than its thread-group leader's, which takes a capability over a second
/// mapped user: the loader reads its user once, as the owner of `/proc/thread-self`, and no code of it names
/// an entry of `/proc/self`. The lease's case holds nothing where a file system grants no lease: the loader
/// sets `O_NONBLOCK` on one open, and no code of it opens a file with no flags of its own. Each control is
/// the same source with one of the two put back.
#[test]
fn the_loader_reads_the_calling_thread_s_user_and_opens_with_no_wait_in_its_source() {
    const USER: &str = r#"fs::metadata("/proc/thread-self")"#;
    const FLAGS: &str = ".custom_flags(libc::O_NONBLOCK)";
    let held = |source: &str| {
        let lines = |text: &str| code_lines(source, text);
        let user = (lines(USER), lines("\"/proc/self"));
        (user, (lines(FLAGS), lines("File::open(")))
    };
    let source = include_str!("config.rs");
    assert_eq!(held(source), ((1, 0), (1, 0)));
    let leader_s = source.replace(USER, r#"fs::metadata("/proc/self")"#);
    assert_eq!(held(&leader_s), ((0, 1), (1, 0)));
    let waiting = source
        .replace(FLAGS, "")
        .replace(".open(held)", ";File::open(held)");
    assert_eq!(held(&waiting), ((1, 0), (0, 1)));
}

/// The reader names its path in one open, the open that opens nothing of the file, and reads through the
/// entry of the descriptor that open gave it. A case that told that read from a second open of the path
/// would need a step between the two that puts another file under the name, so the rule is held in the
/// reader's source: one open of `path`, one entry built from the held descriptor, one open of that entry.
/// Each control is the same source with the read taken by the path: at the open, and at the entry.
#[test]
fn the_loader_reads_through_the_descriptor_it_judged_in_its_source() {
    const NAMED: &str = "opened_path(path, libc::O_PATH | libc::O_NOFOLLOW, 0)";
    const BY_OPTIONS: &str = ".open(path)";
    const ENTRY: &str =
        r#"let held = PathBuf::from(format!("/proc/thread-self/fd/{}", named.as_raw_fd()));"#;
    const HELD: &str = ".open(held)";
    let opens = |source: &str| {
        let lines = |text: &str| code_lines(source, text);
        (lines(NAMED), lines(BY_OPTIONS), lines(ENTRY), lines(HELD))
    };
    let source = include_str!("config.rs");
    assert_eq!(
        opens(source),
        (1, 0, 1, 1),
        "(the bind module's open of `path` with `O_PATH | O_NOFOLLOW`, an open of `path` by the standard \
         library's options, the entry of the held descriptor, the open of that entry)"
    );
    let named_twice = source.replace(HELD, BY_OPTIONS);
    assert_eq!(opens(&named_twice), (1, 1, 1, 0));
    let entry_of_the_name = source.replace(ENTRY, "let held = PathBuf::from(path);");
    assert_eq!(opens(&entry_of_the_name), (1, 0, 0, 1));
    let options =
        "OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_NOFOLLOW).open(path)";
    let named_by_options = source.replace(NAMED, options);
    assert_eq!(
        opens(&named_by_options),
        (0, 1, 1, 1),
        "control: the name held through the standard library's options, which clear `O_PATH` where the C \
         library's access mask holds it"
    );
}

/// The file rules run on the look ahead of the open that reads. The lease's case of them holds that only
/// where a file system grants a lease: with no lease to keep, a file the caller can open is refused by the
/// same rule behind the open. So the rule is held in the reader's source: one call of the rules on the look,
/// whose refusal the reader returns, on a line above the one open of the held descriptor's entry. Each control
/// is the same source with the call taken out, with its refusal dropped, and with the call behind that open.
#[test]
fn the_loader_runs_the_file_rules_on_the_look_ahead_of_the_open_that_reads_in_its_source() {
    const LOOK: &str = "admit(look.uid(), look.mode(), look.len(), user)?;";
    const HELD: &str = ".open(held);";
    // The code lines that call the rules on the look and return a refusal, and whether the first of them
    // stands above the first open of the held descriptor's entry.
    let rules = |source: &str| {
        let first = |text: &str| source.lines().position(|line| code_lines(line, text) == 1);
        let above = first(LOOK)
            .zip(first(HELD))
            .is_some_and(|(look, held)| look < held);
        (code_lines(source, LOOK), above)
    };
    let source = include_str!("config.rs");
    assert_eq!(rules(source), (1, true));
    let unjudged = source.replace(LOOK, "");
    assert_eq!(rules(&unjudged), (0, false));
    let unreturned = source.replace(LOOK, &LOOK.replace("?;", ";"));
    assert_eq!(rules(&unreturned), (0, false));
    let late = unjudged.replace(HELD, &format!("{HELD}\n    {LOOK}"));
    assert_eq!(rules(&late), (1, false));
}

/// The directories above a file decide which file its name leads to, so the file's parent passes the crate's
/// rule for a private directory ahead of any look at the file: a parent that its group or others can write
/// is refused with the path that failed, for the configuration and for the key file alike.
#[test]
fn a_file_under_a_directory_another_user_can_write_is_refused_with_that_path() {
    let scratch = Scratch::new("owner-config");
    for (name, mode) in [("group", 0o770), ("other", 0o707)] {
        let open = scratch.path(name);
        // The mode is the case's and not the umask's: a parent the group can write fails the premise.
        fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
        let file = open.join("owner.conf");
        fs::write(&file, VALID).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Config::load(&file).is_ok(), "{name}: the premise");
        fs::set_permissions(&open, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            Config::load(&file),
            Err(ConfigError::File(FileError::Above(open.clone()))),
            "{name}"
        );
        // An absent file under such a directory is refused the same way: the rule precedes the look.
        assert_eq!(
            read(&open.join("absent.conf")),
            Err(FileError::Above(open)),
            "{name}"
        );
    }
}

/// The file rules over an owner, a mode and a length, in that order, for a process of user 1000: a file of root
/// or of the process, closed to group and others, of at most the bound.
#[test]
fn the_file_rules_admit_a_private_bounded_file_of_root_or_of_the_process() {
    const USER: u32 = 1000;
    const PRIVATE: u32 = 0o100600;
    assert_eq!(admit(USER, PRIVATE, FILE_BYTES, USER), Ok(()));
    assert_eq!(admit(0, PRIVATE, 0, USER), Ok(()));
    assert_eq!(admit(0, 0o100400, 0, USER), Ok(()));
    assert_eq!(admit(USER + 1, PRIVATE, 0, USER), Err(FileError::Owner));
    assert_eq!(admit(USER, PRIVATE, 0, 0), Err(FileError::Owner));
    assert_eq!(
        admit(USER + 1, 0o100666, FILE_BYTES + 1, USER),
        Err(FileError::Owner)
    );
    for open in [0o100640, 0o100620, 0o100610, 0o100604, 0o100602, 0o100601] {
        assert_eq!(
            admit(0, open, FILE_BYTES + 1, USER),
            Err(FileError::Mode),
            "{open:o}"
        );
    }
    assert_eq!(
        admit(USER, PRIVATE, FILE_BYTES + 1, USER),
        Err(FileError::Size)
    );
}
