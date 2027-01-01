//! The read-only words `sealed` and `report`, run as the built program over the sealed fixtures of the two
//! operator contracts, `failover/report/status_contract.json` and `failover/report/contract.json` in `kestrike`.
//!
//! Every run goes through [`run_with`], which holds the scratch directory, the state directory below it
//! included, to what it held ahead of the run: the same entries with their mode, their modification time and
//! their bytes, and each directory's own time, which an entry made and removed inside the run would move.
//! An expected value is the contract's own view of a fixture, or a line written out here.

use std::ffi::OsStr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use kestrike_reconciler::state::LockedState;

use super::*;

const STATUS_CONTRACT: &str =
    include_str!("../../../kestrike/src/failover/report/status_contract.json");
const REPORT_CONTRACT: &str = include_str!("../../../kestrike/src/failover/report/contract.json");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// The bytes of the member `bytes` of a contract's case or refusal.
fn sealed_bytes(fixture: &Value) -> Vec<u8> {
    unhex(fixture["bytes"].as_str().unwrap())
}

/// One entry below a scratch directory: its path from there, its mode, its modification time and, for a
/// regular file, its bytes.
pub(super) type Entry = (PathBuf, u32, SystemTime, Option<Vec<u8>>);

fn held_below(root: &Path, dir: &Path, found: &mut Vec<Entry>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        let bytes = meta.is_file().then(|| fs::read(&path).unwrap());
        let name = path.strip_prefix(root).unwrap().to_owned();
        found.push((name, meta.mode(), meta.modified().unwrap(), bytes));
        if meta.is_dir() {
            held_below(root, &path, found);
        }
    }
}

/// What the scratch directory holds at every depth, sorted by path, and the directory's own modification time.
pub(super) fn held(scratch: &Scratch) -> (Vec<Entry>, SystemTime) {
    let mut found = Vec::new();
    held_below(scratch.path(), scratch.path(), &mut found);
    found.sort();
    let touched = fs::metadata(scratch.path()).unwrap().modified().unwrap();
    (found, touched)
}

/// Sets the modification time of each entry below the scratch directory, and then the directory's own, to a
/// fixed past value, so a write behind the call moves a time whatever the clock's step, and returns what the
/// directory then holds ([`held`]).
pub(super) fn held_in_the_past(scratch: &Scratch) -> (Vec<Entry>, SystemTime) {
    let past = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for (name, ..) in held(scratch).0 {
        let entry = fs::File::open(scratch.path().join(name)).unwrap();
        entry.set_modified(past).unwrap();
    }
    let root = fs::File::open(scratch.path()).unwrap();
    root.set_modified(past).unwrap();
    let before = held(scratch);
    assert_eq!(before.1, past);
    before
}

/// One run of the built program with `args`, its standard output sent to `stdout`. Ahead of the run the helper
/// sets the modification time of each entry below the scratch directory, and then the directory's own, to a
/// fixed past value ([`held_in_the_past`]), so a write inside the run moves a time whatever the clock's step.
fn run_into(scratch: &Scratch, args: &[&OsStr], stdout: Stdio) -> Output {
    run_with(scratch, args, stdout, |_| {})
}

/// [`run_into`] for a program that `prepare` changes ahead of its start.
fn run_with(
    scratch: &Scratch,
    args: &[&OsStr],
    stdout: Stdio,
    prepare: impl FnOnce(&mut Command),
) -> Output {
    let before = held_in_the_past(scratch);
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-reconciler"));
    command.args(args).stdout(stdout);
    prepare(&mut command);
    let output = command.output().unwrap();
    assert!(
        held(scratch) == before,
        "{args:?}: the run changed the scratch directory"
    );
    output
}

fn run(scratch: &Scratch, args: &[&OsStr]) -> Output {
    run_into(scratch, args, Stdio::piped())
}

/// What a run ended with: its exit code, its standard output and its standard error.
fn ended(output: &Output) -> (Option<i32>, String, String) {
    let printed = String::from_utf8(output.stdout.clone()).unwrap();
    (output.status.code(), printed, stderr(output))
}

/// Writes `bytes` at `path` with the permission bits `mode`, whatever the process's umask.
fn write_with_mode(path: &Path, bytes: &[u8], mode: u32) {
    use std::io::Write;
    let _ = fs::remove_file(path);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap();
    file.set_permissions(fs::Permissions::from_mode(mode))
        .unwrap();
    file.write_all(bytes).unwrap();
}

/// Puts into the state directory at `state`, where it holds no watermark, what a service keeps beside the seal
/// and what its next start would sweep: a watermark that holds marks, and an empty staging entry
/// `watermark.tmp`, which a start removes. Every run goes through [`run_with`], so a word that wrote the one
/// or swept the other fails its case.
fn beside_the_seal(state: &Path) {
    let watermark = state.join("watermark");
    if !watermark.exists() {
        write_with_mode(&watermark, MARKED, 0o600);
        stage(state, b"");
    }
}

/// A refused command line: exit 2, nothing on standard output, `line` first on standard error and behind it the
/// usage, which names the word by `usage`, its own line of the usage.
fn assert_refused_line(output: &Output, line: &str, usage: &str, case: &str) {
    let (code, printed, errors) = ended(output);
    assert_eq!((code, printed.as_str()), (Some(2), ""), "{case}: {errors}");
    let opening =
        format!("kestrike-reconciler: {line}\nusage: kestrike-reconciler init --config <file>\n");
    assert!(errors.starts_with(&opening), "{case}: {errors}");
    assert!(
        errors.contains(&format!("\n       kestrike-reconciler {usage}\n")),
        "{case}: {errors}"
    );
}

