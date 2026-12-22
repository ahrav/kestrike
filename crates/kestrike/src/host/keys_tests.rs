//! The key sources' table. A valid key file loads into the view an owner's start accepts. Each refusal carries the
//! principal or the line the row names and no key text, in its own form and in the line it prints for an
//! operator, and leaves the file's directory as it stood. The loader
//! under test is a parameter of the table, so the control runs the same rows over a planted loader.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::{KeysError, PrincipalKeys};
use crate::host::config::tests::Scratch;
use crate::host::config::{CLIENTS_MAX, FILE_BYTES, FileError};
use crate::net::{KEY_LEN, KeyError, KeyRing, PeerId};
use crate::storage::EngineBudget;

/// The key of `principal`: the byte at place `i` holds the principal's number plus `i`, so a decoder that puts a
/// digit pair in another place returns another key.
fn key_of(principal: u32) -> [u8; KEY_LEN] {
    let first = u8::try_from(principal).unwrap();
    std::array::from_fn(|at| first + u8::try_from(at).unwrap())
}

/// [`key_of`] as 64 hexadecimal digits.
fn digits(principal: u32) -> String {
    let digits = |byte: &u8| format!("{byte:02x}");
    key_of(principal).iter().map(digits).collect()
}

fn line(principal: u32) -> String {
    format!("{principal}={}\n", digits(principal))
}

const PEERS: [u32; 2] = [11, 12];
const PUT: [u32; 1] = [11];

/// One refused key file under the peers and the grant the row configures.
struct Row {
    name: &'static str,
    text: String,
    mode: u32,
    peers: &'static [u32],
    put: &'static [u32],
    error: KeysError,
}

fn rows() -> Vec<Row> {
    let valid = || line(11) + &line(12);
    let row = |name, text, error| Row {
        name,
        text,
        mode: 0o600,
        peers: &PEERS,
        put: &PUT,
        error,
    };
    let ring = |name, text, error| row(name, text, KeysError::Ring(error));
    let malformed = |name, key: String| {
        let text = format!("{}12={key}\n", line(11));
        row(name, text, KeysError::Malformed { principal: 12 })
    };
    vec![
        Row {
            mode: 0o640,
            ..row(
                "a key file with group access",
                valid(),
                KeysError::File(FileError::Mode),
            )
        },
        Row {
            mode: 0o604,
            ..row(
                "a key file with other access",
                valid(),
                KeysError::File(FileError::Mode),
            )
        },
        row(
            "a line with no `=`",
            valid() + &digits(13) + "\n",
            KeysError::Line(3),
        ),
        row(
            "a line with no principal number",
            format!("{}twelve={}\n", line(11), digits(12)),
            KeysError::Line(2),
        ),
        row(
            "an empty line",
            format!("{}\n{}", line(11), line(12)),
            KeysError::Line(2),
        ),
        malformed("a key one digit short", digits(12)[1..].to_owned()),
        malformed("a key one digit long", digits(12) + "0"),
        malformed(
            "a key with a first digit outside hexadecimal",
            format!("g{}", &digits(12)[1..]),
        ),
        malformed(
            "a key with a last digit outside hexadecimal",
            format!("{}g", &digits(12)[..63]),
        ),
        malformed("a key behind a sign", format!("+{}", &digits(12)[1..])),
        malformed(
            "a key that holds a `=`",
            format!("{}={}", &digits(12)[..31], &digits(12)[32..]),
        ),
        malformed("no key", String::new()),
        row(
            "a principal behind a space",
            format!("{} 12={}\n", line(11), digits(12)),
            KeysError::Line(2),
        ),
        row(
            "a principal ahead of a space",
            format!("{}12 ={}\n", line(11), digits(12)),
            KeysError::Line(2),
        ),
        row(
            "a key behind which a carriage return ends the file",
            format!("{}12={}\r", line(11), digits(12)),
            KeysError::Malformed { principal: 12 },
        ),
        row(
            "a malformed key of a principal outside the configuration",
            valid() + &format!("13={}\n", &digits(13)[1..]),
            KeysError::Line(3),
        ),
        ring(
            "a repeated principal",
            valid() + &line(11),
            KeyError::Duplicate { principal: 11 },
        ),
        ring(
            "a key two principals share",
            format!("{}12={}\n", line(11), digits(11)),
            KeyError::Shared {
                first: 11,
                second: 12,
            },
        ),
        ring(
            "a missing principal",
            line(11),
            KeyError::Missing { principal: 12 },
        ),
        ring(
            "an empty file",
            String::new(),
            KeyError::Missing { principal: 11 },
        ),
        ring(
            "a principal outside the configuration",
            valid() + &line(13),
            KeyError::Unknown { principal: 13 },
        ),
        Row {
            peers: &[11, 12, 11],
            ..ring(
                "a principal configured as two peers",
                valid(),
                KeyError::Duplicate { principal: 11 },
            )
        },
        Row {
            put: &[13],
            ..row(
                "a put entry that names no client",
                valid(),
                KeysError::Put(KeyError::Unknown { principal: 13 }),
            )
        },
        Row {
            put: &[12, 12],
            ..row(
                "a put entry that names a client twice",
                valid(),
                KeysError::Put(KeyError::Duplicate { principal: 12 }),
            )
        },
    ]
}

