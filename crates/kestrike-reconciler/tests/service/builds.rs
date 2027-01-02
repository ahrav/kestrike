//! The three words of `builds` over a table of their own, and the line a run says of its build's entry. Each
//! word runs in a child of this test executable, which is the build whose entry it puts: the entry's key
//! holds the digest `sha256sum` gives for this executable.

use kestrike::failover::rollout::builds::Entry;
use kestrike::failover::rollout::capture;
use kestrike_aws::Keys;
use kestrike_reconciler::builds::{self, Keyed};

use super::*;

const CONDITION: &str = "com.amazonaws.dynamodb.v20120810#ConditionalCheckFailedException";

/// A table whose items are the files of the directory `table` under the scratch directory, each named by its
/// key and holding its value, at version 1. A create writes the file where none stands under the key and is
/// refused by the condition where one does; any other write fails the child. A page holds two keys.
#[derive(Clone)]
struct Store {
    dir: PathBuf,
    log: Log,
}

impl Store {
    fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = (fs::read_dir(&self.dir).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        keys.sort();
        keys
    }
}

impl Exchange for Store {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.log.borrow_mut().push(format!("GetItem {key}"));
        let value = fs::read(self.dir.join(key)).ok();
        let version = Version::FIRST;
        Ok(value.map(|value| Item { version, value }))
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.log.borrow_mut().push(format!("PutItem {key}"));
        let Write::Create(value) = write else {
            panic!("a write over the item {key}");
        };
        if self.dir.join(key).exists() {
            return Err(Fault::Error(CONDITION.to_owned()));
        }
        fs::write(self.dir.join(key), value).unwrap();
        Ok(Version::FIRST)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

impl Keyed for Store {
    fn keys(&mut self, behind: Option<&str>) -> Result<Keys, Fault> {
        let asked = format!("Scan {}", behind.unwrap_or("-"));
        self.log.borrow_mut().push(asked);
        let keys = Store::keys(self).into_iter();
        let mut keys = keys.filter(|key| behind.is_none_or(|behind| key.as_str() > behind));
        let page: Vec<String> = keys.by_ref().take(2).collect();
        let next = keys.next().and(page.last().cloned());
        Ok(Keys { keys: page, next })
    }
}

/// The child process: runs the word or the run that [`SCENARIO`] names over the table of the scratch
/// directory [`CHILD`] names, writes its calls to `calls.json` and exits with the word's code.
#[test]
fn child() {
    let Some(scratch) = child_of("builds::child") else {
        return;
    };
    let scenario = std::env::var(SCENARIO).unwrap();
    let config = scratch.join("config.json");
    let unguarded = || config::load_unguarded(&config).unwrap();
    let store = Store {
        dir: scratch.join("table"),
        log: Log::default(),
    };
    let table = store.clone();
    let code = match scenario.as_str() {
        "enter" => builds::enter_word(&unguarded(), Ok(table)),
        "origin" => builds::origin_word(&unguarded(), Ok(table)),
        "capture" => builds::capture_word(&unguarded(), Ok(table)),
        "unopened" => {
            let refused = Err::<Store, _>("DescribeTable refused".to_owned());
            builds::enter_word(&unguarded(), refused)
        }
        "run" => {
            let service = config::load(&config).unwrap();
            let volumes = FakeVolumes {
                log: Log::default(),
                scratch: scratch.clone(),
                pause: None,
                block: None,
                relist: false,
                unlisted: false,
                uncaused: false,
            };
            let instances = FakeInstances(Log::default(), false);
            let opener = || Ok((table, || None::<CallFaults>));
            let clock = signal::boot_us;
            let exit = run::serve(&service, opener, instances, volumes, clock, run::wall_us);
            exit.code()
        }
        other => panic!("unknown scenario {other}"),
    };
    let record = json!({ "exit": code, "calls": *store.log.borrow() });
    fs::write(scratch.join("calls.json"), record.to_string()).unwrap();
    std::process::exit(i32::from(code));
}

/// A scratch directory with its configuration and an empty table.
fn room(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(name);
    let config = configure(&scratch);
    fs::create_dir(scratch.path().join("table")).unwrap();
    (scratch, config)
}

fn word_command(scratch: &Scratch, scenario: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "builds::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .env(SCENARIO, scenario);
    command
}

/// Runs the word `scenario` over `scratch` and returns its output with the calls its table saw.
fn word(scratch: &Scratch, scenario: &str) -> (Output, Vec<String>) {
    let output = word_command(scratch, scenario).output().unwrap();
    let (_, calls) = calls(scratch);
    (output, calls)
}

/// The key of this test executable's entry in the fixture's zone.
fn own_key() -> String {
    let digest = sha256sum(&std::env::current_exe().unwrap());
    format!("build#1#reconciler#{digest}")
}

/// The third line of a run's standard error, behind the line of the times and the line of the opened table.
fn third_line(log: &str) -> Option<&str> {
    log.lines().nth(2)
}

const TABLE: &str = "store table \"kestrike-store\", TableId 07070707-0707-0707-0707-070707070707";

/// `builds-enter` puts this build's entry with one create and one read, prints the line that says where it
/// stands and ends 0; run again it meets the condition, reads the same bytes and writes nothing more. The
/// item holds the entry's head and the set of this executable's digest. A run over that table then says in
/// the third line of its standard error that its entry stands, behind one read of that key ahead of every
/// other call, and sends no put and no page read.
#[test]
fn builds_enter_puts_the_entry_once_and_a_run_over_that_table_says_that_its_entry_stands() {
    let (scratch, config) = room("builds-enter");
    let key = own_key();
    let stands = format!("build entry {key}: stands in {TABLE}\n");
    for _ in 0..2 {
        let (output, calls) = word(&scratch, "enter");
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!(output.status.code(), Some(0), "{}", raw_stderr(&output));
        assert!(printed.contains(&stands), "{printed}");
        assert_eq!(calls, [format!("PutItem {key}"), format!("GetItem {key}")]);
    }
    let table = scratch.path().join("table");
    assert_eq!(fs::read_dir(&table).unwrap().count(), 1);
    let value = fs::read(table.join(&key)).unwrap();
    let text = String::from_utf8(value.clone()).unwrap();
    let head = "build-entry=1\nkind=reconciler\nzone=1\nrevision=unrecorded\nformat-set=1\nexecutable-sha256=";
    assert!(
        text.starts_with(&format!("{head}{}\n", &key["build#1#reconciler#".len()..])),
        "{text}"
    );
    let entry = Entry::decode(&key, &value).unwrap();
    assert_eq!(
        entry.set().lines().count(),
        2 + kestrike::failover::rollout::Family::COUNT
    );

    fs::write(table.join("shard#1"), shard_record().encode()).unwrap();
    let init = command("init", &config);
    assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
    let errors = fs::File::create(scratch.path().join("stderr")).unwrap();
    let output = fs::File::create(scratch.path().join("stdout")).unwrap();
    let mut run = word_command(&scratch, "run");
    run.stdout(Stdio::from(output)).stderr(Stdio::from(errors));
    let mut child = ServiceChild(run.spawn().unwrap());
    await_line(&scratch, 1, |_| true);
    child.signal(libc::SIGTERM);
    assert_eq!(exit_code(&mut child), Some(0));
    let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
    let line = format!("kestrike-reconciler: build entry {key}: stands");
    assert_eq!(third_line(&log), Some(&*line), "{log}");
    let (_, calls) = calls(&scratch);
    assert_eq!(calls[0], format!("GetItem {key}"), "{calls:?}");
    assert!(
        calls[1..]
            .iter()
            .all(|call| call.starts_with("GetItem ") && !call.contains("build#")),
        "{calls:?}"
    );
}

/// A run over a table without its entry says so in the third line of its standard error and goes on as a run
/// does: it ticks, stops at the signal with exit 0, and its table saw one read of the entry's key directly
/// behind the open and, of each kind of request, reads of items alone: no put and no read of a page of keys.
#[test]
fn a_run_without_its_entry_says_so_in_one_line_goes_on_and_sends_no_put_and_no_page_read() {
    let scratch = Scratch::new("builds-absent");
    let mut child = spawn(&scratch, "steady");
    await_pause(&scratch, &mut child);
    child.signal(libc::SIGTERM);
    assert_eq!(exit_code(&mut child), Some(0));
    let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
    let key = own_key();
    let line = format!(
        "kestrike-reconciler: build entry {key}: absent, so the store's list of builds does not name this \
         build; builds-enter puts it"
    );
    assert_eq!(third_line(&log), Some(&*line), "{log}");
    assert_eq!(log.matches("build entry").count(), 1, "{log}");
    let (exit, calls) = calls(&scratch);
    assert_eq!(exit, json!("Stopped"));
    assert_eq!(
        calls[..2],
        ["DescribeTable".to_owned(), format!("GetItem {key}")],
        "{calls:?}"
    );
    let kinds = ["GetItem build#", "GetItem ", "PutItem ", "Scan "];
    let counts = kinds.map(|kind| calls.iter().filter(|call| call.starts_with(kind)).count());
    assert_eq!((counts[0], counts[2], counts[3]), (1, 0, 0), "{calls:?}");
    assert!(counts[1] > PAUSED_TICK, "{calls:?}");
    assert_eq!(status_lines(&scratch).len(), PAUSED_TICK);
}

/// `builds-origin` over an empty table reads the table's keys, leaves this build's entry standing, creates
/// the origin with the table's TableId and ends 0; `builds-capture` then prints a capture that reads whole
/// with that one entry. Over a table that holds a shard record the act ends 1, names the record and puts
/// nothing, and the capture of that table reads `not whole from the start`.
#[test]
fn builds_origin_makes_the_origin_of_an_empty_table_alone_and_the_capture_of_it_reads_whole() {
    let (scratch, _) = room("builds-origin");
    let key = own_key();
    let (output, calls) = word(&scratch, "origin");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(output.status.code(), Some(0), "{}", raw_stderr(&output));
    let made = "build origin build#origin: stands for TableId 07070707-0707-0707-0707-070707070707; pages of keys \
                read: 1, none with a record; store table \"kestrike-store\"\n";
    assert!(printed.contains(made), "{printed}");
    let expected = [
        "Scan -".to_owned(),
        format!("PutItem {key}"),
        format!("GetItem {key}"),
        "PutItem build#origin".to_owned(),
        "GetItem build#origin".to_owned(),
    ];
    assert_eq!(calls, expected);
    let table = scratch.path().join("table");
    assert_eq!(
        fs::read(table.join("build#origin")).unwrap(),
        b"build-origin=1\ntable-id=07070707-0707-0707-0707-070707070707\n"
    );
    let (output, calls) = word(&scratch, "capture");
    assert_eq!(output.status.code(), Some(0), "{}", raw_stderr(&output));
    assert!(
        calls.iter().all(|call| !call.starts_with("PutItem ")),
        "{calls:?}"
    );
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let text = &printed[printed.find("build-capture=1\n").unwrap()..];
    let listed = capture::list(text);
    assert!(listed.whole, "{listed:?}");
    assert_eq!(listed.lines[1], "entries=1", "{listed:?}");
    assert!(listed.lines[0].starts_with(&format!("build entry {key}: kind=reconciler zone=1 ")));

    let (scratch, _) = room("builds-origin-record");
    let table = scratch.path().join("table");
    fs::write(table.join("shard#1"), shard_record().encode()).unwrap();
    let (output, calls) = word(&scratch, "origin");
    assert_eq!(output.status.code(), Some(1));
    let refusal = "kestrike-reconciler: build origin: not made: the table holds the item shard#1, which is no build \
                   entry, and an origin says that its table held no record when it was made\n";
    assert!(
        raw_stderr(&output).contains(refusal),
        "{}",
        raw_stderr(&output)
    );
    assert_eq!(calls, ["Scan -"]);
    assert_eq!(fs::read_dir(&table).unwrap().count(), 1);
    let (output, _) = word(&scratch, "capture");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let listed = capture::list(&printed[printed.find("build-capture=1\n").unwrap()..]);
    assert!(!listed.whole, "{listed:?}");
    assert!(
        listed.lines[1].starts_with("not whole from the start: "),
        "{listed:?}"
    );
}

/// A word whose table does not open ends 1 with the line that names the table and the open's error, and
/// prints no report.
#[test]
fn a_word_whose_table_does_not_open_ends_1_with_the_table_s_name_and_no_report() {
    let (scratch, _) = room("builds-unopened");
    let (output, calls) = word(&scratch, "unopened");
    assert_eq!(output.status.code(), Some(1));
    let line = "kestrike-reconciler: store table \"kestrike-store\" at dynamodb.zz-fixture-1.amazonaws.com: \
                DescribeTable refused\n";
    assert!(
        raw_stderr(&output).contains(line),
        "{}",
        raw_stderr(&output)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("build entry"));
    assert_eq!(calls, Vec::<String>::new());
}