/// The line of a report that standard output refused on a device that takes no byte.
const FULL: &str = "kestrike-reconciler: standard output: No space left on device (os error 28)\n";

mod sealed {
    use super::*;

    /// The word's own line of the usage.
    const USAGE: &str = "sealed --config <file> [--field <name>]";
    const EXPECTED: &str =
        "expected `--config <file>` and an optional `--field <name>` after sealed";
    const STAMP_LINES: [(&str, &str); 5] = [
        ("sealed_at_us", "1750000000000000\n"),
        ("sequence", "1\n"),
        ("writer.boot", "\"3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c\"\n"),
        ("writer.host", "723685415333072913\n"),
        (
            "writer",
            "{\"boot\":\"3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c\",\"host\":723685415333072913}\n",
        ),
    ];

    fn contract() -> Value {
        serde_json::from_str(STATUS_CONTRACT).unwrap()
    }

    /// A configuration of zone 1 whose writer is the writer of the contract's cases and whose status key file
    /// holds the contract's reconciler key.
    fn configured(scratch: &Scratch, contract: &Value) -> PathBuf {
        let writer = &contract["cases"]["one-zone"]["view"]["writer"]["host"];
        assert_eq!(writer, &json!(723_685_415_333_072_913_u64));
        let config = scratch.config(|config| config["writer"] = writer.clone());
        let key = contract["key"].as_str().unwrap();
        scratch.write("status.key", &format!("{key}\n"));
        config
    }

    /// Puts `bytes` at `status.sealed` of the configured state directory with the permission bits `mode`, and
    /// makes the directory, mode 0700, where it is absent.
    fn publish(scratch: &Scratch, bytes: &[u8], mode: u32) {
        let state = scratch.path().join("state");
        if !state.exists() {
            fs::create_dir(&state).unwrap();
        }
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        beside_the_seal(&state);
        write_with_mode(&state.join("status.sealed"), bytes, mode);
    }

    fn sealed(scratch: &Scratch, config: &Path, tail: &[&str]) -> Output {
        let mut args: Vec<&OsStr> =
            vec!["sealed".as_ref(), "--config".as_ref(), config.as_os_str()];
        args.extend(tail.iter().map(OsStr::new));
        run(scratch, &args)
    }