type Load = fn(&Path, &[u32], &[u32]) -> Result<PrincipalKeys, KeysError>;

/// Loads each row's key file through `load` and requires the row's refusal, a refusal that shows no key of the
/// file, in its own form and in its operator's line, and a directory that holds the file alone, as written.
fn refuses_each_row(load: Load) {
    let scratch = Scratch::new("owner-keys");
    for row in rows() {
        let path = scratch.file("owner.keys", row.text.as_bytes(), row.mode);
        let written = scratch.entries();
        let loaded = load(&path, row.peers, row.put);
        assert!(
            matches!(&loaded, Err(error) if *error == row.error),
            "{}: loaded {loaded:?}, expected the refusal {:?}",
            row.name,
            row.error
        );
        let shown = format!("{loaded:?}\n{}", row.error);
        // What each line of the row wrote behind its principal, whole keys and malformed ones alike.
        let texts = (row.text.lines())
            .map(|line| line.split_once('=').map_or(line, |(_, key)| key))
            .filter(|key| !key.is_empty());
        for key in texts {
            assert!(!shown.contains(key), "{}: {shown}", row.name);
        }
        assert_eq!(scratch.entries(), written, "{}", row.name);
        fs::remove_file(&path).unwrap();
    }
}

#[test]
fn each_refusal_names_its_principal_or_line_holds_no_key_text_and_writes_nothing() {
    refuses_each_row(PrincipalKeys::load);
}

/// The line a refusal prints for its operator says what to change: the line of the key file, the principal
/// whose key or whose client is at fault, or the configuration's `put` key. The words of each row are written
/// here from the key file's format, a principal's number and 64 hexadecimal digits, and from the rules of the
/// ring and of the grant. No line holds the compiler's form of a refusal, whose members stand in parentheses
/// or braces.
#[test]
fn each_refusal_s_line_says_which_line_principal_or_key_its_operator_changes() {
    let (ring, put) = (KeysError::Ring, KeysError::Put);
    let rows: [(KeysError, &[&str]); 9] = [
        (KeysError::File(FileError::Mode), &["mode 0600"]),
        (
            KeysError::Line(3),
            &["line 3 of the key file", "64 hexadecimal digits"],
        ),
        (
            KeysError::Malformed { principal: 12 },
            &["the key of principal 12", "64 hexadecimal digits"],
        ),
        (
            ring(KeyError::Missing { principal: 12 }),
            &["principal 12 has no key in the key file"],
        ),
        (
            ring(KeyError::Unknown { principal: 13 }),
            &["a key of principal 13", "no client of the configuration"],
        ),
        (
            ring(KeyError::Duplicate { principal: 11 }),
            &["principal 11 has two keys", "two clients"],
        ),
        (
            ring(KeyError::Shared {
                first: 11,
                second: 12,
            }),
            &["principals 11 and 12 share one key"],
        ),
        (
            put(KeyError::Unknown { principal: 13 }),
            &["`put` names principal 13", "no client of the configuration"],
        ),
        (
            put(KeyError::Duplicate { principal: 12 }),
            &["`put` names principal 12 more than once"],
        ),
    ];
    for (refusal, phrases) in rows {
        let line = refusal.to_string();
        for phrase in phrases {
            assert!(
                line.contains(phrase),
                "{refusal:?}: {line:?} lacks {phrase:?}"
            );
        }
        assert!(!line.contains(['(', '{']), "{refusal:?}: {line:?}");
    }
}

