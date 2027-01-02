//! A start under the configuration's `bound`: the member states the store table and the directory version the
//! file is for, and a start that reads another ends at exit 2 ahead of its first read of a record.
//!
//! The children run `runs::child`. Its fake table reads the `TableId` of `NAMESPACE` and, as its home, the
//! fixture's region and a made-up account; each table case states one part otherwise, or has the fake read its
//! home otherwise. Under each scenario of these cases the fake's shard record reads absent at its second read,
//! as under `regression`, so a start that held nothing reads records and ends withdrawn at exit 3.

use super::*;

/// The `TableId` the fake table's open reads, in the form a run prints it.
const TABLE_ID: &str = "07070707-0707-0707-0707-070707070707";
const TABLE: &str = "store table \"kestrike-store\" at dynamodb.zz-fixture-1.amazonaws.com";
const UNREAD: &str = "the start read no record and wrote none";

/// The member that fits the fake table and the directory file the scratch directory holds: the fake's
/// `TableId`, region and account, and the file's own version and the SHA-256 of its bytes.
fn fitting(scratch: &Scratch) -> Value {
    let directory = fs::read(scratch.path().join("directory.json")).unwrap();
    let listing: Value = serde_json::from_slice(&directory).unwrap();
    json!({
        "table_id": TABLE_ID,
        "table_account": ACCOUNT,
        "table_region": REGION,
        "directory_version": listing["version"],
        "directory_sha256": kestrike_aws::sha256_hex(&directory),
    })
}

/// Writes the configuration of [`configure`] over the fixture's directory at `version`, with the member that
/// fits ([`fitting`]) and `part`, where one is given, stated otherwise.
fn bound_config(scratch: &Scratch, version: u64, part: Option<(&str, Value)>) -> PathBuf {
    let config = configure(scratch);
    replace_directory(scratch.path(), version);
    let mut file = read_json(&config);
    file["bound"] = fitting(scratch);
    if let Some((name, value)) = part {
        file["bound"][name] = value;
    }
    scratch.write("config.json", &file.to_string())
}

/// Each entry of the state directory with its bytes.
fn state_of(scratch: &Scratch) -> BTreeMap<std::ffi::OsString, Vec<u8>> {
    let state = scratch.path().join("state");
    let entry = |entry: std::io::Result<fs::DirEntry>| {
        let entry = entry.unwrap();
        (entry.file_name(), fs::read(entry.path()).unwrap())
    };
    fs::read_dir(state).unwrap().map(entry).collect()
}

/// How a start ended: its exit code, the line of its exit, the calls its fakes logged, whether the state
/// directory holds what `init` left there, and its standard error.
struct End {
    code: Option<i32>,
    line: String,
    calls: Vec<String>,
    unchanged: bool,
    log: String,
}

/// Runs `init` over `config`, then the child of `scenario`, to its exit.
fn ended(scratch: &Scratch, config: &Path, scenario: &str) -> End {
    let init = command("init", config);
    assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
    let left = state_of(scratch);
    let mut child = start(scratch, scenario);
    let code = exit_code(&mut child);
    let record = read_json(&scratch.path().join("calls.json"));
    End {
        code,
        line: record["line"].as_str().unwrap().to_owned(),
        calls: calls(scratch).1,
        unchanged: state_of(scratch) == left,
        log: fs::read_to_string(scratch.path().join("stderr")).unwrap(),
    }
}

/// Holds `end` to an end at the table's open: exit 2 with `line`, the one call `DescribeTable`, a state
/// directory as `init` left it, and no line of a run that opened its table.
fn assert_ended_at_the_open(end: &End, line: &str) {
    assert_eq!(
        (
            end.code,
            end.line.as_str(),
            end.calls.as_slice(),
            end.unchanged
        ),
        (Some(2), line, ["DescribeTable".to_owned()].as_slice(), true),
        "(the exit, its line, the calls, the state directory as `init` left it): {}",
        end.log
    );
    assert!(!end.log.contains("times in force"), "{}", end.log);
}