    /// The member of `part`, a zone's view, that the contract names `name`: a member below a gauge that reads
    /// `null` is `null`.
    fn member<'a>(part: &'a Value, name: &str) -> &'a Value {
        let path = name.strip_prefix("zones.").unwrap();
        path.split('.').fold(part, |at, key| match at {
            Value::Null => at,
            _ => at
                .get(key)
                .unwrap_or_else(|| panic!("the view holds no {name}")),
        })
    }

    /// Over each sealed case of the contract that holds a part of zone 1, the word prints that part as the
    /// contract's view gives it, on standard output alone, and ends 0.
    #[test]
    fn sealed_prints_the_part_of_the_configuration_s_zone_as_the_contract_s_view_gives_it() {
        let scratch = Scratch::new("sealed-parts");
        let contract = contract();
        let config = configured(&scratch, &contract);
        for name in ["one-zone", "held-raised", "two-zones"] {
            let case = &contract["cases"][name];
            publish(&scratch, &sealed_bytes(case), 0o600);
            let (code, printed, errors) = ended(&sealed(&scratch, &config, &[]));
            assert_eq!((code, errors.as_str()), (Some(0), ""), "{name}");
            assert!(printed.ends_with('\n'), "{name}: {printed:?}");
            let part: Value = serde_json::from_str(&printed).unwrap();
            assert_eq!(part, case["view"]["zones"][0], "{name}");
        }
    }

    /// `--field` prints the one member the name gives, on one line: a label as a JSON string, and a member below
    /// a gauge that reads `null` as `null`.
    #[test]
    fn a_named_field_prints_that_member_s_json_on_one_line() {
        let scratch = Scratch::new("sealed-field");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let rows = [
            ("held-raised", "zones.gate.state", "\"held\"\n"),
            ("one-zone", "zones.census.used", "null\n"),
            ("one-zone", "zones.tick", "77\n"),
        ];
        for (name, field, line) in rows {
            publish(&scratch, &sealed_bytes(&contract["cases"][name]), 0o600);
            let output = sealed(&scratch, &config, &["--field", field]);
            assert_eq!(
                ended(&output),
                (Some(0), line.to_owned(), String::new()),
                "{name} {field}"
            );
        }
    }

    /// Each field the contract names under `zones.`, but those below `zones.rows`, is a name `--field` takes: the
    /// run ends 0 and prints, on one line, the member the contract's view of `one-zone` holds there.
    #[test]
    fn each_field_the_contract_names_outside_the_rows_is_taken() {
        let scratch = Scratch::new("sealed-fields");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let case = &contract["cases"]["one-zone"];
        publish(&scratch, &sealed_bytes(case), 0o600);
        let part = &case["view"]["zones"][0];
        let names: Vec<&str> = (contract["fields"].as_array().unwrap().iter())
            .map(|name| name.as_str().unwrap())
            .filter(|name| name.starts_with("zones.") && !name.starts_with("zones.rows."))
            .collect();
        assert_eq!(names.len(), 189, "{names:?}");
        for name in names {
            let (code, printed, errors) = ended(&sealed(&scratch, &config, &["--field", name]));
            assert_eq!((code, errors.as_str()), (Some(0), ""), "{name}");
            assert_eq!(printed.matches('\n').count(), 1, "{name}: {printed:?}");
            assert!(printed.ends_with('\n'), "{name}: {printed:?}");
            let printed: Value = serde_json::from_str(&printed).unwrap();
            assert_eq!(&printed, member(part, name), "{name}");
        }
    }

    /// Each of the five names the contract holds outside `zones.` is a name `--field` takes: the run ends 0
    /// and prints, on one line, the member that the contract's view of the sealed case holds there, the
    /// writer's boot as hexadecimal digits in a JSON string. Over a status that holds no part of the
    /// configuration's zone each of the five ends 1 on the line of such a status, as a name under `zones.`
    /// does.
    #[test]
    fn each_name_of_the_seal_s_stamp_prints_that_member_of_the_accepted_status() {
        let scratch = Scratch::new("sealed-stamp");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let names: Vec<&str> = (contract["fields"].as_array().unwrap().iter())
            .map(|name| name.as_str().unwrap())
            .filter(|name| *name != "zones" && !name.starts_with("zones."))
            .collect();
        let stamp = [
            "sealed_at_us",
            "sequence",
            "writer",
            "writer.boot",
            "writer.host",
        ];
        assert_eq!(names, stamp);
        for case in ["one-zone", "held-raised", "two-zones"] {
            let view = &contract["cases"][case]["view"];
            publish(&scratch, &sealed_bytes(&contract["cases"][case]), 0o600);
            document(&scratch, &observing(&view["zones"][0]));
            for name in stamp {
                let (code, printed, errors) = ended(&sealed(&scratch, &config, &["--field", name]));
                assert_eq!((code, errors.as_str()), (Some(0), ""), "{case} {name}");
                assert_eq!(
                    printed.matches('\n').count(),
                    1,
                    "{case} {name}: {printed:?}"
                );
                assert!(printed.ends_with('\n'), "{case} {name}: {printed:?}");
                let printed: Value = serde_json::from_str(&printed).unwrap();
                let member = name.split('.').fold(view, |at, key| &at[key]);
                assert!(!member.is_null(), "{case} {name}");
                assert_eq!(&printed, member, "{case} {name}");
            }
        }
        for (name, line) in STAMP_LINES {
            let output = sealed(&scratch, &config, &["--field", name]);
            assert_eq!(
                ended(&output),
                (Some(0), line.to_owned(), String::new()),
                "{name}"
            );
        }
        publish(&scratch, &sealed_bytes(&contract["cases"]["empty"]), 0o600);
        let partless =
            "kestrike-reconciler: the state directory's status.sealed holds no part of zone 1\n";
        for name in stamp {
            let output = sealed(&scratch, &config, &["--field", name]);
            assert_eq!(
                ended(&output),
                (Some(1), String::new(), partless.to_owned()),
                "{name}"
            );
        }
    }

    /// Behind a seal and ahead of the first document, as a first publish stands between its two renames, each
    /// name of the stamp and a field of the part print the seal's member at exit 0: the word requires no
    /// `status.json` beside the seal and makes none. The case does not hold that the word attempts no read of
    /// one.
    #[test]
    fn the_stamp_s_names_print_behind_a_seal_that_no_document_stands_beside() {
        let scratch = Scratch::new("sealed-stamp-alone");
        let contract = contract();
        let config = configured(&scratch, &contract);
        publish(
            &scratch,
            &sealed_bytes(&contract["cases"]["one-zone"]),
            0o600,
        );
        let document = scratch.path().join("state").join("status.json");
        assert!(!document.exists());
        for (name, line) in STAMP_LINES {
            let output = sealed(&scratch, &config, &["--field", name]);
            assert_eq!(
                ended(&output),
                (Some(0), line.to_owned(), String::new()),
                "{name}"
            );
        }
        let tick = &contract["cases"]["one-zone"]["view"]["zones"][0]["tick"];
        let output = sealed(&scratch, &config, &["--field", "zones.tick"]);
        assert_eq!(
            ended(&output),
            (Some(0), format!("{tick}\n"), String::new())
        );
        assert!(!document.exists());
    }

    /// Two statuses of one writer and one boot, sealed 564 days apart, hold the same part. The word prints
    /// the same field for both and tells the old seal from the fresh one by the stamp it prints:
    /// `sealed_at_us` and `sequence` are those of the seal that stands in the state directory, under one
    /// `writer.boot` and the configuration's `writer.host`.
    #[test]
    fn an_old_seal_is_told_from_a_fresh_one_by_the_stamp_the_word_prints() {
        use kestrike::failover::report::status::{StatusWriter, ZonePart};

        let scratch = Scratch::new("sealed-age");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let writer = Host::new(723_685_415_333_072_913).unwrap();
        let reconciler_key: [u8; 32] = unhex(contract["key"].as_str().unwrap()).try_into().unwrap();
        let period = std::num::NonZeroU64::new(10_000_000).unwrap();
        let mut sealer =
            StatusWriter::new(writer, StatusKey::derive(&reconciler_key), period).unwrap();
        let part = ZonePart {
            tick: 41,
            ..ZonePart::blank(Zone(1))
        };
        let (old, fresh) = (1_750_000_000_000_001_u64, 1_798_729_600_000_002_u64);
        let mut boots = Vec::new();
        for (sealed_at_us, elapsed_us, sequence) in [(old, 0, 1), (fresh, 10_000_000, 2)] {
            let bytes = sealer
                .seal(core::slice::from_ref(&part), sealed_at_us, elapsed_us)
                .unwrap();
            publish(&scratch, &bytes, 0o600);
            document(&scratch, &observing(&json!({ "tick": 42 })));
            let field = |name: &str| ended(&sealed(&scratch, &config, &["--field", name]));
            let printed = |text: String| (Some(0), text, String::new());
            assert_eq!(field("zones.tick"), printed("41\n".to_owned()));
            assert_eq!(field("sealed_at_us"), printed(format!("{sealed_at_us}\n")));
            assert_eq!(field("sequence"), printed(format!("{sequence}\n")));
            assert_eq!(
                field("writer.host"),
                printed("723685415333072913\n".to_owned())
            );
            let (magic, schema, host) = (4, 2, 8);
            let boot = &bytes[magic + schema + host..][..16];
            assert!(
                boot.iter().ne(boot.iter().rev()),
                "the boot {boot:02x?} reads the same in both byte orders"
            );
            let digits: String = boot.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(field("writer.boot"), printed(format!("\"{digits}\"\n")));
            assert_eq!(
                field("writer"),
                printed(format!(
                    "{{\"boot\":\"{digits}\",\"host\":723685415333072913}}\n"
                ))
            );
            boots.push(digits);
        }
        assert_eq!(boots[0], boots[1]);
    }

    /// The word ends 1, with nothing on standard output and one line on standard error, where the state
    /// directory holds no `status.sealed`, where the file is no private file, where the reader refuses its bytes
    /// and where the accepted status holds no part of the configuration's zone.
    #[test]
    fn sealed_ends_1_for_an_absent_an_unread_and_a_refused_status_and_for_one_with_no_part_of_the_zone()
     {
        let scratch = Scratch::new("sealed-refused");
        let contract = contract();
        let whole = sealed_bytes(&contract["cases"]["one-zone"]);
        let mut changed = whole.clone();
        changed[60] ^= 1;
        let refusal = |name: &str| sealed_bytes(&contract["refusals"][name]);
        let unverified = |error: &str| {
            format!(
                "the state directory's status.sealed does not verify as a status of this run's writer ({error})"
            )
        };
        let absent = "the state directory holds no status.sealed".to_owned();
        let shared = "the state directory's status.sealed could not be read (a key file must belong to this \
                      process's user and grant no group or other permission)";
        let fixture_key = fixture::STATUS_KEY;
        // Each row: the case, the file's bytes and mode where the directory holds one, the status key file's
        // text where it is not the contract's, the writer where it is not the contract's, and the line.
        type Row<'a> = (
            &'a str,
            Option<(Vec<u8>, u32)>,
            Option<&'a str>,
            Option<u64>,
            String,
        );
        let rows: [Row; 9] = [
            ("no state directory", None, None, None, absent.clone()),
            ("no file", None, None, None, absent),
            (
                "another key",
                Some((whole.clone(), 0o600)),
                Some(fixture_key),
                None,
                unverified("Tag"),
            ),
            (
                "another writer",
                Some((whole.clone(), 0o600)),
                None,
                Some(900),
                unverified("Writer"),
            ),
            (
                "one changed byte",
                Some((changed, 0o600)),
                None,
                None,
                unverified("Tag"),
            ),
            (
                "forged-tag",
                Some((refusal("forged-tag"), 0o600)),
                None,
                None,
                unverified("Tag"),
            ),
            (
                "schema-10",
                Some((refusal("schema-10"), 0o600)),
                None,
                None,
                unverified("Schema { found: 10 }"),
            ),
            (
                "a file its group can read",
                Some((whole, 0o640)),
                None,
                None,
                shared.to_owned(),
            ),
            (
                "empty",
                Some((sealed_bytes(&contract["cases"]["empty"]), 0o600)),
                None,
                None,
                "the state directory's status.sealed holds no part of zone 1".to_owned(),
            ),
        ];
        for (case, file, key, writer, line) in rows {
            let mut config = configured(&scratch, &contract);
            if let Some(key) = key {
                scratch.write("status.key", key);
            }
            if let Some(writer) = writer {
                config = scratch.config(|config| config["writer"] = json!(writer));
                let key = contract["key"].as_str().unwrap();
                scratch.write("status.key", &format!("{key}\n"));
            }
            match file {
                Some((bytes, mode)) => publish(&scratch, &bytes, mode),
                None if case == "no file" => {
                    let state = scratch.path().join("state");
                    fs::create_dir(&state).unwrap();
                    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
                    beside_the_seal(&state);
                }
                None => {}
            }
            let output = sealed(&scratch, &config, &[]);
            assert_eq!(
                ended(&output),
                (
                    Some(1),
                    String::new(),
                    format!("kestrike-reconciler: {line}\n")
                ),
                "{case}"
            );
        }
    }

    /// The word judges its command line ahead of any read: with no configuration, an unknown field, `--field`
    /// twice or a further word it ends 2 with the usage, also where the configuration it names does not exist.
    /// A configuration the loader refuses ends 2 on the line `verdict` prints for it, and no usage.
    #[test]
    fn sealed_ends_2_for_a_refused_command_line_and_for_a_refused_configuration() {
        let scratch = Scratch::new("sealed-command-line");
        let contract = contract();
        let config = configured(&scratch, &contract);
        publish(
            &scratch,
            &sealed_bytes(&contract["cases"]["one-zone"]),
            0o600,
        );
        assert_refused_line(
            &run(&scratch, &["sealed".as_ref()]),
            EXPECTED,
            USAGE,
            "no configuration",
        );
        let absent = Path::new("/nonexistent/config.json");
        let tails: [&[&str]; 4] = [
            &["--field"],
            &["--field", "zones.tick", "--field", "zones.zone"],
            &["zones.tick"],
            &["--field", "zones.tick", "zones.zone"],
        ];
        for tail in tails {
            for config in [config.as_path(), absent] {
                let output = sealed(&scratch, config, tail);
                assert_refused_line(&output, EXPECTED, USAGE, &format!("{tail:?}"));
            }
        }
        let unknown = [
            "zones.nope",
            "zones",
            "zones.",
            "tick",
            "sealed_at",
            "sealed_at_us.",
            "writer.boot.hex",
            "writer.zone",
            "zones.sequence",
            "zones.writer",
            "zones.rows.shard",
            "zones.rows.0",
            "zones.census.used.limit",
            "zones.stale_oldest_us.used",
            "zones.gate.state.",
        ];
        for name in unknown {
            let line = format!(
                "`--field` names no field of a sealed status: {name:?}; a field reads `zones.<path>` as the \
                 status contract names it, with no name below `zones.rows`, or is one of `sealed_at_us`, \
                 `sequence`, `writer`, `writer.boot` and `writer.host`"
            );
            for config in [config.as_path(), absent] {
                let output = sealed(&scratch, config, &["--field", name]);
                assert_refused_line(&output, &line, USAGE, name);
            }
        }
        let missing = format!(
            "kestrike-reconciler: {}: configuration file: No such file or directory (os error 2)\n",
            absent.display()
        );
        let output = sealed(&scratch, absent, &["--field", "zones.tick"]);
        assert_eq!(
            ended(&output),
            (Some(2), String::new(), missing),
            "an absent configuration"
        );
        let refused = scratch.config(|config| config["tick_us"] = json!(0));
        let line = format!(
            "kestrike-reconciler: {}: zone configuration refused: Zero(TickUs): `tick_us` must be above 0\n",
            refused.display()
        );
        let output = sealed(&scratch, &refused, &[]);
        assert_eq!(
            ended(&output),
            (Some(2), String::new(), line),
            "a refused configuration"
        );
    }

    /// Writes `document` at `status.json` of the configured state directory, as a publish leaves it there.
    fn document(scratch: &Scratch, document: &Value) {
        let path = scratch.path().join("state").join("status.json");
        write_with_mode(&path, document.to_string().as_bytes(), 0o600);
    }

    /// Distinct timestamps let a case detect when `--field sealed_at_us` prints the document's `observed_at_us`.
    const OBSERVED_AT_US: u64 = 1_750_000_000_000_003;

    fn observing(part: &Value) -> Value {
        json!({
            "format": 14,
            "zone": 1,
            "tick": part["tick"],
            "observed_at_us": OBSERVED_AT_US,
            "part": part,
        })
    }

    /// Under a configuration of zone 2, over the contract's status of two zones, the word prints the part of
    /// zone 2, the second part of the contract's view, and `--field zones.zone` prints 2. The two parts carry
    /// one tick and differ in their zone, so a word that printed the first part a status holds prints the part
    /// of zone 1 here.
    #[test]
    fn sealed_under_a_configuration_of_zone_2_prints_that_zone_s_part_of_a_status_of_two_zones() {
        let scratch = Scratch::new("sealed-zone-2");
        let contract = contract();
        let case = &contract["cases"]["two-zones"];
        let config = scratch.config(|config| {
            config["writer"] = case["view"]["writer"]["host"].clone();
            config["zone"] = json!(2);
        });
        let key = contract["key"].as_str().unwrap();
        scratch.write("status.key", &format!("{key}\n"));
        scratch.directory(|directory| {
            directory["zone"] = json!(2);
            for host in directory["hosts"].as_array_mut().unwrap() {
                host["zone"] = json!(2);
            }
        });
        publish(&scratch, &sealed_bytes(case), 0o600);
        let [first, second] = [0, 1].map(|at| &case["view"]["zones"][at]);
        assert_eq!((&first["zone"], &second["zone"]), (&json!(1), &json!(2)));
        let (code, printed, errors) = ended(&sealed(&scratch, &config, &[]));
        assert_eq!((code, errors.as_str()), (Some(0), ""), "{printed}");
        let part: Value = serde_json::from_str(&printed).unwrap();
        assert_eq!(&part, second);
        let output = sealed(&scratch, &config, &["--field", "zones.zone"]);
        assert_eq!(ended(&output), (Some(0), "2\n".to_owned(), String::new()));
    }

    /// Beside a `status.json` that disagrees with `status.sealed`, the word prints the seal's part. The
    /// document holds, as its `part` and at its own top level, a tick and a gate state that the seal does not:
    /// a word that took the part or a field from the document where one stands prints tick 78.
    #[test]
    fn sealed_prints_the_seal_s_part_beside_a_status_json_that_disagrees_with_it() {
        let scratch = Scratch::new("sealed-beside-json");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let case = &contract["cases"]["one-zone"];
        publish(&scratch, &sealed_bytes(case), 0o600);
        let part = &case["view"]["zones"][0];
        assert_eq!(
            (&part["tick"], &part["gate"]["state"]),
            (&json!(77), &json!("halted"))
        );
        let mut other = part.clone();
        other["tick"] = json!(78);
        other["gate"]["state"] = json!("held");
        document(&scratch, &observing(&other));
        let (code, printed, errors) = ended(&sealed(&scratch, &config, &[]));
        assert_eq!((code, errors.as_str()), (Some(0), ""), "{printed}");
        let printed: Value = serde_json::from_str(&printed).unwrap();
        assert_eq!(&printed, part);
        let output = sealed(&scratch, &config, &["--field", "zones.tick"]);
        assert_eq!(ended(&output), (Some(0), "77\n".to_owned(), String::new()));
        for (name, line) in STAMP_LINES {
            let output = sealed(&scratch, &config, &["--field", name]);
            assert_eq!(
                ended(&output),
                (Some(0), line.to_owned(), String::new()),
                "{name}"
            );
        }
    }

    /// A seal that the reader refuses prints no named field: with `--field zones.tick` the word ends 1 with
    /// nothing on standard output and the reader's line, in a directory that holds no `status.json` and beside
    /// one whose `part` holds a tick. A directory that holds that document and no seal ends 1 as one with no
    /// seal. A word that printed the field ahead of the reader's verdict, or took it from the document, prints
    /// a tick in one of the three.
    #[test]
    fn a_refused_seal_prints_no_named_field_also_beside_a_status_json() {
        let scratch = Scratch::new("sealed-refused-field");
        let contract = contract();
        let config = configured(&scratch, &contract);
        let case = &contract["cases"]["one-zone"];
        let mut changed = sealed_bytes(case);
        changed[60] ^= 1;
        publish(&scratch, &changed, 0o600);
        let names = [
            "zones.tick",
            "sealed_at_us",
            "sequence",
            "writer",
            "writer.boot",
            "writer.host",
        ];
        let refused = "kestrike-reconciler: the state directory's status.sealed does not verify as a status of \
                       this run's writer (Tag)\n";
        let ends_on = |line: &str, state: &str| {
            for name in names {
                let output = sealed(&scratch, &config, &["--field", name]);
                assert_eq!(
                    ended(&output),
                    (Some(1), String::new(), line.to_owned()),
                    "{state}: {name}"
                );
            }
        };
        ends_on(refused, "no document");
        let part = case["view"]["zones"][0].clone();
        assert_eq!(part["tick"], json!(77));
        document(&scratch, &observing(&part));
        ends_on(refused, "beside a document");
        fs::remove_file(scratch.path().join("state").join("status.sealed")).unwrap();
        let absent = "kestrike-reconciler: the state directory holds no status.sealed\n";
        ends_on(absent, "a document and no seal");
    }
}