/// Control for `each_refusal_names_its_principal_or_line_holds_no_key_text_and_writes_nothing`. The planted
/// loader never looks at the mode: it reads the file's bytes whatever access the file grants and loads them from
/// a private copy, so it reads a key file with group access, and the table fails at its first row, the key file
/// with group access.
#[test]
#[should_panic(expected = "a key file with group access: loaded Ok")]
fn negative_control_a_loader_that_reads_a_key_file_with_group_access_fails_the_table() {
    refuses_each_row(|path, peers, put| {
        let copy = path.with_extension("copy");
        let mut private = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&copy)
            .unwrap();
        private.write_all(&fs::read(path).unwrap()).unwrap();
        PrincipalKeys::load(&copy, peers, put)
    });
}

#[test]
fn a_valid_key_file_loads_into_the_view_an_owners_start_accepts() {
    let scratch = Scratch::new("owner-keys");
    // Lines in another order than the peers', one key in capitals, one principal spelled with a leading zero,
    // and no line feed behind the last.
    let text = format!("012={}\n11={}", digits(12).to_uppercase(), digits(11));
    let path = scratch.file("owner.keys", text.as_bytes(), 0o600);
    let keys = PrincipalKeys::load(&path, &PEERS, &PUT).unwrap();
    keys.with_view(|view| {
        // The key epoch is 1, stated here apart from the constant the loader reads.
        assert_eq!(
            (view.principals, view.put, view.epoch),
            (&PEERS[..], &PUT[..], 1)
        );
        let held: Vec<(u32, &[u8])> = view
            .entries
            .iter()
            .map(|entry| (entry.principal, entry.key))
            .collect();
        assert_eq!(held, [(12, &key_of(12)[..]), (11, &key_of(11)[..])]);
        // The ring's load takes the view over a budget of exactly its charge, outside any engine.
        let mut budget = EngineBudget::new(KeyRing::charge(PEERS.len()));
        let ring = KeyRing::load(view.principals, view.entries, view.epoch, &mut budget).unwrap();
        assert_eq!((ring.peers(), ring.epoch()), (2, 1));
        assert_eq!(ring.principal(ring.peer_of(12).unwrap()), Some(12));
    });
    // The peers keep the configuration's order, whatever the order of their numbers: peer 0 is principal 12.
    let descending = PrincipalKeys::load(&path, &[12, 11], &PUT).unwrap();
    descending.with_view(|view| {
        assert_eq!(view.principals, [12, 11]);
        let mut budget = EngineBudget::new(KeyRing::charge(2));
        let ring = KeyRing::load(view.principals, view.entries, view.epoch, &mut budget).unwrap();
        assert_eq!(
            [ring.principal(PeerId(0)), ring.principal(PeerId(1))],
            [Some(12), Some(11)]
        );
    });
    // `Debug` shows the principals and no key.
    let shown = format!("{keys:?}");
    assert!(shown.contains("[11, 12]"), "{shown}");
    for principal in PEERS {
        let key = key_of(principal);
        assert!(
            !shown.contains(&digits(principal)) && !shown.contains(&format!("{key:?}")),
            "{shown}"
        );
    }
    // An empty grant loads.
    assert!(PrincipalKeys::load(&path, &PEERS, &[]).is_ok());
}