/// A table of another `TableId` than the stated one, as the same name in another account, a table made anew
/// under its name and a restored table each are: the start ends behind the one `DescribeTable` and names the
/// stated and the read `TableId`. A start that printed the `TableId` and compared it with nothing would read
/// the table's records and end withdrawn.
#[test]
fn a_start_bound_to_another_table_id_ends_at_exit_2_behind_the_open_and_reads_no_record() {
    let scratch = Scratch::new("bound-table-id");
    let other = "0a1b2c3d-1111-4222-8333-0123456789ab";
    let config = bound_config(&scratch, 1, Some(("table_id", json!(other))));
    let end = ended(&scratch, &config, "regression");
    let line = format!(
        "configuration field \"bound.table_id\": stated {other}, {TABLE} reads {TABLE_ID}; {UNREAD}"
    );
    assert_ended_at_the_open(&end, &line);
}

/// A table whose own name at the provider gives another account than the stated one, under the stated
/// `TableId`: the line says that the account differs and prints neither number.
#[test]
fn a_start_over_a_table_of_another_account_ends_at_exit_2_and_prints_no_account_number() {
    let scratch = Scratch::new("bound-account");
    let config = bound_config(&scratch, 1, None);
    let end = ended(&scratch, &config, "elsewhere");
    let line = format!(
        "configuration field \"bound.table_account\": the account of {TABLE} differs from the stated one; {UNREAD}"
    );
    assert_ended_at_the_open(&end, &line);
    for number in [ACCOUNT, ELSEWHERE] {
        assert!(
            !end.log.contains(number) && !end.line.contains(number),
            "{}: {}",
            end.line,
            end.log
        );
    }
}

/// A table whose own name at the provider gives another region than the stated one: the line names both.
#[test]
fn a_start_over_a_table_of_another_region_ends_at_exit_2_and_names_both_regions() {
    let scratch = Scratch::new("bound-region");
    let config = bound_config(&scratch, 1, None);
    let end = ended(&scratch, &config, "other-region");
    let line = format!(
        "configuration field \"bound.table_region\": stated zz-fixture-1, {TABLE} reads zz-fixture-2; {UNREAD}"
    );
    assert_ended_at_the_open(&end, &line);
}

/// A table whose open read no account and no region, as behind a reply that holds no `TableArn`: what was not
/// read is not equal, though the `TableId` is the stated one.
#[test]
fn a_start_whose_table_reply_named_no_account_and_no_region_ends_at_exit_2() {
    let scratch = Scratch::new("bound-homeless");
    let config = bound_config(&scratch, 1, None);
    let end = ended(&scratch, &config, "homeless");
    let line = format!(
        "configuration field \"bound.table_account\": the DescribeTable reply of {TABLE} names no account and no \
         region in the form arn:<partition>:dynamodb:<region>:<account>:table/<table>; {UNREAD}"
    );
    assert_ended_at_the_open(&end, &line);
}

/// The directory file falls below the stated version behind the load and ahead of the loop's first read: the
/// loop holds its first directory to the member, so the run ends ahead of that tick's store reads and
/// publishes no status. A hold at the load alone would admit the older file as the run's first directory.
#[test]
fn a_directory_that_falls_below_the_stated_version_behind_the_load_ends_the_run_ahead_of_a_read() {
    let scratch = Scratch::new("bound-older");
    let config = bound_config(&scratch, 2, None);
    let end = ended(&scratch, &config, "older");
    let directory = scratch.path().join("directory.json");
    let line = format!(
        "configuration field \"bound.directory_version\": stated 2, directory file {} reads 1",
        directory.display()
    );
    assert_eq!(
        (
            end.code,
            end.line.as_str(),
            end.calls.as_slice(),
            end.unchanged
        ),
        (
            Some(2),
            &*line,
            ["DescribeTable".to_owned()].as_slice(),
            true
        ),
        "(the exit, its line, the calls, the state directory as `init` left it): {}",
        end.log
    );
    assert!(!end.log.contains("admitted version"), "{}", end.log);
}