mod report {
    use super::*;

    /// The word's own line of the usage.
    const USAGE: &str = "report --config <file> <report file>";
    const EXPECTED: &str = "expected `--config <file> <report file>` after report";

    fn contract() -> Value {
        serde_json::from_str(REPORT_CONTRACT).unwrap()
    }

    /// The writer host of the contract's cases.
    fn writer(contract: &Value) -> u64 {
        let host = contract["cases"]["owner-serving"]["report"]["writer"]["host"].as_u64();
        assert_eq!(host, Some(72_623_859_790_382_856));
        host.unwrap()
    }

    /// The fixture configuration beside a directory file that lists `host` in the place of the fixture's first
    /// host, with `key` as its report key.
    fn configured(scratch: &Scratch, host: u64, key: &str) -> PathBuf {
        let config = scratch.config(|_| {});
        scratch.directory(|directory| {
            directory["hosts"][0]["host"] = json!(host);
            directory["report_keys"][0] = json!({ "host": host, "key": key });
            directory["request_keys"][0]["host"] = json!(host);
        });
        config
    }

    /// Writes `bytes` as the report file of `scratch`, a file its group and others may read, and returns its
    /// path.
    fn report_file(scratch: &Scratch, bytes: &[u8]) -> PathBuf {
        let path = scratch.path().join("host.report");
        write_with_mode(&path, bytes, 0o644);
        path
    }