/// One key file of the bound holds the keys of the most clients a configuration names, whatever their
/// principals: 862 lines of 76 bytes, each a ten-digit principal, its key and a line feed, are 65,512 bytes and
/// load, and one more such line passes the bound of 65,536, with its line feed and without.
#[test]
fn a_key_file_of_the_most_clients_a_configuration_names_loads() {
    let line = |principal: &u32| {
        // The principal's four bytes, eight times: a key of the principal alone.
        let key: String = (principal.to_be_bytes().iter().cycle().take(KEY_LEN))
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("{principal}={key}\n")
    };
    let mut principals: Vec<u32> = (0..862).map(|at| u32::MAX - at).collect();
    assert_eq!(principals.len(), usize::from(CLIENTS_MAX));
    let text: String = principals.iter().map(line).collect();
    assert_eq!(text.len(), 862 * 76);
    let scratch = Scratch::new("owner-keys");
    let path = scratch.file("owner.keys", text.as_bytes(), 0o600);
    let keys = PrincipalKeys::load(&path, &principals, &principals[..1]).unwrap();
    keys.with_view(|view| {
        assert_eq!((view.principals.len(), view.entries.len()), (862, 862));
        let last = &view.entries[861];
        assert_eq!(last.principal, u32::MAX - 861);
        assert_eq!(last.key[..4], last.principal.to_be_bytes());
    });
    principals.push(u32::MAX - 862);
    let more = text + &line(&principals[862]);
    assert_eq!(FILE_BYTES, 65_536);
    for (name, bytes) in [("more.keys", &more[..]), ("cut.keys", more.trim_end())] {
        assert!(bytes.len() > 65_536, "{name}");
        let path = scratch.file(name, bytes.as_bytes(), 0o600);
        let loaded = PrincipalKeys::load(&path, &principals, &[]).map(drop);
        assert_eq!(loaded, Err(KeysError::File(FileError::Size)), "{name}");
    }
}

/// The key file is read under the configuration file's rules: a relative path, a link and a directory that its
/// group can write are refused as the configuration's are.
#[test]
fn a_key_file_is_read_under_the_configuration_files_rules() {
    let scratch = Scratch::new("owner-keys");
    let path = scratch.file("owner.keys", (line(11) + &line(12)).as_bytes(), 0o600);
    let load = |path: &Path| PrincipalKeys::load(path, &PEERS, &PUT).map(drop);
    assert!(load(&path).is_ok());
    let relative = load(Path::new("owner.keys"));
    assert!(
        matches!(relative, Err(KeysError::File(FileError::Relative))),
        "{relative:?}"
    );
    let link = scratch.path("link.keys");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let linked = load(&link);
    assert!(
        matches!(linked, Err(KeysError::File(FileError::Link))),
        "{linked:?}"
    );
    let open = scratch.path("open");
    // The mode is the case's and not the umask's: a parent the group can write fails the premise.
    fs::DirBuilder::new().mode(0o700).create(&open).unwrap();
    let under = open.join("owner.keys");
    fs::copy(&path, &under).unwrap();
    assert!(load(&under).is_ok(), "the premise");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o770)).unwrap();
    assert_eq!(load(&under), Err(KeysError::File(FileError::Above(open))));
}

/// Each line is judged by itself, from the file's bytes: a malformed key names its principal where the
/// configuration holds that principal, bytes that are no text among the malformed, and its line number otherwise.
#[test]
fn a_line_that_is_no_text_names_its_principal_only_where_the_configuration_holds_it() {
    let scratch = Scratch::new("owner-keys");
    let first = line(11).into_bytes();
    let cases: [(&str, &[u8], KeysError); 5] = [
        (
            "a configured principal's key",
            b"12=\xff\xfe\n",
            KeysError::Malformed { principal: 12 },
        ),
        (
            "an unconfigured principal's key",
            b"13=\xff\xfe\n",
            KeysError::Line(2),
        ),
        ("a principal", b"1\xff2=00\n", KeysError::Line(2)),
        ("a line with no `=`", b"\xff\xfe\n", KeysError::Line(2)),
        (
            "a carriage return inside a key",
            b"12=0\r0\n",
            KeysError::Malformed { principal: 12 },
        ),
    ];
    for (name, second, error) in cases {
        let path = scratch.file("owner.keys", &[&first[..], second].concat(), 0o600);
        let loaded = PrincipalKeys::load(&path, &PEERS, &PUT);
        assert!(
            matches!(&loaded, Err(refusal) if *refusal == error),
            "{name}: {loaded:?}"
        );
        fs::remove_file(&path).unwrap();
    }
    // A carriage return ahead of a line feed is no part of a line, as in a text's lines.
    let returns = (line(11) + &line(12)).replace('\n', "\r\n");
    let path = scratch.file("owner.keys", returns.as_bytes(), 0o600);
    assert!(PrincipalKeys::load(&path, &PEERS, &PUT).is_ok());
}