/// The directory file takes another listing at the stated version behind the load: the loop's first read has
/// another digest than the stated one for that very version.
#[test]
fn a_directory_of_the_stated_version_with_another_digest_behind_the_load_ends_the_run_ahead_of_a_read()
 {
    let scratch = Scratch::new("bound-relisted");
    let config = bound_config(&scratch, 2, None);
    let stated = read_json(&config)["bound"]["directory_sha256"].clone();
    let end = ended(&scratch, &config, "same-version");
    let directory = scratch.path().join("directory.json");
    let read = kestrike_aws::sha256_hex(&fs::read(&directory).unwrap());
    let line = format!(
        "configuration field \"bound.directory_sha256\": stated {} for version 2, directory file {} reads {read} \
         at that version",
        stated.as_str().unwrap(),
        directory.display()
    );
    assert_ne!(stated, json!(read));
    assert_eq!(
        (
            end.code,
            end.line.as_str(),
            end.calls.as_slice(),
            end.unchanged
        ),
        (
            Some(2),
            &*line,
            ["DescribeTable".to_owned()].as_slice(),
            true
        ),
        "(the exit, its line, the calls, the state directory as `init` left it): {}",
        end.log
    );
    assert!(!end.log.contains("admitted version"), "{}", end.log);
}

/// A start whose member fits runs as a start with no member does, behind one line that names the `TableId`,
/// the region and the lowest directory version it is bound to, and no account: it reads the table's records
/// and ends where the fake's record reads absent, at exit 3. A directory of a higher version than the stated
/// one passes as the run's first directory, under the line main prints for one, and its digest is held to
/// nothing.
#[test]
fn a_start_whose_member_fits_says_so_and_reads_its_table_and_a_higher_directory_version_passes() {
    for (name, version, part, stated) in [
        ("bound-fits", 1, None, 1),
        ("bound-higher", 3, Some(("directory_version", json!(2))), 2),
    ] {
        let scratch = Scratch::new(name);
        let config = bound_config(&scratch, version, part);
        let end = ended(&scratch, &config, "regression");
        assert_eq!(end.code, Some(3), "{name}: {}", end.log);
        assert!(
            end.calls.contains(&"GetItem shard#1".to_owned()),
            "{name}: {:?}",
            end.calls
        );
        let admitted = format!(
            "directory file {}: admitted version {version} as this run's first directory, compared with no \
             earlier directory",
            scratch.path().join("directory.json").display()
        );
        let bound = format!(
            "kestrike-reconciler: this start is bound to TableId {TABLE_ID} in region zz-fixture-1, under the \
             stated account, and to directory version {stated} or higher, as `bound` in the file of `--config` \
             states"
        );
        assert_eq!(
            (
                end.log.lines().nth(1),
                end.log.lines().nth(2),
                end.log.matches("is bound to").count(),
                end.log.contains(&admitted),
                end.log.contains(ACCOUNT),
            ),
            (Some(&*opened(&scratch)), Some(&*bound), 1, true, false),
            "{name}: {}",
            end.log
        );
    }
}

/// The binary's own `run` and `init` over a directory file below the stated version: each ends at exit 2 at its
/// load, with the part, the stated version and the read one behind the configuration's path, and `init` makes
/// no state directory. `run` goes first: with no state directory it ends ahead of any request whatever the
/// load admits.
#[test]
fn run_and_init_over_a_directory_below_the_stated_version_exit_2_and_make_no_state_directory() {
    let scratch = Scratch::new("bound-load");
    let config = bound_config(&scratch, 1, Some(("directory_version", json!(2))));
    let line = format!(
        "kestrike-reconciler: {}: configuration field \"bound.directory_version\": stated 2, directory file {} \
         reads 1\n",
        config.display(),
        scratch.path().join("directory.json").display()
    );
    for word in ["run", "init"] {
        let output = command(word, &config);
        assert_eq!(
            (
                output.status.code(),
                &*stderr(&output),
                output.stdout.as_slice()
            ),
            (Some(2), &*line, &b""[..]),
            "{word}"
        );
        assert!(!scratch.path().join("state").exists(), "{word}");
    }
}