    fn report(scratch: &Scratch, config: &Path, file: &Path) -> Output {
        let args: [&OsStr; 4] = [
            "report".as_ref(),
            "--config".as_ref(),
            config.as_os_str(),
            file.as_os_str(),
        ];
        run(scratch, &args)
    }

    /// Over each sealed case of the contract, under a directory that lists the case's writer with the contract's
    /// report key, the word prints the report as the contract's case gives it: the header, the host part and
    /// each entry, on standard output alone, and ends 0.
    #[test]
    fn report_prints_each_sealed_case_as_the_contract_s_report_gives_it() {
        let scratch = Scratch::new("report-cases");
        let contract = contract();
        let key = contract["report_key"].as_str().unwrap();
        let config = configured(&scratch, writer(&contract), key);
        let cases = contract["cases"].as_object().unwrap();
        assert_eq!(cases.len(), 4);
        for (name, case) in cases {
            let file = report_file(&scratch, &sealed_bytes(case));
            let (code, printed, errors) = ended(&report(&scratch, &config, &file));
            assert_eq!((code, errors.as_str()), (Some(0), ""), "{name}");
            assert!(printed.ends_with('\n'), "{name}: {printed:?}");
            let printed: Value = serde_json::from_str(&printed).unwrap();
            assert_eq!(printed, case["report"], "{name}");
        }
    }

    /// The word ends 1, with nothing on standard output and one line on standard error, for a report file that
    /// is absent, that a relative path names, and whose bytes the reader refuses: under another key, from a
    /// host the directory does not list, with one byte changed and of another schema.
    #[test]
    fn report_ends_1_for_an_absent_an_unread_and_a_refused_report_file() {
        let scratch = Scratch::new("report-refused");
        let contract = contract();
        let (host, key) = (writer(&contract), contract["report_key"].as_str().unwrap());
        let whole = sealed_bytes(&contract["cases"]["owner-serving"]);
        let mut changed = whole.clone();
        changed[60] ^= 1;
        let other_key = "1111111111111111111111111111111111111111111111111111111111111111";
        let unverified = |error: &str| {
            format!("does not verify as a report of a host the directory lists ({error})")
        };
        // Each row: the case, the directory's host and its report key, the file's bytes and the cause.
        let rows: [(&str, u64, &str, &[u8], String); 4] = [
            ("another key", host, other_key, &whole, unverified("Tag")),
            (
                "an unlisted host",
                11,
                other_key,
                &whole,
                unverified("Writer"),
            ),
            ("one changed byte", host, key, &changed, unverified("Tag")),
            (
                "schema-2",
                host,
                key,
                &sealed_bytes(&contract["refusals"]["schema-2"]),
                unverified("Schema { found: 2 }"),
            ),
        ];
        for (case, host, key, bytes, cause) in rows {
            let config = configured(&scratch, host, key);
            let file = report_file(&scratch, bytes);
            let line = format!(
                "kestrike-reconciler: report file {}: {cause}\n",
                file.display()
            );
            let output = report(&scratch, &config, &file);
            assert_eq!(ended(&output), (Some(1), String::new(), line), "{case}");
        }
        let config = configured(&scratch, host, key);
        let absent = scratch.path().join("absent.report");
        let line = format!(
            "kestrike-reconciler: report file {}: No such file or directory (os error 2)\n",
            absent.display()
        );
        let output = report(&scratch, &config, &absent);
        assert_eq!(ended(&output), (Some(1), String::new(), line), "no file");
        report_file(&scratch, &whole);
        let line = "kestrike-reconciler: report file host.report: the path is not absolute\n";
        let output = report(&scratch, &config, Path::new("host.report"));
        assert_eq!(
            ended(&output),
            (Some(1), String::new(), line.to_owned()),
            "a relative path"
        );
    }

    /// The word ends 2 with the usage for a command line with no configuration or no report file, and on the
    /// loader's line, with no usage, for a directory file that its group can read.
    #[test]
    fn report_ends_2_for_a_refused_command_line_and_for_a_refused_directory_file() {
        let scratch = Scratch::new("report-command-line");
        let contract = contract();
        let key = contract["report_key"].as_str().unwrap();
        let config = configured(&scratch, writer(&contract), key);
        let file = report_file(&scratch, &sealed_bytes(&contract["cases"]["owner-serving"]));
        let (config_word, file_word) = (config.as_os_str(), file.as_os_str());
        let lines: [(&str, &[&OsStr]); 5] = [
            ("no configuration", &[]),
            ("no configuration and a file", &[file_word]),
            ("no report file", &["--config".as_ref(), config_word]),
            (
                "the file ahead of the configuration",
                &[file_word, "--config".as_ref(), config_word],
            ),
            (
                "a further word",
                &["--config".as_ref(), config_word, file_word, file_word],
            ),
        ];
        for (case, tail) in lines {
            let args = [&["report".as_ref()][..], tail].concat();
            assert_refused_line(&run(&scratch, &args), EXPECTED, USAGE, case);
        }
        let directory = scratch.path().join("directory.json");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o640)).unwrap();
        let line = format!(
            "kestrike-reconciler: {}: directory file: {}: a key file must belong to this process's user and \
             grant no group or other permission\n",
            config.display(),
            directory.display()
        );
        let output = report(&scratch, &config, &file);
        assert_eq!(
            ended(&output),
            (Some(2), String::new(), line),
            "a directory file its group can read"
        );
    }

    /// A report of two volumes prints both entries, in the report's order. The report holds the entry of the
    /// contract's case `owner-serving` and behind it the entry of its case `standby-unavailable`, two volumes
    /// of one writer, sealed here under a host key of the case's own with the host part of the first case. Each
    /// entry prints as the contract's file gives it for its case: a view that stopped behind its first entry
    /// prints one object, and one that printed the entries in another order prints `vol-0b` first.
    #[test]
    fn report_prints_each_entry_of_a_report_of_two_volumes_in_the_report_s_order() {
        use std::num::NonZeroU64;

        use kestrike::failover::report::{Reader, ReportKey, Writer};
        let scratch = Scratch::new("report-two-volumes");
        let contract = contract();
        let key: [u8; 32] = unhex(contract["report_key"].as_str().unwrap())
            .try_into()
            .unwrap();
        let cases = ["owner-serving", "standby-unavailable"].map(|name| &contract["cases"][name]);
        let [first, second] = cases.map(|case| {
            let mut reader = Reader::default();
            let accepted = reader.accept(&sealed_bytes(case), |_| Some(ReportKey(key)));
            accepted.unwrap()
        });
        let host_key = [0x5A; 32];
        let period = NonZeroU64::new(1_000_000).unwrap();
        let mut sealer = Writer::new(first.writer.host, &host_key, period).unwrap();
        let entries = [first.entries[0], second.entries[0]];
        let sealed = sealer
            .seal(&first.host, &entries, first.sealed_at_us, 0)
            .unwrap();
        let derived: String = (ReportKey::derive(&host_key).0.iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let config = configured(&scratch, writer(&contract), &derived);
        let file = report_file(&scratch, &sealed);
        let (code, printed, errors) = ended(&report(&scratch, &config, &file));
        assert_eq!((code, errors.as_str()), (Some(0), ""), "{printed}");
        let printed: Value = serde_json::from_str(&printed).unwrap();
        let listed = cases.map(|case| &case["report"]["entries"][0]);
        assert_eq!(
            listed.map(|entry| &entry["volume"]),
            [&json!("vol-0a"), &json!("vol-0b")]
        );
        assert_eq!(printed["entries"], json!(listed));
        let header = &cases[0]["report"];
        assert_eq!(printed["writer"]["host"], header["writer"]["host"]);
        assert_eq!(printed["headroom"], header["headroom"]);
        assert_eq!(printed["sequence"], json!(1));
    }
}

/// A scratch directory that serves both words: a configuration of zone 1 under the status contract's writer and
/// reconciler key, a directory file that lists the report contract's writer with its report key, the status
/// contract's `one-zone` at `status.sealed` of the state directory `held` makes or finds, and the report
/// contract's `owner-serving` as the report file. Returns the configuration, the report file and what `held`
/// returned.
fn both<T>(scratch: &Scratch, held: impl FnOnce(&Path) -> T) -> (PathBuf, PathBuf, T) {
    let status: Value = serde_json::from_str(STATUS_CONTRACT).unwrap();
    let report: Value = serde_json::from_str(REPORT_CONTRACT).unwrap();
    let case = &report["cases"]["owner-serving"];
    let host = case["report"]["writer"]["host"].clone();
    let config = scratch.config(|config| {
        config["writer"] = status["cases"]["one-zone"]["view"]["writer"]["host"].clone();
    });
    scratch.write(
        "status.key",
        &format!("{}\n", status["key"].as_str().unwrap()),
    );
    scratch.directory(|directory| {
        directory["hosts"][0]["host"] = host.clone();
        directory["report_keys"][0] = json!({ "host": host, "key": report["report_key"] });
        directory["request_keys"][0]["host"] = host.clone();
    });
    let state = scratch.path().join("state");
    let held = held(&state);
    beside_the_seal(&state);
    let sealed = sealed_bytes(&status["cases"]["one-zone"]);
    write_with_mode(&state.join("status.sealed"), &sealed, 0o600);
    let file = scratch.path().join("host.report");
    write_with_mode(&file, &sealed_bytes(case), 0o644);
    (config, file, held)
}

/// The command lines of the two words over `config` and `file`.
fn words<'a>(config: &'a Path, file: &'a Path) -> [(&'static str, Vec<&'a OsStr>); 2] {
    let config = config.as_os_str();
    [
        (
            "sealed",
            vec!["sealed".as_ref(), "--config".as_ref(), config],
        ),
        (
            "report",
            vec![
                "report".as_ref(),
                "--config".as_ref(),
                config,
                file.as_os_str(),
            ],
        ),
    ]
}

/// Neither word takes the state directory's lock: beside a holder of it, as a running service is, each word
/// prints its report and ends 0.
#[test]
fn each_word_ends_0_beside_a_held_lock_of_the_state_directory() {
    let scratch = Scratch::new("viewers-locked");
    let (config, file, locked) = both(&scratch, |state| LockedState::create(state).unwrap());
    let again = LockedState::open(&scratch.path().join("state")).unwrap_err();
    assert_eq!(
        again.to_string(),
        "another process holds the directory's lock"
    );
    for (word, args) in words(&config, &file) {
        let (code, printed, errors) = ended(&run(&scratch, &args));
        assert_eq!((code, errors.as_str()), (Some(0), ""), "{word}");
        assert!(
            serde_json::from_str::<Value>(&printed).is_ok(),
            "{word}: {printed}"
        );
    }
    drop(locked);
}

/// A report that standard output refuses never ends 0: over a device that takes no byte each word names the
/// stream on standard error and ends 1.
#[test]
fn each_word_ends_1_where_standard_output_refuses_its_report() {
    let scratch = Scratch::new("viewers-full");
    let make = |state: &Path| {
        fs::create_dir(state).unwrap();
        fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (config, file, ()) = both(&scratch, make);
    for (word, args) in words(&config, &file) {
        let output = run_into(&scratch, &args, Stdio::from(full()));
        assert_eq!(
            ended(&output),
            (Some(1), String::new(), FULL.to_owned()),
            "{word}"
        );
    }
}

/// The line of a report whose write standard output refused at the file size limit.
const TOO_LARGE: &str = "kestrike-reconciler: standard output: File too large (os error 27)\n";

/// A sink that takes a part of the answer and then refuses: standard output is a new regular file under a file
/// size limit of `LIMIT` bytes, which each word's answer passes. The program ignores the limit's signal, so the
/// write behind the limit fails as a write (`limit_child`), and the file keeps the bytes it took: the same
/// count on every run, where a pipe whose reader goes away keeps a count that the scheduler decides. Each word
/// ends 1 with the stream's line alone on standard error, and the file holds the first `LIMIT` bytes of the
/// answer, a strict prefix of it. The answer is the contract's view of the fixture in the form the words print
/// a view in. A word that ended 0 behind a short write fails the exit status, and one that named the status
/// file or the report file as refused fails the line.
#[test]
fn each_word_ends_1_with_the_stream_s_line_where_standard_output_takes_a_part_of_its_report() {
    let scratch = Scratch::new("viewers-part");
    let sink = Scratch::new("viewers-part-sink");
    let make = |state: &Path| {
        fs::create_dir(state).unwrap();
        fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (config, file, ()) = both(&scratch, make);
    let status: Value = serde_json::from_str(STATUS_CONTRACT).unwrap();
    let report: Value = serde_json::from_str(REPORT_CONTRACT).unwrap();
    let answers = [
        format!("{:#}\n", status["cases"]["one-zone"]["view"]["zones"][0]),
        format!("{:#}\n", report["cases"]["owner-serving"]["report"]),
    ];
    let limit = usize::try_from(LIMIT).unwrap();
    for ((word, args), answer) in words(&config, &file).into_iter().zip(answers) {
        assert!(answer.len() > limit, "{word}: {}", answer.len());
        let path = sink.path().join(word);
        let taken = fs::File::create_new(&path).unwrap();
        let output = run_with(&scratch, &args, Stdio::from(taken), limit_child);
        assert_eq!(
            ended(&output),
            (Some(1), String::new(), TOO_LARGE.to_owned()),
            "{word}"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            &answer.as_bytes()[..limit],
            "{word}"
        );
    }
}
